//! Document vocabulary + row mirrors + command specs (handoff §10.2,
//! §10.4). Serde-free by convention: every stored row and spec is a
//! plain typed struct; the receipt/JSON echo happens in `service.rs`
//! through `serde_json::json!` only.
//!
//! Lifecycle vocabulary (§10.4): `DRAFT` is the only mutable state —
//! optimistic `row_version`, no ledger effect, a `temporary_ref` that is
//! never a final number. `ISSUED` is immutable (validated approved
//! snapshot + final number + posting commit in one transaction). `VOID`
//! is a terminal correction state reached only from `ISSUED` — never a
//! deletion. Schedule/credit/payment/fulfillment concerns live in
//! separate tables, not in this enum.

use chrono::{DateTime, NaiveDate, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::finance::commercial::master_data::validate::normalize_identity_value;
use crate::finance::context::AccountingDate;
use crate::tax::gst::{valid_gstin, ItcEligibility};
use crate::tax::types::TaxMode;

use super::determine::TaxCarry;

/// The calculator/policy version stamped on every issued snapshot
/// (§10.3 freeze). Bump when `calc` semantics change — issued documents
/// keep the version they were computed under.
pub const CALC_VERSION: &str = "commercial-doccalc/1";

/// The determination version stamped on every issued snapshot beside
/// [`CALC_VERSION`]: the shape of the per-line tax determination the snapshot
/// freezes (roadmap Phase 5c, requirement 5.4).
pub const TAXDET_VERSION: &str = "commercial-taxdet/1";

/// `evidence_objects.document_type` for the issued snapshot.
pub const SNAPSHOT_DOCUMENT_TYPE: &str = "COMMERCIAL_DOCUMENT_SNAPSHOT";

// ---------------------------------------------------------------------------
// enumerations
// ---------------------------------------------------------------------------

/// The document-kind vocabulary. `CREDIT_NOTE`/`DEBIT_NOTE` are the
/// correction kinds (§10.4); `QUOTE` is non-posting (§11.1: quotes precede
/// invoices but carry no recognition event).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocumentKind {
    Invoice,
    Bill,
    Quote,
    CreditNote,
    DebitNote,
}

impl DocumentKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            DocumentKind::Invoice => "INVOICE",
            DocumentKind::Bill => "BILL",
            DocumentKind::Quote => "QUOTE",
            DocumentKind::CreditNote => "CREDIT_NOTE",
            DocumentKind::DebitNote => "DEBIT_NOTE",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "INVOICE" => Some(DocumentKind::Invoice),
            "BILL" => Some(DocumentKind::Bill),
            "QUOTE" => Some(DocumentKind::Quote),
            "CREDIT_NOTE" => Some(DocumentKind::CreditNote),
            "DEBIT_NOTE" => Some(DocumentKind::DebitNote),
            _ => None,
        }
    }

    /// The accounting side the kind posts on. Receivable-side kinds raise
    /// output tax and the AR control; payable-side raise input tax and AP.
    pub fn side(&self) -> DocumentSide {
        match self {
            DocumentKind::Invoice | DocumentKind::Quote | DocumentKind::CreditNote => {
                DocumentSide::Receivable
            }
            DocumentKind::Bill | DocumentKind::DebitNote => DocumentSide::Payable,
        }
    }

    /// Whether issue commits a journal for this kind (§11.1 — quotes are
    /// non-posting: number + immutable snapshot, no ledger effect).
    pub fn posts(&self) -> bool {
        !matches!(self, DocumentKind::Quote)
    }

    /// Whether this kind is a base document correctable by note
    /// (INVOICE→CREDIT_NOTE, BILL→DEBIT_NOTE).
    pub fn correctable(&self) -> bool {
        matches!(self, DocumentKind::Invoice | DocumentKind::Bill)
    }

    /// The correction kind for a correctable base kind.
    pub fn correction_kind(&self) -> Option<DocumentKind> {
        match self {
            DocumentKind::Invoice => Some(DocumentKind::CreditNote),
            DocumentKind::Bill => Some(DocumentKind::DebitNote),
            _ => None,
        }
    }

    /// Whether this kind is itself a correction kind.
    pub fn is_correction(&self) -> bool {
        matches!(self, DocumentKind::CreditNote | DocumentKind::DebitNote)
    }
}

/// Receivable/payable posting side — derived from the kind, never stored
/// as a free choice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocumentSide {
    Receivable,
    Payable,
}

