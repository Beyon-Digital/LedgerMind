//! Row access for the payables lane — every statement goes through
//! `rowutil::stmt` with explicit `::text` casts on non-text columns; the
//! row decoders build typed structs. No `MAX()`-based sequencing: the
//! per-aggregate event ordinal comes from the locked `event_seq`
//! counter.

use chrono::NaiveDate;
use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DatabaseTransaction};
use uuid::Uuid;

use super::digest;
use super::error::PayableError;
use super::rowutil as ru;
use super::types::*;
use crate::finance::context::AccountingDate;

fn money(d: &Decimal) -> sea_orm::Value {
    crate::render::format_money(d).into()
}

fn parse_money(raw: String, col: &str) -> Result<Decimal, PayableError> {
    raw.parse()
        .map_err(|_| PayableError::dependency(format!("{col}_decode")))
}

fn parse_date(raw: String, col: &str) -> Result<AccountingDate, PayableError> {
    let naive: NaiveDate = raw
        .parse()
        .map_err(|_| PayableError::dependency(format!("{col}_decode")))?;
    Ok(AccountingDate::from_naive(naive))
}

const BILL_COLUMNS: &str = "bill_id::text AS bill_id, entity_id::text AS entity_id, \
     header_id::text AS header_id, party_id::text AS party_id, book_id::text AS book_id, \
     vendor_reference, vendor_ref_norm, ref_serial::text AS ref_serial, \
     vendor_invoice_date::text AS vendor_invoice_date, received_channel, \
     evidence_id::text AS evidence_id, currency, \
     declared_total::text AS declared_total, \
     beneficiary_id::text AS beneficiary_id, \
     beneficiary_revision::text AS beneficiary_revision, \
     lifecycle, duplicate_state, \
     duplicate_work_item_id::text AS duplicate_work_item_id, \
     duplicate_of_bill_id::text AS duplicate_of_bill_id, \
     approval_id::text AS approval_id, \
     planned_accounting_date::text AS planned_accounting_date, \
     request_nonce::text AS request_nonce, \
     document_number, issue_journal_id::text AS issue_journal_id, \
     snapshot_digest, open_item_id::text AS open_item_id, \
     event_seq::text AS event_seq, \
     created_command_id::text AS created_command_id, created_at, updated_at, \
     row_version::text AS row_version";

fn decode_bill(row: &sea_orm::QueryResult) -> Result<Bill, PayableError> {
    let i64_col = |col: &str| -> Result<i64, PayableError> {
        ru::req_str(row, col)?
            .parse()
            .map_err(|_| PayableError::dependency(format!("{col}_decode")))
    };
    Ok(Bill {
        bill_id: ru::req_uuid(row, "bill_id")?,
        entity_id: ru::req_uuid(row, "entity_id")?,
        header_id: ru::req_uuid(row, "header_id")?,
        party_id: ru::req_uuid(row, "party_id")?,
        book_id: ru::opt_uuid(row, "book_id")?,
        vendor_reference: ru::req_str(row, "vendor_reference")?,
        vendor_ref_norm: ru::req_str(row, "vendor_ref_norm")?,
        ref_serial: ru::req_str(row, "ref_serial")?
            .parse()
            .map_err(|_| PayableError::dependency("ref_serial_decode"))?,
        vendor_invoice_date: parse_date(
            ru::req_str(row, "vendor_invoice_date")?,
            "vendor_invoice_date",
        )?,
        received_channel: ru::req_str(row, "received_channel")?,
        evidence_id: ru::opt_uuid(row, "evidence_id")?,
        currency: ru::req_str(row, "currency")?,
        declared_total: parse_money(ru::req_str(row, "declared_total")?, "declared_total")?,
        beneficiary_id: ru::opt_uuid(row, "beneficiary_id")?,
        beneficiary_revision: ru::opt_i64(row, "beneficiary_revision")?,
        lifecycle: BillLifecycle::parse(&ru::req_str(row, "lifecycle")?)
            .ok_or_else(|| PayableError::dependency("lifecycle_decode"))?,
        duplicate_state: DuplicateState::parse(&ru::req_str(row, "duplicate_state")?)
            .ok_or_else(|| PayableError::dependency("duplicate_state_decode"))?,
        duplicate_work_item_id: ru::opt_uuid(row, "duplicate_work_item_id")?,
        duplicate_of_bill_id: ru::opt_uuid(row, "duplicate_of_bill_id")?,
        approval_id: ru::opt_uuid(row, "approval_id")?,
        planned_accounting_date: ru::opt_str(row, "planned_accounting_date")?
            .map(|v| parse_date(v, "planned_accounting_date"))
            .transpose()?,
        request_nonce: i64_col("request_nonce")?,
        document_number: ru::opt_str(row, "document_number")?,
        issue_journal_id: ru::opt_uuid(row, "issue_journal_id")?,
        snapshot_digest: ru::opt_str(row, "snapshot_digest")?,
        open_item_id: ru::opt_uuid(row, "open_item_id")?,
        event_seq: i64_col("event_seq")?,
        created_command_id: ru::req_uuid(row, "created_command_id")?,
        created_at: ru::ts(row, "created_at"),
        updated_at: ru::ts(row, "updated_at"),
        row_version: i64_col("row_version")?,
    })
}

const BILL_EVENT_COLUMNS: &str = "event_id::text AS event_id, \
     entity_id::text AS entity_id, bill_id::text AS bill_id, \
     seq::text AS seq, kind, detail::text AS detail, \
     command_id::text AS command_id, created_at";

