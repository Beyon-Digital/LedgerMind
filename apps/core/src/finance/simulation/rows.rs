//! Tenant-local row layer for the `simulation_*` namespace — the only
//! place scenario state is read or written. Nothing in this file names
//! a live financial table for writing; baseline materialization reads
//! `book_journals`/`book_journal_lines` under the manifest's pin and
//! copies the facts into `simulation_baseline_lines`.

use sea_orm::{ConnectionTrait, DatabaseTransaction};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::finance::context::AccountingDate;
use crate::finance::temporal::types::SnapshotManifest;

use super::error::SimulationError;
use super::rowutil::{opt_str, req_decimal, req_i64, req_json, req_str, req_uuid, stmt};
use super::types::*;

// ---------------------------------------------------------------------------
// decoded rows
// ---------------------------------------------------------------------------

/// The `simulation_scenarios` header.
#[derive(Debug, Clone)]
pub struct Scenario {
    pub scenario_id: Uuid,
    pub entity_id: Uuid,
    pub book_id: Uuid,
    pub manifest_id: Uuid,
    pub label: String,
    pub status: String,
    pub assumptions: Value,
    pub limits: SimulationLimits,
    pub source_cutoff: Value,
    pub baseline_materialized: bool,
    pub baseline_line_count: i64,
    pub row_version: i64,
    pub created_by: String,
    pub created_at: String,
}

/// A `simulation_journal_batches` row.
#[derive(Debug, Clone)]
pub struct Batch {
    pub batch_id: Uuid,
    pub scenario_id: Uuid,
    pub ordinal: i32,
    pub description: String,
    pub accounting_date: AccountingDate,
    pub functional_currency: String,
    pub journal_payload: Value,
    pub total_debits: rust_decimal::Decimal,
    pub total_credits: rust_decimal::Decimal,
    pub status: String,
    pub row_version: i64,
    pub created_at: String,
}

/// A `simulation_runs` row.
#[derive(Debug, Clone)]
pub struct Run {
    pub run_id: Uuid,
    pub scenario_id: Uuid,
    pub run_seq: i32,
    pub status: String,
    pub parked_reason: Option<String>,
    pub limits_snapshot: Value,
    pub baseline_line_count: i64,
    pub hypothetical_line_count: i64,
    pub batch_count: i64,
    pub statement_timeout_ms: Option<i64>,
    pub created_at: String,
}

const SCENARIO_COLS: &str = "scenario_id::text AS scenario_id, \
     entity_id::text AS entity_id, book_id::text AS book_id, \
     manifest_id::text AS manifest_id, label, status, \
     assumptions::text AS assumptions, limits::text AS limits, \
     source_cutoff::text AS source_cutoff, baseline_materialized, \
     baseline_line_count, row_version, created_by, created_at::text AS created_at";

const BATCH_COLS: &str = "batch_id::text AS batch_id, \
     scenario_id::text AS scenario_id, ordinal, description, \
     accounting_date::text AS accounting_date, functional_currency, \
     journal_payload::text AS journal_payload, total_debits::text AS total_debits, \
     total_credits::text AS total_credits, status, row_version, \
     created_at::text AS created_at";

const RUN_COLS: &str = "run_id::text AS run_id, \
     scenario_id::text AS scenario_id, run_seq, status, parked_reason, \
     limits_snapshot::text AS limits_snapshot, baseline_line_count, \
     hypothetical_line_count, batch_count, statement_timeout_ms, \
     created_at::text AS created_at";

fn row_to_scenario(r: &sea_orm::QueryResult) -> Result<Scenario, SimulationError> {
    let limits_raw = req_json(r, "limits")?;
    let limits = SimulationLimits::from_json(&limits_raw).map_err(SimulationError::dependency)?;
    Ok(Scenario {
        scenario_id: req_uuid(r, "scenario_id")?,
        entity_id: req_uuid(r, "entity_id")?,
        book_id: req_uuid(r, "book_id")?,
        manifest_id: req_uuid(r, "manifest_id")?,
        label: req_str(r, "label")?,
        status: req_str(r, "status")?,
        assumptions: req_json(r, "assumptions")?,
        limits,
        source_cutoff: req_json(r, "source_cutoff")?,
        baseline_materialized: r
            .try_get::<bool>("", "baseline_materialized")
            .map_err(|e| SimulationError::retryable(format!("decode:{e}")))?,
        baseline_line_count: req_i64(r, "baseline_line_count")?,
        row_version: req_i64(r, "row_version")?,
        created_by: req_str(r, "created_by")?,
        created_at: req_str(r, "created_at")?,
    })
}

