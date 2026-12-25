//! The corrections engine — composition over the existing lanes, never a
//! parallel mutation path. Every verb in this lane is a fold of C05/C03/
//! C04 primitives inside one `uow::execute` transaction:
//!
//! * [`apply_credit`] — drive `allocations::apply` on the note's
//!   settlement (lazy materialization converges a credit issued before
//!   its materialize command).
//! * [`apply_refund`] — explicit claw-back (lane `allocations::reverse` per named
//!   allocation) frees residual, then the linked money event consumes it.
//! * [`reverse_payment`] — every standing allocation reopens, the freed
//!   residual mirrors back to funding, the record + settlement close
//!   `REVERSED`. Bookkeeping only — never claims bank cancellation.
//! * [`correct_payment`] — reversal + re-record under one idempotency
//!   identity; every moved amount lands explicit.
//! * [`unwind_credit`] — a voided note's consumed allocations reverse and
//!   its settlement closes `REVERSED` (void journal already mirrored).

use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DatabaseTransaction};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::uow::Invocation;
use crate::finance::commercial::documents::posting::commit_journal;
use crate::finance::commercial::documents::rows as doc_rows;
use crate::finance::commercial::documents::types as dty;
use crate::finance::commercial::master_data::account_roles;
use crate::finance::commercial::master_data::types::AccountRole;
use crate::finance::context::AccountingDate;
use crate::finance::payables;
use crate::finance::receivables;
use crate::render::format_money;

use crate::finance::settlements::corrections::rows as cor_rows;
use crate::finance::settlements::corrections::types::*;
use crate::finance::settlements::digest;
use crate::finance::settlements::error::SettlementError;
use crate::finance::settlements::payments::{self, PaymentOutcome};
use crate::finance::settlements::rows;
use crate::finance::settlements::rowutil as ru;
use crate::finance::settlements::types::*;
use crate::finance::settlements::withholding::{self, WithholdingInput};

// ---------------------------------------------------------------------------
// shared lookups (copied private from C05's payments.rs — this subtree may
// not touch C05 files, so the two one-liner helpers live here)
// ---------------------------------------------------------------------------

/// The funding account must exist and be active — the chart has no
/// CASH/BANK role so callers declare it, but it still must be real.
async fn funding_account(
    tx: &DatabaseTransaction,
    account_id: &Uuid,
) -> Result<(Uuid, String), SettlementError> {
    let row = tx
        .query_one(ru::stmt(
            "SELECT id::text AS id, account_number, is_active::text AS is_active \
             FROM chart_of_accounts WHERE id = $1::uuid",
            vec![account_id.to_string().into()],
        ))
        .await
        .map_err(SettlementError::storage)?;
    let row = row.ok_or_else(|| SettlementError::not_found("chart_of_accounts", account_id))?;
    let active: String = ru::req_str(&row, "is_active")?;
    if active != "true" {
        return Err(SettlementError::forbidden("funding_account_inactive"));
    }
    Ok((*account_id, ru::req_str(&row, "account_number")?))
}

/// Role-mapped account number for a journal leg — unmapped roles are a
/// configuration fault, not a silent skip.
async fn role_account(
    tx: &DatabaseTransaction,
    book_id: &Uuid,
    role: AccountRole,
    currency: &str,
) -> Result<String, SettlementError> {
    let id = account_roles::resolve_account(tx, *book_id, role, Some(currency))
        .await
        .map_err(SettlementError::from)?
        .ok_or_else(|| {
            SettlementError::feature_unavailable(&format!("account_role:{}", role.as_str()))
        })?;
    let row = tx
        .query_one(ru::stmt(
            "SELECT account_number FROM chart_of_accounts WHERE id = $1::uuid",
            vec![id.to_string().into()],
        ))
        .await
        .map_err(SettlementError::storage)?
        .ok_or_else(|| SettlementError::not_found("chart_of_accounts", id))?;
    ru::req_str(&row, "account_number")
}

// ---------------------------------------------------------------------------
// standing allocations — the APPLY events no REVERSAL has consumed
// ---------------------------------------------------------------------------

/// Standing APPLY allocations of a settlement, in stable `open_item_id`
/// order (§11.3 — two corrections over shared items take the item locks
/// in the same order, so they linearize instead of deadlocking).
async fn standing_allocations_ar(
    tx: &DatabaseTransaction,
    settlement_id: &Uuid,
) -> Result<Vec<receivables::types::AllocationEvent>, SettlementError> {
    let all = receivables::rows::list_allocations_for_settlement(tx, settlement_id)
        .await
        .map_err(SettlementError::from)?;
    let reversed: std::collections::HashSet<Uuid> = all
        .iter()
        .filter_map(|e| e.reverses_allocation_id)
        .collect();
    let mut standing: Vec<_> = all
        .into_iter()
        .filter(|e| {
            e.kind == receivables::types::AllocationKind::Apply
                && !reversed.contains(&e.allocation_id)
        })
        .collect();
    standing.sort_by_key(|e| e.open_item_id);
    Ok(standing)
}

async fn standing_allocations_ap(
    tx: &DatabaseTransaction,
    settlement_id: &Uuid,
) -> Result<Vec<payables::types::AllocationEvent>, SettlementError> {
    let all = payables::rows::list_allocations_for_settlement(tx, settlement_id)
        .await
        .map_err(SettlementError::from)?;
    let reversed: std::collections::HashSet<Uuid> = all
        .iter()
        .filter_map(|e| e.reverses_allocation_id)
        .collect();
    let mut standing: Vec<_> = all
        .into_iter()
        .filter(|e| {
            e.kind == payables::types::AllocationKind::Apply && !reversed.contains(&e.allocation_id)
        })
        .collect();
    standing.sort_by_key(|e| e.open_item_id);
    Ok(standing)
}

