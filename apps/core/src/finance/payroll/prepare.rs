//! Runs computed here (requirements 4.1, 4.2, 4.11 and 5.8): prepared for every
//! employee of a month, computed again when an input changes, and once more at
//! posting, when the lines have to come out exactly as they were approved.

use std::collections::BTreeMap;

use chrono::NaiveDate;
use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DatabaseTransaction};
use serde_json::{json, Value};
use uuid::Uuid;

use super::compute::{line, Facts, Inputs};
use super::pack::{self, Reviewed};
use super::rules::{on, tax_year, Regime};
use super::runs::{self, Line, NewRun, Run};
use super::structure::{self, Entry};
use super::{access, done, month, month_end, parsed, today, Pay};
use crate::db::DbRegistry;
use crate::finance::authorization::{capability as cap, ResolvedExecutionContext};
use crate::finance::commands::error::CommandError;
use crate::finance::commands::uow::{self, Execution};
use crate::finance::documents_out::{envelope, id, rows, stmt, text};
use crate::finance::reporting::cash_flow::{functional_currency, primary_book};

pub const OP_PREPARE: &str = "payroll.run.prepare";
pub const OP_RECOMPUTE: &str = "payroll.run.recompute";
pub const OP_ADJUST: &str = "payroll.run.adjust";

/// Everything on record that a month's lines follow from. `$1` entity, `$2` the
/// month's first day, `$3` its last, `$4` and `$5` the tax year's name and first
/// day, `$6` the first day of the ESI contribution period.
pub const BASIS: &str = "SELECT e.employee_id::text AS employee_id, \
        r.revision AS employee_revision, r.joined_on::text AS joined_on, \
        r.exit_on::text AS exit_on, r.work_state, r.pt_category, r.pf_member, r.uan, \
        r.pf_on_actual, (r.beneficiary_id IS NOT NULL) AS has_bank, \
        EXISTS (SELECT 1 FROM party_tax_identities t WHERE t.party_id = e.party_id \
                   AND t.jurisdiction = 'IN' AND t.identity_type = 'PAN') AS has_pan, \
        a.revision AS assignment_revision, a.structure_id::text AS structure_id, \
        a.structure_revision, a.amounts, s.components AS entries, \
        d.revision AS declaration_revision, d.regime, \
        COALESCE(d.previous_taxable, 0)::text AS previous_taxable, \
        COALESCE(d.previous_tax, 0)::text AS previous_tax, \
        COALESCE(d.other_income, 0)::text AS other_income, \
        COALESCE(d.deductions, 0)::text AS deductions, \
        y.taxable, y.tax, y.pt, w.esi_first_wage \
   FROM payroll_employees e \
   JOIN LATERAL (SELECT x.* FROM payroll_employee_revisions x \
                  WHERE x.employee_id = e.employee_id \
                  ORDER BY (x.effective_from <= $3::date) DESC, \
                           CASE WHEN x.effective_from <= $3::date THEN -x.revision \
                                ELSE x.revision END LIMIT 1) r ON TRUE \
   LEFT JOIN LATERAL (SELECT x.* FROM payroll_assignments x \
                  WHERE x.employee_id = e.employee_id AND x.effective_from <= $3::date \
                  ORDER BY x.effective_from DESC, x.revision DESC LIMIT 1) a ON TRUE \
   LEFT JOIN payroll_structure_revisions s \
          ON s.structure_id = a.structure_id AND s.revision = a.structure_revision \
   LEFT JOIN LATERAL (SELECT x.* FROM payroll_tax_declarations x \
                  WHERE x.employee_id = e.employee_id AND x.tax_year = $4 \
                  ORDER BY x.revision DESC LIMIT 1) d ON TRUE \
   CROSS JOIN LATERAL (SELECT \
          COALESCE(SUM(COALESCE((l.trace->>'taxable')::numeric, l.gross)), 0)::text AS taxable, \
          COALESCE(SUM(l.income_tax), 0)::text AS tax, \
          COALESCE(SUM(l.professional_tax), 0)::text AS pt \
        FROM payroll_run_lines l JOIN payroll_runs g ON g.run_id = l.run_id \
       WHERE l.employee_id = e.employee_id AND g.state = 'POSTED' \
         AND g.period_month >= $5::date \
         AND (g.period_month < $2::date \
              OR (g.period_month = $2::date AND g.kind = 'ADJUSTMENT'))) y \
   LEFT JOIN LATERAL (SELECT l.trace->>'esi_wage' AS esi_first_wage \
        FROM payroll_run_lines l JOIN payroll_runs g ON g.run_id = l.run_id \
       WHERE l.employee_id = e.employee_id AND g.state = 'POSTED' AND g.kind = 'REGULAR' \
         AND g.period_month >= $6::date AND g.period_month < $2::date \
         AND l.trace->>'esi_wage' IS NOT NULL \
       ORDER BY g.period_month LIMIT 1) w ON TRUE \
  WHERE e.entity_id = $1::uuid \
    AND (r.joined_on IS NULL OR r.joined_on <= $3::date) \
    AND (r.exit_on IS NULL OR r.exit_on >= $2::date) \
  ORDER BY e.employee_id";

