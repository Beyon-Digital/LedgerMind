//! The `/ws/chat` subsystem holder.
//!
//! # Scaffolding boundary
//!
//! [`RealtimeHub`] exists now because application state holds
//! `hub: Arc<RealtimeHub>` and state is assembled exactly once at startup: the
//! slot has to be occupied by a real type before anything can be routed through
//! it. What occupies it today is **only the slot**.
//!
//! Phase 4 fills it in, and each piece has its own task:
//!
//! | Due | What lands here |
//! |---|---|
//! | task 5.1 | `channel_key`, `bridge_topic`, `route_chat_envelope`, and the `REDIS_URL` / scope constants |
//! | task 5.4 | `ConnectionManager` — the `by_user` / `by_topic` / reverse `topics` indexes and per-socket writer tasks |
//! | task 5.6 | `RedisFanout` — a multiplexed publish connection and a dedicated subscribe connection, both opened lazily |
//! | task 5.8 | `dispatch` — the authenticate → validate → dispatch gate chain, persisting before publishing |
//!
//! Until then the hub deliberately holds no connection registry and performs no
//! routing. See [`crate::realtime::ws`] for what a socket actually experiences
//! in the meantime, and why that is not the frozen scaffold-echo contract.

/// Owns the realtime subsystem's shared state for the lifetime of the process.
///
/// Constructed once during state assembly and shared as `Arc<RealtimeHub>`, so
/// every future field will be interior-mutable (a `DashMap`, a lazily opened
/// connection) rather than reached through a lock on the whole hub. The struct
/// is therefore `Send + Sync` by construction and stays that way as phase 4
/// populates it.
#[derive(Debug, Default)]
pub struct RealtimeHub {
    /// Placeholder keeping the hub a non-unit struct with private state.
    ///
    /// Without it, `RealtimeHub` would be a unit struct that callers could
    /// construct literally, and adding the first real field in task 5.4 would be
    /// a breaking change to every construction site.
    _private: (),
}

impl RealtimeHub {
    /// Builds the hub.
    ///
    /// There is nothing to configure yet. When `RedisFanout` arrives (task 5.6)
    /// this stays infallible: the fanout opens no connection until its first
    /// use, so a hub can be assembled with Redis unreachable.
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
    fn the_hub_is_shareable_across_tasks() {
        // State assembly hands the same hub to every handler task, so the type
        // must be `Send + Sync` before any field is added to it.
        fn assert_shareable<T: Send + Sync + 'static>(_value: &T) {}

        let hub = Arc::new(RealtimeHub::new());
        assert_shareable(&hub);
    }

    #[test]
    fn construction_needs_no_configuration_and_opens_nothing() {
        let _hub = RealtimeHub::default();
        let _also = RealtimeHub::new();
    }
}
