//! Row-level persistence for treasury tables — parameter-bound only,
//! schema comes from the tenant search_path (never interpolated).

use sea_orm::{ConnectionTrait, DatabaseTransaction};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::render::format_money;

use super::error::TreasuryError;
use super::rowutil as ru;
use super::types::*;

/// Latest revision rows of every declared cash key for (entity, book),
/// snapshot-bound (`visibility_bound` on the append-only revision rows).
pub async fn current_cash_accounts(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    book_id: Uuid,
    snap_sql: Option<(String, Vec<sea_orm::Value>)>,
) -> Result<Vec<CashAccountRow>, TreasuryError> {
    let (vis, mut params) = match snap_sql {
        Some((v, p)) => (format!("AND {v}"), p),
        None => (String::new(), vec![]),
    };
    let sql = format!(
        "SELECT DISTINCT ON (a.cash_key) \
           a.cash_account_id::text AS cash_account_id, a.cash_key, a.revision, \
           a.supersedes::text AS supersedes, a.account_id::text AS account_id, \
           a.bank_account_id::text AS bank_account_id, a.role, a.currency, \
           a.restricted_amount::text AS restricted_amount, a.restricted_reason, \
           a.status, a.created_by, a.created_at::text AS created_at \
         FROM treasury_cash_accounts a \
         WHERE a.entity_id = $1 AND a.book_id = $2 {vis} \
         ORDER BY a.cash_key, a.revision DESC"
    );
    let mut all = vec![entity_id.into(), book_id.into()];
    all.append(&mut params);
    let rows = tx
        .query_all(ru::stmt(&sql, all))
        .await
        .map_err(TreasuryError::storage)?;
    rows.iter().map(row_to_cash_account).collect()
}

fn row_to_cash_account(r: &sea_orm::QueryResult) -> Result<CashAccountRow, TreasuryError> {
    Ok(CashAccountRow {
        cash_account_id: ru::req_uuid(r, "cash_account_id")?,
        entity_id: Uuid::nil(),
        book_id: Uuid::nil(),
        cash_key: ru::req_str(r, "cash_key")?,
        revision: ru::req_i32(r, "revision")?,
        supersedes: ru::opt_uuid(r, "supersedes")?,
        account_id: ru::req_uuid(r, "account_id")?,
        bank_account_id: ru::opt_uuid(r, "bank_account_id")?,
        role: ru::req_str(r, "role")?,
        currency: ru::req_str(r, "currency")?,
        restricted_amount: ru::req_decimal(r, "restricted_amount")?,
        restricted_reason: ru::opt_str(r, "restricted_reason")?,
        status: ru::req_str(r, "status")?,
        created_by: ru::req_str(r, "created_by")?,
        created_at: {
            let v = ru::req_ts(r, "created_at")?;
            ru::parse_ts(&v)
                .ok_or_else(|| TreasuryError::retryable(format!("decode_ts:created_at:{v}")))?
        },
    })
}

/// Max revision + current row id for a cash key ((0,None) when
/// undeclared) — the supersession edge the next revision inserts.
pub async fn cash_key_revision(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    book_id: Uuid,
    cash_key: &str,
) -> Result<(i32, Option<Uuid>), TreasuryError> {
    let row = tx
        .query_one(ru::stmt(
            "SELECT a.revision, a.cash_account_id::text AS cash_account_id \
             FROM treasury_cash_accounts a \
             WHERE a.entity_id = $1 AND a.book_id = $2 AND a.cash_key = $3 \
             ORDER BY a.revision DESC LIMIT 1",
            vec![entity_id.into(), book_id.into(), cash_key.into()],
        ))
        .await
        .map_err(TreasuryError::storage)?;
    match row {
        Some(r) => Ok((
            ru::req_i32(&r, "revision")?,
            ru::opt_uuid(&r, "cash_account_id")?,
        )),
        None => Ok((0, None)),
    }
}

