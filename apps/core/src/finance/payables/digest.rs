//! Deterministic identities for the payables lane — same reviewed
//! scheme as `documents::digest`/`receivables::digest`: every row id is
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

/// `ap_bills.bill_id` — deterministic per (entity, party, vendor ref
/// norm, ref serial), so registration replays name the same row and the
/// serial-0 registration is the natural dedupe anchor.
pub fn bill_identity(
    entity_id: &Uuid,
    party_id: &Uuid,
    vendor_ref_norm: &str,
    ref_serial: i32,
) -> Uuid {
    derive_uuid(
        "ledgermind/finance/payables/bill/v1",
        &format!("{entity_id}:{party_id}:{vendor_ref_norm}:{ref_serial}"),
    )
}

/// `ap_bill_events.event_id` — deterministic per command and slot.
pub fn bill_event_identity(command_id: &Uuid, key: &str) -> Uuid {
    derive_uuid(
        "ledgermind/finance/payables/bill-event/v1",
        &format!("{command_id}:{key}"),
    )
}

/// `ap_open_items.open_item_id` — deterministic per (entity, origin
/// header): the item is bound to its document, not to a caller's retry
/// nonce.
pub fn open_item_identity(entity_id: &Uuid, origin_header_id: &Uuid) -> Uuid {
    derive_uuid(
        "ledgermind/finance/payables/open-item/v1",
        &format!("{entity_id}:{origin_header_id}"),
    )
}

/// `ap_settlement_sources.settlement_id` — deterministic per
/// (entity, kind, source ref): the payment reference, debit-note
/// header, write-off key, or voided header is the natural key.
pub fn settlement_identity(entity_id: &Uuid, kind: &str, source_ref: &str) -> Uuid {
    derive_uuid(
        "ledgermind/finance/payables/settlement/v1",
        &format!("{entity_id}:{kind}:{source_ref}"),
    )
}

/// `ap_allocation_events.allocation_id` — deterministic per command and
/// its position in the command's allocation batch.
pub fn allocation_identity(command_id: &Uuid, key: &str) -> Uuid {
    derive_uuid(
        "ledgermind/finance/payables/allocation/v1",
        &format!("{command_id}:{key}"),
    )
}

/// `ap_open_item_events.event_id` — deterministic per command and slot.
pub fn item_event_identity(command_id: &Uuid, key: &str) -> Uuid {
    derive_uuid(
        "ledgermind/finance/payables/item-event/v1",
        &format!("{command_id}:{key}"),
    )
}

/// `commercial_document_payments.payment_id` for a payment allocation —
/// deterministic per allocation event so replays name the same row.
pub fn document_payment_identity(allocation_id: &Uuid) -> Uuid {
    derive_uuid(
        "ledgermind/finance/payables/document-payment/v1",
        &format!("{allocation_id}"),
    )
}

/// The stable dedupe key for a same-vendor+reference conflict WorkItem —
/// repeated conflicting registrations converge on one open task.
pub fn duplicate_conflict_key(entity_id: &Uuid, party_id: &Uuid, vendor_ref_norm: &str) -> String {
    format!("ap-dup-conflict:{entity_id}:{party_id}:{vendor_ref_norm}")
}

/// The stable dedupe key for a fuzzy-match review WorkItem — one open
/// review task per flagged bill.
pub fn duplicate_review_key(bill_id: &Uuid) -> String {
    format!("ap-dup-review:{bill_id}")
}
