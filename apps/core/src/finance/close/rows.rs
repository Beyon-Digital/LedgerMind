//! Every `close_*` SQL statement — parameterized, no identifier
//! interpolation (the tenant schema is already scoped by the
//! transaction's `search_path`). Identities are deterministic sha256
//! truncations so a replayed command names the same rows.

use sea_orm::{ConnectionTrait, DatabaseTransaction};
use uuid::Uuid;

use super::error::CloseError;
use super::rowutil as ru;
use super::types::*;

/// `sha256` namespace-truncation — the dep-free deterministic id
/// derivation every lane uses (mirrors `intercompany::rows::operation_id`).
fn derive(namespace: &str, key: &str) -> Uuid {
    let digest = crate::finance::commands::digest::sha256(format!("{namespace}\0{key}").as_bytes());
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&digest[..16]);
    Uuid::from_bytes(bytes)
}

/// Deterministic definition identity — `sha256` over
/// (entity, book, code) so a replayed `definition.create` names the
/// same row.
pub fn definition_id(entity_id: &Uuid, book_id: &Uuid, code: &str) -> Uuid {
    derive(
        "ledgermind/finance/close/definition/v1",
        &format!("{entity_id}:{book_id}:{code}"),
    )
}

/// Deterministic run identity — `sha256` over
/// (entity, book, period, idempotency key): a replayed open names the
/// same run, and a fresh open after a reopen derives a new identity.
pub fn run_id(entity_id: &Uuid, book_id: &Uuid, period_id: &Uuid, key: &str) -> Uuid {
    derive(
        "ledgermind/finance/close/run/v1",
        &format!("{entity_id}:{book_id}:{period_id}:{key}"),
    )
}

/// Deterministic snapshot identity — one snapshot row per evaluating
/// command (replays name the same snapshot).
pub fn snapshot_id(run_id: &Uuid, command_id: &Uuid) -> Uuid {
    derive(
        "ledgermind/finance/close/snapshot/v1",
        &format!("{run_id}:{command_id}"),
    )
}

/// Deterministic signoff identity — one row per
/// (run, snapshot, principal, role); the table's UNIQUE pins the same
/// tuple so a replay dedupes.
pub fn signoff_id(run_id: &Uuid, snapshot_id: &Uuid, principal: &Uuid, role: &str) -> Uuid {
    derive(
        "ledgermind/finance/close/signoff/v1",
        &format!("{run_id}:{snapshot_id}:{principal}:{role}"),
    )
}

/// Deterministic invalidation identity — one ledger row per
/// (reopen command, subject).
pub fn invalidation_id(command_id: &Uuid, subject_kind: &str, subject_id: &str) -> Uuid {
    derive(
        "ledgermind/finance/close/invalidation/v1",
        &format!("{command_id}:{subject_kind}:{subject_id}"),
    )
}

// ---------------------------------------------------------------------------
// close_definitions
// ---------------------------------------------------------------------------

const DEFINITION_COLS: &str = "definition_id::text, entity_id::text, book_id::text, \
     code, name, owner, required_signoffs::text, exception_policy::text, status, \
     version::text, created_command_id::text, row_version::text";

fn decode_definition(row: &sea_orm::QueryResult) -> Result<CloseDefinition, CloseError> {
    Ok(CloseDefinition {
        definition_id: ru::req_uuid(row, "definition_id")?,
        entity_id: ru::req_uuid(row, "entity_id")?,
        book_id: ru::req_uuid(row, "book_id")?,
        code: ru::req_str(row, "code")?,
        name: ru::req_str(row, "name")?,
        owner: ru::req_str(row, "owner")?,
        required_signoffs: ru::req_i32(row, "required_signoffs")?,
        exception_policy: ru::req_json(row, "exception_policy")?,
        status: DefinitionStatus::parse(&ru::req_str(row, "status")?)
            .ok_or_else(|| CloseError::dependency("status_decode"))?,
        version: ru::req_i32(row, "version")?,
        created_command_id: ru::req_uuid(row, "created_command_id")?,
        row_version: ru::req_i64(row, "row_version")?,
    })
}

