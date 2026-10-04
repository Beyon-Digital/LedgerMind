//! Activation gates — `extensions.packs.activate` / `.suspend` handler
//! logic. Activation is a REVIEWED event: every gate failure is recorded
//! as a terminal DENIED receipt (the denial itself is auditable), and a
//! passing activation persists reviewer principal + version + evidence
//! onto the pack row and the append-only event log.

use sea_orm::DatabaseTransaction;
use uuid::Uuid;

use super::error::ExtensionError;
use super::rows;
use super::types::*;

/// What an activation decision looks like inside the handler — either
/// the pack activated or it was denied (recorded, terminal).
pub enum ActivationDecision {
    Activated {
        activation_id: Uuid,
        level_ceiling: Option<CapabilityLevel>,
    },
    Unchanged,
    Denied {
        code: &'static str,
        reason: String,
    },
}

/// The activation gate chain (§15.5 + §19):
///   compat range vs running contract → single-active-version →
///   reviewed config → effective-date coverage vs `as_of` →
///   level×scope policy (submission-class + PRODUCTION requires a
///   provider+jurisdiction review) → reviewer provenance write.
///
/// Nothing partially loads: any denial returns before any state write.
pub async fn activate_tx(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    spec: &ActivateSpec,
    command_id: Uuid,
    reviewer: &str,
) -> Result<ActivationDecision, ExtensionError> {
    let pack = rows::load_pack(tx, entity_id, &spec.pack_id, &spec.pack_version)
        .await?
        .ok_or_else(|| {
            ExtensionError::not_found(
                "extension_pack",
                format!("{}@{}", spec.pack_id, spec.pack_version),
            )
        })?;

    // Compatibility vs the running contract version — out-of-range
    // packs fail activation, never partially load (§15.5).
    if !(pack.compat_min >= 1
        && (CONTRACT_V1 as i64) >= pack.compat_min as i64
        && (CONTRACT_V1 as i64) <= pack.compat_max as i64)
    {
        return Ok(ActivationDecision::Denied {
            code: crate::finance::context::error::FEATURE_UNAVAILABLE,
            reason: format!(
                "compat_out_of_range:{CONTRACT_V1} not in {}..={}",
                pack.compat_min, pack.compat_max
            ),
        });
    }

    // Re-activation idempotence: same version + same scope is a no-op.
    if pack.state == PackState::Activated && pack.activated_scope == Some(spec.scope) {
        return Ok(ActivationDecision::Unchanged);
    }
    if pack.state == PackState::Activated {
        return Ok(ActivationDecision::Denied {
            code: crate::finance::context::error::FEATURE_UNAVAILABLE,
            reason: "already_activated:suspend_before_scope_change".to_string(),
        });
    }

    // One ACTIVATED version per (entity, pack_id).
    if let Some(other) = rows::active_pack(tx, entity_id, &spec.pack_id).await? {
        if other.pack_version != spec.pack_version {
            return Ok(ActivationDecision::Denied {
                code: crate::finance::context::error::FEATURE_UNAVAILABLE,
                reason: format!(
                    "another_version_active:{}@{}",
                    spec.pack_id, other.pack_version
                ),
            });
        }
    }

    // Reviewer signs off on exactly this version.
    if spec.reviewed_version != pack.pack_version {
        return Ok(ActivationDecision::Denied {
            code: crate::finance::context::error::FEATURE_UNAVAILABLE,
            reason: format!(
                "reviewed_version_mismatch:{} vs {}",
                spec.reviewed_version, pack.pack_version
            ),
        });
    }

    // Country-pack config gates: every stored row reviewed, and every
    // declared row_kind must have a reviewed row whose effective window
    // covers `as_of`.
    let rows_ = rows::config_rows_for(tx, entity_id, &spec.pack_id, &spec.pack_version).await?;
    if pack.kind == ExtensionKind::CountryPack {
        if rows_.is_empty() {
            return Ok(ActivationDecision::Denied {
                code: crate::finance::context::error::FEATURE_UNAVAILABLE,
                reason: "no_config_rows".to_string(),
            });
        }
        for row in &rows_ {
            if row.reviewed_by.is_none() {
                return Ok(ActivationDecision::Denied {
                    code: crate::finance::context::error::FEATURE_UNAVAILABLE,
                    reason: format!("unreviewed_config:{}", row.row_key),
                });
            }
        }
        let mut kinds: Vec<ConfigRowKind> = rows_.iter().map(|r| r.row_kind).collect();
        kinds.sort_by_key(|k| k.as_str());
        kinds.dedup();
        for kind in kinds {
            let covered = rows_.iter().any(|r| {
                r.row_kind == kind
                    && r.reviewed_by.is_some()
                    && r.effective_from <= spec.as_of
                    && r.effective_to.is_none_or(|to| to > spec.as_of)
            });
            if !covered {
                return Ok(ActivationDecision::Denied {
                    code: crate::finance::context::error::FEATURE_UNAVAILABLE,
                    reason: format!(
                        "unsupported_effective_dates:{}@{}",
                        kind.as_str(),
                        spec.as_of
                    ),
                });
            }
        }
    }

    // Level ceiling = the highest declared capability level.
    let manifest = super::manifest::parse_manifest(&pack.manifest)
        .map_err(|e| ExtensionError::dependency(format!("manifest_reparse:{}", e.reason())))?;
    let level_ceiling = manifest.capabilities.iter().map(|c| c.level).max();

    // Gradation: submission-class capabilities activate PRODUCTION only
    // with an accepted provider+jurisdiction review (§15.5).
    if spec.scope == ActivationScope::Production
        && level_ceiling.is_some_and(|l| l.is_submission_class())
    {
        let ok = match &spec.provider_review {
            Some(r) => {
                r.accepted
                    && pack
                        .jurisdiction
                        .as_ref()
                        .is_none_or(|j| j == &r.jurisdiction)
                    && !r.jurisdiction.trim().is_empty()
                    && r.reviewer_version == spec.reviewed_version
            }
            None => false,
        };
        if !ok {
            return Ok(ActivationDecision::Denied {
                code: crate::finance::context::error::FEATURE_UNAVAILABLE,
                reason: "provider_review_required".to_string(),
            });
        }
    }

    // Persist: pack state + append the reviewed ACTIVATED event.
    rows::set_pack_state(
        tx,
        entity_id,
        &spec.pack_id,
        &spec.pack_version,
        PackState::Activated,
        Some(spec.scope),
        Some(reviewer),
        Some(&spec.reviewed_version),
        spec.evidence_ref.as_deref(),
    )
    .await?;
    let activation_id = rows::insert_activation(
        tx,
        entity_id,
        &spec.pack_id,
        &spec.pack_version,
        ActivationEvent::Activated,
        Some(spec.scope),
        Some(spec.as_of),
        level_ceiling,
        Some(reviewer),
        Some(&spec.reviewed_version),
        spec.evidence_ref.as_deref(),
        "",
        command_id,
        reviewer,
    )
    .await?;

    Ok(ActivationDecision::Activated {
        activation_id,
        level_ceiling,
    })
}

