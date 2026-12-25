//! The provenance stamped, at issue, on every `commercial_line_taxes` row
//! and every journal tax line a document posts: which tax code (and the pack
//! and registration it came from) produced the tax, what the line's item
//! said about it, and how the line's tax was settled. It is built from the
//! frozen draft line, the code loaded for it and the line's item, so a row
//! and its journal line always carry the same facts.

use std::collections::HashMap;

use sea_orm::{ConnectionTrait, DatabaseTransaction};
use uuid::Uuid;

use crate::tax::types::{TaxCode, TaxDirection};

use super::determine::OUTSIDE_INDIA;
use super::error::DocumentError;
use super::input_credit::LineCredit;
use super::rowutil as ru;
use super::types::{DocumentLine, TaxSource};

/// What a catalog item says about tax, as stored when the document issues.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemTaxFacts {
    pub hsn_sac: Option<String>,
    pub tax_category: Option<String>,
}

/// The provenance of one line's tax. Fields stay `None` when the fact does
/// not exist: a hand-authored code has no pack or registration, a line with
/// no item has no HSN/SAC or category, and `supply` and `place_of_supply`
/// are only known once determination recorded them on the line.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LineTaxStamp {
    pub jurisdiction: Option<String>,
    pub registration_id: Option<String>,
    pub tax_code_id: Option<String>,
    pub pack_id: Option<String>,
    pub pack_version: Option<String>,
    pub supply: Option<String>,
    pub place_of_supply: Option<String>,
    pub hsn_sac: Option<String>,
    pub tax_category: Option<String>,
    pub tax_source: Option<TaxSource>,
    /// Whether a purchase line's tax is a credit, decided once for the document
    /// (`input_credit::for_document`); [`LineTaxStamp::for_line`] leaves it out.
    pub credit: Option<LineCredit>,
}

/// The supply classification a determination record states: the determined
/// code's, else the one every candidate of an unresolved line agrees on
/// (requirement 5.1). Disagreeing or absent candidates state none.
fn supply_of(record: &serde_json::Value) -> Option<String> {
    if let Some(supply) = record.get("supply").and_then(|v| v.as_str()) {
        return Some(supply.to_string());
    }
    let mut supplies = record
        .get("candidates")?
        .as_array()?
        .iter()
        .map(|c| c.get("supply").and_then(|v| v.as_str()));
    let first = supplies.next()??;
    supplies
        .all(|s| s == Some(first))
        .then(|| first.to_string())
}

/// The place of supply a determination record states, as stored on tax rows.
///
/// A sale is taxed where the counterparty is, so the record's counterparty
/// side is stamped: its state or region, else its country when no region is
/// known. A purchase is taxed at the home state (an override of a purchase
/// replaces the home state), so the record's home side is stamped; the
/// supplier's location is only what it is compared with. An export override
/// is `ZZ`, "unknown or unspecified", outside India, in either direction.
fn place_of_supply_of(record: &serde_json::Value) -> Option<String> {
    let place = record.get("place_of_supply")?;
    let country = place.get("country").and_then(|v| v.as_str());
    let purchase = record
        .get("direction")
        .and_then(|v| v.as_str())
        .and_then(TaxDirection::parse)
        == Some(TaxDirection::Input);
    if purchase && country != Some(OUTSIDE_INDIA) {
        return record
            .get("home_region")
            .and_then(|v| v.as_str())
            .map(str::to_string);
    }
    ["region", "country"]
        .iter()
        .find_map(|key| place.get(*key).and_then(|v| v.as_str()))
        .map(str::to_string)
}

impl LineTaxStamp {
    /// The stamp for one line. `code` is the tax code loaded for the line
    /// (`None` for an untaxed line, which writes no tax rows and posts no
    /// tax lines); `item` is the line's catalog item, when it names one.
    /// Supply and place of supply are read from the line's determination
    /// record: `supply`, and `place_of_supply` (an object of `country`,
    /// `region` and `source`) which is stamped as its region, else country.
    pub fn for_line(
        line: &DocumentLine,
        code: Option<&TaxCode>,
        item: Option<&ItemTaxFacts>,
    ) -> Self {
        let record = line.tax_determination.as_ref();
        LineTaxStamp {
            jurisdiction: code.map(|c| c.jurisdiction.clone()),
            registration_id: code.and_then(|c| c.registration_id.clone()),
            tax_code_id: code.and_then(|c| c.id.clone()),
            pack_id: code.and_then(|c| c.pack_id.clone()),
            pack_version: code.and_then(|c| c.pack_version.clone()),
            supply: record.and_then(supply_of),
            place_of_supply: record.and_then(place_of_supply_of),
            // A line without an item may state its code itself.
            hsn_sac: match item {
                Some(item) => item.hsn_sac.clone(),
                None => super::input_credit::stored_code(line),
            },
            tax_category: item.and_then(|i| i.tax_category.clone()),
            tax_source: line.tax_source,
            credit: None,
        }
    }
}

