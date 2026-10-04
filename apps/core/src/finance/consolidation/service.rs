//! Consolidation command service — every mutation flows through
//! `uow::execute` on the GROUP entity's own plane (the invocation's
//! tenant). The cross-plane reads a run needs happen in short source
//! transactions BEFORE the single group-plane commit (ADR-07): no
//! distributed transaction, ever.
//!
//! The authority model is the contract's spine (§14.6 / P05):
//!   * writing a member requires the ACTOR's own ACTIVE entity_membership
//!     on that source entity — group scope cannot grant source access;
//!   * the recorded grant (`authorized_membership_id` +
//!     `authorized_version`) is re-proven inside `resolve_source_plane`
//!     at every run — an ended/bumped membership makes the source
//!     `MISSING` and the run `INCOMPLETE`;
//!   * `run.execute` therefore never reads more than the recorded grants
//!     allow — the "no permission widening" rule is structural, not a
//!     filter applied after the fact.

use rust_decimal::Decimal;
use serde_json::json;
use uuid::Uuid;

use crate::db::registry::DbRegistry;
use crate::db::routing::{self, Target};
use crate::finance::authorization::{
    capability, open_routing_target, verify_execution_binding, ResolvedExecutionContext,
};
use crate::finance::commands::digest;
use crate::finance::commands::envelope::{CommandEnvelope, CommandTarget};
use crate::finance::commands::types::{BusinessId, NewEffect, OutcomeKind};
use crate::finance::commands::uow::{self, Execution};
use crate::finance::context::CurrencyCode;
use crate::render::format_money;

use super::build::{self, SnapshotOutcome};
use super::catalog;
use super::error::ConsError;
use super::rows;
use super::snapshot;
use super::types::*;

fn require(ctx: &ResolvedExecutionContext, cap: &str) -> Result<(), ConsError> {
    if !ctx.has_capability(cap) {
        return Err(ConsError::forbidden(format!("capability:{cap}")));
    }
    Ok(())
}

fn effect(kind: &str, key: String, book: Option<Uuid>, result_ref: Option<String>) -> NewEffect {
    NewEffect {
        effect_kind: kind.to_string(),
        effect_key: key,
        target_book_id: book,
        target: result_ref.clone(),
        request_digest: None,
        outcome: OutcomeKind::Succeeded,
        result_ref,
    }
}

fn bid(kind: &str, id: impl std::fmt::Display) -> BusinessId {
    BusinessId {
        kind: kind.to_string(),
        id: id.to_string(),
    }
}

