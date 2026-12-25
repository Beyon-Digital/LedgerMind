//! What pay is made of (requirements 2.3, 2.4, 3.4, 3.6): components, the
//! structures that put them together, what each employee is on, and what they
//! declared for income tax. Every save is a new revision; none changes a run.

use std::collections::{BTreeMap, HashSet};

use chrono::NaiveDate;
use rust_decimal::{Decimal, RoundingStrategy};
use sea_orm::{ConnectionTrait, DatabaseTransaction};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use uuid::Uuid;

use super::rules::{Exact, Regime};
use super::{access, lock, parsed};
use crate::db::DbRegistry;
use crate::finance::authorization::{capability as cap, ResolvedExecutionContext};
use crate::finance::commands::error::CommandError;
use crate::finance::commands::types::HandlerOutcome;
use crate::finance::commands::uow::{self, Execution};
use crate::finance::documents_out::{changed, envelope, id, row, rows, stmt};
use crate::render::format_money;

pub const OP_COMPONENT: &str = "payroll.component.upsert";
pub const OP_STRUCTURE: &str = "payroll.structure.revise";
pub const OP_ASSIGN: &str = "payroll.assignment.revise";
pub const OP_DECLARE: &str = "payroll.declaration.revise";

/// Most components one structure holds.
const MAX_ENTRIES: usize = 40;
/// Most steps from a share to the fixed amount it rests on.
const MAX_STEPS: usize = 4;

/// One kind of earning or deduction.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Component {
    pub code: String,
    pub name: String,
    /// An earning; otherwise a deduction, which is no wage.
    pub earning: bool,
    pub pf_wage: bool,
    pub esi_wage: bool,
    pub pt_wage: bool,
    pub taxable: bool,
    /// Less for days not paid.
    pub prorate: bool,
}

/// One line of a structure: a fixed monthly amount, or a share of another
/// earning.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    pub code: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub percent_of: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rate: Option<Exact>,
}

pub(super) fn code(raw: &str) -> Option<String> {
    let code = raw.trim().to_uppercase();
    let fits = code.len() <= 32
        && code.starts_with(|c: char| c.is_ascii_uppercase())
        && code
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_');
    fits.then_some(code)
}

/// Why a structure cannot be used, given which codes are earnings.
pub fn check(entries: &[Entry], known: &BTreeMap<String, bool>) -> Result<(), String> {
    if entries.is_empty() || entries.len() > MAX_ENTRIES {
        return Err("structure_size".into());
    }
    let mut seen = HashSet::new();
    for entry in entries {
        if !known.contains_key(&entry.code) {
            return Err(format!("component_unknown:{}", entry.code));
        }
        if !seen.insert(entry.code.as_str()) {
            return Err(format!("component_twice:{}", entry.code));
        }
        match (&entry.percent_of, entry.rate) {
            (None, None) => {}
            (Some(of), Some(rate)) => {
                let share = rate.0 > Decimal::ZERO && rate.0 <= Decimal::TEN;
                let earning = known.get(of) == Some(&true);
                if !share || !earning || !entries.iter().any(|e| e.code == *of) {
                    return Err(format!("percent_of_invalid:{}", entry.code));
                }
            }
            _ => return Err(format!("percent_of_invalid:{}", entry.code)),
        }
    }
    // Following what each is a share of must end at a fixed amount.
    for entry in entries {
        let mut at = entry;
        for _ in 0..entries.len() {
            match &at.percent_of {
                None => break,
                Some(of) => at = entries.iter().find(|e| e.code == *of).unwrap_or(at),
            }
        }
        if at.percent_of.is_some() {
            return Err(format!("percent_of_circle:{}", entry.code));
        }
        let mut at = entry;
        for _ in 0..MAX_STEPS {
            match &at.percent_of {
                None => break,
                Some(of) => at = entries.iter().find(|e| e.code == *of).unwrap_or(at),
            }
        }
        if at.percent_of.is_some() {
            return Err(format!("percent_of_too_deep:{}", entry.code));
        }
    }
    Ok(())
}

/// Each component's full monthly amount: what the employee was given for the
/// fixed ones, and the share, to the paisa, for the others.
pub fn monthly(
    entries: &[Entry],
    amounts: &BTreeMap<String, Decimal>,
) -> BTreeMap<String, Decimal> {
    fn of(
        entries: &[Entry],
        amounts: &BTreeMap<String, Decimal>,
        code: &str,
        left: usize,
    ) -> Decimal {
        let entry = entries.iter().find(|e| e.code == code);
        match entry.and_then(|e| Some((e.percent_of.as_deref()?, e.rate?))) {
            // `check` refuses a circle; this only bounds one that got past it.
            Some((base, rate)) if left > 0 => (of(entries, amounts, base, left - 1) * rate.0)
                .round_dp_with_strategy(2, RoundingStrategy::MidpointAwayFromZero),
            _ => amounts.get(code).copied().unwrap_or(Decimal::ZERO),
        }
    }
    entries
        .iter()
        .map(|e| (e.code.clone(), of(entries, amounts, &e.code, entries.len())))
        .collect()
}

