//! FX settlement handlers — `fx.receipt.record` / `fx.payment.record` /
//! `fx.unapplied.apply` / `fx.allocation.reverse`. The money event books
//! through the same C05 `payment_records` spine (transaction currency on
//! the row, functional on the journal) while the conversion legs land on
//! this lane's append-only spine (`fx_conversions`) binding the exact
//! stored rate version used.
//!
//! Realized FX on each allocated leg:
//!   AR receipt — `alloc_f − cleared` (+ = gain, CR gain / DR loss);
//!   AP payment — `cleared − alloc_f` (+ = gain, CR gain / DR loss).
//! The residual parks at the settlement's bound rate (`PARK` leg), and
//! later residual movement (apply/reverse) prices at that SAME bound
//! rate — the residual functional is always `residual_tx × bound_rate`,
//! never refetched, never re-picked.

use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DatabaseTransaction};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::finance::commands::uow::Invocation;
use crate::finance::commercial::master_data::beneficiaries;
use crate::finance::commercial::master_data::parties;
use crate::finance::commercial::master_data::types::PartyRoleKind;
use crate::finance::context::entity::get_entity_profile;
use crate::finance::context::values::CurrencyCode;
use crate::finance::context::AccountingDate;
use crate::finance::{payables, receivables, settlements};
use crate::render::format_money;

use super::carry;
use super::error::FxError;
use super::rates;
use super::rows;
use super::types::*;

/// What a money-command handler hands back to the service layer.
pub struct FxOutcome {
    /// Receipt/result JSON for the command receipt.
    pub result: serde_json::Value,
    /// The payment row (record/apply/reverse touch it).
    pub payment_id: Option<Uuid>,
    /// The settlement source row.
    pub settlement_id: Option<Uuid>,
    /// Allocation ids created/reversed.
    pub allocation_ids: Vec<Uuid>,
    /// Conversion rows written.
    pub conversion_ids: Vec<Uuid>,
    /// The committed journal (record/apply/reverse all post one).
    pub journal_id: Option<Uuid>,
}

async fn funding(tx: &DatabaseTransaction, account_id: &Uuid) -> Result<(Uuid, String), FxError> {
    if !rows::funding_account_exists(tx, account_id).await? {
        return Err(FxError::not_found("chart_of_accounts", account_id));
    }
    let number = rows::account_number_of(tx, account_id)
        .await?
        .ok_or_else(|| FxError::not_found("chart_of_accounts", account_id))?;
    Ok((*account_id, number))
}

/// The party must exist in this entity and hold the live role the kind
/// demands (CUSTOMER for receipts, VENDOR for payments).
async fn require_party_role(
    tx: &DatabaseTransaction,
    entity: &Uuid,
    party_id: &Uuid,
    role: PartyRoleKind,
) -> Result<(), FxError> {
    let party = parties::get(tx, *party_id)
        .await
        .map_err(FxError::from)?
        .ok_or_else(|| FxError::not_found("parties", party_id))?;
    if party.entity_id != *entity {
        return Err(FxError::not_found("parties", party_id));
    }
    let roles = parties::live_roles(tx, *party_id)
        .await
        .map_err(FxError::from)?;
    if !roles.iter().any(|r| r.role == role) {
        return Err(FxError::forbidden(format!(
            "party_role_required:{}",
            role.as_str()
        )));
    }
    Ok(())
}

/// Provider-source claim — identical semantics to C05's
/// `claim_provider_source` (a provider event dedupes domain-wide,
/// independently of the request key).
async fn claim_provider_source(
    tx: &DatabaseTransaction,
    entity: &Uuid,
    spec: &FxRecordSpec,
    payment_id: &Uuid,
    direction: &str,
    command_id: &Uuid,
) -> Result<Option<settlements::types::PaymentRecord>, FxError> {
    let Some(src) = &spec.provider_source else {
        return Ok(None);
    };
    let material = settlements::digest::source_material_digest(
        direction,
        &format_money(&spec.amount),
        &spec.currency,
        &spec.party_id,
        &spec.accounting_date.to_db_string(),
    );
    match settlements::rows::claim_source_event(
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
        Some(_) => Ok(None),
        None => {
            let prior = settlements::rows::get_source_event(
                tx,
                entity,
                &src.provider,
                &src.source_event_id,
            )
            .await?
            .ok_or_else(|| FxError::retryable("source_event_claim_race"))?;
            if prior.material_digest != material {
                return Err(FxError::idempotency_conflict(
                    "payment_source_events",
                    format!("{}:{}", src.provider, src.source_event_id),
                ));
            }
            let payment = settlements::rows::get_payment(tx, &prior.payment_id)
                .await?
                .ok_or_else(|| FxError::dependency("source_event_payment_missing"))?;
            Ok(Some(payment))
        }
    }
}

/// The declared-material gate on an already-recorded payment — natural-
/// key collision is an idempotency check, not a merge.
fn require_same_payment(
    prior: &settlements::types::PaymentRecord,
    spec: &FxRecordSpec,
) -> Result<(), FxError> {
    if prior.amount != spec.amount
        || prior.currency != spec.currency
        || prior.party_id != spec.party_id
        || prior.book_id != spec.book_id
        || prior.accounting_date != spec.accounting_date
        || prior.funding_account_id != spec.funding_account_id
    {
        return Err(FxError::idempotency_conflict(
            "payment_records",
            &spec.source_ref,
        ));
    }
    Ok(())
}

fn payment_json(
    p: &settlements::types::PaymentRecord,
    deduplicated: bool,
    extra: &serde_json::Map<String, Value>,
) -> serde_json::Value {
    let mut v = json!({
        "deduplicated": deduplicated,
        "payment_id": p.payment_id.to_string(),
        "kind": p.kind.as_str(),
        "direction": p.direction.as_str(),
        "party_id": p.party_id.to_string(),
        "book_id": p.book_id.to_string(),
        "currency": p.currency,
        "amount": format_money(&p.amount),
        "accounting_date": p.accounting_date.to_db_string(),
        "settlement_id": p.settlement_id.to_string(),
        "journal_id": p.journal_id.map(|j| j.to_string()),
        "unapplied_amount": format_money(&p.unapplied_amount),
    });
    v.as_object_mut().unwrap().extend(extra.clone());
    v
}

/// The declared-facts gate when the AR settlement row already exists.
fn require_declared_ar(
    existing: &receivables::types::SettlementSource,
    spec: &FxRecordSpec,
) -> Result<(), FxError> {
    if existing.declared_total != spec.amount
        || existing.currency != spec.currency
        || existing.accounting_date != spec.accounting_date
        || existing.party_id != spec.party_id
        || existing.book_id != Some(spec.book_id)
    {
        return Err(FxError::idempotency_conflict(
            "ar_settlement_sources",
            &spec.source_ref,
        ));
    }
    Ok(())
}

