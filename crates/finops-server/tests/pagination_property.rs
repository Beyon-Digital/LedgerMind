//! Property **S11**: a ledger page is the slice of the totally ordered rows, and
//! a negative pagination argument reads nothing at all.
//!
//! # What is under test
//!
//! The subject is the real `getTransactionLedger` field of the real schema,
//! executed by the real executor against a real PostgreSQL: `build_schema` over
//! an [`AppState`] whose registry was opened by [`build_registry`] from
//! configuration, pointed at a container-backed server whose tenant schema was
//! provisioned by [`bootstrap`]. Nothing here calls `validate_pagination`,
//! `list_projected_ledger_entries_page`, or any other implementation helper: a
//! property that re-derived the expected page from the code that produces it
//! would pass however the ordering was written.
//!
//! Both halves are therefore observed on the client-visible response — the
//! `totalCount`, `entries`, `errors[].message`, and `errors[].extensions.code`
//! bytes — and the oracle is computed in this file from the generated rows with
//! its own comparator and its own money formatter.
//!
//! # The two halves, and how each is observed
//!
//! * **The page is the slice (Requirement 6.19).** Each generated row set is
//!   committed into the tenant's `projected_ledger_entries`, the field is
//!   executed with the generated non-negative `(limit, offset)`, and the returned
//!   entries are compared to `sorted_by(posted_at, id)[offset .. offset+limit]`
//!   computed here, with `totalCount` compared to the *full* row count.
//!
//!   Generation forces `posted_at` **ties**: instants are drawn from only three
//!   values, so any case with four or more rows has at least two rows posting at
//!   the same instant. That is exactly the condition the `(posted_at, id)` total
//!   order exists to handle — under `LIMIT`/`OFFSET` a tie lets PostgreSQL return
//!   a row on two adjacent pages or on neither — and a generator that never tied
//!   would leave the tiebreaker untested. The run asserts afterwards that tied
//!   cases actually occurred, so the coverage is a checked fact rather than a
//!   hope about the seed.
//!
//!   Offsets at the end, one past the end, and far past the end (`500` and
//!   `i32::MAX - 47`) are generated explicitly: those cases must return empty
//!   `entries` with an **unchanged** `totalCount`.
//!
//! * **A negative argument issues zero statements (Requirement 6.17).** This is
//!   *observed*, not inferred. The registry connects as its own PostgreSQL role,
//!   and the superuser observer reads `pg_stat_statements`, summing `calls` for
//!   that role only. Around each negative-argument execution the sum must be
//!   **exactly unchanged**, and the database is fully present and answering while
//!   that holds: the same case has just read a real page over the same warm
//!   pools. The counter's own non-vacuity is asserted in every case too — the
//!   valid read must *increase* it — so a zero delta cannot come from a counter
//!   that observes nothing. A registry-less process would prove far less here,
//!   because nothing in one could issue a statement anyway.
//!
//! # Shape of the run
//!
//! One container and one provisioned tenant serve every case. Generation is a
//! fixed-seed ChaCha `TestRunner`, matching the container-backed properties in
//! `finops-db`, so a counterexample is reproducible from the seed printed with
//! the failure. The container is dropped from inside the Tokio runtime, because
//! the testcontainers teardown is asynchronous and panics outside a reactor.
//!
//! When neither `FINOPS_SERVER_S11_TEST_URL` nor a usable testcontainers runtime
//! is available the property reports the skip and returns, as the crate's other
//! database-backed properties do.
//!
//! **Validates: Requirements 6.17, 6.19**

