//! Statement-layer persistence for `finance::procurement` — raw SQL
//! with `::uuid`/`::numeric`/`::date`/`::jsonb` binds and `::text`
//! decode casts, mirroring `payables::rows`. Every UPDATE carries
//! `row_version = row_version + 1` so the guard triggers hold.

use std::collections::HashMap;

use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DatabaseTransaction, QueryResult};
use uuid::Uuid;

use crate::finance::context::AccountingDate;

use super::error::ProcurementError;
use super::rowutil::{opt_i64, opt_json, opt_str, opt_uuid, req_str, req_uuid, stmt, ts};
use super::types::*;

fn dec(row: &QueryResult, col: &str) -> Result<Decimal, ProcurementError> {
    req_str(row, col)?
        .parse()
        .map_err(|_| ProcurementError::dependency(format!("{col}_decode")))
}

#[allow(dead_code)]
fn opt_dec(row: &QueryResult, col: &str) -> Result<Option<Decimal>, ProcurementError> {
    opt_str(row, col)?
        .map(|v| {
            v.parse()
                .map_err(|_| ProcurementError::dependency(format!("{col}_decode")))
        })
        .transpose()
}

fn req_i64(row: &QueryResult, col: &str) -> Result<i64, ProcurementError> {
    opt_i64(row, col)?.ok_or_else(|| ProcurementError::dependency(format!("{col}_missing")))
}

fn req_date(row: &QueryResult, col: &str) -> Result<AccountingDate, ProcurementError> {
    AccountingDate::parse(&req_str(row, col)?)
        .map_err(|_| ProcurementError::dependency(format!("{col}_decode")))
}

fn opt_date(row: &QueryResult, col: &str) -> Result<Option<AccountingDate>, ProcurementError> {
    opt_str(row, col)?
        .map(|v| {
            AccountingDate::parse(&v)
                .map_err(|_| ProcurementError::dependency(format!("{col}_decode")))
        })
        .transpose()
}

fn opt_v(v: &Option<Uuid>) -> sea_orm::Value {
    v.map(|u| u.to_string()).into()
}

fn opt_s(v: &Option<String>) -> sea_orm::Value {
    v.clone().into()
}

// ===========================================================================
// proc_budgets
// ===========================================================================

const BUDGET_COLS: &str = "budget_id::text, entity_id::text, book_id::text, name, currency, \
     enforcement, period_start::text, period_end::text, limit_amount::text, reserved::text, \
     committed::text, accrued::text, invoiced::text, paid::text, released::text, lifecycle, \
     event_seq::text, created_command_id::text, created_at, updated_at, row_version::text";

fn budget_decode(r: &QueryResult) -> Result<Budget, ProcurementError> {
    Ok(Budget {
        budget_id: req_uuid(r, "budget_id")?,
        entity_id: req_uuid(r, "entity_id")?,
        book_id: opt_uuid(r, "book_id")?,
        name: req_str(r, "name")?,
        currency: req_str(r, "currency")?,
        enforcement: BudgetEnforcement::parse(&req_str(r, "enforcement")?)
            .ok_or_else(|| ProcurementError::dependency("enforcement_decode"))?,
        period_start: req_date(r, "period_start")?,
        period_end: req_date(r, "period_end")?,
        limit_amount: dec(r, "limit_amount")?,
        reserved: dec(r, "reserved")?,
        committed: dec(r, "committed")?,
        accrued: dec(r, "accrued")?,
        invoiced: dec(r, "invoiced")?,
        paid: dec(r, "paid")?,
        released: dec(r, "released")?,
        lifecycle: BudgetLifecycle::parse(&req_str(r, "lifecycle")?)
            .ok_or_else(|| ProcurementError::dependency("lifecycle_decode"))?,
        event_seq: req_i64(r, "event_seq")?,
        created_command_id: req_uuid(r, "created_command_id")?,
        created_at: ts(r, "created_at"),
        updated_at: ts(r, "updated_at"),
        row_version: req_i64(r, "row_version")?,
    })
}

pub async fn get_budget(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    budget_id: &Uuid,
) -> Result<Option<Budget>, ProcurementError> {
    tx.query_one(stmt(
        &format!(
            "SELECT {BUDGET_COLS} FROM proc_budgets \
                  WHERE entity_id = $1::uuid AND budget_id = $2::uuid"
        ),
        vec![entity_id.to_string().into(), budget_id.to_string().into()],
    ))
    .await?
    .map(|r| budget_decode(&r))
    .transpose()
}

/// Serialize on the budget row — every stage draw takes this lock, so
/// racing hard-limit draws linearize (the second sees the first's
/// committed stage move).
pub async fn get_budget_for_update(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    budget_id: &Uuid,
) -> Result<Option<Budget>, ProcurementError> {
    tx.query_one(stmt(
        &format!(
            "SELECT {BUDGET_COLS} FROM proc_budgets \
                  WHERE entity_id = $1::uuid AND budget_id = $2::uuid FOR UPDATE"
        ),
        vec![entity_id.to_string().into(), budget_id.to_string().into()],
    ))
    .await?
    .map(|r| budget_decode(&r))
    .transpose()
}

pub async fn insert_budget(
    tx: &DatabaseTransaction,
    b: &Budget,
) -> Result<Budget, ProcurementError> {
    let row = tx
        .query_one(stmt(
            &format!(
                "INSERT INTO proc_budgets (budget_id, entity_id, book_id, name, currency, \
                 enforcement, period_start, period_end, limit_amount, lifecycle, \
                 created_command_id) \
                 VALUES ($1::uuid,$2::uuid,$3::uuid,$4,$5,$6,$7::date,$8::date,$9::numeric,$10,$11::uuid) \
                 ON CONFLICT (budget_id) DO NOTHING \
                 RETURNING {BUDGET_COLS}"
            ),
            vec![
                b.budget_id.to_string().into(),
                b.entity_id.to_string().into(),
                opt_v(&b.book_id),
                b.name.clone().into(),
                b.currency.clone().into(),
                b.enforcement.as_str().into(),
                b.period_start.to_db_string().into(),
                b.period_end.to_db_string().into(),
                b.limit_amount.to_string().into(),
                b.lifecycle.as_str().into(),
                b.created_command_id.to_string().into(),
            ],
        ))
        .await?;
    match row {
        Some(r) => budget_decode(&r),
        // Converged — the same budget_id already exists.
        None => get_budget(tx, &b.entity_id, &b.budget_id)
            .await?
            .ok_or_else(|| ProcurementError::dependency("budget_converge")),
    }
}

/// Apply a stage transition to the materialized counters. `from_stage`
/// NULL draws from headroom (remaining decreases); `to_stage` is the
/// destination bucket.
pub async fn apply_budget_stage_move(
    tx: &DatabaseTransaction,
    budget: &Budget,
    from_stage: Option<BudgetStage>,
    to_stage: BudgetStage,
    amount: &Decimal,
) -> Result<Budget, ProcurementError> {
    fn col(s: BudgetStage) -> &'static str {
        match s {
            BudgetStage::Reserved => "reserved",
            BudgetStage::Committed => "committed",
            BudgetStage::Accrued => "accrued",
            BudgetStage::Invoiced => "invoiced",
            BudgetStage::Paid => "paid",
            BudgetStage::Released => "released",
        }
    }
    let to_col = col(to_stage);
    let sql = match from_stage {
        Some(from) => format!(
            "UPDATE proc_budgets SET {fc} = {fc} - $2::numeric, {tc} = {tc} + $2::numeric, \
             event_seq = event_seq + 1, row_version = row_version + 1 \
             WHERE budget_id = $1::uuid RETURNING {BUDGET_COLS}",
            fc = col(from),
            tc = to_col
        ),
        None => format!(
            "UPDATE proc_budgets SET {tc} = {tc} + $2::numeric, \
             event_seq = event_seq + 1, row_version = row_version + 1 \
             WHERE budget_id = $1::uuid RETURNING {BUDGET_COLS}",
            tc = to_col
        ),
    };
    tx.query_one(stmt(
        &sql,
        vec![
            budget.budget_id.to_string().into(),
            amount.to_string().into(),
        ],
    ))
    .await?
    .map(|r| budget_decode(&r))
    .ok_or_else(|| ProcurementError::version_conflict("proc_budgets", budget.budget_id))?
}

