//! `evidence_versions` — successive content versions of one object (§9.3).
//!
//! Versions append under the parent row's `FOR UPDATE` lock so `version_no`
//! allocation serializes; the table itself is trigger-enforced append-only
//! (no UPDATE/DELETE). Appending the same checksum as the latest version is
//! a no-op dedupe — identical bytes are not a new version.

use sea_orm::{ConnectionTrait, DatabaseBackend, DatabaseTransaction, Statement};
use uuid::Uuid;

use super::digest;
use super::error::EvidenceError;
use super::objects;
use super::types::{
    valid_component_name, valid_sha256_hex, AppendVersionInput, EvidenceObject, EvidenceVersion,
};
use crate::finance::authorization::ResolvedExecutionContext;

pub(crate) const VERSION_COLS: &str = "version_id, evidence_id, entity_id, version_no, \
    content_checksum, size_bytes, media_object_id, parser_name, parser_version, \
    detail, created_by_kind, created_by_id, created_at";

pub(crate) fn version_from(row: &sea_orm::QueryResult) -> Result<EvidenceVersion, EvidenceError> {
    Ok(EvidenceVersion {
        version_id: row.try_get("", "version_id")?,
        evidence_id: row.try_get("", "evidence_id")?,
        entity_id: row.try_get("", "entity_id")?,
        version_no: row.try_get("", "version_no")?,
        content_checksum: row.try_get("", "content_checksum")?,
        size_bytes: row.try_get("", "size_bytes")?,
        media_object_id: row.try_get("", "media_object_id")?,
        parser_name: row.try_get("", "parser_name")?,
        parser_version: row.try_get("", "parser_version")?,
        detail: row.try_get("", "detail")?,
        created_by_kind: row.try_get("", "created_by_kind")?,
        created_by_id: row.try_get("", "created_by_id")?,
        created_at: row.try_get("", "created_at")?,
    })
}

/// Latest version of an object (by `version_no`).
pub async fn latest(
    tx: &DatabaseTransaction,
    evidence_id: Uuid,
) -> Result<Option<EvidenceVersion>, EvidenceError> {
    let row = tx
        .query_one(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            format!(
                "SELECT {VERSION_COLS} FROM evidence_versions \
                 WHERE evidence_id = $1 ORDER BY version_no DESC LIMIT 1"
            ),
            [evidence_id.into()],
        ))
        .await?;
    row.map(|r| version_from(&r)).transpose()
}

/// Scope-checked fetch of one version row — the version is only visible
/// when its parent object is in scope.
pub async fn fetch_in_scope(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    version_id: Uuid,
) -> Result<EvidenceVersion, EvidenceError> {
    let row = tx
        .query_one(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            format!("SELECT {VERSION_COLS} FROM evidence_versions WHERE version_id = $1"),
            [version_id.into()],
        ))
        .await?
        .map(|r| version_from(&r))
        .transpose()?
        .ok_or_else(|| EvidenceError::not_found("evidence_version", version_id))?;
    // The parent object carries the scope truth.
    objects::fetch_in_scope(tx, ctx, row.evidence_id).await?;
    Ok(row)
}

/// Insert the next version of `object`. The parent row lock is held by the
/// caller (record/append serialize on it) so `version_no` is gapless.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn insert_version(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    object: &EvidenceObject,
    content_checksum: &str,
    size_bytes: Option<i64>,
    media_object_id: Option<Uuid>,
    parser_name: Option<&str>,
    parser_version: Option<&str>,
    detail: &serde_json::Value,
) -> Result<EvidenceVersion, EvidenceError> {
    valid_sha256_hex(content_checksum)?;
    let next_no: i32 = tx
        .query_one(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "SELECT COALESCE(MAX(version_no), 0) + 1 AS next FROM evidence_versions \
             WHERE evidence_id = $1",
            [object.evidence_id.into()],
        ))
        .await?
        .and_then(|r| r.try_get::<i32>("", "next").ok())
        .unwrap_or(1);
    let version_id = digest::version_identity(&object.evidence_id, next_no, content_checksum);
    let (pkind, pid) = objects::principal_tuple(ctx);
    tx.execute(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "INSERT INTO evidence_versions \
         (version_id, evidence_id, entity_id, version_no, content_checksum, \
          size_bytes, media_object_id, parser_name, parser_version, detail, \
          created_by_kind, created_by_id) \
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12)",
        [
            version_id.into(),
            object.evidence_id.into(),
            object.entity_id.into(),
            next_no.into(),
            content_checksum.to_string().into(),
            size_bytes.into(),
            media_object_id.into(),
            parser_name.into(),
            parser_version.into(),
            detail.clone().into(),
            pkind.into(),
            pid.into(),
        ],
    ))
    .await
    .map_err(objects::map_unique_violation)?;
    fetch_by_id(tx, version_id)
        .await?
        .ok_or_else(|| EvidenceError::retryable("version_insert_missing"))
}

