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
use sea_orm::{DbBackend, Statement};
use uuid::Uuid;

use crate::auth::TenantContext;
use crate::db::{self, DbRegistry};
use crate::errors::PersistenceError;
use crate::ledger;
use crate::render;

use super::canonical;
use super::reports;
use super::types::*;
use super::validation::{validate_journal_entry, JournalValidationError};

/// Command type managing chart-of-accounts rows (projection-handled).
/// Alias of the dispatch registry's canonical constant — single definition
/// lives in `ledger::projections` (HC03).
pub const ACCOUNT_UPSERT_COMMAND: &str = crate::ledger::projections::ACCOUNT_UPSERT;

/// Deterministic account stream id — SHA-256 of `{tenant_id}:{number}` folded
/// into an RFC-4122-versioned UUID, so one stream exists per
/// (tenant, account_number) and concurrent creates can't fork the event
/// history: the loser fails its `expected_version` check instead of
/// committing a shadow stream the chart row never adopts. Same hash on
/// either lane so a seeded account and a user-upserted one share one
/// event stream.
fn account_stream_id_for_tenant(tenant_id: &str, account_number: &str) -> Uuid {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(tenant_id.as_bytes());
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
    pub(crate) fn storage(e: sea_orm::DbErr) -> Self {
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

pub(crate) async fn scoped<T, F>(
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

/// `chart_of_accounts` select whose `current_balance` column means the
/// same thing on either lane — the stored cache column on a legacy
/// tenant, the summed primary-book line balance on an activated one
/// (HC03; `canonical_book` is nil when an activated tenant has no
/// PRIMARY book, so the sum is zero, never a legacy read).
fn account_select(lane: &canonical::LaneScope, tail: &str) -> String {
    let balance = match lane {
        canonical::LaneScope::Legacy => "current_balance".to_string(),
        lane => canonical::balance_expr(lane.canonical_book(), "chart_of_accounts"),
    };
    format!(
        "SELECT id::text AS id, account_number, account_name, \
         account_type, {balance}::text AS current_balance, is_active \
         FROM chart_of_accounts{tail}"
    )
}

/// Resolve the account stream (aggregate id, expected head version) for a
/// chart row: the row's own id plus its event-stream head when present,
/// else the deterministic fresh stream at version 0.
async fn account_stream(
    tx: &sea_orm::DatabaseTransaction,
    tenant_id: &str,
    account_number: &str,
) -> Result<(String, i32), sea_orm::DbErr> {
    let existing = crate::db::observe::query_one(
        tx,
        Statement::from_sql_and_values(
            DbBackend::Postgres,
            "SELECT id::text AS id FROM chart_of_accounts \
             WHERE account_number = $1::varchar",
            [account_number.to_string().into()],
        ),
    )
    .await?;
    match existing {
        Some(row) => {
            let id: String = row.try_get("", "id")?;
            let head_row = crate::db::observe::query_one(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    "SELECT COALESCE(MAX(version), 0)::text AS head \
                     FROM events WHERE aggregate_id = $1::uuid",
                    [id.clone().into()],
                ),
            )
            .await?;
            let head: i64 = head_row
                .and_then(|r| r.try_get::<String>("", "head").ok())
                .and_then(|s| s.parse().ok())
                .unwrap_or(0);
            Ok((id, head as i32))
        }
        None => Ok((
            account_stream_id_for_tenant(tenant_id, account_number).to_string(),
            0,
        )),
    }
}

/// Seed the starter chart through `ACCOUNT_UPSERT` commits — the single
/// write path for account-master rows on either runtime lane (HC03).
/// Runs on the caller's tenant-scoped transaction so provisioning stays
/// atomic, lands the seeds in the event history, and keeps the old
/// ON CONFLICT DO NOTHING re-provision semantics via upsert.
pub async fn seed_starter_chart(
    tx: &sea_orm::DatabaseTransaction,
    tenant_id: &str,
    business_type: &str,
) -> Result<(), sea_orm::DbErr> {
    let mut accounts = vec![
        ("1000", "Cash", "ASSET"),
        ("1100", "Accounts receivable", "ASSET"),
        ("1200", "Bank", "ASSET"),
        ("1400", "Recoverable tax", "ASSET"),
        ("2000", "Accounts payable", "LIABILITY"),
        ("2100", "Tax payable", "LIABILITY"),
        ("3000", "Owner equity", "EQUITY"),
        ("4000", "Sales revenue", "REVENUE"),
        ("6000", "Operating expenses", "EXPENSE"),
    ];
    if business_type == "retail" {
        accounts.extend([
            ("1300", "Inventory", "ASSET"),
            ("5000", "Cost of goods sold", "EXPENSE"),
            ("6100", "Inventory adjustment", "EXPENSE"),
        ]);
    }
    let canonical_runtime = matches!(
        canonical::scope(tx).await?,
        canonical::LaneScope::Canonical { .. }
    );
    for (number, name, kind) in accounts {
        let (aggregate_id, expected_version) = account_stream(tx, tenant_id, number).await?;
        let payload = serde_json::json!({
            "account_number": number,
            "account_name": name,
            "account_type": kind,
            "is_active": true,
        });
        let outcome = ledger::commit(
            tx,
            ledger::CommitCommand {
                user_id: String::new(),
                command_type: ledger::projections::ACCOUNT_UPSERT.to_string(),
                aggregate_id: Uuid::parse_str(&aggregate_id)
                    .map_err(|e| sea_orm::DbErr::Custom(format!("aggregate_id: {e}")))?,
                expected_version,
                raw_json_payload: payload.to_string(),
                execution_id: None,
                canonical_runtime,
            },
        )
        .await?;
        if !outcome.success {
            return Err(sea_orm::DbErr::Custom(format!(
                "seed_starter_chart:{number}:{}",
                outcome.tracking_error
            )));
        }
    }
    Ok(())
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
            let rows = crate::db::observe::query_all(
                tx,
                Statement::from_string(
                    DbBackend::Postgres,
                    account_select(
                        &super::canonical::scope(tx)
                            .await
                            .map_err(AccountingError::storage)?,
                        " ORDER BY account_number ASC, id ASC",
                    ),
                ),
            )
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
            let row = crate::db::observe::query_one(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    account_select(
                        &super::canonical::scope(tx)
                            .await
                            .map_err(AccountingError::storage)?,
                        " WHERE account_number = $1::varchar",
                    ),
                    [number.into()],
                ),
            )
            .await
            .map_err(AccountingError::storage)?;
            row.map(|r| map_account_row(&r)).transpose()
        })
    })
    .await
}

