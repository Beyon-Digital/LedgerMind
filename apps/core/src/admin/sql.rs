//! Small SQL helpers shared by the admin handlers.
//!
//! Values are ALWAYS bound parameters. The only text interpolated into SQL is
//! this module's own constant fragments and integers parsed from the request.

use chrono::{DateTime, SecondsFormat, Utc};
use rust_decimal::Decimal;
use sea_orm::{DbBackend, QueryResult, Statement, TryGetable, Value};
use std::str::FromStr;
use uuid::Uuid;

use super::error::AdminError;
use crate::render;

pub fn stmt(sql: impl Into<String>, values: Vec<Value>) -> Statement {
    Statement::from_sql_and_values(DbBackend::Postgres, sql.into(), values)
}

pub fn get<T: TryGetable>(row: &QueryResult, column: &str) -> Result<T, AdminError> {
    row.try_get::<T>("", column).map_err(AdminError::from)
}

/// `timestamptz` column → ISO-8601 UTC string (`+00:00`).
pub fn ts(row: &QueryResult, column: &str) -> Result<String, AdminError> {
    Ok(render::format_utc_isoformat(get::<DateTime<Utc>>(
        row, column,
    )?))
}

pub fn opt_ts(row: &QueryResult, column: &str) -> Result<Option<String>, AdminError> {
    Ok(get::<Option<DateTime<Utc>>>(row, column)?.map(render::format_utc_isoformat))
}

pub fn uuid_col(row: &QueryResult, column: &str) -> Result<Uuid, AdminError> {
    let raw: String = get(row, column)?;
    Uuid::parse_str(&raw).map_err(|e| AdminError::Internal(format!("bad uuid in {column}: {e}")))
}

/// A `NUMERIC` column selected as text → exact 4-dp money string.
pub fn money(row: &QueryResult, column: &str) -> Result<String, AdminError> {
    let raw: String = get(row, column)?;
    money_from_text(&raw)
}

pub fn money_from_text(raw: &str) -> Result<String, AdminError> {
    let value = Decimal::from_str(raw.trim())
        .map_err(|e| AdminError::Internal(format!("bad numeric from database: {e}")))?;
    Ok(render::format_money(&value))
}

/// Timestamp parameter text (`timestamptz` cast on the SQL side).
pub fn ts_param(at: DateTime<Utc>) -> String {
    at.to_rfc3339_opts(SecondsFormat::Micros, true)
}

/// Escape `\`, `%` and `_` so user text matches literally inside `ILIKE`.
pub fn like_pattern(search: &str) -> String {
    let mut out = String::with_capacity(search.len() + 2);
    out.push('%');
    for ch in search.chars() {
        if matches!(ch, '\\' | '%' | '_') {
            out.push('\\');
        }
        out.push(ch);
    }
    out.push('%');
    out
}

pub fn parse_uuid(raw: &str, what: &str) -> Result<Uuid, AdminError> {
    Uuid::parse_str(raw.trim()).map_err(|_| AdminError::invalid(format!("{what} must be a UUID")))
}

/// Incremental `SELECT ... WHERE a AND b ... <tail>` builder.
pub struct SqlBuilder {
    base: String,
    conds: Vec<String>,
    values: Vec<Value>,
}

impl SqlBuilder {
    pub fn new(base: impl Into<String>) -> Self {
        SqlBuilder {
            base: base.into(),
            conds: Vec::new(),
            values: Vec::new(),
        }
    }

    /// Bind a value and return its placeholder (`$n`).
    pub fn bind(&mut self, value: impl Into<Value>) -> String {
        self.values.push(value.into());
        format!("${}", self.values.len())
    }

    pub fn cond(&mut self, condition: impl Into<String>) {
        self.conds.push(condition.into());
    }

    /// Keyset condition for `ORDER BY at DESC, id DESC` pages.
    pub fn after(&mut self, at_col: &str, id_col: &str, after: Option<&(DateTime<Utc>, Uuid)>) {
        if let Some((at, id)) = after {
            let p_at = self.bind(ts_param(*at));
            let p_id = self.bind(id.to_string());
            self.cond(format!(
                "({at_col}, {id_col}) < ({p_at}::timestamptz, {p_id}::uuid)"
            ));
        }
    }

    pub fn finish(self, tail: &str) -> Statement {
        let mut sql = self.base;
        if !self.conds.is_empty() {
            sql.push_str(" WHERE ");
            sql.push_str(&self.conds.join(" AND "));
        }
        sql.push(' ');
        sql.push_str(tail);
        stmt(sql, self.values)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn like_pattern_escapes_wildcards() {
        assert_eq!(like_pattern("acme"), "%acme%");
        assert_eq!(like_pattern("100%_x\\"), "%100\\%\\_x\\\\%");
    }

    #[test]
    fn builder_numbers_placeholders_and_joins_conditions() {
        let mut b = SqlBuilder::new("SELECT 1 FROM t");
        let p = b.bind("x");
        b.cond(format!("a = {p}"));
        let p = b.bind(true);
        b.cond(format!("b = {p}"));
        let s = b.finish("LIMIT 5");
        assert_eq!(s.sql, "SELECT 1 FROM t WHERE a = $1 AND b = $2 LIMIT 5");
        assert_eq!(s.values.as_ref().map(|v| v.0.len()), Some(2));
    }

    #[test]
    fn keyset_condition_binds_timestamp_and_id() {
        let mut b = SqlBuilder::new("SELECT 1 FROM t");
        let at = DateTime::<Utc>::from_timestamp_micros(1_700_000_000_123_456).unwrap();
        b.after("t.created_at", "t.id", Some(&(at, Uuid::nil())));
        let s = b.finish("");
        assert!(s
            .sql
            .contains("(t.created_at, t.id) < ($1::timestamptz, $2::uuid)"));
        assert_eq!(ts_param(at), "2023-11-14T22:13:20.123456Z");
    }

    #[test]
    fn money_text_renders_four_places() {
        assert_eq!(money_from_text("499").unwrap(), "499.0000");
        assert_eq!(money_from_text("0.5000").unwrap(), "0.5000");
    }
}
