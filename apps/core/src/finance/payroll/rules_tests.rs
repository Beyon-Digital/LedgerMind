//! The statutory arithmetic and a computed line: worked examples with the
//! bundled figures, and the properties of the spec for any figures.

use std::collections::BTreeMap;

use chrono::{Datelike, Months, NaiveDate};
use proptest::prelude::*;
use rust_decimal::Decimal;
use serde_json::json;
use uuid::Uuid;

use super::compute::{employed_days, line, prorated, Facts, Inputs};
use super::pack::bundled_rules;
use super::rules::*;
use super::runs::Line;
use super::structure::Component;
use super::{month_end, Pay};

fn day(y: i32, m: u32, d: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, d).unwrap()
}

fn rupees(n: i64) -> Decimal {
    Decimal::from(n)
}

fn paise(n: i64) -> Decimal {
    Decimal::new(n, 2)
}

fn exact(n: i64, scale: u32) -> Exact {
    Exact(Decimal::new(n, scale))
}

fn schedule(regime: Regime) -> SalarySchedule {
    let rules = bundled_rules();
    let found = on(&rules, day(2026, 12, 31));
    (*found.salary.iter().find(|s| s.regime == regime).unwrap()).clone()
}

// --- worked examples -------------------------------------------------------

#[test]
fn income_tax_by_hand() {
    let new = schedule(Regime::New);
    // 18 lakh less the standard deduction: 20,000 + 40,000 + 60,000 + 25,000,
    // and 4 per cent on it.
    assert_eq!(new.annual_tax(rupees(1_725_000)), rupees(150_800));
    // Nothing up to 12 lakh, and just above it no more than the excess.
    assert_eq!(new.annual_tax(rupees(1_200_000)), Decimal::ZERO);
    assert_eq!(new.annual_tax(rupees(1_210_000)), rupees(10_400));
    // Just above 50 lakh the surcharge is held to the excess.
    assert_eq!(new.annual_tax(rupees(5_010_000)), rupees(1_133_600));
    let old = schedule(Regime::Old);
    assert_eq!(old.annual_tax(rupees(500_000)), Decimal::ZERO);
    // No relief just above: 12,500 + 2,000, and cess.
    assert_eq!(old.annual_tax(rupees(510_000)), rupees(15_080));
}

fn component(code: &str, pf: bool) -> (String, Component) {
    (
        code.to_string(),
        Component {
            code: code.to_string(),
            name: code.to_lowercase(),
            earning: code != "LOAN",
            pf_wage: pf,
            esi_wage: code != "LOAN",
            pt_wage: code != "LOAN",
            taxable: code != "LOAN",
            prorate: code != "LOAN",
        },
    )
}

fn components() -> BTreeMap<String, Component> {
    [
        component("BASIC", true),
        component("HRA", false),
        component("LOAN", false),
    ]
    .into_iter()
    .collect()
}

fn employee(basic: i64, hra: i64) -> Facts {
    Facts {
        employee_id: Uuid::from_u128(1),
        work_state: Some("MH".into()),
        pt_category: "DEFAULT".into(),
        pf_member: true,
        uan: Some("100123456789".into()),
        has_pan: true,
        has_bank: true,
        monthly: Some(
            [
                ("BASIC".to_string(), rupees(basic)),
                ("HRA".to_string(), rupees(hra)),
            ]
            .into(),
        ),
        ..Facts::default()
    }
}

fn december(facts: &Facts, inputs: &Inputs) -> Line {
    let rules = bundled_rules();
    let month = day(2026, 12, 1);
    line(
        month,
        facts,
        inputs,
        &components(),
        &on(&rules, month_end(month)),
    )
}

