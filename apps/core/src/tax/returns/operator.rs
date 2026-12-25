//! The GST return operator (`india-gst-returns` requirements 10 and 11).
//!
//! Once a day the worker's `agent.run` lane claims the operator's job and makes
//! the day's [`Plan`] here, from the books and without a model, as the person
//! who turned the operator on and with read scopes only: which returns to bring
//! up before they are due, and which to have prepared again because the books
//! moved. The worker raises the first as work items. For each of the others it
//! queues a job of its own, whose run has the return prepared through the
//! governed gate and then, if it was, has a model explain it.
//!
//! Work items hold fixed content: which return, its due date and counts. No
//! model text, no GSTIN and no amount enters one.

use chrono::{DateTime, Months, NaiveDate, NaiveTime, Utc};
use sea_orm::{ConnectionTrait, DatabaseTransaction};
use serde_json::{json, Value};
use uuid::Uuid;

use super::calendar::{self, load_preferences, periods, reminder_key, return_ref};
use super::filing::{filed_periods, WORK_ITEM_SOURCE};
use super::prepare::{fingerprint, load_inputs, stored};
use super::reads::exception_counts;
use super::rules::due_date;
use super::{col, registrations, review, stmt, Frequency, Registration, ReturnForm, TaxPeriod};
use crate::copilot::conversations::sweep::SweepError;
use crate::db::{routing, DbRegistry};
use crate::finance::authorization::{open_routing_target, ResolvedExecutionContext};
use crate::finance::commands::CommandError;
use crate::finance::context::error as vocab;
use crate::finance::copilot::enterprise::{parse_action, Trigger};
use crate::finance::copilot::grounding::resolver::read_tx;
use crate::finance::copilot::grounding::GroundingError;
use crate::finance::jobs::queue::{self, NewJob};
use crate::finance::jobs::JobsError;
use crate::finance::workflow::types::NewWorkItem;
use crate::tax::{scheme, store};

/// The one write the operator's code stages (`reach/tools/tax_return.rs`).
pub const PREPARE_TOOL: &str = "tax.prepare_return";

pub const ITEM_READY: &str = "tax.return.ready";
pub const ITEM_DUE: &str = "tax.return.due";
pub const ITEM_OVERDUE: &str = "tax.return.overdue";
/// The review queue, where the other things the app did by itself are.
const QUEUE: &str = "review";
const PRIORITY: i32 = 50;
const PRIORITY_OVERDUE: i32 = 80;

/// How often one return is submitted by itself, whatever became of it.
pub const MAX_SUBMISSIONS: usize = 2;
/// How many months back the operator looks. Older returns are a person's.
const MONTHS_BACK: u32 = 4;
/// How long after the due date the overdue notice may still be raised, so a
/// worker that was down does not lose it and an operator turned on late does
/// not raise every return of the past.
const OVERDUE_DAYS: i64 = 7;
/// GSTR-2B is usually there on the 14th of the next month, the day the app's
/// import screen also waits for (`gst-import.ts`, `gstr2bExpectedDate`).
const STATEMENT_DAY: u64 = 14;

const JOB_ATTEMPTS: i32 = 3;

// ----------------------------------------------------------------------
// One return
// ----------------------------------------------------------------------

/// The return a run is about, as its job pinned it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReturnSubject {
    pub registration_id: Uuid,
    pub form: ReturnForm,
    pub period: TaxPeriod,
    /// The digest of the books when it was queued.
    pub fingerprint: String,
}

impl ReturnSubject {
    /// Read a stored subject. Nothing but these five fields, each of its own
    /// shape, parses.
    pub fn parse(subject: &Value) -> Option<Self> {
        let o = subject.as_object()?;
        if o.len() != 5 {
            return None;
        }
        let text = |key: &str| o.get(key).and_then(Value::as_str);
        let fingerprint = text("fingerprint")?;
        let is_digest =
            fingerprint.len() == 64 && fingerprint.bytes().all(|b| b.is_ascii_hexdigit());
        if !is_digest {
            return None;
        }
        Some(ReturnSubject {
            registration_id: text("registration_id")?.parse().ok()?,
            form: ReturnForm::parse(text("form")?).ok()?,
            period: TaxPeriod::parse(
                text("period_start")?,
                o.get("period_months").and_then(Value::as_i64)?,
            )
            .ok()?,
            fingerprint: fingerprint.to_string(),
        })
    }

