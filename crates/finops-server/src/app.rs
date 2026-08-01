//! Application state and the single router that serves the whole surface.
//!
//! # One router, one process
//!
//! Requirement 1.1: `GET /health`, `POST /graphql`, and the `/ws/chat` upgrade
//! are served from **one** Axum router inside **one** operating-system process.
//! [`build_router`] is where that is true. Nothing else in the crate builds a
//! router, so there is no second place a route could be registered and drift
//! out of sync.
//!
//! # State is assembled once
//!
//! Requirement 1.15: state is assembled exactly once during startup and every
//! request resolves it by *reading* that assembled value. The Legacy service had
//! two mechanisms here and neither survives:
//!
//! - the FastAPI `lifespan` hook becomes plain construction in `main`;
//! - `_get_registry`'s **lazy-rebuild fallback** is dropped outright (accepted
//!   deviation D8). It existed because Starlette's `TestClient` skipped
//!   lifespans, so the registry had to be reconstructible mid-request. Axum has
//!   no such hole — a test builds the same [`AppState`] the binary does — so the
//!   fallback has no Rust analogue. [`AppState`] exposes no rebuild path, which
//!   makes the deviation structural rather than a convention to uphold.
//!
//! # A missing database degrades, it does not abort
//!
//! Requirement 1.13: absent database configuration yields
//! `registry: None` and a **successful** start, preserving the Legacy posture
//! that operations touching no database stay serviceable. Requirement 1.14 then
//! obliges a DB-touching operation to return a GraphQL error and leave the
//! process running; the resolvers that honour it arrive with the GraphQL layer,
//! and task 4.15 covers it for each operation.
//!
//! Note the asymmetry with the vault, which is intentional: a missing
//! `DOCUMENT_STORE_PROVIDER` *does* abort startup (see
//! [`crate::vault::select_object_store`]). A missing database leaves a
//! well-defined subset of the surface working; a missing vault provider means
//! nobody can say which provider a minted URL would point at.

use std::sync::Arc;

use axum::{
    Router,
    http::{StatusCode, header},
    middleware,
    response::IntoResponse,
    routing::{get, post},
};
use finops_copilot::CopilotEngine;
use finops_db::Registry;
use finops_ledger::LedgerCore;

use crate::{
    auth::inject_tenant_context,
    realtime::{RealtimeHub, ws_chat},
    vault::ObjectStore,
};

/// The unauthenticated liveness path.
pub const HEALTH_PATH: &str = "/health";
/// The GraphQL path. `POST` only, matching the Legacy service.
pub const GRAPHQL_PATH: &str = "/graphql";
/// The realtime path, upgraded from `GET`.
pub const WS_CHAT_PATH: &str = "/ws/chat";

/// The frozen `/health` response body, byte for byte.
///
/// A string constant rather than a serialized structure on purpose: this is a
/// frozen contract that the golden-corpus comparator checks for exact equality,
/// and a literal cannot acquire whitespace or key reordering from a serializer
/// upgrade.
pub const HEALTH_BODY: &str = r#"{"status":"ok"}"#;

/// Body returned by `POST /graphql` until the executor is installed.
///
/// Shaped so it **cannot** be mistaken for a GraphQL response: it carries
/// neither `data` nor `errors`, and it is served with `503 Service Unavailable`
/// rather than the `200 OK` every GraphQL outcome — including
/// `UNAUTHENTICATED` and `FORBIDDEN` — is required to use. A client that treats
/// this as a GraphQL error body will fail loudly instead of silently reading a
/// fabricated result.
pub const GRAPHQL_UNAVAILABLE_BODY: &str =
    r#"{"status":"unimplemented","detail":"GraphQL executor not installed (spec phase 3)"}"#;

