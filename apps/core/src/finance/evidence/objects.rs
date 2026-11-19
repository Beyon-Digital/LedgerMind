//! `evidence_objects` — the write-once anchor rows (§9.3).
//!
//! Identities derive from `(entity, checksum, document_type, book)` — a
//! caller retrying identical content dedupes onto the existing row instead
//! of duplicating it. Scope is enforced at read: a row outside the caller's
//! entity (or bound book) answers `RESOURCE_NOT_FOUND`, the same as absent.
//! Payload columns are trigger-enforced write-once at the storage layer.

use sea_orm::{ConnectionTrait, DatabaseBackend, Statement};
use uuid::Uuid;

use super::digest;
use super::error::EvidenceError;
use super::types::{
    valid_document_type, valid_locator, valid_sha256_hex, EncryptionStatus, EvidenceObject,
    OriginChannel, RecordDocumentInput, RecordOutcome, RetentionClass, ScanStatus,
};
use crate::finance::authorization::ResolvedExecutionContext;

/// Decode one `evidence_objects` row (column order fixed by `OBJECT_COLS`).
pub(crate) const OBJECT_COLS: &str = "evidence_id, entity_id, book_id, document_type, \
    origin_channel, received_at, retention_class, source_media_object_id, \
    source_bucket, source_object_key, checksum_sha256, source_owner_kind, \
    source_owner_id, encryption_status, scan_status, detail, legal_hold, \
    redacted_at, redaction_reason, created_by_kind, created_by_id, created_at, \
    row_version";

pub(crate) fn object_from(row: &sea_orm::QueryResult) -> Result<EvidenceObject, EvidenceError> {
    let get = |name: &str| row.try_get::<Option<Uuid>>("", name);
    Ok(EvidenceObject {
        evidence_id: row.try_get("", "evidence_id")?,
        entity_id: row.try_get("", "entity_id")?,
        book_id: get("book_id")?,
        document_type: row.try_get("", "document_type")?,
        origin_channel: OriginChannel::parse(&row.try_get::<String>("", "origin_channel")?)?,
        received_at: row.try_get("", "received_at")?,
        retention_class: RetentionClass::parse(&row.try_get::<String>("", "retention_class")?)?,
        source_media_object_id: get("source_media_object_id")?,
        source_bucket: row.try_get("", "source_bucket")?,
        source_object_key: row.try_get("", "source_object_key")?,
        checksum_sha256: row.try_get("", "checksum_sha256")?,
        source_owner_kind: row.try_get("", "source_owner_kind")?,
        source_owner_id: row.try_get("", "source_owner_id")?,
        encryption_status: EncryptionStatus::parse(
            &row.try_get::<String>("", "encryption_status")?,
        )?,
        scan_status: ScanStatus::parse(&row.try_get::<String>("", "scan_status")?)?,
        detail: row.try_get("", "detail")?,
        legal_hold: row.try_get("", "legal_hold")?,
        redacted_at: row.try_get("", "redacted_at")?,
        redaction_reason: row.try_get("", "redaction_reason")?,
        created_by_kind: row.try_get("", "created_by_kind")?,
        created_by_id: row.try_get("", "created_by_id")?,
        created_at: row.try_get("", "created_at")?,
        row_version: row.try_get("", "row_version")?,
    })
}

/// Fetch by primary key — no scope gate (internal use only after a caller
/// already scoped, or to distinguish "absent" from "out of scope" inside
/// `fetch_in_scope`).
pub(crate) async fn fetch_by_id(
    tx: &sea_orm::DatabaseTransaction,
    evidence_id: Uuid,
) -> Result<Option<EvidenceObject>, EvidenceError> {
    let row = tx
        .query_one(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            format!("SELECT {OBJECT_COLS} FROM evidence_objects WHERE evidence_id = $1"),
            [evidence_id.into()],
        ))
        .await?;
    row.map(|r| object_from(&r)).transpose()
}

/// Another person's private memory note: an AGENT_MEMORY object in a `user:`
/// scope that is not the caller's. Generic evidence reads treat it as absent.
fn is_foreign_private_note(obj: &EvidenceObject, ctx: &ResolvedExecutionContext) -> bool {
    if obj.document_type != "AGENT_MEMORY" {
        return false;
    }
    let scope = obj
        .detail
        .get("memory_scope")
        .and_then(|v| v.as_str())
        .unwrap_or_default();
    scope.starts_with("user:") && scope != own_private_scope(ctx)
}

/// The caller's own `user:<id>` scope, or an empty string for a service
/// principal (which owns none).
fn own_private_scope(ctx: &ResolvedExecutionContext) -> String {
    match ctx.principal() {
        crate::finance::authorization::Principal::User(id) => format!("user:{id}"),
        crate::finance::authorization::Principal::ServicePrincipal(_) => String::new(),
    }
}

