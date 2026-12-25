//! Raw-SQL row access for the expenses lane. Same convention as the
//! sibling lanes: `::text` casts on every non-text column, typed local
//! decode, all mutations under `FOR UPDATE` reads taken by the caller.

use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DatabaseTransaction, QueryResult};
use uuid::Uuid;

use crate::finance::commercial::documents::draft_tax::stated_reason;
use crate::finance::commercial::documents::types::{ItcOverrideSpec, SupplierInvoice};
use crate::finance::quick_entry::PurchaseFacts;
use crate::tax::itc::outcome_token;

use super::error::ExpenseError;
use super::rowutil as ru;
use super::types::*;

const CLAIM_COLUMNS: &str = "claim_id::text AS claim_id, entity_id::text AS entity_id, \
     employee_party_id::text AS employee_party_id, book_id::text AS book_id, \
     claim_reference, claim_ref_norm, ref_serial, report_date::text AS report_date, \
     received_channel, currency, card_party_id::text AS card_party_id, \
     beneficiary_id::text AS beneficiary_id, beneficiary_revision::text AS beneficiary_revision, \
     memo, line_count, personal_total::text AS personal_total, card_total::text AS card_total, \
     mileage_total::text AS mileage_total, policy_set_name, \
     policy_decision_id::text AS policy_decision_id, policy_outcome, policy_revision, \
     lifecycle, duplicate_state, duplicate_work_item_id::text AS duplicate_work_item_id, \
     duplicate_of_claim_id::text AS duplicate_of_claim_id, approval_id::text AS approval_id, \
     planned_accounting_date::text AS planned_accounting_date, request_nonce, \
     employee_header_id::text AS employee_header_id, card_header_id::text AS card_header_id, \
     employee_document_number, card_document_number, \
     employee_journal_id::text AS employee_journal_id, card_journal_id::text AS card_journal_id, \
     employee_open_item_id::text AS employee_open_item_id, \
     card_open_item_id::text AS card_open_item_id, \
     reimbursed_total::text AS reimbursed_total, reimbursement_state, reimbursed_at, \
     event_seq, created_command_id::text AS created_command_id, created_at, row_version";

const LINE_COLUMNS: &str = "line_id::text AS line_id, entity_id::text AS entity_id, \
     claim_id::text AS claim_id, ordinal, description, expense_date::text AS expense_date, \
     category, paid_by, amount::text AS amount, quantity::text AS quantity, \
     rate_id::text AS rate_id, account_id::text AS account_id, tax_code, \
     catalog_item_id::text AS catalog_item_id, hsn_sac, itc_outcome, itc_reason, \
     supplier_gstin, supplier_invoice_number, \
     supplier_invoice_date::text AS supplier_invoice_date, row_version";

const RECEIPT_COLUMNS: &str = "receipt_id::text AS receipt_id, entity_id::text AS entity_id, \
     claim_id::text AS claim_id, line_id::text AS line_id, evidence_id::text AS evidence_id, \
     media_object_id::text AS media_object_id, checksum_sha256, receipt_number, \
     issued_date::text AS issued_date, amount::text AS amount, created_at";

const PROFILE_COLUMNS: &str = "profile_id::text AS profile_id, entity_id::text AS entity_id, \
     name, revision, status, description, activated_at, \
     created_command_id::text AS created_command_id, created_at, row_version";

const RATE_COLUMNS: &str = "rate_id::text AS rate_id, entity_id::text AS entity_id, \
     profile_id::text AS profile_id, rate_kind, category, currency, rate::text AS rate, \
     unit, effective_from::text AS effective_from, effective_to::text AS effective_to, \
     row_version";

const CLEARING_COLUMNS: &str = "clearing_id::text AS clearing_id, entity_id::text AS entity_id, \
     claim_id::text AS claim_id, card_party_id::text AS card_party_id, \
     card_header_id::text AS card_header_id, card_open_item_id::text AS card_open_item_id, \
     card_journal_id::text AS card_journal_id, amount::text AS amount, currency, state, \
     cleared_payment_id::text AS cleared_payment_id, \
     cleared_command_id::text AS cleared_command_id, cleared_at, \
     created_command_id::text AS created_command_id, created_at, row_version";

fn dec(raw: &str, col: &str) -> Result<Decimal, ExpenseError> {
    raw.parse()
        .map_err(|_| ExpenseError::dependency(format!("{col}_decode")))
}

fn opt_dec(raw: Option<String>, col: &str) -> Result<Option<Decimal>, ExpenseError> {
    raw.map(|v| {
        v.parse()
            .map_err(|_| ExpenseError::dependency(format!("{col}_decode")))
    })
    .transpose()
}

fn dec_req(row: &QueryResult, col: &str) -> Result<Decimal, ExpenseError> {
    dec(&ru::req_str(row, col)?, col)
}

fn dec_opt(row: &QueryResult, col: &str) -> Result<Option<Decimal>, ExpenseError> {
    opt_dec(ru::opt_str(row, col)?, col)
}

fn i32_req(row: &QueryResult, col: &str) -> Result<i32, ExpenseError> {
    row.try_get::<Option<i32>>("", col)
        .map_err(ExpenseError::storage)?
        .ok_or_else(|| ExpenseError::dependency(format!("{col}_missing")))
}

fn i64_req(row: &QueryResult, col: &str) -> Result<i64, ExpenseError> {
    row.try_get::<Option<i64>>("", col)
        .map_err(ExpenseError::storage)?
        .ok_or_else(|| ExpenseError::dependency(format!("{col}_missing")))
}

