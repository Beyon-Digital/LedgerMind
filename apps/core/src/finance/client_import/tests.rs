//! The rules that need no database: reading cells and files, and the plan.
//! Posting, undoing and doing it twice are proved in `tests/client_import_db.rs`.

use std::collections::{BTreeMap, BTreeSet};

use chrono::{Datelike, NaiveDate};
use proptest::prelude::*;
use rust_decimal::Decimal;
use uuid::Uuid;

use super::plan::{account_key, plan, AccountChoice, Books, Input, KnownParty, PartyChoice, Plan};
use super::table::{amount, date, grid, look, BadDate, DateOrder, Field, NotAnAmount, Settings};
use super::work::understand;
use super::{
    fold, Kind, Role, Side, SourceAccount, SourceBalance, SourceItem, SourceParty, Staged,
};
use crate::accounting::types::AccountType;
use crate::finance::accounts::chart_plan::{after, Action, ExistingAccount};
use crate::finance::setup::opening::{self, ChartAccount};

fn dec(text: &str) -> Decimal {
    text.parse().unwrap()
}

fn day(y: i32, m: u32, d: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, d).unwrap()
}

/// Group a whole number's digits the western or the Indian way.
fn grouped(digits: &str, indian: bool) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut rest = digits.to_string();
    let mut size = 3;
    while rest.len() > size {
        out.push(rest.split_off(rest.len() - size));
        size = if indian { 2 } else { 3 };
    }
    out.push(rest);
    out.reverse();
    out.join(",")
}

fn existing(number: &str, name: &str, kind: AccountType) -> ExistingAccount {
    ExistingAccount {
        id: crate::finance::setup::derived_id("test/account", &Uuid::nil(), number),
        number: number.to_string(),
        name: name.to_string(),
        kind: kind.as_str().to_string(),
        parent: None,
        has_postings: false,
        in_use: false,
    }
}

/// The chart a workspace starts with, as far as an import cares.
fn books() -> Books {
    Books {
        accounts: vec![
            existing("1000", "Cash", AccountType::Asset),
            existing("1100", "Accounts receivable", AccountType::Asset),
            existing("1150", "Vendor advances", AccountType::Asset),
            existing("2000", "Accounts payable", AccountType::Liability),
            existing("2050", "Customer advances", AccountType::Liability),
            existing("3000", "Owner equity", AccountType::Equity),
        ],
        inactive: BTreeSet::new(),
        parties: Vec::new(),
        currency: "INR".to_string(),
        receivable_control: Some("1100".to_string()),
        payable_control: Some("2000".to_string()),
        customer_advance: Some("2050".to_string()),
        vendor_advance: Some("1150".to_string()),
        clearing: "3900".to_string(),
        period_open: Some(true),
        already_posted: false,
    }
}

fn input(rows: Vec<Staged>) -> Input {
    Input {
        as_of: day(2026, 3, 31),
        rows,
        accounts: BTreeMap::new(),
        parties: BTreeMap::new(),
    }
}

fn account(name: &str, kind: Kind, control: Option<Side>) -> Staged {
    Staged::Account(SourceAccount {
        number: None,
        name: name.to_string(),
        kind_text: format!("{kind:?}"),
        kind: Some(kind),
        control,
    })
}

fn balance(name: &str, amount: Decimal) -> Staged {
    Staged::Balance(SourceBalance {
        number: None,
        name: name.to_string(),
        amount,
    })
}

/// A client's books: accounts with balances, and items behind the controls.
#[derive(Debug, Clone)]
struct Client {
    accounts: Vec<(String, Kind, i64)>,
    items: Vec<(Side, u8, u8, i64)>,
}

fn kinds() -> impl Strategy<Value = Kind> {
    prop::sample::select(vec![
        Kind::Asset,
        Kind::Liability,
        Kind::Equity,
        Kind::Revenue,
        Kind::Expense,
    ])
}

