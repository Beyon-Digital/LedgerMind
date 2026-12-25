//! Capability registry — the single source of truth for what the Copilot
//! can truthfully do (Task 7A / handoff §5, HC06 LM-PAR-05).
//!
//! Both the run engine (tool filtering) and future UI consume this. A
//! capability that is not registered does not exist: the model never sees
//! the tool, prompts never claim it, and the agent cannot fabricate it.
//!
//! `sme.*` tools carry a second gate beyond perimeter scopes: their
//! contract declares a canonical capability set (§16.1), and the tool is
//! advertised only when the acting context RESOLVES on the canonical lane
//! (activated tenant, catalog principal) and holds at least one declared
//! capability. Unauthorized or unactivated contexts simply never see the
//! tools — the advertised set is exactly the invocable set.

use serde::Serialize;

use crate::accounting::canonical::{self, LaneScope};
use crate::auth::TenantContext;
use crate::copilot::conversations::types::{RunMode, ToolEffect};
use crate::copilot::tools::{tool_specs, ToolSpec};
use crate::db::{self, DbRegistry};
use crate::finance::authorization::{self, RequestSelection, ResolvedExecutionContext};
use crate::finance::copilot::sme;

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
            version: "3",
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
                "get_gst_draft",
                "preview_gst_draft",
                "get_tax_profile",
                "list_profile_tax_engines",
                "preview_profile_tax",
                "get_tax_calendar",
                "get_tax_return",
                "get_gstr2b_reconciliation",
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
        // Every read the app's screens use, and reports shaped from them.
        Capability {
            domain: "app",
            version: "1",
            tools: vec!["app_reads", "app_read", "build_report"],
        },
        // Live data: the internet tools share one switch (`COPILOT_WEB_TOOLS`),
        // checked where the visible set is built; the date needs no network.
        Capability {
            domain: "web",
            version: "1",
            tools: vec![
                "current_datetime",
                "app_screens",
                "web_search",
                "web_fetch",
                "exchange_rate",
            ],
        },
        // §16.1 SME lane — registered under its own contract version; the
        // per-context filter (modes ∩ canonical capabilities) applies in
        // `tools_for`, mirroring `sme::invoke`'s gates so discovery can
        // never advertise a tool the fence would refuse.
        Capability {
            domain: "sme",
            version: sme::TOOL_VERSION,
            tools: sme::tools().iter().map(|contract| contract.id).collect(),
        },
    ]
}

/// Resolve the acting context's canonical execution context through the
/// copilot channel — `None` when the tenant is not activated, the
/// principal cannot resolve, or any infrastructure read fails. Absence
/// here means every `sme.*` tool stays unadvertised AND uninvocable
/// (fail closed). `pub(crate)`: `tools::sme_dispatch` resolves through
/// the exact same path so invocation can never disagree with
/// advertisement.
pub(crate) async fn canonical_ctx(
    registry: &DbRegistry,
    ctx: &TenantContext,
) -> Option<ResolvedExecutionContext> {
    let target = db::routing::resolve_target(registry, ctx).await.ok()?;
    let lane = db::with_tenant_connection(registry, target, |tx| {
        Box::pin(async move {
            canonical::scope(tx)
                .await
                .map_err(crate::errors::PersistenceError::from)
        })
    })
    .await
    .ok()?;
    let (entity_id, book_id) = match lane {
        LaneScope::Canonical { entity_id, book_id } => (entity_id, book_id),
        LaneScope::Legacy => return None,
    };
    let selection = RequestSelection {
        entity_id: Some(entity_id),
        book_id,
        ..RequestSelection::default()
    };
    let fctx = authorization::resolve_mcp(registry, ctx, &selection)
        .await
        .ok()?;
    (fctx.entity_id() == entity_id).then_some(fctx)
}

/// The `sme.*` tools permitted for `fctx` under `mode` — the contract's
/// declared mode list plus an ANY-of check on its declared capabilities,
/// the same gates `sme::invoke` enforces.
fn sme_permitted(
    fctx: &ResolvedExecutionContext,
    mode: RunMode,
) -> std::collections::HashSet<&'static str> {
    sme::tools()
        .iter()
        .filter(|contract| contract.modes.contains(&mode.as_str()))
        .filter(|contract| {
            contract
                .capabilities
                .iter()
                .any(|cap| fctx.has_capability(cap))
        })
        .map(|contract| contract.id)
        .collect()
}

/// Tool specs the acting context may use in `mode`:
/// every tool must be registered under a capability domain AND scope-granted;
/// `Ask`/`Analyze` additionally drop non-read tools so the model physically
/// cannot propose a mutation it could never get approved. `sme.*` tools must
/// additionally pass their canonical capability gate.
fn visible_for(
    mode: RunMode,
    ctx: &TenantContext,
    fctx: Option<&ResolvedExecutionContext>,
    tax_read: bool,
) -> Vec<ToolSpec> {
    let registered: std::collections::HashSet<&'static str> = capabilities()
        .iter()
        .flat_map(|c| c.tools.iter().copied())
        .collect();
    let sme_allowed = fctx.map(|f| sme_permitted(f, mode)).unwrap_or_default();
    tool_specs()
        .into_iter()
        .filter(|spec| registered.contains(spec.name))
        .filter(|spec| ctx.scopes.iter().any(|s| s == spec.required_scope))
        .filter(|spec| match mode {
            RunMode::Act => true,
            _ => spec.effect == ToolEffect::ReadOnly,
        })
        .filter(|spec| !spec.name.starts_with("sme.") || sme_allowed.contains(spec.name))
        .filter(|spec| !crate::tax::profile::copilot::is_tool(spec.name) || tax_read)
        .filter(|spec| {
            !crate::copilot::web::is_web_tool(spec.name) || crate::copilot::web::enabled()
        })
        .collect()
}

