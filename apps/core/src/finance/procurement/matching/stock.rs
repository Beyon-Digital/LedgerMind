//! The procurement→inventory adapter: `match.receive` folds a POSTED
//! goods receipt's lines into stock, bound to a `PURCHASE_RECEIPT`
//! source document (`external_ref = "proc-receipt:{receipt_id}"`) —
//! DR inventory / CR the caller's offset account (GRNI). The binding
//! is what makes the fold idempotent across commands: the source doc
//! dedupes on the external ref and each movement is named by the
//! deterministic source line id, so a second receive command for the
//! same receipt converges to zero new movements.
//!
//! A receipt may carry lines that never become stock: goods that are
//! not stock items and service acceptances. [`receive_and_accrue`]
//! books those to GRNI as well (DR the purchase-order line's account /
//! CR GRNI), in one journal, so GRNI carries every received line and the
//! tie-out (`tieout.rs`) agrees. [`return_goods`] is the mirror for a
//! posted vendor return: stock lines leave stock and relieve GRNI at the
//! return line's order value; other lines reverse their accrual.
//!
//! Lock order of both: the receipt row, the entity profile, every stock
//! balance the command touches (sorted, before the first journal), then
//! the journals.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use rust_decimal::Decimal;
use sea_orm::DatabaseTransaction;
use uuid::Uuid;

use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::uow::Invocation;
use crate::finance::context;
use crate::finance::inventory::{
    digest as inv_digest, master, movements, rows as inv_rows, stock, types as inv_types,
};

use super::super::error::ProcurementError;
use super::super::rows as po_rows;
use super::super::types::{PoLine, ReceiptDocKind, ReceiptLifecycle, ReceiptLineKind};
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
    /// The accrual journal (id, number) this command posted for the lines
    /// that did not become stock. `None` when there was nothing to accrue
    /// or an earlier command already accrued this receipt.
    pub accrual_journal: Option<(Uuid, String)>,
}

/// The outcome of a vendor return.
pub struct StockReturnOutcome {
    pub receipt_id: Uuid,
    pub source_document_id: Uuid,
    /// The `VENDOR_RETURN` movements written this command.
    pub movements: Vec<Uuid>,
    /// One journal per returned stock line (id, number), in line order.
    pub journals: Vec<(Uuid, String)>,
    /// The journal reversing the accrual of returned non-stock goods.
    pub reversal_journal: Option<(Uuid, String)>,
}

/// A receipt line the stock side will fold, with its binding.
struct StockLine<'a> {
    line: &'a ReceiptLineView,
    binding: &'a StockReceiveLineSpec,
}

/// What `receive` validated before it wrote anything.
struct ReceivePlan<'a> {
    po_id: Uuid,
    stock: Vec<StockLine<'a>>,
    accrue: Vec<&'a ReceiptLineView>,
}

/// A purchase order's goods post to the order's own book and in the entity's
/// functional currency: the inventory lane carries no exchange rate, and the
/// GRNI tie-out counts a receipt under the order's book. Refused before any
/// write otherwise.
async fn ensure_postable(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    po_id: &Uuid,
    book_id: &Uuid,
) -> Result<(), ProcurementError> {
    let po = po_rows::get_po(tx, entity_id, po_id)
        .await?
        .ok_or_else(|| ProcurementError::not_found("proc_purchase_orders", po_id))?;
    if po.book_id.is_some_and(|own| own != *book_id) {
        return Err(ProcurementError::forbidden("book_mismatch"));
    }
    let profile = context::get_entity_profile(tx, *entity_id)
        .await?
        .ok_or_else(|| ProcurementError::dependency("entity_profile_missing"))?;
    if po.currency != profile.functional_currency.as_str() {
        return Err(ProcurementError::forbidden(format!(
            "po_currency_not_functional:{}:{}",
            po.currency,
            profile.functional_currency.as_str()
        )));
    }
    Ok(())
}

fn account_required(seq: i32) -> ProcurementError {
    ProcurementError::forbidden(format!("po_line_account_required:{seq}"))
}

