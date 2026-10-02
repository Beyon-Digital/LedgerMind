//! Match validation — the engine's check, consumed later by K03's
//! commit transaction (handoff §12.2).
//!
//! Validation re-verifies a proposed candidate against the *current*
//! subjects the caller loaded, then returns the lock set the transaction
//! must take: for every allocated member, the subject ref, the expected
//! source version, and a residual digest the row must still match. The
//! engine touches no persistence; K03's unit-of-work executes the locks.
//!
//! Checks, in order:
//! 1. policy binding — the candidate pins the policy identity; a different
//!    `policy_id`/`policy_version` is a `VERSION_CONFLICT`;
//! 2. candidate membership — an id the model never emitted is
//!    `RESOURCE_NOT_FOUND` / `unknown_candidate_id`. There is NO fallback:
//!    the engine never substitutes candidate zero, a first candidate, or a
//!    "closest" guess for an unknown selection;
//! 3. subject presence — every allocated member must exist in the current
//!    subject set;
//! 4. version — `source_version` must equal what generation observed;
//! 5. residual bound — the current residual must still cover the
//!    allocation (same sign, |current| ≥ |allocated|) per currency;
//! 6. sum conservation — Σ right − Σ left must reproduce the recorded
//!    difference exactly, in a single currency.

use std::collections::BTreeMap;

use rust_decimal::Decimal;

use super::candidates::{CandidateSet, MatchAllocation};
use super::digest::subject_residual_digest;
use super::error::MatchError;
use super::policy::TolerancePolicy;
use super::types::{ReconciliationSubject, Side, SubjectRef};
use crate::finance::context::Money;

/// One lock row K03's transaction must take — `(subject_ref,
/// expected_version, residual_digest)` — the row's optimistic-concurrency
/// triple. If any moved, the accept must abort and the caller regenerates.
#[derive(Debug, Clone, PartialEq)]
pub struct SubjectLock {
    subject_ref: SubjectRef,
    expected_version: i64,
    residual_digest: String,
}

impl SubjectLock {
    /// The subject to lock.
    pub fn subject_ref(&self) -> &SubjectRef {
        &self.subject_ref
    }

    /// The source version the row must still hold.
    pub fn expected_version(&self) -> i64 {
        self.expected_version
    }

    /// sha256 digest over (ref, residual, version) — the residual content
    /// the row must still carry.
    pub fn residual_digest(&self) -> &str {
        &self.residual_digest
    }
}

/// A candidate that passed validation against the current subject set —
/// the verified allocations, the recorded difference, and the lock set.
#[derive(Debug, Clone, PartialEq)]
pub struct ValidatedMatch {
    candidate_id: String,
    allocations: Vec<MatchAllocation>,
    difference: Money,
    lock_set: Vec<SubjectLock>,
    policy_id: String,
    policy_version: String,
}

impl ValidatedMatch {
    /// The validated candidate id.
    pub fn candidate_id(&self) -> &str {
        &self.candidate_id
    }

    /// The verified allocations (canonically ordered).
    pub fn allocations(&self) -> &[MatchAllocation] {
        &self.allocations
    }

    /// Signed Σ right − Σ left in the member currency.
    pub fn difference(&self) -> &Money {
        &self.difference
    }

    /// The lock set K03's transaction must take — one row per allocated
    /// subject, canonically ordered.
    pub fn lock_set(&self) -> &[SubjectLock] {
        &self.lock_set
    }

    /// The policy identity the match validated under.
    pub fn policy_id(&self) -> &str {
        &self.policy_id
    }

    /// The policy revision the match validated under.
    pub fn policy_version(&self) -> &str {
        &self.policy_version
    }
}

