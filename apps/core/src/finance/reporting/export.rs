//! Report files (spec suite-docs-email-reports, section 10): the table a report
//! shows on screen, written on the server as CSV or PDF.
//!
//! The tables mirror `apps/web/src/features/reports/model.ts` label for label
//! and cell for cell, and are built from what the report reads themselves
//! return, so a file says what the screen says. Money stays the exact text the
//! read gave; nothing here parses or adds an amount. Both sides are held to one
//! set of fixtures, `apps/core/tests/fixtures/report_tables/`.

use std::collections::HashMap;

use chrono::NaiveDate;
use serde::Serialize;
use serde_json::Value;

/// The most rows one file holds (requirement 10.3).
pub const MAX_ROWS: usize = 10_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Report {
    IncomeStatement,
    BalanceSheet,
    TrialBalance,
    CashFlow,
    ArAging,
    ApAging,
    CustomerStatement,
    VendorStatement,
    ControlTieOut,
    BudgetVsActual,
}

impl Report {
    pub const ALL: [Report; 10] = [
        Report::IncomeStatement,
        Report::BalanceSheet,
        Report::TrialBalance,
        Report::CashFlow,
        Report::ArAging,
        Report::ApAging,
        Report::CustomerStatement,
        Report::VendorStatement,
        Report::ControlTieOut,
        Report::BudgetVsActual,
    ];

