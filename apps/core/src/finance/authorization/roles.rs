//! Scoped role mapping (handoff §8.1): catalog `user_role` → the fixed
//! capability vocabulary, narrowed by the membership's `granted_scopes`.
//!
//! Roles are named sets of capabilities with conditions; this module is the
//! initial static mapping — P10's policy engine owns richer conditions
//! (approval depth, separation-of-duties, per-amount limits). The mapping is
//! deny-by-default: an unknown role produces no capabilities, and every
//! capability additionally requires the perimeter scope(s) it executes
//! through (`CAPABILITY_SCOPES` below), so rescoping a membership narrows
//! the effective set without a role change.

/// §8.1 capability vocabulary (fixed tokens).
pub mod capability {
    pub const ORGANIZATION_MANAGE: &str = "organization:manage";
    pub const ENTITY_MANAGE: &str = "entity:manage";
    pub const PARTY_READ: &str = "party:read";
    pub const PARTY_WRITE: &str = "party:write";
    pub const INVOICE_DRAFT: &str = "invoice:draft";
    pub const INVOICE_ISSUE: &str = "invoice:issue";
    pub const INVOICE_CORRECT: &str = "invoice:correct";
    pub const BILL_DRAFT: &str = "bill:draft";
    pub const BILL_APPROVE: &str = "bill:approve";
    pub const BILL_POST: &str = "bill:post";
    pub const PAYMENT_RECORD: &str = "payment:record";
    pub const PAYMENT_PREPARE: &str = "payment:prepare";
    pub const PAYMENT_APPROVE: &str = "payment:approve";
    pub const PAYMENT_RELEASE: &str = "payment:release";
    pub const PAYMENT_RECONCILE: &str = "payment:reconcile";
    pub const BANK_IMPORT: &str = "bank:import";
    pub const BANK_MATCH: &str = "bank:match";
    pub const JOURNAL_POST: &str = "journal:post";
    pub const JOURNAL_ADJUST: &str = "journal:adjust";
    pub const PERIOD_CLOSE: &str = "period:close";
    pub const PERIOD_REOPEN: &str = "period:reopen";
    pub const EVIDENCE_READ: &str = "evidence:read";
    pub const EVIDENCE_MANAGE: &str = "evidence:manage";
    pub const POLICY_MANAGE: &str = "policy:manage";
    pub const REPORT_EXPORT: &str = "report:export";
    pub const AUDIT_READ: &str = "audit:read";
}

use capability::*;

/// Full capability set — SYSTEM_ADMIN and COMPANY_OWNER hold every
/// capability (COMPANY_OWNER maps to ORGANIZATION_OWNER at the org layer).
const ALL_CAPABILITIES: &[&str] = &[
    ORGANIZATION_MANAGE,
    ENTITY_MANAGE,
    PARTY_READ,
    PARTY_WRITE,
    INVOICE_DRAFT,
    INVOICE_ISSUE,
    INVOICE_CORRECT,
    BILL_DRAFT,
    BILL_APPROVE,
    BILL_POST,
    PAYMENT_RECORD,
    PAYMENT_PREPARE,
    PAYMENT_APPROVE,
    PAYMENT_RELEASE,
    PAYMENT_RECONCILE,
    BANK_IMPORT,
    BANK_MATCH,
    JOURNAL_POST,
    JOURNAL_ADJUST,
    PERIOD_CLOSE,
    PERIOD_REOPEN,
    EVIDENCE_READ,
    EVIDENCE_MANAGE,
    POLICY_MANAGE,
    REPORT_EXPORT,
    AUDIT_READ,
];

const FINANCE_MANAGER_CAPABILITIES: &[&str] = &[
    PARTY_READ,
    PARTY_WRITE,
    INVOICE_DRAFT,
    INVOICE_ISSUE,
    INVOICE_CORRECT,
    BILL_DRAFT,
    BILL_APPROVE,
    BILL_POST,
    PAYMENT_RECORD,
    PAYMENT_PREPARE,
    PAYMENT_APPROVE,
    PAYMENT_RELEASE,
    PAYMENT_RECONCILE,
    BANK_IMPORT,
    BANK_MATCH,
    JOURNAL_POST,
    JOURNAL_ADJUST,
    PERIOD_CLOSE,
    PERIOD_REOPEN,
    EVIDENCE_READ,
    EVIDENCE_MANAGE,
    REPORT_EXPORT,
    AUDIT_READ,
];

const DATA_ENTRY_CAPABILITIES: &[&str] = &[
    PARTY_READ,
    PARTY_WRITE,
    INVOICE_DRAFT,
    BILL_DRAFT,
    PAYMENT_RECORD,
    PAYMENT_PREPARE,
    BANK_IMPORT,
    BANK_MATCH,
    EVIDENCE_READ,
    EVIDENCE_MANAGE,
    REPORT_EXPORT,
];

const EXTERNAL_AUDITOR_CAPABILITIES: &[&str] =
    &[PARTY_READ, EVIDENCE_READ, REPORT_EXPORT, AUDIT_READ];

const CA_PARTNER_CAPABILITIES: &[&str] = &[
    PARTY_READ,
    INVOICE_DRAFT,
    BILL_DRAFT,
    EVIDENCE_READ,
    EVIDENCE_MANAGE,
    REPORT_EXPORT,
    AUDIT_READ,
];

/// Role → base capability set (before scope gating). Unknown roles get the
/// empty set — deny by default.
fn role_capabilities(role: &str) -> &'static [&'static str] {
    match role {
        "SYSTEM_ADMIN" | "COMPANY_OWNER" => ALL_CAPABILITIES,
        "FINANCE_MANAGER" => FINANCE_MANAGER_CAPABILITIES,
        "DATA_ENTRY" => DATA_ENTRY_CAPABILITIES,
        "EXTERNAL_AUDITOR" => EXTERNAL_AUDITOR_CAPABILITIES,
        "CA_PARTNER" => CA_PARTNER_CAPABILITIES,
        _ => &[],
    }
}

/// Perimeter scopes a capability executes through — the capability is
/// effective only when ALL listed scopes are granted on the membership.
/// Read-side capabilities hang on `ledger:read` so a membership stripped to
/// nothing loses visibility too.
fn required_scopes(capability: &str) -> &'static [&'static str] {
    match capability {
        ORGANIZATION_MANAGE | ENTITY_MANAGE | POLICY_MANAGE => &["workspace:write"],
        PARTY_READ | EVIDENCE_READ | REPORT_EXPORT | AUDIT_READ => &["ledger:read"],
        PARTY_WRITE | INVOICE_DRAFT | BILL_DRAFT | PAYMENT_RECORD | PAYMENT_PREPARE
        | BANK_IMPORT | BANK_MATCH | JOURNAL_POST | JOURNAL_ADJUST | BILL_POST
        | PAYMENT_RELEASE | PAYMENT_RECONCILE | PERIOD_CLOSE | PERIOD_REOPEN => &["ledger:write"],
        INVOICE_ISSUE | INVOICE_CORRECT | BILL_APPROVE | PAYMENT_APPROVE => &["invoice:approve"],
        EVIDENCE_MANAGE => &["media:write"],
        _ => &[],
    }
}

/// The membership's effective capability set: role base set filtered through
/// the granted perimeter scopes.
pub fn capabilities_for(role: &str, granted_scopes: &[String]) -> Vec<String> {
    role_capabilities(role)
        .iter()
        .filter(|cap| {
            required_scopes(cap)
                .iter()
                .all(|required| granted_scopes.iter().any(|s| s == required))
        })
        .map(|cap| (*cap).to_string())
        .collect()
}
