//! Payment runs (spec `.kiro/specs/payment-runs/`): approved payment intents
//! grouped by pay date, bank account and currency, exported as one bank file.
//!
//! * Files only. Nothing here talks to a bank or a payment provider.
//! * Exporting is the release of the money, so only a person does it
//!   (ADR-0011's floor), and it spends each intent's approval once.
//! * A payment is recorded only when a statement line confirms it
//!   (`confirm`), through the ordinary `banking.line.categorize` command.
//! * A run pays bills or salaries, never both. A salary run (`salaries`) is seen
//!   only by people who may see payroll, and its payment is recorded there.
//! * Account numbers come out of the vault into the bytes of the file and
//!   nowhere else. The file itself is never stored: a run pins what it was
//!   built from, and its SHA-256.

pub mod confirm;
pub mod files;
pub mod guard;
pub mod salaries;
pub mod service;
pub mod store;

pub use service::{
    cancel, create, download, export, mark_returned, remove_line, store_account_details,
    CreateSpec, OP_CANCEL, OP_CREATE, OP_DOWNLOAD, OP_EXPORT, OP_MARK_RETURNED, OP_REMOVE_LINE,
    OP_STORE_DETAILS,
};
