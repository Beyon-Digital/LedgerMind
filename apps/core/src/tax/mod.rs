//! Taxation engine — tax-code configuration, exact-decimal tax computation
//! (exclusive/inclusive, flat/compound), taxed-entry expansion, and the
//! period tax report.
//!
//! * Computes in `Decimal` only; every output crosses as a Monetary_String.
//! * Taxed postings flow through the copilot `post_taxed_entry` tool →
//!   `act_gate` → canonical `journal.post`: `expand_taxed_entry` builds the
//!   component lines, each carrying its `tax` snapshot onto
//!   `book_journal_lines.tax_snapshot` (Req 4.2).
//! * `tax_codes` is tenant configuration — the only table the engine writes
//!   directly.

pub mod commands;
pub mod compute;
pub mod export;
pub mod gst;
pub mod gst_details;
pub mod hsn;
pub mod itc;
pub mod pack;
pub mod profile;
pub mod provider;
pub mod rcm;
pub mod registrations;
pub mod returns;
pub mod scheme;
pub mod service;
pub mod several;
pub mod store;
pub mod types;
pub mod withholding;

pub use compute::{compute_tax, compute_tax_str, TaxComputeError};
pub use pack::{
    builtin_packs, materialize, validate_pack, AccountRole, AppliesWhen, CodeTemplate,
    ComponentTemplate, JurisdictionSpec, PackDescriptor, PackError,
};
pub use provider::{
    provider, provider_for, providers, rule_applies, PackProvider, ResolveContext, ResolvedCode,
    RuleFacts, Supply, TaxProvider,
};
pub use registrations::{
    disable_registration, enable_registration, list_packs, list_registrations, resolve_tax,
    upgrade_registration, CodeOwner, EnableMode, EnableRequest, JurisdictionView, PackView,
    RegistrationChange, RegistrationSelector, ResolveRequest, ResolveRow, Resolver,
    TaxRegistration,
};
pub use service::{
    compute, create_tax_code, deactivate_tax_code, expand_taxed_entry, get_tax_code,
    list_tax_codes, tax_report, tax_report_tx, validate_tax_code, TaxError, TaxReport,
    TaxReportFilters, TaxReportRow, TaxedEntrySpec, TaxedLineSpec,
};
pub use types::{
    ChargeBasis, TaxCode, TaxCodeSpec, TaxComponentAmount, TaxComponentSpec, TaxComputation,
    TaxDirection, TaxMode,
};