async fn account_number(
    tx: &DatabaseTransaction,
    account_id: &Uuid,
) -> Result<String, ProcurementError> {
    inv_rows::account_number_of(tx, account_id)
        .await
        .map_err(inv_err)?
        .ok_or_else(|| ProcurementError::dependency(format!("account_missing:{account_id}")))
}

/// The purchase-order account each of `lines` accrues to, summed per
/// account number in account order. A line whose purchase-order line has no
/// account is refused `po_line_account_required:<seq>` before anything is
/// written; a zero-value line adds nothing.
async fn accrual_by_account(
    tx: &DatabaseTransaction,
    po_lines: &HashMap<Uuid, PoLine>,
    lines: &[&ReceiptLineView],
) -> Result<BTreeMap<String, Decimal>, ProcurementError> {
    let mut by_account: BTreeMap<String, Decimal> = BTreeMap::new();
    for l in lines {
        let account_id = po_lines
            .get(&l.po_line_id)
            .and_then(|p| p.account_id)
            .ok_or_else(|| account_required(l.seq))?;
        let number = account_number(tx, &account_id).await?;
        *by_account.entry(number).or_default() += l.value_amount;
    }
    Ok(by_account)
}

async fn po_lines_of(
    tx: &DatabaseTransaction,
    po_id: &Uuid,
) -> Result<HashMap<Uuid, PoLine>, ProcurementError> {
    Ok(po_rows::list_po_lines(tx, po_id)
        .await?
        .into_iter()
        .map(|l| (l.po_line_id, l))
        .collect())
}

/// Check that the stock bindings and the accrue-only lines cover every
/// GOODS_RECEIPT line exactly once and name nothing the receipt does not
/// have, and split the receipt into its stock lines and its accrual lines.
fn plan_receive<'a>(
    spec: &'a StockReceiveSpec,
    receipt: &ReceiptView,
    receipt_lines: &'a [ReceiptLineView],
) -> Result<ReceivePlan<'a>, ProcurementError> {
    let mut bindings: BTreeMap<Uuid, &StockReceiveLineSpec> = BTreeMap::new();
    for s in &spec.lines {
        if bindings.insert(s.receipt_line_id, s).is_some() {
            return Err(ProcurementError::forbidden(format!(
                "receipt_line_duplicated:{}",
                s.receipt_line_id
            )));
        }
    }
    let mut accrue_ids: BTreeSet<Uuid> = BTreeSet::new();
    for id in &spec.accrue_only {
        if bindings.contains_key(id) || !accrue_ids.insert(*id) {
            return Err(ProcurementError::forbidden(format!(
                "receipt_line_duplicated:{id}"
            )));
        }
    }
    for g in receipt_lines
        .iter()
        .filter(|l| matches!(l.kind, ReceiptLineKind::GoodsReceipt))
    {
        if !bindings.contains_key(&g.receipt_line_id) && !accrue_ids.contains(&g.receipt_line_id) {
            return Err(ProcurementError::forbidden(format!(
                "receipt_line_unbound:{}",
                g.receipt_line_id
            )));
        }
    }
    for id in bindings.keys().chain(accrue_ids.iter()) {
        if !receipt_lines.iter().any(|l| l.receipt_line_id == *id) {
            return Err(ProcurementError::forbidden(format!(
                "receipt_line_foreign:{id}"
            )));
        }
    }
    // Receipt order (by seq) fixes the source-line ordinals and the slots, so
    // a replay names the same rows.
    let stock = receipt_lines
        .iter()
        .filter(|l| matches!(l.kind, ReceiptLineKind::GoodsReceipt))
        .filter_map(|line| {
            bindings
                .get(&line.receipt_line_id)
                .map(|binding| StockLine { line, binding })
        })
        .collect();
    let accrue = receipt_lines
        .iter()
        .filter(|l| accrue_ids.contains(&l.receipt_line_id))
        .collect();
    Ok(ReceivePlan {
        po_id: receipt.po_id,
        stock,
        accrue,
    })
}

