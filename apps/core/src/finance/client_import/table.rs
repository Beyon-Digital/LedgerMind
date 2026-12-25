//! Exports that are tables: CSV, tab-separated text, or the first sheet of an
//! Excel workbook.
//!
//! No vendor publishes the headings of its exports, so nothing here relies on
//! one. [`look`] finds the heading row and suggests which column is which from
//! spellings we have seen; a person confirms or corrects that; [`read`] then
//! uses the columns the person confirmed. An amount or a date that cannot be
//! read for certain is a problem with its row, never a guess.

use std::collections::BTreeMap;
use std::str::FromStr;

use chrono::{Datelike, Duration, NaiveDate};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use super::{
    fold, some, Kind, Read, Role, Side, SourceAccount, SourceBalance, SourceItem, SourceParty,
    Staged,
};

/// Cells as text, row by row; row 1 of the file is index 0.
pub type Grid = Vec<Vec<String>>;

const MAX_ROWS: usize = 60_000;
/// Most cells, counted before a text table is split into them.
const MAX_CELLS: usize = 3_000_000;
/// Rows looked at for the heading row: reports start with a title block.
const TITLE_ROWS: usize = 20;
/// Problems and skipped rows kept as words; the rest are counted.
const MAX_WORDS: usize = 200;

/// A column a file can have. The names are what the client sends and shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Field {
    Number,
    Name,
    Type,
    Debit,
    Credit,
    Balance,
    Party,
    Reference,
    Date,
    DueDate,
    Amount,
    Currency,
    Email,
    Phone,
    Gstin,
    TaxNumber,
    Street,
    City,
    Region,
    PostalCode,
    Country,
    Notes,
}

