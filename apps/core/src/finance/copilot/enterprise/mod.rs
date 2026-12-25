//! `finance::copilot::enterprise` — A03: controlled specialist-agent and
//! automation profiles (handoff §16.1 + §16.4 + §16.5; §25 A03 acceptance).
//!
//! This lane extends the merged A02 tool-contract runtime with four
//! declarative *restriction profiles* (`agent.ap_specialist`,
//! `agent.ar_specialist`, `agent.close_assistant`,
//! `agent.controller_reviewer`), a typed durable-automation surface that
//! emits P08 jobs, and a separated live-model evaluation harness. The
//! invariants, in dispatch order:
//!
//!   * **Profiles are subsets, never grants.** `invoke` runs the
//!     profile gate (allowlist + mode + effect ceiling + capability
//!     ceiling + pagination bound + principal class) *before* the shared
//!     `sme::invoke` gate — every check subtracts, none widens. A
//!     hostile prompt can name any tool id; a profile that doesn't
//!     declare it refuses before the contract is consulted.
//!   * **Agents never write the ledger.** Emissions and direct calls
//!     both produce `ToolOutcome::Answer` or `ToolOutcome::Preview` —
//!     the only mutation-shaped artifact is a P10 action preview, which
//!     still needs a bound human approval to execute
//!     (`workflow::execute_bound` owns that path; this module has no
//!     execution entrypoint at all).
//!   * **Automation is typed + review-gated.** Rows land NEEDS_REVIEW;
//!     only a `policy:manage` principal may `activate`, and only for
//!     `MAPPED` semantics re-proven against the current profile. Legacy
//!     `ai_automation_definitions` import as DISABLED/UNMAPPED unless
//!     every field maps exactly — a copied row never starts posting.
//!   * **Runs are durable jobs.** `dispatch_due` claims due ACTIVE
//!     rows and enqueues `agent.automation.run` (dedupe-keyed by
//!     definition+seq); P08 leases, budgets, event ordering, approval
//!     expiry, and cancellation apply unchanged — the `jobs` table is
//!     the canonical journal (no Redis-only authority).
//!   * **Evals are capped + approved-data-only.** Datasets accept only
//!     `SYNTHETIC_APPROVED`/`ANONYMIZED_APPROVED` provenance (schema
//!     CHECK + code gate); runs require positive `max_cost_micros`/
//!     `max_tokens`/`max_cases` under `MAX_EVAL_*` ceilings; the
//!     provider boundary is an injected [`evals::ModelAdapter`] so the
//!     substrate never calls a provider itself. A run is worked in
//!     lease-bounded slices, failed provider calls are charged, a breaker
//!     and an idle limit end a stuck run FAILED, and a cancel waits for
//!     the in-flight slice. The live adapter (`live_adapter`) asks the
//!     platform model with no tools, only for allowlisted workspaces and
//!     only for the advertised provider kind and a catalog model; a
//!     workspace's queued evals are held under a rolling 24-hour token
//!     ceiling.
//!
//! Money/rules stay deterministic — agents propose, humans approve,
//! the runtime enforces.

mod agent_triggers;
mod error;
mod evals;
mod gate;
mod handlers;
mod legacy;
mod live_adapter;
mod profiles;
mod rowutil;
mod schedules;
mod service;
mod types;

pub mod ddl;

pub use agent_triggers::{
    activation_run_as, admit_event, admit_event_on, document_trigger_admits, next_daily_after,
    parse_action, register_gate, trigger_profile, Admit, Budget, DailySubject, TriggerAction,
    Verdict, DOCUMENT_TYPES,
};
pub use error::EnterpriseError;
pub use evals::{
    apply_case, bounded_reason, case_fits, case_timeout_ms, continuation_dedupe_key, end_slice,
    eval_daily_token_ceiling, slice_step, slice_window_ms, within_daily_ceiling, CaseOutcome,
    EvalCaps, EvalFinish, EvalProgress, ModelAdapter, SliceEnd, SliceStep,
};
pub use handlers::{register_handlers, AutomationRunHandler, EvalRunHandler};
pub use live_adapter::*;
pub use profiles::{
    profile, profiles, validate_profiles, AgentProfile, PrincipalClass, PROFILE_AP_SPECIALIST,
    PROFILE_AR_SPECIALIST, PROFILE_CLOSE_ASSISTANT, PROFILE_CONTROLLER_REVIEWER, PROFILE_COPILOT,
    PROFILE_TAX_PREPARER, PROFILE_VERSION,
};
pub use service::*;
pub use types::*;

use crate::db::DbRegistry;
use crate::finance::authorization::ResolvedExecutionContext;

use super::sme::{contract, ToolOutcome};

/// The constrained invocation — one tool call under a named profile.
///
/// Gate order (each step can only subtract):
///   1. `profile` resolves — anything else is `FEATURE_UNAVAILABLE`
///      (`unknown_profile:*`);
///   2. principal-class binding (`profile_principal_denied`);
///   3. tool allowlist — `profile_tool_denied`;
///   4. effect ceiling — `profile_effect_denied`;
///   5. mode set — `profile_mode_denied`;
///   6. capability ceiling — `profile_capability_denied`;
///   7. pagination bound — `profile_budget_exceeded`;
///   8. delegate to `sme::invoke` — the contract's own gate (unknown
///      tool, mode, capabilities, args) still runs unchanged.
///
/// `profile`/`tool_id`/`mode` are transport parameters — they sit in the
/// envelope, never inside `args`, so tool input cannot smuggle
/// authority past the gate.
pub async fn invoke(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    profile_id: &str,
    mode: &str,
    tool_id: &str,
    args: &serde_json::Value,
) -> Result<ToolOutcome, EnterpriseError> {
    let prof = profiles::profile(profile_id).ok_or_else(|| {
        EnterpriseError::feature_unavailable(format!("unknown_profile:{profile_id}"))
    })?;
    let contract = contract::contract(tool_id)
        .ok_or_else(|| EnterpriseError::feature_unavailable(format!("unknown_tool:{tool_id}")))?;

    gate::check_invoke(prof, contract, ctx, mode, args)?;

    // Clamp the effective page to the profile's bound — an absent or
    // in-range `limit` becomes the tighter of (profile, contract).
    let mut effective_args = args.clone();
    if let Some(cap) = gate::effective_limit(prof, contract) {
        let current = effective_args
            .get("limit")
            .and_then(|v| {
                v.as_i64()
                    .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
            })
            .unwrap_or(i64::MAX);
        if current > cap {
            effective_args
                .as_object_mut()
                .map(|o| o.insert("limit".to_string(), serde_json::json!(cap)));
        }
    }

    super::sme::invoke(registry, ctx, mode, tool_id, &effective_args)
        .await
        .map_err(EnterpriseError::from)
}
