//! Deterministic identities for document delivery — the same
//! namespace-truncation discipline as `commands::digest`/`jobs::digest`,
//! so every durable identity derives from caller-stable keys and never
//! from clocks or RNG. Reuses the kernel's SHA-256 implementation
//! verbatim.

use uuid::Uuid;

use crate::finance::commands::digest::sha256;

const NS_INTENT: &str = "ledgermind/finance/delivery/intent/v1";
const NS_ARTIFACT: &str = "ledgermind/finance/delivery/artifact/v1";
const NS_ATTEMPT: &str = "ledgermind/finance/delivery/attempt/v1";

fn derive_uuid(ns: &str, key: &str) -> Uuid {
    let hash = sha256(format!("{ns}\0{key}").as_bytes());
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&hash[..16]);
    Uuid::from_bytes(bytes)
}

/// Intent identity — `entity:dedupe_key`. The `(entity_id, dedupe_key)`
/// UNIQUE already linearizes; deriving the id keeps the row's identity
/// reproducible from its key alone.
pub fn intent_identity(entity_id: &Uuid, dedupe_key: &str) -> Uuid {
    derive_uuid(NS_INTENT, &format!("{entity_id}:{dedupe_key}"))
}

/// Artifact identity — the content address: same entity + template +
/// version + locale + content hash always derives the same id, so a
/// re-render of the same snapshot resolves to the same row.
pub fn artifact_identity(
    entity_id: &Uuid,
    render_template: &str,
    template_version: i32,
    locale: &str,
    content_hash: &str,
) -> Uuid {
    derive_uuid(
        NS_ARTIFACT,
        &format!("{entity_id}:{render_template}:{template_version}:{locale}:{content_hash}"),
    )
}

/// Attempt identity — `intent:job:attempt_no`; `(job_id, attempt_no)` is
/// UNIQUE at the table, the derived id keeps it reproducible.
pub fn attempt_identity(intent_id: &Uuid, job_id: &Uuid, attempt_no: i32) -> Uuid {
    derive_uuid(NS_ATTEMPT, &format!("{intent_id}:{job_id}:{attempt_no}"))
}

/// The intent dedupe identity — one delivery per (issued snapshot,
/// channel, purpose, locale). A corrected document carries a new
/// snapshot digest and therefore a new intent; a same-tuple redispatch
/// dedupes, and a different locale is a genuinely different delivery
/// rather than parameter drift.
pub fn intent_dedupe_key(
    header_id: &Uuid,
    snapshot_digest: &str,
    channel: &str,
    purpose: &str,
    locale: &str,
) -> String {
    format!("{header_id}:{snapshot_digest}:{channel}:{purpose}:{locale}")
}

/// The delivery job's dedupe key — one live job per (intent, enqueue
/// generation). `requeue` bumps `enqueue_seq` so the fresh job is a new
/// row while a replayed requeue still dedupes through the command UoW.
pub fn job_dedupe_key(intent_id: &Uuid, enqueue_seq: i32) -> String {
    format!("delivery-job:{intent_id}:{enqueue_seq}")
}

/// The provider-side idempotency key — the whole exactly-once contract
/// at the send boundary: deterministic per intent, so a crashed
/// attempt's resend under the same key returns the recorded receipt
/// instead of double-sending.
pub fn provider_message_key(intent_id: &Uuid) -> String {
    format!("ledgermind-delivery:{intent_id}")
}

/// The receipt outbox event key — `UNIQUE (entity_id, event_key)` means
/// the delivered receipt is recorded once even if staging ever replays.
pub fn receipt_event_key(intent_id: &Uuid) -> String {
    format!("delivery-receipt:{intent_id}")
}

/// The evidence locator for a render artifact — resolves to the
/// `delivery_render_artifacts` row (durable store).
pub fn artifact_object_key(artifact_id: &Uuid) -> String {
    format!("delivery-artifacts/{artifact_id}/render.html")
}

/// SHA-256 hex of the rendered body — the artifact's content address.
pub fn content_hash(body: &str) -> String {
    crate::finance::commands::digest::sha256_hex(body)
}
