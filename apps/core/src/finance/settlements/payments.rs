//! Money-event handlers — `payments.receipt.record` /
//! `payments.payment.record` book an evidenced money event, post the
//! bank/clearing ↔ control/advance journal, and drive the C03/C04 typed
//! allocation commands inside this command's transaction. Deposits and
//! overpayments park on the settlement residual (first-class unapplied
//! cash / vendor advance — never a negative document outstanding);
//! `payments.unapplied.apply` allocates it later through the same locked
//! path. Refunds/chargebacks are separate money-OUT events linked to the
//! original RECEIPT settlement (never edits, never negative allocations).
//! Provider source identity dedupes domain-wide under a fresh request
//! key; uncontrolled receipts raise a duplicate-review WorkItem.

use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DatabaseTransaction};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::finance::commands::uow::Invocation;
use crate::finance::commercial::documents::posting::commit_journal;
use crate::finance::commercial::master_data::types::{AccountRole, PartyRoleKind};
use crate::finance::commercial::master_data::{account_roles, beneficiaries, parties};
use crate::finance::context::AccountingDate;
use crate::finance::payables;
use crate::finance::receivables;
use crate::finance::workflow::types::NewWorkItem;
use crate::finance::workflow::workitem;
use crate::render::format_money;

use super::digest;
use super::error::SettlementError;
use super::rows;
use super::types::*;

const DUPLICATE_WINDOW_DAYS: &str = "3 days";

/// What the caller needs back from `record`/`apply_unapplied`/`reverse`/
/// `refund`/`chargeback`: the result json plus the ids the service layer
/// publishes as effects/business-ids.
pub struct PaymentOutcome {
    pub result: Value,
    pub payment_id: Uuid,
    pub settlement_id: Option<Uuid>,
    pub journal_id: Option<Uuid>,
    pub work_item_id: Option<Uuid>,
    pub deduplicated: bool,
    pub allocations: Vec<Uuid>,
}

fn payment_outcome(result: Value) -> PaymentOutcome {
    let payment_id: Uuid = result["payment_id"].as_str().unwrap().parse().unwrap();
    PaymentOutcome {
        payment_id,
        settlement_id: result["settlement_id"]
            .as_str()
            .and_then(|s| Uuid::parse_str(s).ok()),
        journal_id: result["journal_id"]
            .as_str()
            .and_then(|s| Uuid::parse_str(s).ok()),
        work_item_id: result["duplicate_review_work_item_id"]
            .as_str()
            .and_then(|s| Uuid::parse_str(s).ok())
            .or_else(|| {
                result["work_item_id"]
                    .as_str()
                    .and_then(|s| Uuid::parse_str(s).ok())
            }),
        deduplicated: result["deduplicated"].as_bool().unwrap_or(false),
        allocations: result["allocations"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|v| v["allocation_id"].as_str())
                    .filter_map(|s| Uuid::parse_str(s).ok())
                    .collect()
            })
            .unwrap_or_default(),
        result,
    }
}

// ---------------------------------------------------------------------------
// validation + resolution helpers
// ---------------------------------------------------------------------------

/// The funding account must exist and be active — the chart has no
/// CASH/BANK role so callers declare it, but it still must be real.
async fn funding_account(
    tx: &DatabaseTransaction,
    account_id: &Uuid,
) -> Result<(Uuid, String), SettlementError> {
    let row = tx
        .query_one(super::rowutil::stmt(
            "SELECT id::text AS id, account_number, is_active::text AS is_active \
             FROM chart_of_accounts WHERE id = $1::uuid",
            vec![account_id.to_string().into()],
        ))
        .await
        .map_err(SettlementError::storage)?;
    let row = row.ok_or_else(|| SettlementError::not_found("chart_of_accounts", account_id))?;
    let active: String = super::rowutil::req_str(&row, "is_active")?;
    if active != "true" {
        return Err(SettlementError::forbidden("funding_account_inactive"));
    }
    Ok((
        *account_id,
        super::rowutil::req_str(&row, "account_number")?,
    ))
}

/// Role-mapped account number for a journal leg — unmapped roles are a
/// configuration fault, not a silent skip.
pub(crate) async fn role_account(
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
        .query_one(super::rowutil::stmt(
            "SELECT account_number FROM chart_of_accounts WHERE id = $1::uuid",
            vec![id.to_string().into()],
        ))
        .await
        .map_err(SettlementError::storage)?
        .ok_or_else(|| SettlementError::not_found("chart_of_accounts", id))?;
    super::rowutil::req_str(&row, "account_number")
}

// ---------------------------------------------------------------------------
// advance ↔ control reclass machinery — one leg builder for every caller
// ---------------------------------------------------------------------------

/// The money leg a payment-backed allocation moved: identity of the
/// posted reclass journal plus the restamped payment record.
pub struct SettlementMoneyLeg {
    pub payment_id: Uuid,
    pub book_id: Uuid,
    pub journal_id: Uuid,
}

/// Shared journal behind every advance↔control reclass — resolves the
/// two role accounts on the payment's book/currency and commits the
/// two-line journal under `journal_key` (`commit_journal` keeps it
/// synthetic-idempotent via `{idempotency_key}#{journal_key}`).
#[allow(clippy::too_many_arguments)]
async fn reclass_journal(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    payment: &PaymentRecord,
    debit_role: AccountRole,
    credit_role: AccountRole,
    amount: Decimal,
    accounting_date: &AccountingDate,
    description: &str,
    journal_key: &str,
) -> Result<Uuid, SettlementError> {
    let currency = crate::finance::context::CurrencyCode::parse(&payment.currency)
        .map_err(SettlementError::from)?;
    let debit = role_account(tx, &payment.book_id, debit_role, currency.as_str()).await?;
    let credit = role_account(tx, &payment.book_id, credit_role, currency.as_str()).await?;
    let lines = vec![
        json!({"account_number": debit, "debit": format_money(&amount), "credit": format_money(&Decimal::ZERO)}),
        json!({"account_number": credit, "debit": format_money(&Decimal::ZERO), "credit": format_money(&amount)}),
    ];
    let (journal_id, _n) = commit_journal(
        tx,
        inv,
        payment.book_id,
        accounting_date,
        description,
        lines,
        journal_key,
    )
    .await
    .map_err(SettlementError::from)?;
    Ok(journal_id)
}

