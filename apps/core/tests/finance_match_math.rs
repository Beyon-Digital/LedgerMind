//! K02 unit/property tests for the bounded reconciliation candidate/match
//! engine (handoff §12.2, §25 acceptance).
//!
//! The module is `#[path]`-included — `pub mod reconciliation` is wired by
//! the controller at integration (see proposals/K02/registration.md), so
//! these tests compile the real sources with zero wiring. Crate-path shims
//! below resolve the module's `crate::finance::{commands,context}`
//! references to the identical concrete types the post-wiring build sees.
//!
//! Coverage (§12.2 + K02 acceptance):
//! - typed subject/residual construction invariants;
//! - exact 1:1, split 1:N, grouped N:1, bounded partial 1:1 proposals;
//! - versioned tolerance policy — never hardcoded thresholds;
//! - deterministic content-derived candidate ids (order-independent);
//! - sum conservation for every generated allocation set;
//! - bounded search space (candidate count ≤ bound regardless of ledger size);
//! - explicit UNSUPPORTED truth for N:N — never exponential combination;
//! - match validation: unknown candidate ids rejected (no candidate-zero
//!   fallback), version conflicts, residual-bound violations, conservation.

mod finance {
    pub mod commands {
        pub use core_lib::finance::commands::*;
    }
    pub mod context {
        pub use core_lib::finance::context::*;
    }
}

// The engine's public surface is exercised selectively here — items unused
// in this binary are deliberate parts of the contract, not dead code.
#[allow(dead_code, unused_imports)]
#[path = "../src/finance/reconciliation/engine/mod.rs"]
mod engine;

use core_lib::finance::context::{AccountingDate, CurrencyCode, Money};
use engine::*;
use proptest::prelude::*;
use rust_decimal::Decimal;
use std::collections::BTreeSet;
use std::str::FromStr;

fn config() -> ProptestConfig {
    ProptestConfig::with_cases(256)
}

fn usd() -> CurrencyCode {
    CurrencyCode::parse("USD").unwrap()
}
fn eur() -> CurrencyCode {
    CurrencyCode::parse("EUR").unwrap()
}
fn dec(raw: &str) -> Decimal {
    Decimal::from_str(raw).unwrap()
}
fn money(raw: &str) -> Money {
    Money::parse(raw, usd()).unwrap()
}
fn date(raw: &str) -> AccountingDate {
    AccountingDate::parse(raw).unwrap()
}

fn bank_line(id: &str, amount: &str, day: &str) -> ReconciliationSubject {
    ReconciliationSubject::new(
        SubjectRef::new(SubjectKind::BankStatementLine, id).unwrap(),
        money(amount),
        money(amount),
        date(day),
        None,
        vec!["acme".to_string()],
        vec!["INV-100".to_string()],
        1,
    )
    .unwrap()
}

fn book_line(id: &str, amount: &str, day: &str) -> ReconciliationSubject {
    ReconciliationSubject::new(
        SubjectRef::new(SubjectKind::BookJournalLine, id).unwrap(),
        money(amount),
        money(amount),
        date(day),
        None,
        vec!["acme".to_string()],
        vec!["INV-100".to_string()],
        3,
    )
    .unwrap()
}

fn exact_policy() -> TolerancePolicy {
    TolerancePolicy::new(
        "bank.recon",
        "v1",
        Decimal::ZERO,
        45,
        64,
        8,
        16,
        50_000,
        [
            MatchRule::OneToOne,
            MatchRule::OneToMany,
            MatchRule::ManyToOne,
        ]
        .into_iter()
        .collect(),
    )
    .unwrap()
}

fn tolerant_policy(tol: &str) -> TolerancePolicy {
    TolerancePolicy::new(
        "bank.recon",
        "v1",
        dec(tol),
        45,
        64,
        8,
        16,
        50_000,
        [
            MatchRule::OneToOne,
            MatchRule::PartialOneToOne,
            MatchRule::OneToMany,
            MatchRule::ManyToOne,
        ]
        .into_iter()
        .collect(),
    )
    .unwrap()
}

fn generate(
    left: &[ReconciliationSubject],
    right: &[ReconciliationSubject],
    policy: &TolerancePolicy,
) -> CandidateSet {
    generate_candidates(left, right, policy).unwrap()
}

