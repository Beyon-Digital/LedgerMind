//! The reminder schedule (section 4). Off until a person turns it on; then the
//! worker runs it once a day, after the hour the person chose.

use chrono::NaiveDate;
use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DatabaseTransaction, DbErr, TransactionTrait};
use serde_json::{json, Value};
use uuid::Uuid;

use super::message::Tone;
use super::preferences::{self, Scope};
use super::reminders::{self, Item, Step};
use super::{changed, envelope, id, outbound, require, row, rows, stmt, text};
use crate::db::{routing, DbRegistry};
use crate::finance::authorization::{
    capability as cap, open_routing_target, verify_execution_binding, RequestChannel,
    ResolvedExecutionContext,
};
use crate::finance::commands::error::CommandError;
use crate::finance::commands::principal::require_user_principal;
use crate::finance::commands::uow::{self, Execution, Invocation};
use crate::finance::reporting::coming_up;

pub const OP_SAVE: &str = "receivables.dunning.policy.save";
pub const OP_ACTIVATE: &str = "receivables.dunning.policy.activate";
pub const OP_DEACTIVATE: &str = "receivables.dunning.policy.deactivate";
/// The worker's own operation: on no route, and refused to everyone else.
pub const OP_RUN: &str = "receivables.dunning.run";
const KIND: &str = "dunning_policy";
const EFFECT: &str = "DUNNING_POLICY";

const MAX_STAGES: usize = 6;
const PAGE: i64 = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stage {
    /// Days from the due date; negative is before it.
    pub offset_days: i32,
    pub tone: Tone,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Policy {
    /// Earliest first, no two on one day.
    pub stages: Vec<Stage>,
    /// Nothing at or below this is chased.
    pub minimum_open_amount: Decimal,
    /// 0 to 23, in the business's own time zone.
    pub send_hour: u32,
}

impl Policy {
    /// What the settings screen suggests; it is not saved or on.
    pub fn suggested() -> Self {
        let stage = |offset_days, tone| Stage { offset_days, tone };
        Self {
            stages: vec![
                stage(-3, Tone::Friendly),
                stage(1, Tone::Firm),
                stage(7, Tone::Firm),
                stage(15, Tone::Firm),
                stage(30, Tone::Final),
            ],
            minimum_open_amount: Decimal::ZERO,
            send_hour: 10,
        }
    }

    pub fn parse(raw: &Value) -> Result<Self, CommandError> {
        let bad = |field: &str| CommandError::forbidden(format!("dunning_policy_invalid:{field}"));
        let stages = raw["stages"]
            .as_array()
            .filter(|s| (1..=MAX_STAGES).contains(&s.len()))
            .ok_or_else(|| bad("stages"))?
            .iter()
            .map(|s| {
                let offset = s["offset_days"].as_i64();
                Some(Stage {
                    offset_days: offset.filter(|o| (-60..=365).contains(o))? as i32,
                    tone: Tone::parse(s["tone"].as_str()?)?,
                })
            })
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| bad("stages"))?;
        if !stages
            .windows(2)
            .all(|w| w[0].offset_days < w[1].offset_days)
        {
            return Err(bad("stages_out_of_order"));
        }
        let minimum_open_amount = raw["minimum_open_amount"]
            .as_str()
            .and_then(|m| m.parse::<Decimal>().ok())
            .filter(|m| !m.is_sign_negative() && m.scale() <= 4)
            .ok_or_else(|| bad("minimum_open_amount"))?;
        let send_hour = raw["send_hour"]
            .as_u64()
            .filter(|h| *h < 24)
            .ok_or_else(|| bad("send_hour"))? as u32;
        Ok(Self {
            stages,
            minimum_open_amount,
            send_hour,
        })
    }

    pub fn to_json(&self) -> Value {
        json!({
            "stages": self.stages.iter().map(|s| json!({
                "offset_days": s.offset_days, "tone": s.tone.as_str(),
            })).collect::<Vec<_>>(),
            "minimum_open_amount": crate::render::format_money(&self.minimum_open_amount),
            "send_hour": self.send_hour,
        })
    }
}

