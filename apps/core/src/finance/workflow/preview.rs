//! Action previews — §17.3. A preview materializes the exact plan a
//! command would execute (resolved context, intended effects, policy
//! decision, eligibility, validity window) WITHOUT committing the domain
//! write, and is itself an evidence-citeable artifact.
//!
//! Binding contract:
//! - the preview binds the *authority snapshot* it was created under:
//!   `(membership_id, authorization_version)` — a different principal or a
//!   post-revocation authority never reuses it;
//! - `bound_digest` is the intended command's payload digest — a command
//!   with different material never consumes the preview;
//! - `target.expected_version` pins the entity state the plan was built
//!   against; a moved version marks the preview STALE;
//! - the active `policy_revision` at materialize time is bound — a new
//!   active policy revision marks it STALE;
//! - `expires_at` bounds the window; expiry marks the preview EXPIRED;
//! - `EXECUTED` is written inside the consuming command's UoW — the
//!   preview consumption and the command's effects commit atomically.
//!
//! `verify_fresh` writes the STALE/EXPIRED mark in-tx and returns the
//! stale error — the consuming command then records a DENIED outcome so
//! the mark and the denial commit together.

use sea_orm::{ConnectionTrait, DatabaseTransaction};
use uuid::Uuid;

use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::Invocation;
use crate::finance::evidence::objects;
use crate::finance::evidence::types as ev;

use super::digest;
use super::error::WorkflowError;
use super::policy;
use super::rowutil::{opt_json, opt_str, opt_uuid, req_str, req_uuid, stmt, ts};
use super::types::{
    ActionPreviewRow, NewPreview, ObservedFacts, PolicyEffect, PolicyInput, PreviewStatus,
    MAX_JSON_BYTES, MAX_NAME_LEN,
};

const COLUMNS: &str = "preview_id::text AS preview_id, entity_id::text AS entity_id, \
     book_id::text AS book_id, attempt_no, principal::text AS principal, \
     principal_id::text AS principal_id, membership_id::text AS membership_id, \
     authorization_version, command_type, contract_version, bound_digest, \
     target::text AS target, policy_set_id::text AS policy_set_id, policy_revision, \
     policy_decision_id::text AS policy_decision_id, policy_outcome::text AS policy_outcome, \
     plan::text AS plan, intended_effects::text AS intended_effects, \
     evidence_refs::text AS evidence_refs, status::text AS status, expires_at, \
     executed_command_id::text AS executed_command_id, staleness_reason, \
     evidence_id::text AS evidence_id, created_at, updated_at, row_version";

fn decode(row: &sea_orm::QueryResult) -> Result<ActionPreviewRow, WorkflowError> {
    let i32_col = |col: &str| -> Result<Option<i32>, WorkflowError> {
        row.try_get::<Option<i32>>("", col)
            .map_err(WorkflowError::storage)
    };
    Ok(ActionPreviewRow {
        preview_id: req_uuid(opt_str(row, "preview_id")?, "preview_id")?,
        entity_id: req_uuid(opt_str(row, "entity_id")?, "entity_id")?,
        book_id: opt_uuid(opt_str(row, "book_id")?, "book_id")?,
        attempt_no: i32_col("attempt_no")?.unwrap_or(1),
        principal: opt_json(opt_str(row, "principal")?).unwrap_or(serde_json::Value::Null),
        principal_id: req_uuid(opt_str(row, "principal_id")?, "principal_id")?,
        membership_id: req_uuid(opt_str(row, "membership_id")?, "membership_id")?,
        authorization_version: i32_col("authorization_version")?.unwrap_or(0),
        command_type: req_str(row, "command_type")?,
        contract_version: i32_col("contract_version")?.unwrap_or(1),
        bound_digest: req_str(row, "bound_digest")?,
        target: opt_json(opt_str(row, "target")?).unwrap_or(serde_json::Value::Null),
        policy_set_id: opt_uuid(opt_str(row, "policy_set_id")?, "policy_set_id")?,
        policy_revision: opt_str(row, "policy_revision")?,
        policy_decision_id: opt_uuid(opt_str(row, "policy_decision_id")?, "policy_decision_id")?,
        policy_outcome: opt_str(row, "policy_outcome")?
            .map(|s| PolicyEffect::parse(&s))
            .and_then(|o| o),
        plan: opt_json(opt_str(row, "plan")?).unwrap_or(serde_json::Value::Null),
        intended_effects: opt_json(opt_str(row, "intended_effects")?)
            .unwrap_or(serde_json::Value::Null),
        evidence_refs: opt_json(opt_str(row, "evidence_refs")?).unwrap_or(serde_json::Value::Null),
        status: PreviewStatus::parse(&req_str(row, "status")?)
            .ok_or_else(|| WorkflowError::dependency("preview_status_decode"))?,
        expires_at: ts(row, "expires_at"),
        executed_command_id: opt_uuid(opt_str(row, "executed_command_id")?, "executed_command_id")?,
        staleness_reason: opt_str(row, "staleness_reason")?,
        evidence_id: opt_uuid(opt_str(row, "evidence_id")?, "evidence_id")?,
        created_at: ts(row, "created_at"),
        updated_at: ts(row, "updated_at"),
        row_version: row
            .try_get::<Option<i64>>("", "row_version")
            .map_err(WorkflowError::storage)?
            .unwrap_or(1),
    })
}

