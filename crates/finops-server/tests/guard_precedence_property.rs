//! Property **S4**: the guard chain's precedence is total and order-preserving.
//!
//! # What is under test, and why it is not the pure verdict function
//!
//! `finops_server::graphql::guards` states the precedence twice: once as the
//! pure [`chain_verdict`](finops_server::chain_verdict) and once as the composed
//! `TenantCtx.and(Scope::new(..))` that [`guard_chain`] builds. A property that
//! generated inputs, called `chain_verdict`, and compared the answer to
//! `chain_verdict` would prove nothing — and, worse, would still pass if the
//! *composition* inverted the operands, because `chain_verdict` is not what runs
//! at a field.
//!
//! So nothing here calls `chain_verdict`, `tenant_ctx_verdict`, or
//! `scope_verdict`. Instead:
//!
//! - the subject is a real `async_graphql` schema whose fields carry
//!   `#[graphql(guard = guard_chain(..))]`, executed by the real executor, so
//!   the thing observed is the `And` combinator's short-circuit at a field;
//! - the observation is the emitted `errors[].extensions.code` and message on
//!   the response — the bytes a client reads — not a `Result<(), Denial>`;
//! - the oracle is [`Expected::for_case`], the precedence table transcribed
//!   **from the requirement text** into this file as literal `"UNAUTHENTICATED"`
//!   and `"FORBIDDEN"` strings. It shares no code with the implementation, so an
//!   implementation change cannot move the expectation with it.
//!
//! The test schema is minimal and lives here on purpose: the production schema
//! is task 4.5. Its five query fields are named after the frozen operations and
//! draw their required scopes from [`required_scopes`] *by name*, so the scopes
//! a field demands come from the frozen table rather than from a second copy of
//! it — and a reordering of that table cannot silently pair a field with the
//! wrong scope.
//!
//! # The three obligations, and how each is observed
//!
//! * **The precedence table (Requirements 6.10, 6.11, 6.12, 6.14).** Every one
//!   of the eight combinations of (context present, `tenantId` matches, required
//!   scopes held) is executed for every frozen operation, and the emitted code
//!   *and message* are compared to the oracle. The tenant-mismatch case is the
//!   one that proves the ordering rather than merely the codes: both `FORBIDDEN`
//!   conditions hold, the two denials are indistinguishable by code, and the
//!   *message* must be the tenant one — which is only true if `TenantCtx` is
//!   evaluated first and short-circuits.
//! * **The resolver body does not run on denial (Requirement 6.12).** Each
//!   resolver increments a counter held in schema data. Every denial asserts the
//!   counter is unchanged; every grant asserts it advanced by exactly one. A
//!   guard that denied *after* resolving would satisfy the code assertions and
//!   fail this one.
//! * **An invalid bearer is HTTP 200 with an `UNAUTHENTICATED` body, never 401
//!   (Requirement 6.8).** Driven through a router carrying the **production**
//!   authentication layer (`inject_tenant_context`) with really-minted bad
//!   tokens. Only the terminal handler differs from production: `POST /graphql`
//!   is still task 4.1's `503` placeholder, so the executor this property needs
//!   does not exist yet — wiring the production one is task 4.5. The layer, the
//!   guards, and the schema execution are all the real ones.
//!
//! The bearer generator covers exactly Requirement 6.8's enumeration — absent,
//! malformed, expired, invalid — and deliberately omits the BOLA
//! `ContextViolation`, whose code Requirement 6.4 assigns separately.
//!
//! # Reproducibility
//!
//! Both properties run a fixed-seed ChaCha `TestRunner`, matching the pattern in
//! `finops-core`'s BOLA property and `finops-db`'s migration properties, so a
//! counterexample is reproducible from the seed printed with the failure.
//!
//! **Validates: Requirements 6.8, 6.10, 6.11, 6.12, 6.13, 6.14**

use std::{
    collections::BTreeSet,
    env,
    ffi::OsString,
    sync::{
        Arc, LazyLock, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicUsize, Ordering},
    },
};

