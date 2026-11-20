//! Tenant-scoped persistence for the `AI_Table_Set` (ai_* tables).
//!
//! Port of `finops_api.copilot.store`: the single place AI records are
//! written/read. Every operation resolves a tenant-scoped transaction through
//! [`db::routing`] so all access lands inside the acting tenant's schema only.
//!
//! * **Append-only audit** — [`append_audit`] is the ONLY writer of
//!   `ai_action_audit`; no update/delete path exists (Requirement 11.2).
//! * **Exact money** — Monetary_Strings ⇄ `NUMERIC(28,4)` via text casts and
//!   `render::format_money`; never a float (Requirement 5.4).
//! * **Round-trippable definitions** — `trigger`/`steps`/`action` persist as
//!   canonical JSONB so persist-then-read returns an equal definition.
//! * **Acting-identity attribution** — `created_by_user_id` / audit identity
//!   derive solely from the validated context, never caller fields.

use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use sea_orm::{DbBackend, Statement};
use std::str::FromStr;
use uuid::Uuid;

use crate::auth::TenantContext;
use crate::copilot::errors::CopilotStoreError;
use crate::copilot::models::*;
use crate::db::{self, DbRegistry};
use crate::render;

type Result<T> = std::result::Result<T, CopilotStoreError>;

fn db_err(e: sea_orm::DbErr) -> CopilotStoreError {
    CopilotStoreError::Persistence(db::routing::db_err(e))
}

fn storage_err(msg: impl Into<String>) -> CopilotStoreError {
    CopilotStoreError::Persistence(crate::errors::PersistenceError::Storage(msg.into()))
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

fn parse_uuid(text: String) -> Result<Uuid> {
    Uuid::parse_str(&text).map_err(|e| storage_err(format!("bad uuid: {e}")))
}

fn parse_user_uuid(text: &str) -> Result<Uuid> {
    Uuid::parse_str(text).map_err(|e| storage_err(format!("user_id not a uuid: {e}")))
}

fn money_to_decimal(value: &Option<String>) -> Result<Option<Decimal>> {
    match value {
        None => Ok(None),
        Some(text) => Decimal::from_str(text)
            .map(Some)
            .map_err(|e| storage_err(format!("money decode: {e}"))),
    }
}

fn money_to_string(value: Option<String>) -> Result<Option<String>> {
    match value {
        None => Ok(None),
        Some(text) => Decimal::from_str(&text)
            .map(|d| Some(render::format_money(&d)))
            .map_err(|e| storage_err(format!("money decode: {e}"))),
    }
}

// ---------------------------------------------------------------------------
// Suggestions
// ---------------------------------------------------------------------------

/// Persist an advisory suggestion in the acting tenant's scope; the acting
/// user is taken from `ctx`, capability fixed to SUGGESTION, any proposed
/// amount stored as exact NUMERIC(28,4).
pub async fn save_suggestion(
    registry: &DbRegistry,
    ctx: &TenantContext,
    suggestion: Suggestion,
) -> Result<Suggestion> {
    let suggestion_id = suggestion.id.unwrap_or_else(Uuid::new_v4);
    let created_by = parse_user_uuid(&ctx.user_id)?;
    let payload = serde_json::to_string(&suggestion.payload)
        .map_err(|e| storage_err(format!("payload encode: {e}")))?;
    let proposed_amount = money_to_decimal(&suggestion.proposed_amount)?;
    let status = suggestion.status.clone();
    let suggestion_type = suggestion.suggestion_type.clone();

    scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            crate::db::observe::execute(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    "INSERT INTO ai_suggestions \
                 (id, capability, suggestion_type, created_by_user_id, payload, \
                  proposed_amount, status) \
                 VALUES ($1::uuid, 'SUGGESTION', $2, $3::uuid, $4::jsonb, $5::numeric, $6)",
                    [
                        suggestion_id.to_string().into(),
                        suggestion_type.into(),
                        created_by.to_string().into(),
                        payload.into(),
                        proposed_amount.map(|d| d.to_string()).into(),
                        status.into(),
                    ],
                ),
            )
            .await
            .map_err(db_err)?;
            Ok(())
        })
    })
    .await?;

    Ok(Suggestion {
        id: Some(suggestion_id),
        created_by_user_id: Some(created_by),
        ..suggestion
    })
}

