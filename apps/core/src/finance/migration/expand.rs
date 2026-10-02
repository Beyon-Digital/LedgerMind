//! Expand phase — additive schema readiness (§18.1.1–§18.1.3).
//!
//! For P11 the additive DDL lands via the tenant migration registry
//! (controller-owned); the expand COMMAND performs the data-plane half:
//! provision the primary book when absent, gap-fill fiscal-period
//! coverage so every retained journal can resolve a covering period,
//! record the replay principal identity, and flip
//! `legal_entity_profile.migration_state` MAPPED → EXPANDED.
//!
//! All work is checkpointed through `completed_steps` — a re-run after a
//! crash skips proven steps instead of re-executing them.

use chrono::{Duration, NaiveDate};
use sea_orm::ConnectionTrait;
use sea_orm::DatabaseTransaction;
use uuid::Uuid;

use super::digest;
use super::error::MigrationError;
use super::operation;
use super::rowutil::{self, opt_str, req_uuid};
use super::types::MigrationOperation;
use crate::finance::context::{books, calendar, entity, values::AccountingDate};

/// Step keys recorded on `completed_steps`.
pub const STEP_BOOK: &str = "book";
pub const STEP_CALENDAR: &str = "calendar";
pub const STEP_PROFILE: &str = "profile";

/// What the expand phase produced.
pub struct ExpandOutcome {
    pub book_id: Uuid,
    /// Period rows the calendar gap-fill inserted (0 on re-run).
    pub periods_created: i64,
    /// Deterministic replay principal identity recorded on the op.
    pub replay_principal_id: Uuid,
    /// True when the operation was already expanded (idempotent re-run).
    pub already_expanded: bool,
}

/// `events.data->>'value_date'` only counts when it is a plain ISO date —
/// everything else classifies `needs_review` at map time anyway.
const EVENT_DATE_RANGE_SQL: &str = "SELECT MIN(vd)::text AS min_d, MAX(vd)::text AS max_d FROM (\
       SELECT (data->>'value_date')::date AS vd FROM events \
       WHERE jsonb_typeof(data->'value_date') = 'string' \
         AND data->>'value_date' ~ '^[0-9]{4}-[0-9]{2}-[0-9]{2}$') s";

/// Run the expand phase inside the command's tenant transaction.
/// `op` must already be row-locked by the caller.
pub async fn expand(
    tx: &DatabaseTransaction,
    op: &MigrationOperation,
) -> Result<ExpandOutcome, MigrationError> {
    let profile = entity::get_entity_profile(tx, op.entity_id)
        .await
        .map_err(MigrationError::from)?
        .ok_or_else(|| MigrationError::not_found("legal_entity_profile", op.entity_id))?;
    if profile.migration_state != "MAPPED" && profile.migration_state != "EXPANDED" {
        return Err(MigrationError::forbidden(format!(
            "profile_state:{}",
            profile.migration_state
        )));
    }

    // Step 1 — primary book (idempotent inside provision_primary_book).
    let book_id = if let Some(book_id) = op.book_id {
        book_id
    } else {
        let book = books::provision_primary_book(tx, op.entity_id, "GL", "General Ledger")
            .await
            .map_err(MigrationError::from)?;
        book.id
    };

    // Step 2 — calendar gap-fill: every retained event's value_date must
    // find a covering fiscal period or map to needs_review. Gaps get a
    // MIGRATION fiscal year + one OPEN period per maximal uncovered
    // interval — additive only; existing coverage is never touched.
    let mut periods_created: i64 = 0;
    if !operation::completed(op, STEP_CALENDAR) {
        periods_created = fill_calendar_gaps(tx, book_id).await?;
        operation::record_step(tx, op.operation_id, STEP_CALENDAR).await?;
    }
    if !operation::completed(op, STEP_BOOK) {
        operation::record_step(tx, op.operation_id, STEP_BOOK).await?;
    }
    if !operation::completed(op, STEP_PROFILE) {
        tx.execute(rowutil::stmt(
            "UPDATE legal_entity_profile SET migration_state = 'EXPANDED', \
               version = version + 1 \
             WHERE entity_id = $1::uuid AND migration_state IN ('MAPPED', 'EXPANDED')",
            vec![op.entity_id.to_string().into()],
        ))
        .await
        .map_err(MigrationError::storage)?;
        operation::record_step(tx, op.operation_id, STEP_PROFILE).await?;
    }

    let replay_principal_id = digest::replay_principal_identity(&op.entity_id);
    let already_expanded = op.state == super::types::OperationState::Expanded;
    Ok(ExpandOutcome {
        book_id,
        periods_created,
        replay_principal_id,
        already_expanded,
    })
}