    /// The name of the read it is made from.
    pub fn as_str(self) -> &'static str {
        match self {
            Report::IncomeStatement => "income_statement",
            Report::BalanceSheet => "balance_sheet",
            Report::TrialBalance => "trial_balance",
            Report::CashFlow => "cash_flow",
            Report::ArAging => "ar_aging",
            Report::ApAging => "ap_aging",
            Report::CustomerStatement => "customer_statement",
            Report::VendorStatement => "vendor_statement",
            Report::ControlTieOut => "control_tie_out",
            Report::BudgetVsActual => "budget_vs_actual",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|r| r.as_str() == raw)
    }

    /// As the reports screen names it.
    pub fn title(self) -> &'static str {
        match self {
            Report::IncomeStatement => "Profit and loss",
            Report::BalanceSheet => "Balance sheet",
            Report::TrialBalance => "Trial balance",
            Report::CashFlow => "Cash flow",
            Report::ArAging => "Invoice aging",
            Report::ApAging => "Bill aging",
            Report::CustomerStatement => "Customer statement",
            Report::VendorStatement => "Vendor statement",
            Report::ControlTieOut => "Reconciliation report",
            Report::BudgetVsActual => "Budget against actual",
        }
    }

    /// The table of this report's pages, `None` when there is nothing to show.
    /// `parties` names the parties an aging lists.
    pub fn table(self, pages: &[Value], parties: &HashMap<String, String>) -> Option<ReportTable> {
        let first = pages.first()?;
        match self {
            Report::IncomeStatement => income(first),
            Report::BalanceSheet => balance(first),
            Report::TrialBalance => trial(first),
            Report::CashFlow => cash_flow(first),
            Report::ArAging | Report::ApAging => aging(pages, parties),
            Report::CustomerStatement | Report::VendorStatement => statement(pages),
            Report::ControlTieOut => tie_out(first),
            Report::BudgetVsActual => budget(first),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Column {
    pub label: String,
    /// Holds amounts of money.
    pub money: bool,
    /// Set against the right edge, as amounts and percentages are.
    #[serde(skip)]
    pub right: bool,
}

/// `Section` heads a group, `Total` closes one, `Note` carries a sentence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum RowKind {
    Section,
    Line,
    Total,
    Note,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Row {
    pub kind: RowKind,
    /// One for each column.
    pub cells: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ReportTable {
    pub columns: Vec<Column>,
    pub rows: Vec<Row>,
}

impl ReportTable {
    fn new(columns: &[(&str, bool)], rows: Vec<Row>) -> Self {
        Self {
            columns: columns
                .iter()
                .map(|(label, money)| Column {
                    label: label.to_string(),
                    money: *money,
                    right: *money,
                })
                .collect(),
            rows,
        }
    }

    /// A byte-order mark, then exactly what the web's `tableToCsv` writes.
    pub fn to_csv(&self) -> String {
        let mut out = String::from('\u{feff}');
        let mut line = |cells: &mut dyn Iterator<Item = &str>| {
            for (i, cell) in cells.enumerate() {
                if i > 0 {
                    out.push(',');
                }
                push_cell(&mut out, cell);
            }
            out.push_str("\r\n");
        };
        line(&mut self.columns.iter().map(|c| c.label.as_str()));
        for row in &self.rows {
            line(&mut row.cells.iter().map(String::as_str));
        }
        out
    }
}

/// `-12.5000`: cannot be a formula, so it is written untouched.
fn is_plain_amount(cell: &str) -> bool {
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let unsigned = cell.strip_prefix('-').unwrap_or(cell);
    match unsigned.split_once('.') {
        Some((whole, fraction)) => digits(whole) && digits(fraction),
        None => digits(unsigned),
    }
}

/// Whether a spreadsheet that opens the cell would run it.
pub(crate) fn runs_as_formula(cell: &str) -> bool {
    cell.starts_with(['=', '+', '-', '@', '\t', '\r']) && !is_plain_amount(cell)
}

/// One quoted cell; text a spreadsheet would run as a formula is defused.
fn push_cell(out: &mut String, cell: &str) {
    out.push('"');
    if runs_as_formula(cell) {
        out.push('\'');
    }
    out.push_str(&cell.replace('"', "\"\""));
    out.push('"');
}

// ---------------------------------------------------------------------------
// the tables
// ---------------------------------------------------------------------------

fn row(kind: RowKind, cells: &[&str]) -> Row {
    Row {
        kind,
        cells: cells.iter().map(|c| c.to_string()).collect(),
    }
}

fn field<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or_default()
}

fn list<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    value[key].as_array().map(Vec::as_slice).unwrap_or_default()
}

/// `2026-04-01` as `1 Apr 2026`; anything else as it is.
pub fn day(iso: &str) -> String {
    NaiveDate::parse_from_str(iso, "%Y-%m-%d")
        .map(|d| d.format("%-d %b %Y").to_string())
        .unwrap_or_else(|_| iso.to_string())
}

/// Lower case with a capital at the start.
fn sentence(text: &str) -> String {
    let lower = text.to_lowercase();
    let mut chars = lower.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => lower,
    }
}

const STATEMENT_COLUMNS: &[(&str, bool)] = &[("Account", false), ("Name", false), ("Amount", true)];

fn section(rows: &mut Vec<Row>, value: &Value) {
    let name = field(value, "name");
    rows.push(row(RowKind::Section, &[&sentence(name), "", ""]));
    for r in list(value, "rows") {
        rows.push(row(
            RowKind::Line,
            &[
                field(r, "account_number"),
                field(r, "account_name"),
                field(r, "net_balance"),
            ],
        ));
    }
    let total = format!("Total {}", name.to_lowercase());
    rows.push(row(RowKind::Total, &["", &total, field(value, "total")]));
}

/// The statement's sections, unless every one of them is empty.
fn sections(data: &Value, keys: &[&str]) -> Option<Vec<Row>> {
    if keys.iter().all(|k| list(&data[*k], "rows").is_empty()) {
        return None;
    }
    let mut rows = Vec::new();
    for key in keys {
        section(&mut rows, &data[*key]);
    }
    Some(rows)
}

fn income(data: &Value) -> Option<ReportTable> {
    let mut rows = sections(data, &["revenue", "expenses"])?;
    let net = field(data, "net_income");
    rows.push(row(RowKind::Total, &["", "Net income", net]));
    Some(ReportTable::new(STATEMENT_COLUMNS, rows))
}