async fn fetch_by_id(
    tx: &DatabaseTransaction,
    version_id: Uuid,
) -> Result<Option<EvidenceVersion>, EvidenceError> {
    let row = tx
        .query_one(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            format!("SELECT {VERSION_COLS} FROM evidence_versions WHERE version_id = $1"),
            [version_id.into()],
        ))
        .await?;
    row.map(|r| version_from(&r)).transpose()
}

/// `evidence.append_version` — append new bytes for an existing object.
/// Identical checksum to the latest version dedupes (no new row).
pub async fn append(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    input: &AppendVersionInput,
) -> Result<AppendOutcome, EvidenceError> {
    let object = objects::fetch_in_scope(tx, ctx, input.evidence_id).await?;
    if let (Some(p), Some(v)) = (&input.parser_name, &input.parser_version) {
        valid_component_name(p)?;
        valid_component_name(v)?;
    }
    if input.parser_name.is_some() != input.parser_version.is_some() {
        return Err(EvidenceError::forbidden("parser_pair_incomplete"));
    }
    // Serialize version allocation on the parent row.
    tx.execute(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT evidence_id FROM evidence_objects WHERE evidence_id = $1 FOR UPDATE",
        [object.evidence_id.into()],
    ))
    .await?;
    if let Some(latest) = latest(tx, object.evidence_id).await? {
        if latest.content_checksum == input.content_checksum {
            return Ok(AppendOutcome {
                version: latest,
                deduplicated: true,
            });
        }
    }
    let version = insert_version(
        tx,
        ctx,
        &object,
        &input.content_checksum,
        input.size_bytes,
        input.media_object_id,
        input.parser_name.as_deref(),
        input.parser_version.as_deref(),
        &input.detail,
    )
    .await?;
    Ok(AppendOutcome {
        version,
        deduplicated: false,
    })
}

#[derive(Debug, Clone, PartialEq)]
pub struct AppendOutcome {
    pub version: EvidenceVersion,
    pub deduplicated: bool,
}

/// Page one object's versions — newest first, keyset on (version_no).
pub async fn list(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    evidence_id: Uuid,
    cursor: Option<&str>,
    limit: usize,
) -> Result<VersionPage, EvidenceError> {
    objects::fetch_in_scope(tx, ctx, evidence_id).await?;
    let mut sql = format!(
        "SELECT {VERSION_COLS} FROM evidence_versions WHERE evidence_id = $1"
    );
    let mut params: Vec<sea_orm::Value> = vec![evidence_id.into()];
    if let Some(raw) = cursor {
        let (at, id) = crate::db::cursor::decode_keyset(raw)
            .map_err(|_| EvidenceError::retryable("malformed_cursor"))?;
        sql.push_str(" AND (created_at, version_id) < ($2, $3)");
        params.push(at.into());
        params.push(id.into());
    }
    sql.push_str(" ORDER BY created_at DESC, version_id DESC");
    sql.push_str(&format!(" LIMIT {}", limit.saturating_add(1).max(1)));
    let rows = tx
        .query_all(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            &sql,
            params,
        ))
        .await?;
    let mut versions: Vec<EvidenceVersion> = Vec::with_capacity(rows.len());
    for row in rows.iter() {
        versions.push(version_from(row)?);
    }
    let next_cursor = if versions.len() > limit {
        versions.truncate(limit);
        versions
            .last()
            .map(|v| crate::db::cursor::encode_keyset(v.created_at, &v.version_id))
    } else {
        None
    };
    Ok(VersionPage {
        versions,
        next_cursor,
    })
}

#[derive(Debug, Clone, PartialEq)]
pub struct VersionPage {
    pub versions: Vec<EvidenceVersion>,
    pub next_cursor: Option<String>,
}
