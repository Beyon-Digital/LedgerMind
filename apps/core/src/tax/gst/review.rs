//! Evidence-backed return working papers. Section labels follow GST portal manuals;
//! these are review exports, never a portal upload schema or a filing instruction.
use super::*;
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum OutwardTreatment {
    #[default]
    Unclassified,
    DomesticTaxable,
    ExportWithTax,
    ExportWithoutTax,
    SezWithTax,
    SezWithoutTax,
    DeemedExport,
    NilRated,
    Exempt,
    NonGst,
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PurchaseCategory {
    #[default]
    Regular,
    ImportServices,
    ImportGoods,
    Isd,
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ItcEligibility {
    #[default]
    Unreviewed,
    Eligible,
    Ineligible,
}
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ItcConditions {
    pub business_use: bool,
    pub goods_or_services_received: bool,
    pub valid_tax_document: bool,
    pub supplier_tax_paid: bool,
    pub return_furnished: bool,
    pub within_time_limit: bool,
    pub not_blocked: bool,
    pub payment_rule_satisfied: bool,
}
impl ItcConditions {
    pub fn confirmed(&self) -> bool {
        self.business_use
            && self.goods_or_services_received
            && self.valid_tax_document
            && self.supplier_tax_paid
            && self.return_furnished
            && self.within_time_limit
            && self.not_blocked
            && self.payment_rule_satisfied
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InrValuation {
    pub taxable_amount: String,
    pub cgst: String,
    pub sgst: String,
    pub igst: String,
    pub cess: String,
    pub exchange_rate: String,
    pub valuation_date: String,
    pub source_ref: String,
    #[serde(default)]
    pub confirmed: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Gstr2bRecord {
    pub source_ref: String,
    pub supplier_gstin: String,
    pub invoice_number: String,
    pub document_date: String,
    pub kind: RecordKind,
    pub taxable_amount: String,
    pub cgst: String,
    pub sgst: String,
    pub igst: String,
    pub cess: String,
    pub itc_available: bool,
    #[serde(default)]
    pub reverse_charge: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Gstr2b {
    pub source_ref: String,
    pub period: String,
    pub gstin: String,
    #[serde(default)]
    pub complete: bool,
    #[serde(default)]
    pub unsupported_tables: Vec<String>,
    pub records: Vec<Gstr2bRecord>,
}
fn bounded_ref(s: &str) -> bool {
    !s.trim().is_empty() && s.len() <= 512
}
fn positive_rate(s: &str) -> bool {
    let parts: Vec<_> = s.split('.').collect();
    parts.len() <= 2
        && !parts[0].is_empty()
        && parts[0].len() <= 12
        && parts[0].bytes().all(|b| b.is_ascii_digit())
        && parts
            .get(1)
            .is_none_or(|p| !p.is_empty() && p.len() <= 12 && p.bytes().all(|b| b.is_ascii_digit()))
        && Decimal::from_str(s).is_ok_and(|n| n > Decimal::ZERO)
}
fn state_code(s: &str) -> bool {
    s.len() == 2
        && s.bytes().all(|b| b.is_ascii_digit())
        && s.parse::<u8>()
            .is_ok_and(|n| (1..=38).contains(&n) || n == 96 || n == 97 || n == 99)
}
fn values(a: [&str; 5]) -> Result<[Decimal; 5], CommandError> {
    let mut out = [Decimal::ZERO; 5];
    for (i, s) in a.iter().enumerate() {
        out[i] = money(s)?;
    }
    if out[3] > Decimal::ZERO && (out[1] > Decimal::ZERO || out[2] > Decimal::ZERO) {
        return Err(invalid("record", "review mixed IGST and CGST/SGST"));
    }
    Ok(out)
}
pub(super) fn validate_record(r: &GstRecord) -> Result<(), CommandError> {
    if !r.counterparty_gstin.is_empty() && !valid_gstin(&r.counterparty_gstin) {
        return Err(invalid(
            "counterparty_gstin",
            "check the supplier/customer GSTIN",
        ));
    }
    if !r.place_of_supply.is_empty() && !state_code(&r.place_of_supply) {
        return Err(invalid("place_of_supply", "use a two-digit GST state code"));
    }
    if !r.invoice_value.is_empty() {
        money(&r.invoice_value)?;
    }
    if !r.tax_rate.is_empty() && money(&r.tax_rate)? > Decimal::from(100) {
        return Err(invalid("tax_rate", "use an exact GST percentage up to 100"));
    }
    if r.rcm_payment_ref.len() > 512 {
        return Err(invalid("rcm_payment_ref", "reference too long"));
    }
    if r.rcm_tax_paid && (!r.reverse_charge || !bounded_ref(&r.rcm_payment_ref)) {
        return Err(invalid(
            "rcm_payment_ref",
            "attach evidence of the reverse-charge tax payment",
        ));
    }
    if let Some(v) = &r.inr_valuation {
        if r.currency == "INR" {
            return Err(invalid(
                "inr_valuation",
                "use the original INR amounts for an INR document",
            ));
        }
        values([&v.taxable_amount, &v.cgst, &v.sgst, &v.igst, &v.cess])?;
        if !positive_rate(&v.exchange_rate) || !bounded_ref(&v.source_ref) {
            return Err(invalid(
                "inr_valuation",
                "add the positive exchange rate and valuation source",
            ));
        }
        date("valuation_date", &v.valuation_date)?;
    }
    Ok(())
}
fn key(gstin: &str, num: &str, dt: &str, kind: RecordKind) -> (String, String, String, u8) {
    (
        gstin.to_string(),
        num.trim().to_ascii_uppercase(),
        dt.to_string(),
        if kind == RecordKind::PurchaseCredit {
            1
        } else {
            0
        },
    )
}
pub(super) fn validate_statement(input: &SaveDraft) -> Result<(), CommandError> {
    if let Some(s) = &input.gstr2b {
        period_start(&s.period)?;
        if s.period != input.period || s.gstin != input.gstin || !valid_gstin(&s.gstin) {
            return Err(invalid(
                "gstr2b",
                "the statement must match this return month and GSTIN",
            ));
        }
        if !bounded_ref(&s.source_ref) || s.records.len() > MAX_ROWS {
            return Err(invalid(
                "gstr2b",
                "add a source and at most 10,000 statement records",
            ));
        }
        if s.unsupported_tables.len() > 32
            || s.unsupported_tables
                .iter()
                .any(|n| n.is_empty() || n.len() > 64)
        {
            return Err(invalid("gstr2b", "unsupported-table names must be bounded"));
        }
        if s.complete && !s.unsupported_tables.is_empty() {
            return Err(invalid("gstr2b", "this import omits nonempty statement tables; import their supported evidence before confirming completeness"));
        }
        let mut seen = BTreeSet::new();
        for r in &s.records {
            if !bounded_ref(&r.source_ref)
                || !valid_gstin(&r.supplier_gstin)
                || r.invoice_number.trim().is_empty()
                || r.invoice_number.len() > 100
                || !matches!(r.kind, RecordKind::Purchase | RecordKind::PurchaseCredit)
            {
                return Err(invalid(
                    "gstr2b",
                    "check statement sources, supplier GSTIN and document identity",
                ));
            }
            date("gstr2b.document_date", &r.document_date)?;
            values([&r.taxable_amount, &r.cgst, &r.sgst, &r.igst, &r.cess])?;
            if !seen.insert(key(
                &r.supplier_gstin,
                &r.invoice_number,
                &r.document_date,
                r.kind,
            )) {
                return Err(invalid(
                    "gstr2b",
                    "duplicate statement identity; amendments need separate review",
                ));
            }
        }
    }
    Ok(())
}
pub(super) fn amounts(r: &GstRecord) -> Result<Option<[Decimal; 5]>, CommandError> {
    if !r.reviewed {
        return Ok(None);
    }
    if r.currency == "INR" {
        return values([&r.taxable_amount, &r.cgst, &r.sgst, &r.igst, &r.cess]).map(Some);
    }
    match r.inr_valuation.as_ref().filter(|v| v.confirmed) {
        Some(v) => values([&v.taxable_amount, &v.cgst, &v.sgst, &v.igst, &v.cess]).map(Some),
        None => Ok(None),
    }
}
fn totals(a: [Decimal; 5]) -> Value {
    json!({"taxable_amount":crate::render::format_money(&a[0]),"cgst":crate::render::format_money(&a[1]),"sgst":crate::render::format_money(&a[2]),"igst":crate::render::format_money(&a[3]),"cess":crate::render::format_money(&a[4])})
}
fn add(target: &mut [Decimal; 5], a: [Decimal; 5], sign: Decimal) -> Result<(), CommandError> {
    for i in 0..5 {
        target[i] = target[i]
            .checked_add(a[i] * sign)
            .ok_or_else(|| invalid("totals", "decimal overflow"))?;
    }
    Ok(())
}
fn signed(r: &GstRecord) -> Decimal {
    if matches!(r.kind, RecordKind::SaleCredit | RecordKind::PurchaseCredit) {
        -Decimal::ONE
    } else {
        Decimal::ONE
    }
}
/// What the outward section rules read of one record.
#[derive(Debug, Clone, Copy)]
pub(in crate::tax) struct SectionFacts<'a> {
    pub treatment: OutwardTreatment,
    pub credit_note: bool,
    /// Two-digit state code, `96` for a place outside India, or empty.
    pub place_of_supply: &'a str,
    pub counterparty_gstin: &'a str,
    /// The whole invoice value as decimal text, or empty.
    pub invoice_value: &'a str,
    /// Taxable value, CGST, SGST, IGST and cess, once they are known.
    pub amounts: Option<[Decimal; 5]>,
    pub business_gstin: &'a str,
    /// The month the record is reported in, `YYYY-MM`.
    pub month: &'a str,
}
/// The GSTR-1 and GSTR-3B tables a draft record belongs to.
fn section(r: &GstRecord, input: &SaveDraft) -> Result<(&'static str, &'static str), &'static str> {
    section_of(&SectionFacts {
        treatment: r.outward_treatment,
        credit_note: r.kind == RecordKind::SaleCredit,
        place_of_supply: &r.place_of_supply,
        counterparty_gstin: &r.counterparty_gstin,
        invoice_value: &r.invoice_value,
        amounts: amounts(r).ok().flatten(),
        business_gstin: &input.gstin,
        month: &input.period,
    })
}
/// The GSTR-1 and GSTR-3B tables an outward record belongs to, or what is
/// missing to say so.
pub(in crate::tax) fn section_of(
    r: &SectionFacts<'_>,
) -> Result<(&'static str, &'static str), &'static str> {
    use OutwardTreatment::*;
    let treatment = r.treatment;
    if treatment == Unclassified {
        return Err("Choose the outward supply treatment");
    }
    if matches!(treatment, DomesticTaxable | DeemedExport) && r.place_of_supply.is_empty() {
        return Err("Add the place of supply");
    }
    if treatment == DomesticTaxable {
        let own_state = r.business_gstin.get(..2).ok_or("Add the business GSTIN")?;
        if own_state.is_empty() || matches!(r.place_of_supply, "96" | "99") {
            return Err("Review the domestic place of supply and business GSTIN");
        }
        if let Some(a) = r.amounts {
            let intra = own_state == r.place_of_supply;
            if (intra && (a[3] != Decimal::ZERO || a[1] != a[2]))
                || (!intra && (a[1] != Decimal::ZERO || a[2] != Decimal::ZERO))
            {
                return Err("Review tax components against the domestic place of supply");
            }
        }
    }
    if matches!(
        treatment,
        NilRated | Exempt | NonGst | ExportWithoutTax | SezWithoutTax
    ) && r
        .amounts
        .is_some_and(|a| a[1..].iter().any(|n| *n != Decimal::ZERO))
    {
        return Err("This treatment should not carry output tax; review the document");
    }
    if r.credit_note {
        if r.counterparty_gstin.is_empty() && !matches!(treatment, ExportWithTax | ExportWithoutTax)
        {
            return Err("Unregistered credit notes need the original B2CL/B2CS treatment reviewed");
        }
        return Ok((
            if r.counterparty_gstin.is_empty() {
                "9B-CDNUR"
            } else {
                "9B-CDNR"
            },
            match treatment {
                ExportWithTax | ExportWithoutTax | SezWithTax | SezWithoutTax => "3.1(b)",
                NilRated | Exempt => "3.1(c)",
                NonGst => "3.1(e)",
                _ => "3.1(a)",
            },
        ));
    }
    Ok(match treatment {
        ExportWithTax | ExportWithoutTax => ("6A-EXP", "3.1(b)"),
        SezWithTax | SezWithoutTax => {
            if r.counterparty_gstin.is_empty() {
                return Err("SEZ supply needs the recipient GSTIN");
            }
            ("6B-SEZ", "3.1(b)")
        }
        DeemedExport => {
            if r.counterparty_gstin.is_empty() {
                return Err("Deemed export needs the recipient GSTIN");
            }
            ("6C-DE", "3.1(a)")
        }
        NilRated | Exempt => ("8-NIL-EXEMPT", "3.1(c)"),
        NonGst => ("8-NON-GST", "3.1(e)"),
        DomesticTaxable => {
            if !r.counterparty_gstin.is_empty() {
                ("4-B2B", "3.1(a)")
            } else {
                if r.business_gstin.is_empty() {
                    return Err("Add the business GSTIN to identify intra/inter-state sales");
                }
                let interstate = r.place_of_supply != &r.business_gstin[..2];
                let threshold = if r.month >= "2024-08" {
                    Decimal::from(100000)
                } else {
                    Decimal::from(250000)
                };
                if interstate && r.invoice_value.is_empty() {
                    return Err("Add the complete INR invoice value for B2C classification");
                }
                if interstate && money(r.invoice_value).is_ok_and(|v| v > threshold) {
                    ("5-B2CL", "3.1(a)")
                } else {
                    ("7-B2CS", "3.1(a)")
                }
            }
        }
        Unclassified => return Err("Choose the outward supply treatment"),
    })
}
pub(in crate::tax) fn label(code: &str) -> &str {
    match code {
        "4-B2B" => "Taxable sales to registered customers",
        "5-B2CL" => "Inter-state consumer invoices above the period threshold",
        "7-B2CS" => "Other consumer sales",
        "6A-EXP" => "Exports",
        "6B-SEZ" => "Supplies to SEZ",
        "6C-DE" => "Deemed exports",
        "8-NIL-EXEMPT" => "Nil-rated and exempt sales",
        "8-NON-GST" => "Non-GST sales",
        "9B-CDNR" => "Credit notes to registered customers",
        "9B-CDNUR" => "Credit notes to unregistered customers and exports",
        "3.1(a)" => "Taxable outward supplies other than zero-rated",
        "3.1(b)" => "Zero-rated outward supplies",
        "3.1(c)" => "Nil-rated and exempt outward supplies",
        "3.1(d)" => "Inward supplies liable to reverse charge",
        "3.1(e)" => "Non-GST outward supplies",
        "4(A)(2)" => "Import of services — candidate ITC after tax payment",
        "4(A)(3)" => "Other reverse-charge supplies — candidate ITC after tax payment",
        "4(A)(5)" => "Other ITC — reconciled and conditions reviewed",
        _ => code,
    }
}
type Sections = BTreeMap<String, (usize, [Decimal; 5])>;
fn add_section(
    map: &mut Sections,
    code: &str,
    a: [Decimal; 5],
    sign: Decimal,
) -> Result<(), CommandError> {
    let (count, target) = map
        .entry(code.to_string())
        .or_insert((0, [Decimal::ZERO; 5]));
    *count += 1;
    add(target, a, sign)
}
fn section_rows(map: Sections) -> Value {
    Value::Array(map.into_iter().map(|(code,(count,a))|json!({"label":label(&code),"code":code,"count":count,"totals":totals(a)})).collect())
}
pub(super) fn prepare(input: &SaveDraft) -> Result<Value, CommandError> {
    let mut gstr1 = Sections::new();
    let mut gstr3b = Sections::new();
    let mut detail = Vec::new();
    let mut unresolved = Vec::new();
    let mut rows = Vec::new();
    let mut used = BTreeSet::new();
    let mut candidate = [Decimal::ZERO; 5];
    let mut liability = [Decimal::ZERO; 5];
    let mut matched = 0;
    let mut missing = 0;
    let mut mismatched = 0;
    let mut unreviewed = 0;
    let statement = input.gstr2b.as_ref();
    let mut all_credit_reviewed = statement.is_some_and(|s| s.complete);
    for r in input.records.iter().filter(|r| !r.excluded) {
        let in_period = r.document_date.starts_with(&input.period);
        let Some(a) = amounts(r)?.filter(|_| in_period) else {
            unresolved.push(json!({"source_ref":r.source_ref,"invoice_number":r.invoice_number,"reason":if !in_period {"Document needs a return-period treatment"}else if !r.reviewed {"Document fields need review"}else{"Foreign document needs a confirmed INR valuation and source"}}));
            if matches!(r.kind, RecordKind::Purchase | RecordKind::PurchaseCredit) {
                all_credit_reviewed = false;
                unreviewed += 1;
            }
            continue;
        };
        if matches!(r.kind, RecordKind::Sale | RecordKind::SaleCredit) {
            match section(r,input) {
                Ok((one,three))=>{
                    add_section(&mut gstr1,one,a,signed(r))?;
                    add_section(&mut gstr3b,three,a,signed(r))?;
                    if matches!(three,"3.1(a)"|"3.1(b)"){add(&mut liability,a,signed(r))?;}
                    detail.push(json!({"section":one,"source_ref":r.source_ref,"invoice_number":r.invoice_number,"document_date":r.document_date,"counterparty_gstin":r.counterparty_gstin,"place_of_supply":r.place_of_supply,"kind":r.kind,"totals":totals(a.map(|n|n*signed(r)))}));
                },
                Err(reason)=>unresolved.push(json!({"source_ref":r.source_ref,"invoice_number":r.invoice_number,"reason":reason})),
            }
            continue;
        }
        if r.reverse_charge {
            add_section(&mut gstr3b, "3.1(d)", a, signed(r))?;
            add(&mut liability, a, signed(r))?;
        }
        let mut status = "MISSING_STATEMENT";
        let mut reason = "Import this month's GSTR-2B before matching regular purchases";
        let mut statement_source: Option<&str> = None;
        let mut match_available = false;
        if r.reverse_charge && r.purchase_category == PurchaseCategory::ImportServices {
            status = "RCM_PAYMENT_REVIEW";
            reason="Import services need INR valuation, tax payment evidence and individual ITC conditions";
            match_available = r.rcm_tax_paid && !r.rcm_payment_ref.is_empty();
        } else if matches!(
            r.purchase_category,
            PurchaseCategory::ImportGoods | PurchaseCategory::Isd
        ) {
            status = "SPECIAL_REVIEW";
            reason="Import-of-goods and ISD documents need their separate statutory evidence and allocation";
        } else if r.counterparty_gstin.is_empty() {
            status = "MISSING_GSTIN";
            reason = "Add the supplier GSTIN to match this purchase";
        } else if r.counterparty_gstin == input.gstin {
            status = "SAME_GSTIN_REVIEW";
            reason = "A document with the recipient's own GSTIN cannot establish ordinary purchase credit";
        } else if let Some(s) = statement {
            let identity = key(
                &r.counterparty_gstin,
                &r.invoice_number,
                &r.document_date,
                r.kind,
            );
            if let Some((i, found)) = s.records.iter().enumerate().find(|(_, n)| {
                key(
                    &n.supplier_gstin,
                    &n.invoice_number,
                    &n.document_date,
                    n.kind,
                ) == identity
            }) {
                let first_match = used.insert(i);
                statement_source = Some(&found.source_ref);
                let expected = values([
                    &found.taxable_amount,
                    &found.cgst,
                    &found.sgst,
                    &found.igst,
                    &found.cess,
                ])?;
                if !first_match {
                    status = "DUPLICATE_MATCH";
                    reason = "This GSTR-2B document was already matched to another record";
                    mismatched += 1;
                } else if expected != a || found.reverse_charge != r.reverse_charge {
                    status = "AMOUNT_MISMATCH";
                    reason = "Invoice and GSTR-2B component amounts or reverse-charge flag differ";
                    mismatched += 1;
                } else if !found.itc_available {
                    status = "ITC_UNAVAILABLE";
                    reason = "GSTR-2B marks this document's ITC unavailable";
                    matched += 1;
                } else {
                    status = "MATCHED";
                    reason="Supplier GSTIN, document number, date, type and exact tax components match";
                    matched += 1;
                    match_available = true;
                }
            } else {
                status = "NOT_IN_2B";
                reason="No exact identity match in the imported GSTR-2B; ask the supplier or review the statement period";
                missing += 1;
            }
        } else {
            missing += 1;
        }
        let eligible = r.itc_eligibility == ItcEligibility::Eligible
            && r.itc_conditions.confirmed()
            && match_available
            && (!r.reverse_charge || r.rcm_tax_paid);
        if eligible {
            add(&mut candidate, a, signed(r))?;
            add_section(
                &mut gstr3b,
                if r.purchase_category == PurchaseCategory::ImportServices {
                    "4(A)(2)"
                } else if r.reverse_charge {
                    "4(A)(3)"
                } else {
                    "4(A)(5)"
                },
                a,
                signed(r),
            )?;
        } else if r.itc_eligibility != ItcEligibility::Ineligible {
            all_credit_reviewed = false;
            unreviewed += 1;
        }
        rows.push(json!({"source_ref":r.source_ref,"invoice_number":r.invoice_number,"status":status,"statement_source_ref":statement_source,"reason":reason,"candidate_eligible":eligible,"eligibility_review":r.itc_eligibility,"conditions_confirmed":r.itc_conditions.confirmed()}));
    }
    let unmatched: Vec<_> = statement
        .map(|s| {
            s.records
                .iter()
                .enumerate()
                .filter(|(i, _)| !used.contains(i))
                .map(|(_, r)| r)
                .collect()
        })
        .unwrap_or_default();
    if !unmatched.is_empty() {
        all_credit_reviewed = false;
    }
    let complete = all_credit_reviewed
        && input.purchases_complete
        && input.registration_confirmed
        && candidate.iter().all(|n| *n >= Decimal::ZERO);
    let eligible = if complete {
        totals(candidate)
    } else {
        Value::Null
    };
    let mut issues=vec!["These are review sections, not a GST portal upload. Confirm amendments, advances, HSN/document summaries, e-commerce supplies, prior-period adjustments, interest and late fees separately."];
    if statement.is_none() {
        issues.push("Import GSTR-2B with the matching recipient GSTIN and month.");
    }
    if statement.is_some_and(|s| !s.complete) {
        issues.push("Confirm that the GSTR-2B import includes every relevant table and document; partial imports cannot establish final ITC.");
    }
    if statement.is_some_and(|s| !s.unsupported_tables.is_empty()) {
        issues.push("The GSTR-2B import contains unsupported nonempty tables. Their documents are not included, so the statement cannot be marked complete.");
    }
    if candidate.iter().any(|n| *n < Decimal::ZERO) {
        issues.push("Credit-note reversals produce a negative component. Review GSTR-3B reversal and carry-forward treatment.");
    }
    if liability.iter().any(|n| *n < Decimal::ZERO) {
        issues.push("Outward credit notes produce a negative liability component. Review the portal's nonnegative liability and adjustment treatment.");
    }
    issues.push("Tax payable is not calculated by subtracting credit components: statutory utilisation order, cash-only reverse charge and existing ledger balances need separate review.");
    Ok(
        json!({"sections":{"gstr1":section_rows(gstr1),"gstr3b":section_rows(gstr3b),"outward_rows":detail,"unresolved":unresolved},"reconciliation":{"statement_loaded":statement.is_some(),"statement_complete":statement.is_some_and(|s|s.complete),"rows":rows,"unmatched_statement":unmatched,"matched":matched,"missing":missing,"mismatched":mismatched,"unreviewed":unreviewed},"credit_candidate":totals(candidate),"credit_eligible":eligible,"liability_before_credit":totals(liability),"issues":issues}),
    )
}
pub(super) fn extend_schema(schema: &mut Value) {
    let rec = &mut schema["properties"]["records"]["items"]["properties"];
    for (name, value) in [
        (
            "counterparty_gstin",
            json!({"type":"string","maxLength":15}),
        ),
        ("place_of_supply", json!({"type":"string","maxLength":2})),
        ("invoice_value", json!({"type":"string"})),
        ("tax_rate", json!({"type":"string"})),
        (
            "outward_treatment",
            json!({"type":"string","enum":["UNCLASSIFIED","DOMESTIC_TAXABLE","EXPORT_WITH_TAX","EXPORT_WITHOUT_TAX","SEZ_WITH_TAX","SEZ_WITHOUT_TAX","DEEMED_EXPORT","NIL_RATED","EXEMPT","NON_GST"]}),
        ),
        (
            "purchase_category",
            json!({"type":"string","enum":["REGULAR","IMPORT_SERVICES","IMPORT_GOODS","ISD"]}),
        ),
        (
            "itc_eligibility",
            json!({"type":"string","enum":["UNREVIEWED","ELIGIBLE","INELIGIBLE"]}),
        ),
        ("rcm_tax_paid", json!({"type":"boolean"})),
        ("rcm_payment_ref", json!({"type":"string","maxLength":512})),
    ] {
        rec[name] = value;
    }
    let mut conditions = json!({"type":"object","additionalProperties":false,"properties":{}});
    for name in [
        "business_use",
        "goods_or_services_received",
        "valid_tax_document",
        "supplier_tax_paid",
        "return_furnished",
        "within_time_limit",
        "not_blocked",
        "payment_rule_satisfied",
    ] {
        conditions["properties"][name] = json!({"type":"boolean"});
    }
    rec["itc_conditions"] = conditions;
    let mut valuation = json!({"type":"object","additionalProperties":false,"required":["taxable_amount","cgst","sgst","igst","cess","exchange_rate","valuation_date","source_ref"],"properties":{"confirmed":{"type":"boolean"}}});
    for name in [
        "taxable_amount",
        "cgst",
        "sgst",
        "igst",
        "cess",
        "exchange_rate",
        "valuation_date",
        "source_ref",
    ] {
        valuation["properties"][name] = json!({"type":"string"});
    }
    rec["inr_valuation"] = valuation;
    let mut statement_record = json!({"type":"object","additionalProperties":false,"required":["source_ref","supplier_gstin","invoice_number","document_date","kind","taxable_amount","cgst","sgst","igst","cess","itc_available"],"properties":{
        "kind":{"type":"string","enum":["PURCHASE","PURCHASE_CREDIT"]},"itc_available":{"type":"boolean"},"reverse_charge":{"type":"boolean"}
    }});
    for name in [
        "source_ref",
        "supplier_gstin",
        "invoice_number",
        "document_date",
        "taxable_amount",
        "cgst",
        "sgst",
        "igst",
        "cess",
    ] {
        statement_record["properties"][name] = json!({"type":"string"});
    }
    schema["properties"]["gstr2b"] = json!({"type":"object","additionalProperties":false,"required":["source_ref","period","gstin","records"],"properties":{"source_ref":{"type":"string","maxLength":512},"period":{"type":"string"},"gstin":{"type":"string"},"complete":{"type":"boolean"},"unsupported_tables":{"type":"array","maxItems":32,"items":{"type":"string","maxLength":64}},"records":{"type":"array","maxItems":MAX_ROWS,"items":statement_record}}});
}

#[cfg(test)]
mod tests {
    use super::*;
    fn row(kind: &str) -> GstRecord {
        serde_json::from_value(json!({"source_ref":"fixture:invoice","invoice_number":"INV/001","document_date":"2026-10-02","counterparty":"Fixture supplier","counterparty_gstin":"27AAACM5586C1ZH","kind":kind,"currency":"INR","taxable_amount":"100.0000","cgst":"0.0000","sgst":"0.0000","igst":"18.0000","cess":"0.0000","reviewed":true})).unwrap()
    }
    fn draft(records: Vec<GstRecord>) -> SaveDraft {
        serde_json::from_value(json!({"period":"2026-10","expected_version":0,"business_name":"Fixture","gstin":"06AAACM5586C1ZL","registration_confirmed":true,"purchases_complete":true,"records":records})).unwrap()
    }
    fn conditions() -> ItcConditions {
        ItcConditions {
            business_use: true,
            goods_or_services_received: true,
            valid_tax_document: true,
            supplier_tax_paid: true,
            return_furnished: true,
            within_time_limit: true,
            not_blocked: true,
            payment_rule_satisfied: true,
        }
    }
    fn statement(r: &GstRecord) -> Gstr2b {
        Gstr2b {
            source_ref: "fixture:2b".into(),
            period: "2026-10".into(),
            gstin: "06AAACM5586C1ZL".into(),
            complete: true,
            unsupported_tables: vec![],
            records: vec![Gstr2bRecord {
                source_ref: "fixture:2b/1".into(),
                supplier_gstin: r.counterparty_gstin.clone(),
                invoice_number: r.invoice_number.clone(),
                document_date: r.document_date.clone(),
                kind: r.kind,
                taxable_amount: r.taxable_amount.clone(),
                cgst: r.cgst.clone(),
                sgst: r.sgst.clone(),
                igst: r.igst.clone(),
                cess: r.cess.clone(),
                itc_available: true,
                reverse_charge: false,
            }],
        }
    }
    #[test]
    fn exact_2b_match_is_not_credit_without_individual_conditions() {
        let mut r = row("PURCHASE");
        r.itc_eligibility = ItcEligibility::Eligible;
        let mut d = draft(vec![r.clone()]);
        d.gstr2b = Some(statement(&r));
        let a = prepare(&d).unwrap();
        assert_eq!(a["reconciliation"]["matched"], 1);
        assert!(a["credit_eligible"].is_null());
        assert_eq!(a["credit_candidate"]["igst"], "0.0000");
        r.itc_conditions = conditions();
        d.records = vec![r];
        let b = prepare(&d).unwrap();
        assert_eq!(b["credit_eligible"]["igst"], "18.0000");
        d.gstr2b.as_mut().unwrap().records[0].igst = "18.0001".into();
        let c = prepare(&d).unwrap();
        assert_eq!(c["reconciliation"]["mismatched"], 1);
        assert!(c["credit_eligible"].is_null());
    }
    #[test]
    fn partial_statement_wrong_recipient_and_duplicates_fail_closed() {
        let mut r = row("PURCHASE");
        r.itc_conditions = conditions();
        r.itc_eligibility = ItcEligibility::Eligible;
        let mut d = draft(vec![r.clone()]);
        d.gstr2b = Some(statement(&r));
        d.gstr2b.as_mut().unwrap().complete = false;
        assert!(prepare(&d).unwrap()["credit_eligible"].is_null());
        d.gstr2b.as_mut().unwrap().gstin = "07AAACM5586C1ZL".into();
        assert!(validate(&d).is_err());
        d.gstr2b = Some(statement(&r));
        let duplicate = d.gstr2b.as_ref().unwrap().records[0].clone();
        d.gstr2b.as_mut().unwrap().records.push(duplicate);
        assert!(validate(&d).is_err());
    }
    #[test]
    fn one_statement_row_cannot_be_reused_or_claimed_as_self_invoice() {
        let mut r = row("PURCHASE");
        r.itc_conditions = conditions();
        r.itc_eligibility = ItcEligibility::Eligible;
        let mut d = draft(vec![r.clone()]);
        d.gstr2b = Some(statement(&r));
        let mut duplicate = r.clone();
        duplicate.source_ref = "fixture:duplicate-source".into();
        duplicate.counterparty = "Alternative display name".into();
        d.records.push(duplicate);
        assert!(validate(&d).is_err());
        let defended = prepare(&d).unwrap();
        assert_eq!(defended["credit_candidate"]["igst"], "18.0000");
        assert_eq!(
            defended["reconciliation"]["rows"][1]["status"],
            "DUPLICATE_MATCH"
        );
        assert!(defended["credit_eligible"].is_null());
        r.counterparty_gstin = d.gstin.clone();
        d.records = vec![r.clone()];
        d.gstr2b = Some(statement(&r));
        let own = prepare(&d).unwrap();
        assert_eq!(own["credit_candidate"]["igst"], "0.0000");
        assert_eq!(
            own["reconciliation"]["rows"][0]["status"],
            "SAME_GSTIN_REVIEW"
        );
        assert!(own["credit_eligible"].is_null());
    }
    #[test]
    fn purchase_credit_reverses_matched_tax_exactly() {
        let mut r = row("PURCHASE_CREDIT");
        r.itc_conditions = conditions();
        r.itc_eligibility = ItcEligibility::Eligible;
        let mut d = draft(vec![r.clone()]);
        d.gstr2b = Some(statement(&r));
        let a = prepare(&d).unwrap();
        assert_eq!(a["credit_candidate"]["igst"], "-18.0000");
        assert_eq!(a["sections"]["gstr3b"][0]["code"], "4(A)(5)");
    }
    #[test]
    fn b2c_threshold_changes_by_period_and_credits_reverse_sections() {
        let mut r = row("SALE");
        r.counterparty_gstin.clear();
        r.outward_treatment = OutwardTreatment::DomesticTaxable;
        r.place_of_supply = "07".into();
        r.invoice_value = "100000.0000".into();
        let mut d = draft(vec![r.clone()]);
        assert_eq!(
            prepare(&d).unwrap()["sections"]["gstr1"][0]["code"],
            "7-B2CS"
        );
        r.invoice_value = "100000.0001".into();
        d.records = vec![r.clone()];
        assert_eq!(
            prepare(&d).unwrap()["sections"]["gstr1"][0]["code"],
            "5-B2CL"
        );
        d.period = "2024-07".into();
        r.document_date = "2024-07-02".into();
        d.records = vec![r.clone()];
        assert_eq!(
            prepare(&d).unwrap()["sections"]["gstr1"][0]["code"],
            "7-B2CS"
        );
        d.period = "2026-10".into();
        r.document_date = "2026-10-02".into();
        r.kind = RecordKind::SaleCredit;
        r.counterparty_gstin = "27AAACM5586C1ZH".into();
        d.records = vec![r];
        assert_eq!(
            prepare(&d).unwrap()["liability_before_credit"]["igst"],
            "-18.0000"
        );
    }
    #[test]
    fn import_services_requires_valuation_and_paid_tax_not_ordinary_2b() {
        let mut r = row("PURCHASE");
        r.currency = "USD".into();
        r.counterparty_gstin.clear();
        r.reverse_charge = true;
        r.purchase_category = PurchaseCategory::ImportServices;
        r.itc_eligibility = ItcEligibility::Eligible;
        r.itc_conditions = conditions();
        let mut d = draft(vec![r.clone()]);
        assert_eq!(prepare(&d).unwrap()["sections"]["gstr3b"], json!([]));
        r.inr_valuation = Some(InrValuation {
            taxable_amount: "8300.0000".into(),
            cgst: "0.0000".into(),
            sgst: "0.0000".into(),
            igst: "1494.0000".into(),
            cess: "0.0000".into(),
            exchange_rate: "83.0000".into(),
            valuation_date: "2026-10-02".into(),
            source_ref: "fixture:exchange-evidence".into(),
            confirmed: true,
        });
        d.records = vec![r.clone()];
        assert_eq!(
            prepare(&d).unwrap()["liability_before_credit"]["igst"],
            "1494.0000"
        );
        assert_eq!(prepare(&d).unwrap()["credit_candidate"]["igst"], "0.0000");
        r.rcm_tax_paid = true;
        r.rcm_payment_ref = "fixture:challan".into();
        d.records = vec![r];
        let a = prepare(&d).unwrap();
        assert_eq!(a["credit_candidate"]["igst"], "1494.0000");
        assert!(a["sections"]["gstr3b"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["code"] == "4(A)(2)"));
    }
}

const OFFLINE_URL: &str =
    "https://tutorial.gst.gov.in/offlineutilities/returns/gst_offline_tool.zip";
const OFFLINE_SHA256: &str = "f0a7d6f66bf71b30e9ecd045a664dda428c8fac239f51127d656e6faac60e312";
const B2B_HEADER: &str = "GSTIN/UIN of Recipient,Receiver Name,Invoice Number,Invoice date,Invoice Value,Place Of Supply,Reverse Charge,Applicable % of Tax Rate,Invoice Type,E-Commerce GSTIN,Rate,Taxable Value,Cess Amount";
const B2CL_HEADER: &str = "Invoice Number,Invoice date,Invoice Value,Place Of Supply,Applicable % of Tax Rate,Rate,Taxable Value,Cess Amount,E-Commerce GSTIN";
const B2CS_HEADER: &str =
    "Type,Place Of Supply,Rate,Applicable % of Tax Rate,Taxable Value,Cess Amount,E-Commerce GSTIN";
const CDNR_HEADER: &str = "GSTIN/UIN of Recipient,Receiver Name,Note Number,Note Date,Note Type,Place Of Supply,Reverse Charge,Note Supply Type,Note Value,Applicable % of Tax Rate,Rate,Taxable Value,Cess Amount";
fn pos_label(code: &str) -> Option<&'static str> {
    Some(match code {
        "01" => "01-Jammu & Kashmir",
        "02" => "02-Himachal Pradesh",
        "03" => "03-Punjab",
        "04" => "04-Chandigarh",
        "05" => "05-Uttarakhand",
        "06" => "06-Haryana",
        "07" => "07-Delhi",
        "08" => "08-Rajasthan",
        "09" => "09-Uttar Pradesh",
        "10" => "10-Bihar",
        "11" => "11-Sikkim",
        "12" => "12-Arunachal Pradesh",
        "13" => "13-Nagaland",
        "14" => "14-Manipur",
        "15" => "15-Mizoram",
        "16" => "16-Tripura",
        "17" => "17-Meghalaya",
        "18" => "18-Assam",
        "19" => "19-West Bengal",
        "20" => "20-Jharkhand",
        "21" => "21-Odisha",
        "22" => "22-Chhattisgarh",
        "23" => "23-Madhya Pradesh",
        "24" => "24-Gujarat",
        "25" => "25-Daman & Diu",
        "26" => "26-Dadra & Nagar Haveli & Daman & Diu",
        "27" => "27-Maharashtra",
        "29" => "29-Karnataka",
        "30" => "30-Goa",
        "31" => "31-Lakshdweep",
        "32" => "32-Kerala",
        "33" => "33-Tamil Nadu",
        "34" => "34-Puducherry",
        "35" => "35-Andaman & Nicobar Islands",
        "36" => "36-Telangana",
        "37" => "37-Andhra Pradesh",
        "38" => "38-Ladakh",
        "97" => "97-Other Territory",
        _ => return None,
    })
}
fn csv_cell(s: &str) -> String {
    if s.contains([',', '"', '\r', '\n']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}
fn csv_row(a: &[String]) -> String {
    a.iter().map(|s| csv_cell(s)).collect::<Vec<_>>().join(",")
}
fn two_places(n: Decimal) -> Option<String> {
    if n.round_dp(2) != n || n.abs() >= Decimal::from(1_000_000_000_u64) {
        return None;
    }
    Some(format!("{:.2}", n))
}
fn supply_type(r: &GstRecord) -> &'static str {
    match r.outward_treatment {
        OutwardTreatment::SezWithTax => "SEZ supplies with payment",
        OutwardTreatment::SezWithoutTax => "SEZ supplies without payment",
        OutwardTreatment::DeemedExport => "Deemed Exp",
        _ => "Regular B2B",
    }
}
fn offline_row(
    r: &GstRecord,
    input: &SaveDraft,
) -> Result<(String, &'static str, Vec<String>), String> {
    if !r.reviewed || r.excluded || !r.document_date.starts_with(&input.period) {
        return Err("Review this outward document and its return period".into());
    }
    let a = amounts(r)
        .map_err(|_| "Review the INR amounts")?
        .ok_or("Confirm the INR valuation")?;
    if r.reverse_charge {
        return Err("Review outward reverse-charge documents in the official tool before exporting their calculated tax".into());
    }
    let (code, _) = section(r, input).map_err(str::to_string)?;
    if !matches!(
        code,
        "4-B2B" | "6B-SEZ" | "6C-DE" | "5-B2CL" | "7-B2CS" | "9B-CDNR"
    ) {
        return Err("This export supports taxable domestic/SEZ/deemed-export sales and registered credit notes. Complete other sections in the official tool".into());
    }
    if r.invoice_number.is_empty()
        || r.invoice_number.len() > 16
        || !r
            .invoice_number
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'/' || b == b'-')
    {
        return Err(
            "Offline import needs a document number of at most 16 letters, numbers, / or -".into(),
        );
    }
    let invoice = money(&r.invoice_value).map_err(|_| "Add the complete INR invoice/note value")?;
    if invoice < a.iter().sum() {
        return Err(
            "Invoice/note value is below the recorded taxable value plus tax components".into(),
        );
    }
    let value=two_places(invoice).ok_or("Offline import needs invoice value within 9 whole digits and exactly representable at two decimals")?;
    let taxable = two_places(a[0])
        .ok_or("Review taxable value precision/range for the official offline tool")?;
    let cess =
        two_places(a[4]).ok_or("Review cess precision/range for the official offline tool")?;
    let rate = money(&r.tax_rate).map_err(|_| "Add the GST rate printed on the invoice")?;
    // This is the bounded single-rate path. Multiple-rate documents need splitting
    // into invoice items in the official tool; never infer a rate from total tax.
    if rate > Decimal::from(100) || rate.scale() > 2 {
        return Err("Review the GST percentage precision/range".into());
    }
    if !matches!(r.outward_treatment, OutwardTreatment::SezWithoutTax) {
        let expected = (a[0] * rate / Decimal::from(100)).round_dp(2);
        let actual = a[1] + a[2] + a[3];
        if actual != expected {
            return Err("Tax components do not match this single GST rate at two decimals. Review line rates and rounding in the official tool".into());
        }
    }
    if a[1..].iter().any(|n| two_places(*n).is_none()) {
        return Err("Review tax component precision/range for the official offline tool".into());
    }
    let pos = pos_label(&r.place_of_supply)
        .ok_or("Choose a place of supply supported by the official template")?
        .to_string();
    if r.outward_treatment == OutwardTreatment::DomesticTaxable {
        let intra = input.gstin[..2] == r.place_of_supply;
        if (intra && (a[3] != Decimal::ZERO || a[1] != a[2]))
            || (!intra && (a[1] != Decimal::ZERO || a[2] != Decimal::ZERO))
        {
            return Err("Tax components do not agree with the place of supply; the official tool would calculate a different split".into());
        }
    }
    let dt = date("document_date", &r.document_date)
        .map_err(|_| "Review the date")?
        .format("%d-%b-%y")
        .to_string();
    // Receiver name is optional in the official template. Reject spreadsheet
    // formula text instead of modifying the user's legal identity silently.
    if r.counterparty.starts_with(['=', '+', '-', '@', '\t', '\r']) {
        return Err("Receiver name starts with a spreadsheet formula prefix; review the name before exporting CSV".into());
    }
    let rate = rate.normalize().to_string();
    let reverse = if r.reverse_charge { "Y" } else { "N" }.to_string();
    let (file, header, row) = match code {
        "4-B2B" | "6B-SEZ" | "6C-DE" => (
            "b2b,sez,de.csv",
            B2B_HEADER,
            vec![
                r.counterparty_gstin.clone(),
                r.counterparty.clone(),
                r.invoice_number.clone(),
                dt,
                value,
                pos,
                reverse,
                String::new(),
                supply_type(r).into(),
                String::new(),
                rate,
                taxable,
                cess,
            ],
        ),
        "5-B2CL" => (
            "b2cl.csv",
            B2CL_HEADER,
            vec![
                r.invoice_number.clone(),
                dt,
                value,
                pos,
                String::new(),
                rate,
                taxable,
                cess,
                String::new(),
            ],
        ),
        "7-B2CS" => (
            "b2cs.csv",
            B2CS_HEADER,
            vec![
                "OE".into(),
                pos,
                rate,
                String::new(),
                taxable,
                cess,
                String::new(),
            ],
        ),
        "9B-CDNR" => (
            "cdnr.csv",
            CDNR_HEADER,
            vec![
                r.counterparty_gstin.clone(),
                r.counterparty.clone(),
                r.invoice_number.clone(),
                dt,
                "C".into(),
                pos,
                reverse,
                supply_type(r).into(),
                value,
                String::new(),
                rate,
                taxable,
                cess,
            ],
        ),
        _ => return Err("Unsupported offline section".into()),
    };
    Ok((file.into(), header, row))
}
pub(in crate::tax) fn offline_export(input: &SaveDraft) -> Result<Value, CommandError> {
    let mut blocked = Vec::new();
    let mut grouped: BTreeMap<String, (&str, Vec<Vec<String>>)> = BTreeMap::new();
    if !input.sales_complete {
        blocked.push(json!({"source_ref":"draft","reason":"Confirm all sales and sales credit notes are included before exporting offline import files"}));
    }
    if !input.registration_confirmed {
        blocked.push(json!({"source_ref":"draft","reason":"Confirm the business GSTIN before exporting offline import files"}));
    }
    for r in input
        .records
        .iter()
        .filter(|r| !r.excluded && matches!(r.kind, RecordKind::Sale | RecordKind::SaleCredit))
    {
        match offline_row(r,input) {
            Ok((file, header, row)) => {
                let target = &mut grouped.entry(file.clone()).or_insert((header, vec![])).1;
                if file == "b2cs.csv" {
                    if let Some(existing) = target.iter_mut().find(|n| n[..4] == row[..4]) {
                        for index in [4, 5] {
                            let sum = Decimal::from_str(&existing[index]).map_err(|_| invalid("offline_export", "invalid accumulated amount"))?
                                .checked_add(Decimal::from_str(&row[index]).map_err(|_| invalid("offline_export", "invalid component amount"))?)
                                .ok_or_else(|| invalid("offline_export", "amount overflow"))?;
                            if let Some(exact) = two_places(sum) { existing[index] = exact; }
                            else { blocked.push(json!({"source_ref":r.source_ref,"reason":"Consolidated B2CS amount exceeds the official template range"})); }
                        }
                    } else { target.push(row); }
                } else { target.push(row); }
            },
            Err(reason)=>blocked.push(json!({"source_ref":r.source_ref,"invoice_number":r.invoice_number,"reason":reason})),
        }
    }
    // Never deliver only a silent subset. All outward records must pass this
    // supported path before any downloadable import files are offered.
    let files: Vec<_> = if blocked.is_empty() {
        grouped.into_iter().map(|(filename,(header,rows))|{
        let mut csv=format!("{header}\r\n");
        for row in &rows {csv.push_str(&csv_row(row));csv.push_str("\r\n");}
        json!({"filename":filename,"section":filename.trim_end_matches(".csv"),"csv":csv,"records":rows.len()})
    }).collect()
    } else {
        vec![]
    };
    Ok(
        json!({"format":"GSTN_OFFLINE_CSV","tool_version":"3.2.4","source_url":OFFLINE_URL,"archive_sha256":OFFLINE_SHA256,"files":files,"blocked":blocked,"complete":false,"instructions":"Import these section-wise CSV files into the official GST Returns Offline Tool. Complete and validate HSN/document summaries, unsupported sections and return adjustments there, then use that tool to generate the portal JSON. This export neither uploads nor files a return."}),
    )
}

#[cfg(test)]
mod offline_tests {
    use super::*;
    fn input() -> SaveDraft {
        serde_json::from_value(json!({"period":"2026-10","expected_version":0,"business_name":"Fixture","gstin":"06AAACM5586C1ZL","registration_confirmed":true,"sales_complete":true,"records":[{"source_ref":"fixture:invoice","invoice_number":"INV/1","document_date":"2026-10-02","counterparty":"Fixture, customer","counterparty_gstin":"27AAACM5586C1ZH","place_of_supply":"07","outward_treatment":"DOMESTIC_TAXABLE","kind":"SALE","invoice_value":"118.00","tax_rate":"18","taxable_amount":"100.00","cgst":"0","sgst":"0","igst":"18.00","cess":"0","reviewed":true}]})).unwrap()
    }
    #[test]
    fn official_b2b_header_exact_amounts_and_no_silent_subset() {
        let mut d = input();
        let result = offline_export(&d).unwrap();
        assert_eq!(result["tool_version"], "3.2.4");
        let csv = result["files"][0]["csv"].as_str().unwrap();
        assert!(csv.starts_with(B2B_HEADER));
        assert!(csv.contains("\"Fixture, customer\",INV/1,02-Oct-26,118.00,07-Delhi,N,,Regular B2B,,18,100.00,0.00\r\n"));
        d.records[0].tax_rate.clear();
        assert_eq!(offline_export(&d).unwrap()["files"], json!([]));
        d.records[0].tax_rate = "18".into();
        d.records[0].igst = "18.0001".into();
        assert_eq!(offline_export(&d).unwrap()["files"], json!([]));
    }
    #[test]
    fn b2cs_aggregates_identical_pos_rate_and_blocks_formula_names() {
        let mut d = input();
        d.records[0].counterparty_gstin.clear();
        let mut other = d.records[0].clone();
        other.invoice_number = "INV/2".into();
        other.source_ref = "fixture:2".into();
        d.records.push(other);
        let result = offline_export(&d).unwrap();
        assert_eq!(result["files"][0]["filename"], "b2cs.csv");
        assert_eq!(result["files"][0]["records"], 1);
        assert!(result["files"][0]["csv"]
            .as_str()
            .unwrap()
            .contains("OE,07-Delhi,18,,200.00,0.00,"));
        d.records[0].counterparty = "=1+1".into();
        assert_eq!(offline_export(&d).unwrap()["files"], json!([]));
    }
}
