//! Minimal row-decode helpers for the matching subtree — the parent's
//! `rowutil` stays private to it, so this lane carries the same
//! conventions locally (required/optional column extraction, money
//! `NUMERIC` decode through text, uuid/timestamp/text casts on every
//! bind and decode).

use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use sea_orm::DbBackend;
use sea_orm::{sea_query::Value, Statement};
use uuid::Uuid;

use super::super::error::ProcurementError;

/// Build a positional-parameter statement ($1..$n).
pub fn stmt(sql: &str, values: Vec<Value>) -> Statement {
    Statement::from_sql_and_values(DbBackend::Postgres, sql, values)
}

pub fn req_str(row: &sea_orm::QueryResult, col: &str) -> Result<String, ProcurementError> {
    row.try_get::<Option<String>>("", col)
        .map_err(|e| ProcurementError::dependency(format!("{col}:{e}")))?
        .ok_or_else(|| ProcurementError::dependency(format!("{col}:null")))
}

pub fn opt_str(row: &sea_orm::QueryResult, col: &str) -> Result<Option<String>, ProcurementError> {
    row.try_get::<Option<String>>("", col)
        .map_err(|e| ProcurementError::dependency(format!("{col}:{e}")))
}

pub fn req_uuid(row: &sea_orm::QueryResult, col: &str) -> Result<Uuid, ProcurementError> {
    req_str(row, col)?
        .parse()
        .map_err(|_| ProcurementError::dependency(format!("{col}:uuid_decode")))
}

pub fn opt_uuid(row: &sea_orm::QueryResult, col: &str) -> Result<Option<Uuid>, ProcurementError> {
    match opt_str(row, col)? {
        Some(s) => s
            .parse()
            .map(Some)
            .map_err(|_| ProcurementError::dependency(format!("{col}:uuid_decode"))),
        None => Ok(None),
    }
}

pub fn req_i32(row: &sea_orm::QueryResult, col: &str) -> Result<i32, ProcurementError> {
    req_str(row, col)?
        .parse()
        .map_err(|_| ProcurementError::dependency(format!("{col}:i32_decode")))
}

pub fn req_i64(row: &sea_orm::QueryResult, col: &str) -> Result<i64, ProcurementError> {
    req_str(row, col)?
        .parse()
        .map_err(|_| ProcurementError::dependency(format!("{col}:i64_decode")))
}

/// `NUMERIC` columns come back through `::text` and parse exact.
pub fn req_dec(row: &sea_orm::QueryResult, col: &str) -> Result<Decimal, ProcurementError> {
    req_str(row, col)?
        .parse()
        .map_err(|_| ProcurementError::dependency(format!("{col}:dec_decode")))
}

#[allow(dead_code)]
pub fn opt_dec(row: &sea_orm::QueryResult, col: &str) -> Result<Option<Decimal>, ProcurementError> {
    match opt_str(row, col)? {
        Some(s) => s
            .parse()
            .map(Some)
            .map_err(|_| ProcurementError::dependency(format!("{col}:dec_decode"))),
        None => Ok(None),
    }
}

pub fn opt_json(
    row: &sea_orm::QueryResult,
    col: &str,
) -> Result<Option<serde_json::Value>, ProcurementError> {
    match opt_str(row, col)? {
        Some(s) => serde_json::from_str(&s)
            .map(Some)
            .map_err(|_| ProcurementError::dependency(format!("{col}:json_decode"))),
        None => Ok(None),
    }
}

/// `TIMESTAMPTZ` columns decode natively (no `::text` cast — Postgres
/// text output is not RFC3339).
pub fn opt_ts(
    row: &sea_orm::QueryResult,
    col: &str,
) -> Result<Option<DateTime<Utc>>, ProcurementError> {
    row.try_get::<Option<DateTime<Utc>>>("", col)
        .map_err(|_| ProcurementError::dependency(format!("{col}:ts_decode")))
}

/// `DATE` columns decode through `::text`.
pub fn req_date(
    row: &sea_orm::QueryResult,
    col: &str,
) -> Result<crate::finance::context::AccountingDate, ProcurementError> {
    crate::finance::context::AccountingDate::parse(&req_str(row, col)?)
        .map_err(|_| ProcurementError::dependency(format!("{col}:date_decode")))
}
