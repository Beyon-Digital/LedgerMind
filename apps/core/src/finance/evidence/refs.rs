//! Typed reference scope checks (§9.4/§9.8).
//!
//! Every link assertion and every context-reference resolution gates on
//! `assert_target_in_scope`: the target must exist AND sit inside the
//! caller's entity/book scope. Missing and out-of-scope both answer the
//! identical `RESOURCE_NOT_FOUND` — no existence oracle.

use sea_orm::{ConnectionTrait, DatabaseBackend, DatabaseTransaction, Statement};
use uuid::Uuid;

use super::error::EvidenceError;
use super::types::TargetKind;
use crate::finance::authorization::ResolvedExecutionContext;

/// Verify `(kind, id, effect_index)` resolves inside `ctx`'s scope.
///
/// Scope rule per kind:
/// - `COMMAND_RECEIPT` / `COMMAND_EFFECT` — the receipt's `entity_id` must
///   equal the context entity; a bound-book context also requires the
///   receipt's `book_id` to match when the receipt carries one.
/// - `JOURNAL_ENTRY` — tenant-scope proof only: the aggregate must appear
///   in `events` (or `projected_ledger_entries`/`book_journal_lines` — the
///   retired projection table covers pre-cutover rows). The legacy ledger
///   tables predate entity/book columns; entity attribution arrives through
///   the command receipt that produced the entry.
/// - `MEDIA_OBJECT` — existence in the tenant's vault table (the row IS the
///   ownership proof).
/// - `EVIDENCE_OBJECT` — the object's own entity/book columns.
pub async fn assert_target_in_scope(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    kind: TargetKind,
    id: Uuid,
    effect_index: Option<i32>,
) -> Result<(), EvidenceError> {
    match kind {
        TargetKind::EvidenceObject => {
            super::objects::fetch_in_scope(tx, ctx, id).await?;
            Ok(())
        }
        TargetKind::CommandReceipt => {
            let scope = receipt_scope(tx, id).await?;
            check_entity_book(scope, ctx, "command_receipt", id)
        }
        TargetKind::CommandEffect => {
            let index =
                effect_index.ok_or_else(|| EvidenceError::forbidden("effect_index_required"))?;
            let row = tx
                .query_one(Statement::from_sql_and_values(
                    DatabaseBackend::Postgres,
                    "SELECT cr.entity_id AS entity_id, cr.book_id AS book_id \
                     FROM command_effects ce \
                     JOIN command_receipts cr ON cr.command_id = ce.command_id \
                     WHERE ce.command_id = $1 AND ce.ordinal = $2",
                    [id.into(), index.into()],
                ))
                .await?;
            let scope = row
                .map(|r| scope_row(&r))
                .transpose()?
                .ok_or_else(|| EvidenceError::not_found("command_effect", id))?;
            check_entity_book(scope, ctx, "command_effect", id)
        }
        TargetKind::JournalEntry => {
            let exists = tx
                .query_one(Statement::from_sql_and_values(
                    DatabaseBackend::Postgres,
                    "SELECT 1 AS present FROM events \
                     WHERE aggregate_type = 'LEDGER' AND aggregate_id = $1 \
                     UNION ALL \
                     SELECT 1 FROM projected_ledger_entries \
                     WHERE journal_entry_id = $1 \
                     UNION ALL \
                     SELECT 1 FROM book_journal_lines \
                     WHERE journal_id = $1 LIMIT 1",
                    [id.into()],
                ))
                .await?;
            if exists.is_none() {
                return Err(EvidenceError::not_found("journal_entry", id));
            }
            Ok(())
        }
        TargetKind::MediaObject => {
            let exists = tx
                .query_one(Statement::from_sql_and_values(
                    DatabaseBackend::Postgres,
                    "SELECT 1 AS present FROM media_objects WHERE id = $1",
                    [id.into()],
                ))
                .await?;
            if exists.is_none() {
                return Err(EvidenceError::not_found("media_object", id));
            }
            Ok(())
        }
    }
}

async fn receipt_scope(
    tx: &DatabaseTransaction,
    command_id: Uuid,
) -> Result<(Uuid, Option<Uuid>), EvidenceError> {
    tx.query_one(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT entity_id, book_id FROM command_receipts WHERE command_id = $1",
        [command_id.into()],
    ))
    .await?
    .map(|r| scope_row(&r))
    .transpose()?
    .ok_or_else(|| EvidenceError::not_found("command_receipt", command_id))
}

fn scope_row(r: &sea_orm::QueryResult) -> Result<(Uuid, Option<Uuid>), sea_orm::DbErr> {
    Ok((
        r.try_get::<Uuid>("", "entity_id")?,
        r.try_get::<Option<Uuid>>("", "book_id")?,
    ))
}

fn check_entity_book(
    scope: (Uuid, Option<Uuid>),
    ctx: &ResolvedExecutionContext,
    kind: &str,
    id: Uuid,
) -> Result<(), EvidenceError> {
    let (entity_id, book_id) = scope;
    if entity_id != ctx.entity_id() {
        return Err(EvidenceError::not_found(kind, id));
    }
    if let (Some(row_book), Some(ctx_book)) = (book_id, ctx.book_id()) {
        if row_book != ctx_book {
            return Err(EvidenceError::not_found(kind, id));
        }
    }
    Ok(())
}
