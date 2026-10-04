//! SQL access for the FX lane's tables — raw parameterized statements
//! behind `rowutil::stmt`, `::text` casts on every non-text column.
//! Every reader is tenant-schema-scoped by the ambient `search_path`
//! transaction (the harness/`uow` sets it once per command).

use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DatabaseTransaction};
use uuid::Uuid;

use super::error::FxError;
use super::rowutil as ru;
use super::types::*;
use crate::finance::context::AccountingDate;

// ---------------------------------------------------------------------------
// rate versions
// ---------------------------------------------------------------------------

const VERSION_COLUMNS: &str = "rate_version_id::text, entity_id::text, source, \
    source_name, version_label, effective_date::text, approved_by_kind, \
    approved_by_id::text, detail::text, created_command_id::text, created_at, seq::text";

fn decode_version(r: &sea_orm::QueryResult) -> Result<RateVersion, FxError> {
    Ok(RateVersion {
        rate_version_id: ru::req_uuid(r, "rate_version_id")?,
        entity_id: ru::req_uuid(r, "entity_id")?,
        source: RateSource::parse(&ru::req_str(r, "source")?)
            .ok_or_else(|| FxError::dependency("source_decode"))?,
        source_name: ru::req_str(r, "source_name")?,
        version_label: ru::req_str(r, "version_label")?,
        effective_date: ru::req_date(r, "effective_date")?,
        approved_by_kind: ru::opt_str(r, "approved_by_kind")?,
        approved_by_id: ru::opt_uuid(r, "approved_by_id")?,
        detail: ru::opt_str(r, "detail")?
            .and_then(|v| serde_json::from_str(&v).ok())
            .unwrap_or(serde_json::json!({})),
        created_command_id: ru::req_uuid(r, "created_command_id")?,
        created_at: ru::ts(r, "created_at"),
        seq: ru::opt_i64(r, "seq")?.unwrap_or(0),
    })
}

/// Insert the version row. Returns `(version, created)` — a replay of the
/// same natural key converges on the stored row.
pub async fn insert_version(
    tx: &DatabaseTransaction,
    v: &RateVersion,
) -> Result<(RateVersion, bool), FxError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "INSERT INTO fx_rate_versions \
                 (rate_version_id, entity_id, source, source_name, version_label, \
                  effective_date, approved_by_kind, approved_by_id, detail, \
                  created_command_id) \
                 VALUES ($1::uuid,$2::uuid,$3,$4,$5,$6::date,$7,$8::uuid,$9::jsonb,$10::uuid) \
                 ON CONFLICT (entity_id, source, source_name, version_label) DO NOTHING \
                 RETURNING {VERSION_COLUMNS}"
            ),
            vec![
                v.rate_version_id.to_string().into(),
                v.entity_id.to_string().into(),
                v.source.as_str().into(),
                v.source_name.clone().into(),
                v.version_label.clone().into(),
                v.effective_date.to_db_string().into(),
                v.approved_by_kind.clone().into(),
                v.approved_by_id.map(|u| u.to_string()).into(),
                v.detail.to_string().into(),
                v.created_command_id.to_string().into(),
            ],
        ))
        .await
        .map_err(FxError::storage)?;
    match row {
        Some(r) => Ok((decode_version(&r)?, true)),
        None => {
            let existing = get_version_by_natural(
                tx,
                &v.entity_id,
                v.source.as_str(),
                &v.source_name,
                &v.version_label,
            )
            .await?
            .ok_or_else(|| {
                FxError::dependency("fx_rate_versions:conflict_without_row".to_string())
            })?;
            Ok((existing, false))
        }
    }
}

/// Natural-key read.
pub async fn get_version_by_natural(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    source: &str,
    source_name: &str,
    version_label: &str,
) -> Result<Option<RateVersion>, FxError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "SELECT {VERSION_COLUMNS} FROM fx_rate_versions \
                 WHERE entity_id = $1::uuid AND source = $2 \
                   AND source_name = $3 AND version_label = $4"
            ),
            vec![
                entity_id.to_string().into(),
                source.into(),
                source_name.into(),
                version_label.into(),
            ],
        ))
        .await
        .map_err(FxError::storage)?;
    row.map(|r| decode_version(&r)).transpose()
}

