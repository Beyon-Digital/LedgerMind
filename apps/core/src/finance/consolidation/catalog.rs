//! Catalog reads — the no-permission-widening surface (§14.6, ADR-02/07).
//!
//! Every fact here lives in `global_catalog` and is read fresh: the group
//! stores only the *recorded* grant (`cons_group_members.authorized_*`),
//! and each run re-validates it against the live catalog. A group can
//! never read a plane its members could not — the recorded grant names
//! the granting principal's own ACTIVE `entity_memberships` row on the
//! source, and revocation (ENDed or `authorization_version` bumped) turns
//! the source MISSING rather than letting group scope stretch past it.

use sea_orm::ConnectionTrait;
use uuid::Uuid;

use crate::auth::TenantContext;
use crate::db::registry::DbRegistry;
use crate::db::routing::{self, Target};

use super::error::ConsError;
use super::rowutil as ru;
use super::types::{blocker, ConsMember};

/// What a member's source binding resolves to on the live catalog.
#[derive(Debug, Clone)]
pub struct SourcePlane {
    pub tenant_id: Uuid,
    /// `true` when the catalog binding still matches what `member.add`
    /// recorded (entity + tenant + org + the granting membership's state).
    pub grant_valid: bool,
    /// Why the grant stopped resolving — a `blocker::*` token.
    pub denial: Option<&'static str>,
    /// The route to the source plane (only present when the tenant row
    /// itself resolved).
    pub target: Option<Target>,
}