use async_graphql::{
    Context, EmptyMutation, EmptySubscription, ID, Object, Request as GraphQLRequest, Schema,
    Variables,
};
use axum::{
    Json, Router,
    body::Body,
    extract::{Extension, State},
    http::{Request as HttpRequest, StatusCode, header},
    middleware,
    routing::post,
};
use finops_core::{JWT_ALGORITHM, JWT_SIGNING_SECRET_ENV, TenantContext};
use finops_server::{
    GRAPHQL_PATH, REQUIRED_SCOPES,
    auth::inject_tenant_context,
    graphql::guards::{
        CODE_KEY, MISSING_CONTEXT_MESSAGE, MISSING_SCOPE_MESSAGE, TENANT_MISMATCH_MESSAGE,
        guard_chain, required_scopes,
    },
};
use http_body_util::BodyExt;
use jsonwebtoken::{EncodingKey, Header, encode};
use proptest::{
    prelude::*,
    sample::subsequence,
    string::string_regex,
    test_runner::{Config, RngAlgorithm, RngSeed, TestRunner},
};
use serde_json::{Value, json};
use tower::ServiceExt;

const PRECEDENCE_CASES: u32 = 128;
const BEARER_CASES: u32 = 128;
/// "LEDGERS4" — one seed per property, so neither run perturbs the other.
const PRECEDENCE_SEED: u64 = 0x4c45_4447_4552_5334;
const BEARER_SEED: u64 = 0x4c45_4447_4552_5335;

const TEST_SECRET: &str = "guard-precedence-property-secret";
const WRONG_SECRET: &str = "guard-precedence-property-wrong-secret";
const FUTURE_EXP: u64 = 9_999_999_999;
const PAST_EXP: u64 = 1_000_000_000;

/// Scopes the generator may grant, beyond whatever an operation requires.
///
/// Includes every scope the frozen table names — so a case can hold the *wrong*
/// frozen scope — plus two the table never mentions, so holding an unrelated
/// scope is exercised as a non-substitute (Requirement 6.14).
const GRANTABLE_SCOPES: &[&str] = &[
    "ledger:read",
    "ledger:write",
    "invoice:approve",
    "reports:read",
    "admin:all",
];

/// One runtime for the whole binary: proptest bodies are synchronous, and
/// building a reactor per generated case would dominate the run.
static RUNTIME: LazyLock<tokio::runtime::Runtime> = LazyLock::new(|| {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a current-thread runtime builds")
});

/// Serializes the tests that read or write the signing secret.
static ENVIRONMENT_LOCK: Mutex<()> = Mutex::new(());

// ---------------------------------------------------------------------------
// The test-only schema: real guards, real executor, instrumented resolvers.
// ---------------------------------------------------------------------------

/// Counts resolver-body entries, so "the body did not run" is observable.
#[derive(Debug, Default)]
struct ResolverProbe(AtomicUsize);

impl ResolverProbe {
    fn entries(&self) -> usize {
        self.0.load(Ordering::SeqCst)
    }

    fn record(&self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

struct GuardedQuery;

/// Every field is guarded by the production chain, and every field's required
/// scopes are looked up in the frozen table **by the field's own name**.
///
/// `expect` rather than a fallback: a field here that the frozen table does not
/// list is a mistake in this test, and it must fail loudly instead of quietly
/// becoming an unguarded field that the property then declares compliant.
#[Object]
impl GuardedQuery {
    #[graphql(guard = guard_chain(
        required_scopes("getAccountBalances").expect("the frozen table lists getAccountBalances")
    ))]
    async fn get_account_balances(&self, ctx: &Context<'_>, tenant_id: ID) -> String {
        resolve(ctx, &tenant_id)
    }

    #[graphql(guard = guard_chain(
        required_scopes("getTransactionLedger").expect("the frozen table lists getTransactionLedger")
    ))]
    async fn get_transaction_ledger(&self, ctx: &Context<'_>, tenant_id: ID) -> String {
        resolve(ctx, &tenant_id)
    }

    #[graphql(guard = guard_chain(
        required_scopes("getPrivateDocumentUrl").expect("the frozen table lists getPrivateDocumentUrl")
    ))]
    async fn get_private_document_url(&self, ctx: &Context<'_>, tenant_id: ID) -> String {
        resolve(ctx, &tenant_id)
    }

    #[graphql(guard = guard_chain(
        required_scopes("bookManualJournalEntry").expect("the frozen table lists bookManualJournalEntry")
    ))]
    async fn book_manual_journal_entry(&self, ctx: &Context<'_>, tenant_id: ID) -> String {
        resolve(ctx, &tenant_id)
    }

    #[graphql(guard = guard_chain(
        required_scopes("overrideAiReconciliation").expect("the frozen table lists overrideAiReconciliation")
    ))]
    async fn override_ai_reconciliation(&self, ctx: &Context<'_>, tenant_id: ID) -> String {
        resolve(ctx, &tenant_id)
    }
}

