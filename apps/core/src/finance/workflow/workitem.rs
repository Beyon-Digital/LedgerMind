//! WorkItem — the durable "thing needing human/agent attention" (§8.3).
//!
//! Created inside a command UoW, dedupe-stable per `(entity, dedupe_key)`,
//! claimed under the P08 lease triple (`lease_owner`/`lease_expiry`/
//! `fencing`) so two workers cannot own the same item, with recorded
//! terminal states. Sources are typed (`source_kind`/`source_id`/
//! `source_version`); resolution derives from the committed domain result —
//! `resolve_source_items` is the projection domain lanes call inside their
//! own UoW, never a free-floating "mark done".
//!
//! The `workitems`-channel drain (`sync_dead_letter_events`) consumes
//! `substrate.dead_lettered` events — claim → project → mark_delivered in
//! ONE transaction, so the projection commits atomically with the
//! delivery's terminal mark.

use chrono::{DateTime, Utc};
use sea_orm::{ConnectionTrait, DatabaseTransaction};
use uuid::Uuid;

use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::Invocation;
use crate::finance::jobs::{self, ClaimSpec, DeliveryRow};

use super::digest;
use super::error::WorkflowError;
use super::rowutil::{opt_json, opt_str, opt_uuid, req_str, req_uuid, stmt, truncate, ts};
use super::types::{
    ClaimOutcome, NewWorkItem, TransitionSpec, WorkItemRow, WorkItemStatus, MAX_JSON_BYTES,
    MAX_KEY_LEN, MAX_NAME_LEN, MAX_QUEUE_LEN, MAX_REASON_LEN, MAX_TOKEN_LEN, WORKITEMS_CHANNEL,
};

const COLUMNS: &str = "work_item_id::text AS work_item_id, entity_id::text AS entity_id, \
     book_id::text AS book_id, item_type, source_kind, source_id, source_version, title_key, \
     safe_parameters::text AS safe_parameters, reason_code, priority, due_at, queue, \
     status::text AS status, available_actions::text AS available_actions, \
     blocked_reasons::text AS blocked_reasons, evidence_refs::text AS evidence_refs, required, \
     dedupe_key, claimed_by::text AS claimed_by, lease_owner, lease_expiry, fencing, \
     snoozed_until, resolved_by, resolved_at, resolution, \
     resolution_command_id::text AS resolution_command_id, created_at, updated_at, row_version";

fn decode(row: &sea_orm::QueryResult) -> Result<WorkItemRow, WorkflowError> {
    let i32_col = |col: &str| -> Result<Option<i32>, WorkflowError> {
        row.try_get::<Option<i32>>("", col)
            .map_err(WorkflowError::storage)
    };
    Ok(WorkItemRow {
        work_item_id: req_uuid(opt_str(row, "work_item_id")?, "work_item_id")?,
        entity_id: req_uuid(opt_str(row, "entity_id")?, "entity_id")?,
        book_id: opt_uuid(opt_str(row, "book_id")?, "book_id")?,
        item_type: req_str(row, "item_type")?,
        source_kind: opt_str(row, "source_kind")?,
        source_id: opt_str(row, "source_id")?,
        source_version: row
            .try_get::<Option<i64>>("", "source_version")
            .map_err(WorkflowError::storage)?,
        title_key: req_str(row, "title_key")?,
        safe_parameters: opt_json(opt_str(row, "safe_parameters")?)
            .unwrap_or(serde_json::Value::Null),
        reason_code: opt_str(row, "reason_code")?,
        priority: i32_col("priority")?.unwrap_or(50),
        due_at: ts(row, "due_at"),
        queue: req_str(row, "queue")?,
        status: WorkItemStatus::parse(&req_str(row, "status")?)
            .ok_or_else(|| WorkflowError::dependency("work_item_status_decode"))?,
        available_actions: opt_json(opt_str(row, "available_actions")?)
            .unwrap_or(serde_json::Value::Null),
        blocked_reasons: opt_json(opt_str(row, "blocked_reasons")?)
            .unwrap_or(serde_json::Value::Null),
        evidence_refs: opt_json(opt_str(row, "evidence_refs")?).unwrap_or(serde_json::Value::Null),
        required: row
            .try_get::<Option<bool>>("", "required")
            .map_err(WorkflowError::storage)?
            .unwrap_or(false),
        dedupe_key: req_str(row, "dedupe_key")?,
        claimed_by: opt_json(opt_str(row, "claimed_by")?).unwrap_or(serde_json::Value::Null),
        lease_owner: opt_str(row, "lease_owner")?,
        lease_expiry: ts(row, "lease_expiry"),
        fencing: row
            .try_get::<Option<i64>>("", "fencing")
            .map_err(WorkflowError::storage)?
            .unwrap_or(0),
        snoozed_until: ts(row, "snoozed_until"),
        resolved_by: opt_str(row, "resolved_by")?,
        resolved_at: ts(row, "resolved_at"),
        resolution: opt_str(row, "resolution")?,
        resolution_command_id: opt_uuid(
            opt_str(row, "resolution_command_id")?,
            "resolution_command_id",
        )?,
        created_at: ts(row, "created_at"),
        updated_at: ts(row, "updated_at"),
        row_version: row
            .try_get::<Option<i64>>("", "row_version")
            .map_err(WorkflowError::storage)?
            .unwrap_or(1),
    })
}

