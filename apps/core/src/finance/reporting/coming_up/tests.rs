use std::collections::{BTreeMap, BTreeSet};

use chrono::{Datelike, Duration, Months, NaiveDate};
use proptest::prelude::*;
use rust_decimal::Decimal;
use uuid::Uuid;

use super::*;
use crate::render::format_money;

fn date(y: i32, m: u32, d: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, d).unwrap()
}

fn window(today: NaiveDate, days: i64) -> Window {
    Window { today, days }
}

fn id(n: u128) -> Uuid {
    Uuid::from_u128(n)
}

fn due(n: u128, offset: i64, today: NaiveDate, bill: bool) -> DueRow {
    DueRow {
        open_item_id: id(n),
        header_id: id(n + 1_000_000),
        bill_id: bill.then(|| id(n + 2_000_000)),
        party: format!("Party {n}"),
        number: format!("INV-{n}"),
        currency: "INR".to_string(),
        open_amount: Decimal::new(n as i64 * 1_250 + 1, 4),
        due_date: today + Duration::days(offset),
    }
}

// ---------------------------------------------------------------------------
// Property 16
// ---------------------------------------------------------------------------

fn today_strategy() -> impl Strategy<Value = NaiveDate> {
    (2026i32..2030, 1u32..=12, 1u32..=28).prop_map(|(y, m, d)| date(y, m, d))
}

fn bill_strategy() -> impl Strategy<Value = (u128, i64, usize)> {
    (0u128..5, -135i64..45, 0usize..7)
}

const LIFECYCLES: [&str; 7] = [
    "RECEIVED",
    "SUBMITTED",
    "APPROVED",
    "REJECTED",
    "POSTED",
    "CANCELLED",
    "DUPLICATE",
];

/// The expected-bill rule, written independently of the implementation: calendar
/// months by `chrono::Months`, one latest bill day per month, the median of
/// three.
fn expected_party_oracle(bills: &[BillRow], today: NaiveDate, party: Uuid) -> Option<NaiveDate> {
    let counted: Vec<&BillRow> = bills
        .iter()
        .filter(|b| b.party_id == party)
        .filter(|b| b.lifecycle != "CANCELLED" && b.lifecycle != "DUPLICATE")
        .collect();
    let first_of_month = today.with_day(1).unwrap();
    let in_month = |anchor: NaiveDate, b: &&BillRow| {
        b.vendor_invoice_date.year() == anchor.year()
            && b.vendor_invoice_date.month() == anchor.month()
    };
    if counted.iter().any(|b| in_month(first_of_month, b)) {
        return None;
    }
    let mut days = Vec::new();
    for back in 1..=3u32 {
        let anchor = first_of_month - Months::new(back);
        let latest = counted
            .iter()
            .filter(|b| in_month(anchor, b))
            .map(|b| b.vendor_invoice_date.day())
            .max()?;
        days.push(latest);
    }
    days.sort_unstable();
    let median = days[1];
    if today.day() <= median {
        return None;
    }
    NaiveDate::from_ymd_opt(today.year(), today.month(), median)
}

