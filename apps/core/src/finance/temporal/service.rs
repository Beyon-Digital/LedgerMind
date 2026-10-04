//! `temporal.*` service surface — the snapshot command + the
//! capability-gated read perimeter (§15.2, §17.4).
//!
//! Capability mapping (the fixed §8.1 vocabulary):
//! - `temporal.snapshot.capture` → `report:export` (a manifest is a
//!   durable export artifact)
//! - reads (`manifest.get`/`manifest.list`/`account_activity`/
//!   `journal_lines`/`lineage`/`coverage`) → `audit:read`
//!
//! Read-only contract: the lane's only write is the immutable manifest
//! row itself (plus its command receipt) — nothing here mutates domain
//! state. Every report read runs `REPEATABLE READ, READ ONLY` with the
//! binding check inside the snapshot, identical to the C08 lane.

use std::collections::BTreeMap;

use sea_orm::DatabaseTransaction;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::db::routing::{self, Target};
use crate::db::DbRegistry;
use crate::finance::authorization::{
    capability, open_routing_target, verify_execution_binding, ResolvedExecutionContext,
};
use crate::finance::commands::envelope::CommandEnvelope;
use crate::finance::commands::types::{BusinessId, NewEffect, OutcomeKind};
use crate::finance::commands::uow;
use crate::finance::commands::uow::Execution;
use crate::finance::reporting::sme::snapshot::pin_read_snapshot;

use super::coverage;
use super::cutoff;
use super::digest;
use super::error::TemporalError;
use super::lineage;
use super::manifest;
use super::report;
use super::types::*;

fn require(ctx: &ResolvedExecutionContext, cap: &str) -> Result<(), TemporalError> {
    if !ctx.has_capability(cap) {
        return Err(TemporalError::forbidden(format!("capability:{cap}")));
    }
    Ok(())
}

/// The lane's transaction wrapper — `REPEATABLE READ, READ ONLY` pinned
/// before the binding check's first SELECT (the C08 convention: the
/// entity binding and the report data share one snapshot).
async fn with_snapshot_tx<T, F>(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    f: F,
) -> Result<T, TemporalError>
where
    T: 'static,
    F: 'static
        + Send
        + for<'c> FnOnce(
            &'c DatabaseTransaction,
        ) -> std::pin::Pin<
            Box<dyn std::future::Future<Output = Result<T, TemporalError>> + Send + 'c>,
        >,
{
    let target: Target = open_routing_target(registry, ctx.route()).await?;
    let owned = ctx.clone();
    routing::with_tenant_connection(registry, target, move |tx| {
        Box::pin(async move {
            pin_read_snapshot(tx)
                .await
                .map_err(|e| TemporalError::new(e.code(), e.reason(), e.next_action()))?;
            verify_execution_binding(tx, &owned).await?;
            f(tx).await
        })
    })
    .await
}

/// Book-scope resolution: `spec.book_id` narrows a read, but a
/// book-bound context can only ever read its own book — a spec naming a
/// different book is FORBIDDEN, never silently swapped.
fn resolve_book_scope(
    ctx: &ResolvedExecutionContext,
    spec_book: Option<Uuid>,
) -> Result<Option<Uuid>, TemporalError> {
    match (ctx.book_id(), spec_book) {
        (Some(bound), Some(given)) if bound != given => {
            Err(TemporalError::forbidden("book_scope_mismatch"))
        }
        (Some(bound), _) => Ok(Some(bound)),
        (None, given) => Ok(given),
    }
}

/// The entity's in-scope books (ACTIVE, id-sorted) after applying the
/// caller's narrowing.
async fn scoped_books(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    spec_book: Option<Uuid>,
) -> Result<Vec<ManifestBook>, TemporalError> {
    let wanted = resolve_book_scope(ctx, spec_book)?;
    let books = manifest::book_set(tx, ctx.entity_id(), wanted).await?;
    if books.is_empty() {
        return Err(TemporalError::not_found(
            "books",
            wanted.map(|b| b.to_string()).unwrap_or_else(|| "*".into()),
        ));
    }
    Ok(books)
}