/// The body every guarded field shares. Reaching it is the event under test.
fn resolve(ctx: &Context<'_>, tenant_id: &ID) -> String {
    ctx.data_unchecked::<Arc<ResolverProbe>>().record();
    format!("resolved:{}", tenant_id.as_str())
}

type GuardedSchema = Schema<GuardedQuery, EmptyMutation, EmptySubscription>;

fn schema(probe: Arc<ResolverProbe>) -> GuardedSchema {
    Schema::build(GuardedQuery, EmptyMutation, EmptySubscription)
        .data(probe)
        .finish()
}

/// Executes one guarded field, injecting the context the way the transport does.
fn execute(
    schema: &GuardedSchema,
    operation: &str,
    tenant_argument: &str,
    context: Option<TenantContext>,
) -> Value {
    // A query variable rather than an inline literal: the guard reads the
    // field's arguments, and `arguments()` must resolve the variable for the
    // comparison to see the same bytes the client sent.
    let query = format!("query Guarded($tenant: ID!) {{ {operation}(tenantId: $tenant) }}");
    let request = GraphQLRequest::new(query)
        .variables(Variables::from_json(json!({"tenant": tenant_argument})))
        .data(context);

    let response = RUNTIME.block_on(schema.execute(request));

    serde_json::to_value(&response).expect("a GraphQL response serializes")
}

// ---------------------------------------------------------------------------
// The oracle: the precedence table, transcribed from the requirement text.
// ---------------------------------------------------------------------------

/// What the requirements say a case must emit.
///
/// Four variants for three codes: the two `FORBIDDEN`s are separate here because
/// Requirement 6.11's *ordering* claim is precisely that one of them wins, and a
/// single `Forbidden` variant could not express which.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Expected {
    /// Requirement 6.10: no resolved context.
    Unauthenticated,
    /// Requirement 6.11: `tenantId` names another tenant.
    TenantForbidden,
    /// Requirement 6.12: a required scope is absent.
    ScopeForbidden,
    /// Requirement 6.14: every guard in the chain passed.
    Permitted,
}

impl Expected {
    /// The precedence table itself, written from Requirements 6.10 → 6.11 →
    /// 6.12 → 6.14 in that order and calling nothing from the implementation.
    fn for_case(context_present: bool, tenant_matches: bool, scopes_held: bool) -> Self {
        if !context_present {
            Self::Unauthenticated
        } else if !tenant_matches {
            Self::TenantForbidden
        } else if !scopes_held {
            Self::ScopeForbidden
        } else {
            Self::Permitted
        }
    }

    /// The `extensions.code` a client must read, as a literal string.
    fn code(self) -> Option<&'static str> {
        match self {
            Self::Unauthenticated => Some("UNAUTHENTICATED"),
            Self::TenantForbidden | Self::ScopeForbidden => Some("FORBIDDEN"),
            Self::Permitted => None,
        }
    }

    /// The message that distinguishes the two `FORBIDDEN`s from one another.
    ///
    /// These are the frozen wordings the guards module publishes; what this
    /// property asserts is *which* of them a case emits, which is the ordering
    /// claim, not the text.
    fn message(self) -> Option<&'static str> {
        match self {
            Self::Unauthenticated => Some(MISSING_CONTEXT_MESSAGE),
            Self::TenantForbidden => Some(TENANT_MISMATCH_MESSAGE),
            Self::ScopeForbidden => Some(MISSING_SCOPE_MESSAGE),
            Self::Permitted => None,
        }
    }
}

// ---------------------------------------------------------------------------
// Generators.
// ---------------------------------------------------------------------------

/// One generated world: a tenant, a spelling for the mismatching tenant, and a
/// set of incidentally granted scopes.
#[derive(Debug, Clone)]
struct PrecedenceCase {
    tenant_id: String,
    other_tenant_id: String,
    granted: BTreeSet<String>,
}

