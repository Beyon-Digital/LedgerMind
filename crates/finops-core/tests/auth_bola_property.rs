//! Property port of Legacy `test_auth_bola_property` plus authentication-boundary
//! corruptions from `test_auth_authentication_property`.
//!
//! Feature: unified-rust-backend, Property P4: BOLA — a context exists only for
//! a mapped tenant, and the first matching mapping always wins.
//!
//! The runner is intentionally reproducible: 512 cases use ChaCha with the fixed
//! seed `0x4c45444745525034`. Proptest reports the shrunk `BolaCase` on failure,
//! and each assertion includes the seed so a counterexample can be replayed.
//!
//! **Validates: Requirements 6.2, 6.3, 6.4, 6.5, 12.15**

use std::env;
use std::ffi::OsString;
use std::sync::{Mutex, MutexGuard};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use finops_core::{
    AuthError, JWT_ALGORITHM, JWT_SIGNING_SECRET_ENV, TenantContext, resolve_tenant_context,
};
use jsonwebtoken::{EncodingKey, Header, encode};
use proptest::prelude::*;
use proptest::test_runner::{RngAlgorithm, RngSeed};
use serde_json::{Value, json};

const TEST_SECRET: &str = "p4-deterministic-signing-secret";
const FUTURE_EXP: u64 = 9_999_999_999;
const EXPIRED_EXP: u64 = 1;
const PROPTEST_CASES: u32 = 512;
const PROPTEST_SEED: u64 = 0x4c45_4447_4552_5034;
static ENVIRONMENT_LOCK: Mutex<()> = Mutex::new(());

#[derive(Clone, Debug)]
struct MappingSpec {
    tenant_id: String,
    schema_name: String,
    scopes: Vec<String>,
}

impl MappingSpec {
    fn as_claim(&self) -> Value {
        json!({
            "tenant_id": self.tenant_id,
            "schema_name": self.schema_name,
            "scopes": self.scopes,
        })
    }
}

#[derive(Clone, Debug)]
struct BolaCase {
    user_id: String,
    active_tenant: String,
    unmapped_tenant: String,
    mappings: Vec<MappingSpec>,
    first_match_index: usize,
}

impl BolaCase {
    fn claims_for(&self, requested_tenant: &str, exp: Option<u64>) -> Value {
        let mut claims = json!({
            "sub": self.user_id,
            "active_tenant_context": requested_tenant,
            "tenant_mappings": self
                .mappings
                .iter()
                .map(MappingSpec::as_claim)
                .collect::<Vec<_>>(),
        });
        if let Some(exp) = exp {
            claims
                .as_object_mut()
                .expect("claims are constructed as an object")
                .insert("exp".to_owned(), json!(exp));
        }
        claims
    }

    fn expected_context(&self) -> TenantContext {
        let first = &self.mappings[self.first_match_index];
        TenantContext {
            user_id: self.user_id.clone(),
            tenant_id: self.active_tenant.clone(),
            schema_name: first.schema_name.clone(),
            scopes: first.scopes.clone(),
        }
    }
}

struct SecretEnvironment<'a> {
    _guard: MutexGuard<'a, ()>,
    previous: Option<OsString>,
}

impl SecretEnvironment<'_> {
    fn configured() -> Self {
        let guard = ENVIRONMENT_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let previous = env::var_os(JWT_SIGNING_SECRET_ENV);
        // SAFETY: all environment mutation in this test process is serialized
        // by ENVIRONMENT_LOCK and restored before releasing the guard.
        unsafe { env::set_var(JWT_SIGNING_SECRET_ENV, TEST_SECRET) };
        Self {
            _guard: guard,
            previous,
        }
    }
}

impl Drop for SecretEnvironment<'_> {
    fn drop(&mut self) {
        // SAFETY: the lock is still held while the prior value is restored.
        unsafe {
            match &self.previous {
                Some(value) => env::set_var(JWT_SIGNING_SECRET_ENV, value),
                None => env::remove_var(JWT_SIGNING_SECRET_ENV),
            }
        }
    }
}

fn slug() -> impl Strategy<Value = String> {
    proptest::string::string_regex("[a-z][a-z0-9]{0,11}")
        .expect("the identifier strategy regex is valid")
}

fn schema_name() -> impl Strategy<Value = String> {
    proptest::string::string_regex("schema_[a-z][a-z0-9_]{0,15}")
        .expect("the schema strategy regex is valid")
}

fn scopes() -> impl Strategy<Value = Vec<String>> {
    proptest::collection::hash_set(
        proptest::sample::select(vec![
            "ledger:read".to_owned(),
            "ledger:write".to_owned(),
            "invoice:approve".to_owned(),
            "copilot:read".to_owned(),
            "admin".to_owned(),
        ]),
        0..=5,
    )
    .prop_map(|set| {
        let mut scopes = set.into_iter().collect::<Vec<_>>();
        scopes.sort();
        scopes
    })
}

fn unrelated_mapping() -> impl Strategy<Value = MappingSpec> {
    (slug(), schema_name(), scopes()).prop_map(|(tenant, schema_name, scopes)| MappingSpec {
        // This prefix is disjoint from active and unmapped tenant prefixes by
        // construction, avoiding filters and rejected generated cases.
        tenant_id: format!("mapped-{tenant}"),
        schema_name,
        scopes,
    })
}

