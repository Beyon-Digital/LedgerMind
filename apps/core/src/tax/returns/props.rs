//! Property and rule tests over generated documents.

use std::collections::{BTreeMap, BTreeSet};

use proptest::prelude::*;
use rust_decimal::Decimal;
use uuid::Uuid;

use super::books::{build_records, SupplierRef};
use super::classify::{classify, nothing_is_missing, portal_number, Reported};
use super::filing::LaterVoid;
use super::gstr2b::{Row, RowKind, Statement};
use super::prepare::{build, fingerprint, payload_schema, Inputs, Payload, BUILDER_VERSION};
use super::reconcile::{reconcile, MonthStatement, Outcome, Reconciled};
use super::review::{Attestation, Decisions, NoteLink};
use super::testkit::{
    day, doc, doc_gen, docs, inputs, registration, DocGen, LineGen, OTHER_GSTIN, OWN_GSTIN,
};
use super::tieout::{Reason, Side, TaxLine};
use super::values::{paise, DocKind, Head, Heads, Nature};
use super::{ReturnForm, TaxPeriod};

fn line(net: i64, slab: usize) -> LineGen {
    LineGen {
        net,
        slab,
        category: None,
        credit: None,
        coded: true,
    }
}

fn sale(lines: Vec<LineGen>) -> DocGen {
    DocGen {
        kind: 0,
        void: false,
        issued: 40,
        booked: 40,
        registered: true,
        interstate: false,
        reverse_charge: false,
        foreign: false,
        linked: false,
        lines,
    }
}

fn section(g: &DocGen, form: ReturnForm) -> Vec<String> {
    let docs = [doc(1, g)];
    classify(form, &registration(), &docs, &BTreeMap::new())
        .documents
        .iter()
        .flat_map(|d| &d.records)
        .filter_map(|p| p.section.clone())
        .collect()
}

fn codes(g: &DocGen, form: ReturnForm) -> Vec<String> {
    let docs = [doc(1, g)];
    classify(form, &registration(), &docs, &BTreeMap::new())
        .exceptions
        .iter()
        .map(|e| e.code.clone())
        .collect()
}

#[test]
fn an_intra_state_line_and_an_inter_state_line_have_the_same_combined_rate() {
    let own = registration();
    for interstate in [false, true] {
        let mut g = sale(vec![
            line(1_000_000, 2),
            line(2_000_000, 1),
            line(500_000, 2),
        ]);
        g.interstate = interstate;
        let records = build_records(&doc(1, &g), &own, None).expect("records");
        let rates: Vec<Decimal> = records.iter().map(|r| r.rate).collect();
        assert_eq!(rates, [Decimal::from(5), Decimal::from(18)]);
        assert_eq!(records[1].lines, [1, 3]);
        assert_eq!(records[1].taxable, Decimal::from(150));
        assert_eq!(records[1].tax.total(), Decimal::from(27));
        assert_eq!(records[1].tax.igst.is_zero(), !interstate);
    }
}

#[test]
fn sales_go_to_the_table_the_portal_expects() {
    let taxed = || vec![line(1_000_000, 2)];
    assert_eq!(section(&sale(taxed()), ReturnForm::Gstr1), ["4-B2B"]);
    let mut consumer = sale(taxed());
    consumer.registered = false;
    assert_eq!(section(&consumer, ReturnForm::Gstr1), ["7-B2CS"]);
    consumer.interstate = true;
    assert_eq!(section(&consumer, ReturnForm::Gstr1), ["7-B2CS"]);
    // Above one lakh, tax included, an inter-state consumer invoice is large.
    consumer.lines = vec![line(1_000_000_000, 2)];
    assert_eq!(section(&consumer, ReturnForm::Gstr1), ["5-B2CL"]);
    // A zero-rate line needs its reason, from the item or from a person.
    let mut nil = sale(vec![line(1_000_000, 0)]);
    assert_eq!(codes(&nil, ReturnForm::Gstr1), ["zero_rate_nature_unknown"]);
    nil.lines[0].category = Some("exempt");
    assert_eq!(section(&nil, ReturnForm::Gstr1), ["8-NIL-EXEMPT"]);
    nil.lines[0].category = Some("non-gst");
    assert_eq!(section(&nil, ReturnForm::Gstr1), ["8-NON-GST"]);
    // One document can be in two tables.
    let mut both = sale(vec![line(1_000_000, 2), line(1_000_000, 0)]);
    both.lines[1].category = Some("nil-rated");
    assert_eq!(section(&both, ReturnForm::Gstr1), ["8-NIL-EXEMPT", "4-B2B"]);
}

