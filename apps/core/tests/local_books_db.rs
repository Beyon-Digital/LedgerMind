//! The desktop app's own workspace must have books: without them nothing that
//! reads or writes money works.
//!
//! Runs against ANY reachable Postgres, like `usable_core_db.rs`:
//!
//! ```text
//! LEDGERMIND_TEST_PG_HOST=localhost LEDGERMIND_TEST_PG_USER=postgres \
//! CARGO_INCREMENTAL=0 cargo test --test local_books_db
//! ```
//!
//! With the host unset every test prints a notice and passes.

use core_lib::config::{DbTarget, Settings};
use core_lib::db::{bootstrap, DbRegistry};
use core_lib::local::books;
use sea_orm::{ConnectionTrait, Database, DatabaseBackend, DatabaseConnection, Statement};
use uuid::Uuid;

/// A fresh install as the local runtime sees it: catalog and seed tenant only.
struct Install {
    admin: DatabaseConnection,
    name: String,
    registry: DbRegistry,
    tenant: Uuid,
    schema: String,
}

impl Install {
    async fn create() -> Option<Install> {
        let Ok(host) = std::env::var("LEDGERMIND_TEST_PG_HOST") else {
            eprintln!("local_books_db: LEDGERMIND_TEST_PG_HOST not set, skipping");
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
            .expect("admin database");
        let name = format!("lm_lb_{}", &Uuid::new_v4().simple().to_string()[..12]);
        admin
            .execute_unprepared(&format!("CREATE DATABASE \"{name}\""))
            .await
            .expect("scratch database");
        let registry = DbRegistry::from_settings(&Settings {
            global_catalog: target(&name),
            tenant_pool: target(&name),
        })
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
        let boot = bootstrap(&registry).await.expect("bootstrap");
        Some(Install {
            admin,
            name,
            registry,
            tenant: boot.tenant_id,
            schema: boot.schema_name,
        })
    }

    async fn run(&self, sql: &str) {
        self.registry
            .tenant_pool
            .execute_unprepared(&sql.replace("{s}", &self.schema))
            .await
            .unwrap_or_else(|e| panic!("{sql}: {e}"));
    }

    async fn text(&self, query: &str) -> String {
        self.registry
            .tenant_pool
            .query_one(Statement::from_string(
                DatabaseBackend::Postgres,
                query.replace("{s}", &self.schema),
            ))
            .await
            .unwrap_or_else(|e| panic!("{query}: {e}"))
            .expect("a row")
            .try_get::<String>("", "v")
            .expect("v")
    }

    /// Everything a company needs before its first invoice or bill.
    async fn books(&self) -> String {
        self.text(
            "SELECT concat_ws(' ', \
               'state=' || (SELECT migration_state FROM {s}.legal_entity_profile), \
               'zone=' || (SELECT accounting_timezone FROM {s}.legal_entity_profile), \
               'primary_books=' || (SELECT COUNT(*) FROM {s}.books WHERE kind = 'PRIMARY'), \
               'periods=' || (SELECT COUNT(*) FROM {s}.fiscal_periods), \
               'year_starts=' || (SELECT string_agg( \
                    EXTRACT(MONTH FROM start_date)::int::text, ',') FROM {s}.fiscal_years), \
               'accounts=' || (SELECT (COUNT(*) > 0)::text FROM {s}.chart_of_accounts), \
               'roles=' || (SELECT (COUNT(*) > 0)::text FROM {s}.account_role_mappings), \
               'series=' || (SELECT (COUNT(*) > 0)::text FROM {s}.commercial_document_series)) AS v",
        )
        .await
    }

    async fn finish(self) {
        let Install {
            admin,
            name,
            registry,
            ..
        } = self;
        drop(registry);
        let _ = admin
            .execute_unprepared(&format!("DROP DATABASE IF EXISTS \"{name}\" WITH (FORCE)"))
            .await;
    }
}

/// April to March, India's financial year, on India's clock.
const READY: &str = "state=SEEDED zone=Asia/Kolkata primary_books=1 periods=12 year_starts=4 \
     accounts=true roles=true series=true";

#[tokio::test]
async fn a_new_install_has_books_and_a_second_start_changes_nothing() {
    let Some(install) = Install::create().await else {
        return;
    };
    books::open(&install.registry, install.tenant)
        .await
        .expect("first start");
    assert_eq!(install.books().await, READY);
    let counts = "SELECT concat_ws(' ', (SELECT COUNT(*) FROM {s}.chart_of_accounts), \
        (SELECT COUNT(*) FROM {s}.commercial_document_series), \
        (SELECT COUNT(*) FROM {s}.account_role_mappings)) AS v";
    let before = install.text(counts).await;
    books::open(&install.registry, install.tenant)
        .await
        .expect("second start");
    assert_eq!(install.books().await, READY);
    assert_eq!(install.text(counts).await, before);
    install.finish().await;
}

/// What versions before this one did on a start.
async fn map_as_legacy(install: &Install) {
    install
        .run(
            "INSERT INTO {s}.workspace_preferences \
             (base_currency,country,fiscal_year_start_month,business_type) \
             VALUES ('INR','IN',1,'service') ON CONFLICT (singleton) DO NOTHING",
        )
        .await;
    core_lib::finance::identity::map_existing_tenant(&install.registry, install.tenant)
        .await
        .expect("legacy map");
}

#[tokio::test]
async fn an_install_from_before_gets_its_books() {
    let Some(install) = Install::create().await else {
        return;
    };
    map_as_legacy(&install).await;
    assert!(install
        .books()
        .await
        .starts_with("state=MAPPED zone=Asia/Kolkata primary_books=0"));
    books::open(&install.registry, install.tenant)
        .await
        .expect("start");
    assert_eq!(install.books().await, READY);
    install.finish().await;
}

#[tokio::test]
async fn legacy_postings_are_left_for_the_migration() {
    let Some(install) = Install::create().await else {
        return;
    };
    map_as_legacy(&install).await;
    install
        .run(
            "INSERT INTO {s}.chart_of_accounts \
             (id,account_number,account_name,account_type,current_balance,is_active) \
             VALUES ('11111111-1111-1111-1111-111111111111','1000','Bank','ASSET',5,true); \
             INSERT INTO {s}.projected_ledger_entries \
             (source_event_id,journal_entry_id,account_id,debit_amount,posted_at) \
             VALUES (gen_random_uuid(),gen_random_uuid(), \
                     '11111111-1111-1111-1111-111111111111',5,NOW())",
        )
        .await;
    books::open(&install.registry, install.tenant)
        .await
        .expect("start");
    assert!(install
        .books()
        .await
        .starts_with("state=MAPPED zone=Asia/Kolkata primary_books=0"));
    install.finish().await;
}

/// Settings can change the year, and a person's own choice is kept.
#[tokio::test]
async fn a_year_the_person_chose_is_kept() {
    let Some(install) = Install::create().await else {
        return;
    };
    map_as_legacy(&install).await;
    install
        .run("UPDATE {s}.workspace_preferences SET fiscal_year_start_month = 1, version = 1")
        .await;
    books::open(&install.registry, install.tenant)
        .await
        .expect("start");
    assert!(install.books().await.contains(" year_starts=1 "));
    install.finish().await;
}
