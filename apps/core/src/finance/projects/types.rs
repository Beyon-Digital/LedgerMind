//! Projects row/value types — the O05 aggregates (handoff §13.4/§13.5).
//!
//! Vocabularies are VARCHAR+CHECK at the database layer; here they are
//! `as_str`/`parse` enums so a stored value outside the reviewed set is
//! a decode failure, never a silent pass. No serde derives — the
//! container suite compiles this module serde-free; all JSON payloads
//! are hand-encoded via `serde_json::json!`.

use chrono::{DateTime, NaiveDate, Utc};
use rust_decimal::Decimal;
use uuid::Uuid;

use crate::finance::context::AccountingDate;

// ---------------------------------------------------------------------------
// Projects
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProjectLifecycle {
    Draft,
    /// Open for entries, commitments, budgets, schedules.
    Active,
    /// Frozen operationally — no new entries; existing commitments stay.
    OnHold,
    /// Terminal: all activity settled.
    Closed,
    /// Terminal: never activated or abandoned.
    Cancelled,
}

impl ProjectLifecycle {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Draft => "DRAFT",
            Self::Active => "ACTIVE",
            Self::OnHold => "ON_HOLD",
            Self::Closed => "CLOSED",
            Self::Cancelled => "CANCELLED",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "DRAFT" => Some(Self::Draft),
            "ACTIVE" => Some(Self::Active),
            "ON_HOLD" => Some(Self::OnHold),
            "CLOSED" => Some(Self::Closed),
            "CANCELLED" => Some(Self::Cancelled),
            _ => None,
        }
    }
    /// Entries/commitments may be recorded only while ACTIVE.
    pub fn accepts_activity(&self) -> bool {
        matches!(self, Self::Active)
    }
    pub fn is_terminal(&self) -> bool {
        matches!(self, Self::Closed | Self::Cancelled)
    }
}

/// Project reporting posture: RESTRICTED elevates every detail read to
/// `audit:read` principals; aggregates stay masked either way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProjectPrivacy {
    Standard,
    Restricted,
}

impl ProjectPrivacy {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Standard => "STANDARD",
            Self::Restricted => "RESTRICTED",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "STANDARD" => Some(Self::Standard),
            "RESTRICTED" => Some(Self::Restricted),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProjectEventKind {
    Created,
    Activated,
    Held,
    Resumed,
    Closed,
    Cancelled,
    Updated,
}

impl ProjectEventKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Created => "CREATED",
            Self::Activated => "ACTIVATED",
            Self::Held => "HELD",
            Self::Resumed => "RESUMED",
            Self::Closed => "CLOSED",
            Self::Cancelled => "CANCELLED",
            Self::Updated => "UPDATED",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "CREATED" => Some(Self::Created),
            "ACTIVATED" => Some(Self::Activated),
            "HELD" => Some(Self::Held),
            "RESUMED" => Some(Self::Resumed),
            "CLOSED" => Some(Self::Closed),
            "CANCELLED" => Some(Self::Cancelled),
            "UPDATED" => Some(Self::Updated),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CostCenterLifecycle {
    Active,
    Inactive,
}

impl CostCenterLifecycle {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Active => "ACTIVE",
            Self::Inactive => "INACTIVE",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "ACTIVE" => Some(Self::Active),
            "INACTIVE" => Some(Self::Inactive),
            _ => None,
        }
    }
}

// ---------------------------------------------------------------------------
// Budgets — the single project budget authority (same disjoint-stage
// discipline as the procurement authority)
// ---------------------------------------------------------------------------

/// Enforcement behaviour when a draw exceeds remaining headroom.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BudgetEnforcement {
    /// The draw is refused: `INSUFFICIENT_RESIDUAL` + a required WorkItem.
    Hard,
    /// The draw proceeds; `remaining` goes negative and stays visible.
    Soft,
    /// The draw proceeds; advisory posture for reporting.
    Advisory,
}

impl BudgetEnforcement {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Hard => "HARD",
            Self::Soft => "SOFT",
            Self::Advisory => "ADVISORY",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "HARD" => Some(Self::Hard),
            "SOFT" => Some(Self::Soft),
            "ADVISORY" => Some(Self::Advisory),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BudgetLifecycle {
    Active,
    /// Frozen: only `RELEASE` transitions still post.
    Closed,
}

impl BudgetLifecycle {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Active => "ACTIVE",
            Self::Closed => "CLOSED",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "ACTIVE" => Some(Self::Active),
            "CLOSED" => Some(Self::Closed),
            _ => None,
        }
    }
}

/// Pipeline stages — the mutually-exclusive buckets a committed currency
/// unit occupies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BudgetStage {
    Reserved,
    Committed,
    Accrued,
    Invoiced,
    Paid,
    /// Disposal counter — money returned to headroom, never re-counted.
    Released,
}

impl BudgetStage {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Reserved => "RESERVED",
            Self::Committed => "COMMITTED",
            Self::Accrued => "ACCRUED",
            Self::Invoiced => "INVOICED",
            Self::Paid => "PAID",
            Self::Released => "RELEASED",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "RESERVED" => Some(Self::Reserved),
            "COMMITTED" => Some(Self::Committed),
            "ACCRUED" => Some(Self::Accrued),
            "INVOICED" => Some(Self::Invoiced),
            "PAID" => Some(Self::Paid),
            "RELEASED" => Some(Self::Released),
            _ => None,
        }
    }
}

/// The stage-transition vocabulary of `proj_budget_events`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BudgetEventKind {
    /// available → reserved.
    Reserve,
    /// available → committed (commitment approval).
    Commit,
    /// (reserved|committed) → released — money returned to headroom.
    Release,
    /// committed → accrued (commitment consumption).
    Accrue,
    /// accrued → committed (consumption reversal).
    Unaccrue,
    /// accrued → invoiced (`mark_invoiced` — bill-side hook).
    Invoice,
    /// invoiced → paid (`mark_paid` — settlement-side hook).
    Pay,
}

