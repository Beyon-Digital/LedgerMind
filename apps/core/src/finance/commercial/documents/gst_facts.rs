//! The GST facts of an issued document (`india-tax-depth` requirement 11.3),
//! written once in the issue transaction and never changed: what kind of supply
//! it is, where it is supplied, whether the recipient pays the tax, what the
//! document is called, both parties as they were, and per line the HSN/SAC
//! code, the unit code and whether it is a service. Returns and exports are
//! built from this row, so a later edit of a party, an item or a unit changes
//! no document that was already issued.
//!
//! A document has facts when one of its lines was taxed, or determined not
//! taxable, under an India GST registration.

use std::collections::HashMap;

use sea_orm::{ConnectionTrait, DatabaseTransaction};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::finance::commercial::master_data::validate::{
    gstin_parts, normalize_identity_value, state_name,
};
use crate::tax::gst_details;
use crate::tax::hsn::is_service_code;
use crate::tax::scheme::Scheme;

use super::calc::{CalculatedDocument, ChargeBasis};
use super::error::DocumentError;
use super::rowutil as ru;
use super::stamp::LineTaxStamp;
use super::types::*;

/// The shape of a facts row; bumped when a field changes meaning.
pub const FACTS_VERSION: &str = "gst-document-facts/1";
/// The place-of-supply code of a supply outside India.
pub const OUTSIDE_INDIA_CODE: &str = "96";
/// The sale code for a supply whose recipient pays the tax.
const OUTWARD_REVERSE_CHARGE_CODE: &str = "RCM-OUT";

/// Whether a sale's tax code says its customer pays the tax. The codes of a
/// further registration end with its suffix.
pub fn is_outward_reverse_charge(code: &str) -> bool {
    code.strip_prefix(OUTWARD_REVERSE_CHARGE_CODE)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('-'))
}

/// What decides a document's supply type.
#[derive(Debug, Clone, Copy, Default)]
struct SupplyFacts<'a> {
    treatment: Option<&'a str>,
    has_gstin: bool,
    export: bool,
    /// Whether any integrated tax is charged on the document.
    with_payment: bool,
}

/// The supply type as the GST schemas name it. An export or a supply to a
/// special economic zone is "with payment" when integrated tax was charged on
/// it, and otherwise made under a letter of undertaking.
fn supply_type(facts: &SupplyFacts<'_>) -> &'static str {
    match (facts.treatment, facts.export, facts.with_payment) {
        (Some("sez"), _, true) => "SEZWP",
        (Some("sez"), _, false) => "SEZWOP",
        (Some("overseas"), _, true) | (_, true, true) => "EXPWP",
        (Some("overseas"), _, false) | (_, true, false) => "EXPWOP",
        (Some("unregistered"), ..) => "B2C",
        (Some("registered" | "composition"), ..) => "B2B",
        _ if facts.has_gstin => "B2B",
        _ => "B2C",
    }
}

/// What a correction or a replacement takes from the document it follows. Its
/// lines keep the original's code and say only that they do, so the place and
/// the registration are the ones the original was issued with.
#[derive(Debug, Clone, Default)]
struct Original {
    place: Option<String>,
    registration_id: Option<Uuid>,
}

async fn load_original(
    tx: &DatabaseTransaction,
    header_id: Option<Uuid>,
) -> Result<Original, DocumentError> {
    let Some(header_id) = header_id else {
        return Ok(Original::default());
    };
    let row = tx
        .query_one(ru::stmt(
            "SELECT f.registration_id::text AS registration_id, \
                    COALESCE(f.place_of_supply, \
                             (SELECT t.place_of_supply FROM commercial_line_taxes t \
                              WHERE t.header_id = h.header_id AND t.place_of_supply IS NOT NULL \
                              ORDER BY t.line_id LIMIT 1)) AS place \
             FROM commercial_headers_v2 h \
             LEFT JOIN commercial_document_gst_facts f ON f.header_id = h.header_id \
             WHERE h.header_id = $1::uuid",
            vec![header_id.to_string().into()],
        ))
        .await
        .map_err(DocumentError::storage)?;
    match row {
        Some(row) => Ok(Original {
            place: ru::opt_str(&row, "place")?,
            registration_id: ru::opt_uuid(&row, "registration_id")?,
        }),
        None => Ok(Original::default()),
    }
}

/// The first place of supply a line states, else the original's, as the
/// schemas write it: a state code, `96` outside India, or none when nothing
/// says.
fn place_code(stamps: &[LineTaxStamp], original: &Original) -> Option<String> {
    stamps
        .iter()
        .filter_map(|s| s.place_of_supply.as_deref())
        .chain(original.place.as_deref())
        .map(|place| {
            if state_name(place).is_some() {
                place.to_string()
            } else {
                OUTSIDE_INDIA_CODE.to_string()
            }
        })
        .next()
}

/// The title the document carries. A supplier under composition issues a bill
/// of supply: the workspace on its own sales, the counterparty on a purchase.
fn title(kind: DocumentKind, scheme: Scheme, counterparty: Option<&str>) -> &'static str {
    match kind {
        DocumentKind::CreditNote => "CREDIT_NOTE",
        DocumentKind::DebitNote => "DEBIT_NOTE",
        DocumentKind::Bill if counterparty == Some("composition") => "BILL_OF_SUPPLY",
        DocumentKind::Invoice if scheme.is_composition() => "BILL_OF_SUPPLY",
        _ => "TAX_INVOICE",
    }
}

