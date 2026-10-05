//! HC04 canonical public read models — pure read projections consumed solely
//! by the `/api/v2/finance/reads/core/*` surface. They answer the inventory's
//! entities/books/periods + accounts + journals read surface with committed
//! canonical state only (the book-scoped `balance_expr` projection; never the
//! denormalized `current_balance` column) and declare the `book_heads`
//! watermark so callers can see freshness.
//!
//! Every fn takes `&DatabaseTransaction` — the wire layer pins the entity's
//! REPEATABLE READ snapshot before calling, so each page is consistent.

use chrono::{DateTime, Utc};
use sea_orm::{ConnectionTrait, DatabaseBackend, DatabaseTransaction, Statement};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::finance::context::error::ContextError;
use crate::render::{format_money, format_utc_isoformat};

fn sql(stmt: &str, params: Vec<sea_orm::Value>) -> Statement {
    Statement::from_sql_and_values(DatabaseBackend::Postgres, stmt, params)
}

fn row_text(r: &sea_orm::QueryResult, c: &str) -> Result<String, ContextError> {
    r.try_get::<String>("", c).map_err(ContextError::from)
}

fn row_i32(r: &sea_orm::QueryResult, c: &str) -> Result<i32, ContextError> {
    r.try_get::<i32>("", c).map_err(ContextError::from)
}

fn row_i64_text(r: &sea_orm::QueryResult, c: &str) -> Result<i64, ContextError> {
    row_text(r, c)?
        .parse::<i64>()
        .map_err(|_| ContextError::retryable("i64_decode"))
}

fn row_dt(r: &sea_orm::QueryResult, c: &str) -> Result<Option<String>, ContextError> {
    let t: Option<DateTime<Utc>> = r.try_get("", c).map_err(ContextError::from)?;
    Ok(t.map(format_utc_isoformat))
}

fn uuid_text(s: &str) -> Result<Uuid, ContextError> {
    Uuid::parse_str(s).map_err(|_| ContextError::retryable("uuid_decode"))
}

fn row_uuid(r: &sea_orm::QueryResult, c: &str) -> Result<Uuid, ContextError> {
    uuid_text(&row_text(r, c)?)
}

fn opt_uuid(r: &sea_orm::QueryResult, c: &str) -> Result<Option<Uuid>, ContextError> {
    let raw: Option<String> = r.try_get("", c).map_err(ContextError::from)?;
    raw.map(|s| uuid_text(&s)).transpose()
}

fn money_text(s: &str) -> Result<Value, ContextError> {
    let d: rust_decimal::Decimal = s
        .parse()
        .map_err(|_| ContextError::retryable("money_decode"))?;
    Ok(json!(format_money(&d)))
}

// --- books / fiscal calendar -------------------------------------------------

fn book_json(r: &sea_orm::QueryResult) -> Result<Value, ContextError> {
    Ok(json!({
        "id": row_uuid(r, "id")?,
        "entity_id": row_uuid(r, "entity_id")?,
        "code": row_text(r, "code")?,
        "name": row_text(r, "name")?,
        "kind": row_text(r, "kind")?,
        "lifecycle": row_text(r, "lifecycle")?,
        "version": row_i32(r, "version")?,
        "created_at": row_dt(r, "created_at")?,
        "updated_at": row_dt(r, "updated_at")?,
    }))
}

const BOOK_COLS: &str =
    "id::text, entity_id::text, code, name, kind, lifecycle, version, created_at, updated_at";

/// `reads/core/books` — all books of the resolved entity, deterministic
/// `code` ordering.
pub async fn list_books(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
) -> Result<Vec<Value>, ContextError> {
    let rows = tx
        .query_all(sql(
            &format!(
                "SELECT {BOOK_COLS} FROM books \
                 WHERE entity_id = $1::uuid ORDER BY code, id"
            ),
            vec![entity_id.to_string().into()],
        ))
        .await?;
    rows.iter().map(book_json).collect()
}

/// `reads/core/book` — one book row, entity-guarded.
pub async fn get_book(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    book_id: Uuid,
) -> Result<Option<Value>, ContextError> {
    let row = tx
        .query_one(sql(
            &format!(
                "SELECT {BOOK_COLS} FROM books \
                 WHERE entity_id = $1::uuid AND id = $2::uuid"
            ),
            vec![entity_id.to_string().into(), book_id.to_string().into()],
        ))
        .await?;
    row.map(|r| book_json(&r)).transpose()
}

