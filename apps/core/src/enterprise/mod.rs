//! Enterprise controls of one workspace (`.kiro/specs/enterprise-controls`):
//! roles the owner defines, the duty-conflict report, exports of the audit log
//! and of the whole workspace, API keys, and signed webhooks.
//!
//! Everything here is run by the workspace's owner in person ([`owner`]), is
//! written to a log, and is never offered to a model. What a role or a key may
//! do is still decided in one place, `finance::authorization::resolve`.

pub mod api_keys;
pub mod duties;
pub mod exports;
pub mod http;
pub mod roles;
pub mod webhooks;
pub mod zip;

#[cfg(test)]
mod tests;

use sea_orm::DatabaseTransaction;
use serde_json::Value;
use uuid::Uuid;

use crate::api::v2::wire::ApiErr;
use crate::db::{routing, DbRegistry};
use crate::finance::authorization::{open_routing_target, ResolvedExecutionContext};
use crate::finance::commands::audit::{append_audit, NewAudit};
use crate::finance::commands::types::{AuditPhase, OutcomeKind};
use crate::workspaces::WorkspaceError;

/// The acting owner, in person. Capabilities do not make an owner: a custom
/// role with `entity:manage` runs the books' settings, not the workspace.
pub(crate) fn owner(ctx: &ResolvedExecutionContext) -> Result<Uuid, ApiErr> {
    if ctx.is_owner() && ctx.has_capability("entity:manage") {
        Ok(ctx.principal().id())
    } else {
        Err(ApiErr::new(
            "FORBIDDEN",
            "owner_required",
            "ask a workspace owner",
        ))
    }
}

/// Run `work` in one transaction in the workspace's own schema.
pub(crate) async fn in_workspace<T, F>(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    work: F,
) -> Result<T, WorkspaceError>
where
    T: 'static,
    F: for<'c> FnOnce(
        &'c DatabaseTransaction,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<T, WorkspaceError>> + Send + 'c>,
    >,
{
    let target = open_routing_target(registry, ctx.route())
        .await
        .map_err(|_| WorkspaceError::Storage)?;
    routing::with_tenant_connection(registry, target, work).await
}

/// Write what an owner did to the workspace's audit log, in the transaction
/// that does it.
pub(crate) async fn log(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    operation: &'static str,
    detail: Value,
) -> Result<(), WorkspaceError> {
    append_audit(
        tx,
        &NewAudit {
            audit_id: Uuid::new_v4(),
            command_id: None,
            phase: AuditPhase::EXECUTION,
            outcome: OutcomeKind::Succeeded,
            operation: Some(operation.to_string()),
            idempotency_key: None,
            payload_digest: None,
            principal_kind: Some(ctx.principal().kind_str().to_string()),
            principal_id: Some(ctx.principal().id()),
            membership_id: Some(ctx.membership_id()),
            entity_id: Some(ctx.entity_id()),
            book_id: None,
            tenant_id: Some(ctx.tenant_id()),
            channel: Some(ctx.channel().as_str().to_string()),
            claim_id: None,
            error_code: None,
            error_reason: None,
            state_before_digest: None,
            state_after_digest: None,
            correlation_id: ctx.correlation_id().map(str::to_string),
            causation_id: None,
            detail: Some(detail),
        },
    )
    .await
    .map_err(|_| WorkspaceError::Storage)
}

/// A name an owner typed: one line, not empty, at most `max` characters.
pub(crate) fn clean_name(raw: &str, max: usize) -> Result<String, WorkspaceError> {
    let name = raw.trim();
    if name.is_empty() || name.chars().count() > max || name.chars().any(char::is_control) {
        return Err(WorkspaceError::Invalid(
            "a name must be one line of 1 to 60 characters",
        ));
    }
    Ok(name.to_string())
}

/// An optional note: one line, at most 200 characters.
pub(crate) fn clean_note(raw: Option<&str>) -> Result<Option<String>, WorkspaceError> {
    let note = raw.map(str::trim).filter(|note| !note.is_empty());
    if note.is_some_and(|n| n.chars().count() > 200 || n.chars().any(char::is_control)) {
        return Err(WorkspaceError::Invalid(
            "a description must be one line of at most 200 characters",
        ));
    }
    Ok(note.map(str::to_string))
}

/// Capabilities somebody chose: known, each held by the person choosing, none
/// in `never`; in the vocabulary's order, without repeats.
pub(crate) fn choose_capabilities(
    wanted: &[String],
    held: &[String],
    never: &[&str],
) -> Result<Vec<String>, WorkspaceError> {
    use crate::finance::authorization::roles::ALL_CAPABILITIES;
    if wanted.is_empty() {
        return Err(WorkspaceError::Invalid("choose at least one capability"));
    }
    for capability in wanted {
        if !ALL_CAPABILITIES.contains(&capability.as_str()) {
            return Err(WorkspaceError::Invalid("unknown capability"));
        }
        if never.contains(&capability.as_str()) {
            return Err(WorkspaceError::Refused {
                code: "CAPABILITY_NOT_GRANTABLE",
                message: "One of these capabilities can never be given this way",
            });
        }
        if !held.contains(capability) {
            return Err(WorkspaceError::Refused {
                code: "CAPABILITY_NOT_HELD",
                message: "You cannot give a capability you do not hold",
            });
        }
    }
    Ok(ALL_CAPABILITIES
        .iter()
        .filter(|cap| wanted.iter().any(|w| w == *cap))
        .map(|cap| cap.to_string())
        .collect())
}
