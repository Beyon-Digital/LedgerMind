//! Deterministic identities for the jobs substrate — the same
//! namespace-truncation discipline as `commands::digest` (P06), so every
//! durable identity derives from caller-stable keys and never from clocks
//! or RNG. Reuses the kernel's SHA-256 implementation verbatim.

use uuid::Uuid;

use crate::finance::commands::digest::{canonical_json, sha256};

const NS_JOB: &str = "ledgermind/finance/jobs/job/v1";
const NS_OUTBOX: &str = "ledgermind/finance/jobs/outbox/v1";
const NS_DELIVERY: &str = "ledgermind/finance/jobs/delivery/v1";
const NS_INBOX: &str = "ledgermind/finance/jobs/inbox/v1";
const NS_EFFECT: &str = "ledgermind/finance/jobs/effect/v1";
const NS_DEAD: &str = "ledgermind/finance/jobs/dead-letter/v1";

fn derive_uuid(ns: &str, key: &str) -> Uuid {
    let hash = sha256(format!("{ns}\0{key}").as_bytes());
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&hash[..16]);
    Uuid::from_bytes(bytes)
}

/// Job identity — `tenant:dedupe_key`. The dedupe UNIQUE already
/// linearizes; deriving the id keeps the row's identity reproducible from
/// its key alone (recovery-friendly).
pub fn job_identity(tenant_id: &Uuid, dedupe_key: &str) -> Uuid {
    derive_uuid(NS_JOB, &format!("{tenant_id}:{dedupe_key}"))
}

/// Outbox event identity — `entity:event_key`. The caller supplies the
/// stable key (e.g. `"{command_id}:{effect_key}"`); replays of the staging
/// call reproduce the same id.
pub fn outbox_event_id(entity_id: &Uuid, event_key: &str) -> Uuid {
    derive_uuid(NS_OUTBOX, &format!("{entity_id}:{event_key}"))
}

/// Delivery identity — `event:channel` (UNIQUE (event_id, channel)).
pub fn delivery_id(event_id: &Uuid, channel: &str) -> Uuid {
    derive_uuid(NS_DELIVERY, &format!("{event_id}:{channel}"))
}

/// Inbox message identity — `connector:external_event_id` (the dedupe
/// UNIQUE), so a replayed record resolves to the same row id.
pub fn inbox_message_id(connector_id: &str, external_event_id: &str) -> Uuid {
    derive_uuid(NS_INBOX, &format!("{connector_id}:{external_event_id}"))
}

/// External-effect identity — `entity:execution_key` (§7.3 "stable
/// execution key" — same deterministic discipline as P06 effect ids).
pub fn effect_id(entity_id: &Uuid, execution_key: &str) -> Uuid {
    derive_uuid(NS_EFFECT, &format!("{entity_id}:{execution_key}"))
}

/// Dead-letter identity — from its dedupe key (`"<kind>:<source_id>"`).
pub fn dead_letter_id(dedupe_key: &str) -> Uuid {
    derive_uuid(NS_DEAD, dedupe_key)
}

/// Canonical-JSON payload digest — identical bytes to the kernel's
/// `sha256_hex(canonical_json(payload))`.
pub fn payload_digest(payload: &serde_json::Value) -> String {
    crate::finance::commands::digest::sha256_hex(&canonical_json(payload))
}

/// Deterministic retry jitter in `[0, base_ms)`: derived from the row id
/// so a given row always jitters the same way (reproducible — no RNG in
/// durable-path code).
pub fn backoff_jitter_ms(row_id: &Uuid, base_ms: i64) -> i64 {
    if base_ms <= 0 {
        return 0;
    }
    let bytes = row_id.as_bytes();
    let n = u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as i64;
    n.rem_euclid(base_ms)
}
