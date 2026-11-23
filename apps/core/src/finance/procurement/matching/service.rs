//! The command surface of `finance::procurement::matching` (O04) —
//! every write is a typed command through `uow::execute`.
//!
//! Capability mapping (the fixed §8.1 vocabulary):
//! - `match.policy.set` → `policy:manage`
//! - `match.apply`, `match.decide` → `bill:approve` (the approve
//!   decision IS the tolerance approval — no silent pass, and an
//!   approver different from the caller is enforced by whoever issues
//!   the key, mirroring the SoD convention in the sibling lanes)
//! - `match.receive` → `journal:post` (it posts the goods-receipt
//!   fold journal — DR inventory / CR GRNI — so it declares the P07
//!   `posting` scope, the only matching command that does)
//! - reads (`match.get`, `match.tie_out`) → `party:read`

use rust_decimal::Decimal;
use uuid::Uuid;

use crate::db::routing::{self, Target};
use crate::db::DbRegistry;
use crate::finance::authorization::{
    open_routing_target, roles::capability, verify_execution_binding, ResolvedExecutionContext,
};
use crate::finance::commands::envelope::{CommandEnvelope, PostingScope};
use crate::finance::commands::types::{BusinessId, HandlerOutcome, NewEffect, OutcomeKind};
use crate::finance::commands::uow;
use crate::finance::commands::uow::Execution;

use super::super::error::ProcurementError;
use super::types::*;
use super::{matcher, policy, rows, stock, tieout};

/// Command-type vocabulary (the `command_type` on receipts).
pub const OP_MATCH_POLICY_SET: &str = "procurement.match.policy.set";
pub const OP_MATCH_APPLY: &str = "procurement.match.apply";
pub const OP_MATCH_DECIDE: &str = "procurement.match.decide";
pub const OP_MATCH_RECEIVE: &str = "procurement.match.receive";

const EFFECT_MATCH: &str = "PROC_MATCH";
const EFFECT_WORK_ITEM: &str = "WORK_ITEM";
const EFFECT_SOURCE_DOC: &str = "INV_SOURCE_DOCUMENT";
const EFFECT_MOVEMENT: &str = "INV_MOVEMENT";

fn require(ctx: &ResolvedExecutionContext, cap: &str) -> Result<(), ProcurementError> {
    if !ctx.has_capability(cap) {
        return Err(ProcurementError::forbidden(format!("capability:{cap}")));
    }
    Ok(())
}

fn envelope(
    ctx: &ResolvedExecutionContext,
    operation: &str,
    idempotency_key: &str,
    payload: serde_json::Value,
    posting: Option<PostingScope>,
) -> CommandEnvelope {
    CommandEnvelope {
        command_type: operation.to_string(),
        contract_version: 1,
        idempotency_key: idempotency_key.to_string(),
        entity_id: ctx.entity_id(),
        book_id: ctx.book_id(),
        target: None,
        payload,
        source_refs: vec![],
        correlation_id: ctx.correlation_id().map(str::to_string),
        causation_id: ctx.causation_id().map(str::to_string),
        approval_id: None,
        policy_revision: None,
        claim_id: None,
        posting,
    }
}

fn effect(kind: &str, key: String, book: Option<Uuid>, result_ref: Option<String>) -> NewEffect {
    NewEffect {
        effect_kind: kind.to_string(),
        effect_key: key,
        target_book_id: book,
        target: result_ref.clone(),
        request_digest: None,
        outcome: OutcomeKind::Succeeded,
        result_ref,
    }
}

fn bid(kind: &str, id: impl std::fmt::Display) -> BusinessId {
    BusinessId {
        kind: kind.to_string(),
        id: id.to_string(),
    }
}

fn money(d: &Decimal) -> serde_json::Value {
    crate::render::format_money(d).into()
}

fn opt_u(v: Option<Uuid>) -> serde_json::Value {
    v.map(|u| u.to_string().into())
        .unwrap_or(serde_json::Value::Null)
}

// ---------------------------------------------------------------------------
// JSON views
// ---------------------------------------------------------------------------

fn link_json(m: &MatchLink) -> serde_json::Value {
    serde_json::json!({
        "match_id": m.match_id.to_string(),
        "entity_id": m.entity_id.to_string(),
        "bill_id": m.bill_id.to_string(),
        "header_id": m.header_id.to_string(),
        "book_id": opt_u(m.book_id),
        "status": m.status.as_str(),
        "work_item_id": opt_u(m.work_item_id),
        "event_seq": m.event_seq,
        "row_version": m.row_version,
    })
}