impl BudgetEventKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Reserve => "RESERVE",
            Self::Commit => "COMMIT",
            Self::Release => "RELEASE",
            Self::Accrue => "ACCRUE",
            Self::Unaccrue => "UNACCRUE",
            Self::Invoice => "INVOICE",
            Self::Pay => "PAY",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "RESERVE" => Some(Self::Reserve),
            "COMMIT" => Some(Self::Commit),
            "RELEASE" => Some(Self::Release),
            "ACCRUE" => Some(Self::Accrue),
            "UNACCRUE" => Some(Self::Unaccrue),
            "INVOICE" => Some(Self::Invoice),
            "PAY" => Some(Self::Pay),
            _ => None,
        }
    }

    /// The (from, to) stage pair this event kind moves. `None` for
    /// `from` = available headroom.
    pub fn stages(&self) -> (Option<BudgetStage>, BudgetStage) {
        match self {
            Self::Reserve => (None, BudgetStage::Reserved),
            Self::Commit => (None, BudgetStage::Committed),
            Self::Release => (None, BudgetStage::Released),
            Self::Accrue => (Some(BudgetStage::Committed), BudgetStage::Accrued),
            Self::Unaccrue => (Some(BudgetStage::Accrued), BudgetStage::Committed),
            Self::Invoice => (Some(BudgetStage::Accrued), BudgetStage::Invoiced),
            Self::Pay => (Some(BudgetStage::Invoiced), BudgetStage::Paid),
        }
    }
}

// ---------------------------------------------------------------------------
// Commitments
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommitmentLifecycle {
    Draft,
    /// Submitted for commitment — the budget draw happens here.
    Submitted,
    /// Approved — budget COMMITTED hold is live.
    Committed,
    /// Some committed value consumed into ACCRUED.
    PartiallyConsumed,
    /// Fully consumed — terminal.
    Consumed,
    /// Outstanding hold released back to headroom — terminal.
    Released,
    /// Terminal without a draw.
    Cancelled,
}

impl CommitmentLifecycle {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Draft => "DRAFT",
            Self::Submitted => "SUBMITTED",
            Self::Committed => "COMMITTED",
            Self::PartiallyConsumed => "PARTIALLY_CONSUMED",
            Self::Consumed => "CONSUMED",
            Self::Released => "RELEASED",
            Self::Cancelled => "CANCELLED",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "DRAFT" => Some(Self::Draft),
            "SUBMITTED" => Some(Self::Submitted),
            "COMMITTED" => Some(Self::Committed),
            "PARTIALLY_CONSUMED" => Some(Self::PartiallyConsumed),
            "CONSUMED" => Some(Self::Consumed),
            "RELEASED" => Some(Self::Released),
            "CANCELLED" => Some(Self::Cancelled),
            _ => None,
        }
    }
    pub fn is_terminal(&self) -> bool {
        matches!(self, Self::Consumed | Self::Released | Self::Cancelled)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommitmentEventKind {
    Created,
    Submitted,
    Committed,
    Consumed,
    Released,
    Cancelled,
    /// The budget draw failed under HARD enforcement — the commitment
    /// parks SUBMITTED with an open shortfall WorkItem.
    BudgetDenied,
    /// A parked commitment re-attempted its draw.
    CommitRetried,
}

impl CommitmentEventKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Created => "CREATED",
            Self::Submitted => "SUBMITTED",
            Self::Committed => "COMMITTED",
            Self::Consumed => "CONSUMED",
            Self::Released => "RELEASED",
            Self::Cancelled => "CANCELLED",
            Self::BudgetDenied => "BUDGET_DENIED",
            Self::CommitRetried => "COMMIT_RETRIED",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "CREATED" => Some(Self::Created),
            "SUBMITTED" => Some(Self::Submitted),
            "COMMITTED" => Some(Self::Committed),
            "CONSUMED" => Some(Self::Consumed),
            "RELEASED" => Some(Self::Released),
            "CANCELLED" => Some(Self::Cancelled),
            "BUDGET_DENIED" => Some(Self::BudgetDenied),
            "COMMIT_RETRIED" => Some(Self::CommitRetried),
            _ => None,
        }
    }
}

// ---------------------------------------------------------------------------
// Entries — time is not money until priced (§13.4)
// ---------------------------------------------------------------------------

/// Billable classification — never a revenue switch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BillableClassification {
    Billable,
    NonBillable,
}

impl BillableClassification {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Billable => "BILLABLE",
            Self::NonBillable => "NON_BILLABLE",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "BILLABLE" => Some(Self::Billable),
            "NON_BILLABLE" => Some(Self::NonBillable),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimeEntryLifecycle {
    Draft,
    /// Operationally approved — eligible for pricing.
    Approved,
    /// Money attached under an approved rate version — write-once.
    Priced,
    Rejected,
    Cancelled,
}

impl TimeEntryLifecycle {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Draft => "DRAFT",
            Self::Approved => "APPROVED",
            Self::Priced => "PRICED",
            Self::Rejected => "REJECTED",
            Self::Cancelled => "CANCELLED",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "DRAFT" => Some(Self::Draft),
            "APPROVED" => Some(Self::Approved),
            "PRICED" => Some(Self::Priced),
            "REJECTED" => Some(Self::Rejected),
            "CANCELLED" => Some(Self::Cancelled),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CostEntryLifecycle {
    Recorded,
    Approved,
    Cancelled,
}

impl CostEntryLifecycle {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Recorded => "RECORDED",
            Self::Approved => "APPROVED",
            Self::Cancelled => "CANCELLED",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "RECORDED" => Some(Self::Recorded),
            "APPROVED" => Some(Self::Approved),
            "CANCELLED" => Some(Self::Cancelled),
            _ => None,
        }
    }
}

/// Billed marker — set by the downstream billing hook; not a revenue
/// trigger (billable ≠ recognized revenue).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BilledState {
    Unbilled,
    Billed,
}