/// Reverse standing allocations through the LANES' `allocations::reverse`
/// (item reopen + settlement residual, all under the §11.3 lock) — never
/// `payments::reverse`, which appends one event per command identity and
/// so can only ever be driven once per `uow`. The per-allocation identity
/// slots (`reverse:{allocation_id}`) are the lane's own. When `payment`
/// is Some (RECEIPT/PAYMENT records) the C05 reclass journal is posted
/// per allocation — `pay:{payment}#reverse:{alloc}` keyed, byte-for-byte
/// the legs `payments::reverse` would post; note-backed settlements have
/// no payment record and post none, matching C05's early-return. Returns
/// the reversal facts plus the settlement's residual after the last
/// reversal (zero when nothing stood).
async fn reverse_standing_allocations(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    drive: &StandingDrive,
    payment: Option<&PaymentRecord>,
) -> Result<(Vec<ReversedAllocation>, Decimal), SettlementError> {
    let mut out = Vec::new();
    let mut residual = Decimal::ZERO;
    match drive.side {
        SettlementSide::Ar => {
            for alloc in standing_allocations_ar(tx, &drive.settlement_id).await? {
                let r = receivables::allocations::reverse(
                    tx,
                    ctx,
                    inv,
                    &receivables::types::ReverseSpec {
                        allocation_id: alloc.allocation_id,
                        book_id: drive.book_id,
                        accounting_date: drive.accounting_date,
                    },
                )
                .await
                .map_err(SettlementError::from)?;
                residual = r.settlement_residual;
                let journal_id = match payment {
                    Some(p) => Some(
                        post_reversal_reclass(
                            tx,
                            inv,
                            p,
                            alloc.amount,
                            alloc.allocation_id,
                            drive.accounting_date,
                        )
                        .await?,
                    ),
                    None => r.reversal_journal_id,
                };
                out.push(ReversedAllocation {
                    allocation_id: alloc.allocation_id,
                    reversal_id: r.reversal_id,
                    open_item_id: alloc.open_item_id,
                    amount: alloc.amount,
                    journal_id,
                });
            }
        }
        SettlementSide::Ap => {
            for alloc in standing_allocations_ap(tx, &drive.settlement_id).await? {
                let r = payables::allocations::reverse(
                    tx,
                    ctx,
                    inv,
                    &payables::types::ReverseSpec {
                        allocation_id: alloc.allocation_id,
                        book_id: drive.book_id,
                        accounting_date: drive.accounting_date,
                    },
                )
                .await
                .map_err(SettlementError::from)?;
                residual = r.settlement_residual;
                let journal_id = match payment {
                    Some(p) => Some(
                        post_reversal_reclass(
                            tx,
                            inv,
                            p,
                            alloc.amount,
                            alloc.allocation_id,
                            drive.accounting_date,
                        )
                        .await?,
                    ),
                    None => r.reversal_journal_id,
                };
                out.push(ReversedAllocation {
                    allocation_id: alloc.allocation_id,
                    reversal_id: r.reversal_id,
                    open_item_id: alloc.open_item_id,
                    amount: alloc.amount,
                    journal_id,
                });
            }
        }
    }
    Ok((out, residual))
}

/// The C05 reversal reclass — AR `DR AR control / CR customer advance`,
/// AP `DR vendor advance / CR AP control` — keyed
/// `pay:{payment}#reverse:{alloc}` like `payments::reverse`.
async fn post_reversal_reclass(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    payment: &PaymentRecord,
    amount: Decimal,
    allocation_id: Uuid,
    accounting_date: AccountingDate,
) -> Result<Uuid, SettlementError> {
    let (debit_role, credit_role) = match payment.settlement_side {
        SettlementSide::Ar => (AccountRole::ArControl, AccountRole::CustomerAdvance),
        SettlementSide::Ap => (AccountRole::VendorAdvance, AccountRole::ApControl),
    };
    let currency = crate::finance::context::CurrencyCode::parse(&payment.currency)
        .map_err(SettlementError::from)?;
    let debit = role_account(tx, &payment.book_id, debit_role, currency.as_str()).await?;
    let credit = role_account(tx, &payment.book_id, credit_role, currency.as_str()).await?;
    let lines = vec![
        json!({"account_number": debit, "debit": format_money(&amount), "credit": format_money(&Decimal::ZERO)}),
        json!({"account_number": credit, "debit": format_money(&Decimal::ZERO), "credit": format_money(&amount)}),
    ];
    let desc = format!("allocation reversal {}", payment.source_ref);
    let (journal_id, _n) = commit_journal(
        tx,
        inv,
        payment.book_id,
        &accounting_date,
        &desc,
        lines,
        &format!("pay:{}#reverse:{}", payment.payment_id, allocation_id),
    )
    .await
    .map_err(SettlementError::from)?;
    Ok(journal_id)
}

// ---------------------------------------------------------------------------
// settlement close — residual kept as the frozen fact, lifecycle REVERSED
// ---------------------------------------------------------------------------

async fn close_settlement_reversed(
    tx: &DatabaseTransaction,
    entity: &Uuid,
    side: SettlementSide,
    settlement_id: &Uuid,
) -> Result<Decimal, SettlementError> {
    match side {
        SettlementSide::Ar => {
            let s = receivables::rows::get_settlement(tx, entity, settlement_id)
                .await
                .map_err(SettlementError::from)?
                .ok_or_else(|| {
                    SettlementError::not_found("ar_settlement_sources", *settlement_id)
                })?;
            receivables::rows::update_settlement_balances(
                tx,
                &s,
                &s.allocated_total,
                &s.residual,
                receivables::types::SettlementLifecycle::Reversed,
                None,
            )
            .await
            .map_err(SettlementError::from)?;
            Ok(s.residual)
        }
        SettlementSide::Ap => {
            let s = payables::rows::get_settlement(tx, entity, settlement_id)
                .await
                .map_err(SettlementError::from)?
                .ok_or_else(|| {
                    SettlementError::not_found("ap_settlement_sources", *settlement_id)
                })?;
            payables::rows::update_settlement_balances(
                tx,
                &s,
                &s.allocated_total,
                &s.residual,
                payables::types::SettlementLifecycle::Reversed,
                None,
            )
            .await
            .map_err(SettlementError::from)?;
            Ok(s.residual)
        }
    }
}

