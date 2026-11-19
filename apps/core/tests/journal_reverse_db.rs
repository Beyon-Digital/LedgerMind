//! Database-backed proofs for journal reversal (roadmap phase 3c,
//! requirement 1.4, `.kiro/specs/ai-first-surface/`): the exact mirror, the
//! reversal-once index, the tax refusal, the period gate and idempotency.
//!
//! Runs against ANY reachable Postgres, like `usable_core_db.rs`:
//!
//! ```text
//! LEDGERMIND_TEST_PG_HOST=localhost LEDGERMIND_TEST_PG_USER=postgres \
//! LEDGERMIND_TEST_PG_PASSWORD=postgres CARGO_INCREMENTAL=0 \
//! cargo test --test journal_reverse_db
//! ```
//!
//! With the host unset every test prints a notice and passes. The assertions
//! live in `tests/support/journal_reverse_cases.rs`, shared with the container
//! suite (`tests-container/tests/finance_journal_reverse.rs`). Property 12 is
//! driven here by proptest over one shared database.

#[path = "support/journal_reverse_cases.rs"]
mod cases;

use cases::{Case, Entry, Env, OpenDay, Original, Prior, Target};
use core_lib::config::{DbTarget, Settings};
use core_lib::db::{provision_startup_pool_tenant, DbRegistry};
use core_lib::finance::authorization;
use proptest::prelude::*;
use proptest::test_runner::{Config, TestRunner};
use sea_orm::{ConnectionTrait, Database, DatabaseConnection};
use sea_orm_migration::MigratorTrait;
use uuid::Uuid;

struct TestDb {
    admin: DatabaseConnection,
    name: String,
    registry: DbRegistry,
}

impl TestDb {
    async fn create() -> Option<TestDb> {
        let Ok(host) = std::env::var("LEDGERMIND_TEST_PG_HOST") else {
            eprintln!("journal_reverse_db: LEDGERMIND_TEST_PG_HOST not set, skipping");
            return None;
        };
        let port: u16 = std::env::var("LEDGERMIND_TEST_PG_PORT")
            .ok()
            .and_then(|p| p.parse().ok())
            .unwrap_or(5432);
        let user = std::env::var("LEDGERMIND_TEST_PG_USER").unwrap_or_else(|_| "postgres".into());
        let password = std::env::var("LEDGERMIND_TEST_PG_PASSWORD").unwrap_or_default();
        let target = |db: &str| DbTarget::new(&host, port, db, &user, &password);
        let admin = Database::connect(target("postgres").url())
            .await
            .expect("connect to the admin database");
        let name = format!("lm_jr_{}", &Uuid::new_v4().simple().to_string()[..12]);
        admin
            .execute_unprepared(&format!("CREATE DATABASE \"{name}\""))
            .await
            .expect("create the scratch database");
        let settings = Settings {
            global_catalog: target(&name),
            tenant_pool: target(&name),
        };
        let registry = DbRegistry::from_settings(&settings)
            .await
            .expect("registry");
        registry
            .catalog
            .execute_unprepared(
                "CREATE EXTENSION IF NOT EXISTS \"uuid-ossp\" WITH SCHEMA public; \
                 CREATE SCHEMA IF NOT EXISTS global_catalog;",
            )
            .await
            .expect("extension and schema");
        global_catalog_migration::Migrator::up(&registry.catalog, None)
            .await
            .expect("global catalog migrates");
        registry
            .catalog
            .execute_unprepared(authorization::ddl::CATALOG_DDL)
            .await
            .expect("catalog authorization ddl");
        Some(TestDb {
            admin,
            name,
            registry,
        })
    }

    async fn finish(self) {
        let TestDb {
            admin,
            name,
            registry,
        } = self;
        drop(registry);
        let _ = admin
            .execute_unprepared(&format!("DROP DATABASE IF EXISTS \"{name}\" WITH (FORCE)"))
            .await;
    }
}

