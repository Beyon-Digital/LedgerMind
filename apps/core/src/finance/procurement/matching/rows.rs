//! Statement-layer persistence for the matching lane. Owns every
//! `proc_match_*` read/write plus the *read-side* access this adapter
//! needs against the sibling lanes' tables (`ap_bills`,
//! `commercial_lines_v2`, `proc_purchase_orders`, `proc_po_lines`,
//! `proc_receipts`/`proc_receipt_lines`, `inv_stock_movements`,
//! `book_journal_lines`). The parent's private `rows`/`rowutil` stay
//! untouched — sibling rows decode into lean views, never get written
//! here (`mark_billed` inside `billing` is the only writer of
//! procurement counters).

use std::collections::HashMap;

use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DatabaseTransaction};
use uuid::Uuid;

use super::super::error::ProcurementError;
use super::rowutil as ru;
use super::types::*;

// ---------------------------------------------------------------------------
// decode
// ---------------------------------------------------------------------------

fn decode_policy(r: &sea_orm::QueryResult) -> Result<MatchPolicy, ProcurementError> {
    Ok(MatchPolicy {
        policy_id: ru::req_uuid(r, "policy_id")?,
        entity_id: ru::req_uuid(r, "entity_id")?,
        book_id: ru::req_uuid(r, "book_id")?,
        revision: ru::req_i64(r, "revision")?,
        status: MatchPolicyStatus::parse(&ru::req_str(r, "status")?)
            .ok_or_else(|| ProcurementError::dependency("policy_status_decode"))?,
        price_tolerance_pct: ru::req_dec(r, "price_tolerance_pct")?,
        qty_tolerance_pct: ru::req_dec(r, "qty_tolerance_pct")?,
        created_command_id: ru::req_uuid(r, "created_command_id")?,
        created_by_id: ru::req_uuid(r, "created_by_id")?,
        created_at: ru::opt_ts(r, "created_at")?,
        row_version: ru::req_i64(r, "row_version")?,
    })
}

const POLICY_COLUMNS: &str = "policy_id::text AS policy_id, entity_id::text AS entity_id, \
     book_id::text AS book_id, revision::text AS revision, status, \
     price_tolerance_pct::text AS price_tolerance_pct, \
     qty_tolerance_pct::text AS qty_tolerance_pct, \
     created_command_id::text AS created_command_id, \
     created_by_id::text AS created_by_id, \
     created_at AS created_at, row_version::text AS row_version";

fn decode_link(r: &sea_orm::QueryResult) -> Result<MatchLink, ProcurementError> {
    Ok(MatchLink {
        match_id: ru::req_uuid(r, "match_id")?,
        entity_id: ru::req_uuid(r, "entity_id")?,
        bill_id: ru::req_uuid(r, "bill_id")?,
        header_id: ru::req_uuid(r, "header_id")?,
        book_id: ru::opt_uuid(r, "book_id")?,
        status: MatchStatus::parse(&ru::req_str(r, "status")?)
            .ok_or_else(|| ProcurementError::dependency("match_status_decode"))?,
        work_item_id: ru::opt_uuid(r, "work_item_id")?,
        event_seq: ru::req_i64(r, "event_seq")?,
        created_command_id: ru::req_uuid(r, "created_command_id")?,
        decided_command_id: ru::opt_uuid(r, "decided_command_id")?,
        decided_by_id: ru::opt_uuid(r, "decided_by_id")?,
        created_at: ru::opt_ts(r, "created_at")?,
        updated_at: ru::opt_ts(r, "updated_at")?,
        row_version: ru::req_i64(r, "row_version")?,
    })
}

const LINK_COLUMNS: &str = "match_id::text AS match_id, entity_id::text AS entity_id, \
     bill_id::text AS bill_id, header_id::text AS header_id, book_id::text AS book_id, \
     status, work_item_id::text AS work_item_id, event_seq::text AS event_seq, \
     created_command_id::text AS created_command_id, \
     decided_command_id::text AS decided_command_id, \
     decided_by_id::text AS decided_by_id, \
     created_at AS created_at, updated_at AS updated_at, \
     row_version::text AS row_version";

fn decode_line(r: &sea_orm::QueryResult) -> Result<MatchLine, ProcurementError> {
    Ok(MatchLine {
        match_line_id: ru::req_uuid(r, "match_line_id")?,
        entity_id: ru::req_uuid(r, "entity_id")?,
        match_id: ru::req_uuid(r, "match_id")?,
        bill_line_id: ru::req_uuid(r, "bill_line_id")?,
        po_id: ru::req_uuid(r, "po_id")?,
        po_line_id: ru::req_uuid(r, "po_line_id")?,
        seq: ru::req_i32(r, "seq")?,
        mode: MatchMode::parse(&ru::req_str(r, "mode")?)
            .ok_or_else(|| ProcurementError::dependency("match_mode_decode"))?,
        declared_qty: ru::req_dec(r, "declared_qty")?,
        billed_qty: ru::req_dec(r, "billed_qty")?,
        qty_variance: ru::req_dec(r, "qty_variance")?,
        qty_variance_pct: ru::req_dec(r, "qty_variance_pct")?,
        po_unit_price: ru::req_dec(r, "po_unit_price")?,
        bill_unit_price: ru::req_dec(r, "bill_unit_price")?,
        price_variance: ru::req_dec(r, "price_variance")?,
        price_variance_pct: ru::req_dec(r, "price_variance_pct")?,
        po_basis_amount: ru::req_dec(r, "po_basis_amount")?,
        bill_basis_amount: ru::req_dec(r, "bill_basis_amount")?,
        tolerance_state: ToleranceState::parse(&ru::req_str(r, "tolerance_state")?)
            .ok_or_else(|| ProcurementError::dependency("tolerance_state_decode"))?,
        proposed_allocations: ru::opt_json(r, "proposed_allocations")?
            .unwrap_or(serde_json::Value::Null),
        row_version: ru::req_i64(r, "row_version")?,
    })
}

