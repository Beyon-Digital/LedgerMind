//! Typed durable automation — `agent_automations` (§16.4).
//!
//! The state machine:
//!
//! ```text
//!   register / import ──► NEEDS_REVIEW ──activate──► ACTIVE ──► EXHAUSTED
//!        (UNMAPPED) ──► DISABLED          │   ▲               ▲
//!                          ▲    suspend───┘   │ resume        │ cancel
//!                          └──────────────────┴────── disable ┘
//!                                        cancel  ──► CANCELLED (terminal)
//! ```
//!
//! Discipline:
//!   * rows land NEEDS_REVIEW (native) or DISABLED (unmapped legacy);
//!     `activate` is a capability-gated human transition that re-runs the
//!     profile gate — an imported row can never self-activate;
//!   * `dispatch_due` claims due ACTIVE rows `FOR UPDATE SKIP LOCKED`,
//!     advances `run_seq`/`next_due_at`, and enqueues one typed
//!     `agent.automation.run` job each — the P08 row is the canonical run
//!     journal (leases, budgets, event ordering, cancellation);
//!   * `cancel` marks the definition terminal and requests cancellation
//!     on every outstanding queued/leased job it emitted;
//!   * every write is row_version-CAS'd and identity fields are frozen
//!     by the row guard.

use chrono::{DateTime, Utc};
use sea_orm::{ConnectionTrait, DatabaseTransaction};
use uuid::Uuid;

use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::jobs::queue::{self, NewJob};

use super::error::EnterpriseError;
use super::gate;
use super::profiles;
use super::rowutil::{
    opt_bool, opt_i32, opt_i64, opt_str, opt_uuid, req_json, req_str, req_uuid, stmt, ts,
};
use super::types::*;

// ---------------------------------------------------------------------------
// Row codec
// ---------------------------------------------------------------------------

const AUTOMATION_COLS: &str = "automation_id::text AS automation_id, \
     tenant_id::text AS tenant_id, entity_id::text AS entity_id, \
     book_id::text AS book_id, name, profile_id, \
     worker_principal_id::text AS worker_principal_id, \
     schedule_kind, schedule::text AS schedule, action_kind, \
     action::text AS action, approval_mode, max_runs, runs_count, \
     run_seq, state, mapping_status, source, \
     legacy_definition_id::text AS legacy_definition_id, \
     import_report::text AS import_report, \
     next_due_at, last_job_id::text AS last_job_id, cancel_requested, \
     row_version, created_utc, created_by_kind, created_by_id, \
     updated_utc, updated_by_kind, updated_by_id";

fn decode_automation(row: &sea_orm::QueryResult) -> Result<AutomationRow, EnterpriseError> {
    Ok(AutomationRow {
        automation_id: req_uuid(opt_str(row, "automation_id")?, "automation_id")?,
        tenant_id: req_uuid(opt_str(row, "tenant_id")?, "tenant_id")?,
        entity_id: req_uuid(opt_str(row, "entity_id")?, "entity_id")?,
        book_id: opt_uuid(opt_str(row, "book_id")?, "book_id")?,
        name: req_str(row, "name")?,
        profile_id: req_str(row, "profile_id")?,
        worker_principal_id: req_uuid(opt_str(row, "worker_principal_id")?, "worker_principal_id")?,
        schedule_kind: ScheduleKind::parse(&req_str(row, "schedule_kind")?)
            .ok_or_else(|| EnterpriseError::dependency("schedule_kind_decode"))?,
        schedule: req_json(opt_str(row, "schedule")?, "schedule")?,
        action_kind: ActionKind::parse(&req_str(row, "action_kind")?)
            .ok_or_else(|| EnterpriseError::dependency("action_kind_decode"))?,
        action: req_json(opt_str(row, "action")?, "action")?,
        approval_mode: ApprovalMode::parse(&req_str(row, "approval_mode")?)
            .ok_or_else(|| EnterpriseError::dependency("approval_mode_decode"))?,
        max_runs: opt_i32(row, "max_runs")?,
        runs_count: opt_i32(row, "runs_count")?,
        run_seq: opt_i64(row, "run_seq")?,
        state: AutomationState::parse(&req_str(row, "state")?)
            .ok_or_else(|| EnterpriseError::dependency("state_decode"))?,
        mapping_status: MappingStatus::parse(&req_str(row, "mapping_status")?)
            .ok_or_else(|| EnterpriseError::dependency("mapping_status_decode"))?,
        source: AutomationSource::parse(&req_str(row, "source")?)
            .ok_or_else(|| EnterpriseError::dependency("source_decode"))?,
        legacy_definition_id: opt_uuid(
            opt_str(row, "legacy_definition_id")?,
            "legacy_definition_id",
        )?,
        import_report: req_json(opt_str(row, "import_report")?, "import_report")?,
        next_due_at: ts(row, "next_due_at"),
        last_job_id: opt_uuid(opt_str(row, "last_job_id")?, "last_job_id")?,
        cancel_requested: opt_bool(row, "cancel_requested")?,
        row_version: opt_i64(row, "row_version")?,
        created_utc: ts(row, "created_utc"),
        created_by_kind: req_str(row, "created_by_kind")?,
        created_by_id: req_str(row, "created_by_id")?,
        updated_utc: ts(row, "updated_utc"),
        updated_by_kind: opt_str(row, "updated_by_kind")?,
        updated_by_id: opt_str(row, "updated_by_id")?,
    })
}

