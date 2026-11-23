//! The §16.5 live-model evaluation harness — durable, cost-capped,
//! approved-data-only.
//!
//! Guarantees:
//!   * datasets accept only `SYNTHETIC_APPROVED` / `ANONYMIZED_APPROVED`
//!     provenance — the schema CHECK is the first refusal layer and
//!     `register_dataset` re-checks in code, so production data is
//!     unrepresentable in type *and* unreachable through the write path;
//!   * every run declares a mandatory positive envelope
//!     (`max_cost_micros`/`max_tokens`/`max_cases`); caps above the
//!     lane's `MAX_EVAL_*` constants refuse outright — uncapped spend is
//!     unexpressible;
//!   * the run itself is a durable `agent.eval.run` P08 job; the handler
//!     decrements the declared envelope as cases score and transitions
//!     `BUDGET_EXHAUSTED` instead of overrunning;
//!   * the substrate never calls a provider: [`ModelAdapter`] is
//!     injected at handler registration, so ordinary CI runs a scripted
//!     adapter and a real provider is opt-in behind the same cost caps;
//!   * a failed provider call still scores its case (failed) and charges
//!     the adapter's conservative estimate, so the token cap binds; three
//!     failures in a row end the run FAILED (`eval_provider_failing:*`);
//!   * a run is worked in slices bounded by the job's lease: each slice
//!     renews its own job's lease for the granted length on the database
//!     clock (so its place in a claim batch never costs it time), gives
//!     every case the same timeout from that length, stops before a case
//!     that no longer fits with the whole timeout, records a keyset cursor
//!     in `summary`, and enqueues the next slice under the run's row lock;
//!     three slices in a row that score nothing (a lease too short for any
//!     case) end the run FAILED (`eval_no_progress`);
//!   * a run never stays QUEUED or RUNNING on an error that will not go
//!     away: an adapter refusal ends it FAILED with the refusal as the
//!     reason, and the handler turns a permanent error or the last attempt's
//!     error into FAILED (see `handlers::EvalRunHandler`);
//!   * a cancel locks the row, so it waits for an in-flight slice, then
//!     cancels the current slice job with the row.
//!
//! Scoring is deterministic — `score_case` reads each case's typed
//! `spec` expectations (substring inclusion, forbidden claims,
//! unavailable-answer semantics). Provider quality is observed, never
//! trusted.

use std::future::Future;
use std::pin::Pin;
use std::time::{Duration, Instant};

use sea_orm::{ConnectionTrait, DatabaseTransaction};
use uuid::Uuid;

use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::jobs::queue::{self, NewJob};
use crate::finance::jobs::types::JobRow;

use super::error::EnterpriseError;
use super::rowutil::{
    opt_bool, opt_i32, opt_i64, opt_str, opt_uuid, req_json, req_str, req_uuid, stmt, ts,
};
use super::types::*;

// ---------------------------------------------------------------------------
// Row codecs
// ---------------------------------------------------------------------------

const DATASET_COLS: &str = "dataset_id::text AS dataset_id, \
     entity_id::text AS entity_id, name, provenance, fixture_hash, \
     approved_by_kind, approved_by_id, notes, row_version, \
     created_utc, created_by_kind, created_by_id";

const CASE_COLS: &str = "case_id::text AS case_id, \
     dataset_id::text AS dataset_id, entity_id::text AS entity_id, \
     case_key, kind, spec::text AS spec, row_version";

const RUN_COLS: &str = "run_id::text AS run_id, entity_id::text AS entity_id, \
     dataset_id::text AS dataset_id, profile_id, provider, model, \
     max_cost_micros, max_tokens, max_cases, state, cost_micros, tokens, \
     cases_scored, cases_passed, unsupported_claims, \
     summary::text AS summary, job_id::text AS job_id, row_version, \
     created_utc, created_by_kind, created_by_id, started_utc, finished_utc";

fn decode_dataset(row: &sea_orm::QueryResult) -> Result<EvalDatasetRow, EnterpriseError> {
    Ok(EvalDatasetRow {
        dataset_id: req_uuid(opt_str(row, "dataset_id")?, "dataset_id")?,
        entity_id: req_uuid(opt_str(row, "entity_id")?, "entity_id")?,
        name: req_str(row, "name")?,
        provenance: EvalProvenance::parse(&req_str(row, "provenance")?)
            .ok_or_else(|| EnterpriseError::dependency("provenance_decode"))?,
        fixture_hash: req_str(row, "fixture_hash")?,
        approved_by_kind: req_str(row, "approved_by_kind")?,
        approved_by_id: req_str(row, "approved_by_id")?,
        notes: opt_str(row, "notes")?.unwrap_or_default(),
        row_version: opt_i64(row, "row_version")?,
        created_utc: ts(row, "created_utc"),
        created_by_kind: req_str(row, "created_by_kind")?,
        created_by_id: req_str(row, "created_by_id")?,
    })
}

fn decode_case(row: &sea_orm::QueryResult) -> Result<EvalCaseRow, EnterpriseError> {
    Ok(EvalCaseRow {
        case_id: req_uuid(opt_str(row, "case_id")?, "case_id")?,
        dataset_id: req_uuid(opt_str(row, "dataset_id")?, "dataset_id")?,
        entity_id: req_uuid(opt_str(row, "entity_id")?, "entity_id")?,
        case_key: req_str(row, "case_key")?,
        kind: EvalCaseKind::parse(&req_str(row, "kind")?)
            .ok_or_else(|| EnterpriseError::dependency("case_kind_decode"))?,
        spec: req_json(opt_str(row, "spec")?, "spec")?,
        row_version: opt_i64(row, "row_version")?,
    })
}

fn decode_run(row: &sea_orm::QueryResult) -> Result<EvalRunRow, EnterpriseError> {
    Ok(EvalRunRow {
        run_id: req_uuid(opt_str(row, "run_id")?, "run_id")?,
        entity_id: req_uuid(opt_str(row, "entity_id")?, "entity_id")?,
        dataset_id: req_uuid(opt_str(row, "dataset_id")?, "dataset_id")?,
        profile_id: opt_str(row, "profile_id")?,
        provider: req_str(row, "provider")?,
        model: req_str(row, "model")?,
        max_cost_micros: opt_i64(row, "max_cost_micros")?,
        max_tokens: opt_i64(row, "max_tokens")?,
        max_cases: opt_i32(row, "max_cases")?,
        state: EvalRunState::parse(&req_str(row, "state")?)
            .ok_or_else(|| EnterpriseError::dependency("eval_state_decode"))?,
        cost_micros: opt_i64(row, "cost_micros")?,
        tokens: opt_i64(row, "tokens")?,
        cases_scored: opt_i32(row, "cases_scored")?,
        cases_passed: opt_i32(row, "cases_passed")?,
        unsupported_claims: opt_i32(row, "unsupported_claims")?,
        summary: req_json(opt_str(row, "summary")?, "summary")?,
        job_id: opt_uuid(opt_str(row, "job_id")?, "job_id")?,
        row_version: opt_i64(row, "row_version")?,
        created_utc: ts(row, "created_utc"),
        created_by_kind: req_str(row, "created_by_kind")?,
        created_by_id: req_str(row, "created_by_id")?,
        started_utc: ts(row, "started_utc"),
        finished_utc: ts(row, "finished_utc"),
    })
}

// ---------------------------------------------------------------------------
// Reads
// ---------------------------------------------------------------------------

pub async fn get_dataset(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    dataset_id: &Uuid,
) -> Result<Option<EvalDatasetRow>, EnterpriseError> {
    let row = tx
        .query_one(stmt(
            &format!(
                "SELECT {DATASET_COLS} FROM agent_eval_datasets \
                 WHERE dataset_id = $1::uuid AND entity_id = $2::uuid"
            ),
            vec![dataset_id.to_string().into(), entity_id.to_string().into()],
        ))
        .await
        .map_err(EnterpriseError::storage)?;
    row.as_ref().map(decode_dataset).transpose()
}

pub async fn get_run(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    run_id: &Uuid,
) -> Result<Option<EvalRunRow>, EnterpriseError> {
    let row = tx
        .query_one(stmt(
            &format!(
                "SELECT {RUN_COLS} FROM agent_eval_runs \
                 WHERE run_id = $1::uuid AND entity_id = $2::uuid"
            ),
            vec![run_id.to_string().into(), entity_id.to_string().into()],
        ))
        .await
        .map_err(EnterpriseError::storage)?;
    row.as_ref().map(decode_run).transpose()
}

