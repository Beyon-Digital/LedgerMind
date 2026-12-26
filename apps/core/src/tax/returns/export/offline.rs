//! A GSTR-1 as the CSV files the official offline tool imports, written by the
//! working papers' own exporter from the prepared return.

use serde_json::Value;

use super::Sheet;
use crate::finance::commands::CommandError;
use crate::tax::gst::{
    offline_export, GstRecord, ItcConditions, ItcEligibility, PurchaseCategory, RecordKind,
    SaveDraft,
};
use crate::tax::returns::classify::treatment;
use crate::tax::returns::prepare::Payload;
use crate::tax::returns::values::DocKind;

/// The CSV files of a monthly GSTR-1, or what each document lacks for them.
/// The draft is built here and never stored.
pub fn csv(p: &Payload, sales_complete: bool) -> Result<(Sheet, Value), CommandError> {
    let mut s = Sheet::default();
    if p.period_months != 1 {
        s.refuse(
            &p.period,
            "The offline tool's files are made for one month. Use the JSON file for a quarter.",
        );
    }
    let mut records = Vec::new();
    for d in p.documents.iter().filter(|d| d.kind.is_outward()) {
        let number = d.number.as_str();
        s.text(number, number);
        s.text(number, &d.party);
        for placed in &d.records {
            let r = &placed.record;
            let mut money = |field, v| format!("{:.2}", s.money("csv", number, field, v));
            records.push(GstRecord {
                source_ref: d.header_id.to_string(),
                origin_ref: String::new(),
                invoice_number: d.number.clone(),
                document_date: d.date.to_string(),
                counterparty: d.party.clone(),
                kind: if d.kind == DocKind::CreditNote {
                    RecordKind::SaleCredit
                } else {
                    RecordKind::Sale
                },
                currency: "INR".into(),
                reverse_charge: r.reverse_charge,
                taxable_amount: money("txval", r.taxable),
                cgst: money("camt", r.tax.cgst),
                sgst: money("samt", r.tax.sgst),
                igst: money("iamt", r.tax.igst),
                cess: "0.00".into(),
                reviewed: true,
                excluded: false,
                notes: String::new(),
                counterparty_gstin: d.gstin.clone().unwrap_or_default(),
                place_of_supply: d.place_of_supply.clone().unwrap_or_default(),
                invoice_value: money("val", d.invoice_value),
                tax_rate: r.rate.normalize().to_string(),
                outward_treatment: treatment(&d.supply_type, r.nature),
                purchase_category: PurchaseCategory::default(),
                itc_eligibility: ItcEligibility::default(),
                itc_conditions: ItcConditions::default(),
                inr_valuation: None,
                rcm_tax_paid: false,
                rcm_payment_ref: String::new(),
            });
        }
    }
    let written = offline_export(&SaveDraft {
        period: p.period_start.clone(),
        expected_version: 0,
        business_name: String::new(),
        registration_id: None,
        gstin: p.gstin.clone(),
        registration_confirmed: true,
        sales_complete,
        purchases_complete: false,
        records,
        gstr2b: None,
        advances: Vec::new(),
    })?;
    for b in written["blocked"].as_array().into_iter().flatten() {
        let number = b["invoice_number"].as_str().unwrap_or("Return");
        s.refuse(number, b["reason"].as_str().unwrap_or_default());
    }
    Ok((s, written))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tax::returns::testkit::{doc, inputs, DocGen, LineGen, OTHER_GSTIN};
    use crate::tax::returns::{prepare, ReturnForm, TaxPeriod};

    fn payload(party: &str) -> Payload {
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
                net: 1_000_000,
                slab: 2,
                category: None,
                credit: None,
                coded: true,
            }],
        };
        let mut d = doc(1, &sale);
        d.party = party.into();
        let october = TaxPeriod::parse("2026-10", 1).unwrap();
        prepare::build(&inputs(ReturnForm::Gstr1, october, &[d])).unwrap()
    }

    #[test]
    fn the_official_columns_come_from_the_working_papers_exporter() {
        let (sheet, written) = csv(&payload("Asha"), true).unwrap();
        assert!(sheet.refused.is_empty(), "{:?}", sheet.refused);
        let file = &written["files"][0];
        assert_eq!(file["filename"], "b2b,sez,de.csv");
        let text = file["csv"].as_str().unwrap();
        assert!(text.contains(OTHER_GSTIN) && text.contains(",118.00,"));
    }

    #[test]
    fn nothing_is_given_when_one_document_cannot_be() {
        let (sheet, written) = csv(&payload("=Asha"), true).unwrap();
        assert!(!sheet.refused.is_empty());
        assert_eq!(written["files"], serde_json::json!([]));
        assert!(!csv(&payload("Asha"), false).unwrap().0.refused.is_empty());
    }
}