/// Insert a definition (replay-safe via ON CONFLICT DO NOTHING —
/// returns false when the identity already exists).
pub async fn insert_definition(
    tx: &DatabaseTransaction,
    row: &CloseDefinition,
) -> Result<bool, CloseError> {
    let out = tx
        .query_one(ru::stmt(
            "INSERT INTO close_definitions \
             (definition_id, entity_id, book_id, code, name, owner, \
              required_signoffs, exception_policy, status, version, \
              created_command_id) \
             VALUES ($1::uuid,$2::uuid,$3::uuid,$4,$5,$6,$7,$8::jsonb,$9,$10,$11::uuid) \
             ON CONFLICT (definition_id) DO NOTHING RETURNING definition_id::text",
            vec![
                row.definition_id.to_string().into(),
                row.entity_id.to_string().into(),
                row.book_id.to_string().into(),
                row.code.clone().into(),
                row.name.clone().into(),
                row.owner.clone().into(),
                row.required_signoffs.into(),
                ru::json(&row.exception_policy),
                row.status.as_str().into(),
                row.version.into(),
                row.created_command_id.to_string().into(),
            ],
        ))
        .await?;
    Ok(out.is_some())
}

/// Read a definition by id.
pub async fn get_definition(
    tx: &DatabaseTransaction,
    definition_id: &Uuid,
) -> Result<Option<CloseDefinition>, CloseError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "SELECT {DEFINITION_COLS} FROM close_definitions WHERE definition_id = $1::uuid"
            ),
            vec![definition_id.to_string().into()],
        ))
        .await?;
    row.as_ref().map(decode_definition).transpose()
}

/// Lock a definition row `FOR UPDATE` (write paths serialize on it).
pub async fn get_definition_for_update(
    tx: &DatabaseTransaction,
    definition_id: &Uuid,
) -> Result<Option<CloseDefinition>, CloseError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "SELECT {DEFINITION_COLS} FROM close_definitions \
                 WHERE definition_id = $1::uuid FOR UPDATE"
            ),
            vec![definition_id.to_string().into()],
        ))
        .await?;
    row.as_ref().map(decode_definition).transpose()
}

/// Read a definition by natural key.
pub async fn get_definition_by_code(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    book_id: &Uuid,
    code: &str,
) -> Result<Option<CloseDefinition>, CloseError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "SELECT {DEFINITION_COLS} FROM close_definitions \
                 WHERE entity_id = $1::uuid AND book_id = $2::uuid AND code = $3"
            ),
            vec![
                entity_id.to_string().into(),
                book_id.to_string().into(),
                code.to_string().into(),
            ],
        ))
        .await?;
    row.as_ref().map(decode_definition).transpose()
}

/// List definitions for a book, newest first.
pub async fn list_definitions(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    book_id: &Uuid,
) -> Result<Vec<CloseDefinition>, CloseError> {
    let rows = tx
        .query_all(ru::stmt(
            &format!(
                "SELECT {DEFINITION_COLS} FROM close_definitions \
                 WHERE entity_id = $1::uuid AND book_id = $2::uuid \
                 ORDER BY created_at, code"
            ),
            vec![entity_id.to_string().into(), book_id.to_string().into()],
        ))
        .await?;
    rows.iter().map(decode_definition).collect()
}

/// CAS-update a definition (revise/lifecycle). Returns false when the
/// row_version moved under the caller.
#[allow(clippy::too_many_arguments)]
pub async fn update_definition(
    tx: &DatabaseTransaction,
    definition_id: &Uuid,
    expected_version: i64,
    status: DefinitionStatus,
    version: i32,
    name: &str,
    owner: &str,
    required_signoffs: i32,
    exception_policy: &serde_json::Value,
) -> Result<bool, CloseError> {
    let out = tx
        .query_one(ru::stmt(
            "UPDATE close_definitions SET status = $2, version = $3, name = $4, \
             owner = $5, required_signoffs = $6, exception_policy = $7::jsonb, \
             updated_at = NOW(), row_version = row_version + 1 \
             WHERE definition_id = $1::uuid AND row_version = $8 \
             RETURNING definition_id::text",
            vec![
                definition_id.to_string().into(),
                status.as_str().into(),
                version.into(),
                name.to_string().into(),
                owner.to_string().into(),
                required_signoffs.into(),
                ru::json(exception_policy),
                expected_version.into(),
            ],
        ))
        .await?;
    Ok(out.is_some())
}

// ---------------------------------------------------------------------------
// close_definition_checks (append-only per version)
// ---------------------------------------------------------------------------

