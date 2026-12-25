//! Recurring templates — **a template never posts**. Every due period
//! materializes a `proj_recur_occurrences` row keyed by a stable
//! `occurrence_key` (the period start, `YYYY-MM-DD`); generation rides
//! the durable jobs substrate (`projects-recur-gen:{template}:{key}`)
//! and resolves the template version effective at that period — never
//! retro-rewriting generated history. Three dedupe layers converge:
//! the UNIQUE(entity,template,occurrence_key) anchor, the jobs
//! dedupe_key, and the deterministic draft identity
//! (`projects.recurring.draft:{occurrence}`).
//!
//! Cancellation (`PERIOD_END` sets `end_date` to the running period's
//! boundary), renewal (`AUTO` extends, `MANUAL` parks generation +
//! WorkItem), and prospective versioning (`version_at(period_start)`)
//! all live here. Missed occurrences stay `PENDING`/`FAILED` — visible
//! and repairable (`repair_occurrence`).

use chrono::{Datelike, NaiveDate, Utc};
use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DatabaseTransaction, DbBackend, Statement};
use uuid::Uuid;

use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::digest::{payload_digest, PayloadView};
use crate::finance::commands::envelope::CommandEnvelope;
use crate::finance::commands::uow::Invocation;
use crate::finance::commercial::documents::determine::TaxCarry;
use crate::finance::commercial::documents::draft_tax;
use crate::finance::commercial::documents::drafts;
use crate::finance::commercial::documents::types::{
    DocumentHeader, DocumentKind, DraftLineSpec, DraftSpec, LineTaxIntent,
};
use crate::finance::context::AccountingDate;
use crate::finance::jobs::queue::{self, NewJob};
use crate::finance::workflow::approval;
use crate::finance::workflow::types::{NewApproval, NewWorkItem};
use crate::finance::workflow::workitem;

use super::digest;
use super::error::ProjectsError;
use super::rows;
use super::types::*;

const SOURCE_KIND: &str = "PROJECT_RECUR_TEMPLATE";
/// The durable job handler name — registered in `jobs.rs`.
pub const GENERATE_HANDLER: &str = "projects.recurring.generate";
/// The handler version recorded on enqueued jobs.
pub const GENERATE_HANDLER_VERSION: i32 = 1;

// ---------------------------------------------------------------------------
// Period arithmetic — calendar-aligned occurrences
// ---------------------------------------------------------------------------

fn days_in_month(y: i32, m: u32) -> u32 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 {
                29
            } else {
                28
            }
        }
        _ => 30,
    }
}

fn add_months(d: NaiveDate, months: u32) -> NaiveDate {
    let total = d.year() * 12 + (d.month() as i32 - 1) + months as i32;
    let (y, m0) = (total.div_euclid(12), total.rem_euclid(12));
    let (m, day) = (m0 as u32 + 1, d.day());
    let max_day = days_in_month(y, m);
    NaiveDate::from_ymd_opt(y, m, day.min(max_day))
        .unwrap_or_else(|| NaiveDate::from_ymd_opt(y, m, max_day).expect("month bounds"))
}

/// Advance one period: MONTHLY=+1mo, QUARTERLY=+3mo, ANNUAL=+12mo.
pub fn advance(d: &AccountingDate, frequency: Frequency) -> AccountingDate {
    let months = match frequency {
        Frequency::Monthly => 1,
        Frequency::Quarterly => 3,
        Frequency::Annual => 12,
    };
    AccountingDate::from_naive(add_months(d.naive(), months))
}

/// Inclusive period end = next-period-start − 1 day.
pub fn period_end(d: &AccountingDate, frequency: Frequency) -> AccountingDate {
    AccountingDate::from_naive(advance(d, frequency).naive() - chrono::Duration::days(1))
}

/// `YYYY-MM-DD` — the stable occurrence identity.
pub fn occurrence_key(period_start: &AccountingDate) -> String {
    period_start.to_db_string()
}

/// Active days inside `[period_start, period_end]` given the template's
/// own `[start_date, end_date]` window — the proration numerator.
fn active_days(
    period_start: &AccountingDate,
    period_end: &AccountingDate,
    t: &RecurTemplate,
) -> i64 {
    let mut lo = period_start.naive();
    let mut hi = period_end.naive();
    if t.start_date.naive() > lo {
        lo = t.start_date.naive();
    }
    if let Some(end) = &t.end_date {
        if end.naive() < hi {
            hi = end.naive();
        }
    }
    if hi < lo {
        0
    } else {
        (hi - lo).num_days() + 1
    }
}

async fn emit(
    tx: &DatabaseTransaction,
    template: &mut RecurTemplate,
    kind: RecurEventKind,
    detail: serde_json::Value,
    command_id: &Uuid,
    event_id: Uuid,
) -> Result<(), ProjectsError> {
    template.event_seq += 1;
    rows::insert_recur_event(
        tx,
        &template.entity_id,
        &template.template_id,
        template.event_seq,
        kind,
        &detail,
        command_id,
        &event_id,
    )
    .await
}

// ---------------------------------------------------------------------------
// Template admin
// ---------------------------------------------------------------------------

