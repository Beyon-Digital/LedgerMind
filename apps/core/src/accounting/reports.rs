//! Financial reporting — pure aggregation over fetched rows.
//!
//! All math is `Decimal`-only and every output crosses the boundary via
//! `render::format_money` (Req 2.x). SQL reads live in `service.rs`; the
//! functions here take plain row data so property tests never need a
//! database.

use rust_decimal::Decimal;
use std::str::FromStr;

use crate::render;

use super::types::*;

/// One aggregated account row feeding report construction: `(id, number,
/// name, type, debit_total, credit_total, net_balance)` — `net` for a trial
/// balance is `debit − credit`; for balance-sheet sections it is the stored
/// `current_balance`.
#[derive(Debug, Clone, PartialEq)]
pub struct AccountTotals {
    pub account_id: String,
    pub account_number: String,
    pub account_name: String,
    pub account_type: String,
    pub debit_total: Decimal,
    pub credit_total: Decimal,
    pub net_balance: Decimal,
}

fn to_row(t: &AccountTotals) -> ReportRow {
    ReportRow {
        account_id: t.account_id.clone(),
        account_number: t.account_number.clone(),
        account_name: t.account_name.clone(),
        account_type: t.account_type.clone(),
        debit_total: render::format_money(&t.debit_total),
        credit_total: render::format_money(&t.credit_total),
        net_balance: render::format_money(&t.net_balance),
    }
}

fn section(name: &str, mut rows: Vec<ReportRow>, total: Decimal) -> ReportSection {
    rows.sort_by(|a, b| a.account_number.cmp(&b.account_number));
    ReportSection {
        name: name.to_string(),
        rows,
        total: render::format_money(&total),
    }
}

/// Build the trial balance: one row per account, a balanced totals row.
pub fn trial_balance(
    accounts: &[AccountTotals],
    start: Option<String>,
    end: Option<String>,
) -> TrialBalance {
    let mut rows: Vec<ReportRow> = accounts.iter().map(to_row).collect();
    rows.sort_by(|a, b| a.account_number.cmp(&b.account_number));
    let total_debits = sum_decimals(accounts.iter().map(|a| &a.debit_total));
    let total_credits = sum_decimals(accounts.iter().map(|a| &a.credit_total));
    TrialBalance {
        start,
        end,
        rows,
        total_debits: render::format_money(&total_debits),
        total_credits: render::format_money(&total_credits),
        balanced: total_debits == total_credits,
    }
}

/// Sign convention for activity statements: revenue/expense activity is
/// reported credit-positive for revenue (credit − debit) and debit-positive
/// for expenses (debit − credit) so a healthy P&L reads naturally.
fn activity_net(account_type: &str, debit: Decimal, credit: Decimal) -> Decimal {
    match account_type {
        "REVENUE" => credit - debit,
        _ => debit - credit,
    }
}

/// Build the income statement: REVENUE and EXPENSE sections + net income.
pub fn income_statement(
    accounts: &[AccountTotals],
    start: Option<String>,
    end: Option<String>,
) -> IncomeStatement {
    let mut revenue_rows = Vec::new();
    let mut expense_rows = Vec::new();
    let mut revenue_total = Decimal::ZERO;
    let mut expense_total = Decimal::ZERO;
    for a in accounts {
        let net = activity_net(&a.account_type, a.debit_total, a.credit_total);
        let row = ReportRow {
            net_balance: render::format_money(&net),
            ..to_row(a)
        };
        match a.account_type.as_str() {
            "REVENUE" => {
                revenue_total += net;
                revenue_rows.push(row);
            }
            "EXPENSE" => {
                expense_total += net;
                expense_rows.push(row);
            }
            _ => {}
        }
    }
    IncomeStatement {
        start,
        end,
        revenue: section("REVENUE", revenue_rows, revenue_total),
        expenses: section("EXPENSES", expense_rows, expense_total),
        net_income: render::format_money(&(revenue_total - expense_total)),
    }
}

