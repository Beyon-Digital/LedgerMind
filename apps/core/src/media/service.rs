//! Media bucket service — tenant-scoped registry plus byte storage.
//!
//! * Registry rows live in `media_objects` inside the acting tenant's scope —
//!   the row IS the ownership proof (Req 6.1/6.3 posture, mirroring
//!   `tenant_documents`).
//! * Bytes go through the pluggable [`MediaBackend`] (local disk or Azure
//!   blob); row + bytes are written in one request: bytes first, then the
//!   row — a row failure deletes the just-stored bytes so a storage orphan
//!   never advertises itself.
//! * `upload_url` mints a direct-upload grant: on Azure a single-blob
//!   create+write SAS (15-min TTL, same contract as the vault); on local the
//!   url is `None` and clients POST the bytes through the REST endpoint.

use chrono::{DateTime, Utc};
use sea_orm::{ConnectionTrait, DbBackend, Statement};
use uuid::Uuid;

use crate::auth::TenantContext;
use crate::db::{self, DbRegistry};
use crate::errors::PersistenceError;
use crate::media::backend::{
    max_bytes, object_key, sha256_hex, MediaBackend, MediaBackendError, UploadGrant,
};
use crate::media::model::MediaObject;
use crate::render;

#[derive(Debug)]
pub enum MediaError {
    Validation {
        field: String,
        message: String,
    },
    /// Object exceeds the configured size cap.
    TooLarge {
        size: u64,
        limit: u64,
    },
    NotFound(String),
    /// Registry miss — the row is absent from the acting tenant's scope
    /// (Req 6.2 maps this to FORBIDDEN, distinct from missing bytes).
    Forbidden(String),
    Persistence(PersistenceError),
    Backend(MediaBackendError),
}

impl MediaError {
    fn validation(field: &str, message: impl Into<String>) -> MediaError {
        MediaError::Validation {
            field: field.to_string(),
            message: message.into(),
        }
    }

    pub fn message(&self) -> String {
        match self {
            MediaError::Validation { message, .. } => message.clone(),
            MediaError::TooLarge { size, limit } => {
                format!("object of {size} bytes exceeds the {limit}-byte cap")
            }
            MediaError::NotFound(m) => m.clone(),
            MediaError::Forbidden(m) => m.clone(),
            MediaError::Persistence(e) => e.to_string(),
            MediaError::Backend(e) => e.to_string(),
        }
    }
}

impl std::fmt::Display for MediaError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message())
    }
}
impl std::error::Error for MediaError {}

impl From<PersistenceError> for MediaError {
    fn from(e: PersistenceError) -> Self {
        MediaError::Persistence(e)
    }
}
impl From<MediaBackendError> for MediaError {
    fn from(e: MediaBackendError) -> Self {
        MediaError::Backend(e)
    }
}

fn db_err(e: sea_orm::DbErr) -> MediaError {
    MediaError::Persistence(db::routing::db_err(e))
}

async fn scoped<T, F>(registry: &DbRegistry, ctx: &TenantContext, f: F) -> Result<T, MediaError>
where
    T: 'static,
    F: for<'c> FnOnce(
        &'c sea_orm::DatabaseTransaction,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<T, MediaError>> + Send + 'c>,
    >,
{
    let target = db::routing::resolve_target(registry, ctx).await?;
    db::with_tenant_connection::<T, MediaError, _>(registry, target, f).await
}

fn row_to_media(row: &sea_orm::QueryResult) -> Result<MediaObject, MediaError> {
    let created_at: DateTime<Utc> = row.try_get("", "created_at").map_err(db::routing::db_err)?;
    Ok(MediaObject {
        id: row.try_get("", "id").map_err(db::routing::db_err)?,
        bucket: row.try_get("", "bucket").map_err(db::routing::db_err)?,
        object_key: row.try_get("", "object_key").map_err(db::routing::db_err)?,
        content_type: row
            .try_get("", "content_type")
            .map_err(db::routing::db_err)?,
        size_bytes: row.try_get("", "size_bytes").map_err(db::routing::db_err)?,
        checksum_sha256: row
            .try_get("", "checksum_sha256")
            .map_err(db::routing::db_err)?,
        original_filename: row
            .try_get("", "original_filename")
            .map_err(db::routing::db_err)?,
        uploaded_by_user_id: row
            .try_get("", "uploaded_by_user_id")
            .map_err(db::routing::db_err)?,
        created_at: render::format_utc_isoformat(created_at),
    })
}

const MEDIA_SELECT: &str = "SELECT id::text AS id, bucket, object_key, content_type, \
     size_bytes, checksum_sha256, original_filename, \
     uploaded_by_user_id::text AS uploaded_by_user_id, created_at \
     FROM media_objects";

