//! Internal row helpers — statement builder + typed column extraction.
//! Mirrors the sibling lanes' `rowutil` convention (`::text` casts on
//! every non-text column, `try_get::<String>` back, parse locally).

use rust_decimal::Decimal;
use sea_orm::{DbBackend, QueryResult, Statement};
use uuid::Uuid;

use super::error::IcError;

pub fn stmt(sql: &str, params: Vec<sea_orm::Value>) -> Statement {
    Statement::from_sql_and_values(DbBackend::Postgres, sql, params)
}

/// `NUMERIC`/`DECIMAL` bind — 4dp scale contract, rendered as text.
pub fn money(d: &Decimal) -> sea_orm::Value {
    crate::render::format_money(d).into()
}

pub fn opt_str(row: &QueryResult, col: &str) -> Result<Option<String>, IcError> {
    row.try_get::<Option<String>>("", col)
        .map_err(IcError::storage)
}

pub fn req_str(row: &QueryResult, col: &str) -> Result<String, IcError> {
    opt_str(row, col)?.ok_or_else(|| IcError::dependency(format!("{col}_missing")))
}

pub fn req_uuid(row: &QueryResult, col: &str) -> Result<Uuid, IcError> {
    req_str(row, col)?
        .parse()
        .map_err(|_| IcError::dependency(format!("{col}_decode")))
}

pub fn opt_uuid(row: &QueryResult, col: &str) -> Result<Option<Uuid>, IcError> {
    opt_str(row, col)?
        .as_deref()
        .map(|v| Uuid::parse_str(v).map_err(|_| IcError::dependency(format!("{col}_decode"))))
        .transpose()
}

pub fn req_dec(row: &QueryResult, col: &str) -> Result<Decimal, IcError> {
    req_str(row, col)?
        .parse()
        .map_err(|_| IcError::dependency(format!("{col}_decode")))
}

pub fn opt_i64(row: &QueryResult, col: &str) -> Result<Option<i64>, IcError> {
    opt_str(row, col)?
        .map(|v| {
            v.parse()
                .map_err(|_| IcError::dependency(format!("{col}_decode")))
        })
        .transpose()
}

pub fn opt_date(
    row: &QueryResult,
    col: &str,
) -> Result<Option<crate::finance::context::AccountingDate>, IcError> {
    opt_str(row, col)?
        .as_deref()
        .map(|v| {
            crate::finance::context::AccountingDate::parse(v)
                .map_err(|_| IcError::dependency(format!("{col}_decode")))
        })
        .transpose()
}

pub fn req_date(
    row: &QueryResult,
    col: &str,
) -> Result<crate::finance::context::AccountingDate, IcError> {
    opt_date(row, col)?.ok_or_else(|| IcError::dependency(format!("{col}_missing")))
}

pub fn opt_json(row: &QueryResult, col: &str) -> Result<Option<serde_json::Value>, IcError> {
    match opt_str(row, col)? {
        Some(s) => serde_json::from_str(&s)
            .map(Some)
            .map_err(|e| IcError::dependency(format!("{col}_json:{e}"))),
        None => Ok(None),
    }
}

pub fn ts(row: &QueryResult, col: &str) -> Option<chrono::DateTime<chrono::Utc>> {
    row.try_get::<Option<chrono::DateTime<chrono::Utc>>>("", col)
        .ok()
        .flatten()
}