const LINE_COLUMNS: &str = "match_line_id::text AS match_line_id, entity_id::text AS entity_id, \
     match_id::text AS match_id, bill_line_id::text AS bill_line_id, po_id::text AS po_id, \
     po_line_id::text AS po_line_id, seq::text AS seq, mode, \
     declared_qty::text AS declared_qty, billed_qty::text AS billed_qty, \
     qty_variance::text AS qty_variance, qty_variance_pct::text AS qty_variance_pct, \
     po_unit_price::text AS po_unit_price, bill_unit_price::text AS bill_unit_price, \
     price_variance::text AS price_variance, price_variance_pct::text AS price_variance_pct, \
     po_basis_amount::text AS po_basis_amount, bill_basis_amount::text AS bill_basis_amount, \
     tolerance_state, proposed_allocations::text AS proposed_allocations, \
     row_version::text AS row_version";

fn decode_consumption(r: &sea_orm::QueryResult) -> Result<MatchConsumption, ProcurementError> {
    Ok(MatchConsumption {
        consumption_id: ru::req_uuid(r, "consumption_id")?,
        entity_id: ru::req_uuid(r, "entity_id")?,
        match_id: ru::req_uuid(r, "match_id")?,
        match_line_id: ru::req_uuid(r, "match_line_id")?,
        receipt_line_id: ru::req_uuid(r, "receipt_line_id")?,
        po_line_id: ru::req_uuid(r, "po_line_id")?,
        seq: ru::req_i32(r, "seq")?,
        qty: ru::req_dec(r, "qty")?,
        unit_price: ru::req_dec(r, "unit_price")?,
        receipt_value: ru::req_dec(r, "receipt_value")?,
        created_command_id: ru::req_uuid(r, "created_command_id")?,
        created_at: ru::opt_ts(r, "created_at")?,
    })
}

const CONSUMPTION_COLUMNS: &str = "consumption_id::text AS consumption_id, \
     entity_id::text AS entity_id, match_id::text AS match_id, \
     match_line_id::text AS match_line_id, receipt_line_id::text AS receipt_line_id, \
     po_line_id::text AS po_line_id, seq::text AS seq, qty::text AS qty, \
     unit_price::text AS unit_price, receipt_value::text AS receipt_value, \
     created_command_id::text AS created_command_id, created_at AS created_at";

fn decode_bill(r: &sea_orm::QueryResult) -> Result<BillView, ProcurementError> {
    Ok(BillView {
        bill_id: ru::req_uuid(r, "bill_id")?,
        entity_id: ru::req_uuid(r, "entity_id")?,
        header_id: ru::req_uuid(r, "header_id")?,
        party_id: ru::req_uuid(r, "party_id")?,
        book_id: ru::opt_uuid(r, "book_id")?,
        lifecycle: crate::finance::payables::types::BillLifecycle::parse(&ru::req_str(
            r,
            "lifecycle",
        )?)
        .ok_or_else(|| ProcurementError::dependency("bill_lifecycle_decode"))?,
        currency: ru::req_str(r, "currency")?,
        declared_total: ru::req_dec(r, "declared_total")?,
        row_version: ru::req_i64(r, "row_version")?,
    })
}

fn decode_bill_line(r: &sea_orm::QueryResult) -> Result<BillLineView, ProcurementError> {
    Ok(BillLineView {
        line_id: ru::req_uuid(r, "line_id")?,
        header_id: ru::req_uuid(r, "header_id")?,
        ordinal: ru::req_i32(r, "ordinal")?,
        quantity: ru::req_dec(r, "quantity")?,
        unit_price: ru::req_dec(r, "unit_price")?,
        net_amount: ru::req_dec(r, "net_amount")?,
        extended: ru::req_dec(r, "extended")?,
        account_id: ru::opt_uuid(r, "account_id")?,
        source_line_ref: ru::opt_str(r, "source_line_ref")?,
        description: ru::req_str(r, "description")?,
    })
}

fn decode_po(r: &sea_orm::QueryResult) -> Result<PoView, ProcurementError> {
    Ok(PoView {
        po_id: ru::req_uuid(r, "po_id")?,
        entity_id: ru::req_uuid(r, "entity_id")?,
        book_id: ru::opt_uuid(r, "book_id")?,
        party_id: ru::req_uuid(r, "party_id")?,
        budget_id: ru::opt_uuid(r, "budget_id")?,
        currency: ru::req_str(r, "currency")?,
        lifecycle: super::super::types::PoLifecycle::parse(&ru::req_str(r, "lifecycle")?)
            .ok_or_else(|| ProcurementError::dependency("po_lifecycle_decode"))?,
        billing_state: super::super::types::BillingState::parse(&ru::req_str(r, "billing_state")?)
            .ok_or_else(|| ProcurementError::dependency("billing_state_decode"))?,
    })
}

