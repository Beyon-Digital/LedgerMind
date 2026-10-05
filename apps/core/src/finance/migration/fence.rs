//! The DB-level write fence (handoff §7.2 / §7.7).
//!
//! Enforcement lives in `migrations/tenant.sql` BEFORE-triggers reading
//! `migration_fences` — a process that never heard of the fence (an older
//! binary, a stray worker, a callback path) still cannot write a fenced
//! table. This module owns the fence's *state*: engaging it at quiesce,
//! retiring it at activation, lifting it on the pre-activation restore
//! path, and recording the durable drained-work checkpoints.
//!
//! The replay backfill is the one lawful writer while `QUIESCED`: its
//! UoW sets `migration.replay_bypass='on'` transaction-locally
//! (`set_config(..., true)`), so the permission dies with the tx and
//! can never leak into a live session.

use sea_orm::{ConnectionTrait, DatabaseTransaction};
use uuid::Uuid;

use super::digest;
use super::error::MigrationError;
use super::rowutil::{opt_json, opt_str, req_i64, req_uuid, stmt};
use super::types::{FenceRow, MigrationOperation};

/// The transaction-local GUC the backfill sets to write under QUIESCED.
pub const REPLAY_BYPASS_GUC: &str = "migration.replay_bypass";

/// The trigger DDL — applied by `install` (idempotent). Re-exported from
/// `migrations/tenant.sql`'s canonical copy? No: the tenant.sql file is
/// the schema source; this constant is the *runtime* installer for
/// tenants created before the fence existed. Keeping it inline here
/// (rather than include_str!'ing the whole tenant.sql) keeps the runtime
/// installer to exactly the fence section — the DDL is the same text the
/// migration file ships, duplicated by design for the upgrade path.
const FENCE_DDL: &str = r#"
CREATE OR REPLACE FUNCTION migration_write_fence() RETURNS trigger AS $$
DECLARE
    f_mode text;
    f_bypass text;
