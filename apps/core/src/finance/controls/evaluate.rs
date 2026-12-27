//! The evaluation engine — one typed `control_evaluations` row per
//! control, verdicts, and the finding/WorkItem materialization loop.
//!
//! Verdicts:
//! - `UNAVAILABLE` — the source is missing or its (unfiltered) watermark
//!   is older than `source_max_age_secs`; a stale source can never
//!   produce an authoritative CLEAN.
//! - `FIRING` — the source produced ≥1 anomaly subject under the policy.
//! - `CLEAN` — fresh source, zero anomalies.
//!
//! Materialization is side-effect-only: firing subjects upsert
//! dedupe-keyed `control_findings` rows + materialize/refresh P10
//! WorkItems; subjects absent from the fresh read resolve their finding
//! (new source evidence, never the ack). No control verdict writes
//! domain state — evaluations read accepted surfaces and write only the
//! control's own registry rows.

use chrono::{DateTime, Utc};
use sea_orm::{ConnectionTrait, DatabaseTransaction};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::clock;
use crate::finance::commands::Invocation;
use crate::finance::workflow::{workitem, NewWorkItem};

use super::definitions;
use super::digest;
use super::error::ControlError;
use super::findings::{self, FindingOutcome};
use super::rowutil::*;
use super::sources;
use super::types::*;

const EVAL_COLS: &str = "evaluation_id::text AS evaluation_id, control_id::text AS control_id, \
     entity_id::text AS entity_id, control_key, control_version, policy_id::text AS policy_id, \
     policy_revision, verdict, reason_code, evaluated_at, source_watermark, source_lag_secs, \
     subject_count, open_findings, resolved_findings, inputs::text AS inputs, \
     command_id::text AS command_id";

/// Decode `(control_key, row)` — the key travels beside the typed row
/// so views can name the control without joining definitions.
fn decode_eval(row: &sea_orm::QueryResult) -> Result<(String, EvaluationRow), ControlError> {
    Ok((
        req_str(row, "control_key")?,
        EvaluationRow {
            evaluation_id: req_uuid(opt_str(row, "evaluation_id")?, "evaluation_id")?,
            control_id: req_uuid(opt_str(row, "control_id")?, "control_id")?,
            policy_id: opt_uuid(opt_str(row, "policy_id")?, "policy_id")?,
            policy_revision: opt_i32(row, "policy_revision")?,
            control_version: opt_i32(row, "control_version")?.unwrap_or(1),
            evaluated_at: opt_ts(row, "evaluated_at")?.unwrap_or_else(Utc::now),
            verdict: Verdict::parse(&req_str(row, "verdict")?)
                .ok_or_else(|| ControlError::dependency("verdict_decode"))?,
            reason_code: opt_str(row, "reason_code")?,
            source_watermark: opt_ts(row, "source_watermark")?,
            source_lag_secs: opt_i64(row, "source_lag_secs")?,
            subject_count: opt_i32(row, "subject_count")?.unwrap_or(0),
            open_findings: opt_i32(row, "open_findings")?.unwrap_or(0),
            resolved_findings: opt_i32(row, "resolved_findings")?.unwrap_or(0),
            inputs: opt_json(opt_str(row, "inputs")?).unwrap_or(json!({})),
        },
    ))
}

/// List evaluations — newest first, optionally filtered to one control.
pub async fn list_evaluations(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    control_key: Option<&str>,
    limit: i64,
) -> Result<Vec<(String, EvaluationRow)>, ControlError> {
    let rows = tx
        .query_all(stmt(
            &format!(
                "SELECT {EVAL_COLS} FROM control_evaluations \
                 WHERE entity_id = $1::uuid AND ($2::text IS NULL OR control_key = $2) \
                 ORDER BY evaluated_at DESC, evaluation_id DESC LIMIT $3::bigint"
            ),
            vec![
                entity_id.to_string().into(),
                control_key.map(|s| s.to_string()).into(),
                limit.into(),
            ],
        ))
        .await?;
    rows.iter().map(decode_eval).collect::<Result<Vec<_>, _>>()
}