fn decode_bill_event(row: &sea_orm::QueryResult) -> Result<BillEvent, PayableError> {
    Ok(BillEvent {
        event_id: ru::req_uuid(row, "event_id")?,
        entity_id: ru::req_uuid(row, "entity_id")?,
        bill_id: ru::req_uuid(row, "bill_id")?,
        seq: ru::req_str(row, "seq")?
            .parse()
            .map_err(|_| PayableError::dependency("seq_decode"))?,
        kind: match ru::req_str(row, "kind")?.as_str() {
            "REGISTERED" => BillEventKind::Registered,
            "DUPLICATE_FLAGGED" => BillEventKind::DuplicateFlagged,
            "DUPLICATE_RESOLVED" => BillEventKind::DuplicateResolved,
            "SUBMITTED" => BillEventKind::Submitted,
            "APPROVED" => BillEventKind::Approved,
            "REJECTED" => BillEventKind::Rejected,
            "POSTED" => BillEventKind::Posted,
            "CANCELLED" => BillEventKind::Cancelled,
            other => {
                return Err(PayableError::dependency(format!(
                    "event_kind_decode:{other}"
                )))
            }
        },
        detail: ru::opt_json(row, "detail")?.unwrap_or(serde_json::Value::Null),
        command_id: ru::req_uuid(row, "command_id")?,
        created_at: ru::ts(row, "created_at"),
    })
}

const ITEM_COLUMNS: &str = "open_item_id::text AS open_item_id, \
     entity_id::text AS entity_id, origin_header_id::text AS origin_header_id, \
     bill_id::text AS bill_id, party_id::text AS party_id, book_id::text AS book_id, \
     document_number, currency, original_amount::text AS original_amount, \
     posted_date::text AS posted_date, due_date::text AS due_date, \
     early_discount_percent::text AS early_discount_percent, \
     early_discount_before::text AS early_discount_before, \
     control_account_id::text AS control_account_id, control_account_number, \
     issue_journal_id::text AS issue_journal_id, snapshot_digest, \
     beneficiary_id::text AS beneficiary_id, \
     beneficiary_revision::text AS beneficiary_revision, \
     lifecycle, hold_state, hold_reason, hold_work_item_id::text AS hold_work_item_id, \
     allocated_total::text AS allocated_total, open_amount::text AS open_amount, \
     event_seq::text AS event_seq, \
     settled_at, closed_at, closed_command_id::text AS closed_command_id, close_kind, \
     created_command_id::text AS created_command_id, created_at, updated_at, \
     row_version::text AS row_version";