/// Accounts for a set of numbers in ONE round trip — the bulk lookup used by
/// the tax-pack enable path instead of per-role `get_account` calls. Returns
/// a number → account map for the rows present in the acting tenant's scope.
pub async fn list_accounts_by_numbers(
    registry: &DbRegistry,
    ctx: &TenantContext,
    numbers: &[String],
) -> Result<std::collections::HashMap<String, Account>, AccountingError> {
    let mut unique: Vec<String> = Vec::new();
    for number in numbers {
        let number = number.trim().to_string();
        if !number.is_empty() && !unique.contains(&number) {
            unique.push(number);
        }
    }
    if unique.is_empty() {
        return Ok(std::collections::HashMap::new());
    }
    scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            let rows = crate::db::observe::query_all(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    account_select(
                        &super::canonical::scope(tx)
                            .await
                            .map_err(AccountingError::storage)?,
                        " WHERE account_number = ANY($1::varchar[])",
                    ),
                    [unique.into()],
                ),
            )
            .await
            .map_err(AccountingError::storage)?;
            let mut map = std::collections::HashMap::with_capacity(rows.len());
            for row in &rows {
                let account = map_account_row(row)?;
                map.insert(account.account_number.clone(), account);
            }
            Ok(map)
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
    let tenant_id = ctx.tenant_id.clone();
    let number = spec.account_number.clone();
    let stream = scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            account_stream(tx, &tenant_id, &number)
                .await
                .map_err(AccountingError::storage)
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
    // HC03: activated tenants post through the canonical runtime — the
    // same validated wire payload becomes a claim-bound typed journal on
    // the primary book; replay/dedupe semantics are preserved via the
    // idempotency key (the journal aggregate id).
    if canonical::activated(registry, ctx).await? {
        return canonical::post_wire_journal(
            registry,
            ctx,
            crate::finance::authorization::RequestChannel::Rest,
            &payload,
            &format!("legacy:{aggregate}"),
        )
        .await
        .map_err(AccountingError::Persistence);
    }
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
    // HC03: the lane follows the tenant — ACCOUNT_UPSERT is the
    // canonical account-master write on both lanes, so flipping this
    // flag keeps it working after activation. BOOK_JOURNAL_ENTRY callers
    // route to `canonical::post_wire_journal` before reaching here on an
    // activated tenant; one that still arrives is rejected by the
    // dispatch gate (unsupported on the canonical lane is impossible
    // here — the flag only turns true when activated).
    let canonical_runtime = canonical::activated(registry, ctx).await?;
    let cmd = ledger::CommitCommand {
        user_id: ctx.user_id.clone(),
        command_type: command_type.to_string(),
        aggregate_id: Uuid::parse_str(aggregate_id).unwrap_or_else(|_| Uuid::new_v4()),
        expected_version,
        raw_json_payload: payload.to_string(),
        execution_id: None,
        canonical_runtime,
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
            // Lane split (HC03): activated tenants read book-scoped lines;
            // the legacy projected table is not consulted. `bounds` and
            // `type_clause` reference e./a. aliases that exist on both lanes.
            let lane = super::canonical::scope(tx)
                .await
                .map_err(AccountingError::storage)?;
            let (entries_from, balance_col) = match lane {
                super::canonical::LaneScope::Legacy => (
                    "projected_ledger_entries e ON e.account_id = a.id".to_string(),
                    "a.current_balance".to_string(),
                ),
                _ => (
                    format!(
                        "book_journal_lines e ON e.account_id = a.id AND e.book_id = '{}'",
                        lane.canonical_book()
                    ),
                    super::canonical::balance_expr(lane.canonical_book(), "a"),
                ),
            };
            let sql = format!(
                "SELECT a.id::text AS id, a.account_number, a.account_name, \
                 a.account_type, a.is_active, \
                 COALESCE(SUM(e.debit_amount), 0)::text AS debit_total, \
                 COALESCE(SUM(e.credit_amount), 0)::text AS credit_total, \
                 {balance_col}::text AS current_balance \
                 FROM chart_of_accounts a \
                 LEFT JOIN {entries_from} {bounds} \
                 WHERE a.is_active {type_clause} \
                 GROUP BY a.id, a.account_number, a.account_name, a.account_type, \
                          a.is_active, a.current_balance \
                 ORDER BY a.account_number ASC, a.id ASC"
            );
            let rows = crate::db::observe::query_all(
                tx,
                Statement::from_sql_and_values(DbBackend::Postgres, &sql, values.clone()),
            )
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

/// Totals for the `as_of == None` balance sheet in ONE aggregate query:
/// lifetime SUM(debit)/SUM(credit) per account grouped in SQL (no row
/// materialization), joined to the chart for names and ordering. The net
/// (d−c) equals the stored `current_balance` the projection maintains.
async fn current_balances(
    registry: &DbRegistry,
    ctx: &TenantContext,
) -> Result<Vec<reports::AccountTotals>, AccountingError> {
    scoped(registry, ctx, |tx| {
        Box::pin(async move {
            // Lane split (HC03): the canonical lane sums book-scoped
            // journal lines on the primary book.
            let entries_from = match super::canonical::scope(tx)
                .await
                .map_err(AccountingError::storage)?
            {
                super::canonical::LaneScope::Legacy => {
                    "projected_ledger_entries".to_string()
                }
                lane => format!(
                    "book_journal_lines WHERE book_id = '{}'",
                    lane.canonical_book()
                ),
            };
            let rows = crate::db::observe::query_all(
                tx,
                Statement::from_string(
                    DbBackend::Postgres,
                    format!(
                        "SELECT c.id::text AS id, c.account_number, c.account_name, c.account_type, \
                         COALESCE(s.debit_total, 0)::text AS debit_total, \
                         COALESCE(s.credit_total, 0)::text AS credit_total \
                         FROM chart_of_accounts c \
                         LEFT JOIN ( \
                             SELECT account_id, SUM(debit_amount) AS debit_total, \
                                    SUM(credit_amount) AS credit_total \
                             FROM {entries_from} GROUP BY account_id \
                         ) s ON s.account_id = c.id \
                         WHERE c.is_active \
                         ORDER BY c.account_number ASC, c.id ASC"
                    ),
                ),
            )
            .await
            .map_err(AccountingError::storage)?;
            let mut out = Vec::with_capacity(rows.len());
            for row in rows {
                let debit_total = reports::decimal_from_text(
                    &row.try_get::<String>("", "debit_total")
                        .map_err(AccountingError::storage)?,
                );
                let credit_total = reports::decimal_from_text(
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
                    debit_total,
                    credit_total,
                    net_balance: debit_total - credit_total,
                });
            }
            Ok(out)
        })
    })
    .await
}

