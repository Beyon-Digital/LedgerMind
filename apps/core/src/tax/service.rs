//! Taxation engine — tax-code management, tax computation, taxed journal
//! expansion, and the tax report over `tax_postings`/canonical
//! `tax_snapshot` lines.
//!
//! Write path: the copilot `post_taxed_entry` tool expands a taxed entry
//! into ordinary [`JournalLineSpec`]s here (`expand_taxed_entry`), then
//! forwards the plain journal through `command_gate` into the canonical
//! posting boundary — the per-line `tax` object is stored verbatim as
//! `tax_snapshot` on `book_journal_lines` (the canonical tax attribution).
//! The engine itself only ever touches `tax_codes` directly
//! (configuration, not ledger state).

use crate::accounting::{JournalEntrySpec, JournalLineSpec};
use crate::auth::TenantContext;
use crate::db::{self, DbRegistry};
use crate::errors::PersistenceError;
use crate::tax::compute::{compute_tax_str, TaxComputeError};
use crate::tax::types::{TaxCode, TaxCodeSpec, TaxComputation, TaxDirection, TaxMode};
use rust_decimal::Decimal;
use sea_orm::{DbBackend, Statement};
use serde::{Deserialize, Serialize};

#[derive(Debug)]
pub enum TaxError {
    Validation {
        field: String,
        message: String,
    },
    Compute(TaxComputeError),
    /// Duplicate `code` on create (Req 3.1 — duplicates SHALL conflict).
    Conflict(String),
    NotFound(String),
    Persistence(PersistenceError),
    Accounting(crate::accounting::AccountingError),
}

impl TaxError {
    /// Construct a validation error — `field` is the request field at fault.
    pub fn validation(field: &str, message: impl Into<String>) -> TaxError {
        TaxError::Validation {
            field: field.to_string(),
            message: message.into(),
        }
    }

    pub fn message(&self) -> String {
        match self {
            TaxError::Validation { message, .. } => message.clone(),
            TaxError::Compute(e) => e.message(),
            TaxError::Conflict(m) | TaxError::NotFound(m) => m.clone(),
            TaxError::Persistence(e) => e.to_string(),
            TaxError::Accounting(e) => e.to_string(),
        }
    }
}

impl std::fmt::Display for TaxError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message())
    }
}
impl std::error::Error for TaxError {}

impl From<TaxError> for crate::finance::commands::CommandError {
    fn from(e: TaxError) -> Self {
        use crate::finance::commands::CommandError;
        match e {
            TaxError::Validation { field, message } => CommandError::new(
                "INVALID_REQUEST",
                format!("{field}:{message}"),
                "correct the fields and retry",
            ),
            TaxError::Conflict(m) => CommandError::new(
                "INVALID_REQUEST",
                format!("tax_conflict:{m}"),
                "choose different accounts or codes, or review the existing setup, and retry",
            ),
            TaxError::NotFound(m) => CommandError::not_found("tax", m),
            other => CommandError::dependency(other.message()),
        }
    }
}

impl From<PersistenceError> for TaxError {
    fn from(e: PersistenceError) -> Self {
        TaxError::Persistence(e)
    }
}

/// One line of a taxed journal entry request (REST `/tax/post` and the
/// copilot `post_taxed_entry` tool share this shape).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaxedLineSpec {
    /// Ledger account receiving the base amount.
    pub account_number: String,
    /// Decimal string; the base in exclusive mode, the gross in inclusive.
    pub amount: String,
    /// `debit` | `credit`.
    pub side: String,
    /// Optional tax code applied to this line.
    pub tax_code: Option<String>,
    /// `OUTPUT` (sales) or `INPUT` (purchases); default `OUTPUT`.
    pub tax_direction: Option<String>,
    /// Optional account hints forwarded to the chart upsert.
    pub account_name: Option<String>,
    pub account_type: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaxedEntrySpec {
    pub description: String,
    #[serde(default)]
    pub value_date: Option<String>,
    pub lines: Vec<TaxedLineSpec>,
}

