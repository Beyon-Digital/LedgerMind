//! The `extensions.*` command surface over `uow::execute` plus the
//! capability-gated read surface (`audit:read`).
//!
//! Capability mapping (the fixed §8.1 vocabulary):
//! - `extensions.packs.register` / `extensions.config.append` /
//!   `extensions.config.review` / `extensions.packs.activate` /
//!   `extensions.packs.suspend` → `policy:manage`
//! - reads (`list_packs`, `get_pack`, `list_capabilities`,
//!   `capability_for`, `list_activations`) → `audit:read`
//!
//! No autonomous financial effects: commands write only the pack
//! registry, config rows, and the append-only activation log — never
//! postings, payments, or period state. Advertising a capability grants
//! no execution: it is a registry fact, not a dispatch path.

use chrono::{DateTime, Utc};
use sea_orm::DatabaseTransaction;
use serde_json::{json, Value};

use crate::db::routing::{self, Target};
use crate::db::DbRegistry;
use crate::finance::authorization::{
    capability, open_routing_target, verify_execution_binding, ResolvedExecutionContext,
};
use crate::finance::commands::envelope::CommandEnvelope;
use crate::finance::commands::types::{BusinessId, NewEffect, OutcomeKind};
use crate::finance::commands::uow;
use crate::finance::commands::uow::Execution;

use super::activation::{self, ActivationDecision};
use super::advertise;
use super::error::ExtensionError;
use super::registry;
use super::rows;
use super::types::*;

/// The typed command specs — callers hold `extensions::service::*`.
pub use super::types::{
    ActivateSpec, AppendConfigSpec, ConfigRowRef, ConfigRowSpec, ProviderReviewSpec, RegisterSpec,
    ReviewConfigSpec, SuspendSpec,
};

const EFFECT_PACK: &str = "EXTENSION_PACK";
const EFFECT_CONFIG: &str = "EXTENSION_CONFIG";

fn require(ctx: &ResolvedExecutionContext, cap: &str) -> Result<(), ExtensionError> {
    if !ctx.has_capability(cap) {
        return Err(ExtensionError::forbidden(format!("capability:{cap}")));
    }
    Ok(())
}

