//! Registers as they are brought in: read, confirmed, checked and accepted
//! (requirement 12). The file's cells are kept with the register and nowhere
//! else; the commands record its digest, never what it says.

use sea_orm::{ConnectionTrait, DatabaseTransaction};
use serde_json::{json, Value};
use uuid::Uuid;

use super::register::{self, Check, Columns, Layout, Read, Situation};
use super::runs::{self, Line, NewRun};
use super::{access, done, employees, month, month_words, parsed, today};
use crate::db::DbRegistry;
use crate::finance::authorization::{capability as cap, ResolvedExecutionContext};
use crate::finance::client_import::table::{grid, Grid};
use crate::finance::commands::digest::sha256_hex;
use crate::finance::commands::error::CommandError;
use crate::finance::commands::uow::{self, Execution};
use crate::finance::documents_out::{envelope, id, row, stmt, text};
use crate::finance::reporting::cash_flow::{functional_currency, primary_book};

pub const OP_READ: &str = "payroll.register.read";
pub const OP_MAP: &str = "payroll.register.map";
pub const OP_DISCARD: &str = "payroll.register.discard";
pub const OP_ACCEPT: &str = "payroll.register.accept";

pub(super) const KIND: &str = "payroll_registers";
const EFFECT: &str = "PAYROLL_REGISTER";
/// The largest file.
pub const MAX_FILE_BYTES: usize = 1_500_000;
/// Rows shown under the heading, to check the columns against.
const SAMPLE: usize = 5;

/// `payroll.register.read` — take in a file prepared elsewhere.
pub async fn read(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    period: &str,
    file_name: &str,
    content: &str,
) -> Result<Execution, CommandError> {
    access::require(ctx, cap::PAYROLL_PREPARE)?;
    let first = month(period).ok_or_else(|| CommandError::forbidden("month_invalid"))?;
    let file_name = file_name.trim().to_string();
    if file_name.is_empty() || file_name.chars().count() > 255 {
        return Err(CommandError::forbidden("file_name_required"));
    }
    if content.len() > MAX_FILE_BYTES {
        return Err(CommandError::forbidden("file_too_large"));
    }
    // The words `grid` refuses with can quote nothing but a row number.
    let cells = grid(content.as_bytes()).map_err(|words| {
        CommandError::new(
            "FORBIDDEN",
            format!("file_unreadable:{words}"),
            "save the register as CSV and try again",
        )
    })?;
    let layout = register::look(&cells);
    let sha256 = sha256_hex(content);
    let payload = json!({"month": period, "file_name": file_name, "file_sha256": sha256});
    let env = envelope(ctx, OP_READ, idempotency_key, payload, None);
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let register_id = inv.command_id;
            tx.execute(stmt(
                "INSERT INTO payroll_registers \
                 (register_id, entity_id, period_month, file_name, file_sha256, grid, layout, \
                  created_command_id, created_by_id) \
                 VALUES ($1::uuid, $2::uuid, $3::date, $4, $5, $6::text::jsonb, $7::text::jsonb, \
                         $8::uuid, $9::uuid)",
                vec![
                    id(&register_id),
                    id(&inv.envelope.entity_id),
                    first.to_string().into(),
                    file_name.into(),
                    sha256.into(),
                    json!(cells).to_string().into(),
                    json!(layout).to_string().into(),
                    id(&inv.command_id),
                    id(&inv.context.principal().id()),
                ],
            ))
            .await?;
            Ok(done(
                KIND,
                EFFECT,
                register_id,
                json!({"register_id": register_id.to_string(), "state": "READ", "row_version": 1}),
            ))
        })
    })
    .await
}

/// A register with what the file said. `$1` entity, `$2` register.
pub const REGISTER: &str = "SELECT g.register_id::text AS register_id, \
        g.period_month::text AS period_month, g.file_name, g.file_sha256, g.state, g.grid, \
        g.layout, g.heading_row, g.columns, g.run_id::text AS run_id, g.created_at, \
        g.mapped_at, g.row_version \
   FROM payroll_registers g WHERE g.entity_id = $1::uuid AND g.register_id = $2::uuid";

async fn load(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    register_id: Uuid,
) -> Result<Value, CommandError> {
    row(tx, REGISTER, vec![id(&entity_id), id(&register_id)])
        .await?
        .ok_or_else(|| CommandError::not_found(KIND, register_id))
}

/// The register, locked, as the person saw it and in one of these states.
async fn seen(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    register_id: Uuid,
    expected_version: i64,
    states: &[&str],
) -> Result<Value, CommandError> {
    tx.execute(stmt(
        "SELECT 1 FROM payroll_registers WHERE register_id = $1::uuid FOR UPDATE",
        vec![id(&register_id)],
    ))
    .await?;
    let found = load(tx, entity_id, register_id).await?;
    if found["row_version"].as_i64() != Some(expected_version) {
        return Err(CommandError::version_conflict(KIND, register_id));
    }
    let state = text(&found, "state").unwrap_or_default();
    if !states.contains(&state) {
        return Err(CommandError::forbidden(format!("register_state:{state}")));
    }
    Ok(found)
}

