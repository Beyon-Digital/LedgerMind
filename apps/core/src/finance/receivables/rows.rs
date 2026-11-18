//! Row access for the receivables lane — every statement goes through
//! `rowutil::stmt` with explicit `::text` casts on non-text columns; the
//! row decoders build typed structs. No `MAX()`-based sequencing: the
//! per-item event ordinal comes from the locked `event_seq` counter.

use chrono::NaiveDate;
use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DatabaseTransaction};
use uuid::Uuid;

use super::digest;
use super::error::ReceivableError;
use super::rowutil as ru;
use super::types::*;
use crate::finance::context::AccountingDate;

fn money(d: &Decimal) -> sea_orm::Value {
    crate::render::format_money(d).into()
}

fn parse_money(raw: String, col: &str) -> Result<Decimal, ReceivableError> {
    raw.parse()
        .map_err(|_| ReceivableError::dependency(format!("{col}_decode")))
}

fn parse_date(raw: String, col: &str) -> Result<AccountingDate, ReceivableError> {
    let naive: NaiveDate = raw
        .parse()
        .map_err(|_| ReceivableError::dependency(format!("{col}_decode")))?;
    Ok(AccountingDate::from_naive(naive))
}

const ITEM_COLUMNS: &str = "open_item_id::text AS open_item_id, \
     entity_id::text AS entity_id, origin_header_id::text AS origin_header_id, \
     party_id::text AS party_id, book_id::text AS book_id, document_number, \
     currency, original_amount::text AS original_amount, posted_date::text AS posted_date, \
     due_date::text AS due_date, early_discount_percent::text AS early_discount_percent, \
     early_discount_before::text AS early_discount_before, \
     control_account_id::text AS control_account_id, control_account_number, \
     issue_journal_id::text AS issue_journal_id, snapshot_digest, lifecycle, \
     dispute_state, dispute_reason, dispute_work_item_id::text AS dispute_work_item_id, \
     promised_date::text AS promised_date, promise_note, \
     allocated_total::text AS allocated_total, open_amount::text AS open_amount, \
     event_seq::text AS event_seq, \
     settled_at, closed_at, closed_command_id::text AS closed_command_id, close_kind, \
     created_command_id::text AS created_command_id, created_at, updated_at, \
     row_version::text AS row_version";

fn decode_item(row: &sea_orm::QueryResult) -> Result<OpenItem, ReceivableError> {
    let i64_col = |col: &str| -> Result<i64, ReceivableError> {
        ru::req_str(row, col)?
            .parse()
            .map_err(|_| ReceivableError::dependency(format!("{col}_decode")))
    };
    Ok(OpenItem {
        open_item_id: ru::req_uuid(row, "open_item_id")?,
        entity_id: ru::req_uuid(row, "entity_id")?,
        origin_header_id: ru::req_uuid(row, "origin_header_id")?,
        party_id: ru::req_uuid(row, "party_id")?,
        book_id: ru::req_uuid(row, "book_id")?,
        document_number: ru::req_str(row, "document_number")?,
        currency: ru::req_str(row, "currency")?,
        original_amount: parse_money(ru::req_str(row, "original_amount")?, "original_amount")?,
        posted_date: parse_date(ru::req_str(row, "posted_date")?, "posted_date")?,
        due_date: parse_date(ru::req_str(row, "due_date")?, "due_date")?,
        early_discount_percent: ru::opt_str(row, "early_discount_percent")?
            .map(|v| v.parse())
            .transpose()
            .map_err(|_| ReceivableError::dependency("early_discount_decode"))?,
        early_discount_before: ru::opt_str(row, "early_discount_before")?
            .map(|v| parse_date(v, "early_discount_before"))
            .transpose()?,
        control_account_id: ru::req_uuid(row, "control_account_id")?,
        control_account_number: ru::req_str(row, "control_account_number")?,
        issue_journal_id: ru::req_uuid(row, "issue_journal_id")?,
        snapshot_digest: ru::req_str(row, "snapshot_digest")?,
        lifecycle: OpenItemLifecycle::parse(&ru::req_str(row, "lifecycle")?)
            .ok_or_else(|| ReceivableError::dependency("lifecycle_decode"))?,
        dispute_state: DisputeState::parse(&ru::req_str(row, "dispute_state")?)
            .ok_or_else(|| ReceivableError::dependency("dispute_state_decode"))?,
        dispute_reason: ru::opt_str(row, "dispute_reason")?,
        dispute_work_item_id: ru::opt_uuid(row, "dispute_work_item_id")?,
        promised_date: ru::opt_str(row, "promised_date")?
            .map(|v| parse_date(v, "promised_date"))
            .transpose()?,
        promise_note: ru::opt_str(row, "promise_note")?,
        allocated_total: parse_money(ru::req_str(row, "allocated_total")?, "allocated_total")?,
        open_amount: parse_money(ru::req_str(row, "open_amount")?, "open_amount")?,
        event_seq: i64_col("event_seq")?,
        settled_at: ru::ts(row, "settled_at"),
        closed_at: ru::ts(row, "closed_at"),
        closed_command_id: ru::opt_uuid(row, "closed_command_id")?,
        close_kind: ru::opt_str(row, "close_kind")?.and_then(|v| CloseKind::parse(&v)),
        created_command_id: ru::req_uuid(row, "created_command_id")?,
        created_at: ru::ts(row, "created_at"),
        updated_at: ru::ts(row, "updated_at"),
        row_version: i64_col("row_version")?,
    })
}