fn envelope(
    ctx: &ResolvedExecutionContext,
    operation: &str,
    idempotency_key: &str,
    payload: Value,
) -> CommandEnvelope {
    CommandEnvelope {
        command_type: operation.to_string(),
        contract_version: CONTRACT_V1,
        idempotency_key: idempotency_key.to_string(),
        entity_id: ctx.entity_id(),
        book_id: ctx.book_id(),
        target: None,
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

fn bid(kind: &str, id: impl std::fmt::Display) -> BusinessId {
    BusinessId {
        kind: kind.to_string(),
        id: id.to_string(),
    }
}

fn effect(kind: &str, key: String, result_ref: Option<String>) -> NewEffect {
    NewEffect {
        effect_kind: kind.to_string(),
        effect_key: key,
        target_book_id: None,
        target: result_ref.clone(),
        request_digest: None,
        outcome: OutcomeKind::Succeeded,
        result_ref,
    }
}

fn pack_identity(pack_id: &str, pack_version: &str) -> String {
    format!("{pack_id}@{pack_version}")
}

// ---------------------------------------------------------------------------
// payload codecs — typed specs in, JSON payload out (the envelope digest
// binds the payload; replays re-derive the same handler inputs).
// ---------------------------------------------------------------------------

fn config_row_payload(r: &ConfigRowSpec) -> Value {
    json!({
        "row_key": r.row_key,
        "row_kind": r.row_kind.as_str(),
        "jurisdiction": r.jurisdiction,
        "effective_from": r.effective_from.format("%Y-%m-%d").to_string(),
        "effective_to": r.effective_to.map(|d| d.format("%Y-%m-%d").to_string()),
        "payload": r.payload,
        "source_ref": r.source_ref,
        "reviewed_version": r.reviewed_version,
    })
}

fn register_payload(s: &RegisterSpec) -> Value {
    json!({ "manifest": s.manifest })
}

fn append_payload(s: &AppendConfigSpec) -> Value {
    json!({
        "pack_id": s.pack_id,
        "pack_version": s.pack_version,
        "rows": s.rows.iter().map(config_row_payload).collect::<Vec<_>>(),
    })
}

fn review_payload(s: &ReviewConfigSpec) -> Value {
    json!({
        "pack_id": s.pack_id,
        "pack_version": s.pack_version,
        "rows": s.rows.iter().map(|r| json!({
            "row_key": r.row_key,
            "effective_from": r.effective_from.format("%Y-%m-%d").to_string(),
        })).collect::<Vec<_>>(),
        "reviewed_version": s.reviewed_version,
    })
}

fn activate_payload(s: &ActivateSpec) -> Value {
    json!({
        "pack_id": s.pack_id,
        "pack_version": s.pack_version,
        "scope": s.scope.as_str(),
        "as_of": s.as_of.format("%Y-%m-%d").to_string(),
        "reviewed_version": s.reviewed_version,
        "evidence_ref": s.evidence_ref,
        "provider_review": s.provider_review.as_ref().map(|r| json!({
            "jurisdiction": r.jurisdiction,
            "accepted": r.accepted,
            "reviewer_version": r.reviewer_version,
            "detail": r.detail,
        })),
    })
}

fn suspend_payload(s: &SuspendSpec) -> Value {
    json!({
        "pack_id": s.pack_id,
        "pack_version": s.pack_version,
        "reason": s.reason,
    })
}

// ---------------------------------------------------------------------------
// commands — policy:manage
// ---------------------------------------------------------------------------

/// Payroll's figures come into use only when somebody who manages payroll has
/// reviewed them (`payroll.rules.review`); these commands ask for another
/// capability and could change them without that.
fn not_payroll(pack_id: &str) -> Result<(), ExtensionError> {
    if pack_id.trim().starts_with("payroll.") {
        return Err(ExtensionError::forbidden("pack_belongs_to_payroll"));
    }
    Ok(())
}

/// `extensions.packs.register` — validate + persist a manifest, its
/// declared config rows, and the REGISTERED event.
pub async fn register_pack(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: RegisterSpec,
) -> Result<Execution, ExtensionError> {
    require(ctx, capability::POLICY_MANAGE)?;
    not_payroll(
        spec.manifest
            .get("pack_id")
            .and_then(Value::as_str)
            .unwrap_or(""),
    )?;
    let env = envelope(
        ctx,
        command::PACKS_REGISTER,
        idempotency_key,
        register_payload(&spec),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let decision = registry::register_tx(
                tx,
                inv.context.entity_id(),
                &spec.manifest,
                inv.command_id,
                &inv.context.principal().id().to_string(),
            )
            .await
            .map_err(ExtensionError::into_command)?;
            match decision {
                registry::RegisterDecision::Done(out) => {
                    let id = pack_identity(&out.pack_id, &out.pack_version);
                    Ok(uow::succeeded(
                        json!({
                            "pack_id": out.pack_id,
                            "pack_version": out.pack_version,
                            "state": "REGISTERED",
                            "manifest_hash": out.manifest_hash,
                            "config_rows": out.config_rows,
                            "changed": out.changed,
                        }),
                        vec![bid(EFFECT_PACK, id.clone())],
                        vec![effect(EFFECT_PACK, "pack:0".into(), Some(id))],
                    ))
                }
                registry::RegisterDecision::Denied { code, reason } => Ok(uow::recorded(
                    OutcomeKind::Denied,
                    code,
                    &reason,
                    json!({"denied": reason}),
                )),
            }
        })
    })
    .await
    .map_err(ExtensionError::from)
}