// Property 16: coming-up rules. For generated open items, approvals and
// proposals, periods, bill histories (every lifecycle, posted and unposted) and
// import histories at a generated date and window, the pure source functions
// return exactly the items whose date is at most today + N, with overdue
// flagged on exactly those before today; the expected-bill rule fires exactly on
// the three-month pattern and is suppressed by any bill of the current month
// (whatever its lifecycle except cancelled or duplicate, and even one dated
// later in the month); the bank rule fires exactly on an account with no
// committed import within 35 days; and the merged output is ordered by
// (date, kind, id) whatever order the items arrive in.
// Validates: Requirements 4.1, 4.2, 4.4
proptest! {
    #![proptest_config(ProptestConfig { cases: 512, failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    fn coming_up_rules_follow_the_dates(
        today in today_strategy(),
        days in 1i64..=90,
        receivables in prop::collection::vec(-400i64..400, 0..8),
        payables in prop::collection::vec((-400i64..400, any::<bool>()), 0..8),
        lapsing in prop::collection::vec((0usize..4, -3i64..120), 0..8),
        periods in prop::collection::vec((-70i64..70, 1i64..70), 0..4),
        bills in prop::collection::vec(bill_strategy(), 0..24),
        accounts in prop::collection::vec(prop::option::of(-120i64..3), 0..6),
        shuffle in any::<u64>(),
    ) {
        let w = window(today, days);
        let last = today + Duration::days(days);

        // Receivables and payables due.
        let rows: Vec<DueRow> = receivables.iter().enumerate()
            .map(|(i, off)| due(i as u128 + 1, *off, today, false)).collect();
        let got = receivables_due(&rows, &w);
        let want: BTreeSet<String> = rows.iter().filter(|r| r.due_date <= last)
            .map(|r| r.open_item_id.to_string()).collect();
        prop_assert_eq!(got.iter().map(|i| i.id.clone()).collect::<BTreeSet<_>>(), want);
        for item in &got {
            let row = rows.iter().find(|r| r.open_item_id.to_string() == item.id).unwrap();
            prop_assert_eq!(item.date, row.due_date);
            prop_assert_eq!(item.overdue, row.due_date < today);
            prop_assert_eq!(item.amount.clone(), Some(format_money(&row.open_amount)));
            prop_assert_eq!(item.kind, KIND_RECEIVABLE_DUE);
            prop_assert_eq!(item.record.as_ref().map(|r| r.kind.as_str()), Some("invoice"));
            prop_assert_eq!(item.record.as_ref().map(|r| r.id.clone()), Some(row.header_id.to_string()));
            prop_assert!(item.when_words.starts_with("Overdue") == item.overdue, "{}", item.when_words);
        }
        let rows: Vec<DueRow> = payables.iter().enumerate()
            .map(|(i, (off, bill))| due(i as u128 + 100, *off, today, *bill)).collect();
        let got = payables_due(&rows, &w);
        let want: BTreeSet<String> = rows.iter().filter(|r| r.due_date <= last)
            .map(|r| r.open_item_id.to_string()).collect();
        prop_assert_eq!(got.iter().map(|i| i.id.clone()).collect::<BTreeSet<_>>(), want);
        for item in &got {
            let row = rows.iter().find(|r| r.open_item_id.to_string() == item.id).unwrap();
            prop_assert_eq!(item.overdue, row.due_date < today);
            // A bill is opened and given to Copilot only when one registered it.
            prop_assert_eq!(item.record.as_ref().map(|r| r.id.clone()), row.bill_id.map(|b| b.to_string()));
            prop_assert_eq!(item.open.is_some(), row.bill_id.is_some());
        }

        // Approvals and proposals that lapse.
        let kinds = [NeedKind::Approval, NeedKind::ChatProposal, NeedKind::TriggerRun, NeedKind::WorkItem];
        let expiring: Vec<Expiring> = lapsing.iter().enumerate().map(|(i, (k, off))| Expiring {
            kind: kinds[*k],
            id: format!("e{i}"),
            title: format!("Title {i}"),
            detail: (i % 2 == 0).then(|| format!("Detail {i}")),
            expires_on: today + Duration::days(*off),
            amount: None,
            currency: None,
            open: None,
            record: None,
        }).collect();
        let approvals = approvals_expiring(&expiring, &w);
        let proposals = proposals_expiring(&expiring, &w);
        let in_window = |e: &&Expiring| e.expires_on <= last;
        prop_assert_eq!(
            approvals.iter().map(|i| i.id.clone()).collect::<BTreeSet<_>>(),
            expiring.iter().filter(|e| e.kind == NeedKind::Approval).filter(in_window).map(|e| e.id.clone()).collect::<BTreeSet<_>>()
        );
        prop_assert_eq!(
            proposals.iter().map(|i| i.id.clone()).collect::<BTreeSet<_>>(),
            expiring.iter().filter(|e| matches!(e.kind, NeedKind::ChatProposal | NeedKind::TriggerRun)).filter(in_window).map(|e| e.id.clone()).collect::<BTreeSet<_>>()
        );

        // Period end: the last day of the open period that contains today.
        let period_rows: Vec<PeriodRow> = periods.iter().enumerate().map(|(i, (start, len))| PeriodRow {
            period_id: id(i as u128 + 500),
            name: format!("Period {i}"),
            start_date: today + Duration::days(*start),
            end_date: today + Duration::days(*start + *len),
        }).collect();
        let got = period_end(&period_rows, &w);
        let want: BTreeSet<String> = period_rows.iter()
            .filter(|p| p.start_date <= today && today < p.end_date)
            .filter(|p| p.end_date - Duration::days(1) <= last)
            .map(|p| p.period_id.to_string()).collect();
        prop_assert_eq!(got.iter().map(|i| i.id.clone()).collect::<BTreeSet<_>>(), want);
        for item in &got {
            let p = period_rows.iter().find(|p| p.period_id.to_string() == item.id).unwrap();
            prop_assert_eq!(item.date, p.end_date - Duration::days(1));
            prop_assert!(!item.overdue);
        }

        // Expected supplier bills.
        let bill_rows: Vec<BillRow> = bills.iter().map(|(party, off, life)| BillRow {
            party_id: id(*party + 900),
            party: format!("Supplier {party}"),
            vendor_invoice_date: today + Duration::days(*off),
            lifecycle: LIFECYCLES[*life].to_string(),
        }).collect();
        let got = expected_supplier_bills(&bill_rows, &w);
        let parties: BTreeSet<Uuid> = bill_rows.iter().map(|b| b.party_id).collect();
        let mut want: BTreeMap<String, NaiveDate> = BTreeMap::new();
        for party in parties {
            if let Some(on) = expected_party_oracle(&bill_rows, today, party) {
                want.insert(party.to_string(), on);
            }
        }
        prop_assert_eq!(
            got.iter().map(|i| (i.id.clone(), i.date)).collect::<BTreeMap<_, _>>(),
            want
        );
        for item in &got {
            prop_assert_eq!(item.offer, Some(OFFER_HAND_COPILOT_DOCUMENT));
            prop_assert!(item.overdue, "an expected bill is dated before today");
            prop_assert!(item.why.ends_with('.') && item.why.matches(". ").count() == 0, "{}", item.why);
        }

        // Expected bank statements.
        let bank_rows: Vec<BankAccountRow> = accounts.iter().enumerate().map(|(i, last_on)| BankAccountRow {
            bank_account_id: id(i as u128 + 700),
            name: format!("Account {i}"),
            last_committed_on: last_on.map(|off| today + Duration::days(off)),
        }).collect();
        let got = expected_bank_statements(&bank_rows, &w);
        let want: BTreeSet<String> = bank_rows.iter()
            .filter(|a| match a.last_committed_on {
                None => true,
                Some(on) => (today - on).num_days() > STALE_STATEMENT_DAYS,
            })
            .map(|a| a.bank_account_id.to_string()).collect();
        prop_assert_eq!(got.iter().map(|i| i.id.clone()).collect::<BTreeSet<_>>(), want);
        for item in &got {
            prop_assert!(item.date <= today, "dated no later than today");
            prop_assert_eq!(item.offer, Some(OFFER_HAND_COPILOT_DOCUMENT));
        }

        // The merged output is ordered (date, kind, id), whatever the arrival order.
        let mut everything: Vec<ComingItem> = Vec::new();
        everything.extend(receivables_due(&rows_for_order(today), &w));
        everything.extend(approvals);
        everything.extend(proposals);
        everything.extend(period_end(&period_rows, &w));
        everything.extend(expected_supplier_bills(&bill_rows, &w));
        everything.extend(expected_bank_statements(&bank_rows, &w));
        let mut rotated = everything.clone();
        if !rotated.is_empty() {
            let by = (shuffle as usize) % rotated.len();
            rotated.rotate_left(by);
            rotated.reverse();
        }
        let ordered = assemble(everything);
        prop_assert_eq!(&ordered, &assemble(rotated));
        for pair in ordered.windows(2) {
            prop_assert!(
                (pair[0].date, pair[0].kind, pair[0].id.as_str()) <= (pair[1].date, pair[1].kind, pair[1].id.as_str()),
                "{:?} before {:?}", pair[0].key, pair[1].key
            );
        }
        let keys: BTreeSet<&str> = ordered.iter().map(|i| i.key.as_str()).collect();
        prop_assert_eq!(keys.len(), ordered.len(), "keys are unique");
    }
}

