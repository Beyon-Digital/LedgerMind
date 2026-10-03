//! The §15.1 typed source queries — each control binds one deterministic,
//! read-only observation over accepted source tables. Sources return a
//! [`SourceObservation`]: a freshness watermark over the whole source
//! (unfiltered — liveness, not anomaly age), the subjects that pass the
//! policy thresholds at the cutoff, and stats explaining the verdict.
//!
//! Controls observe; they do not execute. Every query here is a SELECT —
//! no source table is ever written by an evaluation.

use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DatabaseTransaction};
use serde_json::{json, Value};
use uuid::Uuid;

use super::error::ControlError;
use super::rowutil::*;
use super::types::*;

/// Tables each source reads — `to_regclass` probed before evaluation so a
/// missing source reports `UNAVAILABLE(source_missing)`, never CLEAN.
fn required_tables(source: ControlSource) -> &'static [&'static str] {
    match source {
        ControlSource::ConnectorFreshness => &["provider_connections", "provider_events"],
        ControlSource::UnmatchedResidual => &["payment_records", "bank_statement_lines"],
        ControlSource::OverdueWork => &["work_items"],
        ControlSource::MissingEvidence => &["payment_records"],
        ControlSource::DuplicateRisk => &["bank_statement_lines", "payment_records"],
        ControlSource::FailedExecution => &["dead_letters"],
        ControlSource::PeriodBlocker => &["fiscal_periods", "books"],
        ControlSource::ProjectionParity => &["books", "book_journals", "projected_ledger_entries"],
    }
}

/// Whether every table a source needs exists (unqualified — the
/// connection is already `search_path`-scoped).
pub async fn source_tables_present(
    tx: &DatabaseTransaction,
    source: ControlSource,
) -> Result<bool, ControlError> {
    for table in required_tables(source) {
        let row = tx
            .query_one(stmt(
                "SELECT to_regclass($1)::text IS NOT NULL AS present",
                vec![(*table).into()],
            ))
            .await?
            .ok_or_else(|| ControlError::dependency("regclass_probe"))?;
        let present: Option<bool> = row
            .try_get::<Option<bool>>("", "present")
            .map_err(ControlError::storage)?;
        if present != Some(true) {
            return Ok(false);
        }
    }
    Ok(true)
}

pub(crate) fn param_i64(params: &Value, key: &str, default: i64) -> i64 {
    params.get(key).and_then(|v| v.as_i64()).unwrap_or(default)
}

pub(crate) fn param_decimal(params: &Value, key: &str) -> Option<Decimal> {
    params
        .get(key)
        .and_then(|v| v.as_str())
        .and_then(|s| s.parse::<Decimal>().ok())
}

pub(crate) fn ctrl_key(control_key: &str, subject: &str) -> String {
    format!("{}{}:{}", CTRL_PREFIX, control_key, subject)
}

pub(crate) fn subject_title(control_key: &str) -> String {
    format!("workitem.control.{control_key}")
}

/// Evaluate one source at `cutoff` under `params`.
pub async fn observe(
    tx: &DatabaseTransaction,
    source: ControlSource,
    control_key: &str,
    entity_id: Uuid,
    cutoff: DateTime<Utc>,
    params: &Value,
) -> Result<SourceObservation, ControlError> {
    let (subjects, watermark, stats) = match source {
        ControlSource::ConnectorFreshness => {
            connector_freshness(tx, control_key, entity_id, cutoff, params).await?
        }
        ControlSource::UnmatchedResidual => {
            unmatched_residual(tx, control_key, entity_id, cutoff, params).await?
        }
        ControlSource::OverdueWork => {
            overdue_work(tx, control_key, entity_id, cutoff, params).await?
        }
        ControlSource::MissingEvidence => {
            missing_evidence(tx, control_key, entity_id, cutoff, params).await?
        }
        ControlSource::DuplicateRisk => {
            duplicate_risk(tx, control_key, entity_id, cutoff, params).await?
        }
        ControlSource::FailedExecution => {
            failed_execution(tx, control_key, entity_id, cutoff, params).await?
        }
        ControlSource::PeriodBlocker => {
            period_blocker(tx, control_key, entity_id, cutoff, params).await?
        }
        ControlSource::ProjectionParity => {
            projection_parity(tx, control_key, entity_id, cutoff, params).await?
        }
    };
    Ok(SourceObservation {
        watermark,
        subjects,
        stats,
    })
}