fn check_token(s: &str, what: &str, max: usize) -> Result<String, WorkflowError> {
    let trimmed = s.trim();
    if trimmed.is_empty() || trimmed.len() > max {
        return Err(WorkflowError::forbidden(format!("{what}_invalid")));
    }
    Ok(trimmed.to_string())
}

fn json_bound(v: &serde_json::Value, what: &str) -> Result<String, WorkflowError> {
    let s = v.to_string();
    if s.len() > MAX_JSON_BYTES {
        return Err(WorkflowError::forbidden(format!("{what}_bound")));
    }
    Ok(s)
}

pub async fn get(
    tx: &DatabaseTransaction,
    preview_id: &Uuid,
) -> Result<Option<ActionPreviewRow>, WorkflowError> {
    let row = tx
        .query_one(stmt(
            &format!("SELECT {COLUMNS} FROM action_previews WHERE preview_id = $1::uuid"),
            vec![preview_id.to_string().into()],
        ))
        .await?;
    row.map(|r| decode(&r)).transpose()
}

pub async fn list(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    status: Option<PreviewStatus>,
    limit: i64,
) -> Result<Vec<ActionPreviewRow>, WorkflowError> {
    let mut sql = format!("SELECT {COLUMNS} FROM action_previews WHERE entity_id = $1::uuid");
    let mut params: Vec<sea_orm::Value> = vec![entity_id.to_string().into()];
    if let Some(s) = status {
        params.push(s.as_str().into());
        sql.push_str(&format!(" AND status = ${}", params.len()));
    }
    params.push(limit.clamp(1, 200).into());
    sql.push_str(&format!(
        " ORDER BY created_at DESC, preview_id LIMIT ${}",
        params.len()
    ));
    let rows = tx.query_all(stmt(&sql, params)).await?;
    rows.iter().map(decode).collect()
}

// ---------------------------------------------------------------------------
// Materialize — the read that writes the artifact
// ---------------------------------------------------------------------------