fn decode_item(row: &sea_orm::QueryResult) -> Result<OpenItem, PayableError> {
    let i64_col = |col: &str| -> Result<i64, PayableError> {
        ru::req_str(row, col)?
            .parse()
            .map_err(|_| PayableError::dependency(format!("{col}_decode")))
    };
    Ok(OpenItem {
        open_item_id: ru::req_uuid(row, "open_item_id")?,
        entity_id: ru::req_uuid(row, "entity_id")?,
        origin_header_id: ru::req_uuid(row, "origin_header_id")?,
        bill_id: ru::opt_uuid(row, "bill_id")?,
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
            .map_err(|_| PayableError::dependency("early_discount_decode"))?,
        early_discount_before: ru::opt_str(row, "early_discount_before")?
            .map(|v| parse_date(v, "early_discount_before"))
            .transpose()?,
        control_account_id: ru::req_uuid(row, "control_account_id")?,
        control_account_number: ru::req_str(row, "control_account_number")?,
        issue_journal_id: ru::req_uuid(row, "issue_journal_id")?,
        snapshot_digest: ru::req_str(row, "snapshot_digest")?,
        beneficiary_id: ru::opt_uuid(row, "beneficiary_id")?,
        beneficiary_revision: ru::opt_i64(row, "beneficiary_revision")?,
        lifecycle: OpenItemLifecycle::parse(&ru::req_str(row, "lifecycle")?)
            .ok_or_else(|| PayableError::dependency("lifecycle_decode"))?,
        hold_state: HoldState::parse(&ru::req_str(row, "hold_state")?)
            .ok_or_else(|| PayableError::dependency("hold_state_decode"))?,
        hold_reason: ru::opt_str(row, "hold_reason")?,
        hold_work_item_id: ru::opt_uuid(row, "hold_work_item_id")?,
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
     journal_id::text AS journal_id, \
     beneficiary_id::text AS beneficiary_id, \
     beneficiary_revision::text AS beneficiary_revision, \
     lifecycle, created_command_id::text AS created_command_id, created_at, \
     row_version::text AS row_version";

fn decode_settlement(row: &sea_orm::QueryResult) -> Result<SettlementSource, PayableError> {
    Ok(SettlementSource {
        settlement_id: ru::req_uuid(row, "settlement_id")?,
        entity_id: ru::req_uuid(row, "entity_id")?,
        kind: SettlementKind::parse(&ru::req_str(row, "kind")?)
            .ok_or_else(|| PayableError::dependency("settlement_kind_decode"))?,
        source_ref: ru::req_str(row, "source_ref")?,
        party_id: ru::req_uuid(row, "party_id")?,
        book_id: ru::opt_uuid(row, "book_id")?,
        currency: ru::req_str(row, "currency")?,
        declared_total: parse_money(ru::req_str(row, "declared_total")?, "declared_total")?,
        allocated_total: parse_money(ru::req_str(row, "allocated_total")?, "allocated_total")?,
        residual: parse_money(ru::req_str(row, "residual")?, "residual")?,
        accounting_date: parse_date(ru::req_str(row, "accounting_date")?, "accounting_date")?,
        journal_id: ru::opt_uuid(row, "journal_id")?,
        beneficiary_id: ru::opt_uuid(row, "beneficiary_id")?,
        beneficiary_revision: ru::opt_i64(row, "beneficiary_revision")?,
        lifecycle: SettlementLifecycle::parse(&ru::req_str(row, "lifecycle")?)
            .ok_or_else(|| PayableError::dependency("settlement_lifecycle_decode"))?,
        created_command_id: ru::req_uuid(row, "created_command_id")?,
        created_at: ru::ts(row, "created_at"),
        row_version: ru::req_str(row, "row_version")?
            .parse()
            .map_err(|_| PayableError::dependency("row_version_decode"))?,
    })
}

const ALLOCATION_COLUMNS: &str = "allocation_id::text AS allocation_id, \
     entity_id::text AS entity_id, open_item_id::text AS open_item_id, \
     settlement_id::text AS settlement_id, seq::text AS seq, kind, \
     amount::text AS amount, currency, accounting_date::text AS accounting_date, \
     payment_id::text AS payment_id, journal_id::text AS journal_id, \
     reverses_allocation_id::text AS reverses_allocation_id, \
     command_id::text AS command_id, created_at";

fn decode_allocation(row: &sea_orm::QueryResult) -> Result<AllocationEvent, PayableError> {
    Ok(AllocationEvent {
        allocation_id: ru::req_uuid(row, "allocation_id")?,
        entity_id: ru::req_uuid(row, "entity_id")?,
        open_item_id: ru::req_uuid(row, "open_item_id")?,
        settlement_id: ru::req_uuid(row, "settlement_id")?,
        seq: ru::req_str(row, "seq")?
            .parse()
            .map_err(|_| PayableError::dependency("seq_decode"))?,
        kind: AllocationKind::parse(&ru::req_str(row, "kind")?)
            .ok_or_else(|| PayableError::dependency("allocation_kind_decode"))?,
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

fn decode_event(row: &sea_orm::QueryResult) -> Result<OpenItemEvent, PayableError> {
    Ok(OpenItemEvent {
        event_id: ru::req_uuid(row, "event_id")?,
        entity_id: ru::req_uuid(row, "entity_id")?,
        open_item_id: ru::req_uuid(row, "open_item_id")?,
        seq: ru::req_str(row, "seq")?
            .parse()
            .map_err(|_| PayableError::dependency("seq_decode"))?,
        kind: match ru::req_str(row, "kind")?.as_str() {
            "MATERIALIZED" => ItemEventKind::Materialized,
            "ALLOCATED" => ItemEventKind::Allocated,
            "UNALLOCATED" => ItemEventKind::Unallocated,
            "HOLD_PLACED" => ItemEventKind::HoldPlaced,
            "HOLD_RELEASED" => ItemEventKind::HoldReleased,
            "WRITTEN_OFF" => ItemEventKind::WrittenOff,
            "CLOSED" => ItemEventKind::Closed,
            "REOPENED" => ItemEventKind::Reopened,
            other => {
                return Err(PayableError::dependency(format!(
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
// Bills
// ---------------------------------------------------------------------------

pub async fn get_bill(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    bill_id: &Uuid,
) -> Result<Option<Bill>, PayableError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "SELECT {BILL_COLUMNS} FROM ap_bills \
                 WHERE entity_id = $1::uuid AND bill_id = $2::uuid"
            ),
            vec![entity_id.to_string().into(), bill_id.to_string().into()],
        ))
        .await
        .map_err(PayableError::storage)?;
    row.map(|r| decode_bill(&r)).transpose()
}

pub async fn get_bill_for_update(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    bill_id: &Uuid,
) -> Result<Option<Bill>, PayableError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "SELECT {BILL_COLUMNS} FROM ap_bills \
                 WHERE entity_id = $1::uuid AND bill_id = $2::uuid \
                 FOR UPDATE"
            ),
            vec![entity_id.to_string().into(), bill_id.to_string().into()],
        ))
        .await
        .map_err(PayableError::storage)?;
    row.map(|r| decode_bill(&r)).transpose()
}

/// The procurement match of a bill that is parked for a tolerance decision
/// (`PENDING_TOLERANCE`), if any. A workspace without the matching tables has
/// no matches, so the lookup is guarded by `to_regclass` and answers `None`
/// there; the payables lane stays usable on its own.
pub async fn pending_match_for_bill(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    bill_id: &Uuid,
) -> Result<Option<Uuid>, PayableError> {
    let has_matching = tx
        .query_one(ru::stmt(
            "SELECT to_regclass('proc_match_links') IS NOT NULL AS present",
            vec![],
        ))
        .await
        .map_err(PayableError::storage)?
        .map(|r| r.try_get::<bool>("", "present"))
        .transpose()
        .map_err(PayableError::storage)?
        .unwrap_or(false);
    if !has_matching {
        return Ok(None);
    }
    let row = tx
        .query_one(ru::stmt(
            "SELECT match_id::text AS match_id FROM proc_match_links \
             WHERE entity_id = $1::uuid AND bill_id = $2::uuid \
               AND status = 'PENDING_TOLERANCE'",
            vec![entity_id.to_string().into(), bill_id.to_string().into()],
        ))
        .await
        .map_err(PayableError::storage)?;
    row.map(|r| ru::req_uuid(&r, "match_id")).transpose()
}

/// The serial-0 anchor row of a (party, ref_norm) group — the lockable
/// row the conflict/override paths serialize on.
pub async fn get_bill_by_ref(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    party_id: &Uuid,
    vendor_ref_norm: &str,
) -> Result<Option<Bill>, PayableError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "SELECT {BILL_COLUMNS} FROM ap_bills \
                 WHERE entity_id = $1::uuid AND party_id = $2::uuid \
                   AND vendor_ref_norm = $3 AND ref_serial = 0"
            ),
            vec![
                entity_id.to_string().into(),
                party_id.to_string().into(),
                vendor_ref_norm.into(),
            ],
        ))
        .await
        .map_err(PayableError::storage)?;
    row.map(|r| decode_bill(&r)).transpose()
}

pub async fn get_bill_by_ref_for_update(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    party_id: &Uuid,
    vendor_ref_norm: &str,
) -> Result<Option<Bill>, PayableError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "SELECT {BILL_COLUMNS} FROM ap_bills \
                 WHERE entity_id = $1::uuid AND party_id = $2::uuid \
                   AND vendor_ref_norm = $3 AND ref_serial = 0 \
                 FOR UPDATE"
            ),
            vec![
                entity_id.to_string().into(),
                party_id.to_string().into(),
                vendor_ref_norm.into(),
            ],
        ))
        .await
        .map_err(PayableError::storage)?;
    row.map(|r| decode_bill(&r)).transpose()
}

