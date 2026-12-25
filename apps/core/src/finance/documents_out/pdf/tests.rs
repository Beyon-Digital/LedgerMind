use std::collections::BTreeMap;

use lopdf::{Document, Object};
use proptest::prelude::*;
use serde_json::{json, Value};

use super::super::image::tests::sample_png;
use super::super::image::{self, Picture};
use super::*;

const HEADER: &str = "0f7c2b1e-8f5a-4a55-9b6e-3d1f2a4c5e6d";

fn facts() -> Value {
    json!({
        "seller": {
            "business_name": "Aster Studio", "legal_name": "Aster Design Studio Private Limited",
            "address_lines": ["12 MG Road", "Ashok Nagar", "Bengaluru, Karnataka 560001", "India"],
            "tax_id_label": "GSTIN", "tax_id": "29ABCDE1234F1ZW", "phone": "+91 80 5555 0100",
            "reply_to_email": "billing@aster.example",
            "footer_note": "Thank you for your business.",
            "bank": {"account_name": "Aster Design Studio Pvt Ltd", "account_number": "001234567890",
                     "bank_name": "HDFC Bank", "branch": "MG Road", "routing_code": "HDFC0000001"},
            "upi_id": "aster@okhdfcbank", "logo_sha256": null,
        },
        "buyer": {"name": "Birch Traders", "address_lines": ["4 Park Street", "Pune, Maharashtra 411001", "India"],
                  "tax_id_label": "GSTIN", "tax_id": "27AAAAA0000A1Z2"},
        "place_of_supply": {"code": "27", "name": "Maharashtra"}, "due_date": "2027-01-24",
        "original": null,
        "lines": [{"ordinal": 1, "hsn_sac": "998391"}, {"ordinal": 2, "hsn_sac": "998391"}],
        "missing": [],
    })
}

/// `(quantity, unit price, net, tax)` for each line, in ten-thousandths.
fn snapshot(kind: &str, lines: &[(i64, i64, i64, i64)], residual: i64) -> Value {
    let d = |v: i64| rust_decimal::Decimal::new(v, 4).to_string();
    let net: i64 = lines.iter().map(|l| l.2).sum();
    let tax: i64 = lines.iter().map(|l| l.3).sum();
    json!({
        "header_id": HEADER, "party_id": HEADER, "document_kind": kind,
        "document_number": "INV/2026/42", "issue_date": "2026-12-25", "due_date": null,
        "currency": "INR", "memo": "Second milestone, as agreed.", "independent_credit_reason": null,
        "lines": lines.iter().enumerate().map(|(i, l)| json!({
            "line_id": HEADER, "ordinal": i + 1,
            "description": format!("Design work, part {}", i + 1),
            "quantity": d(l.0), "unit_price": d(l.1), "uom_code": "HRS",
            "line_discount": "0.0000", "doc_discount_share": "0.0000",
            "net_amount": d(l.2), "tax_mode": "EXCLUSIVE",
            "tax_components": [{"name": "IGST", "rate": "18", "tax_amount": d(l.3)}],
        })).collect::<Vec<_>>(),
        "gross_total": d(net + tax + residual),
    })
}

fn sample() -> Value {
    snapshot(
        "INVOICE",
        &[
            (75_000, 24_000_000, 180_000_000, 32_400_000),
            (10_000, 1_050_050, 1_050_050, 189_009),
        ],
        0,
    )
}

fn logo() -> Picture {
    image::decode("image/png", &sample_png(180, 60, [28, 84, 178, 255])).unwrap()
}

