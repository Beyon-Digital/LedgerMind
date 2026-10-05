//! Read-only status (§7): ordinary owners may inspect authorized status.
//! `migration.status` has no `migration:operate` gate — it reads the
//! operation row, the fence, the latest reports, and the recovery set.
//! Secrets are never rendered: the manifest carries only presence flags.

use sea_orm::{ConnectionTrait, DatabaseTransaction};
use uuid::Uuid;

use super::error::MigrationError;
use super::rowutil::{opt_str, req_i64, req_str, stmt};
use super::types::MigrationOperation;

/// The op payload `migration.status` returns — plain JSON so the
/// envelope can carry everything a reviewer needs without writes.
pub async fn snapshot(
    tx: &DatabaseTransaction,
    op: &MigrationOperation,
) -> Result<serde_json::Value, MigrationError> {
    let fence = super::fence::current(tx, op.entity_id).await?;
    let preflight = super::preflight::latest_report(tx, op.operation_id).await?;
    let parity = super::verify::latest_report(tx, op.operation_id).await?;
    let approval = super::approve::latest_approval(tx, op.operation_id).await?;
    let postcheck = super::postcheck::latest_report(tx, op.operation_id).await?;
    let recovery = super::recovery::latest_set(tx, op.operation_id).await?;

    // Quiesced work — durable checkpoint inventory.
    let held = tx
        .query_one(stmt(
            "SELECT COUNT(*)::text AS n, \
               COUNT(*) FILTER (WHERE action = 'HELD_BEHIND_FENCE')::text AS held, \
               COUNT(*) FILTER (WHERE action = 'CANCEL_REQUESTED')::text AS cancel_requested \
             FROM migration_quiesced_work WHERE entity_id = $1::uuid",
            vec![op.entity_id.to_string().into()],
        ))
        .await
        .map_err(MigrationError::storage)?;
    let (held_total, held_rows, cancel_rows) = match held {
        Some(r) => (
            req_i64(&r, "n")?,
            req_i64(&r, "held")?,
            req_i64(&r, "cancel_requested")?,
        ),
        None => (0, 0, 0),
    };

    // Remaining unprocessed source events (backfill depth).
    let remaining = tx
        .query_one(stmt(
            "SELECT COUNT(*)::text AS n FROM events WHERE id > $1",
            vec![op.source_cursor.into()],
        ))
        .await
        .map_err(MigrationError::storage)?;
    let events_remaining = match remaining {
        Some(r) => req_i64(&r, "n")?,
        None => 0,
    };

    Ok(serde_json::json!({
        "operation_id": op.operation_id.to_string(),
        "entity_id": op.entity_id.to_string(),
        "book_id": op.book_id.map(|b| b.to_string()),
        "state": op.state.as_str(),
        "resume_state": op.resume_state.map(|s| s.as_str()),
        "version": op.version,
        "source_high_water": op.source_high_water,
        "source_cursor": op.source_cursor,
        "events_remaining": events_remaining,
        "counters": {
            "processed": op.processed_count,
            "mapped": op.mapped_count,
            "accounted": op.accounted_count,
            "unsupported": op.unsupported_count,
            "needs_review": op.needs_review_count,
            "batches_completed": op.batches_completed,
        },
        "failure": {
            "code": op.failure_code,
            "reason": op.failure_reason,
        },
        "fence": fence.map(|f| serde_json::json!({
            "mode": f.mode,
            "fence_epoch": f.fence_epoch,
            "watermarks": f.watermarks,
            "operation_id": f.operation_id.map(|i| i.to_string()),
        })),
        "quiesced_work": {
            "total": held_total,
            "held": held_rows,
            "cancel_requested": cancel_rows,
        },
        "latest_reports": {
            "preflight": preflight.map(|p| serde_json::json!({
                "report_id": p.report_id.to_string(),
                "seq": p.seq,
                "state": p.state,
            })),
            "parity": parity.map(|p| serde_json::json!({
                "report_id": p.report_id.to_string(),
                "seq": p.seq,
                "state": p.state,
            })),
            "postcheck": postcheck.map(|p| serde_json::json!({
                "report_id": p.report_id.to_string(),
                "seq": p.seq,
                "state": p.state,
            })),
        },
        "approval": approval.map(|a| serde_json::json!({
            "approval_row_id": a.approval_row_id.to_string(),
            "seq": a.seq,
            "source_high_water": a.source_high_water,
            "parity_report_id": a.parity_report_id.to_string(),
            "build_id": a.build_id,
        })),
        "recovery_set": recovery.map(|s| serde_json::json!({
            "set_id": s.set_id.to_string(),
            "state": s.state,
            "rehearsal_count": s.rehearsal_count,
        })),
    }))
}

/// Operations list — one row per op for the status surface.
pub async fn list_ops(
    tx: &DatabaseTransaction,
    entity_id: Option<Uuid>,
) -> Result<Vec<serde_json::Value>, MigrationError> {
    let rows = match entity_id {
        Some(e) => {
            tx.query_all(stmt(
                "SELECT operation_id::text AS operation_id, entity_id::text AS entity_id, \
                   book_id::text AS book_id, state, plan_payload::text AS plan_payload, \
                   created_at \
                 FROM migration_operations WHERE entity_id = $1::uuid \
                 ORDER BY created_at DESC LIMIT 50",
                vec![e.to_string().into()],
            ))
            .await
            .map_err(MigrationError::storage)?
        }
        None => {
            tx.query_all(stmt(
                "SELECT operation_id::text AS operation_id, entity_id::text AS entity_id, \
                   book_id::text AS book_id, state, plan_payload::text AS plan_payload, \
                   created_at \
                 FROM migration_operations ORDER BY created_at DESC LIMIT 50",
                vec![],
            ))
            .await
            .map_err(MigrationError::storage)?
        }
    };
    rows.iter()
        .map(|r| {
            Ok(serde_json::json!({
                "operation_id": opt_str(r, "operation_id")?,
                "entity_id": opt_str(r, "entity_id")?,
                "book_id": opt_str(r, "book_id")?,
                "state": req_str(r, "state")?,
                "plan_payload": super::rowutil::opt_json(opt_str(r, "plan_payload")?)
                    .unwrap_or(serde_json::Value::Null),
            }))
        })
        .collect()
}
