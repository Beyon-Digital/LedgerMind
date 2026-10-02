//! Typed reconciliation subjects and truths (handoff §12.2).
//!
//! A [`ReconciliationSubject`] is the engine's view of one ledger artefact —
//! a bank statement line, a book journal line, an open invoice — reduced to
//! the fields matching needs: reference, amount/currency, dates, party and
//! reference tokens, source version, and the **available residual** (the
//! not-yet-reconciled portion). Adapters normalize sign so that matching
//! items carry the same signed direction (e.g. statement amounts signed
//! debit-negative / credit-positive and book lines likewise); two subjects
//! pair only when their residuals share a sign.
//!
//! Construction is fail-fast and invariant-preserving: residual must be a
//! sub-amount of amount (same currency, same sign, |residual| ≤ |amount|).

use std::collections::BTreeSet;
use std::fmt;

use super::error::MatchError;
use crate::finance::context::{AccountingDate, CurrencyCode, Money};

/// Which side of a reconciliation pair a subject came from.
///
/// Domain-agnostic: the caller decides which slices map to left/right
/// (statement vs book, invoice vs payment). The engine treats them
/// symmetrically except for rule anchoring.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Side {
    /// Left slice (by convention, e.g. bank statement lines).
    Left,
    /// Right slice (by convention, e.g. book journal lines).
    Right,
}

impl Side {
    /// Machine code used in digests and logs.
    pub fn code(self) -> &'static str {
        match self {
            Side::Left => "left",
            Side::Right => "right",
        }
    }

    /// The opposite side.
    pub fn opposite(self) -> Side {
        match self {
            Side::Left => Side::Right,
            Side::Right => Side::Left,
        }
    }
}

impl fmt::Display for Side {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())
    }
}

/// The kind of ledger artefact a [`SubjectRef`] points at.
///
/// `Other` holds a forward-compatible domain token validated to
/// `[a-z0-9_.]{1,64}` (stable tokens — a new kind is onboarded by naming it,
/// never by serializing ad-hoc strings).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SubjectKind {
    /// A posted book journal line (`apps/core` `journal_lines`).
    BookJournalLine,
    /// An open item awaiting application (invoice, bill, credit note).
    OpenItem,
    /// An imported bank statement line.
    BankStatementLine,
    /// Forward-compatible slot for domain-specific kinds, canonically
    /// namespaced as `other.<token>`.
    Other(String),
}

impl SubjectKind {
    /// The stable domain token used in canonical refs and digests.
    /// `Other` namespaces under `other.` so a custom token can never
    /// collide with the built-in vocabulary.
    pub fn token(&self) -> String {
        match self {
            SubjectKind::BookJournalLine => "book.journal_line".to_string(),
            SubjectKind::OpenItem => "open_item".to_string(),
            SubjectKind::BankStatementLine => "bank.statement_line".to_string(),
            SubjectKind::Other(token) => format!("other.{token}"),
        }
    }

    fn validate_other(token: &str) -> Result<(), MatchError> {
        let ok = !token.is_empty()
            && token.len() <= 64
            && token
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '.' || c == '_');
        if ok {
            Ok(())
        } else {
            Err(MatchError::malformed(format!(
                "subject_kind_token_invalid:{token}"
            )))
        }
    }
}

/// A domain-agnostic pointer to a ledger artefact: `{kind}:{id}`.
///
/// Validation mirrors `context::DimensionRef`: non-empty id ≤128 chars, no
/// ASCII whitespace (a canonical ref must be paste-safe and digest-stable —
/// it joins the candidate-id preimage).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SubjectRef {
    kind: SubjectKind,
    id: String,
}

impl SubjectRef {
    /// Construct a validated reference.
    pub fn new(kind: SubjectKind, id: impl Into<String>) -> Result<Self, MatchError> {
        let id = id.into();
        if let SubjectKind::Other(token) = &kind {
            SubjectKind::validate_other(token)?;
        }
        if id.is_empty() || id.len() > 128 || id.chars().any(|c| c.is_ascii_whitespace()) {
            return Err(MatchError::malformed("subject_ref_id_invalid"));
        }
        Ok(Self { kind, id })
    }

