//! Evidence-backed advance intake and current-period services-advance review.
//! GSTIN registration pending is not a tax-deferral rule. No ledger effect or filing.
use super::*;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RegistrationStatus {
    #[default]
    Unknown,
    Pending,
    Unregistered,
    Registered,
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SupplyKind {
    #[default]
    Unknown,
    Goods,
    Services,
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AdvanceDisposition {
    #[default]
    Unreviewed,
    Outstanding,
    SamePeriodInvoice,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct GstAdvance {
    pub source_ref: String,
    pub receipt_voucher_number: String,
    pub payment_date: String,
    pub counterparty: String,
    pub counterparty_gstin: String,
    pub registration_status: RegistrationStatus,
    pub supply_kind: SupplyKind,
    pub currency: String,
    pub place_of_supply: String,
    /// Actual money received, inclusive of taxes when the contract says so.
    pub gross_amount: String,
    /// Explicit reviewed tax basis. Never inferred from the receipt amount.
    pub taxable_amount: String,
    pub cgst: String,
    pub sgst: String,
    pub igst: String,
    pub cess: String,
    pub tax_rate: String,
    pub domestic_taxable_confirmed: bool,
    pub disposition: AdvanceDisposition,
    pub linked_invoice_source_ref: String,
    pub reviewed: bool,
    pub excluded: bool,
    pub notes: String,
}
impl Default for GstAdvance {
    fn default() -> Self {
        Self {
            source_ref: String::new(),
            receipt_voucher_number: String::new(),
            payment_date: String::new(),
            counterparty: String::new(),
            counterparty_gstin: String::new(),
            registration_status: RegistrationStatus::Unknown,
            supply_kind: SupplyKind::Unknown,
            currency: inr(),
            place_of_supply: String::new(),
            gross_amount: String::new(),
            taxable_amount: String::new(),
            cgst: String::new(),
            sgst: String::new(),
            igst: String::new(),
            cess: String::new(),
            tax_rate: String::new(),
            domestic_taxable_confirmed: false,
            disposition: AdvanceDisposition::Unreviewed,
            linked_invoice_source_ref: String::new(),
            reviewed: false,
            excluded: false,
            notes: String::new(),
        }
    }
}
fn fields(a: &GstAdvance) -> [&str; 5] {
    [&a.taxable_amount, &a.cgst, &a.sgst, &a.igst, &a.cess]
}
fn values(a: &GstAdvance) -> Result<[Decimal; 5], CommandError> {
    let mut result = [Decimal::ZERO; 5];
    for (i, s) in fields(a).iter().enumerate() {
        result[i] = money(s)?;
    }
    Ok(result)
}
fn sum(a: &[Decimal; 5]) -> Result<Decimal, CommandError> {
    a.iter().try_fold(Decimal::ZERO, |total, n| {
        total
            .checked_add(*n)
            .ok_or_else(|| invalid("advance", "decimal overflow"))
    })
}
fn state(s: &str) -> bool {
    s.len() == 2
        && s.bytes().all(|b| b.is_ascii_digit())
        && s.parse::<u8>()
            .is_ok_and(|n| (1..=38).contains(&n) || n == 97)
}
fn tax_matches(actual: Decimal, expected: Decimal) -> bool {
    actual == expected.round_dp(2)
        || actual == expected.round_dp(4)
        || actual
            == expected
                .round_dp_with_strategy(2, rust_decimal::RoundingStrategy::MidpointAwayFromZero)
        || actual
            == expected
                .round_dp_with_strategy(4, rust_decimal::RoundingStrategy::MidpointAwayFromZero)
}
fn service_values(a: &GstAdvance, input: &SaveDraft) -> Result<[Decimal; 5], CommandError> {
    let amounts = values(a)?;
    if amounts[0] <= Decimal::ZERO {
        return Err(invalid(
            "advance",
            "add the positive taxable basis for the services advance",
        ));
    }
    if input.gstin.is_empty() || !state(&a.place_of_supply) {
        return Err(invalid(
            "advance",
            "confirm the business GSTIN and advance place of supply",
        ));
    }
    let rate = money(&a.tax_rate)?;
    if rate <= Decimal::ZERO || rate > Decimal::from(100) {
        return Err(invalid(
            "advance",
            "add the applicable positive exact GST rate",
        ));
    }
    if money(&a.gross_amount)? != sum(&amounts)? {
        return Err(invalid(
            "advance",
            "gross receipt must equal the explicit taxable amount and tax components",
        ));
    }
    let tax = amounts[0]
        .checked_mul(rate)
        .and_then(|n| n.checked_div(Decimal::from(100)))
        .ok_or_else(|| invalid("advance", "decimal overflow"))?;
    if a.place_of_supply == input.gstin[..2] {
        let half = tax
            .checked_div(Decimal::from(2))
            .ok_or_else(|| invalid("advance", "decimal overflow"))?;
        if amounts[3] != Decimal::ZERO
            || !tax_matches(amounts[1], half)
            || !tax_matches(amounts[2], half)
        {
            return Err(invalid(
                "advance",
                "review the intra-state CGST/SGST split against the rate",
            ));
        }
    } else if amounts[1] != Decimal::ZERO
        || amounts[2] != Decimal::ZERO
        || !tax_matches(amounts[3], tax)
    {
        return Err(invalid(
            "advance",
            "review the inter-state IGST amount against the rate",
        ));
    }
    Ok(amounts)
}
fn linked_invoice<'a>(a: &GstAdvance, input: &'a SaveDraft) -> Result<&'a GstRecord, CommandError> {
    let candidates = input
        .records
        .iter()
        .filter(|r| {
            r.source_ref == a.linked_invoice_source_ref && r.kind == RecordKind::Sale && !r.excluded
        })
        .collect::<Vec<_>>();
    if candidates.len() != 1 {
        return Err(invalid(
            "advance",
            "link exactly one included sales invoice; this source is missing or ambiguous",
        ));
    }
    let invoice = candidates[0];
    if invoice.kind != RecordKind::Sale
        || invoice.excluded
        || !invoice.reviewed
        || !invoice.document_date.starts_with(&input.period)
        || !a.payment_date.starts_with(&input.period)
        || invoice.document_date < a.payment_date
        || invoice.reverse_charge
        || invoice.currency != "INR"
        || a.currency != "INR"
        || invoice.counterparty.trim().to_lowercase() != a.counterparty.trim().to_lowercase()
        || (!a.counterparty_gstin.is_empty() && a.counterparty_gstin != invoice.counterparty_gstin)
    {
        return Err(invalid("advance", "the linked invoice must be reviewed, for this customer and period, and dated on or after the advance"));
    }
    if invoice.outward_treatment != OutwardTreatment::DomesticTaxable
        || !review::prepare(input)?["sections"]["outward_rows"]
            .as_array()
            .is_some_and(|rows| {
                rows.iter()
                    .any(|row| row["source_ref"] == invoice.source_ref)
            })
    {
        return Err(invalid("advance", "the linked domestic invoice must have a resolved return section before the advance is excluded"));
    }
    if invoice.invoice_value.is_empty() {
        return Err(invalid(
            "advance",
            "add the linked invoice's full value before accounting for the advance",
        ));
    }
    if a.place_of_supply != invoice.place_of_supply
        || money(&a.tax_rate)? != money(&invoice.tax_rate)?
    {
        return Err(invalid("advance", "advance and linked invoice must use the same place of supply and GST rate; review changes separately"));
    }
    // A section-resolved invoice is not sufficient: its explicit tax basis,
    // components and full value must also be consistent before it can replace
    // a known advance liability in the same-period schedule.
    let invoice_basis = GstAdvance {
        gross_amount: invoice.invoice_value.clone(),
        taxable_amount: invoice.taxable_amount.clone(),
        cgst: invoice.cgst.clone(),
        sgst: invoice.sgst.clone(),
        igst: invoice.igst.clone(),
        cess: invoice.cess.clone(),
        tax_rate: invoice.tax_rate.clone(),
        place_of_supply: invoice.place_of_supply.clone(),
        ..GstAdvance::default()
    };
    service_values(&invoice_basis, input)?;
    Ok(invoice)
}
pub(super) fn validate(input: &SaveDraft) -> Result<(), CommandError> {
    if input.records.len().saturating_add(input.advances.len()) > MAX_ROWS {
        return Err(invalid(
            "advances",
            "save at most 10,000 documents and advances combined",
        ));
    }
    let mut sources = BTreeSet::new();
    let mut receipts = BTreeSet::new();
    let mut allocations: BTreeMap<&str, [Decimal; 6]> = BTreeMap::new();
    for a in &input.advances {
        if a.source_ref.trim().is_empty()
            || a.source_ref.len() > 512
            || a.receipt_voucher_number.len() > 100
            || a.counterparty.len() > 200
            || a.linked_invoice_source_ref.len() > 512
            || a.notes.len() > 1000
            || ((!a.currency.is_empty() || a.reviewed)
                && (a.currency.len() != 3 || !a.currency.bytes().all(|b| b.is_ascii_uppercase())))
        {
            return Err(invalid(
                "advance",
                "add a bounded source reference and valid currency",
            ));
        }
        if !a.counterparty_gstin.is_empty() && !valid_gstin(&a.counterparty_gstin) {
            return Err(invalid("advance", "check the customer's GSTIN"));
        }
        if !a.place_of_supply.is_empty() && !state(&a.place_of_supply) {
            return Err(invalid(
                "advance",
                "use a valid two-digit place-of-supply state code",
            ));
        }
        if !a.payment_date.is_empty() || a.reviewed {
            date("payment_date", &a.payment_date)?;
        }
        for amount in fields(a)
            .into_iter()
            .chain([a.gross_amount.as_str(), a.tax_rate.as_str()])
        {
            if !amount.is_empty() {
                money(amount)?;
            }
        }
        if !a.excluded && !sources.insert(&a.source_ref) {
            return Err(invalid(
                "advances",
                "the same advance source appears more than once",
            ));
        }
        if !a.excluded
            && !a.receipt_voucher_number.trim().is_empty()
            && !receipts.insert(a.receipt_voucher_number.trim().to_uppercase())
        {
            return Err(invalid("advances", "exclude the duplicate receipt voucher"));
        }
        if a.reviewed && !a.excluded {
            if a.gross_amount.is_empty() || money(&a.gross_amount)? <= Decimal::ZERO {
                return Err(invalid(
                    "advance",
                    "review the payment date and positive receipt amount",
                ));
            }
            if a.registration_status == RegistrationStatus::Registered
                && a.counterparty_gstin.is_empty()
            {
                return Err(invalid("advance", "add the registered customer's GSTIN"));
            }
            if matches!(
                a.registration_status,
                RegistrationStatus::Pending | RegistrationStatus::Unregistered
            ) && !a.counterparty_gstin.is_empty()
            {
                return Err(invalid(
                    "advance",
                    "review the customer registration status and GSTIN together",
                ));
            }
            if a.disposition == AdvanceDisposition::SamePeriodInvoice {
                let invoice = linked_invoice(a, input)?;
                let target = allocations.entry(&a.linked_invoice_source_ref).or_default();
                target[0] = target[0]
                    .checked_add(money(&a.gross_amount)?)
                    .ok_or_else(|| invalid("advance", "allocation overflow"))?;
                if target[0] > money(&invoice.invoice_value)? {
                    return Err(invalid(
                        "advances",
                        "combined advance allocations exceed the linked invoice value",
                    ));
                }
                let invoice_components = [
                    &invoice.taxable_amount,
                    &invoice.cgst,
                    &invoice.sgst,
                    &invoice.igst,
                    &invoice.cess,
                ];
                let mut known = Decimal::ZERO;
                for (i, value) in fields(a).iter().enumerate() {
                    if !value.is_empty() {
                        let amount = money(value)?;
                        known = known
                            .checked_add(amount)
                            .ok_or_else(|| invalid("advance", "allocation overflow"))?;
                        target[i + 1] = target[i + 1]
                            .checked_add(amount)
                            .ok_or_else(|| invalid("advance", "allocation overflow"))?;
                        if target[i + 1] > money(invoice_components[i])? {
                            return Err(invalid("advances", "known advance tax-basis or tax components exceed the linked invoice components"));
                        }
                    }
                }
                if known > money(&a.gross_amount)?
                    || (fields(a).iter().all(|s| !s.is_empty()) && known != money(&a.gross_amount)?)
                {
                    return Err(invalid(
                        "advance",
                        "review the receipt amount against its known tax-basis and tax components",
                    ));
                }
            } else if a.supply_kind == SupplyKind::Services
                && a.domestic_taxable_confirmed
                && a.disposition == AdvanceDisposition::Outstanding
                && a.currency == "INR"
            {
                service_values(a, input)?;
            }
        }
    }
    Ok(())
}
fn totals(a: [Decimal; 5]) -> Value {
    json!({"taxable_amount":crate::render::format_money(&a[0]),"cgst":crate::render::format_money(&a[1]),"sgst":crate::render::format_money(&a[2]),"igst":crate::render::format_money(&a[3]),"cess":crate::render::format_money(&a[4])})
}
fn add(target: &mut [Decimal; 5], a: [Decimal; 5]) -> Result<(), CommandError> {
    for (i, n) in a.iter().enumerate() {
        target[i] = target[i]
            .checked_add(*n)
            .ok_or_else(|| invalid("advance", "decimal overflow"))?;
    }
    Ok(())
}
fn from_totals(v: &Value) -> Result<[Decimal; 5], CommandError> {
    let mut result = [Decimal::ZERO; 5];
    for (i, name) in ["taxable_amount", "cgst", "sgst", "igst", "cess"]
        .iter()
        .enumerate()
    {
        result[i] = Decimal::from_str(
            v[name]
                .as_str()
                .ok_or_else(|| invalid("advance", "missing section total"))?,
        )
        .map_err(|_| invalid("advance", "invalid section total"))?;
    }
    Ok(result)
}
fn merge_section(
    result: &mut Value,
    kind: &str,
    code: &str,
    label: &str,
    count: usize,
    a: [Decimal; 5],
) -> Result<(), CommandError> {
    let rows = result["sections"][kind]
        .as_array_mut()
        .ok_or_else(|| invalid("advance", "missing section schedule"))?;
    if let Some(row) = rows.iter_mut().find(|row| row["code"] == code) {
        let mut combined = from_totals(&row["totals"])?;
        add(&mut combined, a)?;
        row["totals"] = totals(combined);
        row["count"] = json!(row["count"].as_u64().unwrap_or(0) + count as u64);
    } else {
        rows.push(json!({"code":code,"label":label,"count":count,"totals":totals(a)}));
    }
    Ok(())
}
pub(super) fn apply(input: &SaveDraft, result: &mut Value) -> Result<(), CommandError> {
    let mut rows = Vec::new();
    let mut included = 0;
    let mut needs_review = 0;
    let mut goods_invoice_basis = 0;
    let mut linked_invoices = 0;
    let mut amounts = [Decimal::ZERO; 5];
    let mut export_blockers = Vec::new();
    for a in input.advances.iter().filter(|a| !a.excluded) {
        let (status, reason) = if !a.reviewed {
            needs_review += 1;
            (
                "NEEDS_REVIEW",
                "Advance facts and source need review; pending customer GSTIN does not defer tax",
            )
        } else if !a.payment_date.starts_with(&input.period) {
            needs_review += 1;
            ("OUTSIDE_PERIOD", "Review the advance receipt's return period; prior-period adjustments need separate evidence")
        } else if a.disposition == AdvanceDisposition::SamePeriodInvoice {
            linked_invoice(a, input)?;
            linked_invoices += 1;
            ("INVOICE_LINKED", "Included through the reviewed same-period sales invoice; the advance is not added again")
        } else if a.supply_kind == SupplyKind::Goods {
            goods_invoice_basis += 1;
            needs_review += 1;
            ("GOODS_INVOICE_BASIS_REVIEW", "Ordinary non-composition goods advances follow invoice-based time of supply under Notification 66/2017; confirm that this rule applies")
        } else if a.supply_kind != SupplyKind::Services
            || !a.domestic_taxable_confirmed
            || a.disposition != AdvanceDisposition::Outstanding
            || a.currency != "INR"
        {
            needs_review += 1;
            ("TREATMENT_REVIEW", "Confirm services versus goods, domestic taxable treatment, invoice status and evidenced INR amounts")
        } else {
            let value = service_values(a, input)?;
            add(&mut amounts, value)?;
            included += 1;
            ("SERVICE_ADVANCE_INCLUDED", "Reviewed outstanding domestic services advance included in GSTR-1 Table 11A and GSTR-3B 3.1(a)")
        };
        let mut documentation_issues = Vec::new();
        if a.receipt_voucher_number.trim().is_empty() {
            documentation_issues.push("Issue and retain the required receipt voucher; missing documentation does not defer tax liability");
        }
        if a.counterparty.trim().is_empty() {
            documentation_issues.push("Add the customer's identity from the receipt or contract");
        }
        let mut row = json!({"source_ref":a.source_ref,"receipt_voucher_number":a.receipt_voucher_number,"payment_date":a.payment_date,"counterparty":a.counterparty,"status":status,"reason":reason,"documentation_issues":documentation_issues});
        if status == "SERVICE_ADVANCE_INCLUDED" {
            row["totals"] = totals(service_values(a, input)?);
        }
        if status != "INVOICE_LINKED" {
            export_blockers.push(json!({"source_ref":a.source_ref,"reason":if status == "SERVICE_ADVANCE_INCLUDED" {"Advance Table 11A needs separate official-tool entry; invoice-only CSV files would omit this liability"}else{reason}}));
        }
        rows.push(row);
    }
    if included > 0 {
        merge_section(
            result,
            "gstr1",
            "11A-ADV",
            "Tax liability on outstanding services advances",
            included,
            amounts,
        )?;
        merge_section(
            result,
            "gstr3b",
            "3.1(a)",
            "Taxable outward supplies other than zero-rated",
            included,
            amounts,
        )?;
        let mut liability = from_totals(&result["liability_before_credit"])?;
        add(&mut liability, amounts)?;
        result["liability_before_credit"] = totals(liability);
    }
    if !export_blockers.is_empty() {
        result["offline_export"]["files"] = json!([]);
        let blocked = result["offline_export"]["blocked"]
            .as_array_mut()
            .ok_or_else(|| invalid("advance", "missing export review queue"))?;
        blocked.extend(export_blockers);
    }
    result["needs_review"] =
        json!(result["needs_review"].as_u64().unwrap_or(0) + needs_review as u64);
    result["advance_review"] = json!({"rows":rows,"included":included,"needs_review":needs_review,"goods_invoice_basis":goods_invoice_basis,"linked_invoices":linked_invoices});
    Ok(())
}
pub(super) fn extend_schema(schema: &mut Value) {
    let mut properties = serde_json::Map::new();
    for name in [
        "source_ref",
        "receipt_voucher_number",
        "payment_date",
        "counterparty",
        "counterparty_gstin",
        "currency",
        "place_of_supply",
        "gross_amount",
        "taxable_amount",
        "cgst",
        "sgst",
        "igst",
        "cess",
        "tax_rate",
        "linked_invoice_source_ref",
        "notes",
    ] {
        properties.insert(name.into(), json!({"type":"string"}));
    }
    for name in ["domestic_taxable_confirmed", "reviewed", "excluded"] {
        properties.insert(name.into(), json!({"type":"boolean"}));
    }
    properties.insert(
        "registration_status".into(),
        json!({"type":"string","enum":["UNKNOWN","PENDING","UNREGISTERED","REGISTERED"]}),
    );
    properties.insert(
        "supply_kind".into(),
        json!({"type":"string","enum":["UNKNOWN","GOODS","SERVICES"]}),
    );
    properties.insert(
        "disposition".into(),
        json!({"type":"string","enum":["UNREVIEWED","OUTSTANDING","SAME_PERIOD_INVOICE"]}),
    );
    schema["properties"]["advances"] = json!({"type":"array","maxItems":MAX_ROWS,"items":{"type":"object","additionalProperties":false,"required":["source_ref"],"properties":properties}});
}

#[cfg(test)]
mod tests {
    use super::*;
    fn advance() -> GstAdvance {
        serde_json::from_value(json!({"source_ref":"fixture:advance","receipt_voucher_number":"RV-001","payment_date":"2026-10-03","counterparty":"Fixture client","registration_status":"PENDING","supply_kind":"SERVICES","currency":"INR","place_of_supply":"27","gross_amount":"118.0000","taxable_amount":"100.0000","cgst":"0.0000","sgst":"0.0000","igst":"18.0000","cess":"0.0000","tax_rate":"18","domestic_taxable_confirmed":true,"disposition":"OUTSTANDING","reviewed":true})).unwrap()
    }
    fn input(advances: Vec<GstAdvance>) -> SaveDraft {
        serde_json::from_value(json!({"period":"2026-10","expected_version":0,"business_name":"Fixture only","gstin":"06AAACM5586C1ZL","registration_confirmed":true,"sales_complete":true,"advances":advances})).unwrap()
    }
    fn summarize_at(input: &SaveDraft) -> Result<Value, CommandError> {
        summarize(input, NaiveDate::from_ymd_opt(2026, 11, 15).unwrap())
    }
    #[test]
    fn unknown_advance_stays_source_linked_without_inventing_currency_amount_or_tax() {
        let a: GstAdvance = serde_json::from_value(json!({"source_ref":"fixture:owner-confirmation","currency":"","registration_status":"PENDING","disposition":"OUTSTANDING"})).unwrap();
        let draft = input(vec![a]);
        let result = summarize_at(&draft).unwrap();
        assert_eq!(result["advance_review"]["needs_review"], 1);
        assert_eq!(result["advance_review"]["included"], 0);
        assert_eq!(result["liability_before_credit"]["igst"], "0.0000");
        assert!(result["offline_export"]["files"]
            .as_array()
            .unwrap()
            .is_empty());
        assert_eq!(result["ready_to_file"], false);
    }
    #[test]
    fn pending_customer_gstin_and_missing_voucher_do_not_defer_known_service_advance() {
        let mut a = advance();
        a.receipt_voucher_number.clear();
        let result = summarize_at(&input(vec![a])).unwrap();
        assert_eq!(result["advance_review"]["included"], 1);
        assert_eq!(result["liability_before_credit"]["igst"], "18.0000");
        assert!(result["sections"]["gstr1"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["code"] == "11A-ADV" && s["totals"]["taxable_amount"] == "100.0000"));
        assert!(result["sections"]["gstr3b"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["code"] == "3.1(a)" && s["totals"]["igst"] == "18.0000"));
        assert!(!result["advance_review"]["rows"][0]["documentation_issues"]
            .as_array()
            .unwrap()
            .is_empty());
        assert!(result["offline_export"]["blocked"]
            .as_array()
            .unwrap()
            .iter()
            .any(|b| b["reason"].as_str().unwrap().contains("Table 11A")));
    }
    #[test]
    fn explicit_tax_basis_and_place_of_supply_are_required_without_gross_division() {
        let mut a = advance();
        a.taxable_amount.clear();
        assert!(summarize_at(&input(vec![a])).is_err());
        let mut a = advance();
        a.igst = "18.0001".into();
        a.gross_amount = "118.0001".into();
        assert!(summarize_at(&input(vec![a])).is_err());
        let mut a = advance();
        a.place_of_supply = "06".into();
        assert!(summarize_at(&input(vec![a])).is_err());
        let mut a = advance();
        a.gross_amount = "100.0000".into();
        assert!(summarize_at(&input(vec![a])).is_err());
    }
    #[test]
    fn goods_advance_is_not_taxed_as_service_or_claimed_as_verified_nil_liability() {
        let mut a = advance();
        a.supply_kind = SupplyKind::Goods;
        a.taxable_amount.clear();
        a.igst.clear();
        let result = summarize_at(&input(vec![a])).unwrap();
        assert_eq!(result["advance_review"]["goods_invoice_basis"], 1);
        assert_eq!(result["advance_review"]["needs_review"], 1);
        assert_eq!(result["advance_review"]["included"], 0);
        assert_eq!(
            result["advance_review"]["rows"][0]["status"],
            "GOODS_INVOICE_BASIS_REVIEW"
        );
    }
    #[test]
    fn same_period_invoice_is_counted_once_and_combined_allocations_are_bounded() {
        let mut a = advance();
        a.disposition = AdvanceDisposition::SamePeriodInvoice;
        a.linked_invoice_source_ref = "fixture:invoice".into();
        let mut b = a.clone();
        b.source_ref = "fixture:advance-2".into();
        b.receipt_voucher_number = "RV-002".into();
        let mut draft = input(vec![a.clone(), b.clone()]);
        draft.records=vec![serde_json::from_value(json!({"source_ref":"fixture:invoice","invoice_number":"INV-001","document_date":"2026-10-04","counterparty":"Fixture client","kind":"SALE","currency":"INR","taxable_amount":"200.0000","cgst":"0.0000","sgst":"0.0000","igst":"36.0000","cess":"0.0000","reviewed":true,"place_of_supply":"27","outward_treatment":"DOMESTIC_TAXABLE","invoice_value":"236.0000","tax_rate":"18"})).unwrap()];
        let result = summarize_at(&draft).unwrap();
        assert_eq!(result["advance_review"]["linked_invoices"], 2);
        assert_eq!(result["advance_review"]["included"], 0);
        assert_eq!(result["liability_before_credit"]["igst"], "36.0000");
        b.source_ref = "fixture:advance-3".into();
        b.receipt_voucher_number = "RV-003".into();
        draft.advances.push(b);
        assert!(summarize_at(&draft).is_err());
        draft.advances = vec![a];
        draft.records[0].igst = "0.0000".into();
        assert!(summarize_at(&draft).is_err());
        draft.records[0].igst = "36.0000".into();
        draft.records[0].tax_rate = "12".into();
        assert!(summarize_at(&draft).is_err());
        draft.records[0].tax_rate = "18".into();
        draft.records[0].outward_treatment = OutwardTreatment::Unclassified;
        assert!(summarize_at(&draft).is_err());
        draft.records[0].outward_treatment = OutwardTreatment::DomesticTaxable;
        draft.records[0].reviewed = false;
        assert!(summarize_at(&draft).is_err());
    }
    #[test]
    fn duplicate_receipt_sources_and_vouchers_cannot_inflate_liability() {
        let a = advance();
        let mut b = a.clone();
        b.receipt_voucher_number = "RV-002".into();
        assert!(summarize_at(&input(vec![a.clone(), b.clone()])).is_err());
        b.source_ref = "fixture:another".into();
        b.receipt_voucher_number = a.receipt_voucher_number.clone();
        assert!(summarize_at(&input(vec![a, b])).is_err());
    }
    #[test]
    fn explicit_half_up_tax_components_are_preserved_without_silent_rounding() {
        let mut a = advance();
        a.place_of_supply = "06".into();
        a.taxable_amount = "0.2000".into();
        a.tax_rate = "5".into();
        a.cgst = "0.0100".into();
        a.sgst = "0.0100".into();
        a.igst = "0.0000".into();
        a.gross_amount = "0.2200".into();
        let result = summarize_at(&input(vec![a])).unwrap();
        assert_eq!(result["liability_before_credit"]["cgst"], "0.0100");
        assert_eq!(result["liability_before_credit"]["sgst"], "0.0100");
    }
    #[test]
    fn empty_advance_defaults_do_not_change_earlier_command_payload_digest() {
        let old = json!({"period":"2026-10","expected_version":2,"business_name":"Fixture"});
        let absent: SaveDraft = serde_json::from_value(old.clone()).unwrap();
        let mut explicit = old;
        explicit["advances"] = json!([]);
        let empty: SaveDraft = serde_json::from_value(explicit).unwrap();
        assert_eq!(
            serde_json::to_value(&absent).unwrap(),
            serde_json::to_value(&empty).unwrap()
        );
        assert!(serde_json::to_value(&empty)
            .unwrap()
            .get("advances")
            .is_none());
    }
}
