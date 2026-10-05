//! Native CQRS command handler — replaces the gRPC hop entirely.
//!
//! Port of the reference `resolvers_command` semantics onto the real
//! event-sourced write path that PRD §5 specifies (previously implemented
//! nowhere: the Python perimeter forwarded RPCs to a Rust validation stub).
//!
//! Flow inside the caller's tenant-scoped transaction:
//! 1. Validate `expected_version ∈ 0..=i32::MAX-1`; out-of-range ⇒ failure
//!    outcome naming the range, **no writes** (Requirement 8.3).
//! 2. Read the stored stream head for `(aggregate_id)`; a head ≠
//!    `expected_version` is an optimistic-concurrency conflict ⇒ failure
//!    outcome; nothing written (Requirement 8.4).
//! 3. Append exactly one `events` row at `version = head + 1`, payload JSON
//!    passed through **verbatim** (snake_case keys, string amounts — never
//!    float-parsed, Requirement 8.1); `unique_aggregate_version` is the
//!    concurrency backstop under racing writers.
//! 4. Apply projections for known commands in the SAME transaction
//!    (Requirement 8.5); any projection error rolls everything back. The
//!    [`dispatch`] registry decides per lane: legacy commits run the legacy
//!    projectors, canonical commits append lineage only — their UoW handler
//!    writes canonical book rows in the same transaction — and unmapped
//!    command types reject BEFORE the insert instead of reporting success
//!    for recorded-but-unprojected work (HC03).
//!
//! Failure never propagates as an error return from `commit` — every failure
//! mode degrades to [`CommitOutcome`] with `success=false` and non-empty
//! `tracking_error`, mirroring the reference client's resilience contract
//! (Requirements 8.4, 12 of the reference spec).

use serde_json::Value as JsonValue;
use uuid::Uuid;

use super::dispatch;
use sea_orm::{ConnectionTrait, DatabaseTransaction, Statement};

/// Valid inclusive range for `expected_version` (Requirement 8.3) — mirrors
/// the ledger core's wire contract (`i32::MAX - 1` guarantees `+1` never
/// overflows).
pub const MIN_EXPECTED_VERSION: i32 = 0;
pub const MAX_EXPECTED_VERSION: i32 = i32::MAX - 1;

/// Validation-failure execution code (reference contract).
pub const EXECUTION_CODE_VALIDATION_ERROR: i32 = 1;

/// One forwarded command, ready to commit.
pub struct CommitCommand {
    pub user_id: String,
    pub command_type: String,
    pub aggregate_id: Uuid,
    pub expected_version: i32,
    /// Verbatim payload JSON (string amounts preserved as-is).
    pub raw_json_payload: String,
    /// Copilot execution identity (`ai_executions.id` = proposal id) — when
    /// set, the event's metadata carries it and `idx_events_execution_id`
    /// makes the commit idempotent: a retried dispatch reads back the prior
    /// committed event instead of writing a second effect.
    pub execution_id: Option<Uuid>,
    /// LM-PAR-01 hard-cutover marker — `true` only for callers entering
    /// through the canonical finance runtime (the posting bridge and the
    /// books leg runner). Once any profile in the tenant has activated
    /// canonical books (`legal_entity_profile.migration_state = 'ACTIVE'`),
    /// commits without this marker — the legacy direct-write paths — fail
    /// closed instead of appending effects the canonical boundary never
    /// authorized.
    pub canonical_runtime: bool,
}

/// Toolchain-neutral outcome mapped by resolvers onto TransactionStatus /
/// ReconciliationStatus.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitOutcome {
    pub success: bool,
    pub execution_code: i32,
    pub dynamic_version: i32,
    pub tracking_error: String,
    /// True when this call matched an already-committed `execution_id` — the
    /// prior event is the result; nothing new was appended.
    pub deduplicated: bool,
}

impl CommitOutcome {
    pub fn failure(execution_code: i32, tracking_error: impl Into<String>) -> Self {
        Self {
            success: false,
            execution_code,
            dynamic_version: 0,
            tracking_error: tracking_error.into(),
            deduplicated: false,
        }
    }

    fn committed(dynamic_version: i32) -> Self {
        Self {
            success: true,
            execution_code: 0,
            dynamic_version,
            tracking_error: String::new(),
            deduplicated: false,
        }
    }

    /// The event for `execution_id` already exists — dedupe result.
    pub fn deduplicated(dynamic_version: i32) -> Self {
        Self {
            success: true,
            execution_code: 0,
            dynamic_version,
            tracking_error: String::new(),
            deduplicated: true,
        }
    }
}

