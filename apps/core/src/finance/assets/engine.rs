//! The schedule engine — charge-line math and occurrence-grid
//! materialization (handoff §14.3).
//!
//! A schedule version resolves its assumptions into `charge_lines`: one
//! line per schedule month, month-aligned, each carrying an exact 4dp
//! amount. Materialization groups charge lines by the covering fiscal
//! period of each mapped book — one live occurrence per
//! (schedule, book, fiscal period, kind). The fiscal calendar is the
//! posting grain, so a quarterly book simply aggregates the months it
//! covers.
//!
//! Two rules are load-bearing:
//!
//! - **Exact closure** — each charge line is `round4(base/periods)` except
//!   the last, which takes `base - Σ previous`. Totals reconcile to the
//!   base to the cent; nothing is rounded into existence.
//! - **The posted/unposted barrier** — revision supersedes only PENDING
//!   occurrences and re-materializes from the first unposted period
//!   forward. POSTED rows are never touched: posted history is immutable.

use std::collections::BTreeMap;

use chrono::{Datelike, NaiveDate};
use rust_decimal::Decimal;
use rust_decimal::RoundingStrategy;
use sea_orm::{ConnectionTrait, DatabaseTransaction, Statement};
use uuid::Uuid;

use crate::finance::books::store as book_store;
use crate::finance::commands::digest;
use crate::finance::context::{self, AccountingDate};

use super::error::AssetsError;
use super::types::{method, ChargeLine, OccurrenceKind};

fn days_in_month(y: i32, m: u32) -> u32 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 {
                29
            } else {
                28
            }
        }
        _ => 0,
    }
}

/// `first_of_month` + `months` — month-aligned, never mid-month.
pub fn first_of_month(d: &AccountingDate) -> AccountingDate {
    let n = d.naive();
    AccountingDate::from_ymd(n.year(), n.month(), 1).expect("first of month")
}

/// Add `months` calendar months to a first-of-month date.
pub fn add_months(start: &AccountingDate, months: i64) -> AccountingDate {
    let n = start.naive();
    let total = (n.year() as i64) * 12 + (n.month() as i64 - 1) + months;
    let y = (total / 12) as i32;
    let m = (total % 12 + 1) as u32;
    AccountingDate::from_ymd(y, m, 1).expect("month arithmetic")
}

/// The last calendar day of the month containing `d`.
fn last_of_month(d: &AccountingDate) -> AccountingDate {
    let n = d.naive();
    AccountingDate::from_ymd(n.year(), n.month(), days_in_month(n.year(), n.month()))
        .expect("last of month")
}

/// Round to the contract scale (4dp) HALF_EVEN — the only rounding money
/// ever sees.
pub fn round4(v: Decimal) -> Decimal {
    v.round_dp_with_strategy(4, RoundingStrategy::MidpointNearestEven)
}

/// Deterministic occurrence identity — derivable from the natural key
/// alone, stable across replays, nothing consults generated rows.
pub fn occurrence_identity(
    schedule_id: &Uuid,
    book_id: &Uuid,
    fiscal_period_id: &Uuid,
    kind: OccurrenceKind,
    schedule_version_id: &Uuid,
) -> Uuid {
    let digest = digest::sha256(
        format!(
            "ledgermind/finance/fa-occurrence/v1\0{schedule_id}:{book_id}:{fiscal_period_id}:{}:{schedule_version_id}",
            kind.as_str()
        )
        .as_bytes(),
    );
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&digest[..16]);
    Uuid::from_bytes(bytes)
}

/// The natural occurrence key — `(subject|book|period|version|kind)` —
/// carried on the row for reads and the UNIQUE guard.
pub fn occurrence_key(
    subject_id: &Uuid,
    book_id: &Uuid,
    fiscal_period_id: &Uuid,
    kind: OccurrenceKind,
    schedule_version_id: &Uuid,
) -> String {
    format!(
        "{subject_id}|{book_id}|{fiscal_period_id}|{schedule_version_id}|{}",
        kind.as_str()
    )
}

// ---------------------------------------------------------------------------
// Charge-line resolution — the one bounded method: STRAIGHT_LINE.
// ---------------------------------------------------------------------------

