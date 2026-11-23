//! `sme.*` service surface — the read-perimeter entry points the
//! controller wires into the report router. Every function:
//!
//! 1. `require(ctx, PARTY_READ)` — reports ride the same capability the
//!    sibling read paths use (handoff §12: capability on the resolved
//!    context, scope-checked before any I/O).
//! 2. Opens the tenant transaction through `with_tenant_tx` — identical
//!    routing/verification contract as every other lane — except the
//!    transaction is put into `REPEATABLE READ, READ ONLY` *before* the
//!    binding check so every report query shares one snapshot (§11.2:
//!    multi-SELECT reports never mix snapshots).
//! 3. Captures the recorded cutoff (`begin_snapshot`) and binds the
//!    snapshot's `xmin:xmax:xip` vector into every table read — a later
//!    page replaying the cursor's token reads the identical committed
//!    row versions.
//!
//! Write paths deliberately do not exist here — the lane is read-only.

use sea_orm::DatabaseTransaction;
use serde_json::json;
use uuid::Uuid;

use crate::db::routing::{self, Target};
use crate::db::DbRegistry;
use crate::finance::authorization::{
    capability, open_routing_target, verify_execution_binding, ResolvedExecutionContext,
};

use super::error::SmeReportError;
use super::snapshot as snap;
use super::types::{
    cursor, AgingSpec, CursorToken, MoneySnapshotSpec, OverdueSummary, ReportSide, SnapshotToken,
    StatementSpec, TieOutSpec,
};

fn require(ctx: &ResolvedExecutionContext, cap: &str) -> Result<(), SmeReportError> {
    if !ctx.has_capability(cap) {
        return Err(SmeReportError::forbidden(format!("capability:{cap}")));
    }
    Ok(())
}

/// Resolve the report's book scope: `spec.book_id` narrows a read, but
/// a book-bound context can only ever read its own book — a spec naming
/// a different book is FORBIDDEN, never silently swapped for the bound
/// one (that would let a book-scoped reader walk into another book).
fn resolve_book(
    ctx: &ResolvedExecutionContext,
    spec_book: Option<Uuid>,
) -> Result<Option<Uuid>, SmeReportError> {
    match (ctx.book_id(), spec_book) {
        (Some(bound), Some(given)) if bound != given => {
            Err(SmeReportError::forbidden("book_scope_mismatch"))
        }
        (Some(bound), _) => Ok(Some(bound)),
        (None, given) => Ok(given),
    }
}

/// The lane's transaction wrapper — `REPEATABLE READ, READ ONLY` pinned
/// before the binding check's first SELECT. The snapshot therefore pins
/// `verify_execution_binding` too: the entity binding and the report's
/// data share one consistent view.
async fn with_snapshot_tx<T, F>(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    f: F,
) -> Result<T, SmeReportError>
where
    T: 'static,
    F: 'static
        + Send
        + for<'c> FnOnce(
            &'c DatabaseTransaction,
        ) -> std::pin::Pin<
            Box<dyn std::future::Future<Output = Result<T, SmeReportError>> + Send + 'c>,
        >,
{
    let target: Target = open_routing_target(registry, ctx.route()).await?;
    let owned = ctx.clone();
    routing::with_tenant_connection(registry, target, move |tx| {
        Box::pin(async move {
            // First statement inside the tx: pin snapshot semantics
            // before any SELECT. `SET LOCAL search_path` (already issued
            // by the connection wrapper) is a utility statement and does
            // not count for the "first query" rule.
            snap::pin_read_snapshot(tx).await?;
            verify_execution_binding(tx, &owned).await?;
            f(tx).await
        })
    })
    .await
}

/// Cursor validation — decode, pin report identity, pin the filter
/// fingerprint; the replay snapshot comes off the cursor (the
/// transaction is already `REPEATABLE READ` — binding the earlier
/// snapshot's visibility bound into the reads reproduces it).
pub(crate) fn use_cursor(
    raw: &str,
    report: &str,
    filter_fp: &str,
) -> Result<CursorToken, SmeReportError> {
    let tok = cursor::decode(raw)
        .map_err(|e| SmeReportError::forbidden(format!("cursor:{}", e.reason())))?;
    if tok.report != report {
        return Err(SmeReportError::forbidden("cursor_incompatible:report"));
    }
    if tok.filter_fp != filter_fp {
        return Err(SmeReportError::forbidden("cursor_incompatible:filter"));
    }
    Ok(tok)
}

// ---------------------------------------------------------------------------
// entry points
// ---------------------------------------------------------------------------

/// `sme.aging` — AR aging at `as_of`.
pub async fn ar_aging(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    spec: AgingSpec,
) -> Result<serde_json::Value, SmeReportError> {
    require(ctx, capability::PARTY_READ)?;
    let entity_id = ctx.entity_id();
    let book_id = resolve_book(ctx, spec.book_id)?;
    with_snapshot_tx(registry, ctx, move |tx| {
        Box::pin(async move {
            super::aging::run(
                tx,
                entity_id,
                book_id,
                super::types::ReportSide::Receivable,
                spec,
            )
            .await
        })
    })
    .await
}

