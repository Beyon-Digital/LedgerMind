//! K03 reconciliation-service types (handoff §12.3–§12.4): session,
//! match-lifecycle, and adjustment row shapes plus the command input
//! specs. Mirrors the sibling lanes (`banking::types`,
//! `settlements::types`): typed rows, `as_str()`-coded enums, serde-free
//! values.
//!
//! Sign convention: `bank_statement_lines.amount` is stored absolute with
//! `direction` carrying the sign flag; subject adapters normalize to the
//! engine's debit-negative / credit-positive residual sign.

use chrono::{DateTime, NaiveDate, Utc};
use rust_decimal::Decimal;
use uuid::Uuid;

use crate::finance::context::AccountingDate;

/// Command-type vocabulary (the operation names receipts/effects bind).
pub mod command {
    /// Open a statement-window session against a bank account.
    pub const SESSION_OPEN: &str = "recon.session.open";
    /// Close a session: all in-window lines resolved + balance tie.
    pub const SESSION_CLOSE: &str = "recon.session.close";
    /// Run the engine over the session's unresolved lines and persist the
    /// emitted candidates as PROPOSED matches.
    pub const CANDIDATES_GENERATE: &str = "recon.candidates.generate";
    /// Operator accept: PROPOSED → CONFIRMED (advisory revalidation).
    pub const MATCH_CONFIRM: &str = "recon.match.confirm";
    /// Operator reject: PROPOSED|CONFIRMED → REJECTED (free pre-commit).
    pub const MATCH_REJECT: &str = "recon.match.reject";
    /// Commit a confirmed match — the money path through C05 commands.
    pub const MATCH_COMMIT: &str = "recon.match.commit";
    /// Undo a committed match — a reversal producing new facts.
    pub const MATCH_REVERSE: &str = "recon.match.reverse";
    /// Explicitly resolve a line as ignorable (reason required).
    pub const LINE_IGNORE: &str = "recon.line.ignore";
    /// Park a line for adjudication as a WorkItem (EXCLUDED).
    pub const LINE_PARK: &str = "recon.line.park";
    /// Book a fee/FX/rounding explanation through the posting path.
    pub const ADJUSTMENT_RECORD: &str = "recon.adjustment.record";
}

/// Typed contract version.
pub const CONTRACT_V1: u32 = 1;

/// The provider identity produced payments carry on the settlements
/// dedupe surface — `(entity, "bank.statement_line", source_row_key)` is
/// the non-duplicating claim, independent of the request key.
pub const BANK_LINE_PROVIDER: &str = "bank.statement_line";

/// `SubjectKind::Other` token for a linkable posted payment.
pub const PAYMENT_RECORD_TOKEN: &str = "payment_record";

/// WorkItem queue parked lines land in.
pub const PARK_QUEUE: &str = "reconciliation";

// ---------------------------------------------------------------------------
// Enums
// ---------------------------------------------------------------------------

/// Session lifecycle — CLOSED is the successful conclusion; STALE marks a
/// closed conclusion invalidated by a backdated bank line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionStatus {
    Open,
    Closed,
    Stale,
}

impl SessionStatus {
    /// Machine code stored on the row.
    pub fn as_str(&self) -> &'static str {
        match self {
            SessionStatus::Open => "OPEN",
            SessionStatus::Closed => "CLOSED",
            SessionStatus::Stale => "STALE",
        }
    }

    /// Decode a stored code.
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "OPEN" => Some(Self::Open),
            "CLOSED" => Some(Self::Closed),
            "STALE" => Some(Self::Stale),
            _ => None,
        }
    }
}

/// Per-session line resolution — the close-out gate reads this surface.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineResolution {
    Pending,
    Committed,
    Ignored,
    Parked,
    Adjusted,
}

impl LineResolution {
    /// Machine code stored on the row.
    pub fn as_str(&self) -> &'static str {
        match self {
            LineResolution::Pending => "PENDING",
            LineResolution::Committed => "COMMITTED",
            LineResolution::Ignored => "IGNORED",
            LineResolution::Parked => "PARKED",
            LineResolution::Adjusted => "ADJUSTED",
        }
    }
}