impl BilledState {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Unbilled => "UNBILLED",
            Self::Billed => "BILLED",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "UNBILLED" => Some(Self::Unbilled),
            "BILLED" => Some(Self::Billed),
            _ => None,
        }
    }
}

// ---------------------------------------------------------------------------
// Rate profiles — effective-dated, approval-gated versions
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RateVersionLifecycle {
    Draft,
    /// Pricable — the only lifecycle a `price` command resolves.
    Approved,
    /// Retired for new pricing; existing priced entries keep it.
    Retired,
}

impl RateVersionLifecycle {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Draft => "DRAFT",
            Self::Approved => "APPROVED",
            Self::Retired => "RETIRED",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "DRAFT" => Some(Self::Draft),
            "APPROVED" => Some(Self::Approved),
            "RETIRED" => Some(Self::Retired),
            _ => None,
        }
    }
}

// ---------------------------------------------------------------------------
// Milestones
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MilestoneLifecycle {
    Pending,
    Reached,
    Cancelled,
}

impl MilestoneLifecycle {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Pending => "PENDING",
            Self::Reached => "REACHED",
            Self::Cancelled => "CANCELLED",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "PENDING" => Some(Self::Pending),
            "REACHED" => Some(Self::Reached),
            "CANCELLED" => Some(Self::Cancelled),
            _ => None,
        }
    }
}

// ---------------------------------------------------------------------------
// Recurring schedules
// ---------------------------------------------------------------------------

/// The kind of commercial draft a template emits — bounded to the two
/// forward kinds; corrections never recur.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecurDocumentKind {
    Invoice,
    Bill,
}

impl RecurDocumentKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Invoice => "INVOICE",
            Self::Bill => "BILL",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "INVOICE" => Some(Self::Invoice),
            "BILL" => Some(Self::Bill),
            _ => None,
        }
    }
    pub fn document_kind(&self) -> crate::finance::commercial::documents::types::DocumentKind {
        match self {
            Self::Invoice => crate::finance::commercial::documents::types::DocumentKind::Invoice,
            Self::Bill => crate::finance::commercial::documents::types::DocumentKind::Bill,
        }
    }
}

/// What an occurrence emits: a draft document, or a draft plus a bound
/// approval intent for its issue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GenerationMode {
    Draft,
    ApprovalIntent,
}

impl GenerationMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Draft => "DRAFT",
            Self::ApprovalIntent => "APPROVAL_INTENT",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "DRAFT" => Some(Self::Draft),
            "APPROVAL_INTENT" => Some(Self::ApprovalIntent),
            _ => None,
        }
    }
}

/// Calendar-aligned period cadence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Frequency {
    Monthly,
    Quarterly,
    Annual,
}

impl Frequency {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Monthly => "MONTHLY",
            Self::Quarterly => "QUARTERLY",
            Self::Annual => "ANNUAL",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "MONTHLY" => Some(Self::Monthly),
            "QUARTERLY" => Some(Self::Quarterly),
            "ANNUAL" => Some(Self::Annual),
            _ => None,
        }
    }

    /// Months per period.
    pub fn months(&self) -> u32 {
        match self {
            Self::Monthly => 1,
            Self::Quarterly => 3,
            Self::Annual => 12,
        }
    }

    /// The calendar boundary containing `date` for this cadence —
    /// periods are calendar-aligned: MONTHLY → month start, QUARTERLY →
    /// quarter start, ANNUAL → year start.
    pub fn boundary_containing(&self, date: NaiveDate) -> NaiveDate {
        use chrono::Datelike;
        match self {
            Self::Monthly => {
                NaiveDate::from_ymd_opt(date.year(), date.month(), 1).expect("month start")
            }
            Self::Quarterly => {
                let q_start = 1 + 3 * ((date.month() - 1) / 3);
                NaiveDate::from_ymd_opt(date.year(), q_start, 1).expect("quarter start")
            }
            Self::Annual => NaiveDate::from_ymd_opt(date.year(), 1, 1).expect("year start"),
        }
    }

    /// Advance a boundary by `n` periods (calendar arithmetic — a
    /// boundary is always a 1st-of-month so `Months` is exact).
    pub fn advance(&self, boundary: NaiveDate, n: u32) -> NaiveDate {
        boundary + chrono::Months::new(self.months() * n)
    }

    /// The period `[start, end)` whose start is `boundary`.
    pub fn period(&self, boundary: NaiveDate) -> (NaiveDate, NaiveDate) {
        (boundary, self.advance(boundary, 1))
    }
}

/// Renewal behaviour at the end of a fixed term (`cycles_total`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenewalKind {
    /// Term end is final — the template completes.
    None,
    /// The term extends by `renewal_cycles` automatically (bounded by
    /// `max_renewals`).
    Auto,
    /// Term end blocks generation and opens a required renewal
    /// WorkItem — a human renews via `projects.recurring.renew`.
    Manual,
}

impl RenewalKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::None => "NONE",
            Self::Auto => "AUTO",
            Self::Manual => "MANUAL",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "NONE" => Some(Self::None),
            "AUTO" => Some(Self::Auto),
            "MANUAL" => Some(Self::Manual),
            _ => None,
        }
    }
}

/// Cancellation effective-time rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CancelEffective {
    /// No further occurrences generate — the open period does not bill.
    Immediate,
    /// Occurrences generate through the end of the current open period;
    /// `end_date` is set to that period's end boundary.
    PeriodEnd,
}