#[test]
fn a_consumer_credit_note_goes_where_its_invoice_went() {
    let mut note = sale(vec![line(1_000_000, 2)]);
    note.kind = 1;
    note.registered = false;
    note.interstate = true;
    assert_eq!(codes(&note, ReturnForm::Gstr1), ["section_unknown"]);
    // The generated original is an August invoice of 2.5 lakh: large.
    note.linked = true;
    assert_eq!(section(&note, ReturnForm::Gstr1), ["9B-CDNUR"]);
    note.interstate = false;
    let documents = [doc(1, &note)];
    let found = classify(
        ReturnForm::Gstr1,
        &registration(),
        &documents,
        &BTreeMap::new(),
    );
    assert_eq!(found.sections[0].code, "7-B2CS");
    assert_eq!(found.sections[0].taxable, Decimal::from(-100));
    assert_eq!(found.hsn[0].taxable, Decimal::from(-100));
}

#[test]
fn a_document_that_cannot_be_placed_says_why() {
    let own = registration();
    let mut d = doc(1, &sale(vec![line(1_000_000, 2)]));
    d.lines[0].taxes[0].rate = Decimal::from(8);
    let code = |d: &super::books::Doc| {
        build_records(d, &own, None).expect_err("refused")[0]
            .code
            .clone()
    };
    assert_eq!(code(&d), "tax_component_mismatch");
    d.lines[0].taxes[0].component = "CESS".into();
    assert_eq!(code(&d), "tax_component_unknown");
    d.reverse_charge = true;
    assert_eq!(code(&d), "outward_reverse_charge_unsupported");
    d.lines[0].taxes[0].registration_id = Some(Uuid::from_u128(77));
    assert_eq!(code(&d), "other_tax_registration");
    d.lines[0].taxes.clear();
    assert_eq!(code(&d), "no_gst_code");
    assert_eq!(
        build_records(&d, &own, Some(Nature::NonGst)).expect("decided")[0].nature,
        Nature::NonGst
    );
    d.currency = "USD".into();
    assert!(build_records(&d, &own, Some(Nature::NonGst)).is_err());

    // With two GSTINs, a document that names neither belongs to no return.
    let mut several = registration();
    several.sole = false;
    let mut unnamed = doc(1, &sale(vec![line(1_000_000, 2)]));
    assert!(build_records(&unnamed, &several, None).is_ok());
    unnamed.registration_id = None;
    assert_eq!(
        build_records(&unnamed, &several, None).expect_err("refused")[0].code,
        "registration_unknown"
    );
    assert!(build_records(&unnamed, &own, None).is_ok());
}

