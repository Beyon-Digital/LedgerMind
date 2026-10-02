//! `extraction_runs` — parser/model output bound to one evidence version
//! (§9.6).
//!
//! The run's identity derives from `(version, parser signature, output
//! signature)` — an identical re-parse dedupes, a parser bump or changed
//! output appends a new run. `extracted_fields` is write-once (trigger);
//! the single human review lands in `corrected_fields`/`review_*` — the
//! original extraction is never overwritten.

use sea_orm::{ConnectionTrait, DatabaseBackend, DatabaseTransaction, Statement};
use uuid::Uuid;

use super::digest;
use super::error::EvidenceError;
use super::objects;
use super::types::{
    valid_component_name, ExtractionOutcome, ExtractionRun, ExtractionStatus, RecordExtractionInput,
    ReviewDecision, ReviewExtractionInput,
};
use crate::finance::authorization::ResolvedExecutionContext;

const RUN_COLS: &str = "run_id, evidence_id, evidence_version_id, entity_id, \
    parser_name, parser_version, model_name, model_version, status, \
    extracted_fields, field_confidences, source_refs, warnings, \
    corrected_fields, review_decision, reviewed_by_kind, reviewed_by_id, \
    reviewed_at, created_by_kind, created_by_id, created_at";

pub(crate) fn run_from(row: &sea_orm::QueryResult) -> Result<ExtractionRun, EvidenceError> {
    Ok(ExtractionRun {
        run_id: row.try_get("", "run_id")?,
        evidence_id: row.try_get("", "evidence_id")?,
        evidence_version_id: row.try_get("", "evidence_version_id")?,
        entity_id: row.try_get("", "entity_id")?,
        parser_name: row.try_get("", "parser_name")?,
        parser_version: row.try_get("", "parser_version")?,
        model_name: row.try_get("", "model_name")?,
        model_version: row.try_get("", "model_version")?,
        status: ExtractionStatus::parse(&row.try_get::<String>("", "status")?)?,
        extracted_fields: row.try_get("", "extracted_fields")?,
        field_confidences: row.try_get("", "field_confidences")?,
        source_refs: row.try_get("", "source_refs")?,
        warnings: row.try_get("", "warnings")?,
        corrected_fields: row.try_get("", "corrected_fields")?,
        review_decision: row
            .try_get::<Option<String>>("", "review_decision")?
            .map(|s| ReviewDecision::parse(&s))
            .transpose()?,
        reviewed_by_kind: row.try_get("", "reviewed_by_kind")?,
        reviewed_by_id: row.try_get("", "reviewed_by_id")?,
        reviewed_at: row.try_get("", "reviewed_at")?,
        created_by_kind: row.try_get("", "created_by_kind")?,
        created_by_id: row.try_get("", "created_by_id")?,
        created_at: row.try_get("", "created_at")?,
    })
}

async fn fetch_by_id(
    tx: &DatabaseTransaction,
    run_id: Uuid,
) -> Result<Option<ExtractionRun>, EvidenceError> {
    let row = tx
        .query_one(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            format!("SELECT {RUN_COLS} FROM extraction_runs WHERE run_id = $1"),
            [run_id.into()],
        ))
        .await?;
    row.map(|r| run_from(&r)).transpose()
}

/// Scope-checked fetch — the run's entity must equal the context's, and the
/// parent object must pass its own scope gate.
pub async fn fetch_in_scope(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    run_id: Uuid,
) -> Result<ExtractionRun, EvidenceError> {
    let run = fetch_by_id(tx, run_id)
        .await?
        .ok_or_else(|| EvidenceError::not_found("extraction_run", run_id))?;
    if run.entity_id != ctx.entity_id() {
        return Err(EvidenceError::not_found("extraction_run", run_id));
    }
    objects::fetch_in_scope(tx, ctx, run.evidence_id).await?;
    Ok(run)
}

fn validate_shape(input: &RecordExtractionInput) -> Result<(), EvidenceError> {
    if !input.extracted_fields.is_object() && !input.extracted_fields.is_null() {
        return Err(EvidenceError::forbidden("extracted_fields_shape"));
    }
    if !input.field_confidences.is_object() && !input.field_confidences.is_null() {
        return Err(EvidenceError::forbidden("field_confidences_shape"));
    }
    if !input.source_refs.is_array() && !input.source_refs.is_null() {
        return Err(EvidenceError::forbidden("source_refs_shape"));
    }
    if !input.warnings.is_array() && !input.warnings.is_null() {
        return Err(EvidenceError::forbidden("warnings_shape"));
    }
    if input.model_name.is_some() != input.model_version.is_some() {
        return Err(EvidenceError::forbidden("model_pair_incomplete"));
    }
    Ok(())
}