impl CancelEffective {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Immediate => "IMMEDIATE",
            Self::PeriodEnd => "PERIOD_END",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "IMMEDIATE" => Some(Self::Immediate),
            "PERIOD_END" => Some(Self::PeriodEnd),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecurTemplateLifecycle {
    Active,
    /// Suspended: scans still materialize PENDING occurrences but
    /// generation refuses until resumed.
    Suspended,
    /// Terminal: schedule finished (fixed term, all cycles generated).
    Completed,
    /// Terminal: cancelled (IMMEDIATE) or its PERIOD_END ran out.
    Cancelled,
}

impl RecurTemplateLifecycle {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Active => "ACTIVE",
            Self::Suspended => "SUSPENDED",
            Self::Completed => "COMPLETED",
            Self::Cancelled => "CANCELLED",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "ACTIVE" => Some(Self::Active),
            "SUSPENDED" => Some(Self::Suspended),
            "COMPLETED" => Some(Self::Completed),
            "CANCELLED" => Some(Self::Cancelled),
            _ => None,
        }
    }
    pub fn is_terminal(&self) -> bool {
        matches!(self, Self::Completed | Self::Cancelled)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OccurrenceState {
    /// Materialized by a scan, not yet generated — the missed-
    /// occurrence visibility state.
    Pending,
    /// Draft (and approval intent, when configured) emitted.
    Generated,
    /// Explicitly skipped (e.g. blocked boundary) — repairable via
    /// `projects.recurring.repair`.
    Skipped,
    /// Generation failed with a recorded reason — repairable.
    Failed,
}

impl OccurrenceState {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Pending => "PENDING",
            Self::Generated => "GENERATED",
            Self::Skipped => "SKIPPED",
            Self::Failed => "FAILED",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "PENDING" => Some(Self::Pending),
            "GENERATED" => Some(Self::Generated),
            "SKIPPED" => Some(Self::Skipped),
            "FAILED" => Some(Self::Failed),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecurEventKind {
    Created,
    VersionAdded,
    Activated,
    Suspended,
    Resumed,
    Cancelled,
    Completed,
    Renewed,
    OccurrenceMaterialized,
    OccurrenceGenerated,
    OccurrenceFailed,
    OccurrenceRepaired,
    RenewalBlocked,
}

impl RecurEventKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Created => "CREATED",
            Self::VersionAdded => "VERSION_ADDED",
            Self::Activated => "ACTIVATED",
            Self::Suspended => "SUSPENDED",
            Self::Resumed => "RESUMED",
            Self::Cancelled => "CANCELLED",
            Self::Completed => "COMPLETED",
            Self::Renewed => "RENEWED",
            Self::OccurrenceMaterialized => "OCCURRENCE_MATERIALIZED",
            Self::OccurrenceGenerated => "OCCURRENCE_GENERATED",
            Self::OccurrenceFailed => "OCCURRENCE_FAILED",
            Self::OccurrenceRepaired => "OCCURRENCE_REPAIRED",
            Self::RenewalBlocked => "RENEWAL_BLOCKED",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "CREATED" => Some(Self::Created),
            "VERSION_ADDED" => Some(Self::VersionAdded),
            "ACTIVATED" => Some(Self::Activated),
            "SUSPENDED" => Some(Self::Suspended),
            "RESUMED" => Some(Self::Resumed),
            "CANCELLED" => Some(Self::Cancelled),
            "COMPLETED" => Some(Self::Completed),
            "RENEWED" => Some(Self::Renewed),
            "OCCURRENCE_MATERIALIZED" => Some(Self::OccurrenceMaterialized),
            "OCCURRENCE_GENERATED" => Some(Self::OccurrenceGenerated),
            "OCCURRENCE_FAILED" => Some(Self::OccurrenceFailed),
            "OCCURRENCE_REPAIRED" => Some(Self::OccurrenceRepaired),
            "RENEWAL_BLOCKED" => Some(Self::RenewalBlocked),
            _ => None,
        }
    }
}

// ---------------------------------------------------------------------------
// WIP — gated specialist functions (never "billable = revenue")
// ---------------------------------------------------------------------------

/// The bounded v1 WIP method: work-in-progress is valued at recorded
/// cost (approved cost entries + priced billable time) minus amounts
/// already billed — no revenue uplift ever.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WipMethod {
    AtCost,
}

impl WipMethod {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::AtCost => "AT_COST",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "AT_COST" => Some(Self::AtCost),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WipEvaluationKind {
    /// A computed valuation under a policy version — labeled, not posted.
    Evaluation,
    /// Marks an evaluation recognized under a bound approval — a label
    /// change, never a journal.
    Recognition,
}

impl WipEvaluationKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Evaluation => "EVALUATION",
            Self::Recognition => "RECOGNITION",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "EVALUATION" => Some(Self::Evaluation),
            "RECOGNITION" => Some(Self::Recognition),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PolicyLifecycle {
    Active,
    Retired,
}

impl PolicyLifecycle {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Active => "ACTIVE",
            Self::Retired => "RETIRED",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "ACTIVE" => Some(Self::Active),
            "RETIRED" => Some(Self::Retired),
            _ => None,
        }
    }
}

// ---------------------------------------------------------------------------
// Allocation drivers — bounded FIXED_WEIGHTS distribution
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AllocationDriverKind {
    /// Explicit weights summing to exactly 1 — deterministic split, the
    /// remainder lands on the last target.
    FixedWeights,
}

impl AllocationDriverKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::FixedWeights => "FIXED_WEIGHTS",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "FIXED_WEIGHTS" => Some(Self::FixedWeights),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DriverLifecycle {
    Active,
    Retired,
}

impl DriverLifecycle {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Active => "ACTIVE",
            Self::Retired => "RETIRED",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "ACTIVE" => Some(Self::Active),
            "RETIRED" => Some(Self::Retired),
            _ => None,
        }
    }
}

// ---------------------------------------------------------------------------
// Row mirrors
// ---------------------------------------------------------------------------

