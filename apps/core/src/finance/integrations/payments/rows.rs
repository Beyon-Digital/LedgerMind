//! `finance::integrations::payments::rows` — typed row IO for the K04
//! tables. All statements are parameterized via `ru::stmt`; uuid/numeric/
//! date/jsonb binds carry explicit casts (the pooled-connection rule).

use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DatabaseTransaction};
use uuid::Uuid;

use crate::finance::settlements::rowutil as ru;

use super::error::ProviderError;
use super::types::*;

const CONNECTION_COLUMNS: &str = "connection_id::text AS connection_id, \
     entity_id::text AS entity_id, provider, connection_key, connector_impl, \
     mode::text AS mode, status::text AS status, webhook_secret, webhook_verifier, replay_window_secs::text AS replay_window_secs, \
     bank_account_id::text AS bank_account_id, \
     activated_approval_id::text AS activated_approval_id, \
     created_command_id::text AS created_command_id, \
     created_at, updated_at, \
     row_version::text AS row_version";

const DISPATCH_COLUMNS: &str = "dispatch_id::text AS dispatch_id, \
     entity_id::text AS entity_id, connection_id::text AS connection_id, \
     intent_id::text AS intent_id, effect_id::text AS effect_id, provider, \
     provider_idempotency_key, provider_ref, amount::text AS amount, currency, \
     party_id::text AS party_id, beneficiary_id::text AS beneficiary_id, \
     beneficiary_revision::text AS beneficiary_revision, \
     funding_account_id::text AS funding_account_id, book_id::text AS book_id, \
     value_date::text AS value_date, targets::text AS targets, \
     state::text AS state, reconciliation::text AS reconciliation, payment_id::text AS payment_id, lease_owner, \
     fencing::text AS fencing, lease_ms::text AS lease_ms, \
     submission_attempts::text AS submission_attempts, \
     created_command_id::text AS created_command_id, \
     created_at, updated_at, \
     row_version::text AS row_version";

const EVENT_COLUMNS: &str = "provider_event_row_id::text AS provider_event_row_id, \
     entity_id::text AS entity_id, connection_id::text AS connection_id, \
     dispatch_id::text AS dispatch_id, provider_event_id, kind, provider_ref, \
     amount::text AS amount, currency, event_source, occurred_at, \
     applied::text AS applied, payment_id::text AS payment_id, work_item_id::text AS work_item_id, \
     raw::text AS raw, received_command_id::text AS received_command_id, \
     received_at";

const REPORT_COLUMNS: &str = "report_row_id::text AS report_row_id, \
     entity_id::text AS entity_id, connection_id::text AS connection_id, \
     provider_report_id, content_sha256, generated_at, \
     entry_count::text AS entry_count, status::text AS status, import_id::text AS import_id, \
     staged_command_id::text AS staged_command_id, \
     landed_command_id::text AS landed_command_id, \
     staged_at, landed_at, \
     row_version::text AS row_version";

const LINE_COLUMNS: &str = "line_row_id::text AS line_row_id, \
     entity_id::text AS entity_id, report_row_id::text AS report_row_id, \
     connection_id::text AS connection_id, row_index::text AS row_index, \
     provider_ref, kind, direction, amount::text AS amount, currency, \
     booking_date::text AS booking_date, value_date::text AS value_date, \
     description, dispatch_id::text AS dispatch_id, \
     payment_id::text AS payment_id, material_digest, \
     staged_row_id::text AS staged_row_id, bank_line_id::text AS bank_line_id, \
     status::text AS status, created_at";

fn opt_decimal(row: &sea_orm::QueryResult, col: &str) -> Result<Option<Decimal>, ProviderError> {
    Ok(ru::opt_str(row, col)?.and_then(|s| s.parse::<Decimal>().ok()))
}

fn req_decimal(row: &sea_orm::QueryResult, col: &str) -> Result<Decimal, ProviderError> {
    opt_decimal(row, col)?
        .ok_or_else(|| ProviderError::dependency(format!("decode:{col}")))
}

fn req_ts(row: &sea_orm::QueryResult, col: &str) -> Result<DateTime<Utc>, ProviderError> {
    ru::ts(row, col).ok_or_else(|| ProviderError::dependency(format!("decode:{col}")))
}

fn req_date(
    row: &sea_orm::QueryResult,
    col: &str,
) -> Result<crate::finance::context::AccountingDate, ProviderError> {
    let s = ru::req_str(row, col)?;
    crate::finance::context::AccountingDate::parse(&s[..10])
        .map_err(|_| ProviderError::dependency(format!("decode:{col}")))
}

