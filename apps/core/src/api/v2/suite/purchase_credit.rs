//! What a paid expense, a bank line or a claim's line says about the purchase, and the previews
//! of its input credit (spec `.kiro/specs/expense-credit/`). The previews take a
//! body: a person's reason does not belong in an address.

use axum::body::Bytes;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::Router;
use serde_json::{Map, Value};

use crate::api::v2::specs::{closed_object, decode_itc_override};
use crate::api::v2::wire::{self, ApiErr};
use crate::finance::commands::envelope::MAX_PAYLOAD_BYTES;
use crate::finance::commercial::documents::types::SupplierInvoice;
use crate::finance::expenses::service as expenses;
use crate::finance::expenses::types::LinePreviewSpec;
use crate::finance::quick_entry::{self, ExpensePreview, LinePreview, PurchaseFacts};
use crate::AppState;

pub static READS: &[(&str, &str, &str)] = &[
    (
        "purchases",
        "preview_expense",
        "/api/v2/finance/reads/purchases/preview_expense",
    ),
    (
        "banking",
        "preview_line",
        "/api/v2/finance/reads/banking/preview_line",
    ),
    (
        "expenses",
        "preview_claim_line",
        "/api/v2/finance/reads/expenses/preview_claim_line",
    ),
];

/// `catalog_item_id` or `hsn_sac`, and `itc_override` as a bill line takes it.
pub(crate) fn facts(v: &Value) -> Result<PurchaseFacts, ApiErr> {
    let code = wire::opt_string_field(v, "hsn_sac")?;
    Ok(PurchaseFacts {
        catalog_item_id: wire::opt_uuid_field(v, "catalog_item_id")?,
        hsn_sac: code.map(|c| c.trim().to_string()).filter(|c| !c.is_empty()),
        itc_override: decode_itc_override(v)?,
    })
}

/// The supplier's own invoice behind a claim's line: `{gstin, number, date}`,
/// all three or none.
pub(crate) fn supplier_invoice(v: &Value) -> Result<Option<SupplierInvoice>, ApiErr> {
    let Some(stated) = wire::opt_value_field(v, "supplier_invoice")? else {
        return Ok(None);
    };
    closed_object(&stated, "supplier_invoice", &["gstin", "number", "date"])?;
    let named = |e: ApiErr| e.field("supplier_invoice");
    Ok(Some(SupplierInvoice {
        gstin: wire::string_field(&stated, "gstin").map_err(named)?,
        number: wire::string_field(&stated, "number").map_err(named)?,
        date: wire::date_field(&stated, "date").map_err(named)?.naive(),
    }))
}

fn read_body(body: &Bytes) -> Result<Value, ApiErr> {
    if body.len() > MAX_PAYLOAD_BYTES {
        return Err(ApiErr::invalid_field("body", "payload_too_large:max:65536"));
    }
    serde_json::from_slice(body).map_err(|_| ApiErr::invalid_field("body", "expected_json"))
}

fn expense(v: &Value) -> Result<ExpensePreview, ApiErr> {
    Ok(ExpensePreview {
        expense_date: wire::date_field(v, "expense_date")?,
        currency: wire::string_field(v, "currency")?,
        amount: wire::money_field(v, "amount")?,
        vendor_party_id: wire::opt_uuid_field(v, "vendor_party_id")?,
        tax_code: wire::opt_string_field(v, "tax_code")?,
        purchase: facts(v)?,
    })
}

fn line(v: &Value) -> Result<LinePreview, ApiErr> {
    Ok(LinePreview {
        bank_line_id: wire::uuid_field(v, "bank_line_id")?,
        party_id: wire::opt_uuid_field(v, "party_id")?,
        tax_code: wire::opt_string_field(v, "tax_code")?,
        purchase: facts(v)?,
        accounting_date: wire::opt_date_field(v, "accounting_date")?,
    })
}

fn claim_line(v: &Value) -> Result<LinePreviewSpec, ApiErr> {
    Ok(LinePreviewSpec {
        party_id: wire::uuid_field(v, "party_id")?,
        report_date: wire::date_field(v, "report_date")?,
        currency: wire::string_field(v, "currency")?,
        amount: wire::money_field(v, "amount")?,
        tax_code: wire::opt_string_field(v, "tax_code")?,
        purchase: facts(v)?,
        supplier_invoice: supplier_invoice(v)?,
    })
}

/// `purchases/preview_expense` — what `purchases.expense.record` would make of
/// the same fields, what tax it would claim and what would go to cost, and why.
async fn preview_expense(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let spec = match read_body(&body).and_then(|v| expense(&v)) {
        Ok(spec) => spec,
        Err(refused) => return refused.into_response(),
    };
    wire::read_tx(state, headers, Map::new(), move |r, tx| {
        Box::pin(async move { Ok(quick_entry::preview_expense(tx, r.ctx, &spec).await?) })
    })
    .await
}

/// `banking/preview_line` — the same for `banking.line.categorize`.
async fn preview_line(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    let spec = match read_body(&body).and_then(|v| line(&v)) {
        Ok(spec) => spec,
        Err(refused) => return refused.into_response(),
    };
    wire::read_tx(state, headers, Map::new(), move |r, tx| {
        Box::pin(async move { Ok(quick_entry::preview_line(tx, r.ctx, &spec).await?) })
    })
    .await
}

/// `expenses/preview_claim_line` — the same for one line of
/// `expenses.claim.register`, on the claim's report date.
async fn preview_claim_line(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let spec = match read_body(&body).and_then(|v| claim_line(&v)) {
        Ok(spec) => spec,
        Err(refused) => return refused.into_response(),
    };
    wire::read_tx(state, headers, Map::new(), move |r, tx| {
        Box::pin(async move { Ok(expenses::preview_claim_line(tx, r.ctx, &spec).await?) })
    })
    .await
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/v2/finance/reads/expenses/preview_claim_line",
            post(preview_claim_line),
        )
        .route(
            "/api/v2/finance/reads/purchases/preview_expense",
            post(preview_expense),
        )
        .route(
            "/api/v2/finance/reads/banking/preview_line",
            post(preview_line),
        )
}
