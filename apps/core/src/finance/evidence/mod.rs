//! Evidence kernel — handoff §9 made concrete.
//!
//! The "why does this row exist" substrate:
//!
//! - **`objects`/`versions`** — typed evidence records (source documents,
//!   computed artifacts, human approvals) with deterministic ids derived
//!   from content + scope. Payloads are write-once (trigger-enforced);
//!   identical content dedupes per scope.
//! - **`links`** — typed, append-only provenance edges (`SUPPORTING`,
//!   `DERIVED_FROM`, `APPROVED_BY`, `SUPERSEDES`) between evidence and the
//!   finance objects it justifies: command receipts, journal entries,
//!   media objects, other evidence. Supersession is explicit, never
//!   mutation; `ASSERTED → VERIFIED` is the only transition.
//! - **`refs`/`resolver`** — safe context references: every link assertion
//!   and resolution is scope-checked at resolve time and fails closed
//!   `RESOURCE_NOT_FOUND` without leaking existence (the §9 no-oracle
//!   rule).
//! - **`extraction`** — parser/model output bound to a version;
//!   `extracted_fields` preserved verbatim, human corrections land via a
//!   single review transition in `corrected_fields`.
//! - **`lifecycle`** — legal hold + the one-way redaction tombstone (the
//!   only mutable columns); deleting evidence is not an API.
//! - **`provenance`** — bounded ancestors/descendants walks over the edges.
//! - **`triggers`** — the document-trigger hook: the parser job offers its
//!   own usable extraction to the workspace's document trigger in the same
//!   transaction (never from the member-callable `extraction.record`).
//! - **`inbound_email`** — email-in: verified senders and per-entity routes
//!   (human-only settings commands) and the worker's IMAP pass source that
//!   registers a verified sender's attachments as documents.
//! - **`service`** — the public entrypoints: writes execute inside
//!   `uow::execute` as `evidence.*`/`extraction.*` commands (receipts,
//!   effects, audit); reads route through the tenant connection with the
//!   execution binding re-verified.
//!
//! Wiring: the controller adds `pub mod evidence;` to `finance/mod.rs` and
//! allocates the tenant_template migration that carries
//! `migrations/tenant.sql` byte-identically (see
//! `docs/finance-os/proposals/P09/registration.md`).

pub mod ddl;
pub mod digest;
pub mod document;
pub mod error;
pub mod extraction;
pub mod inbound_email;
pub mod lifecycle;
pub mod links;
pub mod objects;
pub mod provenance;
pub mod refs;
pub mod resolver;
pub mod service;
pub mod triggers;
pub mod types;
pub mod versions;

pub use ddl::TENANT_DDL;
pub use error::EvidenceError;
pub use resolver::ContextRef;
pub use types::*;
