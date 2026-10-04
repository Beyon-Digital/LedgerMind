//! `rev_*` SQL — statement-based reads/writes with `::text` casts on
//! non-text columns (the lane convention), `FOR UPDATE` head/event locks
//! in the documented order, and the append-only event insert.
//!
//! Lock discipline (contracts/v1/lock-order-and-transactions): callers
//! take the period `FOR SHARE` guard (declared `posting` scope or the
//! posting bridge) and the contract head `FOR UPDATE` BEFORE locking
//! schedule rows — the head is the serialization point for every
//! mutation of the contract's position.

use chrono::NaiveDate;
use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DatabaseTransaction};
use uuid::Uuid;

use super::error::RevenueError;
use super::rowutil::{opt_json, opt_str, opt_uuid, req_i64, req_str, req_uuid, stmt};
use super::types::*;

fn dec(row: &sea_orm::QueryResult, col: &str) -> Result<Decimal, RevenueError> {
    req_str(row, col)?
        .parse::<Decimal>()
        .map_err(|_| RevenueError::dependency(format!("{col}_decode")))
}

fn date(row: &sea_orm::QueryResult, col: &str) -> Result<NaiveDate, RevenueError> {
    req_str(row, col)?
        .parse::<NaiveDate>()
        .map_err(|_| RevenueError::dependency(format!("{col}_decode")))
}

fn opt_date(row: &sea_orm::QueryResult, col: &str) -> Result<Option<NaiveDate>, RevenueError> {
    opt_str(row, col)?
        .map(|v| {
            v.parse::<NaiveDate>()
                .map_err(|_| RevenueError::dependency(format!("{col}_decode")))
        })
        .transpose()
}

// ---------------------------------------------------------------------------
// contract head
// ---------------------------------------------------------------------------

fn contract_from(row: &sea_orm::QueryResult) -> Result<ContractRow, RevenueError> {
    Ok(ContractRow {
        contract_id: req_uuid(row, "contract_id")?,
        entity_id: req_uuid(row, "entity_id")?,
        book_id: req_uuid(row, "book_id")?,
        code: req_str(row, "code")?,
        party_id: opt_uuid(row, "party_id")?,
        currency: req_str(row, "currency")?,
        lifecycle: ContractLifecycle::parse(&req_str(row, "lifecycle")?)
            .ok_or_else(|| RevenueError::dependency("lifecycle_decode"))?,
        current_version_no: req_i64(row, "current_version_no")?,
        billed_total: dec(row, "billed_total")?,
        recognized_total: dec(row, "recognized_total")?,
        event_seq: req_i64(row, "event_seq")?,
        row_version: req_i64(row, "row_version")?,
    })
}

const CONTRACT_COLS: &str = "contract_id::text AS contract_id, entity_id::text AS entity_id, \
     book_id::text AS book_id, code, party_id::text AS party_id, currency, lifecycle, \
     current_version_no::text AS current_version_no, billed_total::text AS billed_total, \
     recognized_total::text AS recognized_total, event_seq::text AS event_seq, \
     row_version::text AS row_version";

pub async fn insert_contract(
    tx: &DatabaseTransaction,
    c: &ContractRow,
    command_id: Uuid,
) -> Result<(), RevenueError> {
    tx.execute(stmt(
        "INSERT INTO rev_contracts \
         (contract_id, entity_id, book_id, code, party_id, currency, lifecycle, \
          current_version_no, billed_total, recognized_total, event_seq, \
          created_command_id) \
         VALUES ($1::uuid,$2::uuid,$3::uuid,$4,$5::uuid,$6,$7,$8,$9::numeric,$10::numeric,$11,$12::uuid)",
        vec![
            c.contract_id.to_string().into(),
            c.entity_id.to_string().into(),
            c.book_id.to_string().into(),
            c.code.clone().into(),
            c.party_id.map(|u| u.to_string()).into(),
            c.currency.clone().into(),
            c.lifecycle.as_str().into(),
            c.current_version_no.into(),
            c.billed_total.to_string().into(),
            c.recognized_total.to_string().into(),
            c.event_seq.into(),
            command_id.to_string().into(),
        ],
    ))
    .await
    .map(|_| ())
    .map_err(RevenueError::storage)
}

/// Read the head row without locking (read paths).
pub async fn get_contract(
    tx: &DatabaseTransaction,
    contract_id: Uuid,
) -> Result<Option<ContractRow>, RevenueError> {
    let row = tx
        .query_one(stmt(
            &format!("SELECT {CONTRACT_COLS} FROM rev_contracts WHERE contract_id = $1::uuid"),
            vec![contract_id.to_string().into()],
        ))
        .await
        .map_err(RevenueError::storage)?;
    row.map(|r| contract_from(&r)).transpose()
}

