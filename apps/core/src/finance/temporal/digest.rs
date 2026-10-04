//! Deterministic identities for the temporal lane — a snapshot manifest
//! is content-addressed (like evidence objects): identical facts derive
//! the same `manifest_id`, so a re-capture dedupes to the stored row.

use serde_json::Value;
use uuid::Uuid;

use crate::finance::commands::digest;

/// SHA-256 content digest over the manifest's canonical facts — the
/// recorded cutoff vector, book set, currencies, policy + projection
/// versions, coverage, and both accounting bounds. Wall-clock fields
/// (`recorded_at`, `pg_snapshot`, `created_*`) are provenance of the
/// first capture, never identity inputs: two captures observing the same
/// committed facts are the same manifest.
pub fn manifest_content_digest(content: &Value) -> String {
    digest::sha256_hex(&format!(
        "ledgermind/finance/temporal/manifest/v1\0{}",
        digest::canonical_json(content)
    ))
}

/// The manifest row identity — deterministic from the content digest.
/// A replay of the same capture recomputes the same id; nothing in the
/// scheme consults generated rows.
pub fn manifest_identity(content_digest: &str) -> Uuid {
    derive_uuid("ledgermind/finance/temporal/manifest/v1", content_digest)
}

/// Filter fingerprint for cursor replay safety — binds a cursor to the
/// report + every scope/filter input that produced it (§17.4).
pub fn filter_fp(parts: &Value) -> String {
    let hex = digest::sha256_hex(&format!(
        "ledgermind/finance/temporal/filter/v1\0{}",
        digest::canonical_json(parts)
    ));
    hex[..24].to_string()
}

fn derive_uuid(namespace: &str, key: &str) -> Uuid {
    let digest = digest::sha256(format!("{namespace}\0{key}").as_bytes());
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&digest[..16]);
    Uuid::from_bytes(bytes)
}