/// What a run does about one invoice.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Selection {
    pub send: Option<Stage>,
    /// Due and passed over, with the reason.
    pub skip: Vec<(Stage, &'static str)>,
}

/// Choose at most one step: the latest that is due and later than any step
/// already recorded. Earlier ones it overtakes are passed over, so a customer
/// never gets a burst, or a milder step after a firmer one.
pub fn select(
    policy: &Policy,
    item: &Item,
    blocked: bool,
    has_email: bool,
    recorded: Option<i32>,
    today: NaiveDate,
) -> Selection {
    let mut due: Vec<Stage> = policy
        .stages
        .iter()
        .copied()
        .filter(|s| recorded.is_none_or(|r| s.offset_days > r))
        .filter(|s| (today - item.due_date).num_days() >= i64::from(s.offset_days))
        .collect();
    let Some(latest) = due.pop() else {
        return Selection::default();
    };
    if !item.open {
        return Selection::default();
    }
    let mut out = Selection {
        send: None,
        skip: due.into_iter().map(|s| (s, "superseded")).collect(),
    };
    let reason = if item.open_amount <= policy.minimum_open_amount {
        Some("below_minimum")
    } else if item.disputed {
        Some("invoice_disputed")
    } else if item.promised_date.is_some_and(|p| p >= today) {
        Some("payment_promised")
    } else if blocked {
        Some("recipient_opted_out")
    } else if !has_email {
        Some("recipient_missing")
    } else {
        None
    };
    match reason {
        Some(reason) => out.skip.push((latest, reason)),
        None => out.send = Some(latest),
    }
    out
}

/// The policy in force: `{revision, policy, active}`.
pub async fn current(tx: &DatabaseTransaction, entity_id: &Uuid) -> Result<Option<Value>, DbErr> {
    row(
        tx,
        "SELECT r.revision, r.policy, r.created_at, COALESCE((SELECT a.active \
                FROM dunning_policy_activations a WHERE a.entity_id = r.entity_id \
                ORDER BY a.seq DESC LIMIT 1), FALSE) AS active \
         FROM dunning_policy_revisions r WHERE r.entity_id = $1::uuid \
         ORDER BY r.revision DESC LIMIT 1",
        vec![id(entity_id)],
    )
    .await
}

fn only_a_person(ctx: &ResolvedExecutionContext) -> Result<(), CommandError> {
    require_user_principal(ctx)?;
    require(ctx, cap::ENTITY_MANAGE)
}

async fn lock_policy(tx: &DatabaseTransaction, entity_id: &Uuid) -> Result<(), DbErr> {
    tx.execute(stmt(
        "SELECT pg_advisory_xact_lock(hashtextextended('dunning_policy:' || $1, 0))",
        vec![id(entity_id)],
    ))
    .await?;
    Ok(())
}

/// `receivables.dunning.policy.save` — append a revision. It changes neither
/// whether reminders are on nor any reminder already recorded.
pub async fn save(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    expected_revision: i64,
    policy: Policy,
) -> Result<Execution, CommandError> {
    only_a_person(ctx)?;
    let payload = json!({ "expected_revision": expected_revision, "policy": policy.to_json() });
    let env = envelope(ctx, OP_SAVE, idempotency_key, payload, None);
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let entity_id = inv.envelope.entity_id;
            lock_policy(tx, &entity_id).await?;
            let held = current(tx, &entity_id).await?;
            let held = held.and_then(|p| p["revision"].as_i64()).unwrap_or(0);
            if held != expected_revision {
                return Err(CommandError::version_conflict(KIND, entity_id));
            }
            tx.execute(stmt(
                "INSERT INTO dunning_policy_revisions (entity_id, revision, policy, \
                 created_command_id, created_by_kind, created_by_id) \
                 VALUES ($1::uuid, $2, $3::jsonb, $4::uuid, $5, $6::uuid)",
                vec![
                    id(&entity_id),
                    (held as i32 + 1).into(),
                    policy.to_json().to_string().into(),
                    id(&inv.command_id),
                    inv.context.principal().kind_str().into(),
                    inv.context.principal().id().to_string().into(),
                ],
            ))
            .await?;
            let (ids, effects) = changed(KIND, EFFECT, format!("{entity_id}:{}", held + 1));
            Ok(uow::succeeded(
                json!({ "revision": held + 1 }),
                ids,
                effects,
            ))
        })
    })
    .await
}