    /// The artefact kind.
    pub fn kind(&self) -> &SubjectKind {
        &self.kind
    }

    /// The kind-local artefact id.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// Canonical `"{kind}:{id}"` form — ordering, dedupe, and digests all
    /// key on this string.
    pub fn canonical(&self) -> String {
        format!("{}:{}", self.kind.token(), self.id)
    }

    /// The kind token used inside canonical refs (`other.<token>` for
    /// custom kinds).
    pub fn kind_token(&self) -> String {
        self.kind.token()
    }
}

impl fmt::Display for SubjectRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.canonical())
    }
}

/// Normalizes a free-form party/reference token: ASCII lowercase + trim.
/// Punctuation is preserved — normalization is about comparison stability,
/// not stemming.
fn normalize_token(raw: &str) -> String {
    raw.trim().to_ascii_lowercase()
}

/// One ledger artefact presented to the engine for matching.
///
/// `source_version` is the optimistic-concurrency version of the underlying
/// row the adapter read; `residual` is the not-yet-reconciled portion of
/// `amount`. Both are bound into generated candidate ids and re-checked at
/// validation: any drift invalidates the candidate (§12.2).
#[derive(Debug, Clone, PartialEq)]
pub struct ReconciliationSubject {
    subject_ref: SubjectRef,
    amount: Money,
    residual: Money,
    booking_date: AccountingDate,
    value_date: Option<AccountingDate>,
    party_tokens: Vec<String>,
    reference_tokens: Vec<String>,
    source_version: i64,
}

impl ReconciliationSubject {
    /// Construct a validated subject. Fails on the residual invariants —
    /// a subject that violates them is malformed input, not a match problem.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        subject_ref: SubjectRef,
        amount: Money,
        residual: Money,
        booking_date: AccountingDate,
        value_date: Option<AccountingDate>,
        party_tokens: Vec<String>,
        reference_tokens: Vec<String>,
        source_version: i64,
    ) -> Result<Self, MatchError> {
        if amount.currency() != residual.currency() {
            return Err(MatchError::malformed(format!(
                "residual_currency_mismatch:{}",
                subject_ref.canonical()
            )));
        }
        let (a, r) = (amount.amount(), residual.amount());
        let (neg_a, neg_r) = (a.is_sign_negative(), r.is_sign_negative());
        if a.is_zero() {
            return Err(MatchError::malformed(format!(
                "zero_amount_subject:{}",
                subject_ref.canonical()
            )));
        }
        if neg_a != neg_r && !r.is_zero() {
            return Err(MatchError::malformed(format!(
                "residual_sign_mismatch:{}",
                subject_ref.canonical()
            )));
        }
        if r.abs() > a.abs() {
            return Err(MatchError::malformed(format!(
                "residual_exceeds_amount:{}",
                subject_ref.canonical()
            )));
        }
        if source_version < 0 {
            return Err(MatchError::malformed(format!(
                "negative_source_version:{}",
                subject_ref.canonical()
            )));
        }
        Ok(Self {
            subject_ref,
            amount,
            residual,
            booking_date,
            value_date,
            party_tokens: normalize_tokens(party_tokens),
            reference_tokens: normalize_tokens(reference_tokens),
            source_version,
        })
    }

    /// Canonical pointer back to the artefact.
    pub fn subject_ref(&self) -> &SubjectRef {
        &self.subject_ref
    }

    /// The artefact's full amount (signed, adapter-normalized).
    pub fn amount(&self) -> Money {
        self.amount
    }

    /// The not-yet-reconciled portion still available for matching.
    pub fn residual(&self) -> Money {
        self.residual
    }

    /// The date the artefact was recorded.
    pub fn booking_date(&self) -> AccountingDate {
        self.booking_date
    }

    /// The value/settlement date when known.
    pub fn value_date(&self) -> Option<AccountingDate> {
        self.value_date
    }

    /// The date matching ranks and windows on: `value_date` when present,
    /// else `booking_date`.
    pub fn effective_date(&self) -> AccountingDate {
        self.value_date.unwrap_or(self.booking_date)
    }

    /// Normalized (lowercase, deduped, sorted) party tokens.
    pub fn party_tokens(&self) -> &[String] {
        &self.party_tokens
    }

    /// Normalized reference tokens (remittance references, memos, invoice
    /// numbers).
    pub fn reference_tokens(&self) -> &[String] {
        &self.reference_tokens
    }

    /// Union of party + reference tokens — what ranking and subset pruning
    /// score on.
    pub fn all_tokens(&self) -> BTreeSet<&str> {
        self.party_tokens
            .iter()
            .chain(self.reference_tokens.iter())
            .map(String::as_str)
            .collect()
    }

    /// Optimistic-concurrency version of the source row.
    pub fn source_version(&self) -> i64 {
        self.source_version
    }

    /// The subject's currency.
    pub fn currency(&self) -> CurrencyCode {
        self.amount.currency()
    }

    /// Number of distinct tokens shared with another subject.
    pub fn shared_token_count(&self, other: &ReconciliationSubject) -> u32 {
        let mine = self.all_tokens();
        other
            .all_tokens()
            .iter()
            .filter(|t| mine.contains(**t))
            .count() as u32
    }

    /// |days| between effective dates.
    pub fn date_distance(&self, other: &ReconciliationSubject) -> i64 {
        (self.effective_date().naive() - other.effective_date().naive())
            .num_days()
            .abs()
    }
}