impl DocumentSide {
    pub fn as_str(&self) -> &'static str {
        match self {
            DocumentSide::Receivable => "RECEIVABLE",
            DocumentSide::Payable => "PAYABLE",
        }
    }

    /// The tax direction the side posts under: receivable-side documents
    /// collect `OUTPUT` tax, payable-side documents pay `INPUT` tax.
    pub fn tax_direction(&self) -> &'static str {
        match self {
            DocumentSide::Receivable => "OUTPUT",
            DocumentSide::Payable => "INPUT",
        }
    }
}

/// How a line's tax was settled (`commercial_lines_v2.tax_source`). A line
/// saved before the determination migration has no source at all (`None`
/// on the row) and issues exactly as it did then. Issued line-tax rows only
/// ever carry the five sources that produce tax rows; a line with no tax
/// writes none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaxSource {
    Determined,
    Override,
    Manual,
    Original,
    NotTaxable,
    Unresolved,
    NotDetermined,
}

impl TaxSource {
    pub fn as_str(&self) -> &'static str {
        match self {
            TaxSource::Determined => "DETERMINED",
            TaxSource::Override => "OVERRIDE",
            TaxSource::Manual => "MANUAL",
            TaxSource::Original => "ORIGINAL",
            TaxSource::NotTaxable => "NOT_TAXABLE",
            TaxSource::Unresolved => "UNRESOLVED",
            TaxSource::NotDetermined => "NOT_DETERMINED",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "DETERMINED" => Some(TaxSource::Determined),
            "OVERRIDE" => Some(TaxSource::Override),
            "MANUAL" => Some(TaxSource::Manual),
            "ORIGINAL" => Some(TaxSource::Original),
            "NOT_TAXABLE" => Some(TaxSource::NotTaxable),
            "UNRESOLVED" => Some(TaxSource::Unresolved),
            "NOT_DETERMINED" => Some(TaxSource::NotDetermined),
            _ => None,
        }
    }
}

/// The reason a line is `NOT_DETERMINED`: the entity has no determining
/// registration, so the caller's tax code (or none) is used as it always was.
pub const NO_DETERMINING_REGISTRATION: &str = "no_determining_registration";

/// Header lifecycle (§10.4). Three states only — settlement, delivery,
/// and fulfillment live in their own tables (§10.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocumentStatus {
    Draft,
    Issued,
    Void,
}

impl DocumentStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            DocumentStatus::Draft => "DRAFT",
            DocumentStatus::Issued => "ISSUED",
            DocumentStatus::Void => "VOID",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "DRAFT" => Some(DocumentStatus::Draft),
            "ISSUED" => Some(DocumentStatus::Issued),
            "VOID" => Some(DocumentStatus::Void),
            _ => None,
        }
    }
}

/// The numbering fiscal profile on a series (§10.4). `STRICT` profiles
/// demand transactional sequence rows with preserved void numbers;
/// `RELAXED` uses the same mechanism but tolerates gaps under an explicit
/// void reason. Neither is a PostgreSQL sequence and neither promises
/// gaplessness through one — the transactional counter row preserves
/// gaplessness among committed issues, and voided numbers stay recorded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FiscalProfile {
    Strict,
    Relaxed,
}

impl FiscalProfile {
    pub fn as_str(&self) -> &'static str {
        match self {
            FiscalProfile::Strict => "STRICT",
            FiscalProfile::Relaxed => "RELAXED",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "STRICT" => Some(FiscalProfile::Strict),
            "RELAXED" => Some(FiscalProfile::Relaxed),
            _ => None,
        }
    }
}

/// Whether a series counter runs continuously or per fiscal year.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NumberingScope {
    Continuous,
    PerFiscalYear,
}

impl NumberingScope {
    pub fn as_str(&self) -> &'static str {
        match self {
            NumberingScope::Continuous => "CONTINUOUS",
            NumberingScope::PerFiscalYear => "PER_FISCAL_YEAR",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "CONTINUOUS" => Some(NumberingScope::Continuous),
            "PER_FISCAL_YEAR" => Some(NumberingScope::PerFiscalYear),
            _ => None,
        }
    }
}

/// `commercial_document_schedules.state` — the due-schedule row written
/// at issue; settlement facts land here from later lanes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScheduleState {
    Open,
    Settled,
    Cancelled,
}

impl ScheduleState {
    pub fn as_str(&self) -> &'static str {
        match self {
            ScheduleState::Open => "OPEN",
            ScheduleState::Settled => "SETTLED",
            ScheduleState::Cancelled => "CANCELLED",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "OPEN" => Some(ScheduleState::Open),
            "SETTLED" => Some(ScheduleState::Settled),
            "CANCELLED" => Some(ScheduleState::Cancelled),
            _ => None,
        }
    }
}

