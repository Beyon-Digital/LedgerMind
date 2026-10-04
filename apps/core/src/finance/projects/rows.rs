//! Statement-layer persistence for `finance::projects` — raw SQL with
//! `::uuid`/`::numeric`/`::date`/`::jsonb` binds and `::text` decode
//! casts, mirroring `procurement::rows`. Every UPDATE carries
//! `row_version = row_version + 1` so the guard triggers hold.

use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DatabaseTransaction, QueryResult};
use uuid::Uuid;

use crate::finance::context::AccountingDate;

use super::error::ProjectsError;
use super::rowutil::{opt_i64, opt_json, opt_str, opt_uuid, req_str, req_uuid, stmt, ts};
use super::types::*;

fn dec(row: &QueryResult, col: &str) -> Result<Decimal, ProjectsError> {
    req_str(row, col)?
        .parse()
        .map_err(|_| ProjectsError::dependency(format!("{col}_decode")))
}

fn opt_dec(row: &QueryResult, col: &str) -> Result<Option<Decimal>, ProjectsError> {
    opt_str(row, col)?
        .map(|v| {
            v.parse()
                .map_err(|_| ProjectsError::dependency(format!("{col}_decode")))
        })
        .transpose()
}

fn req_i64(row: &QueryResult, col: &str) -> Result<i64, ProjectsError> {
    opt_i64(row, col)?.ok_or_else(|| ProjectsError::dependency(format!("{col}_missing")))
}

fn req_i32(row: &QueryResult, col: &str) -> Result<i32, ProjectsError> {
    req_i64(row, col)?
        .try_into()
        .map_err(|_| ProjectsError::dependency(format!("{col}_decode")))
}

fn opt_i32(row: &QueryResult, col: &str) -> Result<Option<i32>, ProjectsError> {
    opt_i64(row, col)?
        .map(|v| i32::try_from(v).map_err(|_| ProjectsError::dependency(format!("{col}_decode"))))
        .transpose()
}

fn req_date(row: &QueryResult, col: &str) -> Result<AccountingDate, ProjectsError> {
    AccountingDate::parse(&req_str(row, col)?)
        .map_err(|_| ProjectsError::dependency(format!("{col}_decode")))
}

fn opt_date(row: &QueryResult, col: &str) -> Result<Option<AccountingDate>, ProjectsError> {
    opt_str(row, col)?
        .map(|v| {
            AccountingDate::parse(&v)
                .map_err(|_| ProjectsError::dependency(format!("{col}_decode")))
        })
        .transpose()
}

fn opt_v(v: &Option<Uuid>) -> sea_orm::Value {
    v.map(|u| u.to_string()).into()
}

fn opt_s(v: &Option<String>) -> sea_orm::Value {
    v.clone().into()
}

fn opt_d(v: &Option<AccountingDate>) -> sea_orm::Value {
    v.map(|d| d.to_db_string()).into()
}

fn opt_ts(v: &Option<DateTime<Utc>>) -> sea_orm::Value {
    v.map(|t| t.to_rfc3339()).into()
}

fn opt_dec_v(v: &Option<Decimal>) -> sea_orm::Value {
    v.map(|d| d.to_string()).into()
}

fn opt_i(v: &Option<i32>) -> sea_orm::Value {
    v.map(i64::from).into()
}

// ===========================================================================
// proj_cost_centers
// ===========================================================================

const CC_COLS: &str = "cost_center_id::text, entity_id::text, code, name, manager_id::text, \
     lifecycle, created_command_id::text, created_at, row_version::text";

fn cc_decode(r: &QueryResult) -> Result<CostCenter, ProjectsError> {
    Ok(CostCenter {
        cost_center_id: req_uuid(r, "cost_center_id")?,
        entity_id: req_uuid(r, "entity_id")?,
        code: req_str(r, "code")?,
        name: req_str(r, "name")?,
        manager_id: opt_uuid(r, "manager_id")?,
        lifecycle: CostCenterLifecycle::parse(&req_str(r, "lifecycle")?)
            .ok_or_else(|| ProjectsError::dependency("lifecycle_decode"))?,
        created_command_id: req_uuid(r, "created_command_id")?,
        created_at: ts(r, "created_at"),
        row_version: req_i64(r, "row_version")?,
    })
}

pub async fn insert_cost_center(
    tx: &DatabaseTransaction,
    cc: &CostCenter,
) -> Result<CostCenter, ProjectsError> {
    let row = tx
        .query_one(stmt(
            &format!(
                "INSERT INTO proj_cost_centers (cost_center_id, entity_id, code, name, \
                 manager_id, lifecycle, created_command_id) \
                 VALUES ($1::uuid,$2::uuid,$3,$4,$5::uuid,$6,$7::uuid) \
                 ON CONFLICT (cost_center_id) DO NOTHING \
                 RETURNING {CC_COLS}"
            ),
            vec![
                cc.cost_center_id.to_string().into(),
                cc.entity_id.to_string().into(),
                cc.code.clone().into(),
                cc.name.clone().into(),
                opt_v(&cc.manager_id),
                cc.lifecycle.as_str().into(),
                cc.created_command_id.to_string().into(),
            ],
        ))
        .await?;
    match row {
        Some(r) => cc_decode(&r),
        None => get_cost_center(tx, &cc.entity_id, &cc.cost_center_id)
            .await?
            .ok_or_else(|| ProjectsError::dependency("cost_center_converge")),
    }
}

pub async fn get_cost_center(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    cost_center_id: &Uuid,
) -> Result<Option<CostCenter>, ProjectsError> {
    tx.query_one(stmt(
        &format!(
            "SELECT {CC_COLS} FROM proj_cost_centers \
                  WHERE entity_id = $1::uuid AND cost_center_id = $2::uuid"
        ),
        vec![
            entity_id.to_string().into(),
            cost_center_id.to_string().into(),
        ],
    ))
    .await?
    .map(|r| cc_decode(&r))
    .transpose()
}

pub async fn get_cost_center_by_code(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    code: &str,
) -> Result<Option<CostCenter>, ProjectsError> {
    tx.query_one(stmt(
        &format!(
            "SELECT {CC_COLS} FROM proj_cost_centers \
                  WHERE entity_id = $1::uuid AND code = $2"
        ),
        vec![entity_id.to_string().into(), code.into()],
    ))
    .await?
    .map(|r| cc_decode(&r))
    .transpose()
}

// ===========================================================================
// proj_projects
// ===========================================================================

const PROJECT_COLS: &str = "project_id::text, entity_id::text, book_id::text, code, name, \
     customer_party_id::text, cost_center_id::text, dimension_set_id::text, \
     default_rate_profile_id::text, currency, start_date::text, end_date::text, \
     lifecycle, privacy, event_seq::text, created_command_id::text, created_at, \
     updated_at, row_version::text";

fn project_decode(r: &QueryResult) -> Result<Project, ProjectsError> {
    Ok(Project {
        project_id: req_uuid(r, "project_id")?,
        entity_id: req_uuid(r, "entity_id")?,
        book_id: opt_uuid(r, "book_id")?,
        code: req_str(r, "code")?,
        name: req_str(r, "name")?,
        customer_party_id: opt_uuid(r, "customer_party_id")?,
        cost_center_id: opt_uuid(r, "cost_center_id")?,
        dimension_set_id: opt_uuid(r, "dimension_set_id")?,
        default_rate_profile_id: opt_uuid(r, "default_rate_profile_id")?,
        currency: req_str(r, "currency")?,
        start_date: opt_date(r, "start_date")?,
        end_date: opt_date(r, "end_date")?,
        lifecycle: ProjectLifecycle::parse(&req_str(r, "lifecycle")?)
            .ok_or_else(|| ProjectsError::dependency("lifecycle_decode"))?,
        privacy: ProjectPrivacy::parse(&req_str(r, "privacy")?)
            .ok_or_else(|| ProjectsError::dependency("privacy_decode"))?,
        event_seq: req_i64(r, "event_seq")?,
        created_command_id: req_uuid(r, "created_command_id")?,
        created_at: ts(r, "created_at"),
        updated_at: ts(r, "updated_at"),
        row_version: req_i64(r, "row_version")?,
    })
}

pub async fn insert_project(
    tx: &DatabaseTransaction,
    p: &Project,
) -> Result<Project, ProjectsError> {
    let row = tx
        .query_one(stmt(
            &format!(
                "INSERT INTO proj_projects (project_id, entity_id, book_id, code, name, \
                 customer_party_id, cost_center_id, dimension_set_id, \
                 default_rate_profile_id, currency, start_date, end_date, \
                 lifecycle, privacy, created_command_id) \
                 VALUES ($1::uuid,$2::uuid,$3::uuid,$4,$5,$6::uuid,$7::uuid,$8::uuid,$9::uuid,$10,\
                 $11::date,$12::date,$13,$14,$15::uuid) \
                 ON CONFLICT (project_id) DO NOTHING \
                 RETURNING {PROJECT_COLS}"
            ),
            vec![
                p.project_id.to_string().into(),
                p.entity_id.to_string().into(),
                opt_v(&p.book_id),
                p.code.clone().into(),
                p.name.clone().into(),
                opt_v(&p.customer_party_id),
                opt_v(&p.cost_center_id),
                opt_v(&p.dimension_set_id),
                opt_v(&p.default_rate_profile_id),
                p.currency.clone().into(),
                opt_d(&p.start_date),
                opt_d(&p.end_date),
                p.lifecycle.as_str().into(),
                p.privacy.as_str().into(),
                p.created_command_id.to_string().into(),
            ],
        ))
        .await?;
    match row {
        Some(r) => project_decode(&r),
        None => get_project(tx, &p.entity_id, &p.project_id)
            .await?
            .ok_or_else(|| ProjectsError::dependency("project_converge")),
    }
}

pub async fn get_project(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    project_id: &Uuid,
) -> Result<Option<Project>, ProjectsError> {
    tx.query_one(stmt(
        &format!(
            "SELECT {PROJECT_COLS} FROM proj_projects \
                  WHERE entity_id = $1::uuid AND project_id = $2::uuid"
        ),
        vec![entity_id.to_string().into(), project_id.to_string().into()],
    ))
    .await?
    .map(|r| project_decode(&r))
    .transpose()
}

/// Serialize on the project row for lifecycle transitions.
pub async fn get_project_for_update(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    project_id: &Uuid,
) -> Result<Option<Project>, ProjectsError> {
    tx.query_one(stmt(
        &format!(
            "SELECT {PROJECT_COLS} FROM proj_projects \
                  WHERE entity_id = $1::uuid AND project_id = $2::uuid FOR UPDATE"
        ),
        vec![entity_id.to_string().into(), project_id.to_string().into()],
    ))
    .await?
    .map(|r| project_decode(&r))
    .transpose()
}

/// Advance lifecycle + patchable fields under the guard.
pub async fn update_project(
    tx: &DatabaseTransaction,
    p: &Project,
    expected_version: i64,
) -> Result<Project, ProjectsError> {
    let row = tx
        .query_one(stmt(
            &format!(
                "UPDATE proj_projects SET name = $3, customer_party_id = $4::uuid, \
                 cost_center_id = $5::uuid, default_rate_profile_id = $6::uuid, \
                 start_date = $7::date, end_date = $8::date, lifecycle = $9, \
                 privacy = $10, event_seq = event_seq + 1, \
                 row_version = row_version + 1 \
                 WHERE project_id = $1::uuid AND row_version = $2::bigint \
                 RETURNING {PROJECT_COLS}"
            ),
            vec![
                p.project_id.to_string().into(),
                expected_version.into(),
                p.name.clone().into(),
                opt_v(&p.customer_party_id),
                opt_v(&p.cost_center_id),
                opt_v(&p.default_rate_profile_id),
                opt_d(&p.start_date),
                opt_d(&p.end_date),
                p.lifecycle.as_str().into(),
                p.privacy.as_str().into(),
            ],
        ))
        .await?;
    match row {
        Some(r) => project_decode(&r),
        None => Err(ProjectsError::version_conflict("project", p.project_id)),
    }
}

#[allow(clippy::too_many_arguments)]
pub async fn insert_project_event(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    project_id: &Uuid,
    seq: i64,
    kind: ProjectEventKind,
    detail: &serde_json::Value,
    command_id: &Uuid,
    event_id: &Uuid,
) -> Result<(), ProjectsError> {
    tx.execute(stmt(
        "INSERT INTO proj_project_events (event_id, entity_id, project_id, seq, kind, \
         detail, command_id) \
         VALUES ($1::uuid,$2::uuid,$3::uuid,$4::bigint,$5,$6::jsonb,$7::uuid)",
        vec![
            event_id.to_string().into(),
            entity_id.to_string().into(),
            project_id.to_string().into(),
            seq.into(),
            kind.as_str().into(),
            detail.to_string().into(),
            command_id.to_string().into(),
        ],
    ))
    .await?;
    Ok(())
}

// ===========================================================================
// proj_budgets + proj_budget_events — the stage authority
// ===========================================================================

const BUDGET_COLS: &str = "budget_id::text, entity_id::text, project_id::text, name, currency, \
     enforcement, period_start::text, period_end::text, limit_amount::text, reserved::text, \
     committed::text, accrued::text, invoiced::text, paid::text, released::text, lifecycle, \
     event_seq::text, created_command_id::text, created_at, updated_at, row_version::text";

fn budget_decode(r: &QueryResult) -> Result<ProjectBudget, ProjectsError> {
    Ok(ProjectBudget {
        budget_id: req_uuid(r, "budget_id")?,
        entity_id: req_uuid(r, "entity_id")?,
        project_id: req_uuid(r, "project_id")?,
        name: req_str(r, "name")?,
        currency: req_str(r, "currency")?,
        enforcement: BudgetEnforcement::parse(&req_str(r, "enforcement")?)
            .ok_or_else(|| ProjectsError::dependency("enforcement_decode"))?,
        period_start: req_date(r, "period_start")?,
        period_end: req_date(r, "period_end")?,
        limit_amount: dec(r, "limit_amount")?,
        reserved: dec(r, "reserved")?,
        committed: dec(r, "committed")?,
        accrued: dec(r, "accrued")?,
        invoiced: dec(r, "invoiced")?,
        paid: dec(r, "paid")?,
        released: dec(r, "released")?,
        lifecycle: BudgetLifecycle::parse(&req_str(r, "lifecycle")?)
            .ok_or_else(|| ProjectsError::dependency("lifecycle_decode"))?,
        event_seq: req_i64(r, "event_seq")?,
        created_command_id: req_uuid(r, "created_command_id")?,
        created_at: ts(r, "created_at"),
        updated_at: ts(r, "updated_at"),
        row_version: req_i64(r, "row_version")?,
    })
}

