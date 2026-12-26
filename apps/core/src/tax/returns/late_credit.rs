//! Input credit that arrives after the bill was booked
//! (`india-gst-returns/several-gstins-and-late-credit.md`, part B).
//!
//! Credit is claimed when the supplier's invoice reaches GSTR-2B, which can be
//! months after the bill. A bill whose return was filed without its credit
//! waits, and the first return still open looks for it again; a statement row a
//! filed return has taken is gone. So each invoice is claimed once, whichever
//! of the bill and the statement came first.

use std::collections::BTreeSet;

use chrono::{Datelike, Months, NaiveDate};
use sea_orm::{ConnectionTrait, DatabaseTransaction};
use serde::Serialize;
use uuid::Uuid;

use super::books::{self, Doc, Which};
use super::calendar::Preference;
use super::filing::{filed_periods, first_open};
use super::gstr2b::{Row, RowKind};
use super::reconcile::{key, Compared, Key};
use super::review::{self, Decisions};
use super::values::DocKind;
use super::{col, month_text, stmt, uuid_of, Registration, ReturnForm, TaxPeriod};
use crate::finance::commands::CommandError;

/// How long before the last day a waiting bill begins to warn.
const WARN_MONTHS: Months = Months::new(3);

fn day(year: i32, month: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(year, month, day).unwrap_or(NaiveDate::MAX)
}

/// The year in which the financial year of a day began (April to March).
fn financial_year(date: NaiveDate) -> i32 {
    if date.month() >= 4 {
        date.year()
    } else {
        date.year() - 1
    }
}

/// The last day on which the credit of an invoice of this date can be taken:
/// 30 November after its financial year. Section 16(4) of the CGST Act, as
/// CBIC Circular 237/31/2024-GST gives it (read 25 December 2026). Furnishing
/// the annual return ends it earlier, which is not known here.
pub fn claim_by(invoice: NaiveDate) -> NaiveDate {
    day(financial_year(invoice) + 1, 11, 30)
}

/// Whether the return of a period can take the credit: a return is furnished
/// after its period ends, so the period has to end before the last day.
pub fn can_claim(period: &TaxPeriod, invoice: NaiveDate) -> bool {
    period.end() < claim_by(invoice)
}

/// Whether the last day is close enough to warn about.
pub fn is_near(period: &TaxPeriod, invoice: NaiveDate) -> bool {
    can_claim(period, invoice)
        && period
            .end()
            .checked_add_months(WARN_MONTHS)
            .is_none_or(|soon| soon >= claim_by(invoice))
}

/// Whether the credit was lost in this period: it contains the last day. It is
/// said once.
pub fn is_lost_in(period: &TaxPeriod, invoice: NaiveDate) -> bool {
    period.contains(claim_by(invoice))
}

/// The first day of the invoices a period can still claim, or has just lost.
fn window(period: &TaxPeriod) -> NaiveDate {
    // The financial year whose last day is the next one, on or after the first
    // day of the period.
    let year = period.start().year();
    let last_day = day(year, 11, 30);
    if period.start() <= last_day {
        day(year - 1, 4, 1)
    } else {
        day(year, 4, 1)
    }
}

/// A row of an earlier month's statement.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct OlderRow {
    /// `YYYY-MM`.
    pub month: String,
    pub row: Row,
}

/// What earlier months leave to the return of an open period.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Carried {
    /// Bills of filed returns whose credit no return has taken.
    pub waiting: Vec<Doc>,
    /// Rows of earlier statements that a bill may meet, and supplier credit
    /// notes that arrived after their month was filed.
    pub rows: Vec<OlderRow>,
    /// The statement rows filed returns have taken.
    pub taken: BTreeSet<Key>,
}

/// The statement rows a filed return took: those that added credit or took it
/// back.
pub fn taken_by<'c>(rows: impl Iterator<Item = &'c Compared>) -> BTreeSet<Key> {
    rows.filter(|r| r.statement.is_some() && !r.claimed.is_zero())
        .filter_map(|r| {
            let reference = r.reference.as_ref()?;
            Some(key(
                r.gstin.as_deref()?,
                &reference.number,
                reference.date,
                r.kind == RowKind::CreditNote,
            ))
        })
        .collect()
}

