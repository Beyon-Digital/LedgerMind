//! Types for the schedules lane (E03): command names, the lifecycle
//! vocabularies, caller-facing spec inputs, and the row structs the store
//! layer persists.
//!
//! The posting payload contract stays Monetary_String/NUMERIC(28,4) — all
//! amount fields arrive and render as exact strings, never binary floats.

use uuid::Uuid;

use crate::finance::context::AccountingDate;

/// The contract version every assets command binds.
pub const CONTRACT_V1: u32 = 1;

/// Operation names — the `command_type` each receipt binds.
pub mod command {
    /// Register a fixed asset + its components and materialize the
    /// depreciation schedule (version 1).
    pub const ASSET_REGISTER: &str = "assets.asset.register";
    /// Post the acquisition journal into the required books and flip the
    /// asset REGISTERED → CAPITALIZED.
    pub const ASSET_CAPITALIZE: &str = "assets.asset.capitalize";
    /// Replace a schedule's unposted tail with a new assumption version
    /// under a bound approval. Posted periods are never touched.
    pub const SCHEDULE_REVISE: &str = "assets.schedule.revise";
    /// Post one PENDING schedule occurrence into its book.
    pub const OCCURRENCE_POST: &str = "assets.occurrence.post";
    /// Post every PENDING occurrence of a schedule due on or before a
    /// cutoff date — the idempotent sweep.
    pub const OCCURRENCE_POST_DUE: &str = "assets.occurrence.post_due";
    /// Post an approved impairment adjustment (loss vs accumulated
    /// depreciation). Never mutates posted occurrences.
    pub const ASSET_IMPAIR: &str = "assets.asset.impair";
    /// Post the disposal journal (acc-dep + proceeds ± gain/loss vs cost),
    /// mark the asset DISPOSED, terminate the schedule.
    pub const ASSET_DISPOSE: &str = "assets.asset.dispose";
    /// Register a prepaid/accrual contract + its amortization schedule.
    pub const DEFERRAL_REGISTER: &str = "assets.deferral.register";
    /// Settle an accrual or write off a prepaid under a bound approval —
    /// posts a REVERSAL occurrence and settles the deferral.
    pub const DEFERRAL_SETTLE: &str = "assets.deferral.settle";
    /// Register a lease policy profile — created DISABLED; activation is
    /// always via [`PROFILE_ENABLE`](Self::PROFILE_ENABLE).
    pub const PROFILE_CREATE: &str = "assets.lease.profile.create";
    /// Enable a DISABLED profile under a bound approval plus the
    /// specialist-review evidence binding.
    pub const PROFILE_ENABLE: &str = "assets.lease.profile.enable";
    /// Register lease contract/cashflow facts bound to a profile.
    pub const LEASE_REGISTER: &str = "assets.lease.register";
    /// Materialize the lease schedule through its (enabled) profile
    /// adapter.
    pub const LEASE_ACTIVATE: &str = "assets.lease.activate";
}

/// `treatment_map.source_kind` values this lane projects through — each
/// posting family has its own map so account treatment can differ.
pub mod source_kind {
    /// Asset acquisition (capitalize) postings.
    pub const ASSET_ACQUISITION: &str = "FA_ASSET_ACQUISITION";
    /// Depreciation occurrence postings.
    pub const DEPRECIATION: &str = "FA_DEPRECIATION";
    /// Prepaid amortization occurrence postings.
    pub const PREPAID: &str = "FA_PREPAID";
    /// Accrual recognition occurrence postings.
    pub const ACCRUAL: &str = "FA_ACCRUAL";
    /// Impairment adjustment postings.
    pub const IMPAIRMENT: &str = "FA_IMPAIRMENT";
    /// Disposal unwind postings.
    pub const DISPOSAL: &str = "FA_DISPOSAL";
    /// Deferral settlement / write-off postings.
    pub const SETTLEMENT: &str = "FA_SETTLEMENT";
    /// Lease occurrence postings.
    pub const LEASE: &str = "FA_LEASE";
}

