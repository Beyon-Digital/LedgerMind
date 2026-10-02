//! Candidate types the engine emits (handoff §12.2).
//!
//! A [`MatchCandidate`] is a *proposal*: a rule, a bounded set of
//! [`MatchAllocation`]s (subject ref + side + allocated amount + the
//! residual/version observed at generation), the signed `difference`
//! (Σ right − Σ left), a rank key, and a content-derived stable id.
//! Ranking proposes; [`super::validate_match`] accepts — ranking never
//! silently picks a winner.
//!
//! [`SubjectOutcome`] carries the per-anchor truth: what was proposed, how
//! much of the plausible window was evaluated, whether emission or search
//! truncated, and which requested rules were unsupported (N:N).

use std::collections::{BTreeMap, BTreeSet};

use rust_decimal::Decimal;

use super::types::{MatchRule, MatchTruth, ReconciliationSubject, Side, SubjectRef};
use crate::finance::context::Money;

/// One allocated member of a candidate.
///
/// `amount` is the proposed allocation (exact `Money`, same currency as the
/// subject, |amount| ≤ |observed_residual|, same sign — enforced at
/// construction and re-checked at validation). `observed_residual` and
/// `observed_version` pin what generation saw; validation compares them
/// against the current subjects.
#[derive(Debug, Clone, PartialEq)]
pub struct MatchAllocation {
    subject_ref: SubjectRef,
    side: Side,
    amount: Money,
    observed_residual: Money,
    observed_version: i64,
}

impl MatchAllocation {
    /// Build an allocation pinned to a subject's observed state.
    pub fn new(
        subject: &ReconciliationSubject,
        side: Side,
        amount: Money,
    ) -> Result<Self, super::error::MatchError> {
        if amount.currency() != subject.residual().currency() {
            return Err(super::error::MatchError::currency_mismatch());
        }
        if amount.is_zero() {
            return Err(super::error::MatchError::malformed(
                "zero_allocation_amount",
            ));
        }
        let (a, r) = (amount.amount(), subject.residual().amount());
        if a.is_sign_negative() != r.is_sign_negative() {
            return Err(super::error::MatchError::malformed(
                "allocation_sign_mismatch",
            ));
        }
        if a.abs() > r.abs() {
            return Err(super::error::MatchError::malformed(format!(
                "allocation_exceeds_residual:{}",
                subject.subject_ref().canonical()
            )));
        }
        Ok(Self {
            subject_ref: subject.subject_ref().clone(),
            side,
            amount,
            observed_residual: subject.residual(),
            observed_version: subject.source_version(),
        })
    }

    /// The subject this allocation consumes.
    pub fn subject_ref(&self) -> &SubjectRef {
        &self.subject_ref
    }

    /// Which side of the pair the subject came from.
    pub fn side(&self) -> Side {
        self.side
    }

    /// The allocated amount (exact).
    pub fn amount(&self) -> &Money {
        &self.amount
    }

    /// The residual the engine observed when it proposed this allocation.
    pub fn observed_residual(&self) -> &Money {
        &self.observed_residual
    }

    /// The source version the engine observed at generation.
    pub fn observed_version(&self) -> i64 {
        self.observed_version
    }
}

/// Deterministic rank key — better compares `Less` (sorts first).
///
/// Order: zero-difference candidates first, then more shared tokens, then
/// smaller date distance, then fewer members (simpler proposals first),
/// then the candidate id as a total-order tiebreak.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RankKey {
    /// Σ right − Σ left == 0.
    pub exact_amount: bool,
    /// Σ over members of |anchor tokens ∩ member tokens|.
    pub shared_tokens: u32,
    /// Σ over members of |effective-date distance to the anchor| (days).
    pub date_distance_days: i64,
    /// Total allocated members (anchor included).
    pub member_count: u32,
}