/// The `payments.unapplied.apply` money leg, reusable by any command
/// that allocates a payment-backed settlement's residual directly
/// (the lane-level `*.allocation.apply` ops): `DR customer-advance /
/// CR AR-control` (AR) or `DR AP-control / CR vendor-advance` (AP)
/// for `applied`, then the record's unapplied restamps to `residual`
/// and an `UnappliedApplied` event narrates — identical account
/// resolution, directions, and identity conventions as
/// `payments.unapplied.apply`. Settlements with no `payment_records`
/// row never parked cash — `Ok(None)`, no reclass.
pub async fn reclass_apply_for_settlement(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    side: SettlementSide,
    settlement_id: &Uuid,
    applied: Decimal,
    residual: &Decimal,
    accounting_date: &AccountingDate,
) -> Result<Option<SettlementMoneyLeg>, SettlementError> {
    if applied.is_zero() {
        return Ok(None);
    }
    let Some(payment) = rows::get_payment_by_settlement(tx, settlement_id).await? else {
        return Ok(None);
    };
    let payment = rows::get_payment_for_update(tx, &payment.payment_id)
        .await?
        .ok_or_else(|| SettlementError::not_found("payment_records", payment.payment_id))?;
    let (debit_role, credit_role) = match side {
        SettlementSide::Ar => (AccountRole::CustomerAdvance, AccountRole::ArControl),
        SettlementSide::Ap => (AccountRole::ApControl, AccountRole::VendorAdvance),
    };
    let journal_id = reclass_journal(
        tx,
        inv,
        &payment,
        debit_role,
        credit_role,
        applied,
        accounting_date,
        &format!("unapplied cash apply {}", payment.source_ref),
        &format!("pay:{}#apply:{}", payment.payment_id, inv.command_id),
    )
    .await?;
    let payment = rows::update_payment_unapplied(tx, &payment, residual).await?;
    rows::append_payment_event(
        tx,
        &payment,
        PaymentEventKind::UnappliedApplied,
        &json!({
            "applied": format_money(&applied),
            "settlement_residual": format_money(residual),
            "journal_id": journal_id.to_string(),
        }),
        &inv.command_id,
    )
    .await?;
    Ok(Some(SettlementMoneyLeg {
        payment_id: payment.payment_id,
        book_id: payment.book_id,
        journal_id,
    }))
}

/// The `payments.allocation.reverse` money leg, reusable by any
/// command that reverses a payment-backed allocation directly: `DR
/// AR-control / CR customer-advance` (AR) or `DR vendor-advance /
/// CR AP-control` (AP) for `amount`, unapplied restamps to `residual`,
/// `AllocationReversed` event — same dedupe key
/// `pay:{payment}#reverse:{alloc}` `payments.allocation.reverse` uses,
/// so composing here or there can never double-post. `Ok(None)` when
/// no payment record backs the settlement (document-to-document
/// allocations carry no parked cash to return).
#[allow(clippy::too_many_arguments)]
pub async fn reclass_reverse_for_settlement(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    side: SettlementSide,
    allocation_id: &Uuid,
    settlement_id: &Uuid,
    amount: Decimal,
    residual: &Decimal,
    book_id: &Uuid,
    accounting_date: &AccountingDate,
) -> Result<Option<SettlementMoneyLeg>, SettlementError> {
    let Some(payment) = rows::get_payment_by_settlement(tx, settlement_id).await? else {
        return Ok(None);
    };
    let payment = rows::get_payment_for_update(tx, &payment.payment_id)
        .await?
        .ok_or_else(|| SettlementError::not_found("payment_records", "linked"))?;
    if payment.book_id != *book_id {
        return Err(SettlementError::forbidden("book_mismatch"));
    }
    let (debit_role, credit_role) = match side {
        SettlementSide::Ar => (AccountRole::ArControl, AccountRole::CustomerAdvance),
        SettlementSide::Ap => (AccountRole::VendorAdvance, AccountRole::ApControl),
    };
    let journal_id = reclass_journal(
        tx,
        inv,
        &payment,
        debit_role,
        credit_role,
        amount,
        accounting_date,
        &format!("allocation reversal {}", payment.source_ref),
        &format!("pay:{}#reverse:{}", payment.payment_id, allocation_id),
    )
    .await?;
    let payment = rows::update_payment_unapplied(tx, &payment, residual).await?;
    rows::append_payment_event(
        tx,
        &payment,
        PaymentEventKind::AllocationReversed,
        &json!({
            "allocation_id": allocation_id.to_string(),
            "amount": format_money(&amount),
            "settlement_residual": format_money(residual),
            "journal_id": journal_id.to_string(),
        }),
        &inv.command_id,
    )
    .await?;
    Ok(Some(SettlementMoneyLeg {
        payment_id: payment.payment_id,
        book_id: *book_id,
        journal_id,
    }))
}

