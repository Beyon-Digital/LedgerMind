//! Deterministic identities for the treasury lane — same reviewed scheme
//! as `settlements::digest`: every row id is `SHA-256(namespace\0key)[:16]`;
//! replays name the same rows and no write consults fresh randomness.

use uuid::Uuid;

use crate::finance::commands::digest;

fn derive_uuid(namespace: &str, key: &str) -> Uuid {
    let d = digest::sha256(format!("{namespace}\0{key}").as_bytes());
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&d[..16]);
    Uuid::from_bytes(bytes)
}

/// `treasury_cash_accounts.cash_account_id` — deterministic per command
/// and revision slot (a replay of the declare names the same row).
pub fn cash_account_identity(command_id: &Uuid, key: &str) -> Uuid {
    derive_uuid(
        "ledgermind/finance/treasury/cash-account/v1",
        &format!("{command_id}:{key}"),
    )
}

/// `treasury_assumptions.assumption_id` — deterministic per command (the
/// register names the logical assumption; revisions key under it).
pub fn assumption_identity(command_id: &Uuid) -> Uuid {
    derive_uuid(
        "ledgermind/finance/treasury/assumption/v1",
        &command_id.to_string(),
    )
}

/// `treasury_forecast_runs.forecast_run_id` — deterministic per run
/// command.
pub fn forecast_run_identity(command_id: &Uuid) -> Uuid {
    derive_uuid(
        "ledgermind/finance/treasury/forecast-run/v1",
        &command_id.to_string(),
    )
}

/// `treasury_forecast_lines.line_id` — deterministic per run + measure
/// slot.
pub fn forecast_line_identity(run_id: &Uuid, week_index: i32, measure: &str) -> Uuid {
    derive_uuid(
        "ledgermind/finance/treasury/forecast-line/v1",
        &format!("{run_id}:{week_index}:{measure}"),
    )
}

/// `treasury_scenario_evaluations.evaluation_id` — deterministic per
/// evaluate command.
pub fn scenario_evaluation_identity(command_id: &Uuid) -> Uuid {
    derive_uuid(
        "ledgermind/finance/treasury/scenario-evaluation/v1",
        &command_id.to_string(),
    )
}

/// `treasury_suggestions.suggestion_id` — deterministic per propose
/// command.
pub fn suggestion_identity(command_id: &Uuid) -> Uuid {
    derive_uuid(
        "ledgermind/finance/treasury/suggestion/v1",
        &command_id.to_string(),
    )
}

/// `treasury_suggestion_events.event_id` — deterministic per command +
/// seq slot.
pub fn suggestion_event_identity(command_id: &Uuid, seq: i64) -> Uuid {
    derive_uuid(
        "ledgermind/finance/treasury/suggestion-event/v1",
        &format!("{command_id}:{seq}"),
    )
}

/// The canonical digest over collected inputs — binds the exact source
/// set a projection folded (ids, dates, amounts, currencies, fx
/// provenance), never wall-clock noise.
pub fn inputs_digest(manifest_inputs: &serde_json::Value) -> String {
    digest::sha256_hex(&digest::canonical_json(manifest_inputs))
}

/// The canonical digest over computed projection lines — identical input
/// state reproduces it byte-exactly; any differing line set differs.
pub fn projection_digest(lines: &serde_json::Value) -> String {
    digest::sha256_hex(&digest::canonical_json(lines))
}