const SUGGESTION_COLUMNS: &str = "id::text AS id, suggestion_type, payload::text AS payload, \
     proposed_amount::text AS proposed_amount, status, \
     created_by_user_id::text AS created_by_user_id, created_at";

fn suggestion_from_row(row: &sea_orm::QueryResult) -> Result<Suggestion> {
    Ok(Suggestion {
        id: Some(parse_uuid(row.try_get("", "id").map_err(db_err)?)?),
        suggestion_type: row.try_get("", "suggestion_type").map_err(db_err)?,
        payload: serde_json::from_str(&row.try_get::<String>("", "payload").map_err(db_err)?)
            .map_err(|e| storage_err(format!("payload decode: {e}")))?,
        proposed_amount: money_to_string(
            row.try_get::<Option<String>>("", "proposed_amount")
                .map_err(db_err)?,
        )?,
        status: row.try_get("", "status").map_err(db_err)?,
        created_by_user_id: row
            .try_get::<Option<String>>("", "created_by_user_id")
            .map_err(db_err)?
            .map(parse_uuid)
            .transpose()?,
        created_at: row
            .try_get::<Option<DateTime<Utc>>>("", "created_at")
            .map_err(db_err)?,
    })
}

/// Every suggestion resident in the acting tenant's scope (oldest first).
pub async fn read_suggestions(
    registry: &DbRegistry,
    ctx: &TenantContext,
) -> Result<Vec<Suggestion>> {
    scoped(registry, ctx, |tx| {
        Box::pin(async move {
            let rows = crate::db::observe::query_all(
                tx,
                Statement::from_string(
                    DbBackend::Postgres,
                    format!(
                        "SELECT {SUGGESTION_COLUMNS} FROM ai_suggestions ORDER BY created_at ASC"
                    ),
                ),
            )
            .await
            .map_err(db_err)?;
            rows.iter().map(suggestion_from_row).collect()
        })
    })
    .await
}

/// A suggestion held for accepting: its row is locked (`FOR UPDATE`) in a
/// transaction that stays open until [`SuggestionLock::accepted`] commits the
/// move to `ACCEPTED` or the lock is dropped (a rollback that changes nothing).
///
/// While it is held, every other accept of the same suggestion waits and then
/// finds it decided, so it submits nothing; and a reject, which updates the same
/// row, waits too and then finds it accepted. That is what lets the gate run
/// between the check and the update without a reject slipping between them and
/// leaving a posted journal beside a rejected suggestion.
///
/// The transaction runs on its own connection, outside the shared pool, because
/// the gate it brackets needs pool connections of its own.
pub struct SuggestionLock {
    tx: sea_orm::DatabaseTransaction,
    suggestion: Suggestion,
    attempt: i32,
}

impl SuggestionLock {
    /// The suggestion as it stood when it was locked.
    pub fn suggestion(&self) -> &Suggestion {
        &self.suggestion
    }

    /// How many accept attempts have been spent on it: the gate's record of
    /// each is final, so the next attempt runs under the next identity.
    pub fn attempt(&self) -> i32 {
        self.attempt
    }

    /// Record that the attempt just made did not post and cannot be replayed
    /// into a post (it was refused, failed or held for someone else), and release
    /// the lock. The suggestion stays `PENDING`; the next accept, by anyone, is a
    /// new attempt rather than a replay of the recorded refusal.
    pub async fn attempt_spent(self) -> Result<()> {
        let SuggestionLock { tx, suggestion, .. } = self;
        let id = suggestion
            .id
            .ok_or_else(|| storage_err("locked suggestion has no id"))?;
        let moved = crate::db::observe::execute(
            &tx,
            Statement::from_sql_and_values(
                DbBackend::Postgres,
                "UPDATE ai_suggestions SET accept_attempt = accept_attempt + 1 \
                 WHERE id = $1::uuid AND status = 'PENDING'"
                    .to_string(),
                [id.to_string().into()],
            ),
        )
        .await
        .map_err(db_err)?
        .rows_affected();
        if moved != 1 {
            return Err(storage_err("suggestion was decided while locked"));
        }
        tx.commit().await.map_err(db_err)
    }

