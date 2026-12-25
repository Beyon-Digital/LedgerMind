//! The client summary (requirements 4.2 to 4.4): what a firm sees of a client
//! without opening its books. Counts, dates, states and totals only, never a
//! name, a document number or the contents of a record.
//!
//! The worker refreshes one `firm_client_summary` row for every workspace a
//! firm is attached to (the `firms.client_summary` lane in
//! `finance::jobs::compose`), reading the workspace under its own authority
//! through `db::routing`. A workspace no firm is attached to has no row.
//!
//! What each figure counts:
//!
//! | Field | Meaning |
//! |---|---|
//! | `needs_you` | what waits for a person in the workspace, whoever that is: open approval requests, open work items that have no approval, pending suggestions |
//! | `bank_lines_to_review` | bank lines still queued for review |
//! | `receivables_overdue_count`, `payables_overdue_count` | open items past their due date on the workspace's own today, in every currency |
//! | `receivables_overdue_total`, `payables_overdue_total` | what is still open on those items in the functional currency (`currency`); other currencies are never converted and are listed in `by_currency` |
//! | `close_state` | [`CLOSE_OPEN`] or `CLOSED_TO:<YYYY-MM-DD>` ([`close_state`]) |
//! | `next_filing_date` | always empty until a filing calendar exists |
//! | `last_activity_at` | the last command a person ran that succeeded |

use std::collections::{BTreeMap, HashMap};
use std::str::FromStr;

use chrono::{DateTime, Duration, NaiveDate, Utc};
use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DatabaseTransaction, TransactionTrait};
use serde_json::{json, Value};
use uuid::Uuid;

use super::FirmError;
use crate::db::{routing, DbRegistry};
use crate::finance::authorization::{self, ResolvedExecutionContext};
use crate::finance::reporting::coming_up;
use crate::render::{format_money, format_utc_isoformat};
use crate::workspaces::sql;

/// The worker reads a workspace again once its summary is this old.
pub const REFRESH_EVERY_SECS: i64 = 300;

/// `close_state` when no period of the primary book is closed.
pub const CLOSE_OPEN: &str = "OPEN";
/// `close_state` prefix when the books are closed up to a date; the date
/// follows as `YYYY-MM-DD`.
pub const CLOSE_CLOSED_TO: &str = "CLOSED_TO:";

/// One fiscal period of the primary book. `end` is exclusive, as stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Period {
    pub start: NaiveDate,
    pub end: NaiveDate,
    /// `CLOSED` or `LOCKED`. A soft close can still be posted into, so it is
    /// not closed.
    pub closed: bool,
}

/// The books' close state in words a screen reads: `CLOSED_TO:<date>` with
/// the last day of the closed periods that come before the first period still
/// open, or [`CLOSE_OPEN`] when there is none. A period closed after an open
/// one does not count: the books are closed only as far as nothing before is
/// open.
pub fn close_state(periods: &[Period]) -> String {
    let first_open = periods.iter().filter(|p| !p.closed).map(|p| p.start).min();
    periods
        .iter()
        .filter(|p| p.closed && first_open.is_none_or(|open| p.end <= open))
        .map(|p| p.end)
        .max()
        .map(|end| format!("{CLOSE_CLOSED_TO}{}", end - Duration::days(1)))
        .unwrap_or_else(|| CLOSE_OPEN.to_string())
}

/// Overdue receivables and payables in one currency.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CurrencyTotals {
    pub receivables_overdue_count: i64,
    pub receivables_overdue_total: Decimal,
    pub payables_overdue_count: i64,
    pub payables_overdue_total: Decimal,
}

/// What one read of a workspace found.
#[derive(Debug, Clone, PartialEq)]
pub struct Summary {
    pub needs_you: i64,
    pub bank_lines_to_review: i64,
    /// The workspace's functional currency.
    pub currency: Option<String>,
    /// Overdue totals by currency, for the currencies that have any.
    pub by_currency: BTreeMap<String, CurrencyTotals>,
    pub close_state: String,
    pub next_filing_date: Option<NaiveDate>,
    pub last_activity_at: Option<DateTime<Utc>>,
}

impl Summary {
    /// Overdue receivables in every currency.
    pub fn receivables_overdue_count(&self) -> i64 {
        self.by_currency
            .values()
            .map(|t| t.receivables_overdue_count)
            .sum()
    }