pub async fn close_budget_row(
    tx: &DatabaseTransaction,
    budget: &Budget,
) -> Result<Budget, ProcurementError> {
    tx.query_one(stmt(
        &format!(
            "UPDATE proc_budgets SET lifecycle = 'CLOSED', row_version = row_version + 1 \
             WHERE budget_id = $1::uuid RETURNING {BUDGET_COLS}"
        ),
        vec![budget.budget_id.to_string().into()],
    ))
    .await?
    .map(|r| budget_decode(&r))
    .ok_or_else(|| ProcurementError::version_conflict("proc_budgets", budget.budget_id))?
}

pub struct BudgetFilter {
    pub book_id: Option<Uuid>,
    pub lifecycle: Option<String>,
    pub limit: i64,
    pub cursor: Option<String>,
}

pub async fn list_budgets(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    filter: &BudgetFilter,
) -> Result<Vec<Budget>, ProcurementError> {
    let mut sql = format!("SELECT {BUDGET_COLS} FROM proc_budgets WHERE entity_id = $1::uuid");
    let mut params: Vec<sea_orm::Value> = vec![entity_id.to_string().into()];
    let mut i = 2;
    if let Some(b) = &filter.book_id {
        sql += &format!(" AND book_id = ${i}::uuid");
        params.push(b.to_string().into());
        i += 1;
    }
    if let Some(l) = &filter.lifecycle {
        sql += &format!(" AND lifecycle = ${i}");
        params.push(l.clone().into());
        i += 1;
    }
    if let Some(c) = &filter.cursor {
        sql += &format!(" AND name > ${i}");
        params.push(c.clone().into());
        i += 1;
    }
    sql += &format!(" ORDER BY name, budget_id LIMIT ${i}");
    params.push(filter.limit.clamp(1, 200).into());
    tx.query_all(stmt(&sql, params))
        .await?
        .iter()
        .map(budget_decode)
        .collect()
}

// ===========================================================================
// proc_budget_events
// ===========================================================================

const BUDGET_EVENT_COLS: &str =
    "event_id::text, entity_id::text, budget_id::text, seq::text, kind, \
     from_stage, to_stage, amount::text, currency, source_kind, source_id, dedupe_key, \
     detail::text, command_id::text, created_at";

fn budget_event_decode(r: &QueryResult) -> Result<BudgetEvent, ProcurementError> {
    Ok(BudgetEvent {
        event_id: req_uuid(r, "event_id")?,
        entity_id: req_uuid(r, "entity_id")?,
        budget_id: req_uuid(r, "budget_id")?,
        seq: req_i64(r, "seq")?,
        kind: BudgetEventKind::parse(&req_str(r, "kind")?)
            .ok_or_else(|| ProcurementError::dependency("kind_decode"))?,
        from_stage: opt_str(r, "from_stage")?,
        to_stage: req_str(r, "to_stage")?,
        amount: dec(r, "amount")?,
        currency: req_str(r, "currency")?,
        source_kind: req_str(r, "source_kind")?,
        source_id: req_str(r, "source_id")?,
        dedupe_key: req_str(r, "dedupe_key")?,
        detail: opt_json(r, "detail")?,
        command_id: req_uuid(r, "command_id")?,
        created_at: ts(r, "created_at"),
    })
}

/// Append a stage transition. `ON CONFLICT (entity_id, budget_id,
/// dedupe_key) DO NOTHING` — a converged insert returns `None` and the
/// caller dedupes.
pub async fn insert_budget_event(
    tx: &DatabaseTransaction,
    e: &BudgetEvent,
) -> Result<Option<BudgetEvent>, ProcurementError> {
    let row = tx
        .query_one(stmt(
            &format!(
                "INSERT INTO proc_budget_events (event_id, entity_id, budget_id, seq, kind, \
                 from_stage, to_stage, amount, currency, source_kind, source_id, dedupe_key, \
                 detail, command_id) \
                 VALUES ($1::uuid,$2::uuid,$3::uuid,$4,$5,$6,$7,$8::numeric,$9,$10,$11,$12,$13::jsonb,$14::uuid) \
                 ON CONFLICT (entity_id, budget_id, dedupe_key) DO NOTHING \
                 RETURNING {BUDGET_EVENT_COLS}"
            ),
            vec![
                e.event_id.to_string().into(),
                e.entity_id.to_string().into(),
                e.budget_id.to_string().into(),
                e.seq.into(),
                e.kind.as_str().into(),
                opt_s(&e.from_stage),
                e.to_stage.clone().into(),
                e.amount.to_string().into(),
                e.currency.clone().into(),
                e.source_kind.clone().into(),
                e.source_id.clone().into(),
                e.dedupe_key.clone().into(),
                e.detail
                    .as_ref()
                    .map(|d| d.to_string())
                    .unwrap_or_else(|| "null".into())
                    .into(),
                e.command_id.to_string().into(),
            ],
        ))
        .await?;
    row.map(|r| budget_event_decode(&r)).transpose()
}

pub async fn get_budget_event_by_dedupe(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    budget_id: &Uuid,
    dedupe_key: &str,
) -> Result<Option<BudgetEvent>, ProcurementError> {
    tx.query_one(stmt(
        &format!(
            "SELECT {BUDGET_EVENT_COLS} FROM proc_budget_events \
                  WHERE entity_id = $1::uuid AND budget_id = $2::uuid AND dedupe_key = $3"
        ),
        vec![
            entity_id.to_string().into(),
            budget_id.to_string().into(),
            dedupe_key.into(),
        ],
    ))
    .await?
    .map(|r| budget_event_decode(&r))
    .transpose()
}

pub async fn list_budget_events(
    tx: &DatabaseTransaction,
    budget_id: &Uuid,
) -> Result<Vec<BudgetEvent>, ProcurementError> {
    tx.query_all(stmt(
        &format!(
            "SELECT {BUDGET_EVENT_COLS} FROM proc_budget_events \
                  WHERE budget_id = $1::uuid ORDER BY seq"
        ),
        vec![budget_id.to_string().into()],
    ))
    .await?
    .iter()
    .map(budget_event_decode)
    .collect()
}

// ===========================================================================
// proc_requisitions
// ===========================================================================

const REQ_COLS: &str = "requisition_id::text, entity_id::text, book_id::text, budget_id::text, \
     party_id::text, requester_id::text, requester_kind, currency, estimated_total::text, \
     needed_by::text, justification, lifecycle, approval_id::text, request_nonce::text, \
     reserved_amount::text, converted_po_id::text, event_seq::text, created_command_id::text, \
     created_at, updated_at, row_version::text";

fn req_decode(r: &QueryResult) -> Result<Requisition, ProcurementError> {
    Ok(Requisition {
        requisition_id: req_uuid(r, "requisition_id")?,
        entity_id: req_uuid(r, "entity_id")?,
        book_id: opt_uuid(r, "book_id")?,
        budget_id: opt_uuid(r, "budget_id")?,
        party_id: opt_uuid(r, "party_id")?,
        requester_id: req_uuid(r, "requester_id")?,
        requester_kind: req_str(r, "requester_kind")?,
        currency: req_str(r, "currency")?,
        estimated_total: dec(r, "estimated_total")?,
        needed_by: opt_date(r, "needed_by")?,
        justification: opt_str(r, "justification")?,
        lifecycle: RequisitionLifecycle::parse(&req_str(r, "lifecycle")?)
            .ok_or_else(|| ProcurementError::dependency("lifecycle_decode"))?,
        approval_id: opt_uuid(r, "approval_id")?,
        request_nonce: req_i64(r, "request_nonce")?,
        reserved_amount: dec(r, "reserved_amount")?,
        converted_po_id: opt_uuid(r, "converted_po_id")?,
        event_seq: req_i64(r, "event_seq")?,
        created_command_id: req_uuid(r, "created_command_id")?,
        created_at: ts(r, "created_at"),
        updated_at: ts(r, "updated_at"),
        row_version: req_i64(r, "row_version")?,
    })
}

