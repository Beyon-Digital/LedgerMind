//! Deterministic identities for the FX lane — same reviewed scheme as
//! `settlements::digest`: every row id is `SHA-256(namespace\0key)[:16]`;
//! replays name the same rows and no write consults fresh randomness.

use uuid::Uuid;

use crate::finance::commands::digest;

fn derive_uuid(namespace: &str, key: &str) -> Uuid {
    let d = digest::sha256(format!("{namespace}\0{key}").as_bytes());
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&d[..16]);
    Uuid::from_bytes(bytes)
}

/// `fx_rate_versions.rate_version_id` — deterministic per
/// (entity, source, source_name, version_label): a replayed publish names
/// the same version; a genuinely new publication takes a new label.
pub fn rate_version_identity(
    entity_id: &Uuid,
    source: &str,
    source_name: &str,
    version_label: &str,
) -> Uuid {
    derive_uuid(
        "ledgermind/finance/fx/rate-version/v1",
        &format!("{entity_id}:{source}:{source_name}:{version_label}"),
    )
}

/// `fx_rates.rate_id` — deterministic per (version, pair).
pub fn rate_identity(rate_version_id: &Uuid, base: &str, quote: &str) -> Uuid {
    derive_uuid(
        "ledgermind/finance/fx/rate/v1",
        &format!("{rate_version_id}:{base}:{quote}"),
    )
}

/// `fx_conversions.conversion_id` — deterministic per (command, slot):
/// one command can write several conversions (issue + N allocations +
/// residual park) — each slot names its leg.
pub fn conversion_identity(command_id: &Uuid, slot: &str) -> Uuid {
    derive_uuid(
        "ledgermind/finance/fx/conversion/v1",
        &format!("{command_id}:{slot}"),
    )
}

/// `fx_revaluation_runs.revaluation_id` — deterministic per
/// (entity, book, policy_version, as_of): one run per book/policy/date.
pub fn revaluation_identity(
    entity_id: &Uuid,
    book_id: &Uuid,
    policy_version: &str,
    as_of: &str,
) -> Uuid {
    derive_uuid(
        "ledgermind/finance/fx/revaluation/v1",
        &format!("{entity_id}:{book_id}:{policy_version}:{as_of}"),
    )
}

/// `fx_revaluation_lines.line_id` — deterministic per (run, item).
pub fn revaluation_line_identity(revaluation_id: &Uuid, open_item_id: &Uuid) -> Uuid {
    derive_uuid(
        "ledgermind/finance/fx/revaluation-line/v1",
        &format!("{revaluation_id}:{open_item_id}"),
    )
}