/// Is `account_id` claimed by another ACTIVE cash key in this book?
/// (Double-declaring one chart account would double-count confirmed cash.)
pub async fn account_claimed_by_other_key(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    book_id: Uuid,
    account_id: Uuid,
    cash_key: &str,
) -> Result<bool, TreasuryError> {
    let v = ru::query_value(
        tx,
        "SELECT 1::text AS v FROM ( \
           SELECT DISTINCT ON (cash_key) cash_key, status, account_id \
           FROM treasury_cash_accounts \
           WHERE entity_id = $1 AND book_id = $2 \
           ORDER BY cash_key, revision DESC \
         ) cur \
         WHERE cur.account_id = $3 AND cur.cash_key <> $4 AND cur.status = 'ACTIVE' \
         LIMIT 1",
        vec![
            entity_id.into(),
            book_id.into(),
            account_id.into(),
            cash_key.into(),
        ],
    )
    .await?;
    Ok(v.is_some())
}

pub async fn insert_cash_account(
    tx: &DatabaseTransaction,
    row: &CashAccountRow,
    command_id: Uuid,
) -> Result<(), TreasuryError> {
    tx.execute(ru::stmt(
        "INSERT INTO treasury_cash_accounts \
         (cash_account_id, entity_id, book_id, cash_key, revision, supersedes, \
          account_id, bank_account_id, role, currency, restricted_amount, \
          restricted_reason, status, created_command_id, created_by) \
         VALUES ($1::uuid, $2::uuid, $3::uuid, $4, $5, $6::uuid, $7::uuid, \
          $8::uuid, $9, $10, $11::numeric, $12, $13, $14::uuid, $15)",
        vec![
            row.cash_account_id.to_string().into(),
            row.entity_id.to_string().into(),
            row.book_id.to_string().into(),
            row.cash_key.clone().into(),
            row.revision.into(),
            row.supersedes.map(|u| u.to_string()).into(),
            row.account_id.to_string().into(),
            row.bank_account_id.map(|u| u.to_string()).into(),
            row.role.clone().into(),
            row.currency.clone().into(),
            format_money(&row.restricted_amount).into(),
            row.restricted_reason.clone().into(),
            row.status.clone().into(),
            command_id.to_string().into(),
            row.created_by.clone().into(),
        ],
    ))
    .await
    .map_err(TreasuryError::storage)?;
    Ok(())
}

/// Latest revision rows for all registered assumptions (status kept — a
/// withdrawn assumption still lands on the manifest as WITHDRAWN).
pub async fn current_assumptions(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    book_id: Uuid,
    snap_sql: Option<(String, Vec<sea_orm::Value>)>,
) -> Result<Vec<AssumptionRow>, TreasuryError> {
    let (vis, mut params) = match snap_sql {
        Some((v, p)) => (format!("AND {v}"), p),
        None => (String::new(), vec![]),
    };
    let sql = format!(
        "SELECT DISTINCT ON (a.assumption_id) \
           a.assumption_id::text AS assumption_id, a.revision, \
           a.entity_id::text AS entity_id, a.book_id::text AS book_id, a.kind, \
           a.amount::text AS amount, a.currency, a.expected_date::text AS expected_date, \
           a.source_label, a.source_as_of::text AS source_as_of, \
           a.party_id::text AS party_id, a.note, a.status, a.created_by, \
           a.created_at::text AS created_at \
         FROM treasury_assumptions a \
         WHERE a.entity_id = $1 AND a.book_id = $2 {vis} \
         ORDER BY a.assumption_id, a.revision DESC"
    );
    let mut all = vec![entity_id.into(), book_id.into()];
    all.append(&mut params);
    let rows = tx
        .query_all(ru::stmt(&sql, all))
        .await
        .map_err(TreasuryError::storage)?;
    rows.iter().map(row_to_assumption).collect()
}

