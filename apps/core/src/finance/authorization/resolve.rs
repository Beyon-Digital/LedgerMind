//! The ONE resolve path (§6.1, contracts/v1/authorization-claims.md).
//!
//! `resolve_context` produces a [`ResolvedExecutionContext`] derived ONLY
//! from catalog state — tenant row, entity binding, membership row — and
//! never from client-supplied identifiers. It performs NO tenant-pool I/O:
//! wrong tenant/entity references are rejected before any tenant connection
//! is opened (acceptance criterion). Book scope is bound here but verified
//! tenant-side, since `books` rows live inside the tenant schema
//! ([`verify_execution_binding`]).
//!
//! Authority never flows through this file's inputs other than as a
//! *selector*: the caller may narrow resolution (pick an entity, a book) but
//! cannot widen it — every supplied identifier is re-checked against the
//! catalog before it shapes the context.

use sea_orm::{ConnectionTrait, DatabaseTransaction, Statement};
use uuid::Uuid;

use crate::db::DbRegistry;
use crate::finance::identity::{self, LegalEntity};
use crate::identifiers;

use super::error::AuthorizationError;
use super::roles;
use super::types::{Principal, RequestChannel, ResolvedExecutionContext, ResolvedRoute};

/// Caller-side narrowing inputs — every field is verified, never trusted.
#[derive(Debug, Clone, Default)]
pub struct Selection {
    /// Client-selected entity; must be bound to the resolved tenant and be
    /// ACTIVE. `None` falls back to the tenant's 1:1 entity binding.
    pub entity_id: Option<Uuid>,
    /// Client-selected book scope; verified tenant-side.
    pub book_id: Option<Uuid>,
    pub correlation_id: Option<String>,
    pub causation_id: Option<String>,
}

/// Resolve the trusted execution context for one request.
///
/// Catalog reads only. Order: tenant row → entity binding → principal/
/// membership → route. Any mismatch fails closed before a tenant
/// connection exists.
pub async fn resolve_context(
    registry: &DbRegistry,
    channel: RequestChannel,
    principal: Principal,
    tenant_id: Uuid,
    selection: &Selection,
) -> Result<ResolvedExecutionContext, AuthorizationError> {
    // 1. Tenant row → route + ACTIVE gate. The row is the routing source of
    //    truth; a client header can only name the tenant already bound to
    //    the authenticated context.
    let tenant = registry
        .catalog
        .query_one(stmt(
            "SELECT tier::text AS tier, db_connection_string, \
             target_schema_name, status FROM global_catalog.tenants WHERE id=$1::uuid",
            [tenant_id],
        ))
        .await?
        .ok_or_else(|| AuthorizationError::not_found("tenants", tenant_id))?;
    let tier: String = tenant.try_get("", "tier")?;
    let tenant_status: String = tenant.try_get("", "status")?;
    let schema: String = tenant.try_get("", "target_schema_name")?;
    let route = match tier.as_str() {
        "ENTERPRISE_SILO" => {
            let dsn: Option<String> = tenant.try_get("", "db_connection_string")?;
            let dsn = dsn
                .filter(|d| !d.trim().is_empty())
                .ok_or_else(|| AuthorizationError::dependency("silo_dsn_missing"))?;
            ResolvedRoute::SiloDsn(dsn)
        }
        _ => ResolvedRoute::PoolSchema(
            identifiers::assert_safe_schema_name(&schema)
                .map_err(|_| AuthorizationError::dependency("catalog_schema_name_unsafe"))?
                .to_string(),
        ),
    };
    match tenant_status.as_str() {
        "ACTIVE" => {}
        "PROVISIONING" => {
            return Err(AuthorizationError::retryable("tenant_provisioning"));
        }
        _ => return Err(AuthorizationError::forbidden("tenant_not_active")),
    }

    // 2. Entity binding — client-supplied entity ids are checked against
    //    the catalog binding before they shape anything (FIN-002: a UUID
    //    is not authorization).
    let entity: LegalEntity = match selection.entity_id {
        Some(id) => {
            let e = identity::entity(registry, id)
                .await
                .map_err(map_identity_error)?;
            if e.tenant_id != tenant_id {
                // The entity exists but belongs to another tenant — to this
                // principal's scope it is simply not resolvable.
                return Err(AuthorizationError::not_found("legal_entity_directory", id));
            }
            e
        }
        None => identity::entity_by_tenant(registry, tenant_id)
            .await
            .map_err(map_identity_error)?
            .ok_or_else(|| AuthorizationError::forbidden("tenant_not_bound_to_entity"))?,
    };
    match entity.status {
        identity::EntityStatus::Active => {}
        identity::EntityStatus::Provisioning => {
            return Err(AuthorizationError::retryable("entity_provisioning"));
        }
        identity::EntityStatus::Suspended => {
            return Err(AuthorizationError::forbidden("entity_suspended"));
        }
        identity::EntityStatus::Archived => {
            return Err(AuthorizationError::forbidden("entity_archived"));
        }
    }

    // 3. Principal + ACTIVE membership. For service principals the row must
    //    also be ACTIVE and unexpired; org membership alone never counts
    //    (ADR-0002).
    let membership = active_membership(registry, &principal, entity.entity_id).await?;
    match principal {
        Principal::ServicePrincipal(id) => check_service_principal(registry, id).await?,
        Principal::User(_) => {}
    }

    // 4. Effective capabilities — from the built-in role, a role the workspace
    //    defined, or an API key; scope-gated alike.
    let capabilities = membership.source.capabilities(&membership.granted_scopes);
    let role = membership.source.role().to_string();

    Ok(ResolvedExecutionContext::new(
        principal,
        tenant_id,
        entity.entity_id,
        entity.organization_id,
        membership.id,
        role,
        membership.granted_scopes,
        capabilities,
        selection.book_id,
        route,
        selection.correlation_id.clone(),
        selection.causation_id.clone(),
        membership.authorization_version,
        channel,
    ))
}

