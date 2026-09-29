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
use serde_json::{json, Value};
use uuid::Uuid;

use crate::auth::TenantContext;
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

fn run_from(row: &sea_orm::QueryResult) -> Result<Run> {
    let status_raw: String = row.try_get("", "status").map_err(db_err)?;
    let mode_raw: String = row.try_get("", "mode").map_err(db_err)?;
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
     idempotency_key, proposed_by_user_id::text AS proposed_by_user_id, \
     started_at, finished_at, updated_at";
const EVENT_COLS: &str =
    "run_id::text AS run_id, sequence::bigint AS sequence, event_type, data, created_at";
const TOOL_CALL_COLS: &str =
    "id::text AS id, run_id::text AS run_id, name, provider_call_id, arguments, status, result, \
     audit_id::text AS audit_id, error_code, started_at, finished_at";
const PROPOSAL_COLS: &str =
    "id::text AS id, run_id::text AS run_id, tool_call_id::text AS tool_call_id, \
     tool, payload, target, status, proposed_by_user_id::text AS proposed_by_user_id, \
     resolved_by_user_id::text AS resolved_by_user_id, resolved_at, expires_at, \
     execution_audit_id::text AS execution_audit_id, created_at, updated_at";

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
     r.idempotency_key, r.proposed_by_user_id::text AS proposed_by_user_id, \
     r.started_at, r.finished_at, r.updated_at";
const EVENT_COLS_E: &str =
    "e.run_id::text AS run_id, e.sequence::bigint AS sequence, e.event_type, e.data, e.created_at";
const PROPOSAL_COLS_P: &str =
    "p.id::text AS id, p.run_id::text AS run_id, p.tool_call_id::text AS tool_call_id, \
     p.tool, p.payload, p.target, p.status, \
     p.proposed_by_user_id::text AS proposed_by_user_id, \
     p.resolved_by_user_id::text AS resolved_by_user_id, p.resolved_at, p.expires_at, \
     p.execution_audit_id::text AS execution_audit_id, p.created_at, p.updated_at";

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
                          attachment_ids, model_id) \
                         SELECT $1::uuid, c.id, $2::uuid, $3, $4::jsonb, $5::jsonb, \
                                $6::jsonb, $7 \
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
                          attachment_ids, model_id) \
                         SELECT $1::uuid, c.id, $2::uuid, $3, $4::jsonb, $5::jsonb, \
                                $6::jsonb, $7 \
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
                          idempotency_key, proposed_by_user_id) \
                         SELECT $1::uuid, c.id, 'queued', $2, $3, $4, $5, $6, $7, \
                                $8::timestamptz, $9, c.owner_user_id \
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
                    ],
                ),
            )
            .await
            .map_err(db_err)?;
            let run = match row {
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
                          attachment_ids, model_id) \
                         VALUES ($1::uuid, $2::uuid, $3::uuid, $4, $5::jsonb, $6::jsonb, \
                                 $7::jsonb, $8)",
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
                          idempotency_key, proposed_by_user_id) \
                         SELECT $1::uuid, c.id, 'queued', $2, $3, $4, $5, $6, $7, \
                                $8::timestamptz, $9, c.owner_user_id \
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