fn row_to_assumption(r: &sea_orm::QueryResult) -> Result<AssumptionRow, TreasuryError> {
    Ok(AssumptionRow {
        assumption_id: ru::req_uuid(r, "assumption_id")?,
        revision: ru::req_i32(r, "revision")?,
        entity_id: ru::req_uuid(r, "entity_id")?,
        book_id: ru::req_uuid(r, "book_id")?,
        kind: ru::req_str(r, "kind")?,
        amount: ru::req_decimal(r, "amount")?,
        currency: ru::req_str(r, "currency")?,
        expected_date: ru::req_date(r, "expected_date")?,
        source_label: ru::req_str(r, "source_label")?,
        source_as_of: ru::req_date(r, "source_as_of")?,
        party_id: ru::opt_uuid(r, "party_id")?,
        note: ru::opt_str(r, "note")?,
        status: ru::req_str(r, "status")?,
        created_by: ru::req_str(r, "created_by")?,
        created_at: {
            let v = ru::req_ts(r, "created_at")?;
            ru::parse_ts(&v)
                .ok_or_else(|| TreasuryError::retryable(format!("decode_ts:created_at:{v}")))?
        },
    })
}

/// Latest revision of one assumption.
pub async fn get_assumption(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    assumption_id: Uuid,
) -> Result<Option<AssumptionRow>, TreasuryError> {
    let rows = tx
        .query_all(ru::stmt(
            "SELECT assumption_id::text AS assumption_id, revision, \
             entity_id::text AS entity_id, book_id::text AS book_id, kind, \
             amount::text AS amount, currency, expected_date::text AS expected_date, \
             source_label, source_as_of::text AS source_as_of, \
             party_id::text AS party_id, note, status, created_by, \
             created_at::text AS created_at \
             FROM treasury_assumptions \
             WHERE entity_id = $1 AND assumption_id = $2 \
             ORDER BY revision DESC LIMIT 1",
            vec![entity_id.into(), assumption_id.into()],
        ))
        .await
        .map_err(TreasuryError::storage)?;
    rows.first().map(row_to_assumption).transpose()
}

pub async fn insert_assumption(
    tx: &DatabaseTransaction,
    row: &AssumptionRow,
    command_id: Uuid,
) -> Result<(), TreasuryError> {
    tx.execute(ru::stmt(
        "INSERT INTO treasury_assumptions \
         (assumption_id, revision, entity_id, book_id, kind, amount, currency, \
          expected_date, source_label, source_as_of, party_id, note, status, \
          created_command_id, created_by) \
         VALUES ($1::uuid, $2, $3::uuid, $4::uuid, $5, $6::numeric, $7, \
          $8::date, $9, $10::date, $11::uuid, $12, $13, $14::uuid, $15)",
        vec![
            row.assumption_id.to_string().into(),
            row.revision.into(),
            row.entity_id.to_string().into(),
            row.book_id.to_string().into(),
            row.kind.clone().into(),
            format_money(&row.amount).into(),
            row.currency.clone().into(),
            row.expected_date.clone().into(),
            row.source_label.clone().into(),
            row.source_as_of.clone().into(),
            row.party_id.map(|u| u.to_string()).into(),
            row.note.clone().into(),
            row.status.clone().into(),
            command_id.to_string().into(),
            row.created_by.clone().into(),
        ],
    ))
    .await
    .map_err(TreasuryError::storage)?;
    Ok(())
}

// ---------------------------------------------------------------------------
// forecast artifacts
// ---------------------------------------------------------------------------

pub struct ForecastRunInsert {
    pub forecast_run_id: Uuid,
    pub entity_id: Uuid,
    pub book_id: Uuid,
    pub as_of: String,
    pub horizon_weeks: i32,
    pub functional_currency: String,
    pub read_at: String,
    pub snapshot: String,
    pub source_max_age_secs: i64,
    pub inputs_digest: String,
    pub projection_digest: String,
    pub inputs_manifest: Value,
    pub source_manifest: Value,
    pub assumptions: Value,
    pub fx_provenance: Value,
    pub unconverted: Value,
    pub confidence: Value,
    pub opening: Value,
    pub stale_sources: bool,
    pub notes: Option<String>,
    pub command_id: Uuid,
}