fn row_to_batch(r: &sea_orm::QueryResult) -> Result<Batch, SimulationError> {
    Ok(Batch {
        batch_id: req_uuid(r, "batch_id")?,
        scenario_id: req_uuid(r, "scenario_id")?,
        ordinal: r
            .try_get::<i32>("", "ordinal")
            .map_err(|e| SimulationError::retryable(format!("decode:{e}")))?,
        description: req_str(r, "description")?,
        accounting_date: AccountingDate::parse(&req_str(r, "accounting_date")?)
            .map_err(|e| SimulationError::retryable(format!("date_decode:{}", e.reason())))?,
        functional_currency: req_str(r, "functional_currency")?,
        journal_payload: req_json(r, "journal_payload")?,
        total_debits: req_decimal(r, "total_debits")?,
        total_credits: req_decimal(r, "total_credits")?,
        status: req_str(r, "status")?,
        row_version: req_i64(r, "row_version")?,
        created_at: req_str(r, "created_at")?,
    })
}

fn row_to_run(r: &sea_orm::QueryResult) -> Result<Run, SimulationError> {
    Ok(Run {
        run_id: req_uuid(r, "run_id")?,
        scenario_id: req_uuid(r, "scenario_id")?,
        run_seq: r
            .try_get::<i32>("", "run_seq")
            .map_err(|e| SimulationError::retryable(format!("decode:{e}")))?,
        status: req_str(r, "status")?,
        parked_reason: opt_str(r, "parked_reason")?,
        limits_snapshot: req_json(r, "limits_snapshot")?,
        baseline_line_count: req_i64(r, "baseline_line_count")?,
        hypothetical_line_count: req_i64(r, "hypothetical_line_count")?,
        batch_count: req_i64(r, "batch_count")?,
        statement_timeout_ms: r
            .try_get::<Option<i32>>("", "statement_timeout_ms")
            .map_err(|e| SimulationError::retryable(format!("decode:{e}")))?
            .map(|v| v as i64),
        created_at: req_str(r, "created_at")?,
    })
}

// ---------------------------------------------------------------------------
// scenarios
// ---------------------------------------------------------------------------

/// Insert fields for [`insert_scenario`].
pub struct ScenarioInsert {
    pub scenario_id: Uuid,
    pub entity_id: Uuid,
    pub book_id: Uuid,
    pub manifest_id: Uuid,
    pub label: String,
    pub assumptions: Value,
    pub limits: SimulationLimits,
    pub source_cutoff: Value,
    pub created_command_id: Uuid,
    pub created_by: String,
}

/// Insert the scenario header (status OPEN, empty baseline).
pub async fn insert_scenario(
    tx: &DatabaseTransaction,
    s: &ScenarioInsert,
) -> Result<(), SimulationError> {
    tx.execute(stmt(
        "INSERT INTO simulation_scenarios \
         (scenario_id, entity_id, book_id, manifest_id, label, status, \
          assumptions, limits, source_cutoff, disclosure, \
          baseline_materialized, baseline_line_count, \
          created_command_id, created_by) \
         VALUES ($1::uuid, $2::uuid, $3::uuid, $4::uuid, $5, 'OPEN', \
                 $6::jsonb, $7::jsonb, $8::jsonb, $9, FALSE, 0, $10::uuid, $11)",
        vec![
            s.scenario_id.to_string().into(),
            s.entity_id.to_string().into(),
            s.book_id.to_string().into(),
            s.manifest_id.to_string().into(),
            s.label.clone().into(),
            s.assumptions.to_string().into(),
            s.limits.to_json().to_string().into(),
            s.source_cutoff.to_string().into(),
            SCENARIO_DISCLOSURE.into(),
            s.created_command_id.to_string().into(),
            s.created_by.clone().into(),
        ],
    ))
    .await?;
    Ok(())
}

/// Read one scenario (no lock).
pub async fn get_scenario(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    scenario_id: Uuid,
) -> Result<Option<Scenario>, SimulationError> {
    let row = tx
        .query_one(stmt(
            &format!(
                "SELECT {SCENARIO_COLS} FROM simulation_scenarios \
                 WHERE scenario_id = $1::uuid AND entity_id = $2::uuid"
            ),
            vec![scenario_id.to_string().into(), entity_id.to_string().into()],
        ))
        .await?;
    row.map(|r| row_to_scenario(&r)).transpose()
}

