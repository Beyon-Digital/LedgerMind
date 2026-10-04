//! Billing execution + credit memos — the billing side of the
//! independent-events contract. Executing a scheduled billing event
//! posts `DR billing / CR deferral` and advances `billed_total`; a
//! credit memo posts `DR deferral / CR billing` bounded by the deferred
//! (unearned billed) position. Neither touches `recognized_total` —
//! billing never implies recognition.

use rust_decimal::Decimal;
use sea_orm::DatabaseTransaction;
use uuid::Uuid;

use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::uow::Invocation;
use crate::finance::context::{self, AccountingDate, CurrencyCode, Money};

use super::contracts;
use super::digest;
use super::error::RevenueError;
use super::legs::{self, LegLine};
use super::rows;
use super::types::*;

/// Lock order inside an execute tx: the period FOR SHARE guard comes
/// before the contract head (a business aggregate) per
/// contracts/v1/lock-order-and-transactions — the caller's declared
/// posting scope already took it under the UoW; job-driven executions
/// take it here. `FOR SHARE` is idempotent in-tx.
async fn guard_period(
    tx: &DatabaseTransaction,
    book_id: Uuid,
    accounting_date: &AccountingDate,
) -> Result<(), RevenueError> {
    context::period_guard_for(tx, &[book_id], accounting_date).await?;
    Ok(())
}

/// `revenue.billing.execute` (and the durable job's tx body): post one
/// PENDING scheduled billing event. Idempotent — a BILLED event returns
/// its recorded journal (`deduplicated`), never a twin.
pub async fn execute_event(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &ExecuteBillingSpec,
) -> Result<BillingExecuteOutcome, RevenueError> {
    guard_period(tx, spec.book_id, &spec.accounting_date).await?;
    let mut contract = rows::lock_contract(tx, spec.contract_id)
        .await?
        .ok_or_else(|| RevenueError::not_found("rev_contracts", spec.contract_id))?;
    if contract.entity_id != ctx.entity_id() {
        return Err(RevenueError::forbidden("entity_scope_mismatch"));
    }
    if contract.book_id != spec.book_id {
        return Err(RevenueError::forbidden("book_scope_mismatch"));
    }
    if contract.lifecycle != ContractLifecycle::Active {
        return Err(RevenueError::forbidden(format!(
            "contract_not_active:{}",
            contract.lifecycle.as_str()
        )));
    }
    let event = rows::lock_billing_event(tx, spec.billing_event_id)
        .await?
        .ok_or_else(|| RevenueError::not_found("rev_billing_events", spec.billing_event_id))?;
    if event.contract_id != contract.contract_id {
        return Err(RevenueError::forbidden("billing_event_scope_mismatch"));
    }
    let version = rows::get_version(tx, event.contract_version_id)
        .await?
        .ok_or_else(|| RevenueError::dependency("version_missing"))?;
    if version.status != VersionedStatus::Active {
        return Err(RevenueError::forbidden("billing_event_superseded_version"));
    }
    match event.status {
        BillingStatus::Billed => {
            let journal_id = event
                .journal_id
                .ok_or_else(|| RevenueError::dependency("billed_journal_missing"))?;
            let journal = crate::finance::posting::rows::get_journal(tx, journal_id)
                .await
                .map_err(|e| RevenueError::new(e.code(), e.reason(), e.next_action()))?
                .ok_or_else(|| RevenueError::dependency("billed_journal_row_missing"))?;
            return Ok(BillingExecuteOutcome {
                billing_event_id: event.billing_event_id,
                deduplicated: true,
                journal_id,
                journal_number: journal.head_seq,
                event_id: journal.source_event_id,
                billed_total: contract.billed_total,
                recognized_total: contract.recognized_total,
            });
        }
        BillingStatus::Pending => {}
        s => {
            return Err(RevenueError::forbidden(format!(
                "billing_event_not_pending:{}",
                s.as_str()
            )))
        }
    }
    let scheduled = AccountingDate::from_naive(event.billing_date);
    if spec.accounting_date.naive() < scheduled.naive() {
        return Err(RevenueError::forbidden("posting_before_schedule"));
    }
    let leg = legs::run_leg(
        tx,
        inv,
        &format!("billing:{}", event.billing_event_id),
        contract.book_id,
        &spec.accounting_date,
        &format!("Contract billing {} #{}", contract.code, event.seq),
        &[
            LegLine {
                account_number: version.billing_account_number.clone(),
                debit: event.amount,
                credit: Decimal::ZERO,
            },
            LegLine {
                account_number: version.deferral_account_number.clone(),
                debit: Decimal::ZERO,
                credit: event.amount,
            },
        ],
    )
    .await?;
    rows::mark_billing_executed(
        tx,
        &event,
        spec.accounting_date.naive(),
        leg.journal_id,
        inv.command_id,
        spec.document_ref.as_deref(),
    )
    .await?;
    contract.billed_total += event.amount;
    let event_id = contracts::emit(
        tx,
        &mut contract,
        EventKind::Billed,
        serde_json::json!({
            "billing_event_id": event.billing_event_id.to_string(),
            "amount": event.amount.to_string(),
            "journal_id": leg.journal_id.to_string(),
        }),
        inv.command_id,
    )
    .await?;
    rows::update_contract_head(tx, &contract).await?;
    Ok(BillingExecuteOutcome {
        billing_event_id: event.billing_event_id,
        deduplicated: false,
        journal_id: leg.journal_id,
        journal_number: leg.journal_number,
        event_id,
        billed_total: contract.billed_total,
        recognized_total: contract.recognized_total,
    })
}