/// The columns a file of this role can have, best spelling first. Lower case,
/// single spaces. Suggestions only.
fn spellings(role: Role) -> &'static [(Field, &'static [&'static str])] {
    use Field::*;
    const NUMBER: &[&str] = &[
        "account number",
        "account code",
        "account no",
        "account #",
        "number",
        "code",
        "no.",
        "acct no",
    ];
    const CONTACT: &[(Field, &[&str])] = &[
        (
            Name,
            &[
                "display name",
                "contact name",
                "customer name",
                "vendor name",
                "customer full name",
                "vendor full name",
                "supplier name",
                "customer",
                "vendor",
                "supplier",
                "name",
                "company name",
                "company",
                "ledger name",
                "particulars",
            ],
        ),
        (
            Email,
            &[
                "emailid",
                "email id",
                "email address",
                "main email",
                "email",
                "e-mail",
            ],
        ),
        (
            Phone,
            &[
                "phone",
                "phone numbers",
                "phone number",
                "main phone",
                "mobilephone",
                "mobile phone",
                "mobile",
                "phone no.",
                "phone no",
            ],
        ),
        (
            Gstin,
            &[
                "gst identification number (gstin)",
                "gstin/uin",
                "gstin",
                "gst no",
            ],
        ),
        (
            TaxNumber,
            &[
                "tax id",
                "tax registration number",
                "tax number",
                "vat number",
            ],
        ),
        (
            Street,
            &[
                "billing address",
                "billing street",
                "bill address",
                "address",
                "street",
            ],
        ),
        (City, &["billing city", "city"]),
        (
            Region,
            &["billing state", "state", "state name", "province"],
        ),
        (
            PostalCode,
            &[
                "billing code",
                "billing zip",
                "zip",
                "zip code",
                "postal code",
                "pincode",
                "pin code",
            ],
        ),
        (Country, &["billing country", "country"]),
        (Currency, &["currency code", "currency"]),
        (Notes, &["notes"]),
    ];
    match role {
        Role::Masters => &[],
        Role::Accounts => &[
            (
                Name,
                &[
                    "account name",
                    "full name",
                    "account",
                    "name",
                    "ledger name",
                ],
            ),
            (Number, NUMBER),
            (
                Type,
                &["account type", "type", "group", "under", "category"],
            ),
        ],
        Role::TrialBalance => &[
            (
                Name,
                &[
                    "account name",
                    "account",
                    "full name",
                    "name",
                    "particulars",
                    "ledger name",
                ],
            ),
            (Number, NUMBER),
            (
                Debit,
                &["debit", "net debit", "closing debit", "debit balance", "dr"],
            ),
            (
                Credit,
                &[
                    "credit",
                    "net credit",
                    "closing credit",
                    "credit balance",
                    "cr",
                ],
            ),
            (
                Balance,
                &["closing balance", "balance", "net balance", "amount"],
            ),
        ],
        Role::Customers | Role::Vendors => CONTACT,
        Role::OpenInvoices => &[
            (
                Party,
                &[
                    "customer name",
                    "customer full name",
                    "customer",
                    "client",
                    "party name",
                    "party's name",
                    "contact name",
                    "name",
                ],
            ),
            (
                Reference,
                &[
                    "invoice number",
                    "invoice#",
                    "invoice no",
                    "invoice no.",
                    "transaction number",
                    "num",
                    "no.",
                    "ref. no.",
                    "ref no",
                    "document number",
                    "number",
                ],
            ),
            (
                Date,
                &["invoice date", "transaction date", "date", "bill date"],
            ),
            (DueDate, &["due date", "due on"]),
            (
                Amount,
                &[
                    "balance due",
                    "open balance",
                    "balance",
                    "amount due",
                    "pending amount",
                    "outstanding",
                ],
            ),
            (Currency, &["currency code", "currency"]),
        ],
        Role::OpenBills => &[
            (
                Party,
                &[
                    "vendor name",
                    "vendor full name",
                    "supplier name",
                    "vendor",
                    "supplier",
                    "party name",
                    "party's name",
                    "contact name",
                    "name",
                ],
            ),
            (
                Reference,
                &[
                    "bill number",
                    "bill#",
                    "bill no",
                    "bill no.",
                    "transaction number",
                    "num",
                    "no.",
                    "ref. no.",
                    "ref no",
                    "document number",
                    "number",
                ],
            ),
            (Date, &["bill date", "transaction date", "date"]),
            (DueDate, &["due date", "due on"]),
            (
                Amount,
                &[
                    "balance due",
                    "open balance",
                    "balance",
                    "amount due",
                    "pending amount",
                    "outstanding",
                ],
            ),
            (Currency, &["currency code", "currency"]),
        ],
    }
}

/// The columns a file of this role can have, for a screen to offer.
pub fn fields(role: Role) -> Vec<Field> {
    spellings(role).iter().map(|(field, _)| *field).collect()
}

/// What is missing before the columns can be used, in words.
pub fn missing(role: Role, columns: &BTreeMap<Field, usize>) -> Vec<&'static str> {
    let has = |field: Field| columns.contains_key(&field);
    let mut out = Vec::new();
    match role {
        Role::Masters => {}
        Role::Accounts => {
            if !has(Field::Name) {
                out.push("Choose the column with the account's name.");
            }
            if !has(Field::Type) {
                out.push("Choose the column with the account's type.");
            }
        }
        Role::TrialBalance => {
            if !has(Field::Name) && !has(Field::Number) {
                out.push("Choose the column with the account's name or number.");
            }
            if has(Field::Debit) != has(Field::Credit) {
                out.push("Choose both the debit and the credit column.");
            } else if !has(Field::Debit) && !has(Field::Balance) {
                out.push("Choose the debit and credit columns, or the balance column.");
            }
        }
        Role::Customers | Role::Vendors => {
            if !has(Field::Name) {
                out.push("Choose the column with the name.");
            }
        }
        Role::OpenInvoices | Role::OpenBills => {
            if !has(Field::Date) {
                out.push("Choose the column with the date.");
            }
            if !has(Field::Amount) {
                out.push("Choose the column with the amount still open.");
            }
        }
    }
    out
}

