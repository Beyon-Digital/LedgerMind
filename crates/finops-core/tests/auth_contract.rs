use std::env;
use std::ffi::OsString;
use std::sync::{Mutex, MutexGuard};

use finops_core::{
    AuthError, JWT_ALGORITHM, JWT_SIGNING_SECRET_ENV, TenantContext, resolve_tenant_context,
};
use jsonwebtoken::{Algorithm, EncodingKey, Header, encode};
use serde_json::{Value, json};

const TEST_SECRET: &str = "test-signing-secret-do-not-use-in-prod";
const WRONG_SECRET: &str = "wrong-signing-secret-do-not-use-in-prod";
const FUTURE_EXP: u64 = 9_999_999_999;
static ENVIRONMENT_LOCK: Mutex<()> = Mutex::new(());

struct SecretEnvironment<'a> {
    _guard: MutexGuard<'a, ()>,
    previous: Option<OsString>,
}

impl SecretEnvironment<'_> {
    fn configured(secret: &str) -> Self {
        let guard = ENVIRONMENT_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let previous = env::var_os(JWT_SIGNING_SECRET_ENV);
        // SAFETY: all environment mutation in this test process is serialized
        // by ENVIRONMENT_LOCK and restored when the guard is dropped.
        unsafe { env::set_var(JWT_SIGNING_SECRET_ENV, secret) };
        Self {
            _guard: guard,
            previous,
        }
    }

    fn missing() -> Self {
        let guard = ENVIRONMENT_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let previous = env::var_os(JWT_SIGNING_SECRET_ENV);
        // SAFETY: all environment mutation in this test process is serialized
        // by ENVIRONMENT_LOCK and restored when the guard is dropped.
        unsafe { env::remove_var(JWT_SIGNING_SECRET_ENV) };
        Self {
            _guard: guard,
            previous,
        }
    }
}

impl Drop for SecretEnvironment<'_> {
    fn drop(&mut self) {
        // SAFETY: the lock remains held while the prior process environment is
        // restored, so no test in this process can observe an intermediate state.
        unsafe {
            match &self.previous {
                Some(value) => env::set_var(JWT_SIGNING_SECRET_ENV, value),
                None => env::remove_var(JWT_SIGNING_SECRET_ENV),
            }
        }
    }
}

fn claims(active: &str, mappings: Value) -> Value {
    json!({
        "sub": "user-123",
        "active_tenant_context": active,
        "tenant_mappings": mappings,
        "exp": FUTURE_EXP
    })
}

fn sign_with_algorithm(claims: &Value, secret: &str, algorithm: Algorithm) -> String {
    encode(
        &Header::new(algorithm),
        claims,
        &EncodingKey::from_secret(secret.as_bytes()),
    )
    .expect("test token must encode")
}

fn sign(claims: &Value) -> String {
    sign_with_algorithm(claims, TEST_SECRET, JWT_ALGORITHM)
}

/// Validates: Requirements 6.1, 6.2, 6.3
#[test]
fn valid_hs256_token_maps_identity_tenant_schema_and_scopes() {
    let _environment = SecretEnvironment::configured(TEST_SECRET);
    let token = sign(&claims(
        "tenant-a",
        json!([{
            "tenant_id": "tenant-a",
            "schema_name": "schema_a",
            "scopes": ["ledger:read", "ledger:write"]
        }]),
    ));

    assert_eq!(
        resolve_tenant_context(&token),
        Ok(TenantContext {
            user_id: "user-123".to_owned(),
            tenant_id: "tenant-a".to_owned(),
            schema_name: "schema_a".to_owned(),
            scopes: vec!["ledger:read".to_owned(), "ledger:write".to_owned()],
        })
    );
}

/// Validates: Requirements 6.3
#[test]
fn first_matching_mapping_wins_and_later_scopes_cannot_escalate_access() {
    let _environment = SecretEnvironment::configured(TEST_SECRET);
    let token = sign(&claims(
        "tenant-a",
        json!([
            {"tenant_id": "tenant-other", "schema_name": "other", "scopes": ["admin"]},
            {"tenant_id": "tenant-a", "schema_name": "first", "scopes": ["ledger:read"]},
            {"tenant_id": "tenant-a", "schema_name": "second", "scopes": ["ledger:write", "admin"]}
        ]),
    ));

    let context = resolve_tenant_context(&token).expect("first mapping must resolve");
    assert_eq!(context.schema_name, "first");
    assert_eq!(context.scopes, ["ledger:read"]);
    assert!(context.has_scope("ledger:read"));
    assert!(!context.has_scope("ledger:write"));
    assert!(!context.has_scope("admin"));
}

/// Validates: Requirements 6.3, 6.12
#[test]
fn missing_scope_is_not_granted_or_inherited() {
    let _environment = SecretEnvironment::configured(TEST_SECRET);
    let token = sign(&claims(
        "tenant-a",
        json!([
            {"tenant_id": "tenant-a", "schema_name": "first"},
            {"tenant_id": "tenant-a", "schema_name": "later", "scopes": ["ledger:write"]}
        ]),
    ));

    let context = resolve_tenant_context(&token).expect("mapping without scopes remains valid");
    assert!(context.scopes.is_empty());
    assert!(!context.has_scope("ledger:write"));
}

