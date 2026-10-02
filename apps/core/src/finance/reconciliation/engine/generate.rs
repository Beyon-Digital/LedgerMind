//! Bounded, indexed, deterministic candidate generation (handoff §12.2).
//!
//! Pipeline, per anchoring subject:
//! 1. canonical ordering — every input is sorted by canonical subject ref,
//!    so the model is identical for any input permutation;
//! 2. per-currency index — the plausible pool is drawn from the anchor's
//!    currency bucket only (a candidate is always single-currency);
//! 3. plausible window — same-sign, nonzero-residual, date-windowed
//!    counterparts, sorted nearest-amount-first, capped at `window_size`;
//! 4. rule evaluation — the enabled rules that anchor on this subject's
//!    side (`OneToOne` / `PartialOneToOne` / `OneToMany` from the left,
//!    `ManyToOne` from the right; each rule anchors exactly one side, so
//!    every candidate has exactly one anchor);
//! 5. bounded subset enumeration — over the windowed pool in canonical
//!    order, group sizes `2..=max_group_size`, hard-stopped at
//!    `max_subset_evaluations` — the anti-exponential bound;
//! 6. rank + cap — the anchor's proposals sort by [`RankKey`] (exact
//!    difference first, then shared tokens, date distance, fewest
//!    members); at most `max_candidates_per_anchor` are emitted, overflow
//!    sets `truncated`.
//!
//! `ManyToMany` is never searched: enabling it yields the typed
//! `Unsupported` truth on every subject's outcome (§12.2: no exponential
//! combination over a ledger).

use std::collections::{BTreeMap, BTreeSet};

use rust_decimal::Decimal;

use super::candidates::{CandidateSet, MatchAllocation, MatchCandidate, RankKey, SubjectOutcome};
use super::error::MatchError;
use super::policy::TolerancePolicy;
use super::types::{MatchRule, ReconciliationSubject, Side};
use crate::finance::context::Money;

/// The rules that anchor on the left side. `ManyToMany` anchors nowhere —
/// it is never searched.
const LEFT_RULES: &[MatchRule] = &[
    MatchRule::OneToOne,
    MatchRule::PartialOneToOne,
    MatchRule::OneToMany,
];

/// Generate the bounded candidate set for two subject slices.
///
/// `left`/`right` are domain-agnostic slices (statement vs book, invoices
/// vs payments); subjects must have unique canonical refs across both.
/// The result is a pure value — same subjects + same policy → identical
/// `CandidateSet` including ids and the model digest.
pub fn generate_candidates(
    left: &[ReconciliationSubject],
    right: &[ReconciliationSubject],
    policy: &TolerancePolicy,
) -> Result<CandidateSet, MatchError> {
    let mut seen: BTreeSet<String> = BTreeSet::new();
    for s in left.iter().chain(right.iter()) {
        if !seen.insert(s.subject_ref().canonical()) {
            return Err(MatchError::malformed(format!(
                "duplicate_subject:{}",
                s.subject_ref().canonical()
            )));
        }
    }
    let mut left_sorted: Vec<&ReconciliationSubject> = left.iter().collect();
    left_sorted.sort_by_key(|s| s.subject_ref().canonical());
    let mut right_sorted: Vec<&ReconciliationSubject> = right.iter().collect();
    right_sorted.sort_by_key(|s| s.subject_ref().canonical());
    let left_ref_set: BTreeSet<String> = left_sorted
        .iter()
        .map(|s| s.subject_ref().canonical())
        .collect();

    let left_index = currency_index(&left_sorted);
    let right_index = currency_index(&right_sorted);

    // Rules requested but never searched (§12.2: N:N is explicitly
    // unsupported — a typed truth, not an exponential scan).
    let unsupported: Vec<MatchRule> = [MatchRule::ManyToMany]
        .into_iter()
        .filter(|r| policy.rule_enabled(*r))
        .collect();

    // per-anchor outcome bookkeeping, keyed by canonical subject ref
    let mut anchor_candidates: BTreeMap<String, Vec<MatchCandidate>> = BTreeMap::new();
    let mut anchor_stats: BTreeMap<String, AnchorStats> = BTreeMap::new();

    // Left anchors: pair rules + split OneToMany.
    if LEFT_RULES.iter().any(|r| policy.rule_enabled(*r)) {
        for anchor in &left_sorted {
            if anchor.residual().is_zero() {
                continue;
            }
            let (pool, evaluated, pool_truncated) = plausible_pool(anchor, &right_index, policy);
            if pool.is_empty() {
                continue;
            }
            let (cands, stats) = run_left_anchor(anchor, &pool, policy, evaluated, pool_truncated)?;
            emit_anchor(
                anchor,
                cands,
                stats,
                policy,
                &mut anchor_candidates,
                &mut anchor_stats,
            );
        }
    }

    // Right anchors: grouped ManyToOne (the "one" side anchors).
    if policy.rule_enabled(MatchRule::ManyToOne) {
        for anchor in &right_sorted {
            if anchor.residual().is_zero() {
                continue;
            }
            let (pool, evaluated, pool_truncated) = plausible_pool(anchor, &left_index, policy);
            // A group needs ≥2 left members — below that the search cannot
            // run (pair rules belong to the left anchor).
            if pool.len() < 2 {
                continue;
            }
            let (cands, stats) = run_many_to_one(anchor, &pool, policy, evaluated, pool_truncated)?;
            emit_anchor(
                anchor,
                cands,
                stats,
                policy,
                &mut anchor_candidates,
                &mut anchor_stats,
            );
        }
    }

    let emitted: Vec<MatchCandidate> = anchor_candidates
        .values()
        .flat_map(|c| c.iter().cloned())
        .collect();

    // Outcomes: every anchor that ran a search, plus every subject when a
    // requested rule is unsupported — N:N's truth is never silent.
    let mut outcomes: Vec<SubjectOutcome> = Vec::new();
    for s in left_sorted.iter().chain(right_sorted.iter()) {
        let canon = s.subject_ref().canonical();
        let stats = anchor_stats.get(&canon);
        let anchored = anchor_candidates.get(&canon).cloned().unwrap_or_default();
        if stats.is_none() && unsupported.is_empty() {
            continue;
        }
        outcomes.push(SubjectOutcome::new(
            s,
            if left_ref_set.contains(&canon) {
                Side::Left
            } else {
                Side::Right
            },
            anchored,
            stats.map(|st| st.truncated).unwrap_or(false),
            stats.map(|st| st.plausible_evaluated).unwrap_or(0),
            stats.map(|st| st.plausible_truncated).unwrap_or(false),
            unsupported.clone(),
        ));
    }

    Ok(CandidateSet::new(
        policy.policy_id(),
        policy.policy_version(),
        emitted,
        outcomes,
    ))
}