/// Rows with colliding dates, so the order tie-breaks on kind and id.
fn rows_for_order(today: NaiveDate) -> Vec<DueRow> {
    (0..4)
        .map(|n| due(n + 40, (n % 2) as i64, today, false))
        .collect()
}

// ---------------------------------------------------------------------------
// Examples
// ---------------------------------------------------------------------------

#[test]
fn when_is_said_in_words() {
    let today = date(2026, 11, 20);
    let say = |off: i64, expected: bool| when_words(today + Duration::days(off), today, expected);
    assert_eq!(say(0, false), "Today");
    assert_eq!(say(1, false), "Tomorrow");
    assert_eq!(say(5, false), "In 5 days");
    assert_eq!(say(-1, false), "Overdue by 1 day");
    assert_eq!(say(-3, false), "Overdue by 3 days");
    assert_eq!(say(0, true), "Expected today");
    assert_eq!(say(-1, true), "Expected 1 day ago");
    assert_eq!(say(-9, true), "Expected 9 days ago");
    assert_eq!(say(2, true), "Expected in 2 days");
}

#[test]
fn a_period_is_half_open_so_its_last_day_is_the_day_before_its_end() {
    let today = date(2026, 11, 20);
    let november = PeriodRow {
        period_id: id(1),
        name: "November 2026".into(),
        start_date: date(2026, 11, 1),
        end_date: date(2026, 12, 1),
    };
    let items = period_end(std::slice::from_ref(&november), &window(today, 14));
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].date, date(2026, 11, 30));
    assert_eq!(items[0].title, "November 2026 ends");
    assert_eq!(items[0].when_words, "In 10 days");
    // On its own last day it is still open and still listed; the day after it
    // is the next period's.
    assert_eq!(
        period_end(
            std::slice::from_ref(&november),
            &window(date(2026, 11, 30), 1)
        )
        .len(),
        1
    );
    assert!(period_end(
        std::slice::from_ref(&november),
        &window(date(2026, 12, 1), 14)
    )
    .is_empty());
    // Out of the window: not listed.
    assert!(period_end(
        std::slice::from_ref(&november),
        &window(date(2026, 11, 2), 14)
    )
    .is_empty());
}

