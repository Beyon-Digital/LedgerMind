//! Generated documents for the property tests of this module.

use std::collections::{BTreeSet, HashMap};

use chrono::{Days, NaiveDate};
use proptest::prelude::*;
use rust_decimal::Decimal;
use uuid::Uuid;

use super::books::{Doc, Line, LineTax, Original, SupplierRef};
use super::values::DocKind;
use super::Registration;

/// Maharashtra, a valid GSTIN.
pub const OWN_GSTIN: &str = "27AAACM5586C1ZH";
/// Haryana, a valid GSTIN.
pub const OTHER_GSTIN: &str = "06AAACM5586C1ZL";
/// The slabs the pack charges, whole percent.
pub const SLABS: [i64; 4] = [0, 5, 18, 40];

pub fn registration() -> Registration {
    Registration {
        id: Uuid::from_u128(1),
        gstin: OWN_GSTIN.into(),
        pack_version: "test".into(),
        account_map: HashMap::new(),
        is_active: true,
        sole: true,
    }
}

pub fn day(s: &str) -> NaiveDate {
    NaiveDate::parse_from_str(s, "%Y-%m-%d").expect("a day")
}

/// One generated line: its net in ten-thousandths, its slab, its nature word
/// and, for a purchase, what the credit rules said.
#[derive(Debug, Clone)]
pub struct LineGen {
    pub net: i64,
    pub slab: usize,
    pub category: Option<&'static str>,
    pub credit: Option<&'static str>,
    pub coded: bool,
}

#[derive(Debug, Clone)]
pub struct DocGen {
    pub kind: usize,
    pub void: bool,
    /// Days after 1 September 2026 of the issue and of the booking.
    pub issued: u64,
    pub booked: u64,
    pub registered: bool,
    pub interstate: bool,
    pub reverse_charge: bool,
    pub foreign: bool,
    pub linked: bool,
    pub lines: Vec<LineGen>,
}

pub fn line_gen() -> impl Strategy<Value = LineGen> {
    (
        1i64..5_000_000_000,
        0usize..SLABS.len(),
        prop::sample::select(vec![
            None,
            Some("gst-0"),
            Some("nil-rated"),
            Some("exempt"),
            Some("non-gst"),
        ]),
        prop::sample::select(vec![
            None,
            Some("ELIGIBLE"),
            Some("INELIGIBLE"),
            Some("UNREVIEWED"),
        ]),
        prop::bool::weighted(0.95),
    )
        .prop_map(|(net, slab, category, credit, coded)| LineGen {
            net,
            slab,
            category,
            credit,
            coded,
        })
}

pub fn doc_gen() -> impl Strategy<Value = DocGen> {
    (
        (0usize..4, prop::bool::weighted(0.1), 0u64..122, 0u64..122),
        (
            any::<bool>(),
            any::<bool>(),
            prop::bool::weighted(0.15),
            prop::bool::weighted(0.05),
            any::<bool>(),
        ),
        prop::collection::vec(line_gen(), 1..5),
    )
        .prop_map(
            |(
                (kind, void, issued, booked),
                (registered, interstate, reverse, foreign, linked),
                lines,
            )| {
                DocGen {
                    kind,
                    void,
                    issued,
                    booked,
                    registered,
                    interstate,
                    reverse_charge: reverse,
                    foreign,
                    linked,
                    lines,
                }
            },
        )
}

const KINDS: [DocKind; 4] = [
    DocKind::Invoice,
    DocKind::CreditNote,
    DocKind::Bill,
    DocKind::DebitNote,
];

fn percent(amount: Decimal, rate: Decimal) -> Decimal {
    (amount * rate / Decimal::ONE_HUNDRED).round_dp(4)
}

/// Build the document a generated one describes. `n` makes its ids and number.
pub fn doc(n: usize, g: &DocGen) -> Doc {
    let kind = KINDS[g.kind];
    let first = day("2026-09-01");
    let at = |days: u64| first.checked_add_days(Days::new(days)).expect("in range");
    let own = registration();
    let reverse_charge = g.reverse_charge && !kind.is_outward();
    let lines: Vec<Line> = g
        .lines
        .iter()
        .enumerate()
        .map(|(i, l)| {
            let net = Decimal::new(l.net, 4);
            let slab = Decimal::from(SLABS[l.slab]);
            let half = slab / Decimal::TWO;
            let parts: Vec<(&str, Decimal)> = if g.interstate {
                vec![("IGST", slab)]
            } else {
                vec![("CGST", half), ("SGST", half)]
            };
            let taxes = parts
                .into_iter()
                .filter(|_| l.coded)
                .map(|(name, rate)| LineTax {
                    component: name.into(),
                    rate,
                    amount: percent(net, rate),
                    registration_id: Some(own.id),
                    jurisdiction: Some("IN".into()),
                    reverse_charge,
                    credit: l.credit.filter(|_| !kind.is_outward()).map(str::to_string),
                })
                .collect();
            Line {
                ordinal: i as i32 + 1,
                net,
                quantity: Decimal::ONE,
                hsn: Some("998314".into()),
                uqc: None,
                is_service: Some(true),
                category: l.category.map(str::to_string),
                taxes,
            }
        })
        .collect();
    // A document has one gross: its lines and the tax its supplier charged.
    let gross = lines
        .iter()
        .map(|l| {
            let charged: Decimal = l
                .taxes
                .iter()
                .filter(|t| !t.reverse_charge)
                .map(|t| t.amount)
                .sum();
            l.net + charged
        })
        .sum();
    Doc {
        header_id: Uuid::from_u128(1000 + n as u128),
        kind,
        void: g.void,
        number: format!("{}-{n}", &kind.as_str()[..3]),
        series_id: Some(Uuid::from_u128(g.kind as u128)),
        fiscal_year: Some("2026".into()),
        sequence: Some(n as i64),
        issue_date: at(g.issued),
        accounting_date: at(g.booked),
        currency: if g.foreign { "USD" } else { "INR" }.into(),
        gross,
        party: format!("Party {n}"),
        gstin: g.registered.then(|| OTHER_GSTIN.to_string()),
        treatment: Some(
            if g.registered {
                "registered"
            } else {
                "unregistered"
            }
            .into(),
        ),
        supply_type: if g.registered { "B2B" } else { "B2C" }.into(),
        place_of_supply: Some(if g.interstate { "06" } else { "27" }.into()),
        reverse_charge,
        title: "TAX_INVOICE".into(),
        registration_id: Some(own.id),
        journal_id: Some(Uuid::from_u128(5000 + n as u128)),
        void_journal_id: g.void.then(|| Uuid::from_u128(9000 + n as u128)),
        issued_at: None,
        snapshot_digest: Some(format!("{n:064}")),
        row_version: 2,
        original: (kind.is_note() && g.linked).then(|| Original {
            header_id: Uuid::from_u128(1),
            number: "INV-0".into(),
            date: day("2026-08-15"),
            gross: Decimal::from(250_000),
        }),
        supplier_ref: (kind == DocKind::Bill && g.linked).then(|| SupplierRef {
            number: format!("S/{n}"),
            date: at(g.issued),
        }),
        derived: BTreeSet::new(),
        lines,
    }
}

pub fn docs(list: &[DocGen]) -> Vec<Doc> {
    list.iter()
        .enumerate()
        .map(|(n, g)| doc(n + 1, g))
        .collect()
}