/// `FOR UPDATE` — the head lock serializing every position mutation.
pub async fn lock_contract(
    tx: &DatabaseTransaction,
    contract_id: Uuid,
) -> Result<Option<ContractRow>, RevenueError> {
    let row = tx
        .query_one(stmt(
            &format!(
                "SELECT {CONTRACT_COLS} FROM rev_contracts \
                 WHERE contract_id = $1::uuid FOR UPDATE"
            ),
            vec![contract_id.to_string().into()],
        ))
        .await
        .map_err(RevenueError::storage)?;
    row.map(|r| contract_from(&r)).transpose()
}

/// Update the mutable head columns under the guard trigger (row_version
/// must advance by exactly 1).
pub async fn update_contract_head(
    tx: &DatabaseTransaction,
    c: &ContractRow,
) -> Result<(), RevenueError> {
    tx.execute(stmt(
        "UPDATE rev_contracts SET lifecycle = $2, current_version_no = $3, \
         billed_total = $4::numeric, recognized_total = $5::numeric, event_seq = $6, \
         row_version = $7 \
         WHERE contract_id = $1::uuid",
        vec![
            c.contract_id.to_string().into(),
            c.lifecycle.as_str().into(),
            c.current_version_no.into(),
            c.billed_total.to_string().into(),
            c.recognized_total.to_string().into(),
            c.event_seq.into(),
            (c.row_version + 1).into(),
        ],
    ))
    .await
    .map(|_| ())
    .map_err(RevenueError::storage)
}

// ---------------------------------------------------------------------------
// versions
// ---------------------------------------------------------------------------

fn version_from(row: &sea_orm::QueryResult) -> Result<VersionRow, RevenueError> {
    Ok(VersionRow {
        contract_version_id: req_uuid(row, "contract_version_id")?,
        contract_id: req_uuid(row, "contract_id")?,
        version_no: req_i64(row, "version_no")?,
        modification_kind: ModificationKind::parse(&req_str(row, "modification_kind")?)
            .ok_or_else(|| RevenueError::dependency("modification_kind_decode"))?,
        recognition_profile: req_str(row, "recognition_profile")?,
        transaction_price: dec(row, "transaction_price")?,
        service_start: date(row, "service_start")?,
        service_end: date(row, "service_end")?,
        effective_date: date(row, "effective_date")?,
        deferral_account_number: req_str(row, "deferral_account_number")?,
        revenue_account_number: req_str(row, "revenue_account_number")?,
        billing_account_number: req_str(row, "billing_account_number")?,
        source_refs: opt_json(row, "source_refs")?.unwrap_or(serde_json::Value::Null),
        status: match req_str(row, "status")?.as_str() {
            "ACTIVE" => VersionedStatus::Active,
            "SUPERSEDED" => VersionedStatus::Superseded,
            s => {
                return Err(RevenueError::dependency(format!(
                    "version_status_decode:{s}"
                )))
            }
        },
        supersedes_version_id: opt_uuid(row, "supersedes_version_id")?,
        row_version: req_i64(row, "row_version")?,
    })
}

const VERSION_COLS: &str =
    "contract_version_id::text AS contract_version_id, contract_id::text AS contract_id, \
     version_no::text AS version_no, modification_kind, recognition_profile, \
     transaction_price::text AS transaction_price, \
     service_start::text AS service_start, service_end::text AS service_end, \
     effective_date::text AS effective_date, \
     deferral_account_number, revenue_account_number, billing_account_number, \
     source_refs::text AS source_refs, status, \
     supersedes_version_id::text AS supersedes_version_id, row_version::text AS row_version";

#[allow(clippy::too_many_arguments)]
pub async fn insert_version(
    tx: &DatabaseTransaction,
    v: &VersionRow,
    entity_id: Uuid,
    command_id: Uuid,
) -> Result<(), RevenueError> {
    tx.execute(stmt(
        "INSERT INTO rev_contract_versions \
         (contract_version_id, entity_id, contract_id, version_no, modification_kind, \
          recognition_profile, transaction_price, service_start, service_end, \
          effective_date, deferral_account_number, revenue_account_number, \
          billing_account_number, source_refs, status, supersedes_version_id, \
          created_command_id) \
         VALUES ($1::uuid,$2::uuid,$3::uuid,$4,$5,$6,$7::numeric,$8::date,$9::date,$10::date,\
          $11,$12,$13,$14::jsonb,$15,$16::uuid,$17::uuid)",
        vec![
            v.contract_version_id.to_string().into(),
            entity_id.to_string().into(),
            v.contract_id.to_string().into(),
            v.version_no.into(),
            v.modification_kind.as_str().into(),
            v.recognition_profile.clone().into(),
            v.transaction_price.to_string().into(),
            v.service_start.to_string().into(),
            v.service_end.to_string().into(),
            v.effective_date.to_string().into(),
            v.deferral_account_number.clone().into(),
            v.revenue_account_number.clone().into(),
            v.billing_account_number.clone().into(),
            v.source_refs.to_string().into(),
            v.status.as_str().into(),
            v.supersedes_version_id.map(|u| u.to_string()).into(),
            command_id.to_string().into(),
        ],
    ))
    .await
    .map(|_| ())
    .map_err(RevenueError::storage)
}