async fn max_ts(
    tx: &DatabaseTransaction,
    sql: &str,
) -> Result<Option<DateTime<Utc>>, ControlError> {
    let row = tx.query_one(stmt(sql, vec![])).await?;
    let Some(row) = row else { return Ok(None) };
    opt_ts(&row, "wm")
}

// ---------------------------------------------------------------------------
// connector-freshness — ACTIVE provider_connections silent beyond
// max_silence_secs (last heartbeat = latest provider_events.received_at,
// falling back to the connection's own created_at when it never heard).
// ---------------------------------------------------------------------------

async fn connector_freshness(
    tx: &DatabaseTransaction,
    control_key: &str,
    entity_id: Uuid,
    cutoff: DateTime<Utc>,
    params: &Value,
) -> Result<(Vec<AnomalySubject>, Option<DateTime<Utc>>, Value), ControlError> {
    let max_silence = param_i64(params, "max_silence_secs", 86_400);
    let rows = tx
        .query_all(stmt(
            "SELECT c.connection_id::text AS id, c.provider, c.connection_key, \
             GREATEST(MAX(e.received_at), c.created_at) AS last_activity, \
             c.updated_at, \
             EXTRACT(EPOCH FROM ($2::timestamptz - GREATEST(MAX(e.received_at), c.created_at)))::bigint AS silence_secs \
             FROM provider_connections c \
             LEFT JOIN provider_events e ON e.connection_id = c.connection_id \
             WHERE c.entity_id = $1::uuid AND c.status = 'ACTIVE'::psp_connection_status \
             GROUP BY c.connection_id, c.provider, c.connection_key, c.created_at, c.updated_at",
            vec![
                entity_id.to_string().into(),
                cutoff.to_rfc3339().into(),
            ],
        ))
        .await?;
    let mut subjects = Vec::new();
    let mut observed: Vec<String> = Vec::new();
    for row in &rows {
        let id = req_str(row, "id")?;
        let provider = req_str(row, "provider")?;
        let conn_key = req_str(row, "connection_key")?;
        let last_activity = opt_ts(row, "last_activity")?;
        let silence = opt_i64(row, "silence_secs")?.unwrap_or(0);
        observed.push(format!("{provider}/{conn_key}:{silence}s"));
        if silence > max_silence {
            subjects.push(AnomalySubject {
                dedupe_key: ctrl_key(control_key, &id),
                subject_kind: "provider_connections".into(),
                subject_id: id.clone(),
                work_item_version: None,
                metric: json!({
                    "signature": { "connection": id.clone() },
                    "provider": provider,
                    "connection_key": conn_key,
                    "last_activity": last_activity.map(|t| t.to_rfc3339()),
                    "silence_secs": silence,
                    "threshold_secs": max_silence,
                }),
                reason_code: "CONNECTOR_STALE",
                title_key: subject_title(control_key),
                due_at: None,
            });
        }
    }
    let watermark = max_ts(
        tx,
        &format!(
            "SELECT MAX(wm) AS wm FROM ( \
             SELECT GREATEST(MAX(e.received_at), c.updated_at) AS wm \
             FROM provider_connections c \
             LEFT JOIN provider_events e ON e.connection_id = c.connection_id \
             WHERE c.entity_id = '{entity_id}'::uuid \
             GROUP BY c.connection_id, c.updated_at) q"
        ),
    )
    .await?;
    Ok((
        subjects,
        watermark,
        json!({ "connections_seen": rows.len(), "observed": observed }),
    ))
}

// ---------------------------------------------------------------------------
// unmatched-residual — RECORDED payments with unapplied_amount > 0 and
// QUEUED bank_statement_lines, each aged past min_age_secs.
// ---------------------------------------------------------------------------