fn balance(data: &Value) -> Option<ReportTable> {
    let mut rows = sections(data, &["assets", "liabilities", "equity"])?;
    let total = field(data, "liabilities_plus_equity");
    rows.push(row(RowKind::Total, &["", "Liabilities plus equity", total]));
    let verdict = if data["balanced"] == true {
        "Assets equal liabilities plus equity."
    } else {
        "Assets do not equal liabilities plus equity."
    };
    rows.push(row(RowKind::Note, &["", verdict, ""]));
    Some(ReportTable::new(STATEMENT_COLUMNS, rows))
}

fn trial(data: &Value) -> Option<ReportTable> {
    let accounts = list(data, "rows");
    if accounts.is_empty() {
        return None;
    }
    let keys = [
        "account_number",
        "account_name",
        "debit_total",
        "credit_total",
        "net_balance",
    ];
    let mut rows: Vec<Row> = accounts
        .iter()
        .map(|r| row(RowKind::Line, &keys.map(|k| field(r, k))))
        .collect();
    rows.push(row(
        RowKind::Total,
        &[
            "",
            "Total",
            field(data, "total_debits"),
            field(data, "total_credits"),
            "",
        ],
    ));
    let verdict = if data["balanced"] == true {
        "Debits equal credits."
    } else {
        "Debits do not equal credits."
    };
    rows.push(row(RowKind::Note, &["", verdict, "", "", ""]));
    let columns = [
        ("Account", false),
        ("Name", false),
        ("Debits", true),
        ("Credits", true),
        ("Net balance", true),
    ];
    Some(ReportTable::new(&columns, rows))
}

fn cash_flow(data: &Value) -> Option<ReportTable> {
    let sections = [
        ("operating", "operating activities"),
        ("investing", "investing activities"),
        ("financing", "financing activities"),
    ];
    let nothing = sections
        .iter()
        .all(|(key, _)| list(&data[*key], "lines").is_empty())
        && list(data, "cash_accounts").is_empty()
        && field(data, "net_profit") == "0.0000";
    if nothing {
        return None;
    }
    let mut rows = Vec::new();
    for (key, name) in sections {
        rows.push(row(RowKind::Section, &[&sentence(name), "", ""]));
        if key == "operating" {
            let profit = field(data, "net_profit");
            rows.push(row(RowKind::Line, &["", "Net profit", profit]));
        }
        for l in list(&data[key], "lines") {
            rows.push(row(
                RowKind::Line,
                &["account_number", "account_name", "amount"].map(|k| field(l, k)),
            ));
        }
        let total = format!("Net cash from {name}");
        rows.push(row(
            RowKind::Total,
            &["", &total, field(&data[key], "total")],
        ));
    }
    for (kind, label, key) in [
        (RowKind::Total, "Net change in cash", "net_change"),
        (RowKind::Line, "Cash at the start", "cash_at_start"),
        (RowKind::Total, "Cash at the end", "cash_at_end"),
    ] {
        rows.push(row(kind, &["", label, field(data, key)]));
    }
    Some(ReportTable::new(STATEMENT_COLUMNS, rows))
}

