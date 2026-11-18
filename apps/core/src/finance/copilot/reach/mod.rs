//! AI tool reach (roadmap Phase 2b, `.kiro/specs/ai-operator/design-2b.md`).
//!
//! PR-A: the decision table and the tripwire tests that keep it complete.
//! PR-B: the tool contract, sealed staging and the gate's generic submit
//! (`act_gate::submit_command`). Nothing here is reachable by a model yet: no
//! tool is registered and no surface calls it.

pub mod decision;
pub mod decisions;
pub mod gate;
pub mod grants;
pub mod registry;
pub mod stage;
pub mod tool;
pub mod tools;

pub use decision::{Decision, Row};
pub use decisions::DECISIONS;
pub use gate::ReachBinding;
pub use stage::StagedWrite;
pub use tool::{ReachError, ReachTool, Review, ToolFacts, Undo};

/// The decision for `op`, or `None` when the operation has no row (the
/// coverage test makes that impossible for a mounted command).
pub fn decision_for(op: &str) -> Option<&'static Row> {
    DECISIONS
        .binary_search_by(|r| r.op.cmp(op))
        .ok()
        .map(|i| &DECISIONS[i])
}
