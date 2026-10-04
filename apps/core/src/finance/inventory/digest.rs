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
