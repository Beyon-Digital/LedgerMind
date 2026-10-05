//! External-work reconciliation (handoff §7.3).
//!
//! Before activation — and again inside the quiesced window — the
//! operator needs an exact picture of provider effects that are in
//! flight or parked: `external_effects` rows in SUBMITTED / CLAIMED /
//! OUTCOME_UNKNOWN and `inbox_messages` still awaiting dispatch.
//!
//! This module REPORTS, never re-sends. Resolution stays an operator
//! decision per row via `jobs::effects::reconcile` — the scan's job is
//! to make the parked set durable, durable-report it, and raise a work
//! item so nothing re-fires silently after the fence lifts.
//!
//! Webhooks during the window: the existing `inbox_messages` dedupe
//! record IS the durable quarantined inbox — a row that lands RECEIVED
//! stays non-terminal until a worker claims it, and workers are fenced
//! (`migration_job_fence` blocks non-migration claims). No financial
//! dispatch, no fake success, no lost bytes.

use sea_orm::{ConnectionTrait, DatabaseTransaction};
use uuid::Uuid;

use super::digest;
use super::error::MigrationError;
use super::rowutil::{opt_str, req_i64, stmt};
use super::types::{ExternalReportRow, MigrationOperation};
use crate::finance::commands::uow::Invocation;
use crate::finance::workflow::types::NewWorkItem;
use crate::finance::workflow::workitem;

const DETAIL_CAP: i64 = 100;

pub struct ExternalScanOutcome {
    pub report: ExternalReportRow,
}

