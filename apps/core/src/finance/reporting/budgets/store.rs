//! Budgets in the tenant schema. History only grows: the database refuses an
//! update or a delete on every one of these tables.

use std::collections::HashMap;

use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DatabaseTransaction, DbErr};
use serde_json::{json, Value};
use uuid::Uuid;

use super::import::Known;
use super::variance::Kind;
use super::{Account, Line, Period, Year};
use crate::finance::commands::error::CommandError;
use crate::finance::commands::uow::Invocation;
use crate::finance::documents_out::{id, row, rows, stmt, text};
use crate::finance::reporting::cash_flow::amount;
use crate::render::format_money;

/// A calendar's `end_date` is the first day after the year or period; what is
/// shown to people is its last day.
///
/// A fiscal year of the entity's active primary book, with its periods. `$1`
/// entity, `$2` year, or null for the one that ends last before `$3`'s start.
pub const YEAR: &str = r#"
SELECT y.id::text AS fiscal_year_id, y.book_id::text AS book_id, y.code,
       p.id::text AS period_id, p.seq, p.name,
       p.start_date::text AS start_date, (p.end_date - 1)::text AS end_date
FROM fiscal_years y
JOIN books b ON b.id = y.book_id AND b.entity_id = $1::uuid
            AND b.kind = 'PRIMARY' AND b.lifecycle = 'ACTIVE'
JOIN fiscal_periods p ON p.fiscal_year_id = y.id
WHERE y.id = COALESCE($2::uuid, (
          SELECT e.id FROM fiscal_years e JOIN fiscal_years n ON n.id = $3::uuid
           WHERE e.book_id = n.book_id AND e.end_date <= n.start_date
           ORDER BY e.end_date DESC LIMIT 1))
ORDER BY p.seq
"#;

/// What was earned and spent, by account and fiscal period, going by accounting
/// date and in the functional currency. Debit less credit. `$1` book, `$2` year.
pub const ACTUALS: &str = r#"
SELECT l.account_id::text AS account_id, p.id::text AS period_id,
       SUM(l.functional_debit - l.functional_credit)::text AS movement
FROM fiscal_periods p
JOIN book_journal_lines l ON l.book_id = p.book_id
     AND l.accounting_date >= p.start_date AND l.accounting_date < p.end_date
JOIN chart_of_accounts a ON a.id = l.account_id
     AND a.account_type IN ('REVENUE', 'EXPENSE')
WHERE p.book_id = $1::uuid AND p.fiscal_year_id = $2::uuid
GROUP BY l.account_id, p.id
"#;

/// The entity's budgets with their latest revision, its totals and its status.
/// `$1` entity, `$2` one budget or null.
pub const BUDGETS: &str = r#"
SELECT b.budget_id::text AS budget_id, b.name, b.book_id::text AS book_id,
       b.fiscal_year_id::text AS fiscal_year_id, y.code AS fiscal_year,
       y.start_date::text AS start_date, (y.end_date - 1)::text AS end_date,
       e.functional_currency AS currency, s.status, v.revision, v.created_at AS revised_at,
       v.created_by_id::text AS revised_by_id, b.created_at,
       t.revenue::text AS revenue_total, t.expense::text AS expense_total,
       (t.revenue - t.expense)::text AS net_total, t.accounts AS account_count
FROM gl_budgets b
JOIN fiscal_years y ON y.id = b.fiscal_year_id
JOIN legal_entity_profile e ON e.entity_id = b.entity_id
JOIN LATERAL (SELECT status FROM gl_budget_status_events x
               WHERE x.budget_id = b.budget_id ORDER BY x.seq DESC LIMIT 1) s ON TRUE
JOIN LATERAL (SELECT * FROM gl_budget_revisions x
               WHERE x.budget_id = b.budget_id ORDER BY x.revision DESC LIMIT 1) v ON TRUE
JOIN LATERAL (
    SELECT COALESCE(SUM(l.amount) FILTER (WHERE a.account_type = 'REVENUE'), 0.0000) AS revenue,
           COALESCE(SUM(l.amount) FILTER (WHERE a.account_type = 'EXPENSE'), 0.0000) AS expense,
           COUNT(DISTINCT l.account_id) AS accounts
      FROM gl_budget_lines l JOIN chart_of_accounts a ON a.id = l.account_id
     WHERE l.budget_id = b.budget_id AND l.revision = v.revision) t ON TRUE
WHERE b.entity_id = $1::uuid AND ($2::text IS NULL OR b.budget_id = $2::uuid)
ORDER BY y.start_date DESC, lower(b.name), b.budget_id
LIMIT 200
"#;
pub const BUDGETS_ORDER: &str = "start_date DESC, lower(name), budget_id";