fn decode_po_line(r: &sea_orm::QueryResult) -> Result<PoLineView, ProcurementError> {
    Ok(PoLineView {
        po_line_id: ru::req_uuid(r, "po_line_id")?,
        entity_id: ru::req_uuid(r, "entity_id")?,
        po_id: ru::req_uuid(r, "po_id")?,
        seq: ru::req_i32(r, "seq")?,
        line_kind: super::super::types::LineKind::parse(&ru::req_str(r, "line_kind")?)
            .ok_or_else(|| ProcurementError::dependency("line_kind_decode"))?,
        ordered_qty: ru::req_dec(r, "ordered_qty")?,
        unit_price: ru::req_dec(r, "unit_price")?,
        received_qty: ru::req_dec(r, "received_qty")?,
        returned_qty: ru::req_dec(r, "returned_qty")?,
        billed_qty: ru::req_dec(r, "billed_qty")?,
        cancelled_qty: ru::req_dec(r, "cancelled_qty")?,
    })
}

fn decode_receipt(r: &sea_orm::QueryResult) -> Result<ReceiptView, ProcurementError> {
    Ok(ReceiptView {
        receipt_id: ru::req_uuid(r, "receipt_id")?,
        entity_id: ru::req_uuid(r, "entity_id")?,
        po_id: ru::req_uuid(r, "po_id")?,
        doc_kind: super::super::types::ReceiptDocKind::parse(&ru::req_str(r, "doc_kind")?)
            .ok_or_else(|| ProcurementError::dependency("doc_kind_decode"))?,
        lifecycle: super::super::types::ReceiptLifecycle::parse(&ru::req_str(r, "lifecycle")?)
            .ok_or_else(|| ProcurementError::dependency("receipt_lifecycle_decode"))?,
        doc_date: ru::req_date(r, "doc_date")?,
        created_at: ru::opt_ts(r, "created_at")?,
    })
}

fn decode_receipt_line(r: &sea_orm::QueryResult) -> Result<ReceiptLineView, ProcurementError> {
    Ok(ReceiptLineView {
        receipt_line_id: ru::req_uuid(r, "receipt_line_id")?,
        entity_id: ru::req_uuid(r, "entity_id")?,
        receipt_id: ru::req_uuid(r, "receipt_id")?,
        po_line_id: ru::req_uuid(r, "po_line_id")?,
        seq: ru::req_i32(r, "seq")?,
        kind: super::super::types::ReceiptLineKind::parse(&ru::req_str(r, "kind")?)
            .ok_or_else(|| ProcurementError::dependency("receipt_line_kind_decode"))?,
        quantity: ru::req_dec(r, "quantity")?,
        unit_price: ru::req_dec(r, "unit_price")?,
        value_amount: ru::req_dec(r, "value_amount")?,
        receipt_doc_date: ru::req_date(r, "receipt_doc_date")?,
        receipt_created_at: ru::opt_ts(r, "receipt_created_at")?,
        receipt_lifecycle: super::super::types::ReceiptLifecycle::parse(&ru::req_str(
            r,
            "receipt_lifecycle",
        )?)
        .ok_or_else(|| ProcurementError::dependency("receipt_lifecycle_decode"))?,
    })
}

// ---------------------------------------------------------------------------
// policies
// ---------------------------------------------------------------------------

/// The ACTIVE policy for (entity, book scope) — `ENTITY_WIDE_BOOK`
/// covers entity-wide rows.
pub async fn get_active_policy(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    book_key: &Uuid,
) -> Result<Option<MatchPolicy>, ProcurementError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "SELECT {POLICY_COLUMNS} FROM proc_match_policies \
                 WHERE entity_id = $1::uuid AND book_id = $2::uuid AND status = 'ACTIVE'"
            ),
            vec![entity_id.to_string().into(), book_key.to_string().into()],
        ))
        .await?;
    row.as_ref().map(decode_policy).transpose()
}

/// Supersede the ACTIVE row for a scope; returns its next revision.
pub async fn supersede_active_policy(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    book_key: &Uuid,
) -> Result<i64, ProcurementError> {
    let row = tx
        .query_one(ru::stmt(
            "UPDATE proc_match_policies SET status = 'SUPERSEDED', row_version = row_version + 1 \
             WHERE entity_id = $1::uuid AND book_id = $2::uuid AND status = 'ACTIVE' \
             RETURNING revision::text AS revision",
            vec![entity_id.to_string().into(), book_key.to_string().into()],
        ))
        .await?;
    Ok(match row {
        Some(r) => ru::req_i64(&r, "revision")? + 1,
        None => 1,
    })
}

pub async fn insert_policy(
    tx: &DatabaseTransaction,
    p: &MatchPolicy,
) -> Result<(), ProcurementError> {
    tx.execute(ru::stmt(
        "INSERT INTO proc_match_policies (policy_id, entity_id, book_id, revision, status, \
         price_tolerance_pct, qty_tolerance_pct, created_command_id, created_by_id) \
         VALUES ($1::uuid, $2::uuid, $3::uuid, $4, $5, $6::numeric, $7::numeric, $8::uuid, $9::uuid) \
         ON CONFLICT (policy_id) DO NOTHING",
        vec![
            p.policy_id.to_string().into(),
            p.entity_id.to_string().into(),
            p.book_id.to_string().into(),
            p.revision.into(),
            p.status.as_str().into(),
            p.price_tolerance_pct.to_string().into(),
            p.qty_tolerance_pct.to_string().into(),
            p.created_command_id.to_string().into(),
            p.created_by_id.to_string().into(),
        ],
    ))
    .await?;
    Ok(())
}