/// Read one scenario under `FOR UPDATE` — the caller serializes
/// post/run/apply against the header row.
pub async fn get_scenario_for_update(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    scenario_id: Uuid,
) -> Result<Option<Scenario>, SimulationError> {
    let row = tx
        .query_one(stmt(
            &format!(
                "SELECT {SCENARIO_COLS} FROM simulation_scenarios \
                 WHERE scenario_id = $1::uuid AND entity_id = $2::uuid FOR UPDATE"
            ),
            vec![scenario_id.to_string().into(), entity_id.to_string().into()],
        ))
        .await?;
    row.map(|r| row_to_scenario(&r)).transpose()
}

/// Newest-first scenario page for an entity.
pub async fn list_scenarios(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    limit: i64,
) -> Result<Vec<Scenario>, SimulationError> {
    let rows = tx
        .query_all(stmt(
            &format!(
                "SELECT {SCENARIO_COLS} FROM simulation_scenarios \
                 WHERE entity_id = $1::uuid \
                 ORDER BY created_at DESC, scenario_id DESC LIMIT $2"
            ),
            vec![entity_id.to_string().into(), limit.into()],
        ))
        .await?;
    rows.iter().map(row_to_scenario).collect()
}

/// CAS the header status — returns `false` when `row_version` no longer
/// matches (a concurrent transition won; caller maps to VERSION_CONFLICT).
pub async fn cas_scenario_status(
    tx: &DatabaseTransaction,
    scenario_id: Uuid,
    expected_version: i64,
    new_status: &str,
) -> Result<bool, SimulationError> {
    let res = tx
        .execute(stmt(
            "UPDATE simulation_scenarios \
             SET status = $1, row_version = row_version + 1, updated_at = NOW() \
             WHERE scenario_id = $2::uuid AND row_version = $3",
            vec![
                new_status.to_string().into(),
                scenario_id.to_string().into(),
                expected_version.into(),
            ],
        ))
        .await?;
    Ok(res.rows_affected() == 1)
}

/// Mark the baseline materialized with its line count (same CAS).
pub async fn set_baseline_materialized(
    tx: &DatabaseTransaction,
    scenario_id: Uuid,
    expected_version: i64,
    line_count: i64,
) -> Result<bool, SimulationError> {
    let res = tx
        .execute(stmt(
            "UPDATE simulation_scenarios \
             SET baseline_materialized = TRUE, baseline_line_count = $1, \
                 row_version = row_version + 1, updated_at = NOW() \
             WHERE scenario_id = $2::uuid AND row_version = $3",
            vec![
                line_count.into(),
                scenario_id.to_string().into(),
                expected_version.into(),
            ],
        ))
        .await?;
    Ok(res.rows_affected() == 1)
}

// ---------------------------------------------------------------------------
// hypothetical batches + lines
// ---------------------------------------------------------------------------

/// Next batch ordinal inside a scenario (1-based).
pub async fn next_batch_ordinal(
    tx: &DatabaseTransaction,
    scenario_id: Uuid,
) -> Result<i32, SimulationError> {
    let row = tx
        .query_one(stmt(
            "SELECT COALESCE(MAX(ordinal), 0) + 1 AS n FROM simulation_journal_batches \
             WHERE scenario_id = $1::uuid",
            vec![scenario_id.to_string().into()],
        ))
        .await?
        .ok_or_else(|| SimulationError::dependency("batch_ordinal_read"))?;
    row.try_get::<i32>("", "n")
        .map_err(|e| SimulationError::retryable(format!("decode:{e}")))
}

/// Insert fields for [`insert_batch`].
pub struct BatchInsert {
    pub batch_id: Uuid,
    pub scenario_id: Uuid,
    pub entity_id: Uuid,
    pub book_id: Uuid,
    pub ordinal: i32,
    pub description: String,
    pub accounting_date: AccountingDate,
    pub functional_currency: String,
    pub journal_payload: Value,
    pub total_debits: rust_decimal::Decimal,
    pub total_credits: rust_decimal::Decimal,
    pub line_count: i32,
    pub created_command_id: Uuid,
    pub created_by: String,
}

