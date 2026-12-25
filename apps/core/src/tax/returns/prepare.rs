//! `tax.return.prepare` (`india-gst-returns` requirement 4): work a return out
//! from the books and keep it.
//!
//! [`load_inputs`] reads everything a return depends on, [`fingerprint`] is a
//! digest of all of it, and [`build`] is a pure function of it. So the same
//! books always give the same version, and any change to them shows. What
//! depends on today's date is never kept: [`super::reads`] works it out each
//! time.

use std::collections::{BTreeMap, BTreeSet};

use chrono::{Months, NaiveDate};
use sea_orm::{ConnectionTrait, DatabaseTransaction};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use uuid::Uuid;

use super::books::{self, Doc, Which};
use super::calendar::{load_preferences, period_of, Preference};
use super::classify::{classify, nothing_is_missing, HsnRow, Reported, SectionTotal, SeriesRow};
use super::filing::{self, LaterVoid};
use super::late_credit::{self, Carried};
use super::liability::{self, InterstateRow, Liability, Opening};
use super::reads::kinds_of;
use super::reconcile::{reconcile, Compared, Credit, MonthStatement, Purchases};
use super::review::{self, digest_of, Decisions, Review};
use super::settle;
use super::statement;
use super::tieout::{self, TaxLine, TieOut};
use super::values::{DocKind, Exception, Heads, Severity};
use super::{col, lock_entity, registration, stmt, Registration, ReturnForm, TaxPeriod};
use crate::db::DbRegistry;
use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::uow::{self, Invocation};
use crate::finance::commands::{CommandError, Execution};
use crate::render::format_money;
use crate::tax::commands::{envelope, recorded, require_write_scope};
use crate::tax::scheme;

pub const PREPARE_OPERATION: &str = "tax.return.prepare";

/// Raised whenever [`build`] would give something else for the same inputs, so
/// a version prepared by an older build shows as out of date.
pub const BUILDER_VERSION: i32 = 6;

/// The shape of a stored payload: `gst-return/<builder version>`.
pub fn payload_schema() -> String {
    format!("gst-return/{BUILDER_VERSION}")
}

/// Everything a return is worked out from.
#[derive(Debug, Clone)]
pub struct Inputs {
    pub form: ReturnForm,
    pub registration: Registration,
    pub period: TaxPeriod,
    /// Every document of the period, voided ones included, and the late ones.
    pub docs: Vec<Doc>,
    /// The documents among `docs` that belong to an earlier period, which was
    /// filed before they issued.
    pub late: BTreeSet<Uuid>,
    /// Documents an earlier return reported that were cancelled since.
    pub voids: Vec<LaterVoid>,
    /// The tax lines the return is compared with; none when the workspace is
    /// not on the current ledger.
    pub ledger: Option<Vec<TaxLine>>,
    pub decisions: Decisions,
    /// GSTR-2B of every month of the period; empty for a GSTR-1.
    pub statements: Vec<MonthStatement>,
    /// What earlier months leave to an open GSTR-3B.
    pub earlier: Carried,
    /// The credit the live settlement of the period before carried forward.
    pub carried: Option<Heads>,
    /// The input credit the books held after that settlement, when they can
    /// tell.
    pub credit_in_books: Option<Heads>,
    /// For a filed GSTR-3B, the credit it was filed with. What arrives later
    /// belongs to a later return.
    pub filed: Option<FiledCredit>,
    pub preferences_version: i32,
}

/// The input credit of a return as it was filed.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FiledCredit {
    pub opening: Opening,
    pub credit: Credit,
    pub reconciliation: Vec<Compared>,
    pub document_credits: BTreeMap<Uuid, Heads>,
    pub claim_by: Option<NaiveDate>,
}

impl FiledCredit {
    /// None for a GSTR-1, which has no credit.
    fn of(p: &Payload) -> Option<Self> {
        let liability = p.liability.as_ref()?;
        Some(FiledCredit {
            opening: Opening {
                balance: liability.opening_credit,
                source: liability.opening_source,
            },
            credit: p.credit.clone()?,
            reconciliation: p.reconciliation.clone(),
            document_credits: p.document_credits.clone(),
            claim_by: p.claim_by,
        })
    }
}