/// Straight-line charge lines over `periods` calendar months starting at
/// the month containing `start`. When `start` is not the first of its
/// month, the first line is day-prorated (`days_in_service / days_in_month`
/// of the level amount); the final line always takes the exact residual so
/// the lines sum to `base` to the cent.
///
/// `base` is the depreciable/allocable total (already residual-adjusted).
pub fn straight_line_lines(
    start: &AccountingDate,
    periods: i64,
    base: Decimal,
    prorate_first: bool,
) -> Result<Vec<ChargeLine>, AssetsError> {
    if periods <= 0 {
        return Err(AssetsError::unbalanced("periods_bound"));
    }
    if base.is_sign_negative() {
        return Err(AssetsError::unbalanced("base_negative"));
    }
    let start_month = first_of_month(start);
    let level = round4(base / Decimal::from(periods));

    let mut lines = Vec::with_capacity(periods as usize);
    let mut allocated = Decimal::ZERO;
    for i in 0..periods {
        let period_start = add_months(&start_month, i);
        let period_end = add_months(&start_month, i + 1);
        let mut amount = if i == periods - 1 {
            // Exact closure — the residual lives on the last line.
            base - allocated
        } else {
            level
        };
        if i == 0 && prorate_first && start.naive() > period_start.naive() {
            let days_in = Decimal::from(days_in_month(
                period_start.naive().year(),
                period_start.naive().month(),
            ));
            let service_days =
                Decimal::from((period_end.naive() - start.naive()).num_days().max(0));
            amount = round4(level * service_days / days_in);
        }
        lines.push(ChargeLine {
            period_start,
            period_end,
            amount,
        });
        allocated += amount;
    }
    debug_assert_eq!(allocated, base);
    Ok(lines)
}

/// The lease STRAIGHTLINE adapter — level expense over the term. Only
/// valid when `term_months % payment_frequency_months == 0`.
pub fn lease_straightline_lines(
    commencement: &AccountingDate,
    term_months: i64,
    payment_amount: Decimal,
    payment_frequency_months: i64,
) -> Result<Vec<ChargeLine>, AssetsError> {
    if payment_frequency_months <= 0 || term_months % payment_frequency_months != 0 {
        return Err(AssetsError::unbalanced("lease_term_frequency"));
    }
    let total = payment_amount * Decimal::from(term_months / payment_frequency_months);
    straight_line_lines(commencement, term_months, total, false)
}

// ---------------------------------------------------------------------------
// Spec JSONB — the resolved assumption set carried on each version.
// ---------------------------------------------------------------------------

/// Serialize resolved charge lines into the spec's `charge_lines` array.
fn charge_lines_json(lines: &[ChargeLine]) -> serde_json::Value {
    serde_json::Value::Array(
        lines
            .iter()
            .map(|l| {
                serde_json::json!({
                    "period_start": l.period_start.to_db_string(),
                    "period_end": l.period_end.to_db_string(),
                    "amount": crate::render::format_money(&l.amount),
                })
            })
            .collect(),
    )
}

/// Build a version spec for a depreciation/deferral/lease schedule.
pub fn build_spec(
    method_name: &str,
    currency: &str,
    debit_account: &str,
    credit_account: &str,
    base: Decimal,
    lines: &[ChargeLine],
    facts: serde_json::Value,
) -> serde_json::Value {
    let mut spec = serde_json::json!({
        "method": method_name,
        "currency": currency,
        "debit_account": debit_account,
        "credit_account": credit_account,
        "base": crate::render::format_money(&base),
        "charge_lines": charge_lines_json(lines),
    });
    if let serde_json::Value::Object(f) = facts {
        for (k, v) in f {
            spec[k] = v;
        }
    }
    spec
}

/// The digest a version spec binds — `sha256` over the canonical form.
pub fn spec_digest(spec: &serde_json::Value) -> String {
    digest::sha256_hex(&digest::canonical_json(spec))
}

/// Parse the version spec's typed fields.
pub struct ResolvedSpec {
    pub currency: String,
    pub debit_account: String,
    pub credit_account: String,
    pub base: Decimal,
    pub charge_lines: Vec<ChargeLine>,
}

fn spec_str<'a>(spec: &'a serde_json::Value, key: &str) -> Result<&'a str, AssetsError> {
    spec.get(key)
        .and_then(|v| v.as_str())
        .ok_or_else(|| AssetsError::dependency(format!("spec_missing:{key}")))
}

