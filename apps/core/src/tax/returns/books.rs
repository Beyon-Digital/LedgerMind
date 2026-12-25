//! Issued documents as a return reads them (`india-gst-returns` requirement 2).
//!
//! The loader reads what a document froze when it issued: its lines, its tax
//! rows and its GST facts, with the supplier's own reference for a bill. A
//! document issued before facts were kept is completed from today's records,
//! and says which facts were. [`build_records`] then turns one document into
//! book records without touching the database: one record per combined rate,
//! its amounts the exact sums of the frozen rows and never worked out from a
//! rate.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::str::FromStr;

use chrono::NaiveDate;
use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DatabaseTransaction, QueryResult};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::values::{plain_text, DocKind, Exception, Head, Heads, Nature};
use super::{col, stmt, uuid_of, Registration, TaxPeriod};
use crate::finance::commands::CommandError;
use crate::finance::commercial::documents::types::SupplierInvoice;
use crate::finance::commercial::master_data::validate::{
    gstin_parts, normalize_identity_value, state_code_for_region, state_name,
};

/// The most documents of one side a return holds (requirement 4.9).
pub const MAX_DOCUMENTS: usize = 10_000;
/// The place of supply of a supply outside India.
const OUTSIDE_INDIA: &str = "96";

/// The supplier's own number and date of a purchase document.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SupplierRef {
    pub number: String,
    pub date: NaiveDate,
}

/// The document a note corrects.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Original {
    pub header_id: Uuid,
    pub number: String,
    pub date: NaiveDate,
    #[serde(with = "super::values::money_text")]
    pub gross: Decimal,
}

/// One frozen tax component of a line.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LineTax {
    pub component: String,
    pub rate: Decimal,
    pub amount: Decimal,
    pub registration_id: Option<Uuid>,
    pub jurisdiction: Option<String>,
    pub reverse_charge: bool,
    /// `ELIGIBLE`, `INELIGIBLE` or `UNREVIEWED`; none when no rule was asked.
    pub credit: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Line {
    pub ordinal: i32,
    pub net: Decimal,
    pub quantity: Decimal,
    pub hsn: Option<String>,
    pub uqc: Option<String>,
    pub is_service: Option<bool>,
    /// The item's tax category when the document issued.
    pub category: Option<String>,
    pub taxes: Vec<LineTax>,
    /// The supplier's own invoice, on a line of an expense claim: the document
    /// is owed to somebody else.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub supplier: Option<SupplierInvoice>,
}

/// An issued or voided document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Doc {
    pub header_id: Uuid,
    pub kind: DocKind,
    pub void: bool,
    pub number: String,
    pub series_id: Option<Uuid>,
    pub fiscal_year: Option<String>,
    pub sequence: Option<i64>,
    pub issue_date: NaiveDate,
    pub accounting_date: NaiveDate,
    pub currency: String,
    pub gross: Decimal,
    pub party: String,
    pub gstin: Option<String>,
    /// `registered`, `unregistered`, `composition`, `sez` or `overseas`.
    pub treatment: Option<String>,
    /// `B2B`, `B2C`, `SEZWP`, `SEZWOP`, `EXPWP`, `EXPWOP` or `DEXP`.
    pub supply_type: String,
    pub place_of_supply: Option<String>,
    pub reverse_charge: bool,
    pub title: String,
    /// The registration the document itself names.
    pub registration_id: Option<Uuid>,
    pub journal_id: Option<Uuid>,
    pub void_journal_id: Option<Uuid>,
    /// When it issued, for telling a late document from an early one.
    pub issued_at: Option<String>,
    pub snapshot_digest: Option<String>,
    pub row_version: i64,
    pub original: Option<Original>,
    pub supplier_ref: Option<SupplierRef>,
    /// Whether it is owed for an expense claim. Its party supplied nothing.
    pub is_claim: bool,
    /// Facts read from today's records because the document froze none.
    pub derived: BTreeSet<&'static str>,
    pub lines: Vec<Line>,
}

impl Doc {
    /// The day that decides the document's tax period (requirement 2.2): the
    /// issue date of a sale, the booking date of a purchase.
    pub fn basis_date(&self) -> NaiveDate {
        if self.kind.is_outward() {
            self.issue_date
        } else {
            self.accounting_date
        }
    }

    pub fn belongs_to(&self, period: &TaxPeriod) -> bool {
        period.contains(self.basis_date())
    }
}