    /// Overdue payables in every currency.
    pub fn payables_overdue_count(&self) -> i64 {
        self.by_currency
            .values()
            .map(|t| t.payables_overdue_count)
            .sum()
    }

    /// The functional currency's own totals: zero when nothing is overdue in
    /// it. Other currencies are never added in.
    pub fn functional(&self) -> CurrencyTotals {
        self.currency
            .as_ref()
            .and_then(|currency| self.by_currency.get(currency))
            .cloned()
            .unwrap_or_default()
    }
}

/// What a refresh did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refresh {
    /// No firm is attached to the workspace: it has no summary.
    NotAttached,
    /// The summary is younger than [`REFRESH_EVERY_SECS`].
    Fresh,
    /// The workspace was read and its summary written.
    Refreshed,
}

fn storage<E>(_: E) -> FirmError {
    FirmError::Storage
}

const COUNTS: &str = "\
SELECT (SELECT count(*) FROM approvals a \
         WHERE a.entity_id = $1::uuid AND a.state = 'REQUESTED'::approval_state \
           AND a.expires_at > NOW()) \
     + (SELECT count(*) FROM work_items w \
         WHERE w.entity_id = $1::uuid AND w.status IN ('OPEN', 'BLOCKED') \
           AND (w.snoozed_until IS NULL OR w.snoozed_until <= NOW()) \
           AND NOT EXISTS (SELECT 1 FROM approvals a WHERE a.work_item_id = w.work_item_id)) \
     + (SELECT count(*) FROM ai_suggestions s WHERE s.status = 'PENDING') AS needs_you, \
       (SELECT count(*) FROM bank_statement_lines l \
         WHERE l.entity_id = $1::uuid AND l.recon_status = 'QUEUED') AS bank_lines, \
       (SELECT e.functional_currency::text FROM legal_entity_profile e \
         WHERE e.entity_id = $1::uuid) AS currency, \
       (SELECT MAX(c.recorded_at) FROM command_audit_events c \
         WHERE c.entity_id = $1::uuid AND c.outcome = 'SUCCEEDED'::command_outcome \
           AND c.principal_kind = 'USER') AS last_activity";

/// Open items past their due date, by side and currency. `$2` is the
/// workspace's today: the rule the document lists use for "Overdue".
const OVERDUE: &str = "\
SELECT 'R' AS side, i.currency::text AS currency, count(*) AS items, \
       SUM(i.open_amount)::text AS total \
  FROM ar_open_items i \
 WHERE i.entity_id = $1::uuid AND i.lifecycle = 'OPEN' AND i.open_amount > 0 \
   AND i.due_date < $2::date \
 GROUP BY i.currency \
UNION ALL \
SELECT 'P' AS side, i.currency::text AS currency, count(*) AS items, \
       SUM(i.open_amount)::text AS total \
  FROM ap_open_items i \
 WHERE i.entity_id = $1::uuid AND i.lifecycle = 'OPEN' AND i.open_amount > 0 \
   AND i.due_date < $2::date \
 GROUP BY i.currency";

const PERIODS: &str = "\
SELECT p.start_date::text AS starts, p.end_date::text AS ends, \
       (p.state IN ('CLOSED', 'LOCKED')) AS closed \
  FROM fiscal_periods p \
  JOIN legal_entity_profile e ON e.primary_book_id = p.book_id \
 WHERE e.entity_id = $1::uuid";

fn date(text: &str) -> Result<NaiveDate, FirmError> {
    NaiveDate::parse_from_str(text, "%Y-%m-%d").map_err(storage)
}

