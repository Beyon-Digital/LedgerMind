//! Deterministic identities for the receivables lane — same reviewed
//! scheme as `documents::digest`: every row id is
//! `SHA-256(namespace\0key)[:16]`; replays name the same rows and no
//! write consults fresh randomness.

use uuid::Uuid;

use crate::finance::commands::digest;

fn derive_uuid(namespace: &str, key: &str) -> Uuid {
    let d = digest::sha256(format!("{namespace}\0{key}").as_bytes());
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&d[..16]);
    Uuid::from_bytes(bytes)
}

/// `ar_open_items.open_item_id` — deterministic per (entity, origin
/// header), so materialization replays name the same row regardless of
/// which command key carried it (the item is bound to its document,
/// not to a caller's retry nonce).
pub fn open_item_identity(entity_id: &Uuid, origin_header_id: &Uuid) -> Uuid {
    derive_uuid(
        "ledgermind/finance/receivables/open-item/v1",
        &format!("{entity_id}:{origin_header_id}"),
    )
}

/// `ar_settlement_sources.settlement_id` — deterministic per
/// (entity, kind, source ref): the receipt reference, credit-note
/// header, write-off key, or voided header is the natural key.
pub fn settlement_identity(entity_id: &Uuid, kind: &str, source_ref: &str) -> Uuid {
    derive_uuid(
        "ledgermind/finance/receivables/settlement/v1",
        &format!("{entity_id}:{kind}:{source_ref}"),
    )
}

/// `ar_allocation_events.allocation_id` — deterministic per command and
/// its position in the command's allocation batch.
pub fn allocation_identity(command_id: &Uuid, key: &str) -> Uuid {
    derive_uuid(
        "ledgermind/finance/receivables/allocation/v1",
        &format!("{command_id}:{key}"),
    )
}

/// `ar_open_item_events.event_id` — deterministic per command and slot.
pub fn item_event_identity(command_id: &Uuid, key: &str) -> Uuid {
    derive_uuid(
        "ledgermind/finance/receivables/item-event/v1",
        &format!("{command_id}:{key}"),
    )
}

/// `ar_document_conversions.conversion_id` — deterministic per
/// (entity, quote) so re-conversion names the same bound row.
pub fn conversion_identity(entity_id: &Uuid, quote_header_id: &Uuid) -> Uuid {
    derive_uuid(
        "ledgermind/finance/receivables/conversion/v1",
        &format!("{entity_id}:{quote_header_id}"),
    )
}

/// `commercial_document_payments.payment_id` for a receipt allocation —
/// deterministic per allocation event so replays name the same row.
pub fn document_payment_identity(allocation_id: &Uuid) -> Uuid {
    derive_uuid(
        "ledgermind/finance/receivables/document-payment/v1",
        &format!("{allocation_id}"),
    )
}