/// The text of a PDF, read back through its own character maps.
pub(super) fn read(bytes: &[u8]) -> String {
    let doc = Document::load_mem(bytes).expect("a PDF");
    let mut out = String::new();
    for (_, page) in doc.get_pages() {
        let mut maps: BTreeMap<String, BTreeMap<u16, String>> = BTreeMap::new();
        for (name, font) in doc.get_page_fonts(page).unwrap() {
            let map = font
                .get(b"ToUnicode")
                .and_then(Object::as_reference)
                .unwrap();
            let map = doc.get_object(map).and_then(Object::as_stream).unwrap();
            let map = String::from_utf8(map.decompressed_content().unwrap()).unwrap();
            let hex = |s: &str| u16::from_str_radix(s.trim_matches(['<', '>']), 16).unwrap();
            let entries = map
                .split("beginbfchar\n")
                .skip(1)
                .flat_map(|part| part.split("endbfchar").next().unwrap().lines())
                .map(|line| {
                    let (glyph, text) = line.split_once(' ').unwrap();
                    let units: Vec<u16> = text
                        .trim_matches(['<', '>'])
                        .as_bytes()
                        .chunks(4)
                        .map(|c| hex(std::str::from_utf8(c).unwrap()))
                        .collect();
                    (hex(glyph), String::from_utf16(&units).unwrap())
                })
                .collect();
            maps.insert(String::from_utf8(name).unwrap(), entries);
        }
        let content = String::from_utf8(doc.get_page_content(page).unwrap()).unwrap();
        for line in content.lines().filter(|l| l.starts_with("BT ")) {
            let font = line.split(['/', ' ']).nth(2).unwrap();
            let glyphs = &line[line.find('<').unwrap() + 1..line.find('>').unwrap()];
            for glyph in glyphs.as_bytes().chunks(4) {
                let glyph = u16::from_str_radix(std::str::from_utf8(glyph).unwrap(), 16).unwrap();
                out.push_str(&maps[font][&glyph]);
            }
            out.push('\n');
        }
    }
    out
}

fn shows(text: &str, view: &DocumentView) {
    let mut wanted = vec![&view.number, &view.subtotal, &view.total];
    wanted.extend(view.taxes.iter().map(|t| &t.amount));
    wanted.extend(view.lines.iter().map(|l| &l.amount));
    wanted.extend(view.rounding.iter().chain(&view.exact_total));
    for value in wanted {
        assert!(
            text.lines().any(|l| l == value),
            "{value} is not in\n{text}"
        );
    }
    assert!(!text.contains(HEADER));
    assert!(!text.contains(&HEADER[..8]));
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 100, ..ProptestConfig::default() })]

    /// Property 7: deterministic document PDF. Validates: Requirements 2.4, 2.5.
    #[test]
    fn property_7_same_document_same_bytes(
        lines in proptest::collection::vec(
            (1i64..9_999_999, 0i64..99_999_999, 0i64..9_999_999_999, 0i64..999_999_999), 1..60),
        residual in -9i64..9,
        kind in prop_oneof![Just("INVOICE"), Just("QUOTE"), Just("CREDIT_NOTE")],
    ) {
        let view = DocumentView::build(&snapshot(kind, &lines, residual), &facts()).unwrap();
        let first = document(&view, Some(logo())).unwrap();
        prop_assert_eq!(&first, &document(&view, Some(logo())).unwrap());
        shows(&read(&first), &view);
    }
}

#[test]
fn a_gst_invoice_shows_what_the_law_asks_for() {
    let view = DocumentView::build(&sample(), &facts()).unwrap();
    let text = read(&document(&view, None).unwrap());
    for wanted in [
        "Tax invoice",
        "GSTIN: 29ABCDE1234F1ZW",
        "GSTIN: 27AAAAA0000A1Z2",
        "Maharashtra (27)",
        "998391",
        "IGST 18%",
        "24 Jan 2027",
        "7.5 HRS",
        "18,000.00",
        "aster@okhdfcbank",
        "001234567890",
    ] {
        assert!(text.contains(wanted), "{wanted} is not in\n{text}");
    }
    // 18105.0050 + 3258.9009 = 21363.9059 in the books.
    assert_eq!(view.total, "21,363.91");
    assert_eq!(view.exact_total.as_deref(), Some("21363.9059"));
}