const SETTLEMENT_COLUMNS: &str = "settlement_id::text AS settlement_id, \
     entity_id::text AS entity_id, kind, source_ref, \
     party_id::text AS party_id, book_id::text AS book_id, currency, \
     declared_total::text AS declared_total, allocated_total::text AS allocated_total, \
     residual::text AS residual, accounting_date::text AS accounting_date, \
     journal_id::text AS journal_id, lifecycle, \
     created_command_id::text AS created_command_id, created_at, row_version::text AS row_version";

fn decode_settlement(row: &sea_orm::QueryResult) -> Result<SettlementSource, ReceivableError> {
    Ok(SettlementSource {
        settlement_id: ru::req_uuid(row, "settlement_id")?,
        entity_id: ru::req_uuid(row, "entity_id")?,
        kind: SettlementKind::parse(&ru::req_str(row, "kind")?)
            .ok_or_else(|| ReceivableError::dependency("settlement_kind_decode"))?,
        source_ref: ru::req_str(row, "source_ref")?,
        party_id: ru::req_uuid(row, "party_id")?,
        book_id: ru::opt_uuid(row, "book_id")?,
        currency: ru::req_str(row, "currency")?,
        declared_total: parse_money(ru::req_str(row, "declared_total")?, "declared_total")?,
        allocated_total: parse_money(ru::req_str(row, "allocated_total")?, "allocated_total")?,
        residual: parse_money(ru::req_str(row, "residual")?, "residual")?,
        accounting_date: parse_date(ru::req_str(row, "accounting_date")?, "accounting_date")?,
        journal_id: ru::opt_uuid(row, "journal_id")?,
        lifecycle: SettlementLifecycle::parse(&ru::req_str(row, "lifecycle")?)
            .ok_or_else(|| ReceivableError::dependency("settlement_lifecycle_decode"))?,
        created_command_id: ru::req_uuid(row, "created_command_id")?,
        created_at: ru::ts(row, "created_at"),
        row_version: ru::req_str(row, "row_version")?
            .parse()
            .map_err(|_| ReceivableError::dependency("row_version_decode"))?,
    })
}

const ALLOCATION_COLUMNS: &str = "allocation_id::text AS allocation_id, \
     entity_id::text AS entity_id, open_item_id::text AS open_item_id, \
     settlement_id::text AS settlement_id, seq::text AS seq, kind, \
     amount::text AS amount, currency, accounting_date::text AS accounting_date, \
     payment_id::text AS payment_id, journal_id::text AS journal_id, \
     reverses_allocation_id::text AS reverses_allocation_id, \
     command_id::text AS command_id, created_at";

fn decode_allocation(row: &sea_orm::QueryResult) -> Result<AllocationEvent, ReceivableError> {
    Ok(AllocationEvent {
        allocation_id: ru::req_uuid(row, "allocation_id")?,
        entity_id: ru::req_uuid(row, "entity_id")?,
        open_item_id: ru::req_uuid(row, "open_item_id")?,
        settlement_id: ru::req_uuid(row, "settlement_id")?,
        seq: ru::req_str(row, "seq")?
            .parse()
            .map_err(|_| ReceivableError::dependency("seq_decode"))?,
        kind: AllocationKind::parse(&ru::req_str(row, "kind")?)
            .ok_or_else(|| ReceivableError::dependency("allocation_kind_decode"))?,
        amount: parse_money(ru::req_str(row, "amount")?, "amount")?,
        currency: ru::req_str(row, "currency")?,
        accounting_date: parse_date(ru::req_str(row, "accounting_date")?, "accounting_date")?,
        payment_id: ru::opt_uuid(row, "payment_id")?,
        journal_id: ru::opt_uuid(row, "journal_id")?,
        reverses_allocation_id: ru::opt_uuid(row, "reverses_allocation_id")?,
        command_id: ru::req_uuid(row, "command_id")?,
        created_at: ru::ts(row, "created_at"),
    })
}

