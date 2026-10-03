//! The §16.1 tool registry for the SME lane — declarative contracts.
//!
//! Registration is declarative: `contract(id)` is the only truth the
//! dispatcher consults. A resolved document, prompt content, or cached
//! state can add NOTHING here — the capability + mode checks happen
//! against these rows before any domain call (the A01 injection wall
//! carried onto the tool surface).

use crate::finance::authorization::roles::capability;

use super::types::{
    EffectClass, Freshness, ResultSemantics, SensitivePolicy, ToolContract, MAX_PAGE, MODE_ACT,
    MODE_ANALYZE, MODE_ASK, TOOL_VERSION,
};

const READ_MODES: &[&str] = &[MODE_ASK, MODE_ANALYZE];
const ACT_MODES: &[&str] = &[MODE_ACT];

const CAP_PARTY_READ: &[&str] = &[capability::PARTY_READ];
const CAP_PAYMENT_RECORD: &[&str] = &[capability::PAYMENT_RECORD];
const CAP_BANK_MATCH: &[&str] = &[capability::BANK_MATCH];
/// `commercial.document.correct` proposals gate on the side's draft
/// capability — the correction capability (`invoice:correct` /
/// `bill:approve`) is what the bound approval requires of the APPROVER,
/// not what the proposing principal holds (§16.3: the agent proposes,
/// the approval binds the write capability).
const CAP_CORRECT: &[&str] = &[capability::INVOICE_DRAFT, capability::BILL_DRAFT];

macro_rules! read_tool {
    ($id:literal, $domain:literal, $desc:literal, $req:expr, $opt:expr, $max:expr, $cur:expr, $fresh:expr) => {
        ToolContract {
            id: $id,
            version: TOOL_VERSION,
            domain: $domain,
            description: $desc,
            input_required: $req,
            input_optional: $opt,
            effect: EffectClass::Read,
            capabilities: CAP_PARTY_READ,
            modes: READ_MODES,
            max_items: $max,
            cursor: $cur,
            freshness: $fresh,
            timeout_ms: 10_000,
            budget_rows: 500,
            cited_evidence: true,
            sensitive: SensitivePolicy::DomainRowsOnly,
            semantics: ResultSemantics::CitedFacts,
        }
    };
}

macro_rules! preview_tool {
    ($id:literal, $domain:literal, $desc:literal, $req:expr, $opt:expr, $caps:expr, $sensitive:expr) => {
        ToolContract {
            id: $id,
            version: TOOL_VERSION,
            domain: $domain,
            description: $desc,
            input_required: $req,
            input_optional: $opt,
            effect: EffectClass::Preview,
            capabilities: $caps,
            modes: ACT_MODES,
            max_items: 1,
            cursor: false,
            freshness: Freshness::BoundRows,
            timeout_ms: 15_000,
            budget_rows: 200,
            cited_evidence: true,
            sensitive: $sensitive,
            semantics: ResultSemantics::PreviewArtifact,
        }
    };
}

