//! Canonical lane adapter for the legacy perimeter (HC03).
//!
//! Once a tenant profile activates (`legal_entity_profile.migration_state =
//! 'ACTIVE'`) the legacy projection surface is retired on that tenant: the
//! canonical runtime projects into book-scoped tables (`book_journals`,
//! `book_journal_lines`, `book_heads`) and `chart_of_accounts` remains the
//! canonical account master (the name predates Finance OS — the posting
//! bridge resolves accounts from it). This module holds the activation
//! probe plus the canonical equivalents of the perimeter's journal-post
//! and report reads so no caller falls back to `projected_ledger_entries`,
//! the `current_balance` cache, or `tax_postings` behind the reader's back.
//!
//! `post_wire_journal` adapts the legacy wire journal shape
//! (`{description, value_date, lines:[{account_number, debit_amount,
//! credit_amount, tax?}]}`) onto `finance::posting::post_journal` —
//! resolving the execution context, binding a P05 claim to the exact
//! payload digest, and mapping the `Execution` back onto the perimeter's
//! `CommitOutcome` vocabulary so retry/dedupe semantics stay stable across
//! the migration (HC-T09).

use serde_json::Value as JsonValue;
use uuid::Uuid;

use sea_orm::{ConnectionTrait, DatabaseTransaction, Statement};

use crate::auth::TenantContext;
use crate::db::DbRegistry;
use crate::errors::PersistenceError;
use crate::finance::authorization::{self, RequestChannel, RequestSelection};
use crate::finance::commands::types::ReceiptState;
use crate::finance::commands::uow::Execution;
use crate::finance::context::{self, AccountingDate};
use crate::finance::posting::{self, JournalPosting, PostingLine};
use crate::ledger::{CommitOutcome, EXECUTION_CODE_VALIDATION_ERROR};

/// Which projection surface a tenant's ledger reads/writes live on.
#[derive(Debug, Clone, Copy)]
pub enum LaneScope {
    /// Pre-activation: the legacy engine still owns the tenant's writes
    /// and legacy projections are the balance truth. Not a fallback — the
    /// tenant has not migrated.
    Legacy,
    /// Activated: the canonical runtime owns writes; reports read the
    /// book-scoped projections only. `book_id = None` means the profile
    /// activated but no ACTIVE PRIMARY book exists yet — the canonical
    /// read surface is then *empty* (never a legacy fallback).
    Canonical {
        entity_id: Uuid,
        book_id: Option<Uuid>,
    },
}

impl LaneScope {
    /// The ACTIVE PRIMARY book, or a nil UUID when the activated tenant has
    /// none — canonical selects then match no rows (empty canonical truth
    /// is the correct answer, not legacy data).
    pub fn canonical_book(&self) -> Uuid {
        match self {
            LaneScope::Legacy => Uuid::nil(),
            LaneScope::Canonical { book_id, .. } => book_id.unwrap_or_else(Uuid::nil),
        }
    }
}

/// Probe the tenant's lane inside an already tenant-scoped transaction.
/// Single-entity tenant schemas carry at most one profile row.
pub async fn scope(tx: &DatabaseTransaction) -> Result<LaneScope, sea_orm::DbErr> {
    let row = tx
        .query_one(Statement::from_string(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT entity_id::text AS entity_id FROM legal_entity_profile \
             WHERE migration_state = 'ACTIVE' ORDER BY entity_id LIMIT 1"
                .to_string(),
        ))
        .await?;
    let Some(row) = row else {
        return Ok(LaneScope::Legacy);
    };
    let entity_id = Uuid::parse_str(&row.try_get::<String>("", "entity_id")?)
        .map_err(|e| sea_orm::DbErr::Custom(format!("entity_id decode: {e}")))?;
    let book_id = context::books::active_primary_book(tx, entity_id)
        .await
        .map_err(|e| sea_orm::DbErr::Custom(format!("primary book: {e}")))?;
    Ok(LaneScope::Canonical { entity_id, book_id })
}

