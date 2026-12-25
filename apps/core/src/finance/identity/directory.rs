//! Catalog directory operations — organizations, legal entities,
//! memberships, service principals. All writes run inside caller-owned
//! catalog transactions so the provisioning protocol composes them
//! atomically with its own step records.

use sea_orm::{ConnectionTrait, DatabaseTransaction, DbErr, TransactionTrait};
use uuid::Uuid;

use crate::db::DbRegistry;
use crate::workspaces::sql;

use super::types::*;

/// Roles allowed to add entities to an organization / manage its entities.
pub const ORGANIZATION_ADMIN_ROLES: &[OrganizationRole] =
    &[OrganizationRole::Owner, OrganizationRole::Admin];

/// Entity roles allowed to manage memberships and service principals.
pub const ENTITY_ADMIN_ROLES: &[&str] = &["COMPANY_OWNER", "FINANCE_MANAGER"];

fn row_org(row: &sea_orm::QueryResult) -> Result<Organization, DbErr> {
    Ok(Organization {
        id: row.try_get("", "id")?,
        name: row.try_get("", "name")?,
        lifecycle: OrganizationLifecycle::parse(&row.try_get::<String>("", "lifecycle")?)
            .map_err(|e| DbErr::Custom(e.to_string()))?,
        version: row.try_get("", "version")?,
        created_at: row.try_get("", "created_at")?,
        updated_at: row.try_get("", "updated_at")?,
    })
}

fn row_entity(row: &sea_orm::QueryResult) -> Result<LegalEntity, DbErr> {
    Ok(LegalEntity {
        entity_id: row.try_get("", "entity_id")?,
        organization_id: row.try_get("", "organization_id")?,
        tenant_id: row.try_get("", "tenant_id")?,
        display_name: row.try_get("", "display_name")?,
        status: EntityStatus::parse(&row.try_get::<String>("", "status")?)
            .map_err(|e| DbErr::Custom(e.to_string()))?,
        provisioning_operation_id: row.try_get("", "provisioning_operation_id")?,
        config_version: row.try_get("", "config_version")?,
        version: row.try_get("", "version")?,
    })
}

fn row_entity_membership(row: &sea_orm::QueryResult) -> Result<EntityMembership, DbErr> {
    let user_id: Option<Uuid> = row.try_get("", "user_id")?;
    let principal_id: Option<Uuid> = row.try_get("", "service_principal_id")?;
    let subject = match (user_id, principal_id) {
        (Some(user), None) => MembershipSubject::User(user),
        (None, Some(principal)) => MembershipSubject::ServicePrincipal(principal),
        _ => {
            return Err(DbErr::Custom(
                "entity_memberships row violates exactly-one-subject invariant".into(),
            ));
        }
    };
    Ok(EntityMembership {
        id: row.try_get("", "id")?,
        entity_id: row.try_get("", "entity_id")?,
        subject,
        role: row.try_get("", "role")?,
        granted_scopes: row.try_get("", "granted_scopes")?,
        status: MembershipStatus::parse(&row.try_get::<String>("", "status")?)
            .map_err(|e| DbErr::Custom(e.to_string()))?,
        authorization_version: row.try_get("", "authorization_version")?,
        tenant_assignment_id: row.try_get("", "tenant_assignment_id")?,
    })
}

fn row_org_membership(row: &sea_orm::QueryResult) -> Result<OrganizationMembership, DbErr> {
    Ok(OrganizationMembership {
        id: row.try_get("", "id")?,
        organization_id: row.try_get("", "organization_id")?,
        user_id: row.try_get("", "user_id")?,
        role: OrganizationRole::parse(&row.try_get::<String>("", "role")?)
            .map_err(|e| DbErr::Custom(e.to_string()))?,
        status: MembershipStatus::parse(&row.try_get::<String>("", "status")?)
            .map_err(|e| DbErr::Custom(e.to_string()))?,
        version: row.try_get("", "version")?,
    })
}

