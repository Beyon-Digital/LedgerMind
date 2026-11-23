//! The suggestion lifecycle (AI-first surface, requirement 2.6).
//!
//! A pending AI suggestion ends in exactly one of two states, once:
//!
//! - **accepted** by [`crate::copilot::CopilotEngine::accept_suggestion`], which
//!   submits the suggestion's journal through the gate under the deterministic
//!   execution identity [`execution_id`], so a repeated or concurrent accept
//!   replays one gate run, and then moves `PENDING` to `ACCEPTED`;
//! - **rejected** by [`reject`], the person-only v2 command
//!   `agent.suggestion.reject`, which moves `PENDING` to `REJECTED` under the
//!   canonical unit of work. That replaces the session-only "Not now" a client
//!   used to keep in its own memory: a rejection is durable and the receipt is
//!   its audit.
//!
//! Once a suggestion is not `PENDING` it is never changed again: accepting a
//! rejected suggestion and rejecting an accepted one are both refused, and
//! change nothing. `ai_suggestions.status` has no database CHECK
//! (`m20260824_000104_create_ai_tables.rs`), so the guard is the conditional
//! `UPDATE ... WHERE status = 'PENDING'` in both directions.
//!
//! The command is a person's own act: [`require_user_principal`] runs first, and
//! `act_gate::excluded_reason` keeps an AI-originated call away from it.

use sea_orm::{ConnectionTrait, DbBackend, Statement};
use serde_json::json;
use uuid::Uuid;

use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::envelope::CommandEnvelope;
use crate::finance::commands::error::CommandError;
use crate::finance::commands::principal::require_user_principal;
use crate::finance::commands::types::BusinessId;
use crate::finance::commands::uow::{self, Execution};
use crate::finance::commands::{digest, SourceRef};

/// The operation name of the reject command.
pub const OP_REJECT: &str = "agent.suggestion.reject";

/// The scope that decides a suggestion, as the accept route requires it.
pub const DECIDE_SCOPE: &str = "copilot:write";

/// The execution identity of one accept attempt on a suggestion: a name-based
/// UUID over the workspace, the suggestion and the number of attempts already
/// spent. Every accept that finds the same count, from any tab, any retry or any
/// member, anchors the gate's request nonce and idempotency keys
/// (`copilot-act:{anchor}:request|decide|post`) on the same value and replays one
/// run instead of posting twice. An attempt that did not post is spent and the
/// count moves on, because the gate replays a recorded refusal or failure rather
/// than judging again and answers only the actor who made it. Derived with the
/// same SHA-256 truncation the other deterministic identities use.
pub fn execution_id(tenant_id: &str, suggestion_id: Uuid, attempt: i32) -> Uuid {
    let hash = digest::sha256(
        format!("ledgermind/copilot/suggestion-accept/v2\0{tenant_id}:{suggestion_id}:{attempt}")
            .as_bytes(),
    );
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&hash[..16]);
    Uuid::from_bytes(bytes)
}

fn statement(sql: &str, values: Vec<sea_orm::Value>) -> Statement {
    Statement::from_sql_and_values(DbBackend::Postgres, sql, values)
}

/// `agent.suggestion.reject` — record that a person passed on a pending
/// suggestion: `PENDING` to `REJECTED`, once.
///
/// Refused `FORBIDDEN person_required` for a service principal and
/// `FORBIDDEN scope:copilot:write` without the scope, both before anything is
/// read. A suggestion that is already rejected answers success with
/// `already: true` (replay-safe under a new key); one that was accepted is
/// refused `VERSION_CONFLICT suggestion_not_pending`; an unknown one is not
/// found.
pub async fn reject(
    registry: &crate::db::DbRegistry,
    ctx: &ResolvedExecutionContext,
    key: &str,
    suggestion_id: Uuid,
) -> Result<Execution, CommandError> {
    require_user_principal(ctx)?;
    let envelope = CommandEnvelope {
        command_type: OP_REJECT.into(),
        contract_version: 1,
        idempotency_key: key.to_string(),
        entity_id: ctx.entity_id(),
        book_id: ctx.book_id(),
        target: None,
        payload: json!({"suggestion_id": suggestion_id.to_string()}),
        source_refs: vec![SourceRef {
            kind: "ai_suggestion".into(),
            id: suggestion_id.to_string(),
            version: None,
        }],
        correlation_id: ctx.correlation_id().map(str::to_string),
        causation_id: ctx.causation_id().map(str::to_string),
        approval_id: None,
        policy_revision: None,
        claim_id: None,
        posting: None,
    };
    uow::execute(registry, ctx, envelope, move |tx, inv| {
        Box::pin(async move {
            if !inv.context.has_scope(DECIDE_SCOPE) {
                return Err(CommandError::forbidden(format!("scope:{DECIDE_SCOPE}")));
            }
            let moved = tx
                .execute(statement(
                    "UPDATE ai_suggestions SET status = 'REJECTED' \
                     WHERE id = $1::uuid AND status = 'PENDING'",
                    vec![suggestion_id.to_string().into()],
                ))
                .await?
                .rows_affected()
                == 1;
            let already = if moved {
                false
            } else {
                let row = tx
                    .query_one(statement(
                        "SELECT status FROM ai_suggestions WHERE id = $1::uuid",
                        vec![suggestion_id.to_string().into()],
                    ))
                    .await?
                    .ok_or_else(|| CommandError::not_found("ai_suggestion", suggestion_id))?;
                let status: String = row.try_get("", "status")?;
                if status != "REJECTED" {
                    return Err(CommandError::new(
                        crate::finance::context::error::VERSION_CONFLICT,
                        "suggestion_not_pending",
                        "re-read the suggestion; someone already decided it",
                    ));
                }
                true
            };
            Ok(uow::succeeded(
                json!({
                    "suggestion_id": suggestion_id.to_string(),
                    "status": "REJECTED",
                    "already": already,
                }),
                vec![BusinessId {
                    kind: "ai_suggestion".into(),
                    id: suggestion_id.to_string(),
                }],
                vec![],
            ))
        })
    })
    .await
}

#[cfg(test)]
mod tests;