/// A return as it is kept.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct Payload {
    pub schema: String,
    pub form: ReturnForm,
    pub registration_id: Uuid,
    pub gstin: String,
    /// `2026-10`, or `2026-Q3`.
    pub period: String,
    pub period_start: String,
    pub period_months: u32,
    /// There was nothing to report, and a person said the books are complete.
    pub nil: bool,
    pub documents: Vec<Reported>,
    /// GSTR-1 tables.
    pub sections: Vec<SectionTotal>,
    /// GSTR-3B rows of table 3.1.
    pub table_3b: Vec<SectionTotal>,
    pub hsn: Vec<HsnRow>,
    pub series: Vec<SeriesRow>,
    pub tie_out: TieOut,
    /// Purchases against GSTR-2B.
    #[serde(default)]
    pub reconciliation: Vec<Compared>,
    /// Table 4 of a GSTR-3B.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credit: Option<Credit>,
    /// Table 3.2 of a GSTR-3B.
    #[serde(default)]
    pub interstate: Vec<InterstateRow>,
    /// Table 6 of a GSTR-3B.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub liability: Option<Liability>,
    /// The net input credit each purchase adds or takes back.
    #[serde(default)]
    pub document_credits: BTreeMap<Uuid, Heads>,
    /// The last day this return can be furnished with all the credit it takes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claim_by: Option<NaiveDate>,
    /// Documents an earlier return reported that were cancelled since, and are
    /// accounted for here.
    #[serde(default)]
    pub corrections: Vec<LaterVoid>,
    pub exceptions: Vec<Exception>,
}

impl Payload {
    pub fn is_blocked(&self) -> bool {
        self.exceptions.iter().any(Exception::is_blocking)
    }

    /// Whether two returns state the same figures. A filed return cannot be
    /// prepared again, so it is held against the books by what it says and not
    /// by the digest of its inputs: a later app or pack version, or a posting
    /// that was taken back, does not put it out of date.
    pub fn states_the_same_as(&self, other: &Payload) -> bool {
        self.sections == other.sections
            && self.table_3b == other.table_3b
            && self.interstate == other.interstate
            && self.credit == other.credit
            && self.liability == other.liability
            && self.is_blocked() == other.is_blocked()
    }
}

/// The digest of every input (requirement 4.2).
pub fn fingerprint(i: &Inputs) -> Result<String, CommandError> {
    let bad = |_| CommandError::dependency("return_inputs_encode");
    Ok(digest_of(&json!({
        "builder": BUILDER_VERSION,
        "form": i.form.as_str(),
        "registration_id": i.registration.id.to_string(),
        "gstin": i.registration.gstin,
        "sole": i.registration.sole,
        "pack_version": i.registration.pack_version,
        "period_start": i.period.start_text(),
        "period_months": i.period.months(),
        "documents": serde_json::to_value(&i.docs).map_err(bad)?,
        "ledger": serde_json::to_value(&i.ledger).map_err(bad)?,
        "late": i.late,
        "voids": serde_json::to_value(&i.voids).map_err(bad)?,
        "decisions": serde_json::to_value(i.decisions.for_fingerprint(i.form)).map_err(bad)?,
        "statements": serde_json::to_value(&i.statements).map_err(bad)?,
        "carried": i.carried,
        "credit_in_books": i.credit_in_books,
        "earlier": serde_json::to_value(&i.earlier).map_err(bad)?,
        "filed": serde_json::to_value(&i.filed).map_err(bad)?,
        "preferences_version": i.preferences_version,
    })))
}

/// What a person should know about documents of returns already filed.
fn later_events(i: &Inputs) -> Vec<Exception> {
    let late = i
        .docs
        .iter()
        .filter(|d| !d.void && i.late.contains(&d.header_id))
        .map(|d| {
            Exception::warning(
                "reported_late",
                format!(
                    "It is dated {} and issued after that period's return was filed, so it is \
                     reported here.",
                    d.basis_date()
                ),
            )
            .about(d.header_id, &d.number)
        });
    let voided = i.voids.iter().map(|v| {
        let effect = if v.kind.is_outward() {
            "Its tax stays as reported: use a credit note, or amend it on the portal."
        } else if v.kind == DocKind::Bill && i.form == ReturnForm::Gstr3b {
            "The input credit taken for it is reversed here."
        } else {
            "The return that reported it is not changed."
        };
        let severity = if i.decisions.has_acknowledged(&v.header_id) {
            Severity::Warning
        } else {
            Severity::Blocking
        };
        Exception::new(
            severity,
            "voided_after_filing",
            format!(
                "It was cancelled on {} after the return for {} was filed. {effect}",
                v.voided_on, v.reported_in
            ),
        )
        .about(v.header_id, &v.number)
    });
    late.chain(voided).collect()
}