/// Everything `receive` needs from the database before it writes: the
/// locked receipt and its lines.
async fn load_receipt(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    receipt_id: &Uuid,
    kind: ReceiptDocKind,
    not_kind: &str,
) -> Result<(ReceiptView, Vec<ReceiptLineView>), ProcurementError> {
    let receipt = rows::get_receipt_for_update(tx, entity_id, receipt_id)
        .await?
        .ok_or_else(|| ProcurementError::not_found("proc_receipts", receipt_id))?;
    if receipt.lifecycle != ReceiptLifecycle::Posted {
        return Err(ProcurementError::forbidden(format!(
            "receipt_not_posted:{}",
            receipt.receipt_id
        )));
    }
    if receipt.doc_kind != kind {
        return Err(ProcurementError::forbidden(format!(
            "{not_kind}:{}",
            receipt.doc_kind.as_str()
        )));
    }
    let lines = rows::list_receipt_lines(tx, entity_id, receipt_id).await?;
    Ok((receipt, lines))
}

/// `match.receive`: fold the stock lines into stock, then one journal accruing
/// every `accrue_only` line to its purchase-order line's account (DR line
/// account / CR the offset account). The accrual is posted once per receipt:
/// an earlier command that already registered the receipt's source document
/// has accrued it, so a re-drive adds nothing.
pub async fn receive_and_accrue(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &StockReceiveSpec,
) -> Result<StockReceiveOutcome, ProcurementError> {
    let entity_id = ctx.entity_id();
    if spec.lines.is_empty() && spec.accrue_only.is_empty() {
        return Err(ProcurementError::forbidden("lines_required"));
    }
    let (receipt, receipt_lines) = load_receipt(
        tx,
        &entity_id,
        &spec.receipt_id,
        ReceiptDocKind::Receipt,
        "receipt_not_stockable",
    )
    .await?;
    ensure_postable(tx, &entity_id, &receipt.po_id, &spec.book_id).await?;
    let plan = plan_receive(spec, &receipt, &receipt_lines)?;
    // Accounts are resolved before the first write so a missing one refuses
    // the whole command.
    let po_lines = po_lines_of(tx, &plan.po_id).await?;
    let accruals = accrual_by_account(tx, &po_lines, &plan.accrue).await?;
    let (mut outcome, registered) = receive(tx, ctx, inv, spec, &plan).await?;
    if registered.created {
        let total: Decimal = accruals.values().sum();
        let mut legs: Vec<(&str, Decimal, Decimal)> = accruals
            .iter()
            .map(|(number, value)| (number.as_str(), *value, Decimal::ZERO))
            .collect();
        legs.push((&spec.offset_account_number, Decimal::ZERO, total));
        outcome.accrual_journal = stock::commit_journal_lines(
            tx,
            inv,
            spec.book_id,
            &spec.accounting_date,
            &format!("goods received not invoiced: receipt {}", spec.receipt_id),
            &legs,
            "grni-accrual",
        )
        .await
        .map_err(inv_err)?;
    }
    Ok(outcome)
}

/// The stock half of `match.receive`: lock, register the source document and
/// fold the stock lines of a validated receipt, each line under its own slot.
/// Returns the outcome and the source document registration, whose `created`
/// says whether this command is the first to process the receipt.
async fn receive(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &StockReceiveSpec,
    plan: &ReceivePlan<'_>,
) -> Result<
    (
        StockReceiveOutcome,
        master::Registered<inv_types::SourceDocument>,
    ),
    ProcurementError,
