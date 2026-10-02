//! Deterministic identities for the migration operator (handoff §18.2).
//!
//! Every row the operator writes derives from stable inputs — the legacy
//! event id, the entity id, the operation id — never generated randomness,
//! so an interrupted backfill re-derives byte-identical identities and a
//! replay lands on the same rows. Derivations extend the reviewed
//! `commands::digest` SHA-256/namespace scheme.

use uuid::Uuid;

use super::types::SourceEventRow;
use crate::finance::commands::digest;

/// The one legacy-backfill operation kind this lane runs.
pub const LEGACY_BACKFILL_KIND: &str = "LEGACY_BACKFILL";
/// The `jobs.handler` label backfill batch jobs carry (version 1).
pub const BACKFILL_JOB_HANDLER: &str = "migration.backfill.batch";
/// Outbox-free replay: the replay membership's role (a real
/// `global_catalog.user_role` value whose base capabilities resolve to the
/// empty set under empty granted scopes — the projection-only permission
/// set §18.2 requires).
pub const REPLAY_ROLE: &str = "EXTERNAL_AUDITOR";

fn derive_uuid(namespace: &str, key: &str) -> Uuid {
    let digest = digest::sha256(format!("{namespace}\0{key}").as_bytes());
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&digest[..16]);
    Uuid::from_bytes(bytes)
}

/// The per-(entity, kind, key) migration-operation identity. Re-opening
/// with the same `migration_key` names the same row — replays adopt rather
/// than duplicate.
pub fn operation_identity(entity_id: &Uuid, kind: &str, migration_key: &str) -> Uuid {
    derive_uuid(
        "ledgermind/finance/migration/operation/v1",
        &format!("{entity_id}:{kind}:{migration_key}"),
    )
}

/// The `book_journals.id` a backfilled event projects to — derived from
/// the legacy event's stable `event_id`, so re-processing the same event
/// names the identical row (the "deterministic mapped ids" rule §18.2).
pub fn journal_identity(source_event_id: &Uuid) -> Uuid {
    digest::effect_identity(source_event_id, "journal:0")
}

/// The `book_journal_lines.id` for ordinal `n` of a backfilled journal.
pub fn line_identity(source_event_id: &Uuid, ordinal: i32) -> Uuid {
    digest::effect_identity(source_event_id, &format!("journal-line:{ordinal}"))
}

/// The `migration_parity_reports.report_id` for a verify run.
pub fn parity_report_identity(operation_id: &Uuid, seq: i64) -> Uuid {
    digest::effect_identity(operation_id, &format!("parity-report:{seq}"))
}

/// The catalog `service_principals.id` replay contexts run under — one
/// per entity, stable across operations and re-runs.
pub fn replay_principal_identity(entity_id: &Uuid) -> Uuid {
    digest::effect_identity(entity_id, "migration-replay-principal:0")
}

/// `jobs.dedupe_key` for the leased batch driver — epoch-scoped so a
/// `resume` after a dead-lettered batch mints a fresh claimable row while
/// still deduping against an intact chain.
pub fn batch_job_dedupe_key(operation_id: &Uuid, epoch: i64, batch_seq: i64) -> String {
    format!("migration-backfill:{operation_id}:{epoch}:{batch_seq}")
}

/// The batch command's idempotency key — epoch-free on purpose: the
/// command's identity binds the batch content, so a re-claimed job under
/// a later epoch replays the SAME receipt rather than re-processing.
pub fn batch_command_key(operation_id: &Uuid, batch_seq: i64) -> String {
    format!("migration:{operation_id}:batch:{batch_seq}")
}

/// `work_items.dedupe_key` for a needs-review surfacing — one durable
/// attention row per source event, idempotent across replays.
pub fn review_work_item_key(source_event_id: &Uuid) -> String {
    format!("migration-review:{source_event_id}")
}

/// The digest an activation approval binds — the canonical payload digest
/// of the `migration.activate` command material evaluated with
/// `approval_id = None` (§8.2 binding rule). Both the request and the
/// consuming command compute it identically.
pub fn activation_intent_digest(
    entity_id: &Uuid,
    operation_id: &Uuid,
    book_id: Option<&Uuid>,
) -> String {
    digest::payload_digest(&digest::PayloadView {
        command_type: super::ACTIVATE_OPERATION,
        contract_version: 1,
        entity_id,
        book_id,
        target: None,
        source_refs: &serde_json::json!([]),
        approval_id: None,
        policy_revision: None,
        payload: &serde_json::json!({"operation_id": operation_id.to_string()}),
    })
}

/// SHA-256 over the ordered stream of (event_id, version, event_type,
/// canonical data) tuples in one source scan — the plan-time and
/// verify-time fingerprints proving the retained event bytes never moved
/// (FIN-016). Canonical serialization keeps formatting noise out.
pub fn event_stream_digest(events: &[SourceEventRow]) -> String {
    let mut acc = String::with_capacity(64);
    for event in events {
        let line = format!(
            "{}:{}:{}:{}",
            event.event_id,
            event.version,
            event.event_type,
            digest::canonical_json(&event.data)
        );
        acc = digest::sha256_hex(&format!("{acc}|{line}"));
    }
    acc
}

/// SHA-256 over the ordered stream of `book_journals` identities +
/// head_seq + their line identity stream — the projection-side
/// fingerprint the parity report records next to the source digest.
pub fn projection_stream_digest(entries: &[(i64, Uuid, Uuid)]) -> String {
    let mut acc = String::with_capacity(64);
    for (head_seq, journal_id, event_id) in entries {
        acc = digest::sha256_hex(&format!("{acc}|{head_seq}:{journal_id}:{event_id}"));
    }
    acc
}
