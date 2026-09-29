//! Copilot subsystem — advisory-only AI capabilities on dsir (Phase 8).
//!
//! 1:1 Rust port of `finops_api.copilot.*`. Every capability may produce
//! advisory records freely, but a *ledger* effect is reachable ONLY through
//! [`command_gate`] (the single mutation seam), and every module reaches the
//! LM only through the dsir abstraction ([`lm`]) so swapping providers changes
//! no signature/module/capability definition.

pub mod automation;
pub mod capabilities;
pub mod command_gate;
pub mod conversations;
pub mod engine;
pub mod errors;
pub mod eval;
pub mod grounding;
pub mod lm;
pub mod models;
pub mod modules;
pub mod prompts;
pub mod store;
pub mod tools;

pub use command_gate::{GateOutcome, GateResult, ACTION_SCOPES};
pub use engine::{CopilotEngine, CopilotFailure, ProposeReconciliationRequest, SuggestionRequest};
pub use errors::{
    AuditUnavailableError, AuthorizationDeniedError, CopilotConfigError, CopilotStoreError,
    GroundingUnavailableError,
};
pub use models::ScopeGatedAction;

/// The single construction seam resolvers use (mirrors `get_engine`): builds a
/// per-call engine over the shared registry — cheap, holding an Arc only.
pub fn engine_for(registry: std::sync::Arc<crate::db::DbRegistry>) -> CopilotEngine {
    CopilotEngine::new(registry)
}