/// Materialize a preview. The dedupe key is the authority-bound material —
/// `(entity, membership, command_type, bound_digest, authorization_version)`
/// — and the latest attempt for that key. A still-VALID prior preview
/// dedupes onto itself; a spent/stale one yields the next `attempt_no`.
///
/// The policy decision is recorded in the same tx — the preview's plan
/// cites `policy_decision_id`/`policy_revision` so a reviewer sees exactly
/// which rule set evaluated the intent.
pub async fn materialize(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    input: &NewPreview,
) -> Result<(ActionPreviewRow, bool), WorkflowError> {
    let command_type = check_token(&input.command_type, "command_type", MAX_NAME_LEN)?;
    let set_name = check_token(&input.policy_set_name, "policy_set_name", MAX_NAME_LEN)?;
    if input.bound_digest.trim().len() != 64 {
        return Err(WorkflowError::forbidden("bound_digest_invalid"));
    }

    // Attempt allocation — the live preview under this key dedupes; a
    // spent one bumps the attempt so the new artifact is a distinct
    // deterministic identity.
    let attempt_no: i32 = {
        let row = tx
            .query_one(stmt(
                "SELECT COALESCE(MAX(attempt_no), 0)::text AS max_a FROM action_previews \
                 WHERE entity_id = $1::uuid AND membership_id = $2::uuid \
                 AND command_type = $3 AND bound_digest = $4 \
                 AND authorization_version = $5",
                vec![
                    ctx.entity_id().to_string().into(),
                    ctx.membership_id().to_string().into(),
                    command_type.clone().into(),
                    input.bound_digest.clone().into(),
                    ctx.authorization_version().into(),
                ],
            ))
            .await?
            .ok_or_else(|| WorkflowError::dependency("attempt_count"))?;
        let max: i32 = req_str(&row, "max_a")?
            .parse()
            .map_err(|_| WorkflowError::dependency("attempt_decode"))?;
        // Reuse the live VALID preview; next attempt otherwise.
        let latest_status: Option<String> = if max > 0 {
            let r = tx
                .query_one(stmt(
                    "SELECT status::text AS st FROM action_previews \
                     WHERE entity_id = $1::uuid AND membership_id = $2::uuid \
                     AND command_type = $3 AND bound_digest = $4 \
                     AND authorization_version = $5 AND attempt_no = $6",
                    vec![
                        ctx.entity_id().to_string().into(),
                        ctx.membership_id().to_string().into(),
                        command_type.clone().into(),
                        input.bound_digest.clone().into(),
                        ctx.authorization_version().into(),
                        max.into(),
                    ],
                ))
                .await?;
            match r {
                Some(rr) => Some(req_str(&rr, "st")?),
                None => None,
            }
        } else {
            None
        };
        match latest_status.as_deref() {
            Some("VALID") => max,
            _ => max + 1,
        }
    };
    let preview_id = digest::preview_identity(
        &ctx.entity_id(),
        &ctx.membership_id(),
        &command_type,
        &input.bound_digest,
        ctx.authorization_version(),
        attempt_no,
    );
    if let Some(existing) = get(tx, &preview_id).await? {
        if existing.status == PreviewStatus::Valid {
            return Ok((existing, true));
        }
        return Err(WorkflowError::idempotency_conflict(
            "action_previews",
            preview_id,
        ));
    }

    // Policy evaluation — recorded in the same tx so the preview cites a
    // durable decision. `policy.evaluate_and_record` dedupes the decision
    // on its canonical input hash.
    let policy_input = PolicyInput {
        command_type: command_type.clone(),
        contract_version: input.contract_version,
        book_id: input.book_id,
        target: input.target.clone(),
        payload_digest: input.bound_digest.clone(),
        facts: input.policy_facts.clone(),
    };
    let (decision, verdict) =
        policy::evaluate_and_record_defaulting(tx, ctx, &set_name, &policy_input, None).await?;
    let set = policy::active_set(tx, ctx.entity_id(), &set_name).await?;
    let policy_revision = set.as_ref().map(policy::revision_token);

    let expires_at = chrono::Utc::now()
        + chrono::Duration::seconds(
            input
                .ttl_secs
                .unwrap_or(super::types::DEFAULT_PREVIEW_TTL_SECS),
        );

    // The materialized plan — resolved context, policy, effects, validity.
    let plan = serde_json::json!({
        "resolved": {
            "entity_id": ctx.entity_id().to_string(),
            "book_id": input.book_id.map(|b| b.to_string()),
            "principal": {
                "kind": ctx.principal().kind_str(),
                "id": ctx.principal().id().to_string(),
            },
            "membership_id": ctx.membership_id().to_string(),
            "authorization_version": ctx.authorization_version(),
            "scopes": ctx.scopes(),
            "capabilities": ctx.capabilities(),
            "channel": ctx.channel().as_str(),
        },
        "intent": {
            "command_type": command_type,
            "contract_version": input.contract_version,
            "bound_digest": input.bound_digest,
            "target": input.target,
        },
        "policy": {
            "decision_id": decision.decision_id.to_string(),
            "set": set.as_ref().map(|s| s.name.clone()),
            "revision": policy_revision,
            "outcome": verdict.outcome.as_str(),
            "requires_approval": verdict.outcome == PolicyEffect::RequireApproval,
            "approval_requirements": verdict.approval_requirements,
            "unknowns": verdict.unknowns,
        },
        "intended_effects": input.intended_effects,
        "evidence_refs": input.evidence_refs,
        "validity": {
            "expires_at": expires_at.to_rfc3339(),
            "target": input.target,
            "authorization_version": ctx.authorization_version(),
        },
        "extra": input.plan_extra,
    });

    // The preview is itself an evidence-citeable artifact.
    let evidence = objects::record(
        tx,
        ctx,
        &ev::RecordDocumentInput {
            document_type: "ACTION_PREVIEW".to_string(),
            origin_channel: ev::OriginChannel::Api,
            received_at: None,
            retention_class: ev::RetentionClass::Accounting,
            book_id: input.book_id,
            source_media_object_id: None,
            source_bucket: "workflow".to_string(),
            source_object_key: format!("previews/{preview_id}"),
            checksum_sha256: digest::content_digest(&plan),
            encryption_status: ev::EncryptionStatus::Unknown,
            detail: plan.clone(),
            size_bytes: Some(plan.to_string().len() as i64),
            version_media_object_id: None,
        },
    )
    .await?;
    let evidence_id = evidence.object.evidence_id;

    let principal = serde_json::json!({
        "kind": ctx.principal().kind_str(),
        "id": ctx.principal().id().to_string(),
    });
    let row = tx
        .query_one(stmt(
            &format!(
                "INSERT INTO action_previews (preview_id, entity_id, book_id, attempt_no, \
                 principal, principal_id, membership_id, authorization_version, command_type, \
                 contract_version, bound_digest, target, policy_set_id, policy_revision, \
                 policy_decision_id, policy_outcome, plan, intended_effects, evidence_refs, \
                 status, expires_at, evidence_id) \
                 VALUES ($1::uuid,$2::uuid,$3::uuid,$4,$5::jsonb,$6::uuid,$7::uuid,$8,$9,$10, \
                 $11,$12::jsonb,$13::uuid,$14,$15::uuid,$16::policy_effect,$17::jsonb,$18::jsonb,$19::jsonb, \
                 'VALID',$20::timestamptz,$21::uuid) \
                 ON CONFLICT (preview_id) DO NOTHING \
                 RETURNING {COLUMNS}"
            ),
            vec![
                preview_id.to_string().into(),
                ctx.entity_id().to_string().into(),
                input.book_id.map(|b| b.to_string()).into(),
                attempt_no.into(),
                json_bound(&principal, "principal")?.into(),
                ctx.principal().id().to_string().into(),
                ctx.membership_id().to_string().into(),
                ctx.authorization_version().into(),
                command_type.into(),
                input.contract_version.into(),
                input.bound_digest.clone().into(),
                input
                    .target
                    .as_ref()
                    .map(|t| json_bound(t, "target"))
                    .transpose()?
                    .into(),
                set.map(|s| s.policy_set_id.to_string()).into(),
                policy_revision.clone().into(),
                decision.decision_id.to_string().into(),
                verdict.outcome.as_str().into(),
                json_bound(&plan, "plan")?.into(),
                json_bound(&input.intended_effects, "intended_effects")?.into(),
                json_bound(&input.evidence_refs, "evidence_refs")?.into(),
                expires_at.to_rfc3339().into(),
                evidence_id.to_string().into(),
            ],
        ))
        .await?;
    match row {
        Some(r) => Ok((decode(&r)?, false)),
        None => Ok((
            get(tx, &preview_id)
                .await?
                .ok_or_else(|| WorkflowError::dependency("preview_fetch"))?,
            true,
        )),
    }
}