/// The credit tie-out of the last settlement (requirement 8.7).
fn credit_tie_out(i: &Inputs) -> Option<Exception> {
    let (carried, books) = (i.carried?, i.credit_in_books?);
    (carried != books).then(|| {
        Exception::warning(
            "credit_ledger_differs",
            format!(
                "The books hold {} of input credit after the last return and it carried {}. \
                 Credit that no return has claimed is one reason.",
                format_money(&books.total()),
                format_money(&carried.total())
            ),
        )
    })
}

/// The credit to reverse for bills cancelled after their credit was claimed.
/// A note's credit is never given back this way.
fn credit_reversed(i: &Inputs) -> Heads {
    i.voids
        .iter()
        .filter(|v| v.kind == DocKind::Bill && i.decisions.has_acknowledged(&v.header_id))
        .map(|v| v.credit.floored())
        .sum()
}

/// The purchase side of a GSTR-3B.
#[derive(Default)]
struct PurchaseSide {
    credit: Option<Credit>,
    rows: Vec<Compared>,
    by_document: BTreeMap<Uuid, Heads>,
    claim_by: Option<NaiveDate>,
    exceptions: Vec<Exception>,
}

impl PurchaseSide {
    fn filed(f: &FiledCredit) -> Self {
        PurchaseSide {
            credit: Some(f.credit.clone()),
            rows: f.reconciliation.clone(),
            by_document: f.document_credits.clone(),
            claim_by: f.claim_by,
            exceptions: Vec::new(),
        }
    }

    fn open(i: &Inputs, documents: &[Reported]) -> Self {
        let natures = &i.decisions.outward_treatments;
        let waiting = classify(i.form, &i.registration, &i.earlier.waiting, natures);
        let r = reconcile(&Purchases {
            own_gstin: &i.registration.gstin,
            period: i.period,
            documents,
            waiting: &waiting.documents,
            statements: &i.statements,
            older: &i.earlier.rows,
            taken: &i.earlier.taken,
            decisions: &i.decisions,
        });
        let mut credit = r.credit;
        credit.reversed = credit_reversed(i);
        let mut exceptions = r.exceptions;
        // Their own return was filed with them. One that can no longer be read
        // cannot stop this return, and is not dropped without a word either.
        let unread = waiting
            .exceptions
            .into_iter()
            .filter(Exception::is_blocking);
        exceptions.extend(unread.map(|e| Exception {
            severity: Severity::Warning,
            ..e
        }));
        PurchaseSide {
            credit: Some(credit),
            rows: r.rows,
            by_document: r.by_document,
            claim_by: r.claim_by,
            exceptions,
        }
    }
}

/// The return its inputs give.
pub fn build(i: &Inputs) -> Result<Payload, CommandError> {
    let found = classify(
        i.form,
        &i.registration,
        &i.docs,
        &i.decisions.outward_treatments,
    );
    if !nothing_is_missing(&i.docs, &found) {
        return Err(CommandError::dependency("return_document_dropped"));
    }
    let (tie_out, problems) =
        tieout::compare(i.form, &i.period, &i.docs, &found, i.ledger.as_deref());
    let mut exceptions = found.exceptions;
    exceptions.extend(problems);
    let purchases = match (&i.filed, i.form) {
        (Some(filed), _) => PurchaseSide::filed(filed),
        (None, ReturnForm::Gstr3b) => PurchaseSide::open(i, &found.documents),
        (None, ReturnForm::Gstr1) => PurchaseSide::default(),
    };
    exceptions.extend(purchases.exceptions);
    let credit = purchases.credit;
    exceptions.extend(later_events(i));
    let liability = credit.as_ref().map(|c| {
        let (opening, doubt) = match &i.filed {
            Some(filed) => (filed.opening, None),
            None => liability::opening(i.carried, i.decisions.opening_credit),
        };
        exceptions.extend(doubt);
        exceptions.extend(credit_tie_out(i));
        let (worked_out, problems) = liability::compute(&found.table_3b, c.net(), opening);
        exceptions.extend(problems);
        worked_out
    });
    let interstate = match i.form {
        ReturnForm::Gstr3b => liability::interstate(&found.documents, i.registration.state()),
        ReturnForm::Gstr1 => Vec::new(),
    };
    exceptions.sort();
    exceptions.dedup();
    Ok(Payload {
        schema: payload_schema(),
        form: i.form,
        registration_id: i.registration.id,
        gstin: i.registration.gstin.clone(),
        period: i.period.label(),
        period_start: i.period.start_text(),
        period_months: i.period.months(),
        nil: i.docs.is_empty()
            && i.voids.is_empty()
            && i.decisions.sales_complete
            && i.decisions.purchases_complete,
        documents: found.documents,
        sections: found.sections,
        table_3b: found.table_3b,
        hsn: found.hsn,
        series: found.series,
        tie_out,
        reconciliation: purchases.rows,
        credit,
        interstate,
        liability,
        document_credits: purchases.by_document,
        claim_by: purchases.claim_by,
        corrections: i.voids.clone(),
        exceptions,
    })
}