const EVENT_COLUMNS: &str = "event_id::text AS event_id, entity_id::text AS entity_id, \
     open_item_id::text AS open_item_id, seq::text AS seq, kind, detail::text AS detail, \
     allocation_id::text AS allocation_id, command_id::text AS command_id, created_at";

fn decode_event(row: &sea_orm::QueryResult) -> Result<OpenItemEvent, ReceivableError> {
    Ok(OpenItemEvent {
        event_id: ru::req_uuid(row, "event_id")?,
        entity_id: ru::req_uuid(row, "entity_id")?,
        open_item_id: ru::req_uuid(row, "open_item_id")?,
        seq: ru::req_str(row, "seq")?
            .parse()
            .map_err(|_| ReceivableError::dependency("seq_decode"))?,
        kind: match ru::req_str(row, "kind")?.as_str() {
            "MATERIALIZED" => ItemEventKind::Materialized,
            "ALLOCATED" => ItemEventKind::Allocated,
            "UNALLOCATED" => ItemEventKind::Unallocated,
            "DISPUTED" => ItemEventKind::Disputed,
            "DISPUTE_RESOLVED" => ItemEventKind::DisputeResolved,
            "PROMISE_SET" => ItemEventKind::PromiseSet,
            "WRITTEN_OFF" => ItemEventKind::WrittenOff,
            "CLOSED" => ItemEventKind::Closed,
            "REOPENED" => ItemEventKind::Reopened,
            other => {
                return Err(ReceivableError::dependency(format!(
                    "event_kind_decode:{other}"
                )))
            }
        },
        detail: ru::opt_json(row, "detail")?.unwrap_or(serde_json::Value::Null),
        allocation_id: ru::opt_uuid(row, "allocation_id")?,
        command_id: ru::req_uuid(row, "command_id")?,
        created_at: ru::ts(row, "created_at"),
    })
}

// ---------------------------------------------------------------------------
// Open items
// ---------------------------------------------------------------------------

pub async fn get_open_item(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    open_item_id: &Uuid,
) -> Result<Option<OpenItem>, ReceivableError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "SELECT {ITEM_COLUMNS} FROM ar_open_items \
                 WHERE entity_id = $1::uuid AND open_item_id = $2::uuid"
            ),
            vec![
                entity_id.to_string().into(),
                open_item_id.to_string().into(),
            ],
        ))
        .await
        .map_err(ReceivableError::storage)?;
    row.map(|r| decode_item(&r)).transpose()
}

pub async fn get_open_item_for_update(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    open_item_id: &Uuid,
) -> Result<Option<OpenItem>, ReceivableError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "SELECT {ITEM_COLUMNS} FROM ar_open_items \
                 WHERE entity_id = $1::uuid AND open_item_id = $2::uuid \
                 FOR UPDATE"
            ),
            vec![
                entity_id.to_string().into(),
                open_item_id.to_string().into(),
            ],
        ))
        .await
        .map_err(ReceivableError::storage)?;
    row.map(|r| decode_item(&r)).transpose()
}

pub async fn get_open_item_by_header(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    origin_header_id: &Uuid,
) -> Result<Option<OpenItem>, ReceivableError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "SELECT {ITEM_COLUMNS} FROM ar_open_items \
                 WHERE entity_id = $1::uuid AND origin_header_id = $2::uuid"
            ),
            vec![
                entity_id.to_string().into(),
                origin_header_id.to_string().into(),
            ],
        ))
        .await
        .map_err(ReceivableError::storage)?;
    row.map(|r| decode_item(&r)).transpose()
}

/// Insert the open item; `Ok(None)` when the origin already has one —
/// materialization is idempotent by `(entity_id, origin_header_id)`.
#[allow(clippy::too_many_arguments)]
pub async fn insert_open_item(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    item: &OpenItem,
) -> Result<Option<OpenItem>, ReceivableError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "INSERT INTO ar_open_items \
                 (open_item_id, entity_id, origin_header_id, party_id, book_id, \
                  document_number, currency, original_amount, posted_date, due_date, \
                  early_discount_percent, early_discount_before, \
                  control_account_id, control_account_number, issue_journal_id, \
                  snapshot_digest, lifecycle, dispute_state, \
                  allocated_total, open_amount, event_seq, created_command_id) \
                 VALUES ($1::uuid,$2::uuid,$3::uuid,$4::uuid,$5::uuid,$6,$7, \
                  $8::numeric,$9::date,$10::date,$11::numeric,$12::date, \
                  $13::uuid,$14,$15::uuid,$16,'OPEN','NONE',0,$17::numeric,$18,$19::uuid) \
                 ON CONFLICT (entity_id, origin_header_id) DO NOTHING \
                 RETURNING {ITEM_COLUMNS}"
            ),
            vec![
                item.open_item_id.to_string().into(),
                entity_id.to_string().into(),
                item.origin_header_id.to_string().into(),
                item.party_id.to_string().into(),
                item.book_id.to_string().into(),
                item.document_number.clone().into(),
                item.currency.clone().into(),
                money(&item.original_amount),
                item.posted_date.to_db_string().into(),
                item.due_date.to_db_string().into(),
                item.early_discount_percent.map(|d| d.to_string()).into(),
                item.early_discount_before.map(|d| d.to_db_string()).into(),
                item.control_account_id.to_string().into(),
                item.control_account_number.clone().into(),
                item.issue_journal_id.to_string().into(),
                item.snapshot_digest.clone().into(),
                money(&item.open_amount),
                item.event_seq.into(),
                item.created_command_id.to_string().into(),
            ],
        ))
        .await
        .map_err(ReceivableError::storage)?;
    row.map(|r| decode_item(&r)).transpose()
}

