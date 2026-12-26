//! Expenses types — row carriers, lifecycle enums, and command specs.
//! Mirrors `payables::types`: money travels as `Decimal` rendered through
//! `render::format_money`; no serde derives on stored rows (the container
//! test-crate intentionally lacks `serde`).

use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use uuid::Uuid;

use crate::finance::commercial::documents::types::SupplierInvoice;
use crate::finance::context::AccountingDate;
use crate::finance::quick_entry::PurchaseFacts;

// ---------------------------------------------------------------------------
// Enums (VARCHAR vocabularies — CHECK constraints carry the same lists)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClaimLifecycle {
    Draft,
    Submitted,
    Approved,
    Rejected,
    Posted,
    Voided,
    Cancelled,
    /// Confirmed duplicate — terminal, never posts.
    Duplicate,
}

impl ClaimLifecycle {
    pub fn as_str(&self) -> &'static str {
        match self {
            ClaimLifecycle::Draft => "DRAFT",
            ClaimLifecycle::Submitted => "SUBMITTED",
            ClaimLifecycle::Approved => "APPROVED",
            ClaimLifecycle::Rejected => "REJECTED",
            ClaimLifecycle::Posted => "POSTED",
            ClaimLifecycle::Voided => "VOIDED",
            ClaimLifecycle::Cancelled => "CANCELLED",
            ClaimLifecycle::Duplicate => "DUPLICATE",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "DRAFT" => Some(Self::Draft),
            "SUBMITTED" => Some(Self::Submitted),
            "APPROVED" => Some(Self::Approved),
            "REJECTED" => Some(Self::Rejected),
            "POSTED" => Some(Self::Posted),
            "VOIDED" => Some(Self::Voided),
            "CANCELLED" => Some(Self::Cancelled),
            "DUPLICATE" => Some(Self::Duplicate),
            _ => None,
        }
    }
}

/// Who actually paid the merchant for a line — the personal/company-paid
/// distinction that decides which payable the line lands on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaidBy {
    /// Employee paid out of pocket — reimbursable to the employee.
    Personal,
    /// Corporate card settled the merchant — clears through the
    /// corporate-card payable, never reimburses the employee.
    CompanyCard,
}

impl PaidBy {
    pub fn as_str(&self) -> &'static str {
        match self {
            PaidBy::Personal => "PERSONAL",
            PaidBy::CompanyCard => "COMPANY_CARD",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "PERSONAL" => Some(Self::Personal),
            "COMPANY_CARD" => Some(Self::CompanyCard),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DuplicateState {
    None,
    Suspect,
    Overridden,
    Confirmed,
}

impl DuplicateState {
    pub fn as_str(&self) -> &'static str {
        match self {
            DuplicateState::None => "NONE",
            DuplicateState::Suspect => "SUSPECT",
            DuplicateState::Overridden => "OVERRIDDEN",
            DuplicateState::Confirmed => "CONFIRMED",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "NONE" => Some(Self::None),
            "SUSPECT" => Some(Self::Suspect),
            "OVERRIDDEN" => Some(Self::Overridden),
            "CONFIRMED" => Some(Self::Confirmed),
            _ => None,
        }
    }
}

/// Converged reimbursement axis — derived from the employee payable's
/// allocated total by `expenses.claim.sync`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReimbursementState {
    None,
    Partial,
    Full,
}