/// The bill bound to a header, if one registered it.
pub async fn get_bill_by_header(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    header_id: &Uuid,
) -> Result<Option<Bill>, PayableError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "SELECT {BILL_COLUMNS} FROM ap_bills \
                 WHERE entity_id = $1::uuid AND header_id = $2::uuid"
            ),
            vec![entity_id.to_string().into(), header_id.to_string().into()],
        ))
        .await
        .map_err(PayableError::storage)?;
    row.map(|r| decode_bill(&r)).transpose()
}

/// Group members of a (party, ref_norm) collision — for override serial
/// assignment and conflict reporting.
pub async fn list_bills_by_ref(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    party_id: &Uuid,
    vendor_ref_norm: &str,
) -> Result<Vec<Bill>, PayableError> {
    let rows = tx
        .query_all(ru::stmt(
            &format!(
                "SELECT {BILL_COLUMNS} FROM ap_bills \
                 WHERE entity_id = $1::uuid AND party_id = $2::uuid \
                   AND vendor_ref_norm = $3 ORDER BY ref_serial"
            ),
            vec![
                entity_id.to_string().into(),
                party_id.to_string().into(),
                vendor_ref_norm.into(),
            ],
        ))
        .await
        .map_err(PayableError::storage)?;
    rows.iter().map(decode_bill).collect()
}

/// Fuzzy duplicate candidates — same vendor, same declared total +
/// currency, invoice date within `window_days`. Exact collisions are
/// handled separately; this is the review signal (§11.2 dup detection).
#[allow(clippy::too_many_arguments)]
pub async fn list_duplicate_candidates(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    party_id: &Uuid,
    currency: &str,
    declared_total: &Decimal,
    vendor_invoice_date: &AccountingDate,
    window_days: i32,
    exclude_header_id: &Uuid,
) -> Result<Vec<Bill>, PayableError> {
    let rows = tx
        .query_all(ru::stmt(
            &format!(
                "SELECT {BILL_COLUMNS} FROM ap_bills \
                 WHERE entity_id = $1::uuid AND party_id = $2::uuid \
                   AND currency = $3 AND declared_total = $4::numeric \
                   AND vendor_invoice_date BETWEEN ($5::date - ($6 || ' days')::interval)::date \
                                              AND ($5::date + ($6 || ' days')::interval)::date \
                   AND header_id <> $7::uuid \
                   AND lifecycle NOT IN ('DUPLICATE','CANCELLED') \
                 ORDER BY vendor_invoice_date"
            ),
            vec![
                entity_id.to_string().into(),
                party_id.to_string().into(),
                currency.into(),
                money(declared_total),
                vendor_invoice_date.to_db_string().into(),
                window_days.into(),
                exclude_header_id.to_string().into(),
            ],
        ))
        .await
        .map_err(PayableError::storage)?;
    rows.iter().map(decode_bill).collect()
}

/// Insert the bill; `Ok(None)` on a natural-key race
/// ((entity, party, ref_norm, ref_serial) or (entity, header_id)) — the
/// caller re-reads under FOR UPDATE.
pub async fn insert_bill(
    tx: &DatabaseTransaction,
    bill: &Bill,
) -> Result<Option<Bill>, PayableError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "INSERT INTO ap_bills \
                 (bill_id, entity_id, header_id, party_id, book_id, \
                  vendor_reference, vendor_ref_norm, ref_serial, \
                  vendor_invoice_date, received_channel, evidence_id, \
                  currency, declared_total, beneficiary_id, beneficiary_revision, \
                  lifecycle, duplicate_state, duplicate_work_item_id, \
                  duplicate_of_bill_id, request_nonce, event_seq, \
                  created_command_id) \
                 VALUES ($1::uuid,$2::uuid,$3::uuid,$4::uuid,$5::uuid, \
                  $6,$7,$8,$9::date,$10,$11::uuid,$12,$13::numeric, \
                  $14::uuid,$15,$16,$17,$18::uuid,$19::uuid,$20,$21,$22::uuid) \
                 ON CONFLICT DO NOTHING \
                 RETURNING {BILL_COLUMNS}"
            ),
            vec![
                bill.bill_id.to_string().into(),
                bill.entity_id.to_string().into(),
                bill.header_id.to_string().into(),
                bill.party_id.to_string().into(),
                bill.book_id.map(|b| b.to_string()).into(),
                bill.vendor_reference.clone().into(),
                bill.vendor_ref_norm.clone().into(),
                bill.ref_serial.into(),
                bill.vendor_invoice_date.to_db_string().into(),
                bill.received_channel.clone().into(),
                bill.evidence_id.map(|e| e.to_string()).into(),
                bill.currency.clone().into(),
                money(&bill.declared_total),
                bill.beneficiary_id.map(|b| b.to_string()).into(),
                bill.beneficiary_revision.into(),
                bill.lifecycle.as_str().into(),
                bill.duplicate_state.as_str().into(),
                bill.duplicate_work_item_id.map(|w| w.to_string()).into(),
                bill.duplicate_of_bill_id.map(|b| b.to_string()).into(),
                bill.request_nonce.into(),
                bill.event_seq.into(),
                bill.created_command_id.to_string().into(),
            ],
        ))
        .await
        .map_err(PayableError::storage)?;
    row.map(|r| decode_bill(&r)).transpose()
}

