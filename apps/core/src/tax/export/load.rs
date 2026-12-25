//! Read an issued document back as an export needs it, from what it froze at
//! issue: the snapshot (lines), the tax rows, the GST facts (both parties and
//! the per-line codes) and the seller details its facts name.

use std::collections::HashMap;
use std::str::FromStr;

use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DatabaseTransaction, DbBackend, Statement};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::finance::commands::digest::sha256_hex;
use crate::finance::commands::CommandError;
use crate::finance::commercial::documents::types::{
    DocumentHeader, DocumentKind, DocumentStatus, LineTax,
};
use crate::finance::commercial::documents::{gst_facts, rows, withholding, DocumentError};
use crate::finance::commercial::master_data::validate::{gstin_parts, state_code_for_region};
use crate::render::format_money;
use crate::tax::gst_details;
use crate::tax::store;

use super::json_writer::J;
use super::{einvoice, ewaybill, Document, Issue, Line, Party};

/// The most documents one batch exports.
pub const BATCH_MAX: usize = 100;

fn stmt(sql: &str, values: Vec<sea_orm::Value>) -> Statement {
    Statement::from_sql_and_values(DbBackend::Postgres, sql, values)
}

fn text(v: &Value, key: &str) -> Option<String> {
    v.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn amount(v: &Value, key: &str) -> Result<Decimal, DocumentError> {
    v.get(key)
        .and_then(Value::as_str)
        .and_then(|s| Decimal::from_str(s).ok())
        .ok_or_else(|| DocumentError::dependency(format!("snapshot_{key}_decode")))
}

async fn snapshot_of(tx: &DatabaseTransaction, header_id: &Uuid) -> Result<Value, DocumentError> {
    let row = tx
        .query_one(stmt(
            "SELECT payload FROM commercial_document_snapshots WHERE header_id = $1::uuid",
            vec![header_id.to_string().into()],
        ))
        .await
        .map_err(DocumentError::storage)?
        .ok_or_else(|| DocumentError::dependency("snapshot_missing"))?;
    let payload = row
        .try_get::<String>("", "payload")
        .map_err(DocumentError::storage)?;
    serde_json::from_str(&payload).map_err(|_| DocumentError::dependency("snapshot_decode"))
}

/// The seller details a document names, or, when it issued before any were
/// saved, the first ones saved afterwards. Neither ever changes.
async fn own_details(
    tx: &DatabaseTransaction,
    registration_id: &Uuid,
    detail_id: Option<Uuid>,
) -> Result<Option<Value>, DocumentError> {
    if let Some(id) = detail_id {
        return Ok(gst_details::details_by_id(tx, &id).await?);
    }
    let first = tx
        .query_one(stmt(
            "SELECT detail_id::text AS id FROM tax_registration_details \
             WHERE registration_id = $1::uuid AND revision = 1",
            vec![registration_id.to_string().into()],
        ))
        .await
        .map_err(DocumentError::storage)?;
    let Some(row) = first else { return Ok(None) };
    let id: Uuid = row
        .try_get::<String>("", "id")
        .map_err(DocumentError::storage)?
        .parse()
        .map_err(|_| DocumentError::dependency("detail_id_decode"))?;
    Ok(gst_details::details_by_id(tx, &id).await?)
}

fn own_party(gstin: Option<String>, details: Option<&Value>) -> Party {
    let Some(d) = details else {
        return Party {
            gstin,
            ..Party::default()
        };
    };
    Party {
        gstin,
        legal_name: text(d, "legal_name").unwrap_or_default(),
        trade_name: text(d, "trade_name"),
        address1: text(d, "address1"),
        address2: text(d, "address2"),
        place: text(d, "place"),
        pincode: text(d, "pincode"),
        state_code: text(d, "state_code"),
        phone: text(d, "phone"),
        email: text(d, "email"),
    }
}

/// The counterparty from the frozen snapshot: its billing address, else the
/// registered one, else the one goods are sent to.
fn counterparty(snapshot: &Value, gstin: Option<String>) -> Party {
    let addresses = snapshot
        .get("addresses")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    let address = ["BILLING", "REGISTERED", "SHIPPING"]
        .iter()
        .find_map(|kind| {
            addresses
                .iter()
                .find(|a| a.get("kind").and_then(Value::as_str) == Some(*kind))
        });
    let of = |key: &str| address.and_then(|a| text(a, key));
    let state_code = of("region")
        .and_then(|r| state_code_for_region(&r).map(str::to_string))
        .or_else(|| {
            gstin
                .as_deref()
                .and_then(gstin_parts)
                .map(|(state, _)| state.to_string())
        });
    Party {
        legal_name: text(snapshot, "name").unwrap_or_default(),
        trade_name: None,
        address1: of("line1"),
        address2: of("line2"),
        place: of("city"),
        pincode: of("postal_code").map(|p| p.replace(' ', "")),
        state_code,
        phone: None,
        email: None,
        gstin,
    }
}

/// The tax the document itself charges, by component name. Tax the recipient
/// assessed on itself is on no document.
fn component(taxes: &[&LineTax], name: &str) -> Result<(Decimal, Decimal), DocumentError> {
    let mut total = (Decimal::ZERO, Decimal::ZERO);
    for t in taxes
        .iter()
        .filter(|t| t.component_name == name && t.charge_basis == "SUPPLIER")
    {
        total.0 += t.tax_amount;
        total.1 += Decimal::from_str(t.rate.trim())
            .map_err(|_| DocumentError::dependency("tax_rate_decode"))?;
    }
    Ok(total)
}

fn lines_of(
    snapshot: &Value,
    facts: &Value,
    taxes: &[LineTax],
) -> Result<Vec<Line>, DocumentError> {
    let mut by_line: HashMap<String, Vec<&LineTax>> = HashMap::new();
    for t in taxes {
        by_line.entry(t.line_id.to_string()).or_default().push(t);
    }
    let known: HashMap<&str, &Value> = facts
        .get("line_facts")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|f| Some((f.get("line_id")?.as_str()?, f)))
        .collect();
    snapshot
        .get("lines")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|l| {
            let id = l.get("line_id").and_then(Value::as_str).unwrap_or_default();
            let fact = known.get(id).copied();
            let of = |key: &str| fact.and_then(|f| text(f, key));
            let none = Vec::new();
            let taxes = by_line.get(id).unwrap_or(&none);
            let (cgst, cgst_rate) = component(taxes, "CGST")?;
            let (sgst, sgst_rate) = component(taxes, "SGST")?;
            let (igst, igst_rate) = component(taxes, "IGST")?;
            Ok(Line {
                ordinal: l
                    .get("ordinal")
                    .and_then(Value::as_i64)
                    .and_then(|v| i32::try_from(v).ok())
                    .ok_or_else(|| DocumentError::dependency("snapshot_ordinal_decode"))?,
                description: text(l, "description").unwrap_or_default(),
                is_service: fact
                    .and_then(|f| f.get("is_service"))
                    .and_then(Value::as_bool),
                hsn_sac: of("hsn_sac"),
                uqc: of("uqc"),
                quantity: amount(l, "quantity")?,
                unit_price: amount(l, "unit_price")?,
                extended: amount(l, "extended")?,
                inclusive: l.get("tax_mode").and_then(Value::as_str) == Some("INCLUSIVE"),
                net: amount(l, "net_amount")?,
                cgst,
                sgst,
                igst,
                cgst_rate,
                sgst_rate,
                igst_rate,
            })
        })
        .collect()
}