/// Tool specs the acting context may use in `mode` — the async variant that
/// applies the canonical capability gate to `sme.*` tools.
pub async fn tools_for(registry: &DbRegistry, mode: RunMode, ctx: &TenantContext) -> Vec<ToolSpec> {
    let fctx = canonical_ctx(registry, ctx).await;
    let tax_read = crate::tax::profile::copilot::read_context(registry, ctx)
        .await
        .is_ok();
    visible_for(mode, ctx, fctx.as_ref(), tax_read)
}

/// The full invocable set for this context — the union over every mode,
/// deduplicated by tool name. MCP `tools/list` + `tools/call`, manual
/// `tools/invoke`, and scheduled profiles have no run mode, so they share
/// this union: a tool invocable through any surface is invocable through
/// all of them (one registry, five agreeing surfaces).
pub async fn invocable_for(registry: &DbRegistry, ctx: &TenantContext) -> Vec<ToolSpec> {
    let fctx = canonical_ctx(registry, ctx).await;
    let tax_read = crate::tax::profile::copilot::read_context(registry, ctx)
        .await
        .is_ok();
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for mode in [RunMode::Ask, RunMode::Analyze, RunMode::Act] {
        for spec in visible_for(mode, ctx, fctx.as_ref(), tax_read) {
            if seen.insert(spec.name) {
                out.push(spec);
            }
        }
    }
    out
}

/// Wire shape for `GET /api/v1/copilot/capabilities`.
#[derive(Debug, Serialize)]
pub struct CapabilityReport {
    pub domains: Vec<CapabilityDomain>,
    /// Whether this workspace's document trigger is subscribed to the kind of
    /// document the composer's "Add a document" registers (a supplier bill) and
    /// still has budget today, so a document added there is already with Copilot
    /// and the composer must not start a run for it as well. A trigger that has
    /// spent its daily cap or its lifetime budget reports `false`. `null` when it cannot be established (the
    /// workspace is not on the canonical lane, or the read failed); a client then
    /// starts nothing itself.
    pub document_trigger_active: Option<bool>,
}

/// The document kind the composer's "Add a document" registers.
pub const COMPOSER_DOCUMENT_TYPE: &str = "SUPPLIER_BILL";

#[derive(Debug, Serialize)]
pub struct CapabilityDomain {
    pub domain: &'static str,
    pub version: &'static str,
    /// Tools visible to THIS context in ANY mode after scope + capability
    /// filtering — discovery reports what the principal can actually reach.
    pub tools: Vec<String>,
}

/// Context-scoped report (original signature — `GET /copilot/capabilities`
/// calls it without a registry). Canonical (`sme.*`) tools only appear via
/// `report_scoped` once the endpoint opts in.
pub fn report(ctx: &TenantContext) -> CapabilityReport {
    let visible: std::collections::HashSet<&'static str> =
        visible_for(RunMode::Act, ctx, None, false)
            .into_iter()
            .map(|t| t.name)
            .collect();
    capability_report(visible, None)
}

/// Canonical-gated report: unions every mode and applies the shared
/// `canonical_ctx` gate — what a principal can actually reach.
pub async fn report_scoped(registry: &DbRegistry, ctx: &TenantContext) -> CapabilityReport {
    let fctx = canonical_ctx(registry, ctx).await;
    let tax_read = crate::tax::profile::copilot::read_context(registry, ctx)
        .await
        .is_ok();
    let mut visible: std::collections::HashSet<&'static str> = std::collections::HashSet::new();
    for mode in [RunMode::Ask, RunMode::Analyze, RunMode::Act] {
        visible.extend(
            visible_for(mode, ctx, fctx.as_ref(), tax_read)
                .into_iter()
                .map(|t| t.name),
        );
    }
    let document_trigger_active = match fctx.as_ref() {
        Some(fctx) => document_trigger_active(registry, fctx).await,
        None => None,
    };
    capability_report(visible, document_trigger_active)
}

/// Whether the document trigger takes a composer document, or `None` when the
/// read fails.
async fn document_trigger_active(
    registry: &DbRegistry,
    fctx: &ResolvedExecutionContext,
) -> Option<bool> {
    let entity_id = fctx.entity_id();
    crate::finance::copilot::grounding::resolver::read_tx(registry, fctx, move |tx| {
        Box::pin(async move {
            crate::finance::copilot::enterprise::document_trigger_admits(
                tx,
                &entity_id,
                COMPOSER_DOCUMENT_TYPE,
            )
            .await
            .map_err(|_| {
                crate::finance::copilot::grounding::GroundingError::retryable(
                    "document_trigger_read_failed",
                )
            })
        })
    })
    .await
    .ok()
    .map(|(active, _)| active)
}

fn capability_report(
    visible: std::collections::HashSet<&'static str>,
    document_trigger_active: Option<bool>,
) -> CapabilityReport {
    CapabilityReport {
        domains: capabilities()
            .into_iter()
            .map(|cap| CapabilityDomain {
                domain: cap.domain,
                version: cap.version,
                tools: cap
                    .tools
                    .iter()
                    .filter(|name| visible.contains(*name))
                    .map(|name| name.to_string())
                    .collect(),
            })
            .collect(),
        document_trigger_active,
    }
}
