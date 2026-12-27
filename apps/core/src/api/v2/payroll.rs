//! Payroll on the wire (spec `.kiro/specs/payroll-india/`). Its reads are here
//! and not in `suite/reads.rs`: those are offered to the assistant, and no
//! payroll figure is. Every answer forbids caching.

use std::collections::BTreeMap;

use axum::body::Bytes;
use axum::extract::{Query, State};
use axum::http::{header, HeaderMap, HeaderValue};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{Map, Value};

use crate::api::v2::wire::{self, ApiErr};
use crate::finance::payment_runs::files::Format;
use crate::finance::payroll::compute::Inputs;
use crate::finance::payroll::rules::{Exact, Regime};
use crate::finance::payroll::{
    employees, liabilities, pack, pay, prepare, reads, register, registers, runs, setup, structure,
    Pay,
};
use crate::AppState;

pub use crate::finance::payroll::OPS;

pub static READS: &[(&str, &str, &str)] = &[
    (
        "payroll",
        "settings",
        "/api/v2/finance/reads/payroll/settings",
    ),
    (
        "payroll",
        "employees",
        "/api/v2/finance/reads/payroll/employees",
    ),
    (
        "payroll",
        "registers",
        "/api/v2/finance/reads/payroll/registers",
    ),
    (
        "payroll",
        "register",
        "/api/v2/finance/reads/payroll/register",
    ),
    ("payroll", "runs", "/api/v2/finance/reads/payroll/runs"),
    ("payroll", "run", "/api/v2/finance/reads/payroll/run"),
    (
        "payroll",
        "outstanding",
        "/api/v2/finance/reads/payroll/outstanding",
    ),
    (
        "payroll",
        "pay_runs",
        "/api/v2/finance/reads/payroll/pay_runs",
    ),
    (
        "payroll",
        "pay_run",
        "/api/v2/finance/reads/payroll/pay_run",
    ),
    (
        "payroll",
        "salary_payments",
        "/api/v2/finance/reads/payroll/salary_payments",
    ),
    ("payroll", "rules", "/api/v2/finance/reads/payroll/rules"),
    (
        "payroll",
        "structures",
        "/api/v2/finance/reads/payroll/structures",
    ),
    (
        "payroll",
        "employee",
        "/api/v2/finance/reads/payroll/employee",
    ),
    (
        "payroll",
        "liabilities",
        "/api/v2/finance/reads/payroll/liabilities",
    ),
    (
        "payroll",
        "payslip",
        "/api/v2/finance/reads/payroll/payslip",
    ),
];

/// A register's file and the request around it.
const MAX_REGISTER_BODY: usize = registers::MAX_FILE_BYTES + 400_000;

/// What people are paid is kept by no browser or proxy.
fn private(mut response: Response) -> Response {
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

// ---------------------------------------------------------------------------
// commands
// ---------------------------------------------------------------------------

fn choice(v: &Value) -> Result<setup::Choice, ApiErr> {
    Ok(match wire::opt_uuid_field(v, "account_id")? {
        Some(account_id) => setup::Choice::Existing(account_id),
        None => setup::Choice::New {
            number: wire::string_field(v, "account_number")?,
            name: wire::string_field(v, "account_name")?,
        },
    })
}

/// `accounts` is a list of `{role, account_id}` or
/// `{role, account_number, account_name}`.
async fn save_settings(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    wire::command(state, headers, body, setup::OP_SAVE, |c| {
        Box::pin(async move {
            let mut accounts = BTreeMap::new();
            for (role, choice) in c.list("accounts", |v| {
                let role = setup::Role::parse(&wire::string_field(v, "role")?)
                    .ok_or_else(|| ApiErr::invalid_field("role", "unknown_value"))?;
                Ok((role, choice(v)?))
            })? {
                if accounts.insert(role, choice).is_some() {
                    return Err(ApiErr::invalid_field("accounts", "role_named_twice"));
                }
            }
            let mut pt_registrations = BTreeMap::new();
            if let Some(Value::Object(by_state)) = c.opt_value("pt_registrations")? {
                for (state, number) in by_state {
                    let number = number.as_str().ok_or_else(|| {
                        ApiErr::invalid_field("pt_registrations", "expected_text")
                    })?;
                    pt_registrations.insert(state, number.to_string());
                }
            }
            let spec = setup::SaveSpec {
                expected_revision: c.i32("expected_revision")?,
                accounts,
                pay_day: c.opt_i32("pay_day")?,
                pf_establishment_code: c.opt_string("pf_establishment_code")?,
                esi_employer_code: c.opt_string("esi_employer_code")?,
                pt_registrations,
                bank_account_id: c.opt_uuid("bank_account_id")?,
            };
            Ok(setup::save(c.registry, c.ctx, c.key(), spec).await?)
        })
    })
    .await
}

fn profile(v: &Value) -> Result<employees::Profile, ApiErr> {
    let text = |key: &str| -> Result<Option<String>, ApiErr> {
        Ok(wire::opt_string_field(v, key)?
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty()))
    };
    Ok(employees::Profile {
        joined_on: wire::opt_naive_date_field(v, "joined_on")?,
        exit_on: wire::opt_naive_date_field(v, "exit_on")?,
        work_state: text("work_state")?,
        pt_category: text("pt_category")?,
        pf_member: wire::opt_bool_field(v, "pf_member")?.unwrap_or(false),
        uan: text("uan")?,
        pf_on_actual: wire::opt_bool_field(v, "pf_on_actual")?.unwrap_or(false),
        esi_number: text("esi_number")?,
        beneficiary_id: wire::opt_uuid_field(v, "beneficiary_id")?,
    })
}

