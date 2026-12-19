//! The workspaces on this computer.
//!
//! The boot workspace is always first (it is the active one for a new session).
//! Any further workspace is a tenant the local person owns, created through the
//! canonical provision-company command with its own country, currency and
//! fiscal year. Each shows as `storage: "local"`: its books never leave this
//! computer.

use sea_orm::{ConnectionTrait, DbErr, Statement};
use uuid::Uuid;

use super::LocalContext;
use crate::db::DbRegistry;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalWorkspace {
    pub tenant_id: String,
    pub schema_name: String,
    pub label: String,
    pub scopes: Vec<String>,
}

impl LocalWorkspace {
    fn boot(local: &LocalContext) -> LocalWorkspace {
        LocalWorkspace {
            tenant_id: local.tenant_id.clone(),
            schema_name: local.schema_name.clone(),
            label: local.tenant_label.clone(),
            scopes: local.scopes.clone(),
        }
    }
}

/// Every workspace on this computer: the boot workspace, then the person's
/// others in the order they were created.
pub async fn list(
    registry: &DbRegistry,
    local: &LocalContext,
) -> Result<Vec<LocalWorkspace>, DbErr> {
    let mut all = vec![LocalWorkspace::boot(local)];
    let Ok(user) = Uuid::parse_str(&local.user_id) else {
        return Ok(all);
    };
    let rows = registry
        .catalog
        .query_all(Statement::from_sql_and_values(
            sea_orm::DbBackend::Postgres,
            "SELECT ta.tenant_id::text AS tenant_id, t.target_schema_name, t.name, ta.granted_scopes \
             FROM global_catalog.tenant_assignments ta \
             JOIN global_catalog.tenants t ON t.id = ta.tenant_id \
             WHERE ta.user_id = $1::uuid AND t.status = 'ACTIVE' AND ta.tenant_id::text <> $2 \
             ORDER BY ta.created_at ASC, ta.tenant_id ASC",
            vec![user.to_string().into(), local.tenant_id.clone().into()],
        ))
        .await?;
    for row in rows {
        all.push(LocalWorkspace {
            tenant_id: row.try_get("", "tenant_id")?,
            schema_name: row.try_get("", "target_schema_name")?,
            label: row.try_get("", "name")?,
            scopes: row.try_get("", "granted_scopes")?,
        });
    }
    Ok(all)
}

/// [`list`], or just the boot workspace when the catalog cannot answer.
pub async fn list_or_boot(
    registry: Option<&DbRegistry>,
    local: &LocalContext,
) -> Vec<LocalWorkspace> {
    let Some(registry) = registry else {
        return vec![LocalWorkspace::boot(local)];
    };
    match list(registry, local).await {
        Ok(all) => all,
        Err(error) => {
            tracing::warn!(%error, "local workspace list unavailable; showing the default one");
            vec![LocalWorkspace::boot(local)]
        }
    }
}
