//! The command surface of `finance::reconciliation::service` — every
//! write is a typed command through `uow::execute` (receipt + effects +
//! audit in the same tx). Commands that move money (`match.commit`,
//! `match.reverse`, `adjustment.record`) declare `envelope.posting` so
//! the UoW takes period guards in contract order before the handler runs.
//!
//! Capability mapping (the fixed §8.1 vocabulary):
//! - `recon.session.*` / `recon.candidates.generate` /
//!   `recon.match.{confirm,reject,commit}` / `recon.line.{ignore,park}` →
//!   `bank:match`
//! - `recon.match.reverse` → `payment:reconcile` (it unwinds allocations
//!   through the settlements reversal path)
//! - `recon.adjustment.record` → `journal:adjust`
//!
//! Money commits only through C05's typed settlements lane — this module
//! never writes `ar_*`/`ap_*`/`payment_records` tables directly.

use uuid::Uuid;

use crate::db::DbRegistry;
use crate::finance::authorization::{capability, ResolvedExecutionContext};
use crate::finance::commands::envelope::{CommandEnvelope, CommandTarget, PostingScope};
use crate::finance::commands::types::{BusinessId, NewEffect, OutcomeKind};
use crate::finance::commands::uow;
use crate::finance::commands::uow::Execution;
use crate::finance::context::AccountingDate;
use crate::render::format_money;

use super::adjustments;
use super::error::ReconError;
use super::lines;
use super::matches;
use super::sessions;
use super::types::*;

const EFFECT_MATCH: &str = "RECON_MATCH";
const EFFECT_SESSION: &str = "RECON_SESSION";
const EFFECT_ADJUSTMENT: &str = "RECON_ADJUSTMENT";
const EFFECT_PAYMENT: &str = "PAYMENT_RECORD";
const EFFECT_JOURNAL: &str = "BOOK_JOURNAL";
const EFFECT_WORK_ITEM: &str = "WORK_ITEM";

