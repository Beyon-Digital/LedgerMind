//! Persistence for the extensions lane — parameterized SQL over the
//! three registry tables, row mirrors in/out. No dynamic SQL beyond the
//! fixed statements below; JSONB is bound as text with `::jsonb` casts
//! and selected back as `::text`.

use sea_orm::{ConnectionTrait, DatabaseTransaction, QueryResult};
use uuid::Uuid;

use super::error::ExtensionError;
use super::rowutil::*;
use super::types::*;

const PACK_COLS: &str = "pack_id, pack_version, entity_id::text AS entity_id, \
     kind::text AS kind, jurisdiction, display_name, manifest::text AS manifest, \
     manifest_hash, state::text AS state, activated_scope::text AS activated_scope, \
     compat_min, compat_max, reviewed_by, reviewed_version, reviewed_at, \
     evidence_ref, created_by, created_at, updated_at, row_version";

fn pack_row(row: &QueryResult) -> Result<PackRow, ExtensionError> {
    Ok(PackRow {
        pack_id: req_str(row, "pack_id")?,
        pack_version: req_str(row, "pack_version")?,
        kind: ExtensionKind::parse(&req_str(row, "kind")?)
            .ok_or_else(|| ExtensionError::dependency("kind_decode"))?,
        jurisdiction: opt_str(row, "jurisdiction")?,
        display_name: req_str(row, "display_name")?,
        manifest: opt_json(opt_str(row, "manifest")?)
            .ok_or_else(|| ExtensionError::dependency("manifest_decode"))?,
        manifest_hash: req_str(row, "manifest_hash")?,
        state: PackState::parse(&req_str(row, "state")?)
            .ok_or_else(|| ExtensionError::dependency("state_decode"))?,
        activated_scope: opt_enum(
            opt_str(row, "activated_scope")?,
            ActivationScope::parse,
            "activated_scope",
        )?,
        compat_min: opt_i32(row, "compat_min")?.unwrap_or_default(),
        compat_max: opt_i32(row, "compat_max")?.unwrap_or_default(),
        reviewed_by: opt_str(row, "reviewed_by")?,
        reviewed_version: opt_str(row, "reviewed_version")?,
        reviewed_at: opt_ts(row, "reviewed_at")?,
        evidence_ref: opt_str(row, "evidence_ref")?,
        created_by: req_str(row, "created_by")?,
        created_at: opt_ts(row, "created_at")?.unwrap_or_else(chrono::Utc::now),
        row_version: opt_i64(row, "row_version")?.unwrap_or_default(),
    })
}

/// Load one registry row.
pub async fn load_pack(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    pack_id: &str,
    pack_version: &str,
) -> Result<Option<PackRow>, ExtensionError> {
    let row = tx
        .query_one(stmt(
            &format!(
                "SELECT {PACK_COLS} FROM extension_packs \
                 WHERE entity_id = $1::uuid AND pack_id = $2 AND pack_version = $3"
            ),
            vec![
                entity_id.to_string().into(),
                pack_id.into(),
                pack_version.into(),
            ],
        ))
        .await?;
    row.as_ref().map(pack_row).transpose()
}

/// The currently ACTIVATED row for a pack_id, if any (the partial unique
/// index guarantees at most one).
pub async fn active_pack(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    pack_id: &str,
) -> Result<Option<PackRow>, ExtensionError> {
    let row = tx
        .query_one(stmt(
            &format!(
                "SELECT {PACK_COLS} FROM extension_packs \
                 WHERE entity_id = $1::uuid AND pack_id = $2 AND state = 'ACTIVATED'"
            ),
            vec![entity_id.to_string().into(), pack_id.into()],
        ))
        .await?;
    row.as_ref().map(pack_row).transpose()
}

/// Every registry row for the entity, newest first.
pub async fn list_packs(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
) -> Result<Vec<PackRow>, ExtensionError> {
    let rows = tx
        .query_all(stmt(
            &format!(
                "SELECT {PACK_COLS} FROM extension_packs \
                 WHERE entity_id = $1::uuid ORDER BY pack_id, pack_version"
            ),
            vec![entity_id.to_string().into()],
        ))
        .await?;
    rows.iter().map(pack_row).collect()
}

/// Activated rows only — the advertisement source set.
pub async fn activated_packs(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
) -> Result<Vec<PackRow>, ExtensionError> {
    let rows = tx
        .query_all(stmt(
            &format!(
                "SELECT {PACK_COLS} FROM extension_packs \
                 WHERE entity_id = $1::uuid AND state = 'ACTIVATED' \
                 ORDER BY pack_id"
            ),
            vec![entity_id.to_string().into()],
        ))
        .await?;
    rows.iter().map(pack_row).collect()
}