fn envelope(
    ctx: &ResolvedExecutionContext,
    operation: &str,
    idempotency_key: &str,
    payload: serde_json::Value,
    target: Option<CommandTarget>,
) -> CommandEnvelope {
    CommandEnvelope {
        command_type: operation.to_string(),
        contract_version: CONTRACT_V1,
        idempotency_key: idempotency_key.to_string(),
        entity_id: ctx.entity_id(),
        book_id: ctx.book_id(),
        target,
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

fn group_target(cons_group_id: &Uuid) -> CommandTarget {
    CommandTarget {
        resource_kind: "cons_groups".to_string(),
        resource_id: cons_group_id.to_string(),
        expected_version: None,
    }
}

/// Read-side transaction helper — same shape as the ic lane (routing
/// open + execution-binding verification inside the tenant tx).
async fn with_tenant_tx<T, F>(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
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
    let target: Target = open_routing_target(registry, ctx.route())
        .await
        .map_err(ConsError::from)?;
    let owned = ctx.clone();
    routing::with_tenant_connection(registry, target, move |tx| {
        Box::pin(async move {
            verify_execution_binding(tx, &owned)
                .await
                .map_err(ConsError::from)?;
            f(tx).await
        })
    })
    .await
}

// ---------------------------------------------------------------------------
// cons.group.create / activate / archive
// ---------------------------------------------------------------------------

/// `cons.group.create` — `entity:manage`. Creates a DRAFT group; a
/// `group.activate` under `entity:manage` arms it for runs.
pub async fn group_create(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: GroupCreateSpec,
) -> Result<Execution, ConsError> {
    require(ctx, capability::ENTITY_MANAGE)?;
    if spec.code.trim().is_empty() || spec.code.len() > 64 {
        return Err(ConsError::forbidden("group_code_bound"));
    }
    if spec.name.trim().is_empty() || spec.name.len() > 200 {
        return Err(ConsError::forbidden("group_name_bound"));
    }
    CurrencyCode::parse(&spec.reporting_currency)
        .map_err(|_| ConsError::forbidden("reporting_currency_bound"))?;
    if let Some(r) = &spec.rounding_account {
        if r.trim().is_empty() || r.len() > 64 {
            return Err(ConsError::forbidden("rounding_account_bound"));
        }
    }
    let entity = ctx.entity_id();
    let gid = rows::group_id(&entity, &spec.code);
    let env = envelope(
        ctx,
        command::GROUP_CREATE,
        idempotency_key,
        json!({
            "code": spec.code, "name": spec.name,
            "reporting_currency": spec.reporting_currency,
            "rate_version_id": spec.rate_version_id,
            "rounding_account": spec.rounding_account,
        }),
        Some(group_target(&gid)),
    );
    let spec_owned = spec.clone();
    uow::execute(registry, ctx, env, move |tx, inv| {
        let spec = spec_owned.clone();
        Box::pin(async move {
            let entity_id = inv.context.entity_id();
            let gid = rows::group_id(&entity_id, &spec.code);
            let row = ConsGroup {
                cons_group_id: gid,
                entity_id,
                code: spec.code.clone(),
                name: spec.name.clone(),
                reporting_currency: spec.reporting_currency.clone(),
                rate_version_id: spec.rate_version_id,
                rounding_account: spec.rounding_account.clone(),
                status: GroupStatus::Draft,
                next_group_seq: 1,
                version: 1,
                created_by: inv.context.principal().id(),
                created_command_id: inv.command_id,
            };
            if !rows::insert_group(tx, &row)
                .await
                .map_err(ConsError::into_command)?
            {
                return Err(ConsError::idempotency_conflict("cons_group", gid).into_command());
            }
            Ok(uow::succeeded(
                json!({"cons_group_id": gid, "status": "DRAFT"}),
                vec![bid("cons_group", gid)],
                vec![effect(
                    effect::GROUP,
                    format!("cons-group:{}:create", gid),
                    inv.context.book_id(),
                    Some(gid.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(ConsError::from)
}

/// `cons.group.activate` / `cons.group.archive` share the lifecycle edge.
async fn group_transition(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    cons_group_id: Uuid,
    operation: &'static str,
    to: GroupStatus,
) -> Result<Execution, ConsError> {
    require(ctx, capability::ENTITY_MANAGE)?;
    let env = envelope(
        ctx,
        operation,
        idempotency_key,
        json!({ "cons_group_id": cons_group_id }),
        Some(group_target(&cons_group_id)),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let group = rows::get_group_for_update(tx, &cons_group_id)
                .await
                .map_err(ConsError::into_command)?
                .ok_or_else(|| ConsError::not_found("cons_group", cons_group_id).into_command())?;
            if group.entity_id != inv.context.entity_id() {
                return Err(ConsError::forbidden("group_scope").into_command());
            }
            if group.status == to {
                return Err(ConsError::forbidden("lifecycle_edge_already").into_command());
            }
            if to == GroupStatus::Active && group.status != GroupStatus::Draft {
                return Err(ConsError::forbidden("lifecycle_edge_invalid").into_command());
            }
            let mut updated = group.clone();
            updated.status = to;
            rows::update_group(tx, &updated)
                .await
                .map_err(ConsError::into_command)?;
            Ok(uow::succeeded(
                json!({"cons_group_id": cons_group_id, "status": to.as_str()}),
                vec![bid("cons_group", cons_group_id)],
                vec![effect(
                    effect::GROUP,
                    format!(
                        "cons-group:{}:{}",
                        cons_group_id,
                        to.as_str().to_lowercase()
                    ),
                    inv.context.book_id(),
                    Some(cons_group_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(ConsError::from)
}

/// `cons.group.activate` — DRAFT → ACTIVE.
pub async fn group_activate(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    cons_group_id: Uuid,
) -> Result<Execution, ConsError> {
    group_transition(
        registry,
        ctx,
        idempotency_key,
        cons_group_id,
        command::GROUP_ACTIVATE,
        GroupStatus::Active,
    )
    .await
}

/// `cons.group.archive` — any state → ARCHIVED (terminal).
pub async fn group_archive(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    cons_group_id: Uuid,
) -> Result<Execution, ConsError> {
    group_transition(
        registry,
        ctx,
        idempotency_key,
        cons_group_id,
        command::GROUP_ARCHIVE,
        GroupStatus::Archived,
    )
    .await
}

// ---------------------------------------------------------------------------
// cons.member.add / update / remove — the recorded-grant write path.
// ---------------------------------------------------------------------------

/// `cons.member.add` — `entity:manage` on the group AND the actor's own
/// ACTIVE membership on the source entity (proven on the catalog). The
/// grant is recorded verbatim and re-proven at every run.
pub async fn member_add(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: MemberAddSpec,
) -> Result<Execution, ConsError> {
    require(ctx, capability::ENTITY_MANAGE)?;
    // Bounded treatment: ownership != 100% stays unsupported until the
    // accounting-profile review (§14.6).
    if spec.ownership_pct != Decimal::new(100, 0) {
        return Err(ConsError::feature_unavailable("minority_ownership"));
    }
    if spec.effective_to.is_some_and(|t| t <= spec.effective_from) {
        return Err(ConsError::forbidden("member_window_bound"));
    }
    // Catalog-level guards: same-org, source entity ACTIVE, plus the
    // actor's own ACTIVE grant on the source.
    let source_tenant_id =
        catalog::check_source_entity(registry, &ctx.entity_id(), &spec.source_entity_id).await?;
    let principal = ctx.principal();
    let (membership_id, authorized_version) = catalog::prove_source_authority(
        registry,
        principal.kind_str(),
        &principal.id(),
        &spec.source_entity_id,
    )
    .await?;
    let mid = rows::member_id(&spec.cons_group_id, &spec.source_entity_id);
    let env = envelope(
        ctx,
        command::MEMBER_ADD,
        idempotency_key,
        json!({
            "cons_group_id": spec.cons_group_id,
            "source_entity_id": spec.source_entity_id,
            "source_book_id": spec.source_book_id,
            "ownership_pct": spec.ownership_pct.to_string(),
            "effective_from": spec.effective_from.to_db_string(),
            "effective_to": spec.effective_to.map(|d| d.to_db_string()),
            "included": spec.included,
            "authorized_membership_id": membership_id,
            "authorized_version": authorized_version,
        }),
        Some(group_target(&spec.cons_group_id)),
    );
    let spec_owned = spec.clone();
    uow::execute(registry, ctx, env, move |tx, inv| {
        let spec = spec_owned.clone();
        Box::pin(async move {
            let group = rows::get_group_for_update(tx, &spec.cons_group_id)
                .await
                .map_err(ConsError::into_command)?
                .ok_or_else(|| {
                    ConsError::not_found("cons_group", spec.cons_group_id).into_command()
                })?;
            if group.entity_id != inv.context.entity_id() {
                return Err(ConsError::forbidden("group_scope").into_command());
            }
            if group.status == GroupStatus::Archived {
                return Err(ConsError::forbidden("group_archived").into_command());
            }
            let row = ConsMember {
                member_id: mid,
                cons_group_id: spec.cons_group_id,
                source_entity_id: spec.source_entity_id,
                source_tenant_id,
                source_book_id: spec.source_book_id,
                ownership_pct: spec.ownership_pct,
                effective_from: spec.effective_from,
                effective_to: spec.effective_to,
                included: spec.included,
                status: MemberStatus::Active,
                authorized_by: inv.context.principal().id(),
                authorized_principal_kind: inv.context.principal().kind_str().to_string(),
                authorized_membership_id: membership_id,
                authorized_version,
                version: 1,
                created_command_id: inv.command_id,
            };
            if !rows::insert_member(tx, &row)
                .await
                .map_err(ConsError::into_command)?
            {
                return Err(ConsError::idempotency_conflict("cons_member", mid).into_command());
            }
            Ok(uow::succeeded(
                json!({"member_id": mid}),
                vec![bid("cons_group_member", mid)],
                vec![effect(
                    effect::MEMBER,
                    format!("cons-member:{}:add", mid),
                    inv.context.book_id(),
                    Some(mid.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(ConsError::from)
}

/// Verify the member's group belongs to the caller's entity.
async fn member_scope(
    tx: &sea_orm::DatabaseTransaction,
    member_id: &Uuid,
    entity_id: &Uuid,
) -> Result<ConsMember, ConsError> {
    let member = rows::get_member(tx, member_id)
        .await?
        .ok_or_else(|| ConsError::not_found("cons_group_member", member_id))?;
    let group = rows::get_group(tx, &member.cons_group_id)
        .await?
        .ok_or_else(|| ConsError::not_found("cons_group", member.cons_group_id))?;
    if group.entity_id != *entity_id {
        return Err(ConsError::forbidden("group_scope"));
    }
    Ok(member)
}

/// `cons.member.update` — scope/window edits only; the recorded grant is
/// trigger-frozen (revoke + re-add to re-prove authority).
pub async fn member_update(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: MemberUpdateSpec,
) -> Result<Execution, ConsError> {
    require(ctx, capability::ENTITY_MANAGE)?;
    let env = envelope(
        ctx,
        command::MEMBER_UPDATE,
        idempotency_key,
        json!({
            "member_id": spec.member_id,
            "included": spec.included,
            "effective_from": spec.effective_from.map(|d| d.to_db_string()),
            "effective_to": spec.effective_to.map(|o| o.map(|d| d.to_db_string())),
        }),
        None,
    );
    let spec_owned = spec.clone();
    uow::execute(registry, ctx, env, move |tx, inv| {
        let spec = spec_owned.clone();
        Box::pin(async move {
            let member = member_scope(tx, &spec.member_id, &inv.context.entity_id())
                .await
                .map_err(ConsError::into_command)?;
            if member.status != MemberStatus::Active {
                return Err(ConsError::forbidden("member_removed").into_command());
            }
            let mut updated = member.clone();
            updated.included = spec.included.unwrap_or(member.included);
            updated.effective_from = spec.effective_from.unwrap_or(member.effective_from);
            updated.effective_to = spec.effective_to.unwrap_or(member.effective_to);
            if updated
                .effective_to
                .is_some_and(|t| t <= updated.effective_from)
            {
                return Err(ConsError::forbidden("member_window_bound").into_command());
            }
            rows::update_member(tx, &updated)
                .await
                .map_err(ConsError::into_command)?;
            Ok(uow::succeeded(
                json!({"member_id": spec.member_id, "version": member.version + 1}),
                vec![bid("cons_group_member", spec.member_id)],
                vec![effect(
                    effect::MEMBER,
                    format!("cons-member:{}:update", spec.member_id),
                    inv.context.book_id(),
                    Some(spec.member_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(ConsError::from)
}

/// `cons.member.remove` — tombstone only (runs still cite the member).
pub async fn member_remove(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    member_id: Uuid,
) -> Result<Execution, ConsError> {
    require(ctx, capability::ENTITY_MANAGE)?;
    let env = envelope(
        ctx,
        command::MEMBER_REMOVE,
        idempotency_key,
        json!({ "member_id": member_id }),
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let member = member_scope(tx, &member_id, &inv.context.entity_id())
                .await
                .map_err(ConsError::into_command)?;
            if member.status == MemberStatus::Removed {
                return Err(ConsError::forbidden("lifecycle_edge_already").into_command());
            }
            let mut updated = member.clone();
            updated.status = MemberStatus::Removed;
            rows::update_member(tx, &updated)
                .await
                .map_err(ConsError::into_command)?;
            Ok(uow::succeeded(
                json!({"member_id": member_id, "status": "REMOVED"}),
                vec![bid("cons_group_member", member_id)],
                vec![effect(
                    effect::MEMBER,
                    format!("cons-member:{}:remove", member_id),
                    inv.context.book_id(),
                    Some(member_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(ConsError::from)
}

// ---------------------------------------------------------------------------
// cons.mapping.put / retire — chart mappings are per (group, source,
// account) rows; a put over a live row bumps its version.
// ---------------------------------------------------------------------------

/// `cons.mapping.put` — `entity:manage`; upserts the ACTIVE mapping.
pub async fn mapping_put(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: MappingPutSpec,
) -> Result<Execution, ConsError> {
    require(ctx, capability::ENTITY_MANAGE)?;
    if spec.source_account_number.trim().is_empty() || spec.source_account_number.len() > 64 {
        return Err(ConsError::forbidden("source_account_bound"));
    }
    if spec.group_account_number.trim().is_empty() || spec.group_account_number.len() > 64 {
        return Err(ConsError::forbidden("group_account_bound"));
    }
    let env = envelope(
        ctx,
        command::MAPPING_PUT,
        idempotency_key,
        json!({
            "cons_group_id": spec.cons_group_id,
            "source_entity_id": spec.source_entity_id,
            "source_account_number": spec.source_account_number,
            "group_account_number": spec.group_account_number,
        }),
        Some(group_target(&spec.cons_group_id)),
    );
    let spec_owned = spec.clone();
    uow::execute(registry, ctx, env, move |tx, inv| {
        let spec = spec_owned.clone();
        Box::pin(async move {
            let group = rows::get_group_for_update(tx, &spec.cons_group_id)
                .await
                .map_err(ConsError::into_command)?
                .ok_or_else(|| {
                    ConsError::not_found("cons_group", spec.cons_group_id).into_command()
                })?;
            if group.entity_id != inv.context.entity_id() {
                return Err(ConsError::forbidden("group_scope").into_command());
            }
            if group.status == GroupStatus::Archived {
                return Err(ConsError::forbidden("group_archived").into_command());
            }
            rows::put_mapping(tx, &spec, &inv.context.principal().id(), &inv.command_id)
                .await
                .map_err(ConsError::into_command)?;
            Ok(uow::succeeded(
                json!({"cons_group_id": spec.cons_group_id}),
                vec![bid("cons_group", spec.cons_group_id)],
                vec![effect(
                    effect::MAPPING,
                    format!(
                        "cons-mapping:{}:{}:{}",
                        spec.cons_group_id, spec.source_entity_id, spec.source_account_number
                    ),
                    inv.context.book_id(),
                    Some(spec.cons_group_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(ConsError::from)
}

/// `cons.mapping.retire` — marks the mapping RETIRED (a later `put`
/// reactivates with a version bump).
pub async fn mapping_retire(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    cons_group_id: Uuid,
    source_entity_id: Uuid,
    source_account_number: String,
) -> Result<Execution, ConsError> {
    require(ctx, capability::ENTITY_MANAGE)?;
    let env = envelope(
        ctx,
        command::MAPPING_RETIRE,
        idempotency_key,
        json!({
            "cons_group_id": cons_group_id,
            "source_entity_id": source_entity_id,
            "source_account_number": source_account_number,
        }),
        Some(group_target(&cons_group_id)),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        let source_account_number = source_account_number.clone();
        Box::pin(async move {
            let group = rows::get_group_for_update(tx, &cons_group_id)
                .await
                .map_err(ConsError::into_command)?
                .ok_or_else(|| ConsError::not_found("cons_group", cons_group_id).into_command())?;
            if group.entity_id != inv.context.entity_id() {
                return Err(ConsError::forbidden("group_scope").into_command());
            }
            rows::retire_mapping(
                tx,
                &cons_group_id,
                &source_entity_id,
                &source_account_number,
            )
            .await
            .map_err(ConsError::into_command)?;
            Ok(uow::succeeded(
                json!({"retired": true}),
                vec![bid("cons_group", cons_group_id)],
                vec![effect(
                    effect::MAPPING,
                    format!(
                        "cons-mapping:{}:{}:{}:retire",
                        cons_group_id, source_entity_id, source_account_number
                    ),
                    inv.context.book_id(),
                    Some(cons_group_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(ConsError::from)
}

// ---------------------------------------------------------------------------
// cons.elimination_rule.create / review / retire — SoD is trigger-enforced
// (created_by <> reviewed_by); review here only stamps the approver.
// ---------------------------------------------------------------------------

/// `cons.elimination_rule.create` — `entity:manage`; the rule lands DRAFT
/// and cannot fire until a DIFFERENT principal reviews it.
pub async fn elimination_rule_create(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: EliminationRuleCreateSpec,
) -> Result<Execution, ConsError> {
    require(ctx, capability::ENTITY_MANAGE)?;
    let rid = rows::rule_id(
        &spec.cons_group_id,
        &spec.due_to_group_account,
        &spec.due_from_group_account,
    );
    let env = envelope(
        ctx,
        command::ELIMINATION_RULE_CREATE,
        idempotency_key,
        json!({
            "cons_group_id": spec.cons_group_id,
            "kind": "IC_DUE_TO_DUE_FROM",
            "due_to_group_account": spec.due_to_group_account,
            "due_from_group_account": spec.due_from_group_account,
        }),
        Some(group_target(&spec.cons_group_id)),
    );
    let spec_owned = spec.clone();
    uow::execute(registry, ctx, env, move |tx, inv| {
        let spec = spec_owned.clone();
        Box::pin(async move {
            let group = rows::get_group_for_update(tx, &spec.cons_group_id)
                .await
                .map_err(ConsError::into_command)?
                .ok_or_else(|| {
                    ConsError::not_found("cons_group", spec.cons_group_id).into_command()
                })?;
            if group.entity_id != inv.context.entity_id() {
                return Err(ConsError::forbidden("group_scope").into_command());
            }
            if group.status == GroupStatus::Archived {
                return Err(ConsError::forbidden("group_archived").into_command());
            }
            let row = ConsEliminationRule {
                rule_id: rid,
                cons_group_id: spec.cons_group_id,
                kind: EliminationKind::IcDueToDueFrom,
                due_to_group_account: spec.due_to_group_account.clone(),
                due_from_group_account: spec.due_from_group_account.clone(),
                status: RuleStatus::Draft,
                created_by: inv.context.principal().id(),
                reviewed_by: None,
                version: 1,
            };
            if !rows::insert_rule(tx, &row, &inv.command_id)
                .await
                .map_err(ConsError::into_command)?
            {
                return Err(ConsError::idempotency_conflict("cons_rule", rid).into_command());
            }
            Ok(uow::succeeded(
                json!({"rule_id": rid, "status": "DRAFT"}),
                vec![bid("cons_elimination_rule", rid)],
                vec![effect(
                    effect::ELIMINATION_RULE,
                    format!("cons-rule:{}:create", rid),
                    inv.context.book_id(),
                    Some(rid.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(ConsError::from)
}

/// Verify the rule's group belongs to the caller's entity.
async fn rule_scope(
    tx: &sea_orm::DatabaseTransaction,
    rule_id: &Uuid,
    entity_id: &Uuid,
) -> Result<ConsEliminationRule, ConsError> {
    let rule = rows::get_rule(tx, rule_id)
        .await?
        .ok_or_else(|| ConsError::not_found("cons_rule", rule_id))?;
    let group = rows::get_group(tx, &rule.cons_group_id)
        .await?
        .ok_or_else(|| ConsError::not_found("cons_group", rule.cons_group_id))?;
    if group.entity_id != *entity_id {
        return Err(ConsError::forbidden("group_scope"));
    }
    Ok(rule)
}

/// `cons.elimination_rule.review` — a DIFFERENT actor marks DRAFT → ACTIVE.
/// The trigger enforces `created_by <> reviewed_by`.
pub async fn elimination_rule_review(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    rule_id: Uuid,
) -> Result<Execution, ConsError> {
    require(ctx, capability::ENTITY_MANAGE)?;
    let env = envelope(
        ctx,
        command::ELIMINATION_RULE_REVIEW,
        idempotency_key,
        json!({ "rule_id": rule_id }),
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            rule_scope(tx, &rule_id, &inv.context.entity_id())
                .await
                .map_err(ConsError::into_command)?;
            rows::review_rule(tx, &rule_id, &inv.context.principal().id(), &inv.command_id)
                .await
                .map_err(ConsError::into_command)?;
            Ok(uow::succeeded(
                json!({"rule_id": rule_id, "status": "ACTIVE"}),
                vec![bid("cons_elimination_rule", rule_id)],
                vec![effect(
                    effect::ELIMINATION_RULE,
                    format!("cons-rule:{}:review", rule_id),
                    inv.context.book_id(),
                    Some(rule_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(ConsError::from)
}

/// `cons.elimination_rule.retire` — any state → RETIRED (tombstone;
/// history still cites the rule).
pub async fn elimination_rule_retire(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    rule_id: Uuid,
) -> Result<Execution, ConsError> {
    require(ctx, capability::ENTITY_MANAGE)?;
    let env = envelope(
        ctx,
        command::ELIMINATION_RULE_RETIRE,
        idempotency_key,
        json!({ "rule_id": rule_id }),
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            rule_scope(tx, &rule_id, &inv.context.entity_id())
                .await
                .map_err(ConsError::into_command)?;
            rows::retire_rule(tx, &rule_id)
                .await
                .map_err(ConsError::into_command)?;
            Ok(uow::succeeded(
                json!({"rule_id": rule_id, "status": "RETIRED"}),
                vec![bid("cons_elimination_rule", rule_id)],
                vec![effect(
                    effect::ELIMINATION_RULE,
                    format!("cons-rule:{}:retire", rule_id),
                    inv.context.book_id(),
                    Some(rule_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(ConsError::from)
}

// ---------------------------------------------------------------------------
// cons.run.execute — the run.
// ---------------------------------------------------------------------------

/// `cons.run.execute` — `journal:post` on the group entity.
///
/// Ordered exactly so the group-plane write is the LAST thing and the
/// only multi-statement transaction:
///   1. group-plane read: group + ACTIVE members + mappings + rules,
///   2. catalog: `resolve_source_plane` per member — re-proves the
///      recorded grant inside the catalog plane,
///   3. per-source read txs (`snapshot::read_source`) — head-bounded,
///      cutoff-bounded,
///   4. group-plane read: bound rates for each needed functional→
///      reporting pair at the group's pinned `rate_version_id`,
///   5. freshness sweep: `current_head` per included source — a moved
///      watermark rewrites the snapshot as STALE,
///   6. `build::build` — deterministic assembly (no I/O),
///   7. `uow::execute` — ONE group-plane commit: run row + manifest +
///      cons journals + lines + elimination entries.
#[allow(clippy::too_many_lines)]
pub async fn run_execute(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: RunExecuteSpec,
) -> Result<Execution, ConsError> {
    require(ctx, capability::JOURNAL_POST)?;
    let cutoff = spec.cutoff_date;
    let entity = ctx.entity_id();
    let group_id = spec.cons_group_id;

    // (1) group-plane config read — group + ACTIVE members + mappings +
    // rules, all inside the caller's own tenant transaction.
    let (group, members, mappings, rules) = with_tenant_tx(registry, ctx, move |tx| {
        Box::pin(async move {
            let group = rows::get_group(tx, &group_id)
                .await?
                .ok_or_else(|| ConsError::not_found("cons_group", group_id))?;
            if group.entity_id != entity {
                return Err(ConsError::forbidden("group_scope"));
            }
            if group.status != GroupStatus::Active {
                return Err(ConsError::forbidden("group_not_active"));
            }
            let members = rows::list_members(tx, &group_id)
                .await?
                .into_iter()
                .filter(|m| m.status == MemberStatus::Active)
                .collect::<Vec<_>>();
            let mappings = rows::list_mappings(tx, &group_id).await?;
            let rules = rows::list_rules(tx, &group_id).await?;
            Ok((group, members, mappings, rules))
        })
    })
    .await?;

    // (2)+(3) catalog resolve + per-source snapshot reads. An in-scope
    // member that can't be read is disclosed MISSING — never dropped.
    let mut outcomes: Vec<SnapshotOutcome> = Vec::new();
    for member in members.iter().filter(|m| {
        m.included && cutoff >= m.effective_from && m.effective_to.is_none_or(|t| cutoff <= t)
    }) {
        match catalog::resolve_source_plane(registry, &entity, member).await {
            Ok(plane) if plane.grant_valid => {
                let tenant_id = plane.tenant_id;
                let member_owned = member.clone();
                match catalog::with_source_connection(registry, tenant_id, move |tx| {
                    Box::pin(async move { snapshot::read_source(tx, &member_owned, &cutoff).await })
                })
                .await
                {
                    Ok(snap) => outcomes.push(SnapshotOutcome::Read {
                        member_id: member.member_id,
                        tenant_id,
                        snapshot: Box::new(snap),
                    }),
                    Err(e) => outcomes.push(SnapshotOutcome::Denied {
                        member_id: member.member_id,
                        tenant_id,
                        reason: format!("snapshot_read:{}", e.reason()),
                    }),
                }
            }
            Ok(plane) => outcomes.push(SnapshotOutcome::Denied {
                member_id: member.member_id,
                tenant_id: plane.tenant_id,
                reason: plane.denial.unwrap_or(blocker::GRANT_STALE).to_string(),
            }),
            Err(e) => outcomes.push(SnapshotOutcome::Denied {
                member_id: member.member_id,
                tenant_id: member.source_tenant_id,
                reason: format!("resolve:{}", e.reason()),
            }),
        }
    }

    // (4) bound rates for each needed functional→reporting pair, pinned
    // to the group's `rate_version_id` at the cutoff — resolved on the
    // GROUP plane (rate provenance is group configuration, not source).
    let reporting = CurrencyCode::parse(&group.reporting_currency)
        .map_err(|_| ConsError::dependency("reporting_currency_decode"))?;
    let functionals: std::collections::BTreeSet<String> = outcomes
        .iter()
        .filter_map(|o| match o {
            SnapshotOutcome::Read { snapshot, .. } => Some(snapshot.functional_currency.clone()),
            _ => None,
        })
        .collect();
    let mut rates: std::collections::HashMap<String, crate::finance::fx::types::BoundRate> =
        std::collections::HashMap::new();
    for functional in functionals {
        if functional == group.reporting_currency {
            continue;
        }
        let fn_ccy = CurrencyCode::parse(&functional)
            .map_err(|_| ConsError::dependency("functional_currency_decode"))?;
        let version = group.rate_version_id;
        let bound = with_tenant_tx(registry, ctx, move |tx| {
            Box::pin(async move {
                crate::finance::fx::rates::resolve(
                    tx, &entity, &fn_ccy, &reporting, version, &cutoff,
                )
                .await
                .map_err(ConsError::from)
            })
        })
        .await?;
        if let Some(b) = bound {
            rates.insert(functional, b);
        }
    }

    // (5) freshness sweep — re-read each included source's head right
    // before the commit; movement inside the observation window marks
    // the snapshot STALE (disclosed, never silently trusted).
    for outcome in outcomes.iter_mut() {
        if let SnapshotOutcome::Read {
            member_id,
            tenant_id,
            snapshot,
        } = outcome
        {
            let member = members
                .iter()
                .find(|m| m.member_id == *member_id)
                .ok_or_else(|| ConsError::dependency("member_index"))?;
            let book = member.source_book_id;
            let head = catalog::with_source_connection(registry, *tenant_id, move |tx| {
                Box::pin(async move { snapshot::current_head(tx, &book).await })
            })
            .await
            .map_err(|_| ConsError::dependency("head_sweep"))?;
            if head != snapshot.head_after {
                snapshot.head_after = head;
            }
        }
    }

    // ACTIVE chart mappings indexed by (source entity, source account) —
    // the only mapping view the build reads.
    let mapping_index: std::collections::HashMap<(Uuid, String), String> = mappings
        .iter()
        .filter(|m| m.status == "ACTIVE")
        .map(|m| {
            (
                (m.source_entity_id, m.source_account_number.clone()),
                m.group_account_number.clone(),
            )
        })
        .collect();

    // (6) deterministic build — pure, no I/O. The command id derives
    // from the envelope verbatim (tenant + operation + key + payload
    // digest) so every id the run stamps — run, journal, line,
    // elimination — is replay-stable.
    let env = envelope(
        ctx,
        command::RUN_EXECUTE,
        idempotency_key,
        json!({
            "cons_group_id": group_id,
            "cutoff_date": cutoff.to_db_string(),
        }),
        Some(group_target(&group_id)),
    );
    let command_id = digest::command_identity(
        &ctx.tenant_id(),
        command::RUN_EXECUTE,
        idempotency_key,
        &env.payload_digest(),
    );
    let built = build::build(
        &group,
        &members,
        outcomes,
        &mapping_index,
        &rules,
        &rates,
        &cutoff,
        rows::run_id(&command_id),
        &command_id,
    )?;

    // (7) the single group-plane commit.
    let expected_version = group.version;
    uow::execute(registry, ctx, env, move |tx, inv| {
        let mut built = built;
        Box::pin(async move {
            let group = rows::get_group_for_update(tx, &group_id)
                .await
                .map_err(ConsError::into_command)?
                .ok_or_else(|| ConsError::not_found("cons_group", group_id).into_command())?;
            if group.entity_id != inv.context.entity_id() {
                return Err(ConsError::forbidden("group_scope").into_command());
            }
            if group.version != expected_version {
                return Err(ConsError::version_conflict("cons_group", group_id).into_command());
            }
            if group.status != GroupStatus::Active {
                return Err(ConsError::forbidden("group_not_active").into_command());
            }
            let run_id = rows::run_id(&inv.command_id);
            for s in built.sources.iter_mut() {
                s.run_id = run_id;
            }
            for j in built.journals.iter_mut() {
                j.lines.iter_mut().for_each(|l| l.run_id = run_id);
            }
            let first_seq = rows::take_group_seqs(tx, &group_id, built.journals.len() as i64)
                .await
                .map_err(ConsError::into_command)?;
            let state = if built.blockers.is_empty() {
                RunState::Complete
            } else {
                RunState::Incomplete
            };
            let run_row = ConsRun {
                run_id,
                cons_group_id: group_id,
                cutoff_date: cutoff,
                state,
                reporting_currency: group.reporting_currency.clone(),
                rate_version_id: group.rate_version_id,
                blockers: serde_json::Value::Array(built.blockers.clone()),
                manifest_digest: built.manifest_digest.clone(),
                source_count: built.sources.len() as i32,
                journal_count: built.journals.len() as i32,
                line_count: built.line_count,
                elimination_count: built.eliminations.len() as i32,
                created_command_id: inv.command_id,
                created_by: inv.context.principal().id(),
            };
            rows::insert_run(tx, &run_row)
                .await
                .map_err(ConsError::into_command)?;
            for s in &built.sources {
                rows::insert_run_source(tx, s)
                    .await
                    .map_err(ConsError::into_command)?;
            }
            for (idx, j) in built.journals.iter().enumerate() {
                rows::insert_journal(
                    tx,
                    &j.cons_journal_id,
                    &run_id,
                    &group_id,
                    first_seq + idx as i64,
                    j.journal_kind,
                    j.source_entity_id,
                    j.source_book_id,
                    j.source_journal_id,
                    &j.description,
                )
                .await
                .map_err(ConsError::into_command)?;
                for line in &j.lines {
                    rows::insert_line(tx, line)
                        .await
                        .map_err(ConsError::into_command)?;
                }
            }
            for e in &built.eliminations {
                rows::insert_elimination(
                    tx,
                    &e.elimination_id,
                    &run_id,
                    &group_id,
                    e.rule_id,
                    &e.correlation_id,
                    &e.entity_a,
                    &e.entity_b,
                    e.operation_id_a,
                    e.operation_id_b,
                    e.cons_journal_id,
                    e.status,
                    e.reason.as_deref(),
                    e.amount_reporting.as_ref(),
                    &e.detail,
                )
                .await
                .map_err(ConsError::into_command)?;
            }
            let mut effects = vec![effect(
                effect::RUN,
                format!("cons-run:{run_id}"),
                inv.context.book_id(),
                Some(run_id.to_string()),
            )];
            for j in &built.journals {
                effects.push(effect(
                    effect::JOURNAL,
                    format!("cons-journal:{}", j.cons_journal_id),
                    inv.context.book_id(),
                    Some(j.cons_journal_id.to_string()),
                ));
            }
            for e in &built.eliminations {
                effects.push(effect(
                    effect::ELIMINATION,
                    format!("cons-elimination:{}", e.elimination_id),
                    inv.context.book_id(),
                    Some(e.elimination_id.to_string()),
                ));
            }
            Ok(uow::succeeded(
                json!({
                    "run_id": run_id,
                    "state": state.as_str(),
                    "blockers": built.blockers,
                    "manifest_digest": built.manifest_digest,
                    "sources": built.sources.len(),
                    "journals": built.journals.len(),
                    "lines": built.line_count,
                    "eliminations": built.eliminations.len(),
                }),
                vec![bid("cons_run", run_id)],
                effects,
            ))
        })
    })
    .await
    .map_err(ConsError::from)
}

// ---------------------------------------------------------------------------
// Reads — `report:export` on the group plane. A reader sees exactly the
// manifest's provenance; nothing re-opens source planes at read time.
// ---------------------------------------------------------------------------

/// `cons.group.get` — group + member roster with recorded grants.
pub async fn get_group(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    cons_group_id: Uuid,
) -> Result<serde_json::Value, ConsError> {
    require(ctx, capability::REPORT_EXPORT)?;
    let entity = ctx.entity_id();
    with_tenant_tx(registry, ctx, move |tx| {
        Box::pin(async move {
            let group = rows::get_group(tx, &cons_group_id)
                .await?
                .ok_or_else(|| ConsError::not_found("cons_group", cons_group_id))?;
            if group.entity_id != entity {
                return Err(ConsError::forbidden("group_scope"));
            }
            let members = rows::list_members(tx, &cons_group_id).await?;
            let mappings = rows::list_mappings(tx, &cons_group_id).await?;
            let rules = rows::list_rules(tx, &cons_group_id).await?;
            Ok(json!({
                "cons_group_id": group.cons_group_id,
                "code": group.code,
                "name": group.name,
                "status": group.status.as_str(),
                "reporting_currency": group.reporting_currency,
                "rate_version_id": group.rate_version_id,
                "rounding_account": group.rounding_account,
                "version": group.version,
                "members": members.iter().map(|m| json!({
                    "member_id": m.member_id,
                    "source_entity_id": m.source_entity_id,
                    "source_tenant_id": m.source_tenant_id,
                    "source_book_id": m.source_book_id,
                    "ownership_pct": format_money(&m.ownership_pct),
                    "effective_from": m.effective_from.to_db_string(),
                    "effective_to": m.effective_to.map(|d| d.to_db_string()),
                    "included": m.included,
                    "status": m.status.as_str(),
                    "authorized_membership_id": m.authorized_membership_id,
                    "authorized_version": m.authorized_version,
                    "version": m.version,
                })).collect::<Vec<_>>(),
                "mappings": mappings.iter().filter(|m| m.status == "ACTIVE").map(|m| json!({
                    "source_entity_id": m.source_entity_id,
                    "source_account_number": m.source_account_number,
                    "group_account_number": m.group_account_number,
                    "version": m.version,
                })).collect::<Vec<_>>(),
                "elimination_rules": rules.iter().map(|r| json!({
                    "rule_id": r.rule_id,
                    "kind": r.kind.as_str(),
                    "due_to_group_account": r.due_to_group_account,
                    "due_from_group_account": r.due_from_group_account,
                    "status": r.status.as_str(),
                    "created_by": r.created_by,
                    "reviewed_by": r.reviewed_by,
                    "version": r.version,
                })).collect::<Vec<_>>(),
            }))
        })
    })
    .await
}

/// `cons.run.get` — run + manifest + elimination disposition.
pub async fn get_run(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    run_id: Uuid,
) -> Result<serde_json::Value, ConsError> {
    require(ctx, capability::REPORT_EXPORT)?;
    let entity = ctx.entity_id();
    with_tenant_tx(registry, ctx, move |tx| {
        Box::pin(async move {
            let run = rows::get_run(tx, &run_id)
                .await?
                .ok_or_else(|| ConsError::not_found("cons_run", run_id))?;
            let group = rows::get_group(tx, &run.cons_group_id)
                .await?
                .ok_or_else(|| ConsError::not_found("cons_group", run.cons_group_id))?;
            if group.entity_id != entity {
                return Err(ConsError::forbidden("group_scope"));
            }
            let sources = rows::list_run_sources(tx, &run_id).await?;
            let elims = rows::list_run_eliminations(tx, &run_id).await?;
            Ok(json!({
                "run": {
                    "run_id": run.run_id,
                    "cons_group_id": run.cons_group_id,
                    "cutoff_date": run.cutoff_date.to_db_string(),
                    "state": run.state.as_str(),
                    "reporting_currency": run.reporting_currency,
                    "rate_version_id": run.rate_version_id,
                    "blockers": run.blockers,
                    "manifest_digest": run.manifest_digest,
                    "source_count": run.source_count,
                    "journal_count": run.journal_count,
                    "line_count": run.line_count,
                    "elimination_count": run.elimination_count,
                },
                "manifest": sources.iter().map(|s| json!({
                    "member_id": s.member_id,
                    "source_entity_id": s.source_entity_id,
                    "source_tenant_id": s.source_tenant_id,
                    "source_book_id": s.source_book_id,
                    "status": s.status.as_str(),
                    "reason": s.reason,
                    "cutoff_date": s.cutoff_date.to_db_string(),
                    "head_seq": s.head_seq,
                    "book_kind": s.book_kind,
                    "book_lifecycle": s.book_lifecycle,
                    "book_version": s.book_version,
                    "book_currency": s.book_currency,
                    "book_policy_version": s.book_policy_version,
                    "entity_config_version": s.entity_config_version,
                    "authorized_membership_id": s.authorized_membership_id,
                    "authorized_version": s.authorized_version,
                    "mapping_digest": s.mapping_digest,
                    "journals_read": s.journals_read,
                    "lines_read": s.lines_read,
                    "ic_rows_read": s.ic_rows_read,
                    "observed_at": s.observed_at,
                })).collect::<Vec<_>>(),
                "eliminations": elims,
            }))
        })
    })
    .await
}

/// `cons.run.drilldown` — group lines with full source lineage: which
/// subsidiary journal line produced each group number (plus journal
/// kind + group_seq ordering).
pub async fn run_drilldown(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    run_id: Uuid,
    group_account_number: Option<String>,
) -> Result<serde_json::Value, ConsError> {
    require(ctx, capability::REPORT_EXPORT)?;
    let entity = ctx.entity_id();
    with_tenant_tx(registry, ctx, move |tx| {
        Box::pin(async move {
            let run = rows::get_run(tx, &run_id)
                .await?
                .ok_or_else(|| ConsError::not_found("cons_run", run_id))?;
            let group = rows::get_group(tx, &run.cons_group_id)
                .await?
                .ok_or_else(|| ConsError::not_found("cons_group", run.cons_group_id))?;
            if group.entity_id != entity {
                return Err(ConsError::forbidden("group_scope"));
            }
            let lines = rows::drilldown_lines(
                tx,
                &run.cons_group_id,
                &run_id,
                group_account_number.as_deref(),
            )
            .await?;
            Ok(json!({
                "run_id": run_id,
                "lines": lines,
            }))
        })
    })
    .await
}

/// `cons.run.list` — run index for a group (state + counts + digests).
pub async fn list_runs(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    cons_group_id: Uuid,
) -> Result<serde_json::Value, ConsError> {
    require(ctx, capability::REPORT_EXPORT)?;
    let entity = ctx.entity_id();
    with_tenant_tx(registry, ctx, move |tx| {
        Box::pin(async move {
            let group = rows::get_group(tx, &cons_group_id)
                .await?
                .ok_or_else(|| ConsError::not_found("cons_group", cons_group_id))?;
            if group.entity_id != entity {
                return Err(ConsError::forbidden("group_scope"));
            }
            let runs = rows::list_runs(tx, &cons_group_id, 200).await?;
            Ok(json!({
                "cons_group_id": cons_group_id,
                "runs": runs.iter().map(|r| json!({
                    "run_id": r.run_id,
                    "cutoff_date": r.cutoff_date.to_db_string(),
                    "state": r.state.as_str(),
                    "manifest_digest": r.manifest_digest,
                    "source_count": r.source_count,
                    "journal_count": r.journal_count,
                    "line_count": r.line_count,
                    "elimination_count": r.elimination_count,
                    "blockers": r.blockers,
                })).collect::<Vec<_>>(),
            }))
        })
    })
    .await
}