/// Decode a stored spec back into charge lines — used when posting an
/// occurrence (the stored spec IS the reviewed assumption; the engine
/// never re-derives amounts behind the row's back).
pub fn decode_spec(spec: &serde_json::Value) -> Result<ResolvedSpec, AssetsError> {
    let currency = spec_str(spec, "currency")?.to_string();
    let debit_account = spec_str(spec, "debit_account")?.to_string();
    let credit_account = spec_str(spec, "credit_account")?.to_string();
    let base_raw = spec_str(spec, "base")?;
    let base = base_raw
        .parse::<Decimal>()
        .map_err(|_| AssetsError::dependency("spec_base_decode"))?;
    let lines_json = spec
        .get("charge_lines")
        .and_then(|v| v.as_array())
        .ok_or_else(|| AssetsError::dependency("spec_missing:charge_lines"))?;
    let mut lines = Vec::with_capacity(lines_json.len());
    for line in lines_json {
        let start = spec_str(line, "period_start")?;
        let end = spec_str(line, "period_end")?;
        let amount = spec_str(line, "amount")?;
        lines.push(ChargeLine {
            period_start: AccountingDate::parse(start)
                .map_err(|_| AssetsError::dependency("spec_date_decode"))?,
            period_end: AccountingDate::parse(end)
                .map_err(|_| AssetsError::dependency("spec_date_decode"))?,
            amount: amount
                .parse::<Decimal>()
                .map_err(|_| AssetsError::dependency("spec_amount_decode"))?,
        });
    }
    Ok(ResolvedSpec {
        currency,
        debit_account,
        credit_account,
        base,
        charge_lines: lines,
    })
}

// ---------------------------------------------------------------------------
// Grid materialization — charge lines × mapped books × fiscal periods.
// ---------------------------------------------------------------------------

/// One materialized occurrence ready to insert.
pub struct GridCell {
    pub occurrence_id: Uuid,
    pub occurrence_key: String,
    pub book_id: Uuid,
    pub fiscal_period_id: Uuid,
    /// Schedule-relative ordinal of the first charge line in the group.
    pub seq: i64,
    pub accounting_date: AccountingDate,
    pub amount: Decimal,
}

/// The covering fiscal period of `book_id` containing `date` — resolved
/// from the book's own calendar (the same `FOR SHARE` shape the posting
/// contract takes).
async fn covering_period(
    tx: &DatabaseTransaction,
    book_id: Uuid,
    date: &AccountingDate,
) -> Result<context::FiscalPeriod, AssetsError> {
    let periods = context::period_guard_for(tx, &[book_id], date).await?;
    book_store::evaluate_covering(&periods, book_id, date).map_err(AssetsError::from)
}