/// Insert the validated hypothetical batch header.
pub async fn insert_batch(
    tx: &DatabaseTransaction,
    b: &BatchInsert,
) -> Result<(), SimulationError> {
    tx.execute(stmt(
        "INSERT INTO simulation_journal_batches \
         (batch_id, scenario_id, entity_id, book_id, ordinal, description, \
          accounting_date, functional_currency, journal_payload, \
          total_debits, total_credits, line_count, status, disclosure, \
          created_command_id, created_by) \
         VALUES ($1::uuid, $2::uuid, $3::uuid, $4::uuid, $5, $6, $7::date, $8, \
                 $9::jsonb, $10::numeric, $11::numeric, $12, 'HYPOTHETICAL', $13, \
                 $14::uuid, $15)",
        vec![
            b.batch_id.to_string().into(),
            b.scenario_id.to_string().into(),
            b.entity_id.to_string().into(),
            b.book_id.to_string().into(),
            b.ordinal.into(),
            b.description.clone().into(),
            b.accounting_date.to_db_string().into(),
            b.functional_currency.clone().into(),
            b.journal_payload.to_string().into(),
            b.total_debits.to_string().into(),
            b.total_credits.to_string().into(),
            b.line_count.into(),
            SCENARIO_DISCLOSURE.into(),
            b.created_command_id.to_string().into(),
            b.created_by.clone().into(),
        ],
    ))
    .await?;
    Ok(())
}

/// One validated hypothetical line ready to insert.
pub struct LineInsert {
    pub line_id: Uuid,
    pub batch_id: Uuid,
    pub scenario_id: Uuid,
    pub book_id: Uuid,
    pub ordinal: i32,
    pub account_id: Uuid,
    pub account_number: String,
    pub accounting_date: AccountingDate,
    pub debit_amount: String,
    pub credit_amount: String,
    pub currency: String,
    pub functional_debit: String,
    pub functional_credit: String,
    pub functional_currency: String,
    pub dimension_set_id: Option<Uuid>,
    pub tax_snapshot: Option<Value>,
}

/// Insert one validated hypothetical line.
pub async fn insert_line(tx: &DatabaseTransaction, l: &LineInsert) -> Result<(), SimulationError> {
    tx.execute(stmt(
        "INSERT INTO simulation_journal_lines \
         (line_id, batch_id, scenario_id, book_id, ordinal, account_id, \
          account_number, accounting_date, debit_amount, credit_amount, \
          currency, functional_debit, functional_credit, functional_currency, \
          dimension_set_id, tax_snapshot) \
         VALUES ($1::uuid, $2::uuid, $3::uuid, $4::uuid, $5, $6::uuid, $7, \
                 $8::date, $9::numeric, $10::numeric, $11, \
                 $12::numeric, $13::numeric, $14, $15::uuid, $16::jsonb)",
        vec![
            l.line_id.to_string().into(),
            l.batch_id.to_string().into(),
            l.scenario_id.to_string().into(),
            l.book_id.to_string().into(),
            l.ordinal.into(),
            l.account_id.to_string().into(),
            l.account_number.clone().into(),
            l.accounting_date.to_db_string().into(),
            l.debit_amount.clone().into(),
            l.credit_amount.clone().into(),
            l.currency.clone().into(),
            l.functional_debit.clone().into(),
            l.functional_credit.clone().into(),
            l.functional_currency.clone().into(),
            l.dimension_set_id.map(|u| u.to_string()).into(),
            match &l.tax_snapshot {
                Some(v) => sea_orm::Value::Json(Some(Box::new(v.clone()))),
                None => sea_orm::Value::Json(None),
            },
        ],
    ))
    .await?;
    Ok(())
}

/// Batches of a scenario in ordinal order.
pub async fn list_batches(
    tx: &DatabaseTransaction,
    scenario_id: Uuid,
) -> Result<Vec<Batch>, SimulationError> {
    let rows = tx
        .query_all(stmt(
            &format!(
                "SELECT {BATCH_COLS} FROM simulation_journal_batches \
                 WHERE scenario_id = $1::uuid ORDER BY ordinal"
            ),
            vec![scenario_id.to_string().into()],
        ))
        .await?;
    rows.iter().map(row_to_batch).collect()
}

