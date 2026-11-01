//! Isolated tenant/silo fixtures on real PostgreSQL.
//!
//! One [`FinanceHarness`] owns one testcontainer and creates:
//!
//! - `pool_tenant` — a `STARTUP_POOL` tenant provisioned through the real
//!   `provision_startup_pool_tenant` path (schema + tenant_template at head).
//! - `silo_tenant` — an `ENTERPRISE_SILO` tenant with its own database on the
//!   same container, template applied into `public` (dedicated-DSN routing).
//! - `unprovisioned_tenant` — a deliberately half-created fixture (catalog
//!   row, `PROVISIONING` status, no schema) proving broken states surface as
//!   failures rather than vacuous passes.
//!
//! Isolation: every fixture gets a unique run-scoped schema/database; the
//! container itself is per-test and destroyed on drop, so fixtures are
//! repeatable and leave no customer data behind.

use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use core_lib::auth::TenantContext;
use core_lib::db::{
    apply_tenant_template, bootstrap, provision_startup_pool_tenant,
    routing::{resolve_target, with_tenant_connection},
    DbRegistry,
};
use core_lib::errors::PersistenceError;
use sea_orm::{
    ConnectionTrait, DatabaseConnection, DatabaseTransaction, DbErr, Statement, TransactionTrait,
};
use testcontainers::ContainerAsync;
use testcontainers_modules::postgres::Postgres;
use uuid::Uuid;

use super::docker::{require_docker, DockerGate};
use crate::common::{create_database, settings_for, start_postgres};

/// Which storage class a fixture tenant resolves to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TenantKind {
    /// Shared tenant pool, schema-per-tenant.
    Pool,
    /// Dedicated database per tenant (ENTERPRISE_SILO).
    Silo,
}

/// One isolated tenant created by the harness.
#[derive(Debug, Clone)]
pub struct TenantFixture {
    pub tenant_id: Uuid,
    pub label: String,
    pub kind: TenantKind,
    /// Pool schema name, or `public` for silo tenants.
    pub schema: String,
    /// Silo DSN (silo tenants only).
    pub dsn: Option<String>,
}

impl TenantFixture {
    /// A fully scoped test perimeter; the catalog membership still narrows
    /// the actor's capabilities. Tests of narrower tokens override scopes.
    pub fn ctx(&self, user_id: &str) -> TenantContext {
        TenantContext {
            user_id: user_id.to_string(),
            tenant_id: self.tenant_id.to_string(),
            schema_name: self.schema.clone(),
            scopes: core_lib::workspaces::OWNER_SCOPES
                .iter()
                .map(|scope| scope.to_string())
                .collect(),
        }
    }

    /// `"schema"."table"` — all names pass the identifier gate by construction.
    pub fn table(&self, name: &str) -> String {
        format!("\"{}\".\"{}\"", self.schema, name)
    }
}

/// Run-scoped harness: one container + the real `DbRegistry`.
///
/// `registry` is `Arc` so spawned race participants can share the same
/// resolve/pool state — matching production fan-out (many request tasks over
/// one registry).
pub struct FinanceHarness {
    pub container: ContainerAsync<Postgres>,
    pub base_url: String,
    pub host: String,
    pub port: u16,
    pub catalog_db: String,
    pub pool_db: String,
    pub registry: Arc<DbRegistry>,
    /// Unique per boot — prefixes every schema/database the run creates.
    pub run_id: String,
    seq: AtomicUsize,
}

impl FinanceHarness {
    /// Boot the harness. `None` only when `SKIP_DOCKER_TESTS` opted out;
    /// otherwise a missing engine panics at the gate (see `docker` module).
    pub async fn boot(test_name: &str) -> Option<FinanceHarness> {
        match require_docker(test_name).await {
            DockerGate::Ready => {}
            DockerGate::Skipped => return None,
        }
        let (container, base_url, host, port_raw) = start_postgres().await;
        let port: u16 = port_raw.parse().expect("container port parses");
        let run_id = short_run_id();
        let catalog_db = format!("fin_cat_{run_id}");
        let pool_db = format!("fin_pool_{run_id}");
        create_database(&base_url, &catalog_db).await;
        create_database(&base_url, &pool_db).await;
        let settings = settings_for(&host, port, &catalog_db, &pool_db);
        let registry = DbRegistry::from_settings(&settings)
            .await
            .expect("registry connects");
        bootstrap(&registry)
            .await
            .expect("catalog bootstrap applies");
        Some(FinanceHarness {
            container,
            base_url,
            host,
            port,
            catalog_db,
            pool_db,
            registry: Arc::new(registry),
            run_id,
            seq: AtomicUsize::new(0),
        })
    }

