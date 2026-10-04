//! Deterministic identities for the revenue lane — the reviewed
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

/// `rev_contracts.contract_id` — deterministic per create command.
pub fn contract_identity(command_id: &Uuid) -> Uuid {
    derive_uuid(
        "ledgermind/finance/revenue/contract/v1",
        &format!("{command_id}"),
    )
}

/// `rev_contract_versions.contract_version_id` — deterministic per
/// create/modify command (one version per command).
pub fn version_identity(command_id: &Uuid) -> Uuid {
    derive_uuid(
        "ledgermind/finance/revenue/contract-version/v1",
        &format!("{command_id}"),
    )
}

/// `rev_obligations.obligation_id` — per version command + key.
pub fn obligation_identity(command_id: &Uuid, obligation_key: &str) -> Uuid {
    derive_uuid(
        "ledgermind/finance/revenue/obligation/v1",
        &format!("{command_id}:{obligation_key}"),
    )
}

/// `rev_billing_events.billing_event_id` — per version command + seq.
pub fn billing_event_identity(command_id: &Uuid, seq: i64) -> Uuid {
    derive_uuid(
        "ledgermind/finance/revenue/billing-event/v1",
        &format!("{command_id}:{seq}"),
    )
}

/// `rev_credit_events.credit_event_id` — deterministic per credit command.
pub fn credit_event_identity(command_id: &Uuid) -> Uuid {
    derive_uuid(
        "ledgermind/finance/revenue/credit-event/v1",
        &format!("{command_id}"),
    )
}

/// `rev_recognition_occurrences.occurrence_id` — per version command +
/// materialization slot (`{obligation_key}:{period_start}` or `CATCHUP`).
pub fn occurrence_identity(command_id: &Uuid, slot: &str) -> Uuid {
    derive_uuid(
        "ledgermind/finance/revenue/recognition-occurrence/v1",
        &format!("{command_id}:{slot}"),
    )
}

/// `rev_contract_events.event_id` — per command and journal slot.
pub fn contract_event_identity(command_id: &Uuid, key: &str) -> Uuid {
    derive_uuid(
        "ledgermind/finance/revenue/contract-event/v1",
        &format!("{command_id}:{key}"),
    )
}

/// A deterministic command id for a job-driven execution — the job's own
/// dedupe identity becomes the command slot, so a re-claimed job replays
/// the same command identity.
pub fn command_slot(job_id: &Uuid, slot: &str) -> Uuid {
    derive_uuid(
        "ledgermind/finance/revenue/command-slot/v1",
        &format!("{job_id}:{slot}"),
    )
}