#[test]
fn a_quote_or_credit_note_never_asks_for_money() {
    for kind in ["QUOTE", "CREDIT_NOTE"] {
        let view = DocumentView::build(&snapshot(kind, &[(1, 1, 1, 0)], 0), &facts()).unwrap();
        let text = read(&document(&view, None).unwrap());
        assert!(!text.contains("How to pay") && !text.contains("001234567890"));
    }
}

#[test]
fn income_tax_collected_is_a_line_and_part_of_the_total() {
    let mut facts = facts();
    facts["collected"] = json!({"section": "S9", "rate": "1", "amount": "214.0000"});
    let view = DocumentView::build(&sample(), &facts).unwrap();
    let last = view.taxes.last().unwrap();
    assert_eq!(
        (last.label.as_str(), last.amount.as_str()),
        ("TCS 1% (section S9)", "214.00")
    );
    // 21363.9059 of the invoice and 214 of the tax.
    assert_eq!(view.total, "21,577.91");
    assert_eq!(view.exact_total.as_deref(), Some("21577.9059"));
    assert!(view.tax_summary.iter().all(|g| g.taxes.len() == 1));
    let text = read(&document(&view, None).unwrap());
    shows(&text, &view);
    assert!(text.contains("TCS 1% (section S9)"), "{text}");
}

#[test]
fn a_statement_shows_collected_tax_apart_and_still_adds_up() {
    let mut payload = statement_payload(1);
    payload["statements"][0]["opening_balance"] = json!("0.0000");
    let line = &mut payload["statements"][0]["lines"][0];
    line["amount"] = json!("1204.0033");
    line["collected"] = json!("24.0000");
    let view = StatementView::build(&payload).unwrap();
    let section = &view.sections[0];
    let shown: Vec<_> = section
        .lines
        .iter()
        .map(|l| (l.detail.as_str(), l.amount.as_str(), l.balance.as_str()))
        .collect();
    assert_eq!(
        shown,
        [
            ("Invoice", "1,180.00", "1,180.00"),
            (
                "Tax collected at source (TCS), invoice",
                "24.00",
                "1,204.00"
            ),
        ]
    );
    assert_eq!(section.closing, "1,204.00");
}

#[test]
fn reverse_charge_is_shown_and_not_added() {
    let mut snapshot = snapshot("INVOICE", &[(10_000, 1_000_000, 1_000_000, 0)], 0);
    snapshot["lines"][0]["charge_basis"] = json!("REVERSE_CHARGE");
    snapshot["lines"][0]["tax_components"][0]["tax_amount"] = json!("18.0000");
    let view = DocumentView::build(&snapshot, &facts()).unwrap();
    assert_eq!((view.total.as_str(), view.taxes.len()), ("100.00", 0));
    let text = read(&document(&view, None).unwrap()).replace('\n', " ");
    assert!(
        text.contains("payable by the recipient: IGST 18% 18.00"),
        "{text}"
    );
}

#[test]
fn a_zero_rated_customer_pays_sale_says_so_and_lists_no_zero_tax() {
    let mut snapshot = snapshot("INVOICE", &[(10_000, 1_000_000, 1_000_000, 0)], 0);
    snapshot["lines"][0]["tax_code"] = json!("RCM-OUT");
    snapshot["lines"][0]["tax_components"][0]["rate"] = json!("0");
    let view = DocumentView::build(&snapshot, &facts()).unwrap();
    assert!(view.tax_payable_by_recipient && view.taxes.is_empty());
    let text = read(&document(&view, None).unwrap()).replace('\n', " ");
    assert!(text.contains("payable by the recipient."), "{text}");
}

#[test]
fn text_the_font_cannot_draw_refuses_the_file() {
    let mut facts = facts();
    facts["buyer"]["name"] = json!("बर्च Traders");
    let view = DocumentView::build(&sample(), &facts).unwrap();
    let refused = document(&view, None).unwrap_err();
    assert_eq!(refused.code(), "FEATURE_UNAVAILABLE");
    assert!(
        refused
            .reason()
            .starts_with("unsupported_glyphs:U+091A,U+092C"),
        "{}",
        refused.reason()
    );
}

