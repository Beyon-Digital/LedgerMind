//! Platform-operator authentication for `/api/v2/admin/*`.
//!
//! A platform administrator is NOT a tenant member, so the tenant-scoped
//! resolver (`api::tenant_context`) does not apply. The bearer token is
//! verified by the canonical issuer and must carry `platform:admin`:
//!
//! * missing / invalid token → 401 `UNAUTHENTICATED`
//! * valid token without the scope → 403 `FORBIDDEN`
//! * valid token with the scope whose subject is not an ACTIVE row of
//!   `global_catalog.platform_admins`, or whose account is deactivated → the
//!   same 403 (the response never says
//!   which check failed). The auth service does not gate app-defined scopes
//!   per user, so the scope alone is not proof of operator status.
//! * a token whose `jti` or `session_id` is on the core-side denylist
//!   (`global_catalog.revoked_access_tokens`) → 401 `UNAUTHENTICATED`
//!   ("token revoked"), checked right after verification and BEFORE the scope
//!   and allowlist gates, so a revoked token never sees a 403 either. A
//!   failed lookup rejects the request (fail closed).
//! * an operator whose role may not make the change → 403 with a sentence that
//!   names the role it needs (see [`super::roles`]); only a verified, active
//!   operator ever gets that far
//! * no canonical verifier configured → fail closed (403), EXCEPT when
//!   `CORE_DEV_AUTH=1`, where an HS256 token signed with `JWT_SIGNING_SECRET`
//!   whose top-level `scopes`/`scope` claim contains `platform:admin` is
//!   accepted (local development only; the same posture as `/dev/token`).

use axum::{
    extract::{FromRequestParts, MatchedPath},
    http::request::Parts,
};
use sea_orm::{ConnectionTrait, Value as SqlValue};
use serde_json::Value;
use uuid::Uuid;

use super::{
    account_sessions,
    error::AdminError,
    registry,
    roles::{self, Role},
    sql, BASE,
};
use crate::{auth, errors::AuthError, AppState};

pub const ADMIN_SCOPE: &str = "platform:admin";

/// One message for every authorization failure: the response must not reveal
/// whether the scope or the allowlist check failed.
const DENIED: &str = "platform administrator access required";

/// Pure part of the gate: the scope must be granted and the subject must be a
/// UUID. Returns the parsed subject to look up in the allowlist.
pub fn gate_subject(scope_granted: bool, subject: &str) -> Result<Uuid, AdminError> {
    if !scope_granted {
        return Err(AdminError::Forbidden(DENIED));
    }
    Uuid::parse_str(subject.trim()).map_err(|_| AdminError::Forbidden(DENIED))
}

/// Require an active `platform_admins` row (`revoked_at IS NULL`) of an account
/// that is not deactivated, and give its role. One indexed primary-key lookup per request; nothing is cached.
async fn require_allowlisted(state: &AppState, user_id: Uuid) -> Result<Role, AdminError> {
    let registry = registry(state)?;
    let row = registry
        .catalog
        .query_one(sql::stmt(
            "SELECT a.role FROM global_catalog.platform_admins a \
             LEFT JOIN global_catalog.users u ON u.id = a.user_id \
             WHERE a.user_id = $1::uuid AND a.revoked_at IS NULL \
               AND COALESCE(u.is_active, TRUE)",
            vec![SqlValue::from(user_id.to_string())],
        ))
        .await?;
    match row {
        // A role this build does not know may do nothing.
        Some(row) => {
            Role::parse(&sql::get::<String>(&row, "role")?).ok_or(AdminError::Forbidden(DENIED))
        }
        None => Err(AdminError::Forbidden(DENIED)),
    }
}

#[derive(Debug, Clone)]
pub struct AdminPrincipal {
    /// Canonical identity of the operator; recorded as the audit actor.
    pub subject: String,
    pub scopes: Vec<String>,
    pub role: Role,
    /// Identifiers of the presenting token, used by `POST /session/revoke`.
    /// Never serialised, logged or returned.
    pub jti: Option<String>,
    pub session_id: Option<String>,
    /// The presenting token's `exp` (Unix seconds).
    pub token_exp: i64,
}