/// Validate a selected candidate against the current subjects.
///
/// `model` is the [`CandidateSet`] the id was selected from;
/// `current_left`/`current_right` are the subjects loaded fresh for the
/// accepting transaction. Returns [`ValidatedMatch`] — allocations +
/// difference + the lock set — or a typed [`MatchError`].
pub fn validate_match(
    model: &CandidateSet,
    candidate_id: &str,
    current_left: &[ReconciliationSubject],
    current_right: &[ReconciliationSubject],
    policy: &TolerancePolicy,
) -> Result<ValidatedMatch, MatchError> {
    // 1. The candidate binds the exact policy identity it was generated
    //    under — validating under a different revision is meaningless.
    if model.policy_id() != policy.policy_id() || model.policy_version() != policy.policy_version()
    {
        return Err(MatchError::policy_version_mismatch());
    }
    // 2. Unknown ids are rejected outright — NEVER a fallback to
    //    candidate zero / first / "closest" (§12.2 hard rule).
    let candidate = model
        .candidates()
        .get(candidate_id)
        .ok_or_else(MatchError::unknown_candidate_id)?;

    let current: BTreeMap<String, &ReconciliationSubject> = current_left
        .iter()
        .chain(current_right.iter())
        .map(|s| (s.subject_ref().canonical(), s))
        .collect();

    // 3–5. Every allocated member must still exist, hold its observed
    //      version, and have residual headroom for the allocation.
    let mut currency = None;
    for alloc in candidate.allocations() {
        let canon = alloc.subject_ref().canonical();
        let subject = current
            .get(&canon)
            .ok_or_else(|| MatchError::subject_missing(&canon))?;
        if alloc.amount().currency() != subject.residual().currency() {
            return Err(MatchError::currency_mismatch());
        }
        if let Some(c) = currency {
            if c != alloc.amount().currency() {
                return Err(MatchError::currency_mismatch());
            }
        } else {
            currency = Some(alloc.amount().currency());
        }
        if subject.source_version() != alloc.observed_version() {
            return Err(MatchError::version_conflict(
                &canon,
                alloc.observed_version(),
                subject.source_version(),
            ));
        }
        let (a, r) = (alloc.amount().amount(), subject.residual().amount());
        let covers =
            !r.is_zero() && r.is_sign_negative() == a.is_sign_negative() && r.abs() >= a.abs();
        if !covers {
            return Err(MatchError::insufficient_residual(&canon));
        }
    }

    // 6. Conservation recomputed against the current subjects: Σ right −
    //    Σ left must equal the recorded difference exactly (the members'
    //    own residuals — not a recomputation of amounts).
    let (mut sum_left, mut sum_right) = (Decimal::ZERO, Decimal::ZERO);
    for alloc in candidate.allocations() {
        match alloc.side() {
            Side::Left => {
                sum_left = sum_left
                    .checked_add(alloc.amount().amount())
                    .ok_or_else(MatchError::arithmetic_overflow)?;
            }
            Side::Right => {
                sum_right = sum_right
                    .checked_add(alloc.amount().amount())
                    .ok_or_else(MatchError::arithmetic_overflow)?;
            }
        }
    }
    let recomputed = sum_right
        .checked_sub(sum_left)
        .ok_or_else(MatchError::arithmetic_overflow)?;
    if recomputed != candidate.difference().amount() {
        return Err(MatchError::conservation_violation(format!(
            "difference_mismatch:{recomputed}!={}",
            candidate.difference().amount()
        )));
    }

    // Lock set: one row per allocated subject, canonically ordered.
    let locks: BTreeMap<String, SubjectLock> = candidate
        .allocations()
        .iter()
        .map(|alloc| {
            let canon = alloc.subject_ref().canonical();
            let subject = current[&canon];
            (
                canon,
                SubjectLock {
                    subject_ref: alloc.subject_ref().clone(),
                    expected_version: subject.source_version(),
                    residual_digest: subject_residual_digest(subject),
                },
            )
        })
        .collect();

    Ok(ValidatedMatch {
        candidate_id: candidate_id.to_string(),
        allocations: candidate.allocations().to_vec(),
        difference: *candidate.difference(),
        lock_set: locks.into_values().collect(),
        policy_id: model.policy_id().to_string(),
        policy_version: model.policy_version().to_string(),
    })
}
