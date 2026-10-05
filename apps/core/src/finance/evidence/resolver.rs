//! Safe context references (§9.8) — resolve a `(kind, id)` pair into a
//! compact, scope-checked `ResolvedContextRef` a caller can safely cite
//! (copilot extraction queries, attachments, N-way merges).
//!
//! Resolution never crosses the caller's scope: out-of-scope and missing
//! both answer `RESOURCE_NOT_FOUND`, and a redacted object resolves with
//! facts but NO retrieval handle — the audit trail keeps the row, the bytes
//! stay withheld.

use sea_orm::{ConnectionTrait, DatabaseBackend, DatabaseTransaction, Statement};
use uuid::Uuid;

use super::error::EvidenceError;
use super::objects;
use super::refs;
use super::types::{ResolvedContextRef, TargetKind};
use crate::finance::authorization::ResolvedExecutionContext;

/// A reference to resolve — `(kind, id)` plus the locators non-uuid
/// addressing needs.
#[derive(Debug, Clone)]
pub struct ContextRef {
    pub kind: TargetKind,
    pub id: Uuid,
    /// Required to resolve a `CommandEffect` (its row key is
    /// `(command_id, ordinal)`).
    pub effect_index: Option<i32>,
    /// Evidence pinning: `"latest"` (default), a `"v{n}"` label, or a
    /// version uuid.
    pub version_locator: Option<String>,
}

/// Resolve one reference. `include_snapshot` embeds a deeper fact set for
/// citation-in-answer use (§9.8) — still scope-checked, still no bytes.
pub async fn resolve(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    reference: &ContextRef,
    include_snapshot: bool,
) -> Result<ResolvedContextRef, EvidenceError> {
    refs::assert_target_in_scope(
        tx,
        ctx,
        reference.kind,
        reference.id,
        reference.effect_index,
    )
    .await?;
    match reference.kind {
        TargetKind::CommandReceipt => resolve_receipt(tx, reference.id).await,
        TargetKind::CommandEffect => {
            let index = reference
                .effect_index
                .ok_or_else(|| EvidenceError::forbidden("effect_index_required"))?;
            resolve_effect(tx, reference.id, index).await
        }
        TargetKind::JournalEntry => resolve_journal(tx, reference.id).await,
        TargetKind::MediaObject => resolve_media(tx, reference.id).await,
        TargetKind::EvidenceObject => resolve_evidence(tx, ctx, reference, include_snapshot).await,
    }
}

/// Order-preserving batch resolution — each element carries its own
/// outcome so one bad ref does not sink the merge (§9.8).
pub async fn resolve_many(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    refs: &[ContextRef],
    include_snapshot: bool,
) -> Vec<Result<ResolvedContextRef, EvidenceError>> {
    let mut out = Vec::with_capacity(refs.len());
    for r in refs {
        out.push(resolve(tx, ctx, r, include_snapshot).await);
    }
    out
}

fn citation(prefix: &str, id: Uuid) -> String {
    format!("{prefix}:{:.8}", id)
}

async fn resolve_receipt(
    tx: &DatabaseTransaction,
    command_id: Uuid,
) -> Result<ResolvedContextRef, EvidenceError> {
    let row = tx
        .query_one(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "SELECT operation, state::text AS state, business_ids, \
             completed_at::text AS completed_at \
             FROM command_receipts WHERE command_id = $1",
            [command_id.into()],
        ))
        .await?
        .ok_or_else(|| EvidenceError::not_found("command_receipt", command_id))?;
    let operation: String = row.try_get("", "operation")?;
    let state: String = row.try_get("", "state")?;
    let business_ids: serde_json::Value = row.try_get("", "business_ids")?;
    let completed_at: Option<String> = row.try_get("", "completed_at")?;
    Ok(ResolvedContextRef {
        kind: TargetKind::CommandReceipt,
        id: command_id,
        citation: citation("cmd", command_id),
        facts: serde_json::json!({
            "operation": operation,
            "state": state,
            "business_ids": business_ids,
            "completed_at": completed_at,
        }),
        version_label: None,
        retrieval_handle: None,
    })
}

async fn resolve_effect(
    tx: &DatabaseTransaction,
    command_id: Uuid,
    ordinal: i32,
) -> Result<ResolvedContextRef, EvidenceError> {
    let row = tx
        .query_one(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "SELECT effect_kind, effect_key, outcome::text AS outcome, result_ref \
             FROM command_effects WHERE command_id = $1 AND ordinal = $2",
            [command_id.into(), ordinal.into()],
        ))
        .await?
        .ok_or_else(|| EvidenceError::not_found("command_effect", command_id))?;
    let effect_kind: String = row.try_get("", "effect_kind")?;
    let effect_key: String = row.try_get("", "effect_key")?;
    let outcome: String = row.try_get("", "outcome")?;
    let result_ref: Option<String> = row.try_get("", "result_ref")?;
    Ok(ResolvedContextRef {
        kind: TargetKind::CommandEffect,
        id: command_id,
        citation: format!("fx:{}#{ordinal}", citation("cmd", command_id)),
        facts: serde_json::json!({
            "effect_kind": effect_kind,
            "effect_key": effect_key,
            "ordinal": ordinal,
            "outcome": outcome,
            "result_ref": result_ref,
        }),
        version_label: None,
        retrieval_handle: None,
    })
}