async fn unmatched_residual(
    tx: &DatabaseTransaction,
    control_key: &str,
    entity_id: Uuid,
    cutoff: DateTime<Utc>,
    params: &Value,
) -> Result<(Vec<AnomalySubject>, Option<DateTime<Utc>>, Value), ControlError> {
    let min_age = param_i64(params, "min_age_secs", 604_800);
    let min_amount = param_decimal(params, "min_amount").unwrap_or(Decimal::ZERO);
    let rows = tx
        .query_all(stmt(
            "SELECT 'payment' AS kind, p.payment_id::text AS id, \
             p.unapplied_amount::text AS amount, p.currency, p.party_id::text AS party, \
             p.created_at AS at, \
             EXTRACT(EPOCH FROM ($2::timestamptz - p.created_at))::bigint AS age_secs \
             FROM payment_records p \
             WHERE p.entity_id = $1::uuid AND p.lifecycle = 'RECORDED' \
               AND p.unapplied_amount > 0 \
               AND p.created_at <= $2::timestamptz - ($3::bigint * interval '1 second') \
             UNION ALL \
             SELECT 'bankline', l.bank_line_id::text, l.amount::text, l.currency, NULL, \
             l.committed_at, \
             EXTRACT(EPOCH FROM ($2::timestamptz - l.committed_at))::bigint \
             FROM bank_statement_lines l \
             WHERE l.entity_id = $1::uuid AND l.recon_status = 'QUEUED' \
               AND l.committed_at <= $2::timestamptz - ($3::bigint * interval '1 second')",
            vec![
                entity_id.to_string().into(),
                cutoff.to_rfc3339().into(),
                min_age.into(),
            ],
        ))
        .await?;
    let mut subjects = Vec::new();
    for row in &rows {
        let kind = req_str(row, "kind")?;
        let id = req_str(row, "id")?;
        let amount: Decimal = req_str(row, "amount")?
            .parse()
            .map_err(|_| ControlError::dependency("residual_amount_decode"))?;
        if kind == "payment" && amount < min_amount {
            continue;
        }
        let currency = req_str(row, "currency")?;
        let age = opt_i64(row, "age_secs")?.unwrap_or(0);
        let (subject_kind, suffix) = if kind == "payment" {
            ("payment_records", format!("payment:{id}"))
        } else {
            ("bank_statement_lines", format!("bankline:{id}"))
        };
        subjects.push(AnomalySubject {
            dedupe_key: ctrl_key(control_key, &suffix),
            subject_kind: subject_kind.into(),
            subject_id: id,
            work_item_version: None,
            metric: json!({
                "signature": { "kind": kind, "amount": amount.normalize().to_string() },
                "kind": kind,
                "amount": amount.normalize().to_string(),
                "currency": currency,
                "age_secs": age,
                "min_age_secs": min_age,
            }),
            reason_code: "RESIDUAL_AGED",
            title_key: subject_title(control_key),
            due_at: None,
        });
    }
    let watermark = max_ts(
        tx,
        &format!(
            "SELECT MAX(at) AS wm FROM ( \
             SELECT MAX(created_at) AS at FROM payment_records WHERE entity_id = '{entity_id}'::uuid \
             UNION ALL \
             SELECT MAX(committed_at) FROM bank_statement_lines WHERE entity_id = '{entity_id}'::uuid) q"
        ),
    )
    .await?;
    Ok((
        subjects,
        watermark,
        json!({ "candidates_seen": rows.len() }),
    ))
}

// ---------------------------------------------------------------------------
// overdue-work — non-terminal work items past due_at + grace. Control
// findings themselves are excluded (controls never police their own
// alerts — that would be a feedback loop).
// ---------------------------------------------------------------------------

