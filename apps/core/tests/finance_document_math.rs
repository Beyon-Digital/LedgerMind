//! C02 shared document calculator — deadline-free property suite
//! (handoff §10.3, §25 acceptance): ONE deterministic calculator for
//! invoices, bills, quotes, credits, previews and posting. Proven here:
//! per-line `net + tax == gross`, document totals equal the Σ of line
//! values, document-discount distribution is exact and deterministic
//! (largest-remainder, minor-unit precision), extension/discount
//! residuals are bounded and attributable, exclusive vs inclusive tax
//! modes both go through the single tax engine, and input permutation
//! preserves per-key results.
//!
//! `#[path]`-include keeps the tested bytes identical to the wired
//! build; `crate::` paths inside the module resolve through the shims
//! below (`crate::tax` → `core_lib::tax`, the real engine — arithmetic
//! is never duplicated).

mod db {}
mod errors {
    pub use core_lib::errors::*;
}
mod render {}
mod tax {
    pub use core_lib::tax::*;
}
mod finance {
    pub mod context {
        pub use core_lib::finance::context::*;
    }
    pub mod authorization {
        pub use core_lib::finance::authorization::*;
    }
    pub mod commands {
        pub use core_lib::finance::commands::*;
    }
    pub mod posting {
        pub use core_lib::finance::posting::*;
    }
    pub mod receivables {
        pub use core_lib::finance::receivables::*;
    }
    pub mod jobs {}
    pub mod evidence {
        pub use core_lib::finance::evidence::*;
    }
    pub mod workflow {
        pub use core_lib::finance::workflow::*;
    }
    pub mod fx {
        pub use core_lib::finance::fx::*;
    }
    pub mod identity {}
    pub mod commercial {
        pub mod master_data {
            pub use core_lib::finance::commercial::master_data::*;
        }
    }
}

#[allow(dead_code)]
#[path = "../src/finance/commercial/documents/calc.rs"]
mod calc;
#[allow(dead_code)]
#[path = "../src/finance/commercial/documents/error.rs"]
mod error;

use calc::{calculate, CalcInput, CalcLineInput, CalculatedDocument, DocDiscount, ResidualKind};
use core_lib::tax::types::{TaxCode, TaxComponentSpec, TaxMode};
use proptest::prelude::*;
use rust_decimal::Decimal;

fn config() -> ProptestConfig {
    ProptestConfig::with_cases(256)
}

fn d(mantissa: i64, scale: u32) -> Decimal {
    Decimal::new(mantissa, scale)
}

fn component(name: &str, rate: &str, account: &str, compound: bool) -> TaxComponentSpec {
    TaxComponentSpec {
        name: name.to_string(),
        rate: rate.to_string(),
        account_number: account.to_string(),
        input_account_number: None,
        offset_account_number: None,
        compound,
    }
}

fn tax_code(code: &str, rate: &str, inclusive: bool) -> TaxCode {
    TaxCode {
        id: None,
        code: code.to_string(),
        name: code.to_string(),
        jurisdiction: "XX".to_string(),
        inclusive,
        components: vec![component(&format!("{code}-c"), rate, "TAX-1", false)],
        is_active: true,
        pack_id: None,
        pack_version: None,
        registration_id: None,
        effective_from: None,
        effective_to: None,
    }
}

fn two_component_code(code: &str, r1: &str, r2: &str, compound: bool) -> TaxCode {
    let mut c = tax_code(code, r1, false);
    c.components = vec![
        component(&format!("{code}-a"), r1, "TAX-A", false),
        component(&format!("{code}-b"), r2, "TAX-B", compound),
    ];
    c
}

fn arb_qty() -> impl Strategy<Value = Decimal> {
    (1i64..1_000_000_000i64).prop_map(|m| d(m, 8))
}
fn arb_price() -> impl Strategy<Value = Decimal> {
    (0i64..10_000_000_000i64).prop_map(|m| d(m, 8))
}
fn arb_pct() -> impl Strategy<Value = Decimal> {
    (0i64..=100_000_000i64).prop_map(|m| d(m, 6))
}

