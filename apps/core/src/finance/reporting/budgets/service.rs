//! The budget commands and reads. Everything stays inside the caller's own
//! company: a year, a budget and the actuals beside it are always found through
//! the entity the request is bound to and the budget's own book.

use std::collections::{HashMap, HashSet};

use rust_decimal::Decimal;
use sea_orm::DatabaseTransaction;
use serde_json::{json, Value};
use uuid::Uuid;

use super::store::{self, Grid};
use super::variance::{net, total, uplift, Cell, Kind};
use super::{
    budget_name, check_lines, grid_json, import, periods_json, Account, Line, Row, Year,
    MAX_ACCOUNTS,
};
use crate::db::DbRegistry;
use crate::finance::authorization::{capability as cap, ResolvedExecutionContext};
use crate::finance::commands::error::CommandError;
use crate::finance::commands::types::HandlerOutcome;
use crate::finance::commands::uow::{self, Execution};
use crate::finance::documents_out::{changed, envelope, require, text};
use crate::finance::reporting::cash_flow::functional_currency;
use crate::render::format_money;

pub const OP_CREATE: &str = "reporting.budget.create";
pub const OP_REVISE: &str = "reporting.budget.revise";
pub const OP_SET_STATUS: &str = "reporting.budget.set_status";
const KIND: &str = "gl_budgets";
const EFFECT: &str = "GL_BUDGET";

fn lines_payload(lines: &[Line]) -> Value {
    lines
        .iter()
        .map(|l| {
            json!({"account_id": l.account_id.to_string(),
                   "amounts": l.amounts.iter().map(format_money).collect::<Vec<_>>()})
        })
        .collect()
}

/// Only accounts of the profit and loss statement have a budget.
fn check_accounts(lines: &[Line], accounts: &[Account]) -> Result<(), CommandError> {
    let known: HashSet<&str> = accounts.iter().map(|a| a.account_id.as_str()).collect();
    match lines
        .iter()
        .find(|l| !known.contains(l.account_id.to_string().as_str()))
    {
        None => Ok(()),
        Some(line) => Err(CommandError::forbidden(format!(
            "budget_account_not_income_or_expense:{}",
            line.account_id
        ))),
    }
}

/// `reporting.budget.create` — a draft with its first revision. The budget's id
/// is the command's own, so a replay names the same budget.
pub async fn create(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    name: String,
    fiscal_year_id: Uuid,
    lines: Vec<Line>,
) -> Result<Execution, CommandError> {
    require(ctx, cap::PERIOD_CLOSE)?;
    let name = budget_name(&name)?;
    let payload = json!({"name": name, "fiscal_year_id": fiscal_year_id.to_string(),
                         "lines": lines_payload(&lines)});
    let target = Some(("fiscal_years", fiscal_year_id.to_string()));
    let env = envelope(ctx, OP_CREATE, idempotency_key, payload, target);
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let entity_id = inv.envelope.entity_id;
            let year = store::year(tx, entity_id, fiscal_year_id).await?;
            check_lines(&lines, year.periods.len())?;
            check_accounts(&lines, &store::budgeted(tx).await?)?;
            // Two people naming a budget alike at once: one waits, then is told.
            store::lock(tx, fiscal_year_id).await?;
            if store::name_taken(tx, &year, &name).await? {
                return Err(CommandError::forbidden("budget_name_taken"));
            }
            let budget_id = inv.command_id;
            store::insert_budget(tx, &inv, budget_id, &year, &name).await?;
            store::insert_revision(tx, &inv, budget_id, 1, &lines, &year).await?;
            store::insert_status(tx, &inv, budget_id, "DRAFT").await?;
            done(tx, entity_id, budget_id).await
        })
    })
    .await
}

async fn done(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    budget_id: Uuid,
) -> Result<HandlerOutcome, CommandError> {
    let result = store::budget(tx, entity_id, budget_id).await?;
    let (ids, effects) = changed(KIND, EFFECT, budget_id);
    Ok(uow::succeeded(result, ids, effects))
}

/// The budget a command names, locked, when it is at the revision the person saw.
async fn seen(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    budget_id: Uuid,
    expected_revision: i64,
) -> Result<Value, CommandError> {
    store::lock(tx, budget_id).await?;
    let budget = store::budget(tx, entity_id, budget_id).await?;
    if budget["revision"].as_i64() != Some(expected_revision) {
        return Err(CommandError::version_conflict(KIND, budget_id));
    }
    Ok(budget)
}

fn uuid_of(budget: &Value, key: &str) -> Result<Uuid, CommandError> {
    text(budget, key)
        .and_then(|v| v.parse().ok())
        .ok_or_else(|| CommandError::dependency(format!("{key}_decode")))
}