/// The most recent evaluation of a control (health surface).
pub async fn latest_for_control(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    control_id: Uuid,
) -> Result<Option<(String, EvaluationRow)>, ControlError> {
    let row = tx
        .query_one(stmt(
            &format!(
                "SELECT {EVAL_COLS} FROM control_evaluations \
                 WHERE entity_id = $1::uuid AND control_id = $2::uuid \
                 ORDER BY evaluated_at DESC, evaluation_id DESC LIMIT 1"
            ),
            vec![entity_id.to_string().into(), control_id.to_string().into()],
        ))
        .await?;
    row.as_ref().map(decode_eval).transpose()
}

/// Counts of OPEN+ACKED and RESOLVED findings under a control right now.
async fn finding_counts(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    control_id: Uuid,
) -> Result<(i32, i32), ControlError> {
    let row = tx
        .query_one(stmt(
            "SELECT COUNT(*) FILTER (WHERE state IN ('OPEN','ACKED'))::bigint AS open_n, \
             COUNT(*) FILTER (WHERE state = 'RESOLVED')::bigint AS resolved_n \
             FROM control_findings WHERE entity_id = $1::uuid AND control_id = $2::uuid",
            vec![entity_id.to_string().into(), control_id.to_string().into()],
        ))
        .await?
        .ok_or_else(|| ControlError::dependency("finding_counts"))?;
    Ok((
        opt_i64(&row, "open_n")?.unwrap_or(0) as i32,
        opt_i64(&row, "resolved_n")?.unwrap_or(0) as i32,
    ))
}

/// Record one evaluation row (append-only; triggers enforce that).
#[allow(clippy::too_many_arguments)]
async fn insert_evaluation(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    evaluation_id: Uuid,
    def: &DefinitionRow,
    policy: Option<&PolicyRow>,
    verdict: Verdict,
    reason_code: &str,
    evaluated_at: DateTime<Utc>,
    watermark: Option<DateTime<Utc>>,
    subject_count: i32,
    open_findings: i32,
    resolved_findings: i32,
    inputs: &Value,
) -> Result<(String, EvaluationRow), ControlError> {
    let lag = watermark.map(|w| (evaluated_at - w).num_seconds().max(0));
    let row = tx
        .query_one(stmt(
            &format!(
                "INSERT INTO control_evaluations (evaluation_id, entity_id, control_id, \
                 control_key, control_version, policy_id, policy_revision, verdict, \
                 reason_code, evaluated_at, source_watermark, source_lag_secs, \
                 subject_count, open_findings, resolved_findings, inputs, \
                 command_id) \
                 VALUES ($1::uuid,$2::uuid,$3::uuid,$4,$5,$6::uuid,$7,$8,$9,$10::timestamptz, \
                 $11::timestamptz,$12,$13,$14,$15,$16::jsonb,$17::uuid) \
                 RETURNING {EVAL_COLS}"
            ),
            vec![
                evaluation_id.to_string().into(),
                def.entity_id.to_string().into(),
                def.control_id.to_string().into(),
                def.control_key.clone().into(),
                def.version.into(),
                policy.map(|p| p.policy_id.to_string()).into(),
                policy.map(|p| p.revision).into(),
                verdict.as_str().into(),
                reason_code.into(),
                evaluated_at.to_rfc3339().into(),
                ts_param(watermark),
                lag.into(),
                subject_count.into(),
                open_findings.into(),
                resolved_findings.into(),
                json_bound(inputs, "inputs")?.into(),
                inv.command_id.to_string().into(),
            ],
        ))
        .await?
        .ok_or_else(|| ControlError::dependency("evaluation_insert"))?;
    decode_eval(&row)
}