/// `employees`, at most `wire::MAX_BATCH_ITEMS`, each `{code, name}` or
/// `{code, party_id}` with any of the profile's fields.
async fn enroll(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    wire::command(state, headers, body, employees::OP_ENROLL, |c| {
        Box::pin(async move {
            let people = c.list("employees", |v| {
                Ok(employees::Enrol {
                    code: wire::string_field(v, "code")?,
                    party_id: wire::opt_uuid_field(v, "party_id")?,
                    name: wire::opt_string_field(v, "name")?,
                    profile: profile(v)?,
                })
            })?;
            Ok(employees::enroll(c.registry, c.ctx, c.key(), people).await?)
        })
    })
    .await
}

async fn revise_employee(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, employees::OP_REVISE, |c| {
        Box::pin(async move {
            let (employee, revision) = (c.uuid("employee_id")?, c.i32("expected_revision")?);
            let from = c.naive_date("effective_from")?;
            let profile = profile(c.payload)?;
            Ok(employees::revise(
                c.registry,
                c.ctx,
                c.key(),
                employee,
                revision,
                from,
                profile,
            )
            .await?)
        })
    })
    .await
}

/// `payroll.register.read` carries a whole file, so it takes a larger body than
/// other commands; the command itself is bound to the file's digest.
async fn read_register(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    match read_register_inner(state, headers, body).await {
        Ok(response) => response,
        Err(e) => e.into_response(),
    }
}

