//! Query-result decoding helpers — `try_get` via the text repr Postgres
//! returns for NUMERIC/uuid/date casts (identical decode path to the
//! sibling lanes; the tests-container crate exercises the same bytes).

use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DbBackend, QueryResult, Statement};
use uuid::Uuid;

use super::error::SimulationError;

/// Build a parameter-bound statement.
pub fn stmt(sql: &str, params: Vec<sea_orm::Value>) -> Statement {
    Statement::from_sql_and_values(DbBackend::Postgres, sql.to_string(), params)
}

/// Required text column.
pub fn req_str(row: &QueryResult, col: &str) -> Result<String, SimulationError> {
    row.try_get::<String>("", col)
        .map_err(|_| SimulationError::retryable(format!("decode:{col}")))
}

/// Optional text column.
pub fn opt_str(row: &QueryResult, col: &str) -> Result<Option<String>, SimulationError> {
    row.try_get::<Option<String>>("", col)
        .map_err(|_| SimulationError::retryable(format!("decode:{col}")))
}

/// Required i64 column (cast server-side with `::bigint`/`::text`).
pub fn req_i64(row: &QueryResult, col: &str) -> Result<i64, SimulationError> {
    row.try_get::<i64>("", col)
        .map_err(|_| SimulationError::retryable(format!("decode:{col}")))
}

/// Required i32 column.
#[allow(dead_code)]
pub fn req_i32(row: &QueryResult, col: &str) -> Result<i32, SimulationError> {
    row.try_get::<i32>("", col)
        .map_err(|_| SimulationError::retryable(format!("decode:{col}")))
}

/// Required uuid (read via `::text` cast then parse).
pub fn req_uuid(row: &QueryResult, col: &str) -> Result<Uuid, SimulationError> {
    let s = req_str(row, col)?;
    Uuid::parse_str(&s).map_err(|_| SimulationError::retryable(format!("decode_uuid:{col}")))
}

/// Optional uuid.
#[allow(dead_code)]
pub fn opt_uuid(row: &QueryResult, col: &str) -> Result<Option<Uuid>, SimulationError> {
    Ok(opt_str(row, col)?.and_then(|s| Uuid::parse_str(&s).ok()))
}

/// Required NUMERIC → Decimal (read via `::text`, parse — never float).
pub fn req_decimal(row: &QueryResult, col: &str) -> Result<Decimal, SimulationError> {
    let s = req_str(row, col)?;
    s.parse::<Decimal>()
        .map_err(|_| SimulationError::retryable(format!("decode_decimal:{col}")))
}

/// Required JSONB column (selected `::text`, decoded here).
pub fn req_json(row: &QueryResult, col: &str) -> Result<serde_json::Value, SimulationError> {
    serde_json::from_str(&req_str(row, col)?)
        .map_err(|_| SimulationError::retryable(format!("decode_json:{col}")))
}

/// Optional JSONB column (selected `::text`, decoded here).
#[allow(dead_code)]
pub fn opt_json(
    row: &QueryResult,
    col: &str,
) -> Result<Option<serde_json::Value>, SimulationError> {
    opt_str(row, col)?
        .map(|s| {
            serde_json::from_str(&s)
                .map_err(|_| SimulationError::retryable(format!("decode_json:{col}")))
        })
        .transpose()
}

/// A single-column `SELECT … AS v` text query on a tx.
#[allow(dead_code)]
pub async fn query_value(
    tx: &sea_orm::DatabaseTransaction,
    sql: &str,
    params: Vec<sea_orm::Value>,
) -> Result<Option<String>, SimulationError> {
    let row = tx
        .query_one(stmt(sql, params))
        .await
        .map_err(SimulationError::storage)?;
    Ok(row.and_then(|r| r.try_get::<Option<String>>("", "v").ok().flatten()))
}
