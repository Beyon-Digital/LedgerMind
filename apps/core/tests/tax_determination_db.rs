//! Database-backed proofs for document tax provenance (roadmap Phase 5c,
//! `.kiro/specs/india-tax-determination/`, slice 1): issued tax rows and
//! journal tax lines carry the code, pack, registration and item facts they
//! came from, the jurisdiction column holds any registration id, book and
//! document amounts reconcile exactly, and the migration is forward-only.
//!
//! Runs against ANY reachable Postgres, like `usable_core_db.rs`:
//!
//! ```text
//! LEDGERMIND_TEST_PG_HOST=localhost LEDGERMIND_TEST_PG_USER=postgres \
//! LEDGERMIND_TEST_PG_PASSWORD=postgres CARGO_INCREMENTAL=0 \
//! cargo test --test tax_determination_db
//! ```
//!
//! With the host unset every test prints a notice and passes. The assertions
//! live in `tests/support/tax_determination_cases.rs`, shared with the
//! container suite (`tests-container/tests/tax_determination.rs`).

#[path = "support/tax_determination_cases.rs"]
mod cases;

use cases::Tenant;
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
            eprintln!("tax_determination_db: LEDGERMIND_TEST_PG_HOST not set, skipping");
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
        let name = format!("lm_td_{}", &Uuid::new_v4().simple().to_string()[..12]);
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
             VALUES ('{tenant_id}','TaxDet','STARTUP_POOL',NULL,'{schema}')"
        ))
        .await
        .unwrap();
    let provisioned = provision_startup_pool_tenant(reg, tenant_id, &schema)
        .await
        .expect("provision");
    assert!(provisioned.success, "{provisioned:?}");
    cases::prepare_tenant(reg, tenant_id, &schema).await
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

db_case!(p1_stamp_fidelity);
db_case!(p2_jurisdiction_width);
db_case!(p3_forward_only_migration);
db_case!(p4_report_reconciles_with_document_tax);
db_case!(p15_exact_money_end_to_end);
db_case!(void_mirror_negates_the_marker);
db_case!(copilot_tax_report_tool_nets_credit_notes);
db_case!(report_reads_tax_postings_before_activation);
db_case!(input_tax_posts_to_the_input_account);
db_case!(resolve_read_and_tool_keep_their_shape);
db_case!(drafts_determine_every_supply_case);
db_case!(choices_overrides_and_refusals);
db_case!(place_of_supply_and_tax_date_paths);
db_case!(p14_corrections_mirror_the_original);
db_case!(p20_non_determining_tenants_are_unchanged);
db_case!(p21_derived_drafts_keep_working);
db_case!(quote_conversion_determines_again);
db_case!(derived_drafts_of_a_non_determining_tenant_are_unchanged);
db_case!(corrections_keep_the_original_under_determination);
db_case!(draft_preview_reads_back_what_was_settled);
db_case!(p12_issue_recheck_is_fail_closed_leaves_nothing_and_converges);
db_case!(p13_unresolved_never_posts_or_registers);
db_case!(issue_stamps_freezes_and_checks_choices);
db_case!(acceptance_against_the_bundled_pack);
db_case!(an_upgrade_turns_determination_on_and_leaves_history);
db_case!(re_enabling_a_registration_keeps_its_pinned_version);
db_case!(every_other_bundled_pack_chooses_no_rate_and_posts_by_its_roles);
db_case!(a_uk_vat_update_posts_new_bills_to_the_recoverable_account);
db_case!(us_sales_tax_offers_no_purchase_codes_and_an_explicit_code_still_posts);
db_case!(p17_ai_tax_choices_are_visible_and_gated);
db_case!(ai_draft_tools_say_what_the_books_settled);
db_case!(p3_pinned_registrations_survive_a_new_india_version);
db_case!(the_depth_upgrade_names_its_accounts_and_chooses_reverse_charge);
db_case!(p8_reverse_charge_posting_balances);
db_case!(a_reverse_charge_bill_owes_the_supplier_the_net_only);
db_case!(a_person_overrides_reverse_charge_with_a_reason);
db_case!(an_older_pack_refuses_a_reverse_charge_answer);

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn p16_tenant_isolation() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let a = setup_tenant(&db).await;
    let b = setup_tenant(&db).await;
    cases::p16_tenant_isolation(&db.registry, &a, &b).await;
    db.finish().await;
}