pub async fn get_requisition(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    requisition_id: &Uuid,
) -> Result<Option<Requisition>, ProcurementError> {
    tx.query_one(stmt(
        &format!(
            "SELECT {REQ_COLS} FROM proc_requisitions \
                  WHERE entity_id = $1::uuid AND requisition_id = $2::uuid"
        ),
        vec![
            entity_id.to_string().into(),
            requisition_id.to_string().into(),
        ],
    ))
    .await?
    .map(|r| req_decode(&r))
    .transpose()
}

pub async fn get_requisition_for_update(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    requisition_id: &Uuid,
) -> Result<Option<Requisition>, ProcurementError> {
    tx.query_one(stmt(
        &format!(
            "SELECT {REQ_COLS} FROM proc_requisitions \
                  WHERE entity_id = $1::uuid AND requisition_id = $2::uuid FOR UPDATE"
        ),
        vec![
            entity_id.to_string().into(),
            requisition_id.to_string().into(),
        ],
    ))
    .await?
    .map(|r| req_decode(&r))
    .transpose()
}

#[allow(clippy::too_many_arguments)]
pub async fn insert_requisition(
    tx: &DatabaseTransaction,
    req: &Requisition,
) -> Result<Requisition, ProcurementError> {
    let row = tx
        .query_one(stmt(
            &format!(
                "INSERT INTO proc_requisitions (requisition_id, entity_id, book_id, budget_id, \
                 party_id, requester_id, requester_kind, currency, estimated_total, needed_by, \
                 justification, lifecycle, approval_id, request_nonce, event_seq, created_command_id) \
                 VALUES ($1::uuid,$2::uuid,$3::uuid,$4::uuid,$5::uuid,$6::uuid,$7,$8,$9::numeric,\
                 $10::date,$11,$12,$13::uuid,$14,$15,$16::uuid) \
                 ON CONFLICT (requisition_id) DO NOTHING RETURNING {REQ_COLS}"
            ),
            vec![
                req.requisition_id.to_string().into(),
                req.entity_id.to_string().into(),
                opt_v(&req.book_id),
                opt_v(&req.budget_id),
                opt_v(&req.party_id),
                req.requester_id.to_string().into(),
                req.requester_kind.clone().into(),
                req.currency.clone().into(),
                req.estimated_total.to_string().into(),
                req.needed_by.map(|d| d.to_db_string()).into(),
                opt_s(&req.justification),
                req.lifecycle.as_str().into(),
                opt_v(&req.approval_id),
                req.request_nonce.into(),
                req.event_seq.into(),
                req.created_command_id.to_string().into(),
            ],
        ))
        .await?;
    match row {
        Some(r) => req_decode(&r),
        None => get_requisition(tx, &req.entity_id, &req.requisition_id)
            .await?
            .ok_or_else(|| ProcurementError::dependency("requisition_converge")),
    }
}

#[allow(clippy::too_many_arguments)]
pub async fn update_requisition(
    tx: &DatabaseTransaction,
    req: &Requisition,
    lifecycle: RequisitionLifecycle,
    approval_id: Option<Uuid>,
    request_nonce: i64,
    reserved_amount: Decimal,
    converted_po_id: Option<Uuid>,
    event_seq: i64,
) -> Result<Requisition, ProcurementError> {
    tx.query_one(stmt(
        &format!(
            "UPDATE proc_requisitions SET lifecycle = $2, approval_id = $3::uuid, \
             request_nonce = $4, reserved_amount = $5::numeric, converted_po_id = $6::uuid, \
             event_seq = $7, row_version = row_version + 1 \
             WHERE requisition_id = $1::uuid RETURNING {REQ_COLS}"
        ),
        vec![
            req.requisition_id.to_string().into(),
            lifecycle.as_str().into(),
            opt_v(&approval_id),
            request_nonce.into(),
            reserved_amount.to_string().into(),
            opt_v(&converted_po_id),
            event_seq.into(),
        ],
    ))
    .await?
    .map(|r| req_decode(&r))
    .ok_or_else(|| ProcurementError::version_conflict("proc_requisitions", req.requisition_id))?
}

pub async fn insert_requisition_line(
    tx: &DatabaseTransaction,
    line: &RequisitionLine,
) -> Result<(), ProcurementError> {
    tx.execute(stmt(
        "INSERT INTO proc_requisition_lines (requisition_line_id, entity_id, requisition_id, \
         seq, line_kind, description, catalog_item_id, uom_code, quantity, \
         estimated_unit_price, account_id, dimension_set_id) \
         VALUES ($1::uuid,$2::uuid,$3::uuid,$4,$5,$6,$7::uuid,$8,$9::numeric,$10::numeric,\
         $11::uuid,$12::uuid) ON CONFLICT (requisition_id, seq) DO NOTHING",
        vec![
            line.requisition_line_id.to_string().into(),
            line.entity_id.to_string().into(),
            line.requisition_id.to_string().into(),
            line.seq.into(),
            line.line_kind.as_str().into(),
            line.description.clone().into(),
            opt_v(&line.catalog_item_id),
            opt_s(&line.uom_code),
            line.quantity.to_string().into(),
            line.estimated_unit_price.to_string().into(),
            opt_v(&line.account_id),
            opt_v(&line.dimension_set_id),
        ],
    ))
    .await?;
    Ok(())
}

const REQ_LINE_COLS: &str = "requisition_line_id::text, entity_id::text, requisition_id::text, \
     seq::text, line_kind, description, catalog_item_id::text, uom_code, quantity::text, \
     estimated_unit_price::text, account_id::text, dimension_set_id::text";

fn req_line_decode(r: &QueryResult) -> Result<RequisitionLine, ProcurementError> {
    Ok(RequisitionLine {
        requisition_line_id: req_uuid(r, "requisition_line_id")?,
        entity_id: req_uuid(r, "entity_id")?,
        requisition_id: req_uuid(r, "requisition_id")?,
        seq: req_i64(r, "seq")? as i32,
        line_kind: LineKind::parse(&req_str(r, "line_kind")?)
            .ok_or_else(|| ProcurementError::dependency("line_kind_decode"))?,
        description: req_str(r, "description")?,
        catalog_item_id: opt_uuid(r, "catalog_item_id")?,
        uom_code: opt_str(r, "uom_code")?,
        quantity: dec(r, "quantity")?,
        estimated_unit_price: dec(r, "estimated_unit_price")?,
        account_id: opt_uuid(r, "account_id")?,
        dimension_set_id: opt_uuid(r, "dimension_set_id")?,
    })
}

pub async fn list_requisition_lines(
    tx: &DatabaseTransaction,
    requisition_id: &Uuid,
) -> Result<Vec<RequisitionLine>, ProcurementError> {
    tx.query_all(stmt(
        &format!(
            "SELECT {REQ_LINE_COLS} FROM proc_requisition_lines \
                  WHERE requisition_id = $1::uuid ORDER BY seq"
        ),
        vec![requisition_id.to_string().into()],
    ))
    .await?
    .iter()
    .map(req_line_decode)
    .collect()
}

#[allow(clippy::too_many_arguments)]
pub async fn insert_requisition_event(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    requisition_id: &Uuid,
    seq: i64,
    kind: RequisitionEventKind,
    detail: &serde_json::Value,
    command_id: &Uuid,
    event_id: &Uuid,
) -> Result<(), ProcurementError> {
    tx.execute(stmt(
        "INSERT INTO proc_requisition_events (event_id, entity_id, requisition_id, seq, kind, \
         detail, command_id) VALUES ($1::uuid,$2::uuid,$3::uuid,$4,$5,$6::jsonb,$7::uuid)",
        vec![
            event_id.to_string().into(),
            entity_id.to_string().into(),
            requisition_id.to_string().into(),
            seq.into(),
            kind.as_str().into(),
            detail.to_string().into(),
            command_id.to_string().into(),
        ],
    ))
    .await?;
    Ok(())
}

const REQ_EVENT_COLS: &str = "event_id::text, entity_id::text, requisition_id::text, seq::text, \
     kind, detail::text, command_id::text, created_at";

