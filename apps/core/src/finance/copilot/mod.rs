//! Finance OS copilot integration — the grounding/bridge surface (A01)
//! plus the governed AI write gate (ADR-0011).
//!
//! `grounding` bridges the *existing* copilot tool registry
//! (`crate::copilot::tools`) onto the kernel: bounded evidence resolution,
//! service-principal-scoped memory provenance, and the shared
//! command-envelope + bound-approval path for mutating tool calls.
//! `act_gate` is the one funnel every copilot journal write dispatches
//! through on the canonical lane (approved run proposals, manual
//! `tools/invoke`, MCP `tools/call`, and the legacy command-gate
//! callers): resolve → intent → policy verdict → bound approval (decided by
//! a person or, for ALLOW, by the policy decision) → `journal.post`.
//! `presets` holds the autonomy presets as ordinary policy-set data.

pub mod act_gate;
pub mod activity;
pub mod enterprise;
pub mod grounding;
pub mod presets;
pub mod reach;
pub mod readable;
pub mod sme;

#[cfg(test)]
mod eval_properties;
#[cfg(test)]
mod live_eval_properties;
#[cfg(test)]
mod trigger_properties;
