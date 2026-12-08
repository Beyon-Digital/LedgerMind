//! Bootstrap_Routine — bring an empty environment to a resolvable seed state.
//!
//! Port of `finops_api.db.provisioning.bootstrap`: three ordered, idempotent
//! steps — (1) apply the `global_catalog` set, (2) ensure exactly one seed
//! STARTUP_POOL tenant row exists (lookup-before-insert), (3) provision that
//! tenant's pool schema + template. After a successful run the seed tenant is
//! resolvable by the router using a TenantContext carrying its id.

use sea_orm::{ConnectionTrait, DatabaseConnection, Statement};
use sea_orm_migration::MigratorTrait;
use uuid::Uuid;

use crate::db::provision::provision_startup_pool_tenant;
use crate::db::registry::DbRegistry;
use crate::errors::PersistenceError;

/// The schema provisioned for the seed tenant. Stable across runs so a
/// re-bootstrap recognizes and reuses it.
pub const SEED_SCHEMA: &str = "tenant_bootstrap_seed";

/// The human-readable catalog name recorded for the seed tenant.
const SEED_TENANT_NAME: &str = "Seed Tenant";

/// The outcome of one bootstrap run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BootstrapResult {
    pub success: bool,
    pub tenant_id: Uuid,
    /// The provisioned seed schema (equal to the row's target_schema_name).
    pub schema_name: String,
    /// True iff this run inserted the seed tenants row.
    pub created: bool,
}

/// Apply the global_catalog set on a dedicated connection.
async fn upgrade_global_catalog(registry: &DbRegistry) -> Result<(), PersistenceError> {
    let dedicated: DatabaseConnection = registry
        .dedicated_catalog_connection()
        .await
        .map_err(crate::db::routing::db_err)?;
    global_catalog_migration::Migrator::up(&dedicated, None)
        .await
        .map_err(|e| PersistenceError::Storage(format!("catalog migration failed: {e}")))?;
    Ok(())
}

/// Apply the tenant template to every pool workspace's schema. The migrator
/// applies only pending revisions and is a no-op at head, so this is cheap on a
/// normal start. A workspace that fails is logged and skipped, never blocking
/// startup; the next start tries it again. Two processes starting together may
/// race on a workspace: the loser's insert of the version row fails and is
/// logged, and the revision itself is idempotent SQL.
pub async fn upgrade_tenant_schemas(registry: &DbRegistry) {
    let rows = match registry
        .catalog
        .query_all(Statement::from_string(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT target_schema_name FROM global_catalog.tenants \
             WHERE db_connection_string IS NULL AND target_schema_name IS NOT NULL \
             ORDER BY target_schema_name"
                .to_string(),
        ))
        .await
    {
        Ok(rows) => rows,
        Err(error) => {
            tracing::warn!(%error, "tenant schema upgrade: could not list workspaces");
            return;
        }
    };
    let conn = match registry.dedicated_tenant_pool_connection().await {
        Ok(conn) => conn,
        Err(error) => {
            tracing::warn!(%error, "tenant schema upgrade: no tenant pool connection");
            return;
        }
    };
    for row in rows {
        let Ok(schema) = row.try_get::<String>("", "target_schema_name") else {
            continue;
        };
        let exists = conn
            .query_one(Statement::from_sql_and_values(
                sea_orm::DatabaseBackend::Postgres,
                "SELECT 1 AS one FROM information_schema.schemata WHERE schema_name = $1",
                [schema.clone().into()],
            ))
            .await
            .ok()
            .flatten()
            .is_some();
        if !exists {
            continue;
        }
        if let Err(error) = crate::db::provisioner::apply_tenant_template(&conn, &schema).await {
            tracing::warn!(%schema, %error, "tenant schema upgrade failed; will retry next start");
        }
    }
}

/// Run the full bootstrap; every step is a success no-op when already done.
pub async fn bootstrap(registry: &DbRegistry) -> Result<BootstrapResult, PersistenceError> {
    // Step 1 — catalog migrations (idempotent).
    upgrade_global_catalog(registry).await?;

    // Step 2 — seed tenant row, lookup BEFORE insert so a re-run never
    // duplicates it.
    let existing = registry
        .catalog
        .query_one(Statement::from_string(
            sea_orm::DatabaseBackend::Postgres,
            format!(
                "SELECT id::text AS id FROM global_catalog.tenants WHERE name = '{SEED_TENANT_NAME}' LIMIT 1"
            ),
        ))
        .await
        .map_err(crate::db::routing::db_err)?;

    let (tenant_id, created) = match existing {
        Some(row) => {
            let raw: String = row.try_get("", "id").map_err(crate::db::routing::db_err)?;
            (
                Uuid::parse_str(&raw).map_err(|e| PersistenceError::Storage(e.to_string()))?,
                false,
            )
        }
        None => {
            let new_id = Uuid::new_v4();
            registry
                .catalog
                .execute(Statement::from_sql_and_values(
                    sea_orm::DatabaseBackend::Postgres,
                    "INSERT INTO global_catalog.tenants \
                     (id, name, tier, db_connection_string, target_schema_name, region) \
                     VALUES ($1::uuid, $2, 'STARTUP_POOL', NULL, $3, 'eastus2')",
                    [
                        new_id.to_string().into(),
                        SEED_TENANT_NAME.into(),
                        SEED_SCHEMA.into(),
                    ],
                ))
                .await
                .map_err(crate::db::routing::db_err)?;
            (new_id, true)
        }
    };

    // Step 3 — provision storage for the seed tenant (idempotent).
    let provisioned = provision_startup_pool_tenant(registry, tenant_id, SEED_SCHEMA).await?;

    // Step 4 — bring every other workspace's schema to the template head, so a
    // migration added after a workspace was created reaches it (best effort).
    upgrade_tenant_schemas(registry).await;

    // Step 5 — canonical workspaces get whatever numbering series and posting
    // accounts they are missing (best effort; nothing of theirs is changed).
    crate::finance::identity::defaults::sweep(registry).await;

    Ok(BootstrapResult {
        success: provisioned.success,
        tenant_id,
        schema_name: SEED_SCHEMA.to_string(),
        created,
    })
}