pub async fn get_budget(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    budget_id: &Uuid,
) -> Result<Option<ProjectBudget>, ProjectsError> {
    tx.query_one(stmt(
        &format!(
            "SELECT {BUDGET_COLS} FROM proj_budgets \
                  WHERE entity_id = $1::uuid AND budget_id = $2::uuid"
        ),
        vec![entity_id.to_string().into(), budget_id.to_string().into()],
    ))
    .await?
    .map(|r| budget_decode(&r))
    .transpose()
}

/// Serialize on the budget row — every stage draw takes this lock, so
/// racing hard-limit draws linearize (the second sees the first's
/// committed stage move).
pub async fn get_budget_for_update(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    budget_id: &Uuid,
) -> Result<Option<ProjectBudget>, ProjectsError> {
    tx.query_one(stmt(
        &format!(
            "SELECT {BUDGET_COLS} FROM proj_budgets \
                  WHERE entity_id = $1::uuid AND budget_id = $2::uuid FOR UPDATE"
        ),
        vec![entity_id.to_string().into(), budget_id.to_string().into()],
    ))
    .await?
    .map(|r| budget_decode(&r))
    .transpose()
}

pub async fn insert_budget(
    tx: &DatabaseTransaction,
    b: &ProjectBudget,
) -> Result<ProjectBudget, ProjectsError> {
    let row = tx
        .query_one(stmt(
            &format!(
                "INSERT INTO proj_budgets (budget_id, entity_id, project_id, name, currency, \
                 enforcement, period_start, period_end, limit_amount, lifecycle, \
                 created_command_id) \
                 VALUES ($1::uuid,$2::uuid,$3::uuid,$4,$5,$6,$7::date,$8::date,$9::numeric,$10,$11::uuid) \
                 ON CONFLICT (budget_id) DO NOTHING \
                 RETURNING {BUDGET_COLS}"
            ),
            vec![
                b.budget_id.to_string().into(),
                b.entity_id.to_string().into(),
                b.project_id.to_string().into(),
                b.name.clone().into(),
                b.currency.clone().into(),
                b.enforcement.as_str().into(),
                b.period_start.to_db_string().into(),
                b.period_end.to_db_string().into(),
                b.limit_amount.to_string().into(),
                b.lifecycle.as_str().into(),
                b.created_command_id.to_string().into(),
            ],
        ))
        .await?;
    match row {
        Some(r) => budget_decode(&r),
        None => get_budget(tx, &b.entity_id, &b.budget_id)
            .await?
            .ok_or_else(|| ProjectsError::dependency("budget_converge")),
    }
}

/// Apply a stage transition to the materialized counters. `from_stage`
/// NULL draws from headroom; `to_stage` is the destination bucket.
pub async fn apply_budget_stage_move(
    tx: &DatabaseTransaction,
    budget: &ProjectBudget,
    from_stage: Option<BudgetStage>,
    to_stage: BudgetStage,
    amount: &Decimal,
) -> Result<ProjectBudget, ProjectsError> {
    fn col(s: BudgetStage) -> &'static str {
        match s {
            BudgetStage::Reserved => "reserved",
            BudgetStage::Committed => "committed",
            BudgetStage::Accrued => "accrued",
            BudgetStage::Invoiced => "invoiced",
            BudgetStage::Paid => "paid",
            BudgetStage::Released => "released",
        }
    }
    let to_col = col(to_stage);
    let sql = match from_stage {
        Some(from) => format!(
            "UPDATE proj_budgets SET {fc} = {fc} - $2::numeric, {tc} = {tc} + $2::numeric, \
             event_seq = event_seq + 1, row_version = row_version + 1 \
             WHERE budget_id = $1::uuid RETURNING {BUDGET_COLS}",
            fc = col(from),
            tc = to_col
        ),
        None => format!(
            "UPDATE proj_budgets SET {tc} = {tc} + $2::numeric, \
             event_seq = event_seq + 1, row_version = row_version + 1 \
             WHERE budget_id = $1::uuid RETURNING {BUDGET_COLS}",
            tc = to_col
        ),
    };
    let row = tx
        .query_one(stmt(
            &sql,
            vec![
                budget.budget_id.to_string().into(),
                amount.to_string().into(),
            ],
        ))
        .await?;
    match row {
        Some(r) => budget_decode(&r),
        None => Err(ProjectsError::dependency("budget_stage_move")),
    }
}

#[allow(clippy::too_many_arguments)]
pub async fn insert_budget_event(
    tx: &DatabaseTransaction,
    event_id: &Uuid,
    entity_id: &Uuid,
    budget_id: &Uuid,
    seq: i64,
    kind: BudgetEventKind,
    from_stage: Option<BudgetStage>,
    to_stage: BudgetStage,
    amount: &Decimal,
    currency: &str,
    source_kind: &str,
    source_id: &str,
    dedupe_key: &str,
    detail: &serde_json::Value,
    command_id: &Uuid,
) -> Result<bool, ProjectsError> {
    let res = tx
        .execute(stmt(
            "INSERT INTO proj_budget_events (event_id, entity_id, budget_id, seq, kind, \
             from_stage, to_stage, amount, currency, source_kind, source_id, dedupe_key, \
             detail, command_id) \
             VALUES ($1::uuid,$2::uuid,$3::uuid,$4::bigint,$5,$6,$7,$8::numeric,$9,$10,$11,$12,\
             $13::jsonb,$14::uuid) \
             ON CONFLICT (entity_id, budget_id, dedupe_key) DO NOTHING",
            vec![
                event_id.to_string().into(),
                entity_id.to_string().into(),
                budget_id.to_string().into(),
                seq.into(),
                kind.as_str().into(),
                from_stage.map(|s| s.as_str()).into(),
                to_stage.as_str().into(),
                amount.to_string().into(),
                currency.into(),
                source_kind.into(),
                source_id.into(),
                dedupe_key.into(),
                detail.to_string().into(),
                command_id.to_string().into(),
            ],
        ))
        .await?;
    Ok(res.rows_affected() > 0)
}

/// A dedupe-key lookup — replays resolve the journaled transition
/// instead of re-applying it.
pub async fn get_budget_event_by_dedupe(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    budget_id: &Uuid,
    dedupe_key: &str,
) -> Result<Option<ProjectBudgetEvent>, ProjectsError> {
    tx.query_one(stmt(
        "SELECT event_id::text, entity_id::text, budget_id::text, seq::text, kind, \
         from_stage, to_stage, amount::text, currency, source_kind, source_id, \
         dedupe_key, detail::text, command_id::text, created_at \
         FROM proj_budget_events \
         WHERE entity_id = $1::uuid AND budget_id = $2::uuid AND dedupe_key = $3",
        vec![
            entity_id.to_string().into(),
            budget_id.to_string().into(),
            dedupe_key.into(),
        ],
    ))
    .await?
    .map(|r| {
        Ok(ProjectBudgetEvent {
            event_id: req_uuid(&r, "event_id")?,
            entity_id: req_uuid(&r, "entity_id")?,
            budget_id: req_uuid(&r, "budget_id")?,
            seq: req_i64(&r, "seq")?,
            kind: BudgetEventKind::parse(&req_str(&r, "kind")?)
                .ok_or_else(|| ProjectsError::dependency("kind_decode"))?,
            from_stage: opt_str(&r, "from_stage")?
                .map(|s| {
                    BudgetStage::parse(&s)
                        .ok_or_else(|| ProjectsError::dependency("from_stage_decode"))
                })
                .transpose()?,
            to_stage: BudgetStage::parse(&req_str(&r, "to_stage")?)
                .ok_or_else(|| ProjectsError::dependency("to_stage_decode"))?,
            amount: dec(&r, "amount")?,
            currency: req_str(&r, "currency")?,
            source_kind: req_str(&r, "source_kind")?,
            source_id: req_str(&r, "source_id")?,
            dedupe_key: req_str(&r, "dedupe_key")?,
            detail: opt_json(&r, "detail")?,
            command_id: req_uuid(&r, "command_id")?,
            created_at: ts(&r, "created_at"),
        })
    })
    .transpose()
}

/// Close a budget (ACTIVE → CLOSED).
pub async fn close_budget(
    tx: &DatabaseTransaction,
    budget: &ProjectBudget,
    expected_version: i64,
) -> Result<ProjectBudget, ProjectsError> {
    let row = tx
        .query_one(stmt(
            &format!(
                "UPDATE proj_budgets SET lifecycle = 'CLOSED', \
                 row_version = row_version + 1 \
                 WHERE budget_id = $1::uuid AND row_version = $2::bigint \
                 RETURNING {BUDGET_COLS}"
            ),
            vec![budget.budget_id.to_string().into(), expected_version.into()],
        ))
        .await?;
    match row {
        Some(r) => budget_decode(&r),
        None => Err(ProjectsError::version_conflict("budget", budget.budget_id)),
    }
}

// ===========================================================================
// proj_commitments + events
// ===========================================================================

const COMMIT_COLS: &str = "commitment_id::text, entity_id::text, project_id::text, \
     budget_id::text, party_id::text, description, currency, amount::text, \
     committed_amount::text, consumed_amount::text, lifecycle, approval_id::text, \
     event_seq::text, created_command_id::text, created_at, updated_at, row_version::text";

fn commitment_decode(r: &QueryResult) -> Result<Commitment, ProjectsError> {
    Ok(Commitment {
        commitment_id: req_uuid(r, "commitment_id")?,
        entity_id: req_uuid(r, "entity_id")?,
        project_id: req_uuid(r, "project_id")?,
        budget_id: opt_uuid(r, "budget_id")?,
        party_id: opt_uuid(r, "party_id")?,
        description: req_str(r, "description")?,
        currency: req_str(r, "currency")?,
        amount: dec(r, "amount")?,
        committed_amount: dec(r, "committed_amount")?,
        consumed_amount: dec(r, "consumed_amount")?,
        lifecycle: CommitmentLifecycle::parse(&req_str(r, "lifecycle")?)
            .ok_or_else(|| ProjectsError::dependency("lifecycle_decode"))?,
        approval_id: opt_uuid(r, "approval_id")?,
        event_seq: req_i64(r, "event_seq")?,
        created_command_id: req_uuid(r, "created_command_id")?,
        created_at: ts(r, "created_at"),
        updated_at: ts(r, "updated_at"),
        row_version: req_i64(r, "row_version")?,
    })
}

pub async fn insert_commitment(
    tx: &DatabaseTransaction,
    c: &Commitment,
) -> Result<Commitment, ProjectsError> {
    let row = tx
        .query_one(stmt(
            &format!(
                "INSERT INTO proj_commitments (commitment_id, entity_id, project_id, \
                 budget_id, party_id, description, currency, amount, lifecycle, \
                 created_command_id) \
                 VALUES ($1::uuid,$2::uuid,$3::uuid,$4::uuid,$5::uuid,$6,$7,$8::numeric,$9,$10::uuid) \
                 ON CONFLICT (commitment_id) DO NOTHING \
                 RETURNING {COMMIT_COLS}"
            ),
            vec![
                c.commitment_id.to_string().into(),
                c.entity_id.to_string().into(),
                c.project_id.to_string().into(),
                opt_v(&c.budget_id),
                opt_v(&c.party_id),
                c.description.clone().into(),
                c.currency.clone().into(),
                c.amount.to_string().into(),
                c.lifecycle.as_str().into(),
                c.created_command_id.to_string().into(),
            ],
        ))
        .await?;
    match row {
        Some(r) => commitment_decode(&r),
        None => get_commitment(tx, &c.entity_id, &c.commitment_id)
            .await?
            .ok_or_else(|| ProjectsError::dependency("commitment_converge")),
    }
}

pub async fn get_commitment(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    commitment_id: &Uuid,
) -> Result<Option<Commitment>, ProjectsError> {
    tx.query_one(stmt(
        &format!(
            "SELECT {COMMIT_COLS} FROM proj_commitments \
                  WHERE entity_id = $1::uuid AND commitment_id = $2::uuid"
        ),
        vec![
            entity_id.to_string().into(),
            commitment_id.to_string().into(),
        ],
    ))
    .await?
    .map(|r| commitment_decode(&r))
    .transpose()
}

pub async fn get_commitment_for_update(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    commitment_id: &Uuid,
) -> Result<Option<Commitment>, ProjectsError> {
    tx.query_one(stmt(
        &format!(
            "SELECT {COMMIT_COLS} FROM proj_commitments \
                  WHERE entity_id = $1::uuid AND commitment_id = $2::uuid FOR UPDATE"
        ),
        vec![
            entity_id.to_string().into(),
            commitment_id.to_string().into(),
        ],
    ))
    .await?
    .map(|r| commitment_decode(&r))
    .transpose()
}

pub async fn update_commitment(
    tx: &DatabaseTransaction,
    c: &Commitment,
    expected_version: i64,
) -> Result<Commitment, ProjectsError> {
    let row = tx
        .query_one(stmt(
            &format!(
                "UPDATE proj_commitments SET lifecycle = $3, committed_amount = $4::numeric, \
                 consumed_amount = $5::numeric, approval_id = $6::uuid, \
                 event_seq = event_seq + 1, row_version = row_version + 1 \
                 WHERE commitment_id = $1::uuid AND row_version = $2::bigint \
                 RETURNING {COMMIT_COLS}"
            ),
            vec![
                c.commitment_id.to_string().into(),
                expected_version.into(),
                c.lifecycle.as_str().into(),
                c.committed_amount.to_string().into(),
                c.consumed_amount.to_string().into(),
                opt_v(&c.approval_id),
            ],
        ))
        .await?;
    match row {
        Some(r) => commitment_decode(&r),
        None => Err(ProjectsError::version_conflict(
            "commitment",
            c.commitment_id,
        )),
    }
}

