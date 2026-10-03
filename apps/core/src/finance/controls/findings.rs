//! `control_findings` — one row per anomaly signature; the durable record
//! an alert exists. State machine: OPEN → ACKED → RESOLVED, where
//! RESOLVED is reachable ONLY from an evaluation whose fresh source read
//! no longer shows the anomaly (ack ≠ repair).
//!
//! Reopen semantics: a RESOLVED finding whose anomaly recurs returns to
//! OPEN with `finding_version` bumped — the version drives the WorkItem's
//! in-place reopen (P10's dedupe reopens a terminal item on a newer
//! `source_version`).

use chrono::Utc;
use sea_orm::{ConnectionTrait, DatabaseTransaction};
use uuid::Uuid;

use super::digest;
use super::error::ControlError;
use super::rowutil::*;
use super::types::*;

/// `control_findings` column list — `f.`-prefixed aliases land on the
/// same names, so shared decoders work through joins.
pub(crate) const FINDING_COLS: &str =
    "finding_id::text AS finding_id, entity_id::text AS entity_id, \
     control_id::text AS control_id, dedupe_key, subject_kind, subject_id, state, \
     finding_version, metric::text AS metric, work_item_id::text AS work_item_id, \
     first_evaluation_id::text AS first_evaluation_id, \
     last_evaluation_id::text AS last_evaluation_id, opened_at, acked_by, \
     acked_at, ack_note, resolved_at, resolved_evaluation_id::text AS resolved_evaluation_id";

pub fn decode_finding(row: &sea_orm::QueryResult) -> Result<FindingRow, ControlError> {
    Ok(FindingRow {
        finding_id: req_uuid(opt_str(row, "finding_id")?, "finding_id")?,
        entity_id: req_uuid(opt_str(row, "entity_id")?, "entity_id")?,
        control_id: req_uuid(opt_str(row, "control_id")?, "control_id")?,
        dedupe_key: req_str(row, "dedupe_key")?,
        subject_kind: req_str(row, "subject_kind")?,
        subject_id: req_str(row, "subject_id")?,
        state: FindingState::parse(&req_str(row, "state")?)
            .ok_or_else(|| ControlError::dependency("finding_state_decode"))?,
        finding_version: opt_i64(row, "finding_version")?.unwrap_or(1),
        metric: opt_json(opt_str(row, "metric")?).unwrap_or(serde_json::Value::Null),
        work_item_id: opt_uuid(opt_str(row, "work_item_id")?, "work_item_id")?,
        first_evaluation_id: req_uuid(opt_str(row, "first_evaluation_id")?, "first_evaluation_id")?,
        last_evaluation_id: req_uuid(opt_str(row, "last_evaluation_id")?, "last_evaluation_id")?,
        opened_at: opt_ts(row, "opened_at")?.unwrap_or_else(Utc::now),
        acked_by: opt_str(row, "acked_by")?,
        acked_at: opt_ts(row, "acked_at")?,
        ack_note: opt_str(row, "ack_note")?,
        resolved_at: opt_ts(row, "resolved_at")?,
        resolved_evaluation_id: opt_uuid(
            opt_str(row, "resolved_evaluation_id")?,
            "resolved_evaluation_id",
        )?,
    })
}

/// Fetch one finding (entity-scoped).
pub async fn get(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    finding_id: Uuid,
) -> Result<Option<FindingRow>, ControlError> {
    let row = tx
        .query_one(stmt(
            &format!(
                "SELECT {FINDING_COLS} FROM control_findings \
                 WHERE entity_id = $1::uuid AND finding_id = $2::uuid"
            ),
            vec![entity_id.to_string().into(), finding_id.to_string().into()],
        ))
        .await?;
    row.as_ref().map(decode_finding).transpose()
}

/// Fetch by dedupe key (the anomaly signature).
pub async fn get_by_dedupe(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    dedupe_key: &str,
) -> Result<Option<FindingRow>, ControlError> {
    let row = tx
        .query_one(stmt(
            &format!(
                "SELECT {FINDING_COLS} FROM control_findings \
                 WHERE entity_id = $1::uuid AND dedupe_key = $2"
            ),
            vec![entity_id.to_string().into(), dedupe_key.into()],
        ))
        .await?;
    row.as_ref().map(decode_finding).transpose()
}