/// Store `bytes` under a fresh tenant-scoped key and register the row.
/// `filename`/`content_type` are the caller-supplied descriptors; size is
/// capped by `MEDIA_MAX_UPLOAD_BYTES`.
pub async fn upload(
    registry: &DbRegistry,
    ctx: &TenantContext,
    backend: &MediaBackend,
    filename: &str,
    content_type: &str,
    bytes: &[u8],
) -> Result<MediaObject, MediaError> {
    let cap = max_bytes()?;
    if bytes.len() as u64 > cap {
        return Err(MediaError::TooLarge {
            size: bytes.len() as u64,
            limit: cap,
        });
    }
    if content_type.trim().is_empty() {
        return Err(MediaError::validation(
            "content_type",
            "content_type must not be empty",
        ));
    }

    let key = object_key(&ctx.tenant_id, filename, Utc::now());
    let checksum = sha256_hex(bytes);
    let bucket = backend.bucket_name();

    // Bytes first, then the registry row; on row failure the stored bytes are
    // removed so no orphan object advertises itself.
    backend.put(&key, content_type, bytes).await?;
    let id = Uuid::new_v4().to_string();
    let result = scoped(registry, ctx, {
        let id = id.clone();
        let bucket = bucket.clone();
        let key = key.clone();
        let checksum = checksum.clone();
        let filename = filename.to_string();
        let content_type = content_type.to_string();
        let size = bytes.len() as i64;
        let uploaded_by = ctx.user_id.clone();
        move |tx| {
            Box::pin(async move {
                tx.execute(Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    "INSERT INTO media_objects \
                     (id, bucket, object_key, content_type, size_bytes, \
                      checksum_sha256, original_filename, uploaded_by_user_id) \
                     VALUES ($1::uuid, $2::text, $3::text, $4::varchar, $5, $6::varchar, \
                             $7::text, $8::uuid)",
                    [
                        id.into(),
                        bucket.into(),
                        key.into(),
                        content_type.into(),
                        size.into(),
                        checksum.into(),
                        filename.into(),
                        uploaded_by.into(),
                    ],
                ))
                .await
                .map_err(db_err)?;
                Ok(())
            })
        }
    })
    .await;

    if let Err(e) = result {
        let _ = backend.delete(&key).await;
        return Err(e);
    }
    get_object(registry, ctx, &id).await
}

/// Register a media object whose bytes were (or will be) uploaded directly —
/// used by the `upload-url` flow. Declared `size_bytes` is validated against
/// the cap; the stored checksum column records `"pending"` until the object
/// is fetched/verified.
pub async fn register(
    registry: &DbRegistry,
    ctx: &TenantContext,
    backend: &MediaBackend,
    grant: &UploadGrant,
    filename: &str,
    content_type: &str,
    declared_size: u64,
) -> Result<MediaObject, MediaError> {
    let cap = max_bytes()?;
    if declared_size > cap {
        return Err(MediaError::TooLarge {
            size: declared_size,
            limit: cap,
        });
    }
    let id = Uuid::new_v4().to_string();
    scoped(registry, ctx, {
        let id = id.clone();
        let bucket = backend.bucket_name();
        let key = grant.object_key.clone();
        let filename = filename.to_string();
        let content_type = content_type.to_string();
        let size = declared_size as i64;
        let uploaded_by = ctx.user_id.clone();
        move |tx| {
            Box::pin(async move {
                tx.execute(Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    "INSERT INTO media_objects \
                     (id, bucket, object_key, content_type, size_bytes, \
                      checksum_sha256, original_filename, uploaded_by_user_id) \
                     VALUES ($1::uuid, $2::text, $3::text, $4::varchar, $5, 'pending', \
                             $6::text, $7::uuid)",
                    [
                        id.into(),
                        bucket.into(),
                        key.into(),
                        content_type.into(),
                        size.into(),
                        filename.into(),
                        uploaded_by.into(),
                    ],
                ))
                .await
                .map_err(db_err)?;
                Ok(())
            })
        }
    })
    .await?;
    get_object(registry, ctx, &id).await
}

/// Mint a direct-upload grant (SAS on Azure; `url=None` on local).
pub async fn upload_url(
    ctx: &TenantContext,
    backend: &MediaBackend,
    filename: &str,
) -> Result<UploadGrant, MediaError> {
    if filename.trim().is_empty() {
        return Err(MediaError::validation(
            "filename",
            "filename must not be empty",
        ));
    }
    Ok(backend
        .upload_grant(&ctx.tenant_id, filename, Utc::now())
        .await?)
}