impl ReimbursementState {
    pub fn as_str(&self) -> &'static str {
        match self {
            ReimbursementState::None => "NONE",
            ReimbursementState::Partial => "PARTIAL",
            ReimbursementState::Full => "FULL",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "NONE" => Some(Self::None),
            "PARTIAL" => Some(Self::Partial),
            "FULL" => Some(Self::Full),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClearingState {
    Outstanding,
    Cleared,
    /// The claim was voided — the card payable absorbed as VOID_ABSORB.
    Absorbed,
}

impl ClearingState {
    pub fn as_str(&self) -> &'static str {
        match self {
            ClearingState::Outstanding => "OUTSTANDING",
            ClearingState::Cleared => "CLEARED",
            ClearingState::Absorbed => "ABSORBED",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "OUTSTANDING" => Some(Self::Outstanding),
            "CLEARED" => Some(Self::Cleared),
            "ABSORBED" => Some(Self::Absorbed),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProfileStatus {
    Draft,
    Active,
    Retired,
}

impl ProfileStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            ProfileStatus::Draft => "DRAFT",
            ProfileStatus::Active => "ACTIVE",
            ProfileStatus::Retired => "RETIRED",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "DRAFT" => Some(Self::Draft),
            "ACTIVE" => Some(Self::Active),
            "RETIRED" => Some(Self::Retired),
            _ => None,
        }
    }
}

/// The rate kinds the profile configuration supports — computed-amount
/// categories whose unit rate must come from approved configuration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RateKind {
    /// Distance × rate (km or mile — the unit is declared on the row).
    Mileage,
    /// Days × daily allowance.
    PerDiem,
}

impl RateKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            RateKind::Mileage => "MILEAGE",
            RateKind::PerDiem => "PER_DIEM",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "MILEAGE" => Some(Self::Mileage),
            "PER_DIEM" => Some(Self::PerDiem),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClaimEventKind {
    Registered,
    DuplicateFlagged,
    DuplicateResolved,
    PolicyDenied,
    Submitted,
    Approved,
    Rejected,
    Posted,
    Voided,
    Cancelled,
    ReimbursementSynced,
    CardCleared,
}

impl ClaimEventKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            ClaimEventKind::Registered => "REGISTERED",
            ClaimEventKind::DuplicateFlagged => "DUPLICATE_FLAGGED",
            ClaimEventKind::DuplicateResolved => "DUPLICATE_RESOLVED",
            ClaimEventKind::PolicyDenied => "POLICY_DENIED",
            ClaimEventKind::Submitted => "SUBMITTED",
            ClaimEventKind::Approved => "APPROVED",
            ClaimEventKind::Rejected => "REJECTED",
            ClaimEventKind::Posted => "POSTED",
            ClaimEventKind::Voided => "VOIDED",
            ClaimEventKind::Cancelled => "CANCELLED",
            ClaimEventKind::ReimbursementSynced => "REIMBURSEMENT_SYNCED",
            ClaimEventKind::CardCleared => "CARD_CLEARED",
        }
    }
}

// ---------------------------------------------------------------------------
// Row carriers
// ---------------------------------------------------------------------------

/// `expense_claims` — the report aggregate.
#[derive(Debug, Clone)]
pub struct ExpenseClaim {
    pub claim_id: Uuid,
    pub entity_id: Uuid,
    /// The employee (a `PAYEE`-roled party) the personal-paid lines
    /// reimburse.
    pub employee_party_id: Uuid,
    pub book_id: Uuid,
    pub claim_reference: String,
    pub claim_ref_norm: String,
    /// Slot in the (employee, claim_ref_norm) group — 0 is the anchor.
    pub ref_serial: i32,
    pub report_date: AccountingDate,
    pub received_channel: String,
    pub currency: String,
    /// The corporate-card program party the company-paid lines issue to —
    /// required whenever a `COMPANY_CARD` line exists.
    pub card_party_id: Option<Uuid>,
    /// Employee payee pin — beneficiary detail revision at registration.
    pub beneficiary_id: Option<Uuid>,
    pub beneficiary_revision: Option<i64>,
    pub memo: Option<String>,
    // Frozen totals at registration.
    pub line_count: i32,
    pub personal_total: Decimal,
    pub card_total: Decimal,
    pub mileage_total: Decimal,
    // The P10 policy decision recorded at submit.
    pub policy_set_name: Option<String>,
    pub policy_decision_id: Option<Uuid>,
    pub policy_outcome: Option<String>,
    pub policy_revision: Option<String>,
    pub lifecycle: ClaimLifecycle,
    pub duplicate_state: DuplicateState,
    pub duplicate_work_item_id: Option<Uuid>,
    pub duplicate_of_claim_id: Option<Uuid>,
    /// The bound P10 approval for `expenses.claim.post`.
    pub approval_id: Option<Uuid>,
    pub planned_accounting_date: Option<AccountingDate>,
    pub request_nonce: i64,
    // Submit stamps — the drafts the approval binds (write-once).
    pub employee_header_id: Option<Uuid>,
    pub card_header_id: Option<Uuid>,
    // Post stamps — write-once.
    pub employee_document_number: Option<String>,
    pub card_document_number: Option<String>,
    pub employee_journal_id: Option<Uuid>,
    pub card_journal_id: Option<Uuid>,
    /// The reimbursable payable — `ap_open_items` owed to the employee.
    pub employee_open_item_id: Option<Uuid>,
    /// The corporate-card payable — `ap_open_items` owed to the card
    /// program party (clears through `expense_card_clearings`).
    pub card_open_item_id: Option<Uuid>,
    // Converged reimbursement axis (via `expenses.claim.sync`).
    pub reimbursed_total: Decimal,
    pub reimbursement_state: ReimbursementState,
    pub reimbursed_at: Option<DateTime<Utc>>,
    pub event_seq: i64,
    pub created_command_id: Uuid,
    pub created_at: Option<DateTime<Utc>>,
    pub row_version: i64,
}