async fn setup_env(db: &TestDb) -> Env {
    let reg = &db.registry;
    let tenant_id = Uuid::new_v4();
    let schema = format!("tenant_{}", &tenant_id.simple().to_string()[..10]);
    reg.catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.tenants (id,name,tier,db_connection_string,target_schema_name) \
             VALUES ('{tenant_id}','Reverse','STARTUP_POOL',NULL,'{schema}')"
        ))
        .await
        .unwrap();
    let provisioned = provision_startup_pool_tenant(reg, tenant_id, &schema)
        .await
        .expect("provision");
    assert!(provisioned.success, "{provisioned:?}");
    cases::provision_env(reg, tenant_id, &schema).await
}

macro_rules! db_case {
    ($name:ident) => {
        #[tokio::test]
        async fn $name() {
            let Some(db) = TestDb::create().await else {
                return;
            };
            let env = setup_env(&db).await;
            cases::$name(&db.registry, &env).await;
            db.finish().await;
        }
    };
}

db_case!(the_index_is_unique_and_partial_and_refuses_a_second_reversal_row);
db_case!(two_concurrent_reversals_commit_exactly_one);
db_case!(a_member_without_journal_adjust_is_refused);
db_case!(a_service_principal_is_refused);
db_case!(a_journal_a_module_posted_is_refused);
db_case!(unknown_journals_and_changed_requests_are_refused);
db_case!(a_refused_date_can_be_retried_with_a_new_key);
db_case!(post_and_reversal_leave_every_account_at_zero);

/// The fixed corpus: every cell of the case space, once.
#[tokio::test]
async fn the_corpus_reverses_or_refuses_as_the_rules_say() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let env = setup_env(&db).await;
    for case in cases::corpus() {
        cases::run_case(&db.registry, &env, &case).await;
    }
    db.finish().await;
}

fn case_strategy() -> impl Strategy<Value = Case> {
    let entry = (
        0usize..6,
        0usize..6,
        1u64..=999_999_999_999_999_999,
        0usize..4,
    )
        .prop_map(|(debit, credit, units, dim)| Entry {
            debit,
            credit,
            units,
            dim,
        });
    let open_day = prop_oneof![Just(OpenDay::A), Just(OpenDay::B), Just(OpenDay::C)];
    let original = prop_oneof![
        3 => open_day.clone().prop_map(Original::Open),
        1 => Just(Original::ClosedLater),
    ];
    let target = prop_oneof![
        3 => Just(Target::Default),
        3 => open_day.prop_map(Target::Open),
        1 => Just(Target::ClosedPeriod),
        1 => Just(Target::Uncovered),
    ];
    let prior = prop_oneof![
        6 => Just(Prior::Nothing),
        2 => Just(Prior::AlreadyReversed),
        1 => Just(Prior::ReverseTheReversal),
    ];
    (
        prop::collection::vec(entry, 1..=3),
        prop::bool::weighted(0.25),
        original,
        target,
        prior,
        proptest::option::of("[ a-zA-Z0-9]{1,40}"),
    )
        .prop_map(
            |(entries, tax, original, target, prior, description)| Case {
                entries,
                tax,
                original,
                target,
                prior,
                description,
            },
        )
}

/// Property 12: reversal is an exact mirror, once. For generated posted
/// journals (with and without dimensions, with and without a tax line, in open
/// and closed periods), `journal.reverse` either writes one journal with the
/// same accounts, currency and `dimension_set_id`, debit and credit swapped in
/// transaction and functional amounts, `reversal_of` set, or (tax line, closed
/// period, already reversed, is a reversal) writes nothing; the original's rows
/// are byte-identical before and after; the same key and request replays the
/// first receipt; any other key after success is refused.
/// Validates: Requirements 1.4.
#[test]
fn p12_reversal_is_an_exact_mirror_once() {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("runtime");
    let Some(db) = runtime.block_on(TestDb::create()) else {
        return;
    };
    let env = runtime.block_on(setup_env(&db));
    let mut runner = TestRunner::new(Config {
        cases: 120,
        max_shrink_iters: 16,
        failure_persistence: None,
        ..Config::default()
    });
    let outcome = runner.run(&case_strategy(), |case| {
        runtime.block_on(cases::run_case(&db.registry, &env, &case));
        Ok(())
    });
    runtime.block_on(db.finish());
    if let Err(failure) = outcome {
        panic!("{failure}");
    }
}