// ---------------------------------------------------------------------------
// money mirror — the compensating leg a whole reversal posts for the
// settlement's residual (freed allocations + parked unapplied). AR: the
// money "un-arrives" (CR funding); AP: the payment is returned (DR
// funding). Bookkeeping only — no provider dispatch.
// ---------------------------------------------------------------------------

async fn post_money_mirror(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    payment: &PaymentRecord,
    residual: Decimal,
    accounting_date: AccountingDate,
) -> Result<Option<Uuid>, SettlementError> {
    if residual.is_zero() {
        return Ok(None);
    }
    let currency = crate::finance::context::CurrencyCode::parse(&payment.currency)
        .map_err(SettlementError::from)?;
    let (_fid, funding) = funding_account(tx, &payment.funding_account_id).await?;
    let advance: String = match payment.settlement_side {
        SettlementSide::Ar => {
            role_account(
                tx,
                &payment.book_id,
                AccountRole::CustomerAdvance,
                currency.as_str(),
            )
            .await?
        }
        SettlementSide::Ap => {
            role_account(
                tx,
                &payment.book_id,
                AccountRole::VendorAdvance,
                currency.as_str(),
            )
            .await?
        }
    };
    let lines = match payment.settlement_side {
        SettlementSide::Ar => vec![
            json!({"account_number": advance, "debit": format_money(&residual), "credit": format_money(&Decimal::ZERO)}),
            json!({"account_number": funding, "debit": format_money(&Decimal::ZERO), "credit": format_money(&residual)}),
        ],
        SettlementSide::Ap => vec![
            json!({"account_number": funding, "debit": format_money(&residual), "credit": format_money(&Decimal::ZERO)}),
            json!({"account_number": advance, "debit": format_money(&Decimal::ZERO), "credit": format_money(&residual)}),
        ],
    };
    let desc = format!("reversal of {}", payment.source_ref);
    let (journal_id, _n) = commit_journal(
        tx,
        inv,
        payment.book_id,
        &accounting_date,
        &desc,
        lines,
        &format!("pay:{}#mirror-reverse", payment.payment_id),
    )
    .await
    .map_err(SettlementError::from)?;
    Ok(Some(journal_id))
}

// ---------------------------------------------------------------------------
// the original-payment gate shared by refund/reverse/correct
// ---------------------------------------------------------------------------

/// Lock the record `FOR UPDATE`, assert entity/kind/lifecycle/book — the
/// serialized gateway: concurrent corrections on the same record
/// linearize here, the loser sees `REVERSED` and denies.
async fn lock_original_payment(
    tx: &DatabaseTransaction,
    entity: &Uuid,
    payment_id: &Uuid,
    book_id: Uuid,
) -> Result<PaymentRecord, SettlementError> {
    let p = rows::get_payment_for_update(tx, payment_id)
        .await?
        .ok_or_else(|| SettlementError::not_found("payment_records", *payment_id))?;
    if p.entity_id != *entity {
        return Err(SettlementError::not_found("payment_records", *payment_id));
    }
    if !matches!(p.kind, PaymentKind::Receipt | PaymentKind::Payment) {
        return Err(SettlementError::forbidden("linked_event_not_reversible"));
    }
    if !matches!(p.lifecycle, PaymentLifecycle::Recorded) {
        return Err(SettlementError::forbidden("already_terminal"));
    }
    if p.book_id != book_id {
        return Err(SettlementError::forbidden("book_mismatch"));
    }
    Ok(p)
}

// ---------------------------------------------------------------------------
// corrections.credit.apply — the note settlement draws down through the
// lane's locked allocation path; no journal (the note posted at issue).
// ---------------------------------------------------------------------------

pub async fn apply_credit(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &CreditApplySpec,
) -> Result<PaymentOutcome, SettlementError> {
    match &spec.source {
        CreditSource::ArCreditNote { header_id } => {
            let outcome = receivables::allocations::apply(
                tx,
                ctx,
                inv,
                &receivables::types::ApplySpec {
                    source: receivables::types::SettlementSourceSpec::CreditNote {
                        credit_header_id: *header_id,
                    },
                    targets: ar_targets(&spec.targets),
                },
            )
            .await
            .map_err(SettlementError::from)?;
            let alloc_ids: Vec<Uuid> = outcome
                .allocations
                .iter()
                .map(|a| a.allocation_id)
                .collect();
            Ok(PaymentOutcome {
                result: json!({
                    "settlement_id": outcome.settlement_id.to_string(),
                    "settlement_kind": "CREDIT_NOTE",
                    "settlement_created": outcome.settlement_created,
                    "settlement_residual": format_money(&outcome.residual),
                    "settlement_lifecycle": if outcome.exhausted { "EXHAUSTED" } else { "OPEN" },
                    "allocations": outcome.allocations.iter().map(|a| json!({
                        "open_item_id": a.open_item_id.to_string(),
                        "allocation_id": a.allocation_id.to_string(),
                        "amount": format_money(&a.amount),
                        "open_amount": format_money(&a.open_amount),
                        "lifecycle": a.lifecycle.as_str(),
                    })).collect::<Vec<_>>(),
                }),
                payment_id: Uuid::nil(),
                settlement_id: Some(outcome.settlement_id),
                journal_id: None,
                work_item_id: None,
                deduplicated: false,
                allocations: alloc_ids,
            })
        }
        CreditSource::ApDebitNote { header_id } => {
            let outcome = payables::allocations::apply(
                tx,
                ctx,
                inv,
                &payables::types::ApplySpec {
                    source: payables::types::SettlementSourceSpec::DebitNote {
                        debit_header_id: *header_id,
                    },
                    targets: spec
                        .targets
                        .iter()
                        .map(|t| payables::types::ApplyTarget {
                            open_item_id: t.open_item_id,
                            amount: t.amount,
                        })
                        .collect(),
                },
            )
            .await
            .map_err(SettlementError::from)?;
            let alloc_ids: Vec<Uuid> = outcome
                .allocations
                .iter()
                .map(|a| a.allocation_id)
                .collect();
            Ok(PaymentOutcome {
                result: json!({
                    "settlement_id": outcome.settlement_id.to_string(),
                    "settlement_kind": "DEBIT_NOTE",
                    "settlement_created": outcome.settlement_created,
                    "settlement_residual": format_money(&outcome.residual),
                    "settlement_lifecycle": if outcome.exhausted { "EXHAUSTED" } else { "OPEN" },
                    "allocations": outcome.allocations.iter().map(|a| json!({
                        "open_item_id": a.open_item_id.to_string(),
                        "allocation_id": a.allocation_id.to_string(),
                        "amount": format_money(&a.amount),
                        "open_amount": format_money(&a.open_amount),
                        "lifecycle": a.lifecycle.as_str(),
                    })).collect::<Vec<_>>(),
                }),
                payment_id: Uuid::nil(),
                settlement_id: Some(outcome.settlement_id),
                journal_id: None,
                work_item_id: None,
                deduplicated: false,
                allocations: alloc_ids,
            })
        }
    }
}

