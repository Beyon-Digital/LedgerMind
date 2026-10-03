//! Recognition execution — the earned side of the independent-events
//! contract. Executing one PENDING scheduled occurrence posts
//! `DR deferral / CR revenue` and advances `recognized_total`. Every
//! occurrence is idempotent: its row's `FOR UPDATE` + terminal status
//! make a retried command or re-claimed job converge on the recorded
//! journal, never a second posting.

use rust_decimal::Decimal;
use sea_orm::DatabaseTransaction;

use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::uow::Invocation;
use crate::finance::context;

use super::contracts;
use super::error::RevenueError;
use super::legs::{self, LegLine};
use super::rows;
use super::types::*;

/// `revenue.recognition.execute` (and the durable job's tx body): post
/// one PENDING occurrence. Idempotent — a RECOGNIZED occurrence returns
/// its recorded journal (`deduplicated`), never a twin.
pub async fn execute_occurrence(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &ExecuteRecognitionSpec,
) -> Result<RecognitionExecuteOutcome, RevenueError> {
    // Lock order: period FOR SHARE guard before the contract head (a
    // business aggregate). Under the UoW the declared posting scope
    // already took it; job-driven executions take it here.
    context::period_guard_for(tx, &[spec.book_id], &spec.accounting_date).await?;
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
    let occurrence = rows::lock_occurrence(tx, spec.occurrence_id)
        .await?
        .ok_or_else(|| {
            RevenueError::not_found("rev_recognition_occurrences", spec.occurrence_id)
        })?;
    if occurrence.contract_id != contract.contract_id {
        return Err(RevenueError::forbidden("occurrence_scope_mismatch"));
    }
    // The occurrence carries the version that materialized it — its
    // posting accounts (a later version could name different accounts,
    // but pending rows are always the governing version's).
    let version = rows::get_version(tx, occurrence.contract_version_id)
        .await?
        .ok_or_else(|| RevenueError::dependency("version_missing"))?;
    if version.status != VersionedStatus::Active {
        return Err(RevenueError::forbidden("occurrence_superseded_version"));
    }
    match occurrence.status {
        OccurrenceStatus::Recognized => {
            let journal_id = occurrence
                .journal_id
                .ok_or_else(|| RevenueError::dependency("recognized_journal_missing"))?;
            let journal = crate::finance::posting::rows::get_journal(tx, journal_id)
                .await
                .map_err(|e| RevenueError::new(e.code(), e.reason(), e.next_action()))?
                .ok_or_else(|| RevenueError::dependency("recognized_journal_row_missing"))?;
            return Ok(RecognitionExecuteOutcome {
                occurrence_id: occurrence.occurrence_id,
                deduplicated: true,
                journal_id,
                journal_number: journal.head_seq,
                event_id: journal.source_event_id,
                billed_total: contract.billed_total,
                recognized_total: contract.recognized_total,
            });
        }
        OccurrenceStatus::Pending => {}
        s => {
            return Err(RevenueError::forbidden(format!(
                "occurrence_not_pending:{}",
                s.as_str()
            )))
        }
    }
    if spec.accounting_date.naive() < occurrence.recognition_date {
        return Err(RevenueError::forbidden("posting_before_schedule"));
    }
    let leg = legs::run_leg(
        tx,
        inv,
        &format!("recognition:{}", occurrence.occurrence_id),
        contract.book_id,
        &spec.accounting_date,
        &format!("Contract revenue {} #{}", contract.code, occurrence.seq),
        &[
            LegLine {
                account_number: version.deferral_account_number.clone(),
                debit: occurrence.amount,
                credit: Decimal::ZERO,
            },
            LegLine {
                account_number: version.revenue_account_number.clone(),
                debit: Decimal::ZERO,
                credit: occurrence.amount,
            },
        ],
    )
    .await?;
    rows::mark_occurrence_executed(
        tx,
        &occurrence,
        spec.accounting_date.naive(),
        leg.journal_id,
        inv.command_id,
    )
    .await?;
    contract.recognized_total += occurrence.amount;
    let event_id = contracts::emit(
        tx,
        &mut contract,
        EventKind::Recognized,
        serde_json::json!({
            "occurrence_id": occurrence.occurrence_id.to_string(),
            "amount": occurrence.amount.to_string(),
            "journal_id": leg.journal_id.to_string(),
        }),
        inv.command_id,
    )
    .await?;
    rows::update_contract_head(tx, &contract).await?;
    Ok(RecognitionExecuteOutcome {
        occurrence_id: occurrence.occurrence_id,
        deduplicated: false,
        journal_id: leg.journal_id,
        journal_number: leg.journal_number,
        event_id,
        billed_total: contract.billed_total,
        recognized_total: contract.recognized_total,
    })
}