/// Materialize the live occurrence grid for a schedule version: each
/// charge line lands in the fiscal period covering its month-end on every
/// mapped book; lines sharing a period aggregate into one occurrence.
///
/// `books` are the required books (from the active treatment map's rules
/// at materialization time). A book with no covering period for a charge
/// line fails loudly — a silent gap in the grid would let a period post
/// missing books.
///
/// Cells whose (book, fiscal period) already carry a POSTED charge are
/// never re-materialized — posted history is immutable across revisions
/// (a book that already posted p1 keeps its v1 journal; books that had
/// not posted p1 get p1 under the new version).
#[allow(clippy::too_many_arguments)]
pub async fn materialize_grid(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    schedule_id: Uuid,
    schedule_version_id: Uuid,
    subject_id: Uuid,
    books: &[Uuid],
    spec: &serde_json::Value,
    first_seq: i64,
    command_id: Uuid,
) -> Result<Vec<GridCell>, AssetsError> {
    let resolved = decode_spec(spec)?;
    // Periods already locked by posted history — skipped outright.
    let posted_rows = tx
        .query_all(Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT book_id::text AS b, fiscal_period_id::text AS p \
             FROM fa_schedule_occurrences \
             WHERE schedule_id = $1::uuid AND status = 'POSTED' AND kind = 'CHARGE'",
            [schedule_id.to_string().into()],
        ))
        .await
        .map_err(AssetsError::storage)?;
    let mut posted_cells: std::collections::HashSet<(Uuid, Uuid)> =
        std::collections::HashSet::new();
    for r in &posted_rows {
        let b: String = r.try_get("", "b").map_err(AssetsError::storage)?;
        let p: String = r.try_get("", "p").map_err(AssetsError::storage)?;
        if let (Ok(b), Ok(p)) = (Uuid::parse_str(&b), Uuid::parse_str(&p)) {
            posted_cells.insert((b, p));
        }
    }
    let mut cells: BTreeMap<(Uuid, Uuid), GridCell> = BTreeMap::new();

    for (idx, line) in resolved.charge_lines.iter().enumerate() {
        // The posting date is the month's last day — inside the covering
        // fiscal period by construction.
        let posting_date = last_of_month(&line.period_start);
        for book_id in books {
            let period = covering_period(tx, *book_id, &posting_date).await?;
            let cell_key = (*book_id, period.id);
            if posted_cells.contains(&cell_key) {
                continue;
            }
            let seq = first_seq + idx as i64;
            let cell = cells.entry(cell_key).or_insert_with(|| GridCell {
                occurrence_id: occurrence_identity(
                    &schedule_id,
                    book_id,
                    &period.id,
                    OccurrenceKind::Charge,
                    &schedule_version_id,
                ),
                occurrence_key: occurrence_key(
                    &subject_id,
                    book_id,
                    &period.id,
                    OccurrenceKind::Charge,
                    &schedule_version_id,
                ),
                book_id: *book_id,
                fiscal_period_id: period.id,
                seq,
                accounting_date: posting_date,
                amount: Decimal::ZERO,
            });
            cell.amount += line.amount;
        }
    }

    let mut out: Vec<GridCell> = cells.into_values().collect();
    out.sort_by(|a, b| {
        a.accounting_date
            .naive()
            .cmp(&b.accounting_date.naive())
            .then(a.book_id.cmp(&b.book_id))
    });
    // Renumber seq so cells stay schedule-relative and dense — the same
    // period groups share the first line's ordinal.
    let mut last_seq = first_seq - 1;
    let mut last_date: Option<NaiveDate> = None;
    for cell in out.iter_mut() {
        let d = cell.accounting_date.naive();
        if last_date != Some(d) {
            last_seq += 1;
            last_date = Some(d);
        }
        cell.seq = last_seq;
    }
    for cell in &out {
        tx.execute(Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "INSERT INTO fa_schedule_occurrences \
             (occurrence_id, occurrence_key, schedule_id, schedule_version_id, entity_id, \
              book_id, fiscal_period_id, seq, kind, accounting_date, amount, status, \
              created_command_id) \
             VALUES ($1::uuid, $2, $3::uuid, $4::uuid, $5::uuid, $6::uuid, $7::uuid, \
             $8::bigint, 'CHARGE', $9::date, $10::numeric, 'PENDING', $11::uuid)",
            vec![
                cell.occurrence_id.to_string().into(),
                cell.occurrence_key.clone().into(),
                schedule_id.to_string().into(),
                schedule_version_id.to_string().into(),
                entity_id.to_string().into(),
                cell.book_id.to_string().into(),
                cell.fiscal_period_id.to_string().into(),
                cell.seq.into(),
                cell.accounting_date.to_db_string().into(),
                cell.amount.into(),
                command_id.to_string().into(),
            ],
        ))
        .await
        .map_err(AssetsError::storage)?;
    }
    Ok(out)
}

/// The required books a schedule projects into — the rules of the ACTIVE
/// treatment map for the schedule's `source_kind`.
pub async fn required_books(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    source_kind: &str,
) -> Result<Vec<Uuid>, AssetsError> {
    let map = book_store::active_map_for(tx, entity_id, source_kind)
        .await
        .map_err(AssetsError::from)?
        .ok_or_else(|| AssetsError::forbidden(format!("no_active_treatment_map:{source_kind}")))?;
    let rules = book_store::rules_for(tx, map.treatment_map_id)
        .await
        .map_err(AssetsError::from)?;
    if rules.is_empty() {
        return Err(AssetsError::forbidden("treatment_map_empty"));
    }
    Ok(rules.iter().map(|r| r.book_id).collect())
}

/// Supersede every PENDING occurrence of a schedule at-or-after the cutover
/// boundary — the unposted tail the new version replaces. Returns the
/// superseded count. POSTED rows are untouched (posted history is
/// immutable — §14.3's "changes produce a NEW schedule version").
pub async fn supersede_unposted(
    tx: &DatabaseTransaction,
    schedule_id: Uuid,
) -> Result<i64, AssetsError> {
    let res = tx
        .execute(Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "UPDATE fa_schedule_occurrences SET status = 'SUPERSEDED', \
             updated_at = NOW() \
             WHERE schedule_id = $1::uuid AND status = 'PENDING' AND kind = 'CHARGE'",
            [schedule_id.to_string().into()],
        ))
        .await
        .map_err(AssetsError::storage)?;
    Ok(res.rows_affected() as i64)
}