/// Insert the registry row in REGISTERED state.
#[allow(clippy::too_many_arguments)]
pub async fn insert_pack(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    m: &ExtensionManifest,
    manifest_json: &serde_json::Value,
    manifest_hash: &str,
    created_by: &str,
) -> Result<(), ExtensionError> {
    tx.execute(stmt(
        "INSERT INTO extension_packs \
         (pack_id, pack_version, entity_id, kind, jurisdiction, display_name, \
          manifest, manifest_hash, state, compat_min, compat_max, created_by) \
         VALUES ($1,$2,$3::uuid,$4,$5,$6,$7::jsonb,$8,'REGISTERED',$9,$10,$11)",
        vec![
            m.pack_id.clone().into(),
            m.version.clone().into(),
            entity_id.to_string().into(),
            m.kind.as_str().into(),
            m.jurisdiction
                .clone()
                .map_or(sea_orm::Value::String(None), |j| j.into()),
            m.display_name.clone().into(),
            json_bound(manifest_json, "manifest")?.into(),
            manifest_hash.into(),
            i32::try_from(m.compatibility.min_contract_version)
                .unwrap_or(i32::MAX)
                .into(),
            i32::try_from(m.compatibility.max_contract_version)
                .unwrap_or(i32::MAX)
                .into(),
            created_by.into(),
        ],
    ))
    .await?;
    Ok(())
}

/// Flip the pack state + activation scope + reviewer stamp. Frozen
/// columns stay; row_version CAS enforced by the guard trigger.
#[allow(clippy::too_many_arguments)]
pub async fn set_pack_state(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    pack_id: &str,
    pack_version: &str,
    state: PackState,
    scope: Option<ActivationScope>,
    reviewed_by: Option<&str>,
    reviewed_version: Option<&str>,
    evidence_ref: Option<&str>,
) -> Result<(), ExtensionError> {
    let res = tx
        .execute(stmt(
            "UPDATE extension_packs SET \
                 state = $4, activated_scope = $5, \
                 reviewed_by = COALESCE($6, reviewed_by), \
                 reviewed_version = COALESCE($7, reviewed_version), \
                 reviewed_at = CASE WHEN $6 IS NULL THEN reviewed_at ELSE NOW() END, \
                 evidence_ref = COALESCE($8, evidence_ref), \
                 updated_at = NOW(), row_version = row_version + 1 \
             WHERE entity_id = $1::uuid AND pack_id = $2 AND pack_version = $3",
            vec![
                entity_id.to_string().into(),
                pack_id.into(),
                pack_version.into(),
                state.as_str().into(),
                scope.map_or(sea_orm::Value::String(None), |s| s.as_str().into()),
                reviewed_by.map_or(sea_orm::Value::String(None), |s| s.into()),
                reviewed_version.map_or(sea_orm::Value::String(None), |s| s.into()),
                evidence_ref.map_or(sea_orm::Value::String(None), |s| s.into()),
            ],
        ))
        .await?;
    if res.rows_affected() != 1 {
        return Err(ExtensionError::version_conflict(
            "extension_pack",
            format!("{pack_id}@{pack_version}"),
        ));
    }
    Ok(())
}

const CONFIG_COLS: &str = "pack_id, pack_version, entity_id::text AS entity_id, \
     row_key, effective_from, row_kind::text AS row_kind, jurisdiction, \
     effective_to, payload::text AS payload, source_ref, reviewed_by, \
     reviewed_version, reviewed_at, created_by, created_at, row_version";

fn config_row(row: &QueryResult) -> Result<ConfigRow, ExtensionError> {
    Ok(ConfigRow {
        pack_id: req_str(row, "pack_id")?,
        pack_version: req_str(row, "pack_version")?,
        row_key: req_str(row, "row_key")?,
        effective_from: req_date(row, "effective_from")?,
        row_kind: ConfigRowKind::parse(&req_str(row, "row_kind")?)
            .ok_or_else(|| ExtensionError::dependency("row_kind_decode"))?,
        jurisdiction: req_str(row, "jurisdiction")?,
        effective_to: opt_date(row, "effective_to")?,
        payload: opt_json(opt_str(row, "payload")?)
            .ok_or_else(|| ExtensionError::dependency("payload_decode"))?,
        source_ref: req_str(row, "source_ref")?,
        reviewed_by: opt_str(row, "reviewed_by")?,
        reviewed_version: opt_str(row, "reviewed_version")?,
        reviewed_at: opt_ts(row, "reviewed_at")?,
        created_at: opt_ts(row, "created_at")?.unwrap_or_else(chrono::Utc::now),
    })
}