/// Cursor decode + pin validation: the token must name this report,
/// this filter fingerprint, and this entity — anything else is a
/// typed FORBIDDEN (a foreign cursor is never silently reshaped).
fn use_cursor(
    ctx: &ResolvedExecutionContext,
    raw: &str,
    report: &str,
    filter_fp: &str,
) -> Result<CursorToken, TemporalError> {
    let tok = cursor::decode(raw)
        .map_err(|e| TemporalError::forbidden(format!("cursor:{}", e.reason())))?;
    if tok.entity_id != ctx.entity_id() {
        return Err(TemporalError::forbidden("cursor_incompatible:entity"));
    }
    if tok.report != report {
        return Err(TemporalError::forbidden("cursor_incompatible:report"));
    }
    if tok.filter_fp != filter_fp {
        return Err(TemporalError::forbidden("cursor_incompatible:filter"));
    }
    Ok(tok)
}

/// Which recorded cutoff to read under — precedence: cursor token >
/// named manifest > fresh capture. Returns (heads, manifest_id,
/// manifest-or-fresh echo JSON).
async fn cutoff_for(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    books: &[ManifestBook],
    manifest_id: Option<Uuid>,
    tok: Option<&CursorToken>,
) -> Result<(BTreeMap<Uuid, i64>, Option<Uuid>, Value, Value), TemporalError> {
    let book_ids: Vec<Uuid> = books.iter().map(|b| b.book_id).collect();
    if let Some(t) = tok {
        // The cursor's own vector is the bound — the manifest id rides
        // as provenance only.
        if let Some(m) = manifest_id {
            if t.manifest_id != Some(m) {
                return Err(TemporalError::forbidden("cursor_incompatible:manifest"));
            }
        }
        // The cursor's book set must cover this read's scope.
        for b in &book_ids {
            if !t.heads.contains_key(b) {
                return Err(TemporalError::forbidden("cursor_incompatible:book"));
            }
        }
        let mut heads = BTreeMap::new();
        for b in &book_ids {
            heads.insert(*b, t.heads[b]);
        }
        let (manifest_json, coverage) = match t.manifest_id {
            Some(m) => {
                let man = manifest::load(tx, ctx.entity_id(), m)
                    .await?
                    .ok_or_else(|| TemporalError::not_found("temporal_snapshot_manifests", m))?;
                (manifest::to_json(&man), man.coverage.clone())
            }
            None => {
                // Ephemeral cursor (fresh cutoff, no persisted manifest)
                // — coverage is recomputed under this tx's snapshot, so
                // the page still carries an honest boundary block.
                let blocks = coverage::for_books(tx, ctx.entity_id(), &book_ids).await?;
                (
                    json!({"persisted": false}),
                    coverage::coverage_json(&blocks, None),
                )
            }
        };
        return Ok((heads, t.manifest_id, manifest_json, coverage));
    }
    if let Some(m) = manifest_id {
        let man = manifest::load(tx, ctx.entity_id(), m)
            .await?
            .ok_or_else(|| TemporalError::not_found("temporal_snapshot_manifests", m))?;
        // Every requested book must be inside the manifest's set.
        let mut heads = BTreeMap::new();
        for b in &book_ids {
            let head = man
                .heads
                .get(b)
                .ok_or_else(|| TemporalError::forbidden("book_not_in_manifest"))?;
            heads.insert(*b, *head);
        }
        let coverage = man.coverage.clone();
        let manifest_json = manifest::to_json(&man);
        return Ok((heads, Some(m), manifest_json, coverage));
    }
    // Fresh recorded cutoff — the "latest knowledge" half of the two
    // clocks.
    let cut = cutoff::capture(tx, &book_ids).await?;
    let coverage_blocks = coverage::for_books(tx, ctx.entity_id(), &book_ids).await?;
    let coverage_json = coverage::coverage_json(&coverage_blocks, None);
    let manifest_json = json!({
        "persisted": false,
        "recorded_at": cut.recorded_at.to_rfc3339(),
        "recorded_heads": cut.heads_json(),
        "pg_snapshot": cut.pg_snapshot,
    });
    Ok((cut.heads, None, manifest_json, coverage_json))
}