#[test]
fn hsn_and_document_numbers_are_checked_for_the_portal() {
    let mut d = doc(1, &sale(vec![line(1_000_000, 2)]));
    d.lines[0].hsn = Some("99".into());
    d.number = "INV 1".into();
    let docs = [d];
    let list = |form| {
        classify(form, &registration(), &docs, &BTreeMap::new())
            .exceptions
            .iter()
            .map(|e| e.code.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        list(ReturnForm::Gstr1),
        ["document_number_invalid", "hsn_missing"]
    );
    assert!(list(ReturnForm::Gstr3b).is_empty());
    for (number, good) in [
        ("INV/26-27/001", true),
        ("0", false),
        ("", false),
        ("A", true),
        ("12345678901234567", false),
        ("-/0", false),
    ] {
        assert_eq!(portal_number(number), good, "{number}");
    }
}

fn october() -> TaxPeriod {
    TaxPeriod::parse("2026-10", 1).expect("a month")
}

fn manual(output: bool, amount: Decimal) -> TaxLine {
    TaxLine {
        journal_id: Uuid::from_u128(42),
        ordinal: 1,
        date: day("2026-10-20"),
        component: "IGST".into(),
        output,
        amount,
        document: None,
    }
}

#[test]
fn tax_posted_outside_documents_is_named() {
    let list = [doc(1, &sale(vec![line(1_000_000, 2)]))];
    let good = inputs(ReturnForm::Gstr3b, october(), &list);
    let payload = build(&good).expect("payload");
    assert!(
        payload.tie_out.holds && payload.exceptions.is_empty(),
        "{payload:?}"
    );
    assert_eq!(payload.schema, payload_schema());
    assert_eq!(payload.schema, format!("gst-return/{BUILDER_VERSION}"));

    // Output tax nobody can place stops the return.
    let mut by_hand = good.clone();
    by_hand
        .ledger
        .as_mut()
        .expect("lines")
        .push(manual(true, Decimal::from(5)));
    let payload = build(&by_hand).expect("payload");
    assert!(!payload.tie_out.holds && payload.is_blocked());
    assert_eq!(payload.exceptions[0].code, "ledger_tieout");

    // Input tax outside bills claims nothing, so it is only pointed out, and
    // it is no part of a GSTR-1.
    let mut by_hand = good.clone();
    by_hand
        .ledger
        .as_mut()
        .expect("lines")
        .push(manual(false, Decimal::from(5)));
    let payload = build(&by_hand).expect("payload");
    assert!(payload.tie_out.holds && !payload.is_blocked());
    assert_eq!(payload.tie_out.items[0].reason, Reason::OutsideDocuments);
    by_hand.form = ReturnForm::Gstr1;
    assert!(build(&by_hand).expect("payload").exceptions.is_empty());

    // A journal that says something else than its document stops it too.
    let mut wrong = good.clone();
    wrong.ledger.as_mut().expect("lines")[0].amount += Decimal::new(1, 4);
    assert!(build(&wrong).expect("payload").is_blocked());
    // And so does a ledger that cannot be read.
    let mut unread = good;
    unread.ledger = None;
    assert!(build(&unread).expect("payload").is_blocked());
}

#[test]
fn an_empty_period_is_nil_only_when_a_person_says_so() {
    let mut empty = inputs(ReturnForm::Gstr1, october(), &[]);
    assert!(!build(&empty).expect("payload").nil);
    empty.decisions.sales_complete = true;
    assert!(!build(&empty).expect("payload").nil);
    empty.decisions.purchases_complete = true;
    let nil = build(&empty).expect("payload");
    assert!(nil.nil && nil.tie_out.holds && !nil.is_blocked());
}

/// Requirements 2.3a and 2.4 on the pure builder: a late document counts and
/// says so; a cancellation blocks until a person has seen it; only a bill's
/// credit comes back, and only then.
#[test]
fn events_after_a_filing_are_accounted_for_once_seen() {
    let list = [doc(1, &sale(vec![line(1_000_000, 2)]))];
    let mut i = inputs(ReturnForm::Gstr3b, october(), &list);
    i.late.insert(list[0].header_id);
    let bill = Uuid::from_u128(7);
    let void = |header_id: Uuid, kind: DocKind| LaterVoid {
        header_id,
        kind,
        number: "7".into(),
        reported_in: "2026-09".into(),
        voided_on: day("2026-10-02"),
        credit: Heads {
            igst: Decimal::from(9),
            ..Heads::default()
        },
    };
    let sold = Uuid::from_u128(8);
    i.voids = vec![void(bill, DocKind::Bill), void(sold, DocKind::Invoice)];
    let payload = build(&i).expect("payload");
    let codes: Vec<(&str, bool)> = payload
        .exceptions
        .iter()
        .filter(|e| matches!(e.code.as_str(), "reported_late" | "voided_after_filing"))
        .map(|e| (e.code.as_str(), e.is_blocking()))
        .collect();
    assert_eq!(
        codes,
        [
            ("voided_after_filing", true),
            ("voided_after_filing", true),
            ("reported_late", false)
        ]
    );
    assert!(payload.credit.expect("table 4").net().is_zero());
    i.decisions.voids_acknowledged.insert(bill, true);
    i.decisions.voids_acknowledged.insert(sold, true);
    let payload = build(&i).expect("payload");
    assert_eq!(
        payload.credit.expect("table 4").net().igst,
        Decimal::from(-9)
    );
    assert_eq!(
        payload.table_3b[0].taxable,
        Decimal::from(100),
        "a cancelled sale's tax stays as reported"
    );
    assert_eq!(payload.corrections, i.voids);
}

/// Every way of changing one input.
fn changed(i: &Inputs, which: usize) -> Inputs {
    let mut c = i.clone();
    match which {
        0 => match c.docs.first_mut() {
            Some(d) => d.row_version += 1,
            None => c.docs.push(doc(99, &sale(vec![line(1, 2)]))),
        },
        1 => match c.docs.first_mut() {
            Some(d) => d.party.push('.'),
            None => c.registration.gstin.push('.'),
        },
        2 => c
            .ledger
            .get_or_insert_with(Vec::new)
            .push(manual(true, Decimal::ONE)),
        3 => c.decisions.sales_complete = !c.decisions.sales_complete,
        4 => c.registration.pack_version.push('.'),
        5 => c.preferences_version += 1,
        6 => {
            c.decisions
                .outward_treatments
                .insert(Uuid::from_u128(1001), Nature::Exempt);
        }
        7 => c.statements.push(MonthStatement {
            month: "2026-10".into(),
            version: Some(1),
            digest: Some("d".into()),
            statement: None,
        }),
        8 => c.voids.push(LaterVoid {
            header_id: Uuid::from_u128(7),
            kind: DocKind::Bill,
            number: "BIL-7".into(),
            reported_in: "2026-09".into(),
            voided_on: day("2026-10-02"),
            credit: Heads::default(),
        }),
        10 => c.carried = Some(Heads::default()),
        11 => c.credit_in_books = Some(Heads::default()),
        9 => {
            c.late.insert(Uuid::from_u128(1001));
        }
        _ => c.registration.sole = !c.registration.sole,
    }
    c
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    /// The tie-out holds for every return the posting rules can produce, and
    /// every difference between the ledger of a month and its return is one
    /// named document.
    #[test]
    fn the_tie_out_names_every_difference(list in prop::collection::vec(doc_gen(), 0..12)) {
        let all = docs(&list);
        for form in ReturnForm::ALL {
            let i = inputs(form, october(), &all);
            let payload = build(&i).unwrap();
            prop_assert!(payload.tie_out.holds, "{:?}", payload.exceptions);
            prop_assert!(payload.exceptions.iter().all(|e| e.code != "ledger_tieout"));
            for side in &payload.tie_out.sides {
                prop_assert_eq!(side.ledger, side.reported + side.named_items);
                let named: Heads = payload
                    .tie_out
                    .items
                    .iter()
                    .filter(|t| t.side == side.side)
                    .map(|t| t.amount)
                    .sum();
                prop_assert_eq!(named, side.named_items);
            }
            if form == ReturnForm::Gstr1 {
                prop_assert!(payload.tie_out.sides.iter().all(|s| s.side == Side::Output));
            }
        }
    }

    /// Property 14: Preparation is idempotent on its inputs. The same inputs
    /// give the same digest, the same return and the same exceptions, and the
    /// return reads back from storage as it was written; changing any one
    /// input changes the digest.
    /// Validates: Requirements 4.1, 4.2, 4.3, 4.6, 4.8.
    #[test]
    fn p14_preparation_is_idempotent_on_its_inputs(
        list in prop::collection::vec(doc_gen(), 0..8),
        one in any::<bool>(),
        which in 0usize..13,
    ) {
        let form = if one { ReturnForm::Gstr1 } else { ReturnForm::Gstr3b };
        let i = inputs(form, october(), &docs(&list));
        let digest = fingerprint(&i).unwrap();
        prop_assert_eq!(&digest, &fingerprint(&i.clone()).unwrap());
        let payload = build(&i).unwrap();
        prop_assert_eq!(&payload, &build(&i.clone()).unwrap());
        let text = serde_json::to_value(&payload).unwrap().to_string();
        let read: Payload =
            serde_json::from_value(serde_json::from_str(&text).unwrap()).unwrap();
        prop_assert_eq!(&read, &payload);
        prop_assert_ne!(&digest, &fingerprint(&changed(&i, which)).unwrap());
        let mut other_form = i.clone();
        other_form.form = if one { ReturnForm::Gstr3b } else { ReturnForm::Gstr1 };
        prop_assert_ne!(&digest, &fingerprint(&other_form).unwrap());
    }

    /// Property 1: Book records are a pure function of issued documents.
    /// Building twice gives the same records, a document voided before the
    /// return is prepared is in no table and counted as cancelled in its
    /// series, and every record holds exactly the sums of the frozen line and
    /// tax rows it was built from.
    /// Validates: Requirements 2.1, 2.3, 2.5.
    #[test]
    fn p1_records_are_a_pure_function_of_documents(list in prop::collection::vec(doc_gen(), 0..12)) {
        let own = registration();
        let docs = docs(&list);
        let found = classify(ReturnForm::Gstr3b, &own, &docs, &BTreeMap::new());
        prop_assert_eq!(&found, &classify(ReturnForm::Gstr3b, &own, &docs, &BTreeMap::new()));
        let void: BTreeSet<Uuid> = docs.iter().filter(|d| d.void).map(|d| d.header_id).collect();
        prop_assert!(found.documents.iter().all(|d| !void.contains(&d.header_id)));
        let cancelled: u32 = found.series.iter().map(|s| s.cancelled).sum();
        let outward_void = docs.iter().filter(|d| d.void && d.kind.is_outward()).count();
        prop_assert_eq!(cancelled as usize, outward_void);
        for d in &found.documents {
            let source = docs.iter().find(|s| s.header_id == d.header_id).unwrap();
            for p in &d.records {
                let lines: Vec<_> = source
                    .lines
                    .iter()
                    .filter(|l| p.record.lines.contains(&l.ordinal))
                    .collect();
                let net: Decimal = lines.iter().map(|l| l.net).sum();
                let tax: Decimal = lines.iter().flat_map(|l| &l.taxes).map(|t| t.amount).sum();
                prop_assert_eq!(p.record.taxable, net);
                prop_assert_eq!(p.record.tax.total(), tax);
            }
        }
    }

    /// Property 2: Basis-date period assignment. With no filing recorded, a
    /// document is in period P exactly when its basis date (the issue date of
    /// a sale or credit note, the booking date of a bill or debit note) lies
    /// in P, so every document is in one month and that month's quarter only.
    /// Validates: Requirements 2.2.
    #[test]
    fn p2_a_document_is_in_the_period_of_its_basis_date(g in doc_gen()) {
        let d = doc(1, &g);
        let basis = if matches!(d.kind, DocKind::Invoice | DocKind::CreditNote) {
            d.issue_date
        } else {
            d.accounting_date
        };
        let mut months = Vec::new();
        for month in ["2026-08", "2026-09", "2026-10", "2026-11", "2026-12", "2027-01"] {
            let period = TaxPeriod::parse(month, 1).unwrap();
            prop_assert_eq!(
                d.belongs_to(&period),
                period.start() <= basis && basis < period.next_start()
            );
            if d.belongs_to(&period) {
                months.push(period);
            }
        }
        prop_assert_eq!(months.len(), 1);
        let mut quarters = 0;
        for start in ["2026-07", "2026-10", "2027-01"] {
            let quarter = TaxPeriod::parse(start, 3).unwrap();
            if d.belongs_to(&quarter) {
                quarters += 1;
                prop_assert!(quarter.contains(months[0].start()));
            }
        }
        prop_assert_eq!(quarters, 1);
        prop_assert!(basis >= day("2026-09-01"));
    }

    /// Property 3: No silent omission, grouped by combined rate. Every line is
    /// in exactly one record, records differ in combined rate or in why they
    /// are at zero, every record of a document that is in the return is in
    /// exactly one table, and a document with a blocking exception gives no
    /// record at all and is named.
    /// Validates: Requirements 2.5, 2.5a, 2.7, 2.8, 2.9, 2.10.
    #[test]
    fn p3_no_document_is_silently_omitted(
        list in prop::collection::vec(doc_gen(), 1..12),
        one in any::<bool>(),
    ) {
        let own = registration();
        let docs = docs(&list);
        let form = if one { ReturnForm::Gstr1 } else { ReturnForm::Gstr3b };
        let docs: Vec<_> = docs
            .into_iter()
            .filter(|d| !one || d.kind.is_outward())
            .collect();
        let found = classify(form, &own, &docs, &BTreeMap::new());
        prop_assert!(nothing_is_missing(&docs, &found));
        let mut sections: BTreeMap<&str, (Decimal, Heads)> = BTreeMap::new();
        for d in &found.documents {
            let mut seen = BTreeSet::new();
            for p in &d.records {
                prop_assert!(seen.insert((p.record.rate, p.record.nature, p.record.reverse_charge)));
                prop_assert_eq!(p.section.is_some(), d.kind.is_outward());
                if let Some(code) = &p.section {
                    let total = sections.entry(code.as_str()).or_default();
                    total.0 += p.record.taxable * d.kind.sign();
                    total.1 += p.record.tax.map(|v| v * d.kind.sign());
                }
            }
        }
        for s in &found.sections {
            prop_assert_eq!(sections.remove(s.code.as_str()), Some((s.taxable, s.tax)));
        }
        prop_assert!(sections.is_empty());
        for id in &found.excluded {
            prop_assert!(found.documents.iter().all(|d| d.header_id != *id));
        }
        if one {
            // Table 12 accounts for the same taxable value as the tables.
            let tables: Decimal = found.sections.iter().map(|s| s.taxable).sum();
            let hsn: Decimal = found.hsn.iter().map(|r| r.taxable).sum();
            prop_assert_eq!(tables, hsn);
        }
    }
}

// ----------------------------------------------------------------------
// GSTR-2B (slice 4)
// ----------------------------------------------------------------------

/// A generated purchase and what the supplier reported of it.
#[derive(Debug, Clone)]
struct Purchase {
    net: i64,
    slab: usize,
    interstate: bool,
    credit: Option<&'static str>,
    /// Few numbers and dates, so that some collide.
    number: u8,
    on: u64,
    /// The intake recorded the supplier's number.
    referenced: bool,
    reported: bool,
    /// The statement is this many paise off.
    off_by: i64,
    available: bool,
    reverse_charge: bool,
    excluded: bool,
}

fn purchase() -> impl Strategy<Value = Purchase> {
    (
        (1i64..5_000_000_000, 1usize..4, any::<bool>()),
        prop::sample::select(vec![
            Some("ELIGIBLE"),
            Some("INELIGIBLE"),
            Some("UNREVIEWED"),
        ]),
        (0u8..12, 0u64..2),
        (
            prop::bool::weighted(0.85),
            prop::bool::weighted(0.85),
            prop::sample::select(vec![0i64, 0, 0, 1, -1]),
        ),
        (
            prop::bool::weighted(0.8),
            prop::bool::weighted(0.1),
            prop::bool::weighted(0.1),
        ),
    )
        .prop_map(
            |(
                (net, slab, interstate),
                credit,
                (number, on),
                (referenced, reported, off_by),
                (available, reverse_charge, excluded),
            )| Purchase {
                net,
                slab,
                interstate,
                credit,
                number,
                on,
                referenced,
                reported,
                off_by,
                available,
                reverse_charge,
                excluded,
            },
        )
}

/// The purchase as a document of the return and as its statement row.
fn both_sides(n: usize, p: &Purchase) -> (Reported, Row) {
    let mut g = sale(vec![line(p.net, p.slab)]);
    g.kind = 2;
    g.issued = 30 + p.on;
    g.booked = 40;
    g.interstate = p.interstate;
    g.linked = true;
    g.lines[0].credit = p.credit;
    let mut d = doc(n, &g);
    let number = format!("s/{}", p.number);
    let date = d.issue_date;
    d.supplier_ref = p.referenced.then(|| SupplierRef {
        number: number.clone(),
        date,
    });
    let found = classify(ReturnForm::Gstr3b, &registration(), &[d], &BTreeMap::new());
    let entry = found.documents[0].clone();
    let mut tax = entry.tax().map(paise);
    let head = if p.interstate { Head::Igst } else { Head::Cgst };
    let moved = tax.get(head) + Decimal::new(p.off_by, 2);
    tax.set(head, moved.max(Decimal::ZERO));
    let row = Row {
        ctin: OTHER_GSTIN.into(),
        supplier: None,
        // The supplier writes it in its own way.
        number: format!(" S/{} ", p.number),
        date,
        kind: RowKind::Invoice,
        taxable: Decimal::ZERO,
        tax,
        cess: Decimal::ZERO,
        available: p.available,
        reverse_charge: p.reverse_charge,
        reason: None,
    };
    (entry, row)
}

fn month(rows: Vec<Row>) -> Vec<MonthStatement> {
    vec![MonthStatement {
        month: "2026-10".into(),
        version: Some(1),
        digest: None,
        statement: Some(Statement {
            gstin: OWN_GSTIN.into(),
            period: "2026-10".into(),
            rows,
            unsupported_tables: vec![],
        }),
    }]
}

fn attested() -> Decisions {
    let conditions = serde_json::from_value(serde_json::json!({
        "business_use": true,
        "goods_or_services_received": true,
        "valid_tax_document": true,
        "supplier_tax_paid": true,
        "return_furnished": true,
        "within_time_limit": true,
        "not_blocked": true,
        "payment_rule_satisfied": true,
    }))
    .expect("conditions");
    Decisions {
        itc_attestation: Some(Attestation {
            conditions,
            excluded: BTreeMap::new(),
        }),
        ..Decisions::default()
    }
}

type Sides = (Vec<Reported>, Vec<Row>, Decisions);

fn sides(list: &[Purchase]) -> Sides {
    let mut decisions = attested();
    let (mut documents, mut rows) = (Vec::new(), Vec::new());
    for (i, p) in list.iter().enumerate() {
        let (entry, row) = both_sides(i + 1, p);
        if p.excluded {
            if let Some(a) = &mut decisions.itc_attestation {
                a.excluded.insert(entry.header_id, true);
            }
        }
        documents.push(entry);
        if p.reported {
            rows.push(row);
        }
    }
    (documents, rows, decisions)
}

fn compare(documents: &[Reported], rows: &[Row], decisions: &Decisions) -> Reconciled {
    reconcile(OWN_GSTIN, documents, &month(rows.to_vec()), decisions)
}

/// The documents whose key no other document shares, with their row when
/// exactly one row has that key.
fn partner<'r>(at: usize, list: &[Purchase], rows: &'r [Row]) -> Option<&'r Row> {
    let p = &list[at];
    let same = |q: &Purchase| q.number == p.number && q.on == p.on;
    if !p.referenced || list.iter().filter(|q| q.referenced && same(q)).count() > 1 {
        return None;
    }
    let number = format!("S/{}", p.number);
    let date = day("2026-09-01") + chrono::Days::new(30 + p.on);
    let mut found = rows
        .iter()
        .filter(|r| r.number.trim() == number && r.date == date);
    found.next().filter(|_| found.next().is_none())
}