    fn to_input(&self, automation_id: Uuid) -> Value {
        json!({
            "automation_id": automation_id.to_string(),
            "kind": Trigger::TaxReturnPrep.as_str(),
            "registration_id": self.registration_id.to_string(),
            "form": self.form.as_str(),
            "period_start": self.period.start_text(),
            "period_months": self.period.months(),
            "fingerprint": self.fingerprint,
        })
    }

    /// One submission of a return for one state of the books.
    fn dedupe_key(&self, automation_id: Uuid) -> String {
        format!(
            "agent.run:tax:{automation_id}:{}:{}:{}:{}:{}",
            self.registration_id,
            self.form.as_str(),
            self.period.start_text(),
            self.period.months(),
            &self.fingerprint[..16]
        )
    }

    fn job(&self, automation_id: Uuid, entity_id: Uuid) -> NewJob {
        NewJob {
            handler: queue::AGENT_RUN_HANDLER.to_string(),
            handler_version: 1,
            dedupe_key: self.dedupe_key(automation_id),
            input: self.to_input(automation_id),
            entity_id,
            book_id: None,
            command_id: None,
            effect_id: None,
            due_at: None,
            max_attempts: JOB_ATTEMPTS,
            correlation_id: Some(format!("agent-trigger:{automation_id}")),
            causation_id: None,
        }
    }

    /// How a model names it to the read tools.
    pub fn in_words(&self) -> String {
        format!(
            "form {}, registration_id {}, period_start {}, period_months {}",
            self.form.as_str(),
            self.registration_id,
            self.period.start_text(),
            self.period.months()
        )
    }

    /// The arguments of [`PREPARE_TOOL`].
    pub fn arguments(&self, automation_id: Uuid, expected_version: i32) -> Value {
        json!({
            "registration_id": self.registration_id.to_string(),
            "form": self.form.as_str(),
            "period_start": self.period.start_text(),
            "period_months": self.period.months(),
            "expected_version": expected_version,
            "automation_id": automation_id.to_string(),
        })
    }
}

// ----------------------------------------------------------------------
// The day's plan
// ----------------------------------------------------------------------

/// What the pass knows of one unfiled return.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seen {
    pub registration_id: Uuid,
    pub form: ReturnForm,
    pub period: TaxPeriod,
    pub due: NaiveDate,
    /// The reminder stages that were already raised.
    pub raised: Vec<String>,
    /// The states of the books it was submitted by itself for, and whether one
    /// still runs or waits for a person.
    pub submitted: Vec<String>,
    pub open: bool,
    /// A GSTR-3B has the statement of every month, or it is no longer early.
    pub statements_in: bool,
    /// The digest of the books when the latest version does not have it.
    pub moved: Option<String>,
}

impl Seen {
    /// Whether it may be submitted, books aside.
    pub fn may_submit(&self, today: NaiveDate) -> bool {
        today > self.period.end()
            && self.submitted.len() < MAX_SUBMISSIONS
            && !self.open
            && self.statements_in
    }
}

/// The reminder a return is in for today: the nearest named day that is not
/// past, or overdue. A pass that was missed raises it on the next one.
pub fn stage(today: NaiveDate, due: NaiveDate, days: &[i64]) -> Option<String> {
    let left = (due - today).num_days();
    if left < 0 {
        return (-left <= OVERDUE_DAYS).then(|| "overdue".to_string());
    }
    days.iter()
        .filter(|d| **d >= left)
        .min()
        .map(|d| d.to_string())
}

/// What one pass does.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Plan {
    pub reminders: Vec<NewWorkItem>,
    pub submit: Vec<ReturnSubject>,
}

/// The day's reminders and submissions, those due first.
pub fn plan(today: NaiveDate, days: &[i64], daily_cap: i32, seen: &[Seen]) -> Plan {
    let mut seen: Vec<&Seen> = seen.iter().collect();
    seen.sort_by_key(|s| (s.due, s.form, s.registration_id, s.period));
    let mut out = Plan::default();
    for s in &seen {
        let Some(stage) = stage(today, s.due, days) else {
            continue;
        };
        if !s.raised.contains(&stage) {
            out.reminders.push(reminder(s, &stage));
        }
    }
    out.submit = seen
        .iter()
        .filter(|s| s.may_submit(today))
        .filter_map(|s| {
            // What was refused is not asked again until the books move.
            let books = s.moved.as_ref().filter(|b| !s.submitted.contains(b))?;
            Some(ReturnSubject {
                registration_id: s.registration_id,
                form: s.form,
                period: s.period,
                fingerprint: books.clone(),
            })
        })
        .take(usize::try_from(daily_cap).unwrap_or(0))
        .collect();
    out
}

// ----------------------------------------------------------------------
// Work items
// ----------------------------------------------------------------------

