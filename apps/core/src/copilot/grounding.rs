//! The `Grounding_Builder` — tenant-scoped, resolver-sourced grounding.
//!
//! Port of `finops_api.copilot.grounding`: assembles a read-only
//! [`GroundingContext`] for one validated [`TenantContext`], reading
//! **exclusively** through the tenant-scoped routing stack
//! (`resolve_target` + `with_tenant_connection`) so unqualified table reads
//! can only touch the acting tenant's schema.
//!
//! * Money is exact decimal rendered through `render::format_money` — never a
//!   float (Requirement 5.4).
//! * Fail closed: any routing failure becomes
//!   [`GroundingUnavailableError`] and yields NO context (Requirement 11.2).
//! * [`GroundingContext::render`] is deterministic — identical grounding
//!   renders byte-identical text, keeping capability output reproducible under
//!   scripted LMs (Requirement 11.5).

use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use std::str::FromStr;

use crate::auth::TenantContext;
use crate::copilot::errors::GroundingUnavailableError;
use crate::db::{self, DbRegistry};
use crate::render;

/// Default caps bounding prompt size deterministically.
pub const DEFAULT_MAX_ACCOUNTS: usize = 200;
pub const DEFAULT_MAX_LEDGER_ENTRIES: usize = 100;
pub const DEFAULT_MAX_RECENT_EVENTS: usize = 50;

/// Caps on how many rows of each kind enter the snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroundingOptions {
    pub max_accounts: usize,
    pub max_ledger_entries: usize,
    pub max_recent_events: usize,
}

impl Default for GroundingOptions {
    fn default() -> Self {
        Self {
            max_accounts: DEFAULT_MAX_ACCOUNTS,
            max_ledger_entries: DEFAULT_MAX_LEDGER_ENTRIES,
            max_recent_events: DEFAULT_MAX_RECENT_EVENTS,
        }
    }
}

/// One chart-of-accounts row in the snapshot.
#[derive(Debug, Clone, PartialEq)]
pub struct AccountSnapshot {
    pub id: String,
    pub account_number: String,
    pub account_name: String,
    pub account_type: String,
    /// Exact Monetary_String (Requirement 5.4).
    pub balance: String,
    pub is_active: bool,
}

/// One projected ledger entry in the snapshot.
#[derive(Debug, Clone, PartialEq)]
pub struct LedgerEntrySnapshot {
    pub id: String,
    pub account_id: String,
    pub journal_entry_id: String,
    pub debit_amount: String,
    pub credit_amount: String,
    pub description: Option<String>,
    pub posted_at: String,
}

/// One recent event in the snapshot (activity context only, no payload).
#[derive(Debug, Clone, PartialEq)]
pub struct EventSnapshot {
    pub event_id: String,
    pub aggregate_type: String,
    pub aggregate_id: String,
    pub version: i64,
    pub event_type: String,
    pub created_at: String,
}

/// A read-only, tenant-scoped snapshot supplied to every capability module.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct GroundingContext {
    pub tenant_id: String,
    pub accounts: Vec<AccountSnapshot>,
    pub ledger_entries: Vec<LedgerEntrySnapshot>,
    pub recent_events: Vec<EventSnapshot>,
}

impl GroundingContext {
    /// Render the deterministic textual snapshot bound to module input fields
    /// as DATA — never merged into an instruction.
    pub fn render(&self) -> String {
        let mut lines = vec![format!("TENANT: {}", self.tenant_id)];

        lines.push(format!("ACCOUNTS ({}):", self.accounts.len()));
        for account in &self.accounts {
            let active = if account.is_active {
                "active"
            } else {
                "inactive"
            };
            lines.push(format!(
                "- [{}] {} ({}) balance={} {}",
                account.account_number,
                account.account_name,
                account.account_type,
                account.balance,
                active
            ));
        }

        lines.push(format!("LEDGER_ENTRIES ({}):", self.ledger_entries.len()));
        for entry in &self.ledger_entries {
            // Trailing-space parity with Python's `.rstrip()` on empty descriptions.
            lines.push(
                format!(
                    "- {} account={} journal={} debit={} credit={} {}",
                    entry.posted_at,
                    entry.account_id,
                    entry.journal_entry_id,
                    entry.debit_amount,
                    entry.credit_amount,
                    entry.description.clone().unwrap_or_default()
                )
                .trim_end()
                .to_string(),
            );
        }

        lines.push(format!("RECENT_EVENTS ({}):", self.recent_events.len()));
        for event in &self.recent_events {
            lines.push(format!(
                "- {} {}#{} v{} {}",
                event.created_at,
                event.aggregate_type,
                event.aggregate_id,
                event.version,
                event.event_type
            ));
        }

        lines.join("\n")
    }
}

