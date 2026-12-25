//! GSTR-3B as the portal's JSON, "GSTR3B - Save GSTR3B data" request schema
//! v7.0, and as a worksheet by portal table for typing it in.
//!
//! Both are written from the same rounded figures, so they never differ.

use rust_decimal::Decimal;

use super::{period_of, two, Sheet};
use crate::finance::commands::CommandError;
use crate::tax::export::json_writer::J;
use crate::tax::returns::prepare::Payload;
use crate::tax::returns::values::Heads;

/// A row of table 3.1.
#[derive(Debug, Clone, PartialEq)]
struct Supply {
    code: &'static str,
    label: &'static str,
    taxable: Decimal,
    tax: Heads,
}

/// A row of table 4.
#[derive(Debug, Clone, PartialEq)]
struct CreditRow {
    code: &'static str,
    label: &'static str,
    /// The name the file gives it.
    ty: &'static str,
    tax: Heads,
}

#[derive(Debug, Clone, PartialEq)]
struct PlaceRow {
    registered: bool,
    place: String,
    taxable: Decimal,
    igst: Decimal,
}

/// The return with every amount as it is stated.
#[derive(Debug, Clone, PartialEq)]
struct Figures {
    supplies: Vec<Supply>,
    places: Vec<PlaceRow>,
    available: Vec<CreditRow>,
    reversed: Vec<CreditRow>,
    net: Heads,
}

const SUPPLIES: [(&str, &str); 5] = [
    (
        "3.1(a)",
        "Outward taxable supplies (other than zero rated, nil rated and exempted)",
    ),
    ("3.1(b)", "Outward taxable supplies (zero rated)"),
    ("3.1(c)", "Other outward supplies (nil rated, exempted)"),
    ("3.1(d)", "Inward supplies (liable to reverse charge)"),
    ("3.1(e)", "Non-GST outward supplies"),
];

/// Each head of `tax`, rounded.
fn heads(s: &mut Sheet, table: &'static str, row: &str, tax: Heads) -> Heads {
    Heads {
        igst: s.money(table, row, "iamt", tax.igst),
        cgst: s.money(table, row, "camt", tax.cgst),
        sgst: s.money(table, row, "samt", tax.sgst),
    }
}

fn figures(p: &Payload, s: &mut Sheet) -> Result<Figures, CommandError> {
    let credit = p
        .credit
        .as_ref()
        .ok_or_else(|| CommandError::dependency("return_credit_missing"))?;
    let mut supplies = Vec::with_capacity(SUPPLIES.len());
    for (code, label) in SUPPLIES {
        let found = p.table_3b.iter().find(|t| t.code == code);
        let (taxable, tax) =
            found.map_or((Decimal::ZERO, Heads::default()), |t| (t.taxable, t.tax));
        if taxable < Decimal::ZERO || tax.has_negative() {
            s.refuse(
                code,
                "Credit notes are more than the sales of this row. Enter it on the portal, which \
                 decides how the difference is carried.",
            );
        }
        supplies.push(Supply {
            code,
            label,
            taxable: s.money("3.1", code, "txval", taxable),
            tax: heads(s, "3.1", code, tax),
        });
    }
    let mut places = Vec::with_capacity(p.interstate.len());
    for r in &p.interstate {
        let row = format!("{} {}", r.customer, r.place_of_supply);
        places.push(PlaceRow {
            registered: r.customer == "COMPOSITION",
            place: s.text(&row, &r.place_of_supply).to_string(),
            taxable: s.unsigned("3.2", &row, "txval", r.taxable),
            igst: s.unsigned("3.2", &row, "iamt", r.igst),
        });
    }
    let none = Heads::default();
    let mut rows =
        |table: &'static str, list: Vec<(&'static str, &'static str, &'static str, Heads)>| {
            list.into_iter()
                .map(|(code, label, ty, tax)| CreditRow {
                    code,
                    label,
                    ty,
                    tax: heads(s, table, code, tax),
                })
                .collect::<Vec<_>>()
        };
    let available = rows(
        "4(A)",
        vec![
            ("4(A)(1)", "Import of goods", "IMPG", none),
            (
                "4(A)(2)",
                "Import of services",
                "IMPS",
                credit.import_of_services,
            ),
            (
                "4(A)(3)",
                "Inward supplies liable to reverse charge (other than 1 and 2 above)",
                "ISRC",
                credit.reverse_charge,
            ),
            ("4(A)(4)", "Inward supplies from ISD", "ISD", none),
            (
                "4(A)(5)",
                "All other ITC",
                "OTH",
                credit.other - credit.notes,
            ),
        ],
    );
    let reversed = rows(
        "4(B)",
        vec![
            (
                "4(B)(1)",
                "As per rules 38, 42 and 43 and section 17(5)",
                "RUL",
                credit.blocked,
            ),
            ("4(B)(2)", "Others", "OTH", credit.reversed),
        ],
    );
    // The net is the rows above it, so that the table adds up.
    let total = |list: &[CreditRow]| -> Heads { list.iter().map(|r| r.tax).sum() };
    let (net, exact) = (total(&available) - total(&reversed), credit.net());
    let net = Heads {
        igst: s.stated("4(C)", "4(C)", "iamt", exact.igst, net.igst),
        cgst: s.stated("4(C)", "4(C)", "camt", exact.cgst, net.cgst),
        sgst: s.stated("4(C)", "4(C)", "samt", exact.sgst, net.sgst),
    };
    Ok(Figures {
        supplies,
        places,
        available,
        reversed,
        net,
    })
}

