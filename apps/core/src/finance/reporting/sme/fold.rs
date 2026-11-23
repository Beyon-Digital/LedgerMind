//! Pure event-fold math — the shared kernel every report computes from
//! append-only facts (handoff §11/§25: "derived from the `ar_`/`ap_`
//! event tables, never from mutable header state").
//!
//! Both sides share one algebra; `ReportSide` only picks the tables and
//! signs:
//!
//! * **Item residual at `t`** — `original − Σapply + Σreversal`, where a
//!   REVERSAL only counts when the APPLY it names also counted (both
//!   legs dated `<= t`); an apply dated after `t` and its later reversal
//!   never appear, so backdated corrections fold deterministically.
//! * **Settlement residual held at `t`** — `declared − applies_net(t) −
//!   refunds(t)`, until the settlement terminalizes `REVERSED` at its
//!   release date (then `0` — the parked credit evaporated back through
//!   reversal bookkeeping).
//! * **Party net position at `t`** — `Σ residual(t) − Σ held(t)` —
//!   statements are literally this fold's derivative.
//!
//! Everything here is a pure function over rows the `rows` module
//! fetched under one snapshot — no I/O.

use std::collections::{BTreeMap, HashMap};

use rust_decimal::Decimal;
use uuid::Uuid;

use super::types::OverdueSummary;

/// One decoded allocation event (side-agnostic shape the SQL decoder
/// produces).
#[derive(Debug, Clone)]
pub struct EvAlloc {
    pub allocation_id: Uuid,
    pub open_item_id: Uuid,
    pub settlement_id: Uuid,
    /// `true` = APPLY, `false` = REVERSAL.
    pub is_apply: bool,
    pub amount: Decimal,
    /// `YYYY-MM-DD`.
    pub accounting_date: String,
    /// For REVERSAL rows — the APPLY this one undoes.
    pub reverses_allocation_id: Option<Uuid>,
    /// For APPLY rows — the settlement kind that carried it.
    pub settlement_kind: String,
    /// Journal linkage where the lane posted one (reclass/mirror).
    pub journal_id: Option<Uuid>,
    /// Document-payment link for receipt-kind applies.
    pub payment_id: Option<Uuid>,
    /// Row identity for stable ordering.
    pub seq: i64,
}

/// One decoded open item.
#[derive(Debug, Clone)]
pub struct EvItem {
    pub open_item_id: Uuid,
    pub party_id: Uuid,
    pub book_id: Uuid,
    pub document_number: String,
    pub currency: String,
    pub original_amount: Decimal,
    /// `YYYY-MM-DD`.
    pub posted_date: String,
    /// `YYYY-MM-DD`.
    pub due_date: String,
    pub control_account_id: Uuid,
    pub control_account_number: String,
    /// Mutable lifecycle fields are deliberately absent — reports never
    /// read mutable state.
    pub issue_journal_id: Uuid,
}

/// One decoded settlement source row (immutable facts only).
#[derive(Debug, Clone)]
pub struct EvSettlement {
    pub settlement_id: Uuid,
    pub party_id: Uuid,
    pub book_id: Option<Uuid>,
    pub kind: String,
    pub source_ref: String,
    pub currency: String,
    pub declared_total: Decimal,
    /// `YYYY-MM-DD`.
    pub accounting_date: String,
    pub journal_id: Option<Uuid>,
    /// Whether the row stands `REVERSED` in the *snapshot* — the release
    /// is still dated by `release_date` derivation (companion facts), not
    /// by this flag.
    pub reversed_in_snapshot: bool,
}

/// One decoded refund/chargeback consumption (linked money event that
/// consumed settlement residual without an allocation).
#[derive(Debug, Clone)]
pub struct EvConsume {
    pub payment_id: Uuid,
    pub settlement_id: Uuid,
    /// `REFUND` | `CHARGEBACK`.
    pub kind: String,
    pub amount: Decimal,
    /// `YYYY-MM-DD`.
    pub accounting_date: String,
    pub journal_id: Option<Uuid>,
}