/// Pure range/concurrency validation — unit-testable without any database
/// (Property 10 ports the ledger core's boundary suites).
pub fn validate_expected_version(expected_version: i32) -> Result<(), CommitOutcome> {
    if !(MIN_EXPECTED_VERSION..=MAX_EXPECTED_VERSION).contains(&expected_version) {
        return Err(CommitOutcome::failure(
            EXECUTION_CODE_VALIDATION_ERROR,
            format!(
                "expected_version {expected_version} is outside the valid range \
                 {MIN_EXPECTED_VERSION}..={MAX_EXPECTED_VERSION}"
            ),
        ));
    }
    Ok(())
}

/// Append the event + apply projections inside `tx`. See module docs.
///
/// `tenant_schema` is embedded only after the router's identifier gate; the
/// caller's transaction already carries `SET LOCAL search_path`.
pub async fn commit(
    tx: &DatabaseTransaction,
    cmd: CommitCommand,
) -> Result<CommitOutcome, sea_orm::DbErr> {
    // Step 0 — hard-cutover fence (LM-PAR-01). A tenant with activated
    // canonical books must not receive legacy direct writes: the single
    // canonical path (bridge/legs, `canonical_runtime = true`) is the
    // only way an event commits. Fails closed BEFORE validation, dedupe,
    // or any projection — no legacy effect survives activation.
    if !cmd.canonical_runtime {
        let activated = tx
            .query_one(Statement::from_sql_and_values(
                sea_orm::DatabaseBackend::Postgres,
                "SELECT EXISTS(SELECT 1 FROM legal_entity_profile \
                 WHERE migration_state = 'ACTIVE') AS activated",
                [],
            ))
            .await?
            .map(|row| row.try_get::<bool>("", "activated"))
            .transpose()?
            .unwrap_or(false);
        if activated {
            return Ok(CommitOutcome::failure(
                EXECUTION_CODE_VALIDATION_ERROR,
                "legacy_write_fenced:tenant activated canonical books — this \
                 writer is retired; route through the canonical finance runtime",
            ));
        }
    }

    // Step 1 — pure validation gate; failure mutates nothing.
    if let Err(outcome) = validate_expected_version(cmd.expected_version) {
        return Ok(outcome);
    }

    // Step 1.5 — dispatch gate (HC03). Only registered command types may
    // append, and only on a lane they're registered for. Rejection happens
    // before dedupe/head reads and the event insert: unknown work can no
    // longer be recorded-but-unprojected while reporting success.
    let lane = match dispatch::disposition(&cmd.command_type) {
        Some(d) if cmd.canonical_runtime => d.canonical,
        Some(d) => d.legacy,
        None => {
            return Ok(CommitOutcome::failure(
                EXECUTION_CODE_VALIDATION_ERROR,
                format!("unmapped_command_type:{}", cmd.command_type),
            ));
        }
    };
    if matches!(lane, dispatch::Lane::Unsupported) {
        return Ok(CommitOutcome::failure(
            EXECUTION_CODE_VALIDATION_ERROR,
            format!(
                "unsupported_command_lane:{}:{}",
                cmd.command_type,
                if cmd.canonical_runtime {
                    "canonical"
                } else {
                    "legacy"
                }
            ),
        ));
    }

    // Execution-identity dedupe: a retried AI dispatch carries the same
    // `execution_id`; if its event already exists inside this schema, the
    // prior commit is the answer — no second effect can be appended.
    if let Some(execution_id) = cmd.execution_id {
        let prior = tx
            .query_one(Statement::from_sql_and_values(
                sea_orm::DatabaseBackend::Postgres,
                "SELECT version::text AS version FROM events \
                 WHERE metadata->>'execution_id' = $1",
                [execution_id.to_string().into()],
            ))
            .await?;
        if let Some(row) = prior {
            let version: i64 = row
                .try_get::<String>("", "version")
                .ok()
                .and_then(|s| s.parse().ok())
                .unwrap_or(0);
            return Ok(CommitOutcome::deduplicated(version as i32));
        }
    }

    // Step 2 — optimistic concurrency against the stored stream state.
    let head_row = tx
        .query_one(Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT COALESCE(MAX(version), 0)::text AS head \
             FROM events WHERE aggregate_id = $1::uuid",
            [cmd.aggregate_id.to_string().into()],
        ))
        .await?;
    let head: i64 = head_row
        .map(|r| r.try_get::<String>("", "head"))
        .transpose()?
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);

    let expected = i64::from(cmd.expected_version);
    if head != expected {
        return Ok(CommitOutcome::failure(
            EXECUTION_CODE_VALIDATION_ERROR,
            format!(
                "version conflict for aggregate {}: stored head {head} does not \
                 match expected_version {}",
                cmd.aggregate_id, cmd.expected_version
            ),
        ));
    }
    let new_version = i64::from(cmd.expected_version) + 1;

    // Step 3 — append exactly one event. Payload/metadata stay JSONB; the
    // amount strings ride verbatim inside `data`.
    let mut metadata = serde_json::json!({
        "user_id": cmd.user_id,
        "command_type": cmd.command_type,
        // Which runtime appended this event — replay/migration decoders
        // distinguish canonical-written history from legacy-written.
        "runtime": if cmd.canonical_runtime {
            "canonical"
        } else {
            "legacy"
        },
    });
    if let Some(execution_id) = cmd.execution_id {
        metadata["execution_id"] = serde_json::json!(execution_id.to_string());
    }
    let inserted = match tx
        .query_one(Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "INSERT INTO events \
             (aggregate_type, aggregate_id, version, event_type, data, metadata) \
             VALUES ('LEDGER', $1::uuid, $2, $3, $4::jsonb, $5::jsonb) \
             RETURNING event_id::text AS event_id",
            [
                cmd.aggregate_id.to_string().into(),
                new_version.into(),
                cmd.command_type.clone().into(),
                serde_json::from_str::<JsonValue>(&cmd.raw_json_payload)
                    .unwrap_or(JsonValue::Null)
                    .into(),
                metadata.into(),
            ],
        ))
        .await
    {
        Ok(row) => {
            row.ok_or_else(|| sea_orm::DbErr::RecordNotFound("inserted event missing".into()))?
        }
        // A concurrent commit on this stream won the same version between
        // the head read and this insert — translate the uniqueness failure
        // into the standard version-conflict outcome instead of a 500. The
        // caller's transaction is now aborted; if the conflict was the
        // execution-id dedupe index, `forward` re-reads the committed event
        // in a fresh transaction.
        Err(e)
            if matches!(
                e.sql_err(),
                Some(sea_orm::SqlErr::UniqueConstraintViolation(_))
            ) =>
        {
            return Ok(CommitOutcome::failure(
                EXECUTION_CODE_VALIDATION_ERROR,
                format!(
                    "version conflict for aggregate {}: concurrent commit \
                     claimed version {new_version}",
                    cmd.aggregate_id
                ),
            ));
        }
        Err(e) => return Err(e),
    };
    // `events.event_id` (UUID) is the domain identity referenced by
    // projections; the BIGSERIAL `id` is storage-internal.
    let event_id: String = inserted.try_get("", "event_id")?;

    // Step 4 — projections in the SAME transaction (Req 8.5), resolved by
    // the dispatch registry. `External`/`Marker` lanes append only: the
    // canonical UoW handler already wrote its book rows in this
    // transaction, and markers are recorded-by-design. Unmapped types and
    // wrong-lane submissions were rejected at Step 1.5 — nothing reaches
    // here unhandled.
    match lane {
        dispatch::Lane::Projector(dispatch::ProjectorKind::JournalEntry) => {
            super::projections::apply_journal_entry(
                tx,
                &event_id,
                &cmd.aggregate_id.to_string(),
                &cmd.raw_json_payload,
            )
            .await?;
        }
        dispatch::Lane::Projector(dispatch::ProjectorKind::AccountUpsert) => {
            super::projections::apply_account_upsert(tx, &cmd.aggregate_id, &cmd.raw_json_payload)
                .await?;
        }
        dispatch::Lane::External | dispatch::Lane::Marker => {}
        dispatch::Lane::Unsupported => unreachable!("gated at step 1.5"),
    }

    Ok(OutcomeBuilder::committed_i64(new_version))
}