async fn read_register_inner(
    state: AppState,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Response, ApiErr> {
    let (registry, ctx) = wire::resolve(&state, &headers).await?;
    let request: Value =
        wire::json_body(&body, MAX_REGISTER_BODY).map_err(|fault| match fault {
            wire::BodyFault::TooLarge => ApiErr::invalid_field("content", "file_too_large"),
            wire::BodyFault::Unreadable(_) => ApiErr::invalid("malformed_json"),
        })?;
    let key = wire::string_field(&request, "idempotency_key")?;
    if key.is_empty() || key.len() > wire::MAX_IDEMPOTENCY_KEY_LEN {
        return Err(ApiErr::invalid_field(
            "idempotency_key",
            "length_out_of_range",
        ));
    }
    let payload = wire::value_field(&request, "payload")?;
    // Not `string_field`, whose limit is for a name or a note.
    let content = payload
        .get("content")
        .and_then(Value::as_str)
        .ok_or_else(|| ApiErr::invalid_field("content", "expected_string"))?;
    let done = registers::read(
        &registry,
        &ctx,
        &key,
        &wire::string_field(&payload, "month")?,
        &wire::string_field(&payload, "file_name")?,
        content,
    )
    .await?;
    Ok(Json(wire::execution_json(registers::OP_READ, done)).into_response())
}

fn columns(v: &Value) -> Result<register::Columns, ApiErr> {
    let wrong = |why: &str| ApiErr::invalid_field("columns", why);
    let mut out = register::Columns::new();
    for (name, from) in v.as_object().ok_or_else(|| wrong("expected_object"))? {
        let field = register::Field::parse(name).ok_or_else(|| wrong("unknown_field"))?;
        let from = from
            .as_array()
            .and_then(|list| {
                list.iter()
                    .map(|c| c.as_u64().and_then(|c| usize::try_from(c).ok()))
                    .collect::<Option<Vec<usize>>>()
            })
            .ok_or_else(|| wrong("expected_column_numbers"))?;
        out.insert(field, from);
    }
    Ok(out)
}

/// `columns` maps each field to the columns it is the sum of, counted from 0.
async fn map_register(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    wire::command(state, headers, body, registers::OP_MAP, |c| {
        Box::pin(async move {
            let (id, version) = (c.uuid("register_id")?, c.i64("expected_version")?);
            let heading_row = usize::try_from(c.i64("heading_row")?)
                .map_err(|_| ApiErr::invalid_field("heading_row", "out_of_range"))?;
            let columns = columns(&c.value("columns")?)?;
            Ok(registers::map(
                c.registry,
                c.ctx,
                c.key(),
                id,
                version,
                heading_row,
                columns,
            )
            .await?)
        })
    })
    .await
}

async fn discard_register(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, registers::OP_DISCARD, |c| {
        Box::pin(async move {
            let (id, version) = (c.uuid("register_id")?, c.i64("expected_version")?);
            Ok(registers::discard(c.registry, c.ctx, c.key(), id, version).await?)
        })
    })
    .await
}

async fn accept_register(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, registers::OP_ACCEPT, |c| {
        Box::pin(async move {
            let (id, version) = (c.uuid("register_id")?, c.i64("expected_version")?);
            Ok(registers::accept(c.registry, c.ctx, c.key(), id, version).await?)
        })
    })
    .await
}

async fn submit(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    wire::command(state, headers, body, runs::OP_SUBMIT, |c| {
        Box::pin(async move {
            let (id, version) = (c.uuid("run_id")?, c.i64("expected_version")?);
            Ok(runs::submit(c.registry, c.ctx, c.key(), id, version).await?)
        })
    })
    .await
}

async fn withdraw(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    wire::command(state, headers, body, runs::OP_WITHDRAW, |c| {
        Box::pin(async move {
            let (id, version) = (c.uuid("run_id")?, c.i64("expected_version")?);
            Ok(runs::withdraw(c.registry, c.ctx, c.key(), id, version).await?)
        })
    })
    .await
}

async fn decide(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    wire::command(state, headers, body, runs::OP_DECIDE, |c| {
        Box::pin(async move {
            let (id, version) = (c.uuid("run_id")?, c.i64("expected_version")?);
            let approve = c.bool("approve")?;
            let note = c.opt_string("note")?.unwrap_or_default();
            Ok(runs::decide(c.registry, c.ctx, c.key(), id, version, approve, &note).await?)
        })
    })
    .await
}

async fn post_run(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    wire::command(state, headers, body, runs::OP_POST, |c| {
        Box::pin(async move {
            let (id, version) = (c.uuid("run_id")?, c.i64("expected_version")?);
            Ok(runs::post(c.registry, c.ctx, c.key(), id, version).await?)
        })
    })
    .await
}

async fn reverse_run(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    wire::command(state, headers, body, runs::OP_REVERSE, |c| {
        Box::pin(async move {
            let (id, version) = (c.uuid("run_id")?, c.i64("expected_version")?);
            let on = c.opt_naive_date("accounting_date")?;
            let reason = c.string("reason")?;
            Ok(runs::reverse(c.registry, c.ctx, c.key(), id, version, on, &reason).await?)
        })
    })
    .await
}

async fn discard_run(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    wire::command(state, headers, body, runs::OP_DISCARD, |c| {
        Box::pin(async move {
            let (id, version) = (c.uuid("run_id")?, c.i64("expected_version")?);
            Ok(runs::discard(c.registry, c.ctx, c.key(), id, version).await?)
        })
    })
    .await
}