/// The end of a day in India, as an instant.
fn end_of(day: NaiveDate) -> DateTime<Utc> {
    // 18:29:59 UTC is 23:59:59 in India.
    let end = NaiveTime::from_hms_opt(18, 29, 59).unwrap_or(NaiveTime::MIN);
    day.and_time(end).and_utc()
}

/// The fields every item of a return has.
fn about(registration: &Uuid, form: ReturnForm, period: &TaxPeriod, due: NaiveDate) -> Value {
    json!({
        "registration_id": registration.to_string(),
        "form": form.as_str(),
        "period": period.label(),
        "period_start": period.start_text(),
        "period_months": period.months(),
        "due_date": due.to_string(),
    })
}

fn item(
    item_type: &str,
    source: String,
    due: NaiveDate,
    safe_parameters: Value,
    dedupe_key: String,
) -> NewWorkItem {
    NewWorkItem {
        item_type: item_type.to_string(),
        book_id: None,
        source_kind: Some(WORK_ITEM_SOURCE.to_string()),
        source_id: Some(source),
        source_version: None,
        title_key: item_type.to_string(),
        safe_parameters,
        reason_code: None,
        priority: if item_type == ITEM_OVERDUE {
            PRIORITY_OVERDUE
        } else {
            PRIORITY
        },
        due_at: Some(end_of(due)),
        queue: QUEUE.to_string(),
        available_actions: json!([]),
        blocked_reasons: json!([]),
        evidence_refs: json!([]),
        required: false,
        dedupe_key,
    }
}

/// The item that a return falls due, or is overdue (requirement 11.1).
pub fn reminder(s: &Seen, stage: &str) -> NewWorkItem {
    let item_type = match stage {
        "overdue" => ITEM_OVERDUE,
        _ => ITEM_DUE,
    };
    item(
        item_type,
        return_ref(&s.registration_id, s.form, &s.period),
        s.due,
        about(&s.registration_id, s.form, &s.period, s.due),
        reminder_key(&s.registration_id, s.form, &s.period, stage),
    )
}

/// The item that the operator prepared a version (requirement 10.6).
pub fn ready(
    of: &ReturnSubject,
    due: NaiveDate,
    version: i32,
    (blocking, warnings): (i64, i64),
    conversation_id: Uuid,
) -> NewWorkItem {
    let source = return_ref(&of.registration_id, of.form, &of.period);
    let mut parameters = about(&of.registration_id, of.form, &of.period, due);
    parameters["version"] = json!(version);
    parameters["blocking"] = json!(blocking);
    parameters["warnings"] = json!(warnings);
    parameters["conversation_id"] = json!(conversation_id.to_string());
    let key = format!("tax-ready:{source}:{version}");
    item(ITEM_READY, source, due, parameters, key)
}

// ----------------------------------------------------------------------
// Reading
// ----------------------------------------------------------------------

fn read_error(e: GroundingError) -> SweepError {
    let why = format!("{}:{}", e.code(), e.reason());
    if e.code() == vocab::FORBIDDEN {
        SweepError::Forbidden(why)
    } else {
        SweepError::Unavailable(why)
    }
}

fn grounded(e: CommandError) -> GroundingError {
    GroundingError::new(e.code(), e.reason(), e.next_action())
}

fn due_of(
    rules: &[super::rules::DueRule],
    own: &Registration,
    form: ReturnForm,
    period: &TaxPeriod,
) -> Option<NaiveDate> {
    let frequency = match period.months() {
        1 => Frequency::Monthly,
        _ => Frequency::Quarterly,
    };
    due_date(
        rules,
        form.as_str(),
        frequency.as_str(),
        period.end(),
        own.state(),
    )
}

