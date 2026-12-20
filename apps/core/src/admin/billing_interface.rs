//! The generic billing interface: how a trusted billing service tells the core
//! to add credits to an account or to set an account's entitlement. It names no
//! payment provider; all payments code lives outside this repository.
//!
//! * `POST /api/v2/billing/credit-grants`
//!   `{"account_id","amount","idempotency_key","reason"}` — adds credits once per
//!   key. The same key with the same account and amount replays (nothing is
//!   added); the same key with anything else is a 409.
//! * `PUT /api/v2/billing/entitlements/{account_id}`
//!   `{"entitlement","expires_at"?}` — sets or renews one entitlement.
//!
//! * `POST /api/v2/billing/credit-reversals`
//!   `{"account_id","amount","idempotency_key","reason"}` — removes up to
//!   `amount` credits, never more than the balance held (credits already spent
//!   stay spent), once per key. Answers what was actually removed.
//!
//! Callers are registered billing principals only: a verified token carrying
//! `billing:write` whose subject is listed (and not revoked) in
//! `global_catalog.billing_principals`. People and AI calls are refused.
//! Credits follow the ledger rules in [`crate::copilot::metering`] (exact
//! decimals, append-only, never money).

use axum::{
    extract::{FromRequestParts, Path, State},
    http::request::Parts,
    routing::{post, put},
    Json, Router,
};
use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DbErr, TransactionTrait, Value};
use serde::Deserialize;
use serde_json::{json, Value as JsonValue};
use std::str::FromStr;
use uuid::Uuid;

use super::{
    auth::{bearer, claim_scopes, dev_auth_enabled, revocation_error, scopes_grant},
    error::AdminError,
    registry, sql, validate, AdminJson,
};
use crate::{
    auth,
    copilot::metering::{self, MeteringError},
    db::DbRegistry,
    errors::AuthError,
    AppState,
};

pub const BILLING_SCOPE: &str = "billing:write";

/// One message for every authorization failure, so a response never reveals
/// whether the scope or the registration check failed.
const DENIED: &str = "billing service access required";

/// A verified, registered caller of the billing interface.
#[derive(Debug, Clone)]
pub struct BillingPrincipal {
    pub subject: Uuid,
}

fn map_metering(error: MeteringError) -> AdminError {
    match error {
        MeteringError::Invalid(message) => AdminError::Invalid(message),
        MeteringError::Db(error) => AdminError::from(error),
        MeteringError::Internal(message) => AdminError::Internal(message),
    }
}

async fn require_registered(state: &AppState, subject: Uuid) -> Result<(), AdminError> {
    let row = registry(state)?
        .catalog
        .query_one(sql::stmt(
            "SELECT 1 AS one FROM global_catalog.billing_principals \
             WHERE subject = $1::uuid AND revoked_at IS NULL",
            vec![Value::from(subject.to_string())],
        ))
        .await?;
    row.map(|_| ()).ok_or(AdminError::Forbidden(DENIED))
}

async fn authenticate(state: &AppState, token: &str) -> Result<BillingPrincipal, AdminError> {
    if state.local.is_some() {
        return Err(AdminError::Forbidden(
            "billing interface is not available in local mode",
        ));
    }
    if let Some(verifier) = state.auth_verifier.as_ref() {
        let user = verifier
            .verify(token)
            .await
            .map_err(|_| AdminError::Unauthenticated("invalid or expired token"))?;
        auth::ensure_not_revoked(registry(state)?, &user)
            .await
            .map_err(revocation_error)?;
        let subject = gate(user.has_scope(BILLING_SCOPE), user.central_identity_id())?;
        require_registered(state, subject).await?;
        return Ok(BillingPrincipal { subject });
    }
    // Local development and tests only, the same posture as the admin gate.
    if !dev_auth_enabled() {
        return Err(AdminError::Forbidden(
            "billing interface requires canonical authentication",
        ));
    }
    let secret = std::env::var(auth::JWT_SIGNING_SECRET_ENV)
        .ok()
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| AdminError::Internal("JWT_SIGNING_SECRET is not configured".to_string()))?;
    let claims = auth::resolve_claims_payload(token, &secret).map_err(|error| match error {
        AuthError::ServerMisconfiguration(detail) => AdminError::Internal(detail.to_string()),
        _ => AdminError::Unauthenticated("invalid or expired token"),
    })?;
    let sub = claims
        .get("sub")
        .and_then(JsonValue::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or(AdminError::Unauthenticated("token subject is missing"))?;
    let scopes = claim_scopes(&claims);
    let subject = gate(scopes_grant(&scopes, BILLING_SCOPE), sub)?;
    require_registered(state, subject).await?;
    Ok(BillingPrincipal { subject })
}