/// Leaving out `employee_ids` pays everybody who can be paid.
async fn create_pay_run(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, pay::OP_CREATE_RUN, |c| {
        Box::pin(async move {
            let format = Format::parse(&c.string("format")?)
                .ok_or_else(|| ApiErr::invalid_field("format", "unknown_value"))?;
            let spec = pay::PayRunSpec {
                bank_account_id: c.uuid("bank_account_id")?,
                pay_date: c.naive_date("pay_date")?,
                format,
                employee_ids: c.opt_list("employee_ids", wire::uuid_v)?,
            };
            Ok(pay::create_run(c.registry, c.ctx, c.key(), spec).await?)
        })
    })
    .await
}

/// Either `payment_run_id`, or `bank_account_id` with the `lines` that were paid
/// (left out: everything owed).
async fn record_payment(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, pay::OP_RECORD, |c| {
        Box::pin(async move {
            let paid = match c.opt_uuid("payment_run_id")? {
                Some(run_id) => pay::Paid::Run(run_id),
                None => pay::Paid::ByHand {
                    bank_account_id: c.uuid("bank_account_id")?,
                    lines: c.opt_list("lines", |v| {
                        Ok((
                            wire::uuid_field(v, "employee_id")?,
                            wire::money_field(v, "amount")?,
                        ))
                    })?,
                },
            };
            let spec = pay::RecordSpec {
                paid,
                paid_on: c.naive_date("paid_on")?,
                reference: c.opt_string("reference")?.unwrap_or_default(),
                separately: c.opt_bool("separately")?.unwrap_or(false),
            };
            Ok(pay::record(c.registry, c.ctx, c.key(), spec).await?)
        })
    })
    .await
}

async fn reverse_payment(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, pay::OP_REVERSE, |c| {
        Box::pin(async move {
            let payment = c.uuid("payment_id")?;
            let (on, reason) = (c.naive_date("reversed_on")?, c.string("reason")?);
            Ok(pay::reverse(c.registry, c.ctx, c.key(), payment, on, &reason).await?)
        })
    })
    .await
}

/// The person has checked the figures of this version (`payroll/rules`).
async fn review_rules(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    wire::command(state, headers, body, pack::OP_REVIEW, |c| {
        Box::pin(async move {
            let version = c.string("version")?;
            Ok(pack::review(c.registry, c.ctx, c.key(), &version).await?)
        })
    })
    .await
}

async fn save_component(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, structure::OP_COMPONENT, |c| {
        Box::pin(async move {
            let flag =
                |key: &str| -> Result<bool, ApiErr> { Ok(c.opt_bool(key)?.unwrap_or(false)) };
            let earning = match c.string("kind")?.as_str() {
                "EARNING" => true,
                "DEDUCTION" => false,
                _ => return Err(ApiErr::invalid_field("kind", "unknown_value")),
            };
            let component = structure::Component {
                code: c.string("code")?,
                name: c.string("name")?,
                earning,
                pf_wage: flag("pf_wage")?,
                esi_wage: flag("esi_wage")?,
                pt_wage: flag("pt_wage")?,
                taxable: flag("taxable")?,
                prorate: flag("prorate")?,
            };
            let (revision, retired) = (c.i32("expected_revision")?, flag("retired")?);
            Ok(
                structure::save_component(c.registry, c.ctx, c.key(), revision, component, retired)
                    .await?,
            )
        })
    })
    .await
}

/// `components` in order, each `{code}` for a fixed amount or
/// `{code, percent_of, rate}`.
async fn save_structure(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, structure::OP_STRUCTURE, |c| {
        Box::pin(async move {
            let entries = c.list("components", |v| {
                Ok(structure::Entry {
                    code: wire::string_field(v, "code")?,
                    percent_of: wire::opt_string_field(v, "percent_of")?,
                    rate: wire::opt_decimal_field(v, "rate")?.map(Exact),
                })
            })?;
            let (structure, revision) = (c.opt_uuid("structure_id")?, c.i32("expected_revision")?);
            let name = c.string("name")?;
            Ok(structure::save_structure(
                c.registry,
                c.ctx,
                c.key(),
                structure,
                revision,
                &name,
                entries,
            )
            .await?)
        })
    })
    .await
}

