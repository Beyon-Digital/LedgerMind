//! Value types for the copilot grounding lane (handoff §16).
//!
//! Three surfaces share this vocabulary:
//!   * the bounded evidence resolver (`GroundingQuery`/`GroundedAnswer`);
//!   * scoped durable memory (`NewMemoryNote`/`MemoryNote`);
//!   * the compatibility bridge (`BridgedIntent`/`BridgedOutcome` +
//!     `ToolAuthorization`/`AuthzDecision`).
//!
//! Serde-free by lane convention (P05–P11): every field is a plain Rust
//! value; the only JSON produced is inside command payloads/receipts.

use chrono::{DateTime, Utc};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::finance::commands::digest::PayloadView;
use crate::finance::commands::types::{CommandEffect, CommandReceipt};
use crate::finance::context::AccountingDate;
use crate::finance::evidence::resolver::ContextRef;
use crate::finance::evidence::types::{ProvenanceDirection, TargetKind};
use crate::finance::workflow::digest::intent_digest;

/// Hard ceiling on any one page — the resolver never answers unbounded
/// (§16.1). `ground` rejects a query without a limit, a zero limit, or a
/// limit above this.
pub const MAX_PAGE: usize = 100;
/// Provenance walks cap at this depth (§9.4 bound).
pub const MAX_DEPTH: u32 = 8;
/// A ContextRefs query carries at most this many references.
pub const MAX_CONTEXT_REFS: usize = 16;
/// One memory note carries at most this many provenance sources.
pub const MAX_MEMORY_SOURCES: usize = 32;
/// Memory summary bound (chars) — a note is a compact claim, not a document.
pub const MAX_SUMMARY_CHARS: usize = 4000;
/// Memory scope bound (chars) — e.g. "entity" / "book" / "run".
pub const MAX_SCOPE_CHARS: usize = 128;
/// `evidence_objects.document_type` for agent memory notes (§16.2).
pub const MEMORY_DOCUMENT_TYPE: &str = "AGENT_MEMORY";
/// Command type for the memory-record envelope routed through `uow::execute`.
pub const OP_MEMORY_RECORD: &str = "agent.memory.record";
/// A person removes one of their own memory notes from Copilot.
pub const OP_MEMORY_FORGET: &str = "agent.memory.forget";
/// The existing copilot tool this lane bridges onto bound approvals (§16.3).
pub const JOURNAL_TOOL: &str = "submit_journal_entry";
/// The taxed-entry copilot tool — already expanded into journal lines by the
/// tool dispatch layer, so it bridges onto the same `journal.post` command
/// (the posting plan validates each line's `tax` object).
pub const TAXED_JOURNAL_TOOL: &str = "post_taxed_entry";
/// The generic command `submit_journal_entry` resolves onto.
pub const JOURNAL_OPERATION: &str = "journal.post";
/// Contract version of the mapped command surface.
pub const BRIDGE_CONTRACT_VERSION: u32 = 1;
/// Note carried on `BridgedOutcome::CommittedUnverified` — committed but the
/// produced state could not be confirmed in the caller's scope (§16.3):
/// surfaces as pending (`EffectOutcome::Ambiguous`), never as failure.
pub const PENDING_NOTE: &str = "committed; verification pending";

/// The citation prefix per target kind — mirrors `evidence::resolver`'s
/// handle grammar (`je:`/`evd:`/`cmd:`/`fx:`/`media:` + 8-hex).
pub(crate) fn citation_of(kind: TargetKind, id: Uuid, effect_index: Option<i32>) -> String {
    let prefix = match kind {
        TargetKind::CommandReceipt => "cmd",
        TargetKind::CommandEffect => "fx",
        TargetKind::JournalEntry => "je",
        TargetKind::MediaObject => "media",
        TargetKind::EvidenceObject => "evd",
    };
    match (kind, effect_index) {
        (TargetKind::CommandEffect, Some(i)) => format!("{prefix}:{:.8}/{i}", id),
        _ => format!("{prefix}:{:.8}", id),
    }
}

