//! Tenant-scoped accounting service — the only place accounting reads/writes
//! the ledger read-model.
//!
//! * Reads run exclusively through `db::routing` (the acting tenant's schema
//!   is the only namespace visible).
//! * Writes NEVER touch ledger tables directly: account management commits an
//!   `ACCOUNT_UPSERT` command and journal posting commits
//!   `BOOK_JOURNAL_ENTRY` — both through the single `ledger::commit` path so
//!   event append and projection stay one transaction (Req 1.1/1.5).
//! * Money decodes text→`Decimal` and re-renders via `render::format_money`.

use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DbBackend, Statement};
use uuid::Uuid;

use crate::auth::TenantContext;
use crate::db::{self, DbRegistry};
use crate::errors::PersistenceError;
use crate::ledger;
use crate::render;

use super::reports;
use super::types::*;
use super::validation::{validate_journal_entry, JournalValidationError};

/// Command type managing chart-of-accounts rows (projection-handled).
pub const ACCOUNT_UPSERT_COMMAND: &str = "ACCOUNT_UPSERT";

/// Deterministic account stream id — SHA-256 of `{tenant_id}:{number}` folded
/// into an RFC-4122-versioned UUID, so one stream exists per
/// (tenant, account_number) and concurrent creates can't fork the event
/// history: the loser fails its `expected_version` check instead of
/// committing a shadow stream the chart row never adopts.
fn account_stream_id(ctx: &TenantContext, account_number: &str) -> Uuid {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(ctx.tenant_id.as_bytes());
    hasher.update(b":");
    hasher.update(account_number.trim().as_bytes());
    let digest = hasher.finalize();
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&digest[..16]);
    bytes[6] = (bytes[6] & 0x0f) | 0x50; // version 5
    bytes[8] = (bytes[8] & 0x3f) | 0x80; // RFC 4122 variant
    Uuid::from_bytes(bytes)
}

/// Accounting failure taxonomy — distinct variants per failure mode.
#[derive(Debug)]
pub enum AccountingError {
    /// Spec validation failure (unbalanced, malformed amounts, bad types).
    Validation(JournalValidationError),
    /// Routing/storage failure.
    Persistence(PersistenceError),
    /// Named entity absent in the acting tenant's scope.
    NotFound(String),
}

impl AccountingError {
    fn storage(e: sea_orm::DbErr) -> Self {
        AccountingError::Persistence(db::routing::db_err(e))
    }
}

impl std::fmt::Display for AccountingError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AccountingError::Validation(e) => write!(f, "{e}"),
            AccountingError::Persistence(e) => write!(f, "{e}"),
            AccountingError::NotFound(what) => write!(f, "not found: {what}"),
        }
    }
}

impl std::error::Error for AccountingError {}

impl From<PersistenceError> for AccountingError {
    fn from(e: PersistenceError) -> Self {
        AccountingError::Persistence(e)
    }
}

/// Optional ISO date range on a report (`YYYY-MM-DD` strings).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReportRange {
    pub start: Option<String>,
    pub end: Option<String>,
}

/// Account create/update input.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AccountSpec {
    pub account_number: String,
    pub account_name: String,
    pub account_type: String,
    #[serde(default)]
    pub is_active: Option<bool>,
}

async fn scoped<T, F>(
    registry: &DbRegistry,
    ctx: &TenantContext,
    f: F,
) -> Result<T, AccountingError>
where
    T: 'static,
    F: for<'c> FnOnce(
        &'c sea_orm::DatabaseTransaction,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<T, AccountingError>> + Send + 'c>,
    >,
{
    let target = db::routing::resolve_target(registry, ctx).await?;
    db::with_tenant_connection::<T, AccountingError, _>(registry, target, f).await
}