/// The tax facts of every distinct item the lines name, read inside the
/// issuing transaction and scoped to the entity.
pub async fn load_item_tax_facts(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    lines: &[DocumentLine],
) -> Result<HashMap<Uuid, ItemTaxFacts>, DocumentError> {
    let mut facts = HashMap::new();
    for item_id in lines.iter().filter_map(|l| l.catalog_item_id) {
        if facts.contains_key(&item_id) {
            continue;
        }
        let row = tx
            .query_one(ru::stmt(
                "SELECT hsn_sac, tax_category FROM catalog_items \
                 WHERE entity_id = $1::uuid AND catalog_item_id = $2::uuid",
                vec![entity_id.to_string().into(), item_id.to_string().into()],
            ))
            .await
            .map_err(DocumentError::storage)?;
        if let Some(row) = row {
            facts.insert(
                item_id,
                ItemTaxFacts {
                    hsn_sac: ru::opt_str(&row, "hsn_sac")?,
                    tax_category: ru::opt_str(&row, "tax_category")?,
                },
            );
        }
    }
    Ok(facts)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::finance::commercial::documents::types::TaxSource;
    use rust_decimal::Decimal;

    fn line(source: Option<TaxSource>, record: Option<serde_json::Value>) -> DocumentLine {
        DocumentLine {
            line_id: Uuid::nil(),
            header_id: Uuid::nil(),
            entity_id: Uuid::nil(),
            ordinal: 1,
            description: String::new(),
            catalog_item_id: None,
            account_id: None,
            quantity: Decimal::ONE,
            unit_price: Decimal::ONE,
            discount_percent: Decimal::ZERO,
            extended: Decimal::ZERO,
            line_discount: Decimal::ZERO,
            doc_discount_share: Decimal::ZERO,
            tax_base: Decimal::ZERO,
            net_amount: Decimal::ZERO,
            tax_amount: Decimal::ZERO,
            gross_amount: Decimal::ZERO,
            tax_code: Some("GST18".into()),
            tax_mode: None,
            uom_code: None,
            source_line_ref: None,
            dimension_set_id: None,
            detail: serde_json::Value::Null,
            tax_source: source,
            determined_tax_code: None,
            tax_reason: None,
            tax_determination: record,
            row_version: 1,
        }
    }

    fn code(pack: bool) -> TaxCode {
        TaxCode {
            id: Some("11111111-1111-1111-1111-111111111111".into()),
            code: "GST18".into(),
            name: "GST 18".into(),
            jurisdiction: "IN".into(),
            inclusive: false,
            components: Vec::new(),
            is_active: true,
            pack_id: pack.then(|| "in-gst".to_string()),
            pack_version: pack.then(|| "2026.1.0".to_string()),
            registration_id: pack.then(|| "22222222-2222-2222-2222-222222222222".to_string()),
            effective_from: None,
            effective_to: None,
        }
    }

    #[test]
    fn a_pack_code_stamps_its_pack_and_registration() {
        let item = ItemTaxFacts {
            hsn_sac: Some("998314".into()),
            tax_category: Some("gst-18".into()),
        };
        let stamp = LineTaxStamp::for_line(
            &line(Some(TaxSource::NotDetermined), None),
            Some(&code(true)),
            Some(&item),
        );
        assert_eq!(stamp.jurisdiction.as_deref(), Some("IN"));
        assert_eq!(stamp.pack_id.as_deref(), Some("in-gst"));
        assert_eq!(stamp.pack_version.as_deref(), Some("2026.1.0"));
        assert_eq!(
            stamp.registration_id.as_deref(),
            Some("22222222-2222-2222-2222-222222222222")
        );
        assert_eq!(stamp.hsn_sac.as_deref(), Some("998314"));
        assert_eq!(stamp.tax_category.as_deref(), Some("gst-18"));
        assert_eq!(stamp.tax_source, Some(TaxSource::NotDetermined));
        assert_eq!(stamp.supply, None);
    }

    #[test]
    fn a_hand_authored_code_leaves_pack_and_registration_empty() {
        let stamp = LineTaxStamp::for_line(&line(None, None), Some(&code(false)), None);
        assert_eq!(stamp.jurisdiction.as_deref(), Some("IN"));
        assert_eq!(stamp.pack_id, None);
        assert_eq!(stamp.pack_version, None);
        assert_eq!(stamp.registration_id, None);
        assert_eq!(stamp.tax_source, None, "a legacy line has no source");
    }

    #[test]
    fn an_unresolved_line_stamps_the_supply_its_candidates_agree_on() {
        let stamp = |record: serde_json::Value| {
            LineTaxStamp::for_line(
                &line(Some(TaxSource::Manual), Some(record)),
                Some(&code(true)),
                None,
            )
            .supply
        };
        let agree = serde_json::json!({"outcome": "unresolved", "candidates": [
            {"code": "GST5", "supply": "intra_state"},
            {"code": "GST18", "supply": "intra_state"}]});
        assert_eq!(stamp(agree).as_deref(), Some("intra_state"));
        let differ = serde_json::json!({"outcome": "unresolved", "candidates": [
            {"code": "GST5", "supply": "intra_state"},
            {"code": "IGST5", "supply": "inter_state"}]});
        assert_eq!(stamp(differ), None);
        assert_eq!(
            stamp(serde_json::json!({"outcome": "unresolved", "candidates": []})),
            None
        );
        assert_eq!(stamp(serde_json::json!({"outcome": "attested"})), None);
    }

    #[test]
    fn the_place_of_supply_is_stamped_as_its_region_else_its_country() {
        let stamp = |place: serde_json::Value| {
            LineTaxStamp::for_line(
                &line(
                    Some(TaxSource::Determined),
                    Some(serde_json::json!({"place_of_supply": place})),
                ),
                Some(&code(true)),
                None,
            )
            .place_of_supply
        };
        assert_eq!(
            stamp(serde_json::json!({"country": "IN", "region": "27", "source": "gstin"}))
                .as_deref(),
            Some("27")
        );
        assert_eq!(
            stamp(serde_json::json!({"country": "ZZ", "region": null, "source": "override"}))
                .as_deref(),
            Some("ZZ")
        );
        assert_eq!(
            stamp(serde_json::json!({"country": null, "region": null, "source": "unknown"})),
            None
        );
    }

    #[test]
    fn a_purchase_is_stamped_with_the_home_state_not_the_suppliers() {
        let stamp = |record: serde_json::Value| {
            LineTaxStamp::for_line(
                &line(Some(TaxSource::Determined), Some(record)),
                Some(&code(true)),
                None,
            )
            .place_of_supply
        };
        // Home 27 buys from a Karnataka (29) supplier: taxed at 27.
        assert_eq!(
            stamp(serde_json::json!({
                "direction": "INPUT",
                "home_region": "27",
                "place_of_supply": {"country": "IN", "region": "29", "source": "gstin"}
            }))
            .as_deref(),
            Some("27")
        );
        // A state override on a purchase is carried as the home side.
        assert_eq!(
            stamp(serde_json::json!({
                "direction": "INPUT",
                "home_region": "07",
                "place_of_supply": {"country": "IN", "region": "29", "source": "override"}
            }))
            .as_deref(),
            Some("07")
        );
        // An overseas supplier does not move the place of supply abroad.
        assert_eq!(
            stamp(serde_json::json!({
                "direction": "INPUT",
                "home_region": "27",
                "place_of_supply": {"country": "US", "region": null, "source": "billing_address"}
            }))
            .as_deref(),
            Some("27")
        );
        // An export override is ZZ in either direction.
        assert_eq!(
            stamp(serde_json::json!({
                "direction": "INPUT",
                "home_region": "27",
                "place_of_supply": {"country": "ZZ", "region": null, "source": "override"}
            }))
            .as_deref(),
            Some("ZZ")
        );
        // A purchase whose home state is unknown states none.
        assert_eq!(
            stamp(serde_json::json!({
                "direction": "INPUT",
                "home_region": null,
                "place_of_supply": {"country": "IN", "region": "29", "source": "gstin"}
            })),
            None
        );
        // A sale still stamps the counterparty side.
        assert_eq!(
            stamp(serde_json::json!({
                "direction": "OUTPUT",
                "home_region": "27",
                "place_of_supply": {"country": "IN", "region": "29", "source": "gstin"}
            }))
            .as_deref(),
            Some("29")
        );
    }

    #[test]
    fn supply_and_place_of_supply_come_from_the_determination_record() {
        let record = serde_json::json!({
            "supply": "intra_state",
            "place_of_supply": {"country": "IN", "region": "27", "source": "billing_address"}
        });
        let stamp = LineTaxStamp::for_line(
            &line(Some(TaxSource::Determined), Some(record)),
            Some(&code(true)),
            None,
        );
        assert_eq!(stamp.supply.as_deref(), Some("intra_state"));
        assert_eq!(stamp.place_of_supply.as_deref(), Some("27"));
    }

    #[test]
    fn an_untaxed_line_has_no_code_facts() {
        let stamp = LineTaxStamp::for_line(&line(None, None), None, None);
        assert_eq!(stamp.jurisdiction, None);
        assert_eq!(stamp.tax_code_id, None);
    }
}
