//! Capability advertisement — the honest read surface. A capability is
//! advertised only when ALL of:
//!   - its pack row is ACTIVATED (registration alone never advertises;
//!     an unavailable/uninstalled pack has no row and resolves nothing);
//!   - the activation scope covers the queried environment
//!     (PRODUCTION covers SANDBOX queries; SANDBOX never advertises
//!     into PRODUCTION);
//!   - the manifest compatibility range still covers the running
//!     contract version — re-checked at read time so contract drift
//!     stops advertisement rather than serving a stale pack.
//!
//! There is no unadvertised→advertised drift: the query reads the stored
//! registry rows only.

use sea_orm::DatabaseTransaction;
use serde_json::{json, Value};
use uuid::Uuid;

use super::error::ExtensionError;
use super::manifest::parse_manifest;
use super::rows;
use super::types::*;

/// Emit the capability view for one manifest capability — the declared
/// constraints travel with the advertisement so consumers see exactly
/// what the pack signed up to (effect ceiling, scopes, resources,
/// accounting adapters).
fn capability_view(
    pack: &super::types::PackRow,
    cap: &CapabilityDecl,
    resources: &ResourceLimits,
) -> Value {
    json!({
        "key": cap.key,
        "level": cap.level.as_str(),
        "pack_id": pack.pack_id,
        "pack_version": pack.pack_version,
        "kind": pack.kind.as_str(),
        "jurisdiction": pack.jurisdiction,
        "activation_scope": pack.activated_scope.map(|s| s.as_str()),
        "effect_types": cap.effect_types,
        "required_scopes": cap.required_scopes,
        "input_schema": cap.input_schema,
        "output_schema": cap.output_schema,
        "accounting_adapters": cap.accounting_adapters,
        "resources": {
            "max_rows_per_read": resources.max_rows_per_read,
            "max_payload_bytes": resources.max_payload_bytes,
            "max_eval_ms": resources.max_eval_ms,
        },
        "contract_version": CONTRACT_V1,
        "reviewed_by": pack.reviewed_by,
        "reviewed_version": pack.reviewed_version,
        "evidence_ref": pack.evidence_ref,
    })
}

/// Whether `pack` may advertise into environment `env` right now.
fn advertises(pack: &PackRow, env: ActivationScope) -> bool {
    pack.state == PackState::Activated
        && pack.activated_scope.is_some_and(|s| s.covers(env))
        && (CONTRACT_V1 as i64) >= pack.compat_min as i64
        && (CONTRACT_V1 as i64) <= pack.compat_max as i64
}

/// All advertised capabilities for an environment.
pub async fn list_capabilities_tx(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    env: ActivationScope,
) -> Result<Vec<Value>, ExtensionError> {
    let mut out = Vec::new();
    for pack in rows::activated_packs(tx, entity_id).await? {
        if !advertises(&pack, env) {
            continue;
        }
        let manifest = parse_manifest(&pack.manifest)
            .map_err(|e| ExtensionError::dependency(format!("manifest_reparse:{}", e.reason())))?;
        for cap in &manifest.capabilities {
            out.push(capability_view(&pack, cap, &manifest.resources));
        }
    }
    out.sort_by(|a, b| a["key"].as_str().cmp(&b["key"].as_str()));
    Ok(out)
}

/// Resolve one capability key for an environment — `None` when no
/// activated, compatible pack advertises it.
pub async fn capability_for_tx(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    key: &str,
    env: ActivationScope,
) -> Result<Option<Value>, ExtensionError> {
    let caps = list_capabilities_tx(tx, entity_id, env).await?;
    Ok(caps.into_iter().find(|c| c["key"].as_str() == Some(key)))
}