/// Read by id.
pub async fn get_version(
    tx: &DatabaseTransaction,
    rate_version_id: &Uuid,
) -> Result<Option<RateVersion>, FxError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "SELECT {VERSION_COLUMNS} FROM fx_rate_versions \
                 WHERE rate_version_id = $1::uuid"
            ),
            vec![rate_version_id.to_string().into()],
        ))
        .await
        .map_err(FxError::storage)?;
    row.map(|r| decode_version(&r)).transpose()
}

// ---------------------------------------------------------------------------
// rates
// ---------------------------------------------------------------------------

const RATE_COLUMNS: &str = "rate_id::text, rate_version_id::text, entity_id::text, \
    base_currency, quote_currency, rate::text, value_date::text, \
    created_command_id::text, created_at";

/// `r.`-qualified variant for the versions JOIN (ambiguous otherwise).
const RATE_COLUMNS_R: &str = "r.rate_id::text, r.rate_version_id::text, r.entity_id::text, \
    r.base_currency, r.quote_currency, r.rate::text, r.value_date::text, \
    r.created_command_id::text, r.created_at";

fn decode_rate(r: &sea_orm::QueryResult) -> Result<StoredRate, FxError> {
    Ok(StoredRate {
        rate_id: ru::req_uuid(r, "rate_id")?,
        rate_version_id: ru::req_uuid(r, "rate_version_id")?,
        entity_id: ru::req_uuid(r, "entity_id")?,
        base_currency: ru::req_str(r, "base_currency")?,
        quote_currency: ru::req_str(r, "quote_currency")?,
        rate: ru::req_dec(r, "rate")?,
        value_date: ru::req_date(r, "value_date")?,
        created_command_id: ru::req_uuid(r, "created_command_id")?,
        created_at: ru::ts(r, "created_at"),
    })
}

/// Insert one rate row under its version. Returns `false` when the
/// (version, pair) row already exists — the caller compares material.
pub async fn insert_rate(tx: &DatabaseTransaction, r: &StoredRate) -> Result<bool, FxError> {
    let res = tx
        .execute(ru::stmt(
            "INSERT INTO fx_rates \
             (rate_id, rate_version_id, entity_id, base_currency, quote_currency, \
              rate, value_date, created_command_id) \
             VALUES ($1::uuid,$2::uuid,$3::uuid,$4,$5,$6::numeric,$7::date,$8::uuid) \
             ON CONFLICT (rate_version_id, base_currency, quote_currency) DO NOTHING",
            vec![
                r.rate_id.to_string().into(),
                r.rate_version_id.to_string().into(),
                r.entity_id.to_string().into(),
                r.base_currency.clone().into(),
                r.quote_currency.clone().into(),
                r.rate.to_string().into(),
                r.value_date.to_db_string().into(),
                r.created_command_id.to_string().into(),
            ],
        ))
        .await
        .map_err(FxError::storage)?;
    Ok(res.rows_affected() > 0)
}

/// The stored rate for a pair inside a version.
pub async fn get_rate_in_version(
    tx: &DatabaseTransaction,
    rate_version_id: &Uuid,
    base: &str,
    quote: &str,
) -> Result<Option<StoredRate>, FxError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "SELECT {RATE_COLUMNS} FROM fx_rates \
                 WHERE rate_version_id = $1::uuid AND base_currency = $2 \
                   AND quote_currency = $3"
            ),
            vec![
                rate_version_id.to_string().into(),
                base.into(),
                quote.into(),
            ],
        ))
        .await
        .map_err(FxError::storage)?;
    row.map(|r| decode_rate(&r)).transpose()
}

