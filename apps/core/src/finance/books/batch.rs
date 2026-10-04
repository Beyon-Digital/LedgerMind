//! The multi-book posting handlers — `books.batch.post` (source → every
//! mapped book, atomically) and `books.adjustment.post` (one book-only
//! adjustment on a SECONDARY book).
//!
//! Order of operations preserves the documented lock contract (§6.6):
//! authorization fence + receipt + `FOR SHARE` period guards already ran
//! in the UoW; the handler then evaluates each book's covering period,
//! resolves accounts across ALL legs, takes the profile stamp + the sorted
//! `FOR UPDATE` account pass once, and only then runs legs — sequentially,
//! in `book_id` order (the same order the guards took). Any leg's failure
//! aborts the transaction: a partial book projection never survives.

use std::collections::BTreeMap;

use sea_orm::DatabaseTransaction;
use uuid::Uuid;

use crate::finance::commands::error::CommandError;
use crate::finance::commands::types::{BusinessId, HandlerOutcome, NewEffect, OutcomeKind};
use crate::finance::commands::uow::{self, Invocation};
use crate::finance::context::{self, BookKind, BookLifecycle, CurrencyCode};
use crate::finance::fx::rates;
use crate::finance::posting::service::{BOOK_JOURNAL_KIND, LEDGER_EVENT_KIND};

use super::error::BooksError;
use super::legs::{self, BookPlan, LegOutcome};
use super::store;
use super::types::{
    effect_kind, AdjustmentSpec, BatchSpec, MapStatus, TreatmentMap, TreatmentRule,
};

// ---------------------------------------------------------------------------
// Shared book-resolution + planning.
// ---------------------------------------------------------------------------

/// Resolve a rule's target book: it must belong to the entity and be
/// ACTIVE (a DRAFT/ARCHIVED book cannot take batch legs).
async fn rule_book(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    rule: &TreatmentRule,
) -> Result<super::types::BookProfile, BooksError> {
    let book = store::book_profile(tx, rule.book_id)
        .await?
        .ok_or_else(|| BooksError::not_found("books", rule.book_id))?;
    if book.entity_id != entity_id {
        // A book from another entity is invisible — cross-entity book
        // transactions are denied outright (ADR-07).
        return Err(BooksError::forbidden("book_scope_mismatch"));
    }
    if book.lifecycle != BookLifecycle::Active {
        return Err(BooksError::forbidden(format!(
            "book_not_active:{}:{}",
            rule.book_id,
            book.lifecycle.as_str()
        )));
    }
    Ok(book)
}

/// The book's own currency — `books.currency`, falling back to the
/// entity's functional currency for pre-E02 PRIMARY rows.
fn book_currency(
    book: &super::types::BookProfile,
    functional: &CurrencyCode,
) -> Result<CurrencyCode, BooksError> {
    match book.currency {
        Some(c) => Ok(c),
        None if book.kind == BookKind::Primary => Ok(*functional),
        None => Err(BooksError::dependency(format!(
            "book_currency_missing:{}",
            book.id
        ))),
    }
}

/// One resolved leg — the rule, its book, the built plan, the bound rate.
struct ResolvedLeg {
    rule: TreatmentRule,
    plan: BookPlan,
    rate_version_id: Option<Uuid>,
    rate_id: Option<Uuid>,
    is_primary: bool,
}

