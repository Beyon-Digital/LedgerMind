//! The daily sweep (Phase 2c-7, requirement 4.3).
//!
//! Once a day, at the hour its trigger names, `dispatch_due` queues one
//! `agent.run` job for the sweep. When the lane claims it, the decision whether
//! there is anything to say is made here, from the books, before any run or
//! model turn exists:
//!
//!   * [`precheck`] counts the open items past their due date on each side and
//!     sums what is owed per currency, with the person the trigger acts as and
//!     the sweep's `ledger:read` scope. Nothing overdue: the job completes
//!     (`nothing_due`) and that completed job is the day's marker; no run and no
//!     work item exist.
//!   * Otherwise the lane starts the run (a read-only briefing in words, see
//!     `dispatch`) and raises ONE review work item, built by [`work_item`] from
//!     the precheck's figures alone. No model text ever enters it: the figures
//!     are the books' own, rendered exactly, and the briefing is a click away in
//!     the conversation the item links to.
//!
//! The work item is a system write by the worker, not an AI write: the model has
//! no tool that reaches it and the run it accompanies writes nothing.

use chrono::{DateTime, NaiveDate, NaiveTime, Utc};
use serde_json::{json, Map, Value};
use uuid::Uuid;

use crate::db::DbRegistry;
use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::context::{error as vocab, AccountingDate};
use crate::finance::reporting::sme::{self, OverdueSummary, ReportSide};
use crate::finance::workflow::service as workflow;
use crate::finance::workflow::types::NewWorkItem;
use crate::render::format_money;

/// The work item's type, queue and title key. Fixed: nothing a model or a
/// document says reaches them.
pub const ITEM_TYPE: &str = "ai.daily_sweep";
pub const QUEUE: &str = "review";
pub const TITLE_KEY: &str = "ai.sweep.ready";
/// Default priority of a review item (the work item table's own default).
const PRIORITY: i32 = 50;

/// Why the precheck or the work item write could not be done.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SweepError {
    /// The person the trigger acts as may not read the aging figures.
    Forbidden(String),
    /// A dependency failed; the job is retried.
    Unavailable(String),
}

impl std::fmt::Display for SweepError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Forbidden(why) => write!(f, "forbidden:{why}"),
            Self::Unavailable(why) => write!(f, "unavailable:{why}"),
        }
    }
}

/// What is overdue on each side as of the briefing day.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Exceptions {
    pub receivables: OverdueSummary,
    pub payables: OverdueSummary,
}

impl Exceptions {
    /// Nothing is overdue anywhere: there is nothing to brief.
    pub fn is_empty(&self) -> bool {
        self.receivables.items == 0 && self.payables.items == 0
    }
}

/// A refused read means the person may not read the figures; anything else is
/// a dependency to retry.
fn read_error(e: sme::SmeReportError) -> SweepError {
    let why = format!("{}:{}", e.code(), e.reason());
    if e.code() == vocab::FORBIDDEN {
        SweepError::Forbidden(why)
    } else {
        SweepError::Unavailable(why)
    }
}

/// Count and sum what is overdue as of `date`, receivables then payables, with
/// the aging reports' own fold. `ctx` is the run-as person's resolved context.
pub async fn precheck(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    date: NaiveDate,
) -> Result<Exceptions, SweepError> {
    let as_of = AccountingDate::from_naive(date);
    let receivables = sme::overdue_summary(registry, ctx, ReportSide::Receivable, as_of)
        .await
        .map_err(read_error)?;
    let payables = sme::overdue_summary(registry, ctx, ReportSide::Payable, as_of)
        .await
        .map_err(read_error)?;
    Ok(Exceptions {
        receivables,
        payables,
    })
}

/// The job's result when nothing is overdue: the day's marker.
pub fn nothing_due_result(date: NaiveDate) -> Value {
    json!({"nothing_due": true, "date": date.to_string()})
}

/// One review item per automation per UTC day, however often the job is
/// retried or reclaimed. Also the command's idempotency key.
pub fn dedupe_key(automation_id: Uuid, date: NaiveDate) -> String {
    format!("ai-sweep:{automation_id}:{date}")
}

/// The end of the briefing's UTC day, when the review item falls due.
pub fn due_at(date: NaiveDate) -> DateTime<Utc> {
    let end = NaiveTime::from_hms_opt(23, 59, 59).expect("a valid time of day");
    date.and_time(end).and_utc()
}

fn side_json(side: &OverdueSummary) -> Value {
    let totals: Map<String, Value> = side
        .totals
        .iter()
        .map(|(currency, total)| (currency.clone(), Value::String(format_money(total))))
        .collect();
    json!({"count": side.items, "totals": totals})
}

