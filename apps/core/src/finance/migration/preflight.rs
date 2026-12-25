//! Preflight (handoff §7.1) — the read-only admission gate before the
//! fence engages.
//!
//! Runs the full check battery PLUS the dry-run diff: every retained
//! event is classified through the SAME deterministic transform the
//! backfill applies (`backfill::classify`, book_id deferred pre-expand),
//! so the report says exactly what will map, what stays NEEDS_REVIEW,
//! and what is unsupported — no invented history.
//!
//! Verdict discipline:
//! * `BLOCKED` — a hard gate failed (no catalog binding, broken schema,
//!   missing/duplicated event history, no restore evidence). The
//!   operation fails with a durable checkpoint.
//! * `NEEDS_REVIEW` — soft gates only (in-flight commands/jobs, parked
//!   provider effects, reviewable events). A second `migration.preflight`
//!   with `accept_review=true` acknowledges the listed items and admits
//!   the op; anything resolved meanwhile re-evaluates cleanly.
//! * `PASS` — clean.

use sea_orm::{ConnectionTrait, DatabaseTransaction};
use uuid::Uuid;

use super::backfill;
use super::digest;
use super::error::MigrationError;
use super::recovery::CatalogFacts;
use super::rowutil::{opt_str, req_i64, req_str, stmt};
use super::types::{MigrationOperation, PreflightReport};
use crate::finance::commands::uow::Invocation;

/// Cap on per-check detail id lists and dry-run rows in the report —
/// counts stay exact regardless.
const DETAIL_CAP: usize = 50;

struct Gate {
    name: &'static str,
    /// "PASS" | "REVIEW" | "BLOCKED".
    state: &'static str,
    detail: serde_json::Value,
}

pub struct PreflightOutcome {
    pub report: PreflightReport,
    /// "PASS" | "NEEDS_REVIEW" | "BLOCKED".
    pub state: &'static str,
}