pub async fn insert_forecast_run(
    tx: &DatabaseTransaction,
    r: &ForecastRunInsert,
) -> Result<(), TreasuryError> {
    tx.execute(ru::stmt(
        "INSERT INTO treasury_forecast_runs \
         (forecast_run_id, entity_id, book_id, forecast_kind, as_of, \
          horizon_weeks, functional_currency, read_at, snapshot, \
          source_max_age_secs, inputs_digest, projection_digest, \
          inputs_manifest, source_manifest, assumptions, fx_provenance, \
          unconverted, confidence, opening, stale_sources, notes, \
          created_command_id) \
         VALUES ($1::uuid, $2::uuid, $3::uuid, 'DETERMINISTIC_13W', $4::date, \
          $5, $6, $7::timestamptz, $8, $9, $10, $11, $12::jsonb, $13::jsonb, \
          $14::jsonb, $15::jsonb, $16::jsonb, $17::jsonb, $18::jsonb, $19, \
          $20, $21::uuid)",
        vec![
            r.forecast_run_id.to_string().into(),
            r.entity_id.to_string().into(),
            r.book_id.to_string().into(),
            r.as_of.clone().into(),
            r.horizon_weeks.into(),
            r.functional_currency.clone().into(),
            r.read_at.clone().into(),
            r.snapshot.clone().into(),
            r.source_max_age_secs.into(),
            r.inputs_digest.clone().into(),
            r.projection_digest.clone().into(),
            r.inputs_manifest.to_string().into(),
            r.source_manifest.to_string().into(),
            r.assumptions.to_string().into(),
            r.fx_provenance.to_string().into(),
            r.unconverted.to_string().into(),
            r.confidence.to_string().into(),
            r.opening.to_string().into(),
            r.stale_sources.into(),
            r.notes.clone().into(),
            r.command_id.to_string().into(),
        ],
    ))
    .await
    .map_err(TreasuryError::storage)?;
    Ok(())
}

pub async fn insert_forecast_line(
    tx: &DatabaseTransaction,
    run_id: Uuid,
    entity_id: Uuid,
    line: &ProjectionLine,
) -> Result<(), TreasuryError> {
    tx.execute(ru::stmt(
        "INSERT INTO treasury_forecast_lines \
         (line_id, forecast_run_id, entity_id, week_index, week_start, \
          week_end, measure, amount, currency, source_count, detail) \
         VALUES ($1::uuid, $2::uuid, $3::uuid, $4, $5::date, $6::date, $7, \
          $8::numeric, $9, $10, $11::jsonb)",
        vec![
            super::digest::forecast_line_identity(&run_id, line.week_index, line.measure)
                .to_string()
                .into(),
            run_id.to_string().into(),
            entity_id.to_string().into(),
            line.week_index.into(),
            line.week_start.to_string().into(),
            line.week_end.to_string().into(),
            line.measure.into(),
            format_money(&line.amount).into(),
            line.currency.clone().into(),
            line.source_count.into(),
            line.detail.to_string().into(),
        ],
    ))
    .await
    .map_err(TreasuryError::storage)?;
    Ok(())
}