fn opt_date(
    row: &sea_orm::QueryResult,
    col: &str,
) -> Result<Option<crate::finance::context::AccountingDate>, ProviderError> {
    match ru::opt_str(row, col)? {
        Some(s) => Ok(Some(
            crate::finance::context::AccountingDate::parse(&s[..10])
                .map_err(|_| ProviderError::dependency(format!("decode:{col}")))?,
        )),
        None => Ok(None),
    }
}

fn opt_json(row: &sea_orm::QueryResult, col: &str) -> Result<Option<serde_json::Value>, ProviderError> {
    match ru::opt_str(row, col)? {
        Some(s) => serde_json::from_str(&s)
            .map(Some)
            .map_err(|_| ProviderError::dependency(format!("decode:{col}"))),
        None => Ok(None),
    }
}

// ---------------------------------------------------------------------------
// connections
// ---------------------------------------------------------------------------

fn decode_connection(row: &sea_orm::QueryResult) -> Result<ConnectionRow, ProviderError> {
    Ok(ConnectionRow {
        connection_id: ru::req_uuid(row, "connection_id")?,
        entity_id: ru::req_uuid(row, "entity_id")?,
        provider: ru::req_str(row, "provider")?,
        connection_key: ru::req_str(row, "connection_key")?,
        connector_impl: ru::req_str(row, "connector_impl")?,
        mode: ConnectionMode::parse(&ru::req_str(row, "mode")?)
            .ok_or_else(|| ProviderError::dependency("decode:mode"))?,
        status: ConnectionStatus::parse(&ru::req_str(row, "status")?)
            .ok_or_else(|| ProviderError::dependency("decode:status"))?,
        webhook_secret: ru::req_str(row, "webhook_secret")?,
        webhook_verifier: ru::req_str(row, "webhook_verifier")?,
        replay_window_secs: ru::req_str(row, "replay_window_secs")?
            .parse()
            .map_err(|_| ProviderError::dependency("decode:replay_window_secs"))?,
        bank_account_id: ru::req_uuid(row, "bank_account_id")?,
        activated_approval_id: ru::opt_uuid(row, "activated_approval_id")?,
        created_command_id: ru::req_uuid(row, "created_command_id")?,
        created_at: req_ts(row, "created_at")?,
        updated_at: req_ts(row, "updated_at")?,
        row_version: ru::req_str(row, "row_version")?
            .parse()
            .map_err(|_| ProviderError::dependency("decode:row_version"))?,
    })
}

pub async fn insert_connection(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    spec: &OpenConnectionSpec,
    connector_impl: &str,
    command_id: Uuid,
) -> Result<ConnectionRow, ProviderError> {
    let connection_id = super::digest::connection_id(&entity_id, &spec.provider, &spec.connection_key);
    let status = match spec.mode {
        ConnectionMode::Sandbox => ConnectionStatus::Active,
        ConnectionMode::Live => ConnectionStatus::PendingActivation,
    };
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "INSERT INTO provider_connections \
                 (connection_id, entity_id, provider, connection_key, connector_impl, \
                  mode, status, webhook_secret, webhook_verifier, replay_window_secs, \
                  bank_account_id, created_command_id) \
                 VALUES ($1::uuid, $2::uuid, $3, $4, $5, $6::psp_connection_mode, $7::psp_connection_status, $8, 'sha256-ts-v1', 300, \
                  $9::uuid, $10::uuid) \
                 ON CONFLICT (entity_id, provider, connection_key) DO NOTHING \
                 RETURNING {CONNECTION_COLUMNS}"
            ),
            vec![
                connection_id.to_string().into(),
                entity_id.to_string().into(),
                spec.provider.clone().into(),
                spec.connection_key.clone().into(),
                connector_impl.into(),
                spec.mode.as_str().into(),
                status.as_str().into(),
                spec.webhook_secret.clone().into(),
                spec.bank_account_id.to_string().into(),
                command_id.to_string().into(),
            ],
        ))
        .await
        .map_err(ProviderError::storage)?;
    match row {
        Some(r) => decode_connection(&r),
        None => {
            let existing = get_connection_by_key(tx, entity_id, &spec.provider, &spec.connection_key)
                .await?
                .ok_or_else(|| ProviderError::dependency("connection_claim_race"))?;
            Ok(existing)
        }
    }
}

pub async fn get_connection_by_key(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    provider: &str,
    connection_key: &str,
) -> Result<Option<ConnectionRow>, ProviderError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "SELECT {CONNECTION_COLUMNS} FROM provider_connections \
                 WHERE entity_id = $1::uuid AND provider = $2 AND connection_key = $3"
            ),
            vec![
                entity_id.to_string().into(),
                provider.into(),
                connection_key.into(),
            ],
        ))
        .await
        .map_err(ProviderError::storage)?;
    row.map(|r| decode_connection(&r)).transpose()
}

