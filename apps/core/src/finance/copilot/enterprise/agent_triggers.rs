//! Triggers as `agent_automations` rows (Phase 2c-3, requirements 4.1 to 4.3).
//!
//! A trigger is an automation whose action is `AGENT_RUN`: when its event
//! happens (a document parsed, a bank import committed) or its hour arrives
//! (the daily sweep), the platform queues one `agent.run` job. This module
//! holds what is specific to that kind and keeps it small and pure where it
//! can be:
//!
//!   * the action payload and its validation ([`parse_action`]);
//!   * who a trigger acts as and who may turn it on
//!     ([`activation_run_as`], [`register_gate`]): only a person, holding
//!     `policy:manage` (and `bill:draft` for the document trigger), and the
//!     person is always the caller, never a payload field;
//!   * the two budgets, the lifetime `max_runs` and the per-day `daily_cap`,
//!     as a pure model ([`Budget`]) and the one function that spends them
//!     ([`admit_event`]), which holds the automation row lock so concurrent
//!     events cannot spend the same budget twice.
//!
//! Nothing here executes a run or writes the ledger. A queued `agent.run` job
//! is consumed by the worker lane, and every write that run proposes waits for
//! a person.

use chrono::{DateTime, Duration, NaiveDate, NaiveTime, TimeZone, Utc};
use sea_orm::{ConnectionTrait, DatabaseTransaction};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::finance::authorization::{capability, Principal};
use crate::finance::commands::audit::{append_audit, NewAudit};
use crate::finance::commands::types::{AuditPhase, OutcomeKind};
use crate::finance::jobs::queue::{self, NewJob};

use super::error::EnterpriseError;
use super::profiles::{PROFILE_AP_SPECIALIST, PROFILE_CONTROLLER_REVIEWER, PROFILE_TAX_PREPARER};
use super::rowutil::{opt_str, stmt};
use super::schedules::{decode_automation, AUTOMATION_COLS};
use super::types::*;

/// The document kinds a document trigger may be limited to.
pub const DOCUMENT_TYPES: [&str; 2] = ["SUPPLIER_BILL", "RECEIPT"];

/// An `agent.run` job from this module is retried at most this many times by
/// the lease queue, the same bound the continuation jobs use.
pub const RUN_MAX_ATTEMPTS: i32 = 3;

/// The most returns one daily pass may submit for preparation.
pub const MAX_RETURNS_PER_PASS: i64 = 10;
/// How many days before its due date a return is brought up, unless the trigger
/// names others.
pub const DEFAULT_REMINDER_DAYS: [i64; 3] = [7, 3, 1];
const MAX_REMINDER_DAY: i64 = 15;
const MAX_REMINDERS: usize = 4;

/// The channel recorded on the audit row of a refused admission.
const AUDIT_CHANNEL: &str = "TRIGGER";
/// The operation recorded on that audit row.
const AUDIT_OPERATION: &str = "agent.run.admit";

// ---------------------------------------------------------------------------
// The action payload
// ---------------------------------------------------------------------------

/// A validated `AGENT_RUN` action payload:
/// `{trigger, daily_cap, document_types?}`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TriggerAction {
    pub trigger: Trigger,
    /// The most runs one UTC day may queue, 1 to 200.
    pub daily_cap: i32,
    /// Documents only: limit the trigger to these kinds. `None` accepts both.
    /// There is deliberately no flag that asks for extraction assistance: the
    /// uploader's own choice is the only one.
    pub document_types: Option<Vec<String>>,
    /// GST returns only: the days before a due date to bring a return up on,
    /// most first. Empty for every other trigger.
    pub reminder_days: Vec<i64>,
}

impl TriggerAction {
    /// Whether a document of `document_type` is subscribed. A trigger with no
    /// restriction takes every document kind.
    pub fn accepts_document_type(&self, document_type: Option<&str>) -> bool {
        match (&self.document_types, document_type) {
            (None, _) => true,
            (Some(allowed), Some(t)) => allowed.iter().any(|a| a == t),
            (Some(_), None) => false,
        }
    }
}

fn bounded(s: &str) -> String {
    s.chars().take(64).collect()
}