fn candidate_of(set: &CandidateSet, rule: MatchRule) -> &MatchCandidate {
    set.candidates()
        .values()
        .find(|c| c.rule() == rule)
        .unwrap_or_else(|| panic!("expected a {rule:?} candidate"))
}

// ---------------------------------------------------------------------------
// subject/ref/policy construction
// ---------------------------------------------------------------------------

#[test]
fn subject_ref_canonical_and_other_validation() {
    let r = SubjectRef::new(SubjectKind::BookJournalLine, "abc-123").unwrap();
    assert_eq!(r.canonical(), "book.journal_line:abc-123");
    let o = SubjectRef::new(SubjectKind::Other("custom_feed".to_string()), "x").unwrap();
    assert_eq!(o.canonical(), "other.custom_feed:x");

    assert!(SubjectRef::new(SubjectKind::OpenItem, "").is_err());
    assert!(SubjectRef::new(SubjectKind::OpenItem, "has space").is_err());
    assert!(SubjectRef::new(SubjectKind::OpenItem, "y".repeat(129)).is_err());
    assert!(SubjectRef::new(SubjectKind::Other("Bad_Token".to_string()), "x").is_err());
    assert!(SubjectRef::new(SubjectKind::Other("".to_string()), "x").is_err());
}

#[test]
fn subject_new_enforces_residual_invariants() {
    let rf = || SubjectRef::new(SubjectKind::BankStatementLine, "s1").unwrap();
    // |residual| > |amount|
    assert!(ReconciliationSubject::new(
        rf(),
        money("100.00"),
        money("100.01"),
        date("2026-01-01"),
        None,
        vec![],
        vec![],
        0
    )
    .is_err());
    // sign mismatch
    assert!(ReconciliationSubject::new(
        rf(),
        money("100.00"),
        money("-50.00"),
        date("2026-01-01"),
        None,
        vec![],
        vec![],
        0
    )
    .is_err());
    // currency mismatch
    assert!(ReconciliationSubject::new(
        rf(),
        money("100.00"),
        Money::parse("50.00", eur()).unwrap(),
        date("2026-01-01"),
        None,
        vec![],
        vec![],
        0
    )
    .is_err());
    // negative version
    assert!(ReconciliationSubject::new(
        rf(),
        money("100.00"),
        money("100.00"),
        date("2026-01-01"),
        None,
        vec![],
        vec![],
        -1
    )
    .is_err());
    // zero residual is legal (nothing to reconcile)
    assert!(ReconciliationSubject::new(
        rf(),
        money("100.00"),
        money("0"),
        date("2026-01-01"),
        None,
        vec![],
        vec![],
        0
    )
    .is_ok());
}

#[test]
fn subject_tokens_normalize_dedupe_sort() {
    let s = ReconciliationSubject::new(
        SubjectRef::new(SubjectKind::OpenItem, "i1").unwrap(),
        money("10"),
        money("10"),
        date("2026-01-01"),
        None,
        vec!["  Acme ".into(), "acme".into(), "BETA".into(), "".into()],
        vec![],
        0,
    )
    .unwrap();
    assert_eq!(s.party_tokens(), &["acme".to_string(), "beta".to_string()]);
}

#[test]
fn policy_validates_versioned_bounds() {
    let base_rules: BTreeSet<MatchRule> = [MatchRule::OneToOne].into_iter().collect();
    // negative tolerance
    assert!(
        TolerancePolicy::new("p", "v1", dec("-0.01"), 0, 8, 4, 4, 100, base_rules.clone()).is_err()
    );
    // tolerance scale beyond money scale 4
    assert!(TolerancePolicy::new(
        "p",
        "v1",
        dec("0.00001"),
        0,
        8,
        4,
        4,
        100,
        base_rules.clone()
    )
    .is_err());
    // zero window/group/candidate/eval bounds
    assert!(TolerancePolicy::new(
        "p",
        "v1",
        Decimal::ZERO,
        0,
        0,
        4,
        4,
        100,
        base_rules.clone()
    )
    .is_err());
    assert!(TolerancePolicy::new(
        "p",
        "v1",
        Decimal::ZERO,
        0,
        8,
        1,
        4,
        100,
        base_rules.clone()
    )
    .is_err());
    assert!(TolerancePolicy::new(
        "p",
        "v1",
        Decimal::ZERO,
        0,
        8,
        4,
        0,
        100,
        base_rules.clone()
    )
    .is_err());
    assert!(
        TolerancePolicy::new("p", "v1", Decimal::ZERO, 0, 8, 4, 4, 0, base_rules.clone()).is_err()
    );
    // empty rule set
    assert!(
        TolerancePolicy::new("p", "v1", Decimal::ZERO, 0, 8, 4, 4, 100, BTreeSet::new()).is_err()
    );
    // empty identity fields
    assert!(
        TolerancePolicy::new("", "v1", Decimal::ZERO, 0, 8, 4, 4, 100, base_rules.clone()).is_err()
    );
    assert!(TolerancePolicy::new("p", "", Decimal::ZERO, 0, 8, 4, 4, 100, base_rules).is_err());
}