/// Cancel any live run → `cancelled` in ONE transaction that also:
///  * stales pending AND approved-but-unsettled proposals — an approved
///    proposal whose resolver hasn't dispatched yet can never execute once
///    the row leaves `approved` (its settle CAS fails), and the resolver's
///    own pre-dispatch run-status re-check independently aborts it;
///  * appends the terminal `run.cancelled` event — a queued or
///    approval-parked run has no worker to notice the flip, so the event
///    must land in the same commit or SSE subscribers would hang forever.
///
/// Returns the transitioned run plus its terminal event; `None` when the run
/// was already terminal (idempotent cancel).
pub async fn cancel_run(
    registry: &DbRegistry,
    ctx: &TenantContext,
    run_id: Uuid,
) -> Result<Option<(Run, RunEvent)>> {
    let owner = owner_uuid(ctx)?;
    let from_states: Vec<String> = RunStatus::live()
        .iter()
        .map(|s| s.as_str().to_string())
        .collect();
    scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            // Serialize against an in-flight approval dispatch: the
            // resolver holds `pg_advisory_lock` on this run for the check +
            // invoke + settle critical section. Taking the same lock here
            // means cancel either commits BEFORE the dispatch (whose
            // pre-dispatch run re-check then aborts it) or waits until the
            // authorized write has settled — never interleaving the two.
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
            let row = crate::db::observe::query_one(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    format!(
                        "UPDATE ai_runs SET status = 'cancelled', updated_at = NOW(), \
                             finished_at = NOW(), last_sequence = last_sequence + 1 \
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
            let Some(run) = row.map(|r| run_from(&r)).transpose()? else {
                return Ok(None);
            };
            crate::db::observe::execute(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    "UPDATE ai_write_proposals SET status = 'stale', updated_at = NOW() \
                     WHERE run_id = $1::uuid AND status IN ('pending', 'approved')",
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
                        sjson(json!({"reason": "cancelled"})),
                    ],
                ),
            )
            .await
            .map_err(db_err)?
            .ok_or_else(|| storage_err("cancel event insert returned no row"))?;
            let event = event_from(&ev_row)?;
            Ok(Some((run, event)))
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

/// Accumulate token usage onto the run row so `token_budget` covers total run
/// usage across resumes (not just the current provider call).
pub async fn add_tokens_used(
    registry: &DbRegistry,
    ctx: &TenantContext,
    run_id: Uuid,
    delta: i64,
) -> Result<i64> {
    let owner = owner_uuid(ctx)?;
    scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            let row = crate::db::observe::query_one(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    "UPDATE ai_runs SET tokens_used = tokens_used + $1::bigint \
                     WHERE id = $2::uuid AND conversation_id IN \
                     (SELECT id FROM ai_conversations WHERE owner_user_id = $3::uuid) \
                     RETURNING tokens_used::bigint AS tokens_used",
                    [
                        delta.into(),
                        run_id.to_string().into(),
                        owner.to_string().into(),
                    ],
                ),
            )
            .await
            .map_err(db_err)?
            .ok_or_else(|| not_found(format!("run {run_id}")))?;
            row.try_get::<i64>("", "tokens_used")
                .or_else(|_| row.try_get::<i32>("", "tokens_used").map(i64::from))
                .map_err(db_err)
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
    /// Approved proposals the last process claimed but never settled —
    /// marked `failed`; their awaiting runs get an interrupted tool_result:
    /// (proposal, owner).
    pub stranded_approvals: Vec<(WriteProposal, Uuid)>,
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
                    "UPDATE ai_runs SET status = 'failed', \
                         error = '{\"code\":\"interrupted\"}'::jsonb, \
                         finished_at = NOW(), updated_at = NOW() \
                     WHERE status = 'running' AND updated_at < $1::timestamptz \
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
            // Approved-but-unsettled proposals: the claiming process died
            // between CAS and dispatch — the write MUST NOT execute now.
            let proposal_rows = crate::db::observe::query_all(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    format!(
                        "UPDATE ai_write_proposals SET status = 'failed', \
                             updated_at = NOW() \
                         WHERE status = 'approved' AND resolved_at < $1::timestamptz \
                         RETURNING {PROPOSAL_COLS}"
                    ),
                    [sval(boot)],
                ),
            )
            .await
            .map_err(db_err)?;
            let mut proposals = Vec::new();
            for row in &proposal_rows {
                proposals.push(proposal_from(row)?);
            }
            let queued_rows = crate::db::observe::query_all(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    "SELECT id::text AS id FROM ai_runs \
                     WHERE status = 'queued' AND started_at < $1::timestamptz \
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
    let owner = owner_uuid(ctx)?;
    let event_type = event_type.to_string();
    scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            let seq_row = crate::db::observe::query_one(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    "UPDATE ai_runs SET last_sequence = last_sequence + 1, updated_at = NOW() \
                     WHERE id = $1::uuid \
                     AND conversation_id IN (SELECT id FROM ai_conversations \
                         WHERE owner_user_id = $2::uuid) \
                     RETURNING last_sequence::bigint AS last_sequence",
                    [run_id.to_string().into(), owner.to_string().into()],
                ),
            )
            .await
            .map_err(db_err)?
            .ok_or_else(|| not_found(format!("run {run_id}")))?;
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
            event_from(&row)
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
            row.map(|r| proposal_from(&r)).transpose()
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
