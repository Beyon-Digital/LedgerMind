//! `ic_operations` row persistence — the local half of the saga on this
//! plane. Insert/lock/decode only; lifecycle edges live in SQL (the
//! trigger enforces them under any writer).

use sea_orm::{ConnectionTrait, DatabaseTransaction};
use uuid::Uuid;

use crate::render;

use super::error::IcError;
use super::rowutil as ru;
use super::types::*;

const COLS: &str = "operation_id::text AS operation_id, entity_id::text AS entity_id, \
    correlation_id, recorded_side, counterpart_entity_id::text AS counterpart_entity_id, \
    counterpart_tenant_id::text AS counterpart_tenant_id, operation_kind, \
    transaction_currency, transaction_amount::text AS transaction_amount, \
    accounting_date::text AS accounting_date, book_id::text AS book_id, \
    debit_role, credit_role, rate_version_id::text AS rate_version_id, state, \
    intent_digest, prepared_by::text AS prepared_by, \
    prepared_command_id::text AS prepared_command_id, approval_id::text AS approval_id, \
    committed_journal_id::text AS committed_journal_id, \
    committed_command_id::text AS committed_command_id, \
    committed_at, compensation_journal_id::text AS compensation_journal_id, \
    compensation_command_id::text AS compensation_command_id, \
    failure_code, failure_reason, row_version::text AS row_version, \
    detail::text AS detail, created_at, updated_at";

/// Decode one `ic_operations` row (all non-text columns `::text`-cast).
pub fn decode(row: &sea_orm::QueryResult) -> Result<IcOperation, IcError> {
    Ok(IcOperation {
        operation_id: ru::req_uuid(row, "operation_id")?,
        entity_id: ru::req_uuid(row, "entity_id")?,
        correlation_id: ru::req_str(row, "correlation_id")?,
        recorded_side: RecordedSide::parse(&ru::req_str(row, "recorded_side")?)
            .ok_or_else(|| IcError::dependency("recorded_side_decode"))?,
        counterpart_entity_id: ru::req_uuid(row, "counterpart_entity_id")?,
        counterpart_tenant_id: ru::req_uuid(row, "counterpart_tenant_id")?,
        operation_kind: OperationKind::parse(&ru::req_str(row, "operation_kind")?)
            .ok_or_else(|| IcError::dependency("operation_kind_decode"))?,
        transaction_currency: ru::req_str(row, "transaction_currency")?,
        transaction_amount: ru::req_dec(row, "transaction_amount")?,
        accounting_date: ru::req_date(row, "accounting_date")?,
        book_id: ru::req_uuid(row, "book_id")?,
        debit_role: ru::req_str(row, "debit_role")?,
        credit_role: ru::req_str(row, "credit_role")?,
        rate_version_id: ru::opt_uuid(row, "rate_version_id")?,
        state: SagaState::parse(&ru::req_str(row, "state")?)
            .ok_or_else(|| IcError::dependency("state_decode"))?,
        intent_digest: ru::req_str(row, "intent_digest")?,
        prepared_by: ru::req_uuid(row, "prepared_by")?,
        prepared_command_id: ru::req_uuid(row, "prepared_command_id")?,
        approval_id: ru::opt_uuid(row, "approval_id")?,
        committed_journal_id: ru::opt_uuid(row, "committed_journal_id")?,
        committed_command_id: ru::opt_uuid(row, "committed_command_id")?,
        committed_at: ru::ts(row, "committed_at"),
        compensation_journal_id: ru::opt_uuid(row, "compensation_journal_id")?,
        compensation_command_id: ru::opt_uuid(row, "compensation_command_id")?,
        failure_code: ru::opt_str(row, "failure_code")?,
        failure_reason: ru::opt_str(row, "failure_reason")?,
        row_version: ru::opt_i64(row, "row_version")?.unwrap_or(1),
        detail: ru::opt_json(row, "detail")?.unwrap_or(serde_json::json!({})),
        created_at: ru::ts(row, "created_at"),
        updated_at: ru::ts(row, "updated_at"),
    })
}