fn aging(pages: &[Value], parties: &HashMap<String, String>) -> Option<ReportTable> {
    let first = pages.first()?;
    let labels: Vec<&str> = list(first, "bucket_labels")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let mut rows = Vec::new();
    for item in pages.iter().flat_map(|p| list(p, "rows")) {
        let mut amounts = vec![""; labels.len()];
        let bucket = labels.iter().position(|l| *l == field(item, "bucket"));
        if let Some(cell) = amounts.get_mut(bucket.unwrap_or(labels.len().saturating_sub(1))) {
            *cell = field(item, "residual_as_of");
        }
        let party = parties
            .get(field(item, "party_id"))
            .map_or("Unknown party", String::as_str);
        let due = day(field(item, "due_date"));
        let mut cells = vec![
            party,
            field(item, "document_number"),
            &due,
            field(item, "currency"),
        ];
        cells.extend(amounts);
        rows.push(row(RowKind::Line, &cells));
    }
    if rows.is_empty() {
        return None;
    }
    for total in list(first, "totals") {
        let count = total["item_count"].as_i64().unwrap_or_default();
        let items = format!("{count} {}", if count == 1 { "item" } else { "items" });
        let mut cells = vec!["Total", &items, "", field(total, "currency")];
        let amounts = list(total, "bucket_totals");
        cells.extend(
            (0..labels.len()).map(|i| amounts.get(i).and_then(Value::as_str).unwrap_or_default()),
        );
        rows.push(row(RowKind::Total, &cells));
    }
    let mut columns = vec![
        ("Party", false),
        ("Document", false),
        ("Due date", false),
        ("Currency", false),
    ];
    columns.extend(labels.iter().map(|l| match *l {
        "CURRENT" => ("Current", true),
        other => (other, true),
    }));
    Some(ReportTable::new(&columns, rows))
}

fn activity(kind: &str) -> String {
    match kind {
        "DOCUMENT_ISSUED" => "Document issued".into(),
        "SETTLEMENT_DECLARED" => "Payment or credit declared".into(),
        "ALLOCATION_APPLIED" => "Applied to a document".into(),
        "ALLOCATION_REVERSED" => "Application reversed".into(),
        "SETTLEMENT_CONSUMED" => "Refund".into(),
        "SETTLEMENT_RELEASED" => "Held amount released".into(),
        other => sentence(&other.replace('_', " ")),
    }
}

fn statement(pages: &[Value]) -> Option<ReportTable> {
    let first = pages.first()?;
    // Later pages repeat each book and currency with its next lines.
    let mut groups: Vec<(&Value, Vec<&Value>)> = Vec::new();
    for group in pages.iter().flat_map(|p| list(p, "statements")) {
        let same = |g: &Value| {
            field(g, "book_id") == field(group, "book_id")
                && field(g, "currency") == field(group, "currency")
        };
        let lines = list(group, "lines");
        match groups.iter_mut().find(|(g, _)| same(g)) {
            Some((_, seen)) => seen.extend(lines),
            None => groups.push((group, lines.iter().collect())),
        }
    }
    if groups.is_empty() {
        return None;
    }
    let (from, to) = (day(field(first, "from")), day(field(first, "to")));
    let mut rows = Vec::new();
    for (group, lines) in groups {
        let currency = field(group, "currency");
        let opening = field(group, "opening_balance");
        rows.push(row(
            RowKind::Line,
            &[currency, &from, "Opening balance", "", opening],
        ));
        for l in lines {
            rows.push(row(
                RowKind::Line,
                &[
                    currency,
                    &day(field(l, "accounting_date")),
                    &activity(field(l, "kind")),
                    field(l, "reference"),
                    field(l, "amount"),
                ],
            ));
        }
        let closing = field(group, "closing_balance");
        rows.push(row(
            RowKind::Total,
            &[currency, &to, "Closing balance", "", closing],
        ));
    }
    let columns = [
        ("Currency", false),
        ("Date", false),
        ("Activity", false),
        ("Reference", false),
        ("Amount", true),
    ];
    Some(ReportTable::new(&columns, rows))
}

