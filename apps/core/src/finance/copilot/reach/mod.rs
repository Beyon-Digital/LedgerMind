//! AI tool reach (roadmap Phase 2b, `.kiro/specs/ai-operator/design-2b.md`).
//!
//! PR-A: the decision table and the tripwire tests that keep it complete. No
//! behaviour changes yet: nothing here is reachable by a model.

pub mod decision;
pub mod decisions;

pub use decision::{Decision, Row};
pub use decisions::DECISIONS;

/// The decision for `op`, or `None` when the operation has no row (the
/// coverage test makes that impossible for a mounted command).
pub fn decision_for(op: &str) -> Option<&'static Row> {
    DECISIONS
        .binary_search_by(|r| r.op.cmp(op))
        .ok()
        .map(|i| &DECISIONS[i])
}