fn req_event_decode(r: &QueryResult) -> Result<RequisitionEvent, ProcurementError> {
    Ok(RequisitionEvent {
        event_id: req_uuid(r, "event_id")?,
        entity_id: req_uuid(r, "entity_id")?,
        requisition_id: req_uuid(r, "requisition_id")?,
        seq: req_i64(r, "seq")?,
        kind: RequisitionEventKind::parse(&req_str(r, "kind")?)
            .ok_or_else(|| ProcurementError::dependency("kind_decode"))?,
        detail: opt_json(r, "detail")?,
        command_id: req_uuid(r, "command_id")?,
        created_at: ts(r, "created_at"),
    })
}

pub async fn list_requisition_events(
    tx: &DatabaseTransaction,
    requisition_id: &Uuid,
) -> Result<Vec<RequisitionEvent>, ProcurementError> {
    tx.query_all(stmt(
        &format!(
            "SELECT {REQ_EVENT_COLS} FROM proc_requisition_events \
                  WHERE requisition_id = $1::uuid ORDER BY seq"
        ),
        vec![requisition_id.to_string().into()],
    ))
    .await?
    .iter()
    .map(req_event_decode)
    .collect()
}

pub struct RequisitionFilter {
    pub lifecycle: Option<String>,
    pub limit: i64,
    pub cursor: Option<String>,
}

/// Keyset read for pickers/inspectors — mirrors [`list_pos`].
pub async fn list_requisitions(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    filter: &RequisitionFilter,
) -> Result<Vec<Requisition>, ProcurementError> {
    let mut sql = format!("SELECT {REQ_COLS} FROM proc_requisitions WHERE entity_id = $1::uuid");
    let mut params: Vec<sea_orm::Value> = vec![entity_id.to_string().into()];
    let mut i = 2;
    if let Some(l) = &filter.lifecycle {
        sql += &format!(" AND lifecycle = ${i}");
        params.push(l.clone().into());
        i += 1;
    }
    if let Some(c) = &filter.cursor {
        sql += &format!(" AND requisition_id::text > ${i}");
        params.push(c.clone().into());
        i += 1;
    }
    sql += &format!(" ORDER BY requisition_id LIMIT ${i}");
    params.push(filter.limit.clamp(1, 200).into());
    tx.query_all(stmt(&sql, params))
        .await?
        .iter()
        .map(req_decode)
        .collect()
}

// ===========================================================================
// proc_purchase_orders + proc_po_lines + proc_po_events
// ===========================================================================

const PO_COLS: &str = "po_id::text, entity_id::text, book_id::text, requisition_id::text, \
     party_id::text, budget_id::text, po_ref, po_ref_norm, currency, committed_total::text, \
     committed_amount::text, lifecycle, billing_state, approval_id::text, request_nonce::text, \
     closed_at, closed_command_id::text, event_seq::text, created_command_id::text, \
     created_at, updated_at, row_version::text";

fn po_decode(r: &QueryResult) -> Result<PurchaseOrder, ProcurementError> {
    Ok(PurchaseOrder {
        po_id: req_uuid(r, "po_id")?,
        entity_id: req_uuid(r, "entity_id")?,
        book_id: opt_uuid(r, "book_id")?,
        requisition_id: opt_uuid(r, "requisition_id")?,
        party_id: req_uuid(r, "party_id")?,
        budget_id: opt_uuid(r, "budget_id")?,
        po_ref: opt_str(r, "po_ref")?,
        po_ref_norm: opt_str(r, "po_ref_norm")?,
        currency: req_str(r, "currency")?,
        committed_total: dec(r, "committed_total")?,
        committed_amount: dec(r, "committed_amount")?,
        lifecycle: PoLifecycle::parse(&req_str(r, "lifecycle")?)
            .ok_or_else(|| ProcurementError::dependency("lifecycle_decode"))?,
        billing_state: BillingState::parse(&req_str(r, "billing_state")?)
            .ok_or_else(|| ProcurementError::dependency("billing_state_decode"))?,
        approval_id: opt_uuid(r, "approval_id")?,
        request_nonce: req_i64(r, "request_nonce")?,
        closed_at: ts(r, "closed_at"),
        closed_command_id: opt_uuid(r, "closed_command_id")?,
        event_seq: req_i64(r, "event_seq")?,
        created_command_id: req_uuid(r, "created_command_id")?,
        created_at: ts(r, "created_at"),
        updated_at: ts(r, "updated_at"),
        row_version: req_i64(r, "row_version")?,
    })
}

pub async fn get_po(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    po_id: &Uuid,
) -> Result<Option<PurchaseOrder>, ProcurementError> {
    tx.query_one(stmt(
        &format!(
            "SELECT {PO_COLS} FROM proc_purchase_orders \
                  WHERE entity_id = $1::uuid AND po_id = $2::uuid"
        ),
        vec![entity_id.to_string().into(), po_id.to_string().into()],
    ))
    .await?
    .map(|r| po_decode(&r))
    .transpose()
}

pub async fn get_po_for_update(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    po_id: &Uuid,
) -> Result<Option<PurchaseOrder>, ProcurementError> {
    crate::finance::inventory::lock_trace::note(
        crate::finance::inventory::lock_trace::LockEvent::Header {
            table: "proc_purchase_orders",
            id: *po_id,
        },
    );
    tx.query_one(stmt(
        &format!(
            "SELECT {PO_COLS} FROM proc_purchase_orders \
                  WHERE entity_id = $1::uuid AND po_id = $2::uuid FOR UPDATE"
        ),
        vec![entity_id.to_string().into(), po_id.to_string().into()],
    ))
    .await?
    .map(|r| po_decode(&r))
    .transpose()
}

#[allow(dead_code)]
pub async fn get_po_by_requisition(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    requisition_id: &Uuid,
) -> Result<Option<PurchaseOrder>, ProcurementError> {
    tx.query_one(stmt(
        &format!(
            "SELECT {PO_COLS} FROM proc_purchase_orders \
                  WHERE entity_id = $1::uuid AND requisition_id = $2::uuid"
        ),
        vec![
            entity_id.to_string().into(),
            requisition_id.to_string().into(),
        ],
    ))
    .await?
    .map(|r| po_decode(&r))
    .transpose()
}

#[allow(clippy::too_many_arguments)]
pub async fn insert_po(
    tx: &DatabaseTransaction,
    po: &PurchaseOrder,
) -> Result<PurchaseOrder, ProcurementError> {
    let row = tx
        .query_one(stmt(
            &format!(
                "INSERT INTO proc_purchase_orders (po_id, entity_id, book_id, requisition_id, \
                 party_id, budget_id, po_ref, po_ref_norm, currency, committed_total, lifecycle, \
                 approval_id, request_nonce, event_seq, created_command_id) \
                 VALUES ($1::uuid,$2::uuid,$3::uuid,$4::uuid,$5::uuid,$6::uuid,$7,$8,$9,\
                 $10::numeric,$11,$12::uuid,$13,$14,$15::uuid) \
                 ON CONFLICT (po_id) DO NOTHING RETURNING {PO_COLS}"
            ),
            vec![
                po.po_id.to_string().into(),
                po.entity_id.to_string().into(),
                opt_v(&po.book_id),
                opt_v(&po.requisition_id),
                po.party_id.to_string().into(),
                opt_v(&po.budget_id),
                opt_s(&po.po_ref),
                opt_s(&po.po_ref_norm),
                po.currency.clone().into(),
                po.committed_total.to_string().into(),
                po.lifecycle.as_str().into(),
                opt_v(&po.approval_id),
                po.request_nonce.into(),
                po.event_seq.into(),
                po.created_command_id.to_string().into(),
            ],
        ))
        .await?;
    match row {
        Some(r) => po_decode(&r),
        None => get_po(tx, &po.entity_id, &po.po_id)
            .await?
            .ok_or_else(|| ProcurementError::dependency("po_converge")),
    }
}

