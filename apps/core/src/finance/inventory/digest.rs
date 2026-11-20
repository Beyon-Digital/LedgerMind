//! Deterministic identities for the inventory lane — the reviewed
//! scheme of the sibling lanes: every row id is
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

/// `inv_items.item_id` — deterministic per (entity, normalized sku) so a
/// registration replay names the same row.
pub fn item_identity(entity_id: &Uuid, sku_norm: &str) -> Uuid {
    derive_uuid(
        "ledgermind/finance/inventory/item/v1",
        &format!("{entity_id}:{sku_norm}"),
    )
}

/// `inv_warehouses.warehouse_id` — deterministic per (entity, code).
pub fn warehouse_identity(entity_id: &Uuid, code_norm: &str) -> Uuid {
    derive_uuid(
        "ledgermind/finance/inventory/warehouse/v1",
        &format!("{entity_id}:{code_norm}"),
    )
}

/// `inv_locations.location_id` — deterministic per (warehouse, code).
pub fn location_identity(warehouse_id: &Uuid, code_norm: &str) -> Uuid {
    derive_uuid(
        "ledgermind/finance/inventory/location/v1",
        &format!("{warehouse_id}:{code_norm}"),
    )
}

/// `inv_costing_policies.policy_id` — deterministic per
/// (entity, book, version) so re-setting the same version names the
/// same row.
pub fn costing_policy_identity(entity_id: &Uuid, book_id: &Uuid, version: i32) -> Uuid {
    derive_uuid(
        "ledgermind/finance/inventory/costing-policy/v1",
        &format!("{entity_id}:{book_id}:{version}"),
    )
}

/// A command-scoped row identity — for rows with no natural key (a
/// ref-less source document); replays still name the same row.
pub fn command_row_identity(command_id: &Uuid, key: &str) -> Uuid {
    derive_uuid(
        "ledgermind/finance/inventory/command-row/v1",
        &format!("{command_id}:{key}"),
    )
}

/// `inv_source_documents.source_document_id` — deterministic per
/// (entity, kind, external ref) — the natural registration dedupe key.
pub fn source_document_identity(entity_id: &Uuid, kind: &str, external_ref: &str) -> Uuid {
    derive_uuid(
        "ledgermind/finance/inventory/source-document/v1",
        &format!("{entity_id}:{kind}:{external_ref}"),
    )
}

/// `inv_source_document_lines.source_line_id` — deterministic per
/// (document, ordinal).
pub fn source_line_identity(source_document_id: &Uuid, ordinal: i32) -> Uuid {
    derive_uuid(
        "ledgermind/finance/inventory/source-line/v1",
        &format!("{source_document_id}:{ordinal}"),
    )
}

/// `inv_stock_movements.movement_id` — deterministic per command and
/// the movement's slot inside it (a cancel writes a return leg beside
/// the dispatch leg); replay names the same row.
pub fn movement_identity(command_id: &Uuid, key: &str) -> Uuid {
    derive_uuid(
        "ledgermind/finance/inventory/movement/v1",
        &format!("{command_id}:{key}"),
    )
}

/// The slot string a movement derives its id from. `None` and `Some(0)` are
/// the single-line command's `movement:0`; `Some(n)` is `movement:{n}`.
pub fn movement_slot(slot: Option<u32>) -> String {
    format!("movement:{}", slot.unwrap_or(0))
}

/// The nested journal key of a movement: the bare `base` (`receipt`,
/// `issue`, `adjust`, ...) for the first line, `base:{n}` for line `n`.
pub fn journal_key(base: &str, slot: Option<u32>) -> String {
    match slot {
        None | Some(0) => base.to_string(),
        Some(n) => format!("{base}:{n}"),
    }
}

/// The slot string of the reservation event an issue writes.
pub fn reservation_event_slot(slot: Option<u32>) -> String {
    format!("reservation-event:{}", slot.unwrap_or(0))
}

/// The slot string a reservation derives its id from. Slot 0 is the
/// single-reservation command's `reservation:0`; a command that earmarks stock
/// for several lines gives line `n` the slot `reservation:{n}`.
pub fn reservation_slot(slot: u32) -> String {
    format!("reservation:{slot}")
}

/// `inv_valuation_layers.layer_id` — one layer row per movement.
pub fn layer_identity(movement_id: &Uuid) -> Uuid {
    derive_uuid(
        "ledgermind/finance/inventory/valuation-layer/v1",
        &format!("{movement_id}"),
    )
}

/// `inv_reservations.reservation_id` — deterministic per command and
/// slot.
pub fn reservation_identity(command_id: &Uuid, key: &str) -> Uuid {
    derive_uuid(
        "ledgermind/finance/inventory/reservation/v1",
        &format!("{command_id}:{key}"),
    )
}

/// `inv_reservation_events.reservation_event_id` — deterministic per
/// command and slot.
pub fn reservation_event_identity(command_id: &Uuid, key: &str) -> Uuid {
    derive_uuid(
        "ledgermind/finance/inventory/reservation-event/v1",
        &format!("{command_id}:{key}"),
    )
}

/// `inv_transfers.transfer_id` — deterministic per command and slot.
pub fn transfer_identity(command_id: &Uuid, key: &str) -> Uuid {
    derive_uuid(
        "ledgermind/finance/inventory/transfer/v1",
        &format!("{command_id}:{key}"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A single-line command keeps the identities it had before slots
    /// existed: the strings below were hard-coded in `movements.rs`.
    #[test]
    fn single_line_slots_are_the_legacy_strings() {
        for slot in [None, Some(0)] {
            assert_eq!(movement_slot(slot), "movement:0");
            assert_eq!(reservation_event_slot(slot), "reservation-event:0");
            for base in ["receipt", "issue", "adjust", "vendor-return"] {
                assert_eq!(journal_key(base, slot), base);
            }
        }
        let command = Uuid::from_u128(0x1234_5678_9abc_def0_1234_5678_9abc_def0);
        assert_eq!(
            movement_identity(&command, &movement_slot(None)),
            movement_identity(&command, "movement:0")
        );
        assert_eq!(
            reservation_event_identity(&command, &reservation_event_slot(Some(0))),
            reservation_event_identity(&command, "reservation-event:0")
        );
        assert_eq!(
            reservation_identity(&command, &reservation_slot(0)),
            reservation_identity(&command, "reservation:0")
        );
    }

    #[test]
    fn later_reservations_get_their_own_identities() {
        let command = Uuid::from_u128(11);
        let mut ids = std::collections::BTreeSet::new();
        let mut events = std::collections::BTreeSet::new();
        for n in 0..6u32 {
            assert!(ids.insert(reservation_identity(&command, &reservation_slot(n))));
            assert!(events.insert(reservation_event_identity(
                &command,
                &reservation_event_slot(Some(n))
            )));
        }
        assert_eq!(reservation_slot(3), "reservation:3");
    }

    #[test]
    fn later_lines_get_their_own_identities() {
        let command = Uuid::from_u128(7);
        let mut ids = std::collections::BTreeSet::new();
        for n in 0..6u32 {
            assert!(ids.insert(movement_identity(&command, &movement_slot(Some(n)))));
        }
        assert_eq!(movement_slot(Some(2)), "movement:2");
        assert_eq!(journal_key("receipt", Some(2)), "receipt:2");
        assert_eq!(reservation_event_slot(Some(2)), "reservation-event:2");
        assert_ne!(
            journal_key("receipt", Some(1)),
            journal_key("issue", Some(1))
        );
    }
}