/// The posted total — Σ POSTED CHARGE amounts in the spec's currency,
/// deduped per fiscal period (each book carries its own occurrence row at
/// the same source amount; summing rows would multiply by the book count).
pub async fn posted_total(
    tx: &DatabaseTransaction,
    schedule_id: Uuid,
) -> Result<Decimal, AssetsError> {
    let row = tx
        .query_one(Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT COALESCE(SUM(amount),0)::text AS t FROM \
             (SELECT DISTINCT ON (fiscal_period_id) amount FROM fa_schedule_occurrences \
              WHERE schedule_id = $1::uuid AND status = 'POSTED' AND kind = 'CHARGE') per_period",
            [schedule_id.to_string().into()],
        ))
        .await
        .map_err(AssetsError::storage)?
        .ok_or_else(|| AssetsError::dependency("posted_total_missing"))?;
    let t: String = row.try_get("", "t").map_err(AssetsError::storage)?;
    t.parse::<Decimal>()
        .map_err(|_| AssetsError::retryable("posted_total_decode"))
}

/// The first unposted period boundary — the date a revision becomes
/// effective from (the first schedule month with no POSTED charge on any
/// book). `None` when every period is posted.
pub async fn first_unposted_start(
    tx: &DatabaseTransaction,
    schedule_id: Uuid,
    start: &AccountingDate,
) -> Result<Option<AccountingDate>, AssetsError> {
    let row = tx
        .query_one(Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT min(accounting_date)::text AS d FROM fa_schedule_occurrences \
             WHERE schedule_id = $1::uuid AND status IN ('PENDING') AND kind = 'CHARGE'",
            [schedule_id.to_string().into()],
        ))
        .await
        .map_err(AssetsError::storage)?;
    let d: Option<String> = row.and_then(|r| r.try_get::<Option<String>>("", "d").ok().flatten());
    match d {
        Some(s) => {
            let date = AccountingDate::parse(&s[..10])
                .map_err(|_| AssetsError::retryable("unposted_date_decode"))?;
            Ok(Some(first_of_month(&date)))
        }
        None => {
            let _ = start;
            Ok(None)
        }
    }
}

/// Whether any charge occurrences remain postable (PENDING).
pub async fn pending_charge_count(
    tx: &DatabaseTransaction,
    schedule_id: Uuid,
) -> Result<i64, AssetsError> {
    let row = tx
        .query_one(Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT count(*)::text AS n FROM fa_schedule_occurrences \
             WHERE schedule_id = $1::uuid AND status = 'PENDING' AND kind = 'CHARGE'",
            [schedule_id.to_string().into()],
        ))
        .await
        .map_err(AssetsError::storage)?
        .ok_or_else(|| AssetsError::dependency("pending_count_missing"))?;
    let n: String = row.try_get("", "n").map_err(AssetsError::storage)?;
    n.parse::<i64>()
        .map_err(|_| AssetsError::retryable("pending_count_decode"))
}

/// `method` gate — only STRAIGHT_LINE is implemented; everything else
/// reports unavailable (never silently approximated).
pub fn require_method(m: &str) -> Result<(), AssetsError> {
    if m != method::STRAIGHT_LINE {
        return Err(AssetsError::feature_unavailable(format!(
            "method_not_implemented:{m}"
        )));
    }
    Ok(())
}

/// Parse a Monetary_String amount — at most the contract scale (4dp),
/// non-negative. Currency does not matter to the parse itself (all money
/// columns share NUMERIC(28,4)); callers validate the currency separately.
pub fn parse_amount(raw: &str, tag: &str) -> Result<Decimal, AssetsError> {
    let v = raw
        .trim()
        .parse::<Decimal>()
        .map_err(|_| AssetsError::unbalanced(format!("{tag}:amount_invalid")))?;
    if v.scale() > 4 {
        return Err(AssetsError::unbalanced(format!("{tag}:scale_bound")));
    }
    if v.is_sign_negative() {
        return Err(AssetsError::unbalanced(format!("{tag}:negative")));
    }
    let mut v = v;
    v.rescale(4);
    Ok(v)
}