/// Live regular runs of earlier months of the tax year not posted yet. `$1`
/// entity, `$2` the year's first day, `$3` the month.
const EARLIER: &str = "SELECT 1 AS n FROM payroll_runs WHERE entity_id = $1::uuid \
    AND kind = 'REGULAR' AND state IN ('DRAFT','SUBMITTED','APPROVED') \
    AND period_month >= $2::date AND period_month < $3::date LIMIT 1";

fn facts(row: &Value, earlier_month_unposted: bool) -> Result<Facts, CommandError> {
    let date = |key: &str| text(row, key).and_then(|d| d.parse().ok());
    let flag = |key: &str| row[key] == json!(true);
    let own = |key: &str| text(row, key).map(str::to_string);
    let monthly = if row["entries"].is_null() {
        None
    } else {
        let entries: Vec<Entry> = serde_json::from_value(row["entries"].clone())
            .map_err(|_| CommandError::dependency("structure_decode"))?;
        let amounts: BTreeMap<String, Decimal> = row["amounts"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(code, amount)| Some((code.clone(), amount.as_str()?.parse().ok()?)))
            .collect::<Option<_>>()
            .ok_or_else(|| CommandError::dependency("assignment_decode"))?;
        Some(structure::monthly(&entries, &amounts))
    };
    Ok(Facts {
        employee_id: parsed(row, "employee_id")?,
        joined_on: date("joined_on"),
        exit_on: date("exit_on"),
        work_state: own("work_state"),
        pt_category: own("pt_category").unwrap_or_else(|| "DEFAULT".to_string()),
        pf_member: flag("pf_member"),
        uan: own("uan"),
        pf_on_actual: flag("pf_on_actual"),
        has_pan: flag("has_pan"),
        has_bank: flag("has_bank"),
        monthly,
        regime: text(row, "regime").and_then(Regime::parse),
        previous_taxable: parsed(row, "previous_taxable")?,
        previous_tax: parsed(row, "previous_tax")?,
        other_income: parsed(row, "other_income")?,
        deductions: parsed(row, "deductions")?,
        taxable_before: parsed(row, "taxable")?,
        tax_before: parsed(row, "tax")?,
        pt_before: parsed(row, "pt")?,
        esi_first_wage: text(row, "esi_first_wage").and_then(|w| w.parse().ok()),
        earlier_month_unposted,
        basis: json!({"employee_revision": row["employee_revision"],
                      "assignment_revision": row["assignment_revision"],
                      "structure_id": row["structure_id"],
                      "structure_revision": row["structure_revision"],
                      "declaration_revision": row["declaration_revision"],
                      "taxable_before": row["taxable"], "tax_before": row["tax"],
                      "pt_before": row["pt"]}),
    })
}

/// The lines of a month from what is on record now.
async fn compute(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    first: NaiveDate,
    reviewed: &Reviewed,
    inputs: &BTreeMap<Uuid, Inputs>,
) -> Result<Vec<Line>, CommandError> {
    let end = month_end(first);
    let rules = on(&reviewed.rules, end);
    let (year, year_start, _) = tax_year(first);
    let esi_start = rules.esi.map_or(first, |r| r.period_start(first));
    let earlier = rows(
        tx,
        EARLIER,
        vec![
            id(&entity_id),
            year_start.to_string().into(),
            first.to_string().into(),
        ],
    )
    .await?;
    let components = structure::components(tx, entity_id).await?;
    let known = rows(
        tx,
        BASIS,
        vec![
            id(&entity_id),
            first.to_string().into(),
            end.to_string().into(),
            year.into(),
            year_start.to_string().into(),
            esi_start.to_string().into(),
        ],
    )
    .await?;
    if known.len() > super::MAX_EMPLOYEES {
        return Err(CommandError::forbidden("too_many_employees"));
    }
    let nothing = Inputs::default();
    known
        .iter()
        .map(|row| {
            let facts = facts(row, !earlier.is_empty())?;
            let given = inputs.get(&facts.employee_id).unwrap_or(&nothing);
            Ok(line(first, &facts, given, &components, &rules))
        })
        .collect()
}