/// `extensions.config.append` — add effective-dated config rows to a
/// registered country pack (data-only evolution).
pub async fn append_config(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: AppendConfigSpec,
) -> Result<Execution, ExtensionError> {
    require(ctx, capability::POLICY_MANAGE)?;
    not_payroll(&spec.pack_id)?;
    let env = envelope(
        ctx,
        command::CONFIG_APPEND,
        idempotency_key,
        append_payload(&spec),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let n = registry::append_config_tx(
                tx,
                inv.context.entity_id(),
                &spec,
                &inv.context.principal().id().to_string(),
            )
            .await
            .map_err(ExtensionError::into_command)?;
            let id = pack_identity(&spec.pack_id, &spec.pack_version);
            Ok(uow::succeeded(
                json!({"appended": n, "pack_id": spec.pack_id}),
                vec![bid(EFFECT_PACK, id.clone())],
                vec![effect(EFFECT_CONFIG, "config:0".into(), Some(id))],
            ))
        })
    })
    .await
    .map_err(ExtensionError::from)
}

/// `extensions.config.review` — the reviewed event on config rows.
pub async fn review_config(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: ReviewConfigSpec,
) -> Result<Execution, ExtensionError> {
    require(ctx, capability::POLICY_MANAGE)?;
    not_payroll(&spec.pack_id)?;
    let env = envelope(
        ctx,
        command::CONFIG_REVIEW,
        idempotency_key,
        review_payload(&spec),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let n = registry::review_config_tx(
                tx,
                inv.context.entity_id(),
                &spec,
                &inv.context.principal().id().to_string(),
            )
            .await
            .map_err(ExtensionError::into_command)?;
            let id = pack_identity(&spec.pack_id, &spec.pack_version);
            Ok(uow::succeeded(
                json!({"reviewed": n, "pack_id": spec.pack_id}),
                vec![bid(EFFECT_PACK, id.clone())],
                vec![effect(EFFECT_CONFIG, "review:0".into(), Some(id))],
            ))
        })
    })
    .await
    .map_err(ExtensionError::from)
}

/// `extensions.packs.activate` — the reviewed activation event; every
/// gate failure is a recorded terminal DENIED receipt.
pub async fn activate_pack(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: ActivateSpec,
) -> Result<Execution, ExtensionError> {
    require(ctx, capability::POLICY_MANAGE)?;
    not_payroll(&spec.pack_id)?;
    let env = envelope(
        ctx,
        command::PACKS_ACTIVATE,
        idempotency_key,
        activate_payload(&spec),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let reviewer = inv.context.principal().id().to_string();
            let decision = activation::activate_tx(
                tx,
                inv.context.entity_id(),
                &spec,
                inv.command_id,
                &reviewer,
            )
            .await
            .map_err(ExtensionError::into_command)?;
            let id = pack_identity(&spec.pack_id, &spec.pack_version);
            match decision {
                ActivationDecision::Activated {
                    activation_id,
                    level_ceiling,
                } => Ok(uow::succeeded(
                    json!({
                        "state": "ACTIVATED",
                        "scope": spec.scope.as_str(),
                        "pack_id": spec.pack_id,
                        "pack_version": spec.pack_version,
                        "level_ceiling": level_ceiling.map(|l| l.as_str()),
                        "activation_id": activation_id.to_string(),
                        "reviewed_by": reviewer,
                        "changed": true,
                    }),
                    vec![bid(EFFECT_PACK, id.clone())],
                    vec![effect(EFFECT_PACK, "activation:0".into(), Some(id))],
                )),
                ActivationDecision::Unchanged => Ok(uow::succeeded(
                    json!({
                        "state": "ACTIVATED",
                        "scope": spec.scope.as_str(),
                        "pack_id": spec.pack_id,
                        "changed": false,
                    }),
                    vec![bid(EFFECT_PACK, id.clone())],
                    vec![effect(EFFECT_PACK, "activation:0".into(), Some(id))],
                )),
                ActivationDecision::Denied { code, reason } => Ok(uow::recorded(
                    OutcomeKind::Denied,
                    code,
                    &reason,
                    json!({"denied": reason, "pack_id": spec.pack_id}),
                )),
            }
        })
    })
    .await
    .map_err(ExtensionError::from)
}