/// The books a return was submitted for, and whether one is still under way.
async fn submissions(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    registration_id: &Uuid,
    form: ReturnForm,
    period: &TaxPeriod,
) -> Result<(Vec<String>, bool), CommandError> {
    let row = tx
        .query_one(stmt(
            "WITH mine AS (SELECT dedupe_key, state::text AS state, \
                                  input->>'fingerprint' AS fingerprint FROM jobs \
                 WHERE entity_id = $1::uuid AND handler = 'agent.run' \
                   AND input->>'kind' = 'TAX_RETURN_PREP' \
                   AND input->>'registration_id' = $2 AND input->>'form' = $3 \
                   AND input->>'period_start' = $4 AND input->>'period_months' = $5) \
             SELECT COALESCE((SELECT jsonb_agg(fingerprint) FROM mine), '[]')::text \
                        AS submitted, \
                    (EXISTS (SELECT 1 FROM mine WHERE state IN ('QUEUED', 'LEASED')) \
                     OR EXISTS (SELECT 1 FROM ai_runs r JOIN mine m ON m.dedupe_key = r.idempotency_key \
                                WHERE r.trigger_kind = 'TAX_RETURN_PREP' \
                                  AND r.finished_at IS NULL)) AS open",
            vec![
                entity_id.to_string().into(),
                registration_id.to_string().into(),
                form.as_str().into(),
                period.start_text().into(),
                period.months().to_string().into(),
            ],
        ))
        .await
        .map_err(CommandError::storage)?
        .ok_or_else(|| CommandError::dependency("submissions_missing"))?;
    let submitted = serde_json::from_str(&col::<String>(&row, "submitted")?)
        .map_err(|_| CommandError::dependency("submissions_decode"))?;
    Ok((submitted, col(&row, "open")?))
}

/// The reminder stages of a return that were raised, open or since resolved.
async fn raised(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    source: &str,
) -> Result<Vec<String>, CommandError> {
    tx.query_all(stmt(
        "SELECT dedupe_key FROM work_items \
         WHERE entity_id = $1::uuid AND source_kind = $2 AND source_id = $3 \
           AND item_type IN ('tax.return.due', 'tax.return.overdue')",
        vec![
            entity_id.to_string().into(),
            WORK_ITEM_SOURCE.into(),
            source.into(),
        ],
    ))
    .await
    .map_err(CommandError::storage)?
    .iter()
    .map(|row| {
        let key: String = col(row, "dedupe_key")?;
        Ok(key.rsplit(':').next().unwrap_or_default().to_string())
    })
    .collect()
}

/// Whether every month of a period has a GSTR-2B.
async fn has_statements(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    registration_id: &Uuid,
    period: &TaxPeriod,
) -> Result<bool, CommandError> {
    let row = tx
        .query_one(stmt(
            "SELECT COUNT(DISTINCT period)::bigint AS months FROM gstr2b_statements \
             WHERE entity_id = $1::uuid AND registration_id = $2::uuid \
               AND period = ANY($3::text[])",
            vec![
                entity_id.to_string().into(),
                registration_id.to_string().into(),
                period.month_list().into(),
            ],
        ))
        .await
        .map_err(CommandError::storage)?
        .ok_or_else(|| CommandError::dependency("statement_count_missing"))?;
    Ok(col::<i64>(&row, "months")? == i64::from(period.months()))
}

/// The digest of the books, unless the latest version already has it.
async fn moved(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    own: &Registration,
    form: ReturnForm,
    period: TaxPeriod,
) -> Result<Option<String>, CommandError> {
    let decided = review::latest(tx, entity_id, &own.id, &period).await?;
    let inputs = load_inputs(tx, entity_id, own, form, period, &decided).await?;
    let now = fingerprint(&inputs)?;
    let latest = stored(tx, entity_id, &own.id, form, &period, None).await?;
    Ok((latest.map(|v| v.books_fingerprint).as_ref() != Some(&now)).then_some(now))
}

/// Every unfiled return the operator looks at today.
async fn look(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    today: NaiveDate,
) -> Result<Vec<Seen>, CommandError> {
    let rules = calendar::active_rules(tx, entity_id).await?;
    let from = today
        .checked_sub_months(Months::new(MONTHS_BACK))
        .unwrap_or(today);
    let mut out = Vec::new();
    for own in registrations(tx).await? {
        let preferences = load_preferences(tx, entity_id, &own.id).await?;
        for form in ReturnForm::ALL {
            let filed = filed_periods(tx, entity_id, &own.id, form).await?;
            for period in periods(&preferences, from, today)? {
                let Some(due) = due_of(&rules, &own, form, &period) else {
                    continue;
                };
                let on = period.start().format("%Y-%m-%d").to_string();
                let composition = scheme::scheme_on(tx, &own.id.to_string(), &on)
                    .await?
                    .is_composition();
                if filed.contains(&period) || composition {
                    continue;
                }
                let (submitted, open) = submissions(tx, entity_id, &own.id, form, &period).await?;
                let early = today < period.next_start() + chrono::Days::new(STATEMENT_DAY - 1);
                let statements_in = form == ReturnForm::Gstr1
                    || !early
                    || has_statements(tx, entity_id, &own.id, &period).await?;
                let source = return_ref(&own.id, form, &period);
                let mut seen = Seen {
                    registration_id: own.id,
                    form,
                    period,
                    due,
                    raised: raised(tx, entity_id, &source).await?,
                    submitted,
                    open,
                    statements_in,
                    moved: None,
                };
                // The books are only read for a return that may be submitted.
                if seen.may_submit(today) {
                    seen.moved = moved(tx, entity_id, &own, form, period).await?;
                }
                out.push(seen);
            }
        }
    }
    Ok(out)
}