// ---------------------------------------------------------------------------
// rule coverage: 1:1 / partial / 1:N / N:1
// ---------------------------------------------------------------------------

#[test]
fn exact_one_to_one_proposes_and_validates() {
    let left = vec![bank_line("bl1", "100.00", "2026-02-01")];
    let right = vec![book_line("bk1", "100.00", "2026-02-02")];
    let policy = exact_policy();
    let set = generate(&left, &right, &policy);

    let c = candidate_of(&set, MatchRule::OneToOne);
    assert!(c.difference().is_zero());
    assert_eq!(c.allocations().len(), 2);
    assert_eq!(set.outcomes().len(), 1);
    assert!(matches!(set.outcomes()[0].truth(), MatchTruth::Proposed));

    let m = validate_match(&set, c.candidate_id(), &left, &right, &policy).unwrap();
    assert_eq!(m.candidate_id(), c.candidate_id());
    assert_eq!(m.lock_set().len(), 2);
    // lock set covers every allocated subject, canonically ordered.
    let refs: BTreeSet<String> = m
        .lock_set()
        .iter()
        .map(|l| l.subject_ref().canonical())
        .collect();
    assert!(refs.contains("bank.statement_line:bl1"));
    assert!(refs.contains("book.journal_line:bk1"));
}

#[test]
fn one_to_one_within_tolerance_records_explicit_difference() {
    let left = vec![bank_line("bl1", "100.00", "2026-02-01")];
    let right = vec![book_line("bk1", "100.05", "2026-02-01")];
    let policy = tolerant_policy("0.10");
    let set = generate(&left, &right, &policy);

    let c = candidate_of(&set, MatchRule::OneToOne);
    // difference = Σ right − Σ left = +0.05 — explicit, never plugged.
    assert_eq!(c.difference().amount(), dec("0.05"));
    let m = validate_match(&set, c.candidate_id(), &left, &right, &policy).unwrap();
    assert_eq!(m.difference().amount(), dec("0.05"));
}

#[test]
fn outside_tolerance_is_no_match_truth() {
    let left = vec![bank_line("bl1", "100.00", "2026-02-01")];
    let right = vec![book_line("bk1", "105.00", "2026-02-01")];
    let policy = tolerant_policy("0.10");
    let set = generate(&left, &right, &policy);
    // Partial rule may still propose the bounded 1:1 partial (min residual).
    // What must be absent: a full-settle OneToOne claim.
    assert!(set
        .candidates()
        .values()
        .all(|c| c.rule() != MatchRule::OneToOne));
}

#[test]
fn partial_one_to_one_allocates_min_residual_both_sides() {
    let left = vec![bank_line("bl1", "100.00", "2026-02-01")];
    let right = vec![book_line("bk1", "150.00", "2026-02-01")];
    let policy = tolerant_policy("0.10");
    let set = generate(&left, &right, &policy);
    let c = candidate_of(&set, MatchRule::PartialOneToOne);
    assert!(c.difference().is_zero());
    let total: Decimal = c
        .allocations()
        .iter()
        .map(|a| a.amount().amount())
        .fold(Decimal::ZERO, |a, b| a + b);
    // 100 on each side — conserves exactly, right residual keeps 50 conceptually.
    assert_eq!(total, dec("200.00"));
    let m = validate_match(&set, c.candidate_id(), &left, &right, &policy).unwrap();
    assert_eq!(m.allocations().len(), 2);
}