/// True when the tenant's profile is ACTIVE — i.e. the canonical runtime
/// owns its ledger writes. Opens a short tenant-scoped read tx; callers
/// then either route writes through `post_wire_journal` or mark commits
/// `canonical_runtime` so the dispatch registry picks the right lane.
pub async fn activated(
    registry: &DbRegistry,
    ctx: &TenantContext,
) -> Result<bool, PersistenceError> {
    let target = crate::db::routing::resolve_target(registry, ctx).await?;
    crate::db::with_tenant_connection(registry, target, |tx| {
        Box::pin(async move {
            Ok::<bool, PersistenceError>(matches!(scope(tx).await?, LaneScope::Canonical { .. }))
        })
    })
    .await
}

/// `current_balance` column expression for the canonical lane: the sum of
/// the account's posted lines on the primary book. `account_alias` is the
/// chart alias in the outer query (or bare `chart_of_accounts`); the
/// interpolated pieces are a UUID literal and a fixed alias — never user
/// input.
pub fn balance_expr(book_id: Uuid, account_alias: &str) -> String {
    format!(
        "(SELECT COALESCE(SUM(l.debit_amount - l.credit_amount), 0.0000) \
         FROM book_journal_lines l \
         WHERE l.account_id = {account_alias}.id AND l.book_id = '{book_id}')"
    )
}

/// `FROM`-fragment replacement for `projected_ledger_entries e` on the
/// canonical lane: book-scoped journal lines joined to their header for
/// the description the legacy table denormalized. Column shape is
/// compatible: `e.id`, `e.posted_at`, `e.debit_amount`, `e.credit_amount`,
/// `e.account_id`, `e.source_event_id`, `e.journal_id` (= legacy
/// `journal_entry_id`), and `j.description` (SELECT lists must name it —
/// `e.description` does not exist on the canonical shape).
pub fn ledger_from(book_id: Uuid) -> String {
    format!(
        "book_journal_lines e JOIN book_journals j \
         ON j.id = e.journal_id AND e.book_id = '{book_id}'"
    )
}

/// Post the perimeter's wire journal through the canonical runtime.
///
/// `payload` is the exact legacy wire object the caller would have sent
/// `ledger::commit` — decoded here into a typed `JournalPosting`. The claim
/// binds to the canonical payload digest, so replaying the same
/// `idempotency_key` + payload returns the recorded `Replay` execution
/// rather than a second economic effect; the outcome is mapped back onto
/// `CommitOutcome` (`deduplicated` set on replay, `dynamic_version` =
/// committed ledger-event version) preserving the perimeter's result
/// contract across the migration.
///
/// Returns `Err` only for infrastructure failures; authorization, plan,
/// and business denials degrade to a `CommitOutcome` failure so perimeter
/// surfaces keep their fail-closed vocabulary.
pub async fn post_wire_journal(
    registry: &DbRegistry,
    ctx: &TenantContext,
    channel: RequestChannel,
    payload: &JsonValue,
    idempotency_key: &str,
) -> Result<CommitOutcome, PersistenceError> {
    // Scope probe first (tenant-scoped read only): the activated profile's
    // entity plus its ACTIVE PRIMARY book must be known before the adapter
    // resolves, because the claim layer requires the execution context's
    // bound book to equal the claim's bound book (LM-PAR-02).
    let target = crate::db::routing::resolve_target(registry, ctx).await?;
    let (entity_id, book_id) = crate::db::with_tenant_connection(registry, target, |tx| {
        Box::pin(async move {
            match scope(tx).await? {
                LaneScope::Canonical { entity_id, book_id } => Ok((entity_id, book_id)),
                LaneScope::Legacy => Err(PersistenceError::Storage("not_activated".to_string())),
            }
        })
    })
    .await?;
    let Some(book_id) = book_id else {
        return Ok(CommitOutcome::failure(
            EXECUTION_CODE_VALIDATION_ERROR,
            "canonical_book_unresolved:no ACTIVE PRIMARY book".to_string(),
        ));
    };

    let selection = RequestSelection {
        entity_id: Some(entity_id),
        book_id: Some(book_id),
        ..RequestSelection::default()
    };
    let fctx = match channel {
        RequestChannel::Rest => authorization::resolve_rest(registry, ctx, &selection).await,
        RequestChannel::Graphql => authorization::resolve_graphql(registry, ctx, &selection).await,
        RequestChannel::Mcp => authorization::resolve_mcp(registry, ctx, &selection).await,
        // Local/Worker submits arrive through the copilot gate or internal
        // dispatch paths — they bind REST-class claims (user-principal
        // claims; service principals resolve through their own adapters).
        _ => authorization::resolve_rest(registry, ctx, &selection).await,
    };
    let fctx = match fctx {
        Ok(c) => c,
        Err(e) => {
            return Ok(CommitOutcome::failure(
                EXECUTION_CODE_VALIDATION_ERROR,
                format!("{}:{}", e.code(), e.reason()),
            ));
        }
    };
    if fctx.entity_id() != entity_id {
        // Defense in depth — the adapter resolved a different entity than
        // the activated profile's (the lane fence already guarantees the
        // profile is ACTIVE).
        return Ok(CommitOutcome::failure(
            EXECUTION_CODE_VALIDATION_ERROR,
            "entity_mismatch".to_string(),
        ));
    }

    let Some(posting) = wire_to_posting(payload, idempotency_key, book_id) else {
        return Ok(CommitOutcome::failure(
            EXECUTION_CODE_VALIDATION_ERROR,
            "journal_payload_malformed".to_string(),
        ));
    };

    let binding = posting.claim_binding(&fctx, book_id);
    let claim = match authorization::mint_claim(registry, &fctx, &binding).await {
        Ok(c) => c,
        Err(e) => {
            return Ok(CommitOutcome::failure(
                EXECUTION_CODE_VALIDATION_ERROR,
                format!("{}:{}", e.code(), e.reason()),
            ));
        }
    };
    let mut posting = posting;
    posting.claim_id = Some(claim.id);

    match posting::post_journal(registry, &fctx, posting).await {
        Ok(exec) => Ok(execution_outcome(exec)),
        Err(e) => Ok(CommitOutcome::failure(
            EXECUTION_CODE_VALIDATION_ERROR,
            format!("{}:{}", e.code(), e.reason()),
        )),
    }
}