/// Deterministic operation id — the same reviewed derive scheme the
/// command kernel uses (`commands::digest::derive_uuid`): this plane's
/// entity + the stable correlation id. Both planes derive their own row
/// id from the same correlation (their OWN entity is the namespace), so
/// no cross-database id can collide.
pub fn operation_id(entity_id: &Uuid, correlation_id: &str) -> Uuid {
    let digest = crate::finance::commands::digest::sha256(
        format!("ledgermind/finance/intercompany/operation/v1\0{entity_id}:{correlation_id}")
            .as_bytes(),
    );
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&digest[..16]);
    Uuid::from_bytes(bytes)
}

/// The material a prepare inserts.
pub struct NewOperation {
    pub correlation_id: String,
    pub recorded_side: RecordedSide,
    pub counterpart_entity_id: Uuid,
    pub counterpart_tenant_id: Uuid,
    pub operation_kind: OperationKind,
    pub transaction_currency: String,
    pub transaction_amount: rust_decimal::Decimal,
    pub accounting_date: crate::finance::context::AccountingDate,
    pub book_id: Uuid,
    pub debit_role: String,
    pub credit_role: String,
    pub rate_version_id: Option<Uuid>,
    pub state: SagaState,
    pub intent_digest: String,
    pub prepared_by: Uuid,
    pub prepared_command_id: Uuid,
    pub approval_id: Option<Uuid>,
    pub detail: serde_json::Value,
}

/// Insert the saga row. Returns (operation_id, row_version).
/// `INSERT ... ON CONFLICT (entity_id, correlation_id) DO NOTHING` —
/// a conflicting row is the caller's signal to compare intent digests
/// (the equivalent intent dedupes; a different intent is a conflict).
pub async fn insert(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    new: &NewOperation,
) -> Result<(Uuid, i64), IcError> {
    let op_id = operation_id(entity_id, &new.correlation_id);
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "INSERT INTO ic_operations \
                 (operation_id, entity_id, correlation_id, recorded_side, \
                  counterpart_entity_id, counterpart_tenant_id, operation_kind, \
                  transaction_currency, transaction_amount, accounting_date, \
                  book_id, debit_role, credit_role, rate_version_id, state, \
                  intent_digest, prepared_by, prepared_command_id, approval_id, \
                  detail) \
                 VALUES ($1::uuid,$2::uuid,$3,$4,$5::uuid,$6::uuid,$7,$8,$9::numeric,$10::date,\
                         $11::uuid,$12,$13,$14::uuid,$15,$16,$17::uuid,$18::uuid,$19::uuid,\
                         $20::jsonb) \
                 ON CONFLICT (entity_id, correlation_id) DO NOTHING \
                 RETURNING {COLS}"
            ),
            vec![
                op_id.to_string().into(),
                entity_id.to_string().into(),
                new.correlation_id.clone().into(),
                new.recorded_side.as_str().into(),
                new.counterpart_entity_id.to_string().into(),
                new.counterpart_tenant_id.to_string().into(),
                new.operation_kind.as_str().into(),
                new.transaction_currency.clone().into(),
                ru::money(&new.transaction_amount),
                new.accounting_date.to_db_string().into(),
                new.book_id.to_string().into(),
                new.debit_role.clone().into(),
                new.credit_role.clone().into(),
                new.rate_version_id.map(|u| u.to_string()).into(),
                new.state.as_str().into(),
                new.intent_digest.clone().into(),
                new.prepared_by.to_string().into(),
                new.prepared_command_id.to_string().into(),
                new.approval_id.map(|u| u.to_string()).into(),
                new.detail.to_string().into(),
            ],
        ))
        .await
        .map_err(IcError::storage)?;
    match row {
        Some(r) => Ok((ru::req_uuid(&r, "operation_id")?, 1)),
        None => {
            let existing = for_update(tx, entity_id, &new.correlation_id)
                .await?
                .ok_or_else(|| IcError::dependency("ic_operation_conflict_read"))?;
            if existing.intent_digest == new.intent_digest {
                Ok((existing.operation_id, existing.row_version))
            } else {
                Err(IcError::idempotency_conflict(
                    "ic_operation",
                    format!("{}:{}", entity_id, new.correlation_id),
                ))
            }
        }
    }
}