fn record_of<'l>(line: &'l DocumentLine, key: &str) -> Option<&'l Value> {
    line.tax_determination.as_ref().and_then(|d| d.get(key))
}

/// The registration the document was issued under: a line's tax code names it,
/// or the determination record of a line that is not taxed does.
pub fn registration_of(lines: &[DocumentLine], stamps: &[LineTaxStamp]) -> Option<Uuid> {
    let stamped = stamps
        .iter()
        .filter(|s| s.jurisdiction.as_deref() == Some("IN"))
        .find_map(|s| s.registration_id.as_deref());
    stamped
        .or_else(|| {
            lines
                .iter()
                .find_map(|l| record_of(l, "registration_id").and_then(Value::as_str))
        })
        .and_then(|id| id.parse().ok())
}

struct Units {
    /// By unit code.
    uqc: HashMap<String, String>,
    /// The unit an item is kept in.
    item_unit: HashMap<Uuid, String>,
    item_is_service: HashMap<Uuid, bool>,
}

async fn load_units(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    lines: &[DocumentLine],
) -> Result<Units, DocumentError> {
    let mut units = Units {
        uqc: HashMap::new(),
        item_unit: HashMap::new(),
        item_is_service: HashMap::new(),
    };
    for row in tx
        .query_all(ru::stmt(
            "SELECT uom_code, gst_uqc FROM units_of_measure \
             WHERE entity_id = $1::uuid AND gst_uqc IS NOT NULL",
            vec![entity_id.to_string().into()],
        ))
        .await
        .map_err(DocumentError::storage)?
    {
        units.uqc.insert(
            ru::req_str(&row, "uom_code")?,
            ru::req_str(&row, "gst_uqc")?,
        );
    }
    let items: Vec<String> = lines
        .iter()
        .filter_map(|l| l.catalog_item_id.map(|id| id.to_string()))
        .collect();
    if items.is_empty() {
        return Ok(units);
    }
    for row in tx
        .query_all(ru::stmt(
            "SELECT catalog_item_id::text AS id, item_kind, uom_code FROM catalog_items \
             WHERE entity_id = $1::uuid AND catalog_item_id::text = ANY($2::text[])",
            vec![entity_id.to_string().into(), items.into()],
        ))
        .await
        .map_err(DocumentError::storage)?
    {
        let id = ru::req_uuid(&row, "id")?;
        units
            .item_is_service
            .insert(id, ru::req_str(&row, "item_kind")? == "SERVICE");
        if let Some(unit) = ru::opt_str(&row, "uom_code")? {
            units.item_unit.insert(id, unit);
        }
    }
    Ok(units)
}

