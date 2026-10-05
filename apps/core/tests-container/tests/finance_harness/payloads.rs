//! `CommitCommand` fixture builders for harness proofs.

use core_lib::ledger::command::CommitCommand;
use core_lib::ledger::projections::BOOK_JOURNAL_ENTRY;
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
    }
}