/// Decode the legacy wire journal object into a typed `JournalPosting`.
/// `account_name`/`account_type` hints are dropped: the canonical account
/// master owns identity; `tax` payloads pass through to the posting-plan
/// validator, which requires `{code: non-empty, ...}`.
fn wire_to_posting(
    payload: &JsonValue,
    idempotency_key: &str,
    book_id: Uuid,
) -> Option<JournalPosting> {
    let description = payload.get("description")?.as_str()?.to_string();
    let value_date = payload.get("value_date")?.as_str()?;
    let accounting_date = AccountingDate::parse(value_date).ok()?;
    let raw_lines = payload.get("lines")?.as_array()?;
    if raw_lines.is_empty() {
        return None;
    }
    let mut lines = Vec::with_capacity(raw_lines.len());
    for line in raw_lines {
        let account_number = line.get("account_number")?.as_str()?.to_string();
        let debit = line.get("debit_amount")?.as_str()?.to_string();
        let credit = line.get("credit_amount")?.as_str()?.to_string();
        let tax = line.get("tax").filter(|t| !t.is_null()).cloned();
        lines.push(PostingLine {
            account_number,
            debit,
            credit,
            currency: None,
            dimension_set_id: None,
            tax,
        });
    }
    Some(JournalPosting {
        idempotency_key: idempotency_key.to_string(),
        book_id: Some(book_id),
        accounting_date,
        description,
        lines,
        source_refs: Vec::new(),
        correlation_id: None,
        causation_id: None,
        claim_id: None,
    })
}

/// Map the canonical execution onto the perimeter's outcome vocabulary.
fn execution_outcome(exec: Execution) -> CommitOutcome {
    let (receipt, deduplicated) = match exec {
        Execution::Committed { receipt, .. } => (receipt, false),
        Execution::Replay { receipt, .. } => (receipt, true),
    };
    let version = receipt
        .result
        .as_ref()
        .and_then(|r| r.get("committed_version"))
        .and_then(|v| v.as_i64())
        .unwrap_or(0) as i32;
    match receipt.state {
        ReceiptState::Succeeded => CommitOutcome {
            success: true,
            execution_code: 0,
            dynamic_version: version,
            tracking_error: String::new(),
            deduplicated,
        },
        _ => CommitOutcome {
            success: false,
            execution_code: EXECUTION_CODE_VALIDATION_ERROR,
            dynamic_version: version,
            tracking_error: format!(
                "{}:{}",
                receipt.error_code.as_deref().unwrap_or("failed"),
                receipt.error_reason.as_deref().unwrap_or("")
            ),
            deduplicated,
        },
    }
}