fn codes(line: &Line) -> Vec<String> {
    line.exceptions
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["code"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn a_month_by_hand() {
    let line = december(&employee(30_000, 20_000), &Inputs::default());
    // PF on 25,000: 3,000 each, of the employer's 2,083 to pensions, and 125 of
    // insurance. No ESI above 21,000. Six lakh a year is not taxed.
    let expected = Pay {
        gross: rupees(50_000),
        pf_employee: rupees(3_000),
        professional_tax: rupees(200),
        net: rupees(46_800),
        pf_employer: rupees(3_125),
        ..Pay::default()
    };
    assert_eq!(line.pay.json(), expected.json());
    assert_eq!(line.trace["pf"]["employer_eps"], "2083.0000");
    assert_eq!(line.trace["pf"]["employer_epf"], "917.0000");
    assert_eq!(codes(&line), ["pf_admin_charge_left_out"]);
}

#[test]
fn unpaid_days_one_offs_and_a_loan() {
    let mut facts = employee(15_000, 3_600);
    facts.joined_on = Some(day(2026, 12, 2));
    let inputs = Inputs {
        lop_days: Decimal::new(15, 1),
        one_offs: [
            ("HRA".to_string(), rupees(1_000)),
            ("LOAN".to_string(), rupees(500)),
        ]
        .into(),
    };
    let line = december(&facts, &inputs);
    // 28.5 of 31 days: 13,790.32 and 3,309.68, with 1,000 more.
    assert_eq!(line.pay.gross, paise(1_810_000));
    // ESI on 18,100: 135.75 and 588.25, up to the rupee.
    assert_eq!(line.pay.esi_employee, rupees(136));
    assert_eq!(line.pay.esi_employer, rupees(589));
    // PF on 13,790.32: 1,654.84.
    assert_eq!(line.pay.pf_employee, rupees(1_655));
    assert_eq!(line.pay.other_deductions, rupees(500));
    assert_eq!(line.pay.net, line.pay.gross - line.pay.deductions());
    assert_eq!(line.trace["paid_days"], "28.5");
}

#[test]
fn what_is_missing_is_said_and_what_must_be_there_stops() {
    let bare = Facts {
        employee_id: Uuid::from_u128(2),
        pt_category: "DEFAULT".into(),
        pf_member: true,
        ..Facts::default()
    };
    let line = december(&bare, &Inputs::default());
    assert_eq!(
        codes(&line),
        [
            "no_assignment",
            "uan_missing",
            "pf_admin_charge_left_out",
            "work_state_missing",
            "pan_missing",
            "beneficiary_missing"
        ]
    );
    assert_eq!(line.pay, Pay::default());

    let mut elsewhere = employee(200_000, 0);
    elsewhere.work_state = Some("TN".into());
    elsewhere.has_pan = false;
    // Taxed for the year, and all of it kept back already.
    elsewhere.taxable_before = rupees(1_600_000);
    elsewhere.tax_before = rupees(292_500);
    let line = december(&elsewhere, &Inputs::default());
    let found = codes(&line);
    assert!(found.contains(&"pt_figures_missing".to_string()));
    assert!(found.contains(&"pan_missing_higher_rate".to_string()));
    assert_eq!(line.pay.income_tax, rupees(40_000));
}

#[test]
fn figures_are_those_of_the_last_day_of_the_month() {
    let rules = bundled_rules();
    assert!(on(&rules, day(2026, 9, 16)).pf.is_none());
    assert!(on(&rules, day(2026, 9, 17)).pf.is_some());
    // The next tax year has no schedule until there is a new version.
    assert_eq!(on(&rules, day(2027, 3, 31)).salary.len(), 2);
    assert!(on(&rules, day(2027, 4, 1)).salary.is_empty());
}

#[test]
fn due_dates_follow_the_month_of_the_wages() {
    let rules = bundled_rules();
    let due = on(&rules, day(2026, 12, 31)).due;
    assert_eq!(due_on(due["TDS"], day(2026, 12, 1)), day(2027, 1, 7));
    assert_eq!(due_on(due["TDS"], day(2027, 3, 1)), day(2027, 4, 30));
    assert_eq!(due_on(due["PF"], day(2026, 12, 1)), day(2027, 1, 15));
    let late = DueRule {
        day: 31,
        wage_months: BTreeMap::new(),
    };
    assert_eq!(due_on(&late, day(2027, 1, 1)), day(2027, 2, 28));
}

#[test]
fn tax_years_run_from_april() {
    assert_eq!(tax_year(day(2027, 3, 31)).0, "2026-27");
    assert_eq!(
        tax_year(day(2099, 4, 1)),
        ("2099-00".to_string(), day(2099, 4, 1), day(2100, 4, 1))
    );
}

// --- properties --------------------------------------------------------------

fn rate() -> impl Strategy<Value = Exact> {
    (0i64..=10_000).prop_map(|n| exact(n, 4))
}

/// Bounds from zero upwards, whole rupees.
fn bounds(most: usize) -> impl Strategy<Value = Vec<i64>> {
    proptest::collection::btree_set(1i64..5_000_000, 0..most)
        .prop_map(|set| std::iter::once(0).chain(set).collect())
}

fn pf_rule() -> impl Strategy<Value = PfRule> {
    (
        (rate(), 1i64..=10_000, 0i64..=10_000, rate()),
        (1i64..100_000, 1i64..=100, 1i64..100_000),
        proptest::option::of(rate()),
        any::<bool>(),
    )
        .prop_map(
            |((employee, employer, eps, edli), (ceiling, part, edli_ceiling), admin, actual)| {
                PfRule {
                    employee_rate: employee,
                    employer_rate: exact(employer, 4),
                    wage_ceiling: exact(ceiling, 0),
                    allow_actual_wage: actual,
                    eps_rate: exact(eps.min(employer), 4),
                    eps_ceiling: exact((ceiling * part / 100).max(1), 0),
                    edli_rate: edli,
                    edli_ceiling: exact(edli_ceiling, 0),
                    admin_rate: admin,
                    rounding: Rounding::NearestRupee,
                }
            },
        )
}

fn pt_rule() -> impl Strategy<Value = PtRule> {
    (
        bounds(5),
        proptest::collection::vec((0i64..400, 0i64..400), 5),
        1u32..=12,
        0i64..4_000,
    )
        .prop_map(|(bounds, mut amounts, month, cap)| {
            // Tax rises with pay, each month on its own.
            let (mut plain, mut special) = (0, 0);
            for (a, b) in &mut amounts {
                plain += *a;
                special += *b;
                (*a, *b) = (plain, special);
            }
            let slabs = bounds
                .iter()
                .zip(amounts)
                .map(|(above, (amount, special))| PtSlab {
                    above: exact(*above, 0),
                    amount: exact(amount, 0),
                    months: [(month, exact(special, 0))].into(),
                })
                .collect();
            PtRule {
                annual_cap: exact(cap, 0),
                categories: [("DEFAULT".to_string(), slabs)].into(),
            }
        })
}

fn salary_rule() -> impl Strategy<Value = SalarySchedule> {
    (
        (bounds(6), proptest::collection::vec(0i64..1_500, 6)),
        (0i64..100_000, 0i64..2_000_000, 0i64..100_000),
        proptest::collection::btree_map(1_000_000i64..60_000_000, 1i64..1_500, 0..4),
        (0i64..=1_000, 0i64..=4_000),
        any::<bool>(),
    )
        .prop_map(
            |((bounds, steps), (deduction, max_income, max_rebate), bands, (cess, no_pan), old)| {
                let rising = |steps: Vec<i64>| {
                    let mut at = 0;
                    steps
                        .into_iter()
                        .map(|s| {
                            at += s;
                            exact(at, 4)
                        })
                        .collect::<Vec<_>>()
                };
                let slab = |(above, rate): (i64, Exact)| Slab {
                    above: exact(above, 0),
                    rate,
                };
                let band_rates = rising(bands.values().copied().collect());
                SalarySchedule {
                    regime: if old { Regime::Old } else { Regime::New },
                    default: true,
                    slabs: bounds.into_iter().zip(rising(steps)).map(slab).collect(),
                    standard_deduction: exact(deduction, 0),
                    rebate: Rebate {
                        max_income: exact(max_income, 0),
                        max_rebate: exact(max_rebate, 0),
                        marginal_relief: true,
                    },
                    surcharge: bands.into_keys().zip(band_rates).map(slab).collect(),
                    cess_rate: exact(cess, 4),
                    no_pan_rate: exact(no_pan, 4),
                    round_to: exact(10, 0),
                }
            },
        )
}

fn config() -> ProptestConfig {
    ProptestConfig {
        cases: 256,
        failure_persistence: None,
        ..ProptestConfig::default()
    }
}

proptest! {
    #![proptest_config(config())]

    /// Property 1: any valid rule, written out and read back, is the same rule,
    /// every figure to its last digit; the same figure as a number is refused.
    /// Validates: Requirements 1.4, 1.6
    #[test]
    fn property_1_a_rule_survives_being_stored(
        pf in pf_rule(), pt in pt_rule(), salary in salary_rule(),
    ) {
        let key = format!("salary.{}.2026-27", salary.regime.as_str().to_lowercase());
        for (key, rule) in [
            ("pf", Rule::Pf(pf.clone())),
            ("pt.mh", Rule::Pt("MH".into(), pt)),
            (key.as_str(), Rule::Salary(salary)),
        ] {
            let stored: serde_json::Value =
                serde_json::from_str(&rule.payload().to_string()).unwrap();
            prop_assert_eq!(Rule::parse(key, &stored), Ok(rule));
        }
        let mut number = Rule::Pf(pf).payload();
        number["employee_rate"] = json!(0.12);
        prop_assert!(Rule::parse("pf", &number).is_err());
    }

    /// Property 5: of rows that follow one another, the one in force is the one
    /// whose window holds the day, and none is when no window does.
    /// Validates: Requirement 1.5
    #[test]
    fn property_5_the_rule_in_force_holds_the_day(
        lengths in proptest::collection::vec(1i64..400, 1..6),
        gap in 0i64..60,
        ask in 0i64..3_000,
        rule in pf_rule(),
    ) {
        let start = day(2024, 1, 1);
        let mut from = start;
        let mut rules = Vec::new();
        for (at, length) in lengths.iter().enumerate() {
            let until = from + chrono::Duration::days(*length);
            let rule = PfRule { wage_ceiling: exact(1_000_000 + at as i64, 0), ..rule.clone() };
            rules.push(Dated { key: "pf".into(), from, until: Some(until), rule: Rule::Pf(rule) });
            from = until + chrono::Duration::days(gap);
        }
        prop_assert_eq!(overlap(&rules), None);
        let asked = start + chrono::Duration::days(ask);
        let expected = rules.iter().position(|r| r.from <= asked && Some(asked) < r.until);
        let found = on(&rules, asked).pf.map(|r| r.wage_ceiling.0 - rupees(1_000_000));
        prop_assert_eq!(found, expected.map(|at| rupees(at as i64)));
        let mut twice = rules.clone();
        twice.push(Dated { until: None, ..rules[0].clone() });
        prop_assert_eq!(overlap(&twice), Some("pf"));
    }

    /// Property 6: a part of a month is between nothing and all of it, never
    /// less for more days, all of it for every day, and in whole paise.
    /// Validates: Requirement 4.4
    #[test]
    fn property_6_proration(
        monthly in 0i64..100_000_000, days in 28u32..=31, a in 0i64..=62, b in 0i64..=62,
    ) {
        let monthly = paise(monthly);
        let half = |n: i64| Decimal::new(n * 5, 1).min(Decimal::from(days));
        let (few, many) = (half(a.min(b)), half(a.max(b)));
        let (less, more) = (prorated(monthly, few, days), prorated(monthly, many, days));
        prop_assert!(Decimal::ZERO <= less && less <= more && more <= monthly);
        prop_assert_eq!(prorated(monthly, Decimal::from(days), days), monthly);
        prop_assert_eq!(prorated(monthly, Decimal::ZERO, days), Decimal::ZERO);
        prop_assert!(less.scale() <= 2);
    }

    /// Property 7: provident fund is each rate on the capped wage (or the whole
    /// one, where allowed and chosen), the pension share never exceeds its own
    /// ceiling, and the employer's parts add up to the employer's rate.
    /// Validates: Requirement 4.5
    #[test]
    fn property_7_provident_fund(
        rule in pf_rule(), wage in 0i64..20_000_000, on_actual in any::<bool>(),
    ) {
        let wage = paise(wage);
        let found = rule.of(wage, on_actual);
        let base = if on_actual && rule.allow_actual_wage { wage } else { wage.min(rule.wage_ceiling.0) };
        let round = |amount| Rounding::NearestRupee.of(amount);
        prop_assert_eq!(found.employee, round(rule.employee_rate.0 * base));
        prop_assert_eq!(found.employer_epf + found.employer_eps, round(rule.employer_rate.0 * base));
        prop_assert!(found.employer_eps <= round(rule.eps_rate.0 * rule.eps_ceiling.0));
        prop_assert!(found.employer_epf >= Decimal::ZERO);
        let parts = found.employer_epf + found.employer_eps + found.edli + found.admin;
        prop_assert_eq!(found.employer(), parts);
        prop_assert_eq!(rule.of(Decimal::ZERO, on_actual), Pf::default());
    }

    /// Property 8: whoever was covered in the first month of a contribution
    /// period is covered to its end whatever they earn, whoever was not is not,
    /// shares are whole rupees rounded up, and a low daily wage costs the
    /// employee nothing.
    /// Validates: Requirement 4.6
    #[test]
    fn property_8_state_insurance(
        first in 1i64..40_000, wages in proptest::collection::vec(1i64..40_000, 6),
        started in 0u32..12,
    ) {
        let rules = bundled_rules();
        let start = day(2026, 12, 1) + Months::new(started);
        let rule = on(&rules, day(2026, 12, 31)).esi.unwrap().clone();
        let period = rule.period_start(start);
        prop_assert!(period <= start && start < period + Months::new(6));
        prop_assert!([4, 10].contains(&period.month()));
        let in_force = InForce { esi: Some(&rule), ..on(&rules, day(2026, 12, 31)) };
        for wage in wages {
            let facts = Facts {
                pf_member: false,
                esi_first_wage: Some(rupees(first)),
                ..employee(wage, 0)
            };
            let found = line(day(2026, 12, 1), &facts, &Inputs::default(), &components(), &in_force);
            let covered = rupees(first) <= rule.wage_ceiling.0;
            prop_assert_eq!(found.pay.esi_employer > Decimal::ZERO, covered);
            if covered {
                prop_assert_eq!(found.pay.esi_employer, (rule.employer_rate.0 * rupees(wage)).ceil());
                let low = rupees(wage) <= rule.exempt_daily_wage.0 * rupees(31);
                prop_assert_eq!(found.pay.esi_employee.is_zero(), low);
            } else {
                prop_assert!(found.pay.esi_employee.is_zero());
            }
        }
    }

    /// Property 9: professional tax never falls as pay rises, a month's own
    /// amounts apply in that month only, and a year never costs more than the
    /// cap.
    /// Validates: Requirement 4.7
    #[test]
    fn property_9_professional_tax(
        rule in pt_rule(), wages in proptest::collection::vec(0i64..6_000_000, 12),
        a in 0i64..6_000_000, b in 0i64..6_000_000, month in 1u32..=12,
    ) {
        let of = |wage: i64| rule.of("DEFAULT", rupees(wage), month, Decimal::ZERO).unwrap();
        prop_assert!(of(a.min(b)) <= of(a.max(b)));
        let slabs = &rule.categories["DEFAULT"];
        if let Some(slab) = slabs.iter().rev().find(|s| rupees(a) > s.above.0) {
            let amount = slab.months.get(&month).unwrap_or(&slab.amount).0;
            prop_assert_eq!(of(a), amount.min(rule.annual_cap.0));
        }
        let mut year = Decimal::ZERO;
        for (month, wage) in (1u32..=12).zip(wages) {
            year += rule.of("DEFAULT", rupees(wage), month, year).unwrap();
        }
        prop_assert!(year <= rule.annual_cap.0);
        prop_assert_eq!(rule.of("OTHER", rupees(a), month, Decimal::ZERO), None);
    }

    /// Property 10: a year's tax never falls as income rises, and above the
    /// rebate or a surcharge threshold it rises by no more than the income does;
    /// twelve equal months keep back exactly the year's tax; and without a PAN a
    /// month keeps back at least the higher rate, unless the year is not taxed.
    /// Validates: Requirements 1.8, 4.8
    #[test]
    fn property_10_income_tax(
        rule in salary_rule(), a in 0i64..70_000_000, b in 0i64..70_000_000,
        monthly in 0i64..6_000_000, over in 1i64..5_000,
    ) {
        let (less, more) = (rupees(a.min(b)), rupees(a.max(b)));
        prop_assert!(rule.annual_tax(less) <= rule.annual_tax(more));
        let over = rupees(over);
        let rise = |at: Decimal| rule.tax_and_surcharge(at + over) - rule.tax_and_surcharge(at);
        for band in &rule.surcharge {
            prop_assert!(rise(band.above.0) <= over);
        }
        // A surcharge below the rebate's limit would be on top of it.
        let limit = rule.rebate.max_income.0;
        if rule.surcharge.iter().all(|band| band.above.0 >= limit + over) {
            prop_assert!(rise(limit) <= over);
        }

        let monthly = rupees(monthly);
        let mut facts = TaxFacts {
            taxable_now: monthly,
            taxable_monthly: monthly,
            has_pan: true,
            ..TaxFacts::default()
        };
        for left in (1..=12u32).rev() {
            facts.months_left = left;
            let month = months_tax(&rule, &facts);
            prop_assert!(month.amount >= Decimal::ZERO);
            let bare = months_tax(&rule, &TaxFacts { has_pan: false, ..facts });
            if month.annual_tax.is_zero() {
                prop_assert_eq!(bare.amount, month.amount);
            } else {
                let higher = Rounding::NearestRupee.of(rule.no_pan_rate.0 * monthly);
                prop_assert_eq!(bare.amount, month.amount.max(higher));
            }
            facts.tax_before += month.amount;
            facts.taxable_before += monthly;
        }
        let year = (monthly * rupees(12) - rule.standard_deduction.0).max(Decimal::ZERO);
        prop_assert_eq!(facts.tax_before, rule.annual_tax(year));
    }

    /// Property 11: the same facts give the same line to the last character,
    /// inputs survive being stored, and a day or a rupee more or less gives
    /// another line.
    /// Validates: Requirements 4.2, 4.3, 4.13, 4.14
    #[test]
    fn property_11_a_line_follows_from_its_facts(
        basic in 1_000i64..300_000, hra in 0i64..200_000, halves in 0i64..40,
        extra in 0i64..100_000, joined in proptest::option::of(1u32..=31),
    ) {
        let mut facts = employee(basic, hra);
        facts.joined_on = joined.map(|d| day(2026, 12, d));
        let inputs = Inputs {
            lop_days: Decimal::new(halves * 5, 1),
            one_offs: [("HRA".to_string(), paise(extra))].into(),
        };
        let shown = |l: &Line| {
            format!("{} {} {} {} {}", l.pay.json(), l.inputs, l.components, l.exceptions, l.trace)
        };
        let once = december(&facts, &inputs);
        prop_assert_eq!(shown(&once), shown(&december(&facts, &inputs)));
        prop_assert_eq!(Inputs::parse(&once.inputs), Some(inputs.clone()));
        prop_assert_eq!(once.pay.net, once.pay.gross - once.pay.deductions());
        let employed = employed_days(day(2026, 12, 1), facts.joined_on, None);
        prop_assert_eq!(employed, 32 - joined.unwrap_or(1));

        let mut more = inputs.clone();
        more.lop_days += Decimal::new(5, 1);
        prop_assert_ne!(shown(&once), shown(&december(&facts, &more)));
        let mut raised = facts.clone();
        raised.taxable_before += Decimal::ONE;
        raised.basis = json!({"taxable_before": "1"});
        prop_assert_ne!(shown(&once), shown(&december(&raised, &inputs)));
    }
}
