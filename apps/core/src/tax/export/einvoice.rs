//! The e-invoice (IRN) payload of an issued invoice or credit note
//! (`india-tax-depth` requirement 12).

use rust_decimal::Decimal;

use crate::finance::commercial::documents::types::DocumentKind;
use crate::tax::gst_details::is_uqc;
use crate::tax::hsn::is_code_shape;

use super::json_writer::J;
use super::{
    check_address, check_document, clipped, portal_date, round2, round3, valid_gstin, Document,
    Issue, Line, Party,
};

/// The version the payload states: the one of the portal's sample file. The
/// attribute list of the same workbook is headed 1.01.
pub const SCHEMA_VERSION: &str = "1.1";

/// What a buyer outside India is written as.
const NO_GSTIN: &str = "URP";
const ABROAD_STATE: &str = "96";
const ABROAD_PIN: i64 = 999_999;

/// The most lines the portal takes on one document.
const LINES_MAX: usize = 1000;
/// The shortest name, address or place the schema takes.
const TEXT_MIN: usize = 3;

/// One line at the payload's two places. The parts add up exactly.
struct Item {
    total: Decimal,
    discount: Decimal,
    unit_price: Decimal,
    taxable: Decimal,
    cgst: Decimal,
    sgst: Decimal,
    igst: Decimal,
    value: Decimal,
}

impl Item {
    fn of(line: &Line) -> Item {
        let taxable = round2(line.net);
        // A price that includes tax is stated without it, so the line's total
        // is its taxable value and there is no discount to show.
        let (total, unit_price) = if line.inclusive {
            let price = if line.quantity.is_zero() {
                Decimal::ZERO
            } else {
                line.net / line.quantity
            };
            (taxable, round3(price))
        } else {
            // The discount is what is left, so rounding never breaks the sum.
            (round2(line.extended).max(taxable), round3(line.unit_price))
        };
        let (cgst, sgst, igst) = (round2(line.cgst), round2(line.sgst), round2(line.igst));
        Item {
            total,
            discount: total - taxable,
            unit_price,
            taxable,
            cgst,
            sgst,
            igst,
            value: taxable + cgst + sgst + igst,
        }
    }
}

fn is_export(doc: &Document) -> bool {
    matches!(doc.supply_type.as_str(), "EXPWP" | "EXPWOP")
}

/// A unit in a special economic zone: the portal wants the state code of a
/// place abroad for it, though it has a GSTIN and a PIN code.
fn is_zone(doc: &Document) -> bool {
    matches!(doc.supply_type.as_str(), "SEZWP" | "SEZWOP")
}

/// A document number of the schema: capitals, digits, `/` and `-`, and it does
/// not begin with `0`, `/` or `-`.
fn is_portal_number(number: &str, shortest: usize) -> bool {
    let mut bytes = number.bytes();
    (shortest..=16).contains(&number.len())
        && bytes
            .next()
            .is_some_and(|b| b.is_ascii_uppercase() || matches!(b, b'1'..=b'9'))
        && bytes.all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || matches!(b, b'/' | b'-'))
}

/// Name what the schema finds too short: present, but under three characters.
fn check_lengths(who: &str, code: &'static str, party: &Party, issues: &mut Vec<Issue>) {
    for (what, text) in [
        ("name", Some(&party.legal_name)),
        ("address", party.address1.as_ref()),
        ("city or place", party.place.as_ref()),
    ] {
        let length = text.map_or(0, |t| t.trim().chars().count());
        if (1..TEXT_MIN).contains(&length) {
            issues.push(Issue::new(
                code,
                format!("{who} has a {what} of fewer than {TEXT_MIN} characters."),
            ));
        }
    }
}

