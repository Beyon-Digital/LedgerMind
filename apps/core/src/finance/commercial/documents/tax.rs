//! The typed adapter into the EXISTING tax engine (§10.3): the calculator
//! loads `TaxCode` rows in-transaction and hands them to
//! [`crate::tax::compute::compute_tax`] — arithmetic is never duplicated
//! here. `get_tax_code` in `tax::service` is registry-scoped, so this
//! module provides the in-tx loader the issue path needs.

use sea_orm::{ConnectionTrait, DatabaseTransaction};
use serde_json::Value;

use crate::tax::types::{TaxCode, TaxComponentSpec, TaxDirection};

use super::error::DocumentError;
use super::rowutil;
use super::types::{DocumentKind, DocumentSide, TaxSource};

/// The tax direction a document of `kind` applies its codes in: receivable
/// side documents collect `OUTPUT` tax, payable side documents pay `INPUT`.
pub fn direction_of(kind: DocumentKind) -> TaxDirection {
    match kind.side() {
        DocumentSide::Receivable => TaxDirection::Output,
        DocumentSide::Payable => TaxDirection::Input,
    }
}

/// Whether a line's tax posts to a component's input account. Only a line
/// that was settled by this phase's determination (it has a source) and is
/// not a mirror of an issued line qualifies: a legacy line (no source) keeps
/// the account its code had, and an `ORIGINAL` line posts to the account its
/// original posted to (requirements 2.10, 6.3, 6.7).
pub fn uses_input_accounts(source: Option<TaxSource>, direction: TaxDirection) -> bool {
    direction == TaxDirection::Input && !matches!(source, None | Some(TaxSource::Original))
}

/// Load a line's tax code the way its tax source and the document's
/// direction say it posts: [`load_tax_code`] for a legacy or `ORIGINAL`
/// line or any `OUTPUT` line, and the same code with each component moved to
/// its input account (when it has one) for every other `INPUT` line.
pub async fn load_tax_code_settled(
    tx: &DatabaseTransaction,
    code: &str,
    source: Option<TaxSource>,
    direction: TaxDirection,
) -> Result<Option<TaxCode>, DocumentError> {
    let loaded = load_tax_code(tx, code).await?;
    Ok(loaded.map(|c| {
        if uses_input_accounts(source, direction) {
            c.with_input_accounts()
        } else {
            c
        }
    }))
}

/// Load a tax code by `code` inside the transaction — decoded into the
/// engine's typed `TaxCode` (the registry-scoped loader cannot run inside
/// a tenant tx).
pub async fn load_tax_code(
    tx: &DatabaseTransaction,
    code: &str,
) -> Result<Option<TaxCode>, DocumentError> {
    // Same column set as `tax::service`'s TAX_CODE_SELECT — in-tx variant.
    let row = tx
        .query_one(rowutil::stmt(
            "SELECT id::text AS id, code, name, jurisdiction, \
                    inclusive, components::text AS components, is_active, \
                    pack_id, pack_version, registration_id::text AS registration_id, \
                    effective_from, effective_to \
             FROM tax_codes WHERE code = $1::varchar",
            vec![code.into()],
        ))
        .await
        .map_err(DocumentError::storage)?;
    let row = match row {
        Some(r) => r,
        None => return Ok(None),
    };
    let components_raw: Option<String> = rowutil::opt_str(&row, "components")?;
    let components: Vec<TaxComponentSpec> = match components_raw {
        Some(raw) => serde_json::from_str(&raw)
            .map_err(|_| DocumentError::dependency("tax_components_decode"))?,
        None => Vec::new(),
    };
    Ok(Some(TaxCode {
        id: rowutil::opt_str(&row, "id")?,
        code: rowutil::req_str(&row, "code")?,
        name: rowutil::req_str(&row, "name")?,
        jurisdiction: rowutil::req_str(&row, "jurisdiction")?,
        inclusive: row
            .try_get::<bool>("", "inclusive")
            .map_err(DocumentError::storage)?,
        components,
        is_active: row
            .try_get::<bool>("", "is_active")
            .map_err(DocumentError::storage)?,
        pack_id: rowutil::opt_str(&row, "pack_id")?,
        pack_version: rowutil::opt_str(&row, "pack_version")?,
        registration_id: rowutil::opt_str(&row, "registration_id")?,
        effective_from: rowutil::opt_str(&row, "effective_from")?,
        effective_to: rowutil::opt_str(&row, "effective_to")?,
    }))
}