/// The contract's current (highest-version) row.
pub async fn current_version(
    tx: &DatabaseTransaction,
    contract_id: Uuid,
) -> Result<Option<VersionRow>, RevenueError> {
    let row = tx
        .query_one(stmt(
            &format!(
                "SELECT {VERSION_COLS} FROM rev_contract_versions \
                 WHERE contract_id = $1::uuid ORDER BY version_no DESC LIMIT 1"
            ),
            vec![contract_id.to_string().into()],
        ))
        .await
        .map_err(RevenueError::storage)?;
    row.map(|r| version_from(&r)).transpose()
}

/// Read one version row by id.
pub async fn get_version(
    tx: &DatabaseTransaction,
    contract_version_id: Uuid,
) -> Result<Option<VersionRow>, RevenueError> {
    let row = tx
        .query_one(stmt(
            &format!(
                "SELECT {VERSION_COLS} FROM rev_contract_versions \
                 WHERE contract_version_id = $1::uuid"
            ),
            vec![contract_version_id.to_string().into()],
        ))
        .await
        .map_err(RevenueError::storage)?;
    row.map(|r| version_from(&r)).transpose()
}

/// Mark a version SUPERSEDED under its guard.
pub async fn supersede_version(
    tx: &DatabaseTransaction,
    version_id: Uuid,
    row_version: i64,
) -> Result<(), RevenueError> {
    tx.execute(stmt(
        "UPDATE rev_contract_versions SET status = 'SUPERSEDED', row_version = $2 \
         WHERE contract_version_id = $1::uuid AND status = 'ACTIVE'",
        vec![version_id.to_string().into(), (row_version + 1).into()],
    ))
    .await
    .map(|_| ())
    .map_err(RevenueError::storage)
}

// ---------------------------------------------------------------------------
// obligations
// ---------------------------------------------------------------------------

fn obligation_from(row: &sea_orm::QueryResult) -> Result<ObligationRow, RevenueError> {
    Ok(ObligationRow {
        obligation_id: req_uuid(row, "obligation_id")?,
        contract_id: req_uuid(row, "contract_id")?,
        contract_version_id: req_uuid(row, "contract_version_id")?,
        obligation_key: req_str(row, "obligation_key")?,
        description: req_str(row, "description")?,
        allocated_price: dec(row, "allocated_price")?,
        schedule_amount: dec(row, "schedule_amount")?,
        service_start: date(row, "service_start")?,
        service_end: date(row, "service_end")?,
        status: match req_str(row, "status")?.as_str() {
            "ACTIVE" => VersionedStatus::Active,
            "SUPERSEDED" => VersionedStatus::Superseded,
            s => {
                return Err(RevenueError::dependency(format!(
                    "obligation_status_decode:{s}"
                )))
            }
        },
        row_version: req_i64(row, "row_version")?,
    })
}

const OBLIGATION_COLS: &str =
    "obligation_id::text AS obligation_id, contract_id::text AS contract_id, \
     contract_version_id::text AS contract_version_id, obligation_key, description, \
     allocated_price::text AS allocated_price, schedule_amount::text AS schedule_amount, \
     service_start::text AS service_start, service_end::text AS service_end, \
     status, row_version::text AS row_version";

pub async fn insert_obligation(
    tx: &DatabaseTransaction,
    o: &ObligationRow,
    entity_id: Uuid,
    command_id: Uuid,
) -> Result<(), RevenueError> {
    tx.execute(stmt(
        "INSERT INTO rev_obligations \
         (obligation_id, entity_id, contract_id, contract_version_id, obligation_key, \
          description, allocated_price, schedule_amount, service_start, service_end, \
          status, created_command_id) \
         VALUES ($1::uuid,$2::uuid,$3::uuid,$4::uuid,$5,$6,$7::numeric,$8::numeric,$9::date,$10::date,$11,$12::uuid)",
        vec![
            o.obligation_id.to_string().into(),
            entity_id.to_string().into(),
            o.contract_id.to_string().into(),
            o.contract_version_id.to_string().into(),
            o.obligation_key.clone().into(),
            o.description.clone().into(),
            o.allocated_price.to_string().into(),
            o.schedule_amount.to_string().into(),
            o.service_start.to_string().into(),
            o.service_end.to_string().into(),
            o.status.as_str().into(),
            command_id.to_string().into(),
        ],
    ))
    .await
    .map(|_| ())
    .map_err(RevenueError::storage)
}