/// Read a workspace's summary inside its own tenant transaction.
async fn read_in(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
) -> Result<Summary, FirmError> {
    let entity = ctx.entity_id().to_string();
    let today = coming_up::clock(tx, ctx).await.map_err(storage)?.today;

    let counts = tx
        .query_one(sql(COUNTS, vec![entity.clone().into()]))
        .await?
        .ok_or(FirmError::Storage)?;

    let mut by_currency: BTreeMap<String, CurrencyTotals> = BTreeMap::new();
    for row in tx
        .query_all(sql(
            OVERDUE,
            vec![entity.clone().into(), today.to_string().into()],
        ))
        .await?
    {
        let side: String = row.try_get("", "side")?;
        let currency: String = row.try_get("", "currency")?;
        let items: i64 = row.try_get("", "items")?;
        let total = Decimal::from_str(&row.try_get::<String>("", "total")?).map_err(storage)?;
        let totals = by_currency.entry(currency.trim().to_string()).or_default();
        if side == "R" {
            totals.receivables_overdue_count = items;
            totals.receivables_overdue_total = total;
        } else {
            totals.payables_overdue_count = items;
            totals.payables_overdue_total = total;
        }
    }

    let mut periods = Vec::new();
    for row in tx.query_all(sql(PERIODS, vec![entity.into()])).await? {
        periods.push(Period {
            start: date(&row.try_get::<String>("", "starts")?)?,
            end: date(&row.try_get::<String>("", "ends")?)?,
            closed: row.try_get("", "closed")?,
        });
    }

    Ok(Summary {
        needs_you: counts.try_get("", "needs_you")?,
        bank_lines_to_review: counts.try_get("", "bank_lines")?,
        currency: counts
            .try_get::<Option<String>>("", "currency")?
            .map(|c| c.trim().to_string()),
        by_currency,
        close_state: close_state(&periods),
        // No filing calendar exists yet (the Coming up read carries no
        // statutory date either), so there is no date to give.
        next_filing_date: None,
        last_activity_at: counts.try_get("", "last_activity")?,
    })
}