pub const REVISIONS: &str = r#"
SELECT revision, lines_digest, created_at, created_by_id::text AS created_by_id
FROM gl_budget_revisions WHERE budget_id = $1::uuid ORDER BY revision DESC
"#;

pub const LINES: &str = r#"
SELECT account_id::text AS account_id, fiscal_period_id::text AS period_id,
       amount::text AS amount
FROM gl_budget_lines WHERE budget_id = $1::uuid AND revision = ($2::text)::integer
"#;

const ACCOUNTS: &str = "SELECT id::text AS account_id, account_number, account_name, account_type \
                          FROM chart_of_accounts ORDER BY account_number, id";

pub async fn lock(tx: &DatabaseTransaction, budget_id: Uuid) -> Result<(), DbErr> {
    tx.execute(stmt(
        "SELECT pg_advisory_xact_lock(hashtextextended('gl_budgets:' || $1, 0))",
        vec![id(&budget_id)],
    ))
    .await?;
    Ok(())
}

fn year_of(found: &[Value]) -> Option<Result<Year, CommandError>> {
    let string = |row: &Value, key: &str| text(row, key).unwrap_or_default().to_string();
    let first = found.first()?;
    let book_id = string(first, "book_id");
    Some(
        book_id
            .parse()
            .map_err(|_| CommandError::dependency("book_id_decode"))
            .map(|book_id| Year {
                fiscal_year_id: string(first, "fiscal_year_id"),
                book_id,
                code: string(first, "code"),
                periods: found
                    .iter()
                    .map(|p| Period {
                        period_id: string(p, "period_id"),
                        seq: p["seq"].as_i64().unwrap_or_default(),
                        name: string(p, "name"),
                        start: string(p, "start_date"),
                        end: string(p, "end_date"),
                    })
                    .collect(),
            }),
    )
}

/// A year of the entity's own primary book; no other entity's is ever found.
pub async fn year(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    fiscal_year_id: Uuid,
) -> Result<Year, CommandError> {
    let found = rows(
        tx,
        YEAR,
        vec![
            id(&entity_id),
            id(&fiscal_year_id),
            Option::<String>::None.into(),
        ],
    )
    .await?;
    year_of(&found).ok_or_else(|| CommandError::not_found("fiscal_years", fiscal_year_id))?
}

/// The fiscal year before this one, if the books have it.
pub async fn year_before(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    fiscal_year_id: Uuid,
) -> Result<Option<Year>, CommandError> {
    let found = rows(
        tx,
        YEAR,
        vec![
            id(&entity_id),
            Option::<String>::None.into(),
            id(&fiscal_year_id),
        ],
    )
    .await?;
    year_of(&found).transpose()
}

/// The chart in account order: what has a budget and what does not.
pub async fn chart(tx: &DatabaseTransaction) -> Result<Vec<(String, Known)>, CommandError> {
    Ok(rows(tx, ACCOUNTS, vec![])
        .await?
        .iter()
        .map(|a| {
            let string = |key: &str| text(a, key).unwrap_or_default().to_string();
            let number = string("account_number");
            let known = match Kind::parse(&string("account_type")) {
                None => Known::BalanceSheet,
                Some(kind) => Known::Budgeted(Account {
                    account_id: string("account_id"),
                    number: number.clone(),
                    name: string("account_name"),
                    kind,
                }),
            };
            (number, known)
        })
        .collect())
}

/// The revenue and expense accounts, in account order.
pub async fn budgeted(tx: &DatabaseTransaction) -> Result<Vec<Account>, CommandError> {
    let chart = chart(tx).await?.into_iter();
    Ok(chart
        .filter_map(|(_, known)| match known {
            Known::Budgeted(account) => Some(account),
            Known::BalanceSheet => None,
        })
        .collect())
}

/// Amounts by account, one for each of `periods`; a period without one is zero.
pub type Grid = HashMap<String, Vec<Decimal>>;

fn grid(found: &[Value], key: &str, periods: &[Period]) -> Result<Grid, CommandError> {
    let mut out = Grid::new();
    for r in found {
        let at = periods
            .iter()
            .position(|p| Some(p.period_id.as_str()) == text(r, "period_id"));
        if let (Some(at), Some(account)) = (at, text(r, "account_id")) {
            let amounts = out
                .entry(account.to_string())
                .or_insert_with(|| vec![Decimal::ZERO; periods.len()]);
            amounts[at] = amount(r, key)?;
        }
    }
    Ok(out)
}