/// `commercial_document_fulfillments.state` — delivery/fulfillment is a
/// distinct axis from the issue lifecycle (§10.4: delivery failure does
/// not undo issue).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FulfillmentState {
    NotStarted,
    Partial,
    Fulfilled,
    Cancelled,
}

impl FulfillmentState {
    pub fn as_str(&self) -> &'static str {
        match self {
            FulfillmentState::NotStarted => "NOT_STARTED",
            FulfillmentState::Partial => "PARTIAL",
            FulfillmentState::Fulfilled => "FULFILLED",
            FulfillmentState::Cancelled => "CANCELLED",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "NOT_STARTED" => Some(FulfillmentState::NotStarted),
            "PARTIAL" => Some(FulfillmentState::Partial),
            "FULFILLED" => Some(FulfillmentState::Fulfilled),
            "CANCELLED" => Some(FulfillmentState::Cancelled),
            _ => None,
        }
    }
}

// ---------------------------------------------------------------------------
// row mirrors
// ---------------------------------------------------------------------------

/// `commercial_document_series` — the numbering configuration scoped by
/// (entity, kind, series code).
#[derive(Debug, Clone)]
pub struct DocumentSeries {
    pub series_id: Uuid,
    pub entity_id: Uuid,
    pub kind: DocumentKind,
    /// Business key, unique within (entity, kind) — e.g. `"INV-DOM"`.
    pub code: String,
    pub label: String,
    /// Rendered literal ahead of the sequence digits — e.g. `"INV-"`.
    pub prefix: String,
    pub fiscal_profile: FiscalProfile,
    pub numbering_scope: NumberingScope,
    /// First sequence value a fresh counter row starts at.
    pub next_number_start: i64,
    /// When true, `issue` refuses without a bound approval (§10.4).
    pub requires_approval: bool,
    pub is_active: bool,
    /// The GST registration this series is for; none serves every one.
    pub tax_registration_id: Option<Uuid>,
    pub row_version: i64,
}

/// `commercial_series_counters` — the transactional sequence row. One
/// per (series, fiscal-year key); `next_number` moves only under the row
/// lock inside the issuing transaction, so a rolled-back issue never
/// consumes a number (strict profiles stay gapless) and committed voids
/// keep their numbers forever.
#[derive(Debug, Clone)]
pub struct SeriesCounter {
    pub series_id: Uuid,
    /// `"CONTINUOUS"` or the covering fiscal-year code when
    /// `numbering_scope = PER_FISCAL_YEAR`.
    pub fiscal_year_key: String,
    pub next_number: i64,
}

/// `commercial_headers_v2` — one commercial document. Issued facts are
/// frozen; `row_version` is the draft's optimistic version and the
/// ISSUED→VOID transition gate.
#[derive(Debug, Clone)]
pub struct DocumentHeader {
    pub header_id: Uuid,
    pub entity_id: Uuid,
    pub kind: DocumentKind,
    pub status: DocumentStatus,
    pub party_id: Option<Uuid>,
    pub book_id: Option<Uuid>,
    pub series_id: Option<Uuid>,
    pub document_number: Option<String>,
    /// The draft's temporary reference — distinct from any final number.
    pub temporary_ref: String,
    pub fiscal_year_key: Option<String>,
    pub sequence_number: Option<i64>,
    pub accounting_date: Option<AccountingDate>,
    pub issue_date: Option<AccountingDate>,
    pub due_date: Option<AccountingDate>,
    pub currency: String,
    pub payment_terms_id: Option<Uuid>,
    /// Document-level discount inputs — percent (s6) or absolute amount
    /// (s4); at most one is set.
    pub doc_discount_percent: Option<Decimal>,
    pub doc_discount_amount: Option<Decimal>,
    /// The issued document this correction references (§10.4).
    pub original_header_id: Option<Uuid>,
    /// The explicit independent-credit/debit reason — mandatory when a
    /// correction kind carries no `original_header_id`.
    pub independent_credit_reason: Option<String>,
    /// Set by cancel-and-replace on the voided original.
    pub corrected_by_header_id: Option<Uuid>,
    /// Frozen calc/policy versions (§10.3).
    pub calc_version: Option<String>,
    pub policy_version: Option<String>,
    /// SHA-256 hex of the canonical issued snapshot + citeable object.
    pub snapshot_digest: Option<String>,
    pub snapshot_object_key: Option<String>,
    pub evidence_id: Option<Uuid>,
    pub issued_command_id: Option<Uuid>,
    pub issued_at: Option<DateTime<Utc>>,
    pub issued_by_kind: Option<String>,
    pub issued_by_id: Option<Uuid>,
    /// The `book_journals.id` the issue committed (posting kinds only).
    pub journal_id: Option<Uuid>,
    // Void stamps — write-once.
    pub void_command_id: Option<Uuid>,
    pub voided_at: Option<DateTime<Utc>>,
    /// The mirrored reversal journal `book_journals.id`.
    pub void_journal_id: Option<Uuid>,
    pub void_reason: Option<String>,
    // Frozen totals (zeros while DRAFT).
    pub extended_total: Decimal,
    pub discount_total: Decimal,
    pub net_total: Decimal,
    pub tax_total: Decimal,
    pub gross_total: Decimal,
    /// The explicit rounding residual the calculator surfaced (never
    /// silently absorbed — §10.3).
    pub rounding_residual: Decimal,
    pub memo: String,
    pub source_channel: String,
    pub detail: serde_json::Value,
    pub created_command_id: Uuid,
    pub created_by_kind: String,
    pub created_by_id: Uuid,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub row_version: i64,
}

