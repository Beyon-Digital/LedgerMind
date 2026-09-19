//! Media bucket domain object — one `media_objects` row.

use serde::Serialize;

/// A stored media object: the tenant-scoped registry row IS the ownership
/// proof (mirroring `tenant_documents` — cross-tenant rows are invisible by
/// construction, Requirement: perimeter isolation).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MediaObject {
    pub id: String,
    /// Backend bucket: the Azure container name, or `"local"` on disk.
    pub bucket: String,
    /// Storage key `{tenant_id}/{yyyy}/{mm}/{uuid}/{sanitized_filename}`.
    pub object_key: String,
    pub content_type: String,
    pub size_bytes: i64,
    /// Lowercase hex SHA-256 of the stored bytes.
    pub checksum_sha256: String,
    pub original_filename: Option<String>,
    pub uploaded_by_user_id: Option<String>,
    /// Python-isoformat UTC timestamp.
    pub created_at: String,
}