/// Reads by PK — entity-fenced when `entity_id` is `Some`.
pub async fn get(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    automation_id: &Uuid,
) -> Result<Option<AutomationRow>, EnterpriseError> {
    let row = tx
        .query_one(stmt(
            &format!(
                "SELECT {AUTOMATION_COLS} FROM agent_automations \
                 WHERE automation_id = $1::uuid AND entity_id = $2::uuid"
            ),
            vec![
                automation_id.to_string().into(),
                entity_id.to_string().into(),
            ],
        ))
        .await
        .map_err(EnterpriseError::storage)?;
    row.as_ref().map(decode_automation).transpose()
}

/// List — bounded, newest first.
pub async fn list(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    state: Option<AutomationState>,
    limit: i64,
) -> Result<Vec<AutomationRow>, EnterpriseError> {
    let limit = limit.clamp(1, 500);
    let rows = match state {
        Some(st) => {
            tx.query_all(stmt(
                &format!(
                    "SELECT {AUTOMATION_COLS} FROM agent_automations \
                     WHERE entity_id = $1::uuid AND state = $2 \
                     ORDER BY created_utc DESC, automation_id LIMIT $3"
                ),
                vec![
                    entity_id.to_string().into(),
                    st.as_str().into(),
                    limit.into(),
                ],
            ))
            .await
        }
        None => {
            tx.query_all(stmt(
                &format!(
                    "SELECT {AUTOMATION_COLS} FROM agent_automations \
                     WHERE entity_id = $1::uuid \
                     ORDER BY created_utc DESC, automation_id LIMIT $2"
                ),
                vec![entity_id.to_string().into(), limit.into()],
            ))
            .await
        }
    }
    .map_err(EnterpriseError::storage)?;
    rows.iter().map(decode_automation).collect()
}

// ---------------------------------------------------------------------------
// Validation
// ---------------------------------------------------------------------------

fn parse_rfc3339(v: &serde_json::Value, field: &str) -> Result<DateTime<Utc>, EnterpriseError> {
    let s = v
        .as_str()
        .ok_or_else(|| EnterpriseError::forbidden(format!("schedule_invalid:{field}")))?;
    DateTime::parse_from_rfc3339(s)
        .map(|dt| dt.with_timezone(&Utc))
        .map_err(|_| EnterpriseError::forbidden(format!("schedule_invalid:{field}:{s}")))
}