    /// Move the locked suggestion `PENDING` to `ACCEPTED` and release the lock.
    /// Refused if it is no longer pending, which cannot happen under the lock.
    pub async fn accepted(self) -> Result<()> {
        let SuggestionLock { tx, suggestion, .. } = self;
        let id = suggestion
            .id
            .ok_or_else(|| storage_err("locked suggestion has no id"))?;
        let moved = crate::db::observe::execute(
            &tx,
            Statement::from_sql_and_values(
                DbBackend::Postgres,
                "UPDATE ai_suggestions SET status = 'ACCEPTED' \
                 WHERE id = $1::uuid AND status = 'PENDING'"
                    .to_string(),
                [id.to_string().into()],
            ),
        )
        .await
        .map_err(db_err)?
        .rows_affected();
        if moved != 1 {
            return Err(storage_err("suggestion was decided while locked"));
        }
        tx.commit().await.map_err(db_err)
    }
}

/// Lock one suggestion for accepting. `Ok(None)` when it does not exist. Waits
/// (up to 30 seconds) for a decision another caller is making on it.
pub async fn lock_suggestion(
    registry: &DbRegistry,
    ctx: &TenantContext,
    id: Uuid,
) -> Result<Option<SuggestionLock>> {
    use sea_orm::{ConnectionTrait, TransactionTrait};
    let target = db::routing::resolve_target(registry, ctx).await?;
    let tx = match &target {
        db::routing::Target::Pool { schema } => {
            let conn = registry
                .dedicated_tenant_pool_connection()
                .await
                .map_err(db_err)?;
            let tx = conn.begin().await.map_err(db_err)?;
            tx.execute_unprepared(&format!("SET LOCAL search_path TO \"{schema}\""))
                .await
                .map_err(db_err)?;
            tx
        }
        db::routing::Target::Silo(conn) => conn.begin().await.map_err(db_err)?,
    };
    tx.execute_unprepared("SET LOCAL lock_timeout = '30s'")
        .await
        .map_err(db_err)?;
    let row = crate::db::observe::query_one(
        &tx,
        Statement::from_sql_and_values(
            DbBackend::Postgres,
            format!(
                "SELECT {SUGGESTION_COLUMNS}, accept_attempt FROM ai_suggestions \
                 WHERE id = $1::uuid FOR UPDATE"
            ),
            [id.to_string().into()],
        ),
    )
    .await
    .map_err(db_err)?;
    let Some(row) = row else {
        return Ok(None);
    };
    let suggestion = suggestion_from_row(&row)?;
    let attempt: i32 = row.try_get("", "accept_attempt").map_err(db_err)?;
    Ok(Some(SuggestionLock {
        tx,
        suggestion,
        attempt,
    }))
}

/// Default bound on the pending-suggestions feed.
pub const PENDING_SUGGESTIONS_DEFAULT_LIMIT: u32 = 50;
/// Hard ceiling — the endpoint never materializes more than this.
pub const PENDING_SUGGESTIONS_MAX_LIMIT: u32 = 500;

/// Newest PENDING suggestions only, bounded — the filter/limit live in SQL,
/// never as a fetch-all + client-side trim.
pub async fn read_pending_suggestions(
    registry: &DbRegistry,
    ctx: &TenantContext,
    limit: Option<u32>,
) -> Result<Vec<Suggestion>> {
    let limit = limit
        .unwrap_or(PENDING_SUGGESTIONS_DEFAULT_LIMIT)
        .clamp(1, PENDING_SUGGESTIONS_MAX_LIMIT);
    scoped(registry, ctx, move |tx| {
        Box::pin(async move { pending_suggestions_in(tx, limit).await })
    })
    .await
}

/// [`read_pending_suggestions`] inside a transaction the caller already holds.
pub async fn pending_suggestions_in(
    tx: &sea_orm::DatabaseTransaction,
    limit: u32,
) -> Result<Vec<Suggestion>> {
    let rows = crate::db::observe::query_all(
        tx,
        Statement::from_sql_and_values(
            DbBackend::Postgres,
            format!(
                "SELECT {SUGGESTION_COLUMNS} FROM ai_suggestions WHERE status = 'PENDING' \
                 ORDER BY created_at DESC, id DESC LIMIT $1"
            ),
            [i64::from(limit.clamp(1, PENDING_SUGGESTIONS_MAX_LIMIT)).into()],
        ),
    )
    .await
    .map_err(db_err)?;
    rows.iter().map(suggestion_from_row).collect()
}