/// `projects.recurring.template.create` — an ACTIVE template row; the
/// first spec lands separately via `projects.recurring.template.version`
/// (effective at `start_date`), so a template's generation surface is
/// versioned from day one.
pub async fn create_template(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &TemplateCreateSpec,
) -> Result<RecurTemplate, ProjectsError> {
    let code = spec.code.trim().to_string();
    if code.is_empty() || code.len() > 64 {
        return Err(ProjectsError::forbidden("template_code_invalid"));
    }
    let document_kind = RecurDocumentKind::parse(&spec.document_kind)
        .ok_or_else(|| ProjectsError::forbidden("document_kind_invalid"))?;
    let generation_mode = GenerationMode::parse(&spec.generation_mode)
        .ok_or_else(|| ProjectsError::forbidden("generation_mode_invalid"))?;
    let frequency = Frequency::parse(&spec.frequency)
        .ok_or_else(|| ProjectsError::forbidden("frequency_invalid"))?;
    let renewal = RenewalKind::parse(&spec.renewal)
        .ok_or_else(|| ProjectsError::forbidden("renewal_invalid"))?;
    crate::finance::context::CurrencyCode::parse(&spec.currency).map_err(ProjectsError::from)?;
    if let Some(end) = &spec.end_date {
        if end.naive() <= spec.start_date.naive() {
            return Err(ProjectsError::forbidden("period_inverted"));
        }
    }
    if let Some(cycles) = spec.cycles_total {
        if cycles <= 0 {
            return Err(ProjectsError::forbidden("cycles_invalid"));
        }
    }
    if renewal == RenewalKind::None && spec.renewal_cycles.is_some() {
        return Err(ProjectsError::forbidden("renewal_cycles_on_none"));
    }
    if renewal != RenewalKind::None && spec.renewal_cycles.is_none() {
        return Err(ProjectsError::forbidden("renewal_cycles_required"));
    }
    if let Some(project_id) = spec.project_id {
        let project = rows::get_project(tx, &ctx.entity_id(), &project_id)
            .await?
            .ok_or_else(|| ProjectsError::not_found("project", project_id))?;
        if project.lifecycle.is_terminal() {
            return Err(ProjectsError::forbidden(format!(
                "project_terminal:{}",
                project.lifecycle.as_str()
            )));
        }
    }
    let template = RecurTemplate {
        template_id: digest::template_identity(&inv.command_id),
        entity_id: ctx.entity_id(),
        book_id: spec.book_id,
        project_id: spec.project_id,
        party_id: spec.party_id,
        code,
        document_kind,
        generation_mode,
        currency: spec.currency.clone(),
        frequency,
        start_date: spec.start_date,
        end_date: spec.end_date,
        cycles_total: spec.cycles_total,
        renewal,
        renewal_cycles: spec.renewal_cycles,
        max_renewals: spec.max_renewals,
        renewals_used: 0,
        cancel_effective: None,
        cancelled_command_id: None,
        cancelled_at: None,
        next_period_start: spec.start_date,
        generated_count: 0,
        lifecycle: RecurTemplateLifecycle::Active,
        event_seq: 0,
        created_command_id: inv.command_id,
        created_at: None,
        updated_at: None,
        row_version: 1,
    };
    let mut template = rows::insert_template(tx, &template).await?;
    let detail = serde_json::json!({
        "code": template.code,
        "frequency": template.frequency.as_str(),
        "generation_mode": template.generation_mode.as_str(),
    });
    emit(
        tx,
        &mut template,
        RecurEventKind::Created,
        detail,
        &inv.command_id,
        digest::command_slot(&inv.command_id, "created"),
    )
    .await?;
    rows::update_template(tx, &template, 1).await
}

/// `projects.recurring.template.transition` — SUSPEND / RESUME /
/// COMPLETE (a suspended template still materializes PENDING rows but
/// generation refuses until resumed — missed occurrences stay visible).
pub async fn transition_template(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &TemplateTransitionSpec,
) -> Result<RecurTemplate, ProjectsError> {
    let mut t = rows::get_template_for_update(tx, &ctx.entity_id(), &spec.template_id)
        .await?
        .ok_or_else(|| ProjectsError::not_found("recur_template", spec.template_id))?;
    if t.row_version != spec.expected_version {
        return Err(ProjectsError::version_conflict(
            "recur_template",
            spec.template_id,
        ));
    }
    let (next, event) = match spec.transition.as_str() {
        "SUSPEND" => (RecurTemplateLifecycle::Suspended, RecurEventKind::Suspended),
        "RESUME" => (RecurTemplateLifecycle::Active, RecurEventKind::Resumed),
        "COMPLETE" => (RecurTemplateLifecycle::Completed, RecurEventKind::Completed),
        other => {
            return Err(ProjectsError::forbidden(format!(
                "transition_invalid:{other}"
            )))
        }
    };
    let legal = matches!(
        (t.lifecycle, next),
        (
            RecurTemplateLifecycle::Active,
            RecurTemplateLifecycle::Suspended
        ) | (
            RecurTemplateLifecycle::Suspended,
            RecurTemplateLifecycle::Active
        ) | (
            RecurTemplateLifecycle::Active | RecurTemplateLifecycle::Suspended,
            RecurTemplateLifecycle::Completed
        )
    );
    if !legal {
        return Err(ProjectsError::forbidden(format!(
            "template_transition:{}->{}",
            t.lifecycle.as_str(),
            next.as_str()
        )));
    }
    t.lifecycle = next;
    emit(
        tx,
        &mut t,
        event,
        serde_json::json!({"to": next.as_str()}),
        &inv.command_id,
        digest::command_slot(&inv.command_id, "transition"),
    )
    .await?;
    rows::update_template(tx, &t, spec.expected_version).await
}

/// `projects.recurring.template.version` — append a prospective spec
/// version effective at `effective_from` (never edits generated
/// history: occurrences pin `template_version_no` at generation).
pub async fn add_version(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &TemplateVersionSpec,
) -> Result<RecurTemplateVersion, ProjectsError> {
    let mut t = rows::get_template_for_update(tx, &ctx.entity_id(), &spec.template_id)
        .await?
        .ok_or_else(|| ProjectsError::not_found("recur_template", spec.template_id))?;
    if t.lifecycle.is_terminal() {
        return Err(ProjectsError::forbidden(format!(
            "template_terminal:{}",
            t.lifecycle.as_str()
        )));
    }
    let stored = with_line_total(&spec.spec)?;
    validate_template_spec(&stored)?;
    check_line_references(tx, &ctx.entity_id(), &stored).await?;
    let version_no = rows::next_template_version_no(tx, &spec.template_id).await?;
    let version = RecurTemplateVersion {
        template_version_id: digest::template_version_identity(&spec.template_id, version_no),
        entity_id: ctx.entity_id(),
        template_id: spec.template_id,
        version_no,
        effective_from: spec.effective_from,
        spec: stored,
        created_command_id: inv.command_id,
        created_at: None,
        row_version: 1,
    };
    let version = rows::insert_template_version(tx, &version).await?;
    emit(
        tx,
        &mut t,
        RecurEventKind::VersionAdded,
        serde_json::json!({
            "version_no": version_no,
            "effective_from": spec.effective_from.to_db_string(),
        }),
        &inv.command_id,
        digest::command_slot(&inv.command_id, "version"),
    )
    .await?;
    rows::update_template(tx, &t, t.row_version).await?;
    Ok(version)
}

fn line_text<'a>(line: &'a serde_json::Value, field: &str) -> Option<&'a str> {
    line.get(field)
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
}

