//! Accounting engine — chart-of-accounts management, validated journal
//! posting, and financial reporting over the projected ledger.
//!
//! Everything downstream of [`service`] writes only through
//! `ledger::commit`; reports are read-only aggregates computed inside the
//! acting tenant's scoped transaction. Money is `Decimal` end-to-end and
//! renders only through `render::format_money` (Monetary_Strings).

pub mod canonical;
pub mod reports;
pub mod service;
pub mod types;
pub mod validation;

pub use service::{
    account_ledger_page, balance_sheet, general_ledger, get_account, income_statement,
    journal_payload, ledger_page, list_accounts, list_accounts_by_numbers, overview,
    post_journal_entry, seed_starter_chart, trial_balance, upsert_account, AccountSpec,
    AccountingError, ReportRange, ACCOUNT_UPSERT_COMMAND,
};
pub use types::{
    Account, AccountLedgerPage, AccountType, BalanceSheet, GeneralLedger, GeneralLedgerRow,
    IncomeStatement, JournalEntrySpec, JournalLineSpec, LedgerPage, LedgerPageEntry, Overview,
    OverviewActivity, ReportRow, ReportSection, TrialBalance,
};
pub use validation::{validate_journal_entry, JournalValidationError};