> {
    let entity_id = ctx.entity_id();
    let warehouse_id = match (plan.stock.is_empty(), spec.warehouse_id) {
        (true, _) => None,
        (false, Some(w)) => Some(w),
        (false, None) => return Err(ProcurementError::forbidden("warehouse_required")),
    };

    // P07 ordering inside inventory: the profile lock precedes every
    // balance lock `movements::receipt` takes.
    stock::lock_profile_for_posting(tx, &entity_id)
        .await
        .map_err(inv_err)?;

    // The source document folds once per procurement receipt —
    // register_source_document dedupes on (entity, kind, ref). It is also the
    // marker that the receipt has been processed, so it is registered when
    // every line is an accrual line too.
    let party = rows::get_receipt_po_party(tx, &entity_id, &plan.po_id).await?;
    let registered = master::register_source_document(
        tx,
        ctx,
        inv,
        &inv_types::SourceDocumentRegisterSpec {
            kind: inv_types::SourceDocumentKind::PurchaseReceipt,
            external_ref: Some(digest::receipt_source_ref(&spec.receipt_id)),
            party_id: Some(party),
            header_id: None,
            lines: plan
                .stock
                .iter()
                .map(|s| inv_types::SourceDocumentLineSpec {
                    item_id: s.binding.item_id,
                    qty: s.line.quantity,
                    uom: s.binding.uom.clone(),
                    unit_cost: s.binding.unit_cost.or(Some(s.line.unit_price)),
                })
                .collect(),
        },
    )
    .await
    .map_err(inv_err)?;
    let source_document_id = registered.row.source_document_id;

    // Every balance this command touches is locked once, sorted, before the
    // first journal, so two receipts over the same stock cannot deadlock
    // whatever order their lines are given in.
    let mut sites = Vec::with_capacity(plan.stock.len());
    let mut keys = Vec::with_capacity(plan.stock.len());
    if let Some(warehouse_id) = warehouse_id {
        for s in &plan.stock {
            let (_, location) = stock::resolve_stock_site(
                tx,
                &entity_id,
                &warehouse_id,
                s.binding.location_id.as_ref(),
            )
            .await
            .map_err(inv_err)?;
            keys.push((s.binding.item_id, warehouse_id, location.location_id));
            sites.push(location.location_id);
        }
    }
    stock::lock_balances_sorted(tx, &entity_id, &keys)
        .await
        .map_err(inv_err)?;

    let mut movements_ids = Vec::new();
    let mut bound = Vec::new();
    for (index, s) in plan.stock.iter().enumerate() {
        let ordinal =
            i32::try_from(index + 1).map_err(|_| ProcurementError::dependency("ordinal"))?;
        let slot = u32::try_from(index).map_err(|_| ProcurementError::dependency("ordinal"))?;
        let source_line_id = inv_digest::source_line_identity(&source_document_id, ordinal);
        if let Some(existing) =
            rows::movement_for_source_line(tx, &entity_id, &source_line_id).await?
        {
            bound.push((s.line.receipt_line_id, source_line_id));
            movements_ids.push(existing);
            continue;
        }
        let out = movements::receipt(
            tx,
            ctx,
            inv,
            &inv_types::ReceiptSpec {
                item_id: s.binding.item_id,
                warehouse_id: warehouse_id.expect("stock lines have a warehouse"),
                location_id: Some(sites[index]),
                qty: s.line.quantity,
                uom: s.binding.uom.clone(),
                unit_cost: s.binding.unit_cost.unwrap_or(s.line.unit_price),
                offset_account_number: spec.offset_account_number.clone(),
                accounting_date: spec.accounting_date,
                book_id: spec.book_id,
                source_document_id: Some(source_document_id),
                source_line_id: Some(source_line_id),
                is_return: false,
                // The receipt line's own value, so the stock debit equals the
                // GRNI credit the tie-out counts, whatever the unit.
                exact_value: s.binding.unit_cost.is_none().then_some(s.line.value_amount),
                source_movement_id: None,
                slot: Some(slot),
            },
        )
        .await
        .map_err(inv_err)?;
        bound.push((s.line.receipt_line_id, source_line_id));
        movements_ids.push(out.movement.movement_id);
    }

    Ok((
        StockReceiveOutcome {
            receipt_id: spec.receipt_id,
            source_document_id,
            movements: movements_ids,
            bound_lines: bound,
            accrual_journal: None,
        },
        registered,
    ))
}

