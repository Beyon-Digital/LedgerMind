//! `tax.return.mark_filed` (`india-gst-returns` requirement 7): a person
//! records that they filed a prepared return on the portal. This app files
//! nothing.
//!
//! What was filed never changes. A document that issues into a filed period
//! later, or one cancelled after it was filed, goes into the first return that
//! is still open (requirements 2.3a and 2.4).

use std::collections::BTreeSet;

use chrono::NaiveDate;
use sea_orm::{ConnectionTrait, DatabaseTransaction, QueryResult};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use uuid::Uuid;

use super::calendar::{period_of, return_ref, Preference};
use super::prepare::Payload;
use super::reads;
use super::values::{DocKind, Heads};
use super::{
    col, lock_entity, registration, require_person, stmt, uuid_of, Registration, ReturnForm,
    TaxPeriod,
};
use crate::db::DbRegistry;
use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::uow::{self, Invocation};
use crate::finance::commands::{CommandError, Execution};
use crate::finance::evidence::objects;
use crate::finance::workflow::workitem;
use crate::tax::commands::{envelope, recorded, require_configure};
use crate::tax::profile::types::invalid;

pub const MARK_FILED_OPERATION: &str = "tax.return.mark_filed";
/// The source kind of a return's reminders.
pub const WORK_ITEM_SOURCE: &str = "tax_return";
/// The most evidence objects one record names.
pub const MAX_EVIDENCE: usize = 10;

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MarkFiled {
    pub registration_id: Uuid,
    pub form: ReturnForm,
    pub period_start: String,
    pub period_months: i64,
    /// The version that was filed, and the digest the person reviewed.
    pub version: i32,
    pub payload_digest: String,
    /// The portal's acknowledgment reference number.
    pub arn: String,
    pub filed_on: NaiveDate,
    /// The acknowledgment, registered with `evidence.register`.
    pub evidence_ids: Vec<Uuid>,
    /// For a GSTR-3B whose GSTR-1 was not recorded here.
    #[serde(default)]
    pub gstr1_filed_elsewhere: bool,
    #[serde(default)]
    pub notes: String,
}

/// A recorded filing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Filing {
    pub version: i32,
    pub payload_digest: String,
    pub arn: String,
    pub filed_on: NaiveDate,
    pub evidence_ids: Vec<Uuid>,
    pub gstr1_filed_elsewhere: bool,
    pub notes: String,
    pub filed_by: String,
    pub recorded_at: String,
    /// The documents the filed version reported.
    pub document_ids: BTreeSet<Uuid>,
}

impl Filing {
    pub fn to_json(&self) -> Value {
        json!({
            "version": self.version,
            "payload_digest": self.payload_digest,
            "arn": self.arn,
            "filed_on": self.filed_on.to_string(),
            "evidence_ids": self.evidence_ids,
            "gstr1_filed_elsewhere": self.gstr1_filed_elsewhere,
            "notes": self.notes,
            "filed_by": self.filed_by,
            "recorded_at": self.recorded_at,
        })
    }
}

/// A document that was cancelled after a return reported it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct LaterVoid {
    pub header_id: Uuid,
    pub kind: DocKind,
    pub number: String,
    /// The period that reported it.
    pub reported_in: String,
    pub voided_on: NaiveDate,
    /// The input credit filed returns took for it, net.
    pub credit: Heads,
}

fn uuids(row: &QueryResult, name: &str) -> Result<Vec<Uuid>, CommandError> {
    serde_json::from_str(&col::<String>(row, name)?)
        .map_err(|_| CommandError::dependency(format!("{name}_decode")))
}

fn months(period: &TaxPeriod) -> i32 {
    i32::try_from(period.months()).unwrap_or_default()
}