/// `extensions.packs.suspend` — stop advertising; append the SUSPENDED
/// event.
pub async fn suspend_pack(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: SuspendSpec,
) -> Result<Execution, ExtensionError> {
    require(ctx, capability::POLICY_MANAGE)?;
    not_payroll(&spec.pack_id)?;
    let env = envelope(
        ctx,
        command::PACKS_SUSPEND,
        idempotency_key,
        suspend_payload(&spec),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let principal = inv.context.principal().id().to_string();
            let decision = activation::suspend_tx(
                tx,
                inv.context.entity_id(),
                &spec,
                inv.command_id,
                &principal,
            )
            .await
            .map_err(ExtensionError::into_command)?;
            let id = pack_identity(&spec.pack_id, &spec.pack_version);
            match decision {
                ActivationDecision::Activated { activation_id, .. } => Ok(uow::succeeded(
                    json!({
                        "state": "SUSPENDED",
                        "pack_id": spec.pack_id,
                        "activation_id": activation_id.to_string(),
                        "changed": true,
                    }),
                    vec![bid(EFFECT_PACK, id.clone())],
                    vec![effect(EFFECT_PACK, "suspend:0".into(), Some(id))],
                )),
                ActivationDecision::Unchanged => Ok(uow::succeeded(
                    json!({"state": "SUSPENDED", "pack_id": spec.pack_id, "changed": false}),
                    vec![bid(EFFECT_PACK, id.clone())],
                    vec![effect(EFFECT_PACK, "suspend:0".into(), Some(id))],
                )),
                ActivationDecision::Denied { code, reason } => Ok(uow::recorded(
                    OutcomeKind::Denied,
                    code,
                    &reason,
                    json!({"denied": reason, "pack_id": spec.pack_id}),
                )),
            }
        })
    })
    .await
    .map_err(ExtensionError::from)
}

// ---------------------------------------------------------------------------
// reads — audit:read
// ---------------------------------------------------------------------------

async fn with_tenant_tx<T, F>(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    f: F,
) -> Result<T, ExtensionError>
where
    T: 'static,
    F: 'static
        + Send
        + for<'c> FnOnce(
            &'c DatabaseTransaction,
        ) -> std::pin::Pin<
            Box<dyn std::future::Future<Output = Result<T, ExtensionError>> + Send + 'c>,
        >,
{
    let target: Target = open_routing_target(registry, ctx.route()).await?;
    let owned = ctx.clone();
    routing::with_tenant_connection(registry, target, move |tx| {
        Box::pin(async move {
            verify_execution_binding(tx, &owned)
                .await
                .map_err(ExtensionError::from)?;
            f(tx).await
        })
    })
    .await
}

fn ts(v: Option<DateTime<Utc>>) -> Value {
    v.map(|t| t.to_rfc3339()).map_or(Value::Null, Value::String)
}

fn pack_view(p: &PackRow) -> Value {
    json!({
        "pack_id": p.pack_id,
        "pack_version": p.pack_version,
        "kind": p.kind.as_str(),
        "jurisdiction": p.jurisdiction,
        "display_name": p.display_name,
        "state": p.state.as_str(),
        "activated_scope": p.activated_scope.map(|s| s.as_str()),
        "manifest": p.manifest,
        "manifest_hash": p.manifest_hash,
        "compat_min": p.compat_min,
        "compat_max": p.compat_max,
        "reviewed_by": p.reviewed_by,
        "reviewed_version": p.reviewed_version,
        "reviewed_at": ts(p.reviewed_at),
        "evidence_ref": p.evidence_ref,
        "created_by": p.created_by,
        "created_at": p.created_at.to_rfc3339(),
        "row_version": p.row_version,
    })
}

fn config_row_view(r: &ConfigRow) -> Value {
    json!({
        "row_key": r.row_key,
        "row_kind": r.row_kind.as_str(),
        "jurisdiction": r.jurisdiction,
        "effective_from": r.effective_from.format("%Y-%m-%d").to_string(),
        "effective_to": r.effective_to.map(|d| d.format("%Y-%m-%d").to_string()),
        "payload": r.payload,
        "source_ref": r.source_ref,
        "reviewed_by": r.reviewed_by,
        "reviewed_version": r.reviewed_version,
        "reviewed_at": ts(r.reviewed_at),
    })
}