fn statement_payload(lines: usize) -> Value {
    json!({
        "from": "2026-10-01", "to": "2026-12-25", "facts": facts(),
        "statements": [{
            "currency": "INR", "opening_balance": "1200.0050",
            "lines": (0..lines).map(|i| if i % 3 == 2 { json!({
                "accounting_date": "2026-11-05", "kind": "SETTLEMENT_DECLARED",
                "source_kind": "RECEIPT", "amount": "-1500.0000", "document_number": null,
            }) } else { json!({
                "accounting_date": "2026-10-20", "kind": "DOCUMENT_ISSUED", "source_kind": "",
                "amount": "1180.0033", "document_number": format!("INV/{i}"),
            }) }).collect::<Vec<_>>(),
        }],
    })
}

#[test]
fn a_statement_of_two_gstins_shows_each() {
    let mut payload = statement_payload(2);
    let seller = &mut payload["facts"]["seller"];
    seller["tax_id"] = Value::Null;
    seller["tax_id_label"] = Value::Null;
    seller["tax_ids"] = json!([
        {"label": "GSTIN", "tax_id": "27AAPFU0939F1ZV", "place": "Maharashtra"},
        {"label": "GSTIN", "tax_id": "29AAPFU0939F1ZR", "place": "Karnataka"},
    ]);
    let view = StatementView::build(&payload).unwrap();
    assert_eq!(view.seller.tax_id_label.as_deref(), Some("GSTIN"));
    assert_eq!(
        view.seller.tax_id.as_deref(),
        Some("27AAPFU0939F1ZV (Maharashtra), 29AAPFU0939F1ZR (Karnataka)")
    );
    assert!(!statement(&view, None).unwrap().is_empty());
    // Numbers of different taxes each keep their name.
    payload["facts"]["seller"]["tax_ids"][1] =
        json!({"label": "Tax ID", "tax_id": "GB123456789", "place": null});
    let view = StatementView::build(&payload).unwrap();
    assert_eq!(
        view.seller.tax_id.as_deref(),
        Some("GSTIN 27AAPFU0939F1ZV (Maharashtra), Tax ID GB123456789")
    );
}

#[test]
fn a_statement_runs_over_pages_and_ends_on_its_balance() {
    let view = StatementView::build(&statement_payload(80)).unwrap();
    let bytes = statement(&view, None).unwrap();
    assert_eq!(bytes, statement(&view, None).unwrap());
    let text = read(&bytes);
    assert!(text.contains("Page 2 of "), "{text}");
    assert!(text.contains(&view.sections[0].closing));
    assert!(text.contains("Invoice INV/0"));
}

/// Writes one of each kind to `DOCUMENTS_OUT_SAMPLES`, to be looked at.
#[test]
fn samples() {
    let Ok(folder) = std::env::var("DOCUMENTS_OUT_SAMPLES") else {
        return;
    };
    let write = |name: &str, bytes: Vec<u8>| {
        std::fs::write(format!("{folder}/{name}.pdf"), bytes).unwrap();
    };
    for kind in ["INVOICE", "QUOTE", "CREDIT_NOTE"] {
        let mut snapshot = sample();
        snapshot["document_kind"] = json!(kind);
        let mut facts = facts();
        if kind == "CREDIT_NOTE" {
            facts["original"] = json!({"number": "INV/2026/39", "issue_date": "2026-11-02"});
            snapshot["lines"][0]["line_discount"] = json!("250.0000");
        }
        let view = DocumentView::build(&snapshot, &facts).unwrap();
        write(kind, document(&view, Some(logo())).unwrap());
    }
    let view = StatementView::build(&statement_payload(9)).unwrap();
    write("STATEMENT", statement(&view, Some(logo())).unwrap());
}
