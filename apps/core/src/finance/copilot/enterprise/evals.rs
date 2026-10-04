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
//!     adapter and a real provider is opt-in behind the same cost caps.
//!
//! Scoring is deterministic — `score_case` reads each case's typed
//! `spec` expectations (substring inclusion, forbidden claims,
//! unavailable-answer semantics). Provider quality is observed, never
//! trusted.

use std::future::Future;
use std::pin::Pin;

use sea_orm::{ConnectionTrait, DatabaseTransaction};
use uuid::Uuid;

use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::jobs::queue::{self, NewJob};

use super::error::EnterpriseError;
use super::rowutil::{opt_i32, opt_i64, opt_str, opt_uuid, req_json, req_str, req_uuid, stmt, ts};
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

pub async fn list_cases(
    tx: &DatabaseTransaction,
    dataset_id: &Uuid,
    limit: i64,
) -> Result<Vec<EvalCaseRow>, EnterpriseError> {
    let rows = tx
        .query_all(stmt(
            &format!(
                "SELECT {CASE_COLS} FROM agent_eval_cases \
                 WHERE dataset_id = $1::uuid ORDER BY case_key LIMIT $2"
            ),
            vec![
                dataset_id.to_string().into(),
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
        let case_count = list_cases(tx, &row.dataset_id, MAX_EVAL_CASES as i64)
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
            input: serde_json::json!({ "run_id": run_id.to_string() }),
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

// ---------------------------------------------------------------------------
// The run driver — what `agent.eval.run` executes inside its job tx
// ---------------------------------------------------------------------------

/// The provider boundary — injected at handler registration. The
/// substrate passes one case at a time; the adapter returns the model's
/// answer plus its measured spend, which the driver decrements the
/// declared envelope by. Ordinary CI binds a scripted adapter.
pub trait ModelAdapter: Send + Sync {
    fn evaluate<'a>(
        &'a self,
        case: &'a EvalCaseRow,
        model: &'a str,
        max_tokens: i64,
    ) -> Pin<Box<dyn Future<Output = Result<ModelResponse, EnterpriseError>> + Send + 'a>>;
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

/// What the `agent.eval.run` handler executes. Loads the run + dataset +
/// cases inside the job tx, decrements the declared envelope as cases
/// score, and lands a terminal state + bounded summary — all in the same
/// commit as the job's `complete`.
pub async fn run_eval(
    tx: &DatabaseTransaction,
    adapter: &dyn ModelAdapter,
    run_id: &Uuid,
) -> Result<EvalRunRow, EnterpriseError> {
    // Load the run FOR UPDATE — the job's lease is its scheduling claim;
    // this row lock serializes the state transition.
    let src = tx
        .query_one(stmt(
            &format!(
                "SELECT {RUN_COLS} FROM agent_eval_runs WHERE run_id = $1::uuid \
                 FOR UPDATE"
            ),
            vec![run_id.to_string().into()],
        ))
        .await
        .map_err(EnterpriseError::storage)?
        .ok_or_else(|| EnterpriseError::not_found("agent_eval_runs", run_id))?;
    let mut run = decode_run(&src)?;

    match run.state {
        EvalRunState::Queued | EvalRunState::Running => {}
        // Terminal (or mid-run dedupe): complete the job with the stored
        // state — a re-delivered job is idempotent.
        _ => return Ok(run),
    }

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

    let cases = list_cases(tx, &dataset.dataset_id, run.max_cases as i64).await?;

    // RUNNING
    tx.execute(stmt(
        "UPDATE agent_eval_runs SET state = 'RUNNING', started_utc = NOW(), \
         row_version = row_version + 1 WHERE run_id = $1::uuid",
        vec![run_id.to_string().into()],
    ))
    .await
    .map_err(EnterpriseError::storage)?;

    let mut verdicts: Vec<serde_json::Value> = Vec::new();
    let mut exhausted = false;
    for case in &cases {
        let budget_tokens = run.max_tokens - run.tokens;
        let budget_cost = run.max_cost_micros - run.cost_micros;
        if budget_tokens <= 0 || budget_cost <= 0 {
            exhausted = true;
            break;
        }
        let resp = adapter
            .evaluate(case, &run.model, budget_tokens)
            .await
            .map_err(|e| EnterpriseError::dependency(format!("adapter:{e}")))?;
        run.tokens += resp.tokens.max(0);
        run.cost_micros += resp.cost_micros.max(0);
        let verdict = score_case(case, &resp.answer);
        run.cases_scored += 1;
        if verdict.passed {
            run.cases_passed += 1;
        }
        run.unsupported_claims += verdict.unsupported_claims as i32;
        if verdicts.len() < MAX_EVAL_SUMMARY_CASES {
            verdicts.push(serde_json::json!({
                "case_key": verdict.case_key,
                "passed": verdict.passed,
                "unsupported_claims": verdict.unsupported_claims,
            }));
        }
        if run.tokens >= run.max_tokens || run.cost_micros >= run.max_cost_micros {
            exhausted = true;
            break;
        }
    }

    run.state = if exhausted {
        EvalRunState::BudgetExhausted
    } else {
        EvalRunState::Completed
    };
    run.summary = serde_json::json!({
        "cases": verdicts,
        "cases_scored": run.cases_scored,
        "cases_passed": run.cases_passed,
        "unsupported_claims": run.unsupported_claims,
        "cost_micros": run.cost_micros,
        "tokens": run.tokens,
        "model": run.model,
    });

    tx.execute(stmt(
        "UPDATE agent_eval_runs SET state = $2, cost_micros = $3, tokens = $4, \
         cases_scored = $5, cases_passed = $6, unsupported_claims = $7, \
         summary = $8::jsonb, finished_utc = NOW(), row_version = row_version + 1 \
         WHERE run_id = $1::uuid",
        vec![
            run_id.to_string().into(),
            run.state.as_str().into(),
            run.cost_micros.into(),
            run.tokens.into(),
            run.cases_scored.into(),
            run.cases_passed.into(),
            run.unsupported_claims.into(),
            run.summary.to_string().into(),
        ],
    ))
    .await
    .map_err(EnterpriseError::storage)?;

    let fresh = get_run(tx, &run.entity_id, run_id)
        .await?
        .ok_or_else(|| EnterpriseError::dependency("eval_run_vanished"))?;
    Ok(fresh)
}

/// Cancel a queued/running eval — `agent.eval.run` jobs observe the flag
/// on their next delivery; the row lands CANCELLED when the flag lands
/// before RUNNING.
pub async fn cancel_run(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    run_id: &Uuid,
    expect_version: i64,
) -> Result<EvalRunRow, EnterpriseError> {
    let row = get_run(tx, &ctx.entity_id(), run_id)
        .await?
        .ok_or_else(|| EnterpriseError::not_found("agent_eval_runs", run_id))?;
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
        let _ = queue::request_cancel(tx, job_id).await?;
    }
    tx.execute(stmt(
        "UPDATE agent_eval_runs SET state = 'CANCELLED', finished_utc = NOW(), \
         row_version = row_version + 1 \
         WHERE run_id = $1::uuid AND row_version = $2",
        vec![run_id.to_string().into(), row.row_version.into()],
    ))
    .await
    .map_err(EnterpriseError::storage)?;
    get_run(tx, &ctx.entity_id(), run_id)
        .await?
        .ok_or_else(|| EnterpriseError::dependency("eval_run_vanished"))
}
