//! Query-result decoding helpers — `try_get` via the text repr Postgres
//! returns for NUMERIC/uuid/date casts (the tests-container crate mirrors
//! the same helpers; production decodes identically).

use chrono::{DateTime, NaiveDate, NaiveDateTime, Utc};
use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DbBackend, QueryResult, Statement};
use uuid::Uuid;

use super::error::TreasuryError;

/// Build a parameter-bound statement.
pub fn stmt(sql: &str, params: Vec<sea_orm::Value>) -> Statement {
    Statement::from_sql_and_values(DbBackend::Postgres, sql.to_string(), params)
}

/// Required text column.
pub fn req_str(row: &QueryResult, col: &str) -> Result<String, TreasuryError> {
    row.try_get::<String>("", col)
        .map_err(|_| TreasuryError::retryable(format!("decode:{col}")))
}

/// Optional text column.
pub fn opt_str(row: &QueryResult, col: &str) -> Result<Option<String>, TreasuryError> {
    row.try_get::<Option<String>>("", col)
        .map_err(|_| TreasuryError::retryable(format!("decode:{col}")))
}

/// Required i64 column (cast server-side with `::bigint`/`::text`).
pub fn req_i64(row: &QueryResult, col: &str) -> Result<i64, TreasuryError> {
    row.try_get::<i64>("", col)
        .map_err(|_| TreasuryError::retryable(format!("decode:{col}")))
}

/// Required i32 column.
pub fn req_i32(row: &QueryResult, col: &str) -> Result<i32, TreasuryError> {
    row.try_get::<i32>("", col)
        .map_err(|_| TreasuryError::retryable(format!("decode:{col}")))
}

/// Required uuid (read via `::text` cast then parse — matches every
/// sibling lane's decode path).
pub fn req_uuid(row: &QueryResult, col: &str) -> Result<Uuid, TreasuryError> {
    let s = req_str(row, col)?;
    Uuid::parse_str(&s).map_err(|_| TreasuryError::retryable(format!("decode_uuid:{col}")))
}

/// Optional uuid.
pub fn opt_uuid(row: &QueryResult, col: &str) -> Result<Option<Uuid>, TreasuryError> {
    Ok(opt_str(row, col)?.and_then(|s| Uuid::parse_str(&s).ok()))
}

/// Required NUMERIC → Decimal (read via `::text`, parse — never float).
pub fn req_decimal(row: &QueryResult, col: &str) -> Result<Decimal, TreasuryError> {
    let s = req_str(row, col)?;
    s.parse::<Decimal>()
        .map_err(|_| TreasuryError::retryable(format!("decode_decimal:{col}")))
}

/// Optional NUMERIC → Decimal.
pub fn opt_decimal(row: &QueryResult, col: &str) -> Result<Option<Decimal>, TreasuryError> {
    Ok(opt_str(row, col)?.and_then(|s| s.parse::<Decimal>().ok()))
}

/// Required JSONB column.
pub fn req_json(row: &QueryResult, col: &str) -> Result<serde_json::Value, TreasuryError> {
    row.try_get::<serde_json::Value>("", col)
        .map_err(|_| TreasuryError::retryable(format!("decode_json:{col}")))
}

/// Optional JSONB column.
pub fn opt_json(row: &QueryResult, col: &str) -> Result<Option<serde_json::Value>, TreasuryError> {
    row.try_get::<Option<serde_json::Value>>("", col)
        .map_err(|_| TreasuryError::retryable(format!("decode_json:{col}")))
}

/// Required timestamptz → text (Postgres `::text` repr).
pub fn req_ts(row: &QueryResult, col: &str) -> Result<String, TreasuryError> {
    req_str(row, col)
}

/// Parse a Postgres `::text` timestamp/date back to `DateTime<Utc>` —
/// covers `timestamptz::text` (`2026-06-15 12:34:56.789+00`),
/// `timestamp::text`, RFC3339, and `date::text` (`2026-06-15` →
/// midnight UTC). Never floats, never panics.
pub fn parse_ts(s: &str) -> Option<DateTime<Utc>> {
    if let Ok(d) = DateTime::parse_from_rfc3339(s) {
        return Some(d.with_timezone(&Utc));
    }
    // Postgres `timestamptz::text` ends `+HH` (hours only) — chrono
    // wants `:00`; normalize the trailing offset so the strict
    // colon forms parse.
    let normalized: std::borrow::Cow<str> = if s.len() > 10 {
        let tail = &s[s.len() - 3..];
        if (tail.starts_with('+') || tail.starts_with('-'))
            && tail[1..].chars().all(|c| c.is_ascii_digit())
        {
            std::borrow::Cow::Owned(format!("{s}:00"))
        } else {
            std::borrow::Cow::Borrowed(s)
        }
    } else {
        std::borrow::Cow::Borrowed(s)
    };
    for fmt in [
        "%Y-%m-%d %H:%M:%S%.f%:z",
        "%Y-%m-%d %H:%M:%S%.f%z",
        "%Y-%m-%d %H:%M:%S%:z",
        "%Y-%m-%d %H:%M:%S%z",
    ] {
        if let Ok(d) = DateTime::parse_from_str(&normalized, fmt) {
            return Some(d.with_timezone(&Utc));
        }
    }
    for fmt in ["%Y-%m-%d %H:%M:%S%.f", "%Y-%m-%d %H:%M:%S"] {
        if let Ok(d) = NaiveDateTime::parse_from_str(s, fmt) {
            return Some(DateTime::<Utc>::from_naive_utc_and_offset(d, Utc));
        }
    }
    if let Ok(d) = NaiveDate::parse_from_str(s, "%Y-%m-%d") {
        return d
            .and_hms_opt(0, 0, 0)
            .map(|t| DateTime::<Utc>::from_naive_utc_and_offset(t, Utc));
    }
    None
}

/// Required date → `YYYY-MM-DD` text.
pub fn req_date(row: &QueryResult, col: &str) -> Result<String, TreasuryError> {
    req_str(row, col)
}

/// A single-column `SELECT … AS v` text query on a tx.
pub async fn query_value(
    tx: &sea_orm::DatabaseTransaction,
    sql: &str,
    params: Vec<sea_orm::Value>,
) -> Result<Option<String>, TreasuryError> {
    let row = tx
        .query_one(stmt(sql, params))
        .await
        .map_err(TreasuryError::storage)?;
    Ok(row.and_then(|r| r.try_get::<Option<String>>("", "v").ok().flatten()))
}
