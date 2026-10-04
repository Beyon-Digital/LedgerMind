//! Per-line dispositions — `ignore` (explicit dismissal, reason
//! required) and `park` (defer to a WorkItem so close-out can finish
//! while adjudication continues). Both fence on the line's QUEUED state
//! and resolve the session membership in the same tx.

use sea_orm::DatabaseTransaction;

use super::digest as svc_digest;
use super::error::ReconError;
use super::rows;
use super::sessions;
use super::types::*;
use crate::finance::commands::uow::Invocation;
use crate::finance::workflow::types::NewWorkItem;
use crate::finance::workflow::workitem;

/// `recon.line.ignore` — the operator declares the line needs no book
/// fact (reason is mandatory; the disposition is auditable).
pub async fn ignore(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    spec: &IgnoreSpec,
) -> Result<serde_json::Value, ReconError> {
    if spec.reason.trim().is_empty() {
        return Err(ReconError::forbidden("ignore_reason_required"));
    }
    let session = sessions::require_open_session(tx, spec.session_id).await?;
    sessions::require_entity(&session, inv)?;
    let sl = rows::fetch_session_line(tx, spec.session_id, spec.bank_line_id)
        .await?
        .ok_or_else(|| {
            ReconError::forbidden(format!("line_not_in_session:{}", spec.bank_line_id))
        })?;
    if sl.resolution != LineResolution::Pending {
        return Err(ReconError::forbidden(format!(
            "line_already_resolved:{}",
            spec.bank_line_id
        )));
    }
    let line = rows::fetch_bank_line(tx, session.entity_id, spec.bank_line_id, true)
        .await?
        .ok_or_else(|| ReconError::not_found("bank_statement_lines", spec.bank_line_id))?;
    rows::resolve_bank_line(
        tx,
        session.entity_id,
        spec.bank_line_id,
        line.row_version,
        "IGNORED",
    )
    .await?;
    let (by_kind, by_id) = (
        inv.context.principal().kind_str().to_string(),
        inv.context.principal().id(),
    );
    rows::resolve_session_line(
        tx,
        spec.session_id,
        spec.bank_line_id,
        LineResolution::Pending,
        LineResolution::Ignored,
        None,
        None,
        None,
        Some(&spec.reason),
        inv.command_id,
    )
    .await?;
    rows::append_session_event(
        tx,
        spec.session_id,
        session.entity_id,
        SessionEventKind::LineIgnored,
        &serde_json::json!({
            "bank_line_id": spec.bank_line_id.to_string(),
            "reason": spec.reason,
        }),
        Some(inv.command_id),
        Some(&by_kind),
        Some(by_id),
    )
    .await?;
    let checkpoint = sessions::checkpoint(
        tx,
        spec.session_id,
        serde_json::json!({"ignored_line": spec.bank_line_id.to_string()}),
    )
    .await?;
    Ok(serde_json::json!({
        "bank_line_id": spec.bank_line_id.to_string(),
        "resolution": "IGNORED",
        "checkpoint": checkpoint,
    }))
}

/// `recon.line.park` — the line leaves the resolution gate via a
/// WorkItem (EXCLUDED): adjudication continues on the workflow surface
/// while the session's close-out is honest about the parked remainder.
pub async fn park(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    spec: &ParkSpec,
) -> Result<serde_json::Value, ReconError> {
    let session = sessions::require_open_session(tx, spec.session_id).await?;
    sessions::require_entity(&session, inv)?;
    let sl = rows::fetch_session_line(tx, spec.session_id, spec.bank_line_id)
        .await?
        .ok_or_else(|| {
            ReconError::forbidden(format!("line_not_in_session:{}", spec.bank_line_id))
        })?;
    if sl.resolution != LineResolution::Pending {
        return Err(ReconError::forbidden(format!(
            "line_already_resolved:{}",
            spec.bank_line_id
        )));
    }
    let line = rows::fetch_bank_line(tx, session.entity_id, spec.bank_line_id, true)
        .await?
        .ok_or_else(|| ReconError::not_found("bank_statement_lines", spec.bank_line_id))?;
    rows::resolve_bank_line(
        tx,
        session.entity_id,
        spec.bank_line_id,
        line.row_version,
        "EXCLUDED",
    )
    .await?;
    let (by_kind, by_id) = (
        inv.context.principal().kind_str().to_string(),
        inv.context.principal().id(),
    );
    let (item, _deduped) = workitem::create(
        tx,
        &inv.context,
        &NewWorkItem {
            item_type: "RECON_LINE_PARKED".to_string(),
            book_id: Some(session.book_id),
            source_kind: Some("bank.statement_line".to_string()),
            source_id: Some(spec.bank_line_id.to_string()),
            source_version: Some(line.row_version),
            title_key: "recon.line.parked".to_string(),
            safe_parameters: serde_json::json!({
                "bank_line_id": spec.bank_line_id.to_string(),
                "session_id": spec.session_id.to_string(),
                "amount": line.amount.to_string(),
                "direction": line.direction,
                "currency": line.currency,
                "booking_date": line.booking_date.to_string(),
            }),
            reason_code: Some(spec.reason.clone().unwrap_or_else(|| "parked".to_string())),
            priority: 30,
            due_at: None,
            queue: PARK_QUEUE.to_string(),
            available_actions: serde_json::json!(["recon.line.requeue", "recon.line.dismiss"]),
            blocked_reasons: serde_json::json!([]),
            evidence_refs: serde_json::json!([]),
            required: false,
            dedupe_key: svc_digest::parked_line_key(&spec.bank_line_id),
        },
    )
    .await?;
    rows::resolve_session_line(
        tx,
        spec.session_id,
        spec.bank_line_id,
        LineResolution::Pending,
        LineResolution::Parked,
        None,
        None,
        Some(item.work_item_id),
        spec.reason.as_deref(),
        inv.command_id,
    )
    .await?;
    rows::append_session_event(
        tx,
        spec.session_id,
        session.entity_id,
        SessionEventKind::LineParked,
        &serde_json::json!({
            "bank_line_id": spec.bank_line_id.to_string(),
            "work_item_id": item.work_item_id.to_string(),
            "reason": spec.reason,
        }),
        Some(inv.command_id),
        Some(&by_kind),
        Some(by_id),
    )
    .await?;
    let checkpoint = sessions::checkpoint(
        tx,
        spec.session_id,
        serde_json::json!({"parked_line": spec.bank_line_id.to_string()}),
    )
    .await?;
    Ok(serde_json::json!({
        "bank_line_id": spec.bank_line_id.to_string(),
        "resolution": "PARKED",
        "work_item_id": item.work_item_id.to_string(),
        "checkpoint": checkpoint,
    }))
}