/// Active obligations of a version, ordered by key.
pub async fn version_obligations(
    tx: &DatabaseTransaction,
    contract_version_id: Uuid,
) -> Result<Vec<ObligationRow>, RevenueError> {
    let rows = tx
        .query_all(stmt(
            &format!(
                "SELECT {OBLIGATION_COLS} FROM rev_obligations \
                 WHERE contract_version_id = $1::uuid ORDER BY obligation_key"
            ),
            vec![contract_version_id.to_string().into()],
        ))
        .await
        .map_err(RevenueError::storage)?;
    rows.iter().map(obligation_from).collect()
}

/// Amount already RECOGNIZED on obligations carrying `obligation_key`
/// across all earlier versions of the contract (the carryover a
/// prospective modification nets out).
pub async fn obligation_carryover(
    tx: &DatabaseTransaction,
    contract_id: Uuid,
    obligation_key: &str,
) -> Result<Decimal, RevenueError> {
    let row = tx
        .query_one(stmt(
            "SELECT COALESCE(SUM(o.amount),0)::text AS total \
             FROM rev_recognition_occurrences o \
             JOIN rev_obligations ob ON ob.obligation_id = o.obligation_id \
             WHERE o.contract_id = $1::uuid AND ob.obligation_key = $2 \
               AND o.status = 'RECOGNIZED'",
            vec![contract_id.to_string().into(), obligation_key.into()],
        ))
        .await
        .map_err(RevenueError::storage)?;
    let row = row.ok_or_else(|| RevenueError::dependency("carryover_row_missing"))?;
    dec(&row, "total")
}

/// Mark every ACTIVE obligation of a version SUPERSEDED.
pub async fn supersede_version_obligations(
    tx: &DatabaseTransaction,
    contract_version_id: Uuid,
) -> Result<u64, RevenueError> {
    let res = tx
        .execute(stmt(
            "UPDATE rev_obligations SET status = 'SUPERSEDED', \
             row_version = row_version + 1 \
             WHERE contract_version_id = $1::uuid AND status = 'ACTIVE'",
            vec![contract_version_id.to_string().into()],
        ))
        .await
        .map_err(RevenueError::storage)?;
    Ok(res.rows_affected())
}

// ---------------------------------------------------------------------------
// billing events
// ---------------------------------------------------------------------------

fn billing_from(row: &sea_orm::QueryResult) -> Result<BillingEventRow, RevenueError> {
    Ok(BillingEventRow {
        billing_event_id: req_uuid(row, "billing_event_id")?,
        contract_id: req_uuid(row, "contract_id")?,
        contract_version_id: req_uuid(row, "contract_version_id")?,
        seq: req_i64(row, "seq")?,
        billing_date: date(row, "billing_date")?,
        amount: dec(row, "amount")?,
        status: BillingStatus::parse(&req_str(row, "status")?)
            .ok_or_else(|| RevenueError::dependency("billing_status_decode"))?,
        posted_date: opt_date(row, "posted_date")?,
        journal_id: opt_uuid(row, "journal_id")?,
        document_ref: opt_str(row, "document_ref")?,
        row_version: req_i64(row, "row_version")?,
    })
}

const BILLING_COLS: &str =
    "billing_event_id::text AS billing_event_id, contract_id::text AS contract_id, \
     contract_version_id::text AS contract_version_id, seq::text AS seq, \
     billing_date::text AS billing_date, amount::text AS amount, status, \
     posted_date::text AS posted_date, journal_id::text AS journal_id, \
     document_ref, row_version::text AS row_version";

#[allow(clippy::too_many_arguments)]
pub async fn insert_billing_event(
    tx: &DatabaseTransaction,
    e: &BillingEventRow,
    entity_id: Uuid,
    command_id: Uuid,
) -> Result<(), RevenueError> {
    tx.execute(stmt(
        "INSERT INTO rev_billing_events \
         (billing_event_id, entity_id, contract_id, contract_version_id, seq, \
          billing_date, amount, status, document_ref, created_command_id) \
         VALUES ($1::uuid,$2::uuid,$3::uuid,$4::uuid,$5,$6::date,$7::numeric,$8,$9,$10::uuid)",
        vec![
            e.billing_event_id.to_string().into(),
            entity_id.to_string().into(),
            e.contract_id.to_string().into(),
            e.contract_version_id.to_string().into(),
            e.seq.into(),
            e.billing_date.to_string().into(),
            e.amount.to_string().into(),
            e.status.as_str().into(),
            e.document_ref.clone().into(),
            command_id.to_string().into(),
        ],
    ))
    .await
    .map(|_| ())
    .map_err(RevenueError::storage)
}

/// `FOR UPDATE` read of one billing event.
pub async fn lock_billing_event(
    tx: &DatabaseTransaction,
    billing_event_id: Uuid,
) -> Result<Option<BillingEventRow>, RevenueError> {
    let row = tx
        .query_one(stmt(
            &format!(
                "SELECT {BILLING_COLS} FROM rev_billing_events \
                 WHERE billing_event_id = $1::uuid FOR UPDATE"
            ),
            vec![billing_event_id.to_string().into()],
        ))
        .await
        .map_err(RevenueError::storage)?;
    row.map(|r| billing_from(&r)).transpose()
}