struct MembershipRow {
    id: Uuid,
    source: roles::Source,
    granted_scopes: Vec<String>,
    authorization_version: i32,
}

/// The principal's ACTIVE `entity_memberships` row on the entity — the
/// single authority anchor claims pin and revocation serializes on.
/// `tenant_assignments` is deliberately NOT consulted: the compat mirror
/// can only *preserve* authority, never mint it.
async fn active_membership(
    registry: &DbRegistry,
    principal: &Principal,
    entity_id: Uuid,
) -> Result<MembershipRow, AuthorizationError> {
    let (col, id) = match principal {
        Principal::User(u) => ("user_id", *u),
        Principal::ServicePrincipal(p) => ("service_principal_id", *p),
    };
    // A platform-deactivated user (`users.is_active = false`) holds no
    // authority even with an ACTIVE membership row; a missing users row is
    // treated as active so service principals and legacy rows are unaffected.
    let user_active_gate = match principal {
        Principal::User(_) => {
            " AND COALESCE((SELECT u.is_active FROM global_catalog.users u \
              WHERE u.id=$2::uuid), TRUE)"
        }
        Principal::ServicePrincipal(_) => "",
    };
    let row = registry
        .catalog
        .query_one(stmt(
            &format!(
                "SELECT m.id, m.granted_scopes, m.authorization_version, {columns} \
                 FROM global_catalog.entity_memberships m {joins} \
                 WHERE m.entity_id=$1::uuid AND m.{col}=$2::uuid AND m.status='ACTIVE'\
                 {user_active_gate}",
                columns = roles::SOURCE_COLUMNS,
                joins = roles::SOURCE_JOINS,
            ),
            [entity_id, id],
        ))
        .await?;
    let row = row.ok_or_else(|| AuthorizationError::forbidden("no_active_membership"))?;
    Ok(MembershipRow {
        id: row.try_get("", "id")?,
        source: roles::Source::from_row(&row)?,
        granted_scopes: row.try_get("", "granted_scopes")?,
        authorization_version: row.try_get("", "authorization_version")?,
    })
}

/// Service-principal liveness gate: the row must be ACTIVE and unexpired —
/// a revoked or expired principal resolves no context (FIN-008).
async fn check_service_principal(
    registry: &DbRegistry,
    principal_id: Uuid,
) -> Result<(), AuthorizationError> {
    let row = registry
        .catalog
        .query_one(stmt(
            "SELECT status::text AS status, expires_at \
             FROM global_catalog.service_principals WHERE id=$1::uuid",
            [principal_id],
        ))
        .await?
        .ok_or_else(|| AuthorizationError::not_found("service_principals", principal_id))?;
    let status: String = row.try_get("", "status")?;
    if status != "ACTIVE" {
        return Err(AuthorizationError::forbidden(
            "service_principal_not_active",
        ));
    }
    let expires: Option<chrono::DateTime<chrono::Utc>> = row.try_get("", "expires_at")?;
    if let Some(at) = expires {
        if at <= chrono::Utc::now() {
            return Err(AuthorizationError::forbidden("service_principal_expired"));
        }
    }
    Ok(())
}