/// A FIXED spec may give its lines and leave `amount` out: it is then what the
/// lines come to before tax, so no client has to add money up.
fn with_line_total(spec: &serde_json::Value) -> Result<serde_json::Value, ProjectsError> {
    let mut spec = spec.clone();
    let fixed = matches!(line_text(&spec, "kind"), None | Some("FIXED"));
    let has_amount = spec.get("amount").is_some_and(|a| !a.is_null());
    let Some(lines) = spec.get("lines").and_then(|l| l.as_array()) else {
        return Ok(spec);
    };
    if !fixed || has_amount {
        return Ok(spec);
    }
    let mut total = Decimal::ZERO;
    for (i, line) in lines.iter().enumerate() {
        let number = |field: &str, otherwise: Option<Decimal>| {
            line_text(line, field)
                .map(|raw| raw.parse::<Decimal>().ok())
                .unwrap_or(otherwise)
                .ok_or_else(|| {
                    ProjectsError::forbidden(format!("recurring_line_invalid:{i}:{field}"))
                })
        };
        let gross = number("quantity", None)?
            .checked_mul(number("unit_price", None)?)
            .ok_or_else(|| ProjectsError::forbidden("spec_amount_invalid"))?;
        let kept = Decimal::ONE_HUNDRED - number("discount_percent", Some(Decimal::ZERO))?;
        total += (gross * kept / Decimal::ONE_HUNDRED)
            .round_dp_with_strategy(4, rust_decimal::RoundingStrategy::MidpointNearestEven);
    }
    spec["amount"] = crate::render::format_money(&total).into();
    Ok(spec)
}

/// The item and account a line names must be this entity's, so a period never
/// fails to draft months later because of a typing mistake now.
async fn check_line_references(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    spec: &serde_json::Value,
) -> Result<(), ProjectsError> {
    let lines = spec.get("lines").and_then(|l| l.as_array());
    for (i, line) in lines.into_iter().flatten().enumerate() {
        for (field, sql) in [
            (
                "catalog_item_id",
                "SELECT 1 FROM catalog_items WHERE entity_id = $1::uuid \
                 AND catalog_item_id = $2::uuid AND status = 'ACTIVE'",
            ),
            (
                "account_id",
                // Accounts belong to the workspace; `$1` only keeps one shape.
                "SELECT 1 FROM chart_of_accounts WHERE $1::uuid IS NOT NULL \
                 AND id = $2::uuid AND is_active",
            ),
        ] {
            let Some(id) = line_text(line, field) else {
                continue;
            };
            let found = tx
                .query_one(Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    sql,
                    [entity_id.to_string().into(), id.into()],
                ))
                .await
                .map_err(ProjectsError::storage)?;
            if found.is_none() {
                return Err(ProjectsError::forbidden(format!(
                    "recurring_line_invalid:{i}:{field}"
                )));
            }
        }
    }
    Ok(())
}

/// Validate the spec JSONB vocabulary (serde-free hand parse).
pub fn validate_template_spec(spec: &serde_json::Value) -> Result<(), ProjectsError> {
    let kind = spec.get("kind").and_then(|v| v.as_str()).unwrap_or("FIXED");
    match kind {
        "FIXED" => {
            let amount = spec
                .get("amount")
                .and_then(|v| v.as_str())
                .ok_or_else(|| ProjectsError::forbidden("spec_amount_required"))?;
            let parsed: Decimal = amount
                .parse()
                .map_err(|_| ProjectsError::forbidden("spec_amount_invalid"))?;
            if parsed <= Decimal::ZERO {
                return Err(ProjectsError::forbidden("spec_amount_nonpositive"));
            }
        }
        "METERED" => {
            let unit_price = spec
                .get("unit_price")
                .and_then(|v| v.as_str())
                .ok_or_else(|| ProjectsError::forbidden("spec_unit_price_required"))?;
            let parsed: Decimal = unit_price
                .parse()
                .map_err(|_| ProjectsError::forbidden("spec_unit_price_invalid"))?;
            if parsed <= Decimal::ZERO {
                return Err(ProjectsError::forbidden("spec_unit_price_nonpositive"));
            }
        }
        other => return Err(ProjectsError::forbidden(format!("spec_kind:{other}"))),
    }
    if let Some(pct) = spec.get("escalation_pct") {
        let pct = pct
            .as_str()
            .ok_or_else(|| ProjectsError::forbidden("spec_escalation_invalid"))?;
        pct.parse::<Decimal>()
            .map_err(|_| ProjectsError::forbidden("spec_escalation_invalid"))?;
    }
    if let Some(lines) = spec.get("lines") {
        let lines = lines
            .as_array()
            .ok_or_else(|| ProjectsError::forbidden("spec_lines_invalid"))?;
        if lines.is_empty() {
            return Err(ProjectsError::forbidden("spec_lines_empty"));
        }
        for (i, line) in lines.iter().enumerate() {
            let invalid = |field: &str| {
                ProjectsError::forbidden(format!("recurring_line_invalid:{i}:{field}"))
            };
            for field in ["catalog_item_id", "account_id"] {
                if line_text(line, field).is_some_and(|raw| Uuid::parse_str(raw).is_err()) {
                    return Err(invalid(field));
                }
            }
            if let Some(raw) = line_text(line, "discount_percent") {
                let percent: Decimal = raw.parse().map_err(|_| invalid("discount_percent"))?;
                if percent.is_sign_negative() || percent > Decimal::ONE_HUNDRED {
                    return Err(invalid("discount_percent"));
                }
            }
            let up = line
                .get("unit_price")
                .and_then(|v| v.as_str())
                .ok_or_else(|| ProjectsError::forbidden("spec_line_unit_price"))?;
            up.parse::<Decimal>()
                .map_err(|_| ProjectsError::forbidden("spec_line_unit_price"))?;
            let qty = line
                .get("quantity")
                .and_then(|v| v.as_str())
                .ok_or_else(|| ProjectsError::forbidden("spec_line_quantity"))?;
            qty.parse::<Decimal>()
                .map_err(|_| ProjectsError::forbidden("spec_line_quantity"))?;
        }
    }
    Ok(())
}