/// The validated action material — `(tool_id, args)` for TOOL_* kinds.
fn action_tool(
    action: &serde_json::Value,
) -> Result<Option<(&str, serde_json::Value)>, EnterpriseError> {
    let obj = action
        .as_object()
        .ok_or_else(|| EnterpriseError::forbidden("action_invalid:not_object"))?;
    let Some(tool_id) = obj.get("tool_id").and_then(|v| v.as_str()) else {
        return Ok(None);
    };
    let args = obj
        .get("args")
        .cloned()
        .unwrap_or_else(|| serde_json::json!({}));
    Ok(Some((tool_id, args)))
}

/// The full profile×contract check for an action, as `register`,
/// `activate`, and the emitted job's handler all run it. `tool_id` +
/// `args` may be overridden (activation re-derives them from the row).
pub(crate) fn validate_action(
    profile: &profiles::AgentProfile,
    action_kind: ActionKind,
    action: &serde_json::Value,
) -> Result<(), EnterpriseError> {
    match action_kind {
        ActionKind::None => Ok(()),
        ActionKind::ToolRead | ActionKind::ToolPreview => {
            let Some((tool_id, _args)) = action_tool(action)? else {
                return Err(EnterpriseError::forbidden("action_missing:tool_id"));
            };
            let contract = profiles::contract_for(tool_id).ok_or_else(|| {
                EnterpriseError::feature_unavailable(format!("unknown_tool:{tool_id}"))
            })?;
            // The action kind must agree with the contract's own effect
            // class — a TOOL_READ action naming a preview tool can never
            // launder a preview into a read lane.
            let expected = match contract.effect {
                super::super::sme::EffectClass::Read => ActionKind::ToolRead,
                super::super::sme::EffectClass::Preview => ActionKind::ToolPreview,
            };
            if expected != action_kind {
                return Err(EnterpriseError::forbidden(format!(
                    "action_kind_mismatch:{}:{}",
                    action_kind.as_str(),
                    contract.id
                )));
            }
            gate::check_action(profile, contract, action_kind.mode())
        }
    }
}

/// Validate + normalize a typed schedule payload, returning the first
/// `next_due_at`.
pub(crate) fn validate_schedule(
    kind: ScheduleKind,
    schedule: &serde_json::Value,
) -> Result<Option<DateTime<Utc>>, EnterpriseError> {
    match kind {
        ScheduleKind::None => {
            let empty =
                schedule.is_null() || schedule.as_object().map(|o| o.is_empty()).unwrap_or(false);
            if !empty {
                return Err(EnterpriseError::forbidden("schedule_invalid:none_nonempty"));
            }
            Ok(None)
        }
        ScheduleKind::Once => {
            let at = schedule
                .get("at")
                .ok_or_else(|| EnterpriseError::forbidden("schedule_missing:at"))?;
            Ok(Some(parse_rfc3339(at, "at")?))
        }
        ScheduleKind::Interval => {
            let every = schedule
                .get("every_secs")
                .and_then(|v| v.as_i64())
                .ok_or_else(|| EnterpriseError::forbidden("schedule_missing:every_secs"))?;
            if !(MIN_INTERVAL_SECS..=MAX_INTERVAL_SECS).contains(&every) {
                return Err(EnterpriseError::forbidden(format!(
                    "schedule_bounds:every_secs:{every}"
                )));
            }
            let anchor = match schedule.get("anchor_at") {
                None | Some(serde_json::Value::Null) => None,
                Some(v) => Some(parse_rfc3339(v, "anchor_at")?),
            };
            Ok(Some(anchor.unwrap_or_else(|| {
                Utc::now() + chrono::Duration::seconds(every)
            })))
        }
    }
}

/// The next `next_due_at` after a dispatch — `None` ends the schedule.
pub(crate) fn advance_schedule(
    kind: ScheduleKind,
    schedule: &serde_json::Value,
) -> Result<Option<DateTime<Utc>>, EnterpriseError> {
    match kind {
        ScheduleKind::Interval => {
            let every = schedule
                .get("every_secs")
                .and_then(|v| v.as_i64())
                .ok_or_else(|| EnterpriseError::dependency("schedule_every_secs_missing"))?;
            Ok(Some(Utc::now() + chrono::Duration::seconds(every)))
        }
        // ONCE fires once; NONE never fires.
        _ => Ok(None),
    }
}