/// All config rows for a pack, ordered for stable reads.
pub async fn config_rows_for(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    pack_id: &str,
    pack_version: &str,
) -> Result<Vec<ConfigRow>, ExtensionError> {
    let rows = tx
        .query_all(stmt(
            &format!(
                "SELECT {CONFIG_COLS} FROM extension_pack_config_rows \
                 WHERE entity_id = $1::uuid AND pack_id = $2 AND pack_version = $3 \
                 ORDER BY row_kind, row_key, effective_from"
            ),
            vec![
                entity_id.to_string().into(),
                pack_id.into(),
                pack_version.into(),
            ],
        ))
        .await?;
    rows.iter().map(config_row).collect()
}

/// Config rows of every ACTIVATED pack whose id starts with `prefix`, in one
/// query — the bulk read behind tax's pack catalog.
pub async fn active_config_rows_with_prefix(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    prefix: &str,
) -> Result<Vec<ConfigRow>, ExtensionError> {
    let rows = tx
        .query_all(stmt(
            &format!(
                "SELECT {CONFIG_COLS} FROM extension_pack_config_rows \
                 WHERE entity_id = $1::uuid AND (pack_id, pack_version) IN ( \
                     SELECT pack_id, pack_version FROM extension_packs \
                     WHERE entity_id = $1::uuid AND state = 'ACTIVATED' \
                       AND left(pack_id, char_length($2)) = $2) \
                 ORDER BY pack_id, pack_version, row_kind, row_key, effective_from"
            ),
            vec![entity_id.to_string().into(), prefix.into()],
        ))
        .await?;
    rows.iter().map(config_row).collect()
}

/// Insert one config row. `reviewed_by: Some(_)` stamps the writer as
/// the row's reviewer (manifest declared `reviewed_version`).
pub async fn insert_config_row(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    pack_id: &str,
    pack_version: &str,
    row: &ConfigRowSpec,
    created_by: &str,
    reviewed_by: Option<&str>,
) -> Result<(), ExtensionError> {
    tx.execute(stmt(
        "INSERT INTO extension_pack_config_rows \
         (pack_id, pack_version, entity_id, row_key, effective_from, row_kind, \
          jurisdiction, effective_to, payload, source_ref, reviewed_by, \
          reviewed_version, reviewed_at, created_by) \
         VALUES ($1,$2,$3::uuid,$4,$5::date,$6,$7,$8::date,$9::jsonb,$10,$11,$12,\
                CASE WHEN $11 IS NULL THEN NULL ELSE NOW() END,$13)",
        vec![
            pack_id.into(),
            pack_version.into(),
            entity_id.to_string().into(),
            row.row_key.clone().into(),
            row.effective_from.format("%Y-%m-%d").to_string().into(),
            row.row_kind.as_str().into(),
            row.jurisdiction.clone().into(),
            row.effective_to.map_or(sea_orm::Value::String(None), |d| {
                d.format("%Y-%m-%d").to_string().into()
            }),
            json_bound(&row.payload, "config_payload")?.into(),
            row.source_ref.clone().into(),
            reviewed_by.map_or(sea_orm::Value::String(None), |s| s.into()),
            row.reviewed_version
                .clone()
                .map_or(sea_orm::Value::String(None), |s| s.into()),
            created_by.into(),
        ],
    ))
    .await?;
    Ok(())
}

/// Stamp reviewer metadata onto one existing config row — the only
/// mutation the guard allows on the table. Returns false when the row is
/// absent or already carries that stamp.
#[allow(clippy::too_many_arguments)]
pub async fn stamp_review(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    pack_id: &str,
    pack_version: &str,
    row_key: &str,
    effective_from: chrono::NaiveDate,
    reviewed_by: &str,
    reviewed_version: &str,
) -> Result<u64, ExtensionError> {
    let res = tx
        .execute(stmt(
            "UPDATE extension_pack_config_rows SET \
                 reviewed_by = $6, reviewed_version = $7, reviewed_at = NOW(), \
                 row_version = row_version + 1 \
             WHERE entity_id = $1::uuid AND pack_id = $2 AND pack_version = $3 \
               AND row_key = $4 AND effective_from = $5::date",
            vec![
                entity_id.to_string().into(),
                pack_id.into(),
                pack_version.into(),
                row_key.into(),
                effective_from.format("%Y-%m-%d").to_string().into(),
                reviewed_by.into(),
                reviewed_version.into(),
            ],
        ))
        .await?;
    Ok(res.rows_affected())
}