impl RankKey {
    /// Three-way comparison: `Less` = better rank.
    pub fn cmp_key(&self, other: &Self, self_id: &str, other_id: &str) -> std::cmp::Ordering {
        // exact first
        let ord = other.exact_amount.cmp(&self.exact_amount);
        if ord != std::cmp::Ordering::Equal {
            return ord;
        }
        // more shared tokens first
        let ord = other.shared_tokens.cmp(&self.shared_tokens);
        if ord != std::cmp::Ordering::Equal {
            return ord;
        }
        // smaller date distance first
        let ord = self.date_distance_days.cmp(&other.date_distance_days);
        if ord != std::cmp::Ordering::Equal {
            return ord;
        }
        // fewer members first
        let ord = self.member_count.cmp(&other.member_count);
        if ord != std::cmp::Ordering::Equal {
            return ord;
        }
        self_id.cmp(other_id)
    }
}

/// A proposed match: rule + allocations + recorded difference + rank +
/// stable content-derived id.
#[derive(Debug, Clone, PartialEq)]
pub struct MatchCandidate {
    candidate_id: String,
    rule: MatchRule,
    policy_id: String,
    policy_version: String,
    allocations: Vec<MatchAllocation>,
    /// Σ right.allocated − Σ left.allocated (signed, member currency).
    difference: Money,
    rank: RankKey,
}

impl MatchCandidate {
    /// Assemble a candidate from already-sorted allocations; the id is
    /// computed from content (see `digest::candidate_id`).
    pub fn new(
        rule: MatchRule,
        policy_id: &str,
        policy_version: &str,
        allocations: Vec<MatchAllocation>,
        difference: Money,
        rank: RankKey,
    ) -> Self {
        let mut c = Self {
            candidate_id: String::new(),
            rule,
            policy_id: policy_id.to_string(),
            policy_version: policy_version.to_string(),
            allocations,
            difference,
            rank,
        };
        c.candidate_id = super::digest::candidate_id(&c);
        c
    }

    /// Stable content-derived id (64-hex sha256).
    pub fn candidate_id(&self) -> &str {
        &self.candidate_id
    }

    /// The rule that produced this proposal.
    pub fn rule(&self) -> MatchRule {
        self.rule
    }

    /// The policy identity this candidate was generated under.
    pub fn policy_id(&self) -> &str {
        &self.policy_id
    }

    /// The policy revision bound into the id.
    pub fn policy_version(&self) -> &str {
        &self.policy_version
    }

    /// Allocated members, sorted by canonical subject ref.
    pub fn allocations(&self) -> &[MatchAllocation] {
        &self.allocations
    }

    /// Signed Σ right − Σ left in the member currency.
    pub fn difference(&self) -> &Money {
        &self.difference
    }

    /// The deterministic rank key.
    pub fn rank(&self) -> &RankKey {
        &self.rank
    }

    /// Sum of allocated amounts on one side (member currency).
    pub fn allocated_sum(&self, side: Side) -> Decimal {
        self.allocations
            .iter()
            .filter(|a| a.side() == side)
            .fold(Decimal::ZERO, |acc, a| acc + a.amount().amount())
    }
}

/// Per-anchor truth: proposals and honest negative results alike.
#[derive(Debug, Clone, PartialEq)]
pub struct SubjectOutcome {
    anchor: SubjectRef,
    anchor_side: Side,
    truth: MatchTruth,
    /// Candidates this anchor is a member of (as the anchoring side),
    /// rank-sorted, capped at `max_candidates_per_anchor`.
    candidates: Vec<MatchCandidate>,
    /// True when more candidates qualified than the cap emitted.
    truncated: bool,
    /// Plausible counterparts actually evaluated (after currency/sign/date
    /// filtering, capped by `window_size`).
    plausible_evaluated: usize,
    /// True when the plausible pool exceeded `window_size`.
    plausible_truncated: bool,
    /// Enabled rules that were not searched (ManyToMany) for this anchor.
    unsupported: Vec<MatchRule>,
}

