//! Finance OS copilot integration — the grounding/bridge surface (A01)
//! plus the HC06 shared Act gate.
//!
//! `grounding` bridges the *existing* copilot tool registry
//! (`crate::copilot::tools`) onto the kernel: bounded evidence resolution,
//! service-principal-scoped memory provenance, and the shared
//! command-envelope + bound-approval path for mutating tool calls.
//! `act_gate` is the one funnel every copilot journal write dispatches
//! through on the canonical lane (approved run proposals, manual
//! `tools/invoke`, MCP `tools/call`, and the legacy command-gate
//! callers): resolve → intent → bound approval → decide → `journal.post`.

pub mod act_gate;
pub mod enterprise;
pub mod grounding;
pub mod sme;
