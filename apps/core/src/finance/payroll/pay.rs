//! Paying salaries (requirements 7 and 13): what posted payroll still owes each
//! employee, a payment run that pays it, and the record that the bank did.

use chrono::NaiveDate;
use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DatabaseTransaction};
use serde_json::{json, Value};
use uuid::Uuid;

use super::setup::{self, paying_account, Role};
use super::{access, done, lock, note, parsed, runs, today};
use crate::db::DbRegistry;
use crate::finance::authorization::{capability as cap, ResolvedExecutionContext};
use crate::finance::commands::error::CommandError;
use crate::finance::commands::uow::{self, Execution, Invocation};
use crate::finance::commercial::documents::posting::{commit_journal, load_journal_mirror};
use crate::finance::context::AccountingDate;
use crate::finance::documents_out::{envelope, id, require, row, rows, stmt, text};
use crate::finance::payment_runs::files::Format;
use crate::finance::payment_runs::salaries;
use crate::finance::reporting::cash_flow::{functional_currency, primary_book};
use crate::render::format_money;

pub const OP_CREATE_RUN: &str = "payroll.pay_run.create";
pub const OP_RECORD: &str = "payroll.salary.record_payment";
pub const OP_REVERSE: &str = "payroll.salary.reverse_payment";

const KIND: &str = "payroll_salary_payments";
const EFFECT: &str = "SALARY_PAYMENT";

/// What an employee is owed from posted runs, and where it would be paid.
#[derive(Debug, Clone)]
pub struct Owed {
    pub employee_id: Uuid,
    pub party_id: Uuid,
    /// Posted net pay less what was paid; below zero is an amount to recover.
    pub outstanding: Decimal,
    /// Of it, what is already in a payment run that is not finished.
    pub in_payment_run: Decimal,
    /// Everything recorded as paid and not reversed.
    pub paid: Decimal,
    pub beneficiary_id: Option<Uuid>,
    pub beneficiary_revision: Option<i64>,
    /// Why a payment run cannot pay them, `None` when it can.
    pub bank_problem: Option<String>,
}

impl Owed {
    /// What a new payment may pay.
    pub fn free(&self) -> Decimal {
        self.outstanding - self.in_payment_run
    }
}

/// What everybody is owed. `$1` entity.
pub const OWED: &str = "SELECT e.employee_id::text AS employee_id, e.employee_code, \
        e.party_id::text AS party_id, p.display_name AS employee_name, \
        (COALESCE(n.net, 0) - COALESCE(s.paid, 0))::numeric(28,4)::text AS outstanding, \
        COALESCE(h.held, 0)::numeric(28,4)::text AS in_payment_run, \
        COALESCE(s.paid, 0)::numeric(28,4)::text AS paid, \
        r.beneficiary_id::text AS beneficiary_id, b.current_revision AS beneficiary_revision, \
        b.account_display AS bank_account, \
        CASE WHEN r.beneficiary_id IS NULL THEN 'no_bank_details' \
             WHEN b.status <> 'ACTIVE' THEN 'payee_retired' \
             WHEN k.secret_ref IS NULL THEN 'payee_details_not_in_vault' \
             WHEN k.account_display <> b.account_display THEN 'payee_account_mismatch' \
        END AS bank_problem \
   FROM payroll_employees e \
   JOIN parties p ON p.party_id = e.party_id \
   JOIN LATERAL (SELECT x.beneficiary_id FROM payroll_employee_revisions x \
                  WHERE x.employee_id = e.employee_id ORDER BY x.revision DESC LIMIT 1) r ON TRUE \
   LEFT JOIN beneficiary_details b ON b.beneficiary_id = r.beneficiary_id \
   LEFT JOIN bank_detail_secrets k ON k.secret_ref = b.secret_ref \
         AND k.entity_id = b.entity_id AND k.retired_at IS NULL \
   LEFT JOIN (SELECT l.employee_id, SUM(l.net) AS net FROM payroll_run_lines l \
                JOIN payroll_runs g ON g.run_id = l.run_id \
               WHERE g.entity_id = $1::uuid AND g.state = 'POSTED' \
               GROUP BY l.employee_id) n ON n.employee_id = e.employee_id \
   LEFT JOIN (SELECT l.employee_id, SUM(l.amount) AS paid \
                FROM payroll_salary_payment_lines l \
                JOIN payroll_salary_payments y ON y.payment_id = l.payment_id \
               WHERE y.entity_id = $1::uuid \
                 AND NOT EXISTS (SELECT 1 FROM payroll_salary_payment_reversals v \
                                  WHERE v.payment_id = y.payment_id) \
               GROUP BY l.employee_id) s ON s.employee_id = e.employee_id \
   LEFT JOIN (SELECT l.employee_id, SUM(l.amount) AS held FROM payment_run_lines l \
               WHERE l.entity_id = $1::uuid AND l.employee_id IS NOT NULL \
                 AND l.state IN ('INCLUDED','IN_FILE') \
               GROUP BY l.employee_id) h ON h.employee_id = e.employee_id \
  WHERE e.entity_id = $1::uuid ORDER BY e.employee_code";

