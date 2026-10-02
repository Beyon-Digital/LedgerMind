//! Internal row helpers — SQL statement builder, UUID/timestamptz/bigint
//! extraction. Not part of the public surface; mirrors the other lanes'
//! `rowutil` convention.

use sea_orm::{DbBackend, QueryResult, Statement};
use uuid::Uuid;

use super::error::MigrationError;

pub fn stmt(sql: &str, params: Vec<sea_orm::Value>) -> Statement {
    Statement::from_sql_and_values(DbBackend::Postgres, sql, params)
}

pub fn opt_str(row: &QueryResult, col: &str) -> Result<Option<String>, MigrationError> {
    row.try_get::<Option<String>>("", col)
        .map_err(MigrationError::storage)
}

pub fn req_str(row: &QueryResult, col: &str) -> Result<String, MigrationError> {
    opt_str(row, col)?.ok_or_else(|| MigrationError::dependency(format!("{col}_missing")))
}

pub fn opt_uuid(s: Option<String>, what: &str) -> Result<Option<Uuid>, MigrationError> {
    s.as_deref()
        .map(|v| {
            Uuid::parse_str(v).map_err(|_| MigrationError::dependency(format!("{what}_decode")))
        })
        .transpose()
}

pub fn req_uuid(s: Option<String>, what: &str) -> Result<Uuid, MigrationError> {
    s.as_deref()
        .ok_or_else(|| MigrationError::dependency(format!("{what}_missing")))?
        .parse()
        .map_err(|_| MigrationError::dependency(format!("{what}_decode")))
}

/// BIGINT columns surface as `::text` in SELECTs (no i64-over-the-wire
/// surprises); parse them back.
pub fn req_i64(row: &QueryResult, col: &str) -> Result<i64, MigrationError> {
    req_str(row, col)?
        .parse()
        .map_err(|_| MigrationError::dependency(format!("{col}_decode")))
}

pub fn req_i32(row: &QueryResult, col: &str) -> Result<i32, MigrationError> {
    req_str(row, col)?
        .parse()
        .map_err(|_| MigrationError::dependency(format!("{col}_decode")))
}

pub fn opt_i64(row: &QueryResult, col: &str) -> Result<Option<i64>, MigrationError> {
    opt_str(row, col)?
        .map(|v| {
            v.parse()
                .map_err(|_| MigrationError::dependency(format!("{col}_decode")))
        })
        .transpose()
}

pub fn opt_json(s: Option<String>) -> Option<serde_json::Value> {
    s.and_then(|v| serde_json::from_str(&v).ok())
}

pub fn req_json(row: &QueryResult, col: &str) -> Result<serde_json::Value, MigrationError> {
    req_str(row, col)?
        .parse()
        .map_err(|_| MigrationError::dependency(format!("{col}_decode")))
}

pub fn ts(row: &QueryResult, col: &str) -> Option<chrono::DateTime<chrono::Utc>> {
    row.try_get::<Option<chrono::DateTime<chrono::Utc>>>("", col)
        .ok()
        .flatten()
}
