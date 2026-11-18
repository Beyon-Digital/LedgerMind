//! `finance::extensions` — X05 trusted extension/country-pack manifest
//! + SDK (handoff §15.5, §19, §25).
//!
//! The lane provides a **versioned manifest registry** — not a plugin
//! host. Exactly two trust tiers exist (`types::ExtensionKind`):
//!
//! - **TRUSTED_MODULE** — the manifest *describes* a module already
//!   compiled into this binary; `module_entry` must name the
//!   compile-time `manifest::TRUSTED_MODULES` allowlist. The manifest
//!   can never introduce code.
//! - **COUNTRY_PACK** — data-only jurisdiction packs: effective-dated
//!   tax/reporting/numbering/payment-file config rows with source
//!   references + reviewer/version metadata. Packs own no schema and no
//!   migrations.
//!
//! Because the manifest schema is closed (`manifest::parse_manifest`
//! denies unknown fields at every level) and `ExtensionKind` has no
//! native/third-party variant, arbitrary third-party code or SQL under
//! application DB credentials is **architecturally impossible** — there
//! is no field that could express it. Untrusted plugin execution would
//! need a separately-designed sandbox; it does not exist here, and
//! capability advertisement never implies execution.
//!
//! Surfaces:
//! - `manifest` — the closed-schema typed manifest validator
//!   (`parse_manifest`), `manifest_hash`, `compat_covers`,
//!   `TRUSTED_MODULES`;
//! - `service` — `policy:manage` commands
//!   (`register_pack` / `append_config` / `review_config` /
//!   `activate_pack` / `suspend_pack`) over `uow::execute`, and
//!   `audit:read` reads (`list_packs`, `get_pack`, `list_capabilities`,
//!   `capability_for`, `list_activations`);
//! - `advertise` — honest capability advertisement: only ACTIVATED,
//!   compatibility-passing packs, scope-filtered;
//! - `ddl::TENANT_DDL` — `extension_packs`, `extension_pack_config_rows`,
//!   `extension_activations` (append-only event log).

mod activation;
mod advertise;
pub mod ddl;
mod digest;
mod error;
pub mod install;
pub mod manifest;
mod registry;
mod rows;
mod rowutil;
pub mod service;
pub mod types;

pub use error::ExtensionError;
pub use manifest::TRUSTED_MODULES;
pub use types::*;