fn date_req(
    row: &QueryResult,
    col: &str,
) -> Result<crate::finance::context::AccountingDate, ExpenseError> {
    ru::opt_date(row, col)?.ok_or_else(|| ExpenseError::dependency(format!("{col}_missing")))
}

fn decode_claim(row: &QueryResult) -> Result<ExpenseClaim, ExpenseError> {
    Ok(ExpenseClaim {
        claim_id: ru::req_uuid(row, "claim_id")?,
        entity_id: ru::req_uuid(row, "entity_id")?,
        employee_party_id: ru::req_uuid(row, "employee_party_id")?,
        book_id: ru::req_uuid(row, "book_id")?,
        claim_reference: ru::req_str(row, "claim_reference")?,
        claim_ref_norm: ru::req_str(row, "claim_ref_norm")?,
        ref_serial: i32_req(row, "ref_serial")?,
        report_date: date_req(row, "report_date")?,
        received_channel: ru::req_str(row, "received_channel")?,
        currency: ru::req_str(row, "currency")?,
        card_party_id: ru::opt_uuid(row, "card_party_id")?,
        beneficiary_id: ru::opt_uuid(row, "beneficiary_id")?,
        beneficiary_revision: ru::opt_i64(row, "beneficiary_revision")?,
        memo: ru::opt_str(row, "memo")?,
        line_count: i32_req(row, "line_count")?,
        personal_total: dec_req(row, "personal_total")?,
        card_total: dec_req(row, "card_total")?,
        mileage_total: dec_req(row, "mileage_total")?,
        policy_set_name: ru::opt_str(row, "policy_set_name")?,
        policy_decision_id: ru::opt_uuid(row, "policy_decision_id")?,
        policy_outcome: ru::opt_str(row, "policy_outcome")?,
        policy_revision: ru::opt_str(row, "policy_revision")?,
        lifecycle: ClaimLifecycle::parse(&ru::req_str(row, "lifecycle")?)
            .ok_or_else(|| ExpenseError::dependency("claim_lifecycle_decode"))?,
        duplicate_state: DuplicateState::parse(&ru::req_str(row, "duplicate_state")?)
            .ok_or_else(|| ExpenseError::dependency("claim_dupstate_decode"))?,
        duplicate_work_item_id: ru::opt_uuid(row, "duplicate_work_item_id")?,
        duplicate_of_claim_id: ru::opt_uuid(row, "duplicate_of_claim_id")?,
        approval_id: ru::opt_uuid(row, "approval_id")?,
        planned_accounting_date: ru::opt_date(row, "planned_accounting_date")?,
        request_nonce: i64_req(row, "request_nonce")?,
        employee_header_id: ru::opt_uuid(row, "employee_header_id")?,
        card_header_id: ru::opt_uuid(row, "card_header_id")?,
        employee_document_number: ru::opt_str(row, "employee_document_number")?,
        card_document_number: ru::opt_str(row, "card_document_number")?,
        employee_journal_id: ru::opt_uuid(row, "employee_journal_id")?,
        card_journal_id: ru::opt_uuid(row, "card_journal_id")?,
        employee_open_item_id: ru::opt_uuid(row, "employee_open_item_id")?,
        card_open_item_id: ru::opt_uuid(row, "card_open_item_id")?,
        reimbursed_total: dec_req(row, "reimbursed_total")?,
        reimbursement_state: ReimbursementState::parse(&ru::req_str(row, "reimbursement_state")?)
            .ok_or_else(|| ExpenseError::dependency("claim_reimb_decode"))?,
        reimbursed_at: ru::ts(row, "reimbursed_at"),
        event_seq: i64_req(row, "event_seq")?,
        created_command_id: ru::req_uuid(row, "created_command_id")?,
        created_at: ru::ts(row, "created_at"),
        row_version: i64_req(row, "row_version")?,
    })
}

fn decode_purchase(row: &QueryResult) -> Result<PurchaseFacts, ExpenseError> {
    let itc_override = match ru::opt_str(row, "itc_outcome")? {
        Some(outcome) => Some(ItcOverrideSpec {
            outcome: ItcOverrideSpec::parse_outcome(&outcome)
                .ok_or_else(|| ExpenseError::dependency("line_itc_outcome_decode"))?,
            reason: ru::opt_str(row, "itc_reason")?,
        }),
        None => None,
    };
    Ok(PurchaseFacts {
        catalog_item_id: ru::opt_uuid(row, "catalog_item_id")?,
        hsn_sac: ru::opt_str(row, "hsn_sac")?,
        itc_override,
    })
}

fn decode_supplier_invoice(row: &QueryResult) -> Result<Option<SupplierInvoice>, ExpenseError> {
    let date = ru::opt_date(row, "supplier_invoice_date")?.map(|d| d.naive());
    Ok(match (ru::opt_str(row, "supplier_gstin")?, date) {
        (Some(gstin), Some(date)) => Some(SupplierInvoice {
            gstin,
            number: ru::req_str(row, "supplier_invoice_number")?,
            date,
        }),
        _ => None,
    })
}