// ---------------------------------------------------------------------------
// Reconciliation proposals
// ---------------------------------------------------------------------------

/// Persist an advisory reconciliation proposal (outcome recorded verbatim).
pub async fn save_proposal(
    registry: &DbRegistry,
    ctx: &TenantContext,
    proposal: ReconciliationProposal,
) -> Result<ReconciliationProposal> {
    let proposal_id = proposal.id.unwrap_or_else(Uuid::new_v4);
    let created_by = parse_user_uuid(&ctx.user_id)?;
    let outcome = proposal.outcome.clone();
    let proposed_amount = money_to_decimal(&proposal.proposed_amount)?;

    scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            crate::db::observe::execute(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    "INSERT INTO ai_reconciliation_proposals \
                 (id, bank_transaction_id, matched_system_entity_id, match_confidence, \
                  proposed_amount, created_by_user_id, outcome) \
                 VALUES ($1::uuid, $2::uuid, $3::uuid, $4::numeric, $5::numeric, $6::uuid, $7)",
                    [
                        proposal_id.to_string().into(),
                        proposal.bank_transaction_id.to_string().into(),
                        proposal.matched_system_entity_id.to_string().into(),
                        proposal.match_confidence.to_string().into(),
                        proposed_amount.map(|d| d.to_string()).into(),
                        created_by.to_string().into(),
                        outcome.into(),
                    ],
                ),
            )
            .await
            .map_err(db_err)?;
            Ok(())
        })
    })
    .await?;

    Ok(ReconciliationProposal {
        id: Some(proposal_id),
        created_by_user_id: Some(created_by),
        ..proposal
    })
}

const PROPOSAL_SELECT: &str =
    "SELECT id::text AS id, bank_transaction_id::text AS bank_transaction_id, \
     matched_system_entity_id::text AS matched_system_entity_id, \
     match_confidence::text AS match_confidence, \
     proposed_amount::text AS proposed_amount, outcome, \
     created_by_user_id::text AS created_by_user_id, created_at \
     FROM ai_reconciliation_proposals";

fn row_to_proposal(row: sea_orm::QueryResult) -> Result<ReconciliationProposal> {
    Ok(ReconciliationProposal {
        id: Some(parse_uuid(row.try_get("", "id").map_err(db_err)?)?),
        bank_transaction_id: parse_uuid(row.try_get("", "bank_transaction_id").map_err(db_err)?)?,
        matched_system_entity_id: parse_uuid(
            row.try_get("", "matched_system_entity_id")
                .map_err(db_err)?,
        )?,
        match_confidence: Decimal::from_str(
            &row.try_get::<String>("", "match_confidence")
                .map_err(db_err)?,
        )
        .unwrap_or(Decimal::ZERO),
        proposed_amount: money_to_string(
            row.try_get::<Option<String>>("", "proposed_amount")
                .map_err(db_err)?,
        )?,
        outcome: row.try_get("", "outcome").map_err(db_err)?,
        created_by_user_id: row
            .try_get::<Option<String>>("", "created_by_user_id")
            .map_err(db_err)?
            .map(parse_uuid)
            .transpose()?,
        created_at: row
            .try_get::<Option<DateTime<Utc>>>("", "created_at")
            .map_err(db_err)?,
    })
}

/// Read one proposal from the acting tenant's scope; NotFound outside it.
pub async fn read_proposal(
    registry: &DbRegistry,
    ctx: &TenantContext,
    proposal_id: Uuid,
) -> Result<ReconciliationProposal> {
    scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            let row = crate::db::observe::query_one(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    format!("{PROPOSAL_SELECT} WHERE id = $1::uuid"),
                    [proposal_id.to_string().into()],
                ),
            )
            .await
            .map_err(db_err)?;
            match row {
                Some(row) => row_to_proposal(row),
                None => Err(CopilotStoreError::NotFound(proposal_id.to_string())),
            }
        })
    })
    .await
}