/// `expense_claim_lines` — one expense line.
#[derive(Debug, Clone)]
pub struct ClaimLine {
    pub line_id: Uuid,
    pub entity_id: Uuid,
    pub claim_id: Uuid,
    pub ordinal: i32,
    pub description: String,
    pub expense_date: AccountingDate,
    /// Caller-declared spend category token (no fabricated taxonomy).
    pub category: String,
    pub paid_by: PaidBy,
    /// Gross amount on the receipt — NUMERIC(28,4) rendered money.
    pub amount: Decimal,
    /// The measured quantity for computed categories (km / days).
    pub quantity: Option<Decimal>,
    /// The configured rate applied to compute `amount`, when the line is
    /// rate-derived (mileage/per-diem) — `expense_policy_rates.rate_id`.
    pub rate_id: Option<Uuid>,
    /// Explicit GL account for the expense side; NULL falls back to the
    /// book's `EXPENSE_DEFAULT` role at issue.
    pub account_id: Option<Uuid>,
    /// Optional tax code passed through to the issued document line.
    pub tax_code: Option<String>,
    /// What was bought and a person's answer on its credit, as a bill line
    /// states them.
    pub purchase: PurchaseFacts,
    /// The invoice of whoever supplied it, which its tax is claimed on.
    pub supplier_invoice: Option<SupplierInvoice>,
    pub row_version: i64,
}

/// `expense_claim_receipts` — a media-linked receipt attached to a claim
/// (claim-level when `line_id` is NULL).
#[derive(Debug, Clone)]
pub struct ClaimReceipt {
    pub receipt_id: Uuid,
    pub entity_id: Uuid,
    pub claim_id: Uuid,
    pub line_id: Option<Uuid>,
    /// The P09 evidence object for the media-backed receipt, when stored.
    pub evidence_id: Option<Uuid>,
    /// The vault media object the bytes live under, when uploaded.
    pub media_object_id: Option<Uuid>,
    /// Content identity for cross-claim duplicate detection.
    pub checksum_sha256: Option<String>,
    /// Vendor receipt/invoice number — duplicate detection axis.
    pub receipt_number: Option<String>,
    pub issued_date: Option<AccountingDate>,
    pub amount: Option<Decimal>,
    pub created_at: Option<DateTime<Utc>>,
}

/// `expense_policy_profiles` — a versioned effective-dated rate config.
#[derive(Debug, Clone)]
pub struct PolicyProfile {
    pub profile_id: Uuid,
    pub entity_id: Uuid,
    pub name: String,
    pub revision: i32,
    pub status: ProfileStatus,
    pub description: Option<String>,
    pub activated_at: Option<DateTime<Utc>>,
    pub created_command_id: Uuid,
    pub created_at: Option<DateTime<Utc>>,
    pub row_version: i64,
}