#[allow(clippy::too_many_arguments)]
pub async fn insert_commitment_event(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    commitment_id: &Uuid,
    seq: i64,
    kind: CommitmentEventKind,
    detail: &serde_json::Value,
    command_id: &Uuid,
    event_id: &Uuid,
) -> Result<(), ProjectsError> {
    tx.execute(stmt(
        "INSERT INTO proj_commitment_events (event_id, entity_id, commitment_id, seq, \
         kind, detail, command_id) \
         VALUES ($1::uuid,$2::uuid,$3::uuid,$4::bigint,$5,$6::jsonb,$7::uuid)",
        vec![
            event_id.to_string().into(),
            entity_id.to_string().into(),
            commitment_id.to_string().into(),
            seq.into(),
            kind.as_str().into(),
            detail.to_string().into(),
            command_id.to_string().into(),
        ],
    ))
    .await?;

    Ok(())
}

// ===========================================================================
// proj_time_entries
// ===========================================================================

const TIME_COLS: &str = "time_entry_id::text, entity_id::text, project_id::text, \
     cost_center_id::text, worker_principal_id::text, worker_kind, rate_key, \
     work_date::text, hours::text, classification, lifecycle, \
     rate_profile_id::text, rate_version_no::text, unit_price::text, \
     priced_amount::text, priced_at, priced_command_id::text, billed_state, \
     billed_ref, billed_command_id::text, memo, created_command_id::text, \
     created_at, updated_at, row_version::text";

fn time_decode(r: &QueryResult) -> Result<TimeEntry, ProjectsError> {
    Ok(TimeEntry {
        time_entry_id: req_uuid(r, "time_entry_id")?,
        entity_id: req_uuid(r, "entity_id")?,
        project_id: req_uuid(r, "project_id")?,
        cost_center_id: opt_uuid(r, "cost_center_id")?,
        worker_principal_id: req_uuid(r, "worker_principal_id")?,
        worker_kind: req_str(r, "worker_kind")?,
        rate_key: req_str(r, "rate_key")?,
        work_date: req_date(r, "work_date")?,
        hours: dec(r, "hours")?,
        classification: BillableClassification::parse(&req_str(r, "classification")?)
            .ok_or_else(|| ProjectsError::dependency("classification_decode"))?,
        lifecycle: TimeEntryLifecycle::parse(&req_str(r, "lifecycle")?)
            .ok_or_else(|| ProjectsError::dependency("lifecycle_decode"))?,
        rate_profile_id: opt_uuid(r, "rate_profile_id")?,
        rate_version_no: opt_i32(r, "rate_version_no")?,
        unit_price: opt_dec(r, "unit_price")?,
        priced_amount: opt_dec(r, "priced_amount")?,
        priced_at: ts(r, "priced_at"),
        priced_command_id: opt_uuid(r, "priced_command_id")?,
        billed_state: BilledState::parse(&req_str(r, "billed_state")?)
            .ok_or_else(|| ProjectsError::dependency("billed_state_decode"))?,
        billed_ref: opt_str(r, "billed_ref")?,
        billed_command_id: opt_uuid(r, "billed_command_id")?,
        memo: opt_str(r, "memo")?,
        created_command_id: req_uuid(r, "created_command_id")?,
        created_at: ts(r, "created_at"),
        updated_at: ts(r, "updated_at"),
        row_version: req_i64(r, "row_version")?,
    })
}

pub async fn insert_time_entry(
    tx: &DatabaseTransaction,
    e: &TimeEntry,
) -> Result<TimeEntry, ProjectsError> {
    let row = tx
        .query_one(stmt(
            &format!(
                "INSERT INTO proj_time_entries (time_entry_id, entity_id, project_id, \
                 cost_center_id, worker_principal_id, worker_kind, rate_key, work_date, \
                 hours, classification, lifecycle, memo, created_command_id) \
                 VALUES ($1::uuid,$2::uuid,$3::uuid,$4::uuid,$5::uuid,$6,$7,$8::date,\
                 $9::numeric,$10,$11,$12,$13::uuid) \
                 ON CONFLICT (time_entry_id) DO NOTHING \
                 RETURNING {TIME_COLS}"
            ),
            vec![
                e.time_entry_id.to_string().into(),
                e.entity_id.to_string().into(),
                e.project_id.to_string().into(),
                opt_v(&e.cost_center_id),
                e.worker_principal_id.to_string().into(),
                e.worker_kind.clone().into(),
                e.rate_key.clone().into(),
                e.work_date.to_db_string().into(),
                e.hours.to_string().into(),
                e.classification.as_str().into(),
                e.lifecycle.as_str().into(),
                opt_s(&e.memo),
                e.created_command_id.to_string().into(),
            ],
        ))
        .await?;
    match row {
        Some(r) => time_decode(&r),
        None => get_time_entry(tx, &e.entity_id, &e.time_entry_id)
            .await?
            .ok_or_else(|| ProjectsError::dependency("time_entry_converge")),
    }
}

pub async fn get_time_entry(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    time_entry_id: &Uuid,
) -> Result<Option<TimeEntry>, ProjectsError> {
    tx.query_one(stmt(
        &format!(
            "SELECT {TIME_COLS} FROM proj_time_entries \
                  WHERE entity_id = $1::uuid AND time_entry_id = $2::uuid"
        ),
        vec![
            entity_id.to_string().into(),
            time_entry_id.to_string().into(),
        ],
    ))
    .await?
    .map(|r| time_decode(&r))
    .transpose()
}

pub async fn get_time_entry_for_update(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    time_entry_id: &Uuid,
) -> Result<Option<TimeEntry>, ProjectsError> {
    tx.query_one(stmt(
        &format!(
            "SELECT {TIME_COLS} FROM proj_time_entries \
                  WHERE entity_id = $1::uuid AND time_entry_id = $2::uuid FOR UPDATE"
        ),
        vec![
            entity_id.to_string().into(),
            time_entry_id.to_string().into(),
        ],
    ))
    .await?
    .map(|r| time_decode(&r))
    .transpose()
}

/// Lifecycle move for non-priced transitions (approve/reject/cancel).
pub async fn update_time_entry_lifecycle(
    tx: &DatabaseTransaction,
    entry: &TimeEntry,
    expected_version: i64,
) -> Result<TimeEntry, ProjectsError> {
    let row = tx
        .query_one(stmt(
            &format!(
                "UPDATE proj_time_entries SET lifecycle = $3, \
                 row_version = row_version + 1 \
                 WHERE time_entry_id = $1::uuid AND row_version = $2::bigint \
                 RETURNING {TIME_COLS}"
            ),
            vec![
                entry.time_entry_id.to_string().into(),
                expected_version.into(),
                entry.lifecycle.as_str().into(),
            ],
        ))
        .await?;
    match row {
        Some(r) => time_decode(&r),
        None => Err(ProjectsError::version_conflict(
            "time_entry",
            entry.time_entry_id,
        )),
    }
}

/// The one-time price stamp — write-once under the guard.
pub async fn price_time_entry(
    tx: &DatabaseTransaction,
    entry: &TimeEntry,
    expected_version: i64,
) -> Result<TimeEntry, ProjectsError> {
    let row = tx
        .query_one(stmt(
            &format!(
                "UPDATE proj_time_entries SET lifecycle = 'PRICED', \
                 rate_profile_id = $3::uuid, rate_version_no = $4::integer, \
                 unit_price = $5::numeric, priced_amount = $6::numeric, \
                 priced_at = NOW(), priced_command_id = $7::uuid, \
                 row_version = row_version + 1 \
                 WHERE time_entry_id = $1::uuid AND row_version = $2::bigint \
                 RETURNING {TIME_COLS}"
            ),
            vec![
                entry.time_entry_id.to_string().into(),
                expected_version.into(),
                opt_v(&entry.rate_profile_id),
                opt_i(&entry.rate_version_no),
                opt_dec_v(&entry.unit_price),
                opt_dec_v(&entry.priced_amount),
                opt_v(&entry.priced_command_id),
            ],
        ))
        .await?;
    match row {
        Some(r) => time_decode(&r),
        None => Err(ProjectsError::version_conflict(
            "time_entry",
            entry.time_entry_id,
        )),
    }
}

/// Mark a priced entry billed (downstream billing hook).
pub async fn mark_time_billed(
    tx: &DatabaseTransaction,
    entry: &TimeEntry,
    billed_ref: &str,
    command_id: &Uuid,
    expected_version: i64,
) -> Result<TimeEntry, ProjectsError> {
    let row = tx
        .query_one(stmt(
            &format!(
                "UPDATE proj_time_entries SET billed_state = 'BILLED', billed_ref = $3, \
                 billed_command_id = $4::uuid, row_version = row_version + 1 \
                 WHERE time_entry_id = $1::uuid AND row_version = $2::bigint \
                 RETURNING {TIME_COLS}"
            ),
            vec![
                entry.time_entry_id.to_string().into(),
                expected_version.into(),
                billed_ref.into(),
                command_id.to_string().into(),
            ],
        ))
        .await?;
    match row {
        Some(r) => time_decode(&r),
        None => Err(ProjectsError::version_conflict(
            "time_entry",
            entry.time_entry_id,
        )),
    }
}

// ===========================================================================
// proj_cost_entries
// ===========================================================================

const COST_COLS: &str = "cost_entry_id::text, entity_id::text, project_id::text, \
     cost_center_id::text, supplier_party_id::text, entry_date::text, description, \
     currency, amount::text, classification, lifecycle, billed_state, billed_ref, \
     billed_command_id::text, dedupe_key, created_command_id::text, created_at, \
     row_version::text";

fn cost_decode(r: &QueryResult) -> Result<CostEntry, ProjectsError> {
    Ok(CostEntry {
        cost_entry_id: req_uuid(r, "cost_entry_id")?,
        entity_id: req_uuid(r, "entity_id")?,
        project_id: req_uuid(r, "project_id")?,
        cost_center_id: opt_uuid(r, "cost_center_id")?,
        supplier_party_id: opt_uuid(r, "supplier_party_id")?,
        entry_date: req_date(r, "entry_date")?,
        description: req_str(r, "description")?,
        currency: req_str(r, "currency")?,
        amount: dec(r, "amount")?,
        classification: BillableClassification::parse(&req_str(r, "classification")?)
            .ok_or_else(|| ProjectsError::dependency("classification_decode"))?,
        lifecycle: CostEntryLifecycle::parse(&req_str(r, "lifecycle")?)
            .ok_or_else(|| ProjectsError::dependency("lifecycle_decode"))?,
        billed_state: BilledState::parse(&req_str(r, "billed_state")?)
            .ok_or_else(|| ProjectsError::dependency("billed_state_decode"))?,
        billed_ref: opt_str(r, "billed_ref")?,
        billed_command_id: opt_uuid(r, "billed_command_id")?,
        dedupe_key: req_str(r, "dedupe_key")?,
        created_command_id: req_uuid(r, "created_command_id")?,
        created_at: ts(r, "created_at"),
        row_version: req_i64(r, "row_version")?,
    })
}

pub async fn insert_cost_entry(
    tx: &DatabaseTransaction,
    e: &CostEntry,
) -> Result<CostEntry, ProjectsError> {
    let row = tx
        .query_one(stmt(
            &format!(
                "INSERT INTO proj_cost_entries (cost_entry_id, entity_id, project_id, \
                 cost_center_id, supplier_party_id, entry_date, description, currency, \
                 amount, classification, lifecycle, dedupe_key, created_command_id) \
                 VALUES ($1::uuid,$2::uuid,$3::uuid,$4::uuid,$5::uuid,$6::date,$7,$8,\
                 $9::numeric,$10,$11,$12,$13::uuid) \
                 ON CONFLICT (entity_id, project_id, dedupe_key) DO NOTHING \
                 RETURNING {COST_COLS}"
            ),
            vec![
                e.cost_entry_id.to_string().into(),
                e.entity_id.to_string().into(),
                e.project_id.to_string().into(),
                opt_v(&e.cost_center_id),
                opt_v(&e.supplier_party_id),
                e.entry_date.to_db_string().into(),
                e.description.clone().into(),
                e.currency.clone().into(),
                e.amount.to_string().into(),
                e.classification.as_str().into(),
                e.lifecycle.as_str().into(),
                e.dedupe_key.clone().into(),
                e.created_command_id.to_string().into(),
            ],
        ))
        .await?;
    match row {
        Some(r) => cost_decode(&r),
        None => get_cost_entry(tx, &e.entity_id, &e.cost_entry_id)
            .await?
            .ok_or_else(|| ProjectsError::dependency("cost_entry_converge")),
    }
}

/// The dedupe-anchor lookup — replays resolve the recorded cost entry.
pub async fn get_cost_entry_by_dedupe(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    project_id: &Uuid,
    dedupe_key: &str,
) -> Result<Option<CostEntry>, ProjectsError> {
    tx.query_one(stmt(
        &format!(
            "SELECT {COST_COLS} FROM proj_cost_entries \
                  WHERE entity_id = $1::uuid AND project_id = $2::uuid AND dedupe_key = $3"
        ),
        vec![
            entity_id.to_string().into(),
            project_id.to_string().into(),
            dedupe_key.into(),
        ],
    ))
    .await?
    .map(|r| cost_decode(&r))
    .transpose()
}

pub async fn get_cost_entry(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    cost_entry_id: &Uuid,
) -> Result<Option<CostEntry>, ProjectsError> {
    tx.query_one(stmt(
        &format!(
            "SELECT {COST_COLS} FROM proj_cost_entries \
                  WHERE entity_id = $1::uuid AND cost_entry_id = $2::uuid"
        ),
        vec![
            entity_id.to_string().into(),
            cost_entry_id.to_string().into(),
        ],
    ))
    .await?
    .map(|r| cost_decode(&r))
    .transpose()
}

