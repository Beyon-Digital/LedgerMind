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

use core_lib::auth::TenantContext;
use core_lib::config::{DbTarget, Settings};
use core_lib::db::{provision_startup_pool_tenant, DbRegistry};
use core_lib::finance::commands::uow::Execution;
use core_lib::finance::extensions::manifest::parse_manifest;
use core_lib::finance::extensions::service as ext;
use core_lib::finance::extensions::types::{
    ActivateSpec, ActivationScope, ConfigRowRef, RegisterSpec, ReviewConfigSpec, SuspendSpec,
};
use core_lib::finance::{authorization, context, identity};
use core_lib::tax::commands::{self as tax_cmd, RegistrationRef};
use core_lib::tax::pack::{builtin_packs, parse_pack};
use core_lib::tax::profile::{save_profile, EntityKind, SaveTaxProfile};
use core_lib::tax::store::{self, ExportOptions};
use core_lib::tax::{self, EnableRequest, ResolveRequest};
use core_lib::workspaces::OWNER_SCOPES;
use sea_orm::{
    ConnectionTrait, Database, DatabaseBackend, DatabaseConnection, Statement, TransactionTrait,
};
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

async fn count(conn: &impl ConnectionTrait, query: &str) -> i64 {
    conn.query_one(Statement::from_string(
        DatabaseBackend::Postgres,
        query.to_string(),
    ))
    .await
    .expect("count query")
    .expect("count row")
    .try_get("", "n")
    .expect("n")
}

fn committed(execution: Execution, what: &str) -> serde_json::Value {
    match execution {
        Execution::Committed { receipt, .. } => {
            assert_eq!(receipt.state.as_str(), "SUCCEEDED", "{what}: {receipt:?}");
            receipt.result.clone().expect("result")
        }
        Execution::Replay { .. } => panic!("{what}: unexpected replay"),
    }
}

struct Tenant {
    schema: String,
    tctx: TenantContext,
    ctx: authorization::ResolvedExecutionContext,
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

/// Register, review and activate a manifest through the public extension
/// commands, exactly as a person with `policy:manage` would.
async fn install_pack(
    db: &TestDb,
    t: &Tenant,
    manifest: serde_json::Value,
    key: &str,
) -> (String, String) {
    let parsed = parse_manifest(&manifest).expect("manifest");
    ext::register_pack(&db.registry, &t.ctx, &format!("{key}-reg"), RegisterSpec { manifest })
        .await
        .expect("register");
    ext::review_config(
        &db.registry,
        &t.ctx,
        &format!("{key}-review"),
        ReviewConfigSpec {
            pack_id: parsed.pack_id.clone(),
            pack_version: parsed.version.clone(),
            rows: parsed
                .config_rows
                .iter()
                .map(|r| ConfigRowRef {
                    row_key: r.row_key.clone(),
                    effective_from: r.effective_from,
                })
                .collect(),
            reviewed_version: parsed.version.clone(),
        },
    )
    .await
    .expect("review");
    (parsed.pack_id, parsed.version)
}

async fn activate(db: &TestDb, t: &Tenant, pack: &(String, String), key: &str) {
    let r = ext::activate_pack(
        &db.registry,
        &t.ctx,
        key,
        ActivateSpec {
            pack_id: pack.0.clone(),
            pack_version: pack.1.clone(),
            scope: ActivationScope::Production,
            as_of: chrono::Utc::now().date_naive(),
            reviewed_version: pack.1.clone(),
            evidence_ref: None,
            provider_review: None,
        },
    )
    .await
    .expect("activate call");
    let _ = committed(r, "activate");
}

fn sg_pack() -> core_lib::tax::PackDescriptor {
    parse_pack(
        r#"{"pack_id":"sg-gst","version":"2026.1.0","display_name":"Singapore GST",
        "registration_label":"GST registration no.",
        "account_roles":[{"role":"GST_OUTPUT","suggested_number":"2290",
            "suggested_name":"GST payable","account_type":"LIABILITY"}],
        "jurisdictions":[{"id":"SG","name":"Singapore","codes":[
            {"code":"GST-SG-9","name":"GST 9%","components":[
                {"name":"GST","rate":"9","account_role":"GST_OUTPUT"}]},
            {"code":"GST-SG-0","name":"Zero-rated export","applies_when":{"supply":"export"},
             "components":[{"name":"GST","rate":"0","account_role":"GST_OUTPUT"}]}]}]}"#,
    )
    .expect("sg pack")
}