/// Balance sheet: cumulative per-account net (d−c) at `as_of`. With no bound
/// one grouped aggregate reads lifetime sums (no row materialization); an
/// explicit `as_of` aggregates entries up to the bound.
pub async fn balance_sheet(
    registry: &DbRegistry,
    ctx: &TenantContext,
    as_of: Option<String>,
) -> Result<BalanceSheet, AccountingError> {
    let accounts = match &as_of {
        None => current_balances(registry, ctx).await?,
        Some(_) => {
            let range = ReportRange {
                start: None,
                end: as_of.clone(),
            };
            account_activity(registry, ctx, &range, None).await?
        }
    };
    Ok(reports::balance_sheet(&accounts, as_of))
}

/// Default bound for a general-ledger read — keeps a single request from
/// materializing an unbounded history. Callers may raise it via `limit`.
pub const GENERAL_LEDGER_DEFAULT_LIMIT: u32 = 500;
/// Hard ceiling on general-ledger rows per call.
pub const GENERAL_LEDGER_MAX_LIMIT: u32 = 2000;

/// General ledger for one account: opening balance (entries before `start`)
/// plus in-range entries with running balance, newest history bounded by
/// `limit` (clamped to `GENERAL_LEDGER_MAX_LIMIT`). Account lookup and the
/// ledger read share ONE scoped transaction — one catalog resolve, one
/// checkout.
pub async fn general_ledger(
    registry: &DbRegistry,
    ctx: &TenantContext,
    account_number: &str,
    range: &ReportRange,
    limit: Option<u32>,
) -> Result<GeneralLedger, AccountingError> {
    let limit = limit
        .unwrap_or(GENERAL_LEDGER_DEFAULT_LIMIT)
        .clamp(1, GENERAL_LEDGER_MAX_LIMIT);
    let number = account_number.trim().to_string();
    let range_owned = range.clone();
    scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            // Lane split (HC03): entries/balances read canonical
            // book-scoped lines on activated tenants.
            let lane = super::canonical::scope(tx)
                .await
                .map_err(AccountingError::storage)?;
            let account_row = crate::db::observe::query_one(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    account_select(&lane, " WHERE account_number = $1::varchar"),
                    [number.clone().into()],
                ),
            )
            .await
            .map_err(AccountingError::storage)?;
            let account = account_row
                .map(|r| map_account_row(&r))
                .transpose()?
                .ok_or(AccountingError::NotFound(number))?;

            let mut opening = Decimal::ZERO;
            if let Some(start) = &range_owned.start {
                let bound = reports::parse_date_bound(start, false).map_err(|m| {
                    AccountingError::Validation(JournalValidationError {
                        field: "start".to_string(),
                        message: m,
                    })
                })?;
                let row = crate::db::observe::query_one(
                    tx,
                    Statement::from_sql_and_values(
                        DbBackend::Postgres,
                        &match lane {
                            super::canonical::LaneScope::Legacy => {
                                "SELECT COALESCE(SUM(debit_amount - credit_amount), 0)::text AS bal \
                                 FROM projected_ledger_entries \
                                 WHERE account_id = $1::uuid AND posted_at < $2"
                                    .to_string()
                            }
                            _ => format!(
                                "SELECT COALESCE(SUM(debit_amount - credit_amount), 0)::text AS bal \
                                 FROM book_journal_lines \
                                 WHERE account_id = $1::uuid AND book_id = '{}' AND posted_at < $2",
                                lane.canonical_book()
                            ),
                        },
                        [account.id.clone().into(), bound.into()],
                    ),
                )
                .await
                .map_err(AccountingError::storage)?;
                opening = reports::decimal_from_text(
                    &row.and_then(|r| r.try_get::<String>("", "bal").ok())
                        .unwrap_or_else(|| "0".to_string()),
                );
            }

            let mut values: Vec<sea_orm::Value> = vec![account.id.clone().into()];
            let bounds = bound_clauses(&range_owned, &mut values)?;
            values.push(i64::from(limit).into());
            // Canonical lane: book-scoped lines + the journal header for
            // the description the legacy table denormalized.
            let (entries_from, journal_col, desc_col) = match lane {
                super::canonical::LaneScope::Legacy => (
                    "projected_ledger_entries e".to_string(),
                    "e.journal_entry_id",
                    "e.description",
                ),
                _ => (
                    super::canonical::ledger_from(lane.canonical_book()),
                    "e.journal_id",
                    "j.description",
                ),
            };
            let sql = format!(
                "SELECT e.id::text AS id, {journal_col}::text AS journal_entry_id, \
                 e.posted_at, {desc_col} AS description, e.debit_amount::text AS debit_amount, \
                 e.credit_amount::text AS credit_amount \
                 FROM {entries_from} \
                 WHERE e.account_id = $1::uuid {bounds} \
                 ORDER BY e.posted_at ASC, e.id ASC LIMIT ${}",
                values.len()
            );
            let rows = crate::db::observe::query_all(
                tx,
                Statement::from_sql_and_values(DbBackend::Postgres, &sql, values),
            )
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