// ---------------------------------------------------------------------------
// register
// ---------------------------------------------------------------------------

/// `agent.automation.register` (tx half) — validate, insert NEEDS_REVIEW.
/// Same (entity_id, name) + identical content dedupes onto the existing
/// row; same name + different content is `IDEMPOTENCY_CONFLICT`.
pub async fn register(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    new: &NewAutomation,
) -> Result<(AutomationRow, bool), EnterpriseError> {
    if new.name.is_empty() || new.name.len() > MAX_NAME_LEN {
        return Err(EnterpriseError::forbidden("name_bounds"));
    }
    let profile = profiles::profile(&new.profile_id).ok_or_else(|| {
        EnterpriseError::feature_unavailable(format!("unknown_profile:{}", new.profile_id))
    })?;
    if new.max_runs < 1 || new.max_runs > MAX_RUNS_CAP {
        return Err(EnterpriseError::forbidden(format!(
            "max_runs_bounds:{}",
            new.max_runs
        )));
    }
    if new.action_kind == ActionKind::None {
        return Err(EnterpriseError::forbidden("action_inert:none"));
    }
    validate_action(profile, new.action_kind, &new.action)?;
    // approval_mode NONE is only meaningful for read emissions.
    if new.approval_mode == ApprovalMode::None && new.action_kind != ActionKind::ToolRead {
        return Err(EnterpriseError::forbidden(
            "approval_mode_none_requires_tool_read",
        ));
    }
    let next_due_at = validate_schedule(new.schedule_kind, &new.schedule)?;

    // Dedupe on (entity_id, name).
    let existing = tx
        .query_one(stmt(
            &format!(
                "SELECT {AUTOMATION_COLS} FROM agent_automations \
                 WHERE entity_id = $1::uuid AND name = $2"
            ),
            vec![ctx.entity_id().to_string().into(), new.name.clone().into()],
        ))
        .await
        .map_err(EnterpriseError::storage)?;
    if let Some(row) = &existing {
        let row = decode_automation(row)?;
        let same = row.profile_id == new.profile_id
            && row.worker_principal_id == new.worker_principal_id
            && row.schedule_kind == new.schedule_kind
            && row.schedule == new.schedule
            && row.action_kind == new.action_kind
            && row.action == new.action
            && row.approval_mode == new.approval_mode
            && row.max_runs == new.max_runs
            && row.book_id == new.book_id;
        if !same {
            return Err(EnterpriseError::idempotency_conflict(format!(
                "automation_name_conflict:{}",
                new.name
            )));
        }
        return Ok((row, true));
    }

    let automation_id = Uuid::new_v4();
    let (kind, id) = (ctx.principal().kind_str(), ctx.principal().id());
    tx.execute(stmt(
        "INSERT INTO agent_automations \
         (automation_id, tenant_id, entity_id, book_id, name, profile_id, \
          worker_principal_id, schedule_kind, schedule, action_kind, action, \
          approval_mode, max_runs, state, mapping_status, source, \
          next_due_at, created_by_kind, created_by_id) \
         VALUES ($1::uuid, $2::uuid, $3::uuid, $4::uuid, $5, $6, $7::uuid, \
          $8, $9::jsonb, $10, $11::jsonb, $12, $13, 'NEEDS_REVIEW', 'MAPPED', \
          'NATIVE', $14::timestamptz, $15, $16)",
        vec![
            automation_id.to_string().into(),
            ctx.tenant_id().to_string().into(),
            ctx.entity_id().to_string().into(),
            new.book_id.map(|u| u.to_string()).into(),
            new.name.clone().into(),
            new.profile_id.clone().into(),
            new.worker_principal_id.to_string().into(),
            new.schedule_kind.as_str().into(),
            new.schedule.to_string().into(),
            new.action_kind.as_str().into(),
            new.action.to_string().into(),
            new.approval_mode.as_str().into(),
            new.max_runs.into(),
            next_due_at.map(|t| t.to_rfc3339()).into(),
            kind.into(),
            id.to_string().into(),
        ],
    ))
    .await
    .map_err(EnterpriseError::storage)?;

    let row = get(tx, &ctx.entity_id(), &automation_id)
        .await?
        .ok_or_else(|| EnterpriseError::dependency("automation_vanished"))?;
    Ok((row, false))
}