/// Scan parked/in-flight provider effects + quarantined inbox rows for
/// `op`'s entity inside the command tx. Persists the durable report and
/// — when parked effects exist — one summary work item.
pub async fn run(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    op: &MigrationOperation,
) -> Result<ExternalScanOutcome, MigrationError> {
    // Parked provider effects — reconcilable per-row, never auto-resend.
    let effects = if super::ddl::table_exists(tx, "external_effects").await? {
        tx.query_all(stmt(
            "SELECT effect_id::text AS effect_id, connector, operation, state, \
               provider_idempotency_key, provider_ref, updated_at \
             FROM external_effects \
             WHERE state IN ('SUBMITTED','OUTCOME_UNKNOWN','CLAIMED') \
               AND entity_id = $1::uuid \
             ORDER BY effect_id LIMIT $2",
            vec![
                op.entity_id.to_string().into(),
                DETAIL_CAP.into(),
            ],
        ))
        .await
        .map_err(MigrationError::storage)?
    } else {
        vec![]
    };
    let effect_rows: Vec<serde_json::Value> = effects
        .iter()
        .map(|r| {
            serde_json::json!({
                "effect_id": opt_str(r, "effect_id").ok().flatten(),
                "connector": opt_str(r, "connector").ok().flatten(),
                "operation": opt_str(r, "operation").ok().flatten(),
                "state": opt_str(r, "state").ok().flatten(),
                "provider_idempotency_key": opt_str(r, "provider_idempotency_key").ok().flatten(),
                "provider_ref": opt_str(r, "provider_ref").ok().flatten(),
            })
        })
        .collect();
    // Total parked count (uncapped) for the verdict.
    let parked_total = if super::ddl::table_exists(tx, "external_effects").await? {
        let row = tx
            .query_one(stmt(
                "SELECT COUNT(*)::text AS n FROM external_effects \
                 WHERE state IN ('SUBMITTED','OUTCOME_UNKNOWN','CLAIMED') \
                   AND entity_id = $1::uuid",
                vec![op.entity_id.to_string().into()],
            ))
            .await
            .map_err(MigrationError::storage)?
            .ok_or_else(|| MigrationError::dependency("parked_count"))?;
        req_i64(&row, "n")?
    } else {
        0
    };

    // The quarantined inbox — RECEIVED rows that will dispatch only
    // after the fence lifts (they are durable by design).
    let inbox = if super::ddl::table_exists(tx, "inbox_messages").await? {
        tx.query_all(stmt(
            "SELECT message_id::text AS message_id, connector_id, state, received_at \
             FROM inbox_messages \
             WHERE state IN ('RECEIVED','PROCESSING') \
               AND entity_id = $1::uuid \
             ORDER BY message_id LIMIT $2",
            vec![op.entity_id.to_string().into(), DETAIL_CAP.into()],
        ))
        .await
        .map_err(MigrationError::storage)?
    } else {
        vec![]
    };
    let inbox_rows: Vec<serde_json::Value> = inbox
        .iter()
        .map(|r| {
            serde_json::json!({
                "message_id": opt_str(r, "message_id").ok().flatten(),
                "connector_id": opt_str(r, "connector_id").ok().flatten(),
                "state": opt_str(r, "state").ok().flatten(),
            })
        })
        .collect();

    let state: &'static str = if parked_total > 0 {
        "PARKED"
    } else if !inbox_rows.is_empty() {
        "NEEDS_REVIEW"
    } else {
        "CLEAN"
    };

    let findings = serde_json::json!({
        "parked_effects": effect_rows,
        "parked_effects_total": parked_total,
        "quarantined_inbox": inbox_rows,
        "quarantined_inbox_count": inbox_rows.len(),
        "note": "inbox RECEIVED rows dispatch only after the fence lifts — durable by design",
    });

    let seq = next_report_seq(tx, op.operation_id).await?;
    let report_id = digest::external_report_identity(&op.operation_id, seq);
    let report = ExternalReportRow {
        report_id,
        operation_id: op.operation_id,
        seq,
        state: state.to_string(),
        findings: findings.clone(),
        command_id: inv.command_id,
    };
    tx.execute(stmt(
        "INSERT INTO migration_external_reports \
           (report_id, operation_id, seq, state, findings, command_id) \
         VALUES ($1::uuid,$2::uuid,$3,$4,$5::jsonb,$6::uuid)",
        vec![
            report.report_id.to_string().into(),
            report.operation_id.to_string().into(),
            report.seq.into(),
            report.state.clone().into(),
            sea_orm::Value::Json(Some(Box::new(report.findings.clone()))),
            report.command_id.to_string().into(),
        ],
    ))
    .await
    .map_err(MigrationError::storage)?;

    // One durable attention row for parked provider effects — surfaced,
    // dedupe-keyed, never silently dropped.
    if parked_total > 0 {
        let fence = super::fence::current(tx, op.entity_id).await?;
        let epoch = fence.map(|f| f.fence_epoch).unwrap_or(0);
        workitem::create(
            tx,
            &inv.context,
            &NewWorkItem {
                item_type: "MIGRATION_EXTERNAL_REVIEW".to_string(),
                book_id: op.book_id,
                source_kind: Some("migration_external_reports".to_string()),
                source_id: Some(report_id.to_string()),
                source_version: Some(seq),
                title_key: "workitem.migration.external_review".to_string(),
                safe_parameters: serde_json::json!({
                    "operation_id": op.operation_id.to_string(),
                    "report_id": report_id.to_string(),
                    "parked_effects_total": parked_total,
                }),
                reason_code: Some("NEEDS_REVIEW".to_string()),
                priority: 50,
                due_at: None,
                queue: "migration".to_string(),
                available_actions: serde_json::json!([]),
                blocked_reasons: serde_json::json!(["resolve_parked_effects"]),
                evidence_refs: serde_json::json!([]),
                required: true,
                dedupe_key: digest::external_work_item_key(&op.operation_id, epoch),
            },
        )
        .await
        .map_err(MigrationError::from)?;
    }

    Ok(ExternalScanOutcome { report })
}

async fn next_report_seq(tx: &DatabaseTransaction, op: Uuid) -> Result<i64, MigrationError> {
    let row = tx
        .query_one(stmt(
            "SELECT (COALESCE(MAX(seq), 0) + 1)::text AS s FROM migration_external_reports \
             WHERE operation_id = $1::uuid",
            vec![op.to_string().into()],
        ))
        .await
        .map_err(MigrationError::storage)?
        .ok_or_else(|| MigrationError::dependency("external_seq"))?;
    req_i64(&row, "s")
}
