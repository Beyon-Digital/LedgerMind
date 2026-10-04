//! Internal row helpers — statement builder + typed column extraction.
//! Mirrors the sibling lanes' `rowutil` convention (`::text` casts on
//! every non-text column, `try_get::<String>` back, parse locally).

use rust_decimal::Decimal;
use sea_orm::{DbBackend, QueryResult, Statement};
use uuid::Uuid;

use super::error::ConsError;

pub fn stmt(sql: &str, params: Vec<sea_orm::Value>) -> Statement {
    Statement::from_sql_and_values(DbBackend::Postgres, sql, params)
}

/// `NUMERIC`/`DECIMAL` bind — 4dp scale contract, rendered as text.
pub fn money(d: &Decimal) -> sea_orm::Value {
    crate::render::format_money(d).into()
}

pub fn opt_str(row: &QueryResult, col: &str) -> Result<Option<String>, ConsError> {
    row.try_get::<Option<String>>("", col)
        .map_err(ConsError::storage)
}

pub fn req_str(row: &QueryResult, col: &str) -> Result<String, ConsError> {
    opt_str(row, col)?.ok_or_else(|| ConsError::dependency(format!("{col}_missing")))
}

pub fn req_uuid(row: &QueryResult, col: &str) -> Result<Uuid, ConsError> {
    req_str(row, col)?
        .parse()
        .map_err(|_| ConsError::dependency(format!("{col}_decode")))
}

pub fn opt_uuid(row: &QueryResult, col: &str) -> Result<Option<Uuid>, ConsError> {
    opt_str(row, col)?
        .as_deref()
        .map(|v| Uuid::parse_str(v).map_err(|_| ConsError::dependency(format!("{col}_decode"))))
        .transpose()
}

pub fn req_dec(row: &QueryResult, col: &str) -> Result<Decimal, ConsError> {
    req_str(row, col)?
        .parse()
        .map_err(|_| ConsError::dependency(format!("{col}_decode")))
}

pub fn opt_dec(row: &QueryResult, col: &str) -> Result<Option<Decimal>, ConsError> {
    opt_str(row, col)?
        .as_deref()
        .map(|v| {
            v.parse::<Decimal>()
                .map_err(|_| ConsError::dependency(format!("{col}_decode")))
        })
        .transpose()
}

pub fn opt_i64(row: &QueryResult, col: &str) -> Result<Option<i64>, ConsError> {
    opt_str(row, col)?
        .map(|v| {
            v.parse()
                .map_err(|_| ConsError::dependency(format!("{col}_decode")))
        })
        .transpose()
}

pub fn opt_i32(row: &QueryResult, col: &str) -> Result<Option<i32>, ConsError> {
    opt_str(row, col)?
        .map(|v| {
            v.parse()
                .map_err(|_| ConsError::dependency(format!("{col}_decode")))
        })
        .transpose()
}

pub fn opt_bool(row: &QueryResult, col: &str) -> Result<Option<bool>, ConsError> {
    match opt_str(row, col)?.as_deref() {
        Some("t") | Some("true") => Ok(Some(true)),
        Some("f") | Some("false") => Ok(Some(false)),
        Some(_) => Err(ConsError::dependency(format!("{col}_decode"))),
        None => Ok(None),
    }
}

pub fn opt_date(
    row: &QueryResult,
    col: &str,
) -> Result<Option<crate::finance::context::AccountingDate>, ConsError> {
    opt_str(row, col)?
        .as_deref()
        .map(|v| {
            crate::finance::context::AccountingDate::parse(v)
                .map_err(|_| ConsError::dependency(format!("{col}_decode")))
        })
        .transpose()
}

pub fn req_date(
    row: &QueryResult,
    col: &str,
) -> Result<crate::finance::context::AccountingDate, ConsError> {
    opt_date(row, col)?.ok_or_else(|| ConsError::dependency(format!("{col}_missing")))
}