/// `proj_projects`.
#[derive(Debug, Clone)]
pub struct Project {
    pub project_id: Uuid,
    pub entity_id: Uuid,
    pub book_id: Option<Uuid>,
    pub code: String,
    pub name: String,
    pub customer_party_id: Option<Uuid>,
    pub cost_center_id: Option<Uuid>,
    pub dimension_set_id: Option<Uuid>,
    pub default_rate_profile_id: Option<Uuid>,
    pub currency: String,
    pub start_date: Option<AccountingDate>,
    pub end_date: Option<AccountingDate>,
    pub lifecycle: ProjectLifecycle,
    pub privacy: ProjectPrivacy,
    pub event_seq: i64,
    pub created_command_id: Uuid,
    pub created_at: Option<DateTime<Utc>>,
    pub updated_at: Option<DateTime<Utc>>,
    pub row_version: i64,
}

/// `proj_cost_centers`.
#[derive(Debug, Clone)]
pub struct CostCenter {
    pub cost_center_id: Uuid,
    pub entity_id: Uuid,
    pub code: String,
    pub name: String,
    pub manager_id: Option<Uuid>,
    pub lifecycle: CostCenterLifecycle,
    pub created_command_id: Uuid,
    pub created_at: Option<DateTime<Utc>>,
    pub row_version: i64,
}

/// `proj_budgets` — the project budget authority. `remaining` is
/// derived (`limit − Σ(pipeline)`), never stored.
#[derive(Debug, Clone)]
pub struct ProjectBudget {
    pub budget_id: Uuid,
    pub entity_id: Uuid,
    pub project_id: Uuid,
    pub name: String,
    pub currency: String,
    pub enforcement: BudgetEnforcement,
    pub period_start: AccountingDate,
    pub period_end: AccountingDate,
    pub limit_amount: Decimal,
    pub reserved: Decimal,
    pub committed: Decimal,
    pub accrued: Decimal,
    pub invoiced: Decimal,
    pub paid: Decimal,
    pub released: Decimal,
    pub lifecycle: BudgetLifecycle,
    pub event_seq: i64,
    pub created_command_id: Uuid,
    pub created_at: Option<DateTime<Utc>>,
    pub updated_at: Option<DateTime<Utc>>,
    pub row_version: i64,
}

impl ProjectBudget {
    /// Headroom = limit − Σ(in-flight stages). Released is a disposal
    /// counter, not a stage — it never subtracts twice.
    pub fn remaining(&self) -> Decimal {
        self.limit_amount
            - (self.reserved + self.committed + self.accrued + self.invoiced + self.paid)
    }

    /// Lifetime-consumed = pipeline + released (each unit counted once).
    pub fn consumed(&self) -> Decimal {
        self.reserved + self.committed + self.accrued + self.invoiced + self.paid + self.released
    }

    /// Forecast — committed plus accrued, still expected to hit.
    pub fn forecast(&self) -> Decimal {
        self.committed + self.accrued
    }
}

/// `proj_budget_events` — one append-only stage transition.
#[derive(Debug, Clone)]
pub struct ProjectBudgetEvent {
    pub event_id: Uuid,
    pub entity_id: Uuid,
    pub budget_id: Uuid,
    pub seq: i64,
    pub kind: BudgetEventKind,
    pub from_stage: Option<BudgetStage>,
    pub to_stage: BudgetStage,
    pub amount: Decimal,
    pub currency: String,
    pub source_kind: String,
    pub source_id: String,
    pub dedupe_key: String,
    pub detail: Option<serde_json::Value>,
    pub command_id: Uuid,
    pub created_at: Option<DateTime<Utc>>,
}

/// `proj_commitments`.
#[derive(Debug, Clone)]
pub struct Commitment {
    pub commitment_id: Uuid,
    pub entity_id: Uuid,
    pub project_id: Uuid,
    pub budget_id: Option<Uuid>,
    pub party_id: Option<Uuid>,
    pub description: String,
    pub currency: String,
    pub amount: Decimal,
    pub committed_amount: Decimal,
    pub consumed_amount: Decimal,
    pub lifecycle: CommitmentLifecycle,
    pub approval_id: Option<Uuid>,
    pub event_seq: i64,
    pub created_command_id: Uuid,
    pub created_at: Option<DateTime<Utc>>,
    pub updated_at: Option<DateTime<Utc>>,
    pub row_version: i64,
}

impl Commitment {
    /// The live COMMITTED hold still outstanding (consume/release drain
    /// `committed_amount`; `consumed_amount` is cumulative accrued).
    pub fn outstanding(&self) -> Decimal {
        self.committed_amount
    }
}

/// `proj_time_entries` — priced columns are NULL until PRICED.
#[derive(Debug, Clone)]
pub struct TimeEntry {
    pub time_entry_id: Uuid,
    pub entity_id: Uuid,
    pub project_id: Uuid,
    pub cost_center_id: Option<Uuid>,
    pub worker_principal_id: Uuid,
    pub worker_kind: String,
    pub rate_key: String,
    pub work_date: AccountingDate,
    pub hours: Decimal,
    pub classification: BillableClassification,
    pub lifecycle: TimeEntryLifecycle,
    pub rate_profile_id: Option<Uuid>,
    pub rate_version_no: Option<i32>,
    pub unit_price: Option<Decimal>,
    pub priced_amount: Option<Decimal>,
    pub priced_at: Option<DateTime<Utc>>,
    pub priced_command_id: Option<Uuid>,
    pub billed_state: BilledState,
    pub billed_ref: Option<String>,
    pub billed_command_id: Option<Uuid>,
    pub memo: Option<String>,
    pub created_command_id: Uuid,
    pub created_at: Option<DateTime<Utc>>,
    pub updated_at: Option<DateTime<Utc>>,
    pub row_version: i64,
}

/// `proj_cost_entries` — cost facts are already money.
#[derive(Debug, Clone)]
pub struct CostEntry {
    pub cost_entry_id: Uuid,
    pub entity_id: Uuid,
    pub project_id: Uuid,
    pub cost_center_id: Option<Uuid>,
    pub supplier_party_id: Option<Uuid>,
    pub entry_date: AccountingDate,
    pub description: String,
    pub currency: String,
    pub amount: Decimal,
    pub classification: BillableClassification,
    pub lifecycle: CostEntryLifecycle,
    pub billed_state: BilledState,
    pub billed_ref: Option<String>,
    pub billed_command_id: Option<Uuid>,
    pub dedupe_key: String,
    pub created_command_id: Uuid,
    pub created_at: Option<DateTime<Utc>>,
    pub row_version: i64,
}