/// Aggregate tax totals for one code over a period.
#[derive(Debug, Clone, Serialize)]
pub struct TaxReportRow {
    pub tax_code: String,
    /// The code's jurisdiction (`IN`, `US-CA`), null when none is recorded.
    pub jurisdiction: Option<String>,
    /// Signed sum of the taxable base across postings in range; lines that
    /// reverse earlier tax count negatively.
    pub taxable_base: String,
    /// Tax collected (`OUTPUT`), net of reversals.
    pub tax_collected: String,
    /// Recoverable tax paid (`INPUT`), net of reversals.
    pub tax_paid: String,
    /// `collected − paid` — net payable for the period.
    pub net_payable: String,
    /// Tax charged on purchases that was not claimed as credit: ineligible, or
    /// not reviewed. It is part of the cost and in no other column.
    pub input_not_creditable: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct TaxReport {
    pub start: Option<String>,
    pub end: Option<String>,
    pub rows: Vec<TaxReportRow>,
    pub total_collected: String,
    pub total_paid: String,
    pub total_net_payable: String,
    pub total_input_not_creditable: String,
}

/// Validate a code definition without touching the database.
pub fn validate_tax_code(code: &TaxCode) -> Result<(), TaxError> {
    if code.code.trim().is_empty() {
        return Err(TaxError::validation("code", "code must not be empty"));
    }
    if code.code.chars().count() > 31 {
        return Err(TaxError::validation(
            "code",
            "code must be at most 31 characters",
        ));
    }
    if code.name.trim().is_empty() {
        return Err(TaxError::validation("name", "name must not be empty"));
    }
    if code.components.is_empty() {
        return Err(TaxError::validation(
            "components",
            "a tax code needs at least one component",
        ));
    }
    for (i, c) in code.components.iter().enumerate() {
        if c.name.trim().is_empty() {
            return Err(TaxError::validation(
                &format!("components[{i}].name"),
                "component name must not be empty",
            ));
        }
        let pct: Decimal = c.rate.trim().parse().map_err(|_| {
            TaxError::validation(
                &format!("components[{i}].rate"),
                format!("rate '{}' is not a decimal", c.rate),
            )
        })?;
        if pct < Decimal::ZERO {
            return Err(TaxError::validation(
                &format!("components[{i}].rate"),
                "rate must not be negative",
            ));
        }
        if c.account_number.trim().is_empty() {
            return Err(TaxError::validation(
                &format!("components[{i}].account_number"),
                "component account_number must not be empty",
            ));
        }
    }
    for (field, value) in [
        ("effective_from", &code.effective_from),
        ("effective_to", &code.effective_to),
    ] {
        if let Some(d) = value {
            if chrono::NaiveDate::parse_from_str(d.trim(), "%Y-%m-%d").is_err() {
                return Err(TaxError::validation(
                    field,
                    format!("'{d}' is not a YYYY-MM-DD date"),
                ));
            }
        }
    }
    if let (Some(from), Some(to)) = (&code.effective_from, &code.effective_to) {
        if from > to {
            return Err(TaxError::validation(
                "effective_from",
                format!("window {from}..{to} is empty"),
            ));
        }
    }
    Ok(())
}

fn row_to_tax_code(row: &sea_orm::QueryResult) -> Result<TaxCode, TaxError> {
    let components_json: String = row.try_get("", "components").map_err(db::routing::db_err)?;
    Ok(TaxCode {
        id: Some(row.try_get("", "id").map_err(db::routing::db_err)?),
        code: row.try_get("", "code").map_err(db::routing::db_err)?,
        name: row.try_get("", "name").map_err(db::routing::db_err)?,
        jurisdiction: row
            .try_get("", "jurisdiction")
            .map_err(db::routing::db_err)?,
        inclusive: row.try_get("", "inclusive").map_err(db::routing::db_err)?,
        components: serde_json::from_str(&components_json).map_err(|e| {
            TaxError::Persistence(PersistenceError::Storage(format!(
                "tax code components json: {e}"
            )))
        })?,
        is_active: row.try_get("", "is_active").map_err(db::routing::db_err)?,
        pack_id: row.try_get("", "pack_id").map_err(db::routing::db_err)?,
        pack_version: row
            .try_get("", "pack_version")
            .map_err(db::routing::db_err)?,
        registration_id: row
            .try_get("", "registration_id")
            .map_err(db::routing::db_err)?,
        effective_from: row
            .try_get("", "effective_from")
            .map_err(db::routing::db_err)?,
        effective_to: row
            .try_get("", "effective_to")
            .map_err(db::routing::db_err)?,
    })
}

const TAX_CODE_SELECT: &str = "SELECT id::text AS id, code, name, jurisdiction, \
                               inclusive, components::text AS components, is_active, \
                               pack_id, pack_version, registration_id::text AS registration_id, \
                               effective_from, effective_to \
                               FROM tax_codes";

pub(crate) async fn scoped<T, F>(
    registry: &DbRegistry,
    ctx: &TenantContext,
    f: F,
) -> Result<T, TaxError>
where
    T: 'static,
    F: for<'c> FnOnce(
        &'c sea_orm::DatabaseTransaction,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<T, TaxError>> + Send + 'c>,
    >,
{
    let target = db::routing::resolve_target(registry, ctx).await?;
    db::with_tenant_connection::<T, TaxError, _>(registry, target, f).await
}

pub(crate) fn db_err(e: sea_orm::DbErr) -> TaxError {
    TaxError::Persistence(db::routing::db_err(e))
}

/// List tax codes (code order; active only unless `include_inactive`).
pub async fn list_tax_codes(
    registry: &DbRegistry,
    ctx: &TenantContext,
    include_inactive: bool,
) -> Result<Vec<TaxCode>, TaxError> {
    scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            let sql = if include_inactive {
                format!("{TAX_CODE_SELECT} ORDER BY code")
            } else {
                format!("{TAX_CODE_SELECT} WHERE is_active ORDER BY code")
            };
            let rows =
                crate::db::observe::query_all(tx, Statement::from_string(DbBackend::Postgres, sql))
                    .await
                    .map_err(db_err)?;
            rows.iter().map(row_to_tax_code).collect()
        })
    })
    .await
}

