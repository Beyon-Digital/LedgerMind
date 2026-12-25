//! Presentation facts: who a document is from and to, frozen once beside the
//! digest-checked issue snapshot (requirements 2.2 and 2.3). Nothing about an
//! issued document is read from live master data after this.

use sea_orm::{ConnectionTrait, DatabaseTransaction, DbErr};
use serde_json::{json, Value};
use uuid::Uuid;

use super::{changed, envelope, id, profile, require, row, rows, stmt, table_exists, text};
use crate::db::DbRegistry;
use crate::finance::authorization::{capability as cap, ResolvedExecutionContext};
use crate::finance::commands::digest;
use crate::finance::commands::error::CommandError;
use crate::finance::commands::uow::{self, Execution};
use crate::finance::commercial::master_data::validate::{gstin_parts, state_name};

pub const OP_CAPTURE: &str = "commercial.document.capture_presentation";
const TABLE: &str = "commercial_document_presentation";
const EFFECT: &str = "DOCUMENT_PRESENTATION";

/// The kinds a customer receives from us.
pub const KINDS: &[&str] = &["INVOICE", "QUOTE", "CREDIT_NOTE"];

fn country_name(code: &str) -> &str {
    match code {
        "IN" => "India",
        "US" => "United States",
        "GB" => "United Kingdom",
        "AU" => "Australia",
        "AE" => "United Arab Emirates",
        "SG" => "Singapore",
        "CA" => "Canada",
        "DE" => "Germany",
        other => other,
    }
}

/// An address as it is printed, one line each, blanks left out.
fn address_lines(streets: &[&str], city: &str, state: &str, code: &str, country: &str) -> Value {
    let region = [state, code]
        .iter()
        .filter(|s| !s.is_empty())
        .copied()
        .collect::<Vec<_>>()
        .join(" ");
    let place = [city, region.as_str()]
        .iter()
        .filter(|s| !s.is_empty())
        .copied()
        .collect::<Vec<_>>()
        .join(", ");
    let lines: Vec<&str> = streets
        .iter()
        .copied()
        .chain([place.as_str(), country_name(country)])
        .filter(|s| !s.is_empty())
        .collect();
    json!(lines)
}