// ---------------------------------------------------------------------------
// corrections.refund.apply — claw-back + linked money event
// ---------------------------------------------------------------------------

/// Provider-dedupe outcome for the linked money event: the claim either
/// claimed the (entity, provider, source_event_id) slot, replayed an
/// already-recorded refund, or conflicts on material.
enum RefundDedupe {
    Claimed,
    Replay(Box<PaymentRecord>),
}

/// Claim the provider identity for the linked money event BEFORE any
/// write — a re-delivered provider reversal can never double-apply.
async fn claim_refund_source(
    tx: &DatabaseTransaction,
    entity: &Uuid,
    spec: &RefundApplySpec,
    original: &PaymentRecord,
    direction: &str,
    payment_id: &Uuid,
    command_id: &Uuid,
) -> Result<RefundDedupe, SettlementError> {
    let Some(src) = &spec.provider_source else {
        return Ok(RefundDedupe::Claimed);
    };
    let material = digest::source_material_digest(
        direction,
        &format_money(&spec.amount),
        &original.currency,
        &original.party_id,
        &spec.accounting_date.to_db_string(),
    );
    match rows::claim_source_event(
        tx,
        entity,
        &src.provider,
        &src.source_event_id,
        &material,
        payment_id,
        command_id,
    )
    .await?
    {
        Some(_) => Ok(RefundDedupe::Claimed),
        None => {
            let prior = rows::get_source_event(tx, entity, &src.provider, &src.source_event_id)
                .await?
                .ok_or_else(|| SettlementError::retryable("source_event_claim_race"))?;
            if prior.material_digest != material {
                return Err(SettlementError::idempotency_conflict(
                    "payment_source_events",
                    format!("{}:{}", src.provider, src.source_event_id),
                ));
            }
            let payment = rows::get_payment(tx, &prior.payment_id)
                .await?
                .ok_or_else(|| SettlementError::dependency("source_event_payment_missing"))?;
            Ok(RefundDedupe::Replay(Box::new(payment)))
        }
    }
}