fn activation_view(a: &ActivationRow) -> Value {
    json!({
        "activation_id": a.activation_id.to_string(),
        "event": a.event.as_str(),
        "scope": a.scope.map(|s| s.as_str()),
        "as_of": a.as_of.map(|d| d.format("%Y-%m-%d").to_string()),
        "level_ceiling": a.level_ceiling.map(|l| l.as_str()),
        "reviewed_by": a.reviewed_by,
        "reviewed_version": a.reviewed_version,
        "reviewed_at": ts(a.reviewed_at),
        "evidence_ref": a.evidence_ref,
        "detail": a.detail,
        "command_id": a.command_id.to_string(),
        "created_by": a.created_by,
        "created_at": a.created_at.to_rfc3339(),
    })
}

/// Every registered pack for the entity (`audit:read`).
pub async fn list_packs(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
) -> Result<Vec<Value>, ExtensionError> {
    require(ctx, capability::AUDIT_READ)?;
    let entity_id = ctx.entity_id();
    with_tenant_tx(registry, ctx, move |tx| {
        Box::pin(async move {
            Ok(rows::list_packs(tx, entity_id)
                .await?
                .iter()
                .map(pack_view)
                .collect())
        })
    })
    .await
}

/// One pack with its config rows and activation log (`audit:read`).
pub async fn get_pack(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    pack_id: &str,
    pack_version: &str,
) -> Result<Value, ExtensionError> {
    require(ctx, capability::AUDIT_READ)?;
    let entity_id = ctx.entity_id();
    let pack_id = pack_id.to_string();
    let pack_version = pack_version.to_string();
    with_tenant_tx(registry, ctx, move |tx| {
        Box::pin(async move {
            let pack = rows::load_pack(tx, entity_id, &pack_id, &pack_version)
                .await?
                .ok_or_else(|| {
                    ExtensionError::not_found(
                        "extension_pack",
                        pack_identity(&pack_id, &pack_version),
                    )
                })?;
            let cfg = rows::config_rows_for(tx, entity_id, &pack_id, &pack_version).await?;
            let acts = rows::activations_for(tx, entity_id, &pack_id, &pack_version).await?;
            let mut v = pack_view(&pack);
            v["config_rows"] = json!(cfg.iter().map(config_row_view).collect::<Vec<_>>());
            v["activations"] = json!(acts.iter().map(activation_view).collect::<Vec<_>>());
            Ok(v)
        })
    })
    .await
}

/// Advertised capabilities for an environment — ACTIVATED +
/// compatibility-passing packs only (`audit:read`).
pub async fn list_capabilities(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    env: ActivationScope,
) -> Result<Vec<Value>, ExtensionError> {
    require(ctx, capability::AUDIT_READ)?;
    let entity_id = ctx.entity_id();
    with_tenant_tx(registry, ctx, move |tx| {
        Box::pin(async move { advertise::list_capabilities_tx(tx, entity_id, env).await })
    })
    .await
}

/// Resolve one capability for an environment (`audit:read`) — `None`
/// when nothing honest advertises it.
pub async fn capability_for(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    key: &str,
    env: ActivationScope,
) -> Result<Option<Value>, ExtensionError> {
    require(ctx, capability::AUDIT_READ)?;
    let entity_id = ctx.entity_id();
    let key = key.to_string();
    with_tenant_tx(registry, ctx, move |tx| {
        Box::pin(async move { advertise::capability_for_tx(tx, entity_id, &key, env).await })
    })
    .await
}

/// The append-only activation log for a pack (`audit:read`).
pub async fn list_activations(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    pack_id: &str,
    pack_version: &str,
) -> Result<Vec<Value>, ExtensionError> {
    require(ctx, capability::AUDIT_READ)?;
    let entity_id = ctx.entity_id();
    let pack_id = pack_id.to_string();
    let pack_version = pack_version.to_string();
    with_tenant_tx(registry, ctx, move |tx| {
        Box::pin(async move {
            Ok(
                rows::activations_for(tx, entity_id, &pack_id, &pack_version)
                    .await?
                    .iter()
                    .map(activation_view)
                    .collect(),
            )
        })
    })
    .await
}
