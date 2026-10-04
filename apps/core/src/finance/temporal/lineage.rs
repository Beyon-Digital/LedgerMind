//! Source lineage drilldown (§9.2, §15.2): figure → journal lines →
//! journal → command receipt → command effects → source event →
//! migration classification → P09 evidence edges → reversal parent.
//!
//! Honesty rules (§15.2 + the P11 convention this builds on):
//! * every hop carries `present: true|false` — a missing hop is an
//!   explicit absence, never a fabricated row;
//! * `provenance` classifies what the chain actually found:
//!   `BACKFILLED` (a `migration_event_map` MAPPED/ACCOUNTED row —
//!   retained legacy replayed onto the book), `POSTED` (live command
//!   chain intact), `PARTIAL` (some hops absent), `UNKNOWN` (no command
//!   lineage retained at all);
//! * evidence edges bound to `created_at <= recorded_at` when the
//!   figure is pinned to a manifest — the same manifest answers the
//!   same lineage picture.

use chrono::{DateTime, Utc};
use sea_orm::{ConnectionTrait, DatabaseTransaction};
use serde_json::{json, Value};
use uuid::Uuid;

use super::error::TemporalError;
use super::manifest;
use super::rowutil::{opt_str, opt_uuid, req_str, stmt};
use super::types::{LineageSpec, Provenance, MAX_LINEAGE_LINES};

fn ts_opt(row: &sea_orm::QueryResult, col: &str) -> Result<Option<String>, TemporalError> {
    let t: Option<DateTime<Utc>> = row.try_get("", col).map_err(TemporalError::storage)?;
    Ok(t.map(crate::render::format_utc_isoformat))
}

/// The resolved figure: which journals the drilldown explains.
struct Figure {
    label: Value,
    journal_ids: Vec<Uuid>,
    /// Heads bound applied to line/journal selection (manifest-pinned).
    #[allow(dead_code)]
    heads: Option<std::collections::BTreeMap<Uuid, i64>>,
    /// Evidence-edge time bound from the manifest (`recorded_at`).
    recorded_at: Option<DateTime<Utc>>,
}

async fn resolve_figure(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    spec: &LineageSpec,
) -> Result<Figure, TemporalError> {
    match (
        spec.journal_id,
        spec.line_id,
        spec.manifest_id,
        spec.account_id,
    ) {
        (Some(j), None, None, None) => Ok(Figure {
            label: json!({"kind": "journal", "journal_id": j.to_string()}),
            journal_ids: vec![j],
            heads: None,
            recorded_at: None,
        }),
        (None, Some(l), None, None) => {
            let row = tx
                .query_one(stmt(
                    "SELECT journal_id::text AS j FROM book_journal_lines \
                     WHERE id = $1::uuid",
                    vec![l.to_string().into()],
                ))
                .await?;
            let jid = row
                .and_then(|r| opt_uuid(&r, "j").ok().flatten())
                .ok_or_else(|| TemporalError::not_found("book_journal_lines", l))?;
            Ok(Figure {
                label: json!({"kind": "journal_line", "line_id": l.to_string()}),
                journal_ids: vec![jid],
                heads: None,
                recorded_at: None,
            })
        }
        (None, None, Some(m), Some(acct)) => {
            let man = manifest::load(tx, entity_id, m)
                .await?
                .ok_or_else(|| TemporalError::not_found("temporal_snapshot_manifests", m))?;
            let heads_json = super::types::RecordedCutoff {
                heads: man.heads.clone(),
                recorded_at: man.recorded_at,
                pg_snapshot: man.pg_snapshot.clone(),
            }
            .heads_json()
            .to_string();
            let rows = tx
                .query_all(stmt(
                    "SELECT DISTINCT l.journal_id::text AS jid \
                     FROM book_journal_lines l \
                     JOIN book_journals j ON j.id = l.journal_id \
                     JOIN jsonb_to_recordset($1::jsonb) AS hh(book_id uuid, head bigint) \
                       ON hh.book_id = l.book_id AND j.head_seq <= hh.head \
                     WHERE j.entity_id = $2::uuid AND l.account_id = $3::uuid \
                       AND l.accounting_date <= $4::date \
                     ORDER BY jid LIMIT $5",
                    vec![
                        heads_json.into(),
                        entity_id.to_string().into(),
                        acct.to_string().into(),
                        man.accounting_cutoff.format("%Y-%m-%d").to_string().into(),
                        MAX_LINEAGE_LINES.into(),
                    ],
                ))
                .await?;
            let mut journal_ids = Vec::new();
            for r in &rows {
                if let Some(j) = opt_uuid(r, "jid")? {
                    journal_ids.push(j);
                }
            }
            Ok(Figure {
                label: json!({
                    "kind": "account_figure",
                    "manifest_id": m.to_string(),
                    "account_id": acct.to_string(),
                    "line_count_bound": MAX_LINEAGE_LINES,
                }),
                journal_ids,
                heads: Some(man.heads),
                recorded_at: Some(man.recorded_at),
            })
        }
        _ => Err(TemporalError::forbidden(
            "lineage_figure:exactly one of journal_id | line_id | (manifest_id + account_id)",
        )),
    }
}

