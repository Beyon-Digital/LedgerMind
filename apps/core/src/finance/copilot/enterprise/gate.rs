//! The profile×contract gate — the single deny-by-default check every
//! constrained invocation, automation registration, activation, and
//! emitted job passes through.
//!
//! Order matters: each earlier check is cheaper and leaks less. A request
//! can never reach dispatch on any of:
//!
//!   1. `profile_principal_denied`  — the profile doesn't bind this
//!      principal class (agent profiles bind service principals only);
//!   2. `profile_tool_denied`       — the tool id is outside the
//!      profile's declared allowlist (the hostile-prompt wall: an id the
//!      profile doesn't list is refused before the contract is even
//!      consulted);
//!   3. `profile_effect_denied`     — the tool's effect class exceeds the
//!      profile's ceiling (a read-only profile can never reach a
//!      preview);
//!   4. `profile_mode_denied`       — the requested mode is outside the
//!      profile's mode set (and below, outside the contract's too);
//!   5. `profile_capability_denied` — some capability the contract
//!      requires sits outside the profile's ceiling;
//!   6. `profile_budget_exceeded`   — the request's `limit` exceeds the
//!      profile's pagination ceiling.
//!
//! Anything that survives then passes the runtime's own contract gate —
//! the profile can only ever subtract authority.

use crate::finance::authorization::ResolvedExecutionContext;

use super::super::sme::types::ToolContract;
use super::error::EnterpriseError;
use super::profiles::{effect_rank, AgentProfile};

/// The full profile gate for a tool invocation. `mode` is the runtime
/// mode the call requests (`ask`/`analyze`/`act`).
pub fn check_invoke(
    profile: &AgentProfile,
    contract: &ToolContract,
    ctx: &ResolvedExecutionContext,
    mode: &str,
    args: &serde_json::Value,
) -> Result<(), EnterpriseError> {
    check_principal(profile, ctx)?;
    check_tool(profile, contract)?;
    check_effect(profile, contract)?;
    check_mode(profile, contract, mode)?;
    check_capabilities(profile, contract)?;
    check_args_limit(profile, contract, args)?;
    Ok(())
}

/// The durable-side check for a persisted automation action — the same
/// profile gate minus ctx (the emitting job re-resolves principal each
/// run; the action's effective mode is the action kind's).
pub fn check_action(
    profile: &AgentProfile,
    contract: &ToolContract,
    mode: &str,
) -> Result<(), EnterpriseError> {
    check_tool(profile, contract)?;
    check_effect(profile, contract)?;
    check_mode(profile, contract, mode)?;
    check_capabilities(profile, contract)?;
    Ok(())
}

/// Agent profiles bind service principals — humans act through the full
/// runtime, never through a constrained profile.
fn check_principal(
    profile: &AgentProfile,
    ctx: &ResolvedExecutionContext,
) -> Result<(), EnterpriseError> {
    if !profile.principal_kinds.iter().any(|k| k.matches(ctx)) {
        return Err(EnterpriseError::forbidden(format!(
            "profile_principal_denied:{}",
            ctx.principal().kind_str()
        )));
    }
    Ok(())
}

/// The allowlist itself — a tool the profile doesn't name is refused
/// before its contract is even consulted.
fn check_tool(profile: &AgentProfile, contract: &ToolContract) -> Result<(), EnterpriseError> {
    if !profile.tools.contains(&contract.id) {
        return Err(EnterpriseError::forbidden(format!(
            "profile_tool_denied:{}:{}",
            profile.id, contract.id
        )));
    }
    Ok(())
}

/// Effect ceiling — a `Read`-capped profile never reaches a `Preview`.
fn check_effect(profile: &AgentProfile, contract: &ToolContract) -> Result<(), EnterpriseError> {
    if effect_rank(contract.effect) > effect_rank(profile.max_effect) {
        return Err(EnterpriseError::forbidden(format!(
            "profile_effect_denied:{}:{}",
            profile.id, contract.id
        )));
    }
    Ok(())
}

/// The requested mode must be in both the profile's mode set and the
/// contract's.
fn check_mode(
    profile: &AgentProfile,
    contract: &ToolContract,
    mode: &str,
) -> Result<(), EnterpriseError> {
    if !profile.modes.contains(&mode) {
        return Err(EnterpriseError::forbidden(format!(
            "profile_mode_denied:{mode}:{}",
            profile.id
        )));
    }
    if !contract.modes.contains(&mode) {
        return Err(EnterpriseError::forbidden(format!(
            "mode_denied:{mode}:{}",
            contract.id
        )));
    }
    Ok(())
}

/// Every capability the contract requires must be inside the profile's
/// ceiling — the profile cannot grant, only subtract.
fn check_capabilities(
    profile: &AgentProfile,
    contract: &ToolContract,
) -> Result<(), EnterpriseError> {
    for cap in contract.capabilities {
        if !profile.capability_ceiling.contains(cap) {
            return Err(EnterpriseError::forbidden(format!(
                "profile_capability_denied:{cap}:{}",
                profile.id
            )));
        }
    }
    Ok(())
}

/// The profile's pagination ceiling on the caller's `limit` argument —
/// absent limit clamps the effective page to `min(profile, contract)`
/// for tools that declare a `limit` argument at all.
fn check_args_limit(
    profile: &AgentProfile,
    contract: &ToolContract,
    args: &serde_json::Value,
) -> Result<(), EnterpriseError> {
    if !contract.input_optional.contains(&"limit") {
        return Ok(());
    }
    if let Some(raw) = args.get("limit") {
        let parsed = raw
            .as_i64()
            .or_else(|| raw.as_str().and_then(|s| s.parse::<i64>().ok()))
            .ok_or_else(|| EnterpriseError::forbidden("args_invalid:limit"))?;
        if parsed > profile.max_items as i64 {
            return Err(EnterpriseError::forbidden(format!(
                "profile_budget_exceeded:limit:{}:{parsed}",
                profile.id
            )));
        }
    }
    Ok(())
}

/// The effective page ceiling for a constrained call — the tighter of
/// the profile's and the contract's own bound. Returns `Some` only when
/// the contract declares a `limit` argument (else injecting one would
/// trip the args gate).
pub fn effective_limit(profile: &AgentProfile, contract: &ToolContract) -> Option<i64> {
    if !contract.input_optional.contains(&"limit") {
        return None;
    }
    Some(std::cmp::min(
        profile.max_items as i64,
        contract.max_items as i64,
    ))
}