pub async fn apply_refund(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &RefundApplySpec,
) -> Result<PaymentOutcome, SettlementError> {
    let entity = ctx.entity_id();
    if spec.amount <= Decimal::ZERO {
        return Err(SettlementError::forbidden("amount_positive_required"));
    }
    if spec.source_ref.trim().is_empty() {
        return Err(SettlementError::forbidden("source_ref_required"));
    }
    let original =
        lock_original_payment(tx, &entity, &spec.original_payment_id, spec.book_id).await?;
    let side = original.settlement_side;
    if spec.chargeback && side != SettlementSide::Ar {
        return Err(SettlementError::forbidden("chargeback_ar_only"));
    }
    let kind = match (side, spec.chargeback) {
        (SettlementSide::Ar, true) => PaymentKind::Chargeback,
        _ => PaymentKind::Refund,
    };
    let direction = match side {
        SettlementSide::Ar => "OUT",
        SettlementSide::Ap => "IN",
    };
    let refund_payment_id = digest::payment_identity(&entity, kind.as_str(), &spec.source_ref);

    // Provider claim BEFORE any write — the dedupe identity protects the
    // whole composition, not just the record insert.
    match claim_refund_source(
        tx,
        &entity,
        spec,
        &original,
        direction,
        &refund_payment_id,
        &inv.command_id,
    )
    .await?
    {
        RefundDedupe::Replay(prior) => {
            return Ok(payment_outcome_ok(json!({
                "deduplicated": true,
                "payment_id": prior.payment_id.to_string(),
                "kind": prior.kind.as_str(),
                "direction": prior.direction.as_str(),
                "original_payment_id": original.payment_id.to_string(),
                "settlement_id": original.settlement_id.to_string(),
                "journal_id": prior.journal_id.map(|j| j.to_string()),
            })));
        }
        RefundDedupe::Claimed => {}
    }

    // Validate the explicit claw-back list against this settlement's
    // standing allocations — never guessed, never a negative allocation.
    let standing = match side {
        SettlementSide::Ar => standing_allocations_ar(tx, &original.settlement_id)
            .await?
            .into_iter()
            .map(|a| (a.allocation_id, a.open_item_id, a.amount))
            .collect::<Vec<_>>(),
        SettlementSide::Ap => standing_allocations_ap(tx, &original.settlement_id)
            .await?
            .into_iter()
            .map(|a| (a.allocation_id, a.open_item_id, a.amount))
            .collect::<Vec<_>>(),
    };
    let mut claw_ids = spec.clawback_allocations.clone();
    claw_ids.sort();
    claw_ids.dedup();
    for alloc_id in &claw_ids {
        if !standing.iter().any(|(id, _, _)| id == alloc_id) {
            return Err(SettlementError::forbidden(
                "clawback_allocation_not_standing_on_original",
            ));
        }
    }

    // Claw back in §11.3 order — each reversal is a new fact that frees
    // residual inside this same transaction. Driven through the lanes'
    // `allocations::reverse`: `payments::reverse` appends exactly one
    // event per command identity, so it can never compose inside a
    // multi-allocation claw-back.
    let mut clawed = Vec::new();
    let mut claw_reversal_ids: Vec<Uuid> = Vec::new();
    let mut claw_residual = Decimal::ZERO;
    for (alloc_id, open_item_id, amount) in &standing {
        if !claw_ids.contains(alloc_id) {
            continue;
        }
        let (reversal_id, residual_after, item_open_amount, journal_id) = match side {
            SettlementSide::Ar => {
                let r = receivables::allocations::reverse(
                    tx,
                    ctx,
                    inv,
                    &receivables::types::ReverseSpec {
                        allocation_id: *alloc_id,
                        book_id: spec.book_id,
                        accounting_date: spec.accounting_date,
                    },
                )
                .await
                .map_err(SettlementError::from)?;
                (
                    r.reversal_id,
                    r.settlement_residual,
                    r.item_open_amount,
                    r.reversal_journal_id,
                )
            }
            SettlementSide::Ap => {
                let r = payables::allocations::reverse(
                    tx,
                    ctx,
                    inv,
                    &payables::types::ReverseSpec {
                        allocation_id: *alloc_id,
                        book_id: spec.book_id,
                        accounting_date: spec.accounting_date,
                    },
                )
                .await
                .map_err(SettlementError::from)?;
                (
                    r.reversal_id,
                    r.settlement_residual,
                    r.item_open_amount,
                    r.reversal_journal_id,
                )
            }
        };
        // The C05 reclass journal for each clawed allocation — the
        // payment record exists, so `payments::reverse` would have
        // posted it; keyed identically.
        let reclass_jid =
            post_reversal_reclass(tx, inv, &original, *amount, *alloc_id, spec.accounting_date)
                .await?;
        let journal_id = journal_id.or(Some(reclass_jid));
        claw_residual = residual_after;
        claw_reversal_ids.push(reversal_id);
        clawed.push(json!({
            "allocation_id": alloc_id.to_string(),
            "reversal_id": reversal_id.to_string(),
            "open_item_id": open_item_id.to_string(),
            "amount": format_money(amount),
            "item_open_amount": format_money(&item_open_amount),
            "journal_id": journal_id.map(|j| j.to_string()),
        }));
    }

    // One payment-side bookkeeping step for the whole claw-back: copy
    // the freed residual onto the record and narrate once — append-only
    // like every other event.
    if !clawed.is_empty() {
        let fresh = rows::get_payment_for_update(tx, &original.payment_id)
            .await?
            .ok_or_else(|| SettlementError::not_found("payment_records", original.payment_id))?;
        let payment = rows::update_payment_unapplied(tx, &fresh, &claw_residual).await?;
        cor_rows::append_event(
            tx,
            &payment,
            "ALLOCATION_REVERSED",
            "clawback",
            &json!({
                "reversed": clawed,
                "settlement_residual": format_money(&claw_residual),
            }),
            &inv.command_id,
        )
        .await?;
    }

    // The linked money event — AR reuses the C05 command verbatim; AP's
    // vendor-refund (money back IN) has no C05 verb, so the same row
    // shape is composed here.
    let outcome = match side {
        SettlementSide::Ar => {
            let rs = RefundSpec {
                original_payment_id: original.payment_id,
                book_id: spec.book_id,
                source_ref: spec.source_ref.clone(),
                amount: spec.amount,
                accounting_date: spec.accounting_date,
                evidence_id: spec.evidence_id,
                reason: spec.reason.clone(),
            };
            match kind {
                PaymentKind::Chargeback => {
                    let cs = ChargebackSpec {
                        original_payment_id: original.payment_id,
                        book_id: spec.book_id,
                        source_ref: spec.source_ref.clone(),
                        amount: spec.amount,
                        accounting_date: spec.accounting_date,
                        evidence_id: spec.evidence_id,
                        reason: spec.reason.clone(),
                    };
                    payments::chargeback(tx, ctx, inv, &cs).await?
                }
                _ => payments::refund(tx, ctx, inv, &rs).await?,
            }
        }
        SettlementSide::Ap => {
            ap_vendor_refund(tx, ctx, inv, &original, spec, refund_payment_id).await?
        }
    };
    let mut result = outcome.result.clone();
    result["clawed_back"] = json!(clawed);
    result["deduplicated"] = json!(false);
    Ok(PaymentOutcome {
        result,
        allocations: claw_reversal_ids,
        ..outcome
    })
}

