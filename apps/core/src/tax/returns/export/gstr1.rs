//! GSTR-1 as the portal's JSON, "GSTR1 - Save GSTR1 data" request schema v4.1.

use std::collections::BTreeMap;

use rust_decimal::Decimal;

use super::{period_of, rate, two, Sheet};
use crate::finance::commands::CommandError;
use crate::tax::export::json_writer::J;
use crate::tax::returns::classify::{Placed, Reported};
use crate::tax::returns::prepare::Payload;
use crate::tax::returns::values::{DocKind, Heads, Nature};

type Fields = Vec<(&'static str, J)>;
/// The taxable value and tax of a document or a group, by rate.
type ByRate = BTreeMap<Decimal, (Decimal, Heads)>;
/// Documents that share a key, with the part of each that is in the table.
type Groups<'d> = BTreeMap<&'d str, Vec<(&'d Reported, ByRate)>>;

const B2B: &[&str] = &["4-B2B", "6B-SEZ", "6C-DE"];
const NIL: &[&str] = &["8-NIL-EXEMPT", "8-NON-GST"];

fn in_tables<'d>(d: &'d Reported, tables: &'d [&'static str]) -> impl Iterator<Item = &'d Placed> {
    d.records.iter().filter(move |p| {
        p.section
            .as_deref()
            .is_some_and(|section| tables.contains(&section))
    })
}