#[test]
fn a_statement_that_is_missing_or_partial_says_so() {
    let (documents, _, mut decisions) = sides(&[]);
    let none = [MonthStatement {
        month: "2026-10".into(),
        version: None,
        digest: None,
        statement: None,
    }];
    let found = reconcile(OWN_GSTIN, &documents, &none, &decisions);
    assert!(found.exceptions[0].is_blocking());
    decisions.claim_no_credit = true;
    let found = reconcile(OWN_GSTIN, &documents, &none, &decisions);
    assert_eq!(found.exceptions[0].code, "gstr2b_missing");
    assert!(!found.exceptions[0].is_blocking());
    let mut partial = month(vec![]);
    if let Some(s) = &mut partial[0].statement {
        s.unsupported_tables.push("impg".into());
    }
    let found = reconcile(OWN_GSTIN, &documents, &partial, &decisions);
    assert_eq!(found.exceptions[0].code, "gstr2b_tables_not_read");
}

#[test]
fn notes_take_credit_back_once_when_they_are_linked() {
    let mut g = sale(vec![line(1_000_000, 2)]);
    g.kind = 3;
    let note = doc(1, &g);
    let found = classify(
        ReturnForm::Gstr3b,
        &registration(),
        &[note],
        &BTreeMap::new(),
    );
    let documents = found.documents;
    let row = Row {
        ctin: OTHER_GSTIN.into(),
        supplier: None,
        number: "CN-1".into(),
        date: day("2026-10-05"),
        kind: RowKind::CreditNote,
        taxable: Decimal::from(100),
        tax: documents[0].tax().map(|v| -v),
        cess: Decimal::ZERO,
        available: true,
        reverse_charge: false,
        reason: None,
    };
    let mut decisions = attested();
    let apart = compare(&documents, std::slice::from_ref(&row), &decisions);
    assert_eq!(apart.credit.notes.total(), Decimal::from(36));
    assert_eq!(
        apart
            .exceptions
            .iter()
            .filter(|e| e.code == "credit_note_unlinked")
            .count(),
        2
    );
    decisions.note_links.insert(
        documents[0].header_id,
        NoteLink {
            ctin: OTHER_GSTIN.into(),
            number: "cn-1".into(),
            date: day("2026-10-05"),
        },
    );
    let linked = compare(&documents, std::slice::from_ref(&row), &decisions);
    assert_eq!(linked.credit.notes.total(), Decimal::from(18));
    assert_eq!(linked.rows[0].outcome, Outcome::Matched);
    assert!(linked.exceptions.is_empty());
    // When the two differ, the larger is taken back.
    let mut more = row;
    more.tax.cgst += Decimal::ONE;
    let differing = compare(&documents, &[more], &decisions);
    assert_eq!(differing.rows[0].outcome, Outcome::AmountMismatch);
    assert_eq!(differing.credit.notes.total(), Decimal::from(19));
}