async fn overdue_work(
    tx: &DatabaseTransaction,
    control_key: &str,
    entity_id: Uuid,
    cutoff: DateTime<Utc>,
    params: &Value,
) -> Result<(Vec<AnomalySubject>, Option<DateTime<Utc>>, Value), ControlError> {
    let grace = param_i64(params, "grace_secs", 0);
    let rows = tx
        .query_all(stmt(
            "SELECT work_item_id::text AS id, item_type, status::text AS status, \
             due_at, \
             EXTRACT(EPOCH FROM ($2::timestamptz - due_at))::bigint AS overdue_secs \
             FROM work_items \
             WHERE entity_id = $1::uuid \
               AND item_type <> 'CONTROL_FINDING' \
               AND status::text IN ('OPEN','IN_PROGRESS','BLOCKED','SNOOZED') \
               AND due_at IS NOT NULL \
               AND due_at < $2::timestamptz - ($3::bigint * interval '1 second')",
            vec![
                entity_id.to_string().into(),
                cutoff.to_rfc3339().into(),
                grace.into(),
            ],
        ))
        .await?;
    let mut subjects = Vec::new();
    for row in &rows {
        let id = req_str(row, "id")?;
        let item_type = req_str(row, "item_type")?;
        let status = req_str(row, "status")?;
        let due = opt_ts(row, "due_at")?;
        let overdue = opt_i64(row, "overdue_secs")?.unwrap_or(0);
        subjects.push(AnomalySubject {
            dedupe_key: ctrl_key(control_key, &id),
            subject_kind: "work_items".into(),
            subject_id: id.clone(),
            work_item_version: None,
            metric: json!({
                "signature": { "item_type": item_type, "due_at": due.map(|t| t.to_rfc3339()) },
                "item_type": item_type,
                "status": status,
                "due_at": due.map(|t| t.to_rfc3339()),
                "overdue_secs": overdue,
                "grace_secs": grace,
            }),
            reason_code: "WORK_OVERDUE",
            title_key: subject_title(control_key),
            due_at: due,
        });
    }
    let watermark = max_ts(
        tx,
        &format!(
            "SELECT MAX(updated_at) AS wm FROM work_items \
             WHERE entity_id = '{entity_id}'::uuid AND item_type <> 'CONTROL_FINDING'"
        ),
    )
    .await?;
    Ok((subjects, watermark, json!({ "overdue_seen": rows.len() })))
}

// ---------------------------------------------------------------------------
// missing-evidence — RECORDED payments without an evidence link, aged
// past min_age_secs and at/above min_amount.
// ---------------------------------------------------------------------------

async fn missing_evidence(
    tx: &DatabaseTransaction,
    control_key: &str,
    entity_id: Uuid,
    cutoff: DateTime<Utc>,
    params: &Value,
) -> Result<(Vec<AnomalySubject>, Option<DateTime<Utc>>, Value), ControlError> {
    let min_age = param_i64(params, "min_age_secs", 86_400);
    let min_amount = param_decimal(params, "min_amount").unwrap_or(Decimal::ZERO);
    let rows = tx
        .query_all(stmt(
            "SELECT payment_id::text AS id, amount::text AS amount, currency, \
             direction, party_id::text AS party, unapplied_amount::text AS unapplied, \
             created_at, \
             EXTRACT(EPOCH FROM ($2::timestamptz - created_at))::bigint AS age_secs \
             FROM payment_records \
             WHERE entity_id = $1::uuid AND lifecycle = 'RECORDED' \
               AND evidence_id IS NULL \
               AND amount >= $4::numeric \
               AND created_at <= $2::timestamptz - ($3::bigint * interval '1 second')",
            vec![
                entity_id.to_string().into(),
                cutoff.to_rfc3339().into(),
                min_age.into(),
                min_amount.to_string().into(),
            ],
        ))
        .await?;
    let mut subjects = Vec::new();
    for row in &rows {
        let id = req_str(row, "id")?;
        let amount = req_str(row, "amount")?;
        let currency = req_str(row, "currency")?;
        let direction = req_str(row, "direction")?;
        let party = opt_str(row, "party")?;
        let unapplied = opt_str(row, "unapplied")?;
        let age = opt_i64(row, "age_secs")?.unwrap_or(0);
        subjects.push(AnomalySubject {
            dedupe_key: ctrl_key(control_key, &id),
            subject_kind: "payment_records".into(),
            subject_id: id,
            work_item_version: None,
            metric: json!({
                "signature": {
                    "amount": amount,
                    "party_id": party,
                    "unapplied_amount": unapplied,
                },
                "amount": amount,
                "currency": currency,
                "direction": direction,
                "party_id": party,
                "unapplied_amount": unapplied,
                "age_secs": age,
            }),
            reason_code: "EVIDENCE_MISSING",
            title_key: subject_title(control_key),
            due_at: None,
        });
    }
    let watermark = max_ts(
        tx,
        &format!(
            "SELECT MAX(created_at) AS wm FROM payment_records \
             WHERE entity_id = '{entity_id}'::uuid"
        ),
    )
    .await?;
    Ok((
        subjects,
        watermark,
        json!({ "unevidenced_seen": rows.len() }),
    ))
}