/// Resolve the covering fiscal period for an accounting date —
/// projection rebuilds deliberately do NOT check period state (§18.2):
/// the journal was committed in history; the rebuild reproduces it.
pub async fn covering_period(
    tx: &DatabaseTransaction,
    book_id: Uuid,
    date: &AccountingDate,
) -> Result<Option<Uuid>, MigrationError> {
    let row = tx
        .query_one(rowutil::stmt(
            "SELECT id::text AS id FROM fiscal_periods \
             WHERE book_id = $1::uuid AND start_date <= $2::date AND end_date > $2::date \
             ORDER BY start_date DESC LIMIT 1",
            vec![book_id.to_string().into(), date.to_db_string().into()],
        ))
        .await
        .map_err(MigrationError::storage)?;
    match row {
        Some(r) => Ok(Some(req_uuid(opt_str(&r, "id")?, "period_id")?)),
        None => Ok(None),
    }
}

/// Insert OPEN fiscal periods covering every value_date range not already
/// covered by the book's calendar. Returns periods created.
async fn fill_calendar_gaps(
    tx: &DatabaseTransaction,
    book_id: Uuid,
) -> Result<i64, MigrationError> {
    let range = tx
        .query_one(rowutil::stmt(EVENT_DATE_RANGE_SQL, vec![]))
        .await
        .map_err(MigrationError::storage)?;
    let (Some(min_d), Some(max_d)) = (
        match &range {
            Some(r) => opt_str(r, "min_d").ok().flatten(),
            None => None,
        },
        match &range {
            Some(r) => opt_str(r, "max_d").ok().flatten(),
            None => None,
        },
    ) else {
        // No valid value_dates at all — nothing to cover.
        return Ok(0);
    };
    let min_date = parse_date(&min_d)?;
    let max_date_excl = parse_date(&max_d)? + Duration::days(1);

    let covered = covered_ranges(tx, book_id).await?;
    let gaps = uncovered_intervals(min_date, max_date_excl, &covered);
    if gaps.is_empty() {
        return Ok(0);
    }

    // One MIGRATION fiscal year spanning the union of gaps (years carry
    // identity only — no overlap constraint), one OPEN period per gap.
    let year_start = gaps[0].0;
    let year_end = gaps[gaps.len() - 1].1;
    let year_id = ensure_migration_year(tx, book_id, year_start, year_end).await?;
    let mut seq = next_period_seq(tx, book_id).await?;
    let mut created = 0i64;
    for (start, end) in gaps {
        let period = calendar::create_fiscal_period(
            tx,
            &calendar::NewFiscalPeriod {
                fiscal_year_id: year_id,
                book_id,
                seq,
                name: format!("MIGRATION {start}..{end}"),
                start_date: AccountingDate::parse(&start.to_string())
                    .map_err(|_| MigrationError::dependency("gap_start_decode"))?,
                end_date: AccountingDate::parse(&end.to_string())
                    .map_err(|_| MigrationError::dependency("gap_end_decode"))?,
            },
        )
        .await
        .map_err(MigrationError::from)?;
        let _ = period;
        seq += 1;
        created += 1;
    }
    Ok(created)
}

