//! `sme.aging` — AR/AP aging at an explicit `as_of` cutoff (§11.2,
//! §25/C08): residuals fold from append-only allocation events, never
//! from mutable `open_amount`; post-cutoff allocations can't change the
//! as-of picture. Paged by `(due_date, open_item_id)` keyset under a
//! snapshot-bound cursor; totals are one whole-filter grouped pass —
//! statement count stays constant w.r.t. page position (§20).

use std::collections::BTreeMap;

use rust_decimal::Decimal;
use sea_orm::DatabaseTransaction;
use serde_json::json;
use uuid::Uuid;

use super::error::SmeReportError;
use super::fold;
use super::rows;
use super::service;
use super::snapshot as snap;
use super::types::{
    cursor, AgingReport, AgingRow, AgingSpec, AgingTotals, CursorToken, ReportSide, SnapshotToken,
};

/// The report discriminator a cursor is pinned to.
fn report_name(side: ReportSide) -> &'static str {
    match side {
        ReportSide::Receivable => "sme.aging:AR",
        ReportSide::Payable => "sme.aging:AP",
    }
}

/// Run the aging report inside an already-pinned snapshot transaction.
pub async fn run(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    book_id: Option<Uuid>,
    side: ReportSide,
    spec: AgingSpec,
) -> Result<serde_json::Value, SmeReportError> {
    let as_of = spec.as_of.to_db_string();
    let bounds = spec.buckets();
    let labels = fold::bucket_labels(&bounds);
    let filter_fp = rows::fingerprint(&[
        &entity_id.to_string(),
        &book_id.map(|b| b.to_string()).unwrap_or_default(),
        &spec.party_id.map(|p| p.to_string()).unwrap_or_default(),
        spec.currency.as_deref().unwrap_or(""),
        &as_of,
        &bounds
            .iter()
            .map(|b| b.to_string())
            .collect::<Vec<_>>()
            .join(","),
        side.as_str(),
    ]);

    // Cursor or fresh capture — both produce the snapshot token the
    // reads bind.
    let (token, last_key, offset_hint, cutoff) = match spec.cursor.as_deref() {
        Some(raw) => {
            let tok = service::use_cursor(raw, report_name(side), &filter_fp)?;
            (
                tok.snapshot.clone(),
                Some(tok.last_key.clone()),
                tok.offset_hint,
                snap::cutoff_for_token(&tok.snapshot, &as_of),
            )
        }
        None => {
            let c = service::fresh_cutoff(tx, &as_of).await?;
            let token = SnapshotToken::parse(&c.snapshot)
                .ok_or_else(|| SmeReportError::dependency("snapshot_cutoff_decode"))?;
            (token, None, 0, c)
        }
    };

    // Page + totals — two statements (rows bounded by `limit`, totals by
    // one grouped whole-filter pass).
    let lim = spec.limit.clamp(1, 200);
    let page = rows::items_page(
        tx,
        side,
        &entity_id,
        &token,
        book_id,
        spec.party_id,
        spec.currency.as_deref(),
        &as_of,
        last_key.as_deref(),
        Some(lim + 1),
    )
    .await?;
    let all = rows::items_fold_all(
        tx,
        side,
        &entity_id,
        &token,
        book_id,
        spec.party_id,
        spec.currency.as_deref(),
        &as_of,
    )
    .await?;

    let has_more = page.len() as i64 > lim;
    let emit = if has_more {
        &page[..lim as usize]
    } else {
        &page[..]
    };

    let mut rows_out: Vec<AgingRow> = Vec::with_capacity(emit.len());
    let mut last: Option<String> = None;
    for (item, residual) in emit {
        let days = fold::days_overdue(&item.due_date, &as_of);
        let bucket = fold::bucket_index(days, &bounds);
        last = Some(format!("{}|{}", item.due_date, item.open_item_id));
        rows_out.push(AgingRow {
            open_item_id: item.open_item_id,
            party_id: item.party_id,
            document_number: item.document_number.clone(),
            book_id: item.book_id,
            currency: item.currency.clone(),
            original_amount: item.original_amount,
            allocated_as_of: item.original_amount - residual,
            residual_as_of: *residual,
            due_date: item.due_date.clone(),
            days_overdue: days,
            bucket,
            bucket_label: labels[bucket].clone(),
        });
    }

    // Per-currency bucket totals — never a cross-currency sum.
    let mut totals: BTreeMap<String, AgingTotals> = BTreeMap::new();
    for (item, residual) in &all {
        let days = fold::days_overdue(&item.due_date, &as_of);
        let bucket = fold::bucket_index(days, &bounds);
        let entry = totals
            .entry(item.currency.clone())
            .or_insert_with(|| AgingTotals {
                currency: item.currency.clone(),
                bucket_totals: vec![Decimal::ZERO; labels.len()],
                item_count: 0,
            });
        entry.bucket_totals[bucket] += residual;
        entry.item_count += 1;
    }

    let next_cursor = match (has_more, last) {
        (true, Some(k)) => Some(cursor::encode(&CursorToken {
            report: report_name(side).to_string(),
            filter_fp,
            snapshot: token.clone(),
            last_key: k,
            offset_hint: offset_hint + emit.len() as i64,
        })),
        _ => None,
    };

    let report = AgingReport {
        read_cutoff: cutoff,
        side,
        as_of,
        bucket_labels: labels,
        rows: rows_out,
        totals: totals.into_values().collect(),
        next_cursor,
        has_more,
    };
    Ok(render(&report))
}

fn render(r: &AgingReport) -> serde_json::Value {
    json!({
        "report": format!("sme.aging:{}", r.side.as_str()),
        "read_cutoff": snap::cutoff_json(&r.read_cutoff),
        "as_of": r.as_of,
        "bucket_labels": r.bucket_labels,
        "rows": r.rows.iter().map(|row| json!({
            "open_item_id": row.open_item_id.to_string(),
            "party_id": row.party_id.to_string(),
            "document_number": row.document_number,
            "book_id": row.book_id.to_string(),
            "currency": row.currency,
            "original_amount": crate::render::format_money(&row.original_amount),
            "allocated_as_of": crate::render::format_money(&row.allocated_as_of),
            "residual_as_of": crate::render::format_money(&row.residual_as_of),
            "due_date": row.due_date,
            "days_overdue": row.days_overdue,
            "bucket": row.bucket_label,
        })).collect::<Vec<_>>(),
        "totals": r.totals.iter().map(|t| json!({
            "currency": t.currency,
            "item_count": t.item_count,
            "bucket_totals": t.bucket_totals.iter().map(crate::render::format_money).collect::<Vec<_>>(),
            "total": crate::render::format_money(
                &t.bucket_totals.iter().fold(Decimal::ZERO, |a, b| a + b)),
        })).collect::<Vec<_>>(),
        "page": {
            "count": r.rows.len(),
            "has_more": r.has_more,
            "next_cursor": r.next_cursor,
        },
    })
}
