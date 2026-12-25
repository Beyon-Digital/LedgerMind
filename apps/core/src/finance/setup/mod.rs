//! Setting up a workspace's books (spec `suite-payments-onboarding-workbench`,
//! stream 5): the country starter chart on request, opening balances, the
//! setup checklist and applying a firm's template.
//!
//! Every write here is one command through `uow::execute`, so it has a receipt
//! and an audit row in the transaction that makes the change. Reads are plain
//! functions over the caller's read transaction.

pub mod starter_chart;

use sea_orm::{ConnectionTrait, DatabaseBackend, DatabaseTransaction, Statement};

use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::envelope::{CommandEnvelope, CommandTarget, PostingScope};
use crate::finance::commands::error::CommandError;
use crate::finance::commands::types::BusinessId;

pub(crate) fn stmt(sql: &str, values: Vec<sea_orm::Value>) -> Statement {
    Statement::from_sql_and_values(DatabaseBackend::Postgres, sql, values)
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