// ---------------------------------------------------------------------------
// duplicate-risk — ambiguous bank-line fingerprint groups and same-value
// payment groups (party+kind+amount+currency+date ≥ min_group_size).
// ---------------------------------------------------------------------------

async fn duplicate_risk(
    tx: &DatabaseTransaction,
    control_key: &str,
    entity_id: Uuid,
    cutoff: DateTime<Utc>,
    params: &Value,
) -> Result<(Vec<AnomalySubject>, Option<DateTime<Utc>>, Value), ControlError> {
    let min_group = param_i64(params, "min_group_size", 2);
    let _ = cutoff;
    let rows = tx
        .query_all(stmt(
            "SELECT 'bankgroup' AS kind, bank_account_id::text AS acct, \
             line_fingerprint AS grp, COUNT(*)::bigint AS n, MAX(committed_at) AS at, \
             string_agg(bank_line_id::text, ',' ORDER BY bank_line_id) AS members \
             FROM bank_statement_lines \
             WHERE entity_id = $1::uuid AND ambiguous \
             GROUP BY bank_account_id, line_fingerprint HAVING COUNT(*) >= $2::bigint \
             UNION ALL \
             SELECT 'paygroup', NULL, \
             md5(party_id::text || ':' || kind || ':' || amount::text || ':' || \
                 currency || ':' || accounting_date::text), \
             COUNT(*)::bigint, MAX(created_at), \
             string_agg(payment_id::text, ',' ORDER BY payment_id) \
             FROM payment_records \
             WHERE entity_id = $1::uuid AND lifecycle = 'RECORDED' \
             GROUP BY party_id, kind, amount, currency, accounting_date \
             HAVING COUNT(*) >= $2::bigint",
            vec![entity_id.to_string().into(), min_group.into()],
        ))
        .await?;
    let mut subjects = Vec::new();
    for row in &rows {
        let kind = req_str(row, "kind")?;
        let acct = opt_str(row, "acct")?.unwrap_or_else(|| "-".to_string());
        let grp = req_str(row, "grp")?;
        let n = opt_i64(row, "n")?.unwrap_or(0);
        let members: Vec<String> = opt_str(row, "members")?
            .map(|s| s.split(',').map(|m| m.to_string()).collect())
            .unwrap_or_default();
        let (subject_kind, group_key, sid) = if kind == "bankgroup" {
            (
                "bank_line_group",
                format!("bank:{acct}:{grp}"),
                format!("{acct}:{grp}"),
            )
        } else {
            ("payment_group", format!("pay:{grp}"), grp.clone())
        };
        subjects.push(AnomalySubject {
            dedupe_key: ctrl_key(control_key, &group_key),
            subject_kind: subject_kind.into(),
            subject_id: sid,
            work_item_version: Some(n),
            metric: json!({
                "signature": { "members": members },
                "kind": kind,
                "count": n,
                "min_group_size": min_group,
                "members": &members[..members.len().min(8)],
            }),
            reason_code: "DUPLICATE_SUSPECT",
            title_key: subject_title(control_key),
            due_at: None,
        });
    }
    let watermark = max_ts(
        tx,
        &format!(
            "SELECT MAX(at) AS wm FROM ( \
             SELECT MAX(committed_at) AS at FROM bank_statement_lines WHERE entity_id = '{entity_id}'::uuid \
             UNION ALL \
             SELECT MAX(created_at) FROM payment_records WHERE entity_id = '{entity_id}'::uuid) q"
        ),
    )
    .await?;
    Ok((subjects, watermark, json!({ "groups_seen": rows.len() })))
}

// ---------------------------------------------------------------------------
// failed-execution — unresolved dead_letters rows (P08's canonical
// permanent-failure surface). Dedupe keys converge on P10's
// `dead-letter:<id>` so the alert and the projector's item are ONE row.
// ---------------------------------------------------------------------------