/// `commercial_lines_v2` — one document line. The input columns are
/// exactly what the calculator consumes; the computed columns carry the
/// draft's last preview and are frozen at issue.
#[derive(Debug, Clone)]
pub struct DocumentLine {
    pub line_id: Uuid,
    pub header_id: Uuid,
    pub entity_id: Uuid,
    /// Stable ordering identity within the document — the residual and
    /// tax `line_seq` attribution key.
    pub ordinal: i32,
    pub description: String,
    pub catalog_item_id: Option<Uuid>,
    /// Explicit chart account for this line's revenue/expense side;
    /// `None` resolves through `account_role_mappings` at issue.
    pub account_id: Option<Uuid>,
    pub quantity: Decimal,
    pub unit_price: Decimal,
    /// Line-level discount percent (s6, 0..=100).
    pub discount_percent: Decimal,
    // Calculator outputs (draft = preview values; frozen at issue).
    pub extended: Decimal,
    pub line_discount: Decimal,
    pub doc_discount_share: Decimal,
    pub tax_base: Decimal,
    pub net_amount: Decimal,
    pub tax_amount: Decimal,
    pub gross_amount: Decimal,
    pub tax_code: Option<String>,
    pub tax_mode: Option<TaxMode>,
    pub uom_code: Option<String>,
    /// Provenance into a source system line (§10.2 source line ref).
    pub source_line_ref: Option<String>,
    pub dimension_set_id: Option<Uuid>,
    pub detail: serde_json::Value,
    /// How the line's tax was settled; `None` marks a legacy line saved
    /// before the determination migration.
    pub tax_source: Option<TaxSource>,
    /// The code determination chose, when it chose one (kept when a person
    /// then picked another, so the change stays visible).
    pub determined_tax_code: Option<String>,
    /// The written reason for an override or a source-attested choice.
    pub tax_reason: Option<String>,
    /// The determination record: facts used, facts unknown, candidates and
    /// the outcome reason.
    pub tax_determination: Option<serde_json::Value>,
    pub row_version: i64,
}

/// `commercial_line_taxes` — the per-component tax breakdown snapshot
/// (real rows, not a JSON blob — §10.2). The provenance columns are written
/// at issue and frozen with the row.
#[derive(Debug, Clone)]
pub struct LineTax {
    pub line_tax_id: Uuid,
    pub line_id: Uuid,
    pub header_id: Uuid,
    pub entity_id: Uuid,
    pub component_ordinal: i32,
    pub tax_code: String,
    pub component_name: String,
    pub rate: String,
    pub account_number: String,
    /// The component's tax in the document currency.
    pub tax_amount: Decimal,
    pub jurisdiction: Option<String>,
    pub registration_id: Option<Uuid>,
    pub tax_code_id: Option<Uuid>,
    pub pack_id: Option<String>,
    pub pack_version: Option<String>,
    /// `OUTPUT` or `INPUT`.
    pub direction: Option<String>,
    pub supply: Option<String>,
    pub place_of_supply: Option<String>,
    pub hsn_sac: Option<String>,
    pub tax_category: Option<String>,
    pub tax_source: Option<TaxSource>,
    /// The component's tax in the book's functional currency, as posted.
    pub book_tax_amount: Option<Decimal>,
    pub book_currency: Option<String>,
    /// `SUPPLIER`, or `REVERSE_CHARGE` when the recipient assessed the tax on
    /// itself: `account_number` is then the reverse-charge payable.
    pub charge_basis: String,
    /// Reverse charge only: the account the self-assessed tax was debited to.
    pub offset_account_number: Option<String>,
    /// Whether this input tax was claimed as credit (`ELIGIBLE`), was not
    /// (`INELIGIBLE`) or could not be reviewed (`UNREVIEWED`). `None` on output
    /// rows and wherever nothing was decided.
    pub itc_eligibility: Option<String>,
    pub itc_blocked: Option<bool>,
    pub itc_rule_key: Option<String>,
    pub itc_reason: Option<String>,
    pub itc_overridden: bool,
    pub itc_override_reason: Option<String>,
}