/// All unresolved findings of a control — the set a fresh evaluation
/// diffs against for evidence-driven resolution.
pub async fn open_for_control(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    control_id: Uuid,
) -> Result<Vec<FindingRow>, ControlError> {
    let rows = tx
        .query_all(stmt(
            &format!(
                "SELECT {FINDING_COLS} FROM control_findings \
                 WHERE entity_id = $1::uuid AND control_id = $2::uuid \
                   AND state IN ('OPEN','ACKED') ORDER BY dedupe_key"
            ),
            vec![entity_id.to_string().into(), control_id.to_string().into()],
        ))
        .await?;
    rows.iter().map(decode_finding).collect()
}

/// What a firing evaluation decided about one finding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FindingOutcome {
    /// New finding — first time this signature fired.
    Opened,
    /// Still firing — metric refreshed, nothing else changed.
    StillOpen,
    /// Still firing and acked — ack covers the observed value.
    StillAcked,
    /// RESOLVED→OPEN or ACKED→OPEN on material change — the finding
    /// version bumped (the work item reopens in place).
    Reopened,
}

/// Insert or refresh the finding for a firing subject. Returns the row
/// plus the outcome the materializer uses to pick the WorkItem write.
pub async fn upsert_firing(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    control_id: Uuid,
    subject: &AnomalySubject,
    evaluation_id: Uuid,
) -> Result<(FindingRow, FindingOutcome), ControlError> {
    let existing = get_by_dedupe(tx, entity_id, &subject.dedupe_key).await?;
    let Some(existing) = existing else {
        let id = digest::finding_identity(&entity_id, &subject.dedupe_key);
        let row = tx
            .query_one(stmt(
                &format!(
                    "INSERT INTO control_findings (finding_id, entity_id, control_id, \
                     dedupe_key, subject_kind, subject_id, state, finding_version, \
                     metric, first_evaluation_id, last_evaluation_id, opened_at) \
                     VALUES ($1::uuid,$2::uuid,$3::uuid,$4,$5,$6,'OPEN',1,$7::jsonb, \
                     $8::uuid,$8::uuid,NOW()) RETURNING {FINDING_COLS}"
                ),
                vec![
                    id.to_string().into(),
                    entity_id.to_string().into(),
                    control_id.to_string().into(),
                    subject.dedupe_key.clone().into(),
                    subject.subject_kind.clone().into(),
                    subject.subject_id.clone().into(),
                    json_bound(&subject.metric, "metric")?.into(),
                    evaluation_id.to_string().into(),
                ],
            ))
            .await?
            .ok_or_else(|| ControlError::dependency("finding_insert"))?;
        return Ok((decode_finding(&row)?, FindingOutcome::Opened));
    };

    // Material change = the anomaly's stable signature moved (amount,
    // members, group shape — never drifting counters like silence_secs,
    // which move every eval and must not un-ack the finding).
    let material_change = existing.metric.get("signature") != subject.metric.get("signature");
    let outcome = match (existing.state, material_change) {
        (FindingState::Resolved, _) => FindingOutcome::Reopened,
        (FindingState::Acked, true) => FindingOutcome::Reopened,
        (FindingState::Acked, false) => FindingOutcome::StillAcked,
        (FindingState::Open, _) => FindingOutcome::StillOpen,
    };
    let (new_state, bump) = match outcome {
        FindingOutcome::Reopened => ("OPEN", true),
        FindingOutcome::StillAcked => ("ACKED", false),
        _ => ("OPEN", false),
    };
    let row = tx
        .query_one(stmt(
            &format!(
                "UPDATE control_findings SET state = $3, \
                 finding_version = finding_version + $4::bigint, \
                 metric = $5::jsonb, last_evaluation_id = $6::uuid, \
                 resolved_at = NULL, resolved_evaluation_id = NULL, \
                 updated_at = NOW(), row_version = row_version + 1 \
                 WHERE finding_id = $1::uuid AND entity_id = $2::uuid \
                 RETURNING {FINDING_COLS}"
            ),
            vec![
                existing.finding_id.to_string().into(),
                entity_id.to_string().into(),
                new_state.into(),
                if bump { 1i64 } else { 0i64 }.into(),
                json_bound(&subject.metric, "metric")?.into(),
                evaluation_id.to_string().into(),
            ],
        ))
        .await?
        .ok_or_else(|| ControlError::version_conflict("control_findings", existing.finding_id))?;
    Ok((decode_finding(&row)?, outcome))
}