/// The lock behind every change to what an employee is owed or is being paid.
/// Taken after the run or register a command locks, never before.
pub async fn lock_owed(tx: &DatabaseTransaction, entity_id: Uuid) -> Result<(), CommandError> {
    lock(tx, "owed", entity_id).await
}

pub async fn owed(tx: &DatabaseTransaction, entity_id: Uuid) -> Result<Vec<Owed>, CommandError> {
    rows(tx, OWED, vec![id(&entity_id)])
        .await?
        .iter()
        .map(|r| {
            Ok(Owed {
                employee_id: parsed(r, "employee_id")?,
                party_id: parsed(r, "party_id")?,
                outstanding: parsed(r, "outstanding")?,
                in_payment_run: parsed(r, "in_payment_run")?,
                paid: parsed(r, "paid")?,
                beneficiary_id: text(r, "beneficiary_id").and_then(|b| b.parse().ok()),
                beneficiary_revision: r["beneficiary_revision"].as_i64(),
                bank_problem: text(r, "bank_problem").map(str::to_string),
            })
        })
        .collect()
}

/// `payroll.pay_run.create` input.
#[derive(Debug, Clone)]
pub struct PayRunSpec {
    pub bank_account_id: Uuid,
    pub pay_date: NaiveDate,
    pub format: Format,
    /// `None` pays everybody who can be paid.
    pub employee_ids: Option<Vec<Uuid>>,
}

/// `payroll.pay_run.create` — a draft payment run of what is owed. It is
/// released, like any run, by a person exporting it.
pub async fn create_run(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: PayRunSpec,
) -> Result<Execution, CommandError> {
    access::require(ctx, cap::PAYROLL_PREPARE)?;
    require(ctx, cap::PAYMENT_PREPARE)?;
    let named = spec.employee_ids.as_ref().map(|ids| {
        let mut ids: Vec<Uuid> = ids.clone();
        ids.sort();
        ids.dedup();
        ids
    });
    if named.as_ref().is_some_and(Vec::is_empty) {
        return Err(CommandError::forbidden("employees_required"));
    }
    let payload = json!({"bank_account_id": spec.bank_account_id.to_string(),
        "pay_date": spec.pay_date.to_string(), "format": spec.format.as_str(),
        "employee_ids": named.as_ref().map(|n| n.iter().map(Uuid::to_string).collect::<Vec<_>>())});
    let env = envelope(ctx, OP_CREATE_RUN, idempotency_key, payload, None);
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let entity_id = inv.envelope.entity_id;
            if spec.pay_date < today(tx, entity_id).await? {
                return Err(CommandError::forbidden("pay_date_passed"));
            }
            // What is owed first, then the bank account: `record` does the same.
            lock_owed(tx, entity_id).await?;
            let (funding_account_id, _) =
                paying_account(tx, entity_id, spec.bank_account_id).await?;
            let all = owed(tx, entity_id).await?;
            let mut payees = Vec::new();
            let mut left_out = false;
            for employee in &all {
                let wanted = named
                    .as_ref()
                    .map(|n| n.binary_search(&employee.employee_id).is_ok());
                if wanted == Some(false) || (wanted.is_none() && employee.free() <= Decimal::ZERO) {
                    continue;
                }
                let why = match (&employee.bank_problem, employee.free() > Decimal::ZERO) {
                    (_, false) => Some("salary_not_owed"),
                    (Some(problem), _) => Some(problem.as_str()),
                    (None, true) => None,
                };
                match (why, employee.beneficiary_id, employee.beneficiary_revision) {
                    (None, Some(beneficiary_id), Some(beneficiary_revision)) => {
                        payees.push(salaries::Payee {
                            employee_id: employee.employee_id,
                            party_id: employee.party_id,
                            amount: employee.free(),
                            beneficiary_id,
                            beneficiary_revision,
                        });
                    }
                    // Named by the person: said, not passed over. Which employee is
                    // for the payroll screen to show, not for a receipt.
                    (why, ..) if wanted == Some(true) => {
                        return Err(CommandError::new(
                            "FORBIDDEN",
                            format!("employee_not_payable:{}", why.unwrap_or("no_bank_details")),
                            "leave them out, or put this right first",
                        ));
                    }
                    _ => left_out = true,
                }
            }
            if named.as_ref().is_some_and(|n| n.len() != payees.len()) {
                return Err(CommandError::not_found("payroll_employees", "unknown"));
            }
            if payees.is_empty() {
                return Err(CommandError::forbidden("nobody_to_pay"));
            }
            let new = salaries::NewRun {
                book_id: primary_book(tx, entity_id).await?,
                bank_account_id: spec.bank_account_id,
                funding_account_id,
                currency: functional_currency(tx, entity_id).await?,
                pay_date: spec.pay_date,
                format: spec.format,
                payees,
            };
            let run_id = salaries::insert(tx, &inv, &new).await?;
            Ok(done(
                "payment_runs",
                "PAYMENT_RUN",
                run_id,
                json!({"run_id": run_id.to_string(), "status": "DRAFT", "row_version": 1,
                       "left_out": left_out}),
            ))
        })
    })
    .await
}

