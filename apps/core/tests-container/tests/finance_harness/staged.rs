//! Staged-commit driver — explicit hook points inside the real commit
//! statement sequence.
//!
//! `ledger::commit` internally runs: (1) execution-identity dedupe read,
//! (2) stream head read + optimistic check, (3) event INSERT, (4) commit.
//! To prove properties about a *specific* interleave, a test replicates that
//! exact statement sequence on a [`HarnessTx`] and parks the transaction at a
//! named hook point — deterministic staging, no sleeps.
//!
//! The driver deliberately surfaces raw [`DbErr`]s (a real
//! `unique_violation` is observable evidence — `commit` itself translates
//! it into the version-conflict outcome).

use sea_orm::{ConnectionTrait, DatabaseTransaction, DbErr, Statement};
use uuid::Uuid;

use super::barriers::RaceGate;
use super::fixtures::{FinanceHarness, HarnessTx, TenantFixture};

/// A commit staged for the race driver.
#[derive(Debug, Clone)]
pub struct StagedCommitSpec {
    pub aggregate_id: Uuid,
    /// The version this commit intends to write (head+1 under optimistic
    /// concurrency).
    pub new_version: i64,
    pub event_type: String,
    pub data: serde_json::Value,
    pub metadata: serde_json::Value,
}

impl StagedCommitSpec {
    /// A spec carrying metadata exactly as `ledger::commit` builds it
    /// (`user_id`, `command_type`, optional `execution_id`) — the row a real
    /// commit would write, staged for a deterministic race.
    pub fn faithful(
        user_id: &str,
        command_type: &str,
        aggregate_id: Uuid,
        new_version: i64,
        data: serde_json::Value,
        execution_id: Option<Uuid>,
    ) -> Self {
        let mut metadata = serde_json::json!({
            "user_id": user_id,
            "command_type": command_type,
        });
        if let Some(exec) = execution_id {
            metadata["execution_id"] = serde_json::json!(exec.to_string());
        }
        Self {
            aggregate_id,
            new_version,
            event_type: command_type.to_string(),
            data,
            metadata,
        }
    }
}

/// Per-participant outcome of a staged race.
#[derive(Debug)]
pub enum StageOutcome {
    /// INSERT succeeded and the transaction committed.
    Committed { event_id: Uuid },
    /// PostgreSQL rejected the INSERT on a unique constraint — the durable
    /// backstop fired (raw SQLSTATE included in the message).
    UniqueViolation(String),
    /// The optimistic head check failed (stored head ≠ expected).
    HeadConflict { expected: i64, observed: i64 },
    /// Any other database error, verbatim.
    Failed(String),
}

/// Stage 1 — execution-identity dedupe read (the same predicate
/// `ledger::commit` uses on `events.metadata->>'execution_id'`).
pub async fn dedupe_read(
    tx: &DatabaseTransaction,
    execution_id: Uuid,
) -> Result<Option<i64>, DbErr> {
    let row = tx
        .query_one(Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT version::text AS version FROM events \
             WHERE metadata->>'execution_id' = $1",
            [execution_id.to_string().into()],
        ))
        .await?;
    match row {
        Some(r) => {
            let v: i64 = r
                .try_get::<String>("", "version")
                .ok()
                .and_then(|s| s.parse().ok())
                .unwrap_or(0);
            Ok(Some(v))
        }
        None => Ok(None),
    }
}

/// Stage 2 — stream head read (`COALESCE(MAX(version), 0)`), the optimistic
/// concurrency input.
pub async fn head_read(tx: &DatabaseTransaction, aggregate_id: Uuid) -> Result<i64, DbErr> {
    let row = tx
        .query_one(Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT COALESCE(MAX(version), 0)::text AS head \
             FROM events WHERE aggregate_id = $1::uuid",
            [aggregate_id.to_string().into()],
        ))
        .await?;
    let head = row
        .and_then(|r| r.try_get::<String>("", "head").ok())
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    Ok(head)
}

/// Stage 3 — the event INSERT itself (same column set `ledger::commit`
/// writes; `unique_aggregate_version` / `idx_events_execution_id` are the
/// raced backstops). Returns the new `event_id`.
pub async fn insert_event(
    tx: &DatabaseTransaction,
    aggregate_id: Uuid,
    new_version: i64,
    event_type: &str,
    data: &serde_json::Value,
    metadata: &serde_json::Value,
) -> Result<Uuid, DbErr> {
    let row = tx
        .query_one(Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "INSERT INTO events \
             (aggregate_type, aggregate_id, version, event_type, data, metadata) \
             VALUES ('LEDGER', $1::uuid, $2, $3, $4::jsonb, $5::jsonb) \
             RETURNING event_id::text AS event_id",
            [
                aggregate_id.to_string().into(),
                new_version.into(),
                event_type.to_string().into(),
                data.to_string().into(),
                metadata.to_string().into(),
            ],
        ))
        .await?
        .ok_or_else(|| DbErr::RecordNotFound("inserted event missing".into()))?;
    let raw: String = row.try_get("", "event_id")?;
    Uuid::parse_str(&raw).map_err(|e| DbErr::Custom(format!("event_id uuid: {e}")))
}