/// Validate an `AGENT_RUN` action payload. Unknown keys are refused, so a
/// payload can never carry a setting this lane does not know about (an
/// "assist" flag, a scope, an identity).
pub fn parse_action(action: &Value) -> Result<TriggerAction, EnterpriseError> {
    let obj = action
        .as_object()
        .ok_or_else(|| EnterpriseError::forbidden("action_invalid:not_object"))?;
    for key in obj.keys() {
        if !matches!(
            key.as_str(),
            "trigger" | "daily_cap" | "document_types" | "reminder_days"
        ) {
            return Err(EnterpriseError::forbidden(format!(
                "action_invalid:unknown_key:{}",
                bounded(key)
            )));
        }
    }
    let raw = obj
        .get("trigger")
        .and_then(Value::as_str)
        .ok_or_else(|| EnterpriseError::forbidden("action_missing:trigger"))?;
    let trigger = Trigger::parse(raw).ok_or_else(|| {
        EnterpriseError::forbidden(format!("action_invalid:trigger:{}", bounded(raw)))
    })?;

    let cap = obj
        .get("daily_cap")
        .ok_or_else(|| EnterpriseError::forbidden("action_missing:daily_cap"))?
        .as_i64()
        .ok_or_else(|| EnterpriseError::forbidden("action_invalid:daily_cap_not_integer"))?;
    let most = match trigger {
        Trigger::TaxReturnPrep => MAX_RETURNS_PER_PASS,
        _ => MAX_DAILY_CAP,
    };
    if !(MIN_DAILY_CAP..=most).contains(&cap) {
        return Err(EnterpriseError::forbidden(format!(
            "action_invalid:daily_cap_bounds:{cap}"
        )));
    }
    let daily_cap = i32::try_from(cap).map_err(|_| {
        EnterpriseError::forbidden(format!("action_invalid:daily_cap_bounds:{cap}"))
    })?;

    let document_types = match obj.get("document_types") {
        None => None,
        Some(_) if trigger != Trigger::DocumentRegistered => {
            return Err(EnterpriseError::forbidden(
                "action_invalid:document_types_not_for_trigger",
            ));
        }
        Some(v) => {
            let items = v
                .as_array()
                .ok_or_else(|| EnterpriseError::forbidden("action_invalid:document_types"))?;
            if items.is_empty() {
                return Err(EnterpriseError::forbidden(
                    "action_invalid:document_types_empty",
                ));
            }
            let mut kinds: Vec<String> = Vec::with_capacity(items.len());
            for item in items {
                let t = item
                    .as_str()
                    .ok_or_else(|| EnterpriseError::forbidden("action_invalid:document_types"))?;
                if !DOCUMENT_TYPES.contains(&t) {
                    return Err(EnterpriseError::forbidden(format!(
                        "action_invalid:document_type:{}",
                        bounded(t)
                    )));
                }
                if kinds.iter().any(|k| k == t) {
                    return Err(EnterpriseError::forbidden(
                        "action_invalid:document_types_duplicate",
                    ));
                }
                kinds.push(t.to_string());
            }
            Some(kinds)
        }
    };
    Ok(TriggerAction {
        trigger,
        daily_cap,
        document_types,
        reminder_days: reminder_days(trigger, obj.get("reminder_days"))?,
    })
}

fn reminder_days(trigger: Trigger, stated: Option<&Value>) -> Result<Vec<i64>, EnterpriseError> {
    let refused = |why: &str| EnterpriseError::forbidden(format!("action_invalid:{why}"));
    let mut days: Vec<i64> = match (trigger, stated) {
        (Trigger::TaxReturnPrep, None) => DEFAULT_REMINDER_DAYS.to_vec(),
        (_, None) => return Ok(Vec::new()),
        (Trigger::TaxReturnPrep, Some(list)) => list
            .as_array()
            .and_then(|days| days.iter().map(Value::as_i64).collect())
            .ok_or_else(|| refused("reminder_days"))?,
        (_, Some(_)) => return Err(refused("reminder_days_not_for_trigger")),
    };
    let count = days.len();
    days.sort_unstable_by(|a, b| b.cmp(a));
    days.dedup();
    let in_bounds = days.iter().all(|d| (1..=MAX_REMINDER_DAY).contains(d));
    if days.len() != count || count > MAX_REMINDERS || !in_bounds {
        return Err(refused("reminder_days"));
    }
    Ok(days)
}

/// The profile a trigger's row records. The document trigger is the payables
/// desk and the GST return one its own preparer; the others are review-only and
/// bind no tool profile at run time, the row just records the reviewer.
pub fn trigger_profile(trigger: Trigger) -> &'static str {
    match trigger {
        Trigger::DocumentRegistered => PROFILE_AP_SPECIALIST,
        Trigger::BankImportCommitted | Trigger::DailySweep => PROFILE_CONTROLLER_REVIEWER,
        Trigger::TaxReturnPrep => PROFILE_TAX_PREPARER,
    }
}

// ---------------------------------------------------------------------------
// The DAILY schedule
// ---------------------------------------------------------------------------

/// The UTC hour of a DAILY schedule payload `{"hour_utc": 0..=23}`.
pub fn daily_hour(schedule: &Value) -> Result<u32, EnterpriseError> {
    let obj = schedule
        .as_object()
        .ok_or_else(|| EnterpriseError::forbidden("schedule_invalid:daily_not_object"))?;
    if let Some(key) = obj.keys().find(|k| k.as_str() != "hour_utc") {
        return Err(EnterpriseError::forbidden(format!(
            "schedule_invalid:unknown_key:{}",
            bounded(key)
        )));
    }
    let hour = obj
        .get("hour_utc")
        .ok_or_else(|| EnterpriseError::forbidden("schedule_missing:hour_utc"))?
        .as_i64()
        .ok_or_else(|| EnterpriseError::forbidden("schedule_invalid:hour_utc_not_integer"))?;
    if !(0..=MAX_HOUR_UTC).contains(&hour) {
        return Err(EnterpriseError::forbidden(format!(
            "schedule_bounds:hour_utc:{hour}"
        )));
    }
    u32::try_from(hour)
        .map_err(|_| EnterpriseError::forbidden(format!("schedule_bounds:hour_utc:{hour}")))
}

