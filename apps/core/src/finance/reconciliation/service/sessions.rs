//! Session lifecycle — open binds a bank account + statement window +
//! balance assertions inside the account row lock (the deterministic
//! concurrency surface); close gates on every in-window line resolved
//! plus the opening + signed-lines = closing tie (handoff §12.4).
//!
//! In-window lines that commit while a session is open attach to its
//! membership on the next mutating command (`attach_in_window` runs at
//! the top of every session command — the session is a live claim on its
//! window, not a frozen snapshot).

use sea_orm::DatabaseTransaction;
use uuid::Uuid;

use super::categorized;
use super::digest;
use super::error::ReconError;
use super::rows::{self, AccountRow};
use super::types::*;
use crate::finance::commands::uow::Invocation;
use crate::render::format_money;

/// Load + lock a session row, demanding OPEN.
pub(crate) async fn require_open_session(
    tx: &DatabaseTransaction,
    session_id: Uuid,
) -> Result<SessionRow, ReconError> {
    let session = rows::lock_session(tx, session_id)
        .await?
        .ok_or_else(|| ReconError::not_found("recon_sessions", session_id))?;
    match session.status {
        SessionStatus::Open => Ok(session),
        SessionStatus::Closed => Err(ReconError::forbidden(format!(
            "session_closed:{session_id}"
        ))),
        SessionStatus::Stale => Err(ReconError::forbidden(format!("session_stale:{session_id}"))),
    }
}

/// Entity binding — every session command enforces it so a session id
/// minted under one entity can never be driven from another.
pub(crate) fn require_entity(session: &SessionRow, inv: &Invocation) -> Result<(), ReconError> {
    if session.entity_id != inv.context.entity_id() {
        return Err(ReconError::forbidden(format!(
            "session_entity_mismatch:{}",
            session.session_id
        )));
    }
    Ok(())
}

/// Attach newly-committed in-window lines to an OPEN session (the
/// membership is a live claim — a line landing inside the window joins
/// the session that must resolve it). Returns how many new members
/// attached.
pub(crate) async fn attach_in_window(
    tx: &DatabaseTransaction,
    session: &SessionRow,
    command_id: Option<Uuid>,
    principal_kind: Option<&str>,
    principal_id: Option<Uuid>,
) -> Result<i64, ReconError> {
    let lines = rows::in_window_lines(
        tx,
        session.entity_id,
        session.bank_account_id,
        session.window_start,
        session.window_end,
    )
    .await?;
    let mut attached: i64 = 0;
    for line in &lines {
        if rows::fetch_session_line(tx, session.session_id, line.bank_line_id)
            .await?
            .is_none()
        {
            rows::attach_session_line(
                tx,
                session.session_id,
                session.entity_id,
                line.bank_line_id,
                line.amount,
                &line.direction,
                &line.currency,
                line.booking_date,
            )
            .await?;
            attached += 1;
            // A line categorised before this session saw it is already in the
            // books: resolve it here, or the session could never close.
            if line.recon_status == "MATCHED" {
                if let Some(done) = categorized::for_line(tx, session.entity_id, line).await? {
                    categorized::resolve_in_session(tx, session, &done).await?;
                }
            }
        }
    }
    if attached > 0 {
        rows::append_session_event(
            tx,
            session.session_id,
            session.entity_id,
            SessionEventKind::LinesAttached,
            &serde_json::json!({"attached": attached.to_string()}),
            command_id,
            principal_kind,
            principal_id,
        )
        .await?;
    }
    Ok(attached)
}

/// Refresh session counters + advance the checkpoint (every mutating
/// session command ends through this so resumability is observable).
pub(crate) async fn checkpoint(
    tx: &DatabaseTransaction,
    session_id: Uuid,
    detail: serde_json::Value,
) -> Result<serde_json::Value, ReconError> {
    let session = rows::fetch_session(tx, session_id)
        .await?
        .ok_or_else(|| ReconError::not_found("recon_sessions", session_id))?;
    let seq = rows::advance_checkpoint(tx, session_id, session.row_version, detail).await?;
    Ok(serde_json::json!({"checkpoint_seq": seq.to_string()}))
}

