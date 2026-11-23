//! The match domain — `apply` (bind a bill to PO lines and the posted
//! receipt quantity that funds it) and `decide` (the approver's
//! resolution of a tolerance-parked match).
//!
//! The double-billing guard is structural, not arithmetic: every apply
//! runs under sorted `FOR UPDATE` locks on the bill, the POs, and the
//! PO lines it binds, and consumption is recorded in append-only
//! `proc_match_consumptions` rows bounded by the same locks a racing
//! second bill takes — a second match on consumed quantity can only
//! fail. Billed counters on `proc_po_lines` stay authoritative through
//! `billing::mark_billed`; the consumption ledger and the counters are
//! written in the same transaction so they can never disagree.
//!
//! Tolerance: price variance is `|bill unit price − PO price|` as a
//! percent of the PO price; quantity variance is `declared − billed`
//! as a percent of the declared quantity (under-allocation). Inside
//! the active policy → `APPLIED` with the variance recorded (audited
//! pass). Outside → the match parks `PENDING_TOLERANCE` behind a
//! required WorkItem; an approver's `match.decide` re-derives the
//! availability under fresh locks and either applies (explicit accept)
//! or rejects terminally — there is no silent pass.

use std::collections::{BTreeMap, HashMap};

use rust_decimal::Decimal;
use sea_orm::DatabaseTransaction;
use uuid::Uuid;

use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::uow::Invocation;
use crate::finance::workflow::types::{NewWorkItem, TransitionSpec, WorkItemStatus};
use crate::finance::workflow::workitem;

use super::super::billing;
use super::super::error::ProcurementError;
use super::super::types::{MarkBilledLineSpec, MarkBilledSpec, PoLifecycle};
use super::types::*;
use super::{digest, policy, rows};

/// The WorkItem kind a tolerance-parked match opens.
pub const TOLERANCE_ITEM_TYPE: &str = "procurement.match_tolerance";

/// The four-decimal money rounding the ledger carries.
fn money_round(v: Decimal) -> Decimal {
    v.round_dp(4)
}

/// Percent as `variance / basis * 100`, saturating to the NUMERIC(9,6)
/// ceiling so an absurd ratio still fits the column (and always
/// breaches a sane policy).
fn pct_of(variance: Decimal, basis: Decimal) -> Decimal {
    const CEIL: &str = "999.999999";
    if basis <= Decimal::ZERO {
        if variance == Decimal::ZERO {
            return Decimal::ZERO;
        }
        return CEIL.parse().unwrap_or(Decimal::MAX);
    }
    let pct = (variance.abs() / basis) * Decimal::ONE_HUNDRED;
    let cap: Decimal = CEIL.parse().unwrap_or(Decimal::MAX);
    pct.min(cap)
}

/// The consumption plan for one apply line: ordered (receipt line,
/// qty) pairs.
#[derive(Debug)]
struct PlanLine {
    /// Index into the spec's lines (for ordering diagnostics).
    seq: i32,
    bill_line: BillLineView,
    po: PoView,
    po_line: PoLineView,
    mode: MatchMode,
    declared_qty: Decimal,
    billed_qty: Decimal,
    allocations: Vec<(ReceiptLineView, Decimal)>,
}

impl PlanLine {
    fn price_variance(&self) -> Decimal {
        self.bill_line.unit_price - self.po_line.unit_price
    }

    fn price_variance_pct(&self) -> Decimal {
        pct_of(self.price_variance(), self.po_line.unit_price)
    }

    fn qty_variance(&self) -> Decimal {
        self.declared_qty - self.billed_qty
    }

    fn qty_variance_pct(&self) -> Decimal {
        pct_of(self.qty_variance(), self.declared_qty)
    }

    fn tolerance_state(&self, price_tol: Decimal, qty_tol: Decimal) -> ToleranceState {
        if self.price_variance_pct() > price_tol || self.qty_variance_pct() > qty_tol {
            ToleranceState::Breach
        } else {
            ToleranceState::Within
        }
    }

    fn po_basis(&self) -> Decimal {
        money_round(self.billed_qty * self.po_line.unit_price)
    }

    fn bill_basis(&self) -> Decimal {
        money_round(self.billed_qty * self.bill_line.unit_price)
    }

    /// The stored `proposed_allocations` payload (receipt line ids +
    /// quantities) for the decide-time re-derivation.
    fn proposed_json(&self) -> serde_json::Value {
        serde_json::json!(self
            .allocations
            .iter()
            .map(|(rl, q)| serde_json::json!({
                "receipt_line_id": rl.receipt_line_id.to_string(),
                "qty": q.to_string(),
            }))
            .collect::<Vec<_>>())
    }
}