/// The date the settlement terminalized `REVERSED`, derived from the
/// facts that accompany the close (per-allocation reversals, the
/// money-mirror journal, the origin document's void journal). Never
/// derived from mutable row state.
#[derive(Debug, Clone)]
pub struct SettlementRelease {
    pub settlement_id: Uuid,
    /// `YYYY-MM-DD` — the companion facts' accounting date.
    pub date: String,
    /// The journal the release posts through (mirror / void journal).
    pub journal_id: Option<Uuid>,
    /// Bookkeeping identity (`correction_id` / void header) when known.
    pub correction_id: Option<Uuid>,
}

// ---------------------------------------------------------------------------
// residual folds
// ---------------------------------------------------------------------------

/// `net apply for an item (or settlement) at `as_of` — applies dated
/// `<= as_of` minus reversals dated `<= as_of` whose target apply is
/// itself `<= as_of`. Keyed by `key` = whichever id the caller groups
/// by (`open_item_id` or `settlement_id`).
pub fn applies_net(events: &[EvAlloc], as_of: &str) -> HashMap<Uuid, Decimal> {
    // applies by id — needed so a reversal only counts against an
    // apply already inside the cutoff.
    let applies_by_id: HashMap<Uuid, &EvAlloc> = events
        .iter()
        .filter(|e| e.is_apply)
        .map(|e| (e.allocation_id, e))
        .collect();
    let mut net: HashMap<Uuid, Decimal> = HashMap::new();
    for e in events {
        if e.accounting_date.as_str() > as_of {
            continue;
        }
        if e.is_apply {
            *net.entry(e.open_item_id).or_default() += e.amount;
        } else if let Some(target) = e
            .reverses_allocation_id
            .and_then(|id| applies_by_id.get(&id))
        {
            if target.accounting_date.as_str() <= as_of {
                *net.entry(e.open_item_id).or_default() -= e.amount;
            }
        }
    }
    net
}

/// Same fold grouped by settlement.
pub fn applies_net_by_settlement(events: &[EvAlloc], as_of: &str) -> HashMap<Uuid, Decimal> {
    let applies_by_id: HashMap<Uuid, &EvAlloc> = events
        .iter()
        .filter(|e| e.is_apply)
        .map(|e| (e.allocation_id, e))
        .collect();
    let mut net: HashMap<Uuid, Decimal> = HashMap::new();
    for e in events {
        if e.accounting_date.as_str() > as_of {
            continue;
        }
        if e.is_apply {
            *net.entry(e.settlement_id).or_default() += e.amount;
        } else if let Some(target) = e
            .reverses_allocation_id
            .and_then(|id| applies_by_id.get(&id))
        {
            if target.accounting_date.as_str() <= as_of {
                *net.entry(e.settlement_id).or_default() -= e.amount;
            }
        }
    }
    net
}

/// Residual of one item at `as_of` — `original − applies_net`.
pub fn residual_at(item: &EvItem, applies_net: Decimal) -> Decimal {
    item.original_amount - applies_net
}

/// Settlement residual held at `as_of` — `declared − applies_net −
/// consumed`, or `0` once released (terminal `REVERSED` at/before the
/// cutoff). A settlement whose own `accounting_date` post-dates the
/// cutoff hasn't materialized yet — `0`, regardless of later activity.
pub fn held_at(
    s: &EvSettlement,
    applies_net: Decimal,
    consumed: Decimal,
    release: Option<&SettlementRelease>,
    as_of: &str,
) -> Decimal {
    if s.accounting_date.as_str() > as_of {
        return Decimal::ZERO;
    }
    if let Some(r) = release {
        if r.date.as_str() <= as_of {
            return Decimal::ZERO;
        }
    }
    s.declared_total - applies_net - consumed
}