/// The one implemented allocation method — anything else is a deliberate
/// FEATURE_UNAVAILABLE (never approximated silently).
pub mod method {
    /// Even allocation across the schedule's months, with the first period
    /// day-prorated when it starts mid-month and the last period taking
    /// the exact residual so totals reconcile to the base.
    pub const STRAIGHT_LINE: &str = "STRAIGHT_LINE";
}

/// The one implemented lease profile adapter — level expense over the
/// lease term. Any other adapter name stays DISABLED forever
/// (`adapter_not_implemented`) until specialist code lands.
pub mod adapter {
    /// Level periodic expense = total payments / term months.
    pub const STRAIGHTLINE: &str = "STRAIGHTLINE";
}

/// Effect kinds this lane records on its receipts.
pub mod effect_kind {
    /// The appended `events` row (journal legs reuse the P07 kind).
    pub const LEDGER_EVENT: &str = "LEDGER_EVENT";
    /// The produced `book_journals` row.
    pub const BOOK_JOURNAL: &str = "BOOK_JOURNAL";
    /// The `book_effect_sources` provenance row.
    pub const EFFECT_SOURCE: &str = "BOOK_EFFECT_SOURCE";
    /// A created `fa_assets` row.
    pub const ASSET: &str = "FA_ASSET";
    /// A created `fa_deferrals` row.
    pub const DEFERRAL: &str = "FA_DEFERRAL";
    /// A created `fa_leases` row.
    pub const LEASE: &str = "FA_LEASE";
    /// A created/enabled `fa_lease_profiles` row.
    pub const LEASE_PROFILE: &str = "FA_LEASE_PROFILE";
    /// A created `fa_schedules` row.
    pub const SCHEDULE: &str = "FA_SCHEDULE";
    /// A created `fa_schedule_versions` row.
    pub const SCHEDULE_VERSION: &str = "FA_SCHEDULE_VERSION";
    /// A posted `fa_schedule_occurrences` row.
    pub const OCCURRENCE: &str = "FA_OCCURRENCE";
    /// A `fa_journal_links` provenance row.
    pub const JOURNAL_LINK: &str = "FA_JOURNAL_LINK";
}

/// Which subject a schedule belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubjectKind {
    /// A fixed-asset depreciation schedule.
    Asset,
    /// A prepaid amortization schedule.
    Prepaid,
    /// An accrual recognition schedule.
    Accrual,
    /// A lease profile schedule.
    Lease,
}

impl SubjectKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Asset => "ASSET",
            Self::Prepaid => "PREPAID",
            Self::Accrual => "ACCRUAL",
            Self::Lease => "LEASE",
        }
    }

    /// The treatment-map `source_kind` occurrences of this subject post
    /// under.
    pub fn schedule_source_kind(&self) -> &'static str {
        match self {
            Self::Asset => source_kind::DEPRECIATION,
            Self::Prepaid => source_kind::PREPAID,
            Self::Accrual => source_kind::ACCRUAL,
            Self::Lease => source_kind::LEASE,
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "ASSET" => Some(Self::Asset),
            "PREPAID" => Some(Self::Prepaid),
            "ACCRUAL" => Some(Self::Accrual),
            "LEASE" => Some(Self::Lease),
            _ => None,
        }
    }
}

/// What an occurrence posts — the periodic charge, or the reversal a
/// settlement writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OccurrenceKind {
    /// The periodic charge (depreciation/amortization/accrual/lease).
    Charge,
    /// The reversal a settlement writes (releases the balance account).
    Reversal,
}

impl OccurrenceKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Charge => "CHARGE",
            Self::Reversal => "REVERSAL",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "CHARGE" => Some(Self::Charge),
            "REVERSAL" => Some(Self::Reversal),
            _ => None,
        }
    }
}

/// Occurrence lifecycle — PENDING → POSTED | SUPERSEDED;
/// POSTED → REVERSED. POSTED/REVERSED/SUPERSEDED are terminal facts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OccurrenceStatus {
    /// Materialized, awaiting its posting command.
    Pending,
    /// Journal committed — immutable posted fact.
    Posted,
    /// The posting was later unwound by a reversal occurrence.
    Reversed,
    /// A newer schedule version replaced this unposted assumption —
    /// immutable history, never postable.
    Superseded,
}

