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
use jsonwebtoken::{decode, Algorithm, DecodingKey, Validation};
use sea_orm::{ConnectionTrait, DatabaseBackend, Statement};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::RwLock;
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

/// A validated user projection derived from a canonical RS256 access token.
///
/// Authentication remains owned by the configured issuer, while LedgerMind
/// owns the catalog membership and scope intersection that follows it.
#[derive(Clone)]
pub struct ExternalUser {
    subject: String,
    canonical_identity: Option<String>,
    scopes: Vec<String>,
    is_system_admin: bool,
    jti: Option<String>,
    session_id: Option<String>,
    client: Option<String>,
    exp: i64,
}

// Token identifiers are credentials-adjacent: never print them.
impl std::fmt::Debug for ExternalUser {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ExternalUser")
            .field("subject", &self.subject)
            .field("canonical_identity", &self.canonical_identity)
            .field("scopes", &self.scopes)
            .field("is_system_admin", &self.is_system_admin)
            .field("jti", &self.jti.as_ref().map(|_| "<redacted>"))
            .field(
                "session_id",
                &self.session_id.as_ref().map(|_| "<redacted>"),
            )
            .field("exp", &self.exp)
            .finish()
    }
}

impl ExternalUser {
    /// The token's unique id (`jti`), when it carries a usable one.
    pub fn jti(&self) -> Option<&str> {
        self.jti.as_deref()
    }

    /// The auth-service session the token belongs to (`session_id`).
    pub fn session_id(&self) -> Option<&str> {
        self.session_id.as_deref()
    }

    /// The OAuth client the token was issued to, when the token names it.
    pub fn client(&self) -> Option<&str> {
        self.client.as_deref()
    }

    /// The token's expiry as a Unix timestamp (seconds).
    pub fn expires_at_unix(&self) -> i64 {
        self.exp
    }

    pub fn central_identity_id(&self) -> &str {
        self.canonical_identity.as_deref().unwrap_or(&self.subject)
    }

    /// The scopes granted by the verified token (read-only projection).
    pub fn scopes(&self) -> &[String] {
        &self.scopes
    }

    pub fn has_scope(&self, scope: &str) -> bool {
        let requires_admin = scope == "admin:*" || scope.starts_with("admin:");
        if requires_admin && !self.is_system_admin {
            return false;
        }
        if self.scopes.iter().any(|granted| granted == scope)
            || (self.is_system_admin && self.scopes.iter().any(|granted| granted == "admin:*"))
        {
            return true;
        }
        scope
            .split_once(':')
            .map(|(namespace, _)| {
                self.scopes
                    .iter()
                    .any(|granted| granted == &format!("{namespace}:*"))
            })
            .unwrap_or(false)
    }
}

#[derive(Debug, Deserialize)]
struct ExternalClaims {
    sub: String,
    #[allow(dead_code)]
    iss: Option<String>,
    aud: Option<Value>,
    exp: i64,
    #[allow(dead_code)]
    iat: i64,
    #[serde(rename = "type")]
    typ: String,
    jti: Option<String>,
    session_id: Option<String>,
    client_id: Option<String>,
    azp: Option<String>,
    central_user_id: Option<String>,
    auth_user_id: Option<String>,
    scopes: Option<Vec<String>>,
    scope: Option<String>,
    is_system_admin: Option<bool>,
    identity_class: Option<String>,
}

#[derive(Debug, Deserialize)]
struct Jwks {
    keys: Vec<Jwk>,
}

#[derive(Debug, Deserialize)]
struct Jwk {
    kty: String,
    kid: String,
    n: String,
    e: String,
}

struct CachedJwks {
    fetched_at: Instant,
    keys: HashMap<String, Arc<DecodingKey>>,
}

/// In-repository canonical-auth verifier.
///
/// This keeps the Rust release self-contained while preserving the previous
/// issuer contract: RS256 access tokens, issuer and audience validation, a
/// five-minute JWKS cache, and one refresh after an unknown `kid`.
pub struct ExternalVerifier {
    issuer: String,
    audience: String,
    jwks_uri: Option<String>,
    ttl: Duration,
    http: reqwest::Client,
    cache: Arc<RwLock<Option<CachedJwks>>>,
}

