//! Budgets for income and spending, and how the books compare with them (spec
//! suite-docs-email-reports, section 11).
//!
//! A budget belongs to one fiscal year of the company's primary book and holds
//! one amount for each revenue or expense account and fiscal period, in the
//! functional currency and in the account's natural sign: income as income,
//! spending as spending. Every change is a whole new revision; earlier ones stay
//! as they were.
//!
//! [`variance`] is the arithmetic, [`import`] reads a CSV, [`store`] is the SQL
//! and [`service`] the commands and reads.

pub mod import;
pub mod service;
pub mod store;
pub mod variance;

use std::collections::HashSet;

use rust_decimal::Decimal;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::finance::commands::digest::sha256_hex;
use crate::finance::commands::error::CommandError;
use crate::render::format_money;

use self::variance::Kind;

/// The most accounts one budget holds: the API's array limit.
pub const MAX_ACCOUNTS: usize = 100;
const MAX_NAME: usize = 120;
/// Far beyond any real figure, and small enough that every total stays exact.
const MAX_AMOUNT: i64 = 1_000_000_000_000_000_000;

/// One account's amounts, one for each period of the year, in order.
#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    pub account_id: Uuid,
    pub amounts: Vec<Decimal>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Period {
    pub period_id: String,
    pub seq: i64,
    pub name: String,
    pub start: String,
    /// The last day.
    pub end: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Year {
    pub fiscal_year_id: String,
    pub book_id: Uuid,
    pub code: String,
    pub periods: Vec<Period>,
}

/// A revenue or expense account.
#[derive(Debug, Clone, PartialEq)]
pub struct Account {
    pub account_id: String,
    pub number: String,
    pub name: String,
    pub kind: Kind,
}

/// One row of a budget on screen.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub account: Account,
    pub amounts: Vec<Decimal>,
}

fn budget_name(raw: &str) -> Result<String, CommandError> {
    let name = raw.trim();
    if name.is_empty() || name.chars().count() > MAX_NAME {
        return Err(CommandError::forbidden("budget_name_invalid"));
    }
    Ok(name.to_string())
}

/// What a set of lines must be before anything is looked up.
fn check_lines(lines: &[Line], periods: usize) -> Result<(), CommandError> {
    let refuse = |why: String| Err(CommandError::forbidden(why));
    if lines.is_empty() {
        return refuse("budget_needs_a_line".into());
    }
    if lines.len() > MAX_ACCOUNTS {
        return refuse(format!("budget_too_many_accounts:max:{MAX_ACCOUNTS}"));
    }
    let mut seen = HashSet::new();
    for line in lines {
        if !seen.insert(line.account_id) {
            return refuse(format!("budget_account_twice:{}", line.account_id));
        }
        if line.amounts.len() != periods {
            return refuse(format!("budget_needs_one_amount_per_period:{periods}"));
        }
        if line.amounts.iter().any(|a| !is_amount(a)) {
            return refuse("budget_amount_invalid".into());
        }
    }
    Ok(())
}

/// At most four fractional digits, and small enough to add up exactly.
fn is_amount(amount: &Decimal) -> bool {
    amount.normalize().scale() <= 4 && amount.abs() < Decimal::from(MAX_AMOUNT)
}

/// The same lines always give the same digest, in whatever order they come.
pub fn lines_digest(lines: &[Line], periods: &[Period]) -> String {
    let mut parts: Vec<String> = lines
        .iter()
        .flat_map(|line| {
            line.amounts.iter().zip(periods).map(|(amount, period)| {
                format!(
                    "{}:{}:{}\n",
                    line.account_id,
                    period.period_id,
                    format_money(amount)
                )
            })
        })
        .collect();
    parts.sort_unstable();
    sha256_hex(&parts.concat())
}

fn periods_json(periods: &[Period]) -> Vec<Value> {
    periods
        .iter()
        .map(|p| {
            json!({"period_id": p.period_id, "seq": p.seq, "name": p.name,
                   "start": p.start, "end": p.end})
        })
        .collect()
}

fn amounts_json(amounts: &[Decimal]) -> Value {
    json!({
        "amounts": amounts.iter().map(format_money).collect::<Vec<_>>(),
        "total": format_money(&amounts.iter().sum::<Decimal>()),
    })
}

/// A budget as a grid: periods across, accounts down, with every total worked
/// out here so that no client adds money.
fn grid_json(periods: &[Period], rows: &[Row]) -> Value {
    let sum = |kind: Kind| -> Vec<Decimal> {
        let of_kind = || rows.iter().filter(move |r| r.account.kind == kind);
        (0..periods.len())
            .map(|i| of_kind().map(|r| r.amounts[i]).sum())
            .collect()
    };
    let (revenue, expense) = (sum(Kind::Revenue), sum(Kind::Expense));
    let net: Vec<Decimal> = revenue.iter().zip(&expense).map(|(r, e)| r - e).collect();
    let lines: Vec<Value> = rows
        .iter()
        .map(|r| {
            let mut line = amounts_json(&r.amounts);
            line["account_id"] = json!(r.account.account_id);
            line["account_number"] = json!(r.account.number);
            line["account_name"] = json!(r.account.name);
            line["account_type"] = json!(r.account.kind.as_str());
            line
        })
        .collect();
    json!({
        "periods": periods_json(periods),
        "lines": lines,
        "totals": {
            "revenue": amounts_json(&revenue),
            "expense": amounts_json(&expense),
            "net": amounts_json(&net),
        },
    })
}