fn client() -> impl Strategy<Value = Client> {
    (
        prop::collection::btree_map(
            "[A-Z][a-z]{2,8}( [a-z]{2,6})?",
            (kinds(), -10_i64.pow(12)..10_i64.pow(12)),
            0..12,
        ),
        prop::collection::vec(
            (
                prop::sample::select(vec![Side::Receivable, Side::Payable]),
                0_u8..6,
                0_u8..4,
                -10_i64.pow(10)..10_i64.pow(10),
            ),
            0..25,
        ),
    )
        .prop_map(|(accounts, items)| Client {
            accounts: accounts.into_iter().map(|(n, (k, a))| (n, k, a)).collect(),
            items,
        })
}

impl Client {
    /// Its rows, with one more account that makes the balances balance.
    fn rows(&self) -> Vec<Staged> {
        let units = |n: i64| Decimal::new(n, 4);
        let mut rows = Vec::new();
        let mut total = Decimal::ZERO;
        for (name, kind, amount) in &self.accounts {
            rows.push(account(name, *kind, None));
            rows.push(balance(name, units(*amount)));
            total += units(*amount);
        }
        for (side, name, kind) in [
            (Side::Receivable, "Debtors of the client", Kind::Asset),
            (Side::Payable, "Creditors of the client", Kind::Liability),
        ] {
            let owed: Decimal = self
                .items
                .iter()
                .filter(|(s, ..)| *s == side)
                .map(|(.., amount)| units(*amount))
                .sum();
            let debit = if side == Side::Receivable {
                owed
            } else {
                -owed
            };
            rows.push(account(name, kind, Some(side)));
            rows.push(balance(name, debit));
            total += debit;
        }
        rows.push(account("Balancing capital", Kind::Equity, None));
        rows.push(balance("Balancing capital", -total));
        for (side, party, reference, amount) in &self.items {
            rows.push(Staged::Item(SourceItem {
                side: *side,
                party: format!("Party {party}"),
                reference: format!("INV-{reference}"),
                date: Some(day(2026, 3, 1 + u32::from(*reference))),
                due: None,
                amount: units(*amount),
                currency: None,
            }));
        }
        rows
    }
}

