//! The statutory figures, as data, and the arithmetic on them (requirements 1
//! and 4.5 to 4.8). Pure. Every rate, ceiling and slab is a decimal written as
//! text in a pack; nothing here states a figure of its own.

use std::collections::BTreeMap;

use chrono::{Datelike, NaiveDate};
use rust_decimal::{Decimal, RoundingStrategy};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

/// A decimal that is only ever read from text, so no figure passes through a
/// binary float.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub struct Exact(pub Decimal);

impl Serialize for Exact {
    fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        to.serialize_str(&self.0.to_string())
    }
}

impl<'de> Deserialize<'de> for Exact {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        let text = String::deserialize(from)?;
        Decimal::from_str_exact(&text)
            .map(Exact)
            .map_err(|_| serde::de::Error::custom("not an exact decimal"))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Rounding {
    /// Half a rupee goes up.
    NearestRupee,
    /// Any part of a rupee goes up.
    CeilRupee,
}

impl Rounding {
    pub fn of(self, amount: Decimal) -> Decimal {
        match self {
            Rounding::NearestRupee => {
                amount.round_dp_with_strategy(0, RoundingStrategy::MidpointAwayFromZero)
            }
            Rounding::CeilRupee => amount.ceil(),
        }
    }
}

/// Provident fund, pension and deposit-linked insurance.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PfRule {
    pub employee_rate: Exact,
    /// The employer's whole contribution; the pension share comes out of it.
    pub employer_rate: Exact,
    pub wage_ceiling: Exact,
    pub allow_actual_wage: bool,
    pub eps_rate: Exact,
    pub eps_ceiling: Exact,
    pub edli_rate: Exact,
    pub edli_ceiling: Exact,
    /// Not known: the run says that it was left out.
    pub admin_rate: Option<Exact>,
    pub rounding: Rounding,
}

/// Employees' state insurance.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EsiRule {
    pub employee_rate: Exact,
    pub employer_rate: Exact,
    pub wage_ceiling: Exact,
    /// At or below this average daily wage only the employer pays.
    pub exempt_daily_wage: Exact,
    /// Months in which a contribution period begins, in order.
    pub period_starts: Vec<u32>,
    pub rounding: Rounding,
}

/// Pay above `above` costs `amount`, or what `months` says for a month.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PtSlab {
    pub above: Exact,
    pub amount: Exact,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub months: BTreeMap<u32, Exact>,
}

/// One state's professional tax.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PtRule {
    pub annual_cap: Exact,
    pub categories: BTreeMap<String, Vec<PtSlab>>,
}

/// Income above `above` is taxed at `rate`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Slab {
    pub above: Exact,
    pub rate: Exact,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rebate {
    pub max_income: Exact,
    pub max_rebate: Exact,
    /// Just above `max_income`, tax is no more than the income above it.
    pub marginal_relief: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Regime {
    New,
    Old,
}

impl Regime {
    pub fn as_str(self) -> &'static str {
        match self {
            Regime::New => "NEW",
            Regime::Old => "OLD",
        }
    }

    pub fn parse(raw: &str) -> Option<Regime> {
        [Regime::New, Regime::Old]
            .into_iter()
            .find(|r| r.as_str() == raw)
    }
}

/// Income tax on salary for one regime and one tax year.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SalarySchedule {
    pub regime: Regime,
    /// Applies to an employee who has said nothing.
    pub default: bool,
    pub slabs: Vec<Slab>,
    pub standard_deduction: Exact,
    pub rebate: Rebate,
    /// With relief: tax and surcharge never rise by more than the income above
    /// a threshold.
    pub surcharge: Vec<Slab>,
    pub cess_rate: Exact,
    pub no_pan_rate: Exact,
    /// Income and tax are rounded to this many rupees.
    pub round_to: Exact,
}

/// The day of the month after the wages by which they are paid over.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DueRule {
    pub day: u32,
    /// Another day for the wages of these months.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub wage_months: BTreeMap<u32, u32>,
}