pub async fn get_connection_for_update(
    tx: &DatabaseTransaction,
    connection_id: Uuid,
) -> Result<Option<ConnectionRow>, ProviderError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "SELECT {CONNECTION_COLUMNS} FROM provider_connections \
                 WHERE connection_id = $1::uuid FOR UPDATE"
            ),
            vec![connection_id.to_string().into()],
        ))
        .await
        .map_err(ProviderError::storage)?;
    row.map(|r| decode_connection(&r)).transpose()
}

/// Stamp the activation approval — fenced on row_version; `status`
/// moves PENDING_ACTIVATION → ACTIVE through the same write.
pub async fn activate_connection(
    tx: &DatabaseTransaction,
    conn: &ConnectionRow,
    approval_id: Uuid,
) -> Result<ConnectionRow, ProviderError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "UPDATE provider_connections SET status = 'ACTIVE', \
                 activated_approval_id = $3::uuid, updated_at = NOW(), \
                 row_version = row_version + 1 \
                 WHERE connection_id = $1::uuid AND row_version = $2::bigint \
                 RETURNING {CONNECTION_COLUMNS}"
            ),
            vec![
                conn.connection_id.to_string().into(),
                conn.row_version.to_string().into(),
                approval_id.to_string().into(),
            ],
        ))
        .await
        .map_err(ProviderError::storage)?;
    row.map(|r| decode_connection(&r))
        .transpose()?
        .ok_or_else(|| ProviderError::version_conflict("provider_connections", conn.connection_id))
}

// ---------------------------------------------------------------------------
// dispatches
// ---------------------------------------------------------------------------

fn decode_dispatch(row: &sea_orm::QueryResult) -> Result<DispatchRow, ProviderError> {
    Ok(DispatchRow {
        dispatch_id: ru::req_uuid(row, "dispatch_id")?,
        entity_id: ru::req_uuid(row, "entity_id")?,
        connection_id: ru::req_uuid(row, "connection_id")?,
        intent_id: ru::req_uuid(row, "intent_id")?,
        effect_id: ru::req_uuid(row, "effect_id")?,
        provider: ru::req_str(row, "provider")?,
        provider_idempotency_key: ru::req_str(row, "provider_idempotency_key")?,
        provider_ref: ru::opt_str(row, "provider_ref")?,
        amount: req_decimal(row, "amount")?,
        currency: ru::req_str(row, "currency")?,
        party_id: ru::req_uuid(row, "party_id")?,
        beneficiary_id: ru::req_uuid(row, "beneficiary_id")?,
        beneficiary_revision: ru::req_str(row, "beneficiary_revision")?
            .parse()
            .map_err(|_| ProviderError::dependency("decode:beneficiary_revision"))?,
        funding_account_id: ru::req_uuid(row, "funding_account_id")?,
        book_id: ru::req_uuid(row, "book_id")?,
        value_date: req_date(row, "value_date")?,
        targets: opt_json(row, "targets")?.unwrap_or(serde_json::Value::Array(vec![])),
        state: DispatchState::parse(&ru::req_str(row, "state")?)
            .ok_or_else(|| ProviderError::dependency("decode:state"))?,
        reconciliation: ru::opt_str(row, "reconciliation")?
            .and_then(|s| DispatchReconciliation::parse(&s)),
        payment_id: ru::opt_uuid(row, "payment_id")?,
        lease_owner: ru::opt_str(row, "lease_owner")?,
        fencing: ru::opt_str(row, "fencing")?
            .and_then(|s| s.parse::<i64>().ok()),
        lease_ms: ru::opt_str(row, "lease_ms")?
            .and_then(|s| s.parse::<i64>().ok()),
        submission_attempts: ru::req_str(row, "submission_attempts")?
            .parse()
            .map_err(|_| ProviderError::dependency("decode:submission_attempts"))?,
        created_command_id: ru::req_uuid(row, "created_command_id")?,
        created_at: req_ts(row, "created_at")?,
        updated_at: req_ts(row, "updated_at")?,
        row_version: ru::req_str(row, "row_version")?
            .parse()
            .map_err(|_| ProviderError::dependency("decode:row_version"))?,
    })
}

pub async fn get_dispatch_by_intent(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    intent_id: Uuid,
) -> Result<Option<DispatchRow>, ProviderError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "SELECT {DISPATCH_COLUMNS} FROM provider_dispatches \
                 WHERE entity_id = $1::uuid AND intent_id = $2::uuid"
            ),
            vec![entity_id.to_string().into(), intent_id.to_string().into()],
        ))
        .await
        .map_err(ProviderError::storage)?;
    row.map(|r| decode_dispatch(&r)).transpose()
}