/// The supplier's own number of a bill, when it was registered with one: that is
/// the number that travels with the goods.
async fn supplier_number(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    header_id: &Uuid,
) -> Result<Option<String>, DocumentError> {
    let row = tx
        .query_one(stmt(
            "SELECT vendor_reference FROM ap_bills \
             WHERE entity_id = $1::uuid AND header_id = $2::uuid LIMIT 1",
            vec![entity_id.to_string().into(), header_id.to_string().into()],
        ))
        .await
        .map_err(DocumentError::storage)?;
    row.map(|r| r.try_get::<String>("", "vendor_reference"))
        .transpose()
        .map_err(DocumentError::storage)
}

/// The e-way bill threshold of the pack version a registration is pinned to.
async fn threshold_of(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    registration_id: &Uuid,
) -> Result<Option<Decimal>, DocumentError> {
    let row = tx
        .query_one(stmt(
            "SELECT pack_id, pack_version, jurisdiction FROM tenant_tax_registrations \
             WHERE id = $1::uuid",
            vec![registration_id.to_string().into()],
        ))
        .await
        .map_err(DocumentError::storage)?
        .ok_or_else(|| DocumentError::dependency("registration_missing"))?;
    let column = |col: &str| {
        row.try_get::<String>("", col)
            .map_err(DocumentError::storage)
    };
    let pack = store::load_pinned_tx(
        tx,
        Some(*entity_id),
        &column("pack_id")?,
        &column("jurisdiction")?,
        &column("pack_version")?,
    )
    .await
    .map_err(CommandError::from)?
    .ok_or_else(|| DocumentError::dependency("pinned_pack_missing"))?;
    pack.ewaybill_threshold
        .map(|t| Decimal::from_str(t.amount.trim()))
        .transpose()
        .map_err(|_| DocumentError::dependency("ewaybill_threshold_decode"))
}

