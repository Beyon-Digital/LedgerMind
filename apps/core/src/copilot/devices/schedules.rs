//! Device schedules (ADR-0016 §7): an instruction, a time and a device.
//!
//! A row exists only because a person approved it; nothing the model calls can
//! create, resume or change one. The local runtime claims due rows and starts
//! each as an ordinary run bound to the device.

use chrono::{DateTime, Datelike, Duration, NaiveTime, Utc};
use sea_orm::QueryResult;
use serde::Serialize;
use serde_json::{json, Value};
use uuid::Uuid;

use super::{col, owner, query, uuid_col, DeviceError};
use crate::auth::TenantContext;
use crate::copilot::conversations::runner::{DeviceBinding, RunnerEngine, StartRunRequest};
use crate::copilot::conversations::store as conversations;
use crate::db::DbRegistry;

const MAX_NAME_CHARS: usize = 80;
const MAX_INSTRUCTION_CHARS: usize = 4_000;
const MAX_ACTIVE_PER_DEVICE: usize = 20;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Draft {
    pub name: String,
    pub instruction: String,
    pub hour_utc: u32,
    pub minute_utc: u32,
    /// ISO weekdays, 1 is Monday; sorted, unique, not empty.
    pub weekdays: Vec<u32>,
}

impl Draft {
    pub fn from_args(args: &Value) -> Result<Draft, String> {
        let text = |key: &str, max: usize| -> Result<String, String> {
            match args.get(key).and_then(Value::as_str).map(str::trim) {
                Some(s) if !s.is_empty() && s.chars().count() <= max && !s.contains('\0') => {
                    Ok(s.to_string())
                }
                _ => Err(format!("{key} is missing, empty or too long")),
            }
        };
        let number = |key: &str, max: u64| -> Result<u32, String> {
            match args.get(key).and_then(Value::as_u64) {
                Some(n) if n <= max => Ok(n as u32),
                _ => Err(format!("{key} must be a whole number up to {max}")),
            }
        };
        let mut weekdays: Vec<u32> = args
            .get("weekdays")
            .and_then(Value::as_array)
            .ok_or("weekdays must be a list")?
            .iter()
            .map(|d| match d.as_u64() {
                Some(d @ 1..=7) => Ok(d as u32),
                _ => Err("weekdays are 1 (Monday) to 7".to_string()),
            })
            .collect::<Result<_, _>>()?;
        weekdays.sort_unstable();
        weekdays.dedup();
        if weekdays.is_empty() {
            return Err("pick at least one weekday".into());
        }
        Ok(Draft {
            name: text("name", MAX_NAME_CHARS)?,
            instruction: text("instruction", MAX_INSTRUCTION_CHARS)?,
            hour_utc: number("hour_utc", 23)?,
            minute_utc: number("minute_utc", 59)?,
            weekdays,
        })
    }
}

/// The first moment strictly after `after` that is `hour:minute` UTC on one of
/// `weekdays`. `None` only for an empty or invalid set.
pub fn next_due_after(
    after: DateTime<Utc>,
    hour: u32,
    minute: u32,
    weekdays: &[u32],
) -> Option<DateTime<Utc>> {
    let at = NaiveTime::from_hms_opt(hour, minute, 0)?;
    (0..=7).find_map(|offset| {
        let day = after.date_naive() + Duration::days(offset);
        let moment = day.and_time(at).and_utc();
        (moment > after && weekdays.contains(&day.weekday().number_from_monday())).then_some(moment)
    })
}

#[derive(Debug, Clone, Serialize)]
pub struct Schedule {
    pub id: Uuid,
    pub owner_user_id: Uuid,
    pub device_id: Uuid,
    pub name: String,
    pub instruction: String,
    pub hour_utc: i16,
    pub minute_utc: i16,
    pub weekdays: Vec<u32>,
    pub state: String,
    pub next_due_at: DateTime<Utc>,
    pub last_run_id: Option<Uuid>,
}

