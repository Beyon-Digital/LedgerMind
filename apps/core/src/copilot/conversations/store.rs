//! Tenant-scoped persistence for the durable run tables (Task 7A).
//!
//! Same posture as [`crate::copilot::store`]: every access resolves the
//! acting tenant through [`db::routing`] inside a transaction, the acting
//! identity comes only from `ctx`, and nothing client-supplied is trusted.
//!
//! * **Owner ACL in SQL** — every read/write joins to
//!   `ai_conversations.owner_user_id = ctx.user_id`; a foreign conversation
//!   is indistinguishable from absent (Requirement: isolation + BOLA).
//! * **Sequence allocation** — `append_run_event` bumps `ai_runs.last_sequence`
//!   `RETURNING` inside the same statement/transaction as the insert, so
//!   `(run_id, sequence)` is gap-free under a single writer and the PK is the
//!   safety net if two writers ever race.
//! * **Exactly-once approval** — `resolve_proposal` CASes `status='pending'`;
//!   a concurrent/lost resolve returns `Ok(None)` (stale) rather than
//!   double-executing.
//! * **Terminal monotonicity** — `transition_run` and `cancel_run` only match
//!   rows in a non-terminal state; a finished run can never reopen.

use chrono::{DateTime, Utc};
use sea_orm::{DbBackend, Statement};
use serde::Serialize;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::auth::TenantContext;
use crate::copilot::conversations::dispatch::{self, Dispatch};
use crate::copilot::conversations::feedback::{Feedback, FeedbackRating};
use crate::copilot::conversations::types::*;
use crate::copilot::errors::CopilotStoreError;
use crate::db::{self, DbRegistry};

pub type Result<T> = std::result::Result<T, CopilotStoreError>;

fn db_err(e: sea_orm::DbErr) -> CopilotStoreError {
    CopilotStoreError::Persistence(db::routing::db_err(e))
}

fn storage_err(msg: impl Into<String>) -> CopilotStoreError {
    CopilotStoreError::Persistence(crate::errors::PersistenceError::Storage(msg.into()))
}

fn not_found(what: impl Into<String>) -> CopilotStoreError {
    CopilotStoreError::NotFound(what.into())
}

/// Resolve + scope one tenant connection and run `f` inside it.
async fn scoped<T, F>(registry: &DbRegistry, ctx: &TenantContext, f: F) -> Result<T>
where
    T: 'static,
    F: for<'c> FnOnce(
        &'c sea_orm::DatabaseTransaction,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<T>> + Send + 'c>,
    >,
{
    let target = db::routing::resolve_target(registry, ctx).await?;
    db::with_tenant_connection::<T, CopilotStoreError, _>(registry, target, f).await
}

fn owner_uuid(ctx: &TenantContext) -> Result<Uuid> {
    Uuid::parse_str(&ctx.user_id).map_err(|e| storage_err(format!("user_id not a uuid: {e}")))
}

fn opt_ts(v: Option<String>) -> Result<Option<DateTime<Utc>>> {
    v.map(|s| {
        DateTime::parse_from_rfc3339(&s)
            .map(|d| d.with_timezone(&Utc))
            .map_err(|e| storage_err(format!("timestamp decode: {e}")))
    })
    .transpose()
}

fn ts(row: &sea_orm::QueryResult, key: &str) -> Result<DateTime<Utc>> {
    row.try_get::<DateTime<Utc>>("", key)
        .or_else(|_| {
            row.try_get::<String>("", key).and_then(|s| {
                DateTime::parse_from_rfc3339(&s)
                    .map(|d| d.with_timezone(&Utc))
                    .map_err(|e| sea_orm::DbErr::Custom(format!("ts: {e}")))
            })
        })
        .map_err(db_err)
}

fn opt_ts_col(row: &sea_orm::QueryResult, key: &str) -> Result<Option<DateTime<Utc>>> {
    match row.try_get::<Option<DateTime<Utc>>>("", key) {
        Ok(v) => Ok(v),
        Err(_) => opt_ts(
            row.try_get::<Option<String>>("", key)
                .map_err(db_err)?
                .filter(|s| !s.is_empty()),
        ),
    }
}

fn json(row: &sea_orm::QueryResult, key: &str) -> Result<Value> {
    row.try_get::<Value>("", key)
        .or_else(|_| {
            row.try_get::<String>("", key).and_then(|s| {
                serde_json::from_str(&s).map_err(|e| sea_orm::DbErr::Custom(e.to_string()))
            })
        })
        .map_err(db_err)
}

fn opt_json(row: &sea_orm::QueryResult, key: &str) -> Result<Option<Value>> {
    match row.try_get::<Option<Value>>("", key) {
        Ok(v) => Ok(v),
        Err(_) => Ok(row
            .try_get::<Option<String>>("", key)
            .map_err(db_err)?
            .and_then(|s| serde_json::from_str(&s).ok())),
    }
}

fn conversation_from(row: &sea_orm::QueryResult) -> Result<Conversation> {
    Ok(Conversation {
        id: Uuid::parse_str(&row.try_get::<String>("", "id").map_err(db_err)?)
            .map_err(|e| storage_err(e.to_string()))?,
        owner_user_id: Uuid::parse_str(
            &row.try_get::<String>("", "owner_user_id").map_err(db_err)?,
        )
        .map_err(|e| storage_err(e.to_string()))?,
        title: row.try_get::<Option<String>>("", "title").map_err(db_err)?,
        status: row.try_get::<String>("", "status").map_err(db_err)?,
        summary: row
            .try_get::<Option<String>>("", "summary")
            .map_err(db_err)?,
        summary_through_message_id: row
            .try_get::<Option<String>>("", "summary_through_message_id")
            .map_err(db_err)?
            .and_then(|s| Uuid::parse_str(&s).ok()),
        archived_at: opt_ts_col(row, "archived_at")?,
        created_at: ts(row, "created_at")?,
        updated_at: ts(row, "updated_at")?,
    })
}

fn message_from(row: &sea_orm::QueryResult) -> Result<Message> {
    Ok(Message {
        id: Uuid::parse_str(&row.try_get::<String>("", "id").map_err(db_err)?)
            .map_err(|e| storage_err(e.to_string()))?,
        conversation_id: Uuid::parse_str(
            &row.try_get::<String>("", "conversation_id")
                .map_err(db_err)?,
        )
        .map_err(|e| storage_err(e.to_string()))?,
        run_id: row
            .try_get::<Option<String>>("", "run_id")
            .map_err(db_err)?
            .and_then(|s| Uuid::parse_str(&s).ok()),
        role: row.try_get::<String>("", "role").map_err(db_err)?,
        content: json(row, "content")?,
        context_refs: json(row, "context_refs")?,
        attachment_ids: json(row, "attachment_ids")?,
        model_id: row
            .try_get::<Option<String>>("", "model_id")
            .map_err(db_err)?,
        created_at: ts(row, "created_at")?,
    })
}

fn tenant_uuid(ctx: &TenantContext) -> Result<Uuid> {
    Uuid::parse_str(&ctx.tenant_id).map_err(|e| storage_err(format!("tenant_id not a uuid: {e}")))
}

fn opt_uuid_col(row: &sea_orm::QueryResult, key: &str) -> Result<Option<Uuid>> {
    row.try_get::<Option<String>>("", key)
        .map_err(db_err)?
        .map(|s| Uuid::parse_str(&s).map_err(|e| storage_err(e.to_string())))
        .transpose()
}

fn run_from(row: &sea_orm::QueryResult) -> Result<Run> {
    let status_raw: String = row.try_get("", "status").map_err(db_err)?;
    let mode_raw: String = row.try_get("", "mode").map_err(db_err)?;
    let origin_raw: String = row.try_get("", "origin").map_err(db_err)?;
    let trigger_kind = row
        .try_get::<Option<String>>("", "trigger_kind")
        .map_err(db_err)?
        .map(|raw| {
            TriggerKind::parse(&raw)
                .ok_or_else(|| storage_err(format!("unknown trigger kind {raw}")))
        })
        .transpose()?;
    Ok(Run {
        id: Uuid::parse_str(&row.try_get::<String>("", "id").map_err(db_err)?)
            .map_err(|e| storage_err(e.to_string()))?,
        conversation_id: Uuid::parse_str(
            &row.try_get::<String>("", "conversation_id")
                .map_err(db_err)?,
        )
        .map_err(|e| storage_err(e.to_string()))?,
        status: RunStatus::parse(&status_raw)
            .ok_or_else(|| storage_err(format!("unknown run status {status_raw}")))?,
        mode: RunMode::parse(&mode_raw)
            .ok_or_else(|| storage_err(format!("unknown run mode {mode_raw}")))?,
        provider_id: row
            .try_get::<Option<String>>("", "provider_id")
            .map_err(db_err)?,
        model_id: row
            .try_get::<Option<String>>("", "model_id")
            .map_err(db_err)?,
        last_sequence: row
            .try_get::<i64>("", "last_sequence")
            .or_else(|_| row.try_get::<i32>("", "last_sequence").map(i64::from))
            .map_err(db_err)?,
        step_budget: row.try_get::<i32>("", "step_budget").map_err(db_err)?,
        tool_call_budget: row.try_get::<i32>("", "tool_call_budget").map_err(db_err)?,
        tokens_used: row
            .try_get::<i64>("", "tokens_used")
            .or_else(|_| row.try_get::<i32>("", "tokens_used").map(i64::from))
            .map_err(db_err)?,
        steps_used: row.try_get::<i32>("", "steps_used").map_err(db_err)?,
        token_budget: row
            .try_get::<Option<i64>>("", "token_budget")
            .or_else(|_| {
                Ok(row
                    .try_get::<Option<i32>>("", "token_budget")?
                    .map(i64::from))
            })
            .map_err(db_err)?,
        deadline: opt_ts_col(row, "deadline")?,
        error: opt_json(row, "error")?,
        idempotency_key: row
            .try_get::<Option<String>>("", "idempotency_key")
            .map_err(db_err)?,
        proposed_by_user_id: Uuid::parse_str(
            &row.try_get::<String>("", "proposed_by_user_id")
                .map_err(db_err)?,
        )
        .map_err(|e| storage_err(e.to_string()))?,
        origin: RunOrigin::parse(&origin_raw)
            .ok_or_else(|| storage_err(format!("unknown run origin {origin_raw}")))?,
        automation_id: opt_uuid_col(row, "automation_id")?,
        trigger_kind,
        trigger_entity_id: opt_uuid_col(row, "trigger_entity_id")?,
        trigger_subject: opt_json(row, "trigger_subject")?,
        profile: row
            .try_get::<Option<String>>("", "profile")
            .map_err(db_err)?,
        device_id: opt_uuid_col(row, "device_id")?,
        device_schedule_id: opt_uuid_col(row, "device_schedule_id")?,
        effective_provider_id: row
            .try_get::<Option<String>>("", "effective_provider_id")
            .map_err(db_err)?,
        effective_model_id: row
            .try_get::<Option<String>>("", "effective_model_id")
            .map_err(db_err)?,
        prompt_tokens: row.try_get::<i64>("", "prompt_tokens").map_err(db_err)?,
        completion_tokens: row
            .try_get::<i64>("", "completion_tokens")
            .map_err(db_err)?,
        cancellation_requested_at: opt_ts_col(row, "cancellation_requested_at")?,
        user_message_id: opt_uuid_col(row, "user_message_id")?,
        retry_of_run_id: opt_uuid_col(row, "retry_of_run_id")?,
        credits_charged: None,
        started_at: ts(row, "started_at")?,
        finished_at: opt_ts_col(row, "finished_at")?,
        updated_at: ts(row, "updated_at")?,
    })
}

fn event_from(row: &sea_orm::QueryResult) -> Result<RunEvent> {
    Ok(RunEvent {
        run_id: Uuid::parse_str(&row.try_get::<String>("", "run_id").map_err(db_err)?)
            .map_err(|e| storage_err(e.to_string()))?,
        sequence: row
            .try_get::<i64>("", "sequence")
            .or_else(|_| row.try_get::<i32>("", "sequence").map(i64::from))
            .map_err(db_err)?,
        event_type: row.try_get::<String>("", "event_type").map_err(db_err)?,
        data: json(row, "data")?,
        created_at: ts(row, "created_at")?,
    })
}

fn tool_call_from(row: &sea_orm::QueryResult) -> Result<ToolCallRow> {
    Ok(ToolCallRow {
        id: Uuid::parse_str(&row.try_get::<String>("", "id").map_err(db_err)?)
            .map_err(|e| storage_err(e.to_string()))?,
        run_id: Uuid::parse_str(&row.try_get::<String>("", "run_id").map_err(db_err)?)
            .map_err(|e| storage_err(e.to_string()))?,
        name: row.try_get::<String>("", "name").map_err(db_err)?,
        provider_call_id: row
            .try_get::<Option<String>>("", "provider_call_id")
            .map_err(db_err)?,
        arguments: json(row, "arguments")?,
        status: row.try_get::<String>("", "status").map_err(db_err)?,
        result: opt_json(row, "result")?,
        audit_id: row
            .try_get::<Option<String>>("", "audit_id")
            .map_err(db_err)?
            .and_then(|s| Uuid::parse_str(&s).ok()),
        error_code: row
            .try_get::<Option<String>>("", "error_code")
            .map_err(db_err)?,
        started_at: ts(row, "started_at")?,
        finished_at: opt_ts_col(row, "finished_at")?,
    })
}

fn proposal_from(row: &sea_orm::QueryResult) -> Result<WriteProposal> {
    let status_raw: String = row.try_get("", "status").map_err(db_err)?;
    Ok(WriteProposal {
        id: Uuid::parse_str(&row.try_get::<String>("", "id").map_err(db_err)?)
            .map_err(|e| storage_err(e.to_string()))?,
        run_id: Uuid::parse_str(&row.try_get::<String>("", "run_id").map_err(db_err)?)
            .map_err(|e| storage_err(e.to_string()))?,
        tool_call_id: Uuid::parse_str(&row.try_get::<String>("", "tool_call_id").map_err(db_err)?)
            .map_err(|e| storage_err(e.to_string()))?,
        tool: row.try_get::<String>("", "tool").map_err(db_err)?,
        payload: json(row, "payload")?,
        target: opt_json(row, "target")?,
        status: ProposalStatus::parse(&status_raw)
            .ok_or_else(|| storage_err(format!("unknown proposal status {status_raw}")))?,
        proposed_by_user_id: Uuid::parse_str(
            &row.try_get::<String>("", "proposed_by_user_id")
                .map_err(db_err)?,
        )
        .map_err(|e| storage_err(e.to_string()))?,
        resolved_by_user_id: row
            .try_get::<Option<String>>("", "resolved_by_user_id")
            .map_err(db_err)?
            .and_then(|s| Uuid::parse_str(&s).ok()),
        resolved_at: opt_ts_col(row, "resolved_at")?,
        expires_at: opt_ts_col(row, "expires_at")?,
        execution_audit_id: row
            .try_get::<Option<String>>("", "execution_audit_id")
            .map_err(db_err)?
            .and_then(|s| Uuid::parse_str(&s).ok()),
        execution_id: row
            .try_get::<Option<String>>("", "execution_id")
            .map_err(db_err)?
            .and_then(|s| Uuid::parse_str(&s).ok()),
        created_at: ts(row, "created_at")?,
        updated_at: ts(row, "updated_at")?,
    })
}

fn execution_from(row: &sea_orm::QueryResult) -> Result<Execution> {
    Ok(Execution {
        id: Uuid::parse_str(&row.try_get::<String>("", "id").map_err(db_err)?)
            .map_err(|e| storage_err(e.to_string()))?,
        proposal_id: Uuid::parse_str(&row.try_get::<String>("", "proposal_id").map_err(db_err)?)
            .map_err(|e| storage_err(e.to_string()))?,
        run_id: Uuid::parse_str(&row.try_get::<String>("", "run_id").map_err(db_err)?)
            .map_err(|e| storage_err(e.to_string()))?,
        tool_call_id: Uuid::parse_str(&row.try_get::<String>("", "tool_call_id").map_err(db_err)?)
            .map_err(|e| storage_err(e.to_string()))?,
        tool: row.try_get::<String>("", "tool").map_err(db_err)?,
        effect_kind: row.try_get::<String>("", "effect_kind").map_err(db_err)?,
        state: row.try_get::<String>("", "state").map_err(db_err)?,
        idempotency_key: row
            .try_get::<String>("", "idempotency_key")
            .map_err(db_err)?,
        attempt_count: row.try_get::<i32>("", "attempt_count").map_err(db_err)?,
        started_at: ts(row, "started_at")?,
        completed_at: opt_ts_col(row, "completed_at")?,
        result: opt_json(row, "result")?,
        audit_id: row
            .try_get::<Option<String>>("", "audit_id")
            .map_err(db_err)?
            .and_then(|s| Uuid::parse_str(&s).ok()),
        provider_reference: row
            .try_get::<Option<String>>("", "provider_reference")
            .map_err(db_err)?,
        error: opt_json(row, "error")?,
        recovery_disposition: row
            .try_get::<Option<String>>("", "recovery_disposition")
            .map_err(db_err)?,
        created_at: ts(row, "created_at")?,
        updated_at: ts(row, "updated_at")?,
    })
}

const CONVERSATION_COLS: &str =
    "id::text AS id, owner_user_id::text AS owner_user_id, title, status, summary, \
     summary_through_message_id::text AS summary_through_message_id, \
     archived_at, created_at, updated_at";
const MESSAGE_COLS: &str =
    "id::text AS id, conversation_id::text AS conversation_id, run_id::text AS run_id, \
     role, content, context_refs, attachment_ids, model_id, created_at";
const RUN_COLS: &str = "id::text AS id, conversation_id::text AS conversation_id, status, mode, \
     provider_id, model_id, last_sequence::bigint AS last_sequence, step_budget, \
     tool_call_budget, token_budget::bigint AS token_budget, tokens_used::bigint AS tokens_used, \
     steps_used, deadline, error, \
     idempotency_key, proposed_by_user_id::text AS proposed_by_user_id, profile, \
     origin, automation_id::text AS automation_id, trigger_kind, \
     trigger_entity_id::text AS trigger_entity_id, trigger_subject, \
     effective_provider_id, effective_model_id, \
     prompt_tokens::bigint AS prompt_tokens, completion_tokens::bigint AS completion_tokens, \
     cancellation_requested_at, user_message_id::text AS user_message_id, \
     retry_of_run_id::text AS retry_of_run_id, device_id::text AS device_id, \
     device_schedule_id::text AS device_schedule_id, started_at, finished_at, updated_at";
const EVENT_COLS: &str =
    "run_id::text AS run_id, sequence::bigint AS sequence, event_type, data, created_at";
const TOOL_CALL_COLS: &str =
    "id::text AS id, run_id::text AS run_id, name, provider_call_id, arguments, status, result, \
     audit_id::text AS audit_id, error_code, started_at, finished_at";
const PROPOSAL_COLS: &str =
    "id::text AS id, run_id::text AS run_id, tool_call_id::text AS tool_call_id, \
     tool, payload, target, status, proposed_by_user_id::text AS proposed_by_user_id, \
     resolved_by_user_id::text AS resolved_by_user_id, resolved_at, expires_at, \
     execution_audit_id::text AS execution_audit_id, \
     execution_id::text AS execution_id, created_at, updated_at";

// Qualified variants for JOINed selects — `id`/`status`/`created_at`/`updated_at`
// collide with the conversations/runs tables they join against.
const MESSAGE_COLS_M: &str =
    "m.id::text AS id, m.conversation_id::text AS conversation_id, m.run_id::text AS run_id, \
     m.role, m.content, m.context_refs, m.attachment_ids, m.model_id, m.created_at";
const RUN_COLS_R: &str = "r.id::text AS id, r.conversation_id::text AS conversation_id, \
     r.status, r.mode, r.provider_id, r.model_id, \
     r.last_sequence::bigint AS last_sequence, r.step_budget, \
     r.tool_call_budget, r.token_budget::bigint AS token_budget, \
     r.tokens_used::bigint AS tokens_used, r.steps_used, r.deadline, r.error, \
     r.idempotency_key, r.proposed_by_user_id::text AS proposed_by_user_id, r.profile, \
     r.origin, r.automation_id::text AS automation_id, r.trigger_kind, \
     r.trigger_entity_id::text AS trigger_entity_id, r.trigger_subject, \
     r.effective_provider_id, r.effective_model_id, \
     r.prompt_tokens::bigint AS prompt_tokens, \
     r.completion_tokens::bigint AS completion_tokens, \
     r.cancellation_requested_at, r.user_message_id::text AS user_message_id, \
     r.retry_of_run_id::text AS retry_of_run_id, r.device_id::text AS device_id, \
     r.device_schedule_id::text AS device_schedule_id, r.started_at, r.finished_at, r.updated_at";
const EVENT_COLS_E: &str =
    "e.run_id::text AS run_id, e.sequence::bigint AS sequence, e.event_type, e.data, e.created_at";
const PROPOSAL_COLS_P: &str =
    "p.id::text AS id, p.run_id::text AS run_id, p.tool_call_id::text AS tool_call_id, \
     p.tool, p.payload, p.target, p.status, \
     p.proposed_by_user_id::text AS proposed_by_user_id, \
     p.resolved_by_user_id::text AS resolved_by_user_id, p.resolved_at, p.expires_at, \
     p.execution_audit_id::text AS execution_audit_id, \
     p.execution_id::text AS execution_id, p.created_at, p.updated_at";

const EXECUTION_COLS: &str =
    "id::text AS id, proposal_id::text AS proposal_id, run_id::text AS run_id, \
     tool_call_id::text AS tool_call_id, tool, effect_kind, state, idempotency_key, \
     attempt_count, started_at, completed_at, result, audit_id::text AS audit_id, \
     provider_reference, error, recovery_disposition, created_at, updated_at";

// ---------------------------------------------------------------------------
// Conversations
// ---------------------------------------------------------------------------