/// One row of a pack.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Rule {
    Pf(PfRule),
    Esi(EsiRule),
    /// Professional tax of a state, by its two letters.
    Pt(String, PtRule),
    Salary(SalarySchedule),
    /// When an authority is paid, by its name.
    Due(String, DueRule),
}

/// A rule and the days it is in force: from `from`, before `until`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dated {
    pub key: String,
    pub from: NaiveDate,
    pub until: Option<NaiveDate>,
    pub rule: Rule,
}

fn share(rate: &Exact) -> bool {
    rate.0 >= Decimal::ZERO && rate.0 <= Decimal::ONE
}

/// Bounds start at zero and rise.
fn rising<'a>(bounds: impl Iterator<Item = &'a Exact>) -> bool {
    let bounds: Vec<Decimal> = bounds.map(|b| b.0).collect();
    bounds.first() == Some(&Decimal::ZERO) && bounds.windows(2).all(|w| w[0] < w[1])
}

impl Rule {
    /// The rule a row holds, or what is wrong with it.
    pub fn parse(key: &str, payload: &Value) -> Result<Rule, String> {
        fn read<T: serde::de::DeserializeOwned>(key: &str, payload: &Value) -> Result<T, String> {
            serde_json::from_value(payload.clone()).map_err(|e| format!("{key}: {e}"))
        }
        let rule = match key.split_once('.') {
            None if key == "pf" => Rule::Pf(read(key, payload)?),
            None if key == "esi" => Rule::Esi(read(key, payload)?),
            Some(("pt", state)) if state.len() == 2 => {
                Rule::Pt(state.to_uppercase(), read(key, payload)?)
            }
            Some(("salary", _)) => Rule::Salary(read(key, payload)?),
            Some(("due", authority)) => Rule::Due(authority.to_uppercase(), read(key, payload)?),
            _ => return Err(format!("{key}: unknown rule")),
        };
        match rule.wrong(key) {
            Some(why) => Err(format!("{key}: {why}")),
            None => Ok(rule),
        }
    }

    pub fn payload(&self) -> Value {
        let value = match self {
            Rule::Pf(r) => serde_json::to_value(r),
            Rule::Esi(r) => serde_json::to_value(r),
            Rule::Pt(_, r) => serde_json::to_value(r),
            Rule::Salary(r) => serde_json::to_value(r),
            Rule::Due(_, r) => serde_json::to_value(r),
        };
        value.unwrap_or(Value::Null)
    }

