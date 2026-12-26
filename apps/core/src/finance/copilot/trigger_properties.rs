//! Properties of the trigger configuration (Phase 2c-3, requirements 4.1 to
//! 4.3), kept out of the `enterprise` module because the container suites
//! include that module's source and have no proptest.

use chrono::{DateTime, NaiveDate, TimeZone, Timelike, Utc};
use proptest::prelude::*;
use serde_json::json;
use std::collections::HashSet;
use uuid::Uuid;

use super::enterprise::{
    activation_run_as, handler, next_daily_after, parse_action, trigger_profile, Budget,
    DailySubject, Trigger, Verdict,
};
use crate::copilot::conversations::dispatch;
use crate::copilot::conversations::lane::{parse_input, JobInput};
use crate::copilot::conversations::types::TriggerKind;
use crate::finance::authorization::{capability, Principal};

fn any_trigger() -> impl Strategy<Value = Trigger> {
    prop_oneof![
        Just(Trigger::DocumentRegistered),
        Just(Trigger::BankImportCommitted),
        Just(Trigger::DailySweep),
        Just(Trigger::TaxReturnPrep),
    ]
}

/// A capability set drawn from the two the gate looks at plus others it must
/// ignore.
fn any_caps() -> impl Strategy<Value = HashSet<&'static str>> {
    proptest::collection::hash_set(
        prop_oneof![
            Just(capability::POLICY_MANAGE),
            Just(capability::BILL_DRAFT),
            Just(capability::ENTITY_MANAGE),
            Just(capability::PAYMENT_RELEASE),
            Just(capability::JOURNAL_POST),
            Just(capability::BILL_POST),
            Just(capability::PERIOD_CLOSE),
            Just(capability::AUDIT_READ),
        ],
        0..8,
    )
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 256, failure_persistence: None, ..ProptestConfig::default() })]

    // Property 4.1a: activating a trigger succeeds only for a person holding
    // `policy:manage` (and `bill:draft` for the document trigger, `entity:manage`
    // for the GST return one); the person
    // it will act as is exactly the caller, and no payload field can name
    // anyone else.
    // Validates: Requirements 4.6, 4.1, 4.2, 4.3, 1.7
    #[test]
    fn activation_is_a_persons_with_the_capabilities_and_acts_as_the_caller(
        is_user in any::<bool>(),
        caps in any_caps(),
        trigger in any_trigger(),
        caller in any::<u128>(),
        claimed in any::<u128>(),
    ) {
        let caller = Uuid::from_u128(caller);
        let principal = if is_user {
            Principal::User(caller)
        } else {
            Principal::ServicePrincipal(caller)
        };
        let allowed = is_user
            && caps.contains(capability::POLICY_MANAGE)
            && (trigger != Trigger::DocumentRegistered || caps.contains(capability::BILL_DRAFT))
            && (trigger != Trigger::TaxReturnPrep || caps.contains(capability::ENTITY_MANAGE));
        let out = activation_run_as(&principal, |c| caps.contains(c), trigger);
        prop_assert_eq!(out.is_ok(), allowed);
        if let Ok(run_as) = out {
            prop_assert_eq!(run_as, caller);
        }

        // A payload that tries to name who the trigger acts as is refused
        // whole, never read.
        let mut action = json!({"trigger": trigger.as_str(), "daily_cap": 5});
        action["run_as_user_id"] = json!(Uuid::from_u128(claimed).to_string());
        prop_assert!(parse_action(&action).is_err());
    }

    // Property 4.1b: over any sequence of events across days, caps and
    // lifetime budgets, a day never queues more than its cap, a replayed event
    // never spends budget, the lifetime count never passes `max_runs`, and the
    // trigger is spent exactly when the count reaches `max_runs`.
    // Validates: Requirements 4.6, 4.1, 4.2, 4.3
    #[test]
    fn admissions_never_exceed_either_budget_and_replays_are_free(
        daily_cap in 1i32..=6,
        max_runs in 1i32..=25,
        // (days after the first, event id): small id space so replays happen.
        events in proptest::collection::vec((0u32..4, 0u32..12), 0..80),
    ) {
        let start = NaiveDate::from_ymd_opt(2026, 11, 1).unwrap();
        let mut budget = Budget { max_runs, runs_count: 0, runs_day: None, runs_today: 0, daily_cap };
        let mut seen: HashSet<u32> = HashSet::new();
        let mut spent = false;
        let mut queued_per_day: std::collections::HashMap<NaiveDate, i32> = Default::default();
        let mut day_offset = 0u32;

        for (advance, event) in events {
            day_offset += advance;
            let today = start + chrono::Duration::days(i64::from(day_offset));
            if spent {
                // EXHAUSTED rows are no longer ACTIVE: no event reaches the budget.
                continue;
            }
            let before = budget;
            match budget.judge(today, seen.contains(&event)) {
                Verdict::Duplicate => {
                    prop_assert!(seen.contains(&event));
                    prop_assert_eq!(budget, before);
                }
                Verdict::Admit => {
                    seen.insert(event);
                    budget = budget.admitted(today);
                    *queued_per_day.entry(today).or_default() += 1;
                    spent = budget.spent();
                }
                Verdict::OverDailyCap => {
                    prop_assert_eq!(budget, before);
                    prop_assert!(budget.runs_on(today) >= daily_cap);
                }
                Verdict::Exhausted => prop_assert!(false, "an unspent trigger is never exhausted"),
            }
            prop_assert!(budget.runs_count <= max_runs);
            prop_assert_eq!(spent, budget.runs_count == max_runs);
        }
        for (_, queued) in queued_per_day {
            prop_assert!(queued <= daily_cap);
        }
        prop_assert!(budget.runs_count <= max_runs);
    }

    // Property 4.1c: the next daily moment is always strictly after now, never
    // more than a day away, and exactly on the hour.
    // Validates: Requirements 4.3
    #[test]
    fn the_daily_schedule_lands_on_its_hour_within_a_day(
        secs in 1_577_836_800i64..2_208_988_800i64,
        hour in 0u32..24,
    ) {
        let now: DateTime<Utc> = Utc.timestamp_opt(secs, 0).unwrap();
        let next = next_daily_after(now, hour);
        prop_assert!(next > now);
        prop_assert!(next - now <= chrono::Duration::days(1));
        prop_assert_eq!(next.hour(), hour);
        prop_assert_eq!(next.minute(), 0);
        prop_assert_eq!(next.second(), 0);
    }

    // Property 4.3a: the daily sweep's job is a function of the automation and
    // the UTC day alone. Whatever instant a daily trigger falls due at, every
    // due instant of the same UTC day yields the identical dedupe key and the
    // byte-identical input; another automation or another day yields another
    // key; the input names the automation, the kind and the canonical day and
    // nothing else, and the lane reads the day back exactly.
    // Validates: Requirements 4.3
    #[test]
    fn the_daily_job_depends_only_on_the_automation_and_the_utc_day(
        automation in any::<u128>(),
        other in any::<u128>(),
        secs in 1_577_836_800i64..2_208_988_800i64,
        hour in 0u32..24,
        within in 0i64..86_400,
        trigger in prop_oneof![Just(Trigger::DailySweep), Just(Trigger::TaxReturnPrep)],
    ) {
        let automation = Uuid::from_u128(automation);
        let now: DateTime<Utc> = Utc.timestamp_opt(secs, 0).unwrap();
        let due = next_daily_after(now, hour);
        prop_assert_eq!(due.hour(), hour);
        let subject = DailySubject::of(due);
        prop_assert_eq!(subject.date, due.date_naive());

        // Any other instant of the same UTC day is the same sweep.
        let midnight = due.date_naive().and_hms_opt(0, 0, 0).unwrap().and_utc();
        let same_day = DailySubject::of(midnight + chrono::Duration::seconds(within));
        prop_assert_eq!(same_day, subject);
        prop_assert_eq!(same_day.dedupe_key(automation), subject.dedupe_key(automation));
        prop_assert_eq!(
            same_day.to_input(automation, trigger).to_string(),
            subject.to_input(automation, trigger).to_string()
        );

        // Another automation, or another day, is another sweep.
        let other = Uuid::from_u128(other);
        if other != automation {
            prop_assert_ne!(subject.dedupe_key(other), subject.dedupe_key(automation));
        }
        let tomorrow = DailySubject::of(due + chrono::Duration::days(1));
        prop_assert_ne!(tomorrow.dedupe_key(automation), subject.dedupe_key(automation));

        // The input carries exactly the automation, the kind and the day, and
        // the lane's reader and the subject's own reader agree on the day.
        let input = subject.to_input(automation, trigger);
        prop_assert_eq!(input.as_object().map(|o| o.len()), Some(3));
        prop_assert_eq!(&input["kind"], &json!(trigger.as_str()));
        prop_assert_eq!(
            subject.dedupe_key(automation),
            format!("agent.run:daily:{automation}:{}", subject.date)
        );
        match parse_input(&input) {
            Ok(JobInput::First { automation_id, kind, subject: pinned }) => {
                prop_assert_eq!(automation_id, automation);
                prop_assert_eq!(kind.as_str(), trigger.as_str());
                prop_assert_eq!(DailySubject::parse(&pinned), Some(subject));
            }
            unexpected => prop_assert!(false, "not a first job: {:?}", unexpected),
        }
    }
}

