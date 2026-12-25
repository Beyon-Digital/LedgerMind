//! Commercial document kernel (C02): the shared document calculator,
//! transactional numbering, and the immutable draft→issue→correction
//! state machines for invoices, bills, quotes, credit and debit notes.
//!
//! One deterministic calculator ([`calc`]) serves every kind, preview and
//! posting; one counter-table mechanism allocates numbers under a row
//! lock inside the issuing transaction (never `MAX(number)+1`, never a
//! gapless promise); one issue path ([`issue::issue_document`]) freezes
//! the canonical snapshot, cites it as evidence, and commits the journal
//! through the posting bridge — atomically.
//!
//! The tenant schema lives in `migrations/tenant.sql` (see [`ddl`]); the
//! same bytes are proposed for the tenant_template migration registry —
//! see `docs/finance-os/proposals/C02/`.

pub mod calc;
pub mod corrections;
pub mod ddl;
pub mod determine;
pub mod digest;
pub mod draft_tax;
pub mod drafts;
pub mod error;
pub mod gst_facts;
pub mod input_credit;
pub mod issue;
pub mod issue_tax;
pub mod posting;
pub mod printed_seller;
pub mod rows;
pub mod rowutil;
pub mod service;
pub mod stamp;
pub mod tax;
pub mod tax_registration;
pub mod types;
pub mod unsaved;
pub mod withholding;

pub use calc::{
    calculate, CalcInput, CalcLineInput, CalculatedDocument, CalculatedLine, DocDiscount,
    ResidualEntry, ResidualKind, TaxComponentCalc,
};
pub use error::DocumentError;
pub use issue::IssueOutcome;
pub use service::{
    cancel_replace, correct_document, discard_document, draft_document, fulfill_document,
    issue_document, update_document, upsert_series, void_document, OP_CANCEL_REPLACE, OP_CORRECT,
    OP_DISCARD, OP_DRAFT, OP_FULFILL, OP_ISSUE, OP_SERIES_UPSERT, OP_UPDATE, OP_VOID,
};
pub use types::*;
