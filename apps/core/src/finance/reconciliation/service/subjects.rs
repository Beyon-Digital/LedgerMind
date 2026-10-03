//! Subject adapters — the bridge from locked rows to the K02 engine's
//! `ReconciliationSubject` (handoff §12.2). Sign convention: the ledger
//! side's residual/amount use debit-negative / credit-positive against
//! the bank line's direction flag (bank lines store absolute amounts +
//! `direction`; the engine reasons over signed residuals).
//!
//! Lock order is canonical: every commit walks `SubjectRef::canonical()`
//! order, which is the repo's stable lock-order convention
//! (contracts/v1/lock-order-and-transactions.md — sorted unique row keys).

use std::collections::BTreeSet;

use rust_decimal::Decimal;
use sea_orm::DatabaseTransaction;
use uuid::Uuid;

use super::error::ReconError;
use super::rows;
use super::types::*;
use crate::finance::context::{AccountingDate, CurrencyCode, Money};
use crate::finance::reconciliation::engine::types::{
    ReconciliationSubject, SubjectKind, SubjectRef,
};

/// The engine subject ref for a bank statement line.
pub fn bank_line_ref(bank_line_id: Uuid) -> SubjectRef {
    // A uuid can never violate the ref constraints (≤128 chars, no
    // whitespace) — construction is total.
    SubjectRef::new(SubjectKind::BankStatementLine, bank_line_id.to_string())
        .expect("bank_line_ref")
}

/// Subject ref for an AR open item — the `ar:` prefix disambiguates from
/// the AP side inside the shared `open_item` kind.
pub fn ar_item_ref(open_item_id: Uuid) -> SubjectRef {
    SubjectRef::new(SubjectKind::OpenItem, format!("ar:{open_item_id}"))
        .expect("ar_item_ref")
}

/// Subject ref for an AP open item.
pub fn ap_item_ref(open_item_id: Uuid) -> SubjectRef {
    SubjectRef::new(SubjectKind::OpenItem, format!("ap:{open_item_id}"))
        .expect("ap_item_ref")
}

/// Subject ref for a posted payment record — the link-match right side.
pub fn payment_ref(payment_id: Uuid) -> SubjectRef {
    SubjectRef::new(
        SubjectKind::Other(PAYMENT_RECORD_TOKEN.to_string()),
        payment_id.to_string(),
    )
    .expect("payment_ref")
}

/// Parse the `open_item` id's side prefix back out.
fn open_item_side(id: &str) -> Option<(bool, Uuid)> {
    if let Some(raw) = id.strip_prefix("ar:") {
        raw.parse().ok().map(|u| (true, u))
    } else if let Some(raw) = id.strip_prefix("ap:") {
        raw.parse().ok().map(|u| (false, u))
    } else {
        None
    }
}

/// The canonical ordering of a set of refs (deduped).
pub fn canonical_order(refs: &[SubjectRef]) -> Vec<SubjectRef> {
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut out = Vec::new();
    for r in refs {
        if seen.insert(r.canonical()) {
            out.push(r.clone());
        }
    }
    out.sort_by_key(|r| r.canonical());
    out
}

fn money(amount: Decimal, currency: &str) -> Result<Money, ReconError> {
    let cur = CurrencyCode::parse(currency)?;
    Money::new(amount, cur).map_err(ReconError::from)
}

/// Bank line → subject. `direction` carries the sign; the QUEUED line's
/// full amount is its residual (nothing booked against it yet).
pub fn subject_for_bank_line(row: &BankLineRow) -> Result<ReconciliationSubject, ReconError> {
    let signed = if row.direction == "DEBIT" {
        -row.amount
    } else {
        row.amount
    };
    let amount = money(signed, &row.currency)?;
    let residual = money(signed, &row.currency)?;
    let mut party = Vec::new();
    if let Some(p) = &row.payee {
        party.push(p.clone());
    }
    if let Some(d) = &row.description {
        party.push(d.clone());
    }
    let mut reference = Vec::new();
    if let Some(r) = &row.reference {
        reference.push(r.clone());
    }
    if let Some(r) = &row.provider_ref {
        reference.push(r.clone());
    }
    ReconciliationSubject::new(
        bank_line_ref(row.bank_line_id),
        amount,
        residual,
        AccountingDate::from_naive(row.booking_date),
        row.value_date.map(AccountingDate::from_naive),
        party,
        reference,
        row.row_version,
    )
    .map_err(ReconError::from)
}

