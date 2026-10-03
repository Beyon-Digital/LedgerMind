//! The command surface of `finance::books` — every write is a typed
//! command through `uow::execute` (receipt + effects + audit in the same
//! transaction). Posting commands declare `envelope.posting` so the UoW
//! takes the `FOR SHARE` period guards on every target book before the
//! handler runs.
//!
//! Capability mapping (the fixed §8.1 vocabulary):
//! - `books.secondary.create` → `entity:manage`
//! - `books.map.create` / `books.map.activate` → `policy:manage`
//! - `books.batch.post` → `journal:post`
//! - `books.adjustment.post` → `journal:adjust`
//! - `books.initialize` → `policy:manage`

use std::collections::BTreeMap;

use uuid::Uuid;

use crate::db::DbRegistry;
use crate::db::routing::{self, Target};
use crate::finance::authorization::{ResolvedExecutionContext, capability, open_routing_target};
use crate::finance::commands::envelope::{CommandEnvelope, CommandTarget, PostingScope};
use crate::finance::commands::uow::{self, Execution};
use crate::finance::context::CurrencyCode;

use super::error::BooksError;
use super::init;
use super::types::*;

fn require(ctx: &ResolvedExecutionContext, cap: &str) -> Result<(), BooksError> {
    if !ctx.has_capability(cap) {
        return Err(BooksError::forbidden(format!("capability:{cap}")));
    }
    Ok(())
}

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

fn source_lines_json(lines: &[SourceLine]) -> serde_json::Value {
    serde_json::Value::Array(
        lines
            .iter()
            .map(|l| {
                let mut line = serde_json::json!({
                    "account_number": l.account_number,
                    "debit": l.debit,
                    "credit": l.credit,
                });
                if let Some(d) = &l.dimension_set_id {
                    line["dimension_set_id"] = serde_json::json!(d.to_string());
                }
                line
            })
            .collect(),
    )
}

// ---------------------------------------------------------------------------
// `books.secondary.create`
// ---------------------------------------------------------------------------

/// Create a SECONDARY book in `DRAFT` — it activates only through
/// [`initialize_book`], never through the shared `books.activate` path
/// (which refuses SECONDARY outright).
pub async fn create_secondary_book(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: SecondaryBookSpec,
) -> Result<Execution, BooksError> {
    require(ctx, capability::ENTITY_MANAGE)?;
    let currency = CurrencyCode::parse(&spec.currency)
        .map_err(|e| BooksError::invalid_currency(e.reason()))?;
    if spec.code.trim().is_empty() || spec.code.len() > 32 {
        return Err(BooksError::forbidden("book_code_bound"));
    }
    if spec.name.trim().is_empty() || spec.name.len() > 128 {
        return Err(BooksError::forbidden("book_name_bound"));
    }
    if spec.policy_version.trim().is_empty() || spec.policy_version.len() > 64 {
        return Err(BooksError::forbidden("policy_version_bound"));
    }
    let payload = serde_json::json!({
        "code": spec.code,
        "name": spec.name,
        "currency": currency.as_str(),
        "policy_version": spec.policy_version,
    });
    let env = envelope(
        ctx,
        command::SECONDARY_CREATE,
        idempotency_key,
        payload,
        None,
        None,
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let book_id =
                crate::finance::commands::digest::effect_identity(&inv.command_id, "book:0");
            super::store::create_secondary(
                tx,
                book_id,
                inv.context.entity_id(),
                &spec.code,
                &spec.name,
                &currency,
                &spec.policy_version,
            )
            .await?;
            let result = serde_json::json!({
                "book_id": book_id.to_string(),
                "code": spec.code,
                "kind": "SECONDARY",
                "lifecycle": "DRAFT",
                "currency": currency.as_str(),
                "policy_version": spec.policy_version,
            });
            let effects = vec![crate::finance::commands::types::NewEffect {
                effect_kind: effect_kind::BOOK.into(),
                effect_key: "book:0".into(),
                target_book_id: Some(book_id),
                target: Some("books".into()),
                request_digest: None,
                outcome: crate::finance::commands::types::OutcomeKind::Succeeded,
                result_ref: Some(book_id.to_string()),
            }];
            let business_ids = vec![crate::finance::commands::types::BusinessId {
                kind: "book".into(),
                id: book_id.to_string(),
            }];
            Ok(uow::succeeded(result, business_ids, effects))
        })
    })
    .await
    .map_err(BooksError::from)
}

// ---------------------------------------------------------------------------
// `books.map.create` / `books.map.activate`
// ---------------------------------------------------------------------------

/// Create a DRAFT treatment map with its per-book rules.
pub async fn create_treatment_map(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: TreatmentMapSpec,
) -> Result<Execution, BooksError> {
    require(ctx, capability::POLICY_MANAGE)?;
    let payload = serde_json::json!({
        "source_kind": spec.source_kind,
        "version": spec.version,
        "name": spec.name,
        "description": spec.description,
        "rules": spec.rules.iter().map(|r| serde_json::json!({
            "book_id": r.book_id.to_string(),
            "ordinal": r.ordinal,
            "treatment": r.treatment.as_str(),
            "account_map": r.account_map,
        })).collect::<Vec<_>>(),
    });
    let env = envelope(
        ctx,
        command::MAP_CREATE,
        idempotency_key,
        payload,
        None,
        None,
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move { super::maps::run_create_map(tx, inv, spec).await })
    })
    .await
    .map_err(BooksError::from)
}