/// Persist lane-driven columns under the row's optimistic version.
/// `event_seq` is the next free ordinal — bumped once per event the
/// command wrote. Origin facts never appear in the SET list (the guard
/// enforces it anyway).
#[allow(clippy::too_many_arguments)]
pub async fn update_bill(
    tx: &DatabaseTransaction,
    bill: &Bill,
    lifecycle: BillLifecycle,
    duplicate_state: DuplicateState,
    duplicate_work_item_id: Option<Uuid>,
    duplicate_of_bill_id: Option<Uuid>,
    approval_id: Option<Uuid>,
    planned_accounting_date: Option<AccountingDate>,
    request_nonce: i64,
    document_number: Option<&str>,
    issue_journal_id: Option<Uuid>,
    snapshot_digest: Option<&str>,
    open_item_id: Option<Uuid>,
    event_seq: i64,
) -> Result<Bill, PayableError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "UPDATE ap_bills SET \
                 lifecycle = $3, duplicate_state = $4, \
                 duplicate_work_item_id = $5::uuid, duplicate_of_bill_id = $6::uuid, \
                 approval_id = $7::uuid, planned_accounting_date = $8::date, \
                 request_nonce = $9, document_number = $10, \
                 issue_journal_id = $11::uuid, snapshot_digest = $12, \
                 open_item_id = $13::uuid, event_seq = $14, \
                 updated_at = NOW(), row_version = row_version + 1 \
                 WHERE entity_id = $1::uuid AND bill_id = $2::uuid \
                   AND row_version = $15 \
                 RETURNING {BILL_COLUMNS}"
            ),
            vec![
                bill.entity_id.to_string().into(),
                bill.bill_id.to_string().into(),
                lifecycle.as_str().into(),
                duplicate_state.as_str().into(),
                duplicate_work_item_id.map(|u| u.to_string()).into(),
                duplicate_of_bill_id.map(|u| u.to_string()).into(),
                approval_id.map(|u| u.to_string()).into(),
                planned_accounting_date.map(|d| d.to_db_string()).into(),
                request_nonce.into(),
                document_number.into(),
                issue_journal_id.map(|u| u.to_string()).into(),
                snapshot_digest.into(),
                open_item_id.map(|u| u.to_string()).into(),
                event_seq.into(),
                bill.row_version.into(),
            ],
        ))
        .await
        .map_err(PayableError::storage)?;
    row.map(|r| decode_bill(&r))
        .transpose()?
        .ok_or_else(|| PayableError::version_conflict("ap_bills", bill.bill_id))
}

#[allow(clippy::too_many_arguments)]
pub async fn insert_bill_event(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    bill_id: &Uuid,
    seq: i64,
    kind: BillEventKind,
    detail: &serde_json::Value,
    command_id: &Uuid,
    event_id: &Uuid,
) -> Result<(), PayableError> {
    tx.execute(ru::stmt(
        "INSERT INTO ap_bill_events \
         (event_id, entity_id, bill_id, seq, kind, detail, command_id) \
         VALUES ($1::uuid,$2::uuid,$3::uuid,$4,$5,$6::jsonb,$7::uuid)",
        vec![
            event_id.to_string().into(),
            entity_id.to_string().into(),
            bill_id.to_string().into(),
            seq.into(),
            kind.as_str().into(),
            detail.to_string().into(),
            command_id.to_string().into(),
        ],
    ))
    .await
    .map_err(PayableError::storage)?;
    Ok(())
}

pub async fn list_bill_events(
    tx: &DatabaseTransaction,
    bill_id: &Uuid,
) -> Result<Vec<BillEvent>, PayableError> {
    let rows = tx
        .query_all(ru::stmt(
            &format!(
                "SELECT {BILL_EVENT_COLUMNS} FROM ap_bill_events \
                 WHERE bill_id = $1::uuid ORDER BY seq"
            ),
            vec![bill_id.to_string().into()],
        ))
        .await
        .map_err(PayableError::storage)?;
    rows.iter().map(decode_bill_event).collect()
}

pub struct BillFilter {
    pub party_id: Option<Uuid>,
    pub lifecycle: Option<BillLifecycle>,
    /// Cursor `"{vendor_invoice_date}|{bill_id}"` — exclusive lower
    /// bound on the (vendor_invoice_date, bill_id) sort.
    pub cursor: Option<String>,
    pub limit: i64,
}

pub async fn list_bills(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    filter: &BillFilter,
) -> Result<Vec<Bill>, PayableError> {
    let mut sql = format!("SELECT {BILL_COLUMNS} FROM ap_bills WHERE entity_id = $1::uuid");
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
    if let Some(c) = &filter.cursor {
        let (date, id) = c
            .split_once('|')
            .ok_or_else(|| PayableError::forbidden("cursor_malformed"))?;
        params.push(date.to_string().into());
        params.push(id.to_string().into());
        sql.push_str(&format!(
            " AND (vendor_invoice_date, bill_id) > (${}::date, ${}::uuid)",
            params.len() - 1,
            params.len()
        ));
    }
    params.push(filter.limit.clamp(1, 200).into());
    sql.push_str(&format!(
        " ORDER BY vendor_invoice_date ASC, bill_id ASC LIMIT ${}",
        params.len()
    ));
    let rows = tx
        .query_all(ru::stmt(&sql, params))
        .await
        .map_err(PayableError::storage)?;
    rows.iter().map(decode_bill).collect()
}