/// Suspend — removes the pack from advertisement; a fresh reviewed
/// SUSPENDED event lands on the log.
pub async fn suspend_tx(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    spec: &SuspendSpec,
    command_id: Uuid,
    principal: &str,
) -> Result<ActivationDecision, ExtensionError> {
    let pack = rows::load_pack(tx, entity_id, &spec.pack_id, &spec.pack_version)
        .await?
        .ok_or_else(|| {
            ExtensionError::not_found(
                "extension_pack",
                format!("{}@{}", spec.pack_id, spec.pack_version),
            )
        })?;

    match pack.state {
        PackState::Suspended => return Ok(ActivationDecision::Unchanged),
        PackState::Registered => {
            return Ok(ActivationDecision::Denied {
                code: crate::finance::context::error::FEATURE_UNAVAILABLE,
                reason: "suspend_requires_activated".to_string(),
            })
        }
        PackState::Activated => {}
    }

    rows::set_pack_state(
        tx,
        entity_id,
        &spec.pack_id,
        &spec.pack_version,
        PackState::Suspended,
        None,
        None,
        None,
        None,
    )
    .await?;
    let activation_id = rows::insert_activation(
        tx,
        entity_id,
        &spec.pack_id,
        &spec.pack_version,
        ActivationEvent::Suspended,
        None,
        None,
        None,
        None,
        None,
        None,
        &spec.reason,
        command_id,
        principal,
    )
    .await?;

    Ok(ActivationDecision::Activated {
        activation_id,
        level_ceiling: None,
    })
}
