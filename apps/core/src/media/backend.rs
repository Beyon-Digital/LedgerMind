//! Media object backends — pluggable byte storage behind a small interface.
//!
//! * `azure` — the production path: private blob storage configured through
//!   the same `AZURE_STORAGE_ACCOUNT_*` env vault settings the document vault
//!   uses; container from `MEDIA_CONTAINER` (default `media`). Direct uploads
//!   get a single-blob write SAS (create+write only — never read) expiring in
//!   15 minutes, matching the vault's TTL contract.
//! * `local` — deterministic filesystem backend under `MEDIA_STORAGE_ROOT`
//!   for dev and tests; direct-upload minting returns `None` so callers fall
//!   back to streaming the bytes through the REST upload endpoint.
//!
//! Backend selection is env-only and fail-fast: `MEDIA_STORAGE_BACKEND` picks
//! the implementation (`local`|`azure`); absent → `azure` when ALL THREE vault
//! account envs (`AZURE_STORAGE_ACCOUNT_{NAME,URL,KEY}`) are present, else
//! `local`. `MEDIA_MAX_UPLOAD_BYTES` caps object size (default 25 MiB).

use chrono::{DateTime, Duration, Utc};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use uuid::Uuid;

use crate::vault::{self, VaultConfigurationError, VaultSettings};

/// Default Azure container for media objects.
pub const MEDIA_CONTAINER_DEFAULT: &str = "media";
/// Default object size cap (25 MiB).
pub const MEDIA_MAX_UPLOAD_BYTES_DEFAULT: u64 = 25 * 1024 * 1024;
/// Upload SAS TTL — same 15-minute contract as the document vault.
pub const UPLOAD_SAS_TTL_MINUTES: i64 = vault::SAS_TTL_MINUTES;

pub const MEDIA_STORAGE_BACKEND_ENV: &str = "MEDIA_STORAGE_BACKEND";
pub const MEDIA_STORAGE_ROOT_ENV: &str = "MEDIA_STORAGE_ROOT";
pub const MEDIA_CONTAINER_ENV: &str = "MEDIA_CONTAINER";
pub const MEDIA_MAX_UPLOAD_BYTES_ENV: &str = "MEDIA_MAX_UPLOAD_BYTES";

/// Bucket-storage failures.
#[derive(Debug)]
pub enum MediaBackendError {
    /// Backend/misconfiguration (missing env, unwritable root).
    Config(String),
    /// Storage driver failure (I/O or Azure SDK).
    Storage(String),
    /// Stored object crossed the configured size cap while being fetched —
    /// direct uploads can exceed their declared size, so reads stay bounded.
    TooLarge {
        /// Bytes observed before the fetch aborted (lower bound).
        size: u64,
        /// Configured cap.
        limit: u64,
    },
}

impl std::fmt::Display for MediaBackendError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            MediaBackendError::Config(m) => write!(f, "media backend misconfiguration: {m}"),
            MediaBackendError::Storage(m) => write!(f, "media storage error: {m}"),
            MediaBackendError::TooLarge { size, limit } => write!(
                f,
                "stored object exceeds the media size cap ({size} bytes read, limit {limit})"
            ),
        }
    }
}
impl std::error::Error for MediaBackendError {}

impl From<VaultConfigurationError> for MediaBackendError {
    fn from(e: VaultConfigurationError) -> Self {
        MediaBackendError::Config(e.to_string())
    }
}

/// A write SAS issued for direct upload, plus the reserved object key.
#[derive(Debug, Clone, PartialEq)]
pub struct UploadGrant {
    pub object_key: String,
    /// `None` for the local backend — the caller streams through REST instead.
    pub url: Option<String>,
    pub expires_at: DateTime<Utc>,
}

/// A read grant for an existing object — a directly-GETtable URL where the
/// backend supports one (Azure read-only SAS, same 15-minute TTL contract as
/// the document vault). `url` is `None` on the local backend; callers fall
/// back to the authenticated REST download route.
#[derive(Debug, Clone, PartialEq)]
pub struct ReadGrant {
    pub url: Option<String>,
    pub expires_at: DateTime<Utc>,
}