/// Per-line availability: fundable receipt line → unbilled remainder
/// (its quantity minus everything `proc_match_consumptions` already
/// holds).
type Availability = HashMap<Uuid, (ReceiptLineView, Decimal)>;

/// The work-context for one apply: locked bill, bill lines, locked
/// POs and their lines, and per-po-line availability.
struct MatchCtx {
    #[allow(dead_code)]
    entity_id: Uuid,
    bill: BillView,
    bill_lines: HashMap<Uuid, BillLineView>,
    pos: BTreeMap<Uuid, PoView>,
    po_lines: BTreeMap<Uuid, PoLineView>,
    availability: HashMap<Uuid, Availability>,
}

/// Lock + load the bill's side of the match. Takes `ap_bills FOR
/// UPDATE` first (a match link is per-bill unique — serializing on the
/// bill row linearizes same-bill applies), then the involved PO rows
/// in ascending `po_id` order, then every line of those POs ordered by
/// `po_line_id` — the sorted pre-lock the P07 contract requires across
/// procurement+payables rows.
async fn lock_and_load(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    bill_id: &Uuid,
    specs: &[MatchApplyLineSpec],
) -> Result<MatchCtx, ProcurementError> {
    let bill = rows::get_bill_for_update(tx, entity_id, bill_id)
        .await?
        .ok_or_else(|| ProcurementError::not_found("ap_bills", bill_id))?;
    match bill.lifecycle {
        crate::finance::payables::types::BillLifecycle::Received
        | crate::finance::payables::types::BillLifecycle::Submitted
        | crate::finance::payables::types::BillLifecycle::Approved => {}
        other => {
            return Err(ProcurementError::forbidden(format!(
                "bill_not_matchable:{:?}",
                other
            )))
        }
    }
    if rows::get_match_by_bill(tx, entity_id, bill_id)
        .await?
        .is_some()
    {
        return Err(ProcurementError::forbidden(format!(
            "bill_already_matched:{bill_id}"
        )));
    }

    let bill_lines: HashMap<Uuid, BillLineView> =
        rows::list_bill_lines(tx, entity_id, &bill.header_id)
            .await?
            .into_iter()
            .map(|l| (l.line_id, l))
            .collect();
    for s in specs {
        if !bill_lines.contains_key(&s.bill_line_id) {
            return Err(ProcurementError::not_found("bill_line", s.bill_line_id));
        }
    }

    // Resolve every spec line to its PO line row before taking PO
    // locks (po_id comes from the line row — a caller naming a line of
    // PO B while the bill binds PO A still pins B's aggregate).
    let mut needed: std::collections::BTreeSet<Uuid> = std::collections::BTreeSet::new();
    for s in specs {
        needed.insert(s.po_line_id);
    }

    // First pass: locate each po_line (unlockable read — the
    // existence/party gates run after the sorted locks land).
    let mut po_ids: Vec<Uuid> = Vec::new();
    let mut line_to_po: HashMap<Uuid, Uuid> = HashMap::new();
    for po_line_id in needed.iter() {
        let pl = rows::find_po_line(tx, entity_id, po_line_id)
            .await?
            .ok_or_else(|| ProcurementError::not_found("proc_po_lines", po_line_id))?;
        if !po_ids.contains(&pl.po_id) {
            po_ids.push(pl.po_id);
        }
        line_to_po.insert(pl.po_line_id, pl.po_id);
    }
    po_ids.sort();

    let mut pos = BTreeMap::new();
    let mut po_lines = BTreeMap::new();
    let mut availability = HashMap::new();
    for po_id in &po_ids {
        let po = rows::get_po_for_update(tx, entity_id, po_id)
            .await?
            .ok_or_else(|| ProcurementError::not_found("proc_purchase_orders", po_id))?;
        pos.insert(*po_id, po);
        for pl in rows::get_po_lines_for_update(tx, po_id).await? {
            if needed.contains(&pl.po_line_id) {
                let fundable =
                    rows::list_fundable_receipt_lines(tx, entity_id, &pl.po_line_id).await?;
                let consumed = rows::consumed_per_receipt_line(tx, &pl.po_line_id).await?;
                let mut avail: Availability = HashMap::new();
                for rl in fundable {
                    let used = consumed
                        .get(&rl.receipt_line_id)
                        .copied()
                        .unwrap_or(Decimal::ZERO);
                    avail.insert(rl.receipt_line_id, (rl.clone(), rl.quantity - used));
                }
                availability.insert(pl.po_line_id, avail);
            }
            po_lines.insert(pl.po_line_id, pl);
        }
    }

    Ok(MatchCtx {
        entity_id: *entity_id,
        bill,
        bill_lines,
        pos,
        po_lines,
        availability,
    })
}

