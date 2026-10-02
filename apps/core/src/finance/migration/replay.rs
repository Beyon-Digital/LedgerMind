//! The ReplayContext (§18.2) — a distinct execution context for
//! projection rebuilds. Two layers enforce the discipline:
//!
//! 1. The replay principal is a real catalog `service_principals` +
//!    `entity_memberships` row whose role grants ZERO capabilities —
//!    deny-by-default resolution gives the replay context a
//!    projection-only permission set, not an ambient one.
//! 2. Every replay command handler asserts `principal_is_replay` — the
//!    replay principal can run ONLY migration replay commands, and a
//!    non-replay principal cannot run them either.
//!
//! Catalog rows are written outside the tenant UoW (separate catalog
//! commit — the same shape `accept_claim_on_catalog` establishes). They
//! are idempotent and inert if the tenant phase later rolls back.

use sea_orm::DatabaseConnection;
use sea_orm::ConnectionTrait;
use uuid::Uuid;

use super::digest;
use super::error::MigrationError;
use super::types::{MigrationOperation, ReplayContext};
use crate::db::DbRegistry;
use super::rowutil;
use crate::finance::authorization::resolve::{resolve_context, Selection};
use crate::finance::authorization::types::{Principal, RequestChannel, ResolvedExecutionContext};

/// The catalog DDL fragment the replay principal needs — tenant-side
/// tables stay in `ddl::TENANT_DDL`; the catalog rows are plain INSERTs
/// on tables P03 already owns, so no catalog migration revision is
/// required.
pub const REPLAY_PRINCIPAL_NAME: &str = "migration-replay";

/// Ensure the deterministic replay service principal + membership exist
/// in the global catalog. Idempotent (`ON CONFLICT` forms); the
/// membership's role carries no base capabilities and `granted_scopes` is
/// empty, so capability resolution yields the empty set — the literal
/// projection-only permission set.
///
/// Runs on a caller-owned catalog connection OUTSIDE the tenant command
/// transaction (two different databases cannot share a commit; the rows
/// are additive and harmless if the tenant phase retries).
pub async fn ensure_replay_principal(
    catalog: &DatabaseConnection,
    tenant_id: Uuid,
    entity_id: Uuid,
) -> Result<Uuid, MigrationError> {
    let principal_id = digest::replay_principal_identity(&entity_id);
    catalog
        .execute(rowutil::stmt(
            "INSERT INTO global_catalog.service_principals \
               (id, entity_id, tenant_id, display_name, granted_capabilities, credential_ref) \
             VALUES ($1::uuid, $2::uuid, $3::uuid, $4, '{}'::text[], $5) \
             ON CONFLICT (id) DO NOTHING",
            vec![
                principal_id.to_string().into(),
                entity_id.to_string().into(),
                tenant_id.to_string().into(),
                REPLAY_PRINCIPAL_NAME.into(),
                format!("internal:{REPLAY_PRINCIPAL_NAME}").into(),
            ],
        ))
        .await
        .map_err(MigrationError::storage)?;
    catalog
        .execute(rowutil::stmt(
            "INSERT INTO global_catalog.entity_memberships \
               (entity_id, service_principal_id, role, granted_scopes) \
             VALUES ($1::uuid, $2::uuid, $3::global_catalog.user_role, '{}'::text[]) \
             ON CONFLICT (entity_id, service_principal_id) \
               WHERE service_principal_id IS NOT NULL DO NOTHING",
            vec![
                entity_id.to_string().into(),
                principal_id.to_string().into(),
                digest::REPLAY_ROLE.into(),
            ],
        ))
        .await
        .map_err(MigrationError::storage)?;
    Ok(principal_id)
}

/// Resolve the ReplayContext for an operation — `RequestChannel::Worker`,
/// the replay service principal, the operation's entity scope, and
/// deliberately NO book binding (a projection rebuild is not a
/// book-scoped posting and declares no `posting` scope).
///
/// Asserts the resolved permission set is empty — a future roles change
/// that grants the replay role capabilities fails closed here instead of
/// silently widening replay authority.
pub async fn resolve_replay_context(
    registry: &DbRegistry,
    tenant_id: Uuid,
    operation: &MigrationOperation,
) -> Result<ReplayContext, MigrationError> {
    let principal_id = operation
        .replay_principal_id
        .ok_or_else(|| MigrationError::dependency("replay_principal_unseeded"))?;
    let inner = resolve_context(
        registry,
        RequestChannel::Worker,
        Principal::ServicePrincipal(principal_id),
        tenant_id,
        &Selection {
            entity_id: Some(operation.entity_id),
            book_id: None,
            correlation_id: Some(format!("migration:{}", operation.operation_id)),
            causation_id: None,
        },
    )
    .await
    .map_err(|e| MigrationError::new(e.code(), format!("authz:{}", e.reason()), e.next_action()))?;
    if !inner.capabilities().is_empty() {
        return Err(MigrationError::forbidden(format!(
            "replay_scope_nonempty:{}",
            inner.capabilities().len()
        )));
    }
    Ok(ReplayContext {
        inner,
        operation: operation.clone(),
    })
}

/// The replay-scope gate every replay command handler runs FIRST: the
/// calling principal must be the operation's replay service principal on
/// the Worker channel — nothing else may execute a projection rebuild.
pub fn principal_is_replay(ctx: &ResolvedExecutionContext, op: &MigrationOperation) -> bool {
    matches!(
        ctx.principal(),
        Principal::ServicePrincipal(id) if op.replay_principal_id == Some(id)
    ) && ctx.channel() == RequestChannel::Worker
}

/// Reject non-replay principals from replay commands (and vice versa —
/// the replay principal only ever reaches these handlers).
pub fn require_replay(
    ctx: &ResolvedExecutionContext,
    op: &MigrationOperation,
) -> Result<(), MigrationError> {
    if principal_is_replay(ctx, op) {
        Ok(())
    } else {
        Err(MigrationError::forbidden("replay_scope_required"))
    }
}
