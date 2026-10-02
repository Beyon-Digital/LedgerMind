//! Verify phase (§18.1.5) — the per-tenant parity report recorded as a
//! `migration_parity_reports` row AND a P09 evidence object with a
//! DERIVED_FROM link to this command's receipt.
//!
//! The report is a gate, not a log line: `migration.activate` refuses
//! unless the operation's latest report is PASS. Checks are exact — row
//! counts, per-account/currency totals as NUMERIC equality, source→
//! projection lineage, and the event-stream checksum vs the plan-time
//! fingerprint (FIN-016: retained bytes never move).

use sea_orm::DatabaseTransaction;
use sea_orm::ConnectionTrait;
use uuid::Uuid;

use super::digest;
use super::error::MigrationError;
use super::rowutil::{self, opt_json, opt_str, opt_uuid, req_i64, req_json, req_str, req_uuid, ts};
use super::types::{MigrationOperation, ParityReport, SourceEventRow};
use crate::finance::commands::uow::Invocation;
use crate::finance::evidence::links;
use crate::finance::evidence::objects;
use crate::finance::evidence::types::{
    EncryptionStatus, LinkInput, LinkKind, OriginChannel, RecordDocumentInput, RetentionClass,
    TargetKind,
};

/// One evaluated check — `state` PASS/FAIL + a safe detail payload.
struct CheckResult {
    name: &'static str,
    passed: bool,
    detail: serde_json::Value,
}

/// The verify outcome.
pub struct VerifyOutcome {
    pub report: ParityReport,
    pub passed: bool,
}