/// Insert one check row under a definition version.
pub async fn insert_check(
    tx: &DatabaseTransaction,
    definition_id: &Uuid,
    definition_version: i32,
    check: &DefinitionCheck,
) -> Result<(), CloseError> {
    tx.execute(ru::stmt(
        "INSERT INTO close_definition_checks \
         (definition_id, definition_version, check_key, ordinal, kind, level, \
          params, evidence_required, waivable) \
         VALUES ($1::uuid,$2,$3,$4,$5,$6,$7::jsonb,$8,$9)",
        vec![
            definition_id.to_string().into(),
            definition_version.into(),
            check.check_key.clone().into(),
            check.ordinal.into(),
            check.kind.as_str().into(),
            check.level.as_str().into(),
            ru::json(&check.params),
            check.evidence_required.into(),
            check.waivable.into(),
        ],
    ))
    .await?;
    Ok(())
}

fn decode_check(row: &sea_orm::QueryResult) -> Result<DefinitionCheck, CloseError> {
    Ok(DefinitionCheck {
        check_key: ru::req_str(row, "check_key")?,
        ordinal: ru::req_i32(row, "ordinal")?,
        kind: CheckKind::parse(&ru::req_str(row, "kind")?)
            .ok_or_else(|| CloseError::dependency("kind_decode"))?,
        level: CheckLevel::parse(&ru::req_str(row, "level")?)
            .ok_or_else(|| CloseError::dependency("level_decode"))?,
        params: ru::req_json(row, "params")?,
        evidence_required: ru::req_bool(row, "evidence_required")?,
        waivable: ru::req_bool(row, "waivable")?,
    })
}

/// The check set for a definition version, ordinal-ordered.
pub async fn list_checks(
    tx: &DatabaseTransaction,
    definition_id: &Uuid,
    definition_version: i32,
) -> Result<Vec<DefinitionCheck>, CloseError> {
    let rows = tx
        .query_all(ru::stmt(
            "SELECT check_key, ordinal::text, kind, level, params::text, \
             evidence_required::text, waivable::text \
             FROM close_definition_checks \
             WHERE definition_id = $1::uuid AND definition_version = $2 \
             ORDER BY ordinal",
            vec![definition_id.to_string().into(), definition_version.into()],
        ))
        .await?;
    rows.iter().map(decode_check).collect()
}

// ---------------------------------------------------------------------------
// close_runs
// ---------------------------------------------------------------------------

const RUN_COLS: &str = "run_id::text, entity_id::text, book_id::text, \
     fiscal_period_id::text, definition_id::text, definition_version::text, \
     status, commit_snapshot_id::text, committed_command_id::text, \
     reopened_command_id::text, reopen_reason, row_version::text";

fn decode_run(row: &sea_orm::QueryResult) -> Result<CloseRun, CloseError> {
    Ok(CloseRun {
        run_id: ru::req_uuid(row, "run_id")?,
        entity_id: ru::req_uuid(row, "entity_id")?,
        book_id: ru::req_uuid(row, "book_id")?,
        fiscal_period_id: ru::req_uuid(row, "fiscal_period_id")?,
        definition_id: ru::req_uuid(row, "definition_id")?,
        definition_version: ru::req_i32(row, "definition_version")?,
        status: RunStatus::parse(&ru::req_str(row, "status")?)
            .ok_or_else(|| CloseError::dependency("status_decode"))?,
        commit_snapshot_id: ru::opt_uuid(row, "commit_snapshot_id")?,
        committed_command_id: ru::opt_uuid(row, "committed_command_id")?,
        reopened_command_id: ru::opt_uuid(row, "reopened_command_id")?,
        reopen_reason: ru::opt_str(row, "reopen_reason")?,
        row_version: ru::req_i64(row, "row_version")?,
    })
}

/// Insert a run (replay-safe — returns false when the derived identity
/// already exists).
pub async fn insert_run(
    tx: &DatabaseTransaction,
    row: &CloseRun,
    created_command_id: &Uuid,
) -> Result<bool, CloseError> {
    let out = tx
        .query_one(ru::stmt(
            "INSERT INTO close_runs \
             (run_id, entity_id, book_id, fiscal_period_id, definition_id, \
              definition_version, status, created_command_id) \
             VALUES ($1::uuid,$2::uuid,$3::uuid,$4::uuid,$5::uuid,$6,'OPEN',$7::uuid) \
             ON CONFLICT (run_id) DO NOTHING RETURNING run_id::text",
            vec![
                row.run_id.to_string().into(),
                row.entity_id.to_string().into(),
                row.book_id.to_string().into(),
                row.fiscal_period_id.to_string().into(),
                row.definition_id.to_string().into(),
                row.definition_version.into(),
                created_command_id.to_string().into(),
            ],
        ))
        .await?;
    Ok(out.is_some())
}

