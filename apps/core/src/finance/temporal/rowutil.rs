//! Internal row helpers — statement builder + typed column extraction.
//! Mirrors the sibling lanes' `rowutil` convention (`::text` casts on
//! every non-text column, `try_get::<String>` back, parse locally).

use sea_orm::{DbBackend, QueryResult, Statement};
use uuid::Uuid;

use super::error::TemporalError;

pub fn stmt(sql: &str, params: Vec<sea_orm::Value>) -> Statement {
    Statement::from_sql_and_values(DbBackend::Postgres, sql, params)
}

pub fn opt_str(row: &QueryResult, col: &str) -> Result<Option<String>, TemporalError> {
    row.try_get::<Option<String>>("", col)
        .map_err(TemporalError::storage)
}

pub fn req_str(row: &QueryResult, col: &str) -> Result<String, TemporalError> {
    opt_str(row, col)?.ok_or_else(|| TemporalError::dependency(format!("{col}_missing")))
}

pub fn req_uuid(row: &QueryResult, col: &str) -> Result<Uuid, TemporalError> {
    req_str(row, col)?
        .parse()
        .map_err(|_| TemporalError::dependency(format!("{col}_decode")))
}

pub fn opt_uuid(row: &QueryResult, col: &str) -> Result<Option<Uuid>, TemporalError> {
    opt_str(row, col)?
        .as_deref()
        .map(|v| Uuid::parse_str(v).map_err(|_| TemporalError::dependency(format!("{col}_decode"))))
        .transpose()
}