fn user_manifest(pack: &core_lib::tax::PackDescriptor, jurisdiction: &str) -> serde_json::Value {
    store::export_manifest(
        pack,
        jurisdiction,
        &ExportOptions {
            source_ref: "test:user-registered-pack",
            source_label: "Test",
            accessed_on: "2026-11-18",
            reviewed: false,
        },
    )
    .expect("export")
}

async fn target_for(db: &TestDb, t: &Tenant) -> core_lib::db::routing::Target {
    core_lib::db::routing::resolve_target(&db.registry, &t.tctx)
        .await
        .expect("target")
}

fn q(schema: &str, rest: &str) -> String {
    rest.replace("{s}", schema)
}

// ---------------------------------------------------------------------------
// P4 — seeding is idempotent and serves the catalog
// ---------------------------------------------------------------------------

#[tokio::test]
async fn p4_bundled_packs_install_once_through_the_registry() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let t = setup_tenant(&db).await;
    let target = target_for(&db, &t).await;
    let entity = store::ensure_bundled(&db.registry, target.clone())
        .await
        .expect("first seed");
    let rows = |sql: &str| q(&t.schema, sql);
    let packs = count(
        &db.registry.tenant_pool,
        &rows("SELECT count(*) AS n FROM {s}.extension_packs WHERE pack_id LIKE 'tax.%'"),
    )
    .await;
    let expected: usize = builtin_packs().iter().map(|p| p.jurisdictions.len()).sum();
    assert_eq!(packs as usize, expected);
    let events = count(
        &db.registry.tenant_pool,
        &rows("SELECT count(*) AS n FROM {s}.extension_activations WHERE pack_id LIKE 'tax.%'"),
    )
    .await;
    assert_eq!(events as usize, expected * 2, "REGISTERED + ACTIVATED each");
    let active = count(
        &db.registry.tenant_pool,
        &rows("SELECT count(*) AS n FROM {s}.extension_packs WHERE pack_id LIKE 'tax.%' AND state='ACTIVATED'"),
    )
    .await;
    assert_eq!(active as usize, expected);

    // A second install, even bypassing the process cache, changes nothing.
    let conn = db.registry.dedicated_tenant_pool_connection().await.unwrap();
    let tx = conn.begin().await.unwrap();
    tx.execute_unprepared(&format!("SET LOCAL search_path TO \"{}\", public", t.schema))
        .await
        .unwrap();
    let ran = store::ensure_bundled_tx(&tx, entity, chrono::Utc::now().date_naive())
        .await
        .expect("second seed");
    tx.commit().await.unwrap();
    assert_eq!(ran, 0);
    assert_eq!(
        count(
            &db.registry.tenant_pool,
            &rows("SELECT count(*) AS n FROM {s}.extension_activations WHERE pack_id LIKE 'tax.%'"),
        )
        .await as usize,
        expected * 2
    );

    // The catalog the API serves comes from those rows.
    let views = tax::list_packs(&db.registry, &t.tctx).await.unwrap();
    assert!(views.iter().any(|p| p.pack_id == "in-gst"));
    assert!(views.iter().any(|p| p.pack_id == "us-sales-tax"
        && p.jurisdictions.iter().any(|j| j.id == "US-CA")));
    db.finish().await;
}

// ---------------------------------------------------------------------------
// P5 + P7 — only active packs are read; a NEW country works with no code
// ---------------------------------------------------------------------------

