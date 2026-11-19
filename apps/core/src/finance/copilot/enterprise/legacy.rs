//! Legacy automation import — `ai_automation_definitions` →
//! `agent_automations` (§16.4: "Import old definitions as
//! disabled/needs-review unless their semantics are fully mapped").
//!
//! The mapper is deliberately small and mechanical: a legacy row is
//! `MAPPED` only when every semantic feature lands on the typed
//! vocabulary exactly:
//!
//!   * `trigger` — `{"kind":"once","at":<rfc3339>}` → ONCE;
//!     `{"kind":"interval","every_secs":<int>}` → INTERVAL; absent/`{}`
//!     imports as `NONE`. Everything else — cron strings, event
//!     triggers, unknown kinds — is `UNMAPPED` (`trigger_unmapped:*`).
//!   * `steps` — must be `[]`/absent (the old ordered-step runner has no
//!     typed equivalent; any step is `steps_unmapped`).
//!   * `action` — `{}`/absent/`{"name":"noop"}` → `NONE` (trivially
//!     inert). `{"name":"tool.invoke","payload":{"tool_id",..}}` maps to
//!     TOOL_READ/TOOL_PREVIEW by the named tool's contract effect — and
//!     only when the tool resolves and passes the bound profile's gate.
//!     Anything else (the command-gate names, arbitrary payloads) is
//!     `UNMAPPED` (`action_unmapped:*`).
//!
//! A row is MAPPED only when it has zero unmapped reasons — the reasons
//! accumulate into `import_report` for review. UNMAPPED rows land
//! DISABLED and `activate` refuses them permanently
//! (`automation_unmapped`).

use sea_orm::{ConnectionTrait, DatabaseTransaction};
use serde_json::json;
use uuid::Uuid;

use crate::finance::authorization::ResolvedExecutionContext;

use super::error::EnterpriseError;
use super::profiles;
use super::rowutil::{opt_str, req_str, req_uuid, stmt};
use super::schedules;
use super::types::*;

/// One legacy row read out of `ai_automation_definitions`.
struct LegacyDefinition {
    id: Uuid,
    owner_user_id: Uuid,
    name: String,
    trigger: serde_json::Value,
    steps: serde_json::Value,
    action: serde_json::Value,
    required_scope: Option<String>,
}

/// What the mapper resolved — the material `import` persists.
#[allow(dead_code)]
struct Mapped {
    schedule_kind: ScheduleKind,
    schedule: serde_json::Value,
    action_kind: ActionKind,
    action: serde_json::Value,
    /// Accumulated unmapped reasons — empty means fully mapped.
    unmapped: Vec<String>,
}

/// Parse the legacy `trigger` jsonb onto the typed vocabulary.
fn map_trigger(
    trigger: &serde_json::Value,
    unmapped: &mut Vec<String>,
) -> (ScheduleKind, serde_json::Value) {
    match trigger.get("kind").and_then(|k| k.as_str()) {
        Some("once") => match trigger.get("at").and_then(|a| a.as_str()) {
            Some(at) if chrono::DateTime::parse_from_rfc3339(at).is_ok() => {
                (ScheduleKind::Once, json!({ "at": at }))
            }
            _ => {
                unmapped.push("trigger_unmapped:once_missing_at".to_string());
                (ScheduleKind::None, json!({}))
            }
        },
        Some("interval") => match trigger.get("every_secs").and_then(|v| v.as_i64()) {
            Some(secs) if (MIN_INTERVAL_SECS..=MAX_INTERVAL_SECS).contains(&secs) => {
                (ScheduleKind::Interval, json!({ "every_secs": secs }))
            }
            _ => {
                unmapped.push("trigger_unmapped:interval_bounds".to_string());
                (ScheduleKind::None, json!({}))
            }
        },
        Some(other) => {
            // Cron strings, event triggers, unknown kinds.
            unmapped.push(format!("trigger_unmapped:{other}"));
            (ScheduleKind::None, json!({}))
        }
        None if trigger.is_null() || trigger.as_object().map(|o| o.is_empty()).unwrap_or(false) => {
            // Trigger-free definitions are trivially inert — mappable as
            // a NONE schedule (the row still lands NEEDS_REVIEW and can
            // never activate without a typed action).
            (ScheduleKind::None, json!({}))
        }
        None => {
            unmapped.push("trigger_unmapped:shape".to_string());
            (ScheduleKind::None, json!({}))
        }
    }
}