/// `reporting.budget.revise` — replace every line, as a new revision.
pub async fn revise(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    budget_id: Uuid,
    expected_revision: i64,
    lines: Vec<Line>,
) -> Result<Execution, CommandError> {
    require(ctx, cap::PERIOD_CLOSE)?;
    let payload = json!({"budget_id": budget_id.to_string(),
                         "expected_revision": expected_revision,
                         "lines": lines_payload(&lines)});
    let target = Some((KIND, budget_id.to_string()));
    let env = envelope(ctx, OP_REVISE, idempotency_key, payload, target);
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let entity_id = inv.envelope.entity_id;
            let budget = seen(tx, entity_id, budget_id, expected_revision).await?;
            if budget["status"] == "RETIRED" {
                return Err(CommandError::forbidden("budget_retired"));
            }
            let year = store::year(tx, entity_id, uuid_of(&budget, "fiscal_year_id")?).await?;
            check_lines(&lines, year.periods.len())?;
            check_accounts(&lines, &store::budgeted(tx).await?)?;
            let next = expected_revision + 1;
            store::insert_revision(tx, &inv, budget_id, next, &lines, &year).await?;
            done(tx, entity_id, budget_id).await
        })
    })
    .await
}

/// `reporting.budget.set_status` — draft to active, active to retired, and no
/// other way.
pub async fn set_status(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    budget_id: Uuid,
    expected_revision: i64,
    status: String,
) -> Result<Execution, CommandError> {
    require(ctx, cap::PERIOD_CLOSE)?;
    let from = match status.as_str() {
        "ACTIVE" => "DRAFT",
        "RETIRED" => "ACTIVE",
        _ => return Err(CommandError::forbidden("budget_status_unknown")),
    };
    let payload = json!({"budget_id": budget_id.to_string(),
                         "expected_revision": expected_revision, "status": status});
    let target = Some((KIND, budget_id.to_string()));
    let env = envelope(ctx, OP_SET_STATUS, idempotency_key, payload, target);
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let entity_id = inv.envelope.entity_id;
            let budget = seen(tx, entity_id, budget_id, expected_revision).await?;
            if budget["status"] != from {
                let now = text(&budget, "status").unwrap_or_default();
                return Err(CommandError::forbidden(format!("budget_is:{now}")));
            }
            store::insert_status(tx, &inv, budget_id, &status).await?;
            done(tx, entity_id, budget_id).await
        })
    })
    .await
}

// ---------------------------------------------------------------------------
// reads
// ---------------------------------------------------------------------------

/// The accounts of a grid in account order, each with its amounts.
fn table(accounts: Vec<Account>, mut amounts: Grid) -> Vec<Row> {
    accounts
        .into_iter()
        .filter_map(|account| {
            let amounts = amounts.remove(&account.account_id)?;
            Some(Row { account, amounts })
        })
        .collect()
}

/// A budget, the revision asked for (the latest when none is) and its year.
async fn at_revision(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    budget_id: Uuid,
    revision: Option<i64>,
) -> Result<(Value, i64, Year), CommandError> {
    let budget = store::budget(tx, entity_id, budget_id).await?;
    let latest = budget["revision"].as_i64().unwrap_or_default();
    let revision = revision.unwrap_or(latest);
    if !(1..=latest).contains(&revision) {
        return Err(CommandError::not_found("gl_budget_revisions", revision));
    }
    let year = store::year(tx, entity_id, uuid_of(&budget, "fiscal_year_id")?).await?;
    Ok((budget, revision, year))
}

/// `reporting/get_budget`: one revision as a grid, and every revision there is.
pub async fn get(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    budget_id: Uuid,
    revision: Option<i64>,
) -> Result<Value, CommandError> {
    let (mut budget, revision, year) = at_revision(tx, entity_id, budget_id, revision).await?;
    let lines = store::lines(tx, budget_id, revision, &year.periods).await?;
    let grid = grid_json(&year.periods, &table(store::budgeted(tx).await?, lines));
    budget["latest_revision"] = budget["revision"].take();
    budget["revision"] = json!(revision);
    budget["revisions"] = json!(store::revisions(tx, budget_id).await?);
    merge(&mut budget, grid);
    Ok(budget)
}

fn merge(into: &mut Value, more: Value) {
    if let (Some(into), Value::Object(more)) = (into.as_object_mut(), more) {
        into.extend(more);
    }
}