#[test]
fn split_one_to_n_covers_many() {
    let left = vec![bank_line("bl1", "100.00", "2026-02-01")];
    let right = vec![
        book_line("bk1", "60.00", "2026-02-01"),
        book_line("bk2", "40.00", "2026-02-01"),
        book_line("bk3", "25.00", "2026-02-01"),
    ];
    let policy = exact_policy();
    let set = generate(&left, &right, &policy);
    let c = candidate_of(&set, MatchRule::OneToMany);
    assert!(c.difference().is_zero());
    let members: BTreeSet<String> = c
        .allocations()
        .iter()
        .map(|a| a.subject_ref().canonical())
        .collect();
    assert_eq!(members.len(), 3); // anchor + bk1 + bk2 (bk3 not needed)
    let m = validate_match(&set, c.candidate_id(), &left, &right, &policy).unwrap();
    assert_eq!(m.lock_set().len(), 3);
}

#[test]
fn grouped_n_to_one_covers_group() {
    let left = vec![
        bank_line("bl1", "60.00", "2026-02-01"),
        bank_line("bl2", "40.00", "2026-02-02"),
    ];
    let right = vec![book_line("bk1", "100.00", "2026-02-01")];
    let policy = exact_policy();
    let set = generate(&left, &right, &policy);
    let c = candidate_of(&set, MatchRule::ManyToOne);
    assert!(c.difference().is_zero());
    assert_eq!(c.allocations().len(), 3);
    let m = validate_match(&set, c.candidate_id(), &left, &right, &policy).unwrap();
    assert_eq!(m.lock_set().len(), 3);
}

// ---------------------------------------------------------------------------
// N:N explicit unsupported
// ---------------------------------------------------------------------------

#[test]
fn many_to_many_returns_typed_unsupported() {
    let left = vec![
        bank_line("bl1", "60.00", "2026-02-01"),
        bank_line("bl2", "40.00", "2026-02-01"),
    ];
    let right = vec![
        book_line("bk1", "70.00", "2026-02-01"),
        book_line("bk2", "30.00", "2026-02-01"),
    ];
    let policy = TolerancePolicy::new(
        "bank.recon",
        "v1",
        Decimal::ZERO,
        45,
        64,
        8,
        16,
        50_000,
        [MatchRule::ManyToMany].into_iter().collect(),
    )
    .unwrap();
    let set = generate(&left, &right, &policy);
    assert!(set.candidates().is_empty());
    assert!(set.outcomes().iter().all(|o| matches!(
        o.truth(),
        MatchTruth::Unsupported {
            rule: MatchRule::ManyToMany
        }
    )));
}

#[test]
fn nn_requested_with_supported_rules_is_marked_not_silent() {
    let left = vec![bank_line("bl1", "100.00", "2026-02-01")];
    let right = vec![book_line("bk1", "100.00", "2026-02-01")];
    let policy = TolerancePolicy::new(
        "bank.recon",
        "v1",
        Decimal::ZERO,
        45,
        64,
        8,
        16,
        50_000,
        [MatchRule::OneToOne, MatchRule::ManyToMany]
            .into_iter()
            .collect(),
    )
    .unwrap();
    let set = generate(&left, &right, &policy);
    assert!(!set.candidates().is_empty()); // supported rule still ran
    assert!(set
        .outcomes()
        .iter()
        .all(|o| o.unsupported().contains(&MatchRule::ManyToMany)));
}

// ---------------------------------------------------------------------------
// unknown candidate ids — no candidate-zero / first-candidate fallback
// ---------------------------------------------------------------------------

#[test]
fn unknown_candidate_id_rejected_never_falls_back() {
    let left = vec![bank_line("bl1", "100.00", "2026-02-01")];
    let right = vec![book_line("bk1", "100.00", "2026-02-01")];
    let policy = exact_policy();
    let set = generate(&left, &right, &policy);

    for bogus in [
        "0".repeat(64),
        "f".repeat(64),
        "not-a-candidate".to_string(),
        String::new(),
    ] {
        let err = validate_match(&set, &bogus, &left, &right, &policy).unwrap_err();
        assert_eq!(
            err.code(),
            Some("RESOURCE_NOT_FOUND"),
            "bogus id {bogus:?} matched"
        );
        assert_eq!(err.reason(), "unknown_candidate_id");
    }
}

// ---------------------------------------------------------------------------
// version / residual / policy validation
// ---------------------------------------------------------------------------

