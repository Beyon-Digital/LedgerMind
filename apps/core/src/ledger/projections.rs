//! Projection application — read-model updates inside the command transaction.
//!
//! Port of PRD §5.4: after the event append confirms, relational projections
//! update so GraphQL reads see fresh state. Runs on the SAME
//! tenant-scoped transaction as the append (Requirement 8.5): any failure
//! here rolls back the event too, keeping `events` and its projections
//! consistent. The append-only trigger guarantees no code path can UPDATE or
//! DELETE events while correcting a projection — only full rollback exists.
//!
//! Amounts cross from the verbatim payload into `NUMERIC(28, 4)` by direct
//! text→numeric cast in SQL; Postgres rejects malformed decimals, which rolls
//! back the whole command exactly like any other projection failure.

use sea_orm::{ConnectionTrait, DatabaseTransaction, Statement};

/// Command type carrying balanced journal lines (reference contract name).
pub const BOOK_JOURNAL_ENTRY: &str = "BOOK_JOURNAL_ENTRY";

/// Command type managing chart-of-accounts rows (account upserts).
pub const ACCOUNT_UPSERT: &str = "ACCOUNT_UPSERT";

/// Apply the double-entry projection for one booked journal entry.
///
/// For each line: upsert the account row (creating with the line's net effect
/// when first seen) and insert one `projected_ledger_entries` row referencing
/// the appended event.
pub async fn apply_journal_entry(
    tx: &DatabaseTransaction,
    source_event_id: &str,
    journal_entry_id: &str,
    payload_json: &str,
) -> Result<(), sea_orm::DbErr> {
    let payload: serde_json::Value = serde_json::from_str(payload_json)
        .map_err(|e| sea_orm::DbErr::Custom(format!("payload json: {e}")))?;
    let Some(lines) = payload.get("lines").and_then(|l| l.as_array()) else {
        return Ok(()); // nothing to project for malformed/empty lines — event stored
    };

    for line in lines {
        let account_number = line
            .get("account_number")
            .and_then(|v| v.as_str())
            .unwrap_or_default();
        if account_number.is_empty() {
            continue;
        }
        let debit = line.get("debit_amount").and_then(|v| v.as_str()).unwrap_or("0");
        let credit = line.get("credit_amount").and_then(|v| v.as_str()).unwrap_or("0");

        // Optional account hints: used only when the upsert INSERTS a new
        // account; an existing row keeps its stored name/type.
        let account_name = line
            .get("account_name")
            .and_then(|v| v.as_str())
            .unwrap_or(account_number);
        let account_type = line
            .get("account_type")
            .and_then(|v| v.as_str())
            .map(|s| s.to_uppercase())
            .filter(|s| {
                matches!(
                    s.as_str(),
                    "ASSET" | "LIABILITY" | "EQUITY" | "REVENUE" | "EXPENSE"
                )
            })
            .unwrap_or_else(|| "ASSET".to_string());

        // Upsert account: create on first sight seeded with the net effect,
        // else accumulate onto the current balance.
        tx.execute(Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "INSERT INTO chart_of_accounts (account_number, account_name, account_type, current_balance) \
             VALUES ($1::varchar, $4::varchar, $5::varchar, ($2::numeric - $3::numeric)) \
             ON CONFLICT (account_number) DO UPDATE \
             SET current_balance = chart_of_accounts.current_balance \
                  + ($2::numeric - $3::numeric) \
               RETURNING id::text AS id",
            [
                account_number.into(),
                debit.into(),
                credit.into(),
                account_name.into(),
                account_type.into(),
            ],
        ))
        .await?;

        let account_row = tx
            .query_one(Statement::from_sql_and_values(
                sea_orm::DatabaseBackend::Postgres,
                "SELECT id::text AS id FROM chart_of_accounts WHERE account_number = $1::varchar",
                [account_number.into()],
            ))
            .await?
            .ok_or_else(|| sea_orm::DbErr::RecordNotFound(account_number.to_string()))?;
        let account_id: String = account_row.try_get("", "id")?;

        tx.execute(Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "INSERT INTO projected_ledger_entries \
             (source_event_id, journal_entry_id, account_id, \
              debit_amount, credit_amount, description, posted_at) \
             VALUES ($1::uuid, $2::uuid, $3::uuid, $4::numeric, $5::numeric, $6::text, NOW())",
            [
                source_event_id.into(),
                journal_entry_id.into(),
                account_id.clone().into(),
                debit.into(),
                credit.into(),
                payload
                    .get("description")
                    .and_then(|d| d.as_str())
                    .unwrap_or_default()
                    .into(),
            ],
        ))
        .await?;

        // Tax attribution: a line carrying `tax` metadata writes one
        // auditable tax_postings row in the same transaction (Req 4.2).
        if let Some(tax) = line.get("tax").and_then(|t| t.as_object()) {
            let tax_code = tax.get("code").and_then(|v| v.as_str()).unwrap_or_default();
            if !tax_code.is_empty() {
                let component = tax
                    .get("component")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default();
                let direction = tax
                    .get("direction")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_uppercase())
                    .filter(|s| s == "OUTPUT" || s == "INPUT")
                    .unwrap_or_else(|| "OUTPUT".to_string());
                let base_amount = tax
                    .get("base_amount")
                    .and_then(|v| v.as_str())
                    .unwrap_or("0");
                // Index of the taxed base line in the entry — lets reports
                // count the base once per taxed line across components.
                let line_seq: i32 = tax
                    .get("line_seq")
                    .and_then(|v| v.as_i64())
                    .unwrap_or(0) as i32;
                let tax_amount = if debit != "0" { debit } else { credit };
                tx.execute(Statement::from_sql_and_values(
                    sea_orm::DatabaseBackend::Postgres,
                    "INSERT INTO tax_postings \
                     (source_event_id, journal_entry_id, account_id, tax_code, \
                      component_name, direction, taxed_line_seq, base_amount, tax_amount, \
                      posted_at) \
                     VALUES ($1::uuid, $2::uuid, $3::uuid, $4::varchar, $5::varchar, \
                             $6::varchar, $7, $8::numeric, $9::numeric, NOW())",
                    [
                        source_event_id.into(),
                        journal_entry_id.into(),
                        account_id.into(),
                        tax_code.into(),
                        component.into(),
                        direction.into(),
                        line_seq.into(),
                        base_amount.into(),
                        tax_amount.into(),
                    ],
                ))
                .await?;
            }
        }
    }
    Ok(())
}