#[tokio::test]
async fn p5_p7_new_country_pack_registers_activates_enables_and_calculates() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let t = setup_tenant(&db).await;
    let sg = sg_pack();
    let req = EnableRequest {
        pack_id: "sg-gst".into(),
        jurisdiction: "SG".into(),
        registration_number: "M12345678X".into(),
        account_map: Default::default(),
    };

    // Unknown until a person registers it.
    assert!(!tax::list_packs(&db.registry, &t.tctx)
        .await
        .unwrap()
        .iter()
        .any(|p| p.pack_id == "sg-gst"));

    // REGISTERED and reviewed is still not available to tax (P5).
    let pack = install_pack(&db, &t, user_manifest(&sg, "SG"), "sg").await;
    assert!(!tax::list_packs(&db.registry, &t.tctx)
        .await
        .unwrap()
        .iter()
        .any(|p| p.pack_id == "sg-gst"));
    let err = tax::enable_registration(&db.registry, &t.tctx, &req)
        .await
        .expect_err("registered but not activated");
    assert!(err.message().contains("unknown or inactive"), "{}", err.message());

    // Activate: it appears, enables, resolves and calculates.
    activate(&db, &t, &pack, "sg-activate").await;
    let views = tax::list_packs(&db.registry, &t.tctx).await.unwrap();
    let view = views.iter().find(|p| p.pack_id == "sg-gst").expect("listed");
    assert_eq!(view.registration_label, "GST registration no.");
    let reg = tax::enable_registration(&db.registry, &t.tctx, &req)
        .await
        .expect("enable");
    assert!(reg.is_active && !reg.update_available);
    assert_eq!(reg.active_code_count, 2);
    assert_eq!(
        count(
            &db.registry.tenant_pool,
            &q(&t.schema, "SELECT count(*) AS n FROM {s}.chart_of_accounts WHERE account_number='2290' AND account_type='LIABILITY'"),
        )
        .await,
        1
    );
    let domestic = tax::resolve_tax(
        &db.registry,
        &t.tctx,
        &ResolveRequest {
            counterparty_country: Some("SG".into()),
            ..Default::default()
        },
    )
    .await
    .expect("resolve");
    let codes: Vec<_> = domestic.iter().map(|r| r.code.code.as_str()).collect();
    assert!(codes.contains(&"GST-SG-9") && !codes.contains(&"GST-SG-0"), "{codes:?}");
    assert!(domestic.iter().all(|r| r.code.available));
    let c = tax::service::compute(&db.registry, &t.tctx, "GST-SG-9", "100.0000", None)
        .await
        .expect("compute");
    assert_eq!(c.tax_amount, "9.0000");
    assert_eq!(c.gross_amount, "109.0000");

    // Suspending the pack removes it from the catalog but keeps the
    // registration explainable and resolvable at its pinned version.
    ext::suspend_pack(
        &db.registry,
        &t.ctx,
        "sg-suspend",
        SuspendSpec {
            pack_id: pack.0.clone(),
            pack_version: pack.1.clone(),
            reason: "test".into(),
        },
    )
    .await
    .expect("suspend");
    assert!(!tax::list_packs(&db.registry, &t.tctx)
        .await
        .unwrap()
        .iter()
        .any(|p| p.pack_id == "sg-gst"));
    let still = tax::resolve_tax(&db.registry, &t.tctx, &ResolveRequest::default())
        .await
        .expect("resolve pinned");
    assert!(still.iter().any(|r| r.code.code == "GST-SG-9"));
    db.finish().await;
}

// ---------------------------------------------------------------------------
// P10 — tenant isolation
// ---------------------------------------------------------------------------

#[tokio::test]
async fn p10_a_pack_registered_in_one_tenant_is_invisible_in_another() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let a = setup_tenant(&db).await;
    let b = setup_tenant(&db).await;
    let pack = install_pack(&db, &a, user_manifest(&sg_pack(), "SG"), "iso").await;
    activate(&db, &a, &pack, "iso-activate").await;
    assert!(tax::list_packs(&db.registry, &a.tctx)
        .await
        .unwrap()
        .iter()
        .any(|p| p.pack_id == "sg-gst"));
    assert!(!tax::list_packs(&db.registry, &b.tctx)
        .await
        .unwrap()
        .iter()
        .any(|p| p.pack_id == "sg-gst"));
    let err = tax::enable_registration(
        &db.registry,
        &b.tctx,
        &EnableRequest {
            pack_id: "sg-gst".into(),
            jurisdiction: "SG".into(),
            registration_number: String::new(),
            account_map: Default::default(),
        },
    )
    .await
    .expect_err("not available to the other tenant");
    assert!(err.message().contains("unknown or inactive"));
    db.finish().await;
}

// ---------------------------------------------------------------------------
// P8 — profile save enables the registration atomically and replay-safely
// ---------------------------------------------------------------------------

fn de_profile(version: i32) -> SaveTaxProfile {
    SaveTaxProfile {
        country: "DE".into(),
        entity_kind: EntityKind::Company,
        period_start: "2026-01-01".into(),
        period_end: "2026-12-31".into(),
        jurisdiction: None,
        plugin_id: Some("eu-vat".into()),
        plugin_version: Some("2026.1.0".into()),
        expected_version: version,
        source_refs: vec![],
        custom_codes: vec![],
        registration_number: Some("DE123456789".into()),
        account_map: Default::default(),
    }
}