/// `receivables.dunning.policy.activate` and `.deactivate`.
pub async fn switch(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    active: bool,
) -> Result<Execution, CommandError> {
    only_a_person(ctx)?;
    if active {
        outbound::ready()?;
    }
    let operation = if active { OP_ACTIVATE } else { OP_DEACTIVATE };
    let env = envelope(ctx, operation, idempotency_key, json!({}), None);
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let entity_id = inv.envelope.entity_id;
            lock_policy(tx, &entity_id).await?;
            if current(tx, &entity_id).await?.is_none() {
                return Err(CommandError::forbidden("dunning_policy_missing"));
            }
            tx.execute(stmt(
                "INSERT INTO dunning_policy_activations \
                 (entity_id, active, command_id, created_by_kind, created_by_id) \
                 VALUES ($1::uuid, $2, $3::uuid, $4, $5::uuid)",
                vec![
                    id(&entity_id),
                    active.into(),
                    id(&inv.command_id),
                    inv.context.principal().kind_str().into(),
                    inv.context.principal().id().to_string().into(),
                ],
            ))
            .await?;
            let (ids, effects) = changed(KIND, EFFECT, entity_id);
            Ok(uow::succeeded(json!({ "active": active }), ids, effects))
        })
    })
    .await
}

/// Open invoices with a step due that is later than any recorded, in the order
/// their documents are locked.
async fn waiting(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    policy: &Policy,
    today: NaiveDate,
    limit: i64,
) -> Result<Vec<(Uuid, Option<i32>)>, DbErr> {
    let offsets: Vec<String> = policy
        .stages
        .iter()
        .map(|s| format!("({})", s.offset_days))
        .collect();
    // The offsets are integers we checked, so they are safe in the text.
    let sql = format!(
        "SELECT w.open_item_id, w.recorded FROM (\
           SELECT o.open_item_id, o.origin_header_id, o.due_date, \
                  (SELECT MAX(n.offset_days) FROM dunning_notices n \
                    WHERE n.open_item_id = o.open_item_id) AS recorded \
           FROM ar_open_items o WHERE o.entity_id = $1::uuid AND o.lifecycle = 'OPEN') w \
         WHERE EXISTS (SELECT 1 FROM (VALUES {}) s(days) \
                       WHERE w.due_date + s.days <= $2::date \
                         AND s.days > COALESCE(w.recorded, -100000)) \
         ORDER BY w.origin_header_id, w.open_item_id LIMIT $3",
        offsets.join(",")
    );
    let found = rows(
        tx,
        &sql,
        vec![id(entity_id), today.to_string().into(), limit.into()],
    )
    .await?;
    Ok(found
        .iter()
        .filter_map(|r| {
            let item = Uuid::parse_str(text(r, "open_item_id")?).ok()?;
            Some((item, r["recorded"].as_i64().map(|v| v as i32)))
        })
        .collect())
}

async fn has_email(tx: &DatabaseTransaction, party_id: &Uuid) -> Result<bool, DbErr> {
    let found = row(
        tx,
        "SELECT 1 AS ok FROM party_contact_channels \
         WHERE party_id = $1::uuid AND channel = 'EMAIL' LIMIT 1",
        vec![id(party_id)],
    )
    .await?;
    Ok(found.is_some())
}