impl OccurrenceStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Pending => "PENDING",
            Self::Posted => "POSTED",
            Self::Reversed => "REVERSED",
            Self::Superseded => "SUPERSEDED",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "PENDING" => Some(Self::Pending),
            "POSTED" => Some(Self::Posted),
            "REVERSED" => Some(Self::Reversed),
            "SUPERSEDED" => Some(Self::Superseded),
            _ => None,
        }
    }
}

/// `fa_assets.status`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AssetStatus {
    /// Facts registered, not yet capitalized (no depreciation posting).
    Registered,
    /// Capitalized — depreciation occurrences may post.
    Capitalized,
    /// Terminal — the disposal journal is committed.
    Disposed,
}

impl AssetStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Registered => "REGISTERED",
            Self::Capitalized => "CAPITALIZED",
            Self::Disposed => "DISPOSED",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "REGISTERED" => Some(Self::Registered),
            "CAPITALIZED" => Some(Self::Capitalized),
            "DISPOSED" => Some(Self::Disposed),
            _ => None,
        }
    }
}

/// `fa_deferrals.kind`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeferralKind {
    /// Prepaid expense amortized over its coverage.
    Prepaid,
    /// Accrued expense recognized over its coverage.
    Accrual,
}

impl DeferralKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Prepaid => "PREPAID",
            Self::Accrual => "ACCRUAL",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "PREPAID" => Some(Self::Prepaid),
            "ACCRUAL" => Some(Self::Accrual),
            _ => None,
        }
    }

    /// The subject kind its schedule belongs under.
    pub fn subject(&self) -> SubjectKind {
        match self {
            Self::Prepaid => SubjectKind::Prepaid,
            Self::Accrual => SubjectKind::Accrual,
        }
    }
}

/// `fa_deferrals.status`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeferralStatus {
    /// Occurrences remain postable.
    Active,
    /// Every charge occurrence posted — remaining balance is zero.
    Complete,
    /// A settlement reversal released the remaining/accrued balance.
    Settled,
}

impl DeferralStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Active => "ACTIVE",
            Self::Complete => "COMPLETE",
            Self::Settled => "SETTLED",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "ACTIVE" => Some(Self::Active),
            "COMPLETE" => Some(Self::Complete),
            "SETTLED" => Some(Self::Settled),
            _ => None,
        }
    }
}

/// `fa_schedules.status`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScheduleStatus {
    /// Occurrences remain postable.
    Active,
    /// Every charge occurrence posted (or none remain).
    Complete,
    /// The subject's lifecycle ended the schedule (disposal/settlement).
    Terminated,
}

impl ScheduleStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Active => "ACTIVE",
            Self::Complete => "COMPLETE",
            Self::Terminated => "TERMINATED",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "ACTIVE" => Some(Self::Active),
            "COMPLETE" => Some(Self::Complete),
            "TERMINATED" => Some(Self::Terminated),
            _ => None,
        }
    }
}

/// `fa_leases.status`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LeaseStatus {
    /// Contract facts captured; no schedule until activated.
    Registered,
    /// Schedule materialized through the enabled profile adapter.
    Active,
    /// Terminal.
    Terminated,
}

impl LeaseStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Registered => "REGISTERED",
            Self::Active => "ACTIVE",
            Self::Terminated => "TERMINATED",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "REGISTERED" => Some(Self::Registered),
            "ACTIVE" => Some(Self::Active),
            "TERMINATED" => Some(Self::Terminated),
            _ => None,
        }
    }
}

/// `fa_lease_profiles.status` — profiles are born DISABLED and only a
/// bound review + approval can enable them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProfileStatus {
    /// Unreviewed — never produces postings (FEATURE_UNAVAILABLE).
    Disabled,
    /// Specialist-reviewed fixture bound; the adapter may run.
    Enabled,
}