/// What the books say for a year, debit less credit.
pub async fn actuals(tx: &DatabaseTransaction, year: &Year) -> Result<Grid, CommandError> {
    let params = vec![id(&year.book_id), year.fiscal_year_id.clone().into()];
    grid(&rows(tx, ACTUALS, params).await?, "movement", &year.periods)
}

pub async fn lines(
    tx: &DatabaseTransaction,
    budget_id: Uuid,
    revision: i64,
    periods: &[Period],
) -> Result<Grid, CommandError> {
    let params = vec![id(&budget_id), revision.to_string().into()];
    grid(&rows(tx, LINES, params).await?, "amount", periods)
}

/// A budget of this entity, as [`BUDGETS`] shows it.
/// Another entity's is not found, whoever asks (requirement 11.3).
pub async fn budget(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    budget_id: Uuid,
) -> Result<Value, CommandError> {
    row(tx, BUDGETS, vec![id(&entity_id), id(&budget_id)])
        .await?
        .ok_or_else(|| CommandError::not_found("gl_budgets", budget_id))
}

pub async fn revisions(
    tx: &DatabaseTransaction,
    budget_id: Uuid,
) -> Result<Vec<Value>, CommandError> {
    Ok(rows(tx, REVISIONS, vec![id(&budget_id)]).await?)
}

pub async fn name_taken(
    tx: &DatabaseTransaction,
    year: &Year,
    name: &str,
) -> Result<bool, CommandError> {
    let found = rows(
        tx,
        "SELECT 1 AS found FROM gl_budgets \
          WHERE fiscal_year_id = $1::uuid AND lower(name) = lower($2)",
        vec![year.fiscal_year_id.clone().into(), name.into()],
    )
    .await?;
    Ok(!found.is_empty())
}

pub async fn insert_budget(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    budget_id: Uuid,
    year: &Year,
    name: &str,
) -> Result<(), CommandError> {
    tx.execute(stmt(
        "INSERT INTO gl_budgets (budget_id, entity_id, book_id, fiscal_year_id, name, \
                                 created_command_id, created_by_kind, created_by_id) \
         VALUES ($1::uuid, $2::uuid, $3::uuid, $4::uuid, $5, $6::uuid, $7, $8::uuid)",
        vec![
            id(&budget_id),
            id(&inv.envelope.entity_id),
            id(&year.book_id),
            year.fiscal_year_id.clone().into(),
            name.into(),
            id(&inv.command_id),
            inv.context.principal().kind_str().into(),
            id(&inv.context.principal().id()),
        ],
    ))
    .await?;
    Ok(())
}

/// Append a revision with its whole set of lines.
pub async fn insert_revision(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    budget_id: Uuid,
    revision: i64,
    lines: &[Line],
    year: &Year,
) -> Result<(), CommandError> {
    tx.execute(stmt(
        "INSERT INTO gl_budget_revisions (budget_id, revision, lines_digest, \
                                          created_command_id, created_by_kind, created_by_id) \
         VALUES ($1::uuid, ($2::text)::integer, $3, $4::uuid, $5, $6::uuid)",
        vec![
            id(&budget_id),
            revision.to_string().into(),
            super::lines_digest(lines, &year.periods).into(),
            id(&inv.command_id),
            inv.context.principal().kind_str().into(),
            id(&inv.context.principal().id()),
        ],
    ))
    .await?;
    let cells: Vec<Value> = lines
        .iter()
        .flat_map(|line| {
            line.amounts.iter().zip(&year.periods).map(|(amount, p)| {
                json!([
                    line.account_id.to_string(),
                    p.period_id,
                    format_money(amount)
                ])
            })
        })
        .collect();
    tx.execute(stmt(
        "INSERT INTO gl_budget_lines \
                (budget_id, revision, account_id, fiscal_period_id, amount) \
         SELECT $1::uuid, ($2::text)::integer, (c->>0)::uuid, (c->>1)::uuid, (c->>2)::numeric \
           FROM jsonb_array_elements(($3::text)::jsonb) c",
        vec![
            id(&budget_id),
            revision.to_string().into(),
            Value::Array(cells).to_string().into(),
        ],
    ))
    .await?;
    Ok(())
}

pub async fn insert_status(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    budget_id: Uuid,
    status: &str,
) -> Result<(), CommandError> {
    tx.execute(stmt(
        "INSERT INTO gl_budget_status_events (budget_id, status, command_id, set_by_kind, set_by_id) \
         VALUES ($1::uuid, $2, $3::uuid, $4, $5::uuid)",
        vec![
            id(&budget_id),
            status.into(),
            id(&inv.command_id),
            inv.context.principal().kind_str().into(),
            id(&inv.context.principal().id()),
        ],
    ))
    .await?;
    Ok(())
}
