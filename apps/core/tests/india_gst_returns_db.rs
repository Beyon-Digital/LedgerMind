//! Database-backed proofs for India GST returns
//! (`.kiro/specs/india-gst-returns/`): the filing calendar, prepared returns,
//! GSTR-2B, liability, exports, filings and settlements.
//!
//! Runs against ANY reachable Postgres, like `tax_determination_db.rs`:
//!
//! ```text
//! LEDGERMIND_TEST_PG_HOST=localhost LEDGERMIND_TEST_PG_USER=postgres \
//! LEDGERMIND_TEST_PG_PASSWORD=postgres CARGO_INCREMENTAL=0 \
//! cargo test --test india_gst_returns_db
//! ```
//!
//! With the host unset every test prints a notice and passes. The assertions
//! live in `tests/support/india_gst_returns_cases.rs`, shared with the container
//! suite (`tests-container/tests/india_gst_returns.rs`).

#[path = "support/india_gst_returns_cases.rs"]
mod cases;

use std::sync::Arc;

use cases::{prepare_tenant, Tenant};
use core_lib::config::{DbTarget, Settings};
use core_lib::db::{provision_startup_pool_tenant, DbRegistry};
use core_lib::finance::authorization;
use sea_orm::{ConnectionTrait, Database, DatabaseConnection};
use sea_orm_migration::MigratorTrait;
use uuid::Uuid;

// ---------------------------------------------------------------------------
// harness (same shape as usable_core_db.rs)
// ---------------------------------------------------------------------------

struct TestDb {
    admin: DatabaseConnection,
    name: String,
    registry: Arc<DbRegistry>,
}

impl TestDb {
    async fn create() -> Option<TestDb> {
        let Ok(host) = std::env::var("LEDGERMIND_TEST_PG_HOST") else {
            eprintln!("india_gst_returns_db: LEDGERMIND_TEST_PG_HOST not set, skipping");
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
        let name = format!("lm_igr_{}", &Uuid::new_v4().simple().to_string()[..12]);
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
            registry: Arc::new(registry),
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

async fn setup_tenant(db: &TestDb) -> Tenant {
    let reg = &db.registry;
    let tenant_id = Uuid::new_v4();
    let schema = format!("tenant_{}", &tenant_id.simple().to_string()[..10]);
    reg.catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.tenants (id,name,tier,db_connection_string,target_schema_name) \
             VALUES ('{tenant_id}','GstReturns','STARTUP_POOL',NULL,'{schema}')"
        ))
        .await
        .unwrap();
    let provisioned = provision_startup_pool_tenant(reg, tenant_id, &schema)
        .await
        .expect("provision");
    assert!(provisioned.success, "{provisioned:?}");
    prepare_tenant(reg, tenant_id, &schema).await
}

// The properties drive real draft and issue commands for every generated
// case, so they need the multi-thread runtime `cases::check` relies on.
macro_rules! db_case {
    ($name:ident) => {
        #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
        async fn $name() {
            let Some(db) = TestDb::create().await else {
                return;
            };
            let tenant = setup_tenant(&db).await;
            cases::$name(&db.registry, &tenant).await;
            db.finish().await;
        }
    };
}

db_case!(preferences_drive_each_registrations_calendar);
db_case!(p13_history_is_append_only);
db_case!(previews_follow_issued_documents);
db_case!(p4_the_ledger_tie_out_is_exact);
db_case!(versions_follow_the_books);
db_case!(purchases_meet_the_portals_statement);
db_case!(liability_uses_the_recorded_balance);
db_case!(files_follow_an_accepted_version);
db_case!(p12_filing_is_a_persons_direct_act);
db_case!(a_cancelled_bills_credit_comes_back_in_the_next_return);
db_case!(p21_corrections_flow_forward);
db_case!(a_settlement_clears_the_tax_and_carries_the_credit);
db_case!(several_gstins_stay_apart);
db_case!(late_credit_is_claimed_once);
db_case!(p22_the_operator_prepares_under_the_policy);
db_case!(a_claims_credit_is_claimed_like_a_bills);

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn p15_tenant_isolation() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let a = setup_tenant(&db).await;
    let b = setup_tenant(&db).await;
    cases::p15_tenant_isolation(&db.registry, &a, &b).await;
    db.finish().await;
}