/// Match lifecycle state machine (enforced by `recon_match_guard`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MatchState {
    Proposed,
    Confirmed,
    Committed,
    Rejected,
    Reversed,
    Superseded,
}

impl MatchState {
    /// Machine code stored on the row.
    pub fn as_str(&self) -> &'static str {
        match self {
            MatchState::Proposed => "PROPOSED",
            MatchState::Confirmed => "CONFIRMED",
            MatchState::Committed => "COMMITTED",
            MatchState::Rejected => "REJECTED",
            MatchState::Reversed => "REVERSED",
            MatchState::Superseded => "SUPERSEDED",
        }
    }

    /// Decode a stored code.
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "PROPOSED" => Some(Self::Proposed),
            "CONFIRMED" => Some(Self::Confirmed),
            "COMMITTED" => Some(Self::Committed),
            "REJECTED" => Some(Self::Rejected),
            "REVERSED" => Some(Self::Reversed),
            "SUPERSEDED" => Some(Self::Superseded),
            _ => None,
        }
    }
}

/// The adjustment classification — what kind of bank-side explanation
/// the journal carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdjustmentKind {
    /// Bank fee / service charge.
    Fee,
    /// Foreign-exchange difference on settlement.
    FxDifference,
    /// Sub-minor-unit rounding residual.
    Rounding,
    /// Internal transfer leg.
    Transfer,
    /// Any other declared explanation.
    Other,
}

impl AdjustmentKind {
    /// Machine code stored on the row.
    pub fn as_str(&self) -> &'static str {
        match self {
            AdjustmentKind::Fee => "FEE",
            AdjustmentKind::FxDifference => "FX_DIFFERENCE",
            AdjustmentKind::Rounding => "ROUNDING",
            AdjustmentKind::Transfer => "TRANSFER",
            AdjustmentKind::Other => "OTHER",
        }
    }
}

/// Session audit-spine event kinds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionEventKind {
    Opened,
    LinesAttached,
    ProposalsGenerated,
    LineIgnored,
    LineParked,
    Adjusted,
    MatchCommitted,
    MatchReversed,
    Closed,
    StaleMarked,
}

impl SessionEventKind {
    /// Machine code stored on the row.
    pub fn as_str(&self) -> &'static str {
        match self {
            SessionEventKind::Opened => "OPENED",
            SessionEventKind::LinesAttached => "LINES_ATTACHED",
            SessionEventKind::ProposalsGenerated => "PROPOSALS_GENERATED",
            SessionEventKind::LineIgnored => "LINE_IGNORED",
            SessionEventKind::LineParked => "LINE_PARKED",
            SessionEventKind::Adjusted => "ADJUSTED",
            SessionEventKind::MatchCommitted => "MATCH_COMMITTED",
            SessionEventKind::MatchReversed => "MATCH_REVERSED",
            SessionEventKind::Closed => "CLOSED",
            SessionEventKind::StaleMarked => "STALE_MARKED",
        }
    }
}

/// Match audit-spine event kinds (one per lifecycle edge).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MatchEventKind {
    Proposed,
    Confirmed,
    Rejected,
    Committed,
    Reversed,
    Superseded,
}

impl MatchEventKind {
    /// Machine code stored on the row.
    pub fn as_str(&self) -> &'static str {
        match self {
            MatchEventKind::Proposed => "PROPOSED",
            MatchEventKind::Confirmed => "CONFIRMED",
            MatchEventKind::Rejected => "REJECTED",
            MatchEventKind::Committed => "COMMITTED",
            MatchEventKind::Reversed => "REVERSED",
            MatchEventKind::Superseded => "SUPERSEDED",
        }
    }
}

// ---------------------------------------------------------------------------
// Row types
// ---------------------------------------------------------------------------