pub async fn get_forecast_run(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    run_id: Uuid,
) -> Result<Option<Value>, TreasuryError> {
    let row = tx
        .query_one(ru::stmt(
            "SELECT forecast_run_id::text AS forecast_run_id, \
             book_id::text AS book_id, forecast_kind, as_of::text AS as_of, \
             horizon_weeks, functional_currency, read_at::text AS read_at, \
             snapshot, source_max_age_secs, inputs_digest, projection_digest, \
             inputs_manifest, source_manifest, assumptions, fx_provenance, \
             unconverted, confidence, opening, stale_sources, notes, \
             created_at::text AS created_at \
             FROM treasury_forecast_runs \
             WHERE entity_id = $1 AND forecast_run_id = $2",
            vec![entity_id.into(), run_id.into()],
        ))
        .await
        .map_err(TreasuryError::storage)?;
    let Some(r) = row else { return Ok(None) };
    Ok(Some(json!({
        "forecast_run_id": ru::req_uuid(&r, "forecast_run_id")?.to_string(),
        "book_id": ru::req_uuid(&r, "book_id")?.to_string(),
        "kind": ru::req_str(&r, "forecast_kind")?,
        "as_of": ru::req_str(&r, "as_of")?,
        "horizon_weeks": ru::req_i32(&r, "horizon_weeks")?,
        "functional_currency": ru::req_str(&r, "functional_currency")?,
        "read_at": ru::req_str(&r, "read_at")?,
        "snapshot": ru::req_str(&r, "snapshot")?,
        "source_max_age_secs": ru::req_i64(&r, "source_max_age_secs")?,
        "inputs_digest": ru::req_str(&r, "inputs_digest")?,
        "projection_digest": ru::req_str(&r, "projection_digest")?,
        "inputs_manifest": ru::req_json(&r, "inputs_manifest")?,
        "source_manifest": ru::req_json(&r, "source_manifest")?,
        "assumptions": ru::req_json(&r, "assumptions")?,
        "fx_provenance": ru::req_json(&r, "fx_provenance")?,
        "unconverted": ru::req_json(&r, "unconverted")?,
        "confidence": ru::req_json(&r, "confidence")?,
        "opening": ru::req_json(&r, "opening")?,
        "stale_sources": r.try_get::<bool>("", "stale_sources").unwrap_or(false),
        "notes": ru::opt_str(&r, "notes")?,
        "created_at": ru::req_str(&r, "created_at")?,
    })))
}

pub async fn list_forecast_runs(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    book_id: Uuid,
    limit: i64,
) -> Result<Vec<Value>, TreasuryError> {
    let rows = tx
        .query_all(ru::stmt(
            "SELECT forecast_run_id::text AS forecast_run_id, forecast_kind, \
             as_of::text AS as_of, horizon_weeks, functional_currency, \
             read_at::text AS read_at, projection_digest, stale_sources, \
             created_at::text AS created_at \
             FROM treasury_forecast_runs \
             WHERE entity_id = $1 AND book_id = $2 \
             ORDER BY created_at DESC LIMIT $3",
            vec![entity_id.into(), book_id.into(), limit.into()],
        ))
        .await
        .map_err(TreasuryError::storage)?;
    rows.iter()
        .map(|r| {
            Ok(json!({
                "forecast_run_id": ru::req_uuid(r, "forecast_run_id")?.to_string(),
                "kind": ru::req_str(r, "forecast_kind")?,
                "as_of": ru::req_str(r, "as_of")?,
                "horizon_weeks": ru::req_i32(r, "horizon_weeks")?,
                "functional_currency": ru::req_str(r, "functional_currency")?,
                "read_at": ru::req_str(r, "read_at")?,
                "projection_digest": ru::req_str(r, "projection_digest")?,
                "stale_sources": r.try_get::<bool>("", "stale_sources").unwrap_or(false),
                "created_at": ru::req_str(r, "created_at")?,
            }))
        })
        .collect()
}

pub async fn list_forecast_lines(
    tx: &DatabaseTransaction,
    run_id: Uuid,
) -> Result<Vec<Value>, TreasuryError> {
    let rows = tx
        .query_all(ru::stmt(
            "SELECT week_index, week_start::text AS week_start, \
             week_end::text AS week_end, measure, amount::text AS amount, \
             currency, source_count, detail \
             FROM treasury_forecast_lines \
             WHERE forecast_run_id = $1 \
             ORDER BY week_index, measure",
            vec![run_id.into()],
        ))
        .await
        .map_err(TreasuryError::storage)?;
    rows.iter()
        .map(|r| {
            Ok(json!({
                "week_index": ru::req_i32(r, "week_index")?,
                "week_start": ru::req_str(r, "week_start")?,
                "week_end": ru::req_str(r, "week_end")?,
                "measure": ru::req_str(r, "measure")?,
                "amount": ru::req_str(r, "amount")?,
                "currency": ru::req_str(r, "currency")?,
                "source_count": ru::req_i32(r, "source_count")?,
                "detail": ru::req_json(r, "detail")?,
            }))
        })
        .collect()
}

