//! `books.initialize` — the declared opening procedure a SECONDARY book
//! activates under (handoff §14.2: "a new book's opening state comes from
//! a declared conversion/opening procedure with its own migration/approval
//! evidence — never an unreviewed copy of current primary balances").
//!
//! The handler's contract:
//! - the target book is a `DRAFT` SECONDARY book of this entity;
//! - the payload is the *declared* opening state — the caller's manifest
//!   digest and evidence pointer travel on the `book_initializations` row;
//!   nothing here ever reads primary balances;
//! - a P10 approval bound to this exact payload must exist and be
//!   `APPROVED` — `verify_binding` fails closed on scope/digest/version
//!   drift, `consume_binding` stamps the consuming command after every
//!   other gate passed;
//! - the opening journal posts into the book (still `DRAFT` — the leg is
//!   the declaration) through the secondary leg runner — a
//!   `SECONDARY_BOOK_JOURNAL_ENTRY` event, never the legacy surface;
//! - the book then activates under the calendar-guard serialization in the
//!   same transaction — the initialization, the opening journal, and the
//!   activation commit or roll back together.

use sea_orm::DatabaseTransaction;

use crate::finance::commands::digest;
use crate::finance::commands::error::CommandError;
use crate::finance::commands::types::{BusinessId, HandlerOutcome, NewEffect, OutcomeKind};
use crate::finance::commands::uow::{self, Invocation};
use crate::finance::context::{self, BookKind, BookLifecycle};
use crate::finance::posting::service::{BOOK_JOURNAL_KIND, LEDGER_EVENT_KIND};
use crate::finance::workflow::approval;
use crate::finance::workflow::types::ObservedFacts;

use super::error::BooksError;
use super::legs;
use super::store;
use super::types::{InitializeSpec, effect_kind};

/// The bound-intent digest an approval must carry for `books.initialize` —
/// the canonical payload, sha256. Callers compute it from
/// [`initialize_payload`] before requesting the approval.
pub fn initialize_bound_digest(payload: &serde_json::Value) -> String {
    digest::sha256_hex(&digest::canonical_json(payload))
}

/// The canonical `books.initialize` payload — the bytes the receipt digest
/// and the approval's `bound_digest` both bind.
pub fn initialize_payload(spec: &InitializeSpec) -> serde_json::Value {
    serde_json::json!({
        "book_id": spec.book_id.to_string(),
        "approval_id": spec.approval_id.to_string(),
        "procedure": spec.procedure,
        "procedure_version": spec.procedure_version,
        "source_ref": spec.source_ref,
        "opening_date": spec.opening_date.to_db_string(),
        "opening_lines": spec.opening_lines.iter().map(|l| {
            let mut line = serde_json::json!({
                "account_number": l.account_number,
                "debit": l.debit,
                "credit": l.credit,
            });
            if let Some(d) = &l.dimension_set_id {
                line["dimension_set_id"] = serde_json::json!(d.to_string());
            }
            line
        }).collect::<Vec<_>>(),
    })
}