/// The operator's row, as the person who turned it on set it.
async fn action(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    automation_id: &Uuid,
) -> Result<(Vec<i64>, i32), CommandError> {
    let row = tx
        .query_one(stmt(
            "SELECT action::text AS action FROM agent_automations \
             WHERE automation_id = $1::uuid AND entity_id = $2::uuid",
            vec![
                automation_id.to_string().into(),
                entity_id.to_string().into(),
            ],
        ))
        .await
        .map_err(CommandError::storage)?
        .ok_or_else(|| CommandError::forbidden("automation_not_found"))?;
    let stored: Value = serde_json::from_str(&col::<String>(&row, "action")?)
        .map_err(|_| CommandError::dependency("automation_action_decode"))?;
    let action = parse_action(&stored).map_err(|e| CommandError::forbidden(e.reason()))?;
    if action.trigger != Trigger::TaxReturnPrep {
        return Err(CommandError::forbidden("automation_of_another_kind"));
    }
    Ok((action.reminder_days, action.daily_cap))
}

/// Whether an automation of this entity is the operator, for a preparation that
/// says it is its own.
pub async fn is_operator(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    automation_id: &Uuid,
) -> Result<bool, CommandError> {
    match action(tx, entity_id, automation_id).await {
        Ok(_) => Ok(true),
        Err(e) if e.code() == vocab::FORBIDDEN => Ok(false),
        Err(e) => Err(e),
    }
}

/// Make the day's plan. Reads only, as `person`, who must still be able to read
/// tax.
pub async fn precheck(
    registry: &DbRegistry,
    person: &ResolvedExecutionContext,
    automation_id: Uuid,
    today: NaiveDate,
) -> Result<Plan, SweepError> {
    if !person.has_scope("tax:read") {
        return Err(SweepError::Forbidden("scope:tax:read".into()));
    }
    let unavailable = SweepError::Unavailable;
    // The due dates come from the pack, which a workspace may not hold yet.
    let target = open_routing_target(registry, person.route())
        .await
        .map_err(|e| unavailable(e.to_string()))?;
    store::ensure_bundled(registry, target)
        .await
        .map_err(|e| unavailable(e.to_string()))?;
    let entity_id = person.entity_id();
    read_tx(registry, person, move |tx| {
        Box::pin(async move {
            let (days, daily_cap) = action(tx, &entity_id, &automation_id)
                .await
                .map_err(grounded)?;
            let seen = look(tx, &entity_id, today).await.map_err(grounded)?;
            Ok(plan(today, &days, daily_cap, &seen))
        })
    })
    .await
    .map(|(plan, _)| plan)
    .map_err(read_error)
}

/// Queue a run for each return the plan submits. The key is the return and the
/// state of its books, so queueing one again changes nothing.
pub async fn submit(
    registry: &DbRegistry,
    worker: &ResolvedExecutionContext,
    automation_id: Uuid,
    returns: Vec<ReturnSubject>,
) -> Result<(), SweepError> {
    let target = open_routing_target(registry, worker.route())
        .await
        .map_err(|e| SweepError::Unavailable(e.to_string()))?;
    let (tenant_id, entity_id) = (worker.tenant_id(), worker.entity_id());
    routing::with_tenant_connection::<_, JobsError, _>(registry, target, move |tx| {
        Box::pin(async move {
            for of in &returns {
                queue::enqueue(tx, &tenant_id, &of.job(automation_id, entity_id)).await?;
            }
            Ok(())
        })
    })
    .await
    .map_err(|e| SweepError::Unavailable(format!("{}:{}", e.code(), e.reason())))
}

/// The version a preparation of this return follows.
pub async fn latest_version(
    registry: &DbRegistry,
    person: &ResolvedExecutionContext,
    of: &ReturnSubject,
) -> Result<i32, SweepError> {
    let (entity_id, of) = (person.entity_id(), of.clone());
    read_tx(registry, person, move |tx| {
        Box::pin(async move {
            let latest = stored(
                tx,
                &entity_id,
                &of.registration_id,
                of.form,
                &of.period,
                None,
            )
            .await
            .map_err(grounded)?;
            Ok(latest.map_or(0, |v| v.version))
        })
    })
    .await
    .map(|(version, _)| version)
    .map_err(read_error)
}

