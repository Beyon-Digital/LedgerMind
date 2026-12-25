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
    /// What people are paid (spec payroll-india, requirement 14).
    pub const PAYROLL_READ: &str = "payroll:read";
    pub const PAYROLL_PREPARE: &str = "payroll:prepare";
    pub const PAYROLL_APPROVE: &str = "payroll:approve";
    pub const PAYROLL_MANAGE: &str = "payroll:manage";
}

use capability::*;

/// Full capability set — SYSTEM_ADMIN and COMPANY_OWNER hold every
/// capability (COMPANY_OWNER maps to ORGANIZATION_OWNER at the org layer).
pub const ALL_CAPABILITIES: &[&str] = &[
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
    PAYROLL_READ,
    PAYROLL_PREPARE,
    PAYROLL_APPROVE,
    PAYROLL_MANAGE,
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
        ORGANIZATION_MANAGE | ENTITY_MANAGE | POLICY_MANAGE | PAYROLL_MANAGE => {
            &["workspace:write"]
        }
        PARTY_READ | EVIDENCE_READ | REPORT_EXPORT | AUDIT_READ | PAYROLL_READ => &["ledger:read"],
        PARTY_WRITE | INVOICE_DRAFT | BILL_DRAFT | PAYMENT_RECORD | PAYMENT_PREPARE
        | BANK_IMPORT | BANK_MATCH | JOURNAL_POST | JOURNAL_ADJUST | BILL_POST
        | PAYMENT_RELEASE | PAYMENT_RECONCILE | PERIOD_CLOSE | PERIOD_REOPEN | PAYROLL_PREPARE => {
            &["ledger:write"]
        }
        INVOICE_ISSUE | INVOICE_CORRECT | BILL_APPROVE | PAYMENT_APPROVE | PAYROLL_APPROVE => {
            &["invoice:approve"]
        }
        EVIDENCE_MANAGE => &["media:write"],
        _ => &[],
    }
}

/// Whether the granted scopes let this capability take effect.
pub fn scopes_allow(capability: &str, granted_scopes: &[String]) -> bool {
    required_scopes(capability)
        .iter()
        .all(|required| granted_scopes.iter().any(|s| s == required))
}

/// The membership's effective capability set: role base set filtered through
/// the granted perimeter scopes.
pub fn capabilities_for(role: &str, granted_scopes: &[String]) -> Vec<String> {
    role_capabilities(role)
        .iter()
        .filter(|cap| scopes_allow(cap, granted_scopes))
        .map(|cap| (*cap).to_string())
        .collect()
}

/// What a context reports as its role when the capabilities come from a role
/// the workspace defined, or from an API key.
pub const CUSTOM: &str = "CUSTOM";
pub const API_KEY: &str = "API_KEY";

/// The built-in role stored beside a custom role or a key (`access.sql`).
pub const BASE_OF_CHOSEN: &str = "DATA_ENTRY";

/// Capabilities no custom role may hold: they are the owner's alone.
pub const OWNER_ONLY: &[&str] = &[ORGANIZATION_MANAGE];

/// Capabilities no API key may hold: managing the workspace, approving, and
/// releasing money need a person, and what people are paid is for people only.
pub const NEVER_FOR_KEYS: &[&str] = &[
    ORGANIZATION_MANAGE,
    ENTITY_MANAGE,
    POLICY_MANAGE,
    BILL_APPROVE,
    PAYMENT_APPROVE,
    PAYMENT_RELEASE,
    PAYROLL_READ,
    PAYROLL_PREPARE,
    PAYROLL_APPROVE,
    PAYROLL_MANAGE,
];

/// Scopes a custom role may add by name. Tax work and Copilot are gated by
/// scope and have no capability to choose.
pub const EXTRA_SCOPES: &[&str] = &["tax:read", "tax:write", "copilot:write"];

/// The effective set of a list somebody chose: known capabilities, none that
/// `never` names, narrowed by the scopes like a built-in role's.
fn chosen(list: &[String], never: &[&str], granted_scopes: &[String]) -> Vec<String> {
    ALL_CAPABILITIES
        .iter()
        .filter(|cap| list.iter().any(|c| c == *cap) && !never.contains(*cap))
        .filter(|cap| scopes_allow(cap, granted_scopes))
        .map(|cap| (*cap).to_string())
        .collect()
}

/// Where a membership's capabilities come from, as the catalogue says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    BuiltIn(String),
    /// A role the workspace defined; `None` when it is no longer active.
    Custom(Option<Vec<String>>),
    ApiKey(Vec<String>),
}

impl Source {
    /// Read from a membership row that selects `role`, `custom_role_id`,
    /// `custom_capabilities` and `key_capabilities` ([`SOURCE_COLUMNS`]).
    pub fn from_row(row: &sea_orm::QueryResult) -> Result<Source, sea_orm::DbErr> {
        if let Some(list) = row.try_get::<Option<Vec<String>>>("", "key_capabilities")? {
            return Ok(Source::ApiKey(list));
        }
        if row
            .try_get::<Option<String>>("", "custom_role_id")?
            .is_some()
        {
            return Ok(Source::Custom(row.try_get("", "custom_capabilities")?));
        }
        Ok(Source::BuiltIn(row.try_get("", "role")?))
    }

    /// The role a context reports.
    pub fn role(&self) -> &str {
        match self {
            Source::BuiltIn(role) => role,
            Source::Custom(_) => CUSTOM,
            Source::ApiKey(_) => API_KEY,
        }
    }

    /// The effective capabilities under these scopes.
    pub fn capabilities(&self, granted_scopes: &[String]) -> Vec<String> {
        match self {
            Source::BuiltIn(role) => capabilities_for(role, granted_scopes),
            Source::Custom(list) => {
                chosen(list.as_deref().unwrap_or(&[]), OWNER_ONLY, granted_scopes)
            }
            Source::ApiKey(list) => chosen(list, NEVER_FOR_KEYS, granted_scopes),
        }
    }
}

/// The columns [`Source::from_row`] reads, for a query over
/// `entity_memberships m` with [`SOURCE_JOINS`].
pub const SOURCE_COLUMNS: &str = "m.role::text AS role, \
     m.custom_role_id::text AS custom_role_id, wr.name AS custom_role_name, \
     wr.capabilities AS custom_capabilities, ak.capabilities AS key_capabilities";
pub const SOURCE_JOINS: &str = "LEFT JOIN global_catalog.workspace_roles wr \
       ON wr.id = m.custom_role_id AND wr.status = 'ACTIVE' \
     LEFT JOIN global_catalog.api_keys ak ON ak.id = m.service_principal_id";

/// The scopes a set of chosen capabilities needs, with reading the workspace's
/// own settings, and its files when it may read evidence.
pub fn scopes_for(capabilities: &[String]) -> Vec<String> {
    let mut scopes = vec!["workspace:read"];
    for capability in capabilities {
        scopes.extend(required_scopes(capability));
        if capability == EVIDENCE_READ {
            scopes.push("media:read");
        }
    }
    scopes.sort_unstable();
    scopes.dedup();
    scopes.into_iter().map(str::to_string).collect()
}