async fn resolve_journal(
    tx: &DatabaseTransaction,
    journal_id: Uuid,
) -> Result<ResolvedContextRef, EvidenceError> {
    let row = tx
        .query_one(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "SELECT event_type, data, created_at::text AS created_at \
             FROM events WHERE aggregate_type = 'LEDGER' AND aggregate_id = $1 \
             ORDER BY version DESC LIMIT 1",
            [journal_id.into()],
        ))
        .await?;
    let (event_type, data, created_at) = match row {
        Some(r) => (
            r.try_get::<String>("", "event_type")?,
            r.try_get::<serde_json::Value>("", "data")?,
            r.try_get::<Option<String>>("", "created_at")?,
        ),
        None => (String::new(), serde_json::Value::Null, None),
    };
    // Journal ids are disjoint across the retired projection table and
    // canonical `book_journal_lines` — summing covers both eras.
    let lines: i64 = tx
        .query_one(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "SELECT (SELECT COUNT(*)::bigint FROM projected_ledger_entries \
             WHERE journal_entry_id = $1) + \
             (SELECT COUNT(*)::bigint FROM book_journal_lines \
             WHERE journal_id = $1) AS n",
            [journal_id.into()],
        ))
        .await?
        .and_then(|r| r.try_get::<i64>("", "n").ok())
        .unwrap_or(0);
    Ok(ResolvedContextRef {
        kind: TargetKind::JournalEntry,
        id: journal_id,
        citation: citation("je", journal_id),
        facts: serde_json::json!({
            "event_type": event_type,
            "line_count": lines,
            "description": data.get("description").cloned().unwrap_or(serde_json::Value::Null),
            "last_event_at": created_at,
        }),
        version_label: None,
        retrieval_handle: None,
    })
}

async fn resolve_media(
    tx: &DatabaseTransaction,
    media_id: Uuid,
) -> Result<ResolvedContextRef, EvidenceError> {
    let row = tx
        .query_one(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "SELECT bucket, object_key, content_type, size_bytes, original_filename \
             FROM media_objects WHERE id = $1",
            [media_id.into()],
        ))
        .await?
        .ok_or_else(|| EvidenceError::not_found("media_object", media_id))?;
    let bucket: String = row.try_get("", "bucket")?;
    let key: String = row.try_get("", "object_key")?;
    let content_type: String = row.try_get("", "content_type")?;
    let size_bytes: i64 = row.try_get("", "size_bytes")?;
    let original_filename: Option<String> = row.try_get("", "original_filename")?;
    Ok(ResolvedContextRef {
        kind: TargetKind::MediaObject,
        id: media_id,
        citation: citation("media", media_id),
        facts: serde_json::json!({
            "content_type": content_type,
            "size_bytes": size_bytes,
            "original_filename": original_filename,
        }),
        version_label: None,
        retrieval_handle: Some(format!("media:{bucket}/{key}")),
    })
}

async fn resolve_evidence(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    reference: &ContextRef,
    include_snapshot: bool,
) -> Result<ResolvedContextRef, EvidenceError> {
    let object = objects::fetch_in_scope(tx, ctx, reference.id).await?;
    // Version pinning: explicit "v{n}", a version uuid, or latest.
    let version = match reference.version_locator.as_deref() {
        None | Some("latest") => super::versions::latest(tx, object.evidence_id).await?,
        Some(label) if label.starts_with('v') => {
            let no: i32 = label[1..]
                .parse()
                .map_err(|_| EvidenceError::forbidden("version_locator_grammar"))?;
            tx.query_one(Statement::from_sql_and_values(
                DatabaseBackend::Postgres,
                format!(
                    "SELECT {} FROM evidence_versions \
                     WHERE evidence_id = $1 AND version_no = $2",
                    super::versions::VERSION_COLS
                ),
                [object.evidence_id.into(), no.into()],
            ))
            .await?
            .map(|r| super::versions::version_from(&r))
            .transpose()?
        }
        Some(raw) => {
            let vid: Uuid = raw
                .parse()
                .map_err(|_| EvidenceError::forbidden("version_locator_grammar"))?;
            tx.query_one(Statement::from_sql_and_values(
                DatabaseBackend::Postgres,
                format!(
                    "SELECT {} FROM evidence_versions \
                     WHERE evidence_id = $1 AND version_id = $2",
                    super::versions::VERSION_COLS
                ),
                [object.evidence_id.into(), vid.into()],
            ))
            .await?
            .map(|r| super::versions::version_from(&r))
            .transpose()?
        }
    }
    .ok_or_else(|| EvidenceError::not_found("evidence_version", reference.id))?;

    let mut facts = serde_json::json!({
        "document_type": object.document_type,
        "origin_channel": object.origin_channel.as_str(),
        "retention_class": object.retention_class.as_str(),
        "received_at": object.received_at,
        "latest_version_no": version.version_no,
        "redacted": object.is_redacted(),
        "legal_hold": object.legal_hold,
        "scan_status": object.scan_status.as_str(),
    });
    if include_snapshot {
        // Snapshot mode adds the pointer material a citation carries —
        // still no bytes, and redaction still withholds the handle.
        facts["checksum_sha256"] = serde_json::json!(object.checksum_sha256);
        facts["detail"] = object.detail.clone();
        if let Some(reason) = &object.redaction_reason {
            facts["redaction_reason"] = serde_json::json!(reason);
        }
    }
    let retrieval_handle = if object.is_redacted() {
        None
    } else {
        Some(format!(
            "media:{}/{}",
            object.source_bucket, object.source_object_key
        ))
    };
    Ok(ResolvedContextRef {
        kind: TargetKind::EvidenceObject,
        id: object.evidence_id,
        citation: citation("evd", object.evidence_id),
        facts,
        version_label: Some(format!("v{}", version.version_no)),
        retrieval_handle,
    })
}
