//! Internal row helpers — SQL statement builder, string/UUID/date/
//! timestamptz extraction. Not part of the public surface.

use chrono::{DateTime, NaiveDate, Utc};
use sea_orm::{DbBackend, QueryResult, Statement};
use uuid::Uuid;

use super::error::ExtensionError;

pub fn stmt(sql: &str, params: Vec<sea_orm::Value>) -> Statement {
    Statement::from_sql_and_values(DbBackend::Postgres, sql, params)
}

pub fn opt_str(row: &QueryResult, col: &str) -> Result<Option<String>, ExtensionError> {
    row.try_get::<Option<String>>("", col)
        .map_err(ExtensionError::storage)
}

pub fn req_str(row: &QueryResult, col: &str) -> Result<String, ExtensionError> {
    row.try_get::<Option<String>>("", col)
        .map_err(ExtensionError::storage)?
        .ok_or_else(|| ExtensionError::dependency(format!("{col}_missing")))
}

/// Decode a nullable string column into `Option<T>` via a
/// `&str -> Option<T>` vocabulary parser — `None` input stays `None`,
/// an unparseable stored value is a dependency error.
pub fn opt_enum<T>(
    s: Option<String>,
    parse: impl Fn(&str) -> Option<T>,
    what: &str,
) -> Result<Option<T>, ExtensionError> {
    match s {
        Some(v) => parse(&v)
            .map(Some)
            .ok_or_else(|| ExtensionError::dependency(format!("{what}_decode"))),
        None => Ok(None),
    }
}

#[allow(dead_code)]
pub fn opt_uuid(s: Option<String>, what: &str) -> Result<Option<Uuid>, ExtensionError> {
    s.as_deref()
        .map(|v| {
            Uuid::parse_str(v).map_err(|_| ExtensionError::dependency(format!("{what}_decode")))
        })
        .transpose()
}

pub fn req_uuid(s: Option<String>, what: &str) -> Result<Uuid, ExtensionError> {
    s.as_deref()
        .ok_or_else(|| ExtensionError::dependency(format!("{what}_missing")))?
        .parse()
        .map_err(|_| ExtensionError::dependency(format!("{what}_decode")))
}

pub fn opt_json(s: Option<String>) -> Option<serde_json::Value> {
    s.and_then(|v| serde_json::from_str(&v).ok())
}

pub fn opt_i32(row: &QueryResult, col: &str) -> Result<Option<i32>, ExtensionError> {
    row.try_get::<Option<i32>>("", col)
        .map_err(ExtensionError::storage)
}

pub fn opt_i64(row: &QueryResult, col: &str) -> Result<Option<i64>, ExtensionError> {
    row.try_get::<Option<i64>>("", col)
        .map_err(ExtensionError::storage)
}

#[allow(dead_code)]
pub fn opt_bool(row: &QueryResult, col: &str) -> Result<Option<bool>, ExtensionError> {
    row.try_get::<Option<bool>>("", col)
        .map_err(ExtensionError::storage)
}

pub fn opt_date(row: &QueryResult, col: &str) -> Result<Option<NaiveDate>, ExtensionError> {
    row.try_get::<Option<NaiveDate>>("", col)
        .map_err(ExtensionError::storage)
}

pub fn req_date(row: &QueryResult, col: &str) -> Result<NaiveDate, ExtensionError> {
    opt_date(row, col)?.ok_or_else(|| ExtensionError::dependency(format!("{col}_missing")))
}

pub fn opt_ts(row: &QueryResult, col: &str) -> Result<Option<DateTime<Utc>>, ExtensionError> {
    row.try_get::<Option<DateTime<Utc>>>("", col)
        .map_err(ExtensionError::storage)
}

/// `timestamptz` bind value — rendered ISO, cast `::timestamptz` in SQL.
#[allow(dead_code)]
pub fn ts_param(v: Option<DateTime<Utc>>) -> sea_orm::Value {
    match v {
        Some(t) => t.to_rfc3339().into(),
        None => sea_orm::Value::String(None),
    }
}

pub fn json_bound(v: &serde_json::Value, what: &str) -> Result<String, ExtensionError> {
    let s = v.to_string();
    if s.len() > 64 * 1024 {
        return Err(ExtensionError::forbidden(format!("{what}_oversize")));
    }
    Ok(s)
}

/// Bound a `varchar(n)` input — refuses empty/oversize tokens.
#[allow(dead_code)]
pub fn token(s: &str, what: &str, max: usize) -> Result<String, ExtensionError> {
    let t = s.trim();
    if t.is_empty() || t.len() > max {
        return Err(ExtensionError::forbidden(format!("{what}_bounds")));
    }
    Ok(t.to_string())
}