impl ExternalVerifier {
    pub fn new(issuer: impl Into<String>, audience: impl Into<String>) -> Self {
        Self {
            issuer: issuer.into().trim_end_matches('/').to_string(),
            audience: audience.into(),
            jwks_uri: None,
            ttl: Duration::from_secs(300),
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(10))
                .build()
                .unwrap_or_else(|_| reqwest::Client::new()),
            cache: Arc::new(RwLock::new(None)),
        }
    }

    pub fn with_jwks_uri(mut self, uri: impl Into<String>) -> Self {
        self.jwks_uri = Some(uri.into());
        self
    }

    /// The immutable issuer against which this verifier validates tokens.
    pub(crate) fn issuer(&self) -> &str {
        &self.issuer
    }

    fn jwks_uri(&self) -> String {
        self.jwks_uri
            .clone()
            .unwrap_or_else(|| format!("{}/.well-known/jwks.json", self.issuer))
    }

    async fn refresh_jwks(&self) -> Result<(), String> {
        let response = self
            .http
            .get(self.jwks_uri())
            .send()
            .await
            .map_err(|error| format!("JWKS request failed: {error}"))?;
        if !response.status().is_success() {
            return Err(format!("JWKS request failed: {}", response.status()));
        }
        let jwks = response
            .json::<Jwks>()
            .await
            .map_err(|error| format!("invalid JWKS response: {error}"))?;
        let mut keys = HashMap::new();
        for jwk in jwks.keys {
            if jwk.kty != "RSA" {
                continue;
            }
            if let Ok(key) = DecodingKey::from_rsa_components(&jwk.n, &jwk.e) {
                keys.insert(jwk.kid, Arc::new(key));
            }
        }
        if keys.is_empty() {
            return Err("JWKS response contains no usable RSA keys".to_string());
        }
        let mut cache = self.cache.write().await;
        *cache = Some(CachedJwks {
            fetched_at: Instant::now(),
            keys,
        });
        Ok(())
    }

    async fn ensure_cached(&self) -> Result<(), String> {
        let fresh = self
            .cache
            .read()
            .await
            .as_ref()
            .is_some_and(|cached| cached.fetched_at.elapsed() <= self.ttl);
        if !fresh {
            self.refresh_jwks().await?;
        }
        Ok(())
    }

    async fn cached_key(&self, kid: Option<&str>) -> Option<Arc<DecodingKey>> {
        let cache = self.cache.read().await;
        let cached = cache.as_ref()?;
        match kid.filter(|value| !value.is_empty()) {
            Some(kid) => cached.keys.get(kid).cloned(),
            None => cached.keys.values().next().cloned(),
        }
    }

    /// Verify an access token and return only the identity/scope projection
    /// needed by LedgerMind's authorization boundary.
    pub async fn verify(&self, token: &str) -> Result<ExternalUser, String> {
        let header = jsonwebtoken::decode_header(token)
            .map_err(|error| format!("invalid token header: {error}"))?;
        if header.alg != Algorithm::RS256 {
            return Err("unsupported token algorithm".to_string());
        }

        self.ensure_cached().await?;
        let key = match self.cached_key(header.kid.as_deref()).await {
            Some(key) => key,
            None => {
                let mut cache = self.cache.write().await;
                *cache = None;
                drop(cache);
                self.ensure_cached().await?;
                self.cached_key(header.kid.as_deref())
                    .await
                    .ok_or_else(|| "token signing key was not found".to_string())?
            }
        };

        let mut validation = Validation::new(Algorithm::RS256);
        validation.validate_aud = false;
        validation.set_issuer(std::slice::from_ref(&self.issuer));
        validation.leeway = 0;
        let claims = decode::<ExternalClaims>(token, key.as_ref(), &validation)
            .map_err(|error| format!("invalid or expired token: {error}"))?
            .claims;

        if claims.typ != "access" {
            return Err("token is not an access token".to_string());
        }
        if !audience_matches(claims.aud.as_ref(), &self.audience) {
            return Err("token audience does not match LedgerMind".to_string());
        }
        if claims.sub.is_empty() {
            return Err("token subject is missing".to_string());
        }

        Ok(project_claims(claims))
    }
}