pub async fn get_dispatch_by_provider_ref(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    connection_id: Uuid,
    provider_ref: &str,
) -> Result<Option<DispatchRow>, ProviderError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "SELECT {DISPATCH_COLUMNS} FROM provider_dispatches \
                 WHERE entity_id = $1::uuid AND connection_id = $2::uuid \
                   AND provider_ref = $3"
            ),
            vec![
                entity_id.to_string().into(),
                connection_id.to_string().into(),
                provider_ref.into(),
            ],
        ))
        .await
        .map_err(ProviderError::storage)?;
    row.map(|r| decode_dispatch(&r)).transpose()
}

pub async fn get_dispatch_for_update(
    tx: &DatabaseTransaction,
    dispatch_id: Uuid,
) -> Result<Option<DispatchRow>, ProviderError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "SELECT {DISPATCH_COLUMNS} FROM provider_dispatches \
                 WHERE dispatch_id = $1::uuid FOR UPDATE"
            ),
            vec![dispatch_id.to_string().into()],
        ))
        .await
        .map_err(ProviderError::storage)?;
    row.map(|r| decode_dispatch(&r)).transpose()
}

#[allow(clippy::too_many_arguments)]
pub async fn insert_dispatch(
    tx: &DatabaseTransaction,
    d: &DispatchRow,
) -> Result<DispatchRow, ProviderError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "INSERT INTO provider_dispatches \
                 (dispatch_id, entity_id, connection_id, intent_id, effect_id, \
                  provider, provider_idempotency_key, provider_ref, amount, currency, \
                  party_id, beneficiary_id, beneficiary_revision, funding_account_id, \
                  book_id, value_date, targets, state, reconciliation, payment_id, \
                  lease_owner, fencing, lease_ms, submission_attempts, \
                  created_command_id) \
                 VALUES ($1::uuid, $2::uuid, $3::uuid, $4::uuid, $5::uuid, $6, $7, $8, \
                  $9::numeric, $10, $11::uuid, $12::uuid, $13::bigint, $14::uuid, \
                  $15::uuid, $16::date, $17::jsonb, $18::psp_dispatch_state, $19::psp_dispatch_reconciliation, $20::uuid, \
                  $21, $22::bigint, $23::bigint, $24::bigint, $25::uuid) \
                 RETURNING {DISPATCH_COLUMNS}"
            ),
            vec![
                d.dispatch_id.to_string().into(),
                d.entity_id.to_string().into(),
                d.connection_id.to_string().into(),
                d.intent_id.to_string().into(),
                d.effect_id.to_string().into(),
                d.provider.clone().into(),
                d.provider_idempotency_key.clone().into(),
                d.provider_ref.clone().into(),
                d.amount.to_string().into(),
                d.currency.clone().into(),
                d.party_id.to_string().into(),
                d.beneficiary_id.to_string().into(),
                d.beneficiary_revision.to_string().into(),
                d.funding_account_id.to_string().into(),
                d.book_id.to_string().into(),
                d.value_date.to_db_string().into(),
                d.targets.to_string().into(),
                d.state.as_str().into(),
                d.reconciliation.map(|r| r.as_str().to_string()).into(),
                d.payment_id.map(|p| p.to_string()).into(),
                d.lease_owner.clone().into(),
                d.fencing.map(|f| f.to_string()).into(),
                d.lease_ms.map(|l| l.to_string()).into(),
                d.submission_attempts.to_string().into(),
                d.created_command_id.to_string().into(),
            ],
        ))
        .await
        .map_err(ProviderError::storage)?;
    row.map(|r| decode_dispatch(&r))
        .transpose()?
        .ok_or_else(|| ProviderError::dependency("dispatch_insert"))
}

/// Typed transition — fenced on row_version + state edge (the DB guard
/// double-enforces the edge table).
pub async fn transition_dispatch(
    tx: &DatabaseTransaction,
    d: &DispatchRow,
    target: DispatchState,
    payment_id: Option<Uuid>,
    event_seq_delta: i64,
) -> Result<DispatchRow, ProviderError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "UPDATE provider_dispatches SET state = $3::psp_dispatch_state, \
                 payment_id = COALESCE($4::uuid, payment_id), \
                 submission_attempts = submission_attempts + $5::bigint, \
                 updated_at = NOW(), row_version = row_version + 1 \
                 WHERE dispatch_id = $1::uuid AND row_version = $2::bigint \
                 RETURNING {DISPATCH_COLUMNS}"
            ),
            vec![
                d.dispatch_id.to_string().into(),
                d.row_version.to_string().into(),
                target.as_str().into(),
                payment_id.map(|p| p.to_string()).into(),
                event_seq_delta.to_string().into(),
            ],
        ))
        .await
        .map_err(ProviderError::storage)?;
    row.map(|r| decode_dispatch(&r))
        .transpose()?
        .ok_or_else(|| ProviderError::version_conflict("provider_dispatches", d.dispatch_id))
}

