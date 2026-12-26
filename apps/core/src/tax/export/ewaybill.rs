//! The e-way bill bulk-generation file for issued invoices and bills
//! (`india-tax-depth` requirement 13): goods lines only, with the transport
//! details a person states when they export. Those details are not kept.

use rust_decimal::Decimal;
use serde::Deserialize;

use crate::finance::commercial::documents::types::DocumentKind;
use crate::tax::gst_details::is_uqc;
use crate::tax::hsn::{is_code_shape, is_service_code};

use super::json_writer::J;
use super::{
    check_address, check_document, clipped, portal_date, round2, round3, valid_gstin, Document,
    Issue, Line, Party,
};

/// The version the file states. To be checked against the official bulk
/// generation schema, which could not be read when this was written.
pub const SCHEMA_VERSION: &str = "1.0.0621";

/// The most documents one file holds.
pub const DOCUMENTS_MAX: usize = 100;
/// The longest distance the portal accepts, in kilometres.
const DISTANCE_MAX: u32 = 4000;
const NO_GSTIN: &str = "URP";
const ABROAD_STATE: i64 = 99;
const ABROAD_PIN: i64 = 999_999;

/// How the goods travel, as the person states it.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Transport {
    pub mode: Mode,
    pub distance_km: u32,
    #[serde(default)]
    pub transporter_id: Option<String>,
    #[serde(default)]
    pub transporter_name: Option<String>,
    /// The transporter's document number and date.
    #[serde(default)]
    pub doc_no: Option<String>,
    #[serde(default)]
    pub doc_date: Option<String>,
    #[serde(default)]
    pub vehicle_no: Option<String>,
    #[serde(default)]
    pub vehicle_type: Option<VehicleType>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Mode {
    Road,
    Rail,
    Air,
    Ship,
}