/// Persist the derived balance fields and (optionally) lifecycle/collections
/// updates under the row's optimistic version. `event_seq` is already the
/// next free ordinal — bumped once per event the command wrote.
#[allow(clippy::too_many_arguments)]
pub async fn update_open_item(
    tx: &DatabaseTransaction,
    item: &OpenItem,
    allocated_total: &Decimal,
    open_amount: &Decimal,
    lifecycle: OpenItemLifecycle,
    event_seq: i64,
    dispute_state: DisputeState,
    dispute_reason: Option<&str>,
    dispute_work_item_id: Option<Uuid>,
    promised_date: Option<AccountingDate>,
    promise_note: Option<&str>,
    settled_at: Option<chrono::DateTime<chrono::Utc>>,
    closed_command_id: Option<Uuid>,
    close_kind: Option<CloseKind>,
) -> Result<OpenItem, ReceivableError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "UPDATE ar_open_items SET \
                 allocated_total = $3::numeric, open_amount = $4::numeric, \
                 lifecycle = $5, event_seq = $6, \
                 dispute_state = $7, dispute_reason = $8, dispute_work_item_id = $9::uuid, \
                 promised_date = $10::date, promise_note = $11, \
                 settled_at = $12::timestamptz, \
                 closed_at = $13::timestamptz, closed_command_id = $14::uuid, \
                 close_kind = $15, \
                 updated_at = NOW(), row_version = row_version + 1 \
                 WHERE entity_id = $1::uuid AND open_item_id = $2::uuid \
                   AND row_version = $16 \
                 RETURNING {ITEM_COLUMNS}"
            ),
            vec![
                item.entity_id.to_string().into(),
                item.open_item_id.to_string().into(),
                money(allocated_total),
                money(open_amount),
                lifecycle.as_str().into(),
                event_seq.into(),
                dispute_state.as_str().into(),
                dispute_reason.into(),
                dispute_work_item_id.map(|u| u.to_string()).into(),
                promised_date.map(|d| d.to_db_string()).into(),
                promise_note.into(),
                settled_at.map(|t| t.to_rfc3339()).into(),
                // closed_at stamps on close; reopen clears it via the
                // caller passing None + the guard's transition check.
                if close_kind.is_some() {
                    Some(chrono::Utc::now().to_rfc3339())
                } else {
                    None::<String>
                }
                .into(),
                closed_command_id.map(|u| u.to_string()).into(),
                close_kind.map(|k| k.as_str()).into(),
                item.row_version.into(),
            ],
        ))
        .await
        .map_err(ReceivableError::storage)?;
    row.map(|r| decode_item(&r))
        .transpose()?
        .ok_or_else(|| ReceivableError::version_conflict("ar_open_items", item.open_item_id))
}

// ---------------------------------------------------------------------------
// Settlement sources
// ---------------------------------------------------------------------------

pub async fn get_settlement(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    settlement_id: &Uuid,
) -> Result<Option<SettlementSource>, ReceivableError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "SELECT {SETTLEMENT_COLUMNS} FROM ar_settlement_sources \
                 WHERE entity_id = $1::uuid AND settlement_id = $2::uuid"
            ),
            vec![
                entity_id.to_string().into(),
                settlement_id.to_string().into(),
            ],
        ))
        .await
        .map_err(ReceivableError::storage)?;
    row.map(|r| decode_settlement(&r)).transpose()
}

pub async fn get_settlement_for_update(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    settlement_id: &Uuid,
) -> Result<Option<SettlementSource>, ReceivableError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "SELECT {SETTLEMENT_COLUMNS} FROM ar_settlement_sources \
                 WHERE entity_id = $1::uuid AND settlement_id = $2::uuid \
                 FOR UPDATE"
            ),
            vec![
                entity_id.to_string().into(),
                settlement_id.to_string().into(),
            ],
        ))
        .await
        .map_err(ReceivableError::storage)?;
    row.map(|r| decode_settlement(&r)).transpose()
}

