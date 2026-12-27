//! One employee's month (requirements 4.3 to 4.10). Pure: the same facts and
//! the same figures always give the same line.

use std::collections::BTreeMap;

use chrono::{Datelike, NaiveDate};
use rust_decimal::{Decimal, RoundingStrategy};
use serde_json::{json, Value};
use uuid::Uuid;

use super::rules::{months_tax, tax_year, InForce, Regime, TaxFacts};
use super::runs::Line;
use super::structure::Component;
use super::{month_end, Pay};
use crate::render::format_money;

/// What a person gave for this month.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Inputs {
    /// Days not paid; halves are allowed.
    pub lop_days: Decimal,
    /// Component code and amount, added to the month as they are.
    pub one_offs: BTreeMap<String, Decimal>,
}

impl Inputs {
    pub fn json(&self) -> Value {
        let one_offs: BTreeMap<&str, String> = self
            .one_offs
            .iter()
            .map(|(code, amount)| (code.as_str(), format_money(amount)))
            .collect();
        json!({"lop_days": self.lop_days.normalize().to_string(), "one_offs": one_offs})
    }

    /// Back from [`Inputs::json`]; `None` when it is not that.
    pub fn parse(stored: &Value) -> Option<Inputs> {
        let Some(one_offs) = stored.get("one_offs") else {
            return (stored == &json!({})).then(Inputs::default);
        };
        Some(Inputs {
            lop_days: stored["lop_days"].as_str()?.parse().ok()?,
            one_offs: one_offs
                .as_object()?
                .iter()
                .map(|(code, amount)| Some((code.clone(), amount.as_str()?.parse().ok()?)))
                .collect::<Option<_>>()?,
        })
    }
}

/// What is on record about the employee for this month.
#[derive(Debug, Clone, Default)]
pub struct Facts {
    pub employee_id: Uuid,
    pub joined_on: Option<NaiveDate>,
    pub exit_on: Option<NaiveDate>,
    pub work_state: Option<String>,
    pub pt_category: String,
    pub pf_member: bool,
    pub uan: Option<String>,
    pub pf_on_actual: bool,
    pub has_pan: bool,
    pub has_bank: bool,
    /// Full monthly amounts by component; `None` when nobody has said what the
    /// employee is paid.
    pub monthly: Option<BTreeMap<String, Decimal>>,
    pub regime: Option<Regime>,
    pub previous_taxable: Decimal,
    pub previous_tax: Decimal,
    pub other_income: Decimal,
    pub deductions: Decimal,
    /// This tax year's posted months here.
    pub taxable_before: Decimal,
    pub tax_before: Decimal,
    pub pt_before: Decimal,
    /// The ESI wage of the first posted month of this contribution period.
    pub esi_first_wage: Option<Decimal>,
    pub earlier_month_unposted: bool,
    /// Which revisions these came from, kept with the line.
    pub basis: Value,
}

fn paisa(amount: Decimal) -> Decimal {
    amount.round_dp_with_strategy(2, RoundingStrategy::MidpointAwayFromZero)
}

/// A month's part of a full amount.
pub fn prorated(monthly: Decimal, paid_days: Decimal, days: u32) -> Decimal {
    paisa(monthly * paid_days / Decimal::from(days.max(1)))
}

/// The days of the month the person was employed.
pub fn employed_days(month: NaiveDate, joined: Option<NaiveDate>, left: Option<NaiveDate>) -> u32 {
    let end = month_end(month);
    let from = joined.map_or(month, |j| j.max(month));
    let to = left.map_or(end, |l| l.min(end));
    u32::try_from((to - from).num_days() + 1).unwrap_or(0)
}

/// Months of the tax year still to be paid, this one included.
fn months_left(month: NaiveDate, left: Option<NaiveDate>) -> u32 {
    let (_, _, next_year) = tax_year(month);
    let last = left.map_or(next_year, |l| {
        let after = month_end(l.with_day(1).unwrap_or(l))
            .succ_opt()
            .unwrap_or(l);
        after.min(next_year)
    });
    let count = (last.year() - month.year()) * 12 + last.month() as i32 - month.month() as i32;
    u32::try_from(count.max(1)).unwrap_or(1)
}

struct Notes(Vec<Value>);

impl Notes {
    fn stop(&mut self, code: &str) {
        self.0.push(json!({"code": code, "severity": "BLOCKING"}));
    }

    fn say(&mut self, code: &str) {
        self.0.push(json!({"code": code, "severity": "WARNING"}));
    }
}

