//! Finance OS copilot integration — the grounding/bridge surface (A01).
//!
//! `grounding` bridges the *existing* copilot tool registry
//! (`crate::copilot::tools`) onto the kernel: bounded evidence resolution,
//! service-principal-scoped memory provenance, and the shared
//! command-envelope + bound-approval path for mutating tool calls. The
//! existing copilot runtime in `apps/core/src/copilot/` stays untouched;
//! this module only reads its tool contract.

pub mod enterprise;
pub mod grounding;
pub mod sme;
