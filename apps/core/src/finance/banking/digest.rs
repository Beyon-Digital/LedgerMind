//! Deterministic identities for the banking lane — the same
//! namespace-truncation discipline as `commands::digest` (P06) and
//! `jobs::digest` (P08): every durable identity derives from
//! caller-stable keys and never from clocks or RNG. Reuses the kernel's
//! SHA-256 implementation verbatim.

use rust_decimal::Decimal;
use uuid::Uuid;

use crate::finance::commands::digest::sha256;

const NS_ACCOUNT: &str = "ledgermind/finance/banking/account/v1";
const NS_IMPORT: &str = "ledgermind/finance/banking/import/v1";
const NS_STAGED_ROW: &str = "ledgermind/finance/banking/staged-row/v1";
const NS_BANK_LINE: &str = "ledgermind/finance/banking/line/v1";
const NS_RULE: &str = "ledgermind/finance/banking/rule/v1";
const NS_ROW_KEY: &str = "ledgermind/finance/banking/row-key/v1";
const NS_FINGERPRINT: &str = "ledgermind/finance/banking/fingerprint/v1";

fn derive_uuid(ns: &str, key: &str) -> Uuid {
    let hash = sha256(format!("{ns}\0{key}").as_bytes());
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&hash[..16]);
    Uuid::from_bytes(bytes)
}

fn sha256_hex_of(key: &str) -> String {
    sha256(key.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Lowercase-hex SHA-256 of raw source bytes — the import's content
/// digest (the `source_sha256` claim key + evidence checksum).
pub fn sha256_bytes_hex(data: &[u8]) -> String {
    sha256(data).iter().map(|b| format!("{b:02x}")).collect()
}

/// Bank-account identity — `entity:account_key`. Replays of the open
/// command resolve to the same row id.
pub fn bank_account_id(entity_id: &Uuid, account_key: &str) -> Uuid {
    derive_uuid(NS_ACCOUNT, &format!("{entity_id}:{account_key}"))
}

/// Bank-rule identity — the command that created it, so a replay of the
/// create resolves to the same rule.
pub fn bank_rule_id(created_command_id: &Uuid) -> Uuid {
    derive_uuid(NS_RULE, &created_command_id.to_string())
}

/// Import identity — `entity:account:source_sha256`. A re-stage of the
/// same source bytes to the same account resolves to the same import.
pub fn import_id(entity_id: &Uuid, bank_account_id: &Uuid, source_sha256: &str) -> Uuid {
    derive_uuid(
        NS_IMPORT,
        &format!("{entity_id}:{bank_account_id}:{source_sha256}"),
    )
}

/// Staged-row identity — `import:row_index`. Re-parsing an import
/// rewrites nothing: the row id is stable under replay.
pub fn staged_row_id(import_id: &Uuid, row_index: i64) -> Uuid {
    derive_uuid(NS_STAGED_ROW, &format!("{import_id}:{row_index}"))
}

/// Committed line identity — `entity:source_row_key`.
pub fn bank_line_id(entity_id: &Uuid, source_row_key: &str) -> Uuid {
    derive_uuid(NS_BANK_LINE, &format!("{entity_id}:{source_row_key}"))
}

/// Content-derived source identity of ONE source row (hex digest, not a
/// uuid — it is a claim key, not an object id):
///   * rows carrying a provider reference dedupe ACROSS files:
///     `entity:account:provider:{provider_ref}`
///   * rows without one dedupe within the file only:
///     `entity:account:file:{source_sha256}:{row_index}`
///
/// Same source re-imported claims the same key — never inserts twice.
pub fn source_row_key(
    entity_id: &Uuid,
    bank_account_id: &Uuid,
    provider_ref: Option<&str>,
    source_sha256: &str,
    row_index: i64,
) -> String {
    let base = match provider_ref {
        Some(r) if !r.is_empty() => format!("{entity_id}:{bank_account_id}:provider:{r}"),
        _ => format!("{entity_id}:{bank_account_id}:file:{source_sha256}:{row_index}"),
    };
    sha256_hex_of(&format!("{NS_ROW_KEY}\0{base}"))
}

/// Equal-value group key — `entity:account:booking_date:amount:
/// currency:direction`. Rows colliding on the fingerprint with different
/// `source_row_key`s are ambiguous-equal-value candidates: preserved,
/// flagged, and raised for human review — never silently merged.
pub fn line_fingerprint(
    entity_id: &Uuid,
    bank_account_id: &Uuid,
    booking_date: &str,
    amount: &str,
    currency: &str,
    direction: &str,
) -> String {
    // Equal VALUE must collide — canonicalize the amount text so `40`
    // and `40.00` fingerprint identically (unparseable input still
    // hashes deterministically, never errors).
    let amount_canonical = amount
        .trim()
        .parse::<Decimal>()
        .map(|d| d.normalize().to_string())
        .unwrap_or_else(|_| amount.to_string());
    sha256_hex_of(&format!(
        "{NS_FINGERPRINT}\0{entity_id}:{bank_account_id}:{booking_date}:{amount_canonical}:{currency}:{direction}"
    ))
}

/// Epoch-free job dedupe key — `banking-import:{import_id}`: whichever
/// enqueue lands first wins; re-staging the same source dedupes to the
/// same import so the same key returns the existing job.
pub fn import_job_dedupe(import_id: &Uuid) -> String {
    format!("banking-import:{import_id}")
}

/// Epoch-free command idempotency keys for the job-driven stages — a
/// re-claimed job under a new driver epoch replays the same receipt
/// rather than re-running the stage.
pub fn parse_command_key(import_id: &Uuid) -> String {
    format!("banking-import-parse:{import_id}")
}

/// Commit stage idempotency key (same discipline as `parse_command_key`).
pub fn commit_command_key(import_id: &Uuid) -> String {
    format!("banking-import-commit:{import_id}")
}