/// Project verified claims into the identity/scope/revocation view.
fn project_claims(claims: ExternalClaims) -> ExternalUser {
    let scopes = claims.scopes.unwrap_or_else(|| {
        claims
            .scope
            .as_deref()
            .unwrap_or_default()
            .split_whitespace()
            .map(str::to_string)
            .collect()
    });
    let is_system_admin = claims.is_system_admin.unwrap_or(false)
        || claims.identity_class.as_deref() == Some("system_admin");
    ExternalUser {
        subject: claims.sub,
        canonical_identity: claims.central_user_id.or(claims.auth_user_id),
        scopes,
        is_system_admin,
        jti: clean_id(claims.jti),
        session_id: clean_id(claims.session_id),
        client: clean_id(claims.client_id).or_else(|| clean_id(claims.azp)),
        exp: claims.exp,
    }
}

/// A blank identifier is the same as an absent one.
fn clean_id(raw: Option<String>) -> Option<String> {
    raw.map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

/// Longest identifier the denylist can hold (`CHECK (length(value) <= 128)`).
pub const MAX_REVOCATION_ID_LEN: usize = 128;

/// Pure decision for one denylist lookup. `Ok(true)` means a live row matched.
/// A lookup error is NEVER read as "not revoked": it rejects the request
/// without telling the client to sign out (503-class, not 401).
fn revocation_decision(lookup: Result<bool, ()>) -> Result<(), AuthError> {
    match lookup {
        Ok(false) => Ok(()),
        Ok(true) => Err(AuthError::Unauthorized("token revoked")),
        Err(()) => Err(AuthError::ServerMisconfiguration(
            "token revocation check unavailable",
        )),
    }
}

/// Look a `jti` / `session_id` pair up in `global_catalog.revoked_access_tokens`
/// (one indexed query). Tokens with neither identifier skip the lookup.
pub async fn ensure_ids_not_revoked(
    registry: &crate::db::DbRegistry,
    jti: Option<&str>,
    session_id: Option<&str>,
) -> Result<(), AuthError> {
    let jti = jti.map(str::trim).filter(|v| !v.is_empty());
    let session_id = session_id.map(str::trim).filter(|v| !v.is_empty());
    if jti.is_none() && session_id.is_none() {
        return Ok(());
    }
    let lookup = registry
        .catalog
        .query_one(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "SELECT 1 AS one FROM global_catalog.revoked_access_tokens \
             WHERE expires_at > now() \
               AND ((kind = 'JTI' AND value = $1::text) \
                 OR (kind = 'SESSION' AND value = $2::text)) \
             LIMIT 1",
            [
                jti.map(str::to_string).into(),
                session_id.map(str::to_string).into(),
            ],
        ))
        .await
        .map(|row| row.is_some())
        .map_err(|error| {
            tracing::error!(%error, "revoked_access_tokens lookup failed; rejecting request");
        });
    revocation_decision(lookup)
}

/// The shared revocation gate. Call it right after `ExternalVerifier::verify`
/// on EVERY path that accepts an external bearer.
pub async fn ensure_not_revoked(
    registry: &crate::db::DbRegistry,
    user: &ExternalUser,
) -> Result<(), AuthError> {
    ensure_ids_not_revoked(registry, user.jti(), user.session_id()).await?;
    // So an operator can see and end the session; never delays the request.
    crate::admin::account_sessions::seen(
        registry,
        user.central_identity_id(),
        user.session_id(),
        user.client(),
    );
    Ok(())
}