    fn wrong(&self, key: &str) -> Option<&'static str> {
        let zero = Decimal::ZERO;
        let month = |m: &u32| (1..=12).contains(m);
        match self {
            Rule::Pf(r) => {
                let rates = [
                    &r.employee_rate,
                    &r.employer_rate,
                    &r.eps_rate,
                    &r.edli_rate,
                ];
                if !rates.into_iter().chain(&r.admin_rate).all(share) {
                    return Some("a rate is not between 0 and 1");
                }
                let ceilings = [&r.wage_ceiling, &r.eps_ceiling, &r.edli_ceiling];
                if ceilings.into_iter().any(|c| c.0 <= zero) {
                    return Some("a ceiling is not above zero");
                }
                (r.eps_rate > r.employer_rate || r.eps_ceiling > r.wage_ceiling)
                    .then_some("the pension share is more than the employer pays")
            }
            Rule::Esi(r) => {
                if ![&r.employee_rate, &r.employer_rate].into_iter().all(share) {
                    return Some("a rate is not between 0 and 1");
                }
                if r.wage_ceiling.0 <= zero || r.exempt_daily_wage.0 < zero {
                    return Some("a ceiling is not above zero");
                }
                let ordered = r.period_starts.windows(2).all(|w| w[0] < w[1]);
                (r.period_starts.is_empty() || !ordered || !r.period_starts.iter().all(month))
                    .then_some("the contribution periods are not months in order")
            }
            Rule::Pt(_, r) => {
                if r.annual_cap.0 < zero || !r.categories.contains_key("DEFAULT") {
                    return Some("needs a cap and a DEFAULT category");
                }
                for slabs in r.categories.values() {
                    if !rising(slabs.iter().map(|s| &s.above)) {
                        return Some("the slabs do not rise from zero");
                    }
                    let negative = slabs
                        .iter()
                        .any(|s| s.amount.0 < zero || s.months.values().any(|a| a.0 < zero));
                    if negative || !slabs.iter().all(|s| s.months.keys().all(month)) {
                        return Some("an amount or month is wrong");
                    }
                }
                None
            }
            Rule::Salary(r) => {
                let regime = r.regime.as_str().to_lowercase();
                if key.split('.').nth(1) != Some(regime.as_str()) {
                    return Some("the key names another regime");
                }
                if !rising(r.slabs.iter().map(|s| &s.above)) {
                    return Some("the slabs do not rise from zero");
                }
                let bands: Vec<Decimal> = r.surcharge.iter().map(|s| s.above.0).collect();
                if bands.iter().any(|b| *b <= zero) || !bands.windows(2).all(|w| w[0] < w[1]) {
                    return Some("the surcharge bands do not rise");
                }
                let rates = r.slabs.iter().chain(&r.surcharge).map(|s| &s.rate);
                if !rates.chain([&r.cess_rate, &r.no_pan_rate]).all(share) {
                    return Some("a rate is not between 0 and 1");
                }
                let rebate = &r.rebate;
                (r.standard_deduction.0 < zero
                    || rebate.max_income.0 < zero
                    || rebate.max_rebate.0 < zero
                    || r.round_to.0 <= zero)
                    .then_some("an amount is below zero")
            }
            Rule::Due(_, r) => {
                let day = |d: &u32| (1..=31).contains(d);
                let fine = day(&r.day)
                    && r.wage_months.keys().all(month)
                    && r.wage_months.values().all(day);
                (!fine).then_some("a day or month is wrong")
            }
        }
    }
}

/// The rules in force on one day.
#[derive(Debug, Clone, Default)]
pub struct InForce<'r> {
    pub pf: Option<&'r PfRule>,
    pub esi: Option<&'r EsiRule>,
    pub pt: BTreeMap<&'r str, &'r PtRule>,
    pub salary: Vec<&'r SalarySchedule>,
    pub due: BTreeMap<&'r str, &'r DueRule>,
}

/// What applies on `day` (requirement 1.5: the last day of the pay period).
pub fn on(rules: &[Dated], day: NaiveDate) -> InForce<'_> {
    let mut found = InForce::default();
    for dated in rules
        .iter()
        .filter(|d| d.from <= day && d.until.is_none_or(|until| day < until))
    {
        match &dated.rule {
            Rule::Pf(r) => found.pf = Some(r),
            Rule::Esi(r) => found.esi = Some(r),
            Rule::Pt(state, r) => {
                found.pt.insert(state, r);
            }
            Rule::Salary(r) => found.salary.push(r),
            Rule::Due(authority, r) => {
                found.due.insert(authority, r);
            }
        }
    }
    found
}

/// Two rows of one key in force on the same day, if any.
pub fn overlap(rules: &[Dated]) -> Option<&str> {
    rules.iter().enumerate().find_map(|(at, a)| {
        rules[at + 1..]
            .iter()
            .any(|b| {
                a.key == b.key
                    && a.until.is_none_or(|until| b.from < until)
                    && b.until.is_none_or(|until| a.from < until)
            })
            .then_some(a.key.as_str())
    })
}

/// A month's provident fund.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Pf {
    pub employee: Decimal,
    /// The employer's part that goes to the fund, and to pensions.
    pub employer_epf: Decimal,
    pub employer_eps: Decimal,
    pub edli: Decimal,
    pub admin: Decimal,
}

