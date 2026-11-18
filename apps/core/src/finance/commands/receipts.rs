//! `command_receipts` row layer — the idempotency surface (handoff §6.3–6.4
//! step 4/6, contracts/v1/command-envelope.md).
//!
//! The claim protocol:
//!
//! 1. `INSERT … ON CONFLICT (operation, idempotency_key) DO NOTHING` — the
//!    unique index is the linearization point. A racing same-key submission
//!    sees no row and proceeds to step 2.
//! 2. `SELECT … FOR UPDATE` on the same key blocks until the racing
//!    transaction commits (terminal receipt → replay) or rolls back (row
//!    gone → the loop re-INSERTs and the waiter becomes the owner).
//!
//! A committed receipt is ALWAYS terminal — state is inserted `RECEIVED`
//! and finalized in the same transaction; `RECEIVED` visible after the row
//! lock clears is an anomaly surfaced as RETRYABLE_CONFLICT.

use sea_orm::{ConnectionTrait, DatabaseTransaction, DbBackend, Statement};
use uuid::Uuid;

use super::envelope::CommandEnvelope;
use super::error::CommandError;
use super::types::{CommandReceipt, ReceiptState};

const COLUMNS: &str = "command_id::text AS command_id, operation, \
 contract_version::text AS contract_version, idempotency_key, payload_digest, \
 principal_kind, \
 principal_id::text AS principal_id, membership_id::text AS membership_id, \
 entity_id::text AS entity_id, book_id::text AS book_id, claim_id::text AS claim_id, \
 channel, state::text AS state, result::text AS result, error_code, \
 error_reason, business_ids::text AS business_ids, \
 correlation_id, causation_id, created_at, completed_at";

/// Columns the claim INSERT carries.
pub struct NewReceipt {
    pub command_id: Uuid,
    pub operation: String,
    pub contract_version: i32,
    pub idempotency_key: String,
    pub payload_digest: String,
    pub principal_kind: String,
    pub principal_id: Uuid,
    pub membership_id: Option<Uuid>,
    pub entity_id: Uuid,
    pub book_id: Option<Uuid>,
    pub claim_id: Option<Uuid>,
    pub channel: String,
    pub correlation_id: Option<String>,
    pub causation_id: Option<String>,
}

pub enum ClaimOutcome {
    /// This transaction now owns the fresh receipt row — execute.
    Claimed,
    /// A row already exists for (operation, key) — evaluate it.
    Existing(Box<CommandReceipt>),
}

/// Unlocked read — the replay fast-path (§6.4 "claim or read").
pub async fn read_receipt(
    tx: &DatabaseTransaction,
    operation: &str,
    idempotency_key: &str,
) -> Result<Option<CommandReceipt>, CommandError> {
    let row = tx
        .query_one(stmt(
            &format!(
                "SELECT {COLUMNS} FROM command_receipts \
                 WHERE operation = $1 AND idempotency_key = $2"
            ),
            [operation.into(), idempotency_key.into()].to_vec(),
        ))
        .await
        .map_err(CommandError::storage)?;
    row.as_ref().map(decode).transpose()
}

/// Locked read — blocks behind a racing owner until its transaction ends.
async fn read_receipt_for_update(
    tx: &DatabaseTransaction,
    operation: &str,
    idempotency_key: &str,
) -> Result<Option<CommandReceipt>, CommandError> {
    let row = tx
        .query_one(stmt(
            &format!(
                "SELECT {COLUMNS} FROM command_receipts \
                 WHERE operation = $1 AND idempotency_key = $2 FOR UPDATE"
            ),
            [operation.into(), idempotency_key.into()].to_vec(),
        ))
        .await
        .map_err(CommandError::storage)?;
    row.as_ref().map(decode).transpose()
}

/// Receipt resolution by stable identity — §6.4 step 12 (uncertain-commit
/// recovery) and the `/commands/{id}` surface.
pub async fn get_receipt(
    tx: &DatabaseTransaction,
    command_id: Uuid,
) -> Result<Option<CommandReceipt>, CommandError> {
    let row = tx
        .query_one(stmt(
            &format!("SELECT {COLUMNS} FROM command_receipts WHERE command_id = $1::uuid"),
            [command_id.to_string().into()].to_vec(),
        ))
        .await
        .map_err(CommandError::storage)?;
    row.as_ref().map(decode).transpose()
}

