//! Which table of a return each supply belongs to (`india-gst-returns`
//! requirements 2.7 to 2.11).
//!
//! Outward records follow the section rules the working papers already use
//! ([`section_of`]). A document either has every one of its records in exactly
//! one table, or it is in the exceptions list with every reason; it is never
//! left out quietly.

use std::collections::{BTreeMap, BTreeSet};

use chrono::NaiveDate;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::books::{build_records, BookRecord, Doc, Original, SupplierRef};
use super::values::{money_text, plain_text, DocKind, Exception, Heads, Nature};
use super::{month_text, Registration, ReturnForm};
use crate::render::format_money;
use crate::tax::gst::{section_label, section_of, OutwardTreatment, SectionFacts};

/// The unit code of a quantity no GST unit was given for.
const OTHER_UNIT: &str = "OTH";

/// A record with the tables it is reported in.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct Placed {
    /// The GSTR-1 table of a sale; none for a purchase.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub section: Option<String>,
    /// The GSTR-3B row that takes its value; none for an ordinary purchase,
    /// which only enters through its credit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub table_3b: Option<String>,
    #[serde(flatten)]
    pub record: BookRecord,
}

/// A document that is in the return.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct Reported {
    pub header_id: Uuid,
    pub kind: DocKind,
    pub number: String,
    pub date: NaiveDate,
    pub party: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gstin: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub treatment: Option<String>,
    pub supply_type: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub place_of_supply: Option<String>,
    pub reverse_charge: bool,
    #[serde(with = "money_text")]
    pub invoice_value: Decimal,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original: Option<Original>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supplier_ref: Option<SupplierRef>,
    /// Whether it is owed for an expense claim.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_claim: bool,
    pub records: Vec<Placed>,
}

impl Reported {
    /// The signed tax of its records.
    pub fn tax(&self) -> Heads {
        let sum: Heads = self.records.iter().map(|p| p.record.tax).sum();
        sum.map(|v| v * self.kind.sign())
    }
}

/// The totals of one table.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct SectionTotal {
    pub code: String,
    pub label: String,
    pub records: u32,
    #[serde(with = "money_text")]
    pub taxable: Decimal,
    pub tax: Heads,
}

/// One row of the HSN summary (GSTR-1 table 12).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct HsnRow {
    /// Whether the customers are registered.
    pub b2b: bool,
    pub hsn: String,
    #[serde(with = "plain_text")]
    pub rate: Decimal,
    pub uqc: String,
    #[serde(with = "plain_text")]
    pub quantity: Decimal,
    #[serde(with = "money_text")]
    pub taxable: Decimal,
    pub tax: Heads,
}

/// One number series (GSTR-1 table 13).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct SeriesRow {
    pub kind: DocKind,
    pub from: String,
    pub to: String,
    pub total: u32,
    pub cancelled: u32,
    pub net: u32,
}

/// Everything the documents of a period give a return.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Classified {
    pub documents: Vec<Reported>,
    pub sections: Vec<SectionTotal>,
    pub table_3b: Vec<SectionTotal>,
    pub hsn: Vec<HsnRow>,
    pub series: Vec<SeriesRow>,
    pub exceptions: Vec<Exception>,
    /// The documents left out of every table.
    pub excluded: BTreeSet<Uuid>,
}

/// The working papers' name for what a sale is.
pub fn treatment(supply_type: &str, nature: Nature) -> OutwardTreatment {
    match (supply_type, nature) {
        ("EXPWP", _) => OutwardTreatment::ExportWithTax,
        ("EXPWOP", _) => OutwardTreatment::ExportWithoutTax,
        ("SEZWP", _) => OutwardTreatment::SezWithTax,
        ("SEZWOP", _) => OutwardTreatment::SezWithoutTax,
        ("DEXP", _) => OutwardTreatment::DeemedExport,
        (_, Nature::NilRated) => OutwardTreatment::NilRated,
        (_, Nature::Exempt) => OutwardTreatment::Exempt,
        (_, Nature::NonGst) => OutwardTreatment::NonGst,
        (_, Nature::Taxable) => OutwardTreatment::DomesticTaxable,
    }
}