impl Mode {
    fn code(&self) -> i64 {
        match self {
            Mode::Road => 1,
            Mode::Rail => 2,
            Mode::Air => 3,
            Mode::Ship => 4,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum VehicleType {
    Regular,
    /// Over dimensional cargo.
    OverDimensional,
}

fn stated(v: &Option<String>) -> Option<&str> {
    v.as_deref().map(str::trim).filter(|v| !v.is_empty())
}

/// What is wrong with the transport details, in words.
pub fn check_transport(t: &Transport) -> Vec<Issue> {
    let mut issues = Vec::new();
    if t.distance_km > DISTANCE_MAX {
        issues.push(Issue::new(
            "distance",
            format!("The distance must be at most {DISTANCE_MAX} km."),
        ));
    }
    if stated(&t.transporter_id).is_some_and(|id| {
        crate::finance::commercial::master_data::validate::gstin_parts(id).is_none()
    }) {
        issues.push(Issue::new(
            "transporter_id",
            "The transporter's id must be a valid GSTIN.",
        ));
    }
    if stated(&t.doc_no).is_some_and(|n| {
        n.len() > 15
            || !n
                .bytes()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || matches!(b, b'/' | b'-'))
    }) {
        issues.push(Issue::new(
            "transport_document",
            "The transport document number must be 1 to 15 capitals, digits, / or -.",
        ));
    }
    if stated(&t.doc_date).is_some_and(|d| portal_date(d).is_none()) {
        issues.push(Issue::new(
            "transport_document",
            "The transport document date is not a date.",
        ));
    }
    match t.mode {
        Mode::Road => {
            let vehicle = stated(&t.vehicle_no);
            if vehicle.is_none() && stated(&t.transporter_id).is_none() {
                issues.push(Issue::new(
                    "vehicle",
                    "By road, give the vehicle number or the transporter's id.",
                ));
            }
            if vehicle.is_some_and(|v| {
                !(7..=15).contains(&v.len()) || !v.bytes().all(|b| b.is_ascii_alphanumeric())
            }) {
                issues.push(Issue::new(
                    "vehicle",
                    "The vehicle number must be 7 to 15 letters and digits, with no spaces.",
                ));
            }
        }
        Mode::Ship if stated(&t.vehicle_no).is_some() => {}
        Mode::Rail | Mode::Air | Mode::Ship => {
            if stated(&t.doc_no).is_none() || stated(&t.doc_date).is_none() {
                issues.push(Issue::new(
                    "transport_document",
                    "Give the transport document's number and date (by ship, a vehicle number will do).",
                ));
            }
        }
    }
    issues
}

/// The lines that are goods (requirement 13.2).
fn goods(doc: &Document) -> Vec<&Line> {
    doc.lines
        .iter()
        .filter(|l| {
            l.is_service != Some(true) && !l.hsn_sac.as_deref().is_some_and(is_service_code)
        })
        .collect()
}

/// The value of the goods with their tax, exact to the ledger's places.
pub fn consignment_value(doc: &Document) -> Decimal {
    goods(doc)
        .iter()
        .map(|l| l.net + l.cgst + l.sgst + l.igst)
        .sum()
}

/// Whether the goods are worth no more than the threshold, so that no e-way
/// bill is needed for their value alone (requirement 13.3). `None` while the
/// registration's pack states no threshold. It is said, never enforced: other
/// rules can still ask for one.
pub fn below_threshold(doc: &Document) -> Option<bool> {
    doc.ewaybill_threshold
        .map(|threshold| consignment_value(doc) <= threshold)
}

fn problems(doc: &Document) -> Vec<Issue> {
    let mut issues = Vec::new();
    let outward = match doc.kind {
        DocumentKind::Invoice => true,
        DocumentKind::Bill => false,
        _ => {
            issues.push(Issue::new(
                "document_kind",
                "Only an invoice or a bill has an e-way bill.",
            ));
            return issues;
        }
    };
    let lines = goods(doc);
    if lines.is_empty() {
        issues.push(Issue::new(
            "no_goods",
            "The document has no goods, so nothing travels.",
        ));
        return issues;
    }
    check_document(doc, &mut issues);
    if valid_gstin(&doc.own).is_none() {
        issues.push(Issue::new(
            "own_gstin",
            "Your GST registration has no valid GSTIN.",
        ));
    }
    check_address(
        "Your GST registration",
        "own_details",
        &doc.own,
        &mut issues,
    );
    let abroad = is_abroad(doc);
    if !abroad {
        check_address(
            if outward {
                "The customer"
            } else {
                "The supplier"
            },
            "counterparty_details",
            &doc.counterparty,
            &mut issues,
        );
    }
    for line in lines {
        let n = line.ordinal;
        if !line.hsn_sac.as_deref().is_some_and(is_code_shape) {
            issues.push(Issue::on_line(
                "hsn_sac",
                n,
                format!("Line {n} has no HSN code."),
            ));
        }
        if !line.uqc.as_deref().is_some_and(is_uqc) {
            issues.push(Issue::on_line(
                "uqc",
                n,
                format!("Line {n} has no GST unit code."),
            ));
        }
    }
    issues
}

fn is_abroad(doc: &Document) -> bool {
    matches!(doc.supply_type.as_str(), "EXPWP" | "EXPWOP")
}

fn digits(v: Option<&str>) -> J {
    v.map_or(J::Null, |v| J::Num(v.trim_start_matches('0').to_string()))
}

/// The fields of one end of the journey, under the portal's `from` or `to`
/// names.
fn end(party: &Party, abroad: bool, names: [&'static str; 7]) -> Vec<(&'static str, J)> {
    let text = |v: &Option<String>, max: usize| J::str(clipped(v.as_deref().unwrap_or(""), max));
    let name = party.trade_name.as_deref().unwrap_or(&party.legal_name);
    vec![
        (names[0], J::str(valid_gstin(party).unwrap_or(NO_GSTIN))),
        (names[1], J::str(clipped(name, 100))),
        (names[2], text(&party.address1, 120)),
        (names[3], text(&party.address2, 120)),
        (names[4], text(&party.place, 50)),
        (
            names[5],
            if abroad {
                J::int(ABROAD_PIN)
            } else {
                digits(party.pincode.as_deref())
            },
        ),
        (
            names[6],
            if abroad {
                J::int(ABROAD_STATE)
            } else {
                digits(party.state_code.as_deref())
            },
        ),
    ]
}

const FROM: [&str; 7] = [
    "fromGstin",
    "fromTrdName",
    "fromAddr1",
    "fromAddr2",
    "fromPlace",
    "fromPincode",
    "fromStateCode",
];
const TO: [&str; 7] = [
    "toGstin",
    "toTrdName",
    "toAddr1",
    "toAddr2",
    "toPlace",
    "toPincode",
    "toStateCode",
];

/// The entry of one document, or every reason there is none.
fn entry(doc: &Document, t: &Transport) -> Result<J, Vec<Issue>> {
    let issues = problems(doc);
    let (Some(date), true) = (portal_date(&doc.date), issues.is_empty()) else {
        return Err(issues);
    };
    let outward = doc.kind == DocumentKind::Invoice;
    let abroad = is_abroad(doc);
    let lines = goods(doc);
    let sum = |f: fn(&Line) -> Decimal| round2(lines.iter().map(|l| f(l)).sum::<Decimal>());
    let (taxable, cgst, sgst, igst) = (
        sum(|l| l.net),
        sum(|l| l.cgst),
        sum(|l| l.sgst),
        sum(|l| l.igst),
    );
    // The parts are rounded one by one; what that costs goes to the other
    // value, so they add up to the consignment.
    let total = round2(consignment_value(doc));
    let other = total - taxable - cgst - sgst - igst;
    let own_gstin = J::opt(doc.own.gstin.clone());
    let (from, to) = if outward {
        (
            end(&doc.own, false, FROM),
            end(&doc.counterparty, abroad, TO),
        )
    } else {
        (
            end(&doc.counterparty, abroad, FROM),
            end(&doc.own, false, TO),
        )
    };
    let text = |v: &Option<String>| J::str(stated(v).unwrap_or(""));
    let items = lines
        .iter()
        .enumerate()
        .map(|(i, l)| {
            J::Obj(vec![
                ("itemNo", J::int(i as i64 + 1)),
                ("productName", J::str(clipped(&l.description, 100))),
                ("productDesc", J::str(clipped(&l.description, 100))),
                ("hsnCode", digits(l.hsn_sac.as_deref())),
                ("quantity", J::dec(round3(l.quantity), 3)),
                ("qtyUnit", J::opt(l.uqc.clone())),
                ("taxableAmount", J::dec(round2(l.net), 2)),
                ("sgstRate", J::dec(round3(l.sgst_rate), 3)),
                ("cgstRate", J::dec(round3(l.cgst_rate), 3)),
                ("igstRate", J::dec(round3(l.igst_rate), 3)),
                ("cessRate", J::int(0)),
                ("cessNonAdvol", J::int(0)),
            ])
        })
        .collect();
    let main_hsn = lines
        .iter()
        .max_by(|a, b| a.net.cmp(&b.net).then(b.ordinal.cmp(&a.ordinal)))
        .and_then(|l| l.hsn_sac.as_deref());

    let mut fields = vec![
        ("userGstin", own_gstin),
        ("supplyType", J::str(if outward { "O" } else { "I" })),
        // Supply, or export when it leaves India and import when it comes in.
        (
            "subSupplyType",
            J::int(match (outward, abroad) {
                (_, false) => 1,
                (true, true) => 3,
                (false, true) => 2,
            }),
        ),
        (
            "docType",
            J::str(if doc.title == "BILL_OF_SUPPLY" {
                "BIL"
            } else {
                "INV"
            }),
        ),
        ("docNo", J::str(doc.number.clone())),
        ("docDate", J::str(date)),
        ("transType", J::int(1)),
    ];
    fields.extend(from);
    fields.extend(to);
    fields.extend([
        ("totalValue", J::dec(taxable, 2)),
        ("cgstValue", J::dec(cgst, 2)),
        ("sgstValue", J::dec(sgst, 2)),
        ("igstValue", J::dec(igst, 2)),
        ("cessValue", J::dec(Decimal::ZERO, 2)),
        ("TotNonAdvolVal", J::dec(Decimal::ZERO, 2)),
        ("OthValue", J::dec(other, 2)),
        ("totInvValue", J::dec(total, 2)),
        ("transMode", J::int(t.mode.code())),
        ("transDistance", J::int(i64::from(t.distance_km))),
        ("transporterName", text(&t.transporter_name)),
        ("transporterId", text(&t.transporter_id)),
        ("transDocNo", text(&t.doc_no)),
        (
            "transDocDate",
            J::str(
                stated(&t.doc_date)
                    .and_then(portal_date)
                    .unwrap_or_default(),
            ),
        ),
        ("vehicleNo", text(&t.vehicle_no)),
        (
            "vehicleType",
            J::str(match t.vehicle_type {
                Some(VehicleType::OverDimensional) => "O",
                _ => "R",
            }),
        ),
        ("mainHsnCode", digits(main_hsn)),
        ("itemList", J::Arr(items)),
    ]);
    Ok(J::Obj(fields))
}

/// What stops one document of a file, with its number.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Refused {
    pub number: String,
    pub issues: Vec<Issue>,
}

/// The file for these documents, or every document that cannot be in it. One
/// refused document refuses the file: a person decides what to leave out.
pub fn build(documents: &[Document], transport: &Transport) -> Result<J, Vec<Refused>> {
    let mut refused = Vec::new();
    let transport_issues = check_transport(transport);
    if !transport_issues.is_empty() {
        refused.push(Refused {
            number: String::new(),
            issues: transport_issues,
        });
    }
    let mut entries = Vec::with_capacity(documents.len());
    for doc in documents {
        match entry(doc, transport) {
            Ok(entry) => entries.push(entry),
            Err(issues) => refused.push(Refused {
                number: doc.number.clone(),
                issues,
            }),
        }
    }
    if !refused.is_empty() {
        return Err(refused);
    }
    Ok(J::Obj(vec![
        ("version", J::str(SCHEMA_VERSION)),
        ("billLists", J::Arr(entries)),
    ]))
}

#[cfg(test)]
mod tests {
    use super::super::tests::invoice;
    use super::*;
    use proptest::prelude::*;

    fn by_road() -> Transport {
        Transport {
            mode: Mode::Road,
            distance_km: 120,
            transporter_id: None,
            transporter_name: None,
            doc_no: None,
            doc_date: None,
            vehicle_no: Some("MH01AB1234".into()),
            vehicle_type: None,
        }
    }

    fn field<'j>(v: &'j J, key: &str) -> &'j J {
        match v {
            J::Obj(fields) => &fields.iter().find(|(k, _)| *k == key).expect(key).1,
            _ => panic!("not an object"),
        }
    }