fn require(ctx: &ResolvedExecutionContext, cap: &str) -> Result<(), ReconError> {
    if !ctx.has_capability(cap) {
        return Err(ReconError::forbidden(format!("capability:{cap}")));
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

fn posting_scope(book_id: Uuid, accounting_date: AccountingDate) -> Option<PostingScope> {
    Some(PostingScope {
        accounting_date,
        book_ids: vec![book_id],
    })
}

// ---------------------------------------------------------------------------
// recon.session.open
// ---------------------------------------------------------------------------

/// `recon.session.open` — bind a statement window on one bank account.
/// `bank:match`.
pub async fn open_session(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: OpenSessionSpec,
) -> Result<Execution, ReconError> {
    require(ctx, capability::BANK_MATCH)?;
    let env = envelope(
        ctx,
        command::SESSION_OPEN,
        idempotency_key,
        serde_json::json!({
            "bank_account_id": spec.bank_account_id.to_string(),
            "window_start": spec.window_start.to_db_string(),
            "window_end": spec.window_end.to_db_string(),
            "opening_balance": format_money(&spec.opening_balance),
            "closing_balance": format_money(&spec.closing_balance),
            "statement_reference": spec.statement_reference,
        }),
        Some(CommandTarget {
            resource_kind: "bank_accounts".to_string(),
            resource_id: spec.bank_account_id.to_string(),
            expected_version: None,
        }),
        None,
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let result = sessions::open(tx, &inv, &spec)
                .await
                .map_err(ReconError::into_command)?;
            let session_id: Uuid = result["session_id"]
                .as_str()
                .and_then(|s| s.parse().ok())
                .unwrap_or_default();
            Ok(uow::succeeded(
                result,
                vec![bid(EFFECT_SESSION, session_id)],
                vec![effect(
                    EFFECT_SESSION,
                    "session:0".into(),
                    inv.context.book_id(),
                    Some(session_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(ReconError::from)
}

// ---------------------------------------------------------------------------
// recon.candidates.generate
// ---------------------------------------------------------------------------

/// `recon.candidates.generate` — run the engine over the session's
/// pending members and persist each proposal (PROPOSED).
/// `bank:match`.
pub async fn generate_candidates_command(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: GenerateSpec,
) -> Result<Execution, ReconError> {
    require(ctx, capability::BANK_MATCH)?;
    let env = envelope(
        ctx,
        command::CANDIDATES_GENERATE,
        idempotency_key,
        serde_json::json!({
            "session_id": spec.session_id.to_string(),
            "policy_id": spec.policy.policy_id(),
            "policy_version": spec.policy.policy_version(),
        }),
        Some(CommandTarget {
            resource_kind: "recon_sessions".to_string(),
            resource_id: spec.session_id.to_string(),
            expected_version: None,
        }),
        None,
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let result = matches::generate(tx, &inv, &spec)
                .await
                .map_err(ReconError::into_command)?;
            Ok(uow::succeeded(
                result,
                vec![bid(EFFECT_SESSION, spec.session_id)],
                vec![effect(
                    EFFECT_SESSION,
                    "candidates:0".into(),
                    inv.context.book_id(),
                    Some(spec.session_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(ReconError::from)
}

// ---------------------------------------------------------------------------
// recon.match.confirm / recon.match.reject — operator lifecycle
// ---------------------------------------------------------------------------

/// `recon.match.confirm` — PROPOSED → CONFIRMED after advisory
/// revalidation under the pinned policy. `bank:match`.
pub async fn confirm_match(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: ConfirmSpec,
) -> Result<Execution, ReconError> {
    require(ctx, capability::BANK_MATCH)?;
    let env = envelope(
        ctx,
        command::MATCH_CONFIRM,
        idempotency_key,
        serde_json::json!({"match_id": spec.match_id.to_string()}),
        Some(CommandTarget {
            resource_kind: "recon_matches".to_string(),
            resource_id: spec.match_id.to_string(),
            expected_version: spec.expected_version,
        }),
        None,
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let result = matches::confirm(tx, &inv, &spec)
                .await
                .map_err(ReconError::into_command)?;
            Ok(uow::succeeded(
                result,
                vec![bid(EFFECT_MATCH, spec.match_id)],
                vec![effect(
                    EFFECT_MATCH,
                    "match:0".into(),
                    inv.context.book_id(),
                    Some(spec.match_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(ReconError::from)
}

/// `recon.match.reject` — free pre-commit rejection. `bank:match`.
pub async fn reject_match(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: RejectSpec,
) -> Result<Execution, ReconError> {
    require(ctx, capability::BANK_MATCH)?;
    let env = envelope(
        ctx,
        command::MATCH_REJECT,
        idempotency_key,
        serde_json::json!({
            "match_id": spec.match_id.to_string(),
            "reason": spec.reason,
        }),
        Some(CommandTarget {
            resource_kind: "recon_matches".to_string(),
            resource_id: spec.match_id.to_string(),
            expected_version: None,
        }),
        None,
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let result = matches::reject(tx, &inv, &spec)
                .await
                .map_err(ReconError::into_command)?;
            Ok(uow::succeeded(
                result,
                vec![bid(EFFECT_MATCH, spec.match_id)],
                vec![effect(
                    EFFECT_MATCH,
                    "match:0".into(),
                    inv.context.book_id(),
                    Some(spec.match_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(ReconError::from)
}

// ---------------------------------------------------------------------------
// recon.match.commit — the money path through C05
// ---------------------------------------------------------------------------

/// `recon.match.commit` — CONFIRMED → COMMITTED. Revalidates under the
/// pinned policy inside the member lock set, then produces payments
/// (receipts for credit lines against AR items; payments for debit lines
/// against AP items) or binds an already-posted payment — all inside one
/// transaction. `bank:match`.
///
/// Posting scope: per-line posting dates are each guarded inside the tx
/// by the posting bridge's own period check; the envelope scope (when a
/// caller pins a date) takes the contract-order guard early.
pub async fn commit_match(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: CommitSpec,
) -> Result<Execution, ReconError> {
    require(ctx, capability::BANK_MATCH)?;
    let book_id = ctx
        .book_id()
        .ok_or_else(|| ReconError::forbidden("commit_requires_book_scope"))?;
    let guard_date = spec.accounting_date;
    let env = envelope(
        ctx,
        command::MATCH_COMMIT,
        idempotency_key,
        serde_json::json!({
            "match_id": spec.match_id.to_string(),
            "accounting_date": spec.accounting_date.map(|d| d.to_db_string()),
        }),
        Some(CommandTarget {
            resource_kind: "recon_matches".to_string(),
            resource_id: spec.match_id.to_string(),
            expected_version: spec.expected_version,
        }),
        guard_date.and_then(|d| posting_scope(book_id, d)),
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let result = matches::commit(tx, &inv, &spec)
                .await
                .map_err(ReconError::into_command)?;
            let mut bids = vec![bid(EFFECT_MATCH, spec.match_id)];
            let mut effects = vec![effect(
                EFFECT_MATCH,
                "match:0".into(),
                Some(book_id),
                Some(spec.match_id.to_string()),
            )];
            if let Some(payments) = result
                .get("produced")
                .and_then(|p| p.get("payments"))
                .and_then(|p| p.as_array())
            {
                for (i, p) in payments.iter().enumerate() {
                    if let Some(pid) = p.get("payment_id").and_then(|v| v.as_str()) {
                        bids.push(bid(EFFECT_PAYMENT, pid));
                        effects.push(effect(
                            EFFECT_PAYMENT,
                            format!("payment:{i}"),
                            Some(book_id),
                            Some(pid.to_string()),
                        ));
                    }
                    if let Some(j) = p.get("journal_id").and_then(|v| v.as_str()) {
                        if !j.is_empty() && j != "null" {
                            bids.push(bid(EFFECT_JOURNAL, j));
                            effects.push(effect(
                                EFFECT_JOURNAL,
                                format!("journal:{i}"),
                                Some(book_id),
                                Some(j.to_string()),
                            ));
                        }
                    }
                }
            }
            Ok(uow::succeeded(result, bids, effects))
        })
    })
    .await
    .map_err(ReconError::from)
}

// ---------------------------------------------------------------------------
// recon.match.reverse — committed undo = reversal (new facts)
// ---------------------------------------------------------------------------

/// `recon.match.reverse` — COMMITTED → REVERSED. Produced allocations
/// unwind through `payments::reverse`; the bank lines release back to
/// QUEUED. `payment:reconcile`.
pub async fn reverse_match(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: ReverseSpec,
) -> Result<Execution, ReconError> {
    require(ctx, capability::PAYMENT_RECONCILE)?;
    let book_id = ctx
        .book_id()
        .ok_or_else(|| ReconError::forbidden("reverse_requires_book_scope"))?;
    let env = envelope(
        ctx,
        command::MATCH_REVERSE,
        idempotency_key,
        serde_json::json!({
            "match_id": spec.match_id.to_string(),
            "accounting_date": spec.accounting_date.to_db_string(),
        }),
        Some(CommandTarget {
            resource_kind: "recon_matches".to_string(),
            resource_id: spec.match_id.to_string(),
            expected_version: spec.expected_version,
        }),
        posting_scope(book_id, spec.accounting_date),
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let result = matches::reverse(tx, &inv, &spec)
                .await
                .map_err(ReconError::into_command)?;
            Ok(uow::succeeded(
                result,
                vec![bid(EFFECT_MATCH, spec.match_id)],
                vec![effect(
                    EFFECT_MATCH,
                    "match:0".into(),
                    Some(book_id),
                    Some(spec.match_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(ReconError::from)
}

// ---------------------------------------------------------------------------
// recon.line.ignore / recon.line.park — explicit dispositions
// ---------------------------------------------------------------------------

/// `recon.line.ignore` — resolve a line as needing no book fact.
/// `bank:match`.
pub async fn ignore_line(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: IgnoreSpec,
) -> Result<Execution, ReconError> {
    require(ctx, capability::BANK_MATCH)?;
    let env = envelope(
        ctx,
        command::LINE_IGNORE,
        idempotency_key,
        serde_json::json!({
            "session_id": spec.session_id.to_string(),
            "bank_line_id": spec.bank_line_id.to_string(),
            "reason": spec.reason,
        }),
        Some(CommandTarget {
            resource_kind: "bank_statement_lines".to_string(),
            resource_id: spec.bank_line_id.to_string(),
            expected_version: None,
        }),
        None,
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let result = lines::ignore(tx, &inv, &spec)
                .await
                .map_err(ReconError::into_command)?;
            Ok(uow::succeeded(
                result,
                vec![bid(EFFECT_SESSION, spec.session_id)],
                vec![effect(
                    EFFECT_SESSION,
                    "line:0".into(),
                    inv.context.book_id(),
                    Some(spec.bank_line_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(ReconError::from)
}

/// `recon.line.park` — resolve a line by parking it as a WorkItem.
/// `bank:match`.
pub async fn park_line(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: ParkSpec,
) -> Result<Execution, ReconError> {
    require(ctx, capability::BANK_MATCH)?;
    let env = envelope(
        ctx,
        command::LINE_PARK,
        idempotency_key,
        serde_json::json!({
            "session_id": spec.session_id.to_string(),
            "bank_line_id": spec.bank_line_id.to_string(),
            "reason": spec.reason,
        }),
        Some(CommandTarget {
            resource_kind: "bank_statement_lines".to_string(),
            resource_id: spec.bank_line_id.to_string(),
            expected_version: None,
        }),
        None,
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let result = lines::park(tx, &inv, &spec)
                .await
                .map_err(ReconError::into_command)?;
            let wi = result
                .get("work_item_id")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string();
            Ok(uow::succeeded(
                result,
                vec![
                    bid(EFFECT_SESSION, spec.session_id),
                    bid(EFFECT_WORK_ITEM, wi.clone()),
                ],
                vec![effect(
                    EFFECT_WORK_ITEM,
                    "work-item:0".into(),
                    inv.context.book_id(),
                    Some(wi),
                )],
            ))
        })
    })
    .await
    .map_err(ReconError::from)
}

// ---------------------------------------------------------------------------
// recon.adjustment.record — explicit balancing through the posting path
// ---------------------------------------------------------------------------

/// `recon.adjustment.record` — book a bank-side fee/FX/rounding fact
/// through `commit_journal` with its own evidence (and optional bound
/// approval). `journal:adjust`.
pub async fn record_adjustment(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: AdjustmentSpec,
) -> Result<Execution, ReconError> {
    require(ctx, capability::JOURNAL_ADJUST)?;
    let book_id = ctx
        .book_id()
        .ok_or_else(|| ReconError::forbidden("adjustment_requires_book_scope"))?;
    let guard_date = spec.accounting_date;
    let env = envelope(
        ctx,
        command::ADJUSTMENT_RECORD,
        idempotency_key,
        serde_json::json!({
            "session_id": spec.session_id.to_string(),
            "bank_line_id": spec.bank_line_id.to_string(),
            "classification": spec.classification.as_str(),
            "counterpart_account_id": spec.counterpart_account_id.to_string(),
            "reason": spec.reason,
            "evidence_id": spec.evidence_id.map(|e| e.to_string()),
        }),
        Some(CommandTarget {
            resource_kind: "bank_statement_lines".to_string(),
            resource_id: spec.bank_line_id.to_string(),
            expected_version: None,
        }),
        guard_date.and_then(|d| posting_scope(book_id, d)),
        spec.approval_id,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let result = adjustments::record(tx, &inv, &spec)
                .await
                .map_err(ReconError::into_command)?;
            let adjustment_id = result
                .get("adjustment_id")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string();
            let journal_id = result
                .get("journal_id")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string();
            let mut bids = vec![bid(EFFECT_ADJUSTMENT, adjustment_id.clone())];
            let mut effects = vec![effect(
                EFFECT_ADJUSTMENT,
                "adjustment:0".into(),
                Some(book_id),
                Some(adjustment_id),
            )];
            if !journal_id.is_empty() && journal_id != "null" {
                bids.push(bid(EFFECT_JOURNAL, journal_id.clone()));
                effects.push(effect(
                    EFFECT_JOURNAL,
                    "journal:0".into(),
                    Some(book_id),
                    Some(journal_id),
                ));
            }
            Ok(uow::succeeded(result, bids, effects))
        })
    })
    .await
    .map_err(ReconError::from)
}

// ---------------------------------------------------------------------------
// recon.session.close — the close-out gate
// ---------------------------------------------------------------------------

/// `recon.session.close` — OPEN → CLOSED when every in-window line is
/// resolved AND opening + Σ signed lines == asserted closing.
/// `bank:match`.
pub async fn close_session(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: CloseSpec,
) -> Result<Execution, ReconError> {
    require(ctx, capability::BANK_MATCH)?;
    let env = envelope(
        ctx,
        command::SESSION_CLOSE,
        idempotency_key,
        serde_json::json!({
            "session_id": spec.session_id.to_string(),
        }),
        Some(CommandTarget {
            resource_kind: "recon_sessions".to_string(),
            resource_id: spec.session_id.to_string(),
            expected_version: spec.expected_version,
        }),
        None,
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let result = sessions::close(tx, &inv, &spec)
                .await
                .map_err(ReconError::into_command)?;
            Ok(uow::succeeded(
                result,
                vec![bid(EFFECT_SESSION, spec.session_id)],
                vec![effect(
                    EFFECT_SESSION,
                    "session:0".into(),
                    inv.context.book_id(),
                    Some(spec.session_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(ReconError::from)
}