fn line_json(l: &MatchLine) -> serde_json::Value {
    serde_json::json!({
        "match_line_id": l.match_line_id.to_string(),
        "bill_line_id": l.bill_line_id.to_string(),
        "po_id": l.po_id.to_string(),
        "po_line_id": l.po_line_id.to_string(),
        "seq": l.seq,
        "mode": l.mode.as_str(),
        "declared_qty": l.declared_qty.to_string(),
        "billed_qty": l.billed_qty.to_string(),
        "qty_variance": l.qty_variance.to_string(),
        "qty_variance_pct": l.qty_variance_pct.to_string(),
        "po_unit_price": l.po_unit_price.to_string(),
        "bill_unit_price": l.bill_unit_price.to_string(),
        "price_variance": l.price_variance.to_string(),
        "price_variance_pct": l.price_variance_pct.to_string(),
        "po_basis_amount": money(&l.po_basis_amount),
        "bill_basis_amount": money(&l.bill_basis_amount),
        "tolerance_state": l.tolerance_state.as_str(),
        "row_version": l.row_version,
    })
}

#[allow(dead_code)]
fn consumption_json(c: &MatchConsumption) -> serde_json::Value {
    serde_json::json!({
        "consumption_id": c.consumption_id.to_string(),
        "match_line_id": c.match_line_id.to_string(),
        "receipt_line_id": c.receipt_line_id.to_string(),
        "po_line_id": c.po_line_id.to_string(),
        "seq": c.seq,
        "qty": c.qty.to_string(),
        "unit_price": c.unit_price.to_string(),
        "receipt_value": money(&c.receipt_value),
    })
}

fn policy_json(p: &MatchPolicy) -> serde_json::Value {
    serde_json::json!({
        "policy_id": p.policy_id.to_string(),
        "book_id": if p.book_id == ENTITY_WIDE_BOOK {
            serde_json::Value::Null
        } else {
            p.book_id.to_string().into()
        },
        "revision": p.revision,
        "status": p.status.as_str(),
        "price_tolerance_pct": p.price_tolerance_pct.to_string(),
        "qty_tolerance_pct": p.qty_tolerance_pct.to_string(),
        "row_version": p.row_version,
    })
}

fn match_result(out: &MatchOutcome) -> serde_json::Value {
    serde_json::json!({
        "match": link_json(&out.link),
        "lines": out.lines.iter().map(line_json).collect::<Vec<_>>(),
        "work_item_id": opt_u(out.work_item_id),
    })
}

// ---------------------------------------------------------------------------
// commands
// ---------------------------------------------------------------------------

/// `procurement.match.policy.set` — declare price/qty tolerance for a
/// book (or entity-wide on `None`). `policy:manage`.
pub async fn set_match_policy(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: MatchPolicySpec,
) -> Result<Execution, ProcurementError> {
    require(ctx, capability::POLICY_MANAGE)?;
    let env = envelope(
        ctx,
        OP_MATCH_POLICY_SET,
        idempotency_key,
        serde_json::json!({
            "book_id": opt_u(spec.book_id),
            "price_tolerance_pct": spec.price_tolerance_pct.to_string(),
            "qty_tolerance_pct": spec.qty_tolerance_pct.to_string(),
        }),
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let p = policy::upsert_policy(tx, &inv.context, &inv, &spec)
                .await
                .map_err(ProcurementError::into_command)?;
            Ok(HandlerOutcome {
                outcome: OutcomeKind::Succeeded,
                result: serde_json::json!({ "policy": policy_json(&p) }),
                error_code: None,
                error_reason: None,
                business_ids: vec![bid("PROC_MATCH_POLICY", p.policy_id)],
                effects: vec![effect(
                    EFFECT_MATCH,
                    format!("policy:{}", p.policy_id),
                    spec.book_id,
                    Some(p.policy_id.to_string()),
                )],
                state_before_digest: None,
                state_after_digest: None,
                audit_detail: None,
            })
        })
    })
    .await
    .map_err(ProcurementError::from)
}

