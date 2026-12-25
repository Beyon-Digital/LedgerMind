//! The §16.1/§25 constrained agent-profile registry — declarative rows.
//!
//! A profile is a *restriction*, never an authority grant: every gate the
//! profile applies is subtractive over the shared runtime's own contract
//! (`sme::contract::TOOLS`) and the caller's resolved context. The
//! declared profiles are the whole surface — `profile(id)` is the only
//! truth the dispatcher consults, so prompt or document content can add
//! nothing (the A01 injection wall carried onto the profile surface).
//!
//! Declared profiles:
//!   * `agent.ap_specialist`        — payables desk: AP aging, vendor
//!     statements, open items, bill/payment status, payment previews.
//!   * `agent.ar_specialist`        — receivables desk: AR aging, customer
//!     statements, open items, document/payment status, receipt +
//!     correction previews.
//!   * `agent.close_assistant`      — close: all reads plus recon
//!     match-confirmation previews.
//!   * `agent.controller_reviewer`  — review only: every read tool, no
//!     previews, no act mode.
//!   * `agent.copilot`              — the general chat profile: the reach
//!     tools (add a party, open a bank account, drafts, a note), each held for
//!     a person.
//!   * `agent.tax_preparer`         — the GST return operator: has a return
//!     prepared under the workspace's policy, and nothing else.
//!
//! `validate_profiles()` mechanically proves every declared row satisfies
//! the subset invariant — the container suite calls it, and `invoke`
//! re-checks each constraint at dispatch regardless.

use crate::finance::authorization::roles::capability;

use super::super::sme::types::{
    EffectClass, ToolContract, MAX_PAGE, MODE_ACT, MODE_ANALYZE, MODE_ASK,
};

/// The lane's profile-contract version.
pub const PROFILE_VERSION: &str = "agent-profiles/v1";

/// Declared profile ids.
pub const PROFILE_AP_SPECIALIST: &str = "agent.ap_specialist";
pub const PROFILE_AR_SPECIALIST: &str = "agent.ar_specialist";
pub const PROFILE_CLOSE_ASSISTANT: &str = "agent.close_assistant";
pub const PROFILE_CONTROLLER_REVIEWER: &str = "agent.controller_reviewer";
/// The general profile every Agent-mode chat runs under unless the caller names
/// a desk. It exists for the reach tools (what Copilot may stage for a person's
/// approval); it is not a command and a service principal never runs as it.
pub const PROFILE_COPILOT: &str = "agent.copilot";
/// The GST return operator. It may only have a return prepared, which its own
/// code stages; the model it runs is offered reads alone.
pub const PROFILE_TAX_PREPARER: &str = "agent.tax_preparer";

/// `agent_automations` `principal_kinds` — the principal classes a
/// profile may bind. Agent profiles run as service principals only;
/// humans use the full runtime, never a constrained profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrincipalClass {
    User,
    ServicePrincipal,
}

impl PrincipalClass {
    /// `true` when the resolved context's principal is of this class.
    pub fn matches(&self, ctx: &crate::finance::authorization::ResolvedExecutionContext) -> bool {
        matches!(
            (self, ctx.principal()),
            (
                PrincipalClass::User,
                crate::finance::authorization::Principal::User(_)
            ) | (
                PrincipalClass::ServicePrincipal,
                crate::finance::authorization::Principal::ServicePrincipal(_),
            )
        )
    }
}

/// The shared read-side allowlist — every declared read tool.
const ALL_READ_TOOLS: &[&str] = &[
    "sme.cash_movement",
    "sme.ar_aging",
    "sme.ap_aging",
    "sme.customer_statement",
    "sme.vendor_statement",
    "sme.unmatched_bank_items",
    "sme.open_items",
    "sme.document_status",
    "sme.bill_status",
    "sme.payment_status",
];

const SERVICE_PRINCIPALS: &[PrincipalClass] = &[PrincipalClass::ServicePrincipal];

const READ_MODES: &[&str] = &[MODE_ASK, MODE_ANALYZE];
const ALL_MODES: &[&str] = &[MODE_ASK, MODE_ANALYZE, MODE_ACT];