fn decode_line(row: &QueryResult) -> Result<ClaimLine, ExpenseError> {
    Ok(ClaimLine {
        line_id: ru::req_uuid(row, "line_id")?,
        entity_id: ru::req_uuid(row, "entity_id")?,
        claim_id: ru::req_uuid(row, "claim_id")?,
        ordinal: i32_req(row, "ordinal")?,
        description: ru::req_str(row, "description")?,
        expense_date: date_req(row, "expense_date")?,
        category: ru::req_str(row, "category")?,
        paid_by: PaidBy::parse(&ru::req_str(row, "paid_by")?)
            .ok_or_else(|| ExpenseError::dependency("line_paidby_decode"))?,
        amount: dec_req(row, "amount")?,
        quantity: dec_opt(row, "quantity")?,
        rate_id: ru::opt_uuid(row, "rate_id")?,
        account_id: ru::opt_uuid(row, "account_id")?,
        tax_code: ru::opt_str(row, "tax_code")?,
        purchase: decode_purchase(row)?,
        supplier_invoice: decode_supplier_invoice(row)?,
        row_version: i64_req(row, "row_version")?,
    })
}

fn decode_receipt(row: &QueryResult) -> Result<ClaimReceipt, ExpenseError> {
    Ok(ClaimReceipt {
        receipt_id: ru::req_uuid(row, "receipt_id")?,
        entity_id: ru::req_uuid(row, "entity_id")?,
        claim_id: ru::req_uuid(row, "claim_id")?,
        line_id: ru::opt_uuid(row, "line_id")?,
        evidence_id: ru::opt_uuid(row, "evidence_id")?,
        media_object_id: ru::opt_uuid(row, "media_object_id")?,
        checksum_sha256: ru::opt_str(row, "checksum_sha256")?,
        receipt_number: ru::opt_str(row, "receipt_number")?,
        issued_date: ru::opt_date(row, "issued_date")?,
        amount: dec_opt(row, "amount")?,
        created_at: ru::ts(row, "created_at"),
    })
}

fn decode_profile(row: &QueryResult) -> Result<PolicyProfile, ExpenseError> {
    Ok(PolicyProfile {
        profile_id: ru::req_uuid(row, "profile_id")?,
        entity_id: ru::req_uuid(row, "entity_id")?,
        name: ru::req_str(row, "name")?,
        revision: i32_req(row, "revision")?,
        status: ProfileStatus::parse(&ru::req_str(row, "status")?)
            .ok_or_else(|| ExpenseError::dependency("profile_status_decode"))?,
        description: ru::opt_str(row, "description")?,
        activated_at: ru::ts(row, "activated_at"),
        created_command_id: ru::req_uuid(row, "created_command_id")?,
        created_at: ru::ts(row, "created_at"),
        row_version: i64_req(row, "row_version")?,
    })
}

fn decode_rate(row: &QueryResult) -> Result<PolicyRate, ExpenseError> {
    Ok(PolicyRate {
        rate_id: ru::req_uuid(row, "rate_id")?,
        entity_id: ru::req_uuid(row, "entity_id")?,
        profile_id: ru::req_uuid(row, "profile_id")?,
        rate_kind: RateKind::parse(&ru::req_str(row, "rate_kind")?)
            .ok_or_else(|| ExpenseError::dependency("rate_kind_decode"))?,
        category: ru::opt_str(row, "category")?,
        currency: ru::req_str(row, "currency")?,
        rate: dec_req(row, "rate")?,
        unit: ru::req_str(row, "unit")?,
        effective_from: date_req(row, "effective_from")?,
        effective_to: ru::opt_date(row, "effective_to")?,
        row_version: i64_req(row, "row_version")?,
    })
}

fn decode_clearing(row: &QueryResult) -> Result<CardClearing, ExpenseError> {
    Ok(CardClearing {
        clearing_id: ru::req_uuid(row, "clearing_id")?,
        entity_id: ru::req_uuid(row, "entity_id")?,
        claim_id: ru::req_uuid(row, "claim_id")?,
        card_party_id: ru::req_uuid(row, "card_party_id")?,
        card_header_id: ru::req_uuid(row, "card_header_id")?,
        card_open_item_id: ru::req_uuid(row, "card_open_item_id")?,
        card_journal_id: ru::req_uuid(row, "card_journal_id")?,
        amount: dec_req(row, "amount")?,
        currency: ru::req_str(row, "currency")?,
        state: ClearingState::parse(&ru::req_str(row, "state")?)
            .ok_or_else(|| ExpenseError::dependency("clearing_state_decode"))?,
        cleared_payment_id: ru::opt_uuid(row, "cleared_payment_id")?,
        cleared_command_id: ru::opt_uuid(row, "cleared_command_id")?,
        cleared_at: ru::ts(row, "cleared_at"),
        created_command_id: ru::req_uuid(row, "created_command_id")?,
        created_at: ru::ts(row, "created_at"),
        row_version: i64_req(row, "row_version")?,
    })
}

// ---------------------------------------------------------------------------
// Claims
// ---------------------------------------------------------------------------

pub async fn get_claim(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    claim_id: &Uuid,
) -> Result<Option<ExpenseClaim>, ExpenseError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "SELECT {CLAIM_COLUMNS} FROM expense_claims \
                 WHERE entity_id = $1::uuid AND claim_id = $2::uuid"
            ),
            vec![entity_id.to_string().into(), claim_id.to_string().into()],
        ))
        .await?;
    row.map(|r| decode_claim(&r)).transpose()
}

pub async fn get_claim_for_update(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    claim_id: &Uuid,
) -> Result<Option<ExpenseClaim>, ExpenseError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "SELECT {CLAIM_COLUMNS} FROM expense_claims \
                 WHERE entity_id = $1::uuid AND claim_id = $2::uuid FOR UPDATE"
            ),
            vec![entity_id.to_string().into(), claim_id.to_string().into()],
        ))
        .await?;
    row.map(|r| decode_claim(&r)).transpose()
}