/// Record a human ACCEPTED/REJECTED outcome; returns the updated row.
pub async fn set_proposal_outcome(
    registry: &DbRegistry,
    ctx: &TenantContext,
    proposal_id: Uuid,
    outcome: &str,
) -> Result<ReconciliationProposal> {
    let outcome = outcome.to_string();
    scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            crate::db::observe::execute(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    "UPDATE ai_reconciliation_proposals SET outcome = $1 WHERE id = $2::uuid",
                    [outcome.into(), proposal_id.to_string().into()],
                ),
            )
            .await
            .map_err(db_err)?;
            let row = crate::db::observe::query_one(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    format!("{PROPOSAL_SELECT} WHERE id = $1::uuid"),
                    [proposal_id.to_string().into()],
                ),
            )
            .await
            .map_err(db_err)?;
            match row {
                Some(row) => row_to_proposal(row),
                None => Err(CopilotStoreError::NotFound(proposal_id.to_string())),
            }
        })
    })
    .await
}

// ---------------------------------------------------------------------------
// Chat sessions / turns
// ---------------------------------------------------------------------------

/// Persist a chat turn; the owning session is created on first use
/// (ON CONFLICT DO NOTHING), owner derived from `ctx`.
///
/// Concurrency/ownership hardening:
/// * The session row is claimed (or verified) under `SELECT ... FOR UPDATE`,
///   serializing concurrent turns for one session — `turn_index` is then
///   assigned server-side as `MAX(turn_index)+1` inside that lock, so a
///   caller-supplied index can't collide or be trusted.
/// * An existing session owned by a different user surfaces as NotFound —
///   ownership is never inferred from "knows the UUID".
pub async fn save_chat_turn(
    registry: &DbRegistry,
    ctx: &TenantContext,
    session_id: Uuid,
    turn: ChatTurn,
) -> Result<ChatTurn> {
    let turn_id = turn.id.unwrap_or_else(Uuid::new_v4);
    let owner = parse_user_uuid(&ctx.user_id)?;
    let user_message = turn.user_message.clone();
    let assistant_answer = turn.assistant_answer.clone();
    let proposed_action = turn.proposed_action.clone();
    let action_outcome = turn.action_outcome.clone();

    let turn_index =
        scoped(registry, ctx, move |tx| {
            Box::pin(async move {
                crate::db::observe::execute(tx, Statement::from_sql_and_values(
                DbBackend::Postgres,
                "INSERT INTO ai_chat_sessions (id, owner_user_id) VALUES ($1::uuid, $2::uuid) \
                 ON CONFLICT (id) DO NOTHING",
                [session_id.to_string().into(), owner.to_string().into()],
            ))
            .await
            .map_err(db_err)?;
                // Lock the session row: serializes concurrent writers AND pins
                // the owner check to the row that exists (not the insert's
                // ON CONFLICT ambiguity).
                let session_row = crate::db::observe::query_one(
                    tx,
                    Statement::from_sql_and_values(
                        DbBackend::Postgres,
                        "SELECT owner_user_id::text AS owner_user_id \
                     FROM ai_chat_sessions WHERE id = $1::uuid FOR UPDATE",
                        [session_id.to_string().into()],
                    ),
                )
                .await
                .map_err(db_err)?;
                let row_owner: String = session_row
                    .and_then(|r| r.try_get("", "owner_user_id").ok())
                    .ok_or_else(|| CopilotStoreError::NotFound(session_id.to_string()))?;
                if row_owner != owner.to_string() {
                    // Foreign session — indistinguishable from absent.
                    return Err(CopilotStoreError::NotFound(session_id.to_string()));
                }

                // Server-assigned sequence under the row lock — the UNIQUE
                // (session_id, turn_index) constraint can't be raced.
                let next_row = crate::db::observe::query_one(
                    tx,
                    Statement::from_sql_and_values(
                        DbBackend::Postgres,
                        "SELECT COALESCE(MAX(turn_index) + 1, 0) AS next_index \
                     FROM ai_chat_turns WHERE session_id = $1::uuid",
                        [session_id.to_string().into()],
                    ),
                )
                .await
                .map_err(db_err)?;
                let turn_index: i32 = next_row
                    .and_then(|r| r.try_get("", "next_index").ok())
                    .ok_or_else(|| storage_err("turn index row missing"))?;

                crate::db::observe::execute(
                    tx,
                    Statement::from_sql_and_values(
                        DbBackend::Postgres,
                        "INSERT INTO ai_chat_turns \
                 (id, session_id, turn_index, user_message, assistant_answer, \
                  proposed_action, action_outcome) \
                 VALUES ($1::uuid, $2::uuid, $3, $4, $5, $6, $7)",
                        [
                            turn_id.to_string().into(),
                            session_id.to_string().into(),
                            turn_index.into(),
                            user_message.into(),
                            assistant_answer.into(),
                            proposed_action.into(),
                            action_outcome.into(),
                        ],
                    ),
                )
                .await
                .map_err(db_err)?;
                Ok(turn_index)
            })
        })
        .await?;

    Ok(ChatTurn {
        id: Some(turn_id),
        turn_index,
        ..turn
    })
}