/// The claim race (§6.4 step 4). The insert deliberately names no conflict
/// target: `command_id` is a deterministic hash of the tenant, operation,
/// key and payload digest, so racing same-key lanes collide on BOTH the
/// primary key and the `(operation, idempotency_key)` unique index, and
/// Postgres raises (rather than skips) a violation on an index that is not
/// the named arbiter. Without a target every collision is a no-op and the
/// loser reads the winner's row below. `Claimed` = this transaction inserted the
/// row and owns execution; `Existing` = the locked row evaluation decides
/// replay/conflict/denial. Bounded re-claim attempts cover the
/// winner-rolled-back interleave.
pub async fn claim_receipt(
    tx: &DatabaseTransaction,
    new: &NewReceipt,
) -> Result<ClaimOutcome, CommandError> {
    for _ in 0..4 {
        let claimed = tx
            .query_one(stmt(
                "INSERT INTO command_receipts \
                 (command_id, operation, contract_version, idempotency_key, \
                  payload_digest, principal_kind, principal_id, membership_id, \
                  entity_id, book_id, claim_id, channel, state, business_ids, \
                  correlation_id, causation_id) \
                 VALUES ($1::uuid, $2, $3, $4, $5, $6, $7::uuid, $8::uuid, \
                  $9::uuid, $10::uuid, $11::uuid, $12, 'RECEIVED', '[]'::jsonb, \
                  $13, $14) \
                 ON CONFLICT DO NOTHING \
                 RETURNING command_id::text AS command_id",
                [
                    new.command_id.to_string().into(),
                    new.operation.clone().into(),
                    new.contract_version.into(),
                    new.idempotency_key.clone().into(),
                    new.payload_digest.clone().into(),
                    new.principal_kind.clone().into(),
                    new.principal_id.to_string().into(),
                    new.membership_id.map(|m| m.to_string()).into(),
                    new.entity_id.to_string().into(),
                    new.book_id.map(|b| b.to_string()).into(),
                    new.claim_id.map(|c| c.to_string()).into(),
                    new.channel.clone().into(),
                    new.correlation_id.clone().into(),
                    new.causation_id.clone().into(),
                ]
                .to_vec(),
            ))
            .await
            .map_err(CommandError::storage)?;
        if claimed.is_some() {
            return Ok(ClaimOutcome::Claimed);
        }
        match read_receipt_for_update(tx, &new.operation, &new.idempotency_key).await? {
            Some(existing) => return Ok(ClaimOutcome::Existing(Box::new(existing))),
            // The winner rolled back — the key is free; loop to re-claim.
            None => continue,
        }
    }
    Err(CommandError::retryable("receipt_claim_exhausted"))
}

/// Build the fresh receipt row for a command about to execute.
pub fn new_receipt(
    envelope: &CommandEnvelope,
    ctx: &crate::finance::authorization::ResolvedExecutionContext,
    command_id: Uuid,
    payload_digest: &str,
) -> NewReceipt {
    NewReceipt {
        command_id,
        operation: envelope.operation(),
        contract_version: envelope.contract_version as i32,
        idempotency_key: envelope.idempotency_key.clone(),
        payload_digest: payload_digest.to_string(),
        principal_kind: ctx.principal().kind_str().to_string(),
        principal_id: ctx.principal().id(),
        membership_id: Some(ctx.membership_id()),
        entity_id: ctx.entity_id(),
        book_id: envelope.effective_book(ctx),
        claim_id: envelope.claim_id,
        channel: ctx.channel().as_str().to_string(),
        correlation_id: envelope
            .correlation_id
            .clone()
            .or_else(|| ctx.correlation_id().map(str::to_string)),
        causation_id: envelope
            .causation_id
            .clone()
            .or_else(|| ctx.causation_id().map(str::to_string)),
    }
}