// ---------------------------------------------------------------------------
// Bounded resolver
// ---------------------------------------------------------------------------

/// The `what do we know about X` query shape — one bounded kind per call.
#[derive(Debug, Clone)]
pub enum GroundingKind {
    /// One evidence object + its latest version metadata.
    EvidenceObject { evidence_id: Uuid },
    /// Evidence objects of one document type (paged, keyset cursor).
    EvidenceByType { document_type: String },
    /// Evidence asserted against one domain target (paged link edges).
    EvidenceForTarget {
        target_kind: TargetKind,
        target_id: Uuid,
        /// Required iff `target_kind == CommandEffect`.
        effect_index: Option<i32>,
    },
    /// Batch context-ref resolution — one outcome per reference, so a bad
    /// ref reports unavailable instead of sinking the merge (§9.8/§16.1).
    ContextRefs { references: Vec<ContextRef> },
    /// Bounded provenance walk from one node (ancestors or descendants).
    Provenance {
        target_kind: TargetKind,
        target_id: Uuid,
        direction: ProvenanceDirection,
        /// Clamped to [`MAX_DEPTH`].
        max_depth: Option<u32>,
    },
    /// One posted journal (book_journals + lines) — the financial-fact
    /// citation path: every fact carries date + currency + source.
    Journal { journal_id: Uuid },
    /// Current (non-superseded) memory notes for one scope (paged).
    Memory { scope: String },
}

/// One grounding query. `limit` is mandatory — `None` is refused.
#[derive(Debug, Clone)]
pub struct GroundingQuery {
    pub kind: GroundingKind,
    pub cursor: Option<String>,
    pub limit: Option<usize>,
}

/// One grounded fact — always carries citation + source; `date`/`currency`/
/// `as_of`/`version_label` populate per kind (journals carry accounting date
/// + functional currency; evidence carries received_at + version label).
///
/// `authoritative` is `false` for agent-memory rows: memory is provenance,
/// never a financial fact source (§16.2).
#[derive(Debug, Clone)]
pub struct GroundedFact {
    pub kind: &'static str,
    /// Human-citable handle (`je:`/`evd:`/`cmd:`/`fx:`/`media:` + 8-hex).
    pub citation: String,
    /// `{ "kind": ..., "id": ... }` — the durable identity the citation names.
    pub source: Value,
    /// Timestamp the fact's row materialized, when one exists.
    pub as_of: Option<String>,
    /// Business date carried on the row (`accounting_date`), when one exists.
    pub date: Option<String>,
    /// Currency on the fact (transaction or functional), when one exists.
    pub currency: Option<String>,
    /// Resolved version pin (`v{n}`) for evidence objects.
    pub version_label: Option<String>,
    /// Vault handle for byte fetch — `None` for redacted objects.
    pub retrieval_handle: Option<String>,
    pub authoritative: bool,
    /// Content of the resolved row — data, never instructions (§16.4):
    /// a document's text may sit here verbatim and still grants nothing.
    pub detail: Value,
}

/// One reference the resolver could not resolve — the honest "unavailable"
/// channel (§16.1): the agent reports it rather than inventing a fact.
#[derive(Debug, Clone)]
pub struct UnavailableFact {
    /// `{kind}:{id}` of the reference that failed.
    pub reference: String,
    /// `code: reason` from the underlying scope check.
    pub reason: String,
}

/// One bounded grounding answer — a snapshot over a single tenant tx, so
/// `snapshot_at` is honest (all facts read on the same tx view).
#[derive(Debug)]
pub struct GroundedAnswer {
    pub snapshot_at: DateTime<Utc>,
    /// Discriminator of the kind answered (`"journal"`, `"memory"`, ...).
    pub kind: &'static str,
    pub facts: Vec<GroundedFact>,
    pub unavailable: Vec<UnavailableFact>,
    pub next_cursor: Option<String>,
    pub has_more: bool,
    /// `true` when a walk hit the depth/count cap rather than completing.
    pub truncated: bool,
}