/// `projects.recurring.template.cancel` — IMMEDIATE cancels now;
/// PERIOD_END sets `end_date` to the running period's boundary (the
/// last due occurrence still materializes, then the template
/// CANCELLS at the boundary).
pub async fn cancel_template(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &TemplateCancelSpec,
) -> Result<RecurTemplate, ProjectsError> {
    let mut t = rows::get_template_for_update(tx, &ctx.entity_id(), &spec.template_id)
        .await?
        .ok_or_else(|| ProjectsError::not_found("recur_template", spec.template_id))?;
    if t.row_version != spec.expected_version {
        return Err(ProjectsError::version_conflict(
            "recur_template",
            spec.template_id,
        ));
    }
    if t.lifecycle.is_terminal() {
        return Err(ProjectsError::forbidden(format!(
            "template_terminal:{}",
            t.lifecycle.as_str()
        )));
    }
    let effective = CancelEffective::parse(&spec.effective)
        .ok_or_else(|| ProjectsError::forbidden("cancel_effective_invalid"))?;
    match effective {
        CancelEffective::Immediate => {
            t.lifecycle = RecurTemplateLifecycle::Cancelled;
            // Nothing generates at/after the cancellation date.
            t.end_date = Some(spec.as_of);
        }
        CancelEffective::PeriodEnd => {
            // Ends at the boundary of the period containing `as_of` —
            // a due occurrence inside it still materializes, then the
            // template CANCELLs at the edge.
            let boundary = if spec.as_of.naive() > t.next_period_start.naive() {
                period_end(&t.next_period_start, t.frequency)
            } else {
                period_end(&spec.as_of, t.frequency)
            };
            t.end_date = Some(boundary);
        }
    }
    t.cancel_effective = Some(effective);
    t.cancelled_command_id = Some(inv.command_id);
    t.cancelled_at = Some(Utc::now());
    let end_date_s = t.end_date.map(|d| d.to_db_string());
    emit(
        tx,
        &mut t,
        RecurEventKind::Cancelled,
        serde_json::json!({
            "effective": effective.as_str(),
            "end_date": end_date_s,
        }),
        &inv.command_id,
        digest::command_slot(&inv.command_id, "cancelled"),
    )
    .await?;
    rows::update_template(tx, &t, spec.expected_version).await
}

/// `projects.recurring.template.renew` — MANUAL renewal: the operator
/// extends the term by `renewal_cycles` periods (bounded by
/// `max_renewals`); generation resumes past the boundary.
pub async fn renew_template(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &TemplateRenewSpec,
) -> Result<RecurTemplate, ProjectsError> {
    let mut t = rows::get_template_for_update(tx, &ctx.entity_id(), &spec.template_id)
        .await?
        .ok_or_else(|| ProjectsError::not_found("recur_template", spec.template_id))?;
    if t.row_version != spec.expected_version {
        return Err(ProjectsError::version_conflict(
            "recur_template",
            spec.template_id,
        ));
    }
    if t.renewal != RenewalKind::Manual {
        return Err(ProjectsError::forbidden(format!(
            "renewal_not_manual:{}",
            t.renewal.as_str()
        )));
    }
    if t.lifecycle.is_terminal() {
        return Err(ProjectsError::forbidden(format!(
            "template_terminal:{}",
            t.lifecycle.as_str()
        )));
    }
    let extension = t
        .renewal_cycles
        .ok_or_else(|| ProjectsError::forbidden("renewal_cycles_unset"))?;
    if let Some(max) = t.max_renewals {
        if t.renewals_used >= max {
            return Err(ProjectsError::forbidden("renewals_exhausted"));
        }
    }
    t.cycles_total = Some(t.cycles_total.unwrap_or(0) + extension);
    t.renewals_used += 1;
    t.lifecycle = RecurTemplateLifecycle::Active;
    let cycles_total = t.cycles_total;
    let renewals_used = t.renewals_used;
    emit(
        tx,
        &mut t,
        RecurEventKind::Renewed,
        serde_json::json!({
            "cycles_total": cycles_total,
            "renewals_used": renewals_used,
        }),
        &inv.command_id,
        digest::command_slot(&inv.command_id, "renewed"),
    )
    .await?;
    rows::update_template(tx, &t, spec.expected_version).await
}

/// `projects.recurring.usage.record` — metered usage for a period key,
/// dedupe-keyed so retries converge.
pub async fn record_usage(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &UsageRecordSpec,
) -> Result<RecurUsage, ProjectsError> {
    let t = rows::get_template(tx, &ctx.entity_id(), &spec.template_id)
        .await?
        .ok_or_else(|| ProjectsError::not_found("recur_template", spec.template_id))?;
    if t.lifecycle.is_terminal() {
        return Err(ProjectsError::forbidden(format!(
            "template_terminal:{}",
            t.lifecycle.as_str()
        )));
    }
    if spec.quantity <= Decimal::ZERO {
        return Err(ProjectsError::forbidden("usage_nonpositive"));
    }
    if spec.period_key.trim().is_empty() || spec.usage_key.trim().is_empty() {
        return Err(ProjectsError::forbidden("usage_key_invalid"));
    }
    let usage = RecurUsage {
        usage_id: digest::usage_identity(&spec.template_id, &spec.period_key, &spec.usage_key),
        entity_id: ctx.entity_id(),
        template_id: spec.template_id,
        period_key: spec.period_key.clone(),
        usage_key: spec.usage_key.clone(),
        quantity: spec.quantity,
        uom_code: spec.uom_code.clone(),
        memo: spec.memo.clone(),
        created_command_id: inv.command_id,
    };
    let (usage, inserted) = rows::insert_usage(tx, &usage).await?;
    if !inserted {
        return Err(ProjectsError::idempotency_conflict(
            "proj_recur_usage",
            format!("{}:{}", spec.period_key, spec.usage_key),
        ));
    }
    Ok(usage)
}

// ---------------------------------------------------------------------------
// Scan + materialize
// ---------------------------------------------------------------------------

/// The scan outcome for one run.
pub struct ScanOutcome {
    /// Templates visited (due `next_period_start ≤ as_of`).
    pub templates_scanned: i64,
    /// Fresh occurrence rows written (dedupe-hit rows don't count).
    pub occurrences_materialized: i64,
    /// Fresh generation jobs enqueued.
    pub jobs_enqueued: i64,
}