fn map_account_row(row: &sea_orm::QueryResult) -> Result<Account, AccountingError> {
    let balance_text: String = row
        .try_get("", "current_balance")
        .map_err(AccountingError::storage)?;
    let balance = Decimal::from_str(&balance_text)
        .map(|d| render::format_money(&d))
        .map_err(|e| {
            AccountingError::Persistence(PersistenceError::Storage(format!("decimal decode: {e}")))
        })?;
    Ok(Account {
        id: row.try_get("", "id").map_err(AccountingError::storage)?,
        account_number: row
            .try_get("", "account_number")
            .map_err(AccountingError::storage)?,
        account_name: row
            .try_get("", "account_name")
            .map_err(AccountingError::storage)?,
        account_type: row
            .try_get("", "account_type")
            .map_err(AccountingError::storage)?,
        balance,
        is_active: row
            .try_get("", "is_active")
            .map_err(AccountingError::storage)?,
    })
}

use std::str::FromStr;

/// Every account in the acting tenant's chart (number-ordered).
pub async fn list_accounts(
    registry: &DbRegistry,
    ctx: &TenantContext,
) -> Result<Vec<Account>, AccountingError> {
    scoped(registry, ctx, |tx| {
        Box::pin(async move {
            let rows = tx
                .query_all(Statement::from_string(
                    DbBackend::Postgres,
                    "SELECT id::text AS id, account_number, account_name, \
                     account_type, current_balance::text AS current_balance, is_active \
                     FROM chart_of_accounts ORDER BY account_number ASC, id ASC"
                        .to_string(),
                ))
                .await
                .map_err(AccountingError::storage)?;
            rows.iter().map(map_account_row).collect()
        })
    })
    .await
}

/// One account by number; `None` when absent from the acting tenant's scope.
pub async fn get_account(
    registry: &DbRegistry,
    ctx: &TenantContext,
    account_number: &str,
) -> Result<Option<Account>, AccountingError> {
    let number = account_number.trim().to_string();
    scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            let row = tx
                .query_one(Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    "SELECT id::text AS id, account_number, account_name, \
                     account_type, current_balance::text AS current_balance, is_active \
                     FROM chart_of_accounts WHERE account_number = $1::varchar",
                    [number.into()],
                ))
                .await
                .map_err(AccountingError::storage)?;
            row.map(|r| map_account_row(&r)).transpose()
        })
    })
    .await
}

/// Commit an `ACCOUNT_UPSERT` through the native write path.
///
/// The aggregate is the account's own stream: existing accounts reuse their
/// `chart_of_accounts.id` with `expected_version` equal to the stream head;
/// new accounts start a fresh stream at version 0.
pub async fn upsert_account(
    registry: &DbRegistry,
    ctx: &TenantContext,
    spec: &AccountSpec,
) -> Result<ledger::CommitOutcome, AccountingError> {
    // One normalization policy for the account number — validation, stream
    // hashing, payload, and the stored row all see the trimmed value.
    let spec = &AccountSpec {
        account_number: spec.account_number.trim().to_string(),
        ..spec.clone()
    };
    let account_type = AccountType::parse(&spec.account_type).ok_or_else(|| {
        AccountingError::Validation(JournalValidationError {
            field: "account_type".to_string(),
            message: format!(
                "unknown account_type {:?}; expected one of ASSET, LIABILITY, \
                 EQUITY, REVENUE, EXPENSE",
                spec.account_type
            ),
        })
    })?;
    if spec.account_number.trim().is_empty() {
        return Err(AccountingError::Validation(JournalValidationError {
            field: "account_number".to_string(),
            message: "account_number must not be empty".to_string(),
        }));
    }
    if spec.account_name.trim().is_empty() {
        return Err(AccountingError::Validation(JournalValidationError {
            field: "account_name".to_string(),
            message: "account_name must not be empty".to_string(),
        }));
    }

    // Resolve the account stream head (None ⇒ new stream). The stream id is
    // deterministic so concurrent creates converge on one stream — the second
    // commit fails its expected_version check instead of forking history.
    let number = spec.account_number.clone();
    let fresh_stream_id = account_stream_id(ctx, &spec.account_number).to_string();
    let stream = scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            let existing = tx
                .query_one(Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    "SELECT id::text AS id FROM chart_of_accounts \
                     WHERE account_number = $1::varchar",
                    [number.clone().into()],
                ))
                .await
                .map_err(AccountingError::storage)?;
            match existing {
                Some(row) => {
                    let id: String = row.try_get("", "id").map_err(AccountingError::storage)?;
                    let head_row = tx
                        .query_one(Statement::from_sql_and_values(
                            DbBackend::Postgres,
                            "SELECT COALESCE(MAX(version), 0)::text AS head \
                             FROM events WHERE aggregate_id = $1::uuid",
                            [id.clone().into()],
                        ))
                        .await
                        .map_err(AccountingError::storage)?;
                    let head: i64 = head_row
                        .and_then(|r| r.try_get::<String>("", "head").ok())
                        .and_then(|s| s.parse().ok())
                        .unwrap_or(0);
                    Ok((id, head as i32))
                }
                None => Ok((fresh_stream_id.clone(), 0)),
            }
        })
    })
    .await?;

    let (aggregate_id, expected_version) = stream;
    let payload = serde_json::json!({
        "account_number": spec.account_number,
        "account_name": spec.account_name,
        "account_type": account_type.as_str(),
        "is_active": spec.is_active,
    });
    commit(
        registry,
        ctx,
        ACCOUNT_UPSERT_COMMAND,
        &aggregate_id,
        expected_version,
        payload,
    )
    .await
}