/// `sme.aging` — AP aging at `as_of`.
pub async fn ap_aging(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    spec: AgingSpec,
) -> Result<serde_json::Value, SmeReportError> {
    require(ctx, capability::PARTY_READ)?;
    let entity_id = ctx.entity_id();
    let book_id = resolve_book(ctx, spec.book_id)?;
    with_snapshot_tx(registry, ctx, move |tx| {
        Box::pin(async move {
            super::aging::run(
                tx,
                entity_id,
                book_id,
                super::types::ReportSide::Payable,
                spec,
            )
            .await
        })
    })
    .await
}

/// How much is overdue on one side at `as_of`: the number of open items past
/// their due date and what is still owed on them per currency, from the same
/// residual fold `sme.aging` uses (one grouped statement, bounded by the number
/// of currencies, never by the number of items). The daily sweep decides from
/// this whether there is anything to brief.
pub async fn overdue_summary(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    side: ReportSide,
    as_of: crate::finance::context::AccountingDate,
) -> Result<OverdueSummary, SmeReportError> {
    require(ctx, capability::PARTY_READ)?;
    let entity_id = ctx.entity_id();
    let book_id = resolve_book(ctx, None)?;
    let as_of = as_of.to_db_string();
    with_snapshot_tx(registry, ctx, move |tx| {
        Box::pin(async move {
            let cutoff = fresh_cutoff(tx, &as_of).await?;
            let token = SnapshotToken::parse(&cutoff.snapshot)
                .ok_or_else(|| SmeReportError::dependency("snapshot_cutoff_decode"))?;
            let groups = super::rows::items_residual_groups(
                tx, side, &entity_id, &token, book_id, None, None, &as_of, None, false,
            )
            .await?;
            Ok(super::fold::fold_overdue(&groups))
        })
    })
    .await
}

/// `sme.statement` — customer statement for `(from, to]`.
pub async fn customer_statement(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    spec: StatementSpec,
) -> Result<serde_json::Value, SmeReportError> {
    require(ctx, capability::PARTY_READ)?;
    let entity_id = ctx.entity_id();
    let book_id = resolve_book(ctx, spec.book_id)?;
    with_snapshot_tx(registry, ctx, move |tx| {
        Box::pin(async move {
            super::statements::run(
                tx,
                entity_id,
                book_id,
                super::types::ReportSide::Receivable,
                spec,
            )
            .await
        })
    })
    .await
}

/// `sme.statement` — vendor statement for `(from, to]`.
pub async fn vendor_statement(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    spec: StatementSpec,
) -> Result<serde_json::Value, SmeReportError> {
    require(ctx, capability::PARTY_READ)?;
    let entity_id = ctx.entity_id();
    let book_id = resolve_book(ctx, spec.book_id)?;
    with_snapshot_tx(registry, ctx, move |tx| {
        Box::pin(async move {
            super::statements::run(
                tx,
                entity_id,
                book_id,
                super::types::ReportSide::Payable,
                spec,
            )
            .await
        })
    })
    .await
}

/// `sme.control_tie_out` — AR + AP control reconciliation at `as_of`.
pub async fn control_tie_out(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    spec: TieOutSpec,
) -> Result<serde_json::Value, SmeReportError> {
    require(ctx, capability::PARTY_READ)?;
    let entity_id = ctx.entity_id();
    let book_id = resolve_book(ctx, spec.book_id)?
        .ok_or_else(|| SmeReportError::forbidden("book_scope_required"))?;
    with_snapshot_tx(registry, ctx, move |tx| {
        Box::pin(async move { super::tieout::run(tx, entity_id, book_id, spec).await })
    })
    .await
}

/// `sme.money_snapshot` — the home-screen money projection at `as_of`.
pub async fn money_snapshot(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    spec: MoneySnapshotSpec,
) -> Result<serde_json::Value, SmeReportError> {
    require(ctx, capability::PARTY_READ)?;
    let entity_id = ctx.entity_id();
    let book_id = resolve_book(ctx, spec.book_id)?
        .ok_or_else(|| SmeReportError::forbidden("book_scope_required"))?;
    with_snapshot_tx(registry, ctx, move |tx| {
        Box::pin(async move { super::money::run(tx, entity_id, book_id, spec).await })
    })
    .await
}

/// JSON envelope helpers shared by the report renderers.
pub(crate) fn gap_json(gap: &super::types::TypedGap) -> serde_json::Value {
    json!({
        "side": gap.side.map(|s| s.as_str()),
        "currency": gap.currency,
        "role": gap.role,
        "scope": gap.scope,
        "reason": gap.reason,
    })
}

/// Cutoff + cursor minting for a fresh (un-cursored) request: the
/// recorded cutoff comes from `begin_snapshot`; paged replays reuse the
/// cursor's token with `cutoff_for_token`.
pub(crate) async fn fresh_cutoff(
    tx: &DatabaseTransaction,
    accounting_cutoff: &str,
) -> Result<super::types::ReadCutoff, SmeReportError> {
    snap::begin_snapshot(tx, accounting_cutoff).await
}