/// The lines of one document at one combined rate (and, at zero, of one
/// nature), and in an expense claim of one supplier's invoice.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct BookRecord {
    #[serde(with = "plain_text")]
    pub rate: Decimal,
    pub nature: Nature,
    pub reverse_charge: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supplier: Option<SupplierInvoice>,
    /// The document lines it holds.
    pub lines: Vec<i32>,
    #[serde(with = "super::values::money_text")]
    pub taxable: Decimal,
    pub tax: Heads,
    /// The part of `tax` that rules make ineligible as credit.
    #[serde(default, skip_serializing_if = "Heads::is_zero")]
    pub blocked: Heads,
    /// The part of `tax` whose eligibility nobody has settled.
    #[serde(default, skip_serializing_if = "Heads::is_zero")]
    pub unreviewed: Heads,
}

/// The combined rate of a line and what is wrong with its components.
fn combined_rate(doc: &Doc, line: &Line, own: &Registration) -> Result<Decimal, Exception> {
    let about = |e: Exception| e.about(doc.header_id, &doc.number);
    let mut rates: BTreeMap<Head, Decimal> = BTreeMap::new();
    for t in &line.taxes {
        let foreign = t.registration_id.is_some_and(|id| id != own.id)
            || (t.registration_id.is_none()
                && t.jurisdiction.as_deref().is_some_and(|j| j != "IN"));
        if foreign {
            return Err(about(Exception::blocking(
                "other_tax_registration",
                format!(
                    "Line {} is taxed under another registration than this GSTIN.",
                    line.ordinal
                ),
            )));
        }
        let Some(head) = Head::of_component(&t.component) else {
            // The two sale codes that charge nothing name no GST head.
            let (code, message) = if doc.reverse_charge {
                (
                    "outward_reverse_charge_unsupported",
                    "Your customer pays the tax on this sale. Report it in the return on the \
                     portal; it is not prepared here."
                        .to_string(),
                )
            } else if doc.title == "BILL_OF_SUPPLY" {
                (
                    "bill_of_supply",
                    "This is a bill of supply issued under the composition scheme, which files \
                     other returns."
                        .to_string(),
                )
            } else {
                (
                    "tax_component_unknown",
                    format!(
                        "Line {} carries {}, which is not IGST, CGST or SGST.",
                        line.ordinal, t.component
                    ),
                )
            };
            return Err(about(Exception::blocking(code, message)));
        };
        *rates.entry(head).or_default() += t.rate;
    }
    let rate = |h: Head| rates.get(&h).copied().unwrap_or_default();
    if rate(Head::Cgst) != rate(Head::Sgst) {
        return Err(about(Exception::blocking(
            "tax_component_mismatch",
            format!(
                "Line {} has CGST {}% and SGST {}%. They must be the same.",
                line.ordinal,
                rate(Head::Cgst).normalize(),
                rate(Head::Sgst).normalize()
            ),
        )));
    }
    Ok(rates.values().copied().sum())
}

/// Why a zero-rate line carries no tax, from its item's tax category.
fn nature_of(category: Option<&str>) -> Option<Nature> {
    match category {
        // The 0% slab and "nil-rated" are the same thing: a tariff rate of nil.
        Some("gst-0" | "nil-rated") => Some(Nature::NilRated),
        Some("exempt") => Some(Nature::Exempt),
        Some("non-gst") => Some(Nature::NonGst),
        _ => None,
    }
}