/// Every reason the document cannot be exported (requirement 12.3).
fn problems(doc: &Document) -> Vec<Issue> {
    let mut issues = Vec::new();
    if !matches!(doc.kind, DocumentKind::Invoice | DocumentKind::CreditNote) {
        issues.push(Issue::new(
            "document_kind",
            "Only an invoice or a credit note you issued has an e-invoice.",
        ));
    }
    if doc.title == "BILL_OF_SUPPLY" {
        issues.push(Issue::new(
            "bill_of_supply",
            "A bill of supply is not reported as an e-invoice.",
        ));
    }
    if doc.supply_type == "B2C" {
        issues.push(Issue::new(
            "supply_type",
            "The customer is not registered for GST, so the invoice is not reported.",
        ));
    }
    check_document(doc, &mut issues);
    if !is_portal_number(&doc.number, 1) && !issues.iter().any(|i| i.code == "document_number") {
        issues.push(Issue::new(
            "document_number",
            format!(
                "The document number {} must be in capitals and must not begin with 0, / or -.",
                doc.number
            ),
        ));
    }
    if doc.reverse_charge && doc.supply_type != "B2B" {
        issues.push(Issue::new(
            "reverse_charge",
            "Reverse charge is reported only on a sale to a registered business.",
        ));
    }
    if valid_gstin(&doc.own).is_none() {
        issues.push(Issue::new(
            "seller_gstin",
            "Your GST registration has no valid GSTIN.",
        ));
    }
    check_address(
        "Your GST registration",
        "seller_details",
        &doc.own,
        &mut issues,
    );
    check_lengths(
        "Your GST registration",
        "seller_details",
        &doc.own,
        &mut issues,
    );
    check_lengths(
        "The customer",
        "buyer_details",
        &doc.counterparty,
        &mut issues,
    );
    if is_export(doc) {
        if doc.counterparty.legal_name.trim().is_empty() {
            issues.push(Issue::new("buyer_details", "The customer has no name."));
        }
        for (what, text) in [
            ("address", &doc.counterparty.address1),
            ("city or place", &doc.counterparty.place),
        ] {
            if text.as_deref().is_none_or(|t| t.trim().is_empty()) {
                issues.push(Issue::new(
                    "buyer_details",
                    format!("The customer has no {what}."),
                ));
            }
        }
    } else {
        if valid_gstin(&doc.counterparty).is_none() {
            issues.push(Issue::new(
                "buyer_gstin",
                "The customer has no valid GSTIN.",
            ));
        }
        check_address(
            "The customer",
            "buyer_details",
            &doc.counterparty,
            &mut issues,
        );
        if doc.place_of_supply.is_none() && !is_zone(doc) {
            issues.push(Issue::new(
                "place_of_supply",
                "The document does not say where the supply was made.",
            ));
        }
    }
    if doc.kind == DocumentKind::CreditNote && doc.original.is_none() {
        issues.push(Issue::new(
            "original_document",
            "The credit note does not name the invoice it corrects.",
        ));
    }
    if let Some((number, _)) = &doc.original {
        if !is_portal_number(number, 2) {
            issues.push(Issue::new(
                "original_document",
                format!(
                    "The portal does not take {number} as the number of the invoice it corrects."
                ),
            ));
        }
    }
    if doc.lines.is_empty() {
        issues.push(Issue::new("lines", "The document has no lines."));
    }
    if doc.lines.len() > LINES_MAX {
        issues.push(Issue::new(
            "lines",
            format!("The document has more than {LINES_MAX} lines."),
        ));
    }
    for line in &doc.lines {
        let n = line.ordinal;
        if !line.hsn_sac.as_deref().is_some_and(is_code_shape) {
            issues.push(Issue::on_line(
                "hsn_sac",
                n,
                format!("Line {n} has no HSN or SAC code."),
            ));
        }
        if line.is_service == Some(true) && line.hsn_sac.as_ref().is_some_and(|c| c.len() > 6) {
            issues.push(Issue::on_line(
                "hsn_sac",
                n,
                format!("Line {n} is a service, whose code has at most 6 digits."),
            ));
        }
        if line.is_service.is_none() {
            issues.push(Issue::on_line(
                "is_service",
                n,
                format!("Line {n} does not say whether it is goods or a service."),
            ));
        }
        if line.is_service == Some(false) && !line.uqc.as_deref().is_some_and(is_uqc) {
            issues.push(Issue::on_line(
                "uqc",
                n,
                format!("Line {n} has no GST unit code."),
            ));
        }
        if line.description.trim().is_empty() {
            issues.push(Issue::on_line(
                "description",
                n,
                format!("Line {n} has no description."),
            ));
        }
    }
    issues
}

/// Text of a field the schema holds to a length: cut when it is too long, left
/// out when it is too short.
fn text(v: &Option<String>, max: usize) -> J {
    J::opt(
        v.as_deref()
            .map(|v| clipped(v, max))
            .filter(|v| v.chars().count() >= TEXT_MIN),
    )
}

