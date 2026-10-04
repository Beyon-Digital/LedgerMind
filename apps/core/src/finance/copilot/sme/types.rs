//! §16.1 tool-contract vocabulary + the shared result envelopes for the
//! SME copilot tool lane (serde-free, mirroring `copilot::grounding`).
//!
//! Every tool declares the full §16.1 contract up front — id/version,
//! domain, input schema, effect class, required capabilities, modes,
//! pagination, snapshot/freshness metadata, timeout/budget, evidence
//! outputs, sensitive-field policy and result semantics — as a static
//! [`ToolContract`] row in `contract.rs`. Runtime answers flow as
//! [`SmeAnswer`] (read) / [`PreviewArtifact`] (act) under
//! [`ToolOutcome`].

use uuid::Uuid;

/// The lane's contract version — every SME tool ships under one tag.
pub const TOOL_VERSION: &str = "sme-tools/v1";

/// §16.1 modes.
pub const MODE_ASK: &str = "ask";
pub const MODE_ANALYZE: &str = "analyze";
pub const MODE_ACT: &str = "act";

/// Bounded page ceiling — every paged tool clamps to it (§16.1
/// "bounded items"); C08's own clamp is 200, ours is stricter.
pub const MAX_PAGE: usize = 100;

// ---------------------------------------------------------------------------
// §16.1 contract rows
// ---------------------------------------------------------------------------

/// §16.1 effect class — this lane ships `read` and `preview` only.
/// Previews propose; they never execute (§16.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EffectClass {
    Read,
    Preview,
}

impl EffectClass {
    pub fn as_str(&self) -> &'static str {
        match self {
            EffectClass::Read => "read",
            EffectClass::Preview => "preview",
        }
    }
}

/// §16.1 snapshot/freshness metadata — how an answer's freshness is
/// declared to the caller.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Freshness {
    /// Pinned report snapshot — the C08 surfaces run `REPEATABLE READ,
    /// READ ONLY` and stamp `read_cutoff` (xmin:xmax:xip).
    SnapshotPinned,
    /// Bound row reads inside one tenant tx — committed state at call
    /// time, stamped with the call's `snapshot_at`.
    BoundRows,
}

impl Freshness {
    pub fn as_str(&self) -> &'static str {
        match self {
            Freshness::SnapshotPinned => "snapshot_pinned",
            Freshness::BoundRows => "bound_rows",
        }
    }
}

/// §16.1 sensitive-field policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SensitivePolicy {
    /// Ids + domain fields only — nothing below the stored row.
    DomainRowsOnly,
    /// Payment rails — provider refs surface only in their stored
    /// masked form; no account numbers, no secrets.
    MaskedRails,
}

impl SensitivePolicy {
    pub fn as_str(&self) -> &'static str {
        match self {
            SensitivePolicy::DomainRowsOnly => "domain_rows_only",
            SensitivePolicy::MaskedRails => "masked_rails",
        }
    }
}

/// §16.1 result semantics — what an outcome means.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResultSemantics {
    /// Bounded cited facts + typed `unavailable` — never invented data.
    CitedFacts,
    /// The persisted P10 preview artifact + the intended command
    /// material — non-executing by construction.
    PreviewArtifact,
}

impl ResultSemantics {
    pub fn as_str(&self) -> &'static str {
        match self {
            ResultSemantics::CitedFacts => "cited_facts",
            ResultSemantics::PreviewArtifact => "preview_artifact",
        }
    }
}

/// One §16.1-declared tool contract — a registry row.
pub struct ToolContract {
    /// Public tool id (`sme.*`).
    pub id: &'static str,
    /// Contract version tag (`sme-tools/v1`).
    pub version: &'static str,
    /// Owning SME domain.
    pub domain: &'static str,
    /// One-line intent for the registry listing.
    pub description: &'static str,
    /// §16.1 input schema — declared required/optional argument names;
    /// dispatch rejects undeclared arguments (`args_unknown:*`).
    pub input_required: &'static [&'static str],
    pub input_optional: &'static [&'static str],
    /// §16.1 effect class.
    pub effect: EffectClass,
    /// Required capabilities — ANY-of grant is sufficient (the domain
    /// service re-checks its own capability inside dispatch).
    pub capabilities: &'static [&'static str],
    /// §16.1 supported modes.
    pub modes: &'static [&'static str],
    /// §16.1 pagination — max items per call and whether a keyset
    /// cursor continues the page (`has_more`/`next_cursor`).
    pub max_items: usize,
    pub cursor: bool,
    /// §16.1 snapshot/freshness metadata.
    pub freshness: Freshness,
    /// §16.1 timeout/budget — declared upper bounds; implementations
    /// stay under them.
    pub timeout_ms: u64,
    pub budget_rows: i64,
    /// §16.1 evidence outputs — every material fact cites its service
    /// output (source + date/currency on financial figures).
    pub cited_evidence: bool,
    /// §16.1 sensitive-field policy.
    pub sensitive: SensitivePolicy,
    /// §16.1 result semantics.
    pub semantics: ResultSemantics,
}