// ---------------------------------------------------------------------------
// Transitions — row_version CAS; every write re-checks the gate.
// ---------------------------------------------------------------------------

async fn transition(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    automation_id: &Uuid,
    expect_version: i64,
    apply: impl Fn(&AutomationRow) -> Result<(AutomationState, Option<DateTime<Utc>>), EnterpriseError>,
) -> Result<AutomationRow, EnterpriseError> {
    let row = get(tx, &ctx.entity_id(), automation_id)
        .await?
        .ok_or_else(|| EnterpriseError::not_found("agent_automations", automation_id))?;
    if row.row_version != expect_version {
        return Err(EnterpriseError::version_conflict(format!(
            "automation_version:{automation_id}:{}",
            row.row_version
        )));
    }
    let (to, next_due_at) = apply(&row)?;
    let (kind, id) = (ctx.principal().kind_str(), ctx.principal().id());
    let updated = tx
        .query_one(stmt(
            &format!(
                "UPDATE agent_automations SET \
                 state = $3, next_due_at = $4::timestamptz, \
                 updated_utc = NOW(), updated_by_kind = $5, updated_by_id = $6, \
                 row_version = row_version + 1 \
                 WHERE automation_id = $1::uuid AND row_version = $2 \
                 RETURNING {AUTOMATION_COLS}"
            ),
            vec![
                automation_id.to_string().into(),
                row.row_version.into(),
                to.as_str().into(),
                next_due_at.map(|t| t.to_rfc3339()).into(),
                kind.into(),
                id.to_string().into(),
            ],
        ))
        .await
        .map_err(EnterpriseError::storage)?;
    match updated {
        Some(r) => decode_automation(&r),
        None => Err(EnterpriseError::version_conflict(format!(
            "automation_version:{automation_id}:lost"
        ))),
    }
}

/// `agent.automation.activate` (tx half) — NEEDS_REVIEW|SUSPENDED →
/// ACTIVE. Requires `MAPPED` semantics and re-runs the full
/// profile×contract gate against the stored action — an imported row's
/// activation is where its mapping is proven.
pub async fn activate(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    automation_id: &Uuid,
    expect_version: i64,
) -> Result<AutomationRow, EnterpriseError> {
    transition(tx, ctx, automation_id, expect_version, |row| {
        if row.mapping_status != MappingStatus::Mapped {
            return Err(EnterpriseError::forbidden(format!(
                "automation_unmapped:{automation_id}"
            )));
        }
        if row.action_kind == ActionKind::None {
            return Err(EnterpriseError::forbidden(format!(
                "action_inert:{automation_id}"
            )));
        }
        match row.state {
            AutomationState::NeedsReview | AutomationState::Suspended => {
                let profile = profiles::profile(&row.profile_id).ok_or_else(|| {
                    EnterpriseError::feature_unavailable(format!(
                        "unknown_profile:{}",
                        row.profile_id
                    ))
                })?;
                validate_action(profile, row.action_kind, &row.action)?;
                let next = if row.state == AutomationState::Suspended {
                    // Resume: keep the stored next_due_at; an elapsed one
                    // fires immediately (bounded — the sweep caps batch).
                    row.next_due_at
                } else {
                    validate_schedule(row.schedule_kind, &row.schedule)?
                };
                Ok((AutomationState::Active, next))
            }
            other => Err(EnterpriseError::forbidden(format!(
                "state_transition:{}:{}",
                other.as_str(),
                AutomationState::Active.as_str()
            ))),
        }
    })
    .await
}

/// `agent.automation.suspend` (tx half) — ACTIVE → SUSPENDED.
pub async fn suspend(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    automation_id: &Uuid,
    expect_version: i64,
) -> Result<AutomationRow, EnterpriseError> {
    transition(tx, ctx, automation_id, expect_version, |row| {
        match row.state {
            AutomationState::Active => Ok((AutomationState::Suspended, row.next_due_at)),
            other => Err(EnterpriseError::forbidden(format!(
                "state_transition:{}:{}",
                other.as_str(),
                AutomationState::Suspended.as_str()
            ))),
        }
    })
    .await
}