/// Parse the legacy `steps` jsonb — any step is unmappable (the old
/// ordered-step runner has no typed equivalent).
fn map_steps(steps: &serde_json::Value, unmapped: &mut Vec<String>) {
    let empty = steps.is_null() || steps.as_array().map(|a| a.is_empty()).unwrap_or(false);
    if !empty {
        unmapped.push("steps_unmapped".to_string());
    }
}

/// Parse the legacy `action` jsonb onto the typed vocabulary, gated
/// against the bound profile — a legacy action can only ever narrow.
fn map_action(
    action: &serde_json::Value,
    profile: &profiles::AgentProfile,
    schedule_kind: ScheduleKind,
    unmapped: &mut Vec<String>,
) -> (ActionKind, serde_json::Value) {
    let obj = action.as_object();
    let name = obj.and_then(|o| o.get("name")).and_then(|n| n.as_str());
    match name {
        // Trivially inert — no ledger submission existed.
        None | Some("noop") | Some("") => (ActionKind::None, json!({})),
        Some("tool.invoke") | Some("tool.read") | Some("tool.preview") => {
            let payload = obj
                .and_then(|o| o.get("payload"))
                .cloned()
                .unwrap_or_else(|| json!({}));
            let Some(tool_id) = payload.get("tool_id").and_then(|t| t.as_str()) else {
                unmapped.push("action_unmapped:no_tool_id".to_string());
                return (ActionKind::None, json!({}));
            };
            let Some(contract) = profiles::contract_for(tool_id) else {
                unmapped.push(format!("action_unmapped:tool_unknown:{tool_id}"));
                return (ActionKind::None, json!({}));
            };
            let kind = match contract.effect {
                super::super::sme::types::EffectClass::Read => ActionKind::ToolRead,
                super::super::sme::types::EffectClass::Preview => ActionKind::ToolPreview,
            };
            // Legacy declared modes (payload.mode) can narrow but never
            // widen — a "read" declaration on a preview contract is a
            // kind mismatch, never a silent read.
            let mapped_action = json!({
                "tool_id": tool_id,
                "args": payload.get("args").cloned().unwrap_or_else(|| json!({})),
            });
            match super::schedules::validate_action(profile, schedule_kind, kind, &mapped_action) {
                Ok(()) => (kind, mapped_action),
                Err(e) => {
                    unmapped.push(format!("action_unmapped:profile_denied:{}", e.reason()));
                    (ActionKind::None, json!({}))
                }
            }
        }
        Some(other) => {
            unmapped.push(format!("action_unmapped:{other}"));
            (ActionKind::None, json!({}))
        }
    }
}