/// Small builder shim keeping i64→i32 conversion policy in one place.
struct OutcomeBuilder;

impl OutcomeBuilder {
    fn committed_i64(version: i64) -> CommitOutcome {
        debug_assert!(version > 0 && version <= i64::from(i32::MAX));
        CommitOutcome::committed(version as i32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Property 10: version-range boundaries — 0 and i32::MAX-1 accepted;
    /// below/at-the-top rejected with the verbatim range message; failure
    /// outcomes never carry a computed next version.
    /// Validates: Requirements 8.2, 8.3, 8.4 (port of ledger main.rs suites)
    #[test]
    fn version_boundaries_match_reference_contract() {
        // Accept lower boundary.
        assert!(validate_expected_version(0).is_ok());
        // Accept upper boundary.
        assert!(validate_expected_version(i32::MAX - 1).is_ok());
        // Reject negative.
        let err = validate_expected_version(-1).unwrap_err();
        assert!(!err.success);
        assert_eq!(err.execution_code, EXECUTION_CODE_VALIDATION_ERROR);
        assert_eq!(err.dynamic_version, 0, "failure must not compute a version");
        assert!(err.tracking_error.contains("expected_version"));
        assert!(err.tracking_error.contains("0..="));
        // Reject extreme negative.
        assert!(validate_expected_version(i32::MIN).is_err());
        // Reject overflowing max.
        let err = validate_expected_version(i32::MAX).unwrap_err();
        assert!(!err.success);
        assert_eq!(err.dynamic_version, 0);
        assert!(
            err.tracking_error.contains(&format!("{}", i32::MAX)),
            "error names the offending value: {}",
            err.tracking_error
        );
    }
}