/// The scope-safe read — a row outside the caller's entity, or pinned to a
/// book other than the context's bound book, answers `RESOURCE_NOT_FOUND`
/// (the §9 no-oracle rule: identical to absent).
pub async fn fetch_in_scope(
    tx: &sea_orm::DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    evidence_id: Uuid,
) -> Result<EvidenceObject, EvidenceError> {
    let obj = fetch_by_id(tx, evidence_id)
        .await?
        .ok_or_else(|| EvidenceError::not_found("evidence_object", evidence_id))?;
    if obj.entity_id != ctx.entity_id() || is_foreign_private_note(&obj, ctx) {
        return Err(EvidenceError::not_found("evidence_object", evidence_id));
    }
    if let (Some(bound), Some(ctx_book)) = (obj.book_id, ctx.book_id()) {
        if bound != ctx_book {
            return Err(EvidenceError::not_found("evidence_object", evidence_id));
        }
    }
    Ok(obj)
}

/// Record a new evidence object + its first version (§9.3). Dedupes on the
/// derived identity: identical content in the same scope returns the
/// existing object with `deduplicated = true`.
///
/// Caller scope comes from `ctx` — entity, book default, and `created_by`
/// are never caller-supplied.
pub async fn record(
    tx: &sea_orm::DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    input: &RecordDocumentInput,
) -> Result<RecordOutcome, EvidenceError> {
    valid_document_type(&input.document_type)?;
    valid_sha256_hex(&input.checksum_sha256)?;
    valid_locator(&input.source_bucket, 255, "source_bucket_bounds")?;
    valid_locator(&input.source_object_key, 1024, "source_object_key_bounds")?;
    if !input.detail.is_null() && !input.detail.is_object() {
        return Err(EvidenceError::forbidden("detail_shape"));
    }
    if let Some(sum) = input.detail.get("checksum_sha256") {
        // detail is free-form but must not contradict the identity column.
        if sum.as_str() != Some(input.checksum_sha256.as_str()) {
            return Err(EvidenceError::forbidden("detail_checksum_conflict"));
        }
    }

    // Vault-source verification — when a media row anchors the bytes, the
    // declared locator and checksum must match it (§9.3: the pointer is
    // proven, not just claimed).
    if let Some(media_id) = input.source_media_object_id {
        let media = tx
            .query_one(Statement::from_sql_and_values(
                DatabaseBackend::Postgres,
                "SELECT checksum_sha256, bucket, object_key FROM media_objects WHERE id = $1",
                [media_id.into()],
            ))
            .await?
            .ok_or_else(|| EvidenceError::not_found("media_object", media_id))?;
        let checksum: String = media.try_get("", "checksum_sha256")?;
        let bucket: String = media.try_get("", "bucket")?;
        let key: String = media.try_get("", "object_key")?;
        if checksum != input.checksum_sha256
            || bucket != input.source_bucket
            || key != input.source_object_key
        {
            return Err(EvidenceError::forbidden("source_media_mismatch"));
        }
    }

    // Book pin — explicit choice or the context's bound book; the row must
    // belong to this entity.
    let book_id = input.book_id.or_else(|| ctx.book_id());
    if let Some(book) = book_id {
        let owner: Option<Uuid> = tx
            .query_one(Statement::from_sql_and_values(
                DatabaseBackend::Postgres,
                "SELECT entity_id FROM books WHERE id = $1",
                [book.into()],
            ))
            .await?
            .map(|r| r.try_get("", "entity_id"))
            .transpose()?;
        match owner {
            Some(e) if e == ctx.entity_id() => {}
            _ => return Err(EvidenceError::not_found("book", book)),
        }
    }

    let evidence_id = digest::evidence_identity(
        &ctx.entity_id(),
        &input.checksum_sha256,
        &input.document_type,
        book_id.as_ref(),
    );
    if let Some(existing) = fetch_by_id(tx, evidence_id).await? {
        // Content dedupe — the existing object answers; no new version.
        let latest = super::versions::latest(tx, evidence_id)
            .await?
            .ok_or_else(|| EvidenceError::retryable("evidence_version_missing"))?;
        return Ok(RecordOutcome {
            object: existing,
            version: latest,
            deduplicated: true,
        });
    }

    let (pkind, pid) = principal_tuple(ctx);
    let received_at = input.received_at.unwrap_or_else(chrono::Utc::now);
    let detail = if input.detail.is_null() {
        serde_json::json!({})
    } else {
        input.detail.clone()
    };

    tx.execute(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "INSERT INTO evidence_objects \
         (evidence_id, entity_id, book_id, document_type, origin_channel, \
          received_at, retention_class, source_media_object_id, source_bucket, \
          source_object_key, checksum_sha256, source_owner_kind, source_owner_id, \
          encryption_status, scan_status, detail, created_by_kind, created_by_id) \
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17,$18)",
        [
            evidence_id.into(),
            ctx.entity_id().into(),
            book_id.into(),
            input.document_type.clone().into(),
            input.origin_channel.as_str().into(),
            received_at.into(),
            input.retention_class.as_str().into(),
            input.source_media_object_id.into(),
            input.source_bucket.clone().into(),
            input.source_object_key.clone().into(),
            input.checksum_sha256.clone().into(),
            "entity".into(),
            ctx.entity_id().into(),
            input.encryption_status.as_str().into(),
            ScanStatus::Pending.as_str().into(),
            detail.into(),
            pkind.into(),
            pid.into(),
        ],
    ))
    .await
    .map_err(map_unique_violation)?;
    let object = fetch_by_id(tx, evidence_id)
        .await?
        .ok_or_else(|| EvidenceError::retryable("evidence_insert_missing"))?;

    let version = super::versions::insert_version(
        tx,
        ctx,
        &object,
        &input.checksum_sha256,
        input.size_bytes,
        input.version_media_object_id,
        None,
        None,
        &serde_json::json!({}),
    )
    .await?;

    Ok(RecordOutcome {
        object,
        version,
        deduplicated: false,
    })
}

