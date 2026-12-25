//! Database-backed proofs for India tax depth (roadmap Phase 5d,
//! `.kiro/specs/india-tax-depth/`): item classification, input credit, GST
//! facts, the composition scheme, withholding and the exports.
//!
//! Runs against ANY reachable Postgres, like `tax_determination_db.rs`:
//!
//! ```text
//! LEDGERMIND_TEST_PG_HOST=localhost LEDGERMIND_TEST_PG_USER=postgres \
//! LEDGERMIND_TEST_PG_PASSWORD=postgres CARGO_INCREMENTAL=0 \
//! cargo test --test india_tax_depth_db
//! ```
//!
//! With the host unset every test prints a notice and passes. The assertions
//! live in `tests/support/india_tax_depth_cases.rs`, shared with the container
//! suite (`tests-container/tests/india_tax_depth.rs`).

#[path = "support/india_tax_depth_cases.rs"]
mod cases;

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
    registry: DbRegistry,
}

impl TestDb {
    async fn create() -> Option<TestDb> {
        let Ok(host) = std::env::var("LEDGERMIND_TEST_PG_HOST") else {
            eprintln!("india_tax_depth_db: LEDGERMIND_TEST_PG_HOST not set, skipping");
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
        let name = format!("lm_itd_{}", &Uuid::new_v4().simple().to_string()[..12]);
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

async fn setup_tenant(db: &TestDb) -> Tenant {
    let reg = &db.registry;
    let tenant_id = Uuid::new_v4();
    let schema = format!("tenant_{}", &tenant_id.simple().to_string()[..10]);
    reg.catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.tenants (id,name,tier,db_connection_string,target_schema_name) \
             VALUES ('{tenant_id}','TaxDepth','STARTUP_POOL',NULL,'{schema}')"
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

db_case!(p5_classification_history_covers_both_writers);
db_case!(classification_refuses_what_it_cannot_stand_behind);
db_case!(unclassified_items_and_history_read_back);
db_case!(p6_ai_classification_never_runs_on_its_own);
db_case!(tax_that_is_not_a_credit_becomes_cost);
db_case!(an_older_pack_decides_no_input_credit);
db_case!(p20_gst_facts_are_frozen);
db_case!(seller_details_and_unit_codes_are_checked);
db_case!(p11_composition_holds_on_every_date);
db_case!(a_scheme_change_and_an_issue_never_both_win);
db_case!(composition_needs_the_depth_pack_and_its_category);
db_case!(p13_withholding_registrations_create_no_tax_codes);
db_case!(a_party_withholding_profile_is_kept_by_revision);
db_case!(p15_bill_withholding_keeps_the_ledgers_equal);
db_case!(p16_replay_withholds_once);
db_case!(thresholds_catch_up_and_certificates);
db_case!(an_assistant_names_a_bills_section);
db_case!(p17_customer_tds_on_receipts_balances);
db_case!(p18_no_base_is_withheld_twice);
db_case!(an_advances_tax_moves_to_the_bill);
db_case!(p19_tcs_raises_what_the_customer_owes);
db_case!(p28_the_customer_is_asked_for_what_is_due);
db_case!(p27_exports_are_deterministic);
db_case!(exports_say_what_is_missing);
db_case!(a_cancelled_document_is_not_exported);
db_case!(expense_credit_p1_preview_equals_posting);
db_case!(an_expense_says_what_was_bought);
db_case!(a_bank_line_says_what_was_bought);
db_case!(a_vendor_advance_previews_what_it_withholds);
db_case!(a_tan_is_never_printed);
db_case!(expense_credit_p3_a_claims_line_is_a_bills_line);
db_case!(a_claim_line_says_what_was_bought);

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn p24_tenant_isolation() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let a = setup_tenant(&db).await;
    let b = setup_tenant(&db).await;
    cases::p24_tenant_isolation(&db.registry, &a, &b).await;
    db.finish().await;
}