/// Bookkeeping for one anchor's search.
#[derive(Debug, Default)]
struct AnchorStats {
    /// How many plausible counterparts entered the window.
    plausible_evaluated: usize,
    /// The plausible pool exceeded `window_size`.
    plausible_truncated: bool,
    /// Candidate emission or the subset budget truncated this anchor.
    truncated: bool,
}

/// Rank-sort an anchor's proposals, cap at `max_candidates_per_anchor`,
/// and record them. Candidates cut by the cap are dropped entirely — the
/// emitted set is the model's honest answer, never "plus leftovers".
fn emit_anchor(
    anchor: &ReconciliationSubject,
    mut cands: Vec<MatchCandidate>,
    stats: AnchorStats,
    policy: &TolerancePolicy,
    anchor_candidates: &mut BTreeMap<String, Vec<MatchCandidate>>,
    anchor_stats: &mut BTreeMap<String, AnchorStats>,
) {
    cands.sort_by(|x, y| {
        x.rank()
            .cmp_key(y.rank(), x.candidate_id(), y.candidate_id())
    });
    let overflow = cands.len() > policy.max_candidates_per_anchor();
    cands.truncate(policy.max_candidates_per_anchor());
    let stats = AnchorStats {
        truncated: stats.truncated || overflow,
        ..stats
    };
    anchor_stats.insert(anchor.subject_ref().canonical(), stats);
    anchor_candidates.insert(anchor.subject_ref().canonical(), cands);
}

/// Currency → canonically-ordered subject index.
fn currency_index<'a>(
    subjects: &[&'a ReconciliationSubject],
) -> BTreeMap<String, Vec<&'a ReconciliationSubject>> {
    let mut index: BTreeMap<String, Vec<&'a ReconciliationSubject>> = BTreeMap::new();
    for s in subjects {
        index
            .entry(s.currency().as_str().to_string())
            .or_default()
            .push(*s);
    }
    index
}