/// The serial-0 claim in a (employee, ref_norm) group — the dedupe
/// anchor a new registration compares against.
pub async fn ref_anchor(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    employee_party_id: &Uuid,
    ref_norm: &str,
) -> Result<Option<ExpenseClaim>, ExpenseError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "SELECT {CLAIM_COLUMNS} FROM expense_claims \
                 WHERE entity_id = $1::uuid AND employee_party_id = $2::uuid \
                   AND claim_ref_norm = $3 AND ref_serial = 0"
            ),
            vec![
                entity_id.to_string().into(),
                employee_party_id.to_string().into(),
                ref_norm.into(),
            ],
        ))
        .await?;
    row.map(|r| decode_claim(&r)).transpose()
}

/// The next free ref_serial inside the (employee, ref_norm) group.
pub async fn next_ref_serial(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    employee_party_id: &Uuid,
    ref_norm: &str,
) -> Result<i32, ExpenseError> {
    let row = tx
        .query_one(ru::stmt(
            "SELECT (COALESCE(MAX(ref_serial), -1) + 1)::bigint AS v FROM expense_claims \
             WHERE entity_id = $1::uuid AND employee_party_id = $2::uuid \
               AND claim_ref_norm = $3",
            vec![
                entity_id.to_string().into(),
                employee_party_id.to_string().into(),
                ref_norm.into(),
            ],
        ))
        .await?;
    let row = row.ok_or_else(|| ExpenseError::dependency("ref_serial_missing"))?;
    let v: i64 = row
        .try_get::<Option<i64>>("", "v")
        .map_err(ExpenseError::storage)?
        .ok_or_else(|| ExpenseError::dependency("ref_serial_decode"))?;
    Ok(v as i32)
}

/// Fuzzy suspect check: a different claim for the same employee on the
/// same report date carrying the same total — near-duplicate intake.
pub async fn fuzzy_candidates(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    employee_party_id: &Uuid,
    report_date: &str,
    total: &Decimal,
    exclude_claim_id: &Uuid,
) -> Result<Vec<ExpenseClaim>, ExpenseError> {
    let rows = tx
        .query_all(ru::stmt(
            &format!(
                "SELECT {CLAIM_COLUMNS} FROM expense_claims \
                 WHERE entity_id = $1::uuid AND employee_party_id = $2::uuid \
                   AND report_date = $3::date \
                   AND (personal_total + card_total) = $4::numeric \
                   AND claim_id <> $5::uuid \
                   AND lifecycle NOT IN ('CANCELLED','DUPLICATE')"
            ),
            vec![
                entity_id.to_string().into(),
                employee_party_id.to_string().into(),
                report_date.into(),
                total.to_string().into(),
                exclude_claim_id.to_string().into(),
            ],
        ))
        .await?;
    rows.iter().map(decode_claim).collect()
}

#[allow(clippy::too_many_arguments)]
pub async fn insert_claim(
    tx: &DatabaseTransaction,
    claim: &ExpenseClaim,
) -> Result<Option<ExpenseClaim>, ExpenseError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "INSERT INTO expense_claims \
                 (claim_id, entity_id, employee_party_id, book_id, claim_reference, \
                  claim_ref_norm, ref_serial, report_date, received_channel, currency, \
                  card_party_id, beneficiary_id, beneficiary_revision, memo, line_count, \
                  personal_total, card_total, mileage_total, lifecycle, duplicate_state, \
                  duplicate_work_item_id, duplicate_of_claim_id, request_nonce, \
                  event_seq, created_command_id) \
                 VALUES ($1::uuid,$2::uuid,$3::uuid,$4::uuid,$5,$6,$7,$8::date,$9,$10, \
                         $11::uuid,$12::uuid,$13,$14,$15,$16::numeric,$17::numeric,$18::numeric, \
                         'DRAFT','NONE',NULL,$19::uuid,1,0,$20::uuid) \
                 ON CONFLICT (claim_id) DO NOTHING \
                 RETURNING {CLAIM_COLUMNS}"
            ),
            vec![
                claim.claim_id.to_string().into(),
                claim.entity_id.to_string().into(),
                claim.employee_party_id.to_string().into(),
                claim.book_id.to_string().into(),
                claim.claim_reference.clone().into(),
                claim.claim_ref_norm.clone().into(),
                claim.ref_serial.into(),
                claim.report_date.to_db_string().into(),
                claim.received_channel.clone().into(),
                claim.currency.clone().into(),
                claim.card_party_id.map(|v| v.to_string()).into(),
                claim.beneficiary_id.map(|v| v.to_string()).into(),
                claim.beneficiary_revision.into(),
                claim.memo.clone().into(),
                claim.line_count.into(),
                claim.personal_total.to_string().into(),
                claim.card_total.to_string().into(),
                claim.mileage_total.to_string().into(),
                claim.duplicate_of_claim_id.map(|v| v.to_string()).into(),
                claim.created_command_id.to_string().into(),
            ],
        ))
        .await?;
    row.map(|r| decode_claim(&r)).transpose()
}

