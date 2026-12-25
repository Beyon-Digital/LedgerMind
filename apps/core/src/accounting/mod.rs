//! Accounting engine — financial reporting over the ledger read model,
//! plus the provisioning-time chart-of-accounts inserts.
//!
//! Reports are read-only aggregates computed inside the acting tenant's
//! scoped transaction; account-master writes happen through the canonical
//! `core.accounts.upsert` command (`finance::accounts`) or the
//! provisioning insert (`service::insert_chart_account`). Money is
//! `Decimal` end-to-end and renders only through `render::format_money`
//! (Monetary_Strings).

pub mod canonical;
pub mod charts;
pub mod reports;
pub mod service;
pub mod types;
pub mod validation;

pub use service::{
    account_ledger_page, balance_sheet, general_ledger, get_account, income_statement,
    insert_chart_account, insert_chart_account_scoped, journal_payload, ledger_page, list_accounts,
    list_accounts_by_numbers, overview, seed_starter_chart, trial_balance, AccountSpec,
    AccountingError, ReportRange,
};
pub use types::{
    Account, AccountLedgerPage, AccountType, BalanceSheet, GeneralLedger, GeneralLedgerRow,
    IncomeStatement, JournalEntrySpec, JournalLineSpec, LedgerPage, LedgerPageEntry, Overview,
    OverviewActivity, ReportRow, ReportSection, TrialBalance,
};
pub use validation::{validate_journal_entry, JournalValidationError};