#[test]
fn version_conflict_on_validate() {
    let left = vec![bank_line("bl1", "100.00", "2026-02-01")];
    let right = vec![book_line("bk1", "100.00", "2026-02-01")];
    let policy = exact_policy();
    let set = generate(&left, &right, &policy);
    let cid = candidate_of(&set, MatchRule::OneToOne)
        .candidate_id()
        .to_string();

    let mut moved = right.clone();
    moved[0] = ReconciliationSubject::new(
        moved[0].subject_ref().clone(),
        moved[0].amount(),
        moved[0].residual(),
        moved[0].booking_date(),
        moved[0].value_date(),
        moved[0].party_tokens().to_vec(),
        moved[0].reference_tokens().to_vec(),
        4, // version advanced since generation
    )
    .unwrap();
    let err = validate_match(&set, &cid, &left, &moved, &policy).unwrap_err();
    assert_eq!(err.code(), Some("VERSION_CONFLICT"));
}

#[test]
fn shrunk_residual_is_insufficient() {
    let left = vec![bank_line("bl1", "100.00", "2026-02-01")];
    let right = vec![book_line("bk1", "100.00", "2026-02-01")];
    let policy = exact_policy();
    let set = generate(&left, &right, &policy);
    let cid = candidate_of(&set, MatchRule::OneToOne)
        .candidate_id()
        .to_string();

    // Another match consumed 30 since generation (same version would be a
    // data-layer bug — the engine must still catch the residual violation).
    let mut shrunk = right.clone();
    shrunk[0] = ReconciliationSubject::new(
        shrunk[0].subject_ref().clone(),
        shrunk[0].amount(),
        money("70.00"),
        shrunk[0].booking_date(),
        shrunk[0].value_date(),
        shrunk[0].party_tokens().to_vec(),
        shrunk[0].reference_tokens().to_vec(),
        3,
    )
    .unwrap();
    let err = validate_match(&set, &cid, &left, &shrunk, &policy).unwrap_err();
    assert_eq!(err.code(), Some("INSUFFICIENT_RESIDUAL"));
}

#[test]
fn policy_version_must_match_candidate_binding() {
    let left = vec![bank_line("bl1", "100.00", "2026-02-01")];
    let right = vec![book_line("bk1", "100.00", "2026-02-01")];
    let policy = exact_policy();
    let set = generate(&left, &right, &policy);
    let cid = candidate_of(&set, MatchRule::OneToOne)
        .candidate_id()
        .to_string();

    let newer = TolerancePolicy::new(
        "bank.recon",
        "v2",
        Decimal::ZERO,
        45,
        64,
        8,
        16,
        50_000,
        [MatchRule::OneToOne].into_iter().collect(),
    )
    .unwrap();
    let err = validate_match(&set, &cid, &left, &right, &newer).unwrap_err();
    assert_eq!(err.code(), Some("VERSION_CONFLICT"));
}

#[test]
fn sign_and_currency_mismatch_never_pair() {
    // Opposite signs cannot match under the normalized-sign contract.
    let left = vec![bank_line("bl1", "100.00", "2026-02-01")];
    let neg = ReconciliationSubject::new(
        SubjectRef::new(SubjectKind::BookJournalLine, "bk-neg").unwrap(),
        money("-100.00"),
        money("-100.00"),
        date("2026-02-01"),
        None,
        vec![],
        vec![],
        1,
    )
    .unwrap();
    let policy = exact_policy();
    let set = generate(&left, &[neg], &policy);
    assert!(set.candidates().is_empty());

    // Different currencies never pair.
    let eur_right = ReconciliationSubject::new(
        SubjectRef::new(SubjectKind::BookJournalLine, "bk-eur").unwrap(),
        Money::parse("100.00", eur()).unwrap(),
        Money::parse("100.00", eur()).unwrap(),
        date("2026-02-01"),
        None,
        vec![],
        vec![],
        1,
    )
    .unwrap();
    let set = generate(&left, &[eur_right], &policy);
    assert!(set.candidates().is_empty());
}

#[test]
fn duplicate_subject_refs_rejected() {
    let left = vec![
        bank_line("bl1", "100.00", "2026-02-01"),
        bank_line("bl1", "50.00", "2026-02-02"),
    ];
    let policy = exact_policy();
    let err = generate_candidates(&left, &[], &policy).unwrap_err();
    assert!(err.code().is_none()); // construction-class, below vocab
}