/// Mark the event BILLED with its journal facts.
pub async fn mark_billing_executed(
    tx: &DatabaseTransaction,
    e: &BillingEventRow,
    posted_date: NaiveDate,
    journal_id: Uuid,
    command_id: Uuid,
    document_ref: Option<&str>,
) -> Result<(), RevenueError> {
    tx.execute(stmt(
        "UPDATE rev_billing_events SET status = 'BILLED', posted_date = $2::date, \
         journal_id = $3::uuid, billed_command_id = $4::uuid, billed_at = NOW(), \
         document_ref = COALESCE($5, document_ref), row_version = $6 \
         WHERE billing_event_id = $1::uuid",
        vec![
            e.billing_event_id.to_string().into(),
            posted_date.to_string().into(),
            journal_id.to_string().into(),
            command_id.to_string().into(),
            document_ref.map(|s| s.to_string()).into(),
            (e.row_version + 1).into(),
        ],
    ))
    .await
    .map(|_| ())
    .map_err(RevenueError::storage)
}

/// Mark every PENDING billing event of a version SUPERSEDED.
pub async fn supersede_pending_billing(
    tx: &DatabaseTransaction,
    contract_version_id: Uuid,
) -> Result<u64, RevenueError> {
    let res = tx
        .execute(stmt(
            "UPDATE rev_billing_events SET status = 'SUPERSEDED', \
             row_version = row_version + 1 \
             WHERE contract_version_id = $1::uuid AND status = 'PENDING'",
            vec![contract_version_id.to_string().into()],
        ))
        .await
        .map_err(RevenueError::storage)?;
    Ok(res.rows_affected())
}

/// Mark every PENDING billing event of a contract CANCELLED.
pub async fn cancel_pending_billing(
    tx: &DatabaseTransaction,
    contract_id: Uuid,
) -> Result<u64, RevenueError> {
    let res = tx
        .execute(stmt(
            "UPDATE rev_billing_events SET status = 'CANCELLED', \
             row_version = row_version + 1 \
             WHERE contract_id = $1::uuid AND status = 'PENDING'",
            vec![contract_id.to_string().into()],
        ))
        .await
        .map_err(RevenueError::storage)?;
    Ok(res.rows_affected())
}

const BILLING_COLS_E: &str =
    "e.billing_event_id::text AS billing_event_id, e.contract_id::text AS contract_id, \
     e.contract_version_id::text AS contract_version_id, e.seq::text AS seq, \
     e.billing_date::text AS billing_date, e.amount::text AS amount, e.status, \
     e.posted_date::text AS posted_date, e.journal_id::text AS journal_id, \
     e.document_ref, e.row_version::text AS row_version";

/// A due scheduled event with its contract's book — the scan needs the
/// book to stage execute jobs.
#[derive(Debug, Clone)]
pub struct DueBilling {
    pub event: BillingEventRow,
    pub book_id: Uuid,
}

/// PENDING billing events due on or before `as_of` on ACTIVE contracts
/// (optionally one contract). Ordered for deterministic enqueue.
pub async fn due_billing(
    tx: &DatabaseTransaction,
    contract_id: Option<Uuid>,
    as_of: NaiveDate,
) -> Result<Vec<DueBilling>, RevenueError> {
    let rows = tx
        .query_all(stmt(
            &format!(
                "SELECT {BILLING_COLS_E}, c.book_id::text AS contract_book_id \
                 FROM rev_billing_events e \
                 JOIN rev_contracts c USING (contract_id) \
                 WHERE e.status = 'PENDING' AND e.billing_date <= $2::date \
                   AND c.lifecycle = 'ACTIVE' \
                   AND ($1::uuid IS NULL OR e.contract_id = $1::uuid) \
                 ORDER BY e.billing_date, e.billing_event_id"
            ),
            vec![
                contract_id.map(|u| u.to_string()).into(),
                as_of.to_string().into(),
            ],
        ))
        .await
        .map_err(RevenueError::storage)?;
    rows.iter()
        .map(|r| {
            Ok(DueBilling {
                event: billing_from(r)?,
                book_id: req_uuid(r, "contract_book_id")?,
            })
        })
        .collect()
}

/// PENDING billing count for one contract.
pub async fn pending_billing_count(
    tx: &DatabaseTransaction,
    contract_id: Uuid,
) -> Result<i64, RevenueError> {
    let row = tx
        .query_one(stmt(
            "SELECT COUNT(*)::text AS n FROM rev_billing_events \
             WHERE contract_id = $1::uuid AND status = 'PENDING'",
            vec![contract_id.to_string().into()],
        ))
        .await
        .map_err(RevenueError::storage)?;
    let row = row.ok_or_else(|| RevenueError::dependency("count_missing"))?;
    req_i64(&row, "n")
}