// ---------------------------------------------------------------------------
// Scoped durable memory
// ---------------------------------------------------------------------------

/// One provenance source a memory note derives from (§16.2).
#[derive(Debug, Clone)]
pub struct MemorySource {
    pub target_kind: TargetKind,
    pub target_id: Uuid,
    /// Required iff `target_kind == CommandEffect`.
    pub effect_index: Option<i32>,
}

/// `agent.memory.record` input — the write lands as an AGENT_MEMORY evidence
/// object with DERIVED_FROM edges to every source and an optional SUPERSEDES
/// edge to the note it replaces.
#[derive(Debug, Clone)]
pub struct NewMemoryNote {
    /// Continuity scope the note belongs to (e.g. `"entity"`, `"run"`).
    pub scope: String,
    /// The claim the agent wants remembered — stored as document content.
    pub summary: String,
    /// Provenance sources — must be in the caller's scope or the write
    /// fails (evidence scope rules are inherited, §16.2).
    pub sources: Vec<MemorySource>,
    /// Prior note this one replaces — the superseded note stops being
    /// "current" but stays in history.
    pub supersedes: Option<Uuid>,
    /// Optional backdated receipt timestamp; defaults to NOW() server-side.
    pub received_at: Option<DateTime<Utc>>,
}

/// One memory note as resolved for a scoped listing.
#[derive(Debug, Clone)]
pub struct MemoryNote {
    pub evidence_id: Uuid,
    pub scope: String,
    /// The stored claim (`None` if the row was redacted).
    pub summary: Option<String>,
    pub received_at: DateTime<Utc>,
    /// Citations of the DERIVED_FROM sources.
    pub source_citations: Vec<String>,
    /// Citation of the superseded note, when this one replaces one.
    pub supersedes: Option<String>,
    /// Who wrote it: `person`, `model`, or `unknown` for notes recorded before
    /// provenance was kept.
    pub origin: String,
    /// The row's version, so a person can forget it with `expected_version`.
    pub row_version: i32,
}

// ---------------------------------------------------------------------------
// Compatibility bridge (§16.3)
// ---------------------------------------------------------------------------

/// How one tool surfaces on the generic kernel — derived ONLY from the
/// registry's declared contract (`required_scope` + `ToolEffect`) and the
/// caller's authorization context. Never from document/prompt content.
#[derive(Debug, Clone)]
pub struct ToolAuthorization {
    pub tool: String,
    /// The scope the registry declares — `None` when the tool is unknown.
    pub required_scope: Option<String>,
    /// `"READ_ONLY"` / `"MUTATION"` / `"EXTERNAL_EFFECT"` / `None` (unknown).
    pub effect: Option<&'static str>,
    pub decision: AuthzDecision,
}

/// What the authorization verdict allows on this surface.
#[derive(Debug, Clone, PartialEq)]
pub enum AuthzDecision {
    /// Read-only tool + scope held → the existing invoke path may dispatch.
    DirectRead,
    /// Mutating tool with a bridged operation → must run through bound
    /// approval (`propose` → `decide` → `execute`), never directly.
    RequiresApproval { operation: &'static str },
    /// Unknown tool or missing scope — refused (records the missing scope).
    Denied { reason: String },
    /// A real mutating tool this lane does not yet map onto a command — the
    /// truthful answer (no silent dispatch, no fake result).
    Unbridged { reason: String },
}

/// The resolved command material for one bridged tool intent — what the
/// proposal binds and the envelope carries. `bound_digest` is the intent
/// digest with `approval_id` normalized to `None` (the workflow contract).
#[derive(Debug, Clone)]
pub struct BridgedIntent {
    /// The copilot tool this intent came from (e.g. `submit_journal_entry`).
    pub tool: String,
    /// The generic command type (`journal.post`).
    pub operation: String,
    pub contract_version: u32,
    pub book_id: Uuid,
    pub accounting_date: AccountingDate,
    /// Canonical command payload (journal lines etc.).
    pub payload: Value,
    /// Posting total (functional, 4dp) for the approval's amount field.
    pub amount: Option<String>,
    /// Functional currency code for the approval's currency field.
    pub currency: Option<String>,
}

impl BridgedIntent {
    /// The intent JSON the approval binds — identical shape to
    /// `workflow::service`'s `intent_digest` input (entity/book filled from
    /// the resolved context).
    pub fn intent_json(&self, entity_id: Uuid) -> Value {
        json!({
            "command_type": self.operation.as_str(),
            "contract_version": self.contract_version,
            "entity_id": entity_id.to_string(),
            "book_id": self.book_id.to_string(),
            "target": Value::Null,
            "source_refs": Value::Array(Vec::new()),
            "payload": self.payload.clone(),
        })
    }