/// The anomaly still fires but the linked WorkItem went terminal — P10's
/// transition guard freezes RESOLVED/DISMISSED/SUPERSEDED rows, so the
/// alert comes back as a superseding item under a rotated dedupe key
/// (`{dedupe}#v{finding_version}`). Bump the version and unlink so the
/// materializer creates the successor.
pub async fn rotate_for_refire(
    tx: &DatabaseTransaction,
    finding: &FindingRow,
) -> Result<FindingRow, ControlError> {
    let row = tx
        .query_one(stmt(
            &format!(
                "UPDATE control_findings SET finding_version = finding_version + 1, \
                 work_item_id = NULL, updated_at = NOW(), \
                 row_version = row_version + 1 \
                 WHERE finding_id = $1::uuid RETURNING {FINDING_COLS}"
            ),
            vec![finding.finding_id.to_string().into()],
        ))
        .await?
        .ok_or_else(|| ControlError::not_found("control_findings", finding.finding_id))?;
    decode_finding(&row)
}

/// Attach the materialized work item to the finding.
pub async fn link_work_item(
    tx: &DatabaseTransaction,
    finding_id: Uuid,
    work_item_id: Uuid,
) -> Result<(), ControlError> {
    tx.execute(stmt(
        "UPDATE control_findings SET work_item_id = $2::uuid, updated_at = NOW(), \
         row_version = row_version + 1 WHERE finding_id = $1::uuid",
        vec![
            finding_id.to_string().into(),
            work_item_id.to_string().into(),
        ],
    ))
    .await?;
    Ok(())
}

/// Evidence-driven resolution: the finding's anomaly was absent from the
/// fresh source read → RESOLVED, stamped with the clean evaluation.
pub async fn resolve(
    tx: &DatabaseTransaction,
    finding: &FindingRow,
    evaluation_id: Uuid,
) -> Result<(), ControlError> {
    tx.execute(stmt(
        "UPDATE control_findings SET state = 'RESOLVED', resolved_at = NOW(), \
         resolved_evaluation_id = $2::uuid, last_evaluation_id = $2::uuid, \
         updated_at = NOW(), row_version = row_version + 1 \
         WHERE finding_id = $1::uuid",
        vec![
            finding.finding_id.to_string().into(),
            evaluation_id.to_string().into(),
        ],
    ))
    .await?;
    Ok(())
}

/// Record an acknowledgement — state OPEN|ACKED → ACKED; never RESOLVED.
/// Returns the updated row.
pub async fn acknowledge(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    finding_id: Uuid,
    acked_by: &str,
    note: Option<&str>,
) -> Result<FindingRow, ControlError> {
    let row = tx
        .query_one(stmt(
            &format!(
                "SELECT {FINDING_COLS} FROM control_findings \
                 WHERE entity_id = $1::uuid AND finding_id = $2::uuid FOR UPDATE"
            ),
            vec![entity_id.to_string().into(), finding_id.to_string().into()],
        ))
        .await?
        .ok_or_else(|| ControlError::not_found("control_findings", finding_id))?;
    let finding = decode_finding(&row)?;
    if finding.state == FindingState::Resolved {
        return Err(ControlError::forbidden("finding_already_resolved"));
    }
    let row = tx
        .query_one(stmt(
            &format!(
                "UPDATE control_findings SET state = 'ACKED', acked_by = $3, \
                 acked_at = NOW(), ack_note = $4, updated_at = NOW(), \
                 row_version = row_version + 1 \
                 WHERE finding_id = $1::uuid AND entity_id = $2::uuid \
                 RETURNING {FINDING_COLS}"
            ),
            vec![
                finding_id.to_string().into(),
                entity_id.to_string().into(),
                acked_by.into(),
                note.map(|n| n.chars().take(512).collect::<String>()).into(),
            ],
        ))
        .await?
        .ok_or_else(|| ControlError::version_conflict("control_findings", finding_id))?;
    decode_finding(&row)
}
