//! System install of a reviewed pack — the path bundled country packs take
//! so they pass the SAME gates a user-registered pack does (closed-schema
//! manifest, reviewed config rows, effective-date coverage, compatibility,
//! single active version, append-only activation log), with a system
//! reviewer instead of a person.
//!
//! The install is idempotent: the same manifest installed twice changes no
//! row and appends no event. A pack a person SUSPENDED stays suspended —
//! installing never overrides a deliberate suspension.

use chrono::NaiveDate;
use sea_orm::DatabaseTransaction;
use serde_json::Value;
use uuid::Uuid;

use super::activation::{self, ActivationDecision};
use super::digest::install_command_id;
use super::error::ExtensionError;
use super::manifest::{manifest_hash, parse_manifest};
use super::registry::{self, RegisterDecision};
use super::rows;
use super::types::*;

/// What an install did, for logs and tests.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct InstallOutcome {
    pub registered: bool,
    pub activated: bool,
    /// The previously active version this install suspended, if any.
    pub suspended_previous: Option<String>,
}

/// Register, review and activate `manifest` for `entity_id` as `reviewer`.
///
/// A manifest whose hash differs from the one stored at the same
/// (pack_id, version) is drift and fails with an idempotency conflict; the
/// stored pack is left alone.
pub async fn install_reviewed_pack_tx(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    manifest: &Value,
    reviewer: &str,
    as_of: NaiveDate,
) -> Result<InstallOutcome, ExtensionError> {
    let m = parse_manifest(manifest)?;
    let hash = manifest_hash(manifest);
    let mut out = InstallOutcome::default();

    match rows::load_pack(tx, entity_id, &m.pack_id, &m.version).await? {
        Some(existing) => {
            if existing.manifest_hash != hash {
                return Err(ExtensionError::idempotency_conflict(
                    "manifest_drift",
                    format!("{}@{}", m.pack_id, m.version),
                ));
            }
            // Activated: done. Suspended: a person's decision stands.
            if existing.state != PackState::Registered {
                return Ok(out);
            }
        }
        None => {
            let command = install_command_id(&entity_id, &m.pack_id, &m.version, "register");
            match registry::register_tx(tx, entity_id, manifest, command, reviewer).await? {
                RegisterDecision::Done(_) => out.registered = true,
                RegisterDecision::Denied { reason, .. } => {
                    return Err(ExtensionError::feature_unavailable(reason))
                }
            }
        }
    }

    // Review any row the manifest did not already carry reviewed.
    for row in rows::config_rows_for(tx, entity_id, &m.pack_id, &m.version).await? {
        if row.reviewed_by.is_none() {
            rows::stamp_review(
                tx,
                entity_id,
                &m.pack_id,
                &m.version,
                &row.row_key,
                row.effective_from,
                reviewer,
                &m.version,
            )
            .await?;
        }
    }

    // One ACTIVATED version per pack: a newer bundled version succeeds the
    // old one (history stays; only the state moves).
    if let Some(other) = rows::active_pack(tx, entity_id, &m.pack_id).await? {
        if other.pack_version != m.version {
            let spec = SuspendSpec {
                pack_id: m.pack_id.clone(),
                pack_version: other.pack_version.clone(),
                reason: format!("superseded by {}", m.version),
            };
            let command = install_command_id(
                &entity_id,
                &m.pack_id,
                &m.version,
                &format!("suspend:{}", other.pack_version),
            );
            match activation::suspend_tx(tx, entity_id, &spec, command, reviewer).await? {
                ActivationDecision::Denied { reason, .. } => {
                    return Err(ExtensionError::feature_unavailable(reason))
                }
                _ => out.suspended_previous = Some(other.pack_version),
            }
        }
    }

    let spec = ActivateSpec {
        pack_id: m.pack_id.clone(),
        pack_version: m.version.clone(),
        scope: ActivationScope::Production,
        as_of,
        reviewed_version: m.version.clone(),
        evidence_ref: None,
        provider_review: None,
    };
    let command = install_command_id(&entity_id, &m.pack_id, &m.version, "activate");
    match activation::activate_tx(tx, entity_id, &spec, command, reviewer).await? {
        ActivationDecision::Activated { .. } => out.activated = true,
        ActivationDecision::Unchanged => {}
        ActivationDecision::Denied { reason, .. } => {
            return Err(ExtensionError::feature_unavailable(reason))
        }
    }
    Ok(out)
}

/// Active pack rows and their config rows for an entity whose id starts
/// with `prefix` — the read side tax uses to assemble runtime packs. A
/// pack counts only when activated and compatible with the running
/// contract (the same test capability advertisement applies).
pub async fn active_packs_with_rows_tx(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    prefix: &str,
) -> Result<Vec<(PackRow, Vec<ConfigRow>)>, ExtensionError> {
    let mut by_pack: std::collections::HashMap<(String, String), Vec<ConfigRow>> =
        std::collections::HashMap::new();
    for row in rows::active_config_rows_with_prefix(tx, entity_id, prefix).await? {
        by_pack
            .entry((row.pack_id.clone(), row.pack_version.clone()))
            .or_default()
            .push(row);
    }
    let mut out = Vec::new();
    for pack in rows::activated_packs(tx, entity_id).await? {
        if !pack.pack_id.starts_with(prefix) {
            continue;
        }
        if !((CONTRACT_V1 as i64) >= pack.compat_min as i64
            && (CONTRACT_V1 as i64) <= pack.compat_max as i64)
        {
            continue;
        }
        let config = by_pack
            .remove(&(pack.pack_id.clone(), pack.pack_version.clone()))
            .unwrap_or_default();
        out.push((pack, config));
    }
    Ok(out)
}

/// One pack version's rows regardless of state — registrations stay
/// pinned to the version they materialized from, so that version must
/// remain readable after a successor activates or it is suspended.
pub async fn pack_version_with_rows_tx(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    pack_id: &str,
    pack_version: &str,
) -> Result<Option<(PackRow, Vec<ConfigRow>)>, ExtensionError> {
    let Some(pack) = rows::load_pack(tx, entity_id, pack_id, pack_version).await? else {
        return Ok(None);
    };
    let config = rows::config_rows_for(tx, entity_id, pack_id, pack_version).await?;
    Ok(Some((pack, config)))
}

/// Registered pack_id + version pairs for an entity under `prefix`, any
/// state — used to decide which bundled seeds are missing.
pub async fn installed_versions_tx(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    prefix: &str,
) -> Result<Vec<(String, String, PackState)>, ExtensionError> {
    Ok(rows::list_packs(tx, entity_id)
        .await?
        .into_iter()
        .filter(|p| p.pack_id.starts_with(prefix))
        .map(|p| (p.pack_id, p.pack_version, p.state))
        .collect())
}
