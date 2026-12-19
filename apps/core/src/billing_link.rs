//! `GET /api/v2/billing/checkout-link?product=<key>`: the link a person follows
//! to buy credits or a plan. The core holds no payments code; it asks the
//! configured billing service for the link.
//!
//! Contract with the billing service (`BILLING_SERVICE_URL`, optional bearer
//! `BILLING_SERVICE_TOKEN`): `POST {url}/v1/checkout-links`
//! `{"account_id": "<uuid>", "product": "<key>"}` answers `{"url": "https://..."}`.
//! Unset, the endpoint answers 503 `billing_unavailable`.

use std::collections::HashMap;
use std::time::Duration;

use axum::{
    extract::{Query, State},
    http::HeaderMap,
    routing::get,
    Json, Router,
};
use serde_json::{json, Value};

use crate::copilot::relay::{authenticate, RelayError};
use crate::AppState;

fn valid_product(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= 64
        && key
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
}

async fn checkout_link(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<Value>, RelayError> {
    let account = authenticate(&state, &headers).await?;
    let product = query.get("product").map(String::as_str).unwrap_or_default();
    if !valid_product(product) {
        return Err(RelayError::Invalid(
            "product must be 1-64 characters: lowercase letters, digits, - and _".to_string(),
        ));
    }
    let base = std::env::var("BILLING_SERVICE_URL")
        .ok()
        .map(|v| v.trim().trim_end_matches('/').to_string())
        .filter(|v| !v.is_empty())
        .ok_or(RelayError::BillingUnavailable)?;
    let mut request = reqwest::Client::new()
        .post(format!("{base}/v1/checkout-links"))
        .timeout(Duration::from_secs(15))
        .json(&json!({"account_id": account.to_string(), "product": product}));
    if let Some(token) = std::env::var("BILLING_SERVICE_TOKEN")
        .ok()
        .filter(|v| !v.trim().is_empty())
    {
        request = request.bearer_auth(token.trim());
    }
    let response = request.send().await.map_err(|_| RelayError::Upstream)?;
    if !response.status().is_success() {
        return Err(RelayError::Upstream);
    }
    let body: Value = response.json().await.map_err(|_| RelayError::Upstream)?;
    let url = body
        .get("url")
        .and_then(Value::as_str)
        .filter(|url| url.starts_with("https://") || url.starts_with("http://127.0.0.1"))
        .ok_or(RelayError::Upstream)?;
    Ok(Json(json!({"url": url})))
}

pub fn router() -> Router<AppState> {
    Router::new().route("/api/v2/billing/checkout-link", get(checkout_link))
}