/// One journal row rendered for the wire (the figure's source header).
async fn journal_row(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    journal_id: Uuid,
) -> Result<Option<Value>, TemporalError> {
    let row = tx
        .query_one(stmt(
            "SELECT id::text, book_id::text, entity_id::text, fiscal_period_id::text, \
             head_seq::text, accounting_date::text, description, source_event_id::text, \
             command_id::text, reversal_of::text, created_at \
             FROM book_journals WHERE id = $1::uuid AND entity_id = $2::uuid",
            vec![journal_id.to_string().into(), entity_id.to_string().into()],
        ))
        .await?;
    let Some(r) = row else { return Ok(None) };
    Ok(Some(json!({
        "journal_id": opt_str(&r, "id")?,
        "book_id": opt_str(&r, "book_id")?,
        "entity_id": opt_str(&r, "entity_id")?,
        "fiscal_period_id": opt_str(&r, "fiscal_period_id")?,
        "head_seq": req_str(&r, "head_seq")?
            .parse::<i64>()
            .map_err(|_| TemporalError::dependency("head_decode"))?,
        "accounting_date": req_str(&r, "accounting_date")?,
        "description": req_str(&r, "description")?,
        "source_event_id": opt_str(&r, "source_event_id")?,
        "command_id": opt_str(&r, "command_id")?,
        "reversal_of": opt_str(&r, "reversal_of")?,
        "created_at": ts_opt(&r, "created_at")?,
    })))
}

async fn journal_lines_for(
    tx: &DatabaseTransaction,
    journal_id: Uuid,
) -> Result<Vec<Value>, TemporalError> {
    let rows = tx
        .query_all(stmt(
            "SELECT id::text, ordinal::text, account_id::text, account_number, \
             accounting_date::text, debit_amount::text, credit_amount::text, currency, \
             functional_debit::text, functional_credit::text, functional_currency, \
             source_event_id::text, posted_at \
             FROM book_journal_lines WHERE journal_id = $1::uuid ORDER BY ordinal",
            vec![journal_id.to_string().into()],
        ))
        .await?;
    let mut out = Vec::new();
    for r in &rows {
        out.push(json!({
            "line_id": opt_str(r, "id")?,
            "ordinal": opt_str(r, "ordinal")?
                .and_then(|s| s.parse::<i64>().ok()),
            "account_id": opt_str(r, "account_id")?,
            "account_number": opt_str(r, "account_number")?,
            "accounting_date": opt_str(r, "accounting_date")?,
            "debit": opt_str(r, "debit_amount")?,
            "credit": opt_str(r, "credit_amount")?,
            "currency": opt_str(r, "currency")?.map(|c| c.trim().to_string()),
            "functional_debit": opt_str(r, "functional_debit")?,
            "functional_credit": opt_str(r, "functional_credit")?,
            "functional_currency": opt_str(r, "functional_currency")?,
            "source_event_id": opt_str(r, "source_event_id")?,
            "posted_at": ts_opt(r, "posted_at")?,
        }));
    }
    Ok(out)
}

async fn receipt_for(
    tx: &DatabaseTransaction,
    command_id: Uuid,
) -> Result<Option<Value>, TemporalError> {
    let row = tx
        .query_one(stmt(
            "SELECT command_id::text, operation, contract_version::text, \
             idempotency_key, payload_digest, principal_kind, principal_id::text, \
             entity_id::text, book_id::text, claim_id::text, channel, state::text, \
             result::text, error_code, error_reason, business_ids::text, \
             correlation_id, causation_id, created_at, completed_at \
             FROM command_receipts WHERE command_id = $1::uuid",
            vec![command_id.to_string().into()],
        ))
        .await?;
    let Some(r) = row else { return Ok(None) };
    let business_ids: Value = opt_str(&r, "business_ids")?
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or(Value::Array(vec![]));
    let result: Value = opt_str(&r, "result")?
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or(Value::Null);
    Ok(Some(json!({
        "present": true,
        "command_id": opt_str(&r, "command_id")?,
        "operation": opt_str(&r, "operation")?,
        "contract_version": opt_str(&r, "contract_version")?,
        "idempotency_key": opt_str(&r, "idempotency_key")?,
        "payload_digest": opt_str(&r, "payload_digest")?,
        "principal": {"kind": opt_str(&r, "principal_kind")?, "id": opt_str(&r, "principal_id")?},
        "book_id": opt_str(&r, "book_id")?,
        "channel": opt_str(&r, "channel")?,
        "state": opt_str(&r, "state")?,
        "result": result,
        "error": {"code": opt_str(&r, "error_code")?, "reason": opt_str(&r, "error_reason")?},
        // The typed document/aggregate references the command recorded —
        // lineage hops into commercial docs ride these, not guesses.
        "business_ids": business_ids,
        "correlation_id": opt_str(&r, "correlation_id")?,
        "causation_id": opt_str(&r, "causation_id")?,
        "created_at": ts_opt(&r, "created_at")?,
        "completed_at": ts_opt(&r, "completed_at")?,
    })))
}