/// AP vendor refund — money back IN, linked to the original payment. The
/// AP settlement's residual (freed by claw-back) covers the amount; the
/// journal books `DR funding / CR vendor advance`; the linked record is
/// `REFUND / IN / AP`.
async fn ap_vendor_refund(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    original: &PaymentRecord,
    spec: &RefundApplySpec,
    refund_payment_id: Uuid,
) -> Result<PaymentOutcome, SettlementError> {
    let entity = ctx.entity_id();
    let settlement =
        payables::rows::get_settlement_for_update(tx, &entity, &original.settlement_id)
            .await
            .map_err(SettlementError::from)?
            .ok_or_else(|| {
                SettlementError::not_found("ap_settlement_sources", original.settlement_id)
            })?;
    if settlement.residual < spec.amount {
        return Err(SettlementError::insufficient_residual("original_residual"));
    }
    let new_residual = settlement.residual - spec.amount;
    let new_allocated = settlement.allocated_total + spec.amount;
    let lifecycle = if new_residual.is_zero() {
        payables::types::SettlementLifecycle::Exhausted
    } else {
        payables::types::SettlementLifecycle::Open
    };
    payables::rows::update_settlement_balances(
        tx,
        &settlement,
        &new_allocated,
        &new_residual,
        lifecycle,
        None,
    )
    .await
    .map_err(SettlementError::from)?;

    let (_fid, funding) = funding_account(tx, &original.funding_account_id).await?;
    let currency = crate::finance::context::CurrencyCode::parse(&original.currency)
        .map_err(SettlementError::from)?;
    let advance: String = role_account(
        tx,
        &original.book_id,
        AccountRole::VendorAdvance,
        currency.as_str(),
    )
    .await?;
    let lines = vec![
        json!({"account_number": funding, "debit": format_money(&spec.amount), "credit": format_money(&Decimal::ZERO)}),
        json!({"account_number": advance, "debit": format_money(&Decimal::ZERO), "credit": format_money(&spec.amount)}),
    ];
    let desc = format!("vendor refund of {}", original.source_ref);
    let (journal_id, _n) = commit_journal(
        tx,
        inv,
        original.book_id,
        &spec.accounting_date,
        &desc,
        lines,
        &format!("pay:{refund_payment_id}#refund"),
    )
    .await
    .map_err(SettlementError::from)?;

    let record = PaymentRecord {
        payment_id: refund_payment_id,
        entity_id: entity,
        kind: PaymentKind::Refund,
        direction: PaymentDirection::In,
        party_id: original.party_id,
        book_id: original.book_id,
        currency: original.currency.clone(),
        amount: spec.amount,
        accounting_date: spec.accounting_date,
        funding_account_id: original.funding_account_id,
        source_ref: spec.source_ref.clone(),
        channel: original.channel,
        provider: original.provider.clone(),
        provider_event_id: spec
            .provider_source
            .as_ref()
            .map(|s| s.source_event_id.clone()),
        evidence_id: spec.evidence_id,
        settlement_side: SettlementSide::Ap,
        settlement_id: original.settlement_id,
        beneficiary_id: None,
        beneficiary_revision: None,
        linked_payment_id: Some(original.payment_id),
        intent_id: None,
        paid_by: None,
        paid_reference: None,
        journal_id: Some(journal_id),
        unapplied_amount: Decimal::ZERO,
        lifecycle: PaymentLifecycle::Recorded,
        event_seq: 1,
        created_command_id: inv.command_id,
        created_at: chrono::Utc::now(),
        updated_at: chrono::Utc::now(),
        row_version: 1,
    };
    let record = rows::insert_payment(tx, &record)
        .await?
        .ok_or_else(|| SettlementError::retryable("payment_claim_race"))?;
    rows::append_payment_event(
        tx,
        &record,
        PaymentEventKind::Recorded,
        &json!({
            "kind": "REFUND",
            "direction": "IN",
            "amount": format_money(&spec.amount),
            "original_payment_id": original.payment_id.to_string(),
            "journal_id": journal_id.to_string(),
            "reason": spec.reason,
        }),
        &inv.command_id,
    )
    .await?;
    // The claw-back already bumped the original's row_version — the
    // restamp CASes against the row as it now stands.
    let fresh = rows::get_payment_for_update(tx, &original.payment_id)
        .await?
        .ok_or_else(|| SettlementError::not_found("payment_records", original.payment_id))?;
    let original = rows::update_payment_unapplied(tx, &fresh, &new_residual).await?;
    rows::append_payment_event(
        tx,
        &original,
        PaymentEventKind::Refunded,
        &json!({
            "refund_payment_id": refund_payment_id.to_string(),
            "direction": "IN",
            "amount": format_money(&spec.amount),
            "residual_after": format_money(&new_residual),
        }),
        &inv.command_id,
    )
    .await?;

    Ok(PaymentOutcome {
        result: json!({
            "deduplicated": false,
            "payment_id": refund_payment_id.to_string(),
            "kind": "REFUND",
            "direction": "IN",
            "party_id": original.party_id.to_string(),
            "amount": format_money(&spec.amount),
            "accounting_date": spec.accounting_date.to_db_string(),
            "original_payment_id": original.payment_id.to_string(),
            "settlement_id": original.settlement_id.to_string(),
            "settlement_residual": format_money(&new_residual),
            "journal_id": journal_id.to_string(),
            "work_item_id": null,
        }),
        payment_id: refund_payment_id,
        settlement_id: Some(original.settlement_id),
        journal_id: Some(journal_id),
        work_item_id: None,
        deduplicated: false,
        allocations: vec![],
    })
}

// ---------------------------------------------------------------------------
// corrections.payment.reverse — the whole-event compensating reversal
// ---------------------------------------------------------------------------

/// The reversal core shared by `reverse_payment` and `correct_payment`:
/// every standing allocation reopens, the freed residual mirrors back to
/// funding, settlement closes `REVERSED`, the record marks `REVERSED`
/// and narrates the fact. Returns the reversal detail for the caller.
pub struct ReversalCore {
    /// Per-allocation reversal facts (empty when nothing stood applied).
    pub reversed: Vec<ReversedAllocation>,
    /// Compensating money journal — `None` when residual was already 0.
    pub mirror_journal_id: Option<Uuid>,
    /// Money mirrored back to funding.
    pub residual_returned: Decimal,
    /// Settlement id closed `REVERSED`.
    pub settlement_id: Uuid,
    /// The record's new row state (lifecycle REVERSED, unapplied 0).
    pub payment: PaymentRecord,
}

async fn reverse_payment_core(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    original: &PaymentRecord,
    spec: &PaymentReverseSpec,
) -> Result<ReversalCore, SettlementError> {
    // Tax a bill still uses keeps its advance in place.
    withholding::refuse_if_consumed(tx, &original.entity_id, &original.payment_id).await?;

    // Reopen the exact applied balances — lane `allocations::reverse`
    // per standing allocation under §11.3 stable order.
    let (reversed, _residual_after) = reverse_standing_allocations(
        tx,
        ctx,
        inv,
        &StandingDrive {
            side: original.settlement_side,
            settlement_id: original.settlement_id,
            book_id: spec.book_id,
            accounting_date: spec.accounting_date,
        },
        Some(original),
    )
    .await?;

    // The settlement's full residual mirrors back to funding — money
    // bookkeeping, never a provider cancellation claim.
    let residual = close_settlement_reversed(
        tx,
        &original.entity_id,
        original.settlement_side,
        &original.settlement_id,
    )
    .await?;
    let mirror_journal_id =
        post_money_mirror(tx, inv, original, residual, spec.accounting_date).await?;
    withholding::on_reversed(tx, ctx, inv, original, &spec.accounting_date).await?;

    // The reversals already bumped row_version/event_seq — the close
    // must CAS against the row as it now stands.
    let fresh = rows::get_payment_for_update(tx, &original.payment_id)
        .await?
        .ok_or_else(|| SettlementError::not_found("payment_records", original.payment_id))?;
    let payment = cor_rows::mark_payment_reversed(tx, &fresh).await?;
    cor_rows::append_event(
        tx,
        &payment,
        "REVERSED",
        "whole",
        &json!({
            "reversed_allocations": reversed.iter().map(|r| r.allocation_id.to_string()).collect::<Vec<_>>(),
            "residual_returned": format_money(&residual),
            "mirror_journal_id": mirror_journal_id.map(|j| j.to_string()),
            "reason": spec.reason,
        }),
        &inv.command_id,
    )
    .await?;

    Ok(ReversalCore {
        reversed,
        mirror_journal_id,
        residual_returned: residual,
        settlement_id: original.settlement_id,
        payment,
    })
}

