//! The seller a document prints, when a workspace has several GSTINs
//! (`india-gst-returns/several-gstins-and-late-credit.md`, A.5).
//!
//! `documents_out::presentation` prints the registration that was enabled
//! first. A document of another one carries that one's GSTIN and, when they
//! were saved, its name and address. Every other document is frozen exactly as
//! that module freezes it.

use sea_orm::{ConnectionTrait, DatabaseTransaction};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::finance::commands::digest;
use crate::finance::commercial::master_data::validate::{normalize_identity_value, state_name};
use crate::finance::documents_out::{presentation, table_exists};
use crate::tax::gst_details;

use super::error::DocumentError;
use super::rowutil as ru;

/// The GSTIN of a registration, when it is not the only active one.
async fn one_of_several(
    tx: &DatabaseTransaction,
    registration: &Uuid,
) -> Result<Option<String>, DocumentError> {
    let row = tx
        .query_one(ru::stmt(
            "SELECT r.registration_number FROM tenant_tax_registrations r \
             WHERE r.id = $1::uuid AND r.pack_id = 'in-gst' AND r.registration_number <> '' \
               AND (SELECT COUNT(*) FROM tenant_tax_registrations \
                    WHERE is_active AND pack_id = 'in-gst' AND jurisdiction = 'IN') > 1",
            vec![registration.to_string().into()],
        ))
        .await
        .map_err(DocumentError::storage)?;
    row.map(|r| ru::req_str(&r, "registration_number").map(|n| normalize_identity_value(&n)))
        .transpose()
}

/// Put a registration's GSTIN, name and address in the seller block. What its
/// saved details do not say stays as the company's own profile has it.
fn restate(seller: &mut Value, gstin: &str, details: Option<&Value>) {
    seller["tax_id"] = json!(gstin);
    seller["tax_id_label"] = json!("GSTIN");
    let Some(details) = details else {
        return;
    };
    let text = |key: &str| {
        details
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
    };
    if let Some(name) = text("legal_name") {
        seller["legal_name"] = json!(name);
    }
    let state = text("state_code").and_then(state_name).unwrap_or_default();
    let region = format!("{state} {}", text("pincode").unwrap_or_default());
    let place = [text("place").unwrap_or_default(), region.trim()]
        .iter()
        .filter(|s| !s.is_empty())
        .copied()
        .collect::<Vec<_>>()
        .join(", ");
    let lines: Vec<&str> = [text("address1"), text("address2"), Some(place.as_str())]
        .into_iter()
        .flatten()
        .filter(|s| !s.is_empty())
        .chain(["India"])
        .collect();
    if lines.len() > 1 {
        seller["address_lines"] = json!(lines);
    }
}

/// Freeze who an issued document is from and to, with the GSTIN of the
/// `registration` it was issued under.
pub async fn capture_at_issue(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    header_id: &Uuid,
    command_id: &Uuid,
    registration: Option<Uuid>,
) -> Result<(), DocumentError> {
    let usual = || presentation::capture_at_issue(tx, entity_id, header_id, command_id);
    let gstin = match &registration {
        Some(id) => one_of_several(tx, id).await?,
        None => None,
    };
    let (Some(gstin), Some(registration)) = (gstin, registration) else {
        return usual().await.map_err(DocumentError::storage);
    };
    let has_table = table_exists(tx, "commercial_document_presentation")
        .await
        .map_err(DocumentError::storage)?;
    if !has_table {
        return Ok(());
    }
    let Some(mut facts) = presentation::build(tx, entity_id, header_id)
        .await
        .map_err(DocumentError::storage)?
    else {
        return Ok(());
    };
    if facts["seller"]["tax_id"].as_str() == Some(gstin.as_str()) {
        return usual().await.map_err(DocumentError::storage);
    }
    let details = gst_details::current_details(tx, &registration).await?;
    restate(&mut facts["seller"], &gstin, details.as_ref());
    let canonical = digest::canonical_json(&facts);
    tx.execute(ru::stmt(
        "INSERT INTO commercial_document_presentation \
         (header_id, entity_id, capture_kind, facts, facts_digest, created_command_id) \
         VALUES ($1::uuid, $2::uuid, 'AT_ISSUE', $3::jsonb, $4, $5::uuid) \
         ON CONFLICT (header_id) DO NOTHING",
        vec![
            header_id.to_string().into(),
            entity_id.to_string().into(),
            canonical.clone().into(),
            digest::sha256_hex(&canonical).into(),
            command_id.to_string().into(),
        ],
    ))
    .await
    .map_err(DocumentError::storage)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_seller_is_restated_from_the_registration_and_nothing_is_invented() {
        let company = json!({
            "business_name": "Asha",
            "legal_name": "Asha Traders",
            "address_lines": ["1 Main Road", "Mumbai, Maharashtra 400001", "India"],
            "tax_id_label": "GSTIN",
            "tax_id": "27AAACM5586C1ZH",
            "upi_id": "asha@bank",
        });
        let mut seller = company.clone();
        restate(&mut seller, "06AAACM5586C1ZL", None);
        assert_eq!(seller["tax_id"], "06AAACM5586C1ZL");
        assert_eq!(seller["address_lines"], company["address_lines"]);
        let details = json!({
            "legal_name": "Asha Traders Private Limited",
            "address1": "Plot 7",
            "address2": null,
            "place": "Gurugram",
            "pincode": "122001",
            "state_code": "06",
        });
        restate(&mut seller, "06AAACM5586C1ZL", Some(&details));
        assert_eq!(
            seller["address_lines"],
            json!(["Plot 7", "Gurugram, Haryana 122001", "India"])
        );
        assert_eq!(seller["legal_name"], "Asha Traders Private Limited");
        assert_eq!(seller["business_name"], "Asha");
        assert_eq!(seller["upi_id"], "asha@bank");
    }
}