fn normalize_tokens(tokens: Vec<String>) -> Vec<String> {
    let set: BTreeSet<String> = tokens
        .into_iter()
        .map(|t| normalize_token(&t))
        .filter(|t| !t.is_empty())
        .collect();
    set.into_iter().collect()
}

/// The bounded match rules the engine proposes under (§12.2).
///
/// `ManyToMany` exists only as an explicit truth: a policy may list it in
/// `enabled_rules`, and the engine then reports typed
/// [`MatchTruth::Unsupported`] for it — it is never searched.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MatchRule {
    /// One left subject ↔ one right subject, residuals within tolerance.
    OneToOne,
    /// One left ↔ one right with unequal residuals: allocates the smaller
    /// residual on both sides, leaving a residual remainder open (partial
    /// application). Difference is always zero.
    PartialOneToOne,
    /// One left subject ↔ a bounded subset of right subjects (split).
    OneToMany,
    /// A bounded subset of left subjects ↔ one right subject (grouped).
    ManyToOne,
    /// General N:N over a ledger — explicitly unsupported; never searched.
    ManyToMany,
}

impl MatchRule {
    /// Stable machine code (digests, errors, logs).
    pub fn code(self) -> &'static str {
        match self {
            MatchRule::OneToOne => "ONE_TO_ONE",
            MatchRule::PartialOneToOne => "PARTIAL_ONE_TO_ONE",
            MatchRule::OneToMany => "ONE_TO_MANY",
            MatchRule::ManyToOne => "MANY_TO_ONE",
            MatchRule::ManyToMany => "MANY_TO_MANY",
        }
    }

    /// Whether the rule is searched (ManyToMany is not — typed truth only).
    pub fn is_supported(self) -> bool {
        self != MatchRule::ManyToMany
    }
}

impl fmt::Display for MatchRule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())
    }
}

/// The typed per-anchor answer the engine returns — proposals and
/// non-proposals alike are truths, never "silently empty".
#[derive(Debug, Clone, PartialEq)]
pub enum MatchTruth {
    /// At least one candidate was proposed for this anchor.
    Proposed,
    /// The bounded search completed; nothing within tolerance was found.
    NoMatch,
    /// The anchor asked for a rule the engine does not search (N:N) —
    /// carries the unsupported rule.
    Unsupported {
        /// The rule that was not searched.
        rule: MatchRule,
    },
}