fn line_facts(lines: &[DocumentLine], stamps: &[LineTaxStamp], units: &Units) -> Value {
    let facts: Vec<Value> = lines
        .iter()
        .zip(stamps)
        .map(|(line, stamp)| {
            let item = line.catalog_item_id;
            let is_service = stamp
                .hsn_sac
                .as_deref()
                .map(is_service_code)
                .or_else(|| item.and_then(|id| units.item_is_service.get(&id).copied()));
            let unit = line
                .uom_code
                .clone()
                .or_else(|| item.and_then(|id| units.item_unit.get(&id).cloned()));
            json!({
                "line_id": line.line_id.to_string(),
                "ordinal": line.ordinal,
                "is_service": is_service,
                "hsn_sac": stamp.hsn_sac,
                "uqc": unit.and_then(|u| units.uqc.get(&u).cloned()),
            })
        })
        .collect();
    Value::Array(facts)
}

struct Counterparty {
    treatment: Option<String>,
    gstin: Option<String>,
    snapshot: Value,
}

/// The counterparty as the party record says now: name, GSTIN, treatment and
/// the primary address of each kind.
async fn load_counterparty(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    party_id: Option<Uuid>,
) -> Result<Counterparty, DocumentError> {
    let Some(party_id) = party_id else {
        return Ok(Counterparty {
            treatment: None,
            gstin: None,
            snapshot: json!({}),
        });
    };
    let row = tx
        .query_one(ru::stmt(
            "SELECT p.display_name, p.tax_treatment, \
                    (SELECT identity_value FROM party_tax_identities i \
                     WHERE i.party_id = p.party_id AND i.entity_id = p.entity_id \
                       AND i.jurisdiction = 'IN' AND upper(i.identity_type) = 'GSTIN' \
                     ORDER BY i.identity_type LIMIT 1) AS gstin, \
                    (SELECT COALESCE(json_agg(json_build_object( \
                                'kind', a.address_kind, 'line1', a.line1, 'line2', a.line2, \
                                'city', a.city, 'region', a.region, \
                                'postal_code', a.postal_code, 'country', a.country_code) \
                              ORDER BY a.address_kind, a.created_at, a.address_id), '[]') \
                     FROM party_addresses a \
                     WHERE a.party_id = p.party_id AND a.entity_id = p.entity_id \
                       AND a.is_primary)::text AS addresses \
             FROM parties p WHERE p.party_id = $1::uuid AND p.entity_id = $2::uuid",
            vec![party_id.to_string().into(), entity_id.to_string().into()],
        ))
        .await
        .map_err(DocumentError::storage)?
        .ok_or_else(|| DocumentError::not_found("party", party_id))?;
    let gstin = ru::opt_str(&row, "gstin")?
        .map(|g| normalize_identity_value(&g))
        .filter(|g| gstin_parts(g).is_some());
    let facts = super::determine::PartyFacts::from_stored(
        ru::opt_str(&row, "tax_treatment")?.as_deref(),
        gstin.as_deref(),
        vec![],
    );
    Ok(Counterparty {
        snapshot: json!({
            "party_id": party_id.to_string(),
            "name": ru::req_str(&row, "display_name")?,
            "gstin": gstin,
            "addresses": ru::opt_json(&row, "addresses")?.unwrap_or_else(|| json!([])),
        }),
        treatment: facts.treatment,
        gstin,
    })
}