fn check_token(s: &str, what: &str, max: usize) -> Result<String, WorkflowError> {
    let trimmed = s.trim();
    if trimmed.is_empty() || trimmed.len() > max {
        return Err(WorkflowError::forbidden(format!("{what}_invalid")));
    }
    Ok(trimmed.to_string())
}

fn json_bound(v: &serde_json::Value, what: &str) -> Result<String, WorkflowError> {
    let s = v.to_string();
    if s.len() > MAX_JSON_BYTES {
        return Err(WorkflowError::forbidden(format!("{what}_bound")));
    }
    Ok(s)
}

fn opt_ts(v: Option<DateTime<Utc>>) -> Option<String> {
    v.map(|t| t.to_rfc3339())
}

// ---------------------------------------------------------------------------
// Create / fetch
// ---------------------------------------------------------------------------

/// Insert a WorkItem — dedupe-stable on `(entity_id, dedupe_key)`. An
/// existing row with the same source version dedupes; a newer
/// `source_version` under the same key reopens the item in place
/// (§8.3 "new source versions reopen/supersede work") — status returns to
/// OPEN, the lease and resolution clear, and the recorded fields refresh.
/// An older version never rewrites the recorded row.
pub async fn create(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    input: &NewWorkItem,
) -> Result<(WorkItemRow, bool), WorkflowError> {
    let item_type = check_token(&input.item_type, "item_type", MAX_TOKEN_LEN)?;
    let queue = check_token(&input.queue, "queue", MAX_QUEUE_LEN)?;
    let title_key = check_token(&input.title_key, "title_key", MAX_NAME_LEN)?;
    let dedupe_key = check_token(&input.dedupe_key, "dedupe_key", MAX_KEY_LEN)?;

    if let Some(existing) = get_for_dedupe(tx, ctx.entity_id(), &dedupe_key).await? {
        let newer = match (existing.source_version, input.source_version) {
            (Some(old), Some(new)) => new > old,
            // No version carried on the existing row → a versioned write
            // is newer than an unversioned one.
            (None, Some(_)) => true,
            _ => false,
        };
        if !newer {
            return Ok((existing, true));
        }
        let row = tx
            .query_one(stmt(
                &format!(
                    "UPDATE work_items SET status = 'OPEN', item_type = $3, \
                     source_version = $4, title_key = $5, \
                     safe_parameters = $6::jsonb, reason_code = $7, priority = $8, \
                     due_at = $9::timestamptz, queue = $10, \
                     available_actions = $11::jsonb, blocked_reasons = $12::jsonb, \
                     evidence_refs = $13::jsonb, required = $14, \
                     claimed_by = NULL, lease_owner = NULL, lease_expiry = NULL, \
                     snoozed_until = NULL, resolved_by = NULL, resolved_at = NULL, \
                     resolution = NULL, resolution_command_id = NULL, \
                     updated_at = NOW(), row_version = row_version + 1 \
                     WHERE work_item_id = $1::uuid AND entity_id = $2::uuid \
                     RETURNING {COLUMNS}"
                ),
                vec![
                    existing.work_item_id.to_string().into(),
                    ctx.entity_id().to_string().into(),
                    item_type.into(),
                    input.source_version.into(),
                    title_key.into(),
                    json_bound(&input.safe_parameters, "safe_parameters")?.into(),
                    input.reason_code.clone().into(),
                    input.priority.into(),
                    opt_ts(input.due_at).into(),
                    queue.into(),
                    json_bound(&input.available_actions, "available_actions")?.into(),
                    json_bound(&input.blocked_reasons, "blocked_reasons")?.into(),
                    json_bound(&input.evidence_refs, "evidence_refs")?.into(),
                    input.required.into(),
                ],
            ))
            .await?
            .ok_or_else(|| WorkflowError::version_conflict("work_items", existing.work_item_id))?;
        return Ok((decode(&row)?, false));
    }

    let item_id = digest::work_item_identity(&ctx.entity_id(), &dedupe_key);
    let row = tx
        .query_one(stmt(
            &format!(
                "INSERT INTO work_items (work_item_id, entity_id, book_id, item_type, \
                 source_kind, source_id, source_version, title_key, safe_parameters, reason_code, \
                 priority, due_at, queue, status, available_actions, blocked_reasons, \
                 evidence_refs, required, dedupe_key) \
                 VALUES ($1::uuid,$2::uuid,$3::uuid,$4,$5,$6,$7,$8,$9::jsonb,$10,$11, \
                 $12::timestamptz,$13,'OPEN',$14::jsonb,$15::jsonb,$16::jsonb,$17,$18) \
                 ON CONFLICT (entity_id, dedupe_key) DO NOTHING \
                 RETURNING {COLUMNS}"
            ),
            vec![
                item_id.to_string().into(),
                ctx.entity_id().to_string().into(),
                input.book_id.map(|b| b.to_string()).into(),
                item_type.into(),
                input.source_kind.clone().into(),
                input.source_id.clone().into(),
                input.source_version.into(),
                title_key.into(),
                json_bound(&input.safe_parameters, "safe_parameters")?.into(),
                input.reason_code.clone().into(),
                input.priority.into(),
                opt_ts(input.due_at).into(),
                queue.into(),
                json_bound(&input.available_actions, "available_actions")?.into(),
                json_bound(&input.blocked_reasons, "blocked_reasons")?.into(),
                json_bound(&input.evidence_refs, "evidence_refs")?.into(),
                input.required.into(),
                dedupe_key.clone().into(),
            ],
        ))
        .await?;

    match row {
        Some(r) => Ok((decode(&r)?, false)),
        None => {
            // Concurrent insert lost the unique race — return the winner.
            let existing = get_for_dedupe(tx, ctx.entity_id(), &dedupe_key)
                .await?
                .ok_or_else(|| WorkflowError::dependency("work_item_fetch"))?;
            Ok((existing, true))
        }
    }
}

