//! JWT decoding and tenant-context authorization (the BOLA boundary).
//!
//! Port of `finops_api.auth`. [`resolve_tenant_context`] verifies the bearer
//! JWT (HS256), enforces its expiry (`exp` required), and resolves a
//! [`TenantContext`] against the token's declared `tenant_mappings` by
//! FIRST-match — never letting a later entry override an earlier equality.
//!
//! Failures map onto [`AuthError`]:
//! - expired ⇒ `Unauthorized("Token has expired")`
//! - invalid signature / malformed / missing `exp` ⇒ `Unauthorized("Invalid
//!   token signature")`
//! - malformed claims ⇒ `Unauthorized("Malformed token claims")`
//! - active context not among mappings ⇒ `Forbidden("Security Context
//!   Violation")` (BOLA)
//! - missing signing secret ⇒ `ServerMisconfiguration` (server problem, not a
//!   client-authentication problem — Requirement 1.4)

use crate::errors::AuthError;
use beyondigital_auth_sdk::Verifier;
use jsonwebtoken::{decode, Algorithm, DecodingKey, Validation};
use serde::Serialize;
use serde_json::Value;
use sea_orm::{ConnectionTrait, DatabaseBackend, Statement};
use std::sync::Arc;
use uuid::Uuid;

/// Environment variable holding the HS256 signing secret.
pub const JWT_SIGNING_SECRET_ENV: &str = "JWT_SIGNING_SECRET";

/// Canonical external auth-service issuer. When set, local HS256 verification
/// is not used for request authentication.
pub const AUTH_SERVICE_ISSUER_ENV: &str = "AUTH_SERVICE_ISSUER_URL";
/// Optional resource-server audience expected in canonical access tokens.
pub const AUTH_SERVICE_AUDIENCE_ENV: &str = "AUTH_SERVICE_AUDIENCE";
/// Optional discovery-published JWKS endpoint override.
pub const AUTH_SERVICE_JWKS_ENV: &str = "AUTH_SERVICE_JWKS_URL";
/// Tenant selected by the web client; it is checked against catalog membership.
pub const TENANT_CONTEXT_HEADER: &str = "x-tenant-id";

/// The single supported signing algorithm.
pub const JWT_ALGORITHM: Algorithm = Algorithm::HS256;

/// A single tenant the bearer's subject is authorized to act within.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TenantMapping {
    pub tenant_id: String,
    pub schema_name: String,
    pub scopes: Vec<String>,
}

/// The decoded, validated authorization context for a request.
///
/// `tenant_id` always equals the token's `active_tenant_context` and is
/// guaranteed present among `tenant_mappings` (otherwise the guard raises 403
/// semantics before constructing this context).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TenantContext {
    pub user_id: String,
    pub tenant_id: String,
    pub schema_name: String,
    pub scopes: Vec<String>,
}

/// Build the canonical auth-service verifier from environment configuration.
/// No network request is made here; JWKS is fetched lazily and cached by the
/// external SDK. Returning `None` preserves perimeter-only/unit-test startup
/// when the canonical issuer is not configured.
pub fn external_verifier_from_env() -> Result<Option<Arc<Verifier>>, String> {
    let Some(issuer) = std::env::var(AUTH_SERVICE_ISSUER_ENV)
        .ok()
        .filter(|value| !value.trim().is_empty())
    else {
        return Ok(None);
    };

    let audience = std::env::var(AUTH_SERVICE_AUDIENCE_ENV)
        .map_err(|_| format!("{AUTH_SERVICE_AUDIENCE_ENV} is required when canonical auth is enabled"))?;
    if audience.trim().is_empty() {
        return Err(format!(
            "{AUTH_SERVICE_AUDIENCE_ENV} is required when canonical auth is enabled"
        ));
    }
    let mut verifier = beyondigital_auth_sdk::create_verifier(issuer).with_audience(audience);
    if let Ok(jwks) = std::env::var(AUTH_SERVICE_JWKS_ENV) {
        if !jwks.trim().is_empty() {
            verifier = verifier.with_jwks_uri(jwks);
        }
    }
    Ok(Some(Arc::new(verifier)))
}

