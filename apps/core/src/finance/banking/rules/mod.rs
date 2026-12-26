//! Bank rules (spec `.kiro/specs/bank-rules/`): a person says once how a kind
//! of statement line is categorised, and the review queue suggests it from then
//! on.
//!
//! * `matcher` is the one definition of "this rule matches this line" and
//!   "this rule wins". It is pure; the reads, the apply command and the import
//!   commit all call it.
//! * Nothing here writes the ledger or a bank line. A line is categorised only
//!   by `banking.line.categorize`, one command per line.
//! * A suggestion is computed when a line is read, never stored on it, so
//!   editing, archiving or reordering a rule can leave no stale mark.

pub mod matcher;
pub mod service;
pub mod store;
pub mod types;

#[cfg(test)]
mod props;

pub use service::{
    apply, archive, auto_apply_import, reorder, set_paused, upsert, ApplyLine, OP_APPLY,
    OP_ARCHIVE, OP_REORDER, OP_SET_PAUSED, OP_UPSERT,
};
pub use types::{Direction, RuleDraft, RuleRow, TextOp, MAX_ACTIVE_RULES};