fn row_principal(row: &sea_orm::QueryResult) -> Result<ServicePrincipal, DbErr> {
    Ok(ServicePrincipal {
        id: row.try_get("", "id")?,
        entity_id: row.try_get("", "entity_id")?,
        tenant_id: row.try_get("", "tenant_id")?,
        display_name: row.try_get("", "display_name")?,
        granted_capabilities: row.try_get("", "granted_capabilities")?,
        credential_ref: row.try_get("", "credential_ref")?,
        status: PrincipalStatus::parse(&row.try_get::<String>("", "status")?)
            .map_err(|e| DbErr::Custom(e.to_string()))?,
        expires_at: row.try_get("", "expires_at")?,
        revoked_at: row.try_get("", "revoked_at")?,
        version: row.try_get("", "version")?,
    })
}

// --- reads ---------------------------------------------------------------

pub async fn organization(
    registry: &DbRegistry,
    organization_id: Uuid,
) -> Result<Organization, IdentityError> {
    let row = registry
        .catalog
        .query_one(sql(
            "SELECT id,name,lifecycle::text AS lifecycle,version,created_at,updated_at \
             FROM global_catalog.organizations WHERE id=$1",
            vec![organization_id.into()],
        ))
        .await?
        .ok_or_else(|| IdentityError::not_found("organization not found"))?;
    Ok(row_org(&row)?)
}

pub async fn organization_members(
    registry: &DbRegistry,
    organization_id: Uuid,
) -> Result<Vec<OrganizationMembership>, IdentityError> {
    let rows = registry
        .catalog
        .query_all(sql(
            "SELECT id,organization_id,user_id,role::text AS role,status::text AS status,version \
             FROM global_catalog.organization_memberships \
             WHERE organization_id=$1 ORDER BY created_at, id",
            vec![organization_id.into()],
        ))
        .await?;
    rows.iter()
        .map(row_org_membership)
        .collect::<Result<_, _>>()
        .map_err(Into::into)
}

/// The caller's ACTIVE organization role, if any.
pub async fn organization_role_of(
    conn: &impl ConnectionTrait,
    organization_id: Uuid,
    user_id: Uuid,
) -> Result<Option<OrganizationRole>, IdentityError> {
    let row = conn
        .query_one(sql(
            "SELECT role::text AS role FROM global_catalog.organization_memberships \
             WHERE organization_id=$1 AND user_id=$2 AND status='ACTIVE'",
            vec![organization_id.into(), user_id.into()],
        ))
        .await?;
    row.map(|r| {
        OrganizationRole::parse(&r.try_get::<String>("", "role")?)
            .map_err(|e| DbErr::Custom(e.to_string()))
    })
    .transpose()
    .map_err(IdentityError::from)
}

/// FORBIDDEN unless the caller holds an ACTIVE organization admin role.
pub async fn require_organization_admin(
    conn: &impl ConnectionTrait,
    organization_id: Uuid,
    user_id: Uuid,
) -> Result<(), IdentityError> {
    match organization_role_of(conn, organization_id, user_id).await? {
        Some(role) if ORGANIZATION_ADMIN_ROLES.contains(&role) => Ok(()),
        _ => Err(IdentityError::forbidden(
            "organization administration requires an OWNER or ADMIN role",
        )),
    }
}

pub async fn entity(registry: &DbRegistry, entity_id: Uuid) -> Result<LegalEntity, IdentityError> {
    let row = registry
        .catalog
        .query_one(sql(
            "SELECT entity_id,organization_id,tenant_id,display_name,status::text AS status,\
             provisioning_operation_id,config_version,version \
             FROM global_catalog.legal_entity_directory WHERE entity_id=$1",
            vec![entity_id.into()],
        ))
        .await?
        .ok_or_else(|| IdentityError::not_found("legal entity not found"))?;
    Ok(row_entity(&row)?)
}

