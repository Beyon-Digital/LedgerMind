//! The observability read surface — finding queries, evaluation history,
//! and the per-control health model (latest evaluation + open finding
//! counts + source freshness metadata). Read-only; capability-gated at
//! the service layer.

use chrono::Utc;
use sea_orm::{ConnectionTrait, DatabaseTransaction};
use uuid::Uuid;

use super::definitions;
use super::error::ControlError;
use super::evaluate;
use super::findings;
use super::rowutil::*;
use super::types::*;

/// Findings matching the query — newest first, capped by `limit`.
pub async fn list_findings(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    q: &FindingQuery,
) -> Result<Vec<FindingRow>, ControlError> {
    let rows = tx
        .query_all(stmt(
            &format!(
                "SELECT {} FROM control_findings f \
                 WHERE f.entity_id = $1::uuid \
                   AND ($2::text IS NULL OR f.control_id IN \
                       (SELECT control_id FROM control_definitions \
                        WHERE entity_id = $1::uuid AND control_key = $2)) \
                   AND ($3::text IS NULL OR f.state = $3) \
                 ORDER BY f.opened_at DESC, f.finding_id DESC LIMIT $4::bigint",
                findings::FINDING_COLS
            ),
            vec![
                entity_id.to_string().into(),
                q.control_key.clone().into(),
                q.state.map(|s| s.as_str()).into(),
                q.limit.clamp(1, 500).into(),
            ],
        ))
        .await?;
    rows.iter().map(findings::decode_finding).collect()
}

/// One finding (entity-scoped).
pub async fn get_finding(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    finding_id: Uuid,
) -> Result<Option<FindingRow>, ControlError> {
    findings::get(tx, entity_id, finding_id).await
}

/// Evaluation history — newest first.
pub async fn evaluations(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    control_key: Option<&str>,
    limit: i64,
) -> Result<Vec<(String, EvaluationRow)>, ControlError> {
    evaluate::list_evaluations(tx, entity_id, control_key, limit.clamp(1, 200)).await
}

/// The entity's controls health report: one line per registered control —
/// definition + latest verdict + finding counts + source freshness.
pub async fn health(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
) -> Result<ControlHealth, ControlError> {
    let defs = definitions::list_definitions_tx(tx, entity_id).await?;
    let mut controls = Vec::new();
    for def in &defs {
        let latest = evaluate::latest_for_control(tx, entity_id, def.control_id).await?;
        let counts = tx
            .query_one(stmt(
                "SELECT COUNT(*) FILTER (WHERE state = 'OPEN')::bigint AS open_n, \
                 COUNT(*) FILTER (WHERE state = 'ACKED')::bigint AS acked_n \
                 FROM control_findings \
                 WHERE entity_id = $1::uuid AND control_id = $2::uuid",
                vec![
                    entity_id.to_string().into(),
                    def.control_id.to_string().into(),
                ],
            ))
            .await?
            .ok_or_else(|| ControlError::dependency("finding_counts"))?;
        let (_key, eval) = latest
            .map(|(k, e)| (Some(k), Some(e)))
            .unwrap_or((None, None));
        controls.push(ControlHealthView {
            control_key: def.control_key.clone(),
            name: def.name.clone(),
            severity: def.severity.as_str().into(),
            enabled: def.enabled,
            version: def.version,
            last_verdict: eval.as_ref().map(|e| e.verdict.as_str().to_string()),
            last_reason_code: eval.as_ref().and_then(|e| e.reason_code.clone()),
            last_evaluated_at: eval.as_ref().map(|e| e.evaluated_at),
            source_watermark: eval.as_ref().and_then(|e| e.source_watermark),
            source_lag_secs: eval.as_ref().and_then(|e| e.source_lag_secs),
            open_findings: opt_i64(&counts, "open_n")?.unwrap_or(0),
            acked_findings: opt_i64(&counts, "acked_n")?.unwrap_or(0),
        });
    }
    Ok(ControlHealth {
        generated_at: Utc::now(),
        controls,
    })
}

/// Definitions joined with their newest policy revision — the registry
/// read surface.
pub async fn list_definitions(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
) -> Result<Vec<DefinitionView>, ControlError> {
    let defs = definitions::list_definitions_tx(tx, entity_id).await?;
    let mut out = Vec::new();
    for def in &defs {
        let policy = definitions::latest_policy(tx, def.control_id).await?;
        out.push(definition_view(def, policy.as_ref()));
    }
    Ok(out)
}

fn definition_view(d: &DefinitionRow, p: Option<&PolicyRow>) -> DefinitionView {
    DefinitionView {
        control_id: d.control_id,
        control_key: d.control_key.clone(),
        name: d.name.clone(),
        source_kind: d.source_kind.as_str().into(),
        severity: d.severity.as_str().into(),
        owner: d.owner.clone(),
        queue: d.queue.clone(),
        enabled: d.enabled,
        required: d.required,
        description: d.description.clone(),
        version: d.version,
        policy_revision: p.map(|r| r.revision).unwrap_or(0),
        policy_effective_from: p.map(|r| r.effective_from),
        policy_params: p.map(|r| r.params.clone()),
    }
}