/// Read a run by id.
pub async fn get_run(
    tx: &DatabaseTransaction,
    run_id: &Uuid,
) -> Result<Option<CloseRun>, CloseError> {
    let row = tx
        .query_one(ru::stmt(
            &format!("SELECT {RUN_COLS} FROM close_runs WHERE run_id = $1::uuid"),
            vec![run_id.to_string().into()],
        ))
        .await?;
    row.as_ref().map(decode_run).transpose()
}

/// Lock a run `FOR UPDATE` — every mutating command serializes on it.
pub async fn get_run_for_update(
    tx: &DatabaseTransaction,
    run_id: &Uuid,
) -> Result<Option<CloseRun>, CloseError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "SELECT {RUN_COLS} FROM close_runs \
                 WHERE run_id = $1::uuid FOR UPDATE"
            ),
            vec![run_id.to_string().into()],
        ))
        .await?;
    row.as_ref().map(decode_run).transpose()
}

/// The OPEN run covering a (book, period), if any.
pub async fn open_run_for_period(
    tx: &DatabaseTransaction,
    book_id: &Uuid,
    period_id: &Uuid,
) -> Result<Option<CloseRun>, CloseError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "SELECT {RUN_COLS} FROM close_runs \
                 WHERE book_id = $1::uuid AND fiscal_period_id = $2::uuid \
                   AND status = 'OPEN'"
            ),
            vec![book_id.to_string().into(), period_id.to_string().into()],
        ))
        .await?;
    row.as_ref().map(decode_run).transpose()
}

/// The most recent run covering a (book, period) — for reopen.
pub async fn latest_run_for_period(
    tx: &DatabaseTransaction,
    book_id: &Uuid,
    period_id: &Uuid,
) -> Result<Option<CloseRun>, CloseError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "SELECT {RUN_COLS} FROM close_runs \
                 WHERE book_id = $1::uuid AND fiscal_period_id = $2::uuid \
                 ORDER BY created_at DESC, run_id LIMIT 1"
            ),
            vec![book_id.to_string().into(), period_id.to_string().into()],
        ))
        .await?;
    row.as_ref().map(decode_run).transpose()
}

/// Stamp a commit on the run (CAS on row_version).
pub async fn mark_run_committed(
    tx: &DatabaseTransaction,
    run_id: &Uuid,
    expected_version: i64,
    commit_snapshot_id: &Uuid,
    command_id: &Uuid,
    fully_closed: bool,
) -> Result<bool, CloseError> {
    // A SOFT_CLOSED commit keeps the run OPEN (the gate still holds);
    // the CLOSED commit marks it COMMITTED.
    let out = tx
        .query_one(ru::stmt(
            "UPDATE close_runs SET \
             status = CASE WHEN $5 THEN 'COMMITTED' ELSE 'OPEN' END, \
             commit_snapshot_id = CASE WHEN $5 THEN $3::uuid \
                 ELSE commit_snapshot_id END, \
             committed_command_id = CASE WHEN $5 THEN $4::uuid \
                 ELSE committed_command_id END, \
             committed_at = CASE WHEN $5 THEN NOW() ELSE committed_at END, \
             updated_at = NOW(), row_version = row_version + 1 \
             WHERE run_id = $1::uuid AND row_version = $2 AND status = 'OPEN' \
             RETURNING run_id::text",
            vec![
                run_id.to_string().into(),
                expected_version.into(),
                commit_snapshot_id.to_string().into(),
                command_id.to_string().into(),
                fully_closed.into(),
            ],
        ))
        .await?;
    Ok(out.is_some())
}

/// Stamp a reopen on the committed run (CAS on row_version).
pub async fn mark_run_reopened(
    tx: &DatabaseTransaction,
    run_id: &Uuid,
    command_id: &Uuid,
    reason: &str,
) -> Result<bool, CloseError> {
    let out = tx
        .query_one(ru::stmt(
            "UPDATE close_runs SET status = 'REOPENED', \
             reopened_command_id = $2::uuid, reopened_at = NOW(), \
             reopen_reason = $3, updated_at = NOW(), row_version = row_version + 1 \
             WHERE run_id = $1::uuid AND status = 'COMMITTED' \
             RETURNING run_id::text",
            vec![
                run_id.to_string().into(),
                command_id.to_string().into(),
                reason.to_string().into(),
            ],
        ))
        .await?;
    Ok(out.is_some())
}

// ---------------------------------------------------------------------------
// close_readiness_snapshots + close_readiness_results (append-only)
// ---------------------------------------------------------------------------