#[allow(clippy::too_many_arguments)]
pub async fn update_po(
    tx: &DatabaseTransaction,
    po: &PurchaseOrder,
    lifecycle: PoLifecycle,
    billing_state: BillingState,
    committed_amount: Decimal,
    approval_id: Option<Uuid>,
    request_nonce: i64,
    close_command: Option<Uuid>,
    event_seq: i64,
) -> Result<PurchaseOrder, ProcurementError> {
    // Close stamps write only when transitioning terminal.
    let (closed_at_sql, closed_cmd_sql) = if close_command.is_some() {
        (", closed_at = NOW()", ", closed_command_id = $8::uuid")
    } else {
        ("", ", closed_command_id = $8::uuid")
    };
    let _ = closed_at_sql;
    let sql = format!(
        "UPDATE proc_purchase_orders SET lifecycle = $2, billing_state = $3, \
         committed_amount = $4::numeric, approval_id = $5::uuid, request_nonce = $6, \
         event_seq = $7{close_at}{close_cmd}, row_version = row_version + 1 \
         WHERE po_id = $1::uuid RETURNING {PO_COLS}",
        close_at = if close_command.is_some() {
            ", closed_at = NOW()"
        } else {
            ""
        },
        close_cmd = closed_cmd_sql,
    );
    tx.query_one(stmt(
        &sql,
        vec![
            po.po_id.to_string().into(),
            lifecycle.as_str().into(),
            billing_state.as_str().into(),
            committed_amount.to_string().into(),
            opt_v(&approval_id),
            request_nonce.into(),
            event_seq.into(),
            opt_v(&close_command),
        ],
    ))
    .await?
    .map(|r| po_decode(&r))
    .ok_or_else(|| ProcurementError::version_conflict("proc_purchase_orders", po.po_id))?
}

const PO_LINE_COLS: &str = "po_line_id::text, entity_id::text, po_id::text, \
     requisition_line_id::text, seq::text, line_kind, description, catalog_item_id::text, \
     uom_code, ordered_qty::text, unit_price::text, extended_amount::text, received_qty::text, \
     returned_qty::text, billed_qty::text, billed_value::text, paid_value::text, \
     cancelled_qty::text, over_tolerance_pct::text, receivable_ceiling::text, breach_state, \
     breach_work_item_id::text, account_id::text, dimension_set_id::text, row_version::text";

fn po_line_decode(r: &QueryResult) -> Result<PoLine, ProcurementError> {
    Ok(PoLine {
        po_line_id: req_uuid(r, "po_line_id")?,
        entity_id: req_uuid(r, "entity_id")?,
        po_id: req_uuid(r, "po_id")?,
        requisition_line_id: opt_uuid(r, "requisition_line_id")?,
        seq: req_i64(r, "seq")? as i32,
        line_kind: LineKind::parse(&req_str(r, "line_kind")?)
            .ok_or_else(|| ProcurementError::dependency("line_kind_decode"))?,
        description: req_str(r, "description")?,
        catalog_item_id: opt_uuid(r, "catalog_item_id")?,
        uom_code: opt_str(r, "uom_code")?,
        ordered_qty: dec(r, "ordered_qty")?,
        unit_price: dec(r, "unit_price")?,
        extended_amount: dec(r, "extended_amount")?,
        received_qty: dec(r, "received_qty")?,
        returned_qty: dec(r, "returned_qty")?,
        billed_qty: dec(r, "billed_qty")?,
        billed_value: dec(r, "billed_value")?,
        paid_value: dec(r, "paid_value")?,
        cancelled_qty: dec(r, "cancelled_qty")?,
        over_tolerance_pct: dec(r, "over_tolerance_pct")?,
        receivable_ceiling: dec(r, "receivable_ceiling")?,
        breach_state: BreachState::parse(&req_str(r, "breach_state")?)
            .ok_or_else(|| ProcurementError::dependency("breach_state_decode"))?,
        breach_work_item_id: opt_uuid(r, "breach_work_item_id")?,
        account_id: opt_uuid(r, "account_id")?,
        dimension_set_id: opt_uuid(r, "dimension_set_id")?,
        row_version: req_i64(r, "row_version")?,
    })
}

pub async fn insert_po_line(
    tx: &DatabaseTransaction,
    line: &PoLine,
) -> Result<(), ProcurementError> {
    tx.execute(stmt(
        "INSERT INTO proc_po_lines (po_line_id, entity_id, po_id, requisition_line_id, seq, \
         line_kind, description, catalog_item_id, uom_code, ordered_qty, unit_price, \
         extended_amount, over_tolerance_pct, receivable_ceiling, account_id, dimension_set_id) \
         VALUES ($1::uuid,$2::uuid,$3::uuid,$4::uuid,$5,$6,$7,$8::uuid,$9,$10::numeric,\
         $11::numeric,$12::numeric,$13::numeric,$14::numeric,$15::uuid,$16::uuid) \
         ON CONFLICT (po_id, seq) DO NOTHING",
        vec![
            line.po_line_id.to_string().into(),
            line.entity_id.to_string().into(),
            line.po_id.to_string().into(),
            opt_v(&line.requisition_line_id),
            line.seq.into(),
            line.line_kind.as_str().into(),
            line.description.clone().into(),
            opt_v(&line.catalog_item_id),
            opt_s(&line.uom_code),
            line.ordered_qty.to_string().into(),
            line.unit_price.to_string().into(),
            line.extended_amount.to_string().into(),
            line.over_tolerance_pct.to_string().into(),
            line.receivable_ceiling.to_string().into(),
            opt_v(&line.account_id),
            opt_v(&line.dimension_set_id),
        ],
    ))
    .await?;
    Ok(())
}

pub async fn list_po_lines(
    tx: &DatabaseTransaction,
    po_id: &Uuid,
) -> Result<Vec<PoLine>, ProcurementError> {
    tx.query_all(stmt(
        &format!("SELECT {PO_LINE_COLS} FROM proc_po_lines WHERE po_id = $1::uuid ORDER BY seq"),
        vec![po_id.to_string().into()],
    ))
    .await?
    .iter()
    .map(po_line_decode)
    .collect()
}

/// Lock the PO's line rows in deterministic `seq` order — every writer
/// (receipt, cancel, billing) locks the same set so concurrent commands
/// on one PO serialize on a stable lock order.
pub async fn list_po_lines_for_update(
    tx: &DatabaseTransaction,
    po_id: &Uuid,
) -> Result<Vec<PoLine>, ProcurementError> {
    let locked: Vec<PoLine> = tx
        .query_all(stmt(
            &format!(
                "SELECT {PO_LINE_COLS} FROM proc_po_lines WHERE po_id = $1::uuid \
                  ORDER BY seq FOR UPDATE"
            ),
            vec![po_id.to_string().into()],
        ))
        .await?
        .iter()
        .map(po_line_decode)
        .collect::<Result<_, _>>()?;
    for line in &locked {
        crate::finance::inventory::lock_trace::note(
            crate::finance::inventory::lock_trace::LockEvent::Line {
                table: "proc_po_lines",
                id: line.po_line_id,
                seq: line.seq,
            },
        );
    }
    Ok(locked)
}

/// Counter application — the only writer of quantity/billing counters.
/// Positive deltas only (the guard's monotonicity backstop); a return
/// is a positive delta on `returned_qty`.
#[allow(clippy::too_many_arguments)]
pub async fn apply_po_line_counters(
    tx: &DatabaseTransaction,
    po_line_id: &Uuid,
    d_received: Decimal,
    d_returned: Decimal,
    d_billed_qty: Decimal,
    d_billed_value: Decimal,
    d_paid_value: Decimal,
    d_cancelled: Decimal,
    breach_state: Option<BreachState>,
    breach_work_item_id: Option<Uuid>,
    receivable_ceiling: Option<Decimal>,
) -> Result<PoLine, ProcurementError> {
    tx.query_one(stmt(
        &format!(
            "UPDATE proc_po_lines SET received_qty = received_qty + $2::numeric, \
             returned_qty = returned_qty + $3::numeric, billed_qty = billed_qty + $4::numeric, \
             billed_value = billed_value + $5::numeric, paid_value = paid_value + $6::numeric, \
             cancelled_qty = cancelled_qty + $7::numeric, \
             breach_state = COALESCE($8, breach_state), \
             breach_work_item_id = COALESCE($9::uuid, breach_work_item_id), \
             receivable_ceiling = GREATEST(receivable_ceiling, COALESCE($10::numeric, receivable_ceiling)), \
             row_version = row_version + 1 \
             WHERE po_line_id = $1::uuid RETURNING {PO_LINE_COLS}"
        ),
        vec![
            po_line_id.to_string().into(),
            d_received.to_string().into(),
            d_returned.to_string().into(),
            d_billed_qty.to_string().into(),
            d_billed_value.to_string().into(),
            d_paid_value.to_string().into(),
            d_cancelled.to_string().into(),
            breach_state.map(|b| b.as_str()).into(),
            opt_v(&breach_work_item_id),
            receivable_ceiling.map(|c| c.to_string()).into(),
        ],
    ))
    .await?
    .map(|r| po_line_decode(&r))
    .ok_or_else(|| ProcurementError::version_conflict("proc_po_lines", po_line_id))?
}