use std::{
    env,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

use async_graphql::Request as GraphQLRequest;
use chrono::{DateTime, SecondsFormat};
use finops_core::TenantContext;
use finops_db::{Registry, build_registry, provisioning::bootstrap};
use finops_ledger::InProcessLedger;
use finops_server::{AppState, FinopsSchema, RealtimeHub, build_schema, vault::StubStore};
use proptest::{
    prelude::*,
    string::string_regex,
    test_runner::{Config, RngAlgorithm, RngSeed, TestRunner},
};
use serde_json::{Value, json};
use sqlx::{PgPool, Row, postgres::PgPoolOptions};
use testcontainers::{
    ContainerAsync, GenericImage, ImageExt,
    core::{IntoContainerPort, WaitFor},
    runners::AsyncRunner,
};
use tokio::runtime::Runtime;
use uuid::Uuid;

/// An externally supplied superuser PostgreSQL URL, used instead of a container.
const TEST_DATABASE_URL_ENV: &str = "FINOPS_SERVER_S11_TEST_URL";
const POSTGRES_PORT: u16 = 5432;

/// Requirement 12.13 floor; comfortably above the mandated hundred.
const PROPERTY_CASES: u32 = 128;
/// "LEDGS11A" — a distinct fixed seed, so no other property perturbs this run.
const PAGINATION_SEED: u64 = 0x4c45_4447_5331_3141;

/// The tenant schema the seed tenant is provisioned into.
const TENANT_SCHEMA: &str = "tenant_s11_pagination";

/// The role the *registry* connects as.
///
/// A separate role is what makes the statement observation attributable: the
/// observer connects as `postgres`, so its own `pg_stat_statements` reads and the
/// seeding `INSERT`/`DELETE` are excluded from the sum by construction rather
/// than by subtracting an estimate.
const APP_ROLE: &str = "s11_resolver_app";
const APP_PASSWORD: &str = "s11_resolver_app_password";

/// The three frozen codes are transcribed rather than imported: the oracle must
/// not move when the implementation's constant does.
const BAD_USER_INPUT: &str = "BAD_USER_INPUT";

/// 2026-01-01T00:00:00Z, the instant the generated `posted_at` values sit on.
const BASE_EPOCH_SECONDS: i64 = 1_767_225_600;
/// The number of distinct instants generated rows may post at.
///
/// Three, so any case with four or more rows *must* contain a `posted_at` tie.
const DISTINCT_INSTANTS: u8 = 3;
/// The row count above which a tie is guaranteed by the pigeonhole principle.
const GUARANTEED_TIE_ROWS: usize = DISTINCT_INSTANTS as usize + 1;

/// The account every generated entry references, satisfying the row's foreign
/// key without making the account part of the generated space.
const ACCOUNT_ID: Uuid = Uuid::from_u128(0x5311_0000_0000_0000_0000_0000_0000_00a1);
/// The provenance columns, fixed for the same reason.
const SOURCE_EVENT_ID: Uuid = Uuid::from_u128(0x5311_0000_0000_0000_0000_0000_0000_00e1);
const JOURNAL_ENTRY_ID: Uuid = Uuid::from_u128(0x5311_0000_0000_0000_0000_0000_0000_00f1);

// ---------------------------------------------------------------------------
// Container harness
// ---------------------------------------------------------------------------

struct PostgresHarness {
    host: String,
    port: u16,
    _container: Option<ContainerAsync<GenericImage>>,
}

impl PostgresHarness {
    async fn start() -> Result<Self, String> {
        if let Ok(url) = env::var(TEST_DATABASE_URL_ENV)
            && !url.trim().is_empty()
        {
            let parsed = url::Url::parse(&url)
                .map_err(|error| format!("{TEST_DATABASE_URL_ENV} does not parse: {error}"))?;
            return Ok(Self {
                host: parsed.host_str().unwrap_or("localhost").to_owned(),
                port: parsed.port().unwrap_or(POSTGRES_PORT),
                _container: None,
            });
        }

        // `pg_stat_statements` is preloaded here rather than assumed: it is the
        // instrument the negative half is observed with, and an instrument that
        // silently was not loaded would make a zero delta meaningless.
        let container = GenericImage::new("postgres", "16-alpine")
            .with_exposed_port(POSTGRES_PORT.tcp())
            .with_wait_for(WaitFor::message_on_stderr(
                "database system is ready to accept connections",
            ))
            .with_env_var("POSTGRES_USER", "postgres")
            .with_env_var("POSTGRES_PASSWORD", "postgres")
            .with_env_var("POSTGRES_DB", "postgres")
            .with_cmd([
                "postgres",
                "-c",
                "shared_preload_libraries=pg_stat_statements",
                "-c",
                "pg_stat_statements.track=all",
                "-c",
                "pg_stat_statements.track_utility=on",
            ])
            .start()
            .await
            .map_err(|error| format!("testcontainers could not start PostgreSQL: {error}"))?;
        let host = container
            .get_host()
            .await
            .map_err(|error| format!("could not resolve PostgreSQL container host: {error}"))?
            .to_string();
        let port = container
            .get_host_port_ipv4(POSTGRES_PORT)
            .await
            .map_err(|error| format!("could not resolve PostgreSQL container port: {error}"))?;

        Ok(Self {
            host,
            port,
            _container: Some(container),
        })
    }

    /// The superuser URL the observer reads `pg_stat_statements` through.
    fn observer_url(&self) -> String {
        format!(
            "postgresql://postgres:postgres@{}:{}/postgres",
            self.host, self.port
        )
    }

    /// Point both configured targets at this instance **as [`APP_ROLE`]**, which
    /// is what [`build_registry`] reads. The registry is only constructible from
    /// configuration, so exercising that path is the point rather than a detour.
    fn export_settings(&self) {
        let port = self.port.to_string();
        for prefix in ["GLOBAL_CATALOG", "TENANT_POOL"] {
            for (suffix, value) in [
                ("HOST", self.host.as_str()),
                ("PORT", port.as_str()),
                ("DB", "postgres"),
                ("USER", APP_ROLE),
                ("PASSWORD", APP_PASSWORD),
            ] {
                // SAFETY: this test binary runs one test, so no other thread of
                // this process observes the environment while it is mutated.
                unsafe { env::set_var(format!("{prefix}_{suffix}"), value) };
            }
        }
    }

    /// Drops the harness from inside `runtime`: the testcontainers teardown runs
    /// asynchronously in `Drop` and panics with "there is no reactor running"
    /// when the value is dropped outside a live Tokio runtime context.
    fn shutdown(self, runtime: &Runtime) {
        runtime.block_on(async move {
            drop(self);
        });
    }
}

fn property_runtime() -> Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("the property runtime should build")
}