/// Tenant identifiers spanning the spellings the string comparison must keep
/// distinct: UUIDs in both cases, zero-padded numerals, and plain slugs.
fn tenant_ids() -> impl Strategy<Value = String> {
    prop_oneof![
        string_regex("[0-9a-f]{8}-0000-4000-8000-[0-9a-f]{12}")
            .expect("the lower-case UUID pattern compiles"),
        string_regex("[0-9A-F]{8}-0000-4000-8000-[0-9A-F]{12}")
            .expect("the upper-case UUID pattern compiles"),
        string_regex("0{0,3}[1-9][0-9]{0,3}").expect("the padded-numeral pattern compiles"),
        string_regex("tenant[-_][a-z0-9]{1,8}").expect("the slug pattern compiles"),
    ]
}

fn precedence_cases() -> impl Strategy<Value = PrecedenceCase> {
    (
        tenant_ids(),
        tenant_ids(),
        subsequence(GRANTABLE_SCOPES.to_vec(), 0..=GRANTABLE_SCOPES.len()),
    )
        .prop_map(|(tenant_id, other, granted)| PrecedenceCase {
            other_tenant_id: distinct_from(&tenant_id, &other),
            tenant_id,
            granted: granted.into_iter().map(str::to_owned).collect(),
        })
}

/// Guarantees the mismatching spelling really differs, so a "mismatch" case
/// cannot degenerate into a match and quietly expect the wrong code.
fn distinct_from(tenant_id: &str, candidate: &str) -> String {
    if candidate == tenant_id {
        format!("{candidate}-other")
    } else {
        candidate.to_owned()
    }
}

/// A bearer that cannot yield a context, paired with a name for the report.
#[derive(Debug, Clone)]
struct UnusableBearer {
    label: String,
    header: Option<String>,
}

