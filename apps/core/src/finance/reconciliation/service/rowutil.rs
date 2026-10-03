//! SQL row helpers — the same shape as `banking::rowutil`: a Postgres
//! statement constructor plus typed column readers over `QueryResult`.

use sea_orm::{DatabaseBackend, Statement};
use sea_orm::{QueryResult, Value};

/// Build a Postgres statement from inline SQL + positional params.
pub fn stmt(sql: &str, params: Vec<Value>) -> Statement {
    Statement::from_sql_and_values(DatabaseBackend::Postgres, sql, params)
}

/// Optional `::text` column → `Option<String>`.
pub fn opt_str(row: &QueryResult, col: &str) -> Result<Option<String>, sea_orm::DbErr> {
    row.try_get::<Option<String>>("", col)
}

/// Required `::text` column.
pub fn req_str(row: &QueryResult, col: &str) -> Result<String, sea_orm::DbErr> {
    opt_str(row, col)?.ok_or_else(|| sea_orm::DbErr::Custom(format!("null_column:{col}")))
}

/// Optional uuid text → `Option<Uuid>`.
pub fn opt_uuid(
    s: Option<String>,
    what: &str,
) -> Result<Option<uuid::Uuid>, crate::finance::reconciliation::service::error::ReconError> {
    match s {
        Some(v) => v
            .parse()
            .map(Some)
            .map_err(|_| crate::finance::reconciliation::service::error::ReconError::dependency(
                format!("decode:{what}"),
            )),
        None => Ok(None),
    }
}

/// Required uuid text.
pub fn req_uuid(
    s: Option<String>,
    what: &str,
) -> Result<uuid::Uuid, crate::finance::reconciliation::service::error::ReconError> {
    opt_uuid(s, what)?.ok_or_else(|| {
        crate::finance::reconciliation::service::error::ReconError::dependency(format!(
            "null:{what}"
        ))
    })
}

/// Optional BIGINT as i64.
pub fn opt_i64(row: &QueryResult, col: &str) -> Result<Option<i64>, sea_orm::DbErr> {
    row.try_get::<Option<i64>>("", col)
}

/// Required BIGINT as i64.
pub fn req_i64(row: &QueryResult, col: &str) -> Result<i64, sea_orm::DbErr> {
    opt_i64(row, col)?.ok_or_else(|| sea_orm::DbErr::Custom(format!("null_column:{col}")))
}

/// Required INT4 as i32.
pub fn req_i32(row: &QueryResult, col: &str) -> Result<i32, sea_orm::DbErr> {
    row.try_get::<Option<i32>>("", col)?
        .ok_or_else(|| sea_orm::DbErr::Custom(format!("null_column:{col}")))
}

/// Optional jsonb text → `Option<Value>`.
pub fn opt_json(s: Option<String>) -> Option<serde_json::Value> {
    s.and_then(|v| serde_json::from_str(&v).ok())
}

/// TIMESTAMPTZ column → `Option<DateTime<Utc>>` (raw decode on the
/// untyped column).
pub fn ts(row: &QueryResult, col: &str) -> Option<chrono::DateTime<chrono::Utc>> {
    row.try_get::<Option<chrono::DateTime<chrono::Utc>>>("", col)
        .ok()
        .flatten()
}