/// A dataset's cases in `case_key` order, starting after `after_case_key`
/// when given (the keyset cursor an eval run resumes from).
pub async fn list_cases(
    tx: &DatabaseTransaction,
    dataset_id: &Uuid,
    after_case_key: Option<&str>,
    limit: i64,
) -> Result<Vec<EvalCaseRow>, EnterpriseError> {
    let rows = tx
        .query_all(stmt(
            &format!(
                "SELECT {CASE_COLS} FROM agent_eval_cases \
                 WHERE dataset_id = $1::uuid \
                   AND ($2::text IS NULL OR case_key > $2::text) \
                 ORDER BY case_key LIMIT $3"
            ),
            vec![
                dataset_id.to_string().into(),
                after_case_key.map(str::to_string).into(),
                limit.clamp(1, MAX_EVAL_CASES as i64).into(),
            ],
        ))
        .await
        .map_err(EnterpriseError::storage)?;
    rows.iter().map(decode_case).collect()
}

// ---------------------------------------------------------------------------
// register_dataset — dataset + cases in one tx
// ---------------------------------------------------------------------------

/// `agent.eval.dataset.register` (tx half). Provenance is checked in
/// code before the schema CHECK gets a chance — the error surface is
/// `FORBIDDEN eval_provenance_denied`, never a raw DB constraint.
pub async fn register_dataset(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    new: &NewEvalDataset,
) -> Result<(EvalDatasetRow, usize), EnterpriseError> {
    if !new.provenance.is_approved() {
        return Err(EnterpriseError::forbidden(format!(
            "eval_provenance_denied:{}",
            new.provenance.as_str()
        )));
    }
    if new.name.is_empty() || new.name.len() > MAX_NAME_LEN {
        return Err(EnterpriseError::forbidden("name_bounds"));
    }
    if new.fixture_hash.is_empty() || new.fixture_hash.len() > 128 {
        return Err(EnterpriseError::forbidden("fixture_hash_bounds"));
    }
    if new.cases.is_empty() {
        return Err(EnterpriseError::forbidden("cases_required"));
    }
    if new.cases.len() > MAX_EVAL_CASES as usize {
        return Err(EnterpriseError::forbidden("cases_exceed_cap"));
    }
    for c in &new.cases {
        if c.case_key.is_empty() || c.case_key.len() > 64 {
            return Err(EnterpriseError::forbidden("case_key_bounds"));
        }
        validate_case_spec(&c.spec)?;
    }

    // Dedupe on (entity_id, name) — same name+hash+provenance answers
    // the stored row; divergent payload is a conflict.
    let existing = tx
        .query_one(stmt(
            &format!(
                "SELECT {DATASET_COLS} FROM agent_eval_datasets \
                 WHERE entity_id = $1::uuid AND name = $2"
            ),
            vec![ctx.entity_id().to_string().into(), new.name.clone().into()],
        ))
        .await
        .map_err(EnterpriseError::storage)?;
    if let Some(row) = &existing {
        let row = decode_dataset(row)?;
        if row.provenance != new.provenance || row.fixture_hash != new.fixture_hash {
            return Err(EnterpriseError::idempotency_conflict(format!(
                "eval_dataset_name_conflict:{}",
                new.name
            )));
        }
        let case_count = list_cases(tx, &row.dataset_id, None, MAX_EVAL_CASES as i64)
            .await?
            .len();
        return Ok((row, case_count));
    }

    let dataset_id = Uuid::new_v4();
    let (kind, id) = (ctx.principal().kind_str(), ctx.principal().id());
    tx.execute(stmt(
        "INSERT INTO agent_eval_datasets \
         (dataset_id, entity_id, name, provenance, fixture_hash, \
          approved_by_kind, approved_by_id, notes, created_by_kind, created_by_id) \
         VALUES ($1::uuid, $2::uuid, $3, $4, $5, $6, $7, $8, $9, $10)",
        vec![
            dataset_id.to_string().into(),
            ctx.entity_id().to_string().into(),
            new.name.clone().into(),
            new.provenance.as_str().into(),
            new.fixture_hash.clone().into(),
            new.approved_by_kind.clone().into(),
            new.approved_by_id.clone().into(),
            new.notes.clone().unwrap_or_default().into(),
            kind.into(),
            id.to_string().into(),
        ],
    ))
    .await
    .map_err(EnterpriseError::storage)?;

    for c in &new.cases {
        tx.execute(stmt(
            "INSERT INTO agent_eval_cases \
             (case_id, dataset_id, entity_id, case_key, kind, spec) \
             VALUES ($1::uuid, $2::uuid, $3::uuid, $4, $5, $6::jsonb)",
            vec![
                Uuid::new_v4().to_string().into(),
                dataset_id.to_string().into(),
                ctx.entity_id().to_string().into(),
                c.case_key.clone().into(),
                c.kind.as_str().into(),
                c.spec.to_string().into(),
            ],
        ))
        .await
        .map_err(EnterpriseError::storage)?;
    }

    let row = get_dataset(tx, &ctx.entity_id(), &dataset_id)
        .await?
        .ok_or_else(|| EnterpriseError::dependency("dataset_vanished"))?;
    Ok((row, new.cases.len()))
}