fn tax_fields(tax: &Heads) -> Vec<(&'static str, J)> {
    vec![
        ("iamt", two(tax.igst)),
        ("camt", two(tax.cgst)),
        ("samt", two(tax.sgst)),
        ("csamt", two(Decimal::ZERO)),
    ]
}

fn credit_rows(rows: &[CreditRow]) -> J {
    J::Arr(
        rows.iter()
            .map(|r| {
                let mut fields = vec![("ty", J::str(r.ty))];
                fields.extend(tax_fields(&r.tax));
                J::Obj(fields)
            })
            .collect(),
    )
}

fn place_rows(rows: &[PlaceRow], registered: bool) -> J {
    J::Arr(
        rows.iter()
            .filter(|r| r.registered == registered)
            .map(|r| {
                J::Obj(vec![
                    ("pos", J::str(r.place.as_str())),
                    ("txval", two(r.taxable)),
                    ("iamt", two(r.igst)),
                ])
            })
            .collect(),
    )
}

/// Table 3.1 in the file: each row has only the columns the form gives it.
fn supply_fields(r: &Supply) -> (&'static str, J) {
    let taxable = ("txval", two(r.taxable));
    let igst = ("iamt", two(r.tax.igst));
    let cess = ("csamt", two(Decimal::ZERO));
    let (name, fields) = match r.code {
        "3.1(b)" => ("osup_zero", vec![taxable, igst, cess]),
        "3.1(c)" => ("osup_nil_exmp", vec![taxable]),
        "3.1(e)" => ("osup_nongst", vec![taxable]),
        code => {
            let mut fields = vec![taxable];
            fields.extend(tax_fields(&r.tax));
            let name = if code == "3.1(d)" {
                "isup_rev"
            } else {
                "osup_det"
            };
            (name, fields)
        }
    };
    (name, J::Obj(fields))
}

/// Write the file. Table 5 (inward supplies without tax), interest and late fee
/// are not in the books' return and are left out.
pub fn write(p: &Payload) -> Result<(Sheet, J), CommandError> {
    let mut s = Sheet::default();
    let gstin = s.text("GSTIN", &p.gstin).to_string();
    let f = figures(p, &mut s)?;
    let none = [
        CreditRow {
            code: "4(D)(1)",
            label: "",
            ty: "RUL",
            tax: Heads::default(),
        },
        CreditRow {
            code: "4(D)(2)",
            label: "",
            ty: "OTH",
            tax: Heads::default(),
        },
    ];
    let file = J::Obj(vec![
        ("gstin", J::Str(gstin)),
        ("ret_period", J::str(period_of(p)?.portal_text())),
        (
            "sup_details",
            J::Obj(f.supplies.iter().map(supply_fields).collect()),
        ),
        (
            "inter_sup",
            J::Obj(vec![
                ("unreg_details", place_rows(&f.places, false)),
                ("comp_details", place_rows(&f.places, true)),
                ("uin_details", J::Arr(vec![])),
            ]),
        ),
        (
            "itc_elg",
            J::Obj(vec![
                ("itc_avl", credit_rows(&f.available)),
                ("itc_rev", credit_rows(&f.reversed)),
                ("itc_net", J::Obj(tax_fields(&f.net))),
                ("itc_inelg", credit_rows(&none)),
            ]),
        ),
    ]);
    Ok((s, file))
}