fn property_runner(seed: u64) -> TestRunner {
    TestRunner::new(Config {
        cases: PROPERTY_CASES,
        max_shrink_iters: 2_048,
        rng_algorithm: RngAlgorithm::ChaCha,
        rng_seed: RngSeed::Fixed(seed),
        failure_persistence: Some(Box::new(
            proptest::test_runner::FileFailurePersistence::SourceParallel("proptest-regressions"),
        )),
        ..Config::default()
    })
}

// ---------------------------------------------------------------------------
// The fixture: one container, one registry, one provisioned tenant
// ---------------------------------------------------------------------------

struct Fixture {
    /// The superuser observer. Never used by the resolver.
    observer: PgPool,
    registry: Arc<Registry>,
    schema: FinopsSchema,
    tenant: TenantContext,
}

impl Fixture {
    async fn prepare(harness: &PostgresHarness) -> Self {
        let observer = PgPoolOptions::new()
            .max_connections(2)
            .connect(&harness.observer_url())
            .await
            .expect("the observer pool should connect");

        execute(
            &observer,
            "CREATE EXTENSION IF NOT EXISTS pg_stat_statements",
        )
        .await;
        execute(
            &observer,
            &format!(
                "DO $$ BEGIN IF NOT EXISTS (SELECT 1 FROM pg_roles WHERE rolname = '{APP_ROLE}') \
                 THEN CREATE ROLE {APP_ROLE} LOGIN SUPERUSER PASSWORD '{APP_PASSWORD}'; \
                 END IF; END $$"
            ),
        )
        .await;

        harness.export_settings();
        let registry = Arc::new(
            build_registry()
                .await
                .expect("the configured registry should open"),
        );

        let bootstrapped = bootstrap(&registry, TENANT_SCHEMA).await;
        assert!(
            bootstrapped.success,
            "the seed tenant should provision: {bootstrapped:?}"
        );
        let tenant_id = bootstrapped
            .tenant_id
            .expect("a successful bootstrap names its tenant");

        // The one account the generated entries hang off, so their foreign key
        // is satisfied without the account joining the generated space.
        execute(
            &observer,
            &format!(
                "INSERT INTO {TENANT_SCHEMA}.chart_of_accounts \
                 (id, account_number, account_name, account_type, current_balance, is_active) \
                 VALUES ('{ACCOUNT_ID}'::uuid, 'S11-1000', 'Pagination Account', 'ASSET', \
                 0, true) ON CONFLICT (id) DO NOTHING"
            ),
        )
        .await;

        let state = AppState::new(
            Arc::new(InProcessLedger::new()),
            Arc::new(RealtimeHub::new()),
            Arc::new(StubStore::new()),
        )
        .with_registry(Some(Arc::clone(&registry)));

        Self {
            observer,
            registry,
            schema: build_schema(state),
            tenant: TenantContext {
                user_id: "s11-user".to_owned(),
                tenant_id: tenant_id.to_string(),
                // Deliberately not the real schema: nothing may route on it.
                schema_name: "s11_context_must_never_route".to_owned(),
                scopes: vec!["ledger:read".to_owned()],
            },
        }
    }