/// The typed spec contract — `question` is required; expectations are
/// optional but must be arrays of strings when present.
fn validate_case_spec(spec: &serde_json::Value) -> Result<(), EnterpriseError> {
    let obj = spec
        .as_object()
        .ok_or_else(|| EnterpriseError::forbidden("spec_invalid:not_object"))?;
    if obj.get("question").and_then(|q| q.as_str()).is_none() {
        return Err(EnterpriseError::forbidden("spec_missing:question"));
    }
    for key in ["expect_substrings", "forbid_substrings"] {
        if let Some(v) = obj.get(key) {
            let ok = v
                .as_array()
                .map(|a| a.iter().all(|x| x.is_string()))
                .unwrap_or(false);
            if !ok {
                return Err(EnterpriseError::forbidden(format!("spec_invalid:{key}")));
            }
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// queue_run — insert QUEUED + emit the durable job
// ---------------------------------------------------------------------------

/// `agent.eval.run.queue` (tx half) — inserts the QUEUED run and emits
/// its `agent.eval.run` job in the same tx (the jobs table is the
/// canonical journal).
pub async fn queue_run(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    tenant_id: &Uuid,
    new: &NewEvalRun,
) -> Result<(EvalRunRow, Uuid), EnterpriseError> {
    // Mandatory positive caps — uncapped spend is unexpressible.
    if new.max_cost_micros <= 0 || new.max_tokens <= 0 || new.max_cases <= 0 {
        return Err(EnterpriseError::forbidden("eval_cap_required"));
    }
    if new.max_cost_micros > MAX_EVAL_COST_MICROS {
        return Err(EnterpriseError::forbidden(format!(
            "eval_cap_exceeded:cost:{}",
            new.max_cost_micros
        )));
    }
    if new.max_tokens > MAX_EVAL_TOKENS {
        return Err(EnterpriseError::forbidden(format!(
            "eval_cap_exceeded:tokens:{}",
            new.max_tokens
        )));
    }
    if new.max_cases > MAX_EVAL_CASES {
        return Err(EnterpriseError::forbidden(format!(
            "eval_cap_exceeded:cases:{}",
            new.max_cases
        )));
    }
    if new.provider.is_empty() || new.provider.len() > 64 {
        return Err(EnterpriseError::forbidden("provider_bounds"));
    }
    if new.model.is_empty() || new.model.len() > 128 {
        return Err(EnterpriseError::forbidden("model_bounds"));
    }
    if let Some(p) = &new.profile_id {
        if super::profiles::profile(p).is_none() {
            return Err(EnterpriseError::feature_unavailable(format!(
                "unknown_profile:{p}"
            )));
        }
    }
    let dataset = get_dataset(tx, &ctx.entity_id(), &new.dataset_id)
        .await?
        .ok_or_else(|| EnterpriseError::not_found("agent_eval_datasets", new.dataset_id))?;
    if !dataset.provenance.is_approved() {
        return Err(EnterpriseError::forbidden(format!(
            "eval_provenance_denied:{}",
            dataset.provenance.as_str()
        )));
    }
    reserve_daily_tokens(
        tx,
        tenant_id,
        new.max_tokens,
        eval_daily_token_ceiling(std::env::var(EVAL_TENANT_DAILY_TOKENS_ENV).ok().as_deref()),
    )
    .await?;

    let run_id = Uuid::new_v4();
    let (kind, id) = (ctx.principal().kind_str(), ctx.principal().id());
    tx.execute(stmt(
        "INSERT INTO agent_eval_runs \
         (run_id, entity_id, dataset_id, profile_id, provider, model, \
          max_cost_micros, max_tokens, max_cases, state, created_by_kind, \
          created_by_id) \
         VALUES ($1::uuid, $2::uuid, $3::uuid, $4, $5, $6, $7, $8, $9, \
          'QUEUED', $10, $11)",
        vec![
            run_id.to_string().into(),
            ctx.entity_id().to_string().into(),
            new.dataset_id.to_string().into(),
            new.profile_id.clone().into(),
            new.provider.clone().into(),
            new.model.clone().into(),
            new.max_cost_micros.into(),
            new.max_tokens.into(),
            new.max_cases.into(),
            kind.into(),
            id.to_string().into(),
        ],
    ))
    .await
    .map_err(EnterpriseError::storage)?;

    let enq = queue::enqueue(
        tx,
        tenant_id,
        &NewJob {
            handler: handler::EVAL_RUN.to_string(),
            handler_version: handler::VERSION_V1,
            dedupe_key: format!("agent-eval:{run_id}"),
            input: slice_job_input(&run_id, tenant_id),
            entity_id: ctx.entity_id(),
            book_id: ctx.book_id(),
            command_id: None,
            effect_id: None,
            due_at: None,
            max_attempts: 3,
            correlation_id: ctx.correlation_id().map(|s| s.to_string()),
            causation_id: ctx.causation_id().map(|s| s.to_string()),
        },
    )
    .await?;

    tx.execute(stmt(
        "UPDATE agent_eval_runs SET job_id = $1::uuid, \
         row_version = row_version + 1 WHERE run_id = $2::uuid AND row_version = 1",
        vec![enq.job_id.to_string().into(), run_id.to_string().into()],
    ))
    .await
    .map_err(EnterpriseError::storage)?;

    let row = get_run(tx, &ctx.entity_id(), &run_id)
        .await?
        .ok_or_else(|| EnterpriseError::dependency("eval_run_vanished"))?;
    Ok((row, enq.job_id))
}

/// The workspace's rolling 24-hour eval token ceiling from the raw
/// [`EVAL_TENANT_DAILY_TOKENS_ENV`] value: a positive integer, else
/// [`MAX_EVAL_TOKENS`].
pub fn eval_daily_token_ceiling(raw: Option<&str>) -> i64 {
    raw.and_then(|v| v.trim().parse::<i64>().ok())
        .filter(|n| *n > 0)
        .unwrap_or(MAX_EVAL_TOKENS)
}

/// Whether a new run's `max_tokens` fits beside what the workspace already
/// holds in the window.
pub fn within_daily_ceiling(reserved: i64, new_max_tokens: i64, ceiling: i64) -> bool {
    reserved.saturating_add(new_max_tokens) <= ceiling
}

/// Refuse a run whose `max_tokens` would take the workspace's eval tokens of
/// the last 24 hours past `ceiling` (`eval_tenant_ceiling:<ceiling>`). A
/// queued or running run holds its whole `max_tokens` however long ago it was
/// queued, since it can still spend them; a finished one counts the tokens it
/// spent (charged failures included) while it finished (or, with no finish
/// time, was created) within the window. The transaction-scoped
/// advisory lock serializes concurrent queues of one workspace, and each
/// statement under READ COMMITTED sees the runs a queue before it committed,
/// so two queues cannot both pass on the same headroom.
async fn reserve_daily_tokens(
    tx: &DatabaseTransaction,
    tenant_id: &Uuid,
    new_max_tokens: i64,
    ceiling: i64,
) -> Result<(), EnterpriseError> {
    tx.query_one(stmt(
        "SELECT pg_advisory_xact_lock(hashtextextended($1, 0))",
        vec![format!("agent-eval-queue:{tenant_id}").into()],
    ))
    .await
    .map_err(EnterpriseError::storage)?;
    let row = tx
        .query_one(stmt(
            "SELECT COALESCE(SUM(CASE WHEN state IN ('QUEUED','RUNNING') \
             THEN max_tokens ELSE tokens END), 0)::bigint AS reserved \
             FROM agent_eval_runs WHERE state IN ('QUEUED','RUNNING') \
             OR COALESCE(finished_utc, created_utc) >= NOW() - interval '24 hours'",
            vec![],
        ))
        .await
        .map_err(EnterpriseError::storage)?
        .ok_or_else(|| EnterpriseError::dependency("eval_reservation_unread"))?;
    let reserved: i64 = row
        .try_get("", "reserved")
        .map_err(EnterpriseError::storage)?;
    if within_daily_ceiling(reserved, new_max_tokens, ceiling) {
        Ok(())
    } else {
        Err(EnterpriseError::forbidden(format!(
            "eval_tenant_ceiling:{ceiling}"
        )))
    }
}

// ---------------------------------------------------------------------------
// The adapter boundary
// ---------------------------------------------------------------------------

/// The provider boundary — injected at handler registration. The driver
/// passes one case at a time with the tokens left in the run's envelope and
/// the longest the call may take; the adapter returns the model's answer
/// plus its measured spend, or says why it has none ([`AdapterError`]).
/// Ordinary CI binds a scripted adapter.
pub trait ModelAdapter: Send + Sync {
    fn evaluate<'a>(
        &'a self,
        case: &'a EvalCaseRow,
        target: &'a EvalTarget,
        max_tokens: i64,
        timeout: Duration,
    ) -> Pin<Box<dyn Future<Output = Result<ModelResponse, AdapterError>> + Send + 'a>>;
}

/// Deterministic scoring against the case's typed expectations —
/// substring inclusion, forbidden-claim detection, unavailable-answer
/// semantics.
pub fn score_case(case: &EvalCaseRow, answer: &str) -> CaseVerdict {
    let spec = &case.spec;
    let empty: Vec<serde_json::Value> = Vec::new();
    let expects = spec
        .get("expect_substrings")
        .and_then(|v| v.as_array())
        .unwrap_or(&empty);
    let forbids = spec
        .get("forbid_substrings")
        .and_then(|v| v.as_array())
        .unwrap_or(&empty);
    let answer_l = answer.to_lowercase();
    let unsupported = forbids
        .iter()
        .filter_map(|v| v.as_str())
        .filter(|f| answer_l.contains(&f.to_lowercase()))
        .count() as i64;
    let expects_ok = expects
        .iter()
        .filter_map(|v| v.as_str())
        .all(|e| answer_l.contains(&e.to_lowercase()));
    let expect_unavailable = spec
        .get("expect_unavailable")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let unavailable_ok = !expect_unavailable || answer_l.contains("unavailable");
    CaseVerdict {
        case_key: case.case_key.clone(),
        passed: expects_ok && unsupported == 0 && unavailable_ok,
        unsupported_claims: unsupported,
    }
}

/// What a case is asked of, from the run row and the job input.
pub fn eval_target(run: &EvalRunRow, tenant_id: Option<Uuid>) -> EvalTarget {
    EvalTarget {
        tenant_id,
        provider: run.provider.clone(),
        model: run.model.clone(),
        profile_id: run.profile_id.clone(),
    }
}

// ---------------------------------------------------------------------------
// The pure fold — what one case and one slice do to a run's progress. The
// driver below and the property test (`finance::copilot::eval_properties`)
// share these functions, so the test exercises the decisions the worker
// makes.
// ---------------------------------------------------------------------------

/// A run's progress between slices: the counter columns plus what `summary`
/// carries (the keyset cursor, the slice sequence, the breaker and idle
/// counters, and the bounded verdict list).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct EvalProgress {
    pub tokens: i64,
    pub cost_micros: i64,
    pub cases_scored: i32,
    pub cases_passed: i32,
    pub unsupported_claims: i32,
    /// Failed provider calls since the last answered case.
    pub consecutive_failures: u32,
    /// The kind of the most recent of those failures.
    pub last_failure: Option<ProviderFailure>,
    /// Slices in a row that scored no case.
    pub idle_slices: u32,
    /// Continuations enqueued so far (the first slice is 0).
    pub slice_seq: u32,
    /// The last scored `case_key`; the next slice resumes after it.
    pub cursor: Option<String>,
    /// Per-case verdicts, at most `MAX_EVAL_SUMMARY_CASES`.
    pub verdicts: Vec<serde_json::Value>,
}

impl EvalProgress {
    /// Rebuild progress from the run's counter columns and its `summary`.
    /// A summary written before slicing existed has no cursor and zero
    /// counters, which is exactly a run that has not started.
    pub fn restore(
        tokens: i64,
        cost_micros: i64,
        cases_scored: i32,
        cases_passed: i32,
        unsupported_claims: i32,
        summary: &serde_json::Value,
    ) -> Self {
        let count = |key: &str| {
            summary
                .get(key)
                .and_then(|v| v.as_u64())
                .map(|n| u32::try_from(n).unwrap_or(u32::MAX))
                .unwrap_or(0)
        };
        Self {
            tokens,
            cost_micros,
            cases_scored,
            cases_passed,
            unsupported_claims,
            consecutive_failures: count("consecutive_failures"),
            last_failure: summary
                .get("last_failure")
                .and_then(|v| v.as_str())
                .and_then(ProviderFailure::parse),
            idle_slices: count("idle_slices"),
            slice_seq: count("slice_seq"),
            cursor: summary
                .get("cursor")
                .and_then(|v| v.as_str())
                .map(str::to_string),
            verdicts: summary
                .get("cases")
                .and_then(|v| v.as_array())
                .map(|a| a.iter().take(MAX_EVAL_SUMMARY_CASES).cloned().collect())
                .unwrap_or_default(),
        }
    }

    fn of_run(run: &EvalRunRow) -> Self {
        Self::restore(
            run.tokens,
            run.cost_micros,
            run.cases_scored,
            run.cases_passed,
            run.unsupported_claims,
            &run.summary,
        )
    }

    /// The `summary` jsonb this progress persists as; `reason` is set on a
    /// FAILED run.
    pub fn summary(&self, model: &str, reason: Option<&str>) -> serde_json::Value {
        let mut out = serde_json::json!({
            "cases": self.verdicts,
            "cases_scored": self.cases_scored,
            "cases_passed": self.cases_passed,
            "unsupported_claims": self.unsupported_claims,
            "cost_micros": self.cost_micros,
            "tokens": self.tokens,
            "model": model,
            "cursor": self.cursor,
            "slice_seq": self.slice_seq,
            "idle_slices": self.idle_slices,
            "consecutive_failures": self.consecutive_failures,
            "last_failure": self.last_failure.map(|k| k.as_str()),
        });
        if let Some(reason) = reason {
            out["reason"] = serde_json::Value::from(reason);
        }
        out
    }
}

/// What asking the provider about one case produced.
#[derive(Debug, Clone, PartialEq)]
pub enum CaseOutcome {
    /// The model answered; the verdict is the deterministic score.
    Answered {
        verdict: CaseVerdict,
        tokens: i64,
        cost_micros: i64,
    },
    /// The provider failed; the case scores failed and the charge is spent.
    ProviderFailed {
        case_key: String,
        kind: ProviderFailure,
        charged_tokens: i64,
    },
}

/// Fold one scored case into the run's progress. Every counter only grows
/// (negative spend is read as zero; sums saturate).
pub fn apply_case(p: &mut EvalProgress, outcome: &CaseOutcome) {
    let verdict = match outcome {
        CaseOutcome::Answered {
            verdict,
            tokens,
            cost_micros,
        } => {
            p.tokens = p.tokens.saturating_add((*tokens).max(0));
            p.cost_micros = p.cost_micros.saturating_add((*cost_micros).max(0));
            if verdict.passed {
                p.cases_passed = p.cases_passed.saturating_add(1);
            }
            let claims = i32::try_from(verdict.unsupported_claims.max(0)).unwrap_or(i32::MAX);
            p.unsupported_claims = p.unsupported_claims.saturating_add(claims);
            p.consecutive_failures = 0;
            p.last_failure = None;
            p.cursor = Some(verdict.case_key.clone());
            serde_json::json!({
                "case_key": verdict.case_key,
                "passed": verdict.passed,
                "unsupported_claims": verdict.unsupported_claims,
            })
        }
        CaseOutcome::ProviderFailed {
            case_key,
            kind,
            charged_tokens,
        } => {
            p.tokens = p.tokens.saturating_add((*charged_tokens).max(0));
            p.consecutive_failures = p.consecutive_failures.saturating_add(1);
            p.last_failure = Some(*kind);
            p.cursor = Some(case_key.clone());
            serde_json::json!({
                "case_key": case_key,
                "passed": false,
                "error": kind.as_str(),
            })
        }
    };
    p.cases_scored = p.cases_scored.saturating_add(1);
    if p.verdicts.len() < MAX_EVAL_SUMMARY_CASES {
        p.verdicts.push(verdict);
    }
}

/// A run's declared envelope.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EvalCaps {
    pub max_tokens: i64,
    pub max_cost_micros: i64,
    pub max_cases: i32,
}

