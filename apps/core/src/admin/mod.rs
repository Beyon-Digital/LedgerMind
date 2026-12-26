//! Super-user (platform operator) admin API — `/api/v2/admin/*`.
//!
//! Hand-written, deliberately separate from the generated `api::v2` surface.
//! Contract: `docs/admin/api-contract.md`. Every route requires a bearer token
//! with the `platform:admin` scope (see [`auth`]); every mutation writes one
//! `admin_audit_log` row in the SAME transaction (see [`audit`]).

use std::collections::HashMap;
use std::sync::Arc;

use axum::{
    extract::{FromRequest, FromRequestParts, Query, Request},
    http::request::Parts,
    routing::{get, patch, post, put},
    Json, Router,
};
use serde::de::DeserializeOwned;

use crate::{db::DbRegistry, AppState};

pub mod account_sessions;
pub mod admins;
pub mod audit;
pub mod auth;
pub mod billing_interface;
pub mod credit_pools;
pub mod credits;
pub mod crypto;
pub mod discovery;
pub mod entitlements;
pub mod error;
pub mod health;
pub mod lm_sync;
pub mod metrics;
pub mod model_prices;
pub mod models;
pub mod moderation;
pub mod net;
pub mod page;
pub mod plans;
pub mod presets;
pub mod providers;
pub mod reason;
pub mod roles;
pub mod session;
pub mod settings;
pub mod sql;
pub mod subscriptions;
pub mod tenants;
pub mod users;
pub mod validate;

use auth::AdminPrincipal;
use error::AdminError;

pub const BASE: &str = "/api/v2/admin";

/// Query-string parameters; blank values read as absent.
#[derive(Debug, Default)]
pub struct Params(HashMap<String, String>);

impl Params {
    pub fn get(&self, key: &str) -> Option<&str> {
        self.0
            .get(key)
            .map(|value| value.trim())
            .filter(|value| !value.is_empty())
    }

    pub fn flag(&self, key: &str) -> Result<Option<bool>, AdminError> {
        match self.get(key) {
            None => Ok(None),
            Some("true") | Some("1") => Ok(Some(true)),
            Some("false") | Some("0") => Ok(Some(false)),
            Some(_) => Err(AdminError::invalid(format!("{key} must be true or false"))),
        }
    }
}

/// Query extractor whose rejection uses the admin error envelope.
pub struct AdminQuery(pub Params);

impl<S: Send + Sync> FromRequestParts<S> for AdminQuery {
    type Rejection = AdminError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let Query(map) = Query::<HashMap<String, String>>::from_request_parts(parts, state)
            .await
            .map_err(|rejection| AdminError::Invalid(rejection.to_string()))?;
        Ok(AdminQuery(Params(map)))
    }
}

/// JSON body extractor: malformed bodies and unknown fields become 422
/// `INVALID` in the admin error envelope.
pub struct AdminJson<T>(pub T);

impl<S, T> FromRequest<S> for AdminJson<T>
where
    S: Send + Sync,
    T: DeserializeOwned,
{
    type Rejection = AdminError;

    async fn from_request(request: Request, state: &S) -> Result<Self, Self::Rejection> {
        match Json::<T>::from_request(request, state).await {
            Ok(Json(value)) => Ok(AdminJson(value)),
            Err(rejection) => Err(AdminError::Invalid(rejection.to_string())),
        }
    }
}

pub(crate) fn registry(state: &AppState) -> Result<&Arc<DbRegistry>, AdminError> {
    state
        .registry
        .as_ref()
        .ok_or_else(|| AdminError::Internal("catalog database is not configured".to_string()))
}

/// What a console may build on: a name is listed only when all of its routes
/// exist here.
const CAPABILITIES: [&str; 9] = [
    "model_prices",
    "admin_roles",
    "user_sessions",
    "system_health",
    "credit_pools",
    "plan_entitlements",
    "mutation_reasons",
    "credit_grant_idempotency",
    "moderation",
];

/// `GET /me`
async fn me(admin: AdminPrincipal) -> Json<serde_json::Value> {
    Json(serde_json::json!({
        "subject": admin.subject,
        "scopes": admin.scopes,
        "role": admin.role.as_str(),
        "capabilities": CAPABILITIES,
    }))
}