impl Pf {
    pub fn employer(&self) -> Decimal {
        self.employer_epf + self.employer_eps + self.edli + self.admin
    }
}

impl PfRule {
    /// `on_actual`: contributions are on the whole wage, not up to the ceiling.
    pub fn of(&self, wage: Decimal, on_actual: bool) -> Pf {
        let base = if on_actual && self.allow_actual_wage {
            wage
        } else {
            wage.min(self.wage_ceiling.0)
        };
        let round = |amount: Decimal| self.rounding.of(amount);
        let employer = round(self.employer_rate.0 * base);
        let eps = round(self.eps_rate.0 * wage.min(self.eps_ceiling.0)).min(employer);
        Pf {
            employee: round(self.employee_rate.0 * base),
            employer_epf: employer - eps,
            employer_eps: eps,
            edli: round(self.edli_rate.0 * wage.min(self.edli_ceiling.0)),
            admin: self.admin_rate.map_or(Decimal::ZERO, |r| round(r.0 * base)),
        }
    }
}

impl EsiRule {
    /// Employee's and employer's share of a covered month.
    pub fn of(&self, wage: Decimal, paid_days: Decimal) -> (Decimal, Decimal) {
        if wage <= Decimal::ZERO || paid_days <= Decimal::ZERO {
            return (Decimal::ZERO, Decimal::ZERO);
        }
        let employer = self.rounding.of(self.employer_rate.0 * wage);
        // Compared without dividing, so nothing is rounded.
        if wage <= self.exempt_daily_wage.0 * paid_days {
            return (Decimal::ZERO, employer);
        }
        (self.rounding.of(self.employee_rate.0 * wage), employer)
    }

    /// First day of the contribution period a month is in.
    pub fn period_start(&self, month: NaiveDate) -> NaiveDate {
        let starts = &self.period_starts;
        let (year, start) = match starts.iter().rev().find(|s| **s <= month.month()) {
            Some(start) => (month.year(), *start),
            None => (month.year() - 1, *starts.last().unwrap_or(&1)),
        };
        NaiveDate::from_ymd_opt(year, start, 1).unwrap_or(month)
    }
}

impl PtRule {
    /// A month's tax, within what is left of the year's cap. `None`: the state
    /// has no such category.
    pub fn of(
        &self,
        category: &str,
        wage: Decimal,
        month: u32,
        paid_this_year: Decimal,
    ) -> Option<Decimal> {
        let slabs = self.categories.get(category)?;
        let Some(slab) = slabs.iter().rev().find(|s| wage > s.above.0) else {
            return Some(Decimal::ZERO);
        };
        let amount = slab.months.get(&month).unwrap_or(&slab.amount).0;
        let left = (self.annual_cap.0 - paid_this_year).max(Decimal::ZERO);
        Some(amount.min(left))
    }
}

/// `amount` in the bands above each bound, at that band's rate.
fn banded(slabs: &[Slab], income: Decimal) -> Decimal {
    slabs
        .iter()
        .enumerate()
        .map(|(at, slab)| {
            let top = slabs
                .get(at + 1)
                .map_or(income, |next| income.min(next.above.0));
            (top - slab.above.0).max(Decimal::ZERO) * slab.rate.0
        })
        .sum()
}

impl SalarySchedule {
    fn rounded(&self, amount: Decimal) -> Decimal {
        (amount / self.round_to.0).round_dp_with_strategy(0, RoundingStrategy::MidpointAwayFromZero)
            * self.round_to.0
    }

    /// Tax after the rebate, with its relief.
    fn after_rebate(&self, income: Decimal) -> Decimal {
        let tax = banded(&self.slabs, income);
        let rebated = |tax: Decimal| (tax - self.rebate.max_rebate.0).max(Decimal::ZERO);
        let above = income - self.rebate.max_income.0;
        if above <= Decimal::ZERO {
            rebated(tax)
        } else if self.rebate.marginal_relief {
            // What is paid at the limit (nothing, for the figures in force) and
            // the income above it.
            tax.min(rebated(banded(&self.slabs, self.rebate.max_income.0)) + above)
        } else {
            tax
        }
    }

