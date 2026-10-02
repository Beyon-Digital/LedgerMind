//! `dead_letters` — the durable DLQ (§7.2): every permanent failure lands
//! here with safe details and retry/reconcile action descriptors, so the
//! eventual WorkItem (P10) is generated from durable records — nothing
//! disappears into logs. Writes are dedupe-stable (`<kind>:<source_id>`)
//! inside the caller's transaction alongside the terminal state update.

use sea_orm::{ConnectionTrait, DatabaseTransaction};
use uuid::Uuid;

use super::digest;
use super::error::JobsError;
use super::rowutil::{self, opt_json, opt_str, opt_uuid, req_str, req_uuid, ts};
use super::types::{DeadLetterRow, DeadLetterSource, MAX_JSON_BYTES};

/// One dead-letter write. `safe_detail` must be redacted — error class,
/// attempts, safe identifiers only; never payloads, secrets, or provider
/// internals.
#[derive(Debug, Clone)]
pub struct NewDeadLetter {
    pub source: DeadLetterSource,
    pub source_id: Uuid,
    /// `permanent_failure` | `attempts_exhausted` | `poison` |
    /// `handler_unregistered` | `outcome_unknown`.
    pub reason_code: String,
    pub safe_detail: serde_json::Value,
    /// Semantic action descriptors for the WorkItem projection, e.g.
    /// `["retry","reconcile","dismiss"]` — descriptive, not executable.
    pub action_hints: Vec<String>,
    pub entity_id: Option<Uuid>,
}

impl NewDeadLetter {
    /// The dedupe-stable key — one entry per source row, ever.
    pub fn dedupe_key(&self) -> String {
        format!("{}:{}", self.source.as_str(), self.source_id)
    }
}

/// Insert (idempotently) one dead-letter row inside `tx`. A repeated write
/// for the same source dedupes on `dedupe_key` and returns the existing
/// id — a crashed finalize can restage it safely.
pub async fn record(tx: &DatabaseTransaction, new: &NewDeadLetter) -> Result<Uuid, JobsError> {
    if new.safe_detail.to_string().len() > MAX_JSON_BYTES {
        return Err(JobsError::forbidden("dead_letter_detail_bound"));
    }
    let reason = rowutil::truncate(&new.reason_code, 64);
    let dedupe_key = new.dedupe_key();
    let id = digest::dead_letter_id(&dedupe_key);
    let inserted = tx
        .query_one(rowutil::stmt(
            "INSERT INTO dead_letters \
             (dead_letter_id, dedupe_key, source_kind, source_id, reason_code, \
              safe_detail, action_hints, entity_id) \
             VALUES ($1::uuid, $2, $3, $4::uuid, $5, $6::jsonb, $7::jsonb, $8::uuid) \
             ON CONFLICT (dedupe_key) DO NOTHING \
             RETURNING dead_letter_id::text AS dead_letter_id",
            vec![
                id.to_string().into(),
                dedupe_key.clone().into(),
                new.source.as_str().into(),
                new.source_id.to_string().into(),
                reason.into(),
                new.safe_detail.to_string().into(),
                serde_json::Value::Array(
                    new.action_hints
                        .iter()
                        .map(|h| serde_json::Value::String(h.clone()))
                        .collect(),
                )
                .to_string()
                .into(),
                new.entity_id.map(|e| e.to_string()).into(),
            ],
        ))
        .await
        .map_err(JobsError::storage)?;
    match inserted {
        Some(row) => req_uuid(opt_str(&row, "dead_letter_id")?, "dead_letter_id"),
        // Conflict — the existing row's id is the same derived identity.
        None => Ok(id),
    }
}

const COLUMNS: &str = "dead_letter_id::text AS dead_letter_id, dedupe_key, source_kind, \
 source_id::text AS source_id, reason_code, safe_detail::text AS safe_detail, \
 action_hints::text AS action_hints, entity_id::text AS entity_id, recorded_at, \
 resolved_at, resolution";

/// Open (unresolved) dead letters, oldest first — the WorkItem queue P10
/// consumes.
pub async fn list_open(
    tx: &DatabaseTransaction,
    limit: i64,
) -> Result<Vec<DeadLetterRow>, JobsError> {
    let rows = tx
        .query_all(rowutil::stmt(
            &format!(
                "SELECT {COLUMNS} FROM dead_letters \
                 WHERE resolved_at IS NULL ORDER BY recorded_at, dead_letter_id LIMIT $1"
            ),
            vec![limit.clamp(1, 256).into()],
        ))
        .await
        .map_err(JobsError::storage)?;
    rows.iter().map(decode).collect()
}

/// Resolve an entry — records the disposition (`RETRIED`/`RECONCILED`/
/// `DISMISSED`) a WorkItem action took. Idempotent per entry.
pub async fn resolve(
    tx: &DatabaseTransaction,
    dead_letter_id: Uuid,
    resolution: &str,
) -> Result<(), JobsError> {
    let result = tx
        .execute(rowutil::stmt(
            "UPDATE dead_letters SET resolved_at = NOW(), resolution = $2 \
             WHERE dead_letter_id = $1::uuid AND resolved_at IS NULL",
            vec![
                dead_letter_id.to_string().into(),
                resolution.to_string().into(),
            ],
        ))
        .await
        .map_err(JobsError::storage)?;
    if result.rows_affected() == 0 {
        return Err(JobsError::not_found("dead_letters", dead_letter_id));
    }
    Ok(())
}

fn decode(row: &sea_orm::QueryResult) -> Result<DeadLetterRow, JobsError> {
    let kind_raw = opt_str(row, "source_kind")?.unwrap_or_default();
    Ok(DeadLetterRow {
        dead_letter_id: req_uuid(opt_str(row, "dead_letter_id")?, "dead_letter_id")?,
        dedupe_key: req_str(row, "dedupe_key")?,
        source_kind: match kind_raw.as_str() {
            "JOB" => DeadLetterSource::Job,
            "DELIVERY" => DeadLetterSource::Delivery,
            "INBOX" => DeadLetterSource::Inbox,
            "EFFECT" => DeadLetterSource::Effect,
            other => {
                return Err(JobsError::dependency(format!(
                    "dead_letter_source_decode:{other}"
                )))
            }
        },
        source_id: req_uuid(opt_str(row, "source_id")?, "source_id")?,
        reason_code: req_str(row, "reason_code")?,
        safe_detail: opt_json(opt_str(row, "safe_detail")?).unwrap_or(serde_json::Value::Null),
        action_hints: opt_str(row, "action_hints")?
            .and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok())
            .unwrap_or_default(),
        entity_id: opt_uuid(opt_str(row, "entity_id")?, "entity_id")?,
        recorded_at: ts(row, "recorded_at"),
        resolved_at: ts(row, "resolved_at"),
        resolution: opt_str(row, "resolution")?,
    })
}