/// The tables of one outward record.
fn place(
    doc: &Doc,
    record: &BookRecord,
    own: &Registration,
) -> Result<(&'static str, &'static str), String> {
    let place = doc.place_of_supply.as_deref().unwrap_or_default();
    let gstin = doc.gstin.as_deref().unwrap_or_default();
    let gross = format_money(&doc.gross);
    let month = month_text(doc.issue_date);
    let what = treatment(&doc.supply_type, record.nature);
    let domestic = matches!(doc.supply_type.as_str(), "B2B" | "B2C");
    if domestic && place.is_empty() {
        return Err("The place of supply is not known.".into());
    }
    let facts = SectionFacts {
        treatment: what,
        credit_note: doc.kind == DocKind::CreditNote,
        place_of_supply: place,
        counterparty_gstin: gstin,
        invoice_value: &gross,
        amounts: Some([
            record.taxable,
            record.tax.cgst,
            record.tax.sgst,
            record.tax.igst,
            Decimal::ZERO,
        ]),
        business_gstin: &own.gstin,
        month: &month,
    };
    if !(facts.credit_note && domestic && gstin.is_empty()) {
        return section_of(&facts).map_err(|e| format!("{e}."));
    }
    // A note to an unregistered customer goes where the sale it corrects went:
    // table 9B for a large inter-state invoice, else back out of table 7. What
    // was never taxed comes back out of table 8.
    let sale = SectionFacts {
        credit_note: false,
        ..facts
    };
    if record.nature != Nature::Taxable {
        return section_of(&sale).map_err(|e| format!("{e}."));
    }
    let Some(original) = &doc.original else {
        return Err("This credit note does not say which invoice it corrects.".into());
    };
    let value = format_money(&original.gross);
    let month = month_text(original.date);
    let first = section_of(&SectionFacts {
        invoice_value: &value,
        month: &month,
        ..sale
    })
    .map_err(|e| format!("{e}."))?;
    Ok(if first.0 == "5-B2CL" {
        ("9B-CDNUR", first.1)
    } else {
        first
    })
}

/// What a document gives the HSN summary, or what its lines lack.
fn hsn_rows(doc: &Doc, records: &[BookRecord]) -> Result<Vec<HsnRow>, Vec<Exception>> {
    let mut rows = Vec::new();
    let mut missing = Vec::new();
    for line in &doc.lines {
        let code = line.hsn.as_deref().unwrap_or_default();
        if code.len() < 4 || !code.bytes().all(|b| b.is_ascii_digit()) {
            missing.push(
                Exception::blocking(
                    "hsn_missing",
                    format!(
                        "Line {} has no HSN or SAC code of at least four digits.",
                        line.ordinal
                    ),
                )
                .about(doc.header_id, &doc.number),
            );
            continue;
        }
        let rate = records
            .iter()
            .find(|r| r.lines.contains(&line.ordinal))
            .map(|r| r.rate)
            .unwrap_or_default();
        let sign = doc.kind.sign();
        let mut tax = Heads::default();
        for t in &line.taxes {
            if let Some(head) = super::values::Head::of_component(&t.component) {
                tax.set(head, tax.get(head) + t.amount * sign);
            }
        }
        rows.push(HsnRow {
            b2b: doc.gstin.is_some(),
            hsn: code.to_string(),
            rate,
            uqc: line.uqc.clone().unwrap_or_else(|| OTHER_UNIT.to_string()),
            quantity: line.quantity * sign,
            taxable: line.net * sign,
            tax,
        });
    }
    if missing.is_empty() {
        Ok(rows)
    } else {
        Err(missing)
    }
}

/// Whether the portal accepts a document number: 1 to 16 letters, digits, `/`
/// and `-`, and not only zeros.
pub fn portal_number(s: &str) -> bool {
    (1..=16).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'-'))
        && s.bytes().any(|b| b.is_ascii_alphanumeric() && b != b'0')
}