/// Sanitize an original filename for embedding in an object key: keep
/// alphanumerics, `.`, `-`, `_`; collapse everything else to `-`; clamp to
/// 96 chars; never empty.
pub fn sanitize_filename(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len().min(96));
    let mut last_dash = false;
    for ch in raw.trim().chars() {
        let ok = ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '_');
        if ok {
            out.push(ch);
            last_dash = false;
        } else if !last_dash {
            out.push('-');
            last_dash = true;
        }
        if out.len() >= 96 {
            break;
        }
    }
    let trimmed = out.trim_matches(|c| c == '-' || c == '.');
    let trimmed = if trimmed.is_empty() { "file" } else { trimmed };
    trimmed.chars().take(96).collect()
}

/// Build the canonical object key `{tenant}/{yyyy}/{mm}/{uuid}/{name}`.
pub fn object_key(tenant_id: &str, filename: &str, now: DateTime<Utc>) -> String {
    format!(
        "{}/{:04}/{:02}/{}/{}",
        tenant_id,
        now.format("%Y"),
        now.format("%m"),
        Uuid::new_v4(),
        sanitize_filename(filename)
    )
}

/// Hex SHA-256 of a byte slice.
pub fn sha256_hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for b in digest {
        let _ = write!(out, "{b:02x}");
    }
    out
}

/// Resolve the configured size cap (fail-fast on a non-numeric value).
pub fn max_bytes() -> Result<u64, MediaBackendError> {
    match std::env::var(MEDIA_MAX_UPLOAD_BYTES_ENV) {
        Ok(s) if !s.trim().is_empty() => match s.trim().parse::<u64>() {
            Ok(v) if v > 0 => Ok(v),
            _ => Err(MediaBackendError::Config(format!(
                "{MEDIA_MAX_UPLOAD_BYTES_ENV} must be a positive integer, got {s:?}"
            ))),
        },
        _ => Ok(MEDIA_MAX_UPLOAD_BYTES_DEFAULT),
    }
}

/// Byte storage for media objects.
pub enum MediaBackend {
    /// Filesystem under `root` (dev/tests).
    Local { root: PathBuf },
    /// Azure blob storage; `bucket` naming uses the container.
    Azure {
        settings: VaultSettings,
        container: String,
    },
}

impl MediaBackend {
    /// The bucket label persisted on `media_objects.bucket`.
    pub fn bucket_name(&self) -> String {
        match self {
            MediaBackend::Local { .. } => "local".to_string(),
            MediaBackend::Azure { container, .. } => container.clone(),
        }
    }

    /// Resolve the backend from the environment (fail-fast).
    pub fn from_env() -> Result<MediaBackend, MediaBackendError> {
        let choice = std::env::var(MEDIA_STORAGE_BACKEND_ENV)
            .unwrap_or_default()
            .trim()
            .to_lowercase();
        // Azure becomes the implicit backend only when the COMPLETE vault
        // credential triple is present — a lone account name must not
        // silently disable local storage.
        let vault_available = [
            vault::AZURE_STORAGE_ACCOUNT_NAME_ENV,
            vault::AZURE_STORAGE_ACCOUNT_URL_ENV,
            vault::AZURE_STORAGE_ACCOUNT_KEY_ENV,
        ]
        .iter()
        .all(|v| {
            std::env::var(v)
                .map(|value| !value.trim().is_empty())
                .unwrap_or(false)
        });
        match choice.as_str() {
            "local" => Self::local_from_env(),
            "azure" => Self::azure_from_env(),
            "" => {
                if vault_available {
                    Self::azure_from_env()
                } else {
                    Self::local_from_env()
                }
            }
            other => Err(MediaBackendError::Config(format!(
                "{MEDIA_STORAGE_BACKEND_ENV} must be 'local' or 'azure', got {other:?}"
            ))),
        }
    }

    fn local_from_env() -> Result<MediaBackend, MediaBackendError> {
        let root =
            std::env::var(MEDIA_STORAGE_ROOT_ENV).unwrap_or_else(|_| "./media_store".to_string());
        Ok(MediaBackend::Local {
            root: PathBuf::from(root),
        })
    }

    fn azure_from_env() -> Result<MediaBackend, MediaBackendError> {
        let settings = vault::load_vault_settings()?;
        let container = std::env::var(MEDIA_CONTAINER_ENV)
            .unwrap_or_else(|_| MEDIA_CONTAINER_DEFAULT.to_string());
        let container = container.trim().to_string();
        if container.is_empty() {
            return Err(MediaBackendError::Config(format!(
                "{MEDIA_CONTAINER_ENV} must not be empty"
            )));
        }
        Ok(MediaBackend::Azure {
            settings,
            container,
        })
    }