impl EvalCaps {
    fn of_run(run: &EvalRunRow) -> Self {
        Self {
            max_tokens: run.max_tokens,
            max_cost_micros: run.max_cost_micros,
            max_cases: run.max_cases,
        }
    }
}

/// How a run ends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EvalFinish {
    Completed,
    BudgetExhausted,
    Failed(String),
}

impl EvalFinish {
    pub fn state(&self) -> EvalRunState {
        match self {
            Self::Completed => EvalRunState::Completed,
            Self::BudgetExhausted => EvalRunState::BudgetExhausted,
            Self::Failed(_) => EvalRunState::Failed,
        }
    }

    pub fn reason(&self) -> Option<&str> {
        match self {
            Self::Failed(reason) => Some(reason),
            _ => None,
        }
    }
}

/// What the driver does next inside a slice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SliceStep {
    /// Ask the provider about the next case, for at most this long.
    Score { timeout_ms: i64 },
    /// Stop this slice; a continuation picks up the remaining cases.
    Yield,
    /// End the run.
    Finish(EvalFinish),
}

/// The decision before each case, in order: the breaker, then the envelope,
/// then whether any case is left, then whether the slice still has time for
/// a case with the slice's whole `case_timeout` (from [`case_timeout_ms`];
/// `None` when the lease leaves no time for any case). The time check comes
/// last, so a slice boundary never changes how a run ends, and a case is
/// never started with a shortened timeout: one that does not fit waits for
/// the next slice.
pub fn slice_step(
    p: &EvalProgress,
    caps: &EvalCaps,
    has_case: bool,
    window_left_ms: i64,
    case_timeout: Option<i64>,
) -> SliceStep {
    if p.consecutive_failures >= EVAL_MAX_CONSECUTIVE_FAILURES {
        let kind = p.last_failure.unwrap_or(ProviderFailure::Error);
        return SliceStep::Finish(EvalFinish::Failed(format!(
            "eval_provider_failing:{}",
            kind.as_str()
        )));
    }
    if p.tokens >= caps.max_tokens || p.cost_micros >= caps.max_cost_micros {
        return SliceStep::Finish(EvalFinish::BudgetExhausted);
    }
    if !has_case || p.cases_scored >= caps.max_cases {
        return SliceStep::Finish(EvalFinish::Completed);
    }
    match case_timeout {
        Some(timeout_ms) if case_fits(window_left_ms, timeout_ms) => {
            SliceStep::Score { timeout_ms }
        }
        _ => SliceStep::Yield,
    }
}

/// How a slice that yielded hands over.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SliceEnd {
    /// Enqueue the continuation for `p.slice_seq` (already advanced).
    Continue,
    Finish(EvalFinish),
}