/// The enterprise lane and the conversation lane name triggers, the job and the
/// profile separately (the lane is a standalone include); this keeps them equal.
#[test]
fn the_two_lanes_agree_on_trigger_names_the_job_and_the_profile() {
    assert_eq!(Trigger::ALL.len(), TriggerKind::ALL.len());
    for (lane, run) in Trigger::ALL.iter().zip(TriggerKind::ALL.iter()) {
        assert_eq!(lane.as_str(), run.as_str());
    }
    // A trigger whose runs bind a tool profile binds the one its row records.
    assert_eq!(
        dispatch::kind_profile(TriggerKind::DocumentRegistered),
        Some(trigger_profile(Trigger::DocumentRegistered))
    );
    assert_eq!(
        dispatch::kind_profile(TriggerKind::TaxReturnPrep),
        Some(trigger_profile(Trigger::TaxReturnPrep))
    );
    assert_eq!(
        dispatch::kind_profile(TriggerKind::BankImportCommitted),
        None
    );
    assert_eq!(dispatch::kind_profile(TriggerKind::DailySweep), None);
    assert_eq!(handler::AGENT_RUN, dispatch::AGENT_RUN_HANDLER);
    assert_eq!(handler::VERSION_V1, dispatch::AGENT_RUN_HANDLER_VERSION);
}

/// No AI call can create, activate, suspend or cancel a trigger: the prefix
/// exclusion that already covers automations covers these too.
#[test]
fn ai_calls_cannot_touch_automations_so_not_triggers() {
    for tail in [
        "register", "activate", "suspend", "disable", "cancel", "import",
    ] {
        let op = format!("agent.automation.{tail}");
        assert!(super::act_gate::excluded_reason(&op).is_some(), "{op}");
    }
}
