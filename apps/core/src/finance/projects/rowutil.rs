//! Internal row helpers — statement builder + typed column extraction.
//! Mirrors the sibling lanes' `rowutil` convention (`::text` casts on
//! every non-text column, `try_get::<String>` back, parse locally).

use sea_orm::{DbBackend, QueryResult, Statement};
use uuid::Uuid;

use super::error::ProjectsError;

pub fn stmt(sql: &str, params: Vec<sea_orm::Value>) -> Statement {
    Statement::from_sql_and_values(DbBackend::Postgres, sql, params)
}

pub fn opt_str(row: &QueryResult, col: &str) -> Result<Option<String>, ProjectsError> {
    row.try_get::<Option<String>>("", col)
        .map_err(ProjectsError::storage)
}

pub fn req_str(row: &QueryResult, col: &str) -> Result<String, ProjectsError> {
    opt_str(row, col)?.ok_or_else(|| ProjectsError::dependency(format!("{col}_missing")))
}

pub fn req_uuid(row: &QueryResult, col: &str) -> Result<Uuid, ProjectsError> {
    req_str(row, col)?
        .parse()
        .map_err(|_| ProjectsError::dependency(format!("{col}_decode")))
}

pub fn opt_uuid(row: &QueryResult, col: &str) -> Result<Option<Uuid>, ProjectsError> {
    opt_str(row, col)?
        .as_deref()
        .map(|v| Uuid::parse_str(v).map_err(|_| ProjectsError::dependency(format!("{col}_decode"))))
        .transpose()
}

pub fn opt_i64(row: &QueryResult, col: &str) -> Result<Option<i64>, ProjectsError> {
    opt_str(row, col)?
        .map(|v| {
            v.parse()
                .map_err(|_| ProjectsError::dependency(format!("{col}_decode")))
        })
        .transpose()
}

pub fn opt_json(row: &QueryResult, col: &str) -> Result<Option<serde_json::Value>, ProjectsError> {
    Ok(opt_str(row, col)?.and_then(|v| serde_json::from_str(&v).ok()))
}

pub fn ts(row: &QueryResult, col: &str) -> Option<chrono::DateTime<chrono::Utc>> {
    row.try_get::<Option<chrono::DateTime<chrono::Utc>>>("", col)
        .ok()
        .flatten()
}