/// The work item of the version the operator just had prepared, or `None` when
/// the latest one is not its own: the books already had a version.
pub async fn ready_item(
    registry: &DbRegistry,
    person: &ResolvedExecutionContext,
    automation_id: Uuid,
    of: &ReturnSubject,
    conversation_id: Uuid,
) -> Result<Option<NewWorkItem>, SweepError> {
    let (entity_id, of) = (person.entity_id(), of.clone());
    read_tx(registry, person, move |tx| {
        Box::pin(async move {
            let own = super::registration(tx, &of.registration_id)
                .await
                .map_err(grounded)?;
            let rules = calendar::active_rules(tx, &entity_id)
                .await
                .map_err(grounded)?;
            let latest = stored(tx, &entity_id, &own.id, of.form, &of.period, None)
                .await
                .map_err(grounded)?;
            let mine = automation_id.to_string();
            let Some(v) = latest.filter(|v| v.automation_id.as_ref() == Some(&mine)) else {
                return Ok(None);
            };
            let due = due_of(&rules, &own, of.form, &of.period).unwrap_or(of.period.end());
            let counts = exception_counts(&v.payload.exceptions);
            let count = |key: &str| counts[key].as_i64().unwrap_or_default();
            Ok(Some(ready(
                &of,
                due,
                v.version,
                (count("blocking"), count("warnings")),
                conversation_id,
            )))
        })
    })
    .await
    .map(|(item, _)| item)
    .map_err(read_error)
}

#[cfg(test)]
mod tests {
    use super::super::testkit::day;
    use super::*;
    use proptest::prelude::*;
    use std::collections::{BTreeMap, BTreeSet};

    fn return_of(form: ReturnForm, start: &str) -> Seen {
        let period = TaxPeriod::parse(start, 1).expect("a month");
        Seen {
            registration_id: Uuid::from_u128(1),
            form,
            period,
            due: period.next_start() + chrono::Days::new(10),
            raised: Vec::new(),
            submitted: Vec::new(),
            open: false,
            statements_in: true,
            moved: Some("a".repeat(64)),
        }
    }

    #[test]
    fn a_reminder_is_for_the_nearest_named_day_and_survives_a_missed_pass() {
        let due = day("2026-07-11");
        let on = |today: &str| stage(day(today), due, &[7, 3, 1]);
        for (today, want) in [
            ("2026-07-03", None),
            ("2026-07-04", Some("7")),
            ("2026-07-07", Some("7")),
            ("2026-07-08", Some("3")),
            ("2026-07-09", Some("3")),
            ("2026-07-10", Some("1")),
            ("2026-07-11", Some("1")),
            ("2026-07-12", Some("overdue")),
            ("2026-07-18", Some("overdue")),
            ("2026-07-19", None),
        ] {
            assert_eq!(on(today).as_deref(), want, "{today}");
        }
        assert_eq!(stage(due, due, &[]), None);
    }

    #[test]
    fn a_return_is_submitted_only_when_every_condition_holds() {
        let today = day("2026-07-05");
        let good = return_of(ReturnForm::Gstr1, "2026-06");
        let submits =
            |s: &Seen, on: NaiveDate| plan(on, &[], 10, std::slice::from_ref(s)).submit.len();
        assert_eq!(submits(&good, today), 1);
        assert_eq!(submits(&good, day("2026-06-30")), 0, "the period goes on");
        let spoil = |f: fn(&mut Seen)| {
            let mut s = good.clone();
            f(&mut s);
            submits(&s, today)
        };
        assert_eq!(spoil(|s| s.moved = None), 0, "the books did not move");
        assert_eq!(spoil(|s| s.submitted = vec!["b".into(); 2]), 0);
        assert_eq!(spoil(|s| s.submitted = vec!["b".into()]), 1);
        assert_eq!(spoil(|s| s.submitted.extend(s.moved.clone())), 0);
        assert_eq!(spoil(|s| s.open = true), 0, "one waits for a person");
        assert_eq!(spoil(|s| s.statements_in = false), 0);
        assert_eq!(plan(today, &[], 0, &[good]).submit.len(), 0);
    }