/// Read a workspace's summary under `ctx`: a read-only snapshot of its own
/// plane, opened through `db::routing` and bound to the context's entity.
pub async fn read(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
) -> Result<Summary, FirmError> {
    let target = authorization::open_routing_target(registry, ctx.route())
        .await
        .map_err(storage)?;
    let owned = ctx.clone();
    routing::with_tenant_connection(registry, target, move |tx| {
        Box::pin(async move {
            tx.execute_unprepared("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
                .await?;
            authorization::verify_execution_binding(tx, &owned)
                .await
                .map_err(|_| FirmError::Forbidden)?;
            read_in(tx, &owned).await
        })
    })
    .await
}

fn count(value: i64) -> i32 {
    i32::try_from(value).unwrap_or(i32::MAX)
}

/// Write a workspace's summary, or remove it when no firm is attached any
/// more. `true` when it was written. The attachment is read under a share
/// lock, so ending it at the same moment waits and then removes this row.
pub async fn store(
    registry: &DbRegistry,
    tenant_id: Uuid,
    summary: &Summary,
) -> Result<bool, FirmError> {
    let tx = registry.catalog.begin().await?;
    let attached = tx
        .query_one(sql(
            "SELECT 1 AS one FROM global_catalog.firm_clients c \
             JOIN global_catalog.firms f ON f.id = c.firm_id \
             WHERE c.tenant_id = $1 AND c.status = 'ACTIVE' AND f.status = 'ACTIVE' \
             LIMIT 1 FOR SHARE OF c",
            vec![tenant_id.into()],
        ))
        .await?
        .is_some();
    if !attached {
        tx.execute(sql(
            "DELETE FROM global_catalog.firm_client_summary WHERE tenant_id = $1",
            vec![tenant_id.into()],
        ))
        .await?;
        tx.commit().await?;
        return Ok(false);
    }
    let functional = summary.functional();
    tx.execute(sql(
        "INSERT INTO global_catalog.firm_client_summary \
         (tenant_id, needs_you, bank_lines_to_review, receivables_overdue_count, \
          receivables_overdue_total, payables_overdue_count, payables_overdue_total, \
          currency, close_state, next_filing_date, last_activity_at, refreshed_at) \
         VALUES ($1, $2, $3, $4, $5::numeric, $6, $7::numeric, $8, $9, $10::date, $11, NOW()) \
         ON CONFLICT (tenant_id) DO UPDATE SET \
           needs_you = EXCLUDED.needs_you, \
           bank_lines_to_review = EXCLUDED.bank_lines_to_review, \
           receivables_overdue_count = EXCLUDED.receivables_overdue_count, \
           receivables_overdue_total = EXCLUDED.receivables_overdue_total, \
           payables_overdue_count = EXCLUDED.payables_overdue_count, \
           payables_overdue_total = EXCLUDED.payables_overdue_total, \
           currency = EXCLUDED.currency, close_state = EXCLUDED.close_state, \
           next_filing_date = EXCLUDED.next_filing_date, \
           last_activity_at = EXCLUDED.last_activity_at, refreshed_at = NOW()",
        vec![
            tenant_id.into(),
            count(summary.needs_you).into(),
            count(summary.bank_lines_to_review).into(),
            count(summary.receivables_overdue_count()).into(),
            format_money(&functional.receivables_overdue_total).into(),
            count(summary.payables_overdue_count()).into(),
            format_money(&functional.payables_overdue_total).into(),
            summary.currency.clone().into(),
            summary.close_state.clone().into(),
            summary.next_filing_date.map(|d| d.to_string()).into(),
            summary.last_activity_at.into(),
        ],
    ))
    .await?;
    tx.execute(sql(
        "DELETE FROM global_catalog.firm_client_summary_currencies WHERE tenant_id = $1",
        vec![tenant_id.into()],
    ))
    .await?;
    for (currency, totals) in &summary.by_currency {
        tx.execute(sql(
            "INSERT INTO global_catalog.firm_client_summary_currencies \
             (tenant_id, currency, receivables_overdue_count, receivables_overdue_total, \
              payables_overdue_count, payables_overdue_total) \
             VALUES ($1, $2, $3, $4::numeric, $5, $6::numeric)",
            vec![
                tenant_id.into(),
                currency.clone().into(),
                count(totals.receivables_overdue_count).into(),
                format_money(&totals.receivables_overdue_total).into(),
                count(totals.payables_overdue_count).into(),
                format_money(&totals.payables_overdue_total).into(),
            ],
        ))
        .await?;
    }
    tx.commit().await?;
    Ok(true)
}

/// Read the workspace behind `ctx` and write its summary now, whatever its
/// age. A workspace no firm is attached to is not read, and loses any summary
/// it still has.
pub async fn refresh(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
) -> Result<Refresh, FirmError> {
    refresh_older_than(registry, ctx, 0).await
}

/// [`refresh`] for the worker's lane: a summary younger than
/// [`REFRESH_EVERY_SECS`] is left as it is, so a pass costs one catalog read
/// for a workspace that has nothing to do.
pub async fn refresh_due(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
) -> Result<Refresh, FirmError> {
    refresh_older_than(registry, ctx, REFRESH_EVERY_SECS).await
}

async fn refresh_older_than(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    seconds: i64,
) -> Result<Refresh, FirmError> {
    let tenant_id = ctx.tenant_id();
    let state = registry
        .catalog
        .query_one(sql(
            "SELECT EXISTS (SELECT 1 FROM global_catalog.firm_clients c \
                             JOIN global_catalog.firms f ON f.id = c.firm_id \
                            WHERE c.tenant_id = $1 AND c.status = 'ACTIVE' \
                              AND f.status = 'ACTIVE') AS attached, \
                    (SELECT s.refreshed_at > NOW() - ($2::int * INTERVAL '1 second') \
                       FROM global_catalog.firm_client_summary s \
                      WHERE s.tenant_id = $1) AS fresh",
            vec![tenant_id.into(), count(seconds).into()],
        ))
        .await?
        .ok_or(FirmError::Storage)?;
    // `fresh` is NULL when the workspace has no summary row.
    let fresh: Option<bool> = state.try_get("", "fresh")?;
    if !state.try_get::<bool>("", "attached")? {
        if fresh.is_some() {
            registry
                .catalog
                .execute(sql(
                    "DELETE FROM global_catalog.firm_client_summary s \
                      WHERE s.tenant_id = $1 AND NOT EXISTS ( \
                            SELECT 1 FROM global_catalog.firm_clients c \
                              JOIN global_catalog.firms f ON f.id = c.firm_id \
                             WHERE c.tenant_id = s.tenant_id AND c.status = 'ACTIVE' \
                               AND f.status = 'ACTIVE')",
                    vec![tenant_id.into()],
                ))
                .await?;
        }
        return Ok(Refresh::NotAttached);
    }
    if fresh == Some(true) {
        return Ok(Refresh::Fresh);
    }
    let summary = read(registry, ctx).await?;
    Ok(if store(registry, tenant_id, &summary).await? {
        Refresh::Refreshed
    } else {
        Refresh::NotAttached
    })
}

fn totals_json(currency: &str, totals: &CurrencyTotals) -> Value {
    json!({
        "currency": currency,
        "receivables_overdue_count": totals.receivables_overdue_count,
        "receivables_overdue_total": format_money(&totals.receivables_overdue_total),
        "payables_overdue_count": totals.payables_overdue_count,
        "payables_overdue_total": format_money(&totals.payables_overdue_total),
    })
}

/// The stored summaries of a firm's clients, by workspace, as the client list
/// answers them. Money is rendered by `render::format_money` and timestamps by
/// `render::format_utc_isoformat`. `by_currency` lists the functional
/// currency first, then the others by code.
pub(super) async fn for_firm(
    conn: &impl ConnectionTrait,
    firm_id: Uuid,
) -> Result<HashMap<String, Value>, FirmError> {
    const CLIENTS: &str = "SELECT c.tenant_id FROM global_catalog.firm_clients c \
                           WHERE c.firm_id = $1 AND c.status = 'ACTIVE'";
    let mut currencies: HashMap<Uuid, Vec<(String, CurrencyTotals)>> = HashMap::new();
    for row in conn
        .query_all(sql(
            &format!(
                "SELECT x.tenant_id, x.currency::text AS currency, \
                        x.receivables_overdue_count AS r_count, \
                        x.receivables_overdue_total::text AS r_total, \
                        x.payables_overdue_count AS p_count, \
                        x.payables_overdue_total::text AS p_total \
                   FROM global_catalog.firm_client_summary_currencies x \
                  WHERE x.tenant_id IN ({CLIENTS}) ORDER BY x.tenant_id, x.currency"
            ),
            vec![firm_id.into()],
        ))
        .await?
    {
        let money = |column: &str| -> Result<Decimal, FirmError> {
            Decimal::from_str(&row.try_get::<String>("", column)?).map_err(storage)
        };
        currencies
            .entry(row.try_get("", "tenant_id")?)
            .or_default()
            .push((
                row.try_get("", "currency")?,
                CurrencyTotals {
                    receivables_overdue_count: i64::from(row.try_get::<i32>("", "r_count")?),
                    receivables_overdue_total: money("r_total")?,
                    payables_overdue_count: i64::from(row.try_get::<i32>("", "p_count")?),
                    payables_overdue_total: money("p_total")?,
                },
            ));
    }

    let mut out = HashMap::new();
    for row in conn
        .query_all(sql(
            &format!(
                "SELECT s.tenant_id, s.needs_you, s.bank_lines_to_review, \
                        s.receivables_overdue_count AS r_count, \
                        s.receivables_overdue_total::text AS r_total, \
                        s.payables_overdue_count AS p_count, \
                        s.payables_overdue_total::text AS p_total, \
                        s.currency::text AS currency, s.close_state, \
                        s.next_filing_date::text AS next_filing_date, \
                        s.last_activity_at, s.refreshed_at \
                   FROM global_catalog.firm_client_summary s \
                  WHERE s.tenant_id IN ({CLIENTS})"
            ),
            vec![firm_id.into()],
        ))
        .await?
    {
        let tenant_id: Uuid = row.try_get("", "tenant_id")?;
        let money = |column: &str| -> Result<String, FirmError> {
            Decimal::from_str(&row.try_get::<String>("", column)?)
                .map(|value| format_money(&value))
                .map_err(storage)
        };
        let currency: Option<String> = row.try_get("", "currency")?;
        let mut listed = currencies.remove(&tenant_id).unwrap_or_default();
        listed.sort_by_key(|(code, _)| (Some(code) != currency.as_ref(), code.clone()));
        out.insert(
            tenant_id.to_string(),
            json!({
                "needs_you": row.try_get::<i32>("", "needs_you")?,
                "bank_lines_to_review": row.try_get::<i32>("", "bank_lines_to_review")?,
                "receivables_overdue_count": row.try_get::<i32>("", "r_count")?,
                "receivables_overdue_total": money("r_total")?,
                "payables_overdue_count": row.try_get::<i32>("", "p_count")?,
                "payables_overdue_total": money("p_total")?,
                "currency": currency,
                "by_currency": listed
                    .iter()
                    .map(|(code, totals)| totals_json(code, totals))
                    .collect::<Vec<_>>(),
                "close_state": row.try_get::<Option<String>>("", "close_state")?,
                "next_filing_date": row.try_get::<Option<String>>("", "next_filing_date")?,
                "last_activity_at": row
                    .try_get::<Option<DateTime<Utc>>>("", "last_activity_at")?
                    .map(format_utc_isoformat),
                "refreshed_at": format_utc_isoformat(
                    row.try_get::<DateTime<Utc>>("", "refreshed_at")?,
                ),
            }),
        );
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn day(text: &str) -> NaiveDate {
        NaiveDate::parse_from_str(text, "%Y-%m-%d").unwrap()
    }

    fn period(start: &str, end: &str, closed: bool) -> Period {
        Period {
            start: day(start),
            end: day(end),
            closed,
        }
    }

    #[test]
    fn books_with_no_closed_period_are_open() {
        assert_eq!(close_state(&[]), "OPEN");
        assert_eq!(
            close_state(&[period("2026-04-01", "2026-05-01", false)]),
            "OPEN"
        );
    }

    #[test]
    fn books_are_closed_to_the_last_day_before_the_first_open_period() {
        let periods = [
            period("2026-04-01", "2026-05-01", true),
            period("2026-05-01", "2026-06-01", true),
            period("2026-06-01", "2026-07-01", false),
            // Closed out of order: it does not move the date.
            period("2026-07-01", "2026-08-01", true),
        ];
        assert_eq!(close_state(&periods), "CLOSED_TO:2026-05-31");
        // Order of the rows does not matter.
        let mut reversed = periods;
        reversed.reverse();
        assert_eq!(close_state(&reversed), "CLOSED_TO:2026-05-31");
        // Every period closed: closed to the last day of the last one.
        assert_eq!(
            close_state(&[
                period("2026-04-01", "2026-05-01", true),
                period("2026-05-01", "2026-06-01", true),
            ]),
            "CLOSED_TO:2026-05-31"
        );
        // The first period is open: nothing is closed.
        assert_eq!(
            close_state(&[
                period("2026-04-01", "2026-05-01", false),
                period("2026-05-01", "2026-06-01", true),
            ]),
            "OPEN"
        );
    }

    #[test]
    fn the_single_currency_figures_are_the_functional_currencys_own() {
        let mut by_currency = BTreeMap::new();
        by_currency.insert(
            "INR".to_string(),
            CurrencyTotals {
                receivables_overdue_count: 2,
                receivables_overdue_total: Decimal::new(15_000_000, 4),
                payables_overdue_count: 0,
                payables_overdue_total: Decimal::ZERO,
            },
        );
        by_currency.insert(
            "USD".to_string(),
            CurrencyTotals {
                receivables_overdue_count: 1,
                receivables_overdue_total: Decimal::new(999_900, 4),
                payables_overdue_count: 3,
                payables_overdue_total: Decimal::new(100_000, 4),
            },
        );
        let summary = Summary {
            needs_you: 0,
            bank_lines_to_review: 0,
            currency: Some("INR".to_string()),
            by_currency,
            close_state: CLOSE_OPEN.to_string(),
            next_filing_date: None,
            last_activity_at: None,
        };
        // Counts span every currency; totals are never converted or added.
        assert_eq!(summary.receivables_overdue_count(), 3);
        assert_eq!(summary.payables_overdue_count(), 3);
        assert_eq!(
            format_money(&summary.functional().receivables_overdue_total),
            "1500.0000"
        );
        assert_eq!(
            format_money(&summary.functional().payables_overdue_total),
            "0.0000"
        );
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(256))]
        /// The close state is one of the two fixed forms, and its date is the
        /// day before the first open period whenever the periods are
        /// consecutive and some leading run of them is closed.
        #[test]
        fn close_state_names_the_end_of_the_leading_closed_run(
            closed in proptest::collection::vec(any::<bool>(), 0..24),
        ) {
            let first = day("2025-04-01");
            let periods: Vec<Period> = closed
                .iter()
                .enumerate()
                .map(|(i, closed)| Period {
                    start: first + Duration::days(30 * i as i64),
                    end: first + Duration::days(30 * (i as i64 + 1)),
                    closed: *closed,
                })
                .collect();
            let leading = closed.iter().take_while(|c| **c).count();
            let expected = if leading == 0 {
                CLOSE_OPEN.to_string()
            } else {
                format!(
                    "{CLOSE_CLOSED_TO}{}",
                    first + Duration::days(30 * leading as i64 - 1)
                )
            };
            prop_assert_eq!(close_state(&periods), expected);
        }
    }
}