/// A returned receipt line classified for the return.
struct ReturnLine<'a> {
    line: &'a ReceiptLineView,
    po_line: &'a PoLine,
    /// The stock item and the movement that put it into stock; `None` for a
    /// line whose goods never became stock.
    stocked: Option<(Uuid, po_rows::ReceivedMovement)>,
}

/// Return goods to the vendor. Caller has recorded the `RETURN` document
/// (`receipts::record`), which is POSTED. For each returned line whose goods
/// were put into stock, a `VENDOR_RETURN` movement takes the stock out at its
/// cost, GRNI is debited at the line's order value and the difference posts to
/// the stock-adjustment account, in one journal. Every other returned goods
/// line reverses its accrual (DR GRNI / CR the purchase-order line's account),
/// all in one more journal. Refused while a posted receipt of the order is
/// still unprocessed (`receipt_not_processed:<id>`). Posted once per return: an earlier command that
/// already registered the return's source document has done it.
pub async fn return_goods(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &StockReturnSpec,
) -> Result<StockReturnOutcome, ProcurementError> {
    let entity_id = ctx.entity_id();
    let (receipt, receipt_lines) = load_receipt(
        tx,
        &entity_id,
        &spec.receipt_id,
        ReceiptDocKind::Return,
        "receipt_not_a_return",
    )
    .await?;
    ensure_postable(tx, &entity_id, &receipt.po_id, &spec.book_id).await?;
    // A receipt that is posted but not processed has put nothing into stock
    // and accrued nothing, so there is nothing yet for a return to take back.
    if let Some(waiting) = po_rows::unprocessed_receipt(tx, &entity_id, &receipt.po_id).await? {
        return Err(ProcurementError::forbidden(format!(
            "receipt_not_processed:{waiting}"
        )));
    }
    let po_lines = po_lines_of(tx, &receipt.po_id).await?;
    let catalog_ids: Vec<Uuid> = po_lines
        .values()
        .filter_map(|p| p.catalog_item_id)
        .collect();
    let links = po_rows::catalog_stock_items(tx, &entity_id, &catalog_ids).await?;

    let mut returned = Vec::with_capacity(receipt_lines.len());
    for line in &receipt_lines {
        let po_line = po_lines
            .get(&line.po_line_id)
            .ok_or_else(|| ProcurementError::not_found("proc_po_lines", line.po_line_id))?;
        let item = po_line.catalog_item_id.and_then(|c| links.get(&c)).copied();
        let stocked = match item {
            Some(item_id) => {
                po_rows::received_stock_movement(tx, &entity_id, &receipt.po_id, &item_id)
                    .await?
                    .map(|m| (item_id, m))
            }
            None => None,
        };
        returned.push(ReturnLine {
            line,
            po_line,
            stocked,
        });
    }
    let (stock_lines, plain): (Vec<&ReturnLine>, Vec<&ReturnLine>) =
        returned.iter().partition(|r| r.stocked.is_some());

    // Accounts are resolved before the first write so a missing one refuses
    // the whole command.
    let difference_account = match (
        &spec.stock_adjustment_account_number,
        stock_lines.is_empty(),
    ) {
        (_, true) => None,
        (Some(number), false) => Some(number.as_str()),
        (None, false) => {
            return Err(ProcurementError::forbidden(
                "stock_adjustment_role_unmapped",
            ));
        }
    };
    let plain_lines: Vec<&ReceiptLineView> = plain.iter().map(|r| r.line).collect();
    let reversals = accrual_by_account(tx, &po_lines, &plain_lines).await?;

    stock::lock_profile_for_posting(tx, &entity_id)
        .await
        .map_err(inv_err)?;
    let party = rows::get_receipt_po_party(tx, &entity_id, &receipt.po_id).await?;
    let registered = master::register_source_document(
        tx,
        ctx,
        inv,
        &inv_types::SourceDocumentRegisterSpec {
            kind: inv_types::SourceDocumentKind::VendorReturn,
            external_ref: Some(digest::return_source_ref(&spec.receipt_id)),
            party_id: Some(party),
            header_id: None,
            lines: stock_lines
                .iter()
                .map(|r| inv_types::SourceDocumentLineSpec {
                    item_id: r.stocked.as_ref().expect("partitioned").0,
                    qty: r.line.quantity,
                    uom: r.po_line.uom_code.clone(),
                    unit_cost: Some(r.line.unit_price),
                })
                .collect(),
        },
    )
    .await
    .map_err(inv_err)?;
    let source_document_id = registered.row.source_document_id;

    // The site each stock line leaves from: the named warehouse, or the one
    // its goods were received into.
    let mut sites = Vec::with_capacity(stock_lines.len());
    let mut keys = Vec::with_capacity(stock_lines.len());
    for r in &stock_lines {
        let (item_id, original) = r.stocked.as_ref().expect("partitioned");
        let (warehouse_id, location_id) = match spec.warehouse_id {
            Some(w) => (w, spec.location_id),
            None => (original.warehouse_id, Some(original.location_id)),
        };
        let (_, location) =
            stock::resolve_stock_site(tx, &entity_id, &warehouse_id, location_id.as_ref())
                .await
                .map_err(inv_err)?;
        keys.push((*item_id, warehouse_id, location.location_id));
        sites.push((warehouse_id, location.location_id));
    }
    stock::lock_balances_sorted(tx, &entity_id, &keys)
        .await
        .map_err(inv_err)?;

    let mut movements_ids = Vec::new();
    let mut journals = Vec::new();
    for (index, r) in stock_lines.iter().enumerate() {
        let (item_id, original) = r.stocked.as_ref().expect("partitioned");
        let ordinal =
            i32::try_from(index + 1).map_err(|_| ProcurementError::dependency("ordinal"))?;
        let slot = u32::try_from(index).map_err(|_| ProcurementError::dependency("ordinal"))?;
        let source_line_id = inv_digest::source_line_identity(&source_document_id, ordinal);
        if let Some(existing) =
            rows::movement_for_source_line(tx, &entity_id, &source_line_id).await?
        {
            movements_ids.push(existing);
            continue;
        }
        let (warehouse_id, location_id) = sites[index];
        let out = movements::vendor_return(
            tx,
            ctx,
            inv,
            &inv_types::VendorReturnSpec {
                item_id: *item_id,
                warehouse_id,
                location_id: Some(location_id),
                qty: r.line.quantity,
                uom: r.po_line.uom_code.clone(),
                grni_account_number: spec.grni_account_number.clone(),
                grni_value: r.line.value_amount,
                difference_account_number: difference_account
                    .expect("a stock line has a difference account")
                    .to_string(),
                accounting_date: spec.accounting_date,
                book_id: spec.book_id,
                source_document_id: Some(source_document_id),
                source_line_id: Some(source_line_id),
                source_movement_id: Some(original.movement_id),
                slot: Some(slot),
            },
        )
        .await
        .map_err(inv_err)?;
        movements_ids.push(out.movement.movement_id);
        journals.extend(out.journal);
    }

    // The accrual of returned goods that never became stock comes back out.
    let mut reversal_journal = None;
    if registered.created {
        let total: Decimal = reversals.values().sum();
        let mut legs: Vec<(&str, Decimal, Decimal)> =
            vec![(&spec.grni_account_number, total, Decimal::ZERO)];
        legs.extend(
            reversals
                .iter()
                .map(|(number, value)| (number.as_str(), Decimal::ZERO, *value)),
        );
        reversal_journal = stock::commit_journal_lines(
            tx,
            inv,
            spec.book_id,
            &spec.accounting_date,
            &format!("goods returned to vendor: return {}", spec.receipt_id),
            &legs,
            "grni-reversal",
        )
        .await
        .map_err(inv_err)?;
    }

    Ok(StockReturnOutcome {
        receipt_id: spec.receipt_id,
        source_document_id,
        movements: movements_ids,
        journals,
        reversal_journal,
    })
}
