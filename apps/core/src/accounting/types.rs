//! Accounting domain value objects — exact-decimal everywhere.
//!
//! Money crosses every boundary as a Monetary_String (`NUMERIC(28,4)`
//! rendered through `render::format_money`); account types mirror the
//! `chart_of_accounts.account_type` vocabulary (Req 1.1).

use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

/// The canonical chart-of-accounts classification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AccountType {
    Asset,
    Liability,
    Equity,
    Revenue,
    Expense,
}

impl AccountType {
    pub const ALL: [AccountType; 5] = [
        AccountType::Asset,
        AccountType::Liability,
        AccountType::Equity,
        AccountType::Revenue,
        AccountType::Expense,
    ];

    /// The stored uppercase token.
    pub fn as_str(&self) -> &'static str {
        match self {
            AccountType::Asset => "ASSET",
            AccountType::Liability => "LIABILITY",
            AccountType::Equity => "EQUITY",
            AccountType::Revenue => "REVENUE",
            AccountType::Expense => "EXPENSE",
        }
    }

    /// Parse the stored token (case-insensitive); unknown values are None.
    pub fn parse(value: &str) -> Option<AccountType> {
        ACCOUNT_TYPES
            .iter()
            .find(|(token, _)| *token == value.trim().to_uppercase())
            .map(|(_, ty)| *ty)
    }

    /// True for balance-sheet classifications (vs. income-statement flows).
    pub fn is_balance_sheet(&self) -> bool {
        matches!(
            self,
            AccountType::Asset | AccountType::Liability | AccountType::Equity
        )
    }
}

const ACCOUNT_TYPES: [(&str, AccountType); 5] = [
    ("ASSET", AccountType::Asset),
    ("LIABILITY", AccountType::Liability),
    ("EQUITY", AccountType::Equity),
    ("REVENUE", AccountType::Revenue),
    ("EXPENSE", AccountType::Expense),
];

/// A chart_of_accounts row as seen by domain code (`balance` is a Monetary_String).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Account {
    pub id: String,
    pub account_number: String,
    pub account_name: String,
    pub account_type: String,
    pub balance: String,
    pub is_active: bool,
}

/// One validated journal line — debits/credits stay Monetary_Strings until
/// the projection's text→numeric cast (never float-parsed).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JournalLineSpec {
    pub account_number: String,
    #[serde(default)]
    pub debit_amount: String,
    #[serde(default)]
    pub credit_amount: String,
    /// Optional account hints applied only when the projection creates the
    /// account row on first sight (existing rows keep their stored values).
    #[serde(default)]
    pub account_name: Option<String>,
    #[serde(default)]
    pub account_type: Option<String>,
    /// Optional tax attribution consumed by the projection: `{code,
    /// direction, component, base_amount}` — written to `tax_postings`.
    #[serde(default)]
    pub tax: Option<serde_json::Value>,
}

/// A journal entry request prior to validation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JournalEntrySpec {
    pub description: String,
    /// `YYYY-MM-DD` value date (validated shape only; stored inside `data`).
    #[serde(default)]
    pub value_date: String,
    pub lines: Vec<JournalLineSpec>,
}

/// One row of a trial balance / report section.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ReportRow {
    pub account_id: String,
    pub account_number: String,
    pub account_name: String,
    pub account_type: String,
    pub debit_total: String,
    pub credit_total: String,
    /// debit_total - credit_total (Monetary_String).
    pub net_balance: String,
}

/// A full trial balance plus its (always balanced) totals row.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TrialBalance {
    pub start: Option<String>,
    pub end: Option<String>,
    pub rows: Vec<ReportRow>,
    pub total_debits: String,
    pub total_credits: String,
    pub balanced: bool,
}

/// Grouped report section (e.g. "REVENUE" rows) with a section total.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ReportSection {
    pub name: String,
    pub rows: Vec<ReportRow>,
    pub total: String,
}

/// Revenue minus expense over a period.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct IncomeStatement {
    pub start: Option<String>,
    pub end: Option<String>,
    pub revenue: ReportSection,
    pub expenses: ReportSection,
    pub net_income: String,
}

/// Point-in-time position over cumulative account balances.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BalanceSheet {
    pub as_of: Option<String>,
    pub assets: ReportSection,
    pub liabilities: ReportSection,
    pub equity: ReportSection,
    pub liabilities_plus_equity: String,
    pub balanced: bool,
}

/// One general-ledger line with its running balance.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct GeneralLedgerRow {
    pub id: String,
    pub journal_entry_id: String,
    pub posted_at: String,
    pub description: String,
    pub debit_amount: String,
    pub credit_amount: String,
    /// Running net (debit − credit) after this line — Monetary_String.
    pub running_balance: String,
}

/// A single account's chronological ledger view.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct GeneralLedger {
    pub account_number: String,
    pub account_name: String,
    pub account_type: String,
    pub opening_balance: String,
    pub rows: Vec<GeneralLedgerRow>,
    pub closing_balance: String,
}

/// One row of the tenant-wide ledger page (joined with its account).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LedgerPageEntry {
    pub id: String,
    pub journal_entry_id: String,
    pub posted_at: String,
    pub description: String,
    pub account_number: String,
    pub account_name: String,
    pub debit_amount: String,
    pub credit_amount: String,
}

/// A keyset page of `projected_ledger_entries` — newest first, cursor resume.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LedgerPage {
    pub entries: Vec<LedgerPageEntry>,
    /// Opaque `(posted_at, id)` cursor for the next page; null when exhausted.
    pub next_cursor: Option<String>,
    /// Total rows in scope — present only when `include_count` was requested.
    pub total_count: Option<i64>,
}

/// One bounded page of a single account's ledger. The FIRST page covers the
/// newest window; `next_cursor` resumes toward OLDER history. Rows are
/// chronological inside the page so `running_balance` displays top-down;
/// `opening_balance` is the exact net of every entry before the page's first
/// row, so balances stay correct across page boundaries — unlike the legacy
/// report, no history is unreachable.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AccountLedgerPage {
    pub account_number: String,
    pub account_name: String,
    pub account_type: String,
    /// Net (debit − credit) of all entries before the page's first row —
    /// Monetary_String.
    pub opening_balance: String,
    pub rows: Vec<GeneralLedgerRow>,
    /// Opaque `(posted_at, id)` cursor for the next-OLDER page; null when
    /// history is exhausted.
    pub next_cursor: Option<String>,
}

/// One activity line for the overview feed.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct OverviewActivity {
    pub id: String,
    pub journal_entry_id: String,
    pub posted_at: String,
    pub description: String,
    pub account_name: String,
    pub debit_amount: String,
    pub credit_amount: String,
}

/// Server-computed dashboard aggregate — one request, a handful of bounded
/// statements, no per-account fan-out.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Overview {
    pub total_assets: String,
    pub receivables: String,
    pub receivable_count: i64,
    pub payables: String,
    pub payable_count: i64,
    pub net_income: String,
    /// Ten 3-day buckets of (debit+credit) totals over the trailing 30 days.
    pub chart: Vec<String>,
    pub money_in: String,
    pub money_out: String,
    pub activity: Vec<OverviewActivity>,
}

/// Sum a list of exact decimals (pure Decimal math — no floats).
pub fn sum_decimals<'a>(values: impl Iterator<Item = &'a Decimal>) -> Decimal {
    values.fold(Decimal::ZERO, |acc, v| acc + v)
}