/// The components in their latest revision, retired ones too. `$1` entity.
pub const COMPONENTS: &str = "SELECT DISTINCT ON (c.code) c.code, c.revision, c.name, c.kind, \
        c.pf_wage, c.esi_wage, c.pt_wage, c.taxable, c.prorate, c.retired \
   FROM payroll_component_revisions c WHERE c.entity_id = $1::uuid \
  ORDER BY c.code, c.revision DESC";

/// The structures in their latest revision. `$1` entity.
pub const STRUCTURES: &str = "SELECT DISTINCT ON (s.structure_id) \
        s.structure_id::text AS structure_id, s.revision, s.name, s.components, s.created_at \
   FROM payroll_structure_revisions s WHERE s.entity_id = $1::uuid \
  ORDER BY s.structure_id, s.revision DESC";

pub(super) async fn components(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
) -> Result<BTreeMap<String, Component>, CommandError> {
    rows(tx, COMPONENTS, vec![id(&entity_id)])
        .await?
        .iter()
        .map(|r| {
            let flag = |key: &str| r[key] == json!(true);
            let code: String = parsed(r, "code")?;
            Ok((
                code.clone(),
                Component {
                    code,
                    name: parsed(r, "name")?,
                    earning: r["kind"] == "EARNING",
                    pf_wage: flag("pf_wage"),
                    esi_wage: flag("esi_wage"),
                    pt_wage: flag("pt_wage"),
                    taxable: flag("taxable"),
                    prorate: flag("prorate"),
                },
            ))
        })
        .collect()
}

/// The answer to every save here: a receipt is read without payroll, so it says
/// which revision, not whose.
fn saved(kind: &str, command: Uuid, revision: i32, more: Value) -> HandlerOutcome {
    let (ids, effects) = changed(kind, "PAYROLL_SETUP", command);
    let mut result = json!({ "revision": revision });
    if let (Some(result), Some(more)) = (result.as_object_mut(), more.as_object()) {
        result.extend(more.clone());
    }
    uow::succeeded(result, ids, effects)
}

/// The latest revision number a query finds, 0 for none; refused unless it is
/// the one the person saw.
async fn expect(
    tx: &DatabaseTransaction,
    sql: &str,
    params: Vec<sea_orm::Value>,
    expected: i32,
) -> Result<i32, CommandError> {
    let revision = row(tx, sql, params)
        .await?
        .and_then(|r| r["revision"].as_i64())
        .unwrap_or(0) as i32;
    if revision != expected {
        return Err(CommandError::version_conflict("payroll_setup", "changed"));
    }
    Ok(revision + 1)
}

/// `payroll.component.upsert`.
pub async fn save_component(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    expected_revision: i32,
    mut component: Component,
    retired: bool,
) -> Result<Execution, CommandError> {
    access::require(ctx, cap::PAYROLL_MANAGE)?;
    component.code =
        code(&component.code).ok_or_else(|| CommandError::forbidden("component_code_invalid"))?;
    component.name = component.name.trim().to_string();
    if component.name.is_empty() || component.name.chars().count() > 100 {
        return Err(CommandError::forbidden("component_name_required"));
    }
    let wage = component.pf_wage || component.esi_wage || component.pt_wage || component.taxable;
    if !component.earning && wage {
        return Err(CommandError::forbidden("deduction_is_no_wage"));
    }
    let payload = json!({"expected_revision": expected_revision, "component": component,
                         "retired": retired});
    let env = envelope(ctx, OP_COMPONENT, idempotency_key, payload, None);
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let entity_id = inv.envelope.entity_id;
            lock(tx, "setup", entity_id).await?;
            let next = expect(
                tx,
                "SELECT MAX(revision) AS revision FROM payroll_component_revisions \
                  WHERE entity_id = $1::uuid AND code = $2",
                vec![id(&entity_id), component.code.clone().into()],
                expected_revision,
            )
            .await?;
            let kind = if component.earning {
                "EARNING"
            } else {
                "DEDUCTION"
            };
            tx.execute(stmt(
                "INSERT INTO payroll_component_revisions \
                 (entity_id, code, revision, name, kind, pf_wage, esi_wage, pt_wage, taxable, \
                  prorate, retired, created_command_id, created_by_id) \
                 VALUES ($1::uuid, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12::uuid, \
                         $13::uuid)",
                vec![
                    id(&entity_id),
                    component.code.into(),
                    next.into(),
                    component.name.into(),
                    kind.into(),
                    component.pf_wage.into(),
                    component.esi_wage.into(),
                    component.pt_wage.into(),
                    component.taxable.into(),
                    component.prorate.into(),
                    retired.into(),
                    id(&inv.command_id),
                    id(&inv.context.principal().id()),
                ],
            ))
            .await?;
            Ok(saved(
                "payroll_components",
                inv.command_id,
                next,
                Value::Null,
            ))
        })
    })
    .await
}