/// The digits of a phone number, when there are as many as the schema takes.
fn phone(v: &Option<String>) -> J {
    let digits: String = v
        .iter()
        .flat_map(|v| v.chars())
        .filter(char::is_ascii_digit)
        .collect();
    J::opt((6..=12).contains(&digits.len()).then_some(digits))
}

fn party_fields(party: &Party) -> Vec<(&'static str, J)> {
    vec![
        ("LglNm", J::str(clipped(&party.legal_name, 100))),
        ("TrdNm", text(&party.trade_name, 100)),
        ("Addr1", text(&party.address1, 100)),
        ("Addr2", text(&party.address2, 100)),
        ("Loc", text(&party.place, 50)),
    ]
}

/// Drop the fields a party does not have: the schema allows them to be left
/// out, not to be null.
fn present(fields: &mut Vec<(&'static str, J)>) {
    fields.retain(|(_, value)| *value != J::Null);
}

/// The digits of a PIN code as the number the schema wants.
fn pin(party: &Party) -> J {
    party
        .pincode
        .as_deref()
        .map_or(J::Null, |p| J::Num(p.to_string()))
}

/// The payload of one document, or every reason there is none.
pub fn build(doc: &Document) -> Result<J, Vec<Issue>> {
    let mut issues = problems(doc);
    let items: Vec<Item> = doc.lines.iter().map(Item::of).collect();
    let sum = |f: fn(&Item) -> Decimal| items.iter().map(f).sum::<Decimal>();
    let collected = round2(doc.collected);
    let total = round2(doc.gross_total + doc.collected);
    // What two places cost against the ledger's four. More than a rupee means
    // the parts are not the document's.
    let round_off = total - sum(|i| i.value) - collected;
    if round_off.abs() >= Decimal::ONE {
        issues.push(Issue::new(
            "totals",
            "The lines do not add up to the document's total.",
        ));
    }
    let date = portal_date(&doc.date);
    let (Some(date), true) = (date, issues.is_empty()) else {
        return Err(issues);
    };

    let export = is_export(doc);
    let mut seller = vec![("Gstin", J::opt(doc.own.gstin.clone()))];
    seller.extend(party_fields(&doc.own));
    seller.extend([
        ("Pin", pin(&doc.own)),
        ("Stcd", J::opt(doc.own.state_code.clone())),
        ("Ph", phone(&doc.own.phone)),
        (
            "Em",
            J::opt(
                doc.own
                    .email
                    .clone()
                    .filter(|e| (6..=100).contains(&e.chars().count())),
            ),
        ),
    ]);
    present(&mut seller);
    let mut buyer = vec![(
        "Gstin",
        if export {
            J::str(NO_GSTIN)
        } else {
            J::opt(doc.counterparty.gstin.clone())
        },
    )];
    buyer.extend(party_fields(&doc.counterparty));
    let (pos, buyer_pin, buyer_state) = if export {
        (
            J::str(ABROAD_STATE),
            J::int(ABROAD_PIN),
            J::str(ABROAD_STATE),
        )
    } else {
        let abroad = is_zone(doc).then_some(ABROAD_STATE);
        let state =
            |own: &Option<String>| J::opt(abroad.map(str::to_string).or_else(|| own.clone()));
        (
            state(&doc.place_of_supply),
            pin(&doc.counterparty),
            state(&doc.counterparty.state_code),
        )
    };
    buyer.extend([("Pos", pos), ("Pin", buyer_pin), ("Stcd", buyer_state)]);
    present(&mut buyer);

    let zero = || J::dec(Decimal::ZERO, 2);
    let lines = doc
        .lines
        .iter()
        .zip(&items)
        .map(|(line, item)| {
            let service = line.is_service == Some(true);
            let mut fields = vec![
                ("SlNo", J::str(line.ordinal.to_string())),
                ("PrdDesc", text(&Some(line.description.clone()), 300)),
                ("IsServc", J::str(if service { "Y" } else { "N" })),
                ("HsnCd", J::opt(line.hsn_sac.clone())),
                ("Qty", J::dec(round3(line.quantity), 3)),
                (
                    "Unit",
                    J::str(line.uqc.clone().unwrap_or_else(|| "OTH".into())),
                ),
                ("UnitPrice", J::dec(item.unit_price, 3)),
                ("TotAmt", J::dec(item.total, 2)),
                ("Discount", J::dec(item.discount, 2)),
                ("AssAmt", J::dec(item.taxable, 2)),
                (
                    "GstRt",
                    J::dec(round3(line.cgst_rate + line.sgst_rate + line.igst_rate), 3),
                ),
                ("IgstAmt", J::dec(item.igst, 2)),
                ("CgstAmt", J::dec(item.cgst, 2)),
                ("SgstAmt", J::dec(item.sgst, 2)),
                ("CesRt", zero()),
                ("CesAmt", zero()),
                ("CesNonAdvlAmt", zero()),
                ("StateCesRt", zero()),
                ("StateCesAmt", zero()),
                ("StateCesNonAdvlAmt", zero()),
                ("OthChrg", zero()),
                ("TotItemVal", J::dec(item.value, 2)),
            ];
            present(&mut fields);
            J::Obj(fields)
        })
        .collect();

    let mut payload = vec![
        ("Version", J::str(SCHEMA_VERSION)),
        (
            "TranDtls",
            J::Obj(vec![
                ("TaxSch", J::str("GST")),
                ("SupTyp", J::str(doc.supply_type.clone())),
                ("RegRev", J::str(if doc.reverse_charge { "Y" } else { "N" })),
                ("IgstOnIntra", J::str("N")),
            ]),
        ),
        (
            "DocDtls",
            J::Obj(vec![
                (
                    "Typ",
                    J::str(if doc.kind == DocumentKind::CreditNote {
                        "CRN"
                    } else {
                        "INV"
                    }),
                ),
                ("No", J::str(doc.number.clone())),
                ("Dt", J::str(date)),
            ]),
        ),
        ("SellerDtls", J::Obj(seller)),
        ("BuyerDtls", J::Obj(buyer)),
        ("ItemList", J::Arr(lines)),
        (
            "ValDtls",
            J::Obj(vec![
                ("AssVal", J::dec(sum(|i| i.taxable), 2)),
                ("CgstVal", J::dec(sum(|i| i.cgst), 2)),
                ("SgstVal", J::dec(sum(|i| i.sgst), 2)),
                ("IgstVal", J::dec(sum(|i| i.igst), 2)),
                ("CesVal", zero()),
                ("StCesVal", zero()),
                // The schema takes no round-off below zero, so what the lines
                // have too much is a discount on the document: the total is the
                // lines less it, plus the other charges and the round-off.
                ("Discount", J::dec((-round_off).max(Decimal::ZERO), 2)),
                ("OthChrg", J::dec(collected, 2)),
                ("RndOffAmt", J::dec(round_off.max(Decimal::ZERO), 2)),
                ("TotInvVal", J::dec(total, 2)),
            ]),
        ),
    ];
    if let Some((number, on)) = &doc.original {
        payload.push((
            "RefDtls",
            J::Obj(vec![(
                "PrecDocDtls",
                J::Arr(vec![J::Obj(vec![
                    ("InvNo", J::str(number.clone())),
                    ("InvDt", J::opt(portal_date(on))),
                ])]),
            )]),
        ));
    }
    Ok(J::Obj(payload))
}

#[cfg(test)]
mod tests {
    use super::super::tests::invoice;
    use super::*;
    use proptest::prelude::*;
    use std::collections::HashMap;

    /// The number written for each key, in document order.
    fn numbers(v: &J, out: &mut HashMap<&'static str, Vec<Decimal>>) {
        match v {
            J::Obj(fields) => {
                for (key, value) in fields {
                    if let J::Num(n) = value {
                        out.entry(*key)
                            .or_default()
                            .push(n.parse().expect("a decimal literal"));
                    }
                    numbers(value, out);
                }
            }
            J::Arr(items) => items.iter().for_each(|i| numbers(i, out)),
            _ => {}
        }
    }

    #[test]
    fn a_complete_invoice_gives_the_pinned_payload() {
        let written = build(&invoice()).expect("a payload").write();
        assert_eq!(
            written,
            include_str!("../../../tests/golden/india_exports/einvoice_b2b.json").trim_end()
        );
    }

    #[test]
    fn an_export_names_no_gstin_and_a_note_names_its_invoice() {
        let mut doc = invoice();
        doc.supply_type = "EXPWOP".into();
        doc.place_of_supply = Some("96".into());
        doc.counterparty = Party {
            legal_name: "Overseas Buyer".into(),
            ..Party::default()
        };
        assert_eq!(build(&doc).unwrap_err().len(), 2, "no address and no place");
        doc.counterparty.address1 = Some("1 High Street".into());
        doc.counterparty.place = Some("London".into());
        let written = build(&doc).expect("a payload").write();
        assert!(written.contains(r#""Gstin":"URP""#), "{written}");
        assert!(written.contains(r#""Pin":999999,"Stcd":"96""#), "{written}");

        let mut note = invoice();
        note.kind = DocumentKind::CreditNote;
        assert_eq!(
            build(&note).unwrap_err()[0].code,
            "original_document",
            "a note without its invoice"
        );
        note.original = Some(("INV/2026-1".into(), "2026-06-15".into()));
        let written = build(&note).expect("a payload").write();
        assert!(written.contains(r#""Typ":"CRN""#));
        assert!(written.contains(r#""InvNo":"INV/2026-1","InvDt":"15/06/2026""#));
    }

    /// The rules of the portal's own schema workbook, as data.
    fn official() -> serde_json::Value {
        serde_json::from_str(include_str!(
            "../../../tests/fixtures/einvoice-inv01-rules.json"
        ))
        .expect("the rules")
    }

    fn matches_pattern(pattern: &str, s: &str) -> bool {
        let gstin = |s: &str| {
            s.len() == 15
                && s.bytes().take(2).all(|b| b.is_ascii_digit())
                && s.bytes()
                    .all(|b| b.is_ascii_digit() || b.is_ascii_uppercase())
        };
        match pattern {
            "([0-9]{2}[0-9A-Z]{13})" => gstin(s),
            "^(([0-9]{2}[0-9A-Z]{13})|URP)$" => s == "URP" || gstin(s),
            "^([A-Z1-9]{1}[A-Z0-9/-]{0,15})$" => is_portal_number(s, 1),
            "[0-3][0-9]/[0-1][0-9]/[2][0][1-2][0-9]" => {
                chrono::NaiveDate::parse_from_str(s, "%d/%m/%Y").is_ok()
                    && s.starts_with(|c: char| c < '4')
            }
            other => panic!("no check for the pattern {other}"),
        }
    }

    /// Everything in `payload` that the official rules would not take.
    fn breaches(payload: &J) -> Vec<String> {
        let rules = official();
        let mut out = Vec::new();
        let J::Obj(top) = payload else {
            return vec!["not an object".into()];
        };
        for (name, rule) in rules["objects"].as_object().expect("objects") {
            let Some((_, value)) = top.iter().find(|(k, _)| k == name) else {
                out.push(format!("{name} is missing"));
                continue;
            };
            let objects: Vec<&J> = match value {
                J::Arr(items) => items.iter().collect(),
                one => vec![one],
            };
            for object in objects {
                let J::Obj(fields) = object else {
                    out.push(format!("{name} is not an object"));
                    continue;
                };
                for required in rule["required"].as_array().expect("required") {
                    if !fields.iter().any(|(k, _)| required == k) {
                        out.push(format!("{name}.{required} is missing"));
                    }
                }
                for (key, value) in fields {
                    let Some(rule) = rule["fields"].get(*key) else {
                        out.push(format!("{name}.{key} is not in the schema"));
                        continue;
                    };
                    let limit = |k: &str| rule[k].as_u64().map(|v| v as usize);
                    let bound = |k: &str| rule[k].as_str().and_then(|v| v.parse::<Decimal>().ok());
                    let fine = match (rule["type"].as_str(), value) {
                        (Some("string"), J::Str(s)) => {
                            let n = s.chars().count();
                            limit("minLength").is_none_or(|min| n >= min)
                                && limit("maxLength").is_none_or(|max| n <= max)
                                && rule["pattern"]
                                    .as_str()
                                    .is_none_or(|p| matches_pattern(p, s))
                                && rule["enum"]
                                    .as_array()
                                    .is_none_or(|e| e.iter().any(|v| v == s.as_str()))
                        }
                        (Some("number"), J::Num(n)) => {
                            let v: Decimal = n.parse().expect("a decimal literal");
                            bound("minimum").is_none_or(|min| v >= min)
                                && bound("maximum").is_none_or(|max| v <= max)
                                && v.scale() as u64 <= rule["places"].as_u64().expect("places")
                        }
                        _ => false,
                    };
                    if !fine {
                        out.push(format!("{name}.{key} is {}", value.write()));
                    }
                }
            }
        }
        out
    }

    #[test]
    fn every_kind_of_document_meets_the_official_rules() {
        let mut documents = vec![invoice()];
        let mut full = invoice();
        full.own.phone = Some("+91 80 5555 0100".into());
        full.own.email = Some("billing@asha.example".into());
        full.own.address2 = Some("2F".into());
        full.lines[0].description = "x".repeat(400);
        full.lines[1].description = "PC".into();
        full.collected = Decimal::from(24);
        documents.push(full);
        let mut export = invoice();
        export.supply_type = "EXPWOP".into();
        export.place_of_supply = None;
        export.counterparty.gstin = None;
        export.counterparty.pincode = None;
        export.counterparty.state_code = None;
        documents.push(export);
        let mut zone = invoice();
        zone.supply_type = "SEZWOP".into();
        documents.push(zone);
        let mut note = invoice();
        note.kind = DocumentKind::CreditNote;
        note.original = Some(("INV-1".into(), "2026-06-01".into()));
        documents.push(note);
        // The lines round up to more than the document's total.
        let mut over = invoice();
        for line in &mut over.lines {
            line.net = "1000.0050".parse().unwrap();
            line.extended = line.net;
        }
        over.gross_total = "2360.0100".parse().unwrap();
        let written = build(&over).unwrap().write();
        assert!(
            written.contains(r#""Discount":0.01,"OthChrg":0.00,"RndOffAmt":0.00"#),
            "{written}"
        );
        documents.push(over);
        for doc in &documents {
            let payload = build(doc).expect("a payload");
            assert_eq!(
                breaches(&payload),
                Vec::<String>::new(),
                "{}",
                doc.supply_type
            );
        }
        // The check itself notices a breach.
        let J::Obj(mut fields) = build(&invoice()).unwrap() else {
            panic!("an object")
        };
        fields.retain(|(k, _)| *k != "BuyerDtls");
        assert_eq!(breaches(&J::Obj(fields)), ["BuyerDtls is missing"]);
    }

    #[test]
    fn what_the_portal_would_refuse_is_said_first() {
        let refused = |change: fn(&mut Document)| {
            let mut doc = invoice();
            change(&mut doc);
            build(&doc).unwrap_err()[0].code
        };
        assert_eq!(refused(|d| d.number = "inv-1".into()), "document_number");
        assert_eq!(refused(|d| d.number = "0042".into()), "document_number");
        assert_eq!(
            refused(|d| d.own.legal_name = "Co".into()),
            "seller_details"
        );
        assert_eq!(
            refused(|d| d.counterparty.place = Some("Oo".into())),
            "buyer_details"
        );
        assert_eq!(
            refused(|d| d.lines[1].hsn_sac = Some("99831400".into())),
            "hsn_sac"
        );
        assert_eq!(
            refused(|d| {
                d.supply_type = "SEZWP".into();
                d.reverse_charge = true;
            }),
            "reverse_charge"
        );
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(256))]

        /// Property 21: E-invoice numbers are exact and sums hold. Every amount
        /// is its source rounded half up to two places, the items add up to the
        /// value block, and the total is the ledger gross with a round-off below
        /// one rupee, a discount when the lines round to more. The payload meets
        /// every rule of the official schema.
        /// Validates: Requirements 12.2.
        #[test]
        fn p21_einvoice_numbers_are_exact_and_sums_hold(
            rows in prop::collection::vec(
                (1i64..1_000_000, 1i64..10_000_000, 0u32..100, any::<bool>(), any::<bool>()),
                1..12,
            ),
            collected in 0i64..100_000,
        ) {
            let mut doc = invoice();
            doc.lines = rows
                .iter()
                .enumerate()
                .map(|(i, (qty, price, off, inter, inclusive))| {
                    let quantity = Decimal::new(*qty, 3);
                    let unit_price = Decimal::new(*price, 4);
                    let extended = (quantity * unit_price).round_dp(4);
                    let net = if *inclusive {
                        (extended * Decimal::new(847_457, 6)).round_dp(4)
                    } else {
                        (extended * Decimal::from(100 - off) / Decimal::ONE_HUNDRED).round_dp(4)
                    };
                    let tax = |rate: i64| (net * Decimal::new(rate, 2)).round_dp(4);
                    Line {
                        ordinal: i as i32 + 1,
                        quantity,
                        unit_price,
                        extended,
                        inclusive: *inclusive,
                        net,
                        cgst: if *inter { Decimal::ZERO } else { tax(9) },
                        sgst: if *inter { Decimal::ZERO } else { tax(9) },
                        igst: if *inter { tax(18) } else { Decimal::ZERO },
                        ..doc.lines[i % 2].clone()
                    }
                })
                .collect();
            doc.collected = Decimal::new(collected, 0);
            doc.gross_total = doc
                .lines
                .iter()
                .map(|l| l.net + l.cgst + l.sgst + l.igst)
                .sum();
            let payload = build(&doc).expect("a payload");
            prop_assert_eq!(breaches(&payload), Vec::<String>::new());
            let mut n = HashMap::new();
            numbers(&payload, &mut n);
            for (i, line) in doc.lines.iter().enumerate() {
                prop_assert_eq!(n["AssAmt"][i], round2(line.net));
                prop_assert_eq!(n["CgstAmt"][i], round2(line.cgst));
                prop_assert_eq!(n["SgstAmt"][i], round2(line.sgst));
                prop_assert_eq!(n["IgstAmt"][i], round2(line.igst));
                prop_assert_eq!(n["TotAmt"][i] - n["Discount"][i], n["AssAmt"][i]);
                prop_assert!(n["Discount"][i] >= Decimal::ZERO);
                prop_assert_eq!(
                    n["TotItemVal"][i],
                    n["AssAmt"][i] + n["CgstAmt"][i] + n["SgstAmt"][i] + n["IgstAmt"][i]
                );
            }
            let sum = |key: &str| n[key].iter().sum::<Decimal>();
            for (total, part) in [
                ("AssVal", "AssAmt"),
                ("CgstVal", "CgstAmt"),
                ("SgstVal", "SgstAmt"),
                ("IgstVal", "IgstAmt"),
            ] {
                prop_assert_eq!(n[total][0], sum(part));
            }
            prop_assert_eq!(n["TotInvVal"][0], round2(doc.gross_total + doc.collected));
            let discount = *n["Discount"].last().expect("the document's discount");
            let round_off = n["RndOffAmt"][0];
            prop_assert_eq!(
                n["TotInvVal"][0],
                sum("TotItemVal") - discount + doc.collected + round_off
            );
            prop_assert!(discount.is_zero() || round_off.is_zero());
            prop_assert!((round_off - discount).abs() < Decimal::ONE);
        }

        /// Property 22: Incomplete documents export nothing. Whatever mandatory
        /// field is missing or wrong, the export names it and gives no payload.
        /// Validates: Requirements 12.3.
        #[test]
        fn p22_incomplete_documents_export_nothing(
            broken in prop::collection::btree_set(0usize..12, 1..5),
            second_line in any::<bool>(),
        ) {
            type Break = fn(&mut Document, usize);
            let breaks: [(&str, Break); 12] = [
                ("seller_gstin", |d, _| d.own.gstin = None),
                ("buyer_gstin", |d, _| d.counterparty.gstin = Some("27AAPFU0939F1ZX".into())),
                ("seller_details", |d, _| d.own.pincode = Some("4000".into())),
                ("buyer_details", |d, _| d.counterparty.pincode = None),
                ("seller_details", |d, _| d.own.state_code = Some("77".into())),
                ("buyer_details", |d, _| d.counterparty.address1 = Some(" ".into())),
                ("hsn_sac", |d, l| d.lines[l].hsn_sac = None),
                ("is_service", |d, _| d.lines[1].is_service = None),
                ("document_number", |d, _| d.number = "INVOICE-2026-00001".into()),
                ("place_of_supply", |d, _| d.place_of_supply = None),
                ("foreign_currency", |d, _| d.in_rupees = false),
                ("uqc", |d, _| d.lines[0].uqc = Some("EACH".into())),
            ];
            let line = usize::from(second_line);
            let mut doc = invoice();
            for b in &broken {
                breaks[*b].1(&mut doc, line);
            }
            let issues = build(&doc).expect_err("no payload");
            for b in &broken {
                let code = breaks[*b].0;
                prop_assert!(
                    issues.iter().any(|i| i.code == code && !i.message.is_empty()),
                    "{code} is not named in {issues:?}"
                );
            }
        }
    }
}