pub async fn get_settlement_by_ref(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    kind: SettlementKind,
    source_ref: &str,
) -> Result<Option<SettlementSource>, ReceivableError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "SELECT {SETTLEMENT_COLUMNS} FROM ar_settlement_sources \
                 WHERE entity_id = $1::uuid AND kind = $2 AND source_ref = $3"
            ),
            vec![
                entity_id.to_string().into(),
                kind.as_str().into(),
                source_ref.into(),
            ],
        ))
        .await
        .map_err(ReceivableError::storage)?;
    row.map(|r| decode_settlement(&r)).transpose()
}

pub async fn get_settlement_by_ref_for_update(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    kind: SettlementKind,
    source_ref: &str,
) -> Result<Option<SettlementSource>, ReceivableError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "SELECT {SETTLEMENT_COLUMNS} FROM ar_settlement_sources \
                 WHERE entity_id = $1::uuid AND kind = $2 AND source_ref = $3 \
                 FOR UPDATE"
            ),
            vec![
                entity_id.to_string().into(),
                kind.as_str().into(),
                source_ref.into(),
            ],
        ))
        .await
        .map_err(ReceivableError::storage)?;
    row.map(|r| decode_settlement(&r)).transpose()
}

/// Insert a settlement source — deterministic identity per
/// (entity, kind, source_ref); `Ok(None)` on a natural-key race means the
/// caller re-reads under `FOR UPDATE`.
pub async fn insert_settlement(
    tx: &DatabaseTransaction,
    s: &SettlementSource,
) -> Result<Option<SettlementSource>, ReceivableError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "INSERT INTO ar_settlement_sources \
                 (settlement_id, entity_id, kind, source_ref, party_id, book_id, \
                  currency, declared_total, allocated_total, residual, accounting_date, \
                  journal_id, lifecycle, created_command_id) \
                 VALUES ($1::uuid,$2::uuid,$3,$4,$5::uuid,$6::uuid,$7, \
                  $8::numeric,0,$8::numeric,$9::date,$10::uuid,'OPEN',$11::uuid) \
                 ON CONFLICT DO NOTHING \
                 RETURNING {SETTLEMENT_COLUMNS}"
            ),
            vec![
                s.settlement_id.to_string().into(),
                s.entity_id.to_string().into(),
                s.kind.as_str().into(),
                s.source_ref.clone().into(),
                s.party_id.to_string().into(),
                s.book_id.map(|b| b.to_string()).into(),
                s.currency.clone().into(),
                money(&s.declared_total),
                s.accounting_date.to_db_string().into(),
                s.journal_id.map(|j| j.to_string()).into(),
                s.created_command_id.to_string().into(),
            ],
        ))
        .await
        .map_err(ReceivableError::storage)?;
    row.map(|r| decode_settlement(&r)).transpose()
}

/// Apply/undo `delta` (signed) on the settlement's allocated side —
/// residual derives in the CHECK. Sets EXHAUSTED/OPEN per the result.
pub async fn update_settlement_balances(
    tx: &DatabaseTransaction,
    s: &SettlementSource,
    allocated_total: &Decimal,
    residual: &Decimal,
    lifecycle: SettlementLifecycle,
    journal_id: Option<Uuid>,
) -> Result<SettlementSource, ReceivableError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "UPDATE ar_settlement_sources SET \
                 allocated_total = $3::numeric, residual = $4::numeric, \
                 lifecycle = $5, journal_id = COALESCE(journal_id, $6::uuid), \
                 updated_at = NOW(), row_version = row_version + 1 \
                 WHERE entity_id = $1::uuid AND settlement_id = $2::uuid \
                   AND row_version = $7 \
                 RETURNING {SETTLEMENT_COLUMNS}"
            ),
            vec![
                s.entity_id.to_string().into(),
                s.settlement_id.to_string().into(),
                money(allocated_total),
                money(residual),
                lifecycle.as_str().into(),
                journal_id.map(|j| j.to_string()).into(),
                s.row_version.into(),
            ],
        ))
        .await
        .map_err(ReceivableError::storage)?;
    row.map(|r| decode_settlement(&r))
        .transpose()?
        .ok_or_else(|| ReceivableError::version_conflict("ar_settlement_sources", s.settlement_id))
}