/// Same gate for call sites whose registry is optional. A token that carries
/// identifiers cannot be checked without the catalog, so that fails closed.
pub async fn ensure_not_revoked_opt(
    registry: Option<&Arc<crate::db::DbRegistry>>,
    user: &ExternalUser,
) -> Result<(), AuthError> {
    match registry {
        Some(registry) => ensure_not_revoked(registry, user).await,
        None if user.jti().is_none() && user.session_id().is_none() => Ok(()),
        None => Err(AuthError::ServerMisconfiguration(
            "auth data plane is not configured",
        )),
    }
}

fn audience_matches(audience: Option<&Value>, expected: &str) -> bool {
    match audience {
        Some(Value::String(value)) => value == expected,
        Some(Value::Array(values)) => values.iter().any(|value| value.as_str() == Some(expected)),
        _ => false,
    }
}

/// Build the canonical auth-service verifier from environment configuration.
/// No network request is made here; JWKS is fetched lazily and cached locally.
/// Returning `None` preserves perimeter-only/unit-test startup when the
/// canonical issuer is not configured.
pub fn external_verifier_from_env() -> Result<Option<Arc<ExternalVerifier>>, String> {
    let Some(issuer) = std::env::var(AUTH_SERVICE_ISSUER_ENV)
        .ok()
        .filter(|value| !value.trim().is_empty())
    else {
        return Ok(None);
    };

    let audience = std::env::var(AUTH_SERVICE_AUDIENCE_ENV).map_err(|_| {
        format!("{AUTH_SERVICE_AUDIENCE_ENV} is required when canonical auth is enabled")
    })?;
    if audience.trim().is_empty() {
        return Err(format!(
            "{AUTH_SERVICE_AUDIENCE_ENV} is required when canonical auth is enabled"
        ));
    }
    let mut verifier = ExternalVerifier::new(issuer, audience);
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
/// First sign-in: make sure the person behind a canonical token has a catalog
/// account (a `users` row, as workspace provisioning also creates) and a credit
/// account with the signup grant. Idempotent: later sign-ins change nothing and
/// the grant is written once. Returns the account (user) id.
pub async fn ensure_account(
    registry: &crate::db::DbRegistry,
    subject: &str,
) -> Result<Uuid, AuthError> {
    let user_id =
        Uuid::parse_str(subject.trim()).map_err(|_| unauthorized("Malformed token claims"))?;
    registry
        .catalog
        .execute(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "INSERT INTO global_catalog.users (id,email,password_hash,first_name,last_name) \
             VALUES ($1::uuid,$2,'!external-auth','','') ON CONFLICT (id) DO NOTHING",
            vec![
                user_id.to_string().into(),
                format!("{user_id}@external.invalid").into(),
            ],
        ))
        .await
        .map_err(|_| AuthError::ServerMisconfiguration("account lookup unavailable"))?;
    crate::copilot::metering::ensure_account(registry, user_id)
        .await
        .map_err(|_| AuthError::ServerMisconfiguration("credit account unavailable"))?;
    Ok(user_id)
}

/// One workspace a person belongs to, as the workspace list shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceMembership {
    pub tenant_id: String,
    pub label: String,
    /// The person's role there (`COMPANY_OWNER`, `CA_PARTNER`, ...).
    pub role: String,
    /// The workspace's own state (`ACTIVE`, `PROVISIONING`, ...).
    pub status: String,
    pub granted_scopes: Vec<String>,
    /// The accounting firm this membership comes from (id, name), when the
    /// person is on the workspace as one of a firm's people.
    pub firm: Option<(String, String)>,
}