fn arb_tax() -> impl Strategy<Value = Option<(TaxCode, Option<TaxMode>)>> {
    prop_oneof![
        2 => Just(None),
        6 => (prop_oneof!["0","5","9","18","20","28"], any::<bool>(), any::<bool>())
            .prop_map(|(rate, inclusive, over)| {
                let c = tax_code(&format!("T{rate}"), &rate, inclusive);
                let m = match over {
                    true => Some(if inclusive { TaxMode::Exclusive } else { TaxMode::Inclusive }),
                    false => None,
                };
                Some((c, m))
            }),
        2 => prop_oneof![(Just("9"), Just("5"), Just(false)), (Just("18"), Just("12"), Just(true))]
            .prop_map(|(a, b, comp)| Some((two_component_code("TC", a, b, comp), None))),
    ]
}

fn arb_line(idx: usize) -> impl Strategy<Value = CalcLineInput> {
    (arb_qty(), arb_price(), arb_pct(), arb_tax()).prop_map(move |(q, p, disc, t)| {
        let (tax_code, tax_mode) = match t {
            Some((c, m)) => (Some(c), m),
            None => (None, None),
        };
        CalcLineInput {
            line_key: format!("L{idx}"),
            quantity: q,
            unit_price: p,
            discount_percent: disc,
            tax_code,
            tax_mode,
        }
    })
}

fn arb_lines() -> impl Strategy<Value = Vec<CalcLineInput>> {
    (1usize..=8usize).prop_flat_map(|n| (0..n).map(arb_line).collect::<Vec<_>>())
}

/// (lines, doc_discount) — the discount strategy sees the lines.
fn arb_input() -> impl Strategy<Value = (Vec<CalcLineInput>, Option<DocDiscount>)> {
    arb_lines().prop_flat_map(|ls| {
        let dd = prop_oneof![
            4 => Just(None),
            3 => (0i64..=50_000_000i64).prop_map(|m| Some(DocDiscount::Percent(d(m, 6)))),
            2 => (0i64..=100_000i64).prop_map(|m| Some(DocDiscount::Amount(d(m, 4)))),
        ];
        (Just(ls), dd)
    })
}

fn round4(v: Decimal) -> Decimal {
    v.round_dp_with_strategy(4, rust_decimal::RoundingStrategy::MidpointNearestEven)
}

fn assert_line_conservation(doc: &CalculatedDocument) -> Result<(), TestCaseError> {
    for l in &doc.lines {
        prop_assert_eq!(l.net + l.tax, l.gross, "line {} net+tax!=gross", l.line_key);
        prop_assert_eq!(
            l.extended - l.line_discount - l.doc_discount_share,
            l.tax_base,
            "line {} base identity",
            l.line_key
        );
        prop_assert!(l.tax_base >= Decimal::ZERO);
        prop_assert!(l.extended.scale() <= 4 && l.net.scale() <= 4 && l.tax.scale() <= 4);
        prop_assert_eq!(l.extended, round4(l.extended));
        match l.tax_mode_applied {
            Some(TaxMode::Exclusive) => prop_assert_eq!(l.net, l.tax_base),
            Some(TaxMode::Inclusive) => prop_assert_eq!(l.gross, l.tax_base),
            None => {
                prop_assert_eq!(l.tax, Decimal::ZERO);
                prop_assert_eq!(l.net, l.tax_base);
                prop_assert!(l.components.is_empty());
            }
        }
        let comp_sum: Decimal = l.components.iter().map(|c| c.tax_amount).sum();
        prop_assert_eq!(comp_sum, l.tax, "line {} component sum", l.line_key);
    }
    prop_assert_eq!(
        doc.lines.iter().map(|l| l.extended).sum::<Decimal>(),
        doc.extended_total
    );
    prop_assert_eq!(
        doc.lines
            .iter()
            .map(|l| l.line_discount + l.doc_discount_share)
            .sum::<Decimal>(),
        doc.discount_total
    );
    prop_assert_eq!(
        doc.lines.iter().map(|l| l.net).sum::<Decimal>(),
        doc.net_total
    );
    prop_assert_eq!(
        doc.lines.iter().map(|l| l.tax).sum::<Decimal>(),
        doc.tax_total
    );
    prop_assert_eq!(
        doc.lines.iter().map(|l| l.gross).sum::<Decimal>(),
        doc.gross_total
    );
    prop_assert_eq!(doc.net_total + doc.tax_total, doc.gross_total);
    prop_assert_eq!(
        doc.residuals.iter().map(|r| r.amount).sum::<Decimal>(),
        doc.residual_net
    );
    Ok(())
}

