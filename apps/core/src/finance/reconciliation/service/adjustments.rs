//! Explicit adjustments — handoff §12.3: "If a payment is already
//! posted, link the bank line to it. If a genuinely new bank charge
//! requires a journal, prepare a separate approved adjustment effect."
//!
//! `recon.adjustment.record` books the bank line's full absolute amount
//! through the normal posting path (`commit_journal` — the synthetic
//! `journal.post` envelope under this command's identity) with its own
//! evidence and reason — never a silent plug. The dedupe claim is
//! `(entity_id, bank_line_id, classification)` — one fee explanation per
//! line, independent of the request's idempotency key. An optional bound
//! approval is verified + consumed inside the same tx.

use rust_decimal::Decimal;
use sea_orm::DatabaseTransaction;

use super::digest as svc_digest;
use super::error::ReconError;
use super::rows;
use super::sessions;
use super::types::*;
use crate::finance::commands::uow::Invocation;
use crate::finance::commercial::documents::posting as doc_posting;
use crate::finance::context::AccountingDate;
use crate::finance::workflow::approval;
use crate::finance::workflow::types::ObservedFacts;
use crate::render::format_money;

/// `recon.adjustment.record` handler.
pub async fn record(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    spec: &AdjustmentSpec,
) -> Result<serde_json::Value, ReconError> {
    if spec.reason.trim().is_empty() {
        return Err(ReconError::forbidden("adjustment_reason_required"));
    }
    let session = sessions::require_open_session(tx, spec.session_id).await?;
    sessions::require_entity(&session, inv)?;
    let line = rows::fetch_bank_line(tx, session.entity_id, spec.bank_line_id, true)
        .await?
        .ok_or_else(|| ReconError::not_found("bank_statement_lines", spec.bank_line_id))?;
    let accounting_date = spec
        .accounting_date
        .map(|d| d.naive())
        .or(line.value_date)
        .unwrap_or(line.booking_date);
    let amount = line.amount;

    // Dedupe claim FIRST — (entity, line, classification): a replayed
    // record answers the existing adjustment even though the line's
    // resolution already consumed it; a different material under the
    // same claim is a typed conflict. This must precede the lifecycle
    // gates below, which can only fire for a genuinely new claim.
    let adjustment_id = svc_digest::adjustment_identity(
        &session.entity_id,
        &spec.bank_line_id,
        spec.classification.as_str(),
    );
    if let Some(existing) = rows::fetch_adjustment_by_key(
        tx,
        session.entity_id,
        spec.bank_line_id,
        spec.classification.as_str(),
    )
    .await?
    {
        let same = existing.counterpart_account_id == spec.counterpart_account_id
            && existing.amount == amount
            && existing.accounting_date == accounting_date
            && existing.reason == spec.reason.trim();
        if !same {
            return Err(ReconError::idempotency_conflict(
                "recon_adjustments",
                adjustment_id,
            ));
        }
        return Ok(serde_json::json!({
            "adjustment_id": existing.adjustment_id.to_string(),
            "journal_id": existing.journal_id.map(|j| j.to_string()),
            "journal_number": existing.journal_number,
            "deduplicated": true,
        }));
    }

    let sl = rows::fetch_session_line(tx, spec.session_id, spec.bank_line_id)
        .await?
        .ok_or_else(|| {
            ReconError::forbidden(format!("line_not_in_session:{}", spec.bank_line_id))
        })?;
    if sl.resolution != LineResolution::Pending {
        return Err(ReconError::forbidden(format!(
            "line_already_resolved:{}",
            spec.bank_line_id
        )));
    }
    if line.recon_status != "QUEUED" {
        return Err(ReconError::forbidden(format!(
            "line_already_matched:{}",
            spec.bank_line_id
        )));
    }
    if line.currency != session.currency {
        // The adjustment posts in the account's currency — a foreign
        // line needs an explicit FX_DIFFERENCE pair the operator books
        // per currency, not a plug.
        return Err(ReconError::forbidden("adjustment_currency_mismatch"));
    }
    let counterpart_number = rows::account_number(tx, spec.counterpart_account_id).await?;
    let account = rows::lock_account(tx, session.entity_id, session.bank_account_id)
        .await?
        .ok_or_else(|| ReconError::not_found("bank_accounts", session.bank_account_id))?;
    let funding_id = account.funding_account_id()?;
    let funding_number = rows::account_number(tx, funding_id).await?;

    // Bound approval — the declared intent digest is what the approval
    // pinned (verification + consumption stay inside this tx).
    if let Some(approval_id) = spec.approval_id {
        let bound = svc_digest::adjustment_intent_digest(
            &spec.session_id,
            &spec.bank_line_id,
            spec.classification.as_str(),
            &spec.counterpart_account_id,
            &format_money(&amount),
        );
        let approval = approval::verify_binding(
            tx,
            &inv.context,
            inv,
            &approval_id,
            &bound,
            &ObservedFacts {
                source_version: Some(line.row_version),
                beneficiary_revision: None,
            },
        )
        .await?;
        approval::consume_binding(tx, &inv.context, inv, &approval).await?;
    }

    // The claim insert — a concurrent loser arriving between our check
    // above and this insert lands on the unique index and falls into
    // the same dedupe compare.
    let (by_kind, by_id) = (
        inv.context.principal().kind_str().to_string(),
        inv.context.principal().id(),
    );
    let inserted = rows::insert_adjustment(
        tx,
        adjustment_id,
        session.entity_id,
        spec.session_id,
        spec.bank_line_id,
        session.book_id,
        spec.classification.as_str(),
        spec.counterpart_account_id,
        &counterpart_number,
        amount,
        &line.currency,
        &line.direction,
        accounting_date,
        spec.reason.trim(),
        spec.evidence_id,
        spec.approval_id,
        inv.command_id,
        &by_kind,
        by_id,
    )
    .await?;
    if !inserted {
        let existing = rows::fetch_adjustment_by_key(
            tx,
            session.entity_id,
            spec.bank_line_id,
            spec.classification.as_str(),
        )
        .await?
        .ok_or_else(|| ReconError::dependency("adjustment_refetch"))?;
        let same = existing.counterpart_account_id == spec.counterpart_account_id
            && existing.amount == amount
            && existing.accounting_date == accounting_date
            && existing.reason == spec.reason.trim();
        if !same {
            return Err(ReconError::idempotency_conflict(
                "recon_adjustments",
                adjustment_id,
            ));
        }
        return Ok(serde_json::json!({
            "adjustment_id": existing.adjustment_id.to_string(),
            "journal_id": existing.journal_id.map(|j| j.to_string()),
            "journal_number": existing.journal_number,
            "deduplicated": true,
        }));
    }

    // The journal legs — bank-money side lands on the funding account,
    // the explanation on the declared counterpart. DEBIT line (money
    // out): DR counterpart / CR funding. CREDIT line: DR funding / CR
    // counterpart.
    let (debit, credit) = if line.direction == "DEBIT" {
        (counterpart_number.as_str(), funding_number.as_str())
    } else {
        (funding_number.as_str(), counterpart_number.as_str())
    };
    let zero = format_money(&Decimal::ZERO);
    let lines = vec![
        serde_json::json!({
            "account_number": debit,
            "debit": format_money(&amount),
            "credit": zero,
        }),
        serde_json::json!({
            "account_number": credit,
            "debit": zero,
            "credit": format_money(&amount),
        }),
    ];
    let (journal_id, journal_number) = doc_posting::commit_journal(
        tx,
        inv,
        session.book_id,
        &AccountingDate::from_naive(accounting_date),
        &format!(
            "recon adjustment {} — {}",
            spec.classification.as_str(),
            spec.reason.trim()
        ),
        lines,
        &svc_digest::adjustment_journal_key(&adjustment_id),
    )
    .await?;
    rows::stamp_adjustment_journal(tx, adjustment_id, journal_id, &journal_number).await?;

    // The line resolves — it carries an explicit book-side explanation.
    rows::consume_bank_line(tx, session.entity_id, spec.bank_line_id, line.row_version).await?;
    rows::resolve_session_line(
        tx,
        spec.session_id,
        spec.bank_line_id,
        LineResolution::Pending,
        LineResolution::Adjusted,
        None,
        Some(adjustment_id),
        None,
        Some(spec.reason.trim()),
        inv.command_id,
    )
    .await?;
    rows::append_session_event(
        tx,
        spec.session_id,
        session.entity_id,
        SessionEventKind::Adjusted,
        &serde_json::json!({
            "bank_line_id": spec.bank_line_id.to_string(),
            "adjustment_id": adjustment_id.to_string(),
            "classification": spec.classification.as_str(),
            "journal_id": journal_id.to_string(),
        }),
        Some(inv.command_id),
        Some(&by_kind),
        Some(by_id),
    )
    .await?;
    let checkpoint = sessions::checkpoint(
        tx,
        spec.session_id,
        serde_json::json!({"adjusted_line": spec.bank_line_id.to_string()}),
    )
    .await?;
    Ok(serde_json::json!({
        "adjustment_id": adjustment_id.to_string(),
        "journal_id": journal_id.to_string(),
        "journal_number": journal_number,
        "deduplicated": false,
        "checkpoint": checkpoint,
    }))
}