/// Decide and record one invoice. Returns whether an email was queued.
async fn handle(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    policy: &Policy,
    revision: i32,
    open_item_id: &Uuid,
    recorded: Option<i32>,
    today: NaiveDate,
) -> Result<bool, CommandError> {
    let item = reminders::lock(tx, &inv.envelope.entity_id, open_item_id).await?;
    let blocked = preferences::blocked(tx, &item.party_id, Scope::Reminders).await?;
    let has_email = has_email(tx, &item.party_id).await?;
    let chosen = select(policy, &item, blocked, has_email, recorded, today);
    let step = |stage: Stage| Step {
        scheduled: Some((stage.offset_days, revision)),
        tone: stage.tone,
    };
    for (stage, reason) in &chosen.skip {
        reminders::notice(tx, inv, &item, step(*stage), today, Err(*reason)).await?;
    }
    let Some(stage) = chosen.send else {
        return Ok(false);
    };
    // A savepoint: what is wrong with one invoice stops only that one.
    let attempt = tx.begin().await?;
    let queued = reminders::queue(&attempt, inv, &item, step(stage), today, None).await;
    match queued {
        Ok(_) => {
            attempt.commit().await?;
            Ok(true)
        }
        Err(e) if matches!(e.code(), "DEPENDENCY_UNAVAILABLE" | "RETRYABLE_CONFLICT") => Err(e),
        Err(e) => {
            attempt.rollback().await?;
            let reason = format!("send_failed:{}", e.reason());
            reminders::notice(tx, inv, &item, step(stage), today, Err(reason.as_str())).await?;
            Ok(false)
        }
    }
}

/// What a page of the run did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Ran {
    pub handled: usize,
    pub queued: usize,
}

/// `receivables.dunning.run` — one page of today's reminders. The notices it
/// writes are what the next page leaves out, so a page can be repeated.
async fn run_page(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    today: NaiveDate,
    page: i64,
) -> Result<Ran, CommandError> {
    if ctx.channel() != RequestChannel::Worker {
        return Err(CommandError::forbidden("internal_worker_operation"));
    }
    let key = format!("worker:dunning:{}:{today}:{page}", ctx.entity_id());
    let payload = json!({ "as_of": today.to_string(), "page": page });
    let env = envelope(ctx, OP_RUN, &key, payload, None);
    let done = uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let entity_id = inv.envelope.entity_id;
            let mut ran = Ran::default();
            // Read again here: it may have been turned off since the lane looked.
            let held = current(tx, &entity_id).await?;
            if let Some(held) = held.filter(|h| h["active"] == json!(true)) {
                let policy = Policy::parse(&held["policy"])?;
                let revision = held["revision"].as_i64().unwrap_or(1) as i32;
                for (item, recorded) in waiting(tx, &entity_id, &policy, today, PAGE).await? {
                    let queued =
                        handle(tx, &inv, &policy, revision, &item, recorded, today).await?;
                    ran.handled += 1;
                    ran.queued += usize::from(queued);
                }
            }
            let (ids, effects) =
                changed("dunning_run", "PAYMENT_REMINDER", format!("{today}:{page}"));
            Ok(uow::succeeded(
                json!({ "handled": ran.handled, "queued": ran.queued }),
                ids,
                effects,
            ))
        })
    })
    .await?;
    let (Execution::Committed { receipt, .. } | Execution::Replay { receipt, .. }) = &done;
    let count = |key: &str| {
        let result = receipt.result.as_ref();
        result.and_then(|r| r[key].as_u64()).unwrap_or(0) as usize
    };
    Ok(Ran {
        handled: count("handled"),
        queued: count("queued"),
    })
}