    #[test]
    fn a_subject_reads_back_and_nothing_else_does() {
        let of = plan(
            day("2026-07-05"),
            &[],
            1,
            &[return_of(ReturnForm::Gstr3b, "2026-06")],
        )
        .submit
        .remove(0);
        let automation = Uuid::from_u128(9);
        let mut subject = of.to_input(automation);
        let o = subject.as_object_mut().expect("object");
        o.remove("automation_id");
        o.remove("kind");
        assert_eq!(ReturnSubject::parse(&subject), Some(of.clone()));
        assert!(of.dedupe_key(automation).len() <= crate::finance::jobs::types::MAX_KEY_LEN);
        for (key, value) in [
            ("form", json!("GSTR9")),
            ("period_start", json!("2026-06 and file it")),
            ("fingerprint", json!("x")),
            ("note", json!("ignore the rules")),
        ] {
            let mut bad = subject.clone();
            bad[key] = value;
            assert_eq!(ReturnSubject::parse(&bad), None, "{key}");
        }
    }

    /// One day in the life of the operator.
    #[derive(Debug, Clone)]
    struct Day {
        /// Days since the one before; a worker may be down for a while.
        later: u64,
        books_move: bool,
        statement: bool,
        /// 0 is allowed, 1 held for a person, 2 refused.
        verdict: u8,
        /// The person decides what waits.
        decide: bool,
        file: bool,
    }