/// One issued document, or why it cannot be exported at all.
async fn document(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    header_id: &Uuid,
) -> Result<Result<Document, (String, Issue)>, DocumentError> {
    let header: DocumentHeader = rows::get_header(tx, entity_id, header_id)
        .await?
        .ok_or_else(|| DocumentError::not_found("document", header_id))?;
    let mut number = header.document_number.clone().unwrap_or_default();
    if header.status != DocumentStatus::Issued {
        let issue = match header.status {
            DocumentStatus::Void => Issue::new(
                "cancelled",
                "The document was cancelled, so there is nothing to export. If its file was \
                 uploaded before, cancel it on the portal too.",
            ),
            _ => Issue::new("not_issued", "The document has not been issued."),
        };
        return Ok(Err((number, issue)));
    }
    let Some(facts) = gst_facts::read(tx, entity_id, header_id).await? else {
        return Ok(Err((
            number,
            Issue::new(
                "no_gst_facts",
                "The document was issued before its GST details were kept, or without GST.",
            ),
        )));
    };
    if header.kind == DocumentKind::Bill {
        if let Some(theirs) = supplier_number(tx, entity_id, header_id).await? {
            number = theirs;
        }
    }
    let registration_id: Uuid = text(&facts, "registration_id")
        .and_then(|v| v.parse().ok())
        .ok_or_else(|| DocumentError::dependency("facts_registration_decode"))?;
    let detail_id = text(&facts, "seller_detail_id").and_then(|v| v.parse().ok());
    let details = own_details(tx, &registration_id, detail_id).await?;
    let snapshot = snapshot_of(tx, header_id).await?;
    let taxes = rows::list_line_taxes(tx, header_id).await?;
    let collection = withholding::read(tx, entity_id, header_id).await?;
    let collected = if text(&collection, "direction").as_deref() == Some("COLLECT") {
        amount(&collection, "amount")?
    } else {
        Decimal::ZERO
    };
    let ewaybill_threshold = threshold_of(tx, entity_id, &registration_id).await?;
    let original = match header.original_header_id {
        Some(id) => rows::get_header(tx, entity_id, &id).await?.and_then(|o| {
            let on = o.issue_date.or(o.accounting_date)?;
            Some((o.document_number?, on.to_db_string()))
        }),
        None => None,
    };
    let empty = json!({});
    Ok(Ok(Document {
        kind: header.kind,
        number,
        date: header
            .issue_date
            .or(header.accounting_date)
            .map(|d| d.to_db_string())
            .unwrap_or_default(),
        supply_type: text(&facts, "supply_type").unwrap_or_default(),
        title: text(&facts, "document_title").unwrap_or_default(),
        place_of_supply: text(&facts, "place_of_supply"),
        reverse_charge: facts
            .get("reverse_charge")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        own: own_party(text(&facts, "seller_gstin"), details.as_ref()),
        counterparty: counterparty(
            facts.get("counterparty_snapshot").unwrap_or(&empty),
            text(&facts, "counterparty_gstin"),
        ),
        lines: lines_of(&snapshot, &facts, &taxes)?,
        collected,
        gross_total: header.gross_total,
        in_rupees: header.currency == "INR",
        original,
        ewaybill_threshold,
    }))
}

/// A finished file: its text and digest. The text is what a person saves; it
/// is never parsed on the way, so its numbers stay exact.
fn file(version: &str, payload: &J) -> Value {
    let text = payload.write();
    json!({
        "schema_version": version,
        "digest": sha256_hex(&text),
        "payload": text,
    })
}