/// The supplier invoices a filed return claimed on each document. An expense
/// claim can hold several, which reach GSTR-2B in their own months.
pub type Claimed = BTreeSet<(Uuid, Key)>;

/// An expense claim some of whose credit was taken, with what is left of it:
/// the lines of supplier invoices no return has claimed. Tax the business
/// assessed on itself needs no statement, so it is not looked for again.
pub fn unclaimed(mut doc: Doc, claimed: &Claimed) -> Doc {
    let id = doc.header_id;
    doc.lines.retain(|line| {
        !line.taxes.iter().any(|t| t.reverse_charge)
            && line.supplier.as_ref().is_some_and(|s| {
                let key = key(&s.gstin, &s.number, s.date, false);
                !claimed.contains(&(id, key))
            })
    });
    doc
}

/// Decisions of earlier reviews that still speak for a bill in this one: its
/// supplier's number, and that a person left it out. This period's own review
/// comes first.
pub fn with_earlier(mut own: Decisions, earlier: &[Decisions]) -> Decisions {
    let mut excluded = std::collections::BTreeMap::new();
    let mut refs = std::collections::BTreeMap::new();
    for d in earlier {
        refs.extend(d.supplier_refs.clone());
        if let Some(a) = &d.itc_attestation {
            excluded.extend(a.excluded.clone());
        }
    }
    refs.extend(std::mem::take(&mut own.supplier_refs));
    own.supplier_refs = refs;
    if let Some(a) = &mut own.itc_attestation {
        excluded.extend(std::mem::take(&mut a.excluded));
        a.excluded = excluded;
    }
    own
}

fn parsed<T: serde::de::DeserializeOwned>(text: &str, what: &str) -> Result<T, CommandError> {
    serde_json::from_str(text).map_err(|_| CommandError::dependency(format!("{what}_decode")))
}

/// Load what earlier months leave to `period`, which is open, and its review
/// with what earlier reviews still say. `own` are the documents of the period.
pub async fn load(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    registration: &Registration,
    period: &TaxPeriod,
    preferences: &[Preference],
    own: &[Doc],
    review: Decisions,
) -> Result<(Carried, Decisions), CommandError> {
    let form = ReturnForm::Gstr3b;
    let from = window(period);
    let filed = filed_periods(tx, entity_id, &registration.id, form).await?;
    let mut out = Carried::default();
    let base = || -> Vec<sea_orm::Value> {
        vec![
            entity_id.to_string().into(),
            registration.id.to_string().into(),
            month_text(from).into(),
        ]
    };
    if !filed.is_empty() {
        let mut claimed = Claimed::new();
        for row in tx
            .query_all(stmt(
                "SELECT r.value::text AS row \
                 FROM tax_return_filings f \
                 JOIN tax_return_versions v USING \
                      (entity_id, registration_id, form, period_start, period_months, version) \
                 CROSS JOIN LATERAL jsonb_array_elements(v.payload->'reconciliation') AS r(value) \
                 WHERE f.entity_id = $1::uuid AND f.registration_id = $2::uuid \
                   AND f.form = 'GSTR3B' AND f.period_start >= $3 \
                   AND r.value->'statement' IS NOT NULL \
                   AND r.value->'claimed' <> \
                       '{\"igst\": \"0.0000\", \"cgst\": \"0.0000\", \"sgst\": \"0.0000\"}'::jsonb",
                base(),
            ))
            .await
            .map_err(CommandError::storage)?
        {
            let compared: Compared = parsed(&col::<String>(&row, "row")?, "reconciliation")?;
            let taken = taken_by(std::iter::once(&compared));
            if let Some(id) = compared.header_id {
                claimed.extend(taken.iter().map(|k| (id, k.clone())));
            }
            out.taken.extend(taken);
        }
        out.waiting = waiting(
            tx,
            entity_id,
            registration,
            period,
            preferences,
            &filed,
            from,
            &claimed,
        )
        .await?;
    }
    let mut earlier = Vec::new();
    for p in filed.iter().filter(|p| p.start() >= from && *p < period) {
        earlier.push(
            review::latest(tx, entity_id, &registration.id, p)
                .await?
                .decisions,
        );
    }
    let decisions = with_earlier(review, &earlier);
    let numbers: Vec<String> = own
        .iter()
        .chain(&out.waiting)
        .filter(|d| d.kind == DocKind::Bill)
        .flat_map(|d| {
            let own = d
                .supplier_ref
                .as_ref()
                .or_else(|| decisions.supplier_refs.get(&d.header_id));
            let of_lines = d.lines.iter().filter_map(|l| l.supplier.as_ref());
            own.map(|r| &r.number)
                .into_iter()
                .chain(of_lines.map(|s| &s.number))
        })
        .map(|number| number.trim().to_ascii_uppercase())
        .collect();
    let mut values = base();
    values.push(month_text(period.start()).into());
    values.push(numbers.into());
    for row in tx
        .query_all(stmt(
            "SELECT s.period, r.value::text AS row \
             FROM (SELECT DISTINCT ON (period) period, parsed FROM gstr2b_statements \
                   WHERE entity_id = $1::uuid AND registration_id = $2::uuid \
                     AND period >= $3 AND period < $4 \
                   ORDER BY period, version DESC) s \
             CROSS JOIN LATERAL jsonb_array_elements(s.parsed->'rows') AS r(value) \
             WHERE r.value->>'kind' = 'CREDIT_NOTE' \
                OR upper(btrim(r.value->>'number')) = ANY($5::text[]) \
             ORDER BY s.period, r.value->>'ctin', r.value->>'number', r.value->>'date'",
            values,
        ))
        .await
        .map_err(CommandError::storage)?
    {
        let month: String = col(&row, "period")?;
        let first = super::parse_month("period", &month)?;
        let r: Row = parsed(&col::<String>(&row, "row")?, "gstr2b_row")?;
        // A month still open deals with its own credit notes; one that was
        // filed goes to the first open return.
        let is_filed = filed
            .iter()
            .find(|p| p.contains(first))
            .map(|p| first_open(preferences, &filed, p, p.start()))
            .transpose()?
            .is_some_and(|next| next == *period);
        if r.kind != RowKind::CreditNote || is_filed {
            out.rows.push(OlderRow { month, row: r });
        }
    }
    Ok((out, decisions))
}