pub async fn insert_line(tx: &DatabaseTransaction, line: &ClaimLine) -> Result<(), ExpenseError> {
    let stated = line.purchase.itc_override.as_ref();
    let invoice = line.supplier_invoice.as_ref();
    tx.execute(ru::stmt(
        "INSERT INTO expense_claim_lines \
         (line_id, entity_id, claim_id, ordinal, description, expense_date, \
          category, paid_by, amount, quantity, rate_id, account_id, tax_code, \
          catalog_item_id, hsn_sac, itc_outcome, itc_reason, \
          supplier_gstin, supplier_invoice_number, supplier_invoice_date) \
         VALUES ($1::uuid,$2::uuid,$3::uuid,$4,$5,$6::date,$7,$8,$9::numeric,$10::numeric, \
                 $11::uuid,$12::uuid,$13,$14::uuid,$15,$16,$17,$18,$19,$20::date) \
         ON CONFLICT (line_id) DO NOTHING",
        vec![
            line.line_id.to_string().into(),
            line.entity_id.to_string().into(),
            line.claim_id.to_string().into(),
            line.ordinal.into(),
            line.description.clone().into(),
            line.expense_date.to_db_string().into(),
            line.category.clone().into(),
            line.paid_by.as_str().into(),
            line.amount.to_string().into(),
            line.quantity.map(|q| q.to_string()).into(),
            line.rate_id.map(|v| v.to_string()).into(),
            line.account_id.map(|v| v.to_string()).into(),
            line.tax_code.clone().into(),
            line.purchase.catalog_item_id.map(|v| v.to_string()).into(),
            line.purchase.hsn_sac.clone().into(),
            stated.map(|o| outcome_token(o.outcome).to_string()).into(),
            stated
                .and_then(|o| stated_reason(o.reason.as_deref()))
                .into(),
            invoice.map(|i| i.gstin.clone()).into(),
            invoice.map(|i| i.number.clone()).into(),
            invoice.map(|i| i.date.to_string()).into(),
        ],
    ))
    .await?;
    Ok(())
}

pub async fn insert_receipt(
    tx: &DatabaseTransaction,
    receipt: &ClaimReceipt,
) -> Result<(), ExpenseError> {
    tx.execute(ru::stmt(
        "INSERT INTO expense_claim_receipts \
         (receipt_id, entity_id, claim_id, line_id, evidence_id, media_object_id, \
          checksum_sha256, receipt_number, issued_date, amount) \
         VALUES ($1::uuid,$2::uuid,$3::uuid,$4::uuid,$5::uuid,$6::uuid,$7,$8,$9::date,$10::numeric) \
         ON CONFLICT (receipt_id) DO NOTHING",
        vec![
            receipt.receipt_id.to_string().into(),
            receipt.entity_id.to_string().into(),
            receipt.claim_id.to_string().into(),
            receipt.line_id.map(|v| v.to_string()).into(),
            receipt.evidence_id.map(|v| v.to_string()).into(),
            receipt.media_object_id.map(|v| v.to_string()).into(),
            receipt.checksum_sha256.clone().into(),
            receipt.receipt_number.clone().into(),
            receipt
                .issued_date
                .as_ref()
                .map(|d| d.to_db_string())
                .into(),
            receipt.amount.map(|a| a.to_string()).into(),
        ],
    ))
    .await?;
    Ok(())
}

pub async fn list_lines(
    tx: &DatabaseTransaction,
    claim_id: &Uuid,
) -> Result<Vec<ClaimLine>, ExpenseError> {
    let rows = tx
        .query_all(ru::stmt(
            &format!(
                "SELECT {LINE_COLUMNS} FROM expense_claim_lines \
                 WHERE claim_id = $1::uuid ORDER BY ordinal"
            ),
            vec![claim_id.to_string().into()],
        ))
        .await?;
    rows.iter().map(decode_line).collect()
}

pub async fn list_receipts(
    tx: &DatabaseTransaction,
    claim_id: &Uuid,
) -> Result<Vec<ClaimReceipt>, ExpenseError> {
    let rows = tx
        .query_all(ru::stmt(
            &format!(
                "SELECT {RECEIPT_COLUMNS} FROM expense_claim_receipts \
                 WHERE claim_id = $1::uuid ORDER BY created_at, receipt_id"
            ),
            vec![claim_id.to_string().into()],
        ))
        .await?;
    rows.iter().map(decode_receipt).collect()
}

/// Cross-claim receipt duplicates: receipts on OTHER live claims sharing
/// this claim's checksum or receipt number. Returns (other_claim_id,
/// matched receipt_number, matched checksum) rows.
pub async fn receipt_duplicates(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    claim_id: &Uuid,
) -> Result<Vec<(Uuid, Option<String>, Option<String>)>, ExpenseError> {
    let rows = tx
        .query_all(ru::stmt(
            "SELECT DISTINCT r2.claim_id::text AS other_claim, \
                    r2.receipt_number AS matched_number, \
                    r2.checksum_sha256 AS matched_checksum \
             FROM expense_claim_receipts r1 \
             JOIN expense_claim_receipts r2 \
               ON r2.entity_id = r1.entity_id \
              AND r2.claim_id <> r1.claim_id \
              AND ( (r1.checksum_sha256 IS NOT NULL AND r2.checksum_sha256 = r1.checksum_sha256) \
                 OR (r1.receipt_number IS NOT NULL AND r2.receipt_number = r1.receipt_number) ) \
             JOIN expense_claims c2 ON c2.claim_id = r2.claim_id \
              AND c2.lifecycle NOT IN ('CANCELLED','DUPLICATE') \
             WHERE r1.entity_id = $1::uuid AND r1.claim_id = $2::uuid",
            vec![entity_id.to_string().into(), claim_id.to_string().into()],
        ))
        .await?;
    rows.iter()
        .map(|r| {
            Ok((
                ru::req_uuid(r, "other_claim")?,
                ru::opt_str(r, "matched_number")?,
                ru::opt_str(r, "matched_checksum")?,
            ))
        })
        .collect()
}

