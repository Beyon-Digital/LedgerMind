//! Setting up a workspace's books (spec `suite-payments-onboarding-workbench`,
//! stream 5): the country starter chart on request, opening balances, the
//! setup checklist and applying a firm's template.
//!
//! Every write here is one command through `uow::execute`, so it has a receipt
//! and an audit row in the transaction that makes the change. Reads are plain
//! functions over the caller's read transaction.

pub mod checklist;
pub mod choices;
pub mod opening;
pub mod starter_chart;
pub mod template;

use sea_orm::{ConnectionTrait, DatabaseBackend, DatabaseTransaction, Statement};
use uuid::Uuid;

use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::envelope::{CommandEnvelope, CommandTarget, PostingScope};
use crate::finance::commands::error::CommandError;
use crate::finance::commands::types::BusinessId;

pub(crate) fn stmt(sql: &str, values: Vec<sea_orm::Value>) -> Statement {
    Statement::from_sql_and_values(DatabaseBackend::Postgres, sql, values)
}

pub(crate) fn require(
    ctx: &ResolvedExecutionContext,
    capability: &str,
) -> Result<(), CommandError> {
    if ctx.has_capability(capability) {
        Ok(())
    } else {
        Err(CommandError::forbidden(format!("capability:{capability}")))
    }
}

/// Require at least one of `capabilities`.
pub(crate) fn require_any(
    ctx: &ResolvedExecutionContext,
    capabilities: &[&str],
) -> Result<(), CommandError> {
    if capabilities.iter().any(|c| ctx.has_capability(c)) {
        Ok(())
    } else {
        Err(CommandError::forbidden(format!(
            "capability:{}",
            capabilities.join("|")
        )))
    }
}

pub(crate) fn envelope(
    ctx: &ResolvedExecutionContext,
    operation: &str,
    idempotency_key: &str,
    payload: serde_json::Value,
    target: Option<CommandTarget>,
    posting: Option<PostingScope>,
) -> CommandEnvelope {
    CommandEnvelope {
        command_type: operation.to_string(),
        contract_version: 1,
        idempotency_key: idempotency_key.to_string(),
        entity_id: ctx.entity_id(),
        book_id: ctx.book_id(),
        target,
        payload,
        source_refs: vec![],
        correlation_id: ctx.correlation_id().map(str::to_string),
        causation_id: ctx.causation_id().map(str::to_string),
        approval_id: None,
        policy_revision: None,
        claim_id: None,
        posting,
    }
}

pub(crate) fn business_id(kind: &str, id: impl std::fmt::Display) -> BusinessId {
    BusinessId {
        kind: kind.to_string(),
        id: id.to_string(),
    }
}

/// The workspace's country and business type, as provisioning recorded them.
pub(crate) async fn preferences(
    tx: &DatabaseTransaction,
) -> Result<Option<(String, String)>, sea_orm::DbErr> {
    let Some(row) = tx
        .query_one(stmt(
            "SELECT country, business_type FROM workspace_preferences WHERE singleton = TRUE",
            vec![],
        ))
        .await?
    else {
        return Ok(None);
    };
    Ok(Some((
        row.try_get("", "country")?,
        row.try_get("", "business_type")?,
    )))
}

/// A UUID a command derives for a row it writes, so a replay names the same
/// row.
pub(crate) fn derived_id(namespace: &str, command_id: &Uuid, slot: &str) -> Uuid {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(namespace.as_bytes());
    hasher.update(b"\0");
    hasher.update(command_id.as_bytes());
    hasher.update(b"\0");
    hasher.update(slot.as_bytes());
    let digest = hasher.finalize();
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&digest[..16]);
    bytes[6] = (bytes[6] & 0x0f) | 0x50;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    Uuid::from_bytes(bytes)
}