/// The seller as documents show it, and what is not on file.
pub async fn seller(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    missing: &mut Vec<&'static str>,
) -> Result<Value, DbErr> {
    let profile = profile::current(tx, entity_id).await?;
    if profile.is_none() {
        missing.push("sender_profile");
    }
    let logo = profile.as_ref().map(|p| p["logo_sha256"].clone());
    let p = profile.map(|p| p["profile"].clone()).unwrap_or(json!({}));
    let entity = row(
        tx,
        "SELECT legal_name, display_name FROM legal_entity_profile WHERE entity_id = $1::uuid",
        vec![id(entity_id)],
    )
    .await?
    .unwrap_or(json!({}));
    // The number the taxes were charged under wins over what was typed.
    let registration = row(
        tx,
        "SELECT registration_number AS number FROM tenant_tax_registrations \
         WHERE is_active AND registration_number <> '' ORDER BY enabled_at, id LIMIT 1",
        vec![],
    )
    .await?;
    let number = registration
        .as_ref()
        .and_then(|r| text(r, "number"))
        .or_else(|| text(&p, "tax_id"));
    if number.is_none() {
        missing.push("seller_tax_id");
    }
    let label = number.map(|n| match (gstin_parts(n), text(&p, "tax_id_label")) {
        (Some(_), _) => "GSTIN",
        (None, Some(label)) => label,
        (None, None) => "Tax ID",
    });
    let streets: Vec<&str> = p["address_lines"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let field = |key| text(&p, key).unwrap_or_default();
    let address = address_lines(
        &streets,
        field("city"),
        field("state"),
        field("postal_code"),
        field("country"),
    );
    if address.as_array().is_some_and(Vec::is_empty) {
        missing.push("seller_address");
    }
    Ok(json!({
        "business_name": text(&p, "business_name")
            .or_else(|| text(&entity, "display_name")).unwrap_or_default(),
        "legal_name": entity["legal_name"],
        "address_lines": address,
        "tax_id_label": label,
        "tax_id": number,
        "phone": p.get("phone"),
        "reply_to_email": p.get("reply_to_email"),
        "footer_note": p.get("footer_note"),
        "bank": p.get("bank"),
        "upi_id": p.get("upi_id"),
        "logo_sha256": logo,
    }))
}

/// The customer as documents show it, and what is not on file.
pub async fn buyer(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    party_id: &Uuid,
    missing: &mut Vec<&'static str>,
) -> Result<Value, DbErr> {
    let params = || vec![id(entity_id), id(party_id)];
    let name = row(
        tx,
        "SELECT display_name FROM parties WHERE entity_id = $1::uuid AND party_id = $2::uuid",
        params(),
    )
    .await?;
    let address = row(
        tx,
        "SELECT line1, line2, city, region, postal_code, country_code FROM party_addresses \
         WHERE entity_id = $1::uuid AND party_id = $2::uuid \
           AND address_kind IN ('BILLING', 'REGISTERED') \
         ORDER BY address_kind = 'BILLING' DESC, is_primary DESC, created_at, address_id LIMIT 1",
        params(),
    )
    .await?;
    let identity = row(
        tx,
        "SELECT identity_type, identity_value FROM party_tax_identities \
         WHERE entity_id = $1::uuid AND party_id = $2::uuid \
         ORDER BY identity_type = 'GSTIN' DESC, jurisdiction, identity_type LIMIT 1",
        params(),
    )
    .await?;
    if address.is_none() {
        missing.push("buyer_address");
    }
    let lines = address.map(|a| {
        let field = |key| text(&a, key).unwrap_or_default();
        address_lines(
            &[field("line1"), field("line2")],
            field("city"),
            field("region"),
            field("postal_code"),
            field("country_code"),
        )
    });
    Ok(json!({
        "name": name.as_ref().and_then(|n| text(n, "display_name")),
        "address_lines": lines.unwrap_or(json!([])),
        "tax_id_label": identity.as_ref().map(|i| i["identity_type"].clone()),
        "tax_id": identity.as_ref().map(|i| i["identity_value"].clone()),
    }))
}

/// The facts a document would freeze now. Missing data is listed, never an
/// error: only storage can fail this.
pub async fn build(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    header_id: &Uuid,
) -> Result<Option<Value>, DbErr> {
    let Some(header) = row(
        tx,
        "SELECT h.party_id, o.document_number AS original_number, o.issue_date AS original_date, \
                COALESCE((SELECT MIN(s.due_date) FROM commercial_document_schedules s \
                           WHERE s.header_id = h.header_id), h.due_date) AS due_date \
         FROM commercial_headers_v2 h \
         LEFT JOIN commercial_headers_v2 o ON o.header_id = h.original_header_id \
         WHERE h.entity_id = $1::uuid AND h.header_id = $2::uuid",
        vec![id(entity_id), id(header_id)],
    )
    .await?
    else {
        return Ok(None);
    };
    let lines = rows(
        tx,
        "SELECT l.ordinal, c.hsn_sac, l.catalog_item_id IS NOT NULL OR l.tax_code IS NOT NULL \
                AS wants_code, \
                l.tax_determination->'place_of_supply'->>'region' AS region \
         FROM commercial_lines_v2 l \
         LEFT JOIN catalog_items c ON c.catalog_item_id = l.catalog_item_id \
         WHERE l.header_id = $1::uuid ORDER BY l.ordinal",
        vec![id(header_id)],
    )
    .await?;
    // Income tax the customer owes on top of the invoice, frozen when it issued.
    let collected = row(
        tx,
        "SELECT section, rate, amount::text AS amount FROM commercial_document_withholdings \
         WHERE entity_id = $1::uuid AND header_id = $2::uuid AND direction = 'COLLECT' \
           AND amount > 0",
        vec![id(entity_id), id(header_id)],
    )
    .await?;
    let mut missing = Vec::new();
    let seller = seller(tx, entity_id, &mut missing).await?;
    let party = text(&header, "party_id").and_then(|p| Uuid::parse_str(p).ok());
    let buyer = match party {
        Some(party) => buyer(tx, entity_id, &party, &mut missing).await?,
        None => {
            missing.push("buyer");
            json!({ "name": null, "address_lines": [] })
        }
    };
    let gst = text(&seller, "tax_id").and_then(gstin_parts).is_some();
    let place = lines
        .iter()
        .find_map(|l| text(l, "region"))
        .or_else(|| {
            text(&buyer, "tax_id")
                .and_then(gstin_parts)
                .map(|(state, _)| state)
        })
        .and_then(|code| state_name(code).map(|name| json!({ "code": code, "name": name })));
    if gst && place.is_none() {
        missing.push("place_of_supply");
    }
    if gst
        && lines
            .iter()
            .any(|l| l["wants_code"] == json!(true) && l["hsn_sac"].is_null())
    {
        missing.push("hsn_sac");
    }
    missing.sort_unstable();
    let mut facts = json!({
        "seller": seller,
        "buyer": buyer,
        "place_of_supply": place,
        // Payment terms decide it at issue; the snapshot holds only a typed one.
        "due_date": header["due_date"],
        "original": text(&header, "original_number").map(|number| json!({
            "number": number, "issue_date": header["original_date"],
        })),
        "lines": lines.iter().map(|l| json!({
            "ordinal": l["ordinal"], "hsn_sac": l["hsn_sac"],
        })).collect::<Vec<_>>(),
        "missing": missing,
    });
    // Only when there is any: every other document keeps the shape it had.
    if let Some(collected) = collected {
        facts["collected"] = collected;
    }
    Ok(Some(facts))
}

/// The frozen facts of a document, if it has any.
pub async fn frozen(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    header_id: &Uuid,
) -> Result<Option<Value>, DbErr> {
    row(
        tx,
        "SELECT capture_kind, facts, facts_digest, created_at \
         FROM commercial_document_presentation WHERE entity_id = $1::uuid AND header_id = $2::uuid",
        vec![id(entity_id), id(header_id)],
    )
    .await
}

async fn capture(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    header_id: &Uuid,
    command_id: Option<&Uuid>,
    kind: &str,
) -> Result<(), DbErr> {
    let Some(facts) = build(tx, entity_id, header_id).await? else {
        return Ok(());
    };
    let canonical = digest::canonical_json(&facts);
    tx.execute(stmt(
        "INSERT INTO commercial_document_presentation \
         (header_id, entity_id, capture_kind, facts, facts_digest, created_command_id) \
         VALUES ($1::uuid, $2::uuid, $3, $4::jsonb, $5, $6::uuid) \
         ON CONFLICT (header_id) DO NOTHING",
        vec![
            id(header_id),
            id(entity_id),
            kind.into(),
            canonical.clone().into(),
            digest::sha256_hex(&canonical).into(),
            command_id.map(Uuid::to_string).into(),
        ],
    ))
    .await?;
    Ok(())
}

/// Called by `issue_document` in its own transaction, for the kinds a customer
/// receives. It adds a row; the snapshot and its digest are untouched.
pub async fn capture_at_issue(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    header_id: &Uuid,
    command_id: &Uuid,
) -> Result<(), DbErr> {
    if !table_exists(tx, TABLE).await? {
        return Ok(());
    }
    capture(tx, entity_id, header_id, Some(command_id), "AT_ISSUE").await
}

/// The facts of an issued document, captured now if it was issued before they
/// were recorded.
pub async fn ensure(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    header_id: &Uuid,
    command_id: &Uuid,
) -> Result<Value, CommandError> {
    if let Some(found) = frozen(tx, entity_id, header_id).await? {
        return Ok(found);
    }
    let kind = "CAPTURED_AFTER_ISSUE";
    capture(tx, entity_id, header_id, Some(command_id), kind).await?;
    frozen(tx, entity_id, header_id)
        .await?
        .ok_or_else(|| CommandError::not_found("document", header_id))
}

/// Refuse anything that is not an issued (or since voided) customer document.
pub async fn require_issued(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    header_id: &Uuid,
) -> Result<Value, CommandError> {
    let header = row(
        tx,
        "SELECT document_kind, status, document_number, party_id, currency, due_date \
         FROM commercial_headers_v2 WHERE entity_id = $1::uuid AND header_id = $2::uuid",
        vec![id(entity_id), id(header_id)],
    )
    .await?
    .ok_or_else(|| CommandError::not_found("document", header_id))?;
    if !text(&header, "document_kind").is_some_and(|k| KINDS.contains(&k)) {
        return Err(CommandError::forbidden("not_a_customer_document"));
    }
    if header["document_number"].is_null() {
        return Err(CommandError::forbidden("document_not_issued"));
    }
    Ok(header)
}

/// `commercial.document.capture_presentation` — freeze the facts of a document
/// issued before they were recorded. Repeating it changes nothing.
pub async fn capture_command(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    header_id: Uuid,
) -> Result<Execution, CommandError> {
    require(ctx, cap::INVOICE_ISSUE)?;
    let env = envelope(
        ctx,
        OP_CAPTURE,
        idempotency_key,
        json!({ "header_id": header_id.to_string() }),
        Some(("commercial_document", header_id.to_string())),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let entity_id = inv.envelope.entity_id;
            require_issued(tx, &entity_id, &header_id).await?;
            let facts = ensure(tx, &entity_id, &header_id, &inv.command_id).await?;
            let (ids, effects) = changed("commercial_document", EFFECT, header_id);
            Ok(uow::succeeded(
                json!({
                    "header_id": header_id.to_string(),
                    "capture_kind": facts["capture_kind"],
                    "missing": facts["facts"]["missing"],
                }),
                ids,
                effects,
            ))
        })
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_leaves_no_gaps() {
        assert_eq!(
            address_lines(&["12 MG Road", ""], "Pune", "Maharashtra", "411001", "IN"),
            json!(["12 MG Road", "Pune, Maharashtra 411001", "India"])
        );
        assert_eq!(address_lines(&[], "", "", "", ""), json!([]));
        assert_eq!(
            address_lines(&["1 Road"], "", "", "", "FR"),
            json!(["1 Road", "FR"])
        );
    }
}