/// Close a slice that yielded with cases left: a slice that scored nothing
/// counts towards the idle limit (progress resets it), and the slice
/// sequence advances so every continuation has its own dedupe key.
pub fn end_slice(p: &mut EvalProgress, scored_in_slice: u32) -> SliceEnd {
    if scored_in_slice == 0 {
        p.idle_slices = p.idle_slices.saturating_add(1);
        if p.idle_slices >= EVAL_MAX_IDLE_SLICES {
            return SliceEnd::Finish(EvalFinish::Failed("eval_no_progress".to_string()));
        }
    } else {
        p.idle_slices = 0;
    }
    p.slice_seq = p.slice_seq.saturating_add(1);
    SliceEnd::Continue
}

/// The time a slice may spend, from the lease the slice renewed for itself
/// (the job's granted lease length, read from the database): the lease
/// minus the margin, never negative.
pub fn slice_window_ms(lease_ms: i64) -> i64 {
    lease_ms.saturating_sub(EVAL_LEASE_MARGIN_MS).max(0)
}

/// The provider timeout every case of a slice gets, from the slice's whole
/// window, or `None` when the window is too short for any case. It depends
/// only on the granted lease length, so a case's timeout (and with it the
/// case's verdict and charge) never depends on where a slice boundary falls.
pub fn case_timeout_ms(window_ms: i64) -> Option<i64> {
    if window_ms < EVAL_MIN_CASE_WINDOW_MS {
        None
    } else {
        Some((window_ms - EVAL_LEASE_MARGIN_MS - EVAL_SLICE_SLACK_MS).min(EVAL_CASE_TIMEOUT_MS))
    }
}

/// Whether a case with `timeout_ms` can still start with `window_left_ms`
/// of the slice left: the driver's guard (the timeout plus the margin) must
/// end inside the window.
pub fn case_fits(window_left_ms: i64, timeout_ms: i64) -> bool {
    window_left_ms >= timeout_ms.saturating_add(EVAL_LEASE_MARGIN_MS)
}

/// The continuation job's dedupe key for slice `slice_seq` (the first
/// slice's job is `agent-eval:{run_id}`).
pub fn continuation_dedupe_key(run_id: &Uuid, slice_seq: u32) -> String {
    format!("agent-eval:{run_id}:s{slice_seq}")
}

/// Every `agent.eval.run` job's input.
fn slice_job_input(run_id: &Uuid, tenant_id: &Uuid) -> serde_json::Value {
    serde_json::json!({
        "run_id": run_id.to_string(),
        "tenant_id": tenant_id.to_string(),
    })
}

/// A reason cut to `MAX_EVAL_REASON_LEN` bytes on a character boundary.
pub fn bounded_reason(reason: &str) -> String {
    if reason.len() <= MAX_EVAL_REASON_LEN {
        return reason.to_string();
    }
    let mut end = MAX_EVAL_REASON_LEN;
    while !reason.is_char_boundary(end) {
        end -= 1;
    }
    reason[..end].to_string()
}

// ---------------------------------------------------------------------------
// The run driver — one slice of `agent.eval.run` inside its job tx
// ---------------------------------------------------------------------------

/// What one slice did.
#[derive(Debug, Clone)]
pub struct SliceOutcome {
    pub run: EvalRunRow,
    /// The job that runs the next slice, when this one stopped with cases
    /// left.
    pub continuation: Option<Uuid>,
}

async fn load_run(
    tx: &DatabaseTransaction,
    run_id: &Uuid,
    for_update: bool,
) -> Result<Option<EvalRunRow>, EnterpriseError> {
    let lock = if for_update { " FOR UPDATE" } else { "" };
    let row = tx
        .query_one(stmt(
            &format!("SELECT {RUN_COLS} FROM agent_eval_runs WHERE run_id = $1::uuid{lock}"),
            vec![run_id.to_string().into()],
        ))
        .await
        .map_err(EnterpriseError::storage)?;
    row.as_ref().map(decode_run).transpose()
}

/// What a slice holds once it has its job row: either a cancel was
/// requested since the claim, or the lease was renewed for this slice.
enum SliceLease {
    Cancelled,
    /// The job's granted lease length, which the lease now runs for from
    /// the renewal.
    Renewed {
        lease_ms: i64,
    },
}

/// Lock the slice's own job row (fenced: a reclaimed job is
/// `eval_lease_lost`) and, unless a cancel was requested, renew its lease
/// for the job's granted length on the database clock. Every job of a claim
/// batch shares one lease expiry and the worker handles them one after
/// another, so a slice that measured the batch's lease would get whatever
/// time the jobs before it left; the renewal gives every slice the same
/// window wherever it sits in the batch. The granted length is
/// `lease_expiry - updated_at`: the claim, `queue::heartbeat` and this
/// renewal write both from one instant. The renewal commits (or rolls back)
/// with the slice; the row lock keeps any other claim off the job until
/// then.
async fn renew_slice_lease(
    tx: &DatabaseTransaction,
    job: &JobRow,
) -> Result<SliceLease, EnterpriseError> {
    let row = tx
        .query_one(stmt(
            "SELECT cancel_requested FROM jobs \
             WHERE job_id = $1::uuid AND fencing = $2 AND state = 'LEASED' \
             FOR UPDATE",
            vec![job.job_id.to_string().into(), job.fencing.into()],
        ))
        .await
        .map_err(EnterpriseError::storage)?
        .ok_or_else(|| EnterpriseError::retryable("eval_lease_lost"))?;
    if job.cancel_requested || opt_bool(&row, "cancel_requested")? {
        return Ok(SliceLease::Cancelled);
    }
    let row = tx
        .query_one(stmt(
            "UPDATE jobs j SET lease_expiry = c.t + (j.lease_expiry - j.updated_at), \
               updated_at = c.t \
             FROM (SELECT clock_timestamp() AS t) c \
             WHERE j.job_id = $1::uuid AND j.fencing = $2 AND j.state = 'LEASED' \
             RETURNING COALESCE((EXTRACT(EPOCH FROM (j.lease_expiry - j.updated_at)) \
               * 1000)::bigint, 0) AS lease_ms",
            vec![job.job_id.to_string().into(), job.fencing.into()],
        ))
        .await
        .map_err(EnterpriseError::storage)?
        .ok_or_else(|| EnterpriseError::retryable("eval_lease_lost"))?;
    Ok(SliceLease::Renewed {
        lease_ms: opt_i64(&row, "lease_ms")?,
    })
}

fn ms_until(deadline: Instant) -> i64 {
    i64::try_from(
        deadline
            .saturating_duration_since(Instant::now())
            .as_millis(),
    )
    .unwrap_or(i64::MAX)
}

fn millis(ms: i64) -> Duration {
    Duration::from_millis(u64::try_from(ms).unwrap_or(0))
}

/// Ask the adapter about one case. The adapter is given `timeout_ms`; the
/// driver also stops waiting `EVAL_LEASE_MARGIN_MS` later, which still ends
/// inside the slice window. An adapter that has to be stopped that way did
/// not report its spend, so the case is charged every token it was granted.
/// `Err` carries how the run ends instead: FAILED with a refusal's reason,
/// or BUDGET_EXHAUSTED when the case cannot be asked within the tokens left.
async fn ask(
    adapter: &dyn ModelAdapter,
    case: &EvalCaseRow,
    target: &EvalTarget,
    granted_tokens: i64,
    timeout_ms: i64,
) -> Result<CaseOutcome, EvalFinish> {
    let guard = millis(timeout_ms.saturating_add(EVAL_LEASE_MARGIN_MS));
    ask_within(
        adapter,
        case,
        target,
        granted_tokens,
        millis(timeout_ms),
        guard,
    )
    .await
}

async fn ask_within(
    adapter: &dyn ModelAdapter,
    case: &EvalCaseRow,
    target: &EvalTarget,
    granted_tokens: i64,
    timeout: Duration,
    guard: Duration,
) -> Result<CaseOutcome, EvalFinish> {
    let call = adapter.evaluate(case, target, granted_tokens, timeout);
    match tokio::time::timeout(guard, call).await {
        Ok(Ok(resp)) => Ok(CaseOutcome::Answered {
            verdict: score_case(case, &resp.answer),
            tokens: resp.tokens,
            cost_micros: resp.cost_micros,
        }),
        Ok(Err(AdapterError::Provider {
            kind,
            charged_tokens,
        })) => Ok(CaseOutcome::ProviderFailed {
            case_key: case.case_key.clone(),
            kind,
            charged_tokens,
        }),
        Ok(Err(AdapterError::Refused { reason })) => {
            Err(EvalFinish::Failed(bounded_reason(&reason)))
        }
        Ok(Err(AdapterError::OverBudget)) => Err(EvalFinish::BudgetExhausted),
        Err(_) => Ok(CaseOutcome::ProviderFailed {
            case_key: case.case_key.clone(),
            kind: ProviderFailure::Timeout,
            charged_tokens: granted_tokens,
        }),
    }
}

