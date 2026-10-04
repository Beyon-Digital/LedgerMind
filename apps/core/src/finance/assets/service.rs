//! The schedules-lane public surface — capability checks, payload
//! builders (so the bound approval always covers byte-identical intent),
//! read-only scope probes that size `envelope.posting` before the UoW,
//! and `uow::execute` dispatch into the handlers.

use uuid::Uuid;

use crate::db::{routing, DbRegistry, Target};
use crate::finance::authorization::{capability, open_routing_target, ResolvedExecutionContext};
use crate::finance::commands::envelope::{CommandEnvelope, CommandTarget, PostingScope};
use crate::finance::commands::uow::{self, Execution};
use crate::finance::context::AccountingDate;

use super::error::AssetsError;
use super::handlers;
use super::types::*;

fn require(ctx: &ResolvedExecutionContext, cap: &str) -> Result<(), AssetsError> {
    if !ctx.has_capability(cap) {
        return Err(AssetsError::forbidden(format!("capability:{cap}")));
    }
    Ok(())
}

/// The envelope every assets command binds — capability-specific fields
/// arrive through `target`/`posting`/`approval_id`.
#[allow(clippy::too_many_arguments)]
fn envelope(
    ctx: &ResolvedExecutionContext,
    operation: &str,
    idempotency_key: &str,
    payload: serde_json::Value,
    target: Option<CommandTarget>,
    posting: Option<PostingScope>,
    approval_id: Option<Uuid>,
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
        approval_id,
        policy_revision: None,
        claim_id: None,
        posting,
    }
}

// ---------------------------------------------------------------------------
// Bound payload builders — pub so the approval fixture binds byte-identical
// intent (P10): the approval's `bound_digest` equals
// `envelope.payload_digest()` over the full envelope the service builds.
// ---------------------------------------------------------------------------

/// The `assets.schedule.revise` payload — must equal the envelope's.
pub fn revise_payload(spec: &ReviseSpec) -> serde_json::Value {
    serde_json::json!({
        "approval_id": spec.approval_id.to_string(),
        "schedule_id": spec.schedule_id.to_string(),
        "residual_value": spec.residual_value,
        "remaining_months": spec.remaining_months,
        "total_amount": spec.total_amount,
        "debit_account": spec.debit_account,
        "credit_account": spec.credit_account,
        "effective_from": spec.effective_from.to_db_string(),
        "reason": spec.reason,
    })
}

/// The `assets.asset.impair` payload.
pub fn impair_payload(spec: &ImpairSpec) -> serde_json::Value {
    serde_json::json!({
        "approval_id": spec.approval_id.to_string(),
        "asset_id": spec.asset_id.to_string(),
        "amount": spec.amount,
        "accounting_date": spec.accounting_date.to_db_string(),
        "loss_account": spec.loss_account,
        "reason": spec.reason,
    })
}

/// The `assets.asset.dispose` payload.
pub fn dispose_payload(spec: &DisposeSpec) -> serde_json::Value {
    serde_json::json!({
        "approval_id": spec.approval_id.to_string(),
        "asset_id": spec.asset_id.to_string(),
        "disposal_date": spec.disposal_date.to_db_string(),
        "proceeds": spec.proceeds,
        "proceeds_account": spec.proceeds_account,
        "gain_loss_account": spec.gain_loss_account,
    })
}

/// The `assets.deferral.settle` payload.
pub fn settle_payload(spec: &SettleSpec) -> serde_json::Value {
    serde_json::json!({
        "approval_id": spec.approval_id.to_string(),
        "deferral_id": spec.deferral_id.to_string(),
        "accounting_date": spec.accounting_date.to_db_string(),
        "contra_account": spec.contra_account,
        "reason": spec.reason,
    })
}

