//! Taxation engine — tax-code configuration, exact-decimal tax computation
//! (exclusive/inclusive, flat/compound), taxed journal posting, and the
//! period tax report.
//!
//! * Computes in `Decimal` only; every output crosses as a Monetary_String.
//! * Postings flow through [`crate::accounting::post_journal_entry`] so the
//!   ledger stays the single write path; component lines carry `tax` metadata
//!   that the journal projection writes to `tax_postings` in the same
//!   transaction (Req 4.2).
//! * `tax_codes` is tenant configuration — the only table the engine writes
//!   directly.

pub mod compute;
pub mod service;
pub mod types;

pub use compute::{compute_tax, compute_tax_str, TaxComputeError};
pub use service::{
    compute, create_tax_code, deactivate_tax_code, expand_taxed_entry, get_tax_code,
    list_tax_codes, post_taxed_entry, tax_report, validate_tax_code, TaxError, TaxReport,
    TaxReportRow, TaxedEntrySpec, TaxedLineSpec,
};
pub use types::{
    TaxCode, TaxCodeSpec, TaxComponentAmount, TaxComponentSpec, TaxComputation, TaxDirection,
    TaxMode,
};