/// `recon.session.open` handler — account lock → conflict surface →
/// insert → attach in-window lines → events.
pub async fn open(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    spec: &OpenSessionSpec,
) -> Result<serde_json::Value, ReconError> {
    let ctx = &inv.context;
    let entity_id = ctx.entity_id();
    let book_id = ctx
        .book_id()
        .ok_or_else(|| ReconError::forbidden("session_requires_book_scope"))?;
    let (start, end) = (spec.window_start.naive(), spec.window_end.naive());
    if start > end {
        return Err(ReconError::forbidden("window_inverted"));
    }

    // The deterministic conflict surface: serialize on the account row.
    let account: AccountRow = rows::lock_account(tx, entity_id, spec.bank_account_id)
        .await?
        .ok_or_else(|| ReconError::not_found("bank_accounts", spec.bank_account_id))?;
    if account.status != "ACTIVE" {
        return Err(ReconError::forbidden(format!(
            "account_not_active:{}",
            spec.bank_account_id
        )));
    }

    let session_id = digest::session_identity(
        &entity_id,
        &spec.bank_account_id,
        &spec.window_start.to_db_string(),
        &spec.window_end.to_db_string(),
    );
    let (by_kind, by_id) = (ctx.principal().kind_str().to_string(), ctx.principal().id());

    if let Some(existing) = rows::fetch_session(tx, session_id).await? {
        // Same deterministic identity → replay the open (the caller's
        // own resume), but material must be byte-identical.
        let same = existing.opening_balance == spec.opening_balance
            && existing.closing_balance == spec.closing_balance
            && existing.statement_reference.as_deref() == spec.statement_reference.as_deref();
        if !same {
            return Err(ReconError::idempotency_conflict(
                "recon_sessions",
                session_id,
            ));
        }
        return Ok(session_json(&existing, None));
    }
    if let Some(other) = rows::open_session_for_account(tx, entity_id, spec.bank_account_id).await?
    {
        // A different window's session holds the account — deterministic
        // conflict (the unique index would also catch a race the lock
        // missed; either way the loser is typed).
        return Err(ReconError::retryable(format!(
            "session_already_open:{}",
            other.session_id
        )));
    }

    rows::insert_session(
        tx,
        session_id,
        entity_id,
        spec.bank_account_id,
        book_id,
        start,
        end,
        spec.opening_balance,
        spec.closing_balance,
        &account.currency,
        spec.statement_reference.as_deref(),
        inv.command_id,
        &by_kind,
        by_id,
    )
    .await?;

    rows::append_session_event(
        tx,
        session_id,
        entity_id,
        SessionEventKind::Opened,
        &serde_json::json!({
            "bank_account_id": spec.bank_account_id.to_string(),
            "book_id": book_id.to_string(),
            "window_start": spec.window_start.to_db_string(),
            "window_end": spec.window_end.to_db_string(),
            "opening_balance": format_money(&spec.opening_balance),
            "closing_balance": format_money(&spec.closing_balance),
            "currency": account.currency,
        }),
        Some(inv.command_id),
        Some(&by_kind),
        Some(by_id),
    )
    .await?;

    let session = rows::fetch_session(tx, session_id)
        .await?
        .ok_or_else(|| ReconError::dependency("session_reopen"))?;
    let attached = attach_in_window(
        tx,
        &session,
        Some(inv.command_id),
        Some(&by_kind),
        Some(by_id),
    )
    .await?;
    rows::advance_checkpoint(
        tx,
        session_id,
        1,
        serde_json::json!({
            "opened": true,
            "attached": attached.to_string(),
        }),
    )
    .await?;
    let session = rows::fetch_session(tx, session_id)
        .await?
        .ok_or_else(|| ReconError::dependency("session_reopen"))?;
    Ok(session_json(&session, None))
}