// ---------------------------------------------------------------------------
// scenario evaluations
// ---------------------------------------------------------------------------

pub struct ScenarioInsert {
    pub evaluation_id: Uuid,
    pub entity_id: Uuid,
    pub book_id: Uuid,
    pub base_run_id: Uuid,
    pub model_kind: String,
    pub model_params: Value,
    pub label: String,
    pub result: Value,
    pub command_id: Uuid,
}

pub async fn insert_scenario_evaluation(
    tx: &DatabaseTransaction,
    r: &ScenarioInsert,
) -> Result<(), TreasuryError> {
    tx.execute(ru::stmt(
        "INSERT INTO treasury_scenario_evaluations \
         (evaluation_id, entity_id, book_id, base_run_id, model_kind, \
          model_params, label, calibrated, disclosure, result, \
          created_command_id) \
         VALUES ($1::uuid, $2::uuid, $3::uuid, $4::uuid, $5, $6::jsonb, $7, \
          FALSE, 'UNCERTAINTY_ESTIMATE_NOT_A_GUARANTEE', $8::jsonb, $9::uuid)",
        vec![
            r.evaluation_id.to_string().into(),
            r.entity_id.to_string().into(),
            r.book_id.to_string().into(),
            r.base_run_id.to_string().into(),
            r.model_kind.clone().into(),
            r.model_params.to_string().into(),
            r.label.clone().into(),
            r.result.to_string().into(),
            r.command_id.to_string().into(),
        ],
    ))
    .await
    .map_err(TreasuryError::storage)?;
    Ok(())
}

pub async fn list_scenario_evaluations(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    book_id: Uuid,
    limit: i64,
) -> Result<Vec<Value>, TreasuryError> {
    let rows = tx
        .query_all(ru::stmt(
            "SELECT evaluation_id::text AS evaluation_id, \
             base_run_id::text AS base_run_id, model_kind, model_params, \
             label, calibrated, disclosure, created_at::text AS created_at \
             FROM treasury_scenario_evaluations \
             WHERE entity_id = $1 AND book_id = $2 \
             ORDER BY created_at DESC LIMIT $3",
            vec![entity_id.into(), book_id.into(), limit.into()],
        ))
        .await
        .map_err(TreasuryError::storage)?;
    rows.iter()
        .map(|r| {
            Ok(json!({
                "evaluation_id": ru::req_uuid(r, "evaluation_id")?.to_string(),
                "base_run_id": ru::req_uuid(r, "base_run_id")?.to_string(),
                "model_kind": ru::req_str(r, "model_kind")?,
                "model_params": ru::req_json(r, "model_params")?,
                "label": ru::req_str(r, "label")?,
                "calibrated": r.try_get::<bool>("", "calibrated").unwrap_or(false),
                "disclosure": ru::req_str(r, "disclosure")?,
                "created_at": ru::req_str(r, "created_at")?,
            }))
        })
        .collect()
}

// ---------------------------------------------------------------------------
// suggestions
// ---------------------------------------------------------------------------