/// Read one session with turns ordered by turn_index; NotFound when absent
/// OR owned by a different user (cross-owner reads never leak existence).
pub async fn read_session(
    registry: &DbRegistry,
    ctx: &TenantContext,
    session_id: Uuid,
) -> Result<ChatSession> {
    let owner = parse_user_uuid(&ctx.user_id)?;
    scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            let session_row = crate::db::observe::query_one(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    "SELECT id::text AS id, owner_user_id::text AS owner_user_id, title, \
                     created_at FROM ai_chat_sessions \
                     WHERE id = $1::uuid AND owner_user_id = $2::uuid",
                    [session_id.to_string().into(), owner.to_string().into()],
                ),
            )
            .await
            .map_err(db_err)?;
            let Some(session_row) = session_row else {
                return Err(CopilotStoreError::NotFound(session_id.to_string()));
            };
            let mut session = ChatSession {
                id: parse_uuid(session_row.try_get("", "id").map_err(db_err)?)?,
                owner_user_id: session_row
                    .try_get::<Option<String>>("", "owner_user_id")
                    .map_err(db_err)?
                    .map(parse_uuid)
                    .transpose()?,
                title: session_row
                    .try_get::<Option<String>>("", "title")
                    .map_err(db_err)?,
                turns: Vec::new(),
                created_at: session_row
                    .try_get::<Option<DateTime<Utc>>>("", "created_at")
                    .map_err(db_err)?,
            };

            let turn_rows = crate::db::observe::query_all(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    "SELECT id::text AS id, turn_index, user_message, assistant_answer, \
                     proposed_action, action_outcome, created_at \
                     FROM ai_chat_turns WHERE session_id = $1::uuid ORDER BY turn_index ASC",
                    [session_id.to_string().into()],
                ),
            )
            .await
            .map_err(db_err)?;
            for row in turn_rows {
                session.turns.push(ChatTurn {
                    id: Some(parse_uuid(row.try_get("", "id").map_err(db_err)?)?),
                    turn_index: row.try_get("", "turn_index").map_err(db_err)?,
                    user_message: row.try_get("", "user_message").map_err(db_err)?,
                    assistant_answer: row.try_get("", "assistant_answer").map_err(db_err)?,
                    proposed_action: row
                        .try_get::<Option<String>>("", "proposed_action")
                        .map_err(db_err)?,
                    action_outcome: row
                        .try_get::<Option<String>>("", "action_outcome")
                        .map_err(db_err)?,
                    created_at: row
                        .try_get::<Option<DateTime<Utc>>>("", "created_at")
                        .map_err(db_err)?,
                });
            }
            Ok(session)
        })
    })
    .await
}

// ---------------------------------------------------------------------------
// Automation definitions / runs
// ---------------------------------------------------------------------------

const DEFINITION_SELECT: &str =
    "SELECT id::text AS id, owner_user_id::text AS owner_user_id, name, \
     trigger::text AS \"trigger\", steps::text AS steps, action::text AS action, \
     required_scope, created_at FROM ai_automation_definitions";

fn row_to_definition(row: sea_orm::QueryResult) -> Result<AutomationDefinition> {
    let decode_json =
        |raw: std::result::Result<String, sea_orm::DbErr>| -> Result<serde_json::Value> {
            serde_json::from_str(&raw.map_err(db_err)?)
                .map_err(|e| storage_err(format!("json decode: {e}")))
        };
    Ok(AutomationDefinition {
        id: Some(parse_uuid(row.try_get("", "id").map_err(db_err)?)?),
        owner_user_id: row
            .try_get::<Option<String>>("", "owner_user_id")
            .map_err(db_err)?
            .map(parse_uuid)
            .transpose()?,
        name: row.try_get("", "name").map_err(db_err)?,
        trigger: decode_json(row.try_get("", "trigger"))?,
        steps: decode_json(row.try_get("", "steps"))?,
        action: decode_json(row.try_get("", "action"))?,
        required_scope: row
            .try_get::<Option<String>>("", "required_scope")
            .map_err(db_err)?,
        created_at: row
            .try_get::<Option<DateTime<Utc>>>("", "created_at")
            .map_err(db_err)?,
    })
}

