//! The tax a GSTR-3B makes payable (`india-gst-returns` requirement 6): output
//! tax per head, the lawful set-off of credit against it, and the cash left to
//! pay.
//!
//! The order is the statute's: IGST credit goes against IGST first and is used
//! up before any CGST or SGST credit; CGST credit goes against CGST and then
//! IGST, SGST credit against SGST and then IGST, and never one against the
//! other. Tax on reverse charge is always paid in cash. Inside those rules the
//! split leaves the least cash to pay.

use std::collections::BTreeMap;

use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use super::classify::{Reported, SectionTotal};
use super::values::{money_text, Exception, Heads};

/// Credit of each head, by the head it was set against.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct SetOff {
    pub from_igst: Heads,
    pub from_cgst: Heads,
    pub from_sgst: Heads,
}

impl SetOff {
    /// What was set against each head of tax.
    pub fn against(&self) -> Heads {
        self.from_igst + self.from_cgst + self.from_sgst
    }

    /// What was used of each head of credit.
    pub fn used(&self) -> Heads {
        Heads {
            igst: self.from_igst.total(),
            cgst: self.from_cgst.total(),
            sgst: self.from_sgst.total(),
        }
    }
}

/// Set credit against output tax. Neither may be negative.
pub fn set_off(tax: Heads, credit: Heads) -> SetOff {
    let zero = Decimal::ZERO;
    let mut out = SetOff::default();
    out.from_igst.igst = credit.igst.min(tax.igst);
    let mut left = credit.igst - out.from_igst.igst;
    // IGST credit goes first where CGST and SGST credit cannot reach.
    let cgst = left.min((tax.cgst - credit.cgst).max(zero));
    left -= cgst;
    let sgst = left.min((tax.sgst - credit.sgst).max(zero));
    left -= sgst;
    // Whatever is left of it is still used before the other two.
    let more_cgst = left.min(tax.cgst - cgst);
    left -= more_cgst;
    let more_sgst = left.min(tax.sgst - sgst);
    out.from_igst.cgst = cgst + more_cgst;
    out.from_igst.sgst = sgst + more_sgst;
    out.from_cgst.cgst = credit.cgst.min(tax.cgst - out.from_igst.cgst);
    out.from_sgst.sgst = credit.sgst.min(tax.sgst - out.from_igst.sgst);
    let igst = tax.igst - out.from_igst.igst;
    out.from_cgst.igst = igst.min(credit.cgst - out.from_cgst.cgst);
    out.from_sgst.igst = (igst - out.from_cgst.igst).min(credit.sgst - out.from_sgst.sgst);
    out
}

/// Where the opening credit came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum OpeningSource {
    /// What the settlement of the period before carried forward.
    Carried,
    /// A person entered the balance of the credit ledger.
    Recorded,
    /// The two differ, and the smaller is taken for each head.
    Smaller,
    /// Neither is known, so it is taken as nothing.
    Unknown,
}

/// The credit a period starts with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
pub struct Opening {
    pub balance: Heads,
    pub source: OpeningSource,
}