/// Write the facts of a document that is issuing. Nothing is written for a
/// quote, or for a document no India GST registration had a part in.
#[allow(clippy::too_many_arguments)]
pub async fn write_at_issue(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    command_id: &Uuid,
    header: &DocumentHeader,
    lines: &[DocumentLine],
    stamps: &[LineTaxStamp],
    calc: &CalculatedDocument,
    scheme: Scheme,
) -> Result<(), DocumentError> {
    if !header.kind.posts() {
        return Ok(());
    }
    let original = load_original(tx, header.original_header_id).await?;
    let Some(registration_id) = registration_of(lines, stamps).or(original.registration_id) else {
        return Ok(());
    };
    let registration = tx
        .query_one(ru::stmt(
            "SELECT jurisdiction, registration_number, pack_id FROM tenant_tax_registrations \
             WHERE id = $1::uuid",
            vec![registration_id.to_string().into()],
        ))
        .await
        .map_err(DocumentError::storage)?
        .ok_or_else(|| DocumentError::dependency("registration_missing"))?;
    if ru::req_str(&registration, "jurisdiction")? != "IN"
        || ru::req_str(&registration, "pack_id")? != "in-gst"
    {
        return Ok(());
    }
    let gstin = normalize_identity_value(&ru::req_str(&registration, "registration_number")?);
    let details = gst_details::current_details(tx, &registration_id).await?;
    let detail = |key: &str| details.as_ref().and_then(|d| d.get(key));
    let party = load_counterparty(tx, entity_id, header.party_id).await?;
    let units = load_units(tx, entity_id, lines).await?;

    let reverse_charge = calc
        .lines
        .iter()
        .any(|l| l.charge_basis == ChargeBasis::ReverseCharge)
        || lines
            .iter()
            .filter_map(|l| l.tax_code.as_deref())
            .any(is_outward_reverse_charge);
    let place = place_code(stamps, &original);
    let supply = SupplyFacts {
        treatment: party.treatment.as_deref(),
        has_gstin: party.gstin.is_some(),
        export: stamps
            .iter()
            .any(|s| s.supply.as_deref() == Some("export") && s.place_of_supply.is_some())
            || (header.original_header_id.is_some()
                && place.as_deref() == Some(OUTSIDE_INDIA_CODE)),
        with_payment: calc
            .lines
            .iter()
            .flat_map(|l| &l.components)
            .any(|c| c.name == "IGST" && !c.tax_amount.is_zero()),
    };
    tx.execute(ru::stmt(
        "INSERT INTO commercial_document_gst_facts \
         (header_id, entity_id, registration_id, seller_detail_id, seller_gstin, \
          supply_type, place_of_supply, reverse_charge, document_title, \
          counterparty_gstin, counterparty_treatment, counterparty_snapshot, \
          line_facts, einvoice_applicable, facts_version, command_id) \
         VALUES ($1::uuid, $2::uuid, $3::uuid, $4::uuid, $5, $6, $7, $8, $9, $10, $11, \
                 $12::jsonb, $13::jsonb, $14, $15, $16::uuid)",
        vec![
            header.header_id.to_string().into(),
            entity_id.to_string().into(),
            registration_id.to_string().into(),
            detail("detail_id")
                .and_then(Value::as_str)
                .map(str::to_string)
                .into(),
            gstin.into(),
            supply_type(&supply).into(),
            place.into(),
            reverse_charge.into(),
            title(header.kind, scheme, party.treatment.as_deref()).into(),
            party.gstin.clone().into(),
            party
                .treatment
                .as_ref()
                .map(|t| t.to_ascii_uppercase())
                .into(),
            party.snapshot.to_string().into(),
            line_facts(lines, stamps, &units).to_string().into(),
            detail("einvoice_applicable")
                .and_then(Value::as_bool)
                .unwrap_or(false)
                .into(),
            FACTS_VERSION.into(),
            command_id.to_string().into(),
        ],
    ))
    .await
    .map_err(DocumentError::storage)?;
    Ok(())
}