// ---------------------------------------------------------------------------
// temporal.snapshot.capture — the manifest command
// ---------------------------------------------------------------------------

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

const CONTRACT_V1: u32 = 1;

/// `temporal.snapshot.capture` — assemble the commit-aware manifest
/// under one read snapshot, then record it as an immutable row +
/// receipt through the command substrate.
///
/// The read happens in its own `REPEATABLE READ` transaction so the
/// head vector, book set, profile versions, and coverage all describe
/// one instant; the command transaction then writes only the manifest
/// row (a read-side artifact — never a domain mutation).
pub async fn capture_snapshot(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: CaptureSpec,
) -> Result<Execution, TemporalError> {
    require(ctx, capability::REPORT_EXPORT)?;
    if spec.report_kind.is_empty()
        || spec.report_kind.len() > 63
        || !spec
            .report_kind
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
    {
        return Err(TemporalError::forbidden("report_kind_malformed"));
    }
    if let (Some(from), to) = (spec.window_from, spec.accounting_cutoff) {
        if from.naive() > to.naive() {
            return Err(TemporalError::forbidden("window_inverted"));
        }
    }
    resolve_book_scope(ctx, spec.book_id)?;

    // Phase 1 — the pinned read: everything the manifest records is
    // assembled inside one REPEATABLE READ snapshot.
    let entity_id = ctx.entity_id();
    let spec_book = spec.book_id;
    let window_from = spec.window_from.map(|d| d.naive());
    let accounting_cutoff = spec.accounting_cutoff.naive();
    let report_kind = spec.report_kind.clone();
    let inner_ctx = ctx.clone();
    let assembled = with_snapshot_tx(registry, ctx, move |tx| {
        Box::pin(async move {
            let books = scoped_books(tx, &inner_ctx, spec_book).await?;
            let book_ids: Vec<Uuid> = books.iter().map(|b| b.book_id).collect();
            let cut = cutoff::capture(tx, &book_ids).await?;
            let cov = coverage::for_books(tx, entity_id, &book_ids).await?;
            let coverage_json = coverage::coverage_json(&cov, window_from);
            let cur = manifest::currencies(tx, entity_id, &book_ids).await?;
            let policy = manifest::policy_versions(tx, entity_id).await?;
            manifest::assemble(
                entity_id,
                &report_kind,
                window_from,
                accounting_cutoff,
                books,
                cut,
                coverage_json,
                cur,
                policy,
            )
        })
    })
    .await?;

    // Phase 2 — record through the command substrate: receipt + effect
    // + audit land with the manifest row in one UoW.
    let manifest = assembled.manifest;
    let env = envelope(
        ctx,
        OP_CAPTURE,
        idempotency_key,
        json!({
            "report_kind": spec.report_kind,
            "book_id": spec.book_id.map(|b| b.to_string()),
            "window_from": spec.window_from.map(|d| d.to_db_string()),
            "accounting_cutoff": spec.accounting_cutoff.to_db_string(),
        }),
    );
    let principal_kind = ctx.principal().kind_str().to_string();
    let principal_id = ctx.principal().id();
    let execution = uow::execute(registry, ctx, env, move |tx, _inv| {
        let m = manifest;
        let kind = principal_kind;
        Box::pin(async move {
            let inserted = manifest::insert(tx, &m, &kind, principal_id)
                .await
                .map_err(|e| e.into_command())?;
            Ok(uow::succeeded(
                serde_json::json!({
                    "manifest": manifest_json_owned(&m),
                    "deduplicated": !inserted,
                }),
                vec![BusinessId {
                    kind: "temporal_snapshot_manifest".into(),
                    id: m.manifest_id.to_string(),
                }],
                vec![NewEffect {
                    effect_kind: EFFECT_MANIFEST.to_string(),
                    effect_key: format!("manifest:{}", m.manifest_id),
                    target_book_id: None,
                    target: Some(m.manifest_id.to_string()),
                    request_digest: Some(m.content_digest.clone()),
                    outcome: OutcomeKind::Succeeded,
                    result_ref: Some(m.manifest_id.to_string()),
                }],
            ))
        })
    })
    .await?;
    Ok(execution)
}

