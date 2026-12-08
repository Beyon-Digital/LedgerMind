//! K03 — reconciliation commit, sessions and non-duplicating adjustments
//! (handoff §12). The session binds one bank account + statement window +
//! balance assertions; matches carry the full proposal→confirmed→
//! committed lifecycle; money commits only through the C05 settlements
//! lane; adjustments book through the normal posting path with their own
//! evidence. Subtree layout mirrors `banking/` and `settlements/`.

pub mod adjustments;
pub mod api;
pub mod categorized;
pub mod ddl;
pub mod digest;
pub mod error;
pub mod lines;
pub mod matches;
pub mod rows;
pub mod rowutil;
pub mod sessions;
pub mod subjects;
pub mod types;

pub use api::*;