// ---------------------------------------------------------------------------
// credits
// ---------------------------------------------------------------------------

/// Insert an issued credit event (append-only).
#[allow(clippy::too_many_arguments)]
pub async fn insert_credit_event(
    tx: &DatabaseTransaction,
    credit_event_id: Uuid,
    entity_id: Uuid,
    contract_id: Uuid,
    contract_version_id: Uuid,
    credit_date: NaiveDate,
    amount: Decimal,
    reason: &str,
    journal_id: Uuid,
    document_ref: Option<&str>,
    command_id: Uuid,
) -> Result<(), RevenueError> {
    tx.execute(stmt(
        "INSERT INTO rev_credit_events \
         (credit_event_id, entity_id, contract_id, contract_version_id, credit_date, \
          amount, reason, journal_id, document_ref, issued_command_id) \
         VALUES ($1::uuid,$2::uuid,$3::uuid,$4::uuid,$5::date,$6::numeric,$7,$8::uuid,$9,$10::uuid)",
        vec![
            credit_event_id.to_string().into(),
            entity_id.to_string().into(),
            contract_id.to_string().into(),
            contract_version_id.to_string().into(),
            credit_date.to_string().into(),
            amount.to_string().into(),
            reason.into(),
            journal_id.to_string().into(),
            document_ref.map(|s| s.to_string()).into(),
            command_id.to_string().into(),
        ],
    ))
    .await
    .map(|_| ())
    .map_err(RevenueError::storage)
}

/// Total issued credits for a contract.
pub async fn credited_total(
    tx: &DatabaseTransaction,
    contract_id: Uuid,
) -> Result<Decimal, RevenueError> {
    let row = tx
        .query_one(stmt(
            "SELECT COALESCE(SUM(amount),0)::text AS total FROM rev_credit_events \
             WHERE contract_id = $1::uuid",
            vec![contract_id.to_string().into()],
        ))
        .await
        .map_err(RevenueError::storage)?;
    let row = row.ok_or_else(|| RevenueError::dependency("credit_total_missing"))?;
    dec(&row, "total")
}

// ---------------------------------------------------------------------------
// recognition occurrences
// ---------------------------------------------------------------------------

fn occurrence_from(row: &sea_orm::QueryResult) -> Result<OccurrenceRow, RevenueError> {
    Ok(OccurrenceRow {
        occurrence_id: req_uuid(row, "occurrence_id")?,
        contract_id: req_uuid(row, "contract_id")?,
        contract_version_id: req_uuid(row, "contract_version_id")?,
        obligation_id: opt_uuid(row, "obligation_id")?,
        seq: req_i64(row, "seq")?,
        occurrence_kind: match req_str(row, "occurrence_kind")?.as_str() {
            "REGULAR" => OccurrenceKind::Regular,
            "CATCHUP" => OccurrenceKind::Catchup,
            s => {
                return Err(RevenueError::dependency(format!(
                    "occurrence_kind_decode:{s}"
                )))
            }
        },
        period_start: date(row, "period_start")?,
        period_end: date(row, "period_end")?,
        recognition_date: date(row, "recognition_date")?,
        amount: dec(row, "amount")?,
        status: OccurrenceStatus::parse(&req_str(row, "status")?)
            .ok_or_else(|| RevenueError::dependency("occurrence_status_decode"))?,
        posted_date: opt_date(row, "posted_date")?,
        journal_id: opt_uuid(row, "journal_id")?,
        row_version: req_i64(row, "row_version")?,
    })
}

const OCCURRENCE_COLS: &str =
    "occurrence_id::text AS occurrence_id, contract_id::text AS contract_id, \
     contract_version_id::text AS contract_version_id, \
     obligation_id::text AS obligation_id, seq::text AS seq, occurrence_kind, \
     period_start::text AS period_start, period_end::text AS period_end, \
     recognition_date::text AS recognition_date, amount::text AS amount, status, \
     posted_date::text AS posted_date, journal_id::text AS journal_id, row_version::text AS row_version";

#[allow(clippy::too_many_arguments)]
pub async fn insert_occurrence(
    tx: &DatabaseTransaction,
    o: &OccurrenceRow,
    entity_id: Uuid,
    command_id: Uuid,
) -> Result<(), RevenueError> {
    tx.execute(stmt(
        "INSERT INTO rev_recognition_occurrences \
         (occurrence_id, entity_id, contract_id, contract_version_id, obligation_id, \
          seq, occurrence_kind, period_start, period_end, recognition_date, amount, \
          status, created_command_id) \
         VALUES ($1::uuid,$2::uuid,$3::uuid,$4::uuid,$5::uuid,$6,$7,$8::date,$9::date,\
          $10::date,$11::numeric,$12,$13::uuid)",
        vec![
            o.occurrence_id.to_string().into(),
            entity_id.to_string().into(),
            o.contract_id.to_string().into(),
            o.contract_version_id.to_string().into(),
            o.obligation_id.map(|u| u.to_string()).into(),
            o.seq.into(),
            o.occurrence_kind.as_str().into(),
            o.period_start.to_string().into(),
            o.period_end.to_string().into(),
            o.recognition_date.to_string().into(),
            o.amount.to_string().into(),
            o.status.as_str().into(),
            command_id.to_string().into(),
        ],
    ))
    .await
    .map(|_| ())
    .map_err(RevenueError::storage)
}