/// Count of hypothetical lines across a scenario's batches.
pub async fn count_hypothetical_lines(
    tx: &DatabaseTransaction,
    scenario_id: Uuid,
) -> Result<i64, SimulationError> {
    count_where(
        tx,
        "SELECT COUNT(*)::bigint AS n FROM simulation_journal_lines WHERE scenario_id = $1::uuid",
        vec![scenario_id.to_string().into()],
    )
    .await
}

/// CAS a batch's status — used by promotion (HYPOTHETICAL → PROMOTED).
pub async fn cas_batch_status(
    tx: &DatabaseTransaction,
    batch_id: Uuid,
    expected_version: i64,
    new_status: &str,
) -> Result<bool, SimulationError> {
    let res = tx
        .execute(stmt(
            "UPDATE simulation_journal_batches \
             SET status = $1, row_version = row_version + 1 \
             WHERE batch_id = $2::uuid AND row_version = $3",
            vec![
                new_status.to_string().into(),
                batch_id.to_string().into(),
                expected_version.into(),
            ],
        ))
        .await?;
    Ok(res.rows_affected() == 1)
}

// ---------------------------------------------------------------------------
// baseline lines
// ---------------------------------------------------------------------------

/// Insert a materialized pinned fact.
pub async fn insert_baseline_line(
    tx: &DatabaseTransaction,
    l: &BaselineInsert,
) -> Result<(), SimulationError> {
    tx.execute(stmt(
        "INSERT INTO simulation_baseline_lines \
         (baseline_line_id, scenario_id, book_id, source_journal_id, \
          source_head_seq, source_line_id, ordinal, account_id, account_number, \
          accounting_date, debit_amount, credit_amount, currency, \
          functional_debit, functional_credit, functional_currency) \
         VALUES ($1::uuid, $2::uuid, $3::uuid, $4::uuid, $5, $6::uuid, $7, \
                 $8::uuid, $9, $10::date, $11::numeric, $12::numeric, $13, \
                 $14::numeric, $15::numeric, $16) \
         ON CONFLICT (scenario_id, source_line_id) DO NOTHING",
        vec![
            l.baseline_line_id.to_string().into(),
            l.scenario_id.to_string().into(),
            l.book_id.to_string().into(),
            l.source_journal_id.to_string().into(),
            l.source_head_seq.into(),
            l.source_line_id.to_string().into(),
            l.ordinal.into(),
            l.account_id.to_string().into(),
            l.account_number.clone().into(),
            l.accounting_date.clone().into(),
            l.debit_amount.clone().into(),
            l.credit_amount.clone().into(),
            l.currency.clone().into(),
            l.functional_debit.clone().into(),
            l.functional_credit.clone().into(),
            l.functional_currency.clone().into(),
        ],
    ))
    .await?;
    Ok(())
}

/// One baseline fact fetched under the pin.
pub struct BaselineInsert {
    pub baseline_line_id: Uuid,
    pub scenario_id: Uuid,
    pub book_id: Uuid,
    pub source_journal_id: Uuid,
    pub source_head_seq: i64,
    pub source_line_id: Uuid,
    pub ordinal: i32,
    pub account_id: Uuid,
    pub account_number: String,
    pub accounting_date: String,
    pub debit_amount: String,
    pub credit_amount: String,
    pub currency: String,
    pub functional_debit: String,
    pub functional_credit: String,
    pub functional_currency: String,
}

/// Count of materialized baseline lines.
#[allow(dead_code)]
pub async fn count_baseline_lines(
    tx: &DatabaseTransaction,
    scenario_id: Uuid,
) -> Result<i64, SimulationError> {
    count_where(
        tx,
        "SELECT COUNT(*)::bigint AS n FROM simulation_baseline_lines WHERE scenario_id = $1::uuid",
        vec![scenario_id.to_string().into()],
    )
    .await
}

// ---------------------------------------------------------------------------
// runs + diff reports + proposals
// ---------------------------------------------------------------------------

/// Insert fields for [`insert_run`].
pub struct RunInsert {
    pub run_id: Uuid,
    pub scenario_id: Uuid,
    pub run_seq: i32,
    pub status: String,
    pub parked_reason: Option<String>,
    pub limits_snapshot: Value,
    pub baseline_line_count: i64,
    pub hypothetical_line_count: i64,
    pub batch_count: i64,
    pub statement_timeout_ms: Option<i64>,
    pub assumptions: Value,
    pub source_cutoff: Value,
    pub created_command_id: Uuid,
    pub created_by: String,
}