/// The review item for a day with something overdue. Every field is fixed or
/// comes from the precheck: totals are exact four-digit strings per currency,
/// counts are integers, and the conversation id links to the run's briefing.
pub fn work_item(
    automation_id: Uuid,
    date: NaiveDate,
    exceptions: &Exceptions,
    conversation_id: Uuid,
) -> NewWorkItem {
    NewWorkItem {
        item_type: ITEM_TYPE.to_string(),
        book_id: None,
        source_kind: None,
        source_id: None,
        source_version: None,
        title_key: TITLE_KEY.to_string(),
        safe_parameters: json!({
            "date": date.to_string(),
            "overdue_receivables": side_json(&exceptions.receivables),
            "overdue_payables": side_json(&exceptions.payables),
            "conversation_id": conversation_id.to_string(),
        }),
        reason_code: None,
        priority: PRIORITY,
        due_at: Some(due_at(date)),
        queue: QUEUE.to_string(),
        available_actions: json!([]),
        blocked_reasons: json!([]),
        evidence_refs: json!([]),
        required: false,
        dedupe_key: dedupe_key(automation_id, date),
    }
}

/// Raise the day's review item under the worker's own context. Idempotent: the
/// dedupe key and the command's idempotency key are both the day's key, so a
/// retried or reclaimed job finds the item it already made.
pub async fn queue_for_review(
    registry: &DbRegistry,
    worker: &ResolvedExecutionContext,
    item: NewWorkItem,
) -> Result<(), SweepError> {
    let key = item.dedupe_key.clone();
    workflow::create_work_item(registry, worker, &key, item)
        .await
        .map(|_| ())
        .map_err(|e| SweepError::Unavailable(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use rust_decimal::Decimal;
    use std::collections::{BTreeMap, BTreeSet};

    fn day() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 11, 19).unwrap()
    }

    fn side(items: i64, totals: &[(&str, &str)]) -> OverdueSummary {
        OverdueSummary {
            items,
            totals: totals
                .iter()
                .map(|(c, t)| (c.to_string(), t.parse::<Decimal>().unwrap()))
                .collect(),
        }
    }

    #[test]
    fn a_day_with_nothing_overdue_is_empty_and_any_overdue_item_is_not() {
        assert!(Exceptions::default().is_empty());
        let ar = Exceptions {
            receivables: side(1, &[("USD", "10")]),
            payables: OverdueSummary::default(),
        };
        let ap = Exceptions {
            receivables: OverdueSummary::default(),
            payables: side(2, &[("EUR", "5")]),
        };
        assert!(!ar.is_empty());
        assert!(!ap.is_empty());
    }

    #[test]
    fn the_item_is_fixed_in_everything_but_the_figures() {
        let automation = Uuid::parse_str("aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa").unwrap();
        let conversation = Uuid::parse_str("bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb").unwrap();
        let exceptions = Exceptions {
            receivables: side(2, &[("USD", "120.5"), ("EUR", "7")]),
            payables: side(1, &[("USD", "200")]),
        };
        let item = work_item(automation, day(), &exceptions, conversation);
        assert_eq!(item.item_type, "ai.daily_sweep");
        assert_eq!(item.queue, "review");
        assert_eq!(item.title_key, "ai.sweep.ready");
        assert_eq!(item.available_actions, json!([]));
        assert!(!item.required);
        assert_eq!(
            item.dedupe_key,
            "ai-sweep:aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa:2026-11-19"
        );
        assert_eq!(
            item.due_at.map(|t| t.to_rfc3339()),
            Some("2026-11-19T23:59:59+00:00".to_string())
        );
        assert_eq!(
            item.safe_parameters,
            json!({
                "date": "2026-11-19",
                "overdue_receivables": {
                    "count": 2,
                    "totals": {"EUR": "7.0000", "USD": "120.5000"},
                },
                "overdue_payables": {"count": 1, "totals": {"USD": "200.0000"}},
                "conversation_id": "bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb",
            })
        );
    }

    #[test]
    fn the_key_names_the_automation_and_the_day_only() {
        let a = Uuid::new_v4();
        let b = Uuid::new_v4();
        let next = day().succ_opt().unwrap();
        assert_eq!(dedupe_key(a, day()), dedupe_key(a, day()));
        assert_ne!(dedupe_key(a, day()), dedupe_key(b, day()));
        assert_ne!(dedupe_key(a, day()), dedupe_key(a, next));
    }

    #[test]
    fn the_nothing_due_marker_names_the_day() {
        assert_eq!(
            nothing_due_result(day()),
            json!({"nothing_due": true, "date": "2026-11-19"})
        );
    }

    #[test]
    fn a_read_refusal_is_forbidden_and_anything_else_is_retried() {
        assert_eq!(
            read_error(sme::SmeReportError::forbidden("capability:party:read")),
            SweepError::Forbidden("FORBIDDEN:capability:party:read".to_string())
        );
        assert!(matches!(
            read_error(sme::SmeReportError::dependency("snapshot_cutoff_decode")),
            SweepError::Unavailable(_)
        ));
    }

    fn arb_groups() -> impl Strategy<Value = Vec<(String, usize, Decimal, i64)>> {
        proptest::collection::vec(
            (
                prop_oneof![Just("USD"), Just("EUR"), Just("INR"), Just("JPY")],
                0usize..2,
                // Residuals are exact four-place decimals, up to the column's range.
                1i64..1_000_000_000_000_000,
                1i64..500,
            )
                .prop_map(|(currency, bucket, mantissa, items)| {
                    (
                        currency.to_string(),
                        bucket,
                        Decimal::new(mantissa, 4),
                        items,
                    )
                }),
            0..12,
        )
    }

    fn summarise(groups: &[(String, usize, Decimal, i64)]) -> OverdueSummary {
        crate::finance::reporting::sme::fold::fold_overdue(groups)
    }

    fn fraction_digits(text: &str) -> usize {
        text.split_once('.').map(|(_, f)| f.len()).unwrap_or(0)
    }

    // Property 4.3b: whatever the aging groups on either side, the review item
    // has exactly the fixed field set; its counts are the sums of the past-due
    // groups' item counts (the not-yet-due bucket is never counted); each
    // currency appears exactly when it has something past due, with the exact
    // decimal sum rendered with four fractional digits; the item is empty-day
    // exactly when both sides have no past-due item; and building it again from
    // the same figures gives the identical item.
    // Validates: Requirements 4.3
    proptest! {
        #![proptest_config(ProptestConfig { cases: 256, failure_persistence: None, ..ProptestConfig::default() })]

        #[test]
        fn the_review_item_carries_exactly_the_past_due_figures_and_nothing_else(
            ar in arb_groups(),
            ap in arb_groups(),
            automation in any::<u128>(),
            conversation in any::<u128>(),
        ) {
            let exceptions = Exceptions {
                receivables: summarise(&ar),
                payables: summarise(&ap),
            };
            let automation = Uuid::from_u128(automation);
            let conversation = Uuid::from_u128(conversation);
            let item = work_item(automation, day(), &exceptions, conversation);

            let params = item.safe_parameters.as_object().expect("an object");
            let keys: BTreeSet<&str> = params.keys().map(String::as_str).collect();
            prop_assert_eq!(
                keys,
                BTreeSet::from(["date", "overdue_receivables", "overdue_payables", "conversation_id"])
            );
            let conversation_text = conversation.to_string();
            prop_assert_eq!(
                params["conversation_id"].as_str(),
                Some(conversation_text.as_str())
            );

            for (name, groups) in [("overdue_receivables", &ar), ("overdue_payables", &ap)] {
                let part = params[name].as_object().expect("an object");
                let part_keys: BTreeSet<&str> = part.keys().map(String::as_str).collect();
                prop_assert_eq!(part_keys, BTreeSet::from(["count", "totals"]));

                let mut expected_count = 0i64;
                let mut expected: BTreeMap<String, Decimal> = BTreeMap::new();
                for (currency, bucket, residual, n) in groups {
                    if *bucket != 0 {
                        expected_count += n;
                        *expected.entry(currency.clone()).or_default() += residual;
                    }
                }
                prop_assert_eq!(part["count"].as_i64(), Some(expected_count));
                let totals = part["totals"].as_object().expect("an object");
                prop_assert_eq!(totals.len(), expected.len());
                for (currency, total) in &expected {
                    let rendered = totals[currency].as_str().expect("a string");
                    prop_assert_eq!(rendered, format_money(total));
                    prop_assert_eq!(fraction_digits(rendered), 4);
                }
            }

            prop_assert_eq!(
                exceptions.is_empty(),
                ar.iter().chain(ap.iter()).all(|(_, bucket, _, _)| *bucket == 0)
            );
            prop_assert_eq!(&item.item_type, ITEM_TYPE);
            prop_assert_eq!(&item.queue, QUEUE);
            prop_assert_eq!(&item.title_key, TITLE_KEY);
            prop_assert_eq!(item.available_actions.clone(), json!([]));
            prop_assert!(!item.required);
            prop_assert_eq!(item.due_at, Some(due_at(day())));
            let again = work_item(automation, day(), &exceptions, conversation);
            prop_assert_eq!(item.safe_parameters, again.safe_parameters);
            prop_assert_eq!(item.dedupe_key, again.dedupe_key);
        }
    }
}