#[allow(clippy::too_many_arguments)]
pub async fn insert_claim_event(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    claim_id: &Uuid,
    seq: i64,
    kind: ClaimEventKind,
    detail: &serde_json::Value,
    command_id: &Uuid,
    event_id: &Uuid,
) -> Result<(), ExpenseError> {
    tx.execute(ru::stmt(
        "INSERT INTO expense_claim_events \
         (event_id, entity_id, claim_id, seq, kind, detail, command_id) \
         VALUES ($1::uuid,$2::uuid,$3::uuid,$4,$5,$6::jsonb,$7::uuid)",
        vec![
            event_id.to_string().into(),
            entity_id.to_string().into(),
            claim_id.to_string().into(),
            seq.into(),
            kind.as_str().into(),
            detail.to_string().into(),
            command_id.to_string().into(),
        ],
    ))
    .await?;
    Ok(())
}

/// The one mutable sweep on the claim aggregate — lifecycle moves,
/// policy stamps, approval stamps, submit/post stamps, duplicate axis,
/// reimbursement convergence. Every field writes under the
/// `row_version + 1` gate; the trigger enforces the edges.
#[allow(clippy::too_many_arguments)]
pub async fn update_claim(
    tx: &DatabaseTransaction,
    claim: &ExpenseClaim,
    lifecycle: ClaimLifecycle,
    duplicate_state: DuplicateState,
    duplicate_work_item_id: Option<Uuid>,
    duplicate_of_claim_id: Option<Uuid>,
    approval_id: Option<Uuid>,
    planned_accounting_date: Option<crate::finance::context::AccountingDate>,
    request_nonce: i64,
    policy_set_name: Option<String>,
    policy_decision_id: Option<Uuid>,
    policy_outcome: Option<String>,
    policy_revision: Option<String>,
    employee_header_id: Option<Uuid>,
    card_header_id: Option<Uuid>,
    employee_document_number: Option<String>,
    card_document_number: Option<String>,
    employee_journal_id: Option<Uuid>,
    card_journal_id: Option<Uuid>,
    employee_open_item_id: Option<Uuid>,
    card_open_item_id: Option<Uuid>,
    reimbursed_total: Decimal,
    reimbursement_state: ReimbursementState,
    reimbursed_at: Option<chrono::DateTime<chrono::Utc>>,
    event_seq: i64,
) -> Result<ExpenseClaim, ExpenseError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "UPDATE expense_claims SET \
                   lifecycle = $3, duplicate_state = $4, \
                   duplicate_work_item_id = $5::uuid, duplicate_of_claim_id = $6::uuid, \
                   approval_id = $7::uuid, planned_accounting_date = $8::date, \
                   request_nonce = $9, policy_set_name = $10, \
                   policy_decision_id = $11::uuid, policy_outcome = $12, \
                   policy_revision = $13, employee_header_id = $14::uuid, \
                   card_header_id = $15::uuid, employee_document_number = $16, \
                   card_document_number = $17, employee_journal_id = $18::uuid, \
                   card_journal_id = $19::uuid, employee_open_item_id = $20::uuid, \
                   card_open_item_id = $21::uuid, reimbursed_total = $22::numeric, \
                   reimbursement_state = $23, reimbursed_at = $24::timestamptz, \
                   event_seq = $25, row_version = row_version + 1 \
                 WHERE entity_id = $1::uuid AND claim_id = $2::uuid \
                   AND row_version = $26 \
                 RETURNING {CLAIM_COLUMNS}"
            ),
            vec![
                claim.entity_id.to_string().into(),
                claim.claim_id.to_string().into(),
                lifecycle.as_str().into(),
                duplicate_state.as_str().into(),
                duplicate_work_item_id.map(|v| v.to_string()).into(),
                duplicate_of_claim_id.map(|v| v.to_string()).into(),
                approval_id.map(|v| v.to_string()).into(),
                planned_accounting_date
                    .as_ref()
                    .map(|d| d.to_db_string())
                    .into(),
                request_nonce.into(),
                policy_set_name.into(),
                policy_decision_id.map(|v| v.to_string()).into(),
                policy_outcome.into(),
                policy_revision.into(),
                employee_header_id.map(|v| v.to_string()).into(),
                card_header_id.map(|v| v.to_string()).into(),
                employee_document_number.into(),
                card_document_number.into(),
                employee_journal_id.map(|v| v.to_string()).into(),
                card_journal_id.map(|v| v.to_string()).into(),
                employee_open_item_id.map(|v| v.to_string()).into(),
                card_open_item_id.map(|v| v.to_string()).into(),
                reimbursed_total.to_string().into(),
                reimbursement_state.as_str().into(),
                reimbursed_at.map(|t| t.to_rfc3339()).into(),
                event_seq.into(),
                claim.row_version.into(),
            ],
        ))
        .await?;
    let row =
        row.ok_or_else(|| ExpenseError::version_conflict("expense_claims", claim.claim_id))?;
    decode_claim(&row)
}

// ---------------------------------------------------------------------------
// Policy profiles + rates
// ---------------------------------------------------------------------------

pub async fn get_profile(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    profile_id: &Uuid,
) -> Result<Option<PolicyProfile>, ExpenseError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "SELECT {PROFILE_COLUMNS} FROM expense_policy_profiles \
                 WHERE entity_id = $1::uuid AND profile_id = $2::uuid"
            ),
            vec![entity_id.to_string().into(), profile_id.to_string().into()],
        ))
        .await?;
    row.map(|r| decode_profile(&r)).transpose()
}

