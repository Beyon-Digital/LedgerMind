//! The reads of a return. Each takes the registration it is about, runs inside
//! the caller's read-only transaction and returns money as decimal text only.

use std::collections::BTreeMap;

use chrono::NaiveDate;
use sea_orm::DatabaseTransaction;
use serde_json::{json, Value};
use uuid::Uuid;

use super::books::{load, Which};
use super::calendar;
use super::classify::{classify, Classified};
use super::prepare::{build, fingerprint, load_inputs, stored, Version};
use super::reconcile::counts;
use super::review::{self, Review};
use super::rules::due_date;
use super::statement;
use super::values::{DocKind, Severity};
use super::{registration, Frequency, Registration, ReturnForm, TaxPeriod};
use crate::finance::commands::CommandError;
use crate::tax::gst::valid_gstin;

/// The most documents one read returns.
pub const PAGE_MAX: usize = 500;

/// Which part of a long list to return.
#[derive(Debug, Clone, Copy)]
pub struct Page {
    pub offset: usize,
    pub limit: usize,
}

impl Page {
    pub fn of<T: Clone>(&self, all: &[T]) -> Vec<T> {
        all.iter()
            .skip(self.offset)
            .take(self.limit.min(PAGE_MAX))
            .cloned()
            .collect()
    }
}

/// The kinds of document a form reads.
pub fn kinds_of(form: ReturnForm) -> Vec<DocKind> {
    let mut kinds = DocKind::OUTWARD.to_vec();
    if form == ReturnForm::Gstr3b {
        kinds.extend(DocKind::INWARD);
    }
    kinds
}

/// How many exceptions of each severity there are.
pub fn exception_counts(list: &[super::values::Exception]) -> Value {
    let blocking = list
        .iter()
        .filter(|e| e.severity == Severity::Blocking)
        .count();
    json!({ "blocking": blocking, "warnings": list.len() - blocking })
}

fn preview_json(
    own: &Registration,
    form: ReturnForm,
    period: &TaxPeriod,
    found: &Classified,
    page: Page,
) -> Value {
    json!({
        "registration_id": own.id.to_string(),
        "gstin": own.gstin,
        "form": form.as_str(),
        "period": period.label(),
        "period_start": period.start_text(),
        "period_months": period.months(),
        "sections": found.sections,
        "table_3b": found.table_3b,
        "hsn": found.hsn,
        "series": found.series,
        "document_count": found.documents.len(),
        "documents": page.of(&found.documents),
        "exceptions": page.of(&found.exceptions),
        "exception_counts": exception_counts(&found.exceptions),
        // A preview is worked out on the spot and is never what was filed.
        "stored": false,
    })
}

/// What the books give a return right now, without keeping it.
pub async fn preview(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    registration_id: &Uuid,
    form: ReturnForm,
    period: TaxPeriod,
    page: Page,
) -> Result<Value, CommandError> {
    let own = registration(tx, registration_id).await?;
    let docs = load(tx, entity_id, &own, &kinds_of(form), &Which::In(period)).await?;
    let found = classify(form, &own, &docs, &BTreeMap::new());
    Ok(preview_json(&own, form, &period, &found, page))
}

/// What depends on today and on the books as they are now. It is worked out on
/// every read and never kept (requirements 4.3, 4.6 and 4.8).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conditions {
    pub period_ended: bool,
    pub due_on: Option<NaiveDate>,
    pub due_date_passed: bool,
    /// The books changed after the version was prepared.
    pub stale: bool,
    /// No newer version exists.
    pub latest: bool,
    /// The active pack knows this return.
    pub can_prepare: bool,
}

impl Conditions {
    fn to_json(&self) -> Value {
        json!({
            "period_ended": self.period_ended,
            "due_on": self.due_on.map(|d| d.to_string()),
            "due_date_passed": self.due_date_passed,
            "stale": self.stale,
            "latest": self.latest,
        })
    }
}

