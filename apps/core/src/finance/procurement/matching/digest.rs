//! Deterministic identities for the matching lane — the reviewed
//! `SHA-256(namespace\0key)[:16]` scheme: replays name the same rows
//! and no write consults fresh randomness.

use uuid::Uuid;

use crate::finance::commands::digest;

fn derive_uuid(namespace: &str, key: &str) -> Uuid {
    let d = digest::sha256(format!("{namespace}\0{key}").as_bytes());
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&d[..16]);
    Uuid::from_bytes(bytes)
}

/// `proc_match_policies.policy_id` — per (entity, book scope,
/// revision): a superseded revision never collides with its
/// replacement.
pub fn policy_identity(entity_id: &Uuid, book_id: &Uuid, revision: i64) -> Uuid {
    derive_uuid(
        "ledgermind/finance/procurement/match-policy/v1",
        &format!("{entity_id}:{book_id}:{revision}"),
    )
}

/// `proc_match_links.match_id` — the natural key: one match per
/// (entity, bill) ever, by construction and by unique index.
pub fn match_identity(entity_id: &Uuid, bill_id: &Uuid) -> Uuid {
    derive_uuid(
        "ledgermind/finance/procurement/match/v1",
        &format!("{entity_id}:{bill_id}"),
    )
}

/// `proc_match_lines.match_line_id` — per (match, bill line).
pub fn match_line_identity(match_id: &Uuid, bill_line_id: &Uuid) -> Uuid {
    derive_uuid(
        "ledgermind/finance/procurement/match-line/v1",
        &format!("{match_id}:{bill_line_id}"),
    )
}

/// `proc_match_consumptions.consumption_id` — per (match line,
/// receipt line): the same logical consumption always names the same
/// row.
pub fn consumption_identity(match_line_id: &Uuid, receipt_line_id: &Uuid) -> Uuid {
    derive_uuid(
        "ledgermind/finance/procurement/match-consumption/v1",
        &format!("{match_line_id}:{receipt_line_id}"),
    )
}

/// `proc_match_events.event_id` — per command and slot.
pub fn match_event_identity(command_id: &Uuid, key: &str) -> Uuid {
    derive_uuid(
        "ledgermind/finance/procurement/match-event/v1",
        &format!("{command_id}:{key}"),
    )
}

/// One open tolerance-decision task per parked match.
pub fn match_tolerance_key(match_id: &Uuid) -> String {
    format!("proc-match-tolerance:{match_id}")
}

/// The inventory source document's external ref for a procurement
/// receipt — `register_source_document` dedupes on it, so a
/// re-driven stock fold names the same document.
pub fn receipt_source_ref(receipt_id: &Uuid) -> String {
    format!("proc-receipt:{receipt_id}")
}

/// The inventory source document's external ref for a procurement return
/// document — the vendor-return fold dedupes on it the same way.
pub fn return_source_ref(receipt_id: &Uuid) -> String {
    format!("proc-return:{receipt_id}")
}
