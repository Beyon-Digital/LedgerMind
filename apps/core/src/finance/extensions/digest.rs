//! Deterministic identities for the extensions lane — SHA-256-derived
//! UUIDs under the `ledgermind/finance/extensions/` namespace so every
//! row id is reproducible from its business inputs (replay-safe, never
//! random).

use uuid::Uuid;

use crate::finance::commands::digest::sha256;

fn derive_uuid(namespace: &str, key: &str) -> Uuid {
    let digest = sha256(format!("{namespace}\0{key}").as_bytes());
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&digest[..16]);
    Uuid::from_bytes(bytes)
}

/// `activation_id` := H(command_id, event) — one event row per event
/// per command; replays derive the same identity.
pub fn activation_identity(command_id: &Uuid, event: &str) -> Uuid {
    derive_uuid(
        "ledgermind/finance/extensions/activation/v1",
        &format!("{command_id}:{event}"),
    )
}