/// Newest version (insert-order `seq`) carrying the pair, with the
/// version's `effective_date` at or before `value_date`.
pub async fn resolve_rate(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    base: &str,
    quote: &str,
    value_date: &AccountingDate,
) -> Result<Option<StoredRate>, FxError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "SELECT {RATE_COLUMNS_R} FROM fx_rates r \
                 JOIN fx_rate_versions v ON v.rate_version_id = r.rate_version_id \
                 WHERE r.entity_id = $1::uuid AND r.base_currency = $2 \
                   AND r.quote_currency = $3 AND v.effective_date <= $4::date \
                 ORDER BY v.seq DESC, r.value_date DESC, r.rate_id \
                 LIMIT 1"
            ),
            vec![
                entity_id.to_string().into(),
                base.into(),
                quote.into(),
                value_date.to_db_string().into(),
            ],
        ))
        .await
        .map_err(FxError::storage)?;
    row.map(|r| decode_rate(&r)).transpose()
}

/// Every rate row in a version (replay material compare).
pub async fn list_rates_in_version(
    tx: &DatabaseTransaction,
    rate_version_id: &Uuid,
) -> Result<Vec<StoredRate>, FxError> {
    let rows = tx
        .query_all(ru::stmt(
            &format!(
                "SELECT {RATE_COLUMNS} FROM fx_rates \
                 WHERE rate_version_id = $1::uuid \
                 ORDER BY base_currency, quote_currency"
            ),
            vec![rate_version_id.to_string().into()],
        ))
        .await
        .map_err(FxError::storage)?;
    rows.iter().map(decode_rate).collect()
}

// ---------------------------------------------------------------------------
// conversions
// ---------------------------------------------------------------------------

const CONVERSION_COLUMNS: &str = "conversion_id::text, entity_id::text, \
    book_id::text, purpose, rate_version_id::text, rate_id::text, direction, \
    source_currency, source_amount::text, functional_currency, \
    functional_amount::text, item_carry_delta::text, advance_delta::text, \
    recognized::text, rounding_mode, rounding_residual::text, \
    value_date::text, subject_kind, subject_id::text, journal_id::text, \
    command_id::text, created_at, detail::text";

fn decode_conversion(r: &sea_orm::QueryResult) -> Result<Conversion, FxError> {
    Ok(Conversion {
        conversion_id: ru::req_uuid(r, "conversion_id")?,
        entity_id: ru::req_uuid(r, "entity_id")?,
        book_id: ru::req_uuid(r, "book_id")?,
        purpose: match ru::req_str(r, "purpose")?.as_str() {
            "ISSUE" => ConversionPurpose::Issue,
            "SETTLE" => ConversionPurpose::Settle,
            "PARK" => ConversionPurpose::Park,
            "REVERT" => ConversionPurpose::Revert,
            _ => return Err(FxError::dependency("purpose_decode")),
        },
        rate_version_id: ru::req_uuid(r, "rate_version_id")?,
        rate_id: ru::req_uuid(r, "rate_id")?,
        direction: match ru::req_str(r, "direction")?.as_str() {
            "BASE_TO_QUOTE" => crate::finance::context::values::ConversionDirection::BaseToQuote,
            "QUOTE_TO_BASE" => crate::finance::context::values::ConversionDirection::QuoteToBase,
            _ => return Err(FxError::dependency("direction_decode")),
        },
        source_currency: ru::req_str(r, "source_currency")?,
        source_amount: ru::req_dec(r, "source_amount")?,
        functional_currency: ru::req_str(r, "functional_currency")?,
        functional_amount: ru::req_dec(r, "functional_amount")?,
        item_carry_delta: ru::req_dec(r, "item_carry_delta")?,
        advance_delta: ru::req_dec(r, "advance_delta")?,
        recognized: ru::req_dec(r, "recognized")?,
        rounding_mode: ru::req_str(r, "rounding_mode")?,
        rounding_residual: ru::req_dec(r, "rounding_residual")?,
        value_date: ru::req_date(r, "value_date")?,
        subject_kind: match ru::req_str(r, "subject_kind")?.as_str() {
            "OPEN_ITEM" => SubjectKind::OpenItem,
            "ALLOCATION" => SubjectKind::Allocation,
            "SETTLEMENT" => SubjectKind::Settlement,
            "DOCUMENT" => SubjectKind::Document,
            _ => return Err(FxError::dependency("subject_kind_decode")),
        },
        subject_id: ru::req_uuid(r, "subject_id")?,
        journal_id: ru::opt_uuid(r, "journal_id")?,
        command_id: ru::req_uuid(r, "command_id")?,
        created_at: ru::ts(r, "created_at"),
        detail: ru::opt_str(r, "detail")?
            .and_then(|v| serde_json::from_str(&v).ok())
            .unwrap_or(serde_json::json!({})),
    })
}

