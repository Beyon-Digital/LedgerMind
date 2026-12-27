//! Legacy tenant → directory mapping (§5.5, ADR-0002).
//!
//! `map_existing_tenant` backfills one existing `tenants` row into the
//! organization/entity directory without touching its data plane: a derived
//! organization, a derived legal entity bound 1:1 to the tenant, an
//! `entity_memberships` mirror of every `tenant_assignments` row (role and
//! scopes preserved verbatim, linked back via `tenant_assignment_id`), and
//! organization memberships that never expand into entity access.
//!
//! Every statement is idempotent against the derived IDs — a re-run or a
//! repair converges on the same rows instead of erroring.

use sea_orm::{ConnectionTrait, TransactionTrait};
use uuid::Uuid;

use crate::db::DbRegistry;
use crate::workspaces::sql;

use super::ddl;
use super::ids;
use super::types::*;

#[derive(Debug)]
pub struct MappingOutcome {
    pub tenant_id: Uuid,
    pub organization_id: Uuid,
    pub entity_id: Uuid,
    /// Tenant-pool schema physically present when the map ran.
    pub schema_present: bool,
    /// The tenant-local `legal_entity_profile` row exists post-run.
    pub profile_seeded: bool,
    /// ACTIVE entity memberships carrying a `tenant_assignment_id` link after
    /// the run (the compat mirror is verified, not assumed).
    pub memberships_mapped: usize,
}

fn map_role_to_organization(tenant_role: &str) -> OrganizationRole {
    if tenant_role == "COMPANY_OWNER" {
        OrganizationRole::Owner
    } else {
        OrganizationRole::Member
    }
}