/// Update the reconciliation disposition on a parked dispatch — fenced.
pub async fn set_reconciliation(
    tx: &DatabaseTransaction,
    d: &DispatchRow,
    rec: DispatchReconciliation,
) -> Result<DispatchRow, ProviderError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "UPDATE provider_dispatches SET reconciliation = $3::psp_dispatch_reconciliation, \
                 updated_at = NOW(), row_version = row_version + 1 \
                 WHERE dispatch_id = $1::uuid AND row_version = $2::bigint \
                 RETURNING {DISPATCH_COLUMNS}"
            ),
            vec![
                d.dispatch_id.to_string().into(),
                d.row_version.to_string().into(),
                rec.as_str().into(),
            ],
        ))
        .await
        .map_err(ProviderError::storage)?;
    row.map(|r| decode_dispatch(&r))
        .transpose()?
        .ok_or_else(|| ProviderError::version_conflict("provider_dispatches", d.dispatch_id))
}

/// Refresh the lease columns after a claim — fenced on row_version.
pub async fn set_dispatch_lease(
    tx: &DatabaseTransaction,
    d: &DispatchRow,
    owner: &str,
    fencing: i64,
    lease_ms: i64,
) -> Result<DispatchRow, ProviderError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "UPDATE provider_dispatches SET lease_owner = $3, fencing = $4::bigint, \
                 lease_ms = $5::bigint, updated_at = NOW(), \
                 row_version = row_version + 1 \
                 WHERE dispatch_id = $1::uuid AND row_version = $2::bigint \
                 RETURNING {DISPATCH_COLUMNS}"
            ),
            vec![
                d.dispatch_id.to_string().into(),
                d.row_version.to_string().into(),
                owner.into(),
                fencing.to_string().into(),
                lease_ms.to_string().into(),
            ],
        ))
        .await
        .map_err(ProviderError::storage)?;
    row.map(|r| decode_dispatch(&r))
        .transpose()?
        .ok_or_else(|| ProviderError::version_conflict("provider_dispatches", d.dispatch_id))
}

/// Clear the lease when the effect parks or resolves.
pub async fn clear_dispatch_lease(
    tx: &DatabaseTransaction,
    d: &DispatchRow,
) -> Result<DispatchRow, ProviderError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "UPDATE provider_dispatches SET lease_owner = NULL, fencing = NULL, \
                 lease_ms = NULL, updated_at = NOW(), \
                 row_version = row_version + 1 \
                 WHERE dispatch_id = $1::uuid AND row_version = $2::bigint \
                 RETURNING {DISPATCH_COLUMNS}"
            ),
            vec![
                d.dispatch_id.to_string().into(),
                d.row_version.to_string().into(),
            ],
        ))
        .await
        .map_err(ProviderError::storage)?;
    row.map(|r| decode_dispatch(&r))
        .transpose()?
        .ok_or_else(|| ProviderError::version_conflict("provider_dispatches", d.dispatch_id))
}

// ---------------------------------------------------------------------------
// provider events
// ---------------------------------------------------------------------------

fn decode_event(row: &sea_orm::QueryResult) -> Result<ProviderEventRow, ProviderError> {
    Ok(ProviderEventRow {
        provider_event_row_id: ru::req_uuid(row, "provider_event_row_id")?,
        entity_id: ru::req_uuid(row, "entity_id")?,
        connection_id: ru::req_uuid(row, "connection_id")?,
        dispatch_id: ru::opt_uuid(row, "dispatch_id")?,
        provider_event_id: ru::req_str(row, "provider_event_id")?,
        kind: ProviderEventKind::from_type(&format!(
            "payment.{}",
            ru::req_str(row, "kind")?.to_lowercase()
        ))
        .ok_or_else(|| ProviderError::dependency("decode:kind"))?,
        provider_ref: ru::opt_str(row, "provider_ref")?,
        amount: opt_decimal(row, "amount")?,
        currency: ru::opt_str(row, "currency")?,
        event_source: ru::req_str(row, "event_source")?,
        occurred_at: req_ts(row, "occurred_at")?,
        applied: EventApply::parse(&ru::req_str(row, "applied")?)
            .ok_or_else(|| ProviderError::dependency("decode:applied"))?,
        payment_id: ru::opt_uuid(row, "payment_id")?,
        work_item_id: ru::opt_uuid(row, "work_item_id")?,
        raw: opt_json(row, "raw")?.unwrap_or(serde_json::Value::Null),
        received_command_id: ru::req_uuid(row, "received_command_id")?,
        received_at: req_ts(row, "received_at")?,
    })
}