/// What the bank paid.
#[derive(Debug, Clone)]
pub enum Paid {
    /// Everything still in an exported salary run.
    Run(Uuid),
    /// Paid some other way: these employees, or `None` for all that is owed.
    ByHand {
        bank_account_id: Uuid,
        lines: Option<Vec<(Uuid, Decimal)>>,
    },
}

/// `payroll.salary.record_payment` input.
#[derive(Debug, Clone)]
pub struct RecordSpec {
    pub paid: Paid,
    pub paid_on: NaiveDate,
    pub reference: String,
    /// One journal per employee, for a bank that shows each payment by itself.
    pub separately: bool,
}

/// The amounts a payment made by hand pays, each within what is owed.
fn by_hand(
    owed: &[Owed],
    lines: Option<Vec<(Uuid, Decimal)>>,
) -> Result<Vec<(Uuid, Decimal)>, CommandError> {
    let Some(lines) = lines else {
        return Ok(owed
            .iter()
            .filter(|o| o.free() > Decimal::ZERO)
            .map(|o| (o.employee_id, o.free()))
            .collect());
    };
    let mut seen = std::collections::HashSet::new();
    for (employee_id, amount) in &lines {
        if !seen.insert(*employee_id) {
            return Err(CommandError::forbidden("employee_named_twice"));
        }
        if *amount <= Decimal::ZERO || amount.normalize().scale() > 2 {
            return Err(CommandError::forbidden("amount_invalid"));
        }
        let free = owed
            .iter()
            .find(|o| o.employee_id == *employee_id)
            .ok_or_else(|| CommandError::not_found("payroll_employees", "unknown"))?
            .free();
        if *amount > free {
            return Err(CommandError::forbidden("amount_exceeds_outstanding"));
        }
    }
    Ok(lines)
}