/// Backfill one existing tenant into the identity directory.
///
/// Catalog writes happen in ONE catalog transaction (schema check is a
/// read-only verification on the pool side — ADR-0007 keeps the commit
/// boundaries honest). A tenant whose schema is missing maps as
/// `PROVISIONING`/inactive — repairable, never partially committed.
pub async fn map_existing_tenant(
    registry: &DbRegistry,
    tenant_id: Uuid,
) -> Result<MappingOutcome, IdentityError> {
    let tenant = registry
        .catalog
        .query_one(sql(
            "SELECT id,name,target_schema_name,status::text AS status, \
                    tier::text AS tier, db_connection_string \
             FROM global_catalog.tenants WHERE id=$1",
            vec![tenant_id.into()],
        ))
        .await?
        .ok_or_else(|| IdentityError::not_found("tenant not found in catalog"))?;
    let name: String = tenant.try_get("", "name")?;
    let schema: String = tenant.try_get("", "target_schema_name")?;
    let tenant_status: String = tenant.try_get("", "status")?;
    let tier: String = tenant.try_get("", "tier")?;
    let dsn: Option<String> = tenant.try_get("", "db_connection_string")?;

    // Resolve the tenant's OWN plane for the read/write probes: an
    // ENTERPRISE_SILO row names a dedicated database (target_schema_name
    // 'public'), and the shared pool has a 'public' schema of its own —
    // checking the pool would satisfy the probe while the silo profile
    // row would be written into pool public (HC10-B finding).
    let plane = if tier == "ENTERPRISE_SILO" {
        match &dsn {
            Some(dsn) => Some(registry.silo(dsn).await?),
            None => None,
        }
    } else {
        Some(registry.dedicated_tenant_pool_connection().await?)
    };

    // Read-only verification on the tenant side: the schema must physically
    // exist before the entity can report ACTIVE.
    let schema_present = match &plane {
        Some(conn) => schema_exists(conn, &schema).await?,
        None => false,
    };
    // Tenant-side half of the map: bring the schema up to the P03 shape and
    // seed legal_entity_profile (migration_state='MAPPED'). A failure here is
    // honest — the entity maps as PROVISIONING and a repair re-run converges.
    let profile_seeded = if schema_present {
        match seed_mapped_profile(plane.as_ref().expect("plane"), tenant_id, &schema, &name).await {
            Ok(done) => done,
            Err(error) => {
                // Honest degradation: the entity maps as PROVISIONING and a
                // repair re-run converges — but the cause must be visible.
                tracing::warn!("identity map: tenant profile seed failed for {tenant_id}: {error}");
                false
            }
        }
    } else {
        false
    };
    let entity_status = if schema_present && profile_seeded && tenant_status == "ACTIVE" {
        "ACTIVE"
    } else {
        "PROVISIONING"
    };

    let organization_id = ids::legacy_organization_id(tenant_id);
    let entity_id = ids::legacy_entity_id(tenant_id);

    let tx = registry.catalog.begin().await?;
    // Re-read the directory inside the tx: a concurrent or earlier map may
    // already own this tenant — adopt its IDs rather than colliding.
    let bound = tx
        .query_one(sql(
            "SELECT entity_id,organization_id,status::text AS status \
             FROM global_catalog.legal_entity_directory WHERE tenant_id=$1",
            vec![tenant_id.into()],
        ))
        .await?;
    let (organization_id, entity_id) = match &bound {
        Some(row) => (
            row.try_get::<Uuid>("", "organization_id")?,
            row.try_get::<Uuid>("", "entity_id")?,
        ),
        None => (organization_id, entity_id),
    };
    tx.execute(sql(
        "INSERT INTO global_catalog.organizations (id,name) VALUES ($1,$2) \
         ON CONFLICT (id) DO NOTHING",
        vec![
            organization_id.into(),
            format!("{name} (organization)").into(),
        ],
    ))
    .await?;
    tx.execute(sql(
        "INSERT INTO global_catalog.legal_entity_directory \
         (entity_id,organization_id,tenant_id,display_name,status) \
         VALUES ($1,$2,$3,$4,$5::global_catalog.entity_status) \
         ON CONFLICT (entity_id) DO NOTHING",
        vec![
            entity_id.into(),
            organization_id.into(),
            tenant_id.into(),
            name.clone().into(),
            entity_status.into(),
        ],
    ))
    .await?;
    // Repair path: a previously PROVISIONING map becomes ACTIVE once the
    // schema exists — but never silently un-suspends an operator action.
    tx.execute(sql(
        "UPDATE global_catalog.legal_entity_directory SET status='ACTIVE',\
         updated_at=NOW() WHERE entity_id=$1 AND status='PROVISIONING' AND $2",
        vec![entity_id.into(), (entity_status == "ACTIVE").into()],
    ))
    .await?;

    // Mirror every tenant assignment into the new model. Role and scopes are
    // copied verbatim — mapping preserves, never widens.
    let assignments = tx
        .query_all(sql(
            "SELECT id,user_id,assigned_role::text AS assigned_role,granted_scopes \
             FROM global_catalog.tenant_assignments WHERE tenant_id=$1 ORDER BY id",
            vec![tenant_id.into()],
        ))
        .await?;
    for assignment in &assignments {
        let assignment_id: Uuid = assignment.try_get("", "id")?;
        let user_id: Uuid = assignment.try_get("", "user_id")?;
        let role: String = assignment.try_get("", "assigned_role")?;
        let scopes: Vec<String> = assignment.try_get("", "granted_scopes")?;
        tx.execute(sql(
            "INSERT INTO global_catalog.entity_memberships \
             (entity_id,user_id,role,granted_scopes,tenant_assignment_id) \
             SELECT $1,$2,$3::global_catalog.user_role,$4,$5 \
             WHERE NOT EXISTS (SELECT 1 FROM global_catalog.entity_memberships \
                               WHERE entity_id=$1 AND user_id=$2)",
            vec![
                entity_id.into(),
                user_id.into(),
                role.clone().into(),
                scopes.into(),
                assignment_id.into(),
            ],
        ))
        .await?;
        // Organization membership is grouped, not granted: OWNER maps to
        // ORGANIZATION_OWNER, every other role to ORGANIZATION_MEMBER — and
        // neither grants entity access on its own.
        let org_role = map_role_to_organization(&role);
        tx.execute(sql(
            "INSERT INTO global_catalog.organization_memberships (organization_id,user_id,role) \
             VALUES ($1,$2,$3::global_catalog.organization_role) \
             ON CONFLICT (organization_id,user_id) DO NOTHING",
            vec![
                organization_id.into(),
                user_id.into(),
                org_role.as_str().into(),
            ],
        ))
        .await?;
    }
    tx.commit().await?;

    // Verified count of live mirrors (post-commit read).
    let mapped = registry
        .catalog
        .query_one(sql(
            "SELECT COUNT(*)::bigint AS n FROM global_catalog.entity_memberships \
             WHERE entity_id=$1 AND status='ACTIVE' AND tenant_assignment_id IS NOT NULL",
            vec![entity_id.into()],
        ))
        .await?
        .ok_or_else(|| IdentityError::dependency("membership count unreadable"))?;
    let memberships_mapped: i64 = mapped.try_get("", "n")?;
    Ok(MappingOutcome {
        tenant_id,
        organization_id,
        entity_id,
        schema_present,
        profile_seeded,
        memberships_mapped: memberships_mapped as usize,
    })
}