/// `FOR UPDATE` read of one occurrence.
pub async fn lock_occurrence(
    tx: &DatabaseTransaction,
    occurrence_id: Uuid,
) -> Result<Option<OccurrenceRow>, RevenueError> {
    let row = tx
        .query_one(stmt(
            &format!(
                "SELECT {OCCURRENCE_COLS} FROM rev_recognition_occurrences \
                 WHERE occurrence_id = $1::uuid FOR UPDATE"
            ),
            vec![occurrence_id.to_string().into()],
        ))
        .await
        .map_err(RevenueError::storage)?;
    row.map(|r| occurrence_from(&r)).transpose()
}

/// Mark the occurrence RECOGNIZED with its journal facts.
pub async fn mark_occurrence_executed(
    tx: &DatabaseTransaction,
    o: &OccurrenceRow,
    posted_date: NaiveDate,
    journal_id: Uuid,
    command_id: Uuid,
) -> Result<(), RevenueError> {
    tx.execute(stmt(
        "UPDATE rev_recognition_occurrences SET status = 'RECOGNIZED', \
         posted_date = $2::date, journal_id = $3::uuid, \
         recognized_command_id = $4::uuid, recognized_at = NOW(), row_version = $5 \
         WHERE occurrence_id = $1::uuid",
        vec![
            o.occurrence_id.to_string().into(),
            posted_date.to_string().into(),
            journal_id.to_string().into(),
            command_id.to_string().into(),
            (o.row_version + 1).into(),
        ],
    ))
    .await
    .map(|_| ())
    .map_err(RevenueError::storage)
}

/// Mark every PENDING occurrence of a version SUPERSEDED.
pub async fn supersede_pending_occurrences(
    tx: &DatabaseTransaction,
    contract_version_id: Uuid,
) -> Result<u64, RevenueError> {
    let res = tx
        .execute(stmt(
            "UPDATE rev_recognition_occurrences SET status = 'SUPERSEDED', \
             row_version = row_version + 1 \
             WHERE contract_version_id = $1::uuid AND status = 'PENDING'",
            vec![contract_version_id.to_string().into()],
        ))
        .await
        .map_err(RevenueError::storage)?;
    Ok(res.rows_affected())
}

/// Mark every PENDING occurrence of a contract CANCELLED.
pub async fn cancel_pending_occurrences(
    tx: &DatabaseTransaction,
    contract_id: Uuid,
) -> Result<u64, RevenueError> {
    let res = tx
        .execute(stmt(
            "UPDATE rev_recognition_occurrences SET status = 'CANCELLED', \
             row_version = row_version + 1 \
             WHERE contract_id = $1::uuid AND status = 'PENDING'",
            vec![contract_id.to_string().into()],
        ))
        .await
        .map_err(RevenueError::storage)?;
    Ok(res.rows_affected())
}

const OCCURRENCE_COLS_O: &str =
    "o.occurrence_id::text AS occurrence_id, o.contract_id::text AS contract_id, \
     o.contract_version_id::text AS contract_version_id, \
     o.obligation_id::text AS obligation_id, o.seq::text AS seq, o.occurrence_kind, \
     o.period_start::text AS period_start, o.period_end::text AS period_end, \
     o.recognition_date::text AS recognition_date, o.amount::text AS amount, o.status, \
     o.posted_date::text AS posted_date, o.journal_id::text AS journal_id, \
     o.row_version::text AS row_version";

/// A due occurrence with its contract's book.
#[derive(Debug, Clone)]
pub struct DueOccurrence {
    pub occurrence: OccurrenceRow,
    pub book_id: Uuid,
}