/// The opening credit (requirement 6.1): `carried` from the live settlement of
/// the period before, `recorded` by a person. Every doubt takes less.
pub fn opening(carried: Option<Heads>, recorded: Option<Heads>) -> (Opening, Option<Exception>) {
    let of = |balance, source| Opening { balance, source };
    match (carried, recorded) {
        (Some(c), Some(r)) if c != r => (
            of(c.smaller(&r), OpeningSource::Smaller),
            Some(Exception::warning(
                "opening_credit_differs",
                "The credit carried from the last settlement is not the balance you recorded. \
                 The smaller of the two is used for each head.",
            )),
        ),
        (Some(c), _) => (of(c, OpeningSource::Carried), None),
        (None, Some(r)) => (of(r, OpeningSource::Recorded), None),
        (None, None) => (
            of(Heads::default(), OpeningSource::Unknown),
            Some(Exception::warning(
                "opening_credit_unknown",
                "The credit ledger's opening balance is not recorded, so it is taken as zero.",
            )),
        ),
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct Liability {
    /// Tax on sales, net of credit notes; never negative.
    pub output_tax: Heads,
    /// Tax we owe on purchases; payable in cash only.
    pub reverse_charge: Heads,
    pub opening_credit: Heads,
    pub opening_source: OpeningSource,
    /// Table 4(C) of this return.
    pub net_credit: Heads,
    pub credit_available: Heads,
    pub set_off: SetOff,
    /// Tax to pay in cash, reverse charge included.
    pub cash: Heads,
    /// Credit carried to the next period.
    pub closing_credit: Heads,
}

/// One row of table 3.2.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct InterstateRow {
    /// `UNREGISTERED` or `COMPOSITION`.
    pub customer: String,
    pub place_of_supply: String,
    #[serde(with = "money_text")]
    pub taxable: Decimal,
    #[serde(with = "money_text")]
    pub igst: Decimal,
}

/// Inter-state sales to customers who are not registered or are under the
/// composition scheme, by place of supply.
pub fn interstate(documents: &[Reported], own_state: &str) -> Vec<InterstateRow> {
    let mut rows: BTreeMap<(&str, &str), (Decimal, Decimal)> = BTreeMap::new();
    for d in documents.iter().filter(|d| d.kind.is_outward()) {
        let customer = match (d.supply_type.as_str(), d.treatment.as_deref()) {
            ("B2C", _) => "UNREGISTERED",
            (_, Some("composition")) => "COMPOSITION",
            _ => continue,
        };
        let Some(place) = d.place_of_supply.as_deref().filter(|p| *p != own_state) else {
            continue;
        };
        for p in &d.records {
            if p.table_3b.as_deref() == Some("3.1(a)") {
                let row = rows.entry((customer, place)).or_default();
                row.0 += p.record.taxable * d.kind.sign();
                row.1 += p.record.tax.igst * d.kind.sign();
            }
        }
    }
    rows.into_iter()
        .map(|((customer, place), (taxable, igst))| InterstateRow {
            customer: customer.to_string(),
            place_of_supply: place.to_string(),
            taxable,
            igst,
        })
        .collect()
}

fn tax_of(table: &[SectionTotal], codes: &[&str]) -> Heads {
    table
        .iter()
        .filter(|s| codes.contains(&s.code.as_str()))
        .map(|s| s.tax)
        .sum()
}

/// The liability of a return: `table` is its table 3.1, `net_credit` its table
/// 4(C) and `opening` the credit it starts with.
pub fn compute(
    table: &[SectionTotal],
    net_credit: Heads,
    opening: Opening,
) -> (Liability, Vec<Exception>) {
    let mut exceptions = Vec::new();
    let output = tax_of(table, &["3.1(a)", "3.1(b)"]);
    let reverse_charge = tax_of(table, &["3.1(d)"]);
    if output.has_negative() || reverse_charge.has_negative() {
        exceptions.push(Exception::warning(
            "negative_liability",
            "Credit notes are more than the tax of this period. The return shows no tax for that \
             head, and what is left over is not carried anywhere.",
        ));
    }
    let available = opening.balance + net_credit;
    if available.has_negative() {
        exceptions.push(Exception::warning(
            "negative_credit",
            "More credit is taken back than there is. The shortfall is not added to the tax to \
             pay here; check table 4 on the portal.",
        ));
    }
    let output_tax = output.floored();
    let reverse_charge = reverse_charge.floored();
    let credit_available = available.floored();
    let used = set_off(output_tax, credit_available);
    (
        Liability {
            output_tax,
            reverse_charge,
            opening_credit: opening.balance,
            opening_source: opening.source,
            net_credit,
            credit_available,
            set_off: used,
            cash: output_tax - used.against() + reverse_charge,
            closing_credit: credit_available - used.used(),
        },
        exceptions,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tax::returns::values::Head;
    use proptest::prelude::*;

    fn heads(igst: i64, cgst: i64, sgst: i64) -> Heads {
        Heads {
            igst: Decimal::new(igst, 2),
            cgst: Decimal::new(cgst, 2),
            sgst: Decimal::new(sgst, 2),
        }
    }

    fn recorded(balance: Heads) -> Opening {
        opening(None, Some(balance)).0
    }

    #[test]
    fn the_opening_credit_is_the_smaller_of_what_is_known() {
        let (a, b) = (heads(10, 5, 0), heads(7, 9, 0));
        let of = |carried, recorded| {
            let (o, warning) = opening(carried, recorded);
            (o.balance, o.source, warning.map(|w| w.code))
        };
        assert_eq!(of(Some(a), None), (a, OpeningSource::Carried, None));
        assert_eq!(of(Some(a), Some(a)), (a, OpeningSource::Carried, None));
        assert_eq!(of(None, Some(b)), (b, OpeningSource::Recorded, None));
        assert_eq!(
            of(Some(a), Some(b)),
            (
                heads(7, 5, 0),
                OpeningSource::Smaller,
                Some("opening_credit_differs".to_string())
            )
        );
        assert_eq!(
            of(None, None),
            (
                Heads::default(),
                OpeningSource::Unknown,
                Some("opening_credit_unknown".to_string())
            )
        );
    }

    fn cash(tax: Heads, used: &SetOff) -> Heads {
        tax - used.against()
    }

    #[test]
    fn each_rule_of_the_order_holds() {
        // IGST credit pays IGST, then what CGST and SGST credit cannot.
        let used = set_off(heads(50, 40, 40), heads(100, 10, 40));
        assert_eq!(used.from_igst, heads(50, 40, 10));
        assert_eq!(used.from_cgst, heads(0, 0, 0));
        assert_eq!(used.from_sgst, heads(0, 0, 30));
        assert!(cash(heads(50, 40, 40), &used).is_zero());
        // CGST credit pays CGST and then IGST, never SGST.
        let used = set_off(heads(30, 10, 25), heads(0, 100, 0));
        assert_eq!(used.from_cgst, heads(30, 10, 0));
        assert_eq!(cash(heads(30, 10, 25), &used), heads(0, 0, 25));
        // SGST credit pays SGST and then IGST, never CGST.
        let used = set_off(heads(30, 25, 10), heads(0, 0, 100));
        assert_eq!(used.from_sgst, heads(30, 0, 10));
        assert_eq!(cash(heads(30, 25, 10), &used), heads(0, 25, 0));
    }

    fn row(code: &str, tax: Heads) -> SectionTotal {
        SectionTotal {
            code: code.into(),
            label: String::new(),
            records: 1,
            taxable: Decimal::ZERO,
            tax,
        }
    }

    #[test]
    fn reverse_charge_is_paid_in_cash_whatever_credit_there_is() {
        let table = [
            row("3.1(a)", heads(0, 90, 90)),
            row("3.1(d)", heads(0, 9, 9)),
        ];
        let (l, warnings) = compute(&table, heads(0, 500, 500), recorded(Heads::default()));
        assert_eq!(l.cash, heads(0, 9, 9));
        assert_eq!(l.closing_credit, heads(0, 410, 410));
        assert!(warnings.is_empty());
        let (l, warnings) = compute(&table, heads(0, -10, 0), opening(None, None).0);
        assert_eq!(l.credit_available, Heads::default());
        assert_eq!(l.opening_source, OpeningSource::Unknown);
        let codes: Vec<&str> = warnings.iter().map(|w| w.code.as_str()).collect();
        assert_eq!(codes, ["negative_credit"]);
        let (l, warnings) = compute(
            &[row("3.1(a)", heads(-5, 7, 7))],
            Heads::default(),
            recorded(heads(1, 0, 0)),
        );
        assert_eq!(l.output_tax, heads(0, 7, 7));
        assert_eq!(l.cash, heads(0, 6, 7));
        assert_eq!(warnings[0].code, "negative_liability");
    }

    /// The least cash of every lawful split, in paise.
    fn least_cash(tax: [i64; 3], credit: [i64; 3]) -> i64 {
        let mut best = i64::MAX;
        let ii = credit[0].min(tax[0]);
        for ic in 0..=(credit[0] - ii).min(tax[1]) {
            for is in 0..=(credit[0] - ii - ic).min(tax[2]) {
                for cc in 0..=credit[1].min(tax[1] - ic) {
                    for ci in 0..=(credit[1] - cc).min(tax[0] - ii) {
                        for ss in 0..=credit[2].min(tax[2] - is) {
                            for si in 0..=(credit[2] - ss).min(tax[0] - ii - ci) {
                                let left = credit[0] - ii - ic - is;
                                let others = cc + ci + ss + si;
                                let room = ic < tax[1] || is < tax[2];
                                if left > 0 && others > 0 && room {
                                    continue;
                                }
                                let set = ii + ic + is + others;
                                best = best.min(tax.iter().sum::<i64>() - set);
                            }
                        }
                    }
                }
            }
        }
        best
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(256))]

        /// Property 8: Lawful, minimal-cash set-off. CGST credit never pays
        /// SGST nor the reverse; IGST credit pays IGST first and is used up
        /// before CGST or SGST credit is touched while CGST or SGST is owed;
        /// no more credit is used than there is; no cash is negative; reverse
        /// charge is paid in cash; and no lawful split leaves less cash.
        /// Validates: Requirements 6.2, 6.3, 6.4.
        #[test]
        fn p8_set_off_is_lawful_and_leaves_the_least_cash(
            tax in prop::array::uniform3(0i64..=6),
            credit in prop::array::uniform3(0i64..=6),
            scale in prop::sample::select(vec![1i64, 7, 1_000_003]),
            owed in prop::array::uniform3(0i64..1_000),
        ) {
            let times = |v: [i64; 3]| heads(v[0] * scale, v[1] * scale, v[2] * scale);
            let (t, c) = (times(tax), times(credit));
            let used = set_off(t, c);
            prop_assert!(used.from_cgst.sgst.is_zero() && used.from_sgst.cgst.is_zero());
            prop_assert_eq!(used.from_igst.igst, t.igst.min(c.igst));
            for head in Head::ALL {
                prop_assert!(used.used().get(head) <= c.get(head));
                prop_assert!(used.against().get(head) <= t.get(head));
                for from in [used.from_igst, used.from_cgst, used.from_sgst] {
                    prop_assert!(from.get(head) >= Decimal::ZERO);
                }
            }
            let igst_left = c.igst - used.used().igst;
            let touched = !(used.from_cgst + used.from_sgst).is_zero();
            let room = used.from_igst.cgst < t.cgst || used.from_igst.sgst < t.sgst;
            prop_assert!(igst_left.is_zero() || !touched || !room);
            let left = cash(t, &used);
            prop_assert_eq!(left.total(), heads(least_cash(tax, credit) * scale, 0, 0).total());

            let table = [row("3.1(a)", t), row("3.1(d)", heads(owed[0], owed[1], owed[2]))];
            let (l, _) = compute(&table, c, recorded(Heads::default()));
            prop_assert_eq!(l.cash, left + heads(owed[0], owed[1], owed[2]));
            prop_assert_eq!(l.closing_credit, c - used.used());
            prop_assert!(!l.cash.has_negative() && !l.closing_credit.has_negative());
        }
    }
}