/// The book records of one document, or every reason it can have none
/// (requirements 2.5 to 2.10). `decided` is what a person recorded for its
/// zero-rate lines.
pub fn build_records(
    doc: &Doc,
    own: &Registration,
    decided: Option<Nature>,
) -> Result<Vec<BookRecord>, Vec<Exception>> {
    let about = |e: Exception| e.about(doc.header_id, &doc.number);
    let mut problems = Vec::new();
    if doc.registration_id.is_none() && !own.sole {
        problems.push(about(Exception::blocking(
            "registration_unknown",
            "This document does not say which of your GSTINs it belongs to.",
        )));
    }
    if doc.currency != "INR" {
        problems.push(about(Exception::blocking(
            "foreign_currency_valuation",
            format!(
                "This document is in {}. Its rupee value for GST is not worked out here.",
                doc.currency
            ),
        )));
    }
    let is_mixed = |lines: &[Line]| {
        let heads: BTreeSet<Head> = lines
            .iter()
            .flat_map(|l| &l.taxes)
            .filter(|t| !t.amount.is_zero())
            .filter_map(|t| Head::of_component(&t.component))
            .collect();
        heads.contains(&Head::Igst) && heads.len() > 1
    };
    // A claim holds receipts of suppliers in different states.
    let mixed = match doc.is_claim {
        true => doc.lines.chunks(1).any(is_mixed),
        false => is_mixed(&doc.lines),
    };
    if mixed {
        problems.push(about(Exception::blocking(
            "mixed_tax_heads",
            "This document charges IGST together with CGST and SGST.",
        )));
    }
    // A zero-rated supply (an export, or one to a special economic zone) is
    // taxable at nil and needs no further reason.
    let zero_rated = !matches!(doc.supply_type.as_str(), "B2B" | "B2C" | "DEXP");
    let mut records: BTreeMap<_, BookRecord> = BTreeMap::new();
    for line in &doc.lines {
        if line.taxes.is_empty() && decided.is_none() && doc.kind.is_outward() {
            problems.push(about(Exception::blocking(
                "no_gst_code",
                format!(
                    "Line {} has no GST code. Say in the review whether it is nil-rated, exempt \
                     or outside GST.",
                    line.ordinal
                ),
            )));
            continue;
        }
        let rate = match combined_rate(doc, line, own) {
            Ok(rate) => rate,
            Err(e) => {
                problems.push(e);
                continue;
            }
        };
        let nature = if !rate.is_zero() || zero_rated || !doc.kind.is_outward() {
            Nature::Taxable
        } else {
            match decided.or_else(|| nature_of(line.category.as_deref())) {
                Some(nature) => nature,
                None => {
                    problems.push(about(Exception::blocking(
                        "zero_rate_nature_unknown",
                        format!(
                            "Line {} is at 0%. Say in the review whether it is nil-rated, exempt \
                             or outside GST.",
                            line.ordinal
                        ),
                    )));
                    continue;
                }
            }
        };
        let reverse_charge = line.taxes.iter().any(|t| t.reverse_charge);
        let record = records
            .entry((rate, nature, reverse_charge, line.supplier.clone()))
            .or_insert_with(|| BookRecord {
                rate,
                nature,
                reverse_charge,
                supplier: line.supplier.clone(),
                lines: Vec::new(),
                taxable: Decimal::ZERO,
                tax: Heads::default(),
                blocked: Heads::default(),
                unreviewed: Heads::default(),
            });
        record.lines.push(line.ordinal);
        record.taxable += line.net;
        for t in &line.taxes {
            let Some(head) = Head::of_component(&t.component) else {
                continue;
            };
            let mut one = Heads::default();
            one.set(head, t.amount);
            record.tax += one;
            match t.credit.as_deref() {
                Some("INELIGIBLE") => record.blocked += one,
                Some("UNREVIEWED") => record.unreviewed += one,
                _ => {}
            }
        }
    }
    if problems.is_empty() {
        Ok(records.into_values().collect())
    } else {
        problems.sort();
        problems.dedup();
        Err(problems)
    }
}

// ----------------------------------------------------------------------
// Loading
// ----------------------------------------------------------------------

/// Which documents to load.
#[derive(Debug, Clone)]
pub enum Which {
    /// Every document whose basis date falls in the period.
    In(TaxPeriod),
    /// These documents, whatever their dates.
    These(Vec<Uuid>),
}

fn date_of(row: &QueryResult, name: &str) -> Result<Option<NaiveDate>, CommandError> {
    col::<Option<NaiveDate>>(row, name)
}

fn decimal_of(row: &QueryResult, name: &str) -> Result<Decimal, CommandError> {
    let text: String = col(row, name)?;
    Decimal::from_str(text.trim()).map_err(|_| CommandError::dependency(format!("{name}_decode")))
}

fn opt_uuid(row: &QueryResult, name: &str) -> Result<Option<Uuid>, CommandError> {
    col::<Option<String>>(row, name)?
        .map(|v| uuid_of(&v, name))
        .transpose()
}