pub async fn create_conversation(
    registry: &DbRegistry,
    ctx: &TenantContext,
    title: Option<&str>,
) -> Result<Conversation> {
    let owner = owner_uuid(ctx)?;
    let id = Uuid::new_v4();
    let title = title.map(str::to_string);
    scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            let row = crate::db::observe::query_one(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    format!(
                        "INSERT INTO ai_conversations (id, owner_user_id, title) \
                         VALUES ($1::uuid, $2::uuid, $3) RETURNING {CONVERSATION_COLS}"
                    ),
                    [
                        id.to_string().into(),
                        owner.to_string().into(),
                        title.into(),
                    ],
                ),
            )
            .await
            .map_err(db_err)?
            .ok_or_else(|| storage_err("conversation insert returned no row"))?;
            conversation_from(&row)
        })
    })
    .await
}

/// Owner-scoped keyset page: newest `updated_at` first, `(updated_at, id)`
/// cursor descending. `before` carries the last row's key.
pub async fn list_conversations(
    registry: &DbRegistry,
    ctx: &TenantContext,
    limit: i64,
    before: Option<(DateTime<Utc>, Uuid)>,
) -> Result<Vec<Conversation>> {
    let owner = owner_uuid(ctx)?;
    let limit = limit.clamp(1, 200);
    scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            let (sql, values) = match before {
                Some((ts, id)) => (
                    format!(
                        "SELECT {CONVERSATION_COLS} FROM ai_conversations \
                         WHERE owner_user_id = $1::uuid \
                         AND (updated_at, id) < ($2::timestamptz, $3::uuid) \
                         ORDER BY updated_at DESC, id DESC LIMIT $4::int"
                    ),
                    vec![
                        owner.to_string().into(),
                        sval(ts),
                        id.to_string().into(),
                        limit.into(),
                    ],
                ),
                None => (
                    format!(
                        "SELECT {CONVERSATION_COLS} FROM ai_conversations \
                         WHERE owner_user_id = $1::uuid \
                         ORDER BY updated_at DESC, id DESC LIMIT $2::int"
                    ),
                    vec![owner.to_string().into(), limit.into()],
                ),
            };
            let rows = crate::db::observe::query_all(
                tx,
                Statement::from_sql_and_values(DbBackend::Postgres, &sql, values),
            )
            .await
            .map_err(db_err)?;
            rows.iter().map(conversation_from).collect()
        })
    })
    .await
}

/// Fetch one conversation scoped to the acting owner — foreign ids are
/// indistinguishable from absent.
pub async fn get_conversation(
    registry: &DbRegistry,
    ctx: &TenantContext,
    id: Uuid,
) -> Result<Conversation> {
    let owner = owner_uuid(ctx)?;
    scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            let row = crate::db::observe::query_one(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    format!(
                        "SELECT {CONVERSATION_COLS} FROM ai_conversations \
                         WHERE id = $1::uuid AND owner_user_id = $2::uuid"
                    ),
                    [id.to_string().into(), owner.to_string().into()],
                ),
            )
            .await
            .map_err(db_err)?;
            row.map(|r| conversation_from(&r))
                .transpose()?
                .ok_or_else(|| not_found(format!("conversation {id}")))
        })
    })
    .await
}

// ---------------------------------------------------------------------------
// Messages
// ---------------------------------------------------------------------------

/// Fields for [`append_message`] — bundled so the signature stays honest.
#[derive(Debug)]
pub struct NewMessage {
    pub run_id: Option<Uuid>,
    pub role: &'static str,
    pub content: Value,
    pub context_refs: Value,
    pub attachment_ids: Value,
    pub model_id: Option<String>,
}

/// Append a message to a conversation the acting user owns.
pub async fn append_message(
    registry: &DbRegistry,
    ctx: &TenantContext,
    conversation_id: Uuid,
    new: NewMessage,
) -> Result<Message> {
    let owner = owner_uuid(ctx)?;
    let id = Uuid::new_v4();
    let NewMessage {
        run_id,
        role,
        content,
        context_refs,
        attachment_ids,
        model_id,
    } = new;
    let role = role.to_string();
    scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            // The INSERT's WHERE clause is the ACL: non-owner ⇒ not found.
            let row = crate::db::observe::query_one(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    format!(
                        "INSERT INTO ai_messages \
                         (id, conversation_id, run_id, role, content, context_refs, \
                          attachment_ids, model_id, created_at) \
                         SELECT $1::uuid, c.id, $2::uuid, $3, $4::jsonb, $5::jsonb, \
                                $6::jsonb, $7, clock_timestamp() \
                         FROM ai_conversations c \
                         WHERE c.id = $8::uuid AND c.owner_user_id = $9::uuid \
                         RETURNING {MESSAGE_COLS}"
                    ),
                    [
                        id.to_string().into(),
                        run_id.map(|u| u.to_string()).into(),
                        role.into(),
                        sjson(content),
                        sjson(context_refs),
                        sjson(attachment_ids),
                        model_id.into(),
                        conversation_id.to_string().into(),
                        owner.to_string().into(),
                    ],
                ),
            )
            .await
            .map_err(db_err)?
            .ok_or_else(|| not_found(format!("conversation {conversation_id}")))?;
            let message = message_from(&row)?;
            // Touch the conversation so list ordering reflects activity.
            crate::db::observe::execute(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    "UPDATE ai_conversations SET updated_at = NOW() WHERE id = $1::uuid",
                    [conversation_id.to_string().into()],
                ),
            )
            .await
            .map_err(db_err)?;
            Ok(message)
        })
    })
    .await
}

/// Atomically append the assistant answer AND transition the run to
/// `completed` in one transaction. The run UPDATE is guarded on a live
/// status: a cancel that committed during inference makes the CAS return
/// no row, so `Ok(None)` — and with it NEITHER the message nor any
/// terminal event — lands for a cancelled run.
pub async fn append_assistant_and_complete(
    registry: &DbRegistry,
    ctx: &TenantContext,
    run_id: Uuid,
    conversation_id: Uuid,
    new: NewMessage,
) -> Result<Option<Message>> {
    let owner = owner_uuid(ctx)?;
    let id = Uuid::new_v4();
    let from_states: Vec<String> = RunStatus::live()
        .iter()
        .map(|s| s.as_str().to_string())
        .collect();
    let NewMessage {
        run_id: msg_run_id,
        role,
        content,
        context_refs,
        attachment_ids,
        model_id,
    } = new;
    let role = role.to_string();
    scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            let run_row = crate::db::observe::query_one(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    "UPDATE ai_runs SET status = 'completed', finished_at = NOW(), \
                         updated_at = NOW() \
                     WHERE id = $1::uuid AND status = ANY($2::varchar[]) \
                     AND conversation_id IN (SELECT id FROM ai_conversations \
                         WHERE owner_user_id = $3::uuid) \
                     RETURNING id",
                    [
                        run_id.to_string().into(),
                        from_states.into(),
                        owner.to_string().into(),
                    ],
                ),
            )
            .await
            .map_err(db_err)?;
            if run_row.is_none() {
                return Ok(None);
            }
            let row = crate::db::observe::query_one(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    format!(
                        "INSERT INTO ai_messages \
                         (id, conversation_id, run_id, role, content, context_refs, \
                          attachment_ids, model_id, created_at) \
                         SELECT $1::uuid, c.id, $2::uuid, $3, $4::jsonb, $5::jsonb, \
                                $6::jsonb, $7, clock_timestamp() \
                         FROM ai_conversations c \
                         WHERE c.id = $8::uuid AND c.owner_user_id = $9::uuid \
                         RETURNING {MESSAGE_COLS}"
                    ),
                    [
                        id.to_string().into(),
                        msg_run_id.map(|u| u.to_string()).into(),
                        role.into(),
                        sjson(content),
                        sjson(context_refs),
                        sjson(attachment_ids),
                        model_id.into(),
                        conversation_id.to_string().into(),
                        owner.to_string().into(),
                    ],
                ),
            )
            .await
            .map_err(db_err)?
            .ok_or_else(|| not_found(format!("conversation {conversation_id}")))?;
            let message = message_from(&row)?;
            crate::db::observe::execute(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    "UPDATE ai_conversations SET updated_at = NOW() WHERE id = $1::uuid",
                    [conversation_id.to_string().into()],
                ),
            )
            .await
            .map_err(db_err)?;
            Ok(Some(message))
        })
    })
    .await
}

/// Newest-first bounded page of a conversation's messages (owner-scoped).
pub async fn list_messages(
    registry: &DbRegistry,
    ctx: &TenantContext,
    conversation_id: Uuid,
    limit: i64,
) -> Result<Vec<Message>> {
    let owner = owner_uuid(ctx)?;
    let limit = limit.clamp(1, 500);
    scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            let rows = crate::db::observe::query_all(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    format!(
                        "SELECT {MESSAGE_COLS_M} FROM ai_messages m \
                         JOIN ai_conversations c ON c.id = m.conversation_id \
                         WHERE m.conversation_id = $1::uuid AND c.owner_user_id = $2::uuid \
                         ORDER BY m.created_at DESC, m.id DESC LIMIT $3::int"
                    ),
                    [
                        conversation_id.to_string().into(),
                        owner.to_string().into(),
                        limit.into(),
                    ],
                ),
            )
            .await
            .map_err(db_err)?;
            rows.iter().map(message_from).collect()
        })
    })
    .await
}

/// Messages already folded into `ai_conversations.summary` is tracked by the
/// durable watermark `summary_through_message_id`: this returns the OLDEST
/// unsummarized rows sitting outside the newest `keep` (the verbatim tail),
/// so a rolling summary never refolds the same window and never drops middle
/// history once the backlog exceeds one page.
///
/// Boundary math: `OFFSET keep` on the newest-first order is the first row
/// OUTSIDE the tail; `<=` includes it (a `<` would strand it between the
/// tail and the window).
pub async fn list_unsummarized_window(
    registry: &DbRegistry,
    ctx: &TenantContext,
    conversation_id: Uuid,
    keep: i64,
    limit: i64,
) -> Result<Vec<Message>> {
    let owner = owner_uuid(ctx)?;
    let keep = keep.clamp(0, 500);
    let limit = limit.clamp(1, 2000);
    scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            let rows = crate::db::observe::query_all(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    format!(
                        "SELECT {MESSAGE_COLS_M} FROM ai_messages m \
                         JOIN ai_conversations c ON c.id = m.conversation_id \
                         WHERE m.conversation_id = $1::uuid AND c.owner_user_id = $2::uuid \
                         AND (c.summary_through_message_id IS NULL OR (m.created_at, m.id) > (\
                             SELECT w.created_at, w.id FROM ai_messages w \
                             WHERE w.id = c.summary_through_message_id)) \
                         AND (m.created_at, m.id) <= (\
                             SELECT m2.created_at, m2.id FROM ai_messages m2 \
                             WHERE m2.conversation_id = $1::uuid \
                             ORDER BY m2.created_at DESC, m2.id DESC \
                             OFFSET $3::int LIMIT 1) \
                         ORDER BY m.created_at ASC, m.id ASC LIMIT $4::int"
                    ),
                    [
                        conversation_id.to_string().into(),
                        owner.to_string().into(),
                        keep.into(),
                        limit.into(),
                    ],
                ),
            )
            .await
            .map_err(db_err)?;
            rows.iter().map(message_from).collect()
        })
    })
    .await
}

/// Atomically store a refreshed summary AND advance its watermark — but
/// only when the row still matches what the fold observed. A concurrent
/// refresh that committed a newer fold (different watermark/summary) makes
/// this CAS fail, so the stale writer retries against the latest state
/// instead of silently dropping folded history.
pub async fn fold_summary_cas(
    registry: &DbRegistry,
    ctx: &TenantContext,
    conversation_id: Uuid,
    expected_summary: Option<String>,
    expected_watermark: Option<Uuid>,
    summary: String,
    new_watermark: Uuid,
) -> Result<bool> {
    let owner = owner_uuid(ctx)?;
    scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            let n = crate::db::observe::execute(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    "UPDATE ai_conversations SET summary = $1, \
                         summary_through_message_id = $2::uuid, updated_at = NOW() \
                     WHERE id = $3::uuid AND owner_user_id = $4::uuid \
                     AND summary IS NOT DISTINCT FROM $5 \
                     AND summary_through_message_id IS NOT DISTINCT FROM $6::uuid",
                    [
                        summary.into(),
                        new_watermark.to_string().into(),
                        conversation_id.to_string().into(),
                        owner.to_string().into(),
                        expected_summary.into(),
                        expected_watermark.map(|u| u.to_string()).into(),
                    ],
                ),
            )
            .await
            .map_err(db_err)?;
            Ok(n.rows_affected() > 0)
        })
    })
    .await
}

/// One message of a conversation the acting user owns, by id.
pub async fn get_message(
    registry: &DbRegistry,
    ctx: &TenantContext,
    message_id: Uuid,
) -> Result<Message> {
    let owner = owner_uuid(ctx)?;
    scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            let row = crate::db::observe::query_one(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    format!(
                        "SELECT {MESSAGE_COLS_M} FROM ai_messages m \
                         JOIN ai_conversations c ON c.id = m.conversation_id \
                         WHERE m.id = $1::uuid AND c.owner_user_id = $2::uuid"
                    ),
                    [message_id.to_string().into(), owner.to_string().into()],
                ),
            )
            .await
            .map_err(db_err)?;
            row.map(|r| message_from(&r))
                .transpose()?
                .ok_or_else(|| not_found(format!("message {message_id}")))
        })
    })
    .await
}

// ---------------------------------------------------------------------------
// Message feedback
// ---------------------------------------------------------------------------

/// Which messages a person may rate: an assistant ANSWER (not a tool-call turn)
/// of a conversation they own. `m` is `ai_messages`, `c` is `ai_conversations`,
/// and `$2` is the acting user.
const RATEABLE_MESSAGE: &str = "m.role = 'assistant' \
     AND COALESCE(m.content->>'type', '') <> 'tool_call' \
     AND c.owner_user_id = $2::uuid";

fn feedback_from(row: &sea_orm::QueryResult) -> Result<Feedback> {
    let rating = row.try_get::<i32>("", "rating").map_err(db_err)?;
    Ok(Feedback {
        message_id: Uuid::parse_str(&row.try_get::<String>("", "message_id").map_err(db_err)?)
            .map_err(|e| storage_err(e.to_string()))?,
        rating: FeedbackRating::from_db(rating)
            .ok_or_else(|| storage_err(format!("unknown feedback rating {rating}")))?,
        comment: row
            .try_get::<Option<String>>("", "comment")
            .map_err(db_err)?,
    })
}

/// Record the acting user's rating of an assistant answer, replacing any earlier
/// one. A message that is not a rateable answer of one of their conversations is
/// indistinguishable from an absent one.
pub async fn put_feedback(
    registry: &DbRegistry,
    ctx: &TenantContext,
    message_id: Uuid,
    rating: FeedbackRating,
    comment: Option<String>,
) -> Result<Feedback> {
    let user = owner_uuid(ctx)?;
    scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            let row = crate::db::observe::query_one(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    format!(
                        "INSERT INTO ai_message_feedback (message_id, user_id, rating, comment) \
                         SELECT m.id, $2::uuid, $3::smallint, $4 \
                         FROM ai_messages m \
                         JOIN ai_conversations c ON c.id = m.conversation_id \
                         WHERE m.id = $1::uuid AND {RATEABLE_MESSAGE} \
                         ON CONFLICT (message_id, user_id) DO UPDATE \
                             SET rating = EXCLUDED.rating, comment = EXCLUDED.comment, \
                                 updated_at = NOW() \
                         RETURNING message_id::text AS message_id, \
                                   rating::int AS rating, comment"
                    ),
                    [
                        message_id.to_string().into(),
                        user.to_string().into(),
                        rating.to_db().into(),
                        comment.into(),
                    ],
                ),
            )
            .await
            .map_err(db_err)?
            .ok_or_else(|| not_found(format!("message {message_id}")))?;
            feedback_from(&row)
        })
    })
    .await
}

/// Remove the acting user's rating of an answer (no rating is not an error).
pub async fn delete_feedback(
    registry: &DbRegistry,
    ctx: &TenantContext,
    message_id: Uuid,
) -> Result<()> {
    let user = owner_uuid(ctx)?;
    scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            let visible = crate::db::observe::query_one(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    format!(
                        "SELECT m.id::text AS id FROM ai_messages m \
                         JOIN ai_conversations c ON c.id = m.conversation_id \
                         WHERE m.id = $1::uuid AND {RATEABLE_MESSAGE}"
                    ),
                    [message_id.to_string().into(), user.to_string().into()],
                ),
            )
            .await
            .map_err(db_err)?;
            if visible.is_none() {
                return Err(not_found(format!("message {message_id}")));
            }
            crate::db::observe::execute(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    "DELETE FROM ai_message_feedback \
                     WHERE message_id = $1::uuid AND user_id = $2::uuid",
                    [message_id.to_string().into(), user.to_string().into()],
                ),
            )
            .await
            .map_err(db_err)?;
            Ok(())
        })
    })
    .await
}

/// The acting user's own ratings of one conversation's messages (never anyone
/// else's), oldest first.
pub async fn list_feedback_for_conversation(
    registry: &DbRegistry,
    ctx: &TenantContext,
    conversation_id: Uuid,
) -> Result<Vec<Feedback>> {
    let user = owner_uuid(ctx)?;
    scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            let rows = crate::db::observe::query_all(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    "SELECT f.message_id::text AS message_id, f.rating::int AS rating, \
                            f.comment \
                     FROM ai_message_feedback f \
                     JOIN ai_messages m ON m.id = f.message_id \
                     JOIN ai_conversations c ON c.id = m.conversation_id \
                     WHERE m.conversation_id = $1::uuid AND c.owner_user_id = $2::uuid \
                       AND f.user_id = $2::uuid \
                     ORDER BY f.updated_at, f.message_id",
                    [conversation_id.to_string().into(), user.to_string().into()],
                ),
            )
            .await
            .map_err(db_err)?;
            rows.iter().map(feedback_from).collect()
        })
    })
    .await
}

// ---------------------------------------------------------------------------
// Runs
// ---------------------------------------------------------------------------

pub struct NewRun {
    pub mode: RunMode,
    pub provider_id: Option<String>,
    pub model_id: Option<String>,
    pub step_budget: i32,
    pub tool_call_budget: i32,
    pub token_budget: Option<i64>,
    pub deadline: Option<DateTime<Utc>>,
    pub idempotency_key: Option<String>,
    /// The agent profile the run executes under (validated by the caller).
    pub profile: Option<String>,
}

/// Atomically create a run AND its initiating user message in one
/// transaction. The message is appended only when the run insert wins — an
/// idempotent retry returns the original run with NO duplicate message.
/// Returns `(run, created)`; `created` is false on an idempotency hit.
pub async fn create_run_and_message(
    registry: &DbRegistry,
    ctx: &TenantContext,
    conversation_id: Uuid,
    new_run: NewRun,
    message: NewMessage,
) -> Result<(Run, bool)> {
    let owner = owner_uuid(ctx)?;
    let run_id = Uuid::new_v4();
    let message_id = Uuid::new_v4();
    let NewMessage {
        role,
        content,
        context_refs,
        attachment_ids,
        model_id,
        ..
    } = message;
    scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            let row = crate::db::observe::query_one(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    format!(
                        "INSERT INTO ai_runs \
                         (id, conversation_id, status, mode, provider_id, model_id, \
                          step_budget, tool_call_budget, token_budget, deadline, \
                          idempotency_key, proposed_by_user_id, profile) \
                         SELECT $1::uuid, c.id, 'queued', $2, $3, $4, $5, $6, $7, \
                                $8::timestamptz, $9, c.owner_user_id, $12 \
                         FROM ai_conversations c \
                         WHERE c.id = $10::uuid AND c.owner_user_id = $11::uuid \
                         ON CONFLICT (conversation_id, idempotency_key) \
                             WHERE idempotency_key IS NOT NULL \
                         DO NOTHING \
                         RETURNING {RUN_COLS}"
                    ),
                    [
                        run_id.to_string().into(),
                        new_run.mode.as_str().into(),
                        new_run.provider_id.into(),
                        new_run.model_id.into(),
                        new_run.step_budget.into(),
                        new_run.tool_call_budget.into(),
                        new_run.token_budget.into(),
                        new_run
                            .deadline
                            .map(sval)
                            .unwrap_or(sea_orm::Value::String(None)),
                        new_run.idempotency_key.clone().into(),
                        conversation_id.to_string().into(),
                        owner.to_string().into(),
                        new_run.profile.clone().into(),
                    ],
                ),
            )
            .await
            .map_err(db_err)?;
            let mut run = match row {
                Some(row) => (run_from(&row)?, true),
                None => {
                    // Idempotency hit → return the existing run untouched.
                    let row = crate::db::observe::query_one(
                        tx,
                        Statement::from_sql_and_values(
                            DbBackend::Postgres,
                            format!(
                                "SELECT {RUN_COLS} FROM ai_runs \
                                 WHERE conversation_id = $1::uuid AND idempotency_key = $2"
                            ),
                            [
                                conversation_id.to_string().into(),
                                new_run.idempotency_key.clone().unwrap_or_default().into(),
                            ],
                        ),
                    )
                    .await
                    .map_err(db_err)?
                    .ok_or_else(|| not_found(format!("conversation {conversation_id}")))?;
                    (run_from(&row)?, false)
                }
            };
            if run.1 {
                crate::db::observe::query_one(
                    tx,
                    Statement::from_sql_and_values(
                        DbBackend::Postgres,
                        "INSERT INTO ai_messages \
                         (id, conversation_id, run_id, role, content, context_refs, \
                          attachment_ids, model_id, created_at) \
                         VALUES ($1::uuid, $2::uuid, $3::uuid, $4, $5::jsonb, $6::jsonb, \
                                 $7::jsonb, $8, clock_timestamp())",
                        [
                            message_id.to_string().into(),
                            conversation_id.to_string().into(),
                            run.0.id.to_string().into(),
                            role.into(),
                            sjson(content),
                            sjson(context_refs),
                            sjson(attachment_ids),
                            model_id.into(),
                        ],
                    ),
                )
                .await
                .map_err(db_err)?;
                // The run remembers the message it answers (a retry reuses it).
                crate::db::observe::execute(
                    tx,
                    Statement::from_sql_and_values(
                        DbBackend::Postgres,
                        "UPDATE ai_runs SET user_message_id = $1::uuid WHERE id = $2::uuid",
                        [message_id.to_string().into(), run.0.id.to_string().into()],
                    ),
                )
                .await
                .map_err(db_err)?;
                run.0.user_message_id = Some(message_id);
                crate::db::observe::execute(
                    tx,
                    Statement::from_sql_and_values(
                        DbBackend::Postgres,
                        "UPDATE ai_conversations SET updated_at = NOW() WHERE id = $1::uuid",
                        [conversation_id.to_string().into()],
                    ),
                )
                .await
                .map_err(db_err)?;
            }
            Ok(run)
        })
    })
    .await
}