/// Whether there is anything to do now, and which page comes next.
async fn due_now(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
) -> Result<Option<(NaiveDate, i64)>, CommandError> {
    let target = open_routing_target(registry, ctx.route()).await?;
    let owned = ctx.clone();
    routing::with_tenant_connection(registry, target, move |tx| {
        Box::pin(async move {
            verify_execution_binding(tx, &owned).await?;
            let entity_id = owned.entity_id();
            let Some(held) = current(tx, &entity_id).await? else {
                return Ok(None);
            };
            if held["active"] != json!(true) {
                return Ok(None);
            }
            let policy = Policy::parse(&held["policy"])?;
            let clock = coming_up::clock(tx, &owned).await?;
            let now = row(
                tx,
                "SELECT EXTRACT(HOUR FROM NOW() AT TIME ZONE $1)::int AS hour",
                vec![clock.timezone.clone().into()],
            )
            .await?;
            let hour = now.and_then(|n| n["hour"].as_u64()).unwrap_or(0);
            if hour < u64::from(policy.send_hour) {
                return Ok(None);
            }
            let next = waiting(tx, &entity_id, &policy, clock.today, 1).await?;
            if next.is_empty() {
                return Ok(None);
            }
            let pages = row(
                tx,
                "SELECT COUNT(DISTINCT created_command_id) AS pages FROM dunning_notices \
                 WHERE entity_id = $1::uuid AND run_date = $2::date AND offset_days IS NOT NULL",
                vec![id(&entity_id), clock.today.to_string().into()],
            )
            .await?;
            let page = pages.and_then(|p| p["pages"].as_i64()).unwrap_or(0);
            Ok(Some((clock.today, page)))
        })
    })
    .await
}

/// One worker pass for an entity: every page that is due now. It does nothing
/// while mail cannot be sent, so no step is used up unsent.
pub async fn run_due(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    stop: &std::sync::atomic::AtomicBool,
) -> Result<Ran, CommandError> {
    let mut all = Ran::default();
    if outbound::ready().is_err() {
        return Ok(all);
    }
    while !stop.load(std::sync::atomic::Ordering::Relaxed) {
        let Some((today, page)) = due_now(registry, ctx).await? else {
            break;
        };
        let ran = run_page(registry, ctx, today, page).await?;
        if ran.handled == 0 {
            break;
        }
        all.handled += ran.handled;
        all.queued += ran.queued;
    }
    Ok(all)
}