    /// Store `bytes` under `key`; returns nothing (row persistence is the
    /// caller's job in the same-scoped write).
    pub async fn put(
        &self,
        key: &str,
        content_type: &str,
        bytes: &[u8],
    ) -> Result<(), MediaBackendError> {
        match self {
            MediaBackend::Local { root } => {
                let root = canonical_root(root)?;
                let path = safe_join(&root, key)?;
                if let Some(parent) = path.parent() {
                    tokio::fs::create_dir_all(parent).await.map_err(|e| {
                        MediaBackendError::Storage(format!("mkdir {parent:?}: {e}"))
                    })?;
                    let resolved = std::fs::canonicalize(parent).map_err(|e| {
                        MediaBackendError::Storage(format!("resolve {parent:?}: {e}"))
                    })?;
                    if !resolved.starts_with(&root) {
                        return Err(MediaBackendError::Storage(format!(
                            "object key {key:?} escapes the media root"
                        )));
                    }
                }
                tokio::fs::write(&path, bytes)
                    .await
                    .map_err(|e| MediaBackendError::Storage(format!("write {path:?}: {e}")))
            }
            MediaBackend::Azure {
                settings,
                container,
            } => {
                let blob = azure_blob_client(settings, container, key);
                blob.put_block_blob(bytes.to_vec())
                    .content_type(content_type.to_string())
                    .await
                    .map_err(|e| MediaBackendError::Storage(format!("put_block_blob: {e}")))?;
                Ok(())
            }
        }
    }

    /// Fetch the bytes for `key`; `None` when the object doesn't exist.
    ///
    /// `cap` bounds the fetch: a stored object can be larger than the size a
    /// client declared at registration (direct-upload SAS carries no length
    /// constraint), so accumulation aborts with `TooLarge` the moment the cap
    /// is crossed instead of buffering the whole blob.
    pub async fn get(&self, key: &str, cap: u64) -> Result<Option<Vec<u8>>, MediaBackendError> {
        match self {
            MediaBackend::Local { root } => {
                let root = canonical_root(root)?;
                let path = safe_join(&root, key)?;
                // Resolve through any symlinks — a link under the root must
                // not redirect reads outside it.
                let resolved = match std::fs::canonicalize(&path) {
                    Ok(r) => r,
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
                    Err(e) => {
                        return Err(MediaBackendError::Storage(format!("resolve {path:?}: {e}")))
                    }
                };
                if !resolved.starts_with(&root) {
                    return Err(MediaBackendError::Storage(format!(
                        "object key {key:?} escapes the media root"
                    )));
                }
                let len = std::fs::metadata(&resolved)
                    .map_err(|e| MediaBackendError::Storage(format!("stat {resolved:?}: {e}")))?
                    .len();
                if len > cap {
                    return Err(MediaBackendError::TooLarge {
                        size: len,
                        limit: cap,
                    });
                }
                tokio::fs::read(&resolved)
                    .await
                    .map(Some)
                    .map_err(|e| MediaBackendError::Storage(format!("read {resolved:?}: {e}")))
            }
            MediaBackend::Azure {
                settings,
                container,
            } => {
                use futures::StreamExt;
                let blob = azure_blob_client(settings, container, key);
                let mut stream = blob.get().into_stream();
                let mut out = Vec::new();
                while let Some(page) = stream.next().await {
                    match page {
                        Ok(resp) => {
                            let chunk = resp.data.collect().await.map_err(|e| {
                                MediaBackendError::Storage(format!("get body: {e}"))
                            })?;
                            out.extend_from_slice(&chunk);
                            if out.len() as u64 > cap {
                                return Err(MediaBackendError::TooLarge {
                                    size: out.len() as u64,
                                    limit: cap,
                                });
                            }
                        }
                        Err(e) => {
                            // Azure surfaces 404 as an error response.
                            let msg = format!("{e}");
                            if msg.contains("404") || msg.contains("BlobNotFound") {
                                return Ok(None);
                            }
                            return Err(MediaBackendError::Storage(format!("get_blob: {msg}")));
                        }
                    }
                }
                Ok(Some(out))
            }
        }
    }

