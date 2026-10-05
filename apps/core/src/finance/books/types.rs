//! Types for the secondary-books lane (E02): command names, the
//! source→book treatment vocabulary, caller-facing spec inputs, and the
//! row structs the store layer persists.
//!
//! The posting payload contract stays Monetary_String/NUMERIC(28,4) — all
//! amount fields arrive and render as exact strings, never binary floats.

use std::collections::BTreeMap;

use uuid::Uuid;

use crate::finance::context::{AccountingDate, BookKind, BookLifecycle, CurrencyCode};

/// The contract version every books command binds (`command-envelope.md`).
pub const CONTRACT_V1: u32 = 1;

/// Operation names — the `command_type` each receipt binds.
pub mod command {
    /// Create a SECONDARY book in `DRAFT` (currency + policy version
    /// declared up front; activation happens only through
    /// [`INITIALIZE`](Self::INITIALIZE)).
    pub const SECONDARY_CREATE: &str = "books.secondary.create";
    /// Create one immutable treatment-map version with its rules.
    pub const MAP_CREATE: &str = "books.map.create";
    /// Flip a map version DRAFT → ACTIVE (the prior ACTIVE version for the
    /// same source kind retires in the same transaction).
    pub const MAP_ACTIVATE: &str = "books.map.activate";
    /// Post one business source through its treatment map — one journal
    /// per mapped book inside a single atomic transaction.
    pub const BATCH_POST: &str = "books.batch.post";
    /// Post a book-only adjustment journal into one SECONDARY book.
    pub const ADJUSTMENT_POST: &str = "books.adjustment.post";
    /// Run a declared opening procedure for a SECONDARY book under its
    /// bound approval — writes the opening journal and activates the book.
    pub const INITIALIZE: &str = "books.initialize";

    /// Command-identity derivation for a batch's secondary leg (primary
    /// legs derive under `journal.post` — they are P07 journals).
    pub const SECONDARY_LEG: &str = "books.leg.secondary";
}

/// `events.event_type` for secondary-book journals — recorded in the event
/// store (the accounting truth, ADR-03) but deliberately NOT one of the
/// types `ledger::projections` projects, so a secondary journal never
/// touches `chart_of_accounts.current_balance`, `projected_ledger_entries`,
/// or `tax_postings` (the legacy read surface stays PRIMARY-only).
/// Alias of the dispatch registry's canonical constant — single definition
/// lives in `ledger::projections` (HC03).
pub const SECONDARY_BOOK_JOURNAL_ENTRY: &str =
    crate::ledger::projections::SECONDARY_BOOK_JOURNAL_ENTRY;

/// Effect kinds this lane records on its receipts (the ledger event and
/// book journal kinds reuse the P07 vocabulary — same row types).
pub mod effect_kind {
    /// The appended `events` row.
    pub const LEDGER_EVENT: &str = "LEDGER_EVENT";
    /// The produced `book_journals` row.
    pub const BOOK_JOURNAL: &str = "BOOK_JOURNAL";
    /// The `book_effect_sources` provenance row.
    pub const EFFECT_SOURCE: &str = "BOOK_EFFECT_SOURCE";
    /// The created `books` row.
    pub const BOOK: &str = "BOOK";
    /// The `book_treatment_maps` row.
    pub const TREATMENT_MAP: &str = "TREATMENT_MAP";
    /// The `book_initializations` row.
    pub const INITIALIZATION: &str = "BOOK_INITIALIZATION";
}

/// A per-book treatment — how the shared source lines project into one
/// book (§14.2: "explicit per-book treatment profiles").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Treatment {
    /// Same account numbers as the source lines (amounts convert into the
    /// book's currency when it differs).
    Mirror,
    /// `account_map` substitutes source account numbers before conversion.
    Remap,
    /// The journal is built from the book-only adjustment lines the
    /// request supplies for this book (already in the book's currency) —
    /// the source lines do not project into it.
    Adjust,
}

impl Treatment {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Mirror => "MIRROR",
            Self::Remap => "REMAP",
            Self::Adjust => "ADJUST",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "MIRROR" => Some(Self::Mirror),
            "REMAP" => Some(Self::Remap),
            "ADJUST" => Some(Self::Adjust),
            _ => None,
        }
    }
}

/// A source/batch line as the caller supplies it — Monetary_String amounts
/// in the source currency (or the book's currency for `ADJUST`,
/// adjustment, and initialization lines). Exactly one side is positive.
#[derive(Debug, Clone)]
pub struct SourceLine {
    pub account_number: String,
    pub debit: String,
    pub credit: String,
    pub dimension_set_id: Option<Uuid>,
}

/// `books.secondary.create` input.
#[derive(Debug, Clone)]
pub struct SecondaryBookSpec {
    /// Stable business code, unique within the entity (e.g. "IFRS").
    pub code: String,
    pub name: String,
    /// The book's own currency (ISO 4217) — distinct from the entity's
    /// functional currency for a foreign-currency book.
    pub currency: String,
    /// Accounting-policy version label this book projects under
    /// (e.g. "ifrs-2024").
    pub policy_version: String,
}