#[tokio::test]
async fn p8_profile_save_is_atomic_replay_safe_and_idempotent_per_plugin() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let t = setup_tenant(&db).await;
    let pool = &db.registry.tenant_pool;

    // A failing enable rolls the whole save back: 1000 exists as an ASSET,
    // the pack needs a LIABILITY there.
    pool.execute_unprepared(&q(
        &t.schema,
        "INSERT INTO {s}.chart_of_accounts (id, account_number, account_name, account_type, current_balance, is_active) \
         VALUES (uuid_generate_v4(), '1000', 'Cash', 'ASSET', 0.0000, TRUE)",
    ))
    .await
    .unwrap();
    let mut clash = de_profile(0);
    clash.account_map.insert("VAT_PAYABLE".into(), "1000".into());
    let failed = save_profile(&db.registry, &t.ctx, "p8-clash", clash).await;
    assert!(failed.is_err(), "incompatible account must fail the save");
    for table in ["tax_profile_revisions", "tenant_tax_registrations"] {
        assert_eq!(
            count(pool, &q(&t.schema, &format!("SELECT count(*) AS n FROM {{s}}.{table}"))).await,
            0,
            "{table} must stay empty after the failed save"
        );
    }
    assert_eq!(
        count(pool, &q(&t.schema, "SELECT count(*) AS n FROM {s}.tax_codes")).await,
        0
    );

    // The real save enables the registration, accounts and codes together.
    let first = committed(
        save_profile(&db.registry, &t.ctx, "p8-save-1", de_profile(0))
            .await
            .expect("save"),
        "save",
    );
    assert_eq!(first["registration"]["action"], "created");
    assert_eq!(first["registration"]["registration"]["registration_number"], "DE123456789");
    let codes_after_first = count(
        pool,
        &q(&t.schema, "SELECT count(*) AS n FROM {s}.tax_codes WHERE is_active AND pack_id='eu-vat'"),
    )
    .await;
    let de_codes = builtin_packs()
        .iter()
        .find(|p| p.pack_id == "eu-vat")
        .and_then(|p| p.jurisdiction("DE").map(|j| j.codes.len() as i64))
        .unwrap();
    assert_eq!(codes_after_first, de_codes);
    assert_eq!(
        count(pool, &q(&t.schema, "SELECT count(*) AS n FROM {s}.tenant_tax_registrations")).await,
        1
    );
    let audit = count(
        pool,
        &q(&t.schema, "SELECT count(*) AS n FROM {s}.command_audit_events WHERE operation='tax.profile.save'"),
    )
    .await;
    assert!(audit >= 1, "the save is audited with its registration");

    // Same key: the recorded receipt comes back and nothing changes.
    let replay = save_profile(&db.registry, &t.ctx, "p8-save-1", de_profile(0))
        .await
        .expect("replay");
    assert!(matches!(replay, Execution::Replay { .. }));
    assert_eq!(
        count(pool, &q(&t.schema, "SELECT count(*) AS n FROM {s}.tax_profile_revisions")).await,
        1
    );

    // Saving the same plugin again (new revision) adds no registration or code.
    let second = committed(
        save_profile(&db.registry, &t.ctx, "p8-save-2", de_profile(1))
            .await
            .expect("resave"),
        "resave",
    );
    assert_eq!(second["registration"]["action"], "unchanged");
    assert_eq!(
        count(pool, &q(&t.schema, "SELECT count(*) AS n FROM {s}.tenant_tax_registrations")).await,
        1
    );
    assert_eq!(
        count(pool, &q(&t.schema, "SELECT count(*) AS n FROM {s}.tax_codes WHERE pack_id='eu-vat'")).await,
        codes_after_first
    );

    // Custom rules stay a draft calculation: no registration.
    let mut custom = de_profile(2);
    custom.plugin_id = Some("custom-rules".into());
    custom.plugin_version = Some("1".into());
    custom.registration_number = None;
    custom.source_refs = vec!["test-fixture:custom".into()];
    custom.custom_codes = vec![serde_json::from_value(serde_json::json!({
        "code":"X1","name":"x","jurisdiction":"DE","inclusive":false,
        "components":[{"name":"t","rate":"1","account_number":"2200"}]}))
    .unwrap()];
    let third = committed(
        save_profile(&db.registry, &t.ctx, "p8-save-3", custom)
            .await
            .expect("custom save"),
        "custom",
    );
    assert!(third["registration"].is_null());
    db.finish().await;
}

// ---------------------------------------------------------------------------
// P9 — disable keeps history and is reversible; upgrade retires dropped codes
// ---------------------------------------------------------------------------