/// Open item → subject. AR items are positive residuals (money owed to
/// the entity); AP items negative (money owed out).
pub fn subject_for_open_item(row: &OpenItemRow) -> Result<ReconciliationSubject, ReconError> {
    let (amount_v, residual_v) = if row.ar_side {
        (row.original_amount, row.open_amount)
    } else {
        (-row.original_amount, -row.open_amount)
    };
    let amount = money(amount_v, &row.currency)?;
    let residual = money(residual_v, &row.currency)?;
    ReconciliationSubject::new(
        if row.ar_side {
            ar_item_ref(row.open_item_id)
        } else {
            ap_item_ref(row.open_item_id)
        },
        amount,
        residual,
        AccountingDate::from_naive(row.posted_date),
        Some(AccountingDate::from_naive(row.due_date)),
        vec![row.party_id.to_string()],
        vec![row.document_number.clone()],
        row.row_version,
    )
    .map_err(ReconError::from)
}

/// Payment record → subject. The linkable residual is the payment's full
/// amount — a link binds the payment's bank-side fact, which is whole
/// (partial allocations are orthogonal; the committed-link unique index
/// prevents any second binding). IN is positive, OUT negative.
pub fn subject_for_payment(row: &PaymentRow) -> Result<ReconciliationSubject, ReconError> {
    let signed = if row.direction == "OUT" {
        -row.amount
    } else {
        row.amount
    };
    let amount = money(signed, &row.currency)?;
    let residual = money(signed, &row.currency)?;
    ReconciliationSubject::new(
        payment_ref(row.payment_id),
        amount,
        residual,
        AccountingDate::from_naive(row.accounting_date),
        Some(AccountingDate::from_naive(row.accounting_date)),
        vec![row.party_id.to_string()],
        vec![row.payment_id.to_string()],
        row.row_version,
    )
    .map_err(ReconError::from)
}

/// A locked subject row — which table the ref resolves to plus the
/// decoded row the commit path consumes.
#[derive(Debug, Clone)]
pub enum LockedSubject {
    BankLine(BankLineRow),
    OpenItem(OpenItemRow),
    Payment(PaymentRow),
}

impl LockedSubject {
    /// The engine view of this locked row.
    pub fn subject(&self) -> Result<ReconciliationSubject, ReconError> {
        match self {
            LockedSubject::BankLine(r) => subject_for_bank_line(r),
            LockedSubject::OpenItem(r) => subject_for_open_item(r),
            LockedSubject::Payment(r) => subject_for_payment(r),
        }
    }

    /// The canonical ref string.
    pub fn canonical(&self) -> String {
        match self {
            LockedSubject::BankLine(r) => bank_line_ref(r.bank_line_id).canonical(),
            LockedSubject::OpenItem(r) => {
                if r.ar_side {
                    ar_item_ref(r.open_item_id)
                } else {
                    ap_item_ref(r.open_item_id)
                }
                .canonical()
            }
            LockedSubject::Payment(r) => payment_ref(r.payment_id).canonical(),
        }
    }
}

/// Lock every referenced subject row FOR UPDATE in canonical order and
/// return them keyed by canonical ref. Missing rows are
/// RESOURCE_NOT_FOUND — a proposal's member disappearing is a
/// construction failure, not a silent skip.
pub async fn lock_subjects(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    refs: &[SubjectRef],
) -> Result<Vec<LockedSubject>, ReconError> {
    let ordered = canonical_order(refs);
    let mut out = Vec::with_capacity(ordered.len());
    for r in ordered {
        match r.kind() {
            SubjectKind::BankStatementLine => {
                let id: Uuid = r
                    .id()
                    .parse()
                    .map_err(|_| ReconError::forbidden("subject_ref:malformed_bank_line_id"))?;
                let row = rows::fetch_bank_line(tx, entity_id, id, true)
                    .await?
                    .ok_or_else(|| ReconError::not_found("bank_statement_lines", id))?;
                out.push(LockedSubject::BankLine(row));
            }
            SubjectKind::OpenItem => {
                let (ar_side, id) = open_item_side(r.id())
                    .ok_or_else(|| ReconError::forbidden("subject_ref:malformed_open_item_id"))?;
                let row = rows::lock_open_item(tx, entity_id, ar_side, id)
                    .await?
                    .ok_or_else(|| ReconError::not_found("open_item", id))?;
                out.push(LockedSubject::OpenItem(row));
            }
            SubjectKind::Other(token) if token == PAYMENT_RECORD_TOKEN => {
                let id: Uuid = r
                    .id()
                    .parse()
                    .map_err(|_| ReconError::forbidden("subject_ref:malformed_payment_id"))?;
                let row = rows::lock_payment(tx, entity_id, id)
                    .await?
                    .ok_or_else(|| ReconError::not_found("payment_records", id))?;
                out.push(LockedSubject::Payment(row));
            }
            SubjectKind::BookJournalLine => {
                return Err(ReconError::feature_unavailable("subject:book.journal_line"));
            }
            SubjectKind::Other(t) => {
                return Err(ReconError::feature_unavailable(&format!("subject:other.{t}")));
            }
        }
    }
    Ok(out)
}