fn bill(party: u128, on: NaiveDate, lifecycle: &str) -> BillRow {
    BillRow {
        party_id: id(party),
        party: format!("Supplier {party}"),
        vendor_invoice_date: on,
        lifecycle: lifecycle.to_string(),
    }
}

#[test]
fn an_expected_bill_is_dated_on_the_median_day_of_the_latest_bills() {
    // Latest bills on the 31st, 28th and 30th: the median day is the 30th, and
    // the item appears only once today is past it, dated on it.
    let history = vec![
        bill(1, date(2026, 7, 31), "POSTED"),
        bill(1, date(2026, 6, 28), "POSTED"),
        bill(1, date(2026, 5, 30), "RECEIVED"),
        // Earlier bills of a month do not move its latest day.
        bill(1, date(2026, 5, 2), "POSTED"),
    ];
    assert!(expected_supplier_bills(&history, &window(date(2026, 8, 30), 14)).is_empty());
    let items = expected_supplier_bills(&history, &window(date(2026, 8, 31), 14));
    assert_eq!(items.len(), 1, "{items:?}");
    assert_eq!(items[0].date, date(2026, 8, 30));

    // The pattern needs each of the three previous months; a gap breaks it.
    let gap = vec![
        bill(2, date(2026, 10, 3), "POSTED"),
        bill(2, date(2026, 8, 3), "POSTED"),
        bill(2, date(2026, 7, 3), "POSTED"),
    ];
    assert!(expected_supplier_bills(&gap, &window(date(2026, 11, 20), 14)).is_empty());
}

#[test]
fn a_bill_of_the_current_month_in_any_counted_lifecycle_suppresses_the_item() {
    let today = date(2026, 11, 20);
    let base = vec![
        bill(3, date(2026, 10, 5), "POSTED"),
        bill(3, date(2026, 9, 5), "POSTED"),
        bill(3, date(2026, 8, 5), "POSTED"),
    ];
    let fires = expected_supplier_bills(&base, &window(today, 14));
    assert_eq!(fires.len(), 1);
    assert_eq!(fires[0].date, date(2026, 11, 5));
    assert_eq!(fires[0].when_words, "Expected 15 days ago");
    for lifecycle in ["RECEIVED", "SUBMITTED", "APPROVED", "REJECTED", "POSTED"] {
        let mut with = base.clone();
        with.push(bill(3, date(2026, 11, 2), lifecycle));
        assert!(
            expected_supplier_bills(&with, &window(today, 14)).is_empty(),
            "{lifecycle}"
        );
    }
    // A bill dated later in the month already is this month's.
    let mut later = base.clone();
    later.push(bill(3, date(2026, 11, 28), "RECEIVED"));
    assert!(expected_supplier_bills(&later, &window(today, 14)).is_empty());
    // A cancelled or duplicate one is not a received bill, in any month.
    for lifecycle in ["CANCELLED", "DUPLICATE"] {
        let mut with = base.clone();
        with.push(bill(3, date(2026, 11, 2), lifecycle));
        assert_eq!(expected_supplier_bills(&with, &window(today, 14)).len(), 1);
        let mut gone = base.clone();
        gone[1].lifecycle = lifecycle.to_string();
        assert!(expected_supplier_bills(&gone, &window(today, 14)).is_empty());
    }
    // Not until today's day is past the median day.
    assert!(expected_supplier_bills(&base, &window(date(2026, 11, 5), 14)).is_empty());
    assert_eq!(
        expected_supplier_bills(&base, &window(date(2026, 11, 6), 14)).len(),
        1
    );
}