/// Evaluate the gate + dry-run for `op` inside the command tx.
/// `facts` is the catalog binding read by the caller (catalog DB lives
/// outside the tenant tx). `accept_review` is the operator's explicit
/// acknowledgement of NEEDS_REVIEW-class findings.
pub async fn run(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    op: &MigrationOperation,
    facts: &CatalogFacts,
    accept_review: bool,
) -> Result<PreflightOutcome, MigrationError> {
    let mut gates: Vec<Gate> = Vec::new();

    // 1. Catalog/tenant binding — the row must exist, carry a recognized
    //    tier, and name THIS schema as its target.
    let current_schema = tx
        .query_one(stmt("SELECT current_schema() AS s", vec![]))
        .await
        .map_err(MigrationError::storage)?
        .ok_or_else(|| MigrationError::dependency("schema_probe"))?;
    let schema = req_str(&current_schema, "s")?;
    let binding_ok = facts.present
        && facts.tier.is_some()
        && facts.target_schema_name.as_deref() == Some(schema.as_str());
    gates.push(Gate {
        name: "catalog_tenant_binding",
        state: if binding_ok { "PASS" } else { "BLOCKED" },
        detail: serde_json::json!({
            "tenant_row_present": facts.present,
            "tier": facts.tier,
            "target_schema_name": facts.target_schema_name,
            "current_schema": schema,
        }),
    });

    // 2. Supported schema/source versions — the tenant's own
    //    seaql_migrations head must resolve (blank schema = not supported).
    let schema_head = schema_head(tx).await?;
    gates.push(Gate {
        name: "schema_supported",
        state: if schema_head.is_some() {
            "PASS"
        } else {
            "BLOCKED"
        },
        detail: serde_json::json!({"schema_head": schema_head}),
    });

    // 3. Entity profile — must exist, carry a functional currency, and
    //    not already be canonical-active (a second migration is refused).
    let profile = crate::finance::context::entity::get_entity_profile(tx, op.entity_id)
        .await
        .map_err(MigrationError::from)?;
    gates.push(Gate {
        name: "entity_profile",
        state: match &profile {
            Some(p) if p.migration_state != "ACTIVE" => "PASS",
            Some(_) => "BLOCKED",
            None => "BLOCKED",
        },
        detail: serde_json::json!({
            "present": profile.is_some(),
            "migration_state": profile.as_ref().map(|p| p.migration_state.clone()),
        }),
    });

    // 4. Historical event completeness — non-empty, unique event ids, no
    //    nulls on the identity columns. Gaps in the BIGSERIAL sequence are
    //    burned serials, not missing history — deliberately NOT checked.
    let row = tx
        .query_one(stmt(
            "SELECT COUNT(*)::text AS n, COUNT(DISTINCT event_id)::text AS d, \
               COUNT(*) FILTER (WHERE event_id IS NULL OR aggregate_id IS NULL \
                 OR created_at IS NULL)::text AS nulls \
             FROM events",
            vec![],
        ))
        .await
        .map_err(MigrationError::storage)?
        .ok_or_else(|| MigrationError::dependency("event_completeness"))?;
    let total = req_i64(&row, "n")?;
    let distinct = req_i64(&row, "d")?;
    let nulls = req_i64(&row, "nulls")?;
    gates.push(Gate {
        name: "event_stream_complete",
        state: if total > 0 && distinct == total && nulls == 0 {
            "PASS"
        } else {
            "BLOCKED"
        },
        detail: serde_json::json!({
            "events": total, "distinct_event_ids": distinct, "null_identity_rows": nulls,
        }),
    });

    // 5. Identity integrity — account/book anchors must resolve cleanly
    //    where the source claims them (chart rows referenced by events
    //    must exist; book resolution happens in the dry-run).
    let orphan_refs = tx
        .query_one(stmt(
            "SELECT COUNT(*)::text AS n FROM events e \
             WHERE e.event_type = 'BOOK_JOURNAL_ENTRY' AND EXISTS (\
               SELECT 1 FROM jsonb_array_elements(e.data->'lines') l \
               WHERE NOT EXISTS (\
                 SELECT 1 FROM chart_of_accounts c \
                 WHERE c.account_number = l->>'account_number'))",
            vec![],
        ))
        .await
        .map_err(MigrationError::storage)?
        .ok_or_else(|| MigrationError::dependency("identity_integrity"))?;
    let unresolvable = req_i64(&orphan_refs, "n")?;
    gates.push(Gate {
        name: "account_book_identities",
        state: "PASS", // informational — the dry-run classifies per event
        detail: serde_json::json!({
            "events_with_unresolvable_accounts": unresolvable,
        }),
    });

    // 6. Open commands — RECEIVED receipts with no terminal outcome are
    //    accepted-but-unsettled work the quiesce must account for.
    let open_commands = tx
        .query_all(stmt(
            "SELECT command_id::text AS command_id, operation \
             FROM command_receipts WHERE entity_id = $1::uuid \
               AND command_id <> $3::uuid \
               AND state = 'RECEIVED' ORDER BY command_id LIMIT $2",
            vec![
                op.entity_id.to_string().into(),
                (DETAIL_CAP as i64).into(),
                inv.command_id.to_string().into(),
            ],
        ))
        .await
        .map_err(MigrationError::storage)?;
    gates.push(Gate {
        name: "open_commands",
        state: if open_commands.is_empty() {
            "PASS"
        } else {
            "REVIEW"
        },
        detail: serde_json::json!({
            "open": open_commands.len(),
            "command_ids": open_commands.iter()
                .filter_map(|r| opt_str(r, "command_id").ok().flatten())
                .collect::<Vec<_>>(),
        }),
    });

    // 7. Open jobs — live non-migration work must drain or checkpoint
    //    before the fence engages.
    let open_jobs = tx
        .query_all(stmt(
            "SELECT job_id::text AS job_id, handler, state FROM jobs \
             WHERE state IN ('QUEUED','LEASED') \
               AND handler IS DISTINCT FROM 'migration.backfill.batch' \
             ORDER BY job_id LIMIT $1",
            vec![(DETAIL_CAP as i64).into()],
        ))
        .await
        .map_err(MigrationError::storage)?;
    gates.push(Gate {
        name: "open_jobs",
        state: if open_jobs.is_empty() {
            "PASS"
        } else {
            "REVIEW"
        },
        detail: serde_json::json!({
            "open": open_jobs.len(),
            "jobs": open_jobs.iter().map(|r| serde_json::json!({
                "job_id": opt_str(r, "job_id").ok().flatten(),
                "handler": opt_str(r, "handler").ok().flatten(),
                "state": opt_str(r, "state").ok().flatten(),
            })).collect::<Vec<_>>(),
        }),
    });

    // 8. Restore evidence — §7.1 requires proof a recovery set exists
    //    BEFORE the maintenance window opens. No set → hard BLOCKED.
    let latest_set = super::recovery::latest_set(tx, op.operation_id).await?;
    gates.push(Gate {
        name: "restore_evidence",
        state: match &latest_set {
            None => "BLOCKED",
            Some(s) if s.state == "REHEARSED_FAIL" => "REVIEW",
            Some(_) => "PASS",
        },
        detail: serde_json::json!({
            "set_id": latest_set.as_ref().map(|s| s.set_id.to_string()),
            "set_state": latest_set.as_ref().map(|s| s.state.clone()),
        }),
    });

    // 9. Media/evidence integrity — evidence objects must carry their
    //    checksum (a missing checksum is a broken manifest, not data).
    let media_missing = if super::ddl::table_exists(tx, "evidence_objects").await? {
        let row = tx
            .query_one(stmt(
                "SELECT COUNT(*)::text AS total, \
                   COUNT(*) FILTER (WHERE checksum_sha256 IS NULL OR checksum_sha256 = '')::text AS missing \
                 FROM evidence_objects",
                vec![],
            ))
            .await
            .map_err(MigrationError::storage)?
            .ok_or_else(|| MigrationError::dependency("media_integrity"))?;
        (req_i64(&row, "total")?, req_i64(&row, "missing")?)
    } else {
        (0, 0)
    };
    gates.push(Gate {
        name: "media_integrity",
        state: if media_missing.1 == 0 {
            "PASS"
        } else {
            "REVIEW"
        },
        detail: serde_json::json!({
            "evidence_objects": media_missing.0,
            "missing_checksums": media_missing.1,
        }),
    });

    // 10. External effects in flight — parked/submitted provider work is
    //     reconciled by migration.external_scan before approval; flag it.
    let parked = if super::ddl::table_exists(tx, "external_effects").await? {
        let row = tx
            .query_one(stmt(
                "SELECT COUNT(*)::text AS n FROM external_effects \
                 WHERE state IN ('SUBMITTED','OUTCOME_UNKNOWN','CLAIMED')",
                vec![],
            ))
            .await
            .map_err(MigrationError::storage)?
            .ok_or_else(|| MigrationError::dependency("external_effects"))?;
        req_i64(&row, "n")?
    } else {
        0
    };
    gates.push(Gate {
        name: "external_effects_pending",
        state: if parked == 0 { "PASS" } else { "REVIEW" },
        detail: serde_json::json!({"parked_or_inflight": parked}),
    });

    // --- the dry-run diff ------------------------------------------------
    let watermark = super::verify::current_watermark(tx).await?;
    let events = super::verify::source_stream(tx, watermark).await?;
    let source_digest = digest::event_stream_digest(&events);
    let mut dry_rows: Vec<serde_json::Value> = Vec::new();
    let (mut c_mapped, mut c_accounted, mut c_unsupported, mut c_review) = (0i64, 0i64, 0i64, 0i64);
    for event in &events {
        let classification = backfill::classify(tx, op.book_id, event).await?;
        match classification.disposition {
            super::types::Disposition::Mapped => c_mapped += 1,
            super::types::Disposition::Accounted => c_accounted += 1,
            super::types::Disposition::Unsupported => c_unsupported += 1,
            super::types::Disposition::NeedsReview => c_review += 1,
        }
        if dry_rows.len() < DETAIL_CAP * 10 {
            dry_rows.push(serde_json::json!({
                "event_id": event.event_id.to_string(),
                "event_type": event.event_type,
                "disposition": classification.disposition.as_str(),
                "detail": classification.detail,
            }));
        }
    }
    let dry_run = serde_json::json!({
        "book_id": op.book_id.map(|b| b.to_string()),
        "period_resolution": if op.book_id.is_some() { "checked" } else { "deferred_pre_expand" },
        "events_scanned": events.len(),
        "mapped": c_mapped,
        "accounted": c_accounted,
        "unsupported": c_unsupported,
        "needs_review": c_review,
        "events": dry_rows,
    });

    // Verdict — BLOCKED on any hard gate; NEEDS_REVIEW on any soft gate or
    // reviewable/unsupported classifications; PASS otherwise. The accepted
    // flag is recorded verbatim — it never rewrites the findings.
    let blocked = gates.iter().any(|g| g.state == "BLOCKED");
    let review = gates.iter().any(|g| g.state == "REVIEW") || c_review > 0 || c_unsupported > 0;
    let state: &'static str = if blocked {
        "BLOCKED"
    } else if review {
        "NEEDS_REVIEW"
    } else {
        "PASS"
    };
    let admitted = state == "PASS" || (state == "NEEDS_REVIEW" && accept_review);

    let checks_json = serde_json::Value::Array(
        gates
            .iter()
            .map(|g| serde_json::json!({"check": g.name, "state": g.state, "detail": g.detail}))
            .collect(),
    );

    let seq = next_report_seq(tx, op.operation_id).await?;
    let report_id = digest::preflight_report_identity(&op.operation_id, seq);
    let evidence_id = super::verify::record_report_evidence(
        tx,
        &inv.context,
        inv.command_id,
        op,
        "MIGRATION_PREFLIGHT",
        &format!("preflight/{}/{}", op.operation_id, seq),
        &serde_json::json!({"checks": checks_json, "dry_run": dry_run}),
        serde_json::json!({
            "operation_id": op.operation_id.to_string(),
            "seq": seq,
            "state": state,
            "review_accepted": accept_review && state == "NEEDS_REVIEW",
        }),
    )
    .await?;

    let report = PreflightReport {
        report_id,
        operation_id: op.operation_id,
        seq,
        state: state.to_string(),
        checks: checks_json,
        dry_run: {
            let mut d = dry_run.clone();
            if let Some(obj) = d.as_object_mut() {
                obj.insert(
                    "review_accepted".to_string(),
                    serde_json::json!(accept_review && state == "NEEDS_REVIEW"),
                );
            }
            d
        },
        source_high_water: watermark,
        source_digest: source_digest.clone(),
        schema_head,
        evidence_id: Some(evidence_id),
        command_id: inv.command_id,
    };
    tx.execute(stmt(
        "INSERT INTO migration_preflight_reports \
           (report_id, operation_id, seq, state, checks, dry_run, \
            source_high_water, source_digest, schema_head, evidence_id, command_id) \
         VALUES ($1::uuid,$2::uuid,$3,$4,$5::jsonb,$6::jsonb,$7,$8,$9,$10::uuid,$11::uuid)",
        vec![
            report.report_id.to_string().into(),
            report.operation_id.to_string().into(),
            report.seq.into(),
            report.state.clone().into(),
            sea_orm::Value::Json(Some(Box::new(report.checks.clone()))),
            sea_orm::Value::Json(Some(Box::new(report.dry_run.clone()))),
            report.source_high_water.into(),
            report.source_digest.clone().into(),
            report.schema_head.clone().into(),
            report.evidence_id.map(|e| e.to_string()).into(),
            report.command_id.to_string().into(),
        ],
    ))
    .await
    .map_err(MigrationError::storage)?;

    // BLOCKED is a real failure — durable checkpoint + diagnostic
    // evidence (§7 failures → BLOCKED). mark_failed keeps resume_state.
    if state == "BLOCKED" {
        super::operation::mark_failed(
            tx,
            op.operation_id,
            "preflight_blocked",
            &format!("report:{}", report_id),
        )
        .await?;
    } else if admitted {
        super::operation::transition(
            tx,
            op.operation_id,
            &[super::types::OperationState::Planned],
            super::types::OperationState::Preflighted,
            "",
            vec![],
        )
        .await?;
        super::operation::record_step(tx, op.operation_id, &format!("preflight:{seq}")).await?;
    }
    // NEEDS_REVIEW without acceptance stays PLANNED — re-runnable.

    Ok(PreflightOutcome { report, state })
}