// ---------------------------------------------------------------------------
// match links / lines / consumptions / events
// ---------------------------------------------------------------------------

pub async fn insert_match(tx: &DatabaseTransaction, m: &MatchLink) -> Result<(), ProcurementError> {
    tx.execute(ru::stmt(
        "INSERT INTO proc_match_links (match_id, entity_id, bill_id, header_id, book_id, \
         status, work_item_id, event_seq, created_command_id, decided_command_id, decided_by_id) \
         VALUES ($1::uuid, $2::uuid, $3::uuid, $4::uuid, $5::uuid, $6, $7::uuid, $8, $9::uuid, \
         $10::uuid, $11::uuid) \
         ON CONFLICT (match_id) DO NOTHING",
        vec![
            m.match_id.to_string().into(),
            m.entity_id.to_string().into(),
            m.bill_id.to_string().into(),
            m.header_id.to_string().into(),
            m.book_id.map(|b| b.to_string()).into(),
            m.status.as_str().into(),
            m.work_item_id.map(|w| w.to_string()).into(),
            m.event_seq.into(),
            m.created_command_id.to_string().into(),
            m.decided_command_id.map(|u| u.to_string()).into(),
            m.decided_by_id.map(|u| u.to_string()).into(),
        ],
    ))
    .await?;
    Ok(())
}

pub async fn get_match_for_update(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    match_id: &Uuid,
) -> Result<Option<MatchLink>, ProcurementError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "SELECT {LINK_COLUMNS} FROM proc_match_links \
                 WHERE entity_id = $1::uuid AND match_id = $2::uuid FOR UPDATE"
            ),
            vec![entity_id.to_string().into(), match_id.to_string().into()],
        ))
        .await?;
    row.as_ref().map(decode_link).transpose()
}

/// Read-only match load (the `get` path takes no lock).
pub async fn get_match(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    match_id: &Uuid,
) -> Result<Option<MatchLink>, ProcurementError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "SELECT {LINK_COLUMNS} FROM proc_match_links \
                 WHERE entity_id = $1::uuid AND match_id = $2::uuid"
            ),
            vec![entity_id.to_string().into(), match_id.to_string().into()],
        ))
        .await?;
    row.as_ref().map(decode_link).transpose()
}

/// The single match a bill ever carries (UNIQUE entity+bill).
pub async fn get_match_by_bill(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    bill_id: &Uuid,
) -> Result<Option<MatchLink>, ProcurementError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "SELECT {LINK_COLUMNS} FROM proc_match_links \
                 WHERE entity_id = $1::uuid AND bill_id = $2::uuid"
            ),
            vec![entity_id.to_string().into(), bill_id.to_string().into()],
        ))
        .await?;
    row.as_ref().map(decode_link).transpose()
}

/// Decide-time state move + decision stamps.
pub async fn decide_match_row(
    tx: &DatabaseTransaction,
    m: &MatchLink,
    status: MatchStatus,
    decided_by: &Uuid,
    command_id: &Uuid,
    seq: i64,
) -> Result<MatchLink, ProcurementError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "UPDATE proc_match_links SET status = $3, work_item_id = $4::uuid, \
                 event_seq = $5, decided_command_id = $6::uuid, decided_by_id = $7::uuid, \
                 row_version = row_version + 1 \
                 WHERE match_id = $1::uuid AND row_version = $2 \
                 RETURNING {LINK_COLUMNS}"
            ),
            vec![
                m.match_id.to_string().into(),
                m.row_version.into(),
                status.as_str().into(),
                m.work_item_id.map(|w| w.to_string()).into(),
                seq.into(),
                command_id.to_string().into(),
                decided_by.to_string().into(),
            ],
        ))
        .await?;
    match row {
        Some(r) => decode_link(&r),
        None => Err(ProcurementError::dependency("match_row_version_conflict")),
    }
}

/// Attach the parked WorkItem id (apply path — status unchanged).
pub async fn set_match_work_item(
    tx: &DatabaseTransaction,
    match_id: &Uuid,
    work_item_id: &Uuid,
) -> Result<(), ProcurementError> {
    tx.execute(ru::stmt(
        "UPDATE proc_match_links SET work_item_id = $2::uuid, \
         row_version = row_version + 1 \
         WHERE match_id = $1::uuid AND work_item_id IS NULL",
        vec![match_id.to_string().into(), work_item_id.to_string().into()],
    ))
    .await?;
    Ok(())
}

/// Advance `event_seq` (the guard bumps row_version with it — the
/// update carries both so the trigger sees a clean +1).
pub async fn bump_match_seq(
    tx: &DatabaseTransaction,
    match_id: &Uuid,
    seq: i64,
) -> Result<(), ProcurementError> {
    tx.execute(ru::stmt(
        "UPDATE proc_match_links SET event_seq = $2, row_version = row_version + 1 \
         WHERE match_id = $1::uuid",
        vec![match_id.to_string().into(), seq.into()],
    ))
    .await?;
    Ok(())
}