/// A generated identity: a subject, its tenant, and the scopes it claims.
type Identity = (String, String, Vec<&'static str>);

/// Built by a function rather than held in a `let`, because proptest's regex
/// strategy is not `Clone` and each branch below needs its own.
fn identities() -> impl Strategy<Value = Identity> {
    (
        string_regex("user[-_][a-z0-9]{1,8}").expect("the user pattern compiles"),
        tenant_ids(),
        subsequence(GRANTABLE_SCOPES.to_vec(), 0..=GRANTABLE_SCOPES.len()),
    )
}

fn junk() -> impl Strategy<Value = String> {
    string_regex("[A-Za-z0-9._-]{1,48}").expect("the junk pattern compiles")
}

/// Covers exactly Requirement 6.8's enumeration: absent, malformed, expired,
/// and invalid. `ContextViolation` is excluded — Requirement 6.4 assigns its
/// code separately, so asserting `UNAUTHENTICATED` for it here would be
/// asserting something the requirements do not say.
fn unusable_bearers() -> impl Strategy<Value = UnusableBearer> {
    prop_oneof![
        // Absent: no credential offered at all.
        Just(UnusableBearer {
            label: "an absent header".to_owned(),
            header: None,
        }),
        // Malformed transport: not a JWT, an empty token, or a foreign scheme.
        junk().prop_map(|junk| UnusableBearer {
            label: format!("a non-JWT token {junk:?}"),
            header: Some(format!("Bearer {junk}")),
        }),
        string_regex(" {0,4}")
            .expect("the blank pattern compiles")
            .prop_map(|blank| UnusableBearer {
                label: "an empty token".to_owned(),
                header: Some(format!("Bearer{blank}")),
            }),
        (
            string_regex("(Basic|Token|DPoP|bearer2)").expect("the scheme pattern compiles"),
            junk(),
        )
            .prop_map(|(scheme, junk)| UnusableBearer {
                label: format!("the {scheme} scheme"),
                header: Some(format!("{scheme} {junk}")),
            }),
        // Invalid signature: correct shape, wrong secret.
        identities().prop_map(|(user, tenant, scopes)| UnusableBearer {
            label: "a token signed with another secret".to_owned(),
            header: Some(bearer(
                &claims(&user, &tenant, &scopes, FUTURE_EXP),
                WRONG_SECRET,
            )),
        }),
        // Expired: correct secret, `exp` in the past.
        identities().prop_map(|(user, tenant, scopes)| UnusableBearer {
            label: "an expired token".to_owned(),
            header: Some(bearer(
                &claims(&user, &tenant, &scopes, PAST_EXP),
                TEST_SECRET,
            )),
        }),
        // Malformed claims: correctly signed, unreadable mappings.
        identities().prop_map(|(user, tenant, _)| UnusableBearer {
            label: "malformed claims".to_owned(),
            header: Some(bearer(
                &json!({
                    "sub": user,
                    "active_tenant_context": tenant,
                    "tenant_mappings": {"not": "a list"},
                    "exp": FUTURE_EXP,
                }),
                TEST_SECRET,
            )),
        }),
    ]
}

fn claims(user_id: &str, tenant_id: &str, scopes: &[&str], exp: u64) -> Value {
    json!({
        "sub": user_id,
        "active_tenant_context": tenant_id,
        "tenant_mappings": [{
            "tenant_id": tenant_id,
            "schema_name": "tenant_generated",
            "scopes": scopes,
        }],
        "exp": exp,
    })
}

fn bearer(claims: &Value, secret: &str) -> String {
    let token = encode(
        &Header::new(JWT_ALGORITHM),
        claims,
        &EncodingKey::from_secret(secret.as_bytes()),
    )
    .expect("generated claims encode");

    format!("Bearer {token}")
}

// ---------------------------------------------------------------------------
// The router half: the production authentication layer, this file's executor.
// ---------------------------------------------------------------------------

/// A router carrying the **production** authentication layer on `POST /graphql`.
///
/// The terminal handler is this file's schema rather than the production
/// executor because `build_router` still answers `503` there (task 4.1's
/// placeholder); installing the real executor is task 4.5. Everything the
/// property observes — the layer, the injected extension, the guard chain, the
/// `200`, the error body — is production code.
fn guarded_router(probe: Arc<ResolverProbe>) -> Router {
    Router::new()
        .route(
            GRAPHQL_PATH,
            post(execute_graphql).route_layer(middleware::from_fn(inject_tenant_context)),
        )
        .with_state(schema(probe))
}

/// Hands the request's resolved context to the executor as schema data, exactly
/// as the guards read it.
async fn execute_graphql(
    State(schema): State<GuardedSchema>,
    Extension(context): Extension<Option<TenantContext>>,
    Json(request): Json<GraphQLRequest>,
) -> Json<async_graphql::Response> {
    Json(schema.execute(request.data(context)).await)
}

fn graphql_http_request(bearer: Option<&str>, tenant_id: &str) -> HttpRequest<Body> {
    let body = json!({
        "query": "query Guarded($tenant: ID!) { getAccountBalances(tenantId: $tenant) }",
        "variables": {"tenant": tenant_id},
    });

    let mut builder = HttpRequest::builder()
        .method("POST")
        .uri(GRAPHQL_PATH)
        .header(header::CONTENT_TYPE, "application/json");
    if let Some(bearer) = bearer {
        builder = builder.header(header::AUTHORIZATION, bearer);
    }

    builder
        .body(Body::from(body.to_string()))
        .expect("the request builds")
}

fn exchange(router: Router, request: HttpRequest<Body>) -> (StatusCode, Value) {
    RUNTIME.block_on(async move {
        let response = router
            .oneshot(request)
            .await
            .expect("the router is infallible");
        let status = response.status();
        let bytes = response
            .into_body()
            .collect()
            .await
            .expect("the body is readable")
            .to_bytes();

        (
            status,
            serde_json::from_slice(&bytes).expect("the body is JSON"),
        )
    })
}

/// Holds the signing secret at a known value for the life of the guard.
struct SecretEnvironment<'a> {
    _guard: MutexGuard<'a, ()>,
    previous: Option<OsString>,
}

