//! The versioned control registry — `control_definitions` +
//! `control_threshold_policies` writes and the policy window selection.
//!
//! A control is a row, not a heuristic: registration is a versioned
//! upsert — any changed definition field or new policy revision bumps
//! `version`, and every evaluation records the version + policy revision
//! it ran under ("threshold policies explain results").

use chrono::{NaiveDate, Utc};
use sea_orm::{ConnectionTrait, DatabaseTransaction};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::Invocation;

use super::digest;
use super::error::ControlError;
use super::rowutil::*;
use super::types::*;

/// The §15.1 built-in control set — seeded via `controls.seed`.
pub struct BuiltinControl {
    pub control_key: &'static str,
    pub name: &'static str,
    pub source_kind: ControlSource,
    pub severity: Severity,
    pub owner: &'static str,
    pub queue: &'static str,
    pub required: bool,
    pub description: &'static str,
    pub params: &'static str,
}

/// The eight named §15.1 controls, with sane default thresholds.
pub const BUILTIN: &[BuiltinControl] = &[
    BuiltinControl {
        control_key: "connector-freshness",
        name: "Connector freshness",
        source_kind: ControlSource::ConnectorFreshness,
        severity: Severity::Warn,
        owner: "finance-ops",
        queue: "controls",
        required: true,
        description: "ACTIVE provider connections silent beyond threshold",
        params: r#"{  "max_silence_secs": 86400  }"#,
    },
    BuiltinControl {
        control_key: "unmatched-residual",
        name: "Unmatched settlement residual",
        source_kind: ControlSource::UnmatchedResidual,
        severity: Severity::Warn,
        owner: "finance-ops",
        queue: "controls",
        required: true,
        description: "Unapplied payment residuals / QUEUED bank lines aged",
        params: r#"{  "min_age_secs": 604800  }"#,
    },
    BuiltinControl {
        control_key: "overdue-work",
        name: "Overdue work items",
        source_kind: ControlSource::OverdueWork,
        severity: Severity::Warn,
        owner: "finance-ops",
        queue: "controls",
        required: true,
        description: "Non-terminal work items past due_at + grace",
        params: r#"{  "grace_secs": 0  }"#,
    },
    BuiltinControl {
        control_key: "missing-evidence",
        name: "Missing payment evidence",
        source_kind: ControlSource::MissingEvidence,
        severity: Severity::Warn,
        owner: "finance-ops",
        queue: "controls",
        required: true,
        description: "RECORDED payments without an evidence link, aged",
        params: r#"{  "min_age_secs": 86400, "min_amount": "0"  }"#,
    },
    BuiltinControl {
        control_key: "duplicate-risk",
        name: "Duplicate-risk groups",
        source_kind: ControlSource::DuplicateRisk,
        severity: Severity::Critical,
        owner: "finance-ops",
        queue: "controls",
        required: true,
        description: "Ambiguous bank-line groups + same-value payment groups",
        params: r#"{  "min_group_size": 2  }"#,
    },
    BuiltinControl {
        control_key: "failed-execution",
        name: "Failed execution (dead letters)",
        source_kind: ControlSource::FailedExecution,
        severity: Severity::Critical,
        owner: "finance-ops",
        queue: "dead-letters",
        required: true,
        description: "Unresolved dead_letters rows — P08's failure surface",
        params: r#"{  "min_age_secs": 0  }"#,
    },
    BuiltinControl {
        control_key: "period-blocker",
        name: "Period close blockers",
        source_kind: ControlSource::PeriodBlocker,
        severity: Severity::Warn,
        owner: "close-owner",
        queue: "controls",
        required: true,
        description: "Fiscal periods still open past end_date + grace days",
        params: r#"{  "grace_days": 5  }"#,
    },
    BuiltinControl {
        control_key: "projection-parity",
        name: "Projection parity",
        source_kind: ControlSource::ProjectionParity,
        severity: Severity::Critical,
        owner: "finance-ops",
        queue: "controls",
        required: true,
        description: "Primary book journals vs projected_ledger_entries divergence",
        params: r#"{  "max_divergence": 0, "subject_sample": 16  }"#,
    },
];

// ---------------------------------------------------------------------------
// Reads
// ---------------------------------------------------------------------------

const DEF_COLS: &str = "control_id::text AS control_id, entity_id::text AS entity_id, \
     control_key, name, source_kind, severity, owner, queue, enabled, required, \
     description, version, created_at";