/// Mirror for AP.
fn require_declared_ap(
    existing: &payables::types::SettlementSource,
    spec: &FxRecordSpec,
) -> Result<(), FxError> {
    if existing.declared_total != spec.amount
        || existing.currency != spec.currency
        || existing.accounting_date != spec.accounting_date
        || existing.party_id != spec.party_id
        || existing.book_id != Some(spec.book_id)
    {
        return Err(FxError::idempotency_conflict(
            "ap_settlement_sources",
            &spec.source_ref,
        ));
    }
    Ok(())
}

/// Per-allocation clearing: convert the allocated amount at the bound
/// rate, compute the proportional carry clear, write the SETTLE leg.
/// Returns `(alloc_f, cleared, recognized, conversion_id)`.
///
/// `open_before` is the item's open amount BEFORE this apply (the lane's
/// `AppliedAllocation.open_amount` is post-apply — add `amount` back).
#[allow(clippy::too_many_arguments)]
async fn settle_item_leg(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    book_id: &Uuid,
    slot: usize,
    side: settlements::types::SettlementSide,
    allocation_id: &Uuid,
    open_item_id: &Uuid,
    amount: &Decimal,
    open_before: &Decimal,
    bound: &BoundRate,
    transaction: &CurrencyCode,
    accounting_date: &AccountingDate,
    journal_id: Option<Uuid>,
    advance_delta: Decimal,
) -> Result<(Decimal, Decimal, Decimal, Uuid), FxError> {
    let conv = carry::convert_at(*amount, transaction, bound)?;
    let alloc_f = conv.functional_amount;
    if !carry::has_issue_conversion(tx, open_item_id).await? {
        return Err(FxError::rate_required(format!(
            "item_carry_unpriced:{open_item_id}"
        )));
    }
    let carry_before = carry::current(tx, open_item_id).await?;
    let cleared = carry::proportional_clear(carry_before, *amount, *open_before);
    // income-signed: AR gains when received-functional exceeds carry;
    // AP gains when the carry exceeded paid-functional.
    let recognized = match side {
        settlements::types::SettlementSide::Ar => alloc_f - cleared,
        settlements::types::SettlementSide::Ap => cleared - alloc_f,
    };
    let conversion_id = carry::record(
        tx,
        inv,
        book_id,
        &format!("settle:{slot}"),
        ConversionPurpose::Settle,
        bound,
        *amount,
        transaction,
        &conv,
        -cleared,
        advance_delta,
        recognized,
        accounting_date,
        SubjectKind::Allocation,
        *allocation_id,
        journal_id,
        json!({
            "open_item_id": open_item_id.to_string(),
            "carry_before": format_money(&carry_before),
            "carry_cleared": format_money(&cleared),
            "open_before": format_money(open_before),
        }),
    )
    .await?;
    Ok((alloc_f, cleared, recognized, conversion_id))
}

// ---------------------------------------------------------------------------
// record — fx.receipt.record / fx.payment.record
// ---------------------------------------------------------------------------