// ---------------------------------------------------------------------------
// Tenant-wide ledger page (keyset) + overview aggregate
// ---------------------------------------------------------------------------

/// Default and ceiling for `/api/v1/ledger` page sizes.
pub const LEDGER_PAGE_DEFAULT_LIMIT: u32 = 50;
pub const LEDGER_PAGE_MAX_LIMIT: u32 = 500;

/// Decode a ledger cursor token via the shared keyset codec.
fn decode_ledger_cursor(raw: &str) -> Result<(chrono::DateTime<chrono::Utc>, Uuid), String> {
    db::cursor::decode_keyset(raw)
}

/// Keyset page over the tenant's whole projected ledger — newest first,
/// resumable via `cursor`, count only when requested. Replaces the
/// per-account fan-out the UI used for activity feeds.
pub async fn ledger_page(
    registry: &DbRegistry,
    ctx: &TenantContext,
    cursor: Option<&str>,
    limit: Option<u32>,
    include_count: bool,
) -> Result<LedgerPage, AccountingError> {
    let limit = limit
        .unwrap_or(LEDGER_PAGE_DEFAULT_LIMIT)
        .clamp(1, LEDGER_PAGE_MAX_LIMIT);
    let position = match cursor {
        Some(raw) if !raw.trim().is_empty() => Some(decode_ledger_cursor(raw).map_err(|m| {
            AccountingError::Validation(JournalValidationError {
                field: "cursor".to_string(),
                message: m,
            })
        })?),
        _ => None,
    };
    scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            // Lane split (HC03): page+count read book-scoped lines on
            // activated tenants.
            let lane = super::canonical::scope(tx)
                .await
                .map_err(AccountingError::storage)?;
            let count_sql = match lane {
                super::canonical::LaneScope::Legacy => {
                    "SELECT count(*)::text AS n FROM projected_ledger_entries".to_string()
                }
                _ => format!(
                    "SELECT count(*)::text AS n FROM book_journal_lines WHERE book_id = '{}'",
                    lane.canonical_book()
                ),
            };
            let total_count = if include_count {
                let row = crate::db::observe::query_one(
                    tx,
                    Statement::from_string(DbBackend::Postgres, count_sql),
                )
                .await
                .map_err(AccountingError::storage)?;
                Some(
                    row.and_then(|r| r.try_get::<String>("", "n").ok())
                        .and_then(|s| s.parse::<i64>().ok())
                        .unwrap_or(0),
                )
            } else {
                None
            };

            let mut values: Vec<sea_orm::Value> = Vec::new();
            let mut keyset = String::new();
            if let Some((posted_at, id)) = &position {
                values.push((*posted_at).into());
                values.push(id.to_string().into());
                keyset = format!(
                    " AND (e.posted_at, e.id) < (${}, ${}::uuid)",
                    values.len() - 1,
                    values.len()
                );
            }
            values.push(i64::from(limit).into());
            let (entries_from, journal_col, desc_col) = match lane {
                super::canonical::LaneScope::Legacy => (
                    "projected_ledger_entries e".to_string(),
                    "e.journal_entry_id",
                    "e.description",
                ),
                _ => (
                    super::canonical::ledger_from(lane.canonical_book()),
                    "e.journal_id",
                    "j.description",
                ),
            };
            let sql = format!(
                "SELECT e.id::text AS id, {journal_col}::text AS journal_entry_id, \
                 e.posted_at, {desc_col} AS description, e.debit_amount::text AS debit_amount, \
                 e.credit_amount::text AS credit_amount, \
                 a.account_number, a.account_name \
                 FROM {entries_from} \
                 JOIN chart_of_accounts a ON a.id = e.account_id \
                 WHERE TRUE{keyset} \
                 ORDER BY e.posted_at DESC, e.id DESC LIMIT ${}",
                values.len()
            );
            let rows = crate::db::observe::query_all(
                tx,
                Statement::from_sql_and_values(DbBackend::Postgres, &sql, values),
            )
            .await
            .map_err(AccountingError::storage)?;
            let mut entries = Vec::with_capacity(rows.len());
            let mut last: Option<(chrono::DateTime<chrono::Utc>, String)> = None;
            for row in rows {
                let posted_at: chrono::DateTime<chrono::Utc> = row
                    .try_get("", "posted_at")
                    .map_err(AccountingError::storage)?;
                let id: String = row.try_get("", "id").map_err(AccountingError::storage)?;
                last = Some((posted_at, id.clone()));
                entries.push(LedgerPageEntry {
                    id: id.clone(),
                    journal_entry_id: row
                        .try_get("", "journal_entry_id")
                        .map_err(AccountingError::storage)?,
                    posted_at: render::format_utc_isoformat(posted_at),
                    description: row
                        .try_get::<Option<String>>("", "description")
                        .map_err(AccountingError::storage)?
                        .unwrap_or_default(),
                    account_number: row
                        .try_get("", "account_number")
                        .map_err(AccountingError::storage)?,
                    account_name: row
                        .try_get("", "account_name")
                        .map_err(AccountingError::storage)?,
                    debit_amount: render::format_money(&reports::decimal_from_text(
                        &row.try_get::<String>("", "debit_amount")
                            .map_err(AccountingError::storage)?,
                    )),
                    credit_amount: render::format_money(&reports::decimal_from_text(
                        &row.try_get::<String>("", "credit_amount")
                            .map_err(AccountingError::storage)?,
                    )),
                });
            }
            let next_cursor = match (&last, entries.len() as u64 == u64::from(limit)) {
                (Some((posted_at, id)), true) => Uuid::parse_str(id)
                    .ok()
                    .map(|uuid| db::cursor::encode_keyset(*posted_at, &uuid)),
                _ => None,
            };
            Ok(LedgerPage {
                entries,
                next_cursor,
                total_count,
            })
        })
    })
    .await
}