async fn get_for_dedupe(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    dedupe_key: &str,
) -> Result<Option<WorkItemRow>, WorkflowError> {
    let row = tx
        .query_one(stmt(
            &format!(
                "SELECT {COLUMNS} FROM work_items \
                 WHERE entity_id = $1::uuid AND dedupe_key = $2"
            ),
            vec![entity_id.to_string().into(), dedupe_key.into()],
        ))
        .await?;
    row.map(|r| decode(&r)).transpose()
}

pub async fn get(
    tx: &DatabaseTransaction,
    item_id: &Uuid,
) -> Result<Option<WorkItemRow>, WorkflowError> {
    let row = tx
        .query_one(stmt(
            &format!("SELECT {COLUMNS} FROM work_items WHERE work_item_id = $1::uuid"),
            vec![item_id.to_string().into()],
        ))
        .await?;
    row.map(|r| decode(&r)).transpose()
}

/// The open-queue listing — §8.3 ordering: priority desc, due_at asc,
/// created_at asc.
pub async fn list(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    queue: Option<&str>,
    status: Option<WorkItemStatus>,
    limit: i64,
) -> Result<Vec<WorkItemRow>, WorkflowError> {
    let mut sql = format!("SELECT {COLUMNS} FROM work_items WHERE entity_id = $1::uuid");
    let mut params: Vec<sea_orm::Value> = vec![entity_id.to_string().into()];
    if let Some(q) = queue {
        params.push(q.to_string().into());
        sql.push_str(&format!(" AND queue = ${}", params.len()));
    }
    if let Some(s) = status {
        params.push(s.as_str().into());
        sql.push_str(&format!(
            " AND status = ${}::work_item_status",
            params.len()
        ));
    }
    params.push(limit.clamp(1, 200).into());
    sql.push_str(&format!(
        " ORDER BY priority DESC, due_at ASC NULLS LAST, created_at ASC LIMIT ${}",
        params.len()
    ));
    let rows = tx.query_all(stmt(&sql, params)).await?;
    rows.iter().map(decode).collect()
}