/// The next moment strictly after `now` at `hour_utc:00:00` UTC: today's if it
/// is still ahead, otherwise tomorrow's. A trigger that fires late, or after
/// being paused, therefore lands on its next hour rather than catching up.
pub fn next_daily_after(now: DateTime<Utc>, hour_utc: u32) -> DateTime<Utc> {
    let midnight = now.date_naive().and_time(NaiveTime::MIN);
    let today_at =
        Utc.from_utc_datetime(&(midnight + Duration::hours(i64::from(hour_utc.min(23)))));
    if today_at > now {
        today_at
    } else {
        today_at + Duration::days(1)
    }
}

// ---------------------------------------------------------------------------
// Who may register and activate
// ---------------------------------------------------------------------------

/// Register-time gate for an `AGENT_RUN` row, on top of the command's own
/// `policy:manage`: the document trigger also needs `bill:draft`, the
/// capability its runs are bounded by, and the GST return one `entity:manage`,
/// which deciding about a return needs.
pub fn register_gate(
    has_capability: impl Fn(&str) -> bool,
    trigger: Trigger,
) -> Result<(), EnterpriseError> {
    for cap in required_capabilities(trigger) {
        if !has_capability(cap) {
            return Err(EnterpriseError::forbidden(format!("capability:{cap}")));
        }
    }
    Ok(())
}

fn required_capabilities(trigger: Trigger) -> &'static [&'static str] {
    match trigger {
        Trigger::DocumentRegistered => &[capability::POLICY_MANAGE, capability::BILL_DRAFT],
        Trigger::BankImportCommitted | Trigger::DailySweep => &[capability::POLICY_MANAGE],
        Trigger::TaxReturnPrep => &[capability::POLICY_MANAGE, capability::ENTITY_MANAGE],
    }
}

/// Activation gate for an `AGENT_RUN` row. Returns the person the trigger
/// will act as, which is always the caller: a service principal cannot turn a
/// trigger on, and nothing in the stored row names who it acts as.
pub fn activation_run_as(
    principal: &Principal,
    has_capability: impl Fn(&str) -> bool,
    trigger: Trigger,
) -> Result<Uuid, EnterpriseError> {
    let Principal::User(user) = principal else {
        return Err(EnterpriseError::forbidden(
            "agent_run_activation_requires_person",
        ));
    };
    register_gate(has_capability, trigger)?;
    Ok(*user)
}

// ---------------------------------------------------------------------------
// The two budgets
// ---------------------------------------------------------------------------

/// The budget a trigger spends when it queues a run: a lifetime `max_runs`
/// and a per-UTC-day `daily_cap`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Budget {
    pub max_runs: i32,
    pub runs_count: i32,
    pub runs_day: Option<NaiveDate>,
    pub runs_today: i32,
    pub daily_cap: i32,
}

/// What the budget says about one event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// A run for this exact event is already queued; it spent its budget
    /// then, and a replay spends nothing.
    Duplicate,
    Admit,
    /// Today's cap is spent; tomorrow's budget is untouched.
    OverDailyCap,
    /// The lifetime budget is spent.
    Exhausted,
}

impl Budget {
    /// The budget of a stored row.
    pub fn of(row: &AutomationRow) -> Result<Self, EnterpriseError> {
        Ok(Self {
            max_runs: row.max_runs,
            runs_count: row.runs_count,
            runs_day: row.runs_day,
            runs_today: row.runs_today,
            daily_cap: parse_action(&row.action)?.daily_cap,
        })
    }

    /// Runs already queued on `today`; a counter from an earlier day is zero.
    pub fn runs_on(&self, today: NaiveDate) -> i32 {
        if self.runs_day == Some(today) {
            self.runs_today
        } else {
            0
        }
    }

    /// The verdict on one event. A duplicate is answered first, before the
    /// budget is looked at, so a replay can neither spend budget nor be
    /// refused for want of it.
    pub fn judge(&self, today: NaiveDate, duplicate: bool) -> Verdict {
        if duplicate {
            Verdict::Duplicate
        } else if self.runs_count >= self.max_runs {
            Verdict::Exhausted
        } else if self.runs_on(today) >= self.daily_cap {
            Verdict::OverDailyCap
        } else {
            Verdict::Admit
        }
    }

    /// The budget after one run is queued on `today`.
    pub fn admitted(&self, today: NaiveDate) -> Self {
        Self {
            runs_count: self.runs_count + 1,
            runs_day: Some(today),
            runs_today: self.runs_on(today) + 1,
            ..*self
        }
    }

    /// Whether the lifetime budget is spent, which moves the row to
    /// EXHAUSTED.
    pub fn spent(&self) -> bool {
        self.runs_count >= self.max_runs
    }
}

// ---------------------------------------------------------------------------
// The daily job
// ---------------------------------------------------------------------------

/// What a daily job is about: the UTC day its trigger was due for.
///
/// The one builder of the job's dedupe key and input, and the one reader of the
/// stored subject, so the key depends only on the automation and the day and the
/// input is byte-identical for every emission of the same day. The date is
/// always the canonical `YYYY-MM-DD`; nothing else parses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DailySubject {
    pub date: NaiveDate,
}