    async fn shutdown(&self) {
        self.observer.close().await;
        self.registry.close_all().await;
    }

    /// Executes `getTransactionLedger` exactly as a client would.
    async fn get_transaction_ledger(&self, limit: i64, offset: i64) -> async_graphql::Response {
        let query = format!(
            "{{ getTransactionLedger(tenantId: \"{}\", limit: {limit}, offset: {offset}) \
             {{ totalCount entries {{ id postedAt description debits credits }} }} }}",
            self.tenant.tenant_id
        );

        self.schema
            .execute(GraphQLRequest::new(query).data(Some(self.tenant.clone())))
            .await
    }

    /// The number of statements PostgreSQL has recorded for [`APP_ROLE`].
    ///
    /// Read from `pg_stat_statements` by the superuser observer, filtered to the
    /// registry's own role, so what is counted is what the resolver's connections
    /// actually issued.
    async fn app_statements(&self) -> i64 {
        sqlx::query(
            "SELECT COALESCE(SUM(calls), 0)::bigint AS calls FROM pg_stat_statements \
             WHERE userid = (SELECT oid FROM pg_roles WHERE rolname = $1)",
        )
        .bind(APP_ROLE)
        .fetch_one(&self.observer)
        .await
        .expect("pg_stat_statements should be readable")
        .get::<i64, _>("calls")
    }
}

async fn execute(pool: &PgPool, sql: &str) {
    sqlx::query(sql)
        .execute(pool)
        .await
        .unwrap_or_else(|error| panic!("setup SQL failed: {error}; sql={sql}"));
}

// ---------------------------------------------------------------------------
// Generation
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
struct GeneratedRow {
    /// A distinct row identifier; the `(posted_at, id)` tiebreaker orders on it.
    id: Uuid,
    /// Which of the [`DISTINCT_INSTANTS`] instants this row posts at.
    instant: u8,
    /// `debit_amount` as a scale-4 numerator, so the expected rendering is
    /// computed here by integer arithmetic rather than by the code under test.
    debit: i64,
    credit: i64,
    description: Option<String>,
}

impl GeneratedRow {
    fn posted_at(&self) -> String {
        DateTime::from_timestamp(BASE_EPOCH_SECONDS + i64::from(self.instant), 0)
            .expect("the generated instant is in range")
            .to_rfc3339_opts(SecondsFormat::Secs, false)
    }

    /// The entry this row must appear as, per the frozen field names.
    fn expected_entry(&self) -> Value {
        json!({
            "id": self.id.to_string(),
            "postedAt": self.posted_at(),
            "description": self.description.clone().unwrap_or_default(),
            "debits": money(self.debit),
            "credits": money(self.credit),
        })
    }
}

/// Renders a scale-4 numerator the way an exact decimal must cross the boundary.
///
/// Independent of `Monetary`: integer division and a zero-padded remainder, so
/// the expectation is not the implementation's own answer.
fn money(numerator: i64) -> String {
    let sign = if numerator < 0 { "-" } else { "" };
    let magnitude = numerator.unsigned_abs();

    format!("{sign}{}.{:04}", magnitude / 10_000, magnitude % 10_000)
}