pub async fn insert_match_line(
    tx: &DatabaseTransaction,
    l: &MatchLine,
) -> Result<(), ProcurementError> {
    tx.execute(ru::stmt(
        "INSERT INTO proc_match_lines (match_line_id, entity_id, match_id, bill_line_id, \
         po_id, po_line_id, seq, mode, declared_qty, billed_qty, qty_variance, \
         qty_variance_pct, po_unit_price, bill_unit_price, price_variance, \
         price_variance_pct, po_basis_amount, bill_basis_amount, tolerance_state, \
         proposed_allocations) \
         VALUES ($1::uuid, $2::uuid, $3::uuid, $4::uuid, $5::uuid, $6::uuid, $7, $8, \
         $9::numeric, $10::numeric, $11::numeric, $12::numeric, $13::numeric, $14::numeric, \
         $15::numeric, $16::numeric, $17::numeric, $18::numeric, $19, $20::jsonb)",
        vec![
            l.match_line_id.to_string().into(),
            l.entity_id.to_string().into(),
            l.match_id.to_string().into(),
            l.bill_line_id.to_string().into(),
            l.po_id.to_string().into(),
            l.po_line_id.to_string().into(),
            l.seq.into(),
            l.mode.as_str().into(),
            l.declared_qty.to_string().into(),
            l.billed_qty.to_string().into(),
            l.qty_variance.to_string().into(),
            l.qty_variance_pct.to_string().into(),
            l.po_unit_price.to_string().into(),
            l.bill_unit_price.to_string().into(),
            l.price_variance.to_string().into(),
            l.price_variance_pct.to_string().into(),
            l.po_basis_amount.to_string().into(),
            l.bill_basis_amount.to_string().into(),
            l.tolerance_state.as_str().into(),
            l.proposed_allocations.to_string().into(),
        ],
    ))
    .await?;
    Ok(())
}

/// Approver-resolution re-derivation writes the realized billed/
/// variance figures (origin facts are guarded write-once).
pub async fn update_match_line_amounts(
    tx: &DatabaseTransaction,
    l: &MatchLine,
) -> Result<(), ProcurementError> {
    let n = tx
        .execute(ru::stmt(
            "UPDATE proc_match_lines SET billed_qty = $3::numeric, \
             qty_variance = $4::numeric, qty_variance_pct = $5::numeric, \
             price_variance = $6::numeric, price_variance_pct = $7::numeric, \
             po_basis_amount = $8::numeric, bill_basis_amount = $9::numeric, \
             tolerance_state = $10, proposed_allocations = $11::jsonb, \
             row_version = row_version + 1 \
             WHERE match_line_id = $1::uuid AND row_version = $2",
            vec![
                l.match_line_id.to_string().into(),
                l.row_version.into(),
                l.billed_qty.to_string().into(),
                l.qty_variance.to_string().into(),
                l.qty_variance_pct.to_string().into(),
                l.price_variance.to_string().into(),
                l.price_variance_pct.to_string().into(),
                l.po_basis_amount.to_string().into(),
                l.bill_basis_amount.to_string().into(),
                l.tolerance_state.as_str().into(),
                l.proposed_allocations.to_string().into(),
            ],
        ))
        .await?;
    if n.rows_affected() != 1 {
        return Err(ProcurementError::dependency(
            "match_line_row_version_conflict",
        ));
    }
    Ok(())
}

pub async fn list_match_lines(
    tx: &DatabaseTransaction,
    match_id: &Uuid,
) -> Result<Vec<MatchLine>, ProcurementError> {
    let rows = tx
        .query_all(ru::stmt(
            &format!(
                "SELECT {LINE_COLUMNS} FROM proc_match_lines \
                 WHERE match_id = $1::uuid ORDER BY seq"
            ),
            vec![match_id.to_string().into()],
        ))
        .await?;
    rows.iter().map(decode_line).collect()
}

pub async fn insert_consumption(
    tx: &DatabaseTransaction,
    c: &MatchConsumption,
) -> Result<(), ProcurementError> {
    tx.execute(ru::stmt(
        "INSERT INTO proc_match_consumptions (consumption_id, entity_id, match_id, \
         match_line_id, receipt_line_id, po_line_id, seq, qty, unit_price, receipt_value, \
         created_command_id) \
         VALUES ($1::uuid, $2::uuid, $3::uuid, $4::uuid, $5::uuid, $6::uuid, $7, \
         $8::numeric, $9::numeric, $10::numeric, $11::uuid)",
        vec![
            c.consumption_id.to_string().into(),
            c.entity_id.to_string().into(),
            c.match_id.to_string().into(),
            c.match_line_id.to_string().into(),
            c.receipt_line_id.to_string().into(),
            c.po_line_id.to_string().into(),
            c.seq.into(),
            c.qty.to_string().into(),
            c.unit_price.to_string().into(),
            c.receipt_value.to_string().into(),
            c.created_command_id.to_string().into(),
        ],
    ))
    .await?;
    Ok(())
}

pub async fn list_consumptions(
    tx: &DatabaseTransaction,
    match_id: &Uuid,
) -> Result<Vec<MatchConsumption>, ProcurementError> {
    let rows = tx
        .query_all(ru::stmt(
            &format!(
                "SELECT {CONSUMPTION_COLUMNS} FROM proc_match_consumptions \
                 WHERE match_id = $1::uuid ORDER BY seq"
            ),
            vec![match_id.to_string().into()],
        ))
        .await?;
    rows.iter().map(decode_consumption).collect()
}