/// Resolve a canonical auth-service token into LedgerMind's tenant context.
///
/// Authentication is owned by the external issuer. Tenant authorization is
/// still owned by LedgerMind's catalog: the canonical subject must be a UUID,
/// must have a catalog assignment, and effective scopes are the intersection of
/// the assignment and the scopes granted by the canonical token.
pub async fn resolve_external_tenant_context(
    verifier: &Verifier,
    registry: &crate::db::DbRegistry,
    token: &str,
    requested_tenant: Option<&str>,
) -> Result<TenantContext, AuthError> {
    let user = verifier
        .verify(token)
        .await
        .map_err(|_| unauthorized("Invalid or expired token"))?;
    let user_id = Uuid::parse_str(user.central_identity_id())
        .map_err(|_| unauthorized("Malformed token claims"))?;

    let (sql, values) = match requested_tenant.filter(|value| !value.trim().is_empty()) {
        Some(tenant_id) => (
            "SELECT ta.tenant_id::text AS tenant_id, t.target_schema_name, ta.granted_scopes \
             FROM global_catalog.tenant_assignments ta \
             JOIN global_catalog.tenants t ON t.id = ta.tenant_id \
             WHERE ta.user_id = $1::uuid AND ta.tenant_id = $2::uuid \
             LIMIT 1",
            vec![user_id.to_string().into(), tenant_id.to_string().into()],
        ),
        None => (
            "SELECT ta.tenant_id::text AS tenant_id, t.target_schema_name, ta.granted_scopes \
             FROM global_catalog.tenant_assignments ta \
             JOIN global_catalog.tenants t ON t.id = ta.tenant_id \
             WHERE ta.user_id = $1::uuid ORDER BY ta.created_at ASC LIMIT 1",
            vec![user_id.to_string().into()],
        ),
    };

    let row = registry
        .catalog
        .query_one(Statement::from_sql_and_values(DatabaseBackend::Postgres, sql, values))
        .await
        .map_err(|_| unauthorized("Invalid or expired token"))?
        .ok_or(AuthError::Forbidden("Security Context Violation"))?;
    let tenant_id: String = row
        .try_get("", "tenant_id")
        .map_err(|_| unauthorized("Malformed token claims"))?;
    let schema_name: String = row
        .try_get("", "target_schema_name")
        .map_err(|_| unauthorized("Malformed token claims"))?;
    let granted_scopes: Vec<String> = row
        .try_get("", "granted_scopes")
        .map_err(|_| unauthorized("Malformed token claims"))?;
    let scopes = granted_scopes
        .into_iter()
        .filter(|scope| user.has_scope(scope))
        .collect();

    Ok(TenantContext {
        user_id: user.central_identity_id().to_string(),
        tenant_id,
        schema_name,
        scopes,
    })
}

fn unauthorized(detail: &'static str) -> AuthError {
    AuthError::Unauthorized(detail)
}