/// Bind a just-created run to the device whose proof started it (and the
/// schedule that did, if one did). Called before the run is first executed;
/// a run is never rebound.
pub async fn bind_run_device(
    registry: &DbRegistry,
    ctx: &TenantContext,
    run_id: Uuid,
    device_id: Uuid,
    schedule_id: Option<Uuid>,
) -> Result<()> {
    let owner = owner_uuid(ctx)?;
    scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            crate::db::observe::execute(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    "UPDATE ai_runs SET device_id = $3::uuid, device_schedule_id = $4::uuid \
                     WHERE id = $1::uuid AND proposed_by_user_id = $2::uuid \
                     AND device_id IS NULL AND status = 'queued' AND origin = 'chat' \
                     AND EXISTS (SELECT 1 FROM ai_devices d WHERE d.id = $3::uuid \
                         AND d.owner_user_id = $2::uuid AND d.revoked_at IS NULL)",
                    [
                        run_id.to_string().into(),
                        owner.to_string().into(),
                        device_id.to_string().into(),
                        schedule_id.map(|s| s.to_string()).into(),
                    ],
                ),
            )
            .await
            .map_err(db_err)?;
            Ok(())
        })
    })
    .await
}

/// One machine tool call to park a run on.
pub struct StageClientCall {
    pub call_id: Uuid,
    /// Already-created ai_tool_calls row (status 'running').
    pub tool_call_id: Uuid,
    pub device_id: Uuid,
    pub tool: String,
    pub arguments: Value,
    pub args_digest: String,
    /// `free` or `ask`.
    pub approval: &'static str,
    pub assistant_message: NewMessage,
    pub expires_at: DateTime<Utc>,
    pub skipped: Vec<SkippedCall>,
}

/// Park a run on a machine tool call, atomically: the CAS
/// `running → client_tool_pending`, the tool-call row, the assistant turn, the
/// Client_Call, the denied rows for the rest of the turn and both events.
/// `Ok(None)` means a cancel won during inference and nothing was staged.
pub async fn park_run_with_client_call(
    registry: &DbRegistry,
    ctx: &TenantContext,
    run_id: Uuid,
    conversation_id: Uuid,
    stage: StageClientCall,
) -> Result<Option<Vec<RunEvent>>> {
    let owner = owner_uuid(ctx)?;
    scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            let skipped_n = stage.skipped.len() as i64;
            let run_row = crate::db::observe::query_one(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    format!(
                        "UPDATE ai_runs SET status = 'client_tool_pending', updated_at = NOW(), \
                             last_sequence = last_sequence + 2 + $3::bigint \
                         WHERE id = $1::uuid AND status = 'running' AND device_id = $4::uuid \
                         AND conversation_id IN (SELECT id FROM ai_conversations \
                             WHERE owner_user_id = $2::uuid) \
                         RETURNING {RUN_COLS}"
                    ),
                    [
                        run_id.to_string().into(),
                        owner.to_string().into(),
                        skipped_n.into(),
                        stage.device_id.to_string().into(),
                    ],
                ),
            )
            .await
            .map_err(db_err)?;
            let Some(run) = run_row.map(|r| run_from(&r)).transpose()? else {
                return Ok(None);
            };
            crate::db::observe::execute(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    "UPDATE ai_tool_calls SET status = 'client_pending' \
                     WHERE id = $1::uuid AND status = 'running'",
                    [stage.tool_call_id.to_string().into()],
                ),
            )
            .await
            .map_err(db_err)?;
            insert_message_tx(tx, conversation_id, &stage.assistant_message).await?;
            crate::db::observe::execute(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    "INSERT INTO ai_client_calls \
                     (id, run_id, tool_call_id, device_id, owner_user_id, tool, arguments, \
                      args_digest, approval, expires_at) \
                     VALUES ($1::uuid, $2::uuid, $3::uuid, $4::uuid, $5::uuid, $6, $7::jsonb, \
                             $8, $9, $10::timestamptz)",
                    [
                        stage.call_id.to_string().into(),
                        run_id.to_string().into(),
                        stage.tool_call_id.to_string().into(),
                        stage.device_id.to_string().into(),
                        owner.to_string().into(),
                        stage.tool.clone().into(),
                        sjson(stage.arguments),
                        stage.args_digest.into(),
                        stage.approval.into(),
                        sval(stage.expires_at),
                    ],
                ),
            )
            .await
            .map_err(db_err)?;
            let mut events = Vec::with_capacity(stage.skipped.len() + 2);
            let mut seq = run.last_sequence - skipped_n - 1;
            events.push(
                insert_event_tx(
                    tx,
                    run_id,
                    seq,
                    event::CLIENT_TOOL_REQUESTED,
                    json!({"call_id": stage.call_id, "tool": stage.tool,
                           "tool_call_id": stage.tool_call_id, "approval": stage.approval}),
                )
                .await?,
            );
            // The model's calls come first and their results after, so the
            // provider sees one turn of calls answered together.
            for skipped_call in &stage.skipped {
                insert_message_tx(tx, conversation_id, &skipped_call.assistant_message).await?;
            }
            for skipped_call in stage.skipped {
                seq += 1;
                events.push(skip_call_tx(tx, run_id, conversation_id, seq, skipped_call).await?);
            }
            events.push(
                insert_event_tx(
                    tx,
                    run_id,
                    run.last_sequence,
                    event::RUN_CLIENT_PENDING,
                    json!({"call_id": stage.call_id, "device_id": stage.device_id}),
                )
                .await?,
            );
            Ok(Some(events))
        })
    })
    .await
}

/// Record one call the model made after the one that parked the run: it is
/// never dispatched, and its result says why, so the history stays balanced.
async fn skip_call_tx(
    tx: &sea_orm::DatabaseTransaction,
    run_id: Uuid,
    conversation_id: Uuid,
    sequence: i64,
    skipped_call: SkippedCall,
) -> Result<RunEvent> {
    crate::db::observe::execute(
        tx,
        Statement::from_sql_and_values(
            DbBackend::Postgres,
            "INSERT INTO ai_tool_calls \
             (id, run_id, name, provider_call_id, arguments, status, result, error_code, \
              finished_at) \
             VALUES ($1::uuid, $2::uuid, $3, $4, $5::jsonb, 'denied', $6::jsonb, \
                     'tool_denied', NOW())",
            [
                skipped_call.tool_call_id.to_string().into(),
                run_id.to_string().into(),
                skipped_call.name.clone().into(),
                skipped_call.provider_call_id.clone().into(),
                sjson(skipped_call.arguments),
                sjson(json!({"error": "skipped_pending_approval"})),
            ],
        ),
    )
    .await
    .map_err(db_err)?;
    insert_message_tx(tx, conversation_id, &skipped_call.denied_result_message).await?;
    insert_event_tx(
        tx,
        run_id,
        sequence,
        event::TOOL_DENIED,
        json!({"tool_call_id": skipped_call.tool_call_id, "name": skipped_call.name,
               "reason": "skipped_pending_approval"}),
    )
    .await
}

/// What [`create_retry_run`] did.
#[derive(Debug)]
pub enum RetryCreate {
    /// A new run was queued.
    Created(Run),
    /// The idempotency key already belongs to a run (a repeated request): that
    /// run, untouched.
    Existing(Run),
    /// The retry is not allowed; the reason is client-safe.
    Refused(&'static str),
}

/// Queue a run that regenerates the answer to an existing user message: no
/// second user message is inserted. The conversation row is locked first, so the
/// checks below and the insert are one decision: two retries of the same answer
/// cannot both pass "latest run", and a repeated request with the same
/// idempotency key returns the first run (checked BEFORE eligibility, because
/// once the retry exists its source is no longer the latest run).
///
/// Refused unless the source run belongs to this conversation, has ended and is
/// the conversation's latest run ([`retry_block_reason`]), and `user_message_id`
/// is a user message of this conversation.
pub async fn create_retry_run(
    registry: &DbRegistry,
    ctx: &TenantContext,
    conversation_id: Uuid,
    source_run_id: Uuid,
    user_message_id: Uuid,
    new_run: NewRun,
) -> Result<RetryCreate> {
    let owner = owner_uuid(ctx)?;
    let run_id = Uuid::new_v4();
    scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            let locked = crate::db::observe::query_one(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    "SELECT id::text AS id FROM ai_conversations \
                     WHERE id = $1::uuid AND owner_user_id = $2::uuid FOR UPDATE",
                    [conversation_id.to_string().into(), owner.to_string().into()],
                ),
            )
            .await
            .map_err(db_err)?;
            if locked.is_none() {
                return Err(not_found(format!("conversation {conversation_id}")));
            }

            if let Some(key) = new_run.idempotency_key.clone() {
                let existing = crate::db::observe::query_one(
                    tx,
                    Statement::from_sql_and_values(
                        DbBackend::Postgres,
                        format!(
                            "SELECT {RUN_COLS} FROM ai_runs \
                             WHERE conversation_id = $1::uuid AND idempotency_key = $2"
                        ),
                        [conversation_id.to_string().into(), key.into()],
                    ),
                )
                .await
                .map_err(db_err)?;
                if let Some(row) = existing {
                    return Ok(RetryCreate::Existing(run_from(&row)?));
                }
            }

            let source = crate::db::observe::query_one(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    "SELECT r.status AS status, \
                            (r.id = (SELECT l.id FROM ai_runs l \
                                     WHERE l.conversation_id = r.conversation_id \
                                     ORDER BY l.started_at DESC, l.id DESC LIMIT 1)) AS is_latest \
                     FROM ai_runs r \
                     WHERE r.id = $1::uuid AND r.conversation_id = $2::uuid",
                    [
                        source_run_id.to_string().into(),
                        conversation_id.to_string().into(),
                    ],
                ),
            )
            .await
            .map_err(db_err)?
            .ok_or_else(|| not_found(format!("run {source_run_id}")))?;
            let status_raw: String = source.try_get("", "status").map_err(db_err)?;
            let status = RunStatus::parse(&status_raw)
                .ok_or_else(|| storage_err(format!("unknown run status {status_raw}")))?;
            let is_latest: bool = source.try_get("", "is_latest").map_err(db_err)?;
            if let Some(reason) = retry_block_reason(status, is_latest) {
                return Ok(RetryCreate::Refused(reason));
            }

            let question = crate::db::observe::query_one(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    "SELECT id::text AS id FROM ai_messages \
                     WHERE id = $1::uuid AND conversation_id = $2::uuid AND role = 'user'",
                    [
                        user_message_id.to_string().into(),
                        conversation_id.to_string().into(),
                    ],
                ),
            )
            .await
            .map_err(db_err)?;
            if question.is_none() {
                return Ok(RetryCreate::Refused(
                    "the question for this answer is no longer available",
                ));
            }

            let row = crate::db::observe::query_one(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    format!(
                        "INSERT INTO ai_runs \
                         (id, conversation_id, status, mode, provider_id, model_id, \
                          step_budget, tool_call_budget, token_budget, deadline, \
                          idempotency_key, proposed_by_user_id, profile, \
                          user_message_id, retry_of_run_id) \
                         SELECT $1::uuid, c.id, 'queued', $2, $3, $4, $5, $6, $7, \
                                $8::timestamptz, $9, c.owner_user_id, $12, \
                                $13::uuid, $14::uuid \
                         FROM ai_conversations c \
                         WHERE c.id = $10::uuid AND c.owner_user_id = $11::uuid \
                         RETURNING {RUN_COLS}"
                    ),
                    [
                        run_id.to_string().into(),
                        new_run.mode.as_str().into(),
                        new_run.provider_id.into(),
                        new_run.model_id.into(),
                        new_run.step_budget.into(),
                        new_run.tool_call_budget.into(),
                        new_run.token_budget.into(),
                        new_run
                            .deadline
                            .map(sval)
                            .unwrap_or(sea_orm::Value::String(None)),
                        new_run.idempotency_key.into(),
                        conversation_id.to_string().into(),
                        owner.to_string().into(),
                        new_run.profile.into(),
                        user_message_id.to_string().into(),
                        source_run_id.to_string().into(),
                    ],
                ),
            )
            .await
            .map_err(db_err)?
            .ok_or_else(|| storage_err("retry run insert returned no row"))?;
            let run = run_from(&row)?;
            crate::db::observe::execute(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    "UPDATE ai_conversations SET updated_at = NOW() WHERE id = $1::uuid",
                    [conversation_id.to_string().into()],
                ),
            )
            .await
            .map_err(db_err)?;
            Ok(RetryCreate::Created(run))
        })
    })
    .await
}

/// Create a run for an owned conversation. `idempotency_key` retries return
/// the already-created run rather than a second row (unique index backs it).
pub async fn create_run(
    registry: &DbRegistry,
    ctx: &TenantContext,
    conversation_id: Uuid,
    new: NewRun,
) -> Result<Run> {
    let owner = owner_uuid(ctx)?;
    let id = Uuid::new_v4();
    scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            let row = crate::db::observe::query_one(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    format!(
                        "INSERT INTO ai_runs \
                         (id, conversation_id, status, mode, provider_id, model_id, \
                          step_budget, tool_call_budget, token_budget, deadline, \
                          idempotency_key, proposed_by_user_id, profile) \
                         SELECT $1::uuid, c.id, 'queued', $2, $3, $4, $5, $6, $7, \
                                $8::timestamptz, $9, c.owner_user_id, $12 \
                         FROM ai_conversations c \
                         WHERE c.id = $10::uuid AND c.owner_user_id = $11::uuid \
                         ON CONFLICT (conversation_id, idempotency_key) \
                             WHERE idempotency_key IS NOT NULL \
                         DO NOTHING \
                         RETURNING {RUN_COLS}"
                    ),
                    [
                        id.to_string().into(),
                        new.mode.as_str().into(),
                        new.provider_id.into(),
                        new.model_id.into(),
                        new.step_budget.into(),
                        new.tool_call_budget.into(),
                        new.token_budget.into(),
                        new.deadline
                            .map(sval)
                            .unwrap_or(sea_orm::Value::String(None)),
                        new.idempotency_key.clone().into(),
                        conversation_id.to_string().into(),
                        owner.to_string().into(),
                        new.profile.clone().into(),
                    ],
                ),
            )
            .await
            .map_err(db_err)?;
            match row {
                Some(row) => run_from(&row),
                None => {
                    // Conflict on the idempotency key ⇒ the prior insert owns it.
                    let row = crate::db::observe::query_one(
                        tx,
                        Statement::from_sql_and_values(
                            DbBackend::Postgres,
                            format!(
                                "SELECT {RUN_COLS} FROM ai_runs \
                                 WHERE conversation_id = $1::uuid AND idempotency_key = $2"
                            ),
                            [
                                conversation_id.to_string().into(),
                                new.idempotency_key.clone().unwrap_or_default().into(),
                            ],
                        ),
                    )
                    .await
                    .map_err(db_err)?
                    .ok_or_else(|| not_found(format!("conversation {conversation_id}")))?;
                    run_from(&row)
                }
            }
        })
    })
    .await
}

/// A run the platform starts, not a person (Phase 2c). The conversation belongs
/// to the run-as user: the `ctx` passed to [`create_trigger_run`].
#[derive(Debug, Clone)]
pub struct NewTriggerRun {
    /// The automation row that authorised the run.
    pub automation_id: Uuid,
    pub kind: TriggerKind,
    /// The entity the run is scoped to (the `agent.run` job's entity).
    pub entity_id: Uuid,
    /// The ids the trigger pinned (never model output).
    pub subject: Value,
    /// The `agent.run` job's dedupe key. The conversation id and the run's
    /// idempotency key both derive from it, so a job claimed twice after a
    /// lease expiry reaches the same conversation and the same run.
    pub dedupe_key: String,
}

/// Create a trigger-origin run, its conversation and its initiating message in
/// one transaction. Idempotent on `dedupe_key`: a second call returns the
/// existing run with `created = false` and writes nothing. Mode, profile and
/// the fixed budgets come from `dispatch`; the deadline starts now. The run is
/// `queued`: the worker lane executes it, and restart recovery never does.
pub async fn create_trigger_run(
    registry: &DbRegistry,
    ctx: &TenantContext,
    new: NewTriggerRun,
) -> Result<(Run, bool)> {
    let owner = owner_uuid(ctx)?;
    let tenant = tenant_uuid(ctx)?;
    let conversation_id = dispatch::trigger_conversation_id(&tenant, &new.dedupe_key);
    let run_id = Uuid::new_v4();
    let message_id = Uuid::new_v4();
    let kind = new.kind;
    let budgets = dispatch::TRIGGER_BUDGETS;
    let mode = dispatch::kind_mode(kind);
    let profile = dispatch::kind_profile(kind).map(str::to_string);
    let context_refs = dispatch::kind_context_refs(kind, &new.subject);
    scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            crate::db::observe::execute(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    "INSERT INTO ai_conversations (id, owner_user_id, title) \
                     VALUES ($1::uuid, $2::uuid, $3) ON CONFLICT (id) DO NOTHING",
                    [
                        conversation_id.to_string().into(),
                        owner.to_string().into(),
                        dispatch::kind_title(kind).into(),
                    ],
                ),
            )
            .await
            .map_err(db_err)?;
            let inserted = crate::db::observe::query_one(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    format!(
                        "INSERT INTO ai_runs \
                         (id, conversation_id, status, mode, step_budget, tool_call_budget, \
                          token_budget, deadline, idempotency_key, proposed_by_user_id, \
                          profile, origin, automation_id, trigger_kind, trigger_entity_id, \
                          trigger_subject) \
                         SELECT $1::uuid, c.id, 'queued', $2, $3, $4, $5, \
                                NOW() + $6::bigint * INTERVAL '1 second', $7, \
                                c.owner_user_id, $8, 'trigger', $9::uuid, $10, $11::uuid, \
                                $12::jsonb \
                         FROM ai_conversations c \
                         WHERE c.id = $13::uuid AND c.owner_user_id = $14::uuid \
                         ON CONFLICT (conversation_id, idempotency_key) \
                             WHERE idempotency_key IS NOT NULL \
                         DO NOTHING \
                         RETURNING {RUN_COLS}"
                    ),
                    [
                        run_id.to_string().into(),
                        mode.as_str().into(),
                        budgets.step_budget.into(),
                        budgets.tool_call_budget.into(),
                        budgets.token_budget.into(),
                        budgets.deadline_secs.into(),
                        new.dedupe_key.clone().into(),
                        profile.into(),
                        new.automation_id.to_string().into(),
                        kind.as_str().into(),
                        new.entity_id.to_string().into(),
                        sjson(new.subject.clone()),
                        conversation_id.to_string().into(),
                        owner.to_string().into(),
                    ],
                ),
            )
            .await
            .map_err(db_err)?;
            let (run, created) = match inserted {
                Some(row) => (run_from(&row)?, true),
                None => {
                    let row = crate::db::observe::query_one(
                        tx,
                        Statement::from_sql_and_values(
                            DbBackend::Postgres,
                            format!(
                                "SELECT {RUN_COLS_R} FROM ai_runs r \
                                 JOIN ai_conversations c ON c.id = r.conversation_id \
                                 WHERE r.conversation_id = $1::uuid \
                                 AND r.idempotency_key = $2 \
                                 AND c.owner_user_id = $3::uuid"
                            ),
                            [
                                conversation_id.to_string().into(),
                                new.dedupe_key.clone().into(),
                                owner.to_string().into(),
                            ],
                        ),
                    )
                    .await
                    .map_err(db_err)?
                    .ok_or_else(|| not_found(format!("trigger run {}", new.dedupe_key)))?;
                    (run_from(&row)?, false)
                }
            };
            if created {
                crate::db::observe::execute(
                    tx,
                    Statement::from_sql_and_values(
                        DbBackend::Postgres,
                        "INSERT INTO ai_messages \
                         (id, conversation_id, run_id, role, content, context_refs, \
                          attachment_ids, created_at) \
                         VALUES ($1::uuid, $2::uuid, $3::uuid, 'user', $4::jsonb, \
                                 $5::jsonb, '[]'::jsonb, clock_timestamp())",
                        [
                            message_id.to_string().into(),
                            conversation_id.to_string().into(),
                            run.id.to_string().into(),
                            sjson(json!({
                                "type": "trigger",
                                "kind": kind.as_str(),
                                "text": dispatch::kind_text(kind, &new.subject),
                            })),
                            sjson(context_refs),
                        ],
                    ),
                )
                .await
                .map_err(db_err)?;
            }
            Ok((run, created))
        })
    })
    .await
}

/// Fetch one run scoped to the acting owner (via its conversation).
pub async fn get_run(registry: &DbRegistry, ctx: &TenantContext, run_id: Uuid) -> Result<Run> {
    let owner = owner_uuid(ctx)?;
    scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            let row = crate::db::observe::query_one(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    format!(
                        "SELECT {RUN_COLS_R} FROM ai_runs r \
                         JOIN ai_conversations c ON c.id = r.conversation_id \
                         WHERE r.id = $1::uuid AND c.owner_user_id = $2::uuid"
                    ),
                    [run_id.to_string().into(), owner.to_string().into()],
                ),
            )
            .await
            .map_err(db_err)?;
            row.map(|r| run_from(&r))
                .transpose()?
                .ok_or_else(|| not_found(format!("run {run_id}")))
        })
    })
    .await
}