/// Default page size for the per-account ledger page API.
pub const ACCOUNT_LEDGER_PAGE_DEFAULT_LIMIT: u32 = 50;
/// Hard ceiling — same bound class as the tenant-wide page.
pub const ACCOUNT_LEDGER_PAGE_MAX_LIMIT: u32 = 500;

/// Keyset page over ONE account's ledger — the newest window first, rows
/// chronological inside the page. Unlike `general_ledger` (which keeps the
/// OLDEST `limit` rows under `posted_at ASC`), every page is reachable:
/// `next_cursor` walks `(posted_at, id)` backward with no OFFSET.
///
/// `opening_balance` is one aggregate over all entries strictly before the
/// page's first chronological row, so `running_balance` on each returned row
/// stays exact even when older history is not materialized.
pub async fn account_ledger_page(
    registry: &DbRegistry,
    ctx: &TenantContext,
    account_number: &str,
    cursor: Option<&str>,
    limit: Option<u32>,
) -> Result<AccountLedgerPage, AccountingError> {
    let limit = limit
        .unwrap_or(ACCOUNT_LEDGER_PAGE_DEFAULT_LIMIT)
        .clamp(1, ACCOUNT_LEDGER_PAGE_MAX_LIMIT);
    let number = account_number.trim().to_string();
    let position = match cursor {
        Some(raw) if !raw.trim().is_empty() => Some(decode_ledger_cursor(raw).map_err(|m| {
            AccountingError::Validation(JournalValidationError {
                field: "cursor".to_string(),
                message: m,
            })
        })?),
        _ => None,
    };
    scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            // Lane split (HC03): window/opening read canonical
            // book-scoped lines on activated tenants.
            let lane = super::canonical::scope(tx)
                .await
                .map_err(AccountingError::storage)?;
            let account_row = crate::db::observe::query_one(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    account_select(&lane, " WHERE account_number = $1::varchar"),
                    [number.clone().into()],
                ),
            )
            .await
            .map_err(AccountingError::storage)?;
            let account = account_row
                .map(|r| map_account_row(&r))
                .transpose()?
                .ok_or(AccountingError::NotFound(number))?;

            let mut values: Vec<sea_orm::Value> = vec![account.id.clone().into()];
            let mut keyset = String::new();
            if let Some((posted_at, id)) = &position {
                values.push((*posted_at).into());
                values.push(id.to_string().into());
                keyset = format!(
                    " AND (e.posted_at, e.id) < (${}, ${}::uuid)",
                    values.len() - 1,
                    values.len()
                );
            }
            values.push(i64::from(limit).into());
            // DESC window fetch over idx_ledger_account_posted_id — newest
            // `limit` rows, then reversed to chronological for display.
            let (entries_from, journal_col, desc_col) = match lane {
                super::canonical::LaneScope::Legacy => (
                    "projected_ledger_entries e".to_string(),
                    "e.journal_entry_id",
                    "e.description",
                ),
                _ => (
                    super::canonical::ledger_from(lane.canonical_book()),
                    "e.journal_id",
                    "j.description",
                ),
            };
            let sql = format!(
                "SELECT e.id::text AS id, {journal_col}::text AS journal_entry_id, \
                 e.posted_at, {desc_col} AS description, e.debit_amount::text AS debit_amount, \
                 e.credit_amount::text AS credit_amount \
                 FROM {entries_from} \
                 WHERE e.account_id = $1::uuid{keyset} \
                 ORDER BY e.posted_at DESC, e.id DESC LIMIT ${}",
                values.len()
            );
            let rows = crate::db::observe::query_all(
                tx,
                Statement::from_sql_and_values(DbBackend::Postgres, &sql, values),
            )
            .await
            .map_err(AccountingError::storage)?;

            // `next_cursor` resumes at the OLDEST row in this page; when the
            // page is short the walk is exhausted. The opening bound is that
            // same row — or, for an empty page, the cursor the caller sent.
            let full = rows.len() as u64 == u64::from(limit);
            let oldest = match rows.last() {
                Some(r) => Some((
                    r.try_get::<chrono::DateTime<chrono::Utc>>("", "posted_at")
                        .map_err(AccountingError::storage)?,
                    r.try_get::<String>("", "id")
                        .map_err(AccountingError::storage)?,
                )),
                None => None,
            };
            let bound = oldest
                .clone()
                .or_else(|| position.map(|(p, i)| (p, i.to_string())));
            let opening = if let Some((posted_at, id)) = &bound {
                let row = crate::db::observe::query_one(
                    tx,
                    Statement::from_sql_and_values(
                        DbBackend::Postgres,
                        &match lane {
                            super::canonical::LaneScope::Legacy => {
                                "SELECT COALESCE(SUM(debit_amount - credit_amount), 0)::text AS bal \
                                 FROM projected_ledger_entries \
                                 WHERE account_id = $1::uuid AND (posted_at, id) < ($2, $3::uuid)"
                                    .to_string()
                            }
                            _ => format!(
                                "SELECT COALESCE(SUM(debit_amount - credit_amount), 0)::text AS bal \
                                 FROM book_journal_lines \
                                 WHERE account_id = $1::uuid AND book_id = '{}' \
                                 AND (posted_at, id) < ($2, $3::uuid)",
                                lane.canonical_book()
                            ),
                        },
                        [
                            account.id.clone().into(),
                            (*posted_at).into(),
                            id.clone().into(),
                        ],
                    ),
                )
                .await
                .map_err(AccountingError::storage)?;
                reports::decimal_from_text(
                    &row.and_then(|r| r.try_get::<String>("", "bal").ok())
                        .unwrap_or_else(|| "0".to_string()),
                )
            } else {
                Decimal::ZERO
            };

            let next_cursor = match (full, &oldest) {
                (true, Some((posted_at, id))) => Uuid::parse_str(id)
                    .ok()
                    .map(|uuid| db::cursor::encode_keyset(*posted_at, &uuid)),
                _ => None,
            };

            let mut lines: Vec<reports::LedgerLine> = Vec::with_capacity(rows.len());
            for row in rows.iter().rev() {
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
            let rendered = reports::general_ledger(
                &account.account_number,
                &account.account_name,
                &account.account_type,
                opening,
                &lines,
            );
            Ok(AccountLedgerPage {
                account_number: rendered.account_number,
                account_name: rendered.account_name,
                account_type: rendered.account_type,
                opening_balance: rendered.opening_balance,
                rows: rendered.rows,
                next_cursor,
            })
        })
    })
    .await
}