/// Which of day and month is written first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DateOrder {
    Day,
    Month,
}

/// What a person set for one file.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    /// Column positions, from 0.
    #[serde(default)]
    pub columns: BTreeMap<Field, usize>,
    #[serde(default)]
    pub date_order: Option<DateOrder>,
    /// Tally: whether an amount below zero is a debit. Unset, it is.
    #[serde(default)]
    pub negative_is_debit: Option<bool>,
}

/// What was found in a table before a person confirms it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Layout {
    /// The heading row as a spreadsheet numbers it; 0 when there is none.
    pub heading_row: usize,
    pub headings: Vec<String>,
    /// The first rows under it, to check the suggestion against.
    pub sample: Vec<Vec<String>>,
    pub suggested: BTreeMap<Field, usize>,
    /// Suggested when the dates settle it.
    pub date_order: Option<DateOrder>,
}

fn heading(cell: &str) -> String {
    fold(cell.trim().trim_start_matches('*')).replace('_', " ")
}

/// Find the heading row and suggest the columns.
pub fn look(grid: &Grid, role: Role) -> Layout {
    let known = spellings(role);
    let score = |row: &Vec<String>| {
        known
            .iter()
            .filter(|(_, words)| row.iter().any(|c| words.contains(&heading(c).as_str())))
            .count()
    };
    let filled = |row: &Vec<String>| row.iter().filter(|c| !c.trim().is_empty()).count();
    // The row that names most columns; the first of equals. With no name we
    // know, the first row with two cells is offered.
    let mut best: Option<(usize, usize)> = None;
    for (index, row) in grid.iter().take(TITLE_ROWS).enumerate() {
        let points = score(row);
        if filled(row) >= 2 && best.is_none_or(|(_, most)| points > most) {
            best = Some((index, points));
        }
    }
    let Some((at, _)) = best else {
        return Layout::default();
    };
    let headings: Vec<String> = grid[at].iter().map(|c| c.trim().to_string()).collect();
    let folded: Vec<String> = headings.iter().map(|h| heading(h)).collect();
    let mut suggested = BTreeMap::new();
    for (field, words) in known {
        let found = words
            .iter()
            .find_map(|word| folded.iter().position(|h| h == word))
            .filter(|column| !suggested.values().any(|taken| taken == column));
        if let Some(column) = found {
            suggested.insert(*field, column);
        }
    }
    let dates: Vec<&str> = [Field::Date, Field::DueDate]
        .iter()
        .filter_map(|field| suggested.get(field))
        .flat_map(|column| {
            grid[at + 1..]
                .iter()
                .filter_map(move |row| row.get(*column).map(|c| c.trim()))
        })
        .collect();
    Layout {
        heading_row: at + 1,
        date_order: order_of(&dates),
        sample: grid[at + 1..]
            .iter()
            .filter(|row| filled(row) > 0)
            .take(5)
            .cloned()
            .collect(),
        headings,
        suggested,
    }
}

// ---------------------------------------------------------------------------
// Cells
// ---------------------------------------------------------------------------

fn digits(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit())
}

/// A whole number, plain or with western (`1,234,567`) or Indian (`12,34,567`)
/// grouping. `1,5` and `1.234,50` are neither.
fn grouped(whole: &str) -> Option<String> {
    if !whole.contains(',') {
        return digits(whole).then(|| whole.to_string());
    }
    let groups: Vec<&str> = whole.split(',').collect();
    let (last, rest) = groups.split_last()?;
    let (first, middle) = rest.split_first()?;
    let sized = |size: usize| middle.iter().all(|g| g.len() == size);
    let shaped = last.len() == 3
        && (1..=3).contains(&first.len())
        && (sized(3) || (sized(2) && first.len() <= 2));
    (shaped && groups.iter().all(|g| digits(g))).then(|| groups.concat())
}

/// A cell whose amount we cannot be certain of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NotAnAmount;