/// The canonical event payload for a validated journal spec — the exact
/// shape `projections::apply_journal_entry` consumes (shared with the copilot
/// `submit_journal_entry`/`post_taxed_entry` tools so REST and copilot submit
/// identical payloads).
pub fn journal_payload(spec: &JournalEntrySpec) -> serde_json::Value {
    serde_json::json!({
        "description": spec.description,
        "value_date": spec.value_date,
        "lines": spec.lines.iter().map(|l| {
            let mut line = serde_json::json!({
                "account_number": l.account_number,
                "debit_amount": l.debit_amount,
                "credit_amount": l.credit_amount,
            });
            if let Some(name) = &l.account_name {
                line["account_name"] = serde_json::json!(name);
            }
            if let Some(ty) = &l.account_type {
                line["account_type"] = serde_json::json!(ty);
            }
            if let Some(tax) = &l.tax {
                line["tax"] = tax.clone();
            }
            line
        }).collect::<Vec<_>>(),
    })
}

/// Validate and post a balanced journal entry through `ledger::commit`.
///
/// A new aggregate stream (`expected_version = 0`) per entry — the entry id
/// is its aggregate id, matching the perimeter's posting semantics.
pub async fn post_journal_entry(
    registry: &DbRegistry,
    ctx: &TenantContext,
    spec: &JournalEntrySpec,
) -> Result<ledger::CommitOutcome, AccountingError> {
    let validated = validate_journal_entry(spec).map_err(AccountingError::Validation)?;
    let payload = journal_payload(&validated);
    let aggregate = Uuid::new_v4().to_string();
    commit(
        registry,
        ctx,
        ledger::projections::BOOK_JOURNAL_ENTRY,
        &aggregate,
        0,
        payload,
    )
    .await
}

/// Shared commit plumbing: resolve target, open tenant tx, commit the
/// command (event append + projections in one transaction).
async fn commit(
    registry: &DbRegistry,
    ctx: &TenantContext,
    command_type: &str,
    aggregate_id: &str,
    expected_version: i32,
    payload: serde_json::Value,
) -> Result<ledger::CommitOutcome, AccountingError> {
    let cmd = ledger::CommitCommand {
        user_id: ctx.user_id.clone(),
        command_type: command_type.to_string(),
        aggregate_id: Uuid::parse_str(aggregate_id).unwrap_or_else(|_| Uuid::new_v4()),
        expected_version,
        raw_json_payload: payload.to_string(),
    };
    let target = db::routing::resolve_target(registry, ctx).await?;
    let outcome = db::with_tenant_connection(registry, target, |tx| {
        Box::pin(async move {
            ledger::commit(tx, cmd)
                .await
                .map_err(AccountingError::storage)
        })
    })
    .await?;
    Ok(outcome)
}