const ACT_COLS: &str = "activation_id::text AS activation_id, entity_id::text AS entity_id, \
     pack_id, pack_version, event::text AS event, scope::text AS scope, as_of, \
     level_ceiling::text AS level_ceiling, reviewed_by, reviewed_version, \
     reviewed_at, evidence_ref, detail, command_id::text AS command_id, \
     created_by, created_at";

fn activation_row(row: &QueryResult) -> Result<ActivationRow, ExtensionError> {
    let event_s = req_str(row, "event")?;
    let event = match event_s.as_str() {
        "REGISTERED" => ActivationEvent::Registered,
        "ACTIVATED" => ActivationEvent::Activated,
        "SUSPENDED" => ActivationEvent::Suspended,
        _ => return Err(ExtensionError::dependency("event_decode")),
    };
    Ok(ActivationRow {
        activation_id: req_uuid(opt_str(row, "activation_id")?, "activation_id")?,
        pack_id: req_str(row, "pack_id")?,
        pack_version: req_str(row, "pack_version")?,
        event,
        scope: opt_enum(opt_str(row, "scope")?, ActivationScope::parse, "scope")?,
        as_of: opt_date(row, "as_of")?,
        level_ceiling: opt_enum(
            opt_str(row, "level_ceiling")?,
            CapabilityLevel::parse,
            "level_ceiling",
        )?,
        reviewed_by: opt_str(row, "reviewed_by")?,
        reviewed_version: opt_str(row, "reviewed_version")?,
        reviewed_at: opt_ts(row, "reviewed_at")?,
        evidence_ref: opt_str(row, "evidence_ref")?,
        detail: req_str(row, "detail").unwrap_or_default(),
        command_id: req_uuid(opt_str(row, "command_id")?, "command_id")?,
        created_by: req_str(row, "created_by")?,
        created_at: opt_ts(row, "created_at")?.unwrap_or_else(chrono::Utc::now),
    })
}

/// Append one reviewed event row (deterministic id — replay-safe).
#[allow(clippy::too_many_arguments)]
pub async fn insert_activation(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    pack_id: &str,
    pack_version: &str,
    event: ActivationEvent,
    scope: Option<ActivationScope>,
    as_of: Option<chrono::NaiveDate>,
    level_ceiling: Option<CapabilityLevel>,
    reviewed_by: Option<&str>,
    reviewed_version: Option<&str>,
    evidence_ref: Option<&str>,
    detail: &str,
    command_id: Uuid,
    created_by: &str,
) -> Result<Uuid, ExtensionError> {
    let id = super::digest::activation_identity(&command_id, event.as_str());
    tx.execute(stmt(
        "INSERT INTO extension_activations \
         (activation_id, entity_id, pack_id, pack_version, event, scope, as_of, \
          level_ceiling, reviewed_by, reviewed_version, reviewed_at, \
          evidence_ref, detail, command_id, created_by) \
         VALUES ($1::uuid,$2::uuid,$3,$4,$5,$6,$7::date,$8,$9,$10,\
                 CASE WHEN $9 IS NULL THEN NULL ELSE NOW() END,$11,$12,$13::uuid,$14)",
        vec![
            id.to_string().into(),
            entity_id.to_string().into(),
            pack_id.into(),
            pack_version.into(),
            event.as_str().into(),
            scope.map_or(sea_orm::Value::String(None), |s| s.as_str().into()),
            as_of.map_or(sea_orm::Value::String(None), |d| {
                d.format("%Y-%m-%d").to_string().into()
            }),
            level_ceiling.map_or(sea_orm::Value::String(None), |l| l.as_str().into()),
            reviewed_by.map_or(sea_orm::Value::String(None), |s| s.into()),
            reviewed_version.map_or(sea_orm::Value::String(None), |s| s.into()),
            evidence_ref.map_or(sea_orm::Value::String(None), |s| s.into()),
            detail.into(),
            command_id.to_string().into(),
            created_by.into(),
        ],
    ))
    .await?;
    Ok(id)
}

/// The append-only event history for a pack, oldest first.
pub async fn activations_for(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    pack_id: &str,
    pack_version: &str,
) -> Result<Vec<ActivationRow>, ExtensionError> {
    let rows = tx
        .query_all(stmt(
            &format!(
                "SELECT {ACT_COLS} FROM extension_activations \
                 WHERE entity_id = $1::uuid AND pack_id = $2 AND pack_version = $3 \
                 ORDER BY created_at, activation_id"
            ),
            vec![
                entity_id.to_string().into(),
                pack_id.into(),
                pack_version.into(),
            ],
        ))
        .await?;
    rows.iter().map(activation_row).collect()
}