/// The entity bound to a tenant, if this tenant was mapped or provisioned
/// through the new directory. Legacy unmapped tenants return None.
pub async fn entity_by_tenant(
    registry: &DbRegistry,
    tenant_id: Uuid,
) -> Result<Option<LegalEntity>, IdentityError> {
    let row = registry
        .catalog
        .query_one(sql(
            "SELECT entity_id,organization_id,tenant_id,display_name,status::text AS status,\
             provisioning_operation_id,config_version,version \
             FROM global_catalog.legal_entity_directory WHERE tenant_id=$1",
            vec![tenant_id.into()],
        ))
        .await?;
    row.as_ref().map(row_entity).transpose().map_err(Into::into)
}

/// The entity the given tenant may write as — the availability gate for
/// financial writes. A half-created or suspended entity refuses here.
pub async fn require_writable_entity(
    registry: &DbRegistry,
    tenant_id: Uuid,
) -> Result<LegalEntity, IdentityError> {
    let entity = entity_by_tenant(registry, tenant_id)
        .await?
        .ok_or_else(|| IdentityError::not_found("tenant is not bound to a legal entity"))?;
    match entity.status {
        EntityStatus::Active => Ok(entity),
        EntityStatus::Provisioning => Err(IdentityError::new(
            IdentityErrorCode::RetryableConflict,
            "entity is still provisioning; retry after activation",
        )),
        _ => Err(IdentityError::forbidden("entity is not active")),
    }
}

/// Every entity the *user* can reach — through ACTIVE entity memberships
/// ONLY. Organization membership never expands into entity access
/// (ADR-0002).
pub async fn entities_for_user(
    registry: &DbRegistry,
    user_id: Uuid,
) -> Result<Vec<LegalEntity>, IdentityError> {
    let rows = registry
        .catalog
        .query_all(sql(
            "SELECT e.entity_id,e.organization_id,e.tenant_id,e.display_name,e.status::text AS status,\
             e.provisioning_operation_id,e.config_version,e.version \
             FROM global_catalog.legal_entity_directory e \
             JOIN global_catalog.entity_memberships m ON m.entity_id=e.entity_id \
             WHERE m.user_id=$1 AND m.status='ACTIVE' AND e.status='ACTIVE' \
             ORDER BY e.created_at, e.entity_id",
            vec![user_id.into()],
        ))
        .await?;
    rows.iter()
        .map(row_entity)
        .collect::<Result<_, _>>()
        .map_err(Into::into)
}

/// Entities reachable through a service principal's ACTIVE membership.
pub async fn entities_for_principal(
    registry: &DbRegistry,
    service_principal_id: Uuid,
) -> Result<Vec<LegalEntity>, IdentityError> {
    let rows = registry
        .catalog
        .query_all(sql(
            "SELECT e.entity_id,e.organization_id,e.tenant_id,e.display_name,e.status::text AS status,\
             e.provisioning_operation_id,e.config_version,e.version \
             FROM global_catalog.legal_entity_directory e \
             JOIN global_catalog.entity_memberships m ON m.entity_id=e.entity_id \
             WHERE m.service_principal_id=$1 AND m.status='ACTIVE' AND e.status='ACTIVE' \
             ORDER BY e.created_at, e.entity_id",
            vec![service_principal_id.into()],
        ))
        .await?;
    rows.iter()
        .map(row_entity)
        .collect::<Result<_, _>>()
        .map_err(Into::into)
}

pub async fn entities_in_organization(
    registry: &DbRegistry,
    organization_id: Uuid,
) -> Result<Vec<LegalEntity>, IdentityError> {
    let rows = registry
        .catalog
        .query_all(sql(
            "SELECT entity_id,organization_id,tenant_id,display_name,status::text AS status,\
             provisioning_operation_id,config_version,version \
             FROM global_catalog.legal_entity_directory \
             WHERE organization_id=$1 ORDER BY created_at, entity_id",
            vec![organization_id.into()],
        ))
        .await?;
    rows.iter()
        .map(row_entity)
        .collect::<Result<_, _>>()
        .map_err(Into::into)
}

