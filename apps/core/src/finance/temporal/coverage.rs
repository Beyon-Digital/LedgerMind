//! The retained-history boundary (§15.2 honest-legacy rule): for every
//! book in scope, report the posting range the tenant actually retains
//! plus the migration lane's unresolved-source counts. A range that
//! predates the retained horizon, or a book with `NEEDS_REVIEW` /
//! `UNSUPPORTED` source events, is `PARTIAL_HISTORY` — surfaced, never
//! papered over by reconstruction.

use chrono::NaiveDate;
use sea_orm::{ConnectionTrait, DatabaseTransaction};
use serde_json::{json, Value};
use uuid::Uuid;

use super::error::TemporalError;
use super::rowutil::{opt_str, req_str, stmt};

/// One book's coverage block inside a manifest / coverage report.
#[derive(Debug, Clone, PartialEq)]
pub struct BookCoverage {
    pub book_id: Uuid,
    /// Earliest committed `accounting_date` — the retained-history
    /// horizon. `None` when the book has no postings at all.
    pub earliest_posted_date: Option<NaiveDate>,
    pub latest_posted_date: Option<NaiveDate>,
    pub journal_count: i64,
    /// Migration classification counts over the entity's operations —
    /// `MAPPED`/`ACCOUNTED` sources are replayed onto books;
    /// `UNSUPPORTED`/`NEEDS_REVIEW` ones are retained-but-unprojected
    /// gaps (§18).
    pub mapped_events: i64,
    pub accounted_events: i64,
    pub unsupported_events: i64,
    pub needs_review_events: i64,
}

impl BookCoverage {
    /// `PARTIAL_HISTORY` whenever sources were retained but not
    /// projected — anything folded from this book may silently omit
    /// them, so the manifest must say so.
    pub fn unresolved_sources(&self) -> i64 {
        self.unsupported_events + self.needs_review_events
    }

    #[allow(dead_code)]
    pub fn status(&self) -> &'static str {
        if self.unresolved_sources() > 0 {
            "PARTIAL_HISTORY"
        } else {
            "COMPLETE"
        }
    }

    /// Whether an accounting window `[from, to]` reaches below the
    /// retained horizon (there may be unrecorded history underneath).
    /// An empty book has no horizon — the window is a gap by definition.
    pub fn window_precedes_history(&self, from: Option<NaiveDate>) -> bool {
        match (from, self.earliest_posted_date) {
            (Some(f), Some(earliest)) => f < earliest,
            (Some(_), None) => true,
            (None, _) => true,
        }
    }
}

/// Per-book coverage for the entity's migration operations.
pub async fn for_books(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    book_ids: &[Uuid],
) -> Result<Vec<BookCoverage>, TemporalError> {
    let mut out = Vec::with_capacity(book_ids.len());
    for book_id in book_ids {
        let row = tx
            .query_one(stmt(
                "SELECT MIN(accounting_date)::text AS lo, \
                        MAX(accounting_date)::text AS hi, \
                        COUNT(DISTINCT journal_id)::text AS n \
                 FROM book_journal_lines WHERE book_id = $1::uuid",
                vec![book_id.to_string().into()],
            ))
            .await?
            .ok_or_else(|| TemporalError::dependency("coverage_read"))?;
        let parse_date = |v: Option<String>| {
            v.map(|s| {
                NaiveDate::parse_from_str(&s, "%Y-%m-%d")
                    .map_err(|_| TemporalError::dependency("coverage_date_decode"))
            })
            .transpose()
        };
        let earliest = parse_date(opt_str(&row, "lo")?)?;
        let latest = parse_date(opt_str(&row, "hi")?)?;
        let journal_count: i64 = req_str(&row, "n")?
            .parse()
            .map_err(|_| TemporalError::dependency("coverage_count_decode"))?;

        // Unresolved retained sources: the migration map is per
        // operation, operations are entity-scoped — count dispositions
        // for operations of this entity (the map's journal_id carries the
        // book reference only for MAPPED rows, so the entity-level
        // aggregate is the honest boundary).
        let map_rows = tx
            .query_all(stmt(
                "SELECT disposition, COUNT(*)::text AS n \
                 FROM migration_event_map m \
                 JOIN migration_operations o ON o.operation_id = m.operation_id \
                 WHERE o.entity_id = $1::uuid \
                 GROUP BY disposition",
                vec![entity_id.to_string().into()],
            ))
            .await?;
        let mut mapped = 0i64;
        let mut accounted = 0i64;
        let mut unsupported = 0i64;
        let mut needs_review = 0i64;
        for r in &map_rows {
            let n: i64 = req_str(r, "n")?
                .parse()
                .map_err(|_| TemporalError::dependency("coverage_count_decode"))?;
            match req_str(r, "disposition")?.as_str() {
                "MAPPED" => mapped = n,
                "ACCOUNTED" => accounted = n,
                "UNSUPPORTED" => unsupported = n,
                "NEEDS_REVIEW" => needs_review = n,
                _ => {}
            }
        }
        out.push(BookCoverage {
            book_id: *book_id,
            earliest_posted_date: earliest,
            latest_posted_date: latest,
            journal_count,
            mapped_events: mapped,
            accounted_events: accounted,
            unsupported_events: unsupported,
            needs_review_events: needs_review,
        });
    }
    Ok(out)
}

/// Render coverage blocks as the manifest/report JSON shape.
pub fn coverage_json(blocks: &[BookCoverage], window_from: Option<NaiveDate>) -> Value {
    let mut any_partial = false;
    let books: Vec<Value> = blocks
        .iter()
        .map(|b| {
            let precedes = b.window_precedes_history(window_from);
            let partial = b.unresolved_sources() > 0 || precedes;
            any_partial |= partial;
            json!({
                "book_id": b.book_id.to_string(),
                "earliest_posted_date": b.earliest_posted_date
                    .map(|d| d.format("%Y-%m-%d").to_string()),
                "latest_posted_date": b.latest_posted_date
                    .map(|d| d.format("%Y-%m-%d").to_string()),
                "journal_count": b.journal_count,
                "migration": {
                    "mapped": b.mapped_events,
                    "accounted": b.accounted_events,
                    "unsupported": b.unsupported_events,
                    "needs_review": b.needs_review_events,
                    "unresolved": b.unresolved_sources(),
                },
                // The honest boundary markers — a report overlapping
                // either condition cannot claim a complete picture.
                "window_precedes_retained_history": precedes,
                "status": if partial { "PARTIAL_HISTORY" } else { "COMPLETE" },
            })
        })
        .collect();
    json!({
        "books": books,
        "status": if any_partial { "PARTIAL_HISTORY" } else { "COMPLETE" },
    })
}