fn decoded<T: serde::de::DeserializeOwned>(found: &Value, key: &str) -> Result<T, CommandError> {
    serde_json::from_value(found[key].clone())
        .map_err(|_| CommandError::dependency(format!("{key}_decode")))
}

fn answer(register_id: Uuid, state: &str, version: i64, run_id: Option<Uuid>) -> Value {
    json!({"register_id": register_id.to_string(), "state": state, "row_version": version,
           "run_id": run_id.map(|r| r.to_string())})
}

/// `payroll.register.map` — a person says which column is which.
pub async fn map(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    register_id: Uuid,
    expected_version: i64,
    heading_row: usize,
    columns: Columns,
) -> Result<Execution, CommandError> {
    access::require(ctx, cap::PAYROLL_PREPARE)?;
    let payload = json!({"register_id": register_id.to_string(),
        "expected_version": expected_version, "heading_row": heading_row, "columns": columns});
    let target = Some((KIND, register_id.to_string()));
    let env = envelope(ctx, OP_MAP, idempotency_key, payload, target);
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let entity_id = inv.envelope.entity_id;
            let states = ["READ", "MAPPED"];
            let found = seen(tx, entity_id, register_id, expected_version, &states).await?;
            let cells: Grid = decoded(&found, "grid")?;
            register::check_columns(&cells, heading_row, &columns)
                .map_err(CommandError::forbidden)?;
            tx.execute(stmt(
                "UPDATE payroll_registers SET state = 'MAPPED', heading_row = $2, \
                        columns = $3::text::jsonb, mapped_by_id = $4::uuid, mapped_at = NOW(), \
                        updated_at = NOW(), row_version = row_version + 1 \
                  WHERE register_id = $1::uuid",
                vec![
                    id(&register_id),
                    // Checked above against a file of at most 60,000 rows.
                    (heading_row as i32).into(),
                    json!(columns).to_string().into(),
                    id(&inv.context.principal().id()),
                ],
            ))
            .await?;
            let result = answer(register_id, "MAPPED", expected_version + 1, None);
            Ok(done(KIND, EFFECT, register_id, result))
        })
    })
    .await
}

/// `payroll.register.discard` — erase what the file said.
pub async fn discard(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    register_id: Uuid,
    expected_version: i64,
) -> Result<Execution, CommandError> {
    access::require(ctx, cap::PAYROLL_PREPARE)?;
    let payload = json!({"register_id": register_id.to_string(),
        "expected_version": expected_version});
    let target = Some((KIND, register_id.to_string()));
    let env = envelope(ctx, OP_DISCARD, idempotency_key, payload, target);
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let entity_id = inv.envelope.entity_id;
            let states = ["READ", "MAPPED"];
            seen(tx, entity_id, register_id, expected_version, &states).await?;
            tx.execute(stmt(
                "UPDATE payroll_registers SET state = 'DISCARDED', grid = NULL, layout = NULL, \
                        updated_at = NOW(), row_version = row_version + 1 \
                  WHERE register_id = $1::uuid",
                vec![id(&register_id)],
            ))
            .await?;
            let result = answer(register_id, "DISCARDED", expected_version + 1, None);
            Ok(done(KIND, EFFECT, register_id, result))
        })
    })
    .await
}

/// What a mapped register says and what is wrong with it.
struct Checked {
    read: Read,
    checks: Vec<Check>,
    known: Vec<register::Known>,
}

async fn check(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    found: &Value,
) -> Result<Checked, CommandError> {
    let cells: Grid = decoded(found, "grid")?;
    let columns: Columns = decoded(found, "columns")?;
    let heading_row: usize = decoded(found, "heading_row")?;
    let first: chrono::NaiveDate = parsed(found, "period_month")?;
    let read = register::read(&cells, heading_row, &columns);
    let known = employees::known(tx, entity_id).await?;
    let month_taken = row(
        tx,
        "SELECT 1 AS n FROM payroll_runs WHERE entity_id = $1::uuid \
            AND period_month = $2::date AND kind = 'REGULAR' \
            AND state NOT IN ('DISCARDED','REVERSED') AND run_id::text IS DISTINCT FROM $3",
        vec![
            id(&entity_id),
            first.to_string().into(),
            text(found, "run_id").map(str::to_string).into(),
        ],
    )
    .await?
    .is_some();
    let now = Situation {
        month: first,
        today: today(tx, entity_id).await?,
        month_taken,
    };
    let checks = register::checks(&read, &known, now);
    Ok(Checked {
        read,
        checks,
        known,
    })
}