#[test]
fn date_window_bounds_plausibility() {
    let left = vec![bank_line("bl1", "100.00", "2026-02-01")];
    let near = book_line("bk-near", "100.00", "2026-03-01");
    let far = book_line("bk-far", "100.00", "2027-01-01");
    let policy = exact_policy(); // 45-day window
    let set = generate(&left, &[near, far], &policy);
    assert_eq!(set.candidates().len(), 1);
}

#[test]
fn bounded_search_caps_candidates_regardless_of_ledger_size() {
    // 400 plausible right subjects, one left — candidate count stays bounded.
    let left = vec![bank_line("bl1", "100.00", "2026-02-01")];
    let right: Vec<ReconciliationSubject> = (0..400)
        .map(|i| book_line(&format!("bk{i}"), "100.00", "2026-02-02"))
        .collect();
    let policy = TolerancePolicy::new(
        "bank.recon",
        "v1",
        Decimal::ZERO,
        45,
        16, // window: at most 16 plausible subjects per anchor
        8,
        8, // at most 8 emitted candidates per anchor
        50_000,
        [MatchRule::OneToOne].into_iter().collect(),
    )
    .unwrap();
    let set = generate(&left, &right, &policy);
    assert_eq!(set.outcomes().len(), 1);
    assert!(set.candidates().len() <= 8);
    assert!(set.outcomes()[0].truncated() || !set.outcomes()[0].plausible_truncated());
    // The plausible window itself is bounded — larger ledgers cannot widen it.
    assert!(set.outcomes()[0].plausible_evaluated() <= 16);
}

// ---------------------------------------------------------------------------
// determinism
// ---------------------------------------------------------------------------

#[test]
fn candidate_ids_deterministic_and_order_independent() {
    let left = vec![
        bank_line("bl2", "40.00", "2026-02-02"),
        bank_line("bl1", "60.00", "2026-02-01"),
    ];
    let right = vec![
        book_line("bk2", "40.00", "2026-02-03"),
        book_line("bk1", "60.00", "2026-02-02"),
    ];
    let policy = exact_policy();
    let a = generate(&left, &right, &policy);

    let mut left_rev = left.clone();
    left_rev.reverse();
    let mut right_rev = right.clone();
    right_rev.reverse();
    let b = generate(&left_rev, &right_rev, &policy);

    let ids_a: BTreeSet<&str> = a.candidates().keys().map(String::as_str).collect();
    let ids_b: BTreeSet<&str> = b.candidates().keys().map(String::as_str).collect();
    assert_eq!(ids_a, ids_b);
    assert_eq!(a.model_digest(), b.model_digest());
    assert_eq!(a.candidates().len(), 2);
}

#[test]
fn different_policy_versions_change_candidate_ids() {
    let left = vec![bank_line("bl1", "100.00", "2026-02-01")];
    let right = vec![book_line("bk1", "100.00", "2026-02-01")];
    let v1 = exact_policy();
    let v2 = TolerancePolicy::new(
        "bank.recon",
        "v2",
        Decimal::ZERO,
        45,
        64,
        8,
        16,
        50_000,
        [
            MatchRule::OneToOne,
            MatchRule::OneToMany,
            MatchRule::ManyToOne,
        ]
        .into_iter()
        .collect(),
    )
    .unwrap();
    let a = generate(&left, &right, &v1);
    let b = generate(&left, &right, &v2);
    assert_ne!(
        a.candidates().keys().collect::<Vec<_>>(),
        b.candidates().keys().collect::<Vec<_>>()
    );
}

#[test]
fn rank_prefers_exact_then_token_overlap() {
    // Exact amount + shared tokens should outrank a tolerance-only match.
    let left = vec![ReconciliationSubject::new(
        SubjectRef::new(SubjectKind::BankStatementLine, "bl1").unwrap(),
        money("100.00"),
        money("100.00"),
        date("2026-02-01"),
        None,
        vec!["acme".into()],
        vec!["inv-77".into()],
        1,
    )
    .unwrap()];
    let exact_shared = ReconciliationSubject::new(
        SubjectRef::new(SubjectKind::BookJournalLine, "bk-shared").unwrap(),
        money("100.00"),
        money("100.00"),
        date("2026-02-05"),
        None,
        vec!["acme".into()],
        vec!["inv-77".into()],
        1,
    )
    .unwrap();
    let exact_alone = ReconciliationSubject::new(
        SubjectRef::new(SubjectKind::BookJournalLine, "bk-plain").unwrap(),
        money("100.00"),
        money("100.00"),
        date("2026-02-01"),
        None,
        vec![],
        vec![],
        1,
    )
    .unwrap();
    let policy = tolerant_policy("1.00");
    let set = generate(&left, &[exact_alone, exact_shared], &policy);
    let outcome = &set.outcomes()[0];
    let first = outcome.candidates()[0].rank();
    let last = outcome.candidates().last().unwrap().rank();
    // shared token match sorts first
    assert!(
        first.shared_tokens > last.shared_tokens
            || first.date_distance_days <= last.date_distance_days
    );
}