/// The WorkItem descriptor projected from a firing subject — the alert.
fn work_item_for(
    def: &DefinitionRow,
    subject: &AnomalySubject,
    evaluation_id: Uuid,
    policy_revision: Option<i32>,
) -> NewWorkItem {
    let mut actions = vec![json!({
        "action_id": "control.acknowledge",
        "command_type": "controls.alerts.acknowledge",
        "contract_version": CONTRACT_V1,
        "label_key": "workitem.control.acknowledge",
        "input_schema": { "type": "object", "properties": { "note": { "type": "string" }, "snooze_secs": { "type": "integer" } } },
        "prefilled": {},
        "risk_class": "read",
        "requires_confirmation": false,
        "requires_approval": false,
    })];
    if def.source_kind == ControlSource::FailedExecution {
        actions.push(json!({
            "action_id": "dead_letter.retry",
            "command_type": "jobs.dead_letter.retry",
            "contract_version": CONTRACT_V1,
            "label_key": "workitem.dead_letter.retry",
            "input_schema": { "type": "object", "properties": { "dead_letter_id": { "type": "string" } } },
            "prefilled": { "dead_letter_id": subject.subject_id },
            "risk_class": "execute",
            "requires_confirmation": true,
            "requires_approval": false,
        }));
    }
    NewWorkItem {
        book_id: None,
        item_type: WORK_ITEM_TYPE.into(),
        source_kind: Some(format!("control:{}", def.control_key)),
        source_id: Some(subject.subject_id.clone()),
        // The finding's version is the work item's source_version — a
        // re-fire after resolution (finding_version bump) reopens the
        // SAME row in place instead of minting a duplicate.
        source_version: subject.work_item_version.or(Some(1)),
        title_key: subject.title_key.clone(),
        safe_parameters: json!({
            "control_id": def.control_id.to_string(),
            "control_key": def.control_key,
            "severity": def.severity.as_str(),
            "subject_kind": subject.subject_kind,
            "subject_id": subject.subject_id,
            "metric": subject.metric.clone(),
            "policy_revision": policy_revision,
        }),
        reason_code: Some(subject.reason_code.to_string()),
        priority: def.severity.priority(),
        due_at: subject.due_at,
        queue: def.queue.clone(),
        available_actions: json!(actions),
        blocked_reasons: json!([]),
        evidence_refs: json!([{ "kind": "control_evaluation", "id": evaluation_id.to_string() }]),
        required: def.required,
        dedupe_key: subject.dedupe_key.clone(),
    }
}