#[test]
fn credit_on_reverse_charge_waits_for_a_person() {
    let mut g = sale(vec![line(1_000_000, 2)]);
    g.kind = 2;
    g.reverse_charge = true;
    let found = classify(
        ReturnForm::Gstr3b,
        &registration(),
        &[doc(1, &g)],
        &BTreeMap::new(),
    );
    assert_eq!(found.table_3b[0].code, "3.1(d)");
    let mut decisions = attested();
    let waiting = compare(&found.documents, &[], &decisions);
    assert!(waiting.credit.net().is_zero());
    assert_eq!(
        waiting.exceptions[0].code,
        "reverse_charge_credit_not_claimed"
    );
    decisions
        .reverse_charge_credit
        .insert(found.documents[0].header_id, true);
    let claimed = compare(&found.documents, &[], &decisions);
    assert_eq!(claimed.credit.reverse_charge.total(), Decimal::from(18));
    assert!(claimed.exceptions.is_empty() && claimed.rows.is_empty());
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    /// Property 6: Reconciliation is one-to-one on supplier references. A
    /// document meets a row exactly when they share the supplier's GSTIN,
    /// number and date and nothing else does; it matches when their tax also
    /// agrees to the paisa and both are ordinary charges; no row and no
    /// document is used twice; and a bill without the supplier's number never
    /// matches, whatever our own number for it is.
    /// Validates: Requirements 3.4, 3.4a.
    #[test]
    fn p6_reconciliation_is_one_to_one(list in prop::collection::vec(purchase(), 0..10)) {
        let (documents, rows, decisions) = sides(&list);
        let found = compare(&documents, &rows, &decisions);
        prop_assert_eq!(&found, &compare(&documents, &rows, &decisions));
        let mut met = 0;
        for (i, d) in documents.iter().enumerate() {
            let line = found
                .rows
                .iter()
                .filter(|r| r.header_id == Some(d.header_id))
                .collect::<Vec<_>>();
            if d.tax().is_zero() {
                prop_assert!(line.is_empty());
                continue;
            }
            prop_assert_eq!(line.len(), 1);
            let want = match partner(i, &list, &rows) {
                None => Outcome::InBooksNotIn2b,
                Some(row) => {
                    met += 1;
                    if row.reverse_charge || d.tax().map(paise) != row.tax {
                        Outcome::AmountMismatch
                    } else if row.available {
                        Outcome::Matched
                    } else {
                        Outcome::ItcNotAvailable
                    }
                }
            };
            prop_assert_eq!(line[0].outcome, want, "{:?}", line[0]);
            prop_assert_eq!(line[0].reference.is_some(), list[i].referenced);
        }
        let alone = found
            .rows
            .iter()
            .filter(|r| r.outcome == Outcome::In2bNotInBooks)
            .count();
        prop_assert_eq!(alone + met, rows.len());
    }

    /// Property 7: Input credit is never over-claimed. What is claimed is the
    /// smaller of the two sides over matched, available, attested bills that
    /// were not left out, less what is unreviewed, and blocked credit comes
    /// back out; one more bill that fails any of these, one more unlinked note
    /// of either side, or no attestation at all never raises it; without a
    /// statement it is nothing.
    /// Validates: Requirements 3.4b, 3.5, 3.6.
    #[test]
    fn p7_input_credit_is_never_over_claimed(
        list in prop::collection::vec(purchase(), 0..8),
        extra in purchase(),
        spoiled in 0usize..5,
        note in 1i64..1_000_000,
        ours in any::<bool>(),
    ) {
        let (documents, rows, decisions) = sides(&list);
        let found = compare(&documents, &rows, &decisions);
        let mut want = Heads::default();
        for line in found.rows.iter().filter(|r| r.outcome == Outcome::Matched) {
            let id = line.header_id.unwrap();
            if decisions.is_excluded(&id) {
                prop_assert!(line.claimed.is_zero());
                continue;
            }
            let d = documents.iter().find(|d| d.header_id == id).unwrap();
            let r = &d.records[0].record;
            if r.unreviewed.is_zero() && r.blocked.is_zero() {
                want += r.tax.smaller(&line.statement.unwrap());
            }
        }
        prop_assert_eq!(found.credit.net(), want);
        prop_assert!(!found.credit.net().has_negative());

        // A purchase that fails one condition. Its number is its own, so it
        // changes nothing about the others.
        let mut bad = extra;
        bad.number = 200;
        bad.referenced = true;
        bad.reported = true;
        bad.available = true;
        bad.reverse_charge = false;
        bad.off_by = 0;
        bad.credit = Some("ELIGIBLE");
        match spoiled {
            0 => bad.reported = false,
            1 => bad.available = false,
            2 => bad.referenced = false,
            3 => bad.excluded = true,
            _ => bad.credit = Some("UNREVIEWED"),
        }
        let mut longer = list.clone();
        longer.push(bad);
        let (d2, r2, k2) = sides(&longer);
        prop_assert_eq!(compare(&d2, &r2, &k2).credit.net(), found.credit.net());

        // An unlinked note, theirs or ours, only takes away.
        let tax = Heads { igst: Decimal::new(note, 2), ..Heads::default() };
        let after = if ours {
            let mut g = sale(vec![line(note, 3)]);
            g.kind = 3;
            g.interstate = true;
            let more = classify(
                ReturnForm::Gstr3b,
                &registration(),
                &[doc(500, &g)],
                &BTreeMap::new(),
            );
            let mut documents = documents.clone();
            documents.extend(more.documents);
            compare(&documents, &rows, &decisions)
        } else {
            let mut rows = rows.clone();
            rows.push(Row {
                ctin: OTHER_GSTIN.into(),
                supplier: None,
                number: "CN-9".into(),
                date: day("2026-10-09"),
                kind: RowKind::CreditNote,
                taxable: Decimal::ZERO,
                tax,
                cess: Decimal::ZERO,
                available: true,
                reverse_charge: false,
                reason: None,
            });
            compare(&documents, &rows, &decisions)
        };
        let fewer = found.credit.net() - after.credit.net();
        prop_assert!(!fewer.has_negative());

        let unattested = compare(&documents, &rows, &Decisions::default());
        prop_assert!(unattested.credit.net().is_zero());
        let without = reconcile(OWN_GSTIN, &documents, &[], &decisions);
        prop_assert!(without.credit.net().is_zero());
    }
}