/// Claim + record one verified provider event. `applied` is computed by
/// the caller BEFORE insert (the row is append-only). Returns
/// `(row, claimed)` — `claimed=false` means the
/// `(entity, connection, provider_event_id)` UNIQUE already held the
/// event (exact replay under a different command key).
#[allow(clippy::too_many_arguments)]
pub async fn insert_event(
    tx: &DatabaseTransaction,
    ev: &ProviderEventRow,
) -> Result<Option<ProviderEventRow>, ProviderError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "INSERT INTO provider_events \
                 (provider_event_row_id, entity_id, connection_id, dispatch_id, \
                  provider_event_id, kind, provider_ref, amount, currency, \
                  event_source, occurred_at, applied, payment_id, work_item_id, \
                  raw, received_command_id) \
                 VALUES ($1::uuid, $2::uuid, $3::uuid, $4::uuid, $5, $6, $7, \
                  $8::numeric, $9, $10, $11::timestamptz, $12::psp_event_apply, $13::uuid, $14::uuid, \
                  $15::jsonb, $16::uuid) \
                 ON CONFLICT (entity_id, connection_id, provider_event_id) DO NOTHING \
                 RETURNING {EVENT_COLUMNS}"
            ),
            vec![
                ev.provider_event_row_id.to_string().into(),
                ev.entity_id.to_string().into(),
                ev.connection_id.to_string().into(),
                ev.dispatch_id.map(|d| d.to_string()).into(),
                ev.provider_event_id.clone().into(),
                ev.kind.as_str().into(),
                ev.provider_ref.clone().into(),
                ev.amount.map(|a| a.to_string()).into(),
                ev.currency.clone().into(),
                ev.event_source.clone().into(),
                ev.occurred_at.to_rfc3339().into(),
                ev.applied.as_str().into(),
                ev.payment_id.map(|p| p.to_string()).into(),
                ev.work_item_id.map(|w| w.to_string()).into(),
                ev.raw.to_string().into(),
                ev.received_command_id.to_string().into(),
            ],
        ))
        .await
        .map_err(ProviderError::storage)?;
    row.map(|r| decode_event(&r)).transpose()
}

// ---------------------------------------------------------------------------
// settlement reports + lines
// ---------------------------------------------------------------------------

fn decode_report(row: &sea_orm::QueryResult) -> Result<SettlementReportRow, ProviderError> {
    Ok(SettlementReportRow {
        report_row_id: ru::req_uuid(row, "report_row_id")?,
        entity_id: ru::req_uuid(row, "entity_id")?,
        connection_id: ru::req_uuid(row, "connection_id")?,
        provider_report_id: ru::req_str(row, "provider_report_id")?,
        content_sha256: ru::req_str(row, "content_sha256")?,
        generated_at: ru::req_str(row, "generated_at")?,
        entry_count: ru::req_str(row, "entry_count")?
            .parse()
            .map_err(|_| ProviderError::dependency("decode:entry_count"))?,
        status: ReportStatus::parse(&ru::req_str(row, "status")?)
            .ok_or_else(|| ProviderError::dependency("decode:report_status"))?,
        import_id: ru::opt_uuid(row, "import_id")?,
        staged_command_id: ru::req_uuid(row, "staged_command_id")?,
        landed_command_id: ru::opt_uuid(row, "landed_command_id")?,
        staged_at: req_ts(row, "staged_at")?,
        landed_at: ru::ts(row, "landed_at"),
        row_version: ru::req_str(row, "row_version")?
            .parse()
            .map_err(|_| ProviderError::dependency("decode:row_version"))?,
    })
}