/// `expense_policy_rates` — one configured rate inside a profile.
#[derive(Debug, Clone)]
pub struct PolicyRate {
    pub rate_id: Uuid,
    pub entity_id: Uuid,
    pub profile_id: Uuid,
    pub rate_kind: RateKind,
    /// `None` applies to every line of the kind; a value scopes the rate
    /// to one category.
    pub category: Option<String>,
    pub currency: String,
    /// Per-unit amount — NUMERIC(28,4).
    pub rate: Decimal,
    /// The declared unit (`KM`, `MILE`, `DAY`) — carried, not inferred.
    pub unit: String,
    pub effective_from: AccountingDate,
    pub effective_to: Option<AccountingDate>,
    pub row_version: i64,
}

/// `expense_card_clearings` — the corporate-card clearing record binding
/// a claim's card-paid total to the card-program payable.
#[derive(Debug, Clone)]
pub struct CardClearing {
    pub clearing_id: Uuid,
    pub entity_id: Uuid,
    pub claim_id: Uuid,
    pub card_party_id: Uuid,
    pub card_header_id: Uuid,
    pub card_open_item_id: Uuid,
    pub card_journal_id: Uuid,
    pub amount: Decimal,
    pub currency: String,
    pub state: ClearingState,
    /// The allocation's payment id the clear converged on, when known.
    pub cleared_payment_id: Option<Uuid>,
    pub cleared_command_id: Option<Uuid>,
    pub cleared_at: Option<DateTime<Utc>>,
    pub created_command_id: Uuid,
    pub created_at: Option<DateTime<Utc>>,
    pub row_version: i64,
}

// ---------------------------------------------------------------------------
// Command specs
// ---------------------------------------------------------------------------

/// One expense line at registration. `amount` may be omitted only when
/// `rate_kind` is set — the amount is then `quantity × effective rate`
/// from the entity's active policy profile.
#[derive(Debug, Clone)]
pub struct ClaimLineSpec {
    pub description: String,
    pub expense_date: AccountingDate,
    pub category: String,
    pub paid_by: PaidBy,
    /// Declared gross. Required for non-rated lines; for rated lines it
    /// must equal the computed amount when provided.
    pub amount: Option<String>,
    /// Measured quantity (km, days) — required for rated lines.
    pub quantity: Option<String>,
    /// `Some` marks the line rate-computed (`MILEAGE`/`PER_DIEM`).
    pub rate_kind: Option<RateKind>,
    pub account_id: Option<Uuid>,
    pub tax_code: Option<String>,
    pub purchase: PurchaseFacts,
    pub supplier_invoice: Option<SupplierInvoice>,
}

/// One line of a claim that is being filled in.
#[derive(Debug, Clone)]
pub struct LinePreviewSpec {
    /// Who is owed the money: the employee, or the card provider.
    pub party_id: Uuid,
    /// The claim's report date, on which its bill issues.
    pub report_date: AccountingDate,
    pub currency: String,
    /// The gross on the receipt.
    pub amount: Decimal,
    pub tax_code: Option<String>,
    pub purchase: PurchaseFacts,
    pub supplier_invoice: Option<SupplierInvoice>,
}

/// A receipt attached at registration — the media link plus the
/// duplicate-detection axes (content checksum, vendor receipt number).
#[derive(Debug, Clone)]
pub struct ClaimReceiptSpec {
    /// 1-based line ordinal this receipt documents (None = claim-level).
    pub line_ordinal: Option<i32>,
    pub evidence_id: Option<Uuid>,
    pub media_object_id: Option<Uuid>,
    pub checksum_sha256: Option<String>,
    pub receipt_number: Option<String>,
    pub issued_date: Option<AccountingDate>,
    pub amount: Option<String>,
}

/// `expenses.claim.register` input.
#[derive(Debug, Clone)]
pub struct RegisterSpec {
    pub employee_party_id: Uuid,
    pub book_id: Uuid,
    /// The employee's own claim reference — the dedupe anchor.
    pub claim_reference: String,
    pub report_date: AccountingDate,
    pub currency: String,
    /// The corporate-card program party — required when any line is
    /// `COMPANY_CARD`-paid.
    pub card_party_id: Option<Uuid>,
    /// The employee's beneficiary detail for the reimbursement payment.
    pub beneficiary_id: Option<Uuid>,
    pub received_channel: String,
    pub memo: Option<String>,
    pub lines: Vec<ClaimLineSpec>,
    pub receipts: Vec<ClaimReceiptSpec>,
}