/// `commercial_document_schedules` — the due schedule (from payment
/// terms or explicit due date). Written at issue.
#[derive(Debug, Clone)]
pub struct DocumentSchedule {
    pub schedule_id: Uuid,
    pub entity_id: Uuid,
    pub header_id: Uuid,
    pub seq: i32,
    pub due_date: AccountingDate,
    pub amount: Decimal,
    /// Early-settlement discount carried from the payment terms.
    pub early_discount_percent: Option<Decimal>,
    pub early_discount_before: Option<AccountingDate>,
    pub state: ScheduleState,
    pub settled_command_id: Option<Uuid>,
    pub settled_at: Option<DateTime<Utc>>,
    pub row_version: i64,
}

/// `commercial_document_credits` — the credit/debit → original link fact
/// (§10.4). Settlement application belongs to the allocation lane.
#[derive(Debug, Clone)]
pub struct DocumentCredit {
    pub credit_id: Uuid,
    pub entity_id: Uuid,
    pub credit_header_id: Uuid,
    pub target_header_id: Option<Uuid>,
    pub applied_amount: Decimal,
    pub currency: String,
    pub reason: Option<String>,
    pub command_id: Uuid,
}

/// `commercial_document_fulfillments` — the delivery/fulfillment axis.
#[derive(Debug, Clone)]
pub struct DocumentFulfillment {
    pub fulfillment_id: Uuid,
    pub entity_id: Uuid,
    pub header_id: Uuid,
    pub state: FulfillmentState,
    pub quantity_ordered: Decimal,
    pub quantity_fulfilled: Decimal,
    pub fulfilled_command_id: Option<Uuid>,
    pub fulfilled_at: Option<DateTime<Utc>>,
    pub cancelled_command_id: Option<Uuid>,
    pub cancelled_at: Option<DateTime<Utc>>,
    pub row_version: i64,
}

// ---------------------------------------------------------------------------
// command specs
// ---------------------------------------------------------------------------

/// `commercial.series.upsert` input.
#[derive(Debug, Clone)]
pub struct SeriesUpsertSpec {
    pub kind: DocumentKind,
    pub code: String,
    pub label: String,
    pub prefix: String,
    pub fiscal_profile: FiscalProfile,
    pub numbering_scope: NumberingScope,
    pub next_number_start: i64,
    pub requires_approval: bool,
    pub is_active: bool,
}

/// An explicit "no tax" on a line. An explicit tax code stays in
/// `DraftLineSpec::tax_code`; the absence of both is "automatic".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaxChoiceSpec {
    NoTax,
}

impl TaxChoiceSpec {
    pub fn as_str(&self) -> &'static str {
        match self {
            TaxChoiceSpec::NoTax => "NO_TAX",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "NO_TAX" => Some(TaxChoiceSpec::NoTax),
            _ => None,
        }
    }
}

/// What a caller says about one line's tax beyond the code (requirements 3.1
/// and 2.11). Grouped so each struct literal gains one field.
#[derive(Debug, Clone, Default)]
pub struct LineTaxIntent {
    /// `None` is automatic (or the explicit `tax_code`); `Some(NoTax)` is an
    /// explicit "no tax".
    pub choice: Option<TaxChoiceSpec>,
    /// Why the choice differs from determination: 1 to 500 characters.
    pub reason: Option<String>,
    /// Where a derived draft's choice comes from. Internal only: never
    /// decoded from a payload.
    pub carry: Option<TaxCarry>,
    /// A person's answer to whether a purchase line's tax may be claimed
    /// (`india-tax-depth` requirement 5.4).
    pub itc_override: Option<ItcOverrideSpec>,
    /// The HSN or SAC code of what a purchase line without an item is for
    /// (`expense-credit` requirement 1.1).
    pub hsn_sac: Option<String>,
    /// The supplier's invoice behind a line whose document is owed to somebody
    /// else (`expense-credit` requirement 7.1). Internal only: a claim states
    /// it, never a payload of a document.
    pub supplier_invoice: Option<SupplierInvoice>,
}