impl DailySubject {
    /// The UTC day a due instant belongs to.
    pub fn of(due: DateTime<Utc>) -> Self {
        Self {
            date: due.date_naive(),
        }
    }

    /// One sweep per automation per UTC day, however often the row is
    /// dispatched for that day.
    pub fn dedupe_key(&self, automation_id: Uuid) -> String {
        format!("agent.run:daily:{automation_id}:{}", self.date)
    }

    /// The job input: the automation, the kind and the day, nothing else.
    pub fn to_input(self, automation_id: Uuid, trigger: Trigger) -> Value {
        json!({
            "automation_id": automation_id.to_string(),
            "kind": trigger.as_str(),
            "date": self.date.to_string(),
        })
    }

    /// Read a stored subject back. The only key must be a canonical date, so
    /// `2026-1-5` and a date with trailing text are refused.
    pub fn parse(subject: &Value) -> Option<Self> {
        let obj = subject.as_object()?;
        if obj.len() != 1 {
            return None;
        }
        let raw = obj.get("date")?.as_str()?;
        let date = NaiveDate::parse_from_str(raw, "%Y-%m-%d").ok()?;
        (date.to_string() == raw).then_some(Self { date })
    }
}

/// The `agent.run` job a due DAILY row emits. It is keyed by the UTC day the
/// row was due for, so one day can never queue two sweeps, and its input
/// names the automation and the day: everything else is read from the row.
pub(super) fn daily_job(row: &AutomationRow) -> Result<NewJob, EnterpriseError> {
    let due = row
        .next_due_at
        .ok_or_else(|| EnterpriseError::dependency("daily_trigger_without_due_time"))?;
    let subject = DailySubject::of(due);
    let trigger = parse_action(&row.action)?.trigger;
    Ok(NewJob {
        handler: handler::AGENT_RUN.to_string(),
        handler_version: handler::VERSION_V1,
        dedupe_key: subject.dedupe_key(row.automation_id),
        input: subject.to_input(row.automation_id, trigger),
        entity_id: row.entity_id,
        book_id: row.book_id,
        command_id: None,
        effect_id: None,
        due_at: None,
        max_attempts: RUN_MAX_ATTEMPTS,
        correlation_id: Some(format!("agent-trigger:{}", row.automation_id)),
        causation_id: None,
    })
}

// ---------------------------------------------------------------------------
// admit_event
// ---------------------------------------------------------------------------

/// What happened to an event offered to its trigger.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Admit {
    /// No active trigger of this kind is set up for the workspace. The event
    /// is simply not subscribed to; nothing was spent or recorded.
    NotSubscribed,
    /// The trigger is limited to other document kinds.
    Filtered,
    /// A run for this exact event is already queued. Nothing was spent.
    Duplicate { job_id: Uuid },
    /// Today's cap is spent. The refusal is recorded once per day.
    OverDailyCap { automation_id: Uuid },
    /// One `agent.run` job was queued and one run's budget spent.
    Enqueued {
        automation_id: Uuid,
        job_id: Uuid,
        /// The lifetime budget ran out with this run: the trigger is now
        /// EXHAUSTED and will not admit another.
        exhausted: bool,
    },
}

/// Would this entity's document trigger take a document of `document_type` now?
/// The lookup and the type filter of [`admit_event_on`] (one ACTIVE event trigger
/// of the kind that is not being cancelled, limited to the document kinds it
/// names), then the budget's verdict on a new event today: a trigger whose daily
/// cap or lifetime budget is spent would admit nothing, so the document is not
/// with Copilot. Read without the row lock and without spending any budget, so a
/// composer can tell whether a document it adds is already with Copilot.
pub async fn document_trigger_admits(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    document_type: &str,
) -> Result<bool, EnterpriseError> {
    let row = tx
        .query_one(stmt(
            &format!(
                "SELECT {AUTOMATION_COLS} FROM agent_automations \
                 WHERE entity_id = $1::uuid AND action_kind = 'AGENT_RUN' \
                   AND schedule_kind = 'EVENT' AND action->>'trigger' = $2 \
                   AND state = 'ACTIVE' AND cancel_requested = FALSE"
            ),
            vec![
                entity_id.to_string().into(),
                Trigger::DocumentRegistered.as_str().into(),
            ],
        ))
        .await
        .map_err(EnterpriseError::storage)?;
    let Some(row) = row else {
        return Ok(false);
    };
    let row = decode_automation(&row)?;
    if !parse_action(&row.action)?.accepts_document_type(Some(document_type)) {
        return Ok(false);
    }
    Ok(Budget::of(&row)?.judge(Utc::now().date_naive(), false) == Verdict::Admit)
}