fn path(suffix: &str) -> String {
    format!("{BASE}{suffix}")
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route(&path("/me"), get(me))
        .route(&path("/metrics/overview"), get(metrics::overview))
        .route(&path("/health"), get(health::read))
        // Operators
        .route(&path("/admins"), get(admins::list).post(admins::grant))
        .route(&path("/admins/{user_id}/revoke"), post(admins::revoke))
        // Tenants
        .route(&path("/tenants"), get(tenants::list))
        .route(&path("/tenants/{id}"), get(tenants::detail))
        .route(&path("/tenants/{id}/suspend"), post(tenants::suspend))
        .route(&path("/tenants/{id}/reactivate"), post(tenants::reactivate))
        .route(
            &path("/tenants/{id}/ai-usage"),
            get(metrics::tenant_ai_usage_route),
        )
        .route(
            &path("/tenants/{id}/subscription"),
            put(subscriptions::put_for_tenant),
        )
        .route(
            &path("/tenants/{id}/subscription/cancel"),
            post(subscriptions::cancel_for_tenant),
        )
        // Users
        .route(&path("/users"), get(users::list))
        .route(&path("/users/{id}"), get(users::detail))
        .route(&path("/users/{id}/deactivate"), post(users::deactivate))
        .route(&path("/users/{id}/activate"), post(users::activate))
        .route(
            &path("/users/{id}/credits"),
            get(credits::user_credits).post(credits::adjust_user_credits),
        )
        .route(&path("/users/{id}/sessions"), get(account_sessions::list))
        .route(
            &path("/users/{id}/sessions/revoke"),
            post(account_sessions::revoke),
        )
        .route(
            &path("/accounts/{id}/entitlements"),
            get(entitlements::account),
        )
        .route(&path("/ai-usage"), get(credits::ai_usage))
        .route(
            &path("/users/{id}/ai-access"),
            get(moderation::ai_access).put(moderation::put_ai_access),
        )
        // Moderation of AI calls
        .route(&path("/moderation/items"), get(moderation::list))
        .route(&path("/moderation/items/{id}"), get(moderation::read))
        .route(&path("/moderation/items/{id}/open"), post(moderation::open))
        .route(
            &path("/moderation/items/{id}/resolve"),
            post(moderation::resolve),
        )
        .route(
            &path("/moderation/items/{id}/notes"),
            post(moderation::add_note),
        )
        .route(
            &path("/moderation/settings"),
            get(moderation::get_settings).put(moderation::put_settings),
        )
        // Firm credit pools
        .route(&path("/credit-pools"), get(credit_pools::list))
        .route(&path("/firms/{id}/credit-pool"), get(credit_pools::detail))
        .route(
            &path("/firms/{id}/credit-pool/usage"),
            get(credit_pools::usage),
        )
        .route(
            &path("/firms/{id}/credit-pool/adjust"),
            post(credit_pools::adjust),
        )
        .route(
            &path("/firms/{id}/credit-pool/limits"),
            put(credit_pools::put_limits),
        )
        // Plans and prices
        .route(&path("/plans"), get(plans::list).post(plans::create))
        .route(&path("/plans/{id}"), patch(plans::update))
        .route(&path("/plans/{id}/archive"), post(plans::archive))
        .route(&path("/plans/{id}/prices"), post(plans::create_price))
        .route(&path("/prices/{id}/archive"), post(plans::archive_price))
        .route(&path("/entitlements"), get(entitlements::list))
        .route(
            &path("/plans/{id}/entitlements"),
            get(entitlements::plan).put(entitlements::put_plan),
        )
        // Subscriptions
        .route(&path("/subscriptions"), get(subscriptions::list))
        // AI providers
        .route(
            &path("/ai/providers"),
            get(providers::list).post(providers::create),
        )
        .route(
            &path("/ai/providers/{id}"),
            patch(providers::update).delete(providers::remove),
        )
        .route(
            &path("/ai/providers/{id}/set-default"),
            post(providers::set_default),
        )
        .route(&path("/ai/providers/{id}/test"), post(providers::test))
        .route(&path("/settings"), get(settings::list))
        .route(
            &path("/settings/{key}"),
            axum::routing::put(settings::put).delete(settings::remove),
        )
        .route(&path("/ai/presets"), get(presets::list))
        .route(&path("/ai/models/discover"), post(discovery::discover))
        // AI model catalogue and per-model prices
        .route(
            &path("/ai/providers/{id}/models"),
            get(models::list).post(models::create),
        )
        .route(
            &path("/ai/providers/{id}/models/refresh"),
            post(models::refresh),
        )
        .route(&path("/ai/models/{id}"), patch(models::update))
        .route(&path("/ai/models/{id}/publish"), post(models::publish))
        .route(&path("/ai/models/{id}/hide"), post(models::hide))
        .route(&path("/ai/models/{id}/restore"), post(models::restore))
        .route(&path("/ai/models/{id}/price"), get(model_prices::current))
        .route(
            &path("/ai/models/{id}/prices"),
            get(model_prices::list).post(model_prices::set),
        )
        // Session
        .route(&path("/session/revoke"), post(session::revoke))
        // Audit
        .route(&path("/audit"), get(audit::list))
}
