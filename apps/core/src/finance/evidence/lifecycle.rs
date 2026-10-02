//! Lifecycle ops on evidence objects (§9.5) — legal hold and the redaction
//! tombstone, the only mutable columns on an otherwise write-once row.
//! Both bump `row_version` under optimistic-concurrency control; deletion
//! is not an API (audit-trail preservation).

use sea_orm::{ConnectionTrait, DatabaseBackend, DatabaseTransaction, Statement};
use uuid::Uuid;

use super::error::EvidenceError;
use super::objects;
use super::types::{
    DeletionEligibility, EvidenceObject, RedactInput, RetentionClass, SetHoldInput,
};
use crate::finance::authorization::ResolvedExecutionContext;

/// Toggle the legal-hold flag. Held objects refuse redaction and are never
/// minimization-eligible.
pub async fn set_legal_hold(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    input: &SetHoldInput,
) -> Result<EvidenceObject, EvidenceError> {
    let object = objects::fetch_in_scope(tx, ctx, input.evidence_id).await?;
    let updated = tx
        .execute(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "UPDATE evidence_objects SET legal_hold = $2, row_version = row_version + 1 \
             WHERE evidence_id = $1 AND row_version = $3",
            [
                object.evidence_id.into(),
                input.legal_hold.into(),
                input.expected_version.into(),
            ],
        ))
        .await?;
    if updated.rows_affected() == 0 {
        return Err(EvidenceError::version_conflict(
            "evidence_object",
            input.evidence_id,
        ));
    }
    objects::fetch_in_scope(tx, ctx, input.evidence_id).await
}

/// Apply the redaction tombstone (§9.5) — one-way: once set it cannot be
/// cleared (trigger-enforced). Held objects refuse; already-redacted rows
/// reject explicitly rather than silently succeeding.
pub async fn redact(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    input: &RedactInput,
) -> Result<EvidenceObject, EvidenceError> {
    if input.reason.is_empty() || input.reason.len() > 256 {
        return Err(EvidenceError::forbidden("redaction_reason_bounds"));
    }
    let object = objects::fetch_in_scope(tx, ctx, input.evidence_id).await?;
    if object.row_version != input.expected_version {
        return Err(EvidenceError::version_conflict(
            "evidence_object",
            input.evidence_id,
        ));
    }
    if object.legal_hold {
        return Err(EvidenceError::forbidden("evidence_under_legal_hold"));
    }
    if object.is_redacted() {
        return Err(EvidenceError::forbidden("evidence_already_redacted"));
    }
    let updated = tx
        .execute(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "UPDATE evidence_objects SET redacted_at = NOW(), redaction_reason = $2, \
             row_version = row_version + 1 \
             WHERE evidence_id = $1 AND row_version = $3",
            [
                object.evidence_id.into(),
                input.reason.clone().into(),
                input.expected_version.into(),
            ],
        ))
        .await?;
    if updated.rows_affected() == 0 {
        return Err(EvidenceError::version_conflict(
            "evidence_object",
            input.evidence_id,
        ));
    }
    objects::fetch_in_scope(tx, ctx, input.evidence_id).await
}

/// §9.5 deletion posture — a TRANSIENT, unheld, unlinked object is eligible
/// for byte minimization; everything else is retained. Redacted objects are
/// already minimized (the tombstone applied); the row itself is never
/// deleted.
pub async fn deletion_eligibility(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    evidence_id: Uuid,
) -> Result<DeletionEligibility, EvidenceError> {
    let object = objects::fetch_in_scope(tx, ctx, evidence_id).await?;
    evaluate(tx, &object).await
}

async fn evaluate(
    tx: &DatabaseTransaction,
    object: &EvidenceObject,
) -> Result<DeletionEligibility, EvidenceError> {
    if object.legal_hold {
        return Ok(DeletionEligibility {
            eligible: false,
            disposition: "legal_hold".to_string(),
        });
    }
    if object.retention_class != RetentionClass::Transient {
        return Ok(DeletionEligibility {
            eligible: false,
            disposition: format!("retention_class:{}", object.retention_class.as_str()),
        });
    }
    let linked: i64 = tx
        .query_one(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "SELECT COUNT(*)::bigint AS n FROM evidence_links \
             WHERE evidence_id = $1 OR (target_kind = 'EVIDENCE_OBJECT' AND target_id = $1)",
            [object.evidence_id.into()],
        ))
        .await?
        .and_then(|r| r.try_get::<i64>("", "n").ok())
        .unwrap_or(0);
    if linked > 0 {
        return Ok(DeletionEligibility {
            eligible: false,
            disposition: "linked_edges".to_string(),
        });
    }
    Ok(DeletionEligibility {
        eligible: true,
        disposition: if object.is_redacted() {
            "already_minimized".to_string()
        } else {
            "transient_unlinked".to_string()
        },
    })
}