/// Why a version cannot be exported yet, in the order a person would deal with
/// it; empty when it can (requirement 4.6).
pub fn not_ready(version: &Version, review: &Review, now: &Conditions) -> Vec<&'static str> {
    let checks = [
        (valid_gstin(&version.payload.gstin), "gstin_invalid"),
        (now.can_prepare, "return_rules_missing"),
        (now.period_ended, "period_not_ended"),
        (now.latest, "not_the_latest_version"),
        (!now.stale, "stale"),
        (review.decisions.sales_complete, "sales_not_confirmed"),
        (
            review.decisions.purchases_complete,
            "purchases_not_confirmed",
        ),
        (!version.payload.is_blocked(), "blocking_exceptions"),
    ];
    checks
        .into_iter()
        .filter(|(passed, _)| !passed)
        .map(|(_, reason)| reason)
        .collect()
}

/// A version with the state of the world around it.
pub struct Current {
    pub own: Registration,
    pub version: Version,
    pub review: Review,
    pub conditions: Conditions,
}

impl Current {
    pub fn not_ready(&self) -> Vec<&'static str> {
        not_ready(&self.version, &self.review, &self.conditions)
    }
}

fn frequency_of(period: &TaxPeriod) -> Frequency {
    if period.months() == 1 {
        Frequency::Monthly
    } else {
        Frequency::Quarterly
    }
}

/// Read a version and judge it against the books and the date as they are now.
#[allow(clippy::too_many_arguments)]
pub async fn current(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    own: Registration,
    form: ReturnForm,
    period: TaxPeriod,
    version: Option<i32>,
    today: NaiveDate,
) -> Result<Option<Current>, CommandError> {
    let Some(found) = stored(tx, entity_id, &own.id, form, &period, version).await? else {
        return Ok(None);
    };
    let latest = match version {
        None => true,
        Some(v) => stored(tx, entity_id, &own.id, form, &period, None)
            .await?
            .is_some_and(|l| l.version == v),
    };
    let review = review::latest(tx, entity_id, &own.id, &period).await?;
    let inputs = load_inputs(tx, entity_id, &own, form, period, &review).await?;
    let rules = calendar::active_rules(tx, entity_id).await?;
    let due_on = due_date(
        &rules,
        form.as_str(),
        frequency_of(&period).as_str(),
        period.end(),
        own.state(),
    );
    let conditions = Conditions {
        period_ended: today > period.end(),
        due_on,
        due_date_passed: due_on.is_some_and(|d| today > d),
        stale: fingerprint(&inputs)? != found.books_fingerprint,
        latest,
        can_prepare: !rules.is_empty(),
    };
    Ok(Some(Current {
        own,
        version: found,
        review,
        conditions,
    }))
}

fn review_json(review: &Review) -> Value {
    json!({ "version": review.version, "decisions": review.decisions })
}

/// One return: the version asked for (the latest when none is), whether the
/// books moved since, what a person decided, and what still stops the export.
#[allow(clippy::too_many_arguments)]
pub async fn detail(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    registration_id: &Uuid,
    form: ReturnForm,
    period: TaxPeriod,
    version: Option<i32>,
    page: Page,
    today: NaiveDate,
) -> Result<Value, CommandError> {
    let own = registration(tx, registration_id).await?;
    let head = json!({
        "registration_id": own.id.to_string(),
        "gstin": own.gstin,
        "form": form.as_str(),
        "period": period.label(),
        "period_start": period.start_text(),
        "period_months": period.months(),
        // Nothing here is ever sent to the portal.
        "filing_available": false,
        "ready_to_file": false,
    });
    let mut out = head;
    let Some(now) = current(tx, entity_id, own.clone(), form, period, version, today).await? else {
        if let Some(v) = version {
            return Err(CommandError::not_found("tax_return_version", v));
        }
        let review = review::latest(tx, entity_id, &own.id, &period).await?;
        out["version"] = Value::Null;
        out["review"] = review_json(&review);
        out["ready_to_export"] = json!(false);
        out["not_ready"] = json!(["not_prepared"]);
        return Ok(out);
    };
    let v = &now.version;
    let p = &v.payload;
    let blocked_by = now.not_ready();
    out["version"] = json!({
        "version": v.version,
        "payload_digest": v.payload_digest,
        "books_fingerprint": v.books_fingerprint,
        "builder_version": v.builder_version,
        "pack_version": v.pack_version,
        "preparer_kind": v.preparer_kind,
        "automation_id": v.automation_id,
        "prepared_by": v.created_by,
        "prepared_at": v.created_at,
    });
    out["nil"] = json!(p.nil);
    out["sections"] = json!(p.sections);
    out["table_3b"] = json!(p.table_3b);
    out["hsn"] = json!(p.hsn);
    out["series"] = json!(p.series);
    out["tie_out"] = json!(p.tie_out);
    out["credit"] = json!(p.credit);
    out["interstate"] = json!(p.interstate);
    out["liability"] = json!(p.liability);
    out["reconciliation_counts"] = json!(counts(&p.reconciliation));
    out["document_count"] = json!(p.documents.len());
    out["documents"] = json!(page.of(&p.documents));
    out["exceptions"] = json!(page.of(&p.exceptions));
    out["exception_counts"] = exception_counts(&p.exceptions);
    out["conditions"] = now.conditions.to_json();
    out["review"] = review_json(&now.review);
    out["ready_to_export"] = json!(blocked_by.is_empty());
    out["not_ready"] = json!(blocked_by);
    Ok(out)
}