/// Evaluate a set of controls at one deterministic cutoff inside the
/// command UoW. Returns one [`EvaluationRow`] per control evaluated.
pub async fn evaluate(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    defs: &[DefinitionRow],
    evaluated_at: DateTime<Utc>,
) -> Result<Vec<(String, EvaluationRow)>, ControlError> {
    let entity_id = ctx.entity_id();
    let evaluated_on = clock::clock_at(tx, &entity_id, evaluated_at).await?.today;
    let mut evals = Vec::new();

    for def in defs {
        // The deterministic evaluation id — findings record it as their
        // evidence ref BEFORE the row exists; the row lands below with
        // post-materialization counts.
        let evaluation_id = digest::evaluation_identity(&inv.command_id, &def.control_id);
        let policy = definitions::policy_at(tx, def.control_id, evaluated_on).await?;
        let tables_present = sources::source_tables_present(tx, def.source_kind).await?;

        let mut inputs = json!({
            "control_version": def.version,
            "policy_revision": policy.as_ref().map(|p| p.revision),
            "params": policy.as_ref().map(|p| p.params.clone()).unwrap_or(json!({})),
            "evaluated_at": evaluated_at.to_rfc3339(),
            "source_kind": def.source_kind.as_str(),
        });

        // Precedence: no policy > missing tables > stale watermark > eval.
        if policy.is_none() {
            evals.push(
                record_unavailable(
                    tx,
                    inv,
                    evaluation_id,
                    def,
                    None,
                    "no_policy",
                    evaluated_at,
                    None,
                    inputs,
                    entity_id,
                )
                .await?,
            );
            continue;
        }
        let policy = policy.expect("checked");
        if !tables_present {
            evals.push(
                record_unavailable(
                    tx,
                    inv,
                    evaluation_id,
                    def,
                    Some(&policy),
                    "source_missing",
                    evaluated_at,
                    None,
                    inputs,
                    entity_id,
                )
                .await?,
            );
            continue;
        }

        let obs = sources::observe(
            tx,
            def.source_kind,
            &def.control_key,
            entity_id,
            evaluated_at,
            &policy.params,
        )
        .await?;

        // Stale-source gate: the unfiltered source watermark — liveness of
        // the source itself, independent of which rows anomalize — must be
        // within source_max_age_secs of the cutoff (a missing watermark =
        // vacuously quiet, never stale).
        let max_source_age = sources::param_i64(&policy.params, "source_max_age_secs", 0);
        let source_stale = match obs.watermark {
            None => false,
            Some(w) => (evaluated_at - w).num_seconds() > max_source_age,
        };
        if source_stale && max_source_age > 0 {
            evals.push(
                record_unavailable(
                    tx,
                    inv,
                    evaluation_id,
                    def,
                    Some(&policy),
                    "source_stale",
                    evaluated_at,
                    obs.watermark,
                    inputs,
                    entity_id,
                )
                .await?,
            );
            continue;
        }

        let verdict = if obs.subjects.is_empty() {
            Verdict::Clean
        } else {
            Verdict::Firing
        };
        inputs["stats"] = obs.stats.clone();
        inputs["subjects"] = json!(obs
            .subjects
            .iter()
            .map(|s| {
                json!({
                    "dedupe_key": s.dedupe_key,
                    "subject_kind": s.subject_kind,
                    "subject_id": s.subject_id,
                    "metric": s.metric,
                })
            })
            .collect::<Vec<_>>());
        inputs["verdict"] = json!(verdict.as_str());

        // Materialize: firing subjects → findings + WorkItems; absent
        // subjects → evidence-driven resolution.
        let mut open_keys: std::collections::HashSet<&str> = std::collections::HashSet::new();
        for subject in &obs.subjects {
            open_keys.insert(subject.dedupe_key.as_str());
            let (finding, outcome) =
                findings::upsert_firing(tx, entity_id, def.control_id, subject, evaluation_id)
                    .await?;
            // P10's guard freezes terminal WorkItems — a force-closed or
            // already-resolved linked item can never reopen in place, so
            // the refiring anomaly materializes a superseding item under
            // `{dedupe}#v{finding_version}`.
            let linked_terminal = match finding.work_item_id {
                Some(wi) => work_item_terminal(tx, wi).await?,
                None => false,
            };
            let finding = if linked_terminal {
                findings::rotate_for_refire(tx, &finding).await?
            } else {
                finding
            };
            match outcome {
                FindingOutcome::Opened | FindingOutcome::Reopened => {
                    let mut spec =
                        work_item_for(def, subject, evaluation_id, Some(policy.revision));
                    if linked_terminal {
                        spec.dedupe_key =
                            format!("{}#v{}", subject.dedupe_key, finding.finding_version);
                    } else if outcome == FindingOutcome::Reopened {
                        // Reopens carry the finding's bumped version so
                        // P10's dedupe reuses the same WorkItem row.
                        spec.source_version = Some(finding.finding_version);
                    }
                    let (item, _deduped) = workitem::create(tx, ctx, &spec).await?;
                    findings::link_work_item(tx, finding.finding_id, item.work_item_id).await?;
                }
                FindingOutcome::StillOpen | FindingOutcome::StillAcked => {
                    // Re-fire of an unresolved anomaly — refresh nothing;
                    // NEVER mint a second WorkItem. Unless the linked item
                    // went terminal — then the alert must come back on a
                    // superseding key, or it stays silent forever.
                    if linked_terminal {
                        let mut spec =
                            work_item_for(def, subject, evaluation_id, Some(policy.revision));
                        spec.dedupe_key =
                            format!("{}#v{}", subject.dedupe_key, finding.finding_version);
                        spec.source_version = Some(finding.finding_version);
                        let (item, _deduped) = workitem::create(tx, ctx, &spec).await?;
                        findings::link_work_item(tx, finding.finding_id, item.work_item_id).await?;
                    } else if finding.work_item_id.is_none() {
                        let spec =
                            work_item_for(def, subject, evaluation_id, Some(policy.revision));
                        let (item, _deduped) = workitem::create(tx, ctx, &spec).await?;
                        findings::link_work_item(tx, finding.finding_id, item.work_item_id).await?;
                    }
                }
            }
        }

        // Resolution: every unresolved finding whose dedupe key the fresh
        // read did NOT produce → RESOLVED, and its WorkItem closes.
        for prior in findings::open_for_control(tx, entity_id, def.control_id).await? {
            if !open_keys.contains(prior.dedupe_key.as_str()) {
                findings::resolve(tx, &prior, evaluation_id).await?;
                if let Some(wi) = prior.work_item_id {
                    close_work_item(tx, wi, &inv.command_id).await?;
                }
            }
        }

        let (open_n, resolved_n) = finding_counts(tx, entity_id, def.control_id).await?;
        evals.push(
            insert_evaluation(
                tx,
                inv,
                evaluation_id,
                def,
                Some(&policy),
                verdict,
                "evaluated",
                evaluated_at,
                obs.watermark,
                obs.subjects.len() as i32,
                open_n,
                resolved_n,
                &inputs,
            )
            .await?,
        );
    }
    Ok(evals)
}