/// The frozen facts of a document, or `null` with a note when it issued before
/// facts were kept (requirement 11.4) or has none to keep. A correction that
/// froze no place of supply, as they did at first, has its original's.
pub async fn read(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    header_id: &Uuid,
) -> Result<Option<Value>, DocumentError> {
    let row = tx
        .query_one(ru::stmt(
            "SELECT row_to_json(f)::text AS facts FROM ( \
                 SELECT d.header_id, d.registration_id, d.seller_detail_id, d.seller_gstin, \
                        d.supply_type, \
                        COALESCE(d.place_of_supply, o.place_of_supply) AS place_of_supply, \
                        d.reverse_charge, d.document_title, d.counterparty_gstin, \
                        d.counterparty_treatment, d.counterparty_snapshot, d.line_facts, \
                        d.einvoice_applicable, d.facts_version \
                 FROM commercial_document_gst_facts d \
                 JOIN commercial_headers_v2 h ON h.header_id = d.header_id \
                 LEFT JOIN commercial_document_gst_facts o \
                        ON o.header_id = h.original_header_id \
                 WHERE d.entity_id = $1::uuid AND d.header_id = $2::uuid) f",
            vec![entity_id.to_string().into(), header_id.to_string().into()],
        ))
        .await
        .map_err(DocumentError::storage)?;
    row.map(|r| ru::opt_json(&r, "facts"))
        .transpose()
        .map(Option::flatten)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tax::scheme::CompositionCategory;

    fn supply(treatment: Option<&str>, export: bool, paid: bool) -> &'static str {
        supply_type(&SupplyFacts {
            treatment,
            has_gstin: false,
            export,
            with_payment: paid,
        })
    }

    #[test]
    fn a_correction_keeps_the_place_of_its_original() {
        let stamp = |place: Option<&str>| LineTaxStamp {
            place_of_supply: place.map(str::to_string),
            ..LineTaxStamp::default()
        };
        let original = Original {
            place: Some("29".into()),
            registration_id: None,
        };
        let none = Original::default();
        assert_eq!(place_code(&[stamp(None)], &original).as_deref(), Some("29"));
        assert_eq!(
            place_code(&[stamp(None), stamp(Some("27"))], &original).as_deref(),
            Some("27"),
            "a line that says one comes first"
        );
        assert_eq!(
            place_code(&[stamp(Some("ZZ"))], &none).as_deref(),
            Some("96")
        );
        assert_eq!(place_code(&[stamp(None)], &none), None);
    }

    #[test]
    fn the_supply_type_follows_the_party_then_the_place() {
        for (treatment, export, paid, want) in [
            (Some("registered"), false, true, "B2B"),
            (Some("composition"), false, false, "B2B"),
            (Some("unregistered"), false, true, "B2C"),
            (None, false, false, "B2C"),
            (Some("sez"), false, true, "SEZWP"),
            (Some("sez"), true, false, "SEZWOP"),
            (Some("overseas"), true, true, "EXPWP"),
            (Some("overseas"), false, false, "EXPWOP"),
            (Some("registered"), true, false, "EXPWOP"),
            (None, true, true, "EXPWP"),
        ] {
            assert_eq!(
                supply(treatment, export, paid),
                want,
                "{treatment:?} {export} {paid}"
            );
        }
        assert_eq!(
            supply_type(&SupplyFacts {
                has_gstin: true,
                ..SupplyFacts::default()
            }),
            "B2B"
        );
    }

    #[test]
    fn a_bill_of_supply_comes_from_whoever_is_under_composition() {
        let composition = Scheme::Composition(CompositionCategory::Trader);
        let invoice = DocumentKind::Invoice;
        assert_eq!(title(invoice, Scheme::Regular, None), "TAX_INVOICE");
        assert_eq!(title(invoice, composition, None), "BILL_OF_SUPPLY");
        assert_eq!(
            title(invoice, Scheme::Regular, Some("composition")),
            "TAX_INVOICE"
        );
        let bill = DocumentKind::Bill;
        assert_eq!(
            title(bill, Scheme::Regular, Some("composition")),
            "BILL_OF_SUPPLY"
        );
        assert_eq!(title(bill, composition, Some("registered")), "TAX_INVOICE");
        assert_eq!(
            title(DocumentKind::CreditNote, composition, None),
            "CREDIT_NOTE"
        );
    }

    #[test]
    fn a_place_is_a_state_or_outside_india() {
        let stamp = |place: Option<&str>| LineTaxStamp {
            place_of_supply: place.map(str::to_string),
            ..LineTaxStamp::default()
        };
        assert_eq!(place_code(&[stamp(None)], &Original::default()), None);
        assert_eq!(
            place_code(&[stamp(None), stamp(Some("29"))], &Original::default()).as_deref(),
            Some("29")
        );
        assert_eq!(
            place_code(&[stamp(Some("ZZ"))], &Original::default()).as_deref(),
            Some("96")
        );
        assert_eq!(
            place_code(&[stamp(Some("US"))], &Original::default()).as_deref(),
            Some("96")
        );
    }
}