/// A `recon_sessions` row.
#[derive(Debug, Clone)]
pub struct SessionRow {
    pub session_id: Uuid,
    pub entity_id: Uuid,
    pub bank_account_id: Uuid,
    pub book_id: Uuid,
    pub window_start: NaiveDate,
    pub window_end: NaiveDate,
    pub opening_balance: Decimal,
    pub closing_balance: Decimal,
    pub currency: String,
    pub statement_reference: Option<String>,
    pub status: SessionStatus,
    pub lines_total: i64,
    pub lines_resolved: i64,
    pub checkpoint: serde_json::Value,
    pub checkpoint_seq: i64,
    pub conclusion: Option<serde_json::Value>,
    pub opened_command_id: Uuid,
    pub closed_at: Option<DateTime<Utc>>,
    pub staled_line_id: Option<Uuid>,
    pub row_version: i64,
}

/// A `recon_session_lines` row.
#[derive(Debug, Clone)]
pub struct SessionLineRow {
    pub session_id: Uuid,
    pub bank_line_id: Uuid,
    pub entity_id: Uuid,
    pub amount: Decimal,
    pub direction: String,
    pub currency: String,
    pub booking_date: NaiveDate,
    pub resolution: LineResolution,
    pub match_id: Option<Uuid>,
    pub adjustment_id: Option<Uuid>,
    pub work_item_id: Option<Uuid>,
    pub row_version: i64,
}

/// A `recon_matches` row — the persisted proposal plus lifecycle stamps.
#[derive(Debug, Clone)]
pub struct MatchRow {
    pub match_id: Uuid,
    pub entity_id: Uuid,
    pub session_id: Uuid,
    pub candidate_id: String,
    pub rule: String,
    pub policy_id: String,
    pub policy_version: String,
    /// The full bound policy object (JSON — serde-free construction).
    pub policy: serde_json::Value,
    pub allocations: serde_json::Value,
    pub difference: Decimal,
    pub state: MatchState,
    pub produced: Option<serde_json::Value>,
    pub linked_payment_id: Option<Uuid>,
    pub committed_command_id: Option<Uuid>,
    pub reversed_at: Option<DateTime<Utc>>,
    pub row_version: i64,
}

/// A `recon_adjustments` row.
#[derive(Debug, Clone)]
pub struct AdjustmentRow {
    pub adjustment_id: Uuid,
    pub entity_id: Uuid,
    pub session_id: Uuid,
    pub bank_line_id: Uuid,
    pub book_id: Uuid,
    pub classification: String,
    pub counterpart_account_id: Uuid,
    pub counterpart_account_number: String,
    pub amount: Decimal,
    pub currency: String,
    pub direction: String,
    pub accounting_date: NaiveDate,
    pub reason: String,
    pub evidence_id: Option<Uuid>,
    pub approval_id: Option<Uuid>,
    pub journal_id: Option<Uuid>,
    pub journal_number: Option<String>,
    pub row_version: i64,
}

/// A locked bank statement line — the commit path's working row (the
/// trigger-frozen identity columns plus the mutable recon surface).
#[derive(Debug, Clone)]
pub struct BankLineRow {
    pub bank_line_id: Uuid,
    pub import_id: Uuid,
    pub entity_id: Uuid,
    pub bank_account_id: Uuid,
    pub source_row_key: String,
    pub provider_ref: Option<String>,
    pub booking_date: NaiveDate,
    pub value_date: Option<NaiveDate>,
    pub amount: Decimal,
    pub currency: String,
    pub direction: String,
    pub description: Option<String>,
    pub reference: Option<String>,
    pub payee: Option<String>,
    pub ambiguous: bool,
    pub recon_status: String,
    pub row_version: i64,
}

/// A locked open item (AR or AP side).
#[derive(Debug, Clone)]
pub struct OpenItemRow {
    /// `true` = `ar_open_items`; `false` = `ap_open_items`.
    pub ar_side: bool,
    pub open_item_id: Uuid,
    pub entity_id: Uuid,
    pub party_id: Uuid,
    pub book_id: Uuid,
    pub document_number: String,
    pub currency: String,
    pub original_amount: Decimal,
    pub open_amount: Decimal,
    pub posted_date: NaiveDate,
    pub due_date: NaiveDate,
    pub lifecycle: String,
    pub row_version: i64,
}