/// Insert a readiness snapshot header.
#[allow(clippy::too_many_arguments)]
pub async fn insert_snapshot(
    tx: &DatabaseTransaction,
    snapshot_id: &Uuid,
    run_id: &Uuid,
    definition_version: i32,
    book_head: i64,
    for_commit: bool,
    evaluator_kind: &str,
    evaluator_id: &Uuid,
    command_id: &Uuid,
) -> Result<bool, CloseError> {
    let out = tx
        .query_one(ru::stmt(
            "INSERT INTO close_readiness_snapshots \
             (snapshot_id, run_id, definition_version, book_head, for_commit, \
              evaluator_kind, evaluator_id, command_id) \
             VALUES ($1::uuid,$2::uuid,$3,$4,$5,$6,$7::uuid,$8::uuid) \
             ON CONFLICT (snapshot_id) DO NOTHING RETURNING snapshot_id::text",
            vec![
                snapshot_id.to_string().into(),
                run_id.to_string().into(),
                definition_version.into(),
                book_head.into(),
                for_commit.into(),
                evaluator_kind.to_string().into(),
                evaluator_id.to_string().into(),
                command_id.to_string().into(),
            ],
        ))
        .await?;
    Ok(out.is_some())
}

/// Insert one per-check result row.
pub async fn insert_result(
    tx: &DatabaseTransaction,
    snapshot_id: &Uuid,
    outcome: &CheckOutcome,
) -> Result<(), CloseError> {
    tx.execute(ru::stmt(
        "INSERT INTO close_readiness_results \
         (snapshot_id, check_key, level, kind, verdict, source_version, detail) \
         VALUES ($1::uuid,$2,$3,$4,$5,$6::jsonb,$7::jsonb)",
        vec![
            snapshot_id.to_string().into(),
            outcome.check_key.clone().into(),
            outcome.level.as_str().into(),
            outcome.kind.as_str().into(),
            outcome.verdict.as_str().into(),
            ru::json(&outcome.source_version),
            ru::json(&outcome.detail),
        ],
    ))
    .await?;
    Ok(())
}

fn decode_snapshot(row: &sea_orm::QueryResult) -> Result<ReadinessSnapshot, CloseError> {
    Ok(ReadinessSnapshot {
        snapshot_id: ru::req_uuid(row, "snapshot_id")?,
        run_id: ru::req_uuid(row, "run_id")?,
        definition_version: ru::req_i32(row, "definition_version")?,
        book_head: ru::req_i64(row, "book_head")?,
        for_commit: ru::req_bool(row, "for_commit")?,
        evaluator_kind: ru::req_str(row, "evaluator_kind")?,
        evaluator_id: ru::req_uuid(row, "evaluator_id")?,
        command_id: ru::req_uuid(row, "command_id")?,
        evaluated_at: ru::req_str(row, "evaluated_at")?,
    })
}

const SNAPSHOT_COLS: &str = "snapshot_id::text, run_id::text, \
     definition_version::text, book_head::text, for_commit::text, \
     evaluator_kind, evaluator_id::text, command_id::text, \
     evaluated_at::text";

/// Snapshot rows for a run, newest first.
pub async fn snapshots_for_run(
    tx: &DatabaseTransaction,
    run_id: &Uuid,
) -> Result<Vec<ReadinessSnapshot>, CloseError> {
    let rows = tx
        .query_all(ru::stmt(
            &format!(
                "SELECT {SNAPSHOT_COLS} FROM close_readiness_snapshots \
                 WHERE run_id = $1::uuid ORDER BY evaluated_at DESC, snapshot_id"
            ),
            vec![run_id.to_string().into()],
        ))
        .await?;
    rows.iter().map(decode_snapshot).collect()
}

/// The most recent non-commit snapshot for a run (the attestable
/// surface signoffs bind to).
pub async fn latest_eval_snapshot(
    tx: &DatabaseTransaction,
    run_id: &Uuid,
) -> Result<Option<ReadinessSnapshot>, CloseError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "SELECT {SNAPSHOT_COLS} FROM close_readiness_snapshots \
                 WHERE run_id = $1::uuid AND NOT for_commit \
                 ORDER BY evaluated_at DESC, snapshot_id LIMIT 1"
            ),
            vec![run_id.to_string().into()],
        ))
        .await?;
    row.as_ref().map(decode_snapshot).transpose()
}

