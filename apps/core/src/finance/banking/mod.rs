//! Banking (§12 K01) — entity-scoped bank accounts and the staged,
//! deduplicating statement-import pipeline.
//!
//! Contract:
//!  * One `bank_accounts` row per declared account —
//!    `UNIQUE(entity_id, account_key)` is the claim; the raw account
//!    number never lands here (`external_ref_masked` display only).
//!  * Stage ≠ parse ≠ commit. `banking.import.stage` records the raw
//!    source + pinned parser + DECLARED mapping (CSV mappings are
//!    explicit column bindings, never guessed) + evidence provenance,
//!    then enqueues `banking.import.process`. `banking.import.parse`
//!    normalizes content into `bank_import_rows`; malformed rows stage
//!    with `parse_error` + raw preview and surface as WorkItems, as do
//!    unmapped source fields — assumptions live on the import record.
//!    `banking.import.commit` writes `bank_statement_lines`.
//!  * Source-row identity is content-derived (`source_row_key`:
//!    provider-ref rows dedupe across files, file rows dedupe per
//!    source digest) — re-imports claim, never insert twice.
//!  * Equal-value ambiguity is PRESERVED: a fingerprint collision
//!    (same booking date+amount+currency+direction, different
//!    provenance) flags the whole group `ambiguous` and raises a
//!    `bank.line.ambiguous` WorkItem — no silent dedupe deletes a row.
//!  * Commit NEVER posts a journal — lines land `recon_status =
//!    'QUEUED'` for the matching lane (K02/K03).
//!  * The bank-import trigger (`triggers`) is offered each commit that
//!    lands a new line, in the commit's own transaction; the run it queues
//!    only reads and proposes, and never writes.
//!  * Serde-free: callers hand `serde_json::json!` payloads to
//!    `service::*`; row mirrors are plain Rust structs.

pub mod accounts;
pub mod commit;
pub mod digest;
pub mod error;
pub mod imports;
pub mod mapping;
pub mod parsers;
pub mod rowutil;
pub mod rules;
pub mod service;
pub mod triggers;
pub mod types;
pub mod xml;

mod ddl;
#[cfg(test)]
mod format_props;

pub use ddl::TENANT_DDL;
pub use error::BankingError;
pub use service::{
    commit_import, open_bank_account, parse_import, run_imports_once, stage_import,
    update_bank_account, IMPORT_JOB_HANDLER,
};
pub use types::{
    AccountStatus, BankAccountRow, BankAccountSpec, BankAccountUpdateSpec, BankImportRow,
    BankLineRow, Connector, ImportRun, ImportSourceKind, ImportStageSpec, ImportStatus,
    PostingRole, StagedRow, StagedRowStatus,
};
