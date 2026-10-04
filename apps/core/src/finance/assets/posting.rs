//! The shared book-projection engine every assets posting family runs
//! through — the E02 lane's own shape, re-entry here so occurrences never
//! re-implement lock ordering.
//!
//! Given one balanced `source_lines` set (exact 4dp, spec currency), this
//! resolves the ACTIVE treatment map for the posting family's
//! `source_kind`, builds each mapped book's `BookPlan` (MIRROR / REMAP
//! through `build_leg_plan`; `ADJUST` is declared unimplemented — an
//! occurrence cannot supply book-only lines), takes the documented
//! pre-write locks (entity profile stamp then the sorted `FOR UPDATE`
//! account pass — the P07 contract's fixed position), and runs legs
//! sequentially in `book_id` order: PRIMARY through the P07 bridge,
//! SECONDARY through `run_secondary_leg`. Effect-source provenance rows
//! land under the same map version that projected them.

use std::collections::BTreeMap;

use sea_orm::DatabaseTransaction;
use uuid::Uuid;

use crate::finance::books::legs::{self, BookPlan, LegOutcome};
use crate::finance::books::store as book_store;
use crate::finance::books::types::{MapStatus, SourceLine, Treatment, TreatmentMap, TreatmentRule};
use crate::finance::commands::uow::Invocation;
use crate::finance::context::{self, AccountingDate, BookKind, BookLifecycle, CurrencyCode};
use crate::finance::fx::rates;

use super::error::AssetsError;

/// Inputs for one posting set — what the family wants posted where.
pub struct PostingSet<'a> {
    /// The posting family's `source_kind` (`FA_DEPRECIATION`, …) — selects
    /// the ACTIVE treatment map.
    pub source_kind: &'a str,
    /// The provenance id carried into `book_effect_sources` /
    /// `fa_journal_links`.
    pub source_id: &'a str,
    /// The balanced source lines (debits == credits, spec currency).
    pub source_lines: &'a [SourceLine],
    /// The journal accounting date (the occurrence's or the event's).
    pub accounting_date: &'a AccountingDate,
    /// The journal description.
    pub description: &'a str,
    /// Optional pinned FX rate version for currency-differing books.
    pub rate_version_id: Option<Uuid>,
    /// Restrict to these books (`occurrence.post` claims one book's
    /// occurrence; `None` = every book the map rules).
    pub only_books: Option<&'a [Uuid]>,
}

/// One resolved leg — the rule, plan, bound-rate ids, and book kind.
struct ResolvedLeg {
    rule: TreatmentRule,
    plan: BookPlan,
    rate_version_id: Option<Uuid>,
    rate_id: Option<Uuid>,
    is_primary: bool,
}

/// The map + committed leg outcomes of one posting set.
pub struct PostingOutcome {
    /// The treatment map version that projected these journals.
    pub treatment_map_id: Uuid,
    /// The map's version number.
    pub map_version: i32,
    /// Per-book leg outcomes in `book_id` order.
    pub legs: Vec<LegOutcome>,
}

/// The book's own currency — `books.currency`, falling back to the
/// entity's functional currency for pre-E02 PRIMARY rows (the E02 shape).
fn book_currency(
    book: &crate::finance::books::types::BookProfile,
    functional: &CurrencyCode,
) -> Result<CurrencyCode, AssetsError> {
    match book.currency {
        Some(c) => Ok(c),
        None if book.kind == BookKind::Primary => Ok(*functional),
        None => Err(AssetsError::dependency(format!(
            "book_currency_missing:{}",
            book.id
        ))),
    }
}

/// Resolve a rule's book: entity-scoped and ACTIVE.
async fn rule_book(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    rule: &TreatmentRule,
) -> Result<crate::finance::books::types::BookProfile, AssetsError> {
    let book = book_store::book_profile(tx, rule.book_id)
        .await
        .map_err(AssetsError::from)?
        .ok_or_else(|| AssetsError::not_found("books", rule.book_id))?;
    if book.entity_id != entity_id {
        // Cross-entity books are invisible to this lane (ADR-07).
        return Err(AssetsError::forbidden("book_scope_mismatch"));
    }
    if book.lifecycle != BookLifecycle::Active {
        return Err(AssetsError::forbidden(format!(
            "book_not_active:{}:{}",
            rule.book_id,
            book.lifecycle.as_str()
        )));
    }
    Ok(book)
}