/// Insert the terminal run row (COMPLETED or PARKED — never RUNNING:
/// the row lands once when the outcome is known).
pub async fn insert_run(tx: &DatabaseTransaction, r: &RunInsert) -> Result<(), SimulationError> {
    tx.execute(stmt(
        "INSERT INTO simulation_runs \
         (run_id, scenario_id, run_seq, status, parked_reason, limits_snapshot, \
          baseline_line_count, hypothetical_line_count, batch_count, \
          statement_timeout_ms, assumptions, source_cutoff, disclosure, \
          created_command_id, created_by) \
         VALUES ($1::uuid, $2::uuid, $3, $4, $5, $6::jsonb, $7, $8, $9, $10, \
                 $11::jsonb, $12::jsonb, $13, $14::uuid, $15)",
        vec![
            r.run_id.to_string().into(),
            r.scenario_id.to_string().into(),
            r.run_seq.into(),
            r.status.clone().into(),
            r.parked_reason.clone().into(),
            r.limits_snapshot.to_string().into(),
            r.baseline_line_count.into(),
            r.hypothetical_line_count.into(),
            r.batch_count.into(),
            r.statement_timeout_ms.map(|v| v as i32).into(),
            r.assumptions.to_string().into(),
            r.source_cutoff.to_string().into(),
            SCENARIO_DISCLOSURE.into(),
            r.created_command_id.to_string().into(),
            r.created_by.clone().into(),
        ],
    ))
    .await?;
    Ok(())
}

/// Next run sequence number inside a scenario (1-based).
pub async fn next_run_seq(
    tx: &DatabaseTransaction,
    scenario_id: Uuid,
) -> Result<i32, SimulationError> {
    let row = tx
        .query_one(stmt(
            "SELECT COALESCE(MAX(run_seq), 0) + 1 AS n FROM simulation_runs \
             WHERE scenario_id = $1::uuid",
            vec![scenario_id.to_string().into()],
        ))
        .await?
        .ok_or_else(|| SimulationError::dependency("run_seq_read"))?;
    row.try_get::<i32>("", "n")
        .map_err(|e| SimulationError::retryable(format!("decode:{e}")))
}

/// Read one run.
#[allow(dead_code)]
pub async fn get_run(
    tx: &DatabaseTransaction,
    scenario_id: Uuid,
    run_id: Uuid,
) -> Result<Option<Run>, SimulationError> {
    let row = tx
        .query_one(stmt(
            &format!(
                "SELECT {RUN_COLS} FROM simulation_runs \
                 WHERE run_id = $1::uuid AND scenario_id = $2::uuid"
            ),
            vec![run_id.to_string().into(), scenario_id.to_string().into()],
        ))
        .await?;
    row.map(|r| row_to_run(&r)).transpose()
}

/// The latest run (by sequence) for a scenario.
pub async fn latest_run(
    tx: &DatabaseTransaction,
    scenario_id: Uuid,
) -> Result<Option<Run>, SimulationError> {
    let row = tx
        .query_one(stmt(
            &format!(
                "SELECT {RUN_COLS} FROM simulation_runs \
                 WHERE scenario_id = $1::uuid ORDER BY run_seq DESC LIMIT 1"
            ),
            vec![scenario_id.to_string().into()],
        ))
        .await?;
    row.map(|r| row_to_run(&r)).transpose()
}

/// Newest-first run page.
pub async fn list_runs(
    tx: &DatabaseTransaction,
    scenario_id: Uuid,
    limit: i64,
) -> Result<Vec<Run>, SimulationError> {
    let rows = tx
        .query_all(stmt(
            &format!(
                "SELECT {RUN_COLS} FROM simulation_runs \
                 WHERE scenario_id = $1::uuid \
                 ORDER BY run_seq DESC LIMIT $2"
            ),
            vec![scenario_id.to_string().into(), limit.into()],
        ))
        .await?;
    rows.iter().map(row_to_run).collect()
}