/// `agent.automation.disable` (tx half) — NEEDS_REVIEW|SUSPENDED|ACTIVE →
/// DISABLED. The explicit review outcome for an unsafe definition.
pub async fn disable(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    automation_id: &Uuid,
    expect_version: i64,
) -> Result<AutomationRow, EnterpriseError> {
    transition(tx, ctx, automation_id, expect_version, |row| {
        match row.state {
            AutomationState::NeedsReview | AutomationState::Suspended | AutomationState::Active => {
                Ok((AutomationState::Disabled, None))
            }
            other => Err(EnterpriseError::forbidden(format!(
                "state_transition:{}:{}",
                other.as_str(),
                AutomationState::Disabled.as_str()
            ))),
        }
    })
    .await
}

/// `agent.automation.cancel` (tx half) — any non-terminal state →
/// CANCELLED, plus cancellation requests on every outstanding emitted
/// job (pre-claim jobs cancel outright; leased ones carry the flag the
/// worker checks at finalize).
pub async fn cancel(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    automation_id: &Uuid,
    expect_version: i64,
) -> Result<AutomationRow, EnterpriseError> {
    let row = transition(tx, ctx, automation_id, expect_version, |row| {
        if row.state.is_terminal() {
            return Err(EnterpriseError::forbidden(format!(
                "state_transition:{}:{}",
                row.state.as_str(),
                AutomationState::Cancelled.as_str()
            )));
        }
        Ok((AutomationState::Cancelled, None))
    })
    .await?;

    // Flag the definition so a re-activation path can't exist — the row
    // guard requires row_version to advance on every write.
    tx.execute(stmt(
        "UPDATE agent_automations SET cancel_requested = TRUE, \
         row_version = row_version + 1 \
         WHERE automation_id = $1::uuid AND row_version = $2",
        vec![automation_id.to_string().into(), row.row_version.into()],
    ))
    .await
    .map_err(EnterpriseError::storage)?;

    // Cancel every non-terminal job this automation emitted — the dedupe
    // namespace `agent-automation:{id}:{seq}` identifies them exactly.
    let jobs = tx
        .query_all(stmt(
            "SELECT job_id::text AS job_id FROM jobs \
             WHERE input->>'automation_id' = $1 AND state IN ('QUEUED','LEASED')",
            vec![automation_id.to_string().into()],
        ))
        .await
        .map_err(EnterpriseError::storage)?;
    for j in &jobs {
        if let Some(id) = opt_uuid(opt_str(j, "job_id")?, "job_id")? {
            let _ = queue::request_cancel(tx, id).await?;
        }
    }
    Ok(row)
}

// ---------------------------------------------------------------------------
// The dispatch sweep — claim due rows, emit typed jobs
// ---------------------------------------------------------------------------