/// Result rows for a snapshot.
pub async fn results_for_snapshot(
    tx: &DatabaseTransaction,
    snapshot_id: &Uuid,
) -> Result<Vec<ReadinessResult>, CloseError> {
    let rows = tx
        .query_all(ru::stmt(
            "SELECT check_key, level, kind, verdict, source_version::text, \
             detail::text FROM close_readiness_results \
             WHERE snapshot_id = $1::uuid ORDER BY check_key",
            vec![snapshot_id.to_string().into()],
        ))
        .await?;
    rows.iter()
        .map(|row| {
            Ok(ReadinessResult {
                check_key: ru::req_str(row, "check_key")?,
                level: CheckLevel::parse(&ru::req_str(row, "level")?)
                    .ok_or_else(|| CloseError::dependency("level_decode"))?,
                kind: CheckKind::parse(&ru::req_str(row, "kind")?)
                    .ok_or_else(|| CloseError::dependency("kind_decode"))?,
                verdict: Verdict::parse(&ru::req_str(row, "verdict")?)
                    .ok_or_else(|| CloseError::dependency("verdict_decode"))?,
                source_version: ru::req_json(row, "source_version")?,
                detail: ru::req_json(row, "detail")?,
            })
        })
        .collect()
}

// ---------------------------------------------------------------------------
// close_signoffs (append-only)
// ---------------------------------------------------------------------------

/// Insert a signoff attestation (deduped by the table's UNIQUE).
#[allow(clippy::too_many_arguments)]
pub async fn insert_signoff(
    tx: &DatabaseTransaction,
    signoff_id: &Uuid,
    run_id: &Uuid,
    snapshot_id: &Uuid,
    role: &str,
    note: Option<&str>,
    principal_kind: &str,
    principal_id: &Uuid,
    command_id: &Uuid,
) -> Result<bool, CloseError> {
    let out = tx
        .query_one(ru::stmt(
            "INSERT INTO close_signoffs \
             (signoff_id, run_id, snapshot_id, role, note, principal_kind, \
              principal_id, command_id) \
             VALUES ($1::uuid,$2::uuid,$3::uuid,$4,$5,$6,$7::uuid,$8::uuid) \
             ON CONFLICT (run_id, snapshot_id, principal_id, role) DO NOTHING \
             RETURNING signoff_id::text",
            vec![
                signoff_id.to_string().into(),
                run_id.to_string().into(),
                snapshot_id.to_string().into(),
                role.to_string().into(),
                note.map(|n| n.to_string()).into(),
                principal_kind.to_string().into(),
                principal_id.to_string().into(),
                command_id.to_string().into(),
            ],
        ))
        .await?;
    Ok(out.is_some())
}

/// Signoff rows for a snapshot.
pub async fn signoffs_for_snapshot(
    tx: &DatabaseTransaction,
    snapshot_id: &Uuid,
) -> Result<Vec<(String, String, String)>, CloseError> {
    let rows = tx
        .query_all(ru::stmt(
            "SELECT role, principal_kind, principal_id::text \
             FROM close_signoffs WHERE snapshot_id = $1::uuid \
             ORDER BY role, principal_id",
            vec![snapshot_id.to_string().into()],
        ))
        .await?;
    rows.iter()
        .map(|row| {
            Ok((
                ru::req_str(row, "role")?,
                ru::req_str(row, "principal_kind")?,
                ru::req_str(row, "principal_id")?,
            ))
        })
        .collect()
}

/// Signoff rows attached to any snapshot of a run (for reads).
pub async fn signoffs_for_run(
    tx: &DatabaseTransaction,
    run_id: &Uuid,
) -> Result<Vec<(Uuid, String, String, String)>, CloseError> {
    let rows = tx
        .query_all(ru::stmt(
            "SELECT snapshot_id::text, role, principal_kind, principal_id::text \
             FROM close_signoffs WHERE run_id = $1::uuid \
             ORDER BY created_at, role",
            vec![run_id.to_string().into()],
        ))
        .await?;
    rows.iter()
        .map(|row| {
            Ok((
                ru::req_uuid(row, "snapshot_id")?,
                ru::req_str(row, "role")?,
                ru::req_str(row, "principal_kind")?,
                ru::req_str(row, "principal_id")?,
            ))
        })
        .collect()
}

// ---------------------------------------------------------------------------
// close_run_evidence (append-only)
// ---------------------------------------------------------------------------