pub async fn get_cost_entry_for_update(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    cost_entry_id: &Uuid,
) -> Result<Option<CostEntry>, ProjectsError> {
    tx.query_one(stmt(
        &format!(
            "SELECT {COST_COLS} FROM proj_cost_entries \
                  WHERE entity_id = $1::uuid AND cost_entry_id = $2::uuid FOR UPDATE"
        ),
        vec![
            entity_id.to_string().into(),
            cost_entry_id.to_string().into(),
        ],
    ))
    .await?
    .map(|r| cost_decode(&r))
    .transpose()
}

pub async fn update_cost_entry_lifecycle(
    tx: &DatabaseTransaction,
    entry: &CostEntry,
    expected_version: i64,
) -> Result<CostEntry, ProjectsError> {
    let row = tx
        .query_one(stmt(
            &format!(
                "UPDATE proj_cost_entries SET lifecycle = $3, \
                 row_version = row_version + 1 \
                 WHERE cost_entry_id = $1::uuid AND row_version = $2::bigint \
                 RETURNING {COST_COLS}"
            ),
            vec![
                entry.cost_entry_id.to_string().into(),
                expected_version.into(),
                entry.lifecycle.as_str().into(),
            ],
        ))
        .await?;
    match row {
        Some(r) => cost_decode(&r),
        None => Err(ProjectsError::version_conflict(
            "cost_entry",
            entry.cost_entry_id,
        )),
    }
}

pub async fn mark_cost_billed(
    tx: &DatabaseTransaction,
    entry: &CostEntry,
    billed_ref: &str,
    command_id: &Uuid,
    expected_version: i64,
) -> Result<CostEntry, ProjectsError> {
    let row = tx
        .query_one(stmt(
            &format!(
                "UPDATE proj_cost_entries SET billed_state = 'BILLED', billed_ref = $3, \
                 billed_command_id = $4::uuid, row_version = row_version + 1 \
                 WHERE cost_entry_id = $1::uuid AND row_version = $2::bigint \
                 RETURNING {COST_COLS}"
            ),
            vec![
                entry.cost_entry_id.to_string().into(),
                expected_version.into(),
                billed_ref.into(),
                command_id.to_string().into(),
            ],
        ))
        .await?;
    match row {
        Some(r) => cost_decode(&r),
        None => Err(ProjectsError::version_conflict(
            "cost_entry",
            entry.cost_entry_id,
        )),
    }
}

// ===========================================================================
// proj_rate_profiles + versions
// ===========================================================================

const PROFILE_COLS: &str = "rate_profile_id::text, entity_id::text, name, currency, \
     lifecycle, created_command_id::text, created_at, row_version::text";

fn profile_decode(r: &QueryResult) -> Result<RateProfile, ProjectsError> {
    Ok(RateProfile {
        rate_profile_id: req_uuid(r, "rate_profile_id")?,
        entity_id: req_uuid(r, "entity_id")?,
        name: req_str(r, "name")?,
        currency: req_str(r, "currency")?,
        lifecycle: PolicyLifecycle::parse(&req_str(r, "lifecycle")?)
            .ok_or_else(|| ProjectsError::dependency("lifecycle_decode"))?,
        created_command_id: req_uuid(r, "created_command_id")?,
        created_at: ts(r, "created_at"),
        row_version: req_i64(r, "row_version")?,
    })
}

pub async fn insert_rate_profile(
    tx: &DatabaseTransaction,
    p: &RateProfile,
) -> Result<RateProfile, ProjectsError> {
    let row = tx
        .query_one(stmt(
            &format!(
                "INSERT INTO proj_rate_profiles (rate_profile_id, entity_id, name, currency, \
                 lifecycle, created_command_id) \
                 VALUES ($1::uuid,$2::uuid,$3,$4,$5,$6::uuid) \
                 ON CONFLICT (rate_profile_id) DO NOTHING \
                 RETURNING {PROFILE_COLS}"
            ),
            vec![
                p.rate_profile_id.to_string().into(),
                p.entity_id.to_string().into(),
                p.name.clone().into(),
                p.currency.clone().into(),
                p.lifecycle.as_str().into(),
                p.created_command_id.to_string().into(),
            ],
        ))
        .await?;
    match row {
        Some(r) => profile_decode(&r),
        None => get_rate_profile(tx, &p.entity_id, &p.rate_profile_id)
            .await?
            .ok_or_else(|| ProjectsError::dependency("profile_converge")),
    }
}

pub async fn get_rate_profile(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    rate_profile_id: &Uuid,
) -> Result<Option<RateProfile>, ProjectsError> {
    tx.query_one(stmt(
        &format!(
            "SELECT {PROFILE_COLS} FROM proj_rate_profiles \
                  WHERE entity_id = $1::uuid AND rate_profile_id = $2::uuid"
        ),
        vec![
            entity_id.to_string().into(),
            rate_profile_id.to_string().into(),
        ],
    ))
    .await?
    .map(|r| profile_decode(&r))
    .transpose()
}

const RATE_VERSION_COLS: &str = "rate_version_id::text, entity_id::text, rate_profile_id::text, \
     version_no::text, effective_from::text, effective_to::text, lifecycle, \
     approved_command_id::text, approved_by_id::text, approved_at, \
     created_command_id::text, created_at, row_version::text";

fn rate_version_decode(r: &QueryResult) -> Result<RateVersion, ProjectsError> {
    Ok(RateVersion {
        rate_version_id: req_uuid(r, "rate_version_id")?,
        entity_id: req_uuid(r, "entity_id")?,
        rate_profile_id: req_uuid(r, "rate_profile_id")?,
        version_no: req_i32(r, "version_no")?,
        effective_from: req_date(r, "effective_from")?,
        effective_to: opt_date(r, "effective_to")?,
        lifecycle: RateVersionLifecycle::parse(&req_str(r, "lifecycle")?)
            .ok_or_else(|| ProjectsError::dependency("lifecycle_decode"))?,
        approved_command_id: opt_uuid(r, "approved_command_id")?,
        approved_by_id: opt_uuid(r, "approved_by_id")?,
        approved_at: ts(r, "approved_at"),
        created_command_id: req_uuid(r, "created_command_id")?,
        created_at: ts(r, "created_at"),
        row_version: req_i64(r, "row_version")?,
    })
}

pub async fn insert_rate_version(
    tx: &DatabaseTransaction,
    v: &RateVersion,
) -> Result<RateVersion, ProjectsError> {
    let row = tx
        .query_one(stmt(
            &format!(
                "INSERT INTO proj_rate_versions (rate_version_id, entity_id, rate_profile_id, \
                 version_no, effective_from, effective_to, lifecycle, created_command_id) \
                 VALUES ($1::uuid,$2::uuid,$3::uuid,$4::integer,$5::date,$6::date,$7,$8::uuid) \
                 ON CONFLICT (rate_version_id) DO NOTHING \
                 RETURNING {RATE_VERSION_COLS}"
            ),
            vec![
                v.rate_version_id.to_string().into(),
                v.entity_id.to_string().into(),
                v.rate_profile_id.to_string().into(),
                v.version_no.into(),
                v.effective_from.to_db_string().into(),
                opt_d(&v.effective_to),
                v.lifecycle.as_str().into(),
                v.created_command_id.to_string().into(),
            ],
        ))
        .await?;
    match row {
        Some(r) => rate_version_decode(&r),
        None => get_rate_version(tx, &v.entity_id, &v.rate_version_id)
            .await?
            .ok_or_else(|| ProjectsError::dependency("rate_version_converge")),
    }
}

pub async fn get_rate_version(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    rate_version_id: &Uuid,
) -> Result<Option<RateVersion>, ProjectsError> {
    tx.query_one(stmt(
        &format!(
            "SELECT {RATE_VERSION_COLS} FROM proj_rate_versions \
                  WHERE entity_id = $1::uuid AND rate_version_id = $2::uuid"
        ),
        vec![
            entity_id.to_string().into(),
            rate_version_id.to_string().into(),
        ],
    ))
    .await?
    .map(|r| rate_version_decode(&r))
    .transpose()
}

pub async fn get_rate_version_for_update(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    rate_version_id: &Uuid,
) -> Result<Option<RateVersion>, ProjectsError> {
    tx.query_one(stmt(
        &format!(
            "SELECT {RATE_VERSION_COLS} FROM proj_rate_versions \
                  WHERE entity_id = $1::uuid AND rate_version_id = $2::uuid FOR UPDATE"
        ),
        vec![
            entity_id.to_string().into(),
            rate_version_id.to_string().into(),
        ],
    ))
    .await?
    .map(|r| rate_version_decode(&r))
    .transpose()
}

/// The APPROVED version covering `on` — latest effective_from wins.
pub async fn approved_version_at(
    tx: &DatabaseTransaction,
    rate_profile_id: &Uuid,
    on: &AccountingDate,
) -> Result<Option<RateVersion>, ProjectsError> {
    tx.query_one(stmt(
        &format!(
            "SELECT {RATE_VERSION_COLS} FROM proj_rate_versions \
                  WHERE rate_profile_id = $1::uuid AND lifecycle = 'APPROVED' \
                  AND effective_from <= $2::date \
                  AND (effective_to IS NULL OR effective_to > $2::date) \
                  ORDER BY effective_from DESC LIMIT 1"
        ),
        vec![rate_profile_id.to_string().into(), on.to_db_string().into()],
    ))
    .await?
    .map(|r| rate_version_decode(&r))
    .transpose()
}

/// The next version number for a profile.
pub async fn next_version_no(
    tx: &DatabaseTransaction,
    rate_profile_id: &Uuid,
) -> Result<i32, ProjectsError> {
    let v = tx
        .query_one(stmt(
            "SELECT (COALESCE(MAX(version_no), 0) + 1)::text AS v \
             FROM proj_rate_versions WHERE rate_profile_id = $1::uuid",
            vec![rate_profile_id.to_string().into()],
        ))
        .await?
        .and_then(|r| r.try_get::<Option<String>>("", "v").ok().flatten())
        .ok_or_else(|| ProjectsError::dependency("version_seq"))?;
    v.parse()
        .map_err(|_| ProjectsError::dependency("version_seq_decode"))
}

/// Count APPROVED versions overlapping `[from, to)` — the effective-date
/// non-overlap rule (a version's window must not cover the same day).
pub async fn overlapping_approved(
    tx: &DatabaseTransaction,
    rate_profile_id: &Uuid,
    exclude_version_id: &Uuid,
    from: &AccountingDate,
    to: &Option<AccountingDate>,
) -> Result<i64, ProjectsError> {
    let v = tx
        .query_one(stmt(
            "SELECT COUNT(*)::text AS v FROM proj_rate_versions \
             WHERE rate_profile_id = $1::uuid AND lifecycle = 'APPROVED' \
             AND rate_version_id <> $2::uuid \
             AND effective_from < COALESCE($3::date, DATE '9999-12-31') \
             AND (effective_to IS NULL OR effective_to > $4::date)",
            vec![
                rate_profile_id.to_string().into(),
                exclude_version_id.to_string().into(),
                opt_d(to),
                from.to_db_string().into(),
            ],
        ))
        .await?
        .and_then(|r| r.try_get::<Option<String>>("", "v").ok().flatten())
        .ok_or_else(|| ProjectsError::dependency("overlap_count"))?;
    v.parse()
        .map_err(|_| ProjectsError::dependency("overlap_count_decode"))
}

pub async fn update_rate_version(
    tx: &DatabaseTransaction,
    v: &RateVersion,
    expected_version: i64,
) -> Result<RateVersion, ProjectsError> {
    let row = tx
        .query_one(stmt(
            &format!(
                "UPDATE proj_rate_versions SET lifecycle = $3, \
                 approved_command_id = $4::uuid, approved_by_id = $5::uuid, \
                 approved_at = $6::timestamptz, row_version = row_version + 1 \
                 WHERE rate_version_id = $1::uuid AND row_version = $2::bigint \
                 RETURNING {RATE_VERSION_COLS}"
            ),
            vec![
                v.rate_version_id.to_string().into(),
                expected_version.into(),
                v.lifecycle.as_str().into(),
                opt_v(&v.approved_command_id),
                opt_v(&v.approved_by_id),
                opt_ts(&v.approved_at),
            ],
        ))
        .await?;
    match row {
        Some(r) => rate_version_decode(&r),
        None => Err(ProjectsError::version_conflict(
            "rate_version",
            v.rate_version_id,
        )),
    }
}

pub async fn insert_rate_line(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    line: &RateVersionLine,
) -> Result<(), ProjectsError> {
    tx.execute(stmt(
        "INSERT INTO proj_rate_version_lines (rate_line_id, entity_id, rate_version_id, \
         rate_key, unit_price) \
         VALUES ($1::uuid,$2::uuid,$3::uuid,$4,$5::numeric) \
         ON CONFLICT (rate_version_id, rate_key) DO NOTHING",
        vec![
            line.rate_line_id.to_string().into(),
            entity_id.to_string().into(),
            line.rate_version_id.to_string().into(),
            line.rate_key.clone().into(),
            line.unit_price.to_string().into(),
        ],
    ))
    .await?;
    Ok(())
}

/// The unit price for a rate key under a version — `None` means the key
/// is not priced in this version.
pub async fn rate_line_price(
    tx: &DatabaseTransaction,
    rate_version_id: &Uuid,
    rate_key: &str,
) -> Result<Option<Decimal>, ProjectsError> {
    tx.query_one(stmt(
        "SELECT unit_price::text FROM proj_rate_version_lines \
         WHERE rate_version_id = $1::uuid AND rate_key = $2",
        vec![rate_version_id.to_string().into(), rate_key.into()],
    ))
    .await?
    .map(|r| dec(&r, "unit_price"))
    .transpose()
}

// ===========================================================================
// proj_milestones
// ===========================================================================

const MILESTONE_COLS: &str = "milestone_id::text, entity_id::text, project_id::text, \
     seq::text, name, due_date::text, amount::text, currency, lifecycle, \
     reached_command_id::text, reached_at, created_command_id::text, created_at, \
     row_version::text";