/// Fetch one tax code by code; `Err(NotFound)` when absent.
pub async fn get_tax_code(
    registry: &DbRegistry,
    ctx: &TenantContext,
    code: &str,
) -> Result<TaxCode, TaxError> {
    let code = code.to_string();
    scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            let row = crate::db::observe::query_one(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    format!("{TAX_CODE_SELECT} WHERE code = $1::varchar"),
                    [code.clone().into()],
                ),
            )
            .await
            .map_err(db_err)?
            .ok_or_else(|| TaxError::NotFound(format!("tax code '{code}' not found")))?;
            row_to_tax_code(&row)
        })
    })
    .await
}

/// Create a tax code — duplicates on `code` conflict (Req 3.1); update via
/// deactivate + recreate. Tax codes are tenant configuration, not ledger
/// events.
pub async fn create_tax_code(
    registry: &DbRegistry,
    ctx: &TenantContext,
    spec: &TaxCodeSpec,
) -> Result<TaxCode, TaxError> {
    let code = spec.clone().into_code();
    validate_tax_code(&code)?;
    let code_key = code.code.clone();
    scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            let components_json = serde_json::to_string(&code.components).map_err(|e| {
                TaxError::Persistence(PersistenceError::Storage(format!("components: {e}")))
            })?;
            crate::db::observe::execute(tx, Statement::from_sql_and_values(
            DbBackend::Postgres,
            "INSERT INTO tax_codes (code, name, jurisdiction, inclusive, components, is_active, \
             effective_from, effective_to) \
             VALUES ($1::varchar, $2::varchar, $3::varchar, $4, $5::jsonb, $6, $7::varchar, $8::varchar)",
            [
                code.code.clone().into(),
                code.name.clone().into(),
                code.jurisdiction.clone().into(),
                code.inclusive.into(),
                components_json.into(),
                code.is_active.into(),
                code.effective_from.clone().into(),
                code.effective_to.clone().into(),
            ],
        ))
        .await
        .map_err(|e| match e.sql_err() {
            Some(sea_orm::SqlErr::UniqueConstraintViolation(_)) => {
                TaxError::Conflict(format!("tax code '{}' already exists", code.code))
            }
            _ => db_err(e),
        })?;
            Ok(())
        })
    })
    .await?;
    get_tax_code(registry, ctx, &code_key).await
}

/// Deactivate a code (soft delete — postings keep referencing it).
pub async fn deactivate_tax_code(
    registry: &DbRegistry,
    ctx: &TenantContext,
    code: &str,
) -> Result<TaxCode, TaxError> {
    let code_name = code.to_string();
    scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            crate::db::observe::execute(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    "UPDATE tax_codes SET is_active = FALSE, updated_at = NOW() \
                 WHERE code = $1::varchar",
                    [code_name.clone().into()],
                ),
            )
            .await
            .map_err(db_err)?;
            Ok(())
        })
    })
    .await?;
    get_tax_code(registry, ctx, code).await
}

/// Compute a tax amount against a stored code — read-only, no posting.
pub async fn compute(
    registry: &DbRegistry,
    ctx: &TenantContext,
    code_name: &str,
    amount: &str,
    mode_override: Option<TaxMode>,
) -> Result<TaxComputation, TaxError> {
    let code = get_tax_code(registry, ctx, code_name).await?;
    compute_tax_str(amount, &code, mode_override).map_err(TaxError::Compute)
}