/// The handler — one transaction: verify approval → post the opening
/// journal → record the initialization → activate the book → consume the
/// approval binding.
pub async fn run_initialize(
    tx: &DatabaseTransaction,
    inv: Invocation,
    spec: InitializeSpec,
) -> Result<HandlerOutcome, CommandError> {
    let entity_id = inv.context.entity_id();

    // 1. Book gate — DRAFT SECONDARY, entity-owned.
    let book = store::book_profile(tx, spec.book_id)
        .await?
        .ok_or_else(|| BooksError::not_found("books", spec.book_id))?;
    if book.entity_id != entity_id {
        return Err(BooksError::forbidden("book_scope_mismatch").into());
    }
    if book.kind != BookKind::Secondary {
        return Err(BooksError::forbidden("initialize_not_secondary").into());
    }
    if book.lifecycle != BookLifecycle::Draft {
        return Err(
            BooksError::forbidden(format!("book_lifecycle:{}", book.lifecycle.as_str())).into(),
        );
    }
    if store::has_initialization(tx, spec.book_id).await? {
        return Err(BooksError::forbidden("book_already_initialized").into());
    }
    let currency = book
        .currency
        .ok_or_else(|| BooksError::dependency("book_currency_missing"))?;
    let profile = context::get_entity_profile(tx, entity_id)
        .await?
        .ok_or_else(|| BooksError::dependency("entity_profile_missing"))?;

    // 2. Approval binding — the approval must exist, be APPROVED, bind this
    //    exact payload, and still observe the book version it was approved
    //    against.
    let bound_digest = initialize_bound_digest(&inv.envelope.payload);
    let approval_id = inv
        .envelope
        .approval_id
        .ok_or_else(|| BooksError::approval_required("approval_missing"))?;
    let approval = approval::verify_binding(
        tx,
        &inv.context,
        &inv,
        &approval_id,
        &bound_digest,
        &ObservedFacts {
            source_version: Some(book.version as i64),
            beneficiary_revision: None,
        },
    )
    .await?;

    // 3. Opening journal — the declared manifest, in the book's currency,
    //    into an OPEN covering period on the new book. Empty declarations
    //    open the book with no opening journal.
    let opening = if spec.opening_lines.is_empty() {
        None
    } else {
        let plan =
            legs::build_direct_plan(spec.book_id, &currency, &spec.opening_lines, "opening")?;
        let periods = context::period_guard_for(tx, &[spec.book_id], &spec.opening_date).await?;
        let period = store::evaluate_covering(&periods, spec.book_id, &spec.opening_date)?;
        let accounts = legs::resolve_accounts(tx, &[&plan]).await?;
        legs::verify_dimension_sets(tx, entity_id, &[&plan]).await?;
        if profile.first_posted_at.is_none() {
            context::record_first_posting(tx, entity_id).await?;
        } else {
            context::lock_profile_key_share(tx, entity_id).await?;
        }
        legs::lock_accounts_sorted(tx, &accounts).await?;
        let leg_key = format!("{}#opening:{}", inv.envelope.idempotency_key, spec.book_id);
        let outcome = legs::run_secondary_leg(
            tx,
            &inv,
            &legs::SecondaryLeg {
                leg_key: &leg_key,
                plan: &plan,
                accounting_date: &spec.opening_date,
                description: &format!("{} {}", spec.procedure, spec.procedure_version),
                fiscal_period_id: period.id,
                accounts: &accounts,
            },
        )
        .await?;
        Some((plan, outcome))
    };

    // 4. The initialization evidence row — the declared procedure, the
    //    manifest digest, the approval id, and the opening journal link.
    let initialization_id = digest::effect_identity(&inv.command_id, "init:0");
    store::insert_initialization(
        tx,
        initialization_id,
        entity_id,
        spec.book_id,
        &spec.procedure,
        &spec.procedure_version,
        &bound_digest,
        &spec.source_ref,
        approval_id,
        opening.as_ref().map(|(_, o)| o.journal_id),
        inv.command_id,
    )
    .await?;
    if let Some((_, outcome)) = &opening {
        store::insert_effect_source(
            tx,
            outcome.journal_id,
            spec.book_id,
            entity_id,
            "BOOK_INITIALIZATION",
            &initialization_id.to_string(),
            None,
            None,
            None,
            None,
            None,
            inv.command_id,
        )
        .await?;
    }

    // 5. Activate under the calendar guard — the book goes live only after
    //    its declared opening exists.
    let activated = store::activate_secondary(tx, entity_id, spec.book_id, book.version).await?;

    // 6. Consume the approval — stamps the consuming command + the
    //    APPROVED_BY evidence edge on this receipt.
    approval::consume_binding(tx, &inv.context, &inv, &approval).await?;

    let mut effects = vec![
        NewEffect {
            effect_kind: effect_kind::INITIALIZATION.into(),
            effect_key: "init:0".into(),
            target_book_id: Some(spec.book_id),
            target: Some("book_initializations".into()),
            request_digest: None,
            outcome: OutcomeKind::Succeeded,
            result_ref: Some(initialization_id.to_string()),
        },
        NewEffect {
            effect_kind: effect_kind::BOOK.into(),
            effect_key: "book:0".into(),
            target_book_id: Some(spec.book_id),
            target: Some("books".into()),
            request_digest: None,
            outcome: OutcomeKind::Succeeded,
            result_ref: Some(spec.book_id.to_string()),
        },
    ];
    let mut business_ids = vec![
        BusinessId {
            kind: "book".into(),
            id: spec.book_id.to_string(),
        },
        BusinessId {
            kind: "initialization".into(),
            id: initialization_id.to_string(),
        },
    ];
    if let Some((_plan, outcome)) = &opening {
        effects.push(NewEffect {
            effect_kind: LEDGER_EVENT_KIND.into(),
            effect_key: "ledger-event:0".into(),
            target_book_id: Some(spec.book_id),
            target: Some("events".into()),
            request_digest: None,
            outcome: OutcomeKind::Succeeded,
            result_ref: Some(outcome.event_id.to_string()),
        });
        effects.push(NewEffect {
            effect_kind: BOOK_JOURNAL_KIND.into(),
            effect_key: "journal:0".into(),
            target_book_id: Some(spec.book_id),
            target: Some("book_journals".into()),
            request_digest: None,
            outcome: OutcomeKind::Succeeded,
            result_ref: Some(outcome.journal_id.to_string()),
        });
        business_ids.push(BusinessId {
            kind: "journal".into(),
            id: outcome.journal_id.to_string(),
        });
    }
    let opening_json = opening
        .as_ref()
        .map(|(plan, o)| {
            serde_json::json!({
                "journal_id": o.journal_id.to_string(),
                "journal_number": o.head_seq,
                "event_id": o.event_id.to_string(),
                "fiscal_period_id": o.fiscal_period_id.to_string(),
                "lines": plan.lines.len(),
                "total_debits": crate::render::format_money(&plan.total_debits),
                "total_credits": crate::render::format_money(&plan.total_credits),
            })
        })
        .unwrap_or(serde_json::Value::Null);
    let result = serde_json::json!({
        "book_id": spec.book_id.to_string(),
        "lifecycle": activated.lifecycle.as_str(),
        "currency": currency.as_str(),
        "policy_version": book.policy_version,
        "procedure": spec.procedure,
        "procedure_version": spec.procedure_version,
        "manifest_digest": bound_digest,
        "approval_id": approval_id.to_string(),
        "initialization_id": initialization_id.to_string(),
        "opening": opening_json,
    });
    Ok(uow::succeeded(result, business_ids, effects))
}