    /// Delete `key`; missing objects are a no-op (idempotent delete).
    pub async fn delete(&self, key: &str) -> Result<(), MediaBackendError> {
        match self {
            MediaBackend::Local { root } => {
                let root = canonical_root(root)?;
                let path = safe_join(&root, key)?;
                // Removing a symlink deletes the link itself, not its target —
                // verify the resolved path stays under the root before unlink.
                if let Ok(resolved) = std::fs::canonicalize(&path) {
                    if !resolved.starts_with(&root) {
                        return Err(MediaBackendError::Storage(format!(
                            "object key {key:?} escapes the media root"
                        )));
                    }
                }
                match tokio::fs::remove_file(&path).await {
                    Ok(()) => Ok(()),
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                    Err(e) => Err(MediaBackendError::Storage(format!("delete {path:?}: {e}"))),
                }
            }
            MediaBackend::Azure {
                settings,
                container,
            } => {
                let blob = azure_blob_client(settings, container, key);
                match blob.delete().await {
                    Ok(_) => Ok(()),
                    Err(e) => {
                        let msg = format!("{e}");
                        if msg.contains("404") || msg.contains("BlobNotFound") {
                            Ok(())
                        } else {
                            Err(MediaBackendError::Storage(format!("delete_blob: {msg}")))
                        }
                    }
                }
            }
        }
    }

    /// Mint a read grant for `key` — a read-only single-blob SAS on Azure
    /// (least-privilege: `read` only, 15-minute TTL, matching the vault),
    /// `None` URL on the local backend.
    pub async fn read_grant(
        &self,
        key: &str,
        now: DateTime<Utc>,
    ) -> Result<ReadGrant, MediaBackendError> {
        match self {
            MediaBackend::Local { .. } => Ok(ReadGrant {
                url: None,
                expires_at: now + Duration::minutes(UPLOAD_SAS_TTL_MINUTES),
            }),
            MediaBackend::Azure {
                settings,
                container,
            } => {
                use azure_storage::prelude::*;
                let blob = azure_blob_client(settings, container, key);
                let expires = now + Duration::minutes(UPLOAD_SAS_TTL_MINUTES);
                let sig = blob
                    .shared_access_signature(
                        BlobSasPermissions {
                            read: true,
                            ..Default::default()
                        },
                        to_offset_datetime(expires),
                    )
                    .await
                    .map_err(|e| {
                        MediaBackendError::Storage(format!("read sas signing failed: {e}"))
                    })?;
                let token = sig.token().map_err(|e| {
                    MediaBackendError::Storage(format!("read sas token render failed: {e}"))
                })?;
                Ok(ReadGrant {
                    url: Some(format!(
                        "{}/{container}/{key}?{token}",
                        settings.account_url.trim_end_matches('/')
                    )),
                    expires_at: expires,
                })
            }
        }
    }

    /// Reserve an object key and mint a direct-upload URL (Azure write SAS)
    /// or `None` on the local backend.
    pub async fn upload_grant(
        &self,
        tenant_id: &str,
        filename: &str,
        now: DateTime<Utc>,
    ) -> Result<UploadGrant, MediaBackendError> {
        let key = object_key(tenant_id, filename, now);
        match self {
            MediaBackend::Local { .. } => Ok(UploadGrant {
                object_key: key,
                url: None,
                expires_at: now + Duration::minutes(UPLOAD_SAS_TTL_MINUTES),
            }),
            MediaBackend::Azure {
                settings,
                container,
            } => {
                use azure_storage::prelude::*;
                use azure_storage_blobs::prelude::*;

                let credentials = azure_storage::StorageCredentials::access_key(
                    settings.account_name.clone(),
                    settings.account_key().to_string(),
                );
                let service = BlobServiceClient::new(settings.account_url.clone(), credentials);
                let blob = service
                    .container_client(container.clone())
                    .blob_client(key.clone());
                let expires = now + Duration::minutes(UPLOAD_SAS_TTL_MINUTES);
                let sig = blob
                    .shared_access_signature(
                        BlobSasPermissions {
                            create: true,
                            write: true,
                            ..Default::default()
                        },
                        to_offset_datetime(expires),
                    )
                    .await
                    .map_err(|e| MediaBackendError::Storage(format!("sas signing failed: {e}")))?;
                let token = sig.token().map_err(|e| {
                    MediaBackendError::Storage(format!("sas token render failed: {e}"))
                })?;
                Ok(UploadGrant {
                    object_key: key.clone(),
                    url: Some(format!(
                        "{}/{container}/{key}?{token}",
                        settings.account_url.trim_end_matches('/')
                    )),
                    expires_at: expires,
                })
            }
        }
    }
}

