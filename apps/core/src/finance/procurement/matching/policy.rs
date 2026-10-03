//! Tolerance policy — a versioned (entity, book-scope) row set. A new
//! `policy.set` supersedes the ACTIVE revision; apply reads the
//! book-scoped policy first and falls back to entity-wide. No policy
//! declared = zero tolerances (every variance breaches).

use rust_decimal::Decimal;
use sea_orm::DatabaseTransaction;
use uuid::Uuid;

use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::uow::Invocation;

use super::super::error::ProcurementError;
use super::types::*;
use super::{digest, rows};

/// `match.policy.set` — supersede-and-insert; returns the ACTIVE row.
pub async fn upsert_policy(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &MatchPolicySpec,
) -> Result<MatchPolicy, ProcurementError> {
    if spec.price_tolerance_pct < Decimal::ZERO || spec.qty_tolerance_pct < Decimal::ZERO {
        return Err(ProcurementError::new(
            "FORBIDDEN",
            "spec_invalid:tolerance percentages must be non-negative",
            "Correct the tolerance percentages and retry",
        ));
    }
    let entity_id = ctx.entity_id();
    let book_key = spec.book_id.unwrap_or(ENTITY_WIDE_BOOK);
    let revision = rows::supersede_active_policy(tx, &entity_id, &book_key).await?;
    let policy = MatchPolicy {
        policy_id: digest::policy_identity(&entity_id, &book_key, revision),
        entity_id,
        book_id: book_key,
        revision,
        status: MatchPolicyStatus::Active,
        price_tolerance_pct: spec.price_tolerance_pct,
        qty_tolerance_pct: spec.qty_tolerance_pct,
        created_command_id: inv.command_id,
        created_by_id: ctx.principal().id(),
        created_at: None,
        row_version: 1,
    };
    rows::insert_policy(tx, &policy).await?;
    Ok(policy)
}

/// The effective tolerances for a bill's book: book-scoped policy,
/// else entity-wide, else zero.
pub async fn effective_policy(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    book_id: Option<&Uuid>,
) -> Result<(Decimal, Decimal), ProcurementError> {
    if let Some(b) = book_id {
        if let Some(p) = rows::get_active_policy(tx, entity_id, b).await? {
            return Ok((p.price_tolerance_pct, p.qty_tolerance_pct));
        }
    }
    if let Some(p) = rows::get_active_policy(tx, entity_id, &ENTITY_WIDE_BOOK).await? {
        return Ok((p.price_tolerance_pct, p.qty_tolerance_pct));
    }
    Ok((Decimal::ZERO, Decimal::ZERO))
}