/// The party must exist in this entity and hold the live role the kind
/// demands (CUSTOMER for receipts, VENDOR for payments).
pub(crate) async fn require_party_role(
    tx: &DatabaseTransaction,
    ctx_entity: &Uuid,
    party_id: &Uuid,
    role: PartyRoleKind,
) -> Result<(), SettlementError> {
    let party = parties::get(tx, *party_id)
        .await
        .map_err(SettlementError::from)?
        .ok_or_else(|| SettlementError::not_found("parties", party_id))?;
    if party.entity_id != *ctx_entity {
        return Err(SettlementError::not_found("parties", party_id));
    }
    let roles = parties::live_roles(tx, *party_id)
        .await
        .map_err(SettlementError::from)?;
    if !roles.iter().any(|r| r.role == role) {
        return Err(SettlementError::forbidden(format!(
            "party_role_required:{}",
            role.as_str()
        )));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// provider-source dedupe
// ---------------------------------------------------------------------------

/// Claim (entity, provider, source_event_id) → `Dedupe::{Claimed, Replay,
/// Conflict}`. Replay carries the already-recorded payment.
pub enum Dedupe {
    Claimed,
    Replay(Box<PaymentRecord>),
    Conflict,
}

async fn claim_provider_source(
    tx: &DatabaseTransaction,
    ctx_entity: &Uuid,
    spec: &RecordSpec,
    payment_id: &Uuid,
    direction: &str,
    command_id: &Uuid,
) -> Result<Dedupe, SettlementError> {
    let Some(src) = &spec.provider_source else {
        return Ok(Dedupe::Claimed);
    };
    let material = digest::source_material_digest(
        direction,
        &format_money(&spec.amount),
        &spec.currency,
        &spec.party_id,
        &spec.accounting_date.to_db_string(),
    );
    match rows::claim_source_event(
        tx,
        ctx_entity,
        &src.provider,
        &src.source_event_id,
        &material,
        payment_id,
        command_id,
    )
    .await?
    {
        Some(_) => Ok(Dedupe::Claimed),
        None => {
            let prior = rows::get_source_event(tx, ctx_entity, &src.provider, &src.source_event_id)
                .await?
                .ok_or_else(|| SettlementError::retryable("source_event_claim_race"))?;
            if prior.material_digest != material {
                return Ok(Dedupe::Conflict);
            }
            let payment = rows::get_payment(tx, &prior.payment_id)
                .await?
                .ok_or_else(|| SettlementError::dependency("source_event_payment_missing"))?;
            Ok(Dedupe::Replay(Box::new(payment)))
        }
    }
}

// ---------------------------------------------------------------------------
// record — payments.receipt.record / payments.payment.record
// ---------------------------------------------------------------------------

/// Book an evidenced money event and allocate it. `kind` is `Receipt`
/// (money in, AR side) or `Payment` (money out, AP side). The journal
/// books `funding ↔ control+advance` at `spec.accounting_date`; when
/// `targets` is empty the whole amount parks on the settlement residual.
pub async fn record(
    tx: &DatabaseTransaction,
    ctx: &crate::finance::authorization::ResolvedExecutionContext,
    inv: &Invocation,
    kind: PaymentKind,
    spec: &RecordSpec,
) -> Result<PaymentOutcome, SettlementError> {
    let entity = ctx.entity_id();
    let (direction, side, required_role) = match kind {
        PaymentKind::Receipt => ("IN", SettlementSide::Ar, PartyRoleKind::Customer),
        PaymentKind::Payment => ("OUT", SettlementSide::Ap, PartyRoleKind::Vendor),
        _ => return Err(SettlementError::forbidden("kind_not_recordable")),
    };
    if spec.amount <= Decimal::ZERO {
        return Err(SettlementError::forbidden("amount_positive_required"));
    }
    if spec.source_ref.trim().is_empty() {
        return Err(SettlementError::forbidden("source_ref_required"));
    }
    let currency = crate::finance::context::CurrencyCode::parse(&spec.currency)
        .map_err(SettlementError::from)?;
    let (funding_account_id, funding_number) =
        funding_account(tx, &spec.funding_account_id).await?;
    require_party_role(tx, &entity, &spec.party_id, required_role).await?;
    let settlement_id = match side {
        SettlementSide::Ar => {
            receivables::digest::settlement_identity(&entity, "RECEIPT", &spec.source_ref)
        }
        SettlementSide::Ap => {
            payables::digest::settlement_identity(&entity, "PAYMENT", &spec.source_ref)
        }
    };
    let payment_id = digest::payment_identity(&entity, kind.as_str(), &spec.source_ref);

    // Provider source identity — claim BEFORE any write; a replayed event
    // returns the recorded payment verbatim under a fresh request key.
    match claim_provider_source(tx, &entity, spec, &payment_id, direction, &inv.command_id).await? {
        Dedupe::Claimed => {}
        Dedupe::Conflict => {
            return Err(SettlementError::idempotency_conflict(
                "payment_source_events",
                format!(
                    "{}:{}",
                    spec.provider_source.as_ref().unwrap().provider,
                    spec.provider_source.as_ref().unwrap().source_event_id
                ),
            ));
        }
        Dedupe::Replay(p) => {
            return Ok(payment_outcome(json!({
                "deduplicated": true,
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
                "duplicate_review_work_item_id": null,
                "allocations": [],
            })));
        }
    }

    // Payee pin for a PAYMENT — when the caller declares a beneficiary it
    // must resolve to the party's ACTIVE revision; absent one, vendor
    // payments record unpinned (the intent contract pins at prepare).
    let beneficiary_pin: Option<(Uuid, i64)> = if kind == PaymentKind::Payment {
        match spec.beneficiary_id {
            Some(ben_id) => {
                let ben = beneficiaries::get(tx, ben_id)
                    .await
                    .map_err(SettlementError::from)?
                    .ok_or_else(|| SettlementError::not_found("beneficiary_details", ben_id))?;
                if ben.entity_id != entity {
                    return Err(SettlementError::not_found("beneficiary_details", ben_id));
                }
                if ben.party_id != spec.party_id {
                    return Err(SettlementError::forbidden("beneficiary_party_mismatch"));
                }
                if ben.status
                    != crate::finance::commercial::master_data::types::BeneficiaryStatus::Active
                {
                    return Err(SettlementError::forbidden("beneficiary_inactive"));
                }
                Some((ben_id, ben.current_revision))
            }
            None => None,
        }
    } else {
        None
    };

    // Eager settlement — the money event's settlement exists from the
    // record onward (deposits and on-account payments are visible
    // balances immediately); the apply path re-locks and validates.
    match side {
        SettlementSide::Ar => {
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
                .is_none()
            {
                let existing = receivables::rows::get_settlement_by_ref_for_update(
                    tx,
                    &entity,
                    receivables::types::SettlementKind::Receipt,
                    &spec.source_ref,
                )
                .await?
                .ok_or_else(|| SettlementError::retryable("settlement_claim_race"))?;
                require_declared_ar(&existing, spec)?;
            }
        }
        SettlementSide::Ap => {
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
            if payables::rows::insert_settlement(tx, &s).await?.is_none() {
                let existing = payables::rows::get_settlement_by_ref_for_update(
                    tx,
                    &entity,
                    payables::types::SettlementKind::Payment,
                    &spec.source_ref,
                )
                .await?
                .ok_or_else(|| SettlementError::retryable("settlement_claim_race"))?;
                require_declared_ap(&existing, spec)?;
            }
        }
    }

    // Drive the typed allocation command — locks settlement + items in
    // stable order, validates residuals under lock.
    let mut applied: Decimal = Decimal::ZERO;
    let mut settlement_created = false;
    let mut allocation_json: Vec<Value> = Vec::new();
    if !spec.targets.is_empty() {
        match side {
            SettlementSide::Ar => {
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
                applied = outcome
                    .allocations
                    .iter()
                    .fold(Decimal::ZERO, |acc, a| acc + a.amount);
                settlement_created = outcome.settlement_created;
                allocation_json = outcome
                    .allocations
                    .iter()
                    .map(|a| {
                        json!({
                            "open_item_id": a.open_item_id.to_string(),
                            "allocation_id": a.allocation_id.to_string(),
                            "amount": format_money(&a.amount),
                            "open_amount": format_money(&a.open_amount),
                            "lifecycle": a.lifecycle.as_str(),
                        })
                    })
                    .collect();
            }
            SettlementSide::Ap => {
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
                applied = outcome
                    .allocations
                    .iter()
                    .fold(Decimal::ZERO, |acc, a| acc + a.amount);
                settlement_created = outcome.settlement_created;
                allocation_json = outcome
                    .allocations
                    .iter()
                    .map(|a| {
                        json!({
                            "open_item_id": a.open_item_id.to_string(),
                            "allocation_id": a.allocation_id.to_string(),
                            "amount": format_money(&a.amount),
                            "open_amount": format_money(&a.open_amount),
                            "lifecycle": a.lifecycle.as_str(),
                        })
                    })
                    .collect();
            }
        }
    }
    let unapplied = spec.amount - applied;
    if unapplied < Decimal::ZERO {
        return Err(SettlementError::insufficient_residual(
            "settlement_residual",
        ));
    }

    // The money journal: receipts DR funding / CR control+advance;
    // payments DR control+advance / CR funding.
    let control = match side {
        SettlementSide::Ar => {
            role_account(tx, &spec.book_id, AccountRole::ArControl, currency.as_str()).await?
        }
        SettlementSide::Ap => {
            role_account(tx, &spec.book_id, AccountRole::ApControl, currency.as_str()).await?
        }
    };
    let advance = match side {
        SettlementSide::Ar => {
            role_account(
                tx,
                &spec.book_id,
                AccountRole::CustomerAdvance,
                currency.as_str(),
            )
            .await?
        }
        SettlementSide::Ap => {
            role_account(
                tx,
                &spec.book_id,
                AccountRole::VendorAdvance,
                currency.as_str(),
            )
            .await?
        }
    };
    let mut lines: Vec<Value> = Vec::new();
    let desc = match kind {
        PaymentKind::Receipt => format!("payment receipt {}", spec.source_ref),
        PaymentKind::Payment => format!("vendor payment {}", spec.source_ref),
        _ => unreachable!(),
    };
    if direction == "IN" {
        lines.push(json!({"account_number": funding_number, "debit": format_money(&spec.amount), "credit": format_money(&Decimal::ZERO)}));
        if applied > Decimal::ZERO {
            lines.push(json!({"account_number": control, "debit": format_money(&Decimal::ZERO), "credit": format_money(&applied)}));
        }
        if unapplied > Decimal::ZERO {
            lines.push(json!({"account_number": advance, "debit": format_money(&Decimal::ZERO), "credit": format_money(&unapplied)}));
        }
    } else {
        if applied > Decimal::ZERO {
            lines.push(json!({"account_number": control, "debit": format_money(&applied), "credit": format_money(&Decimal::ZERO)}));
        }
        if unapplied > Decimal::ZERO {
            lines.push(json!({"account_number": advance, "debit": format_money(&unapplied), "credit": format_money(&Decimal::ZERO)}));
        }
        lines.push(json!({"account_number": funding_number, "debit": format_money(&Decimal::ZERO), "credit": format_money(&spec.amount)}));
    }
    let (journal_id, _journal_number) = commit_journal(
        tx,
        inv,
        spec.book_id,
        &spec.accounting_date,
        &desc,
        lines,
        &format!("pay:{}#journal", payment_id),
    )
    .await
    .map_err(SettlementError::from)?;

    // The booked money event.
    let record = PaymentRecord {
        payment_id,
        entity_id: entity,
        kind,
        direction: match direction {
            "IN" => PaymentDirection::In,
            _ => PaymentDirection::Out,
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
        unapplied_amount: unapplied,
        lifecycle: PaymentLifecycle::Recorded,
        // seq 1 reserved for the RECORDED event.
        event_seq: 1,
        created_command_id: inv.command_id,
        created_at: chrono::Utc::now(),
        updated_at: chrono::Utc::now(),
        row_version: 1,
    };
    let inserted = rows::insert_payment(tx, &record).await?;
    let record = match inserted {
        Some(r) => r,
        // Same (entity, kind, source_ref) recorded — replay converges on
        // the existing row when material matches, conflicts otherwise.
        None => {
            let prior = rows::get_payment_for_update(tx, &payment_id)
                .await?
                .ok_or_else(|| SettlementError::retryable("payment_claim_race"))?;
            if prior.amount != spec.amount
                || prior.currency != spec.currency
                || prior.party_id != spec.party_id
                || prior.accounting_date != spec.accounting_date
            {
                return Err(SettlementError::idempotency_conflict(
                    "payment_records",
                    format!("{}:{}", kind.as_str(), spec.source_ref),
                ));
            }
            return Ok(payment_outcome(json!({
                "deduplicated": true,
                "payment_id": prior.payment_id.to_string(),
                "kind": prior.kind.as_str(),
                "direction": prior.direction.as_str(),
                "party_id": prior.party_id.to_string(),
                "book_id": prior.book_id.to_string(),
                "currency": prior.currency,
                "amount": format_money(&prior.amount),
                "accounting_date": prior.accounting_date.to_db_string(),
                "settlement_id": prior.settlement_id.to_string(),
                "journal_id": prior.journal_id.map(|j| j.to_string()),
                "unapplied_amount": format_money(&prior.unapplied_amount),
                "duplicate_review_work_item_id": null,
                "allocations": [],
            })));
        }
    };
    rows::append_payment_event(
        tx,
        &record,
        PaymentEventKind::Recorded,
        &json!({
            "kind": kind.as_str(),
            "amount": format_money(&spec.amount),
            "currency": spec.currency,
            "allocated": format_money(&applied),
            "unapplied": format_money(&unapplied),
            "settlement_id": settlement_id.to_string(),
            "journal_id": journal_id.to_string(),
            "channel": spec.channel.as_str(),
            "provider": spec.provider_source.as_ref().map(|p| p.provider.clone()),
            "provider_event_id": spec.provider_source.as_ref().map(|p| p.source_event_id.clone()),
        }),
        &inv.command_id,
    )
    .await?;

    // Uncontrolled receipts (no provider identity) — fuzzy same-party /
    // same-amount / near-date match flags a review task, never merges.
    let mut review_work_item: Option<Uuid> = None;
    if spec.provider_source.is_none() && kind == PaymentKind::Receipt {
        review_work_item = flag_duplicate_candidate(tx, &record, inv).await?;
    }

    Ok(payment_outcome(json!({
        "deduplicated": false,
        "payment_id": payment_id.to_string(),
        "kind": kind.as_str(),
        "direction": direction,
        "party_id": spec.party_id.to_string(),
        "book_id": spec.book_id.to_string(),
        "currency": spec.currency,
        "amount": format_money(&spec.amount),
        "accounting_date": spec.accounting_date.to_db_string(),
        "settlement_id": settlement_id.to_string(),
        "settlement_created": settlement_created,
        "allocated_total": format_money(&applied),
        "unapplied_amount": format_money(&unapplied),
        "journal_id": journal_id.to_string(),
        "duplicate_review_work_item_id": review_work_item.map(|w| w.to_string()),
        "allocations": allocation_json,
    })))
}

/// The declared-facts gate when the settlement row already exists — the
/// natural-key collision is an idempotency check, not a merge.
fn require_declared_ar(
    existing: &receivables::types::SettlementSource,
    spec: &RecordSpec,
) -> Result<(), SettlementError> {
    if existing.declared_total != spec.amount
        || existing.currency != spec.currency
        || existing.accounting_date != spec.accounting_date
        || existing.party_id != spec.party_id
        || existing.book_id != Some(spec.book_id)
    {
        return Err(SettlementError::idempotency_conflict(
            "ar_settlement_sources",
            &spec.source_ref,
        ));
    }
    Ok(())
}

fn require_declared_ap(
    existing: &payables::types::SettlementSource,
    spec: &RecordSpec,
) -> Result<(), SettlementError> {
    if existing.declared_total != spec.amount
        || existing.currency != spec.currency
        || existing.accounting_date != spec.accounting_date
        || existing.party_id != spec.party_id
        || existing.book_id != Some(spec.book_id)
    {
        return Err(SettlementError::idempotency_conflict(
            "ap_settlement_sources",
            &spec.source_ref,
        ));
    }
    Ok(())
}

/// Fuzzy same-party + same-amount + ±3-day candidate on the RECEIPT kind —
/// a WorkItem, never a silent merge.
async fn flag_duplicate_candidate(
    tx: &DatabaseTransaction,
    payment: &PaymentRecord,
    inv: &Invocation,
) -> Result<Option<Uuid>, SettlementError> {
    let row = tx
        .query_one(super::rowutil::stmt(
            "SELECT payment_id::text AS payment_id, source_ref, \
             accounting_date::text AS accounting_date, channel \
             FROM payment_records \
             WHERE entity_id = $1::uuid AND kind = 'RECEIPT' \
               AND party_id = $2::uuid AND amount = $3::numeric \
               AND payment_id <> $4::uuid AND channel <> 'SANDBOX' \
               AND accounting_date BETWEEN ($5::date - INTERVAL '3 days') \
                                       AND ($5::date + INTERVAL '3 days') \
             ORDER BY created_at LIMIT 1",
            vec![
                payment.entity_id.to_string().into(),
                payment.party_id.to_string().into(),
                format_money(&payment.amount).into(),
                payment.payment_id.to_string().into(),
                payment.accounting_date.to_db_string().into(),
            ],
        ))
        .await
        .map_err(SettlementError::storage)?;
    let Some(row) = row else {
        return Ok(None);
    };
    let candidate_id = super::rowutil::req_uuid(&row, "payment_id")?;
    let candidate_ref = super::rowutil::req_str(&row, "source_ref")?;
    let (wi, _created) = workitem::create(
        tx,
        &inv.context,
        &NewWorkItem {
            item_type: "payments.duplicate_review".to_string(),
            book_id: Some(payment.book_id),
            source_kind: Some("payment_records".to_string()),
            source_id: Some(payment.payment_id.to_string()),
            source_version: Some(payment.row_version),
            title_key: "workitem.payments.duplicate_review".to_string(),
            safe_parameters: json!({
                "candidate_payment_id": candidate_id.to_string(),
                "candidate_source_ref": candidate_ref,
                "amount": format_money(&payment.amount),
                "accounting_date": payment.accounting_date.to_db_string(),
                "window": DUPLICATE_WINDOW_DAYS,
            }),
            reason_code: Some("possible_duplicate".to_string()),
            priority: 40,
            due_at: None,
            queue: "collections".to_string(),
            available_actions: json!(["payments.duplicate.resolve"]),
            blocked_reasons: json!([]),
            evidence_refs: json!([]),
            required: false,
            dedupe_key: digest::duplicate_review_key(&payment.payment_id),
        },
    )
    .await
    .map_err(SettlementError::from)?;
    rows::append_payment_event(
        tx,
        payment,
        PaymentEventKind::DuplicateFlagged,
        &json!({
            "candidate_payment_id": candidate_id.to_string(),
            "work_item_id": wi.work_item_id.to_string(),
        }),
        &inv.command_id,
    )
    .await?;
    Ok(Some(wi.work_item_id))
}

// ---------------------------------------------------------------------------
// unapplied.apply — allocate parked cash/advance through the locked path
// ---------------------------------------------------------------------------

/// `payments.unapplied.apply` — allocate the payment's settlement residual
/// onto open items; the reclassification journal moves advance → control
/// at `spec.accounting_date`.
pub async fn apply_unapplied(
    tx: &DatabaseTransaction,
    ctx: &crate::finance::authorization::ResolvedExecutionContext,
    inv: &Invocation,
    spec: &UnappliedApplySpec,
) -> Result<PaymentOutcome, SettlementError> {
    let entity = ctx.entity_id();
    let payment = rows::get_payment_for_update(tx, &spec.payment_id)
        .await?
        .ok_or_else(|| SettlementError::not_found("payment_records", spec.payment_id))?;
    if payment.entity_id != entity {
        return Err(SettlementError::not_found(
            "payment_records",
            spec.payment_id,
        ));
    }
    if !matches!(payment.kind, PaymentKind::Receipt | PaymentKind::Payment) {
        return Err(SettlementError::forbidden("kind_not_allocatable"));
    }
    if payment.book_id != spec.book_id {
        return Err(SettlementError::forbidden("book_mismatch"));
    }
    if let Some(expected) = spec.expected_version {
        if expected != payment.row_version {
            return Err(SettlementError::version_conflict(
                "payment_records",
                payment.payment_id,
            ));
        }
    }
    if spec.targets.is_empty() {
        return Err(SettlementError::forbidden("targets_required"));
    }

    // Drive the owning lane's apply — the settlement exists from record;
    // declared facts re-validate inside.
    let (outcome_residual, allocation_json): (Decimal, Vec<Value>);
    match payment.settlement_side {
        SettlementSide::Ar => {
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
            outcome_residual = outcome.residual;
            allocation_json = outcome
                .allocations
                .iter()
                .map(|a| {
                    json!({
                        "open_item_id": a.open_item_id.to_string(),
                        "allocation_id": a.allocation_id.to_string(),
                        "amount": format_money(&a.amount),
                        "open_amount": format_money(&a.open_amount),
                        "lifecycle": a.lifecycle.as_str(),
                    })
                })
                .collect();
        }
        SettlementSide::Ap => {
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
            outcome_residual = outcome.residual;
            allocation_json = outcome
                .allocations
                .iter()
                .map(|a| {
                    json!({
                        "open_item_id": a.open_item_id.to_string(),
                        "allocation_id": a.allocation_id.to_string(),
                        "amount": format_money(&a.amount),
                        "open_amount": format_money(&a.open_amount),
                        "lifecycle": a.lifecycle.as_str(),
                    })
                })
                .collect();
        }
    }
    let applied: Decimal = spec
        .targets
        .iter()
        .fold(Decimal::ZERO, |acc, t| acc + t.amount);

    // Reclass journal: AR — DR customer advance / CR AR control;
    // AP — DR AP control / CR vendor advance. Shared with the lane-level
    // `*.allocation.apply` commands via `reclass_apply_for_settlement`.
    let leg = reclass_apply_for_settlement(
        tx,
        inv,
        payment.settlement_side,
        &payment.settlement_id,
        applied,
        &outcome_residual,
        &spec.accounting_date,
    )
    .await?;
    let journal_id = leg.map(|l| l.journal_id.to_string());

    Ok(payment_outcome(json!({
        "deduplicated": false,
        "payment_id": payment.payment_id.to_string(),
        "kind": payment.kind.as_str(),
        "settlement_id": payment.settlement_id.to_string(),
        "allocated_total": format_money(&applied),
        "settlement_residual": format_money(&outcome_residual),
        "unapplied_amount": format_money(&outcome_residual),
        "journal_id": journal_id,
        "allocations": allocation_json,
    })))
}

// ---------------------------------------------------------------------------
// allocation.reverse — REVERSAL event + money reclass into unapplied
// ---------------------------------------------------------------------------

/// `payments.allocation.reverse` — drive the owning lane's `reverse`
/// (append-only REVERSAL event, never an edit) and reclass the money leg
/// back into unapplied cash/advance.
pub async fn reverse(
    tx: &DatabaseTransaction,
    ctx: &crate::finance::authorization::ResolvedExecutionContext,
    inv: &Invocation,
    spec: &ReverseSpec,
) -> Result<PaymentOutcome, SettlementError> {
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
            &ReversalFacts {
                side: SettlementSide::Ar,
                allocation_id: outcome.allocation_id,
                settlement_id: outcome.settlement_id,
                item_open_amount: outcome.item_open_amount,
                settlement_residual: outcome.settlement_residual,
                amount: outcome.amount,
            },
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
            &ReversalFacts {
                side: SettlementSide::Ap,
                allocation_id: outcome.allocation_id,
                settlement_id: outcome.settlement_id,
                item_open_amount: outcome.item_open_amount,
                settlement_residual: outcome.settlement_residual,
                amount: outcome.amount,
            },
            spec,
        )
        .await;
    }
    Err(SettlementError::not_found(
        "allocation_events",
        spec.allocation_id,
    ))
}

/// Post-lane-reversal facts handed to [`finish_reversal`].
struct ReversalFacts {
    /// Which lane produced the reversal.
    side: SettlementSide,
    /// The reversed allocation.
    allocation_id: Uuid,
    /// Settlement source the allocation consumed.
    settlement_id: Uuid,
    /// Item open amount after the reversal.
    item_open_amount: Decimal,
    /// Settlement residual after the reversal.
    settlement_residual: Decimal,
    /// Reversed amount.
    amount: Decimal,
}

/// Shared tail of a reversal: if a settlements payment funded the
/// allocation, reclass its money leg and restamp unapplied.
async fn finish_reversal(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    facts: &ReversalFacts,
    spec: &ReverseSpec,
) -> Result<PaymentOutcome, SettlementError> {
    let ReversalFacts {
        side,
        allocation_id,
        settlement_id,
        item_open_amount,
        settlement_residual,
        amount,
    } = *facts;
    // Reclass via the shared machinery — the same leg the lane-level
    // `*.allocation.reverse` commands post. `None` when no payment
    // record backs the settlement (the lane's reversal already ran;
    // there is no money record to restamp).
    let Some(leg) = reclass_reverse_for_settlement(
        tx,
        inv,
        side,
        &allocation_id,
        &settlement_id,
        amount,
        &settlement_residual,
        &spec.book_id,
        &spec.accounting_date,
    )
    .await?
    else {
        return Ok(payment_outcome_ok(json!({
            "deduplicated": false,
            "payment_id": null,
            "allocation_id": allocation_id.to_string(),
            "settlement_id": settlement_id.to_string(),
            "item_open_amount": format_money(&item_open_amount),
            "settlement_residual": format_money(&settlement_residual),
            "journal_id": null,
            "allocations": [],
        })));
    };

    Ok(payment_outcome(json!({
        "deduplicated": false,
        "payment_id": leg.payment_id.to_string(),
        "allocation_id": allocation_id.to_string(),
        "settlement_id": settlement_id.to_string(),
        "item_open_amount": format_money(&item_open_amount),
        "settlement_residual": format_money(&settlement_residual),
        "unapplied_amount": format_money(&settlement_residual),
        "journal_id": leg.journal_id.to_string(),
        "allocations": [],
    })))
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

// ---------------------------------------------------------------------------
// refund / chargeback — separate money-OUT events linked to the original
// ---------------------------------------------------------------------------

/// `payments.refund.record` — pay unapplied cash back out; residual-gated.
pub async fn refund(
    tx: &DatabaseTransaction,
    ctx: &crate::finance::authorization::ResolvedExecutionContext,
    inv: &Invocation,
    spec: &RefundSpec,
) -> Result<PaymentOutcome, SettlementError> {
    money_out_event(
        tx,
        ctx,
        inv,
        PaymentKind::Refund,
        spec.book_id,
        &spec.original_payment_id,
        &spec.source_ref,
        spec.amount,
        spec.accounting_date,
        spec.evidence_id,
        spec.reason.clone(),
        false,
    )
    .await
}

/// `payments.chargeback.record` — a bank clawback on the original receipt;
/// always raises a review WorkItem.
pub async fn chargeback(
    tx: &DatabaseTransaction,
    ctx: &crate::finance::authorization::ResolvedExecutionContext,
    inv: &Invocation,
    spec: &ChargebackSpec,
) -> Result<PaymentOutcome, SettlementError> {
    money_out_event(
        tx,
        ctx,
        inv,
        PaymentKind::Chargeback,
        spec.book_id,
        &spec.original_payment_id,
        &spec.source_ref,
        spec.amount,
        spec.accounting_date,
        spec.evidence_id,
        spec.reason.clone(),
        true,
    )
    .await
}

/// Shared core for refund/chargeback: the original must be a RECEIPT with
/// enough unapplied residual; consuming it posts `DR advance / CR
/// funding` and bumps the settlement's allocated_total so the residual
/// drops truthfully.
#[allow(clippy::too_many_arguments)]
async fn money_out_event(
    tx: &DatabaseTransaction,
    ctx: &crate::finance::authorization::ResolvedExecutionContext,
    inv: &Invocation,
    kind: PaymentKind,
    book_id: Uuid,
    original_payment_id: &Uuid,
    source_ref: &str,
    amount: Decimal,
    accounting_date: AccountingDate,
    evidence_id: Option<Uuid>,
    reason: Option<String>,
    review: bool,
) -> Result<PaymentOutcome, SettlementError> {
    let entity = ctx.entity_id();
    if amount <= Decimal::ZERO {
        return Err(SettlementError::forbidden("amount_positive_required"));
    }
    if source_ref.trim().is_empty() {
        return Err(SettlementError::forbidden("source_ref_required"));
    }
    let original = rows::get_payment_for_update(tx, original_payment_id)
        .await?
        .ok_or_else(|| SettlementError::not_found("payment_records", *original_payment_id))?;
    if original.entity_id != entity {
        return Err(SettlementError::not_found(
            "payment_records",
            *original_payment_id,
        ));
    }
    if original.kind != PaymentKind::Receipt {
        return Err(SettlementError::forbidden("original_not_receipt"));
    }
    if original.book_id != book_id {
        return Err(SettlementError::forbidden("book_mismatch"));
    }

    // The original settlement's residual gates the money-out — the
    // caller reverses allocations first when it doesn't fit (never a
    // forced negative outstanding).
    let settlement =
        receivables::rows::get_settlement_for_update(tx, &entity, &original.settlement_id)
            .await?
            .ok_or_else(|| {
                SettlementError::not_found("ar_settlement_sources", original.settlement_id)
            })?;
    if settlement.residual < amount {
        return Err(SettlementError::insufficient_residual("original_residual"));
    }
    let new_residual = settlement.residual - amount;
    let new_allocated = settlement.allocated_total + amount;
    let lifecycle = if new_residual.is_zero() {
        receivables::types::SettlementLifecycle::Exhausted
    } else {
        receivables::types::SettlementLifecycle::Open
    };
    let journal_id_pre = None;
    receivables::rows::update_settlement_balances(
        tx,
        &settlement,
        &new_allocated,
        &new_residual,
        lifecycle,
        journal_id_pre,
    )
    .await?;

    let payment_id = digest::payment_identity(&entity, kind.as_str(), source_ref);
    let (_funding_id, funding_number) = funding_account(tx, &original.funding_account_id).await?;
    let currency = crate::finance::context::CurrencyCode::parse(&original.currency)
        .map_err(SettlementError::from)?;
    let advance = role_account(
        tx,
        &original.book_id,
        AccountRole::CustomerAdvance,
        currency.as_str(),
    )
    .await?;
    let lines = vec![
        json!({"account_number": advance, "debit": format_money(&amount), "credit": format_money(&Decimal::ZERO)}),
        json!({"account_number": funding_number, "debit": format_money(&Decimal::ZERO), "credit": format_money(&amount)}),
    ];
    let desc = match kind {
        PaymentKind::Refund => format!("refund of {}", original.source_ref),
        _ => format!("chargeback of {}", original.source_ref),
    };
    let (journal_id, _n) = commit_journal(
        tx,
        inv,
        original.book_id,
        &accounting_date,
        &desc,
        lines,
        &format!("pay:{}#{}", payment_id, kind.as_str().to_lowercase()),
    )
    .await
    .map_err(SettlementError::from)?;

    let record = PaymentRecord {
        payment_id,
        entity_id: entity,
        kind,
        direction: PaymentDirection::Out,
        party_id: original.party_id,
        book_id: original.book_id,
        currency: original.currency.clone(),
        amount,
        accounting_date,
        funding_account_id: original.funding_account_id,
        source_ref: source_ref.to_string(),
        channel: original.channel,
        provider: original.provider.clone(),
        provider_event_id: None,
        evidence_id,
        settlement_side: SettlementSide::Ar,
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
            "kind": kind.as_str(),
            "amount": format_money(&amount),
            "original_payment_id": original.payment_id.to_string(),
            "journal_id": journal_id.to_string(),
            "reason": reason,
        }),
        &inv.command_id,
    )
    .await?;
    let original = rows::update_payment_unapplied(tx, &original, &new_residual).await?;
    rows::append_payment_event(
        tx,
        &original,
        match kind {
            PaymentKind::Refund => PaymentEventKind::Refunded,
            _ => PaymentEventKind::Chargebacked,
        },
        &json!({
            "refund_payment_id": payment_id.to_string(),
            "amount": format_money(&amount),
            "residual_after": format_money(&new_residual),
        }),
        &inv.command_id,
    )
    .await?;

    // Chargebacks always leave a review task — clawbacks need human
    // follow-up, never silent booking.
    let mut work_item_id: Option<Uuid> = None;
    if review {
        let (wi, _created) = workitem::create(
            tx,
            &inv.context,
            &NewWorkItem {
                item_type: "payments.chargeback_review".to_string(),
                book_id: Some(original.book_id),
                source_kind: Some("payment_records".to_string()),
                source_id: Some(payment_id.to_string()),
                source_version: Some(1),
                title_key: "workitem.payments.chargeback_review".to_string(),
                safe_parameters: json!({
                    "original_payment_id": original.payment_id.to_string(),
                    "amount": format_money(&amount),
                    "reason": reason,
                }),
                reason_code: Some("chargeback".to_string()),
                priority: 80,
                due_at: None,
                queue: "collections".to_string(),
                available_actions: json!(["payments.chargeback.resolve"]),
                blocked_reasons: json!([]),
                evidence_refs: json!([]),
                required: false,
                dedupe_key: digest::chargeback_review_key(&payment_id),
            },
        )
        .await
        .map_err(SettlementError::from)?;
        work_item_id = Some(wi.work_item_id);
    }

    Ok(payment_outcome(json!({
        "deduplicated": false,
        "payment_id": payment_id.to_string(),
        "kind": kind.as_str(),
        "direction": "OUT",
        "party_id": original.party_id.to_string(),
        "amount": format_money(&amount),
        "accounting_date": accounting_date.to_db_string(),
        "original_payment_id": original.payment_id.to_string(),
        "settlement_id": original.settlement_id.to_string(),
        "settlement_residual": format_money(&new_residual),
        "original_unapplied_amount": format_money(&new_residual),
        "journal_id": journal_id.to_string(),
        "work_item_id": work_item_id.map(|w| w.to_string()),
        "allocations": [],
    })))
}
