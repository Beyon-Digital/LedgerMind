//! Database-backed proofs for runtime tax packs (roadmap Phase 5a + 5b,
//! `.kiro/specs/tax-runtime-packs/`): bundled packs install through the
//! extension registry, only ACTIVATED packs are read, a brand-new country
//! pack works with no code change, saving a tax profile enables its
//! registration atomically, and registrations disable, re-enable and
//! upgrade without losing history.
//!
//! Runs against ANY reachable Postgres, like `usable_core_db.rs`:
//!
//! ```text
//! LEDGERMIND_TEST_PG_HOST=localhost LEDGERMIND_TEST_PG_USER=postgres \
//! LEDGERMIND_TEST_PG_PASSWORD=postgres CARGO_INCREMENTAL=0 \
//! cargo test --test tax_runtime_packs_db
//! ```
//!
//! With the host unset every test prints a notice and passes.

#[path = "support/tax_runtime_cases.rs"]
mod cases;

use cases::Tenant;
use core_lib::auth::TenantContext;
use core_lib::config::{DbTarget, Settings};
use core_lib::db::{provision_startup_pool_tenant, DbRegistry};
use core_lib::finance::{authorization, context, identity};
use core_lib::workspaces::OWNER_SCOPES;
use sea_orm::{ConnectionTrait, Database, DatabaseConnection, TransactionTrait};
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
            eprintln!("tax_runtime_packs_db: LEDGERMIND_TEST_PG_HOST not set, skipping");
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
        let name = format!("lm_tp_{}", &Uuid::new_v4().simple().to_string()[..12]);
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
             VALUES ('{tenant_id}','Tax','STARTUP_POOL',NULL,'{schema}')"
        ))
        .await
        .unwrap();
    let provisioned = provision_startup_pool_tenant(reg, tenant_id, &schema)
        .await
        .expect("provision");
    assert!(provisioned.success, "{provisioned:?}");
    reg.tenant_pool
        .execute_unprepared(&format!(
            "INSERT INTO {schema}.workspace_preferences \
             (base_currency,country,fiscal_year_start_month,business_type) VALUES ('EUR','DE',1,'service')"
        ))
        .await
        .unwrap();
    let owner = Uuid::new_v4();
    reg.catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.users (id,email,password_hash,first_name,last_name) \
             VALUES ('{owner}','{owner}@tax.test','!external-auth','','')"
        ))
        .await
        .unwrap();
    let scopes = format!(
        "ARRAY[{}]::text[]",
        OWNER_SCOPES
            .iter()
            .map(|s| format!("'{s}'"))
            .collect::<Vec<_>>()
            .join(",")
    );
    reg.catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.tenant_assignments (user_id,tenant_id,assigned_role,granted_scopes) \
             VALUES ('{owner}','{tenant_id}','COMPANY_OWNER',{scopes})"
        ))
        .await
        .unwrap();
    let mapped = identity::map_existing_tenant(reg, tenant_id)
        .await
        .expect("map tenant");
    let conn = reg.dedicated_tenant_pool_connection().await.expect("conn");
    let tx = conn.begin().await.unwrap();
    tx.execute_unprepared(&format!("SET LOCAL search_path TO \"{schema}\", public"))
        .await
        .unwrap();
    let book = context::provision_primary_book(&tx, mapped.entity_id, "GL", "General ledger")
        .await
        .expect("book");
    tx.commit().await.unwrap();

    let tctx = TenantContext {
        user_id: owner.to_string(),
        tenant_id: tenant_id.to_string(),
        schema_name: schema.clone(),
        scopes: OWNER_SCOPES.iter().map(|s| s.to_string()).collect(),
    };
    let ctx = authorization::resolve_rest(
        reg,
        &tctx,
        &authorization::RequestSelection {
            entity_id: Some(mapped.entity_id),
            book_id: Some(book.id),
            correlation_id: Some("tax-packs".into()),
            causation_id: None,
        },
    )
    .await
    .expect("owner context");
    Tenant { schema, tctx, ctx }
}

macro_rules! db_case {
    ($name:ident, $tenants:expr) => {
        #[tokio::test]
        async fn $name() {
            let Some(db) = TestDb::create().await else {
                return;
            };
            let mut tenants = Vec::new();
            for _ in 0..$tenants {
                tenants.push(setup_tenant(&db).await);
            }
            cases::$name(&db.registry, &tenants).await;
            db.finish().await;
        }
    };
}

db_case!(p4_bundled_packs_install_once_through_the_registry, 1);
db_case!(
    p5_p7_new_country_pack_registers_activates_enables_and_calculates,
    1
);
db_case!(
    p10_a_pack_registered_in_one_tenant_is_invisible_in_another,
    2
);
db_case!(
    p8_profile_save_is_atomic_replay_safe_and_idempotent_per_plugin,
    1
);
db_case!(p9_disable_reenable_and_upgrade_keep_history, 1);

/// A workspace that was provisioned but never mapped to a finance entity has
/// no registry to read; tax serves the compiled-in packs, exactly as before
/// runtime packs existed, and registrations still enable and calculate.
#[tokio::test]
async fn a_workspace_without_a_legal_entity_still_serves_the_bundled_packs() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let reg = &db.registry;
    let tenant_id = Uuid::new_v4();
    let schema = format!("tenant_{}", &tenant_id.simple().to_string()[..10]);
    reg.catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.tenants (id,name,tier,db_connection_string,target_schema_name) \
             VALUES ('{tenant_id}','Bare','STARTUP_POOL',NULL,'{schema}')"
        ))
        .await
        .unwrap();
    let provisioned = provision_startup_pool_tenant(reg, tenant_id, &schema)
        .await
        .expect("provision");
    assert!(provisioned.success);
    let tctx = TenantContext {
        user_id: Uuid::new_v4().to_string(),
        tenant_id: tenant_id.to_string(),
        schema_name: schema.clone(),
        scopes: OWNER_SCOPES.iter().map(|s| s.to_string()).collect(),
    };
    let packs = core_lib::tax::list_packs(reg, &tctx).await.unwrap();
    assert!(packs.iter().any(|p| p.pack_id == "uk-vat"));
    assert!(core_lib::tax::list_registrations(reg, &tctx, true)
        .await
        .unwrap()
        .is_empty());
    let registration = core_lib::tax::enable_registration(
        reg,
        &tctx,
        &core_lib::tax::EnableRequest {
            pack_id: "uk-vat".into(),
            jurisdiction: "GB".into(),
            registration_number: String::new(),
            account_map: Default::default(),
        },
    )
    .await
    .expect("enable from the bundled catalog");
    assert!(registration.is_active);
    let c = core_lib::tax::service::compute(reg, &tctx, "VAT-GB-STD", "100.0000", None)
        .await
        .expect("compute");
    assert_eq!(c.tax_amount, "20.0000");
    assert_eq!(
        cases::count(
            &reg.tenant_pool,
            &format!("SELECT count(*) AS n FROM {schema}.extension_packs")
        )
        .await,
        0,
        "nothing is installed without an entity"
    );
    db.finish().await;
}
