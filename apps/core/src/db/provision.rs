//! Schema_Provisioner — the control plane creating tenant storage.
//!
//! Port of `finops_api.db.provisioning.schema_provisioner` (startup-pool path;
//! the silo path is routing-only in this platform phase). Ordering discipline
//! preserved: the schema and template are fully established **before** any
//! catalog write marks the tenant provisioned; a partial failure leaves the
//! tenant unmarked (Requirement 12.4).

use sea_orm::ConnectionTrait;
use uuid::Uuid;

use crate::db::registry::DbRegistry;
use crate::errors::PersistenceError;
use crate::identifiers::assert_safe_schema_name;

/// The total outcome of one provisioning attempt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProvisionResult {
    pub success: bool,
    pub tenant_id: Uuid,
    /// Pool schema name for STARTUP_POOL tenants.
    pub schema_name: Option<String>,
    /// Human-readable outcome description (success detail or failure reason).
    pub detail: String,
}

/// Create the tenant's pool schema, apply the template into it, then mark the
/// catalog row provisioned. Re-invoking a fully provisioned target is a
/// success no-op because every step is idempotent.
pub async fn provision_startup_pool_tenant(
    registry: &DbRegistry,
    tenant_id: Uuid,
    requested_schema: &str,
) -> Result<ProvisionResult, PersistenceError> {
    let schema = assert_safe_schema_name(requested_schema)
        .map_err(|e| PersistenceError::Storage(format!("unsafe target_schema_name: {e}")))?
        .to_string();

    // Steps 1+2 on a dedicated connection: CREATE SCHEMA IF NOT EXISTS plus
    // the template set (both idempotent). The dedicated handle keeps the
    // session-level search_path private.
    let dedicated = registry
        .dedicated_tenant_pool_connection()
        .await
        .map_err(crate::db::routing::db_err)?;
    dedicated
        .execute_unprepared(&format!("CREATE SCHEMA IF NOT EXISTS \"{schema}\""))
        .await
        .map_err(crate::db::routing::db_err)?;
    crate::db::provisioner::apply_tenant_template(&dedicated, &schema)
        .await
        .map_err(|e| PersistenceError::Storage(format!("template apply failed: {e}")))?;

    // Step 3 — the ONLY catalog write, strictly after storage exists. Both
    // interpolated values are pre-validated (grammar-checked identifier and a
    // parsed UUID), so this string form carries no injection vector.
    registry
        .catalog
        .execute_unprepared(&format!(
            "UPDATE global_catalog.tenants SET target_schema_name = '{schema}' \
             WHERE id = '{tenant_id}'"
        ))
        .await
        .map_err(|e| PersistenceError::Storage(format!("catalog provisioning mark failed: {e}")))?;

    // The routing cache may hold a row from BEFORE provisioning marked the
    // schema — drop it so the next resolve re-reads the catalog.
    registry.invalidate_resolved_row(&tenant_id);

    Ok(ProvisionResult {
        success: true,
        tenant_id,
        schema_name: Some(schema),
        detail: "schema created/verified and template at head".to_string(),
    })
}