impl ProfileStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Disabled => "DISABLED",
            Self::Enabled => "ENABLED",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "DISABLED" => Some(Self::Disabled),
            "ENABLED" => Some(Self::Enabled),
            _ => None,
        }
    }
}

/// `fa_journal_links.link_kind`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkKind {
    /// The acquisition/capitalization journal.
    Acquisition,
    /// A periodic occurrence journal.
    Occurrence,
    /// An impairment adjustment journal.
    Impairment,
    /// A disposal unwind journal.
    Disposal,
    /// A settlement/write-off journal.
    Settlement,
}

impl LinkKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Acquisition => "ACQUISITION",
            Self::Occurrence => "OCCURRENCE",
            Self::Impairment => "IMPAIRMENT",
            Self::Disposal => "DISPOSAL",
            Self::Settlement => "SETTLEMENT",
        }
    }
}

/// `fa_events.event_kind` — the lane's append-only fact spine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventKind {
    /// Asset registered.
    AssetRegistered,
    /// Asset capitalized.
    AssetCapitalized,
    /// Asset impaired.
    AssetImpaired,
    /// Asset disposed.
    AssetDisposed,
    /// Deferral registered.
    DeferralRegistered,
    /// Deferral settled.
    DeferralSettled,
    /// Lease registered.
    LeaseRegistered,
    /// Lease activated.
    LeaseActivated,
    /// Profile created.
    ProfileCreated,
    /// Profile enabled.
    ProfileEnabled,
    /// Schedule revised (new version).
    ScheduleRevised,
    /// Occurrence posted.
    OccurrencePosted,
    /// Occurrence superseded by a new version.
    OccurrenceSuperseded,
    /// Schedule completed/terminated.
    ScheduleClosed,
}

impl EventKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::AssetRegistered => "ASSET_REGISTERED",
            Self::AssetCapitalized => "ASSET_CAPITALIZED",
            Self::AssetImpaired => "ASSET_IMPAIRED",
            Self::AssetDisposed => "ASSET_DISPOSED",
            Self::DeferralRegistered => "DEFERRAL_REGISTERED",
            Self::DeferralSettled => "DEFERRAL_SETTLED",
            Self::LeaseRegistered => "LEASE_REGISTERED",
            Self::LeaseActivated => "LEASE_ACTIVATED",
            Self::ProfileCreated => "PROFILE_CREATED",
            Self::ProfileEnabled => "PROFILE_ENABLED",
            Self::ScheduleRevised => "SCHEDULE_REVISED",
            Self::OccurrencePosted => "OCCURRENCE_POSTED",
            Self::OccurrenceSuperseded => "OCCURRENCE_SUPERSEDED",
            Self::ScheduleClosed => "SCHEDULE_CLOSED",
        }
    }
}

// ---------------------------------------------------------------------------
// Caller-facing specs
// ---------------------------------------------------------------------------

/// One asset component — componentized depreciation: each component
/// carries its own cost/residual/life and produces its own charge lines.
#[derive(Debug, Clone)]
pub struct ComponentSpec {
    pub code: String,
    pub description: String,
    pub cost: String,
    pub residual_value: String,
    pub useful_life_months: i32,
}

/// `assets.asset.register` input.
#[derive(Debug, Clone)]
pub struct AssetRegisterSpec {
    pub code: String,
    pub description: String,
    /// Free-form class label (e.g. `PPE`) — a register fact.
    pub asset_class: String,
    /// Provenance of the acquisition (e.g. `BILL`, `MANUAL`).
    pub acquisition_source_kind: String,
    pub acquisition_source_id: String,
    pub acquisition_date: AccountingDate,
    /// The date depreciation starts from — first of its month.
    pub capitalization_date: AccountingDate,
    pub location: String,
    pub custodian: String,
    /// Monetary_String — the balance-sheet cost basis.
    pub cost: String,
    /// Monetary_String residual (salvage) value.
    pub residual_value: String,
    pub currency: String,
    pub useful_life_months: i32,
    /// `STRAIGHT_LINE` only — anything else is FEATURE_UNAVAILABLE.
    pub method: String,
    /// The balance-sheet account the acquisition debits.
    pub asset_account: String,
    /// The expense account depreciation charges.
    pub expense_account: String,
    /// The contra-asset account depreciation credits.
    pub acc_dep_account: String,
    /// Componentized parts; when non-empty their costs must sum to `cost`.
    pub components: Vec<ComponentSpec>,
    pub correlation_id: Option<String>,
    pub causation_id: Option<String>,
}

