//! Every payroll read. Each asks [`access::require`] first; none is in the
//! assistant's read registry (requirement 14.2).

use rust_decimal::Decimal;
use sea_orm::DatabaseTransaction;
use serde_json::{json, Value};
use uuid::Uuid;

use super::rules::tax_year;
use super::{
    access, employees, journal, liabilities, pack, pay, registers, runs, setup, structure, Pay,
};
use crate::finance::authorization::{capability as cap, ResolvedExecutionContext};
use crate::finance::commands::error::CommandError;
use crate::finance::documents_out::{id, row, rows};
use crate::render::format_money;

/// Most rows a list answers with; they are by month, so this is years of them.
const MOST: i64 = 500;

/// Who asks, and for which company.
fn reader(ctx: &ResolvedExecutionContext) -> Result<Uuid, CommandError> {
    access::require(ctx, cap::PAYROLL_READ)?;
    Ok(ctx.entity_id())
}

pub async fn settings(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
) -> Result<Value, CommandError> {
    let entity_id = reader(ctx)?;
    setup::read(tx, entity_id).await
}

pub async fn employees(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
) -> Result<Value, CommandError> {
    let entity_id = reader(ctx)?;
    let items = rows(tx, employees::EMPLOYEES, vec![id(&entity_id)]).await?;
    Ok(json!({ "items": items }))
}

/// The registers, newest month first. `$1` entity, `$2` limit.
pub const REGISTERS: &str = "SELECT g.register_id::text AS register_id, \
        g.period_month::text AS period_month, g.file_name, g.state, \
        g.run_id::text AS run_id, g.created_at, g.row_version \
   FROM payroll_registers g WHERE g.entity_id = $1::uuid \
  ORDER BY g.period_month DESC, g.created_at DESC, g.register_id LIMIT $2";

pub async fn registers(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
) -> Result<Value, CommandError> {
    let entity_id = reader(ctx)?;
    let items = rows(tx, REGISTERS, vec![id(&entity_id), MOST.into()]).await?;
    Ok(json!({ "items": items }))
}

pub async fn register(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    register_id: Uuid,
) -> Result<Value, CommandError> {
    let entity_id = reader(ctx)?;
    registers::show(tx, entity_id, register_id).await
}

/// The runs with their totals, newest month first. `$1` entity, `$2` one run or
/// null, `$3` limit.
pub const RUNS: &str = "SELECT r.run_id::text AS run_id, r.period_month::text AS period_month, \
        r.kind, r.source, r.state, r.currency, r.approval_id::text AS approval_id, \
        r.journal_id::text AS journal_id, r.reversal_journal_id::text AS reversal_journal_id, \
        r.compute_version, r.pins, r.created_by_id::text AS created_by_id, r.created_at, \
        r.row_version, t.employee_count, t.gross, t.deductions, t.employer_cost, t.net \
   FROM payroll_runs r \
   CROSS JOIN LATERAL (SELECT COUNT(*) AS employee_count, \
          COALESCE(SUM(l.gross), 0)::numeric(28,4)::text AS gross, \
          COALESCE(SUM(l.gross - l.net), 0)::numeric(28,4)::text AS deductions, \
          COALESCE(SUM(l.pf_employer + l.esi_employer), 0)::numeric(28,4)::text \
             AS employer_cost, \
          COALESCE(SUM(l.net), 0)::numeric(28,4)::text AS net \
        FROM payroll_run_lines l WHERE l.run_id = r.run_id) t \
  WHERE r.entity_id = $1::uuid AND ($2::text IS NULL OR r.run_id = $2::uuid) \
  ORDER BY r.period_month DESC, r.created_at DESC, r.run_id LIMIT $3";

pub async fn runs(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
) -> Result<Value, CommandError> {
    let entity_id = reader(ctx)?;
    let none = Option::<String>::None;
    let items = rows(tx, RUNS, vec![id(&entity_id), none.into(), MOST.into()]).await?;
    Ok(json!({ "items": items }))
}

/// A run's lines with who they are. `$1` run.
pub const RUN_LINES: &str = "SELECT l.employee_id::text AS employee_id, e.employee_code, \
        p.display_name AS employee_name, l.gross::text AS gross, \
        l.pf_employee::text AS pf_employee, l.esi_employee::text AS esi_employee, \
        l.professional_tax::text AS professional_tax, l.income_tax::text AS income_tax, \
        l.other_deductions::text AS other_deductions, l.net::text AS net, \
        l.pf_employer::text AS pf_employer, l.esi_employer::text AS esi_employer, \
        l.inputs, l.components, l.exceptions, l.trace \
   FROM payroll_run_lines l \
   JOIN payroll_employees e ON e.employee_id = l.employee_id \
   JOIN parties p ON p.party_id = e.party_id \
  WHERE l.run_id = $1::uuid ORDER BY e.employee_code";