impl SecretEnvironment<'_> {
    fn configured() -> Self {
        let guard = ENVIRONMENT_LOCK
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let previous = env::var_os(JWT_SIGNING_SECRET_ENV);
        // SAFETY: every mutation of this variable in this binary is serialized
        // by ENVIRONMENT_LOCK and restored when the guard drops.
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

// ---------------------------------------------------------------------------
// Assertions.
// ---------------------------------------------------------------------------

/// Reads the single error's code and message off a GraphQL response.
fn denial(response: &Value) -> Option<(String, String)> {
    let errors = response.get("errors")?.as_array()?;
    let first = errors.first()?;

    Some((
        first["extensions"][CODE_KEY].as_str()?.to_owned(),
        first["message"].as_str()?.to_owned(),
    ))
}

/// Asserts one execution against the oracle: the code, the message that
/// distinguishes the two `FORBIDDEN`s, the nulled data, and — the part no code
/// assertion can cover — whether the resolver body ran.
fn assert_case(
    response: &Value,
    expected: Expected,
    probe_before: usize,
    probe_after: usize,
    context: &str,
) -> Result<(), TestCaseError> {
    match expected.code() {
        Some(code) => {
            let (emitted_code, emitted_message) = denial(response).ok_or_else(|| {
                TestCaseError::fail(format!(
                    "{context}: expected a denial carrying {code}, got {response}"
                ))
            })?;

            prop_assert_eq!(
                &emitted_code,
                code,
                "{}: emitted the wrong code; response={}",
                context,
                response
            );
            prop_assert_eq!(
                &emitted_message,
                expected.message().expect("a denial carries a message"),
                "{}: the precedence picked the wrong guard; response={}",
                context,
                response
            );
            prop_assert!(
                response["data"].is_null(),
                "{context}: a denied field returned data; response={response}"
            );
            prop_assert_eq!(
                probe_after,
                probe_before,
                "{}: the resolver body ran on a denial; response={}",
                context,
                response
            );
        }
        None => {
            prop_assert!(
                response.get("errors").is_none(),
                "{context}: a permitted field emitted errors; response={response}"
            );
            prop_assert_eq!(
                probe_after,
                probe_before + 1,
                "{}: a permitted field did not resolve exactly once; response={}",
                context,
                response
            );
        }
    }

    Ok(())
}

/// Drives every frozen operation through all eight combinations of the table.
fn assert_precedence(case: &PrecedenceCase, seed: &str) -> Result<(), TestCaseError> {
    let probe = Arc::new(ResolverProbe::default());
    let schema = schema(Arc::clone(&probe));

    for (operation, required) in REQUIRED_SCOPES {
        for context_present in [false, true] {
            for tenant_matches in [false, true] {
                for scopes_held in [false, true] {
                    // The generated grant set decides which *incidental* scopes
                    // are held; the required ones are then added or removed, so
                    // "holds" is realized without discarding the randomness —
                    // and the `false` arm exercises Requirement 6.13's other
                    // direction: dropping exactly the listed scope denies.
                    let mut scopes = case.granted.clone();
                    for scope in *required {
                        if scopes_held {
                            scopes.insert((*scope).to_owned());
                        } else {
                            scopes.remove(*scope);
                        }
                    }

                    let context = TenantContext {
                        user_id: "user-generated".to_owned(),
                        tenant_id: case.tenant_id.clone(),
                        schema_name: "tenant_generated".to_owned(),
                        scopes: scopes.into_iter().collect(),
                    };
                    let argument = if tenant_matches {
                        case.tenant_id.as_str()
                    } else {
                        case.other_tenant_id.as_str()
                    };

                    let before = probe.entries();
                    let response = execute(
                        &schema,
                        operation,
                        argument,
                        context_present.then_some(context),
                    );
                    let after = probe.entries();

                    assert_case(
                        &response,
                        Expected::for_case(context_present, tenant_matches, scopes_held),
                        before,
                        after,
                        &format!(
                            "seed={seed}; operation={operation}; required={required:?}; \
                             present={context_present}; matches={tenant_matches}; \
                             holds={scopes_held}; tenant={:?}; argument={argument:?}",
                            case.tenant_id
                        ),
                    )?;
                }
            }
        }
    }

    Ok(())
}

// ---------------------------------------------------------------------------
// The properties.
// ---------------------------------------------------------------------------

proptest! {
    #![proptest_config(Config {
        cases: PRECEDENCE_CASES,
        max_shrink_iters: 4096,
        rng_algorithm: RngAlgorithm::ChaCha,
        rng_seed: RngSeed::Fixed(PRECEDENCE_SEED),
        .. Config::default()
    })]

    /// Feature: unified-rust-backend, Property S4: guard precedence is total and
    /// order-preserving.
    ///
    /// Every frozen operation, every combination of (context present, `tenantId`
    /// matches, required scopes held), executed through the composed guard chain
    /// on a real schema and compared to the precedence table transcribed from
    /// the requirements.
    ///
    /// **Validates: Requirements 6.8, 6.10, 6.11, 6.12, 6.13, 6.14**
    #[test]
    fn the_composed_chain_emits_the_code_the_precedence_table_prescribes(
        case in precedence_cases(),
    ) {
        assert_precedence(&case, &format!("0x{PRECEDENCE_SEED:016x}"))?;
    }
}