pub async fn reverse_payment(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &PaymentReverseSpec,
) -> Result<PaymentOutcome, SettlementError> {
    let entity = ctx.entity_id();
    let original = lock_original_payment(tx, &entity, &spec.payment_id, spec.book_id).await?;
    let core = reverse_payment_core(tx, ctx, inv, &original, spec).await?;

    let correction_id = cor_rows::correction_identity(&inv.command_id);
    cor_rows::insert_correction(
        tx,
        &cor_rows::CorrectionRow {
            correction_id,
            entity_id: entity,
            kind: "REVERSAL".into(),
            original_payment_id: Some(original.payment_id),
            corrected_payment_id: None,
            settlement_id: Some(core.settlement_id),
            subject_ref: None,
            journal_id: core.mirror_journal_id,
            amount_moved: core.residual_returned,
            currency: original.currency.clone(),
            reason: spec.reason.clone().unwrap_or_default(),
            evidence_id: spec.evidence_id,
            command_id: inv.command_id,
        },
    )
    .await?;

    Ok(PaymentOutcome {
        result: json!({
            "payment_id": original.payment_id.to_string(),
            "kind": original.kind.as_str(),
            "direction": original.direction.as_str(),
            "lifecycle": "REVERSED",
            "settlement_id": core.settlement_id.to_string(),
            "correction_id": correction_id.to_string(),
            "reversed_allocations": core.reversed.iter().map(|r| json!({
                "allocation_id": r.allocation_id.to_string(),
                "reversal_id": r.reversal_id.to_string(),
                "open_item_id": r.open_item_id.to_string(),
                "amount": format_money(&r.amount),
                "journal_id": r.journal_id.map(|j| j.to_string()),
            })).collect::<Vec<_>>(),
            "mirror_journal_id": core.mirror_journal_id.map(|j| j.to_string()),
            "residual_returned": format_money(&core.residual_returned),
        }),
        payment_id: original.payment_id,
        settlement_id: Some(core.settlement_id),
        journal_id: core.mirror_journal_id,
        work_item_id: None,
        deduplicated: false,
        allocations: vec![],
    })
}

// ---------------------------------------------------------------------------
// corrections.payment.correct — reversal + re-record, one identity
// ---------------------------------------------------------------------------

pub async fn correct_payment(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &PaymentCorrectSpec,
    corrected_withholding: Option<&Option<WithholdingInput>>,
) -> Result<PaymentOutcome, SettlementError> {
    let entity = ctx.entity_id();
    // Said nothing about the tax: the corrected record carries it forward.
    let tax = match corrected_withholding {
        Some(stated) => stated.clone(),
        None => withholding::carried(tx, &spec.original_payment_id).await?,
    };
    if spec.reason.trim().is_empty() {
        return Err(SettlementError::forbidden("reason_required"));
    }
    let original =
        lock_original_payment(tx, &entity, &spec.original_payment_id, spec.book_id).await?;
    if spec.corrected_source_ref == original.source_ref {
        // The same natural key can never name both records — a real
        // re-record always carries its own reference.
        return Err(SettlementError::forbidden("source_ref_reuse"));
    }
    if spec.corrected_amount <= Decimal::ZERO {
        return Err(SettlementError::forbidden("amount_positive_required"));
    }

    // Reversal first — the original's applied money reopens and its
    // residual mirrors back to funding.
    let core = reverse_payment_core(
        tx,
        ctx,
        inv,
        &original,
        &PaymentReverseSpec {
            payment_id: original.payment_id,
            book_id: spec.book_id,
            accounting_date: spec.accounting_date,
            reason: Some(spec.reason.clone()),
            evidence_id: spec.evidence_id,
        },
    )
    .await?;

    // Re-record the corrected fact — currency is the original's (a
    // currency correction is a new declaration, not an edit).
    let corrected_spec = RecordSpec {
        source_ref: spec.corrected_source_ref.clone(),
        amount: spec.corrected_amount,
        currency: original.currency.clone(),
        party_id: spec.corrected_party_id,
        book_id: spec.book_id,
        funding_account_id: spec.corrected_funding_account_id,
        accounting_date: spec.accounting_date,
        channel: spec.corrected_channel,
        evidence_id: spec.evidence_id,
        provider_source: None,
        beneficiary_id: spec.corrected_beneficiary_id.or(original.beneficiary_id),
        targets: spec.corrected_targets.clone(),
    };
    let corrected =
        withholding::record(tx, ctx, inv, original.kind, &corrected_spec, tax.as_ref()).await?;

    cor_rows::append_event(
        tx,
        &core.payment,
        "CORRECTED",
        "whole",
        &json!({
            "corrected_payment_id": corrected.payment_id.to_string(),
            "corrected_source_ref": spec.corrected_source_ref,
            "reason": spec.reason,
        }),
        &inv.command_id,
    )
    .await?;

    let correction_id = cor_rows::correction_identity(&inv.command_id);
    cor_rows::insert_correction(
        tx,
        &cor_rows::CorrectionRow {
            correction_id,
            entity_id: entity,
            kind: "CORRECTION".into(),
            original_payment_id: Some(original.payment_id),
            corrected_payment_id: Some(corrected.payment_id),
            settlement_id: corrected.settlement_id.or(Some(core.settlement_id)),
            subject_ref: None,
            journal_id: core.mirror_journal_id,
            amount_moved: spec.corrected_amount,
            currency: original.currency.clone(),
            reason: spec.reason.clone(),
            evidence_id: spec.evidence_id,
            command_id: inv.command_id,
        },
    )
    .await?;

    let mut result = corrected.result.clone();
    result["original_payment_id"] = json!(original.payment_id.to_string());
    result["corrected_payment_id"] = json!(corrected.payment_id.to_string());
    result["correction_id"] = json!(correction_id.to_string());
    result["reversal"] = json!({
        "reversed_allocations": core.reversed.iter().map(|r| json!({
            "allocation_id": r.allocation_id.to_string(),
            "reversal_id": r.reversal_id.to_string(),
            "open_item_id": r.open_item_id.to_string(),
            "amount": format_money(&r.amount),
        })).collect::<Vec<_>>(),
        "mirror_journal_id": core.mirror_journal_id.map(|j| j.to_string()),
        "residual_returned": format_money(&core.residual_returned),
        "original_settlement_id": core.settlement_id.to_string(),
    });
    Ok(PaymentOutcome {
        result,
        payment_id: corrected.payment_id,
        settlement_id: corrected.settlement_id.or(Some(core.settlement_id)),
        journal_id: corrected.journal_id,
        work_item_id: None,
        deduplicated: false,
        allocations: corrected.allocations.clone(),
    })
}

