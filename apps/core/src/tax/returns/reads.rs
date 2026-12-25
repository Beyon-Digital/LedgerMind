//! The reads of a return. Each takes the registration it is about, runs inside
//! the caller's read-only transaction and returns money as decimal text only.

use std::collections::BTreeMap;

use chrono::NaiveDate;
use sea_orm::{ConnectionTrait, DatabaseTransaction};
use serde_json::{json, Value};
use uuid::Uuid;

use super::books::{load, Which};
use super::calendar;
use super::classify::{classify, Classified};
use super::export::{self, Sheet};
use super::filing::{self, Filing};
use super::prepare::{build, fingerprint, load_inputs, stored, Version};
use super::reconcile::counts;
use super::review::{self, Review};
use super::rules::due_date;
use super::settle::{self, Settlement};
use super::statement;
use super::values::{DocKind, Severity};
use super::{col, registration, stmt, Frequency, Registration, ReturnForm, TaxPeriod};
use crate::finance::commands::CommandError;
use crate::media::backend::sha256_hex;
use crate::tax::gst::valid_gstin;
use crate::tax::profile::types::invalid;
use crate::tax::store;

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
    /// The last day for some of the credit it takes has gone by, and it was not
    /// filed.
    pub credit_out_of_time: bool,
}

impl Conditions {
    fn to_json(&self) -> Value {
        json!({
            "period_ended": self.period_ended,
            "due_on": self.due_on.map(|d| d.to_string()),
            "due_date_passed": self.due_date_passed,
            "stale": self.stale,
            "latest": self.latest,
            "credit_out_of_time": self.credit_out_of_time,
        })
    }
}

/// Why a version cannot be exported yet, in the order a person would deal with
/// it; empty when it can (requirement 4.6).
pub fn not_ready(
    version: &Version,
    review: &Review,
    now: &Conditions,
    sheet: &Sheet,
) -> Vec<&'static str> {
    let form = version.payload.form;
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
        (!now.credit_out_of_time, "credit_time_limit_passed"),
        (sheet.refused.is_empty(), "file_not_possible"),
        (
            sheet.is_accepted(form, &review.decisions),
            "rounding_not_accepted",
        ),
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
    /// The filing a person recorded for this return.
    pub filing: Option<Filing>,
    /// What its portal file rounds, and what stops it.
    pub sheet: Sheet,
    /// The portal file, when nothing does.
    file: Option<String>,
}

impl Current {
    pub fn not_ready(&self) -> Vec<&'static str> {
        not_ready(&self.version, &self.review, &self.conditions, &self.sheet)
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
    let filing = filing::of(tx, entity_id, &own.id, form, &period).await?;
    let stale = match &filing {
        Some(_) => !build(&inputs)?.states_the_same_as(&found.payload),
        None => fingerprint(&inputs)? != found.books_fingerprint,
    };
    let conditions = Conditions {
        period_ended: today > period.end(),
        due_on,
        due_date_passed: due_on.is_some_and(|d| today > d),
        stale,
        latest,
        can_prepare: !rules.is_empty(),
        credit_out_of_time: filing.is_none()
            && found.payload.claim_by.is_some_and(|last| today > last),
    };
    let (sheet, file) = export::portal_json(&found.payload)?;
    Ok(Some(Current {
        own,
        version: found,
        review,
        conditions,
        filing,
        sheet,
        file,
    }))
}

/// What a file rounds, with the digest a person accepts it by.
fn rounding_json(sheet: &Sheet, form: ReturnForm, review: &Review, page: Page) -> Value {
    json!({
        "count": sheet.rounding.len(),
        "difference": sheet.difference.normalize().to_string(),
        "digest": sheet.rounding_digest(),
        "accepted": sheet.is_accepted(form, &review.decisions),
        "rows": page.of(&sheet.rounding),
    })
}

fn review_json(review: &Review) -> Value {
    json!({ "version": review.version, "decisions": review.decisions })
}