/// `proj_rate_profiles`.
#[derive(Debug, Clone)]
pub struct RateProfile {
    pub rate_profile_id: Uuid,
    pub entity_id: Uuid,
    pub name: String,
    pub currency: String,
    pub lifecycle: PolicyLifecycle,
    pub created_command_id: Uuid,
    pub created_at: Option<DateTime<Utc>>,
    pub row_version: i64,
}

/// `proj_rate_versions` — effective-dated; only APPROVED versions
/// resolve for pricing.
#[derive(Debug, Clone)]
pub struct RateVersion {
    pub rate_version_id: Uuid,
    pub entity_id: Uuid,
    pub rate_profile_id: Uuid,
    pub version_no: i32,
    pub effective_from: AccountingDate,
    pub effective_to: Option<AccountingDate>,
    pub lifecycle: RateVersionLifecycle,
    pub approved_command_id: Option<Uuid>,
    pub approved_by_id: Option<Uuid>,
    pub approved_at: Option<DateTime<Utc>>,
    pub created_command_id: Uuid,
    pub created_at: Option<DateTime<Utc>>,
    pub row_version: i64,
}

/// `proj_rate_version_lines`.
#[derive(Debug, Clone)]
pub struct RateVersionLine {
    pub rate_line_id: Uuid,
    pub rate_version_id: Uuid,
    pub rate_key: String,
    pub unit_price: Decimal,
}

/// `proj_milestones`.
#[derive(Debug, Clone)]
pub struct Milestone {
    pub milestone_id: Uuid,
    pub entity_id: Uuid,
    pub project_id: Uuid,
    pub seq: i32,
    pub name: String,
    pub due_date: Option<AccountingDate>,
    pub amount: Option<Decimal>,
    pub currency: Option<String>,
    pub lifecycle: MilestoneLifecycle,
    pub reached_command_id: Option<Uuid>,
    pub reached_at: Option<DateTime<Utc>>,
    pub created_command_id: Uuid,
    pub created_at: Option<DateTime<Utc>>,
    pub row_version: i64,
}

/// `proj_recur_templates`.
#[derive(Debug, Clone)]
pub struct RecurTemplate {
    pub template_id: Uuid,
    pub entity_id: Uuid,
    pub book_id: Uuid,
    pub project_id: Option<Uuid>,
    pub party_id: Uuid,
    pub code: String,
    pub document_kind: RecurDocumentKind,
    pub generation_mode: GenerationMode,
    pub currency: String,
    pub frequency: Frequency,
    pub start_date: AccountingDate,
    pub end_date: Option<AccountingDate>,
    pub cycles_total: Option<i32>,
    pub renewal: RenewalKind,
    pub renewal_cycles: Option<i32>,
    pub max_renewals: Option<i32>,
    pub renewals_used: i32,
    pub cancel_effective: Option<CancelEffective>,
    pub cancelled_command_id: Option<Uuid>,
    pub cancelled_at: Option<DateTime<Utc>>,
    pub next_period_start: AccountingDate,
    pub generated_count: i32,
    pub lifecycle: RecurTemplateLifecycle,
    pub event_seq: i64,
    pub created_command_id: Uuid,
    pub created_at: Option<DateTime<Utc>>,
    pub updated_at: Option<DateTime<Utc>>,
    pub row_version: i64,
}

impl RecurTemplate {
    /// Occurrence indices this template may still generate: bounded by
    /// `end_date`, `cycles_total × (renewals_used + 1)`, and lifecycle.
    pub fn occurrences_allowed(&self) -> Option<i32> {
        self.cycles_total.map(|c| c * (self.renewals_used + 1))
    }
}

/// `proj_recur_template_versions` — prospective-only schedule content.
#[derive(Debug, Clone)]
pub struct RecurTemplateVersion {
    pub template_version_id: Uuid,
    pub entity_id: Uuid,
    pub template_id: Uuid,
    pub version_no: i32,
    pub effective_from: AccountingDate,
    pub spec: serde_json::Value,
    pub created_command_id: Uuid,
    pub created_at: Option<DateTime<Utc>>,
    pub row_version: i64,
}

/// `proj_recur_occurrences`.
#[derive(Debug, Clone)]
pub struct RecurOccurrence {
    pub occurrence_id: Uuid,
    pub entity_id: Uuid,
    pub template_id: Uuid,
    pub occurrence_key: String,
    pub period_start: AccountingDate,
    pub period_end: AccountingDate,
    pub occurrence_index: i32,
    pub template_version_no: Option<i32>,
    pub state: OccurrenceState,
    pub draft_header_id: Option<Uuid>,
    pub approval_id: Option<Uuid>,
    pub expected_amount: Option<Decimal>,
    pub currency: Option<String>,
    pub job_id: Option<Uuid>,
    pub failure_reason: Option<String>,
    pub generated_command_id: Option<Uuid>,
    pub generated_at: Option<DateTime<Utc>>,
    pub created_command_id: Uuid,
    pub created_at: Option<DateTime<Utc>>,
    pub updated_at: Option<DateTime<Utc>>,
    pub row_version: i64,
}

/// `proj_recur_usage`.
#[derive(Debug, Clone)]
pub struct RecurUsage {
    pub usage_id: Uuid,
    pub entity_id: Uuid,
    pub template_id: Uuid,
    pub period_key: String,
    pub usage_key: String,
    pub quantity: Decimal,
    pub uom_code: Option<String>,
    pub memo: Option<String>,
    pub created_command_id: Uuid,
}