/// The matchability gates (party, currency, book, lifecycle) against a
/// locked PO.
fn gate_po(bill: &BillView, po: &PoView) -> Result<(), ProcurementError> {
    if po.party_id != bill.party_id {
        return Err(ProcurementError::forbidden(format!(
            "po_bill_party_mismatch:{}",
            po.party_id
        )));
    }
    if po.currency != bill.currency {
        return Err(ProcurementError::forbidden(format!(
            "po_bill_currency_mismatch:{}",
            po.currency
        )));
    }
    if let (Some(bb), Some(pb)) = (bill.book_id, po.book_id) {
        if bb != pb {
            return Err(ProcurementError::forbidden(format!(
                "po_bill_book_mismatch:{pb}"
            )));
        }
    }
    match po.lifecycle {
        PoLifecycle::Closed | PoLifecycle::PartiallyReceived | PoLifecycle::Received => {}
        other => {
            return Err(ProcurementError::forbidden(format!(
                "po_not_matchable:{:?}",
                other
            )))
        }
    }
    // Note: `po.billing_state` is deliberately NOT a gate — O02 only
    // recomputes it inside `mark_billed`, so it lags receipt-side
    // changes (e.g. a later over-receipt approval). The authoritative
    // bound is each PO line's `net_received − billed` below.
    Ok(())
}

/// Allocate a spec line against its PO line's availability.
fn plan_line(
    seq: i32,
    spec: &MatchApplyLineSpec,
    ctx: &MatchCtx,
) -> Result<PlanLine, ProcurementError> {
    let bill_line = ctx
        .bill_lines
        .get(&spec.bill_line_id)
        .expect("bill_line existence checked in lock_and_load")
        .clone();
    let po_line = ctx
        .po_lines
        .get(&spec.po_line_id)
        .ok_or_else(|| ProcurementError::not_found("proc_po_lines", spec.po_line_id))?
        .clone();
    let po = ctx
        .pos
        .get(&po_line.po_id)
        .expect("po locked with its line")
        .clone();
    gate_po(&ctx.bill, &po)?;

    let declared = bill_line.quantity;
    if declared <= Decimal::ZERO {
        return Err(ProcurementError::forbidden(format!(
            "declared_qty_invalid:{}",
            spec.bill_line_id
        )));
    }
    let avail = ctx
        .availability
        .get(&spec.po_line_id)
        .expect("availability loaded for every spec po_line");

    let allocations: Vec<(ReceiptLineView, Decimal)> = match spec.mode {
        MatchMode::TwoWay => {
            // FIFO across the line's fundable receipt lines — order is
            // (doc_date, receipt created order, seq), already sorted
            // by the query.
            let mut out = Vec::new();
            // Fund up to the PO line's net billable — returns shrink it,
            // so the receipt-side free list alone is not authoritative.
            let mut remaining = declared.min(po_line.billable());
            let mut ordered: Vec<&ReceiptLineView> = avail.values().map(|(rl, _)| rl).collect();
            ordered.sort_by_key(|rl| (rl.receipt_doc_date, rl.receipt_created_at, rl.seq));
            for rl in ordered {
                if remaining <= Decimal::ZERO {
                    break;
                }
                let free = avail
                    .get(&rl.receipt_line_id)
                    .map(|(_, a)| *a)
                    .unwrap_or(Decimal::ZERO);
                let take = free.min(remaining);
                if take > Decimal::ZERO {
                    out.push((rl.clone(), take));
                    remaining -= take;
                }
            }
            out
        }
        MatchMode::ThreeWay => {
            if spec.allocations.is_empty() {
                return Err(ProcurementError::forbidden(format!(
                    "receipt_allocations_required:{}",
                    spec.bill_line_id
                )));
            }
            let mut out = Vec::new();
            let mut taken_from = std::collections::HashSet::new();
            for a in &spec.allocations {
                // Each receipt line is checked against its free quantity
                // on its own, so naming one twice would take more than is
                // free.
                if !taken_from.insert(a.receipt_line_id) {
                    return Err(ProcurementError::forbidden(format!(
                        "receipt_allocation_duplicated:{}",
                        a.receipt_line_id
                    )));
                }
                if a.qty <= Decimal::ZERO {
                    return Err(ProcurementError::forbidden(format!(
                        "allocation_qty_invalid:{}",
                        a.receipt_line_id
                    )));
                }
                let (rl, free) = avail.get(&a.receipt_line_id).ok_or_else(|| {
                    ProcurementError::forbidden(format!(
                        "receipt_line_unknown:{}",
                        a.receipt_line_id
                    ))
                })?;
                if rl.po_line_id != spec.po_line_id {
                    return Err(ProcurementError::forbidden(format!(
                        "receipt_line_foreign:{}",
                        a.receipt_line_id
                    )));
                }
                if a.qty > *free {
                    return Err(ProcurementError::insufficient_residual(format!(
                        "billable_exceeded:{}",
                        a.receipt_line_id
                    )));
                }
                out.push((rl.clone(), a.qty));
            }
            out
        }
    };

    // The caller-named 3-way amounts stay bounded by the PO line's net
    // billable too — an over-declare is the caller's error, not a
    // variance we may silently trim.
    if spec.mode == MatchMode::ThreeWay {
        let asked: Decimal = allocations.iter().map(|(_, q)| *q).sum();
        if asked > po_line.billable() {
            return Err(ProcurementError::insufficient_residual(format!(
                "billable_exceeded:{}",
                spec.po_line_id
            )));
        }
    }

    let billed: Decimal = allocations.iter().map(|(_, q)| *q).sum();
    if billed <= Decimal::ZERO {
        // Nothing left to fund — the signature of a second bill on a
        // consumed receipt (or a bill arriving before any receipt).
        return Err(ProcurementError::insufficient_residual(format!(
            "billable_exceeded:{}",
            spec.po_line_id
        )));
    }

    Ok(PlanLine {
        seq,
        bill_line,
        po,
        po_line,
        mode: spec.mode,
        declared_qty: declared,
        billed_qty: billed,
        allocations,
    })
}