/// A trigger run of `entity_id` by id, whoever owns it. The worker lane reads
/// the run a continuation job names before it knows (or decides) whose context
/// to run it under, so this read is not owner-scoped; it is bound to the entity
/// the job belongs to, and to trigger runs only.
pub async fn trigger_run(
    registry: &DbRegistry,
    ctx: &TenantContext,
    run_id: Uuid,
    entity_id: Uuid,
) -> Result<Option<Run>> {
    scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            let row = crate::db::observe::query_one(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    format!(
                        "SELECT {RUN_COLS} FROM ai_runs \
                         WHERE id = $1::uuid AND origin = 'trigger' \
                           AND trigger_entity_id = $2::uuid"
                    ),
                    [run_id.to_string().into(), entity_id.to_string().into()],
                ),
            )
            .await
            .map_err(db_err)?;
            row.map(|r| run_from(&r)).transpose()
        })
    })
    .await
}

/// The trigger run a first `agent.run` job already created, found by the job's
/// dedupe key (the key the conversation id and the run's idempotency key both
/// derive from), whoever owns it. A job reclaimed after a lease expiry reaches
/// the run its first claim made rather than making a second.
pub async fn trigger_run_by_key(
    registry: &DbRegistry,
    ctx: &TenantContext,
    dedupe_key: &str,
) -> Result<Option<Run>> {
    let tenant = tenant_uuid(ctx)?;
    let conversation_id = dispatch::trigger_conversation_id(&tenant, dedupe_key);
    let key = dedupe_key.to_string();
    scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            let row = crate::db::observe::query_one(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    format!(
                        "SELECT {RUN_COLS} FROM ai_runs \
                         WHERE conversation_id = $1::uuid AND idempotency_key = $2 \
                           AND origin = 'trigger'"
                    ),
                    [conversation_id.to_string().into(), key.into()],
                ),
            )
            .await
            .map_err(db_err)?;
            row.map(|r| run_from(&r)).transpose()
        })
    })
    .await
}

/// Give a trigger run a fresh wall-clock allowance for the segment the worker
/// is about to run: `deadline = NOW() + dispatch::TRIGGER_BUDGETS.deadline_secs`.
/// The deadline is set once when the run is created and nothing else moves it,
/// but an approval can wait 24 hours and a continuation job waits in the queue,
/// so a segment that begins after either would otherwise start already expired.
/// Only a `queued` or `running` trigger run is touched; returns whether a row
/// moved. The step and token budgets stay cumulative.
pub async fn begin_trigger_segment(
    registry: &DbRegistry,
    ctx: &TenantContext,
    run_id: Uuid,
) -> Result<bool> {
    let secs = dispatch::TRIGGER_BUDGETS.deadline_secs;
    scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            let moved = crate::db::observe::execute(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    "UPDATE ai_runs SET deadline = NOW() + $2::bigint * INTERVAL '1 second', \
                         updated_at = NOW() \
                     WHERE id = $1::uuid AND origin = 'trigger' \
                       AND status IN ('queued', 'running')",
                    [run_id.to_string().into(), secs.into()],
                ),
            )
            .await
            .map_err(db_err)?;
            Ok(moved.rows_affected() == 1)
        })
    })
    .await
}

/// Runs of one conversation (owner-scoped), newest first.
pub async fn list_runs(
    registry: &DbRegistry,
    ctx: &TenantContext,
    conversation_id: Uuid,
    limit: i64,
) -> Result<Vec<Run>> {
    let owner = owner_uuid(ctx)?;
    let limit = limit.clamp(1, 200);
    scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            let rows = crate::db::observe::query_all(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    format!(
                        "SELECT {RUN_COLS_R} FROM ai_runs r \
                         JOIN ai_conversations c ON c.id = r.conversation_id \
                         WHERE r.conversation_id = $1::uuid AND c.owner_user_id = $2::uuid \
                         ORDER BY r.started_at DESC, r.id DESC LIMIT $3::int"
                    ),
                    [
                        conversation_id.to_string().into(),
                        owner.to_string().into(),
                        limit.into(),
                    ],
                ),
            )
            .await
            .map_err(db_err)?;
            rows.iter().map(run_from).collect()
        })
    })
    .await
}

/// Longest preview headline the review list returns.
const HEADLINE_MAX_CHARS: usize = 200;

fn trigger_run_item_from(row: &sea_orm::QueryResult) -> Result<TriggerRunItem> {
    let uuid = |key: &str| -> Result<Uuid> {
        Uuid::parse_str(&row.try_get::<String>("", key).map_err(db_err)?)
            .map_err(|e| storage_err(e.to_string()))
    };
    let status_raw: String = row.try_get("", "status").map_err(db_err)?;
    let kind_raw: String = row.try_get("", "trigger_kind").map_err(db_err)?;
    let proposal = match opt_uuid_col(row, "proposal_id")? {
        None => None,
        Some(id) => {
            let raw: String = row.try_get("", "proposal_status").map_err(db_err)?;
            Some(TriggerRunProposal {
                id,
                status: ProposalStatus::parse(&raw)
                    .ok_or_else(|| storage_err(format!("unknown proposal status {raw}")))?,
                headline: row
                    .try_get::<Option<String>>("", "headline")
                    .map_err(db_err)?
                    .map(|h| {
                        h.trim()
                            .chars()
                            .take(HEADLINE_MAX_CHARS)
                            .collect::<String>()
                    })
                    .filter(|h| !h.is_empty()),
                expires_at: opt_ts_col(row, "proposal_expires_at")?,
            })
        }
    };
    Ok(TriggerRunItem {
        run_id: uuid("id")?,
        conversation_id: uuid("conversation_id")?,
        kind: TriggerKind::parse(&kind_raw)
            .ok_or_else(|| storage_err(format!("unknown trigger kind {kind_raw}")))?,
        subject: opt_json(row, "trigger_subject")?,
        status: RunStatus::parse(&status_raw)
            .ok_or_else(|| storage_err(format!("unknown run status {status_raw}")))?,
        created_at: ts(row, "started_at")?,
        updated_at: ts(row, "updated_at")?,
        error_code: opt_json(row, "error")?
            .and_then(|e| e.get("code").and_then(Value::as_str).map(str::to_string)),
        proposal,
    })
}

/// The caller's own trigger-origin runs, newest first, for the Tasks list.
///
/// Owner-scoped in SQL like every conversation read (a run belongs to the
/// person its trigger acts as, so another member's trigger runs are
/// indistinguishable from absent), and trigger-only: a chat run is never
/// listed. The newest proposal of each run rides along (one lateral lookup, so
/// the statement count does not grow with the page).
pub async fn list_trigger_runs(
    registry: &DbRegistry,
    ctx: &TenantContext,
    filter: TriggerRunFilter,
    limit: i64,
) -> Result<Vec<TriggerRunItem>> {
    let owner = owner_uuid(ctx)?;
    scoped(registry, ctx, move |tx| {
        Box::pin(async move { list_trigger_runs_in(tx, owner, filter, limit).await })
    })
    .await
}

/// [`list_trigger_runs`] inside a transaction the caller already holds, for
/// `owner`. The Needs you read runs it beside its other sources in one tenant
/// read transaction; the owner is the caller's own user id, never a parameter a
/// client supplies.
pub async fn list_trigger_runs_in(
    tx: &sea_orm::DatabaseTransaction,
    owner: Uuid,
    filter: TriggerRunFilter,
    limit: i64,
) -> Result<Vec<TriggerRunItem>> {
    let limit = limit.clamp(1, 100);
    let status: Option<String> = filter.status.map(|s| s.as_str().to_string());
    let proposal_status: Option<String> = filter.proposal_status.map(|s| s.as_str().to_string());
    let since: Option<String> = filter.since.map(|t| t.to_rfc3339());
    let rows = crate::db::observe::query_all(
        tx,
        Statement::from_sql_and_values(
            DbBackend::Postgres,
            "SELECT r.id::text AS id, r.conversation_id::text AS conversation_id, \
                    r.status, r.trigger_kind, r.trigger_subject, r.error, \
                    r.started_at, r.updated_at, \
                    p.id::text AS proposal_id, p.status AS proposal_status, \
                    p.target #>> '{preview,headline}' AS headline, \
                    p.expires_at AS proposal_expires_at \
             FROM ai_runs r \
             JOIN ai_conversations c ON c.id = r.conversation_id \
             LEFT JOIN LATERAL ( \
                 SELECT lp.id, lp.status, lp.target, lp.expires_at \
                 FROM ai_write_proposals lp WHERE lp.run_id = r.id \
                 ORDER BY lp.created_at DESC, lp.id DESC LIMIT 1) p ON TRUE \
             WHERE c.owner_user_id = $1::uuid AND r.origin = 'trigger' \
               AND ($2::text IS NULL OR r.status = $2::text) \
               AND ($3::text IS NULL OR p.status = $3::text) \
               AND ($4::timestamptz IS NULL OR r.updated_at >= $4::timestamptz) \
             ORDER BY r.started_at DESC, r.id DESC LIMIT $5::int"
                .to_string(),
            [
                owner.to_string().into(),
                status.into(),
                proposal_status.into(),
                since.into(),
                limit.into(),
            ],
        ),
    )
    .await
    .map_err(db_err)?;
    rows.iter().map(trigger_run_item_from).collect()
}

/// A chat proposal that waits for its owner: what the Needs you read lists.
#[derive(Debug, Clone)]
pub struct PendingProposal {
    pub id: Uuid,
    pub conversation_id: Uuid,
    pub tool: String,
    /// The readable change the proposal carries (`target.preview`), as stored.
    pub preview: Option<Value>,
    pub expires_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
}

/// One write proposal of a conversation, as the chat keeps showing it: what it
/// was and how it ended, with the readable change it was parked with. The staged
/// payload stays out: the thread needs the words, not the arguments.
#[derive(Debug, Clone, Serialize)]
pub struct ConversationProposal {
    pub id: Uuid,
    pub run_id: Uuid,
    pub tool_call_id: Uuid,
    pub tool: String,
    /// `pending`, `approved`, `rejected`, `executing`, `executed`, `stale`,
    /// `expired`, `failed` or `execution_unknown`.
    pub status: String,
    /// The readable change (`target.preview`) as stored; absent on a proposal
    /// parked before previews were kept for every write.
    pub preview: Option<Value>,
    pub resolved_at: Option<DateTime<Utc>>,
    pub expires_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
}

/// The conversation's write proposals, oldest first, newest 50 at most
/// (owner-scoped: another member's conversation reads as empty).
pub async fn list_proposals_for_conversation(
    registry: &DbRegistry,
    ctx: &TenantContext,
    conversation_id: Uuid,
) -> Result<Vec<ConversationProposal>> {
    let owner = owner_uuid(ctx)?;
    scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            let rows = crate::db::observe::query_all(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    "SELECT p.id::text AS id, p.run_id::text AS run_id, \
                            p.tool_call_id::text AS tool_call_id, p.tool, p.status, \
                            p.target -> 'preview' AS preview, p.resolved_at, p.expires_at, \
                            p.created_at \
                     FROM ai_write_proposals p \
                     JOIN ai_runs r ON r.id = p.run_id \
                     JOIN ai_conversations c ON c.id = r.conversation_id \
                     WHERE r.conversation_id = $1::uuid AND c.owner_user_id = $2::uuid \
                     ORDER BY p.created_at DESC, p.id DESC LIMIT 50"
                        .to_string(),
                    [conversation_id.to_string().into(), owner.to_string().into()],
                ),
            )
            .await
            .map_err(db_err)?;
            let mut proposals = rows
                .iter()
                .map(|row| {
                    let uuid = |key: &str| -> Result<Uuid> {
                        Uuid::parse_str(&row.try_get::<String>("", key).map_err(db_err)?)
                            .map_err(|e| storage_err(e.to_string()))
                    };
                    Ok(ConversationProposal {
                        id: uuid("id")?,
                        run_id: uuid("run_id")?,
                        tool_call_id: uuid("tool_call_id")?,
                        tool: row.try_get("", "tool").map_err(db_err)?,
                        status: row.try_get("", "status").map_err(db_err)?,
                        preview: opt_json(row, "preview")?,
                        resolved_at: opt_ts_col(row, "resolved_at")?,
                        expires_at: opt_ts_col(row, "expires_at")?,
                        created_at: ts(row, "created_at")?,
                    })
                })
                .collect::<Result<Vec<_>>>()?;
            proposals.reverse();
            Ok(proposals)
        })
    })
    .await
}

/// The caller's own proposals from their chats that still wait for them,
/// newest first: `pending`, not past their expiry, and with their run parked
/// `awaiting_approval`, which is the predicate [`resolve_proposal`] needs to
/// decide one (a row it could not decide is not offered). A trigger run's proposal
/// is not listed here (the trigger-run source lists it with its run), and
/// another member's proposal is indistinguishable from absent, because the
/// owner predicate is the one every conversation read uses.
pub async fn pending_proposals_for_owner_in(
    tx: &sea_orm::DatabaseTransaction,
    owner: Uuid,
    limit: i64,
) -> Result<Vec<PendingProposal>> {
    let rows = crate::db::observe::query_all(
        tx,
        Statement::from_sql_and_values(
            DbBackend::Postgres,
            "SELECT p.id::text AS id, r.conversation_id::text AS conversation_id, p.tool, \
                    p.target -> 'preview' AS preview, p.expires_at, p.created_at \
             FROM ai_write_proposals p \
             JOIN ai_runs r ON r.id = p.run_id \
             JOIN ai_conversations c ON c.id = r.conversation_id \
             WHERE c.owner_user_id = $1::uuid AND r.origin <> 'trigger' \
               AND r.status = 'awaiting_approval' AND p.status = 'pending' \
               AND (p.expires_at IS NULL OR p.expires_at > NOW()) \
             ORDER BY p.created_at DESC, p.id DESC LIMIT $2::int"
                .to_string(),
            [owner.to_string().into(), limit.clamp(1, 500).into()],
        ),
    )
    .await
    .map_err(db_err)?;
    rows.iter()
        .map(|row| {
            let uuid = |key: &str| -> Result<Uuid> {
                Uuid::parse_str(&row.try_get::<String>("", key).map_err(db_err)?)
                    .map_err(|e| storage_err(e.to_string()))
            };
            Ok(PendingProposal {
                id: uuid("id")?,
                conversation_id: uuid("conversation_id")?,
                tool: row.try_get("", "tool").map_err(db_err)?,
                preview: opt_json(row, "preview")?,
                expires_at: opt_ts_col(row, "expires_at")?,
                created_at: ts(row, "created_at")?,
            })
        })
        .collect()
}

/// Transition a run's status under a state guard — the WHERE clause admits
/// only rows in `from`, so terminal runs can never reopen.
pub async fn transition_run(
    registry: &DbRegistry,
    ctx: &TenantContext,
    run_id: Uuid,
    from: &[RunStatus],
    to: RunStatus,
    error: Option<Value>,
) -> Result<Option<Run>> {
    let owner = owner_uuid(ctx)?;
    let from_states: Vec<String> = from.iter().map(|s| s.as_str().to_string()).collect();
    scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            let terminal = to.is_terminal();
            let row = crate::db::observe::query_one(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    format!(
                        "UPDATE ai_runs SET status = $1, error = $2::jsonb, updated_at = NOW(), \
                             finished_at = CASE WHEN $3::bool THEN NOW() ELSE finished_at END \
                         WHERE id = $4::uuid AND status = ANY($5::varchar[]) \
                         AND conversation_id IN (SELECT id FROM ai_conversations \
                             WHERE owner_user_id = $6::uuid) \
                         RETURNING {RUN_COLS}"
                    ),
                    [
                        to.as_str().into(),
                        error.map(sjson).unwrap_or(sea_orm::Value::String(None)),
                        terminal.into(),
                        run_id.to_string().into(),
                        from_states.into(),
                        owner.to_string().into(),
                    ],
                ),
            )
            .await
            .map_err(db_err)?;
            row.map(|r| run_from(&r)).transpose()
        })
    })
    .await
}

/// Durable step counter: bump `ai_runs.steps_used` by one and return the new
/// value — one per model turn (a turn can emit several tool-call messages,
/// so counting messages would inflate the count on resume).
pub async fn bump_steps_used(
    registry: &DbRegistry,
    ctx: &TenantContext,
    run_id: Uuid,
) -> Result<i32> {
    let owner = owner_uuid(ctx)?;
    scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            let row = crate::db::observe::query_one(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    "UPDATE ai_runs SET steps_used = steps_used + 1 \
                     WHERE id = $1::uuid AND conversation_id IN \
                     (SELECT id FROM ai_conversations WHERE owner_user_id = $2::uuid) \
                     RETURNING steps_used",
                    [run_id.to_string().into(), owner.to_string().into()],
                ),
            )
            .await
            .map_err(db_err)?
            .ok_or_else(|| not_found(format!("run {run_id}")))?;
            row.try_get::<i32>("", "steps_used").map_err(db_err)
        })
    })
    .await
}

/// Durable tool-call counter for a run — same restart-survival property.
pub async fn count_run_tool_calls(
    registry: &DbRegistry,
    ctx: &TenantContext,
    run_id: Uuid,
) -> Result<i64> {
    let owner = owner_uuid(ctx)?;
    scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            let row = crate::db::observe::query_one(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    "SELECT COUNT(*)::bigint AS n FROM ai_tool_calls t \
                     WHERE t.run_id = $1::uuid AND t.run_id IN \
                     (SELECT r.id FROM ai_runs r JOIN ai_conversations c \
                      ON c.id = r.conversation_id WHERE c.owner_user_id = $2::uuid)",
                    [run_id.to_string().into(), owner.to_string().into()],
                ),
            )
            .await
            .map_err(db_err)?
            .ok_or_else(|| storage_err("count returned no row"))?;
            row.try_get::<i64>("", "n").map_err(db_err)
        })
    })
    .await
}

/// The token usage of one model call, as the run row stores it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct UsageDelta {
    pub prompt: i64,
    pub completion: i64,
    pub total: i64,
}

impl UsageDelta {
    /// Convert a provider's usage: every counter saturates at `i64::MAX`, and
    /// a provider that reports no total is charged prompt plus completion.
    pub fn from_lm(usage: &dsir::LmUsage) -> Self {
        let clamp = |n: u64| i64::try_from(n).unwrap_or(i64::MAX);
        let prompt = clamp(usage.prompt_tokens);
        let completion = clamp(usage.completion_tokens);
        let total = if usage.total_tokens == 0 {
            prompt.saturating_add(completion)
        } else {
            clamp(usage.total_tokens)
        };
        Self {
            prompt,
            completion,
            total,
        }
    }
}

/// Accumulate one model call's usage onto the run row (total, prompt and
/// completion tokens) so `token_budget` covers the whole run across resumes.
/// Returns the run's new `tokens_used`. Owner-scoped: another person's run is
/// not found.
pub async fn add_usage(
    registry: &DbRegistry,
    ctx: &TenantContext,
    run_id: Uuid,
    delta: UsageDelta,
) -> Result<i64> {
    let owner = owner_uuid(ctx)?;
    scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            let row = crate::db::observe::query_one(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    "UPDATE ai_runs SET \
                     tokens_used = tokens_used + $1::bigint, \
                     prompt_tokens = prompt_tokens + $2::bigint, \
                     completion_tokens = completion_tokens + $3::bigint \
                     WHERE id = $4::uuid AND conversation_id IN \
                     (SELECT id FROM ai_conversations WHERE owner_user_id = $5::uuid) \
                     RETURNING tokens_used::bigint AS tokens_used",
                    [
                        delta.total.into(),
                        delta.prompt.into(),
                        delta.completion.into(),
                        run_id.to_string().into(),
                        owner.to_string().into(),
                    ],
                ),
            )
            .await
            .map_err(db_err)?
            .ok_or_else(|| not_found(format!("run {run_id}")))?;
            row.try_get::<i64>("", "tokens_used").map_err(db_err)
        })
    })
    .await
}

/// The id of the run that already holds `idempotency_key` in an owned
/// conversation, if any (a replayed start must not be re-checked for credits).
/// Owner-scoped like every conversation read.
pub async fn run_id_for_idempotency_key(
    registry: &DbRegistry,
    ctx: &TenantContext,
    conversation_id: Uuid,
    idempotency_key: &str,
) -> Result<Option<Uuid>> {
    let owner = owner_uuid(ctx)?;
    let key = idempotency_key.to_string();
    scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            let row = crate::db::observe::query_one(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    "SELECT r.id::text AS id FROM ai_runs r JOIN ai_conversations c \
                     ON c.id = r.conversation_id \
                     WHERE r.conversation_id = $1::uuid AND r.idempotency_key = $2 \
                     AND c.owner_user_id = $3::uuid LIMIT 1",
                    [
                        conversation_id.to_string().into(),
                        key.into(),
                        owner.to_string().into(),
                    ],
                ),
            )
            .await
            .map_err(db_err)?;
            row.map(|r| {
                let id: String = r.try_get("", "id").map_err(db_err)?;
                Uuid::parse_str(&id).map_err(|e| storage_err(e.to_string()))
            })
            .transpose()
        })
    })
    .await
}

/// Runs of any owner in this tenant schema that ended at or after `since`,
/// newest first (at most `limit`): the metering reconciliation's input, which
/// bills a run whose settle was lost to a crash. Schema-wide, so it must run
/// from a recovery sweep, never from a request path that returns the rows.
pub async fn list_terminal_runs_since(
    registry: &DbRegistry,
    ctx: &TenantContext,
    since: DateTime<Utc>,
    limit: i64,
) -> Result<Vec<Run>> {
    let limit = limit.clamp(1, 1000);
    scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            let rows = crate::db::observe::query_all(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    format!(
                        "SELECT {RUN_COLS} FROM ai_runs \
                         WHERE status IN ('completed', 'failed', 'cancelled') \
                         AND finished_at >= $1::timestamptz \
                         AND (prompt_tokens > 0 OR completion_tokens > 0 OR tokens_used > 0) \
                         ORDER BY finished_at DESC LIMIT {limit}"
                    ),
                    [sval(since)],
                ),
            )
            .await
            .map_err(db_err)?;
            rows.iter().map(run_from).collect::<Result<Vec<Run>>>()
        })
    })
    .await
}