/// Consumed quantity per receipt line of one PO line — the
/// availability bound a new match computes against. Called under the
/// PO-line `FOR UPDATE` locks the caller already holds.
pub async fn consumed_per_receipt_line(
    tx: &DatabaseTransaction,
    po_line_id: &Uuid,
) -> Result<HashMap<Uuid, Decimal>, ProcurementError> {
    let rows = tx
        .query_all(ru::stmt(
            "SELECT rl.receipt_line_id::text AS receipt_line_id, \
             COALESCE(SUM(c.qty),0)::text AS qty \
             FROM proc_receipt_lines rl \
             LEFT JOIN proc_match_consumptions c \
               ON c.receipt_line_id = rl.receipt_line_id \
             WHERE rl.po_line_id = $1::uuid \
             GROUP BY rl.receipt_line_id",
            vec![po_line_id.to_string().into()],
        ))
        .await?;
    let mut map = HashMap::new();
    for r in &rows {
        map.insert(ru::req_uuid(r, "receipt_line_id")?, ru::req_dec(r, "qty")?);
    }
    Ok(map)
}

pub async fn insert_event(
    tx: &DatabaseTransaction,
    e: &MatchEvent,
) -> Result<(), ProcurementError> {
    tx.execute(ru::stmt(
        "INSERT INTO proc_match_events (event_id, entity_id, match_id, seq, kind, detail, command_id) \
         VALUES ($1::uuid, $2::uuid, $3::uuid, $4, $5, $6::jsonb, $7::uuid)",
        vec![
            e.event_id.to_string().into(),
            e.entity_id.to_string().into(),
            e.match_id.to_string().into(),
            e.seq.into(),
            e.kind.as_str().into(),
            e.detail
                .clone()
                .unwrap_or(serde_json::Value::Null)
                .to_string()
                .into(),
            e.command_id.to_string().into(),
        ],
    ))
    .await?;
    Ok(())
}

#[allow(dead_code)]
pub async fn list_events(
    tx: &DatabaseTransaction,
    match_id: &Uuid,
) -> Result<Vec<MatchEvent>, ProcurementError> {
    let rows = tx
        .query_all(ru::stmt(
            "SELECT event_id::text AS event_id, entity_id::text AS entity_id, \
             match_id::text AS match_id, seq::text AS seq, kind, \
             detail::text AS detail, command_id::text AS command_id, \
             created_at AS created_at \
             FROM proc_match_events WHERE match_id = $1::uuid \
             ORDER BY proc_match_events.seq",
            vec![match_id.to_string().into()],
        ))
        .await?;
    rows.iter()
        .map(|r| {
            Ok(MatchEvent {
                event_id: ru::req_uuid(r, "event_id")?,
                entity_id: ru::req_uuid(r, "entity_id")?,
                match_id: ru::req_uuid(r, "match_id")?,
                seq: ru::req_i64(r, "seq")?,
                kind: MatchEventKind::parse(&ru::req_str(r, "kind")?)
                    .ok_or_else(|| ProcurementError::dependency("match_event_kind_decode"))?,
                detail: ru::opt_json(r, "detail")?,
                command_id: ru::req_uuid(r, "command_id")?,
                created_at: ru::opt_ts(r, "created_at")?,
            })
        })
        .collect()
}

// ---------------------------------------------------------------------------
// sibling-lane reads (never writes)
// ---------------------------------------------------------------------------

/// The C04 bill row — locked so two applies on the same bill
/// serialize on it before the PO-line locks.
pub async fn get_bill_for_update(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    bill_id: &Uuid,
) -> Result<Option<BillView>, ProcurementError> {
    let row = tx
        .query_one(ru::stmt(
            "SELECT bill_id::text AS bill_id, entity_id::text AS entity_id, \
             header_id::text AS header_id, party_id::text AS party_id, book_id::text AS book_id, \
             lifecycle, currency, declared_total::text AS declared_total, \
             row_version::text AS row_version \
             FROM ap_bills WHERE entity_id = $1::uuid AND bill_id = $2::uuid FOR UPDATE",
            vec![entity_id.to_string().into(), bill_id.to_string().into()],
        ))
        .await?;
    row.as_ref().map(decode_bill).transpose()
}

/// The bill document's lines (`commercial_lines_v2`).
pub async fn list_bill_lines(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    header_id: &Uuid,
) -> Result<Vec<BillLineView>, ProcurementError> {
    let rows = tx
        .query_all(ru::stmt(
            "SELECT line_id::text AS line_id, header_id::text AS header_id, \
             ordinal::text AS ordinal, quantity::text AS quantity, \
             unit_price::text AS unit_price, net_amount::text AS net_amount, \
             extended::text AS extended, account_id::text AS account_id, \
             source_line_ref, description \
             FROM commercial_lines_v2 \
             WHERE entity_id = $1::uuid AND header_id = $2::uuid \
             ORDER BY commercial_lines_v2.ordinal",
            vec![entity_id.to_string().into(), header_id.to_string().into()],
        ))
        .await?;
    rows.iter().map(decode_bill_line).collect()
}