#[derive(Clone, Debug)]
struct Case {
    rows: Vec<GeneratedRow>,
    limit: i64,
    offset: i64,
    negative_limit: i64,
    negative_offset: i64,
}

impl Case {
    /// The rows in the total order the requirement names, computed here.
    fn totally_ordered(&self) -> Vec<GeneratedRow> {
        let mut ordered = self.rows.clone();
        ordered.sort_by(|left, right| {
            (left.instant, left.id.as_bytes()).cmp(&(right.instant, right.id.as_bytes()))
        });
        ordered
    }

    /// The slice the page must equal.
    fn expected_page(&self) -> Vec<Value> {
        self.totally_ordered()
            .iter()
            .skip(usize::try_from(self.offset).expect("a generated offset fits a usize"))
            .take(usize::try_from(self.limit).expect("a generated limit fits a usize"))
            .map(GeneratedRow::expected_entry)
            .collect()
    }

    fn has_posted_at_tie(&self) -> bool {
        let ordered = self.totally_ordered();
        ordered
            .windows(2)
            .any(|pair| pair[0].instant == pair[1].instant)
    }
}

fn descriptions() -> impl Strategy<Value = Option<String>> {
    prop_oneof![
        1 => Just(None),
        4 => string_regex("[A-Za-z0-9 ]{0,16}").expect("description regex").prop_map(Some),
    ]
}

/// Non-negative pagination arguments, weighted so the boundaries are reached.
///
/// The small range covers offsets inside, at, and just past the end of every
/// generated row set; the two constants reach far past it, where `totalCount`
/// must stay accurate and `entries` must be empty.
fn pagination_arguments() -> impl Strategy<Value = (i64, i64)> {
    let limits = prop_oneof![
        8 => 0_i64..=14,
        1 => Just(1_000_i64),
        1 => Just(i64::from(i32::MAX)),
    ];
    let offsets = prop_oneof![
        8 => 0_i64..=14,
        1 => Just(500_i64),
        1 => Just(i64::from(i32::MAX) - 47),
    ];

    (limits, offsets)
}

fn cases() -> impl Strategy<Value = Case> {
    let rows = prop::collection::vec(
        (
            0_u32..40,
            0_u8..DISTINCT_INSTANTS,
            -1_000_000_000_i64..=1_000_000_000,
            -1_000_000_000_i64..=1_000_000_000,
            descriptions(),
        ),
        0..=10,
    );

    (
        rows,
        pagination_arguments(),
        i64::from(i32::MIN)..=-1,
        i64::from(i32::MIN)..=-1,
    )
        .prop_map(|(rows, (limit, offset), negative_limit, negative_offset)| {
            let mut seen = Vec::new();
            let rows = rows
                .into_iter()
                .filter(|(seed, ..)| {
                    // Distinct identifiers, so the total order is total.
                    let fresh = !seen.contains(seed);
                    if fresh {
                        seen.push(*seed);
                    }
                    fresh
                })
                .map(|(seed, instant, debit, credit, description)| GeneratedRow {
                    id: Uuid::from_u128(
                        0x5311_0000_0000_4000_8000_0000_0000_0000 + u128::from(seed),
                    ),
                    instant,
                    debit,
                    credit,
                    description,
                })
                .collect();

            Case {
                rows,
                limit,
                offset,
                negative_limit,
                negative_offset,
            }
        })
}

// ---------------------------------------------------------------------------
// One case
// ---------------------------------------------------------------------------