/// The workspaces a person can open, oldest membership first.
///
/// A suspended workspace is left out: opening it is refused
/// (`resolve_external_tenant_context`), so listing it only offers a dead end.
pub async fn workspace_memberships(
    registry: &crate::db::DbRegistry,
    user_id: Uuid,
) -> Result<Vec<WorkspaceMembership>, sea_orm::DbErr> {
    let rows = registry
        .catalog
        .query_all(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "SELECT ta.tenant_id::text AS tenant_id, t.name, ta.granted_scopes, \
                    ta.assigned_role::text AS role, \
                    f.id::text AS firm_id, f.name AS firm_name, \
                    COALESCE((SELECT d.status::text FROM global_catalog.legal_entity_directory d \
                              WHERE d.tenant_id = ta.tenant_id LIMIT 1), 'ACTIVE') AS status \
             FROM global_catalog.tenant_assignments ta \
             JOIN global_catalog.tenants t ON t.id = ta.tenant_id \
             LEFT JOIN global_catalog.firms f ON f.id = ta.firm_id \
             WHERE ta.user_id = $1::uuid \
               AND NOT EXISTS (SELECT 1 FROM global_catalog.legal_entity_directory d \
                               WHERE d.tenant_id = ta.tenant_id AND d.status = 'SUSPENDED') \
             ORDER BY ta.created_at ASC",
            [user_id.to_string().into()],
        ))
        .await?;
    rows.iter()
        .map(|row| {
            Ok(WorkspaceMembership {
                tenant_id: row.try_get("", "tenant_id")?,
                label: row.try_get("", "name")?,
                role: row.try_get("", "role")?,
                status: row.try_get("", "status")?,
                granted_scopes: row.try_get("", "granted_scopes")?,
                firm: row
                    .try_get::<Option<String>>("", "firm_id")?
                    .zip(row.try_get::<Option<String>>("", "firm_name")?),
            })
        })
        .collect()
}

/// Refuse an account an operator has deactivated.
///
/// The workspace paths check this in their membership query. A path that
/// serves an account without a workspace (the AI relay, firms, making or joining
/// a workspace) has no such query, so it must call this, or a deactivated person
/// keeps using it until their token expires. An account with no catalog row yet is active, as
/// in the membership query.
pub async fn ensure_account_active(
    registry: &crate::db::DbRegistry,
    user_id: Uuid,
) -> Result<(), AuthError> {
    let row = registry
        .catalog
        .query_one(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "SELECT is_active FROM global_catalog.users WHERE id = $1::uuid",
            vec![user_id.to_string().into()],
        ))
        .await
        .map_err(|_| AuthError::ServerMisconfiguration("account lookup unavailable"))?;
    let active = match row {
        Some(row) => row
            .try_get::<Option<bool>>("", "is_active")
            .map_err(|_| AuthError::ServerMisconfiguration("account lookup unavailable"))?
            .unwrap_or(true),
        None => true,
    };
    if active {
        Ok(())
    } else {
        Err(AuthError::Forbidden("This account is deactivated"))
    }
}

/// The refusal a request gets when it names no workspace and its caller
/// belongs to several. Clients match on the leading token.
pub const WORKSPACE_REQUIRED: &str = "workspace_required: name the workspace with x-tenant-id";

/// How many workspaces a person can open, counted no further than two.
pub async fn open_workspace_count(
    registry: &crate::db::DbRegistry,
    user_id: Uuid,
) -> Result<i64, AuthError> {
    let row = registry
        .catalog
        .query_one(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "SELECT count(*)::bigint AS n FROM ( \
               SELECT 1 FROM global_catalog.tenant_assignments ta \
               LEFT JOIN global_catalog.users u ON u.id = ta.user_id \
               WHERE ta.user_id = $1::uuid AND COALESCE(u.is_active, TRUE) \
                 AND NOT EXISTS (SELECT 1 FROM global_catalog.legal_entity_directory d \
                                 WHERE d.tenant_id = ta.tenant_id AND d.status = 'SUSPENDED') \
               LIMIT 2) open",
            vec![user_id.to_string().into()],
        ))
        .await
        .map_err(|_| unauthorized("Invalid or expired token"))?;
    row.map(|row| row.try_get::<i64>("", "n"))
        .transpose()
        .map_err(|_| unauthorized("Invalid or expired token"))
        .map(|n| n.unwrap_or(0))
}

/// [`resolve_external_tenant_context`] for the REST routes: a request that
/// names no workspace is refused when its caller belongs to several, instead
/// of being answered from the oldest membership. A person in one workspace is
/// served as before. GraphQL keeps the fallback (its contract is frozen).
pub async fn resolve_external_tenant_context_named(
    verifier: &ExternalVerifier,
    registry: &crate::db::DbRegistry,
    token: &str,
    requested_tenant: Option<&str>,
) -> Result<TenantContext, AuthError> {
    resolve_external(verifier, registry, token, requested_tenant, true).await
}