fn tie_out(data: &Value) -> Option<ReportTable> {
    let mut rows = Vec::new();
    for r in list(data, "rows") {
        let side = match field(r, "side") {
            "AR" => "Invoices",
            "AP" => "Bills",
            other => other,
        };
        let status = match field(r, "difference").trim() {
            "0.0000" => "Ties out",
            _ => "Needs review",
        };
        rows.push(row(
            RowKind::Line,
            &[
                side,
                field(r, "account_number"),
                field(r, "currency"),
                field(r, "gl_balance"),
                field(r, "subledger_residual"),
                field(r, "settlement_held"),
                field(r, "difference"),
                status,
            ],
        ));
    }
    for g in list(data, "gaps") {
        let gap = format!("{}: {}", field(g, "role"), field(g, "reason"));
        rows.push(row(RowKind::Note, &[&gap, "", "", "", "", "", "", ""]));
    }
    if rows.is_empty() {
        return None;
    }
    let columns = [
        ("Side", false),
        ("Control account", false),
        ("Currency", false),
        ("GL balance", true),
        ("Subledger", true),
        ("Held", true),
        ("Difference", true),
        ("Status", false),
    ];
    Some(ReportTable::new(&columns, rows))
}

fn budget(data: &Value) -> Option<ReportTable> {
    let accounts = list(data, "accounts");
    if accounts.is_empty() {
        return None;
    }
    let figures = |cell: &Value| -> [String; 5] {
        let text = |key: &str| field(cell, key).to_string();
        let outcome = match field(cell, "outcome") {
            "FAVOURABLE" => "Favourable",
            "UNFAVOURABLE" => "Unfavourable",
            _ => "On budget",
        };
        [
            text("budget"),
            text("actual"),
            text("variance"),
            text("variance_percent"),
            outcome.to_string(),
        ]
    };
    let line = |kind: RowKind, number: &str, name: &str, cell: &Value| Row {
        kind,
        cells: [number.to_string(), name.to_string()]
            .into_iter()
            .chain(figures(cell))
            .collect(),
    };
    let mut rows = Vec::new();
    for (of, heading, total) in [
        ("REVENUE", "Revenue", "revenue"),
        ("EXPENSE", "Expenses", "expense"),
    ] {
        rows.push(row(RowKind::Section, &[heading, "", "", "", "", "", ""]));
        for a in accounts.iter().filter(|a| field(a, "account_type") == of) {
            let (number, name) = (field(a, "account_number"), field(a, "account_name"));
            rows.push(line(RowKind::Line, number, name, &a["total"]));
        }
        let name = format!("Total {}", heading.to_lowercase());
        let total = &data["totals"][total]["total"];
        rows.push(line(RowKind::Total, "", &name, total));
    }
    let net = &data["totals"]["net"]["total"];
    rows.push(line(RowKind::Total, "", "Net income", net));
    let columns = [
        ("Account", false),
        ("Name", false),
        ("Budget", true),
        ("Actual", true),
        ("Variance", true),
        ("Variance %", false),
        ("Result", false),
    ];
    let mut table = ReportTable::new(&columns, rows);
    table.columns[5].right = true;
    Some(table)
}

// ---------------------------------------------------------------------------
// the file
// ---------------------------------------------------------------------------

/// What a report file says about itself above the table.
#[derive(Debug, Clone, Serialize)]
pub struct Heading {
    pub workspace: String,
    pub title: String,
    /// The customer or vendor a statement is for.
    pub subject: Option<String>,
    /// `1 Apr 2026 to 30 Apr 2026`, or `As at 30 Apr 2026`.
    pub when: String,
    /// Which dates and which currency the figures go by.
    pub basis: String,
    /// The one line two files of the same report differ in.
    pub generated: String,
}

/// Lower-case words joined by hyphens, safe in a header and on any disk.
fn slug(text: &str) -> String {
    let mut out = String::new();
    for c in text.to_lowercase().chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    match out.trim_matches('-') {
        "" => "report".to_string(),
        trimmed => trimmed.to_string(),
    }
}

/// `profit-and-loss_2026-04-01_to_2026-04-30.csv`, as the web named its own.
pub fn file_name(title: &str, subject: Option<&str>, when: &str, extension: &str) -> String {
    let parts = [Some(slug(title)), subject.map(slug), Some(when.to_string())];
    let name: Vec<String> = parts.into_iter().flatten().collect();
    format!("{}.{extension}", name.join("_"))
}

#[cfg(test)]
mod tests;