fn by_rate(d: &Reported, tables: &[&'static str]) -> ByRate {
    let mut out = ByRate::new();
    for p in in_tables(d, tables) {
        let row = out.entry(p.record.rate).or_default();
        row.0 += p.record.taxable;
        row.1 += p.record.tax;
    }
    out
}

fn grouped<'d>(
    documents: &[&'d Reported],
    tables: &[&'static str],
    key: impl Fn(&'d Reported) -> &'d str,
) -> Groups<'d> {
    let mut out = Groups::new();
    for d in documents.iter().copied() {
        let rows = by_rate(d, tables);
        if !rows.is_empty() {
            out.entry(key(d)).or_default().push((d, rows));
        }
    }
    out
}

fn gstin(d: &Reported) -> &str {
    d.gstin.as_deref().unwrap_or_default()
}

fn place(d: &Reported) -> &str {
    d.place_of_supply.as_deref().unwrap_or_default()
}

/// How the format names a sale to a registered customer.
fn invoice_type(d: &Reported) -> &'static str {
    match d.supply_type.as_str() {
        "SEZWP" => "SEWP",
        "SEZWOP" => "SEWOP",
        "DEXP" => "DE",
        _ => "R",
    }
}

/// Whether tax was charged as CGST and SGST. Zero-rate lines have no tax to
/// tell by, so the place of supply decides.
fn is_intra(own_state: &str, d: &Reported, tax: &Heads) -> bool {
    if !tax.igst.is_zero() {
        return false;
    }
    !tax.cgst.is_zero()
        || !tax.sgst.is_zero()
        || (matches!(d.supply_type.as_str(), "B2B" | "B2C" | "DEXP") && place(d) == own_state)
}

/// The `itms` of a document, one per rate.
fn items(s: &mut Sheet, table: &'static str, d: &Reported, rows: &ByRate, own_state: &str) -> J {
    let list = rows
        .iter()
        .enumerate()
        .map(|(i, (percent, (taxable, tax)))| {
            let mut detail: Fields = vec![
                ("rt", rate(*percent)),
                (
                    "txval",
                    two(s.unsigned(table, &d.number, "txval", *taxable)),
                ),
            ];
            detail.extend(heads(s, table, &d.number, tax, is_intra(own_state, d, tax)));
            J::Obj(vec![
                ("num", J::int(i as i64 + 1)),
                ("itm_det", J::Obj(detail)),
            ])
        })
        .collect();
    J::Arr(list)
}

/// The tax of a row: IGST, or CGST and SGST. Cess is always zero, because the
/// books have none.
fn heads(s: &mut Sheet, table: &'static str, row: &str, tax: &Heads, intra: bool) -> Fields {
    let mut out = if intra {
        vec![
            ("camt", two(s.money(table, row, "camt", tax.cgst))),
            ("samt", two(s.money(table, row, "samt", tax.sgst))),
        ]
    } else {
        vec![("iamt", two(s.money(table, row, "iamt", tax.igst)))]
    };
    out.push(("csamt", two(Decimal::ZERO)));
    out
}

/// A document's number, date and whole value.
fn identity(
    s: &mut Sheet,
    table: &'static str,
    d: &Reported,
    names: (&'static str, &'static str),
) -> Fields {
    vec![
        (names.0, J::str(s.text(&d.number, &d.number))),
        (names.1, J::str(d.date.format("%d-%m-%Y").to_string())),
        (
            "val",
            two(s.unsigned(table, &d.number, "val", d.invoice_value)),
        ),
    ]
}

fn registered_sales(s: &mut Sheet, documents: &[&Reported], own_state: &str) -> Vec<J> {
    grouped(documents, B2B, gstin)
        .into_iter()
        .map(|(ctin, list)| {
            let invoices = list
                .into_iter()
                .map(|(d, rows)| {
                    let mut fields = identity(s, "b2b", d, ("inum", "idt"));
                    fields.push(("pos", J::str(s.text(&d.number, place(d)))));
                    fields.push(("rchrg", J::str("N")));
                    fields.push(("inv_typ", J::str(invoice_type(d))));
                    fields.push(("itms", items(s, "b2b", d, &rows, own_state)));
                    J::Obj(fields)
                })
                .collect();
            J::Obj(vec![
                ("ctin", J::str(s.text("Customer GSTIN", ctin))),
                ("inv", J::Arr(invoices)),
            ])
        })
        .collect()
}

fn large_consumer_sales(s: &mut Sheet, documents: &[&Reported], own_state: &str) -> Vec<J> {
    grouped(documents, &["5-B2CL"], place)
        .into_iter()
        .map(|(pos, list)| {
            let invoices = list
                .into_iter()
                .map(|(d, rows)| {
                    let mut fields = identity(s, "b2cl", d, ("inum", "idt"));
                    fields.push(("itms", items(s, "b2cl", d, &rows, own_state)));
                    J::Obj(fields)
                })
                .collect();
            J::Obj(vec![
                ("pos", J::str(s.text("Place of supply", pos))),
                ("inv", J::Arr(invoices)),
            ])
        })
        .collect()
}

/// Other consumer sales net of their notes, by place of supply and rate.
fn consumer_sales(s: &mut Sheet, documents: &[&Reported], own_state: &str) -> Vec<J> {
    let mut totals: BTreeMap<(&str, Decimal), (Decimal, Heads)> = BTreeMap::new();
    for d in documents {
        for p in in_tables(d, &["7-B2CS"]) {
            let row = totals.entry((place(d), p.record.rate)).or_default();
            row.0 += p.record.taxable * d.kind.sign();
            row.1 += p.record.tax.map(|v| v * d.kind.sign());
        }
    }
    totals
        .into_iter()
        .map(|((pos, percent), (taxable, tax))| {
            let intra = pos == own_state;
            let row = format!("{pos} at {}%", percent.normalize());
            let mut fields: Fields = vec![
                ("sply_ty", J::str(if intra { "INTRA" } else { "INTER" })),
                ("rt", rate(percent)),
                ("typ", J::str("OE")),
                ("pos", J::str(s.text(&row, pos))),
                ("txval", two(s.money("b2cs", &row, "txval", taxable))),
            ];
            fields.extend(heads(s, "b2cs", &row, &tax, intra));
            J::Obj(fields)
        })
        .collect()
}

fn registered_notes(s: &mut Sheet, documents: &[&Reported], own_state: &str) -> Vec<J> {
    grouped(documents, &["9B-CDNR"], gstin)
        .into_iter()
        .map(|(ctin, list)| {
            let notes = list
                .into_iter()
                .map(|(d, rows)| {
                    let mut fields: Fields = vec![("ntty", J::str("C"))];
                    fields.extend(identity(s, "cdnr", d, ("nt_num", "nt_dt")));
                    fields.push(("pos", J::str(s.text(&d.number, place(d)))));
                    fields.push(("rchrg", J::str("N")));
                    fields.push(("inv_typ", J::str(invoice_type(d))));
                    fields.push(("itms", items(s, "cdnr", d, &rows, own_state)));
                    J::Obj(fields)
                })
                .collect();
            J::Obj(vec![
                ("ctin", J::str(s.text("Customer GSTIN", ctin))),
                ("nt", J::Arr(notes)),
            ])
        })
        .collect()
}

/// Notes to unregistered customers for large sales, and notes for exports.
fn other_notes(s: &mut Sheet, documents: &[&Reported], own_state: &str) -> Vec<J> {
    let mut out = Vec::new();
    for d in documents {
        let rows = by_rate(d, &["9B-CDNUR"]);
        if rows.is_empty() {
            continue;
        }
        let kind = match d.supply_type.as_str() {
            "EXPWP" => "EXPWP",
            "EXPWOP" => "EXPWOP",
            _ => "B2CL",
        };
        let mut fields: Fields = vec![("typ", J::str(kind)), ("ntty", J::str("C"))];
        fields.extend(identity(s, "cdnur", d, ("nt_num", "nt_dt")));
        if kind == "B2CL" {
            fields.push(("pos", J::str(s.text(&d.number, place(d)))));
        }
        fields.push(("itms", items(s, "cdnur", d, &rows, own_state)));
        out.push(J::Obj(fields));
    }
    out
}

/// Exports. The shipping bill is left for the portal: the books do not keep it.
fn exports(s: &mut Sheet, documents: &[&Reported]) -> Vec<J> {
    [(true, "WPAY"), (false, "WOPAY")]
        .into_iter()
        .filter_map(|(paid, name)| {
            let mut invoices = Vec::new();
            for d in documents
                .iter()
                .filter(|d| (d.supply_type == "EXPWP") == paid)
            {
                let rows = by_rate(d, &["6A-EXP"]);
                if rows.is_empty() {
                    continue;
                }
                let mut fields = identity(s, "exp", d, ("inum", "idt"));
                let list = rows
                    .iter()
                    .map(|(percent, (taxable, tax))| {
                        let mut row: Fields = vec![
                            (
                                "txval",
                                two(s.unsigned("exp", &d.number, "txval", *taxable)),
                            ),
                            ("rt", rate(*percent)),
                        ];
                        row.extend(heads(s, "exp", &d.number, tax, false));
                        J::Obj(row)
                    })
                    .collect();
                fields.push(("itms", J::Arr(list)));
                invoices.push(J::Obj(fields));
            }
            (!invoices.is_empty())
                .then(|| J::Obj(vec![("exp_typ", J::str(name)), ("inv", J::Arr(invoices))]))
        })
        .collect()
}

/// Sales without tax: nil-rated, exempt and outside GST.
fn untaxed_sales(s: &mut Sheet, documents: &[&Reported], own_state: &str) -> Vec<J> {
    let mut totals: BTreeMap<&'static str, [Decimal; 3]> = BTreeMap::new();
    for d in documents {
        for p in in_tables(d, NIL) {
            let kind = match (place(d) == own_state, d.gstin.is_some()) {
                (false, true) => "INTRB2B",
                (false, false) => "INTRB2C",
                (true, true) => "INTRAB2B",
                (true, false) => "INTRAB2C",
            };
            let column = match p.record.nature {
                Nature::Exempt => 1,
                Nature::NonGst => 2,
                Nature::NilRated | Nature::Taxable => 0,
            };
            totals.entry(kind).or_default()[column] += p.record.taxable * d.kind.sign();
        }
    }
    totals
        .into_iter()
        .map(|(kind, [nil, exempt, outside])| {
            J::Obj(vec![
                ("sply_ty", J::str(kind)),
                ("nil_amt", two(s.money("nil", kind, "nil_amt", nil))),
                ("expt_amt", two(s.money("nil", kind, "expt_amt", exempt))),
                ("ngsup_amt", two(s.money("nil", kind, "ngsup_amt", outside))),
            ])
        })
        .collect()
}

fn hsn_summary(s: &mut Sheet, p: &Payload, registered: bool) -> Vec<J> {
    p.hsn
        .iter()
        .filter(|r| r.b2b == registered)
        .enumerate()
        .map(|(i, r)| {
            let row = format!("{} at {}% in {}", r.hsn, r.rate.normalize(), r.uqc);
            let quantity = s.quantity("hsn", &row, r.quantity);
            J::Obj(vec![
                ("num", J::int(i as i64 + 1)),
                ("hsn_sc", J::str(s.text(&row, &r.hsn))),
                ("uqc", J::str(s.text(&row, &r.uqc))),
                ("qty", two(quantity)),
                ("rt", rate(r.rate)),
                ("txval", two(s.money("hsn", &row, "txval", r.taxable))),
                ("iamt", two(s.money("hsn", &row, "iamt", r.tax.igst))),
                ("camt", two(s.money("hsn", &row, "camt", r.tax.cgst))),
                ("samt", two(s.money("hsn", &row, "samt", r.tax.sgst))),
                ("csamt", two(Decimal::ZERO)),
            ])
        })
        .collect()
}

/// The number series: 1 is invoices for outward supply and 5 is credit notes.
fn documents_issued(s: &mut Sheet, p: &Payload) -> Vec<J> {
    [(DocKind::Invoice, 1), (DocKind::CreditNote, 5)]
        .into_iter()
        .filter_map(|(kind, code)| {
            let rows: Vec<J> = p
                .series
                .iter()
                .filter(|r| r.kind == kind)
                .enumerate()
                .map(|(i, r)| {
                    J::Obj(vec![
                        ("num", J::int(i as i64 + 1)),
                        ("from", J::str(s.text(&r.from, &r.from))),
                        ("to", J::str(s.text(&r.to, &r.to))),
                        ("totnum", J::int(i64::from(r.total))),
                        ("cancel", J::int(i64::from(r.cancelled))),
                        ("net_issue", J::int(i64::from(r.net))),
                    ])
                })
                .collect();
            (!rows.is_empty())
                .then(|| J::Obj(vec![("doc_num", J::int(code)), ("docs", J::Arr(rows))]))
        })
        .collect()
}

/// Write the file. Tables without a row are left out.
pub fn write(p: &Payload) -> Result<(Sheet, J), CommandError> {
    let mut sheet = Sheet::default();
    let s = &mut sheet;
    let own_state = p.gstin.get(..2).unwrap_or_default();
    let mut documents: Vec<&Reported> = p.documents.iter().collect();
    documents
        .sort_by(|a, b| (a.date, &a.number, a.header_id).cmp(&(b.date, &b.number, b.header_id)));
    let documents = documents.as_slice();
    let mut file: Fields = vec![
        ("gstin", J::str(s.text("GSTIN", &p.gstin))),
        ("fp", J::str(period_of(p)?.portal_text())),
    ];
    for (name, rows) in [
        ("b2b", registered_sales(s, documents, own_state)),
        ("b2cl", large_consumer_sales(s, documents, own_state)),
        ("b2cs", consumer_sales(s, documents, own_state)),
        ("cdnr", registered_notes(s, documents, own_state)),
        ("cdnur", other_notes(s, documents, own_state)),
        ("exp", exports(s, documents)),
    ] {
        if !rows.is_empty() {
            file.push((name, J::Arr(rows)));
        }
    }
    let untaxed = untaxed_sales(s, documents, own_state);
    if !untaxed.is_empty() {
        file.push(("nil", J::Obj(vec![("inv", J::Arr(untaxed))])));
    }
    let hsn: Fields = [("hsn_b2b", true), ("hsn_b2c", false)]
        .into_iter()
        .map(|(name, registered)| (name, hsn_summary(s, p, registered)))
        .filter(|(_, rows)| !rows.is_empty())
        .map(|(name, rows)| (name, J::Arr(rows)))
        .collect();
    if !hsn.is_empty() {
        file.push(("hsn", J::Obj(hsn)));
    }
    let issued = documents_issued(s, p);
    if !issued.is_empty() {
        file.push(("doc_issue", J::Obj(vec![("doc_det", J::Arr(issued))])));
    }
    Ok((sheet, J::Obj(file)))
}