/// Claim a report — `(entity, connection, provider_report_id)` UNIQUE.
/// Returns `(report, claimed)`. When the claim hits an existing row the
/// stored content_sha256 is compared by the caller (different bytes
/// under the same report id is a conflict, never an overwrite).
pub async fn insert_report(
    tx: &DatabaseTransaction,
    r: &SettlementReportRow,
) -> Result<Option<SettlementReportRow>, ProviderError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "INSERT INTO provider_settlement_reports \
                 (report_row_id, entity_id, connection_id, provider_report_id, \
                  content_sha256, generated_at, entry_count, status, \
                  staged_command_id) \
                 VALUES ($1::uuid, $2::uuid, $3::uuid, $4, $5, $6, $7, 'STAGED', $8::uuid) \
                 ON CONFLICT (entity_id, connection_id, provider_report_id) DO NOTHING \
                 RETURNING {REPORT_COLUMNS}"
            ),
            vec![
                r.report_row_id.to_string().into(),
                r.entity_id.to_string().into(),
                r.connection_id.to_string().into(),
                r.provider_report_id.clone().into(),
                r.content_sha256.clone().into(),
                r.generated_at.clone().into(),
                r.entry_count.into(),
                r.staged_command_id.to_string().into(),
            ],
        ))
        .await
        .map_err(ProviderError::storage)?;
    row.map(|x| decode_report(&x)).transpose()
}

pub async fn get_report(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    connection_id: Uuid,
    provider_report_id: &str,
) -> Result<Option<SettlementReportRow>, ProviderError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "SELECT {REPORT_COLUMNS} FROM provider_settlement_reports \
                 WHERE entity_id = $1::uuid AND connection_id = $2::uuid \
                   AND provider_report_id = $3"
            ),
            vec![
                entity_id.to_string().into(),
                connection_id.to_string().into(),
                provider_report_id.into(),
            ],
        ))
        .await
        .map_err(ProviderError::storage)?;
    row.map(|r| decode_report(&r)).transpose()
}

pub async fn get_report_for_update(
    tx: &DatabaseTransaction,
    report_row_id: Uuid,
) -> Result<Option<SettlementReportRow>, ProviderError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "SELECT {REPORT_COLUMNS} FROM provider_settlement_reports \
                 WHERE report_row_id = $1::uuid FOR UPDATE"
            ),
            vec![report_row_id.to_string().into()],
        ))
        .await
        .map_err(ProviderError::storage)?;
    row.map(|r| decode_report(&r)).transpose()
}

/// STAGED → LANDED — fenced on row_version; the import link stamps here.
pub async fn land_report(
    tx: &DatabaseTransaction,
    r: &SettlementReportRow,
    import_id: Uuid,
    command_id: Uuid,
) -> Result<SettlementReportRow, ProviderError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "UPDATE provider_settlement_reports SET status = 'LANDED', \
                 import_id = $3::uuid, landed_command_id = $4::uuid, \
                 landed_at = NOW(), row_version = row_version + 1 \
                 WHERE report_row_id = $1::uuid AND row_version = $2::bigint \
                 RETURNING {REPORT_COLUMNS}"
            ),
            vec![
                r.report_row_id.to_string().into(),
                r.row_version.to_string().into(),
                import_id.to_string().into(),
                command_id.to_string().into(),
            ],
        ))
        .await
        .map_err(ProviderError::storage)?;
    row.map(|x| decode_report(&x))
        .transpose()?
        .ok_or_else(|| {
            ProviderError::version_conflict("provider_settlement_reports", r.report_row_id)
        })
}

fn decode_line(row: &sea_orm::QueryResult) -> Result<SettlementLineRow, ProviderError> {
    Ok(SettlementLineRow {
        line_row_id: ru::req_uuid(row, "line_row_id")?,
        entity_id: ru::req_uuid(row, "entity_id")?,
        report_row_id: ru::req_uuid(row, "report_row_id")?,
        connection_id: ru::req_uuid(row, "connection_id")?,
        row_index: ru::req_str(row, "row_index")?
            .parse()
            .map_err(|_| ProviderError::dependency("decode:row_index"))?,
        provider_ref: ru::req_str(row, "provider_ref")?,
        kind: match ru::req_str(row, "kind")?.as_str() {
            "PAYOUT" => SettlementLineKind::Payout,
            "FEE" => SettlementLineKind::Fee,
            "CHARGE" => SettlementLineKind::Charge,
            "REFUND" => SettlementLineKind::Refund,
            "CHARGEBACK" => SettlementLineKind::Chargeback,
            _ => SettlementLineKind::Adjustment,
        },
        direction: ru::req_str(row, "direction")?,
        amount: req_decimal(row, "amount")?,
        currency: ru::req_str(row, "currency")?,
        booking_date: req_date(row, "booking_date")?,
        value_date: opt_date(row, "value_date")?,
        description: ru::req_str(row, "description")?,
        dispatch_id: ru::opt_uuid(row, "dispatch_id")?,
        payment_id: ru::opt_uuid(row, "payment_id")?,
        material_digest: ru::req_str(row, "material_digest")?,
        staged_row_id: ru::opt_uuid(row, "staged_row_id")?,
        bank_line_id: ru::opt_uuid(row, "bank_line_id")?,
        status: LineStatus::parse(&ru::req_str(row, "status")?)
            .ok_or_else(|| ProviderError::dependency("decode:line_status"))?,
        created_at: req_ts(row, "created_at")?,
    })
}

