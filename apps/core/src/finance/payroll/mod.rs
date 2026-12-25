//! Payroll (spec `.kiro/specs/payroll-india/`): the month's register, prepared
//! elsewhere or computed here, becomes a run that a person approves and posts as
//! one journal by account; salaries are then paid through payment runs.
//!
//! What people are paid stays here (requirement 14). Every command and read goes
//! through [`access::require`] first; results and refusals carry ids, states and
//! versions only, because receipts and audit rows are read by people without
//! payroll; nothing in this module writes a log line; and none of its reads is
//! in `suite/reads.rs`, whose reads are offered to the assistant.

pub mod access;
pub mod compute;
pub mod employees;
pub mod journal;
pub mod liabilities;
pub mod pack;
pub mod pay;
pub mod prepare;
pub mod reads;
pub mod register;
pub mod registers;
pub mod rules;
#[cfg(test)]
mod rules_tests;
pub mod runs;
pub mod setup;
pub mod structure;

use chrono::{Datelike, Months, NaiveDate};
use rust_decimal::Decimal;
use sea_orm::DatabaseTransaction;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::finance::commands::error::CommandError;
use crate::finance::commands::types::HandlerOutcome;
use crate::finance::commands::uow;
use crate::finance::documents_out::{changed, row, text};
use crate::render::format_money;

/// Every payroll command, sorted.
pub const OPS: &[&str] = &[
    structure::OP_ASSIGN,
    structure::OP_COMPONENT,
    structure::OP_DECLARE,
    employees::OP_ENROLL,
    employees::OP_REVISE,
    liabilities::OP_RECORD,
    liabilities::OP_REVERSE,
    pay::OP_CREATE_RUN,
    registers::OP_ACCEPT,
    registers::OP_DISCARD,
    registers::OP_MAP,
    registers::OP_READ,
    pack::OP_REVIEW,
    prepare::OP_ADJUST,
    runs::OP_DECIDE,
    runs::OP_DISCARD,
    runs::OP_POST,
    prepare::OP_PREPARE,
    prepare::OP_RECOMPUTE,
    runs::OP_REVERSE,
    runs::OP_SUBMIT,
    runs::OP_WITHDRAW,
    pay::OP_RECORD,
    pay::OP_REVERSE,
    setup::OP_SAVE,
    structure::OP_STRUCTURE,
];

/// Most employees one register or run holds.
pub const MAX_EMPLOYEES: usize = 5_000;
/// Longest note or reason a person writes.
pub const MAX_NOTE: usize = 500;

/// What one employee earns, what is kept back, and what the employer adds.
///
/// Prints as a placeholder, so no log or panic message can hold somebody's pay.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub struct Pay {
    pub gross: Decimal,
    pub pf_employee: Decimal,
    pub esi_employee: Decimal,
    pub professional_tax: Decimal,
    pub income_tax: Decimal,
    pub other_deductions: Decimal,
    pub net: Decimal,
    pub pf_employer: Decimal,
    pub esi_employer: Decimal,
}

impl std::fmt::Debug for Pay {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Pay([hidden])")
    }
}

impl Pay {
    /// The columns of `payroll_run_lines`, in the table's order.
    pub const COLUMNS: [&'static str; 9] = [
        "gross",
        "pf_employee",
        "esi_employee",
        "professional_tax",
        "income_tax",
        "other_deductions",
        "net",
        "pf_employer",
        "esi_employer",
    ];

    /// Amounts in the order of [`Pay::COLUMNS`].
    pub fn amounts(&self) -> [Decimal; 9] {
        [
            self.gross,
            self.pf_employee,
            self.esi_employee,
            self.professional_tax,
            self.income_tax,
            self.other_deductions,
            self.net,
            self.pf_employer,
            self.esi_employer,
        ]
    }

    pub fn of(amounts: [Decimal; 9]) -> Pay {
        let [gross, pf_employee, esi_employee, professional_tax, income_tax, other_deductions, net, pf_employer, esi_employer] =
            amounts;
        Pay {
            gross,
            pf_employee,
            esi_employee,
            professional_tax,
            income_tax,
            other_deductions,
            net,
            pf_employer,
            esi_employer,
        }
    }

    pub fn plus(&self, other: &Pay) -> Pay {
        let (a, b) = (self.amounts(), other.amounts());
        Pay::of(std::array::from_fn(|i| a[i] + b[i]))
    }

    /// Everything kept back from the employee.
    pub fn deductions(&self) -> Decimal {
        self.pf_employee
            + self.esi_employee
            + self.professional_tax
            + self.income_tax
            + self.other_deductions
    }

    /// Exact decimal text by column name.
    pub fn json(&self) -> Value {
        Pay::COLUMNS
            .iter()
            .zip(self.amounts())
            .map(|(name, amount)| (name.to_string(), json!(format_money(&amount))))
            .collect::<serde_json::Map<_, _>>()
            .into()
    }
}