/// Everything a request handler may need, assembled once at startup.
///
/// `Clone` is cheap and required by Axum: the router clones the state per
/// request. Every field is therefore behind an `Arc`, so a clone copies pointers
/// and never a connection pool.
#[derive(Clone)]
pub struct AppState {
    /// The database connections, or `None` when configuration was absent.
    ///
    /// `Option` is the whole of Requirement 1.13's degraded mode. There is no
    /// accompanying "reconnect" or "rebuild" method: once `None`, this stays
    /// `None` for the life of the process (deviation D8).
    pub registry: Option<Arc<Registry>>,

    /// The in-process ledger domain core.
    ///
    /// Not optional and not a network client. Held as `Arc<dyn LedgerCore>` so
    /// no transport is traversed on the default build (Requirement 1.3), and so
    /// a test can substitute a failing ledger without a socket.
    pub ledger: Arc<dyn LedgerCore>,

    /// The copilot engine, or `None` when it is not configured.
    ///
    /// `Option` because the copilot depends on both a database and a language
    /// model: a deployment with neither still serves the rest of the surface.
    pub copilot: Option<Arc<CopilotEngine>>,

    /// The realtime subsystem's shared state.
    pub hub: Arc<RealtimeHub>,

    /// The document vault, behind the provider-neutral port.
    ///
    /// Not optional: the adapter is chosen by `DOCUMENT_STORE_PROVIDER` at
    /// startup and a bad value fails fast, so by the time state exists there is
    /// always exactly one adapter and it is known which.
    pub vault: Arc<dyn ObjectStore>,
}

impl AppState {
    /// Assembles state from the components that have no default.
    ///
    /// `registry` and `copilot` are absent unless supplied through
    /// [`Self::with_registry`] and [`Self::with_copilot`], which puts the
    /// degraded mode on the *default* path: forgetting to wire the copilot
    /// yields a serviceable process, and forgetting a required component is a
    /// compile error.
    #[must_use]
    pub fn new(
        ledger: Arc<dyn LedgerCore>,
        hub: Arc<RealtimeHub>,
        vault: Arc<dyn ObjectStore>,
    ) -> Self {
        Self {
            registry: None,
            ledger,
            copilot: None,
            hub,
            vault,
        }
    }

    /// Attaches the database registry, or records its documented absence.
    #[must_use]
    pub fn with_registry(mut self, registry: Option<Arc<Registry>>) -> Self {
        self.registry = registry;
        self
    }

    /// Attaches the copilot engine, or records its absence.
    #[must_use]
    pub fn with_copilot(mut self, copilot: Option<Arc<CopilotEngine>>) -> Self {
        self.copilot = copilot;
        self
    }

    /// Borrows the registry, reporting its absence rather than panicking.
    ///
    /// Every DB-touching resolver goes through here, which is what makes
    /// Requirement 1.14 a property of one function instead of a discipline
    /// repeated at each call site: there is no `unwrap` for a resolver to reach
    /// for, so an absent registry cannot take the process down.
    #[must_use]
    pub fn registry(&self) -> Option<&Registry> {
        self.registry.as_deref()
    }
}

/// Builds the router serving the entire inbound surface.
///
/// Method routing is exact, not incidental: `/graphql` accepts `POST` only and
/// `/ws/chat` accepts `GET` only, so a wrong-method request is answered `405`
/// by the router instead of reaching a handler that has to re-check.
///
/// # Where authentication attaches
///
/// The authentication layer ([`crate::auth::inject_tenant_context`]) is a
/// `route_layer` on `/graphql`'s `POST` route rather than a router-wide `layer`,
/// and the scope is load-bearing three times over:
///
/// - `/health` never runs it, so Requirement 1.2's bypass holds structurally: a
///   missing signing secret cannot turn a liveness probe into a `500`;
/// - `/ws/chat` never runs it, so the per-envelope authentication of
///   Requirement 6.16 is not shadowed by header authentication;
/// - `route_layer` rather than `layer` means a wrong-method `/graphql` request
///   is answered `405` without a token being consulted first.
///
/// The layer rejects nothing (Requirement 6.7): it resolves the bearer into an
/// `Option<TenantContext>` extension and hands the request on either way.
pub fn build_router(state: AppState) -> Router {
    Router::new()
        .route(HEALTH_PATH, get(health))
        .route(
            GRAPHQL_PATH,
            post(graphql_unavailable).route_layer(middleware::from_fn(inject_tenant_context)),
        )
        .route(WS_CHAT_PATH, get(ws_chat))
        .with_state(state)
}