/// Resolve a member's source plane: the directory row must be ACTIVE in
/// the same organization as the group entity, its tenant binding must
/// still match the recorded one, and the recorded grant must still
/// resolve to an ACTIVE `entity_memberships` row at the recorded
/// `authorization_version`. Returns a `SourcePlane` whose `denial` names
/// the `blocker` reason when any link fails — callers never get a hard
/// error for an expected denial (missing subsidiaries are data, not
/// faults).
pub async fn resolve_source_plane(
    registry: &DbRegistry,
    group_entity: &Uuid,
    member: &ConsMember,
) -> Result<SourcePlane, ConsError> {
    let row = registry
        .catalog
        .query_one(ru::stmt(
            "SELECT a.organization_id::text AS group_org, \
                    b.organization_id::text AS src_org, \
                    b.status::text AS src_status, \
                    b.tenant_id::text AS src_tenant, \
                    t.tier::text AS t_tier, t.db_connection_string AS t_dsn, \
                    t.target_schema_name AS t_schema, t.status::text AS t_status \
             FROM global_catalog.legal_entity_directory a \
             CROSS JOIN global_catalog.legal_entity_directory b \
             LEFT JOIN global_catalog.tenants t ON t.id = b.tenant_id \
             WHERE a.entity_id = $1::uuid AND b.entity_id = $2::uuid",
            vec![
                group_entity.to_string().into(),
                member.source_entity_id.to_string().into(),
            ],
        ))
        .await
        .map_err(ConsError::storage)?;
    let Some(row) = row else {
        return Ok(SourcePlane {
            tenant_id: member.source_tenant_id,
            grant_valid: false,
            denial: Some(blocker::SOURCE_MISSING),
            target: None,
        });
    };
    let src_org: Option<String> = ru::opt_str(&row, "src_org")?;
    let group_org: Option<String> = ru::opt_str(&row, "group_org")?;
    let src_status: String = ru::req_str(&row, "src_status")?;
    let src_tenant: Option<String> = ru::opt_str(&row, "src_tenant")?;
    if src_org != group_org || src_status != "ACTIVE" {
        return Ok(SourcePlane {
            tenant_id: member.source_tenant_id,
            grant_valid: false,
            denial: Some(blocker::SOURCE_MISSING),
            target: None,
        });
    }
    let tenant_id: Uuid = match src_tenant.as_deref().map(str::parse) {
        Some(Ok(t)) => t,
        _ => {
            return Ok(SourcePlane {
                tenant_id: member.source_tenant_id,
                grant_valid: false,
                denial: Some(blocker::SOURCE_MISSING),
                target: None,
            })
        }
    };
    // The tenant moved since the grant was recorded — the recorded grant
    // was scoped to a different plane; treat as missing.
    if tenant_id != member.source_tenant_id {
        return Ok(SourcePlane {
            tenant_id,
            grant_valid: false,
            denial: Some(blocker::GRANT_STALE),
            target: None,
        });
    }
    let t_status: Option<String> = ru::opt_str(&row, "t_status")?;
    if t_status.as_deref() != Some("ACTIVE") {
        return Ok(SourcePlane {
            tenant_id,
            grant_valid: false,
            denial: Some(blocker::SOURCE_MISSING),
            target: None,
        });
    }
    let t_tier: String = ru::req_str(&row, "t_tier")?;
    let target = if t_tier == "ENTERPRISE_SILO" {
        let dsn: Option<String> = ru::opt_str(&row, "t_dsn")?;
        let Some(dsn) = dsn.filter(|d| !d.trim().is_empty()) else {
            return Ok(SourcePlane {
                tenant_id,
                grant_valid: false,
                denial: Some(blocker::SOURCE_MISSING),
                target: None,
            });
        };
        Target::Silo(registry.silo(&dsn).await.map_err(ConsError::from)?)
    } else {
        let schema: String = ru::req_str(&row, "t_schema")?;
        let safe = crate::identifiers::assert_safe_schema_name(&schema)
            .map_err(|_| ConsError::dependency("catalog_schema_name_unsafe"))?;
        Target::Pool {
            schema: safe.to_string(),
        }
    };

    // The recorded grant: the principal's own ACTIVE membership on the
    // SOURCE entity at the recorded authorization_version. A bumped or
    // ended membership means the authority the grant proved no longer
    // holds — the source is MISSING, never silently read.
    let grant = registry
        .catalog
        .query_one(ru::stmt(
            "SELECT status::text AS status, authorization_version::text AS av \
             FROM global_catalog.entity_memberships WHERE id = $1::uuid",
            vec![member.authorized_membership_id.to_string().into()],
        ))
        .await
        .map_err(ConsError::storage)?;
    let grant_ok = match grant {
        Some(g) => {
            ru::req_str(&g, "status")? == "ACTIVE"
                && ru::req_str(&g, "av")?
                    .parse::<i32>()
                    .map_err(|_| ConsError::dependency("authorization_version_decode"))?
                    == member.authorized_version
        }
        None => false,
    };
    if !grant_ok {
        return Ok(SourcePlane {
            tenant_id,
            grant_valid: false,
            denial: Some(blocker::GRANT_STALE),
            target: Some(target),
        });
    }
    // A service-principal grant also requires the principal row live —
    // expiry/revocation there must not be widened past by a stored grant.
    if member.authorized_principal_kind == "SERVICE_PRINCIPAL" {
        let sp = registry
            .catalog
            .query_one(ru::stmt(
                "SELECT status::text AS status, expires_at::text AS exp \
                 FROM global_catalog.service_principals WHERE id = $1::uuid",
                vec![member.authorized_by.to_string().into()],
            ))
            .await
            .map_err(ConsError::storage)?;
        let live = match sp {
            Some(sp) => {
                ru::req_str(&sp, "status")? == "ACTIVE"
                    && ru::opt_str(&sp, "exp")?
                        .map(|e| {
                            chrono::DateTime::parse_from_rfc3339(&e)
                                .map(|t| t > chrono::Utc::now())
                                .unwrap_or(false)
                        })
                        .unwrap_or(true)
            }
            None => false,
        };
        if !live {
            return Ok(SourcePlane {
                tenant_id,
                grant_valid: false,
                denial: Some(blocker::GRANT_STALE),
                target: Some(target),
            });
        }
    }
    Ok(SourcePlane {
        tenant_id,
        grant_valid: true,
        denial: None,
        target: Some(target),
    })
}