/// The books once a plan is posted: new accounts and contacts are there.
fn posted(plan: &Plan, before: &Books) -> Books {
    let mut next = before.clone();
    next.accounts = after(&plan.chart, &before.accounts);
    // `after` gives new accounts no id; give each its own, as the table does.
    for account in &mut next.accounts {
        account.id =
            crate::finance::setup::derived_id("test/account", &Uuid::nil(), &account.number);
    }
    for party in &plan.parties {
        match next.parties.iter_mut().find(|p| p.id == party.party_id) {
            Some(known) => {
                known.customer |= party.customer;
                known.vendor |= party.vendor;
            }
            None => next.parties.push(KnownParty {
                id: party.party_id,
                name: party.row.name.clone(),
                tax_numbers: party.row.tax_number.iter().cloned().collect(),
                customer: party.customer,
                vendor: party.vendor,
            }),
        }
    }
    next
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 256, ..ProptestConfig::default() })]

    /// Property 1: the migrated trial balance equals the source's to the last
    /// digit. For every account, what is posted is the sum of the source
    /// balances sent to it; a control account and its advance account are
    /// compared together, because credits move from one to the other.
    /// Validates: Requirements 3.3
    ///
    /// Property 2: a plan without problems has open items that add up to the
    /// control balances.
    /// Validates: Requirements 3.4
    #[test]
    fn property_1_and_2_balances_and_items_agree(client in client()) {
        let (before, rows) = (books(), client.rows());
        let plan = plan(&input(rows), &before);
        prop_assert!(plan.problems.is_empty() || (client.accounts.is_empty() && client.items.is_empty()),
            "{:?}", plan.problems);

        // What each account holds once everything is posted.
        let chart = after(&plan.chart, &before.accounts);
        let mut result = opening::resulting_balances(&plan.batch, &opening::Books {
            accounts: chart.iter().map(|a| ChartAccount {
                id: a.id, number: a.number.clone(), name: a.name.clone(), active: true,
            }).collect(),
            receivable_control: before.receivable_control.clone(),
            payable_control: before.payable_control.clone(),
            clearing: before.clearing.clone(),
            ..opening::Books::default()
        });
        let mut wanted: BTreeMap<String, Decimal> = BTreeMap::new();
        for account in &plan.accounts {
            *wanted.entry(account.target.clone().unwrap()).or_default() += account.balance;
        }
        for (control, advance) in [("1100", "2050"), ("2000", "1150")] {
            for map in [&mut result, &mut wanted] {
                let moved = map.remove(advance).unwrap_or_default();
                *map.entry(control.to_string()).or_default() += moved;
            }
        }
        wanted.retain(|_, amount| !amount.is_zero());
        result.retain(|_, amount| !amount.is_zero());
        prop_assert_eq!(&result, &wanted);
        prop_assert_eq!(plan.totals.debit, plan.totals.credit);
        prop_assert_eq!(plan.totals.receivables, plan.totals.receivable_control);
        prop_assert_eq!(plan.totals.payables, plan.totals.payable_control);
    }

    /// Property 4: planning the same files against the books they produced
    /// creates no account and no contact, sends every balance to the same
    /// account, and is refused while the first batch stands.
    /// Validates: Requirements 4.3
    #[test]
    fn property_4_twice_creates_nothing_twice(client in client()) {
        let before = books();
        let first = plan(&input(client.rows()), &before);
        prop_assert_eq!(first.digest(), plan(&input(client.rows()), &before).digest());

        let mut now = posted(&first, &before);
        let second = plan(&input(client.rows()), &now);
        prop_assert_eq!((second.new_accounts(), second.new_parties()), (0, 0));
        prop_assert_eq!(&second.batch.lines, &first.batch.lines);
        prop_assert_eq!(&second.batch.receivables, &first.batch.receivables);
        prop_assert_eq!(&second.batch.payables, &first.batch.payables);
        now.already_posted = true;
        prop_assert!(!plan(&input(client.rows()), &now).can_post());
    }

    /// Property 5: an amount is read exactly, however it is written.
    /// Validates: Requirements 1.5
    #[test]
    fn property_5_amounts(
        whole in 0_u64..10_u64.pow(15),
        part in prop::option::of("[0-9]{1,4}"),
        indian in any::<bool>(),
        group in any::<bool>(),
        negative in 0_usize..5,
        mark in prop::sample::select(vec!["", "$", "\u{20b9}", "Rs.", "Rs. ", "INR ", "\u{20ac}\u{a0}"]),
    ) {
        let digits = whole.to_string();
        let mut plain = if group { grouped(&digits, indian) } else { digits.clone() };
        let mut exact = digits;
        if let Some(part) = &part {
            plain = format!("{plain}.{part}");
            exact = format!("{exact}.{part}");
        }
        let value = dec(&exact);
        let written = match negative {
            0 => format!("{mark}{plain}"),
            1 => format!("-{mark}{plain}"),
            2 => format!("({mark}{plain})"),
            3 => format!("{mark}{plain} Cr"),
            _ => format!("{mark}{plain}-"),
        };
        let expected = if negative == 0 { value } else { -value };
        prop_assert_eq!(amount(&written), Ok(Some(expected)), "{}", written);
        prop_assert_eq!(amount(&format!("{mark}{plain} Dr")), Ok(Some(value)));
    }

    /// Property 6: a date is the same day in every written form, and one that
    /// could be two days is not guessed.
    /// Validates: Requirements 1.5
    #[test]
    fn property_6_dates(days in 0_i64..40_000) {
        let wanted = day(1951, 1, 1) + chrono::Duration::days(days);
        let (y, m, d) = (wanted.year(), wanted.month(), wanted.day());
        for text in [
            wanted.format("%Y%m%d").to_string(),
            wanted.format("%Y-%m-%d").to_string(),
            wanted.format("%Y-%m-%dT10:30:00Z").to_string(),
            wanted.format("%Y-%m-%d 10:30").to_string(),
            wanted.format("%d-%b-%Y").to_string(),
            wanted.format("%d %B %Y").to_string(),
            wanted.format("%b %d, %Y").to_string(),
        ] {
            prop_assert_eq!(date(&text, None), Ok(Some(wanted)), "{}", text);
        }
        let (by_day, by_month) = (format!("{d}/{m}/{y}"), format!("{m:02}-{d:02}-{y}"));
        prop_assert_eq!(date(&by_day, Some(DateOrder::Day)), Ok(Some(wanted)));
        prop_assert_eq!(date(&by_month, Some(DateOrder::Month)), Ok(Some(wanted)));
        let unsaid = date(&by_day, None);
        if d > 12 || d == m {
            prop_assert_eq!(unsaid, Ok(Some(wanted)));
        } else {
            prop_assert_eq!(unsaid, Err(BadDate::WhichOrder));
        }
        let serial = (wanted - day(1899, 12, 30)).num_days();
        prop_assert_eq!(date(&serial.to_string(), None), Ok(Some(wanted)));
    }

    /// Property 7: a Tally file gives back its ledgers, balances and bills
    /// whatever the order of tags and however they are escaped, and a contact's
    /// items always add up to its opening balance.
    /// Validates: Requirements 1.3
    #[test]
    fn property_7_tally(
        ledgers in prop::collection::btree_map(
            "[A-Z][a-zA-Z&'<é]{1,12}",
            (0_usize..3, -10_i64.pow(9)..10_i64.pow(9), prop::collection::vec(1_i64..10_i64.pow(6), 0..4)),
            1..10),
        turned in any::<bool>(),
        numeric in any::<bool>(),
        wide in any::<bool>(),
    ) {
        let escape = |text: &str| -> String {
            if numeric {
                text.chars().map(|c| format!("&#{};", c as u32)).collect()
            } else {
                text.replace('&', "&amp;").replace('<', "&lt;").replace('\'', "&apos;")
            }
        };
        let groups = ["Office costs", "North debtors", "Sundry Creditors"];
        let mut xml = String::from("<ENVELOPE><BODY><TALLYMESSAGE>\
            <GROUP NAME=\"Office costs\"><PARENT>Indirect Expenses</PARENT></GROUP>\
            <GROUP><NAME>North debtors</NAME><PARENT>&#4; Sundry Debtors</PARENT></GROUP>");
        // Tally writes a debit below zero.
        let written = |units: i64| format!("{:.4}", Decimal::new(-units, 4));
        for (name, (group, opening, bills)) in &ledgers {
            let mut tags = vec![
                format!("<PARENT>{}</PARENT>", groups[*group]),
                format!("<OPENINGBALANCE>{}</OPENINGBALANCE>", written(*opening)),
            ];
            for (n, bill) in bills.iter().enumerate() {
                tags.push(format!(
                    "<BILLALLOCATIONS.LIST><BILLDATE>20260301</BILLDATE><NAME>B{n}</NAME>\
                     <OPENINGBALANCE>{}</OPENINGBALANCE></BILLALLOCATIONS.LIST>", written(*bill)));
            }
            if turned {
                tags.reverse();
            }
            xml.push_str(&format!("<LEDGER NAME=\"{}\">{}</LEDGER>", escape(name), tags.concat()));
        }
        xml.push_str("</TALLYMESSAGE></BODY></ENVELOPE>");
        let bytes = if wide {
            let mut out = vec![0xFF, 0xFE];
            out.extend(xml.encode_utf16().flat_map(u16::to_le_bytes));
            out
        } else {
            xml.into_bytes()
        };
        let (_, read) = understand(&bytes, Role::Masters, &Settings::default()).unwrap();
        prop_assert!(read.problems.is_empty(), "{:?}", read.problems);

        let mut debtors = Decimal::ZERO;
        for (name, (group, opening, _)) in &ledgers {
            let opening = Decimal::new(*opening, 4);
            let own: Decimal = read.rows.iter().filter_map(|row| match row {
                Staged::Item(item) if item.party == *name => Some(item.amount),
                _ => None,
            }).sum();
            match group {
                0 => {
                    let found = read.rows.iter().any(|row| matches!(row,
                        Staged::Account(a) if a.name == *name && a.kind == Some(Kind::Expense)));
                    prop_assert!(found, "{name}");
                    let held: Decimal = read.rows.iter().filter_map(|row| match row {
                        Staged::Balance(b) if b.name == *name => Some(b.amount),
                        _ => None,
                    }).sum();
                    prop_assert_eq!(held, opening);
                }
                1 => {
                    debtors += opening;
                    prop_assert_eq!(own, opening);
                }
                _ => prop_assert_eq!(own, -opening),
            }
        }
        let control: Decimal = read.rows.iter().filter_map(|row| match row {
            Staged::Balance(b) if b.name == "Sundry Debtors" => Some(b.amount),
            _ => None,
        }).sum();
        prop_assert_eq!(control, debtors);
    }
}