#[tokio::test]
async fn p9_disable_reenable_and_upgrade_keep_history() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let t = setup_tenant(&db).await;
    let pool = &db.registry.tenant_pool;
    let gb = EnableRequest {
        pack_id: "uk-vat".into(),
        jurisdiction: "GB".into(),
        registration_number: "GB123456789".into(),
        account_map: Default::default(),
    };
    let enabled = committed(
        tax_cmd::enable(&db.registry, &t.ctx, "p9-enable", gb.clone())
            .await
            .expect("enable"),
        "enable",
    );
    let id = enabled["registration"]["registration"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(enabled["registration"]["action"], "created");
    // Enabling twice is a conflict for the explicit command.
    assert!(tax_cmd::enable(&db.registry, &t.ctx, "p9-enable-2", gb.clone())
        .await
        .is_err());

    // A posting-style attribution row must survive disable.
    let disabled = committed(
        tax_cmd::disable(
            &db.registry,
            &t.ctx,
            "p9-disable",
            RegistrationRef {
                registration_id: id.clone(),
            },
        )
        .await
        .expect("disable"),
        "disable",
    );
    assert_eq!(disabled["registration"]["action"], "disabled");
    assert_eq!(
        count(pool, &q(&t.schema, &format!("SELECT count(*) AS n FROM {{s}}.tax_codes WHERE registration_id='{id}' AND is_active"))).await,
        0
    );
    assert_eq!(
        count(pool, &q(&t.schema, &format!("SELECT count(*) AS n FROM {{s}}.tax_codes WHERE registration_id='{id}'"))).await,
        4,
        "codes are kept, only deactivated"
    );
    let again = committed(
        tax_cmd::enable(&db.registry, &t.ctx, "p9-reenable", gb.clone())
            .await
            .expect("re-enable"),
        "re-enable",
    );
    assert_eq!(again["registration"]["action"], "reactivated");
    assert_eq!(again["registration"]["registration"]["id"], id.as_str());

    // A newer bundled-style version drops one code.
    let mut newer = builtin_packs()
        .into_iter()
        .find(|p| p.pack_id == "uk-vat")
        .unwrap();
    newer.version = "2026.2.0".into();
    newer.jurisdictions[0].codes.retain(|c| c.code != "VAT-GB-RED");
    let new_pack = install_pack(&db, &t, user_manifest(&newer, "GB"), "uk2").await;
    ext::suspend_pack(
        &db.registry,
        &t.ctx,
        "uk-suspend-old",
        SuspendSpec {
            pack_id: "tax.uk-vat.gb".into(),
            pack_version: "2026.1.0".into(),
            reason: "superseded".into(),
        },
    )
    .await
    .expect("suspend old");
    activate(&db, &t, &new_pack, "uk2-activate").await;

    let regs = tax::list_registrations(&db.registry, &t.tctx, false)
        .await
        .unwrap();
    assert!(regs[0].update_available, "newer active version offered");
    assert_eq!(regs[0].pack_version, "2026.1.0");
    // Still resolvable at the pinned version.
    let pinned = tax::resolve_tax(&db.registry, &t.tctx, &ResolveRequest::default())
        .await
        .expect("pinned resolve");
    assert!(pinned.iter().any(|r| r.code.code == "VAT-GB-RED"));

    let upgraded = committed(
        tax_cmd::upgrade(
            &db.registry,
            &t.ctx,
            "p9-upgrade",
            RegistrationRef {
                registration_id: id.clone(),
            },
        )
        .await
        .expect("upgrade"),
        "upgrade",
    );
    assert_eq!(upgraded["registration"]["action"], "upgraded");
    assert_eq!(upgraded["registration"]["retired_codes"], serde_json::json!(["VAT-GB-RED"]));
    assert_eq!(
        upgraded["registration"]["registration"]["upgraded_from_version"],
        "2026.1.0"
    );
    assert_eq!(upgraded["registration"]["registration"]["pack_version"], "2026.2.0");
    assert_eq!(
        count(pool, &q(&t.schema, &format!("SELECT count(*) AS n FROM {{s}}.tax_codes WHERE registration_id='{id}' AND is_active"))).await,
        3
    );
    // Upgrading again is a conflict, and a replayed key is a replay.
    assert!(tax_cmd::upgrade(
        &db.registry,
        &t.ctx,
        "p9-upgrade-2",
        RegistrationRef {
            registration_id: id.clone()
        }
    )
    .await
    .is_err());
    let replay = tax_cmd::upgrade(
        &db.registry,
        &t.ctx,
        "p9-upgrade",
        RegistrationRef {
            registration_id: id.clone(),
        },
    )
    .await
    .expect("replay");
    assert!(matches!(replay, Execution::Replay { .. }));
    assert!(
        count(pool, &q(&t.schema, "SELECT count(*) AS n FROM {s}.command_audit_events WHERE operation LIKE 'tax.registration.%'")).await >= 4
    );
    db.finish().await;
}