fn bola_cases() -> impl Strategy<Value = BolaCase> {
    (
        slug(),
        slug(),
        slug(),
        schema_name(),
        scopes(),
        proptest::collection::vec(unrelated_mapping(), 0..=6),
        proptest::collection::vec(unrelated_mapping(), 0..=6),
    )
        .prop_map(
            |(user, active, unmapped, first_schema, first_scopes, prefix, suffix)| {
                let user_id = format!("user-{user}");
                let active_tenant = format!("active-{active}");
                let unmapped_tenant = format!("unmapped-{unmapped}");
                let first_match_index = prefix.len();

                let first_match = MappingSpec {
                    tenant_id: active_tenant.clone(),
                    schema_name: first_schema.clone(),
                    scopes: first_scopes.clone(),
                };

                // A guaranteed conflict proves that later duplicate mappings
                // cannot broaden scopes or replace the selected schema.
                let mut later_scopes = first_scopes;
                later_scopes.push("later-only:scope".to_owned());
                let later_match = MappingSpec {
                    tenant_id: active_tenant.clone(),
                    schema_name: format!("later_{first_schema}"),
                    scopes: later_scopes,
                };

                let mut mappings = prefix;
                mappings.push(first_match);
                mappings.extend(suffix);
                mappings.push(later_match);

                BolaCase {
                    user_id,
                    active_tenant,
                    unmapped_tenant,
                    mappings,
                    first_match_index,
                }
            },
        )
}

fn sign(claims: &Value) -> String {
    encode(
        &Header::new(JWT_ALGORITHM),
        claims,
        &EncodingKey::from_secret(TEST_SECRET.as_bytes()),
    )
    .expect("generated claims must encode")
}

fn flip_signature_byte(token: &str) -> String {
    let (signing_input, encoded_signature) = token
        .rsplit_once('.')
        .expect("encoded JWT must contain a signature segment");
    let mut signature = URL_SAFE_NO_PAD
        .decode(encoded_signature)
        .expect("jsonwebtoken emits a base64url signature");
    signature[0] ^= 0x01;
    format!("{signing_input}.{}", URL_SAFE_NO_PAD.encode(signature))
}

fn assert_boundary(case: &BolaCase) -> Result<(), TestCaseError> {
    let _environment = SecretEnvironment::configured();
    let seed = format!("0x{PROPTEST_SEED:016x}");

    let valid_claims = case.claims_for(&case.active_tenant, Some(FUTURE_EXP));
    let valid_token = sign(&valid_claims);

    prop_assert_eq!(
        resolve_tenant_context(&valid_token),
        Ok(case.expected_context()),
        "same-tenant resolution did not use the earliest mapping; seed={}; case={:?}",
        seed,
        case
    );

    let cross_tenant_token = sign(&case.claims_for(&case.unmapped_tenant, Some(FUTURE_EXP)));
    prop_assert_eq!(
        resolve_tenant_context(&cross_tenant_token),
        Err(AuthError::ContextViolation),
        "an unmapped requested tenant crossed the BOLA boundary; seed={}; case={:?}",
        seed,
        case
    );

    let expired_token = sign(&case.claims_for(&case.active_tenant, Some(EXPIRED_EXP)));
    prop_assert_eq!(
        resolve_tenant_context(&expired_token),
        Err(AuthError::Expired),
        "an expired token produced a tenant context; seed={}; case={:?}",
        seed,
        case
    );

    let missing_exp_token = sign(&case.claims_for(&case.active_tenant, None));
    prop_assert_eq!(
        resolve_tenant_context(&missing_exp_token),
        Err(AuthError::MalformedClaims),
        "a token without exp produced a tenant context; seed={}; case={:?}",
        seed,
        case
    );

    let signature_invalid_token = flip_signature_byte(&valid_token);
    prop_assert_eq!(
        resolve_tenant_context(&signature_invalid_token),
        Err(AuthError::InvalidSignature),
        "a signature-byte corruption crossed the boundary; seed={}; case={:?}",
        seed,
        case
    );

    let mut malformed_claims = valid_claims;
    malformed_claims
        .as_object_mut()
        .expect("claims are constructed as an object")
        .insert("tenant_mappings".to_owned(), json!({"not": "a list"}));
    let malformed_token = sign(&malformed_claims);
    prop_assert_eq!(
        resolve_tenant_context(&malformed_token),
        Err(AuthError::MalformedClaims),
        "malformed tenant mappings produced a context; seed={}; case={:?}",
        seed,
        case
    );

    Ok(())
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: PROPTEST_CASES,
        max_shrink_iters: 4096,
        rng_algorithm: RngAlgorithm::ChaCha,
        rng_seed: RngSeed::Fixed(PROPTEST_SEED),
        .. ProptestConfig::default()
    })]

    /// Generated JWT claims exercise mapped and unmapped requested tenants,
    /// duplicate active-tenant mappings with conflicting scopes and schemas,
    /// and authentication corruptions before tenant selection.
    ///
    /// **Validates: Requirements 6.2, 6.3, 6.4, 6.5, 12.15**
    #[test]
    fn bola_boundary_is_fail_closed(case in bola_cases()) {
        assert_boundary(&case)?;
    }
}