#[allow(clippy::too_many_arguments)]
pub async fn insert_po_event(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    po_id: &Uuid,
    seq: i64,
    kind: PoEventKind,
    detail: &serde_json::Value,
    command_id: &Uuid,
    event_id: &Uuid,
) -> Result<(), ProcurementError> {
    tx.execute(stmt(
        "INSERT INTO proc_po_events (event_id, entity_id, po_id, seq, kind, detail, command_id) \
         VALUES ($1::uuid,$2::uuid,$3::uuid,$4,$5,$6::jsonb,$7::uuid)",
        vec![
            event_id.to_string().into(),
            entity_id.to_string().into(),
            po_id.to_string().into(),
            seq.into(),
            kind.as_str().into(),
            detail.to_string().into(),
            command_id.to_string().into(),
        ],
    ))
    .await?;
    Ok(())
}

const PO_EVENT_COLS: &str = "event_id::text, entity_id::text, po_id::text, seq::text, kind, \
     detail::text, command_id::text, created_at";

fn po_event_decode(r: &QueryResult) -> Result<PoEvent, ProcurementError> {
    Ok(PoEvent {
        event_id: req_uuid(r, "event_id")?,
        entity_id: req_uuid(r, "entity_id")?,
        po_id: req_uuid(r, "po_id")?,
        seq: req_i64(r, "seq")?,
        kind: PoEventKind::parse(&req_str(r, "kind")?)
            .ok_or_else(|| ProcurementError::dependency("kind_decode"))?,
        detail: opt_json(r, "detail")?,
        command_id: req_uuid(r, "command_id")?,
        created_at: ts(r, "created_at"),
    })
}

pub async fn list_po_events(
    tx: &DatabaseTransaction,
    po_id: &Uuid,
) -> Result<Vec<PoEvent>, ProcurementError> {
    tx.query_all(stmt(
        &format!("SELECT {PO_EVENT_COLS} FROM proc_po_events WHERE po_id = $1::uuid ORDER BY seq"),
        vec![po_id.to_string().into()],
    ))
    .await?
    .iter()
    .map(po_event_decode)
    .collect()
}

pub struct PoFilter {
    pub lifecycle: Option<String>,
    pub party_id: Option<Uuid>,
    pub limit: i64,
    pub cursor: Option<String>,
}

pub async fn list_pos(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    filter: &PoFilter,
) -> Result<Vec<PurchaseOrder>, ProcurementError> {
    let mut sql = format!("SELECT {PO_COLS} FROM proc_purchase_orders WHERE entity_id = $1::uuid");
    let mut params: Vec<sea_orm::Value> = vec![entity_id.to_string().into()];
    let mut i = 2;
    if let Some(l) = &filter.lifecycle {
        sql += &format!(" AND lifecycle = ${i}");
        params.push(l.clone().into());
        i += 1;
    }
    if let Some(p) = &filter.party_id {
        sql += &format!(" AND party_id = ${i}::uuid");
        params.push(p.to_string().into());
        i += 1;
    }
    if let Some(c) = &filter.cursor {
        sql += &format!(" AND po_id::text > ${i}");
        params.push(c.clone().into());
        i += 1;
    }
    sql += &format!(" ORDER BY po_id LIMIT ${i}");
    params.push(filter.limit.clamp(1, 200).into());
    tx.query_all(stmt(&sql, params))
        .await?
        .iter()
        .map(po_decode)
        .collect()
}

// ===========================================================================
// proc_receipts + proc_receipt_lines + proc_receipt_events
// ===========================================================================

const RECEIPT_COLS: &str = "receipt_id::text, entity_id::text, po_id::text, doc_kind, \
     receipt_ref, ref_norm, doc_date::text, recorded_by_id::text, recorded_by_kind, lifecycle, \
     tolerance_work_item_id::text, evidence_id::text, decided_by_id::text, decided_at, \
     decided_command_id::text, event_seq::text, created_command_id::text, created_at, \
     updated_at, row_version::text";

fn receipt_decode(r: &QueryResult) -> Result<Receipt, ProcurementError> {
    Ok(Receipt {
        receipt_id: req_uuid(r, "receipt_id")?,
        entity_id: req_uuid(r, "entity_id")?,
        po_id: req_uuid(r, "po_id")?,
        doc_kind: ReceiptDocKind::parse(&req_str(r, "doc_kind")?)
            .ok_or_else(|| ProcurementError::dependency("doc_kind_decode"))?,
        receipt_ref: req_str(r, "receipt_ref")?,
        ref_norm: req_str(r, "ref_norm")?,
        doc_date: req_date(r, "doc_date")?,
        recorded_by_id: req_uuid(r, "recorded_by_id")?,
        recorded_by_kind: req_str(r, "recorded_by_kind")?,
        lifecycle: ReceiptLifecycle::parse(&req_str(r, "lifecycle")?)
            .ok_or_else(|| ProcurementError::dependency("lifecycle_decode"))?,
        tolerance_work_item_id: opt_uuid(r, "tolerance_work_item_id")?,
        evidence_id: opt_uuid(r, "evidence_id")?,
        decided_by_id: opt_uuid(r, "decided_by_id")?,
        decided_at: ts(r, "decided_at"),
        decided_command_id: opt_uuid(r, "decided_command_id")?,
        event_seq: req_i64(r, "event_seq")?,
        created_command_id: req_uuid(r, "created_command_id")?,
        created_at: ts(r, "created_at"),
        updated_at: ts(r, "updated_at"),
        row_version: req_i64(r, "row_version")?,
    })
}

pub async fn get_receipt(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    receipt_id: &Uuid,
) -> Result<Option<Receipt>, ProcurementError> {
    tx.query_one(stmt(
        &format!(
            "SELECT {RECEIPT_COLS} FROM proc_receipts \
                  WHERE entity_id = $1::uuid AND receipt_id = $2::uuid"
        ),
        vec![entity_id.to_string().into(), receipt_id.to_string().into()],
    ))
    .await?
    .map(|r| receipt_decode(&r))
    .transpose()
}

pub async fn get_receipt_for_update(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    receipt_id: &Uuid,
) -> Result<Option<Receipt>, ProcurementError> {
    crate::finance::inventory::lock_trace::note(
        crate::finance::inventory::lock_trace::LockEvent::Header {
            table: "proc_receipts",
            id: *receipt_id,
        },
    );
    tx.query_one(stmt(
        &format!(
            "SELECT {RECEIPT_COLS} FROM proc_receipts \
                  WHERE entity_id = $1::uuid AND receipt_id = $2::uuid FOR UPDATE"
        ),
        vec![entity_id.to_string().into(), receipt_id.to_string().into()],
    ))
    .await?
    .map(|r| receipt_decode(&r))
    .transpose()
}

/// The dedupe lookup — one physical document per (po, doc_kind, ref).
pub async fn get_receipt_by_ref(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    po_id: &Uuid,
    doc_kind: ReceiptDocKind,
    ref_norm: &str,
) -> Result<Option<Receipt>, ProcurementError> {
    tx.query_one(stmt(
        &format!(
            "SELECT {RECEIPT_COLS} FROM proc_receipts \
                  WHERE entity_id = $1::uuid AND po_id = $2::uuid AND doc_kind = $3 \
                  AND ref_norm = $4"
        ),
        vec![
            entity_id.to_string().into(),
            po_id.to_string().into(),
            doc_kind.as_str().into(),
            ref_norm.into(),
        ],
    ))
    .await?
    .map(|r| receipt_decode(&r))
    .transpose()
}