pub async fn get_profile_for_update(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    profile_id: &Uuid,
) -> Result<Option<PolicyProfile>, ExpenseError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "SELECT {PROFILE_COLUMNS} FROM expense_policy_profiles \
                 WHERE entity_id = $1::uuid AND profile_id = $2::uuid FOR UPDATE"
            ),
            vec![entity_id.to_string().into(), profile_id.to_string().into()],
        ))
        .await?;
    row.map(|r| decode_profile(&r)).transpose()
}

/// The entity's single ACTIVE profile (activation retires the rest —
/// the partial unique index keeps this a single-row answer).
pub async fn active_profile(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
) -> Result<Option<PolicyProfile>, ExpenseError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "SELECT {PROFILE_COLUMNS} FROM expense_policy_profiles \
                 WHERE entity_id = $1::uuid AND status = 'ACTIVE' \
                 ORDER BY revision DESC LIMIT 1"
            ),
            vec![entity_id.to_string().into()],
        ))
        .await?;
    row.map(|r| decode_profile(&r)).transpose()
}

/// Next revision for a profile name (1 when the name is new).
pub async fn next_profile_revision(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    name: &str,
) -> Result<i32, ExpenseError> {
    let row = tx
        .query_one(ru::stmt(
            "SELECT (COALESCE(MAX(revision), 0) + 1)::bigint AS v FROM expense_policy_profiles \
             WHERE entity_id = $1::uuid AND name = $2",
            vec![entity_id.to_string().into(), name.into()],
        ))
        .await?;
    let row = row.ok_or_else(|| ExpenseError::dependency("profile_revision_missing"))?;
    let v: i64 = row
        .try_get::<Option<i64>>("", "v")
        .map_err(ExpenseError::storage)?
        .ok_or_else(|| ExpenseError::dependency("profile_revision_decode"))?;
    Ok(v as i32)
}

pub async fn insert_profile(
    tx: &DatabaseTransaction,
    profile: &PolicyProfile,
) -> Result<PolicyProfile, ExpenseError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "INSERT INTO expense_policy_profiles \
                 (profile_id, entity_id, name, revision, status, description, \
                  activated_at, created_command_id) \
                 VALUES ($1::uuid,$2::uuid,$3,$4,$5,$6,$7::timestamptz,$8::uuid) \
                 RETURNING {PROFILE_COLUMNS}"
            ),
            vec![
                profile.profile_id.to_string().into(),
                profile.entity_id.to_string().into(),
                profile.name.clone().into(),
                profile.revision.into(),
                profile.status.as_str().into(),
                profile.description.clone().into(),
                profile.activated_at.map(|t| t.to_rfc3339()).into(),
                profile.created_command_id.to_string().into(),
            ],
        ))
        .await?;
    let row = row.ok_or_else(|| ExpenseError::dependency("profile_after_insert"))?;
    decode_profile(&row)
}

/// Retire every ACTIVE profile of the entity except `keep` — activation
/// is a single-config invariant (rate resolution is unambiguous).
pub async fn retire_other_profiles(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    keep: &Uuid,
) -> Result<(), ExpenseError> {
    tx.execute(ru::stmt(
        "UPDATE expense_policy_profiles SET status = 'RETIRED', \
            row_version = row_version + 1 \
         WHERE entity_id = $1::uuid AND status = 'ACTIVE' AND profile_id <> $2::uuid",
        vec![entity_id.to_string().into(), keep.to_string().into()],
    ))
    .await?;
    Ok(())
}

pub async fn activate_profile(
    tx: &DatabaseTransaction,
    profile: &PolicyProfile,
) -> Result<PolicyProfile, ExpenseError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "UPDATE expense_policy_profiles SET status = 'ACTIVE', \
                    activated_at = NOW(), row_version = row_version + 1 \
                 WHERE entity_id = $1::uuid AND profile_id = $2::uuid \
                   AND status = 'DRAFT' AND row_version = $3 \
                 RETURNING {PROFILE_COLUMNS}"
            ),
            vec![
                profile.entity_id.to_string().into(),
                profile.profile_id.to_string().into(),
                profile.row_version.into(),
            ],
        ))
        .await?;
    let row = row.ok_or_else(|| ExpenseError::forbidden("profile_not_activatable"))?;
    decode_profile(&row)
}

pub async fn insert_rate(tx: &DatabaseTransaction, rate: &PolicyRate) -> Result<(), ExpenseError> {
    tx.execute(ru::stmt(
        "INSERT INTO expense_policy_rates \
         (rate_id, entity_id, profile_id, rate_kind, category, currency, rate, \
          unit, effective_from, effective_to) \
         VALUES ($1::uuid,$2::uuid,$3::uuid,$4,$5,$6,$7::numeric,$8,$9::date,$10::date) \
         ON CONFLICT (rate_id) DO NOTHING",
        vec![
            rate.rate_id.to_string().into(),
            rate.entity_id.to_string().into(),
            rate.profile_id.to_string().into(),
            rate.rate_kind.as_str().into(),
            rate.category.clone().into(),
            rate.currency.clone().into(),
            rate.rate.to_string().into(),
            rate.unit.clone().into(),
            rate.effective_from.to_db_string().into(),
            rate.effective_to.map(|d| d.to_db_string()).into(),
        ],
    ))
    .await?;
    Ok(())
}

pub async fn list_rates(
    tx: &DatabaseTransaction,
    profile_id: &Uuid,
) -> Result<Vec<PolicyRate>, ExpenseError> {
    let rows = tx
        .query_all(ru::stmt(
            &format!(
                "SELECT {RATE_COLUMNS} FROM expense_policy_rates \
                 WHERE profile_id = $1::uuid ORDER BY rate_kind, category, effective_from"
            ),
            vec![profile_id.to_string().into()],
        ))
        .await?;
    rows.iter().map(decode_rate).collect()
}