/// Offer an event to its trigger inside the caller's transaction, so the run
/// is queued atomically with the thing that caused it.
///
/// Order matters, and each step can only stop the event (steps 3 and 4 are
/// [`Budget::judge`]):
///   1. lock the one ACTIVE EVENT row of this trigger kind (`FOR UPDATE`),
///      which also serialises concurrent events on its budget;
///   2. refuse a document kind the trigger is not limited to;
///   3. a job with this dedupe key already exists: [`Admit::Duplicate`],
///      before any budget is looked at, so a replay can neither spend budget
///      nor trip `IDEMPOTENCY_CONFLICT`;
///   4. judge the budget: exhausted, or today's cap spent;
///   5. queue the job and spend one run in the same update that bumps the row
///      version the guard requires.
///
/// `input` must be a JSON object; the automation id and the trigger are added
/// to it, so the worker finds its authority from the row and never from a
/// claim in the payload.
pub async fn admit_event(
    tx: &DatabaseTransaction,
    tenant_id: &Uuid,
    entity_id: &Uuid,
    trigger: Trigger,
    document_type: Option<&str>,
    dedupe_key: &str,
    input: Value,
) -> Result<Admit, EnterpriseError> {
    admit_event_on(
        tx,
        tenant_id,
        entity_id,
        trigger,
        document_type,
        dedupe_key,
        input,
        Utc::now().date_naive(),
    )
    .await
}

/// [`admit_event`] with the UTC day given, so the day roll-over is testable.
#[allow(clippy::too_many_arguments)]
pub async fn admit_event_on(
    tx: &DatabaseTransaction,
    tenant_id: &Uuid,
    entity_id: &Uuid,
    trigger: Trigger,
    document_type: Option<&str>,
    dedupe_key: &str,
    input: Value,
    today: NaiveDate,
) -> Result<Admit, EnterpriseError> {
    let Value::Object(mut fields) = input else {
        return Err(EnterpriseError::forbidden("agent_run_input_not_object"));
    };
    let row = tx
        .query_one(stmt(
            &format!(
                "SELECT {AUTOMATION_COLS} FROM agent_automations \
                 WHERE entity_id = $1::uuid AND action_kind = 'AGENT_RUN' \
                   AND schedule_kind = 'EVENT' AND action->>'trigger' = $2 \
                   AND state = 'ACTIVE' AND cancel_requested = FALSE \
                 FOR UPDATE"
            ),
            vec![entity_id.to_string().into(), trigger.as_str().into()],
        ))
        .await
        .map_err(EnterpriseError::storage)?;
    let Some(row) = row else {
        return Ok(Admit::NotSubscribed);
    };
    let row = decode_automation(&row)?;
    let action = parse_action(&row.action)?;

    if trigger == Trigger::DocumentRegistered && !action.accepts_document_type(document_type) {
        return Ok(Admit::Filtered);
    }

    let existing = tx
        .query_one(stmt(
            "SELECT job_id::text AS job_id FROM jobs WHERE dedupe_key = $1",
            vec![dedupe_key.to_string().into()],
        ))
        .await
        .map_err(EnterpriseError::storage)?;
    let budget = Budget::of(&row)?;
    match budget.judge(today, existing.is_some()) {
        Verdict::Duplicate => {
            let job_id = existing
                .as_ref()
                .and_then(|r| opt_str(r, "job_id").ok().flatten())
                .and_then(|s| Uuid::parse_str(&s).ok())
                .ok_or_else(|| EnterpriseError::dependency("job_id_decode"))?;
            return Ok(Admit::Duplicate { job_id });
        }
        Verdict::Admit => {}
        Verdict::OverDailyCap => {
            record_over_cap(tx, tenant_id, &row, today).await?;
            return Ok(Admit::OverDailyCap {
                automation_id: row.automation_id,
            });
        }
        // The run that spends the last of the budget also moves the row to
        // EXHAUSTED in the same update, so an ACTIVE row is never spent. If
        // one is found (a hand-edited row), it admits nothing, like an
        // exhausted trigger.
        Verdict::Exhausted => return Ok(Admit::NotSubscribed),
    }

    fields.insert(
        "automation_id".to_string(),
        Value::String(row.automation_id.to_string()),
    );
    fields.insert(
        "kind".to_string(),
        Value::String(trigger.as_str().to_string()),
    );
    let enq = queue::enqueue(
        tx,
        tenant_id,
        &NewJob {
            handler: handler::AGENT_RUN.to_string(),
            handler_version: handler::VERSION_V1,
            dedupe_key: dedupe_key.to_string(),
            input: Value::Object(fields),
            entity_id: row.entity_id,
            book_id: row.book_id,
            command_id: None,
            effect_id: None,
            due_at: None,
            max_attempts: RUN_MAX_ATTEMPTS,
            correlation_id: Some(format!("agent-trigger:{}", row.automation_id)),
            causation_id: None,
        },
    )
    .await?;

    let after = budget.admitted(today);
    let exhausted = after.spent();
    let state = if exhausted {
        AutomationState::Exhausted
    } else {
        AutomationState::Active
    };
    tx.execute(stmt(
        "UPDATE agent_automations SET \
         runs_count = $2, runs_day = $3::date, runs_today = $4, \
         run_seq = run_seq + 1, last_job_id = $5::uuid, state = $6, \
         updated_utc = NOW(), row_version = row_version + 1 \
         WHERE automation_id = $1::uuid AND row_version = $7",
        vec![
            row.automation_id.to_string().into(),
            after.runs_count.into(),
            today.to_string().into(),
            after.runs_today.into(),
            enq.job_id.to_string().into(),
            state.as_str().into(),
            row.row_version.into(),
        ],
    ))
    .await
    .map_err(EnterpriseError::storage)?;

    Ok(Admit::Enqueued {
        automation_id: row.automation_id,
        job_id: enq.job_id,
        exhausted,
    })
}