/// A document's own registration is on its facts, else on its tax rows. One
/// recorded under another India registration is that registration's, and is
/// not loaded here at all.
const HEADER_SQL: &str = "SELECT h.header_id::text AS header_id, h.document_kind, h.status, \
        h.document_number, h.series_id::text AS series_id, h.fiscal_year_key, h.sequence_number, \
        h.issue_date, h.accounting_date, h.currency, h.gross_total::text AS gross_total, \
        h.snapshot_digest, h.row_version, h.journal_id::text AS journal_id, \
        h.void_journal_id::text AS void_journal_id, h.issued_at::text AS issued_at, \
        h.party_id::text AS party_id, p.display_name AS party_name, p.tax_treatment, \
        h.original_header_id::text AS original_header_id, \
        o.document_number AS original_number, o.gross_total::text AS original_gross, \
        COALESCE(o.issue_date, o.accounting_date) AS original_date, \
        COALESCE(f.registration_id, x.registration_id)::text AS registration_id, \
        f.header_id IS NOT NULL AS has_facts, f.supply_type, \
        COALESCE(f.place_of_supply, fo.place_of_supply) AS place_of_supply, \
        f.reverse_charge, f.document_title, f.counterparty_gstin, f.counterparty_treatment, \
        f.counterparty_snapshot->>'name' AS facts_party, f.line_facts::text AS line_facts, \
        b.vendor_reference, b.vendor_invoice_date, \
        EXISTS (SELECT 1 FROM commercial_lines_v2 c WHERE c.header_id = h.header_id \
                AND c.tax_determination->>'outcome' = 'attested') AS is_claim \
     FROM commercial_headers_v2 h \
     LEFT JOIN commercial_document_gst_facts f ON f.header_id = h.header_id \
     LEFT JOIN LATERAL ( \
         SELECT t.registration_id FROM commercial_line_taxes t \
         JOIN tenant_tax_registrations r ON r.id = t.registration_id \
         WHERE t.header_id = h.header_id AND r.pack_id = 'in-gst' \
         ORDER BY (t.registration_id = $2::uuid) DESC LIMIT 1) x ON TRUE \
     LEFT JOIN parties p ON p.party_id = h.party_id \
     LEFT JOIN commercial_headers_v2 o ON o.header_id = h.original_header_id \
     LEFT JOIN commercial_document_gst_facts fo ON fo.header_id = h.original_header_id \
     LEFT JOIN ap_bills b ON b.header_id = h.header_id AND b.entity_id = h.entity_id \
     WHERE h.entity_id = $1::uuid AND h.status IN ('ISSUED', 'VOID') \
       AND h.document_kind = ANY($3::text[]) \
       AND COALESCE(f.registration_id, x.registration_id, $2::uuid) = $2::uuid";

/// What today's records say about a party whose documents froze no facts.
#[derive(Default)]
struct PartyToday {
    gstin: Option<String>,
    /// The state of its shipping, billing or registered address, or `96`.
    place: Option<String>,
}

async fn parties_today(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    ids: Vec<String>,
) -> Result<HashMap<String, PartyToday>, CommandError> {
    let mut out: HashMap<String, PartyToday> = HashMap::new();
    if ids.is_empty() {
        return Ok(out);
    }
    for row in tx
        .query_all(stmt(
            "SELECT party_id::text AS party_id, identity_value FROM party_tax_identities \
             WHERE entity_id = $1::uuid AND party_id::text = ANY($2::text[]) \
               AND jurisdiction = 'IN' AND upper(identity_type) = 'GSTIN'",
            vec![entity_id.to_string().into(), ids.clone().into()],
        ))
        .await
        .map_err(CommandError::storage)?
    {
        let gstin = normalize_identity_value(&col::<String>(&row, "identity_value")?);
        if gstin_parts(&gstin).is_some() {
            out.entry(col(&row, "party_id")?).or_default().gstin = Some(gstin);
        }
    }
    // The first address that names a place wins, goods before paperwork.
    for row in tx
        .query_all(stmt(
            "SELECT party_id::text AS party_id, region, country_code FROM party_addresses \
             WHERE entity_id = $1::uuid AND party_id::text = ANY($2::text[]) AND is_primary \
             ORDER BY party_id, array_position( \
                 ARRAY['SHIPPING', 'BILLING', 'REGISTERED']::text[], address_kind::text), \
                 created_at, address_id",
            vec![entity_id.to_string().into(), ids.into()],
        ))
        .await
        .map_err(CommandError::storage)?
    {
        let country: Option<String> = col(&row, "country_code")?;
        let region: Option<String> = col(&row, "region")?;
        let place = match country.as_deref() {
            Some(c) if !c.is_empty() && c != "IN" => Some(OUTSIDE_INDIA.to_string()),
            _ => region
                .as_deref()
                .and_then(state_code_for_region)
                .map(str::to_string),
        };
        let party = out.entry(col(&row, "party_id")?).or_default();
        if party.place.is_none() {
            party.place = place;
        }
    }
    Ok(out)
}