/// Replaces the tenant's ledger rows with `rows`, committed so the resolver's
/// own transaction can see them.
async fn seed_rows(fixture: &Fixture, rows: &[GeneratedRow]) -> Result<(), TestCaseError> {
    sqlx::query(&format!(
        "DELETE FROM {TENANT_SCHEMA}.projected_ledger_entries"
    ))
    .execute(&fixture.observer)
    .await
    .map_err(|error| TestCaseError::fail(format!("clearing the ledger failed: {error}")))?;

    if rows.is_empty() {
        return Ok(());
    }

    let tuples: Vec<String> = (0..rows.len())
        .map(|index| {
            let base = index * 5;
            format!(
                "(${}::uuid, '{SOURCE_EVENT_ID}'::uuid, '{JOURNAL_ENTRY_ID}'::uuid, \
                 '{ACCOUNT_ID}'::uuid, ${}::numeric, ${}::numeric, ${}::text, ${}::timestamptz)",
                base + 1,
                base + 2,
                base + 3,
                base + 4,
                base + 5
            )
        })
        .collect();
    let statement = format!(
        "INSERT INTO {TENANT_SCHEMA}.projected_ledger_entries \
         (id, source_event_id, journal_entry_id, account_id, debit_amount, credit_amount, \
         description, posted_at) VALUES {}",
        tuples.join(", ")
    );

    let mut query = sqlx::query(&statement);
    for row in rows {
        query = query
            .bind(row.id.to_string())
            .bind(money(row.debit))
            .bind(money(row.credit))
            .bind(row.description.clone())
            .bind(row.posted_at());
    }
    query
        .execute(&fixture.observer)
        .await
        .map_err(|error| TestCaseError::fail(format!("seeding the ledger failed: {error}")))?;

    Ok(())
}

/// The `data` of a response that must have succeeded.
fn data_of(response: &async_graphql::Response) -> Result<Value, TestCaseError> {
    if !response.errors.is_empty() {
        return Err(TestCaseError::fail(format!(
            "the page read must succeed, got errors: {:?}",
            response.errors
        )));
    }

    response
        .data
        .clone()
        .into_json()
        .map_err(|error| TestCaseError::fail(format!("the response should be JSON: {error}")))
}

/// The `(message, code)` of a response that must have failed.
fn first_error(
    response: &async_graphql::Response,
) -> Result<(String, Option<String>), TestCaseError> {
    let error = response.errors.first().ok_or_else(|| {
        TestCaseError::fail(format!(
            "a negative argument must be rejected, got data: {:?}",
            response.data
        ))
    })?;
    let code = error
        .extensions
        .as_ref()
        .and_then(|extensions| extensions.get("code"))
        .and_then(|value| match value {
            async_graphql::Value::String(code) => Some(code.clone()),
            _ => None,
        });

    Ok((error.message.clone(), code))
}

