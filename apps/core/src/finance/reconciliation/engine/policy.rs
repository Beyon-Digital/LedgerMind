//! Versioned tolerance/bounds policy objects (handoff §12.2: "tolerances are
//! versioned policy objects, never hardcoded thresholds").
//!
//! Every bounded-search constant lives here so a domain tunes matching by
//! publishing a new [`TolerancePolicy`] version — candidate ids bind the
//! policy identity, so a republished policy invalidates prior candidates
//! rather than silently re-scoring them.

use std::collections::BTreeSet;

use rust_decimal::Decimal;

use super::error::MatchError;
use super::types::MatchRule;

/// `|amount| < 1e24` — the NUMERIC(28,4) magnitude bound (`context::values`
/// keeps its `pow10` private; tolerance bounds reuse the same limit).
fn money_magnitude_bound() -> Decimal {
    Decimal::from(10u128.pow(24))
}

/// Every bound the engine enforces — also the proof obligations of the
/// bounded-search contract.
#[derive(Debug, Clone, PartialEq)]
pub struct TolerancePolicy {
    /// Domain policy identifier, e.g. `"bank.recon"`.
    policy_id: String,
    /// Policy revision, e.g. `"v1"`. Bound into candidate ids.
    policy_version: String,
    /// Max |Σ right − Σ left| for a candidate to be proposed (scale ≤ 4,
    /// non-negative, < 1e24 — the NUMERIC(28,4) bound).
    amount_tolerance: Decimal,
    /// Max |effective-date| distance between paired subjects, in days.
    date_window_days: u32,
    /// Max plausible counterparts evaluated per anchor (the per-currency
    /// index window). Hard bound: 256.
    window_size: usize,
    /// Max subset size on the "many" side of OneToMany / ManyToOne
    /// (2..=32; size 1 is the 1:1 rule's job).
    max_group_size: usize,
    /// Max candidates emitted per anchor subject (the rest set
    /// `truncated`). Hard bound: 128.
    max_candidates_per_anchor: usize,
    /// Total subset evaluations the per-anchor split search may perform.
    /// Hard bound: 1_000_000 — the anti-exponential stop.
    max_subset_evaluations: usize,
    /// The rules the engine proposes under this policy. `ManyToMany` may be
    /// listed — it yields a typed `Unsupported` truth, never a search.
    enabled_rules: BTreeSet<MatchRule>,
}

/// Hard ceilings enforced at construction — the policy can only narrow the
/// engine's bounds, never widen them.
pub const MAX_WINDOW_SIZE: usize = 256;
/// Max `max_group_size`.
pub const MAX_GROUP_SIZE: usize = 32;
/// Max `max_candidates_per_anchor`.
pub const MAX_CANDIDATES_PER_ANCHOR: usize = 128;
/// Max `max_subset_evaluations`.
pub const MAX_SUBSET_EVALUATIONS: usize = 1_000_000;

impl TolerancePolicy {
    /// Construct a validated policy. Bounds outside the hard ceilings are
    /// construction errors — a policy that cannot bound the search may not
    /// exist.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        policy_id: impl Into<String>,
        policy_version: impl Into<String>,
        amount_tolerance: Decimal,
        date_window_days: u32,
        window_size: usize,
        max_group_size: usize,
        max_candidates_per_anchor: usize,
        max_subset_evaluations: usize,
        enabled_rules: BTreeSet<MatchRule>,
    ) -> Result<Self, MatchError> {
        let policy_id = policy_id.into();
        let policy_version = policy_version.into();
        let ok_token = |s: &str| {
            !s.is_empty()
                && s.len() <= 64
                && s.chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '-')
        };
        if !ok_token(&policy_id) {
            return Err(MatchError::malformed("policy_id_invalid"));
        }
        if !ok_token(&policy_version) {
            return Err(MatchError::malformed("policy_version_invalid"));
        }
        if amount_tolerance.is_sign_negative()
            || amount_tolerance.scale() > 4
            || amount_tolerance.abs() >= money_magnitude_bound()
        {
            return Err(MatchError::malformed("amount_tolerance_invalid"));
        }
        if window_size == 0 || window_size > MAX_WINDOW_SIZE {
            return Err(MatchError::malformed("window_size_out_of_bounds"));
        }
        if !(2..=MAX_GROUP_SIZE).contains(&max_group_size) {
            return Err(MatchError::malformed("group_size_out_of_bounds"));
        }
        if max_candidates_per_anchor == 0 || max_candidates_per_anchor > MAX_CANDIDATES_PER_ANCHOR {
            return Err(MatchError::malformed("candidate_cap_out_of_bounds"));
        }
        if max_subset_evaluations == 0 || max_subset_evaluations > MAX_SUBSET_EVALUATIONS {
            return Err(MatchError::malformed("subset_budget_out_of_bounds"));
        }
        if enabled_rules.is_empty() {
            return Err(MatchError::malformed("no_rules_enabled"));
        }
        Ok(Self {
            policy_id,
            policy_version,
            amount_tolerance,
            date_window_days,
            window_size,
            max_group_size,
            max_candidates_per_anchor,
            max_subset_evaluations,
            enabled_rules,
        })
    }

    /// Domain policy identifier.
    pub fn policy_id(&self) -> &str {
        &self.policy_id
    }

    /// Policy revision bound into candidate ids.
    pub fn policy_version(&self) -> &str {
        &self.policy_version
    }

    /// Max |Σ right − Σ left| for a proposal.
    pub fn amount_tolerance(&self) -> &Decimal {
        &self.amount_tolerance
    }

    /// Max effective-date distance between paired subjects (days).
    pub fn date_window_days(&self) -> u32 {
        self.date_window_days
    }

    /// Max plausible counterparts evaluated per anchor.
    pub fn window_size(&self) -> usize {
        self.window_size
    }

    /// Max members on the "many" side of a group rule.
    pub fn max_group_size(&self) -> usize {
        self.max_group_size
    }

    /// Max candidates emitted per anchor.
    pub fn max_candidates_per_anchor(&self) -> usize {
        self.max_candidates_per_anchor
    }

    /// Per-anchor subset-evaluation budget.
    pub fn max_subset_evaluations(&self) -> usize {
        self.max_subset_evaluations
    }

    /// Whether the rule is enabled (ManyToMany → typed Unsupported, not a
    /// search).
    pub fn rule_enabled(&self, rule: MatchRule) -> bool {
        self.enabled_rules.contains(&rule)
    }
}
