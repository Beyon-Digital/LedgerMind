//! Capability registry — the single source of truth for what the Copilot
//! can truthfully do (Task 7A / handoff §5).
//!
//! Both the run engine (tool filtering) and future UI consume this. A
//! capability that is not registered does not exist: the model never sees
//! the tool, prompts never claim it, and the agent cannot fabricate it.

use serde::Serialize;

use crate::auth::TenantContext;
use crate::copilot::conversations::types::{RunMode, ToolEffect};
use crate::copilot::tools::{tool_specs, ToolSpec};

/// One implemented domain the Copilot may draw tools from.
#[derive(Debug, Clone, Serialize)]
pub struct Capability {
    /// Stable domain key (e.g. "ledger", "tax", "media").
    pub domain: &'static str,
    /// Domain version — bump when the domain's contract changes.
    pub version: &'static str,
    /// Tools contributed by this domain (subset of the global registry).
    pub tools: Vec<&'static str>,
}

/// Implemented domains today. Commercial/inventory/banking/payments land as
/// their tasks do (Tasks 3–6); a domain absent here contributes no tools and
/// no prompts — the agent cannot claim it.
pub fn capabilities() -> Vec<Capability> {
    vec![
        Capability {
            domain: "ledger",
            version: "1",
            tools: vec![
                "list_accounts",
                "get_account",
                "trial_balance",
                "income_statement",
                "balance_sheet",
                "general_ledger",
                "submit_journal_entry",
            ],
        },
        Capability {
            domain: "tax",
            version: "1",
            tools: vec![
                "list_tax_codes",
                "get_tax_code",
                "compute_tax",
                "create_tax_code",
                "deactivate_tax_code",
                "tax_report",
                "list_tax_packs",
                "list_tax_registrations",
                "enable_tax_pack",
                "resolve_tax",
                "post_taxed_entry",
            ],
        },
        Capability {
            domain: "media",
            version: "1",
            tools: vec![
                "list_media",
                "get_media",
                "media_upload_url",
                "delete_media",
                "extract_document_text",
            ],
        },
    ]
}

/// Tool specs the acting context may use in `mode`:
/// every tool must be registered under a capability domain AND scope-granted;
/// `Ask`/`Analyze` additionally drop non-read tools so the model physically
/// cannot propose a mutation it could never get approved.
pub fn tools_for(mode: RunMode, ctx: &TenantContext) -> Vec<ToolSpec> {
    let registered: std::collections::HashSet<&'static str> = capabilities()
        .iter()
        .flat_map(|c| c.tools.iter().copied())
        .collect();
    tool_specs()
        .into_iter()
        .filter(|spec| registered.contains(spec.name))
        .filter(|spec| ctx.scopes.iter().any(|s| s == spec.required_scope))
        .filter(|spec| match mode {
            RunMode::Act => true,
            _ => spec.effect == ToolEffect::ReadOnly,
        })
        .collect()
}

/// Wire shape for `GET /api/v1/copilot/capabilities`.
#[derive(Debug, Serialize)]
pub struct CapabilityReport {
    pub domains: Vec<CapabilityDomain>,
}

#[derive(Debug, Serialize)]
pub struct CapabilityDomain {
    pub domain: &'static str,
    pub version: &'static str,
    /// Tools visible to THIS context in each mode after scope filtering.
    pub tools: Vec<String>,
}

pub fn report(ctx: &TenantContext) -> CapabilityReport {
    let registered: std::collections::HashMap<&'static str, Vec<&'static str>> = capabilities()
        .iter()
        .map(|c| (c.domain, c.tools.clone()))
        .collect();
    let act = tools_for(RunMode::Act, ctx);
    CapabilityReport {
        domains: capabilities()
            .into_iter()
            .map(|cap| CapabilityDomain {
                domain: cap.domain,
                version: cap.version,
                tools: act
                    .iter()
                    .filter(|t| {
                        registered
                            .get(cap.domain)
                            .is_some_and(|names| names.contains(&t.name))
                    })
                    .map(|t| t.name.to_string())
                    .collect(),
            })
            .collect(),
    }
}
