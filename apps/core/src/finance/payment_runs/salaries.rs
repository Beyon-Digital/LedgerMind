//! Runs that pay salaries (spec payroll-india, requirement 13). They share the
//! files and the life cycle of runs of bills; what differs is here: a line pays
//! an employee what posted payroll still owes them, and nobody without payroll
//! learns that the run exists.

use chrono::NaiveDate;
use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DatabaseTransaction};
use serde_json::{json, Value};
use uuid::Uuid;

use super::files::{self, text, Format, Method};
use super::service::{close_if_done, derived};
use super::store::{self, Line, Run};
use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::banking::rowutil::stmt;
use crate::finance::commands::error::CommandError;
use crate::finance::commands::uow::Invocation;
use crate::finance::payroll::{access, pay};
use crate::finance::vault;

/// What the bank is told a salary is for.
pub const REMITTANCE: &str = "Salary";

/// One employee to pay.
pub struct Payee {
    pub employee_id: Uuid,
    pub party_id: Uuid,
    pub amount: Decimal,
    pub beneficiary_id: Uuid,
    pub beneficiary_revision: i64,
}

pub struct NewRun {
    pub book_id: Uuid,
    pub bank_account_id: Uuid,
    pub funding_account_id: Uuid,
    pub currency: String,
    pub pay_date: NaiveDate,
    pub format: Format,
    pub payees: Vec<Payee>,
}

/// A salary run is not there for anybody who may not see what people are paid.
pub(super) fn visible(ctx: &ResolvedExecutionContext, run: &Run) -> Result<(), CommandError> {
    if run.salary && !access::may_see(ctx) {
        return Err(CommandError::not_found("payment_runs", run.run_id));
    }
    Ok(())
}

/// What a command on a run answers. A receipt is read by people without
/// payroll, so a salary run's says only where it stands.
pub(super) async fn answer(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    run: &Run,
) -> Result<Value, CommandError> {
    if !run.salary {
        return store::shown(tx, entity_id, run.run_id).await;
    }
    let now = store::run(tx, entity_id, run.run_id, false).await?;
    Ok(
        json!({"run_id": now.run_id.to_string(), "status": now.status,
              "row_version": now.row_version}),
    )
}

/// A draft run with one line per employee. The caller holds [`pay::lock_owed`]
/// and has checked that each amount is owed.
pub(crate) async fn insert(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    new: &NewRun,
) -> Result<Uuid, CommandError> {
    if new.format == Format::NeftRtgsCsv && new.currency != "INR" {
        return Err(CommandError::forbidden("format_is_for_rupees"));
    }
    let mut total = Decimal::ZERO;
    for payee in &new.payees {
        text::amount(&payee.amount, &new.currency)
            .map_err(|why| CommandError::forbidden(format!("salary_{why}")))?;
        total += payee.amount;
    }
    let entity_id = inv.envelope.entity_id;
    let run_id = derived("run", &inv.command_id.to_string());
    let principal = inv.context.principal();
    tx.execute(stmt(
        "INSERT INTO payment_runs \
         (run_id, entity_id, book_id, bank_account_id, funding_account_id, currency, pay_date, \
          format, line_count, control_total, purpose, created_command_id, created_by_kind, \
          created_by_id) \
         VALUES ($1::uuid, $2::uuid, $3::uuid, $4::uuid, $5::uuid, $6, $7::date, $8, $9, \
                 $10::numeric, 'SALARY', $11::uuid, $12, $13::uuid)",
        vec![
            run_id.to_string().into(),
            entity_id.to_string().into(),
            new.book_id.to_string().into(),
            new.bank_account_id.to_string().into(),
            new.funding_account_id.to_string().into(),
            new.currency.clone().into(),
            new.pay_date.to_string().into(),
            new.format.as_str().into(),
            (new.payees.len() as i32).into(),
            total.to_string().into(),
            inv.command_id.to_string().into(),
            principal.kind_str().into(),
            principal.id().to_string().into(),
        ],
    ))
    .await
    .map_err(CommandError::storage)?;
    let lines: Vec<Value> = new
        .payees
        .iter()
        .map(|payee| {
            let line_id = derived("line", &format!("{run_id}:{}", payee.employee_id));
            json!({"line_id": line_id.to_string(), "party_id": payee.party_id.to_string(),
                   "amount": payee.amount.to_string(),
                   "method": Method::for_amount(&new.currency, payee.amount).as_str(),
                   "payment_reference": files::reference(line_id),
                   "employee_id": payee.employee_id.to_string(),
                   "beneficiary_id": payee.beneficiary_id.to_string(),
                   "beneficiary_revision": payee.beneficiary_revision})
        })
        .collect();
    tx.execute(stmt(
        "INSERT INTO payment_run_lines \
         (line_id, run_id, entity_id, party_id, amount, method, payment_reference, employee_id, \
          beneficiary_id, beneficiary_revision, updated_command_id) \
         SELECT x.line_id, $1::uuid, $2::uuid, x.party_id, x.amount, x.method, \
                x.payment_reference, x.employee_id, x.beneficiary_id, x.beneficiary_revision, \
                $3::uuid \
           FROM jsonb_to_recordset($4::text::jsonb) AS x(line_id uuid, party_id uuid, \
                amount numeric, method text, payment_reference text, employee_id uuid, \
                beneficiary_id uuid, beneficiary_revision bigint)",
        vec![
            run_id.to_string().into(),
            entity_id.to_string().into(),
            inv.command_id.to_string().into(),
            json!(lines).to_string().into(),
        ],
    ))
    .await
    .map_err(CommandError::storage)?;
    Ok(run_id)
}

