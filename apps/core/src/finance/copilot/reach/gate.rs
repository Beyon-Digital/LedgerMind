//! The reach gate: may this binding use this tool at all? One predicate, used
//! when listing, staging, approving and executing, so a tool that is not
//! offered to a run cannot be staged, approved or run (spec section 2).

use super::decision::Decision;
use super::decision_for;
use super::grants::grant_for;
use super::tool::{ReachError, ReachTool};
use crate::copilot::conversations::types::RunMode;
use crate::finance::commands::authority;
use crate::finance::copilot::act_gate::{excluded_reason, is_floor_operation};
use crate::finance::copilot::enterprise::profile;

/// The server-derived identity a reach call runs under. Built from the run row
/// (`ReachBinding::from_run`), never from a client or from model output.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReachBinding {
    pub profile_id: &'static str,
    pub mode: RunMode,
}

impl ReachBinding {
    /// The binding for a run: its persisted profile (which must be a declared
    /// profile with a reach grant) and its mode. `None` = no reach tools.
    pub fn from_run(profile_id: Option<&str>, mode: RunMode) -> Option<ReachBinding> {
        let declared = profile(profile_id?)?;
        grant_for(declared.id)?;
        Some(ReachBinding {
            profile_id: declared.id,
            mode,
        })
    }
}

/// Why `op` may not be offered to a model, or `None` when it may. Only a
/// decision-table OFFER passes; the gate's own exclusion and floor rules still
/// apply on top.
pub fn offered_reason(op: &str) -> Option<String> {
    match decision_for(op) {
        None => Some(format!("{op} has no AI decision")),
        Some(row) if row.decision != Decision::Offer => {
            Some(format!("{op} is {}: {}", row.decision.as_str(), row.reason))
        }
        Some(_) => {
            if let Some(why) = excluded_reason(op) {
                Some(format!("{op} is excluded: {why}"))
            } else if is_floor_operation(op) {
                Some(format!("{op} always needs a person"))
            } else {
                None
            }
        }
    }
}

/// May this binding use this tool? The decision table, the profile's reach
/// grant (groups, writes), Act mode, and the profile's capability ceiling.
pub fn check(binding: &ReachBinding, tool: &dyn ReachTool) -> Result<(), ReachError> {
    if let Some(why) = offered_reason(tool.op()) {
        return Err(ReachError::Refused(why));
    }
    let declared =
        profile(binding.profile_id).ok_or_else(|| ReachError::Refused("unknown profile".into()))?;
    let grant = grant_for(declared.id)
        .ok_or_else(|| ReachError::Refused("the profile has no reach grant".into()))?;
    if !tool.groups().iter().any(|g| grant.groups.contains(g)) {
        return Err(ReachError::Refused(
            "the tool is not in this profile's groups".into(),
        ));
    }
    if !grant.writes {
        return Err(ReachError::Refused("the profile may not write".into()));
    }
    if binding.mode != RunMode::Act || !declared.modes.contains(&"act") {
        return Err(ReachError::Refused("writes need act mode".into()));
    }
    let ceiling = declared.capability_ceiling;
    if !tool.caps_all().iter().all(|c| ceiling.contains(c)) {
        return Err(ReachError::Refused(
            "the profile's capability ceiling does not cover this tool".into(),
        ));
    }
    if let Some(policy) = authority::policy_for(tool.op()) {
        if !policy.capabilities.is_empty()
            && !policy.capabilities.iter().any(|c| ceiling.contains(c))
        {
            return Err(ReachError::Refused(
                "the profile's capability ceiling does not cover this command".into(),
            ));
        }
    }
    Ok(())
}

/// The tools offered to this binding: every registered tool that passes
/// [`check`], as model-facing specs. The same predicate gates staging and
/// execution, so what is listed is exactly what may run.
pub fn specs_for(
    binding: &ReachBinding,
    tools: &[&'static dyn ReachTool],
    scopes: &[String],
) -> Vec<crate::copilot::tools::ToolSpec> {
    tools
        .iter()
        .filter(|t| check(binding, **t).is_ok())
        // A tool the caller's own scope does not allow is never listed.
        .filter(|t| scopes.iter().any(|s| s == t.required_scope()))
        .map(|t| crate::copilot::tools::ToolSpec {
            name: t.name(),
            description: t.description(),
            required_scope: t.required_scope(),
            effect: crate::copilot::conversations::types::ToolEffect::Mutation,
            parameters: t.schema(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::super::DECISIONS;
    use super::*;

    #[test]
    fn only_offer_rows_pass_the_offered_check() {
        for row in DECISIONS {
            let reason = offered_reason(row.op);
            if row.decision == Decision::Offer {
                assert!(
                    reason.is_none(),
                    "{} is OFFER but refused: {reason:?}",
                    row.op
                );
            } else {
                assert!(
                    reason.is_some(),
                    "{} is {:?} but passes",
                    row.op,
                    row.decision
                );
            }
        }
        assert!(offered_reason("no.such.op").is_some());
    }

    #[test]
    fn bindings_exist_only_for_granted_declared_profiles() {
        assert!(ReachBinding::from_run(None, RunMode::Act).is_none());
        assert!(ReachBinding::from_run(Some("agent.nope"), RunMode::Act).is_none());
        // Declared but without a reach grant.
        assert!(ReachBinding::from_run(Some("agent.controller_reviewer"), RunMode::Act).is_none());
        let b = ReachBinding::from_run(Some("agent.ar_specialist"), RunMode::Act).unwrap();
        assert_eq!(b.profile_id, "agent.ar_specialist");
    }

    #[test]
    fn grants_name_declared_profiles_only() {
        for g in super::super::grants::GRANTS {
            assert!(
                profile(g.profile_id).is_some(),
                "{} is not a declared profile",
                g.profile_id
            );
        }
    }

    #[test]
    fn the_registry_is_empty_until_the_slice_one_tools_land() {
        // Every registered tool must pass its own decision-table check.
        for t in super::super::registry::all_tools() {
            assert!(
                offered_reason(t.op()).is_none(),
                "{} is not OFFER",
                t.name()
            );
        }
    }
}