/// Prove the actor holds an ACTIVE `entity_memberships` row on the source
/// entity — `member.add` records this row as the read-grant. Returns the
/// membership id + its `authorization_version` + the principal kind.
/// Never widened: org membership alone does not count (ADR-02).
pub async fn prove_source_authority(
    registry: &DbRegistry,
    principal_kind: &str,
    principal_id: &Uuid,
    source_entity_id: &Uuid,
) -> Result<(Uuid, i32), ConsError> {
    let col = match principal_kind {
        "USER" => "user_id",
        "SERVICE_PRINCIPAL" => "service_principal_id",
        _ => return Err(ConsError::dependency("principal_kind_unknown")),
    };
    let row = registry
        .catalog
        .query_one(ru::stmt(
            &format!(
                "SELECT id::text AS id, authorization_version::text AS av \
                 FROM global_catalog.entity_memberships \
                 WHERE entity_id = $1::uuid AND {col} = $2::uuid AND status = 'ACTIVE'"
            ),
            vec![
                source_entity_id.to_string().into(),
                principal_id.to_string().into(),
            ],
        ))
        .await
        .map_err(ConsError::storage)?
        .ok_or_else(|| ConsError::forbidden("source_authority_required"))?;
    Ok((
        ru::req_uuid(&row, "id")?,
        ru::req_str(&row, "av")?
            .parse()
            .map_err(|_| ConsError::dependency("authorization_version_decode"))?,
    ))
}

/// Catalog-check a proposed member's source entity: it must exist, be
/// ACTIVE, and live in the same organization as the group entity —
/// consolidation scope is intra-group only.
pub async fn check_source_entity(
    registry: &DbRegistry,
    group_entity: &Uuid,
    source_entity_id: &Uuid,
) -> Result<Uuid, ConsError> {
    let row = registry
        .catalog
        .query_one(ru::stmt(
            "SELECT a.organization_id::text AS group_org, \
                    b.organization_id::text AS src_org, \
                    b.status::text AS src_status, \
                    b.tenant_id::text AS src_tenant \
             FROM global_catalog.legal_entity_directory a \
             CROSS JOIN global_catalog.legal_entity_directory b \
             WHERE a.entity_id = $1::uuid AND b.entity_id = $2::uuid",
            vec![
                group_entity.to_string().into(),
                source_entity_id.to_string().into(),
            ],
        ))
        .await
        .map_err(ConsError::storage)?
        .ok_or_else(|| ConsError::not_found("legal_entity_directory", source_entity_id))?;
    if ru::opt_str(&row, "src_org")? != ru::opt_str(&row, "group_org")? {
        return Err(ConsError::forbidden("member_cross_organization"));
    }
    if ru::req_str(&row, "src_status")? != "ACTIVE" {
        return Err(ConsError::forbidden("member_source_not_active"));
    }
    ru::req_str(&row, "src_tenant")?
        .parse()
        .map_err(|_| ConsError::dependency("source_tenant_decode"))
}

/// Route to a tenant plane for a read the recorded grant authorizes —
/// `TenantContext` carries no scopes; catalog-derived routing only, like
/// the intercompany transport (ADR-07: reads stay short and per-plane).
pub async fn with_source_connection<T, F>(
    registry: &DbRegistry,
    tenant_id: Uuid,
    f: F,
) -> Result<T, ConsError>
where
    T: 'static,
    F: 'static
        + Send
        + for<'c> FnOnce(
            &'c sea_orm::DatabaseTransaction,
        ) -> std::pin::Pin<
            Box<dyn std::future::Future<Output = Result<T, ConsError>> + Send + 'c>,
        >,
{
    let tctx = TenantContext {
        user_id: "consolidation-snapshot".to_string(),
        tenant_id: tenant_id.to_string(),
        schema_name: String::new(),
        scopes: vec![],
    };
    let target = routing::resolve_target(registry, &tctx)
        .await
        .map_err(ConsError::from)?;
    routing::with_tenant_connection(registry, target, f).await
}