pub async fn memberships_for_entity(
    registry: &DbRegistry,
    entity_id: Uuid,
) -> Result<Vec<EntityMembership>, IdentityError> {
    let rows = registry
        .catalog
        .query_all(sql(
            "SELECT id,entity_id,user_id,service_principal_id,role::text AS role,granted_scopes,\
             status::text AS status,authorization_version,tenant_assignment_id \
             FROM global_catalog.entity_memberships WHERE entity_id=$1 \
             ORDER BY created_at, id",
            vec![entity_id.into()],
        ))
        .await?;
    rows.iter()
        .map(row_entity_membership)
        .collect::<Result<_, _>>()
        .map_err(Into::into)
}

// --- writes (inside caller-owned catalog transactions) -------------------

/// Insert an organization row; a replayed call with the same derived id is a
/// no-op (stable IDs for retry-safe provisioning).
pub async fn insert_organization(
    tx: &DatabaseTransaction,
    organization_id: Uuid,
    name: &str,
) -> Result<(), IdentityError> {
    tx.execute(sql(
        "INSERT INTO global_catalog.organizations (id,name) VALUES ($1,$2) \
         ON CONFLICT (id) DO NOTHING",
        vec![organization_id.into(), name.trim().into()],
    ))
    .await?;
    Ok(())
}

/// Grant (or leave unchanged on replay) an organization membership.
/// Organization membership alone NEVER grants entity access.
pub async fn grant_organization_membership(
    tx: &DatabaseTransaction,
    organization_id: Uuid,
    user_id: Uuid,
    role: OrganizationRole,
) -> Result<(), IdentityError> {
    tx.execute(sql(
        "INSERT INTO global_catalog.organization_memberships (organization_id,user_id,role) \
         VALUES ($1,$2,$3::global_catalog.organization_role) \
         ON CONFLICT (organization_id,user_id) DO NOTHING",
        vec![organization_id.into(), user_id.into(), role.as_str().into()],
    ))
    .await?;
    Ok(())
}

/// Add an organization member — caller must hold an org admin role.
pub async fn add_organization_member(
    registry: &DbRegistry,
    actor: Uuid,
    organization_id: Uuid,
    user_id: Uuid,
    role: OrganizationRole,
) -> Result<(), IdentityError> {
    let org = organization(registry, organization_id).await?;
    if org.lifecycle != OrganizationLifecycle::Active {
        return Err(IdentityError::forbidden("organization is archived"));
    }
    let tx = registry.catalog.begin().await?;
    require_organization_admin(&tx, organization_id, actor).await?;
    // The member needs a catalog users row to reference. Stub insert is a
    // non-authenticating FK anchor, same as workspaces::bind_profile.
    tx.execute(sql("INSERT INTO global_catalog.users (id,email,password_hash,first_name,last_name) VALUES ($1,$2,'!external-auth','','') ON CONFLICT (id) DO NOTHING", vec![user_id.into(), format!("{user_id}@external.invalid").into()])).await?;
    grant_organization_membership(&tx, organization_id, user_id, role).await?;
    tx.commit().await?;
    Ok(())
}

/// Soft archive only — an organization with entities or history is never
/// deleted (§5.1). Optimistic-concurrency check on `expected_version`.
pub async fn archive_organization(
    registry: &DbRegistry,
    actor: Uuid,
    organization_id: Uuid,
    expected_version: i32,
) -> Result<Organization, IdentityError> {
    if !(0..i32::MAX).contains(&expected_version) {
        return Err(IdentityError::invalid("expected_version is out of range"));
    }
    organization(registry, organization_id).await?;
    let tx = registry.catalog.begin().await?;
    require_organization_admin(&tx, organization_id, actor).await?;
    let changed = tx
        .execute(sql(
            "UPDATE global_catalog.organizations SET lifecycle='ARCHIVED',\
             version=version+1, updated_at=NOW() WHERE id=$1 AND version=$2",
            vec![organization_id.into(), expected_version.into()],
        ))
        .await?;
    if changed.rows_affected() == 0 {
        return Err(IdentityError::new(
            IdentityErrorCode::VersionConflict,
            "organization version is stale",
        ));
    }
    tx.commit().await?;
    organization(registry, organization_id).await
}