/// Insert one conversion leg — append-only.
pub async fn insert_conversion(tx: &DatabaseTransaction, c: &Conversion) -> Result<(), FxError> {
    tx.execute(ru::stmt(
        "INSERT INTO fx_conversions \
         (conversion_id, entity_id, book_id, purpose, rate_version_id, rate_id, \
          direction, source_currency, source_amount, functional_currency, \
          functional_amount, item_carry_delta, advance_delta, recognized, \
          rounding_mode, rounding_residual, value_date, subject_kind, \
          subject_id, journal_id, command_id, detail) \
         VALUES ($1::uuid,$2::uuid,$3::uuid,$4,$5::uuid,$6::uuid,$7,$8, \
          $9::numeric,$10,$11::numeric,$12::numeric,$13::numeric,$14::numeric, \
          $15,$16::numeric,$17::date,$18,$19::uuid,$20::uuid,$21::uuid,$22::jsonb)",
        vec![
            c.conversion_id.to_string().into(),
            c.entity_id.to_string().into(),
            c.book_id.to_string().into(),
            c.purpose.as_str().into(),
            c.rate_version_id.to_string().into(),
            c.rate_id.to_string().into(),
            match c.direction {
                crate::finance::context::values::ConversionDirection::BaseToQuote => {
                    "BASE_TO_QUOTE"
                }
                crate::finance::context::values::ConversionDirection::QuoteToBase => {
                    "QUOTE_TO_BASE"
                }
            }
            .into(),
            c.source_currency.clone().into(),
            ru::money(&c.source_amount),
            c.functional_currency.clone().into(),
            ru::money(&c.functional_amount),
            ru::money(&c.item_carry_delta),
            ru::money(&c.advance_delta),
            ru::money(&c.recognized),
            c.rounding_mode.clone().into(),
            c.rounding_residual.to_string().into(),
            c.value_date.to_db_string().into(),
            c.subject_kind.as_str().into(),
            c.subject_id.to_string().into(),
            c.journal_id.map(|j| j.to_string()).into(),
            c.command_id.to_string().into(),
            c.detail.to_string().into(),
        ],
    ))
    .await
    .map_err(FxError::storage)?;
    Ok(())
}

/// All conversions bound to a subject (append-only order).
pub async fn list_conversions_for_subject(
    tx: &DatabaseTransaction,
    subject_kind: &str,
    subject_id: &Uuid,
) -> Result<Vec<Conversion>, FxError> {
    let rows = tx
        .query_all(ru::stmt(
            &format!(
                "SELECT {CONVERSION_COLUMNS} FROM fx_conversions \
                 WHERE subject_kind = $1 AND subject_id = $2::uuid \
                 ORDER BY created_at, conversion_id"
            ),
            vec![subject_kind.into(), subject_id.to_string().into()],
        ))
        .await
        .map_err(FxError::storage)?;
    rows.iter().map(decode_conversion).collect()
}

/// The signed item-carry total from the conversion spine
/// (ISSUE − SETTLE + REVERT). Revaluation adjustments are summed by
/// `carry::current` from the revaluation lines, not here.
pub async fn item_carry_from_conversions(
    tx: &DatabaseTransaction,
    open_item_id: &Uuid,
) -> Result<Decimal, FxError> {
    let row = tx
        .query_one(ru::stmt(
            "SELECT COALESCE(SUM(item_carry_delta), 0)::text AS v \
             FROM fx_conversions WHERE \
               (subject_kind = 'OPEN_ITEM' AND subject_id = $1::uuid) \
               OR detail->>'open_item_id' = $1::text",
            vec![open_item_id.to_string().into()],
        ))
        .await
        .map_err(FxError::storage)?;
    match row {
        Some(r) => Ok(ru::opt_dec(&r, "v")?.unwrap_or(Decimal::ZERO)),
        None => Ok(Decimal::ZERO),
    }
}