/// What happened to a run. `$1` run.
pub const RUN_EVENTS: &str = "SELECT v.seq, v.kind, v.note, v.actor_id::text AS actor_id, \
        v.created_at \
   FROM payroll_run_events v WHERE v.run_id = $1::uuid ORDER BY v.seq";

/// `payroll/run` — the run, every line, and the journal it makes or made.
pub async fn run(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    run_id: Uuid,
) -> Result<Value, CommandError> {
    let entity_id = reader(ctx)?;
    let one = vec![id(&entity_id), run_id.to_string().into(), 1i64.into()];
    let mut found = row(tx, RUNS, one)
        .await?
        .ok_or_else(|| CommandError::not_found("payroll_runs", run_id))?;
    let sum = runs::lines(tx, run_id)
        .await?
        .iter()
        .fold(Pay::default(), |sum, l| sum.plus(&l.pay));
    let accounts = setup::current(tx, entity_id)
        .await?
        .map(|s| s.accounts)
        .unwrap_or_default();
    let plan: Vec<Value> = journal::plan(&sum)
        .iter()
        .map(|(role, amount)| {
            let zero = Decimal::ZERO;
            let (debit, credit) = if *amount > zero {
                (*amount, zero)
            } else {
                (zero, -*amount)
            };
            json!({"role": role.as_str(), "account_number": accounts.get(role),
                   "debit": format_money(&debit), "credit": format_money(&credit)})
        })
        .collect();
    found["totals"] = sum.json();
    found["journal"] = json!(plan);
    found["lines"] = json!(rows(tx, RUN_LINES, vec![id(&run_id)]).await?);
    found["events"] = json!(rows(tx, RUN_EVENTS, vec![id(&run_id)]).await?);
    Ok(found)
}

/// `payroll/outstanding` — what each employee is still owed.
pub async fn outstanding(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
) -> Result<Value, CommandError> {
    let entity_id = reader(ctx)?;
    let items = rows(tx, pay::OWED, vec![id(&entity_id)]).await?;
    let (mut owed, mut held) = (Decimal::ZERO, Decimal::ZERO);
    for item in &items {
        let outstanding: Decimal = super::parsed(item, "outstanding")?;
        owed += outstanding.max(Decimal::ZERO);
        held += super::parsed::<Decimal>(item, "in_payment_run")?;
    }
    Ok(json!({"items": items, "total": format_money(&owed),
              "in_payment_runs": format_money(&held)}))
}

/// The payment runs that pay salaries. `$1` entity, `$2` one run or null, `$3`
/// limit.
pub const PAY_RUNS: &str = "SELECT r.run_id::text AS run_id, r.status, r.format, \
        r.pay_date::text AS pay_date, r.currency, r.line_count, \
        r.control_total::text AS control_total, r.bank_account_id::text AS bank_account_id, \
        b.display_name AS bank_account_name, (b.secret_ref IS NOT NULL) AS bank_details_stored, \
        r.file_name, r.file_sha256::text AS file_sha256, r.created_at, \
        r.created_by_id::text AS created_by_id, r.exported_at, \
        r.exported_by_id::text AS exported_by_id, r.ended_at, r.row_version \
   FROM payment_runs r JOIN bank_accounts b ON b.bank_account_id = r.bank_account_id \
  WHERE r.entity_id = $1::uuid AND r.purpose = 'SALARY' \
    AND ($2::text IS NULL OR r.run_id = $2::uuid) \
  ORDER BY r.created_at DESC, r.run_id LIMIT $3";

pub async fn pay_runs(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
) -> Result<Value, CommandError> {
    let entity_id = reader(ctx)?;
    let none = Option::<String>::None;
    let items = rows(tx, PAY_RUNS, vec![id(&entity_id), none.into(), MOST.into()]).await?;
    Ok(json!({ "items": items }))
}

/// The lines of a salary run. `$1` run.
pub const PAY_RUN_LINES: &str = "SELECT l.line_id::text AS line_id, \
        l.employee_id::text AS employee_id, e.employee_code, p.display_name AS employee_name, \
        d.account_display AS bank_account, l.amount::text AS amount, l.method, \
        l.payment_reference, l.state, l.return_reason, \
        l.salary_payment_id::text AS salary_payment_id \
   FROM payment_run_lines l \
   JOIN payroll_employees e ON e.employee_id = l.employee_id \
   JOIN parties p ON p.party_id = e.party_id \
   LEFT JOIN beneficiary_details d ON d.beneficiary_id = l.beneficiary_id \
  WHERE l.run_id = $1::uuid ORDER BY e.employee_code, l.line_id";