fn bound_clauses(
    range: &ReportRange,
    values: &mut Vec<sea_orm::Value>,
) -> Result<String, AccountingError> {
    let mut clause = String::new();
    if let Some(start) = &range.start {
        let t = reports::parse_date_bound(start, false).map_err(|m| {
            AccountingError::Validation(JournalValidationError {
                field: "start".to_string(),
                message: m,
            })
        })?;
        values.push(t.into());
        clause.push_str(&format!(" AND e.posted_at >= ${}", values.len()));
    }
    if let Some(end) = &range.end {
        let t = reports::parse_date_bound(end, true).map_err(|m| {
            AccountingError::Validation(JournalValidationError {
                field: "end".to_string(),
                message: m,
            })
        })?;
        values.push(t.into());
        clause.push_str(&format!(" AND e.posted_at <= ${}", values.len()));
    }
    Ok(clause)
}

/// Aggregate per-account activity over the period (all accounts, any type).
async fn account_activity(
    registry: &DbRegistry,
    ctx: &TenantContext,
    range: &ReportRange,
    type_filter: Option<&str>,
) -> Result<Vec<reports::AccountTotals>, AccountingError> {
    let mut values: Vec<sea_orm::Value> = Vec::new();
    let bounds = bound_clauses(range, &mut values)?;
    let type_clause = match type_filter {
        Some(_) => {
            values.push(type_filter.unwrap().to_string().into());
            format!(" AND a.account_type = ${}", values.len())
        }
        None => String::new(),
    };
    scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            let sql = format!(
                "SELECT a.id::text AS id, a.account_number, a.account_name, \
                 a.account_type, a.is_active, \
                 COALESCE(SUM(e.debit_amount), 0)::text AS debit_total, \
                 COALESCE(SUM(e.credit_amount), 0)::text AS credit_total, \
                 a.current_balance::text AS current_balance \
                 FROM chart_of_accounts a \
                 LEFT JOIN projected_ledger_entries e ON e.account_id = a.id {bounds} \
                 WHERE a.is_active {type_clause} \
                 GROUP BY a.id, a.account_number, a.account_name, a.account_type, \
                          a.is_active, a.current_balance \
                 ORDER BY a.account_number ASC, a.id ASC"
            );
            let rows = tx
                .query_all(Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    &sql,
                    values.clone(),
                ))
                .await
                .map_err(AccountingError::storage)?;
            let mut out = Vec::with_capacity(rows.len());
            for row in rows {
                let debit = reports::decimal_from_text(
                    &row.try_get::<String>("", "debit_total")
                        .map_err(AccountingError::storage)?,
                );
                let credit = reports::decimal_from_text(
                    &row.try_get::<String>("", "credit_total")
                        .map_err(AccountingError::storage)?,
                );
                out.push(reports::AccountTotals {
                    account_id: row.try_get("", "id").map_err(AccountingError::storage)?,
                    account_number: row
                        .try_get("", "account_number")
                        .map_err(AccountingError::storage)?,
                    account_name: row
                        .try_get("", "account_name")
                        .map_err(AccountingError::storage)?,
                    account_type: row
                        .try_get("", "account_type")
                        .map_err(AccountingError::storage)?,
                    debit_total: debit,
                    credit_total: credit,
                    net_balance: debit - credit,
                });
            }
            Ok(out)
        })
    })
    .await
}

/// Trial balance for the period (per-account activity + balanced totals).
pub async fn trial_balance(
    registry: &DbRegistry,
    ctx: &TenantContext,
    range: &ReportRange,
) -> Result<TrialBalance, AccountingError> {
    let accounts = account_activity(registry, ctx, range, None).await?;
    Ok(reports::trial_balance(
        &accounts,
        range.start.clone(),
        range.end.clone(),
    ))
}

/// Income statement for the period (REVENUE/EXPENSE sections + net income).
pub async fn income_statement(
    registry: &DbRegistry,
    ctx: &TenantContext,
    range: &ReportRange,
) -> Result<IncomeStatement, AccountingError> {
    let accounts = account_activity(registry, ctx, range, None).await?;
    Ok(reports::income_statement(
        &accounts,
        range.start.clone(),
        range.end.clone(),
    ))
}