/// What a document froze about each line.
#[derive(Debug, Default, Deserialize)]
struct LineFacts {
    line_id: String,
    is_service: Option<bool>,
    hsn_sac: Option<String>,
    uqc: Option<String>,
}

async fn load_taxes(
    tx: &DatabaseTransaction,
    ids: &[String],
) -> Result<HashMap<String, Vec<(QueryTax, LineTax)>>, CommandError> {
    let mut out: HashMap<String, Vec<(QueryTax, LineTax)>> = HashMap::new();
    for row in tx
        .query_all(stmt(
            "SELECT line_id::text AS line_id, component_name, rate, tax_amount::text AS amount, \
                    registration_id::text AS registration_id, jurisdiction, charge_basis, \
                    hsn_sac, tax_category, itc_eligibility \
             FROM commercial_line_taxes \
             WHERE header_id = ANY($1::text[]::uuid[]) \
             ORDER BY header_id, line_id, component_ordinal",
            vec![ids.to_vec().into()],
        ))
        .await
        .map_err(CommandError::storage)?
    {
        let tax = LineTax {
            component: col(&row, "component_name")?,
            rate: decimal_of(&row, "rate")?,
            amount: decimal_of(&row, "amount")?,
            registration_id: opt_uuid(&row, "registration_id")?,
            jurisdiction: col::<Option<String>>(&row, "jurisdiction")?.filter(|j| !j.is_empty()),
            reverse_charge: col::<String>(&row, "charge_basis")? == "REVERSE_CHARGE",
            credit: col(&row, "itc_eligibility")?,
        };
        let stamped = QueryTax {
            hsn: col(&row, "hsn_sac")?,
            category: col(&row, "tax_category")?,
        };
        out.entry(col(&row, "line_id")?)
            .or_default()
            .push((stamped, tax));
    }
    Ok(out)
}

/// What a tax row says about its line's item.
struct QueryTax {
    hsn: Option<String>,
    category: Option<String>,
}

