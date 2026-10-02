//! Deterministic identities + the issued-snapshot digest (§10.2/§10.4).
//! Every row id is `SHA-256(namespace\0key)[:16]` — replays name the same
//! rows and no write consults fresh randomness, matching the reviewed
//! scheme `commands::digest` uses.

use uuid::Uuid;

use crate::finance::commands::digest;

fn derive_uuid(namespace: &str, key: &str) -> Uuid {
    let d = digest::sha256(format!("{namespace}\0{key}").as_bytes());
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&d[..16]);
    Uuid::from_bytes(bytes)
}

/// `commercial_headers_v2.header_id` — deterministic per
/// (entity, kind, idempotency key), so a retried create names the same
/// row (the receipt's own dedupe replays first anyway).
pub fn document_identity(entity_id: &Uuid, kind: &str, idempotency_key: &str) -> Uuid {
    derive_uuid(
        "ledgermind/finance/commercial/document/v1",
        &format!("{entity_id}:{kind}:{idempotency_key}"),
    )
}

/// `commercial_lines_v2.line_id` — stable per (header, ordinal).
pub fn line_identity(header_id: &Uuid, ordinal: i32) -> Uuid {
    derive_uuid(
        "ledgermind/finance/commercial/document-line/v1",
        &format!("{header_id}:{ordinal}"),
    )
}

/// `commercial_line_taxes.line_tax_id`.
pub fn line_tax_identity(line_id: &Uuid, component_ordinal: i32) -> Uuid {
    derive_uuid(
        "ledgermind/finance/commercial/line-tax/v1",
        &format!("{line_id}:{component_ordinal}"),
    )
}

/// `commercial_document_series.series_id` — deterministic per
/// (entity, kind, code).
pub fn series_identity(entity_id: &Uuid, kind: &str, code: &str) -> Uuid {
    derive_uuid(
        "ledgermind/finance/commercial/document-series/v1",
        &format!("{entity_id}:{kind}:{code}"),
    )
}

/// `commercial_document_schedules.schedule_id`.
pub fn schedule_identity(header_id: &Uuid, seq: i32) -> Uuid {
    derive_uuid(
        "ledgermind/finance/commercial/document-schedule/v1",
        &format!("{header_id}:{seq}"),
    )
}

/// `commercial_document_credits.credit_id` — deterministic per
/// (credit header, target-or-"independent").
pub fn credit_identity(key: &str) -> Uuid {
    derive_uuid("ledgermind/finance/commercial/document-credit/v1", key)
}

/// `commercial_document_fulfillments.fulfillment_id`.
pub fn fulfillment_identity(header_id: &Uuid) -> Uuid {
    derive_uuid(
        "ledgermind/finance/commercial/document-fulfillment/v1",
        &format!("{header_id}"),
    )
}

/// The draft's temporary reference — visibly distinct from any issued
/// number (`DRAFT-` prefix + header-id tail).
pub fn temporary_ref(header_id: &Uuid) -> String {
    format!("DRAFT-{}", &header_id.to_string()[..13])
}

/// SHA-256 hex of the canonical issued snapshot — the byte-stable digest
/// the header row and its evidence object both carry.
pub fn snapshot_digest(canonical: &serde_json::Value) -> String {
    digest::sha256_hex(&format!(
        "ledgermind/finance/commercial/document-snapshot/v1\0{}",
        digest::canonical_json(canonical)
    ))
}
