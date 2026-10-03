//! Internal row helpers — statement builder + typed column extraction.
//! Mirrors the sibling lanes' `rowutil` convention (`::text` casts on
//! every non-text column, `try_get::<String>` back, parse locally).

use sea_orm::{DbBackend, QueryResult, Statement};
use uuid::Uuid;

use super::error::ExpenseError;

pub fn stmt(sql: &str, params: Vec<sea_orm::Value>) -> Statement {
    Statement::from_sql_and_values(DbBackend::Postgres, sql, params)
}

pub fn opt_str(row: &QueryResult, col: &str) -> Result<Option<String>, ExpenseError> {
    row.try_get::<Option<String>>("", col)
        .map_err(ExpenseError::storage)
}

pub fn req_str(row: &QueryResult, col: &str) -> Result<String, ExpenseError> {
    opt_str(row, col)?.ok_or_else(|| ExpenseError::dependency(format!("{col}_missing")))
}

pub fn req_uuid(row: &QueryResult, col: &str) -> Result<Uuid, ExpenseError> {
    req_str(row, col)?
        .parse()
        .map_err(|_| ExpenseError::dependency(format!("{col}_decode")))
}

pub fn opt_uuid(row: &QueryResult, col: &str) -> Result<Option<Uuid>, ExpenseError> {
    opt_str(row, col)?
        .as_deref()
        .map(|v| Uuid::parse_str(v).map_err(|_| ExpenseError::dependency(format!("{col}_decode"))))
        .transpose()
}

pub fn opt_i64(row: &QueryResult, col: &str) -> Result<Option<i64>, ExpenseError> {
    opt_str(row, col)?
        .map(|v| {
            v.parse()
                .map_err(|_| ExpenseError::dependency(format!("{col}_decode")))
        })
        .transpose()
}

pub fn opt_json(row: &QueryResult, col: &str) -> Result<Option<serde_json::Value>, ExpenseError> {
    Ok(opt_str(row, col)?.and_then(|v| serde_json::from_str(&v).ok()))
}

pub fn opt_date(
    row: &QueryResult,
    col: &str,
) -> Result<Option<crate::finance::context::AccountingDate>, ExpenseError> {
    opt_str(row, col)?
        .map(|v| crate::finance::context::AccountingDate::parse(&v).map_err(ExpenseError::from))
        .transpose()
}

pub fn ts(row: &QueryResult, col: &str) -> Option<chrono::DateTime<chrono::Utc>> {
    row.try_get::<Option<chrono::DateTime<chrono::Utc>>>("", col)
        .ok()
        .flatten()
}