/// Claim due ACTIVE rows `FOR UPDATE SKIP LOCKED`, advance their
/// schedule markers, and enqueue one `agent.automation.run` job each —
/// inside the caller's tx so claim+emission commit atomically.
///
/// Emitted jobs carry the full action material so the handler never has
/// to re-derive it; the handler still re-reads the row and refuses when
/// the definition has since left ACTIVE/EXHAUSTED.
pub async fn dispatch_due(
    tx: &DatabaseTransaction,
    tenant_id: &Uuid,
    entity_id: &Uuid,
    limit: i64,
) -> Result<Vec<Dispatch>, EnterpriseError> {
    let limit = limit.clamp(1, MAX_DISPATCH_BATCH);
    let rows = tx
        .query_all(stmt(
            &format!(
                "SELECT {AUTOMATION_COLS} FROM agent_automations \
                 WHERE entity_id = $1::uuid AND state = 'ACTIVE' \
                   AND next_due_at IS NOT NULL AND next_due_at <= NOW() \
                   AND cancel_requested = FALSE \
                 ORDER BY next_due_at, automation_id \
                 LIMIT $2 FOR UPDATE SKIP LOCKED"
            ),
            vec![entity_id.to_string().into(), limit.into()],
        ))
        .await
        .map_err(EnterpriseError::storage)?;

    let mut out = Vec::with_capacity(rows.len());
    for r in &rows {
        let row = decode_automation(r)?;
        let run_seq = row.run_seq + 1;
        let runs_count = row.runs_count + 1;
        let budget_left = row.max_runs - runs_count;
        let next_due = if budget_left <= 0 {
            None
        } else {
            advance_schedule(row.schedule_kind, &row.schedule)?
        };
        let next_state = if next_due.is_none() || budget_left <= 0 {
            AutomationState::Exhausted
        } else {
            AutomationState::Active
        };

        let input = serde_json::json!({
            "automation_id": row.automation_id.to_string(),
            "run_seq": run_seq,
            "action_kind": row.action_kind.as_str(),
            "tool_id": row.action.get("tool_id"),
            "args": row.action.get("args").cloned().unwrap_or(serde_json::json!({})),
        });
        let enq = queue::enqueue(
            tx,
            tenant_id,
            &NewJob {
                handler: handler::AUTOMATION_RUN.to_string(),
                handler_version: handler::VERSION_V1,
                dedupe_key: format!("agent-automation:{}:{run_seq}", row.automation_id),
                input,
                entity_id: row.entity_id,
                book_id: row.book_id,
                command_id: None,
                effect_id: None,
                due_at: None,
                max_attempts: 4,
                correlation_id: Some(format!("agent-automation:{}", row.automation_id)),
                causation_id: None,
            },
        )
        .await?;

        tx.execute(stmt(
            "UPDATE agent_automations SET \
             run_seq = $2, runs_count = $3, next_due_at = $4::timestamptz, \
             state = $5, last_job_id = $6::uuid, updated_utc = NOW(), \
             row_version = row_version + 1 \
             WHERE automation_id = $1::uuid AND row_version = $7",
            vec![
                row.automation_id.to_string().into(),
                run_seq.into(),
                runs_count.into(),
                next_due.map(|t| t.to_rfc3339()).into(),
                next_state.as_str().into(),
                enq.job_id.to_string().into(),
                row.row_version.into(),
            ],
        ))
        .await
        .map_err(EnterpriseError::storage)?;

        out.push(Dispatch {
            automation_id: row.automation_id,
            run_seq,
            job_id: enq.job_id,
            deduplicated: enq.deduplicated,
        });
    }
    Ok(out)
}

/// The handler's row load — the in-tx authority check (the emitted job's
/// input is a *claim*, not authority).
pub async fn load_for_job(
    tx: &DatabaseTransaction,
    automation_id: &Uuid,
) -> Result<Option<AutomationRow>, EnterpriseError> {
    let row = tx
        .query_one(stmt(
            &format!(
                "SELECT {AUTOMATION_COLS} FROM agent_automations \
                 WHERE automation_id = $1::uuid"
            ),
            vec![automation_id.to_string().into()],
        ))
        .await
        .map_err(EnterpriseError::storage)?;
    row.as_ref().map(decode_automation).transpose()
}

/// Job-state lookup for tests/readers — the jobs table is the canonical
/// event journal for emitted runs.
pub async fn job_states(
    tx: &DatabaseTransaction,
    automation_id: &Uuid,
) -> Result<Vec<(Uuid, String)>, EnterpriseError> {
    let rows = tx
        .query_all(stmt(
            "SELECT job_id::text AS job_id, state::text AS state FROM jobs \
             WHERE input->>'automation_id' = $1 ORDER BY dedupe_key",
            vec![automation_id.to_string().into()],
        ))
        .await
        .map_err(EnterpriseError::storage)?;
    let mut out = Vec::with_capacity(rows.len());
    for r in &rows {
        let id = req_uuid(opt_str(r, "job_id")?, "job_id")?;
        out.push((id, req_str(r, "state")?));
    }
    Ok(out)
}
