//! Deterministic identities for the settlements lane — same reviewed
//! scheme as `receivables::digest`/`payables::digest`: every row id is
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

/// `payment_records.payment_id` — deterministic per (entity, kind,
/// source_ref): the caller-facing settlement reference names the money
/// event, so a request-key replay names the same row.
pub fn payment_identity(entity_id: &Uuid, kind: &str, source_ref: &str) -> Uuid {
    derive_uuid(
        "ledgermind/finance/settlements/payment/v1",
        &format!("{entity_id}:{kind}:{source_ref}"),
    )
}

/// `payment_events.event_id` — deterministic per command and slot.
pub fn payment_event_identity(command_id: &Uuid, key: &str) -> Uuid {
    derive_uuid(
        "ledgermind/finance/settlements/payment-event/v1",
        &format!("{command_id}:{key}"),
    )
}

/// `payment_intents.intent_id` — deterministic per (entity, prepare
/// command): replaying `payments.prepare` names the same intent; a new
/// command key builds a fresh intent even over identical material.
pub fn intent_identity(entity_id: &Uuid, command_id: &Uuid) -> Uuid {
    derive_uuid(
        "ledgermind/finance/settlements/intent/v1",
        &format!("{entity_id}:{command_id}"),
    )
}

/// `payment_intent_events.event_id` — deterministic per command, intent and
/// slot. One command can move many intents: a payment run's export releases
/// every payment in its file.
pub fn intent_event_identity(command_id: &Uuid, intent_id: &Uuid, key: &str) -> Uuid {
    derive_uuid(
        "ledgermind/finance/settlements/intent-event/v2",
        &format!("{command_id}:{intent_id}:{key}"),
    )
}

/// The material digest a `payment_source_events` claim binds — sha256
/// over the money facts, so the same external event replayed with
/// different material surfaces as `IDEMPOTENCY_CONFLICT`.
pub fn source_material_digest(
    direction: &str,
    amount: &str,
    currency: &str,
    party_id: &Uuid,
    accounting_date: &str,
) -> String {
    digest::sha256_hex(&format!(
        "ledgermind/finance/settlements/source/v1\0{direction}:{amount}:{currency}:{party_id}:{accounting_date}"
    ))
}

/// The exact material an approval binds for a payment intent — the
/// obligations, amounts, payee pin, funding account, value date and
/// connector, not the lifecycle bookkeeping. Any drift requires a new
/// intent (and a new approval), never an edit.
pub struct IntentMaterial<'a> {
    /// Tenant the intent executes under.
    pub entity_id: &'a Uuid,
    /// Book the payment posts to.
    pub book_id: &'a Uuid,
    /// Payee party (vendor).
    pub party_id: &'a Uuid,
    /// Unified settlement currency.
    pub currency: &'a str,
    /// Sorted target list (open item ids + amounts).
    pub targets: &'a serde_json::Value,
    /// Beneficiary pinned at prepare, with its live revision.
    pub beneficiary: Option<(Uuid, i64)>,
    /// How a payment made by hand was paid, and its reference if known.
    pub paid_by: Option<&'a str>,
    pub paid_reference: Option<&'a str>,
    /// Account the money leaves from.
    pub funding_account_id: &'a Uuid,
    /// Declared value date (iso string).
    pub value_date: &'a str,
    /// `live` | `sandbox` connector vocabulary.
    pub connector: &'a str,
    /// Rendered total (4dp money string).
    pub total: &'a str,
}

/// The bound material as canonical json — the approval's `bound_digest`
/// is `intent_digest` over this document.
pub fn intent_material(f: &IntentMaterial<'_>) -> serde_json::Value {
    let mut material = serde_json::json!({
        "contract": "payments.intent/v1",
        "entity_id": f.entity_id.to_string(),
        "book_id": f.book_id.to_string(),
        "party_id": f.party_id.to_string(),
        "currency": f.currency,
        "targets": f.targets,
        "beneficiary_id": f.beneficiary.map(|(id, _)| id.to_string()),
        "beneficiary_revision": f.beneficiary.map(|(_, revision)| revision.to_string()),
        "funding_account_id": f.funding_account_id.to_string(),
        "value_date": f.value_date,
        "connector": f.connector,
        "total": f.total,
    });
    // Only when said, so that every other intent keeps the digest it had.
    if let Some(paid_by) = f.paid_by {
        material["paid_by"] = paid_by.into();
    }
    if let Some(reference) = f.paid_reference {
        material["paid_reference"] = reference.into();
    }
    material
}

/// `sha256` of the canonical intent material — the `bound_digest` the
/// `payments.release` approval binds.
pub fn intent_digest(material: &serde_json::Value) -> String {
    digest::sha256_hex(&digest::canonical_json(material))
}

/// The stable dedupe key for a manual-receipt duplicate-review WorkItem —
/// one open review task per flagged payment.
pub fn duplicate_review_key(payment_id: &Uuid) -> String {
    format!("st-dup-review:{payment_id}")
}

/// The stable dedupe key for a chargeback-review WorkItem.
pub fn chargeback_review_key(payment_id: &Uuid) -> String {
    format!("st-chargeback:{payment_id}")
}

/// The stable dedupe key for a live-release-disabled WorkItem.
pub fn release_disabled_key(intent_id: &Uuid) -> String {
    format!("st-release-disabled:{intent_id}")
}