/// Reconcile the compat mirror for one entity: every ACTIVE user membership
/// gets a `tenant_assignments` row (recovered if deleted) carrying the same
/// role/scopes; memberships marked ENDED have theirs removed. Returns the
/// number of memberships reconciled — the explicit repair step behind
/// MAPPING_VERIFIED.
pub async fn sync_membership_mappings(
    registry: &DbRegistry,
    entity_id: Uuid,
) -> Result<usize, IdentityError> {
    let entity = super::directory::entity(registry, entity_id).await?;
    let tx = registry.catalog.begin().await?;
    tx.execute(sql(
        "INSERT INTO global_catalog.tenant_assignments (user_id,tenant_id,assigned_role,granted_scopes) \
         SELECT m.user_id,$2,m.role,m.granted_scopes \
         FROM global_catalog.entity_memberships m \
         WHERE m.entity_id=$1 AND m.user_id IS NOT NULL AND m.status='ACTIVE' \
         ON CONFLICT (user_id,tenant_id) DO UPDATE \
         SET assigned_role=EXCLUDED.assigned_role, granted_scopes=EXCLUDED.granted_scopes",
        vec![entity_id.into(), entity.tenant_id.into()],
    ))
    .await?;
    tx.execute(sql(
        "UPDATE global_catalog.entity_memberships m SET tenant_assignment_id=ta.id \
         FROM global_catalog.tenant_assignments ta \
         WHERE m.entity_id=$1 AND m.user_id=ta.user_id AND ta.tenant_id=$2 \
         AND m.status='ACTIVE' AND m.tenant_assignment_id IS NULL",
        vec![entity_id.into(), entity.tenant_id.into()],
    ))
    .await?;
    // Only assignments explicitly linked to an ENDED membership are removed;
    // an unlinked assignment (e.g. written by the legacy invitation flow
    // between map runs) is never touched — a re-run of map_existing_tenant
    // picks it up instead.
    tx.execute(sql(
        "DELETE FROM global_catalog.tenant_assignments ta \
         WHERE ta.tenant_id=$2 AND EXISTS ( \
             SELECT 1 FROM global_catalog.entity_memberships m \
             WHERE m.tenant_assignment_id=ta.id AND m.entity_id=$1 AND m.status='ENDED')",
        vec![entity_id.into(), entity.tenant_id.into()],
    ))
    .await?;
    let count = tx
        .query_one(sql(
            "SELECT COUNT(*)::bigint AS n FROM global_catalog.entity_memberships \
             WHERE entity_id=$1 AND status='ACTIVE' AND tenant_assignment_id IS NOT NULL",
            vec![entity_id.into()],
        ))
        .await?
        .ok_or_else(|| IdentityError::dependency("membership count unreadable"))?;
    tx.commit().await?;
    let n: i64 = count.try_get("", "n")?;
    Ok(n as usize)
}

/// Physical schema presence on the tenant's resolved plane — read-only,
/// no FK fiction.
async fn schema_exists(
    conn: &sea_orm::DatabaseConnection,
    schema: &str,
) -> Result<bool, IdentityError> {
    let row = conn
        .query_one(sql(
            "SELECT 1 AS present FROM information_schema.schemata WHERE schema_name=$1",
            vec![schema.into()],
        ))
        .await?;
    Ok(row.is_some())
}

/// The tenant-side half of a legacy map, honest and repairable: apply the P03
/// tenant DDL, read the seeded `workspace_preferences` (a legacy tenant
/// always has one — provisioned tenants seed it), and write the
/// `legal_entity_profile` row in one tenant-pool transaction. Catalog state
/// is touched only afterwards, so a crash here leaves the catalog unmapped.
/// The connection is the tenant's resolved plane — a pool schema or the
/// silo database (where `schema` is `public`); `SET LOCAL` is legal on
/// both.
async fn seed_mapped_profile(
    conn: &sea_orm::DatabaseConnection,
    tenant_id: Uuid,
    schema: &str,
    display_name: &str,
) -> Result<bool, IdentityError> {
    let safe = crate::identifiers::assert_safe_schema_name(schema)
        .map_err(|_| IdentityError::dependency("stored schema name rejected by the safety gate"))?;
    // One transaction on one pinned connection: SET LOCAL search_path must
    // cover the DDL AND the insert — a pooled execute_unprepared acquires a
    // fresh connection per call, so a session-level SET would leak.
    let tx = conn.begin().await?;
    tx.execute_unprepared(&format!("SET LOCAL search_path TO \"{safe}\", public"))
        .await?;
    tx.execute_unprepared(ddl::TENANT_DDL).await?;
    // Only the identity profile is added — the legacy tenant's own
    // preferences/chart stay exactly as provisioned.
    let prefs = tx
        .query_one(sql(
            "SELECT base_currency, country FROM workspace_preferences WHERE singleton=TRUE",
            vec![],
        ))
        .await?
        .ok_or_else(|| IdentityError::dependency("legacy tenant has no preferences row"))?;
    let currency: String = prefs.try_get("", "base_currency")?;
    let country: String = prefs.try_get("", "country")?;
    tx.execute(sql(
        "INSERT INTO legal_entity_profile \
         (entity_id,organization_id,display_name,legal_name,functional_currency,accounting_timezone,migration_state) \
         VALUES ($1,$2,$3,$3,$4,$5,'MAPPED') ON CONFLICT (entity_id) DO NOTHING",
        vec![
            ids::legacy_entity_id(tenant_id).into(),
            ids::legacy_organization_id(tenant_id).into(),
            display_name.into(),
            currency.into(),
            crate::finance::clock::zone_of_country(&country).into(),
        ],
    ))
    .await?;
    tx.commit().await?;
    Ok(true)
}
