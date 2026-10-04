//! The recorded cutoff — the commit-aware watermark a snapshot pins.
//!
//! For every book in scope we read `book_heads.head`: the counter the
//! posting lane advances inside the journal's own transaction under a row
//! lock held through commit (§6.6). `head_seq <= H` on `book_journals`
//! therefore selects exactly the committed prefix at H — a rolled-back
//! or still-in-flight post can never enter the picture, and no
//! `MAX(sequence)` is ever consulted.
//!
//! The whole vector is read inside the caller's `REPEATABLE READ`
//! snapshot, so heads across books share one instant (a head read at any
//! later point would still be a valid committed watermark, but the
//! shared pin keeps the manifest internally coherent).

use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use sea_orm::{ConnectionTrait, DatabaseTransaction};
use uuid::Uuid;

use super::error::TemporalError;
use super::rowutil::{req_str, stmt};
use super::types::RecordedCutoff;

/// Capture the recorded cutoff over `book_ids`: per-book committed heads
/// + `clock_timestamp()` + `txid_current_snapshot()` under one snapshot.
pub async fn capture(
    tx: &DatabaseTransaction,
    book_ids: &[Uuid],
) -> Result<RecordedCutoff, TemporalError> {
    let mut heads = BTreeMap::new();
    for book_id in book_ids {
        let row = tx
            .query_one(stmt(
                "SELECT head::text AS h FROM book_heads WHERE book_id = $1::uuid",
                vec![book_id.to_string().into()],
            ))
            .await?;
        // A book with no postings has no head row yet — head 0.
        let head: i64 = match row {
            Some(r) => req_str(&r, "h")?
                .parse()
                .map_err(|_| TemporalError::dependency("head_decode"))?,
            None => 0,
        };
        heads.insert(*book_id, head);
    }
    let row = tx
        .query_one(stmt(
            "SELECT clock_timestamp() AS ts, txid_current_snapshot()::text AS snap",
            vec![],
        ))
        .await?
        .ok_or_else(|| TemporalError::dependency("clock_read"))?;
    let recorded_at: DateTime<Utc> = row.try_get("", "ts").map_err(TemporalError::storage)?;
    let pg_snapshot = req_str(&row, "snap")?;
    Ok(RecordedCutoff {
        heads,
        recorded_at,
        pg_snapshot,
    })
}