/// Resolve the treatment map, the per-book plans, and the bound rates for
/// a batch — everything needed to run legs, before any write.
async fn plan_batch(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    spec: &BatchSpec,
    functional: &CurrencyCode,
) -> Result<(TreatmentMap, Vec<ResolvedLeg>), BooksError> {
    let entity_id = inv.context.entity_id();
    let source_currency = CurrencyCode::parse(&spec.source_currency)
        .map_err(|e| BooksError::invalid_currency(format!("source_currency:{}", e.reason())))?;

    // The map: pinned by id or the ACTIVE version for this source kind.
    let map = match spec.treatment_map_id {
        Some(id) => {
            let map = store::get_map(tx, id)
                .await?
                .ok_or_else(|| BooksError::not_found("book_treatment_maps", id))?;
            if map.entity_id != entity_id {
                return Err(BooksError::forbidden("treatment_map_scope"));
            }
            if map.status != MapStatus::Active {
                return Err(BooksError::forbidden(format!(
                    "treatment_map_not_active:{}",
                    map.status.as_str()
                )));
            }
            map
        }
        None => store::active_map_for(tx, entity_id, &spec.source_kind)
            .await?
            .ok_or_else(|| {
                BooksError::forbidden(format!("no_active_treatment_map:{}", spec.source_kind))
            })?,
    };
    if map.source_kind != spec.source_kind {
        return Err(BooksError::forbidden("treatment_map_kind_mismatch"));
    }

    let rules = store::rules_for(tx, map.treatment_map_id).await?;
    if rules.is_empty() {
        return Err(BooksError::forbidden("treatment_map_empty"));
    }

    // Resolve each leg in `book_id` order — the same order the UoW's
    // `FOR SHARE` period guards took.
    let mut legs = Vec::with_capacity(rules.len());
    for rule in &rules {
        let book = rule_book(tx, entity_id, rule).await?;
        let currency = book_currency(&book, functional)?;
        // The bound rate for this leg — resolved only when the book's
        // currency differs from the source's (identity legs never bind).
        let bound = if currency == source_currency {
            None
        } else {
            Some(
                rates::require_bound(
                    tx,
                    &entity_id,
                    &source_currency,
                    &currency,
                    spec.rate_version_id,
                    &spec.accounting_date,
                )
                .await?,
            )
        };
        let plan = legs::build_leg_plan(
            rule,
            rule.book_id,
            &currency,
            &source_currency,
            &spec.source_lines,
            spec.adjustment_lines.get(&rule.book_id).map(Vec::as_slice),
            bound.as_ref(),
        )?;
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

/// Evaluate each leg's covering period from the already-`FOR SHARE` set
/// the UoW took — every book must have an `OPEN` covering period.
async fn covering_periods(
    tx: &DatabaseTransaction,
    legs: &[ResolvedLeg],
    date: &crate::finance::context::AccountingDate,
) -> Result<BTreeMap<Uuid, Uuid>, BooksError> {
    let book_ids: Vec<Uuid> = legs.iter().map(|l| l.plan.book_id).collect();
    let periods = context::period_guard_for(tx, &book_ids, date).await?;
    let mut out = BTreeMap::new();
    for leg in legs {
        let period = store::evaluate_covering(&periods, leg.plan.book_id, date)?;
        out.insert(leg.plan.book_id, period.id);
    }
    Ok(out)
}

/// Pre-write business locks: the entity profile stamp + one sorted
/// `FOR UPDATE` account pass across all legs.
async fn pre_lock(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    legs: &[ResolvedLeg],
    accounts: &BTreeMap<String, Uuid>,
) -> Result<(), BooksError> {
    let plans: Vec<&BookPlan> = legs.iter().map(|l| &l.plan).collect();
    legs::verify_dimension_sets(tx, inv.context.entity_id(), &plans).await?;
    let profile = context::get_entity_profile(tx, inv.context.entity_id())
        .await?
        .ok_or_else(|| BooksError::dependency("entity_profile_missing"))?;
    if profile.first_posted_at.is_none() {
        context::record_first_posting(tx, inv.context.entity_id()).await?;
    } else {
        context::lock_profile_key_share(tx, inv.context.entity_id()).await?;
    }
    legs::lock_accounts_sorted(tx, accounts).await?;
    Ok(())
}

/// Record the effect rows for one leg on the parent receipt.
fn leg_effects(seq: usize, leg: &LegOutcome) -> Vec<NewEffect> {
    vec![
        NewEffect {
            effect_kind: LEDGER_EVENT_KIND.into(),
            effect_key: format!("ledger-event:{seq}"),
            target_book_id: Some(leg.book_id),
            target: Some("events".into()),
            request_digest: None,
            outcome: OutcomeKind::Succeeded,
            result_ref: Some(leg.event_id.to_string()),
        },
        NewEffect {
            effect_kind: BOOK_JOURNAL_KIND.into(),
            effect_key: format!("journal:{seq}"),
            target_book_id: Some(leg.book_id),
            target: Some("book_journals".into()),
            request_digest: None,
            outcome: OutcomeKind::Succeeded,
            result_ref: Some(leg.journal_id.to_string()),
        },
        NewEffect {
            effect_kind: effect_kind::EFFECT_SOURCE.into(),
            effect_key: format!("effect-source:{seq}"),
            target_book_id: Some(leg.book_id),
            target: Some("book_effect_sources".into()),
            request_digest: None,
            outcome: OutcomeKind::Succeeded,
            result_ref: Some(leg.journal_id.to_string()),
        },
    ]
}

// ---------------------------------------------------------------------------
// `books.batch.post`
// ---------------------------------------------------------------------------

/// The batch handler: resolve the map → build every leg's plan →
/// pre-lock → run each leg → record the provenance rows. All of it inside
/// the UoW's single transaction.
pub async fn run_batch(
    tx: &DatabaseTransaction,
    inv: Invocation,
    spec: BatchSpec,
) -> Result<HandlerOutcome, CommandError> {
    let entity_id = inv.context.entity_id();
    let profile = context::get_entity_profile(tx, entity_id)
        .await?
        .ok_or_else(|| BooksError::dependency("entity_profile_missing"))?;

    let (map, legs) = plan_batch(tx, &inv, &spec, &profile.functional_currency).await?;
    let periods = covering_periods(tx, &legs, &spec.accounting_date).await?;
    let plans: Vec<&BookPlan> = legs.iter().map(|l| &l.plan).collect();
    let accounts = legs::resolve_accounts(tx, &plans).await?;
    pre_lock(tx, &inv, &legs, &accounts).await?;

    let mut outcomes = Vec::with_capacity(legs.len());
    for leg in legs.iter() {
        let leg_key = format!("{}#leg:{}", inv.envelope.idempotency_key, leg.plan.book_id);
        let outcome = if leg.is_primary {
            legs::run_primary_leg(
                tx,
                &inv,
                &leg_key,
                &leg.plan,
                &spec.accounting_date,
                &spec.description,
            )
            .await?
        } else {
            legs::run_secondary_leg(
                tx,
                &inv,
                &legs::SecondaryLeg {
                    leg_key: &leg_key,
                    plan: &leg.plan,
                    accounting_date: &spec.accounting_date,
                    description: &spec.description,
                    fiscal_period_id: *periods
                        .get(&leg.plan.book_id)
                        .ok_or_else(|| BooksError::dependency("covering_period_missing"))?,
                    accounts: &accounts,
                },
            )
            .await?
        };
        // The append-only provenance link — every effect ties to its source
        // and the map version that projected it.
        store::insert_effect_source(
            tx,
            outcome.journal_id,
            leg.plan.book_id,
            entity_id,
            &spec.source_kind,
            &spec.source_id,
            Some(map.treatment_map_id),
            Some(map.version),
            Some(leg.rule.rule_id),
            leg.rate_version_id,
            leg.rate_id,
            inv.command_id,
        )
        .await?;
        outcomes.push(outcome);
    }

    let journals: Vec<serde_json::Value> = legs
        .iter()
        .zip(outcomes.iter())
        .map(|(leg, o)| {
            serde_json::json!({
                "book_id": o.book_id.to_string(),
                "journal_id": o.journal_id.to_string(),
                "journal_number": o.head_seq,
                "event_id": o.event_id.to_string(),
                "fiscal_period_id": o.fiscal_period_id.to_string(),
                "currency": leg.plan.book_currency.as_str(),
                "lines": leg.plan.lines.len(),
                "total_debits": crate::render::format_money(&leg.plan.total_debits),
                "total_credits": crate::render::format_money(&leg.plan.total_credits),
                "treatment": leg.rule.treatment.as_str(),
            })
        })
        .collect();
    let result = serde_json::json!({
        "source_kind": spec.source_kind,
        "source_id": spec.source_id,
        "treatment_map_id": map.treatment_map_id.to_string(),
        "treatment_map_version": map.version,
        "journals": journals,
    });
    let mut effects = Vec::with_capacity(legs.len() * 3);
    for (seq, outcome) in outcomes.iter().enumerate() {
        effects.extend(leg_effects(seq, outcome));
    }
    let mut business_ids = vec![
        BusinessId {
            kind: "treatment_map".into(),
            id: map.treatment_map_id.to_string(),
        },
        BusinessId {
            kind: "source".into(),
            id: format!("{}:{}", spec.source_kind, spec.source_id),
        },
    ];
    for outcome in &outcomes {
        business_ids.push(BusinessId {
            kind: "journal".into(),
            id: outcome.journal_id.to_string(),
        });
        business_ids.push(BusinessId {
            kind: "journal_number".into(),
            id: outcome.head_seq.to_string(),
        });
    }
    Ok(uow::succeeded(result, business_ids, effects))
}

// ---------------------------------------------------------------------------
// `books.adjustment.post`
// ---------------------------------------------------------------------------

/// A book-only adjustment: one journal in the target SECONDARY book, no
/// source lines, no legacy projection touch.
pub async fn run_adjustment(
    tx: &DatabaseTransaction,
    inv: Invocation,
    spec: AdjustmentSpec,
) -> Result<HandlerOutcome, CommandError> {
    let entity_id = inv.context.entity_id();
    let book = store::book_profile(tx, spec.book_id)
        .await?
        .ok_or_else(|| BooksError::not_found("books", spec.book_id))?;
    if book.entity_id != entity_id {
        return Err(BooksError::forbidden("book_scope_mismatch").into());
    }
    if book.kind != BookKind::Secondary {
        // Primary-book adjustments post through `journal.post` — this lane
        // exists only for books that must not touch the legacy surface.
        return Err(BooksError::forbidden("adjustment_primary_book").into());
    }
    if book.lifecycle != BookLifecycle::Active {
        return Err(
            BooksError::forbidden(format!("book_not_active:{}", book.lifecycle.as_str())).into(),
        );
    }
    let currency = book
        .currency
        .ok_or_else(|| BooksError::dependency("book_currency_missing"))?;

    let plan = legs::build_direct_plan(spec.book_id, &currency, &spec.lines, "adjustment")?;
    let periods = context::period_guard_for(tx, &[spec.book_id], &spec.accounting_date).await?;
    let period = store::evaluate_covering(&periods, spec.book_id, &spec.accounting_date)?;
    let accounts = legs::resolve_accounts(tx, &[&plan]).await?;
    legs::verify_dimension_sets(tx, entity_id, &[&plan]).await?;
    let profile = context::get_entity_profile(tx, entity_id)
        .await?
        .ok_or_else(|| BooksError::dependency("entity_profile_missing"))?;
    if profile.first_posted_at.is_none() {
        context::record_first_posting(tx, entity_id).await?;
    } else {
        context::lock_profile_key_share(tx, entity_id).await?;
    }
    legs::lock_accounts_sorted(tx, &accounts).await?;

    let leg_key = format!("{}#leg:{}", inv.envelope.idempotency_key, spec.book_id);
    let outcome = legs::run_secondary_leg(
        tx,
        &inv,
        &legs::SecondaryLeg {
            leg_key: &leg_key,
            plan: &plan,
            accounting_date: &spec.accounting_date,
            description: &spec.description,
            fiscal_period_id: period.id,
            accounts: &accounts,
        },
    )
    .await?;
    let source_kind = spec
        .source_kind
        .clone()
        .unwrap_or_else(|| "BOOK_ADJUSTMENT".to_string());
    let source_id = spec
        .source_id
        .clone()
        .unwrap_or_else(|| outcome.journal_id.to_string());
    store::insert_effect_source(
        tx,
        outcome.journal_id,
        spec.book_id,
        entity_id,
        &source_kind,
        &source_id,
        None,
        None,
        None,
        None,
        None,
        inv.command_id,
    )
    .await?;

    let result = serde_json::json!({
        "journal_id": outcome.journal_id.to_string(),
        "journal_number": outcome.head_seq,
        "event_id": outcome.event_id.to_string(),
        "book_id": spec.book_id.to_string(),
        "fiscal_period_id": period.id.to_string(),
        "accounting_date": spec.accounting_date.to_db_string(),
        "lines": plan.lines.len(),
        "total_debits": crate::render::format_money(&plan.total_debits),
        "total_credits": crate::render::format_money(&plan.total_credits),
    });
    let effects = leg_effects(0, &outcome);
    let business_ids = vec![
        BusinessId {
            kind: "journal".into(),
            id: outcome.journal_id.to_string(),
        },
        BusinessId {
            kind: "journal_number".into(),
            id: outcome.head_seq.to_string(),
        },
    ];
    Ok(uow::succeeded(result, business_ids, effects))
}
