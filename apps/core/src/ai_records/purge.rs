//! Removing records whose time is up, and writing down that it happened.
//!
//! The worker lane `ai.records_purge` calls [`due`] for every workspace on each
//! pass; at most every [`EVERY_HOURS`] hours something is done. A record an open
//! moderation item names is left until the item is resolved.

use chrono::{DateTime, Duration, Utc};
use sea_orm::{ConnectionTrait, DatabaseTransaction, TransactionTrait, Value as SqlValue};
use serde_json::json;
use uuid::Uuid;

use super::store::{self, Actor, Place, RecordError};
use super::{choice, retention_days};
use crate::admin::sql;
use crate::db::DbRegistry;

pub const EVERY_HOURS: i64 = 6;
/// The most one turn removes; the rest goes in the next turns.
const MOST: i64 = 5_000;

/// Records that open moderation items name, for one workspace or (`None`) for
/// relayed calls.
async fn kept_for_moderation(
    registry: &DbRegistry,
    tenant: Option<Uuid>,
) -> Result<Vec<String>, sea_orm::DbErr> {
    let rows = registry
        .catalog
        .query_all(sql::stmt(
            "SELECT DISTINCT record_id::text AS id FROM global_catalog.moderation_items \
             WHERE status = 'open' AND record_id IS NOT NULL \
               AND tenant_id IS NOT DISTINCT FROM $1::uuid",
            vec![SqlValue::from(tenant.map(|id| id.to_string()))],
        ))
        .await?;
    rows.iter().map(|row| row.try_get("", "id")).collect()
}

/// Delete old records in this transaction; how many went.
async fn remove(
    tx: &DatabaseTransaction,
    table: &'static str,
    before: DateTime<Utc>,
    keep: Vec<String>,
) -> Result<u64, sea_orm::DbErr> {
    // The table's trigger lets deletes through in this transaction only.
    tx.execute_unprepared("SET LOCAL ledgermind.ai_record_purge = 'on'")
        .await?;
    let done = tx
        .execute(sql::stmt(
            format!(
                "DELETE FROM {table} WHERE id IN ( \
                   SELECT id FROM {table} WHERE created_at < $1::timestamptz \
                     AND NOT (id = ANY($2::text[]::uuid[])) \
                   ORDER BY created_at LIMIT {MOST})"
            ),
            vec![SqlValue::from(sql::ts_param(before)), SqlValue::from(keep)],
        ))
        .await?;
    tx.execute_unprepared("SET LOCAL ledgermind.ai_record_purge = 'off'")
        .await?;
    Ok(done.rows_affected())
}

/// Purge one workspace if its turn has come. `None` when it had not.
pub async fn due(registry: &DbRegistry, tenant: Uuid) -> Result<Option<u64>, RecordError> {
    let choice = choice(registry).await;
    let keep = kept_for_moderation(registry, Some(tenant)).await?;
    store::at(registry, Place::Workspace(tenant), move |tx| {
        Box::pin(async move {
            // Locked, so two workers never purge one workspace at once.
            let row = tx
                .query_one(sql::stmt(
                    format!(
                        "SELECT retention_days FROM ai_record_policy \
                         WHERE single AND (last_purge_at IS NULL \
                           OR last_purge_at < now() - interval '{EVERY_HOURS} hours') \
                         FOR UPDATE SKIP LOCKED"
                    ),
                    vec![],
                ))
                .await?;
            let Some(row) = row else {
                return Ok(None);
            };
            let own: Option<i32> = row.try_get("", "retention_days")?;
            let days = retention_days(&choice, own.map(i64::from));
            let before = Utc::now() - Duration::days(days);
            let gone = remove(tx, "ai_call_records", before, keep).await?;
            tx.execute(sql::stmt(
                "UPDATE ai_record_policy SET last_purge_at = now() WHERE single",
                vec![],
            ))
            .await?;
            if gone > 0 {
                store::event(
                    tx,
                    Actor::System,
                    "PURGED",
                    None,
                    json!({
                        "records": gone,
                        "older_than": crate::render::format_utc_isoformat(before),
                        "retention_days": days,
                    }),
                )
                .await?;
            }
            Ok(Some(gone))
        })
    })
    .await
}

/// Purge the relay's records if their turn has come, with a row in the
/// operators' audit log. They follow the platform's period.
pub async fn relay_due(registry: &DbRegistry) -> Result<Option<u64>, RecordError> {
    let days = choice(registry).await.retention_days;
    let keep = kept_for_moderation(registry, None).await?;
    let tx = registry.catalog.begin().await?;
    let turn = tx
        .query_one(sql::stmt(
            format!(
                "SELECT 1 AS one FROM global_catalog.relay_record_purge \
                 WHERE single AND (last_purge_at IS NULL \
                   OR last_purge_at < now() - interval '{EVERY_HOURS} hours') \
                 FOR UPDATE SKIP LOCKED"
            ),
            vec![],
        ))
        .await?;
    if turn.is_none() {
        return Ok(None);
    }
    let before = Utc::now() - Duration::days(days);
    let gone = remove(&tx, "global_catalog.relay_call_records", before, keep).await?;
    tx.execute(sql::stmt(
        "UPDATE global_catalog.relay_record_purge SET last_purge_at = now() WHERE single",
        vec![],
    ))
    .await?;
    if gone > 0 {
        tx.execute(sql::stmt(
            "INSERT INTO global_catalog.admin_audit_log \
             (id, actor_id, action, target_type, target_id, payload) \
             VALUES ($1::uuid, 'system:retention', 'ai_records.purge_relay', 'ai_records', \
                     'relay', $2::jsonb)",
            vec![
                SqlValue::from(Uuid::new_v4().to_string()),
                SqlValue::from(
                    json!({
                        "records": gone,
                        "older_than": crate::render::format_utc_isoformat(before),
                        "retention_days": days,
                    })
                    .to_string(),
                ),
            ],
        ))
        .await?;
    }
    tx.commit().await?;
    Ok(Some(gone))
}