fn milestone_decode(r: &QueryResult) -> Result<Milestone, ProjectsError> {
    Ok(Milestone {
        milestone_id: req_uuid(r, "milestone_id")?,
        entity_id: req_uuid(r, "entity_id")?,
        project_id: req_uuid(r, "project_id")?,
        seq: req_i32(r, "seq")?,
        name: req_str(r, "name")?,
        due_date: opt_date(r, "due_date")?,
        amount: opt_dec(r, "amount")?,
        currency: opt_str(r, "currency")?,
        lifecycle: MilestoneLifecycle::parse(&req_str(r, "lifecycle")?)
            .ok_or_else(|| ProjectsError::dependency("lifecycle_decode"))?,
        reached_command_id: opt_uuid(r, "reached_command_id")?,
        reached_at: ts(r, "reached_at"),
        created_command_id: req_uuid(r, "created_command_id")?,
        created_at: ts(r, "created_at"),
        row_version: req_i64(r, "row_version")?,
    })
}

pub async fn insert_milestone(
    tx: &DatabaseTransaction,
    m: &Milestone,
) -> Result<Milestone, ProjectsError> {
    let row = tx
        .query_one(stmt(
            &format!(
                "INSERT INTO proj_milestones (milestone_id, entity_id, project_id, seq, \
                 name, due_date, amount, currency, lifecycle, created_command_id) \
                 VALUES ($1::uuid,$2::uuid,$3::uuid,$4::integer,$5,$6::date,$7::numeric,$8,$9,$10::uuid) \
                 ON CONFLICT (project_id, seq) DO NOTHING \
                 RETURNING {MILESTONE_COLS}"
            ),
            vec![
                m.milestone_id.to_string().into(),
                m.entity_id.to_string().into(),
                m.project_id.to_string().into(),
                m.seq.into(),
                m.name.clone().into(),
                opt_d(&m.due_date),
                opt_dec_v(&m.amount),
                opt_s(&m.currency),
                m.lifecycle.as_str().into(),
                m.created_command_id.to_string().into(),
            ],
        ))
        .await?;
    match row {
        Some(r) => milestone_decode(&r),
        None => get_milestone(tx, &m.entity_id, &m.milestone_id)
            .await?
            .ok_or_else(|| ProjectsError::dependency("milestone_converge")),
    }
}

pub async fn get_milestone(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    milestone_id: &Uuid,
) -> Result<Option<Milestone>, ProjectsError> {
    tx.query_one(stmt(
        &format!(
            "SELECT {MILESTONE_COLS} FROM proj_milestones \
                  WHERE entity_id = $1::uuid AND milestone_id = $2::uuid"
        ),
        vec![
            entity_id.to_string().into(),
            milestone_id.to_string().into(),
        ],
    ))
    .await?
    .map(|r| milestone_decode(&r))
    .transpose()
}

pub async fn get_milestone_for_update(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    milestone_id: &Uuid,
) -> Result<Option<Milestone>, ProjectsError> {
    tx.query_one(stmt(
        &format!(
            "SELECT {MILESTONE_COLS} FROM proj_milestones \
                  WHERE entity_id = $1::uuid AND milestone_id = $2::uuid FOR UPDATE"
        ),
        vec![
            entity_id.to_string().into(),
            milestone_id.to_string().into(),
        ],
    ))
    .await?
    .map(|r| milestone_decode(&r))
    .transpose()
}

pub async fn update_milestone(
    tx: &DatabaseTransaction,
    m: &Milestone,
    expected_version: i64,
) -> Result<Milestone, ProjectsError> {
    let row = tx
        .query_one(stmt(
            &format!(
                "UPDATE proj_milestones SET lifecycle = $3, \
                 reached_command_id = $4::uuid, reached_at = $5::timestamptz, \
                 row_version = row_version + 1 \
                 WHERE milestone_id = $1::uuid AND row_version = $2::bigint \
                 RETURNING {MILESTONE_COLS}"
            ),
            vec![
                m.milestone_id.to_string().into(),
                expected_version.into(),
                m.lifecycle.as_str().into(),
                opt_v(&m.reached_command_id),
                opt_ts(&m.reached_at),
            ],
        ))
        .await?;
    match row {
        Some(r) => milestone_decode(&r),
        None => Err(ProjectsError::version_conflict("milestone", m.milestone_id)),
    }
}

// ===========================================================================
// proj_recur_templates + versions + occurrences + usage + events
// ===========================================================================

const TEMPLATE_COLS: &str = "template_id::text, entity_id::text, book_id::text, \
     project_id::text, party_id::text, code, document_kind, generation_mode, \
     currency, frequency, start_date::text, end_date::text, cycles_total::text, \
     renewal, renewal_cycles::text, max_renewals::text, renewals_used::text, \
     cancel_effective, cancelled_command_id::text, cancelled_at, \
     next_period_start::text, generated_count::text, lifecycle, event_seq::text, \
     created_command_id::text, created_at, updated_at, row_version::text";

fn template_decode(r: &QueryResult) -> Result<RecurTemplate, ProjectsError> {
    Ok(RecurTemplate {
        template_id: req_uuid(r, "template_id")?,
        entity_id: req_uuid(r, "entity_id")?,
        book_id: req_uuid(r, "book_id")?,
        project_id: opt_uuid(r, "project_id")?,
        party_id: req_uuid(r, "party_id")?,
        code: req_str(r, "code")?,
        document_kind: RecurDocumentKind::parse(&req_str(r, "document_kind")?)
            .ok_or_else(|| ProjectsError::dependency("document_kind_decode"))?,
        generation_mode: GenerationMode::parse(&req_str(r, "generation_mode")?)
            .ok_or_else(|| ProjectsError::dependency("generation_mode_decode"))?,
        currency: req_str(r, "currency")?,
        frequency: Frequency::parse(&req_str(r, "frequency")?)
            .ok_or_else(|| ProjectsError::dependency("frequency_decode"))?,
        start_date: req_date(r, "start_date")?,
        end_date: opt_date(r, "end_date")?,
        cycles_total: opt_i32(r, "cycles_total")?,
        renewal: RenewalKind::parse(&req_str(r, "renewal")?)
            .ok_or_else(|| ProjectsError::dependency("renewal_decode"))?,
        renewal_cycles: opt_i32(r, "renewal_cycles")?,
        max_renewals: opt_i32(r, "max_renewals")?,
        renewals_used: req_i32(r, "renewals_used")?,
        cancel_effective: opt_str(r, "cancel_effective")?
            .map(|s| {
                CancelEffective::parse(&s)
                    .ok_or_else(|| ProjectsError::dependency("cancel_effective_decode"))
            })
            .transpose()?,
        cancelled_command_id: opt_uuid(r, "cancelled_command_id")?,
        cancelled_at: ts(r, "cancelled_at"),
        next_period_start: req_date(r, "next_period_start")?,
        generated_count: req_i32(r, "generated_count")?,
        lifecycle: RecurTemplateLifecycle::parse(&req_str(r, "lifecycle")?)
            .ok_or_else(|| ProjectsError::dependency("lifecycle_decode"))?,
        event_seq: req_i64(r, "event_seq")?,
        created_command_id: req_uuid(r, "created_command_id")?,
        created_at: ts(r, "created_at"),
        updated_at: ts(r, "updated_at"),
        row_version: req_i64(r, "row_version")?,
    })
}

pub async fn insert_template(
    tx: &DatabaseTransaction,
    t: &RecurTemplate,
) -> Result<RecurTemplate, ProjectsError> {
    let row = tx
        .query_one(stmt(
            &format!(
                "INSERT INTO proj_recur_templates (template_id, entity_id, book_id, \
                 project_id, party_id, code, document_kind, generation_mode, currency, \
                 frequency, start_date, end_date, cycles_total, renewal, renewal_cycles, \
                 max_renewals, next_period_start, lifecycle, created_command_id) \
                 VALUES ($1::uuid,$2::uuid,$3::uuid,$4::uuid,$5::uuid,$6,$7,$8,$9,$10,\
                 $11::date,$12::date,$13::integer,$14,$15::integer,$16::integer,$17::date,$18,$19::uuid) \
                 ON CONFLICT (template_id) DO NOTHING \
                 RETURNING {TEMPLATE_COLS}"
            ),
            vec![
                t.template_id.to_string().into(),
                t.entity_id.to_string().into(),
                t.book_id.to_string().into(),
                opt_v(&t.project_id),
                t.party_id.to_string().into(),
                t.code.clone().into(),
                t.document_kind.as_str().into(),
                t.generation_mode.as_str().into(),
                t.currency.clone().into(),
                t.frequency.as_str().into(),
                t.start_date.to_db_string().into(),
                opt_d(&t.end_date),
                opt_i(&t.cycles_total),
                t.renewal.as_str().into(),
                opt_i(&t.renewal_cycles),
                opt_i(&t.max_renewals),
                t.next_period_start.to_db_string().into(),
                t.lifecycle.as_str().into(),
                t.created_command_id.to_string().into(),
            ],
        ))
        .await?;
    match row {
        Some(r) => template_decode(&r),
        None => get_template(tx, &t.entity_id, &t.template_id)
            .await?
            .ok_or_else(|| ProjectsError::dependency("template_converge")),
    }
}

pub async fn get_template(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    template_id: &Uuid,
) -> Result<Option<RecurTemplate>, ProjectsError> {
    tx.query_one(stmt(
        &format!(
            "SELECT {TEMPLATE_COLS} FROM proj_recur_templates \
                  WHERE entity_id = $1::uuid AND template_id = $2::uuid"
        ),
        vec![entity_id.to_string().into(), template_id.to_string().into()],
    ))
    .await?
    .map(|r| template_decode(&r))
    .transpose()
}

/// Serialize on the template row — scans and generations serialize.
pub async fn get_template_for_update(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    template_id: &Uuid,
) -> Result<Option<RecurTemplate>, ProjectsError> {
    tx.query_one(stmt(
        &format!(
            "SELECT {TEMPLATE_COLS} FROM proj_recur_templates \
                  WHERE entity_id = $1::uuid AND template_id = $2::uuid FOR UPDATE"
        ),
        vec![entity_id.to_string().into(), template_id.to_string().into()],
    ))
    .await?
    .map(|r| template_decode(&r))
    .transpose()
}

/// Templates whose next period is due at/before `as_of`.
pub async fn due_templates(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    as_of: &AccountingDate,
) -> Result<Vec<RecurTemplate>, ProjectsError> {
    let rows = tx
        .query_all(stmt(
            &format!(
                "SELECT {TEMPLATE_COLS} FROM proj_recur_templates \
                      WHERE entity_id = $1::uuid AND lifecycle = 'ACTIVE' \
                      AND next_period_start <= $2::date \
                      ORDER BY next_period_start, template_id"
            ),
            vec![entity_id.to_string().into(), as_of.to_db_string().into()],
        ))
        .await?;
    rows.iter().map(template_decode).collect()
}

pub async fn update_template(
    tx: &DatabaseTransaction,
    t: &RecurTemplate,
    expected_version: i64,
) -> Result<RecurTemplate, ProjectsError> {
    let row = tx
        .query_one(stmt(
            &format!(
                "UPDATE proj_recur_templates SET end_date = $3::date, \
                 cycles_total = $4::integer, renewals_used = $5::integer, \
                 cancel_effective = $6, cancelled_command_id = $7::uuid, \
                 cancelled_at = $8::timestamptz, next_period_start = $9::date, \
                 generated_count = $10::integer, lifecycle = $11, \
                 event_seq = $12::bigint, row_version = row_version + 1 \
                 WHERE template_id = $1::uuid AND row_version = $2::bigint \
                 RETURNING {TEMPLATE_COLS}"
            ),
            vec![
                t.template_id.to_string().into(),
                expected_version.into(),
                opt_d(&t.end_date),
                opt_i(&t.cycles_total),
                t.renewals_used.into(),
                t.cancel_effective.map(|c| c.as_str()).into(),
                opt_v(&t.cancelled_command_id),
                opt_ts(&t.cancelled_at),
                t.next_period_start.to_db_string().into(),
                t.generated_count.into(),
                t.lifecycle.as_str().into(),
                t.event_seq.into(),
            ],
        ))
        .await?;
    match row {
        Some(r) => template_decode(&r),
        None => Err(ProjectsError::version_conflict("template", t.template_id)),
    }
}

#[allow(clippy::too_many_arguments)]
pub async fn insert_recur_event(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    template_id: &Uuid,
    seq: i64,
    kind: RecurEventKind,
    detail: &serde_json::Value,
    command_id: &Uuid,
    event_id: &Uuid,
) -> Result<(), ProjectsError> {
    tx.execute(stmt(
        "INSERT INTO proj_recur_events (event_id, entity_id, template_id, seq, kind, \
         detail, command_id) \
         VALUES ($1::uuid,$2::uuid,$3::uuid,$4::bigint,$5,$6::jsonb,$7::uuid)",
        vec![
            event_id.to_string().into(),
            entity_id.to_string().into(),
            template_id.to_string().into(),
            seq.into(),
            kind.as_str().into(),
            detail.to_string().into(),
            command_id.to_string().into(),
        ],
    ))
    .await?;
    Ok(())
}

const TEMPLATE_VERSION_COLS: &str = "template_version_id::text, entity_id::text, \
     template_id::text, version_no::text, effective_from::text, spec::text, \
     created_command_id::text, created_at, row_version::text";

fn template_version_decode(r: &QueryResult) -> Result<RecurTemplateVersion, ProjectsError> {
    Ok(RecurTemplateVersion {
        template_version_id: req_uuid(r, "template_version_id")?,
        entity_id: req_uuid(r, "entity_id")?,
        template_id: req_uuid(r, "template_id")?,
        version_no: req_i32(r, "version_no")?,
        effective_from: req_date(r, "effective_from")?,
        spec: opt_json(r, "spec")?.unwrap_or(serde_json::Value::Null),
        created_command_id: req_uuid(r, "created_command_id")?,
        created_at: ts(r, "created_at"),
        row_version: req_i64(r, "row_version")?,
    })
}

