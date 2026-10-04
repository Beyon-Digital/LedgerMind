//! Internal row helpers — SQL statement builder, UUID/timestamptz
//! extraction. Not part of the public surface (mirrors the sibling
//! lanes' `rowutil`).

use sea_orm::{DbBackend, QueryResult, Statement};
use uuid::Uuid;

use super::error::EnterpriseError;

pub fn stmt(sql: &str, params: Vec<sea_orm::Value>) -> Statement {
    Statement::from_sql_and_values(DbBackend::Postgres, sql, params)
}

pub fn opt_str(row: &QueryResult, col: &str) -> Result<Option<String>, EnterpriseError> {
    row.try_get::<Option<String>>("", col)
        .map_err(EnterpriseError::storage)
}

pub fn req_str(row: &QueryResult, col: &str) -> Result<String, EnterpriseError> {
    opt_str(row, col)?.ok_or_else(|| EnterpriseError::dependency(format!("{col}_missing")))
}

pub fn opt_i64(row: &QueryResult, col: &str) -> Result<i64, EnterpriseError> {
    row.try_get::<Option<i64>>("", col)
        .map_err(EnterpriseError::storage)?
        .ok_or_else(|| EnterpriseError::dependency(format!("{col}_missing")))
}

pub fn opt_i32(row: &QueryResult, col: &str) -> Result<i32, EnterpriseError> {
    row.try_get::<Option<i32>>("", col)
        .map_err(EnterpriseError::storage)?
        .ok_or_else(|| EnterpriseError::dependency(format!("{col}_missing")))
}

pub fn opt_bool(row: &QueryResult, col: &str) -> Result<bool, EnterpriseError> {
    row.try_get::<Option<bool>>("", col)
        .map_err(EnterpriseError::storage)?
        .ok_or_else(|| EnterpriseError::dependency(format!("{col}_missing")))
}

pub fn opt_uuid(s: Option<String>, what: &str) -> Result<Option<Uuid>, EnterpriseError> {
    s.as_deref()
        .map(|v| {
            Uuid::parse_str(v).map_err(|_| EnterpriseError::dependency(format!("{what}_decode")))
        })
        .transpose()
}

pub fn req_uuid(s: Option<String>, what: &str) -> Result<Uuid, EnterpriseError> {
    s.as_deref()
        .ok_or_else(|| EnterpriseError::dependency(format!("{what}_missing")))?
        .parse()
        .map_err(|_| EnterpriseError::dependency(format!("{what}_decode")))
}

#[allow(dead_code)]
pub fn opt_json(s: Option<String>) -> Option<serde_json::Value> {
    s.and_then(|v| serde_json::from_str(&v).ok())
}

pub fn req_json(s: Option<String>, what: &str) -> Result<serde_json::Value, EnterpriseError> {
    serde_json::from_str(s.as_deref().unwrap_or("{}"))
        .map_err(|_| EnterpriseError::dependency(format!("{what}_decode")))
}

pub fn ts(row: &QueryResult, col: &str) -> Option<chrono::DateTime<chrono::Utc>> {
    row.try_get::<Option<chrono::DateTime<chrono::Utc>>>("", col)
        .ok()
        .flatten()
}