/// `payroll.salary.record_payment` — the bank has paid; book it.
pub async fn record(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: RecordSpec,
) -> Result<Execution, CommandError> {
    access::require(ctx, cap::PAYROLL_READ)?;
    require(ctx, cap::PAYMENT_RECORD)?;
    let reference = spec.reference.trim().to_string();
    if reference.chars().count() > 64 {
        return Err(CommandError::forbidden("reference_too_long"));
    }
    let paid = match &spec.paid {
        Paid::Run(run_id) => json!({"payment_run_id": run_id.to_string()}),
        Paid::ByHand {
            bank_account_id,
            lines,
        } => json!({"bank_account_id": bank_account_id.to_string(),
            "lines": lines.as_ref().map(|lines| lines.iter().map(|(employee, amount)| {
                json!({"employee_id": employee.to_string(), "amount": format_money(amount)})
            }).collect::<Vec<_>>())}),
    };
    let payload = json!({"paid": paid, "paid_on": spec.paid_on.to_string(),
        "reference": reference, "separately": spec.separately});
    let env = envelope(ctx, OP_RECORD, idempotency_key, payload, None);
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let entity_id = inv.envelope.entity_id;
            if spec.paid_on > today(tx, entity_id).await? {
                return Err(CommandError::forbidden("paid_on_in_the_future"));
            }
            let (bank_account_id, run_id, lines) = match spec.paid {
                Paid::Run(run_id) => {
                    let (run, lines) = salaries::in_file(tx, entity_id, run_id).await?;
                    lock_owed(tx, entity_id).await?;
                    let lines = lines
                        .iter()
                        .map(|l| Some((l.employee_id?, l.amount)))
                        .collect::<Option<Vec<_>>>()
                        .ok_or_else(|| CommandError::dependency("run_line_employee_missing"))?;
                    (run.bank_account_id, Some(run_id), lines)
                }
                Paid::ByHand {
                    bank_account_id,
                    lines,
                } => {
                    lock_owed(tx, entity_id).await?;
                    let owed = owed(tx, entity_id).await?;
                    (bank_account_id, None, by_hand(&owed, lines)?)
                }
            };
            if lines.is_empty() {
                return Err(CommandError::forbidden("nobody_to_pay"));
            }
            let payment_id = inv.command_id;
            let journals = book(
                tx,
                &inv,
                bank_account_id,
                spec.paid_on,
                &lines,
                spec.separately,
            )
            .await?;
            let total: Decimal = lines.iter().map(|(_, amount)| *amount).sum();
            tx.execute(stmt(
                "INSERT INTO payroll_salary_payments \
                 (payment_id, entity_id, paid_on, bank_account_id, reference, total, \
                  payment_run_id, created_command_id, created_by_id) \
                 VALUES ($1::uuid, $2::uuid, $3::date, $4::uuid, $5, $6::numeric, $7::uuid, \
                         $8::uuid, $9::uuid)",
                vec![
                    id(&payment_id),
                    id(&entity_id),
                    spec.paid_on.to_string().into(),
                    id(&bank_account_id),
                    reference.into(),
                    total.to_string().into(),
                    run_id.map(|r| r.to_string()).into(),
                    id(&inv.command_id),
                    id(&inv.context.principal().id()),
                ],
            ))
            .await?;
            let made: Vec<Value> = lines
                .iter()
                .zip(&journals)
                .map(|((employee_id, amount), journal_id)| {
                    json!({"employee_id": employee_id.to_string(), "amount": amount.to_string(),
                           "journal_id": journal_id.to_string()})
                })
                .collect();
            tx.execute(stmt(
                "INSERT INTO payroll_salary_payment_lines \
                 (payment_id, employee_id, amount, journal_id) \
                 SELECT $1::uuid, x.employee_id, x.amount, x.journal_id \
                   FROM jsonb_to_recordset($2::text::jsonb) \
                        AS x(employee_id uuid, amount numeric, journal_id uuid)",
                vec![id(&payment_id), json!(made).to_string().into()],
            ))
            .await?;
            if let Some(run_id) = run_id {
                salaries::mark_paid(tx, &inv, run_id, payment_id).await?;
            }
            Ok(done(
                KIND,
                EFFECT,
                payment_id,
                json!({"payment_id": payment_id.to_string()}),
            ))
        })
    })
    .await
}

/// Post what was paid: one journal, or one per line. The answer names each
/// line's journal, in order.
async fn book(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    bank_account_id: Uuid,
    paid_on: NaiveDate,
    lines: &[(Uuid, Decimal)],
    separately: bool,
) -> Result<Vec<Uuid>, CommandError> {
    let entity_id = inv.envelope.entity_id;
    let (_, bank) = paying_account(tx, entity_id, bank_account_id).await?;
    let payable = setup::current(tx, entity_id)
        .await?
        .and_then(|s| s.accounts.get(&Role::SalaryPayable).cloned())
        .ok_or_else(|| CommandError::forbidden("account_not_chosen:SALARY_PAYABLE"))?;
    let book_id = primary_book(tx, entity_id).await?;
    let on = AccountingDate::from_naive(paid_on);
    let groups: Vec<&[(Uuid, Decimal)]> = if separately {
        lines.chunks(1).collect()
    } else {
        vec![lines]
    };
    let mut journals = Vec::with_capacity(lines.len());
    for (at, group) in groups.iter().enumerate() {
        let total: Decimal = group.iter().map(|(_, amount)| *amount).sum();
        let plan = [(payable.clone(), total), (bank.clone(), -total)];
        let (journal_id, _) = commit_journal(
            tx,
            inv,
            book_id,
            &on,
            "Salaries paid",
            runs::journal_lines(&plan),
            &format!("salaries-{at}"),
        )
        .await?;
        journals.extend(group.iter().map(|_| journal_id));
    }
    Ok(journals)
}