/// `proj_wip_policies`.
#[derive(Debug, Clone)]
pub struct WipPolicy {
    pub policy_id: Uuid,
    pub entity_id: Uuid,
    pub code: String,
    pub name: String,
    pub version_no: i32,
    pub method: WipMethod,
    pub lifecycle: PolicyLifecycle,
    pub created_command_id: Uuid,
    pub created_at: Option<DateTime<Utc>>,
    pub row_version: i64,
}

/// `proj_wip_evaluations`.
#[derive(Debug, Clone)]
pub struct WipEvaluation {
    pub evaluation_id: Uuid,
    pub entity_id: Uuid,
    pub policy_id: Uuid,
    pub policy_version_no: i32,
    pub project_id: Uuid,
    pub kind: WipEvaluationKind,
    pub as_of: AccountingDate,
    pub currency: String,
    pub cost_total: Decimal,
    pub billed_total: Decimal,
    pub wip_amount: Decimal,
    pub recognizes_evaluation_id: Option<Uuid>,
    pub approval_id: Option<Uuid>,
    pub created_command_id: Uuid,
    pub created_at: Option<DateTime<Utc>>,
}

/// `proj_allocation_drivers`.
#[derive(Debug, Clone)]
pub struct AllocationDriver {
    pub driver_id: Uuid,
    pub entity_id: Uuid,
    pub code: String,
    pub name: String,
    pub kind: AllocationDriverKind,
    pub spec: serde_json::Value,
    pub lifecycle: DriverLifecycle,
    pub created_command_id: Uuid,
    pub created_at: Option<DateTime<Utc>>,
    pub row_version: i64,
}

/// `proj_allocations` + `proj_allocation_lines`.
#[derive(Debug, Clone)]
pub struct Allocation {
    pub allocation_id: Uuid,
    pub entity_id: Uuid,
    pub driver_id: Uuid,
    pub driver_version: i64,
    pub pool_amount: Decimal,
    pub currency: String,
    pub source_ref: String,
    pub as_of: AccountingDate,
    pub created_command_id: Uuid,
    pub created_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone)]
pub struct AllocationLine {
    pub allocation_line_id: Uuid,
    pub allocation_id: Uuid,
    pub seq: i32,
    pub project_id: Option<Uuid>,
    pub cost_center_id: Option<Uuid>,
    pub weight: Decimal,
    pub amount: Decimal,
}

// ---------------------------------------------------------------------------
// Specs (command payloads as Rust structs — never serde-bound)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct CostCenterCreateSpec {
    pub code: String,
    pub name: String,
    pub manager_id: Option<Uuid>,
}

#[derive(Debug, Clone)]
pub struct ProjectCreateSpec {
    pub code: String,
    pub name: String,
    pub book_id: Option<Uuid>,
    pub customer_party_id: Option<Uuid>,
    pub cost_center_id: Option<Uuid>,
    pub default_rate_profile_id: Option<Uuid>,
    pub currency: String,
    pub start_date: Option<AccountingDate>,
    pub end_date: Option<AccountingDate>,
    pub privacy: String,
}

#[derive(Debug, Clone)]
pub struct ProjectTransitionSpec {
    pub project_id: Uuid,
    pub transition: String,
    pub expected_version: i64,
}

#[derive(Debug, Clone)]
pub struct BudgetCreateSpec {
    pub project_id: Uuid,
    pub name: String,
    pub currency: String,
    pub enforcement: String,
    pub period_start: AccountingDate,
    pub period_end: AccountingDate,
    pub limit_amount: Decimal,
}

/// `projects.budget.close` — ACTIVE → CLOSED.
#[derive(Debug, Clone)]
pub struct BudgetTransitionSpec {
    pub budget_id: Uuid,
    pub expected_version: i64,
}

#[derive(Debug, Clone)]
pub struct CommitmentCreateSpec {
    pub project_id: Uuid,
    pub budget_id: Option<Uuid>,
    /// When the commitment is the execution of a bound approval.
    pub approval_id: Option<Uuid>,
    pub party_id: Option<Uuid>,
    pub description: String,
    pub currency: String,
    pub amount: Decimal,
}

#[derive(Debug, Clone)]
pub struct CommitmentTransitionSpec {
    pub commitment_id: Uuid,
    pub expected_version: i64,
}

#[derive(Debug, Clone)]
pub struct CommitmentConsumeSpec {
    pub commitment_id: Uuid,
    pub amount: Decimal,
    pub expected_version: i64,
}

#[derive(Debug, Clone)]
pub struct CommitmentReleaseSpec {
    pub commitment_id: Uuid,
    /// `None` releases the whole outstanding hold.
    pub amount: Option<Decimal>,
    pub expected_version: i64,
}

#[derive(Debug, Clone)]
pub struct TimeEntryCreateSpec {
    pub project_id: Uuid,
    pub cost_center_id: Option<Uuid>,
    pub worker_principal_id: Uuid,
    pub worker_kind: String,
    pub rate_key: String,
    pub work_date: AccountingDate,
    pub hours: Decimal,
    pub classification: String,
    pub memo: Option<String>,
}

#[derive(Debug, Clone)]
pub struct TimeEntryTransitionSpec {
    pub time_entry_id: Uuid,
    pub transition: String,
    pub expected_version: i64,
}

#[derive(Debug, Clone)]
pub struct TimeEntryPriceSpec {
    pub time_entry_id: Uuid,
    /// `None` resolves the project's default rate profile.
    pub rate_profile_id: Option<Uuid>,
    pub expected_version: i64,
}

#[derive(Debug, Clone)]
pub struct CostEntryCreateSpec {
    pub project_id: Uuid,
    pub cost_center_id: Option<Uuid>,
    pub supplier_party_id: Option<Uuid>,
    pub entry_date: AccountingDate,
    pub description: String,
    pub currency: String,
    pub amount: Decimal,
    pub classification: String,
    pub dedupe_key: String,
}

/// `projects.cost.transition` — RECORDED → APPROVED | CANCELLED.
#[derive(Debug, Clone)]
pub struct CostEntryTransitionSpec {
    pub cost_entry_id: Uuid,
    pub transition: String,
    pub expected_version: i64,
}