/// Keyset cursor for the next bills page.
pub fn bill_cursor(bill: &Bill) -> String {
    format!(
        "{}|{}",
        bill.vendor_invoice_date.to_db_string(),
        bill.bill_id
    )
}

// ---------------------------------------------------------------------------
// Open items
// ---------------------------------------------------------------------------

pub async fn get_open_item(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    open_item_id: &Uuid,
) -> Result<Option<OpenItem>, PayableError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "SELECT {ITEM_COLUMNS} FROM ap_open_items \
                 WHERE entity_id = $1::uuid AND open_item_id = $2::uuid"
            ),
            vec![
                entity_id.to_string().into(),
                open_item_id.to_string().into(),
            ],
        ))
        .await
        .map_err(PayableError::storage)?;
    row.map(|r| decode_item(&r)).transpose()
}

pub async fn get_open_item_for_update(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    open_item_id: &Uuid,
) -> Result<Option<OpenItem>, PayableError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "SELECT {ITEM_COLUMNS} FROM ap_open_items \
                 WHERE entity_id = $1::uuid AND open_item_id = $2::uuid \
                 FOR UPDATE"
            ),
            vec![
                entity_id.to_string().into(),
                open_item_id.to_string().into(),
            ],
        ))
        .await
        .map_err(PayableError::storage)?;
    row.map(|r| decode_item(&r)).transpose()
}

pub async fn get_open_item_by_header(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    origin_header_id: &Uuid,
) -> Result<Option<OpenItem>, PayableError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "SELECT {ITEM_COLUMNS} FROM ap_open_items \
                 WHERE entity_id = $1::uuid AND origin_header_id = $2::uuid"
            ),
            vec![
                entity_id.to_string().into(),
                origin_header_id.to_string().into(),
            ],
        ))
        .await
        .map_err(PayableError::storage)?;
    row.map(|r| decode_item(&r)).transpose()
}

/// Insert the open item; `Ok(None)` when the origin already has one —
/// materialization is idempotent by (entity_id, origin_header_id).
#[allow(clippy::too_many_arguments)]
pub async fn insert_open_item(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    item: &OpenItem,
) -> Result<Option<OpenItem>, PayableError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "INSERT INTO ap_open_items \
                 (open_item_id, entity_id, origin_header_id, bill_id, party_id, book_id, \
                  document_number, currency, original_amount, posted_date, due_date, \
                  early_discount_percent, early_discount_before, \
                  control_account_id, control_account_number, issue_journal_id, \
                  snapshot_digest, beneficiary_id, beneficiary_revision, \
                  lifecycle, hold_state, allocated_total, open_amount, event_seq, \
                  created_command_id) \
                 VALUES ($1::uuid,$2::uuid,$3::uuid,$4::uuid,$5::uuid,$6::uuid,$7,$8, \
                  $9::numeric,$10::date,$11::date,$12::numeric,$13::date, \
                  $14::uuid,$15,$16::uuid,$17,$18::uuid,$19::bigint,'OPEN','NONE',0, \
                  $20::numeric,$21,$22::uuid) \
                 ON CONFLICT (entity_id, origin_header_id) DO NOTHING \
                 RETURNING {ITEM_COLUMNS}"
            ),
            vec![
                item.open_item_id.to_string().into(),
                entity_id.to_string().into(),
                item.origin_header_id.to_string().into(),
                item.bill_id.map(|b| b.to_string()).into(),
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
                item.beneficiary_id.map(|b| b.to_string()).into(),
                item.beneficiary_revision.map(|r| r.to_string()).into(),
                money(&item.open_amount),
                item.event_seq.into(),
                item.created_command_id.to_string().into(),
            ],
        ))
        .await
        .map_err(PayableError::storage)?;
    row.map(|r| decode_item(&r)).transpose()
}

/// Persist the derived balance fields and (optionally) lifecycle/hold
/// updates under the row's optimistic version. `event_seq` is already
/// the next free ordinal — bumped once per event the command wrote.
#[allow(clippy::too_many_arguments)]
pub async fn update_open_item(
    tx: &DatabaseTransaction,
    item: &OpenItem,
    allocated_total: &Decimal,
    open_amount: &Decimal,
    lifecycle: OpenItemLifecycle,
    event_seq: i64,
    hold_state: HoldState,
    hold_reason: Option<&str>,
    hold_work_item_id: Option<Uuid>,
    settled_at: Option<chrono::DateTime<chrono::Utc>>,
    closed_command_id: Option<Uuid>,
    close_kind: Option<CloseKind>,
) -> Result<OpenItem, PayableError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "UPDATE ap_open_items SET \
                 allocated_total = $3::numeric, open_amount = $4::numeric, \
                 lifecycle = $5, event_seq = $6, \
                 hold_state = $7, hold_reason = $8, hold_work_item_id = $9::uuid, \
                 settled_at = $10::timestamptz, \
                 closed_at = $11::timestamptz, closed_command_id = $12::uuid, \
                 close_kind = $13, \
                 updated_at = NOW(), row_version = row_version + 1 \
                 WHERE entity_id = $1::uuid AND open_item_id = $2::uuid \
                   AND row_version = $14 \
                 RETURNING {ITEM_COLUMNS}"
            ),
            vec![
                item.entity_id.to_string().into(),
                item.open_item_id.to_string().into(),
                money(allocated_total),
                money(open_amount),
                lifecycle.as_str().into(),
                event_seq.into(),
                hold_state.as_str().into(),
                hold_reason.into(),
                hold_work_item_id.map(|u| u.to_string()).into(),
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
        .map_err(PayableError::storage)?;
    row.map(|r| decode_item(&r))
        .transpose()?
        .ok_or_else(|| PayableError::version_conflict("ap_open_items", item.open_item_id))
}