/// PO row `FOR UPDATE` — the aggregate lock the P07 ordering takes
/// before its lines.
pub async fn get_po_for_update(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    po_id: &Uuid,
) -> Result<Option<PoView>, ProcurementError> {
    let row = tx
        .query_one(ru::stmt(
            "SELECT po_id::text AS po_id, entity_id::text AS entity_id, \
             book_id::text AS book_id, party_id::text AS party_id, \
             budget_id::text AS budget_id, currency, lifecycle, billing_state \
             FROM proc_purchase_orders \
             WHERE entity_id = $1::uuid AND po_id = $2::uuid FOR UPDATE",
            vec![entity_id.to_string().into(), po_id.to_string().into()],
        ))
        .await?;
    row.as_ref().map(decode_po).transpose()
}

/// Unlocked PO-line read used only to resolve `po_line_id → po_id`
/// before the sorted `FOR UPDATE` locks land.
pub async fn find_po_line(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    po_line_id: &Uuid,
) -> Result<Option<PoLineView>, ProcurementError> {
    let row = tx
        .query_one(ru::stmt(
            "SELECT po_line_id::text AS po_line_id, entity_id::text AS entity_id, \
             po_id::text AS po_id, seq::text AS seq, line_kind, ordered_qty::text AS ordered_qty, \
             unit_price::text AS unit_price, received_qty::text AS received_qty, \
             returned_qty::text AS returned_qty, billed_qty::text AS billed_qty, \
             cancelled_qty::text AS cancelled_qty \
             FROM proc_po_lines WHERE entity_id = $1::uuid AND po_line_id = $2::uuid",
            vec![entity_id.to_string().into(), po_line_id.to_string().into()],
        ))
        .await?;
    row.as_ref().map(decode_po_line).transpose()
}

/// A PO's lines `FOR UPDATE`, ordered by `po_line_id` — the
/// serialization point every concurrent match against the same lines
/// contends on.
pub async fn get_po_lines_for_update(
    tx: &DatabaseTransaction,
    po_id: &Uuid,
) -> Result<Vec<PoLineView>, ProcurementError> {
    let rows = tx
        .query_all(ru::stmt(
            "SELECT po_line_id::text AS po_line_id, entity_id::text AS entity_id, \
             po_id::text AS po_id, seq::text AS seq, line_kind, ordered_qty::text AS ordered_qty, \
             unit_price::text AS unit_price, received_qty::text AS received_qty, \
             returned_qty::text AS returned_qty, billed_qty::text AS billed_qty, \
             cancelled_qty::text AS cancelled_qty \
             FROM proc_po_lines WHERE po_id = $1::uuid ORDER BY po_line_id FOR UPDATE",
            vec![po_id.to_string().into()],
        ))
        .await?;
    rows.iter().map(decode_po_line).collect()
}

/// The POSTED receipt lines funding a PO line (goods + service
/// acceptances), in FIFO order: oldest document date, then receipt
/// insert order, then line seq.
pub async fn list_fundable_receipt_lines(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    po_line_id: &Uuid,
) -> Result<Vec<ReceiptLineView>, ProcurementError> {
    let rows = tx
        .query_all(ru::stmt(
            "SELECT rl.receipt_line_id::text AS receipt_line_id, \
             rl.entity_id::text AS entity_id, rl.receipt_id::text AS receipt_id, \
             rl.po_line_id::text AS po_line_id, rl.seq::text AS seq, rl.kind, \
             rl.quantity::text AS quantity, rl.unit_price::text AS unit_price, \
             rl.value_amount::text AS value_amount, \
             r.doc_date::text AS receipt_doc_date, r.created_at AS receipt_created_at, \
             r.lifecycle AS receipt_lifecycle \
             FROM proc_receipt_lines rl \
             JOIN proc_receipts r ON r.receipt_id = rl.receipt_id \
             WHERE rl.entity_id = $1::uuid AND rl.po_line_id = $2::uuid \
               AND r.doc_kind = 'RECEIPT' AND r.lifecycle = 'POSTED' \
               AND rl.kind IN ('GOODS_RECEIPT','SERVICE_ACCEPTANCE') \
             ORDER BY r.doc_date, r.created_at, rl.seq",
            vec![entity_id.to_string().into(), po_line_id.to_string().into()],
        ))
        .await?;
    rows.iter().map(decode_receipt_line).collect()
}

/// Receipt header `FOR UPDATE` — the receive adapter's aggregate lock.
pub async fn get_receipt_for_update(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    receipt_id: &Uuid,
) -> Result<Option<ReceiptView>, ProcurementError> {
    crate::finance::inventory::lock_trace::note(
        crate::finance::inventory::lock_trace::LockEvent::Header {
            table: "proc_receipts",
            id: *receipt_id,
        },
    );
    let row = tx
        .query_one(ru::stmt(
            "SELECT receipt_id::text AS receipt_id, entity_id::text AS entity_id, \
             po_id::text AS po_id, doc_kind, lifecycle, doc_date::text AS doc_date, \
             created_at AS created_at \
             FROM proc_receipts \
             WHERE entity_id = $1::uuid AND receipt_id = $2::uuid FOR UPDATE",
            vec![entity_id.to_string().into(), receipt_id.to_string().into()],
        ))
        .await?;
    row.as_ref().map(decode_receipt).transpose()
}

