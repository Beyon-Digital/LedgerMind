//! The local workspace's books.
//!
//! The local tenant is created by the database bootstrap, not by company
//! provisioning, so this does on every start what provisioning does once: the
//! entity profile, starter chart, primary book and fiscal calendar, then the
//! numbering series and posting accounts.

use sea_orm::{ConnectionTrait, DatabaseTransaction, TransactionTrait};
use uuid::Uuid;

use crate::db::DbRegistry;
use crate::finance::identity::seed::{self, EntityProfileSeed};
use crate::finance::identity::types::IdentityError;
use crate::finance::identity::{ddl, defaults, ids, map_existing_tenant};
use crate::workspaces::{sql, Preferences};

/// Open the books if they are not open and return the legal entity's id.
pub async fn open(registry: &DbRegistry, tenant_id: Uuid) -> Result<Uuid, IdentityError> {
    let tenant = registry
        .catalog
        .query_one(sql(
            "SELECT name, target_schema_name FROM global_catalog.tenants WHERE id=$1",
            vec![tenant_id.into()],
        ))
        .await?
        .ok_or_else(|| IdentityError::dependency("local tenant row missing"))?;
    let name: String = tenant.try_get("", "name")?;
    let schema: String = tenant.try_get("", "target_schema_name")?;
    let safe = crate::identifiers::assert_safe_schema_name(&schema)
        .map_err(|_| IdentityError::dependency("local schema name rejected"))?;
    let conn = registry.dedicated_tenant_pool_connection().await?;
    let tx = conn.begin().await?;
    tx.execute_unprepared(&format!("SET LOCAL search_path TO \"{safe}\", public"))
        .await?;
    tx.execute_unprepared(ddl::TENANT_DDL).await?;
    // The bootstrap seed schema carries no `workspace_preferences` row. The
    // desktop workspace is Indian, whose financial year starts in April.
    tx.execute_unprepared(
        "INSERT INTO workspace_preferences \
         (base_currency,country,fiscal_year_start_month,business_type) \
         VALUES ('INR','IN',4,'service') ON CONFLICT (singleton) DO NOTHING",
    )
    .await?;
    if needs_books(&tx, tenant_id).await? {
        // Earlier versions wrote January without asking. No books depend on it
        // yet; a year the person saved in Settings (version above 0) stays.
        tx.execute_unprepared(
            "UPDATE workspace_preferences SET fiscal_year_start_month = 4 \
             WHERE country = 'IN' AND fiscal_year_start_month = 1 AND version = 0",
        )
        .await?;
        seed_books(&tx, tenant_id, &name).await?;
    }
    tx.commit().await?;

    let mapped = map_existing_tenant(registry, tenant_id).await?;
    // Best effort, as for every workspace: the next start tries again.
    if let Err(error) = defaults::apply(registry, tenant_id).await {
        tracing::warn!(%error, "local workspace defaults were not applied");
    }
    Ok(mapped.entity_id)
}

/// A new install has no profile. Earlier versions mapped it as a legacy tenant
/// and stopped there; such an install gets its books too, unless something was
/// posted the legacy way, which only the migration pipeline may carry over.
async fn needs_books(tx: &DatabaseTransaction, tenant_id: Uuid) -> Result<bool, IdentityError> {
    let Some(row) = tx
        .query_one(sql(
            "SELECT migration_state, \
               EXISTS (SELECT 1 FROM books WHERE entity_id = $1) AS has_book, \
               EXISTS (SELECT 1 FROM projected_ledger_entries) AS has_postings \
             FROM legal_entity_profile WHERE entity_id = $1",
            vec![ids::legacy_entity_id(tenant_id).into()],
        ))
        .await?
    else {
        return Ok(true);
    };
    let state: String = row.try_get("", "migration_state")?;
    if state != "MAPPED" || row.try_get::<bool>("", "has_book")? {
        return Ok(false);
    }
    if row.try_get::<bool>("", "has_postings")? {
        tracing::warn!("local workspace has legacy postings and no book: not opening one");
        return Ok(false);
    }
    Ok(true)
}

async fn seed_books(
    tx: &DatabaseTransaction,
    tenant_id: Uuid,
    name: &str,
) -> Result<(), IdentityError> {
    let row = tx
        .query_one(sql(
            "SELECT base_currency, country, fiscal_year_start_month, business_type \
             FROM workspace_preferences WHERE singleton = TRUE",
            vec![],
        ))
        .await?
        .ok_or_else(|| IdentityError::dependency("local preferences missing"))?;
    let preferences = Preferences {
        base_currency: row.try_get("", "base_currency")?,
        country: row.try_get("", "country")?,
        fiscal_year_start_month: row.try_get("", "fiscal_year_start_month")?,
        business_type: row.try_get("", "business_type")?,
    };
    let entity_id = ids::legacy_entity_id(tenant_id);
    let profile = EntityProfileSeed {
        entity_id,
        organization_id: ids::legacy_organization_id(tenant_id),
        display_name: name,
        accounting_timezone: "UTC",
        migration_state: "SEEDED",
    };
    // An install mapped earlier already has a profile row the seed keeps.
    tx.execute(sql(
        "UPDATE legal_entity_profile SET migration_state = 'SEEDED' \
         WHERE entity_id = $1 AND migration_state = 'MAPPED'",
        vec![entity_id.into()],
    ))
    .await?;
    seed::seed_tenant_context(tx, &profile, &preferences, tenant_id, chrono::Utc::now()).await
}