/// Expand a taxed entry request into a balanced [`JournalEntrySpec`].
///
/// For each input line:
/// - no `tax_code` → posted verbatim on `side`;
/// - `tax_code` + exclusive → base amount on the line account, plus one
///   same-side line per component carrying `tax` metadata;
/// - `tax_code` + inclusive → extracted base on the line account, plus the
///   component lines; `Σ(expanded side) == original amount`.
///
/// Balance of the final journal is verified by the journal validator —
/// expansion preserves the caller's debit/credit orientation verbatim.
pub fn expand_taxed_entry(
    spec: &TaxedEntrySpec,
    today: chrono::NaiveDate,
    resolve: &dyn Fn(&str) -> Result<TaxCode, TaxError>,
) -> Result<JournalEntrySpec, TaxError> {
    let mut lines: Vec<JournalLineSpec> = Vec::new();
    // Posting-time window enforcement uses the document's value date (a
    // backdated entry inside a closed window still posts); absent → `today`,
    // the workspace's.
    let doc_date = spec
        .value_date
        .as_deref()
        .map(str::trim)
        .filter(|d| !d.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| today.to_string());
    for (i, line) in spec.lines.iter().enumerate() {
        let side = line.side.to_lowercase();
        if side != "debit" && side != "credit" {
            return Err(TaxError::validation(
                &format!("lines[{i}].side"),
                "side must be 'debit' or 'credit'",
            ));
        }
        let amount: Decimal = line.amount.trim().parse().map_err(|_| {
            TaxError::validation(
                &format!("lines[{i}].amount"),
                format!("'{}' is not a decimal", line.amount),
            )
        })?;
        if amount < Decimal::ZERO {
            return Err(TaxError::validation(
                &format!("lines[{i}].amount"),
                "amount must not be negative",
            ));
        }
        if !crate::tax::compute::in_domain(amount) {
            return Err(TaxError::validation(
                &format!("lines[{i}].amount"),
                "amount exceeds the NUMERIC(28,4) domain",
            ));
        }
        let mk_line = |account_number: &str,
                       amount: String,
                       name: Option<String>,
                       ty: Option<String>,
                       tax: Option<serde_json::Value>| {
            let (debit_amount, credit_amount) = if side == "debit" {
                (amount, "0".to_string())
            } else {
                ("0".to_string(), amount)
            };
            JournalLineSpec {
                account_number: account_number.to_string(),
                debit_amount,
                credit_amount,
                account_name: name,
                account_type: ty,
                tax,
            }
        };
        match &line.tax_code {
            None => lines.push(mk_line(
                &line.account_number,
                crate::render::format_money(&amount),
                line.account_name.clone(),
                line.account_type.clone(),
                None,
            )),
            Some(code_name) => {
                let code = resolve(code_name)?;
                // Pack provenance rides the line metadata so the projection
                // can attribute each posting to a registration/jurisdiction.
                let registration_id = code.registration_id.clone();
                let jurisdiction = code.jurisdiction.clone();
                if !code.is_active {
                    return Err(TaxError::validation(
                        &format!("lines[{i}].tax_code"),
                        format!("tax code '{code_name}' is inactive"),
                    ));
                }
                if let Some(from) = &code.effective_from {
                    if doc_date.as_str() < from.as_str() {
                        return Err(TaxError::validation(
                            &format!("lines[{i}].tax_code"),
                            format!(
                                "tax code '{code_name}' is not in force on {doc_date} \
                                 (effective from {from})"
                            ),
                        ));
                    }
                }
                if let Some(to) = &code.effective_to {
                    if doc_date.as_str() > to.as_str() {
                        return Err(TaxError::validation(
                            &format!("lines[{i}].tax_code"),
                            format!(
                                "tax code '{code_name}' expired on {to} — \
                                 document date {doc_date} is outside its window"
                            ),
                        ));
                    }
                }
                let direction = match &line.tax_direction {
                    None => TaxDirection::Output,
                    Some(raw) => TaxDirection::parse(raw).ok_or_else(|| {
                        TaxError::validation(
                            &format!("lines[{i}].tax_direction"),
                            format!("'{raw}' is not a direction (OUTPUT|INPUT)"),
                        )
                    })?,
                };
                // Recoverable tax on a purchase posts to the component's input
                // account when its pack declares one; amounts do not change.
                let code = match direction {
                    TaxDirection::Input => code.with_input_accounts(),
                    TaxDirection::Output => code,
                };
                let mode = if code.inclusive {
                    TaxMode::Inclusive
                } else {
                    TaxMode::Exclusive
                };
                let comp =
                    compute_tax_str(&line.amount, &code, Some(mode)).map_err(TaxError::Compute)?;
                // Base amount on the named account. Its position in the
                // expanded line list is the posting's taxable-line identity
                // (`taxed_line_seq`) so the report counts the base ONCE per
                // taxed input line regardless of component count.
                let base_line_seq = lines.len() as i64;
                lines.push(mk_line(
                    &line.account_number,
                    comp.base_amount.clone(),
                    line.account_name.clone(),
                    line.account_type.clone(),
                    None,
                ));
                // One component line each on its own account.
                for c in &comp.components {
                    let mut meta = serde_json::json!({
                        "code": comp.code,
                        "component": c.name,
                        "direction": direction.as_str(),
                        // A hand-entered taxed journal is a forward entry.
                        "reverses": false,
                        "base_amount": comp.base_amount,
                        "line_seq": base_line_seq,
                        "jurisdiction": jurisdiction,
                        "rate": c.rate,
                        "mode": comp.mode,
                        "document_date": doc_date,
                        "calculator_version": crate::tax::profile::types::CALCULATOR_VERSION,
                    });
                    for (field, value) in [
                        ("code_id", code.id.as_ref()),
                        ("pack_id", code.pack_id.as_ref()),
                        ("pack_version", code.pack_version.as_ref()),
                        ("effective_from", code.effective_from.as_ref()),
                        ("effective_to", code.effective_to.as_ref()),
                    ] {
                        if let Some(value) = value {
                            meta[field] = serde_json::Value::String(value.clone());
                        }
                    }
                    if let Some(reg) = &registration_id {
                        meta["registration_id"] = serde_json::Value::String(reg.clone());
                    }
                    lines.push(mk_line(
                        &c.account_number,
                        c.tax_amount.clone(),
                        None,
                        None,
                        Some(meta),
                    ));
                }
            }
        }
    }
    Ok(JournalEntrySpec {
        description: spec.description.clone(),
        value_date: spec.value_date.clone().unwrap_or_default(),
        lines,
    })
}