/// Existing covered `[start,end)` ranges for the book, sorted.
async fn covered_ranges(
    tx: &DatabaseTransaction,
    book_id: Uuid,
) -> Result<Vec<(NaiveDate, NaiveDate)>, MigrationError> {
    let rows = tx
        .query_all(rowutil::stmt(
            "SELECT start_date::text AS s, end_date::text AS e FROM fiscal_periods \
             WHERE book_id = $1::uuid ORDER BY start_date",
            vec![book_id.to_string().into()],
        ))
        .await
        .map_err(MigrationError::storage)?;
    let mut out = Vec::with_capacity(rows.len());
    for row in &rows {
        let s = opt_str(row, "s")?.ok_or_else(|| MigrationError::dependency("period_s_missing"))?;
        let e = opt_str(row, "e")?.ok_or_else(|| MigrationError::dependency("period_e_missing"))?;
        out.push((parse_date(&s)?, parse_date(&e)?));
    }
    Ok(out)
}

/// Set-difference of `[min,max)` against sorted covered ranges —
/// returns the maximal uncovered intervals.
fn uncovered_intervals(
    min: NaiveDate,
    max: NaiveDate,
    covered: &[(NaiveDate, NaiveDate)],
) -> Vec<(NaiveDate, NaiveDate)> {
    let mut gaps = Vec::new();
    let mut cursor = min;
    for (s, e) in covered {
        if *e <= cursor || *s >= max {
            continue;
        }
        if *s > cursor {
            gaps.push((cursor, std::cmp::min(*s, max)));
        }
        cursor = cursor.max(*e);
        if cursor >= max {
            break;
        }
    }
    if cursor < max {
        gaps.push((cursor, max));
    }
    gaps
}

/// Find or create the `MIGRATION` fiscal year for the book — the lookup
/// makes the step idempotent even across a partial commit loss.
async fn ensure_migration_year(
    tx: &DatabaseTransaction,
    book_id: Uuid,
    start: NaiveDate,
    end: NaiveDate,
) -> Result<Uuid, MigrationError> {
    let existing = tx
        .query_one(rowutil::stmt(
            "SELECT id::text AS id FROM fiscal_years WHERE book_id = $1::uuid AND code = 'MIGRATION'",
            vec![book_id.to_string().into()],
        ))
        .await
        .map_err(MigrationError::storage)?;
    if let Some(row) = existing {
        let id =
            opt_str(&row, "id")?.ok_or_else(|| MigrationError::dependency("year_id_missing"))?;
        return Uuid::parse_str(&id).map_err(|_| MigrationError::dependency("year_id_decode"));
    }
    // Widen to cover the union when a MIGRATION year already exists with
    // a narrower span is unnecessary — its periods are independent rows.
    let year = calendar::create_fiscal_year(
        tx,
        &calendar::NewFiscalYear {
            book_id,
            code: "MIGRATION".to_string(),
            start_date: AccountingDate::parse(&start.to_string())
                .map_err(|_| MigrationError::dependency("year_start_decode"))?,
            end_date: AccountingDate::parse(&end.to_string())
                .map_err(|_| MigrationError::dependency("year_end_decode"))?,
        },
    )
    .await
    .map_err(MigrationError::from)?;
    Ok(year.id)
}

/// Next free `seq` for fiscal_periods on this book (`UNIQUE(book_id,seq)`).
async fn next_period_seq(tx: &DatabaseTransaction, book_id: Uuid) -> Result<i32, MigrationError> {
    let row = tx
        .query_one(rowutil::stmt(
            "SELECT COALESCE(MAX(seq), 0)::text AS n FROM fiscal_periods WHERE book_id = $1::uuid",
            vec![book_id.to_string().into()],
        ))
        .await
        .map_err(MigrationError::storage)?
        .ok_or_else(|| MigrationError::dependency("seq_read"))?;
    let n: i64 = opt_str(&row, "n")?
        .ok_or_else(|| MigrationError::dependency("seq_missing"))?
        .parse()
        .map_err(|_| MigrationError::dependency("seq_decode"))?;
    i32::try_from(n + 1).map_err(|_| MigrationError::dependency("seq_overflow"))
}

fn parse_date(s: &str) -> Result<NaiveDate, MigrationError> {
    NaiveDate::parse_from_str(s, "%Y-%m-%d")
        .map_err(|_| MigrationError::dependency(format!("date_decode:{s}")))
}