// ---------------------------------------------------------------------------
// corrections.credit.unwind — void integration: reverse the consumed
// allocations of a voided note's settlement and close it REVERSED.
// ---------------------------------------------------------------------------

pub async fn unwind_credit(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &CreditUnwindSpec,
) -> Result<PaymentOutcome, SettlementError> {
    let entity = ctx.entity_id();
    let (header_id, want_kind, kind_str) = match &spec.source {
        CreditSource::ArCreditNote { header_id } => {
            (*header_id, dty::DocumentKind::CreditNote, "CREDIT_NOTE")
        }
        CreditSource::ApDebitNote { header_id } => {
            (*header_id, dty::DocumentKind::DebitNote, "DEBIT_NOTE")
        }
    };
    let header = doc_rows::get_header_for_update(tx, &entity, &header_id)
        .await
        .map_err(SettlementError::from)?
        .ok_or_else(|| SettlementError::not_found("commercial_headers_v2", header_id))?;
    if header.kind != want_kind {
        return Err(SettlementError::forbidden("note_kind_mismatch"));
    }
    // Void integration — the unwind only fires after the document voided;
    // an issued note's credits stay put.
    if header.status != dty::DocumentStatus::Void {
        return Err(SettlementError::forbidden("note_not_voided"));
    }
    if header.book_id != Some(spec.book_id) {
        return Err(SettlementError::forbidden("book_mismatch"));
    }

    let side = match spec.source {
        CreditSource::ArCreditNote { .. } => SettlementSide::Ar,
        CreditSource::ApDebitNote { .. } => SettlementSide::Ap,
    };
    // The settlement is lazy — a note voided before its first apply never
    // materialized one; nothing to unwind.
    let settlement_id = match side {
        SettlementSide::Ar => {
            match receivables::rows::get_settlement_by_ref_for_update(
                tx,
                &entity,
                receivables::types::SettlementKind::CreditNote,
                &header_id.to_string(),
            )
            .await
            .map_err(SettlementError::from)?
            {
                Some(s) => s.settlement_id,
                None => {
                    return Ok(payment_outcome_ok(json!({
                        "unwound": false,
                        "reason": "settlement_never_materialized",
                    })))
                }
            }
        }
        SettlementSide::Ap => {
            match payables::rows::get_settlement_by_ref_for_update(
                tx,
                &entity,
                payables::types::SettlementKind::DebitNote,
                &header_id.to_string(),
            )
            .await
            .map_err(SettlementError::from)?
            {
                Some(s) => s.settlement_id,
                None => {
                    return Ok(payment_outcome_ok(json!({
                        "unwound": false,
                        "reason": "settlement_never_materialized",
                    })))
                }
            }
        }
    };

    // Reverse every consumed allocation — the void journal already
    // mirrored the accounting, so no money leg posts here.
    let (reversed, _residual_after) = reverse_standing_allocations(
        tx,
        ctx,
        inv,
        &StandingDrive {
            side,
            settlement_id,
            book_id: spec.book_id,
            accounting_date: spec.accounting_date,
        },
        // Note settlements have no payment record — C05's reversal
        // posts no reclass journal for them (the void mirror stands).
        None,
    )
    .await?;

    close_settlement_reversed(tx, &entity, side, &settlement_id).await?;

    let correction_id = cor_rows::correction_identity(&inv.command_id);
    let moved: Decimal = reversed.iter().fold(Decimal::ZERO, |a, r| a + r.amount);
    cor_rows::insert_correction(
        tx,
        &cor_rows::CorrectionRow {
            correction_id,
            entity_id: entity,
            kind: "UNWIND".into(),
            original_payment_id: None,
            corrected_payment_id: None,
            settlement_id: Some(settlement_id),
            subject_ref: Some(header_id.to_string()),
            journal_id: None,
            amount_moved: moved,
            currency: header.currency.clone(),
            reason: spec.reason.clone().unwrap_or_default(),
            evidence_id: None,
            command_id: inv.command_id,
        },
    )
    .await?;

    Ok(PaymentOutcome {
        result: json!({
            "unwound": true,
            "settlement_id": settlement_id.to_string(),
            "settlement_kind": kind_str,
            "correction_id": correction_id.to_string(),
            "unwound_allocations": reversed.iter().map(|r| json!({
                "allocation_id": r.allocation_id.to_string(),
                "reversal_id": r.reversal_id.to_string(),
                "open_item_id": r.open_item_id.to_string(),
                "amount": format_money(&r.amount),
            })).collect::<Vec<_>>(),
        }),
        payment_id: Uuid::nil(),
        settlement_id: Some(settlement_id),
        journal_id: None,
        work_item_id: None,
        deduplicated: false,
        allocations: reversed.iter().map(|r| r.reversal_id).collect(),
    })
}

fn payment_outcome_ok(result: Value) -> PaymentOutcome {
    PaymentOutcome {
        payment_id: Uuid::nil(),
        settlement_id: None,
        journal_id: None,
        work_item_id: None,
        deduplicated: false,
        allocations: vec![],
        result,
    }
}