/// The filing of a return, if a person recorded one.
pub async fn of(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    registration_id: &Uuid,
    form: ReturnForm,
    period: &TaxPeriod,
) -> Result<Option<Filing>, CommandError> {
    let row = tx
        .query_one(stmt(
            "SELECT version, payload_digest, arn, filed_on, gstr1_filed_elsewhere, notes, \
                    filed_by::text AS filed_by, created_at, \
                    array_to_json(evidence_ids)::text AS evidence_ids, \
                    array_to_json(document_ids)::text AS document_ids \
             FROM tax_return_filings \
             WHERE entity_id = $1::uuid AND registration_id = $2::uuid AND form = $3 \
               AND period_start = $4 AND period_months = $5::smallint",
            vec![
                entity_id.to_string().into(),
                registration_id.to_string().into(),
                form.as_str().into(),
                period.start_text().into(),
                months(period).into(),
            ],
        ))
        .await
        .map_err(CommandError::storage)?;
    let Some(row) = row else { return Ok(None) };
    Ok(Some(Filing {
        version: col(&row, "version")?,
        payload_digest: col(&row, "payload_digest")?,
        arn: col(&row, "arn")?,
        filed_on: col(&row, "filed_on")?,
        evidence_ids: uuids(&row, "evidence_ids")?,
        gstr1_filed_elsewhere: col(&row, "gstr1_filed_elsewhere")?,
        notes: col(&row, "notes")?,
        filed_by: col(&row, "filed_by")?,
        recorded_at: crate::render::format_utc_isoformat(col(&row, "created_at")?),
        document_ids: uuids(&row, "document_ids")?.into_iter().collect(),
    }))
}

/// The period a row names.
fn period_from(row: &QueryResult) -> Result<TaxPeriod, CommandError> {
    TaxPeriod::parse(
        &col::<String>(row, "period_start")?,
        i64::from(col::<i32>(row, "period_months")?),
    )
}

/// Every period of a form that was filed.
pub async fn filed_periods(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    registration_id: &Uuid,
    form: ReturnForm,
) -> Result<BTreeSet<TaxPeriod>, CommandError> {
    tx.query_all(stmt(
        "SELECT period_start, period_months::int AS period_months FROM tax_return_filings \
         WHERE entity_id = $1::uuid AND registration_id = $2::uuid AND form = $3",
        vec![
            entity_id.to_string().into(),
            registration_id.to_string().into(),
            form.as_str().into(),
        ],
    ))
    .await
    .map_err(CommandError::storage)?
    .iter()
    .map(period_from)
    .collect()
}

/// Refuse a change to the review a filed GSTR-3B was worked out from: it stays
/// as it was (requirement 7.6).
pub async fn refuse_if_filed(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    registration_id: &Uuid,
    month: NaiveDate,
) -> Result<(), CommandError> {
    let filed = filed_periods(tx, entity_id, registration_id, ReturnForm::Gstr3b).await?;
    if filed.iter().any(|p| p.contains(month)) {
        return Err(CommandError::forbidden("period_filed"));
    }
    Ok(())
}

/// The first period after `after` that is not filed and has not ended before
/// `event`: where a correction of a filed return goes.
pub fn first_open(
    preferences: &[Preference],
    filed: &BTreeSet<TaxPeriod>,
    after: &TaxPeriod,
    event: NaiveDate,
) -> Result<TaxPeriod, CommandError> {
    let mut period = period_of(preferences, after.next_start())?;
    while filed.contains(&period) || period.end() < event {
        period = period_of(preferences, period.next_start())?;
    }
    Ok(period)
}

/// What later events add to the return of an open period.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Corrections {
    /// Documents of filed periods that no return has reported.
    pub late: Vec<Uuid>,
    /// Documents cancelled after a return reported them, that no return has
    /// accounted for.
    pub voids: Vec<LaterVoid>,
}

const FILED_SQL: &str = "WITH filed AS ( \
         SELECT period_start, period_months::int AS period_months, version, document_ids, \
                correction_ids \
         FROM tax_return_filings \
         WHERE entity_id = $1::uuid AND registration_id = $2::uuid AND form = $3), \
     reported AS ( \
         SELECT f.period_start, f.period_months, f.version, d.header_id \
         FROM filed f CROSS JOIN LATERAL unnest(f.document_ids) AS d(header_id))";