#[allow(clippy::too_many_arguments)]
pub async fn insert_receipt(
    tx: &DatabaseTransaction,
    r: &Receipt,
) -> Result<Receipt, ProcurementError> {
    let row = tx
        .query_one(stmt(
            &format!(
                "INSERT INTO proc_receipts (receipt_id, entity_id, po_id, doc_kind, receipt_ref, \
                 ref_norm, doc_date, recorded_by_id, recorded_by_kind, lifecycle, \
                 tolerance_work_item_id, evidence_id, event_seq, created_command_id) \
                 VALUES ($1::uuid,$2::uuid,$3::uuid,$4,$5,$6,$7::date,$8::uuid,$9,$10,$11::uuid,\
                 $12::uuid,$13,$14::uuid) \
                 ON CONFLICT (receipt_id) DO NOTHING RETURNING {RECEIPT_COLS}"
            ),
            vec![
                r.receipt_id.to_string().into(),
                r.entity_id.to_string().into(),
                r.po_id.to_string().into(),
                r.doc_kind.as_str().into(),
                r.receipt_ref.clone().into(),
                r.ref_norm.clone().into(),
                r.doc_date.to_db_string().into(),
                r.recorded_by_id.to_string().into(),
                r.recorded_by_kind.clone().into(),
                r.lifecycle.as_str().into(),
                opt_v(&r.tolerance_work_item_id),
                opt_v(&r.evidence_id),
                r.event_seq.into(),
                r.created_command_id.to_string().into(),
            ],
        ))
        .await?;
    match row {
        Some(rr) => receipt_decode(&rr),
        None => get_receipt(tx, &r.entity_id, &r.receipt_id)
            .await?
            .ok_or_else(|| ProcurementError::dependency("receipt_converge")),
    }
}

pub async fn decide_receipt_row(
    tx: &DatabaseTransaction,
    receipt: &Receipt,
    lifecycle: ReceiptLifecycle,
    decided_by: &Uuid,
    decided_command: &Uuid,
    event_seq: i64,
) -> Result<Receipt, ProcurementError> {
    tx.query_one(stmt(
        &format!(
            "UPDATE proc_receipts SET lifecycle = $2, decided_by_id = $3::uuid, \
             decided_at = NOW(), decided_command_id = $4::uuid, event_seq = $5, \
             row_version = row_version + 1 \
             WHERE receipt_id = $1::uuid RETURNING {RECEIPT_COLS}"
        ),
        vec![
            receipt.receipt_id.to_string().into(),
            lifecycle.as_str().into(),
            decided_by.to_string().into(),
            decided_command.to_string().into(),
            event_seq.into(),
        ],
    ))
    .await?
    .map(|r| receipt_decode(&r))
    .ok_or_else(|| ProcurementError::version_conflict("proc_receipts", receipt.receipt_id))?
}

pub async fn set_receipt_work_item(
    tx: &DatabaseTransaction,
    receipt: &Receipt,
    work_item_id: &Uuid,
    event_seq: i64,
) -> Result<Receipt, ProcurementError> {
    tx.query_one(stmt(
        &format!(
            "UPDATE proc_receipts SET tolerance_work_item_id = $2::uuid, event_seq = $3, \
             row_version = row_version + 1 \
             WHERE receipt_id = $1::uuid RETURNING {RECEIPT_COLS}"
        ),
        vec![
            receipt.receipt_id.to_string().into(),
            work_item_id.to_string().into(),
            event_seq.into(),
        ],
    ))
    .await?
    .map(|r| receipt_decode(&r))
    .ok_or_else(|| ProcurementError::version_conflict("proc_receipts", receipt.receipt_id))?
}

const RECEIPT_LINE_COLS: &str = "receipt_line_id::text, entity_id::text, receipt_id::text, \
     po_line_id::text, seq::text, kind, quantity::text, unit_price::text, value_amount::text";

fn receipt_line_decode(r: &QueryResult) -> Result<ReceiptLine, ProcurementError> {
    Ok(ReceiptLine {
        receipt_line_id: req_uuid(r, "receipt_line_id")?,
        entity_id: req_uuid(r, "entity_id")?,
        receipt_id: req_uuid(r, "receipt_id")?,
        po_line_id: req_uuid(r, "po_line_id")?,
        seq: req_i64(r, "seq")? as i32,
        kind: ReceiptLineKind::parse(&req_str(r, "kind")?)
            .ok_or_else(|| ProcurementError::dependency("kind_decode"))?,
        quantity: dec(r, "quantity")?,
        unit_price: dec(r, "unit_price")?,
        value_amount: dec(r, "value_amount")?,
    })
}

pub async fn insert_receipt_line(
    tx: &DatabaseTransaction,
    line: &ReceiptLine,
) -> Result<(), ProcurementError> {
    tx.execute(stmt(
        "INSERT INTO proc_receipt_lines (receipt_line_id, entity_id, receipt_id, po_line_id, \
         seq, kind, quantity, unit_price, value_amount) \
         VALUES ($1::uuid,$2::uuid,$3::uuid,$4::uuid,$5,$6,$7::numeric,$8::numeric,$9::numeric) \
         ON CONFLICT (receipt_id, po_line_id) DO NOTHING",
        vec![
            line.receipt_line_id.to_string().into(),
            line.entity_id.to_string().into(),
            line.receipt_id.to_string().into(),
            line.po_line_id.to_string().into(),
            line.seq.into(),
            line.kind.as_str().into(),
            line.quantity.to_string().into(),
            line.unit_price.to_string().into(),
            line.value_amount.to_string().into(),
        ],
    ))
    .await?;
    Ok(())
}

pub async fn list_receipt_lines(
    tx: &DatabaseTransaction,
    receipt_id: &Uuid,
) -> Result<Vec<ReceiptLine>, ProcurementError> {
    tx.query_all(stmt(
        &format!(
            "SELECT {RECEIPT_LINE_COLS} FROM proc_receipt_lines \
                  WHERE receipt_id = $1::uuid ORDER BY seq"
        ),
        vec![receipt_id.to_string().into()],
    ))
    .await?
    .iter()
    .map(receipt_line_decode)
    .collect()
}

#[allow(clippy::too_many_arguments)]
pub async fn insert_receipt_event(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    receipt_id: &Uuid,
    seq: i64,
    kind: ReceiptEventKind,
    detail: &serde_json::Value,
    command_id: &Uuid,
    event_id: &Uuid,
) -> Result<(), ProcurementError> {
    tx.execute(stmt(
        "INSERT INTO proc_receipt_events (event_id, entity_id, receipt_id, seq, kind, detail, \
         command_id) VALUES ($1::uuid,$2::uuid,$3::uuid,$4,$5,$6::jsonb,$7::uuid)",
        vec![
            event_id.to_string().into(),
            entity_id.to_string().into(),
            receipt_id.to_string().into(),
            seq.into(),
            kind.as_str().into(),
            detail.to_string().into(),
            command_id.to_string().into(),
        ],
    ))
    .await?;
    Ok(())
}

const RECEIPT_EVENT_COLS: &str = "event_id::text, entity_id::text, receipt_id::text, seq::text, \
     kind, detail::text, command_id::text, created_at";

fn receipt_event_decode(r: &QueryResult) -> Result<ReceiptEvent, ProcurementError> {
    Ok(ReceiptEvent {
        event_id: req_uuid(r, "event_id")?,
        entity_id: req_uuid(r, "entity_id")?,
        receipt_id: req_uuid(r, "receipt_id")?,
        seq: req_i64(r, "seq")?,
        kind: ReceiptEventKind::parse(&req_str(r, "kind")?)
            .ok_or_else(|| ProcurementError::dependency("kind_decode"))?,
        detail: opt_json(r, "detail")?,
        command_id: req_uuid(r, "command_id")?,
        created_at: ts(r, "created_at"),
    })
}