// ---------------------------------------------------------------------------
// Allocation events + item events (append-only)
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
pub async fn insert_allocation(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    open_item_id: &Uuid,
    settlement_id: &Uuid,
    seq: i64,
    kind: AllocationKind,
    amount: &Decimal,
    currency: &str,
    accounting_date: &AccountingDate,
    payment_id: Option<Uuid>,
    journal_id: Option<Uuid>,
    reverses_allocation_id: Option<Uuid>,
    command_id: &Uuid,
    allocation_id: &Uuid,
) -> Result<(), ReceivableError> {
    tx.execute(ru::stmt(
        "INSERT INTO ar_allocation_events \
         (allocation_id, entity_id, open_item_id, settlement_id, seq, kind, \
          amount, currency, accounting_date, payment_id, journal_id, \
          reverses_allocation_id, command_id) \
         VALUES ($1::uuid,$2::uuid,$3::uuid,$4::uuid,$5,$6,$7::numeric,$8, \
          $9::date,$10::uuid,$11::uuid,$12::uuid,$13::uuid)",
        vec![
            allocation_id.to_string().into(),
            entity_id.to_string().into(),
            open_item_id.to_string().into(),
            settlement_id.to_string().into(),
            seq.into(),
            kind.as_str().into(),
            money(amount),
            currency.into(),
            accounting_date.to_db_string().into(),
            payment_id.map(|u| u.to_string()).into(),
            journal_id.map(|u| u.to_string()).into(),
            reverses_allocation_id.map(|u| u.to_string()).into(),
            command_id.to_string().into(),
        ],
    ))
    .await
    .map_err(ReceivableError::storage)?;
    Ok(())
}

pub async fn get_allocation(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    allocation_id: &Uuid,
) -> Result<Option<AllocationEvent>, ReceivableError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "SELECT {ALLOCATION_COLUMNS} FROM ar_allocation_events \
                 WHERE entity_id = $1::uuid AND allocation_id = $2::uuid"
            ),
            vec![
                entity_id.to_string().into(),
                allocation_id.to_string().into(),
            ],
        ))
        .await
        .map_err(ReceivableError::storage)?;
    row.map(|r| decode_allocation(&r)).transpose()
}

/// An APPLY row's reversal, if one exists (the unique index guarantees ≤1).
pub async fn get_reversal_of(
    tx: &DatabaseTransaction,
    allocation_id: &Uuid,
) -> Result<Option<AllocationEvent>, ReceivableError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "SELECT {ALLOCATION_COLUMNS} FROM ar_allocation_events \
                 WHERE reverses_allocation_id = $1::uuid"
            ),
            vec![allocation_id.to_string().into()],
        ))
        .await
        .map_err(ReceivableError::storage)?;
    row.map(|r| decode_allocation(&r)).transpose()
}

pub async fn list_allocations_for_item(
    tx: &DatabaseTransaction,
    open_item_id: &Uuid,
) -> Result<Vec<AllocationEvent>, ReceivableError> {
    let rows = tx
        .query_all(ru::stmt(
            &format!(
                "SELECT {ALLOCATION_COLUMNS} FROM ar_allocation_events \
                 WHERE open_item_id = $1::uuid ORDER BY seq"
            ),
            vec![open_item_id.to_string().into()],
        ))
        .await
        .map_err(ReceivableError::storage)?;
    rows.iter().map(decode_allocation).collect()
}

pub async fn list_allocations_for_settlement(
    tx: &DatabaseTransaction,
    settlement_id: &Uuid,
) -> Result<Vec<AllocationEvent>, ReceivableError> {
    let rows = tx
        .query_all(ru::stmt(
            &format!(
                "SELECT {ALLOCATION_COLUMNS} FROM ar_allocation_events \
                 WHERE settlement_id = $1::uuid ORDER BY seq"
            ),
            vec![settlement_id.to_string().into()],
        ))
        .await
        .map_err(ReceivableError::storage)?;
    rows.iter().map(decode_allocation).collect()
}

#[allow(clippy::too_many_arguments)]
pub async fn insert_item_event(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    open_item_id: &Uuid,
    seq: i64,
    kind: ItemEventKind,
    detail: &serde_json::Value,
    allocation_id: Option<Uuid>,
    command_id: &Uuid,
    event_id: &Uuid,
) -> Result<(), ReceivableError> {
    tx.execute(ru::stmt(
        "INSERT INTO ar_open_item_events \
         (event_id, entity_id, open_item_id, seq, kind, detail, allocation_id, command_id) \
         VALUES ($1::uuid,$2::uuid,$3::uuid,$4,$5,$6::jsonb,$7::uuid,$8::uuid)",
        vec![
            event_id.to_string().into(),
            entity_id.to_string().into(),
            open_item_id.to_string().into(),
            seq.into(),
            kind.as_str().into(),
            detail.to_string().into(),
            allocation_id.map(|u| u.to_string()).into(),
            command_id.to_string().into(),
        ],
    ))
    .await
    .map_err(ReceivableError::storage)?;
    Ok(())
}