pub fn decode_definition(row: &sea_orm::QueryResult) -> Result<DefinitionRow, ControlError> {
    Ok(DefinitionRow {
        control_id: req_uuid(opt_str(row, "control_id")?, "control_id")?,
        entity_id: req_uuid(opt_str(row, "entity_id")?, "entity_id")?,
        control_key: req_str(row, "control_key")?,
        name: req_str(row, "name")?,
        source_kind: ControlSource::parse(&req_str(row, "source_kind")?)
            .ok_or_else(|| ControlError::dependency("source_kind_decode"))?,
        severity: Severity::parse(&req_str(row, "severity")?)
            .ok_or_else(|| ControlError::dependency("severity_decode"))?,
        owner: req_str(row, "owner")?,
        queue: req_str(row, "queue")?,
        enabled: opt_bool(row, "enabled")?.unwrap_or(true),
        required: opt_bool(row, "required")?.unwrap_or(true),
        description: opt_str(row, "description")?.unwrap_or_default(),
        version: opt_i32(row, "version")?.unwrap_or(1),
        created_at: opt_ts(row, "created_at")?.unwrap_or_else(Utc::now),
    })
}

/// All definitions for the entity, ordered by key.
pub async fn list_definitions_tx(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
) -> Result<Vec<DefinitionRow>, ControlError> {
    let rows = tx
        .query_all(stmt(
            &format!(
                "SELECT {DEF_COLS} FROM control_definitions \
                 WHERE entity_id = $1::uuid ORDER BY control_key"
            ),
            vec![entity_id.to_string().into()],
        ))
        .await?;
    rows.iter().map(decode_definition).collect()
}

/// One definition by key (entity-scoped).
pub async fn get_definition(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    control_key: &str,
) -> Result<Option<DefinitionRow>, ControlError> {
    let row = tx
        .query_one(stmt(
            &format!(
                "SELECT {DEF_COLS} FROM control_definitions \
                 WHERE entity_id = $1::uuid AND control_key = $2"
            ),
            vec![entity_id.to_string().into(), control_key.into()],
        ))
        .await?;
    row.as_ref().map(decode_definition).transpose()
}

const POLICY_COLS: &str = "policy_id::text AS policy_id, control_id::text AS control_id, \
     revision, effective_from, effective_to, params::text AS params";

fn decode_policy(row: &sea_orm::QueryResult) -> Result<PolicyRow, ControlError> {
    let from: Option<NaiveDate> = row
        .try_get::<Option<NaiveDate>>("", "effective_from")
        .map_err(ControlError::storage)?;
    Ok(PolicyRow {
        policy_id: req_uuid(opt_str(row, "policy_id")?, "policy_id")?,
        control_id: req_uuid(opt_str(row, "control_id")?, "control_id")?,
        revision: opt_i32(row, "revision")?.unwrap_or(1),
        effective_from: from.ok_or_else(|| ControlError::dependency("effective_from_missing"))?,
        effective_to: row
            .try_get::<Option<NaiveDate>>("", "effective_to")
            .map_err(ControlError::storage)?,
        params: opt_json(opt_str(row, "params")?).unwrap_or(json!({})),
    })
}

/// The policy applicable at `on` (evaluated_at::date): latest
/// effective_from <= on AND (effective_to IS NULL OR effective_to > on).
pub async fn policy_at(
    tx: &DatabaseTransaction,
    control_id: Uuid,
    on: NaiveDate,
) -> Result<Option<PolicyRow>, ControlError> {
    let row = tx
        .query_one(stmt(
            &format!(
                "SELECT {POLICY_COLS} FROM control_threshold_policies \
                 WHERE control_id = $1::uuid AND effective_from <= $2::date \
                   AND (effective_to IS NULL OR effective_to > $2::date) \
                 ORDER BY effective_from DESC, revision DESC LIMIT 1"
            ),
            vec![control_id.to_string().into(), on.to_string().into()],
        ))
        .await?;
    row.as_ref().map(decode_policy).transpose()
}

/// The newest policy revision on the control (registry view).
pub async fn latest_policy(
    tx: &DatabaseTransaction,
    control_id: Uuid,
) -> Result<Option<PolicyRow>, ControlError> {
    let row = tx
        .query_one(stmt(
            &format!(
                "SELECT {POLICY_COLS} FROM control_threshold_policies \
                 WHERE control_id = $1::uuid ORDER BY revision DESC LIMIT 1"
            ),
            vec![control_id.to_string().into()],
        ))
        .await?;
    row.as_ref().map(decode_policy).transpose()
}

// ---------------------------------------------------------------------------
// Writes (invoked inside the command UoW)
// ---------------------------------------------------------------------------