/// The scope must be granted and the subject must be a UUID.
fn gate(scope_granted: bool, subject: &str) -> Result<Uuid, AdminError> {
    if !scope_granted {
        return Err(AdminError::Forbidden(DENIED));
    }
    Uuid::parse_str(subject.trim()).map_err(|_| AdminError::Forbidden(DENIED))
}

impl FromRequestParts<AppState> for BillingPrincipal {
    type Rejection = AdminError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let token = bearer(parts).ok_or(AdminError::Unauthenticated("missing bearer token"))?;
        authenticate(state, &token).await
    }
}

async fn require_user<C: ConnectionTrait>(conn: &C, account: Uuid) -> Result<(), AdminError> {
    let row = conn
        .query_one(sql::stmt(
            "SELECT 1 AS one FROM global_catalog.users WHERE id = $1::uuid",
            vec![Value::from(account.to_string())],
        ))
        .await?;
    row.map(|_| ())
        .ok_or_else(|| AdminError::not_found("account not found"))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GrantBody {
    pub account_id: String,
    /// Positive decimal string.
    pub amount: String,
    pub idempotency_key: String,
    #[serde(default)]
    pub reason: String,
}

/// `POST /api/v2/billing/credit-grants`
async fn credit_grant(
    State(state): State<AppState>,
    principal: BillingPrincipal,
    AdminJson(body): AdminJson<GrantBody>,
) -> Result<Json<JsonValue>, AdminError> {
    let registry = registry(&state)?;
    let account = sql::parse_uuid(&body.account_id, "account id")?;
    let amount = metering::parse_adjustment(&body.amount).map_err(AdminError::invalid)?;
    if amount <= Decimal::ZERO {
        return Err(AdminError::invalid("amount must be greater than zero"));
    }
    let key = validate::clean_text("idempotency_key", &body.idempotency_key, 200, false)?;
    let reason = validate::clean_text("reason", &body.reason, 500, true)?;
    require_user(&registry.catalog, account).await?;
    metering::ensure_account(registry, account)
        .await
        .map_err(map_metering)?;

    let tx = registry.catalog.begin().await?;
    let inserted = tx
        .query_one(sql::stmt(
            "INSERT INTO global_catalog.credit_grant_keys \
             (idempotency_key, account_id, amount, granted_by) \
             VALUES ($1, $2::uuid, $3::numeric, $4::uuid) \
             ON CONFLICT (idempotency_key) DO NOTHING RETURNING idempotency_key",
            vec![
                Value::from(key.clone()),
                Value::from(account.to_string()),
                Value::from(amount.to_string()),
                Value::from(principal.subject.to_string()),
            ],
        ))
        .await?;
    if inserted.is_none() {
        let existing = tx
            .query_one(sql::stmt(
                "SELECT account_id::text AS account_id, amount::text AS amount \
                 FROM global_catalog.credit_grant_keys WHERE idempotency_key = $1",
                vec![Value::from(key)],
            ))
            .await?
            .ok_or_else(|| AdminError::Internal("grant key vanished".to_string()))?;
        let same_account = sql::get::<String>(&existing, "account_id")? == account.to_string();
        let same_amount = Decimal::from_str(&sql::get::<String>(&existing, "amount")?)
            .map(|stored| stored == amount)
            .unwrap_or(false);
        tx.rollback().await?;
        if !(same_account && same_amount) {
            return Err(AdminError::Conflict(
                "the idempotency key was already used for a different grant".to_string(),
            ));
        }
        let balance = metering::balance(registry, account)
            .await
            .map_err(map_metering)?;
        return Ok(Json(outcome("replayed", &balance)));
    }
    let memo = if reason.is_empty() {
        None
    } else {
        Some(reason.as_str())
    };
    let entry = metering::grant_in(&tx, account, amount, memo, &principal.subject.to_string())
        .await
        .map_err(map_metering)?;
    tx.commit().await?;
    Ok(Json(outcome("granted", &entry.balance_after)))
}

/// `POST /api/v2/billing/credit-reversals`
async fn credit_reversal(
    State(state): State<AppState>,
    principal: BillingPrincipal,
    AdminJson(body): AdminJson<GrantBody>,
) -> Result<Json<JsonValue>, AdminError> {
    let registry = registry(&state)?;
    let account = sql::parse_uuid(&body.account_id, "account id")?;
    let requested = metering::parse_adjustment(&body.amount).map_err(AdminError::invalid)?;
    if requested <= Decimal::ZERO {
        return Err(AdminError::invalid("amount must be greater than zero"));
    }
    let key = validate::clean_text("idempotency_key", &body.idempotency_key, 200, false)?;
    let reason = validate::clean_text("reason", &body.reason, 500, true)?;
    require_user(&registry.catalog, account).await?;
    metering::ensure_account(registry, account)
        .await
        .map_err(map_metering)?;

    let tx = registry.catalog.begin().await?;
    let inserted = tx
        .query_one(sql::stmt(
            "INSERT INTO global_catalog.credit_reversal_keys \
             (idempotency_key, account_id, requested, reversed_by) \
             VALUES ($1, $2::uuid, $3::numeric, $4::uuid) \
             ON CONFLICT (idempotency_key) DO NOTHING RETURNING idempotency_key",
            vec![
                Value::from(key.clone()),
                Value::from(account.to_string()),
                Value::from(requested.to_string()),
                Value::from(principal.subject.to_string()),
            ],
        ))
        .await?;
    if inserted.is_none() {
        let existing = tx
            .query_one(sql::stmt(
                "SELECT account_id::text AS account_id, requested::text AS requested, \
                 removed::text AS removed \
                 FROM global_catalog.credit_reversal_keys WHERE idempotency_key = $1",
                vec![Value::from(key)],
            ))
            .await?
            .ok_or_else(|| AdminError::Internal("reversal key vanished".to_string()))?;
        let same_account = sql::get::<String>(&existing, "account_id")? == account.to_string();
        let same_amount = Decimal::from_str(&sql::get::<String>(&existing, "requested")?)
            .map(|stored| stored == requested)
            .unwrap_or(false);
        let removed = Decimal::from_str(&sql::get::<String>(&existing, "removed")?)
            .map_err(|_| AdminError::Internal("stored reversal amount is invalid".to_string()))?;
        tx.rollback().await?;
        if !(same_account && same_amount) {
            return Err(AdminError::Conflict(
                "the idempotency key was already used for a different reversal".to_string(),
            ));
        }
        let balance = metering::balance(registry, account)
            .await
            .map_err(map_metering)?;
        return Ok(Json(reversal_outcome("replayed", &removed, &balance)));
    }
    let memo = if reason.is_empty() {
        None
    } else {
        Some(reason.as_str())
    };
    let (removed, balance) = metering::reverse_in(
        &tx,
        account,
        requested,
        memo,
        &principal.subject.to_string(),
    )
    .await
    .map_err(map_metering)?;
    tx.execute(sql::stmt(
        "UPDATE global_catalog.credit_reversal_keys SET removed = $2::numeric \
         WHERE idempotency_key = $1",
        vec![Value::from(key), Value::from(removed.to_string())],
    ))
    .await?;
    tx.commit().await?;
    let kind = if removed.is_zero() {
        "nothing_to_reverse"
    } else {
        "reversed"
    };
    Ok(Json(reversal_outcome(kind, &removed, &balance)))
}

fn reversal_outcome(kind: &str, removed: &Decimal, balance: &Decimal) -> JsonValue {
    json!({
        "outcome": kind,
        "removed": metering::format_credits(removed),
        "balance": metering::format_credits(balance),
        "unit": metering::UNIT,
    })
}

fn outcome(kind: &str, balance: &Decimal) -> JsonValue {
    json!({
        "outcome": kind,
        "balance": metering::format_credits(balance),
        "unit": metering::UNIT,
    })
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EntitlementBody {
    pub entitlement: String,
    #[serde(default)]
    pub expires_at: Option<String>,
}

fn clean_entitlement(raw: &str) -> Result<String, AdminError> {
    let name = raw.trim();
    let valid = !name.is_empty()
        && name.len() <= 64
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
    if valid {
        Ok(name.to_string())
    } else {
        Err(AdminError::invalid(
            "entitlement must be 1-64 characters: lowercase letters, digits and underscores",
        ))
    }
}

/// `PUT /api/v2/billing/entitlements/{account_id}`
async fn set_entitlement(
    State(state): State<AppState>,
    principal: BillingPrincipal,
    Path(account_id): Path<String>,
    AdminJson(body): AdminJson<EntitlementBody>,
) -> Result<Json<JsonValue>, AdminError> {
    let registry = registry(&state)?;
    let account = sql::parse_uuid(&account_id, "account id")?;
    let entitlement = clean_entitlement(&body.entitlement)?;
    let expires_at: Option<DateTime<Utc>> = match body.expires_at.as_deref() {
        None => None,
        Some(raw) => Some(
            DateTime::parse_from_rfc3339(raw.trim())
                .map_err(|_| AdminError::invalid("expires_at must be an RFC 3339 time"))?
                .with_timezone(&Utc),
        ),
    };
    require_user(&registry.catalog, account).await?;
    registry
        .catalog
        .execute(sql::stmt(
            "INSERT INTO global_catalog.account_entitlements \
             (account_id, entitlement, granted_by, expires_at) \
             VALUES ($1::uuid, $2, $3::uuid, $4::timestamptz) \
             ON CONFLICT (account_id, entitlement) DO UPDATE SET \
             granted_by = EXCLUDED.granted_by, granted_at = NOW(), \
             expires_at = EXCLUDED.expires_at",
            vec![
                Value::from(account.to_string()),
                Value::from(entitlement.clone()),
                Value::from(principal.subject.to_string()),
                Value::from(expires_at),
            ],
        ))
        .await?;
    Ok(Json(json!({
        "account_id": account.to_string(),
        "entitlement": entitlement,
        "expires_at": expires_at.map(crate::render::format_utc_isoformat),
    })))
}

/// Does the account hold `name` right now (present and not expired)?
pub async fn has_entitlement(
    registry: &DbRegistry,
    account: Uuid,
    name: &str,
) -> Result<bool, DbErr> {
    let row = registry
        .catalog
        .query_one(sql::stmt(
            "SELECT 1 AS one FROM global_catalog.account_entitlements \
             WHERE account_id = $1::uuid AND entitlement = $2 \
             AND (expires_at IS NULL OR expires_at > NOW())",
            vec![
                Value::from(account.to_string()),
                Value::from(name.to_string()),
            ],
        ))
        .await?;
    Ok(row.is_some())
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v2/billing/credit-grants", post(credit_grant))
        .route("/api/v2/billing/credit-reversals", post(credit_reversal))
        .route(
            "/api/v2/billing/entitlements/{account_id}",
            put(set_entitlement),
        )
}