/// Insert the match line rows from a plan.
fn line_row(
    entity_id: &Uuid,
    match_id: &Uuid,
    plan: &PlanLine,
    tolerance: ToleranceState,
) -> MatchLine {
    MatchLine {
        match_line_id: digest::match_line_identity(match_id, &plan.bill_line.line_id),
        entity_id: *entity_id,
        match_id: *match_id,
        bill_line_id: plan.bill_line.line_id,
        po_id: plan.po.po_id,
        po_line_id: plan.po_line.po_line_id,
        seq: plan.seq,
        mode: plan.mode,
        declared_qty: plan.declared_qty,
        billed_qty: plan.billed_qty,
        qty_variance: plan.qty_variance(),
        qty_variance_pct: plan.qty_variance_pct(),
        po_unit_price: plan.po_line.unit_price,
        bill_unit_price: plan.bill_line.unit_price,
        price_variance: plan.price_variance(),
        price_variance_pct: plan.price_variance_pct(),
        po_basis_amount: plan.po_basis(),
        bill_basis_amount: plan.bill_basis(),
        tolerance_state: tolerance,
        proposed_allocations: plan.proposed_json(),
        row_version: 1,
    }
}

/// Persist the plan's consumption rows; returns the events detail.
async fn persist_plan(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    match_id: &Uuid,
    plans: &[PlanLine],
    lines: &[MatchLine],
    command_id: &Uuid,
) -> Result<(), ProcurementError> {
    let mut seq = 0i32;
    for (plan, line) in plans.iter().zip(lines.iter()) {
        for (rl, q) in &plan.allocations {
            seq += 1;
            rows::insert_consumption(
                tx,
                &MatchConsumption {
                    consumption_id: digest::consumption_identity(
                        &line.match_line_id,
                        &rl.receipt_line_id,
                    ),
                    entity_id: *entity_id,
                    match_id: *match_id,
                    match_line_id: line.match_line_id,
                    receipt_line_id: rl.receipt_line_id,
                    po_line_id: plan.po_line.po_line_id,
                    seq,
                    qty: *q,
                    unit_price: rl.unit_price,
                    receipt_value: money_round(*q * rl.unit_price),
                    created_command_id: *command_id,
                    created_at: None,
                },
            )
            .await?;
        }
    }
    Ok(())
}

/// Drive O02's `billing::mark_billed` for every PO the plan consumed
/// — the authoritatively-deduped counter move; same-tx as the
/// consumption rows.
async fn mark_billed(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    bill_id: &Uuid,
    plans: &[PlanLine],
) -> Result<Vec<Uuid>, ProcurementError> {
    let invoice_ref = format!("bill:{bill_id}");
    // Group billed quantities by po (sorted po_id keeps the call order
    // deterministic).
    let mut by_po: BTreeMap<Uuid, Vec<MarkBilledLineSpec>> = BTreeMap::new();
    for plan in plans {
        by_po
            .entry(plan.po.po_id)
            .or_default()
            .push(MarkBilledLineSpec {
                po_line_id: plan.po_line.po_line_id,
                billed_qty: plan.billed_qty,
            });
    }
    let mut touched = Vec::new();
    for (po_id, lines) in by_po {
        let outcome = billing::mark_billed(
            tx,
            ctx,
            inv,
            &MarkBilledSpec {
                po_id,
                invoice_ref: invoice_ref.clone(),
                lines,
            },
        )
        .await?;
        touched.push(outcome.po.po_id);
    }
    Ok(touched)
}