/// Grant an entity membership to a user and mirror it into
/// `tenant_assignments` — the explicit, inspectable compatibility mapping.
/// The caller must hold an ACTIVE entity admin role.
pub async fn grant_entity_membership(
    registry: &DbRegistry,
    actor: Uuid,
    entity_id: Uuid,
    user_id: Uuid,
    role: &str,
    scopes: &[String],
) -> Result<EntityMembership, IdentityError> {
    const VALID_ROLES: &[&str] = &[
        "SYSTEM_ADMIN",
        "COMPANY_OWNER",
        "FINANCE_MANAGER",
        "DATA_ENTRY",
        "EXTERNAL_AUDITOR",
        "CA_PARTNER",
    ];
    if !VALID_ROLES.contains(&role) {
        return Err(IdentityError::invalid("unknown entity role"));
    }
    let entity = entity(registry, entity_id).await?;
    if entity.status != EntityStatus::Active {
        return Err(IdentityError::forbidden("entity is not active"));
    }
    let tx = registry.catalog.begin().await?;
    require_entity_admin(&tx, entity_id, actor).await?;
    tx.execute(sql("INSERT INTO global_catalog.users (id,email,password_hash,first_name,last_name) VALUES ($1,$2,'!external-auth','','') ON CONFLICT (id) DO NOTHING", vec![user_id.into(), format!("{user_id}@external.invalid").into()])).await?;
    insert_entity_membership(&tx, &entity, user_id, role, scopes).await?;
    tx.commit().await?;
    let memberships = memberships_for_entity(registry, entity_id).await?;
    memberships
        .into_iter()
        .find(|m| {
            m.subject == MembershipSubject::User(user_id) && m.status == MembershipStatus::Active
        })
        .ok_or_else(|| IdentityError::dependency("membership mirror was not readable after commit"))
}

/// Entity membership + tenant_assignments mirror in one transaction — the
/// compat row is created first, then linked back via `tenant_assignment_id`
/// (the explicit mapping; no triggers, no fiction).
pub(crate) async fn insert_entity_membership(
    tx: &DatabaseTransaction,
    entity: &LegalEntity,
    user_id: Uuid,
    role: &str,
    scopes: &[String],
) -> Result<(), IdentityError> {
    tx.execute(sql(
        "INSERT INTO global_catalog.tenant_assignments (user_id,tenant_id,assigned_role,granted_scopes) \
         SELECT $1,$2,$3::global_catalog.user_role,$4 \
         WHERE NOT EXISTS (SELECT 1 FROM global_catalog.tenant_assignments WHERE user_id=$1 AND tenant_id=$2)",
        vec![user_id.into(), entity.tenant_id.into(), role.into(), scopes.to_vec().into()],
    ))
    .await?;
    tx.execute(sql(
        "INSERT INTO global_catalog.entity_memberships \
         (entity_id,user_id,role,granted_scopes,tenant_assignment_id) \
         SELECT $1,$2,$3::global_catalog.user_role,$4,ta.id \
         FROM global_catalog.tenant_assignments ta \
         WHERE ta.user_id=$2 AND ta.tenant_id=$5 \
         AND NOT EXISTS (SELECT 1 FROM global_catalog.entity_memberships m \
                         WHERE m.entity_id=$1 AND m.user_id=$2)",
        vec![
            entity.entity_id.into(),
            user_id.into(),
            role.into(),
            scopes.to_vec().into(),
            entity.tenant_id.into(),
        ],
    ))
    .await?;
    Ok(())
}

