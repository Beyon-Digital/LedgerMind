//! Deterministic identities for the controls lane — SHA-256-derived UUIDs
//! under the `ledgermind/finance/controls/` namespace so every row id is
//! reproducible from its business inputs (replay-safe, never random).

use uuid::Uuid;

use crate::finance::commands::digest::sha256;

fn derive_uuid(namespace: &str, key: &str) -> Uuid {
    let digest = sha256(format!("{namespace}\0{key}").as_bytes());
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&digest[..16]);
    Uuid::from_bytes(bytes)
}

/// `control_id` := H(entity, control_key) — re-seeding/re-registering the
/// same key derives the same identity (upsert anchor).
pub fn definition_identity(entity_id: &Uuid, control_key: &str) -> Uuid {
    derive_uuid(
        "ledgermind/finance/controls/definition/v1",
        &format!("{entity_id}:{control_key}"),
    )
}

/// `policy_id` := H(control, revision) — revisions are deterministic.
pub fn policy_identity(control_id: &Uuid, revision: i32) -> Uuid {
    derive_uuid(
        "ledgermind/finance/controls/policy/v1",
        &format!("{control_id}:{revision}"),
    )
}

/// `evaluation_id` := H(command, control) — one evaluation row per
/// control per evaluate command; replays recompute the same id.
pub fn evaluation_identity(command_id: &Uuid, control_id: &Uuid) -> Uuid {
    derive_uuid(
        "ledgermind/finance/controls/evaluation/v1",
        &format!("{command_id}:{control_id}"),
    )
}

/// `finding_id` := H(entity, dedupe_key) — the same anomaly signature
/// always resolves to the same finding.
pub fn finding_identity(entity_id: &Uuid, dedupe_key: &str) -> Uuid {
    derive_uuid(
        "ledgermind/finance/controls/finding/v1",
        &format!("{entity_id}:{dedupe_key}"),
    )
}