/// `procurement.match.apply` — bind a bill's lines to PO lines and
/// fund from posted receipt quantity (2-way FIFO or 3-way explicit).
/// Inside the active policy the match applies with its variance
/// audited; outside it parks behind a required WorkItem.
/// `bill:approve`.
pub async fn apply_match(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: MatchApplySpec,
) -> Result<Execution, ProcurementError> {
    require(ctx, capability::BILL_APPROVE)?;
    let env = envelope(
        ctx,
        OP_MATCH_APPLY,
        idempotency_key,
        serde_json::json!({
            "bill_id": spec.bill_id.to_string(),
            "lines": spec
                .lines
                .iter()
                .map(|l| serde_json::json!({
                    "bill_line_id": l.bill_line_id.to_string(),
                    "po_line_id": l.po_line_id.to_string(),
                    "mode": l.mode.as_str(),
                    "allocations": l
                        .allocations
                        .iter()
                        .map(|a| serde_json::json!({
                            "receipt_line_id": a.receipt_line_id.to_string(),
                            "qty": a.qty.to_string(),
                        }))
                        .collect::<Vec<_>>(),
                }))
                .collect::<Vec<_>>(),
        }),
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let out = matcher::apply(tx, &inv.context, &inv, &spec)
                .await
                .map_err(ProcurementError::into_command)?;
            let mut bids = vec![bid("PROC_MATCH", out.link.match_id)];
            if let Some(wi) = out.work_item_id {
                bids.push(bid("WORK_ITEM", wi));
            }
            let mut effects = vec![effect(
                EFFECT_MATCH,
                format!("match:{}", out.link.match_id),
                out.link.book_id,
                Some(out.link.match_id.to_string()),
            )];
            if let Some(wi) = out.work_item_id {
                effects.push(effect(
                    EFFECT_WORK_ITEM,
                    format!("work_item:{wi}"),
                    out.link.book_id,
                    Some(wi.to_string()),
                ));
            }
            Ok(uow::succeeded(match_result(&out), bids, effects))
        })
    })
    .await
    .map_err(ProcurementError::from)
}