/// Record which provider and model actually served a run. First writer wins:
/// a value already recorded is never replaced, so a resume after the default
/// provider changed keeps the run's first attribution. Never touches the
/// client's selector (`provider_id`, `model_id`). Owner-scoped.
pub async fn record_run_effective(
    registry: &DbRegistry,
    ctx: &TenantContext,
    run_id: Uuid,
    provider: &str,
    model: Option<&str>,
) -> Result<()> {
    let owner = owner_uuid(ctx)?;
    let provider = provider.to_string();
    let model = model.map(str::to_string);
    scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            crate::db::observe::query_one(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    "UPDATE ai_runs SET \
                     effective_provider_id = COALESCE(effective_provider_id, $1), \
                     effective_model_id = COALESCE(effective_model_id, $2) \
                     WHERE id = $3::uuid AND conversation_id IN \
                     (SELECT id FROM ai_conversations WHERE owner_user_id = $4::uuid) \
                     RETURNING id::text AS id",
                    [
                        provider.into(),
                        model.into(),
                        run_id.to_string().into(),
                        owner.to_string().into(),
                    ],
                ),
            )
            .await
            .map_err(db_err)?
            .ok_or_else(|| not_found(format!("run {run_id}")))?;
            Ok(())
        })
    })
    .await
}

// ---------------------------------------------------------------------------
// Restart recovery (schema-wide — the owner ACL is a per-user read/write
// boundary; a stranded run must be recovered regardless of which owner's
// request happens to trigger the sweep)
// ---------------------------------------------------------------------------

/// Outcome of one restart-recovery sweep over a tenant schema. Entries
/// that need follow-up work carry the run's `owner_user_id`: the sweep is
/// schema-wide, but resume/re-execution must run under the actual owner's
/// context — every owner-scoped store call (get_run, append_message,
/// append_run_event) rejects the requesting user's context otherwise.
#[derive(Debug, Default)]
pub struct RecoveryPlan {
    /// `queued` runs that never started — safe to re-execute: (run_id, owner).
    pub queued: Vec<(Uuid, Uuid)>,
    /// `running` runs whose task died with the last process — failed with
    /// `interrupted`.
    pub interrupted: Vec<Uuid>,
    /// Approved proposals never claimed for execution — provably
    /// undispatched (no ai_executions row can exist before a claim commits):
    /// marked `stale`; their awaiting runs get an interrupted tool_result.
    /// (proposal, owner).
    pub stranded_approvals: Vec<(WriteProposal, Uuid)>,
    /// Executions stuck `dispatched` whose effect kind is `gate` — the
    /// event-store dedupe makes a same-execution_id re-dispatch safe:
    /// (execution, owner).
    pub retry_executions: Vec<(Execution, Uuid)>,
    /// Executions settled (`committed`/`failed`) whose proposal was still
    /// `executing` — the settle commit was lost post-receipt; replay the
    /// settle + resume: (execution, owner).
    pub settle_replays: Vec<(Execution, Uuid)>,
}

/// Recover work stranded by a restart: everything touched predates `boot`,
/// so live runs of the CURRENT process are never swept. Owner join is
/// intentionally absent — recovery is per-schema, not per-user.
pub async fn recover_after_boot(
    registry: &DbRegistry,
    ctx: &TenantContext,
    boot: DateTime<Utc>,
) -> Result<RecoveryPlan> {
    scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            let interrupted_rows = crate::db::observe::query_all(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    // Chat only: a trigger run's job lease owns it, and the
                    // worker's reclaim rule (not an API process) decides its
                    // fate after a restart.
                    "UPDATE ai_runs SET status = 'failed', \
                         error = '{\"code\":\"interrupted\"}'::jsonb, \
                         finished_at = NOW(), updated_at = NOW() \
                     WHERE status = 'running' AND origin = 'chat' \
                     AND updated_at < $1::timestamptz \
                     RETURNING id::text AS id",
                    [sval(boot)],
                ),
            )
            .await
            .map_err(db_err)?;
            let mut plan = RecoveryPlan::default();
            for row in &interrupted_rows {
                let id: String = row.try_get("", "id").map_err(db_err)?;
                plan.interrupted
                    .push(Uuid::parse_str(&id).map_err(|e| storage_err(e.to_string()))?);
            }
            for run_id in &plan.interrupted {
                let seq_row = crate::db::observe::query_one(
                    tx,
                    Statement::from_sql_and_values(
                        DbBackend::Postgres,
                        "UPDATE ai_runs SET last_sequence = last_sequence + 1 \
                         WHERE id = $1::uuid RETURNING last_sequence::bigint AS last_sequence",
                        [run_id.to_string().into()],
                    ),
                )
                .await
                .map_err(db_err)?
                .ok_or_else(|| storage_err("sequence bump failed"))?;
                let sequence: i64 = seq_row
                    .try_get::<i64>("", "last_sequence")
                    .or_else(|_| seq_row.try_get::<i32>("", "last_sequence").map(i64::from))
                    .map_err(db_err)?;
                crate::db::observe::execute(
                    tx,
                    Statement::from_sql_and_values(
                        DbBackend::Postgres,
                        "INSERT INTO ai_run_events (run_id, sequence, event_type, data) \
                         VALUES ($1::uuid, $2::bigint, 'run.failed', \
                             '{\"code\":\"interrupted\",\"message\":\"process restarted mid-run\"}'::jsonb)",
                        [run_id.to_string().into(), sequence.into()],
                    ),
                )
                .await
                .map_err(db_err)?;
            }
            // Approved-but-never-claimed proposals: the approve CAS won and
            // the claim never committed — provably undispatched (an
            // ai_executions row only exists inside the claim transaction).
            // `stale`, not failed: the write never ran.
            let proposal_rows = crate::db::observe::query_all(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    format!(
                        "UPDATE ai_write_proposals SET status = 'stale', \
                             updated_at = NOW() \
                         WHERE status = 'approved' AND resolved_at < $1::timestamptz \
                         AND NOT EXISTS (SELECT 1 FROM ai_executions e \
                             WHERE e.proposal_id = ai_write_proposals.id) \
                         RETURNING {PROPOSAL_COLS}"
                    ),
                    [sval(boot)],
                ),
            )
            .await
            .map_err(db_err)?;
            // Stranded dispatched executions — the process died between
            // claim and settle. Disposition by effect kind:
            //   gate     → event-store dedupe makes a same-execution_id
            //              re-dispatch provably safe → retry list.
            //   internal/external → the receipt can neither prove nor
            //              disprove the domain commit → 'ambiguous' +
            //              proposal 'execution_unknown' + run fails with
            //              the execution_unknown code — never a blind retry
            //              and never a false "did not run" claim.
            let exec_rows = crate::db::observe::query_all(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    format!(
                        "SELECT {EXECUTION_COLS} FROM ai_executions \
                         WHERE state = 'dispatched' AND updated_at < $1::timestamptz"
                    ),
                    [sval(boot)],
                ),
            )
            .await
            .map_err(db_err)?;
            let mut retry_execs: Vec<Execution> = Vec::new();
            let mut unknown_execs: Vec<Execution> = Vec::new();
            for row in &exec_rows {
                let exec = execution_from(row)?;
                if exec.effect_kind == "gate" {
                    retry_execs.push(exec); // owner resolved below
                } else {
                    unknown_execs.push(exec);
                }
            }
            // Committed/failed receipts whose settle never committed —
            // replay the settle (the receipt is the proof) then resume.
            let replay_rows = crate::db::observe::query_all(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    format!(
                        "SELECT {EXECUTION_COLS} FROM ai_executions e \
                         WHERE e.state IN ('committed','failed') \
                         AND e.updated_at < $1::timestamptz \
                         AND EXISTS (SELECT 1 FROM ai_write_proposals p \
                             WHERE p.id = e.proposal_id AND p.status = 'executing')"
                    ),
                    [sval(boot)],
                ),
            )
            .await
            .map_err(db_err)?;
            let mut settle_replays: Vec<Execution> = Vec::new();
            for row in &replay_rows {
                settle_replays.push(execution_from(row)?);
            }
            // Mark ambiguous executions + their proposals + runs in one
            // pass each — status/error/events stay consistent.
            for exec in &unknown_execs {
                crate::db::observe::execute(
                    tx,
                    Statement::from_sql_and_values(
                        DbBackend::Postgres,
                        "UPDATE ai_executions SET state = 'ambiguous', \
                             recovery_disposition = 'ambiguous', \
                             completed_at = COALESCE(completed_at, NOW()), \
                             updated_at = NOW() \
                         WHERE id = $1::uuid AND state = 'dispatched'",
                        [exec.id.to_string().into()],
                    ),
                )
                .await
                .map_err(db_err)?;
                crate::db::observe::execute(
                    tx,
                    Statement::from_sql_and_values(
                        DbBackend::Postgres,
                        "UPDATE ai_write_proposals SET status = 'execution_unknown', \
                             updated_at = NOW() WHERE id = $1::uuid \
                         AND status = 'executing'",
                        [exec.proposal_id.to_string().into()],
                    ),
                )
                .await
                .map_err(db_err)?;
                let run_row = crate::db::observe::query_one(
                    tx,
                    Statement::from_sql_and_values(
                        DbBackend::Postgres,
                        "UPDATE ai_runs SET status = 'failed', \
                             error = '{\"code\":\"execution_unknown\",\"message\":\"effect outcome could not be proven after restart\"}'::jsonb, \
                             finished_at = NOW(), updated_at = NOW(), \
                             last_sequence = last_sequence + 1 \
                         WHERE id = $1::uuid AND status = 'executing' \
                         RETURNING last_sequence::bigint AS last_sequence",
                        [exec.run_id.to_string().into()],
                    ),
                )
                .await
                .map_err(db_err)?;
                if let Some(run_row) = run_row {
                    let sequence: i64 = run_row
                        .try_get::<i64>("", "last_sequence")
                        .or_else(|_| run_row.try_get::<i32>("", "last_sequence").map(i64::from))
                        .map_err(db_err)?;
                    crate::db::observe::execute(
                        tx,
                        Statement::from_sql_and_values(
                            DbBackend::Postgres,
                            "INSERT INTO ai_run_events (run_id, sequence, event_type, data) \
                             VALUES ($1::uuid, $2::bigint, 'run.failed', \
                                 '{\"code\":\"execution_unknown\",\"message\":\"effect outcome could not be proven after restart\"}'::jsonb)",
                            [exec.run_id.to_string().into(), sequence.into()],
                        ),
                    )
                    .await
                    .map_err(db_err)?;
                }
            }
            // Approved-but-unclaimed proposals' runs leave awaiting_approval
            // via an interrupted tool_result on the resume path — the engine
            // replays that under the resolved owner ctx.
            let mut proposals = Vec::new();
            for row in &proposal_rows {
                proposals.push(proposal_from(row)?);
            }
            let held: Vec<Uuid> = proposals.iter().map(|p| p.tool_call_id).collect();
            end_held_calls(tx, &held, "failed", Some("interrupted")).await?;
            let unknown: Vec<Uuid> = unknown_execs.iter().map(|e| e.tool_call_id).collect();
            end_held_calls(tx, &unknown, "failed", Some("execution_unknown")).await?;
            let queued_rows = crate::db::observe::query_all(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    "SELECT id::text AS id FROM ai_runs \
                     WHERE status = 'queued' AND origin = 'chat' \
                     AND started_at < $1::timestamptz \
                     ORDER BY started_at ASC",
                    [sval(boot)],
                ),
            )
            .await
            .map_err(db_err)?;
            let mut queued_ids = Vec::new();
            for row in &queued_rows {
                let id: String = row.try_get("", "id").map_err(db_err)?;
                queued_ids.push(Uuid::parse_str(&id).map_err(|e| storage_err(e.to_string()))?);
            }
            // Resolve each follow-up item's conversation owner — the resume
            // path re-enters owner-scoped store calls, which the trigger
            // user's context would fail for another owner's run.
            let mut ids: Vec<String> = queued_ids.iter().map(|u| u.to_string()).collect();
            ids.extend(proposals.iter().map(|p| p.run_id.to_string()));
            ids.extend(retry_execs.iter().map(|e| e.run_id.to_string()));
            ids.extend(settle_replays.iter().map(|e| e.run_id.to_string()));
            let mut owners = std::collections::HashMap::new();
            if !ids.is_empty() {
                let owner_rows = crate::db::observe::query_all(
                    tx,
                    Statement::from_sql_and_values(
                        DbBackend::Postgres,
                        "SELECT r.id::text AS id, c.owner_user_id::text AS owner \
                         FROM ai_runs r JOIN ai_conversations c \
                             ON c.id = r.conversation_id \
                         WHERE r.id = ANY($1::uuid[])",
                        [ids.into()],
                    ),
                )
                .await
                .map_err(db_err)?;
                for row in &owner_rows {
                    let run_id: String = row.try_get("", "id").map_err(db_err)?;
                    let owner: String = row.try_get("", "owner").map_err(db_err)?;
                    owners.insert(
                        Uuid::parse_str(&run_id).map_err(|e| storage_err(e.to_string()))?,
                        Uuid::parse_str(&owner).map_err(|e| storage_err(e.to_string()))?,
                    );
                }
            }
            for run_id in queued_ids {
                if let Some(owner) = owners.get(&run_id) {
                    plan.queued.push((run_id, *owner));
                }
            }
            for proposal in proposals {
                if let Some(owner) = owners.get(&proposal.run_id) {
                    plan.stranded_approvals.push((proposal, *owner));
                }
            }
            for exec in retry_execs {
                if let Some(owner) = owners.get(&exec.run_id) {
                    plan.retry_executions.push((exec, *owner));
                }
            }
            for exec in settle_replays {
                if let Some(owner) = owners.get(&exec.run_id) {
                    plan.settle_replays.push((exec, *owner));
                }
            }
            Ok(plan)
        })
    })
    .await
}

// ---------------------------------------------------------------------------
// Run events — the replay source of truth
// ---------------------------------------------------------------------------

/// Append an event under the run's sequence authority: the bump of
/// `ai_runs.last_sequence` and the event insert share one transaction, so
/// sequences are gap-free and unique — no client ever supplies one.
pub async fn append_run_event(
    registry: &DbRegistry,
    ctx: &TenantContext,
    run_id: Uuid,
    event_type: &str,
    data: Value,
) -> Result<RunEvent> {
    append_run_event_inner(registry, ctx, run_id, event_type, data, false)
        .await?
        .ok_or_else(|| not_found(format!("run {run_id}")))
}

/// Like [`append_run_event`], but the sequence bump only matches a run that
/// is still `running`; it returns `None` (and writes nothing) otherwise.
///
/// Streamed `message.delta` events use this so a late delta can never land
/// above a terminal event or past a state change another actor made
/// (cancel, expiry, park): a `None` tells the caller to stop emitting. A
/// run that is missing or not the caller's also yields `None`.
pub async fn append_run_event_if_running(
    registry: &DbRegistry,
    ctx: &TenantContext,
    run_id: Uuid,
    event_type: &str,
    data: Value,
) -> Result<Option<RunEvent>> {
    append_run_event_inner(registry, ctx, run_id, event_type, data, true).await
}

async fn append_run_event_inner(
    registry: &DbRegistry,
    ctx: &TenantContext,
    run_id: Uuid,
    event_type: &str,
    data: Value,
    only_running: bool,
) -> Result<Option<RunEvent>> {
    let owner = owner_uuid(ctx)?;
    let event_type = event_type.to_string();
    let running_guard = if only_running {
        " AND status = 'running'"
    } else {
        ""
    };
    scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            let Some(seq_row) = crate::db::observe::query_one(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    format!(
                        "UPDATE ai_runs SET last_sequence = last_sequence + 1, updated_at = NOW() \
                         WHERE id = $1::uuid \
                         AND conversation_id IN (SELECT id FROM ai_conversations \
                             WHERE owner_user_id = $2::uuid){running_guard} \
                         RETURNING last_sequence::bigint AS last_sequence"
                    ),
                    [run_id.to_string().into(), owner.to_string().into()],
                ),
            )
            .await
            .map_err(db_err)?
            else {
                return Ok(None);
            };
            let sequence: i64 = seq_row
                .try_get::<i64>("", "last_sequence")
                .or_else(|_| seq_row.try_get::<i32>("", "last_sequence").map(i64::from))
                .map_err(db_err)?;
            let row = crate::db::observe::query_one(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    format!(
                        "INSERT INTO ai_run_events (run_id, sequence, event_type, data) \
                         VALUES ($1::uuid, $2::bigint, $3, $4::jsonb) RETURNING {EVENT_COLS}"
                    ),
                    [
                        run_id.to_string().into(),
                        sequence.into(),
                        event_type.into(),
                        sjson(data),
                    ],
                ),
            )
            .await
            .map_err(db_err)?
            .ok_or_else(|| storage_err("event insert returned no row"))?;
            event_from(&row).map(Some)
        })
    })
    .await
}

/// Replay events strictly after `after_sequence` (SSE `Last-Event-ID` /
/// `after_sequence` contract), ordered ascending, bounded.
pub async fn events_after(
    registry: &DbRegistry,
    ctx: &TenantContext,
    run_id: Uuid,
    after_sequence: i64,
    limit: i64,
) -> Result<Vec<RunEvent>> {
    let owner = owner_uuid(ctx)?;
    let limit = limit.clamp(1, 1000);
    scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            let rows = crate::db::observe::query_all(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    format!(
                        "SELECT {EVENT_COLS_E} FROM ai_run_events e \
                         JOIN ai_runs r ON r.id = e.run_id \
                         JOIN ai_conversations c ON c.id = r.conversation_id \
                         WHERE e.run_id = $1::uuid AND c.owner_user_id = $2::uuid \
                         AND e.sequence > $3::bigint \
                         ORDER BY e.sequence ASC LIMIT $4::int"
                    ),
                    [
                        run_id.to_string().into(),
                        owner.to_string().into(),
                        after_sequence.into(),
                        limit.into(),
                    ],
                ),
            )
            .await
            .map_err(db_err)?;
            rows.iter().map(event_from).collect()
        })
    })
    .await
}

// ---------------------------------------------------------------------------
// Tool calls
// ---------------------------------------------------------------------------

pub async fn create_tool_call(
    registry: &DbRegistry,
    ctx: &TenantContext,
    run_id: Uuid,
    name: &str,
    provider_call_id: Option<String>,
    arguments: Value,
) -> Result<ToolCallRow> {
    let owner = owner_uuid(ctx)?;
    let id = Uuid::new_v4();
    let name = name.to_string();
    scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            let row = crate::db::observe::query_one(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    format!(
                        "INSERT INTO ai_tool_calls \
                         (id, run_id, name, provider_call_id, arguments, status) \
                         SELECT $1::uuid, r.id, $2, $3, $4::jsonb, 'running' \
                         FROM ai_runs r JOIN ai_conversations c ON c.id = r.conversation_id \
                         WHERE r.id = $5::uuid AND c.owner_user_id = $6::uuid \
                         RETURNING {TOOL_CALL_COLS}"
                    ),
                    [
                        id.to_string().into(),
                        name.into(),
                        provider_call_id.into(),
                        sjson(arguments),
                        run_id.to_string().into(),
                        owner.to_string().into(),
                    ],
                ),
            )
            .await
            .map_err(db_err)?
            .ok_or_else(|| not_found(format!("run {run_id}")))?;
            tool_call_from(&row)
        })
    })
    .await
}

/// Fetch one tool-call row (owner-scoped via its run's conversation).
pub async fn get_tool_call(
    registry: &DbRegistry,
    ctx: &TenantContext,
    tool_call_id: Uuid,
) -> Result<ToolCallRow> {
    let owner = owner_uuid(ctx)?;
    scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            let row = crate::db::observe::query_one(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    format!(
                        "SELECT {TOOL_CALL_COLS} FROM ai_tool_calls t \
                         WHERE t.id = $1::uuid \
                         AND t.run_id IN (SELECT r.id FROM ai_runs r \
                             JOIN ai_conversations c ON c.id = r.conversation_id \
                             WHERE c.owner_user_id = $2::uuid)"
                    ),
                    [tool_call_id.to_string().into(), owner.to_string().into()],
                ),
            )
            .await
            .map_err(db_err)?;
            row.map(|r| tool_call_from(&r))
                .transpose()?
                .ok_or_else(|| not_found(format!("tool call {tool_call_id}")))
        })
    })
    .await
}

/// Close out a tool call with its compact result / error code / audit ref.
pub async fn finish_tool_call(
    registry: &DbRegistry,
    ctx: &TenantContext,
    tool_call_id: Uuid,
    status: &str,
    result: Option<Value>,
    error_code: Option<&str>,
    audit_id: Option<Uuid>,
) -> Result<Option<ToolCallRow>> {
    let owner = owner_uuid(ctx)?;
    let status = status.to_string();
    let error_code = error_code.map(str::to_string);
    scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            let row = crate::db::observe::query_one(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    format!(
                        "UPDATE ai_tool_calls SET status = $1, result = $2::jsonb, \
                             error_code = $3, audit_id = $4::uuid, finished_at = NOW() \
                         WHERE id = $5::uuid \
                         AND run_id IN (SELECT r.id FROM ai_runs r \
                             JOIN ai_conversations c ON c.id = r.conversation_id \
                             WHERE c.owner_user_id = $6::uuid) \
                         RETURNING {TOOL_CALL_COLS}"
                    ),
                    [
                        status.into(),
                        result.map(sjson).unwrap_or(sea_orm::Value::String(None)),
                        error_code.into(),
                        audit_id.map(|u| u.to_string()).into(),
                        tool_call_id.to_string().into(),
                        owner.to_string().into(),
                    ],
                ),
            )
            .await
            .map_err(db_err)?;
            row.map(|r| tool_call_from(&r)).transpose()
        })
    })
    .await
}

// ---------------------------------------------------------------------------
// Write proposals — exactly-once via CAS on status='pending'
// ---------------------------------------------------------------------------

/// Fields for [`create_write_proposal`].
#[derive(Debug)]
pub struct NewProposal {
    pub tool_call_id: Uuid,
    pub tool: String,
    pub payload: Value,
    pub target: Option<Value>,
    pub expires_at: Option<DateTime<Utc>>,
}