    fn next_seq(&self) -> usize {
        self.seq.fetch_add(1, Ordering::SeqCst)
    }

    /// Run a statement on the catalog database (fixture writes only).
    pub async fn catalog_exec(&self, sql: &str) {
        self.registry
            .catalog
            .execute_unprepared(sql)
            .await
            .expect("catalog statement executes");
    }

    /// Dedicated connection to the tenant-pool database (fixture writes,
    /// assertion reads — schema-qualified names only).
    pub async fn pool_conn(&self) -> DatabaseConnection {
        self.registry
            .dedicated_tenant_pool_connection()
            .await
            .expect("dedicated pool connection")
    }

    /// Provision an isolated STARTUP_POOL tenant through the real
    /// provisioning path.
    pub async fn pool_tenant(&self, label: &str) -> TenantFixture {
        let seq = self.next_seq();
        let tenant_id = Uuid::new_v4();
        let schema = format!("fin_t_{}_{}", self.run_id, seq);
        self.catalog_exec(&format!(
            "INSERT INTO global_catalog.tenants \
             (id, name, tier, db_connection_string, target_schema_name) \
             VALUES ('{tenant_id}', '{label}-{seq}', 'STARTUP_POOL', NULL, '{schema}')"
        ))
        .await;
        let provisioned = provision_startup_pool_tenant(&self.registry, tenant_id, &schema)
            .await
            .expect("pool tenant provisions");
        assert!(provisioned.success, "provision succeeded: {provisioned:?}");
        TenantFixture {
            tenant_id,
            label: label.to_string(),
            kind: TenantKind::Pool,
            schema,
            dsn: None,
        }
    }

    /// Catalog row exists (status PROVISIONING) but the schema is never
    /// created — the deliberately half-created fixture used to prove the
    /// harness surfaces broken state as failure, not a vacuous pass.
    pub async fn unprovisioned_tenant(&self, label: &str) -> TenantFixture {
        let seq = self.next_seq();
        let tenant_id = Uuid::new_v4();
        let schema = format!("fin_u_{}_{}", self.run_id, seq);
        self.catalog_exec(&format!(
            "INSERT INTO global_catalog.tenants \
             (id, name, tier, db_connection_string, target_schema_name, status) \
             VALUES ('{tenant_id}', '{label}-{seq}', 'STARTUP_POOL', NULL, '{schema}', 'PROVISIONING')"
        ))
        .await;
        TenantFixture {
            tenant_id,
            label: label.to_string(),
            kind: TenantKind::Pool,
            schema,
            dsn: None,
        }
    }

    /// Provision an isolated ENTERPRISE_SILO tenant: own database on the same
    /// container, `tenant_template` applied into `public`, routed by DSN.
    pub async fn silo_tenant(&self, label: &str) -> TenantFixture {
        let seq = self.next_seq();
        let db = format!("fin_silo_{}_{}", self.run_id, seq);
        create_database(&self.base_url, &db).await;
        let dsn = format!(
            "postgres://postgres:postgres@{}:{}/{}",
            self.host, self.port, db
        );
        let tenant_id = Uuid::new_v4();
        self.catalog_exec(&format!(
            "INSERT INTO global_catalog.tenants \
             (id, name, tier, db_connection_string, target_schema_name) \
             VALUES ('{tenant_id}', '{label}-{seq}', 'ENTERPRISE_SILO', '{dsn}', 'public')"
        ))
        .await;
        let conn = self.registry.silo(&dsn).await.expect("silo connects");
        apply_tenant_template(&conn, "public")
            .await
            .expect("silo template applies");
        TenantFixture {
            tenant_id,
            label: label.to_string(),
            kind: TenantKind::Silo,
            schema: "public".to_string(),
            dsn: Some(dsn),
        }
    }

    /// Explicit cleanup: drop the catalog row and (pool tenants) the schema.
    /// Containers are ephemeral, so this exists to prove fixtures *can* leave
    /// nothing behind — teardown is part of the repeatable-fixture contract.
    pub async fn teardown_tenant(&self, fixture: &TenantFixture) {
        self.catalog_exec(&format!(
            "DELETE FROM global_catalog.tenants WHERE id = '{}'",
            fixture.tenant_id
        ))
        .await;
        if fixture.kind == TenantKind::Pool {
            let conn = self.pool_conn().await;
            conn.execute_unprepared(&format!(
                "DROP SCHEMA IF EXISTS \"{}\" CASCADE",
                fixture.schema
            ))
            .await
            .expect("schema drop executes");
        }
    }