/// The same figures as CSV, laid out by portal table. The labels are this
/// module's own, so no cell holds text a person typed.
pub fn worksheet(p: &Payload) -> Result<(Sheet, String), CommandError> {
    let mut s = Sheet::default();
    let f = figures(p, &mut s)?;
    let mut out = String::from("Table,Particulars,Taxable value,IGST,CGST,SGST/UTGST,Cess\r\n");
    let mut line = |table: &str, label: &str, taxable: Option<Decimal>, tax: &Heads| {
        let taxable = taxable.map(|v| format!("{v:.2}")).unwrap_or_default();
        out.push_str(&format!(
            "{table},\"{label}\",{taxable},{:.2},{:.2},{:.2},0.00\r\n",
            tax.igst, tax.cgst, tax.sgst
        ));
    };
    for r in &f.supplies {
        line(r.code, r.label, Some(r.taxable), &r.tax);
    }
    for r in &f.places {
        let to = if r.registered {
            "composition taxable persons"
        } else {
            "unregistered persons"
        };
        let label = format!("Inter-State supplies to {to}, place of supply {}", r.place);
        let tax = Heads {
            igst: r.igst,
            ..Heads::default()
        };
        line("3.2", &label, Some(r.taxable), &tax);
    }
    for r in f.available.iter().chain(&f.reversed) {
        line(r.code, r.label, None, &r.tax);
    }
    line("4(C)", "Net ITC available (A) - (B)", None, &f.net);
    if let Some(l) = &p.liability {
        // Payment is made on the portal, in whole rupees; these are for
        // checking it and stay exact.
        for (label, tax) in [
            ("Tax payable other than reverse charge", &l.output_tax),
            ("Paid through IGST credit", &l.set_off.from_igst),
            ("Paid through CGST credit", &l.set_off.from_cgst),
            ("Paid through SGST/UTGST credit", &l.set_off.from_sgst),
            ("Tax paid in cash, reverse charge included", &l.cash),
        ] {
            let stated = tax.map(crate::tax::returns::values::paise);
            line("6.1", label, None, &stated);
        }
    }
    Ok((s, out))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tax::returns::testkit::{doc, inputs, DocGen, LineGen};
    use crate::tax::returns::{prepare, ReturnForm, TaxPeriod};

    fn payload(net: i64) -> Payload {
        let sale = DocGen {
            kind: 0,
            void: false,
            issued: 40,
            booked: 40,
            registered: false,
            interstate: true,
            reverse_charge: false,
            foreign: false,
            linked: true,
            lines: vec![LineGen {
                net,
                slab: 2,
                category: None,
                credit: None,
                coded: true,
            }],
        };
        let october = TaxPeriod::parse("2026-10", 1).unwrap();
        prepare::build(&inputs(ReturnForm::Gstr3b, october, &[doc(1, &sale)])).unwrap()
    }

    #[test]
    fn the_file_and_the_worksheet_state_the_same_figures() {
        let p = payload(10_000_050);
        let (sheet, file) = write(&p).unwrap();
        // 1000.005 and its 180.0009 of tax, in tables 3.1 and 3.2.
        assert_eq!(sheet.rounding.len(), 4);
        assert_eq!(sheet.difference, Decimal::new(82, 4));
        let text = file.write();
        let zero = r#""iamt":0.00,"camt":0.00,"samt":0.00,"csamt":0.00"#;
        let want = format!(
            concat!(
                r#"{{"gstin":"27AAACM5586C1ZH","ret_period":"102026","sup_details":{{"#,
                r#""osup_det":{{"txval":1000.01,"iamt":180.00,"camt":0.00,"samt":0.00,"csamt":0.00}},"#,
                r#""osup_zero":{{"txval":0.00,"iamt":0.00,"csamt":0.00}},"#,
                r#""osup_nil_exmp":{{"txval":0.00}},"isup_rev":{{"txval":0.00,{z}}},"#,
                r#""osup_nongst":{{"txval":0.00}}}},"inter_sup":{{"unreg_details":["#,
                r#"{{"pos":"06","txval":1000.01,"iamt":180.00}}],"comp_details":[],"uin_details":[]}},"#,
                r#""itc_elg":{{"itc_avl":[{{"ty":"IMPG",{z}}},{{"ty":"IMPS",{z}}},{{"ty":"ISRC",{z}}},"#,
                r#"{{"ty":"ISD",{z}}},{{"ty":"OTH",{z}}}],"itc_rev":[{{"ty":"RUL",{z}}},{{"ty":"OTH",{z}}}],"#,
                r#""itc_net":{{{z}}},"itc_inelg":[{{"ty":"RUL",{z}}},{{"ty":"OTH",{z}}}]}}}}"#,
            ),
            z = zero
        );
        assert_eq!(text, want);
        let (same, csv) = worksheet(&p).unwrap();
        assert_eq!(same, sheet);
        assert!(csv.contains("3.1(a),\"Outward taxable supplies"));
        assert!(csv.contains(",1000.01,180.00,0.00,0.00,0.00\r\n"));
        assert!(csv.contains("6.1,\"Tax paid in cash, reverse charge included\",,180.00,"));
    }

    #[test]
    fn a_return_of_more_notes_than_sales_is_left_to_the_portal() {
        let mut p = payload(1_000_000);
        for t in &mut p.table_3b {
            t.taxable = -t.taxable;
        }
        assert!(!write(&p).unwrap().0.refused.is_empty());
    }
}
