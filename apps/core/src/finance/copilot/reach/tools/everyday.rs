//! What the everyday write tools (issue, post, record, categorise, apply, edit;
//! ADR-0011, 8 December 2026) share: one read that yields either the facts or a
//! plain refusal, the books' names for things, and the version binding.

use sea_orm::{ConnectionTrait, DatabaseTransaction, DbBackend, Statement, Value as DbValue};
use uuid::Uuid;

use super::super::tool::{BoxFut, ReachError};
use super::submissions::unavailable;
use crate::db::DbRegistry;
use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::error::CommandError;
use crate::finance::context;
use crate::finance::copilot::act_gate::ObserveFn;
use crate::finance::copilot::grounding::resolver::read_tx;
use crate::finance::copilot::grounding::GroundingError;
use crate::finance::workflow::types::ObservedFacts;

/// A read's answer: the value, or why the write cannot be offered (a sentence
/// that is safe for the model).
pub(super) type Checked<T> = Result<T, String>;

/// An infrastructure failure inside a read. The domain errors carry no
/// `Display`; the text stays in the server log.
pub(super) fn broken(e: impl std::fmt::Debug) -> GroundingError {
    GroundingError::dependency(format!("{e:?}"))
}

/// Run one read for staging.
pub(super) async fn look<T, F>(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    f: F,
) -> Result<T, ReachError>
where
    T: Send + 'static,
    F: Send
        + 'static
        + for<'c> FnOnce(&'c DatabaseTransaction) -> BoxFut<'c, Result<Checked<T>, GroundingError>>,
{
    match read_tx(registry, ctx, f).await {
        Ok((Ok(value), _)) => Ok(value),
        Ok((Err(why), _)) => Err(ReachError::Invalid(why)),
        Err(e) => {
            tracing::warn!(error = %e, "everyday tool read failed");
            Err(unavailable())
        }
    }
}

/// The read an execution needs before its command (the version the domain
/// expects); the approval's own version check is what makes it safe.
pub(super) fn unread(e: ReachError) -> CommandError {
    CommandError::retryable(format!("record_read:{e}"))
}

/// The book every everyday write goes to.
pub(super) fn main_book(ctx: &ResolvedExecutionContext) -> Result<Uuid, ReachError> {
    ctx.book_id()
        .ok_or_else(|| ReachError::Invalid("the workspace has no main book".into()))
}

pub(super) fn statement(sql: &str, values: Vec<DbValue>) -> Statement {
    Statement::from_sql_and_values(DbBackend::Postgres, sql, values)
}

/// The workspace's own currency.
pub(super) async fn base_currency(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
) -> Result<String, GroundingError> {
    context::get_entity_profile(tx, entity_id)
        .await
        .map_err(broken)?
        .map(|p| p.functional_currency.to_string())
        .ok_or_else(|| broken("entity_profile_missing"))
}

/// A ledger account as a person reads it.
pub(super) struct ChartAccount {
    pub number: String,
    pub name: String,
    pub kind: String,
    pub active: bool,
}

pub(super) async fn chart_account(
    tx: &DatabaseTransaction,
    account_id: Uuid,
) -> Result<Option<ChartAccount>, GroundingError> {
    let row = tx
        .query_one(statement(
            "SELECT account_number::text AS number, account_name::text AS name, \
                    account_type::text AS kind, is_active \
             FROM chart_of_accounts WHERE id = $1::uuid",
            vec![account_id.to_string().into()],
        ))
        .await?;
    row.map(|r| {
        Ok(ChartAccount {
            number: r.try_get("", "number")?,
            name: r.try_get("", "name")?,
            kind: r.try_get("", "kind")?,
            active: r.try_get("", "is_active")?,
        })
    })
    .transpose()
}

pub(super) async fn party_name(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    party_id: Uuid,
) -> Result<Option<String>, GroundingError> {
    let row = tx
        .query_one(statement(
            "SELECT display_name FROM parties WHERE party_id = $1::uuid AND entity_id = $2::uuid",
            vec![party_id.to_string().into(), entity_id.to_string().into()],
        ))
        .await?;
    Ok(row.and_then(|r| r.try_get::<String>("", "display_name").ok()))
}

/// Is the period holding `date` in `book` open for posting?
pub(super) async fn period_open(
    tx: &DatabaseTransaction,
    book_id: Uuid,
    date: &str,
) -> Result<bool, GroundingError> {
    let row = tx
        .query_one(statement(
            "SELECT state::text AS state FROM fiscal_periods \
             WHERE book_id = $1::uuid AND start_date <= $2::date AND end_date > $2::date LIMIT 1",
            vec![book_id.to_string().into(), date.to_string().into()],
        ))
        .await?;
    Ok(row.is_some_and(|r| r.try_get::<String>("", "state").is_ok_and(|s| s == "OPEN")))
}

pub(super) fn closed_period(date: &str) -> String {
    format!("{date} is not in an open period")
}

/// Reads the bound record's version inside the write's own transaction. `sql`
/// takes the record's id as `$1` and returns the version as `v`.
pub(super) fn observe_version(sql: &'static str, id: String) -> ObserveFn {
    std::sync::Arc::new(move |tx| {
        let id = id.clone();
        Box::pin(async move {
            let row = tx
                .query_one(statement(sql, vec![id.into()]))
                .await
                .map_err(CommandError::from)?;
            Ok(ObservedFacts {
                source_version: row.and_then(|r| r.try_get::<i64>("", "v").ok()),
                ..ObservedFacts::default()
            })
        })
    })
}

/// "and 3 more" past this many rows of a record's own lines.
pub(super) const SHOWN_LINES: usize = 10;

/// A record's own text cut for the preview.
pub(super) fn short(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let kept: String = text.chars().take(max.saturating_sub(1)).collect();
    format!("{}\u{2026}", kept.trim_end())
}