/// Persist an automation definition (JSONB round-trip parity).
pub async fn save_automation(
    registry: &DbRegistry,
    ctx: &TenantContext,
    definition: AutomationDefinition,
) -> Result<AutomationDefinition> {
    let definition_id = definition.id.unwrap_or_else(Uuid::new_v4);
    let owner = parse_user_uuid(&ctx.user_id)?;
    let name = definition.name.clone();
    let trigger = serde_json::to_string(&definition.trigger).expect("trigger json");
    let steps = serde_json::to_string(&definition.steps).expect("steps json");
    let action = serde_json::to_string(&definition.action).expect("action json");
    let required_scope = definition.required_scope.clone();

    scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            crate::db::observe::execute(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    "INSERT INTO ai_automation_definitions \
                 (id, owner_user_id, name, trigger, steps, action, required_scope) \
                 VALUES ($1::uuid, $2::uuid, $3, $4::jsonb, $5::jsonb, $6::jsonb, $7)",
                    [
                        definition_id.to_string().into(),
                        owner.to_string().into(),
                        name.into(),
                        trigger.into(),
                        steps.into(),
                        action.into(),
                        required_scope.into(),
                    ],
                ),
            )
            .await
            .map_err(db_err)?;
            Ok(())
        })
    })
    .await?;

    Ok(AutomationDefinition {
        id: Some(definition_id),
        owner_user_id: Some(owner),
        ..definition
    })
}

/// Read back one persisted definition from the tenant scope.
pub async fn read_automation(
    registry: &DbRegistry,
    ctx: &TenantContext,
    definition_id: Uuid,
) -> Result<AutomationDefinition> {
    scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            let row = crate::db::observe::query_one(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    format!("{DEFINITION_SELECT} WHERE id = $1::uuid"),
                    [definition_id.to_string().into()],
                ),
            )
            .await
            .map_err(db_err)?;
            match row {
                Some(row) => row_to_definition(row),
                None => Err(CopilotStoreError::NotFound(definition_id.to_string())),
            }
        })
    })
    .await
}

/// Every automation definition in the acting tenant's scope (oldest first).
pub async fn list_automations(
    registry: &DbRegistry,
    ctx: &TenantContext,
) -> Result<Vec<AutomationDefinition>> {
    scoped(registry, ctx, |tx| {
        Box::pin(async move {
            let rows = crate::db::observe::query_all(
                tx,
                Statement::from_string(
                    DbBackend::Postgres,
                    format!("{DEFINITION_SELECT} ORDER BY created_at ASC"),
                ),
            )
            .await
            .map_err(db_err)?;
            let mut out = Vec::with_capacity(rows.len());
            for row in rows {
                out.push(row_to_definition(row)?);
            }
            Ok(out)
        })
    })
    .await
}

const RUN_SELECT: &str = "SELECT id::text AS id, definition_id::text AS definition_id, status, \
     submitted_action_ref::text AS submitted_action_ref, started_at, finished_at \
     FROM ai_automation_runs";

fn row_to_run(row: sea_orm::QueryResult) -> Result<AutomationRun> {
    Ok(AutomationRun {
        id: parse_uuid(row.try_get("", "id").map_err(db_err)?)?,
        definition_id: parse_uuid(row.try_get("", "definition_id").map_err(db_err)?)?,
        status: row.try_get("", "status").map_err(db_err)?,
        submitted_action_ref: row
            .try_get::<Option<String>>("", "submitted_action_ref")
            .map_err(db_err)?
            .map(parse_uuid)
            .transpose()?,
        started_at: row
            .try_get::<Option<DateTime<Utc>>>("", "started_at")
            .map_err(db_err)?,
        finished_at: row
            .try_get::<Option<DateTime<Utc>>>("", "finished_at")
            .map_err(db_err)?,
    })
}