/// `assets.asset.capitalize` input.
#[derive(Debug, Clone)]
pub struct CapitalizeSpec {
    pub asset_id: Uuid,
    /// The acquisition journal's posting date.
    pub accounting_date: AccountingDate,
    /// The account the acquisition credits (AP, clearing, equity…).
    pub clearing_account: String,
    /// Optional pinned FX rate version for currency-differing books.
    pub rate_version_id: Option<Uuid>,
    pub correlation_id: Option<String>,
    pub causation_id: Option<String>,
}

/// `assets.schedule.revise` input — the new assumptions for the unposted
/// tail. All money fields Monetary_String.
#[derive(Debug, Clone)]
pub struct ReviseSpec {
    pub schedule_id: Uuid,
    /// The bound P10 approval authorizing exactly this intent.
    pub approval_id: Uuid,
    /// New residual value (asset schedules only); `None` keeps the
    /// version's residual.
    pub residual_value: Option<String>,
    /// New remaining life/coverage in months; `None` keeps the current
    /// span's remaining months.
    pub remaining_months: Option<i32>,
    /// New total contract amount (deferrals only); `None` keeps it.
    pub total_amount: Option<String>,
    /// New periodic debit account; `None` keeps it.
    pub debit_account: Option<String>,
    /// New periodic credit account; `None` keeps it.
    pub credit_account: Option<String>,
    /// The first period the new version governs — must equal the computed
    /// first unposted period boundary (the approved intent is exact).
    pub effective_from: AccountingDate,
    pub reason: String,
    pub correlation_id: Option<String>,
    pub causation_id: Option<String>,
}

/// `assets.occurrence.post` input.
#[derive(Debug, Clone)]
pub struct OccurrencePostSpec {
    pub occurrence_id: Uuid,
    pub rate_version_id: Option<Uuid>,
    pub correlation_id: Option<String>,
    pub causation_id: Option<String>,
}

/// `assets.occurrence.post_due` input — posts every PENDING occurrence
/// with `accounting_date <= through_date` (the idempotent sweep).
#[derive(Debug, Clone)]
pub struct PostDueSpec {
    pub schedule_id: Uuid,
    pub through_date: AccountingDate,
    pub rate_version_id: Option<Uuid>,
    pub correlation_id: Option<String>,
    pub causation_id: Option<String>,
}

/// `assets.asset.impair` input — an approved impairment adjustment.
#[derive(Debug, Clone)]
pub struct ImpairSpec {
    pub asset_id: Uuid,
    /// Monetary_String loss amount.
    pub amount: String,
    pub accounting_date: AccountingDate,
    /// The impairment-loss account debited.
    pub loss_account: String,
    pub approval_id: Uuid,
    pub rate_version_id: Option<Uuid>,
    pub reason: String,
    pub correlation_id: Option<String>,
    pub causation_id: Option<String>,
}

/// `assets.asset.dispose` input — the approved disposal.
#[derive(Debug, Clone)]
pub struct DisposeSpec {
    pub asset_id: Uuid,
    pub disposal_date: AccountingDate,
    /// Monetary_String consideration received.
    pub proceeds: String,
    /// The account proceeds debit to (bank/receivable).
    pub proceeds_account: String,
    /// One account for the disposal gain (credit) or loss (debit).
    pub gain_loss_account: String,
    pub approval_id: Uuid,
    pub rate_version_id: Option<Uuid>,
    pub correlation_id: Option<String>,
    pub causation_id: Option<String>,
}