/// The corrections that belong in the open period `period`.
pub async fn corrections(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    own: &Registration,
    form: ReturnForm,
    period: &TaxPeriod,
    preferences: &[Preference],
) -> Result<Corrections, CommandError> {
    let filed = filed_periods(tx, entity_id, &own.id, form).await?;
    let mut out = Corrections::default();
    if filed.is_empty() {
        return Ok(out);
    }
    let base = || -> Vec<sea_orm::Value> {
        vec![
            entity_id.to_string().into(),
            own.id.to_string().into(),
            form.as_str().into(),
        ]
    };
    let kinds: Vec<String> = reads::kinds_of(form)
        .iter()
        .map(|k| k.as_str().to_string())
        .collect();
    let mut values = base();
    values.push(kinds.into());
    for row in tx
        .query_all(stmt(
            &format!(
                "{FILED_SQL} \
                 SELECT h.header_id::text AS header_id, f.period_start, f.period_months \
                 FROM filed f \
                 JOIN commercial_headers_v2 h ON h.entity_id = $1::uuid \
                      AND h.status = 'ISSUED' AND h.document_kind = ANY($4::text[]) \
                 CROSS JOIN LATERAL (SELECT \
                      CASE WHEN h.document_kind IN ('INVOICE', 'CREDIT_NOTE') \
                           THEN COALESCE(h.issue_date, h.accounting_date) \
                           ELSE h.accounting_date END AS basis, \
                      to_date(f.period_start, 'YYYY-MM') AS first_day) x \
                 LEFT JOIN (SELECT DISTINCT header_id FROM reported) r \
                      ON r.header_id = h.header_id \
                 WHERE r.header_id IS NULL AND x.basis >= x.first_day \
                   AND x.basis < x.first_day + make_interval(months => f.period_months) \
                 ORDER BY h.header_id"
            ),
            values,
        ))
        .await
        .map_err(CommandError::storage)?
    {
        let of = period_from(&row)?;
        if first_open(preferences, &filed, &of, of.start())? == *period {
            out.late
                .push(uuid_of(&col::<String>(&row, "header_id")?, "header_id")?);
        }
    }
    for row in tx
        .query_all(stmt(
            &format!(
                "{FILED_SQL} \
                 SELECT r.header_id::text AS header_id, r.period_start, r.period_months, \
                        h.document_kind, h.document_number, \
                        COALESCE(j.accounting_date, \
                                 (h.voided_at AT TIME ZONE 'Asia/Kolkata')::date) AS voided_on, \
                        (SELECT jsonb_agg(w.payload->'document_credits'->(r.header_id::text)) \
                         FROM filed g \
                         JOIN tax_return_versions w ON w.entity_id = $1::uuid \
                              AND w.registration_id = $2::uuid AND w.form = $3 \
                              AND w.period_start = g.period_start \
                              AND w.period_months = g.period_months \
                              AND w.version = g.version \
                         WHERE jsonb_exists(w.payload->'document_credits', r.header_id::text) \
                        )::text AS credits \
                 FROM reported r \
                 JOIN commercial_headers_v2 h ON h.header_id = r.header_id \
                      AND h.entity_id = $1::uuid AND h.status = 'VOID' \
                 LEFT JOIN book_journals j ON j.id = h.void_journal_id \
                 WHERE NOT EXISTS (SELECT 1 FROM filed c \
                                   WHERE r.header_id = ANY(c.correction_ids)) \
                 ORDER BY h.document_number, r.header_id"
            ),
            base(),
        ))
        .await
        .map_err(CommandError::storage)?
    {
        let of = period_from(&row)?;
        let voided_on: NaiveDate = col(&row, "voided_on")?;
        if first_open(preferences, &filed, &of, voided_on)? != *period {
            continue;
        }
        // A later return than the one that reported it may have claimed it.
        let credits: Vec<Heads> = match col::<Option<String>>(&row, "credits")? {
            Some(text) => serde_json::from_str(&text)
                .map_err(|_| CommandError::dependency("document_credit_decode"))?,
            None => Vec::new(),
        };
        out.voids.push(LaterVoid {
            header_id: uuid_of(&col::<String>(&row, "header_id")?, "header_id")?,
            kind: DocKind::parse(&col::<String>(&row, "document_kind")?)
                .ok_or_else(|| CommandError::dependency("document_kind_decode"))?,
            number: col::<Option<String>>(&row, "document_number")?.unwrap_or_default(),
            reported_in: of.label(),
            voided_on,
            credit: credits.into_iter().sum(),
        });
    }
    Ok(out)
}

/// What can be refused without reading anything (requirement 7.3).
fn check_input(
    input: &MarkFiled,
    period: &TaxPeriod,
    today: NaiveDate,
) -> Result<(), CommandError> {
    if input.arn.len() != 15
        || !input
            .arn
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
    {
        return Err(invalid(
            "arn",
            "an acknowledgment number is 15 capital letters and digits",
        ));
    }
    if input.filed_on < period.end() || input.filed_on > today {
        return Err(invalid(
            "filed_on",
            "a return is filed after its period ends and not in the future",
        ));
    }
    let distinct: BTreeSet<&Uuid> = input.evidence_ids.iter().collect();
    if !(1..=MAX_EVIDENCE).contains(&input.evidence_ids.len())
        || distinct.len() != input.evidence_ids.len()
    {
        return Err(invalid(
            "evidence_ids",
            "attach the acknowledgment: 1 to 10 different documents",
        ));
    }
    if input.notes.chars().count() > 1000 {
        return Err(invalid("notes", "at most 1,000 characters"));
    }
    if input.form == ReturnForm::Gstr1 && input.gstr1_filed_elsewhere {
        return Err(invalid(
            "gstr1_filed_elsewhere",
            "this is for a GSTR-3B only",
        ));
    }
    Ok(())
}