/// One declared profile — a constrained slice of the shared runtime.
pub struct AgentProfile {
    /// Public profile id (`agent.*`).
    pub id: &'static str,
    /// Contract version tag.
    pub version: &'static str,
    /// Owning domain label (display/routing only).
    pub domain: &'static str,
    /// One-line intent for the registry listing.
    pub description: &'static str,
    /// Tool allowlist — every id MUST resolve in the tool registry; a
    /// listed id that no contract declares is dead weight, never
    /// authority (validated by `validate_profiles`).
    pub tools: &'static [&'static str],
    /// Allowed modes — a subset of `{ask, analyze, act}`.
    pub modes: &'static [&'static str],
    /// Capability ceiling — a tool is reachable under this profile only
    /// when EVERY capability its contract requires is listed here. The
    /// ceiling narrows; it never grants (the caller's resolved
    /// capabilities still gate inside dispatch).
    pub capability_ceiling: &'static [&'static str],
    /// Effect ceiling — `Read` profiles can never reach preview tools.
    pub max_effect: EffectClass,
    /// Per-call pagination ceiling — the caller's `limit` is clamped to
    /// it (validated `<=` each tool contract's own `max_items`).
    pub max_items: usize,
    /// Rows-of-work ceiling — declared `<=` each contract's
    /// `budget_rows` (validated).
    pub budget_rows: i64,
    /// The principal classes this profile may bind.
    pub principal_kinds: &'static [PrincipalClass],
}

macro_rules! profile {
    ($id:literal, $domain:literal, $desc:literal, $tools:expr, $modes:expr,
     $caps:expr, $effect:expr, $items:expr, $rows:expr) => {
        AgentProfile {
            id: $id,
            version: PROFILE_VERSION,
            domain: $domain,
            description: $desc,
            tools: $tools,
            modes: $modes,
            capability_ceiling: $caps,
            max_effect: $effect,
            max_items: $items,
            budget_rows: $rows,
            principal_kinds: SERVICE_PRINCIPALS,
        }
    };
}

/// The declared profile set, each row a strict subset of the
/// shared runtime.
pub const PROFILES: &[AgentProfile] = &[
    profile!(
        "agent.ap_specialist",
        "payables",
        "AP desk agent — payables reads plus payment-preparation previews",
        &[
            "sme.ap_aging",
            "sme.vendor_statement",
            "sme.open_items",
            "sme.bill_status",
            "sme.payment_status",
            "sme.preview_record_payment",
        ],
        ALL_MODES,
        &[
            capability::PARTY_READ,
            capability::PAYMENT_RECORD,
            // Phase 2b slice 1: the draft-bill reach tool (ceilings only subtract).
            capability::BILL_DRAFT,
        ],
        EffectClass::Preview,
        50,
        200
    ),
    profile!(
        "agent.ar_specialist",
        "receivables",
        "AR desk agent — receivables reads plus receipt + correction previews",
        &[
            "sme.ar_aging",
            "sme.customer_statement",
            "sme.open_items",
            "sme.document_status",
            "sme.payment_status",
            "sme.preview_record_receipt",
            "sme.preview_correct_document",
        ],
        ALL_MODES,
        &[
            capability::PARTY_READ,
            capability::PAYMENT_RECORD,
            capability::INVOICE_DRAFT,
            capability::BILL_DRAFT,
        ],
        EffectClass::Preview,
        50,
        200
    ),
    profile!(
        "agent.close_assistant",
        "close",
        "Close-cycle agent — every read plus reconciliation match previews",
        &[
            "sme.cash_movement",
            "sme.ar_aging",
            "sme.ap_aging",
            "sme.customer_statement",
            "sme.vendor_statement",
            "sme.unmatched_bank_items",
            "sme.open_items",
            "sme.document_status",
            "sme.bill_status",
            "sme.payment_status",
            "sme.preview_confirm_match",
        ],
        ALL_MODES,
        &[capability::PARTY_READ, capability::BANK_MATCH],
        EffectClass::Preview,
        MAX_PAGE,
        200
    ),
    profile!(
        "agent.controller_reviewer",
        "controller",
        "Controller-reviewer agent — every read, no preview, no act mode",
        ALL_READ_TOOLS,
        READ_MODES,
        &[capability::PARTY_READ],
        EffectClass::Read,
        MAX_PAGE,
        500
    ),
    // Chat only: no sme tools of its own (chat already gets those by capability),
    // so its allowlist is empty. Its ceiling is the union of what the reach
    // tools it is granted need (`reach/grants.rs`); the caller's own capabilities
    // still gate every call.
    AgentProfile {
        id: PROFILE_COPILOT,
        version: PROFILE_VERSION,
        domain: "copilot",
        description: "Copilot — prepares changes across the app for a person to approve",
        tools: &[],
        modes: ALL_MODES,
        capability_ceiling: &[
            capability::PARTY_READ,
            capability::PARTY_WRITE,
            capability::PAYMENT_RECORD,
            capability::INVOICE_DRAFT,
            capability::BILL_DRAFT,
            capability::BANK_IMPORT,
            capability::BANK_MATCH,
            capability::PERIOD_CLOSE,
            capability::PAYMENT_PREPARE,
            capability::INVOICE_ISSUE,
            capability::BILL_POST,
            capability::JOURNAL_POST,
            capability::JOURNAL_ADJUST,
        ],
        max_effect: EffectClass::Preview,
        max_items: MAX_PAGE,
        budget_rows: 200,
        principal_kinds: &[PrincipalClass::User],
    },
    // It runs as the person who turned it on, never as a service principal.
    AgentProfile {
        id: PROFILE_TAX_PREPARER,
        version: PROFILE_VERSION,
        domain: "tax",
        description: "GST return operator — has returns prepared and explains them",
        tools: &[],
        modes: &[MODE_ANALYZE, MODE_ACT],
        capability_ceiling: &[capability::REPORT_EXPORT],
        max_effect: EffectClass::Preview,
        max_items: MAX_PAGE,
        budget_rows: 200,
        principal_kinds: &[PrincipalClass::User],
    },
];