/// `revenue.credit.issue` — an immediate credit memo `DR deferral /
/// CR billing` bounded to the deferred (unearned billed) position;
/// reducing earned revenue is out of the first profile's bounds.
pub async fn issue_credit(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &IssueCreditSpec,
) -> Result<CreditOutcome, RevenueError> {
    guard_period(tx, spec.book_id, &spec.credit_date).await?;
    let mut contract = rows::lock_contract(tx, spec.contract_id)
        .await?
        .ok_or_else(|| RevenueError::not_found("rev_contracts", spec.contract_id))?;
    if contract.entity_id != ctx.entity_id() {
        return Err(RevenueError::forbidden("entity_scope_mismatch"));
    }
    if contract.book_id != spec.book_id {
        return Err(RevenueError::forbidden("book_scope_mismatch"));
    }
    if contract.lifecycle != ContractLifecycle::Active {
        return Err(RevenueError::forbidden(format!(
            "contract_not_active:{}",
            contract.lifecycle.as_str()
        )));
    }
    if spec.reason.len() > MAX_REASON_LEN {
        return Err(RevenueError::forbidden("reason_bound"));
    }
    if let Some(r) = &spec.document_ref {
        if r.len() > MAX_DOCUMENT_REF_LEN {
            return Err(RevenueError::forbidden("document_ref_bound"));
        }
    }
    let version = rows::current_version(tx, contract.contract_id)
        .await?
        .ok_or_else(|| RevenueError::dependency("version_missing"))?;
    let currency = CurrencyCode::parse(&contract.currency)?;
    let amount = Money::parse(&spec.amount, currency)?.amount();
    if amount <= Decimal::ZERO {
        return Err(RevenueError::forbidden("credit_amount_not_positive"));
    }
    let deferred = contract.billed_total - contract.recognized_total;
    if amount > deferred {
        return Err(RevenueError::insufficient_residual(format!(
            "credit_exceeds_deferred:{amount}/{deferred}"
        )));
    }
    let leg = legs::run_leg(
        tx,
        inv,
        "credit:0",
        contract.book_id,
        &spec.credit_date,
        &format!("Contract credit {}", contract.code),
        &[
            LegLine {
                account_number: version.deferral_account_number.clone(),
                debit: amount,
                credit: Decimal::ZERO,
            },
            LegLine {
                account_number: version.billing_account_number.clone(),
                debit: Decimal::ZERO,
                credit: amount,
            },
        ],
    )
    .await?;
    let credit_event_id = digest::credit_event_identity(&inv.command_id);
    rows::insert_credit_event(
        tx,
        credit_event_id,
        ctx.entity_id(),
        contract.contract_id,
        version.contract_version_id,
        spec.credit_date.naive(),
        amount,
        &spec.reason,
        leg.journal_id,
        spec.document_ref.as_deref(),
        inv.command_id,
    )
    .await?;
    contract.billed_total -= amount;
    let event_id = contracts::emit(
        tx,
        &mut contract,
        EventKind::Credited,
        serde_json::json!({
            "credit_event_id": credit_event_id.to_string(),
            "amount": amount.to_string(),
            "journal_id": leg.journal_id.to_string(),
        }),
        inv.command_id,
    )
    .await?;
    rows::update_contract_head(tx, &contract).await?;
    Ok(CreditOutcome {
        credit_event_id,
        journal_id: leg.journal_id,
        journal_number: leg.journal_number,
        event_id,
        amount,
        billed_total: contract.billed_total,
        recognized_total: contract.recognized_total,
        deferred_position: contract.billed_total - contract.recognized_total,
    })
}
