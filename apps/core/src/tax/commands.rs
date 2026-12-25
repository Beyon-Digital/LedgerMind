//! Canonical v2 commands for tax registrations — enable, disable, upgrade.
//!
//! Each runs inside `uow::execute`, so the receipt, effect and audit rows
//! commit atomically with the registration, accounts and codes it changes
//! and a replayed idempotency key returns the original outcome without
//! touching anything. Writes need `tax:write` and `entity:manage`.

use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

use crate::db::DbRegistry;
use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::envelope::{CommandEnvelope, CommandTarget};
use crate::finance::commands::types::{BusinessId, HandlerOutcome, NewEffect, OutcomeKind};
use crate::finance::commands::{uow, CommandError, Execution};
use crate::tax::registrations::{self, EnableMode, EnableRequest, RegistrationChange};

pub const ENABLE_OPERATION: &str = "tax.registration.enable";
pub const DISABLE_OPERATION: &str = "tax.registration.disable";
pub const UPGRADE_OPERATION: &str = "tax.registration.upgrade";

/// Input of disable and upgrade.
#[derive(Debug, Clone, Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct RegistrationRef {
    pub registration_id: String,
}

/// Who may change tax registrations.
pub fn require_configure(ctx: &ResolvedExecutionContext) -> Result<(), CommandError> {
    require_write_scope(ctx)?;
    if !ctx.has_capability("entity:manage") {
        return Err(CommandError::forbidden("capability:entity:manage"));
    }
    Ok(())
}

/// The scope every tax write needs, whatever capability goes with it.
pub fn require_write_scope(ctx: &ResolvedExecutionContext) -> Result<(), CommandError> {
    if !ctx.has_scope("tax:write") {
        return Err(CommandError::forbidden("scope:tax:write"));
    }
    Ok(())
}

pub fn require_read(ctx: &ResolvedExecutionContext) -> Result<(), CommandError> {
    if !ctx.has_scope("tax:read") {
        return Err(CommandError::forbidden("scope:tax:read"));
    }
    Ok(())
}

pub(crate) fn envelope(
    ctx: &ResolvedExecutionContext,
    operation: &str,
    key: &str,
    resource_id: String,
    payload: serde_json::Value,
) -> CommandEnvelope {
    CommandEnvelope {
        command_type: operation.into(),
        contract_version: 1,
        idempotency_key: key.into(),
        entity_id: ctx.entity_id(),
        book_id: ctx.book_id(),
        target: Some(CommandTarget {
            resource_kind: "tax_registration".into(),
            resource_id,
            expected_version: None,
        }),
        payload,
        source_refs: vec![],
        correlation_id: ctx.correlation_id().map(str::to_string),
        causation_id: ctx.causation_id().map(str::to_string),
        approval_id: None,
        policy_revision: None,
        claim_id: None,
        posting: None,
    }
}

fn outcome(command_id: Uuid, change: RegistrationChange) -> HandlerOutcome {
    let reg = &change.registration;
    let result_ref = format!("tax-registration:{}", reg.id);
    let detail = json!({
        "registration_id": reg.id,
        "pack_id": reg.pack_id,
        "pack_version": reg.pack_version,
        "jurisdiction": reg.jurisdiction,
        "action": change.action,
        "codes": change.codes,
        "retired_codes": change.retired_codes,
        "accounts_created": change.accounts_created,
    });
    HandlerOutcome {
        outcome: OutcomeKind::Succeeded,
        result: json!({ "registration": change }),
        error_code: None,
        error_reason: None,
        business_ids: vec![BusinessId {
            kind: "tax_registration".into(),
            id: result_ref.clone(),
        }],
        effects: vec![NewEffect {
            effect_kind: "TAX_REGISTRATION".into(),
            effect_key: format!("tax-registration:{command_id}"),
            target_book_id: None,
            target: Some(result_ref.clone()),
            request_digest: None,
            outcome: OutcomeKind::Succeeded,
            result_ref: Some(result_ref),
        }],
        state_before_digest: None,
        state_after_digest: None,
        audit_detail: Some(detail),
    }
}

/// The outcome of a command that recorded one row about a registration, a party
/// or a unit: one effect of `effect_kind` naming the row, and the row's facts in
/// the audit trail.
pub(crate) fn recorded(
    effect_kind: &str,
    business_kind: &str,
    id: &str,
    result: serde_json::Value,
) -> HandlerOutcome {
    HandlerOutcome {
        outcome: OutcomeKind::Succeeded,
        result: result.clone(),
        error_code: None,
        error_reason: None,
        business_ids: vec![BusinessId {
            kind: business_kind.into(),
            id: id.into(),
        }],
        effects: vec![NewEffect {
            effect_kind: effect_kind.into(),
            effect_key: format!("{business_kind}:{id}"),
            target_book_id: None,
            target: Some(id.into()),
            request_digest: None,
            outcome: OutcomeKind::Succeeded,
            result_ref: Some(id.into()),
        }],
        state_before_digest: None,
        state_after_digest: None,
        audit_detail: Some(result),
    }
}

/// Make sure the entity's bundled packs are installed before the command's
/// own transaction reads the catalog.
pub(crate) async fn prepare(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
) -> Result<(), CommandError> {
    let target = crate::finance::authorization::open_routing_target(registry, ctx.route())
        .await
        .map_err(CommandError::from)?;
    crate::tax::store::ensure_bundled(registry, target).await?;
    Ok(())
}

pub async fn enable(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    key: &str,
    req: EnableRequest,
) -> Result<Execution, CommandError> {
    require_configure(ctx)?;
    prepare(registry, ctx).await?;
    let payload = json!({
        "pack_id": req.pack_id,
        "jurisdiction": req.jurisdiction,
        "registration_number": req.registration_number,
        "account_map": req.account_map,
    });
    let env = envelope(
        ctx,
        ENABLE_OPERATION,
        key,
        format!("{}:{}", req.pack_id, req.jurisdiction),
        payload,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let change = registrations::enable_tx(
                tx,
                &inv.context.tenant_id().to_string(),
                Some(inv.context.entity_id()),
                &req,
                EnableMode::Explicit,
            )
            .await?;
            Ok(outcome(inv.command_id, change))
        })
    })
    .await
}

pub async fn disable(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    key: &str,
    input: RegistrationRef,
) -> Result<Execution, CommandError> {
    require_configure(ctx)?;
    prepare(registry, ctx).await?;
    let payload = json!({ "registration_id": input.registration_id });
    let env = envelope(
        ctx,
        DISABLE_OPERATION,
        key,
        input.registration_id.clone(),
        payload,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let change = registrations::disable_tx(
                tx,
                Some(inv.context.entity_id()),
                &input.registration_id,
            )
            .await?;
            Ok(outcome(inv.command_id, change))
        })
    })
    .await
}

pub async fn upgrade(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    key: &str,
    input: RegistrationRef,
) -> Result<Execution, CommandError> {
    require_configure(ctx)?;
    prepare(registry, ctx).await?;
    let payload = json!({ "registration_id": input.registration_id });
    let env = envelope(
        ctx,
        UPGRADE_OPERATION,
        key,
        input.registration_id.clone(),
        payload,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let change = registrations::upgrade_tx(
                tx,
                &inv.context.tenant_id().to_string(),
                Some(inv.context.entity_id()),
                &input.registration_id,
            )
            .await?;
            Ok(outcome(inv.command_id, change))
        })
    })
    .await
}
