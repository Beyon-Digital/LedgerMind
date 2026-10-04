//! `procurement.match.tie_out` — the match-ledger reconciliation the
//! C08 control tie-out consumes: the receipt-side inventory accrual
//! (posted goods receipts at commitment basis, net of posted returns)
//! against the billed relief the AP side produced (consumption value
//! at bill basis). GL GRNI should equal `accrued − billed`; the
//! unbilled remainder is the procurement accrual the payable has not
//! yet relieved.

use sea_orm::DatabaseTransaction;
use uuid::Uuid;

use super::super::error::ProcurementError;
use super::rows;
use super::types::MatchTieOut;

/// Compute the tie-out for a book's GRNI control account. Money is
/// carried as `NUMERIC(28,4)` end-to-end — equality is exact, never
/// epsilon-compared.
pub async fn tie_out(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    book_id: &Uuid,
    grni_account_number: &str,
) -> Result<MatchTieOut, ProcurementError> {
    let accrued = rows::accrued_receipt_value(tx, entity_id, book_id).await?;
    let (billed_po_basis, billed_bill_basis) =
        rows::billed_basis_sums(tx, entity_id, book_id).await?;
    let gl = rows::gl_balance(tx, book_id, grni_account_number).await?;
    let unbilled = accrued - billed_po_basis;
    let expected = accrued - billed_bill_basis;
    Ok(MatchTieOut {
        book_id: *book_id,
        accrued_receipt_value: accrued,
        billed_po_basis,
        billed_bill_basis,
        unbilled_accrual: unbilled,
        expected_grni_balance: expected,
        gl_grni_balance: gl,
        agrees: gl == expected,
    })
}