/// `recon.session.close` handler — the close-out gate (handoff §12.4):
/// every in-window line resolved (matched/ignored/parked/adjusted) AND
/// opening + Σ signed attached lines == closing. The conclusion records
/// the totals + the tie so the badge is a fact, not a claim.
pub async fn close(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    spec: &CloseSpec,
) -> Result<serde_json::Value, ReconError> {
    let session = require_open_session(tx, spec.session_id).await?;
    require_entity(&session, inv)?;
    let (by_kind, by_id) = (
        inv.context.principal().kind_str().to_string(),
        inv.context.principal().id(),
    );
    // Lines committed inside the window after the session opened still
    // belong to it — completeness is evaluated over live membership.
    attach_in_window(
        tx,
        &session,
        Some(inv.command_id),
        Some(&by_kind),
        Some(by_id),
    )
    .await?;
    let session = rows::fetch_session(tx, spec.session_id)
        .await?
        .ok_or_else(|| ReconError::not_found("recon_sessions", spec.session_id))?;
    if let Some(v) = spec.expected_version {
        if v != session.row_version {
            return Err(ReconError::version_conflict(
                "recon_sessions",
                spec.session_id,
            ));
        }
    }

    let counts = rows::session_line_counts(tx, spec.session_id).await?;
    let mut pending: i64 = 0;
    let mut committed: i64 = 0;
    let mut ignored: i64 = 0;
    let mut parked: i64 = 0;
    let mut adjusted: i64 = 0;
    for (k, n) in &counts {
        match k.as_str() {
            "PENDING" => pending = *n,
            "COMMITTED" => committed = *n,
            "IGNORED" => ignored = *n,
            "PARKED" => parked = *n,
            "ADJUSTED" => adjusted = *n,
            _ => {}
        }
    }
    if pending > 0 {
        return Err(ReconError::forbidden(format!("unresolved_lines:{pending}")));
    }
    // The balance tie reads the membership snapshot (one consistent
    // snapshot — session lines carry the signed amount + currency).
    let signed_total = rows::session_signed_total(tx, spec.session_id).await?;
    let computed_close = session
        .opening_balance
        .checked_add(signed_total)
        .ok_or_else(|| ReconError::dependency("balance_tie_overflow"))?;
    if computed_close != session.closing_balance {
        return Err(ReconError::forbidden(format!(
            "balance_tie_failed:{}!={}",
            format_money(&computed_close),
            format_money(&session.closing_balance)
        )));
    }
    let conclusion = serde_json::json!({
        "opening_balance": format_money(&session.opening_balance),
        "signed_lines": format_money(&signed_total),
        "computed_closing": format_money(&computed_close),
        "asserted_closing": format_money(&session.closing_balance),
        "currency": session.currency,
        "lines_total": session.lines_total.to_string(),
        "committed": committed.to_string(),
        "ignored": ignored.to_string(),
        "parked": parked.to_string(),
        "adjusted": adjusted.to_string(),
    });
    rows::close_session(
        tx,
        spec.session_id,
        session.row_version,
        &conclusion,
        inv.command_id,
        &by_kind,
        by_id,
    )
    .await?;
    rows::append_session_event(
        tx,
        spec.session_id,
        session.entity_id,
        SessionEventKind::Closed,
        &conclusion,
        Some(inv.command_id),
        Some(&by_kind),
        Some(by_id),
    )
    .await?;
    Ok(serde_json::json!({
        "session_id": spec.session_id.to_string(),
        "status": "CLOSED",
        "conclusion": conclusion,
    }))
}

/// The public session JSON shape.
pub fn session_json(session: &SessionRow, extra: Option<serde_json::Value>) -> serde_json::Value {
    let mut v = serde_json::json!({
        "session_id": session.session_id.to_string(),
        "entity_id": session.entity_id.to_string(),
        "bank_account_id": session.bank_account_id.to_string(),
        "book_id": session.book_id.to_string(),
        "window_start": session.window_start.to_string(),
        "window_end": session.window_end.to_string(),
        "opening_balance": format_money(&session.opening_balance),
        "closing_balance": format_money(&session.closing_balance),
        "currency": session.currency,
        "statement_reference": session.statement_reference,
        "status": session.status.as_str(),
        "lines_total": session.lines_total.to_string(),
        "lines_resolved": session.lines_resolved.to_string(),
        "checkpoint_seq": session.checkpoint_seq.to_string(),
        "conclusion": session.conclusion,
        "row_version": session.row_version.to_string(),
    });
    if let Some(extra) = extra {
        if let (Some(base), Some(ext)) = (v.as_object_mut(), extra.as_object()) {
            for (k, e) in ext {
                base.insert(k.clone(), e.clone());
            }
        }
    }
    v
}