/// Read an amount exactly. `Ok(None)`: the cell is empty or a dash. `Err`: it
/// is not an amount we can be certain of.
///
/// Understood: a point for decimals, grouping commas, a currency sign or
/// three-letter code in front, a minus sign on either side, brackets for a
/// negative, and `Dr` (above zero) or `Cr` (below zero) after it.
pub fn amount(cell: &str) -> Result<Option<Decimal>, NotAnAmount> {
    let mut text: String = cell
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '\u{a0}')
        .collect();
    if text.is_empty() || text == "-" || text == "\u{2013}" {
        return Ok(None);
    }
    text = text.replace('\u{2212}', "-");
    let mut negative = false;
    let lower = text.to_ascii_lowercase();
    if let Some(side) = ["dr.", "cr.", "dr", "cr"]
        .iter()
        .find(|s| lower.ends_with(**s))
    {
        negative = side.starts_with('c');
        text.truncate(text.len() - side.len());
    }
    let mut flip = |text: &mut String, rest: Option<String>| {
        if let Some(rest) = rest {
            negative = !negative;
            *text = rest;
        }
    };
    let bracketed = text
        .strip_prefix('(')
        .and_then(|t| t.strip_suffix(')'))
        .map(str::to_string);
    flip(&mut text, bracketed);
    let minus = |t: &str| {
        t.strip_prefix('-')
            .or_else(|| t.strip_suffix('-'))
            .map(str::to_string)
    };
    let before = minus(&text);
    let signed_first = before.is_some();
    flip(&mut text, before);
    // A sign or a code in front: ₹, Rs., $, €, £, INR.
    let bare = text
        .trim_start_matches(|c: char| !c.is_ascii_digit() && !matches!(c, '-' | ',' | '.'))
        .to_string();
    let mark = &text[..text.len() - bare.len()];
    if mark.chars().count() > 3 {
        return Err(NotAnAmount);
    }
    text = if mark.eq_ignore_ascii_case("rs") {
        bare.strip_prefix('.').unwrap_or(&bare).to_string()
    } else {
        bare
    };
    if !signed_first {
        let after = minus(&text);
        flip(&mut text, after);
    }
    let (whole, part) = match text.split_once('.') {
        Some((whole, part)) if digits(part) => (whole, part),
        Some(_) => return Err(NotAnAmount),
        None => (text.as_str(), ""),
    };
    let whole = if whole.is_empty() && !part.is_empty() {
        "0".to_string()
    } else {
        grouped(whole).ok_or(NotAnAmount)?
    };
    let plain = if part.is_empty() {
        whole
    } else {
        format!("{whole}.{part}")
    };
    // `from_str_exact` refuses what it would have to round.
    let value = Decimal::from_str_exact(&plain).map_err(|_| NotAnAmount)?;
    if value.normalize().scale() > 4 || value >= Decimal::from(10_i128.pow(20)) {
        return Err(NotAnAmount);
    }
    Ok(Some(if negative { -value } else { value }))
}

const MONTHS: [&str; 12] = [
    "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
];

fn month(word: &str) -> Option<u32> {
    let word = word.to_lowercase();
    let long = [
        "january",
        "february",
        "march",
        "april",
        "may",
        "june",
        "july",
        "august",
        "september",
        "october",
        "november",
        "december",
    ];
    MONTHS
        .iter()
        .position(|m| *m == word)
        .or_else(|| long.iter().position(|m| *m == word))
        .or_else(|| (word == "sept").then_some(8))
        .map(|n| n as u32 + 1)
}

fn year(text: &str) -> Option<i32> {
    let value = i32::from_str(text).ok()?;
    match text.len() {
        4 => Some(value),
        2 => Some(2000 + value),
        _ => None,
    }
}