async fn failed_execution(
    tx: &DatabaseTransaction,
    control_key: &str,
    entity_id: Uuid,
    cutoff: DateTime<Utc>,
    params: &Value,
) -> Result<(Vec<AnomalySubject>, Option<DateTime<Utc>>, Value), ControlError> {
    let min_age = param_i64(params, "min_age_secs", 0);
    let _ = control_key;
    let rows = tx
        .query_all(stmt(
            "SELECT dead_letter_id::text AS id, source_kind, source_id::text AS sid, \
             reason_code, recorded_at, \
             EXTRACT(EPOCH FROM ($2::timestamptz - recorded_at))::bigint AS age_secs \
             FROM dead_letters \
             WHERE resolved_at IS NULL \
               AND (entity_id = $1::uuid OR entity_id IS NULL) \
               AND recorded_at <= $2::timestamptz - ($3::bigint * interval '1 second')",
            vec![
                entity_id.to_string().into(),
                cutoff.to_rfc3339().into(),
                min_age.into(),
            ],
        ))
        .await?;
    let mut subjects = Vec::new();
    for row in &rows {
        let id = req_str(row, "id")?;
        let source_kind = req_str(row, "source_kind")?;
        let sid = opt_str(row, "sid")?;
        let reason = req_str(row, "reason_code")?;
        let age = opt_i64(row, "age_secs")?.unwrap_or(0);
        subjects.push(AnomalySubject {
            // Converge on P10's projector key — the dead-letter alert is
            // one WorkItem whoever raised it.
            dedupe_key: format!("dead-letter:{id}"),
            subject_kind: "dead_letters".into(),
            subject_id: id,
            work_item_version: None,
            metric: json!({
                "signature": { "source_kind": source_kind, "source_id": sid },
                "source_kind": source_kind,
                "source_id": sid,
                "reason_code": reason,
                "age_secs": age,
                "min_age_secs": min_age,
            }),
            reason_code: "EXECUTION_DEAD",
            title_key: "workitem.dead_letter.review".into(),
            due_at: None,
        });
    }
    let watermark = max_ts(
        tx,
        &format!(
            "SELECT MAX(recorded_at) AS wm FROM dead_letters \
             WHERE entity_id = '{entity_id}'::uuid OR entity_id IS NULL"
        ),
    )
    .await?;
    Ok((
        subjects,
        watermark,
        json!({ "dead_letters_seen": rows.len() }),
    ))
}

// ---------------------------------------------------------------------------
// period-blocker — fiscal periods on the entity's books still open past
// end_date + grace_days.
// ---------------------------------------------------------------------------

async fn period_blocker(
    tx: &DatabaseTransaction,
    control_key: &str,
    entity_id: Uuid,
    cutoff: DateTime<Utc>,
    params: &Value,
) -> Result<(Vec<AnomalySubject>, Option<DateTime<Utc>>, Value), ControlError> {
    let grace_days = param_i64(params, "grace_days", 5);
    let rows = tx
        .query_all(stmt(
            "SELECT p.id::text AS id, p.name, p.state, p.end_date, \
             ($2::date - p.end_date)::bigint AS days_past \
             FROM fiscal_periods p JOIN books b ON b.id = p.book_id \
             WHERE b.entity_id = $1::uuid AND p.state NOT IN ('CLOSED','LOCKED') \
               AND p.end_date < $2::date - ($3::bigint * interval '1 day')",
            vec![
                entity_id.to_string().into(),
                cutoff.date_naive().to_string().into(),
                grace_days.into(),
            ],
        ))
        .await?;
    let mut subjects = Vec::new();
    for row in &rows {
        let id = req_str(row, "id")?;
        let name = req_str(row, "name")?;
        let state = req_str(row, "state")?;
        let days = opt_i64(row, "days_past")?.unwrap_or(0);
        let end: Option<chrono::NaiveDate> = row
            .try_get::<Option<chrono::NaiveDate>>("", "end_date")
            .map_err(ControlError::storage)?;
        subjects.push(AnomalySubject {
            dedupe_key: ctrl_key(control_key, &id),
            subject_kind: "fiscal_periods".into(),
            subject_id: id,
            work_item_version: None,
            metric: json!({
                "signature": { "state": state, "end_date": end.map(|d| d.to_string()) },
                "period": name,
                "state": state,
                "end_date": end.map(|d| d.to_string()),
                "days_past_end": days,
                "grace_days": grace_days,
            }),
            reason_code: "PERIOD_UNCLOSED",
            title_key: subject_title(control_key),
            due_at: end
                .and_then(|d| d.and_hms_opt(0, 0, 0))
                .map(|t| t.and_utc()),
        });
    }
    let watermark = max_ts(
        tx,
        &format!(
            "SELECT MAX(p.updated_at) AS wm FROM fiscal_periods p \
             JOIN books b ON b.id = p.book_id WHERE b.entity_id = '{entity_id}'::uuid"
        ),
    )
    .await?;
    Ok((
        subjects,
        watermark,
        json!({ "open_periods_seen": rows.len() }),
    ))
}