/// `projects.recurring.scan` — for every ACTIVE template with a due
/// `next_period_start ≤ as_of`: materialize each period's occurrence
/// row (dedupe-keyed), advance the cursor, and enqueue a generation
/// job per occurrence. Term/renewal/cancel boundaries are handled
/// here — never by retro-rewriting generated history.
pub async fn scan(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &RecurringScanSpec,
) -> Result<ScanOutcome, ProjectsError> {
    let mut outcome = ScanOutcome {
        templates_scanned: 0,
        occurrences_materialized: 0,
        jobs_enqueued: 0,
    };
    let templates = rows::due_templates(tx, &ctx.entity_id(), &spec.as_of).await?;
    for stub in templates {
        let mut t = rows::get_template_for_update(tx, &ctx.entity_id(), &stub.template_id)
            .await?
            .ok_or_else(|| ProjectsError::dependency("template_reread"))?;
        if t.lifecycle != RecurTemplateLifecycle::Active {
            continue;
        }
        let tid = t.template_id;
        outcome.templates_scanned += 1;
        let mut index_cursor = rows::materialized_count(tx, &t.template_id).await?;
        loop {
            let period_start = t.next_period_start;
            if period_start.naive() > spec.as_of.naive() {
                break;
            }
            if let Some(end) = &t.end_date {
                if period_start.naive() > end.naive() {
                    // PERIOD_END cancellation runs out here; otherwise a
                    // natural end-of-term.
                    t.lifecycle = if t.cancel_effective == Some(CancelEffective::PeriodEnd) {
                        RecurTemplateLifecycle::Cancelled
                    } else {
                        RecurTemplateLifecycle::Completed
                    };
                    let term_event = match t.lifecycle {
                        RecurTemplateLifecycle::Cancelled => RecurEventKind::Cancelled,
                        _ => RecurEventKind::Completed,
                    };
                    let end_s = end.to_db_string();
                    emit(
                        tx,
                        &mut t,
                        term_event,
                        serde_json::json!({
                            "end_date": end_s,
                        }),
                        &inv.command_id,
                        digest::command_slot(&inv.command_id, &format!("term-end:{}", tid)),
                    )
                    .await?;
                    break;
                }
            }
            if let Some(cycles) = t.cycles_total {
                if index_cursor >= cycles {
                    // Term boundary — renewal policy decides.
                    match t.renewal {
                        RenewalKind::None => {
                            t.lifecycle = RecurTemplateLifecycle::Completed;
                            emit(
                                tx,
                                &mut t,
                                RecurEventKind::Completed,
                                serde_json::json!({"cycles_total": cycles}),
                                &inv.command_id,
                                digest::command_slot(
                                    &inv.command_id,
                                    &format!("completed:{}", tid),
                                ),
                            )
                            .await?;
                        }
                        RenewalKind::Auto => {
                            let ext = t.renewal_cycles.unwrap_or(0);
                            let allowed =
                                t.max_renewals.map(|m| t.renewals_used < m).unwrap_or(true);
                            if ext > 0 && allowed {
                                t.cycles_total = Some(cycles + ext);
                                t.renewals_used += 1;
                                let detail = serde_json::json!({
                                    "kind": "AUTO",
                                    "cycles_total": t.cycles_total,
                                    "renewals_used": t.renewals_used,
                                });
                                emit(
                                    tx,
                                    &mut t,
                                    RecurEventKind::Renewed,
                                    detail,
                                    &inv.command_id,
                                    digest::command_slot(
                                        &inv.command_id,
                                        &format!("auto-renewed:{}", tid),
                                    ),
                                )
                                .await?;
                                continue;
                            }
                            t.lifecycle = RecurTemplateLifecycle::Completed;
                            emit(
                                tx,
                                &mut t,
                                RecurEventKind::Completed,
                                serde_json::json!({"renewals_exhausted": true}),
                                &inv.command_id,
                                digest::command_slot(
                                    &inv.command_id,
                                    &format!("completed-exhausted:{}", tid),
                                ),
                            )
                            .await?;
                        }
                        RenewalKind::Manual => {
                            // Park generation until `renew` — the
                            // boundary stays materialized-free and the
                            // WorkItem makes the block visible.
                            t.lifecycle = RecurTemplateLifecycle::Suspended;
                            workitem::create(
                                tx,
                                ctx,
                                &NewWorkItem {
                                    item_type: "projects.renewal_blocked".to_string(),
                                    book_id: Some(t.book_id),
                                    source_kind: Some(SOURCE_KIND.to_string()),
                                    source_id: Some(t.template_id.to_string()),
                                    source_version: Some(t.row_version),
                                    title_key: "projects.recurring.renewal_blocked".to_string(),
                                    safe_parameters: serde_json::json!({
                                        "template_id": t.template_id.to_string(),
                                        "code": t.code,
                                        "cycles_total": t.cycles_total,
                                    }),
                                    reason_code: Some("RENEWAL_BLOCKED".to_string()),
                                    priority: 40,
                                    due_at: None,
                                    queue: "projects".to_string(),
                                    available_actions: serde_json::json!(["renew", "cancel"]),
                                    blocked_reasons: serde_json::json!([]),
                                    evidence_refs: serde_json::json!([]),
                                    required: false,
                                    dedupe_key: digest::renewal_key(
                                        &t.template_id,
                                        t.renewals_used,
                                    ),
                                },
                            )
                            .await
                            .map_err(ProjectsError::from)?;
                            emit(
                                tx,
                                &mut t,
                                RecurEventKind::RenewalBlocked,
                                serde_json::json!({"cycles_total": cycles}),
                                &inv.command_id,
                                digest::command_slot(
                                    &inv.command_id,
                                    &format!("renewal-blocked:{}", tid),
                                ),
                            )
                            .await?;
                        }
                    }
                    break;
                }
            }
            let key = occurrence_key(&period_start);
            let occurrence = RecurOccurrence {
                occurrence_id: digest::occurrence_identity(&t.template_id, &key),
                entity_id: ctx.entity_id(),
                template_id: t.template_id,
                occurrence_key: key.clone(),
                period_start,
                period_end: period_end(&period_start, t.frequency),
                occurrence_index: index_cursor,
                template_version_no: None,
                state: OccurrenceState::Pending,
                draft_header_id: None,
                approval_id: None,
                expected_amount: None,
                currency: None,
                job_id: None,
                failure_reason: None,
                generated_command_id: None,
                generated_at: None,
                created_command_id: inv.command_id,
                created_at: None,
                updated_at: None,
                row_version: 1,
            };
            let (occ, inserted) = rows::insert_occurrence(tx, &occurrence).await?;
            if inserted {
                index_cursor += 1;
                outcome.occurrences_materialized += 1;
                emit(
                    tx,
                    &mut t,
                    RecurEventKind::OccurrenceMaterialized,
                    serde_json::json!({
                        "occurrence_key": key,
                        "occurrence_id": occ.occurrence_id.to_string(),
                        "occurrence_index": occ.occurrence_index,
                    }),
                    &inv.command_id,
                    digest::command_slot(
                        &inv.command_id,
                        &format!("materialized:{}", occ.occurrence_id),
                    ),
                )
                .await?;
            } else {
                // Converged row: keep the index cursor at least past it.
                index_cursor = index_cursor.max(occ.occurrence_index + 1);
            }
            if matches!(
                occ.state,
                OccurrenceState::Pending | OccurrenceState::Failed
            ) {
                let dedupe_key = digest::generation_job_key(&t.template_id, &key);
                let job = NewJob {
                    handler: GENERATE_HANDLER.to_string(),
                    handler_version: GENERATE_HANDLER_VERSION,
                    dedupe_key,
                    input: serde_json::json!({
                        "template_id": t.template_id.to_string(),
                        "occurrence_id": occ.occurrence_id.to_string(),
                        "occurrence_key": key,
                    }),
                    entity_id: ctx.entity_id(),
                    book_id: Some(t.book_id),
                    command_id: Some(inv.command_id),
                    effect_id: None,
                    due_at: None,
                    max_attempts: 8,
                    correlation_id: ctx.correlation_id().map(|s| s.to_string()),
                    causation_id: ctx.causation_id().map(|s| s.to_string()),
                };
                let enq = queue::enqueue(tx, &ctx.tenant_id(), &job)
                    .await
                    .map_err(ProjectsError::from)?;
                if !enq.deduplicated {
                    outcome.jobs_enqueued += 1;
                }
                if occ.job_id != Some(enq.job_id) {
                    rows::attach_occurrence_job(
                        tx,
                        &occ.occurrence_id,
                        &enq.job_id,
                        occ.row_version,
                    )
                    .await?;
                }
            }
            // Advance the cursor past this materialized period.
            t.next_period_start = advance(&period_start, t.frequency);
        }
        let expected = t.row_version;
        rows::update_template(tx, &t, expected).await?;
    }
    Ok(outcome)
}