/// `payroll.structure.revise` — a new structure, or the next revision of one.
pub async fn save_structure(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    structure_id: Option<Uuid>,
    expected_revision: i32,
    name: &str,
    entries: Vec<Entry>,
) -> Result<Execution, CommandError> {
    access::require(ctx, cap::PAYROLL_MANAGE)?;
    let name = name.trim().to_string();
    if name.is_empty() || name.chars().count() > 100 {
        return Err(CommandError::forbidden("structure_name_required"));
    }
    let payload = json!({"structure_id": structure_id.map(|s| s.to_string()),
        "expected_revision": expected_revision, "name": name, "components": entries});
    let env = envelope(ctx, OP_STRUCTURE, idempotency_key, payload, None);
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let entity_id = inv.envelope.entity_id;
            lock(tx, "setup", entity_id).await?;
            let usable: BTreeMap<String, bool> = rows(tx, COMPONENTS, vec![id(&entity_id)])
                .await?
                .iter()
                .filter(|c| c["retired"] == json!(false))
                .map(|c| Ok((parsed(c, "code")?, c["kind"] == "EARNING")))
                .collect::<Result<_, CommandError>>()?;
            check(&entries, &usable).map_err(CommandError::forbidden)?;
            let structure = structure_id.unwrap_or(inv.command_id);
            let next = expect(
                tx,
                "SELECT MAX(revision) AS revision FROM payroll_structure_revisions \
                  WHERE entity_id = $1::uuid AND structure_id = $2::uuid",
                vec![id(&entity_id), id(&structure)],
                expected_revision,
            )
            .await?;
            if structure_id.is_some() && next == 1 {
                return Err(CommandError::not_found("payroll_structures", structure));
            }
            tx.execute(stmt(
                "INSERT INTO payroll_structure_revisions \
                 (structure_id, revision, entity_id, name, components, created_command_id, \
                  created_by_id) \
                 VALUES ($1::uuid, $2, $3::uuid, $4, $5::text::jsonb, $6::uuid, $7::uuid)",
                vec![
                    id(&structure),
                    next.into(),
                    id(&entity_id),
                    name.into(),
                    json!(entries).to_string().into(),
                    id(&inv.command_id),
                    id(&inv.context.principal().id()),
                ],
            ))
            .await?;
            let which = json!({"structure_id": structure.to_string()});
            Ok(saved("payroll_structures", inv.command_id, next, which))
        })
    })
    .await
}

/// The employee is this company's.
async fn check_employee(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    employee_id: Uuid,
) -> Result<(), CommandError> {
    row(
        tx,
        "SELECT 1 AS n FROM payroll_employees WHERE entity_id = $1::uuid \
            AND employee_id = $2::uuid",
        vec![id(&entity_id), id(&employee_id)],
    )
    .await?
    .map(|_| ())
    .ok_or_else(|| CommandError::not_found("payroll_employees", "unknown"))
}

/// An amount of rupees and paise, not below zero, and no larger than a salary
/// could be: shares of shares of it still fit a decimal.
pub(super) fn plain(amount: Decimal) -> bool {
    amount >= Decimal::ZERO
        && amount <= Decimal::from(1_000_000_000_i64)
        && amount.normalize().scale() <= 2
}

/// `payroll.assignment.revise` input.
#[derive(Debug, Clone)]
pub struct AssignSpec {
    pub employee_id: Uuid,
    pub expected_revision: i32,
    pub effective_from: NaiveDate,
    pub structure_id: Uuid,
    /// The monthly amount of each fixed component.
    pub amounts: BTreeMap<String, Decimal>,
}