/// `agent.automation.import` (tx half) — read one legacy definition,
/// map it, and persist the typed row. `MAPPED` rows land NEEDS_REVIEW;
/// UNMAPPED rows land DISABLED with the reason codes in `import_report`.
/// Re-imports dedupe on `legacy_definition_id`.
pub async fn import(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    definition_id: &Uuid,
    profile_id: &str,
    worker_principal_id: &Uuid,
    book_id: Option<Uuid>,
) -> Result<ImportOutcome, EnterpriseError> {
    // Existing import answers — re-import is idempotent.
    let existing = tx
        .query_one(stmt(
            "SELECT automation_id::text AS automation_id FROM agent_automations \
             WHERE legacy_definition_id = $1::uuid AND entity_id = $2::uuid",
            vec![
                definition_id.to_string().into(),
                ctx.entity_id().to_string().into(),
            ],
        ))
        .await
        .map_err(EnterpriseError::storage)?;
    if let Some(row) = existing {
        let id = req_uuid(opt_str(&row, "automation_id")?, "automation_id")?;
        let stored = schedules::get(tx, &ctx.entity_id(), &id)
            .await?
            .ok_or_else(|| EnterpriseError::dependency("automation_vanished"))?;
        return Ok(ImportOutcome::Duplicate(stored));
    }

    // The legacy row — read-only against the frozen table.
    let src = tx
        .query_one(stmt(
            "SELECT id::text AS id, owner_user_id::text AS owner_user_id, name, \
             trigger::text AS trigger, steps::text AS steps, action::text AS action, \
             required_scope FROM ai_automation_definitions WHERE id = $1::uuid",
            vec![definition_id.to_string().into()],
        ))
        .await
        .map_err(EnterpriseError::storage)?
        .ok_or_else(|| EnterpriseError::not_found("ai_automation_definitions", definition_id))?;
    let legacy = LegacyDefinition {
        id: req_uuid(opt_str(&src, "id")?, "id")?,
        owner_user_id: req_uuid(opt_str(&src, "owner_user_id")?, "owner_user_id")?,
        name: req_str(&src, "name")?,
        trigger: serde_json::from_str(opt_str(&src, "trigger")?.as_deref().unwrap_or("null"))
            .unwrap_or(serde_json::Value::Null),
        steps: serde_json::from_str(opt_str(&src, "steps")?.as_deref().unwrap_or("null"))
            .unwrap_or(serde_json::Value::Null),
        action: serde_json::from_str(opt_str(&src, "action")?.as_deref().unwrap_or("null"))
            .unwrap_or(serde_json::Value::Null),
        required_scope: opt_str(&src, "required_scope")?,
    };

    let profile = profiles::profile(profile_id).ok_or_else(|| {
        EnterpriseError::feature_unavailable(format!("unknown_profile:{profile_id}"))
    })?;

    let mut unmapped: Vec<String> = Vec::new();
    let (schedule_kind, schedule) = map_trigger(&legacy.trigger, &mut unmapped);
    map_steps(&legacy.steps, &mut unmapped);
    let (action_kind, action) = map_action(&legacy.action, profile, schedule_kind, &mut unmapped);

    let mapped = unmapped.is_empty();
    let state = if mapped {
        AutomationState::NeedsReview
    } else {
        AutomationState::Disabled
    };
    let mapping_status = if mapped {
        MappingStatus::Mapped
    } else {
        MappingStatus::Unmapped
    };
    let report = json!({
        "unmapped": unmapped,
        "legacy_name": legacy.name,
        "legacy_owner_user_id": legacy.owner_user_id.to_string(),
        "legacy_required_scope": legacy.required_scope,
    });
    // An inert action can never activate even when the rest mapped.
    let next_due = if mapped && action_kind != ActionKind::None {
        schedules::validate_schedule(schedule_kind, &schedule).unwrap_or(None)
    } else {
        None
    };

    let automation_id = Uuid::new_v4();
    let (kind, id) = (ctx.principal().kind_str(), ctx.principal().id());
    tx.execute(stmt(
        "INSERT INTO agent_automations \
         (automation_id, tenant_id, entity_id, book_id, name, profile_id, \
          worker_principal_id, schedule_kind, schedule, action_kind, action, \
          approval_mode, max_runs, state, mapping_status, source, \
          legacy_definition_id, import_report, next_due_at, \
          created_by_kind, created_by_id) \
         VALUES ($1::uuid, $2::uuid, $3::uuid, $4::uuid, $5, $6, $7::uuid, \
          $8, $9::jsonb, $10, $11::jsonb, 'REQUIRED', $12, $13, $14, \
          'LEGACY_IMPORT', $15::uuid, $16::jsonb, $17::timestamptz, $18, $19)",
        vec![
            automation_id.to_string().into(),
            ctx.tenant_id().to_string().into(),
            ctx.entity_id().to_string().into(),
            book_id.map(|u| u.to_string()).into(),
            format!("legacy:{}", legacy.name).into(),
            profile_id.to_string().into(),
            worker_principal_id.to_string().into(),
            schedule_kind.as_str().into(),
            schedule.to_string().into(),
            action_kind.as_str().into(),
            action.to_string().into(),
            MAX_RUNS_CAP.into(),
            state.as_str().into(),
            mapping_status.as_str().into(),
            legacy.id.to_string().into(),
            report.to_string().into(),
            next_due.map(|t| t.to_rfc3339()).into(),
            kind.into(),
            id.to_string().into(),
        ],
    ))
    .await
    .map_err(EnterpriseError::storage)?;

    let row = schedules::get(tx, &ctx.entity_id(), &automation_id)
        .await?
        .ok_or_else(|| EnterpriseError::dependency("automation_vanished"))?;
    Ok(ImportOutcome::Imported(row))
}