// ---------------------------------------------------------------------------
// Generate — the occurrence worker path
// ---------------------------------------------------------------------------

/// The generation outcome.
pub struct GenerateOutcome {
    /// The occurrence after generation (or the converged row).
    pub occurrence: RecurOccurrence,
    /// `true` when the occurrence was already GENERATED (dedupe hit).
    pub converged: bool,
}

/// Generate one occurrence — called both by the
/// `projects.recurring.generate` command (manual/repair) and by
/// `RecurringGenerateHandler` inside the durable job. Safe under retry:
/// GENERATED rows return immediately; the draft identity is
/// deterministic per occurrence so a retried worker lands on the same
/// draft (and the jobs dedupe_key stops a second job run cold).
pub async fn generate_occurrence(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    occurrence_id: &Uuid,
) -> Result<GenerateOutcome, ProjectsError> {
    let mut occ = rows::get_occurrence_for_update(tx, &ctx.entity_id(), occurrence_id)
        .await?
        .ok_or_else(|| ProjectsError::not_found("occurrence", occurrence_id))?;
    if occ.state == OccurrenceState::Generated {
        return Ok(GenerateOutcome {
            occurrence: occ,
            converged: true,
        });
    }
    if occ.state == OccurrenceState::Skipped {
        return Err(ProjectsError::forbidden("occurrence_skipped"));
    }
    let mut t = rows::get_template_for_update(tx, &ctx.entity_id(), &occ.template_id)
        .await?
        .ok_or_else(|| ProjectsError::not_found("recur_template", occ.template_id))?;
    if t.lifecycle == RecurTemplateLifecycle::Cancelled {
        rows::update_occurrence_state(
            tx,
            &occ,
            OccurrenceState::Skipped,
            Some("template_cancelled".to_string()),
            occ.row_version,
        )
        .await?;
        return Err(ProjectsError::forbidden("template_cancelled"));
    }
    if t.lifecycle == RecurTemplateLifecycle::Suspended {
        return Err(ProjectsError::forbidden("template_suspended"));
    }
    // Resolve the template version effective at THIS period start —
    // prospective versioning: later spec versions never touch this
    // occurrence's generation.
    let version = rows::version_at(tx, &occ.template_id, &occ.period_start)
        .await?
        .ok_or_else(|| {
            ProjectsError::forbidden(format!("template_version_none:{}", occ.occurrence_key))
        })?;
    let amount = expected_amount(tx, &t, &occ, &version).await?;
    let document_kind = match t.document_kind {
        RecurDocumentKind::Invoice => DocumentKind::Invoice,
        RecurDocumentKind::Bill => DocumentKind::Bill,
    };
    let mut draft_header_id: Option<Uuid> = None;
    let mut approval_id: Option<Uuid> = None;
    match t.generation_mode {
        GenerationMode::Draft => {
            let header =
                create_occurrence_draft(tx, ctx, inv, &t, &occ, &version, amount, document_kind)
                    .await?;
            draft_header_id = Some(header.header_id);
        }
        GenerationMode::ApprovalIntent => {
            let outcome =
                create_occurrence_approval(tx, ctx, &t, &occ, amount, document_kind).await?;
            approval_id = Some(outcome.approval.approval_id);
        }
    }
    occ.state = OccurrenceState::Generated;
    occ.draft_header_id = draft_header_id;
    occ.approval_id = approval_id;
    occ.template_version_no = Some(version.version_no);
    occ.expected_amount = Some(amount);
    occ.currency = Some(t.currency.clone());
    occ.generated_command_id = Some(inv.command_id);
    occ.generated_at = Some(Utc::now());
    let occ = rows::mark_occurrence_generated(tx, &occ, occ.row_version).await?;
    t.generated_count += 1;
    emit(
        tx,
        &mut t,
        RecurEventKind::OccurrenceGenerated,
        serde_json::json!({
            "occurrence_key": occ.occurrence_key,
            "occurrence_id": occ.occurrence_id.to_string(),
            "template_version_no": version.version_no,
            "expected_amount": crate::render::format_money(&amount),
            "draft_header_id": draft_header_id.map(|v| v.to_string()),
            "approval_id": approval_id.map(|v| v.to_string()),
        }),
        &inv.command_id,
        digest::command_slot(&inv.command_id, &format!("generated:{}", occ.occurrence_id)),
    )
    .await?;
    rows::update_template(tx, &t, t.row_version).await?;
    Ok(GenerateOutcome {
        occurrence: occ,
        converged: false,
    })
}

/// The expected period amount — FIXED: `spec.amount` × proration ×
/// escalation; METERED: Σ usage(period_key) × `spec.unit_price`.
/// Escalation steps at renewal boundaries: `floor(index / cycles)`.
pub async fn expected_amount(
    tx: &DatabaseTransaction,
    t: &RecurTemplate,
    occ: &RecurOccurrence,
    version: &RecurTemplateVersion,
) -> Result<Decimal, ProjectsError> {
    let spec = &version.spec;
    let kind = spec.get("kind").and_then(|v| v.as_str()).unwrap_or("FIXED");
    let base: Decimal = match kind {
        "FIXED" => spec
            .get("amount")
            .and_then(|v| v.as_str())
            .and_then(|s| s.parse().ok())
            .ok_or_else(|| ProjectsError::dependency("spec_amount"))?,
        "METERED" => {
            let unit: Decimal = spec
                .get("unit_price")
                .and_then(|v| v.as_str())
                .and_then(|s| s.parse().ok())
                .ok_or_else(|| ProjectsError::dependency("spec_unit_price"))?;
            let qty = rows::usage_total(tx, &t.template_id, &occ.occurrence_key).await?;
            return Ok((qty * unit).round_dp(4));
        }
        other => return Err(ProjectsError::forbidden(format!("spec_kind:{other}"))),
    };
    let mut amount = base;
    if spec
        .get("prorate_partial")
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
    {
        let period_days = (occ.period_end.naive() - occ.period_start.naive()).num_days() + 1;
        let active = active_days(&occ.period_start, &occ.period_end, t);
        amount = amount * Decimal::from(active) / Decimal::from(period_days);
    }
    if let Some(pct) = spec.get("escalation_pct").and_then(|v| v.as_str()) {
        let pct: Decimal = pct
            .parse()
            .map_err(|_| ProjectsError::dependency("spec_escalation"))?;
        if let Some(cycles) = t.cycles_total {
            if cycles > 0 {
                let renewals_elapsed = occ.occurrence_index / cycles;
                for _ in 0..renewals_elapsed {
                    amount *= Decimal::ONE + pct;
                }
            }
        }
    }
    Ok(amount.round_dp(4))
}

