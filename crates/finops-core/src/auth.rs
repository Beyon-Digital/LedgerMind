//! Framework-independent JWT authentication and tenant authorization.
//!
//! Tokens are accepted only when they are signed with HS256, carry an expiry,
//! and select an active tenant present in their tenant mapping list. Tenant
//! selection is deliberately first-match-wins: a duplicate mapping later in
//! the token can never broaden the selected schema or scopes.

use std::env;
use std::error::Error;
use std::fmt;

use jsonwebtoken::errors::ErrorKind;
use jsonwebtoken::{Algorithm, DecodingKey, Validation, decode};
use serde_json::{Map, Value};

/// Environment variable holding the HS256 token-signing secret.
pub const JWT_SIGNING_SECRET_ENV: &str = "JWT_SIGNING_SECRET";

/// The only accepted JWT signing algorithm.
pub const JWT_ALGORITHM: Algorithm = Algorithm::HS256;

/// One tenant to which a token subject is authorized.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TenantMapping {
    pub tenant_id: String,
    pub schema_name: String,
    pub scopes: Vec<String>,
}

/// Authenticated identity and authorization data for the selected tenant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TenantContext {
    pub user_id: String,
    pub tenant_id: String,
    pub schema_name: String,
    pub scopes: Vec<String>,
}

impl TenantContext {
    /// Returns whether the selected tenant mapping grants `required_scope`.
    #[must_use]
    pub fn has_scope(&self, required_scope: &str) -> bool {
        self.scopes.iter().any(|scope| scope == required_scope)
    }
}

/// Stable authentication and tenant-authorization denial classifications.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthError {
    Expired,
    InvalidSignature,
    MalformedClaims,
    ContextViolation,
    SecretMissing,
}

impl fmt::Display for AuthError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Expired => "Token has expired",
            Self::InvalidSignature => "Invalid token signature",
            Self::MalformedClaims => "Malformed token claims",
            Self::ContextViolation => "Security Context Violation",
            Self::SecretMissing => "JWT signing secret is not configured",
        })
    }
}

impl Error for AuthError {}

/// Validates a bearer JWT and resolves its active tenant context.
///
/// The signing secret is read for every call so configuration is not retained
/// in process-global state. A missing or empty secret is a server
/// misconfiguration ([`AuthError::SecretMissing`]), not an authentication
/// denial. JWT decoding is restricted to HS256 and requires the `exp` claim.
///
/// Mapping resolution reproduces the Legacy BOLA boundary: non-object mapping
/// entries are ignored, the first entry matching `active_tenant_context` wins,
/// missing `schema_name`/`scopes` values default to an empty string/list, and a
/// valid token whose active tenant is not mapped is denied with
/// [`AuthError::ContextViolation`].
pub fn resolve_tenant_context(token: &str) -> Result<TenantContext, AuthError> {
    let secret = env::var(JWT_SIGNING_SECRET_ENV)
        .ok()
        .filter(|value| !value.is_empty())
        .ok_or(AuthError::SecretMissing)?;

    resolve_tenant_context_with_secret(token, secret.as_bytes())
}

fn resolve_tenant_context_with_secret(
    token: &str,
    secret: &[u8],
) -> Result<TenantContext, AuthError> {
    let mut validation = Validation::new(JWT_ALGORITHM);
    validation.set_required_spec_claims(&["exp"]);

    let token_data = decode::<Value>(token, &DecodingKey::from_secret(secret), &validation)
        .map_err(classify_decode_error)?;

    context_from_claims(&token_data.claims)
}

fn classify_decode_error(error: jsonwebtoken::errors::Error) -> AuthError {
    match error.kind() {
        ErrorKind::ExpiredSignature => AuthError::Expired,
        ErrorKind::MissingRequiredClaim(_) | ErrorKind::Json(_) => AuthError::MalformedClaims,
        _ => AuthError::InvalidSignature,
    }
}