#[test]
fn what_is_not_an_amount_is_refused() {
    for text in [
        "1,5", "1.234,50", "12,34", "1,2345", "abc", "1.2.3", "1.23456", "--5", "TOTALS 5",
    ] {
        assert_eq!(amount(text), Err(NotAnAmount), "{text}");
    }
    for text in ["", " ", "-", "\u{2013}"] {
        assert_eq!(amount(text), Ok(None), "{text:?}");
    }
    for text in ["31/02/2026", "13/13/2026", "2026", "soon", "99999999"] {
        assert_eq!(date(text, None), Err(BadDate::Unreadable), "{text}");
    }
}

#[test]
fn columns_are_suggested_and_a_title_block_is_passed_over() {
    let csv = "Asha Traders\nTrial Balance\nAs of March 31, 2026\n\n,Debit,Credit,Account name\n\
               x,\"1,000.00\",,Cash\n,,\"1,000.00\",Capital\nTotal,\"1,000.00\",\"1,000.00\",\n";
    let (layout, read) =
        understand(csv.as_bytes(), Role::TrialBalance, &Settings::default()).unwrap();
    assert_eq!(layout.heading_row, 5);
    assert_eq!(layout.suggested[&Field::Name], 3);
    assert_eq!(
        (
            layout.suggested[&Field::Debit],
            layout.suggested[&Field::Credit]
        ),
        (1, 2)
    );
    assert_eq!(
        read.rows,
        [
            balance("Cash", dec("1000")),
            balance("Capital", dec("-1000"))
        ]
    );
    assert_eq!(read.skipped, ["Row 8: a total."]);

    // Nothing we know: nothing is suggested, and it says what is missing.
    let (layout, read) =
        understand(b"Foo,Bar\n1,2\n", Role::OpenBills, &Settings::default()).unwrap();
    assert!(layout.suggested.is_empty());
    assert_eq!(read.problems.len(), 2);
}