/// Create the occurrence's draft — one deterministic draft per
/// occurrence via the fabricated child Invocation's
/// `idempotency_key = projects.recurring.draft:{occurrence_id}`.
#[allow(clippy::too_many_arguments)]
async fn create_occurrence_draft(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    t: &RecurTemplate,
    occ: &RecurOccurrence,
    version: &RecurTemplateVersion,
    amount: Decimal,
    kind: DocumentKind,
) -> Result<DocumentHeader, ProjectsError> {
    let child_command_id = digest::command_slot(&inv.command_id, "recur-draft");
    let idem = digest::occurrence_draft_key(&occ.occurrence_id);
    // A template line's code is read only under a determining registration;
    // without one the occurrence is drafted exactly as before this phase,
    // whatever a stored spec holds (requirement 1.2).
    let engaged = draft_tax::is_engaged(tx, ctx.entity_id())
        .await
        .map_err(ProjectsError::from)?;
    let spec_lines = version
        .spec
        .get("lines")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let lines: Vec<DraftLineSpec> = if spec_lines.is_empty() {
        vec![DraftLineSpec {
            catalog_item_id: None,
            description: format!("{} — {} ({})", t.code, occ.occurrence_key, kind.as_str()),
            quantity: "1".to_string(),
            unit_price: crate::render::format_money(&amount),
            uom_code: Some("EA".to_string()),
            discount_percent: None,
            tax_code: None,
            tax_mode: None,
            account_id: None,
            dimension_set_id: None,
            source_line_ref: None,
            tax: Default::default(),
        }]
    } else {
        spec_lines
            .iter()
            // Specs stored before lines carried an item, account or discount
            // simply lack those keys and draft as they always did.
            .map(|l| DraftLineSpec {
                catalog_item_id: line_text(l, "catalog_item_id")
                    .and_then(|raw| Uuid::parse_str(raw).ok()),
                description: l
                    .get("description")
                    .and_then(|v| v.as_str())
                    .unwrap_or(&t.code)
                    .to_string(),
                quantity: l
                    .get("quantity")
                    .and_then(|v| v.as_str())
                    .unwrap_or("1")
                    .to_string(),
                unit_price: l
                    .get("unit_price")
                    .and_then(|v| v.as_str())
                    .unwrap_or("0")
                    .to_string(),
                uom_code: l
                    .get("uom_code")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string()),
                discount_percent: line_text(l, "discount_percent").map(str::to_string),
                tax_code: l
                    .get("tax_code")
                    .and_then(|v| v.as_str())
                    .filter(|_| engaged)
                    .map(|s| s.to_string()),
                tax_mode: None,
                account_id: line_text(l, "account_id").and_then(|raw| Uuid::parse_str(raw).ok()),
                dimension_set_id: None,
                source_line_ref: None,
                // A template line's own code is kept under a label naming the
                // template, so determination never refuses the occurrence
                // for want of a reason (requirement 2.11.2).
                tax: LineTaxIntent {
                    carry: Some(TaxCarry::Source {
                        label: format!(
                            "Kept from recurring template {} version {}",
                            t.code, version.version_no
                        ),
                    }),
                    ..Default::default()
                },
            })
            .collect()
    };
    let payload = serde_json::json!({
        "occurrence_id": occ.occurrence_id.to_string(),
        "occurrence_key": occ.occurrence_key,
        "kind": kind.as_str(),
        "party_id": t.party_id.to_string(),
        "currency": t.currency,
        "amount": crate::render::format_money(&amount),
    });
    let child_inv = Invocation {
        context: ctx.clone(),
        envelope: CommandEnvelope {
            command_type: "projects.recurring.draft".to_string(),
            contract_version: 1,
            idempotency_key: idem,
            entity_id: ctx.entity_id(),
            book_id: Some(t.book_id),
            target: None,
            payload: payload.clone(),
            source_refs: vec![],
            correlation_id: ctx.correlation_id().map(|s| s.to_string()),
            causation_id: ctx.causation_id().map(|s| s.to_string()),
            approval_id: None,
            policy_revision: None,
            claim_id: None,
            // Nothing here posts to the ledger — drafts only.
            posting: None,
        },
        command_id: child_command_id,
        payload_digest: String::new(),
        claim: None,
    };
    drafts::create_draft(
        tx,
        ctx,
        &child_inv,
        &DraftSpec {
            kind,
            party_id: t.party_id,
            book_id: t.book_id,
            series_id: None,
            currency: t.currency.clone(),
            payment_terms_id: None,
            due_date: Some(occ.period_end),
            original_header_id: None,
            independent_credit_reason: None,
            doc_discount_percent: None,
            doc_discount_amount: None,
            memo: format!(
                "Recurring {} {} {}",
                t.code,
                kind.as_str(),
                occ.occurrence_key
            ),
            // Job-generated — `ASYNC` is the substrate channel vocab.
            source_channel: "ASYNC".to_string(),
            lines,
            tax: Default::default(),
        },
    )
    .await
    .map_err(ProjectsError::from)
}