/// What a return is about: its documents, the late ones among them, and the
/// cancellations it accounts for.
struct Documents {
    docs: Vec<Doc>,
    late: BTreeSet<Uuid>,
    voids: Vec<LaterVoid>,
    /// For a filed GSTR-3B, the credit it was filed with.
    filed: Option<FiledCredit>,
}

/// The documents of a return. For a filed return these are the ones it was
/// filed with: what happened since belongs to a later one.
async fn load_documents(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    own: &Registration,
    form: ReturnForm,
    period: TaxPeriod,
    preferences: &[Preference],
) -> Result<Documents, CommandError> {
    let kinds = kinds_of(form);
    let mut docs = books::load(tx, entity_id, own, &kinds, &Which::In(period)).await?;
    let filed = filing::of(tx, entity_id, &own.id, form, &period).await?;
    let mut filed_credit = None;
    let (others, voids) = match &filed {
        Some(f) => {
            docs.retain(|d| d.void || f.document_ids.contains(&d.header_id));
            let here: BTreeSet<Uuid> = docs.iter().map(|d| d.header_id).collect();
            let others = f.document_ids.difference(&here).copied().collect();
            let version = Some(f.version);
            let payload = stored(tx, entity_id, &own.id, form, &period, version)
                .await?
                .ok_or_else(|| CommandError::dependency("filed_version_missing"))?
                .payload;
            filed_credit = FiledCredit::of(&payload);
            (others, payload.corrections)
        }
        None => {
            let found = filing::corrections(tx, entity_id, own, form, &period, preferences).await?;
            (found.late, found.voids)
        }
    };
    let more = books::load(tx, entity_id, own, &kinds, &Which::These(others)).await?;
    let late = more.iter().map(|d| d.header_id).collect();
    docs.extend(more);
    if let Some(f) = &filed {
        for d in docs
            .iter_mut()
            .filter(|d| f.document_ids.contains(&d.header_id))
        {
            d.void = false;
        }
    }
    Ok(Documents {
        docs,
        late,
        voids,
        filed: filed_credit,
    })
}

/// Read what a return depends on, as the books are now.
pub async fn load_inputs(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    own: &Registration,
    form: ReturnForm,
    period: TaxPeriod,
    review: &Review,
) -> Result<Inputs, CommandError> {
    let preferences = load_preferences(tx, entity_id, &own.id).await?;
    let Documents {
        docs,
        late,
        voids,
        filed,
    } = load_documents(tx, entity_id, own, form, period, &preferences).await?;
    let ledger = tieout::load(tx, entity_id, own, &period, &docs).await?;
    let mut statements = Vec::new();
    let mut decisions = review.decisions.clone();
    let mut earlier = Carried::default();
    let (mut carried, mut credit_in_books) = (None, None);
    if form == ReturnForm::Gstr3b {
        if let Some(month) = period.start().checked_sub_months(Months::new(1)) {
            let before = period_of(&preferences, month)?;
            if let Some(s) = settle::live(tx, entity_id, &own.id, &before).await? {
                carried = Some(s.amounts.closing_carry);
                credit_in_books = settle::credit_in_books(tx, entity_id, own, &before).await?;
            }
        }
        if filed.is_none() {
            (earlier, decisions) =
                late_credit::load(tx, entity_id, own, &period, &preferences, &docs, decisions)
                    .await?;
        }
        for month in period.month_list() {
            let first = super::parse_month("period", &month)?;
            let found = statement::stored(tx, entity_id, &own.id, first, None).await?;
            statements.push(MonthStatement {
                month,
                version: found.as_ref().map(|s| s.version),
                digest: found.as_ref().map(|s| s.digest.clone()),
                statement: found.map(|s| s.statement),
            });
        }
    }
    Ok(Inputs {
        form,
        registration: own.clone(),
        period,
        docs,
        late,
        voids,
        ledger,
        decisions,
        statements,
        earlier,
        carried,
        credit_in_books,
        filed,
        preferences_version: preferences.last().map_or(0, |p| p.version),
    })
}