/// The documents of one registration, oldest number first. Refused rather than
/// cut short when there are more than [`MAX_DOCUMENTS`].
pub async fn load(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    own: &Registration,
    kinds: &[DocKind],
    which: &Which,
) -> Result<Vec<Doc>, CommandError> {
    let kinds: Vec<String> = kinds.iter().map(|k| k.as_str().to_string()).collect();
    let mut values: Vec<sea_orm::Value> = vec![
        entity_id.to_string().into(),
        own.id.to_string().into(),
        kinds.into(),
    ];
    let filter = match which {
        Which::In(period) => {
            values.push(period.start().into());
            values.push(period.end().into());
            "AND (CASE WHEN h.document_kind IN ('INVOICE', 'CREDIT_NOTE') \
                  THEN COALESCE(h.issue_date, h.accounting_date) \
                  ELSE h.accounting_date END) BETWEEN $4 AND $5"
        }
        Which::These(ids) => {
            if ids.is_empty() {
                return Ok(Vec::new());
            }
            let ids: Vec<String> = ids.iter().map(Uuid::to_string).collect();
            values.push(ids.into());
            "AND h.header_id = ANY($4::text[]::uuid[])"
        }
    };
    let rows = tx
        .query_all(stmt(
            &format!(
                "{HEADER_SQL} {filter} \
                 ORDER BY h.document_kind, h.document_number, h.header_id LIMIT {}",
                MAX_DOCUMENTS + 1
            ),
            values,
        ))
        .await
        .map_err(CommandError::storage)?;
    if rows.len() > MAX_DOCUMENTS {
        return Err(CommandError::forbidden(format!(
            "period_too_large:{MAX_DOCUMENTS}"
        )));
    }
    let mut ids = Vec::with_capacity(rows.len());
    let mut without_facts = BTreeSet::new();
    for row in &rows {
        ids.push(col::<String>(row, "header_id")?);
        if !col::<bool>(row, "has_facts")? {
            without_facts.extend(col::<Option<String>>(row, "party_id")?);
        }
    }
    let parties = parties_today(tx, entity_id, without_facts.into_iter().collect()).await?;
    let mut taxes = load_taxes(tx, &ids).await?;
    let mut facts: HashMap<String, LineFacts> = HashMap::new();
    for row in &rows {
        if let Some(text) = col::<Option<String>>(row, "line_facts")? {
            let list: Vec<LineFacts> = serde_json::from_str(&text)
                .map_err(|_| CommandError::dependency("line_facts_decode"))?;
            facts.extend(list.into_iter().map(|f| (f.line_id.clone(), f)));
        }
    }
    let mut lines: HashMap<String, Vec<Line>> = HashMap::new();
    let mut derived: HashMap<String, BTreeSet<&'static str>> = HashMap::new();
    for row in tx
        .query_all(stmt(
            "SELECT l.header_id::text AS header_id, l.line_id::text AS line_id, l.ordinal, \
                    l.net_amount::text AS net, l.quantity::text AS quantity, \
                    l.tax_determination->>'item_category' AS category, \
                    (l.detail->'supplier_invoice')::text AS supplier, \
                    c.hsn_sac AS item_hsn, c.tax_category AS item_category, c.item_kind, \
                    u.gst_uqc \
             FROM commercial_lines_v2 l \
             LEFT JOIN catalog_items c ON c.catalog_item_id = l.catalog_item_id \
             LEFT JOIN units_of_measure u ON u.entity_id = l.entity_id \
                  AND u.uom_code = COALESCE(l.uom_code, c.uom_code) \
             WHERE l.header_id = ANY($1::text[]::uuid[]) \
             ORDER BY l.header_id, l.ordinal",
            vec![ids.clone().into()],
        ))
        .await
        .map_err(CommandError::storage)?
    {
        let header: String = col(&row, "header_id")?;
        let id: String = col(&row, "line_id")?;
        let stamped = taxes.remove(&id).unwrap_or_default();
        let frozen = facts.remove(&id);
        let today = derived.entry(header.clone()).or_default();
        let hsn = match frozen
            .as_ref()
            .and_then(|f| f.hsn_sac.clone())
            .or_else(|| stamped.iter().find_map(|(s, _)| s.hsn.clone()))
        {
            Some(hsn) => Some(hsn),
            None => {
                let now: Option<String> = col(&row, "item_hsn")?;
                if now.is_some() {
                    today.insert("hsn_sac");
                }
                now
            }
        };
        let category = match col::<Option<String>>(&row, "category")?
            .or_else(|| stamped.iter().find_map(|(s, _)| s.category.clone()))
        {
            Some(category) => Some(category),
            None => col(&row, "item_category")?,
        };
        let is_service = match &frozen {
            Some(f) => f.is_service,
            None => col::<Option<String>>(&row, "item_kind")?.map(|k| k == "SERVICE"),
        };
        let uqc = match frozen.and_then(|f| f.uqc) {
            Some(uqc) => Some(uqc),
            None => {
                let now: Option<String> = col(&row, "gst_uqc")?;
                if now.is_some() {
                    today.insert("unit_code");
                }
                now
            }
        };
        let supplier = col::<Option<String>>(&row, "supplier")?
            .map(|text| serde_json::from_str(&text))
            .transpose()
            .map_err(|_| CommandError::dependency("supplier_invoice_decode"))?;
        lines.entry(header).or_default().push(Line {
            ordinal: col(&row, "ordinal")?,
            net: decimal_of(&row, "net")?,
            quantity: decimal_of(&row, "quantity")?,
            hsn,
            uqc,
            is_service,
            category,
            taxes: stamped.into_iter().map(|(_, t)| t).collect(),
            supplier,
        });
    }
    rows.iter()
        .map(|row| {
            let id: String = col(row, "header_id")?;
            let own_lines = lines.remove(&id).unwrap_or_default();
            let today = derived.remove(&id).unwrap_or_default();
            doc_from(row, &id, own_lines, today, &parties)
        })
        .collect()
}