/// Lock + read this entity's row for the correlation (`FOR UPDATE` —
/// the P07 lock order for the operation's own row).
pub async fn for_update(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    correlation_id: &str,
) -> Result<Option<IcOperation>, IcError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "SELECT {COLS} FROM ic_operations \
                 WHERE entity_id = $1::uuid AND correlation_id = $2 \
                 FOR UPDATE"
            ),
            vec![entity_id.to_string().into(), correlation_id.into()],
        ))
        .await
        .map_err(IcError::storage)?;
    row.map(|r| decode(&r)).transpose()
}

/// CAS update the state + stamped fields. The SQL-side trigger enforces
/// the edge whitelist; we assert the expected row_version ourselves so a
/// lost race surfaces as VERSION_CONFLICT, not a silent skip.
pub async fn transition(
    tx: &DatabaseTransaction,
    row: &IcOperation,
    to: SagaState,
    patch: &TransitionPatch,
) -> Result<(), IcError> {
    let rows = tx
        .execute(ru::stmt(
            "UPDATE ic_operations SET \
               state = $3, \
               approval_id = COALESCE($4::uuid, approval_id), \
               committed_journal_id = COALESCE($5::uuid, committed_journal_id), \
               committed_command_id = COALESCE($6::uuid, committed_command_id), \
               committed_at = COALESCE($7::timestamptz, committed_at), \
               compensation_journal_id = COALESCE($8::uuid, compensation_journal_id), \
               compensation_command_id = COALESCE($9::uuid, compensation_command_id), \
               failure_code = COALESCE($10, failure_code), \
               failure_reason = COALESCE($11, failure_reason), \
               detail = detail || COALESCE($12::jsonb, '{}'::jsonb), \
               row_version = row_version + 1, \
               updated_at = NOW() \
             WHERE operation_id = $1::uuid AND row_version = $2",
            vec![
                row.operation_id.to_string().into(),
                row.row_version.into(),
                to.as_str().into(),
                patch.approval_id.map(|u| u.to_string()).into(),
                patch.committed_journal_id.map(|u| u.to_string()).into(),
                patch.committed_command_id.map(|u| u.to_string()).into(),
                patch.committed_at.map(render::format_utc_isoformat).into(),
                patch.compensation_journal_id.map(|u| u.to_string()).into(),
                patch.compensation_command_id.map(|u| u.to_string()).into(),
                patch.failure_code.clone().into(),
                patch.failure_reason.clone().into(),
                patch.detail_merge.clone().into(),
            ],
        ))
        .await
        .map_err(IcError::storage)?;
    if rows.rows_affected() == 0 {
        return Err(IcError::version_conflict("ic_operation", row.operation_id));
    }
    Ok(())
}

/// The mutable fields a transition may stamp (COALESCE — absent leaves
/// the stored value).
#[derive(Debug, Default)]
pub struct TransitionPatch {
    pub approval_id: Option<Uuid>,
    pub committed_journal_id: Option<Uuid>,
    pub committed_command_id: Option<Uuid>,
    pub committed_at: Option<chrono::DateTime<chrono::Utc>>,
    pub compensation_journal_id: Option<Uuid>,
    pub compensation_command_id: Option<Uuid>,
    pub failure_code: Option<String>,
    pub failure_reason: Option<String>,
    /// JSONB keys merged (`detail || patch`) into the row's detail.
    pub detail_merge: Option<serde_json::Value>,
}

/// Whether this entity already recorded an operation row for the
/// correlation — inbox "already delivered?" checks (a row whose
/// counterpart accepts under this digest dedupes identically).
pub async fn by_correlation(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    correlation_id: &str,
) -> Result<Option<IcOperation>, IcError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "SELECT {COLS} FROM ic_operations \
                 WHERE entity_id = $1::uuid AND correlation_id = $2"
            ),
            vec![entity_id.to_string().into(), correlation_id.into()],
        ))
        .await
        .map_err(IcError::storage)?;
    row.map(|r| decode(&r)).transpose()
}