pub async fn insert_template_version(
    tx: &DatabaseTransaction,
    v: &RecurTemplateVersion,
) -> Result<RecurTemplateVersion, ProjectsError> {
    let row = tx
        .query_one(stmt(
            &format!(
                "INSERT INTO proj_recur_template_versions (template_version_id, entity_id, \
                 template_id, version_no, effective_from, spec, created_command_id) \
                 VALUES ($1::uuid,$2::uuid,$3::uuid,$4::integer,$5::date,$6::jsonb,$7::uuid) \
                 ON CONFLICT (template_id, version_no) DO NOTHING \
                 RETURNING {TEMPLATE_VERSION_COLS}"
            ),
            vec![
                v.template_version_id.to_string().into(),
                v.entity_id.to_string().into(),
                v.template_id.to_string().into(),
                v.version_no.into(),
                v.effective_from.to_db_string().into(),
                v.spec.to_string().into(),
                v.created_command_id.to_string().into(),
            ],
        ))
        .await?;
    match row {
        Some(r) => template_version_decode(&r),
        None => tx
            .query_one(stmt(
                &format!(
                    "SELECT {TEMPLATE_VERSION_COLS} FROM proj_recur_template_versions \
                          WHERE template_id = $1::uuid AND version_no = $2::integer"
                ),
                vec![v.template_id.to_string().into(), v.version_no.into()],
            ))
            .await?
            .map(|r| template_version_decode(&r))
            .transpose()?
            .ok_or_else(|| ProjectsError::dependency("template_version_converge")),
    }
}

/// The version pricing `period_start` — latest effective_from <= it.
pub async fn version_at(
    tx: &DatabaseTransaction,
    template_id: &Uuid,
    period_start: &AccountingDate,
) -> Result<Option<RecurTemplateVersion>, ProjectsError> {
    tx.query_one(stmt(
        &format!(
            "SELECT {TEMPLATE_VERSION_COLS} FROM proj_recur_template_versions \
                  WHERE template_id = $1::uuid AND effective_from <= $2::date \
                  ORDER BY effective_from DESC, version_no DESC LIMIT 1"
        ),
        vec![
            template_id.to_string().into(),
            period_start.to_db_string().into(),
        ],
    ))
    .await?
    .map(|r| template_version_decode(&r))
    .transpose()
}

pub async fn next_template_version_no(
    tx: &DatabaseTransaction,
    template_id: &Uuid,
) -> Result<i32, ProjectsError> {
    let v = tx
        .query_one(stmt(
            "SELECT (COALESCE(MAX(version_no), 0) + 1)::text AS v \
             FROM proj_recur_template_versions WHERE template_id = $1::uuid",
            vec![template_id.to_string().into()],
        ))
        .await?
        .and_then(|r| r.try_get::<Option<String>>("", "v").ok().flatten())
        .ok_or_else(|| ProjectsError::dependency("version_seq"))?;
    v.parse()
        .map_err(|_| ProjectsError::dependency("version_seq_decode"))
}

const OCCURRENCE_COLS: &str = "occurrence_id::text, entity_id::text, template_id::text, \
     occurrence_key, period_start::text, period_end::text, occurrence_index::text, \
     template_version_no::text, state, draft_header_id::text, approval_id::text, \
     expected_amount::text, currency, job_id::text, failure_reason, \
     generated_command_id::text, generated_at, created_command_id::text, \
     created_at, updated_at, row_version::text";

fn occurrence_decode(r: &QueryResult) -> Result<RecurOccurrence, ProjectsError> {
    Ok(RecurOccurrence {
        occurrence_id: req_uuid(r, "occurrence_id")?,
        entity_id: req_uuid(r, "entity_id")?,
        template_id: req_uuid(r, "template_id")?,
        occurrence_key: req_str(r, "occurrence_key")?,
        period_start: req_date(r, "period_start")?,
        period_end: req_date(r, "period_end")?,
        occurrence_index: req_i32(r, "occurrence_index")?,
        template_version_no: opt_i32(r, "template_version_no")?,
        state: OccurrenceState::parse(&req_str(r, "state")?)
            .ok_or_else(|| ProjectsError::dependency("state_decode"))?,
        draft_header_id: opt_uuid(r, "draft_header_id")?,
        approval_id: opt_uuid(r, "approval_id")?,
        expected_amount: opt_dec(r, "expected_amount")?,
        currency: opt_str(r, "currency")?,
        job_id: opt_uuid(r, "job_id")?,
        failure_reason: opt_str(r, "failure_reason")?,
        generated_command_id: opt_uuid(r, "generated_command_id")?,
        generated_at: ts(r, "generated_at"),
        created_command_id: req_uuid(r, "created_command_id")?,
        created_at: ts(r, "created_at"),
        updated_at: ts(r, "updated_at"),
        row_version: req_i64(r, "row_version")?,
    })
}

/// Materialize an occurrence row (PENDING) — ON CONFLICT returns the
/// existing row for the stable key so scans and job retries converge.
pub async fn insert_occurrence(
    tx: &DatabaseTransaction,
    o: &RecurOccurrence,
) -> Result<(RecurOccurrence, bool), ProjectsError> {
    let row = tx
        .query_one(stmt(
            &format!(
                "INSERT INTO proj_recur_occurrences (occurrence_id, entity_id, template_id, \
                 occurrence_key, period_start, period_end, occurrence_index, state, \
                 job_id, created_command_id) \
                 VALUES ($1::uuid,$2::uuid,$3::uuid,$4,$5::date,$6::date,$7::integer,$8,$9::uuid,$10::uuid) \
                 ON CONFLICT (entity_id, template_id, occurrence_key) DO NOTHING \
                 RETURNING {OCCURRENCE_COLS}"
            ),
            vec![
                o.occurrence_id.to_string().into(),
                o.entity_id.to_string().into(),
                o.template_id.to_string().into(),
                o.occurrence_key.clone().into(),
                o.period_start.to_db_string().into(),
                o.period_end.to_db_string().into(),
                o.occurrence_index.into(),
                o.state.as_str().into(),
                opt_v(&o.job_id),
                o.created_command_id.to_string().into(),
            ],
        ))
        .await?;
    match row {
        Some(r) => Ok((occurrence_decode(&r)?, true)),
        None => Ok((
            get_occurrence_by_key(tx, &o.entity_id, &o.template_id, &o.occurrence_key)
                .await?
                .ok_or_else(|| ProjectsError::dependency("occurrence_converge"))?,
            false,
        )),
    }
}

pub async fn get_occurrence(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    occurrence_id: &Uuid,
) -> Result<Option<RecurOccurrence>, ProjectsError> {
    tx.query_one(stmt(
        &format!(
            "SELECT {OCCURRENCE_COLS} FROM proj_recur_occurrences \
                  WHERE entity_id = $1::uuid AND occurrence_id = $2::uuid"
        ),
        vec![
            entity_id.to_string().into(),
            occurrence_id.to_string().into(),
        ],
    ))
    .await?
    .map(|r| occurrence_decode(&r))
    .transpose()
}

pub async fn get_occurrence_by_key(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    template_id: &Uuid,
    occurrence_key: &str,
) -> Result<Option<RecurOccurrence>, ProjectsError> {
    tx.query_one(stmt(
        &format!(
            "SELECT {OCCURRENCE_COLS} FROM proj_recur_occurrences \
                  WHERE entity_id = $1::uuid AND template_id = $2::uuid \
                  AND occurrence_key = $3"
        ),
        vec![
            entity_id.to_string().into(),
            template_id.to_string().into(),
            occurrence_key.into(),
        ],
    ))
    .await?
    .map(|r| occurrence_decode(&r))
    .transpose()
}

/// Serialize on the occurrence row for generation.
pub async fn get_occurrence_for_update(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    occurrence_id: &Uuid,
) -> Result<Option<RecurOccurrence>, ProjectsError> {
    tx.query_one(stmt(
        &format!(
            "SELECT {OCCURRENCE_COLS} FROM proj_recur_occurrences \
                  WHERE entity_id = $1::uuid AND occurrence_id = $2::uuid FOR UPDATE"
        ),
        vec![
            entity_id.to_string().into(),
            occurrence_id.to_string().into(),
        ],
    ))
    .await?
    .map(|r| occurrence_decode(&r))
    .transpose()
}

/// Occurrences due for generation on a template (PENDING or FAILED with
/// period_start <= `as_of`).
pub async fn due_occurrences(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    template_id: &Uuid,
    as_of: &AccountingDate,
) -> Result<Vec<RecurOccurrence>, ProjectsError> {
    let rows = tx
        .query_all(stmt(
            &format!(
                "SELECT {OCCURRENCE_COLS} FROM proj_recur_occurrences \
                      WHERE entity_id = $1::uuid AND template_id = $2::uuid \
                      AND state IN ('PENDING','FAILED') \
                      AND period_start <= $3::date \
                      ORDER BY period_start, occurrence_key"
            ),
            vec![
                entity_id.to_string().into(),
                template_id.to_string().into(),
                as_of.to_db_string().into(),
            ],
        ))
        .await?;
    rows.iter().map(occurrence_decode).collect()
}

/// Missed/ungenerated rows — the visibility surface.
pub async fn pending_occurrences(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    template_id: &Uuid,
) -> Result<Vec<RecurOccurrence>, ProjectsError> {
    let rows = tx
        .query_all(stmt(
            &format!(
                "SELECT {OCCURRENCE_COLS} FROM proj_recur_occurrences \
                      WHERE entity_id = $1::uuid AND template_id = $2::uuid \
                      AND state IN ('PENDING','FAILED','SKIPPED') \
                      ORDER BY period_start, occurrence_key"
            ),
            vec![entity_id.to_string().into(), template_id.to_string().into()],
        ))
        .await?;
    rows.iter().map(occurrence_decode).collect()
}

/// Future (not yet generated) occurrences of a template — the forecast
/// input for the P&L projection.
pub async fn future_occurrences(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    template_id: &Uuid,
    after: &AccountingDate,
) -> Result<Vec<RecurOccurrence>, ProjectsError> {
    let rows = tx
        .query_all(stmt(
            &format!(
                "SELECT {OCCURRENCE_COLS} FROM proj_recur_occurrences \
                      WHERE entity_id = $1::uuid AND template_id = $2::uuid \
                      AND state = 'PENDING' AND period_start > $3::date \
                      ORDER BY period_start"
            ),
            vec![
                entity_id.to_string().into(),
                template_id.to_string().into(),
                after.to_db_string().into(),
            ],
        ))
        .await?;
    rows.iter().map(occurrence_decode).collect()
}

/// Occurrences with generated drafts joined to their issue status.
pub async fn generated_occurrences(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    project_id: &Uuid,
) -> Result<Vec<RecurOccurrence>, ProjectsError> {
    let rows = tx
        .query_all(stmt(
            &format!(
                "SELECT {OCCURRENCE_COLS} FROM proj_recur_occurrences o \
                      JOIN proj_recur_templates t \
                        ON t.template_id = o.template_id \
                      WHERE o.entity_id = $1::uuid AND t.project_id = $2::uuid \
                      AND o.state = 'GENERATED' \
                      ORDER BY o.period_start"
            ),
            vec![entity_id.to_string().into(), project_id.to_string().into()],
        ))
        .await?;
    rows.iter().map(occurrence_decode).collect()
}

/// The materialized occurrence count for a template
/// (`MAX(occurrence_index) + 1`) — used by the scan's term boundary.
pub async fn materialized_count(
    tx: &DatabaseTransaction,
    template_id: &Uuid,
) -> Result<i32, ProjectsError> {
    let v = tx
        .query_one(stmt(
            "SELECT COALESCE(MAX(occurrence_index) + 1, 0)::text AS v \
             FROM proj_recur_occurrences WHERE template_id = $1::uuid",
            vec![template_id.to_string().into()],
        ))
        .await?
        .and_then(|r| r.try_get::<Option<String>>("", "v").ok().flatten())
        .ok_or_else(|| ProjectsError::dependency("materialized_count"))?;
    v.parse()
        .map_err(|_| ProjectsError::dependency("materialized_count_decode"))
}

/// Templates anchored on a project.
pub async fn project_templates(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    project_id: &Uuid,
) -> Result<Vec<RecurTemplate>, ProjectsError> {
    let rows = tx
        .query_all(stmt(
            &format!(
                "SELECT {TEMPLATE_COLS} FROM proj_recur_templates \
                      WHERE entity_id = $1::uuid AND project_id = $2::uuid"
            ),
            vec![entity_id.to_string().into(), project_id.to_string().into()],
        ))
        .await?;
    rows.iter().map(template_decode).collect()
}

/// Mark generation complete — the write-once GENERATED stamp.
pub async fn mark_occurrence_generated(
    tx: &DatabaseTransaction,
    occurrence: &RecurOccurrence,
    expected_version: i64,
) -> Result<RecurOccurrence, ProjectsError> {
    let row = tx
        .query_one(stmt(
            &format!(
                "UPDATE proj_recur_occurrences SET state = 'GENERATED', \
                 draft_header_id = $3::uuid, approval_id = $4::uuid, \
                 template_version_no = $5::integer, expected_amount = $6::numeric, \
                 currency = $7, generated_command_id = $8::uuid, \
                 generated_at = NOW(), failure_reason = NULL, \
                 row_version = row_version + 1 \
                 WHERE occurrence_id = $1::uuid AND row_version = $2::bigint \
                 RETURNING {OCCURRENCE_COLS}"
            ),
            vec![
                occurrence.occurrence_id.to_string().into(),
                expected_version.into(),
                opt_v(&occurrence.draft_header_id),
                opt_v(&occurrence.approval_id),
                opt_i(&occurrence.template_version_no),
                opt_dec_v(&occurrence.expected_amount),
                opt_s(&occurrence.currency),
                opt_v(&occurrence.generated_command_id),
            ],
        ))
        .await?;
    match row {
        Some(r) => occurrence_decode(&r),
        None => Err(ProjectsError::version_conflict(
            "occurrence",
            occurrence.occurrence_id,
        )),
    }
}

