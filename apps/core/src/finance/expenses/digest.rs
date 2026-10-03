//! Deterministic identities for the expenses lane — the same reviewed
//! scheme as `payables::digest`/`documents::digest`: every row id is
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

/// `expense_claims.claim_id` — deterministic per (entity, employee,
/// claim ref norm, ref serial), so registration replays name the same
/// row and the serial-0 claim is the natural dedupe anchor.
pub fn claim_identity(
    entity_id: &Uuid,
    employee_party_id: &Uuid,
    claim_ref_norm: &str,
    ref_serial: i32,
) -> Uuid {
    derive_uuid(
        "ledgermind/finance/expenses/claim/v1",
        &format!("{entity_id}:{employee_party_id}:{claim_ref_norm}:{ref_serial}"),
    )
}

/// `expense_claim_lines.line_id` — deterministic per claim + ordinal.
pub fn line_identity(claim_id: &Uuid, ordinal: i32) -> Uuid {
    derive_uuid(
        "ledgermind/finance/expenses/line/v1",
        &format!("{claim_id}:{ordinal}"),
    )
}

/// `expense_claim_receipts.receipt_id` — deterministic per claim +
/// (receipt number, checksum) so a replayed register names the same row.
pub fn receipt_identity(claim_id: &Uuid, receipt_number: &str, checksum: &str) -> Uuid {
    derive_uuid(
        "ledgermind/finance/expenses/receipt/v1",
        &format!("{claim_id}:{receipt_number}:{checksum}"),
    )
}

/// `expense_claim_events.event_id` — deterministic per command and slot.
pub fn claim_event_identity(command_id: &Uuid, key: &str) -> Uuid {
    derive_uuid(
        "ledgermind/finance/expenses/claim-event/v1",
        &format!("{command_id}:{key}"),
    )
}

/// `expense_card_clearings.clearing_id` — one clearing per claim that
/// carries company-paid lines.
pub fn clearing_identity(claim_id: &Uuid) -> Uuid {
    derive_uuid(
        "ledgermind/finance/expenses/card-clearing/v1",
        &format!("{claim_id}"),
    )
}

/// `expense_policy_profiles.profile_id` — deterministic per
/// (entity, name, revision).
pub fn profile_identity(entity_id: &Uuid, name: &str, revision: i32) -> Uuid {
    derive_uuid(
        "ledgermind/finance/expenses/policy-profile/v1",
        &format!("{entity_id}:{name}:{revision}"),
    )
}

/// `expense_policy_rates.rate_id` — deterministic per
/// (profile, kind, category, effective_from).
pub fn rate_identity(
    profile_id: &Uuid,
    rate_kind: &str,
    category: &str,
    effective_from: &str,
) -> Uuid {
    derive_uuid(
        "ledgermind/finance/expenses/policy-rate/v1",
        &format!("{profile_id}:{rate_kind}:{category}:{effective_from}"),
    )
}

/// Bound-draft slot keys — claim-derived (not submit-key-derived) so a
/// re-submit after REJECT/deny rebinds the same draft identities.
pub fn bound_draft_key(claim_id: &Uuid, slot: &str) -> String {
    format!("{claim_id}:bound:{slot}")
}

/// A derived command id for a second document issue inside one command
/// — the payables MATERIALIZED event identities are
/// `digest(command_id, "materialize")`, so two payables in one commit
/// need distinct command slots (deterministic, replay-consistent).
pub fn command_slot(command_id: &Uuid, slot: &str) -> Uuid {
    derive_uuid(
        "ledgermind/finance/expenses/command-slot/v1",
        &format!("{command_id}:{slot}"),
    )
}

/// The stable dedupe key for a same-employee+reference conflict
/// WorkItem — repeated conflicting registrations converge on one open
/// task.
pub fn ref_conflict_key(entity_id: &Uuid, employee_party_id: &Uuid, ref_norm: &str) -> String {
    format!("exp-ref-conflict:{entity_id}:{employee_party_id}:{ref_norm}")
}

/// The stable dedupe key for a duplicate-receipt review WorkItem — one
/// open review task per flagged claim.
pub fn receipt_review_key(claim_id: &Uuid) -> String {
    format!("exp-receipt-review:{claim_id}")
}