/// Activate a DRAFT map — atomically retires the incumbent ACTIVE map for
/// the same `(entity, source_kind)`.
pub async fn activate_treatment_map(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: MapActivateSpec,
) -> Result<Execution, BooksError> {
    require(ctx, capability::POLICY_MANAGE)?;
    let payload = serde_json::json!({
        "treatment_map_id": spec.treatment_map_id.to_string(),
    });
    let env = envelope(
        ctx,
        command::MAP_ACTIVATE,
        idempotency_key,
        payload,
        None,
        None,
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move { super::maps::run_activate_map(tx, inv, spec).await })
    })
    .await
    .map_err(BooksError::from)
}

// ---------------------------------------------------------------------------
// `books.batch.post`
// ---------------------------------------------------------------------------

/// Resolve the map + target books for scope sizing — a read-only prelude
/// whose result only feeds `envelope.posting.book_ids` (the authoritative
/// read runs again inside the command tx under locks).
async fn batch_scope_books(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    spec: &BatchSpec,
) -> Result<Vec<Uuid>, BooksError> {
    let target: Target = open_routing_target(registry, ctx.route())
        .await
        .map_err(BooksError::from)?;
    let entity_id = ctx.entity_id();
    let source_kind = spec.source_kind.clone();
    let pinned = spec.treatment_map_id;
    routing::with_tenant_connection(registry, target, move |tx| {
        Box::pin(async move {
            let map = match pinned {
                Some(id) => super::store::get_map(tx, id).await?,
                None => super::store::active_map_for(tx, entity_id, &source_kind).await?,
            };
            let map = map.ok_or_else(|| BooksError::forbidden("no_active_treatment_map"))?;
            let rules = super::store::rules_for(tx, map.treatment_map_id).await?;
            Ok::<_, BooksError>(rules.iter().map(|r| r.book_id).collect::<Vec<_>>())
        })
    })
    .await
}

/// The multi-book posting command — one transaction, one journal per
/// mapped book, append-only provenance links.
pub async fn post_batch(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: BatchSpec,
) -> Result<Execution, BooksError> {
    require(ctx, capability::JOURNAL_POST)?;
    if spec.source_kind.trim().is_empty() || spec.source_id.trim().is_empty() {
        return Err(BooksError::forbidden("source_ref_bound"));
    }
    let book_ids = batch_scope_books(registry, ctx, &spec).await?;
    let adjustments_json: BTreeMap<String, serde_json::Value> = spec
        .adjustment_lines
        .iter()
        .map(|(k, v)| (k.to_string(), source_lines_json(v)))
        .collect();
    let payload = serde_json::json!({
        "source_kind": spec.source_kind,
        "source_id": spec.source_id,
        "accounting_date": spec.accounting_date.to_db_string(),
        "description": spec.description,
        "source_currency": spec.source_currency,
        "source_lines": source_lines_json(&spec.source_lines),
        "treatment_map_id": spec.treatment_map_id.map(|u| u.to_string()),
        "rate_version_id": spec.rate_version_id.map(|u| u.to_string()),
        "adjustment_lines": adjustments_json,
    });
    let env = envelope(
        ctx,
        command::BATCH_POST,
        idempotency_key,
        payload,
        None,
        Some(PostingScope {
            accounting_date: spec.accounting_date,
            book_ids,
        }),
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move { super::batch::run_batch(tx, inv, spec).await })
    })
    .await
    .map_err(BooksError::from)
}

// ---------------------------------------------------------------------------
// `books.adjustment.post`
// ---------------------------------------------------------------------------

/// A book-only adjustment on a SECONDARY book — no source lines, no
/// legacy surface touch.
pub async fn post_adjustment(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: AdjustmentSpec,
) -> Result<Execution, BooksError> {
    require(ctx, capability::JOURNAL_ADJUST)?;
    let payload = serde_json::json!({
        "book_id": spec.book_id.to_string(),
        "accounting_date": spec.accounting_date.to_db_string(),
        "description": spec.description,
        "lines": source_lines_json(&spec.lines),
        "source_kind": spec.source_kind,
        "source_id": spec.source_id,
    });
    let env = envelope(
        ctx,
        command::ADJUSTMENT_POST,
        idempotency_key,
        payload,
        None,
        Some(PostingScope {
            accounting_date: spec.accounting_date,
            book_ids: vec![spec.book_id],
        }),
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move { super::batch::run_adjustment(tx, inv, spec).await })
    })
    .await
    .map_err(BooksError::from)
}

// ---------------------------------------------------------------------------
// `books.initialize`
// ---------------------------------------------------------------------------

/// The gated activation: declared opening procedure + bound approval →
/// opening journal → book activation — one transaction.
pub async fn initialize_book(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: InitializeSpec,
) -> Result<Execution, BooksError> {
    require(ctx, capability::POLICY_MANAGE)?;
    let payload = init::initialize_payload(&spec);
    let env = envelope(
        ctx,
        command::INITIALIZE,
        idempotency_key,
        payload,
        Some(CommandTarget {
            resource_kind: "books".to_string(),
            resource_id: spec.book_id.to_string(),
            expected_version: None,
        }),
        Some(PostingScope {
            accounting_date: spec.opening_date,
            book_ids: vec![spec.book_id],
        }),
        Some(spec.approval_id),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move { super::init::run_initialize(tx, inv, spec).await })
    })
    .await
    .map_err(BooksError::from)
}