/// Serves `GET /health`.
///
/// Takes no state and reads no header. `/health` is the **only**
/// authentication bypass on the entire surface (Requirement 1.2), and it is a
/// bypass in the strongest available sense: this handler has no access to a
/// token, so it cannot consult one even by accident.
async fn health() -> impl IntoResponse {
    ([(header::CONTENT_TYPE, "application/json")], HEALTH_BODY)
}

/// Serves `POST /graphql` until the executor is installed (task 4.5).
///
/// The GraphQL types, the merged `RootQuery`/`RootMutation`, the guards, and the
/// resolvers are separate tasks; the route is registered now because
/// Requirement 1.1 is about the router's shape, and because a `503` here is
/// unambiguous while an absent route would be indistinguishable from a
/// deployment mistake.
async fn graphql_unavailable() -> impl IntoResponse {
    (
        StatusCode::SERVICE_UNAVAILABLE,
        [(header::CONTENT_TYPE, "application/json")],
        GRAPHQL_UNAVAILABLE_BODY,
    )
}

#[cfg(test)]
mod tests {
    use finops_ledger::InProcessLedger;
    use serde_json::Value;

    use super::*;
    use crate::vault::StubStore;

    fn state() -> AppState {
        AppState::new(
            Arc::new(InProcessLedger::new()),
            Arc::new(RealtimeHub::new()),
            Arc::new(StubStore::new()),
        )
    }

    #[test]
    fn the_health_body_is_the_frozen_bytes() {
        assert_eq!(HEALTH_BODY, "{\"status\":\"ok\"}");

        let parsed: Value = serde_json::from_str(HEALTH_BODY).expect("the body is valid JSON");
        assert_eq!(parsed["status"], "ok");
        assert_eq!(
            parsed.as_object().expect("the body is an object").len(),
            1,
            "the frozen body carries exactly one member"
        );
    }

    /// The placeholder must not be mistakable for a GraphQL response, or a
    /// client could read `errors: []` as success.
    #[test]
    fn the_graphql_placeholder_is_not_shaped_like_a_graphql_response() {
        let parsed: Value =
            serde_json::from_str(GRAPHQL_UNAVAILABLE_BODY).expect("the body is valid JSON");

        assert!(parsed.get("data").is_none());
        assert!(parsed.get("errors").is_none());
        assert_eq!(parsed["status"], "unimplemented");
    }

    #[test]
    fn state_defaults_to_the_documented_degraded_mode() {
        let state = state();

        assert!(
            state.registry.is_none(),
            "an unsupplied registry is absent, not fabricated"
        );
        assert!(state.copilot.is_none());
        assert!(state.registry().is_none());
        assert_eq!(state.vault.provider(), "stub");
    }

    #[test]
    fn cloning_state_shares_the_components_rather_than_copying_them() {
        // Axum clones state per request, so a clone must not duplicate a pool.
        let original = state();
        let cloned = original.clone();

        assert!(Arc::ptr_eq(&original.hub, &cloned.hub));
        assert!(Arc::ptr_eq(&original.vault, &cloned.vault));
        assert!(Arc::ptr_eq(&original.ledger, &cloned.ledger));
    }

    #[test]
    fn the_paths_are_exactly_the_three_frozen_ones() {
        assert_eq!(HEALTH_PATH, "/health");
        assert_eq!(GRAPHQL_PATH, "/graphql");
        assert_eq!(WS_CHAT_PATH, "/ws/chat");
    }

    #[test]
    fn a_router_is_built_from_state_with_no_registry() {
        // Requirement 1.13: an absent registry must not block router assembly.
        let _router = build_router(state());
    }
}