/// The `assets.lease.profile.enable` payload.
pub fn enable_profile_payload(spec: &LeaseProfileEnableSpec) -> serde_json::Value {
    serde_json::json!({
        "approval_id": spec.approval_id.to_string(),
        "profile_id": spec.profile_id.to_string(),
        "review_evidence_ref": spec.review_evidence_ref,
        "review_digest": spec.review_digest,
    })
}

// ---------------------------------------------------------------------------
// Read-only scope probes — they only size `envelope.posting.book_ids`;
// the authoritative reads run inside the command tx under locks.
// ---------------------------------------------------------------------------

/// The books a source kind's ACTIVE map covers — scope sizing only.
async fn scope_books_for_source_kind(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    source_kind: &str,
) -> Result<Vec<Uuid>, AssetsError> {
    let target: Target = open_routing_target(registry, ctx.route())
        .await
        .map_err(AssetsError::from)?;
    let entity_id = ctx.entity_id();
    let source_kind = source_kind.to_string();
    routing::with_tenant_connection(registry, target, move |tx| {
        Box::pin(async move {
            let map = crate::finance::books::store::active_map_for(tx, entity_id, &source_kind)
                .await
                .map_err(AssetsError::from)?;
            match map {
                Some(map) => {
                    let rules = crate::finance::books::store::rules_for(tx, map.treatment_map_id)
                        .await
                        .map_err(AssetsError::from)?;
                    Ok::<_, AssetsError>(rules.iter().map(|r| r.book_id).collect::<Vec<_>>())
                }
                None => Ok::<_, AssetsError>(vec![]),
            }
        })
    })
    .await
}

/// One occurrence's (book, accounting date) — scope sizing only.
async fn occurrence_scope(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    occurrence_id: Uuid,
) -> Result<Option<(Uuid, AccountingDate)>, AssetsError> {
    let target: Target = open_routing_target(registry, ctx.route())
        .await
        .map_err(AssetsError::from)?;
    routing::with_tenant_connection(registry, target, move |tx| {
        Box::pin(async move {
            use sea_orm::ConnectionTrait;
            let row = tx
                .query_one(sea_orm::Statement::from_sql_and_values(
                    sea_orm::DatabaseBackend::Postgres,
                    "SELECT book_id::text AS b, accounting_date::text AS d \
                     FROM fa_schedule_occurrences WHERE occurrence_id = $1::uuid",
                    [occurrence_id.to_string().into()],
                ))
                .await
                .map_err(AssetsError::storage)?;
            match row {
                Some(r) => {
                    let b: String = r
                        .try_get("", "b")
                        .map_err(|e| AssetsError::retryable(format!("decode:b:{e}")))?;
                    let d: String = r
                        .try_get("", "d")
                        .map_err(|e| AssetsError::retryable(format!("decode:d:{e}")))?;
                    let book = Uuid::parse_str(&b)
                        .map_err(|_| AssetsError::retryable("book_uuid_decode"))?;
                    let date = AccountingDate::parse(&d[..10])
                        .map_err(|_| AssetsError::retryable("date_decode"))?;
                    Ok::<_, AssetsError>(Some((book, date)))
                }
                None => Ok::<_, AssetsError>(None),
            }
        })
    })
    .await
}

// ---------------------------------------------------------------------------
// Commands
// ---------------------------------------------------------------------------

/// `assets.asset.register` — register the asset + components and
/// materialize the v1 depreciation grid.
pub async fn register_asset(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: AssetRegisterSpec,
) -> Result<Execution, AssetsError> {
    require(ctx, capability::ENTITY_MANAGE)?;
    let payload = serde_json::json!({
        "code": spec.code,
        "asset_class": spec.asset_class,
        "cost": spec.cost,
        "residual_value": spec.residual_value,
        "currency": spec.currency,
        "useful_life_months": spec.useful_life_months,
        "method": spec.method,
        "capitalization_date": spec.capitalization_date.to_db_string(),
        "components": spec.components.len(),
    });
    let env = envelope(
        ctx,
        command::ASSET_REGISTER,
        idempotency_key,
        payload,
        None,
        None,
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            handlers::run_register_asset(tx, inv, spec)
                .await
                .map_err(|e| e.into())
        })
    })
    .await
    .map_err(AssetsError::from)
}