/// Every evidence object is this entity's and was not redacted.
pub(super) async fn check_evidence(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    ids: &[Uuid],
) -> Result<(), CommandError> {
    for id in ids {
        let found = objects::fetch_in_scope(tx, ctx, *id).await?;
        if found.redacted_at.is_some() {
            return Err(CommandError::forbidden("evidence_redacted"));
        }
    }
    Ok(())
}

/// Refuse a version that no longer says what the books say (owner decision
/// 24).
pub(super) fn check_current(now: &reads::Current) -> Result<(), CommandError> {
    if !now.conditions.latest || now.conditions.stale {
        return Err(CommandError::forbidden("version_stale"));
    }
    if now.version.payload.is_blocked() {
        return Err(CommandError::forbidden("version_blocked"));
    }
    Ok(())
}

/// A list of ids as a parameter for `$n::text[]::uuid[]`.
pub(super) fn id_list<'i>(ids: impl Iterator<Item = &'i Uuid>) -> sea_orm::Value {
    ids.map(Uuid::to_string).collect::<Vec<String>>().into()
}

async fn insert(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    input: &MarkFiled,
    period: &TaxPeriod,
    payload: &Payload,
    gstr1_filed_elsewhere: bool,
) -> Result<(), CommandError> {
    tx.execute(stmt(
        "INSERT INTO tax_return_filings \
         (entity_id, registration_id, form, period_start, period_months, version, \
          payload_digest, arn, filed_on, evidence_ids, gstr1_filed_elsewhere, notes, \
          document_ids, correction_ids, filed_by, command_id) \
         VALUES ($1::uuid, $2::uuid, $3, $4, $5::smallint, $6, $7, $8, $9, $10::text[]::uuid[], \
                 $11, $12, $13::text[]::uuid[], $14::text[]::uuid[], $15::uuid, $16::uuid)",
        vec![
            inv.context.entity_id().to_string().into(),
            input.registration_id.to_string().into(),
            input.form.as_str().into(),
            period.start_text().into(),
            months(period).into(),
            input.version.into(),
            input.payload_digest.clone().into(),
            input.arn.clone().into(),
            input.filed_on.into(),
            id_list(input.evidence_ids.iter()),
            gstr1_filed_elsewhere.into(),
            input.notes.trim().to_string().into(),
            id_list(payload.documents.iter().map(|d| &d.header_id)),
            id_list(payload.corrections.iter().map(|v| &v.header_id)),
            inv.context.principal().id().to_string().into(),
            inv.command_id.to_string().into(),
        ],
    ))
    .await
    .map_err(CommandError::storage)?;
    Ok(())
}

async fn record(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    input: &MarkFiled,
    period: &TaxPeriod,
    today: NaiveDate,
) -> Result<Value, CommandError> {
    let entity_id = inv.context.entity_id();
    lock_entity(tx, &entity_id).await?;
    let own = registration(tx, &input.registration_id).await?;
    if of(tx, &entity_id, &own.id, input.form, period)
        .await?
        .is_some()
    {
        return Err(CommandError::forbidden("already_filed"));
    }
    let now = reads::current(
        tx,
        &entity_id,
        own.clone(),
        input.form,
        *period,
        Some(input.version),
        today,
    )
    .await?
    .ok_or_else(|| CommandError::not_found("tax_return_version", input.version))?;
    if now.version.payload_digest != input.payload_digest {
        return Err(CommandError::forbidden("payload_digest_mismatch"));
    }
    check_current(&now)?;
    if now
        .version
        .payload
        .claim_by
        .is_some_and(|last| input.filed_on > last)
    {
        return Err(CommandError::forbidden("credit_time_limit_passed"));
    }
    check_evidence(tx, &inv.context, &input.evidence_ids).await?;
    let gstr1_missing = input.form == ReturnForm::Gstr3b
        && of(tx, &entity_id, &own.id, ReturnForm::Gstr1, period)
            .await?
            .is_none();
    if gstr1_missing && !input.gstr1_filed_elsewhere {
        return Err(CommandError::forbidden("gstr1_not_recorded"));
    }
    let payload = &now.version.payload;
    insert(tx, inv, input, period, payload, gstr1_missing).await?;
    let source = return_ref(&own.id, input.form, period);
    workitem::resolve_source_items(tx, WORK_ITEM_SOURCE, &source, "filed", inv.command_id)
        .await
        .map_err(|e| CommandError::dependency(format!("work_items:{e}")))?;
    Ok(json!({
        "registration_id": own.id.to_string(),
        "form": input.form.as_str(),
        "period": period.label(),
        "period_start": period.start_text(),
        "period_months": period.months(),
        "version": input.version,
        "payload_digest": input.payload_digest,
        "arn": input.arn,
        "filed_on": input.filed_on.to_string(),
        "gstr1_filed_elsewhere": gstr1_missing,
    }))
}