/// The first day of the month a person named, `YYYY-MM`.
pub fn month(raw: &str) -> Option<NaiveDate> {
    (raw.len() == 7)
        .then(|| NaiveDate::parse_from_str(&format!("{raw}-01"), "%Y-%m-%d").ok())
        .flatten()
        .filter(|first| (2000..=2199).contains(&first.year()))
}

/// The last day of the month that starts on `first`.
pub fn month_end(first: NaiveDate) -> NaiveDate {
    (first + Months::new(1)).pred_opt().unwrap_or(first)
}

/// `March 2027`, the only thing a payroll journal says.
pub fn month_words(first: NaiveDate) -> String {
    first.format("%B %Y").to_string()
}

/// A note a person wrote, trimmed; `None` when it says nothing.
fn note(raw: &str) -> Result<Option<String>, CommandError> {
    let text = raw.trim();
    if text.chars().count() > MAX_NOTE {
        return Err(CommandError::forbidden("note_too_long"));
    }
    Ok((!text.is_empty()).then(|| text.to_string()))
}

/// A command's answer: which record, and the state it is in.
fn done(kind: &str, effect: &str, id: Uuid, result: Value) -> HandlerOutcome {
    let (ids, effects) = changed(kind, effect, id);
    uow::succeeded(result, ids, effects)
}

/// Today where the company keeps its books.
async fn today(tx: &DatabaseTransaction, entity_id: Uuid) -> Result<NaiveDate, CommandError> {
    row(
        tx,
        "SELECT (NOW() AT TIME ZONE accounting_timezone)::date::text AS today \
           FROM legal_entity_profile WHERE entity_id = $1::uuid",
        vec![entity_id.to_string().into()],
    )
    .await?
    .as_ref()
    .and_then(|r| text(r, "today")?.parse().ok())
    .ok_or_else(|| CommandError::not_found("legal_entity_profile", entity_id))
}

/// Serialise payroll's own writes that no row lock covers, until the
/// transaction ends.
async fn lock(tx: &DatabaseTransaction, what: &str, id: Uuid) -> Result<(), CommandError> {
    use sea_orm::ConnectionTrait;
    tx.execute(crate::finance::documents_out::stmt(
        "SELECT pg_advisory_xact_lock(hashtextextended('payroll:' || $1 || ':' || $2, 0))",
        vec![what.into(), id.to_string().into()],
    ))
    .await?;
    Ok(())
}

/// A uuid or decimal column of a JSON row.
fn parsed<T: std::str::FromStr>(row: &Value, key: &str) -> Result<T, CommandError> {
    text(row, key)
        .and_then(|t| t.parse().ok())
        .ok_or_else(|| CommandError::dependency(format!("{key}_decode")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn months_are_named_by_their_first_day() {
        let first = month("2027-02").unwrap();
        assert_eq!(month_end(first).to_string(), "2027-02-28");
        assert_eq!(month_words(first), "February 2027");
        for wrong in ["2027-2", "2027-13", "27-02-01", "", "2027-02-01", "0001-01"] {
            assert_eq!(month(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn pay_prints_as_a_placeholder() {
        let pay = Pay {
            gross: Decimal::new(123_456, 0),
            ..Pay::default()
        };
        assert_eq!(format!("{pay:?}"), "Pay([hidden])");
        assert_eq!(pay.json()["gross"], "123456.0000");
        assert_eq!(Pay::of(pay.amounts()), pay);
    }

    #[test]
    fn the_commands_are_listed_once_in_order() {
        let mut sorted = OPS.to_vec();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted, OPS);
    }

    /// Requirement 5.2: nobody asks for or decides a run's approval but its own
    /// commands.
    #[test]
    fn a_runs_approval_is_payrolls_own() {
        assert_eq!(
            crate::finance::workflow::service::DECIDED_ELSEWHERE,
            [runs::OP_POST]
        );
    }

    /// Requirement 14.4: nothing here writes a log line or prints.
    #[test]
    fn payroll_writes_no_logs() {
        let sources = [
            include_str!("access.rs"),
            include_str!("compute.rs"),
            include_str!("employees.rs"),
            include_str!("journal.rs"),
            include_str!("liabilities.rs"),
            include_str!("pack.rs"),
            include_str!("pay.rs"),
            include_str!("prepare.rs"),
            include_str!("reads.rs"),
            include_str!("register.rs"),
            include_str!("registers.rs"),
            include_str!("rules.rs"),
            include_str!("runs.rs"),
            include_str!("setup.rs"),
            include_str!("structure.rs"),
            include_str!("../../api/v2/payroll.rs"),
        ];
        for source in sources {
            for call in ["tracing::", "println!", "eprintln!", "dbg!", "log::"] {
                assert!(!source.contains(call), "{call} in payroll");
            }
        }
    }
}