/// Everybody a person gave inputs for has a line.
fn all_have_lines(given: &BTreeMap<Uuid, Inputs>, lines: &[Line]) -> Result<(), CommandError> {
    let missing = given
        .keys()
        .any(|e| !lines.iter().any(|l| l.employee_id == *e));
    if missing {
        return Err(CommandError::not_found("payroll_employees", "unknown"));
    }
    Ok(())
}

fn check_inputs(first: NaiveDate, inputs: &BTreeMap<Uuid, Inputs>) -> Result<(), CommandError> {
    use chrono::Datelike;
    let days = Decimal::from(month_end(first).day());
    for given in inputs.values() {
        let lop = given.lop_days;
        if lop < Decimal::ZERO || lop > days || lop.normalize().scale() > 1 {
            return Err(CommandError::forbidden("lop_days_invalid"));
        }
        let fine = |a: &Decimal| *a >= Decimal::ZERO && a.normalize().scale() <= 2;
        if !given.one_offs.values().all(fine) {
            return Err(CommandError::forbidden("amount_invalid"));
        }
    }
    Ok(())
}

fn inputs_json(inputs: &BTreeMap<Uuid, Inputs>) -> Value {
    inputs
        .iter()
        .map(|(employee, given)| (employee.to_string(), given.json()))
        .collect::<serde_json::Map<_, _>>()
        .into()
}

fn not_reviewed() -> CommandError {
    CommandError::new(
        "FORBIDDEN",
        "payroll_rules_not_reviewed",
        "review the statutory figures in payroll settings first",
    )
}

/// `payroll.run.prepare` — the month's draft run, a line for everybody employed
/// in it.
pub async fn prepare(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    period: &str,
    inputs: BTreeMap<Uuid, Inputs>,
) -> Result<Execution, CommandError> {
    access::require(ctx, cap::PAYROLL_PREPARE)?;
    let first = month(period).ok_or_else(|| CommandError::forbidden("month_invalid"))?;
    check_inputs(first, &inputs)?;
    let payload = json!({"month": period, "inputs": inputs_json(&inputs)});
    let env = envelope(ctx, OP_PREPARE, idempotency_key, payload, None);
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let entity_id = inv.envelope.entity_id;
            if first > today(tx, entity_id).await? {
                return Err(CommandError::forbidden("month_not_started"));
            }
            let reviewed = pack::in_use(tx, entity_id)
                .await?
                .ok_or_else(not_reviewed)?;
            let lines = compute(tx, entity_id, first, &reviewed, &inputs).await?;
            if lines.is_empty() {
                return Err(CommandError::forbidden("nobody_employed"));
            }
            all_have_lines(&inputs, &lines)?;
            let currency = functional_currency(tx, entity_id).await?;
            if currency != "INR" {
                return Err(CommandError::forbidden("payroll_is_for_rupees"));
            }
            let new = NewRun {
                book_id: primary_book(tx, entity_id).await?,
                month: first,
                kind: "REGULAR",
                source: "COMPUTED",
                currency: &currency,
                pins: json!({"pack_id": pack::PACK_ID, "version": reviewed.version}),
                lines: &lines,
            };
            let run_id = runs::insert(tx, &inv, &new).await?;
            Ok(done(
                runs::KIND,
                "PAYROLL_RUN",
                run_id,
                json!({"run_id": run_id.to_string(), "state": "DRAFT", "row_version": 1}),
            ))
        })
    })
    .await
}

/// The inputs a run's lines were computed with.
fn inputs_of(lines: &[Line]) -> Result<BTreeMap<Uuid, Inputs>, CommandError> {
    lines
        .iter()
        .map(|l| Some((l.employee_id, Inputs::parse(&l.inputs)?)))
        .collect::<Option<_>>()
        .ok_or_else(|| CommandError::dependency("run_inputs_decode"))
}