/// The components JSONB decoded for the in-tx path — the tax row stores
/// component specs as JSON; `serde_json` keeps this module serde-free on
/// the projection side.
pub fn components_from_value(v: &Value) -> Result<Vec<TaxComponentSpec>, DocumentError> {
    serde_json::from_value(v.clone())
        .map_err(|_| DocumentError::dependency("tax_components_decode"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tax::compute::compute_tax_str;
    use crate::tax::{TaxMode, TaxedEntrySpec, TaxedLineSpec};
    use proptest::prelude::*;
    use rust_decimal::Decimal;

    fn arb_component() -> impl Strategy<Value = TaxComponentSpec> {
        (
            0u32..5,
            (0i64..4000, 0u32..3),
            any::<bool>(),
            prop::option::of(1u32..4),
        )
            .prop_map(|(n, (rate, scale), compound, input)| TaxComponentSpec {
                name: format!("C{n}"),
                rate: Decimal::new(rate, scale).to_string(),
                account_number: format!("21{n:02}"),
                input_account_number: input.map(|i| format!("14{i:02}")),
                compound,
            })
    }

    fn arb_source() -> impl Strategy<Value = Option<TaxSource>> {
        prop::sample::select(vec![
            None,
            Some(TaxSource::Determined),
            Some(TaxSource::Override),
            Some(TaxSource::Manual),
            Some(TaxSource::Original),
            Some(TaxSource::NotDetermined),
        ])
    }

    fn code_with(components: Vec<TaxComponentSpec>, inclusive: bool) -> TaxCode {
        TaxCode {
            id: None,
            code: "P5".into(),
            name: "Property 5".into(),
            jurisdiction: "IN".into(),
            inclusive,
            components,
            is_active: true,
            pack_id: None,
            pack_version: None,
            registration_id: None,
            effective_from: None,
            effective_to: None,
        }
    }

    proptest! {
        #![proptest_config(ProptestConfig { cases: 256, ..ProptestConfig::default() })]

        /// Property 5: Input account selection. Validates: Requirements 6.3, 2.10.
        ///
        /// Applying a code in the `INPUT` direction posts each component to its
        /// input account when one is declared and the line's source is neither
        /// legacy nor `ORIGINAL`, and to its own account otherwise; `OUTPUT`
        /// never uses the input account; the amounts equal the `OUTPUT` amounts
        /// exactly. A taxed journal line (always non-legacy) follows the same
        /// rule through `expand_taxed_entry`.
        #[test]
        fn p5_input_account_selection(
            components in prop::collection::vec(arb_component(), 1..4),
            inclusive in any::<bool>(),
            cents in 0i64..100_000_000,
            source in arb_source(),
            input in any::<bool>(),
        ) {
            let direction = if input { TaxDirection::Input } else { TaxDirection::Output };
            let code = code_with(components.clone(), inclusive);
            let amount = Decimal::new(cents, 2).to_string();
            let mode = if inclusive { TaxMode::Inclusive } else { TaxMode::Exclusive };

            let applied = if uses_input_accounts(source, direction) {
                code.clone().with_input_accounts()
            } else {
                code.clone()
            };
            let got = compute_tax_str(&amount, &applied, Some(mode)).unwrap();
            let own = compute_tax_str(&amount, &code, Some(mode)).unwrap();
            prop_assert_eq!(got.components.len(), own.components.len());
            let input_applies = direction == TaxDirection::Input
                && source.is_some()
                && source != Some(TaxSource::Original);
            for ((g, o), spec) in got.components.iter().zip(&own.components).zip(&components) {
                let expected = match (&spec.input_account_number, input_applies) {
                    (Some(acc), true) => acc.clone(),
                    _ => spec.account_number.clone(),
                };
                prop_assert_eq!(&g.account_number, &expected);
                prop_assert_eq!(&g.tax_amount, &o.tax_amount);
                prop_assert_eq!(&g.name, &o.name);
                prop_assert_eq!(&g.rate, &o.rate);
            }
            prop_assert_eq!(&got.base_amount, &own.base_amount);
            prop_assert_eq!(&got.tax_amount, &own.tax_amount);
            prop_assert_eq!(&got.gross_amount, &own.gross_amount);

            let entry = TaxedEntrySpec {
                description: "p5".into(),
                value_date: Some("2026-05-01".into()),
                lines: vec![TaxedLineSpec {
                    account_number: "5000".into(),
                    amount: amount.clone(),
                    side: "debit".into(),
                    tax_code: Some("P5".into()),
                    tax_direction: Some(direction.as_str().into()),
                    account_name: None,
                    account_type: None,
                }],
            };
            let journal = crate::tax::expand_taxed_entry(&entry, &|_: &str| Ok(code.clone())).unwrap();
            let tax_lines: Vec<_> = journal.lines.iter().filter(|l| l.tax.is_some()).collect();
            prop_assert_eq!(tax_lines.len(), components.len());
            for ((line, o), spec) in tax_lines.iter().zip(&own.components).zip(&components) {
                let expected = match (&spec.input_account_number, direction) {
                    (Some(acc), TaxDirection::Input) => acc.clone(),
                    _ => spec.account_number.clone(),
                };
                prop_assert_eq!(&line.account_number, &expected);
                prop_assert_eq!(&line.debit_amount, &o.tax_amount);
                prop_assert_eq!(line.tax.as_ref().unwrap()["reverses"].as_bool(), Some(false));
            }
        }
    }
}