/// The SETTLE conversion recorded for one allocation (carry cleared +
/// realized result bound at settle time).
pub async fn get_settle_conversion(
    tx: &DatabaseTransaction,
    allocation_id: &Uuid,
) -> Result<Option<Conversion>, FxError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "SELECT {CONVERSION_COLUMNS} FROM fx_conversions \
                 WHERE subject_kind = 'ALLOCATION' AND subject_id = $1::uuid \
                   AND purpose = 'SETTLE' LIMIT 1"
            ),
            vec![allocation_id.to_string().into()],
        ))
        .await
        .map_err(FxError::storage)?;
    row.map(|r| decode_conversion(&r)).transpose()
}

/// The PARK conversion for a settlement — the residual's bound rate.
pub async fn get_park_conversion(
    tx: &DatabaseTransaction,
    settlement_id: &Uuid,
) -> Result<Option<Conversion>, FxError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "SELECT {CONVERSION_COLUMNS} FROM fx_conversions \
                 WHERE subject_kind = 'SETTLEMENT' AND subject_id = $1::uuid \
                   AND purpose = 'PARK' LIMIT 1"
            ),
            vec![settlement_id.to_string().into()],
        ))
        .await
        .map_err(FxError::storage)?;
    row.map(|r| decode_conversion(&r)).transpose()
}

/// Sum of posted (non-reversed) revaluation adjustments on an item.
pub async fn item_revaluation_adjustments(
    tx: &DatabaseTransaction,
    open_item_id: &Uuid,
) -> Result<Decimal, FxError> {
    let row = tx
        .query_one(ru::stmt(
            "SELECT COALESCE(SUM(l.adjustment), 0)::text AS v \
             FROM fx_revaluation_lines l \
             JOIN fx_revaluation_runs r ON r.revaluation_id = l.revaluation_id \
             WHERE l.open_item_id = $1::uuid AND r.status = 'POSTED'",
            vec![open_item_id.to_string().into()],
        ))
        .await
        .map_err(FxError::storage)?;
    match row {
        Some(r) => Ok(ru::opt_dec(&r, "v")?.unwrap_or(Decimal::ZERO)),
        None => Ok(Decimal::ZERO),
    }
}

// ---------------------------------------------------------------------------
// revaluation runs + lines
// ---------------------------------------------------------------------------

const RUN_COLUMNS: &str = "revaluation_id::text, entity_id::text, book_id::text, \
    policy_version, as_of_date::text, rate_version_id::text, status, \
    journal_id::text, reversal_journal_id::text, created_command_id::text, \
    created_at, reversed_at, reversed_command_id::text, row_version::text, \
    detail::text";

fn decode_run(r: &sea_orm::QueryResult) -> Result<RevaluationRun, FxError> {
    Ok(RevaluationRun {
        revaluation_id: ru::req_uuid(r, "revaluation_id")?,
        entity_id: ru::req_uuid(r, "entity_id")?,
        book_id: ru::req_uuid(r, "book_id")?,
        policy_version: ru::req_str(r, "policy_version")?,
        as_of_date: ru::req_date(r, "as_of_date")?,
        rate_version_id: ru::req_uuid(r, "rate_version_id")?,
        status: match ru::req_str(r, "status")?.as_str() {
            "POSTED" => RevaluationStatus::Posted,
            "REVERSED" => RevaluationStatus::Reversed,
            _ => return Err(FxError::dependency("revaluation_status_decode")),
        },
        journal_id: ru::opt_uuid(r, "journal_id")?,
        reversal_journal_id: ru::opt_uuid(r, "reversal_journal_id")?,
        created_command_id: ru::req_uuid(r, "created_command_id")?,
        created_at: ru::ts(r, "created_at"),
        reversed_at: ru::ts(r, "reversed_at"),
        reversed_command_id: ru::opt_uuid(r, "reversed_command_id")?,
        row_version: ru::opt_i64(r, "row_version")?.unwrap_or(1),
        detail: ru::opt_str(r, "detail")?
            .and_then(|v| serde_json::from_str(&v).ok())
            .unwrap_or(serde_json::json!({})),
    })
}

