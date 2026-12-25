//! Reading a budget from a CSV file (requirement 11.4): one row for each
//! account, one column for each period. Nothing is saved; the preview says what
//! every row would be, and gives the good ones back as lines for the grid.

use std::collections::{HashMap, HashSet};

use rust_decimal::Decimal;
use serde_json::{json, Value};

use super::{is_amount, Account, Period};
use crate::finance::accounts::import::{column_key, records, MAX_BYTES};
use crate::render::format_money;

/// An account number as the chart knows it.
pub enum Known {
    Budgeted(Account),
    /// On the balance sheet, so it has no budget.
    BalanceSheet,
}

/// Whether a heading names a period: its own name (`2026-04`), or its month
/// (`Apr 2026`, `April 2026`, `Apr-26`), as spreadsheets write it back.
fn names_period(heading: &str, period: &Period) -> bool {
    let key = column_key(heading);
    let month = chrono::NaiveDate::parse_from_str(&period.start, "%Y-%m-%d").ok();
    let written = |format: &str| month.map(|d| column_key(&d.format(format).to_string()));
    key == column_key(&period.name)
        || ["%Y-%m", "%b %Y", "%B %Y", "%b %y"]
            .iter()
            .any(|format| written(format).as_deref() == Some(key.as_str()))
}

fn unreadable(problems: Vec<String>) -> Value {
    json!({"file_problems": problems, "ignored_columns": [], "rows": [], "lines": [],
           "counts": {"add": 0, "invalid": 0}, "can_apply": false})
}

/// An amount as a person types it, blank for nothing.
fn amount(cell: &str) -> Option<Decimal> {
    let cell = cell.trim();
    if cell.is_empty() {
        return Some(Decimal::ZERO);
    }
    let plain = cell.strip_prefix('-').unwrap_or(cell);
    let digits = plain.bytes().all(|b| b.is_ascii_digit() || b == b'.');
    let amount: Decimal = cell.parse().ok().filter(|_| digits)?;
    is_amount(&amount).then_some(amount)
}

/// Every row of the file with what it would be: `add`, or `invalid` and why.
pub fn preview(csv: &str, periods: &[Period], chart: &HashMap<String, Known>) -> Value {
    if csv.len() > MAX_BYTES {
        return unreadable(vec![format!(
            "The file is larger than {} KB.",
            MAX_BYTES / 1000
        )]);
    }
    let records = match records(csv) {
        Ok(records) => records,
        Err(row) => {
            return unreadable(vec![format!("Row {row} has a quote that is never closed.")])
        }
    };
    let blank = |record: &[String]| record.iter().all(|f| f.trim().is_empty());
    let Some(top) = records.iter().position(|r| !blank(r)) else {
        return unreadable(vec!["The file is empty.".into()]);
    };
    let (mut number, mut of_period) = (None, vec![None; periods.len()]);
    let (mut ignored, mut problems) = (Vec::new(), Vec::new());
    for (index, heading) in records[top].iter().enumerate() {
        let period = periods.iter().position(|p| names_period(heading, p));
        let slot = match (column_key(heading).as_str(), period) {
            (_, Some(at)) => &mut of_period[at],
            ("code" | "number" | "account" | "account code" | "account number", _) => &mut number,
            ("", _) => continue,
            _ => {
                ignored.push(heading.trim().to_string());
                continue;
            }
        };
        if slot.replace(index).is_some() {
            problems.push(format!(
                "The file has more than one \"{}\" column.",
                heading.trim()
            ));
        }
    }
    if number.is_none() {
        problems.push("The file needs a column named Account number.".into());
    }
    for (period, column) in periods.iter().zip(&of_period) {
        if column.is_none() {
            problems.push(format!("The file needs a column named {}.", period.name));
        }
    }
    let (Some(number), true) = (number, problems.is_empty()) else {
        return unreadable(problems);
    };

    let (mut rows, mut lines, mut seen) = (Vec::new(), Vec::new(), HashSet::new());
    for (index, record) in records.iter().enumerate().skip(top + 1) {
        if blank(record) {
            continue;
        }
        let cell = |at: usize| record.get(at).map_or("", |f| f.trim());
        let code = cell(number);
        let amounts: Vec<Option<Decimal>> = of_period
            .iter()
            .map(|column| amount(column.map_or("", cell)))
            .collect();
        let bad = amounts.iter().position(Option::is_none);
        let (account, problem) = match chart.get(code) {
            _ if code.is_empty() => (None, Some("No account number.".to_string())),
            None => (None, Some("No account has this number.".to_string())),
            Some(Known::BalanceSheet) => (
                None,
                Some("Only revenue and expense accounts have a budget.".to_string()),
            ),
            Some(Known::Budgeted(account)) if !seen.insert(code.to_string()) => (
                Some(account),
                Some("This account is in the file twice.".to_string()),
            ),
            Some(Known::Budgeted(account)) => (
                Some(account),
                bad.map(|at| format!("The amount for {} is not a number.", periods[at].name)),
            ),
        };
        if let (Some(account), None) = (account, &problem) {
            lines.push(json!({
                "account_id": account.account_id,
                "amounts": amounts.iter().flatten().map(format_money).collect::<Vec<_>>(),
            }));
        }
        rows.push(json!({
            // The row as a spreadsheet numbers it: the first line is 1.
            "row": index + 1,
            "account_number": code,
            "account_id": account.map(|a| a.account_id.clone()),
            "account_name": account.map(|a| a.name.clone()),
            "action": if problem.is_some() { "invalid" } else { "add" },
            "problem": problem,
        }));
    }
    let mut file_problems = Vec::new();
    if rows.is_empty() {
        file_problems.push("The file has a header and no accounts.".to_string());
    }
    if lines.len() > super::MAX_ACCOUNTS {
        file_problems.push(format!(
            "The file has {} accounts; a budget holds {}.",
            lines.len(),
            super::MAX_ACCOUNTS
        ));
    }
    let invalid = rows.len() - lines.len();
    json!({
        "can_apply": invalid == 0 && file_problems.is_empty(),
        "file_problems": file_problems,
        "ignored_columns": ignored,
        "counts": {"add": lines.len(), "invalid": invalid},
        "rows": rows,
        "lines": lines,
    })
}