/// `payroll.assignment.revise` — what an employee is paid from a date, on the
/// structure's latest revision.
pub async fn assign(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: AssignSpec,
) -> Result<Execution, CommandError> {
    access::require(ctx, cap::PAYROLL_MANAGE)?;
    if !spec.amounts.values().all(|a| plain(*a)) {
        return Err(CommandError::forbidden("amount_invalid"));
    }
    let amounts: BTreeMap<&str, String> = spec
        .amounts
        .iter()
        .map(|(code, amount)| (code.as_str(), format_money(amount)))
        .collect();
    let amounts = json!(amounts);
    let payload = json!({"employee_id": spec.employee_id.to_string(),
        "expected_revision": spec.expected_revision, "effective_from": spec.effective_from,
        "structure_id": spec.structure_id.to_string(), "amounts": amounts});
    let env = envelope(ctx, OP_ASSIGN, idempotency_key, payload, None);
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let entity_id = inv.envelope.entity_id;
            lock(tx, "setup", entity_id).await?;
            check_employee(tx, entity_id, spec.employee_id).await?;
            let structure = rows(tx, STRUCTURES, vec![id(&entity_id)])
                .await?
                .into_iter()
                .find(|s| s["structure_id"] == json!(spec.structure_id.to_string()))
                .ok_or_else(|| CommandError::not_found("payroll_structures", spec.structure_id))?;
            let entries: Vec<Entry> = serde_json::from_value(structure["components"].clone())
                .map_err(|_| CommandError::dependency("structure_decode"))?;
            let fixed: Vec<&str> = entries
                .iter()
                .filter(|e| e.percent_of.is_none())
                .map(|e| e.code.as_str())
                .collect();
            let given: Vec<&str> = spec.amounts.keys().map(String::as_str).collect();
            if fixed.len() != given.len() || !fixed.iter().all(|f| given.contains(f)) {
                return Err(CommandError::forbidden("amounts_do_not_match_structure"));
            }
            let next = expect(
                tx,
                "SELECT MAX(revision) AS revision FROM payroll_assignments \
                  WHERE employee_id = $1::uuid",
                vec![id(&spec.employee_id)],
                spec.expected_revision,
            )
            .await?;
            tx.execute(stmt(
                "INSERT INTO payroll_assignments \
                 (employee_id, revision, effective_from, structure_id, structure_revision, \
                  amounts, created_command_id, created_by_id) \
                 VALUES ($1::uuid, $2, $3::date, $4::uuid, $5, $6::text::jsonb, $7::uuid, \
                         $8::uuid)",
                vec![
                    id(&spec.employee_id),
                    next.into(),
                    spec.effective_from.to_string().into(),
                    id(&spec.structure_id),
                    (structure["revision"].as_i64().unwrap_or(0) as i32).into(),
                    amounts.to_string().into(),
                    id(&inv.command_id),
                    id(&inv.context.principal().id()),
                ],
            ))
            .await?;
            Ok(saved(
                "payroll_assignments",
                inv.command_id,
                next,
                Value::Null,
            ))
        })
    })
    .await
}

/// `payroll.declaration.revise` input.
#[derive(Debug, Clone)]
pub struct DeclareSpec {
    pub employee_id: Uuid,
    /// `2026-27`.
    pub tax_year: String,
    pub expected_revision: i32,
    pub regime: Regime,
    pub previous_taxable: Decimal,
    pub previous_tax: Decimal,
    pub other_income: Decimal,
    pub deductions: Decimal,
}