pub async fn list_item_events(
    tx: &DatabaseTransaction,
    open_item_id: &Uuid,
) -> Result<Vec<OpenItemEvent>, ReceivableError> {
    let rows = tx
        .query_all(ru::stmt(
            &format!(
                "SELECT {EVENT_COLUMNS} FROM ar_open_item_events \
                 WHERE open_item_id = $1::uuid ORDER BY seq"
            ),
            vec![open_item_id.to_string().into()],
        ))
        .await
        .map_err(ReceivableError::storage)?;
    rows.iter().map(decode_event).collect()
}

// ---------------------------------------------------------------------------
// List reads (keyset on (due_date, open_item_id))
// ---------------------------------------------------------------------------

pub struct OpenItemFilter {
    pub party_id: Option<Uuid>,
    pub lifecycle: Option<OpenItemLifecycle>,
    pub dispute_state: Option<DisputeState>,
    /// Cursor `"{due_date}|{open_item_id}"` — exclusive lower bound on the
    /// (due_date, open_item_id) sort.
    pub cursor: Option<String>,
    pub limit: i64,
}

pub async fn list_open_items(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    filter: &OpenItemFilter,
) -> Result<Vec<OpenItem>, ReceivableError> {
    let mut sql = format!("SELECT {ITEM_COLUMNS} FROM ar_open_items WHERE entity_id = $1::uuid");
    let mut params: Vec<sea_orm::Value> = vec![entity_id.to_string().into()];
    if let Some(p) = filter.party_id {
        params.push(p.to_string().into());
        sql.push_str(&format!(
            " AND party_id IN (SELECT party_family(${}::uuid))",
            params.len()
        ));
    }
    if let Some(l) = filter.lifecycle {
        params.push(l.as_str().into());
        sql.push_str(&format!(" AND lifecycle = ${}", params.len()));
    }
    if let Some(d) = filter.dispute_state {
        params.push(d.as_str().into());
        sql.push_str(&format!(" AND dispute_state = ${}", params.len()));
    }
    if let Some(c) = &filter.cursor {
        let (due, id) = c
            .split_once('|')
            .ok_or_else(|| ReceivableError::forbidden("cursor_malformed"))?;
        params.push(due.to_string().into());
        params.push(id.to_string().into());
        sql.push_str(&format!(
            " AND (due_date, open_item_id) > (${}::date, ${}::uuid)",
            params.len() - 1,
            params.len()
        ));
    }
    params.push(filter.limit.clamp(1, 200).into());
    sql.push_str(&format!(
        " ORDER BY due_date ASC, open_item_id ASC LIMIT ${}",
        params.len()
    ));
    let rows = tx
        .query_all(ru::stmt(&sql, params))
        .await
        .map_err(ReceivableError::storage)?;
    rows.iter().map(decode_item).collect()
}

/// Keyset cursor for the next page.
pub fn list_cursor(item: &OpenItem) -> String {
    format!("{}|{}", item.due_date.to_db_string(), item.open_item_id)
}

// ---------------------------------------------------------------------------
// Conversions
// ---------------------------------------------------------------------------

pub async fn get_conversion_by_quote(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    quote_header_id: &Uuid,
) -> Result<Option<DocumentConversion>, ReceivableError> {
    let row = tx
        .query_one(ru::stmt(
            "SELECT conversion_id::text AS conversion_id, entity_id::text AS entity_id, \
             quote_header_id::text AS quote_header_id, invoice_header_id::text AS invoice_header_id, \
             command_id::text AS command_id, created_at \
             FROM ar_document_conversions \
             WHERE entity_id = $1::uuid AND quote_header_id = $2::uuid",
            vec![
                entity_id.to_string().into(),
                quote_header_id.to_string().into(),
            ],
        ))
        .await
        .map_err(ReceivableError::storage)?;
    row.map(|r| decode_conversion(&r)).transpose()
}

fn decode_conversion(row: &sea_orm::QueryResult) -> Result<DocumentConversion, ReceivableError> {
    Ok(DocumentConversion {
        conversion_id: ru::req_uuid(row, "conversion_id")?,
        entity_id: ru::req_uuid(row, "entity_id")?,
        quote_header_id: ru::req_uuid(row, "quote_header_id")?,
        invoice_header_id: ru::req_uuid(row, "invoice_header_id")?,
        command_id: ru::req_uuid(row, "command_id")?,
        created_at: ru::ts(row, "created_at"),
    })
}

pub async fn insert_conversion(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    quote_header_id: &Uuid,
    invoice_header_id: &Uuid,
    command_id: &Uuid,
) -> Result<Uuid, ReceivableError> {
    let conversion_id = digest::conversion_identity(entity_id, quote_header_id);
    tx.execute(ru::stmt(
        "INSERT INTO ar_document_conversions \
         (conversion_id, entity_id, quote_header_id, invoice_header_id, command_id) \
         VALUES ($1::uuid,$2::uuid,$3::uuid,$4::uuid,$5::uuid) \
         ON CONFLICT (entity_id, quote_header_id) DO NOTHING",
        vec![
            conversion_id.to_string().into(),
            entity_id.to_string().into(),
            quote_header_id.to_string().into(),
            invoice_header_id.to_string().into(),
            command_id.to_string().into(),
        ],
    ))
    .await
    .map_err(ReceivableError::storage)?;
    Ok(conversion_id)
}