/// Map a denylist outcome onto the admin envelope: revoked → 401, lookup
/// failure → 500 (the request is rejected either way).
pub(crate) fn revocation_error(error: AuthError) -> AdminError {
    match error {
        AuthError::Unauthorized(detail) => AdminError::Unauthenticated(detail),
        AuthError::Forbidden(detail) => AdminError::Forbidden(detail),
        AuthError::ServerMisconfiguration(detail) => AdminError::Internal(detail.to_string()),
    }
}

/// Exact grant or the namespace wildcard (`platform:*`).
pub fn scopes_grant(scopes: &[String], required: &str) -> bool {
    if scopes.iter().any(|granted| granted == required) {
        return true;
    }
    required
        .split_once(':')
        .map(|(namespace, _)| {
            let wildcard = format!("{namespace}:*");
            scopes.contains(&wildcard)
        })
        .unwrap_or(false)
}

/// Scopes from a verified claim set: a `scopes` array and/or a space
/// separated `scope` string.
pub fn claim_scopes(claims: &Value) -> Vec<String> {
    let mut scopes: Vec<String> = claims
        .get("scopes")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    if let Some(text) = claims.get("scope").and_then(Value::as_str) {
        scopes.extend(text.split_whitespace().map(str::to_string));
    }
    scopes
}

pub(crate) fn bearer(parts: &Parts) -> Option<String> {
    parts
        .headers
        .get(axum::http::header::AUTHORIZATION)?
        .to_str()
        .ok()
        .and_then(|value| value.strip_prefix("Bearer "))
        .map(str::trim)
        .filter(|token| !token.is_empty())
        .map(str::to_string)
}

pub(crate) fn dev_auth_enabled() -> bool {
    std::env::var("CORE_DEV_AUTH").as_deref() == Ok("1")
}

pub async fn authenticate(state: &AppState, token: &str) -> Result<AdminPrincipal, AdminError> {
    // The local desktop runtime has one fixed owner identity and no platform
    // operator concept.
    if state.local.is_some() {
        return Err(AdminError::Forbidden(
            "admin API is not available in local mode",
        ));
    }
    if let Some(verifier) = state.auth_verifier.as_ref() {
        let user = verifier
            .verify(token)
            .await
            .map_err(|_| AdminError::Unauthenticated("invalid or expired token"))?;
        // Denylist first: a revoked token is a 401 regardless of its scopes.
        auth::ensure_not_revoked(registry(state)?, &user)
            .await
            .map_err(revocation_error)?;
        let subject = user.central_identity_id().to_string();
        let user_id = gate_subject(user.has_scope(ADMIN_SCOPE), &subject)?;
        let role = require_allowlisted(state, user_id).await?;
        return Ok(AdminPrincipal {
            subject,
            role,
            scopes: user.scopes().to_vec(),
            jti: user.jti().map(str::to_string),
            session_id: user.session_id().map(str::to_string),
            token_exp: user.expires_at_unix(),
        });
    }
    if !dev_auth_enabled() {
        return Err(AdminError::Forbidden(
            "admin API requires canonical authentication",
        ));
    }
    let secret = std::env::var(auth::JWT_SIGNING_SECRET_ENV)
        .ok()
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| AdminError::Internal("JWT_SIGNING_SECRET is not configured".to_string()))?;
    let claims = auth::resolve_claims_payload(token, &secret).map_err(|error| match error {
        AuthError::ServerMisconfiguration(detail) => AdminError::Internal(detail.to_string()),
        _ => AdminError::Unauthenticated("invalid or expired token"),
    })?;
    let subject = claims
        .get("sub")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or(AdminError::Unauthenticated("token subject is missing"))?
        .to_string();
    // Dev-only HS256 path: honour the same denylist for the optional
    // `jti`/`session_id` claims so the revocation flow can be exercised
    // without the auth service.
    let claim_text = |key: &str| {
        claims
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
    };
    let jti = claim_text("jti");
    let session_id = claim_text("session_id");
    auth::ensure_ids_not_revoked(registry(state)?, jti.as_deref(), session_id.as_deref())
        .await
        .map_err(revocation_error)?;
    // The canonical path notes the session inside `ensure_not_revoked`.
    account_sessions::seen(
        registry(state)?,
        &subject,
        session_id.as_deref(),
        claim_text("client_id").as_deref(),
    );
    let scopes = claim_scopes(&claims);
    let user_id = gate_subject(scopes_grant(&scopes, ADMIN_SCOPE), &subject)?;
    let role = require_allowlisted(state, user_id).await?;
    Ok(AdminPrincipal {
        subject,
        role,
        scopes,
        jti,
        session_id,
        token_exp: claims.get("exp").and_then(Value::as_i64).unwrap_or(0),
    })
}