/// Finalize the receipt with the recorded outcome — same transaction as
/// the effects + audit, so the commit is atomic (§6.4 step 10).
pub async fn finalize_receipt(
    tx: &DatabaseTransaction,
    command_id: Uuid,
    outcome: &super::types::HandlerOutcome,
    business_ids: serde_json::Value,
) -> Result<CommandReceipt, CommandError> {
    tx.execute(stmt(
        "UPDATE command_receipts SET state = $2::command_state, result = $3::jsonb, error_code = $4, \
         error_reason = $5, business_ids = $6::jsonb, completed_at = NOW() \
         WHERE command_id = $1::uuid",
        [
            command_id.to_string().into(),
            outcome.outcome.as_str().into(),
            outcome.result.to_string().into(),
            outcome.error_code.clone().into(),
            outcome.error_reason.clone().into(),
            business_ids.to_string().into(),
        ]
        .to_vec(),
    ))
    .await
    .map_err(CommandError::storage)?;
    get_receipt(tx, command_id)
        .await?
        .ok_or_else(|| CommandError::dependency("receipt_finalize_readback"))
}

/// Record the claim binding on the receipt — the P05 integration point
/// (§19.1: "record its ID in the tenant command receipt").
pub async fn bind_claim(
    tx: &DatabaseTransaction,
    command_id: Uuid,
    claim_id: Uuid,
) -> Result<(), CommandError> {
    tx.execute(stmt(
        "UPDATE command_receipts SET claim_id = $2::uuid WHERE command_id = $1::uuid",
        [command_id.to_string().into(), claim_id.to_string().into()].to_vec(),
    ))
    .await
    .map_err(CommandError::storage)?;
    Ok(())
}

fn decode(row: &sea_orm::QueryResult) -> Result<CommandReceipt, CommandError> {
    let get = |col: &str| -> Result<String, CommandError> {
        row.try_get::<String>("", col)
            .map_err(CommandError::storage)
    };
    let get_opt = |col: &str| -> Result<Option<String>, CommandError> {
        row.try_get::<Option<String>>("", col)
            .map_err(CommandError::storage)
    };
    let parse_uuid = |s: &str, what: &str| -> Result<Uuid, CommandError> {
        Uuid::parse_str(s).map_err(|_| CommandError::dependency(format!("{what}_decode")))
    };
    let state_raw = get("state")?;
    let created = row
        .try_get::<Option<chrono::DateTime<chrono::Utc>>>("", "created_at")
        .ok()
        .flatten();
    let completed = row
        .try_get::<Option<chrono::DateTime<chrono::Utc>>>("", "completed_at")
        .ok()
        .flatten();
    let result = get_opt("result")?
        .map(|s| serde_json::from_str::<serde_json::Value>(&s).unwrap_or(serde_json::Value::Null));
    let business_ids = get_opt("business_ids")?
        .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
        .unwrap_or_else(|| serde_json::json!([]));
    Ok(CommandReceipt {
        command_id: parse_uuid(&get("command_id")?, "command_id")?,
        operation: get("operation")?,
        contract_version: get("contract_version")?.parse().unwrap_or(0),
        idempotency_key: get("idempotency_key")?,
        payload_digest: get("payload_digest")?,
        principal_kind: get("principal_kind")?,
        principal_id: parse_uuid(&get("principal_id")?, "principal_id")?,
        membership_id: get_opt("membership_id")?
            .map(|s| parse_uuid(&s, "membership_id"))
            .transpose()?,
        entity_id: parse_uuid(&get("entity_id")?, "entity_id")?,
        book_id: get_opt("book_id")?
            .map(|s| parse_uuid(&s, "book_id"))
            .transpose()?,
        claim_id: get_opt("claim_id")?
            .map(|s| parse_uuid(&s, "claim_id"))
            .transpose()?,
        channel: get("channel")?,
        state: ReceiptState::parse(&state_raw)
            .ok_or_else(|| CommandError::dependency("receipt_state_decode"))?,
        result,
        error_code: get_opt("error_code")?,
        error_reason: get_opt("error_reason")?,
        business_ids,
        correlation_id: get_opt("correlation_id")?,
        causation_id: get_opt("causation_id")?,
        created_at: created,
        completed_at: completed,
    })
}

fn stmt(sql: &str, params: Vec<sea_orm::Value>) -> Statement {
    Statement::from_sql_and_values(DbBackend::Postgres, sql, params)
}