/// Resolve the ACTIVE map, per-book plans, and bound rates — before any
/// write, in `book_id` order (the same order the UoW's `FOR SHARE` period
/// guards took).
async fn plan_posting(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    set: &PostingSet<'_>,
    functional: &CurrencyCode,
    source_currency: &CurrencyCode,
) -> Result<(TreatmentMap, Vec<ResolvedLeg>), AssetsError> {
    let entity_id = inv.context.entity_id();
    let map = book_store::active_map_for(tx, entity_id, set.source_kind)
        .await
        .map_err(AssetsError::from)?
        .ok_or_else(|| {
            AssetsError::forbidden(format!("no_active_treatment_map:{}", set.source_kind))
        })?;
    if map.status != MapStatus::Active {
        return Err(AssetsError::forbidden(format!(
            "treatment_map_not_active:{}",
            map.status.as_str()
        )));
    }

    let mut rules = book_store::rules_for(tx, map.treatment_map_id)
        .await
        .map_err(AssetsError::from)?;
    if rules.is_empty() {
        return Err(AssetsError::forbidden("treatment_map_empty"));
    }
    if let Some(only) = set.only_books {
        rules.retain(|r| only.contains(&r.book_id));
        if rules.is_empty() {
            return Err(AssetsError::forbidden(format!(
                "book_not_mapped:{}",
                set.source_kind
            )));
        }
    }

    let mut legs = Vec::with_capacity(rules.len());
    for rule in &rules {
        if rule.treatment == Treatment::Adjust {
            // A book-only adjust cannot be supplied by a schedule — the
            // lane reports unavailability rather than fabricating lines.
            return Err(AssetsError::feature_unavailable(format!(
                "book_adjust_unsupported:{}",
                rule.book_id
            )));
        }
        let book = rule_book(tx, entity_id, rule).await?;
        let currency = book_currency(&book, functional)?;
        let bound = if currency == *source_currency {
            None
        } else {
            Some(
                rates::require_bound(
                    tx,
                    &entity_id,
                    source_currency,
                    &currency,
                    set.rate_version_id,
                    set.accounting_date,
                )
                .await
                .map_err(AssetsError::from)?,
            )
        };
        let plan = legs::build_leg_plan(
            rule,
            rule.book_id,
            &currency,
            source_currency,
            set.source_lines,
            None,
            bound.as_ref(),
        )
        .map_err(AssetsError::from)?;
        legs.push(ResolvedLeg {
            rule: rule.clone(),
            plan,
            rate_version_id: bound.as_ref().map(|b| b.rate_version_id),
            rate_id: bound.as_ref().map(|b| b.rate_id),
            is_primary: book.kind == BookKind::Primary,
        });
    }
    Ok((map, legs))
}

/// Each leg's covering OPEN period on the posting date.
async fn covering_periods(
    tx: &DatabaseTransaction,
    legs: &[ResolvedLeg],
    date: &AccountingDate,
) -> Result<BTreeMap<Uuid, Uuid>, AssetsError> {
    let book_ids: Vec<Uuid> = legs.iter().map(|l| l.plan.book_id).collect();
    let periods = context::period_guard_for(tx, &book_ids, date).await?;
    let mut out = BTreeMap::new();
    for leg in legs {
        let period = book_store::evaluate_covering(&periods, leg.plan.book_id, date)
            .map_err(AssetsError::from)?;
        out.insert(leg.plan.book_id, period.id);
    }
    Ok(out)
}

/// The documented pre-write locks — the entity profile stamp, then the
/// sorted `FOR UPDATE` account pass, in that order.
async fn pre_lock(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    legs: &[ResolvedLeg],
    accounts: &BTreeMap<String, Uuid>,
) -> Result<(), AssetsError> {
    let plans: Vec<&BookPlan> = legs.iter().map(|l| &l.plan).collect();
    legs::verify_dimension_sets(tx, inv.context.entity_id(), &plans)
        .await
        .map_err(AssetsError::from)?;
    let profile = context::get_entity_profile(tx, inv.context.entity_id())
        .await?
        .ok_or_else(|| AssetsError::dependency("entity_profile_missing"))?;
    if profile.first_posted_at.is_none() {
        context::record_first_posting(tx, inv.context.entity_id()).await?;
    } else {
        context::lock_profile_key_share(tx, inv.context.entity_id()).await?;
    }
    legs::lock_accounts_sorted(tx, accounts)
        .await
        .map_err(AssetsError::from)?;
    Ok(())
}

/// Post one source set into every mapped book — the complete P07
/// projection with the lane's provenance. Returns the legs in book order;
/// the caller writes `fa_journal_links` / `fa_events` / occurrence flips
/// from them.
pub async fn run_posting_set(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    set: &PostingSet<'_>,
    source_currency: &CurrencyCode,
) -> Result<PostingOutcome, AssetsError> {
    let entity_id = inv.context.entity_id();
    let profile = context::get_entity_profile(tx, entity_id)
        .await?
        .ok_or_else(|| AssetsError::dependency("entity_profile_missing"))?;

    let (map, legs) =
        plan_posting(tx, inv, set, &profile.functional_currency, source_currency).await?;
    let periods = covering_periods(tx, &legs, set.accounting_date).await?;
    let plans: Vec<&BookPlan> = legs.iter().map(|l| &l.plan).collect();
    let accounts = legs::resolve_accounts(tx, &plans)
        .await
        .map_err(AssetsError::from)?;
    pre_lock(tx, inv, &legs, &accounts).await?;

    let mut outcomes = Vec::with_capacity(legs.len());
    for leg in legs.iter() {
        let leg_key = format!("{}#leg:{}", inv.envelope.idempotency_key, leg.plan.book_id);
        let outcome = if leg.is_primary {
            legs::run_primary_leg(
                tx,
                inv,
                &leg_key,
                &leg.plan,
                set.accounting_date,
                set.description,
            )
            .await
            .map_err(AssetsError::from)?
        } else {
            legs::run_secondary_leg(
                tx,
                inv,
                &legs::SecondaryLeg {
                    leg_key: &leg_key,
                    plan: &leg.plan,
                    accounting_date: set.accounting_date,
                    description: set.description,
                    fiscal_period_id: *periods
                        .get(&leg.plan.book_id)
                        .ok_or_else(|| AssetsError::dependency("covering_period_missing"))?,
                    accounts: &accounts,
                },
            )
            .await
            .map_err(AssetsError::from)?
        };
        book_store::insert_effect_source(
            tx,
            outcome.journal_id,
            leg.plan.book_id,
            entity_id,
            set.source_kind,
            set.source_id,
            Some(map.treatment_map_id),
            Some(map.version),
            Some(leg.rule.rule_id),
            leg.rate_version_id,
            leg.rate_id,
            inv.command_id,
        )
        .await
        .map_err(AssetsError::from)?;
        outcomes.push(outcome);
    }
    Ok(PostingOutcome {
        treatment_map_id: map.treatment_map_id,
        map_version: map.version,
        legs: outcomes,
    })
}