/// `assets.asset.capitalize` — post the acquisition journal into the
/// mapped books; the asset flips CAPITALIZED.
pub async fn capitalize_asset(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: CapitalizeSpec,
) -> Result<Execution, AssetsError> {
    require(ctx, capability::JOURNAL_POST)?;
    let book_ids =
        scope_books_for_source_kind(registry, ctx, source_kind::ASSET_ACQUISITION).await?;
    let payload = serde_json::json!({
        "asset_id": spec.asset_id.to_string(),
        "accounting_date": spec.accounting_date.to_db_string(),
        "clearing_account": spec.clearing_account,
        "rate_version_id": spec.rate_version_id.map(|u| u.to_string()),
    });
    let env = envelope(
        ctx,
        command::ASSET_CAPITALIZE,
        idempotency_key,
        payload,
        Some(CommandTarget {
            resource_kind: "fa_assets".into(),
            resource_id: spec.asset_id.to_string(),
            expected_version: None,
        }),
        Some(PostingScope {
            accounting_date: spec.accounting_date,
            book_ids,
        }),
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            handlers::run_capitalize(tx, inv, spec)
                .await
                .map_err(|e| e.into())
        })
    })
    .await
    .map_err(AssetsError::from)
}

/// `assets.schedule.revise` — the posted/unposted barrier: supersede the
/// unposted tail and materialize the new version under a bound approval.
pub async fn revise_schedule(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: ReviseSpec,
) -> Result<Execution, AssetsError> {
    require(ctx, capability::JOURNAL_ADJUST)?;
    let payload = revise_payload(&spec);
    let env = envelope(
        ctx,
        command::SCHEDULE_REVISE,
        idempotency_key,
        payload,
        Some(CommandTarget {
            resource_kind: "fa_schedules".into(),
            resource_id: spec.schedule_id.to_string(),
            expected_version: None,
        }),
        None,
        Some(spec.approval_id),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            handlers::run_revise(tx, inv, spec)
                .await
                .map_err(|e| e.into())
        })
    })
    .await
    .map_err(AssetsError::from)
}

/// `assets.occurrence.post` — post one PENDING occurrence into its book.
/// The same command key replays the recorded receipt; a fresh key on a
/// POSTED occurrence is denied (`occurrence_not_pending`).
pub async fn post_occurrence(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: OccurrencePostSpec,
) -> Result<Execution, AssetsError> {
    require(ctx, capability::JOURNAL_POST)?;
    let scope = occurrence_scope(registry, ctx, spec.occurrence_id).await?;
    let payload = serde_json::json!({
        "occurrence_id": spec.occurrence_id.to_string(),
        "rate_version_id": spec.rate_version_id.map(|u| u.to_string()),
    });
    let env = envelope(
        ctx,
        command::OCCURRENCE_POST,
        idempotency_key,
        payload,
        Some(CommandTarget {
            resource_kind: "fa_schedule_occurrences".into(),
            resource_id: spec.occurrence_id.to_string(),
            expected_version: None,
        }),
        scope.map(|(book_id, accounting_date)| PostingScope {
            accounting_date,
            book_ids: vec![book_id],
        }),
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            handlers::run_post_occurrence(tx, inv, spec)
                .await
                .map_err(|e| e.into())
        })
    })
    .await
    .map_err(AssetsError::from)
}