/// FORBIDDEN unless `user` holds an ACTIVE entity membership with an admin
/// role (COMPANY_OWNER / FINANCE_MANAGER).
pub async fn require_entity_admin(
    conn: &impl ConnectionTrait,
    entity_id: Uuid,
    user_id: Uuid,
) -> Result<(), IdentityError> {
    let row = conn
        .query_one(sql(
            "SELECT role::text AS role FROM global_catalog.entity_memberships \
             WHERE entity_id=$1 AND user_id=$2 AND status='ACTIVE'",
            vec![entity_id.into(), user_id.into()],
        ))
        .await?;
    match row {
        Some(row) => {
            let role: String = row.try_get("", "role")?;
            if ENTITY_ADMIN_ROLES.contains(&role.as_str()) {
                Ok(())
            } else {
                Err(IdentityError::forbidden(
                    "entity administration requires COMPANY_OWNER or FINANCE_MANAGER",
                ))
            }
        }
        None => Err(IdentityError::forbidden(
            "entity administration requires COMPANY_OWNER or FINANCE_MANAGER",
        )),
    }
}

/// End a user membership: status → ENDED, authorization_version bumps (P05's
/// authz cache invalidates on that version), and the compat tenant_assignments
/// row is removed so legacy access paths close too.
pub async fn end_entity_membership(
    registry: &DbRegistry,
    actor: Uuid,
    membership_id: Uuid,
    expected_version: i32,
) -> Result<EntityMembership, IdentityError> {
    if !(0..i32::MAX).contains(&expected_version) {
        return Err(IdentityError::invalid("expected_version is out of range"));
    }
    let row = registry
        .catalog
        .query_one(sql(
            "SELECT id,entity_id,user_id,service_principal_id,role::text AS role,granted_scopes,\
             status::text AS status,authorization_version,tenant_assignment_id \
             FROM global_catalog.entity_memberships WHERE id=$1",
            vec![membership_id.into()],
        ))
        .await?
        .ok_or_else(|| IdentityError::not_found("entity membership not found"))?;
    let membership = row_entity_membership(&row)?;
    let entity = entity(registry, membership.entity_id).await?;
    let tx = registry.catalog.begin().await?;
    require_entity_admin(&tx, membership.entity_id, actor).await?;
    let changed = tx
        .execute(sql(
            "UPDATE global_catalog.entity_memberships SET status='ENDED',\
             authorization_version=authorization_version+1, version=version+1,\
             updated_at=NOW() WHERE id=$1 AND version=$2 AND status<>'ENDED'",
            vec![membership_id.into(), expected_version.into()],
        ))
        .await?;
    if changed.rows_affected() == 0 {
        return Err(IdentityError::new(
            IdentityErrorCode::VersionConflict,
            "entity membership version is stale",
        ));
    }
    if let MembershipSubject::User(user) = membership.subject {
        tx.execute(sql(
            "DELETE FROM global_catalog.tenant_assignments WHERE user_id=$1 AND tenant_id=$2",
            vec![user.into(), entity.tenant_id.into()],
        ))
        .await?;
    }
    tx.commit().await?;
    let refreshed = memberships_for_entity(registry, membership.entity_id).await?;
    refreshed
        .into_iter()
        .find(|m| m.id == membership_id)
        .ok_or_else(|| IdentityError::dependency("membership vanished after update"))
}

// --- service principals ----------------------------------------------------

fn valid_capability(capability: &str) -> bool {
    // Scope-shaped tokens only ("topic:action"); capabilities are opaque to
    // the catalog but never free-form prose.
    !capability.is_empty()
        && capability.len() <= 64
        && capability
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b":_-.".contains(&b))
}

fn valid_credential_ref(reference: &str) -> bool {
    // Opaque pointer into an external secret store (vault://..., arn:...).
    // Never a credential: printable ASCII, no whitespace.
    !reference.is_empty()
        && reference.len() <= 255
        && reference.bytes().all(|b| b.is_ascii_graphic() || b == b':')
}