/// Insert the run row (status POSTED, `journal_id` may be NULL for an
/// all-zero schedule).
pub async fn insert_run(tx: &DatabaseTransaction, r: &RevaluationRun) -> Result<bool, FxError> {
    let res = tx
        .execute(ru::stmt(
            "INSERT INTO fx_revaluation_runs \
             (revaluation_id, entity_id, book_id, policy_version, as_of_date, \
              rate_version_id, status, journal_id, created_command_id, detail) \
             VALUES ($1::uuid,$2::uuid,$3::uuid,$4,$5::date,$6::uuid,'POSTED', \
              $7::uuid,$8::uuid,$9::jsonb) \
             ON CONFLICT (entity_id, book_id, policy_version, as_of_date) \
             DO NOTHING",
            vec![
                r.revaluation_id.to_string().into(),
                r.entity_id.to_string().into(),
                r.book_id.to_string().into(),
                r.policy_version.clone().into(),
                r.as_of_date.to_db_string().into(),
                r.rate_version_id.to_string().into(),
                r.journal_id.map(|j| j.to_string()).into(),
                r.created_command_id.to_string().into(),
                r.detail.to_string().into(),
            ],
        ))
        .await
        .map_err(FxError::storage)?;
    Ok(res.rows_affected() > 0)
}

/// Read by id.
pub async fn get_run(
    tx: &DatabaseTransaction,
    revaluation_id: &Uuid,
) -> Result<Option<RevaluationRun>, FxError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "SELECT {RUN_COLUMNS} FROM fx_revaluation_runs \
                 WHERE revaluation_id = $1::uuid"
            ),
            vec![revaluation_id.to_string().into()],
        ))
        .await
        .map_err(FxError::storage)?;
    row.map(|r| decode_run(&r)).transpose()
}

/// Read by id under `FOR UPDATE` — the reversal gate.
pub async fn get_run_for_update(
    tx: &DatabaseTransaction,
    revaluation_id: &Uuid,
) -> Result<Option<RevaluationRun>, FxError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "SELECT {RUN_COLUMNS} FROM fx_revaluation_runs \
                 WHERE revaluation_id = $1::uuid FOR UPDATE"
            ),
            vec![revaluation_id.to_string().into()],
        ))
        .await
        .map_err(FxError::storage)?;
    row.map(|r| decode_run(&r)).transpose()
}

/// Mark a run REVERSED — the guard enforces the single lifecycle edge and
/// the row_version CAS (stale in-memory rows fail here). `journal_id` is
/// NULL exactly when the run posted no journal (an all-zero schedule).
pub async fn mark_run_reversed(
    tx: &DatabaseTransaction,
    r: &RevaluationRun,
    journal_id: Option<&Uuid>,
    command_id: &Uuid,
) -> Result<(), FxError> {
    let res = tx
        .execute(ru::stmt(
            "UPDATE fx_revaluation_runs SET status = 'REVERSED', \
             reversal_journal_id = $3::uuid, reversed_at = NOW(), \
             reversed_command_id = $4::uuid, \
             row_version = row_version + 1 \
             WHERE revaluation_id = $1::uuid AND row_version = $2::bigint",
            vec![
                r.revaluation_id.to_string().into(),
                r.row_version.to_string().into(),
                journal_id.map(|j| j.to_string()).into(),
                command_id.to_string().into(),
            ],
        ))
        .await
        .map_err(FxError::storage)?;
    if res.rows_affected() == 0 {
        return Err(FxError::version_conflict(
            "fx_revaluation_runs",
            r.revaluation_id,
        ));
    }
    Ok(())
}

