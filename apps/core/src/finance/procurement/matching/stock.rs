//! The procurement→inventory adapter: `match.receive` folds a POSTED
//! goods receipt's lines into stock, bound to a `PURCHASE_RECEIPT`
//! source document (`external_ref = "proc-receipt:{receipt_id}"`) —
//! DR inventory / CR the caller's offset account (GRNI). The binding
//! is what makes the fold idempotent across commands: the source doc
//! dedupes on the external ref and each movement is named by the
//! deterministic source line id, so a second receive command for the
//! same receipt converges to zero new movements.

use sea_orm::DatabaseTransaction;
use uuid::Uuid;

use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::uow::Invocation;
use crate::finance::inventory::{
    digest as inv_digest, master, movements, stock, types as inv_types,
};

use super::super::error::ProcurementError;
use super::super::types::{ReceiptDocKind, ReceiptLifecycle};
use super::types::*;
use super::{digest, rows};

fn inv_err(e: crate::finance::inventory::error::InventoryError) -> ProcurementError {
    ProcurementError::new(
        e.code(),
        format!("inventory:{}", e.reason()),
        e.next_action(),
    )
}

/// The stock-fold outcome.
pub struct StockReceiveOutcome {
    pub receipt_id: Uuid,
    pub source_document_id: Uuid,
    /// The movement ids folded this command (empty on a converged
    /// re-drive).
    pub movements: Vec<Uuid>,
    /// Source line ids each binding resolved to (movement or skip).
    pub bound_lines: Vec<(Uuid, Uuid)>,
}

/// `match.receive` domain work. Caller holds the receipt `FOR UPDATE`.
pub async fn receive(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &StockReceiveSpec,
) -> Result<StockReceiveOutcome, ProcurementError> {
    let entity_id = ctx.entity_id();
    if spec.lines.is_empty() {
        return Err(ProcurementError::forbidden("lines_required"));
    }
    let receipt = rows::get_receipt_for_update(tx, &entity_id, &spec.receipt_id)
        .await?
        .ok_or_else(|| ProcurementError::not_found("proc_receipts", spec.receipt_id))?;
    if receipt.lifecycle != ReceiptLifecycle::Posted {
        return Err(ProcurementError::forbidden(format!(
            "receipt_not_posted:{}",
            receipt.receipt_id
        )));
    }
    if receipt.doc_kind != ReceiptDocKind::Receipt {
        return Err(ProcurementError::forbidden(format!(
            "receipt_not_stockable:{}",
            receipt.doc_kind.as_str()
        )));
    }

    // The bindings must cover every GOODS_RECEIPT line exactly once —
    // coverage keeps "partially stocked" receipts from silently
    // lingering (returns carry their own flow).
    let receipt_lines = rows::list_receipt_lines(tx, &entity_id, &spec.receipt_id).await?;
    let goods: Vec<&ReceiptLineView> = receipt_lines
        .iter()
        .filter(|l| matches!(l.kind, super::super::types::ReceiptLineKind::GoodsReceipt))
        .collect();
    let mut bindings: std::collections::BTreeMap<Uuid, &StockReceiveLineSpec> =
        std::collections::BTreeMap::new();
    for s in &spec.lines {
        if bindings.insert(s.receipt_line_id, s).is_some() {
            return Err(ProcurementError::forbidden(format!(
                "receipt_line_duplicated:{}",
                s.receipt_line_id
            )));
        }
    }
    for g in &goods {
        if !bindings.contains_key(&g.receipt_line_id) {
            return Err(ProcurementError::forbidden(format!(
                "receipt_line_unbound:{}",
                g.receipt_line_id
            )));
        }
    }
    for id in bindings.keys() {
        if !receipt_lines.iter().any(|l| l.receipt_line_id == *id) {
            return Err(ProcurementError::forbidden(format!(
                "receipt_line_foreign:{id}"
            )));
        }
    }

    // P07 ordering inside inventory: the profile lock precedes every
    // balance lock `movements::receipt` takes.
    stock::lock_profile_for_posting(tx, &entity_id)
        .await
        .map_err(inv_err)?;

    // The source document folds once per procurement receipt —
    // register_source_document dedupes on (entity, kind, ref).
    let po = rows::get_receipt_po_party(tx, &entity_id, &receipt.po_id).await?;
    let reg = master::register_source_document(
        tx,
        ctx,
        inv,
        &inv_types::SourceDocumentRegisterSpec {
            kind: inv_types::SourceDocumentKind::PurchaseReceipt,
            external_ref: Some(digest::receipt_source_ref(&spec.receipt_id)),
            party_id: Some(po),
            header_id: None,
            lines: goods
                .iter()
                .map(|g| {
                    let b = bindings.get(&g.receipt_line_id).expect("coverage checked");
                    inv_types::SourceDocumentLineSpec {
                        item_id: b.item_id,
                        qty: g.quantity,
                        uom: b.uom.clone(),
                        unit_cost: b.unit_cost.or(Some(g.unit_price)),
                    }
                })
                .collect(),
        },
    )
    .await
    .map_err(inv_err)?;
    let source_document_id = reg.row.source_document_id;

    // Fold each goods line — sorted by the deterministic source-line id
    // keeps the balance-lock order stable across replays.
    let mut movements_ids = Vec::new();
    let mut bound = Vec::new();
    for (ordinal, g) in goods.iter().enumerate() {
        let b = bindings.get(&g.receipt_line_id).expect("coverage checked");
        let ordinal =
            i32::try_from(ordinal + 1).map_err(|_| ProcurementError::dependency("ordinal"))?;
        let source_line_id = inv_digest::source_line_identity(&source_document_id, ordinal);
        if let Some(existing) =
            rows::movement_for_source_line(tx, &entity_id, &source_line_id).await?
        {
            bound.push((g.receipt_line_id, source_line_id));
            movements_ids.push(existing);
            continue;
        }
        let out = movements::receipt(
            tx,
            ctx,
            inv,
            &inv_types::ReceiptSpec {
                item_id: b.item_id,
                warehouse_id: spec.warehouse_id,
                location_id: b.location_id,
                qty: g.quantity,
                uom: b.uom.clone(),
                unit_cost: b.unit_cost.unwrap_or(g.unit_price),
                offset_account_number: spec.offset_account_number.clone(),
                accounting_date: spec.accounting_date,
                book_id: spec.book_id,
                source_document_id: Some(source_document_id),
                source_line_id: Some(source_line_id),
                is_return: false,
            },
        )
        .await
        .map_err(inv_err)?;
        bound.push((g.receipt_line_id, source_line_id));
        movements_ids.push(out.movement.movement_id);
    }

    Ok(StockReceiveOutcome {
        receipt_id: spec.receipt_id,
        source_document_id,
        movements: movements_ids,
        bound_lines: bound,
    })
}