/// Record that a trigger's day cap refused an event. One audit row per
/// trigger per UTC day, so a burst of uploads cannot flood the audit trail.
async fn record_over_cap(
    tx: &DatabaseTransaction,
    tenant_id: &Uuid,
    row: &AutomationRow,
    today: NaiveDate,
) -> Result<(), EnterpriseError> {
    let action = parse_action(&row.action)?;
    let key = format!("over_cap:{}:{today}", row.automation_id);
    let seen = tx
        .query_one(stmt(
            "SELECT 1 AS present FROM command_audit_events \
             WHERE operation = $1 AND idempotency_key = $2",
            vec![AUDIT_OPERATION.into(), key.clone().into()],
        ))
        .await
        .map_err(EnterpriseError::storage)?;
    if seen.is_some() {
        return Ok(());
    }
    append_audit(
        tx,
        &NewAudit {
            audit_id: Uuid::new_v4(),
            command_id: None,
            phase: AuditPhase::EXECUTION,
            outcome: OutcomeKind::Denied,
            operation: Some(AUDIT_OPERATION.to_string()),
            idempotency_key: Some(key),
            payload_digest: None,
            principal_kind: None,
            principal_id: None,
            membership_id: None,
            entity_id: Some(row.entity_id),
            book_id: row.book_id,
            tenant_id: Some(*tenant_id),
            channel: Some(AUDIT_CHANNEL.to_string()),
            claim_id: None,
            error_code: Some("OVER_DAILY_CAP".to_string()),
            error_reason: Some(format!(
                "trigger {} reached its cap of {} runs for {today}",
                action.trigger.as_str(),
                action.daily_cap
            )),
            state_before_digest: None,
            state_after_digest: None,
            correlation_id: Some(format!("agent-trigger:{}", row.automation_id)),
            causation_id: None,
            detail: Some(json!({
                "automation_id": row.automation_id.to_string(),
                "day": today.to_string(),
                "runs_today": row.runs_today,
            })),
        },
    )
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::profiles;
    use super::super::schedules::validate_action;
    use super::*;

    fn doc_action() -> Value {
        json!({"trigger": "DOCUMENT_REGISTERED", "daily_cap": 50,
               "document_types": ["SUPPLIER_BILL"]})
    }

    fn code(r: Result<TriggerAction, EnterpriseError>) -> String {
        r.expect_err("must be refused").reason().to_string()
    }

    #[test]
    fn a_valid_payload_parses_and_defaults_to_every_document_kind() {
        let parsed = parse_action(&doc_action()).expect("valid");
        assert_eq!(parsed.trigger, Trigger::DocumentRegistered);
        assert_eq!(parsed.daily_cap, 50);
        assert!(parsed.accepts_document_type(Some("SUPPLIER_BILL")));
        assert!(!parsed.accepts_document_type(Some("RECEIPT")));
        assert!(!parsed.accepts_document_type(None));

        let open = parse_action(&json!({"trigger": "DOCUMENT_REGISTERED", "daily_cap": 1}))
            .expect("valid");
        assert!(open.accepts_document_type(Some("RECEIPT")));
        assert!(open.accepts_document_type(Some("SUPPLIER_BILL")));
    }

    #[test]
    fn unknown_keys_are_refused_so_a_payload_cannot_carry_an_assist_flag_or_an_identity() {
        for key in ["assist", "run_as_user_id", "scopes", "extract"] {
            let mut action = doc_action();
            action[key] = json!(true);
            assert_eq!(
                code(parse_action(&action)),
                format!("action_invalid:unknown_key:{key}")
            );
        }
    }

    #[test]
    fn document_types_outside_the_allowlist_are_refused() {
        for bad in [
            json!(["INVOICE"]),
            json!(["SUPPLIER_BILL", "bank_statement"]),
            json!([]),
            json!("SUPPLIER_BILL"),
            json!([7]),
            json!(["RECEIPT", "RECEIPT"]),
        ] {
            let mut action = doc_action();
            action["document_types"] = bad;
            assert!(parse_action(&action).is_err());
        }
        let sweep = json!({"trigger": "DAILY_SWEEP", "daily_cap": 1,
                           "document_types": ["RECEIPT"]});
        assert_eq!(
            code(parse_action(&sweep)),
            "action_invalid:document_types_not_for_trigger"
        );
    }

    #[test]
    fn the_daily_cap_is_mandatory_an_integer_and_within_one_to_two_hundred() {
        for cap in [0, -1, 201, 10_000] {
            let mut action = doc_action();
            action["daily_cap"] = json!(cap);
            assert!(parse_action(&action).is_err(), "cap {cap}");
        }
        for cap in [json!(1.5), json!("5"), json!(null), json!(50.0)] {
            let mut action = doc_action();
            action["daily_cap"] = cap;
            assert!(parse_action(&action).is_err());
        }
        for cap in [1, 200] {
            let mut action = doc_action();
            action["daily_cap"] = json!(cap);
            assert_eq!(parse_action(&action).unwrap().daily_cap, cap);
        }
        assert_eq!(
            code(parse_action(&json!({"trigger": "DAILY_SWEEP"}))),
            "action_missing:daily_cap"
        );
    }

    #[test]
    fn the_return_operator_takes_reminder_days_and_a_smaller_cap() {
        let action = |more: Value| {
            let mut action = json!({"trigger": "TAX_RETURN_PREP", "daily_cap": 5});
            if let (Some(to), Some(from)) = (action.as_object_mut(), more.as_object()) {
                to.extend(from.clone());
            }
            action
        };
        let days = |more: Value| parse_action(&action(more)).map(|a| a.reminder_days);
        assert_eq!(days(json!({})).unwrap(), vec![7, 3, 1]);
        assert_eq!(
            days(json!({"reminder_days": [2, 10]})).unwrap(),
            vec![10, 2]
        );
        assert_eq!(
            days(json!({"reminder_days": []})).unwrap(),
            Vec::<i64>::new()
        );
        for bad in [
            json!([0]),
            json!([16]),
            json!([3, 3]),
            json!([1, 2, 3, 4, 5]),
            json!(["3"]),
            json!(3),
        ] {
            assert_eq!(
                code(parse_action(&action(json!({"reminder_days": bad})))),
                "action_invalid:reminder_days"
            );
        }
        assert!(parse_action(&action(json!({"daily_cap": 10}))).is_ok());
        assert!(parse_action(&action(json!({"daily_cap": 11}))).is_err());
        assert!(parse_action(&action(json!({"document_types": ["RECEIPT"]}))).is_err());
        assert_eq!(
            code(parse_action(&json!({
                "trigger": "DAILY_SWEEP", "daily_cap": 5, "reminder_days": [3]
            }))),
            "action_invalid:reminder_days_not_for_trigger"
        );
    }

    #[test]
    fn the_trigger_must_be_a_known_one() {
        assert_eq!(
            code(parse_action(&json!({"daily_cap": 5}))),
            "action_missing:trigger"
        );
        assert!(parse_action(&json!({"trigger": "EMAIL_RECEIVED", "daily_cap": 5})).is_err());
        assert!(parse_action(&json!([1])).is_err());
    }

    #[test]
    fn the_hour_is_an_integer_from_zero_to_twenty_three_and_nothing_else_is_accepted() {
        for hour in [0, 7, 23] {
            assert_eq!(daily_hour(&json!({"hour_utc": hour})).unwrap(), hour as u32);
        }
        for bad in [
            json!({"hour_utc": 24}),
            json!({"hour_utc": -1}),
            json!({"hour_utc": 3.5}),
            json!({"hour_utc": "3"}),
            json!({}),
            json!({"hour_utc": 3, "minute": 5}),
            json!(null),
        ] {
            assert!(daily_hour(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn validate_action_pairs_the_schedule_the_trigger_and_the_profile() {
        let ap = profiles::profile(PROFILE_AP_SPECIALIST).unwrap();
        let reviewer = profiles::profile(PROFILE_CONTROLLER_REVIEWER).unwrap();
        let sweep = json!({"trigger": "DAILY_SWEEP", "daily_cap": 1});
        let bank = json!({"trigger": "BANK_IMPORT_COMMITTED", "daily_cap": 10});

        validate_action(ap, ScheduleKind::Event, ActionKind::AgentRun, &doc_action()).unwrap();
        validate_action(reviewer, ScheduleKind::Event, ActionKind::AgentRun, &bank).unwrap();
        validate_action(reviewer, ScheduleKind::Daily, ActionKind::AgentRun, &sweep).unwrap();

        // The wrong schedule for the trigger, or for the kind.
        for (profile, schedule, action) in [
            (ap, ScheduleKind::Daily, doc_action()),
            (reviewer, ScheduleKind::Event, sweep.clone()),
            (reviewer, ScheduleKind::Daily, bank.clone()),
            (ap, ScheduleKind::Once, doc_action()),
            (ap, ScheduleKind::Interval, doc_action()),
            (ap, ScheduleKind::None, doc_action()),
        ] {
            assert!(
                validate_action(profile, schedule, ActionKind::AgentRun, &action).is_err(),
                "{schedule:?}"
            );
        }
        // The wrong profile for the trigger.
        assert_eq!(
            validate_action(
                reviewer,
                ScheduleKind::Event,
                ActionKind::AgentRun,
                &doc_action()
            )
            .unwrap_err()
            .reason(),
            "profile_trigger_mismatch:agent.controller_reviewer:DOCUMENT_REGISTERED"
        );
        assert!(validate_action(ap, ScheduleKind::Event, ActionKind::AgentRun, &bank).is_err());
        // No other kind may use an EVENT or DAILY schedule.
        for kind in [
            ActionKind::ToolRead,
            ActionKind::ToolPreview,
            ActionKind::None,
        ] {
            for schedule in [ScheduleKind::Event, ScheduleKind::Daily] {
                assert!(validate_action(ap, schedule, kind, &json!({})).is_err());
            }
        }
    }

    #[test]
    fn each_trigger_names_its_one_schedule_and_profile() {
        for trigger in Trigger::ALL {
            assert_eq!(Trigger::parse(trigger.as_str()), Some(trigger));
            let daily = matches!(trigger, Trigger::DailySweep | Trigger::TaxReturnPrep);
            let expected = if daily {
                ScheduleKind::Daily
            } else {
                ScheduleKind::Event
            };
            assert_eq!(trigger.schedule_kind(), expected);
        }
        assert_eq!(
            trigger_profile(Trigger::DocumentRegistered),
            PROFILE_AP_SPECIALIST
        );
        assert_eq!(
            trigger_profile(Trigger::BankImportCommitted),
            PROFILE_CONTROLLER_REVIEWER
        );
        assert_eq!(
            trigger_profile(Trigger::DailySweep),
            PROFILE_CONTROLLER_REVIEWER
        );
        assert_eq!(
            trigger_profile(Trigger::TaxReturnPrep),
            PROFILE_TAX_PREPARER
        );
    }

    #[test]
    fn a_service_principal_cannot_activate_a_trigger_even_holding_every_capability() {
        let id = Uuid::new_v4();
        let all = |_: &str| true;
        for trigger in Trigger::ALL {
            assert_eq!(
                activation_run_as(&Principal::ServicePrincipal(id), all, trigger)
                    .unwrap_err()
                    .reason(),
                "agent_run_activation_requires_person"
            );
            assert_eq!(
                activation_run_as(&Principal::User(id), all, trigger).unwrap(),
                id
            );
        }
    }

    #[test]
    fn next_daily_after_is_today_when_the_hour_is_ahead_and_tomorrow_otherwise() {
        let at = |s: &str| DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc);
        assert_eq!(
            next_daily_after(at("2026-11-19T02:30:00Z"), 3),
            at("2026-11-19T03:00:00Z")
        );
        assert_eq!(
            next_daily_after(at("2026-11-19T03:00:00Z"), 3),
            at("2026-11-20T03:00:00Z")
        );
        assert_eq!(
            next_daily_after(at("2026-11-19T23:59:59Z"), 0),
            at("2026-11-20T00:00:00Z")
        );
        assert_eq!(
            next_daily_after(at("2026-12-31T23:30:00Z"), 23),
            at("2027-01-01T23:00:00Z")
        );
    }

    #[test]
    fn a_trigger_budget_is_spent_per_day_and_for_life() {
        let day = |d: u32| NaiveDate::from_ymd_opt(2026, 11, d).unwrap();
        let mut b = Budget {
            max_runs: 3,
            runs_count: 0,
            runs_day: None,
            runs_today: 0,
            daily_cap: 2,
        };
        assert_eq!(b.judge(day(19), false), Verdict::Admit);
        b = b.admitted(day(19));
        b = b.admitted(day(19));
        assert_eq!(b.judge(day(19), false), Verdict::OverDailyCap);
        // A replay is a duplicate even when the day's cap is spent.
        assert_eq!(b.judge(day(19), true), Verdict::Duplicate);
        // A new day resets only the day's count.
        assert_eq!(b.judge(day(20), false), Verdict::Admit);
        b = b.admitted(day(20));
        assert!(b.spent());
        assert_eq!(b.judge(day(21), false), Verdict::Exhausted);
        assert_eq!(b.judge(day(21), true), Verdict::Duplicate);
        assert_eq!(b.runs_today, 1);
    }

    #[test]
    fn a_daily_subject_names_the_utc_day_and_reads_back_only_a_canonical_one() {
        let at = |s: &str| DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc);
        let automation = Uuid::parse_str("aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa").unwrap();
        let subject = DailySubject::of(at("2026-11-19T03:00:00Z"));
        assert_eq!(subject, DailySubject::of(at("2026-11-19T23:59:59Z")));
        assert_ne!(subject, DailySubject::of(at("2026-11-20T00:00:00Z")));
        assert_eq!(
            subject.dedupe_key(automation),
            "agent.run:daily:aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa:2026-11-19"
        );
        assert_eq!(
            subject.to_input(automation, Trigger::DailySweep),
            json!({
                "automation_id": "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa",
                "kind": "DAILY_SWEEP",
                "date": "2026-11-19",
            })
        );
        assert_eq!(
            DailySubject::parse(&json!({"date": "2026-11-19"})),
            Some(subject)
        );
        for bad in [
            json!({}),
            json!({"date": "2026-1-9"}),
            json!({"date": "2026-11-19T03:00:00Z"}),
            json!({"date": "2026-11-19 "}),
            json!({"date": 20261119}),
            json!({"date": "2026-11-19", "note": "x"}),
            json!("2026-11-19"),
        ] {
            assert_eq!(DailySubject::parse(&bad), None, "{bad}");
        }
    }

    #[test]
    fn the_job_names_stay_in_one_place() {
        assert_eq!(handler::AGENT_RUN, "agent.run");
        assert_ne!(handler::AGENT_RUN, handler::AUTOMATION_RUN);
    }
}
