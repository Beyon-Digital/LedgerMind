//! `CommitCommand` fixture builders for harness proofs.

use core_lib::ledger::command::CommitCommand;
use core_lib::ledger::projections::{ACCOUNT_UPSERT, BOOK_JOURNAL_ENTRY};
use uuid::Uuid;

/// A balanced two-line journal payload (string amounts verbatim, FIN-003).
pub fn journal_entry_payload(debit_account: &str, credit_account: &str, amount: &str) -> String {
    serde_json::json!({
        "description": "finance harness entry",
        "lines": [
            {
                "account_number": debit_account,
                "account_name": format!("Acct {debit_account}"),
                "account_type": "ASSET",
                "debit_amount": amount,
                "credit_amount": "0.0000",
            },
            {
                "account_number": credit_account,
                "account_name": format!("Acct {credit_account}"),
                "account_type": "LIABILITY",
                "debit_amount": "0.0000",
                "credit_amount": amount,
            },
        ],
    })
    .to_string()
}

/// An `ACCOUNT_UPSERT` payload.
pub fn account_upsert_payload(number: &str, name: &str, account_type: &str) -> String {
    serde_json::json!({
        "account_number": number,
        "account_name": name,
        "account_type": account_type,
    })
    .to_string()
}

/// A `BOOK_JOURNAL_ENTRY` commit.
pub fn journal_commit(
    user_id: &str,
    aggregate_id: Uuid,
    expected_version: i32,
    debit_account: &str,
    credit_account: &str,
    amount: &str,
    execution_id: Option<Uuid>,
) -> CommitCommand {
    CommitCommand {
        user_id: user_id.to_string(),
        command_type: BOOK_JOURNAL_ENTRY.to_string(),
        aggregate_id,
        expected_version,
        raw_json_payload: journal_entry_payload(debit_account, credit_account, amount),
        execution_id,
        // Pre-activation fixture — exercises the legacy direct path; the
        // LM-PAR-01 fence opens only on activated canonical tenants.
        canonical_runtime: false,
    }
}

/// An `ACCOUNT_UPSERT` commit.
pub fn account_commit(
    user_id: &str,
    aggregate_id: Uuid,
    expected_version: i32,
    number: &str,
    name: &str,
    account_type: &str,
) -> CommitCommand {
    CommitCommand {
        user_id: user_id.to_string(),
        command_type: ACCOUNT_UPSERT.to_string(),
        aggregate_id,
        expected_version,
        raw_json_payload: account_upsert_payload(number, name, account_type),
        execution_id: None,
        canonical_runtime: false,
    }
}
