//! Registry writes — `extensions.packs.register` /
//! `extensions.config.append` / `extensions.config.review` handler
//! logic, bound to the unit-of-work transaction.

use sea_orm::DatabaseTransaction;
use serde_json::Value;
use uuid::Uuid;

use super::error::ExtensionError;
use super::manifest::{manifest_hash, parse_manifest};
use super::rows;
use super::types::*;

/// Outcome of a register call — `changed: false` when the identical
/// manifest was already registered (replay/idempotent re-register).
pub struct RegisterOutcome {
    pub pack_id: String,
    pub pack_version: String,
    pub manifest_hash: String,
    pub config_rows: usize,
    pub changed: bool,
}

/// A register decision: persisted vs a recorded terminal denial.
pub enum RegisterDecision {
    Done(RegisterOutcome),
    Denied { code: &'static str, reason: String },
}

/// Register a manifest (closed-schema validated) + its declared config
/// rows + a REGISTERED event row. Manifest drift under an existing
/// (pack_id, pack_version) is a recorded IDEMPOTENCY_CONFLICT denial —
/// the new command collided with an already-registered identity.
pub async fn register_tx(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    manifest_json: &Value,
    command_id: Uuid,
    created_by: &str,
) -> Result<RegisterDecision, ExtensionError> {
    let m = parse_manifest(manifest_json)?;
    let hash = manifest_hash(manifest_json);

    if let Some(existing) = rows::load_pack(tx, entity_id, &m.pack_id, &m.version).await? {
        if existing.manifest_hash == hash {
            return Ok(RegisterDecision::Done(RegisterOutcome {
                pack_id: m.pack_id,
                pack_version: m.version,
                manifest_hash: hash,
                config_rows: 0,
                changed: false,
            }));
        }
        return Ok(RegisterDecision::Denied {
            code: crate::finance::context::error::IDEMPOTENCY_CONFLICT,
            reason: format!("manifest_drift:{}@{}", m.pack_id, m.version),
        });
    }

    rows::insert_pack(tx, entity_id, &m, manifest_json, &hash, created_by).await?;

    // Data-only pack rows: a manifest row carrying reviewed_version is
    // reviewed at write time — the writer principal is its reviewer.
    for row in &m.config_rows {
        rows::insert_config_row(
            tx,
            entity_id,
            &m.pack_id,
            &m.version,
            row,
            created_by,
            if row.reviewed_version.is_some() {
                Some(created_by)
            } else {
                None
            },
        )
        .await?;
    }

    rows::insert_activation(
        tx,
        entity_id,
        &m.pack_id,
        &m.version,
        ActivationEvent::Registered,
        None,
        None,
        None,
        None,
        None,
        None,
        &format!("kind:{}", m.kind.as_str()),
        command_id,
        created_by,
    )
    .await?;

    Ok(RegisterDecision::Done(RegisterOutcome {
        pack_id: m.pack_id,
        pack_version: m.version,
        manifest_hash: hash,
        config_rows: m.config_rows.len(),
        changed: true,
    }))
}

/// Append effective-dated config rows to a registered pack — data-only
/// evolution. Rows re-validate against the manifest's closed schema
/// rules (row vocabulary + jurisdiction + windows + source refs).
pub async fn append_config_tx(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    spec: &AppendConfigSpec,
    created_by: &str,
) -> Result<usize, ExtensionError> {
    if spec.rows.is_empty() {
        return Err(ExtensionError::forbidden("append_empty"));
    }
    let pack = rows::load_pack(tx, entity_id, &spec.pack_id, &spec.pack_version)
        .await?
        .ok_or_else(|| {
            ExtensionError::not_found(
                "extension_pack",
                format!("{}@{}", spec.pack_id, spec.pack_version),
            )
        })?;
    if pack.kind != ExtensionKind::CountryPack {
        return Err(ExtensionError::forbidden("append_not_country_pack"));
    }

    for row in &spec.rows {
        if let Some(j) = &pack.jurisdiction {
            if &row.jurisdiction != j {
                return Err(ExtensionError::forbidden(format!(
                    "jurisdiction_mismatch:{}",
                    row.jurisdiction
                )));
            }
        }
        if row.source_ref.trim().is_empty() {
            return Err(ExtensionError::forbidden("source_ref_required"));
        }
        if let Some(to) = row.effective_to {
            if to <= row.effective_from {
                return Err(ExtensionError::forbidden("effective_window_inverted"));
            }
        }
        rows::insert_config_row(
            tx,
            entity_id,
            &spec.pack_id,
            &spec.pack_version,
            row,
            created_by,
            if row.reviewed_version.is_some() {
                Some(created_by)
            } else {
                None
            },
        )
        .await?;
    }
    Ok(spec.rows.len())
}

/// The reviewed event on config rows: stamp reviewer principal +
/// `reviewed_version` onto the named rows (the only mutation the table
/// guard permits). Missing rows fail the whole command — a review that
/// names nothing is not recorded.
pub async fn review_config_tx(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    spec: &ReviewConfigSpec,
    reviewer: &str,
) -> Result<usize, ExtensionError> {
    if spec.rows.is_empty() {
        return Err(ExtensionError::forbidden("review_empty"));
    }
    rows::load_pack(tx, entity_id, &spec.pack_id, &spec.pack_version)
        .await?
        .ok_or_else(|| {
            ExtensionError::not_found(
                "extension_pack",
                format!("{}@{}", spec.pack_id, spec.pack_version),
            )
        })?;

    let mut stamped = 0usize;
    for r in &spec.rows {
        let n = rows::stamp_review(
            tx,
            entity_id,
            &spec.pack_id,
            &spec.pack_version,
            &r.row_key,
            r.effective_from,
            reviewer,
            &spec.reviewed_version,
        )
        .await?;
        if n == 0 {
            return Err(ExtensionError::not_found(
                "config_row",
                format!("{}@{}", r.row_key, r.effective_from),
            ));
        }
        stamped += n as usize;
    }
    Ok(stamped)
}