/// Resolve the rate covering `on_date`: category-specific rows win over
/// the catch-all; ties break on the latest `effective_from`.
pub async fn resolve_rate(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    profile_id: &Uuid,
    rate_kind: RateKind,
    category: Option<&str>,
    on_date: &crate::finance::context::AccountingDate,
) -> Result<Option<PolicyRate>, ExpenseError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "SELECT {RATE_COLUMNS} FROM expense_policy_rates \
                 WHERE entity_id = $1::uuid AND profile_id = $2::uuid \
                   AND rate_kind = $3 \
                   AND (category IS NULL OR category = $4) \
                   AND effective_from <= $5::date \
                   AND (effective_to IS NULL OR effective_to > $5::date) \
                 ORDER BY (category IS NOT NULL) DESC, effective_from DESC, rate_id \
                 LIMIT 1"
            ),
            vec![
                entity_id.to_string().into(),
                profile_id.to_string().into(),
                rate_kind.as_str().into(),
                category.map(str::to_string).into(),
                on_date.to_db_string().into(),
            ],
        ))
        .await?;
    row.map(|r| decode_rate(&r)).transpose()
}

// ---------------------------------------------------------------------------
// Card clearings
// ---------------------------------------------------------------------------

pub async fn get_clearing(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    clearing_id: &Uuid,
) -> Result<Option<CardClearing>, ExpenseError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "SELECT {CLEARING_COLUMNS} FROM expense_card_clearings \
                 WHERE entity_id = $1::uuid AND clearing_id = $2::uuid"
            ),
            vec![entity_id.to_string().into(), clearing_id.to_string().into()],
        ))
        .await?;
    row.map(|r| decode_clearing(&r)).transpose()
}

pub async fn get_clearing_for_update(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    clearing_id: &Uuid,
) -> Result<Option<CardClearing>, ExpenseError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "SELECT {CLEARING_COLUMNS} FROM expense_card_clearings \
                 WHERE entity_id = $1::uuid AND clearing_id = $2::uuid FOR UPDATE"
            ),
            vec![entity_id.to_string().into(), clearing_id.to_string().into()],
        ))
        .await?;
    row.map(|r| decode_clearing(&r)).transpose()
}

pub async fn clearing_for_claim(
    tx: &DatabaseTransaction,
    claim_id: &Uuid,
) -> Result<Option<CardClearing>, ExpenseError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "SELECT {CLEARING_COLUMNS} FROM expense_card_clearings \
                 WHERE claim_id = $1::uuid"
            ),
            vec![claim_id.to_string().into()],
        ))
        .await?;
    row.map(|r| decode_clearing(&r)).transpose()
}

pub async fn insert_clearing(
    tx: &DatabaseTransaction,
    clearing: &CardClearing,
) -> Result<CardClearing, ExpenseError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "INSERT INTO expense_card_clearings \
                 (clearing_id, entity_id, claim_id, card_party_id, card_header_id, \
                  card_open_item_id, card_journal_id, amount, currency, state, \
                  created_command_id) \
                 VALUES ($1::uuid,$2::uuid,$3::uuid,$4::uuid,$5::uuid,$6::uuid,$7::uuid, \
                         $8::numeric,$9,'OUTSTANDING',$10::uuid) \
                 ON CONFLICT (clearing_id) DO NOTHING \
                 RETURNING {CLEARING_COLUMNS}"
            ),
            vec![
                clearing.clearing_id.to_string().into(),
                clearing.entity_id.to_string().into(),
                clearing.claim_id.to_string().into(),
                clearing.card_party_id.to_string().into(),
                clearing.card_header_id.to_string().into(),
                clearing.card_open_item_id.to_string().into(),
                clearing.card_journal_id.to_string().into(),
                clearing.amount.to_string().into(),
                clearing.currency.clone().into(),
                clearing.created_command_id.to_string().into(),
            ],
        ))
        .await?;
    match row {
        Some(r) => decode_clearing(&r),
        None => get_clearing_for_update(tx, &clearing.entity_id, &clearing.clearing_id)
            .await?
            .ok_or_else(|| ExpenseError::dependency("clearing_after_insert")),
    }
}

#[allow(clippy::too_many_arguments)]
pub async fn update_clearing(
    tx: &DatabaseTransaction,
    clearing: &CardClearing,
    state: ClearingState,
    cleared_payment_id: Option<Uuid>,
    cleared_command_id: Option<Uuid>,
    cleared_at: Option<chrono::DateTime<chrono::Utc>>,
) -> Result<CardClearing, ExpenseError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "UPDATE expense_card_clearings SET state = $3, \
                   cleared_payment_id = $4::uuid, cleared_command_id = $5::uuid, \
                   cleared_at = $6::timestamptz, row_version = row_version + 1 \
                 WHERE entity_id = $1::uuid AND clearing_id = $2::uuid \
                   AND row_version = $7 \
                 RETURNING {CLEARING_COLUMNS}"
            ),
            vec![
                clearing.entity_id.to_string().into(),
                clearing.clearing_id.to_string().into(),
                state.as_str().into(),
                cleared_payment_id.map(|v| v.to_string()).into(),
                cleared_command_id.map(|v| v.to_string()).into(),
                cleared_at.map(|t| t.to_rfc3339()).into(),
                clearing.row_version.into(),
            ],
        ))
        .await?;
    let row = row.ok_or_else(|| {
        ExpenseError::version_conflict("expense_card_clearings", clearing.clearing_id)
    })?;
    decode_clearing(&row)
}