/// The parts of a date written with two numbers whose order is not known:
/// first, second, year.
fn parts(text: &str) -> Option<(u32, u32, i32)> {
    let pieces: Vec<&str> = text.split(['/', '-', '.']).collect();
    let [a, b, y] = pieces.as_slice() else {
        return None;
    };
    if !(digits(a) && digits(b) && digits(y)) || a.len() > 2 || b.len() > 2 {
        return None;
    }
    Some((a.parse().ok()?, b.parse().ok()?, year(y)?))
}

/// The order the dates themselves settle: one with a first number above 12 is
/// day first, one with a second above 12 is month first.
fn order_of(dates: &[&str]) -> Option<DateOrder> {
    let mut found = None;
    for (a, b, _) in dates.iter().filter_map(|d| parts(d)) {
        let says = match (a > 12, b > 12) {
            (true, false) => DateOrder::Day,
            (false, true) => DateOrder::Month,
            _ => continue,
        };
        if found.is_some_and(|f| f != says) {
            return None;
        }
        found = Some(says);
    }
    found
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BadDate {
    Unreadable,
    /// It could be two different days.
    WhichOrder,
}

/// Read a date. `Ok(None)`: the cell is empty.
///
/// Understood: `20260331`, `2026-03-31`, `31-Mar-2026`, `Mar 31, 2026`, an Excel
/// day number, and `31/03/2026` or `03/31/2026` when the order is known or the
/// numbers settle it.
pub fn date(cell: &str, order: Option<DateOrder>) -> Result<Option<NaiveDate>, BadDate> {
    let text = cell.trim();
    if text.is_empty() {
        return Ok(None);
    }
    let made = |y: i32, m: u32, d: u32| {
        NaiveDate::from_ymd_opt(y, m, d)
            .filter(|date| (1950..=2200).contains(&date.year()))
            .map(Some)
            .ok_or(BadDate::Unreadable)
    };
    if digits(text) {
        if text.len() == 8 {
            let n = |range: std::ops::Range<usize>| text[range].parse::<u32>().unwrap_or(0);
            return made(n(0..4) as i32, n(4..6), n(6..8));
        }
        // Excel counts days from 30 December 1899.
        let serial: i64 = text.parse().map_err(|_| BadDate::Unreadable)?;
        if text.len() == 5 && (18_264..=109_575).contains(&serial) {
            return NaiveDate::from_ymd_opt(1899, 12, 30)
                .and_then(|start| start.checked_add_signed(Duration::days(serial)))
                .map(Some)
                .ok_or(BadDate::Unreadable);
        }
        return Err(BadDate::Unreadable);
    }
    // 2026-03-31, perhaps with a time after it.
    if let Some(iso) = text.get(..10) {
        let pieces: Vec<&str> = iso.split('-').collect();
        if let [y, m, d] = pieces.as_slice() {
            if y.len() == 4 && [y, m, d].iter().all(|n| digits(n)) {
                let n = |text: &str| text.parse::<u32>().unwrap_or(0);
                return made(n(y) as i32, n(m), n(d));
            }
        }
    }
    // A time after the date does not matter.
    let day = text.split_whitespace().next().unwrap_or(text);
    if let Some((a, b, y)) = parts(day) {
        return match (order, a > 12, b > 12) {
            (_, true, true) => Err(BadDate::Unreadable),
            (Some(DateOrder::Month), true, _) | (Some(DateOrder::Day), _, true) => {
                Err(BadDate::Unreadable)
            }
            (Some(DateOrder::Day), _, _) | (None, true, false) => made(y, b, a),
            (Some(DateOrder::Month), _, _) | (None, false, true) => made(y, a, b),
            (None, false, false) if a == b => made(y, a, b),
            (None, false, false) => Err(BadDate::WhichOrder),
        };
    }
    let words: Vec<&str> = text
        .split(|c: char| c.is_whitespace() || matches!(c, '-' | '/' | ',' | '.'))
        .filter(|w| !w.is_empty())
        .collect();
    match words.as_slice() {
        [d, m, y] if digits(d) && digits(y) => match (month(m), year(y), d.parse()) {
            (Some(m), Some(y), Ok(d)) => made(y, m, d),
            _ => Err(BadDate::Unreadable),
        },
        [m, d, y] if digits(d) && digits(y) => match (month(m), year(y), d.parse()) {
            (Some(m), Some(y), Ok(d)) => made(y, m, d),
            _ => Err(BadDate::Unreadable),
        },
        _ => Err(BadDate::Unreadable),
    }
}

/// What an account's type means, when the word is one we know. Zoho Books lists
/// its types publicly; QuickBooks' and the rest are spellings we have seen.
pub fn kind_of(word: &str) -> (Option<Kind>, Option<Side>) {
    let word = fold(word).replace('_', " ");
    let kind = match word.as_str() {
        "accounts receivable"
        | "accounts receivable (a/r)"
        | "account receivable"
        | "a/r"
        | "sundry debtors"
        | "receivables" => return (Some(Kind::Asset), Some(Side::Receivable)),
        "accounts payable"
        | "accounts payable (a/p)"
        | "account payable"
        | "a/p"
        | "sundry creditors"
        | "payables" => return (Some(Kind::Liability), Some(Side::Payable)),
        "asset"
        | "assets"
        | "other asset"
        | "other assets"
        | "other current asset"
        | "other current assets"
        | "current asset"
        | "current assets"
        | "cash"
        | "bank"
        | "cash and cash equivalents"
        | "fixed asset"
        | "fixed assets"
        | "non-current assets"
        | "stock"
        | "payment clearing"
        | "deferred tax asset" => Kind::Asset,
        "liability"
        | "liabilities"
        | "other current liability"
        | "other current liabilities"
        | "current liability"
        | "current liabilities"
        | "credit card"
        | "long term liability"
        | "long term liabilities"
        | "non-current liabilities"
        | "other liability"
        | "other liabilities"
        | "overseas tax payable"
        | "deferred tax liability" => Kind::Liability,
        "equity" | "owner's equity" | "owners equity" | "capital" => Kind::Equity,
        "income" | "other income" | "revenue" | "sales" => Kind::Revenue,
        "expense" | "expenses" | "other expense" | "other expenses" | "cost of goods sold"
        | "cost of sales" => Kind::Expense,
        _ => return (None, None),
    };
    (Some(kind), None)
}

// ---------------------------------------------------------------------------
// Rows
// ---------------------------------------------------------------------------

/// A report's own lines: totals and the time it was made.
fn closing(row: &[String]) -> bool {
    let first = row
        .iter()
        .map(|c| fold(c))
        .find(|c| !c.is_empty())
        .unwrap_or_default();
    ["total", "grand total", "net total", "sub total", "subtotal"]
        .iter()
        .any(|t| {
            first == *t
                || first.starts_with(&format!("{t} "))
                || first.starts_with(&format!("{t}:"))
        })
}

struct Words {
    list: Vec<String>,
    more: usize,
}

impl Words {
    fn new() -> Self {
        Words {
            list: Vec::new(),
            more: 0,
        }
    }
    fn push(&mut self, text: String) {
        if self.list.len() < MAX_WORDS {
            self.list.push(text);
        } else {
            self.more += 1;
        }
    }
    fn done(mut self) -> Vec<String> {
        if self.more > 0 {
            self.list.push(format!("And {} more.", self.more));
        }
        self.list
    }
}

/// Read the rows under the heading with the columns a person confirmed.
pub fn read(grid: &Grid, role: Role, heading_row: usize, settings: &Settings) -> Read {
    let absent = missing(role, &settings.columns);
    if !absent.is_empty() {
        return Read {
            problems: absent.into_iter().map(str::to_string).collect(),
            ..Read::default()
        };
    }
    let (mut problems, mut skipped) = (Words::new(), Words::new());
    let mut rows = Vec::new();
    // The name a report prints once above its rows.
    let mut section: Option<String> = None;
    for (index, row) in grid.iter().enumerate().skip(heading_row) {
        let line = index + 1;
        let cell = |field: Field| -> &str {
            settings
                .columns
                .get(&field)
                .and_then(|column| row.get(*column))
                .map(|c| c.trim())
                .unwrap_or("")
        };
        let filled = row.iter().filter(|c| !c.trim().is_empty()).count();
        if filled == 0 {
            continue;
        }
        if closing(row) {
            skipped.push(format!("Row {line}: a total."));
            continue;
        }
        let text = |field: Field| some(cell(field));
        let money = |field: Field| {
            amount(cell(field)).map_err(|_| {
                format!(
                    "Row {line}: \"{}\" is not an amount that can be read.",
                    cell(field)
                )
            })
        };
        let day = |field: Field| {
            date(cell(field), settings.date_order).map_err(|bad| match bad {
                BadDate::Unreadable => {
                    format!("Row {line}: \"{}\" is not a date that can be read.", cell(field))
                }
                BadDate::WhichOrder => format!(
                    "Row {line}: \"{}\" could be two dates. Say whether the day or the month is first.",
                    cell(field)
                ),
            })
        };
        let made: Result<Option<Staged>, String> = match role {
            Role::Masters => Ok(None),
            Role::Accounts => match text(Field::Name) {
                None => Err(format!("Row {line}: no account name.")),
                Some(name) => {
                    let (kind, control) = kind_of(cell(Field::Type));
                    Ok(Some(Staged::Account(SourceAccount {
                        number: text(Field::Number),
                        name,
                        kind_text: some(cell(Field::Type)).unwrap_or_default(),
                        kind,
                        control,
                    })))
                }
            },
            Role::TrialBalance => (|| {
                let (number, name) = (text(Field::Number), text(Field::Name));
                let net = if settings.columns.contains_key(&Field::Debit) {
                    let (debit, credit) = (money(Field::Debit)?, money(Field::Credit)?);
                    match (debit, credit) {
                        (None, None) => None,
                        (debit, credit) => {
                            Some(debit.unwrap_or_default() - credit.unwrap_or_default())
                        }
                    }
                } else {
                    money(Field::Balance)?
                };
                let Some(label) = name.or_else(|| number.clone()) else {
                    return match net {
                        Some(net) if !net.is_zero() => {
                            Err(format!("Row {line}: an amount with no account."))
                        }
                        _ => Ok(None),
                    };
                };
                Ok(net.filter(|net| !net.is_zero()).map(|amount| {
                    Staged::Balance(SourceBalance {
                        number,
                        name: label,
                        amount,
                    })
                }))
            })(),
            Role::Customers | Role::Vendors => match text(Field::Name) {
                None => Err(format!("Row {line}: no name.")),
                Some(name) => Ok(Some(Staged::Party(SourceParty {
                    name,
                    customer: role == Role::Customers,
                    vendor: role == Role::Vendors,
                    email: text(Field::Email),
                    phone: text(Field::Phone),
                    gstin: text(Field::Gstin),
                    tax_number: text(Field::TaxNumber),
                    street: text(Field::Street),
                    city: text(Field::City),
                    region: text(Field::Region),
                    postal_code: text(Field::PostalCode),
                    country: text(Field::Country),
                    currency: text(Field::Currency),
                    notes: text(Field::Notes),
                }))),
            },
            Role::OpenInvoices | Role::OpenBills => {
                if filled == 1 {
                    section = row.iter().find_map(|c| some(c));
                    skipped.push(format!(
                        "Row {line}: read as the name for the rows under it: {}.",
                        section.as_deref().unwrap_or_default()
                    ));
                    continue;
                }
                (|| {
                    let Some(open) = money(Field::Amount)?.filter(|a| !a.is_zero()) else {
                        return Ok(None);
                    };
                    let party = text(Field::Party)
                        .or_else(|| section.clone())
                        .ok_or_else(|| format!("Row {line}: nobody is named for this amount."))?;
                    Ok(Some(Staged::Item(SourceItem {
                        side: if role == Role::OpenInvoices {
                            Side::Receivable
                        } else {
                            Side::Payable
                        },
                        party,
                        reference: text(Field::Reference).unwrap_or_default(),
                        date: day(Field::Date)?,
                        due: day(Field::DueDate)?,
                        amount: open,
                        currency: text(Field::Currency),
                    })))
                })()
            }
        };
        match made {
            Ok(Some(row)) => rows.push(row),
            Ok(None) => skipped.push(format!("Row {line}: no balance.")),
            Err(problem) => problems.push(problem),
        }
    }
    if rows.is_empty() && problems.list.is_empty() {
        problems.push("Nothing was found under the headings.".to_string());
    }
    Read {
        rows,
        problems: problems.done(),
        skipped: skipped.done(),
    }
}

// ---------------------------------------------------------------------------
// Files
// ---------------------------------------------------------------------------

/// Text in the encodings exports come in: UTF-8, or UTF-16 with its mark.
pub fn decode(bytes: &[u8]) -> Option<String> {
    let wide = |rest: &[u8], unit: fn([u8; 2]) -> u16| {
        if !rest.len().is_multiple_of(2) {
            return None;
        }
        let units: Vec<u16> = rest.chunks_exact(2).map(|p| unit([p[0], p[1]])).collect();
        String::from_utf16(&units).ok()
    };
    match bytes {
        [0xFF, 0xFE, rest @ ..] => wide(rest, u16::from_le_bytes),
        [0xFE, 0xFF, rest @ ..] => wide(rest, u16::from_be_bytes),
        [0xEF, 0xBB, 0xBF, rest @ ..] => String::from_utf8(rest.to_vec()).ok(),
        _ => String::from_utf8(bytes.to_vec()).ok(),
    }
}

/// The cells of a table file, or why it is not one, in words.
pub fn grid(bytes: &[u8]) -> Result<Grid, String> {
    if bytes.starts_with(b"PK\x03\x04") {
        return workbook(bytes);
    }
    if bytes.starts_with(&[0xD0, 0xCF, 0x11, 0xE0]) {
        return Err("This is an old Excel file (.xls). Save it as .xlsx or CSV.".to_string());
    }
    let text = decode(bytes)
        .filter(|text| !text.contains('\0'))
        .ok_or("This file is not text that can be read. Save it as CSV in UTF-8.")?;
    let marks = text.bytes().filter(|b| matches!(b, b',' | b'\t' | b'\n'));
    if marks.count() > MAX_CELLS {
        return Err("The file has too many cells. Split it.".to_string());
    }
    let first = text.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
    let tabbed = first.contains('\t') && !first.contains(',');
    let grid = if tabbed {
        text.lines()
            .map(|line| {
                line.split('\t')
                    .map(|c| c.trim_matches('"').to_string())
                    .collect()
            })
            .collect()
    } else {
        crate::finance::accounts::import::records(&text)
            .map_err(|row| format!("Row {row} has a quote that is never closed."))?
    };
    bounded(grid)
}

fn bounded(grid: Grid) -> Result<Grid, String> {
    if grid.iter().flatten().all(|c| c.trim().is_empty()) {
        return Err("The file is empty.".to_string());
    }
    if grid.len() > MAX_ROWS {
        return Err(format!(
            "The file has {} rows; the most one file takes is {MAX_ROWS}. Split it.",
            grid.len()
        ));
    }
    Ok(grid)
}

#[cfg(feature = "ocr")]
fn workbook(bytes: &[u8]) -> Result<Grid, String> {
    bounded(
        crate::ocr::first_sheet(bytes)
            .map_err(|e| format!("This workbook cannot be read ({e}). Save the sheet as CSV."))?,
    )
}

#[cfg(not(feature = "ocr"))]
fn workbook(_: &[u8]) -> Result<Grid, String> {
    Err("This server cannot read Excel files. Save the sheet as CSV.".to_string())
}