impl FromRequestParts<AppState> for AdminPrincipal {
    type Rejection = AdminError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let token = bearer(parts).ok_or(AdminError::Unauthenticated("missing bearer token"))?;
        let admin = authenticate(state, &token).await?;
        let route = parts
            .extensions
            .get::<MatchedPath>()
            .and_then(|path| path.as_str().strip_prefix(BASE));
        roles::check(admin.role, &parts.method, route)?;
        Ok(admin)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn owned(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn scope_grant_is_exact_or_namespace_wildcard() {
        assert!(scopes_grant(&owned(&["platform:admin"]), ADMIN_SCOPE));
        assert!(scopes_grant(&owned(&["openid", "platform:*"]), ADMIN_SCOPE));
        assert!(!scopes_grant(&owned(&["ledger:*", "admin:*"]), ADMIN_SCOPE));
        assert!(!scopes_grant(&owned(&["platform:read"]), ADMIN_SCOPE));
        assert!(!scopes_grant(
            &owned(&["platform:administrator"]),
            ADMIN_SCOPE
        ));
        assert!(!scopes_grant(&[], ADMIN_SCOPE));
    }

    #[test]
    fn gate_requires_scope_and_a_uuid_subject_with_one_generic_message() {
        let id = "3f2b8c1e-5a47-4d0e-9b6a-1c2d3e4f5a6b";
        assert_eq!(
            gate_subject(true, id).unwrap(),
            Uuid::parse_str(id).unwrap()
        );
        assert_eq!(
            gate_subject(true, &format!("  {id} ")).unwrap(),
            Uuid::parse_str(id).unwrap()
        );
        let no_scope = gate_subject(false, id).unwrap_err();
        let bad_subject = gate_subject(true, "not-a-uuid").unwrap_err();
        let empty_subject = gate_subject(true, "").unwrap_err();
        for error in [&no_scope, &bad_subject, &empty_subject] {
            assert!(matches!(error, AdminError::Forbidden(_)));
        }
        // Indistinguishable to the caller.
        assert_eq!(no_scope.to_string(), bad_subject.to_string());
        assert_eq!(no_scope.to_string(), empty_subject.to_string());
        assert!(!no_scope.to_string().contains("allowlist"));
        assert!(!no_scope.to_string().contains("scope"));
    }

    #[test]
    fn claim_scopes_reads_array_and_space_separated_forms() {
        let claims = json!({
            "scopes": ["openid", "platform:admin"],
            "scope": "profile email",
        });
        assert_eq!(
            claim_scopes(&claims),
            owned(&["openid", "platform:admin", "profile", "email"])
        );
        assert!(claim_scopes(&json!({})).is_empty());
        // Tenant-mapping scopes are deliberately NOT a source of platform authority.
        let mapped = json!({"tenant_mappings": [{"tenant_id": "t", "scopes": ["platform:admin"]}]});
        assert!(!scopes_grant(&claim_scopes(&mapped), ADMIN_SCOPE));
    }
}