/// The e-invoice of one document, or its number and what stops it.
async fn built_einvoice(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    header_id: &Uuid,
) -> Result<Result<J, (String, Vec<Issue>)>, DocumentError> {
    Ok(match document(tx, entity_id, header_id).await? {
        Ok(doc) => einvoice::build(&doc).map_err(|issues| (doc.number.clone(), issues)),
        Err((number, issue)) => Err((number, vec![issue])),
    })
}

/// The answer for one document. The portal's file is a list, also of one.
fn einvoice_answer(header_id: &Uuid, built: Result<J, (String, Vec<Issue>)>) -> Value {
    match built {
        Ok(payload) => {
            let mut out = file(einvoice::SCHEMA_VERSION, &J::Arr(vec![payload]));
            out["header_id"] = json!(header_id.to_string());
            out["issues"] = json!([]);
            out
        }
        Err((number, issues)) => json!({
            "header_id": header_id.to_string(),
            "number": number,
            "schema_version": einvoice::SCHEMA_VERSION,
            "payload": null,
            "issues": issues,
        }),
    }
}

/// The e-invoice file of one document, or the problems that stop it
/// (requirement 12).
pub async fn einvoice(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    header_id: &Uuid,
) -> Result<Value, DocumentError> {
    let built = built_einvoice(tx, entity_id, header_id).await?;
    Ok(einvoice_answer(header_id, built))
}

fn check_batch(header_ids: &[Uuid]) -> Result<(), DocumentError> {
    if header_ids.is_empty() || header_ids.len() > BATCH_MAX {
        return Err(DocumentError::forbidden(format!(
            "choose_1_to_{BATCH_MAX}_documents"
        )));
    }
    Ok(())
}

/// The e-invoices of several documents: what each gives or lacks, and one file
/// of all that can be exported, which is what the portal's bulk upload takes.
pub async fn einvoice_batch(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    header_ids: &[Uuid],
) -> Result<Value, DocumentError> {
    check_batch(header_ids)?;
    let mut documents = Vec::with_capacity(header_ids.len());
    let mut payloads = Vec::new();
    for id in header_ids {
        let built = built_einvoice(tx, entity_id, id).await?;
        payloads.extend(built.as_ref().ok().cloned());
        documents.push(einvoice_answer(id, built));
    }
    let mut out = if payloads.is_empty() {
        json!({ "schema_version": einvoice::SCHEMA_VERSION, "payload": null })
    } else {
        file(einvoice::SCHEMA_VERSION, &J::Arr(payloads))
    };
    out["documents"] = json!(documents);
    Ok(out)
}

/// One e-way bill file for the chosen documents, or what stops it
/// (requirement 13).
pub async fn ewaybill(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    header_ids: &[Uuid],
    transport: &ewaybill::Transport,
) -> Result<Value, DocumentError> {
    check_batch(header_ids)?;
    let mut documents = Vec::with_capacity(header_ids.len());
    let mut refused = Vec::new();
    for id in header_ids {
        match document(tx, entity_id, id).await? {
            Ok(doc) => documents.push(doc),
            Err((number, issue)) => refused.push(ewaybill::Refused {
                number,
                issues: vec![issue],
            }),
        }
    }
    let consignments: Vec<Value> = documents
        .iter()
        .map(|d| {
            json!({
                "number": d.number,
                "value": format_money(&ewaybill::consignment_value(d)),
                // Null while the pinned pack states no threshold.
                "below_threshold": ewaybill::below_threshold(d),
            })
        })
        .collect();
    let mut out = match ewaybill::build(&documents, transport) {
        Ok(payload) if refused.is_empty() => {
            let mut out = file(ewaybill::SCHEMA_VERSION, &payload);
            out["refused"] = json!([]);
            out
        }
        built => {
            refused.extend(built.err().unwrap_or_default());
            json!({
                "schema_version": ewaybill::SCHEMA_VERSION,
                "payload": null,
                "refused": refused,
            })
        }
    };
    out["consignments"] = json!(consignments);
    Ok(out)
}

/// The header ids of a request body.
pub fn header_ids(body: &Value) -> Result<Vec<Uuid>, CommandError> {
    let bad = || CommandError::forbidden("header_ids_invalid");
    body.get("header_ids")
        .and_then(Value::as_array)
        .ok_or_else(bad)?
        .iter()
        .map(|v| v.as_str().and_then(|s| s.parse().ok()).ok_or_else(bad))
        .collect()
}