/// Insert a completed run's diff report.
pub async fn insert_diff_report(
    tx: &DatabaseTransaction,
    report_id: Uuid,
    run_id: Uuid,
    scenario_id: Uuid,
    diff: &Value,
    assumptions: &Value,
    source_cutoff: &Value,
) -> Result<(), SimulationError> {
    tx.execute(stmt(
        "INSERT INTO simulation_diff_reports \
         (report_id, run_id, scenario_id, diff, assumptions, source_cutoff, disclosure) \
         VALUES ($1::uuid, $2::uuid, $3::uuid, $4::jsonb, $5::jsonb, $6::jsonb, $7)",
        vec![
            report_id.to_string().into(),
            run_id.to_string().into(),
            scenario_id.to_string().into(),
            diff.to_string().into(),
            assumptions.to_string().into(),
            source_cutoff.to_string().into(),
            SCENARIO_DISCLOSURE.into(),
        ],
    ))
    .await?;
    Ok(())
}

/// Read a run's diff report (raw row → JSON for the read perimeter).
pub async fn get_diff_report(
    tx: &DatabaseTransaction,
    scenario_id: Uuid,
    run_id: Uuid,
) -> Result<Option<Value>, SimulationError> {
    let row = tx
        .query_one(stmt(
            "SELECT report_id::text AS report_id, run_id::text AS run_id, \
             scenario_id::text AS scenario_id, diff::text AS diff, \
             assumptions::text AS assumptions, source_cutoff::text AS source_cutoff, \
             disclosure, created_at::text AS created_at \
             FROM simulation_diff_reports \
             WHERE scenario_id = $1::uuid AND run_id = $2::uuid",
            vec![scenario_id.to_string().into(), run_id.to_string().into()],
        ))
        .await?;
    row.map(|r| -> Result<Value, SimulationError> {
        Ok(json!({
            "report_id": req_str(&r, "report_id")?,
            "run_id": req_str(&r, "run_id")?,
            "scenario_id": req_str(&r, "scenario_id")?,
            "diff": req_json(&r, "diff")?,
            "assumptions": req_json(&r, "assumptions")?,
            "source_cutoff": req_json(&r, "source_cutoff")?,
            "disclosure": req_str(&r, "disclosure")?,
            "created_at": req_str(&r, "created_at")?,
        }))
    })
    .transpose()
}

/// Insert a promotion record (hypothetical batch → P10 approval).
pub async fn insert_proposal(
    tx: &DatabaseTransaction,
    p: &ProposalInsert,
) -> Result<(), SimulationError> {
    tx.execute(stmt(
        "INSERT INTO simulation_proposals \
         (proposal_id, scenario_id, batch_id, run_id, approval_id, \
          operation, contract_version, bound_digest, payload, disclosure, \
          created_command_id) \
         VALUES ($1::uuid, $2::uuid, $3::uuid, $4::uuid, $5::uuid, $6, $7, $8, \
                 $9::jsonb, $10, $11::uuid)",
        vec![
            p.proposal_id.to_string().into(),
            p.scenario_id.to_string().into(),
            p.batch_id.to_string().into(),
            p.run_id.map(|u| u.to_string()).into(),
            p.approval_id.to_string().into(),
            p.operation.clone().into(),
            p.contract_version.into(),
            p.bound_digest.clone().into(),
            p.payload.to_string().into(),
            SCENARIO_DISCLOSURE.into(),
            p.created_command_id.to_string().into(),
        ],
    ))
    .await?;
    Ok(())
}

/// Insert fields for [`insert_proposal`].
pub struct ProposalInsert {
    pub proposal_id: Uuid,
    pub scenario_id: Uuid,
    pub batch_id: Uuid,
    pub run_id: Option<Uuid>,
    pub approval_id: Uuid,
    pub operation: String,
    pub contract_version: i32,
    pub bound_digest: String,
    pub payload: Value,
    pub created_command_id: Uuid,
}

