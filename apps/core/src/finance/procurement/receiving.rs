//! `procurement.receipt.receive` — record a receipt and move its goods in
//! one unit of work.
//!
//! The receipt is recorded first (`receipts::record`). A receipt that waits
//! for a tolerance decision, repeats one already recorded, or collides with
//! another document under the same reference writes no stock and no journal.
//! A posted receipt puts every stock line into the chosen warehouse at the
//! purchase-order value (DR inventory / CR GRNI) and accrues every other line
//! to its purchase-order line's account (DR line account / CR GRNI). A posted
//! return takes stock out and relieves GRNI, or reverses the accrual.
//!
//! A stock line is a GOODS line whose purchase-order line's catalog item links
//! a stock item. Everything else, free text, non-stock goods and services, is
//! an accrual line. Any refusal rolls back the receipt record with it, so the
//! receipt, its stock movements and its journals all exist or none do.

use std::collections::HashMap;

use uuid::Uuid;

use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::uow::Invocation;
use crate::finance::commercial::master_data::account_roles;
use crate::finance::commercial::master_data::types::AccountRole;
use crate::finance::inventory::rows as inv_rows;

use super::error::ProcurementError;
use super::matching::stock;
use super::matching::types::{StockReceiveLineSpec, StockReceiveSpec, StockReturnSpec};
use super::receipts::{self, RecordOutcome};
use super::rows;
use super::types::*;

/// What `procurement.receipt.receive` did.
pub struct ReceiveGoodsOutcome {
    pub record: RecordOutcome,
    /// `true` when this command moved the receipt's goods: stock in or out,
    /// and the accrual or its reversal. `false` for a receipt waiting for a
    /// tolerance decision, a repeat, or a conflict.
    pub processed: bool,
    /// The stock movements written (or already present for these lines).
    pub movements: Vec<Uuid>,
    /// Every journal this command posted, as (id, number).
    pub journals: Vec<(Uuid, String)>,
}

async fn account_number_for_role(
    tx: &sea_orm::DatabaseTransaction,
    book_id: Uuid,
    role: AccountRole,
) -> Result<Option<String>, ProcurementError> {
    let Some(account_id) = account_roles::resolve_account(tx, book_id, role, None).await? else {
        return Ok(None);
    };
    inv_rows::account_number_of(tx, &account_id)
        .await
        .map_err(|e| ProcurementError::dependency(format!("inventory:{}", e.reason())))
}

/// `procurement.receipt.receive` domain work.
pub async fn receive_goods(
    tx: &sea_orm::DatabaseTransaction,
    inv: &Invocation,
    spec: &ReceiptReceiveSpec,
) -> Result<ReceiveGoodsOutcome, ProcurementError> {
    let ctx: &ResolvedExecutionContext = &inv.context;
    let entity_id = ctx.entity_id();
    // The book must be this entity's; another entity's is the same refusal as
    // an unknown one.
    match crate::finance::context::books::get_book(tx, spec.book_id).await? {
        Some(book) if book.entity_id == entity_id => {}
        _ => return Err(ProcurementError::not_found("books", spec.book_id)),
    }

    let record = receipts::record(tx, ctx, inv, &spec.record).await?;
    let unprocessed = |record: RecordOutcome| ReceiveGoodsOutcome {
        record,
        processed: false,
        movements: Vec::new(),
        journals: Vec::new(),
    };
    let receipt = match &record.receipt {
        Some(r) if !record.deduplicated && r.lifecycle == ReceiptLifecycle::Posted => r.clone(),
        _ => return Ok(unprocessed(record)),
    };

    let grni = match &spec.grni_account_number {
        Some(number) => number.clone(),
        None => account_number_for_role(tx, spec.book_id, AccountRole::Grni)
            .await?
            .ok_or_else(|| ProcurementError::forbidden("grni_role_unmapped"))?,
    };
    let accounting_date = spec.record.doc_date;

    match receipt.doc_kind {
        ReceiptDocKind::Receipt => {
            let po_lines: HashMap<Uuid, PoLine> = rows::list_po_lines(tx, &receipt.po_id)
                .await?
                .into_iter()
                .map(|l| (l.po_line_id, l))
                .collect();
            let catalog_ids: Vec<Uuid> = po_lines
                .values()
                .filter_map(|p| p.catalog_item_id)
                .collect();
            let links = rows::catalog_stock_items(tx, &entity_id, &catalog_ids).await?;
            let mut lines = Vec::new();
            let mut accrue_only = Vec::new();
            for l in &record.lines {
                let po_line = po_lines
                    .get(&l.po_line_id)
                    .ok_or_else(|| ProcurementError::not_found("proc_po_lines", l.po_line_id))?;
                let item = match po_line.line_kind {
                    LineKind::Goods => po_line.catalog_item_id.and_then(|c| links.get(&c)),
                    LineKind::Service => None,
                };
                match item {
                    Some(item_id) => lines.push(StockReceiveLineSpec {
                        receipt_line_id: l.receipt_line_id,
                        item_id: *item_id,
                        location_id: spec.location_id,
                        uom: po_line.uom_code.clone(),
                        unit_cost: None,
                    }),
                    None => accrue_only.push(l.receipt_line_id),
                }
            }
            let out = stock::receive_and_accrue(
                tx,
                ctx,
                inv,
                &StockReceiveSpec {
                    receipt_id: receipt.receipt_id,
                    warehouse_id: spec.warehouse_id,
                    book_id: spec.book_id,
                    accounting_date,
                    offset_account_number: grni,
                    lines,
                    accrue_only,
                },
            )
            .await?;
            Ok(ReceiveGoodsOutcome {
                record,
                processed: true,
                movements: out.movements,
                journals: out.accrual_journal.into_iter().collect(),
            })
        }
        ReceiptDocKind::Return => {
            let stock_adjustment = match &spec.stock_adjustment_account_number {
                Some(number) => Some(number.clone()),
                None => {
                    account_number_for_role(tx, spec.book_id, AccountRole::StockAdjustment).await?
                }
            };
            let out = stock::return_goods(
                tx,
                ctx,
                inv,
                &StockReturnSpec {
                    receipt_id: receipt.receipt_id,
                    warehouse_id: spec.warehouse_id,
                    location_id: spec.location_id,
                    book_id: spec.book_id,
                    accounting_date,
                    grni_account_number: grni,
                    stock_adjustment_account_number: stock_adjustment,
                },
            )
            .await?;
            let mut journals = out.journals;
            journals.extend(out.reversal_journal);
            Ok(ReceiveGoodsOutcome {
                record,
                processed: true,
                movements: out.movements,
                journals,
            })
        }
    }
}