/// Register a tenant/entity-scoped service principal (§5.1). Stores only a
/// credential *reference* — the cleartext never touches the catalog. The
/// caller must be an entity admin.
pub async fn register_service_principal(
    registry: &DbRegistry,
    actor: Uuid,
    entity_id: Uuid,
    display_name: &str,
    capabilities: &[String],
    credential_ref: &str,
    expires_at: Option<chrono::DateTime<chrono::Utc>>,
) -> Result<ServicePrincipal, IdentityError> {
    if display_name.trim().is_empty()
        || display_name.chars().count() > 255
        || display_name.chars().any(char::is_control)
    {
        return Err(IdentityError::invalid(
            "display_name must contain 1 to 255 printable characters",
        ));
    }
    if capabilities.is_empty() || !capabilities.iter().all(|c| valid_capability(c)) {
        return Err(IdentityError::invalid(
            "capabilities must be non-empty scope-shaped tokens",
        ));
    }
    if !valid_credential_ref(credential_ref) {
        return Err(IdentityError::invalid(
            "credential_ref must be an opaque store reference, not a credential",
        ));
    }
    if expires_at.is_some_and(|at| at <= chrono::Utc::now()) {
        return Err(IdentityError::invalid("expires_at must be in the future"));
    }
    let entity = entity(registry, entity_id).await?;
    if entity.status != EntityStatus::Active {
        return Err(IdentityError::forbidden("entity is not active"));
    }
    let principal_id = Uuid::new_v4();
    let tx = registry.catalog.begin().await?;
    require_entity_admin(&tx, entity_id, actor).await?;
    tx.execute(sql(
        "INSERT INTO global_catalog.service_principals \
         (id,entity_id,tenant_id,display_name,granted_capabilities,credential_ref,expires_at) \
         VALUES ($1,$2,$3,$4,$5,$6,$7)",
        vec![
            principal_id.into(),
            entity_id.into(),
            entity.tenant_id.into(),
            display_name.trim().into(),
            capabilities.to_vec().into(),
            credential_ref.into(),
            expires_at.into(),
        ],
    ))
    .await?;
    // The principal's entity membership is what authorization reads; it has
    // no tenant_assignments mirror (assignments are user-shaped rows).
    tx.execute(sql(
        "INSERT INTO global_catalog.entity_memberships \
         (entity_id,service_principal_id,role,granted_scopes) \
         VALUES ($1,$2,'DATA_ENTRY'::global_catalog.user_role,$3)",
        vec![
            entity_id.into(),
            principal_id.into(),
            capabilities.to_vec().into(),
        ],
    ))
    .await?;
    tx.commit().await?;
    service_principal(registry, principal_id).await
}

const ENROL_PRINCIPAL: &str = "INSERT INTO global_catalog.entity_memberships \
     (entity_id,service_principal_id,role,granted_scopes) \
     SELECT e.entity_id,p.id,'DATA_ENTRY'::global_catalog.user_role,p.granted_capabilities \
     FROM global_catalog.service_principals p \
     CROSS JOIN global_catalog.legal_entity_directory e \
     WHERE p.id=$1 AND p.status='ACTIVE' AND p.revoked_at IS NULL \
       AND (p.expires_at IS NULL OR p.expires_at > NOW()) \
       AND NOT EXISTS (SELECT 1 FROM global_catalog.entity_memberships m \
                       WHERE m.entity_id=e.entity_id AND m.service_principal_id=p.id)";