fn money_from_text(text: Option<String>) -> Result<String, rust_decimal::Error> {
    match text {
        Some(text) => Ok(render::format_money(&Decimal::from_str(&text)?)),
        None => Ok("0.0000".to_string()),
    }
}

/// Assemble the acting tenant's [`GroundingContext`] via tenant-scoped reads.
///
/// Every statement runs on the routed connection for `ctx.tenant_id`; a
/// routing failure yields [`GroundingUnavailableError`] with NO context
/// (fail closed), so downstream no advisory output is produced.
pub async fn build_grounding(
    registry: &DbRegistry,
    ctx: &TenantContext,
    options: Option<GroundingOptions>,
) -> Result<GroundingContext, GroundingUnavailableError> {
    let options = options.unwrap_or_default();

    let target = db::routing::resolve_target(registry, ctx)
        .await
        .map_err(|_| GroundingUnavailableError::new(&ctx.tenant_id))?;

    let tenant_id = ctx.tenant_id.clone();
    db::with_tenant_connection::<GroundingContext, crate::errors::PersistenceError, _>(
        registry,
        target,
        |tx| {
            Box::pin(async move {
                use sea_orm::{ConnectionTrait, DbBackend, Statement};

                // Activated tenants ground on the canonical projections —
                // the retired cache table/column never feeds an advisory
                // snapshot (same rule as the perimeter reads).
                let lane = crate::accounting::canonical::scope(tx)
                    .await
                    .map_err(db::routing::db_err)?;
                let balance_col = match lane {
                    crate::accounting::canonical::LaneScope::Legacy => {
                        "current_balance".to_string()
                    }
                    _ => crate::accounting::canonical::balance_expr(
                        lane.canonical_book(),
                        "chart_of_accounts",
                    ),
                };

                let account_rows = tx
                    .query_all(Statement::from_sql_and_values(
                        DbBackend::Postgres,
                        format!(
                            "SELECT id::text AS id, account_number, account_name, account_type, \
                             {balance_col}::text AS current_balance, is_active \
                             FROM chart_of_accounts \
                             ORDER BY account_number ASC, id ASC LIMIT $1"
                        ),
                        [(options.max_accounts as i64).into()],
                    ))
                    .await
                    .map_err(db::routing::db_err)?;

                let mut accounts = Vec::with_capacity(account_rows.len());
                for row in account_rows {
                    accounts.push(AccountSnapshot {
                        id: row.try_get("", "id").map_err(db::routing::db_err)?,
                        account_number: row
                            .try_get("", "account_number")
                            .map_err(db::routing::db_err)?,
                        account_name: row
                            .try_get("", "account_name")
                            .map_err(db::routing::db_err)?,
                        account_type: row
                            .try_get("", "account_type")
                            .map_err(db::routing::db_err)?,
                        balance: money_from_text(
                            row.try_get::<Option<String>>("", "current_balance")
                                .map_err(db::routing::db_err)?,
                        )
                        .map_err(|e| {
                            db::routing::db_err(sea_orm::DbErr::Custom(format!(
                                "decimal decode: {e}"
                            )))
                        })?,
                        is_active: row
                            .try_get::<bool>("", "is_active")
                            .map_err(db::routing::db_err)?,
                    });
                }

                let (entries_from, journal_col, desc_col) = match lane {
                    crate::accounting::canonical::LaneScope::Legacy => (
                        "projected_ledger_entries e".to_string(),
                        "e.journal_entry_id",
                        "e.description",
                    ),
                    _ => (
                        crate::accounting::canonical::ledger_from(lane.canonical_book()),
                        "e.journal_id",
                        "j.description",
                    ),
                };
                let entry_rows = tx
                    .query_all(Statement::from_sql_and_values(
                        DbBackend::Postgres,
                        format!(
                            "SELECT e.id::text AS id, e.account_id::text AS account_id, \
                             {journal_col}::text AS journal_entry_id, \
                             e.debit_amount::text AS debit_amount, \
                             e.credit_amount::text AS credit_amount, \
                             {desc_col} AS description, e.posted_at \
                             FROM {entries_from} \
                             ORDER BY e.posted_at DESC, e.id ASC LIMIT $1"
                        ),
                        [(options.max_ledger_entries as i64).into()],
                    ))
                    .await
                    .map_err(db::routing::db_err)?;

                let mut ledger_entries = Vec::with_capacity(entry_rows.len());
                for row in entry_rows {
                    let posted_at: DateTime<Utc> =
                        row.try_get("", "posted_at").map_err(db::routing::db_err)?;
                    ledger_entries.push(LedgerEntrySnapshot {
                        id: row.try_get("", "id").map_err(db::routing::db_err)?,
                        account_id: row.try_get("", "account_id").map_err(db::routing::db_err)?,
                        journal_entry_id: row
                            .try_get("", "journal_entry_id")
                            .map_err(db::routing::db_err)?,
                        debit_amount: money_from_text(
                            row.try_get::<Option<String>>("", "debit_amount")
                                .map_err(db::routing::db_err)?,
                        )
                        .map_err(|e| {
                            db::routing::db_err(sea_orm::DbErr::Custom(format!(
                                "decimal decode: {e}"
                            )))
                        })?,
                        credit_amount: money_from_text(
                            row.try_get::<Option<String>>("", "credit_amount")
                                .map_err(db::routing::db_err)?,
                        )
                        .map_err(|e| {
                            db::routing::db_err(sea_orm::DbErr::Custom(format!(
                                "decimal decode: {e}"
                            )))
                        })?,
                        description: row
                            .try_get::<Option<String>>("", "description")
                            .map_err(db::routing::db_err)?,
                        posted_at: render::format_utc_isoformat(posted_at),
                    });
                }

                let event_rows = tx
                    .query_all(Statement::from_sql_and_values(
                        DbBackend::Postgres,
                        "SELECT event_id::text AS event_id, aggregate_type, \
                     aggregate_id::text AS aggregate_id, version::bigint AS version, \
                     event_type, created_at \
                     FROM events ORDER BY id DESC LIMIT $1",
                        [(options.max_recent_events as i64).into()],
                    ))
                    .await
                    .map_err(db::routing::db_err)?;

                let mut recent_events = Vec::with_capacity(event_rows.len());
                for row in event_rows {
                    let created_at: DateTime<Utc> =
                        row.try_get("", "created_at").map_err(db::routing::db_err)?;
                    recent_events.push(EventSnapshot {
                        event_id: row.try_get("", "event_id").map_err(db::routing::db_err)?,
                        aggregate_type: row
                            .try_get("", "aggregate_type")
                            .map_err(db::routing::db_err)?,
                        aggregate_id: row
                            .try_get("", "aggregate_id")
                            .map_err(db::routing::db_err)?,
                        version: row.try_get("", "version").map_err(db::routing::db_err)?,
                        event_type: row.try_get("", "event_type").map_err(db::routing::db_err)?,
                        created_at: render::format_utc_isoformat(created_at),
                    });
                }

                Ok(GroundingContext {
                    tenant_id,
                    accounts,
                    ledger_entries,
                    recent_events,
                })
            })
        },
    )
    .await
    .map_err(|_| GroundingUnavailableError::new(&ctx.tenant_id))
}