/// The anchor's bounded plausible window: same currency (index), same
/// residual sign, nonzero residual, within the date window — sorted
/// nearest-residual-first then canonical, capped at `window_size`.
/// Returns (windowed pool, evaluated count, pool-was-larger flag).
fn plausible_pool<'a>(
    anchor: &ReconciliationSubject,
    index: &BTreeMap<String, Vec<&'a ReconciliationSubject>>,
    policy: &TolerancePolicy,
) -> (Vec<&'a ReconciliationSubject>, usize, bool) {
    let Some(bucket) = index.get(anchor.currency().as_str()) else {
        return (Vec::new(), 0, false);
    };
    let anchor_amt = anchor.residual().amount();
    let anchor_sign = anchor_amt.is_sign_negative();
    let mut pool: Vec<&'a ReconciliationSubject> = bucket
        .iter()
        .copied()
        .filter(|s| {
            let r = s.residual().amount();
            !r.is_zero()
                && r.is_sign_negative() == anchor_sign
                && anchor.date_distance(s) <= i64::from(policy.date_window_days())
        })
        .collect();
    pool.sort_by(|x, y| {
        let dx = (x.residual().amount() - anchor_amt).abs();
        let dy = (y.residual().amount() - anchor_amt).abs();
        dx.cmp(&dy).then_with(|| {
            x.subject_ref()
                .canonical()
                .cmp(&y.subject_ref().canonical())
        })
    });
    let evaluated = pool.len().min(policy.window_size());
    let truncated = pool.len() > policy.window_size();
    pool.truncate(evaluated);
    (pool, evaluated, truncated)
}

/// Left-anchor rules: `OneToOne`, `PartialOneToOne`, `OneToMany`.
/// Returns the anchor's candidates plus its outcome stats.
fn run_left_anchor(
    anchor: &ReconciliationSubject,
    pool: &[&ReconciliationSubject],
    policy: &TolerancePolicy,
    evaluated: usize,
    pool_truncated: bool,
) -> Result<(Vec<MatchCandidate>, AnchorStats), MatchError> {
    let mut cands: Vec<MatchCandidate> = Vec::new();
    let mut stats = AnchorStats {
        plausible_evaluated: evaluated,
        plausible_truncated: pool_truncated,
        truncated: false,
    };
    let cur = anchor.currency();
    let tol = *policy.amount_tolerance();
    let anchor_res = anchor.residual().amount();

    for r in pool {
        let diff = r.residual().amount() - anchor_res;
        if policy.rule_enabled(MatchRule::OneToOne) && diff.abs() <= tol {
            let allocs = vec![
                MatchAllocation::new(anchor, Side::Left, anchor.residual())?,
                MatchAllocation::new(r, Side::Right, r.residual())?,
            ];
            cands.push(make_candidate(
                MatchRule::OneToOne,
                policy,
                anchor,
                &[*r],
                allocs,
                Money::new(diff, cur).map_err(|_| MatchError::arithmetic_overflow())?,
            ));
        } else if policy.rule_enabled(MatchRule::PartialOneToOne) && diff.abs() > tol {
            // Unequal residuals outside tolerance: allocate the smaller
            // residual on both sides; the remainder stays open. The
            // difference is exactly zero — never plugged.
            let alloc_abs = anchor_res.abs().min(r.residual().amount().abs());
            let alloc_amt = if anchor_res.is_sign_negative() {
                -alloc_abs
            } else {
                alloc_abs
            };
            let alloc_money =
                Money::new(alloc_amt, cur).map_err(|_| MatchError::arithmetic_overflow())?;
            let allocs = vec![
                MatchAllocation::new(anchor, Side::Left, alloc_money)?,
                MatchAllocation::new(r, Side::Right, alloc_money)?,
            ];
            cands.push(make_candidate(
                MatchRule::PartialOneToOne,
                policy,
                anchor,
                &[*r],
                allocs,
                Money::zero(cur),
            ));
        }
    }

    if policy.rule_enabled(MatchRule::OneToMany) {
        let (subsets, budget_hit) = bounded_subsets(anchor, pool, policy);
        stats.truncated |= budget_hit;
        for members in subsets {
            let mut allocs = vec![MatchAllocation::new(anchor, Side::Left, anchor.residual())?];
            let mut sum = Decimal::ZERO;
            for m in &members {
                allocs.push(MatchAllocation::new(m, Side::Right, m.residual())?);
                sum = sum
                    .checked_add(m.residual().amount())
                    .ok_or_else(MatchError::arithmetic_overflow)?;
            }
            let diff = sum
                .checked_sub(anchor_res)
                .ok_or_else(MatchError::arithmetic_overflow)?;
            cands.push(make_candidate(
                MatchRule::OneToMany,
                policy,
                anchor,
                &members,
                allocs,
                Money::new(diff, cur).map_err(|_| MatchError::arithmetic_overflow())?,
            ));
        }
    }
    Ok((cands, stats))
}