/// Number of trailing days the overview chart covers.
const OVERVIEW_WINDOW_DAYS: i64 = 29;
/// Buckets into that window (each `OVERVIEW_BUCKET_DAYS` wide).
const OVERVIEW_BUCKETS: usize = 10;

fn decimal_cell(row: &sea_orm::QueryResult, column: &str) -> Result<Decimal, AccountingError> {
    Ok(reports::decimal_from_text(
        &row.try_get::<String>("", column)
            .map_err(AccountingError::storage)?,
    ))
}

/// Server-computed overview aggregate — the dashboard's numbers from a
/// bounded set of statements in one scoped transaction.
pub async fn overview(
    registry: &DbRegistry,
    ctx: &TenantContext,
) -> Result<Overview, AccountingError> {
    scoped(registry, ctx, |tx| {
        Box::pin(async move {
            // Lane split (HC03): positions sum canonical book lines on
            // activated tenants; the stored cache column is legacy-only.
            let lane = super::canonical::scope(tx)
                .await
                .map_err(AccountingError::storage)?;
            let balance_col = match lane {
                super::canonical::LaneScope::Legacy => "current_balance".to_string(),
                _ => super::canonical::balance_expr(
                    lane.canonical_book(),
                    "chart_of_accounts",
                ),
            };
            // `entries_from` must be a full relation reference — callers
            // append their own WHERE, so the canonical side is a derived
            // table (never a second WHERE keyword).
            let entries_from = match lane {
                super::canonical::LaneScope::Legacy => {
                    "projected_ledger_entries".to_string()
                }
                _ => format!(
                    "(SELECT * FROM book_journal_lines WHERE book_id = '{}') bjl",
                    lane.canonical_book()
                ),
            };
            // Position aggregates + income statement total from the lane's
            // balance surface (full-history net, no entry scan).
            let row = crate::db::observe::query_one(tx,
                Statement::from_string(
                    DbBackend::Postgres,
                    format!(
                        "SELECT \
                         COALESCE(SUM({balance_col}) FILTER (WHERE account_type = 'ASSET'), 0)::text AS total_assets, \
                         COALESCE(SUM({balance_col}) FILTER (WHERE account_type = 'ASSET' AND lower(account_name) LIKE '%receivable%'), 0)::text AS receivables, \
                         COUNT(*) FILTER (WHERE account_type = 'ASSET' AND lower(account_name) LIKE '%receivable%')::text AS receivable_count, \
                         COALESCE(SUM({balance_col}) FILTER (WHERE account_type = 'LIABILITY' AND lower(account_name) LIKE '%payable%'), 0)::text AS payables, \
                         COUNT(*) FILTER (WHERE account_type = 'LIABILITY' AND lower(account_name) LIKE '%payable%')::text AS payable_count, \
                         COALESCE(-SUM({balance_col}) FILTER (WHERE account_type IN ('REVENUE','EXPENSE')), 0)::text AS net_income \
                         FROM chart_of_accounts WHERE is_active"
                    ),
                ))
                .await
                .map_err(AccountingError::storage)?
                .ok_or_else(|| {
                    AccountingError::Persistence(PersistenceError::Storage(
                        "overview aggregate row missing".to_string(),
                    ))
                })?;
            let total_assets = render::format_money(&decimal_cell(&row, "total_assets")?);
            let receivables = render::format_money(&decimal_cell(&row, "receivables")?);
            let payables = render::format_money(&decimal_cell(&row, "payables")?);
            let net_income = render::format_money(&decimal_cell(&row, "net_income")?);
            let receivable_count: i64 = row
                .try_get::<String>("", "receivable_count")
                .map_err(AccountingError::storage)?
                .parse()
                .unwrap_or(0);
            let payable_count: i64 = row
                .try_get::<String>("", "payable_count")
                .map_err(AccountingError::storage)?
                .parse()
                .unwrap_or(0);

            // Trailing-window money flow.
            let flow = crate::db::observe::query_one(tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    format!(
                        "SELECT COALESCE(SUM(debit_amount), 0)::text AS money_in, \
                         COALESCE(SUM(credit_amount), 0)::text AS money_out \
                         FROM {entries_from} \
                         WHERE posted_at >= NOW() - ($1 || ' days')::interval"
                    ),
                    [OVERVIEW_WINDOW_DAYS.to_string().into()],
                ))
                .await
                .map_err(AccountingError::storage)?;
            let (money_in, money_out) = match flow {
                Some(row) => (
                    render::format_money(&decimal_cell(&row, "money_in")?),
                    render::format_money(&decimal_cell(&row, "money_out")?),
                ),
                None => ("0.0000".to_string(), "0.0000".to_string()),
            };

            // 3-day activity buckets across the window.
            let bucket_rows = crate::db::observe::query_all(tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    format!(
                        "SELECT LEAST($2::int - 1, GREATEST(0, FLOOR( \
                            EXTRACT(EPOCH FROM (posted_at - (NOW() - ($1 || ' days')::interval))) \
                            / (3.0 * 86400.0))::int))::bigint AS bucket, \
                         COALESCE(SUM(debit_amount + credit_amount), 0)::text AS total \
                         FROM {entries_from} \
                         WHERE posted_at >= NOW() - ($1 || ' days')::interval \
                         GROUP BY bucket"
                    ),
                    [
                        OVERVIEW_WINDOW_DAYS.to_string().into(),
                        (OVERVIEW_BUCKETS as i64).to_string().into(),
                    ],
                ))
                .await
                .map_err(AccountingError::storage)?;
            let mut chart = [Decimal::ZERO; OVERVIEW_BUCKETS];
            for row in bucket_rows {
                let bucket: i64 = row.try_get("", "bucket").map_err(AccountingError::storage)?;
                if let Some(cell) = chart.get_mut(bucket as usize) {
                    *cell += decimal_cell(&row, "total")?;
                }
            }

            // Five most recent postings with account names — same row
            // shape on either lane (canonical keeps the description on
            // the journal head).
            let activity_sql = match lane {
                super::canonical::LaneScope::Legacy => {
                    "SELECT e.id::text AS id, e.journal_entry_id::text AS journal_entry_id, \
                     e.posted_at, e.description, e.debit_amount::text AS debit_amount, \
                     e.credit_amount::text AS credit_amount, a.account_name \
                     FROM projected_ledger_entries e \
                     JOIN chart_of_accounts a ON a.id = e.account_id \
                     ORDER BY e.posted_at DESC, e.id DESC LIMIT 5"
                        .to_string()
                }
                _ => format!(
                    "SELECT e.id::text AS id, e.journal_id::text AS journal_entry_id, \
                     e.posted_at, j.description, e.debit_amount::text AS debit_amount, \
                     e.credit_amount::text AS credit_amount, a.account_name \
                     FROM book_journal_lines e \
                     JOIN book_journals j ON j.id = e.journal_id AND e.book_id = '{}' \
                     JOIN chart_of_accounts a ON a.id = e.account_id \
                     ORDER BY e.posted_at DESC, e.id DESC LIMIT 5",
                    lane.canonical_book()
                ),
            };
            let activity_rows = crate::db::observe::query_all(tx,
                Statement::from_string(DbBackend::Postgres, activity_sql))
                .await
                .map_err(AccountingError::storage)?;
            let mut activity = Vec::with_capacity(activity_rows.len());
            for row in activity_rows {
                let posted_at: chrono::DateTime<chrono::Utc> = row
                    .try_get("", "posted_at")
                    .map_err(AccountingError::storage)?;
                activity.push(OverviewActivity {
                    id: row.try_get("", "id").map_err(AccountingError::storage)?,
                    journal_entry_id: row
                        .try_get("", "journal_entry_id")
                        .map_err(AccountingError::storage)?,
                    posted_at: render::format_utc_isoformat(posted_at),
                    description: row
                        .try_get::<Option<String>>("", "description")
                        .map_err(AccountingError::storage)?
                        .unwrap_or_default(),
                    account_name: row
                        .try_get("", "account_name")
                        .map_err(AccountingError::storage)?,
                    debit_amount: render::format_money(&decimal_cell(&row, "debit_amount")?),
                    credit_amount: render::format_money(&decimal_cell(&row, "credit_amount")?),
                });
            }

            Ok(Overview {
                total_assets,
                receivables,
                receivable_count,
                payables,
                payable_count,
                net_income,
                chart: chart.iter().map(render::format_money).collect(),
                money_in,
                money_out,
                activity,
            })
        })
    })
    .await
}