/// `assets.occurrence.post_due` — the idempotent sweep.
pub async fn post_due(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: PostDueSpec,
) -> Result<Execution, AssetsError> {
    require(ctx, capability::JOURNAL_POST)?;
    let payload = serde_json::json!({
        "schedule_id": spec.schedule_id.to_string(),
        "through_date": spec.through_date.to_db_string(),
        "rate_version_id": spec.rate_version_id.map(|u| u.to_string()),
    });
    let env = envelope(
        ctx,
        command::OCCURRENCE_POST_DUE,
        idempotency_key,
        payload,
        Some(CommandTarget {
            resource_kind: "fa_schedules".into(),
            resource_id: spec.schedule_id.to_string(),
            expected_version: None,
        }),
        Some(PostingScope {
            accounting_date: spec.through_date,
            book_ids: vec![],
        }),
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            handlers::run_post_due(tx, inv, spec)
                .await
                .map_err(|e| e.into())
        })
    })
    .await
    .map_err(AssetsError::from)
}

/// `assets.asset.impair` — an approved impairment adjustment.
pub async fn impair_asset(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: ImpairSpec,
) -> Result<Execution, AssetsError> {
    require(ctx, capability::JOURNAL_ADJUST)?;
    let book_ids = scope_books_for_source_kind(registry, ctx, source_kind::IMPAIRMENT).await?;
    let payload = impair_payload(&spec);
    let env = envelope(
        ctx,
        command::ASSET_IMPAIR,
        idempotency_key,
        payload,
        Some(CommandTarget {
            resource_kind: "fa_assets".into(),
            resource_id: spec.asset_id.to_string(),
            expected_version: None,
        }),
        Some(PostingScope {
            accounting_date: spec.accounting_date,
            book_ids,
        }),
        Some(spec.approval_id),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            handlers::run_impair(tx, inv, spec)
                .await
                .map_err(|e| e.into())
        })
    })
    .await
    .map_err(AssetsError::from)
}

/// `assets.asset.dispose` — the approved disposal unwind.
pub async fn dispose_asset(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: DisposeSpec,
) -> Result<Execution, AssetsError> {
    require(ctx, capability::JOURNAL_ADJUST)?;
    let book_ids = scope_books_for_source_kind(registry, ctx, source_kind::DISPOSAL).await?;
    let payload = dispose_payload(&spec);
    let env = envelope(
        ctx,
        command::ASSET_DISPOSE,
        idempotency_key,
        payload,
        Some(CommandTarget {
            resource_kind: "fa_assets".into(),
            resource_id: spec.asset_id.to_string(),
            expected_version: None,
        }),
        Some(PostingScope {
            accounting_date: spec.disposal_date,
            book_ids,
        }),
        Some(spec.approval_id),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            handlers::run_dispose(tx, inv, spec)
                .await
                .map_err(|e| e.into())
        })
    })
    .await
    .map_err(AssetsError::from)
}

/// `assets.deferral.register` — a prepaid/accrual contract + schedule.
pub async fn register_deferral(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: DeferralSpec,
) -> Result<Execution, AssetsError> {
    require(ctx, capability::ENTITY_MANAGE)?;
    let payload = serde_json::json!({
        "kind": spec.kind,
        "code": spec.code,
        "total_amount": spec.total_amount,
        "currency": spec.currency,
        "start_date": spec.start_date.to_db_string(),
        "period_months": spec.period_months,
        "allocation_basis": spec.allocation_basis,
    });
    let env = envelope(
        ctx,
        command::DEFERRAL_REGISTER,
        idempotency_key,
        payload,
        None,
        None,
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            handlers::run_register_deferral(tx, inv, spec)
                .await
                .map_err(|e| e.into())
        })
    })
    .await
    .map_err(AssetsError::from)
}