pub async fn pay_run(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    run_id: Uuid,
) -> Result<Value, CommandError> {
    let entity_id = reader(ctx)?;
    let one = vec![id(&entity_id), run_id.to_string().into(), 1i64.into()];
    let mut found = row(tx, PAY_RUNS, one)
        .await?
        .ok_or_else(|| CommandError::not_found("payment_runs", run_id))?;
    found["lines"] = json!(rows(tx, PAY_RUN_LINES, vec![id(&run_id)]).await?);
    Ok(found)
}

/// The salary payments recorded, with each employee's part. `$1` entity, `$2`
/// limit.
pub const SALARY_PAYMENTS: &str = "SELECT y.payment_id::text AS payment_id, \
        y.paid_on::text AS paid_on, y.bank_account_id::text AS bank_account_id, \
        b.display_name AS bank_account_name, y.reference, y.total::text AS total, \
        y.payment_run_id::text AS payment_run_id, y.created_at, \
        v.reversed_on::text AS reversed_on, v.reason AS reversal_reason, \
        (SELECT jsonb_agg(jsonb_build_object('employee_id', l.employee_id, \
                    'employee_code', e.employee_code, 'employee_name', p.display_name, \
                    'amount', l.amount::text, 'journal_id', l.journal_id) \
                    ORDER BY e.employee_code) \
           FROM payroll_salary_payment_lines l \
           JOIN payroll_employees e ON e.employee_id = l.employee_id \
           JOIN parties p ON p.party_id = e.party_id \
          WHERE l.payment_id = y.payment_id) AS lines \
   FROM payroll_salary_payments y \
   JOIN bank_accounts b ON b.bank_account_id = y.bank_account_id \
   LEFT JOIN payroll_salary_payment_reversals v ON v.payment_id = y.payment_id \
  WHERE y.entity_id = $1::uuid ORDER BY y.paid_on DESC, y.created_at DESC, y.payment_id LIMIT $2";

pub async fn salary_payments(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
) -> Result<Value, CommandError> {
    let entity_id = reader(ctx)?;
    // Each carries its lines, so fewer of them.
    let items = rows(tx, SALARY_PAYMENTS, vec![id(&entity_id), (MOST / 5).into()]).await?;
    Ok(json!({ "items": items }))
}

/// `payroll/rules` — the statutory figures with their sources, and who reviewed
/// them.
pub async fn rules(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
) -> Result<Value, CommandError> {
    let entity_id = reader(ctx)?;
    pack::show(tx, entity_id).await
}

/// `payroll/structures` — the components and the structures made of them.
pub async fn structures(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
) -> Result<Value, CommandError> {
    let entity_id = reader(ctx)?;
    let components = rows(tx, structure::COMPONENTS, vec![id(&entity_id)]).await?;
    let structures = rows(tx, structure::STRUCTURES, vec![id(&entity_id)]).await?;
    Ok(json!({"components": components, "structures": structures}))
}

/// An employee's pay, latest first. `$1` entity, `$2` employee.
pub const ASSIGNMENTS: &str = "SELECT a.revision, a.effective_from::text AS effective_from, \
        a.structure_id::text AS structure_id, a.structure_revision, s.name AS structure_name, \
        a.amounts, a.created_at \
   FROM payroll_assignments a \
   JOIN payroll_employees e ON e.employee_id = a.employee_id \
   JOIN payroll_structure_revisions s \
     ON s.structure_id = a.structure_id AND s.revision = a.structure_revision \
  WHERE e.entity_id = $1::uuid AND a.employee_id = $2::uuid ORDER BY a.revision DESC";

/// What an employee declared, latest first. `$1` entity, `$2` employee.
pub const DECLARATIONS: &str = "SELECT d.tax_year, d.revision, d.regime, \
        d.previous_taxable::text AS previous_taxable, d.previous_tax::text AS previous_tax, \
        d.other_income::text AS other_income, d.deductions::text AS deductions, d.created_at \
   FROM payroll_tax_declarations d \
   JOIN payroll_employees e ON e.employee_id = d.employee_id \
  WHERE e.entity_id = $1::uuid AND d.employee_id = $2::uuid \
  ORDER BY d.tax_year DESC, d.revision DESC";