pub async fn create_write_proposal(
    registry: &DbRegistry,
    ctx: &TenantContext,
    run_id: Uuid,
    new: NewProposal,
) -> Result<WriteProposal> {
    let owner = owner_uuid(ctx)?;
    let id = Uuid::new_v4();
    let NewProposal {
        tool_call_id,
        tool,
        payload,
        target,
        expires_at,
    } = new;
    scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            let row = crate::db::observe::query_one(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    format!(
                        "INSERT INTO ai_write_proposals \
                         (id, run_id, tool_call_id, tool, payload, target, \
                          proposed_by_user_id, expires_at) \
                         SELECT $1::uuid, r.id, $2::uuid, $3, $4::jsonb, $5::jsonb, \
                                c.owner_user_id, $6::timestamptz \
                         FROM ai_runs r JOIN ai_conversations c ON c.id = r.conversation_id \
                         WHERE r.id = $7::uuid AND c.owner_user_id = $8::uuid \
                         RETURNING {PROPOSAL_COLS}"
                    ),
                    [
                        id.to_string().into(),
                        tool_call_id.to_string().into(),
                        tool.into(),
                        sjson(payload),
                        target.map(sjson).unwrap_or(sea_orm::Value::String(None)),
                        expires_at.map(sval).unwrap_or(sea_orm::Value::String(None)),
                        run_id.to_string().into(),
                        owner.to_string().into(),
                    ],
                ),
            )
            .await
            .map_err(db_err)?
            .ok_or_else(|| not_found(format!("run {run_id}")))?;
            proposal_from(&row)
        })
    })
    .await
}

pub async fn get_proposal(
    registry: &DbRegistry,
    ctx: &TenantContext,
    proposal_id: Uuid,
) -> Result<WriteProposal> {
    let owner = owner_uuid(ctx)?;
    scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            let row = crate::db::observe::query_one(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    format!(
                        "SELECT {PROPOSAL_COLS_P} FROM ai_write_proposals p \
                         JOIN ai_runs r ON r.id = p.run_id \
                         JOIN ai_conversations c ON c.id = r.conversation_id \
                         WHERE p.id = $1::uuid AND c.owner_user_id = $2::uuid"
                    ),
                    [proposal_id.to_string().into(), owner.to_string().into()],
                ),
            )
            .await
            .map_err(db_err)?;
            row.map(|r| proposal_from(&r))
                .transpose()?
                .ok_or_else(|| not_found(format!("proposal {proposal_id}")))
        })
    })
    .await
}

/// The pending proposal on a run, if any (owner-scoped).
pub async fn pending_proposal_for_run(
    registry: &DbRegistry,
    ctx: &TenantContext,
    run_id: Uuid,
) -> Result<Option<WriteProposal>> {
    let owner = owner_uuid(ctx)?;
    scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            let row = crate::db::observe::query_one(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    format!(
                        "SELECT {PROPOSAL_COLS_P} FROM ai_write_proposals p \
                         JOIN ai_runs r ON r.id = p.run_id \
                         JOIN ai_conversations c ON c.id = r.conversation_id \
                         WHERE p.run_id = $1::uuid AND c.owner_user_id = $2::uuid \
                         AND p.status = 'pending' \
                         ORDER BY p.created_at DESC LIMIT 1"
                    ),
                    [run_id.to_string().into(), owner.to_string().into()],
                ),
            )
            .await
            .map_err(db_err)?;
            row.map(|r| proposal_from(&r)).transpose()
        })
    })
    .await
}

/// Compare-and-set resolve: `status` moves `pending → approved|rejected` in
/// exactly one transaction. `Ok(None)` means a concurrent resolver won (or
/// the proposal expired/resolved earlier) — the loser must NOT execute.
pub async fn resolve_proposal(
    registry: &DbRegistry,
    ctx: &TenantContext,
    proposal_id: Uuid,
    approve: bool,
) -> Result<Option<WriteProposal>> {
    let owner = owner_uuid(ctx)?;
    let next = if approve { "approved" } else { "rejected" };
    scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            let row = crate::db::observe::query_one(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    format!(
                        "UPDATE ai_write_proposals SET status = $1, resolved_by_user_id = $2::uuid, \
                             resolved_at = NOW(), updated_at = NOW() \
                         WHERE id = $3::uuid AND status = 'pending' \
                         AND (expires_at IS NULL OR expires_at > NOW()) \
                         AND run_id IN (SELECT r.id FROM ai_runs r \
                             JOIN ai_conversations c ON c.id = r.conversation_id \
                             WHERE c.owner_user_id = $2::uuid \
                             AND r.status = 'awaiting_approval') \
                         RETURNING {PROPOSAL_COLS}"
                    ),
                    [
                        next.into(),
                        owner.to_string().into(),
                        proposal_id.to_string().into(),
                    ],
                ),
            )
            .await
            .map_err(db_err)?;
            let won = row.map(|r| proposal_from(&r)).transpose()?;
            // An approved call still has to be made; a rejected one is over.
            if let Some(proposal) = won.as_ref().filter(|_| !approve) {
                let why = Some("rejected_by_user");
                end_held_calls(tx, &[proposal.tool_call_id], "denied", why).await?;
            }
            if won.is_none() {
                // CAS lost — opportunistically mark an expired proposal so a
                // later probe reads `expired`, not a stuck `pending`. The
                // owner predicate is NOT optional: without it a cross-owner
                // resolve could flip someone else's expired proposal.
                crate::db::observe::execute(
                    tx,
                    Statement::from_sql_and_values(
                        DbBackend::Postgres,
                        "UPDATE ai_write_proposals SET status = 'expired', updated_at = NOW() \
                         WHERE id = $1::uuid AND status = 'pending' \
                         AND expires_at IS NOT NULL AND expires_at <= NOW() \
                         AND run_id IN (SELECT r.id FROM ai_runs r \
                             JOIN ai_conversations c ON c.id = r.conversation_id \
                             WHERE c.owner_user_id = $2::uuid)",
                        [proposal_id.to_string().into(), owner.to_string().into()],
                    ),
                )
                .await
                .map_err(db_err)?;
            }
            Ok(won)
        })
    })
    .await
}

/// End the tool calls behind proposals that will not be executed now: each was
/// waiting for a person, or since they approved it for its execution. One that
/// was parked before parking marked it so is still `running`.
async fn end_held_calls(
    tx: &sea_orm::DatabaseTransaction,
    ids: &[Uuid],
    status: &str,
    error_code: Option<&str>,
) -> Result<()> {
    if ids.is_empty() {
        return Ok(());
    }
    let ids: Vec<String> = ids.iter().map(Uuid::to_string).collect();
    crate::db::observe::execute(
        tx,
        Statement::from_sql_and_values(
            DbBackend::Postgres,
            "UPDATE ai_tool_calls SET status = $2, error_code = $3, finished_at = NOW() \
             WHERE id = ANY($1::text[]::uuid[]) AND status IN ('awaiting_approval', 'running')",
            [
                ids.into(),
                status.into(),
                error_code.map(str::to_string).into(),
            ],
        ),
    )
    .await
    .map_err(db_err)?;
    Ok(())
}

/// Mark an approved proposal `executed`/`failed` after dispatch (still CAS).
pub async fn settle_proposal(
    registry: &DbRegistry,
    ctx: &TenantContext,
    proposal_id: Uuid,
    status: ProposalStatus,
    execution_audit_id: Option<Uuid>,
) -> Result<Option<WriteProposal>> {
    let owner = owner_uuid(ctx)?;
    scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            let row = crate::db::observe::query_one(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    format!(
                        "UPDATE ai_write_proposals SET status = $1, \
                             execution_audit_id = $2::uuid, updated_at = NOW() \
                         WHERE id = $3::uuid AND status = 'approved' \
                         AND run_id IN (SELECT r.id FROM ai_runs r \
                             JOIN ai_conversations c ON c.id = r.conversation_id \
                             WHERE c.owner_user_id = $4::uuid) \
                         RETURNING {PROPOSAL_COLS}"
                    ),
                    [
                        status.as_str().into(),
                        execution_audit_id.map(|u| u.to_string()).into(),
                        proposal_id.to_string().into(),
                        owner.to_string().into(),
                    ],
                ),
            )
            .await
            .map_err(db_err)?;
            let settled = row.map(|r| proposal_from(&r)).transpose()?;
            if let Some(p) = settled
                .as_ref()
                .filter(|_| status == ProposalStatus::Failed)
            {
                end_held_calls(tx, &[p.tool_call_id], "failed", Some("denied")).await?;
            }
            Ok(settled)
        })
    })
    .await
}

fn sjson(v: Value) -> sea_orm::Value {
    v.to_string().into()
}

fn sval(t: DateTime<Utc>) -> sea_orm::Value {
    t.to_rfc3339().into()
}

/// Message count for a conversation (owner-scoped) — drives the
/// rolling-summary threshold.
pub async fn message_count(
    registry: &DbRegistry,
    ctx: &TenantContext,
    conversation_id: Uuid,
) -> Result<i64> {
    let owner = owner_uuid(ctx)?;
    scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            let row = crate::db::observe::query_one(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    "SELECT COUNT(*)::bigint AS n FROM ai_messages m \
                     JOIN ai_conversations c ON c.id = m.conversation_id \
                     WHERE m.conversation_id = $1::uuid AND c.owner_user_id = $2::uuid",
                    [conversation_id.to_string().into(), owner.to_string().into()],
                ),
            )
            .await
            .map_err(db_err)?
            .ok_or_else(|| storage_err("count returned no row"))?;
            row.try_get::<i64>("", "n").map_err(db_err)
        })
    })
    .await
}

// ---------------------------------------------------------------------------
// Execution claims + receipts (P0 safety, wave 3)
// ---------------------------------------------------------------------------

/// What kind of effect a tool dispatch reaches — drives the recovery
/// disposition of a stranded 'dispatched' execution. Command-gate ledger
/// writes dedupe on `execution_id` inside the event store, so a replay is
/// provably idempotent ('gate'); other tenant-DB mutations can't prove a
/// mid-crash outcome ('internal'); provider-side effects stay ambiguous by
/// default ('external').
pub fn effect_kind_of(tool: &str) -> &'static str {
    match tool {
        "submit_journal_entry" | "post_taxed_entry" => "gate",
        // A reach write dispatches through the governed gate under the same
        // execution anchor, so a redispatch replays its receipts.
        name if crate::finance::copilot::reach::registry::is_reach_tool(name) => "gate",
        name => {
            match crate::copilot::tools::tool_specs()
                .iter()
                .find(|s| s.name == name)
                .map(|s| s.effect)
            {
                Some(ToolEffect::ExternalEffect) => "external",
                _ => "internal",
            }
        }
    }
}

/// Atomically claim execution of an APPROVED proposal: in ONE transaction
/// the proposal moves `approved → executing`, the run `awaiting_approval →
/// executing`, and the durable `ai_executions` receipt row is inserted
/// (`id = proposal_id` — the stable idempotency identity carried into the
/// domain layer). Every guard is in the CAS: proposal approved, unexpired,
/// run still parked on THIS approval, acting user owns the conversation.
/// `Ok(None)` means any guard failed (cancel landed, proposal expired,
/// another claimer won) — the caller must NOT dispatch.
pub async fn claim_execution(
    registry: &DbRegistry,
    ctx: &TenantContext,
    proposal_id: Uuid,
) -> Result<Option<(WriteProposal, Execution)>> {
    let owner = owner_uuid(ctx)?;
    scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            // Serialize against a committing cancel on the same key the
            // cancel path locks: the RUN id (the proposal's run).
            let run_row = crate::db::observe::query_one(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    "SELECT run_id::text AS run_id FROM ai_write_proposals \
                     WHERE id = $1::uuid",
                    [proposal_id.to_string().into()],
                ),
            )
            .await
            .map_err(db_err)?;
            let Some(run_row) = run_row else {
                return Ok(None);
            };
            let run_id: String = run_row.try_get("", "run_id").map_err(db_err)?;
            crate::db::observe::query_one(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    "SELECT pg_advisory_xact_lock(hashtextextended($1, 0))",
                    [run_id.clone().into()],
                ),
            )
            .await
            .map_err(db_err)?;
            let claimed = crate::db::observe::query_one(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    format!(
                        "UPDATE ai_write_proposals SET status = 'executing', \
                             execution_id = id, updated_at = NOW() \
                         WHERE id = $1::uuid AND status = 'approved' \
                         AND (expires_at IS NULL OR expires_at > NOW()) \
                         AND run_id IN (SELECT r.id FROM ai_runs r \
                             JOIN ai_conversations c ON c.id = r.conversation_id \
                             WHERE r.status = 'awaiting_approval' \
                             AND c.owner_user_id = $2::uuid) \
                         RETURNING {PROPOSAL_COLS}"
                    ),
                    [proposal_id.to_string().into(), owner.to_string().into()],
                ),
            )
            .await
            .map_err(db_err)?;
            let Some(proposal) = claimed.map(|r| proposal_from(&r)).transpose()? else {
                return Ok(None);
            };
            // The run moves with its proposal in the same commit — an
            // 'executing' run is never a plain-cancel source.
            crate::db::observe::execute(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    "UPDATE ai_runs SET status = 'executing', updated_at = NOW() \
                     WHERE id = $1::uuid AND status = 'awaiting_approval'",
                    [proposal.run_id.to_string().into()],
                ),
            )
            .await
            .map_err(db_err)?;
            crate::db::observe::execute(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    "UPDATE ai_tool_calls SET status = 'running' \
                     WHERE id = $1::uuid AND status = 'awaiting_approval'",
                    [proposal.tool_call_id.to_string().into()],
                ),
            )
            .await
            .map_err(db_err)?;
            let receipt = crate::db::observe::query_one(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    format!(
                        "INSERT INTO ai_executions \
                         (id, proposal_id, run_id, tool_call_id, tool, \
                          effect_kind, state, idempotency_key) \
                         VALUES ($1::uuid, $2::uuid, $3::uuid, $4::uuid, $5, \
                                 $6, 'dispatched', $7) \
                         RETURNING {EXECUTION_COLS}"
                    ),
                    [
                        proposal.id.to_string().into(),
                        proposal.id.to_string().into(),
                        proposal.run_id.to_string().into(),
                        proposal.tool_call_id.to_string().into(),
                        proposal.tool.clone().into(),
                        effect_kind_of(&proposal.tool).into(),
                        format!("proposal:{}", proposal.id).into(),
                    ],
                ),
            )
            .await
            .map_err(db_err)?
            .ok_or_else(|| storage_err("execution insert returned no row"))?;
            let execution = execution_from(&receipt)?;
            Ok(Some((proposal, execution)))
        })
    })
    .await
}

/// Fetch the execution receipt for a proposal (owner-scoped).
pub async fn get_execution(
    registry: &DbRegistry,
    ctx: &TenantContext,
    execution_id: Uuid,
) -> Result<Option<Execution>> {
    let owner = owner_uuid(ctx)?;
    scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            let row = crate::db::observe::query_one(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    format!(
                        "SELECT {EXECUTION_COLS} FROM ai_executions e \
                         WHERE e.id = $1::uuid AND e.run_id IN \
                         (SELECT r.id FROM ai_runs r JOIN ai_conversations c \
                             ON c.id = r.conversation_id \
                             WHERE c.owner_user_id = $2::uuid)"
                    ),
                    [execution_id.to_string().into(), owner.to_string().into()],
                ),
            )
            .await
            .map_err(db_err)?;
            row.map(|r| execution_from(&r)).transpose()
        })
    })
    .await
}

/// Everything a settled execution updated — for emit + resume decisions.
pub struct ExecutionSettle {
    pub execution: Execution,
    pub proposal: WriteProposal,
    pub run: Run,
    /// Terminal event committed in the same tx when the settle itself made
    /// the run terminal (honored cancellation request, or an ambiguous
    /// outcome that cannot safely resume).
    pub terminal_event: Option<RunEvent>,
    /// `false` when the settle was already fully applied before this call —
    /// an idempotent replay that must not re-emit events or re-resume.
    pub fresh: bool,
}

/// Commit the execution outcome atomically: receipt → settled state,
/// proposal → its matching lifecycle state, the tool-call row → its final
/// status, and the run → terminal IF a cancellation was requested while the
/// write was in flight or the outcome is `ambiguous` (unprovable external
/// effect — the run must not silently resume).
///
/// CAS on `ai_executions.state='dispatched'` means exactly one settler ever
/// wins — a retried settle returns `Ok(None)`.
#[allow(clippy::too_many_arguments)]
pub async fn record_execution(
    registry: &DbRegistry,
    ctx: &TenantContext,
    execution_id: Uuid,
    state: &str,
    result: Option<Value>,
    audit_id: Option<Uuid>,
    error: Option<Value>,
    tool_call_status: &str,
) -> Result<Option<ExecutionSettle>> {
    let owner = owner_uuid(ctx)?;
    let state = state.to_string();
    let tool_call_status = tool_call_status.to_string();
    let proposal_status = match state.as_str() {
        "committed" => ProposalStatus::Executed,
        "ambiguous" => ProposalStatus::ExecutionUnknown,
        _ => ProposalStatus::Failed,
    };
    scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            let exec_row = crate::db::observe::query_one(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    format!(
                        "UPDATE ai_executions SET state = $2, completed_at = NOW(), \
                             result = $3::jsonb, audit_id = $4::uuid, error = $5::jsonb, \
                             attempt_count = attempt_count + 1, updated_at = NOW() \
                         WHERE id = $1::uuid AND state = 'dispatched' \
                         AND run_id IN (SELECT r.id FROM ai_runs r \
                             JOIN ai_conversations c ON c.id = r.conversation_id \
                             WHERE c.owner_user_id = $6::uuid) \
                         RETURNING {EXECUTION_COLS}"
                    ),
                    [
                        execution_id.to_string().into(),
                        state.clone().into(),
                        result.clone().map(sjson).unwrap_or(sea_orm::Value::String(None)),
                        audit_id.map(|u| u.to_string()).into(),
                        error.clone().map(sjson).unwrap_or(sea_orm::Value::String(None)),
                        owner.to_string().into(),
                    ],
                ),
            )
            .await
            .map_err(db_err)?;
            // CAS miss: either another settle won with a different outcome
            // (return None) or this exact outcome was already recorded and
            // its follow-up fix-ups were lost — replay them (fresh=false).
            let (execution, mut fresh) = match exec_row
                .map(|r| execution_from(&r))
                .transpose()?
            {
                Some(execution) => (execution, true),
                None => {
                    let row = crate::db::observe::query_one(
                        tx,
                        Statement::from_sql_and_values(
                            DbBackend::Postgres,
                            format!(
                                "SELECT {EXECUTION_COLS} FROM ai_executions                                  WHERE id = $1::uuid AND run_id IN (SELECT r.id FROM ai_runs r                                      JOIN ai_conversations c ON c.id = r.conversation_id                                      WHERE c.owner_user_id = $2::uuid)"
                            ),
                            [execution_id.to_string().into(), owner.to_string().into()],
                        ),
                    )
                    .await
                    .map_err(db_err)?;
                    let Some(row) = row else { return Ok(None) };
                    let stored = execution_from(&row)?;
                    if stored.state == state {
                        (stored, false)
                    } else {
                        return Ok(None);
                    }
                }
            };
            let prop_row = crate::db::observe::query_one(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    format!(
                        "UPDATE ai_write_proposals SET status = $1, \
                             execution_audit_id = $2::uuid, updated_at = NOW() \
                         WHERE id = $3::uuid AND status = 'executing' \
                         RETURNING {PROPOSAL_COLS}"
                    ),
                    [
                        proposal_status.as_str().into(),
                        audit_id.map(|u| u.to_string()).into(),
                        execution.proposal_id.to_string().into(),
                    ],
                ),
            )
            .await
            .map_err(db_err)?;
            if prop_row.is_some() {
                // The receipt was durable but its proposal fix-up never
                // committed — this call performs the settle, so events and
                // the resume are still owed.
                fresh = true;
            }
            let Some(proposal) = prop_row.map(|r| proposal_from(&r)).transpose()? else {
                // The execution row recorded this outcome but the proposal
                // is already settled — the earlier settle committed whole;
                // nothing is owed (events were emitted then).
                let row = crate::db::observe::query_one(
                    tx,
                    Statement::from_sql_and_values(
                        DbBackend::Postgres,
                        format!("SELECT {PROPOSAL_COLS} FROM ai_write_proposals WHERE id = $1::uuid"),
                        [execution.proposal_id.to_string().into()],
                    ),
                )
                .await
                .map_err(db_err)?
                .ok_or_else(|| storage_err(format!("proposal {} vanished", execution.proposal_id)))?;
                let settled_proposal = proposal_from(&row)?;
                if settled_proposal.status != proposal_status {
                    return Err(storage_err(format!(
                        "settled execution {execution_id} but proposal is {}",
                        settled_proposal.status.as_str()
                    )));
                }
                let run_row = crate::db::observe::query_one(
                    tx,
                    Statement::from_sql_and_values(
                        DbBackend::Postgres,
                        format!("SELECT {RUN_COLS} FROM ai_runs WHERE id = $1::uuid"),
                        [execution.run_id.to_string().into()],
                    ),
                )
                .await
                .map_err(db_err)?
                .ok_or_else(|| storage_err(format!("run {} vanished", execution.run_id)))?;
                return Ok(Some(ExecutionSettle {
                    execution,
                    proposal: settled_proposal,
                    run: run_from(&run_row)?,
                    terminal_event: None,
                    fresh: false,
                }));
            };
            crate::db::observe::execute(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    "UPDATE ai_tool_calls SET status = $1, result = $2::jsonb, \
                         error_code = $3, audit_id = $4::uuid, finished_at = NOW() \
                     WHERE id = $5::uuid",
                    [
                        tool_call_status.clone().into(),
                        result.map(sjson).unwrap_or(sea_orm::Value::String(None)),
                        error
                            .as_ref()
                            .and_then(|e| e.get("code").and_then(|c| c.as_str().map(String::from)))
                            .into(),
                        audit_id.map(|u| u.to_string()).into(),
                        execution.tool_call_id.to_string().into(),
                    ],
                ),
            )
            .await
            .map_err(db_err)?;
            // Terminal transitions honor the write's own truth: an honored
            // cancellation or an ambiguous outcome ends the run in the SAME
            // commit as the receipt — state and its terminal event can never
            // diverge across a crash.
            let run_row = crate::db::observe::query_one(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    format!(
                        "UPDATE ai_runs SET \
                             status = CASE \
                                 WHEN $2 = 'ambiguous' THEN 'failed' \
                                 WHEN cancellation_requested_at IS NOT NULL THEN 'cancelled' \
                                 ELSE status END, \
                             error = CASE WHEN $2 = 'ambiguous' \
                                 THEN $3::jsonb ELSE error END, \
                             finished_at = CASE WHEN $2 = 'ambiguous' \
                                 OR cancellation_requested_at IS NOT NULL \
                                 THEN NOW() ELSE finished_at END, \
                             last_sequence = last_sequence + CASE \
                                 WHEN $2 = 'ambiguous' \
                                 OR cancellation_requested_at IS NOT NULL \
                                 THEN 1 ELSE 0 END, \
                             updated_at = NOW() \
                         WHERE id = $1::uuid AND status = 'executing' \
                         RETURNING {RUN_COLS}"
                    ),
                    [
                        execution.run_id.to_string().into(),
                        state.clone().into(),
                        sjson(json!({"code": error_code::EXECUTION_UNKNOWN})),
                    ],
                ),
            )
            .await
            .map_err(db_err)?;
            let mut transitioned = true;
            let run = match run_row.map(|r| run_from(&r)).transpose()? {
                Some(run) => run,
                // A cancel committed between claim and settle — the receipt
                // still settled above (same tx); the run's terminal event
                // already exists, so nothing more is owed here.
                None => {
                    transitioned = false;
                    let row = crate::db::observe::query_one(
                        tx,
                        Statement::from_sql_and_values(
                            DbBackend::Postgres,
                            format!("SELECT {RUN_COLS} FROM ai_runs WHERE id = $1::uuid"),
                            [execution.run_id.to_string().into()],
                        ),
                    )
                    .await
                    .map_err(db_err)?
                    .ok_or_else(|| storage_err(format!("run {} vanished", execution.run_id)))?;
                    run_from(&row)?
                }
            };
            let terminal_event = if run.status.is_terminal() && transitioned {
                let (event_type, data) = if run.status == RunStatus::Cancelled {
                    (
                        event::RUN_CANCELLED,
                        json!({"reason": "cancellation_requested"}),
                    )
                } else {
                    (
                        event::RUN_FAILED,
                        json!({"code": error_code::EXECUTION_UNKNOWN,
                               "message": "effect outcome could not be proven"}),
                    )
                };
                let ev_row = crate::db::observe::query_one(
                    tx,
                    Statement::from_sql_and_values(
                        DbBackend::Postgres,
                        format!(
                            "INSERT INTO ai_run_events (run_id, sequence, event_type, data) \
                             VALUES ($1::uuid, $2::bigint, $3, $4::jsonb) RETURNING {EVENT_COLS}"
                        ),
                        [
                            run.id.to_string().into(),
                            run.last_sequence.into(),
                            event_type.into(),
                            sjson(data),
                        ],
                    ),
                )
                .await
                .map_err(db_err)?
                .ok_or_else(|| storage_err("terminal event insert returned no row"))?;
                Some(event_from(&ev_row)?)
            } else {
                None
            };
            Ok(Some(ExecutionSettle {
                execution,
                proposal,
                run,
                terminal_event,
                fresh,
            }))
        })
    })
    .await
}

