//! In-tx journal legs — every billing/recognition/credit fact reaches
//! the ledger through a synthetic `journal.post` invocation run by the
//! P07 bridge (the pattern `books::legs::run_primary_leg` uses), so the
//! journal, ledger event and legacy projection are byte-identical to a
//! direct posting. Deterministic leg identities derive from the parent
//! command's identity plus a stable leg key.

use rust_decimal::Decimal;
use sea_orm::DatabaseTransaction;
use uuid::Uuid;

use crate::finance::commands::digest;
use crate::finance::commands::envelope::{CommandEnvelope, PostingScope};
use crate::finance::commands::uow::Invocation;
use crate::finance::context::AccountingDate;
use crate::finance::posting::rows;
use crate::finance::posting::service::{
    BOOK_JOURNAL_EFFECT_KEY, JOURNAL_POST, LEDGER_EVENT_EFFECT_KEY,
};
use crate::render::format_money;

use super::error::RevenueError;
use super::types::{LegOutcome, CONTRACT_V1};

/// One balanced journal line: exactly one of `debit`/`credit` positive.
#[derive(Debug, Clone)]
pub struct LegLine {
    pub account_number: String,
    pub debit: Decimal,
    pub credit: Decimal,
}

/// Build + run one synthetic `journal.post` inside the caller's
/// transaction. The bridge re-validates the plan, resolves/locks
/// accounts, and commits the ledger event + book journal under the leg's
/// deterministic command identity.
pub async fn run_leg(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    leg_key: &str,
    book_id: Uuid,
    accounting_date: &AccountingDate,
    description: &str,
    lines: &[LegLine],
) -> Result<LegOutcome, RevenueError> {
    let payload = serde_json::json!({
        "book_id": book_id.to_string(),
        "accounting_date": accounting_date.to_db_string(),
        "description": description,
        "lines": lines.iter().map(|l| {
            serde_json::json!({
                "account_number": l.account_number,
                "debit": format_money(&l.debit),
                "credit": format_money(&l.credit),
            })
        }).collect::<Vec<_>>(),
    });
    let envelope = CommandEnvelope {
        command_type: JOURNAL_POST.to_string(),
        contract_version: CONTRACT_V1,
        idempotency_key: format!("{}#{leg_key}", inv.envelope.idempotency_key),
        entity_id: inv.envelope.entity_id,
        book_id: Some(book_id),
        target: None,
        payload,
        source_refs: inv.envelope.source_refs.clone(),
        correlation_id: inv.envelope.correlation_id.clone(),
        causation_id: Some(inv.command_id.to_string()),
        approval_id: None,
        policy_revision: None,
        claim_id: None,
        posting: Some(PostingScope {
            accounting_date: *accounting_date,
            book_ids: vec![book_id],
        }),
    };
    let digest = envelope.payload_digest();
    let leg_command_id = digest::command_identity(
        &inv.context.tenant_id(),
        JOURNAL_POST,
        &envelope.idempotency_key,
        &digest,
    );
    let leg_inv = Invocation {
        context: inv.context.clone(),
        envelope,
        command_id: leg_command_id,
        payload_digest: digest,
        claim: None,
    };
    let outcome = crate::finance::posting::bridge::run(tx, leg_inv)
        .await
        .map_err(|e| RevenueError::new(e.code(), e.reason(), e.next_action()))?;
    let journal_id = digest::effect_identity(&leg_command_id, BOOK_JOURNAL_EFFECT_KEY);
    let event_id = rows::event_id_for_execution(
        tx,
        digest::effect_identity(&leg_command_id, LEDGER_EVENT_EFFECT_KEY),
    )
    .await?
    .ok_or_else(|| RevenueError::retryable("event_missing_after_commit"))?;
    let journal_number = outcome
        .result
        .get("journal_number")
        .and_then(|v| v.as_i64())
        .ok_or_else(|| RevenueError::retryable("journal_number_missing"))?;
    let fiscal_period_id = outcome
        .result
        .get("fiscal_period_id")
        .and_then(|v| v.as_str())
        .and_then(|s| Uuid::parse_str(s).ok())
        .ok_or_else(|| RevenueError::retryable("fiscal_period_missing"))?;
    Ok(LegOutcome {
        leg_command_id,
        journal_id,
        event_id,
        journal_number,
        fiscal_period_id,
    })
}