/// `payroll.register.accept` — the rows become the month's run, in draft.
pub async fn accept(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    register_id: Uuid,
    expected_version: i64,
) -> Result<Execution, CommandError> {
    access::require(ctx, cap::PAYROLL_PREPARE)?;
    let payload = json!({"register_id": register_id.to_string(),
        "expected_version": expected_version});
    let target = Some((KIND, register_id.to_string()));
    let env = envelope(ctx, OP_ACCEPT, idempotency_key, payload, target);
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let entity_id = inv.envelope.entity_id;
            // No employee is added or changed between the checks and the lines.
            super::lock(tx, "employees", entity_id).await?;
            let found = seen(tx, entity_id, register_id, expected_version, &["MAPPED"]).await?;
            let checked = check(tx, entity_id, &found).await?;
            if checked.checks.iter().any(|c| c.stops) {
                return Err(CommandError::new(
                    "FORBIDDEN",
                    "register_has_problems",
                    "open the register to see what does not add up",
                ));
            }
            let lines = checked
                .read
                .rows
                .iter()
                .map(|r| {
                    let employee = checked
                        .known
                        .iter()
                        .find(|k| k.code == r.code)
                        .ok_or_else(|| CommandError::forbidden("register_has_problems"))?;
                    let mut line = Line::of(employee.employee_id, r.pay);
                    line.trace = json!({"row": r.number});
                    Ok(line)
                })
                .collect::<Result<Vec<_>, CommandError>>()?;
            let currency = functional_currency(tx, entity_id).await?;
            let new = NewRun {
                book_id: primary_book(tx, entity_id).await?,
                month: parsed(&found, "period_month")?,
                kind: "REGULAR",
                source: "REGISTER",
                currency: &currency,
                pins: json!({"register_id": register_id.to_string(),
                             "file_sha256": found["file_sha256"]}),
                lines: &lines,
            };
            let run_id = runs::insert(tx, &inv, &new).await?;
            tx.execute(stmt(
                "UPDATE payroll_registers SET state = 'ACCEPTED', run_id = $2::uuid, \
                        updated_at = NOW(), row_version = row_version + 1 \
                  WHERE register_id = $1::uuid",
                vec![id(&register_id), id(&run_id)],
            ))
            .await?;
            let result = answer(register_id, "ACCEPTED", expected_version + 1, Some(run_id));
            Ok(done(runs::KIND, "PAYROLL_RUN", run_id, result))
        })
    })
    .await
}

/// `payroll/register` — the columns to confirm, then every row with what is
/// wrong in words.
pub async fn show(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    register_id: Uuid,
) -> Result<Value, CommandError> {
    let mut found = load(tx, entity_id, register_id).await?;
    let mapped = !found["columns"].is_null() && !found["grid"].is_null();
    let checked = if mapped {
        Some(check(tx, entity_id, &found).await?)
    } else {
        None
    };
    let accepted = found["state"] == "ACCEPTED";
    let file = if found["grid"].is_null() {
        Value::Null
    } else {
        let cells: Grid = decoded(&found, "grid")?;
        let layout: Layout = decoded(&found, "layout")?;
        let heading_row = found["heading_row"]
            .as_u64()
            .map_or(layout.heading_row, |r| r as usize);
        let at = heading_row.saturating_sub(1);
        json!({"heading_row": heading_row, "row_count": cells.len(),
               "headings": cells.get(at),
               "sample": cells.iter().skip(at + 1).filter(|r| {
                   r.iter().any(|c| !c.trim().is_empty())
               }).take(SAMPLE).collect::<Vec<_>>(),
               "suggested": layout.suggested})
    };
    let first = parsed(&found, "period_month")?;
    if let Some(map) = found.as_object_mut() {
        map.remove("grid");
        map.remove("layout");
        map.insert("month_words".into(), json!(month_words(first)));
        map.insert("file".into(), file);
        let (rows, totals, said) = match &checked {
            None => (Value::Null, Value::Null, Value::Null),
            Some(c) => (
                c.read
                    .rows
                    .iter()
                    .map(|r| {
                        let known = c.known.iter().find(|k| k.code == r.code);
                        json!({"row": r.number, "employee_code": r.code, "name_in_file": r.name,
                               "employee_id": known.map(|k| k.employee_id.to_string()),
                               "employee_name": known.map(|k| k.name.clone()),
                               "pay": r.pay.json()})
                    })
                    .collect(),
                register::total(&c.read.rows).json(),
                // Once accepted, the run is what matters.
                if accepted {
                    json!([])
                } else {
                    c.checks.iter().map(Check::json).collect()
                },
            ),
        };
        let clean = mapped
            && said
                .as_array()
                .is_some_and(|s| s.iter().all(|c| c["stops"] == false));
        map.insert("rows".into(), rows);
        map.insert("totals".into(), totals);
        map.insert("checks".into(), said);
        map.insert("can_accept".into(), json!(clean && !accepted));
    }
    Ok(found)
}