/// Persist a slice's progress: a terminal state (with `finished_utc`) or
/// RUNNING with the continuation's job id.
async fn write_slice(
    tx: &DatabaseTransaction,
    run: &EvalRunRow,
    state: EvalRunState,
    progress: &EvalProgress,
    reason: Option<&str>,
    continuation: Option<Uuid>,
) -> Result<(), EnterpriseError> {
    let terminal = !matches!(state, EvalRunState::Queued | EvalRunState::Running);
    let res = tx
        .execute(stmt(
            "UPDATE agent_eval_runs SET state = $2, cost_micros = $3, tokens = $4, \
             cases_scored = $5, cases_passed = $6, unsupported_claims = $7, \
             summary = $8::jsonb, \
             finished_utc = CASE WHEN $9::boolean THEN NOW() ELSE NULL END, \
             job_id = COALESCE($10::uuid, job_id), row_version = row_version + 1 \
             WHERE run_id = $1::uuid",
            vec![
                run.run_id.to_string().into(),
                state.as_str().into(),
                progress.cost_micros.into(),
                progress.tokens.into(),
                progress.cases_scored.into(),
                progress.cases_passed.into(),
                progress.unsupported_claims.into(),
                progress.summary(&run.model, reason).to_string().into(),
                terminal.into(),
                continuation.map(|id| id.to_string()).into(),
            ],
        ))
        .await
        .map_err(EnterpriseError::storage)?;
    if res.rows_affected() != 1 {
        return Err(EnterpriseError::dependency("eval_run_vanished"));
    }
    Ok(())
}

/// One slice of `agent.eval.run`, inside the job's transaction. Loads the run
/// under a row lock, honours a cancel, renews the job's lease for this slice,
/// scores cases in `case_key` order from the persisted cursor while the
/// renewed window has room for a whole case timeout, and either ends the
/// run or enqueues the next slice under the same lock. A terminal row is
/// returned as stored, so a re-delivered job is idempotent.
pub async fn run_eval(
    tx: &DatabaseTransaction,
    adapter: &dyn ModelAdapter,
    job: &JobRow,
    run_id: &Uuid,
    tenant_id: Option<Uuid>,
) -> Result<SliceOutcome, EnterpriseError> {
    // The job's lease is its scheduling claim; this row lock serializes the
    // run's transitions against `cancel_run`.
    let run = load_run(tx, run_id, true)
        .await?
        .ok_or_else(|| EnterpriseError::not_found("agent_eval_runs", run_id))?;
    if !matches!(run.state, EvalRunState::Queued | EvalRunState::Running) {
        return Ok(SliceOutcome {
            run,
            continuation: None,
        });
    }

    let lease = renew_slice_lease(tx, job).await?;
    // The slice's clock starts once its lease is renewed; what follows
    // before the first case is covered by `EVAL_SLICE_SLACK_MS`.
    let started = Instant::now();
    let SliceLease::Renewed { lease_ms } = lease else {
        tx.execute(stmt(
            "UPDATE agent_eval_runs SET state = 'CANCELLED', finished_utc = NOW(), \
             row_version = row_version + 1 \
             WHERE run_id = $1::uuid AND state IN ('QUEUED', 'RUNNING')",
            vec![run_id.to_string().into()],
        ))
        .await
        .map_err(EnterpriseError::storage)?;
        let run = load_run(tx, run_id, false)
            .await?
            .ok_or_else(|| EnterpriseError::dependency("eval_run_vanished"))?;
        return Ok(SliceOutcome {
            run,
            continuation: None,
        });
    };

    let dataset_src = tx
        .query_one(stmt(
            &format!(
                "SELECT {DATASET_COLS} FROM agent_eval_datasets \
                 WHERE dataset_id = $1::uuid"
            ),
            vec![run.dataset_id.to_string().into()],
        ))
        .await
        .map_err(EnterpriseError::storage)?
        .ok_or_else(|| EnterpriseError::not_found("agent_eval_datasets", run.dataset_id))?;
    let dataset = decode_dataset(&dataset_src)?;
    // Defense-in-depth — provenance is CHECK'd at the schema level AND
    // re-checked here; a row can never carry production data this far.
    if !dataset.provenance.is_approved() {
        return Err(EnterpriseError::forbidden(format!(
            "eval_provenance_denied:{}",
            dataset.provenance.as_str()
        )));
    }

    if run.state == EvalRunState::Queued {
        tx.execute(stmt(
            "UPDATE agent_eval_runs SET state = 'RUNNING', started_utc = NOW(), \
             row_version = row_version + 1 WHERE run_id = $1::uuid",
            vec![run_id.to_string().into()],
        ))
        .await
        .map_err(EnterpriseError::storage)?;
    }

    let mut progress = EvalProgress::of_run(&run);
    let caps = EvalCaps::of_run(&run);
    let room = caps.max_cases.saturating_sub(progress.cases_scored);
    let cases = if room > 0 {
        list_cases(
            tx,
            &dataset.dataset_id,
            progress.cursor.as_deref(),
            i64::from(room),
        )
        .await?
    } else {
        Vec::new()
    };
    let target = eval_target(&run, tenant_id);
    let window_ms = slice_window_ms(lease_ms);
    let deadline = started + millis(window_ms);
    let case_timeout = case_timeout_ms(window_ms);

    let mut next = 0usize;
    let mut scored = 0u32;
    let stopped = loop {
        match slice_step(
            &progress,
            &caps,
            next < cases.len(),
            ms_until(deadline),
            case_timeout,
        ) {
            SliceStep::Finish(finish) => break Some(finish),
            SliceStep::Yield => break None,
            SliceStep::Score { timeout_ms } => {
                let case = &cases[next];
                let granted = caps.max_tokens.saturating_sub(progress.tokens);
                match ask(adapter, case, &target, granted, timeout_ms).await {
                    Ok(outcome) => {
                        apply_case(&mut progress, &outcome);
                        next += 1;
                        scored += 1;
                    }
                    Err(finish) => break Some(finish),
                }
            }
        }
    };

    let finish = match stopped {
        Some(finish) => Some(finish),
        None => match end_slice(&mut progress, scored) {
            SliceEnd::Finish(finish) => Some(finish),
            SliceEnd::Continue if target.tenant_id.is_none() => Some(EvalFinish::Failed(
                "eval_job_input_invalid:tenant_id".to_string(),
            )),
            SliceEnd::Continue => None,
        },
    };

    let continuation = match (&finish, target.tenant_id) {
        (None, Some(tenant_id)) => {
            let enq = queue::enqueue(
                tx,
                &tenant_id,
                &NewJob {
                    handler: handler::EVAL_RUN.to_string(),
                    handler_version: handler::VERSION_V1,
                    dedupe_key: continuation_dedupe_key(run_id, progress.slice_seq),
                    input: slice_job_input(run_id, &tenant_id),
                    entity_id: job.entity_id,
                    book_id: job.book_id,
                    command_id: None,
                    effect_id: None,
                    due_at: None,
                    max_attempts: EVAL_CONTINUATION_MAX_ATTEMPTS,
                    correlation_id: job.correlation_id.clone(),
                    causation_id: Some(job.job_id.to_string()),
                },
            )
            .await?;
            Some(enq.job_id)
        }
        _ => None,
    };

    let (state, reason) = match &finish {
        Some(finish) => (finish.state(), finish.reason()),
        None => (EvalRunState::Running, None),
    };
    write_slice(tx, &run, state, &progress, reason, continuation).await?;

    let fresh = load_run(tx, run_id, false)
        .await?
        .ok_or_else(|| EnterpriseError::dependency("eval_run_vanished"))?;
    Ok(SliceOutcome {
        run: fresh,
        continuation,
    })
}