/// The policy decision a version was prepared under without a person: which one,
/// and the revision of the policy set that allowed it. A person who approved a
/// held preparation leaves none.
async fn allowed_by(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    registration_id: &Uuid,
    form: ReturnForm,
    period: &TaxPeriod,
    version: i32,
) -> Result<Value, CommandError> {
    let row = tx
        .query_one(stmt(
            "SELECT pd.decision_id::text AS decision_id, pd.policy_revision \
             FROM tax_return_versions v \
             JOIN approvals a ON a.consumed_command_id = v.command_id \
                  AND a.entity_id = v.entity_id AND a.approver_spec->>'decider' = 'policy' \
             JOIN policy_decisions pd ON pd.entity_id = a.entity_id \
                  AND pd.decision_id::text = a.policy_versions->>'policy_decision_id' \
                  AND pd.outcome = 'ALLOW' \
             WHERE v.entity_id = $1::uuid AND v.registration_id = $2::uuid AND v.form = $3 \
               AND v.period_start = $4 AND v.period_months = $5::smallint AND v.version = $6",
            vec![
                entity_id.to_string().into(),
                registration_id.to_string().into(),
                form.as_str().into(),
                period.start_text().into(),
                i32::try_from(period.months()).unwrap_or_default().into(),
                version.into(),
            ],
        ))
        .await
        .map_err(CommandError::storage)?;
    match row {
        None => Ok(Value::Null),
        Some(row) => Ok(json!({
            "decision_id": col::<String>(&row, "decision_id")?,
            "revision": col::<Option<String>>(&row, "policy_revision")?,
        })),
    }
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
    let policy = allowed_by(tx, entity_id, &own.id, form, &period, v.version).await?;
    out["version"] = json!({
        "version": v.version,
        "payload_digest": v.payload_digest,
        "books_fingerprint": v.books_fingerprint,
        "builder_version": v.builder_version,
        "pack_version": v.pack_version,
        "preparer_kind": v.preparer_kind,
        "automation_id": v.automation_id,
        "policy": policy,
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
    out["filing"] = json!(now.filing.as_ref().map(Filing::to_json));
    out["corrections"] = json!(p.corrections);
    out["credit_claim_by"] = json!(p.claim_by);
    out["review"] = review_json(&now.review);
    out["rounding"] = rounding_json(&now.sheet, form, &now.review, page);
    out["file_refusals"] = json!(page.of(&now.sheet.refused));
    if form == ReturnForm::Gstr3b {
        let settlements = settle::history(tx, entity_id, &own.id, &period).await?;
        let live = settlements.iter().find(|s| s.is_live());
        out["settlement"] = json!(live.map(Settlement::to_json));
        out["settlements"] = settlements.iter().map(Settlement::to_json).collect();
    }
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

/// The files a return is given as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    /// The portal's own format.
    Json,
    /// The offline tool's CSV files, for a GSTR-1.
    Csv,
    /// The figures by portal table, for a GSTR-3B.
    Worksheet,
}

impl Format {
    pub fn parse(s: &str, form: ReturnForm) -> Result<Self, CommandError> {
        match (s, form) {
            ("json", _) => Ok(Format::Json),
            ("csv", ReturnForm::Gstr1) => Ok(Format::Csv),
            ("worksheet", ReturnForm::Gstr3b) => Ok(Format::Worksheet),
            _ => Err(invalid(
                "format",
                "json, csv for a GSTR-1, or worksheet for a GSTR-3B",
            )),
        }
    }
}

fn file_json(name: String, media_type: &str, text: &str) -> Value {
    json!({
        "filename": name,
        "media_type": media_type,
        "sha256": sha256_hex(text.as_bytes()),
        "content": text,
    })
}

/// The files of a version, or everything that stops them and no file at all
/// (requirements 5.1 to 5.4). The files are for a person to upload: nothing is
/// sent.
#[allow(clippy::too_many_arguments)]
pub async fn export(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    registration_id: &Uuid,
    form: ReturnForm,
    period: TaxPeriod,
    version: Option<i32>,
    format: Format,
    today: NaiveDate,
) -> Result<Value, CommandError> {
    let own = registration(tx, registration_id).await?;
    let now = current(tx, entity_id, own.clone(), form, period, version, today)
        .await?
        .ok_or_else(|| {
            CommandError::not_found("tax_return_version", version.unwrap_or_default())
        })?;
    let p = &now.version.payload;
    let mut stops = now.not_ready();
    let (key, supported) = export::format_of(form);
    let catalog = store::load_catalog_tx(tx, Some(*entity_id)).await?;
    let published = catalog
        .descriptor("in-gst", "IN")
        .and_then(|d| d.return_file(key))
        .cloned();
    if format == Format::Json
        && published.as_ref().map(|f| f.schema_version.as_str()) != Some(supported)
    {
        stops.push("format_not_supported");
    }
    let name = format!("{}_{}_{}", form.as_str(), own.gstin, period.portal_text());
    let (sheet, files): (Sheet, Vec<Value>) = match format {
        Format::Json => {
            let file = now
                .file
                .as_deref()
                .map(|t| file_json(format!("{name}.json"), "application/json", t));
            (now.sheet.clone(), file.into_iter().collect())
        }
        Format::Worksheet => {
            let (sheet, text) = export::gstr3b::worksheet(p)?;
            let file = file_json(format!("{name}_worksheet.csv"), "text/csv", &text);
            (sheet, vec![file])
        }
        Format::Csv => {
            let (sheet, written) = export::offline::csv(p, now.review.decisions.sales_complete)?;
            let files = written["files"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|f| {
                    let text = |name: &str| f[name].as_str().unwrap_or_default();
                    let name = format!("{name}_{}", text("filename"));
                    file_json(name, "text/csv", text("csv"))
                })
                .collect();
            (sheet, files)
        }
    };
    if !sheet.refused.is_empty() && !stops.contains(&"file_not_possible") {
        stops.push("file_not_possible");
    }
    let page = Page {
        offset: 0,
        limit: PAGE_MAX,
    };
    let given = stops.is_empty();
    let files: Vec<Value> = if given { files } else { Vec::new() };
    let blocking: Vec<_> = p.exceptions.iter().filter(|e| e.is_blocking()).collect();
    Ok(json!({
        "registration_id": own.id.to_string(),
        "gstin": own.gstin,
        "form": form.as_str(),
        "period": period.label(),
        "version": now.version.version,
        "payload_digest": now.version.payload_digest,
        "exported": given,
        "files": files,
        "not_ready": stops,
        "exceptions": page.of(&blocking),
        "file_refusals": page.of(&sheet.refused),
        "rounding": rounding_json(&sheet, form, &now.review, page),
        "format": published.filter(|_| format == Format::Json),
        "nil": p.nil,
        // Nothing here is ever sent to the portal.
        "filing_available": false,
    }))
}

#[cfg(test)]
mod tests {
    use super::super::prepare::{build, payload_schema, BUILDER_VERSION};
    use super::super::testkit::{doc, inputs, DocGen, LineGen};
    use super::*;

    /// Requirements 4.6 and 5.3: each condition alone stops the export, and
    /// accepting one rounding accepts no other.
    #[test]
    fn each_condition_alone_stops_the_export() {
        let sale = DocGen {
            kind: 0,
            void: false,
            issued: 40,
            booked: 40,
            registered: true,
            interstate: true,
            reverse_charge: false,
            foreign: false,
            linked: true,
            lines: vec![LineGen {
                net: 1_000_050,
                slab: 2,
                category: None,
                credit: None,
                coded: true,
            }],
        };
        let october = TaxPeriod::parse("2026-10", 1).unwrap();
        let payload = build(&inputs(ReturnForm::Gstr1, october, &[doc(1, &sale)])).unwrap();
        assert_eq!(payload.schema, payload_schema());
        let version = Version {
            version: 1,
            builder_version: BUILDER_VERSION,
            books_fingerprint: String::new(),
            payload,
            payload_digest: String::new(),
            pack_version: String::new(),
            preparer_kind: "PERSON".into(),
            automation_id: None,
            created_by: String::new(),
            created_at: String::new(),
        };
        let (sheet, _) = export::portal_json(&version.payload).unwrap();
        assert!(!sheet.rounding.is_empty());
        let mut review = Review::default();
        review.decisions.sales_complete = true;
        review.decisions.purchases_complete = true;
        let good = Conditions {
            period_ended: true,
            due_on: None,
            due_date_passed: true,
            stale: false,
            latest: true,
            can_prepare: true,
            credit_out_of_time: false,
        };
        assert_eq!(
            not_ready(&version, &review, &good, &sheet),
            ["rounding_not_accepted"]
        );
        let accepted = |digest: String| {
            let mut r = review.clone();
            r.decisions
                .rounding_accepted
                .insert(ReturnForm::Gstr1, digest);
            r
        };
        let other = accepted("0".repeat(64));
        assert_eq!(
            not_ready(&version, &other, &good, &sheet),
            ["rounding_not_accepted"]
        );
        let ready = accepted(sheet.rounding_digest());
        assert!(not_ready(&version, &ready, &good, &sheet).is_empty());
        for (change, reason) in [
            (
                Conditions {
                    stale: true,
                    ..good.clone()
                },
                "stale",
            ),
            (
                Conditions {
                    latest: false,
                    ..good.clone()
                },
                "not_the_latest_version",
            ),
            (
                Conditions {
                    period_ended: false,
                    ..good.clone()
                },
                "period_not_ended",
            ),
            (
                Conditions {
                    can_prepare: false,
                    ..good.clone()
                },
                "return_rules_missing",
            ),
            (
                Conditions {
                    credit_out_of_time: true,
                    ..good.clone()
                },
                "credit_time_limit_passed",
            ),
        ] {
            assert_eq!(not_ready(&version, &ready, &change, &sheet), [reason]);
        }
        let mut blocked = version.clone();
        blocked
            .payload
            .exceptions
            .push(super::super::values::Exception::blocking("x", "y"));
        assert_eq!(
            not_ready(&blocked, &ready, &good, &sheet),
            ["blocking_exceptions"]
        );
    }
}