/// The bills of filed returns that still wait for their credit, when `period`
/// is the first return open after theirs.
#[allow(clippy::too_many_arguments)]
async fn waiting(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    registration: &Registration,
    period: &TaxPeriod,
    preferences: &[Preference],
    filed: &BTreeSet<TaxPeriod>,
    from: NaiveDate,
    claimed: &Claimed,
) -> Result<Vec<Doc>, CommandError> {
    let mut ids = Vec::new();
    let mut partly = BTreeSet::new();
    for row in tx
        .query_all(stmt(
            "WITH filed AS ( \
                 SELECT f.period_start, f.period_months::int AS period_months, f.document_ids, \
                        v.payload->'document_credits' AS credits \
                 FROM tax_return_filings f \
                 JOIN tax_return_versions v USING \
                      (entity_id, registration_id, form, period_start, period_months, version) \
                 WHERE f.entity_id = $1::uuid AND f.registration_id = $2::uuid \
                   AND f.form = 'GSTR3B'), \
             credited AS ( \
                 SELECT DISTINCT k.id FROM filed f \
                 CROSS JOIN LATERAL jsonb_object_keys(COALESCE(f.credits, '{}'::jsonb)) AS k(id)) \
             SELECT d.header_id::text AS header_id, f.period_start, f.period_months, \
                    c.id IS NOT NULL AS credited \
             FROM filed f \
             CROSS JOIN LATERAL unnest(f.document_ids) AS d(header_id) \
             JOIN commercial_headers_v2 h ON h.header_id = d.header_id \
                  AND h.entity_id = $1::uuid AND h.status = 'ISSUED' \
                  AND h.document_kind = 'BILL' \
             LEFT JOIN credited c ON c.id = d.header_id::text \
             WHERE f.period_start >= $3 \
               AND (c.id IS NULL OR EXISTS ( \
                        SELECT 1 FROM commercial_lines_v2 l WHERE l.header_id = h.header_id \
                        AND l.detail->'supplier_invoice' IS NOT NULL)) \
               AND EXISTS (SELECT 1 FROM commercial_line_taxes t \
                           WHERE t.header_id = h.header_id AND t.tax_amount > 0) \
             ORDER BY d.header_id",
            vec![
                entity_id.to_string().into(),
                registration.id.to_string().into(),
                month_text(from).into(),
            ],
        ))
        .await
        .map_err(CommandError::storage)?
    {
        let of = TaxPeriod::parse(
            &col::<String>(&row, "period_start")?,
            i64::from(col::<i32>(&row, "period_months")?),
        )?;
        if first_open(preferences, filed, &of, of.start())? == *period {
            let id = uuid_of(&col::<String>(&row, "header_id")?, "header_id")?;
            if col::<bool>(&row, "credited")? {
                partly.insert(id);
            }
            ids.push(id);
        }
    }
    let which = Which::These(ids);
    let docs = books::load(tx, entity_id, registration, &[DocKind::Bill], &which).await?;
    Ok(docs
        .into_iter()
        .map(|d| match partly.contains(&d.header_id) {
            true => unclaimed(d, claimed),
            false => d,
        })
        .filter(|d| !d.lines.is_empty())
        .collect())
}