/// Run the parity computation inside the verify command's transaction.
pub async fn verify(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    op: &MigrationOperation,
) -> Result<VerifyOutcome, MigrationError> {
    let ctx = &inv.context;
    let watermark = current_watermark(tx).await?;
    let events = source_stream(tx, watermark).await?;
    let source_digest = digest::event_stream_digest(&events);

    // --- checks -------------------------------------------------------
    let mut checks: Vec<CheckResult> = Vec::new();

    // 1. Every retained event (within the verify-time watermark) is
    //    durably classified — nothing is silently skipped.
    let classified = count_map_rows(tx, op.operation_id, None).await?;
    let total_events = events.len() as i64;
    checks.push(CheckResult {
        name: "classified_rows_complete",
        passed: classified == total_events,
        detail: serde_json::json!({
            "events": total_events,
            "classified": classified,
        }),
    });

    // 2. Every MAPPED classification produced exactly one book journal —
    //    the lineage edge source→projection.
    let mapped = count_map_rows(tx, op.operation_id, Some("MAPPED")).await?;
    let book_journals = count_projected_journals(tx, op.operation_id).await?;
    checks.push(CheckResult {
        name: "mapped_journals_projected",
        passed: mapped == book_journals,
        detail: serde_json::json!({"mapped": mapped, "book_journals": book_journals}),
    });

    // 3. Line-level parity: book lines per account/currency equal the
    //    legacy projected_ledger_entries totals for the mapped events —
    //    exact NUMERIC comparison, per account (§18.1.5 exact totals).
    let total_check = account_totals_exact(tx, op.operation_id).await?;
    checks.push(CheckResult {
        name: "account_totals_exact",
        passed: total_check.0.is_empty(),
        detail: serde_json::json!({"mismatched_accounts": total_check.0, "accounts_compared": total_check.1}),
    });

    // 4. Line-row parity: same row count on both sides of the map.
    let legacy_lines = count_legacy_lines(tx, op.operation_id).await?;
    let book_lines = count_book_lines(tx, op.operation_id).await?;
    checks.push(CheckResult {
        name: "line_counts_match",
        passed: legacy_lines == book_lines,
        detail: serde_json::json!({"legacy_lines": legacy_lines, "book_lines": book_lines}),
    });

    // 5. No orphaned legacy projections — every projected_ledger_entries
    //    row for a MAPPED event resolves to an event-map row. (Orphans
    //    would mean history produced postings the replay cannot explain.)
    let orphans = count_orphaned_projections(tx, op.operation_id).await?;
    checks.push(CheckResult {
        name: "no_orphaned_projections",
        passed: orphans == 0,
        detail: serde_json::json!({"orphans": orphans}),
    });

    // 6. Retained event bytes unchanged since plan (FIN-016): the
    //    stream fingerprint computed now equals the plan-time digest.
    let digest_stable = match &op.plan_source_digest {
        Some(plan) => *plan == source_digest,
        None => true, // no plan digest (pre-P11 plan) — nothing to compare
    };
    checks.push(CheckResult {
        name: "source_stream_unchanged",
        passed: digest_stable,
        detail: serde_json::json!({
            "plan_digest": op.plan_source_digest,
            "current_digest": source_digest,
        }),
    });

    // 7. Book-head consistency: head == number of book journals on the
    //    target book — a monotonic commit-ordered sequence.
    let head = book_head(tx, op).await?;
    let journal_count = count_book_journals(tx, op).await?;
    checks.push(CheckResult {
        name: "book_head_consistent",
        passed: head == journal_count,
        detail: serde_json::json!({"book_head": head, "book_journals": journal_count}),
    });

    let passed = checks.iter().all(|c| c.passed);
    let seq = next_report_seq(tx, op.operation_id).await?;
    let report_id = digest::parity_report_identity(&op.operation_id, seq);

    // Projection-side fingerprint: ordered (head_seq, journal_id,
    // source_event_id) stream for the mapped journals.
    let projection_digest = projection_digest(tx, op).await?;

    // P09 evidence object — the parity report itself, linked back to this
    // command's receipt (provenance: DERIVED_FROM CommandReceipt). The
    // checksum binds the evaluated checks JSON — the report's content.
    let checks_json = serde_json::Value::Array(
        checks
            .iter()
            .map(|c| {
                serde_json::json!({
                    "check": c.name,
                    "state": if c.passed { "PASS" } else { "FAIL" },
                    "detail": c.detail,
                })
            })
            .collect(),
    );
    let checksum =
        crate::finance::commands::digest::sha256_hex(&crate::finance::commands::digest::canonical_json(
            &checks_json,
        ));
    let evidence = objects::record(
        tx,
        ctx,
        &RecordDocumentInput {
            document_type: "MIGRATION_PARITY".to_string(),
            origin_channel: OriginChannel::Async,
            received_at: None,
            retention_class: RetentionClass::Accounting,
            book_id: op.book_id,
            source_media_object_id: None,
            source_bucket: "migration".to_string(),
            source_object_key: format!("parity/{}/{}", op.operation_id, seq),
            checksum_sha256: checksum,
            encryption_status: EncryptionStatus::Unencrypted,
            detail: serde_json::json!({
                "operation_id": op.operation_id.to_string(),
                "seq": seq,
                "state": if passed { "PASS" } else { "FAIL" },
                "source_high_water": watermark,
            }),
            size_bytes: None,
            version_media_object_id: None,
        },
    )
    .await
    .map_err(MigrationError::from)?;
    links::append(
        tx,
        ctx,
        &LinkInput {
            evidence_id: evidence.object.evidence_id,
            link_kind: LinkKind::DerivedFrom,
            target_kind: TargetKind::CommandReceipt,
            target_id: inv.command_id,
            effect_index: None,
            detail: serde_json::json!({"report_seq": seq}),
        },
    )
    .await
    .map_err(MigrationError::from)?;

    let report = ParityReport {
        report_id,
        operation_id: op.operation_id,
        seq,
        state: if passed { "PASS" } else { "FAIL" }.to_string(),
        source_high_water: watermark,
        checks: checks_json,
        source_digest,
        projection_digest,
        evidence_id: Some(evidence.object.evidence_id),
        command_id: inv.command_id,
        created_at: None,
    };
    tx.execute(rowutil::stmt(
        "INSERT INTO migration_parity_reports \
           (report_id, operation_id, seq, state, source_high_water, checks, \
            source_digest, projection_digest, evidence_id, command_id) \
         VALUES ($1::uuid,$2::uuid,$3,$4,$5,$6::jsonb,$7,$8,$9::uuid,$10::uuid)",
        vec![
            report.report_id.to_string().into(),
            report.operation_id.to_string().into(),
            report.seq.into(),
            report.state.clone().into(),
            report.source_high_water.into(),
            sea_orm::Value::Json(Some(Box::new(report.checks.clone()))),
            report.source_digest.clone().into(),
            report.projection_digest.clone().into(),
            report.evidence_id.map(|e| e.to_string()).into(),
            report.command_id.to_string().into(),
        ],
    ))
    .await
    .map_err(MigrationError::storage)?;
    Ok(VerifyOutcome { report, passed })
}