/// Build the balance sheet over cumulative balances (`net_balance` is the
/// stored `current_balance`; sign convention: assets debit-positive,
/// liabilities/equity credit-positive ⇒ totals read naturally).
pub fn balance_sheet(accounts: &[AccountTotals], as_of: Option<String>) -> BalanceSheet {
    let mut asset_rows = Vec::new();
    let mut liability_rows = Vec::new();
    let mut equity_rows = Vec::new();
    let mut assets = Decimal::ZERO;
    let mut liabilities = Decimal::ZERO;
    let mut equity = Decimal::ZERO;
    for a in accounts {
        let signed = match a.account_type.as_str() {
            "ASSET" => a.net_balance,
            "LIABILITY" | "EQUITY" => -a.net_balance,
            _ => continue,
        };
        let row = ReportRow {
            net_balance: render::format_money(&signed),
            ..to_row(a)
        };
        match a.account_type.as_str() {
            "ASSET" => {
                assets += signed;
                asset_rows.push(row);
            }
            "LIABILITY" => {
                liabilities += signed;
                liability_rows.push(row);
            }
            "EQUITY" => {
                equity += signed;
                equity_rows.push(row);
            }
            _ => {}
        }
    }
    // Profit that has not been closed to equity yet. Revenue and expense
    // accounts are not part of the sheet, so without this line a business with
    // any profit or loss shows a sheet that does not balance until a closing
    // entry exists. Credit-positive: revenue (a credit balance) adds, expense
    // (a debit balance) subtracts. A posted closing journal is deliberately not
    // required (it would zero that period's income statement); once the profit
    // is closed into an equity account this line is zero.
    let unclosed: Decimal = accounts
        .iter()
        .filter(|a| matches!(a.account_type.as_str(), "REVENUE" | "EXPENSE"))
        .map(|a| -a.net_balance)
        .sum();
    if !unclosed.is_zero() {
        equity += unclosed;
        equity_rows.push(ReportRow {
            account_id: String::new(),
            account_number: String::new(),
            account_name: "Earnings not yet closed to equity".to_string(),
            account_type: "EQUITY".to_string(),
            debit_total: render::format_money(&Decimal::ZERO),
            credit_total: render::format_money(&Decimal::ZERO),
            net_balance: render::format_money(&unclosed),
        });
    }
    let liab_plus_eq = liabilities + equity;
    BalanceSheet {
        as_of,
        assets: section("ASSETS", asset_rows, assets),
        liabilities: section("LIABILITIES", liability_rows, liabilities),
        equity: section("EQUITY", equity_rows, equity),
        liabilities_plus_equity: render::format_money(&liab_plus_eq),
        balanced: assets == liab_plus_eq,
    }
}

/// A general-ledger entry as fetched (pre-running-balance).
#[derive(Debug, Clone, PartialEq)]
pub struct LedgerLine {
    pub id: String,
    pub journal_entry_id: String,
    pub posted_at: String,
    pub description: String,
    pub debit_amount: Decimal,
    pub credit_amount: Decimal,
}

/// Attach the running balance to ordered entries; `opening` is the balance
/// carried into the period (computed from rows before `start`).
pub fn general_ledger(
    account_number: &str,
    account_name: &str,
    account_type: &str,
    opening: Decimal,
    lines: &[LedgerLine],
) -> GeneralLedger {
    let mut running = opening;
    let mut rows = Vec::with_capacity(lines.len());
    for line in lines {
        running += line.debit_amount - line.credit_amount;
        rows.push(GeneralLedgerRow {
            id: line.id.clone(),
            journal_entry_id: line.journal_entry_id.clone(),
            posted_at: line.posted_at.clone(),
            description: line.description.clone(),
            debit_amount: render::format_money(&line.debit_amount),
            credit_amount: render::format_money(&line.credit_amount),
            running_balance: render::format_money(&running),
        });
    }
    GeneralLedger {
        account_number: account_number.to_string(),
        account_name: account_name.to_string(),
        account_type: account_type.to_string(),
        opening_balance: render::format_money(&opening),
        closing_balance: render::format_money(&running),
        rows,
    }
}

/// Parse a `YYYY-MM-DD` bound to a `DateTime<Utc>` for SQL filtering —
/// `start` at 00:00:00 UTC, `end` at 23:59:59.999999 UTC.
pub fn parse_date_bound(
    raw: &str,
    end_of_day: bool,
) -> Result<chrono::DateTime<chrono::Utc>, String> {
    let date = chrono::NaiveDate::parse_from_str(raw.trim(), "%Y-%m-%d")
        .map_err(|_| format!("malformed date {raw:?}; expected YYYY-MM-DD"))?;
    let time = if end_of_day {
        chrono::NaiveTime::from_hms_micro_opt(23, 59, 59, 999_999)
    } else {
        chrono::NaiveTime::MIN.into()
    };
    Ok(date.and_time(time.unwrap_or_default()).and_utc())
}