#[cfg(test)]
mod tests {
    use super::super::testkit::day as on;
    use super::*;

    fn period(start: &str, months: i64) -> TaxPeriod {
        TaxPeriod::parse(start, months).expect("a period")
    }

    #[test]
    fn the_last_day_is_30_november_after_the_financial_year() {
        for (invoice, last) in [
            ("2026-03-31", "2026-11-30"),
            ("2026-04-01", "2027-11-30"),
            ("2026-12-25", "2027-11-30"),
            ("2027-01-01", "2027-11-30"),
        ] {
            assert_eq!(claim_by(on(invoice)), on(last), "{invoice}");
        }
        let march = on("2026-03-31");
        // The October return is furnished in November; the November one is
        // furnished after the last day.
        assert!(can_claim(&period("2026-10", 1), march));
        assert!(!can_claim(&period("2026-11", 1), march));
        assert!(can_claim(&period("2026-07", 3), march));
        assert!(!can_claim(&period("2026-10", 3), march));
        for (month, near, lost) in [
            ("2026-07", false, false),
            ("2026-08", true, false),
            ("2026-10", true, false),
            ("2026-11", false, true),
            ("2026-12", false, false),
        ] {
            let p = period(month, 1);
            assert_eq!(
                (is_near(&p, march), is_lost_in(&p, march)),
                (near, lost),
                "{month}"
            );
        }
        assert!(is_lost_in(&period("2026-10", 3), march));
    }

    #[test]
    fn the_window_holds_every_invoice_that_can_be_claimed_or_was_just_lost() {
        for month in [
            "2026-04", "2026-10", "2026-11", "2026-12", "2027-01", "2027-03",
        ] {
            let p = period(month, 1);
            let mut invoice = on("2024-04-15");
            while invoice <= p.end() {
                if can_claim(&p, invoice) || is_lost_in(&p, invoice) {
                    assert!(window(&p) <= invoice, "{month} {invoice}");
                }
                invoice = invoice + Months::new(1);
            }
        }
        assert_eq!(window(&period("2026-11", 1)), on("2025-04-01"));
        assert_eq!(window(&period("2026-12", 1)), on("2026-04-01"));
    }

    #[test]
    fn an_earlier_review_speaks_until_this_one_does() {
        let (a, b) = (Uuid::from_u128(1), Uuid::from_u128(2));
        let reviewed = |value: serde_json::Value| -> Decisions {
            Decisions::from_value(&value).expect("decisions")
        };
        let earlier = reviewed(serde_json::json!({
            "supplier_refs": {a.to_string(): {"number": "S/1", "date": "2026-06-15"}},
            "itc_attestation": {"excluded": {a.to_string(): true, b.to_string(): true}},
        }));
        let own = reviewed(serde_json::json!({
            "itc_attestation": {"excluded": {b.to_string(): false}},
        }));
        let both = with_earlier(own, std::slice::from_ref(&earlier));
        assert_eq!(both.supplier_refs[&a].number, "S/1");
        assert!(both.is_excluded(&a) && !both.is_excluded(&b));
        // Nothing is attested on an earlier review's word.
        let silent = with_earlier(Decisions::default(), &[earlier]);
        assert!(silent.itc_attestation.is_none());
    }
}