/// MAX(events.id) — the verify-time watermark (the sweep may have drained
/// events past the plan watermark; parity measures reality, not the
/// plan).
pub(crate) async fn current_watermark(tx: &DatabaseTransaction) -> Result<i64, MigrationError> {
    let row = tx
        .query_one(rowutil::stmt(
            "SELECT COALESCE(MAX(id), 0)::text AS w FROM events",
            vec![],
        ))
        .await
        .map_err(MigrationError::storage)?
        .ok_or_else(|| MigrationError::dependency("watermark"))?;
    req_i64(&row, "w")
}

/// The full retained event stream up to `watermark`, in commit order.
pub(crate) async fn source_stream(
    tx: &DatabaseTransaction,
    watermark: i64,
) -> Result<Vec<SourceEventRow>, MigrationError> {
    let rows = tx
        .query_all(rowutil::stmt(
            "SELECT id::text AS id, event_id::text AS event_id, aggregate_type, \
               aggregate_id::text AS aggregate_id, version::text AS version, \
               event_type, data::text AS data, metadata::text AS metadata, created_at \
             FROM events WHERE id <= $1 ORDER BY id",
            vec![watermark.into()],
        ))
        .await
        .map_err(MigrationError::storage)?;
    rows.iter()
        .map(|r| {
            Ok(SourceEventRow {
                id: req_i64(r, "id")?,
                event_id: req_uuid(opt_str(r, "event_id")?, "event_id")?,
                aggregate_type: req_str(r, "aggregate_type")?,
                aggregate_id: req_uuid(opt_str(r, "aggregate_id")?, "aggregate_id")?,
                version: r
                    .try_get::<String>("", "version")
                    .ok()
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(0),
                event_type: req_str(r, "event_type")?,
                data: opt_json(opt_str(r, "data")?).unwrap_or(serde_json::Value::Null),
                metadata: opt_json(opt_str(r, "metadata")?)
                    .unwrap_or(serde_json::Value::Null),
                created_at: ts(r, "created_at"),
            })
        })
        .collect()
}

async fn count_map_rows(
    tx: &DatabaseTransaction,
    operation_id: Uuid,
    disposition: Option<&str>,
) -> Result<i64, MigrationError> {
    let row = tx
        .query_one(rowutil::stmt(
            "SELECT COUNT(*)::text AS n FROM migration_event_map \
             WHERE operation_id = $1::uuid AND ($2::text IS NULL OR disposition = $2)",
            vec![
                operation_id.to_string().into(),
                disposition.map(String::from).into(),
            ],
        ))
        .await
        .map_err(MigrationError::storage)?
        .ok_or_else(|| MigrationError::dependency("map_count"))?;
    req_i64(&row, "n")
}

/// `book_journals` rows produced for this op's MAPPED events.
async fn count_projected_journals(
    tx: &DatabaseTransaction,
    operation_id: Uuid,
) -> Result<i64, MigrationError> {
    let row = tx
        .query_one(rowutil::stmt(
            "SELECT COUNT(*)::text AS n FROM book_journals bj \
             JOIN migration_event_map m ON bj.source_event_id = m.source_event_id \
             WHERE m.operation_id = $1::uuid AND m.disposition = 'MAPPED'",
            vec![operation_id.to_string().into()],
        ))
        .await
        .map_err(MigrationError::storage)?
        .ok_or_else(|| MigrationError::dependency("journal_count"))?;
    req_i64(&row, "n")
}