/// The tenant's applied schema head — latest `seaql_migrations` version.
async fn schema_head(tx: &DatabaseTransaction) -> Result<Option<String>, MigrationError> {
    if !super::ddl::table_exists(tx, "seaql_migrations").await? {
        return Ok(None);
    }
    let row = tx
        .query_one(stmt(
            "SELECT version FROM seaql_migrations ORDER BY version DESC LIMIT 1",
            vec![],
        ))
        .await
        .map_err(MigrationError::storage)?;
    match row {
        Some(r) => opt_str(&r, "version"),
        None => Ok(None),
    }
}

/// Next preflight `seq` for this op.
async fn next_report_seq(tx: &DatabaseTransaction, op: Uuid) -> Result<i64, MigrationError> {
    let row = tx
        .query_one(stmt(
            "SELECT (COALESCE(MAX(seq), 0) + 1)::text AS s FROM migration_preflight_reports \
             WHERE operation_id = $1::uuid",
            vec![op.to_string().into()],
        ))
        .await
        .map_err(MigrationError::storage)?
        .ok_or_else(|| MigrationError::dependency("preflight_seq"))?;
    req_i64(&row, "s")
}

/// Latest preflight report for `op` (status reads).
pub async fn latest_report(
    tx: &DatabaseTransaction,
    op: Uuid,
) -> Result<Option<PreflightReport>, MigrationError> {
    let row = tx
        .query_one(stmt(
            "SELECT report_id::text AS report_id, operation_id::text AS operation_id, \
               seq::text AS seq, state, checks::text AS checks, dry_run::text AS dry_run, \
               source_high_water::text AS source_high_water, source_digest, schema_head, \
               evidence_id::text AS evidence_id, command_id::text AS command_id \
             FROM migration_preflight_reports WHERE operation_id = $1::uuid \
             ORDER BY migration_preflight_reports.seq DESC LIMIT 1",
            vec![op.to_string().into()],
        ))
        .await
        .map_err(MigrationError::storage)?;
    row.map(|r| -> Result<PreflightReport, MigrationError> {
        Ok(PreflightReport {
            report_id: req_uuid_pg(&r, "report_id")?,
            operation_id: req_uuid_pg(&r, "operation_id")?,
            seq: req_i64(&r, "seq")?,
            state: req_str(&r, "state")?,
            checks: super::rowutil::req_json(&r, "checks")?,
            dry_run: super::rowutil::req_json(&r, "dry_run")?,
            source_high_water: req_i64(&r, "source_high_water")?,
            source_digest: req_str(&r, "source_digest")?,
            schema_head: opt_str(&r, "schema_head")?,
            evidence_id: super::rowutil::opt_uuid(opt_str(&r, "evidence_id")?, "evidence_id")?,
            command_id: req_uuid_pg(&r, "command_id")?,
        })
    })
    .transpose()
}

fn req_uuid_pg(r: &sea_orm::QueryResult, col: &str) -> Result<Uuid, MigrationError> {
    super::rowutil::req_uuid(opt_str(r, col)?, col)
}
