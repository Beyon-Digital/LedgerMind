//! Internal row helpers: statement builder and typed column extraction.
//! Mirrors the sibling lanes' `rowutil` convention (`::text` casts on every
//! non-text column, `try_get::<String>` back, parse locally).

use rust_decimal::Decimal;
use sea_orm::{DbBackend, QueryResult, Statement};
use uuid::Uuid;

use super::error::SalesError;

pub fn stmt(sql: &str, params: Vec<sea_orm::Value>) -> Statement {
    Statement::from_sql_and_values(DbBackend::Postgres, sql, params)
}

pub fn opt_str(row: &QueryResult, col: &str) -> Result<Option<String>, SalesError> {
    row.try_get::<Option<String>>("", col)
        .map_err(SalesError::storage)
}

pub fn req_str(row: &QueryResult, col: &str) -> Result<String, SalesError> {
    opt_str(row, col)?.ok_or_else(|| SalesError::dependency(format!("{col}_missing")))
}

pub fn req_uuid(row: &QueryResult, col: &str) -> Result<Uuid, SalesError> {
    req_str(row, col)?
        .parse()
        .map_err(|_| SalesError::dependency(format!("{col}_decode")))
}

pub fn opt_uuid(row: &QueryResult, col: &str) -> Result<Option<Uuid>, SalesError> {
    opt_str(row, col)?
        .as_deref()
        .map(|v| Uuid::parse_str(v).map_err(|_| SalesError::dependency(format!("{col}_decode"))))
        .transpose()
}

pub fn req_i64(row: &QueryResult, col: &str) -> Result<i64, SalesError> {
    req_str(row, col)?
        .parse()
        .map_err(|_| SalesError::dependency(format!("{col}_decode")))
}

pub fn req_dec(row: &QueryResult, col: &str) -> Result<Decimal, SalesError> {
    req_str(row, col)?
        .parse()
        .map_err(|_| SalesError::dependency(format!("{col}_decode")))
}

pub fn opt_dec(row: &QueryResult, col: &str) -> Result<Option<Decimal>, SalesError> {
    opt_str(row, col)?
        .map(|v| {
            v.parse()
                .map_err(|_| SalesError::dependency(format!("{col}_decode")))
        })
        .transpose()
}

pub fn ts(row: &QueryResult, col: &str) -> Option<chrono::DateTime<chrono::Utc>> {
    row.try_get::<Option<chrono::DateTime<chrono::Utc>>>("", col)
        .ok()
        .flatten()
}