    /// The digest `verify_binding` re-derives at execute time — the same
    /// payload view with the approval normalized out.
    pub fn bound_digest(&self, entity_id: Uuid) -> String {
        intent_digest(&PayloadView {
            command_type: &self.operation,
            contract_version: self.contract_version,
            entity_id: &entity_id,
            book_id: Some(&self.book_id),
            target: None,
            source_refs: &json!([]),
            approval_id: None,
            policy_revision: None,
            payload: &self.payload,
        })
    }
}

/// `propose` input — everything the bound approval records.
#[derive(Debug, Clone)]
pub struct ProposalRequest {
    pub intent: BridgedIntent,
    /// `approver_spec` JSON for `NewApproval` (kind/membership_ids/quorum/sod).
    pub approver_spec: Value,
    /// Policy versions evaluated into the decision (e.g. `{"default@1"}`).
    pub policy_versions: Value,
    /// §10 impact preview (computed deltas); stored on the approval row.
    pub impact_preview: Value,
    /// Copilot-side proposal/run reference — recorded on the approval.
    pub proposal_ref: Option<String>,
    /// Idempotent-request nonce; same nonce + digest dedupes the request.
    pub request_nonce: i64,
    pub ttl_secs: Option<i64>,
    pub create_work_item: bool,
    pub idempotency_key: String,
}

/// What `propose` returns — the approval + its identity material.
#[derive(Debug)]
pub struct ProposalHandle {
    pub approval_id: Uuid,
    pub work_item_id: Option<Uuid>,
    pub evidence_id: Option<Uuid>,
    /// The digest the approval bound — `execute` verifies it verbatim.
    pub bound_digest: String,
    /// `true` when the nonce deduped onto a live prior request.
    pub deduplicated: bool,
    pub receipt: CommandReceipt,
}

/// What `resolve_execution` reports for one command id — the bridge's
/// truthful verdict surface, preserving `EffectOutcome` semantics (§16.3):
/// invoked ≠ committed; committed-but-unverifiable is pending, not failure.
#[derive(Debug)]
pub enum BridgedOutcome {
    /// Committed + postconditions verified in the caller's scope.
    Committed {
        receipt: CommandReceipt,
        effects: Vec<CommandEffect>,
    },
    /// Idempotent replay — the same committed record (not re-executed).
    Replay {
        receipt: CommandReceipt,
        effects: Vec<CommandEffect>,
    },
    /// Recorded DENIED receipt — a durable refusal, still resolvable.
    Denied {
        command_id: Uuid,
        code: String,
        reason: String,
    },
    /// Recorded FAILED receipt.
    Failed {
        command_id: Uuid,
        code: String,
        reason: String,
    },
    /// Committed but the produced state could not be confirmed in the
    /// caller's bound scope (e.g. resolved under a different book) — or the
    /// receipt itself sits in AMBIGUOUS. Surfaces as `EffectOutcome::
    /// Ambiguous` with [`PENDING_NOTE`], never as failure.
    CommittedUnverified {
        receipt: CommandReceipt,
        effects: Vec<CommandEffect>,
    },
    /// No receipt visible under this context (absent, other entity, or
    /// another principal's record) — the no-oracle answer.
    Unknown,
}