/// `assets.deferral.settle` — an approved settlement reversal.
pub async fn settle_deferral(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: SettleSpec,
) -> Result<Execution, AssetsError> {
    require(ctx, capability::JOURNAL_ADJUST)?;
    let book_ids = scope_books_for_source_kind(registry, ctx, source_kind::SETTLEMENT).await?;
    let payload = settle_payload(&spec);
    let env = envelope(
        ctx,
        command::DEFERRAL_SETTLE,
        idempotency_key,
        payload,
        Some(CommandTarget {
            resource_kind: "fa_deferrals".into(),
            resource_id: spec.deferral_id.to_string(),
            expected_version: None,
        }),
        Some(PostingScope {
            accounting_date: spec.accounting_date,
            book_ids,
        }),
        Some(spec.approval_id),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            handlers::run_settle(tx, inv, spec)
                .await
                .map_err(|e| e.into())
        })
    })
    .await
    .map_err(AssetsError::from)
}

/// `assets.lease.profile.create` — a DISABLED profile.
pub async fn create_lease_profile(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: LeaseProfileSpec,
) -> Result<Execution, AssetsError> {
    require(ctx, capability::POLICY_MANAGE)?;
    let payload = serde_json::json!({
        "code": spec.code,
        "adapter": spec.adapter,
        "capabilities": spec.capabilities,
        "description": spec.description,
    });
    let env = envelope(
        ctx,
        command::PROFILE_CREATE,
        idempotency_key,
        payload,
        None,
        None,
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            handlers::run_create_profile(tx, inv, spec)
                .await
                .map_err(|e| e.into())
        })
    })
    .await
    .map_err(AssetsError::from)
}

/// `assets.lease.profile.enable` — the bound approval + reviewed-fixture
/// gate.
pub async fn enable_lease_profile(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: LeaseProfileEnableSpec,
) -> Result<Execution, AssetsError> {
    require(ctx, capability::POLICY_MANAGE)?;
    let payload = enable_profile_payload(&spec);
    let env = envelope(
        ctx,
        command::PROFILE_ENABLE,
        idempotency_key,
        payload,
        Some(CommandTarget {
            resource_kind: "fa_lease_profiles".into(),
            resource_id: spec.profile_id.to_string(),
            expected_version: None,
        }),
        None,
        Some(spec.approval_id),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            handlers::run_enable_profile(tx, inv, spec)
                .await
                .map_err(|e| e.into())
        })
    })
    .await
    .map_err(AssetsError::from)
}

/// `assets.lease.register` — contract facts bound to a profile.
pub async fn register_lease(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: LeaseSpec,
) -> Result<Execution, AssetsError> {
    require(ctx, capability::ENTITY_MANAGE)?;
    let payload = serde_json::json!({
        "code": spec.code,
        "lessor": spec.lessor,
        "contract_ref": spec.contract_ref,
        "commencement_date": spec.commencement_date.to_db_string(),
        "term_months": spec.term_months,
        "payment_amount": spec.payment_amount,
        "payment_frequency_months": spec.payment_frequency_months,
        "discount_rate": spec.discount_rate,
        "currency": spec.currency,
        "features": spec.features,
        "profile_id": spec.profile_id.map(|u| u.to_string()),
    });
    let env = envelope(
        ctx,
        command::LEASE_REGISTER,
        idempotency_key,
        payload,
        None,
        None,
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            handlers::run_register_lease(tx, inv, spec)
                .await
                .map_err(|e| e.into())
        })
    })
    .await
    .map_err(AssetsError::from)
}

/// `assets.lease.activate` — materialize through the (enabled) profile.
pub async fn activate_lease(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: LeaseActivateSpec,
) -> Result<Execution, AssetsError> {
    require(ctx, capability::POLICY_MANAGE)?;
    let payload = serde_json::json!({
        "lease_id": spec.lease_id.to_string(),
    });
    let env = envelope(
        ctx,
        command::LEASE_ACTIVATE,
        idempotency_key,
        payload,
        Some(CommandTarget {
            resource_kind: "fa_leases".into(),
            resource_id: spec.lease_id.to_string(),
            expected_version: None,
        }),
        None,
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            handlers::run_activate_lease(tx, inv, spec)
                .await
                .map_err(|e| e.into())
        })
    })
    .await
    .map_err(AssetsError::from)
}