/// Create the occurrence's bound approval intent (P10) — the draft
/// remains an approval-gated intent, not a posting.
async fn create_occurrence_approval(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    t: &RecurTemplate,
    occ: &RecurOccurrence,
    amount: Decimal,
    kind: DocumentKind,
) -> Result<approval::RequestOutcome, ProjectsError> {
    let payload = serde_json::json!({
        "occurrence_id": occ.occurrence_id.to_string(),
        "occurrence_key": occ.occurrence_key,
        "kind": kind.as_str(),
        "party_id": t.party_id.to_string(),
        "currency": t.currency,
        "amount": crate::render::format_money(&amount),
    });
    let no_refs = serde_json::json!([]);
    let bound_digest = payload_digest(&PayloadView {
        command_type: "projects.recurring.issue",
        contract_version: 1,
        entity_id: &ctx.entity_id(),
        book_id: Some(&t.book_id),
        target: None,
        source_refs: &no_refs,
        approval_id: None,
        policy_revision: None,
        payload: &payload,
    });
    approval::request(
        tx,
        ctx,
        &NewApproval {
            operation: "projects.recurring.issue".to_string(),
            contract_version: 1,
            bound_digest,
            source_kind: Some(SOURCE_KIND.to_string()),
            source_id: Some(occ.occurrence_id.to_string()),
            source_version: Some(occ.row_version),
            amount: Some(crate::render::format_money(&amount)),
            currency: Some(t.currency.clone()),
            beneficiary_id: None,
            beneficiary_revision: None,
            policy_versions: serde_json::json!({}),
            approver_spec: serde_json::json!({
                "kind": "capability",
                "capability": "bill:approve",
                "quorum": 1
            }),
            ttl_secs: None,
            impact_preview: serde_json::json!({
                "template_id": t.template_id.to_string(),
                "occurrence_key": occ.occurrence_key,
                "document_kind": kind.as_str(),
                "expected_amount": crate::render::format_money(&amount),
            }),
            proposal_ref: None,
            request_nonce: 1,
            create_work_item: true,
            book_id: Some(t.book_id),
        },
    )
    .await
    .map_err(ProjectsError::from)
}

/// `projects.recurring.generate` — manual generate of a due occurrence
/// (same tx-level path the job handler calls).
pub async fn generate_command(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &OccurrenceGenerateSpec,
) -> Result<GenerateOutcome, ProjectsError> {
    // occurrence_key selects one occurrence; `None` takes the oldest
    // still-pending occurrence on the template.
    let occ = match &spec.occurrence_key {
        Some(key) => rows::get_occurrence_by_key(tx, &ctx.entity_id(), &spec.template_id, key)
            .await?
            .ok_or_else(|| ProjectsError::not_found("occurrence", spec.template_id))?,
        None => rows::pending_occurrences(tx, &ctx.entity_id(), &spec.template_id)
            .await?
            .into_iter()
            .next()
            .ok_or_else(|| ProjectsError::not_found("occurrence", spec.template_id))?,
    };
    generate_occurrence(tx, ctx, inv, &occ.occurrence_id).await
}

/// `projects.recurring.repair` — a FAILED occurrence goes back to
/// PENDING and re-enqueues its generation job (retried = safe).
pub async fn repair_occurrence(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &OccurrenceRepairSpec,
) -> Result<RecurOccurrence, ProjectsError> {
    let stub = rows::get_occurrence_by_key(
        tx,
        &ctx.entity_id(),
        &spec.template_id,
        &spec.occurrence_key,
    )
    .await?
    .ok_or_else(|| ProjectsError::not_found("occurrence", spec.template_id))?;
    let occ = rows::get_occurrence_for_update(tx, &ctx.entity_id(), &stub.occurrence_id)
        .await?
        .ok_or_else(|| ProjectsError::not_found("occurrence", stub.occurrence_id))?;
    if occ.state != OccurrenceState::Failed {
        return Err(ProjectsError::forbidden(format!(
            "occurrence_not_failed:{}",
            occ.state.as_str()
        )));
    }
    let mut t = rows::get_template(tx, &ctx.entity_id(), &occ.template_id)
        .await?
        .ok_or_else(|| ProjectsError::not_found("recur_template", occ.template_id))?;
    let occ =
        rows::update_occurrence_state(tx, &occ, OccurrenceState::Pending, None, occ.row_version)
            .await?;
    let job = NewJob {
        handler: GENERATE_HANDLER.to_string(),
        handler_version: GENERATE_HANDLER_VERSION,
        dedupe_key: digest::generation_job_key(&occ.template_id, &occ.occurrence_key),
        input: serde_json::json!({
            "template_id": occ.template_id.to_string(),
            "occurrence_id": occ.occurrence_id.to_string(),
            "occurrence_key": occ.occurrence_key,
        }),
        entity_id: ctx.entity_id(),
        book_id: Some(t.book_id),
        command_id: Some(inv.command_id),
        effect_id: None,
        due_at: None,
        max_attempts: 8,
        correlation_id: ctx.correlation_id().map(|s| s.to_string()),
        causation_id: ctx.causation_id().map(|s| s.to_string()),
    };
    let enq = queue::enqueue(tx, &ctx.tenant_id(), &job)
        .await
        .map_err(ProjectsError::from)?;
    rows::attach_occurrence_job(tx, &occ.occurrence_id, &enq.job_id, occ.row_version).await?;
    emit(
        tx,
        &mut t,
        RecurEventKind::OccurrenceRepaired,
        serde_json::json!({
            "occurrence_key": occ.occurrence_key,
            "occurrence_id": occ.occurrence_id.to_string(),
        }),
        &inv.command_id,
        digest::command_slot(&inv.command_id, &format!("repaired:{}", occ.occurrence_id)),
    )
    .await?;
    rows::update_template(tx, &t, t.row_version).await?;
    Ok(occ)
}

/// `projects.recurring.fail` — mark a generation attempt FAILED
/// (called by the job handler on an unrecoverable error path).
pub async fn fail_occurrence(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    occurrence_id: &Uuid,
    reason: &str,
) -> Result<RecurOccurrence, ProjectsError> {
    let occ = rows::get_occurrence_for_update(tx, &ctx.entity_id(), occurrence_id)
        .await?
        .ok_or_else(|| ProjectsError::not_found("occurrence", occurrence_id))?;
    if occ.state == OccurrenceState::Generated {
        return Ok(occ);
    }
    let mut t = rows::get_template(tx, &ctx.entity_id(), &occ.template_id)
        .await?
        .ok_or_else(|| ProjectsError::not_found("recur_template", occ.template_id))?;
    let occ = rows::update_occurrence_state(
        tx,
        &occ,
        OccurrenceState::Failed,
        Some(reason.to_string()),
        occ.row_version,
    )
    .await?;
    emit(
        tx,
        &mut t,
        RecurEventKind::OccurrenceFailed,
        serde_json::json!({
            "occurrence_key": occ.occurrence_key,
            "reason": reason,
        }),
        &occ.created_command_id,
        digest::command_slot(
            &occ.created_command_id,
            &format!("failed:{}:{}", occ.occurrence_id, occ.row_version),
        ),
    )
    .await?;
    rows::update_template(tx, &t, t.row_version).await?;
    Ok(occ)
}