    /// Tax and surcharge, with the surcharge's relief, before cess.
    pub fn tax_and_surcharge(&self, income: Decimal) -> Decimal {
        let tax = self.after_rebate(income);
        match self.surcharge.iter().rposition(|s| income > s.above.0) {
            None => tax,
            Some(at) => {
                let band = &self.surcharge[at];
                let full = tax * (Decimal::ONE + band.rate.0);
                // At the threshold itself only the band below applies.
                let at_threshold = self.tax_and_surcharge(band.above.0);
                full.min(at_threshold + (income - band.above.0))
            }
        }
    }

    /// The year's tax on taxable salary after deductions.
    pub fn annual_tax(&self, taxable: Decimal) -> Decimal {
        let income = self.rounded(taxable.max(Decimal::ZERO));
        self.rounded(self.tax_and_surcharge(income) * (Decimal::ONE + self.cess_rate.0))
    }
}

/// What income tax on a month's salary is worked out from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TaxFacts {
    /// This tax year's earlier months, here and at a previous employer.
    pub taxable_before: Decimal,
    pub tax_before: Decimal,
    /// This month, and each later month of the year if nothing changes.
    pub taxable_now: Decimal,
    pub taxable_monthly: Decimal,
    /// Months left in the year or until the employee leaves, this one included.
    pub months_left: u32,
    pub other_income: Decimal,
    /// Declared deductions; only the old regime has them.
    pub deductions: Decimal,
    pub has_pan: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MonthsTax {
    pub amount: Decimal,
    pub annual_tax: Decimal,
    /// The year's estimate the tax is on.
    pub taxable_year: Decimal,
    /// Deducted at the higher rate for want of a PAN.
    pub no_pan_rate: bool,
}

/// Income tax to keep back this month (requirement 4.8).
pub fn months_tax(schedule: &SalarySchedule, facts: &TaxFacts) -> MonthsTax {
    let months = Decimal::from(facts.months_left.max(1));
    let mut year = facts.taxable_before
        + facts.taxable_now
        + facts.taxable_monthly * (months - Decimal::ONE)
        + facts.other_income
        - schedule.standard_deduction.0;
    if schedule.regime == Regime::Old {
        year -= facts.deductions;
    }
    let taxable_year = year.max(Decimal::ZERO);
    let annual_tax = schedule.annual_tax(taxable_year);
    let left = (annual_tax - facts.tax_before).max(Decimal::ZERO);
    let regular = Rounding::NearestRupee.of(left / months);
    if facts.has_pan || annual_tax == Decimal::ZERO {
        return MonthsTax {
            amount: regular,
            annual_tax,
            taxable_year,
            no_pan_rate: false,
        };
    }
    let higher = Rounding::NearestRupee.of(schedule.no_pan_rate.0 * facts.taxable_now);
    MonthsTax {
        amount: regular.max(higher),
        annual_tax,
        taxable_year,
        no_pan_rate: higher > regular,
    }
}

/// `2026-27` for any day from April 2026 to March 2027.
pub fn tax_year(day: NaiveDate) -> (String, NaiveDate, NaiveDate) {
    let first = if day.month() >= 4 {
        day.year()
    } else {
        day.year() - 1
    };
    let april = |year| NaiveDate::from_ymd_opt(year, 4, 1).unwrap_or(day);
    (
        format!("{first}-{:02}", (first + 1).rem_euclid(100)),
        april(first),
        april(first + 1),
    )
}

/// The day a month's contribution is due (`wages` its first day).
pub fn due_on(rule: &DueRule, wages: NaiveDate) -> NaiveDate {
    let next = wages + chrono::Months::new(1);
    let day = rule.wage_months.get(&wages.month()).unwrap_or(&rule.day);
    next.with_day(*day)
        .unwrap_or_else(|| super::month_end(next))
}