/// The line of one employee.
pub fn line(
    month: NaiveDate,
    facts: &Facts,
    inputs: &Inputs,
    components: &BTreeMap<String, Component>,
    rules: &InForce<'_>,
) -> Line {
    let days = month_end(month).day();
    let employed = employed_days(month, facts.joined_on, facts.exit_on);
    let paid_days = (Decimal::from(employed) - inputs.lop_days).max(Decimal::ZERO);
    let mut notes = Notes(Vec::new());
    if facts.monthly.is_none() {
        notes.stop("no_assignment");
    }
    if inputs.lop_days > Decimal::from(employed) {
        notes.stop("lop_more_than_days");
    }

    // Each component's amount this month, and what a full month would be.
    let empty = BTreeMap::new();
    let monthly = facts.monthly.as_ref().unwrap_or(&empty);
    let mut shown = Vec::new();
    let (mut gross, mut other_deductions) = (Decimal::ZERO, Decimal::ZERO);
    let (mut pf_wage, mut esi_wage, mut pt_wage) = (Decimal::ZERO, Decimal::ZERO, Decimal::ZERO);
    let (mut taxable, mut taxable_monthly, mut esi_monthly) =
        (Decimal::ZERO, Decimal::ZERO, Decimal::ZERO);
    let codes: std::collections::BTreeSet<&String> =
        monthly.keys().chain(inputs.one_offs.keys()).collect();
    for code in codes {
        let Some(component) = components.get(code) else {
            notes.stop("component_unknown");
            continue;
        };
        let full = monthly.get(code).copied().unwrap_or(Decimal::ZERO);
        let one_off = inputs.one_offs.get(code).copied().unwrap_or(Decimal::ZERO);
        let earned = if component.prorate {
            prorated(full, paid_days, days)
        } else if employed == 0 {
            Decimal::ZERO
        } else {
            full
        };
        let amount = earned + one_off;
        if component.earning {
            gross += amount;
            for (counts, wage) in [
                (component.pf_wage, &mut pf_wage),
                (component.esi_wage, &mut esi_wage),
                (component.pt_wage, &mut pt_wage),
                (component.taxable, &mut taxable),
            ] {
                if counts {
                    *wage += amount;
                }
            }
            if component.taxable {
                taxable_monthly += full;
            }
            if component.esi_wage {
                esi_monthly += full;
            }
        } else {
            other_deductions += amount;
        }
        shown.push(
            json!({"code": code, "name": component.name, "earning": component.earning,
                          "monthly": format_money(&full), "one_off": format_money(&one_off),
                          "amount": format_money(&amount)}),
        );
    }

    let mut used = Vec::new();
    let mut pay = Pay {
        gross,
        other_deductions,
        ..Pay::default()
    };

    let mut pf = super::rules::Pf::default();
    if facts.pf_member {
        if facts.uan.is_none() {
            notes.stop("uan_missing");
        }
        match rules.pf {
            Some(rule) => {
                pf = rule.of(pf_wage, facts.pf_on_actual);
                used.push("pf".to_string());
                if rule.admin_rate.is_none() {
                    notes.say("pf_admin_charge_left_out");
                }
            }
            None => notes.stop("pf_figures_missing"),
        }
    }
    pay.pf_employee = pf.employee;
    pay.pf_employer = pf.employer();

    let mut esi_covered = false;
    match rules.esi {
        Some(rule) => {
            // Decided by the first month of the period, for all of it.
            let first = facts.esi_first_wage.unwrap_or(esi_monthly);
            esi_covered = esi_monthly > Decimal::ZERO && first <= rule.wage_ceiling.0;
            if esi_covered {
                (pay.esi_employee, pay.esi_employer) = rule.of(esi_wage, paid_days);
                used.push("esi".to_string());
                if esi_monthly > rule.wage_ceiling.0 {
                    notes.say("esi_threshold_crossed");
                }
            }
        }
        None if esi_monthly > Decimal::ZERO => notes.stop("esi_figures_missing"),
        None => {}
    }

    match facts.work_state.as_deref() {
        None => notes.stop("work_state_missing"),
        Some(state) => match rules.pt.get(state) {
            // Not that the state has none: that we have no figures for it.
            None => notes.say("pt_figures_missing"),
            Some(rule) => {
                used.push(format!("pt.{}", state.to_lowercase()));
                let of =
                    |category: &str| rule.of(category, pt_wage, month.month(), facts.pt_before);
                pay.professional_tax = of(&facts.pt_category).unwrap_or_else(|| {
                    notes.say("pt_category_unknown");
                    of("DEFAULT").unwrap_or(Decimal::ZERO)
                });
            }
        },
    }

    let schedule = rules.salary.iter().find(|s| match facts.regime {
        Some(regime) => s.regime == regime,
        None => s.default,
    });
    let mut tax_trace = Value::Null;
    match schedule {
        None => notes.stop("income_tax_figures_missing"),
        Some(schedule) => {
            let tax = months_tax(
                schedule,
                &TaxFacts {
                    taxable_before: facts.taxable_before + facts.previous_taxable,
                    tax_before: facts.tax_before + facts.previous_tax,
                    taxable_now: taxable,
                    taxable_monthly,
                    months_left: months_left(month, facts.exit_on),
                    other_income: facts.other_income,
                    deductions: facts.deductions,
                    has_pan: facts.has_pan,
                },
            );
            pay.income_tax = tax.amount;
            let regime = schedule.regime.as_str();
            used.push(format!(
                "salary.{}.{}",
                regime.to_lowercase(),
                tax_year(month).0
            ));
            if !facts.has_pan {
                notes.say(if tax.no_pan_rate {
                    "pan_missing_higher_rate"
                } else {
                    "pan_missing"
                });
            }
            tax_trace = json!({"regime": regime, "annual_tax": format_money(&tax.annual_tax),
                               "taxable_year": format_money(&tax.taxable_year)});
        }
    }

    pay.net = pay.gross - pay.deductions();
    if pay.net < Decimal::ZERO {
        notes.stop("negative_net_pay");
    }
    if !facts.has_bank {
        notes.say("beneficiary_missing");
    }
    if facts.earlier_month_unposted {
        notes.say("earlier_month_unposted");
    }
    Line {
        employee_id: facts.employee_id,
        pay,
        inputs: inputs.json(),
        components: json!(shown),
        exceptions: json!(notes.0),
        trace: json!({
            "basis": facts.basis,
            "rules": used,
            "days_in_month": days,
            "paid_days": paid_days.normalize().to_string(),
            "taxable": format_money(&taxable),
            "esi_wage": format_money(&esi_monthly),
            "esi_covered": esi_covered,
            "pf": {"wage": format_money(&pf_wage), "employer_epf": format_money(&pf.employer_epf),
                   "employer_eps": format_money(&pf.employer_eps), "edli": format_money(&pf.edli),
                   "admin": format_money(&pf.admin)},
            "income_tax": tax_trace,
        }),
    }
}
