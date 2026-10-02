//! Internal row helpers — SQL statement builder, UUID/timestamptz
//! extraction, truncation. Not part of the public surface.

use sea_orm::{DbBackend, QueryResult, Statement};
use uuid::Uuid;

use super::error::WorkflowError;

pub fn stmt(sql: &str, params: Vec<sea_orm::Value>) -> Statement {
    Statement::from_sql_and_values(DbBackend::Postgres, sql, params)
}

pub fn truncate(s: &str, max: usize) -> String {
    if s.len() > max {
        s[..max].to_string()
    } else {
        s.to_string()
    }
}

pub fn opt_str(row: &QueryResult, col: &str) -> Result<Option<String>, WorkflowError> {
    row.try_get::<Option<String>>("", col)
        .map_err(WorkflowError::storage)
}

pub fn req_str(row: &QueryResult, col: &str) -> Result<String, WorkflowError> {
    row.try_get::<Option<String>>("", col)
        .map_err(WorkflowError::storage)?
        .ok_or_else(|| WorkflowError::dependency(format!("{col}_missing")))
}

pub fn opt_uuid(s: Option<String>, what: &str) -> Result<Option<Uuid>, WorkflowError> {
    s.as_deref()
        .map(|v| {
            Uuid::parse_str(v).map_err(|_| WorkflowError::dependency(format!("{what}_decode")))
        })
        .transpose()
}

pub fn req_uuid(s: Option<String>, what: &str) -> Result<Uuid, WorkflowError> {
    s.as_deref()
        .ok_or_else(|| WorkflowError::dependency(format!("{what}_missing")))?
        .parse()
        .map_err(|_| WorkflowError::dependency(format!("{what}_decode")))
}

pub fn opt_json(s: Option<String>) -> Option<serde_json::Value> {
    s.and_then(|v| serde_json::from_str(&v).ok())
}

pub fn ts(row: &QueryResult, col: &str) -> Option<chrono::DateTime<chrono::Utc>> {
    row.try_get::<Option<chrono::DateTime<chrono::Utc>>>("", col)
        .ok()
        .flatten()
}