const COLS: &str = "id::text AS id, owner_user_id::text AS owner_user_id, \
     device_id::text AS device_id, name, instruction, hour_utc, minute_utc, weekdays, state, \
     next_due_at, last_run_id::text AS last_run_id";

fn from_row(row: &QueryResult) -> Result<Schedule, DeviceError> {
    let weekdays = col::<Value>(row, "weekdays")?
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(Value::as_u64)
                .map(|d| d as u32)
                .collect()
        })
        .unwrap_or_default();
    Ok(Schedule {
        id: uuid_col(row, "id")?,
        owner_user_id: uuid_col(row, "owner_user_id")?,
        device_id: uuid_col(row, "device_id")?,
        name: col(row, "name")?,
        instruction: col(row, "instruction")?,
        hour_utc: col(row, "hour_utc")?,
        minute_utc: col(row, "minute_utc")?,
        weekdays,
        state: col(row, "state")?,
        next_due_at: col(row, "next_due_at")?,
        last_run_id: col::<Option<String>>(row, "last_run_id")?
            .and_then(|s| Uuid::parse_str(&s).ok()),
    })
}

/// Create an active schedule. Call only from a person's approval.
pub async fn activate(
    registry: &DbRegistry,
    ctx: &TenantContext,
    device_id: Uuid,
    draft: &Draft,
) -> Result<Schedule, DeviceError> {
    let active = list(registry, ctx, device_id)
        .await?
        .iter()
        .filter(|s| s.state == "ACTIVE")
        .count();
    if active >= MAX_ACTIVE_PER_DEVICE {
        return Err(DeviceError::Conflict(
            "this computer already has the most schedules it can run".into(),
        ));
    }
    let next = next_due_after(
        Utc::now(),
        draft.hour_utc,
        draft.minute_utc,
        &draft.weekdays,
    )
    .ok_or_else(|| DeviceError::Invalid("the schedule never runs".into()))?;
    let me = owner(ctx)?;
    query(
        registry,
        ctx,
        format!(
            "INSERT INTO ai_device_schedules \
             (id, owner_user_id, device_id, name, instruction, hour_utc, minute_utc, weekdays, \
              next_due_at, activated_by_user_id) \
             VALUES ($1::uuid, $2::uuid, $3::uuid, $4, $5, $6::smallint, $7::smallint, \
                     $8::jsonb, $9::timestamptz, $2::uuid) RETURNING {COLS}"
        ),
        vec![
            Uuid::new_v4().to_string().into(),
            me.to_string().into(),
            device_id.to_string().into(),
            draft.name.clone().into(),
            draft.instruction.clone().into(),
            (draft.hour_utc as i32).into(),
            (draft.minute_utc as i32).into(),
            json!(draft.weekdays).to_string().into(),
            next.to_rfc3339().into(),
        ],
    )
    .await?
    .first()
    .map(from_row)
    .transpose()?
    .ok_or_else(|| DeviceError::Store("schedule insert returned no row".into()))
}

pub async fn list(
    registry: &DbRegistry,
    ctx: &TenantContext,
    device_id: Uuid,
) -> Result<Vec<Schedule>, DeviceError> {
    query(
        registry,
        ctx,
        format!(
            "SELECT {COLS} FROM ai_device_schedules WHERE owner_user_id = $1::uuid \
             AND device_id = $2::uuid ORDER BY created_at, id"
        ),
        vec![owner(ctx)?.to_string().into(), device_id.to_string().into()],
    )
    .await?
    .iter()
    .map(from_row)
    .collect()
}