/// Record one extraction run for a version (§9.6). Identical
/// (parser + output) on the same version dedupes.
pub async fn record(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    input: &RecordExtractionInput,
) -> Result<ExtractionOutcome, EvidenceError> {
    valid_component_name(&input.parser_name)?;
    valid_component_name(&input.parser_version)?;
    if let Some(m) = &input.model_name {
        valid_component_name(m)?;
    }
    if let Some(m) = &input.model_version {
        valid_component_name(m)?;
    }
    validate_shape(input)?;

    let version = super::versions::fetch_in_scope(tx, ctx, input.evidence_version_id).await?;
    let object = objects::fetch_in_scope(tx, ctx, version.evidence_id).await?;

    let signature = digest::extraction_signature(&serde_json::json!({
        "extracted_fields": input.extracted_fields,
        "field_confidences": input.field_confidences,
        "source_refs": input.source_refs,
        "warnings": input.warnings,
    }));
    let run_id = digest::run_identity(
        &version.version_id,
        &input.parser_name,
        &input.parser_version,
        input.model_name.as_deref(),
        input.model_version.as_deref(),
        input.status.as_str(),
        &signature,
    );
    if let Some(existing) = fetch_by_id(tx, run_id).await? {
        return Ok(ExtractionOutcome {
            run: existing,
            deduplicated: true,
        });
    }

    let (pkind, pid) = objects::principal_tuple(ctx);
    tx.execute(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "INSERT INTO extraction_runs \
         (run_id, evidence_id, evidence_version_id, entity_id, parser_name, \
          parser_version, model_name, model_version, status, extracted_fields, \
          field_confidences, source_refs, warnings, created_by_kind, created_by_id) \
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15)",
        [
            run_id.into(),
            object.evidence_id.into(),
            version.version_id.into(),
            object.entity_id.into(),
            input.parser_name.clone().into(),
            input.parser_version.clone().into(),
            input.model_name.clone().into(),
            input.model_version.clone().into(),
            input.status.as_str().into(),
            input.extracted_fields.clone().into(),
            input.field_confidences.clone().into(),
            input.source_refs.clone().into(),
            input.warnings.clone().into(),
            pkind.into(),
            pid.into(),
        ],
    ))
    .await
    .map_err(objects::map_unique_violation)?;
    let run = fetch_by_id(tx, run_id)
        .await?
        .ok_or_else(|| EvidenceError::retryable("run_insert_missing"))?;
    Ok(ExtractionOutcome {
        run,
        deduplicated: false,
    })
}

/// The single review transition (§9.6) — lands `review_decision` +
/// `corrected_fields` once; the original `extracted_fields` is preserved
/// verbatim. `CORRECTED` requires corrections; other decisions forbid them.
pub async fn review(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    input: &ReviewExtractionInput,
) -> Result<ExtractionRun, EvidenceError> {
    let run = tx
        .query_one(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            format!("SELECT {RUN_COLS} FROM extraction_runs WHERE run_id = $1 FOR UPDATE"),
            [input.run_id.into()],
        ))
        .await?
        .map(|r| run_from(&r))
        .transpose()?
        .ok_or_else(|| EvidenceError::not_found("extraction_run", input.run_id))?;
    if run.entity_id != ctx.entity_id() {
        return Err(EvidenceError::not_found("extraction_run", input.run_id));
    }
    objects::fetch_in_scope(tx, ctx, run.evidence_id).await?;
    if run.reviewed_at.is_some() {
        return Err(EvidenceError::forbidden("run_already_reviewed"));
    }
    match (input.decision, &input.corrected_fields) {
        (ReviewDecision::Corrected, None) => {
            return Err(EvidenceError::forbidden("corrections_required"));
        }
        (ReviewDecision::Corrected, Some(fields)) if !fields.is_object() => {
            return Err(EvidenceError::forbidden("corrected_fields_shape"));
        }
        (ReviewDecision::Confirmed | ReviewDecision::Rejected, Some(_)) => {
            return Err(EvidenceError::forbidden("corrections_unexpected"));
        }
        _ => {}
    }
    let (pkind, pid) = objects::principal_tuple(ctx);
    tx.execute(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "UPDATE extraction_runs SET review_decision = $2, corrected_fields = $3, \
         reviewed_by_kind = $4, reviewed_by_id = $5, reviewed_at = NOW() \
         WHERE run_id = $1",
        [
            input.run_id.into(),
            input.decision.as_str().into(),
            input.corrected_fields.clone().into(),
            pkind.into(),
            pid.into(),
        ],
    ))
    .await?;
    fetch_by_id(tx, input.run_id)
        .await?
        .ok_or_else(|| EvidenceError::retryable("run_review_missing"))
}

/// Runs for one object — newest first, keyset pagination.
pub async fn list_for_object(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    evidence_id: Uuid,
    cursor: Option<&str>,
    limit: usize,
) -> Result<RunPage, EvidenceError> {
    objects::fetch_in_scope(tx, ctx, evidence_id).await?;
    let mut sql = format!(
        "SELECT {RUN_COLS} FROM extraction_runs WHERE evidence_id = $1"
    );
    let mut params: Vec<sea_orm::Value> = vec![evidence_id.into()];
    if let Some(raw) = cursor {
        let (at, id) = crate::db::cursor::decode_keyset(raw)
            .map_err(|_| EvidenceError::retryable("malformed_cursor"))?;
        sql.push_str(" AND (created_at, run_id) < ($2, $3)");
        params.push(at.into());
        params.push(id.into());
    }
    sql.push_str(" ORDER BY created_at DESC, run_id DESC");
    sql.push_str(&format!(" LIMIT {}", limit.saturating_add(1).max(1)));
    let rows = tx
        .query_all(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            &sql,
            params,
        ))
        .await?;
    let mut runs = Vec::with_capacity(rows.len());
    for row in rows.iter() {
        runs.push(run_from(row)?);
    }
    let next_cursor = if runs.len() > limit {
        runs.truncate(limit);
        runs.last()
            .map(|r| crate::db::cursor::encode_keyset(r.created_at, &r.run_id))
    } else {
        None
    };
    Ok(RunPage { runs, next_cursor })
}

#[derive(Debug, Clone, PartialEq)]
pub struct RunPage {
    pub runs: Vec<ExtractionRun>,
    pub next_cursor: Option<String>,
}