/// Create an in-flight RUNNING run in the owning tenant's scope.
pub async fn create_run(
    registry: &DbRegistry,
    ctx: &TenantContext,
    definition_id: Uuid,
) -> Result<AutomationRun> {
    let run_id = Uuid::new_v4();
    scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            crate::db::observe::execute(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    "INSERT INTO ai_automation_runs (id, definition_id, status) \
                 VALUES ($1::uuid, $2::uuid, 'RUNNING')",
                    [run_id.to_string().into(), definition_id.to_string().into()],
                ),
            )
            .await
            .map_err(db_err)?;
            let row = crate::db::observe::query_one(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    format!("{RUN_SELECT} WHERE id = $1::uuid"),
                    [run_id.to_string().into()],
                ),
            )
            .await
            .map_err(db_err)?;
            row.map(row_to_run)
                .ok_or_else(|| CopilotStoreError::NotFound(run_id.to_string()))?
        })
    })
    .await
}

/// Finalize a run with exactly ONE terminal status (+ submission ref).
pub async fn finalize_run(
    registry: &DbRegistry,
    ctx: &TenantContext,
    run_id: Uuid,
    status: &str,
    submitted_action_ref: Option<Uuid>,
) -> Result<AutomationRun> {
    let status = status.to_string();
    scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            crate::db::observe::execute(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    "UPDATE ai_automation_runs SET status = $1, \
                 submitted_action_ref = $2::uuid, finished_at = NOW() WHERE id = $3::uuid",
                    [
                        status.into(),
                        submitted_action_ref.map(|u| u.to_string()).into(),
                        run_id.to_string().into(),
                    ],
                ),
            )
            .await
            .map_err(db_err)?;
            let row = crate::db::observe::query_one(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    format!("{RUN_SELECT} WHERE id = $1::uuid"),
                    [run_id.to_string().into()],
                ),
            )
            .await
            .map_err(db_err)?;
            row.map(row_to_run)
                .ok_or_else(|| CopilotStoreError::NotFound(run_id.to_string()))?
        })
    })
    .await
}

// ---------------------------------------------------------------------------
// Append-only audit
// ---------------------------------------------------------------------------

/// Insert an append-only audit record — the ONLY path touching
/// `ai_action_audit`. Identity derives solely from `ctx`. Callers translate
/// any failure into an AuditUnavailableError so the action blocks (fail closed).
pub async fn append_audit(
    registry: &DbRegistry,
    ctx: &TenantContext,
    record: AIActionAuditRecord,
) -> std::result::Result<AIActionAuditRecord, crate::errors::PersistenceError> {
    let record_id = record.id.unwrap_or_else(Uuid::new_v4);
    let tenant_id = Uuid::parse_str(&ctx.tenant_id)
        .map_err(|e| crate::errors::PersistenceError::Storage(format!("tenant_id: {e}")))?;
    let user_id = Uuid::parse_str(&ctx.user_id)
        .map_err(|e| crate::errors::PersistenceError::Storage(format!("user_id: {e}")))?;
    let capability = record.capability.clone();
    let action_kind = record.action_kind.clone();
    let operation_ref = record.operation_ref.clone();
    let lm_invocation_ref = record.lm_invocation_ref.clone();

    let target = db::routing::resolve_target(registry, ctx).await?;
    db::with_tenant_connection::<(), crate::errors::PersistenceError, _>(registry, target, |tx| {
        Box::pin(async move {
            crate::db::observe::execute(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    "INSERT INTO ai_action_audit \
                 (id, tenant_id, user_id, capability, action_kind, operation_ref, \
                  lm_invocation_ref) \
                 VALUES ($1::uuid, $2::uuid, $3::uuid, $4, $5, $6, $7)",
                    [
                        record_id.to_string().into(),
                        tenant_id.to_string().into(),
                        user_id.to_string().into(),
                        capability.into(),
                        action_kind.into(),
                        operation_ref.into(),
                        lm_invocation_ref.into(),
                    ],
                ),
            )
            .await
            .map_err(db::routing::db_err)?;
            Ok(())
        })
    })
    .await?;

    Ok(AIActionAuditRecord {
        id: Some(record_id),
        tenant_id: Some(tenant_id),
        user_id: Some(user_id),
        ..record
    })
}