fn doc_from(
    row: &QueryResult,
    id: &str,
    lines: Vec<Line>,
    mut derived: BTreeSet<&'static str>,
    parties: &HashMap<String, PartyToday>,
) -> Result<Doc, CommandError> {
    let kind = DocKind::parse(&col::<String>(row, "document_kind")?)
        .ok_or_else(|| CommandError::dependency("document_kind_decode"))?;
    let accounting_date = date_of(row, "accounting_date")?;
    let issue_date = date_of(row, "issue_date")?;
    let any_date = accounting_date
        .or(issue_date)
        .ok_or_else(|| CommandError::dependency("document_date_missing"))?;
    let party_name: Option<String> = col(row, "party_name")?;
    let igst = lines
        .iter()
        .flat_map(|l| &l.taxes)
        .any(|t| t.component == "IGST" && !t.amount.is_zero());
    let (party, gstin, treatment, supply_type, place_of_supply, reverse_charge, title);
    if col::<bool>(row, "has_facts")? {
        party = col::<Option<String>>(row, "facts_party")?.or(party_name);
        gstin = col::<Option<String>>(row, "counterparty_gstin")?;
        treatment =
            col::<Option<String>>(row, "counterparty_treatment")?.map(|t| t.to_ascii_lowercase());
        supply_type = col::<String>(row, "supply_type")?;
        place_of_supply = col::<Option<String>>(row, "place_of_supply")?;
        reverse_charge = col::<bool>(row, "reverse_charge")?;
        title = col::<String>(row, "document_title")?;
    } else {
        let now = col::<Option<String>>(row, "party_id")?.and_then(|p| parties.get(&p));
        party = party_name;
        gstin = now.and_then(|p| p.gstin.clone());
        treatment = col::<Option<String>>(row, "tax_treatment")?
            .map(|t| t.trim().to_ascii_lowercase())
            .filter(|t| !t.is_empty())
            .or_else(|| gstin.is_some().then(|| "registered".to_string()));
        place_of_supply = if treatment.as_deref() == Some("overseas") {
            Some(OUTSIDE_INDIA.to_string())
        } else {
            gstin
                .as_deref()
                .and_then(gstin_parts)
                .map(|(state, _)| state.to_string())
                .or_else(|| now.and_then(|p| p.place.clone()))
        };
        let abroad = place_of_supply.as_deref() == Some(OUTSIDE_INDIA);
        supply_type = match (treatment.as_deref(), abroad, igst) {
            (Some("sez"), _, true) => "SEZWP",
            (Some("sez"), _, false) => "SEZWOP",
            (_, true, true) => "EXPWP",
            (_, true, false) => "EXPWOP",
            (Some("unregistered"), ..) => "B2C",
            _ if gstin.is_some() => "B2B",
            _ => "B2C",
        }
        .to_string();
        reverse_charge = lines
            .iter()
            .flat_map(|l| &l.taxes)
            .any(|t| t.reverse_charge);
        title = String::new();
        derived.extend(["counterparty", "place_of_supply"]);
    }
    let original = match opt_uuid(row, "original_header_id")? {
        Some(header_id) => match (
            col::<Option<String>>(row, "original_number")?,
            date_of(row, "original_date")?,
        ) {
            (Some(number), Some(date)) => Some(Original {
                header_id,
                number,
                date,
                gross: decimal_of(row, "original_gross")?,
            }),
            _ => None,
        },
        None => None,
    };
    let supplier_ref = match (
        col::<Option<String>>(row, "vendor_reference")?,
        date_of(row, "vendor_invoice_date")?,
    ) {
        (Some(number), Some(date)) => Some(SupplierRef { number, date }),
        _ => None,
    };
    Ok(Doc {
        header_id: uuid_of(id, "header_id")?,
        kind,
        void: col::<String>(row, "status")? == "VOID",
        number: col::<Option<String>>(row, "document_number")?.unwrap_or_default(),
        series_id: opt_uuid(row, "series_id")?,
        fiscal_year: col(row, "fiscal_year_key")?,
        sequence: col(row, "sequence_number")?,
        issue_date: issue_date.unwrap_or(any_date),
        accounting_date: any_date,
        currency: col(row, "currency")?,
        gross: decimal_of(row, "gross_total")?,
        party: party.unwrap_or_default(),
        gstin,
        treatment,
        supply_type,
        // A code GST does not know is no place at all.
        place_of_supply: place_of_supply.filter(|p| p == OUTSIDE_INDIA || state_name(p).is_some()),
        reverse_charge,
        title,
        registration_id: opt_uuid(row, "registration_id")?,
        journal_id: opt_uuid(row, "journal_id")?,
        void_journal_id: opt_uuid(row, "void_journal_id")?,
        issued_at: col(row, "issued_at")?,
        snapshot_digest: col(row, "snapshot_digest")?,
        row_version: col(row, "row_version")?,
        original,
        supplier_ref,
        is_claim: col(row, "is_claim")?,
        derived,
        lines,
    })
}