/// The invoice a purchase was made on, as GSTR-2B knows it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SupplierInvoice {
    pub gstin: String,
    pub number: String,
    pub date: NaiveDate,
}

impl SupplierInvoice {
    /// The invoice in the form it is kept, or why it cannot be one. `by` is the
    /// day it was handed in, before which it was written.
    pub fn checked(&self, by: NaiveDate) -> Result<Self, &'static str> {
        let gstin = normalize_identity_value(&self.gstin);
        if !valid_gstin(&gstin) {
            return Err("supplier_gstin_invalid");
        }
        let number = self.number.trim().to_string();
        let length = number.chars().count();
        if !(1..=100).contains(&length) || number.chars().any(char::is_control) {
            return Err("supplier_invoice_number_invalid");
        }
        if self.date > by {
            return Err("supplier_invoice_date_after_claim");
        }
        Ok(SupplierInvoice {
            gstin,
            number,
            date: self.date,
        })
    }
}

/// Whether the tax of a purchase line may be claimed as credit, as a person
/// states it, with the reason: `ELIGIBLE` or `INELIGIBLE`, never `UNREVIEWED`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItcOverrideSpec {
    pub outcome: ItcEligibility,
    pub reason: Option<String>,
}

impl ItcOverrideSpec {
    pub fn parse_outcome(s: &str) -> Option<ItcEligibility> {
        match s {
            "ELIGIBLE" => Some(ItcEligibility::Eligible),
            "INELIGIBLE" => Some(ItcEligibility::Ineligible),
            _ => None,
        }
    }
}

/// A place-of-supply override on a draft (requirement 3.7): India's two-digit
/// GST state code or `export`, with the reason it was set. The value `auto`
/// on an update removes an earlier override.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PosOverrideSpec {
    pub value: String,
    pub reason: Option<String>,
}

/// A person's answer to whether the recipient pays the tax on this document
/// (`india-tax-depth` requirement 4.7), with the reason it was given.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReverseChargeSpec {
    pub value: bool,
    pub reason: Option<String>,
}

/// The `tax_inputs` of a draft: what a person states about its tax that the
/// tax pack cannot know. For each key `None` is "not stated", `Some(None)`
/// removes what was stored and `Some(Some(_))` replaces it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TaxInputsSpec {
    pub reverse_charge: Option<Option<ReverseChargeSpec>>,
    /// Income tax to withhold on a bill.
    pub withholding: Option<Option<WithholdingSpec>>,
    /// The section income tax is collected from the customer under, on an
    /// invoice (`india-tax-depth` requirement 10.1).
    pub collection: Option<Option<String>>,
}

/// The income tax a bill withholds: under one section, or none with the reason
/// (`india-tax-depth` requirement 8.1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WithholdingSpec {
    Section {
        section: String,
        /// Earlier base of the year to withhold on now, as decimal text: what a
        /// person confirmed after the bill took the year over its threshold.
        catch_up_base: Option<String>,
    },
    None {
        reason: Option<String>,
    },
}

impl TaxInputsSpec {
    /// Every key removed: what `tax_inputs: null` says on an update.
    pub fn cleared() -> Self {
        TaxInputsSpec {
            reverse_charge: Some(None),
            withholding: Some(None),
            collection: Some(None),
        }
    }

    /// Whether anything at all was stated.
    pub fn is_stated(&self) -> bool {
        *self != TaxInputsSpec::default()
    }
}

/// What a caller says about a draft's tax as a whole (requirements 3.7, 3.9).
#[derive(Debug, Clone, Default)]
pub struct HeaderTaxIntent {
    /// The date determination runs for, instead of today's.
    pub tax_date: Option<AccountingDate>,
    pub place_of_supply: Option<PosOverrideSpec>,
    /// The workspace's own registration the document belongs to: an id, or
    /// `auto` to take an earlier one back.
    pub registration: Option<String>,
    pub inputs: TaxInputsSpec,
}