    fn number(v: &J) -> Decimal {
        match v {
            J::Num(n) => n.parse().expect("a decimal literal"),
            _ => panic!("not a number: {v:?}"),
        }
    }

    fn list(v: &J) -> &[J] {
        match v {
            J::Arr(items) => items,
            _ => panic!("not a list"),
        }
    }

    #[test]
    fn a_complete_invoice_gives_the_pinned_file() {
        let written = build(&[invoice()], &by_road()).expect("a file").write();
        assert_eq!(
            written,
            include_str!("../../../tests/golden/india_exports/ewaybill_outward.json").trim_end()
        );
    }

    #[test]
    fn transport_details_depend_on_the_mode() {
        let codes = |t: &Transport| -> Vec<&'static str> {
            check_transport(t).iter().map(|i| i.code).collect()
        };
        assert!(codes(&by_road()).is_empty());
        let mut t = by_road();
        t.vehicle_no = None;
        assert_eq!(codes(&t), ["vehicle"]);
        t.transporter_id = Some("27AAPFU0939F1ZV".into());
        assert!(codes(&t).is_empty());
        t.transporter_id = Some("27AAPFU0939F1ZX".into());
        t.distance_km = 4001;
        assert_eq!(codes(&t), ["distance", "transporter_id"]);
        let mut t = by_road();
        t.mode = Mode::Rail;
        assert_eq!(codes(&t), ["transport_document"]);
        t.doc_no = Some("RR-1".into());
        t.doc_date = Some("2026-06-15".into());
        assert!(codes(&t).is_empty());
        t.doc_date = Some("15/06/2026".into());
        assert_eq!(codes(&t), ["transport_document"]);
        t.doc_date = Some("2026-06-15".into());
        t.doc_no = Some("rr 1".into());
        assert_eq!(codes(&t), ["transport_document"]);
        // By road and sea a vehicle is enough.
        let mut t = by_road();
        t.mode = Mode::Ship;
        assert!(codes(&t).is_empty());
        t.vehicle_no = None;
        assert_eq!(codes(&t), ["transport_document"]);
    }

    #[test]
    fn the_threshold_is_said_and_never_refuses() {
        let mut doc = invoice();
        assert_eq!(below_threshold(&doc), None);
        // The goods line is worth 1,180 with its tax.
        for (threshold, below) in [("1179.9999", false), ("1180", true), ("1181", true)] {
            doc.ewaybill_threshold = Some(threshold.parse().unwrap());
            assert_eq!(below_threshold(&doc), Some(below), "{threshold}");
            assert!(build(std::slice::from_ref(&doc), &by_road()).is_ok());
        }
    }

    #[test]
    fn a_bill_comes_from_the_supplier() {
        let mut doc = invoice();
        doc.kind = DocumentKind::Bill;
        doc.counterparty.legal_name = "Supplier".into();
        let file = build(&[doc], &by_road()).expect("a file");
        let entry = &list(field(&file, "billLists"))[0];
        assert_eq!(field(entry, "supplyType"), &J::str("I"));
        assert_eq!(field(entry, "fromTrdName"), &J::str("Supplier"));
        assert_eq!(field(entry, "toTrdName"), &J::str("Asha Traders"));
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(256))]

        /// Property 23: E-way bill includes goods only, totals exactly and is
        /// deterministic. Every exported item has an HSN outside chapter 99,
        /// the totals are the sum of the goods lines, a services-only document
        /// is refused, and building twice gives the same bytes. That later
        /// edits of the masters change nothing is the database case
        /// `p27_exports_are_deterministic`.
        /// Validates: Requirements 13.2, 13.4.
        #[test]
        fn p23_eway_bill_holds_goods_only_and_totals_exactly(
            rows in prop::collection::vec((any::<bool>(), 1i64..10_000_000_000, any::<bool>()), 1..12),
        ) {
            let mut doc = invoice();
            doc.lines = rows
                .iter()
                .enumerate()
                .map(|(i, (is_goods, net, inter))| {
                    let net = Decimal::new(*net, 4);
                    let tax = |rate: i64| (net * Decimal::new(rate, 2)).round_dp(4);
                    Line {
                        ordinal: i as i32 + 1,
                        net,
                        cgst: if *inter { Decimal::ZERO } else { tax(9) },
                        sgst: if *inter { Decimal::ZERO } else { tax(9) },
                        igst: if *inter { tax(18) } else { Decimal::ZERO },
                        ..doc.lines[usize::from(!is_goods)].clone()
                    }
                })
                .collect();
            let kept: Vec<&Line> = doc
                .lines
                .iter()
                .zip(&rows)
                .filter(|(_, r)| r.0)
                .map(|(l, _)| l)
                .collect();
            let built = build(std::slice::from_ref(&doc), &by_road());
            if kept.is_empty() {
                let refused = built.expect_err("services only");
                prop_assert_eq!(refused[0].issues[0].code, "no_goods");
                return Ok(());
            }
            let file = built.expect("a file");
            let entry = &list(field(&file, "billLists"))[0];
            let items = list(field(entry, "itemList"));
            prop_assert_eq!(items.len(), kept.len());
            for (item, line) in items.iter().zip(&kept) {
                prop_assert_eq!(field(item, "hsnCode"), &J::Num("8471".into()));
                prop_assert_eq!(number(field(item, "taxableAmount")), round2(line.net));
            }
            let exact: Decimal = kept.iter().map(|l| l.net + l.cgst + l.sgst + l.igst).sum();
            prop_assert_eq!(consignment_value(&doc), exact);
            prop_assert_eq!(number(field(entry, "totInvValue")), round2(exact));
            let parts: Decimal = [
                "totalValue", "cgstValue", "sgstValue", "igstValue", "cessValue", "OthValue",
            ]
            .iter()
            .map(|k| number(field(entry, k)))
            .sum();
            prop_assert_eq!(parts, round2(exact));
            let again = build(std::slice::from_ref(&doc), &by_road()).expect("again");
            prop_assert_eq!(again.write(), file.write());
        }
    }
}
