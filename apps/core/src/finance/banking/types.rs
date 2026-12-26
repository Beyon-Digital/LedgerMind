//! Banking domain types — bounded specs + row projections for the
//! bank-account model, the staged import record, staged rows, and the
//! committed bank-statement-line surface (handoff §12.1).
//!
//! Amount conventions: exact `NUMERIC(28,4)` decimal TEXT end to end —
//! no floats, ever (contracts/v1/precision-and-rounding.md). Dates are
//! ISO `YYYY-MM-DD` text parsed by the SQL layer; the parser layer
//! normalizes every source-format date to that contract before staging.

use uuid::Uuid;

// ---------------------------------------------------------------------------
// Bounds (same discipline as commands/types.rs — caller input never grows
// past a recorded bound).
// ---------------------------------------------------------------------------

/// Longest accepted `account_key` — `bank_accounts.account_key` is
/// VARCHAR(128).
pub const MAX_ACCOUNT_KEY_LEN: usize = 128;
/// Longest accepted `source_name` / reference field.
pub const MAX_KEY_LEN: usize = 255;
/// Longest accepted display name / institution.
pub const MAX_NAME_LEN: usize = 255;
/// Longest accepted masked external reference.
pub const MAX_REF_LEN: usize = 64;
/// Longest accepted description / parse_error text.
pub const MAX_TEXT_LEN: usize = 4096;
/// Largest accepted source payload — 4 MiB. The raw bytes sit on the
/// `bank_imports` row (BYTEA), never in the command payload (64 KiB).
pub const MAX_CONTENT_BYTES: usize = 4 * 1024 * 1024;
/// Largest `content` byte list accepted INLINE on the `banking.import.stage`
/// wire payload — 8 KiB keeps the worst-case JSON encoding (~4 chars/byte,
/// ~32 KiB) inside the 64 KiB envelope bound. Larger statements stage by
/// `evidence_id` reference instead (media-anchored bytes, server-resolved).
pub const MAX_INLINE_CONTENT_BYTES: usize = 8 * 1024;
/// Largest accepted mapping template — 16 KiB (workflow JSON bound).
pub const MAX_MAPPING_BYTES: usize = 16 * 1024;
/// Largest staged-row count per import — parser output is bounded by the
/// content bound anyway; this is the explicit review-surface bound.
pub const MAX_ROWS_PER_IMPORT: usize = 65_536;
/// Longest accepted JSON side-channel per staged row (`raw`).
pub const MAX_ROW_JSON_BYTES: usize = 16 * 1024;

// ---------------------------------------------------------------------------
// Bank accounts
// ---------------------------------------------------------------------------

/// How the account's statement rows reach the ledger — the connector the
/// entity declared at open time (§12.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Connector {
    Csv,
    Ofx,
    Qfx,
    Mt940,
    Camt053,
    Manual,
}

impl Connector {
    pub fn as_str(&self) -> &'static str {
        match self {
            Connector::Csv => "CSV",
            Connector::Ofx => "OFX",
            Connector::Qfx => "QFX",
            Connector::Mt940 => "MT940",
            Connector::Camt053 => "CAMT053",
            Connector::Manual => "MANUAL",
        }
    }
}

/// Which posting role the account plays for K02/K03 matching — the
/// ledger account or the clearing (suspense) account. K01 stores the
/// declaration; matching consumes it later.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PostingRole {
    Ledger,
    Clearing,
}

impl PostingRole {
    pub fn as_str(&self) -> &'static str {
        match self {
            PostingRole::Ledger => "LEDGER",
            PostingRole::Clearing => "CLEARING",
        }
    }
}

/// Account lifecycle — `CLOSED` is terminal (a reopened account is a NEW
/// row under a new key, same discipline as C01 roles).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccountStatus {
    Active,
    Closed,
}

impl AccountStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            AccountStatus::Active => "ACTIVE",
            AccountStatus::Closed => "CLOSED",
        }
    }
}

/// `banking.account.open` input — the caller-declared account material.
/// `account_key` is the stable per-entity identity (UNIQUE); the raw
/// account number never lands here — only `external_ref_masked` (masked
/// display, same rule as C01 beneficiary details, §19.2).
#[derive(Debug, Clone)]
pub struct BankAccountSpec {
    pub account_key: String,
    pub display_name: String,
    pub institution: Option<String>,
    pub currency: String,
    pub external_ref_masked: String,
    pub connector: Connector,
    pub posting_role: PostingRole,
    pub ledger_account_id: Option<Uuid>,
    pub clearing_account_id: Option<Uuid>,
    pub party_id: Option<Uuid>,
}

/// `banking.account.update` input — mutable fields only; identity
/// columns are trigger-frozen. `status` supports `Active → Closed`.
#[derive(Debug, Clone)]
pub struct BankAccountUpdateSpec {
    pub bank_account_id: Uuid,
    pub expected_version: i64,
    pub display_name: Option<String>,
    pub institution: Option<String>,
    pub ledger_account_id: Option<Uuid>,
    pub clearing_account_id: Option<Uuid>,
    pub party_id: Option<Uuid>,
    pub status: Option<AccountStatus>,
}

/// A `bank_accounts` row.
#[derive(Debug, Clone)]
pub struct BankAccountRow {
    pub bank_account_id: Uuid,
    pub entity_id: Uuid,
    pub party_id: Option<Uuid>,
    pub account_key: String,
    pub display_name: String,
    pub institution: Option<String>,
    pub currency: String,
    pub external_ref_masked: String,
    pub connector: String,
    pub posting_role: String,
    pub ledger_account_id: Option<Uuid>,
    pub clearing_account_id: Option<Uuid>,
    pub status: String,
    pub row_version: i64,
}