/// `procurement.match.decide` — the approver's explicit resolution of
/// a tolerance-parked match. `bill:approve`.
pub async fn decide_match(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: MatchDecideSpec,
) -> Result<Execution, ProcurementError> {
    require(ctx, capability::BILL_APPROVE)?;
    let env = envelope(
        ctx,
        OP_MATCH_DECIDE,
        idempotency_key,
        serde_json::json!({
            "match_id": spec.match_id.to_string(),
            "decision": spec.decision,
            "reason": spec.reason,
        }),
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let out = matcher::decide(tx, &inv.context, &inv, &spec)
                .await
                .map_err(ProcurementError::into_command)?;
            Ok(uow::succeeded(
                match_result(&out),
                vec![bid("PROC_MATCH", out.link.match_id)],
                vec![effect(
                    EFFECT_MATCH,
                    format!("match:{}", out.link.match_id),
                    out.link.book_id,
                    Some(out.link.match_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(ProcurementError::from)
}

/// `procurement.match.receive` — fold a POSTED goods receipt into
/// stock bound to a `PURCHASE_RECEIPT` source document (DR inventory
/// / CR the offset account), and accrue the lines named in
/// `accrue_only` to their purchase-order line's account (DR line account
/// / CR the offset account). The only matching command that declares
/// a posting scope. `journal:post`.
pub async fn receive_stock(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: StockReceiveSpec,
) -> Result<Execution, ProcurementError> {
    require(ctx, capability::JOURNAL_POST)?;
    let mut payload = serde_json::json!({
        "receipt_id": spec.receipt_id.to_string(),
        "warehouse_id": opt_u(spec.warehouse_id),
        "book_id": spec.book_id.to_string(),
        "accounting_date": spec.accounting_date.to_db_string(),
        "offset_account_number": spec.offset_account_number,
        "lines": spec
            .lines
            .iter()
            .map(|l| serde_json::json!({
                "receipt_line_id": l.receipt_line_id.to_string(),
                "item_id": l.item_id.to_string(),
                "location_id": opt_u(l.location_id),
                "uom": l.uom,
                "unit_cost": l.unit_cost.map(|c| c.to_string()),
            }))
            .collect::<Vec<_>>(),
    });
    // Present only when used, so a command recorded before the field existed
    // still replays under its request digest.
    if !spec.accrue_only.is_empty() {
        payload["accrue_only"] = serde_json::json!(spec
            .accrue_only
            .iter()
            .map(Uuid::to_string)
            .collect::<Vec<_>>());
    }
    let env = envelope(
        ctx,
        OP_MATCH_RECEIVE,
        idempotency_key,
        payload,
        Some(PostingScope {
            accounting_date: spec.accounting_date,
            book_ids: vec![spec.book_id],
        }),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let out = stock::receive_and_accrue(tx, &inv.context, &inv, &spec)
                .await
                .map_err(ProcurementError::into_command)?;
            let mut bids = vec![
                bid("PROC_RECEIPT", out.receipt_id),
                bid("INV_SOURCE_DOCUMENT", out.source_document_id),
            ];
            let mut effects = vec![effect(
                EFFECT_SOURCE_DOC,
                format!("source_document:{}", out.source_document_id),
                Some(spec.book_id),
                Some(out.source_document_id.to_string()),
            )];
            for m in &out.movements {
                bids.push(bid("INV_MOVEMENT", m));
                effects.push(effect(
                    EFFECT_MOVEMENT,
                    format!("movement:{m}"),
                    Some(spec.book_id),
                    Some(m.to_string()),
                ));
            }
            Ok(uow::succeeded(
                serde_json::json!({
                    "receipt_id": out.receipt_id.to_string(),
                    "source_document_id": out.source_document_id.to_string(),
                    "movements": out
                        .movements
                        .iter()
                        .map(|m| m.to_string())
                        .collect::<Vec<_>>(),
                    "bound_lines": out
                        .bound_lines
                        .iter()
                        .map(|(rl, sl)| serde_json::json!({
                            "receipt_line_id": rl.to_string(),
                            "source_line_id": sl.to_string(),
                        }))
                        .collect::<Vec<_>>(),
                    "accrual_journal": out.accrual_journal.as_ref().map(|(id, number)| {
                        serde_json::json!({
                            "journal_id": id.to_string(),
                            "journal_number": number,
                        })
                    }),
                }),
                bids,
                effects,
            ))
        })
    })
    .await
    .map_err(ProcurementError::from)
}

/// Local copy of the sibling lanes' tenant-scoped read helper —
/// parent's `with_tenant_tx` is private to `procurement::service`.
async fn with_tenant_tx<T, F>(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    f: F,
) -> Result<T, ProcurementError>
where
    T: 'static,
    F: 'static
        + Send
        + for<'c> FnOnce(
            &'c sea_orm::DatabaseTransaction,
        ) -> std::pin::Pin<
            Box<dyn std::future::Future<Output = Result<T, ProcurementError>> + Send + 'c>,
        >,
{
    let target: Target = open_routing_target(registry, ctx.route()).await?;
    let owned = ctx.clone();
    routing::with_tenant_connection(registry, target, move |tx| {
        Box::pin(async move {
            verify_execution_binding(tx, &owned)
                .await
                .map_err(ProcurementError::from)?;
            f(tx).await
        })
    })
    .await
}

// ---------------------------------------------------------------------------
// reads
// ---------------------------------------------------------------------------

/// `procurement.match.get` — the match plus its lines and
/// consumptions. `party:read`.
pub async fn get_match(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    match_id: Uuid,
) -> Result<Option<MatchDetail>, ProcurementError> {
    require(ctx, capability::PARTY_READ)?;
    let entity_id = ctx.entity_id();
    with_tenant_tx(registry, ctx, move |tx| {
        Box::pin(async move {
            let Some(link) = rows::get_match(tx, &entity_id, &match_id).await? else {
                return Ok(None);
            };
            let lines = rows::list_match_lines(tx, &match_id).await?;
            let consumptions = rows::list_consumptions(tx, &match_id).await?;
            Ok(Some(MatchDetail {
                link,
                lines,
                consumptions,
            }))
        })
    })
    .await
}

/// `procurement.match.tie_out` — the inventory-accrual↔AP-relief
/// reconciliation for a book's GRNI control account. `party:read`.
pub async fn match_tie_out(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    book_id: Uuid,
    grni_account_number: &str,
) -> Result<MatchTieOut, ProcurementError> {
    require(ctx, capability::PARTY_READ)?;
    let entity_id = ctx.entity_id();
    let grni = grni_account_number.to_string();
    with_tenant_tx(registry, ctx, move |tx| {
        Box::pin(async move { tieout::tie_out(tx, &entity_id, &book_id, &grni).await })
    })
    .await
}