/// to_json on a manifest before its created_at exists (the insert
/// stamps it; the result view uses recorded_at instead).
fn manifest_json_owned(m: &SnapshotManifest) -> Value {
    let mut v = manifest::to_json(m);
    v["created_at"] = Value::Null;
    v
}

// ---------------------------------------------------------------------------
// manifest reads
// ---------------------------------------------------------------------------

/// `temporal.manifest.get` — fetch one manifest by id (entity-scoped).
pub async fn get_manifest(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    manifest_id: Uuid,
) -> Result<Value, TemporalError> {
    require(ctx, capability::AUDIT_READ)?;
    let entity_id = ctx.entity_id();
    with_snapshot_tx(registry, ctx, move |tx| {
        Box::pin(async move {
            let m = manifest::load(tx, entity_id, manifest_id)
                .await?
                .ok_or_else(|| {
                    TemporalError::not_found("temporal_snapshot_manifests", manifest_id)
                })?;
            Ok(manifest::to_json(&m))
        })
    })
    .await
}

/// `temporal.manifest.list` — newest-first manifest page.
pub async fn list_manifests(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    report_kind: Option<&str>,
    limit: Option<i64>,
) -> Result<Value, TemporalError> {
    require(ctx, capability::AUDIT_READ)?;
    let entity_id = ctx.entity_id();
    let lim = limit.unwrap_or(50).clamp(1, 200);
    let report_kind = report_kind.map(str::to_string);
    with_snapshot_tx(registry, ctx, move |tx| {
        Box::pin(async move {
            let rows = manifest::list(tx, entity_id, report_kind.as_deref(), lim).await?;
            Ok(json!({
                "spec_version": SPEC_VERSION,
                "manifests": rows.iter().map(manifest::to_json).collect::<Vec<_>>(),
            }))
        })
    })
    .await
}

// ---------------------------------------------------------------------------
// the paged two-clock reads
// ---------------------------------------------------------------------------

fn activity_fp(entity_id: Uuid, spec: &ActivitySpec) -> String {
    digest::filter_fp(&json!({
        "report": REPORT_ACCOUNT_ACTIVITY,
        "entity_id": entity_id.to_string(),
        "book_id": spec.book_id.map(|b| b.to_string()),
        "from": spec.from.map(|d| d.to_db_string()),
        "to": spec.to.to_db_string(),
        "account_id": spec.account_id.map(|a| a.to_string()),
        "currency": spec.currency,
    }))
}

/// `temporal.account_activity` — per-account opening/window/closing
/// under both clocks; manifest-pinned or fresh.
pub async fn account_activity(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    spec: ActivitySpec,
) -> Result<Value, TemporalError> {
    require(ctx, capability::AUDIT_READ)?;
    if let (Some(from), to) = (spec.from, spec.to) {
        if from.naive() > to.naive() {
            return Err(TemporalError::forbidden("window_inverted"));
        }
    }
    let entity_id = ctx.entity_id();
    let fp = activity_fp(entity_id, &spec);
    let tok = match &spec.cursor {
        Some(raw) => Some(use_cursor(ctx, raw, REPORT_ACCOUNT_ACTIVITY, &fp)?),
        None => None,
    };
    let spec_book = spec.book_id;
    let inner_ctx = ctx.clone();
    with_snapshot_tx(registry, ctx, move |tx| {
        Box::pin(async move {
            let books = scoped_books(tx, &inner_ctx, spec_book).await?;
            let (heads, manifest_id, manifest_json, coverage) =
                cutoff_for(tx, &inner_ctx, &books, spec.manifest_id, tok.as_ref()).await?;
            let mut out = report::account_activity(
                tx,
                entity_id,
                &heads,
                manifest_id,
                &coverage,
                &spec,
                &fp,
                tok.as_ref(),
            )
            .await?;
            out["manifest"] = manifest_json;
            Ok(out)
        })
    })
    .await
}