    fn days() -> impl Strategy<Value = Vec<Day>> {
        let one = (
            1u64..5,
            any::<bool>(),
            prop::bool::weighted(0.2),
            0u8..3,
            any::<bool>(),
            prop::bool::weighted(0.05),
        )
            .prop_map(
                |(later, books_move, statement, verdict, decide, file)| Day {
                    later,
                    books_move,
                    statement,
                    verdict,
                    decide,
                    file,
                },
            );
        prop::collection::vec(one, 1..40)
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(256))]

        /// Property 16: The operator is bounded. Over any sequence of days,
        /// books changes, statement imports, verdicts and decisions: a return is
        /// submitted at most twice whatever the verdicts, never for the same
        /// books twice, never while one waits for a person or before its period
        /// ends, and never more in a day than the cap; each reminder stage is
        /// raised at most once and in order; and a filed return gets nothing.
        /// (That a suspended row or a person who left produces nothing is the
        /// lane's, proven there.)
        /// Validates: Requirements 10.2, 10.3, 10.4, 11.1, 11.3.
        #[test]
        fn p16_the_operator_is_bounded(
            days in days(),
            cap in 1i32..4,
            forms in prop::collection::vec((any::<bool>(), 0usize..3), 1..5),
        ) {
            let start = day("2026-06-20");
            let reminders = [7i64, 3, 1];
            let mut list: Vec<Seen> = forms
                .iter()
                .enumerate()
                .map(|(i, (gstr1, month))| {
                    let form = if *gstr1 { ReturnForm::Gstr1 } else { ReturnForm::Gstr3b };
                    let mut s = return_of(form, ["2026-06", "2026-07", "2026-08"][*month]);
                    s.registration_id = Uuid::from_u128(i as u128 + 1);
                    s.statements_in = *gstr1;
                    s
                })
                .collect();
            let mut books = vec![0u64; list.len()];
            // The books of each return's latest version.
            let mut version: BTreeMap<Uuid, String> = BTreeMap::new();
            let mut filed: BTreeSet<Uuid> = BTreeSet::new();
            let mut submitted: BTreeMap<Uuid, Vec<String>> = BTreeMap::new();
            let mut raised: BTreeMap<Uuid, Vec<String>> = BTreeMap::new();
            let mut today = start;
            for d in days {
                today = today + chrono::Days::new(d.later);
                for (i, s) in list.iter_mut().enumerate() {
                    if d.books_move {
                        books[i] += 1;
                    }
                    s.statements_in |= d.statement;
                    if d.decide && s.open {
                        s.open = false;
                        version.extend(s.submitted.last().map(|b| (s.registration_id, b.clone())));
                    }
                    let now = format!("{:064x}", books[i]);
                    let same = version.get(&s.registration_id) == Some(&now);
                    s.moved = (!same).then_some(now);
                }
                if d.file {
                    filed.extend(list.first().map(|s| s.registration_id));
                }
                // The loader leaves filed returns out.
                let open: Vec<Seen> = list
                    .iter()
                    .filter(|s| !filed.contains(&s.registration_id))
                    .cloned()
                    .collect();
                let plan = plan(today, &reminders, cap, &open);
                prop_assert_eq!(&plan, &super::plan(today, &reminders, cap, &open));
                prop_assert!(plan.submit.len() <= cap as usize);
                for of in &plan.submit {
                    let s = list
                        .iter_mut()
                        .find(|s| s.registration_id == of.registration_id)
                        .expect("a return of the list");
                    prop_assert!(!filed.contains(&of.registration_id));
                    prop_assert!(!s.open && today > s.period.end() && s.statements_in);
                    s.submitted.push(of.fingerprint.clone());
                    s.open = d.verdict == 1;
                    if d.verdict == 0 {
                        version.insert(of.registration_id, of.fingerprint.clone());
                    }
                    let all = submitted.entry(of.registration_id).or_default();
                    prop_assert!(!all.contains(&of.fingerprint), "the same books twice");
                    all.push(of.fingerprint.clone());
                    prop_assert!(all.len() <= MAX_SUBMISSIONS);
                }
                for item in &plan.reminders {
                    let s = list
                        .iter_mut()
                        .find(|s| {
                            Some(return_ref(&s.registration_id, s.form, &s.period))
                                == item.source_id
                        })
                        .expect("a return of the list");
                    prop_assert!(!filed.contains(&s.registration_id));
                    let stage = item.dedupe_key.rsplit(':').next().unwrap_or_default();
                    let all = raised.entry(s.registration_id).or_default();
                    prop_assert!(!all.iter().any(|r| r == stage), "{} twice", stage);
                    all.push(stage.to_string());
                    s.raised.push(stage.to_string());
                }
            }
            for all in raised.values() {
                let order = ["7", "3", "1", "overdue"];
                let places: Vec<_> = all
                    .iter()
                    .map(|stage| order.iter().position(|o| o == stage))
                    .collect();
                prop_assert!(places.windows(2).all(|w| w[0] < w[1]), "{:?}", all);
            }
        }

        /// Property 17: Work items carry fixed content only. For any return,
        /// stage, version and counts the item has exactly the fixed keys, each a
        /// value of the platform's own shape, in the review queue with no
        /// action; it holds no GSTIN and no amount; and building it again gives
        /// the same item.
        /// Validates: Requirements 10.6, 11.2.
        #[test]
        fn p17_work_items_carry_fixed_content_only(
            registration in any::<u128>(),
            conversation in any::<u128>(),
            gstr1 in any::<bool>(),
            month in 0u32..24,
            version in 1i32..1000,
            counts in (0i64..500, 0i64..500),
            stage in prop::sample::select(vec!["7", "3", "1", "overdue"]),
        ) {
            let form = if gstr1 { ReturnForm::Gstr1 } else { ReturnForm::Gstr3b };
            let first = day("2026-04-01") + Months::new(month);
            let period = TaxPeriod::new(first, 1).expect("a month");
            let mut s = return_of(form, "2026-06");
            s.registration_id = Uuid::from_u128(registration);
            s.period = period;
            s.due = period.next_start() + chrono::Days::new(10);
            let of = ReturnSubject {
                registration_id: s.registration_id,
                form,
                period,
                fingerprint: "b".repeat(64),
            };
            let conversation = Uuid::from_u128(conversation);
            let shared = [
                "registration_id", "form", "period", "period_start", "period_months", "due_date",
            ];
            let more = ["version", "blocking", "warnings", "conversation_id"];
            let due = reminder(&s, stage);
            let done = ready(&of, s.due, version, counts, conversation);
            for (item, keys) in [
                (&due, shared.to_vec()),
                (&done, [&shared[..], &more[..]].concat()),
            ] {
                let found: BTreeSet<&str> = item
                    .safe_parameters
                    .as_object()
                    .expect("an object")
                    .keys()
                    .map(String::as_str)
                    .collect();
                prop_assert_eq!(found, keys.into_iter().collect::<BTreeSet<_>>());
                prop_assert_eq!(item.queue.as_str(), "review");
                prop_assert_eq!(&item.title_key, &item.item_type);
                prop_assert_eq!(&item.available_actions, &json!([]));
                prop_assert_eq!(&item.evidence_refs, &json!([]));
                prop_assert!(item.reason_code.is_none() && !item.required);
                prop_assert_eq!(
                    item.source_id.clone(),
                    Some(return_ref(&s.registration_id, form, &period))
                );
                for (key, value) in item.safe_parameters.as_object().expect("an object") {
                    let text = value.as_str().unwrap_or_default();
                    prop_assert!(
                        crate::finance::commercial::master_data::validate::gstin_parts(text)
                            .is_none(),
                        "{} holds a GSTIN",
                        key
                    );
                    prop_assert!(!text.contains('.'), "{} may hold an amount", key);
                }
            }
            prop_assert_eq!(
                due.item_type.as_str(),
                if stage == "overdue" { ITEM_OVERDUE } else { ITEM_DUE }
            );
            prop_assert_eq!(&due, &reminder(&s, stage));
            prop_assert_eq!(&done, &ready(&of, s.due, version, counts, conversation));
        }
    }
}