/// What `cancel_run` decided — the API maps this onto 200 vs 409.
#[derive(Debug)]
pub enum CancelOutcome {
    /// Run (and any staged proposals) is cancelled; carries the terminal
    /// `run.cancelled` event committed atomically.
    Cancelled(Run, RunEvent),
    /// An approved write is dispatching — the run cannot be reported
    /// cancelled while the effect may be in flight. `cancellation_requested_at`
    /// is recorded (with a durable `run.cancellation_requested` event);
    /// the settle path honors it once the receipt lands.
    WriteInProgress(Run, RunEvent),
    /// Run absent/foreign/already terminal (idempotent cancel).
    NotFound,
}

/// Cancel a live run — or flag it when an approved write is in flight.
///
/// * queued/running/awaiting_approval → `cancelled` (+ stale staged
///   proposals + terminal event) in one tx, exactly as before.
/// * `executing` → `cancellation_requested_at` + `run.cancellation_requested`
///   event in one tx — the dispatch owns the outcome; claiming "cancelled"
///   here would lie about a possibly-committed write.
pub async fn cancel_run(
    registry: &DbRegistry,
    ctx: &TenantContext,
    run_id: Uuid,
) -> Result<CancelOutcome> {
    cancel_run_with_reason(registry, ctx, run_id, "cancelled").await
}

/// [`cancel_run`] recording why on the terminal `run.cancelled` event: the
/// worker lane cancels a trigger run whose trigger was turned off, with the
/// reason `trigger_disabled`.
pub async fn cancel_run_with_reason(
    registry: &DbRegistry,
    ctx: &TenantContext,
    run_id: Uuid,
    reason: &str,
) -> Result<CancelOutcome> {
    let owner = owner_uuid(ctx)?;
    let reason = reason.to_string();
    let from_states: Vec<String> = RunStatus::cancellable()
        .iter()
        .map(|s| s.as_str().to_string())
        .collect();
    scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            // Serialize against the dispatch critical section: claim/settle
            // take the same xact advisory lock inside their transactions.
            crate::db::observe::query_one(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    "SELECT pg_advisory_xact_lock(hashtextextended($1, 0))",
                    [run_id.to_string().into()],
                ),
            )
            .await
            .map_err(db_err)?;
            // An 'executing' run with NO live dispatch (every receipt
            // settled) is parked between settle and resume — safe to cancel
            // outright. A 'dispatched' receipt means the effect may be in
            // flight: flag the intent; the settle path honors it — never
            // report a possibly-committed write as cancelled.
            let in_flight = crate::db::observe::query_one(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    "SELECT 1 AS one FROM ai_executions \
                     WHERE run_id = $1::uuid AND state = 'dispatched' LIMIT 1",
                    [run_id.to_string().into()],
                ),
            )
            .await
            .map_err(db_err)?;
            if in_flight.is_some() {
                let flagged = crate::db::observe::query_one(
                    tx,
                    Statement::from_sql_and_values(
                        DbBackend::Postgres,
                        format!(
                            "UPDATE ai_runs SET cancellation_requested_at = NOW(), \
                             updated_at = NOW(), last_sequence = last_sequence + 1 \
                         WHERE id = $1::uuid AND status = 'executing' \
                         AND conversation_id IN (SELECT id FROM ai_conversations \
                             WHERE owner_user_id = $2::uuid) \
                         RETURNING {RUN_COLS}"
                        ),
                        [run_id.to_string().into(), owner.to_string().into()],
                    ),
                )
                .await
                .map_err(db_err)?;
                if let Some(row) = flagged {
                    let run = run_from(&row)?;
                    let ev_row = crate::db::observe::query_one(
                        tx,
                        Statement::from_sql_and_values(
                            DbBackend::Postgres,
                            format!(
                                "INSERT INTO ai_run_events (run_id, sequence, event_type, data) \
                                 VALUES ($1::uuid, $2::bigint, $3, $4::jsonb) RETURNING {EVENT_COLS}"
                            ),
                            [
                                run.id.to_string().into(),
                                run.last_sequence.into(),
                                event::CANCELLATION_REQUESTED.into(),
                                sjson(json!({"reason": "write_in_progress"})),
                            ],
                        ),
                    )
                    .await
                    .map_err(db_err)?
                    .ok_or_else(|| storage_err("cancel-request event insert returned no row"))?;
                    let event = event_from(&ev_row)?;
                    return Ok(CancelOutcome::WriteInProgress(run, event));
                }
                // Settle committed between the check and the flag update —
                // fall through to the plain cancel.
            }
            let row = crate::db::observe::query_one(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    format!(
                        "UPDATE ai_runs SET status = 'cancelled', updated_at = NOW(), \
                             finished_at = NOW(), last_sequence = last_sequence + 1 \
                         WHERE id = $1::uuid \
                         AND (status = ANY($2::varchar[]) OR status = 'executing') \
                         AND conversation_id IN (SELECT id FROM ai_conversations \
                             WHERE owner_user_id = $3::uuid) \
                         RETURNING {RUN_COLS}"
                    ),
                    [
                        run_id.to_string().into(),
                        from_states.into(),
                        owner.to_string().into(),
                    ],
                ),
            )
            .await
            .map_err(db_err)?;
            let Some(run) = row.map(|r| run_from(&r)).transpose()? else {
                return Ok(CancelOutcome::NotFound);
            };
            // Stale only proposals that never reached execution — an
            // 'executing' proposal belongs to an in-flight write whose
            // outcome the receipt layer owns.
            let stale = crate::db::observe::query_all(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    format!(
                        "UPDATE ai_write_proposals SET status = 'stale', updated_at = NOW() \
                         WHERE run_id = $1::uuid AND status IN ('pending', 'approved') \
                         RETURNING {PROPOSAL_COLS}"
                    ),
                    [run_id.to_string().into()],
                ),
            )
            .await
            .map_err(db_err)?;
            let held = stale
                .iter()
                .map(|r| proposal_from(r).map(|p| p.tool_call_id))
                .collect::<Result<Vec<_>>>()?;
            end_held_calls(tx, &held, "cancelled", None).await?;
            // A cancelled run accepts no answer from its device.
            crate::db::observe::execute(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    "UPDATE ai_client_calls SET state = 'cancelled', updated_at = NOW() \
                     WHERE run_id = $1::uuid AND state IN ('pending', 'approved')",
                    [run_id.to_string().into()],
                ),
            )
            .await
            .map_err(db_err)?;
            let ev_row = crate::db::observe::query_one(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    format!(
                        "INSERT INTO ai_run_events (run_id, sequence, event_type, data) \
                         VALUES ($1::uuid, $2::bigint, $3, $4::jsonb) RETURNING {EVENT_COLS}"
                    ),
                    [
                        run_id.to_string().into(),
                        run.last_sequence.into(),
                        event::RUN_CANCELLED.into(),
                        sjson(json!({"reason": reason})),
                    ],
                ),
            )
            .await
            .map_err(db_err)?
            .ok_or_else(|| storage_err("cancel event insert returned no row"))?;
            let event = event_from(&ev_row)?;
            Ok(CancelOutcome::Cancelled(run, event))
        })
    })
    .await
}

// ---------------------------------------------------------------------------
// Atomic lifecycle transitions (P0: state + its authoritative event share
// one commit — nothing can crash between them and contradict the journal)
// ---------------------------------------------------------------------------

/// One write-proposal staging bundle — everything the run's model turn must
/// persist before it may park on `awaiting_approval`.
pub struct StageProposal {
    /// Already-created ai_tool_calls row (status 'running' → updated in-tx
    /// to 'awaiting_approval').
    pub tool_call_id: Uuid,
    pub tool: String,
    pub payload: Value,
    /// Provider-visible assistant tool_call turn — replay needs it verbatim.
    pub assistant_message: NewMessage,
    pub target: Option<Value>,
    pub expires_at: DateTime<Utc>,
    /// Calls the model emitted AFTER the write call in the same turn —
    /// never dispatched once the run parks. Their denied rows + transcript
    /// messages + denied events commit atomically with the park, so a resume
    /// always replays a balanced call/result history.
    pub skipped: Vec<SkippedCall>,
}

pub struct SkippedCall {
    pub tool_call_id: Uuid,
    pub name: String,
    pub provider_call_id: Option<String>,
    pub arguments: Value,
    pub assistant_message: NewMessage,
    pub denied_result_message: NewMessage,
}

/// What a successful staging commit produced — the runner publishes these
/// events to live subscribers; they already carry their sequences.
pub struct Parked {
    pub run: Run,
    pub proposal: WriteProposal,
    /// approval_required, then any skipped-call denied events, then
    /// run.awaiting_approval — in committed sequence order.
    pub events: Vec<RunEvent>,
}

/// Stage a write proposal atomically (P0 §K): the run CAS
/// `running → awaiting_approval`, the tool-call row (status
/// `awaiting_approval`), the provider-visible assistant tool_call message,
/// the proposal row, and BOTH lifecycle events
/// (`tool.approval_required` + `run.awaiting_approval`) commit together.
///
/// A crash therefore cannot leave a pending proposal on a still-running
/// run, an awaiting run with no proposal, or an approval event whose
/// proposal never resolvable. `Ok(None)` means the CAS lost — a cancel (or
/// terminal transition) won during inference and NOTHING was staged.
#[allow(clippy::too_many_arguments)]
pub async fn park_run_with_proposal(
    registry: &DbRegistry,
    ctx: &TenantContext,
    run_id: Uuid,
    conversation_id: Uuid,
    stage: StageProposal,
) -> Result<Option<Parked>> {
    let owner = owner_uuid(ctx)?;
    scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            let skipped_n = stage.skipped.len() as i64;
            // CAS FIRST: if the run left `running` (cancel won during
            // inference), nothing below may persist — no proposal, no
            // approval events, no parked state.
            let run_row = crate::db::observe::query_one(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    format!(
                        "UPDATE ai_runs SET status = 'awaiting_approval', \
                             updated_at = NOW(), \
                             last_sequence = last_sequence + 2 + $3::bigint \
                         WHERE id = $1::uuid AND status = 'running' \
                         AND conversation_id IN (SELECT id FROM ai_conversations \
                             WHERE owner_user_id = $2::uuid) \
                         RETURNING {RUN_COLS}"
                    ),
                    [
                        run_id.to_string().into(),
                        owner.to_string().into(),
                        skipped_n.into(),
                    ],
                ),
            )
            .await
            .map_err(db_err)?;
            let Some(run) = run_row.map(|r| run_from(&r)).transpose()? else {
                return Ok(None);
            };
            let StageProposal {
                tool_call_id,
                tool,
                payload,
                assistant_message,
                target,
                expires_at,
                skipped,
            } = stage;
            // A reach write carries a readable preview in its target; the
            // approval event carries it so the card never has to show raw JSON.
            let preview = target.as_ref().and_then(|t| t.get("preview")).cloned();
            // The write call's ai_tool_calls row already exists (status
            // 'running' from the shared tool-started bookkeeping) — update
            // it in-tx so the parked set commits atomically.
            crate::db::observe::execute(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    "UPDATE ai_tool_calls SET status = 'awaiting_approval' \
                     WHERE id = $1::uuid AND status = 'running'",
                    [tool_call_id.to_string().into()],
                ),
            )
            .await
            .map_err(db_err)?;
            insert_message_tx(tx, conversation_id, &assistant_message).await?;
            let proposal_row = crate::db::observe::query_one(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    format!(
                        "INSERT INTO ai_write_proposals \
                         (id, run_id, tool_call_id, tool, payload, target, \
                          proposed_by_user_id, expires_at) \
                         VALUES ($1::uuid, $2::uuid, $3::uuid, $4, $5::jsonb, \
                                 $6::jsonb, $7::uuid, $8::timestamptz) \
                         RETURNING {PROPOSAL_COLS}"
                    ),
                    [
                        Uuid::new_v4().to_string().into(),
                        run_id.to_string().into(),
                        tool_call_id.to_string().into(),
                        tool.clone().into(),
                        sjson(payload),
                        target.map(sjson).unwrap_or(sea_orm::Value::String(None)),
                        owner.to_string().into(),
                        sval(expires_at),
                    ],
                ),
            )
            .await
            .map_err(db_err)?
            .ok_or_else(|| storage_err("proposal insert returned no row"))?;
            let proposal = proposal_from(&proposal_row)?;
            let mut events = Vec::with_capacity(skipped.len() + 2);
            let mut seq = run.last_sequence - skipped_n - 1;
            events.push(
                insert_event_tx(
                    tx,
                    run_id,
                    seq,
                    event::APPROVAL_REQUIRED,
                    json!({"proposal_id": proposal.id, "tool": tool,
                           "tool_call_id": tool_call_id, "preview": preview}),
                )
                .await?,
            );
            for skipped_call in &skipped {
                insert_message_tx(tx, conversation_id, &skipped_call.assistant_message).await?;
            }
            for skipped_call in skipped {
                seq += 1;
                crate::db::observe::execute(
                    tx,
                    Statement::from_sql_and_values(
                        DbBackend::Postgres,
                        "INSERT INTO ai_tool_calls \
                         (id, run_id, name, provider_call_id, arguments, status, \
                          result, error_code, finished_at) \
                         VALUES ($1::uuid, $2::uuid, $3, $4, $5::jsonb, 'denied', \
                                 $6::jsonb, 'tool_denied', NOW())",
                        [
                            skipped_call.tool_call_id.to_string().into(),
                            run_id.to_string().into(),
                            skipped_call.name.clone().into(),
                            skipped_call.provider_call_id.clone().into(),
                            sjson(skipped_call.arguments),
                            sjson(json!({
                                "error": "skipped_pending_approval",
                                "detail": "run parked for write approval before this call was dispatched",
                            })),
                        ],
                    ),
                )
                .await
                .map_err(db_err)?;
                insert_message_tx(tx, conversation_id, &skipped_call.denied_result_message)
                    .await?;
                events.push(
                    insert_event_tx(
                        tx,
                        run_id,
                        seq,
                        event::TOOL_DENIED,
                        json!({"tool_call_id": skipped_call.tool_call_id,
                               "name": skipped_call.name,
                               "reason": "skipped_pending_approval"}),
                    )
                    .await?,
                );
            }
            seq += 1;
            debug_assert_eq!(seq, run.last_sequence);
            events.push(
                insert_event_tx(
                    tx,
                    run_id,
                    run.last_sequence,
                    event::RUN_AWAITING,
                    json!({"proposal_id": proposal.id}),
                )
                .await?,
            );
            Ok(Some(Parked {
                run,
                proposal,
                events,
            }))
        })
    })
    .await
}

/// Terminal completion atomically: the assistant message row, the
/// `running|queued|executing|awaiting_approval → completed` CAS, and BOTH
/// `message.completed` + `run.completed` events commit together
/// (P0 §I). `Ok(None)` — a terminal transition won during inference —
/// means neither the message nor any event landed.
pub async fn complete_run_with_message_and_events(
    registry: &DbRegistry,
    ctx: &TenantContext,
    run_id: Uuid,
    conversation_id: Uuid,
    new: NewMessage,
) -> Result<Option<(Message, Run, RunEvent, RunEvent)>> {
    let owner = owner_uuid(ctx)?;
    let from_states: Vec<String> = RunStatus::live()
        .iter()
        .map(|s| s.as_str().to_string())
        .collect();
    scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            let run_row = crate::db::observe::query_one(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    format!(
                        "UPDATE ai_runs SET status = 'completed', \
                             finished_at = NOW(), updated_at = NOW(), \
                             last_sequence = last_sequence + 2 \
                         WHERE id = $1::uuid AND status = ANY($2::varchar[]) \
                         AND conversation_id IN (SELECT id FROM ai_conversations \
                             WHERE owner_user_id = $3::uuid) \
                         RETURNING {RUN_COLS}"
                    ),
                    [
                        run_id.to_string().into(),
                        from_states.into(),
                        owner.to_string().into(),
                    ],
                ),
            )
            .await
            .map_err(db_err)?;
            let Some(run) = run_row.map(|r| run_from(&r)).transpose()? else {
                return Ok(None);
            };
            let message = insert_message_tx(tx, conversation_id, &new).await?;
            let message_event = insert_event_tx(
                tx,
                run_id,
                run.last_sequence - 1,
                event::MESSAGE_COMPLETED,
                json!({"message_id": message.id, "run_id": run_id}),
            )
            .await?;
            let completed_event = insert_event_tx(
                tx,
                run_id,
                run.last_sequence,
                event::RUN_COMPLETED,
                json!({}),
            )
            .await?;
            Ok(Some((message, run, message_event, completed_event)))
        })
    })
    .await
}

/// Fail a live run atomically: status + structured error + the `run.failed`
/// event commit together (P0 §I). Returns `Ok(None)` when the run was
/// already terminal — the losing side of a cancel/fail race emits NOTHING,
/// so a cancelled run can never receive a later `run.failed`.
pub async fn fail_run_with_event(
    registry: &DbRegistry,
    ctx: &TenantContext,
    run_id: Uuid,
    code: &str,
    message: impl Into<String>,
) -> Result<Option<(Run, RunEvent)>> {
    fail_run_fenced(registry, ctx, run_id, code, message.into(), None).await
}

/// Fail a run a worker segment left stranded: still `queued` or `running`
/// when the segment's execution returned, with no `run.resumed` event after
/// `segment_start_sequence`. A person can approve the parked write between the
/// segment's park commit and this call; that resume moves the run to `running`
/// and queues its continuation job in one transaction, so the run is then not
/// stranded and the continuation, not this segment, owns it. The status, the
/// resume check and the failure are one statement, so a resume either commits
/// before it (the run is left alone) or finds the run already failed. Returns
/// `Ok(None)` when the run was left as it is.
pub async fn fail_stranded_run_with_event(
    registry: &DbRegistry,
    ctx: &TenantContext,
    run_id: Uuid,
    segment_start_sequence: i64,
    code: &str,
    message: impl Into<String>,
) -> Result<Option<(Run, RunEvent)>> {
    fail_run_fenced(
        registry,
        ctx,
        run_id,
        code,
        message.into(),
        Some(segment_start_sequence),
    )
    .await
}