// ---------------------------------------------------------------------------
// Imports
// ---------------------------------------------------------------------------

/// Wire format the source file is in — the parser pin resolves the
/// actual adapter (`Qfx` shares the OFX SGML adapter; `Mt940` and `Camt053`
/// each have their own).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportSourceKind {
    Csv,
    Ofx,
    Qfx,
    Mt940,
    Camt053,
}

impl ImportSourceKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            ImportSourceKind::Csv => "CSV",
            ImportSourceKind::Ofx => "OFX",
            ImportSourceKind::Qfx => "QFX",
            ImportSourceKind::Mt940 => "MT940",
            ImportSourceKind::Camt053 => "CAMT053",
        }
    }
}

/// `banking.import.stage` input. `content` is the raw source bytes —
/// stored verbatim on the import row for provenance (§12.1 + P09
/// evidence) — either decoded from the wire (inline, bounded by
/// `MAX_INLINE_CONTENT_BYTES`) or resolved server-side from the
/// evidence-anchored media object the caller named. `mapping` is the
/// caller-declared field template the parser applies verbatim (CSV) or
/// `{}` for self-describing formats (OFX/QFX/MT940/CAMT.053). `parser_name`/
/// `parser_version` pin the adapter — never guessed from content.
#[derive(Debug, Clone)]
pub struct ImportStageSpec {
    pub bank_account_id: Uuid,
    pub source_kind: ImportSourceKind,
    pub source_name: String,
    pub content: Vec<u8>,
    pub parser_name: String,
    pub parser_version: i32,
    pub mapping: serde_json::Value,
    /// A person checks the lines before they are committed: no job is queued,
    /// so only their own `banking.import.commit` puts them in.
    pub review: bool,
}

/// Import lifecycle — `FAILED` exists for a driver-recorded permanent
/// failure; lifecycle moves happen only inside commands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportStatus {
    Staged,
    Parsed,
    Committed,
    Failed,
}

impl ImportStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            ImportStatus::Staged => "STAGED",
            ImportStatus::Parsed => "PARSED",
            ImportStatus::Committed => "COMMITTED",
            ImportStatus::Failed => "FAILED",
        }
    }
}

/// A `bank_imports` row (content bytes excluded — heavy).
#[derive(Debug, Clone)]
pub struct BankImportRow {
    pub import_id: Uuid,
    pub entity_id: Uuid,
    pub bank_account_id: Uuid,
    pub source_kind: String,
    pub source_name: String,
    pub source_sha256: String,
    pub content_bytes: i64,
    pub parser_name: String,
    pub parser_version: i32,
    pub mapping: serde_json::Value,
    pub status: String,
    pub stats: serde_json::Value,
    pub assumptions: serde_json::Value,
    pub unmapped_fields: serde_json::Value,
    pub evidence_id: Option<Uuid>,
    /// Lines a bank rule set to auto-apply posted right after the commit.
    pub posted_by_rules: i64,
    pub row_version: i64,
}

/// Staged-row lifecycle — `PARSED` rows are commit candidates;
/// `MALFORMED` stay visible forever (raw + parse_error); `COMMITTED`
/// produced a bank line; `DUPLICATE` claimed an already-committed
/// source_row_key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StagedRowStatus {
    Parsed,
    Malformed,
    Committed,
    Duplicate,
}

impl StagedRowStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            StagedRowStatus::Parsed => "PARSED",
            StagedRowStatus::Malformed => "MALFORMED",
            StagedRowStatus::Committed => "COMMITTED",
            StagedRowStatus::Duplicate => "DUPLICATE",
        }
    }
}

/// A `bank_import_rows` row — normalized parse output or a visible
/// malformed record.
#[derive(Debug, Clone)]
pub struct StagedRow {
    pub staged_row_id: Uuid,
    pub import_id: Uuid,
    pub row_index: i64,
    pub source_row_key: String,
    pub provider_ref: Option<String>,
    pub line_fingerprint: Option<String>,
    pub booking_date: Option<String>,
    pub value_date: Option<String>,
    pub amount: Option<String>,
    pub currency: Option<String>,
    pub direction: Option<String>,
    pub description: Option<String>,
    pub reference: Option<String>,
    pub payee: Option<String>,
    pub raw: serde_json::Value,
    pub status: String,
    pub parse_error: Option<String>,
    pub bank_line_id: Option<Uuid>,
}

/// A `bank_statement_lines` row — the committed reconciliation input.
#[derive(Debug, Clone)]
pub struct BankLineRow {
    pub bank_line_id: Uuid,
    pub import_id: Uuid,
    pub staged_row_id: Uuid,
    pub source_row_key: String,
    pub provider_ref: Option<String>,
    pub line_fingerprint: String,
    pub booking_date: String,
    pub value_date: Option<String>,
    pub amount: String,
    pub currency: String,
    pub direction: String,
    pub ambiguous: bool,
    pub recon_status: String,
}

/// One job's outcome inside `run_imports_once` — mirrors `BatchRun`.
#[derive(Debug, Clone)]
pub struct ImportRun {
    pub job_id: Uuid,
    pub succeeded: bool,
    pub outcome_json: Option<serde_json::Value>,
    pub error: Option<crate::finance::commands::error::CommandError>,
}