/// One rule of a treatment map — the per-book treatment profile.
#[derive(Debug, Clone)]
pub struct TreatmentRuleSpec {
    pub book_id: Uuid,
    pub ordinal: i32,
    /// `MIRROR` | `REMAP` | `ADJUST` (see [`Treatment`]).
    pub treatment: String,
    /// `REMAP` only: `{source_account_number: book_account_number}`;
    /// unmapped numbers pass through unchanged.
    pub account_map: BTreeMap<String, String>,
}

/// `books.map.create` input — one immutable version.
#[derive(Debug, Clone)]
pub struct TreatmentMapSpec {
    /// The business source kind this map treats (e.g. `MANUAL_JOURNAL`).
    pub source_kind: String,
    /// Explicit version number; `(entity, source_kind, version)` is unique.
    pub version: i32,
    pub name: String,
    pub description: String,
    pub rules: Vec<TreatmentRuleSpec>,
}

/// `books.map.activate` input.
#[derive(Debug, Clone)]
pub struct MapActivateSpec {
    pub treatment_map_id: Uuid,
}

/// `books.batch.post` input — one business source projected through its
/// active (or pinned) treatment map into every mapped book, atomically.
#[derive(Debug, Clone)]
pub struct BatchSpec {
    pub source_kind: String,
    pub source_id: String,
    pub accounting_date: AccountingDate,
    pub description: String,
    /// Currency the `source_lines` amounts are expressed in.
    pub source_currency: String,
    /// The shared source lines — the business truth, never duplicated
    /// per book (the treatment projects effects from it).
    pub source_lines: Vec<SourceLine>,
    /// Pin a specific map version; `None` resolves the ACTIVE map for
    /// `(entity, source_kind)`.
    pub treatment_map_id: Option<Uuid>,
    /// Optional pinned FX rate version for every conversion in the batch.
    pub rate_version_id: Option<Uuid>,
    /// Book-only adjustment lines for `ADJUST` rules, keyed by book id —
    /// already expressed in that book's currency.
    pub adjustment_lines: BTreeMap<Uuid, Vec<SourceLine>>,
    pub correlation_id: Option<String>,
    pub causation_id: Option<String>,
}

/// `books.adjustment.post` input — a book-only adjustment journal.
#[derive(Debug, Clone)]
pub struct AdjustmentSpec {
    /// The SECONDARY book this adjustment posts into.
    pub book_id: Uuid,
    pub accounting_date: AccountingDate,
    pub description: String,
    /// Lines already in the book's currency.
    pub lines: Vec<SourceLine>,
    /// Optional provenance link — defaults record `BOOK_ADJUSTMENT` with
    /// the journal's own identity as the source id.
    pub source_kind: Option<String>,
    pub source_id: Option<String>,
    pub correlation_id: Option<String>,
    pub causation_id: Option<String>,
}

/// `books.initialize` input — a declared opening procedure.
#[derive(Debug, Clone)]
pub struct InitializeSpec {
    /// The DRAFT SECONDARY book to open and activate.
    pub book_id: Uuid,
    /// Declared conversion/opening procedure label (e.g.
    /// `DECLARED_OPENING`).
    pub procedure: String,
    pub procedure_version: String,
    /// Evidence pointer to the reviewed opening manifest (e.g. the trial
    /// balance export reference) — the opening state is declared, never
    /// copied from primary balances.
    pub source_ref: String,
    /// Date the opening journal posts at — the covering fiscal period on
    /// the new book must exist and be OPEN.
    pub opening_date: AccountingDate,
    /// Declared opening lines in the book's currency; must balance.
    /// An empty set is allowed for a book that opens with no balances.
    pub opening_lines: Vec<SourceLine>,
    /// The bound P10 approval covering this exact intent (its
    /// `bound_digest` must equal the canonical payload digest).
    pub approval_id: Uuid,
    pub correlation_id: Option<String>,
    pub causation_id: Option<String>,
}

/// A book row joined with its E02 attributes (`currency`, `policy_version`).
#[derive(Debug, Clone)]
pub struct BookProfile {
    pub id: Uuid,
    pub entity_id: Uuid,
    pub code: String,
    pub name: String,
    pub kind: BookKind,
    pub lifecycle: BookLifecycle,
    pub version: i32,
    /// `NULL` on pre-E02 PRIMARY rows — callers fall back to the entity's
    /// functional currency.
    pub currency: Option<CurrencyCode>,
    pub policy_version: Option<String>,
}

/// One `book_treatment_maps` row.
#[derive(Debug, Clone)]
pub struct TreatmentMap {
    pub treatment_map_id: Uuid,
    pub entity_id: Uuid,
    pub source_kind: String,
    pub version: i32,
    pub status: MapStatus,
    pub name: String,
    pub description: String,
    pub row_version: i64,
}

/// Treatment-map lifecycle — DRAFT → ACTIVE → RETIRED (the row guard
/// enforces the edges; at most one ACTIVE per `(entity, source_kind)`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MapStatus {
    Draft,
    Active,
    Retired,
}

impl MapStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Draft => "DRAFT",
            Self::Active => "ACTIVE",
            Self::Retired => "RETIRED",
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

/// One `book_treatment_rules` row.
#[derive(Debug, Clone)]
pub struct TreatmentRule {
    pub rule_id: Uuid,
    pub treatment_map_id: Uuid,
    pub book_id: Uuid,
    pub ordinal: i32,
    pub treatment: Treatment,
    /// `REMAP`: source account number → this book's account number.
    pub account_map: BTreeMap<String, String>,
}