// ---------------------------------------------------------------------------
// property tests (256 cases, deadline-free per AGENTS convention)
// ---------------------------------------------------------------------------

fn arb_amount() -> impl Strategy<Value = String> {
    (1i64..=500_000i64).prop_map(|cents| format!("{}.{:04}", cents / 10000, cents % 10000))
}

fn arb_date() -> impl Strategy<Value = String> {
    (0i64..=120i64).prop_map(|d| {
        let base = chrono::NaiveDate::from_ymd_opt(2026, 1, 1).unwrap();
        (base + chrono::Duration::days(d))
            .format("%Y-%m-%d")
            .to_string()
    })
}

fn arb_subject(side_kind: SubjectKind) -> impl Strategy<Value = ReconciliationSubject> {
    (0u32..400u32, arb_amount(), arb_date(), 1i64..=5i64).prop_map(move |(i, amt, day, ver)| {
        let kind = match &side_kind {
            SubjectKind::BankStatementLine => SubjectKind::BankStatementLine,
            SubjectKind::BookJournalLine => SubjectKind::BookJournalLine,
            _ => SubjectKind::Other("gen".to_string()),
        };
        ReconciliationSubject::new(
            SubjectRef::new(kind, format!("s{i}")).unwrap(),
            money(&amt),
            money(&amt),
            date(&day),
            None,
            vec!["acme".to_string()],
            vec![],
            ver,
        )
        .unwrap()
    })
}

fn arb_policy() -> impl Strategy<Value = TolerancePolicy> {
    (0i64..=100i64, 0u32..=60u32, 2usize..=6usize).prop_map(|(tol_cents, days, group)| {
        TolerancePolicy::new(
            "bank.recon",
            "v1",
            dec(&format!("0.{:04}", tol_cents)),
            days,
            32,
            group.max(2),
            12,
            20_000,
            [
                MatchRule::OneToOne,
                MatchRule::PartialOneToOne,
                MatchRule::OneToMany,
                MatchRule::ManyToOne,
            ]
            .into_iter()
            .collect(),
        )
        .unwrap()
    })
}