pub async fn insert_suggestion(
    tx: &DatabaseTransaction,
    row: &SuggestionRow,
    command_id: Uuid,
    created_by: &str,
) -> Result<(), TreasuryError> {
    tx.execute(ru::stmt(
        "INSERT INTO treasury_suggestions \
         (suggestion_id, entity_id, book_id, kind, status, forecast_run_id, \
          party_id, beneficiary_id, funding_account_id, value_date, currency, \
          targets, amount, rationale, note, created_command_id, created_by) \
         VALUES ($1::uuid, $2::uuid, $3::uuid, $4, 'PROPOSED', $5::uuid, \
          $6::uuid, $7::uuid, $8::uuid, $9::date, $10, $11::jsonb, $12::numeric, \
          $13::jsonb, $14, $15::uuid, $16)",
        vec![
            row.suggestion_id.to_string().into(),
            row.entity_id.to_string().into(),
            row.book_id.to_string().into(),
            row.kind.clone().into(),
            row.forecast_run_id.map(|u| u.to_string()).into(),
            row.party_id.to_string().into(),
            row.beneficiary_id.to_string().into(),
            row.funding_account_id.to_string().into(),
            row.value_date.clone().into(),
            row.currency.clone().into(),
            row.targets.to_string().into(),
            format_money(&row.amount).into(),
            row.rationale.to_string().into(),
            row.note.clone().into(),
            command_id.to_string().into(),
            created_by.into(),
        ],
    ))
    .await
    .map_err(TreasuryError::storage)?;
    Ok(())
}

pub async fn get_suggestion_for_update(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    suggestion_id: Uuid,
) -> Result<Option<SuggestionRow>, TreasuryError> {
    let row = tx
        .query_one(ru::stmt(
            "SELECT suggestion_id::text AS suggestion_id, book_id::text AS book_id, \
             kind, status, forecast_run_id::text AS forecast_run_id, \
             party_id::text AS party_id, beneficiary_id::text AS beneficiary_id, \
             funding_account_id::text AS funding_account_id, \
             value_date::text AS value_date, currency, targets, \
             amount::text AS amount, rationale, cover_check, \
             intent_id::text AS intent_id, approval_id::text AS approval_id, \
             denial, note, row_version \
             FROM treasury_suggestions \
             WHERE entity_id = $1 AND suggestion_id = $2 FOR UPDATE",
            vec![entity_id.into(), suggestion_id.into()],
        ))
        .await
        .map_err(TreasuryError::storage)?;
    row.map(|r| row_to_suggestion(&r)).transpose()
}

fn row_to_suggestion(r: &sea_orm::QueryResult) -> Result<SuggestionRow, TreasuryError> {
    Ok(SuggestionRow {
        suggestion_id: ru::req_uuid(r, "suggestion_id")?,
        entity_id: Uuid::nil(),
        book_id: ru::req_uuid(r, "book_id")?,
        kind: ru::req_str(r, "kind")?,
        status: ru::req_str(r, "status")?,
        forecast_run_id: ru::opt_uuid(r, "forecast_run_id")?,
        party_id: ru::req_uuid(r, "party_id")?,
        beneficiary_id: ru::req_uuid(r, "beneficiary_id")?,
        funding_account_id: ru::req_uuid(r, "funding_account_id")?,
        value_date: ru::req_date(r, "value_date")?,
        currency: ru::req_str(r, "currency")?,
        targets: ru::req_json(r, "targets")?,
        amount: ru::req_decimal(r, "amount")?,
        rationale: ru::req_json(r, "rationale")?,
        cover_check: ru::opt_json(r, "cover_check")?,
        intent_id: ru::opt_uuid(r, "intent_id")?,
        approval_id: ru::opt_uuid(r, "approval_id")?,
        denial: ru::opt_json(r, "denial")?,
        note: ru::opt_str(r, "note")?,
        row_version: r
            .try_get::<i64>("", "row_version")
            .map_err(|_| TreasuryError::retryable("decode:row_version"))?,
    })
}

/// Mark a suggestion INTENT_CREATED + bind the created C05 intent/approval.
pub async fn mark_intent_created(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    suggestion_id: Uuid,
    intent_id: Uuid,
    approval_id: Option<Uuid>,
    cover_check: &Value,
    expected_row_version: i64,
) -> Result<(), TreasuryError> {
    let res = tx
        .execute(ru::stmt(
            "UPDATE treasury_suggestions SET status = 'INTENT_CREATED', \
             intent_id = $1::uuid, approval_id = $2::uuid, cover_check = $3::jsonb, \
             updated_at = NOW(), row_version = row_version + 1 \
             WHERE entity_id = $4 AND suggestion_id = $5::uuid AND row_version = $6",
            vec![
                intent_id.to_string().into(),
                approval_id.map(|u| u.to_string()).into(),
                cover_check.to_string().into(),
                entity_id.into(),
                suggestion_id.to_string().into(),
                expected_row_version.into(),
            ],
        ))
        .await
        .map_err(TreasuryError::storage)?;
    if res.rows_affected() == 0 {
        return Err(TreasuryError::version_conflict(
            "treasury_suggestions",
            suggestion_id,
        ));
    }
    Ok(())
}

