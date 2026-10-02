//! Deterministic identity derivation for the provisioning protocol.
//!
//! Retries of the same request must land on the same rows (stable IDs — the
//! idempotency acceptance criterion). Every operation/organization/entity/
//! tenant ID derives from SHA-256 over a namespaced key, extending the same
//! scheme `workspaces::provisioning_id` uses so distinct command families can
//! never collide.

use sha2::{Digest, Sha256};
use uuid::Uuid;

fn derive_uuid(namespace: &str, key: &str) -> Uuid {
    let mut hash = Sha256::new();
    hash.update(namespace.as_bytes());
    hash.update(b"\0");
    hash.update(key.as_bytes());
    let digest = hash.finalize();
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&digest[..16]);
    Uuid::from_bytes(bytes)
}

/// One (requester, operation, idempotency-key) tuple = one operation row.
pub fn operation_id(requester: Uuid, operation: &str, idempotency_key: &str) -> Uuid {
    derive_uuid(
        "ledgermind/identity/operation/v1",
        &format!("{requester}:{operation}:{idempotency_key}"),
    )
}

/// Result IDs derive from the operation itself, so a replayed or retried
/// request re-provisions the same company instead of minting a second.
pub fn provisioned_tenant_id(operation: Uuid) -> Uuid {
    derive_uuid(
        "ledgermind/identity/provision/v1",
        &format!("{operation}:tenant"),
    )
}
pub fn provisioned_entity_id(operation: Uuid) -> Uuid {
    derive_uuid(
        "ledgermind/identity/provision/v1",
        &format!("{operation}:entity"),
    )
}
pub fn provisioned_organization_id(operation: Uuid) -> Uuid {
    derive_uuid(
        "ledgermind/identity/provision/v1",
        &format!("{operation}:organization"),
    )
}

/// Legacy backfill binding (ADR-0002): one existing tenant maps to exactly
/// one derived organization and one derived legal entity — deterministic, so
/// a re-run or a partial repair always lands on the same rows.
pub fn legacy_organization_id(tenant_id: Uuid) -> Uuid {
    derive_uuid(
        "ledgermind/identity/legacy-map/v1",
        &format!("{tenant_id}:organization"),
    )
}
pub fn legacy_entity_id(tenant_id: Uuid) -> Uuid {
    derive_uuid(
        "ledgermind/identity/legacy-map/v1",
        &format!("{tenant_id}:entity"),
    )
}

fn write_canonical(value: &serde_json::Value, out: &mut String) {
    match value {
        serde_json::Value::Null => out.push_str("null"),
        serde_json::Value::Bool(flag) => out.push_str(if *flag { "true" } else { "false" }),
        serde_json::Value::Number(number) => out.push_str(&number.to_string()),
        serde_json::Value::String(text) => {
            out.push_str(&serde_json::to_string(text).unwrap_or_else(|_| "\"\"".to_string()))
        }
        serde_json::Value::Array(items) => {
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                write_canonical(item, out);
            }
            out.push(']');
        }
        serde_json::Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            out.push('{');
            for (index, key) in keys.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                if let Ok(encoded) = serde_json::to_string(key) {
                    out.push_str(&encoded);
                }
                out.push(':');
                write_canonical(&map[*key], out);
            }
            out.push('}');
        }
    }
}

/// Canonical JSON for request digests: recursively sorted object keys with
/// compact separators, so structurally equal requests digest identically.
/// (The command kernel's full digest canonicalization lands with P06; this
/// covers the provisioning request shape.)
pub fn canonical_json(value: &serde_json::Value) -> String {
    let mut out = String::new();
    write_canonical(value, &mut out);
    out
}

/// Stable digest binding (operation, key, payload) → the recorded request.
/// A replay carrying a different payload under the same key is an
/// idempotency conflict, provable from this digest.
pub fn request_digest(operation: &str, canonical_payload: &str) -> String {
    let mut hash = Sha256::new();
    hash.update(b"ledgermind/identity/request/v1\0");
    hash.update(operation.as_bytes());
    hash.update(b"\0");
    hash.update(canonical_payload.as_bytes());
    format!("{:x}", hash.finalize())
}