/// The `OPEN` and `BLOCKED` items of one entity that no approval owns, newest
/// first, `limit` capped at 500. An item an approval created is that approval's
/// row in Needs you, so it is left out here (`work_item_id NOT IN` the approvals'
/// links); whether a person can act on the rest is `needs_you::actable`.
pub async fn list_unlinked_open(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    limit: i64,
) -> Result<Vec<WorkItemRow>, WorkflowError> {
    let rows = tx
        .query_all(stmt(
            &format!(
                "SELECT {COLUMNS} FROM work_items w \
                 WHERE w.entity_id = $1::uuid AND w.status IN ('OPEN', 'BLOCKED') \
                   AND NOT EXISTS (SELECT 1 FROM approvals a WHERE a.work_item_id = w.work_item_id) \
                 ORDER BY w.created_at DESC, w.work_item_id LIMIT $2"
            ),
            vec![entity_id.to_string().into(), limit.clamp(1, 500).into()],
        ))
        .await?;
    rows.iter().map(decode).collect()
}

// ---------------------------------------------------------------------------
// Claim — the single-owner lease (P08 discipline applied to work)
// ---------------------------------------------------------------------------

/// Claim one item by id. `FOR UPDATE` serializes competing claims — the
/// loser waits, then observes the live lease and gets `lease_lost` (never
/// a second owner). Eligible: OPEN, SNOOZED past `snoozed_until`, or
/// IN_PROGRESS with an expired lease (crash reclaim).
pub async fn claim(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    item_id: &Uuid,
    worker: &str,
    lease_ms: i64,
) -> Result<ClaimOutcome, WorkflowError> {
    let worker = check_token(worker, "worker", MAX_NAME_LEN)?;
    if !(0..=3_600_000).contains(&lease_ms) {
        return Err(WorkflowError::forbidden("lease_ms_bound"));
    }
    let row = tx
        .query_one(stmt(
            &format!(
                "SELECT {COLUMNS} FROM work_items \
                 WHERE work_item_id = $1::uuid FOR UPDATE"
            ),
            vec![item_id.to_string().into()],
        ))
        .await?
        .ok_or_else(|| WorkflowError::not_found("work_items", item_id))?;
    let item = decode(&row)?;
    if item.entity_id != ctx.entity_id() {
        return Err(WorkflowError::not_found("work_items", item_id));
    }
    claimable(&item)?;

    let claimed_by = serde_json::json!({
        "kind": ctx.principal().kind_str(),
        "id": ctx.principal().id().to_string(),
        "membership_id": ctx.membership_id().to_string(),
        "worker": worker,
    });
    let updated = tx
        .query_one(stmt(
            &format!(
                "UPDATE work_items SET status = 'IN_PROGRESS', \
                 claimed_by = $2::jsonb, lease_owner = $3, \
                 lease_expiry = NOW() + ($4 || 'ms')::interval, fencing = fencing + 1, \
                 updated_at = NOW(), row_version = row_version + 1 \
                 WHERE work_item_id = $1::uuid \
                 RETURNING {COLUMNS}"
            ),
            vec![
                item_id.to_string().into(),
                json_bound(&claimed_by, "claimed_by")?.into(),
                worker.clone().into(),
                lease_ms.to_string().into(),
            ],
        ))
        .await?
        .ok_or_else(|| WorkflowError::lease_lost("work_items", item_id))?;
    let item = decode(&updated)?;
    Ok(ClaimOutcome {
        lease: crate::finance::jobs::Lease {
            owner: worker,
            fencing: item.fencing,
            lease_ms,
        },
        item,
    })
}

