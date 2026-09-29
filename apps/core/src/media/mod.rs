//! Media bucket — per-tenant object storage with a pluggable byte backend
//! (local disk or Azure private blob) and a tenant-scoped registry
//! (`media_objects`).
//!
//! Read/write paths always resolve through `db::routing` so registry rows are
//! only ever visible to the owning tenant; the object key embeds the tenant id
//! (`{tenant}/{yyyy}/{mm}/{uuid}/{filename}`) for defense-in-depth.

pub mod backend;
pub mod model;
pub mod service;

pub use backend::{
    max_bytes, object_key, sanitize_filename, sha256_hex, MediaBackend, MediaBackendError,
    ReadGrant, UploadGrant, MEDIA_CONTAINER_DEFAULT, MEDIA_CONTAINER_ENV,
    MEDIA_MAX_UPLOAD_BYTES_DEFAULT, MEDIA_MAX_UPLOAD_BYTES_ENV, MEDIA_STORAGE_BACKEND_ENV,
    MEDIA_STORAGE_ROOT_ENV, UPLOAD_SAS_TTL_MINUTES,
};
pub use model::MediaObject;
pub use service::{
    delete, download, get_object, list, list_page, register, stats, upload, upload_url, MediaError,
    MediaPage, MediaStats,
};