// ---------------------------------------------------------------------------
// projection-parity — for the ACTIVE PRIMARY book, the symmetric
// difference between book_journals.source_event_id and
// projected_ledger_entries.source_event_id must be ≤ max_divergence.
// ---------------------------------------------------------------------------

async fn projection_parity(
    tx: &DatabaseTransaction,
    control_key: &str,
    entity_id: Uuid,
    cutoff: DateTime<Utc>,
    params: &Value,
) -> Result<(Vec<AnomalySubject>, Option<DateTime<Utc>>, Value), ControlError> {
    let max_divergence = param_i64(params, "max_divergence", 0);
    let sample = param_i64(params, "subject_sample", 16);
    let _ = cutoff;

    let books = tx
        .query_all(stmt(
            "SELECT id::text AS id, code FROM books \
             WHERE entity_id = $1::uuid AND kind = 'PRIMARY' AND lifecycle = 'ACTIVE'",
            vec![entity_id.to_string().into()],
        ))
        .await?;

    let mut subjects = Vec::new();
    let mut book_stats = Vec::new();
    for brow in &books {
        let book_id = req_str(brow, "id")?;
        let missing_in_projected = tx
            .query_all(stmt(
                "SELECT DISTINCT j.source_event_id::text AS sid \
                 FROM book_journals j WHERE j.book_id = $1::uuid \
                   AND j.source_event_id NOT IN \
                     (SELECT e.source_event_id FROM projected_ledger_entries e)",
                vec![book_id.clone().into()],
            ))
            .await?;
        let missing_in_books = tx
            .query_all(stmt(
                "SELECT DISTINCT e.source_event_id::text AS sid \
                 FROM projected_ledger_entries e \
                 WHERE e.source_event_id NOT IN \
                     (SELECT j.source_event_id FROM book_journals j \
                      WHERE j.book_id = $1::uuid)",
                vec![book_id.clone().into()],
            ))
            .await?;
        let m1: Vec<String> = missing_in_projected
            .iter()
            .map(|r| req_str(r, "sid"))
            .collect::<Result<_, _>>()?;
        let m2: Vec<String> = missing_in_books
            .iter()
            .map(|r| req_str(r, "sid"))
            .collect::<Result<_, _>>()?;
        let divergence = (m1.len() + m2.len()) as i64;
        book_stats.push(json!({
            "book_id": book_id,
            "missing_in_projected": m1.len(),
            "missing_in_books": m2.len(),
        }));
        if divergence > max_divergence {
            let mut sampled: Vec<&String> = m1.iter().take(sample as usize).collect();
            sampled.extend(m2.iter().take(sample as usize));
            subjects.push(AnomalySubject {
                dedupe_key: ctrl_key(control_key, &book_id),
                subject_kind: "books".into(),
                subject_id: book_id.clone(),
                work_item_version: Some(divergence),
                metric: json!({
                    "signature": { "missing_in_projected": m1.len(), "missing_in_books": m2.len() },
                    "book_id": book_id,
                    "missing_in_projected": m1.len(),
                    "missing_in_books": m2.len(),
                    "divergence": divergence,
                    "max_divergence": max_divergence,
                    "sampled_event_ids": sampled,
                }),
                reason_code: "PARITY_DIVERGENT",
                title_key: subject_title(control_key),
                due_at: None,
            });
        }
    }
    let watermark = max_ts(
        tx,
        &format!(
            "SELECT MAX(at) AS wm FROM ( \
             SELECT MAX(created_at) AS at FROM book_journals WHERE entity_id = '{entity_id}'::uuid \
             UNION ALL \
             SELECT MAX(posted_at) FROM projected_ledger_entries) q"
        ),
    )
    .await?;
    Ok((
        subjects,
        watermark,
        json!({ "books_checked": books.len(), "per_book": book_stats }),
    ))
}