const LINE_COLUMNS: &str = "line_id::text, revaluation_id::text, entity_id::text, \
    side, open_item_id::text, currency, transaction_open::text, \
    prior_carry::text, revalued_carry::text, adjustment::text, \
    rate_version_id::text, rate_id::text, created_command_id::text, created_at";

fn decode_line(r: &sea_orm::QueryResult) -> Result<RevaluationLine, FxError> {
    Ok(RevaluationLine {
        line_id: ru::req_uuid(r, "line_id")?,
        revaluation_id: ru::req_uuid(r, "revaluation_id")?,
        entity_id: ru::req_uuid(r, "entity_id")?,
        side: ru::req_str(r, "side")?,
        open_item_id: ru::req_uuid(r, "open_item_id")?,
        currency: ru::req_str(r, "currency")?,
        transaction_open: ru::req_dec(r, "transaction_open")?,
        prior_carry: ru::req_dec(r, "prior_carry")?,
        revalued_carry: ru::req_dec(r, "revalued_carry")?,
        adjustment: ru::req_dec(r, "adjustment")?,
        rate_version_id: ru::req_uuid(r, "rate_version_id")?,
        rate_id: ru::req_uuid(r, "rate_id")?,
        created_command_id: ru::req_uuid(r, "created_command_id")?,
        created_at: ru::ts(r, "created_at"),
    })
}

/// Insert one schedule line.
pub async fn insert_line(tx: &DatabaseTransaction, l: &RevaluationLine) -> Result<(), FxError> {
    tx.execute(ru::stmt(
        "INSERT INTO fx_revaluation_lines \
         (line_id, revaluation_id, entity_id, side, open_item_id, currency, \
          transaction_open, prior_carry, revalued_carry, adjustment, \
          rate_version_id, rate_id, created_command_id) \
         VALUES ($1::uuid,$2::uuid,$3::uuid,$4,$5::uuid,$6,$7::numeric, \
          $8::numeric,$9::numeric,$10::numeric,$11::uuid,$12::uuid,$13::uuid)",
        vec![
            l.line_id.to_string().into(),
            l.revaluation_id.to_string().into(),
            l.entity_id.to_string().into(),
            l.side.clone().into(),
            l.open_item_id.to_string().into(),
            l.currency.clone().into(),
            ru::money(&l.transaction_open),
            ru::money(&l.prior_carry),
            ru::money(&l.revalued_carry),
            ru::money(&l.adjustment),
            l.rate_version_id.to_string().into(),
            l.rate_id.to_string().into(),
            l.created_command_id.to_string().into(),
        ],
    ))
    .await
    .map_err(FxError::storage)?;
    Ok(())
}

/// All lines of a run (insert order).
pub async fn list_run_lines(
    tx: &DatabaseTransaction,
    revaluation_id: &Uuid,
) -> Result<Vec<RevaluationLine>, FxError> {
    let rows = tx
        .query_all(ru::stmt(
            &format!(
                "SELECT {LINE_COLUMNS} FROM fx_revaluation_lines \
                 WHERE revaluation_id = $1::uuid ORDER BY open_item_id"
            ),
            vec![revaluation_id.to_string().into()],
        ))
        .await
        .map_err(FxError::storage)?;
    rows.iter().map(decode_line).collect()
}

// ---------------------------------------------------------------------------
// shared lookups (read-only sibling-table access)
// ---------------------------------------------------------------------------

/// Resolve an account-role mapping by role string — same precedence as
/// `master_data::account_roles::resolve_account` (exact currency row wins,
/// else the NULL-currency default, then `priority`/`account_id`) but by
/// raw role name so the lane's FX roles resolve without a C01 enum edit.
pub async fn resolve_role_account(
    tx: &DatabaseTransaction,
    book_id: &Uuid,
    account_role: &str,
    currency: Option<&str>,
) -> Result<Option<Uuid>, FxError> {
    let row = tx
        .query_one(ru::stmt(
            "SELECT account_id::text AS v FROM account_role_mappings \
             WHERE book_id = $1::uuid AND account_role = $2 \
               AND (currency = $3 OR currency IS NULL) \
             ORDER BY (currency IS NULL), priority, account_id \
             LIMIT 1",
            vec![
                book_id.to_string().into(),
                account_role.into(),
                currency.map(|c| c.to_uppercase()).into(),
            ],
        ))
        .await
        .map_err(FxError::storage)?;
    match row {
        Some(r) => ru::opt_uuid(&r, "v"),
        None => Ok(None),
    }
}