/// Pause or resume. Resuming counts from now, so nothing missed runs late.
pub async fn set_active(
    registry: &DbRegistry,
    ctx: &TenantContext,
    device_id: Uuid,
    id: Uuid,
    active: bool,
) -> Result<Schedule, DeviceError> {
    let current = list(registry, ctx, device_id)
        .await?
        .into_iter()
        .find(|s| s.id == id)
        .ok_or(DeviceError::NotFound)?;
    let next = next_due_after(
        Utc::now(),
        current.hour_utc as u32,
        current.minute_utc as u32,
        &current.weekdays,
    )
    .ok_or_else(|| DeviceError::Invalid("the schedule never runs".into()))?;
    query(
        registry,
        ctx,
        format!(
            "UPDATE ai_device_schedules SET state = $3, next_due_at = $4::timestamptz, \
             updated_at = NOW() WHERE id = $1::uuid AND owner_user_id = $2::uuid RETURNING {COLS}"
        ),
        vec![
            id.to_string().into(),
            owner(ctx)?.to_string().into(),
            if active { "ACTIVE" } else { "PAUSED" }.into(),
            next.to_rfc3339().into(),
        ],
    )
    .await?
    .first()
    .map(from_row)
    .transpose()?
    .ok_or(DeviceError::NotFound)
}

pub async fn delete(
    registry: &DbRegistry,
    ctx: &TenantContext,
    device_id: Uuid,
    id: Uuid,
) -> Result<(), DeviceError> {
    let rows = query(
        registry,
        ctx,
        "DELETE FROM ai_device_schedules WHERE id = $1::uuid AND owner_user_id = $2::uuid \
         AND device_id = $3::uuid RETURNING id::text AS id"
            .to_string(),
        vec![
            id.to_string().into(),
            owner(ctx)?.to_string().into(),
            device_id.to_string().into(),
        ],
    )
    .await?;
    if rows.is_empty() {
        return Err(DeviceError::NotFound);
    }
    Ok(())
}

/// Claim every due schedule of this workspace, whoever owns it: each claim
/// moves `next_due_at` past `now` in the same statement, so a schedule starts
/// at most once per slot however many callers race.
pub async fn claim_due(
    registry: &DbRegistry,
    ctx: &TenantContext,
    now: DateTime<Utc>,
) -> Result<Vec<Schedule>, DeviceError> {
    let due = query(
        registry,
        ctx,
        format!(
            "SELECT {COLS} FROM ai_device_schedules s WHERE state = 'ACTIVE' \
             AND next_due_at <= $1::timestamptz AND EXISTS \
             (SELECT 1 FROM ai_devices d WHERE d.id = s.device_id AND d.revoked_at IS NULL) \
             ORDER BY next_due_at LIMIT 20"
        ),
        vec![now.to_rfc3339().into()],
    )
    .await?
    .iter()
    .map(from_row)
    .collect::<Result<Vec<_>, _>>()?;
    let mut claimed = Vec::new();
    for schedule in due {
        let Some(next) = next_due_after(
            now,
            schedule.hour_utc as u32,
            schedule.minute_utc as u32,
            &schedule.weekdays,
        ) else {
            continue;
        };
        let won = query(
            registry,
            ctx,
            "UPDATE ai_device_schedules SET next_due_at = $2::timestamptz, updated_at = NOW() \
             WHERE id = $1::uuid AND state = 'ACTIVE' AND next_due_at <= $3::timestamptz \
             RETURNING id::text AS id"
                .to_string(),
            vec![
                schedule.id.to_string().into(),
                next.to_rfc3339().into(),
                now.to_rfc3339().into(),
            ],
        )
        .await?;
        if !won.is_empty() {
            claimed.push(schedule);
        }
    }
    Ok(claimed)
}

pub async fn record_run(
    registry: &DbRegistry,
    ctx: &TenantContext,
    id: Uuid,
    run_id: Uuid,
) -> Result<(), DeviceError> {
    query(
        registry,
        ctx,
        "UPDATE ai_device_schedules SET last_run_id = $2::uuid WHERE id = $1::uuid".to_string(),
        vec![id.to_string().into(), run_id.to_string().into()],
    )
    .await?;
    Ok(())
}