/// A stored version.
#[derive(Debug, Clone, PartialEq)]
pub struct Version {
    pub version: i32,
    pub builder_version: i32,
    pub books_fingerprint: String,
    pub payload: Payload,
    pub payload_digest: String,
    pub pack_version: String,
    pub preparer_kind: String,
    pub automation_id: Option<String>,
    pub created_by: String,
    pub created_at: String,
}

/// One version of a return, the latest when none is named. Its digest is
/// checked, so what is read is what was prepared.
pub async fn stored(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    registration_id: &Uuid,
    form: ReturnForm,
    period: &TaxPeriod,
    version: Option<i32>,
) -> Result<Option<Version>, CommandError> {
    let row = tx
        .query_one(stmt(
            "SELECT version, builder_version, books_fingerprint, payload::text AS payload, \
                    payload_digest, pack_version, preparer_kind, \
                    automation_id::text AS automation_id, created_by::text AS created_by, \
                    created_at \
             FROM tax_return_versions \
             WHERE entity_id = $1::uuid AND registration_id = $2::uuid AND form = $3 \
               AND period_start = $4 AND period_months = $5::smallint \
               AND ($6::int IS NULL OR version = $6::int) \
             ORDER BY version DESC LIMIT 1",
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
    let Some(row) = row else { return Ok(None) };
    let value: Value = serde_json::from_str(&col::<String>(&row, "payload")?)
        .map_err(|_| CommandError::dependency("return_payload_decode"))?;
    let payload_digest: String = col(&row, "payload_digest")?;
    if digest_of(&value) != payload_digest {
        return Err(CommandError::dependency("return_payload_digest_mismatch"));
    }
    Ok(Some(Version {
        version: col(&row, "version")?,
        builder_version: col(&row, "builder_version")?,
        books_fingerprint: col(&row, "books_fingerprint")?,
        payload: serde_json::from_value(value)
            .map_err(|_| CommandError::dependency("return_payload_decode"))?,
        payload_digest,
        pack_version: col(&row, "pack_version")?,
        preparer_kind: col(&row, "preparer_kind")?,
        automation_id: col(&row, "automation_id")?,
        created_by: col(&row, "created_by")?,
        created_at: crate::render::format_utc_isoformat(col(&row, "created_at")?),
    }))
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Prepare {
    pub registration_id: Uuid,
    pub form: ReturnForm,
    pub period_start: String,
    pub period_months: i64,
    /// The version the caller was looking at; 0 when there was none.
    pub expected_version: i32,
    /// The automation it is prepared by. The gated write of the GST return
    /// operator sets it; a request may not say it.
    #[serde(skip)]
    pub automation_id: Option<Uuid>,
}

/// Refuse a return this registration does not file: a disabled registration,
/// one under composition, or a month of a quarterly filer.
async fn check_filed_by(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    own: &Registration,
    period: &TaxPeriod,
) -> Result<(), CommandError> {
    if !own.is_active {
        return Err(CommandError::forbidden("registration_not_active"));
    }
    let on = period.start().format("%Y-%m-%d").to_string();
    if scheme::scheme_on(tx, &own.id.to_string(), &on)
        .await?
        .is_composition()
    {
        return Err(CommandError::forbidden("composition_registration"));
    }
    let preferences = load_preferences(tx, entity_id, &own.id).await?;
    if period_of(&preferences, period.start())? != *period {
        return Err(CommandError::forbidden("period_not_a_filing_period"));
    }
    Ok(())
}

fn outcome(
    own: &Registration,
    input: &Prepare,
    period: &TaxPeriod,
    v: &Version,
    new: bool,
) -> Value {
    json!({
        "registration_id": own.id.to_string(),
        "form": input.form.as_str(),
        "period": period.label(),
        "period_start": period.start_text(),
        "period_months": period.months(),
        "version": v.version,
        "payload_digest": v.payload_digest,
        "books_fingerprint": v.books_fingerprint,
        "exception_counts": super::reads::exception_counts(&v.payload.exceptions),
        "nil": v.payload.nil,
        // The books had not changed, so the version there already was stands.
        "unchanged": !new,
    })
}

async fn record(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    input: &Prepare,
    period: &TaxPeriod,
) -> Result<Value, CommandError> {
    let entity_id = inv.context.entity_id();
    lock_entity(tx, &entity_id).await?;
    let own = registration(tx, &input.registration_id).await?;
    if filing::of(tx, &entity_id, &own.id, input.form, period)
        .await?
        .is_some()
    {
        return Err(CommandError::forbidden("period_filed"));
    }
    check_filed_by(tx, &entity_id, &own, period).await?;
    let review = review::latest(tx, &entity_id, &own.id, period).await?;
    let inputs = load_inputs(tx, &entity_id, &own, input.form, *period, &review).await?;
    let books_fingerprint = fingerprint(&inputs)?;
    let latest = stored(tx, &entity_id, &own.id, input.form, period, None).await?;
    if let Some(v) = &latest {
        if v.books_fingerprint == books_fingerprint {
            return Ok(outcome(&own, input, period, v, false));
        }
    }
    let current = latest.as_ref().map_or(0, |v| v.version);
    if current != input.expected_version {
        return Err(CommandError::version_conflict("tax_return", own.id));
    }
    let payload = build(&inputs)?;
    let value =
        serde_json::to_value(&payload).map_err(|_| CommandError::dependency("return_encode"))?;
    let made = Version {
        version: current + 1,
        builder_version: BUILDER_VERSION,
        books_fingerprint,
        payload_digest: digest_of(&value),
        payload,
        pack_version: own.pack_version.clone(),
        preparer_kind: match input.automation_id {
            Some(_) => "AUTOMATION".into(),
            None => "PERSON".into(),
        },
        automation_id: input.automation_id.map(|id| id.to_string()),
        created_by: inv.context.principal().id().to_string(),
        created_at: String::new(),
    };
    tx.execute(stmt(
        "INSERT INTO tax_return_versions \
         (entity_id, registration_id, form, period_start, period_months, version, \
          builder_version, books_fingerprint, payload, payload_digest, pack_id, pack_version, \
          preparer_kind, created_by, command_id, automation_id) \
         VALUES ($1::uuid, $2::uuid, $3, $4, $5::smallint, $6, $7, $8, $9::jsonb, $10, 'in-gst', \
                 $11, $12, $13::uuid, $14::uuid, $15::uuid)",
        vec![
            entity_id.to_string().into(),
            own.id.to_string().into(),
            input.form.as_str().into(),
            period.start_text().into(),
            i32::try_from(period.months()).unwrap_or_default().into(),
            made.version.into(),
            made.builder_version.into(),
            made.books_fingerprint.clone().into(),
            value.to_string().into(),
            made.payload_digest.clone().into(),
            made.pack_version.clone().into(),
            made.preparer_kind.clone().into(),
            made.created_by.clone().into(),
            inv.command_id.to_string().into(),
            made.automation_id.clone().into(),
        ],
    ))
    .await
    .map_err(CommandError::storage)?;
    Ok(outcome(&own, input, period, &made, true))
}

/// `tax.return.prepare`. It changes no books and files nothing, so it asks for
/// the right to export reports and the tax write scope, not for the right to
/// configure the entity.
pub async fn prepare(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    key: &str,
    input: Prepare,
) -> Result<Execution, CommandError> {
    require_write_scope(ctx)?;
    if !ctx.has_capability("report:export") {
        return Err(CommandError::forbidden("capability:report:export"));
    }
    let period = TaxPeriod::parse(&input.period_start, input.period_months)?;
    let mut payload =
        serde_json::to_value(&input).map_err(|_| CommandError::dependency("return_encode"))?;
    // Said only when there is one, so every other request keeps its digest.
    if let Some(id) = &input.automation_id {
        payload["automation_id"] = json!(id.to_string());
    }
    let id = super::calendar::return_ref(&input.registration_id, input.form, &period);
    let env = envelope(ctx, PREPARE_OPERATION, key, id.clone(), payload);
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let result = record(tx, &inv, &input, &period).await?;
            let id = format!("{id}:{}", result["version"]);
            Ok(recorded(
                "TAX_RETURN_VERSION",
                "tax-return-version",
                &id,
                result,
            ))
        })
    })
    .await
}