/// The number series of the period, with what was cancelled.
pub fn series(docs: &[Doc]) -> Vec<SeriesRow> {
    type Key<'a> = (DocKind, Option<Uuid>, Option<&'a str>);
    let mut groups: BTreeMap<Key<'_>, Vec<&Doc>> = BTreeMap::new();
    for d in docs.iter().filter(|d| d.kind.is_outward()) {
        groups
            .entry((d.kind, d.series_id, d.fiscal_year.as_deref()))
            .or_default()
            .push(d);
    }
    let mut rows: Vec<SeriesRow> = groups
        .into_values()
        .filter_map(|mut group| {
            group.sort_by(|a, b| (a.sequence, &a.number).cmp(&(b.sequence, &b.number)));
            let (first, last) = (group.first()?, group.last()?);
            let count = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
            let cancelled = group.iter().filter(|d| d.void).count();
            Some(SeriesRow {
                kind: first.kind,
                from: first.number.clone(),
                to: last.number.clone(),
                total: count(group.len()),
                cancelled: count(cancelled),
                net: count(group.len() - cancelled),
            })
        })
        .collect();
    rows.sort_by(|a, b| (a.kind, &a.from, &a.to).cmp(&(b.kind, &b.from, &b.to)));
    rows
}

fn add_total(
    totals: &mut BTreeMap<String, SectionTotal>,
    code: &str,
    record: &BookRecord,
    sign: Decimal,
) {
    let total = totals
        .entry(code.to_string())
        .or_insert_with(|| SectionTotal {
            code: code.to_string(),
            label: section_label(code).to_string(),
            records: 0,
            taxable: Decimal::ZERO,
            tax: Heads::default(),
        });
    total.records += 1;
    total.taxable += record.taxable * sign;
    total.tax += record.tax.map(|v| v * sign);
}

fn reported(doc: &Doc, records: Vec<Placed>) -> Reported {
    Reported {
        header_id: doc.header_id,
        kind: doc.kind,
        number: doc.number.clone(),
        date: doc.basis_date(),
        party: doc.party.clone(),
        gstin: doc.gstin.clone(),
        treatment: doc.treatment.clone(),
        supply_type: doc.supply_type.clone(),
        place_of_supply: doc.place_of_supply.clone(),
        reverse_charge: doc.reverse_charge,
        invoice_value: doc.gross,
        original: doc.original.clone(),
        supplier_ref: doc.supplier_ref.clone(),
        is_claim: doc.is_claim,
        records,
    }
}

/// The records of one document with their tables, or every reason it is left
/// out. The HSN rows come with a GSTR-1 only.
fn one(
    doc: &Doc,
    form: ReturnForm,
    own: &Registration,
    decided: Option<Nature>,
) -> Result<(Reported, Vec<HsnRow>), Vec<Exception>> {
    let records = build_records(doc, own, decided)?;
    let about = |e: Exception| e.about(doc.header_id, &doc.number);
    if !doc.kind.is_outward() {
        let placed = records
            .into_iter()
            .map(|record| Placed {
                section: None,
                table_3b: record.reverse_charge.then(|| "3.1(d)".to_string()),
                record,
            })
            .collect();
        return Ok((reported(doc, placed), Vec::new()));
    }
    let mut problems = Vec::new();
    let mut hsn = Vec::new();
    if form == ReturnForm::Gstr1 {
        if !portal_number(&doc.number) {
            problems.push(about(Exception::blocking(
                "document_number_invalid",
                "The GST portal accepts document numbers of 1 to 16 letters, digits, / and -.",
            )));
        }
        match hsn_rows(doc, &records) {
            Ok(rows) => hsn = rows,
            Err(missing) => problems.extend(missing),
        }
    }
    let mut placed = Vec::with_capacity(records.len());
    for record in records {
        match place(doc, &record, own) {
            Ok((section, table)) => placed.push(Placed {
                section: Some(section.to_string()),
                table_3b: Some(table.to_string()),
                record,
            }),
            Err(reason) => problems.push(about(Exception::blocking("section_unknown", reason))),
        }
    }
    if !problems.is_empty() {
        return Err(problems);
    }
    Ok((reported(doc, placed), hsn))
}