fn claimable(item: &WorkItemRow) -> Result<(), WorkflowError> {
    match item.status {
        WorkItemStatus::Open => Ok(()),
        WorkItemStatus::Snoozed => match item.snoozed_until {
            Some(until) if until > chrono::Utc::now() => Err(WorkflowError::forbidden(format!(
                "snoozed_until:{}",
                until.to_rfc3339()
            ))),
            _ => Ok(()),
        },
        WorkItemStatus::InProgress => match item.lease_expiry {
            Some(expiry) if expiry > chrono::Utc::now() => {
                Err(WorkflowError::lease_lost("work_items", item.work_item_id))
            }
            _ => Ok(()),
        },
        _ => Err(WorkflowError::forbidden(format!(
            "work_item_terminal:{}",
            item.status.as_str()
        ))),
    }
}

/// Pull the next claimable items from a queue — `FOR UPDATE SKIP LOCKED`
/// so competing workers take disjoint items, ordered by §8.3 listing order.
pub async fn claim_next(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    queue: &str,
    worker: &str,
    lease_ms: i64,
    limit: i64,
) -> Result<Vec<ClaimOutcome>, WorkflowError> {
    let queue = check_token(queue, "queue", MAX_QUEUE_LEN)?;
    let worker = check_token(worker, "worker", MAX_NAME_LEN)?;
    if !(0..=3_600_000).contains(&lease_ms) {
        return Err(WorkflowError::forbidden("lease_ms_bound"));
    }
    let claimed_by = serde_json::json!({
        "kind": ctx.principal().kind_str(),
        "id": ctx.principal().id().to_string(),
        "membership_id": ctx.membership_id().to_string(),
        "worker": worker,
    });
    let rows = tx
        .query_all(stmt(
            &format!(
                "WITH c AS (\
                   SELECT work_item_id FROM work_items \
                   WHERE entity_id = $1::uuid AND queue = $2 AND (\
                     status = 'OPEN' \
                     OR (status = 'SNOOZED' AND snoozed_until <= NOW()) \
                     OR (status = 'IN_PROGRESS' AND lease_expiry <= NOW())) \
                   ORDER BY priority DESC, due_at ASC NULLS LAST, created_at ASC \
                   LIMIT $3 FOR UPDATE SKIP LOCKED), \
                 u AS (\
                   UPDATE work_items w SET status = 'IN_PROGRESS', \
                     claimed_by = $4::jsonb, lease_owner = $5, \
                     lease_expiry = NOW() + ($6 || 'ms')::interval, fencing = w.fencing + 1, \
                     snoozed_until = NULL, updated_at = NOW(), row_version = w.row_version + 1 \
                   FROM c WHERE w.work_item_id = c.work_item_id \
                   RETURNING w.work_item_id) \
                 SELECT {COLUMNS} FROM work_items \
                 WHERE work_item_id IN (SELECT work_item_id FROM u)"
            ),
            vec![
                ctx.entity_id().to_string().into(),
                queue.into(),
                limit.clamp(1, 64).into(),
                json_bound(&claimed_by, "claimed_by")?.into(),
                worker.clone().into(),
                lease_ms.to_string().into(),
            ],
        ))
        .await?;
    let mut out = Vec::with_capacity(rows.len());
    for row in &rows {
        let item = decode(row)?;
        out.push(ClaimOutcome {
            lease: crate::finance::jobs::Lease {
                owner: worker.clone(),
                fencing: item.fencing,
                lease_ms,
            },
            item,
        });
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// Transitions — fenced writes; resolution stamped with the command id
// ---------------------------------------------------------------------------

/// Transition one item. Claimed items (IN_PROGRESS) require the fencing
/// token + owner; terminal targets record `resolution` and stamp the
/// committing command. A `required` item cannot be DISMISSED — required
/// controls are not emptied by dismissal (§8.3).
pub async fn transition(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    item_id: &Uuid,
    spec: &TransitionSpec,
) -> Result<WorkItemRow, WorkflowError> {
    let to = spec.to;
    let row = tx
        .query_one(stmt(
            &format!(
                "SELECT {COLUMNS} FROM work_items \
                 WHERE work_item_id = $1::uuid FOR UPDATE"
            ),
            vec![item_id.to_string().into()],
        ))
        .await?
        .ok_or_else(|| WorkflowError::not_found("work_items", item_id))?;
    let item = decode(&row)?;
    if item.entity_id != ctx.entity_id() {
        return Err(WorkflowError::not_found("work_items", item_id));
    }
    if item.status.is_terminal() {
        return Err(WorkflowError::forbidden(format!(
            "work_item_terminal:{}",
            item.status.as_str()
        )));
    }
    check_transition(&item, to)?;

    // Claimed items transition under the live lease only.
    if item.status == WorkItemStatus::InProgress && to != WorkItemStatus::Superseded {
        let lease_ok = match (item.lease_owner.as_deref(), item.lease_expiry) {
            (Some(owner), Some(expiry)) => {
                spec.worker.as_deref() == Some(owner)
                    && spec.fencing == Some(item.fencing)
                    && expiry > chrono::Utc::now()
            }
            _ => false,
        };
        if !lease_ok {
            return Err(WorkflowError::lease_lost("work_items", item.work_item_id));
        }
    }
    if to == WorkItemStatus::Dismissed && item.required {
        return Err(WorkflowError::forbidden("required_control"));
    }
    if to == WorkItemStatus::Resolved
        && spec
            .resolution
            .as_deref()
            .map(|r| r.trim().is_empty())
            .unwrap_or(true)
    {
        return Err(WorkflowError::forbidden("resolution_required"));
    }

    let leaving_progress = item.status == WorkItemStatus::InProgress;
    let resolution_v = spec
        .resolution
        .as_deref()
        .map(|r| truncate(r, MAX_REASON_LEN));
    let is_terminal = to.is_terminal();
    let set_resolved = to == WorkItemStatus::Resolved;

    let updated = tx
        .query_one(stmt(
            &format!(
                "UPDATE work_items SET status = $2::work_item_status, \
                   claimed_by = CASE WHEN $10 THEN NULL ELSE claimed_by END, \
                   lease_owner = CASE WHEN $10 THEN NULL ELSE lease_owner END, \
                   lease_expiry = CASE WHEN $10 THEN NULL ELSE lease_expiry END, \
                   snoozed_until = $3::timestamptz, \
                   blocked_reasons = COALESCE($4::jsonb, blocked_reasons), \
                   resolved_by = CASE WHEN $5 THEN $6 ELSE resolved_by END, \
                   resolved_at = CASE WHEN $5 THEN NOW() ELSE resolved_at END, \
                   resolution = CASE WHEN $5 THEN $7 ELSE resolution END, \
                   resolution_command_id = CASE WHEN $8 THEN $9::uuid \
                                                ELSE resolution_command_id END, \
                   updated_at = NOW(), row_version = row_version + 1 \
                 WHERE work_item_id = $1::uuid \
                 RETURNING {COLUMNS}"
            ),
            vec![
                item_id.to_string().into(),
                to.as_str().into(),
                opt_ts(spec.snoozed_until).into(),
                spec.blocked_reasons
                    .as_ref()
                    .map(|b| json_bound(b, "blocked_reasons"))
                    .transpose()?
                    .into(),
                set_resolved.into(),
                ctx.principal().id().to_string().into(),
                resolution_v.into(),
                is_terminal.into(),
                inv.command_id.to_string().into(),
                leaving_progress.into(),
            ],
        ))
        .await?
        .ok_or_else(|| WorkflowError::lease_lost("work_items", item_id))?;
    decode(&updated)
}

fn check_transition(item: &WorkItemRow, to: WorkItemStatus) -> Result<(), WorkflowError> {
    let legal = match (item.status, to) {
        // Claim is the only OPEN → IN_PROGRESS path.
        (WorkItemStatus::Open, WorkItemStatus::Snoozed)
        | (WorkItemStatus::Open, WorkItemStatus::Blocked)
        | (WorkItemStatus::Open, WorkItemStatus::Dismissed)
        | (WorkItemStatus::Open, WorkItemStatus::Superseded) => true,
        (WorkItemStatus::InProgress, WorkItemStatus::Resolved)
        | (WorkItemStatus::InProgress, WorkItemStatus::Blocked)
        | (WorkItemStatus::InProgress, WorkItemStatus::Snoozed)
        | (WorkItemStatus::InProgress, WorkItemStatus::Open)
        | (WorkItemStatus::InProgress, WorkItemStatus::Superseded) => true,
        (WorkItemStatus::Blocked, WorkItemStatus::Open)
        | (WorkItemStatus::Blocked, WorkItemStatus::Dismissed)
        | (WorkItemStatus::Blocked, WorkItemStatus::Superseded) => true,
        (WorkItemStatus::Snoozed, WorkItemStatus::Open)
        | (WorkItemStatus::Snoozed, WorkItemStatus::Dismissed)
        | (WorkItemStatus::Snoozed, WorkItemStatus::Superseded) => true,
        _ => false,
    };
    if !legal {
        return Err(WorkflowError::forbidden(format!(
            "illegal_transition:{}:{}",
            item.status.as_str(),
            to.as_str()
        )));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Source-driven resolution + the dead-letter projection
// ---------------------------------------------------------------------------

/// Resolve every open item whose typed source committed a result — the
/// "source domain is authoritative" path (§8.3). Called inside the
/// resolving command's UoW so the domain fact and the item's RESOLVED
/// mark commit atomically.
pub async fn resolve_source_items(
    tx: &DatabaseTransaction,
    source_kind: &str,
    source_id: &str,
    resolution: &str,
    command_id: Uuid,
) -> Result<i64, WorkflowError> {
    let result = tx
        .execute(stmt(
            "UPDATE work_items SET status = 'RESOLVED', resolved_at = NOW(), \
             resolution = $3, resolution_command_id = $4::uuid, \
             claimed_by = NULL, lease_owner = NULL, lease_expiry = NULL, \
             updated_at = NOW(), row_version = row_version + 1 \
             WHERE source_kind = $1 AND source_id = $2 \
             AND status IN ('OPEN','IN_PROGRESS','BLOCKED','SNOOZED')",
            vec![
                source_kind.to_string().into(),
                source_id.to_string().into(),
                resolution.to_string().into(),
                command_id.to_string().into(),
            ],
        ))
        .await?;
    Ok(result.rows_affected() as i64)
}

/// Drain `substrate.dead_lettered` events on the `workitems` channel into
/// WorkItems — claim → project → mark_delivered in the same tx. The
/// delivery is the projection cursor: a crash mid-drain leaves it claimed
/// for lease expiry, and dedupe on `dead-letter:<id>` keeps replays clean.
pub async fn sync_dead_letter_events(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    limit: i64,
) -> Result<Vec<WorkItemRow>, WorkflowError> {
    let spec = ClaimSpec {
        worker: "workitem-projector".to_string(),
        limit,
        lease_ms: 60_000,
        max_inflight: 64,
    };
    let deliveries = jobs::outbox::claim(tx, WORKITEMS_CHANNEL, &spec).await?;
    let mut items = Vec::new();
    for delivery in &deliveries {
        let item = project_delivery(tx, ctx, delivery).await?;
        let lease = delivery.lease(60_000);
        jobs::outbox::mark_delivered(
            tx,
            delivery.delivery_id,
            &lease,
            Some(serde_json::json!({ "work_item_id": item.work_item_id.to_string() })),
        )
        .await?;
        items.push(item);
    }
    Ok(items)
}

async fn project_delivery(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    delivery: &DeliveryRow,
) -> Result<WorkItemRow, WorkflowError> {
    let payload = &delivery.event.payload;
    let event_type = delivery.event.event_type.as_str();
    if event_type != "substrate.dead_lettered" {
        return Err(WorkflowError::forbidden(format!(
            "workitems_event_unknown:{event_type}"
        )));
    }
    let dead_letter_id: Uuid = payload
        .get("dead_letter_id")
        .and_then(|v| v.as_str())
        .and_then(|s| Uuid::parse_str(s).ok())
        .ok_or_else(|| WorkflowError::dependency("dead_letter_id_decode"))?;
    let source_kind = payload
        .get("source_kind")
        .and_then(|v| v.as_str())
        .unwrap_or("unknown");
    let source_id = payload
        .get("source_id")
        .and_then(|v| v.as_str())
        .unwrap_or("-");
    let reason_code = payload
        .get("reason_code")
        .and_then(|v| v.as_str())
        .unwrap_or("unknown");

    let dl_id_str = dead_letter_id.to_string();
    let dedupe_key = format!("dead-letter:{dl_id_str}");
    let (item, _deduped) = create(
        tx,
        ctx,
        &NewWorkItem {
            item_type: "dead-letter.review".to_string(),
            book_id: None,
            source_kind: Some("dead_letters".to_string()),
            source_id: Some(dl_id_str.clone()),
            source_version: None,
            title_key: "workitem.dead_letter.review".to_string(),
            safe_parameters: serde_json::json!({
                "dead_letter_id": dl_id_str,
                "dead_source_kind": source_kind,
                "dead_source_id": source_id,
            }),
            reason_code: Some(reason_code.to_string()),
            priority: 50,
            due_at: None,
            queue: "dead-letters".to_string(),
            // Action descriptors are semantic — the API renders them, the
            // commands they dispatch are typed and receipted (§8.3).
            available_actions: serde_json::json!([
                {
                    "action_id": "dead-letter.retry",
                    "command_type": "substrate.dead_letter.retry",
                    "contract_version": 1,
                    "label_key": "workitem.dead_letter.retry",
                    "input_schema": { "dead_letter_id": "uuid" },
                    "prefilled": { "dead_letter_id": dl_id_str },
                    "risk_class": "WRITE",
                    "requires_confirmation": true,
                    "requires_approval": false,
                },
                {
                    "action_id": "dead-letter.resolve",
                    "command_type": "workflow.dead_letter.resolve",
                    "contract_version": 1,
                    "label_key": "workitem.dead_letter.resolve",
                    "input_schema": { "dead_letter_id": "uuid", "resolution": "string" },
                    "prefilled": { "dead_letter_id": dl_id_str },
                    "risk_class": "WRITE",
                    "requires_confirmation": true,
                    "requires_approval": false,
                },
            ]),
            blocked_reasons: serde_json::json!([]),
            evidence_refs: serde_json::json!([]),
            required: true,
            dedupe_key,
        },
    )
    .await?;
    Ok(item)
}