/// An object of component code to exact amount.
fn amounts(v: &Value, field: &str) -> Result<BTreeMap<String, rust_decimal::Decimal>, ApiErr> {
    let Some(found) = v.get(field).filter(|f| !f.is_null()) else {
        return Ok(BTreeMap::new());
    };
    let mut out = BTreeMap::new();
    for code in found
        .as_object()
        .ok_or_else(|| ApiErr::invalid_field(field, "expected_object"))?
        .keys()
    {
        let amount = wire::money_field(found, code)?;
        if out.insert(code.to_uppercase(), amount).is_some() {
            return Err(ApiErr::invalid_field(field, "component_named_twice"));
        }
    }
    Ok(out)
}

async fn assign(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    wire::command(state, headers, body, structure::OP_ASSIGN, |c| {
        Box::pin(async move {
            let spec = structure::AssignSpec {
                employee_id: c.uuid("employee_id")?,
                expected_revision: c.i32("expected_revision")?,
                effective_from: c.naive_date("effective_from")?,
                structure_id: c.uuid("structure_id")?,
                amounts: amounts(c.payload, "amounts")?,
            };
            Ok(structure::assign(c.registry, c.ctx, c.key(), spec).await?)
        })
    })
    .await
}

async fn declare(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    wire::command(state, headers, body, structure::OP_DECLARE, |c| {
        Box::pin(async move {
            let money = |key: &str| -> Result<rust_decimal::Decimal, ApiErr> {
                Ok(c.opt_money(key)?.unwrap_or_default())
            };
            let spec = structure::DeclareSpec {
                employee_id: c.uuid("employee_id")?,
                tax_year: c.string("tax_year")?,
                expected_revision: c.i32("expected_revision")?,
                regime: Regime::parse(&c.string("regime")?)
                    .ok_or_else(|| ApiErr::invalid_field("regime", "unknown_value"))?,
                previous_taxable: money("previous_taxable")?,
                previous_tax: money("previous_tax")?,
                other_income: money("other_income")?,
                deductions: money("deductions")?,
            };
            Ok(structure::declare(c.registry, c.ctx, c.key(), spec).await?)
        })
    })
    .await
}

/// `inputs`, at most `wire::MAX_BATCH_ITEMS`, each `{employee_id, lop_days,
/// one_offs}`.
fn inputs(c: &wire::Cmd<'_>) -> Result<BTreeMap<uuid::Uuid, Inputs>, ApiErr> {
    let mut out = BTreeMap::new();
    for (employee, given) in c.list("inputs", |v| {
        Ok((
            wire::uuid_field(v, "employee_id")?,
            Inputs {
                lop_days: wire::opt_decimal_field(v, "lop_days")?.unwrap_or_default(),
                one_offs: amounts(v, "one_offs")?,
            },
        ))
    })? {
        if out.insert(employee, given).is_some() {
            return Err(ApiErr::invalid_field("inputs", "employee_named_twice"));
        }
    }
    Ok(out)
}

async fn prepare_run(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    wire::command(state, headers, body, prepare::OP_PREPARE, |c| {
        Box::pin(async move {
            let (month, inputs) = (c.string("month")?, inputs(c)?);
            Ok(prepare::prepare(c.registry, c.ctx, c.key(), &month, inputs).await?)
        })
    })
    .await
}

async fn recompute(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    wire::command(state, headers, body, prepare::OP_RECOMPUTE, |c| {
        Box::pin(async move {
            let (id, version) = (c.uuid("run_id")?, c.i64("expected_version")?);
            let inputs = inputs(c)?;
            Ok(prepare::recompute(c.registry, c.ctx, c.key(), id, version, inputs).await?)
        })
    })
    .await
}

/// `lines`, each `{employee_id}` with the amounts to change by, up or down.
async fn adjust(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    wire::command(state, headers, body, prepare::OP_ADJUST, |c| {
        Box::pin(async move {
            let month = c.string("month")?;
            let lines = c.list("lines", |v| {
                let money = |key: &str| -> Result<rust_decimal::Decimal, ApiErr> {
                    Ok(wire::opt_money_field(v, key)?.unwrap_or_default())
                };
                Ok((
                    wire::uuid_field(v, "employee_id")?,
                    Pay {
                        gross: money("gross")?,
                        pf_employee: money("pf_employee")?,
                        esi_employee: money("esi_employee")?,
                        professional_tax: money("professional_tax")?,
                        income_tax: money("income_tax")?,
                        other_deductions: money("other_deductions")?,
                        net: rust_decimal::Decimal::ZERO,
                        pf_employer: money("pf_employer")?,
                        esi_employer: money("esi_employer")?,
                    },
                ))
            })?;
            Ok(prepare::adjust(c.registry, c.ctx, c.key(), &month, lines).await?)
        })
    })
    .await
}