/// Which tax lines a report covers, besides its date range. Both filters are
/// optional and combine: a line must match every filter that is set.
#[derive(Debug, Clone, Copy, Default)]
pub struct TaxReportFilters<'a> {
    /// Only tax attributed to this tax registration (a uuid).
    pub registration_id: Option<&'a str>,
    /// Only tax in this jurisdiction (an id such as `IN` or `US-CA`).
    pub jurisdiction: Option<&'a str>,
}

/// SQL for "this canonical tax line reverses earlier tax instead of adding to
/// it": the explicit `reverses` marker, else the posting side. It is the SQL
/// form of `documents::posting::effective_reverses`, the one rule the void
/// mirror uses too.
const CANONICAL_REVERSES_SQL: &str = "COALESCE((s.tax_snapshot->>'reverses')::boolean, \
     CASE s.tax_snapshot->>'direction' \
          WHEN 'OUTPUT' THEN s.debit_amount > 0 \
          WHEN 'INPUT' THEN s.credit_amount > 0 \
          ELSE FALSE END)";

fn report_date(field: &str, raw: &str) -> Result<chrono::NaiveDate, TaxError> {
    chrono::NaiveDate::parse_from_str(raw.trim(), "%Y-%m-%d").map_err(|_| {
        TaxError::validation(
            field,
            format!("malformed date {raw:?}; expected YYYY-MM-DD"),
        )
    })
}

/// Tax report: per code, the taxable base, collected, paid and net payable
/// within `[start, end]` (`YYYY-MM-DD`, both ends inclusive). See
/// [`tax_report_tx`] for how amounts are signed and dated.
pub async fn tax_report(
    registry: &DbRegistry,
    ctx: &TenantContext,
    range: &crate::accounting::ReportRange,
    registration_id: Option<&str>,
) -> Result<TaxReport, TaxError> {
    let range = range.clone();
    let registration_id = registration_id.map(str::to_string);
    scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            tax_report_tx(
                tx,
                &range,
                &TaxReportFilters {
                    registration_id: registration_id.as_deref(),
                    jurisdiction: None,
                },
            )
            .await
        })
    })
    .await
}