async fn effects_for(
    tx: &DatabaseTransaction,
    command_id: Uuid,
) -> Result<Vec<Value>, TemporalError> {
    let rows = tx
        .query_all(stmt(
            "SELECT effect_id::text, ordinal::text, effect_kind, effect_key, \
             target_book_id::text, target, outcome::text, result_ref, created_at \
             FROM command_effects WHERE command_id = $1::uuid ORDER BY ordinal",
            vec![command_id.to_string().into()],
        ))
        .await?;
    let mut out = Vec::new();
    for r in &rows {
        out.push(json!({
            "effect_id": opt_str(r, "effect_id")?,
            "ordinal": opt_str(r, "ordinal")?.and_then(|s| s.parse::<i64>().ok()),
            "effect_kind": opt_str(r, "effect_kind")?,
            "effect_key": opt_str(r, "effect_key")?,
            "target_book_id": opt_str(r, "target_book_id")?,
            "target": opt_str(r, "target")?,
            "outcome": opt_str(r, "outcome")?,
            "result_ref": opt_str(r, "result_ref")?,
            "created_at": ts_opt(r, "created_at")?,
        }));
    }
    Ok(out)
}

async fn event_for(
    tx: &DatabaseTransaction,
    source_event_id: Uuid,
) -> Result<Option<Value>, TemporalError> {
    let row = tx
        .query_one(stmt(
            "SELECT event_id::text, aggregate_type, aggregate_id::text, \
             version::text, event_type, created_at \
             FROM events WHERE event_id = $1::uuid",
            vec![source_event_id.to_string().into()],
        ))
        .await?;
    let Some(r) = row else { return Ok(None) };
    Ok(Some(json!({
        "present": true,
        "event_id": opt_str(&r, "event_id")?,
        "aggregate_type": opt_str(&r, "aggregate_type")?,
        "aggregate_id": opt_str(&r, "aggregate_id")?,
        "version": opt_str(&r, "version")?.and_then(|s| s.parse::<i64>().ok()),
        "event_type": opt_str(&r, "event_type")?,
        "created_at": ts_opt(&r, "created_at")?,
    })))
}

async fn migration_for(
    tx: &DatabaseTransaction,
    source_event_id: Uuid,
) -> Result<Option<Value>, TemporalError> {
    let row = tx
        .query_one(stmt(
            "SELECT m.source_event_id::text, m.disposition, m.journal_id::text, \
             m.operation_id::text, o.kind, o.migration_key, o.state \
             FROM migration_event_map m \
             JOIN migration_operations o ON o.operation_id = m.operation_id \
             WHERE m.source_event_id = $1::uuid",
            vec![source_event_id.to_string().into()],
        ))
        .await?;
    let Some(r) = row else { return Ok(None) };
    Ok(Some(json!({
        "present": true,
        "source_event_id": opt_str(&r, "source_event_id")?,
        "disposition": opt_str(&r, "disposition")?,
        "journal_id": opt_str(&r, "journal_id")?,
        "operation": {
            "operation_id": opt_str(&r, "operation_id")?,
            "kind": opt_str(&r, "kind")?,
            "migration_key": opt_str(&r, "migration_key")?,
            "state": opt_str(&r, "state")?,
        },
    })))
}