/// Stage one normalized settlement line. The provider_ref claim is
/// cross-report: `(entity, connection, provider_ref)` UNIQUE — a
/// redelivery under a new report dedupes onto the earlier line row and
/// returns `None`.
#[allow(clippy::too_many_arguments)]
pub async fn insert_line(
    tx: &DatabaseTransaction,
    l: &SettlementLineRow,
) -> Result<Option<SettlementLineRow>, ProviderError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "INSERT INTO provider_settlement_lines \
                 (line_row_id, entity_id, report_row_id, connection_id, row_index, \
                  provider_ref, kind, direction, amount, currency, booking_date, \
                  value_date, description, dispatch_id, payment_id, \
                  material_digest, status) \
                 VALUES ($1::uuid, $2::uuid, $3::uuid, $4::uuid, $5::bigint, $6, $7, $8, \
                  $9::numeric, $10, $11::date, $12::date, $13, $14::uuid, $15::uuid, \
                  $16, 'STAGED') \
                 ON CONFLICT (entity_id, connection_id, provider_ref) DO NOTHING \
                 RETURNING {LINE_COLUMNS}"
            ),
            vec![
                l.line_row_id.to_string().into(),
                l.entity_id.to_string().into(),
                l.report_row_id.to_string().into(),
                l.connection_id.to_string().into(),
                l.row_index.to_string().into(),
                l.provider_ref.clone().into(),
                l.kind.as_str().into(),
                l.direction.clone().into(),
                l.amount.to_string().into(),
                l.currency.clone().into(),
                l.booking_date.to_db_string().into(),
                l.value_date.map(|d| d.to_db_string()).into(),
                l.description.clone().into(),
                l.dispatch_id.map(|d| d.to_string()).into(),
                l.payment_id.map(|p| p.to_string()).into(),
                l.material_digest.clone().into(),
            ],
        ))
        .await
        .map_err(ProviderError::storage)?;
    row.map(|x| decode_line(&x)).transpose()
}

/// An earlier claim of the same `(entity, connection, provider_ref)` —
/// used to compare material on redelivery.
pub async fn get_line_by_ref(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    connection_id: Uuid,
    provider_ref: &str,
) -> Result<Option<SettlementLineRow>, ProviderError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "SELECT {LINE_COLUMNS} FROM provider_settlement_lines \
                 WHERE entity_id = $1::uuid AND connection_id = $2::uuid \
                   AND provider_ref = $3"
            ),
            vec![
                entity_id.to_string().into(),
                connection_id.to_string().into(),
                provider_ref.into(),
            ],
        ))
        .await
        .map_err(ProviderError::storage)?;
    row.map(|r| decode_line(&r)).transpose()
}

pub async fn lines_of_report(
    tx: &DatabaseTransaction,
    report_row_id: Uuid,
) -> Result<Vec<SettlementLineRow>, ProviderError> {
    let rows = tx
        .query_all(ru::stmt(
            &format!(
                "SELECT {LINE_COLUMNS} FROM provider_settlement_lines \
                 WHERE report_row_id = $1::uuid ORDER BY row_index"
            ),
            vec![report_row_id.to_string().into()],
        ))
        .await
        .map_err(ProviderError::storage)?;
    rows.iter().map(decode_line).collect()
}

/// After the K01 commit — write back the landed bank-line link and move
/// the line to its terminal status (`LANDED` or `DUPLICATE` when the
/// bank-side identity deduped onto an earlier line).
pub async fn settle_line(
    tx: &DatabaseTransaction,
    l: &SettlementLineRow,
    staged_row_id: Uuid,
    bank_line_id: Option<Uuid>,
    status: LineStatus,
) -> Result<(), ProviderError> {
    let res = tx
        .execute(ru::stmt(
            "UPDATE provider_settlement_lines SET staged_row_id = $2::uuid, \
             bank_line_id = $3::uuid, status = $4::psp_settlement_line_status \
             WHERE line_row_id = $1::uuid AND status = 'STAGED'",
            vec![
                l.line_row_id.to_string().into(),
                staged_row_id.to_string().into(),
                bank_line_id.map(|b| b.to_string()).into(),
                status.as_str().into(),
            ],
        ))
        .await
        .map_err(ProviderError::storage)?;
    if res.rows_affected() == 0 {
        return Err(ProviderError::version_conflict(
            "provider_settlement_lines",
            l.line_row_id,
        ));
    }
    Ok(())
}
