//! Internal row helpers — statement builder + typed column extraction.
//! Mirrors the sibling lanes' `rowutil` convention (`::text` casts on
//! every non-text column, `try_get::<String>` back, parse locally).

use sea_orm::{DbBackend, QueryResult, Statement};
use uuid::Uuid;

use super::error::CloseError;

/// Parameterized statement (Postgres backend).
pub fn stmt(sql: &str, params: Vec<sea_orm::Value>) -> Statement {
    Statement::from_sql_and_values(DbBackend::Postgres, sql, params)
}

/// JSONB bind — canonical serialized bytes.
pub fn json(v: &serde_json::Value) -> sea_orm::Value {
    v.to_string().into()
}

/// Optional text column.
pub fn opt_str(row: &QueryResult, col: &str) -> Result<Option<String>, CloseError> {
    row.try_get::<Option<String>>("", col)
        .map_err(|e| CloseError::storage(format!("try_get:{e:?}")))
}

/// Required text column.
pub fn req_str(row: &QueryResult, col: &str) -> Result<String, CloseError> {
    opt_str(row, col)?.ok_or_else(|| CloseError::dependency(format!("{col}_missing")))
}

/// Required uuid column (stored as `::text`).
pub fn req_uuid(row: &QueryResult, col: &str) -> Result<Uuid, CloseError> {
    req_str(row, col)?
        .parse()
        .map_err(|_| CloseError::dependency(format!("{col}_decode")))
}

/// Optional uuid column.
pub fn opt_uuid(row: &QueryResult, col: &str) -> Result<Option<Uuid>, CloseError> {
    opt_str(row, col)?
        .as_deref()
        .map(|v| {
            Uuid::parse_str(v).map_err(|_| CloseError::dependency(format!("{col}_decode")))
        })
        .transpose()
}

/// Optional i64 column.
pub fn opt_i64(row: &QueryResult, col: &str) -> Result<Option<i64>, CloseError> {
    opt_str(row, col)?
        .map(|v| {
            v.parse()
                .map_err(|_| CloseError::dependency(format!("{col}_decode")))
        })
        .transpose()
}

/// Required i64 column.
pub fn req_i64(row: &QueryResult, col: &str) -> Result<i64, CloseError> {
    opt_i64(row, col)?.ok_or_else(|| CloseError::dependency(format!("{col}_missing")))
}

/// Required i32 column.
pub fn req_i32(row: &QueryResult, col: &str) -> Result<i32, CloseError> {
    opt_i64(row, col)?
        .map(|v| i32::try_from(v).map_err(|_| CloseError::dependency(format!("{col}_decode"))))
        .transpose()?
        .ok_or_else(|| CloseError::dependency(format!("{col}_missing")))
}

/// Optional bool column (`::text` on a BOOLEAN renders `t`/`f`).
pub fn opt_bool(row: &QueryResult, col: &str) -> Result<Option<bool>, CloseError> {
    match opt_str(row, col)?.as_deref() {
        Some("t") | Some("true") => Ok(Some(true)),
        Some("f") | Some("false") => Ok(Some(false)),
        Some(_) => Err(CloseError::dependency(format!("{col}_decode"))),
        None => Ok(None),
    }
}

/// Required bool column.
pub fn req_bool(row: &QueryResult, col: &str) -> Result<bool, CloseError> {
    opt_bool(row, col)?.ok_or_else(|| CloseError::dependency(format!("{col}_missing")))
}

/// Optional JSONB column decoded into `serde_json::Value`.
pub fn opt_json(row: &QueryResult, col: &str) -> Result<Option<serde_json::Value>, CloseError> {
    opt_str(row, col)?
        .as_deref()
        .map(|v| {
            serde_json::from_str(v).map_err(|_| CloseError::dependency(format!("{col}_decode")))
        })
        .transpose()
}

/// Required JSONB column.
pub fn req_json(row: &QueryResult, col: &str) -> Result<serde_json::Value, CloseError> {
    opt_json(row, col)?.ok_or_else(|| CloseError::dependency(format!("{col}_missing")))
}