/// Drive N staged commits on N independent backends as one deterministic
/// race.
///
/// Protocol per participant (one spawned task per spec):
/// 1. open its own scoped [`HarnessTx`];
/// 2. `head_read` — every participant observes pre-commit state;
/// 3. `gate.wait()` — all participants park at the insert hook point
///    (deterministic staging, not a sleep);
/// 4. `insert_event`; the winner commits, releasing any loser parked on the
///    unique-index slot, which then surfaces `UniqueViolation`.
///
/// Exactly-one-winner is guaranteed by PostgreSQL, never by timing: the
/// loser either blocks on the winner's uncommitted index entry or sees its
/// committed row — both yield `23505`.
///
/// `expect_head`: when `Some`, each participant asserts its `head_read`
/// equals it — the observed head becomes a deterministic precondition
/// (returned as `HeadConflict` otherwise).
pub async fn run_staged_commit_race(
    harness: &FinanceHarness,
    fixture: &TenantFixture,
    specs: Vec<StagedCommitSpec>,
    expect_head: Option<i64>,
) -> Vec<StageOutcome> {
    let gate = RaceGate::new(specs.len());
    let mut handles = Vec::with_capacity(specs.len());
    for spec in specs {
        let fixture = fixture.clone();
        let gate = gate.clone();
        let registry = harness.registry.clone();
        let handle = tokio::spawn(async move {
            // Own dedicated backend per participant — one transaction is one
            // PostgreSQL backend (failpoint/lock semantics need that mapping).
            let conn = match fixture.kind {
                super::fixtures::TenantKind::Pool => registry
                    .dedicated_tenant_pool_connection()
                    .await
                    .map_err(|e| e.to_string()),
                super::fixtures::TenantKind::Silo => registry
                    .silo(fixture.dsn.as_deref().unwrap_or_default())
                    .await
                    .map_err(|e| e.to_string()),
            };
            let conn = match conn {
                Ok(c) => c,
                Err(e) => return StageOutcome::Failed(format!("connect: {e}")),
            };
            let htx = match fixture.kind {
                super::fixtures::TenantKind::Pool => {
                    HarnessTx::begin_scoped(&conn, &fixture.schema).await
                }
                super::fixtures::TenantKind::Silo => HarnessTx::begin(&conn).await,
            };
            let htx = match htx {
                Ok(h) => h,
                Err(e) => return StageOutcome::Failed(format!("begin: {e}")),
            };
            // Hook point: dedupe read (when an execution identity is staged).
            if let Some(exec) = spec
                .metadata
                .get("execution_id")
                .and_then(|v| v.as_str())
                .and_then(|s| Uuid::parse_str(s).ok())
            {
                if let Err(e) = dedupe_read(&htx.tx, exec).await {
                    return StageOutcome::Failed(format!("dedupe_read: {e}"));
                }
            }
            // Hook point: head read → all participants observe pre-state.
            let head = match head_read(&htx.tx, spec.aggregate_id).await {
                Ok(h) => h,
                Err(e) => return StageOutcome::Failed(format!("head_read: {e}")),
            };
            if let Some(want) = expect_head {
                if head != want {
                    return StageOutcome::HeadConflict {
                        expected: want,
                        observed: head,
                    };
                }
            }
            // Deterministic staging: everyone parked at the insert hook.
            gate.wait().await;
            match insert_event(
                &htx.tx,
                spec.aggregate_id,
                spec.new_version,
                &spec.event_type,
                &spec.data,
                &spec.metadata,
            )
            .await
            {
                Ok(event_id) => match htx.commit().await {
                    Ok(()) => StageOutcome::Committed { event_id },
                    Err(e) => StageOutcome::Failed(format!("commit: {e}")),
                },
                Err(e) => {
                    if matches!(
                        e.sql_err(),
                        Some(sea_orm::SqlErr::UniqueConstraintViolation(_))
                    ) {
                        StageOutcome::UniqueViolation(e.to_string())
                    } else {
                        StageOutcome::Failed(format!("insert: {e}"))
                    }
                }
            }
        });
        handles.push(handle);
    }
    let mut outcomes = Vec::with_capacity(handles.len());
    for h in handles {
        outcomes.push(
            h.await
                .unwrap_or_else(|e| StageOutcome::Failed(format!("join: {e}"))),
        );
    }
    outcomes
}