/// Sort every document of a period into the return's tables. `natures` holds
/// what a person decided about zero-rate documents.
pub fn classify(
    form: ReturnForm,
    own: &Registration,
    docs: &[Doc],
    natures: &BTreeMap<Uuid, Nature>,
) -> Classified {
    let mut out = Classified {
        series: series(docs),
        ..Classified::default()
    };
    let mut sections = BTreeMap::new();
    let mut table_3b = BTreeMap::new();
    let mut hsn: BTreeMap<(bool, String, Decimal, String), HsnRow> = BTreeMap::new();
    for doc in docs.iter().filter(|d| !d.void) {
        let about = |e: Exception| e.about(doc.header_id, &doc.number);
        let (entry, rows) = match one(doc, form, own, natures.get(&doc.header_id).copied()) {
            Ok(found) => found,
            Err(problems) => {
                out.exceptions.extend(problems);
                out.excluded.insert(doc.header_id);
                continue;
            }
        };
        if !doc.derived.is_empty() {
            let facts: Vec<&str> = doc.derived.iter().copied().collect();
            out.exceptions.push(about(Exception::warning(
                "derived_not_stamped",
                format!(
                    "These details were not kept when it issued and come from today's records: {}.",
                    facts.join(", ").replace('_', " ")
                ),
            )));
        }
        if !doc.kind.is_outward() && doc.lines.iter().all(|l| l.taxes.is_empty()) {
            out.exceptions.push(about(Exception::warning(
                "purchase_without_gst",
                "This purchase carries no GST, so it claims no credit.",
            )));
        }
        if form == ReturnForm::Gstr1 {
            if doc
                .lines
                .iter()
                .any(|l| l.uqc.is_none() && l.is_service != Some(true))
            {
                out.exceptions.push(about(Exception::warning(
                    "unit_code_missing",
                    "Goods without a GST unit code are reported under OTH (others).",
                )));
            }
            if entry
                .records
                .iter()
                .any(|p| p.section.as_deref() == Some("6A-EXP"))
            {
                out.exceptions.push(about(Exception::warning(
                    "export_shipping_bill",
                    "Add the port code, shipping bill number and date on the portal if goods were \
                     exported.",
                )));
            }
        }
        for placed in &entry.records {
            let sign = doc.kind.sign();
            if let Some(code) = &placed.section {
                add_total(&mut sections, code, &placed.record, sign);
            }
            if let Some(code) = &placed.table_3b {
                add_total(&mut table_3b, code, &placed.record, sign);
            }
        }
        for row in rows {
            let key = (!row.b2b, row.hsn.clone(), row.rate, row.uqc.clone());
            match hsn.get_mut(&key) {
                Some(total) => {
                    total.quantity += row.quantity;
                    total.taxable += row.taxable;
                    total.tax += row.tax;
                }
                None => {
                    hsn.insert(key, row);
                }
            }
        }
        out.documents.push(entry);
    }
    out.sections = sections.into_values().collect();
    out.table_3b = table_3b.into_values().collect();
    out.hsn = hsn.into_values().collect();
    out.exceptions.sort();
    out.exceptions.dedup();
    out
}

/// Prove that nothing was dropped (requirement 2.7): every line of a document
/// that is in the return is in exactly one of its records, and every other
/// document is named by an exception.
pub fn nothing_is_missing(docs: &[Doc], out: &Classified) -> bool {
    let reported: BTreeMap<Uuid, &Reported> =
        out.documents.iter().map(|d| (d.header_id, d)).collect();
    docs.iter()
        .filter(|d| !d.void)
        .all(|doc| match reported.get(&doc.header_id) {
            Some(entry) => {
                let mut held: Vec<i32> = entry
                    .records
                    .iter()
                    .flat_map(|p| p.record.lines.iter().copied())
                    .collect();
                held.sort_unstable();
                let mut lines: Vec<i32> = doc.lines.iter().map(|l| l.ordinal).collect();
                lines.sort_unstable();
                !out.excluded.contains(&doc.header_id) && held == lines
            }
            None => {
                out.excluded.contains(&doc.header_id)
                    && out
                        .exceptions
                        .iter()
                        .any(|e| e.header_id == Some(doc.header_id) && e.is_blocking())
            }
        })
}