/// `reporting/budget_vs_actual`: a revision against the books, over some of its
/// periods (`from` and `to` count from 1). Accounts with activity and no budget
/// are listed too: spending nobody planned is the point of the report.
pub async fn against_actual(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    budget_id: Uuid,
    revision: Option<i64>,
    from: Option<i64>,
    to: Option<i64>,
) -> Result<Value, CommandError> {
    let (budget, revision, year) = at_revision(tx, entity_id, budget_id, revision).await?;
    let count = year.periods.len() as i64;
    let (from, to) = (from.unwrap_or(1), to.unwrap_or(count));
    if from < 1 || to > count || from > to {
        return Err(CommandError::forbidden(format!(
            "periods_out_of_range:1:{count}"
        )));
    }
    let range = (from as usize - 1)..to as usize;
    let budgeted = store::lines(tx, budget_id, revision, &year.periods).await?;
    let actual = store::actuals(tx, &year).await?;
    let none = vec![Decimal::ZERO; year.periods.len()];
    let mut accounts = Vec::new();
    let mut by_period: Vec<Vec<Cell>> = vec![Vec::new(); range.len()];
    for account in store::budgeted(tx).await? {
        let budget = budgeted.get(&account.account_id);
        let moved = actual.get(&account.account_id);
        let cells: Vec<Cell> = range
            .clone()
            .map(|i| {
                let actual = account.kind.natural(moved.unwrap_or(&none)[i]);
                Cell::new(account.kind, budget.unwrap_or(&none)[i], actual)
            })
            .collect();
        let empty = |c: &Cell| c.budget.is_zero() && c.actual.is_zero();
        if budget.is_none() && cells.iter().all(empty) {
            continue;
        }
        for (period, cell) in by_period.iter_mut().zip(&cells) {
            period.push(*cell);
        }
        let mut shown = cells_json(account.kind, &cells);
        shown["account_id"] = json!(account.account_id);
        shown["account_number"] = json!(account.number);
        shown["account_name"] = json!(account.name);
        shown["account_type"] = json!(account.kind.as_str());
        accounts.push(shown);
    }
    let of = |kind: Kind| -> Vec<Cell> {
        by_period
            .iter()
            .map(|cells| total(kind, cells.iter().copied().filter(|c| c.kind == kind)))
            .collect()
    };
    let (revenue, expense) = (of(Kind::Revenue), of(Kind::Expense));
    let nets: Vec<Cell> = revenue
        .iter()
        .zip(&expense)
        .map(|(r, e)| net(*r, *e))
        .collect();
    let periods = &year.periods[range];
    Ok(json!({
        "budget_id": budget["budget_id"], "name": budget["name"], "revision": revision,
        "latest_revision": budget["revision"], "status": budget["status"],
        "currency": budget["currency"], "fiscal_year": year.code,
        "start": periods.first().map(|p| p.start.clone()),
        "end": periods.last().map(|p| p.end.clone()),
        "periods": periods_json(periods),
        "accounts": accounts,
        "totals": {
            "revenue": cells_json(Kind::Revenue, &revenue),
            "expense": cells_json(Kind::Expense, &expense),
            "net": cells_json(Kind::Revenue, &nets),
        },
    }))
}

fn cells_json(kind: Kind, cells: &[Cell]) -> Value {
    json!({
        "periods": cells.iter().map(Cell::to_json).collect::<Vec<_>>(),
        "total": total(kind, cells.iter().copied()).to_json(),
    })
}

/// `reporting/budget_prefill`: last year's income and spending as a first draft
/// for this year, period for period, optionally raised by a percentage.
pub async fn prefill(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    fiscal_year_id: Uuid,
    percent: Decimal,
) -> Result<Value, CommandError> {
    let in_range = percent >= -Decimal::ONE_HUNDRED && percent <= Decimal::ONE_THOUSAND;
    if percent.normalize().scale() > 4 || !in_range {
        return Err(CommandError::forbidden("uplift_out_of_range:-100:1000"));
    }
    let year = store::year(tx, entity_id, fiscal_year_id).await?;
    let before = store::year_before(tx, entity_id, fiscal_year_id)
        .await?
        .ok_or_else(|| CommandError::forbidden("no_prior_fiscal_year"))?;
    let actual = store::actuals(tx, &before).await?;
    let mut rows = table(store::budgeted(tx).await?, actual);
    for row in &mut rows {
        let kind = row.account.kind;
        let mut amounts: Vec<Decimal> = row
            .amounts
            .iter()
            .map(|movement| uplift(kind.natural(*movement), percent))
            .collect();
        // Years are cut into periods alike; if one is not, the rest stay zero.
        amounts.resize(year.periods.len(), Decimal::ZERO);
        row.amounts = amounts;
    }
    rows.retain(|r| r.amounts.iter().any(|a| !a.is_zero()));
    let mut grid = grid_json(&year.periods, &rows);
    grid["from_fiscal_year"] = json!(before.code);
    grid["account_limit"] = json!(MAX_ACCOUNTS);
    Ok(grid)
}

/// `reporting/preview_budget`: the totals of a grid that is not saved, after the
/// checks saving it would make.
pub async fn preview(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    fiscal_year_id: Uuid,
    lines: Vec<Line>,
) -> Result<Value, CommandError> {
    let year = store::year(tx, entity_id, fiscal_year_id).await?;
    check_lines(&lines, year.periods.len())?;
    let accounts = store::budgeted(tx).await?;
    check_accounts(&lines, &accounts)?;
    let amounts: Grid = lines
        .into_iter()
        .map(|l| (l.account_id.to_string(), l.amounts))
        .collect();
    Ok(grid_json(&year.periods, &table(accounts, amounts)))
}

/// `reporting/preview_budget_import`: every row of a CSV, classified.
pub async fn preview_import(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    fiscal_year_id: Uuid,
    csv: &str,
) -> Result<Value, CommandError> {
    let year = store::year(tx, entity_id, fiscal_year_id).await?;
    let chart: HashMap<String, import::Known> = store::chart(tx).await?.into_iter().collect();
    Ok(import::preview(csv, &year.periods, &chart))
}
