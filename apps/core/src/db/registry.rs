//! Engine registry — the two base pools plus a bounded per-DSN silo cache.
//!
//! Port of `finops_api.db.config.EngineRegistry`: the catalog and tenant-pool
//! handles are **distinct** (a statement issued on one never executes against
//! the other, Requirement 1.3 of the reference spec), and dedicated
//! ENTERPRISE_SILO connections are built lazily and memoized per DSN so each
//! silo database is reached through exactly one pool (Requirement 6.6).

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use sea_orm::{ConnectOptions, Database, DatabaseConnection, DbErr};
use tracing::debug;
use uuid::Uuid;

use crate::config::Settings;

/// How long a resolved tenant-routing row stays cached. The cache only ever
/// holds CATALOG-SOURCED rows (never a client-supplied schema name); the TTL
/// bounds staleness for admin-driven routing changes while eliminating the
/// one-catalog-SELECT-per-scoped-call fan-out.
const RESOLVE_CACHE_TTL: Duration = Duration::from_secs(30);

/// The catalog row fields `resolve_target` needs — cached per tenant.
#[derive(Debug, Clone)]
pub struct ResolvedRow {
    pub tier: String,
    pub db_connection_string: Option<String>,
    pub target_schema_name: String,
}

/// The two base pools plus the bounded silo cache.
pub struct DbRegistry {
    /// Global Catalog connection (identity/routing; `global_catalog` schema).
    pub catalog: DatabaseConnection,
    /// Tenant Storage Pool connection (schema-per-tenant STARTUP_POOL data).
    pub tenant_pool: DatabaseConnection,
    /// Original URLs — provisioning/bootstrap build **dedicated single-
    /// connection** handles from these for migration application, so session
    /// state (`search_path`) can never leak through shared pools.
    catalog_url: String,
    tenant_pool_url: String,
    silos: Mutex<HashMap<String, DatabaseConnection>>,
    /// tenant_id → catalog routing row (TTL-bounded; see RESOLVE_CACHE_TTL).
    resolve_cache: Mutex<HashMap<Uuid, (Instant, ResolvedRow)>>,
    /// tenant_id → last invalidation time. A catalog read that STARTED before
    /// an invalidation must never write the cache — it would resurrect the
    /// pre-invalidation row until the TTL expired.
    resolve_invalidated_at: Mutex<HashMap<Uuid, Instant>>,
}

impl DbRegistry {
    /// Build both pools fail-fast from already-validated settings.
    ///
    /// `Settings::from_env` validated *both* targets before returning, so by
    /// construction no partially configured registry can exist (Requirement 1.3).
    pub async fn from_settings(settings: &Settings) -> Result<DbRegistry, DbErr> {
        let catalog = connect(&settings.global_catalog.url()).await?;
        let tenant_pool = connect(&settings.tenant_pool.url()).await?;
        debug!("db registry ready: catalog + tenant pool connected");
        Ok(DbRegistry {
            catalog,
            tenant_pool,
            catalog_url: settings.global_catalog.url(),
            tenant_pool_url: settings.tenant_pool.url(),
            silos: Mutex::new(HashMap::new()),
            resolve_cache: Mutex::new(HashMap::new()),
            resolve_invalidated_at: Mutex::new(HashMap::new()),
        })
    }

    /// The cached catalog routing row for a tenant (fresh entries only).
    pub fn resolved_row(&self, tenant_id: &Uuid) -> Option<ResolvedRow> {
        let guard = self.resolve_cache.lock().unwrap();
        match guard.get(tenant_id) {
            Some((at, row)) if at.elapsed() < RESOLVE_CACHE_TTL => Some(row.clone()),
            _ => None,
        }
    }

    /// Drop a cached routing row — call after any catalog write that changes
    /// a tenant's routing fields (e.g. provisioning marks the schema).
    pub fn invalidate_resolved_row(&self, tenant_id: &Uuid) {
        self.resolve_cache.lock().unwrap().remove(tenant_id);
        self.resolve_invalidated_at
            .lock()
            .unwrap()
            .insert(*tenant_id, Instant::now());
    }

    /// Cache a catalog routing row read at `fetched_at`. Skipped when an
    /// invalidation landed after the read began — the row predates it.
    pub fn cache_resolved_row(&self, tenant_id: Uuid, row: ResolvedRow, fetched_at: Instant) {
        if self
            .resolve_invalidated_at
            .lock()
            .unwrap()
            .get(&tenant_id)
            .is_some_and(|invalidated_at| fetched_at < *invalidated_at)
        {
            return;
        }
        let mut guard = self.resolve_cache.lock().unwrap();
        // Bound the map: drop expired entries when the cache grows.
        if guard.len() > 1024 {
            guard.retain(|_, (at, _)| at.elapsed() < RESOLVE_CACHE_TTL);
        }
        guard.insert(tenant_id, (Instant::now(), row));
    }

    /// Return the cached silo connection for a DSN, building it on first use.
    ///
    /// Mirrors `EngineRegistry.silo_engine`: repeated routing to the same silo
    /// reuses one pool. An empty DSN is a caller-contract violation here — the
    /// router raises [`crate::errors::SiloRoutingError`] before reaching this.
    pub async fn silo(&self, db_connection_string: &str) -> Result<DatabaseConnection, DbErr> {
        if let Some(existing) = self.silos.lock().unwrap().get(db_connection_string) {
            return Ok(existing.clone());
        }
        let built = connect(db_connection_string).await?;
        // A racing builder may have won; prefer the cached handle and drop ours.
        let mut guard = self.silos.lock().unwrap();
        match guard.entry(db_connection_string.to_string()) {
            std::collections::hash_map::Entry::Occupied(occupied) => Ok(occupied.get().clone()),
            std::collections::hash_map::Entry::Vacant(vacant) => {
                vacant.insert(built.clone());
                Ok(built)
            }
        }
    }

    /// Open a **dedicated** connection to the catalog database.
    ///
    /// For migration application only: session-level `SET search_path` on this
    /// private connection cannot affect any pooled checkout.
    pub async fn dedicated_catalog_connection(&self) -> Result<DatabaseConnection, DbErr> {
        connect(&self.catalog_url).await
    }

    /// Open a **dedicated** connection to the tenant-pool database.
    pub async fn dedicated_tenant_pool_connection(&self) -> Result<DatabaseConnection, DbErr> {
        connect(&self.tenant_pool_url).await
    }

    /// Dispose every pool (bases + all cached silos).
    ///
    /// sqlx pools close when their handle count reaches zero; dropping the
    /// registry's handles (and clearing the cache) releases every connection.
    pub async fn dispose_all(self) {
        drop(self.catalog);
        drop(self.tenant_pool);
        if let Ok(mut guard) = self.silos.lock() {
            guard.drain();
        }
    }
}

/// Build one pool. SQL echo stays off so credentials/queries never reach logs
/// (parity with `_create_engine(echo=False)`).
async fn connect(url: &str) -> Result<DatabaseConnection, DbErr> {
    let mut options = ConnectOptions::new(url.to_string());
    options.sqlx_logging(false);
    Database::connect(options).await
}
