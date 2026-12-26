//! What a customer receives (spec `.kiro/specs/suite-docs-email-reports/`): the
//! sender's details, the PDF, the link and the email for one issued document or
//! statement, and the reminders about what is still owed.
//!
//! Nothing here posts to the ledger. Everything a customer sees is built from
//! records frozen when the document was issued, never from live master data.

pub mod dunning;
pub mod image;
pub mod links;
pub mod load;
pub mod message;
pub mod outbound;
pub mod pay;
pub mod pdf;
pub mod preferences;
pub mod presentation;
pub mod printed;
pub mod profile;
pub mod reminders;
pub mod statement;
pub mod view;

use sea_orm::{ConnectionTrait, DatabaseTransaction, DbBackend, Statement, Value as Bind};
use serde_json::Value;
use uuid::Uuid;

use super::authorization::ResolvedExecutionContext;
use super::commands::envelope::{CommandEnvelope, CommandTarget};
use super::commands::error::CommandError;
use super::commands::types::{BusinessId, NewEffect, OutcomeKind};

pub(crate) fn require(
    ctx: &ResolvedExecutionContext,
    capability: &str,
) -> Result<(), CommandError> {
    if !ctx.has_capability(capability) {
        return Err(CommandError::forbidden(format!("capability:{capability}")));
    }
    Ok(())
}

pub(crate) fn envelope(
    ctx: &ResolvedExecutionContext,
    operation: &str,
    idempotency_key: &str,
    payload: Value,
    target: Option<(&str, String)>,
) -> CommandEnvelope {
    CommandEnvelope {
        command_type: operation.to_string(),
        contract_version: 1,
        idempotency_key: idempotency_key.to_string(),
        entity_id: ctx.entity_id(),
        book_id: ctx.book_id(),
        target: target.map(|(kind, id)| CommandTarget {
            resource_kind: kind.to_string(),
            resource_id: id,
            expected_version: None,
        }),
        payload,
        source_refs: vec![],
        correlation_id: ctx.correlation_id().map(str::to_string),
        causation_id: ctx.causation_id().map(str::to_string),
        approval_id: None,
        policy_revision: None,
        claim_id: None,
        posting: None,
    }
}

/// The one record a command changed, as the receipt names it.
pub(crate) fn changed(
    kind: &str,
    effect: &str,
    id: impl std::fmt::Display,
) -> (Vec<BusinessId>, Vec<NewEffect>) {
    let id = id.to_string();
    (
        vec![BusinessId {
            kind: kind.to_string(),
            id: id.clone(),
        }],
        vec![NewEffect {
            effect_kind: effect.to_string(),
            effect_key: format!("{kind}:{id}"),
            target_book_id: None,
            target: Some(id.clone()),
            request_digest: None,
            outcome: OutcomeKind::Succeeded,
            result_ref: Some(id),
        }],
    )
}

pub(crate) fn stmt(sql: &str, params: Vec<Bind>) -> Statement {
    Statement::from_sql_and_values(DbBackend::Postgres, sql, params)
}

pub(crate) fn id(value: &Uuid) -> Bind {
    value.to_string().into()
}

/// Rows as JSON objects, in the query's own order.
pub(crate) async fn rows(
    tx: &DatabaseTransaction,
    sql: &str,
    params: Vec<Bind>,
) -> Result<Vec<Value>, sea_orm::DbErr> {
    tx.query_all(stmt(
        &format!("SELECT to_jsonb(t)::text AS j FROM ({sql}) t"),
        params,
    ))
    .await?
    .iter()
    .map(|row| {
        let text: String = row.try_get("", "j")?;
        serde_json::from_str(&text).map_err(|e| sea_orm::DbErr::Type(e.to_string()))
    })
    .collect()
}

pub(crate) async fn row(
    tx: &DatabaseTransaction,
    sql: &str,
    params: Vec<Bind>,
) -> Result<Option<Value>, sea_orm::DbErr> {
    Ok(rows(tx, sql, params).await?.into_iter().next())
}

/// Whether the tables of this module exist. They always do on a migrated
/// workspace; module-DDL test fixtures do not create them, and a shared path
/// (issue, dispatch, delivery) then does what it did before this module.
pub(crate) async fn table_exists(
    tx: &DatabaseTransaction,
    table: &str,
) -> Result<bool, sea_orm::DbErr> {
    Ok(tx
        .query_one(stmt(
            "SELECT to_regclass($1) IS NOT NULL AS has",
            vec![table.into()],
        ))
        .await?
        .map(|r| r.try_get::<bool>("", "has"))
        .transpose()?
        .unwrap_or(false))
}

/// A text field of a JSON object, `None` when absent, null or empty.
pub(crate) fn text<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key)?.as_str().filter(|s| !s.is_empty())
}