/// A month's GSTR-2B statement and how the purchases of its return compare
/// with it. The comparison is the latest prepared GSTR-3B's, or worked out
/// now when none was prepared.
pub async fn gstr2b(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    registration_id: &Uuid,
    month: NaiveDate,
    version: Option<i32>,
    page: Page,
) -> Result<Value, CommandError> {
    let own = registration(tx, registration_id).await?;
    let found = statement::stored(tx, entity_id, &own.id, month, version).await?;
    if let (None, Some(v)) = (&found, version) {
        return Err(CommandError::not_found("gstr2b_statement", v));
    }
    let preferences = calendar::load_preferences(tx, entity_id, &own.id).await?;
    let period = calendar::period_of(&preferences, month)?;
    let form = ReturnForm::Gstr3b;
    let prepared = stored(tx, entity_id, &own.id, form, &period, None).await?;
    let from = if prepared.is_some() {
        "prepared"
    } else {
        "books"
    };
    let payload = match prepared {
        Some(v) => v.payload,
        None => {
            let review = review::latest(tx, entity_id, &own.id, &period).await?;
            build(&load_inputs(tx, entity_id, &own, form, period, &review).await?)?
        }
    };
    Ok(json!({
        "registration_id": own.id.to_string(),
        "gstin": own.gstin,
        "month": super::month_text(month),
        "period": period.label(),
        "period_start": period.start_text(),
        "period_months": period.months(),
        "statement": found.map(|s| json!({
            "version": s.version,
            "evidence_id": s.evidence_id,
            "raw_sha256": s.raw_sha256,
            "imported_at": s.imported_at,
            "rows": s.statement.rows.len(),
            "complete": s.statement.complete(),
            "unsupported_tables": s.statement.unsupported_tables,
        })),
        "compared_with": from,
        "counts": counts(&payload.reconciliation),
        "row_count": payload.reconciliation.len(),
        "rows": page.of(&payload.reconciliation),
        "credit": payload.credit,
    }))
}

/// The tax a period makes payable, from its latest prepared GSTR-3B.
pub async fn liability(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    registration_id: &Uuid,
    period: TaxPeriod,
    today: NaiveDate,
) -> Result<Value, CommandError> {
    let own = registration(tx, registration_id).await?;
    let form = ReturnForm::Gstr3b;
    let now = current(tx, entity_id, own.clone(), form, period, None, today).await?;
    let mut out = json!({
        "registration_id": own.id.to_string(),
        "gstin": own.gstin,
        "period": period.label(),
        "period_start": period.start_text(),
        "period_months": period.months(),
        "version": null,
        // Interest and late fee are entered when the payment is recorded.
        "interest_and_late_fee": "not_calculated",
    });
    if let Some(now) = now {
        let p = &now.version.payload;
        out["version"] = json!(now.version.version);
        out["payload_digest"] = json!(now.version.payload_digest);
        out["table_3b"] = json!(p.table_3b);
        out["interstate"] = json!(p.interstate);
        out["credit"] = json!(p.credit);
        out["liability"] = json!(p.liability);
        out["conditions"] = now.conditions.to_json();
    }
    Ok(out)
}