/// Look a profile up by id — `None` for anything undeclared.
pub fn profile(profile_id: &str) -> Option<&'static AgentProfile> {
    PROFILES.iter().find(|p| p.id == profile_id)
}

/// The full declared set — the registry listing surface.
pub fn profiles() -> &'static [AgentProfile] {
    PROFILES
}

/// The subset invariant, mechanically proven over the live tool
/// registry: for every profile, every allowed tool must (a) resolve in
/// the registry, (b) have every contract-required capability inside the
/// ceiling, (c) be within the effect ceiling, (d) share a mode, and
/// (e) keep every declared bound at-or-below the contract's own. Any
/// violation returns a named reason — a profile that widens anything
/// fails loudly at test/boot, never silently at dispatch.
pub fn validate_profiles() -> Vec<String> {
    let mut violations = Vec::new();
    for p in PROFILES {
        for tool_id in p.tools {
            let Some(contract) = super::super::sme::contract::contract(tool_id) else {
                violations.push(format!("{}:tool_unregistered:{tool_id}", p.id));
                continue;
            };
            if !contract
                .capabilities
                .iter()
                .all(|c| p.capability_ceiling.contains(c))
            {
                violations.push(format!("{}:ceiling_insufficient:{tool_id}", p.id));
            }
            if effect_rank(contract.effect) > effect_rank(p.max_effect) {
                violations.push(format!("{}:effect_exceeded:{tool_id}", p.id));
            }
            if !contract.modes.iter().any(|m| p.modes.contains(m)) {
                violations.push(format!("{}:mode_disjoint:{tool_id}", p.id));
            }
            // The pagination ceiling binds only where a contract takes a
            // `limit` argument — elsewhere it can neither expand nor
            // inject (mirrors `gate::check_args_limit`/`effective_limit`).
            if contract.input_optional.contains(&"limit") && p.max_items > contract.max_items {
                violations.push(format!("{}:items_exceeded:{tool_id}", p.id));
            }
            if p.budget_rows > contract.budget_rows {
                violations.push(format!("{}:budget_exceeded:{tool_id}", p.id));
            }
        }
    }
    violations
}

/// Effect ordering — `Read` is strictly below `Preview`.
pub fn effect_rank(e: EffectClass) -> i32 {
    match e {
        EffectClass::Read => 0,
        EffectClass::Preview => 1,
    }
}

/// The contract each profile row references — the shared registry is the
/// only tool truth (future domain tool registries join here, never on
/// the profile itself).
pub fn contract_for(tool_id: &str) -> Option<&'static ToolContract> {
    super::super::sme::contract::contract(tool_id)
}
