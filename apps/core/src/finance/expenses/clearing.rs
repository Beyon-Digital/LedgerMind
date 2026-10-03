//! Corporate-card clearing — the convergence side of the card-paid
//! split. A claim with `COMPANY_CARD` lines posts a second BILL to the
//! card program party; the clearing record binds that payable and moves
//! OUTSTANDING → CLEARED once the card payable is fully allocated (the
//! statement payment applied through the settlements lane), or →
//! ABSORBED when the claim voids.

use sea_orm::{ConnectionTrait, DatabaseTransaction};
use uuid::Uuid;

use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::uow::Invocation;
use crate::finance::payables::types::OpenItemLifecycle;

use super::digest;
use super::error::ExpenseError;
use super::rows;
use super::rowutil as ru;
use super::types::*;

/// `expenses.card.clear` — converge the clearing: the bound card open
/// item must be fully allocated (the statement payment settled it).
/// Stamps CLEARED with the latest payment's id and lands the claim's
/// CARD_CLEARED event. Idempotent-convergent — a cleared clearing never
/// un-clears.
pub async fn clear(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &CardClearSpec,
) -> Result<CardClearing, ExpenseError> {
    let entity_id = ctx.entity_id();
    let clearing = rows::get_clearing_for_update(tx, &entity_id, &spec.clearing_id)
        .await?
        .ok_or_else(|| ExpenseError::not_found("expense_card_clearings", spec.clearing_id))?;
    if clearing.state == ClearingState::Cleared {
        return Ok(clearing);
    }
    if clearing.state == ClearingState::Absorbed {
        return Err(ExpenseError::forbidden("clearing_absorbed"));
    }

    let item = crate::finance::payables::rows::get_open_item_for_update(
        tx,
        &entity_id,
        &clearing.card_open_item_id,
    )
    .await
    .map_err(ExpenseError::from)?
    .ok_or_else(|| ExpenseError::dependency("card_open_item_missing"))?;
    if item.open_amount != rust_decimal::Decimal::ZERO
        || !matches!(
            item.lifecycle,
            OpenItemLifecycle::Settled | OpenItemLifecycle::Closed
        )
    {
        return Err(ExpenseError::forbidden(format!(
            "clearing_requires_settled:{}:open:{}",
            item.lifecycle.as_str(),
            item.open_amount
        )));
    }

    // The payment that cleared it — the newest APPLY allocation carrying
    // a payment id on this item.
    let payment_id: Option<Uuid> = tx
        .query_one(ru::stmt(
            "SELECT payment_id::text AS payment_id FROM ap_allocation_events \
             WHERE open_item_id = $1::uuid AND kind = 'APPLY' AND payment_id IS NOT NULL \
             ORDER BY seq DESC LIMIT 1",
            vec![item.open_item_id.to_string().into()],
        ))
        .await?
        .and_then(|r| {
            r.try_get::<Option<String>>("", "payment_id")
                .ok()
                .flatten()
                .and_then(|s| Uuid::parse_str(&s).ok())
        });

    let updated = rows::update_clearing(
        tx,
        &clearing,
        ClearingState::Cleared,
        payment_id,
        Some(inv.command_id),
        Some(chrono::Utc::now()),
    )
    .await?;

    let claim = rows::get_claim_for_update(tx, &entity_id, &clearing.claim_id)
        .await?
        .ok_or_else(|| ExpenseError::dependency("clearing_claim_missing"))?;
    let seq = claim.event_seq + 1;
    rows::insert_claim_event(
        tx,
        &entity_id,
        &claim.claim_id,
        seq,
        ClaimEventKind::CardCleared,
        &serde_json::json!({
            "clearing_id": clearing.clearing_id.to_string(),
            "cleared_payment_id": payment_id.map(|p| p.to_string()),
            "amount": crate::render::format_money(&clearing.amount),
        }),
        &inv.command_id,
        &digest::claim_event_identity(&inv.command_id, "card-cleared"),
    )
    .await?;
    rows::update_claim(
        tx,
        &claim,
        claim.lifecycle,
        claim.duplicate_state,
        claim.duplicate_work_item_id,
        claim.duplicate_of_claim_id,
        claim.approval_id,
        claim.planned_accounting_date,
        claim.request_nonce,
        claim.policy_set_name.clone(),
        claim.policy_decision_id,
        claim.policy_outcome.clone(),
        claim.policy_revision.clone(),
        claim.employee_header_id,
        claim.card_header_id,
        claim.employee_document_number.clone(),
        claim.card_document_number.clone(),
        claim.employee_journal_id,
        claim.card_journal_id,
        claim.employee_open_item_id,
        claim.card_open_item_id,
        claim.reimbursed_total,
        claim.reimbursement_state,
        claim.reimbursed_at,
        seq,
    )
    .await?;

    Ok(updated)
}