/// Newest-first proposal page for a scenario.
pub async fn list_proposals(
    tx: &DatabaseTransaction,
    scenario_id: Uuid,
    limit: i64,
) -> Result<Vec<Value>, SimulationError> {
    let rows = tx
        .query_all(stmt(
            "SELECT proposal_id::text AS proposal_id, scenario_id::text AS scenario_id, \
             batch_id::text AS batch_id, run_id::text AS run_id, \
             approval_id::text AS approval_id, operation, contract_version, \
             bound_digest, payload::text AS payload, disclosure, \
             created_at::text AS created_at \
             FROM simulation_proposals WHERE scenario_id = $1::uuid \
             ORDER BY created_at DESC, proposal_id DESC LIMIT $2",
            vec![scenario_id.to_string().into(), limit.into()],
        ))
        .await?;
    rows.iter()
        .map(|r| -> Result<Value, SimulationError> {
            Ok(json!({
                "proposal_id": req_str(r, "proposal_id")?,
                "scenario_id": req_str(r, "scenario_id")?,
                "batch_id": req_str(r, "batch_id")?,
                "run_id": opt_str(r, "run_id")?,
                "approval_id": req_str(r, "approval_id")?,
                "operation": req_str(r, "operation")?,
                "contract_version": r
                    .try_get::<i32>("", "contract_version")
                    .map_err(|e| SimulationError::retryable(format!("decode:{e}")))?,
                "bound_digest": req_str(r, "bound_digest")?,
                "payload": req_json(r, "payload")?,
                "disclosure": req_str(r, "disclosure")?,
                "created_at": req_str(r, "created_at")?,
            }))
        })
        .collect()
}

// ---------------------------------------------------------------------------
// shared helpers
// ---------------------------------------------------------------------------

async fn count_where(
    tx: &DatabaseTransaction,
    sql: &str,
    params: Vec<sea_orm::Value>,
) -> Result<i64, SimulationError> {
    let row = tx
        .query_one(stmt(sql, params))
        .await?
        .ok_or_else(|| SimulationError::dependency("count_read"))?;
    row.try_get::<i64>("", "n")
        .map_err(|e| SimulationError::retryable(format!("decode:{e}")))
}

/// Render a scenario row for the read perimeter — the complete header
/// including the disclosed basis.
pub fn scenario_json(s: &Scenario) -> Value {
    json!({
        "scenario_id": s.scenario_id.to_string(),
        "entity_id": s.entity_id.to_string(),
        "book_id": s.book_id.to_string(),
        "manifest_id": s.manifest_id.to_string(),
        "label": s.label,
        "status": s.status,
        "assumptions": s.assumptions,
        "limits": s.limits.to_json(),
        "source_cutoff": s.source_cutoff,
        "disclosure": SCENARIO_DISCLOSURE,
        "baseline_materialized": s.baseline_materialized,
        "baseline_line_count": s.baseline_line_count,
        "row_version": s.row_version,
        "created_by": s.created_by,
        "created_at": s.created_at,
    })
}

/// Render a batch row for the read perimeter.
pub fn batch_json(b: &Batch) -> Value {
    use crate::render::format_money;
    json!({
        "batch_id": b.batch_id.to_string(),
        "scenario_id": b.scenario_id.to_string(),
        "ordinal": b.ordinal,
        "description": b.description,
        "accounting_date": b.accounting_date.to_db_string(),
        "functional_currency": b.functional_currency,
        "journal_payload": b.journal_payload,
        "total_debits": format_money(&b.total_debits),
        "total_credits": format_money(&b.total_credits),
        "status": b.status,
        "disclosure": SCENARIO_DISCLOSURE,
        "created_at": b.created_at,
    })
}

/// Render a run row for the read perimeter.
pub fn run_json(r: &Run) -> Value {
    json!({
        "run_id": r.run_id.to_string(),
        "scenario_id": r.scenario_id.to_string(),
        "run_seq": r.run_seq,
        "status": r.status,
        "parked_reason": r.parked_reason,
        "limits_snapshot": r.limits_snapshot,
        "baseline_line_count": r.baseline_line_count,
        "hypothetical_line_count": r.hypothetical_line_count,
        "batch_count": r.batch_count,
        "statement_timeout_ms": r.statement_timeout_ms,
        "disclosure": SCENARIO_DISCLOSURE,
        "created_at": r.created_at,
    })
}

/// The disclosed source-cutoff block recorded on the scenario (and
/// echoed onto every run/report/proposal JSON): the manifest's own pin.
pub fn source_cutoff_json(m: &SnapshotManifest) -> Value {
    json!({
        "manifest_id": m.manifest_id.to_string(),
        "report_kind": m.report_kind,
        "accounting_cutoff": m.accounting_cutoff.format("%Y-%m-%d").to_string(),
        "window_from": m.window_from.map(|d| d.format("%Y-%m-%d").to_string()),
        "recorded_at": m.recorded_at.to_rfc3339(),
        "recorded_heads": m.heads_json(),
        "pg_snapshot": m.pg_snapshot,
        "content_digest": m.content_digest,
        "policy_versions": m.policy_versions.clone(),
    })
}