impl SubjectOutcome {
    /// Construct an outcome; `candidates` must already be rank-sorted and
    /// capped by the caller.
    pub fn new(
        anchor: &ReconciliationSubject,
        anchor_side: Side,
        candidates: Vec<MatchCandidate>,
        truncated: bool,
        plausible_evaluated: usize,
        plausible_truncated: bool,
        unsupported: Vec<MatchRule>,
    ) -> Self {
        let truth = if candidates.is_empty() {
            if unsupported.is_empty() {
                MatchTruth::NoMatch
            } else {
                MatchTruth::Unsupported {
                    rule: unsupported[0],
                }
            }
        } else {
            MatchTruth::Proposed
        };
        Self {
            anchor: anchor.subject_ref().clone(),
            anchor_side,
            truth,
            candidates,
            truncated,
            plausible_evaluated,
            plausible_truncated,
            unsupported,
        }
    }

    /// The subject this outcome reports for.
    pub fn anchor(&self) -> &SubjectRef {
        &self.anchor
    }

    /// The side the anchor sits on.
    pub fn anchor_side(&self) -> Side {
        self.anchor_side
    }

    /// The typed truth — `Proposed` / `NoMatch` / `Unsupported{rule}`.
    pub fn truth(&self) -> &MatchTruth {
        &self.truth
    }

    /// Rank-sorted candidates proposed for this anchor (empty when the
    /// truth is NoMatch/Unsupported).
    pub fn candidates(&self) -> &[MatchCandidate] {
        &self.candidates
    }

    /// True when the anchor had more qualifying candidates than emitted.
    pub fn truncated(&self) -> bool {
        self.truncated
    }

    /// How many plausible counterparts the bounded search evaluated.
    pub fn plausible_evaluated(&self) -> usize {
        self.plausible_evaluated
    }

    /// True when the plausible pool exceeded the index window.
    pub fn plausible_truncated(&self) -> bool {
        self.plausible_truncated
    }

    /// Rules requested but not searched for this anchor.
    pub fn unsupported(&self) -> &[MatchRule] {
        &self.unsupported
    }
}

/// The whole generation result: a content-keyed map of every emitted
/// candidate plus the per-anchor outcomes.
#[derive(Debug, Clone, PartialEq)]
pub struct CandidateSet {
    policy_id: String,
    policy_version: String,
    /// candidate_id → candidate.
    candidates: BTreeMap<String, MatchCandidate>,
    /// One per input subject, ordered by canonical ref.
    outcomes: Vec<SubjectOutcome>,
    /// Digest over all emitted candidate ids — a single value callers can
    /// diff to detect any model change.
    model_digest: String,
}

impl CandidateSet {
    /// Assemble the set; `candidates` are keyed by their computed ids and
    /// the model digest is derived from the sorted id set.
    pub fn new(
        policy_id: &str,
        policy_version: &str,
        candidates: Vec<MatchCandidate>,
        outcomes: Vec<SubjectOutcome>,
    ) -> Self {
        let map: BTreeMap<String, MatchCandidate> = candidates
            .into_iter()
            .map(|c| (c.candidate_id().to_string(), c))
            .collect();
        let ids: BTreeSet<String> = map.keys().cloned().collect();
        Self {
            policy_id: policy_id.to_string(),
            policy_version: policy_version.to_string(),
            candidates: map,
            outcomes,
            model_digest: super::digest::model_digest(&ids),
        }
    }

    /// All emitted candidates keyed by candidate id.
    pub fn candidates(&self) -> &BTreeMap<String, MatchCandidate> {
        &self.candidates
    }

    /// Per-anchor truths, one per input subject (canonical order).
    pub fn outcomes(&self) -> &[SubjectOutcome] {
        &self.outcomes
    }

    /// Digest over the emitted candidate-id set.
    pub fn model_digest(&self) -> &str {
        &self.model_digest
    }

    /// The policy identity this set was generated under.
    pub fn policy_id(&self) -> &str {
        &self.policy_id
    }

    /// The policy revision this set was generated under.
    pub fn policy_version(&self) -> &str {
        &self.policy_version
    }
}
