//! The movement-time posting adapter: builds the `journal.post` plan for
//! a stock movement's value delta and commits it through the posting
//! bridge (`crate::finance::posting::bridge::run`) INSIDE the movement's
//! command transaction — the same `commit_journal` pattern the
//! commercial documents use. No ledger table is touched directly, and a
//! failed issue rolls back the journal AND the stock fold with it (the
//! atomicity the work package requires).
//!
//! A movement with an exact-zero value delta posts no journal — the
//! deterministic zero-value rule: the fold is real stock movement with
//! nothing to book, so `journal_id` stays NULL and the receipt names
//! `journal_skipped: zero_value`.

use rust_decimal::Decimal;
use sea_orm::DatabaseTransaction;
use serde_json::Value;
use uuid::Uuid;

use crate::finance::commands::envelope::{CommandEnvelope, PostingScope};
use crate::finance::commands::uow::Invocation;
use crate::finance::posting;
use crate::render::format_money;

use super::error::InventoryError;
use super::lock_trace::{self, LockEvent};

fn journal_line(account_number: &str, debit: &Decimal, credit: &Decimal) -> Value {
    serde_json::json!({
        "account_number": account_number,
        "debit": format_money(debit),
        "credit": format_money(credit),
    })
}

/// Commit a `journal.post` through the posting bridge inside the
/// caller's transaction. The synthetic envelope carries this command's
/// `command_id` so journal/event ids derive deterministically from the
/// movement command (replay names the same rows).
///
/// `lines` must already balance (the bridge's plan decode re-verifies
/// debits == credits in the book's functional currency).
pub async fn commit_journal(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    book_id: Uuid,
    accounting_date: &crate::finance::context::AccountingDate,
    description: &str,
    lines: Vec<Value>,
    journal_key: &str,
) -> Result<(Uuid, String), InventoryError> {
    lock_trace::note(LockEvent::Journal);
    let payload = serde_json::json!({
        "book_id": book_id.to_string(),
        "accounting_date": accounting_date.to_db_string(),
        "description": description,
        "lines": lines,
    });
    let envelope = CommandEnvelope {
        command_type: posting::JOURNAL_POST.to_string(),
        contract_version: 1,
        idempotency_key: format!("{}#{journal_key}", inv.envelope.idempotency_key),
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
    // One inventory command commits at most one journal leg, but the
    // deterministic journal-command identity is the same derivation the
    // document lane uses — collision-free while a replay names the same
    // rows.
    let journal_command_id = crate::finance::commands::digest::command_identity(
        &inv.context.tenant_id(),
        posting::JOURNAL_POST,
        &envelope.idempotency_key,
        &digest,
    );
    let journal_inv = Invocation {
        context: inv.context.clone(),
        envelope,
        command_id: journal_command_id,
        payload_digest: digest,
        claim: None,
    };
    let outcome = posting::bridge::run(tx, journal_inv)
        .await
        .map_err(InventoryError::from)?;
    let journal_id = crate::finance::commands::digest::effect_identity(
        &journal_command_id,
        posting::BOOK_JOURNAL_EFFECT_KEY,
    );
    let journal_number = outcome
        .result
        .get("journal_number")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    Ok((journal_id, journal_number))
}

/// An n-leg journal plan from `(account number, debit, credit)` triples. A
/// triple with neither a debit nor a credit is dropped, so a caller can pass
/// every possible leg and let the zero ones fall away. The legs are not
/// checked here; the bridge re-verifies that debits equal credits.
pub fn multi_lines(legs: &[(&str, Decimal, Decimal)]) -> Vec<Value> {
    legs.iter()
        .filter(|(_, debit, credit)| !debit.is_zero() || !credit.is_zero())
        .map(|(account, debit, credit)| journal_line(account, debit, credit))
        .collect()
}

/// The two-line journal plan for a stock movement — `debit` account on
/// the value-moving side, `credit` on the other. Callers compute the
/// signed `value` before folding; the plan always carries the absolute
/// amount on the correct side.
pub fn movement_lines(
    debit_account_number: &str,
    credit_account_number: &str,
    value: &Decimal,
) -> Vec<Value> {
    vec![
        journal_line(debit_account_number, &value.abs(), &Decimal::ZERO),
        journal_line(credit_account_number, &Decimal::ZERO, &value.abs()),
    ]
}
