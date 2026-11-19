//! Copilot grounding lane — work package A01 (handoff §16).
//!
//! Three surfaces over the merged kernel, no independent runtime:
//!
//! 1. [`resolver`] — the authorized bounded evidence resolver. Answers
//!    "what do we know about X" by resolving evidence objects, provenance
//!    edges, and ledger rows through the caller's
//!    [`crate::finance::authorization::ResolvedExecutionContext`]. Mandatory
//!    page limits, keyset cursors, single-transaction `snapshot_at`, stable
//!    citations, and a per-reference `unavailable` channel — no unbounded
//!    scans, no invented facts (§16.1).
//! 2. [`memory`] — scoped durable memory. `record_note` writes an
//!    `AGENT_MEMORY` evidence object through `agent.memory.record` on the
//!    generic command path, with `DERIVED_FROM` edges to every declared
//!    source and `SUPERSEDES` for replacement. Memory facts are
//!    `authoritative: false` — a conversation summary can never override a
//!    posted journal (§16.2).
//! 3. [`bridge`] — the compatibility adapter. `authorize` derives the tool
//!    decision from the registry contract + context scopes only (document
//!    content cannot grant tools — §16.1); `propose`/`execute` map the
//!    mutating `submit_journal_entry` tool onto a bound approval + the real
//!    `journal.post` envelope (P06 receipt carrying `approval_id`, minted
//!    claim, `posting::bridge::run` inside the UoW — the single write
//!    path); `resolve_execution` maps the durable outcome onto
//!    `EffectOutcome` semantics — committed-but-unverifiable is
//!    "committed; verification pending", never failure (§16.3).
//!
//! Wiring (controller): `pub mod copilot;` on `crate::finance` with a
//! `finance/copilot/mod.rs` exposing `pub mod grounding;` — see
//! `docs/finance-os/proposals/A01/registration.md`.

pub mod bridge;
pub mod error;
pub mod memory;
pub mod resolver;
pub mod types;

pub use bridge::{
    authorize, execute, journal_intent, journal_intent_for, propose, resolve_execution, ToolSurface,
};
pub use error::GroundingError;
pub use memory::{notes_for_scope, record_note};
pub use resolver::ground;
pub use types::{
    AuthzDecision, BridgedIntent, BridgedOutcome, GroundedAnswer, GroundedFact, GroundingKind,
    GroundingQuery, MemoryNote, MemorySource, NewMemoryNote, ProposalHandle, ProposalRequest,
    ToolAuthorization, UnavailableFact, BRIDGE_CONTRACT_VERSION, JOURNAL_OPERATION, JOURNAL_TOOL,
    MAX_CONTEXT_REFS, MAX_DEPTH, MAX_MEMORY_SOURCES, MAX_PAGE, MAX_SCOPE_CHARS, MAX_SUMMARY_CHARS,
    MEMORY_DOCUMENT_TYPE, OP_MEMORY_FORGET, OP_MEMORY_RECORD, PENDING_NOTE,
};