/// Every line on a receipt document (the receive adapter's coverage
/// check).
pub async fn list_receipt_lines(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    receipt_id: &Uuid,
) -> Result<Vec<ReceiptLineView>, ProcurementError> {
    let rows = tx
        .query_all(ru::stmt(
            "SELECT rl.receipt_line_id::text AS receipt_line_id, \
             rl.entity_id::text AS entity_id, rl.receipt_id::text AS receipt_id, \
             rl.po_line_id::text AS po_line_id, rl.seq::text AS seq, rl.kind, \
             rl.quantity::text AS quantity, rl.unit_price::text AS unit_price, \
             rl.value_amount::text AS value_amount, \
             r.doc_date::text AS receipt_doc_date, r.created_at AS receipt_created_at, \
             r.lifecycle AS receipt_lifecycle \
             FROM proc_receipt_lines rl \
             JOIN proc_receipts r ON r.receipt_id = rl.receipt_id \
             WHERE rl.entity_id = $1::uuid AND rl.receipt_id = $2::uuid \
             ORDER BY rl.seq",
            vec![entity_id.to_string().into(), receipt_id.to_string().into()],
        ))
        .await?;
    rows.iter().map(decode_receipt_line).collect()
}

/// A bound movement already exists for this source line — the receive
/// adapter's cross-command dedupe.
pub async fn movement_for_source_line(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    source_line_id: &Uuid,
) -> Result<Option<Uuid>, ProcurementError> {
    let row = tx
        .query_one(ru::stmt(
            "SELECT movement_id::text AS movement_id FROM inv_stock_movements \
             WHERE entity_id = $1::uuid AND source_line_id = $2::uuid",
            vec![
                entity_id.to_string().into(),
                source_line_id.to_string().into(),
            ],
        ))
        .await?;
    match row {
        Some(r) => Ok(Some(ru::req_uuid(&r, "movement_id")?)),
        None => Ok(None),
    }
}

// ---------------------------------------------------------------------------
// tie-out reads
// ---------------------------------------------------------------------------

/// Σ value_amount over the PO book's posted goods-receipt lines minus
/// posted return lines — the receipt-side accrual the match ledger
/// reconciles.
pub async fn accrued_receipt_value(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    book_id: &Uuid,
) -> Result<Decimal, ProcurementError> {
    let row = tx
        .query_one(ru::stmt(
            "SELECT COALESCE(SUM(\
               CASE WHEN r.doc_kind = 'RECEIPT' THEN rl.value_amount \
                    ELSE -rl.value_amount END), 0)::text AS v \
             FROM proc_receipt_lines rl \
             JOIN proc_receipts r ON r.receipt_id = rl.receipt_id \
             JOIN proc_purchase_orders p ON p.po_id = r.po_id \
             WHERE r.entity_id = $1::uuid AND r.lifecycle = 'POSTED' \
               AND p.book_id = $2::uuid",
            vec![entity_id.to_string().into(), book_id.to_string().into()],
        ))
        .await?;
    row.map(|r| ru::req_dec(&r, "v"))
        .transpose()?
        .ok_or_else(|| ProcurementError::dependency("accrual_sum"))
}

/// Σ billed-at-PO-basis / billed-at-bill-basis consumption on the PO
/// book — the relief side of the tie-out.
pub async fn billed_basis_sums(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    book_id: &Uuid,
) -> Result<(Decimal, Decimal), ProcurementError> {
    let row = tx
        .query_one(ru::stmt(
            "SELECT COALESCE(SUM(c.receipt_value),0)::text AS po_basis, \
             COALESCE(SUM(c.qty * l.bill_unit_price),0)::text AS bill_basis \
             FROM proc_match_consumptions c \
             JOIN proc_match_lines l ON l.match_line_id = c.match_line_id \
             JOIN proc_po_lines pl ON pl.po_line_id = c.po_line_id \
             JOIN proc_purchase_orders p ON p.po_id = pl.po_id \
             WHERE c.entity_id = $1::uuid AND p.book_id = $2::uuid",
            vec![entity_id.to_string().into(), book_id.to_string().into()],
        ))
        .await?;
    match row {
        Some(r) => Ok((ru::req_dec(&r, "po_basis")?, ru::req_dec(&r, "bill_basis")?)),
        None => Ok((Decimal::ZERO, Decimal::ZERO)),
    }
}

/// GL balance on a control account (credit − debit) for a book.
pub async fn gl_balance(
    tx: &DatabaseTransaction,
    book_id: &Uuid,
    account_number: &str,
) -> Result<Decimal, ProcurementError> {
    let row = tx
        .query_one(ru::stmt(
            "SELECT COALESCE(SUM(credit_amount - debit_amount),0)::text AS v \
             FROM book_journal_lines WHERE book_id = $1::uuid AND account_number = $2",
            vec![book_id.to_string().into(), account_number.into()],
        ))
        .await?;
    row.map(|r| ru::req_dec(&r, "v"))
        .transpose()?
        .ok_or_else(|| ProcurementError::dependency("gl_balance"))
}

/// The receipt's owning PO party — needed to attribute the inventory
/// source document without pulling the whole PO view.
pub async fn get_receipt_po_party(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    po_id: &Uuid,
) -> Result<Uuid, ProcurementError> {
    let row = tx
        .query_one(ru::stmt(
            "SELECT party_id::text AS party_id FROM proc_purchase_orders \
             WHERE entity_id = $1::uuid AND po_id = $2::uuid",
            vec![entity_id.to_string().into(), po_id.to_string().into()],
        ))
        .await?
        .ok_or_else(|| ProcurementError::not_found("proc_purchase_orders", po_id))?;
    ru::req_uuid(&row, "party_id")
}