/// Per-account exact-total compare between `book_journal_lines` and
/// `projected_ledger_entries` restricted to this op's MAPPED events —
/// returns (mismatched account ids, accounts compared).
async fn account_totals_exact(
    tx: &DatabaseTransaction,
    operation_id: Uuid,
) -> Result<(Vec<String>, i64), MigrationError> {
    let rows = tx
        .query_all(rowutil::stmt(
            "WITH book AS (\
               SELECT l.account_id, SUM(l.debit_amount - l.credit_amount) AS net \
               FROM book_journal_lines l \
               JOIN migration_event_map m ON l.source_event_id = m.source_event_id \
               WHERE m.operation_id = $1::uuid AND m.disposition = 'MAPPED' \
               GROUP BY l.account_id), \
             legacy AS (\
               SELECT p.account_id, SUM(p.debit_amount - p.credit_amount) AS net \
               FROM projected_ledger_entries p \
               JOIN events e ON p.source_event_id = e.event_id \
               JOIN migration_event_map m ON m.source_event_id = e.event_id \
               WHERE m.operation_id = $1::uuid AND m.disposition = 'MAPPED' \
               GROUP BY p.account_id) \
             SELECT COALESCE(b.account_id, l.account_id)::text AS account_id, \
                    COALESCE(b.net, 0)::text AS book_net, \
                    COALESCE(l.net, 0)::text AS legacy_net \
             FROM book b FULL OUTER JOIN legacy l ON b.account_id = l.account_id",
            vec![operation_id.to_string().into()],
        ))
        .await
        .map_err(MigrationError::storage)?;
    let mut mismatched = Vec::new();
    let compared = rows.len() as i64;
    for row in &rows {
        let book_net = req_str(row, "book_net")?;
        let legacy_net = req_str(row, "legacy_net")?;
        // Exact NUMERIC equality — compare as text after the DB's own
        // normalization (both sides are NUMERIC(28,4) sums).
        if book_net != legacy_net {
            mismatched.push(req_str(row, "account_id")?);
        }
    }
    Ok((mismatched, compared))
}

async fn count_legacy_lines(tx: &DatabaseTransaction, op: Uuid) -> Result<i64, MigrationError> {
    let row = tx
        .query_one(rowutil::stmt(
            "SELECT COUNT(*)::text AS n FROM projected_ledger_entries p \
             JOIN migration_event_map m ON p.source_event_id = m.source_event_id \
             WHERE m.operation_id = $1::uuid AND m.disposition = 'MAPPED'",
            vec![op.to_string().into()],
        ))
        .await
        .map_err(MigrationError::storage)?
        .ok_or_else(|| MigrationError::dependency("legacy_lines"))?;
    req_i64(&row, "n")
}

async fn count_book_lines(tx: &DatabaseTransaction, op: Uuid) -> Result<i64, MigrationError> {
    let row = tx
        .query_one(rowutil::stmt(
            "SELECT COUNT(*)::text AS n FROM book_journal_lines l \
             JOIN migration_event_map m ON l.source_event_id = m.source_event_id \
             WHERE m.operation_id = $1::uuid AND m.disposition = 'MAPPED'",
            vec![op.to_string().into()],
        ))
        .await
        .map_err(MigrationError::storage)?
        .ok_or_else(|| MigrationError::dependency("book_lines"))?;
    req_i64(&row, "n")
}

/// `projected_ledger_entries` rows that reference a source event with no
/// event-map row at all — postings the backfill never classified.
async fn count_orphaned_projections(
    tx: &DatabaseTransaction,
    op: Uuid,
) -> Result<i64, MigrationError> {
    let row = tx
        .query_one(rowutil::stmt(
            "SELECT COUNT(*)::text AS n FROM projected_ledger_entries p \
             WHERE NOT EXISTS (\
               SELECT 1 FROM migration_event_map m \
               WHERE m.source_event_id = p.source_event_id AND m.operation_id = $1::uuid)",
            vec![op.to_string().into()],
        ))
        .await
        .map_err(MigrationError::storage)?
        .ok_or_else(|| MigrationError::dependency("orphans"))?;
    req_i64(&row, "n")
}

async fn book_head(tx: &DatabaseTransaction, op: &MigrationOperation) -> Result<i64, MigrationError> {
    let Some(book_id) = op.book_id else {
        return Ok(0);
    };
    let row = tx
        .query_one(rowutil::stmt(
            "SELECT COALESCE((SELECT head::text FROM book_heads WHERE book_id = $1::uuid), '0') AS h",
            vec![book_id.to_string().into()],
        ))
        .await
        .map_err(MigrationError::storage)?
        .ok_or_else(|| MigrationError::dependency("book_head"))?;
    let h = req_str(&row, "h")?;
    h.parse()
        .map_err(|_| MigrationError::dependency("book_head_decode"))
}

