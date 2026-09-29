//! Tier-driven tenant connection routing (the data-plane isolation boundary).
//!
//! Port of `finops_api.db.connection_resolver`. Given a validated
//! [`TenantContext`], [`resolve_target`] reads the tenant's row from the
//! Global Catalog and derives the target **solely** from that stored row's
//! `tier` and routing fields plus `ctx.tenant_id` — no other client-supplied
//! value influences the destination (Requirement 6.4).
//!
//! [`with_tenant_connection`] then yields a transaction scoped to exactly that
//! tenant's storage: for STARTUP_POOL tenants a transaction-local `SET LOCAL
//! search_path` resolves every unqualified template name into the tenant's own
//! schema (pool connections are shared across tenants, so session-level `SET`
//! would be a cross-tenant leak); for ENTERPRISE_SILO tenants the dedicated
//! cached connection runs in its own database.

use std::future::Future;
use std::pin::Pin;

use sea_orm::{
    ConnectionTrait, DatabaseConnection, DatabaseTransaction, Statement, TransactionTrait,
};
use uuid::Uuid;

use crate::auth::TenantContext;
use crate::db::registry::DbRegistry;
use crate::errors::{PersistenceError, SiloRoutingError, TenantResolutionError};
use crate::identifiers::assert_safe_schema_name;

// STARTUP_POOL is the implicit default branch: any tier other than
// ENTERPRISE_SILO routes to the shared pool.
const ENTERPRISE_SILO: &str = "ENTERPRISE_SILO";

/// The resolved routing target for a tenant.
#[derive(Debug, Clone)]
pub enum Target {
    /// Shared pool + the validated schema unqualified names resolve into.
    Pool { schema: String },
    /// Dedicated silo database connection (template tables live in `public`).
    Silo(DatabaseConnection),
}

/// Read the stored catalog row for `ctx.tenant_id` and derive the target.
pub async fn resolve_target(
    registry: &DbRegistry,
    ctx: &TenantContext,
) -> Result<Target, PersistenceError> {
    // A non-UUID id can match no catalog row — indistinguishable from an
    // unknown tenant (Requirement 6.3).
    let tenant_uuid: Uuid = ctx.tenant_id.parse().map_err(|_| {
        PersistenceError::TenantResolution(TenantResolutionError::new(&ctx.tenant_id))
    })?;

    // TTL-bounded cache on the trusted catalog row — repeated scoped() calls
    // within a request (and across short request bursts) stop re-SELECTing
    // the tenants table. The row itself is ALWAYS catalog-sourced.
    let row = match registry.resolved_row(&tenant_uuid) {
        Some(row) => row,
        None => {
            let fetch_started = std::time::Instant::now();
            let fetched = crate::db::observe::query_one_on(
                &registry.catalog,
                Statement::from_sql_and_values(
                    sea_orm::DatabaseBackend::Postgres,
                    "SELECT tier::text AS tier, db_connection_string, target_schema_name \
                     FROM global_catalog.tenants WHERE id = $1::uuid",
                    [tenant_uuid.to_string().into()],
                ),
            )
            .await
            .map_err(db_err)?
            .ok_or_else(|| {
                PersistenceError::TenantResolution(TenantResolutionError::new(&ctx.tenant_id))
            })?;
            let row = crate::db::registry::ResolvedRow {
                tier: fetched.try_get("", "tier").map_err(db_err)?,
                db_connection_string: fetched
                    .try_get("", "db_connection_string")
                    .map_err(db_err)?,
                target_schema_name: fetched.try_get("", "target_schema_name").map_err(db_err)?,
            };
            registry.cache_resolved_row(tenant_uuid, row.clone(), fetch_started);
            row
        }
    };

    let tier = row.tier;
    let db_connection_string = row.db_connection_string;
    let target_schema_name = row.target_schema_name;

    if tier == ENTERPRISE_SILO {
        // A misconfigured silo must refuse to fall back to the shared pool.
        let dsn = db_connection_string.unwrap_or_default();
        if dsn.trim().is_empty() {
            return Err(PersistenceError::SiloRouting(SiloRoutingError::new(
                &ctx.tenant_id,
            )));
        }
        let conn = registry.silo(&dsn).await.map_err(db_err)?;
        return Ok(Target::Silo(conn));
    }

    // STARTUP_POOL (the default): validate the schema name at the single
    // injection gate before it can reach any SQL interpolation.
    let safe_schema = assert_safe_schema_name(&target_schema_name).map_err(|e| {
        PersistenceError::Config(crate::errors::PersistenceConfigError::new(format!(
            "unsafe target_schema_name for tenant {tenant_uuid}: {e}"
        )))
    })?;
    Ok(Target::Pool {
        schema: safe_schema.to_string(),
    })
}

/// Run `f` with a transaction scoped to the target's tenant storage.
///
/// The transaction commits when `f` returns `Ok`; any error rolls it back so a
/// partial write never survives (Requirement 8.5 atomicity depends on this).
/// Generic over the caller's error type so copilot store flows can thread
/// domain errors through the same scoping mechanics.
pub async fn with_tenant_connection<T, E, F>(
    registry: &DbRegistry,
    target: Target,
    f: F,
) -> Result<T, E>
where
    T: 'static,
    E: From<PersistenceError>,
    F: for<'c> FnOnce(
        &'c DatabaseTransaction,
    ) -> Pin<Box<dyn Future<Output = Result<T, E>> + Send + 'c>>,
{
    match target {
        Target::Pool { schema } => {
            let tx = registry
                .tenant_pool
                .begin()
                .await
                .map_err(|e| E::from(db_err(e)))?;
            // Transaction-local scoping only: pools are shared across tenants.
            tx.execute_unprepared(&format!("SET LOCAL search_path TO \"{schema}\""))
                .await
                .map_err(|e| E::from(db_err(e)))?;
            let result = f(&tx).await?;
            tx.commit().await.map_err(|e| E::from(db_err(e)))?;
            Ok(result)
        }
        Target::Silo(conn) => {
            let tx = conn.begin().await.map_err(|e| E::from(db_err(e)))?;
            let result = f(&tx).await?;
            tx.commit().await.map_err(|e| E::from(db_err(e)))?;
            Ok(result)
        }
    }
}

pub(crate) fn db_err(e: sea_orm::DbErr) -> PersistenceError {
    PersistenceError::Storage(e.to_string())
}