/// One line of a draft create/update — the calculator inputs.
#[derive(Debug, Clone)]
pub struct DraftLineSpec {
    pub catalog_item_id: Option<Uuid>,
    pub description: String,
    /// s8 quantity text — parsed through `Quantity`.
    pub quantity: String,
    /// s8 unit-price text — parsed through `UnitPrice`.
    pub unit_price: String,
    pub uom_code: Option<String>,
    /// s6 percent text (0..=100).
    pub discount_percent: Option<String>,
    pub tax_code: Option<String>,
    /// Per-line override of the tax code's own inclusive/exclusive mode.
    pub tax_mode: Option<TaxMode>,
    /// Explicit chart account for this line's revenue/expense side;
    /// `None` resolves the side's default role at issue.
    pub account_id: Option<Uuid>,
    pub dimension_set_id: Option<Uuid>,
    pub source_line_ref: Option<String>,
    pub tax: LineTaxIntent,
}

/// `commercial.document.create` input.
#[derive(Debug, Clone)]
pub struct DraftSpec {
    pub kind: DocumentKind,
    pub party_id: Uuid,
    pub book_id: Uuid,
    /// The issuing series — optional pin; `None` resolves the single
    /// active series for (entity, kind) at issue.
    pub series_id: Option<Uuid>,
    /// Must be supported; for posting kinds it must equal the entity's
    /// functional currency at issue (E01 foreign-currency bound).
    pub currency: String,
    pub payment_terms_id: Option<Uuid>,
    pub due_date: Option<AccountingDate>,
    /// Corrections only — the issued document this one references.
    pub original_header_id: Option<Uuid>,
    /// Mandatory for correction kinds without an original reference.
    pub independent_credit_reason: Option<String>,
    /// s6 percent text; exclusive with `doc_discount_amount`.
    pub doc_discount_percent: Option<String>,
    /// s4 absolute text; exclusive with `doc_discount_percent`.
    pub doc_discount_amount: Option<String>,
    pub memo: String,
    pub source_channel: String,
    pub lines: Vec<DraftLineSpec>,
    pub tax: HeaderTaxIntent,
}

/// `commercial.document.update` input — `None` fields keep the draft's
/// current value; `lines = Some(_)` replaces the whole line set.
#[derive(Debug, Clone)]
pub struct UpdateDraftSpec {
    pub header_id: Uuid,
    /// The draft `row_version` the editor observed — lost-update gate.
    pub expected_version: i64,
    pub party_id: Option<Uuid>,
    pub series_id: Option<Uuid>,
    pub currency: Option<String>,
    pub payment_terms_id: Option<Option<Uuid>>,
    pub due_date: Option<Option<AccountingDate>>,
    pub independent_credit_reason: Option<Option<String>>,
    pub doc_discount_percent: Option<Option<String>>,
    pub doc_discount_amount: Option<Option<String>>,
    pub memo: Option<String>,
    pub lines: Option<Vec<DraftLineSpec>>,
    pub tax: HeaderTaxIntent,
}

/// `commercial.document.discard` input — drafts only; the row is deleted
/// (discard is the only removal path — §10.4 void ≠ deletion applies to
/// issued documents).
#[derive(Debug, Clone)]
pub struct DiscardSpec {
    pub header_id: Uuid,
    pub expected_version: i64,
}

/// `commercial.document.issue` input.
#[derive(Debug, Clone)]
pub struct IssueSpec {
    pub header_id: Uuid,
    /// The draft `row_version` the issuer observed (lost-update gate).
    pub expected_version: i64,
    /// Issue-time series override; absent falls back to a pinned draft
    /// series, else the single active series for (entity, kind).
    pub series_id: Option<Uuid>,
    /// The document's book — declares the posting scope on the command
    /// envelope so the UoW takes period guards in contract order;
    /// required for posting kinds, checked against the header.
    pub book_id: Option<Uuid>,
    /// The posting date — also the numbering fiscal key for
    /// per-fiscal-year series.
    pub accounting_date: AccountingDate,
    /// Presentation issue date; defaults to `accounting_date`.
    pub issue_date: Option<AccountingDate>,
    /// Bound approval id — set through the envelope, not the payload.
    pub approval_id: Option<Uuid>,
    /// Optional FX rate-version pin for non-functional-currency posting
    /// kinds — `None` resolves the effective stored rate at
    /// `accounting_date`; a missing stored rate fails the issue.
    pub rate_version_id: Option<Uuid>,
}

/// `commercial.document.void` input — posts the exact mirrored reversal
/// journal through the posting kernel and preserves the number.
#[derive(Debug, Clone)]
pub struct VoidSpec {
    pub header_id: Uuid,
    pub expected_version: i64,
    pub reason: String,
    /// Reversal posting date — an OPEN covering period is required, like
    /// any posting.
    pub accounting_date: AccountingDate,
    /// The document's book — declares posting scope when the document
    /// carried a journal; required whenever `journal_id` is set.
    pub book_id: Option<Uuid>,
    pub approval_id: Option<Uuid>,
}