fn lines_fp(entity_id: Uuid, spec: &LinesSpec) -> String {
    digest::filter_fp(&json!({
        "report": REPORT_JOURNAL_LINES,
        "entity_id": entity_id.to_string(),
        "book_id": spec.book_id.map(|b| b.to_string()),
        "from": spec.from.map(|d| d.to_db_string()),
        "to": spec.to.map(|d| d.to_db_string()),
        "account_id": spec.account_id.map(|a| a.to_string()),
        "currency": spec.currency,
    }))
}

/// `temporal.journal_lines` — the paged source-line browse; with no
/// accounting bounds this is the pure "as known at recorded cutoff"
/// view.
pub async fn journal_lines(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    spec: LinesSpec,
) -> Result<Value, TemporalError> {
    require(ctx, capability::AUDIT_READ)?;
    if let (Some(from), Some(to)) = (spec.from, spec.to) {
        if from.naive() > to.naive() {
            return Err(TemporalError::forbidden("window_inverted"));
        }
    }
    let entity_id = ctx.entity_id();
    let fp = lines_fp(entity_id, &spec);
    let tok = match &spec.cursor {
        Some(raw) => Some(use_cursor(ctx, raw, REPORT_JOURNAL_LINES, &fp)?),
        None => None,
    };
    let spec_book = spec.book_id;
    let inner_ctx = ctx.clone();
    with_snapshot_tx(registry, ctx, move |tx| {
        Box::pin(async move {
            let books = scoped_books(tx, &inner_ctx, spec_book).await?;
            let (heads, manifest_id, manifest_json, coverage) =
                cutoff_for(tx, &inner_ctx, &books, spec.manifest_id, tok.as_ref()).await?;
            let mut out = report::journal_lines(
                tx,
                entity_id,
                &heads,
                manifest_id,
                &coverage,
                &spec,
                &fp,
                tok.as_ref(),
            )
            .await?;
            out["manifest"] = manifest_json;
            Ok(out)
        })
    })
    .await
}

/// `temporal.lineage` — drilldown from a figure to source rows with
/// honest provenance classification.
pub async fn lineage_drilldown(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    spec: LineageSpec,
) -> Result<Value, TemporalError> {
    require(ctx, capability::AUDIT_READ)?;
    let entity_id = ctx.entity_id();
    with_snapshot_tx(registry, ctx, move |tx| {
        Box::pin(async move { lineage::drilldown(tx, entity_id, &spec).await })
    })
    .await
}

/// `temporal.coverage` — the retained-history boundary for the entity's
/// books.
pub async fn coverage_report(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    spec: CoverageSpec,
) -> Result<Value, TemporalError> {
    require(ctx, capability::AUDIT_READ)?;
    let entity_id = ctx.entity_id();
    let inner_ctx = ctx.clone();
    with_snapshot_tx(registry, ctx, move |tx| {
        Box::pin(async move {
            let books = scoped_books(tx, &inner_ctx, spec.book_id).await?;
            let book_ids: Vec<Uuid> = books.iter().map(|b| b.book_id).collect();
            let blocks = coverage::for_books(tx, entity_id, &book_ids).await?;
            Ok(json!({
                "spec_version": SPEC_VERSION,
                "report": "temporal.coverage",
                "coverage": coverage::coverage_json(&blocks, None),
            }))
        })
    })
    .await
}
