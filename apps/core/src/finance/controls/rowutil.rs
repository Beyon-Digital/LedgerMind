//! Internal row helpers — SQL statement builder, string/UUID/timestamptz
//! extraction. Not part of the public surface.

use chrono::{DateTime, Utc};
use sea_orm::{DbBackend, QueryResult, Statement};
use uuid::Uuid;

use super::error::ControlError;

pub fn stmt(sql: &str, params: Vec<sea_orm::Value>) -> Statement {
    Statement::from_sql_and_values(DbBackend::Postgres, sql, params)
}

pub fn opt_str(row: &QueryResult, col: &str) -> Result<Option<String>, ControlError> {
    row.try_get::<Option<String>>("", col)
        .map_err(ControlError::storage)
}

pub fn req_str(row: &QueryResult, col: &str) -> Result<String, ControlError> {
    row.try_get::<Option<String>>("", col)
        .map_err(ControlError::storage)?
        .ok_or_else(|| ControlError::dependency(format!("{col}_missing")))
}

pub fn opt_uuid(s: Option<String>, what: &str) -> Result<Option<Uuid>, ControlError> {
    s.as_deref()
        .map(|v| Uuid::parse_str(v).map_err(|_| ControlError::dependency(format!("{what}_decode"))))
        .transpose()
}

pub fn req_uuid(s: Option<String>, what: &str) -> Result<Uuid, ControlError> {
    s.as_deref()
        .ok_or_else(|| ControlError::dependency(format!("{what}_missing")))?
        .parse()
        .map_err(|_| ControlError::dependency(format!("{what}_decode")))
}

pub fn opt_json(s: Option<String>) -> Option<serde_json::Value> {
    s.and_then(|v| serde_json::from_str(&v).ok())
}

pub fn opt_i64(row: &QueryResult, col: &str) -> Result<Option<i64>, ControlError> {
    row.try_get::<Option<i64>>("", col)
        .map_err(ControlError::storage)
}

pub fn opt_i32(row: &QueryResult, col: &str) -> Result<Option<i32>, ControlError> {
    row.try_get::<Option<i32>>("", col)
        .map_err(ControlError::storage)
}

pub fn opt_bool(row: &QueryResult, col: &str) -> Result<Option<bool>, ControlError> {
    row.try_get::<Option<bool>>("", col)
        .map_err(ControlError::storage)
}

pub fn opt_ts(row: &QueryResult, col: &str) -> Result<Option<DateTime<Utc>>, ControlError> {
    row.try_get::<Option<DateTime<Utc>>>("", col)
        .map_err(ControlError::storage)
}

/// `timestamptz` bind value — rendered ISO, cast `::timestamptz` in SQL.
pub fn ts_param(v: Option<DateTime<Utc>>) -> sea_orm::Value {
    match v {
        Some(t) => t.to_rfc3339().into(),
        None => sea_orm::Value::String(None),
    }
}

pub fn json_bound(v: &serde_json::Value, what: &str) -> Result<String, ControlError> {
    let s = v.to_string();
    if s.len() > 64 * 1024 {
        return Err(ControlError::forbidden(format!("{what}_oversize")));
    }
    Ok(s)
}

/// Bound a `varchar(n)` input — refuses empty/oversize tokens.
pub fn token(s: &str, what: &str, max: usize) -> Result<String, ControlError> {
    let t = s.trim();
    if t.is_empty() || t.len() > max {
        return Err(ControlError::forbidden(format!("{what}_bounds")));
    }
    Ok(t.to_string())
}
