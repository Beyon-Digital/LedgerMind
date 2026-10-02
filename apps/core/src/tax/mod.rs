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
pub mod pack;
pub mod provider;
pub mod registrations;
pub mod service;
pub mod types;

pub use compute::{compute_tax, compute_tax_str, TaxComputeError};
pub use pack::{
    builtin_packs, materialize, validate_pack, AccountRole, AppliesWhen, CodeTemplate,
    ComponentTemplate, JurisdictionSpec, PackDescriptor, PackError,
};
pub use provider::{
    provider, providers, PackProvider, ResolveContext, ResolvedCode, Supply, TaxProvider,
};
pub use registrations::{
    disable_registration, enable_registration, list_packs, list_registrations, resolve_tax,
    upgrade_registration, EnableRequest, JurisdictionView, PackView, ResolveRequest, ResolveRow,
    TaxRegistration,
};
pub use service::{
    compute, create_tax_code, deactivate_tax_code, expand_taxed_entry, get_tax_code,
    list_tax_codes, post_taxed_entry, tax_report, validate_tax_code, TaxError, TaxReport,
    TaxReportRow, TaxedEntrySpec, TaxedLineSpec,
};
pub use types::{
    TaxCode, TaxCodeSpec, TaxComponentAmount, TaxComponentSpec, TaxComputation, TaxDirection,
    TaxMode,
};