/// `expenses.claim.submit` input — runs the named P10 policy set over
/// the claim facts and binds the post intent into a P10 approval.
#[derive(Debug, Clone)]
pub struct SubmitSpec {
    pub claim_id: Uuid,
    /// The P10 policy set evaluated over the claim facts.
    pub policy_set_name: String,
    /// The accounting date the post will declare.
    pub accounting_date: AccountingDate,
}

/// `expenses.claim.decide` input — the approver's typed decision.
#[derive(Debug, Clone)]
pub struct DecideSpec {
    pub claim_id: Uuid,
    pub decision: String,
    pub reason: Option<String>,
}

/// `expenses.claim.post` input — issues the bound drafts, materializing
/// the employee payable (and the card payable for company-paid lines).
#[derive(Debug, Clone)]
pub struct PostSpec {
    pub claim_id: Uuid,
    pub book_id: Uuid,
    pub accounting_date: AccountingDate,
    /// The bound draft header's `row_version` pinned at submit — the
    /// digest material the approval was bound over. Any draft edit
    /// between submit and post stalls the post.
    pub expected_version: i64,
}

/// `expenses.claim.cancel` input — pre/post-submit withdrawal.
#[derive(Debug, Clone)]
pub struct CancelSpec {
    pub claim_id: Uuid,
    pub reason: String,
}

/// `expenses.claim.resolve_duplicate` input — the reviewer's verdict on
/// the flagged duplicate axis (receipt or claim reference).
#[derive(Debug, Clone)]
pub struct ResolveDuplicateSpec {
    pub claim_id: Uuid,
    /// `OVERRIDDEN` clears the flag (claim may proceed);
    /// `CONFIRMED` terminates the claim as DUPLICATE.
    pub resolution: String,
    pub reason: Option<String>,
}

/// `expenses.claim.void` input — correction lifecycle for a posted
/// claim: voids the issued documents and absorbs the payables through
/// `payables::close` (VOID_ABSORB). Only a fully-unsettled claim voids.
#[derive(Debug, Clone)]
pub struct VoidSpec {
    pub claim_id: Uuid,
    /// The claim's book — declares the posting scope for the reversal.
    pub book_id: Uuid,
    pub reason: String,
    pub accounting_date: AccountingDate,
}

/// `expenses.claim.sync` input — converges the reimbursement axis from
/// the employee open item's allocated total.
#[derive(Debug, Clone)]
pub struct SyncSpec {
    pub claim_id: Uuid,
}

/// `expenses.card.clear` input — converges the card clearing once the
/// card payable is fully allocated (statement payment applied).
#[derive(Debug, Clone)]
pub struct CardClearSpec {
    pub clearing_id: Uuid,
}

/// One rate row inside a profile revision (`expenses.policy.upsert`).
#[derive(Debug, Clone)]
pub struct PolicyRateSpec {
    pub rate_kind: RateKind,
    pub category: Option<String>,
    pub currency: String,
    /// Per-unit amount string — parsed as exact Decimal.
    pub rate: String,
    pub unit: String,
    pub effective_from: AccountingDate,
    pub effective_to: Option<AccountingDate>,
}

/// `expenses.policy.upsert` input — append a new profile revision.
#[derive(Debug, Clone)]
pub struct PolicyUpsertSpec {
    pub name: String,
    pub description: Option<String>,
    pub rates: Vec<PolicyRateSpec>,
    /// `true` retires every other ACTIVE profile for the entity and marks
    /// this revision ACTIVE in the same transaction.
    pub activate: bool,
}

/// `expenses.policy.activate` input.
#[derive(Debug, Clone)]
pub struct PolicyActivateSpec {
    pub profile_id: Uuid,
}

pub const RECEIVED_CHANNELS: &[&str] = &["API", "EMAIL", "SCAN", "BATCH_IMPORT", "EDI", "PORTAL"];

pub const MAX_REFERENCE_LEN: usize = 127;
pub const MAX_TEXT_LEN: usize = 255;
pub const MAX_LINES: usize = 500;
pub const MAX_RECEIPTS: usize = 500;