/// Parse a decimal text column into `Decimal` (storage decode helper).
pub fn decimal_from_text(text: &str) -> Decimal {
    Decimal::from_str(text).unwrap_or(Decimal::ZERO)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn totals(ty: &str, debit: &str, credit: &str) -> AccountTotals {
        AccountTotals {
            account_id: "id".to_string(),
            account_number: format!("n-{ty}"),
            account_name: ty.to_string(),
            account_type: ty.to_string(),
            debit_total: Decimal::from_str(debit).unwrap(),
            credit_total: Decimal::from_str(credit).unwrap(),
            net_balance: Decimal::from_str(debit).unwrap() - Decimal::from_str(credit).unwrap(),
        }
    }

    #[test]
    // Validates: Requirements 2.1
    fn trial_balance_balances_and_totals() {
        let rows = vec![totals("ASSET", "100", "0"), totals("REVENUE", "0", "100")];
        let tb = trial_balance(&rows, None, None);
        assert!(tb.balanced);
        assert_eq!(tb.total_debits, "100.0000");
        assert_eq!(tb.total_credits, "100.0000");
    }

    #[test]
    // Validates: Requirements 2.2
    fn income_statement_signs_and_net() {
        let rows = vec![
            totals("REVENUE", "0", "500"),
            totals("EXPENSE", "300", "0"),
            totals("ASSET", "200", "0"), // excluded
        ];
        let is = income_statement(&rows, None, None);
        assert_eq!(is.revenue.total, "500.0000");
        assert_eq!(is.expenses.total, "300.0000");
        assert_eq!(is.net_income, "200.0000");
        assert_eq!(is.revenue.rows.len() + is.expenses.rows.len(), 2);
    }

    #[test]
    // Validates: Requirements 2.2
    fn balance_sheet_groups_and_balances() {
        let asset = totals("ASSET", "400", "0");
        let liab = AccountTotals {
            net_balance: Decimal::from_str("-150").unwrap(), // credit balance stored negative
            ..totals("LIABILITY", "0", "150")
        };
        let eq = AccountTotals {
            net_balance: Decimal::from_str("-250").unwrap(),
            ..totals("EQUITY", "0", "250")
        };
        let bs = balance_sheet(&[asset, liab, eq], None);
        assert_eq!(bs.assets.total, "400.0000");
        assert_eq!(bs.liabilities.total, "150.0000");
        assert_eq!(bs.equity.total, "250.0000");
        assert!(bs.balanced);
    }

    #[test]
    fn balance_sheet_balances_with_profit_not_yet_closed_to_equity() {
        // 500 revenue earned in cash, 300 of expense paid in cash: cash is 200.
        let asset = AccountTotals {
            net_balance: Decimal::from_str("200").unwrap(),
            ..totals("ASSET", "500", "300")
        };
        let revenue = totals("REVENUE", "0", "500");
        let expense = totals("EXPENSE", "300", "0");
        let bs = balance_sheet(&[asset, revenue, expense], None);
        assert_eq!(bs.assets.total, "200.0000");
        assert_eq!(bs.equity.total, "200.0000");
        assert!(bs.balanced, "assets equal liabilities plus equity");
        assert_eq!(bs.equity.rows.len(), 1);
        assert_eq!(
            bs.equity.rows[0].account_name,
            "Earnings not yet closed to equity"
        );
        assert_eq!(bs.equity.rows[0].net_balance, "200.0000");
    }

    #[test]
    fn a_loss_reduces_equity_and_no_line_appears_without_activity() {
        let asset = AccountTotals {
            net_balance: Decimal::from_str("-50").unwrap(),
            ..totals("ASSET", "0", "50")
        };
        let loss = totals("EXPENSE", "50", "0");
        let bs = balance_sheet(&[asset, loss], None);
        assert_eq!(bs.equity.total, "-50.0000");
        assert!(bs.balanced);
        let quiet = balance_sheet(
            &[totals("ASSET", "400", "0"), totals("EQUITY", "0", "400")],
            None,
        );
        assert!(quiet
            .equity
            .rows
            .iter()
            .all(|r| r.account_name != "Earnings not yet closed to equity"));
    }

    #[test]
    // Validates: Requirements 2.3
    fn running_balance_walks_entries() {
        let lines = vec![
            LedgerLine {
                id: "1".into(),
                journal_entry_id: "j1".into(),
                posted_at: "t1".into(),
                description: "in".into(),
                debit_amount: Decimal::from_str("100").unwrap(),
                credit_amount: Decimal::ZERO,
            },
            LedgerLine {
                id: "2".into(),
                journal_entry_id: "j2".into(),
                posted_at: "t2".into(),
                description: "out".into(),
                debit_amount: Decimal::ZERO,
                credit_amount: Decimal::from_str("30").unwrap(),
            },
        ];
        let gl = general_ledger("1000", "Cash", "ASSET", Decimal::ZERO, &lines);
        assert_eq!(gl.rows[0].running_balance, "100.0000");
        assert_eq!(gl.rows[1].running_balance, "70.0000");
        assert_eq!(gl.closing_balance, "70.0000");
        assert_eq!(gl.opening_balance, "0.0000");
    }

    #[test]
    // Validates: Requirements 2.4
    fn date_bounds_parse() {
        let s = parse_date_bound("2026-01-01", false).unwrap();
        assert_eq!(s.format("%H:%M:%S").to_string(), "00:00:00");
        let e = parse_date_bound("2026-12-31", true).unwrap();
        assert_eq!(e.format("%H:%M:%S").to_string(), "23:59:59");
        assert!(parse_date_bound("31-12-2026", false).is_err());
        assert!(parse_date_bound("2026-13-01", false).is_err());
    }
}