/// `payroll.run.recompute` — a draft again from what is on record now, with
/// these employees' inputs changed.
pub async fn recompute(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    run_id: Uuid,
    expected_version: i64,
    changed: BTreeMap<Uuid, Inputs>,
) -> Result<Execution, CommandError> {
    access::require(ctx, cap::PAYROLL_PREPARE)?;
    let payload = json!({"run_id": run_id.to_string(), "expected_version": expected_version,
                         "inputs": inputs_json(&changed)});
    let target = Some((runs::KIND, run_id.to_string()));
    let env = envelope(ctx, OP_RECOMPUTE, idempotency_key, payload, target);
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let entity_id = inv.envelope.entity_id;
            let run = runs::seen(tx, entity_id, run_id, expected_version, &["DRAFT"]).await?;
            if run.source != "COMPUTED" || run.kind != "REGULAR" {
                return Err(CommandError::forbidden("run_is_not_computed"));
            }
            check_inputs(run.month, &changed)?;
            let mut inputs = inputs_of(&runs::lines(tx, run_id).await?)?;
            inputs.extend(changed.clone());
            // The figures in use now: a draft follows a newer review.
            let reviewed = pack::in_use(tx, entity_id)
                .await?
                .ok_or_else(not_reviewed)?;
            let lines = compute(tx, entity_id, run.month, &reviewed, &inputs).await?;
            all_have_lines(&changed, &lines)?;
            let pins = json!({"pack_id": pack::PACK_ID, "version": reviewed.version});
            tx.execute(stmt(
                "DELETE FROM payroll_run_lines WHERE run_id = $1::uuid",
                vec![id(&run_id)],
            ))
            .await?;
            runs::insert_lines(tx, entity_id, run_id, &lines).await?;
            tx.execute(stmt(
                "UPDATE payroll_runs SET compute_version = compute_version + 1, digest = $2, \
                        pins = $3::text::jsonb, updated_at = NOW(), \
                        row_version = row_version + 1 WHERE run_id = $1::uuid",
                vec![
                    id(&run_id),
                    runs::digest(run.month, &run.kind, &run.source, &pins, &lines).into(),
                    pins.to_string().into(),
                ],
            ))
            .await?;
            runs::event(tx, &inv, run_id, "RECOMPUTED", None).await?;
            Ok(runs::answer(&run, "DRAFT"))
        })
    })
    .await
}

/// At posting: the lines computed again, from what is on record now and the
/// figures the run is pinned to. Lines a person gave are as they are.
pub(super) async fn again(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    run: &Run,
    pins: &Value,
    lines: Vec<Line>,
) -> Result<Vec<Line>, CommandError> {
    if run.source != "COMPUTED" || run.kind != "REGULAR" {
        return Ok(lines);
    }
    let version = text(pins, "version")
        .ok_or_else(|| CommandError::dependency("run_pins_missing"))?
        .to_string();
    let reviewed = pack::pinned(tx, entity_id, &version).await?;
    compute(tx, entity_id, run.month, &reviewed, &inputs_of(&lines)?).await
}

/// `payroll.run.adjust` — a correction after posting: what each employee's pay
/// should change by, up or down, as a person gives it.
pub async fn adjust(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    period: &str,
    changes: Vec<(Uuid, Pay)>,
) -> Result<Execution, CommandError> {
    access::require(ctx, cap::PAYROLL_PREPARE)?;
    let first = month(period).ok_or_else(|| CommandError::forbidden("month_invalid"))?;
    let mut lines = Vec::with_capacity(changes.len());
    for (employee_id, mut pay) in changes {
        pay.net = pay.gross - pay.deductions();
        if pay.amounts().iter().any(|a| a.normalize().scale() > 2) || pay == Pay::default() {
            return Err(CommandError::forbidden("amount_invalid"));
        }
        if lines.iter().any(|l: &Line| l.employee_id == employee_id) {
            return Err(CommandError::forbidden("employee_named_twice"));
        }
        lines.push(Line::of(employee_id, pay));
    }
    if lines.is_empty() {
        return Err(CommandError::forbidden("employees_required"));
    }
    let payload = json!({"month": period, "lines": lines.iter().map(|l| {
        json!({"employee_id": l.employee_id.to_string(), "pay": l.pay.json()})
    }).collect::<Vec<_>>()});
    let env = envelope(ctx, OP_ADJUST, idempotency_key, payload, None);
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let entity_id = inv.envelope.entity_id;
            if first > today(tx, entity_id).await? {
                return Err(CommandError::forbidden("month_not_started"));
            }
            let ours = super::employees::known(tx, entity_id).await?;
            if !lines
                .iter()
                .all(|l| ours.iter().any(|k| k.employee_id == l.employee_id))
            {
                return Err(CommandError::not_found("payroll_employees", "unknown"));
            }
            let currency = functional_currency(tx, entity_id).await?;
            let new = NewRun {
                book_id: primary_book(tx, entity_id).await?,
                month: first,
                kind: "ADJUSTMENT",
                source: "COMPUTED",
                currency: &currency,
                pins: json!({}),
                lines: &lines,
            };
            let run_id = runs::insert(tx, &inv, &new).await?;
            Ok(done(
                runs::KIND,
                "PAYROLL_RUN",
                run_id,
                json!({"run_id": run_id.to_string(), "state": "DRAFT", "row_version": 1}),
            ))
        })
    })
    .await
}