/// Tenant-side binding verification, run inside the tenant transaction —
/// the second half of entity/book confinement.
///
/// - `legal_entity_profile.entity_id` must equal the resolved entity: a
///   claim minted for entity A cannot be executed against tenant B's
///   storage even if routing were misresolved.
/// - `ctx.book_id`, when set, must be an ACTIVE `books` row owned by the
///   entity — cross-entity or fabricated books fail as NOT_FOUND (no leak).
pub async fn verify_execution_binding(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
) -> Result<(), AuthorizationError> {
    let profile = tx
        .query_one(stmt(
            "SELECT entity_id::text AS entity_id FROM legal_entity_profile LIMIT 1",
            [],
        ))
        .await?
        .ok_or_else(|| AuthorizationError::dependency("legal_entity_profile_missing"))?;
    let profile_entity: String = profile.try_get("", "entity_id")?;
    if Uuid::parse_str(&profile_entity)
        .map_err(|_| AuthorizationError::dependency("profile_entity_decode"))?
        != ctx.entity_id()
    {
        return Err(AuthorizationError::forbidden("entity_binding_mismatch"));
    }

    if let Some(book_id) = ctx.book_id() {
        let book = tx
            .query_one(stmt(
                "SELECT entity_id::text AS entity_id, lifecycle::text AS lifecycle \
                 FROM books WHERE id=$1::uuid",
                [book_id],
            ))
            .await?
            .ok_or_else(|| AuthorizationError::not_found("books", book_id))?;
        let owner: String = book.try_get("", "entity_id")?;
        if Uuid::parse_str(&owner)
            .map_err(|_| AuthorizationError::dependency("book_entity_decode"))?
            != ctx.entity_id()
        {
            return Err(AuthorizationError::not_found("books", book_id));
        }
        let lifecycle: String = book.try_get("", "lifecycle")?;
        if lifecycle != "ACTIVE" {
            return Err(AuthorizationError::retryable("book_not_active"));
        }
    }
    Ok(())
}

/// Turn the catalog-resolved route into the data-plane `Target` — the only
/// place a `ResolvedRoute` becomes a connection. Pool stays schema-scoped;
/// silo goes through the registry's dedicated-DSN pool (never a
/// client-supplied DSN).
pub async fn open_routing_target(
    registry: &DbRegistry,
    route: &ResolvedRoute,
) -> Result<crate::db::routing::Target, AuthorizationError> {
    match route {
        ResolvedRoute::PoolSchema(schema) => Ok(crate::db::routing::Target::Pool {
            schema: schema.clone(),
        }),
        ResolvedRoute::SiloDsn(dsn) => Ok(crate::db::routing::Target::Silo(
            registry
                .silo(dsn)
                .await
                .map_err(|e| AuthorizationError::dependency(format!("silo_connect:{e}")))?,
        )),
    }
}

fn stmt<const N: usize>(sql: &str, params: [Uuid; N]) -> Statement {
    Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        sql,
        params
            .into_iter()
            .map(|u| u.to_string().into())
            .collect::<Vec<sea_orm::Value>>(),
    )
}

/// Map P03 identity errors into the authorization envelope without losing
/// the boundary: NotFound → RESOURCE_NOT_FOUND, Forbidden → FORBIDDEN,
/// everything else → DEPENDENCY_UNAVAILABLE (catalog read path failure).
fn map_identity_error(e: identity::IdentityError) -> AuthorizationError {
    use identity::IdentityErrorCode;
    match e.code {
        IdentityErrorCode::ResourceNotFound => {
            AuthorizationError::not_found("legal_entity_directory", "lookup")
        }
        IdentityErrorCode::Forbidden | IdentityErrorCode::InvalidRequest => {
            AuthorizationError::forbidden("identity_denied")
        }
        IdentityErrorCode::VersionConflict
        | IdentityErrorCode::IdempotencyConflict
        | IdentityErrorCode::RetryableConflict => {
            AuthorizationError::retryable("identity_conflict")
        }
        _ => AuthorizationError::dependency(format!("identity:{:?}", e.code)),
    }
}
