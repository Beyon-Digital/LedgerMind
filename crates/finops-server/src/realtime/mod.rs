//! The realtime subsystem behind `/ws/chat`.
//!
//! Two concerns, kept apart because they change for different reasons: [`hub`]
//! owns process-lifetime shared state (connection indexes, Redis fan-out,
//! dispatch), and [`ws`] owns the Axum-facing upgrade and per-socket lifecycle.
//! The pure routing functions of the frozen envelope contract join [`hub`] in
//! task 5.1.

pub mod hub;
pub mod ws;

pub use hub::RealtimeHub;
pub use ws::ws_chat;
