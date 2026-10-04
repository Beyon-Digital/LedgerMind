//! Baseline materialization — copy the pinned snapshot's committed
//! journal facts into `simulation_baseline_lines` (§15.4: "reads a
//! pinned authorized snapshot into a separate simulation
//! namespace/store — never live tables").
//!
//! The pin is the X03 manifest's two clocks: per-book commit watermark
//! (`head_seq <= head`, the same `book_heads`-derived bound X03 reports
//! honor) and the accounting window (`window_from < accounting_date <=
//! accounting_cutoff`). Rows land in the simulation namespace and the
//! fold NEVER re-selects `book_journal_lines` afterward — a posting
//! committed after the pin cannot leak into the scenario picture.

use sea_orm::{ConnectionTrait, DatabaseTransaction};
use uuid::Uuid;

use crate::finance::temporal::types::SnapshotManifest;

use super::digest;
use super::error::SimulationError;
use super::rows::{self, BaselineInsert};
use super::rowutil::{req_i64, stmt};
use super::types::SimulationLimits;

/// A pinned fact read out of `book_journal_lines` under the manifest.
struct PinnedLine {
    source_journal_id: Uuid,
    source_head_seq: i64,
    source_line_id: Uuid,
    ordinal: i32,
    account_id: Uuid,
    account_number: String,
    accounting_date: String,
    debit_amount: String,
    credit_amount: String,
    currency: String,
    functional_debit: String,
    functional_credit: String,
    functional_currency: String,
}

/// What a cap breach reports — the run parks with this reason recorded.
#[derive(Debug)]
pub enum Materialize {
    /// Baseline materialized: number of lines copied.
    Done(i64),
    /// The pinned picture exceeds `max_baseline_lines` — caller parks.
    Exceeds { counted: i64, cap: i64 },
}

/// Count the pinned candidate lines for a scenario book — `head_seq <=
/// head` plus the manifest's accounting window, the same committed
/// prefix X03 reports fold.
async fn count_pinned(
    tx: &DatabaseTransaction,
    manifest: &SnapshotManifest,
    book_id: Uuid,
) -> Result<i64, SimulationError> {
    let head = *manifest
        .heads
        .get(&book_id)
        .ok_or_else(|| SimulationError::forbidden("book_not_in_manifest"))?;
    let row = tx
        .query_one(stmt(
            "SELECT COUNT(*)::bigint AS n FROM book_journal_lines l \
             JOIN book_journals j ON j.id = l.journal_id \
             WHERE j.book_id = $1::uuid AND j.head_seq <= $2 \
               AND j.accounting_date <= $3::date \
               AND ($4::date IS NULL OR j.accounting_date > $4::date)",
            vec![
                book_id.to_string().into(),
                head.into(),
                manifest
                    .accounting_cutoff
                    .format("%Y-%m-%d")
                    .to_string()
                    .into(),
                manifest
                    .window_from
                    .map(|d| d.format("%Y-%m-%d").to_string())
                    .into(),
            ],
        ))
        .await?
        .ok_or_else(|| SimulationError::dependency("baseline_count"))?;
    req_i64(&row, "n")
}

/// Fetch up to `cap` pinned lines in commit order — the caller checked
/// the count first, so the fetch itself is bounded.
async fn fetch_pinned(
    tx: &DatabaseTransaction,
    manifest: &SnapshotManifest,
    book_id: Uuid,
    cap: i64,
) -> Result<Vec<PinnedLine>, SimulationError> {
    let head = *manifest
        .heads
        .get(&book_id)
        .ok_or_else(|| SimulationError::forbidden("book_not_in_manifest"))?;
    let rows = tx
        .query_all(stmt(
            "SELECT j.id::text AS journal_id, j.head_seq, \
             l.id::text AS line_id, l.ordinal, l.account_id::text AS account_id, \
             l.account_number, j.accounting_date::text AS accounting_date, \
             l.debit_amount::text AS debit_amount, \
             l.credit_amount::text AS credit_amount, l.currency, \
             l.functional_debit::text AS functional_debit, \
             l.functional_credit::text AS functional_credit, \
             l.functional_currency \
             FROM book_journal_lines l \
             JOIN book_journals j ON j.id = l.journal_id \
             WHERE j.book_id = $1::uuid AND j.head_seq <= $2 \
               AND j.accounting_date <= $3::date \
               AND ($4::date IS NULL OR j.accounting_date > $4::date) \
             ORDER BY j.head_seq, l.ordinal LIMIT $5",
            vec![
                book_id.to_string().into(),
                head.into(),
                manifest
                    .accounting_cutoff
                    .format("%Y-%m-%d")
                    .to_string()
                    .into(),
                manifest
                    .window_from
                    .map(|d| d.format("%Y-%m-%d").to_string())
                    .into(),
                cap.into(),
            ],
        ))
        .await?;
    rows.iter()
        .map(|r| -> Result<PinnedLine, SimulationError> {
            use super::rowutil::{req_str, req_uuid};
            Ok(PinnedLine {
                source_journal_id: req_uuid(r, "journal_id")?,
                source_head_seq: req_i64(r, "head_seq")?,
                source_line_id: req_uuid(r, "line_id")?,
                ordinal: r
                    .try_get::<i32>("", "ordinal")
                    .map_err(|e| SimulationError::retryable(format!("decode:{e}")))?,
                account_id: req_uuid(r, "account_id")?,
                account_number: req_str(r, "account_number")?,
                accounting_date: req_str(r, "accounting_date")?,
                debit_amount: req_str(r, "debit_amount")?,
                credit_amount: req_str(r, "credit_amount")?,
                currency: req_str(r, "currency")?,
                functional_debit: req_str(r, "functional_debit")?,
                functional_credit: req_str(r, "functional_credit")?,
                functional_currency: req_str(r, "functional_currency")?,
            })
        })
        .collect()
}

/// Materialize the pinned picture into the scenario namespace.
///
/// Bounded by `limits.max_baseline_lines`: the count is checked BEFORE
/// the copy so an over-cap pin parks the run instead of streaming an
/// unbounded set. Re-materialization dedupes on
/// `(scenario_id, source_line_id)`.
pub async fn materialize(
    tx: &DatabaseTransaction,
    scenario_id: Uuid,
    book_id: Uuid,
    manifest: &SnapshotManifest,
    limits: &SimulationLimits,
) -> Result<Materialize, SimulationError> {
    let counted = count_pinned(tx, manifest, book_id).await?;
    if counted > limits.max_baseline_lines {
        return Ok(Materialize::Exceeds {
            counted,
            cap: limits.max_baseline_lines,
        });
    }
    let pinned = fetch_pinned(tx, manifest, book_id, limits.max_baseline_lines).await?;
    let mut inserted: i64 = 0;
    for p in &pinned {
        rows::insert_baseline_line(
            tx,
            &BaselineInsert {
                baseline_line_id: digest::baseline_line_identity(&scenario_id, &p.source_line_id),
                scenario_id,
                book_id,
                source_journal_id: p.source_journal_id,
                source_head_seq: p.source_head_seq,
                source_line_id: p.source_line_id,
                ordinal: p.ordinal,
                account_id: p.account_id,
                account_number: p.account_number.clone(),
                accounting_date: p.accounting_date.clone(),
                debit_amount: p.debit_amount.clone(),
                credit_amount: p.credit_amount.clone(),
                currency: p.currency.clone(),
                functional_debit: p.functional_debit.clone(),
                functional_credit: p.functional_credit.clone(),
                functional_currency: p.functional_currency.clone(),
            },
        )
        .await?;
        inserted += 1;
    }
    Ok(Materialize::Done(inserted))
}