/// The lane's declared tool set — §16.1 rows.
pub const TOOLS: &[ToolContract] = &[
    read_tool!(
        "sme.cash_movement",
        "reporting",
        "cash position + movement between two cutoffs with cited figures and unmatched bank items",
        &["to"],
        &["from", "book_id", "currency"],
        64,
        false,
        Freshness::SnapshotPinned
    ),
    read_tool!(
        "sme.ar_aging",
        "receivables",
        "open receivables aging at a cutoff — bucketed residuals per party",
        &["as_of"],
        &["party_id", "book_id", "currency", "bucket_days", "limit", "cursor"],
        MAX_PAGE,
        true,
        Freshness::SnapshotPinned
    ),
    read_tool!(
        "sme.ap_aging",
        "payables",
        "open payables aging at a cutoff — bucketed residuals per party",
        &["as_of"],
        &["party_id", "book_id", "currency", "bucket_days", "limit", "cursor"],
        MAX_PAGE,
        true,
        Freshness::SnapshotPinned
    ),
    read_tool!(
        "sme.customer_statement",
        "statements",
        "customer statement for a party over a range — opening/closing + cited lines",
        &["party_id", "from", "to"],
        &["book_id", "currency", "limit", "cursor"],
        MAX_PAGE,
        true,
        Freshness::SnapshotPinned
    ),
    read_tool!(
        "sme.vendor_statement",
        "statements",
        "vendor statement for a party over a range — opening/closing + cited lines",
        &["party_id", "from", "to"],
        &["book_id", "currency", "limit", "cursor"],
        MAX_PAGE,
        true,
        Freshness::SnapshotPinned
    ),
    read_tool!(
        "sme.unmatched_bank_items",
        "reconciliation",
        "bank statement lines still awaiting matching (recon QUEUED) — bounded page",
        &[],
        &["bank_account_id", "from", "to", "limit", "cursor"],
        MAX_PAGE,
        true,
        Freshness::BoundRows
    ),
    read_tool!(
        "sme.open_items",
        "settlements",
        "open receivable/payable items — the payable-side obligations a payment would settle",
        &["side"],
        &["party_id", "lifecycle", "limit", "cursor"],
        MAX_PAGE,
        true,
        Freshness::BoundRows
    ),
    read_tool!(
        "sme.document_status",
        "commercial",
        "one commercial document's lifecycle + totals + downstream open-item/bill linkage",
        &["header_id"],
        &[],
        8,
        false,
        Freshness::BoundRows
    ),
    read_tool!(
        "sme.bill_status",
        "payables",
        "one registered bill's lifecycle, post stamps and event journal",
        &["bill_id"],
        &[],
        32,
        false,
        Freshness::BoundRows
    ),
    read_tool!(
        "sme.payment_status",
        "settlements",
        "one payment record's lifecycle, unapplied residual and refs",
        &["payment_id"],
        &[],
        1,
        false,
        Freshness::BoundRows
    ),
    preview_tool!(
        "sme.preview_record_payment",
        "settlements",
        "propose `payments.payment.record` — typed residual diff + bound-approval requirement, never executed",
        &["funding_account_id", "amount", "currency", "accounting_date", "source_ref"],
        &["party_id", "book_id", "channel", "beneficiary_id", "evidence_id", "targets", "idempotency_key"],
        CAP_PAYMENT_RECORD,
        SensitivePolicy::MaskedRails
    ),
    preview_tool!(
        "sme.preview_record_receipt",
        "settlements",
        "propose `payments.receipt.record` — typed residual diff + bound-approval requirement, never executed",
        &["funding_account_id", "amount", "currency", "accounting_date", "source_ref"],
        &["party_id", "book_id", "channel", "evidence_id", "targets", "idempotency_key"],
        CAP_PAYMENT_RECORD,
        SensitivePolicy::MaskedRails
    ),
    preview_tool!(
        "sme.preview_confirm_match",
        "reconciliation",
        "propose `recon.match.confirm` on a PROPOSED match — binds the observed match row_version",
        &["match_id", "expected_version"],
        &["idempotency_key"],
        CAP_BANK_MATCH,
        SensitivePolicy::DomainRowsOnly
    ),
    preview_tool!(
        "sme.preview_correct_document",
        "commercial",
        "propose `commercial.document.correct` — the canonical correction note bound to the observed original version",
        &["original_header_id", "expected_original_version", "accounting_date"],
        &["series_id", "reason", "issue_date", "memo", "idempotency_key"],
        CAP_CORRECT,
        SensitivePolicy::DomainRowsOnly
    ),
];

/// Look a contract up by tool id — `None` for anything undeclared.
pub fn contract(tool_id: &str) -> Option<&'static ToolContract> {
    TOOLS.iter().find(|t| t.id == tool_id)
}

/// The full declared set — the registry listing surface.
pub fn tools() -> &'static [ToolContract] {
    TOOLS
}