/// The effective release instant — the close's own date, clamped to at
/// least the latest companion fact (applies, reversals and consumes can
/// be back- or forward-dated relative to the closing journal). Held
/// must outlive every companion or the release credit and a
/// later-dated companion would double-count the same residual.
pub fn clamped_release(
    release: &SettlementRelease,
    allocs: &[EvAlloc],
    consumes: &[EvConsume],
) -> SettlementRelease {
    let mut date = release.date.clone();
    for e in allocs
        .iter()
        .filter(|e| e.settlement_id == release.settlement_id)
    {
        if e.accounting_date.as_str() > date.as_str() {
            date = e.accounting_date.clone();
        }
    }
    for c in consumes
        .iter()
        .filter(|c| c.settlement_id == release.settlement_id)
    {
        if c.accounting_date.as_str() > date.as_str() {
            date = c.accounting_date.clone();
        }
    }
    SettlementRelease {
        date,
        ..release.clone()
    }
}

/// What the release line releases — the residual standing immediately
/// before the close: `declared − applies_net − consumed` evaluated at
/// the release date itself (the close folds its companion events, which
/// share the release date).
pub fn released_at(
    s: &EvSettlement,
    applies_net_at_release: Decimal,
    consumed_at_release: Decimal,
) -> Decimal {
    s.declared_total - applies_net_at_release - consumed_at_release
}

// ---------------------------------------------------------------------------
// bucket assignment (aging)
// ---------------------------------------------------------------------------

/// Days overdue = `as_of − due_date` in whole days (≤0 → CURRENT).
pub fn days_overdue(due_date: &str, as_of: &str) -> i64 {
    let due = chrono::NaiveDate::parse_from_str(due_date, "%Y-%m-%d");
    let cut = chrono::NaiveDate::parse_from_str(as_of, "%Y-%m-%d");
    match (due, cut) {
        (Ok(d), Ok(c)) => (c - d).num_days(),
        _ => 0,
    }
}

/// Bucket labels for boundaries `[30,60,90]` → `["CURRENT","1-30",
/// "31-60","61-90","91+"]`.
pub fn bucket_labels(bounds: &[i64]) -> Vec<String> {
    let mut labels = vec!["CURRENT".to_string()];
    let mut lo = 1i64;
    for &b in bounds {
        labels.push(format!("{lo}-{b}"));
        lo = b + 1;
    }
    labels.push(format!("{lo}+"));
    labels
}

/// Bucket index for `days_overdue` under `bounds` — `0` for CURRENT.
pub fn bucket_index(days: i64, bounds: &[i64]) -> usize {
    if days <= 0 {
        return 0;
    }
    for (i, &b) in bounds.iter().enumerate() {
        if days <= b {
            return i + 1;
        }
    }
    bounds.len() + 1
}

/// Fold the overdue-only grouped residuals (`(currency, bucket, residual sum,
/// item count)`, bucket `0` = not yet due, `1` = past due, as
/// `rows::items_residual_groups` returns them with no bucket bounds) into the
/// overdue summary. Bucket `0` is never counted; a currency with nothing past
/// due does not appear.
pub fn fold_overdue(groups: &[(String, usize, Decimal, i64)]) -> OverdueSummary {
    let mut summary = OverdueSummary::default();
    let mut totals: BTreeMap<String, Decimal> = BTreeMap::new();
    for (currency, bucket, residual, items) in groups {
        if *bucket == 0 || *items <= 0 {
            continue;
        }
        summary.items += items;
        *totals.entry(currency.clone()).or_insert(Decimal::ZERO) += residual;
    }
    summary.totals = totals;
    summary
}

// ---------------------------------------------------------------------------
// date helpers (string dates are canonical YYYY-MM-DD; comparisons fold
// lexicographically — the column is `DATE` rendered identically)
// ---------------------------------------------------------------------------

/// `a < b` on canonical dates.
pub fn date_lt(a: &str, b: &str) -> bool {
    a < b
}

/// `a <= b` on canonical dates.
pub fn date_le(a: &str, b: &str) -> bool {
    a <= b
}