/// `reads/core/fiscal_years` — the book's years in `start_date` order.
pub async fn list_fiscal_years(
    tx: &DatabaseTransaction,
    book_id: Uuid,
) -> Result<Vec<Value>, ContextError> {
    let rows = tx
        .query_all(sql(
            "SELECT id::text, book_id::text, code, start_date::text, end_date::text, \
             version, created_at FROM fiscal_years \
             WHERE book_id = $1::uuid ORDER BY start_date, id",
            vec![book_id.to_string().into()],
        ))
        .await?;
    rows.iter()
        .map(|r| {
            Ok(json!({
                "id": row_uuid(r, "id")?,
                "book_id": row_uuid(r, "book_id")?,
                "code": row_text(r, "code")?,
                "start_date": row_text(r, "start_date")?,
                "end_date": row_text(r, "end_date")?,
                "version": row_i32(r, "version")?,
                "created_at": row_dt(r, "created_at")?,
            }))
        })
        .collect()
}

/// `reads/core/fiscal_periods` — the book's periods in committed `seq` order.
pub async fn list_fiscal_periods(
    tx: &DatabaseTransaction,
    book_id: Uuid,
) -> Result<Vec<Value>, ContextError> {
    let rows = tx
        .query_all(sql(
            "SELECT p.id::text, p.fiscal_year_id::text, p.book_id::text, p.seq, p.name, \
             p.start_date::text, p.end_date::text, p.state, \
             p.closed_by_operation::text, p.open_operation_id::text, p.reopen_reason, \
             p.version, p.created_at, y.code AS year_code \
             FROM fiscal_periods p JOIN fiscal_years y ON y.id = p.fiscal_year_id \
             WHERE p.book_id = $1::uuid ORDER BY p.seq, p.id",
            vec![book_id.to_string().into()],
        ))
        .await?;
    rows.iter()
        .map(|r| {
            Ok(json!({
                "id": row_uuid(r, "id")?,
                "fiscal_year_id": row_uuid(r, "fiscal_year_id")?,
                "year_code": row_text(r, "year_code")?,
                "book_id": row_uuid(r, "book_id")?,
                "seq": row_i32(r, "seq")?,
                "name": row_text(r, "name")?,
                "start_date": row_text(r, "start_date")?,
                "end_date": row_text(r, "end_date")?,
                "state": row_text(r, "state")?,
                "closed_by_operation": opt_uuid(r, "closed_by_operation")?,
                "open_operation_id": opt_uuid(r, "open_operation_id")?,
                "reopen_reason": r.try_get::<Option<String>>("", "reopen_reason")
                    .map_err(ContextError::from)?,
                "version": row_i32(r, "version")?,
                "created_at": row_dt(r, "created_at")?,
            }))
        })
        .collect()
}

// --- chart of accounts --------------------------------------------------------

fn account_json(r: &sea_orm::QueryResult) -> Result<Value, ContextError> {
    Ok(json!({
        "id": row_uuid(r, "id")?,
        "account_number": row_text(r, "account_number")?,
        "account_name": row_text(r, "account_name")?,
        "account_type": row_text(r, "account_type")?,
        "is_active": r.try_get::<bool>("", "is_active").map_err(ContextError::from)?,
        // Canonical committed balance — the book-scoped journal projection,
        // never the denormalized current_balance column.
        "balance": money_text(&row_text(r, "balance")?)?,
    }))
}

const ACCOUNT_COLS: &str =
    "c.id::text, c.account_number, c.account_name, c.account_type, c.is_active";

