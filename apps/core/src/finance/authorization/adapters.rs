//! Compatibility adapters for the entrypoints (§6.1, §19.1).
//!
//! One resolve path — every adapter translates its entrypoint's
//! *already-authenticated* identity into `(Principal, tenant_id, channel)`
//! and calls `resolve::resolve_context`. Adapters add nothing to the trust
//! surface: they cannot widen scope, mint roles, or shape routing. The
//! catalog establishes authority; verified perimeter scopes may narrow it.
//!
//! | adapter          | channel | principal source                        |
//! |------------------|---------|-----------------------------------------|
//! | `resolve_rest`   | REST    | `auth::TenantContext.user_id`           |
//! | `resolve_graphql`| GRAPHQL | `auth::TenantContext.user_id`           |
//! | `resolve_mcp`    | MCP     | `auth::TenantContext.user_id`           |
//! | `resolve_local`  | LOCAL   | `local::LOCAL_USER_ID`                  |
//! | `resolve_worker` | WORKER  | `service_principals` row (recovery too) |
//! | `resolve_recovery` | claim's | the claim's recorded binding           |
//!
//! `auth::TenantContext` is the server-verified perimeter context — a token
//! whose `user_id`/`tenant_id` are not catalog UUIDs (e.g. dev-auth
//! identities) simply cannot resolve a catalog principal and fails closed
//! with `FORBIDDEN`; it never maps to a different principal.

use uuid::Uuid;

use crate::auth::TenantContext;
use crate::db::DbRegistry;

use super::error::AuthorizationError;
use super::resolve::{self, Selection};
use super::types::{AuthorizationClaim, Principal, RequestChannel, ResolvedExecutionContext};

/// Transport-level narrowing inputs — entity/book selection plus
/// correlation metadata. Everything here is verified by `resolve_context`;
/// nothing is trusted.
#[derive(Debug, Clone, Default)]
pub struct RequestSelection {
    pub entity_id: Option<Uuid>,
    pub book_id: Option<Uuid>,
    pub correlation_id: Option<String>,
    pub causation_id: Option<String>,
}

impl From<&RequestSelection> for Selection {
    fn from(s: &RequestSelection) -> Selection {
        Selection {
            entity_id: s.entity_id,
            book_id: s.book_id,
            correlation_id: s.correlation_id.clone(),
            causation_id: s.causation_id.clone(),
        }
    }
}

/// REST perimeter (`api::tenant_context` output → finance context).
pub async fn resolve_rest(
    registry: &DbRegistry,
    ctx: &TenantContext,
    selection: &RequestSelection,
) -> Result<ResolvedExecutionContext, AuthorizationError> {
    resolve_context_tenant(registry, RequestChannel::Rest, ctx, selection).await
}

/// GraphQL perimeter (`graphql::PerimeterContext.tenant_context` → finance
/// context). Yields the same `FORBIDDEN` code the guards emit when the
/// principal cannot resolve.
pub async fn resolve_graphql(
    registry: &DbRegistry,
    ctx: &TenantContext,
    selection: &RequestSelection,
) -> Result<ResolvedExecutionContext, AuthorizationError> {
    resolve_context_tenant(registry, RequestChannel::Graphql, ctx, selection).await
}

/// MCP server (`mcp::dispatch`'s local `TenantContext` → finance context).
pub async fn resolve_mcp(
    registry: &DbRegistry,
    ctx: &TenantContext,
    selection: &RequestSelection,
) -> Result<ResolvedExecutionContext, AuthorizationError> {
    resolve_context_tenant(registry, RequestChannel::Mcp, ctx, selection).await
}

/// An API key on the REST perimeter: the key's own service principal, never the
/// person who made it.
pub async fn resolve_api_key(
    registry: &DbRegistry,
    key_id: Uuid,
    tenant_id: Uuid,
    selection: &RequestSelection,
) -> Result<ResolvedExecutionContext, AuthorizationError> {
    resolve::resolve_context(
        registry,
        RequestChannel::Rest,
        Principal::ServicePrincipal(key_id),
        tenant_id,
        &Selection::from(selection),
    )
    .await
}

/// Local runtime — the fixed local subject resolves through the same
/// catalog path (§19.1 "equivalent scoped local authority"): it must hold
/// a real `entity_memberships` row like any user. If the local tenant was
/// never mapped/provisioned, resolution fails closed — local mode is not a
/// back door around catalog authority.
pub async fn resolve_local(
    registry: &DbRegistry,
    tenant_id: Uuid,
    selection: &RequestSelection,
) -> Result<ResolvedExecutionContext, AuthorizationError> {
    let local_user = Uuid::parse_str(crate::local::LOCAL_USER_ID)
        .map_err(|_| AuthorizationError::dependency("local_user_id_decode"))?;
    resolve::resolve_context(
        registry,
        RequestChannel::Local,
        Principal::User(local_user),
        tenant_id,
        &Selection::from(selection),
    )
    .await
}

/// Worker entrypoint — a `service_principals` identity (jobs, reconciler,
/// recovery drivers). The principal must be ACTIVE + unexpired AND hold an
/// ACTIVE membership on the resolved entity; both are re-checked on every
/// call, so recovery can never ride stale authority (FIN-008).
pub async fn resolve_worker(
    registry: &DbRegistry,
    service_principal_id: Uuid,
    tenant_id: Uuid,
    selection: &RequestSelection,
) -> Result<ResolvedExecutionContext, AuthorizationError> {
    resolve::resolve_context(
        registry,
        RequestChannel::Worker,
        Principal::ServicePrincipal(service_principal_id),
        tenant_id,
        &Selection::from(selection),
    )
    .await
}

/// Recovery re-resolution (§19.1, FIN-008): given a recorded claim,
/// re-resolve the context it was minted under — same subject, entity, book,
/// and channel — through the normal catalog path. Recovery re-CHECKS the
/// narrow claim binding; it never mints a broader context and never
/// re-grants authority that was since revoked (revocation → FORBIDDEN).
pub async fn resolve_recovery(
    registry: &DbRegistry,
    claim_id: Uuid,
) -> Result<(ResolvedExecutionContext, AuthorizationClaim), AuthorizationError> {
    let claim = super::claims::get_claim(registry, claim_id)
        .await?
        .ok_or_else(|| AuthorizationError::not_found("authorization_claims", claim_id))?;
    let ctx = resolve::resolve_context(
        registry,
        claim.channel,
        claim.principal,
        claim.tenant_id,
        &Selection {
            entity_id: Some(claim.entity_id),
            book_id: claim.book_id,
            correlation_id: claim.correlation_id.clone(),
            causation_id: None,
        },
    )
    .await?;
    Ok((ctx, claim))
}

async fn resolve_context_tenant(
    registry: &DbRegistry,
    channel: RequestChannel,
    ctx: &TenantContext,
    selection: &RequestSelection,
) -> Result<ResolvedExecutionContext, AuthorizationError> {
    let user_id = parse_uuid(&ctx.user_id, "principal_not_catalog_uuid")?;
    let tenant_id = parse_uuid(&ctx.tenant_id, "tenant_not_catalog_uuid")?;
    let resolved = resolve::resolve_context(
        registry,
        channel,
        Principal::User(user_id),
        tenant_id,
        &Selection::from(selection),
    )
    .await?;
    Ok(resolved.restrict_to_scopes(&ctx.scopes))
}

fn parse_uuid(raw: &str, reason: &'static str) -> Result<Uuid, AuthorizationError> {
    Uuid::parse_str(raw).map_err(|_| AuthorizationError::forbidden(reason))
}