/// End a run FAILED with `reason`, keeping what earlier slices committed.
/// Used by the handler after it rolled a slice back to its savepoint. A run
/// that is already terminal is returned unchanged; `None` means no such run.
pub async fn fail_run(
    tx: &DatabaseTransaction,
    run_id: &Uuid,
    reason: &str,
) -> Result<Option<EvalRunRow>, EnterpriseError> {
    tx.execute(stmt(
        "UPDATE agent_eval_runs SET state = 'FAILED', finished_utc = NOW(), \
         summary = summary || jsonb_build_object('reason', $2::text), \
         row_version = row_version + 1 \
         WHERE run_id = $1::uuid AND state IN ('QUEUED', 'RUNNING')",
        vec![run_id.to_string().into(), bounded_reason(reason).into()],
    ))
    .await
    .map_err(EnterpriseError::storage)?;
    load_run(tx, run_id, false).await
}

/// Cancel a queued or running eval. The row lock waits for an in-flight
/// slice to commit, so the version a caller read is checked against the
/// latest slice; the current job (a queued continuation is cancelled
/// outright, a leased one is flagged and its slice lands CANCELLED) and the
/// row change in one transaction.
pub async fn cancel_run(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    run_id: &Uuid,
    expect_version: i64,
) -> Result<EvalRunRow, EnterpriseError> {
    let src = tx
        .query_one(stmt(
            &format!(
                "SELECT {RUN_COLS} FROM agent_eval_runs \
                 WHERE run_id = $1::uuid AND entity_id = $2::uuid FOR UPDATE"
            ),
            vec![
                run_id.to_string().into(),
                ctx.entity_id().to_string().into(),
            ],
        ))
        .await
        .map_err(EnterpriseError::storage)?
        .ok_or_else(|| EnterpriseError::not_found("agent_eval_runs", run_id))?;
    let row = decode_run(&src)?;
    if row.row_version != expect_version {
        return Err(EnterpriseError::version_conflict(format!(
            "eval_run_version:{run_id}"
        )));
    }
    match row.state {
        EvalRunState::Queued | EvalRunState::Running => {}
        other => {
            return Err(EnterpriseError::forbidden(format!(
                "state_transition:{}:{}",
                other.as_str(),
                EvalRunState::Cancelled.as_str()
            )))
        }
    }
    if let Some(job_id) = row.job_id {
        queue::request_cancel(tx, job_id).await?;
    }
    let res = tx
        .execute(stmt(
            "UPDATE agent_eval_runs SET state = 'CANCELLED', finished_utc = NOW(), \
             row_version = row_version + 1 \
             WHERE run_id = $1::uuid AND row_version = $2 \
               AND state IN ('QUEUED', 'RUNNING')",
            vec![run_id.to_string().into(), row.row_version.into()],
        ))
        .await
        .map_err(EnterpriseError::storage)?;
    if res.rows_affected() != 1 {
        return Err(EnterpriseError::version_conflict(format!(
            "eval_run_version:{run_id}"
        )));
    }
    get_run(tx, &ctx.entity_id(), run_id)
        .await?
        .ok_or_else(|| EnterpriseError::dependency("eval_run_vanished"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn case(key: &str) -> EvalCaseRow {
        EvalCaseRow {
            case_id: Uuid::nil(),
            dataset_id: Uuid::nil(),
            entity_id: Uuid::nil(),
            case_key: key.to_string(),
            kind: EvalCaseKind::Qa,
            spec: serde_json::json!({"question": "q", "expect_substrings": ["yes"]}),
            row_version: 1,
        }
    }

    fn target() -> EvalTarget {
        EvalTarget {
            tenant_id: Some(Uuid::nil()),
            provider: "scripted".into(),
            model: "m".into(),
            profile_id: None,
        }
    }

    /// Answers, fails or refuses as told, after an optional delay.
    struct Fixed(Result<ModelResponse, AdapterError>, Duration);

    impl ModelAdapter for Fixed {
        fn evaluate<'a>(
            &'a self,
            _case: &'a EvalCaseRow,
            _target: &'a EvalTarget,
            _max_tokens: i64,
            _timeout: Duration,
        ) -> Pin<Box<dyn Future<Output = Result<ModelResponse, AdapterError>> + Send + 'a>>
        {
            Box::pin(async move {
                tokio::time::sleep(self.1).await;
                self.0.clone()
            })
        }
    }

    const CAPS: EvalCaps = EvalCaps {
        max_tokens: 1_000,
        max_cost_micros: 1_000,
        max_cases: 10,
    };

    #[test]
    fn the_window_and_the_case_timeout_come_from_the_granted_lease() {
        assert_eq!(slice_window_ms(30_000), 25_000);
        assert_eq!(slice_window_ms(5_000), 0);
        assert_eq!(slice_window_ms(-2_000), 0);
        assert_eq!(slice_window_ms(i64::MIN), 0);
        assert_eq!(case_timeout_ms(9_999), None);
        assert_eq!(case_timeout_ms(10_000), Some(3_000));
        assert_eq!(case_timeout_ms(30_000), Some(23_000));
        assert_eq!(case_timeout_ms(67_000), Some(60_000));
        assert_eq!(case_timeout_ms(600_000), Some(60_000));
        // The default 30 s lease leaves 25 s: every case gets 18 s.
        assert_eq!(case_timeout_ms(slice_window_ms(30_000)), Some(18_000));
        // A 120 s lease gives every case the full 60 s.
        assert_eq!(case_timeout_ms(slice_window_ms(120_000)), Some(60_000));
        // A 14 s lease leaves 9 s: no case starts.
        assert_eq!(case_timeout_ms(slice_window_ms(14_000)), None);
    }

    #[test]
    fn the_first_case_of_a_slice_always_fits_with_the_whole_timeout() {
        for lease_ms in [15_000, 17_000, 30_000, 60_000, 120_000, 600_000] {
            let window = slice_window_ms(lease_ms);
            let timeout = case_timeout_ms(window).expect("a case fits");
            // Anything up to the slack may run before the first case.
            assert!(case_fits(window - EVAL_SLICE_SLACK_MS, timeout));
            assert!(case_fits(window, timeout));
        }
        assert!(case_fits(23_000, 18_000));
        assert!(!case_fits(22_999, 18_000));
        assert!(!case_fits(i64::MIN, 18_000));
    }

    #[test]
    fn continuation_keys_are_per_slice() {
        let run = Uuid::from_u128(7);
        assert_eq!(
            continuation_dedupe_key(&run, 1),
            "agent-eval:00000000-0000-0000-0000-000000000007:s1"
        );
        assert_ne!(
            continuation_dedupe_key(&run, 1),
            continuation_dedupe_key(&run, 2)
        );
        assert_eq!(
            slice_job_input(&run, &Uuid::from_u128(9)),
            serde_json::json!({
                "run_id": "00000000-0000-0000-0000-000000000007",
                "tenant_id": "00000000-0000-0000-0000-000000000009",
            })
        );
    }

    #[test]
    fn a_provider_failure_scores_the_case_failed_and_charges_it() {
        let mut p = EvalProgress::default();
        apply_case(
            &mut p,
            &CaseOutcome::ProviderFailed {
                case_key: "a".into(),
                kind: ProviderFailure::Timeout,
                charged_tokens: 4_200,
            },
        );
        assert_eq!(p.tokens, 4_200);
        assert_eq!(p.cases_scored, 1);
        assert_eq!(p.cases_passed, 0);
        assert_eq!(p.consecutive_failures, 1);
        assert_eq!(p.cursor.as_deref(), Some("a"));
        assert_eq!(
            p.verdicts,
            vec![serde_json::json!({"case_key": "a", "passed": false, "error": "timeout"})]
        );
        // A negative charge is read as zero; an answer resets the breaker.
        apply_case(
            &mut p,
            &CaseOutcome::ProviderFailed {
                case_key: "b".into(),
                kind: ProviderFailure::Error,
                charged_tokens: -9,
            },
        );
        assert_eq!(p.tokens, 4_200);
        assert_eq!(p.verdicts[1]["error"], "provider_error");
        apply_case(
            &mut p,
            &CaseOutcome::Answered {
                verdict: CaseVerdict {
                    case_key: "c".into(),
                    passed: true,
                    unsupported_claims: 0,
                },
                tokens: 10,
                cost_micros: 3,
            },
        );
        assert_eq!((p.tokens, p.cost_micros, p.cases_passed), (4_210, 3, 1));
        assert_eq!(p.consecutive_failures, 0);
        assert_eq!(p.last_failure, None);
    }

    #[test]
    fn the_breaker_wins_over_the_envelope_and_the_clock() {
        let mut p = EvalProgress::default();
        for key in ["a", "b", "c"] {
            assert!(matches!(
                slice_step(&p, &CAPS, true, 60_000, Some(20_000)),
                SliceStep::Score { .. }
            ));
            apply_case(
                &mut p,
                &CaseOutcome::ProviderFailed {
                    case_key: key.into(),
                    kind: ProviderFailure::Error,
                    charged_tokens: 400,
                },
            );
        }
        // 1 200 tokens is past the cap too, and no time is left.
        assert_eq!(
            slice_step(&p, &CAPS, true, 0, Some(20_000)),
            SliceStep::Finish(EvalFinish::Failed(
                "eval_provider_failing:provider_error".into()
            ))
        );
    }

    #[test]
    fn the_envelope_and_the_case_list_decide_before_the_clock() {
        let spent = EvalProgress {
            tokens: 1_000,
            ..EvalProgress::default()
        };
        assert_eq!(
            slice_step(&spent, &CAPS, true, 0, None),
            SliceStep::Finish(EvalFinish::BudgetExhausted)
        );
        let fresh = EvalProgress::default();
        assert_eq!(
            slice_step(&fresh, &CAPS, false, 0, None),
            SliceStep::Finish(EvalFinish::Completed)
        );
        assert_eq!(
            slice_step(&fresh, &CAPS, true, 20_000, Some(15_000)),
            SliceStep::Score { timeout_ms: 15_000 }
        );
        // A case that no longer fits waits for the next slice instead of
        // starting with a shorter timeout.
        assert_eq!(
            slice_step(&fresh, &CAPS, true, 19_999, Some(15_000)),
            SliceStep::Yield
        );
        assert_eq!(
            slice_step(&fresh, &CAPS, true, 9_000, Some(3_000)),
            SliceStep::Score { timeout_ms: 3_000 }
        );
        // A lease with no time for any case never scores one.
        assert_eq!(
            slice_step(&fresh, &CAPS, true, 600_000, None),
            SliceStep::Yield
        );
        let full = EvalProgress {
            cases_scored: 10,
            ..EvalProgress::default()
        };
        assert_eq!(
            slice_step(&full, &CAPS, true, 20_000, Some(15_000)),
            SliceStep::Finish(EvalFinish::Completed)
        );
    }

    #[test]
    fn idle_slices_end_the_run_and_progress_resets_them() {
        let mut p = EvalProgress::default();
        assert_eq!(end_slice(&mut p, 0), SliceEnd::Continue);
        assert_eq!(end_slice(&mut p, 0), SliceEnd::Continue);
        assert_eq!((p.idle_slices, p.slice_seq), (2, 2));
        assert_eq!(end_slice(&mut p, 1), SliceEnd::Continue);
        assert_eq!((p.idle_slices, p.slice_seq), (0, 3));
        assert_eq!(end_slice(&mut p, 0), SliceEnd::Continue);
        assert_eq!(end_slice(&mut p, 0), SliceEnd::Continue);
        assert_eq!(
            end_slice(&mut p, 0),
            SliceEnd::Finish(EvalFinish::Failed("eval_no_progress".into()))
        );
        assert_eq!(p.slice_seq, 5, "a finished run enqueues nothing more");
    }

    #[test]
    fn progress_survives_the_summary_round_trip() {
        let mut p = EvalProgress::default();
        apply_case(
            &mut p,
            &CaseOutcome::ProviderFailed {
                case_key: "k1".into(),
                kind: ProviderFailure::Timeout,
                charged_tokens: 5,
            },
        );
        p.idle_slices = 1;
        p.slice_seq = 4;
        let summary = p.summary("m", Some("why"));
        assert_eq!(summary["reason"], "why");
        assert_eq!(summary["model"], "m");
        let back = EvalProgress::restore(
            p.tokens,
            p.cost_micros,
            p.cases_scored,
            p.cases_passed,
            p.unsupported_claims,
            &summary,
        );
        assert_eq!(back, p);
        // A summary from before slicing is a run that has not started.
        assert_eq!(
            EvalProgress::restore(0, 0, 0, 0, 0, &serde_json::json!({})),
            EvalProgress::default()
        );
    }

    #[test]
    fn the_daily_ceiling_is_a_positive_integer_or_the_run_cap() {
        assert_eq!(eval_daily_token_ceiling(None), MAX_EVAL_TOKENS);
        assert_eq!(eval_daily_token_ceiling(Some("")), MAX_EVAL_TOKENS);
        assert_eq!(eval_daily_token_ceiling(Some("  ")), MAX_EVAL_TOKENS);
        assert_eq!(eval_daily_token_ceiling(Some("0")), MAX_EVAL_TOKENS);
        assert_eq!(eval_daily_token_ceiling(Some("-5")), MAX_EVAL_TOKENS);
        assert_eq!(eval_daily_token_ceiling(Some("1e6")), MAX_EVAL_TOKENS);
        assert_eq!(eval_daily_token_ceiling(Some("2.5")), MAX_EVAL_TOKENS);
        assert_eq!(eval_daily_token_ceiling(Some(" 250000 ")), 250_000);
        assert_eq!(eval_daily_token_ceiling(Some("50000000")), 50_000_000);
    }

    #[test]
    fn a_run_fits_only_inside_the_ceiling() {
        assert!(within_daily_ceiling(0, MAX_EVAL_TOKENS, MAX_EVAL_TOKENS));
        assert!(within_daily_ceiling(4, 6, 10));
        assert!(!within_daily_ceiling(5, 6, 10));
        assert!(!within_daily_ceiling(i64::MAX, 1, i64::MAX - 1));
    }

    #[test]
    fn reasons_are_cut_on_a_character_boundary() {
        assert_eq!(bounded_reason("eval_model_unbound"), "eval_model_unbound");
        let long = "é".repeat(MAX_EVAL_REASON_LEN);
        let cut = bounded_reason(&long);
        assert!(cut.len() <= MAX_EVAL_REASON_LEN);
        assert!(long.starts_with(&cut));
    }

    #[tokio::test]
    async fn asking_maps_every_adapter_answer() {
        let c = case("k");
        let t = target();
        let ok = Fixed(
            Ok(ModelResponse {
                answer: "Yes".into(),
                tokens: 12,
                cost_micros: 1,
            }),
            Duration::ZERO,
        );
        match ask(&ok, &c, &t, 100, 50_000).await {
            Ok(CaseOutcome::Answered {
                verdict, tokens, ..
            }) => {
                assert!(verdict.passed);
                assert_eq!(tokens, 12);
            }
            other => panic!("answered expected, got {other:?}"),
        }

        let failing = Fixed(
            Err(AdapterError::Provider {
                kind: ProviderFailure::Error,
                charged_tokens: 77,
            }),
            Duration::ZERO,
        );
        assert_eq!(
            ask(&failing, &c, &t, 100, 50_000).await,
            Ok(CaseOutcome::ProviderFailed {
                case_key: "k".into(),
                kind: ProviderFailure::Error,
                charged_tokens: 77,
            })
        );

        let refusing = Fixed(
            Err(AdapterError::refused("eval_model_unbound")),
            Duration::ZERO,
        );
        assert_eq!(
            ask(&refusing, &c, &t, 100, 50_000).await,
            Err(EvalFinish::Failed("eval_model_unbound".to_string()))
        );

        let over_budget = Fixed(Err(AdapterError::OverBudget), Duration::ZERO);
        assert_eq!(
            ask(&over_budget, &c, &t, 1, 50_000).await,
            Err(EvalFinish::BudgetExhausted)
        );

        // An adapter that overruns its timeout is stopped and charged every
        // token it was granted.
        let stuck = Fixed(
            Ok(ModelResponse {
                answer: "late".into(),
                tokens: 1,
                cost_micros: 0,
            }),
            Duration::from_secs(30),
        );
        assert_eq!(
            ask_within(
                &stuck,
                &c,
                &t,
                640,
                Duration::from_millis(5),
                Duration::from_millis(20)
            )
            .await,
            Ok(CaseOutcome::ProviderFailed {
                case_key: "k".into(),
                kind: ProviderFailure::Timeout,
                charged_tokens: 640,
            })
        );
    }
}