/// Fetch the registry row only (metadata endpoint).
pub async fn get_object(
    registry: &DbRegistry,
    ctx: &TenantContext,
    id: &str,
) -> Result<MediaObject, MediaError> {
    let uuid = Uuid::parse_str(id)
        .map_err(|_| MediaError::Forbidden(format!("media object '{id}' not found")))?
        .to_string();
    let id_label = id.to_string();
    scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            let row = tx
                .query_one(Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    format!("{MEDIA_SELECT} WHERE id = $1::uuid"),
                    [uuid.into()],
                ))
                .await
                .map_err(db_err)?
                .ok_or_else(|| {
                    MediaError::Forbidden(format!("media object '{id_label}' not found"))
                })?;
            row_to_media(&row)
        })
    })
    .await
}

/// Download bytes for a media object (tenant-scoped).
pub async fn download(
    registry: &DbRegistry,
    ctx: &TenantContext,
    backend: &MediaBackend,
    id: &str,
) -> Result<(MediaObject, Vec<u8>), MediaError> {
    let mut object = get_object(registry, ctx, id).await?;
    // The size cap is enforced INSIDE the fetch (`get` aborts mid-stream), so
    // a direct-uploaded blob that exceeded its declared size can't exhaust
    // memory before the check runs.
    let cap = max_bytes()?;
    let bytes = match backend.get(&object.object_key, cap).await {
        Ok(Some(b)) => b,
        Ok(None) => {
            return Err(MediaError::NotFound(format!(
                "object bytes for '{id}' absent"
            )))
        }
        Err(MediaBackendError::TooLarge { size, limit }) => {
            // An oversized blob is by definition an unverified direct upload —
            // drop the bytes and the row so the listing stays truthful.
            let _ = backend.delete(&object.object_key).await;
            let _ = delete_row(registry, ctx, &object.id).await;
            return Err(MediaError::TooLarge { size, limit });
        }
        Err(e) => return Err(e.into()),
    };
    // Direct-upload rows register with `checksum_sha256 = "pending"` — the
    // first download verifies what actually landed (the cap was enforced
    // during the fetch above) and records the true checksum so later reads
    // are pinned to verified content.
    if object.checksum_sha256 == "pending" {
        let checksum = sha256_hex(&bytes);
        let size = bytes.len() as i64;
        let id_owned = object.id.clone();
        scoped(registry, ctx, move |tx| {
            Box::pin(async move {
                tx.execute(Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    "UPDATE media_objects SET checksum_sha256 = $2::varchar, \
                     size_bytes = $3 WHERE id = $1::uuid",
                    [id_owned.into(), checksum.into(), size.into()],
                ))
                .await
                .map_err(db_err)?;
                Ok(())
            })
        })
        .await?;
        object.checksum_sha256 = sha256_hex(&bytes);
        object.size_bytes = bytes.len() as i64;
    }
    Ok((object, bytes))
}

async fn delete_row(
    registry: &DbRegistry,
    ctx: &TenantContext,
    id: &str,
) -> Result<(), MediaError> {
    let uuid = id.to_string();
    scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            tx.execute(Statement::from_sql_and_values(
                DbBackend::Postgres,
                "DELETE FROM media_objects WHERE id = $1::uuid",
                [uuid.into()],
            ))
            .await
            .map_err(db_err)?;
            Ok(())
        })
    })
    .await
}

/// Delete a media object: bytes first (a storage failure keeps the row so
/// the delete stays retryable), then the registry row. Backend delete is
/// idempotent on missing objects, so a retry after a partial failure
/// converges.
pub async fn delete(
    registry: &DbRegistry,
    ctx: &TenantContext,
    backend: &MediaBackend,
    id: &str,
) -> Result<MediaObject, MediaError> {
    let object = get_object(registry, ctx, id).await?;
    backend.delete(&object.object_key).await?;
    delete_row(registry, ctx, &object.id).await?;
    Ok(object)
}

/// List media objects, newest first.
pub async fn list(
    registry: &DbRegistry,
    ctx: &TenantContext,
    limit: i64,
    offset: i64,
) -> Result<Vec<MediaObject>, MediaError> {
    let limit = limit.clamp(1, 200);
    let offset = offset.max(0);
    scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            let rows = tx
                .query_all(Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    format!(
                        "{MEDIA_SELECT} ORDER BY created_at DESC, id DESC \
                             LIMIT $1 OFFSET $2"
                    ),
                    [limit.into(), offset.into()],
                ))
                .await
                .map_err(db_err)?;
            rows.iter().map(row_to_media).collect()
        })
    })
    .await
}