/// Right-anchor rule: `ManyToOne` — a bounded subset of lefts grouped onto
/// one right subject.
fn run_many_to_one(
    anchor: &ReconciliationSubject,
    pool: &[&ReconciliationSubject],
    policy: &TolerancePolicy,
    evaluated: usize,
    pool_truncated: bool,
) -> Result<(Vec<MatchCandidate>, AnchorStats), MatchError> {
    let cur = anchor.currency();
    let anchor_res = anchor.residual().amount();
    let mut stats = AnchorStats {
        plausible_evaluated: evaluated,
        plausible_truncated: pool_truncated,
        truncated: false,
    };
    let (subsets, budget_hit) = bounded_subsets(anchor, pool, policy);
    stats.truncated |= budget_hit;
    let mut cands = Vec::new();
    for members in subsets {
        let mut allocs = vec![MatchAllocation::new(
            anchor,
            Side::Right,
            anchor.residual(),
        )?];
        let mut sum = Decimal::ZERO;
        for m in &members {
            allocs.push(MatchAllocation::new(m, Side::Left, m.residual())?);
            sum = sum
                .checked_add(m.residual().amount())
                .ok_or_else(MatchError::arithmetic_overflow)?;
        }
        // difference = Σ right − Σ left (the anchor is the right side).
        let diff = anchor_res
            .checked_sub(sum)
            .ok_or_else(MatchError::arithmetic_overflow)?;
        cands.push(make_candidate(
            MatchRule::ManyToOne,
            policy,
            anchor,
            &members,
            allocs,
            Money::new(diff, cur).map_err(|_| MatchError::arithmetic_overflow())?,
        ));
    }
    Ok((cands, stats))
}

/// Bounded subset enumeration over the anchor's plausible pool.
///
/// Enumerates index-combinations in lexicographic order for group sizes
/// `2..=max_group_size`, decrementing a shared `max_subset_evaluations`
/// budget per evaluated combination — the hard anti-exponential stop.
/// Members with |residual| > |target| + tolerance are dropped up front
/// (same-sign sums are monotone, so they can never belong to a valid
/// subset). Returns (accepted member sets, budget-exhausted flag).
fn bounded_subsets<'a>(
    anchor: &ReconciliationSubject,
    pool: &[&'a ReconciliationSubject],
    policy: &TolerancePolicy,
) -> (Vec<Vec<&'a ReconciliationSubject>>, bool) {
    let tol_abs = policy.amount_tolerance().abs();
    let target = anchor.residual().amount().abs();
    let eligible: Vec<&'a ReconciliationSubject> = pool
        .iter()
        .copied()
        .filter(|m| m.residual().amount().abs() <= target + tol_abs)
        .collect();

    let mut out: Vec<Vec<&'a ReconciliationSubject>> = Vec::new();
    let mut budget = policy.max_subset_evaluations();
    let mut hit_budget = false;
    let max_k = policy.max_group_size().min(eligible.len());
    'sizes: for k in 2..=max_k {
        // Lexicographic combination iteration over eligible[0..len).
        let mut combo: Vec<usize> = (0..k).collect();
        'combos: loop {
            if budget == 0 {
                hit_budget = true;
                break 'sizes;
            }
            budget -= 1;
            // Same-sign members: magnitude sums are exact and monotone.
            let sum: Option<Decimal> = combo.iter().try_fold(Decimal::ZERO, |acc, &i| {
                acc.checked_add(eligible[i].residual().amount().abs())
            });
            let Some(sum) = sum else {
                // Overflow cannot be reconciled at scale — stop enumerating.
                break 'combos;
            };
            if (sum - target).abs() <= tol_abs {
                out.push(combo.iter().map(|&i| eligible[i]).collect());
            }
            // Advance to the next combination (standard odometer step).
            let mut i = k;
            loop {
                if i == 0 {
                    break 'combos;
                }
                i -= 1;
                if combo[i] < eligible.len() - (k - i) {
                    combo[i] += 1;
                    for j in (i + 1)..k {
                        combo[j] = combo[j - 1] + 1;
                    }
                    break;
                }
            }
        }
    }
    (out, hit_budget)
}

/// Assemble a candidate: allocations canonically ordered, rank computed
/// against the counterpart `members`, difference precomputed by the rule.
fn make_candidate(
    rule: MatchRule,
    policy: &TolerancePolicy,
    anchor: &ReconciliationSubject,
    members: &[&ReconciliationSubject],
    mut allocs: Vec<MatchAllocation>,
    difference: Money,
) -> MatchCandidate {
    allocs.sort_by_key(|a| a.subject_ref().canonical());
    let rank = RankKey {
        exact_amount: difference.is_zero(),
        shared_tokens: members.iter().map(|m| anchor.shared_token_count(m)).sum(),
        date_distance_days: members.iter().map(|m| anchor.date_distance(m)).sum(),
        member_count: allocs.len() as u32,
    };
    MatchCandidate::new(
        rule,
        policy.policy_id(),
        policy.policy_version(),
        allocs,
        difference,
        rank,
    )
}