/// Validate a threshold params object against the source vocabulary.
/// Unknown keys or mistyped values are FORBIDDEN — policies explain
/// results, so malformed params must fail loudly at register time.
fn validate_params(source: ControlSource, params: &Value) -> Result<(), ControlError> {
    let obj = params
        .as_object()
        .ok_or_else(|| ControlError::forbidden("params_not_object"))?;
    let int_keys = [
        "max_silence_secs",
        "min_age_secs",
        "grace_secs",
        "grace_days",
        "min_group_size",
        "max_divergence",
        "subject_sample",
        "source_max_age_secs",
    ];
    let str_keys = ["min_amount"];
    for (k, v) in obj {
        if int_keys.contains(&k.as_str()) {
            if !v.is_i64() && !v.is_u64() {
                return Err(ControlError::forbidden(format!("param_type:{k}")));
            }
        } else if str_keys.contains(&k.as_str()) {
            if !v.is_string() {
                return Err(ControlError::forbidden(format!("param_type:{k}")));
            }
        } else {
            return Err(ControlError::forbidden(format!("param_unknown:{k}")));
        }
    }
    let _ = source;
    Ok(())
}

/// Register or re-version one control definition + append a policy
/// revision. Called inside `controls.definitions.register`'s UoW.
///
/// Returns `(definition, policy, changed)` — `changed` false when the
/// upsert hit an identical spec (byte-identical params at the same
/// effective_from), making re-registration a replay-safe no-op.
pub async fn register(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &RegisterSpec,
) -> Result<(DefinitionRow, PolicyRow, bool), ControlError> {
    let entity_id = ctx.entity_id();
    let key = token(&spec.control_key, "control_key", 64)?;
    let name = token(&spec.name, "name", 128)?;
    let owner = token(&spec.owner, "owner", 128)?;
    let queue = token(spec.queue.as_deref().unwrap_or("controls"), "queue", 64)?;
    validate_params(spec.source_kind, &spec.policy.params)?;

    let existing = get_definition(tx, entity_id, &key).await?;
    let principal = ctx.principal().id().to_string();
    let def_fields_equal = |d: &DefinitionRow| {
        d.name == name
            && d.source_kind == spec.source_kind
            && d.severity == spec.severity
            && d.owner == owner
            && d.queue == queue
            && d.required == spec.required
            && d.enabled == spec.enabled
            && d.description == spec.description
    };

    let (def, def_changed) = match existing {
        Some(d) if def_fields_equal(&d) => (d, false),
        Some(d) => {
            let row = tx
                .query_one(stmt(
                    &format!(
                        "UPDATE control_definitions SET name = $3, source_kind = $4, \
                         severity = $5, owner = $6, queue = $7, enabled = $8, \
                         required = $9, description = $10, version = version + 1, \
                         updated_at = NOW(), row_version = row_version + 1 \
                         WHERE control_id = $1::uuid AND entity_id = $2::uuid \
                         RETURNING {DEF_COLS}"
                    ),
                    vec![
                        d.control_id.to_string().into(),
                        entity_id.to_string().into(),
                        name.into(),
                        spec.source_kind.as_str().into(),
                        spec.severity.as_str().into(),
                        owner.into(),
                        queue.into(),
                        spec.enabled.into(),
                        spec.required.into(),
                        spec.description.clone().into(),
                    ],
                ))
                .await?
                .ok_or_else(|| {
                    ControlError::version_conflict("control_definitions", d.control_id)
                })?;
            (decode_definition(&row)?, true)
        }
        None => {
            let id = digest::definition_identity(&entity_id, &key);
            let row = tx
                .query_one(stmt(
                    &format!(
                        "INSERT INTO control_definitions (control_id, entity_id, \
                         control_key, name, source_kind, severity, owner, queue, \
                         enabled, required, description, version, \
                         created_command_id, created_by) \
                         VALUES ($1::uuid,$2::uuid,$3,$4,$5,$6,$7,$8,$9,$10,$11,1,$12::uuid,$13) \
                         RETURNING {DEF_COLS}"
                    ),
                    vec![
                        id.to_string().into(),
                        entity_id.to_string().into(),
                        key.into(),
                        name.into(),
                        spec.source_kind.as_str().into(),
                        spec.severity.as_str().into(),
                        owner.into(),
                        queue.into(),
                        spec.enabled.into(),
                        spec.required.into(),
                        spec.description.clone().into(),
                        inv.command_id.to_string().into(),
                        principal.clone().into(),
                    ],
                ))
                .await?
                .ok_or_else(|| ControlError::dependency("definition_insert"))?;
            (decode_definition(&row)?, true)
        }
    };

    // Policy revision: same (control, effective_from) → byte-identical
    // params replay as a no-op; different params at the same instant are
    // an IDEMPOTENCY_CONFLICT (never a silent reorder).
    let policy = {
        let same_window = tx
            .query_one(stmt(
                &format!(
                    "SELECT {POLICY_COLS} FROM control_threshold_policies \
                     WHERE control_id = $1::uuid AND effective_from = $2::date"
                ),
                vec![
                    def.control_id.to_string().into(),
                    spec.policy.effective_from.to_string().into(),
                ],
            ))
            .await?;
        if let Some(row) = same_window {
            let existing_policy = decode_policy(&row)?;
            if existing_policy.params == spec.policy.params {
                return Ok((def, existing_policy, def_changed));
            }
            return Err(ControlError::idempotency_conflict(
                "control_threshold_policies",
                format!("{}@{}", def.control_id, spec.policy.effective_from),
            ));
        }

        // New revision: close the currently open-ended window.
        tx.execute(stmt(
            "UPDATE control_threshold_policies SET effective_to = $2::date \
             WHERE control_id = $1::uuid AND effective_to IS NULL \
               AND effective_from < $2::date",
            vec![
                def.control_id.to_string().into(),
                spec.policy.effective_from.to_string().into(),
            ],
        ))
        .await?;

        let next_rev = tx
            .query_one(stmt(
                "SELECT COALESCE(MAX(revision), 0) + 1 AS rev \
                 FROM control_threshold_policies WHERE control_id = $1::uuid",
                vec![def.control_id.to_string().into()],
            ))
            .await?
            .and_then(|r| r.try_get::<Option<i32>>("", "rev").ok().flatten())
            .unwrap_or(1);
        let policy_id = digest::policy_identity(&def.control_id, next_rev);
        let row = tx
            .query_one(stmt(
                &format!(
                    "INSERT INTO control_threshold_policies (policy_id, control_id, \
                     entity_id, revision, effective_from, params, \
                     created_command_id, created_by) \
                     VALUES ($1::uuid,$2::uuid,$3::uuid,$4,$5::date,$6::jsonb,$7::uuid,$8) \
                     RETURNING {POLICY_COLS}"
                ),
                vec![
                    policy_id.to_string().into(),
                    def.control_id.to_string().into(),
                    entity_id.to_string().into(),
                    next_rev.into(),
                    spec.policy.effective_from.to_string().into(),
                    json_bound(&spec.policy.params, "params")?.into(),
                    inv.command_id.to_string().into(),
                    principal.into(),
                ],
            ))
            .await?
            .ok_or_else(|| ControlError::dependency("policy_insert"))?;
        decode_policy(&row)?
    };

    // A new policy revision is itself a spec change — bump the definition
    // version so every verdict can name the exact (def.version, policy
    // .revision) pair that produced it.
    if !def_changed {
        let row = tx
            .query_one(stmt(
                &format!(
                    "UPDATE control_definitions SET version = version + 1, \
                     updated_at = NOW(), row_version = row_version + 1 \
                     WHERE control_id = $1::uuid RETURNING {DEF_COLS}"
                ),
                vec![def.control_id.to_string().into()],
            ))
            .await?
            .ok_or_else(|| ControlError::version_conflict("control_definitions", def.control_id))?;
        return Ok((decode_definition(&row)?, policy, true));
    }
    Ok((def, policy, true))
}

/// Seed the §15.1 built-in set — each builtin upserts at policy
/// `effective_from` 2026-01-01; re-seeding is a no-op (identical spec).
pub async fn seed_defaults(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
) -> Result<Vec<(DefinitionRow, PolicyRow)>, ControlError> {
    let mut out = Vec::new();
    for b in BUILTIN {
        let spec = RegisterSpec {
            control_key: b.control_key.to_string(),
            name: b.name.to_string(),
            source_kind: b.source_kind,
            severity: b.severity,
            owner: b.owner.to_string(),
            queue: Some(b.queue.to_string()),
            required: b.required,
            enabled: true,
            description: b.description.to_string(),
            policy: PolicyInput {
                effective_from: NaiveDate::from_ymd_opt(2026, 1, 1).expect("valid date"),
                params: serde_json::from_str(b.params).expect("builtin params are valid json"),
            },
        };
        let (def, policy, _changed) = register(tx, ctx, inv, &spec).await?;
        out.push((def, policy));
    }
    Ok(out)
}