async fn record_liability(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, liabilities::OP_RECORD, |c| {
        Box::pin(async move {
            let spec = liabilities::RecordSpec {
                authority: liabilities::Authority::parse(&c.string("authority")?)
                    .ok_or_else(|| ApiErr::invalid_field("authority", "unknown_value"))?,
                month: c.string("month")?,
                amount: c.money("amount")?,
                paid_on: c.naive_date("paid_on")?,
                bank_account_id: c.uuid("bank_account_id")?,
                challan_reference: c.opt_string("challan_reference")?.unwrap_or_default(),
            };
            Ok(liabilities::record(c.registry, c.ctx, c.key(), spec).await?)
        })
    })
    .await
}

async fn reverse_liability(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, liabilities::OP_REVERSE, |c| {
        Box::pin(async move {
            let payment = c.uuid("payment_id")?;
            let (on, reason) = (c.naive_date("reversed_on")?, c.string("reason")?);
            Ok(liabilities::reverse(c.registry, c.ctx, c.key(), payment, on, &reason).await?)
        })
    })
    .await
}

// ---------------------------------------------------------------------------
// reads
// ---------------------------------------------------------------------------

type Asked = Query<Map<String, Value>>;

/// A read that takes nothing but who asks.
macro_rules! plain_read {
    ($name:ident) => {
        async fn $name(
            State(state): State<AppState>,
            headers: HeaderMap,
            Query(query): Asked,
        ) -> Response {
            private(
                wire::read_tx(state, headers, query, |r, tx| {
                    Box::pin(async move { Ok(reads::$name(tx, r.ctx).await?) })
                })
                .await,
            )
        }
    };
}

/// A read of one record, named by its id.
macro_rules! one_read {
    ($name:ident, $id:literal) => {
        async fn $name(
            State(state): State<AppState>,
            headers: HeaderMap,
            Query(query): Asked,
        ) -> Response {
            private(
                wire::read_tx(state, headers, query, |r, tx| {
                    Box::pin(async move {
                        let id = r.q_uuid_req($id)?;
                        Ok(reads::$name(tx, r.ctx, id).await?)
                    })
                })
                .await,
            )
        }
    };
}

plain_read!(settings);
plain_read!(employees);
plain_read!(registers);
plain_read!(runs);
plain_read!(outstanding);
plain_read!(pay_runs);
plain_read!(salary_payments);
one_read!(register, "register_id");
one_read!(run, "run_id");
one_read!(pay_run, "run_id");
plain_read!(rules);
plain_read!(structures);
plain_read!(liabilities);
one_read!(employee, "employee_id");

async fn payslip(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Asked,
) -> Response {
    private(
        wire::read_tx(state, headers, query, |r, tx| {
            Box::pin(async move {
                let (run, employee) = (r.q_uuid_req("run_id")?, r.q_uuid_req("employee_id")?);
                Ok(reads::payslip(tx, r.ctx, run, employee).await?)
            })
        })
        .await,
    )
}