/// Put an existing service principal on one more entity, so the worker running
/// as it serves that entity (`entities_for_principal` is the worker's scope
/// discovery). The membership is the one `register_service_principal` writes
/// for the principal's first entity: DATA_ENTRY with the principal's own
/// capabilities as scopes.
///
/// Idempotent, and it never revives a membership: an entity that already has a
/// row for the principal, ended or not, is left as it is, so an operator who
/// took the worker off an entity is not overruled. A principal that is revoked
/// or expired is enrolled nowhere. Returns whether a membership was added.
///
/// This is a platform operation with no acting person: call it only from
/// provisioning and from the operator's backfill.
pub async fn enrol_service_principal(
    conn: &impl ConnectionTrait,
    principal_id: Uuid,
    entity_id: Uuid,
) -> Result<bool, IdentityError> {
    let done = conn
        .execute(sql(
            &format!("{ENROL_PRINCIPAL} AND e.entity_id=$2"),
            vec![principal_id.into(), entity_id.into()],
        ))
        .await?;
    Ok(done.rows_affected() > 0)
}

/// [`enrol_service_principal`] for every ACTIVE entity that has no membership
/// row for the principal: the backfill for entities provisioned before
/// enrolment existed. `tenants` narrows it to those tenants (the worker's
/// `FINANCE_WORKER_TENANTS`). Returns how many memberships were added.
pub async fn enrol_service_principal_everywhere(
    registry: &DbRegistry,
    principal_id: Uuid,
    tenants: Option<&[Uuid]>,
) -> Result<u64, IdentityError> {
    let done = match tenants {
        Some(tenants) => {
            registry
                .catalog
                .execute(sql(
                    &format!("{ENROL_PRINCIPAL} AND e.status='ACTIVE' AND e.tenant_id = ANY($2)"),
                    vec![principal_id.into(), tenants.to_vec().into()],
                ))
                .await?
        }
        None => {
            registry
                .catalog
                .execute(sql(
                    &format!("{ENROL_PRINCIPAL} AND e.status='ACTIVE'"),
                    vec![principal_id.into()],
                ))
                .await?
        }
    };
    Ok(done.rows_affected())
}

pub async fn service_principal(
    registry: &DbRegistry,
    principal_id: Uuid,
) -> Result<ServicePrincipal, IdentityError> {
    let row = registry
        .catalog
        .query_one(sql(
            "SELECT id,entity_id,tenant_id,display_name,granted_capabilities,\
             credential_ref,status::text AS status,expires_at,revoked_at,version \
             FROM global_catalog.service_principals WHERE id=$1",
            vec![principal_id.into()],
        ))
        .await?
        .ok_or_else(|| IdentityError::not_found("service principal not found"))?;
    Ok(row_principal(&row)?)
}

/// Revoke a principal — terminal status, its entity membership ends, and the
/// membership's authorization_version bumps so cached decisions invalidate.
pub async fn revoke_service_principal(
    registry: &DbRegistry,
    actor: Uuid,
    principal_id: Uuid,
    expected_version: i32,
) -> Result<ServicePrincipal, IdentityError> {
    if !(0..i32::MAX).contains(&expected_version) {
        return Err(IdentityError::invalid("expected_version is out of range"));
    }
    let existing = service_principal(registry, principal_id).await?;
    let tx = registry.catalog.begin().await?;
    require_entity_admin(&tx, existing.entity_id, actor).await?;
    let changed = tx
        .execute(sql(
            "UPDATE global_catalog.service_principals SET status='REVOKED',\
             revoked_at=NOW(), version=version+1, updated_at=NOW() \
             WHERE id=$1 AND version=$2 AND status<>'REVOKED'",
            vec![principal_id.into(), expected_version.into()],
        ))
        .await?;
    if changed.rows_affected() == 0 {
        return Err(IdentityError::new(
            IdentityErrorCode::VersionConflict,
            "service principal version is stale",
        ));
    }
    tx.execute(sql(
        "UPDATE global_catalog.entity_memberships SET status='ENDED',\
         authorization_version=authorization_version+1, version=version+1,\
         updated_at=NOW() WHERE service_principal_id=$1 AND status<>'ENDED'",
        vec![principal_id.into()],
    ))
    .await?;
    tx.commit().await?;
    service_principal(registry, principal_id).await
}