// ---------------------------------------------------------------------------
// Settlement sources
// ---------------------------------------------------------------------------

pub async fn get_settlement(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    settlement_id: &Uuid,
) -> Result<Option<SettlementSource>, PayableError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "SELECT {SETTLEMENT_COLUMNS} FROM ap_settlement_sources \
                 WHERE entity_id = $1::uuid AND settlement_id = $2::uuid"
            ),
            vec![
                entity_id.to_string().into(),
                settlement_id.to_string().into(),
            ],
        ))
        .await
        .map_err(PayableError::storage)?;
    row.map(|r| decode_settlement(&r)).transpose()
}

pub async fn get_settlement_for_update(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    settlement_id: &Uuid,
) -> Result<Option<SettlementSource>, PayableError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "SELECT {SETTLEMENT_COLUMNS} FROM ap_settlement_sources \
                 WHERE entity_id = $1::uuid AND settlement_id = $2::uuid \
                 FOR UPDATE"
            ),
            vec![
                entity_id.to_string().into(),
                settlement_id.to_string().into(),
            ],
        ))
        .await
        .map_err(PayableError::storage)?;
    row.map(|r| decode_settlement(&r)).transpose()
}

pub async fn get_settlement_by_ref(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    kind: SettlementKind,
    source_ref: &str,
) -> Result<Option<SettlementSource>, PayableError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "SELECT {SETTLEMENT_COLUMNS} FROM ap_settlement_sources \
                 WHERE entity_id = $1::uuid AND kind = $2 AND source_ref = $3"
            ),
            vec![
                entity_id.to_string().into(),
                kind.as_str().into(),
                source_ref.into(),
            ],
        ))
        .await
        .map_err(PayableError::storage)?;
    row.map(|r| decode_settlement(&r)).transpose()
}

pub async fn get_settlement_by_ref_for_update(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    kind: SettlementKind,
    source_ref: &str,
) -> Result<Option<SettlementSource>, PayableError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "SELECT {SETTLEMENT_COLUMNS} FROM ap_settlement_sources \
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
        .map_err(PayableError::storage)?;
    row.map(|r| decode_settlement(&r)).transpose()
}

/// Insert a settlement source — deterministic identity per
/// (entity, kind, source_ref); `Ok(None)` on a natural-key race means
/// the caller re-reads under `FOR UPDATE`.
pub async fn insert_settlement(
    tx: &DatabaseTransaction,
    s: &SettlementSource,
) -> Result<Option<SettlementSource>, PayableError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "INSERT INTO ap_settlement_sources \
                 (settlement_id, entity_id, kind, source_ref, party_id, book_id, \
                  currency, declared_total, allocated_total, residual, accounting_date, \
                  journal_id, beneficiary_id, beneficiary_revision, lifecycle, \
                  created_command_id) \
                 VALUES ($1::uuid,$2::uuid,$3,$4,$5::uuid,$6::uuid,$7, \
                  $8::numeric,0,$8::numeric,$9::date,$10::uuid,$11::uuid,$12::bigint,'OPEN', \
                  $13::uuid) \
                 ON CONFLICT (entity_id, kind, source_ref) DO NOTHING \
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
                s.beneficiary_id.map(|b| b.to_string()).into(),
                s.beneficiary_revision.map(|r| r.to_string()).into(),
                s.created_command_id.to_string().into(),
            ],
        ))
        .await
        .map_err(PayableError::storage)?;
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
) -> Result<SettlementSource, PayableError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "UPDATE ap_settlement_sources SET \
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
        .map_err(PayableError::storage)?;
    row.map(|r| decode_settlement(&r))
        .transpose()?
        .ok_or_else(|| PayableError::version_conflict("ap_settlement_sources", s.settlement_id))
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
) -> Result<(), PayableError> {
    tx.execute(ru::stmt(
        "INSERT INTO ap_allocation_events \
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
    .map_err(PayableError::storage)?;
    Ok(())
}

pub async fn get_allocation(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    allocation_id: &Uuid,
) -> Result<Option<AllocationEvent>, PayableError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "SELECT {ALLOCATION_COLUMNS} FROM ap_allocation_events \
                 WHERE entity_id = $1::uuid AND allocation_id = $2::uuid"
            ),
            vec![
                entity_id.to_string().into(),
                allocation_id.to_string().into(),
            ],
        ))
        .await
        .map_err(PayableError::storage)?;
    row.map(|r| decode_allocation(&r)).transpose()
}

/// An APPLY row's reversal, if one exists (the unique index guarantees ≤1).
pub async fn get_reversal_of(
    tx: &DatabaseTransaction,
    allocation_id: &Uuid,
) -> Result<Option<AllocationEvent>, PayableError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "SELECT {ALLOCATION_COLUMNS} FROM ap_allocation_events \
                 WHERE reverses_allocation_id = $1::uuid"
            ),
            vec![allocation_id.to_string().into()],
        ))
        .await
        .map_err(PayableError::storage)?;
    row.map(|r| decode_allocation(&r)).transpose()
}

pub async fn list_allocations_for_item(
    tx: &DatabaseTransaction,
    open_item_id: &Uuid,
) -> Result<Vec<AllocationEvent>, PayableError> {
    let rows = tx
        .query_all(ru::stmt(
            &format!(
                "SELECT {ALLOCATION_COLUMNS} FROM ap_allocation_events \
                 WHERE open_item_id = $1::uuid ORDER BY seq"
            ),
            vec![open_item_id.to_string().into()],
        ))
        .await
        .map_err(PayableError::storage)?;
    rows.iter().map(decode_allocation).collect()
}