async fn fail_run_fenced(
    registry: &DbRegistry,
    ctx: &TenantContext,
    run_id: Uuid,
    code: &str,
    message: String,
    stranded_since: Option<i64>,
) -> Result<Option<(Run, RunEvent)>> {
    let owner = owner_uuid(ctx)?;
    let code = code.to_string();
    let from_states: Vec<String> = match stranded_since {
        Some(_) => vec![
            RunStatus::Queued.as_str().to_string(),
            RunStatus::Running.as_str().to_string(),
        ],
        None => RunStatus::live()
            .iter()
            .map(|s| s.as_str().to_string())
            .collect(),
    };
    let error = json!({"code": code.clone(), "message": message});
    scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            let run_row = crate::db::observe::query_one(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    format!(
                        "UPDATE ai_runs SET status = 'failed', error = $2::jsonb, \
                             finished_at = NOW(), updated_at = NOW(), \
                             last_sequence = last_sequence + 1 \
                         WHERE id = $1::uuid AND status = ANY($3::varchar[]) \
                         AND conversation_id IN (SELECT id FROM ai_conversations \
                             WHERE owner_user_id = $4::uuid) \
                         AND ($5::bigint IS NULL OR NOT EXISTS ( \
                             SELECT 1 FROM ai_run_events \
                             WHERE run_id = $1::uuid AND event_type = '{}' \
                               AND sequence > $5::bigint)) \
                         RETURNING {RUN_COLS}",
                        event::RUN_RESUMED
                    ),
                    [
                        run_id.to_string().into(),
                        sjson(error.clone()),
                        from_states.into(),
                        owner.to_string().into(),
                        stranded_since.into(),
                    ],
                ),
            )
            .await
            .map_err(db_err)?;
            let Some(run) = run_row.map(|r| run_from(&r)).transpose()? else {
                return Ok(None);
            };
            let event = insert_event_tx(
                tx,
                run_id,
                run.last_sequence,
                event::RUN_FAILED,
                json!({"code": code.clone(), "message": error["message"].clone()}),
            )
            .await?;
            Ok(Some((run, event)))
        })
    })
    .await
}

/// Time a chat run has for each model segment. Waiting for a person, or for
/// their device, is not counted: a parked run gets this again when it resumes.
pub(super) const CHAT_SEGMENT_SECS: i64 = 300;

/// `SET` clause for leaving an approval wait. A trigger run is left alone: the
/// worker lane restarts its clock when it claims the continuation job.
fn restart_chat_clock() -> String {
    format!(
        "deadline = CASE WHEN origin = 'chat' \
         THEN NOW() + INTERVAL '{CHAT_SEGMENT_SECS} seconds' ELSE deadline END"
    )
}

/// What `resume_run_with_tool_result` decided.
pub enum ResumeOutcome {
    /// Run is `running` again; carries the committed `run.resumed` event and
    /// how it continues: spawned by the caller (chat) or already enqueued as an
    /// `agent.run` job in the same commit (trigger).
    Resumed(Run, RunEvent, Dispatch),
    /// The run was already terminal (cancel/fail won first) — nothing was
    /// persisted; the tool result must NOT be replayed to the model.
    Terminal,
    /// A cancellation was requested while the write executed — honored by
    /// the caller via the cancel path instead of a resume.
    CancelRequested(Run),
}

/// Resume a parked run atomically: CAS
/// `awaiting_approval | executing → running`, persist the provider-visible
/// tool_result message, and commit the `run.resumed` event — one tx
/// (P0 §I/§J). The transcript row is part of the same commit, so the model
/// can never observe a resume without its tool result being replayable. For a
/// trigger run the continuation `agent.run` job commits in the same
/// transaction (`event` decides how, through `dispatch::route`), so a resumed
/// trigger run can never exist without the job that will run it. A chat run
/// gets a new deadline here. A trigger run's is NOT touched: the worker lane
/// resets it when it claims the job, because a reset made now would still
/// expire while the job queues.
pub async fn resume_run_with_tool_result(
    registry: &DbRegistry,
    ctx: &TenantContext,
    run_id: Uuid,
    conversation_id: Uuid,
    tool_result_message: NewMessage,
    event: dispatch::Event,
) -> Result<ResumeOutcome> {
    let owner = owner_uuid(ctx)?;
    let tenant = tenant_uuid(ctx)?;
    scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            let run_row = crate::db::observe::query_one(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    format!(
                        "UPDATE ai_runs SET status = 'running', updated_at = NOW(), \
                             last_sequence = last_sequence + 1, {clock} \
                         WHERE id = $1::uuid \
                         AND status IN ('awaiting_approval', 'executing') \
                         AND cancellation_requested_at IS NULL \
                         AND conversation_id IN (SELECT id FROM ai_conversations \
                             WHERE owner_user_id = $2::uuid) \
                         RETURNING {RUN_COLS}",
                        clock = restart_chat_clock()
                    ),
                    [run_id.to_string().into(), owner.to_string().into()],
                ),
            )
            .await
            .map_err(db_err)?;
            let Some(run) = run_row.map(|r| run_from(&r)).transpose()? else {
                // Distinguish terminal from cancel-requested.
                let state_row = crate::db::observe::query_one(
                    tx,
                    Statement::from_sql_and_values(
                        DbBackend::Postgres,
                        format!(
                            "SELECT {RUN_COLS} FROM ai_runs WHERE id = $1::uuid \
                             AND conversation_id IN (SELECT id FROM ai_conversations \
                                 WHERE owner_user_id = $2::uuid)"
                        ),
                        [run_id.to_string().into(), owner.to_string().into()],
                    ),
                )
                .await
                .map_err(db_err)?;
                let Some(current) = state_row.map(|r| run_from(&r)).transpose()? else {
                    return Ok(ResumeOutcome::Terminal);
                };
                if current.cancellation_requested_at.is_some() && !current.status.is_terminal() {
                    return Ok(ResumeOutcome::CancelRequested(current));
                }
                return Ok(ResumeOutcome::Terminal);
            };
            insert_message_tx(tx, conversation_id, &tool_result_message).await?;
            let resumed =
                insert_event_tx(tx, run_id, run.last_sequence, event::RUN_RESUMED, json!({}))
                    .await?;
            let how = continue_run_tx(tx, &tenant, &run, event).await?;
            Ok(ResumeOutcome::Resumed(run, resumed, how))
        })
    })
    .await
}

/// Resume a run parked on `call_id`, and only on that call: the CAS requires
/// `client_tool_pending` with that call as the run's newest, so a late or
/// repeated resume can never answer a later wait with an earlier result. A
/// device run is a chat run, so the caller spawns the next turn.
pub async fn resume_run_with_client_result(
    registry: &DbRegistry,
    ctx: &TenantContext,
    run_id: Uuid,
    call_id: Uuid,
    conversation_id: Uuid,
    tool_result_message: NewMessage,
) -> Result<ResumeOutcome> {
    let owner = owner_uuid(ctx)?;
    scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            let row = crate::db::observe::query_one(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    format!(
                        "UPDATE ai_runs SET status = 'running', updated_at = NOW(), \
                             last_sequence = last_sequence + 1, \
                             deadline = NOW() + INTERVAL '{CHAT_SEGMENT_SECS} seconds' \
                         WHERE id = $1::uuid AND status = 'client_tool_pending' \
                         AND cancellation_requested_at IS NULL \
                         AND $3::uuid = (SELECT c.id FROM ai_client_calls c \
                             WHERE c.run_id = $1::uuid ORDER BY c.created_at DESC, c.id DESC \
                             LIMIT 1) \
                         AND conversation_id IN (SELECT id FROM ai_conversations \
                             WHERE owner_user_id = $2::uuid) \
                         RETURNING {RUN_COLS}"
                    ),
                    [
                        run_id.to_string().into(),
                        owner.to_string().into(),
                        call_id.to_string().into(),
                    ],
                ),
            )
            .await
            .map_err(db_err)?;
            let Some(run) = row.map(|r| run_from(&r)).transpose()? else {
                return Ok(ResumeOutcome::Terminal);
            };
            insert_message_tx(tx, conversation_id, &tool_result_message).await?;
            let resumed =
                insert_event_tx(tx, run_id, run.last_sequence, event::RUN_RESUMED, json!({}))
                    .await?;
            Ok(ResumeOutcome::Resumed(run, resumed, Dispatch::Spawn))
        })
    })
    .await
}

/// Decide how a just-resumed run continues, inside the resume's transaction. A
/// chat run is spawned by the caller after commit. A trigger run's continuation
/// job is enqueued here, so it commits or rolls back with the state change.
async fn continue_run_tx(
    tx: &sea_orm::DatabaseTransaction,
    tenant: &Uuid,
    run: &Run,
    event: dispatch::Event,
) -> Result<Dispatch> {
    let how = dispatch::route(run.origin, event)
        .ok_or_else(|| storage_err(format!("{event:?} does not continue a run")))?;
    if how == Dispatch::Enqueued {
        let job = dispatch::continuation_job(run)
            .ok_or_else(|| storage_err("a trigger run has no entity to enqueue under"))?;
        crate::finance::jobs::queue::enqueue(tx, tenant, &job)
            .await
            .map_err(|e| storage_err(format!("enqueue agent.run: {}: {}", e.code(), e.reason())))?;
    }
    Ok(how)
}

/// Insert one message inside an existing transaction (message + the
/// conversation `updated_at` touch share the caller's commit).
async fn insert_message_tx(
    tx: &sea_orm::DatabaseTransaction,
    conversation_id: Uuid,
    new: &NewMessage,
) -> Result<Message> {
    let id = Uuid::new_v4();
    let row = crate::db::observe::query_one(
        tx,
        Statement::from_sql_and_values(
            DbBackend::Postgres,
            format!(
                "INSERT INTO ai_messages \
                 (id, conversation_id, run_id, role, content, context_refs, \
                  attachment_ids, model_id, created_at) \
                 VALUES ($1::uuid, $2::uuid, $3::uuid, $4, $5::jsonb, \
                         $6::jsonb, $7::jsonb, $8, clock_timestamp()) \
                 RETURNING {MESSAGE_COLS}"
            ),
            [
                id.to_string().into(),
                conversation_id.to_string().into(),
                new.run_id.map(|u| u.to_string()).into(),
                new.role.into(),
                sjson(new.content.clone()),
                sjson(new.context_refs.clone()),
                sjson(new.attachment_ids.clone()),
                new.model_id.clone().into(),
            ],
        ),
    )
    .await
    .map_err(db_err)?
    .ok_or_else(|| storage_err("message insert returned no row"))?;
    crate::db::observe::execute(
        tx,
        Statement::from_sql_and_values(
            DbBackend::Postgres,
            "UPDATE ai_conversations SET updated_at = NOW() WHERE id = $1::uuid",
            [conversation_id.to_string().into()],
        ),
    )
    .await
    .map_err(db_err)?;
    message_from(&row)
}

/// Insert one run event inside an existing transaction — the caller owns
/// the sequence authority (the matching `last_sequence` bump rides in the
/// same commit).
async fn insert_event_tx(
    tx: &sea_orm::DatabaseTransaction,
    run_id: Uuid,
    sequence: i64,
    event_type: &str,
    data: Value,
) -> Result<RunEvent> {
    let row = crate::db::observe::query_one(
        tx,
        Statement::from_sql_and_values(
            DbBackend::Postgres,
            format!(
                "INSERT INTO ai_run_events (run_id, sequence, event_type, data) \
                 VALUES ($1::uuid, $2::bigint, $3, $4::jsonb) RETURNING {EVENT_COLS}"
            ),
            [
                run_id.to_string().into(),
                sequence.into(),
                event_type.into(),
                sjson(data),
            ],
        ),
    )
    .await
    .map_err(db_err)?
    .ok_or_else(|| storage_err("event insert returned no row"))?;
    event_from(&row)
}

// ---------------------------------------------------------------------------
// Proposal expiry sweep (P0 §L)
// ---------------------------------------------------------------------------

/// One expired proposal + everything needed to resume its run under the
/// proposal owner's context.
pub struct ExpiredWork {
    pub proposal: WriteProposal,
    pub owner_user_id: Uuid,
    pub conversation_id: Uuid,
    /// proposal.expired + run.resumed in committed sequence order — the
    /// engine publishes them to live subscribers after the sweep commits.
    pub events: Vec<RunEvent>,
    /// Chat: the engine spawns the next turn. Trigger: the continuation job
    /// was enqueued in the sweep's own transaction.
    pub dispatch: Dispatch,
}

/// Sweep proposals whose `expires_at` has elapsed: `pending` AND
/// `approved`-but-never-claimed proposals attached to `awaiting_approval`
/// runs expire together — proposal → `expired`, tool_call → `expired`,
/// run → `running` with a durable tool_result transcript
/// (`"proposal_expired"`) + `proposal.expired`/`run.resumed` events, all in
/// ONE tx per proposal. The returned work items are resumed by the engine
/// under each run's OWNER ctx (the sweep is schema-wide, not owner-scoped).
pub async fn sweep_expired_proposals(
    registry: &DbRegistry,
    ctx: &TenantContext,
) -> Result<Vec<ExpiredWork>> {
    sweep_expired_proposals_in(registry, ctx, SweepScope::All).await
}

/// Which runs an expiry sweep may touch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SweepScope {
    /// Every run of the tenant schema (the API's lazy sweep).
    All,
    /// Only the trigger runs scoped to this entity (the worker lane's sweep,
    /// one entity at a time).
    TriggerRunsOf(Uuid),
}

/// [`sweep_expired_proposals`] limited to `scope`.
pub async fn sweep_expired_proposals_in(
    registry: &DbRegistry,
    ctx: &TenantContext,
    scope: SweepScope,
) -> Result<Vec<ExpiredWork>> {
    let tenant = tenant_uuid(ctx)?;
    let only_entity: Option<String> = match scope {
        SweepScope::All => None,
        SweepScope::TriggerRunsOf(entity) => Some(entity.to_string()),
    };
    scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            let rows = crate::db::observe::query_all(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    "SELECT p.id::text AS proposal_id, \
                            c.owner_user_id::text AS owner_user_id, \
                            r.conversation_id::text AS conversation_id, \
                            t.provider_call_id AS provider_call_id \
                     FROM ai_write_proposals p \
                     JOIN ai_runs r ON r.id = p.run_id \
                     JOIN ai_conversations c ON c.id = r.conversation_id \
                     JOIN ai_tool_calls t ON t.id = p.tool_call_id \
                     WHERE p.status IN ('pending','approved') \
                     AND p.expires_at IS NOT NULL AND p.expires_at <= NOW() \
                     AND r.status = 'awaiting_approval' \
                     AND ($1::uuid IS NULL \
                          OR (r.origin = 'trigger' AND r.trigger_entity_id = $1::uuid)) \
                     ORDER BY p.expires_at ASC \
                     LIMIT 50"
                        .to_string(),
                    [only_entity.into()],
                ),
            )
            .await
            .map_err(db_err)?;
            let mut out = Vec::new();
            for row in rows {
                let proposal_id = row
                    .try_get::<String>("", "proposal_id")
                    .map_err(db_err)
                    .and_then(|s| Uuid::parse_str(&s).map_err(|e| storage_err(e.to_string())))?;
                let owner: Uuid = row
                    .try_get::<String>("", "owner_user_id")
                    .map_err(db_err)
                    .and_then(|s| Uuid::parse_str(&s).map_err(|e| storage_err(e.to_string())))?;
                let conversation_id = row
                    .try_get::<String>("", "conversation_id")
                    .map_err(db_err)
                    .and_then(|s| Uuid::parse_str(&s).map_err(|e| storage_err(e.to_string())))?;
                let provider_call_id = row
                    .try_get::<Option<String>>("", "provider_call_id")
                    .map_err(db_err)?;
                // CAS the proposal first — a resolver may have won between
                // the listing and now.
                let prop_row = crate::db::observe::query_one(
                    tx,
                    Statement::from_sql_and_values(
                        DbBackend::Postgres,
                        format!(
                            "UPDATE ai_write_proposals SET status = 'expired', \
                                 resolved_at = COALESCE(resolved_at, NOW()), \
                                 updated_at = NOW() \
                             WHERE id = $1::uuid AND status IN ('pending','approved') \
                             RETURNING {PROPOSAL_COLS}"
                        ),
                        [proposal_id.to_string().into()],
                    ),
                )
                .await
                .map_err(db_err)?;
                let Some(proposal) = prop_row.map(|r| proposal_from(&r)).transpose()? else {
                    continue;
                };
                end_held_calls(tx, &[proposal.tool_call_id], "expired", None).await?;
                let run_row = crate::db::observe::query_one(
                    tx,
                    Statement::from_sql_and_values(
                        DbBackend::Postgres,
                        format!(
                            "UPDATE ai_runs SET status = 'running', updated_at = NOW(), \
                                 last_sequence = last_sequence + 2, {clock} \
                             WHERE id = $1::uuid AND status = 'awaiting_approval' \
                             RETURNING {RUN_COLS}",
                            clock = restart_chat_clock()
                        ),
                        [proposal.run_id.to_string().into()],
                    ),
                )
                .await
                .map_err(db_err)?;
                let Some(run) = run_row.map(|r| run_from(&r)).transpose()? else {
                    continue;
                };
                insert_message_tx(
                    tx,
                    conversation_id,
                    &NewMessage {
                        run_id: Some(proposal.run_id),
                        role: "tool",
                        content: json!({
                            "type": "tool_result",
                            "tool_call_id": proposal.tool_call_id,
                            "provider_call_id": provider_call_id,
                            "name": proposal.tool,
                            "result": {"error": "proposal_expired"},
                        }),
                        context_refs: json!([]),
                        attachment_ids: json!([]),
                        model_id: None,
                    },
                )
                .await?;
                let mut events = Vec::with_capacity(2);
                events.push(
                    insert_event_tx(
                        tx,
                        proposal.run_id,
                        run.last_sequence - 1,
                        event::PROPOSAL_EXPIRED,
                        json!({"proposal_id": proposal.id, "tool": proposal.tool}),
                    )
                    .await?,
                );
                events.push(
                    insert_event_tx(
                        tx,
                        proposal.run_id,
                        run.last_sequence,
                        event::RUN_RESUMED,
                        json!({"reason": "proposal_expired"}),
                    )
                    .await?,
                );
                let how = continue_run_tx(tx, &tenant, &run, dispatch::Event::Expiry).await?;
                out.push(ExpiredWork {
                    proposal,
                    owner_user_id: owner,
                    conversation_id,
                    events,
                    dispatch: how,
                });
            }
            Ok(out)
        })
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::UsageDelta;
    use proptest::prelude::*;

    fn usage(prompt: u64, completion: u64, total: u64) -> dsir::LmUsage {
        dsir::LmUsage {
            prompt_tokens: prompt,
            completion_tokens: completion,
            total_tokens: total,
        }
    }

    #[test]
    fn usage_delta_saturates_and_falls_back_to_prompt_plus_completion() {
        assert_eq!(
            UsageDelta::from_lm(&usage(7, 5, 12)),
            UsageDelta {
                prompt: 7,
                completion: 5,
                total: 12
            }
        );
        // No total reported: charge prompt + completion.
        assert_eq!(UsageDelta::from_lm(&usage(7, 5, 0)).total, 12);
        // A reported total is taken as is, even when it differs from the parts.
        assert_eq!(UsageDelta::from_lm(&usage(7, 5, 20)).total, 20);
        // Every counter saturates at i64::MAX instead of wrapping negative.
        let huge = UsageDelta::from_lm(&usage(u64::MAX, u64::MAX, u64::MAX));
        assert_eq!(
            huge,
            UsageDelta {
                prompt: i64::MAX,
                completion: i64::MAX,
                total: i64::MAX
            }
        );
        assert_eq!(
            UsageDelta::from_lm(&usage(u64::MAX, 1, 0)).total,
            i64::MAX,
            "the fallback sum saturates too"
        );
        assert_eq!(UsageDelta::from_lm(&usage(0, 0, 0)), UsageDelta::default());
    }

    /// The run row's counters as `add_usage` folds them, in exact integers.
    fn fold(deltas: &[UsageDelta]) -> (i128, i128, i128) {
        deltas.iter().fold((0, 0, 0), |(p, c, t), d| {
            (
                p + i128::from(d.prompt),
                c + i128::from(d.completion),
                t + i128::from(d.total),
            )
        })
    }

    // Property 12: usage fold. Folding `UsageDelta::from_lm` over any sequence
    // of provider usages equals the saturating per-call sums (a missing total
    // charged as prompt plus completion), every running total is
    // non-negative, and each counter is monotone non-decreasing.
    // Validates: Requirements 5.1
    proptest! {
        #![proptest_config(ProptestConfig::with_cases(256))]

        #[test]
        fn usage_fold_equals_the_saturating_sums_and_is_monotone(
            calls in proptest::collection::vec(
                (
                    prop_oneof![0u64..1_000_000, Just(u64::MAX), any::<u64>()],
                    prop_oneof![0u64..1_000_000, Just(u64::MAX), any::<u64>()],
                    prop_oneof![Just(0u64), 0u64..2_000_000, any::<u64>()],
                ),
                0..24,
            ),
        ) {
            let clamp = |n: u64| i128::from(n.min(i64::MAX as u64));
            let deltas: Vec<UsageDelta> = calls
                .iter()
                .map(|&(p, c, t)| UsageDelta::from_lm(&usage(p, c, t)))
                .collect();
            for (delta, &(p, c, t)) in deltas.iter().zip(&calls) {
                prop_assert_eq!(i128::from(delta.prompt), clamp(p));
                prop_assert_eq!(i128::from(delta.completion), clamp(c));
                let expected_total = if t == 0 {
                    (clamp(p) + clamp(c)).min(i128::from(i64::MAX))
                } else {
                    clamp(t)
                };
                prop_assert_eq!(i128::from(delta.total), expected_total);
            }
            let mut previous = (0i128, 0i128, 0i128);
            for end in 0..=deltas.len() {
                let running = fold(&deltas[..end]);
                prop_assert!(running.0 >= 0 && running.1 >= 0 && running.2 >= 0);
                prop_assert!(running.0 >= previous.0);
                prop_assert!(running.1 >= previous.1);
                prop_assert!(running.2 >= previous.2);
                previous = running;
            }
            let expected = calls.iter().fold((0i128, 0i128, 0i128), |acc, &(p, c, t)| {
                let total = if t == 0 {
                    (clamp(p) + clamp(c)).min(i128::from(i64::MAX))
                } else {
                    clamp(t)
                };
                (acc.0 + clamp(p), acc.1 + clamp(c), acc.2 + total)
            });
            prop_assert_eq!(fold(&deltas), expected);
        }
    }
}
