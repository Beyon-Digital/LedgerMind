//! `command_audit_events` — append-only audit for accepted, denied, and
//! replayed commands (handoff §6.3–6.4, contracts/v1/command-envelope.md).
//!
//! Every audit row carries the full authorization + execution context:
//! who (principal/membership), what scope (tenant/entity/book), the claim
//! binding, the phase of the §6.4 sequence the row was emitted at, the
//! truthful outcome, and the handler-supplied before/after state digests.
//!
//! Denied-attempt rows can persist *independently* (their own transaction,
//! `command_id` unset) — a rejected command may leave no receipt, but its
//! denial is still a durable fact. They never masquerade as a successful
//! financial audit: `outcome` is always `DENIED` for them.

use sea_orm::{ConnectionTrait, DatabaseTransaction, DbBackend, Statement};
use uuid::Uuid;

use super::error::CommandError;
use super::types::{AuditEvent, OutcomeKind};

/// Columns an audit INSERT carries — all nullable context fields are
/// optional so denied-attempt rows can stand alone.
pub struct NewAudit {
    pub audit_id: Uuid,
    pub command_id: Option<Uuid>,
    pub phase: &'static str,
    pub outcome: OutcomeKind,
    pub operation: Option<String>,
    pub idempotency_key: Option<String>,
    pub payload_digest: Option<String>,
    pub principal_kind: Option<String>,
    pub principal_id: Option<Uuid>,
    pub membership_id: Option<Uuid>,
    pub entity_id: Option<Uuid>,
    pub book_id: Option<Uuid>,
    pub tenant_id: Option<Uuid>,
    pub channel: Option<String>,
    pub claim_id: Option<Uuid>,
    pub error_code: Option<String>,
    pub error_reason: Option<String>,
    pub state_before_digest: Option<String>,
    pub state_after_digest: Option<String>,
    pub correlation_id: Option<String>,
    pub causation_id: Option<String>,
    pub detail: Option<serde_json::Value>,
}

/// Append one audit row inside an existing transaction — committed
/// atomically with the receipt/effects for execution outcomes, or with the
/// replay read for replays.
pub async fn append_audit(
    tx: &DatabaseTransaction,
    row: &NewAudit,
) -> Result<(), CommandError> {
    tx.execute(stmt(
        "INSERT INTO command_audit_events \
         (audit_id, command_id, phase, outcome, operation, idempotency_key, \
          payload_digest, principal_kind, principal_id, membership_id, \
          entity_id, book_id, tenant_id, channel, claim_id, error_code, \
          error_reason, state_before_digest, state_after_digest, \
          correlation_id, causation_id, detail) \
         VALUES ($1::uuid, $2::uuid, $3, $4::command_outcome, $5, $6, $7, $8, $9::uuid, \
          $10::uuid, $11::uuid, $12::uuid, $13::uuid, $14, $15::uuid, $16, \
          $17, $18, $19, $20, $21, $22::jsonb)",
        [
            row.audit_id.to_string().into(),
            row.command_id.map(|c| c.to_string()).into(),
            row.phase.into(),
            row.outcome.as_str().into(),
            row.operation.clone().into(),
            row.idempotency_key.clone().into(),
            row.payload_digest.clone().into(),
            row.principal_kind.clone().into(),
            row.principal_id.map(|p| p.to_string()).into(),
            row.membership_id.map(|m| m.to_string()).into(),
            row.entity_id.map(|e| e.to_string()).into(),
            row.book_id.map(|b| b.to_string()).into(),
            row.tenant_id.map(|t| t.to_string()).into(),
            row.channel.clone().into(),
            row.claim_id.map(|c| c.to_string()).into(),
            row.error_code.clone().into(),
            row.error_reason.clone().into(),
            row.state_before_digest.clone().into(),
            row.state_after_digest.clone().into(),
            row.correlation_id.clone().into(),
            row.causation_id.clone().into(),
            row.detail
                .as_ref()
                .map(|d| d.to_string())
                .unwrap_or_else(|| "null".to_string())
                .into(),
        ]
        .to_vec(),
    ))
    .await
    .map_err(CommandError::storage)?;
    Ok(())
}