async fn evidence_for(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    command_id: Uuid,
    journal_id: Uuid,
    recorded_at: Option<DateTime<Utc>>,
) -> Result<Vec<Value>, TemporalError> {
    // Edges targeting the command receipt/effects and the journal
    // aggregate — the two anchors P09 links use for posting lineage.
    let mut params: Vec<sea_orm::Value> = vec![
        entity_id.to_string().into(),
        command_id.to_string().into(),
        journal_id.to_string().into(),
    ];
    let mut bound = String::new();
    if let Some(at) = recorded_at {
        bound = "AND l.created_at <= $4::timestamptz".to_string();
        params.push(at.to_rfc3339().into());
    }
    let rows = tx
        .query_all(stmt(
            &format!(
                "SELECT l.link_id::text, l.evidence_id::text, l.link_kind::text, \
                 l.target_kind::text, l.target_id::text, l.status::text, \
                 l.detail->>'effect_index' AS effect_index, l.created_at \
                 FROM evidence_links l \
                 WHERE l.entity_id = $1::uuid {bound} AND ( \
                   (l.target_kind = 'COMMAND_RECEIPT' AND l.target_id = $2::uuid) OR \
                   (l.target_kind = 'COMMAND_EFFECT'  AND l.target_id = $2::uuid) OR \
                   (l.target_kind = 'JOURNAL_ENTRY'   AND l.target_id = $3::uuid) ) \
                 ORDER BY l.created_at, l.link_id"
            ),
            params,
        ))
        .await?;
    let mut out = Vec::new();
    for r in &rows {
        out.push(json!({
            "link_id": opt_str(r, "link_id")?,
            "evidence_id": opt_str(r, "evidence_id")?,
            "link_kind": opt_str(r, "link_kind")?,
            "target_kind": opt_str(r, "target_kind")?,
            "target_id": opt_str(r, "target_id")?,
            "effect_index": opt_str(r, "effect_index")?
                .and_then(|s| s.parse::<i64>().ok()),
            "status": opt_str(r, "status")?,
            "created_at": ts_opt(r, "created_at")?,
        }));
    }
    Ok(out)
}

/// The per-journal drilldown.
pub async fn drilldown(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    spec: &LineageSpec,
) -> Result<Value, TemporalError> {
    let figure = resolve_figure(tx, entity_id, spec).await?;
    let mut journals = Vec::new();
    let mut truncated = false;
    for (i, jid) in figure.journal_ids.iter().enumerate() {
        if i as i64 >= 100 {
            truncated = true;
            break;
        }
        let Some(j) = journal_row(tx, entity_id, *jid).await? else {
            // The figure named a journal the entity doesn't retain —
            // report the absence, never a fabrication.
            journals.push(json!({
                "journal_id": jid.to_string(),
                "journal": {"present": false},
                "lines": [],
                "command": {"present": false},
                "effects": [],
                "source_event": {"present": false},
                "migration": {"present": false},
                "evidence_links": [],
                "reversal_parent": {"present": false},
                "provenance": Provenance::Unknown.as_str(),
            }));
            continue;
        };
        let cmd = j["command_id"]
            .as_str()
            .and_then(|s| Uuid::parse_str(s).ok())
            .ok_or_else(|| TemporalError::dependency("command_id_missing"))?;
        let source_event = j["source_event_id"]
            .as_str()
            .and_then(|s| Uuid::parse_str(s).ok())
            .ok_or_else(|| TemporalError::dependency("source_event_id_missing"))?;
        let lines = journal_lines_for(tx, *jid).await?;
        let command = receipt_for(tx, cmd).await?;
        let effects = if command.is_some() {
            effects_for(tx, cmd).await?
        } else {
            Vec::new()
        };
        let event = event_for(tx, source_event).await?;
        let migration = migration_for(tx, source_event).await?;
        let evidence = evidence_for(tx, entity_id, cmd, *jid, figure.recorded_at).await?;
        let reversal_parent = match j["reversal_of"]
            .as_str()
            .and_then(|s| Uuid::parse_str(s).ok())
        {
            Some(parent) => journal_row(tx, entity_id, parent).await?,
            None => None,
        };
        let provenance = match &migration {
            Some(m)
                if matches!(
                    m["disposition"].as_str(),
                    Some("MAPPED") | Some("ACCOUNTED")
                ) =>
            {
                Provenance::Backfilled
            }
            _ if command.is_some() && event.is_some() => Provenance::Posted,
            _ if command.is_none() && event.is_none() => Provenance::Unknown,
            _ => Provenance::Partial,
        };
        journals.push(json!({
            "journal_id": jid.to_string(),
            "journal": {"present": true, "row": j},
            "lines": lines,
            "command": command.unwrap_or_else(|| json!({"present": false})),
            "effects": effects,
            "source_event": event.unwrap_or_else(|| json!({"present": false})),
            "migration": migration.unwrap_or_else(|| json!({"present": false})),
            "evidence_links": evidence,
            "reversal_parent": match reversal_parent {
                Some(p) => json!({"present": true, "row": p}),
                None => json!({"present": false}),
            },
            "provenance": provenance.as_str(),
        }));
    }
    Ok(json!({
        "spec_version": super::types::SPEC_VERSION,
        "report": "temporal.lineage",
        "figure": figure.label,
        "journals": journals,
        "truncated": truncated,
        // The chain vocabulary — every hop is a stored row or an edge,
        // never an inference.
        "chain": [
            "figure", "journal_lines", "book_journals", "command_receipts",
            "command_effects", "events", "migration_event_map",
            "evidence_links", "reversal_parent"
        ],
    }))
}
