//! Deterministic identities for the workflow kernel — the same reviewed
//! hash scheme `commands::digest` uses: SHA-256 over a namespaced key,
//! first 16 bytes as the UUID. No fresh randomness for persisted ids, so
//! replayed requests reproduce the same rows (dedupe-stable).

use uuid::Uuid;

use crate::finance::commands::digest::{canonical_json, sha256, sha256_hex};

fn derive_uuid(namespace: &str, key: &str) -> Uuid {
    let digest = sha256(format!("{namespace}\0{key}").as_bytes());
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&digest[..16]);
    Uuid::from_bytes(bytes)
}

fn hash_key(parts: &[String]) -> String {
    canonical_json(&serde_json::Value::Array(
        parts
            .iter()
            .map(|p| serde_json::Value::String(p.clone()))
            .collect(),
    ))
}

/// `policy_set_id` := H(entity, name, revision) — one revision is one
/// immutable rule-set identity.
pub fn policy_set_identity(entity_id: &Uuid, name: &str, revision: i32) -> Uuid {
    derive_uuid(
        "ledgermind/finance/workflow/policy-set/v1",
        &hash_key(&[
            entity_id.to_string(),
            name.to_string(),
            revision.to_string(),
        ]),
    )
}

/// `rule_id` := H(policy_set, rule_key) — stable within one revision.
pub fn policy_rule_identity(policy_set_id: &Uuid, rule_key: &str) -> Uuid {
    derive_uuid(
        "ledgermind/finance/workflow/policy-rule/v1",
        &hash_key(&[policy_set_id.to_string(), rule_key.to_string()]),
    )
}

/// `decision_id` := H(set revision, evaluated input hash) — re-evaluating
/// the same facts under the same rule set dedupes to the recorded decision
/// (deterministic + recorded, §8.1).
pub fn policy_decision_identity(
    policy_set_id: Option<&Uuid>,
    policy_revision: &str,
    input_hash: &str,
) -> Uuid {
    derive_uuid(
        "ledgermind/finance/workflow/policy-decision/v1",
        &hash_key(&[
            policy_set_id
                .map(|s| s.to_string())
                .unwrap_or_else(|| "-".to_string()),
            policy_revision.to_string(),
            input_hash.to_string(),
        ]),
    )
}

/// `input_hash` — canonical hash of the *entire* evaluation input:
/// principal tuple, authority revision, scopes/capabilities, command
/// material, target, channel, and declared payload facts. The digest is
/// what "deterministic given (principal, scopes, target, payload digest)"
/// means concretely.
pub fn policy_input_hash(input: &serde_json::Value) -> String {
    sha256_hex(&format!(
        "ledgermind/finance/workflow/policy-input/v1\0{}",
        canonical_json(input)
    ))
}

/// `approval_id` := H(entity, operation, bound digest, request nonce) —
/// requesting approval for the same intent under the same nonce dedupes to
/// the live approval; a deliberate re-request uses a fresh nonce.
pub fn approval_identity(
    entity_id: &Uuid,
    operation: &str,
    bound_digest: &str,
    request_nonce: i64,
) -> Uuid {
    derive_uuid(
        "ledgermind/finance/workflow/approval/v1",
        &hash_key(&[
            entity_id.to_string(),
            operation.to_string(),
            bound_digest.to_string(),
            request_nonce.to_string(),
        ]),
    )
}

/// `step_id` := H(approval, actor membership) — an actor cannot record a
/// second decision on the same approval (§8.2).
pub fn approval_step_identity(approval_id: &Uuid, actor_membership_id: &Uuid) -> Uuid {
    derive_uuid(
        "ledgermind/finance/workflow/approval-step/v1",
        &hash_key(&[approval_id.to_string(), actor_membership_id.to_string()]),
    )
}

/// Stand-in `actor_membership_id` for a decision made by the policy engine
/// rather than a person: H(policy decision). The column has no foreign key, so
/// the (approval, actor) uniqueness and quorum counting work unchanged, and a
/// policy decision can never collide with a real membership id.
pub fn policy_actor_identity(decision_id: &Uuid) -> Uuid {
    derive_uuid(
        "ledgermind/finance/workflow/policy-actor/v1",
        &hash_key(&[decision_id.to_string()]),
    )
}

/// `work_item_id` := H(entity, dedupe_key) — one open item per dedupe key.
pub fn work_item_identity(entity_id: &Uuid, dedupe_key: &str) -> Uuid {
    derive_uuid(
        "ledgermind/finance/workflow/work-item/v1",
        &hash_key(&[entity_id.to_string(), dedupe_key.to_string()]),
    )
}

/// `preview_id` := H(entity, membership, command material digest,
/// authorization version, attempt) — a preview is bound to the authority
/// snapshot it was materialized under; re-materializing after authority
/// moved derives a different preview, and a deliberate re-preview uses the
/// next attempt number.
pub fn preview_identity(
    entity_id: &Uuid,
    membership_id: &Uuid,
    command_type: &str,
    bound_digest: &str,
    authorization_version: i32,
    attempt_no: i32,
) -> Uuid {
    derive_uuid(
        "ledgermind/finance/workflow/action-preview/v1",
        &hash_key(&[
            entity_id.to_string(),
            membership_id.to_string(),
            command_type.to_string(),
            bound_digest.to_string(),
            authorization_version.to_string(),
            attempt_no.to_string(),
        ]),
    )
}

/// The digest a bound command must reproduce: the canonical payload digest
/// of the *intended* command material — the same bytes
/// `CommandEnvelope::payload_digest()` would produce for that envelope.
/// Callers either (a) preview/request with explicit material here, or
/// (b) verify inside a domain handler by cloning the envelope with
/// `approval_id = None` and calling `payload_digest()`.
pub fn intent_digest(view: &crate::finance::commands::digest::PayloadView<'_>) -> String {
    crate::finance::commands::digest::payload_digest(view)
}

/// Canonical hex digest of an arbitrary JSON artifact (plan bodies,
/// approval bindings) — the checksum recorded on evidence objects.
pub fn content_digest(value: &serde_json::Value) -> String {
    sha256_hex(&format!(
        "ledgermind/finance/workflow/content/v1\0{}",
        canonical_json(value)
    ))
}