fn context_from_claims(claims: &Value) -> Result<TenantContext, AuthError> {
    let claims = claims.as_object().ok_or(AuthError::MalformedClaims)?;
    let user_id = required_string(claims, "sub")?;
    let active_tenant = required_string(claims, "active_tenant_context")?;
    let mappings = claims
        .get("tenant_mappings")
        .and_then(Value::as_array)
        .ok_or(AuthError::MalformedClaims)?;

    for entry in mappings {
        let Some(entry) = entry.as_object() else {
            // The Legacy resolver skips non-mapping entries.
            continue;
        };
        if entry.get("tenant_id").and_then(Value::as_str) != Some(active_tenant) {
            continue;
        }

        let mapping = mapping_from_first_match(entry, active_tenant)?;
        return Ok(TenantContext {
            user_id: user_id.to_owned(),
            tenant_id: mapping.tenant_id,
            schema_name: mapping.schema_name,
            scopes: mapping.scopes,
        });
    }

    Err(AuthError::ContextViolation)
}

fn required_string<'a>(
    claims: &'a Map<String, Value>,
    claim_name: &str,
) -> Result<&'a str, AuthError> {
    claims
        .get(claim_name)
        .and_then(Value::as_str)
        .ok_or(AuthError::MalformedClaims)
}

fn mapping_from_first_match(
    entry: &Map<String, Value>,
    active_tenant: &str,
) -> Result<TenantMapping, AuthError> {
    let schema_name = match entry.get("schema_name") {
        None => String::new(),
        Some(value) => value
            .as_str()
            .map(str::to_owned)
            .ok_or(AuthError::MalformedClaims)?,
    };
    let scopes = match entry.get("scopes") {
        None => Vec::new(),
        Some(Value::Array(values)) => values
            .iter()
            .map(|value| {
                value
                    .as_str()
                    .map(str::to_owned)
                    .ok_or(AuthError::MalformedClaims)
            })
            .collect::<Result<Vec<_>, _>>()?,
        Some(_) => return Err(AuthError::MalformedClaims),
    };

    Ok(TenantMapping {
        tenant_id: active_tenant.to_owned(),
        schema_name,
        scopes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use jsonwebtoken::{EncodingKey, Header, encode};
    use serde_json::json;

    const TEST_SECRET: &[u8] = b"auth-module-test-secret";
    const FUTURE_EXP: u64 = 9_999_999_999;

    fn token(claims: &Value) -> String {
        encode(
            &Header::new(JWT_ALGORITHM),
            claims,
            &EncodingKey::from_secret(TEST_SECRET),
        )
        .expect("test claims must encode")
    }

    #[test]
    fn malformed_first_match_is_not_bypassed_by_a_later_mapping() {
        let claims = json!({
            "sub": "user-1",
            "active_tenant_context": "tenant-a",
            "tenant_mappings": [
                {"tenant_id": "tenant-a", "schema_name": "first", "scopes": null},
                {"tenant_id": "tenant-a", "schema_name": "second", "scopes": ["admin"]}
            ],
            "exp": FUTURE_EXP
        });

        assert_eq!(
            resolve_tenant_context_with_secret(&token(&claims), TEST_SECRET),
            Err(AuthError::MalformedClaims)
        );
    }

    #[test]
    fn non_object_mapping_entries_are_ignored_like_the_legacy_resolver() {
        let claims = json!({
            "sub": "user-1",
            "active_tenant_context": "tenant-a",
            "tenant_mappings": [null, "not-a-mapping", 42,
                {"tenant_id": "tenant-a", "schema_name": "schema-a"}],
            "exp": FUTURE_EXP
        });

        let context = resolve_tenant_context_with_secret(&token(&claims), TEST_SECRET)
            .expect("the object mapping must resolve");
        assert_eq!(context.schema_name, "schema-a");
        assert!(context.scopes.is_empty());
    }
}