/// `account_number` for an account id.
pub async fn account_number_of(
    tx: &DatabaseTransaction,
    account_id: &Uuid,
) -> Result<Option<String>, FxError> {
    let row = tx
        .query_one(ru::stmt(
            "SELECT account_number FROM chart_of_accounts WHERE id = $1::uuid",
            vec![account_id.to_string().into()],
        ))
        .await
        .map_err(FxError::storage)?;
    match row {
        Some(r) => Ok(ru::opt_str(&r, "account_number")?),
        None => Ok(None),
    }
}

/// Account id for an `account_number`.
pub async fn account_id_of(
    tx: &DatabaseTransaction,
    account_number: &str,
) -> Result<Option<Uuid>, FxError> {
    let row = tx
        .query_one(ru::stmt(
            "SELECT id::text AS v FROM chart_of_accounts \
             WHERE account_number = $1",
            vec![account_number.into()],
        ))
        .await
        .map_err(FxError::storage)?;
    match row {
        Some(r) => ru::opt_uuid(&r, "v"),
        None => Ok(None),
    }
}

/// The funding account must exist as a posting account.
pub async fn funding_account_exists(
    tx: &DatabaseTransaction,
    account_id: &Uuid,
) -> Result<bool, FxError> {
    let row = tx
        .query_one(ru::stmt(
            "SELECT 1 AS v FROM chart_of_accounts \
             WHERE id = $1::uuid AND is_active",
            vec![account_id.to_string().into()],
        ))
        .await
        .map_err(FxError::storage)?;
    Ok(row.is_some())
}

/// Non-functional open AR items with residual — the AR revaluation scan
/// (ordered for a deterministic schedule).
pub async fn list_ar_items_for_reval(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    book_id: &Uuid,
    functional: &str,
) -> Result<Vec<(Uuid, String, Decimal)>, FxError> {
    let rows = tx
        .query_all(ru::stmt(
            "SELECT open_item_id::text AS i, currency, open_amount::text AS a \
             FROM ar_open_items \
             WHERE entity_id = $1::uuid AND book_id = $2::uuid \
               AND lifecycle = 'OPEN' AND open_amount > 0 \
               AND currency <> $3 \
             ORDER BY open_item_id",
            vec![
                entity_id.to_string().into(),
                book_id.to_string().into(),
                functional.into(),
            ],
        ))
        .await
        .map_err(FxError::storage)?;
    rows.iter()
        .map(|r| {
            Ok((
                ru::req_uuid(r, "i")?,
                ru::req_str(r, "currency")?,
                ru::req_dec(r, "a")?,
            ))
        })
        .collect()
}

/// Mirror scan for AP.
pub async fn list_ap_items_for_reval(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    book_id: &Uuid,
    functional: &str,
) -> Result<Vec<(Uuid, String, Decimal)>, FxError> {
    let rows = tx
        .query_all(ru::stmt(
            "SELECT open_item_id::text AS i, currency, open_amount::text AS a \
             FROM ap_open_items \
             WHERE entity_id = $1::uuid AND book_id = $2::uuid \
               AND lifecycle = 'OPEN' AND open_amount > 0 \
               AND currency <> $3 \
             ORDER BY open_item_id",
            vec![
                entity_id.to_string().into(),
                book_id.to_string().into(),
                functional.into(),
            ],
        ))
        .await
        .map_err(FxError::storage)?;
    rows.iter()
        .map(|r| {
            Ok((
                ru::req_uuid(r, "i")?,
                ru::req_str(r, "currency")?,
                ru::req_dec(r, "a")?,
            ))
        })
        .collect()
}
