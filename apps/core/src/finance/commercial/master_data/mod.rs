//! Commercial master data (§10.1, §25 C01) — parties + roles, catalog,
//! terms, account-role mappings, and the protected beneficiary-revision
//! lifecycle.
//!
//! Contract:
//!  * One `parties` row per real counterparty; `party_roles` carries
//!    one-or-more open roles (CUSTOMER/VENDOR/PAYEE) — an org is never
//!    forced into exactly one role.
//!  * Every legacy `contacts.id` resolves to a `party_id` forever via
//!    `legacy_contact_map` (append-only deterministic claim); suspected
//!    duplicates are `party.duplicate_suspect` WorkItems — never
//!    automatic fuzzy merges.
//!  * Beneficiary details are restricted at the field level (masked
//!    display + opaque secret reference); every change appends a
//!    `beneficiary_revisions` link and bumps `current_revision`; a
//!    bank-detail change emits the invalidation surface over pending
//!    approvals through workflow (WorkItems resolved + reapproval
//!    attention items created — approval rows are never edited here).
//!  * Financial semantics attach via explicit `account_role_mappings`
//!    only — no account-name heuristics.
//!  * Serde-free: callers hand `serde_json::json!` payloads to
//!    `service::*`; row mirrors are plain Rust structs.

pub mod account_roles;
pub mod beneficiaries;
pub mod catalog;
pub mod classification;
pub mod contact_map;
pub mod digest;
pub mod error;
pub mod import;
pub mod merge;
pub mod parties;
pub mod rowutil;
pub mod service;
pub mod terms;
pub mod types;
pub mod validate;
#[cfg(test)]
mod validate_tests;

mod ddl;

pub use ddl::TENANT_DDL;
pub use error::MasterDataError;
pub use service::{
    bulk_update_parties, classify_catalog_item, create_party, import_contacts, import_party_rows,
    link_catalog_stock, map_account_role, map_contact, merge_parties, register_beneficiary,
    revise_beneficiary, update_party, upsert_catalog_item, upsert_terms, OP_ACCOUNT_ROLE_MAP,
    OP_BENEFICIARY_REGISTER, OP_BENEFICIARY_REVISE, OP_CATALOG_CLASSIFY, OP_CATALOG_LINK_STOCK,
    OP_CATALOG_UPSERT, OP_CONTACTS_IMPORT, OP_CONTACT_MAP, OP_PARTY_BULK_UPDATE, OP_PARTY_CREATE,
    OP_PARTY_IMPORT_ROWS, OP_PARTY_MERGE, OP_PARTY_UPDATE, OP_TERMS_UPSERT,
};
pub use types::{
    AccountRole, AccountRoleMapping, AccountRoleSpec, AddressInput, BeneficiaryDetail,
    BeneficiaryRevision, BeneficiaryRevisionSpec, BeneficiarySpec, BeneficiaryStatus,
    CatalogClassifySpec, CatalogItem, CatalogItemKind, CatalogItemSpec, CatalogItemStatus,
    CatalogLinkSpec, ChannelInput, ChannelKind, ContactMapSpec, DuplicateMatch, ImportReport,
    ImportSpec, LegacyContactMap, MapOrigin, Party, PartyAddress, PartyClearField,
    PartyContactChannel, PartyCreateSpec, PartyKind, PartyMergeSpec, PartyRole, PartyRoleKind,
    PartyStatus, PartyTaxIdentity, PartyUpdateSpec, PaymentTerms, Price, PriceInput,
    TaxIdentityInput, TaxIdentityKey, TaxTreatment, TermsSpec, UomDimension, UomInput,
};