/// `commercial.document.correct` input — creates + issues a correction
/// document of the kind's canonical correction kind in ONE command.
/// `lines = None` mirrors the original's stored line inputs verbatim
/// (full correction); `Some(_)` is an explicit partial correction.
#[derive(Debug, Clone)]
pub struct CorrectSpec {
    /// The issued document this correction references; `None` selects
    /// the independent-credit form (reason mandatory).
    pub original_header_id: Option<Uuid>,
    /// The original's `row_version` the caller observed — lost-update
    /// gate on the referenced document (`None` for independent credits).
    pub expected_original_version: Option<i64>,
    /// Series for the correction kind; `None` resolves the single active
    /// series for (entity, correction kind) — ambiguous or absent is an
    /// error, never a guess.
    pub series_id: Option<Uuid>,
    /// Independent-credit/debit reason — required when
    /// `original_header_id` is `None` (§10.4).
    pub reason: Option<String>,
    pub accounting_date: AccountingDate,
    pub issue_date: Option<AccountingDate>,
    /// `None` mirrors the original's inputs; `Some(_)` = partial
    /// correction with explicit lines (still referencing the original).
    pub lines: Option<Vec<DraftLineSpec>>,
    /// Correction header inputs used only for the independent form.
    pub party_id: Option<Uuid>,
    pub book_id: Option<Uuid>,
    pub currency: Option<String>,
    /// Independent form only — the correction kind being issued
    /// (CREDIT_NOTE/DEBIT_NOTE); with an original the kind is derived.
    pub correction_kind: Option<DocumentKind>,
    pub memo: Option<String>,
    pub source_channel: Option<String>,
    pub doc_discount_percent: Option<String>,
    pub doc_discount_amount: Option<String>,
    pub approval_id: Option<Uuid>,
}

/// `commercial.document.cancel_replace` input — voids the original and
/// creates + issues the replacement in ONE command, atomically.
#[derive(Debug, Clone)]
pub struct CancelReplaceSpec {
    pub original_document_id: Uuid,
    /// The original's `row_version` the caller observed.
    pub expected_original_version: i64,
    pub void_reason: String,
    pub accounting_date: AccountingDate,
    /// The original's book — declares posting scope for the reversal.
    pub book_id: Option<Uuid>,
    /// The replacement's line set; `None` mirrors the original's inputs.
    pub lines: Option<Vec<DraftLineSpec>>,
    /// The replacement's memo; `None` carries the original's.
    pub memo: Option<String>,
    /// The replacement's due date; `None` carries the original's.
    pub due_date: Option<AccountingDate>,
    pub approval_id: Option<Uuid>,
}

/// One stock line of an invoice a fulfil call delivers, in the invoice line's
/// unit.
#[derive(Debug, Clone)]
pub struct FulfillLineSpec {
    pub line_id: Uuid,
    pub qty: Decimal,
}

/// `commercial.document.fulfill` input — the fulfillment-axis write.
///
/// For an invoice with stock-linked lines (lines whose catalog item links a
/// stock item and that no sales order sourced) the call delivers stock: `lines`
/// names what is delivered now, `warehouse_id` (and optionally `location_id`)
/// where it leaves from, `delivery_date` when, and `book_id` (the invoice's own
/// book by default) where cost of goods sold posts. The state is then derived
/// from the quantities delivered, gross of returns, and `state` must be the
/// derived one; `quantity_fulfilled` is derived too and not read. For any other
/// document the call is the plain state write it always was, and the four
/// delivery fields are not used.
#[derive(Debug, Clone)]
pub struct FulfillSpec {
    pub header_id: Uuid,
    /// The fulfillment row's `row_version` the caller observed.
    pub expected_fulfillment_version: i64,
    /// Target state — PARTIAL or FULFILLED (CANCELLED is `void`'s shadow
    /// for unstarted deliveries; NOT_STARTED cannot be re-entered).
    pub state: FulfillmentState,
    /// Fulfilled-quantity progress (s8); ignored for CANCELLED, and derived
    /// when the call delivers stock.
    pub quantity_fulfilled: Decimal,
    pub lines: Vec<FulfillLineSpec>,
    pub warehouse_id: Option<Uuid>,
    pub location_id: Option<Uuid>,
    pub delivery_date: Option<AccountingDate>,
    pub book_id: Option<Uuid>,
}