/// A locked payment record — the link-match right side.
#[derive(Debug, Clone)]
pub struct PaymentRow {
    pub payment_id: Uuid,
    pub entity_id: Uuid,
    pub kind: String,
    pub direction: String,
    pub party_id: Uuid,
    pub book_id: Uuid,
    pub currency: String,
    pub amount: Decimal,
    pub accounting_date: NaiveDate,
    pub lifecycle: String,
    pub row_version: i64,
}

// ---------------------------------------------------------------------------
// Command specs (the typed input the service layer validates then binds
// into the envelope payload — serde-free construction)
// ---------------------------------------------------------------------------

/// `recon.session.open` input.
#[derive(Debug, Clone)]
pub struct OpenSessionSpec {
    pub bank_account_id: Uuid,
    /// Book the session's postings land in — the context must bind it.
    pub window_start: AccountingDate,
    pub window_end: AccountingDate,
    /// Asserted statement balances (account currency).
    pub opening_balance: Decimal,
    pub closing_balance: Decimal,
    pub statement_reference: Option<String>,
}

/// `recon.candidates.generate` input — the policy object the proposals
/// bind (id + version + bounds persisted on each match).
#[derive(Debug, Clone)]
pub struct GenerateSpec {
    pub session_id: Uuid,
    pub policy: crate::finance::reconciliation::engine::policy::TolerancePolicy,
}

/// `recon.match.confirm` input.
#[derive(Debug, Clone)]
pub struct ConfirmSpec {
    pub match_id: Uuid,
    /// Optional observed-version binding (re-checks the operator's view).
    pub expected_version: Option<i64>,
}

/// `recon.match.reject` input.
#[derive(Debug, Clone)]
pub struct RejectSpec {
    pub match_id: Uuid,
    pub reason: Option<String>,
}

/// `recon.match.commit` input — the match is CONFIRMED; every allocated
/// subject re-validates under its pinned policy inside the lock set.
#[derive(Debug, Clone)]
pub struct CommitSpec {
    pub match_id: Uuid,
    pub expected_version: Option<i64>,
    /// Posting date for produced payment journals; defaults to each
    /// line's value date (else booking date).
    pub accounting_date: Option<AccountingDate>,
}

/// `recon.match.reverse` input — a COMMITTED match undoes via the C05
/// allocation-reversal path (new facts), never a delete.
#[derive(Debug, Clone)]
pub struct ReverseSpec {
    pub match_id: Uuid,
    pub expected_version: Option<i64>,
    /// Posting date for the reclassification journals.
    pub accounting_date: AccountingDate,
}

/// `recon.line.ignore` input — explicit operator dismissal.
#[derive(Debug, Clone)]
pub struct IgnoreSpec {
    pub session_id: Uuid,
    pub bank_line_id: Uuid,
    /// Required — an ignored line always carries the why.
    pub reason: String,
}

/// `recon.line.park` input — disposition the line as a WorkItem.
#[derive(Debug, Clone)]
pub struct ParkSpec {
    pub session_id: Uuid,
    pub bank_line_id: Uuid,
    pub reason: Option<String>,
}

/// `recon.session.close` input.
#[derive(Debug, Clone)]
pub struct CloseSpec {
    pub session_id: Uuid,
    pub expected_version: Option<i64>,
}

/// `recon.adjustment.record` input — the adjustment explains exactly the
/// bank line's absolute amount (never a partial plug); the counterpart
/// account carries the book-side leg.
#[derive(Debug, Clone)]
pub struct AdjustmentSpec {
    pub session_id: Uuid,
    pub bank_line_id: Uuid,
    pub classification: AdjustmentKind,
    /// The book-side account (expense/revenue/suspense) — explicit.
    pub counterpart_account_id: Uuid,
    /// Required operator note (evidence of intent).
    pub reason: String,
    pub evidence_id: Option<Uuid>,
    /// Bound approval the command verifies + consumes when present —
    /// an approved adjustment is an approval-bound intent (§12.3).
    pub approval_id: Option<Uuid>,
    /// Posting date override; defaults to the line's effective date.
    pub accounting_date: Option<AccountingDate>,
}