/// Record a generation failure / repair reset.
pub async fn update_occurrence_state(
    tx: &DatabaseTransaction,
    occurrence: &RecurOccurrence,
    state: OccurrenceState,
    failure_reason: Option<String>,
    expected_version: i64,
) -> Result<RecurOccurrence, ProjectsError> {
    let row = tx
        .query_one(stmt(
            &format!(
                "UPDATE proj_recur_occurrences SET state = $3, failure_reason = $4, \
                 row_version = row_version + 1 \
                 WHERE occurrence_id = $1::uuid AND row_version = $2::bigint \
                 RETURNING {OCCURRENCE_COLS}"
            ),
            vec![
                occurrence.occurrence_id.to_string().into(),
                expected_version.into(),
                state.as_str().into(),
                failure_reason.into(),
            ],
        ))
        .await?;
    match row {
        Some(r) => occurrence_decode(&r),
        None => Err(ProjectsError::version_conflict(
            "occurrence",
            occurrence.occurrence_id,
        )),
    }
}

/// Attach the generation job id to the PENDING row.
pub async fn attach_occurrence_job(
    tx: &DatabaseTransaction,
    occurrence_id: &Uuid,
    job_id: &Uuid,
    expected_version: i64,
) -> Result<(), ProjectsError> {
    tx.execute(stmt(
        "UPDATE proj_recur_occurrences SET job_id = $3::uuid, \
         row_version = row_version + 1 \
         WHERE occurrence_id = $1::uuid AND row_version = $2::bigint",
        vec![
            occurrence_id.to_string().into(),
            expected_version.into(),
            job_id.to_string().into(),
        ],
    ))
    .await?;
    Ok(())
}

pub async fn insert_usage(
    tx: &DatabaseTransaction,
    u: &RecurUsage,
) -> Result<(RecurUsage, bool), ProjectsError> {
    let row = tx
        .query_one(stmt(
            "INSERT INTO proj_recur_usage (usage_id, entity_id, template_id, period_key, \
             usage_key, quantity, uom_code, memo, created_command_id) \
             VALUES ($1::uuid,$2::uuid,$3::uuid,$4,$5,$6::numeric,$7,$8,$9::uuid) \
             ON CONFLICT (entity_id, template_id, period_key, usage_key) DO NOTHING \
             RETURNING usage_id::text",
            vec![
                u.usage_id.to_string().into(),
                u.entity_id.to_string().into(),
                u.template_id.to_string().into(),
                u.period_key.clone().into(),
                u.usage_key.clone().into(),
                u.quantity.to_string().into(),
                opt_s(&u.uom_code),
                opt_s(&u.memo),
                u.created_command_id.to_string().into(),
            ],
        ))
        .await?;
    Ok((u.clone(), row.is_some()))
}

/// Aggregate metered usage for a period.
pub async fn usage_total(
    tx: &DatabaseTransaction,
    template_id: &Uuid,
    period_key: &str,
) -> Result<Decimal, ProjectsError> {
    let v = tx
        .query_one(stmt(
            "SELECT COALESCE(SUM(quantity), 0)::text AS v FROM proj_recur_usage \
             WHERE template_id = $1::uuid AND period_key = $2",
            vec![template_id.to_string().into(), period_key.into()],
        ))
        .await?
        .and_then(|r| r.try_get::<Option<String>>("", "v").ok().flatten())
        .ok_or_else(|| ProjectsError::dependency("usage_total"))?;
    v.parse()
        .map_err(|_| ProjectsError::dependency("usage_total_decode"))
}

// ===========================================================================
// proj_wip_policies + proj_wip_evaluations
// ===========================================================================

const WIP_POLICY_COLS: &str = "policy_id::text, entity_id::text, code, name, \
     version_no::text, method, lifecycle, created_command_id::text, created_at, \
     row_version::text";

fn wip_policy_decode(r: &QueryResult) -> Result<WipPolicy, ProjectsError> {
    Ok(WipPolicy {
        policy_id: req_uuid(r, "policy_id")?,
        entity_id: req_uuid(r, "entity_id")?,
        code: req_str(r, "code")?,
        name: req_str(r, "name")?,
        version_no: req_i32(r, "version_no")?,
        method: WipMethod::parse(&req_str(r, "method")?)
            .ok_or_else(|| ProjectsError::dependency("method_decode"))?,
        lifecycle: PolicyLifecycle::parse(&req_str(r, "lifecycle")?)
            .ok_or_else(|| ProjectsError::dependency("lifecycle_decode"))?,
        created_command_id: req_uuid(r, "created_command_id")?,
        created_at: ts(r, "created_at"),
        row_version: req_i64(r, "row_version")?,
    })
}

pub async fn insert_wip_policy(
    tx: &DatabaseTransaction,
    p: &WipPolicy,
) -> Result<WipPolicy, ProjectsError> {
    let row = tx
        .query_one(stmt(
            &format!(
                "INSERT INTO proj_wip_policies (policy_id, entity_id, code, name, \
                 version_no, method, lifecycle, created_command_id) \
                 VALUES ($1::uuid,$2::uuid,$3,$4,$5::integer,$6,$7,$8::uuid) \
                 ON CONFLICT (entity_id, code, version_no) DO NOTHING \
                 RETURNING {WIP_POLICY_COLS}"
            ),
            vec![
                p.policy_id.to_string().into(),
                p.entity_id.to_string().into(),
                p.code.clone().into(),
                p.name.clone().into(),
                p.version_no.into(),
                p.method.as_str().into(),
                p.lifecycle.as_str().into(),
                p.created_command_id.to_string().into(),
            ],
        ))
        .await?;
    match row {
        Some(r) => wip_policy_decode(&r),
        None => get_wip_policy(tx, &p.entity_id, &p.policy_id)
            .await?
            .ok_or_else(|| ProjectsError::dependency("wip_policy_converge")),
    }
}

pub async fn get_wip_policy(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    policy_id: &Uuid,
) -> Result<Option<WipPolicy>, ProjectsError> {
    tx.query_one(stmt(
        &format!(
            "SELECT {WIP_POLICY_COLS} FROM proj_wip_policies \
                  WHERE entity_id = $1::uuid AND policy_id = $2::uuid"
        ),
        vec![entity_id.to_string().into(), policy_id.to_string().into()],
    ))
    .await?
    .map(|r| wip_policy_decode(&r))
    .transpose()
}

const WIP_EVAL_COLS: &str = "evaluation_id::text, entity_id::text, policy_id::text, \
     policy_version_no::text, project_id::text, kind, as_of::text, currency, \
     cost_total::text, billed_total::text, wip_amount::text, \
     recognizes_evaluation_id::text, approval_id::text, created_command_id::text, \
     created_at";

fn wip_eval_decode(r: &QueryResult) -> Result<WipEvaluation, ProjectsError> {
    Ok(WipEvaluation {
        evaluation_id: req_uuid(r, "evaluation_id")?,
        entity_id: req_uuid(r, "entity_id")?,
        policy_id: req_uuid(r, "policy_id")?,
        policy_version_no: req_i32(r, "policy_version_no")?,
        project_id: req_uuid(r, "project_id")?,
        kind: WipEvaluationKind::parse(&req_str(r, "kind")?)
            .ok_or_else(|| ProjectsError::dependency("kind_decode"))?,
        as_of: req_date(r, "as_of")?,
        currency: req_str(r, "currency")?,
        cost_total: dec(r, "cost_total")?,
        billed_total: dec(r, "billed_total")?,
        wip_amount: dec(r, "wip_amount")?,
        recognizes_evaluation_id: opt_uuid(r, "recognizes_evaluation_id")?,
        approval_id: opt_uuid(r, "approval_id")?,
        created_command_id: req_uuid(r, "created_command_id")?,
        created_at: ts(r, "created_at"),
    })
}

pub async fn insert_wip_evaluation(
    tx: &DatabaseTransaction,
    e: &WipEvaluation,
) -> Result<(WipEvaluation, bool), ProjectsError> {
    let row = tx
        .query_one(stmt(
            &format!(
                "INSERT INTO proj_wip_evaluations (evaluation_id, entity_id, policy_id, \
                 policy_version_no, project_id, kind, as_of, currency, cost_total, \
                 billed_total, wip_amount, recognizes_evaluation_id, approval_id, \
                 created_command_id) \
                 VALUES ($1::uuid,$2::uuid,$3::uuid,$4::integer,$5::uuid,$6,$7::date,$8,\
                 $9::numeric,$10::numeric,$11::numeric,$12::uuid,$13::uuid,$14::uuid) \
                 ON CONFLICT (entity_id, project_id, kind, as_of) DO NOTHING \
                 RETURNING {WIP_EVAL_COLS}"
            ),
            vec![
                e.evaluation_id.to_string().into(),
                e.entity_id.to_string().into(),
                e.policy_id.to_string().into(),
                e.policy_version_no.into(),
                e.project_id.to_string().into(),
                e.kind.as_str().into(),
                e.as_of.to_db_string().into(),
                e.currency.clone().into(),
                e.cost_total.to_string().into(),
                e.billed_total.to_string().into(),
                e.wip_amount.to_string().into(),
                opt_v(&e.recognizes_evaluation_id),
                opt_v(&e.approval_id),
                e.created_command_id.to_string().into(),
            ],
        ))
        .await?;
    match row {
        Some(r) => Ok((wip_eval_decode(&r)?, true)),
        None => Ok((
            get_wip_evaluation_at(tx, &e.entity_id, &e.project_id, e.kind, &e.as_of)
                .await?
                .ok_or_else(|| ProjectsError::dependency("wip_eval_converge"))?,
            false,
        )),
    }
}

pub async fn get_wip_evaluation(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    evaluation_id: &Uuid,
) -> Result<Option<WipEvaluation>, ProjectsError> {
    tx.query_one(stmt(
        &format!(
            "SELECT {WIP_EVAL_COLS} FROM proj_wip_evaluations \
                  WHERE entity_id = $1::uuid AND evaluation_id = $2::uuid"
        ),
        vec![
            entity_id.to_string().into(),
            evaluation_id.to_string().into(),
        ],
    ))
    .await?
    .map(|r| wip_eval_decode(&r))
    .transpose()
}

pub async fn get_wip_evaluation_at(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    project_id: &Uuid,
    kind: WipEvaluationKind,
    as_of: &AccountingDate,
) -> Result<Option<WipEvaluation>, ProjectsError> {
    tx.query_one(stmt(
        &format!(
            "SELECT {WIP_EVAL_COLS} FROM proj_wip_evaluations \
                  WHERE entity_id = $1::uuid AND project_id = $2::uuid \
                  AND kind = $3 AND as_of = $4::date"
        ),
        vec![
            entity_id.to_string().into(),
            project_id.to_string().into(),
            kind.as_str().into(),
            as_of.to_db_string().into(),
        ],
    ))
    .await?
    .map(|r| wip_eval_decode(&r))
    .transpose()
}

// ===========================================================================
// proj_allocation_drivers + runs
// ===========================================================================

const DRIVER_COLS: &str = "driver_id::text, entity_id::text, code, name, kind, spec::text, \
     lifecycle, created_command_id::text, created_at, row_version::text";

fn driver_decode(r: &QueryResult) -> Result<AllocationDriver, ProjectsError> {
    Ok(AllocationDriver {
        driver_id: req_uuid(r, "driver_id")?,
        entity_id: req_uuid(r, "entity_id")?,
        code: req_str(r, "code")?,
        name: req_str(r, "name")?,
        kind: AllocationDriverKind::parse(&req_str(r, "kind")?)
            .ok_or_else(|| ProjectsError::dependency("kind_decode"))?,
        spec: opt_json(r, "spec")?.unwrap_or(serde_json::Value::Null),
        lifecycle: DriverLifecycle::parse(&req_str(r, "lifecycle")?)
            .ok_or_else(|| ProjectsError::dependency("lifecycle_decode"))?,
        created_command_id: req_uuid(r, "created_command_id")?,
        created_at: ts(r, "created_at"),
        row_version: req_i64(r, "row_version")?,
    })
}

pub async fn insert_driver(
    tx: &DatabaseTransaction,
    d: &AllocationDriver,
) -> Result<AllocationDriver, ProjectsError> {
    let row = tx
        .query_one(stmt(
            &format!(
                "INSERT INTO proj_allocation_drivers (driver_id, entity_id, code, name, \
                 kind, spec, lifecycle, created_command_id) \
                 VALUES ($1::uuid,$2::uuid,$3,$4,$5,$6::jsonb,$7,$8::uuid) \
                 ON CONFLICT (entity_id, code) DO NOTHING \
                 RETURNING {DRIVER_COLS}"
            ),
            vec![
                d.driver_id.to_string().into(),
                d.entity_id.to_string().into(),
                d.code.clone().into(),
                d.name.clone().into(),
                d.kind.as_str().into(),
                d.spec.to_string().into(),
                d.lifecycle.as_str().into(),
                d.created_command_id.to_string().into(),
            ],
        ))
        .await?;
    match row {
        Some(r) => driver_decode(&r),
        None => tx
            .query_one(stmt(
                &format!(
                    "SELECT {DRIVER_COLS} FROM proj_allocation_drivers \
                          WHERE entity_id = $1::uuid AND code = $2"
                ),
                vec![d.entity_id.to_string().into(), d.code.clone().into()],
            ))
            .await?
            .map(|r| driver_decode(&r))
            .transpose()?
            .ok_or_else(|| ProjectsError::dependency("driver_converge")),
    }
}

pub async fn get_driver(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    driver_id: &Uuid,
) -> Result<Option<AllocationDriver>, ProjectsError> {
    tx.query_one(stmt(
        &format!(
            "SELECT {DRIVER_COLS} FROM proj_allocation_drivers \
                  WHERE entity_id = $1::uuid AND driver_id = $2::uuid"
        ),
        vec![entity_id.to_string().into(), driver_id.to_string().into()],
    ))
    .await?
    .map(|r| driver_decode(&r))
    .transpose()
}