#[cfg(test)]
mod tests {
    use super::super::variance::Kind;
    use super::*;

    fn period(seq: i64, name: &str) -> Period {
        Period {
            period_id: format!("p{seq}"),
            seq,
            name: name.into(),
            start: format!("{name}-01"),
            end: format!("{name}-28"),
        }
    }

    fn chart() -> HashMap<String, Known> {
        let account = |number: &str, kind| {
            Known::Budgeted(Account {
                account_id: format!("id-{number}"),
                number: number.into(),
                name: format!("Account {number}"),
                kind,
            })
        };
        HashMap::from([
            ("4000".to_string(), account("4000", Kind::Revenue)),
            ("6000".to_string(), account("6000", Kind::Expense)),
            ("6100".to_string(), account("6100", Kind::Expense)),
            ("1000".to_string(), Known::BalanceSheet),
        ])
    }

    #[test]
    fn every_row_is_classified_and_good_ones_become_lines() {
        let periods = [period(1, "2026-04"), period(2, "2026-05")];
        let csv = "\u{feff}Account number,Name,May 2026,Apr-26\r\n\
                   4000,Sales,20.5,10\r\n\
                   6000,Rent,,-3.1234\r\n\
                   6000,Rent again,1,1\r\n\
                   1000,Bank,1,1\r\n\
                   9999,Nothing,1,1\r\n\
                   6100,Phone,\"1,000\",1\r\n";
        let preview = preview(csv, &periods, &chart());
        assert_eq!(preview["counts"], json!({"add": 2, "invalid": 4}));
        assert_eq!(preview["can_apply"], false);
        assert_eq!(preview["ignored_columns"], json!(["Name"]));
        assert_eq!(
            preview["lines"],
            json!([
                {"account_id": "id-4000", "amounts": ["10.0000", "20.5000"]},
                {"account_id": "id-6000", "amounts": ["-3.1234", "0.0000"]},
            ])
        );
        let problems: Vec<&str> = preview["rows"].as_array().unwrap()[2..]
            .iter()
            .map(|r| r["problem"].as_str().unwrap())
            .collect();
        assert_eq!(
            problems,
            vec![
                "This account is in the file twice.",
                "Only revenue and expense accounts have a budget.",
                "No account has this number.",
                "The amount for 2026-05 is not a number.",
            ]
        );
    }

    #[test]
    fn a_file_without_its_columns_says_which_are_missing() {
        let periods = [period(1, "2026-04"), period(2, "2026-05")];
        let preview = preview("Name,2026-04\nSales,1\n", &periods, &chart());
        assert_eq!(
            preview["file_problems"],
            json!([
                "The file needs a column named Account number.",
                "The file needs a column named 2026-05.",
            ])
        );
        assert_eq!(preview["can_apply"], false);
    }

    #[test]
    fn only_plain_exact_amounts_are_taken() {
        for bad in ["1e5", "+1", "1_000", "12.34567", "abc", "1.2.3", "--1", "-"] {
            assert_eq!(amount(bad), None, "{bad}");
        }
        assert_eq!(amount(" 12.5 "), Some(Decimal::new(125, 1)));
        assert_eq!(amount(""), Some(Decimal::ZERO));
    }
}