proptest! {
    #![proptest_config(config())]

    #[test]
    fn conservation_and_determinism((lines, doc_discount) in arb_input()) {
        let res = calculate(&CalcInput { lines: lines.clone(), doc_discount: doc_discount.clone() });
        if matches!(doc_discount, Some(DocDiscount::Amount(_))) {
            prop_assume!(res.is_ok());
        }
        let doc = res.unwrap();
        assert_line_conservation(&doc)?;
        // Determinism: same input → byte-identical output.
        let doc2 = calculate(&CalcInput { lines, doc_discount }).unwrap();
        prop_assert_eq!(&doc, &doc2);
    }

    #[test]
    fn doc_discount_allocates_exactly(
        (lines, amount_milli) in arb_lines()
            .prop_flat_map(|ls| (Just(ls), 0i64..=5_000i64))
    ) {
        let amount = d(amount_milli, 4);
        let res = calculate(&CalcInput {
            lines: lines.clone(),
            doc_discount: Some(DocDiscount::Amount(amount)),
        });
        prop_assume!(res.is_ok());
        let doc = res.unwrap();
        let share_sum: Decimal = doc.lines.iter().map(|l| l.doc_discount_share).sum();
        prop_assert_eq!(share_sum, amount, "shares must land on the declared amount");
        for r in doc.residuals.iter().filter(|r| r.kind == ResidualKind::DocDiscountAllocation) {
            prop_assert_eq!(r.amount, d(1, 4));
            prop_assert!(r.line_key.is_some());
        }
        // Contractual determinism — identical input, identical split.
        let doc2 = calculate(&CalcInput {
            lines,
            doc_discount: Some(DocDiscount::Amount(amount)),
        })
        .unwrap();
        prop_assert_eq!(
            doc.lines.iter().map(|l| l.doc_discount_share).collect::<Vec<_>>(),
            doc2.lines.iter().map(|l| l.doc_discount_share).collect::<Vec<_>>()
        );
        assert_line_conservation(&doc)?;
    }

    #[test]
    fn doc_discount_percent_allocates_exactly(
        (lines, pct_milli) in arb_lines()
            .prop_flat_map(|ls| (Just(ls), 0i64..=100_000_000i64))
    ) {
        let pct = d(pct_milli, 6);
        let doc = calculate(&CalcInput {
            lines,
            doc_discount: Some(DocDiscount::Percent(pct)),
        })
        .unwrap();
        // The declared discount total (Σ shares) equals the rounded
        // percent of the post-line-discount base.
        let base_total: Decimal = doc.lines.iter().map(|l| l.extended - l.line_discount).sum();
        let expected = round4(base_total * pct / Decimal::from(100u32));
        let share_sum: Decimal = doc.lines.iter().map(|l| l.doc_discount_share).sum();
        prop_assert_eq!(share_sum, expected);
        assert_line_conservation(&doc)?;
    }

    #[test]
    fn line_permutation_preserves_per_key_results((lines, doc_discount) in arb_input()) {
        // Reverse is a data-independent permutation; allocation keys by
        // line_key so per-key outcomes must be invariant.
        let a = calculate(&CalcInput { lines: lines.clone(), doc_discount: doc_discount.clone() });
        let reversed: Vec<CalcLineInput> = lines.into_iter().rev().collect();
        let b = calculate(&CalcInput { lines: reversed, doc_discount });
        match (a, b) {
            (Ok(da), Ok(db)) => {
                prop_assert_eq!(da.net_total, db.net_total);
                prop_assert_eq!(da.tax_total, db.tax_total);
                prop_assert_eq!(da.gross_total, db.gross_total);
                for (la, lb) in da.lines.iter().zip(db.lines.iter().rev()) {
                    prop_assert_eq!(la, lb);
                }
            }
            (Err(ea), Err(eb)) => prop_assert_eq!(ea, eb),
            _ => prop_assert!(false, "permutation changed error-ness"),
        }
    }

    #[test]
    fn residuals_are_bounded_rounding_artifacts(lines in arb_lines()) {
        let doc = calculate(&CalcInput { lines, doc_discount: None }).unwrap();
        for r in &doc.residuals {
            match r.kind {
                ResidualKind::Extension | ResidualKind::LineDiscount => {
                    prop_assert!(r.amount.abs() <= d(5000, 8), "rounding residual > half-minor");
                    prop_assert!(r.line_key.is_some());
                }
                ResidualKind::DocDiscountAllocation => {
                    prop_assert_eq!(r.amount, d(1, 4));
                }
            }
        }
    }

    #[test]
    fn exclusive_and_inclusive_share_engine_semantics(lines in arb_lines()) {
        for l in &lines {
            prop_assume!(l.tax_code.is_some());
        }
        let ex: Vec<CalcLineInput> = lines
            .iter()
            .map(|l| CalcLineInput {
                tax_mode: Some(TaxMode::Exclusive),
                ..l.clone()
            })
            .collect();
        let incl: Vec<CalcLineInput> = lines
            .iter()
            .map(|l| CalcLineInput {
                tax_mode: Some(TaxMode::Inclusive),
                ..l.clone()
            })
            .collect();
        let d_ex = calculate(&CalcInput { lines: ex, doc_discount: None }).unwrap();
        let d_in = calculate(&CalcInput { lines: incl, doc_discount: None }).unwrap();
        for (a, b) in d_ex.lines.iter().zip(d_in.lines.iter()) {
            prop_assert_eq!(a.tax_base, b.tax_base, "same engine input base");
            // Exclusive: given = net base, tax on top.
            prop_assert_eq!(a.net, a.tax_base);
            prop_assert_eq!(a.gross, a.tax_base + a.tax);
            // Inclusive: given = gross, tax extracted — gross stays fixed.
            prop_assert_eq!(b.gross, b.tax_base);
            prop_assert_eq!(b.net + b.tax, b.tax_base);
        }
        assert_line_conservation(&d_ex)?;
        assert_line_conservation(&d_in)?;
    }

    #[test]
    fn validation_rejects_bad_inputs(
        bad_kind in prop_oneof![Just(0u8), Just(1), Just(2), Just(3), Just(4)],
        idx in 0usize..8usize,
        lines in arb_lines(),
    ) {
        let mut v = lines;
        let i = idx % v.len();
        match bad_kind {
            0 => v[i].quantity = Decimal::ZERO,
            1 => v[i].unit_price = Decimal::new(-1, 2),
            2 => v[i].discount_percent = Decimal::new(100_000_001, 6),
            3 => v[i].quantity = Decimal::new(1, 9),
            _ => {
                v[i].tax_mode = Some(TaxMode::Exclusive);
                v[i].tax_code = None;
            }
        }
        let r = calculate(&CalcInput { lines: v, doc_discount: None });
        prop_assert!(r.is_err());
    }
}