// ---------------------------------------------------------------------------
// Read envelope — bounded, cited, freshness-stamped
// ---------------------------------------------------------------------------

/// One cited fact in a read answer — the §16.1 evidence output.
#[derive(Debug, Clone)]
pub struct SmeFact {
    /// Fact kind (`aging_row`, `statement_line`, `money_figure`,
    /// `movement_delta`, `unmatched_bank_line`, `unmatched_group`,
    /// `open_item`, `document`, `bill`, `bill_event`, `payment`,
    /// `report_gap`, `snapshot_figure`).
    pub kind: &'static str,
    /// Stable citation `"{prefix}:{id8}"` (deterministic — the row's
    /// own identity, replayable).
    pub citation: String,
    /// The service/table the figure came from + the spec args that
    /// produced it — the §16.1 "source" requirement.
    pub source: serde_json::Value,
    /// The business date the fact carries (booking/posting/accounting).
    pub date: Option<String>,
    /// The fact's currency when it carries a monetary figure.
    pub currency: Option<String>,
    /// The fact's material — the row fields as the service returned
    /// them (money already `format_money`'d by the renderer).
    pub detail: serde_json::Value,
}

/// A typed gap — a valid answer, never silent and never invented
/// (§16.1 "unavailable" is a valid answer).
#[derive(Debug, Clone)]
pub struct UnavailableEntry {
    /// What could not be answered (`{kind}:{id-or-scope}`).
    pub reference: String,
    /// The reason code (`typed_gap:account_role:*`, `resource_absent`,
    /// `stale_version:*`, `state_unexpected:*`, `not_proposable:*`).
    pub reason: String,
}

/// What a read tool returns — bounded, cited, snapshot-stamped.
#[derive(Debug)]
pub struct SmeAnswer {
    pub tool: &'static str,
    /// Call-time stamp — the freshness declaration for bound rows.
    pub snapshot_at: String,
    /// The pinned report cutoff when the backing surface pins one
    /// (`read_cutoff` verbatim from the C08 render).
    pub read_cutoff: Option<serde_json::Value>,
    pub facts: Vec<SmeFact>,
    /// Typed gaps / unavailable slices.
    pub unavailable: Vec<UnavailableEntry>,
    /// Keyset cursor for the next page (the domain report's own
    /// cursor, or the row-key cursor for row reads).
    pub next_cursor: Option<String>,
    /// `limit+1`-style bound — more rows exist beyond this page.
    pub has_more: bool,
}

// ---------------------------------------------------------------------------
// Preview envelope — the P10 artifact + intended command material
// ---------------------------------------------------------------------------

/// The persisted P10 preview artifact plus the intended command
/// material (§16.3 — the agent proposes; it does not execute).
#[derive(Debug)]
pub struct PreviewArtifact {
    pub tool: &'static str,
    pub preview_id: Uuid,
    pub status: String,
    /// The digest this preview binds — equals the eventual domain
    /// command's `payload_digest()` over the same material.
    pub bound_digest: String,
    /// True when materialize deduped onto an identical live preview.
    pub deduplicated: bool,
    pub policy_decision_id: Option<Uuid>,
    pub policy_revision: Option<String>,
    /// The recorded policy outcome (`ALLOW` | `REQUIRE_APPROVAL` |
    /// `DENY`) — `REQUIRE_APPROVAL` is the bound-approval requirement
    /// §16.3 mandates before any execution.
    pub policy_outcome: Option<String>,
    /// The recorded plan — typed diff + intended effects.
    pub plan: serde_json::Value,
    pub expires_at: Option<String>,
    pub evidence_id: Option<Uuid>,
    /// The intended command material exactly as `workflow.execute`'s
    /// `ExecuteInput.intent` carries it — re-digests to `bound_digest`.
    pub intent: serde_json::Value,
}

/// The dispatch outcome.
#[derive(Debug)]
pub enum ToolOutcome {
    Answer(SmeAnswer),
    Preview(PreviewArtifact),
    /// The tool ran but the requested slice is unavailable — a valid
    /// answer, never an error and never invention (§16.1).
    Unavailable {
        reference: String,
        reason: String,
    },
}