BEGIN
    f_bypass := current_setting('migration.replay_bypass', true);
    EXECUTE format('SELECT mode FROM %I.migration_fences
        WHERE mode IN (''QUIESCED'',''RETIRED'')
        ORDER BY CASE mode WHEN ''QUIESCED'' THEN 0 ELSE 1 END, created_at DESC
        LIMIT 1', TG_TABLE_SCHEMA) INTO f_mode;
    IF f_mode IS NULL THEN
        RETURN NEW;
    END IF;
    IF f_mode = 'QUIESCED' THEN
        IF f_bypass = 'on' THEN
            RETURN NEW;
        END IF;
        RAISE EXCEPTION 'migration_write_fenced:%', TG_TABLE_NAME;
    END IF;
    IF TG_ARGV[0] = 'legacy_projection' THEN
        RAISE EXCEPTION 'migration_write_retired:%', TG_TABLE_NAME;
    ELSIF TG_ARGV[0] = 'events' THEN
        IF (NEW.metadata->>'runtime') IS DISTINCT FROM 'canonical' THEN
            RAISE EXCEPTION 'migration_write_retired:events';
        END IF;
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS trg_migration_fence_events ON events;
CREATE TRIGGER trg_migration_fence_events BEFORE INSERT ON events
    FOR EACH ROW EXECUTE FUNCTION migration_write_fence('events');
DROP TRIGGER IF EXISTS trg_migration_fence_projected ON projected_ledger_entries;
CREATE TRIGGER trg_migration_fence_projected BEFORE INSERT ON projected_ledger_entries
    FOR EACH ROW EXECUTE FUNCTION migration_write_fence('legacy_projection');
DROP TRIGGER IF EXISTS trg_migration_fence_tax ON tax_postings;
CREATE TRIGGER trg_migration_fence_tax BEFORE INSERT ON tax_postings
    FOR EACH ROW EXECUTE FUNCTION migration_write_fence('legacy_projection');
DROP TRIGGER IF EXISTS trg_migration_fence_coa ON chart_of_accounts;
CREATE TRIGGER trg_migration_fence_coa BEFORE INSERT OR UPDATE ON chart_of_accounts
    FOR EACH ROW EXECUTE FUNCTION migration_write_fence('shared_master');
DROP TRIGGER IF EXISTS trg_migration_fence_book_heads ON book_heads;
CREATE TRIGGER trg_migration_fence_book_heads BEFORE INSERT OR UPDATE ON book_heads
    FOR EACH ROW EXECUTE FUNCTION migration_write_fence('canonical');
DROP TRIGGER IF EXISTS trg_migration_fence_book_journals ON book_journals;
CREATE TRIGGER trg_migration_fence_book_journals BEFORE INSERT OR UPDATE ON book_journals
    FOR EACH ROW EXECUTE FUNCTION migration_write_fence('canonical');
DROP TRIGGER IF EXISTS trg_migration_fence_book_lines ON book_journal_lines;
CREATE TRIGGER trg_migration_fence_book_lines BEFORE INSERT OR UPDATE ON book_journal_lines
    FOR EACH ROW EXECUTE FUNCTION migration_write_fence('canonical');

CREATE OR REPLACE FUNCTION migration_job_fence() RETURNS trigger AS $$
DECLARE
    f_mode text;
    f_bypass text;
BEGIN
    f_bypass := current_setting('migration.replay_bypass', true);
    EXECUTE format('SELECT mode FROM %I.migration_fences
        WHERE mode IN (''QUIESCED'',''RETIRED'')
        ORDER BY CASE mode WHEN ''QUIESCED'' THEN 0 ELSE 1 END, created_at DESC
        LIMIT 1', TG_TABLE_SCHEMA) INTO f_mode;
    IF f_mode IS DISTINCT FROM 'QUIESCED' THEN
        RETURN NEW;
    END IF;
    IF TG_OP = 'INSERT' THEN
        IF NEW.handler = 'migration.backfill.batch' OR f_bypass = 'on' THEN
            RETURN NEW;
        END IF;
        RAISE EXCEPTION 'migration_write_fenced:jobs_insert';
    END IF;
    IF TG_OP = 'UPDATE' THEN
        IF OLD.handler IS DISTINCT FROM 'migration.backfill.batch'
           AND NEW.state = 'LEASED' AND OLD.state IS DISTINCT FROM 'LEASED'
           AND f_bypass IS DISTINCT FROM 'on' THEN
            RAISE EXCEPTION 'migration_write_fenced:jobs_lease';
        END IF;
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS trg_migration_fence_jobs ON jobs;
CREATE TRIGGER trg_migration_fence_jobs BEFORE INSERT OR UPDATE ON jobs
    FOR EACH ROW EXECUTE FUNCTION migration_job_fence();
"#;

/// Split a DDL script into statements — `;` inside `$$`-quoted function
/// bodies does not end a statement.
fn split_statements(sql: &str) -> Vec<&str> {
    let bytes = sql.as_bytes();
    let mut statements = Vec::new();
    let mut start = 0usize;
    let mut in_dollar_quote = false;
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'$' && i + 1 < bytes.len() && bytes[i + 1] == b'$' {
            in_dollar_quote = !in_dollar_quote;
            i += 2;
            continue;
        }
        if bytes[i] == b';' && !in_dollar_quote {
            let trimmed = sql[start..i].trim();
            if !trimmed.is_empty() {
                statements.push(trimmed);
            }
            start = i + 1;
        }
        i += 1;
    }
    let tail = sql[start..].trim();
    if !tail.is_empty() {
        statements.push(tail);
    }
    statements
}

/// Install the fence triggers inside `tx` — idempotent; safe both on
/// tenants provisioned after this DDL shipped and on older tenants.
pub async fn install(tx: &DatabaseTransaction) -> Result<(), MigrationError> {
    for statement in split_statements(FENCE_DDL) {
        tx.execute_unprepared(statement)
            .await
            .map_err(MigrationError::storage)?;
    }
    Ok(())
}

/// Let THIS transaction write under a QUIESCED fence — the replay lane's
/// only bypass (`set_config` is_local=true → dies with the tx).
pub async fn set_replay_bypass(tx: &DatabaseTransaction) -> Result<(), MigrationError> {
    tx.execute_unprepared("SELECT set_config('migration.replay_bypass', 'on', true)")
        .await
        .map_err(MigrationError::storage)?;
    Ok(())
}

/// Current fence row for `entity_id` (None when never engaged).
pub async fn current(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
) -> Result<Option<FenceRow>, MigrationError> {
    let row = tx
        .query_one(stmt(
            "SELECT entity_id::text AS entity_id, mode, \
               operation_id::text AS operation_id, watermarks::text AS watermarks, \
               fence_epoch::text AS fence_epoch, version::text AS version \
             FROM migration_fences WHERE entity_id = $1::uuid",
            vec![entity_id.to_string().into()],
        ))
        .await
        .map_err(MigrationError::storage)?;
    row.map(|r| decode(&r)).transpose()
}

fn decode(r: &sea_orm::QueryResult) -> Result<FenceRow, MigrationError> {
    Ok(FenceRow {
        entity_id: req_uuid(opt_str(r, "entity_id")?, "entity_id")?,
        mode: r
            .try_get::<String>("", "mode")
            .map_err(MigrationError::storage)?,
        operation_id: opt_str(r, "operation_id")?
            .map(|s| req_uuid(Some(s), "operation_id"))
            .transpose()?,
        watermarks: opt_json(opt_str(r, "watermarks")?).unwrap_or(serde_json::Value::Null),
        fence_epoch: req_i64(r, "fence_epoch")?,
        version: req_i64(r, "version")?,
    })
}

/// Engage the fence for `op`'s entity — record the final source
/// watermarks, bump `fence_epoch` (a second quiesce window can never
/// confuse its checkpointed work with the first's), flip the row to
/// QUIESCED. Idempotent per epoch: re-engage while already QUIESCED
/// updates watermarks only (the epoch stays — the window is one).
pub async fn engage(
    tx: &DatabaseTransaction,
    op: &MigrationOperation,
    command_id: Uuid,
) -> Result<FenceRow, MigrationError> {
    let watermarks = capture_watermarks(tx).await?;
    tx.execute(stmt(
        "INSERT INTO migration_fences \
           (entity_id, mode, operation_id, watermarks, fence_epoch, installed_by) \
         VALUES ($1::uuid, 'QUIESCED', $2::uuid, $3::jsonb, 1, $4::uuid) \
         ON CONFLICT (entity_id) DO UPDATE SET \
           mode = 'QUIESCED', operation_id = $2::uuid, watermarks = $3::jsonb, \
           fence_epoch = CASE WHEN migration_fences.mode = 'QUIESCED' \
                              THEN migration_fences.fence_epoch \
                              ELSE migration_fences.fence_epoch + 1 END, \
           installed_by = $4::uuid, updated_at = NOW(), \
           version = migration_fences.version + 1",
        vec![
            op.entity_id.to_string().into(),
            op.operation_id.to_string().into(),
            watermarks.to_string().into(),
            command_id.to_string().into(),
        ],
    ))
    .await
    .map_err(MigrationError::storage)?;
    current(tx, op.entity_id)
        .await?
        .ok_or_else(|| MigrationError::dependency("fence_engage"))
}

/// Final source watermarks at fence time — the exact boundaries the
/// approval later binds.
async fn capture_watermarks(tx: &DatabaseTransaction) -> Result<serde_json::Value, MigrationError> {
    let row = tx
        .query_one(stmt(
            "SELECT COALESCE(MAX(id),0)::text AS w FROM events",
            vec![],
        ))
        .await
        .map_err(MigrationError::storage)?
        .ok_or_else(|| MigrationError::dependency("fence_watermark_events"))?;
    let events_max = req_i64(&row, "w")?;
    let projected_count = if super::ddl::table_exists(tx, "projected_ledger_entries").await? {
        let row = tx
            .query_one(stmt(
                "SELECT COUNT(*)::text AS w FROM projected_ledger_entries",
                vec![],
            ))
            .await
            .map_err(MigrationError::storage)?
            .ok_or_else(|| MigrationError::dependency("fence_watermark_projected"))?;
        req_i64(&row, "w")?
    } else {
        0
    };
    Ok(serde_json::json!({
        "events_max_id": events_max,
        "projected_ledger_entries_count": projected_count,
    }))
}

/// Checkpoint every still-live non-migration job — QUEUED rows are
/// durably named (they simply stay queued behind the fence); LEASED rows
/// additionally get `cancel_requested` so a wedged claimer does not hold
/// an expired lease into the window. Returns (queued, leased) counts.
/// Idempotent via UNIQUE(job_id, fence_epoch) + deterministic work ids.
pub async fn checkpoint_live_work(
    tx: &DatabaseTransaction,
    op: &MigrationOperation,
    fence: &FenceRow,
) -> Result<(i64, i64), MigrationError> {
    let rows = tx
        .query_all(stmt(
            "SELECT job_id::text AS job_id, handler, state::text AS state, input::text AS input \
             FROM jobs WHERE state IN ('QUEUED','LEASED') \
               AND handler IS DISTINCT FROM 'migration.backfill.batch' \
             ORDER BY job_id",
            vec![],
        ))
        .await
        .map_err(MigrationError::storage)?;
    let mut queued = 0i64;
    let mut leased = 0i64;
    for r in &rows {
        let job_id = req_uuid(opt_str(r, "job_id")?, "job_id")?;
        let handler = r
            .try_get::<String>("", "handler")
            .map_err(MigrationError::storage)?;
        let state = r
            .try_get::<String>("", "state")
            .map_err(MigrationError::storage)?;
        let input = opt_json(opt_str(r, "input")?).unwrap_or(serde_json::Value::Null);
        let action = if state == "LEASED" {
            leased += 1;
            "CANCEL_REQUESTED"
        } else {
            queued += 1;
            "HELD_BEHIND_FENCE"
        };
        let work_id = digest::quiesced_work_identity(&job_id, fence.fence_epoch);
        tx.execute(stmt(
            "INSERT INTO migration_quiesced_work \
               (work_id, entity_id, fence_epoch, job_id, handler, state_at_quiesce, input, action) \
             VALUES ($1::uuid, $2::uuid, $3, $4::uuid, $5, $6, $7::jsonb, $8) \
             ON CONFLICT (job_id, fence_epoch) DO NOTHING",
            vec![
                work_id.to_string().into(),
                op.entity_id.to_string().into(),
                fence.fence_epoch.into(),
                job_id.to_string().into(),
                handler.into(),
                state.clone().into(),
                input.to_string().into(),
                action.into(),
            ],
        ))
        .await
        .map_err(MigrationError::storage)?;
        if state == "LEASED" {
            tx.execute(stmt(
                "UPDATE jobs SET cancel_requested = TRUE, updated_at = NOW() \
                 WHERE job_id = $1::uuid AND state = 'LEASED'",
                vec![job_id.to_string().into()],
            ))
            .await
            .map_err(MigrationError::storage)?;
        }
    }
    Ok((queued, leased))
}

/// Canonical went live: stand the fence down to RETIRED — legacy
/// projection surfaces stay fenced forever; canonical writes flow.
pub async fn retire(tx: &DatabaseTransaction, entity_id: Uuid) -> Result<(), MigrationError> {
    tx.execute(stmt(
        "UPDATE migration_fences SET mode = 'RETIRED', updated_at = NOW(), \
           version = version + 1 \
         WHERE entity_id = $1::uuid AND mode = 'QUIESCED'",
        vec![entity_id.to_string().into()],
    ))
    .await
    .map_err(MigrationError::storage)?;
    Ok(())
}

/// Pre-activation restore path (§7 recovery): after the coordinated
/// restore verifies, the old writer is lawful again — the fence lifts.
/// Post-activation this is a no-op (RETIRED never lifts).
pub async fn lift(tx: &DatabaseTransaction, entity_id: Uuid) -> Result<(), MigrationError> {
    tx.execute(stmt(
        "UPDATE migration_fences SET mode = 'LIFTED', updated_at = NOW(), \
           version = version + 1 \
         WHERE entity_id = $1::uuid AND mode = 'QUIESCED'",
        vec![entity_id.to_string().into()],
    ))
    .await
    .map_err(MigrationError::storage)?;
    Ok(())
}