pub async fn resolve_external_tenant_context(
    verifier: &ExternalVerifier,
    registry: &crate::db::DbRegistry,
    token: &str,
    requested_tenant: Option<&str>,
) -> Result<TenantContext, AuthError> {
    resolve_external(verifier, registry, token, requested_tenant, false).await
}

async fn resolve_external(
    verifier: &ExternalVerifier,
    registry: &crate::db::DbRegistry,
    token: &str,
    requested_tenant: Option<&str>,
    must_name_workspace: bool,
) -> Result<TenantContext, AuthError> {
    let user = verifier
        .verify(token)
        .await
        .map_err(|_| unauthorized("Invalid or expired token"))?;
    ensure_not_revoked(registry, &user).await?;
    let user_id = Uuid::parse_str(user.central_identity_id())
        .map_err(|_| unauthorized("Malformed token claims"))?;
    let named = requested_tenant.is_some_and(|value| !value.trim().is_empty());
    if must_name_workspace && !named && open_workspace_count(registry, user_id).await? > 1 {
        return Err(AuthError::Forbidden(WORKSPACE_REQUIRED));
    }

    let (sql, values) = match requested_tenant.filter(|value| !value.trim().is_empty()) {
        Some(tenant_id) => (
            "SELECT ta.tenant_id::text AS tenant_id, t.target_schema_name, ta.granted_scopes \
             FROM global_catalog.tenant_assignments ta \
             JOIN global_catalog.tenants t ON t.id = ta.tenant_id \
             LEFT JOIN global_catalog.users u ON u.id = ta.user_id \
             WHERE ta.user_id = $1::uuid AND ta.tenant_id = $2::uuid \
               AND COALESCE(u.is_active, TRUE) \
               AND NOT EXISTS (SELECT 1 FROM global_catalog.legal_entity_directory d \
                               WHERE d.tenant_id = ta.tenant_id AND d.status = 'SUSPENDED') \
             LIMIT 1",
            vec![user_id.to_string().into(), tenant_id.to_string().into()],
        ),
        None => (
            "SELECT ta.tenant_id::text AS tenant_id, t.target_schema_name, ta.granted_scopes \
             FROM global_catalog.tenant_assignments ta \
             JOIN global_catalog.tenants t ON t.id = ta.tenant_id \
             LEFT JOIN global_catalog.users u ON u.id = ta.user_id \
             WHERE ta.user_id = $1::uuid AND COALESCE(u.is_active, TRUE) \
               AND NOT EXISTS (SELECT 1 FROM global_catalog.legal_entity_directory d \
                               WHERE d.tenant_id = ta.tenant_id AND d.status = 'SUSPENDED') \
             ORDER BY ta.created_at ASC LIMIT 1",
            vec![user_id.to_string().into()],
        ),
    };

    let row = registry
        .catalog
        .query_one(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            sql,
            values,
        ))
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

/// Verify a raw bearer JWT string and return its claim payload.
///
/// Dev/test fallback only — the HS256 claims path is the trust root when no
/// canonical verifier exists (the same posture as the GraphQL dev branch).
/// Canonical deployments must never consume membership from client claims.
pub fn resolve_claims_payload(token: &str, secret: &str) -> Result<Value, AuthError> {
    if secret.trim().is_empty() {
        // Server misconfiguration surfaces distinctly from client failures.
        return Err(AuthError::ServerMisconfiguration(
            "JWT signing secret is not configured",
        ));
    }

    let mut validation = Validation::new(JWT_ALGORITHM);
    validation.required_spec_claims.insert("exp".to_string());
    validation.validate_exp = true;

    decode::<Value>(
        token,
        &DecodingKey::from_secret(secret.as_bytes()),
        &validation,
    )
    .map(|data| data.claims)
    .map_err(|e| match e.kind() {
        jsonwebtoken::errors::ErrorKind::ExpiredSignature => unauthorized("Token has expired"),
        _ => unauthorized("Invalid token signature"),
    })
}