/// Apply an `ACCOUNT_UPSERT`: insert or update the account row with the
/// payload's real name/type/activity (unlike journal auto-upsert, which
/// only seeds defaults on first sight).
pub async fn apply_account_upsert(
    tx: &DatabaseTransaction,
    payload_json: &str,
) -> Result<(), sea_orm::DbErr> {
    let payload: serde_json::Value = serde_json::from_str(payload_json)
        .map_err(|e| sea_orm::DbErr::Custom(format!("payload json: {e}")))?;
    let account_number = payload
        .get("account_number")
        .and_then(|v| v.as_str())
        .unwrap_or_default();
    if account_number.is_empty() {
        return Ok(());
    }
    let account_name = payload
        .get("account_name")
        .and_then(|v| v.as_str())
        .unwrap_or(account_number);
    let account_type = payload
        .get("account_type")
        .and_then(|v| v.as_str())
        .map(|s| s.to_uppercase())
        .filter(|s| {
            matches!(
                s.as_str(),
                "ASSET" | "LIABILITY" | "EQUITY" | "REVENUE" | "EXPENSE"
            )
        })
        .unwrap_or_else(|| "ASSET".to_string());
    let is_active = payload
        .get("is_active")
        .and_then(|v| v.as_bool())
        .unwrap_or(true);

    tx.execute(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        "INSERT INTO chart_of_accounts \
         (account_number, account_name, account_type, current_balance, is_active) \
         VALUES ($1::varchar, $2::varchar, $3::varchar, 0.0000, $4) \
         ON CONFLICT (account_number) DO UPDATE \
         SET account_name = EXCLUDED.account_name, \
             account_type = EXCLUDED.account_type, \
             is_active = EXCLUDED.is_active",
        [
            account_number.into(),
            account_name.into(),
            account_type.into(),
            is_active.into(),
        ],
    ))
    .await?;
    Ok(())
}