/// Who `policy` would write to today, without writing to anyone.
pub async fn preview(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    policy: &Policy,
) -> Result<Value, CommandError> {
    let entity_id = ctx.entity_id();
    let today = coming_up::clock(tx, ctx).await?.today;
    let mut found = waiting(tx, &entity_id, policy, today, PAGE + 1).await?;
    let more = found.len() as i64 > PAGE;
    found.truncate(PAGE as usize);
    let mut items = Vec::new();
    for (open_item_id, recorded) in found {
        let Some(item) = reminders::read(tx, &entity_id, &open_item_id).await? else {
            continue;
        };
        let blocked = preferences::blocked(tx, &item.party_id, Scope::Reminders).await?;
        let has_email = has_email(tx, &item.party_id).await?;
        let chosen = select(policy, &item, blocked, has_email, recorded, today);
        let named = row(
            tx,
            "SELECT h.document_number, p.display_name AS party_name \
             FROM commercial_headers_v2 h JOIN parties p USING (party_id) \
             WHERE h.header_id = $1::uuid",
            vec![id(&item.header_id)],
        )
        .await?
        .unwrap_or_default();
        items.push(json!({
            "open_item_id": open_item_id, "header_id": item.header_id,
            "document_number": named["document_number"], "party_id": item.party_id,
            "party_name": named["party_name"], "currency": item.currency,
            "open_amount": crate::render::format_money(&item.open_amount),
            "due_date": item.due_date.to_string(),
            "send": chosen.send.map(|s| json!({
                "offset_days": s.offset_days, "tone": s.tone.as_str(),
            })),
            "skip_reason": chosen.skip.last().map(|(_, reason)| reason)
                .filter(|_| chosen.send.is_none()),
        }));
    }
    Ok(json!({ "today": today.to_string(), "items": items, "has_more": more }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Days;
    use proptest::prelude::*;

    fn tone() -> impl Strategy<Value = Tone> {
        prop_oneof![Just(Tone::Friendly), Just(Tone::Firm), Just(Tone::Final)]
    }

    proptest! {
        #![proptest_config(ProptestConfig { cases: 1024, ..ProptestConfig::default() })]

        /// Property 10: stage selection. Validates: Requirements 4.3, 4.4, 4.5.
        #[test]
        fn property_10_at_most_the_latest_step(
            stages in proptest::collection::btree_map(-60i32..=365, tone(), 1..=6),
            late in -70i64..400, later in 0u64..400, amount in 0i64..50_000, minimum in 0i64..50_000,
            flags in any::<[bool; 4]>(), promised in proptest::option::of(-5i64..5),
            recorded in proptest::option::of(-60i32..=365),
        ) {
            let [open, disputed, blocked, has_email] = flags;
            let today = NaiveDate::from_ymd_opt(2026, 12, 25).unwrap();
            let day = |n: i64| today + chrono::Duration::days(n);
            let policy = Policy {
                stages: stages.iter()
                    .map(|(d, tone)| Stage { offset_days: *d, tone: *tone }).collect(),
                minimum_open_amount: Decimal::new(minimum, 4), send_hour: 10,
            };
            let item = Item {
                open_item_id: Uuid::nil(), header_id: Uuid::nil(), party_id: Uuid::nil(),
                open_amount: Decimal::new(amount, 4), currency: "INR".into(), due_date: day(-late),
                open, disputed, promised_date: promised.map(day),
            };
            let due: Vec<i32> = policy.stages.iter().map(|s| s.offset_days)
                .filter(|d| i64::from(*d) <= late && recorded.is_none_or(|r| *d > r)).collect();
            let got = select(&policy, &item, blocked, has_email, recorded, today);
            let may = open && amount > minimum && !disputed && !blocked && has_email
                && promised.is_none_or(|p| p < 0);
            prop_assert_eq!(
                got.send.map(|s| s.offset_days),
                due.last().copied().filter(|_| may)
            );
            let mut seen: Vec<i32> = got.skip.iter().map(|(s, _)| s.offset_days).collect();
            seen.extend(got.send.map(|s| s.offset_days));
            prop_assert_eq!(&seen, if open { &due[..] } else { &[][..] });
            for (stage, reason) in &got.skip {
                prop_assert_eq!(
                    *reason == "superseded", Some(&stage.offset_days) != due.last()
                );
            }
            // Once recorded, a step is never chosen again, however late it gets.
            if let Some(last) = seen.last() {
                let on = today.checked_add_days(Days::new(later)).unwrap();
                let again = select(&policy, &item, blocked, has_email, Some(*last), on);
                prop_assert!(again.send.is_none_or(|s| s.offset_days > *last));
                prop_assert!(again.skip.iter().all(|(s, _)| s.offset_days > *last));
            }
        }
    }

    #[test]
    fn a_policy_reads_back_as_it_was_saved() {
        let suggested = Policy::suggested();
        assert_eq!(Policy::parse(&suggested.to_json()).unwrap(), suggested);
        for (field, value) in [
            ("stages", json!([])),
            ("stages", json!([{"offset_days": 400, "tone": "FIRM"}])),
            ("stages", json!([{"offset_days": 1, "tone": "RUDE"}])),
            (
                "stages",
                json!([{"offset_days": 7, "tone": "FIRM"}, {"offset_days": 1, "tone": "FIRM"}]),
            ),
            ("minimum_open_amount", json!("-1")),
            ("minimum_open_amount", json!(1.5)),
            ("send_hour", json!(24)),
        ] {
            let mut raw = suggested.to_json();
            raw[field] = value;
            assert!(Policy::parse(&raw).is_err(), "{raw}");
        }
    }
}