async fn count_book_journals(tx: &DatabaseTransaction, op: &MigrationOperation) -> Result<i64, MigrationError> {
    let Some(book_id) = op.book_id else {
        return Ok(0);
    };
    let row = tx
        .query_one(rowutil::stmt(
            "SELECT COUNT(*)::text AS n FROM book_journals WHERE book_id = $1::uuid",
            vec![book_id.to_string().into()],
        ))
        .await
        .map_err(MigrationError::storage)?
        .ok_or_else(|| MigrationError::dependency("journal_count"))?;
    req_i64(&row, "n")
}

/// Next `seq` for this op's reports — `MAX(seq)+1` under the op's row
/// lock (verify commands serialize on the operation row).
async fn next_report_seq(tx: &DatabaseTransaction, op: Uuid) -> Result<i64, MigrationError> {
    let row = tx
        .query_one(rowutil::stmt(
            "SELECT (COALESCE(MAX(seq), 0) + 1)::text AS s FROM migration_parity_reports \
             WHERE operation_id = $1::uuid",
            vec![op.to_string().into()],
        ))
        .await
        .map_err(MigrationError::storage)?
        .ok_or_else(|| MigrationError::dependency("report_seq"))?;
    req_i64(&row, "s")
}

/// The projection-side fingerprint: ordered (head_seq, journal_id,
/// source_event_id) over the mapped book journals.
async fn projection_digest(
    tx: &DatabaseTransaction,
    op: &MigrationOperation,
) -> Result<String, MigrationError> {
    let Some(book_id) = op.book_id else {
        return Ok(crate::finance::commands::digest::sha256_hex("empty"));
    };
    let rows = tx
        .query_all(rowutil::stmt(
            "SELECT head_seq::text AS head_seq, id::text AS id, \
               source_event_id::text AS source_event_id \
             FROM book_journals WHERE book_id = $1::uuid ORDER BY head_seq",
            vec![book_id.to_string().into()],
        ))
        .await
        .map_err(MigrationError::storage)?;
    let mut entries = Vec::with_capacity(rows.len());
    for row in &rows {
        entries.push((
            req_i64(row, "head_seq")?,
            req_uuid(opt_str(row, "id")?, "journal_id")?,
            req_uuid(opt_str(row, "source_event_id")?, "source_event_id")?,
        ));
    }
    Ok(digest::projection_stream_digest(&entries))
}

/// Read the latest parity report for an operation.
pub async fn latest_report(
    tx: &DatabaseTransaction,
    operation_id: Uuid,
) -> Result<Option<ParityReport>, MigrationError> {
    let row = tx
        .query_one(rowutil::stmt(
            "SELECT report_id::text AS report_id, operation_id::text AS operation_id, \
               seq::text AS seq, state, source_high_water::text AS source_high_water, \
               checks::text AS checks, source_digest, projection_digest, \
               evidence_id::text AS evidence_id, command_id::text AS command_id, created_at \
             FROM migration_parity_reports WHERE operation_id = $1::uuid \
             ORDER BY seq DESC LIMIT 1",
            vec![operation_id.to_string().into()],
        ))
        .await
        .map_err(MigrationError::storage)?;
    row.map(|r| -> Result<ParityReport, MigrationError> {
        Ok(ParityReport {
            report_id: req_uuid(opt_str(&r, "report_id")?, "report_id")?,
            operation_id: req_uuid(opt_str(&r, "operation_id")?, "operation_id")?,
            seq: req_i64(&r, "seq")?,
            state: req_str(&r, "state")?,
            source_high_water: req_i64(&r, "source_high_water")?,
            checks: req_json(&r, "checks")?,
            source_digest: req_str(&r, "source_digest")?,
            projection_digest: req_str(&r, "projection_digest")?,
            evidence_id: opt_uuid(opt_str(&r, "evidence_id")?, "evidence_id")?,
            command_id: req_uuid(opt_str(&r, "command_id")?, "command_id")?,
            created_at: ts(&r, "created_at"),
        })
    })
    .transpose()
}