// ---------------------------------------------------------------------------
// Verify + consume — the staleness gate at execution
// ---------------------------------------------------------------------------

/// Revalidate a preview inside the consuming command's UoW. Stale classes
/// mark the row in-tx (`STALE`/`EXPIRED`) and return the error — the
/// caller records the DENIED outcome so the mark and the denial commit
/// together. Fail-closed (`FORBIDDEN`) on principal/digest/scope mismatch.
/// Success stamps `EXECUTED` + `executed_command_id` atomically.
pub async fn verify_fresh(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    preview_id: &Uuid,
    bound_digest: &str,
    observed: &ObservedFacts,
) -> Result<ActionPreviewRow, WorkflowError> {
    let row = tx
        .query_one(stmt(
            &format!(
                "SELECT {COLUMNS} FROM action_previews WHERE preview_id = $1::uuid FOR UPDATE"
            ),
            vec![preview_id.to_string().into()],
        ))
        .await?
        .ok_or_else(|| WorkflowError::forbidden("preview_ref_invalid"))?;
    let preview = decode(&row)?;

    // Authority snapshot — a different principal or membership never
    // consumes the preview.
    if preview.entity_id != ctx.entity_id()
        || preview.principal_id != ctx.principal().id()
        || preview.membership_id != ctx.membership_id()
        || preview.book_id != ctx.book_id()
    {
        return Err(WorkflowError::forbidden("preview_principal_mismatch"));
    }
    if preview.bound_digest != bound_digest {
        return Err(WorkflowError::forbidden("preview_digest_mismatch"));
    }

    match preview.status {
        PreviewStatus::Executed => {
            // Re-claiming under the same command is idempotent (replay);
            // any other command consuming it is a second execution.
            if preview.executed_command_id == Some(inv.command_id) {
                return Ok(preview);
            }
            return Err(WorkflowError::approval_stale("preview_executed"));
        }
        PreviewStatus::Stale => return Err(WorkflowError::approval_stale("preview_stale")),
        PreviewStatus::Expired => return Err(WorkflowError::approval_stale("preview_expired")),
        PreviewStatus::Valid => {}
    }

    // TTL expiry.
    if preview
        .expires_at
        .map(|e| e <= chrono::Utc::now())
        .unwrap_or(false)
    {
        mark_stale(tx, &preview, PreviewStatus::Expired, "preview_expired").await?;
        return Err(WorkflowError::approval_stale("preview_expired"));
    }
    // Authority moved — the resolved context the plan was built on is gone.
    if preview.authorization_version != ctx.authorization_version() {
        mark_stale(
            tx,
            &preview,
            PreviewStatus::Stale,
            "authorization_version_moved",
        )
        .await?;
        return Err(WorkflowError::approval_stale("authorization_version_moved"));
    }
    // Policy revision moved — the recorded decision no longer reflects
    // the active rule set for the bound set name.
    if let Some(bound_rev) = &preview.policy_revision {
        let set_name = bound_rev
            .split_once('@')
            .map(|(n, _)| n)
            .unwrap_or_default();
        let current = policy::active_set(tx, ctx.entity_id(), set_name)
            .await?
            .as_ref()
            .map(policy::revision_token);
        if current.as_deref() != Some(bound_rev.as_str()) {
            mark_stale(tx, &preview, PreviewStatus::Stale, "policy_revision_moved").await?;
            return Err(WorkflowError::approval_stale("policy_revision_moved"));
        }
    }
    // Entity state moved — the pinned target version drifted.
    let bound_version = preview
        .target
        .get("expected_version")
        .and_then(|v| v.as_i64());
    if let (Some(bound), Some(observed_v)) = (bound_version, observed.source_version) {
        if bound != observed_v {
            mark_stale(tx, &preview, PreviewStatus::Stale, "source_version_moved").await?;
            return Err(WorkflowError::approval_stale("source_version_moved"));
        }
    }
    if let (Some(bound), Some(observed_r)) = (
        preview
            .target
            .get("beneficiary_revision")
            .and_then(|v| v.as_i64()),
        observed.beneficiary_revision,
    ) {
        if bound != observed_r {
            mark_stale(tx, &preview, PreviewStatus::Stale, "beneficiary_moved").await?;
            return Err(WorkflowError::approval_stale("beneficiary_moved"));
        }
    }

    // Consume — the preview and the command's effects commit together.
    let row = tx
        .query_one(stmt(
            &format!(
                "UPDATE action_previews SET status = 'EXECUTED', \
                 executed_command_id = $2::uuid, updated_at = NOW(), \
                 row_version = row_version + 1 \
                 WHERE preview_id = $1::uuid AND status = 'VALID' \
                 RETURNING {COLUMNS}"
            ),
            vec![
                preview_id.to_string().into(),
                inv.command_id.to_string().into(),
            ],
        ))
        .await?
        .ok_or_else(|| WorkflowError::version_conflict("action_previews", preview_id))?;
    decode(&row)
}

async fn mark_stale(
    tx: &DatabaseTransaction,
    preview: &ActionPreviewRow,
    status: PreviewStatus,
    reason: &str,
) -> Result<(), WorkflowError> {
    tx.execute(stmt(
        "UPDATE action_previews SET status = $2::action_preview_status, staleness_reason = $3, updated_at = NOW(), \
         row_version = row_version + 1 WHERE preview_id = $1::uuid AND status = 'VALID'",
        vec![
            preview.preview_id.to_string().into(),
            status.as_str().into(),
            reason.into(),
        ],
    ))
    .await?;
    Ok(())
}

/// The lazy expiry sweep — mirrors `approval::expire_overdue`.
pub async fn expire_overdue(tx: &DatabaseTransaction) -> Result<i64, WorkflowError> {
    let result = tx
        .execute(stmt(
            "UPDATE action_previews SET status = 'EXPIRED', staleness_reason = 'preview_expired', \
             updated_at = NOW(), row_version = row_version + 1 \
             WHERE status = 'VALID' AND expires_at <= NOW()",
            vec![],
        ))
        .await?;
    Ok(result.rows_affected() as i64)
}