/// The newest live evidence object registered for a media object, matched on
/// the media id AND its checksum (`objects::record` refuses evidence whose
/// checksum differs from its source media's, so the match is exact). Uses
/// `idx_evidence_objects_checksum`. Redacted objects never match. Book-bound
/// contexts see entity-wide and their own book's rows only.
pub async fn latest_for_source_media(
    tx: &sea_orm::DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    media_id: Uuid,
    media_checksum: &str,
) -> Result<Option<EvidenceObject>, EvidenceError> {
    let mut sql = format!(
        "SELECT {OBJECT_COLS} FROM evidence_objects \
         WHERE entity_id = $1 AND checksum_sha256 = $2 \
           AND source_media_object_id = $3 AND redacted_at IS NULL"
    );
    let mut params: Vec<sea_orm::Value> = vec![
        ctx.entity_id().into(),
        media_checksum.to_string().into(),
        media_id.into(),
    ];
    if let Some(book) = ctx.book_id() {
        sql.push_str(" AND (book_id IS NULL OR book_id = $4)");
        params.push(book.into());
    }
    sql.push_str(" ORDER BY created_at DESC, evidence_id DESC LIMIT 1");
    let row = tx
        .query_one(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            &sql,
            params,
        ))
        .await?;
    row.map(|r| object_from(&r)).transpose()
}

/// Entity-wide listing with keyset pagination (§9.7) — newest first.
/// Book-bound contexts see entity-wide + their book's rows only.
pub async fn list(
    tx: &sea_orm::DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    document_type: Option<&str>,
    cursor: Option<&str>,
    limit: usize,
) -> Result<super::types::ObjectPage, EvidenceError> {
    let mut sql = format!("SELECT {OBJECT_COLS} FROM evidence_objects WHERE entity_id = $1");
    let mut params: Vec<sea_orm::Value> = vec![ctx.entity_id().into()];
    let mut n = 1;
    // Another person's private memory notes never appear in a generic listing.
    n += 1;
    sql.push_str(&format!(
        " AND NOT (document_type = 'AGENT_MEMORY' \
            AND COALESCE(detail->>'memory_scope', '') LIKE 'user:%' \
            AND COALESCE(detail->>'memory_scope', '') <> ${n})"
    ));
    params.push(own_private_scope(ctx).into());
    if let Some(book) = ctx.book_id() {
        n += 1;
        sql.push_str(&format!(" AND (book_id IS NULL OR book_id = ${n})"));
        params.push(book.into());
    }
    if let Some(dt) = document_type {
        valid_document_type(dt)?;
        n += 1;
        sql.push_str(&format!(" AND document_type = ${n}"));
        params.push(dt.to_string().into());
    }
    if let Some(raw) = cursor {
        let (at, id) = crate::db::cursor::decode_keyset(raw)
            .map_err(|_| EvidenceError::retryable("malformed_cursor"))?;
        n += 1;
        sql.push_str(&format!(
            " AND (created_at, evidence_id) < (${n}, ${})",
            n + 1
        ));
        params.push(at.into());
        params.push(id.into());
        n += 1;
    }
    let _ = n;
    sql.push_str(" ORDER BY created_at DESC, evidence_id DESC");
    let fetch = limit.saturating_add(1).max(1);
    sql.push_str(&format!(" LIMIT {fetch}"));

    let rows = tx
        .query_all(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            &sql,
            params,
        ))
        .await?;
    let mut objects: Vec<EvidenceObject> = Vec::with_capacity(rows.len());
    for row in rows.iter() {
        objects.push(object_from(row)?);
    }
    let next_cursor = if objects.len() > limit {
        objects.truncate(limit);
        objects
            .last()
            .map(|o| crate::db::cursor::encode_keyset(o.created_at, &o.evidence_id))
    } else {
        None
    };
    Ok(super::types::ObjectPage {
        objects,
        next_cursor,
    })
}

/// (kind, id) of the resolved principal — storage tuple form.
pub(crate) fn principal_tuple(ctx: &ResolvedExecutionContext) -> (&'static str, Uuid) {
    let p = ctx.principal();
    (p.kind_str(), p.id())
}

/// Unique-violation on insert means a racing identical record won — the
/// retry replays into the dedupe path.
pub(crate) fn map_unique_violation(err: sea_orm::DbErr) -> EvidenceError {
    if matches!(
        err.sql_err(),
        Some(sea_orm::SqlErr::UniqueConstraintViolation(_))
    ) {
        return EvidenceError::retryable("concurrent_evidence_write");
    }
    EvidenceError::from(err)
}