#[test]
fn the_three_months_wrap_the_year() {
    let today = date(2027, 1, 20);
    let history = vec![
        bill(4, date(2026, 12, 10), "POSTED"),
        bill(4, date(2026, 11, 10), "POSTED"),
        bill(4, date(2026, 10, 10), "POSTED"),
    ];
    let items = expected_supplier_bills(&history, &window(today, 14));
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].date, date(2027, 1, 10));
    assert_eq!(bill_history_start(today), date(2026, 10, 1));
    assert_eq!(bill_history_end(today), date(2027, 1, 31));
    assert_eq!(bill_history_end(date(2028, 2, 3)), date(2028, 2, 29));
    assert_eq!(bill_history_start(date(2026, 3, 9)), date(2025, 12, 1));
}

#[test]
fn a_bank_statement_is_expected_after_thirty_five_days_and_says_since_when() {
    let today = date(2026, 11, 20);
    let account = |last: Option<NaiveDate>| BankAccountRow {
        bank_account_id: id(9),
        name: "Current account".into(),
        last_committed_on: last,
    };
    let w = window(today, 14);
    assert!(expected_bank_statements(&[account(Some(today - Duration::days(35)))], &w).is_empty());
    let stale = expected_bank_statements(&[account(Some(today - Duration::days(36)))], &w);
    assert_eq!(stale.len(), 1);
    assert_eq!(stale[0].date, today);
    assert_eq!(stale[0].when_words, "Expected today");
    assert!(stale[0].why.contains("last 35 days"));
    let older = expected_bank_statements(&[account(Some(today - Duration::days(40)))], &w);
    assert_eq!(older[0].date, today - Duration::days(4));
    assert!(older[0].overdue);
    let never = expected_bank_statements(&[account(None)], &w);
    assert_eq!(never[0].date, today);
    assert!(never[0].why.ends_with("yet."));
    assert_eq!(never[0].offer, Some("hand_copilot_document"));
}

#[test]
fn every_source_has_its_own_kind_and_there_is_no_tax_deadline() {
    let kinds: Vec<&str> = SOURCES.iter().map(|s| s.key()).collect();
    assert_eq!(
        kinds,
        [
            KIND_RECEIVABLE_DUE,
            KIND_PAYABLE_DUE,
            KIND_APPROVAL_EXPIRING,
            KIND_PROPOSAL_EXPIRING,
            KIND_PERIOD_END,
            KIND_EXPECTED_SUPPLIER_BILL,
            KIND_EXPECTED_BANK_STATEMENT,
        ]
    );
    let distinct: BTreeSet<&str> = kinds.iter().copied().collect();
    assert_eq!(distinct.len(), kinds.len());
    // Phase 5e owns statutory dates: nothing here names a tax calendar.
    let source = include_str!("../coming_up.rs");
    let code = source.split("#[cfg(test)]").next().unwrap();
    assert!(!code.contains("GSTR") && !code.contains("filing_due"));
}

#[test]
fn an_expiring_row_reads_as_its_headline_with_its_record() {
    let today = date(2026, 11, 20);
    let rows = vec![Expiring {
        kind: NeedKind::Approval,
        id: "a1".into(),
        title: "Approve a bill".into(),
        detail: Some("Bill from Acme".into()),
        expires_on: today + Duration::days(1),
        amount: Some("120.0000".into()),
        currency: Some("INR".into()),
        open: Some(Open {
            href_kind: "bill".into(),
            id: Some("b1".into()),
        }),
        record: Some(RecordRef {
            kind: "bill".into(),
            id: "b1".into(),
        }),
    }];
    let items = approvals_expiring(&rows, &window(today, 14));
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].title, "Bill from Acme");
    assert_eq!(items[0].when_words, "Tomorrow");
    assert_eq!(items[0].amount.as_deref(), Some("120.0000"));
    assert_eq!(
        items[0].record.as_ref().map(|r| r.kind.as_str()),
        Some("bill")
    );
    assert!(proposals_expiring(&rows, &window(today, 14)).is_empty());
}