/// Balance sheet: cumulative per-account net (d−c) at `as_of` (defaults to
/// all history, equal to `current_balance`).
pub async fn balance_sheet(
    registry: &DbRegistry,
    ctx: &TenantContext,
    as_of: Option<String>,
) -> Result<BalanceSheet, AccountingError> {
    let range = ReportRange {
        start: None,
        end: as_of.clone(),
    };
    let accounts = account_activity(registry, ctx, &range, None).await?;
    Ok(reports::balance_sheet(&accounts, as_of))
}

/// General ledger for one account: opening balance (entries before `start`)
/// plus in-range entries with running balance.
pub async fn general_ledger(
    registry: &DbRegistry,
    ctx: &TenantContext,
    account_number: &str,
    range: &ReportRange,
) -> Result<GeneralLedger, AccountingError> {
    let account = get_account(registry, ctx, account_number)
        .await?
        .ok_or_else(|| AccountingError::NotFound(account_number.to_string()))?;

    let range_owned = range.clone();
    scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            let mut opening = Decimal::ZERO;
            if let Some(start) = &range_owned.start {
                let bound = reports::parse_date_bound(start, false).map_err(|m| {
                    AccountingError::Validation(JournalValidationError {
                        field: "start".to_string(),
                        message: m,
                    })
                })?;
                let row = tx
                    .query_one(Statement::from_sql_and_values(
                        DbBackend::Postgres,
                        "SELECT COALESCE(SUM(debit_amount - credit_amount), 0)::text AS bal \
                         FROM projected_ledger_entries \
                         WHERE account_id = $1::uuid AND posted_at < $2",
                        [account.id.clone().into(), bound.into()],
                    ))
                    .await
                    .map_err(AccountingError::storage)?;
                opening = reports::decimal_from_text(
                    &row.and_then(|r| r.try_get::<String>("", "bal").ok())
                        .unwrap_or_else(|| "0".to_string()),
                );
            }

            let mut values: Vec<sea_orm::Value> = vec![account.id.clone().into()];
            let bounds = bound_clauses(&range_owned, &mut values)?;
            let sql = format!(
                "SELECT e.id::text AS id, e.journal_entry_id::text AS journal_entry_id, \
                 e.posted_at, e.description, e.debit_amount::text AS debit_amount, \
                 e.credit_amount::text AS credit_amount \
                 FROM projected_ledger_entries e \
                 WHERE e.account_id = $1::uuid {bounds} \
                 ORDER BY e.posted_at ASC, e.id ASC"
            );
            let rows = tx
                .query_all(Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    &sql,
                    values,
                ))
                .await
                .map_err(AccountingError::storage)?;
            let mut lines = Vec::with_capacity(rows.len());
            for row in rows {
                let posted_at: chrono::DateTime<chrono::Utc> = row
                    .try_get("", "posted_at")
                    .map_err(AccountingError::storage)?;
                lines.push(reports::LedgerLine {
                    id: row.try_get("", "id").map_err(AccountingError::storage)?,
                    journal_entry_id: row
                        .try_get("", "journal_entry_id")
                        .map_err(AccountingError::storage)?,
                    posted_at: render::format_utc_isoformat(posted_at),
                    description: row
                        .try_get::<Option<String>>("", "description")
                        .map_err(AccountingError::storage)?
                        .unwrap_or_default(),
                    debit_amount: reports::decimal_from_text(
                        &row.try_get::<String>("", "debit_amount")
                            .map_err(AccountingError::storage)?,
                    ),
                    credit_amount: reports::decimal_from_text(
                        &row.try_get::<String>("", "credit_amount")
                            .map_err(AccountingError::storage)?,
                    ),
                });
            }
            Ok(reports::general_ledger(
                &account.account_number,
                &account.account_name,
                &account.account_type,
                opening,
                &lines,
            ))
        })
    })
    .await
}