// ---------------------------------------------------------------------------
// C02 schedule + document-payment writes (the allocation lane owns the
// settlement facts on a document — §11.3/§11.4).
// ---------------------------------------------------------------------------

/// The issued document's due-settlement schedule row (C02 writes seq=1
/// at issue). Returns (schedule_id, due_date, early_discount_*).
pub struct ScheduleRow {
    pub schedule_id: Uuid,
    pub due_date: AccountingDate,
    pub amount: Decimal,
    pub early_discount_percent: Option<Decimal>,
    pub early_discount_before: Option<AccountingDate>,
    pub state: String,
}

pub async fn get_schedule(
    tx: &DatabaseTransaction,
    header_id: &Uuid,
) -> Result<Option<ScheduleRow>, ReceivableError> {
    let row = tx
        .query_one(ru::stmt(
            "SELECT schedule_id::text AS schedule_id, due_date::text AS due_date, \
             amount::text AS amount, early_discount_percent::text AS early_discount_percent, \
             early_discount_before::text AS early_discount_before, state \
             FROM commercial_document_schedules \
             WHERE header_id = $1::uuid ORDER BY seq LIMIT 1",
            vec![header_id.to_string().into()],
        ))
        .await
        .map_err(ReceivableError::storage)?;
    row.map(|r| -> Result<ScheduleRow, ReceivableError> {
        Ok(ScheduleRow {
            schedule_id: ru::req_uuid(&r, "schedule_id")?,
            due_date: parse_date(ru::req_str(&r, "due_date")?, "due_date")?,
            amount: parse_money(ru::req_str(&r, "amount")?, "amount")?,
            early_discount_percent: ru::opt_str(&r, "early_discount_percent")?
                .map(|v| v.parse())
                .transpose()
                .map_err(|_| ReceivableError::dependency("early_discount_decode"))?,
            early_discount_before: ru::opt_str(&r, "early_discount_before")?
                .map(|v| parse_date(v, "early_discount_before"))
                .transpose()?,
            state: ru::req_str(&r, "state")?,
        })
    })
    .transpose()
}

/// Materialize the document-level settlement fact (§11.3/§11.4): the
/// payments row's `settlement_ref` composes the receipt ref with the
/// item so one receipt spread over several items dedupes per target.
#[allow(clippy::too_many_arguments)]
pub async fn insert_document_payment(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    header_id: &Uuid,
    amount: &Decimal,
    currency: &str,
    accounting_date: &AccountingDate,
    settlement_ref: &str,
    command_id: &Uuid,
    allocation_id: &Uuid,
) -> Result<Uuid, ReceivableError> {
    let payment_id = digest::document_payment_identity(allocation_id);
    tx.execute(ru::stmt(
        "INSERT INTO commercial_document_payments \
         (payment_id, entity_id, header_id, amount, currency, accounting_date, \
          settlement_ref, state, command_id, detail) \
         VALUES ($1::uuid,$2::uuid,$3::uuid,$4::numeric,$5,$6::date,$7,'RECORDED',$8::uuid, \
          $9::jsonb)",
        vec![
            payment_id.to_string().into(),
            entity_id.to_string().into(),
            header_id.to_string().into(),
            money(amount),
            currency.into(),
            accounting_date.to_db_string().into(),
            settlement_ref.into(),
            command_id.to_string().into(),
            serde_json::json!({ "allocation_id": allocation_id.to_string() })
                .to_string()
                .into(),
        ],
    ))
    .await
    .map_err(ReceivableError::storage)?;
    Ok(payment_id)
}

/// Mark the payments row a reversal undid — append semantics at the
/// document level: the row stays, its state flips to REVERSED. (The
/// schedule's own `state` is left to the installments-aware settlement
/// lane — its guard forbids leaving SETTLED, so this lane never writes
/// it; `commercial_document_payments` carries the settlement truth.)
pub async fn mark_document_payment_reversed(
    tx: &DatabaseTransaction,
    payment_id: &Uuid,
) -> Result<(), ReceivableError> {
    tx.execute(ru::stmt(
        "UPDATE commercial_document_payments SET state = 'REVERSED' \
         WHERE payment_id = $1::uuid",
        vec![payment_id.to_string().into()],
    ))
    .await
    .map_err(ReceivableError::storage)?;
    Ok(())
}