pub async fn list_allocations_for_settlement(
    tx: &DatabaseTransaction,
    settlement_id: &Uuid,
) -> Result<Vec<AllocationEvent>, PayableError> {
    let rows = tx
        .query_all(ru::stmt(
            &format!(
                "SELECT {ALLOCATION_COLUMNS} FROM ap_allocation_events \
                 WHERE settlement_id = $1::uuid ORDER BY seq"
            ),
            vec![settlement_id.to_string().into()],
        ))
        .await
        .map_err(PayableError::storage)?;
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
) -> Result<(), PayableError> {
    tx.execute(ru::stmt(
        "INSERT INTO ap_open_item_events \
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
    .map_err(PayableError::storage)?;
    Ok(())
}

pub async fn list_item_events(
    tx: &DatabaseTransaction,
    open_item_id: &Uuid,
) -> Result<Vec<OpenItemEvent>, PayableError> {
    let rows = tx
        .query_all(ru::stmt(
            &format!(
                "SELECT {EVENT_COLUMNS} FROM ap_open_item_events \
                 WHERE open_item_id = $1::uuid ORDER BY seq"
            ),
            vec![open_item_id.to_string().into()],
        ))
        .await
        .map_err(PayableError::storage)?;
    rows.iter().map(decode_event).collect()
}

// ---------------------------------------------------------------------------
// List reads (keyset on (due_date, open_item_id))
// ---------------------------------------------------------------------------

pub struct OpenItemFilter {
    pub party_id: Option<Uuid>,
    pub lifecycle: Option<OpenItemLifecycle>,
    pub hold_state: Option<HoldState>,
    /// Cursor `"{due_date}|{open_item_id}"` — exclusive lower bound on
    /// the (due_date, open_item_id) sort.
    pub cursor: Option<String>,
    pub limit: i64,
}

pub async fn list_open_items(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    filter: &OpenItemFilter,
) -> Result<Vec<OpenItem>, PayableError> {
    let mut sql = format!("SELECT {ITEM_COLUMNS} FROM ap_open_items WHERE entity_id = $1::uuid");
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
    if let Some(h) = filter.hold_state {
        params.push(h.as_str().into());
        sql.push_str(&format!(" AND hold_state = ${}", params.len()));
    }
    if let Some(c) = &filter.cursor {
        let (due, id) = c
            .split_once('|')
            .ok_or_else(|| PayableError::forbidden("cursor_malformed"))?;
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
        .map_err(PayableError::storage)?;
    rows.iter().map(decode_item).collect()
}

/// Keyset cursor for the next page.
pub fn list_cursor(item: &OpenItem) -> String {
    format!("{}|{}", item.due_date.to_db_string(), item.open_item_id)
}

// ---------------------------------------------------------------------------
// C02 schedule + document-payment writes (the allocation lane owns the
// settlement facts on a document — §11.3/§11.4)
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
) -> Result<Option<ScheduleRow>, PayableError> {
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
        .map_err(PayableError::storage)?;
    row.map(|r| -> Result<ScheduleRow, PayableError> {
        Ok(ScheduleRow {
            schedule_id: ru::req_uuid(&r, "schedule_id")?,
            due_date: parse_date(ru::req_str(&r, "due_date")?, "due_date")?,
            amount: parse_money(ru::req_str(&r, "amount")?, "amount")?,
            early_discount_percent: ru::opt_str(&r, "early_discount_percent")?
                .map(|v| v.parse())
                .transpose()
                .map_err(|_| PayableError::dependency("early_discount_decode"))?,
            early_discount_before: ru::opt_str(&r, "early_discount_before")?
                .map(|v| parse_date(v, "early_discount_before"))
                .transpose()?,
            state: ru::req_str(&r, "state")?,
        })
    })
    .transpose()
}

/// Materialize the document-level settlement fact (§11.3/§11.4): the
/// payments row's `settlement_ref` composes the payment ref with the
/// item so one payment spread over several items dedupes per target.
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
) -> Result<Uuid, PayableError> {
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
            serde_json::json!({ "allocation_id": allocation_id.to_string(), "side": "PAYABLE" })
                .to_string()
                .into(),
        ],
    ))
    .await
    .map_err(PayableError::storage)?;
    Ok(payment_id)
}

/// Mark the payments row a reversal undid — append semantics at the
/// document level: the row stays, its state flips to REVERSED.
pub async fn mark_document_payment_reversed(
    tx: &DatabaseTransaction,
    payment_id: &Uuid,
) -> Result<(), PayableError> {
    tx.execute(ru::stmt(
        "UPDATE commercial_document_payments SET state = 'REVERSED' \
         WHERE payment_id = $1::uuid",
        vec![payment_id.to_string().into()],
    ))
    .await
    .map_err(PayableError::storage)?;
    Ok(())
}

/// Statement support: every settlement source a party owns, newest last.
pub async fn list_settlements_for_party(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    party_id: &Uuid,
) -> Result<Vec<SettlementSource>, PayableError> {
    let rows = tx
        .query_all(ru::stmt(
            &format!(
                "SELECT {SETTLEMENT_COLUMNS} FROM ap_settlement_sources \
                 WHERE entity_id = $1::uuid AND party_id = $2::uuid \
                 ORDER BY accounting_date, settlement_id"
            ),
            vec![entity_id.to_string().into(), party_id.to_string().into()],
        ))
        .await
        .map_err(PayableError::storage)?;
    rows.iter().map(decode_settlement).collect()
}