#[test]
fn dates_settle_their_own_order_or_are_asked_about() {
    let look = |rows: &str| {
        look(
            &grid(format!("Customer,Num,Date,Balance\n{rows}").as_bytes()).unwrap(),
            Role::OpenInvoices,
        )
    };
    assert_eq!(look("A,1,31/01/2026,5\n").date_order, Some(DateOrder::Day));
    assert_eq!(
        look("A,1,01/31/2026,5\n").date_order,
        Some(DateOrder::Month)
    );
    assert_eq!(look("A,1,01/02/2026,5\n").date_order, None);
    assert_eq!(
        look("A,1,31/01/2026,5\nA,2,01/31/2026,5\n").date_order,
        None
    );
    let (_, read) = understand(
        b"Customer,Num,Date,Balance\nA,1,01/02/2026,5\n",
        Role::OpenInvoices,
        &Settings::default(),
    )
    .unwrap();
    assert!(
        read.problems[0].contains("could be two dates"),
        "{:?}",
        read.problems
    );
}

#[test]
fn a_report_that_prints_each_name_once_is_understood() {
    let csv = "Customer,Num,Date,Balance\nAsha Traders,,,\n,INV-1,2026-03-01,100.00\n,INV-2,2026-03-02,50.00\n\
               Total for Asha Traders,,,150.00\nBinod & Co,,,\n,INV-9,2026-03-05,(20.00)\n";
    let (_, read) = understand(csv.as_bytes(), Role::OpenInvoices, &Settings::default()).unwrap();
    let items: Vec<(String, Decimal)> = read
        .rows
        .iter()
        .map(|row| match row {
            Staged::Item(item) => (item.party.clone(), item.amount),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(
        items,
        [
            ("Asha Traders".to_string(), dec("100")),
            ("Asha Traders".to_string(), dec("50")),
            ("Binod & Co".to_string(), dec("-20")),
        ]
    );
}

#[test]
fn files_that_cannot_be_read_say_so() {
    for (bytes, words) in [
        (
            &b"<!DOCTYPE x [<!ENTITY a \"b\">]><ENVELOPE/>"[..],
            "defines its own entities",
        ),
        (&b"<ENVELOPE><LEDGER>"[..], "not a complete XML file"),
        (&b"<ENVELOPE></ENVELOPE>"[..], "No ledgers were found"),
        (&b"name,amount\n"[..], "This is not XML"),
    ] {
        let why = understand(bytes, Role::Masters, &Settings::default()).unwrap_err();
        assert!(why.contains(words), "{why}");
    }
    for (bytes, words) in [
        (&b"\xD0\xCF\x11\xE0rest"[..], "old Excel file"),
        (&b"\x00\x01\x02"[..], "not text"),
        (&b" \n \n"[..], "empty"),
        (&b"a,\"b\n"[..], "never closed"),
    ] {
        assert!(grid(bytes).unwrap_err().contains(words));
    }
}

#[test]
fn what_does_not_add_up_is_said_in_words() {
    let rows = vec![
        account("Cash box", Kind::Asset, None),
        balance("Cash box", dec("100")),
        balance("Mystery", dec("-90")),
        Staged::Item(SourceItem {
            side: Side::Receivable,
            party: "Asha Traders".into(),
            reference: "INV-1".into(),
            date: None,
            due: None,
            amount: dec("40"),
            currency: Some("USD".into()),
        }),
    ];
    let mut asked = input(rows);
    let first = plan(&asked, &books());
    let said = |plan: &Plan, words: &str| plan.problems.iter().any(|p| p.contains(words));
    assert!(
        said(&first, "Mystery: choose an account for it"),
        "{:?}",
        first.problems
    );
    assert!(said(&first, "it is in USD"));
    assert!(said(&first, "The trial balance is out by"));
    assert!(!first.can_post());

    // A person's choices are followed, and a wrong one is named.
    asked.accounts.insert(
        account_key(None, "Mystery"),
        AccountChoice::Use {
            number: "9999".into(),
        },
    );
    assert!(said(
        &plan(&asked, &books()),
        "account 9999 is not in your chart"
    ));
    asked.accounts.insert(
        account_key(None, "Mystery"),
        AccountChoice::Create {
            number: Some("1000".into()),
            name: None,
            kind: Some(Kind::Equity),
        },
    );
    assert!(said(
        &plan(&asked, &books()),
        "Number 1000 is already in your chart"
    ));
    asked.accounts.insert(
        account_key(None, "Mystery"),
        AccountChoice::Use {
            number: "3000".into(),
        },
    );
    let used = plan(&asked, &books());
    let mystery = used
        .accounts
        .iter()
        .find(|a| a.source_name == "Mystery")
        .unwrap();
    assert_eq!(
        (mystery.target.as_deref(), mystery.chosen),
        (Some("3000"), true)
    );
    asked.parties.insert(
        fold("Asha Traders"),
        PartyChoice::Use {
            party_id: Uuid::from_u128(9),
        },
    );
    assert!(said(&plan(&asked, &books()), "is not in your contacts"));
}

#[test]
fn contacts_match_by_tax_number_then_name_and_bad_details_go_to_notes() {
    let mut there = books();
    there.parties = vec![
        KnownParty {
            id: Uuid::from_u128(1),
            name: "Asha Trading Company".into(),
            tax_numbers: vec!["27AAPFU0939F1ZV".into()],
            customer: false,
            vendor: true,
        },
        KnownParty {
            id: Uuid::from_u128(2),
            name: "BINOD  & co".into(),
            tax_numbers: vec![],
            customer: true,
            vendor: false,
        },
    ];
    let party = |name: &str| SourceParty {
        name: name.into(),
        customer: true,
        ..SourceParty::default()
    };
    let rows = vec![
        Staged::Party(SourceParty {
            gstin: Some("27aapfu0939f1zv".into()),
            ..party("Asha Traders")
        }),
        Staged::Party(party("Binod & Co")),
        Staged::Party(SourceParty {
            phone: Some("ask reception".into()),
            email: Some("sales@charu.example; owner@charu.example".into()),
            street: Some("1 High Street".into()),
            country: Some("Atlantis".into()),
            ..party("Charu Ltd")
        }),
    ];
    let plan = plan(&input(rows), &there);
    let by_name = |name: &str| plan.parties.iter().find(|p| p.name == name).unwrap();
    let asha = by_name("Asha Traders");
    assert_eq!(
        (asha.party_id, asha.creates, asha.gains_role),
        (Uuid::from_u128(1), false, true)
    );
    assert_eq!(
        (
            by_name("Binod & Co").party_id,
            by_name("Binod & Co").gains_role
        ),
        (Uuid::from_u128(2), false)
    );
    let charu = by_name("Charu Ltd");
    assert!(charu.creates);
    assert_eq!(charu.row.email.as_deref(), Some("sales@charu.example"));
    assert_eq!((&charu.row.phone, &charu.row.address_line1), (&None, &None));
    let notes = charu.row.notes.clone().unwrap();
    assert!(
        notes.contains("Phone: ask reception") && notes.contains("Atlantis"),
        "{notes}"
    );
}

#[test]
fn a_new_account_never_takes_a_number_in_use() {
    let rows = vec![
        Staged::Account(SourceAccount {
            number: Some("1000".into()),
            name: "Petty cash".into(),
            kind_text: "Cash".into(),
            kind: Some(Kind::Asset),
            control: None,
        }),
        balance("Petty cash", dec("5")),
        account("Capital", Kind::Equity, None),
        balance("Capital", dec("-5")),
    ];
    let plan = plan(&input(rows), &books());
    assert!(plan.can_post(), "{:?}", plan.problems);
    assert!(plan.chart.iter().all(|row| row.action == Action::Create));
    assert!(plan
        .accounts
        .iter()
        .all(|a| a.creates && a.target.as_deref() != Some("1000")));
    assert!(plan
        .notes
        .iter()
        .any(|n| n.contains("number 1000 is another account here")));
}

/// Every row is read back from the workspace as it was read from the file.
#[test]
fn a_stored_row_comes_back_as_it_was() {
    let rows = [
        account("Sales", Kind::Revenue, None),
        account("Sundry Debtors", Kind::Asset, Some(Side::Receivable)),
        balance("Bank", Decimal::new(12_345_678, 4)),
        Staged::Party(SourceParty {
            name: "Binod & Co".into(),
            vendor: true,
            ..SourceParty::default()
        }),
        Staged::Item(SourceItem {
            side: Side::Payable,
            party: "Binod & Co".into(),
            reference: "B-7".into(),
            date: NaiveDate::from_ymd_opt(2026, 3, 31),
            due: None,
            amount: Decimal::new(-5, 1),
            currency: Some("INR".into()),
        }),
    ];
    for row in rows {
        // As a `jsonb` column keeps it: a repeated name is stored once.
        let text = serde_json::to_string(&row).unwrap();
        let stored: serde_json::Value = serde_json::from_str(&text).unwrap();
        let back: Staged = serde_json::from_value(stored).unwrap();
        assert_eq!(back, row);
    }
}