    /// Begin a transaction on the fixture's own backend connection — the
    /// same scoping as `with_tenant_connection` (transaction-local
    /// `SET LOCAL search_path` for pool, dedicated connection for silo).
    /// Each call uses a dedicated connection so one [`HarnessTx`] is exactly
    /// one PostgreSQL backend: required for `pg_terminate_backend` and
    /// lock-visibility failpoints.
    pub async fn begin_tx(&self, fixture: &TenantFixture) -> HarnessTx {
        match fixture.kind {
            TenantKind::Pool => {
                let conn = self
                    .registry
                    .dedicated_tenant_pool_connection()
                    .await
                    .expect("dedicated pool connection");
                HarnessTx::begin_scoped(&conn, &fixture.schema)
                    .await
                    .expect("scoped tx begins")
            }
            TenantKind::Silo => {
                let conn = self
                    .registry
                    .silo(fixture.dsn.as_deref().expect("silo dsn"))
                    .await
                    .expect("silo connection");
                HarnessTx::begin(&conn).await.expect("silo tx begins")
            }
        }
    }

    /// Run `f` inside one tenant-scoped transaction through the REAL routing
    /// path (`resolve_target` → `with_tenant_connection`): commits on `Ok`,
    /// rolls back on `Err`.
    pub async fn scoped<T, E, F>(&self, fixture: &TenantFixture, f: F) -> Result<T, E>
    where
        T: 'static,
        E: From<PersistenceError>,
        F: for<'c> FnOnce(
            &'c DatabaseTransaction,
        ) -> Pin<Box<dyn Future<Output = Result<T, E>> + Send + 'c>>,
    {
        let target = resolve_target(&self.registry, &fixture.ctx("harness"))
            .await
            .map_err(E::from)?;
        with_tenant_connection(&self.registry, target, f).await
    }

    /// Dispose the registry's pools. No-op when race participants still hold
    /// `Arc` clones — the container is destroyed with the harness either way.
    pub async fn shutdown(self) {
        if let Ok(registry) = Arc::try_unwrap(self.registry) {
            registry.dispose_all().await;
        }
    }
}

/// One open transaction on its own backend — the unit races, failpoints, and
/// staged hooks drive. Pool transactions are schema-scoped (`SET LOCAL
/// search_path`); silo transactions run on the dedicated silo connection.
pub struct HarnessTx {
    /// The dedicated connection this transaction runs on (kept alive for
    /// the transaction's lifetime — dropping it aborts the tx).
    pub conn: DatabaseConnection,
    pub tx: DatabaseTransaction,
    /// `pg_backend_pid()` — targets for `pg_terminate_backend` failpoints.
    pub pid: i32,
}

impl HarnessTx {
    /// Begin a transaction scoped to `schema` (pool semantics).
    pub async fn begin_scoped(conn: &DatabaseConnection, schema: &str) -> Result<Self, DbErr> {
        let tx = conn.begin().await?;
        tx.execute_unprepared(&format!("SET LOCAL search_path TO \"{schema}\""))
            .await?;
        let pid = backend_pid(&tx).await?;
        Ok(Self {
            conn: conn.clone(),
            tx,
            pid,
        })
    }

    /// Begin a transaction on a dedicated connection with its default
    /// search_path (silo semantics — template lives in `public`).
    pub async fn begin(conn: &DatabaseConnection) -> Result<Self, DbErr> {
        let tx = conn.begin().await?;
        let pid = backend_pid(&tx).await?;
        Ok(Self {
            conn: conn.clone(),
            tx,
            pid,
        })
    }

    pub async fn exec(&self, sql: &str) -> Result<(), DbErr> {
        self.tx.execute_unprepared(sql).await.map(|_| ())
    }

    pub async fn commit(self) -> Result<(), DbErr> {
        self.tx.commit().await
    }

    pub async fn rollback(self) -> Result<(), DbErr> {
        self.tx.rollback().await
    }
}

/// `pg_backend_pid()` for a live transaction's backend.
pub async fn backend_pid(tx: &DatabaseTransaction) -> Result<i32, DbErr> {
    let row = tx
        .query_one(Statement::from_string(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT pg_backend_pid()::int AS pid".to_string(),
        ))
        .await?
        .ok_or_else(|| DbErr::Custom("pg_backend_pid returned no row".into()))?;
    row.try_get("", "pid")
}

/// Run-scoped unique id (8 lowercase hex chars — always a safe identifier
/// fragment).
fn short_run_id() -> String {
    Uuid::new_v4().simple().to_string()[..8].to_string()
}