pub fn router() -> Router<AppState> {
    let command = |op: &str| format!("/api/v2/finance/commands/{op}");
    let read = |name: &str| format!("/api/v2/finance/reads/payroll/{name}");
    Router::new()
        .route(&command(setup::OP_SAVE), post(save_settings))
        .route(&command(employees::OP_ENROLL), post(enroll))
        .route(&command(employees::OP_REVISE), post(revise_employee))
        .route(&command(registers::OP_READ), post(read_register))
        .route(&command(registers::OP_MAP), post(map_register))
        .route(&command(registers::OP_DISCARD), post(discard_register))
        .route(&command(registers::OP_ACCEPT), post(accept_register))
        .route(&command(runs::OP_SUBMIT), post(submit))
        .route(&command(runs::OP_WITHDRAW), post(withdraw))
        .route(&command(runs::OP_DECIDE), post(decide))
        .route(&command(runs::OP_POST), post(post_run))
        .route(&command(runs::OP_REVERSE), post(reverse_run))
        .route(&command(runs::OP_DISCARD), post(discard_run))
        .route(&command(pay::OP_CREATE_RUN), post(create_pay_run))
        .route(&command(pay::OP_RECORD), post(record_payment))
        .route(&command(pay::OP_REVERSE), post(reverse_payment))
        .route(&command(pack::OP_REVIEW), post(review_rules))
        .route(&command(structure::OP_COMPONENT), post(save_component))
        .route(&command(structure::OP_STRUCTURE), post(save_structure))
        .route(&command(structure::OP_ASSIGN), post(assign))
        .route(&command(structure::OP_DECLARE), post(declare))
        .route(&command(prepare::OP_PREPARE), post(prepare_run))
        .route(&command(prepare::OP_RECOMPUTE), post(recompute))
        .route(&command(prepare::OP_ADJUST), post(adjust))
        .route(&command(liabilities::OP_RECORD), post(record_liability))
        .route(&command(liabilities::OP_REVERSE), post(reverse_liability))
        .route(&read("settings"), get(settings))
        .route(&read("rules"), get(rules))
        .route(&read("structures"), get(structures))
        .route(&read("employee"), get(employee))
        .route(&read("liabilities"), get(liabilities))
        .route(&read("payslip"), get(payslip))
        .route(&read("employees"), get(employees))
        .route(&read("registers"), get(registers))
        .route(&read("register"), get(register))
        .route(&read("runs"), get(runs))
        .route(&read("run"), get(run))
        .route(&read("outstanding"), get(outstanding))
        .route(&read("pay_runs"), get(pay_runs))
        .route(&read("pay_run"), get(pay_run))
        .route(&read("salary_payments"), get(salary_payments))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Requirement 14.2: nothing of payroll is in what the assistant may read.
    /// Its reads come from `suite/reads.rs` and the generated domain modules; a
    /// payroll table named there would be one.
    #[test]
    fn no_payroll_read_is_offered() {
        for (domain, name, _) in READS {
            for spelled in [format!("{domain}/{name}"), format!("{domain}.{name}")] {
                assert!(crate::copilot::read_registry::find(&spelled).is_none());
            }
        }
        for source in [
            include_str!("suite/reads.rs"),
            include_str!("../../copilot/read_registry_generated.rs"),
        ] {
            assert!(!source.contains("payroll_"));
        }
    }

    /// Requirement 14.6: a read of payment runs that anybody else has asks for
    /// runs of bills.
    #[test]
    fn reads_of_payment_runs_leave_salaries_out() {
        use crate::finance::payment_runs::{confirm, store};
        for sql in [store::RUNS, store::WAITING, confirm::WAITING_LINES] {
            assert!(sql.contains("purpose = 'BILLS'"), "{sql}");
        }
    }

    /// Requirement 14.5: a webhook is caused by an operation its event lists.
    #[test]
    fn no_event_names_payroll() {
        for event in crate::enterprise::webhooks::EVENTS {
            assert!(event
                .operations
                .iter()
                .all(|op| !op.starts_with("payroll.")));
        }
    }

    #[test]
    fn every_command_and_read_has_a_route() {
        let source = include_str!("payroll.rs");
        let routes = &source[source.find("pub fn router()").unwrap()..];
        let routes = &routes[..routes.find("#[cfg(test)]").unwrap()];
        assert_eq!(routes.matches("post(").count(), OPS.len());
        for (_, name, path) in READS {
            assert_eq!(*path, format!("/api/v2/finance/reads/payroll/{name}"));
            assert!(routes.contains(&format!("read(\"{name}\"), get({name})")));
        }
    }

    #[test]
    fn columns_are_lists_of_numbers_under_known_names() {
        let ok = columns(&serde_json::json!({"net": [4], "gross": [1, 2]})).unwrap();
        assert_eq!(ok[&register::Field::Gross], vec![1, 2]);
        for wrong in [
            serde_json::json!({"salary": [1]}),
            serde_json::json!({"net": 1}),
            serde_json::json!({"net": [-1]}),
            serde_json::json!([]),
        ] {
            assert!(columns(&wrong).is_err());
        }
    }
}