async fn run_case(
    fixture: &Fixture,
    case: &Case,
    tie_cases: &AtomicUsize,
) -> Result<(), TestCaseError> {
    seed_rows(fixture, &case.rows).await?;

    // The tie coverage the `(posted_at, id)` order exists for, made explicit.
    if case.rows.len() >= GUARANTEED_TIE_ROWS {
        prop_assert!(
            case.has_posted_at_tie(),
            "{} rows drawn from {} instants must tie on posted_at",
            case.rows.len(),
            DISTINCT_INSTANTS
        );
    }
    if case.has_posted_at_tie() {
        tie_cases.fetch_add(1, Ordering::Relaxed);
    }

    // ---- Half one: the page is the slice of the totally ordered rows -------
    let before_valid = fixture.app_statements().await;
    let response = fixture
        .get_transaction_ledger(case.limit, case.offset)
        .await;
    let after_valid = fixture.app_statements().await;
    let page = data_of(&response)?;
    let ledger = &page["getTransactionLedger"];

    prop_assert_eq!(
        ledger["totalCount"].as_i64(),
        Some(i64::try_from(case.rows.len()).expect("a generated row count fits an i64")),
        "totalCount must count every visible row, not the page; limit={}, offset={}",
        case.limit,
        case.offset
    );
    let expected_page = case.expected_page();
    prop_assert_eq!(
        ledger["entries"].as_array(),
        Some(&expected_page),
        "the page must equal the (posted_at, id) slice; rows={}, limit={}, offset={}, ordered={:?}",
        case.rows.len(),
        case.limit,
        case.offset,
        case.totally_ordered()
            .iter()
            .map(|row| (row.instant, row.id.to_string()))
            .collect::<Vec<_>>()
    );
    if case.offset >= i64::try_from(case.rows.len()).expect("a row count fits an i64") {
        prop_assert!(
            expected_page.is_empty()
                && ledger["entries"]
                    .as_array()
                    .is_some_and(|entries| entries.is_empty()),
            "an offset at or past the end must return no entries with totalCount intact"
        );
    }

    // The instrument's own non-vacuity: a read the database really served must
    // move the counter, or the zero delta asserted below would prove nothing.
    prop_assert!(
        after_valid > before_valid,
        "the statement counter must observe the page read ({} -> {}); \
         a zero delta on the negative cases is only meaningful if it can move",
        before_valid,
        after_valid
    );

    // ---- Half two: a negative argument issues zero statements --------------
    // Same warm pools, same present and answering database, same case.
    let before_negative = fixture.app_statements().await;
    let rejected_limit = fixture
        .get_transaction_ledger(case.negative_limit, case.offset)
        .await;
    let rejected_offset = fixture
        .get_transaction_ledger(case.limit, case.negative_offset)
        .await;
    let after_negative = fixture.app_statements().await;

    prop_assert_eq!(
        first_error(&rejected_limit)?,
        (
            format!("limit must be non-negative, got {}", case.negative_limit),
            Some(BAD_USER_INPUT.to_owned())
        ),
        "a negative limit must be BAD_USER_INPUT"
    );
    prop_assert_eq!(
        first_error(&rejected_offset)?,
        (
            format!("offset must be non-negative, got {}", case.negative_offset),
            Some(BAD_USER_INPUT.to_owned())
        ),
        "a negative offset must be BAD_USER_INPUT"
    );
    prop_assert_eq!(
        after_negative,
        before_negative,
        "a rejected request must issue no database statement, but PostgreSQL recorded {} \
         for {} (limit={}, offset={})",
        after_negative - before_negative,
        APP_ROLE,
        case.negative_limit,
        case.negative_offset
    );

    Ok(())
}

// ---------------------------------------------------------------------------
// The property
// ---------------------------------------------------------------------------

/// Feature: unified-rust-backend, Property S11: a ledger page is the slice of the
/// totally ordered rows, and a negative pagination argument reads nothing.
///
/// Each fixed-seed generated row set — with `posted_at` ties by construction — is
/// committed into a container-backed tenant schema, read back through the real
/// `getTransactionLedger` field, and compared to the `(posted_at, id)` slice
/// computed in this file, with `totalCount` compared to the full count and
/// offsets at, past, and far past the end covered. The same case then executes a
/// negative `limit` and a negative `offset` against the same warm, working
/// database and requires `BAD_USER_INPUT` with the `pg_stat_statements` count for
/// the registry's role **exactly unchanged**, having first shown that the count
/// moves for a read the database really served.
///
/// **Validates: Requirements 6.17, 6.19**
#[test]
fn a_page_is_the_ordered_slice_and_a_negative_argument_reads_nothing() {
    let runtime = property_runtime();
    let harness = match runtime.block_on(PostgresHarness::start()) {
        Ok(harness) => harness,
        Err(error) => {
            eprintln!(
                "Property S11 skipped because neither {TEST_DATABASE_URL_ENV} nor a usable testcontainers runtime is available: {error}"
            );
            return;
        }
    };
    let fixture = runtime.block_on(Fixture::prepare(&harness));
    let tie_cases = AtomicUsize::new(0);
    let mut runner = property_runner(PAGINATION_SEED);

    let outcome = runner.run(&cases(), |case| {
        runtime.block_on(run_case(&fixture, &case, &tie_cases))
    });

    // Tear down before reporting: the container must be dropped from inside the
    // runtime, which unwinding past this point would prevent.
    runtime.block_on(fixture.shutdown());
    harness.shutdown(&runtime);
    if let Err(error) = outcome {
        panic!(
            "Property S11 failed; fixed seed=0x{PAGINATION_SEED:016x}; shrunk counterexample: {error}"
        );
    }
    assert!(
        tie_cases.load(Ordering::Relaxed) > 0,
        "no generated case tied on posted_at, so the (posted_at, id) tiebreaker was never exercised"
    );
}