/// Compose the blob client from account env config.
fn azure_blob_client(
    settings: &VaultSettings,
    container: &str,
    key: &str,
) -> azure_storage_blobs::prelude::BlobClient {
    use azure_storage_blobs::prelude::*;

    let credentials = azure_storage::StorageCredentials::access_key(
        settings.account_name.clone(),
        settings.account_key().to_string(),
    );
    BlobServiceClient::new(settings.account_url.clone(), credentials)
        .container_client(container.to_string())
        .blob_client(key.to_string())
}

/// Join `key` under `root`, refusing `..`/absolute segments — object keys are
/// generated by us but the gate is cheap defense-in-depth.
fn safe_join(root: &Path, key: &str) -> Result<PathBuf, MediaBackendError> {
    let mut path = root.to_path_buf();
    for segment in key.split('/') {
        if segment.is_empty() || segment == "." || segment == ".." {
            return Err(MediaBackendError::Config(format!(
                "unsafe object key segment in {key:?}"
            )));
        }
        path.push(segment);
    }
    Ok(path)
}

/// Canonical, absolute form of the storage root — created if absent — used as
/// the boundary every resolved object path must stay under.
fn canonical_root(root: &Path) -> Result<PathBuf, MediaBackendError> {
    std::fs::create_dir_all(root)
        .map_err(|e| MediaBackendError::Config(format!("media root {root:?}: {e}")))?;
    std::fs::canonicalize(root)
        .map_err(|e| MediaBackendError::Config(format!("media root {root:?}: {e}")))
}

fn to_offset_datetime(t: DateTime<Utc>) -> time::OffsetDateTime {
    time::OffsetDateTime::from_unix_timestamp(t.timestamp())
        .unwrap_or(time::OffsetDateTime::UNIX_EPOCH)
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn config() -> ProptestConfig {
        ProptestConfig::with_cases(128)
    }

    #[test]
    // Validates: Requirements 6.5
    fn sanitized_filename_never_escapes() {
        assert_eq!(sanitize_filename("../../etc/passwd"), "etc-passwd");
        assert_eq!(sanitize_filename("a/b\\c.txt"), "a-b-c.txt");
        assert_eq!(sanitize_filename("   "), "file");
        assert_eq!(sanitize_filename("résumé.pdf"), "r-sum-.pdf");
    }

    #[test]
    // Validates: Requirements 6.1
    fn object_key_shape_is_tenant_scoped_dated_uuid_name() {
        let now = DateTime::parse_from_rfc3339("2026-09-19T12:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let key = object_key("tenant-1", "Invoice July.pdf", now);
        let parts: Vec<&str> = key.split('/').collect();
        assert_eq!(parts.len(), 5);
        assert_eq!(parts[0], "tenant-1");
        assert_eq!(parts[1], "2026");
        assert_eq!(parts[2], "09");
        assert!(Uuid::parse_str(parts[3]).is_ok());
        assert_eq!(parts[4], "Invoice-July.pdf");
    }

    #[test]
    // Validates: Requirements 6.1
    fn sha256_known_vector() {
        // SHA-256("abc") = ba7816bf… (NIST vector).
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    // Property: sanitized filenames contain no path separators, are
    // non-empty, and stay within the 96-char clamp — for arbitrary input.
    // Validates: Requirements 6.2
    proptest! {
        #![proptest_config(config())]

        #[test]
        fn sanitized_filenames_are_safe_and_bounded(raw in "\\PC*") {
            let out = sanitize_filename(&raw);
            prop_assert!(!out.is_empty());
            prop_assert!(out.chars().count() <= 96);
            prop_assert!(!out.contains('/'));
            prop_assert!(!out.contains('\\'));
            prop_assert!(out.chars().all(|c| c.is_ascii_alphanumeric()
                || matches!(c, '.' | '-' | '_')));
        }
    }
}