/// The tolerance WorkItem for a parked match (dedupes on the match).
async fn open_tolerance_item(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    link: &MatchLink,
    plans: &[PlanLine],
    price_tol: Decimal,
    qty_tol: Decimal,
) -> Result<Uuid, ProcurementError> {
    let breaches: Vec<serde_json::Value> = plans
        .iter()
        .filter(|p| p.tolerance_state(price_tol, qty_tol) == ToleranceState::Breach)
        .map(|p| {
            serde_json::json!({
                "bill_line_id": p.bill_line.line_id.to_string(),
                "po_line_id": p.po_line.po_line_id.to_string(),
                "mode": p.mode.as_str(),
                "declared_qty": p.declared_qty.to_string(),
                "billed_qty": p.billed_qty.to_string(),
                "qty_variance_pct": p.qty_variance_pct().to_string(),
                "price_variance": p.price_variance().to_string(),
                "price_variance_pct": p.price_variance_pct().to_string(),
            })
        })
        .collect();
    let (item, _deduped) = workitem::create(
        tx,
        ctx,
        &NewWorkItem {
            item_type: TOLERANCE_ITEM_TYPE.to_string(),
            book_id: link.book_id,
            source_kind: Some("proc_match".to_string()),
            source_id: Some(link.match_id.to_string()),
            source_version: Some(link.row_version),
            title_key: "procurement.match.tolerance".to_string(),
            safe_parameters: serde_json::json!({
                "match_id": link.match_id.to_string(),
                "bill_id": link.bill_id.to_string(),
                "price_tolerance_pct": price_tol.to_string(),
                "qty_tolerance_pct": qty_tol.to_string(),
                "breaches": breaches,
            }),
            reason_code: Some("MATCH_TOLERANCE_BREACH".to_string()),
            priority: 0,
            due_at: None,
            queue: "procurement".to_string(),
            available_actions: serde_json::json!(["APPROVE", "REJECT"]),
            blocked_reasons: serde_json::json!([]),
            evidence_refs: serde_json::json!([]),
            required: true,
            dedupe_key: digest::match_tolerance_key(&link.match_id),
        },
    )
    .await?;
    Ok(item.work_item_id)
}

/// The WorkItem protocol for resolving a parked match: claim
/// (OPEN → IN_PROGRESS under this command's worker lease), then
/// transition IN_PROGRESS → RESOLVED with the decision recorded.
async fn resolve_item(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    item_id: &Uuid,
    resolution: String,
) -> Result<(), ProcurementError> {
    const WORKER: &str = "match-decide";
    let claimed = workitem::claim(tx, ctx, item_id, WORKER, 60_000).await?;
    workitem::transition(
        tx,
        ctx,
        inv,
        item_id,
        &TransitionSpec {
            to: WorkItemStatus::Resolved,
            worker: Some(claimed.lease.owner.clone()),
            fencing: Some(claimed.lease.fencing),
            resolution: Some(resolution),
            snoozed_until: None,
            blocked_reasons: None,
        },
    )
    .await?;
    Ok(())
}