/// Verify a raw bearer JWT string and resolve the tenant context.
///
/// Pure function of `(token, secret)` — exercised directly by property and
/// unit tests (Property 3).
pub fn resolve_tenant_context(token: &str, secret: &str) -> Result<TenantContext, AuthError> {
    if secret.trim().is_empty() {
        // Server misconfiguration surfaces distinctly from client failures.
        return Err(AuthError::ServerMisconfiguration(
            "JWT signing secret is not configured",
        ));
    }

    let mut validation = Validation::new(JWT_ALGORITHM);
    validation.required_spec_claims.insert("exp".to_string());
    validation.validate_exp = true;

    let token_data = decode::<Value>(
        token,
        &DecodingKey::from_secret(secret.as_bytes()),
        &validation,
    )
    .map_err(|e| match e.kind() {
        jsonwebtoken::errors::ErrorKind::ExpiredSignature => {
            unauthorized("Token has expired")
        }
        _ => unauthorized("Invalid token signature"),
    })?;

    let payload = token_data.claims;

    // Step 2: extract claims required for BOLA resolution.
    let user_id = payload.get("sub").and_then(Value::as_str);
    let active = payload.get("active_tenant_context").and_then(Value::as_str);
    let raw_mappings = payload.get("tenant_mappings");
    let Some(user_id) = user_id else {
        return Err(unauthorized("Malformed token claims"));
    };
    let Some(active) = active else {
        return Err(unauthorized("Malformed token claims"));
    };
    let Some(raw_mappings) = raw_mappings.and_then(Value::as_array) else {
        return Err(unauthorized("Malformed token claims"));
    };

    // Step 3: enforce the BOLA boundary — select the FIRST mapping whose
    // tenant_id equals the active context and never let a later entry override
    // it (Requirement 3.3).
    for entry in raw_mappings {
        let Some(obj) = entry.as_object() else {
            continue;
        };
        if obj.get("tenant_id").and_then(Value::as_str) != Some(active) {
            continue;
        }
        let scopes = obj
            .get("scopes")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        let schema_name = obj
            .get("schema_name")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        return Ok(TenantContext {
            user_id: user_id.to_string(),
            tenant_id: active.to_string(),
            schema_name,
            scopes,
        });
    }

    Err(AuthError::Forbidden("Security Context Violation"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use jsonwebtoken::encode;
    use proptest::prelude::ProptestConfig;
    use proptest::prelude::*;
    use serde_json::json;

    const SECRET: &str = "test-signing-secret";

    fn mint(claims: Value) -> String {
        encode(
            &jsonwebtoken::Header::new(JWT_ALGORITHM),
            &claims,
            &jsonwebtoken::EncodingKey::from_secret(SECRET.as_bytes()),
        )
        .unwrap()
    }

    fn valid_claims() -> Value {
        json!({
            "sub": "user-1",
            "exp": 4102444800i64, // 2100-01-01 — far future relative to test runs
            "active_tenant_context": "tenant-a",
            "tenant_mappings": [
                {"tenant_id": "tenant-b", "schema_name": "s_b", "scopes": ["x"]},
                {"tenant_id": "tenant-a", "schema_name": "s_a", "scopes": ["ledger:read"]}
            ]
        })
    }

    // Property 3: BOLA boundary — active ∉ mappings is always denied;
    // first-match wins over later duplicates.
    // Validates: Requirements 3.2, 3.3
    proptest! {
        #![proptest_config(ProptestConfig::with_cases(128))]

        #[test]
        fn denied_when_active_not_in_mappings(
            active in "[a-z]{1,8}",
            foreign_tenant in "[a-z]{1,8}",
            extra in 0usize..5usize,
        ) {
            if active == foreign_tenant {
                return Ok(());
            }
            let mut mappings = vec![json!({"tenant_id": foreign_tenant})];
            for i in 0..extra {
                mappings.push(json!({"tenant_id": format!("filler-{i}")}));
            }
            let claims = json!({
                "sub": "u", "exp": 4102444800i64,
                "active_tenant_context": active,
                "tenant_mappings": mappings,
            });
            let err = resolve_tenant_context(&mint(claims), SECRET).unwrap_err();
            prop_assert_eq!(err, AuthError::Forbidden("Security Context Violation"));
        }

        #[test]
        fn first_matching_mapping_wins(
            n_before in 0usize..3usize,
        ) {
            let mut mappings = vec![
                json!({"tenant_id": "tenant-a", "schema_name": "first-schema", "scopes": ["one"]}),
            ];
            for _ in 0..n_before {
                // Non-matching entries ahead of the match are skipped.
                mappings.insert(0, json!({"tenant_id": "other"}));
            }
            mappings.push(json!({"tenant_id": "tenant-a", "schema_name": "second-schema", "scopes": ["two"]}));
            let claims = json!({
                "sub": "u", "exp": 4102444800i64,
                "active_tenant_context": "tenant-a",
                "tenant_mappings": mappings,
            });
            let ctx = resolve_tenant_context(&mint(claims), SECRET).unwrap();
            prop_assert_eq!(ctx.schema_name, "first-schema");
            prop_assert_eq!(ctx.scopes, vec!["one".to_string()]);
        }
    }

    #[test]
    fn happy_path_maps_all_fields() {
        let ctx = resolve_tenant_context(&mint(valid_claims()), SECRET).unwrap();
        assert_eq!(ctx.user_id, "user-1");
        assert_eq!(ctx.tenant_id, "tenant-a");
        assert_eq!(ctx.schema_name, "s_a");
        assert_eq!(ctx.scopes, vec!["ledger:read"]);
    }

    #[test]
    fn expired_token_is_unauthorized_with_reference_message() {
        let claims = json!({
            "sub": "u", "exp": 1000i64, // 1970 — expired
            "active_tenant_context": "t",
            "tenant_mappings": [{"tenant_id": "t"}],
        });
        let err = resolve_tenant_context(&mint(claims), SECRET).unwrap_err();
        assert_eq!(err, AuthError::Unauthorized("Token has expired"));
    }

    #[test]
    fn tampered_signature_is_rejected() {
        let token = mint(valid_claims());
        let mut chars: Vec<char> = token.chars().collect();
        let last = chars.pop().unwrap();
        chars.push(if last == 'A' { 'B' } else { 'A' });
        let tampered: String = chars.into_iter().collect();
        let err = resolve_tenant_context(&tampered, SECRET).unwrap_err();
        assert_eq!(err, AuthError::Unauthorized("Invalid token signature"));
    }

    #[test]
    fn missing_exp_is_rejected_as_malformed() {
        let claims = json!({
            "sub": "u",
            "active_tenant_context": "t",
            "tenant_mappings": [{"tenant_id": "t"}],
        });
        let err = resolve_tenant_context(&mint(claims), SECRET).unwrap_err();
        assert_eq!(err, AuthError::Unauthorized("Invalid token signature"));
    }

    #[test]
    fn wrong_algorithm_is_rejected() {
        let token = encode(
            &jsonwebtoken::Header::new(Algorithm::HS512),
            &valid_claims(),
            &jsonwebtoken::EncodingKey::from_secret(SECRET.as_bytes()),
        )
        .unwrap();
        let err = resolve_tenant_context(&token, SECRET).unwrap_err();
        assert_eq!(err, AuthError::Unauthorized("Invalid token signature"));
    }

    #[test]
    fn missing_claims_are_malformed() {
        for claims in [
            json!({"exp": 4102444800i64}),
            json!({"sub": "u", "exp": 4102444800i64}),
            json!({"sub": "u", "exp": 4102444800i64, "active_tenant_context": "t"}),
        ] {
            let err = resolve_tenant_context(&mint(claims.clone()), SECRET).unwrap_err();
            assert_eq!(err, AuthError::Unauthorized("Malformed token claims"), "{claims}");
        }
    }

    #[test]
    fn missing_secret_is_server_misconfiguration() {
        let err = resolve_tenant_context("any", "").unwrap_err();
        assert!(matches!(err, AuthError::ServerMisconfiguration(_)));
    }

    #[test]
    fn empty_scopes_and_schema_default() {
        let claims = json!({
            "sub": "u", "exp": 4102444800i64,
            "active_tenant_context": "t",
            "tenant_mappings": [{"tenant_id": "t"}],
        });
        let ctx = resolve_tenant_context(&mint(claims), SECRET).unwrap();
        assert_eq!(ctx.scopes, Vec::<String>::new());
        assert_eq!(ctx.schema_name, "");
    }
}