/// Bind an evidence object to a run (optionally to a check_key).
#[allow(clippy::too_many_arguments)]
pub async fn insert_run_evidence(
    tx: &DatabaseTransaction,
    run_id: &Uuid,
    evidence_id: &Uuid,
    check_key: Option<&str>,
    link_kind: &str,
    asserted_by_kind: &str,
    asserted_by_id: &Uuid,
    command_id: &Uuid,
) -> Result<bool, CloseError> {
    let out = tx
        .query_one(ru::stmt(
            "INSERT INTO close_run_evidence \
             (run_id, evidence_id, check_key, link_kind, asserted_by_kind, \
              asserted_by_id, command_id) \
             VALUES ($1::uuid,$2::uuid,$3,$4,$5,$6::uuid,$7::uuid) \
             ON CONFLICT (run_id, evidence_id) DO NOTHING RETURNING evidence_id::text",
            vec![
                run_id.to_string().into(),
                evidence_id.to_string().into(),
                check_key.map(|k| k.to_string()).into(),
                link_kind.to_string().into(),
                asserted_by_kind.to_string().into(),
                asserted_by_id.to_string().into(),
                command_id.to_string().into(),
            ],
        ))
        .await?;
    Ok(out.is_some())
}

/// Evidence bindings for a run (evidence_id + optional check_key).
pub async fn evidence_for_run(
    tx: &DatabaseTransaction,
    run_id: &Uuid,
) -> Result<Vec<(Uuid, Option<String>)>, CloseError> {
    let rows = tx
        .query_all(ru::stmt(
            "SELECT evidence_id::text, check_key FROM close_run_evidence \
             WHERE run_id = $1::uuid ORDER BY created_at, evidence_id",
            vec![run_id.to_string().into()],
        ))
        .await?;
    rows.iter()
        .map(|row| {
            Ok((
                ru::req_uuid(row, "evidence_id")?,
                ru::opt_str(row, "check_key")?,
            ))
        })
        .collect()
}

/// The evidence object itself must live in this entity scope (the
/// bindings table is the run's; the P9 edge proves scope too).
pub async fn evidence_exists_in_scope(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    evidence_id: &Uuid,
) -> Result<bool, CloseError> {
    let row = tx
        .query_one(ru::stmt(
            "SELECT evidence_id::text FROM evidence_objects \
             WHERE entity_id = $1::uuid AND evidence_id = $2::uuid",
            vec![entity_id.to_string().into(), evidence_id.to_string().into()],
        ))
        .await?;
    Ok(row.is_some())
}

// ---------------------------------------------------------------------------
// close_invalidations (append-only)
// ---------------------------------------------------------------------------

/// Record one invalidation ledger entry.
#[allow(clippy::too_many_arguments)]
pub async fn insert_invalidation(
    tx: &DatabaseTransaction,
    invalidation_id: &Uuid,
    entity_id: &Uuid,
    book_id: &Uuid,
    period_id: &Uuid,
    subject_kind: &str,
    subject_id: &str,
    reopen_command_id: &Uuid,
    reason: Option<&str>,
) -> Result<(), CloseError> {
    tx.execute(ru::stmt(
        "INSERT INTO close_invalidations \
         (invalidation_id, entity_id, book_id, fiscal_period_id, subject_kind, \
          subject_id, reopen_command_id, reason) \
         VALUES ($1::uuid,$2::uuid,$3::uuid,$4::uuid,$5,$6,$7::uuid,$8) \
         ON CONFLICT (invalidation_id) DO NOTHING",
        vec![
            invalidation_id.to_string().into(),
            entity_id.to_string().into(),
            book_id.to_string().into(),
            period_id.to_string().into(),
            subject_kind.to_string().into(),
            subject_id.to_string().into(),
            reopen_command_id.to_string().into(),
            reason.map(|r| r.to_string()).into(),
        ],
    ))
    .await?;
    Ok(())
}

/// Invalidation rows for a period, newest first.
pub async fn invalidations_for_period(
    tx: &DatabaseTransaction,
    period_id: &Uuid,
) -> Result<Vec<(String, String, String, String)>, CloseError> {
    let rows = tx
        .query_all(ru::stmt(
            "SELECT invalidation_id::text, subject_kind, subject_id, \
             reopen_command_id::text FROM close_invalidations \
             WHERE fiscal_period_id = $1::uuid ORDER BY created_at, invalidation_id",
            vec![period_id.to_string().into()],
        ))
        .await?;
    rows.iter()
        .map(|row| {
            Ok((
                ru::req_str(row, "invalidation_id")?,
                ru::req_str(row, "subject_kind")?,
                ru::req_str(row, "subject_id")?,
                ru::req_str(row, "reopen_command_id")?,
            ))
        })
        .collect()
}

// ---------------------------------------------------------------------------
// close_period_epochs — the close/reopen watermarks
// ---------------------------------------------------------------------------