/// `tax.return.mark_filed`: a person's direct call only, whatever any policy
/// says.
pub async fn mark_filed(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    key: &str,
    input: MarkFiled,
    today: NaiveDate,
) -> Result<Execution, CommandError> {
    require_person(ctx)?;
    require_configure(ctx)?;
    let period = TaxPeriod::parse(&input.period_start, input.period_months)?;
    check_input(&input, &period, today)?;
    let payload =
        serde_json::to_value(&input).map_err(|_| CommandError::dependency("filing_encode"))?;
    let id = return_ref(&input.registration_id, input.form, &period);
    let env = envelope(ctx, MARK_FILED_OPERATION, key, id.clone(), payload);
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let result = record(tx, &inv, &input, &period, today).await?;
            Ok(recorded(
                "TAX_RETURN_FILING",
                "tax-return-filing",
                &id,
                result,
            ))
        })
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::super::testkit::day;
    use super::super::Frequency;
    use super::*;
    use crate::finance::copilot::act_gate::is_floor_operation;

    fn month(s: &str) -> TaxPeriod {
        TaxPeriod::parse(s, 1).expect("a month")
    }

    #[test]
    fn marking_a_return_filed_is_a_floor_operation() {
        assert!(is_floor_operation(MARK_FILED_OPERATION));
    }

    #[test]
    fn a_correction_goes_to_the_first_return_still_open() {
        let filed: BTreeSet<TaxPeriod> = ["2026-06", "2026-07", "2026-09"]
            .iter()
            .map(|m| month(m))
            .collect();
        let june = month("2026-06");
        let to = |event: &str| first_open(&[], &filed, &june, day(event)).expect("a period");
        assert_eq!(to("2026-06-10"), month("2026-08"));
        assert_eq!(to("2026-08-31"), month("2026-08"));
        // An event after August has ended cannot be in August's return.
        assert_eq!(to("2026-09-01"), month("2026-10"));
        // Quarterly filing from July: the next return is the quarter's.
        let quarterly = [Preference {
            version: 1,
            frequency: Frequency::Quarterly,
            effective_from: day("2026-07-01"),
        }];
        let only_june = BTreeSet::from([june]);
        assert_eq!(
            first_open(&quarterly, &only_june, &june, day("2026-06-10")).expect("a period"),
            TaxPeriod::parse("2026-07", 3).expect("a quarter")
        );
    }

    #[test]
    fn what_a_person_sends_is_checked_first() {
        let june = month("2026-06");
        let good = MarkFiled {
            registration_id: Uuid::nil(),
            form: ReturnForm::Gstr3b,
            period_start: "2026-06".into(),
            period_months: 1,
            version: 1,
            payload_digest: String::new(),
            arn: "AA270626000001Z".into(),
            filed_on: day("2026-07-11"),
            evidence_ids: vec![Uuid::from_u128(1)],
            gstr1_filed_elsewhere: true,
            notes: String::new(),
        };
        let refused = |change: fn(&mut MarkFiled)| {
            let mut input = good.clone();
            change(&mut input);
            check_input(&input, &june, day("2026-07-11")).is_err()
        };
        assert!(!refused(|_| {}));
        assert!(refused(|i| i.arn = "AA270626000001".into()));
        assert!(refused(|i| i.arn = "aa270626000001z".into()));
        assert!(refused(|i| i.arn = "AA27062600000é".into()));
        assert!(refused(|i| i.filed_on = day("2026-06-29")));
        assert!(refused(|i| i.filed_on = day("2026-07-12")));
        assert!(refused(|i| i.evidence_ids.clear()));
        assert!(refused(|i| i.evidence_ids.push(Uuid::from_u128(1))));
        assert!(refused(|i| i.notes = "x".repeat(1001)));
        assert!(refused(|i| i.form = ReturnForm::Gstr1));
    }
}