/// The tax report inside an open tenant transaction.
///
/// On an activated tenant the report reads the tax attribution stored on each
/// canonical journal line (`tax_snapshot`) and dates every line by its
/// journal's accounting date. A line that reverses earlier tax (a credit
/// note, a debit note, a void's mirror of a forward document) reduces the
/// collected or paid tax and the taxable base instead of adding to them. The
/// explicit `reverses` marker decides; a line posted before the marker existed
/// is inferred from its posting side (output tax debited, input tax credited).
/// A line without a jurisdiction of its own takes the jurisdiction of its tax
/// code, which is unique per workspace. Nothing posted is rewritten.
///
/// A tenant that has not been activated still reads `tax_postings`, whose rows
/// are all forward entries dated by their posting time (UTC).
pub async fn tax_report_tx(
    tx: &sea_orm::DatabaseTransaction,
    range: &crate::accounting::ReportRange,
    filters: &TaxReportFilters<'_>,
) -> Result<TaxReport, TaxError> {
    let mut values: Vec<sea_orm::Value> = Vec::new();
    let mut clause = String::new();
    let start = range
        .start
        .as_deref()
        .map(|s| report_date("start", s))
        .transpose()?;
    let end = range
        .end
        .as_deref()
        .map(|s| report_date("end", s))
        .transpose()?;
    if let (Some(start), Some(end)) = (start, end) {
        if end < start {
            return Err(TaxError::validation("end", "end is before start"));
        }
    }
    if let Some(start) = start {
        values.push(start.into());
        clause.push_str(&format!(" AND report_date >= ${}", values.len()));
    }
    if let Some(end) = end {
        values.push(end.into());
        clause.push_str(&format!(" AND report_date <= ${}", values.len()));
    }
    if let Some(reg) = filters.registration_id.filter(|r| !r.trim().is_empty()) {
        uuid::Uuid::parse_str(reg.trim())
            .map_err(|_| TaxError::validation("registration_id", "not a uuid"))?;
        values.push(reg.trim().to_string().into());
        clause.push_str(&format!(" AND registration_id = ${}::uuid", values.len()));
    }
    if let Some(jurisdiction) = filters
        .jurisdiction
        .map(str::trim)
        .filter(|j| !j.is_empty())
    {
        if jurisdiction.chars().count() > 63 {
            return Err(TaxError::validation(
                "jurisdiction",
                "at most 63 characters",
            ));
        }
        values.push(jurisdiction.to_string().into());
        clause.push_str(&format!(" AND jurisdiction = ${}", values.len()));
    }

    // HC03: on an activated tenant `tax_postings` is never written; the
    // canonical runtime stores the same wire tax object verbatim as
    // `tax_snapshot` on each book_journal_line. Decode it back into the
    // tax_postings row shape (code, direction, base, per-line seq,
    // registration) plus the sign and the date the report needs. No
    // fallback: an activated tenant reads only its primary book.
    let lane = crate::accounting::canonical::scope(tx)
        .await
        .map_err(db_err)?;
    let tax_source = match lane {
        crate::accounting::canonical::LaneScope::Legacy => "(SELECT tax_code, \
                    journal_entry_id, taxed_line_seq, base_amount, tax_amount, direction, \
                    registration_id, NULLIF(jurisdiction, '') AS jurisdiction, \
                    (posted_at AT TIME ZONE 'UTC')::date AS report_date, 1 AS sign, \
                    TRUE AS creditable \
             FROM tax_postings) tax_postings"
            .to_string(),
        _ => format!(
            "(SELECT s.tax_snapshot->>'code' AS tax_code, \
                    s.journal_id AS journal_entry_id, \
                    COALESCE((s.tax_snapshot->>'line_seq')::int, 0) AS taxed_line_seq, \
                    (s.tax_snapshot->>'base_amount')::numeric AS base_amount, \
                    s.debit_amount + s.credit_amount AS tax_amount, \
                    s.tax_snapshot->>'direction' AS direction, \
                    NULLIF(s.tax_snapshot->>'registration_id', '')::uuid AS registration_id, \
                    COALESCE(NULLIF(s.tax_snapshot->>'jurisdiction', ''), \
                             NULLIF(tc.jurisdiction, '')) AS jurisdiction, \
                    s.accounting_date AS report_date, \
                    CASE WHEN {CANONICAL_REVERSES_SQL} THEN -1 ELSE 1 END AS sign, \
                    COALESCE(s.tax_snapshot->>'itc_eligibility', 'ELIGIBLE') = 'ELIGIBLE' \
                        AS creditable \
             FROM book_journal_lines s \
             LEFT JOIN tax_codes tc ON tc.code = s.tax_snapshot->>'code' \
             WHERE s.book_id = '{}' AND s.tax_snapshot IS NOT NULL) tax_postings",
            lane.canonical_book()
        ),
    };
    // Each taxed input line posts one row per component carrying the same
    // base: group by the line identity first so the base counts once per
    // (entry, line), then aggregate per code. The components of one line all
    // reverse or none does, so the line's sign is its most negative one.
    let rows = crate::db::observe::query_all(
        tx,
        Statement::from_sql_and_values(
            DbBackend::Postgres,
            format!(
                "SELECT tax_code, MAX(jurisdiction) AS jurisdiction, \
                        SUM(base)::text AS taxable_base, \
                        COALESCE(SUM(collected), 0)::text AS collected, \
                        COALESCE(SUM(paid), 0)::text AS paid, \
                        COALESCE(SUM(not_creditable), 0)::text AS not_creditable \
                 FROM ( \
                   SELECT tax_code, journal_entry_id, taxed_line_seq, \
                          MIN(sign) * MAX(base_amount) AS base, \
                          MAX(jurisdiction) AS jurisdiction, \
                          COALESCE(SUM(sign * tax_amount) FILTER (WHERE direction = 'OUTPUT'), 0) AS collected, \
                          COALESCE(SUM(sign * tax_amount) FILTER (WHERE direction = 'INPUT' AND creditable), 0) AS paid, \
                          COALESCE(SUM(sign * tax_amount) FILTER (WHERE direction = 'INPUT' AND NOT creditable), 0) AS not_creditable \
                   FROM {tax_source} \
                   WHERE TRUE {clause} \
                   GROUP BY tax_code, journal_entry_id, taxed_line_seq \
                 ) per_line \
                 GROUP BY tax_code ORDER BY tax_code"
            ),
            values,
        ),
    )
    .await
    .map_err(db_err)?;

    let parse_money = |o: Option<String>| {
        o.and_then(|s| s.parse::<Decimal>().ok())
            .unwrap_or(Decimal::ZERO)
    };

    let mut out_rows = Vec::with_capacity(rows.len());
    let mut total_collected = Decimal::ZERO;
    let mut total_paid = Decimal::ZERO;
    let mut total_not_creditable = Decimal::ZERO;
    for r in &rows {
        let tax_code: String = r.try_get("", "tax_code").map_err(db::routing::db_err)?;
        let jurisdiction: Option<String> =
            r.try_get("", "jurisdiction").map_err(db::routing::db_err)?;
        let base = parse_money(r.try_get("", "taxable_base").map_err(db::routing::db_err)?);
        let collected = parse_money(r.try_get("", "collected").map_err(db::routing::db_err)?);
        let paid = parse_money(r.try_get("", "paid").map_err(db::routing::db_err)?);
        let not_creditable = parse_money(
            r.try_get("", "not_creditable")
                .map_err(db::routing::db_err)?,
        );
        total_collected += collected;
        total_paid += paid;
        total_not_creditable += not_creditable;
        out_rows.push(TaxReportRow {
            tax_code,
            jurisdiction,
            taxable_base: crate::render::format_money(&base),
            tax_collected: crate::render::format_money(&collected),
            tax_paid: crate::render::format_money(&paid),
            net_payable: crate::render::format_money(&(collected - paid)),
            input_not_creditable: crate::render::format_money(&not_creditable),
        });
    }

    Ok(TaxReport {
        start: range.start.clone(),
        end: range.end.clone(),
        rows: out_rows,
        total_collected: crate::render::format_money(&total_collected),
        total_paid: crate::render::format_money(&total_paid),
        total_net_payable: crate::render::format_money(&(total_collected - total_paid)),
        total_input_not_creditable: crate::render::format_money(&total_not_creditable),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tax::types::TaxComponentSpec;

    fn windowed_code(from: Option<&str>, to: Option<&str>) -> TaxCode {
        TaxCode {
            id: None,
            code: "W".into(),
            name: "Windowed".into(),
            jurisdiction: "IN".into(),
            inclusive: false,
            components: vec![TaxComponentSpec {
                name: "T".into(),
                rate: "18".into(),
                account_number: "2100".into(),
                input_account_number: None,
                offset_account_number: None,
                compound: false,
            }],
            is_active: true,
            pack_id: None,
            pack_version: None,
            registration_id: None,
            effective_from: from.map(str::to_string),
            effective_to: to.map(str::to_string),
        }
    }

    fn spec_with_date(value_date: Option<&str>) -> TaxedEntrySpec {
        TaxedEntrySpec {
            description: "d".into(),
            value_date: value_date.map(str::to_string),
            lines: vec![TaxedLineSpec {
                account_number: "4100".into(),
                amount: "100".into(),
                side: "credit".into(),
                tax_code: Some("W".into()),
                tax_direction: None,
                account_name: None,
                account_type: None,
            }],
        }
    }

    #[test]
    fn posting_rejects_a_document_date_outside_the_code_window() {
        let code = windowed_code(None, Some("2025-09-21"));
        let resolve = |_: &str| Ok(code.clone());
        let err = expand_taxed_entry(
            &spec_with_date(Some("2026-01-15")),
            day("2026-10-01"),
            &resolve,
        )
        .unwrap_err();
        assert!(matches!(err, TaxError::Validation { .. }));
        // A backdated document inside the closed window still posts.
        assert!(expand_taxed_entry(
            &spec_with_date(Some("2024-06-01")),
            day("2026-10-01"),
            &resolve
        )
        .is_ok());
        // Before the window opens also fails.
        let future = windowed_code(Some("2027-01-01"), None);
        let err = expand_taxed_entry(
            &spec_with_date(Some("2026-01-15")),
            day("2026-10-01"),
            &|_: &str| Ok(future.clone()),
        )
        .unwrap_err();
        assert!(matches!(err, TaxError::Validation { .. }));
    }

    fn day(s: &str) -> chrono::NaiveDate {
        chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").expect("a day")
    }

    #[test]
    fn an_undated_posting_is_in_the_window_of_the_day_it_is_given() {
        // Open from 1 October: refused on 30 September, posted on the day.
        let code = windowed_code(Some("2026-10-01"), None);
        let resolve = |_: &str| Ok(code.clone());
        let undated = spec_with_date(None);
        assert!(expand_taxed_entry(&undated, day("2026-09-30"), &resolve).is_err());
        assert!(expand_taxed_entry(&undated, day("2026-10-01"), &resolve).is_ok());
    }

    #[test]
    fn posting_without_value_date_uses_today() {
        let code = windowed_code(None, Some("2000-01-01"));
        let resolve = |_: &str| Ok(code.clone());
        let err =
            expand_taxed_entry(&spec_with_date(None), day("2026-10-01"), &resolve).unwrap_err();
        assert!(matches!(err, TaxError::Validation { .. }));
        let open = windowed_code(Some("2000-01-01"), None);
        assert!(
            expand_taxed_entry(&spec_with_date(None), day("2026-10-01"), &|_: &str| Ok(
                open.clone()
            ))
            .is_ok()
        );
        // Codes without a window are postable on any date.
        let unbounded = windowed_code(None, None);
        assert!(expand_taxed_entry(
            &spec_with_date(Some("2030-12-31")),
            day("2026-10-01"),
            &|_: &str| Ok(unbounded.clone())
        )
        .is_ok());
    }

    #[test]
    fn validate_rejects_malformed_or_inverted_windows() {
        let mut code = windowed_code(Some("15-01-2026"), None);
        assert!(matches!(
            validate_tax_code(&code),
            Err(TaxError::Validation { .. })
        ));
        code = windowed_code(Some("2026-06-01"), Some("2026-01-01"));
        assert!(matches!(
            validate_tax_code(&code),
            Err(TaxError::Validation { .. })
        ));
        code = windowed_code(Some("2026-01-01"), Some("2026-06-01"));
        assert!(validate_tax_code(&code).is_ok());
    }

    #[test]
    fn taxed_posting_snapshot_retains_plugin_version_and_rate() {
        let mut code = windowed_code(Some("2026-01-01"), Some("2026-12-31"));
        code.pack_id = Some("example-fixture".into());
        code.pack_version = Some("v1".into());
        let result = expand_taxed_entry(
            &spec_with_date(Some("2026-06-01")),
            day("2026-10-01"),
            &|_| Ok(code.clone()),
        )
        .unwrap();
        let tax = result
            .lines
            .iter()
            .find_map(|line| line.tax.as_ref())
            .unwrap();
        assert_eq!(tax["pack_id"], "example-fixture");
        assert_eq!(tax["pack_version"], "v1");
        assert_eq!(tax["rate"], "18");
        assert_eq!(tax["document_date"], "2026-06-01");
        assert_eq!(
            tax["calculator_version"],
            crate::tax::profile::types::CALCULATOR_VERSION
        );
    }
}