pub async fn append_suggestion_event(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    suggestion_id: Uuid,
    seq: i64,
    kind: &str,
    detail: &Value,
    command_id: Uuid,
) -> Result<(), TreasuryError> {
    tx.execute(ru::stmt(
        "INSERT INTO treasury_suggestion_events \
         (event_id, entity_id, suggestion_id, seq, kind, detail, command_id) \
         VALUES ($1::uuid, $2::uuid, $3::uuid, $4, $5, $6::jsonb, $7::uuid)",
        vec![
            super::digest::suggestion_event_identity(&command_id, seq)
                .to_string()
                .into(),
            entity_id.into(),
            suggestion_id.to_string().into(),
            seq.into(),
            kind.into(),
            detail.to_string().into(),
            command_id.to_string().into(),
        ],
    ))
    .await
    .map_err(TreasuryError::storage)?;
    Ok(())
}

pub async fn suggestion_event_count(
    tx: &DatabaseTransaction,
    suggestion_id: Uuid,
) -> Result<i64, TreasuryError> {
    let v = ru::query_value(
        tx,
        "SELECT COUNT(*)::text AS v FROM treasury_suggestion_events \
         WHERE suggestion_id = $1",
        vec![suggestion_id.into()],
    )
    .await?;
    Ok(v.and_then(|s| s.parse().ok()).unwrap_or(0))
}

pub async fn list_suggestions(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    book_id: Uuid,
    status: Option<&str>,
    limit: i64,
) -> Result<Vec<Value>, TreasuryError> {
    let rows = tx
        .query_all(ru::stmt(
            "SELECT suggestion_id::text AS suggestion_id, kind, status, \
             forecast_run_id::text AS forecast_run_id, party_id::text AS party_id, \
             beneficiary_id::text AS beneficiary_id, \
             funding_account_id::text AS funding_account_id, \
             value_date::text AS value_date, currency, amount::text AS amount, \
             intent_id::text AS intent_id, approval_id::text AS approval_id, \
             created_at::text AS created_at \
             FROM treasury_suggestions \
             WHERE entity_id = $1 AND book_id = $2 \
               AND ($3::text IS NULL OR status = $3) \
             ORDER BY created_at DESC LIMIT $4",
            vec![
                entity_id.into(),
                book_id.into(),
                status.map(|s| s.to_string()).into(),
                limit.into(),
            ],
        ))
        .await
        .map_err(TreasuryError::storage)?;
    rows.iter()
        .map(|r| {
            Ok(json!({
                "suggestion_id": ru::req_uuid(r, "suggestion_id")?.to_string(),
                "kind": ru::req_str(r, "kind")?,
                "status": ru::req_str(r, "status")?,
                "forecast_run_id": ru::opt_uuid(r, "forecast_run_id")?
                    .map(|u| u.to_string()),
                "party_id": ru::req_uuid(r, "party_id")?.to_string(),
                "beneficiary_id": ru::req_uuid(r, "beneficiary_id")?.to_string(),
                "funding_account_id": ru::req_uuid(r, "funding_account_id")?.to_string(),
                "value_date": ru::req_str(r, "value_date")?,
                "currency": ru::req_str(r, "currency")?,
                "amount": ru::req_str(r, "amount")?,
                "intent_id": ru::opt_uuid(r, "intent_id")?.map(|u| u.to_string()),
                "approval_id": ru::opt_uuid(r, "approval_id")?.map(|u| u.to_string()),
                "created_at": ru::req_str(r, "created_at")?,
            }))
        })
        .collect()
}