/// `reads/core/accounts` — keyset-paged on `(account_number, id)`;
/// deterministic ordering is the contract.
pub async fn list_accounts(
    tx: &DatabaseTransaction,
    book_id: Uuid,
    limit: i64,
    after: Option<(String, Uuid)>,
) -> Result<Vec<Value>, ContextError> {
    let balance = crate::accounting::canonical::balance_expr(book_id, "c");
    let (cond, mut params) = match after {
        Some((num, id)) => (
            "AND (c.account_number, c.id) > ($2, $3::uuid)",
            vec![
                book_id.to_string().into(),
                num.into(),
                id.to_string().into(),
            ],
        ),
        None => ("", vec![book_id.to_string().into()]),
    };
    params.push(limit.into());
    let stmt = format!(
        "SELECT {ACCOUNT_COLS}, ({balance})::text AS balance \
         FROM chart_of_accounts c WHERE c.is_active {cond} \
         ORDER BY c.account_number, c.id LIMIT ${n}",
        balance = balance,
        cond = cond,
        n = params.len()
    );
    let rows = tx.query_all(sql(&stmt, params)).await?;
    rows.iter().map(account_json).collect()
}

/// `reads/core/account` — one account, balance-projected.
pub async fn get_account(
    tx: &DatabaseTransaction,
    book_id: Uuid,
    account_id: Uuid,
) -> Result<Option<Value>, ContextError> {
    let balance = crate::accounting::canonical::balance_expr(book_id, "c");
    let stmt = format!(
        "SELECT {ACCOUNT_COLS}, ({balance})::text AS balance \
         FROM chart_of_accounts c WHERE c.id = $2::uuid",
        balance = balance
    );
    let row = tx
        .query_one(sql(
            &stmt,
            vec![book_id.to_string().into(), account_id.to_string().into()],
        ))
        .await?;
    row.map(|r| account_json(&r)).transpose()
}

// --- journals ---------------------------------------------------------------

/// `reads/core/journals` — commit-ordered (`head_seq`) journal page; the
/// `head_seq` watermark doubles as the freshness cursor.
pub async fn list_journals(
    tx: &DatabaseTransaction,
    book_id: Uuid,
    limit: i64,
    after_head_seq: Option<i64>,
) -> Result<Vec<Value>, ContextError> {
    let (cond, mut params) = match after_head_seq {
        Some(a) => (
            "AND j.head_seq > $2",
            vec![book_id.to_string().into(), a.into()],
        ),
        None => ("", vec![book_id.to_string().into()]),
    };
    params.push(limit.into());
    let stmt = format!(
        "SELECT j.id::text, j.book_id::text, j.entity_id::text, j.fiscal_period_id::text, \
         j.head_seq::text AS head_seq, j.accounting_date::text, j.description, \
         j.source_event_id::text, j.command_id::text, j.reversal_of::text, j.created_at \
         FROM book_journals j WHERE j.book_id = $1::uuid {cond} \
         ORDER BY j.head_seq LIMIT ${n}",
        cond = cond,
        n = params.len()
    );
    let rows = tx.query_all(sql(&stmt, params)).await?;
    rows.iter()
        .map(|r| {
            Ok(json!({
                "id": row_uuid(r, "id")?,
                "book_id": row_uuid(r, "book_id")?,
                "entity_id": row_uuid(r, "entity_id")?,
                "fiscal_period_id": row_uuid(r, "fiscal_period_id")?,
                "head_seq": row_i64_text(r, "head_seq")?,
                "accounting_date": row_text(r, "accounting_date")?,
                "description": row_text(r, "description")?,
                "source_event_id": row_uuid(r, "source_event_id")?,
                "command_id": row_uuid(r, "command_id")?,
                "reversal_of": opt_uuid(r, "reversal_of")?,
                "created_at": row_dt(r, "created_at")?,
            }))
        })
        .collect()
}

/// `reads/core/book_head` — the declared freshness watermark for the book.
pub async fn book_head_watermark(
    tx: &DatabaseTransaction,
    book_id: Uuid,
) -> Result<Value, ContextError> {
    let row = tx
        .query_one(sql(
            "SELECT book_id::text, head::text, last_journal_id::text FROM book_heads \
             WHERE book_id = $1::uuid",
            vec![book_id.to_string().into()],
        ))
        .await?;
    match row {
        Some(r) => Ok(json!({
            "book_id": row_uuid(&r, "book_id")?,
            "head_seq": row_i64_text(&r, "head")?,
            "last_journal_id": opt_uuid(&r, "last_journal_id")?,
        })),
        None => Ok(json!({
            "book_id": book_id,
            "head_seq": 0,
            "last_journal_id": null,
        })),
    }
}