/// Why each line that cannot be paid now cannot, by line. Takes the lock every
/// payment of a salary takes, so what is owed cannot change until the end.
pub(super) async fn problems(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    run_id: Uuid,
    lines: &[Line],
) -> Result<Vec<(Uuid, &'static str)>, CommandError> {
    pay::lock_owed(tx, entity_id).await?;
    // Nor can the bank details, between this check and the file.
    tx.execute(stmt(
        "SELECT 1 FROM beneficiary_details WHERE beneficiary_id IN \
           (SELECT l.beneficiary_id FROM payment_run_lines l WHERE l.run_id = $1::uuid) \
         ORDER BY beneficiary_id FOR SHARE",
        vec![run_id.to_string().into()],
    ))
    .await
    .map_err(CommandError::storage)?;
    let owed = pay::owed(tx, entity_id).await?;
    Ok(lines
        .iter()
        .filter_map(|line| {
            let now = owed
                .iter()
                .find(|o| Some(o.employee_id) == line.employee_id);
            let why = match now {
                None => "employee_unknown",
                // Everything in open runs, this one included, is owed.
                Some(o) if o.in_payment_run > o.outstanding => "salary_not_owed",
                Some(o) if o.bank_problem.is_some() => match o.bank_problem.as_deref() {
                    Some("payee_account_mismatch") => vault::ACCOUNT_MISMATCH,
                    Some("payee_details_not_in_vault") => vault::NOT_IN_VAULT,
                    Some("no_bank_details") => "payee_changed",
                    _ => "payee_retired",
                },
                Some(o)
                    if o.beneficiary_id != line.beneficiary_id
                        || o.beneficiary_revision != line.beneficiary_revision =>
                {
                    "payee_changed"
                }
                Some(_) => return None,
            };
            Some((line.line_id, why))
        })
        .collect())
}

/// An exported salary run and its lines still with the bank, for recording what
/// the bank paid.
pub(crate) async fn in_file(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    run_id: Uuid,
) -> Result<(Run, Vec<Line>), CommandError> {
    let run = store::run(tx, entity_id, run_id, true).await?;
    if !run.salary {
        return Err(CommandError::not_found("payment_runs", run_id));
    }
    if run.status != "EXPORTED" {
        return Err(CommandError::forbidden(format!(
            "run_not_exported:{}",
            run.status
        )));
    }
    let lines = store::lines_in(tx, run_id, &["IN_FILE"]).await?;
    Ok((run, lines))
}

/// The bank paid these lines: `payment_id` is payroll's record of it.
pub(crate) async fn mark_paid(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    run_id: Uuid,
    payment_id: Uuid,
) -> Result<(), CommandError> {
    tx.execute(stmt(
        "UPDATE payment_run_lines SET state = 'PAID', salary_payment_id = $2::uuid, \
           updated_command_id = $3::uuid, updated_at = NOW(), row_version = row_version + 1 \
         WHERE run_id = $1::uuid AND state = 'IN_FILE'",
        vec![
            run_id.to_string().into(),
            payment_id.to_string().into(),
            inv.command_id.to_string().into(),
        ],
    ))
    .await
    .map_err(CommandError::storage)?;
    close_if_done(tx, run_id).await
}