/// `match.apply` — bind the bill to its PO lines and fund from posted
/// receipt quantity. Inside tolerance → APPLIED + consumptions +
/// `mark_billed`. Outside → PENDING_TOLERANCE + required WorkItem.
pub async fn apply(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &MatchApplySpec,
) -> Result<MatchOutcome, ProcurementError> {
    let entity_id = ctx.entity_id();
    if spec.lines.is_empty() {
        return Err(ProcurementError::forbidden("lines_required"));
    }
    {
        // One match line per bill line — duplicates in one apply would
        // double-charge the same document line. Likewise one match line
        // per order line: every line is planned against the receipt
        // availability read before the apply, so two lines on the same
        // order line would each be funded from the same received
        // quantity.
        let mut seen = std::collections::HashSet::new();
        let mut seen_po_lines = std::collections::HashSet::new();
        for s in &spec.lines {
            if !seen.insert(s.bill_line_id) {
                return Err(ProcurementError::forbidden(format!(
                    "bill_line_duplicated:{}",
                    s.bill_line_id
                )));
            }
            if !seen_po_lines.insert(s.po_line_id) {
                return Err(ProcurementError::forbidden(format!(
                    "po_line_duplicated:{}",
                    s.po_line_id
                )));
            }
        }
    }

    let ctx_ = lock_and_load(tx, &entity_id, &spec.bill_id, &spec.lines).await?;
    let (price_tol, qty_tol) =
        policy::effective_policy(tx, &entity_id, ctx_.bill.book_id.as_ref()).await?;

    let mut plans = Vec::new();
    for (i, s) in spec.lines.iter().enumerate() {
        plans.push(plan_line(i as i32 + 1, s, &ctx_)?);
    }
    let any_breach = plans
        .iter()
        .any(|p| p.tolerance_state(price_tol, qty_tol) == ToleranceState::Breach);

    let match_id = digest::match_identity(&entity_id, &spec.bill_id);
    let status = if any_breach {
        MatchStatus::PendingTolerance
    } else {
        MatchStatus::Applied
    };
    let mut link = MatchLink {
        match_id,
        entity_id,
        bill_id: spec.bill_id,
        header_id: ctx_.bill.header_id,
        book_id: ctx_
            .bill
            .book_id
            .or_else(|| plans.iter().find_map(|p| p.po.book_id)),
        status,
        work_item_id: None,
        event_seq: 0,
        created_command_id: inv.command_id,
        decided_command_id: None,
        decided_by_id: None,
        created_at: None,
        updated_at: None,
        row_version: 1,
    };
    rows::insert_match(tx, &link).await?;

    let mut lines = Vec::new();
    for plan in &plans {
        let line = line_row(
            &entity_id,
            &match_id,
            plan,
            plan.tolerance_state(price_tol, qty_tol),
        );
        rows::insert_match_line(tx, &line).await?;
        lines.push(line);
    }

    if any_breach {
        let wi = open_tolerance_item(tx, ctx, &link, &plans, price_tol, qty_tol).await?;
        rows::set_match_work_item(tx, &match_id, &wi).await?;
        link.work_item_id = Some(wi);
        link.event_seq += 1;
        rows::insert_event(
            tx,
            &MatchEvent {
                event_id: digest::match_event_identity(
                    &inv.command_id,
                    &format!("{match_id}:parked"),
                ),
                entity_id,
                match_id,
                seq: link.event_seq,
                kind: MatchEventKind::Parked,
                detail: Some(serde_json::json!({
                    "work_item_id": wi.to_string(),
                    "price_tolerance_pct": price_tol.to_string(),
                    "qty_tolerance_pct": qty_tol.to_string(),
                })),
                command_id: inv.command_id,
                created_at: None,
            },
        )
        .await?;
        rows::bump_match_seq(tx, &match_id, link.event_seq).await?;
        return Ok(MatchOutcome {
            link,
            lines,
            work_item_id: Some(wi),
        });
    }

    persist_plan(tx, &entity_id, &match_id, &plans, &lines, &inv.command_id).await?;
    let touched_pos = mark_billed(tx, ctx, inv, &spec.bill_id, &plans).await?;
    link.event_seq += 1;
    rows::insert_event(
        tx,
        &MatchEvent {
            event_id: digest::match_event_identity(&inv.command_id, &format!("{match_id}:applied")),
            entity_id,
            match_id,
            seq: link.event_seq,
            kind: MatchEventKind::Applied,
            detail: Some(serde_json::json!({
                "pos": touched_pos.iter().map(|p| p.to_string()).collect::<Vec<_>>(),
                "lines": plans
                    .iter()
                    .map(|p| serde_json::json!({
                        "bill_line_id": p.bill_line.line_id.to_string(),
                        "billed_qty": p.billed_qty.to_string(),
                    }))
                    .collect::<Vec<_>>(),
            })),
            command_id: inv.command_id,
            created_at: None,
        },
    )
    .await?;
    rows::bump_match_seq(tx, &match_id, link.event_seq).await?;
    Ok(MatchOutcome {
        link,
        lines,
        work_item_id: None,
    })
}

