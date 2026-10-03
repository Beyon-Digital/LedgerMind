//! Deterministic identities for the procurement lane — the reviewed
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

/// `proc_budgets.budget_id` — deterministic per command that creates
/// the budget row.
pub fn budget_identity(command_id: &Uuid) -> Uuid {
    derive_uuid(
        "ledgermind/finance/procurement/budget/v1",
        &format!("{command_id}"),
    )
}

/// `proc_budget_events.event_id` — deterministic per (budget, dedupe
/// key): the semantic transition's identity, so a replayed or doubly-
/// submitted transition names the same journal row.
pub fn budget_event_identity(budget_id: &Uuid, dedupe_key: &str) -> Uuid {
    derive_uuid(
        "ledgermind/finance/procurement/budget-event/v1",
        &format!("{budget_id}:{dedupe_key}"),
    )
}

/// `proc_requisitions.requisition_id` — deterministic per create
/// command.
pub fn requisition_identity(command_id: &Uuid) -> Uuid {
    derive_uuid(
        "ledgermind/finance/procurement/requisition/v1",
        &format!("{command_id}"),
    )
}

/// `proc_requisition_lines.requisition_line_id` — per (requisition,
/// line seq).
pub fn requisition_line_identity(requisition_id: &Uuid, seq: i32) -> Uuid {
    derive_uuid(
        "ledgermind/finance/procurement/requisition-line/v1",
        &format!("{requisition_id}:{seq}"),
    )
}

/// `proc_requisition_events.event_id` — per command and slot.
pub fn requisition_event_identity(command_id: &Uuid, key: &str) -> Uuid {
    derive_uuid(
        "ledgermind/finance/procurement/requisition-event/v1",
        &format!("{command_id}:{key}"),
    )
}

/// `proc_purchase_orders.po_id` — deterministic per create/convert
/// command.
pub fn po_identity(command_id: &Uuid) -> Uuid {
    derive_uuid(
        "ledgermind/finance/procurement/purchase-order/v1",
        &format!("{command_id}"),
    )
}

/// `proc_po_lines.po_line_id` — per (po, line seq).
pub fn po_line_identity(po_id: &Uuid, seq: i32) -> Uuid {
    derive_uuid(
        "ledgermind/finance/procurement/po-line/v1",
        &format!("{po_id}:{seq}"),
    )
}

/// `proc_po_events.event_id` — per command and slot.
pub fn po_event_identity(command_id: &Uuid, key: &str) -> Uuid {
    derive_uuid(
        "ledgermind/finance/procurement/po-event/v1",
        &format!("{command_id}:{key}"),
    )
}

/// `proc_receipts.receipt_id` — the natural key: one physical delivery
/// / return document per (entity, po, doc kind, normalized ref). A
/// resubmission under any command names the same row — dedupe and
/// conflict detection share one identity.
pub fn receipt_identity(entity_id: &Uuid, po_id: &Uuid, doc_kind: &str, ref_norm: &str) -> Uuid {
    derive_uuid(
        "ledgermind/finance/procurement/receipt/v1",
        &format!("{entity_id}:{po_id}:{doc_kind}:{ref_norm}"),
    )
}

/// `proc_receipt_lines.receipt_line_id` — per (receipt, po line).
pub fn receipt_line_identity(receipt_id: &Uuid, po_line_id: &Uuid) -> Uuid {
    derive_uuid(
        "ledgermind/finance/procurement/receipt-line/v1",
        &format!("{receipt_id}:{po_line_id}"),
    )
}

/// `proc_receipt_events.event_id` — per command and slot.
pub fn receipt_event_identity(command_id: &Uuid, key: &str) -> Uuid {
    derive_uuid(
        "ledgermind/finance/procurement/receipt-event/v1",
        &format!("{command_id}:{key}"),
    )
}

/// The stable dedupe key for a same-ref-different-facts receipt
/// conflict WorkItem — repeated conflicting submissions converge on
/// one open task.
pub fn receipt_conflict_key(
    entity_id: &Uuid,
    po_id: &Uuid,
    doc_kind: &str,
    ref_norm: &str,
) -> String {
    format!("proc-receipt-conflict:{entity_id}:{po_id}:{doc_kind}:{ref_norm}")
}

/// One open budget-shortfall task per parked requisition or PO.
pub fn budget_shortfall_key(source_kind: &str, source_id: &Uuid) -> String {
    format!("proc-budget-shortfall:{source_kind}:{source_id}")
}

/// One open over-receipt review per parked receipt.
pub fn over_receipt_key(receipt_id: &Uuid) -> String {
    format!("proc-over-receipt:{receipt_id}")
}