/// Book a non-functional money event and allocate it. `kind` is
/// `RECEIPT` (money in, AR side) or `PAYMENT` (money out, AP side). The
/// journal posts functional legs `funding ↔ control+advance+fx`; when
/// `targets` is empty the whole amount parks on the settlement residual
/// at the bound rate.
pub async fn record(
    tx: &DatabaseTransaction,
    ctx: &crate::finance::authorization::ResolvedExecutionContext,
    inv: &Invocation,
    kind: settlements::types::PaymentKind,
    spec: &FxRecordSpec,
) -> Result<FxOutcome, FxError> {
    let entity = ctx.entity_id();
    let (direction, side, required_role) = match kind {
        settlements::types::PaymentKind::Receipt => (
            "IN",
            settlements::types::SettlementSide::Ar,
            PartyRoleKind::Customer,
        ),
        settlements::types::PaymentKind::Payment => (
            "OUT",
            settlements::types::SettlementSide::Ap,
            PartyRoleKind::Vendor,
        ),
        _ => return Err(FxError::forbidden("kind_not_recordable")),
    };
    if spec.amount <= Decimal::ZERO {
        return Err(FxError::forbidden("amount_positive_required"));
    }
    if spec.source_ref.trim().is_empty() {
        return Err(FxError::forbidden("source_ref_required"));
    }
    if spec.source_ref.len() > 127 {
        return Err(FxError::forbidden("source_ref_length:127"));
    }
    if spec.targets.len() > 10_000 {
        return Err(FxError::forbidden("targets_bound:10000"));
    }
    let currency = CurrencyCode::parse(&spec.currency)
        .map_err(|_| FxError::forbidden(format!("currency:invalid:{}", spec.currency)))?;

    // Functional check comes FIRST — functional-currency money belongs on
    // `payments.*`; the FX lane never books a same-currency record (that
    // would smuggle in the banned 1:1).
    let profile = get_entity_profile(tx, entity)
        .await?
        .ok_or_else(|| FxError::dependency("entity_profile_missing"))?;
    if currency == profile.functional_currency {
        return Err(FxError::forbidden("functional_currency:use_payments_lane"));
    }
    if spec.book_id != ctx.book_id().unwrap_or(spec.book_id) {
        return Err(FxError::forbidden("book_mismatch:context"));
    }

    let (funding_account_id, funding_number) = funding(tx, &spec.funding_account_id).await?;
    require_party_role(tx, &entity, &spec.party_id, required_role).await?;

    let settlement_id = match side {
        settlements::types::SettlementSide::Ar => {
            receivables::digest::settlement_identity(&entity, "RECEIPT", &spec.source_ref)
        }
        settlements::types::SettlementSide::Ap => {
            payables::digest::settlement_identity(&entity, "PAYMENT", &spec.source_ref)
        }
    };
    let payment_id =
        settlements::digest::payment_identity(&entity, kind.as_str(), &spec.source_ref);

    // EARLY natural-key dedupe — before ANY write (rate resolution
    // included): a different-key duplicate must recognize NOTHING again —
    // no journal, no conversions, no allocation events.
    if let Some(prior) = settlements::rows::get_payment(tx, &payment_id).await? {
        require_same_payment(&prior, spec)?;
        return Ok(FxOutcome {
            result: payment_json(&prior, true, &serde_json::Map::new()),
            payment_id: Some(prior.payment_id),
            settlement_id: Some(prior.settlement_id),
            allocation_ids: vec![],
            conversion_ids: vec![],
            journal_id: prior.journal_id,
        });
    }

    // Provider source identity — claim BEFORE any write; a replayed event
    // returns the recorded payment verbatim under a fresh request key.
    if let Some(prior) =
        claim_provider_source(tx, &entity, spec, &payment_id, direction, &inv.command_id).await?
    {
        return Ok(FxOutcome {
            result: payment_json(&prior, true, &serde_json::Map::new()),
            payment_id: Some(prior.payment_id),
            settlement_id: Some(prior.settlement_id),
            allocation_ids: vec![],
            conversion_ids: vec![],
            journal_id: prior.journal_id,
        });
    }

    // Beneficiary pin for payments — declared beneficiary must resolve to
    // the party's ACTIVE revision.
    let beneficiary_pin: Option<(Uuid, i64)> = if kind == settlements::types::PaymentKind::Payment {
        match spec.beneficiary_id {
            Some(ben_id) => {
                let ben = beneficiaries::get(tx, ben_id)
                    .await
                    .map_err(FxError::from)?
                    .ok_or_else(|| FxError::not_found("beneficiary_details", ben_id))?;
                if ben.entity_id != entity {
                    return Err(FxError::not_found("beneficiary_details", ben_id));
                }
                if ben.party_id != spec.party_id {
                    return Err(FxError::forbidden("beneficiary_party_mismatch"));
                }
                if ben.status
                    != crate::finance::commercial::master_data::types::BeneficiaryStatus::Active
                {
                    return Err(FxError::forbidden("beneficiary_inactive"));
                }
                Some((ben_id, ben.current_revision))
            }
            None => None,
        }
    } else {
        None
    };

    // The bound rate — explicit pin wins; else newest version effective
    // on or before the posting date. Missing → RATE_REQUIRED (block or
    // `fx.rates.manual`), never a fallback.
    let bound = rates::require_bound(
        tx,
        &entity,
        &currency,
        &profile.functional_currency,
        spec.rate_version_id,
        &spec.accounting_date,
    )
    .await?;

    // Eager settlement — the money event's settlement exists from the
    // record onward; the apply path re-locks and validates.
    let mut settlement_created = false;
    match side {
        settlements::types::SettlementSide::Ar => {
            let s = receivables::types::SettlementSource {
                settlement_id,
                entity_id: entity,
                kind: receivables::types::SettlementKind::Receipt,
                source_ref: spec.source_ref.clone(),
                party_id: spec.party_id,
                book_id: Some(spec.book_id),
                currency: spec.currency.clone(),
                declared_total: spec.amount,
                allocated_total: Decimal::ZERO,
                residual: spec.amount,
                accounting_date: spec.accounting_date,
                journal_id: None,
                lifecycle: receivables::types::SettlementLifecycle::Open,
                created_command_id: inv.command_id,
                created_at: None,
                row_version: 1,
            };
            if receivables::rows::insert_settlement(tx, &s)
                .await?
                .is_some()
            {
                settlement_created = true;
            } else {
                let existing = receivables::rows::get_settlement_by_ref_for_update(
                    tx,
                    &entity,
                    receivables::types::SettlementKind::Receipt,
                    &spec.source_ref,
                )
                .await?
                .ok_or_else(|| FxError::retryable("settlement_claim_race"))?;
                require_declared_ar(&existing, spec)?;
            }
        }
        settlements::types::SettlementSide::Ap => {
            let (ben_id, ben_rev) = beneficiary_pin
                .map(|(b, r)| (Some(b), Some(r)))
                .unwrap_or((None, None));
            let s = payables::types::SettlementSource {
                settlement_id,
                entity_id: entity,
                kind: payables::types::SettlementKind::Payment,
                source_ref: spec.source_ref.clone(),
                party_id: spec.party_id,
                book_id: Some(spec.book_id),
                currency: spec.currency.clone(),
                declared_total: spec.amount,
                allocated_total: Decimal::ZERO,
                residual: spec.amount,
                accounting_date: spec.accounting_date,
                journal_id: None,
                beneficiary_id: ben_id,
                beneficiary_revision: ben_rev,
                lifecycle: payables::types::SettlementLifecycle::Open,
                created_command_id: inv.command_id,
                created_at: None,
                row_version: 1,
            };
            if payables::rows::insert_settlement(tx, &s).await?.is_some() {
                settlement_created = true;
            } else {
                let existing = payables::rows::get_settlement_by_ref_for_update(
                    tx,
                    &entity,
                    payables::types::SettlementKind::Payment,
                    &spec.source_ref,
                )
                .await?
                .ok_or_else(|| FxError::retryable("settlement_claim_race"))?;
                require_declared_ap(&existing, spec)?;
            }
        }
    }

    // Drive the typed allocation command — locks settlement + items in
    // stable order, validates residuals under lock.
    let mut applied: Decimal = Decimal::ZERO;
    let mut allocations: Vec<(Uuid, Uuid, Decimal, Decimal)> = Vec::new(); // (allocation_id, item_id, amount, open_before)
    if !spec.targets.is_empty() {
        match side {
            settlements::types::SettlementSide::Ar => {
                let outcome = receivables::allocations::apply(
                    tx,
                    ctx,
                    inv,
                    &receivables::types::ApplySpec {
                        source: receivables::types::SettlementSourceSpec::Receipt {
                            source_ref: spec.source_ref.clone(),
                            declared_total: spec.amount,
                            accounting_date: spec.accounting_date,
                        },
                        targets: spec
                            .targets
                            .iter()
                            .map(|t| receivables::types::ApplyTarget {
                                open_item_id: t.open_item_id,
                                amount: t.amount,
                            })
                            .collect(),
                    },
                )
                .await?;
                applied = outcome.allocations.iter().map(|a| a.amount).sum();
                allocations = outcome
                    .allocations
                    .iter()
                    .map(|a| {
                        (
                            a.allocation_id,
                            a.open_item_id,
                            a.amount,
                            a.open_amount + a.amount,
                        )
                    })
                    .collect();
            }
            settlements::types::SettlementSide::Ap => {
                let outcome = payables::allocations::apply(
                    tx,
                    ctx,
                    inv,
                    &payables::types::ApplySpec {
                        source: payables::types::SettlementSourceSpec::Payment {
                            source_ref: spec.source_ref.clone(),
                            declared_total: spec.amount,
                            accounting_date: spec.accounting_date,
                            beneficiary_id: beneficiary_pin.map(|(b, _)| b),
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
                .await?;
                applied = outcome.allocations.iter().map(|a| a.amount).sum();
                allocations = outcome
                    .allocations
                    .iter()
                    .map(|a| {
                        (
                            a.allocation_id,
                            a.open_item_id,
                            a.amount,
                            a.open_amount + a.amount,
                        )
                    })
                    .collect();
            }
        }
    }
    let residual_tx = spec.amount - applied;
    if residual_tx < Decimal::ZERO {
        return Err(FxError::insufficient_residual("settlement_residual"));
    }

    // Functional legs: convert each allocated leg + the residual at the
    // bound rate, clearing proportional carry per item.
    let received = carry::convert_at(spec.amount, &currency, &bound)?;
    let parked = carry::convert_at(residual_tx, &currency, &bound)?;

    let mut control_total = Decimal::ZERO;
    let mut recognized_total = Decimal::ZERO;
    let mut conversion_ids = Vec::new();
    for (slot, (allocation_id, item_id, amount, open_before)) in allocations.iter().enumerate() {
        let (alloc_f, cleared, recognized, cid) = settle_item_leg(
            tx,
            inv,
            &spec.book_id,
            slot,
            side,
            allocation_id,
            item_id,
            amount,
            open_before,
            &bound,
            &currency,
            &spec.accounting_date,
            None,
            Decimal::ZERO,
        )
        .await?;
        control_total += cleared;
        recognized_total += recognized;
        conversion_ids.push(cid);
        let _ = alloc_f;
    }

    // The residual parks at the bound rate — the PARK leg binds the rate
    // the settlement's unapplied residual carries at.
    let park_id = if residual_tx > Decimal::ZERO {
        let cid = carry::record(
            tx,
            inv,
            &spec.book_id,
            "park:0",
            ConversionPurpose::Park,
            &bound,
            residual_tx,
            &currency,
            &parked,
            Decimal::ZERO,
            parked.functional_amount,
            Decimal::ZERO,
            &spec.accounting_date,
            SubjectKind::Settlement,
            settlement_id,
            None,
            json!({"residual_tx": format_money(&residual_tx)}),
        )
        .await?;
        conversion_ids.push(cid);
        Some(cid)
    } else {
        None
    };
    let _ = park_id;

    // The money journal (functional legs):
    //   receipt — DR funding received_f / CR control Σcleared /
    //             CR advance parked_f / CR gain |DR loss| Σrecognized
    //   payment — DR control Σcleared / DR advance parked_f /
    //             DR loss |CR gain| / CR funding paid_f
    let control_role = match side {
        settlements::types::SettlementSide::Ar => role::AR_CONTROL,
        settlements::types::SettlementSide::Ap => role::AP_CONTROL,
    };
    let advance_role = match side {
        settlements::types::SettlementSide::Ar => role::CUSTOMER_ADVANCE,
        settlements::types::SettlementSide::Ap => role::VENDOR_ADVANCE,
    };
    let control_number =
        role_account_number(tx, &spec.book_id, control_role, currency.as_str()).await?;
    let advance_number =
        role_account_number(tx, &spec.book_id, advance_role, currency.as_str()).await?;

    let mut lines: Vec<Value> = Vec::new();
    let desc = match kind {
        settlements::types::PaymentKind::Receipt => {
            format!("fx receipt {}", spec.source_ref)
        }
        settlements::types::PaymentKind::Payment => {
            format!("fx payment {}", spec.source_ref)
        }
        _ => unreachable!(),
    };
    match direction {
        "IN" => {
            lines.push(json!({
                "account_number": funding_number,
                "debit": format_money(&received.functional_amount),
                "credit": format_money(&Decimal::ZERO),
            }));
            if control_total > Decimal::ZERO {
                lines.push(json!({
                    "account_number": control_number,
                    "debit": format_money(&Decimal::ZERO),
                    "credit": format_money(&control_total),
                }));
            }
            if parked.functional_amount > Decimal::ZERO {
                lines.push(json!({
                    "account_number": advance_number,
                    "debit": format_money(&Decimal::ZERO),
                    "credit": format_money(&parked.functional_amount),
                }));
            }
        }
        _ => {
            if control_total > Decimal::ZERO {
                lines.push(json!({
                    "account_number": control_number,
                    "debit": format_money(&control_total),
                    "credit": format_money(&Decimal::ZERO),
                }));
            }
            if parked.functional_amount > Decimal::ZERO {
                lines.push(json!({
                    "account_number": advance_number,
                    "debit": format_money(&parked.functional_amount),
                    "credit": format_money(&Decimal::ZERO),
                }));
            }
            lines.push(json!({
                "account_number": funding_number,
                "debit": format_money(&Decimal::ZERO),
                "credit": format_money(&received.functional_amount),
            }));
        }
    }
    // Realized FX leg — income-signed `recognized_total`; AR gains credit
    // the gain account, AP losses debit the loss account.
    push_fx_leg(
        tx,
        &mut lines,
        &spec.book_id,
        side,
        recognized_total,
        &currency,
    )
    .await?;

    let (journal_id, _journal_number) =
        crate::finance::commercial::documents::posting::commit_journal(
            tx,
            inv,
            spec.book_id,
            &spec.accounting_date,
            &desc,
            lines,
            &format!("fx:{}#journal", payment_id),
        )
        .await
        .map_err(FxError::from)?;

    // The booked money event (transaction currency on the row).
    let record_row = settlements::types::PaymentRecord {
        payment_id,
        entity_id: entity,
        kind,
        direction: match direction {
            "IN" => settlements::types::PaymentDirection::In,
            _ => settlements::types::PaymentDirection::Out,
        },
        party_id: spec.party_id,
        book_id: spec.book_id,
        currency: spec.currency.clone(),
        amount: spec.amount,
        accounting_date: spec.accounting_date,
        funding_account_id,
        source_ref: spec.source_ref.clone(),
        channel: spec.channel,
        provider: spec.provider_source.as_ref().map(|p| p.provider.clone()),
        provider_event_id: spec
            .provider_source
            .as_ref()
            .map(|p| p.source_event_id.clone()),
        evidence_id: spec.evidence_id,
        settlement_side: side,
        settlement_id,
        beneficiary_id: beneficiary_pin.map(|(b, _)| b),
        beneficiary_revision: beneficiary_pin.map(|(_, r)| r),
        linked_payment_id: None,
        intent_id: None,
        paid_by: None,
        paid_reference: None,
        journal_id: Some(journal_id),
        unapplied_amount: residual_tx,
        lifecycle: settlements::types::PaymentLifecycle::Recorded,
        event_seq: 1,
        created_command_id: inv.command_id,
        created_at: chrono::Utc::now(),
        updated_at: chrono::Utc::now(),
        row_version: 1,
    };
    let inserted = settlements::rows::insert_payment(tx, &record_row).await?;
    let record_row = match inserted {
        Some(r) => r,
        None => {
            // Natural-key race — converge only on identical material.
            let prior = settlements::rows::get_payment_for_update(tx, &payment_id)
                .await?
                .ok_or_else(|| FxError::retryable("payment_claim_race"))?;
            require_same_payment(&prior, spec)?;
            return Ok(FxOutcome {
                result: payment_json(&prior, true, &serde_json::Map::new()),
                payment_id: Some(prior.payment_id),
                settlement_id: Some(prior.settlement_id),
                allocation_ids: vec![],
                conversion_ids: vec![],
                journal_id: prior.journal_id,
            });
        }
    };
    settlements::rows::append_payment_event(
        tx,
        &record_row,
        settlements::types::PaymentEventKind::Recorded,
        &json!({
            "kind": kind.as_str(),
            "amount": format_money(&spec.amount),
            "currency": spec.currency,
            "allocated": format_money(&applied),
            "unapplied": format_money(&residual_tx),
            "functional_amount": format_money(&received.functional_amount),
            "functional_currency": bound.functional_currency().as_str(),
            "rate_version_id": bound.rate_version_id.to_string(),
            "rate_id": bound.rate_id.to_string(),
            "rate": bound.rate.value().to_string(),
            "direction": match bound.direction {
                crate::finance::context::values::ConversionDirection::BaseToQuote =>
                    "BASE_TO_QUOTE",
                crate::finance::context::values::ConversionDirection::QuoteToBase =>
                    "QUOTE_TO_BASE",
            },
            "settlement_id": settlement_id.to_string(),
            "journal_id": journal_id.to_string(),
            "realized_fx": format_money(&recognized_total),
            "channel": spec.channel.as_str(),
            "provider": spec.provider_source.as_ref().map(|p| p.provider.clone()),
            "provider_event_id": spec.provider_source.as_ref().map(|p| p.source_event_id.clone()),
        }),
        &inv.command_id,
    )
    .await?;

    Ok(FxOutcome {
        result: json!({
            "deduplicated": false,
            "payment_id": payment_id.to_string(),
            "kind": kind.as_str(),
            "direction": direction,
            "party_id": spec.party_id.to_string(),
            "book_id": spec.book_id.to_string(),
            "currency": spec.currency,
            "amount": format_money(&spec.amount),
            "functional_amount": format_money(&received.functional_amount),
            "functional_currency": bound.functional_currency().as_str(),
            "accounting_date": spec.accounting_date.to_db_string(),
            "settlement_id": settlement_id.to_string(),
            "settlement_created": settlement_created,
            "allocated_total": format_money(&applied),
            "unapplied_amount": format_money(&residual_tx),
            "journal_id": journal_id.to_string(),
            "rate_version_id": bound.rate_version_id.to_string(),
            "rate_id": bound.rate_id.to_string(),
            "realized_fx": format_money(&recognized_total),
            "conversions": conversion_ids.iter().map(|c| c.to_string()).collect::<Vec<_>>(),
            "allocations": allocations.iter().map(|(aid, iid, amt, open)| json!({
                "allocation_id": aid.to_string(),
                "open_item_id": iid.to_string(),
                "amount": format_money(amt),
                "open_amount": format_money(&(*open - *amt)),
            })).collect::<Vec<_>>(),
        }),
        payment_id: Some(payment_id),
        settlement_id: Some(settlement_id),
        allocation_ids: allocations.iter().map(|a| a.0).collect(),
        conversion_ids,
        journal_id: Some(journal_id),
    })
}

/// One realized/unrealized FX journal leg — `recognized` is income-signed
/// (+ gain): AR legs credit gain / debit loss; AP legs are mirrored
/// (recognized is already income-signed per side, but the posting side
/// differs).
async fn push_fx_leg(
    tx: &DatabaseTransaction,
    lines: &mut Vec<Value>,
    book_id: &Uuid,
    side: settlements::types::SettlementSide,
    recognized: Decimal,
    currency: &CurrencyCode,
) -> Result<(), FxError> {
    if recognized.is_zero() {
        return Ok(());
    }
    let gain = role_account_number(tx, book_id, role::GAIN_REALIZED, currency.as_str()).await?;
    let loss = role_account_number(tx, book_id, role::LOSS_REALIZED, currency.as_str()).await?;
    match side {
        // AR: +recognized = received more functional than carry → gain.
        settlements::types::SettlementSide::Ar => {
            if recognized > Decimal::ZERO {
                lines.push(json!({
                    "account_number": gain,
                    "debit": format_money(&Decimal::ZERO),
                    "credit": format_money(&recognized),
                }));
            } else {
                lines.push(json!({
                    "account_number": loss,
                    "debit": format_money(&(-recognized)),
                    "credit": format_money(&Decimal::ZERO),
                }));
            }
        }
        // AP: +recognized = carried more than paid → gain (CR gain);
        // negative = paid more than carried → loss (DR loss).
        settlements::types::SettlementSide::Ap => {
            if recognized > Decimal::ZERO {
                lines.push(json!({
                    "account_number": gain,
                    "debit": format_money(&Decimal::ZERO),
                    "credit": format_money(&recognized),
                }));
            } else {
                lines.push(json!({
                    "account_number": loss,
                    "debit": format_money(&(-recognized)),
                    "credit": format_money(&Decimal::ZERO),
                }));
            }
        }
    }
    Ok(())
}

/// Role-mapped account number — resolution by raw role string through
/// `account_role_mappings` (the lane's FX roles aren't `AccountRole`
/// variants; the table is VARCHAR so the string path resolves them).
async fn role_account_number(
    tx: &DatabaseTransaction,
    book_id: &Uuid,
    role: &str,
    currency: &str,
) -> Result<String, FxError> {
    let account_id = rows::resolve_role_account(tx, book_id, role, Some(currency))
        .await?
        .ok_or_else(|| {
            FxError::feature_unavailable(&format!("account_role_unmapped:{role}:{currency}"))
        })?;
    rows::account_number_of(tx, &account_id)
        .await?
        .ok_or_else(|| FxError::dependency(format!("account_number_missing:{account_id}")))
}

// ---------------------------------------------------------------------------
// unapplied.apply — allocate the settlement residual at its bound rate
// ---------------------------------------------------------------------------

/// `fx.unapplied.apply` — the settlement residual is transaction-currency
/// cash/advance parked at the recorded bound rate; each applied leg
/// clears proportional item carry and recognizes the realized result.
pub async fn apply_unapplied(
    tx: &DatabaseTransaction,
    ctx: &crate::finance::authorization::ResolvedExecutionContext,
    inv: &Invocation,
    spec: &FxUnappliedSpec,
) -> Result<FxOutcome, FxError> {
    let entity = ctx.entity_id();
    let payment = settlements::rows::get_payment_for_update(tx, &spec.payment_id)
        .await?
        .ok_or_else(|| FxError::not_found("payment_records", spec.payment_id))?;
    if payment.entity_id != entity {
        return Err(FxError::not_found("payment_records", spec.payment_id));
    }
    if !matches!(
        payment.kind,
        settlements::types::PaymentKind::Receipt | settlements::types::PaymentKind::Payment
    ) {
        return Err(FxError::forbidden("kind_not_allocatable"));
    }
    if payment.book_id != spec.book_id {
        return Err(FxError::forbidden("book_mismatch"));
    }
    if let Some(expected) = spec.expected_version {
        if expected != payment.row_version {
            return Err(FxError::version_conflict(
                "payment_records",
                payment.payment_id,
            ));
        }
    }
    if spec.targets.is_empty() {
        return Err(FxError::forbidden("targets_required"));
    }
    let currency = CurrencyCode::parse(&payment.currency)
        .map_err(|_| FxError::dependency("payment_currency_decode"))?;
    let profile = get_entity_profile(tx, entity)
        .await?
        .ok_or_else(|| FxError::dependency("entity_profile_missing"))?;
    if currency == profile.functional_currency {
        return Err(FxError::forbidden("functional_currency:use_payments_lane"));
    }

    // The settlement's bound rate — parked at record time. No PARK row
    // means the settlement never carried residual here (recorded fully
    // applied, or not an FX settlement) — the residual to apply then must
    // come from a same-command state; require the bound rate row.
    let park = rows::get_park_conversion(tx, &payment.settlement_id)
        .await?
        .ok_or_else(|| FxError::forbidden("settlement_not_fx_parked"))?;
    let stored_rate = get_stored_rate(tx, &park.rate_id).await?;
    let bound = bound_from_stored(&stored_rate, &currency, &profile.functional_currency)?;

    // Drive the owning lane's apply — the settlement exists from record;
    // declared facts re-validate inside.
    let applied: Decimal = spec.targets.iter().map(|t| t.amount).sum();
    #[allow(clippy::type_complexity)]
    let (allocations, outcome_residual): (Vec<(Uuid, Uuid, Decimal, Decimal)>, Decimal) =
        match payment.settlement_side {
            settlements::types::SettlementSide::Ar => {
                let outcome = receivables::allocations::apply(
                    tx,
                    ctx,
                    inv,
                    &receivables::types::ApplySpec {
                        source: receivables::types::SettlementSourceSpec::Receipt {
                            source_ref: payment.source_ref.clone(),
                            declared_total: payment.amount,
                            accounting_date: payment.accounting_date,
                        },
                        targets: spec
                            .targets
                            .iter()
                            .map(|t| receivables::types::ApplyTarget {
                                open_item_id: t.open_item_id,
                                amount: t.amount,
                            })
                            .collect(),
                    },
                )
                .await?;
                (
                    outcome
                        .allocations
                        .iter()
                        .map(|a| {
                            (
                                a.allocation_id,
                                a.open_item_id,
                                a.amount,
                                a.open_amount + a.amount,
                            )
                        })
                        .collect(),
                    outcome.residual,
                )
            }
            settlements::types::SettlementSide::Ap => {
                let outcome = payables::allocations::apply(
                    tx,
                    ctx,
                    inv,
                    &payables::types::ApplySpec {
                        source: payables::types::SettlementSourceSpec::Payment {
                            source_ref: payment.source_ref.clone(),
                            declared_total: payment.amount,
                            accounting_date: payment.accounting_date,
                            beneficiary_id: payment.beneficiary_id,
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
                .await?;
                (
                    outcome
                        .allocations
                        .iter()
                        .map(|a| {
                            (
                                a.allocation_id,
                                a.open_item_id,
                                a.amount,
                                a.open_amount + a.amount,
                            )
                        })
                        .collect(),
                    outcome.residual,
                )
            }
        };

    // Functional legs at the settlement's bound rate — the residual
    // consumption prices at ITS bound rate, the item clears at ITS basis.
    let consumed = carry::convert_at(applied, &currency, &bound)?;
    let mut control_total = Decimal::ZERO;
    let mut recognized_total = Decimal::ZERO;
    let mut conversion_ids = Vec::new();
    for (slot, (allocation_id, item_id, amount, open_before)) in allocations.iter().enumerate() {
        let conv = carry::convert_at(*amount, &currency, &bound)?;
        let (alloc_f, cleared, recognized, cid) = settle_item_leg(
            tx,
            inv,
            &payment.book_id,
            slot,
            payment.settlement_side,
            allocation_id,
            item_id,
            amount,
            open_before,
            &bound,
            &currency,
            &spec.accounting_date,
            None,
            -conv.functional_amount,
        )
        .await?;
        control_total += cleared;
        recognized_total += recognized;
        conversion_ids.push(cid);
        let _ = alloc_f;
    }

    // Reclass journal — AR: DR customer advance consumed_f / CR control
    // Σcleared / FX leg; AP: DR control Σcleared / CR vendor advance
    // consumed_f / FX leg.
    let control_role = match payment.settlement_side {
        settlements::types::SettlementSide::Ar => role::AR_CONTROL,
        settlements::types::SettlementSide::Ap => role::AP_CONTROL,
    };
    let advance_role = match payment.settlement_side {
        settlements::types::SettlementSide::Ar => role::CUSTOMER_ADVANCE,
        settlements::types::SettlementSide::Ap => role::VENDOR_ADVANCE,
    };
    let control_number =
        role_account_number(tx, &payment.book_id, control_role, currency.as_str()).await?;
    let advance_number =
        role_account_number(tx, &payment.book_id, advance_role, currency.as_str()).await?;

    let mut lines: Vec<Value> = Vec::new();
    match payment.settlement_side {
        settlements::types::SettlementSide::Ar => {
            lines.push(json!({
                "account_number": advance_number,
                "debit": format_money(&consumed.functional_amount),
                "credit": format_money(&Decimal::ZERO),
            }));
            lines.push(json!({
                "account_number": control_number,
                "debit": format_money(&Decimal::ZERO),
                "credit": format_money(&control_total),
            }));
        }
        settlements::types::SettlementSide::Ap => {
            lines.push(json!({
                "account_number": control_number,
                "debit": format_money(&control_total),
                "credit": format_money(&Decimal::ZERO),
            }));
            lines.push(json!({
                "account_number": advance_number,
                "debit": format_money(&Decimal::ZERO),
                "credit": format_money(&consumed.functional_amount),
            }));
        }
    }
    push_fx_leg(
        tx,
        &mut lines,
        &payment.book_id,
        payment.settlement_side,
        recognized_total,
        &currency,
    )
    .await?;

    let desc = format!("fx unapplied apply {}", payment.source_ref);
    let (journal_id, _n) = crate::finance::commercial::documents::posting::commit_journal(
        tx,
        inv,
        payment.book_id,
        &spec.accounting_date,
        &desc,
        lines,
        &format!("fx:{}#apply:{}", payment.payment_id, inv.command_id),
    )
    .await
    .map_err(FxError::from)?;

    let payment =
        settlements::rows::update_payment_unapplied(tx, &payment, &outcome_residual).await?;
    settlements::rows::append_payment_event(
        tx,
        &payment,
        settlements::types::PaymentEventKind::UnappliedApplied,
        &json!({
            "applied": format_money(&applied),
            "consumed_functional": format_money(&consumed.functional_amount),
            "settlement_residual": format_money(&outcome_residual),
            "journal_id": journal_id.to_string(),
            "rate_version_id": bound.rate_version_id.to_string(),
        }),
        &inv.command_id,
    )
    .await?;

    Ok(FxOutcome {
        result: json!({
            "deduplicated": false,
            "payment_id": payment.payment_id.to_string(),
            "kind": payment.kind.as_str(),
            "settlement_id": payment.settlement_id.to_string(),
            "allocated_total": format_money(&applied),
            "consumed_functional": format_money(&consumed.functional_amount),
            "settlement_residual": format_money(&outcome_residual),
            "unapplied_amount": format_money(&outcome_residual),
            "journal_id": journal_id.to_string(),
            "realized_fx": format_money(&recognized_total),
            "conversions": conversion_ids.iter().map(|c| c.to_string()).collect::<Vec<_>>(),
            "allocations": allocations.iter().map(|(aid, iid, amt, open)| json!({
                "allocation_id": aid.to_string(),
                "open_item_id": iid.to_string(),
                "amount": format_money(amt),
                "open_amount": format_money(&(*open - *amt)),
            })).collect::<Vec<_>>(),
        }),
        payment_id: Some(payment.payment_id),
        settlement_id: Some(payment.settlement_id),
        allocation_ids: allocations.iter().map(|a| a.0).collect(),
        conversion_ids,
        journal_id: Some(journal_id),
    })
}

// ---------------------------------------------------------------------------
// allocation.reverse — restore carry + residual at the bound rate
// ---------------------------------------------------------------------------

/// `fx.allocation.reverse` — the lane reversal reopens the item and
/// restores the settlement residual; this handler restores the item's
/// functional carry (REVERT leg) and re-parks the residual at the
/// settlement's bound rate.
pub async fn reverse(
    tx: &DatabaseTransaction,
    ctx: &crate::finance::authorization::ResolvedExecutionContext,
    inv: &Invocation,
    spec: &FxReverseSpec,
) -> Result<FxOutcome, FxError> {
    let entity = ctx.entity_id();

    // Which side owns the allocation — AR first, then AP.
    if receivables::rows::get_allocation(tx, &entity, &spec.allocation_id)
        .await?
        .is_some()
    {
        let outcome = receivables::allocations::reverse(
            tx,
            ctx,
            inv,
            &receivables::types::ReverseSpec {
                allocation_id: spec.allocation_id,
                book_id: spec.book_id,
                accounting_date: spec.accounting_date,
            },
        )
        .await?;
        return finish_reversal(
            tx,
            inv,
            settlements::types::SettlementSide::Ar,
            &outcome.allocation_id,
            &outcome.reversal_id,
            &outcome.settlement_id,
            &outcome.open_item_id,
            &outcome.amount,
            &outcome.settlement_residual,
            spec,
        )
        .await;
    }
    if payables::rows::get_allocation(tx, &entity, &spec.allocation_id)
        .await?
        .is_some()
    {
        let outcome = payables::allocations::reverse(
            tx,
            ctx,
            inv,
            &payables::types::ReverseSpec {
                allocation_id: spec.allocation_id,
                book_id: spec.book_id,
                accounting_date: spec.accounting_date,
            },
        )
        .await?;
        return finish_reversal(
            tx,
            inv,
            settlements::types::SettlementSide::Ap,
            &outcome.allocation_id,
            &outcome.reversal_id,
            &outcome.settlement_id,
            &outcome.open_item_id,
            &outcome.amount,
            &outcome.settlement_residual,
            spec,
        )
        .await;
    }
    Err(FxError::not_found("allocation_events", spec.allocation_id))
}

/// Shared tail of a reversal: mirror the original settle journal,
/// restamp the payment's unapplied balance, write the REVERT leg.
#[allow(clippy::too_many_arguments)]
async fn finish_reversal(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    side: settlements::types::SettlementSide,
    allocation_id: &Uuid,
    reversal_id: &Uuid,
    settlement_id: &Uuid,
    open_item_id: &Uuid,
    amount: &Decimal,
    settlement_residual: &Decimal,
    spec: &FxReverseSpec,
) -> Result<FxOutcome, FxError> {
    // The original settlement leg — its cleared carry + recognized result
    // unwind exactly.
    let settle_leg = rows::get_settle_conversion(tx, allocation_id)
        .await?
        .ok_or_else(|| FxError::dependency("settle_conversion_missing"))?;
    let cleared = -settle_leg.item_carry_delta;
    let recognized = settle_leg.recognized;

    let currency = CurrencyCode::parse(&settle_leg.source_currency)
        .map_err(|_| FxError::dependency("conversion_currency_decode"))?;
    let stored_rate = get_stored_rate(tx, &settle_leg.rate_id).await?;
    let functional = CurrencyCode::parse(&settle_leg.functional_currency)
        .map_err(|_| FxError::dependency("conversion_currency_decode"))?;
    let bound = bound_from_stored(&stored_rate, &currency, &functional)?;

    // The residual restored is transaction-currency at the settlement's
    // bound rate — exact, since the residual is homogeneous at one rate.
    let restored = carry::convert_at(*amount, &currency, &bound)?;

    let Some(payment) = settlements::rows::get_payment_by_settlement(tx, settlement_id).await?
    else {
        // An FX allocation with no money record — the lane reversal ran;
        // restore carry only.
        let cid = carry::record(
            tx,
            inv,
            &spec.book_id,
            "revert:0",
            ConversionPurpose::Revert,
            &bound,
            *amount,
            &currency,
            &restored,
            cleared,
            restored.functional_amount,
            -recognized,
            &spec.accounting_date,
            SubjectKind::Allocation,
            *reversal_id,
            None,
            json!({
                "reversed_allocation_id": allocation_id.to_string(),
                "open_item_id": open_item_id.to_string(),
                "settlement_id": settlement_id.to_string(),
            }),
        )
        .await?;
        return Ok(FxOutcome {
            result: json!({
                "deduplicated": false,
                "payment_id": null,
                "allocation_id": allocation_id.to_string(),
                "settlement_id": settlement_id.to_string(),
                "settlement_residual": format_money(settlement_residual),
                "restored_functional": format_money(&restored.functional_amount),
                "journal_id": null,
            }),
            payment_id: None,
            settlement_id: Some(*settlement_id),
            allocation_ids: vec![*reversal_id],
            conversion_ids: vec![cid],
            journal_id: None,
        });
    };
    let payment = settlements::rows::get_payment_for_update(tx, &payment.payment_id)
        .await?
        .ok_or_else(|| FxError::not_found("payment_records", "linked"))?;
    if payment.book_id != spec.book_id {
        return Err(FxError::forbidden("book_mismatch"));
    }
    if payment.currency != settle_leg.source_currency {
        return Err(FxError::forbidden("currency_mismatch:settlement"));
    }

    // Mirror the settle journal — AR: DR control cleared + DR/CR fx-undo /
    // CR advance restored_f; AP: CR control cleared / CR advance
    // restored_f + fx-undo.
    let control_role = match side {
        settlements::types::SettlementSide::Ar => role::AR_CONTROL,
        settlements::types::SettlementSide::Ap => role::AP_CONTROL,
    };
    let advance_role = match side {
        settlements::types::SettlementSide::Ar => role::CUSTOMER_ADVANCE,
        settlements::types::SettlementSide::Ap => role::VENDOR_ADVANCE,
    };
    let control_number =
        role_account_number(tx, &spec.book_id, control_role, currency.as_str()).await?;
    let advance_number =
        role_account_number(tx, &spec.book_id, advance_role, currency.as_str()).await?;

    let mut lines: Vec<Value> = Vec::new();
    match side {
        settlements::types::SettlementSide::Ar => {
            lines.push(json!({
                "account_number": control_number,
                "debit": format_money(&cleared),
                "credit": format_money(&Decimal::ZERO),
            }));
            // Undo the realized leg: gain was CR → DR; loss was DR → CR.
            if recognized > Decimal::ZERO {
                let gain =
                    role_account_number(tx, &spec.book_id, role::GAIN_REALIZED, currency.as_str())
                        .await?;
                lines.push(json!({
                    "account_number": gain,
                    "debit": format_money(&recognized),
                    "credit": format_money(&Decimal::ZERO),
                }));
            } else if recognized < Decimal::ZERO {
                let loss =
                    role_account_number(tx, &spec.book_id, role::LOSS_REALIZED, currency.as_str())
                        .await?;
                lines.push(json!({
                    "account_number": loss,
                    "debit": format_money(&Decimal::ZERO),
                    "credit": format_money(&(-recognized)),
                }));
            }
            lines.push(json!({
                "account_number": advance_number,
                "debit": format_money(&Decimal::ZERO),
                "credit": format_money(&restored.functional_amount),
            }));
        }
        settlements::types::SettlementSide::Ap => {
            lines.push(json!({
                "account_number": advance_number,
                "debit": format_money(&restored.functional_amount),
                "credit": format_money(&Decimal::ZERO),
            }));
            lines.push(json!({
                "account_number": control_number,
                "debit": format_money(&Decimal::ZERO),
                "credit": format_money(&cleared),
            }));
            if recognized > Decimal::ZERO {
                let gain =
                    role_account_number(tx, &spec.book_id, role::GAIN_REALIZED, currency.as_str())
                        .await?;
                lines.push(json!({
                    "account_number": gain,
                    "debit": format_money(&recognized),
                    "credit": format_money(&Decimal::ZERO),
                }));
            } else if recognized < Decimal::ZERO {
                let loss =
                    role_account_number(tx, &spec.book_id, role::LOSS_REALIZED, currency.as_str())
                        .await?;
                lines.push(json!({
                    "account_number": loss,
                    "debit": format_money(&Decimal::ZERO),
                    "credit": format_money(&(-recognized)),
                }));
            }
        }
    }
    let desc = format!("fx allocation reversal {}", payment.source_ref);
    let (journal_id, _n) = crate::finance::commercial::documents::posting::commit_journal(
        tx,
        inv,
        spec.book_id,
        &spec.accounting_date,
        &desc,
        lines,
        &format!("fx:{}#reverse:{}", payment.payment_id, allocation_id),
    )
    .await
    .map_err(FxError::from)?;

    let cid = carry::record(
        tx,
        inv,
        &spec.book_id,
        "revert:0",
        ConversionPurpose::Revert,
        &bound,
        *amount,
        &currency,
        &restored,
        cleared,
        restored.functional_amount,
        -recognized,
        &spec.accounting_date,
        SubjectKind::Allocation,
        *reversal_id,
        Some(journal_id),
        json!({
            "reversed_allocation_id": allocation_id.to_string(),
            "open_item_id": open_item_id.to_string(),
            "settlement_id": settlement_id.to_string(),
        }),
    )
    .await?;

    let payment =
        settlements::rows::update_payment_unapplied(tx, &payment, settlement_residual).await?;
    settlements::rows::append_payment_event(
        tx,
        &payment,
        settlements::types::PaymentEventKind::AllocationReversed,
        &json!({
            "allocation_id": allocation_id.to_string(),
            "amount": format_money(amount),
            "restored_functional": format_money(&restored.functional_amount),
            "settlement_residual": format_money(settlement_residual),
            "journal_id": journal_id.to_string(),
        }),
        &inv.command_id,
    )
    .await?;

    Ok(FxOutcome {
        result: json!({
            "deduplicated": false,
            "payment_id": payment.payment_id.to_string(),
            "allocation_id": allocation_id.to_string(),
            "settlement_id": settlement_id.to_string(),
            "settlement_residual": format_money(settlement_residual),
            "restored_functional": format_money(&restored.functional_amount),
            "unapplied_amount": format_money(&payment.unapplied_amount),
            "journal_id": journal_id.to_string(),
            "conversions": [cid.to_string()],
        }),
        payment_id: Some(payment.payment_id),
        settlement_id: Some(*settlement_id),
        allocation_ids: vec![*reversal_id],
        conversion_ids: vec![cid],
        journal_id: Some(journal_id),
    })
}

// ---------------------------------------------------------------------------
// bound-rate reconstruction from the stored row
// ---------------------------------------------------------------------------

/// Load the stored rate row a conversion bound.
pub async fn get_stored_rate(
    tx: &DatabaseTransaction,
    rate_id: &Uuid,
) -> Result<StoredRate, FxError> {
    let row = tx
        .query_one(super::rowutil::stmt(
            "SELECT rate_id::text, rate_version_id::text, entity_id::text, \
             base_currency, quote_currency, rate::text, value_date::text, \
             created_command_id::text, created_at \
             FROM fx_rates WHERE rate_id = $1::uuid",
            vec![rate_id.to_string().into()],
        ))
        .await
        .map_err(FxError::storage)?
        .ok_or_else(|| FxError::dependency("stored_rate_missing"))?;
    Ok(StoredRate {
        rate_id: super::rowutil::req_uuid(&row, "rate_id")?,
        rate_version_id: super::rowutil::req_uuid(&row, "rate_version_id")?,
        entity_id: super::rowutil::req_uuid(&row, "entity_id")?,
        base_currency: super::rowutil::req_str(&row, "base_currency")?,
        quote_currency: super::rowutil::req_str(&row, "quote_currency")?,
        rate: super::rowutil::req_dec(&row, "rate")?,
        value_date: super::rowutil::req_date(&row, "value_date")?,
        created_command_id: super::rowutil::req_uuid(&row, "created_command_id")?,
        created_at: super::rowutil::ts(&row, "created_at"),
    })
}

/// Rebuild the `BoundRate` from a stored rate row, oriented
/// `transaction → functional` (inverse rows invert exactly).
pub fn bound_from_stored(
    stored: &StoredRate,
    transaction: &CurrencyCode,
    functional: &CurrencyCode,
) -> Result<BoundRate, FxError> {
    use crate::finance::context::values::{ConversionDirection, FxRate};
    if stored.base_currency == transaction.as_str() && stored.quote_currency == functional.as_str()
    {
        let rate = FxRate::new(stored.rate, *transaction, *functional)
            .map_err(|e| FxError::dependency(format!("stored_rate_decode:{e:?}")))?;
        Ok(BoundRate {
            rate_version_id: stored.rate_version_id,
            rate_id: stored.rate_id,
            rate,
            direction: ConversionDirection::BaseToQuote,
            value_date: stored.value_date,
        })
    } else if stored.base_currency == functional.as_str()
        && stored.quote_currency == transaction.as_str()
    {
        let direct = FxRate::new(stored.rate, *functional, *transaction)
            .map_err(|e| FxError::dependency(format!("stored_rate_decode:{e:?}")))?;
        let rate = direct
            .inverse()
            .map_err(|e| FxError::dependency(format!("stored_rate_inverse:{e:?}")))?;
        Ok(BoundRate {
            rate_version_id: stored.rate_version_id,
            rate_id: stored.rate_id,
            rate,
            direction: ConversionDirection::QuoteToBase,
            value_date: stored.value_date,
        })
    } else {
        Err(FxError::dependency(format!(
            "stored_rate_pair:{}:{}",
            stored.base_currency, stored.quote_currency
        )))
    }
}
