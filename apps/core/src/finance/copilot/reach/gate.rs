//! The reach gate: may this binding use this tool at all? One predicate, used
//! when staging and again when executing, so a tool that is not offered cannot
//! be staged, approved or run (spec section 2). Profile and mode checks join it
//! in PR-C once runs carry a profile.

use super::decision::Decision;
use super::decision_for;
use super::tool::{ReachError, ReachTool};
use crate::finance::copilot::act_gate::{excluded_reason, is_floor_operation};

/// The server-derived identity a reach call runs under. Never taken from a
/// client or from model output.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReachBinding {
    pub profile_id: &'static str,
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

/// May this binding use this tool? (Profile allowlists and run mode: PR-C.)
pub fn check(_binding: &ReachBinding, tool: &dyn ReachTool) -> Result<(), ReachError> {
    match offered_reason(tool.op()) {
        None => Ok(()),
        Some(why) => Err(ReachError::Refused(why)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_offer_rows_pass_the_offered_check() {
        use super::super::DECISIONS;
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
}