/// Validates: Requirement 6.6
#[test]
fn missing_or_empty_signing_secret_is_a_server_configuration_error() {
    let token = sign(&claims(
        "tenant-a",
        json!([{"tenant_id": "tenant-a", "schema_name": "schema_a"}]),
    ));

    {
        let _environment = SecretEnvironment::missing();
        assert_eq!(
            resolve_tenant_context(&token),
            Err(AuthError::SecretMissing)
        );
    }
    {
        let _environment = SecretEnvironment::configured("");
        assert_eq!(
            resolve_tenant_context(&token),
            Err(AuthError::SecretMissing)
        );
    }
}

/// Validates: Requirements 6.1, 6.5
#[test]
fn empty_malformed_and_non_hs256_tokens_are_invalid_signatures() {
    let _environment = SecretEnvironment::configured(TEST_SECRET);
    let valid_claims = claims(
        "tenant-a",
        json!([{"tenant_id": "tenant-a", "schema_name": "schema_a"}]),
    );
    let wrong_algorithm = sign_with_algorithm(&valid_claims, TEST_SECRET, Algorithm::HS384);

    for token in ["", "not-a-jwt", "header.payload", wrong_algorithm.as_str()] {
        assert_eq!(
            resolve_tenant_context(token),
            Err(AuthError::InvalidSignature),
            "token={token:?}"
        );
    }
}

/// Validates: Requirement 6.5
#[test]
fn invalid_signature_is_classified_before_tenant_selection() {
    let _environment = SecretEnvironment::configured(TEST_SECRET);
    let payload = claims("unmapped", json!([]));
    let token = sign_with_algorithm(&payload, WRONG_SECRET, JWT_ALGORITHM);

    assert_eq!(
        resolve_tenant_context(&token),
        Err(AuthError::InvalidSignature)
    );
}

/// Validates: Requirements 6.2, 6.5
#[test]
fn expired_and_missing_exp_claims_have_distinct_classifications() {
    let _environment = SecretEnvironment::configured(TEST_SECRET);
    let expired = json!({
        "sub": "user-123",
        "active_tenant_context": "tenant-a",
        "tenant_mappings": [{"tenant_id": "tenant-a", "schema_name": "schema_a"}],
        "exp": 1
    });
    let missing_exp = json!({
        "sub": "user-123",
        "active_tenant_context": "tenant-a",
        "tenant_mappings": [{"tenant_id": "tenant-a", "schema_name": "schema_a"}]
    });

    assert_eq!(
        resolve_tenant_context(&sign(&expired)),
        Err(AuthError::Expired)
    );
    assert_eq!(
        resolve_tenant_context(&sign(&missing_exp)),
        Err(AuthError::MalformedClaims)
    );
}

/// Validates: Requirement 6.5
#[test]
fn malformed_required_claims_and_mapping_fields_are_rejected() {
    let _environment = SecretEnvironment::configured(TEST_SECRET);
    let cases = [
        json!({
            "active_tenant_context": "tenant-a",
            "tenant_mappings": [],
            "exp": FUTURE_EXP
        }),
        json!({
            "sub": "user-123",
            "tenant_mappings": [],
            "exp": FUTURE_EXP
        }),
        json!({
            "sub": "user-123",
            "active_tenant_context": "tenant-a",
            "exp": FUTURE_EXP
        }),
        json!({
            "sub": "user-123",
            "active_tenant_context": "tenant-a",
            "tenant_mappings": "not-a-list",
            "exp": FUTURE_EXP
        }),
        json!({
            "sub": "user-123",
            "active_tenant_context": "tenant-a",
            "tenant_mappings": [{
                "tenant_id": "tenant-a",
                "schema_name": "schema_a",
                "scopes": ["ledger:read", 42]
            }],
            "exp": FUTURE_EXP
        }),
    ];

    for malformed_claims in cases {
        assert_eq!(
            resolve_tenant_context(&sign(&malformed_claims)),
            Err(AuthError::MalformedClaims),
            "claims={malformed_claims}"
        );
    }
}

/// Validates: Requirements 6.3, 6.4
#[test]
fn tenant_mismatch_and_empty_mapping_list_are_context_violations() {
    let _environment = SecretEnvironment::configured(TEST_SECRET);
    let mismatch = claims(
        "tenant-unmapped",
        json!([
            {"tenant_id": "tenant-a", "schema_name": "schema_a", "scopes": []},
            {"tenant_id": "tenant-b", "schema_name": "schema_b", "scopes": []}
        ]),
    );
    let no_mappings = claims("tenant-unmapped", json!([]));

    for denied_claims in [&mismatch, &no_mappings] {
        assert_eq!(
            resolve_tenant_context(&sign(denied_claims)),
            Err(AuthError::ContextViolation)
        );
    }
}

/// Validates: Requirements 6.4, 6.5, 6.6
#[test]
fn denial_messages_match_the_legacy_contract_exactly() {
    assert_eq!(AuthError::Expired.to_string(), "Token has expired");
    assert_eq!(
        AuthError::InvalidSignature.to_string(),
        "Invalid token signature"
    );
    assert_eq!(
        AuthError::MalformedClaims.to_string(),
        "Malformed token claims"
    );
    assert_eq!(
        AuthError::ContextViolation.to_string(),
        "Security Context Violation"
    );
    assert_eq!(
        AuthError::SecretMissing.to_string(),
        "JWT signing secret is not configured"
    );
}