const ALLOCATION_COLS: &str = "allocation_id::text, entity_id::text, driver_id::text, \
     driver_version::text, pool_amount::text, currency, source_ref, as_of::text, \
     created_command_id::text, created_at";

fn allocation_decode(r: &QueryResult) -> Result<Allocation, ProjectsError> {
    Ok(Allocation {
        allocation_id: req_uuid(r, "allocation_id")?,
        entity_id: req_uuid(r, "entity_id")?,
        driver_id: req_uuid(r, "driver_id")?,
        driver_version: req_i64(r, "driver_version")?,
        pool_amount: dec(r, "pool_amount")?,
        currency: req_str(r, "currency")?,
        source_ref: req_str(r, "source_ref")?,
        as_of: req_date(r, "as_of")?,
        created_command_id: req_uuid(r, "created_command_id")?,
        created_at: ts(r, "created_at"),
    })
}

pub async fn insert_allocation(
    tx: &DatabaseTransaction,
    a: &Allocation,
) -> Result<(Allocation, bool), ProjectsError> {
    let row = tx
        .query_one(stmt(
            &format!(
                "INSERT INTO proj_allocations (allocation_id, entity_id, driver_id, \
                 driver_version, pool_amount, currency, source_ref, as_of, \
                 created_command_id) \
                 VALUES ($1::uuid,$2::uuid,$3::uuid,$4::bigint,$5::numeric,$6,$7,$8::date,$9::uuid) \
                 ON CONFLICT (entity_id, driver_id, source_ref) DO NOTHING \
                 RETURNING {ALLOCATION_COLS}"
            ),
            vec![
                a.allocation_id.to_string().into(),
                a.entity_id.to_string().into(),
                a.driver_id.to_string().into(),
                a.driver_version.into(),
                a.pool_amount.to_string().into(),
                a.currency.clone().into(),
                a.source_ref.clone().into(),
                a.as_of.to_db_string().into(),
                a.created_command_id.to_string().into(),
            ],
        ))
        .await?;
    match row {
        Some(r) => Ok((allocation_decode(&r)?, true)),
        None => Ok((
            get_allocation(tx, &a.entity_id, &a.allocation_id)
                .await?
                .ok_or_else(|| ProjectsError::dependency("allocation_converge"))?,
            false,
        )),
    }
}

pub async fn get_allocation(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    allocation_id: &Uuid,
) -> Result<Option<Allocation>, ProjectsError> {
    tx.query_one(stmt(
        &format!(
            "SELECT {ALLOCATION_COLS} FROM proj_allocations \
                  WHERE entity_id = $1::uuid AND allocation_id = $2::uuid"
        ),
        vec![
            entity_id.to_string().into(),
            allocation_id.to_string().into(),
        ],
    ))
    .await?
    .map(|r| allocation_decode(&r))
    .transpose()
}

pub async fn insert_allocation_line(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    l: &AllocationLine,
) -> Result<(), ProjectsError> {
    tx.execute(stmt(
        "INSERT INTO proj_allocation_lines (allocation_line_id, entity_id, allocation_id, \
         seq, project_id, cost_center_id, weight, amount) \
         VALUES ($1::uuid,$2::uuid,$3::uuid,$4::integer,$5::uuid,$6::uuid,$7::numeric,$8::numeric) \
         ON CONFLICT (allocation_id, seq) DO NOTHING",
        vec![
            l.allocation_line_id.to_string().into(),
            entity_id.to_string().into(),
            l.allocation_id.to_string().into(),
            l.seq.into(),
            opt_v(&l.project_id),
            opt_v(&l.cost_center_id),
            l.weight.to_string().into(),
            l.amount.to_string().into(),
        ],
    ))
    .await?;
    Ok(())
}

pub async fn allocation_lines(
    tx: &DatabaseTransaction,
    allocation_id: &Uuid,
) -> Result<Vec<AllocationLine>, ProjectsError> {
    let rows = tx
        .query_all(stmt(
            "SELECT allocation_line_id::text, allocation_id::text, seq::text, \
             project_id::text, cost_center_id::text, weight::text, amount::text \
             FROM proj_allocation_lines WHERE allocation_id = $1::uuid ORDER BY seq",
            vec![allocation_id.to_string().into()],
        ))
        .await?;
    rows.iter()
        .map(|r| {
            Ok(AllocationLine {
                allocation_line_id: req_uuid(r, "allocation_line_id")?,
                allocation_id: req_uuid(r, "allocation_id")?,
                seq: req_i32(r, "seq")?,
                project_id: opt_uuid(r, "project_id")?,
                cost_center_id: opt_uuid(r, "cost_center_id")?,
                weight: dec(r, "weight")?,
                amount: dec(r, "amount")?,
            })
        })
        .collect()
}

// ===========================================================================
// Aggregation reads for the P&L projection / WIP (set-level, privacy-safe)
// ===========================================================================

/// Σ approved cost entries for a project (optionally as-of).
pub async fn approved_cost_total(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    project_id: &Uuid,
    as_of: Option<&AccountingDate>,
) -> Result<Decimal, ProjectsError> {
    let v = tx
        .query_one(stmt(
            "SELECT COALESCE(SUM(amount), 0)::text AS v FROM proj_cost_entries \
             WHERE entity_id = $1::uuid AND project_id = $2::uuid \
             AND lifecycle = 'APPROVED' \
             AND ($3::date IS NULL OR entry_date <= $3::date)",
            vec![
                entity_id.to_string().into(),
                project_id.to_string().into(),
                opt_d(&as_of.copied()),
            ],
        ))
        .await?
        .and_then(|r| r.try_get::<Option<String>>("", "v").ok().flatten())
        .ok_or_else(|| ProjectsError::dependency("cost_total"))?;
    v.parse()
        .map_err(|_| ProjectsError::dependency("cost_total_decode"))
}

/// Σ billed (downstream-linked) cost entries.
pub async fn billed_cost_total(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    project_id: &Uuid,
    as_of: Option<&AccountingDate>,
) -> Result<Decimal, ProjectsError> {
    let v = tx
        .query_one(stmt(
            "SELECT COALESCE(SUM(amount), 0)::text AS v FROM proj_cost_entries \
             WHERE entity_id = $1::uuid AND project_id = $2::uuid \
             AND billed_state = 'BILLED' \
             AND ($3::date IS NULL OR entry_date <= $3::date)",
            vec![
                entity_id.to_string().into(),
                project_id.to_string().into(),
                opt_d(&as_of.copied()),
            ],
        ))
        .await?
        .and_then(|r| r.try_get::<Option<String>>("", "v").ok().flatten())
        .ok_or_else(|| ProjectsError::dependency("billed_cost"))?;
    v.parse()
        .map_err(|_| ProjectsError::dependency("billed_cost_decode"))
}

/// Σ priced billable time value for a project.
pub async fn priced_time_value(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    project_id: &Uuid,
    billable_only: bool,
    as_of: Option<&AccountingDate>,
) -> Result<Decimal, ProjectsError> {
    let v = tx
        .query_one(stmt(
            "SELECT COALESCE(SUM(priced_amount), 0)::text AS v FROM proj_time_entries \
             WHERE entity_id = $1::uuid AND project_id = $2::uuid \
             AND lifecycle = 'PRICED' \
             AND (NOT $3::boolean OR classification = 'BILLABLE') \
             AND ($4::date IS NULL OR work_date <= $4::date)",
            vec![
                entity_id.to_string().into(),
                project_id.to_string().into(),
                billable_only.into(),
                opt_d(&as_of.copied()),
            ],
        ))
        .await?
        .and_then(|r| r.try_get::<Option<String>>("", "v").ok().flatten())
        .ok_or_else(|| ProjectsError::dependency("priced_time"))?;
    v.parse()
        .map_err(|_| ProjectsError::dependency("priced_time_decode"))
}

/// Σ billed time value.
pub async fn billed_time_value(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    project_id: &Uuid,
    as_of: Option<&AccountingDate>,
) -> Result<Decimal, ProjectsError> {
    let v = tx
        .query_one(stmt(
            "SELECT COALESCE(SUM(priced_amount), 0)::text AS v FROM proj_time_entries \
             WHERE entity_id = $1::uuid AND project_id = $2::uuid \
             AND billed_state = 'BILLED' \
             AND ($3::date IS NULL OR work_date <= $3::date)",
            vec![
                entity_id.to_string().into(),
                project_id.to_string().into(),
                opt_d(&as_of.copied()),
            ],
        ))
        .await?
        .and_then(|r| r.try_get::<Option<String>>("", "v").ok().flatten())
        .ok_or_else(|| ProjectsError::dependency("billed_time"))?;
    v.parse()
        .map_err(|_| ProjectsError::dependency("billed_time_decode"))
}

/// Σ outstanding committed amounts across open commitments.
pub async fn open_commitment_total(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    project_id: &Uuid,
) -> Result<Decimal, ProjectsError> {
    let v = tx
        .query_one(stmt(
            "SELECT COALESCE(SUM(committed_amount - consumed_amount), 0)::text AS v \
             FROM proj_commitments \
             WHERE entity_id = $1::uuid AND project_id = $2::uuid \
             AND lifecycle IN ('COMMITTED','PARTIALLY_CONSUMED')",
            vec![entity_id.to_string().into(), project_id.to_string().into()],
        ))
        .await?
        .and_then(|r| r.try_get::<Option<String>>("", "v").ok().flatten())
        .ok_or_else(|| ProjectsError::dependency("open_commitments"))?;
    v.parse()
        .map_err(|_| ProjectsError::dependency("open_commitments_decode"))
}

/// Per-worker aggregation — the privacy-gated detail. Returns
/// (worker_id, hours, priced_value) rows.
pub async fn worker_time_totals(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    project_id: &Uuid,
) -> Result<Vec<(Uuid, String, Decimal, Decimal)>, ProjectsError> {
    let rows = tx
        .query_all(stmt(
            "SELECT worker_principal_id::text, worker_kind, \
             COALESCE(SUM(hours), 0)::text AS hours, \
             COALESCE(SUM(priced_amount), 0)::text AS value \
             FROM proj_time_entries \
             WHERE entity_id = $1::uuid AND project_id = $2::uuid \
             AND lifecycle <> 'CANCELLED' \
             GROUP BY worker_principal_id, worker_kind \
             ORDER BY worker_principal_id",
            vec![entity_id.to_string().into(), project_id.to_string().into()],
        ))
        .await?;
    rows.iter()
        .map(|r| {
            Ok((
                req_uuid(r, "worker_principal_id")?,
                req_str(r, "worker_kind")?,
                dec(r, "hours")?,
                dec(r, "value")?,
            ))
        })
        .collect()
}

/// The project budgets (for P&L stage breakdown).
pub async fn project_budgets(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    project_id: &Uuid,
) -> Result<Vec<ProjectBudget>, ProjectsError> {
    let rows = tx
        .query_all(stmt(
            &format!(
                "SELECT {BUDGET_COLS} FROM proj_budgets \
                      WHERE entity_id = $1::uuid AND project_id = $2::uuid \
                      ORDER BY name"
            ),
            vec![entity_id.to_string().into(), project_id.to_string().into()],
        ))
        .await?;
    rows.iter().map(budget_decode).collect()
}

/// Posted revenue for a project: `gross_total` of ISSUED document
/// headers generated from this lane's recurring occurrences (the only
/// ledger-bound revenue this lane can see).
pub async fn posted_revenue_total(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    project_id: &Uuid,
) -> Result<Decimal, ProjectsError> {
    let v = tx
        .query_one(stmt(
            "SELECT COALESCE(SUM(h.gross_total), 0)::text AS v \
             FROM proj_recur_occurrences o \
             JOIN proj_recur_templates t ON t.template_id = o.template_id \
             JOIN commercial_headers_v2 h ON h.header_id = o.draft_header_id \
             WHERE o.entity_id = $1::uuid AND t.project_id = $2::uuid \
             AND h.status = 'ISSUED'",
            vec![entity_id.to_string().into(), project_id.to_string().into()],
        ))
        .await?
        .and_then(|r| r.try_get::<Option<String>>("", "v").ok().flatten())
        .ok_or_else(|| ProjectsError::dependency("posted_revenue"))?;
    v.parse()
        .map_err(|_| ProjectsError::dependency("posted_revenue_decode"))
}

/// Priced-but-unbilled value — the monetization pipeline forecast:
/// PRICED time + APPROVED cost still `UNBILLED`.
pub async fn unbilled_priced_total(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    project_id: &Uuid,
) -> Result<Decimal, ProjectsError> {
    let v = tx
        .query_one(stmt(
            "SELECT ( \
               COALESCE((SELECT SUM(priced_amount) FROM proj_time_entries \
                WHERE entity_id = $1::uuid AND project_id = $2::uuid \
                AND lifecycle = 'PRICED' AND billed_state = 'UNBILLED'), 0) \
             + COALESCE((SELECT SUM(amount) FROM proj_cost_entries \
                WHERE entity_id = $1::uuid AND project_id = $2::uuid \
                AND lifecycle = 'APPROVED' AND billed_state = 'UNBILLED'), 0) \
             )::text AS v",
            vec![entity_id.to_string().into(), project_id.to_string().into()],
        ))
        .await?
        .and_then(|r| r.try_get::<Option<String>>("", "v").ok().flatten())
        .ok_or_else(|| ProjectsError::dependency("unbilled_priced"))?;
    v.parse()
        .map_err(|_| ProjectsError::dependency("unbilled_priced_decode"))
}

/// The latest EVALUATION row for a project (by `as_of`), if any.
pub async fn latest_wip_evaluation(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    project_id: &Uuid,
) -> Result<Option<WipEvaluation>, ProjectsError> {
    tx.query_one(stmt(
        &format!(
            "SELECT {WIP_EVAL_COLS} FROM proj_wip_evaluations \
                  WHERE entity_id = $1::uuid AND project_id = $2::uuid \
                  AND kind = 'EVALUATION' ORDER BY as_of DESC LIMIT 1"
        ),
        vec![entity_id.to_string().into(), project_id.to_string().into()],
    ))
    .await?
    .map(|r| wip_eval_decode(&r))
    .transpose()
}
