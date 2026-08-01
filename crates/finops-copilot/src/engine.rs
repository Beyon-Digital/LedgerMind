//! The copilot engine — the advisory flows and the only path to a ledger effect.
//!
//! # Scaffolding boundary
//!
//! [`CopilotEngine`] exists now because application state holds
//! `copilot: Option<Arc<CopilotEngine>>` and state is assembled exactly once at
//! startup: the slot has to be occupied by a named type before anything can be
//! wired through it. What occupies it today is **only the slot** — the engine
//! carries no flow, no store, no gate, and no module.
//!
//! Phase 5 fills it in, and each piece has its own task:
//!
//! | Due | What lands here |
//! |---|---|
//! | task 6.7 | `build_grounding` and the tenant-scoped `GroundingContext` the modules read |
//! | task 6.9 | `SuggestionModule`, `ReconciliationModule`, and `ChatModule` |
//! | task 6.12 | `AIRecordStore` / `SeaOrmAIRecordStore`, whose methods each open a tenant transaction |
//! | task 6.14 | `CommandGate::submit` — deny-by-default, audited before it forwards |
//! | task 6.16 | `suggest`, `propose_reconciliation`, `accept_suggestion`, `accept_reconciliation`, `reject_reconciliation`, and `chat` |
//!
//! The finished engine ports method-for-method from the Legacy service with its
//! injection seams intact — the grounding function, the three module factories,
//! the record store, and the command gate. Those become fields or generic
//! parameters here, which is why this type is a struct with private state rather
//! than a unit: adding the first seam must not be a breaking change at the
//! construction sites that already exist.

/// Owns the copilot's advisory flows and its scope-gated command path.
///
/// Shared as `Arc<CopilotEngine>`, so it is `Send + Sync` and every future seam
/// is held behind a shared reference rather than reached through a lock on the
/// whole engine.
#[derive(Debug, Default)]
pub struct CopilotEngine {
    /// Placeholder keeping the engine a non-unit struct with private state.
    _private: (),
}

impl CopilotEngine {
    /// Builds the engine.
    ///
    /// Infallible and dependency-free for now. Task 6.16 replaces this with a
    /// constructor taking the grounding function, the module factories, the
    /// record store, and the command gate.
    #[must_use]
    pub const fn new() -> Self {
        Self { _private: () }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    #[test]
    fn the_engine_is_shareable_across_tasks() {
        // Application state hands the same engine to every handler task.
        fn assert_shareable<T: Send + Sync + 'static>(_value: &T) {}

        let engine = Arc::new(CopilotEngine::new());
        assert_shareable(&engine);
    }

    #[test]
    fn construction_needs_no_configuration() {
        let _engine = CopilotEngine::default();
        let _also = CopilotEngine::new();
    }
}