#[derive(Debug, Clone)]
pub struct EntryBillingSpec {
    /// "TIME_ENTRY" | "COST_ENTRY".
    pub entry_kind: String,
    pub entry_id: Uuid,
    /// The downstream billing document reference — deduped.
    pub billed_ref: String,
}

#[derive(Debug, Clone)]
pub struct RateProfileCreateSpec {
    pub name: String,
    pub currency: String,
}

#[derive(Debug, Clone)]
pub struct RateLineSpec {
    pub rate_key: String,
    pub unit_price: Decimal,
}

#[derive(Debug, Clone)]
pub struct RateVersionCreateSpec {
    pub rate_profile_id: Uuid,
    pub effective_from: AccountingDate,
    pub effective_to: Option<AccountingDate>,
    pub lines: Vec<RateLineSpec>,
}

#[derive(Debug, Clone)]
pub struct RateVersionTransitionSpec {
    pub rate_version_id: Uuid,
    /// "APPROVE" | "RETIRE".
    pub transition: String,
    pub expected_version: i64,
}

#[derive(Debug, Clone)]
pub struct MilestoneCreateSpec {
    pub project_id: Uuid,
    pub seq: i32,
    pub name: String,
    pub due_date: Option<AccountingDate>,
    pub amount: Option<Decimal>,
    pub currency: Option<String>,
}

#[derive(Debug, Clone)]
pub struct MilestoneTransitionSpec {
    pub milestone_id: Uuid,
    /// "REACH" | "CANCEL".
    pub transition: String,
    pub expected_version: i64,
}

#[derive(Debug, Clone)]
pub struct TemplateCreateSpec {
    pub code: String,
    pub book_id: Uuid,
    pub project_id: Option<Uuid>,
    pub party_id: Uuid,
    pub document_kind: String,
    pub generation_mode: String,
    pub currency: String,
    pub frequency: String,
    pub start_date: AccountingDate,
    pub end_date: Option<AccountingDate>,
    pub cycles_total: Option<i32>,
    pub renewal: String,
    pub renewal_cycles: Option<i32>,
    pub max_renewals: Option<i32>,
    /// Version-1 content spec (see [`recurring`] for the shape).
    pub spec: serde_json::Value,
}

#[derive(Debug, Clone)]
pub struct TemplateVersionSpec {
    pub template_id: Uuid,
    /// Prospective boundary: the new version prices occurrences whose
    /// period_start is on/after this date.
    pub effective_from: AccountingDate,
    pub spec: serde_json::Value,
}

#[derive(Debug, Clone)]
pub struct TemplateTransitionSpec {
    pub template_id: Uuid,
    /// "SUSPEND" | "RESUME".
    pub transition: String,
    pub expected_version: i64,
}

#[derive(Debug, Clone)]
pub struct TemplateCancelSpec {
    pub template_id: Uuid,
    /// "IMMEDIATE" | "PERIOD_END".
    pub effective: String,
    /// The cancellation date — the PERIOD_END rule ends generation at
    /// the end of the period containing this date.
    pub as_of: AccountingDate,
    pub expected_version: i64,
}

#[derive(Debug, Clone)]
pub struct TemplateRenewSpec {
    pub template_id: Uuid,
    pub expected_version: i64,
}

#[derive(Debug, Clone)]
pub struct RecurringScanSpec {
    /// `None` scans every active template in scope.
    pub template_id: Option<Uuid>,
    /// Materialize periods whose start is <= this date.
    pub as_of: AccountingDate,
    /// Also enqueue generation jobs for newly-materialized occurrences.
    pub enqueue: bool,
}

#[derive(Debug, Clone)]
pub struct OccurrenceGenerateSpec {
    pub template_id: Uuid,
    /// `None` generates every PENDING/FAILED occurrence due now.
    pub occurrence_key: Option<String>,
}

#[derive(Debug, Clone)]
pub struct OccurrenceRepairSpec {
    pub template_id: Uuid,
    pub occurrence_key: String,
}

#[derive(Debug, Clone)]
pub struct UsageRecordSpec {
    pub template_id: Uuid,
    pub period_key: String,
    pub usage_key: String,
    pub quantity: Decimal,
    pub uom_code: Option<String>,
    pub memo: Option<String>,
}

#[derive(Debug, Clone)]
pub struct WipPolicyCreateSpec {
    pub code: String,
    pub name: String,
    /// "AT_COST" — the only method v1 recognizes.
    pub method: String,
}

#[derive(Debug, Clone)]
pub struct WipEvaluateSpec {
    pub project_id: Uuid,
    pub policy_id: Uuid,
    pub as_of: AccountingDate,
}

#[derive(Debug, Clone)]
pub struct WipRecognizeSpec {
    pub project_id: Uuid,
    pub policy_id: Uuid,
    pub as_of: AccountingDate,
    /// Bound approval for `projects.wip.recognize` over this material.
    pub approval_id: Uuid,
}

#[derive(Debug, Clone)]
pub struct DriverCreateSpec {
    pub code: String,
    pub name: String,
    /// `{"targets":[{"project_id"|"cost_center_id": uuid, "weight": "0.5"}]}`.
    pub spec: serde_json::Value,
}

#[derive(Debug, Clone)]
pub struct AllocationRunSpec {
    pub driver_id: Uuid,
    pub pool_amount: Decimal,
    pub currency: String,
    pub source_ref: String,
    pub as_of: AccountingDate,
}

/// Budget stage hooks for downstream lanes (bill/settlement links).
#[derive(Debug, Clone)]
pub struct BudgetHookSpec {
    pub budget_id: Uuid,
    pub commitment_id: Option<Uuid>,
    pub amount: Decimal,
    /// "INVOICE_REF" | "SETTLEMENT_REF" link key.
    pub ref_kind: String,
    pub ref_id: String,
}