/// PENDING occurrences due on or before `as_of` on ACTIVE contracts.
pub async fn due_occurrences(
    tx: &DatabaseTransaction,
    contract_id: Option<Uuid>,
    as_of: NaiveDate,
) -> Result<Vec<DueOccurrence>, RevenueError> {
    let rows = tx
        .query_all(stmt(
            &format!(
                "SELECT {OCCURRENCE_COLS_O}, c.book_id::text AS contract_book_id \
                 FROM rev_recognition_occurrences o \
                 JOIN rev_contracts c USING (contract_id) \
                 WHERE o.status = 'PENDING' AND o.recognition_date <= $2::date \
                   AND c.lifecycle = 'ACTIVE' \
                   AND ($1::uuid IS NULL OR o.contract_id = $1::uuid) \
                 ORDER BY o.recognition_date, o.occurrence_id"
            ),
            vec![
                contract_id.map(|u| u.to_string()).into(),
                as_of.to_string().into(),
            ],
        ))
        .await
        .map_err(RevenueError::storage)?;
    rows.iter()
        .map(|r| {
            Ok(DueOccurrence {
                occurrence: occurrence_from(r)?,
                book_id: req_uuid(r, "contract_book_id")?,
            })
        })
        .collect()
}

/// PENDING occurrence count for one contract.
pub async fn pending_occurrence_count(
    tx: &DatabaseTransaction,
    contract_id: Uuid,
) -> Result<i64, RevenueError> {
    let row = tx
        .query_one(stmt(
            "SELECT COUNT(*)::text AS n FROM rev_recognition_occurrences \
             WHERE contract_id = $1::uuid AND status = 'PENDING'",
            vec![contract_id.to_string().into()],
        ))
        .await
        .map_err(RevenueError::storage)?;
    let row = row.ok_or_else(|| RevenueError::dependency("count_missing"))?;
    req_i64(&row, "n")
}

/// Sum of RECOGNIZED occurrence amounts (the proof-side of the head
/// counter — must equal `recognized_total`).
pub async fn recognized_sum(
    tx: &DatabaseTransaction,
    contract_id: Uuid,
) -> Result<Decimal, RevenueError> {
    let row = tx
        .query_one(stmt(
            "SELECT COALESCE(SUM(amount),0)::text AS total \
             FROM rev_recognition_occurrences \
             WHERE contract_id = $1::uuid AND status = 'RECOGNIZED'",
            vec![contract_id.to_string().into()],
        ))
        .await
        .map_err(RevenueError::storage)?;
    let row = row.ok_or_else(|| RevenueError::dependency("recognized_sum_missing"))?;
    dec(&row, "total")
}

/// Sum of BILLED billing events (charges only) — must equal
/// `billed_total + credited_total`.
pub async fn billed_sum(
    tx: &DatabaseTransaction,
    contract_id: Uuid,
) -> Result<Decimal, RevenueError> {
    let row = tx
        .query_one(stmt(
            "SELECT COALESCE(SUM(amount),0)::text AS total \
             FROM rev_billing_events \
             WHERE contract_id = $1::uuid AND status = 'BILLED'",
            vec![contract_id.to_string().into()],
        ))
        .await
        .map_err(RevenueError::storage)?;
    let row = row.ok_or_else(|| RevenueError::dependency("billed_sum_missing"))?;
    dec(&row, "total")
}

// ---------------------------------------------------------------------------
// event journal
// ---------------------------------------------------------------------------

/// Append one contract event; the caller owns seq allocation (head
/// `event_seq` bumped in the same statement batch).
pub async fn append_contract_event(
    tx: &DatabaseTransaction,
    contract: &ContractRow,
    kind: EventKind,
    detail: serde_json::Value,
    command_id: Uuid,
) -> Result<Uuid, RevenueError> {
    let event_id =
        super::digest::contract_event_identity(&command_id, &kind.as_str().to_lowercase());
    tx.execute(stmt(
        "INSERT INTO rev_contract_events \
         (event_id, entity_id, contract_id, seq, kind, detail, command_id) \
         VALUES ($1::uuid,$2::uuid,$3::uuid,$4,$5,$6::jsonb,$7::uuid)",
        vec![
            event_id.to_string().into(),
            contract.entity_id.to_string().into(),
            contract.contract_id.to_string().into(),
            contract.event_seq.into(),
            kind.as_str().into(),
            detail.to_string().into(),
            command_id.to_string().into(),
        ],
    ))
    .await
    .map_err(RevenueError::storage)?;
    Ok(event_id)
}

/// The `chart_of_accounts` existence + activity gate used at version
/// creation — the posting bridge re-resolves at execution; this check
/// fails the contract early with a typed error.
pub async fn chart_account_active(
    tx: &DatabaseTransaction,
    account_number: &str,
) -> Result<(), RevenueError> {
    let row = tx
        .query_one(stmt(
            "SELECT is_active FROM chart_of_accounts WHERE account_number = $1",
            vec![account_number.into()],
        ))
        .await
        .map_err(RevenueError::storage)?;
    match row {
        None => Err(RevenueError::not_found("chart_of_accounts", account_number)),
        Some(r) => {
            let active: bool = r
                .try_get::<bool>("", "is_active")
                .map_err(|e| RevenueError::dependency(format!("account_decode:{e}")))?;
            if active {
                Ok(())
            } else {
                Err(RevenueError::forbidden(format!(
                    "account_inactive:{account_number}"
                )))
            }
        }
    }
}