/// `match.decide` — the approver's resolution of a parked match.
/// APPROVE re-derives availability under fresh locks and consumes;
/// REJECT terminalizes. Either resolves the required WorkItem.
pub async fn decide(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &MatchDecideSpec,
) -> Result<MatchOutcome, ProcurementError> {
    let entity_id = ctx.entity_id();
    let link = rows::get_match_for_update(tx, &entity_id, &spec.match_id)
        .await?
        .ok_or_else(|| ProcurementError::not_found("proc_match_links", spec.match_id))?;
    if link.status != MatchStatus::PendingTolerance {
        return Err(ProcurementError::forbidden(format!(
            "match_not_pending:{}",
            link.status.as_str()
        )));
    }
    let approve = match spec.decision.trim().to_ascii_uppercase().as_str() {
        "APPROVE" => true,
        "REJECT" => false,
        _ => {
            return Err(ProcurementError::forbidden(format!(
                "decision_invalid:{}",
                spec.decision
            )))
        }
    };
    let wi_id = link
        .work_item_id
        .ok_or_else(|| ProcurementError::dependency("match_missing_work_item"))?;
    let lines = rows::list_match_lines(tx, &link.match_id).await?;

    if !approve {
        // Terminal reject — the bill keeps no consumption; the match
        // row + WorkItem carry the audit.
        resolve_item(
            tx,
            ctx,
            inv,
            &wi_id,
            format!(
                "match rejected: {}",
                spec.reason
                    .clone()
                    .unwrap_or_else(|| "rejected".to_string())
            ),
        )
        .await?;
        let seq = link.event_seq + 1;
        let link = rows::decide_match_row(
            tx,
            &link,
            MatchStatus::Rejected,
            &ctx.principal().id(),
            &inv.command_id,
            seq,
        )
        .await?;
        rows::insert_event(
            tx,
            &MatchEvent {
                event_id: digest::match_event_identity(
                    &inv.command_id,
                    &format!("{}:resolved-reject", link.match_id),
                ),
                entity_id,
                match_id: link.match_id,
                seq,
                kind: MatchEventKind::ResolvedReject,
                detail: Some(serde_json::json!({
                    "reason": spec.reason,
                    "decided_by": ctx.principal().id().to_string(),
                })),
                command_id: inv.command_id,
                created_at: None,
            },
        )
        .await?;
        return Ok(MatchOutcome {
            link,
            lines,
            work_item_id: Some(wi_id),
        });
    }

    // APPROVE — re-derive the plan under fresh locks. The approver's
    // decision accepts the recorded breach; availability is bounded
    // by what the receipts can still fund.
    let bill = rows::get_bill_for_update(tx, &entity_id, &link.bill_id)
        .await?
        .ok_or_else(|| ProcurementError::not_found("ap_bills", link.bill_id))?;
    let bill_lines: HashMap<Uuid, BillLineView> =
        rows::list_bill_lines(tx, &entity_id, &bill.header_id)
            .await?
            .into_iter()
            .map(|l| (l.line_id, l))
            .collect();

    let mut po_ids: Vec<Uuid> = lines.iter().map(|l| l.po_id).collect();
    po_ids.sort();
    po_ids.dedup();
    let mut pos = BTreeMap::new();
    let mut po_lines = BTreeMap::new();
    let mut availability = HashMap::new();
    for po_id in &po_ids {
        pos.insert(
            *po_id,
            rows::get_po_for_update(tx, &entity_id, po_id)
                .await?
                .ok_or_else(|| ProcurementError::not_found("proc_purchase_orders", po_id))?,
        );
        for pl in rows::get_po_lines_for_update(tx, po_id).await? {
            if lines.iter().any(|l| l.po_line_id == pl.po_line_id) {
                let fundable =
                    rows::list_fundable_receipt_lines(tx, &entity_id, &pl.po_line_id).await?;
                let consumed = rows::consumed_per_receipt_line(tx, &pl.po_line_id).await?;
                let mut avail: Availability = HashMap::new();
                for rl in fundable {
                    let used = consumed
                        .get(&rl.receipt_line_id)
                        .copied()
                        .unwrap_or(Decimal::ZERO);
                    avail.insert(rl.receipt_line_id, (rl.clone(), rl.quantity - used));
                }
                availability.insert(pl.po_line_id, avail);
            }
            po_lines.insert(pl.po_line_id, pl);
        }
    }

    let mut new_lines = Vec::new();
    let mut plans = Vec::new();
    for l in &lines {
        let po_line = po_lines
            .get(&l.po_line_id)
            .ok_or_else(|| ProcurementError::not_found("proc_po_lines", l.po_line_id))?
            .clone();
        let po = pos.get(&l.po_id).expect("po locked").clone();
        let bill_line = bill_lines
            .get(&l.bill_line_id)
            .ok_or_else(|| ProcurementError::not_found("bill_line", l.bill_line_id))?
            .clone();
        let avail = availability
            .get(&l.po_line_id)
            .expect("availability loaded");

        // Rebuild allocations: two-way reflows FIFO; three-way honors
        // the recorded proposal against fresh availability.
        let allocations: Vec<(ReceiptLineView, Decimal)> = match l.mode {
            MatchMode::TwoWay => {
                let mut out = Vec::new();
                // Same cap as apply: the PO line's net billable, so a
                // return posted between park and decide shrinks the
                // re-derived consumption.
                let mut remaining = l.declared_qty.min(po_line.billable());
                let mut ordered: Vec<&ReceiptLineView> = avail.values().map(|(rl, _)| rl).collect();
                ordered.sort_by_key(|rl| (rl.receipt_doc_date, rl.receipt_created_at, rl.seq));
                for rl in ordered {
                    if remaining <= Decimal::ZERO {
                        break;
                    }
                    let free = avail
                        .get(&rl.receipt_line_id)
                        .map(|(_, a)| *a)
                        .unwrap_or(Decimal::ZERO);
                    let take = free.min(remaining);
                    if take > Decimal::ZERO {
                        out.push((rl.clone(), take));
                        remaining -= take;
                    }
                }
                out
            }
            MatchMode::ThreeWay => {
                let proposed: Vec<(Uuid, Decimal)> = l
                    .proposed_allocations
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .filter_map(|e| {
                                Some((
                                    e.get("receipt_line_id")?.as_str()?.parse().ok()?,
                                    e.get("qty")?.as_str()?.parse::<Decimal>().ok()?,
                                ))
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                let mut out = Vec::new();
                for (rl_id, q) in proposed {
                    let (rl, free) = avail.get(&rl_id).ok_or_else(|| {
                        ProcurementError::forbidden(format!("receipt_line_unknown:{rl_id}"))
                    })?;
                    if q > *free {
                        return Err(ProcurementError::insufficient_residual(format!(
                            "billable_exceeded:{rl_id}"
                        )));
                    }
                    out.push((rl.clone(), q));
                }
                out
            }
        };
        if l.mode == MatchMode::ThreeWay {
            let asked: Decimal = allocations.iter().map(|(_, q)| *q).sum();
            if asked > po_line.billable() {
                return Err(ProcurementError::insufficient_residual(format!(
                    "billable_exceeded:{}",
                    l.po_line_id
                )));
            }
        }
        let billed: Decimal = allocations.iter().map(|(_, q)| *q).sum();
        if billed <= Decimal::ZERO {
            return Err(ProcurementError::insufficient_residual(format!(
                "billable_exceeded:{}",
                l.po_line_id
            )));
        }
        plans.push(PlanLine {
            seq: l.seq,
            bill_line,
            po,
            po_line,
            mode: l.mode,
            declared_qty: l.declared_qty,
            billed_qty: billed,
            allocations,
        });
        // The re-derived line keeps its identity + origin facts; the
        // billed/variance figures update.
        let plan = plans.last().unwrap();
        let mut nl = l.clone();
        nl.billed_qty = plan.billed_qty;
        nl.qty_variance = plan.qty_variance();
        nl.qty_variance_pct = plan.qty_variance_pct();
        nl.price_variance = plan.price_variance();
        nl.price_variance_pct = plan.price_variance_pct();
        nl.po_basis_amount = plan.po_basis();
        nl.bill_basis_amount = plan.bill_basis();
        nl.tolerance_state = ToleranceState::Breach;
        nl.proposed_allocations = plan.proposed_json();
        rows::update_match_line_amounts(tx, &nl).await?;
        new_lines.push(nl);
    }

    persist_plan(
        tx,
        &entity_id,
        &link.match_id,
        &plans,
        &new_lines,
        &inv.command_id,
    )
    .await?;
    let _touched = mark_billed(tx, ctx, inv, &link.bill_id, &plans).await?;

    resolve_item(
        tx,
        ctx,
        inv,
        &wi_id,
        format!(
            "match approved: variance accepted ({})",
            spec.reason
                .clone()
                .unwrap_or_else(|| "approved".to_string())
        ),
    )
    .await?;
    let seq = link.event_seq + 1;
    let link = rows::decide_match_row(
        tx,
        &link,
        MatchStatus::Applied,
        &ctx.principal().id(),
        &inv.command_id,
        seq,
    )
    .await?;
    rows::insert_event(
        tx,
        &MatchEvent {
            event_id: digest::match_event_identity(
                &inv.command_id,
                &format!("{}:resolved-approve", link.match_id),
            ),
            entity_id,
            match_id: link.match_id,
            seq,
            kind: MatchEventKind::ResolvedApprove,
            detail: Some(serde_json::json!({
                "reason": spec.reason,
                "decided_by": ctx.principal().id().to_string(),
            })),
            command_id: inv.command_id,
            created_at: None,
        },
    )
    .await?;
    Ok(MatchOutcome {
        link,
        lines: new_lines,
        work_item_id: Some(wi_id),
    })
}