/// Read the epoch row for a (book, period).
pub async fn get_epoch(
    tx: &DatabaseTransaction,
    book_id: &Uuid,
    period_id: &Uuid,
) -> Result<(i64, i64), CloseError> {
    let row = tx
        .query_one(ru::stmt(
            "SELECT close_epoch::text, reopen_epoch::text FROM close_period_epochs \
             WHERE book_id = $1::uuid AND fiscal_period_id = $2::uuid",
            vec![book_id.to_string().into(), period_id.to_string().into()],
        ))
        .await?;
    match row {
        Some(r) => Ok((
            ru::req_i64(&r, "close_epoch")?,
            ru::req_i64(&r, "reopen_epoch")?,
        )),
        None => Ok((0, 0)),
    }
}

/// Bump `close_epoch` for the (book, period); stamps the close command.
pub async fn bump_close_epoch(
    tx: &DatabaseTransaction,
    book_id: &Uuid,
    period_id: &Uuid,
    command_id: &Uuid,
) -> Result<(), CloseError> {
    tx.execute(ru::stmt(
        "INSERT INTO close_period_epochs \
         (book_id, fiscal_period_id, close_epoch, last_close_command_id, closed_at) \
         VALUES ($1::uuid,$2::uuid,1,$3::uuid,NOW()) \
         ON CONFLICT (book_id, fiscal_period_id) DO UPDATE SET \
           close_epoch = close_period_epochs.close_epoch + 1, \
           last_close_command_id = $3::uuid, closed_at = NOW(), \
           updated_at = NOW(), \
           row_version = close_period_epochs.row_version + 1",
        vec![
            book_id.to_string().into(),
            period_id.to_string().into(),
            command_id.to_string().into(),
        ],
    ))
    .await?;
    Ok(())
}

/// Bump `reopen_epoch`; stamps the reopen command.
pub async fn bump_reopen_epoch(
    tx: &DatabaseTransaction,
    book_id: &Uuid,
    period_id: &Uuid,
    command_id: &Uuid,
) -> Result<(), CloseError> {
    tx.execute(ru::stmt(
        "INSERT INTO close_period_epochs \
         (book_id, fiscal_period_id, reopen_epoch, last_reopen_command_id, reopened_at) \
         VALUES ($1::uuid,$2::uuid,1,$3::uuid,NOW()) \
         ON CONFLICT (book_id, fiscal_period_id) DO UPDATE SET \
           reopen_epoch = close_period_epochs.reopen_epoch + 1, \
           last_reopen_command_id = $3::uuid, reopened_at = NOW(), \
           updated_at = NOW(), \
           row_version = close_period_epochs.row_version + 1",
        vec![
            book_id.to_string().into(),
            period_id.to_string().into(),
            command_id.to_string().into(),
        ],
    ))
    .await?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Shared lock/version helpers
// ---------------------------------------------------------------------------

/// Take the period row's `FOR UPDATE` lock (the close-side half of the
/// posting/close serialization: postings hold FOR SHARE via
/// `period_guard_for`). Returns the row's current version.
pub async fn lock_period_row(
    tx: &DatabaseTransaction,
    period_id: &Uuid,
) -> Result<Option<i32>, CloseError> {
    let row = tx
        .query_one(ru::stmt(
            "SELECT version::text FROM fiscal_periods \
             WHERE id = $1::uuid FOR UPDATE",
            vec![period_id.to_string().into()],
        ))
        .await?;
    row.map(|r| ru::req_i64(&r, "version").map(|v| v as i32))
        .transpose()
}

/// The book's commit watermark (`book_heads.head`, 0 when untouched) —
/// the book-level source version every snapshot pins to.
pub async fn book_head(tx: &DatabaseTransaction, book_id: &Uuid) -> Result<i64, CloseError> {
    let row = tx
        .query_one(ru::stmt(
            "SELECT head::text FROM book_heads WHERE book_id = $1::uuid",
            vec![book_id.to_string().into()],
        ))
        .await?;
    match row {
        Some(r) => ru::req_i64(&r, "head"),
        None => Ok(0),
    }
}

/// Whether a (possibly sibling-lane) table exists in this tenant schema
/// — evaluators return UNAVAILABLE rather than erroring on an
/// unprovisioned lane.
pub async fn table_exists(tx: &DatabaseTransaction, name: &str) -> Result<bool, CloseError> {
    let row = tx
        .query_one(ru::stmt(
            "SELECT to_regclass($1)::text AS t",
            vec![name.to_string().into()],
        ))
        .await?;
    Ok(row
        .and_then(|r| r.try_get::<Option<String>>("", "t").ok().flatten())
        .is_some())
}