const COLUMNS: &str = "audit_id::text AS audit_id, command_id::text AS command_id, \
 phase, outcome::text AS outcome, operation, idempotency_key, payload_digest, \
 principal_kind, principal_id::text AS principal_id, \
 membership_id::text AS membership_id, entity_id::text AS entity_id, \
 book_id::text AS book_id, tenant_id::text AS tenant_id, channel, \
 claim_id::text AS claim_id, error_code, error_reason, state_before_digest, \
 state_after_digest, correlation_id, causation_id, detail::text AS detail, \
 recorded_at";

/// Audit rows for one command — replay/recovery completeness checks and
/// the `/commands/{id}` audit surface.
pub async fn list_audit_for_command(
    tx: &DatabaseTransaction,
    command_id: Uuid,
) -> Result<Vec<AuditEvent>, CommandError> {
    let rows = tx
        .query_all(stmt(
            &format!(
                "SELECT {COLUMNS} FROM command_audit_events \
                 WHERE command_id = $1::uuid ORDER BY recorded_at, audit_id"
            ),
            [command_id.to_string().into()].to_vec(),
        ))
        .await
        .map_err(CommandError::storage)?;
    rows.iter().map(decode).collect()
}

fn decode(row: &sea_orm::QueryResult) -> Result<AuditEvent, CommandError> {
    let get_opt = |col: &str| -> Result<Option<String>, CommandError> {
        row.try_get::<Option<String>>("", col)
            .map_err(CommandError::storage)
    };
    let parse_uuid_opt = |s: Option<String>, what: &str| -> Result<Option<Uuid>, CommandError> {
        s.map(|v| {
            Uuid::parse_str(&v).map_err(|_| CommandError::dependency(format!("{what}_decode")))
        })
        .transpose()
    };
    let outcome_raw = get_opt("outcome")?.unwrap_or_default();
    Ok(AuditEvent {
        audit_id: parse_uuid_opt(get_opt("audit_id")?, "audit_id")?
            .ok_or_else(|| CommandError::dependency("audit_id_decode"))?,
        command_id: parse_uuid_opt(get_opt("command_id")?, "command_id")?,
        phase: get_opt("phase")?.unwrap_or_default(),
        outcome: OutcomeKind::parse(&outcome_raw)
            .ok_or_else(|| CommandError::dependency("audit_outcome_decode"))?,
        operation: get_opt("operation")?,
        idempotency_key: get_opt("idempotency_key")?,
        payload_digest: get_opt("payload_digest")?,
        principal_kind: get_opt("principal_kind")?,
        principal_id: parse_uuid_opt(get_opt("principal_id")?, "principal_id")?,
        membership_id: parse_uuid_opt(get_opt("membership_id")?, "membership_id")?,
        entity_id: parse_uuid_opt(get_opt("entity_id")?, "entity_id")?,
        book_id: parse_uuid_opt(get_opt("book_id")?, "book_id")?,
        tenant_id: parse_uuid_opt(get_opt("tenant_id")?, "tenant_id")?,
        channel: get_opt("channel")?,
        claim_id: parse_uuid_opt(get_opt("claim_id")?, "claim_id")?,
        error_code: get_opt("error_code")?,
        error_reason: get_opt("error_reason")?,
        state_before_digest: get_opt("state_before_digest")?,
        state_after_digest: get_opt("state_after_digest")?,
        correlation_id: get_opt("correlation_id")?,
        causation_id: get_opt("causation_id")?,
        detail: get_opt("detail")?
            .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok()),
        recorded_at: row
            .try_get::<Option<chrono::DateTime<chrono::Utc>>>("", "recorded_at")
            .ok()
            .flatten(),
    })
}

fn stmt(sql: &str, params: Vec<sea_orm::Value>) -> Statement {
    Statement::from_sql_and_values(DbBackend::Postgres, sql, params)
}