/// `assets.deferral.register` input.
#[derive(Debug, Clone)]
pub struct DeferralSpec {
    /// `PREPAID` | `ACCRUAL`.
    pub kind: String,
    pub code: String,
    pub description: String,
    /// The source contract/document provenance.
    pub source_kind: String,
    pub source_id: String,
    /// Monetary_String total contract amount.
    pub total_amount: String,
    pub currency: String,
    /// Coverage starts this date (first of its month).
    pub start_date: AccountingDate,
    /// Coverage span in months.
    pub period_months: i32,
    /// `STRAIGHT_LINE` only.
    pub allocation_basis: String,
    /// The balance account: prepaid asset / accrued liability.
    pub balance_account: String,
    /// The periodic expense/recognition account.
    pub expense_account: String,
    pub correlation_id: Option<String>,
    pub causation_id: Option<String>,
}

/// `assets.deferral.settle` input.
#[derive(Debug, Clone)]
pub struct SettleSpec {
    pub deferral_id: Uuid,
    pub accounting_date: AccountingDate,
    /// The contra account the reversal credits (accrual) / debits
    /// (prepaid write-off contra stays the expense account).
    pub contra_account: String,
    pub approval_id: Uuid,
    pub rate_version_id: Option<Uuid>,
    pub reason: String,
    pub correlation_id: Option<String>,
    pub causation_id: Option<String>,
}

/// `assets.lease.profile.create` input.
#[derive(Debug, Clone)]
pub struct LeaseProfileSpec {
    pub code: String,
    /// The adapter implementing this profile (`STRAIGHTLINE` only).
    pub adapter: String,
    /// The capability set the specialist fixture is claimed to review —
    /// e.g. `{"straightline_expense": true, "modifications": false}`.
    pub capabilities: serde_json::Value,
    pub description: String,
}

/// `assets.lease.profile.enable` input — bound approval + the specialist
/// review fixture binding.
#[derive(Debug, Clone)]
pub struct LeaseProfileEnableSpec {
    pub profile_id: Uuid,
    /// Evidence pointer to the reviewed fixture (modifications, term
    /// changes, discount-rate assumptions, early termination coverage).
    pub review_evidence_ref: String,
    /// sha256 hex digest of the reviewed fixture — binds exactly what the
    /// specialist reviewed so the enabled profile can't drift.
    pub review_digest: String,
    pub approval_id: Uuid,
}

/// `assets.lease.register` input — contract/cashflow facts only.
#[derive(Debug, Clone)]
pub struct LeaseSpec {
    pub code: String,
    pub description: String,
    pub lessor: String,
    /// Source contract/document reference.
    pub contract_ref: String,
    pub commencement_date: AccountingDate,
    /// Lease term in months (must be a multiple of
    /// `payment_frequency_months` for the STRAIGHTLINE adapter).
    pub term_months: i32,
    /// Monetary_String payment amount per frequency period.
    pub payment_amount: String,
    /// Months between payments (1 = monthly).
    pub payment_frequency_months: i32,
    /// Discount rate assumption (NUMERIC(18,8) string) — a recorded fact;
    /// the STRAIGHTLINE adapter does not price with it.
    pub discount_rate: String,
    pub currency: String,
    /// Feature flags the contract exercises — a lease whose features are
    /// outside the profile's reviewed `capabilities` cannot activate.
    /// `{modification, term_change, early_termination, variable_payments}`.
    pub features: serde_json::Value,
    /// The bound policy profile (may be bound while DISABLED — the gate
    /// is on activation).
    pub profile_id: Option<Uuid>,
    /// Periodic expense account (STRAIGHTLINE adapter).
    pub expense_account: String,
    /// Lease liability account (STRAIGHTLINE adapter).
    pub liability_account: String,
    pub correlation_id: Option<String>,
    pub causation_id: Option<String>,
}

/// `assets.lease.activate` input.
#[derive(Debug, Clone)]
pub struct LeaseActivateSpec {
    pub lease_id: Uuid,
}

// ---------------------------------------------------------------------------
// Row types (store layer)
// ---------------------------------------------------------------------------