/// Start every due schedule of `ctx`'s person as an ordinary Agent-mode run
/// bound to its device, so each action in it still asks. A start that fails is
/// logged and waits for its next slot; it is never retried in a loop.
pub async fn dispatch_due(
    engine: &RunnerEngine,
    registry: &DbRegistry,
    ctx: &TenantContext,
    now: DateTime<Utc>,
) -> Result<usize, DeviceError> {
    let me = owner(ctx)?;
    let mut started = 0;
    for schedule in claim_due(registry, ctx, now).await? {
        // The local runtime has one person; another's schedule is left alone.
        if schedule.owner_user_id != me {
            continue;
        }
        let title = format!("Scheduled: {}", schedule.name);
        let conversation =
            match conversations::create_conversation(registry, ctx, Some(&title)).await {
                Ok(c) => c,
                Err(error) => {
                    tracing::warn!(schedule = %schedule.id, %error, "schedule has no conversation");
                    continue;
                }
            };
        let request = StartRunRequest {
            message: schedule.instruction.clone(),
            mode: Some("act".into()),
            model_id: None,
            context_refs: None,
            attachment_ids: None,
            idempotency_key: Some(format!(
                "schedule:{}:{}",
                schedule.id,
                schedule.next_due_at.timestamp()
            )),
            step_budget: None,
            tool_call_budget: None,
            token_budget: None,
            profile: None,
        };
        let binding = DeviceBinding {
            device_id: schedule.device_id,
            schedule_id: Some(schedule.id),
        };
        match engine
            .start_device_run(ctx, conversation.id, request, binding)
            .await
        {
            Ok(run) => {
                record_run(registry, ctx, schedule.id, run.id).await?;
                started += 1;
            }
            Err(error) => {
                tracing::warn!(schedule = %schedule.id, ?error, "scheduled run did not start");
            }
        }
    }
    Ok(started)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{TimeZone, Timelike};
    use proptest::prelude::*;

    #[test]
    fn a_draft_needs_every_part() {
        let good = json!({"name": "n", "instruction": "i", "hour_utc": 9, "minute_utc": 0,
                          "weekdays": [5, 1, 1]});
        assert_eq!(Draft::from_args(&good).unwrap().weekdays, vec![1, 5]);
        for (key, value) in [
            ("name", json!(" ")),
            ("instruction", json!(null)),
            ("hour_utc", json!(24)),
            ("minute_utc", json!(-1)),
            ("weekdays", json!([])),
            ("weekdays", json!([8])),
        ] {
            let mut bad = good.clone();
            bad[key] = value;
            assert!(Draft::from_args(&bad).is_err(), "{key}");
        }
    }

    // Property 3 (desktop-agent): the next slot is strictly later, at the asked
    // time, on an asked weekday, and no earlier matching slot exists.
    // Validates: Requirements 8.2.
    proptest! {
        #![proptest_config(ProptestConfig::with_cases(200))]

        #[test]
        fn the_next_slot_is_the_first_matching_one(
            seconds in 1_700_000_000i64..1_900_000_000,
            hour in 0u32..24,
            minute in 0u32..60,
            days in prop::collection::btree_set(1u32..=7, 1..=7),
        ) {
            let after = Utc.timestamp_opt(seconds, 0).unwrap();
            let days: Vec<u32> = days.into_iter().collect();
            let next = next_due_after(after, hour, minute, &days).unwrap();
            prop_assert!(next > after);
            prop_assert!(next - after <= Duration::days(7));
            prop_assert_eq!((next.hour(), next.minute()), (hour, minute));
            prop_assert!(days.contains(&next.weekday().number_from_monday()));
            let earlier = next - Duration::days(1);
            if earlier > after {
                prop_assert!(!days.contains(&earlier.weekday().number_from_monday()));
            }
        }
    }
}