/// `payroll/employee` — one employee with their pay and declarations.
pub async fn employee(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    employee_id: Uuid,
) -> Result<Value, CommandError> {
    let entity_id = reader(ctx)?;
    let mut found = rows(tx, employees::EMPLOYEES, vec![id(&entity_id)])
        .await?
        .into_iter()
        .find(|e| e["employee_id"] == json!(employee_id.to_string()))
        .ok_or_else(|| CommandError::not_found("payroll_employees", employee_id))?;
    let both = || vec![id(&entity_id), id(&employee_id)];
    found["assignments"] = json!(rows(tx, ASSIGNMENTS, both()).await?);
    found["declarations"] = json!(rows(tx, DECLARATIONS, both()).await?);
    Ok(found)
}

pub async fn liabilities(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
) -> Result<Value, CommandError> {
    let entity_id = reader(ctx)?;
    liabilities::show(tx, entity_id, MOST).await
}

/// One line of a run with everything a payslip says besides. `$1` entity, `$2`
/// run, `$3` employee, `$4` first day of the tax year.
pub const PAYSLIP: &str = "SELECT f.legal_name AS employer_name, e.employee_code, \
        p.display_name AS employee_name, g.period_month::text AS period_month, g.state, \
        g.currency, g.kind, g.source, l.components, l.trace, l.inputs, \
        l.gross::text AS gross, l.pf_employee::text AS pf_employee, \
        l.esi_employee::text AS esi_employee, l.professional_tax::text AS professional_tax, \
        l.income_tax::text AS income_tax, l.other_deductions::text AS other_deductions, \
        l.net::text AS net, l.pf_employer::text AS pf_employer, \
        l.esi_employer::text AS esi_employer, r.uan, r.esi_number, \
        b.account_display AS bank_account, \
        (SELECT 'XXXXXX' || RIGHT(t.identity_value, 4) FROM party_tax_identities t \
          WHERE t.party_id = e.party_id AND t.jurisdiction = 'IN' \
            AND t.identity_type = 'PAN' LIMIT 1) AS pan, \
        y.gross AS year_gross, y.income_tax AS year_income_tax, y.net AS year_net \
   FROM payroll_run_lines l \
   JOIN payroll_runs g ON g.run_id = l.run_id \
   JOIN legal_entity_profile f ON f.entity_id = g.entity_id \
   JOIN payroll_employees e ON e.employee_id = l.employee_id \
   JOIN parties p ON p.party_id = e.party_id \
   JOIN LATERAL (SELECT x.* FROM payroll_employee_revisions x \
                  WHERE x.employee_id = e.employee_id ORDER BY x.revision DESC LIMIT 1) r ON TRUE \
   LEFT JOIN beneficiary_details b ON b.beneficiary_id = r.beneficiary_id \
   CROSS JOIN LATERAL (SELECT SUM(m.gross)::text AS gross, SUM(m.income_tax)::text AS income_tax, \
                              SUM(m.net)::text AS net \
        FROM payroll_run_lines m JOIN payroll_runs h ON h.run_id = m.run_id \
       WHERE m.employee_id = l.employee_id AND h.period_month >= $4::date \
         AND h.period_month <= g.period_month \
         AND (h.state = 'POSTED' OR h.run_id = g.run_id)) y \
  WHERE g.entity_id = $1::uuid AND l.run_id = $2::uuid AND l.employee_id = $3::uuid";

/// `payroll/payslip` — a payslip, marked as a draft in words until the run is
/// posted.
pub async fn payslip(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    run_id: Uuid,
    employee_id: Uuid,
) -> Result<Value, CommandError> {
    let entity_id = reader(ctx)?;
    let missing = || CommandError::not_found("payroll_run_lines", employee_id);
    let month: chrono::NaiveDate = row(
        tx,
        "SELECT period_month::text AS period_month FROM payroll_runs \
          WHERE entity_id = $1::uuid AND run_id = $2::uuid",
        vec![id(&entity_id), id(&run_id)],
    )
    .await?
    .as_ref()
    .map(|r| super::parsed(r, "period_month"))
    .transpose()?
    .ok_or_else(missing)?;
    let mut found = row(
        tx,
        PAYSLIP,
        vec![
            id(&entity_id),
            id(&run_id),
            id(&employee_id),
            tax_year(month).1.to_string().into(),
        ],
    )
    .await?
    .ok_or_else(missing)?;
    found["month_words"] = json!(super::month_words(month));
    found["draft"] = json!(!matches!(
        found["state"].as_str(),
        Some("POSTED" | "REVERSED")
    ));
    Ok(found)
}