/// One resolved charge line of a schedule version spec — the reviewed,
/// immutable per-period amount the grid materializes from.
#[derive(Debug, Clone)]
pub struct ChargeLine {
    /// Month covered `[period_start, period_end)` — always month-aligned.
    pub period_start: AccountingDate,
    pub period_end: AccountingDate,
    /// Exact 4dp amount in the spec currency.
    pub amount: rust_decimal::Decimal,
}

/// A `fa_assets` row.
#[derive(Debug, Clone)]
pub struct AssetRow {
    pub asset_id: Uuid,
    pub entity_id: Uuid,
    pub code: String,
    pub status: AssetStatus,
    pub cost: String,
    pub residual_value: String,
    pub currency: String,
    pub capitalization_date: AccountingDate,
    pub asset_account: String,
    pub expense_account: String,
    pub acc_dep_account: String,
    pub acquisition_journal_id: Option<Uuid>,
    pub disposal_journal_id: Option<Uuid>,
    pub row_version: i64,
}

/// A `fa_deferrals` row.
#[derive(Debug, Clone)]
pub struct DeferralRow {
    pub deferral_id: Uuid,
    pub entity_id: Uuid,
    pub kind: DeferralKind,
    pub code: String,
    pub status: DeferralStatus,
    pub total_amount: String,
    pub currency: String,
    pub start_date: AccountingDate,
    pub period_months: i32,
    pub balance_account: String,
    pub expense_account: String,
    pub row_version: i64,
}

/// A `fa_leases` row.
#[derive(Debug, Clone)]
pub struct LeaseRow {
    pub lease_id: Uuid,
    pub entity_id: Uuid,
    pub code: String,
    pub status: LeaseStatus,
    pub commencement_date: AccountingDate,
    pub term_months: i32,
    pub payment_amount: String,
    pub payment_frequency_months: i32,
    pub currency: String,
    pub features: serde_json::Value,
    pub profile_id: Option<Uuid>,
    pub expense_account: String,
    pub liability_account: String,
    pub schedule_id: Option<Uuid>,
    pub row_version: i64,
}

/// A `fa_lease_profiles` row.
#[derive(Debug, Clone)]
pub struct LeaseProfileRow {
    pub profile_id: Uuid,
    pub entity_id: Uuid,
    pub code: String,
    pub adapter: String,
    pub status: ProfileStatus,
    pub capabilities: serde_json::Value,
    pub row_version: i64,
}

/// A `fa_schedules` row.
#[derive(Debug, Clone)]
pub struct ScheduleRow {
    pub schedule_id: Uuid,
    pub entity_id: Uuid,
    pub subject_kind: SubjectKind,
    pub subject_id: Uuid,
    pub source_kind: String,
    pub status: ScheduleStatus,
    pub current_version: i64,
    pub row_version: i64,
}

/// A `fa_schedule_versions` row.
#[derive(Debug, Clone)]
pub struct ScheduleVersionRow {
    pub schedule_version_id: Uuid,
    pub schedule_id: Uuid,
    pub entity_id: Uuid,
    pub version: i64,
    pub effective_from: AccountingDate,
    pub method: String,
    /// The resolved assumption set: `charge_lines`, `debit_account`,
    /// `credit_account`, `currency`, plus the per-kind facts.
    pub spec: serde_json::Value,
    pub spec_digest: String,
    pub approval_id: Option<Uuid>,
}

/// A `fa_schedule_occurrences` row.
#[derive(Debug, Clone)]
pub struct OccurrenceRow {
    pub occurrence_id: Uuid,
    pub occurrence_key: String,
    pub schedule_id: Uuid,
    pub schedule_version_id: Uuid,
    pub entity_id: Uuid,
    pub book_id: Uuid,
    pub fiscal_period_id: Uuid,
    pub seq: i64,
    pub kind: OccurrenceKind,
    pub accounting_date: AccountingDate,
    pub amount: String,
    pub status: OccurrenceStatus,
    pub journal_id: Option<Uuid>,
    pub posted_command_id: Option<Uuid>,
}