/// `payroll.declaration.revise` — an employee's choice of regime and what the
/// year's tax has to count besides the runs here.
pub async fn declare(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: DeclareSpec,
) -> Result<Execution, CommandError> {
    access::require(ctx, cap::PAYROLL_MANAGE)?;
    let starts = spec
        .tax_year
        .get(..4)
        .and_then(|y| y.parse().ok())
        .and_then(|y| NaiveDate::from_ymd_opt(y, 4, 1));
    if starts.map(|day| super::rules::tax_year(day).0).as_ref() != Some(&spec.tax_year) {
        return Err(CommandError::forbidden("tax_year_invalid"));
    }
    let amounts = [
        spec.previous_taxable,
        spec.previous_tax,
        spec.other_income,
        spec.deductions,
    ];
    if !amounts.into_iter().all(plain) {
        return Err(CommandError::forbidden("amount_invalid"));
    }
    if spec.regime == Regime::New && spec.deductions > Decimal::ZERO {
        return Err(CommandError::forbidden("deductions_need_the_old_regime"));
    }
    let payload = json!({"employee_id": spec.employee_id.to_string(), "tax_year": spec.tax_year,
        "expected_revision": spec.expected_revision, "regime": spec.regime.as_str(),
        "amounts": amounts.iter().map(format_money).collect::<Vec<_>>()});
    let env = envelope(ctx, OP_DECLARE, idempotency_key, payload, None);
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let entity_id = inv.envelope.entity_id;
            lock(tx, "setup", entity_id).await?;
            check_employee(tx, entity_id, spec.employee_id).await?;
            let next = expect(
                tx,
                "SELECT MAX(revision) AS revision FROM payroll_tax_declarations \
                  WHERE employee_id = $1::uuid AND tax_year = $2",
                vec![id(&spec.employee_id), spec.tax_year.clone().into()],
                spec.expected_revision,
            )
            .await?;
            let [previous_taxable, previous_tax, other_income, deductions] =
                amounts.map(|a| a.to_string());
            tx.execute(stmt(
                "INSERT INTO payroll_tax_declarations \
                 (employee_id, tax_year, revision, regime, previous_taxable, previous_tax, \
                  other_income, deductions, created_command_id, created_by_id) \
                 VALUES ($1::uuid, $2, $3, $4, $5::numeric, $6::numeric, $7::numeric, \
                         $8::numeric, $9::uuid, $10::uuid)",
                vec![
                    id(&spec.employee_id),
                    spec.tax_year.into(),
                    next.into(),
                    spec.regime.as_str().into(),
                    previous_taxable.into(),
                    previous_tax.into(),
                    other_income.into(),
                    deductions.into(),
                    id(&inv.command_id),
                    id(&inv.context.principal().id()),
                ],
            ))
            .await?;
            Ok(saved(
                "payroll_declarations",
                inv.command_id,
                next,
                Value::Null,
            ))
        })
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixed(code: &str) -> Entry {
        Entry {
            code: code.into(),
            percent_of: None,
            rate: None,
        }
    }

    fn part(code: &str, of: &str, rate: i64) -> Entry {
        Entry {
            code: code.into(),
            percent_of: Some(of.into()),
            rate: Some(Exact(Decimal::new(rate, 2))),
        }
    }

    #[test]
    fn a_structure_names_each_component_once_and_has_no_circle() {
        let known: BTreeMap<String, bool> = [
            ("BASIC", true),
            ("HRA", true),
            ("LTA", true),
            ("LOAN", false),
            ("A1", true),
            ("A2", true),
            ("A3", true),
            ("A4", true),
            ("A5", true),
        ]
        .into_iter()
        .map(|(c, e)| (c.to_string(), e))
        .collect();
        let of = |entries: &[Entry]| check(entries, &known);
        assert_eq!(
            of(&[
                fixed("BASIC"),
                part("HRA", "BASIC", 40),
                part("LTA", "HRA", 10),
                fixed("LOAN")
            ]),
            Ok(())
        );
        for (entries, why) in [
            (vec![], "structure_size"),
            (vec![fixed("BONUS")], "component_unknown:BONUS"),
            (
                vec![fixed("BASIC"), fixed("BASIC")],
                "component_twice:BASIC",
            ),
            (vec![part("HRA", "BASIC", 40)], "percent_of_invalid:HRA"),
            (
                vec![fixed("LOAN"), part("HRA", "LOAN", 40)],
                "percent_of_invalid:HRA",
            ),
            (
                vec![part("HRA", "LTA", 40), part("LTA", "HRA", 40)],
                "percent_of_circle:HRA",
            ),
            (vec![part("HRA", "HRA", 40)], "percent_of_circle:HRA"),
            (
                vec![
                    part("A5", "A4", 10),
                    part("A4", "A3", 10),
                    part("A3", "A2", 10),
                    part("A2", "A1", 10),
                    part("A1", "BASIC", 10),
                    fixed("BASIC"),
                ],
                "percent_of_too_deep:A5",
            ),
        ] {
            assert_eq!(of(&entries), Err(why.to_string()));
        }
    }

    #[test]
    fn shares_follow_what_they_are_a_share_of() {
        let entries = [
            fixed("BASIC"),
            part("HRA", "BASIC", 40),
            part("LTA", "HRA", 10),
        ];
        let amounts = [("BASIC".to_string(), Decimal::new(3_333_333, 2))].into();
        let month = monthly(&entries, &amounts);
        assert_eq!(month["HRA"], Decimal::new(1_333_333, 2));
        assert_eq!(month["LTA"], Decimal::new(133_333, 2));
    }

    #[test]
    fn a_code_is_a_plain_word() {
        assert_eq!(code(" basic_1 ").as_deref(), Some("BASIC_1"));
        for wrong in ["", "1A", "A-B", "É"] {
            assert_eq!(code(wrong), None, "{wrong}");
        }
    }
}
