//! In-app notifications (AI-first surface, requirements 8.1 to 8.5): how many
//! Needs-you items arrived since a person last looked, and the one command that
//! says they looked.
//!
//! Nothing here is a second queue. [`inbox_state`] runs the Needs-you read as the
//! caller and counts the items created after the caller's cursor; the newest ten
//! come back with it so the bell can list them. The cursor is
//! `notification_cursors.seen_through`, one row per membership (a person in one
//! workspace). [`mark_seen`] (`workflow.inbox.mark_seen`) moves it forward and
//! nowhere else: the stored value is `GREATEST(seen_through, LEAST(sent, now()))`,
//! so a client with a skewed clock or a hostile request can neither move it back
//! nor past the server's own time, and [`advance`] is the same rule as a pure
//! function (Property 27). Seen state resolves and hides nothing (requirement
//! 8.4): Needs you stays the source of truth until the item is decided.
//!
//! `mark_seen` is a person's own act. [`require_user_principal`] runs first, so a
//! service principal is refused before anything is read or written, and
//! `act_gate::excluded_reason` (the `workflow.inbox.` prefix) keeps an
//! AI-originated call away from it (requirement 8.5).

use chrono::{DateTime, Utc};
use sea_orm::{ConnectionTrait, DatabaseTransaction, DbBackend, Statement};
use serde_json::{json, Value};

use crate::db::DbRegistry;
use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::error::CommandError;
use crate::finance::commands::principal::require_user_principal;
use crate::finance::commands::uow::{self, Execution};
use crate::finance::workflow::needs_you::{self, NeedItem};
use crate::finance::workflow::service::{bid, envelope};
use crate::render::format_utc_isoformat;

/// The operation name of the command.
pub const OP_MARK_SEEN: &str = "workflow.inbox.mark_seen";

/// How many of the newest items the read returns for the bell to list.
pub const NEWEST: usize = 10;

/// The storage resolution of `timestamptz`: the pure rule rounds to it so it
/// agrees with the column to the last digit.
fn micros(t: DateTime<Utc>) -> DateTime<Utc> {
    DateTime::from_timestamp_micros(t.timestamp_micros()).unwrap_or(t)
}

/// The cursor after one `mark_seen`: `max(previous, min(sent, now))`. It never
/// decreases and never exceeds `now`, whatever `sent` is (past, equal or far in
/// the future). The SQL in [`mark_seen`] stores exactly this.
pub fn advance(
    previous: Option<DateTime<Utc>>,
    sent: DateTime<Utc>,
    now: DateTime<Utc>,
) -> DateTime<Utc> {
    let clamped = micros(sent).min(micros(now));
    previous.map_or(clamped, |p| p.max(clamped))
}

/// How many items arrived after the cursor. A person who has never looked has no
/// cursor, and everything counts as new.
pub fn unseen(created: &[DateTime<Utc>], seen_through: Option<DateTime<Utc>>) -> usize {
    created
        .iter()
        .filter(|at| seen_through.is_none_or(|seen| micros(**at) > micros(seen)))
        .count()
}

/// The cursor of the caller's membership, when they have ever looked.
async fn cursor(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
) -> Result<Option<DateTime<Utc>>, CommandError> {
    let row = tx
        .query_one(Statement::from_sql_and_values(
            DbBackend::Postgres,
            "SELECT seen_through FROM notification_cursors WHERE membership_id = $1::uuid",
            [ctx.membership_id().to_string().into()],
        ))
        .await?;
    row.map(|r| r.try_get::<DateTime<Utc>>("", "seen_through"))
        .transpose()
        .map_err(CommandError::from)
}

/// `reads/workflow/inbox_state`: `{seen_through, unseen_count, count, newest}`.
/// `seen_through` is null until the caller first looks; `count` is everything
/// that waits for them; `newest` is the [`NEWEST`] newest Needs-you items in the
/// read's own order, whether or not seen. The read writes nothing.
pub async fn inbox_state(
    tx: &DatabaseTransaction,
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
) -> Result<Value, CommandError> {
    let seen_through = cursor(tx, ctx).await?;
    let candidates = needs_you::candidates(tx, registry, ctx, Utc::now()).await?;
    let all = needs_you::merge(candidates, None, usize::MAX).items;
    let created: Vec<DateTime<Utc>> = all.iter().map(|item| item.created_at).collect();
    let newest: Vec<NeedItem> = all.into_iter().take(NEWEST).collect();
    Ok(json!({
        "seen_through": seen_through.map(format_utc_isoformat),
        "unseen_count": unseen(&created, seen_through),
        "count": created.len(),
        "newest": newest,
    }))
}

/// `workflow.inbox.mark_seen { seen_through }`: move the caller's cursor to the
/// newest listed item's time, never backwards and never past the server's time.
/// Needs only membership. The result says where the cursor is now and whether
/// this call moved it; a call that would move it back or sideways changes nothing.
pub async fn mark_seen(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    seen_through: DateTime<Utc>,
) -> Result<Execution, CommandError> {
    require_user_principal(ctx)?;
    let env = envelope(
        ctx,
        OP_MARK_SEEN,
        idempotency_key,
        json!({"seen_through": format_utc_isoformat(seen_through)}),
        None,
        None,
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let ctx = &inv.context;
            let membership = ctx.membership_id().to_string();
            let moved = tx
                .execute(Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    "INSERT INTO notification_cursors AS nc \
                         (membership_id, entity_id, user_id, seen_through) \
                     VALUES ($1::uuid, $2::uuid, $3::uuid, LEAST($4::timestamptz, now())) \
                     ON CONFLICT (membership_id) DO UPDATE SET \
                         seen_through = LEAST(EXCLUDED.seen_through, now()), \
                         row_version = nc.row_version + 1, \
                         updated_at = now() \
                     WHERE LEAST(EXCLUDED.seen_through, now()) > nc.seen_through",
                    [
                        membership.clone().into(),
                        ctx.entity_id().to_string().into(),
                        ctx.principal().id().to_string().into(),
                        seen_through.into(),
                    ],
                ))
                .await?
                .rows_affected()
                == 1;
            let stored = cursor(tx, ctx)
                .await?
                .ok_or_else(|| CommandError::dependency("inbox:cursor_not_recorded"))?;
            Ok(uow::succeeded(
                json!({
                    "seen_through": format_utc_isoformat(stored),
                    "advanced": moved,
                }),
                vec![bid("notification_cursor", membership)],
                vec![],
            ))
        })
    })
    .await
}

#[cfg(test)]
mod tests;