/// One UNAVAILABLE verdict row — the source could not produce a verdict
/// (no policy / missing tables / stale watermark). Findings untouched.
#[allow(clippy::too_many_arguments)]
async fn record_unavailable(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    evaluation_id: Uuid,
    def: &DefinitionRow,
    policy: Option<&PolicyRow>,
    reason_code: &str,
    evaluated_at: DateTime<Utc>,
    watermark: Option<DateTime<Utc>>,
    inputs: Value,
    entity_id: Uuid,
) -> Result<(String, EvaluationRow), ControlError> {
    let (open_n, resolved_n) = finding_counts(tx, entity_id, def.control_id).await?;
    insert_evaluation(
        tx,
        inv,
        evaluation_id,
        def,
        policy,
        Verdict::Unavailable,
        reason_code,
        evaluated_at,
        watermark,
        0,
        open_n,
        resolved_n,
        &inputs,
    )
    .await
}

/// Is the linked WorkItem in a terminal state (frozen by P10's guard)?
async fn work_item_terminal(
    tx: &DatabaseTransaction,
    work_item_id: Uuid,
) -> Result<bool, ControlError> {
    let row = tx
        .query_one(stmt(
            "SELECT status::text AS st FROM work_items WHERE work_item_id = $1::uuid",
            vec![work_item_id.to_string().into()],
        ))
        .await?;
    let Some(row) = row else { return Ok(false) };
    let st = req_str(&row, "st")?;
    Ok(matches!(
        st.as_str(),
        "RESOLVED" | "DISMISSED" | "SUPERSEDED"
    ))
}

/// Resolve the finding's WorkItem — the item closes because NEW source
/// evidence is clean, never because an ack asked it to.
async fn close_work_item(
    tx: &DatabaseTransaction,
    work_item_id: Uuid,
    command_id: &Uuid,
) -> Result<(), ControlError> {
    // P10's transition guard only reaches RESOLVED from OPEN/IN_PROGRESS —
    // BLOCKED and SNOOZED must detour through OPEN first.
    tx.execute(stmt(
        "UPDATE work_items SET status = 'OPEN', snoozed_until = NULL, \
         blocked_reasons = '[]'::jsonb, updated_at = NOW(), row_version = row_version + 1 \
         WHERE work_item_id = $1::uuid AND status::text IN ('BLOCKED','SNOOZED')",
        vec![work_item_id.to_string().into()],
    ))
    .await
    .map_err(|e| ControlError::storage(e).into_command())?;
    tx.execute(stmt(
        "UPDATE work_items SET status = 'RESOLVED', \
         resolution = 'control_evaluated_clean', \
         resolution_command_id = $2::uuid, resolved_at = NOW(), \
         resolved_by = 'controls', updated_at = NOW(), row_version = row_version + 1 \
         WHERE work_item_id = $1::uuid AND status::text IN ('OPEN','IN_PROGRESS')",
        vec![
            work_item_id.to_string().into(),
            command_id.to_string().into(),
        ],
    ))
    .await?;
    Ok(())
}