/// `payroll.salary.reverse_payment` — it did not reach them, or was recorded in
/// error: the exact opposite of its journals, and they are owed again.
pub async fn reverse(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    payment_id: Uuid,
    reversed_on: NaiveDate,
    reason: &str,
) -> Result<Execution, CommandError> {
    access::require(ctx, cap::PAYROLL_READ)?;
    require(ctx, cap::PAYMENT_RECORD)?;
    let reason = note(reason)?.ok_or_else(|| CommandError::forbidden("reason_required"))?;
    let payload = json!({"payment_id": payment_id.to_string(),
        "reversed_on": reversed_on.to_string(), "reason": reason});
    let target = Some((KIND, payment_id.to_string()));
    let env = envelope(ctx, OP_REVERSE, idempotency_key, payload, target);
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let entity_id = inv.envelope.entity_id;
            lock_owed(tx, entity_id).await?;
            let found = row(
                tx,
                "SELECT y.paid_on::text AS paid_on, \
                        EXISTS (SELECT 1 FROM payroll_salary_payment_reversals v \
                                 WHERE v.payment_id = y.payment_id) AS reversed \
                   FROM payroll_salary_payments y \
                  WHERE y.entity_id = $1::uuid AND y.payment_id = $2::uuid",
                vec![id(&entity_id), id(&payment_id)],
            )
            .await?
            .ok_or_else(|| CommandError::not_found(KIND, payment_id))?;
            if found["reversed"] == json!(true) {
                return Err(CommandError::forbidden("payment_already_reversed"));
            }
            let paid_on: NaiveDate = parsed(&found, "paid_on")?;
            if reversed_on < paid_on {
                return Err(CommandError::forbidden("reversal_before_the_payment"));
            }
            let book_id = primary_book(tx, entity_id).await?;
            let on = AccountingDate::from_naive(reversed_on);
            let journals = rows(
                tx,
                "SELECT DISTINCT l.journal_id::text AS journal_id \
                   FROM payroll_salary_payment_lines l WHERE l.payment_id = $1::uuid ORDER BY 1",
                vec![id(&payment_id)],
            )
            .await?;
            for (at, journal) in journals.iter().enumerate() {
                let journal_id: Uuid = parsed(journal, "journal_id")?;
                let mirror = load_journal_mirror(tx, &journal_id).await?;
                let key = format!("salaries-reversal-{at}");
                commit_journal(
                    tx,
                    &inv,
                    book_id,
                    &on,
                    "Reversal of salaries paid",
                    mirror,
                    &key,
                )
                .await?;
            }
            tx.execute(stmt(
                "INSERT INTO payroll_salary_payment_reversals \
                 (payment_id, reversed_on, reason, created_command_id, created_by_id) \
                 VALUES ($1::uuid, $2::date, $3, $4::uuid, $5::uuid)",
                vec![
                    id(&payment_id),
                    reversed_on.to_string().into(),
                    reason.into(),
                    id(&inv.command_id),
                    id(&inv.context.principal().id()),
                ],
            ))
            .await?;
            Ok(done(
                KIND,
                EFFECT,
                payment_id,
                json!({"payment_id": payment_id.to_string(), "reversed": true}),
            ))
        })
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn owed(n: u128, outstanding: i64, held: i64) -> Owed {
        Owed {
            employee_id: Uuid::from_u128(n),
            party_id: Uuid::from_u128(n + 100),
            outstanding: Decimal::new(outstanding, 0),
            in_payment_run: Decimal::new(held, 0),
            paid: Decimal::ZERO,
            beneficiary_id: None,
            beneficiary_revision: None,
            bank_problem: None,
        }
    }

    #[test]
    fn a_payment_by_hand_stays_within_what_is_free() {
        let all = [owed(1, 100, 0), owed(2, 100, 60), owed(3, -5, 0)];
        let one =
            |n: u128, amount: i64, scale: u32| (Uuid::from_u128(n), Decimal::new(amount, scale));
        assert_eq!(
            by_hand(&all, None).unwrap(),
            vec![one(1, 100, 0), one(2, 40, 0)]
        );
        assert_eq!(by_hand(&all, Some(vec![one(2, 40, 0)])).unwrap().len(), 1);
        for (lines, why) in [
            (vec![one(2, 41, 0)], "amount_exceeds_outstanding"),
            (vec![one(3, 1, 0)], "amount_exceeds_outstanding"),
            (vec![one(1, 0, 0)], "amount_invalid"),
            (vec![one(1, 1_005, 3)], "amount_invalid"),
            (vec![one(1, 1, 0), one(1, 1, 0)], "employee_named_twice"),
            (vec![one(9, 1, 0)], "payroll_employees:unknown"),
        ] {
            assert_eq!(by_hand(&all, Some(lines)).unwrap_err().reason(), why);
        }
    }
}
