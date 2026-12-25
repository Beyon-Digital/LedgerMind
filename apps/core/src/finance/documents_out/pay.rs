//! What a customer still owes on an invoice, and how to pay it. Bank details
//! and a UPI payload only: no provider is connected and nothing is collected.

use rust_decimal::Decimal;
use sea_orm::{DatabaseTransaction, DbErr};
use serde_json::{json, Value};
use uuid::Uuid;

use super::view::DocumentView;
use super::{id, printed, row, text};
use crate::render::format_money_printed;

/// Everything but the unreserved characters, as `%XX`.
fn escaped(raw: &str) -> String {
    raw.bytes().fold(String::new(), |mut out, b| {
        match b {
            b if b.is_ascii_alphanumeric() || b"-._~".contains(&b) => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
        out
    })
}

/// The text of a UPI QR: who to pay, how much and for what.
pub fn upi_payload(upi_id: &str, name: &str, amount: &Decimal, reference: &str) -> String {
    format!(
        "upi://pay?pa={}&pn={}&am={:.2}&cu=INR&tn={}",
        // The one character of an id that is not unreserved is its `@`.
        escaped(upi_id).replace("%40", "@"),
        escaped(name),
        printed::round(amount),
        escaped(reference),
    )
}

/// `{state, amount_due, bank, upi_id, upi_payload}` for an invoice, else null.
/// Once nothing is owed there is nothing to pay to.
pub async fn request(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    header_id: &Uuid,
    view: &DocumentView,
) -> Result<Value, DbErr> {
    let item = row(
        tx,
        "SELECT lifecycle, open_amount::text AS open_amount FROM ar_open_items \
         WHERE entity_id = $1::uuid AND origin_header_id = $2::uuid",
        vec![id(entity_id), id(header_id)],
    )
    .await?;
    let Some(item) = item else {
        return Ok(Value::Null);
    };
    let owed: Decimal = text(&item, "open_amount")
        .and_then(|a| a.parse().ok())
        .unwrap_or_default();
    if item["lifecycle"] != json!("OPEN") || printed::round(&owed).is_zero() {
        return Ok(
            json!({ "state": "SETTLED", "amount_due": null, "bank": null,
                          "upi_id": null, "upi_payload": null }),
        );
    }
    Ok(json!({
        "state": "OPEN",
        "amount_due": format_money_printed(&owed, &view.currency),
        "bank": view.bank,
        "upi_id": view.upi_id,
        "upi_payload": view.upi_id.as_ref().map(|upi| {
            upi_payload(upi, &view.seller.name, &owed, &view.number)
        }),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_upi_payload_cannot_be_bent_by_a_name_or_number() {
        let payload = upi_payload(
            "aster@okhdfc",
            "Aster & Co",
            &Decimal::new(11_800_050, 4),
            "INV/7&am=1",
        );
        assert_eq!(
            payload,
            "upi://pay?pa=aster@okhdfc&pn=Aster%20%26%20Co&am=1180.01&cu=INR&tn=INV%2F7%26am%3D1"
        );
    }
}