pub async fn list_receipt_events(
    tx: &DatabaseTransaction,
    receipt_id: &Uuid,
) -> Result<Vec<ReceiptEvent>, ProcurementError> {
    tx.query_all(stmt(
        &format!(
            "SELECT {RECEIPT_EVENT_COLS} FROM proc_receipt_events \
                  WHERE receipt_id = $1::uuid ORDER BY seq"
        ),
        vec![receipt_id.to_string().into()],
    ))
    .await?
    .iter()
    .map(receipt_event_decode)
    .collect()
}

pub async fn list_po_receipts(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    po_id: &Uuid,
) -> Result<Vec<Receipt>, ProcurementError> {
    tx.query_all(stmt(
        &format!(
            "SELECT {RECEIPT_COLS} FROM proc_receipts \
                  WHERE entity_id = $1::uuid AND po_id = $2::uuid \
                  ORDER BY doc_date, receipt_id"
        ),
        vec![entity_id.to_string().into(), po_id.to_string().into()],
    ))
    .await?
    .iter()
    .map(receipt_decode)
    .collect()
}

// ===========================================================================
// proc_link_refs — bill/settlement dedupe anchors
// ===========================================================================

/// One downstream-link row's recorded material — (qty, amount).
pub struct LinkRef {
    pub qty: Decimal,
    pub amount: Decimal,
    #[allow(dead_code)]
    pub command_id: Uuid,
}

/// Look up an existing link — the dedupe identity for a bill or
/// settlement reference against a PO line.
pub async fn get_link_ref(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    po_line_id: &Uuid,
    ref_kind: &str,
    reference: &str,
) -> Result<Option<LinkRef>, ProcurementError> {
    tx.query_one(stmt(
        "SELECT qty::text, amount::text, command_id::text FROM proc_link_refs \
         WHERE entity_id = $1::uuid AND po_line_id = $2::uuid AND ref_kind = $3 AND ref = $4",
        vec![
            entity_id.to_string().into(),
            po_line_id.to_string().into(),
            ref_kind.into(),
            reference.into(),
        ],
    ))
    .await?
    .map(|r| -> Result<LinkRef, ProcurementError> {
        Ok(LinkRef {
            qty: dec(&r, "qty")?,
            amount: dec(&r, "amount")?,
            command_id: req_uuid(&r, "command_id")?,
        })
    })
    .transpose()
}

/// Record a link — `ON CONFLICT DO NOTHING` keeps the first write as
/// the identity's truth.
#[allow(clippy::too_many_arguments)]
pub async fn insert_link_ref(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    po_id: &Uuid,
    po_line_id: &Uuid,
    ref_kind: &str,
    reference: &str,
    qty: Decimal,
    amount: Decimal,
    command_id: &Uuid,
) -> Result<bool, ProcurementError> {
    let n = tx
        .execute(stmt(
            "INSERT INTO proc_link_refs (link_id, entity_id, po_id, po_line_id, ref_kind, ref, \
             qty, amount, command_id) \
             VALUES ($1::uuid,$2::uuid,$3::uuid,$4::uuid,$5,$6,$7::numeric,$8::numeric,$9::uuid) \
             ON CONFLICT (entity_id, po_line_id, ref_kind, ref) DO NOTHING",
            vec![
                Uuid::new_v4().to_string().into(),
                entity_id.to_string().into(),
                po_id.to_string().into(),
                po_line_id.to_string().into(),
                ref_kind.into(),
                reference.into(),
                qty.to_string().into(),
                amount.to_string().into(),
                command_id.to_string().into(),
            ],
        ))
        .await?;
    Ok(n.rows_affected() > 0)
}

// ===========================================================================
// receiving goods into stock
// ===========================================================================

/// The stock item each catalog item links to (`catalog_items.inv_item_id`),
/// for the catalog items of ONE entity: an id of another entity is not
/// returned, so its line reads as not stock-linked, exactly like a free-text
/// line. Catalog items with no link are absent from the map.
pub async fn catalog_stock_items(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    catalog_item_ids: &[Uuid],
) -> Result<HashMap<Uuid, Uuid>, ProcurementError> {
    if catalog_item_ids.is_empty() {
        return Ok(HashMap::new());
    }
    let ids: Vec<String> = catalog_item_ids.iter().map(Uuid::to_string).collect();
    tx.query_all(stmt(
        "SELECT catalog_item_id::text AS catalog_item_id, inv_item_id::text AS inv_item_id \
         FROM catalog_items \
         WHERE entity_id = $1::uuid AND catalog_item_id = ANY($2::uuid[]) \
           AND inv_item_id IS NOT NULL",
        vec![entity_id.to_string().into(), ids.into()],
    ))
    .await?
    .iter()
    .map(|r| Ok((req_uuid(r, "catalog_item_id")?, req_uuid(r, "inv_item_id")?)))
    .collect()
}

/// Where a purchase order's goods were last put into stock: the newest
/// `RECEIPT` movement of `item_id` bound to a posted receipt of the order.
pub struct ReceivedMovement {
    pub movement_id: Uuid,
    pub warehouse_id: Uuid,
    pub location_id: Uuid,
}

/// The newest stock movement that put `item_id` into stock from a posted
/// receipt of `po_id`, if any. A vendor return takes its lineage and its
/// default warehouse from it; none means the goods were never put into stock.
pub async fn received_stock_movement(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    po_id: &Uuid,
    item_id: &Uuid,
) -> Result<Option<ReceivedMovement>, ProcurementError> {
    let row = tx
        .query_one(stmt(
            "SELECT m.movement_id::text AS movement_id, m.warehouse_id::text AS warehouse_id, \
                    m.location_id::text AS location_id \
             FROM proc_receipts r \
             JOIN inv_source_documents d ON d.entity_id = r.entity_id \
              AND d.kind = 'PURCHASE_RECEIPT' \
              AND d.external_ref = 'proc-receipt:' || r.receipt_id::text \
             JOIN inv_stock_movements m ON m.source_document_id = d.source_document_id \
              AND m.kind = 'RECEIPT' \
             WHERE r.entity_id = $1::uuid AND r.po_id = $2::uuid \
               AND r.doc_kind = 'RECEIPT' AND r.lifecycle = 'POSTED' \
               AND m.item_id = $3::uuid \
             ORDER BY m.created_at DESC, m.movement_id DESC LIMIT 1",
            vec![
                entity_id.to_string().into(),
                po_id.to_string().into(),
                item_id.to_string().into(),
            ],
        ))
        .await?;
    row.map(|r| {
        Ok(ReceivedMovement {
            movement_id: req_uuid(&r, "movement_id")?,
            warehouse_id: req_uuid(&r, "warehouse_id")?,
            location_id: req_uuid(&r, "location_id")?,
        })
    })
    .transpose()
}

/// The oldest posted goods receipt of `po_id` that has not been processed: no
/// `PURCHASE_RECEIPT` source document is registered for it, so its goods are
/// neither in stock nor accrued to GRNI (an approved tolerance receipt waits
/// here until it is put into stock). A return against the order is refused
/// while one exists, because the books hold nothing yet for it to take back.
pub async fn unprocessed_receipt(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    po_id: &Uuid,
) -> Result<Option<Uuid>, ProcurementError> {
    let row = tx
        .query_one(stmt(
            "SELECT r.receipt_id::text AS receipt_id FROM proc_receipts r \
             WHERE r.entity_id = $1::uuid AND r.po_id = $2::uuid \
               AND r.doc_kind = 'RECEIPT' AND r.lifecycle = 'POSTED' \
               AND NOT EXISTS (SELECT 1 FROM inv_source_documents d \
                    WHERE d.entity_id = r.entity_id AND d.kind = 'PURCHASE_RECEIPT' \
                      AND d.external_ref = 'proc-receipt:' || r.receipt_id::text) \
             ORDER BY r.doc_date, r.receipt_id LIMIT 1",
            vec![entity_id.to_string().into(), po_id.to_string().into()],
        ))
        .await?;
    row.map(|r| req_uuid(&r, "receipt_id")).transpose()
}