/// Verify a raw bearer JWT string and resolve the tenant context.
///
/// Pure function of `(token, secret, requested_tenant)` — exercised directly
/// by property and unit tests (Property 3). `requested_tenant` is the
/// explicit `x-tenant-id` selection: it only resolves when the token maps
/// it (same BOLA boundary as the active context); an unmapped selection is
/// Forbidden, never silently applied or downgraded to the active tenant.
pub fn resolve_tenant_context(
    token: &str,
    secret: &str,
    requested_tenant: Option<&str>,
) -> Result<TenantContext, AuthError> {
    let payload = resolve_claims_payload(token, secret)?;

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
    // tenant_id equals the requested (or, absent, active) context and never
    // let a later entry override it (Requirement 3.3).
    let selected = requested_tenant
        .filter(|value| !value.trim().is_empty())
        .unwrap_or(active);
    for entry in raw_mappings {
        let Some(obj) = entry.as_object() else {
            continue;
        };
        if obj.get("tenant_id").and_then(Value::as_str) != Some(selected) {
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
            tenant_id: selected.to_string(),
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
            let err = resolve_tenant_context(&mint(claims), SECRET, None).unwrap_err();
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
            let ctx = resolve_tenant_context(&mint(claims), SECRET, None).unwrap();
            prop_assert_eq!(ctx.schema_name, "first-schema");
            prop_assert_eq!(ctx.scopes, vec!["one".to_string()]);
        }
    }

    #[test]
    fn happy_path_maps_all_fields() {
        let ctx = resolve_tenant_context(&mint(valid_claims()), SECRET, None).unwrap();
        assert_eq!(ctx.user_id, "user-1");
        assert_eq!(ctx.tenant_id, "tenant-a");
        assert_eq!(ctx.schema_name, "s_a");
        assert_eq!(ctx.scopes, vec!["ledger:read"]);
    }

    #[test]
    fn requested_tenant_selects_mapped_context() {
        let claims = json!({
            "sub": "u", "exp": 4102444800i64,
            "active_tenant_context": "tenant-a",
            "tenant_mappings": [
                {"tenant_id": "tenant-a", "schema_name": "s_a", "scopes": ["ledger:read"]},
                {"tenant_id": "tenant-b", "schema_name": "s_b", "scopes": ["ledger:write"]}
            ],
        });
        let ctx = resolve_tenant_context(&mint(claims), SECRET, Some("tenant-b")).unwrap();
        assert_eq!(ctx.tenant_id, "tenant-b");
        assert_eq!(ctx.schema_name, "s_b");
        assert_eq!(ctx.scopes, vec!["ledger:write"]);
    }

    #[test]
    fn requested_tenant_unmapped_is_forbidden_not_active() {
        let err =
            resolve_tenant_context(&mint(valid_claims()), SECRET, Some("tenant-x")).unwrap_err();
        assert!(matches!(err, AuthError::Forbidden(_)));
    }

    #[test]
    fn expired_token_is_unauthorized_with_reference_message() {
        let claims = json!({
            "sub": "u", "exp": 1000i64, // 1970 — expired
            "active_tenant_context": "t",
            "tenant_mappings": [{"tenant_id": "t"}],
        });
        let err = resolve_tenant_context(&mint(claims), SECRET, None).unwrap_err();
        assert_eq!(err, AuthError::Unauthorized("Token has expired"));
    }

    #[test]
    fn tampered_signature_is_rejected() {
        let token = mint(valid_claims());
        let mut chars: Vec<char> = token.chars().collect();
        let last = chars.pop().unwrap();
        chars.push(if last == 'A' { 'B' } else { 'A' });
        let tampered: String = chars.into_iter().collect();
        let err = resolve_tenant_context(&tampered, SECRET, None).unwrap_err();
        assert_eq!(err, AuthError::Unauthorized("Invalid token signature"));
    }

    #[test]
    fn missing_exp_is_rejected_as_malformed() {
        let claims = json!({
            "sub": "u",
            "active_tenant_context": "t",
            "tenant_mappings": [{"tenant_id": "t"}],
        });
        let err = resolve_tenant_context(&mint(claims), SECRET, None).unwrap_err();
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
        let err = resolve_tenant_context(&token, SECRET, None).unwrap_err();
        assert_eq!(err, AuthError::Unauthorized("Invalid token signature"));
    }

    #[test]
    fn missing_claims_are_malformed() {
        for claims in [
            json!({"exp": 4102444800i64}),
            json!({"sub": "u", "exp": 4102444800i64}),
            json!({"sub": "u", "exp": 4102444800i64, "active_tenant_context": "t"}),
        ] {
            let err = resolve_tenant_context(&mint(claims.clone()), SECRET, None).unwrap_err();
            assert_eq!(
                err,
                AuthError::Unauthorized("Malformed token claims"),
                "{claims}"
            );
        }
    }

    #[test]
    fn missing_secret_is_server_misconfiguration() {
        let err = resolve_tenant_context("any", "", None).unwrap_err();
        assert!(matches!(err, AuthError::ServerMisconfiguration(_)));
    }

    #[test]
    fn empty_scopes_and_schema_default() {
        let claims = json!({
            "sub": "u", "exp": 4102444800i64,
            "active_tenant_context": "t",
            "tenant_mappings": [{"tenant_id": "t"}],
        });
        let ctx = resolve_tenant_context(&mint(claims), SECRET, None).unwrap();
        assert_eq!(ctx.scopes, Vec::<String>::new());
        assert_eq!(ctx.schema_name, "");
    }

    fn external_claims(extra: Value) -> ExternalClaims {
        let mut base = json!({
            "sub": "3f2b8c1e-5a47-4d0e-9b6a-1c2d3e4f5a6b",
            "iss": "http://issuer",
            "aud": "http://aud",
            "exp": 1_900_000_000i64,
            "iat": 1_899_999_100i64,
            "type": "access",
            "scope": "openid platform:admin",
        });
        base.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        serde_json::from_value(base).unwrap()
    }

    #[test]
    fn external_claims_project_jti_session_and_exp() {
        let user = project_claims(external_claims(json!({
            "jti": "jti-1", "session_id": "sess-1"
        })));
        assert_eq!(user.jti(), Some("jti-1"));
        assert_eq!(user.session_id(), Some("sess-1"));
        assert_eq!(user.expires_at_unix(), 1_900_000_000);
        assert!(user.has_scope("platform:admin"));
    }

    #[test]
    fn missing_or_blank_identifiers_read_as_absent() {
        let none = project_claims(external_claims(json!({})));
        assert_eq!((none.jti(), none.session_id()), (None, None));
        let blank = project_claims(external_claims(json!({
            "jti": "  ", "session_id": ""
        })));
        assert_eq!((blank.jti(), blank.session_id()), (None, None));
        let padded = project_claims(external_claims(json!({"jti": " abc "})));
        assert_eq!(padded.jti(), Some("abc"));
    }

    #[test]
    fn debug_output_redacts_token_identifiers() {
        let user = project_claims(external_claims(json!({
            "jti": "secret-jti-value", "session_id": "secret-session-value"
        })));
        let printed = format!("{user:?}");
        assert!(!printed.contains("secret-jti-value"));
        assert!(!printed.contains("secret-session-value"));
        assert!(printed.contains("<redacted>"));
    }

    #[test]
    fn revocation_decision_is_exhaustive_and_fails_closed() {
        assert!(revocation_decision(Ok(false)).is_ok());
        assert!(matches!(
            revocation_decision(Ok(true)),
            Err(AuthError::Unauthorized("token revoked"))
        ));
        // A lookup error rejects (never "not revoked") and is not a 401, so
        // clients do not sign out on a transient database failure.
        assert!(matches!(
            revocation_decision(Err(())),
            Err(AuthError::ServerMisconfiguration(_))
        ));
    }
}