/// The `Requirement 6.13` sweep the property leans on, stated once and directly:
/// the table has five entries and the test schema guards a field for each, so
/// "for all frozen entries" above really is all of them.
#[test]
fn the_test_schema_guards_every_frozen_operation() {
    let sdl = schema(Arc::new(ResolverProbe::default())).sdl();

    for (operation, _) in REQUIRED_SCOPES {
        assert!(
            sdl.contains(&format!("{operation}(")),
            "the property's schema declares no {operation} field; \
             the precedence sweep would silently skip it. SDL:\n{sdl}"
        );
    }
}

/// Requirement 6.8, driven through the production authentication layer.
///
/// Written as a `TestRunner` rather than a `proptest!` block because the signing
/// secret lives in the process environment: the guard that pins it must be held
/// across the whole run, and a `proptest!` body would have to re-acquire it per
/// case.
///
/// **Validates: Requirements 6.8, 6.10**
#[test]
fn no_unusable_bearer_ever_yields_401_and_all_yield_an_unauthenticated_body() {
    let _environment = SecretEnvironment::configured();
    let seed = format!("0x{BEARER_SEED:016x}");

    let mut runner = TestRunner::new(Config {
        cases: BEARER_CASES,
        max_shrink_iters: 4096,
        rng_algorithm: RngAlgorithm::ChaCha,
        rng_seed: RngSeed::Fixed(BEARER_SEED),
        ..Config::default()
    });

    runner
        .run(
            &(unusable_bearers(), tenant_ids()),
            |(bearer, tenant_id)| {
                let probe = Arc::new(ResolverProbe::default());
                let (status, body) = exchange(
                    guarded_router(Arc::clone(&probe)),
                    graphql_http_request(bearer.header.as_deref(), &tenant_id),
                );

                let context = format!(
                    "seed={seed}; bearer={}; header={:?}",
                    bearer.label, bearer.header
                );

                prop_assert_ne!(
                    status,
                    StatusCode::UNAUTHORIZED,
                    "{}: the denial must be a body, never a 401; body={}",
                    context,
                    body
                );
                prop_assert_eq!(
                    status,
                    StatusCode::OK,
                    "{}: an unusable bearer must still be answered 200; body={}",
                    context,
                    body
                );

                let (code, message) = denial(&body).ok_or_else(|| {
                    TestCaseError::fail(format!("{context}: no GraphQL error in {body}"))
                })?;
                prop_assert_eq!(&code, "UNAUTHENTICATED", "{}: body={}", context, body);
                prop_assert_eq!(&message, MISSING_CONTEXT_MESSAGE, "{}", context);
                prop_assert!(body["data"].is_null(), "{context}: body={body}");
                prop_assert_eq!(
                    probe.entries(),
                    0,
                    "{}: the resolver body ran for an unauthenticated request",
                    context
                );

                Ok(())
            },
        )
        .expect("every unusable bearer must be answered 200 with an UNAUTHENTICATED body");
}

/// The other side of the router half: a *usable* bearer travels the same path
/// and reaches the resolver, so the `200` above is not a blanket refusal that
/// would pass no matter what the guards did.
#[test]
fn a_usable_bearer_reaches_the_resolver_through_the_same_layer() {
    let _environment = SecretEnvironment::configured();
    let tenant_id = "tenant-a";
    let probe = Arc::new(ResolverProbe::default());
    let header = bearer(
        &claims("user-1", tenant_id, &["ledger:read"], FUTURE_EXP),
        TEST_SECRET,
    );

    let (status, body) = exchange(
        guarded_router(Arc::clone(&probe)),
        graphql_http_request(Some(&header), tenant_id),
    );

    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body.get("errors").is_none(), "{body}");
    assert_eq!(body["data"]["getAccountBalances"], "resolved:tenant-a");
    assert_eq!(probe.entries(), 1);
}