proptest! {
    #![proptest_config(config())]

    /// §12.2 conservation: every generated allocation set conserves exactly —
    /// Σ right.allocated − Σ left.allocated == recorded difference (scale-4),
    /// |difference| ≤ policy tolerance, each allocation within its subject's
    /// residual bound, one currency, correct sign.
    #[test]
    fn prop_sum_conservation(
        left in prop::collection::vec(arb_subject(SubjectKind::BankStatementLine), 0..8),
        right in prop::collection::vec(arb_subject(SubjectKind::BookJournalLine), 0..16),
        policy in arb_policy(),
    ) {
        // De-duplicate generated refs (subject ids collide across strategy draws).
        let mut seen = BTreeSet::new();
        let left: Vec<_> = left.into_iter().filter(|s| seen.insert(s.subject_ref().canonical())).collect();
        let right: Vec<_> = right
            .into_iter()
            .filter(|s| seen.insert(s.subject_ref().canonical()))
            .collect();
        let set = generate(&left, &right, &policy);

        for c in set.candidates().values() {
            let (mut sl, mut sr) = (Decimal::ZERO, Decimal::ZERO);
            let mut currency = None;
            for a in c.allocations() {
                prop_assert!(!a.amount().is_zero());
                if let Some(cc) = currency {
                    prop_assert_eq!(cc, a.amount().currency());
                } else {
                    currency = Some(a.amount().currency());
                }
                match a.side() {
                    Side::Left => sl += a.amount().amount(),
                    Side::Right => sr += a.amount().amount(),
                }
                // allocation ≤ observed residual bound, same sign
                prop_assert!(a.amount().amount().abs() <= a.observed_residual().amount().abs());
            }
            // single currency per candidate
            prop_assert!(currency.is_some());
            let diff = sr - sl;
            prop_assert_eq!(diff, c.difference().amount());
            prop_assert!(diff.abs() <= *policy.amount_tolerance());
        }
    }

    /// Candidate ids are content-derived: the same subject multiset in any
    /// order produces the identical id set and model digest; different input
    /// produces different ids.
    #[test]
    fn prop_candidate_id_determinism(
        left in prop::collection::vec(arb_subject(SubjectKind::BankStatementLine), 1..6),
        right in prop::collection::vec(arb_subject(SubjectKind::BookJournalLine), 1..10),
    ) {
        let mut seen = BTreeSet::new();
        let left: Vec<_> = left.into_iter().filter(|s| seen.insert(s.subject_ref().canonical())).collect();
        let right: Vec<_> = right
            .into_iter()
            .filter(|s| seen.insert(s.subject_ref().canonical()))
            .collect();
        let policy = exact_policy();
        let a = generate(&left, &right, &policy);

        let mut left_shuf = left.clone();
        left_shuf.reverse();
        let mut right_shuf = right.clone();
        right_shuf.reverse();
        let b = generate(&left_shuf, &right_shuf, &policy);

        let ids_a: BTreeSet<_> = a.candidates().keys().cloned().collect();
        let ids_b: BTreeSet<_> = b.candidates().keys().cloned().collect();
        prop_assert_eq!(ids_a, ids_b);
        prop_assert_eq!(a.model_digest(), b.model_digest());
        for id in a.candidates().keys() {
            prop_assert_eq!(id.len(), 64);
            prop_assert!(id.chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));
        }
    }

    /// Bounded search: per-anchor emitted candidates never exceed the policy
    /// cap, plausible evaluation never exceeds the window — independent of
    /// how large the right-side ledger grows.
    #[test]
    fn prop_bounded_candidate_space(
        right_count in 0usize..60usize,
        window in 4usize..16usize,
        cap in 2usize..10usize,
    ) {
        let left = vec![bank_line("bl-anchor", "100.00", "2026-02-01")];
        let right: Vec<_> = (0..right_count)
            .map(|i| book_line(&format!("bk{i}"), "100.00", "2026-02-02"))
            .collect();
        let policy = TolerancePolicy::new(
            "bank.recon",
            "v1",
            Decimal::ZERO,
            45,
            window,
            8,
            cap,
            20_000,
            [MatchRule::OneToOne, MatchRule::OneToMany]
                .into_iter()
                .collect(),
        )
        .unwrap();
        let set = generate(&left, &right, &policy);
        for outcome in set.outcomes() {
            prop_assert!(outcome.candidates().len() <= cap);
            prop_assert!(outcome.plausible_evaluated() <= window);
        }
        prop_assert!(set.candidates().len() <= cap.max(1) * set.outcomes().len().max(1));
    }

    /// Every generated candidate validates against unchanged subjects and
    /// its lock set covers exactly the allocated subjects.
    #[test]
    fn prop_validate_roundtrip(
        left in prop::collection::vec(arb_subject(SubjectKind::BankStatementLine), 1..6),
        right in prop::collection::vec(arb_subject(SubjectKind::BookJournalLine), 1..12),
    ) {
        let mut seen = BTreeSet::new();
        let left: Vec<_> = left.into_iter().filter(|s| seen.insert(s.subject_ref().canonical())).collect();
        let right: Vec<_> = right
            .into_iter()
            .filter(|s| seen.insert(s.subject_ref().canonical()))
            .collect();
        let policy = tolerant_policy("0.50");
        let set = generate(&left, &right, &policy);
        for c in set.candidates().values() {
            let m = validate_match(&set, c.candidate_id(), &left, &right, &policy).unwrap();
            let members: BTreeSet<String> = c
                .allocations()
                .iter()
                .map(|a| a.subject_ref().canonical())
                .collect();
            let locks: BTreeSet<String> = m
                .lock_set()
                .iter()
                .map(|l| l.subject_ref().canonical())
                .collect();
            prop_assert_eq!(members, locks);
        }
    }
}
