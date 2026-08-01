//! Unified server library surfaces shared by the binary and workspace verification.
//!
//! The binary is a thin shell over this library: everything it assembles is
//! public here, so a test builds the same
//! [`AppState`] and the same router the process does. That is what lets the
//! Legacy lazy-rebuild fallback be dropped outright (deviation D8) rather than
//! reproduced for testability.

pub mod app;
pub mod auth;
pub mod corpus;
pub mod realtime;
pub mod vault;

pub use app::{AppState, GRAPHQL_PATH, HEALTH_BODY, HEALTH_PATH, WS_CHAT_PATH, build_router};
pub use auth::{Admission, BEARER_SCHEME, SECRET_MISSING_BODY, admit, inject_tenant_context};
pub use realtime::RealtimeHub;
pub use vault::{DOCUMENT_STORE_PROVIDER_ENV, ObjectStore, PRESIGN_TTL, select_object_store};
