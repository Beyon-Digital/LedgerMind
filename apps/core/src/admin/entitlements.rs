//! What a plan carries, and what an account really has.
//!
//! An entitlement is a flag or a limit from the list below. Core holds no price
//! for one and names no payment provider: the billing interface sets an
//! account's own entitlements ([`super::billing_interface`]), and an operator
//! says here what each plan carries.
//!
//! An account has a plan's entitlements when it owns a workspace whose
//! subscription to that plan is not cancelled. [`account_has`] (the check core
//! acts on) and `GET /accounts/{id}/entitlements` read the same rows, so the
//! console shows what the check will answer.

use std::collections::BTreeMap;

use axum::{
    extract::{Path, State},
    Json,
};
use sea_orm::{ConnectionTrait, DbErr, TransactionTrait, Value};
use serde::Deserialize;
use serde_json::{json, Value as JsonValue};
use uuid::Uuid;

use super::{
    audit, auth::AdminPrincipal, error::AdminError, registry, sql, users, validate, AdminJson,
};
use crate::{copilot::metering, db::DbRegistry, AppState};

pub const CODE_UNKNOWN: &str = "UNKNOWN_ENTITLEMENT";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// The account has it or not.
    Flag,
    /// A whole number, at least 1.
    Count,
    /// AI credits, an exact decimal.
    Credits,
}

pub struct Entitlement {
    pub key: &'static str,
    pub label: &'static str,
    pub description: &'static str,
    pub kind: Kind,
    /// Whether anything in core acts on it yet.
    pub enforced: bool,
}

/// Every entitlement core understands.
pub const KNOWN: [Entitlement; 4] = [
    Entitlement {
        key: "cloud_workspace",
        label: "Cloud workspaces",
        description: "May create hosted workspaces, where this installation asks for it.",
        kind: Kind::Flag,
        enforced: true,
    },
    Entitlement {
        key: "included_monthly_credits",
        label: "Included AI credits a month",
        description: "Recorded for billing. Nothing grants these credits automatically yet.",
        kind: Kind::Credits,
        enforced: false,
    },
    Entitlement {
        key: "seats",
        label: "Seats",
        description: "How many people the plan is for. Recorded, not limited yet.",
        kind: Kind::Count,
        enforced: false,
    },
    Entitlement {
        key: "client_workspaces",
        label: "Client workspaces",
        description: "How many clients an accounting firm may serve. Recorded, not limited yet.",
        kind: Kind::Count,
        enforced: false,
    },
];

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Item {
    pub key: String,
    pub value: JsonValue,
}

/// Why a plan's entitlements are refused; each names the key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    Unknown(String),
    Repeated(String),
    BadValue(String, &'static str),
}

/// The stored text of `value` for an entitlement of `kind`.
fn stored(kind: Kind, value: &JsonValue) -> Result<String, &'static str> {
    match kind {
        Kind::Flag => match value {
            JsonValue::Bool(true) => Ok("true".to_string()),
            _ => Err("must be true; leave it out when the plan does not carry it"),
        },
        Kind::Count => value
            .as_str()
            .filter(|raw| !raw.starts_with('0') && raw.bytes().all(|b| b.is_ascii_digit()))
            .and_then(|raw| raw.parse::<u32>().ok())
            .filter(|n| (1..=1_000_000).contains(n))
            .map(|n| n.to_string())
            .ok_or("must be a whole number as text, from \"1\" to \"1000000\""),
        Kind::Credits => value
            .as_str()
            .and_then(|raw| metering::parse_credit_amount("value", raw).ok())
            .filter(|amount| !amount.is_zero())
            .map(|amount| amount.normalize().to_string())
            .ok_or("must be a decimal as text, greater than 0, such as \"500\""),
    }
}

/// The value as the API shows it: `true` for a flag, text for a limit.
fn shown(key: &str, text: &str) -> JsonValue {
    match KNOWN.iter().find(|known| known.key == key) {
        Some(known) if known.kind != Kind::Flag => json!(text),
        _ => json!(true),
    }
}

/// Check a plan's whole set; the accepted values, ready to store, by key.
pub fn accept(items: &[Item]) -> Result<BTreeMap<&'static str, String>, Refusal> {
    let mut accepted = BTreeMap::new();
    for item in items {
        let known = KNOWN
            .iter()
            .find(|known| known.key == item.key)
            .ok_or_else(|| Refusal::Unknown(item.key.clone()))?;
        let text = stored(known.kind, &item.value)
            .map_err(|why| Refusal::BadValue(item.key.clone(), why))?;
        if accepted.insert(known.key, text).is_some() {
            return Err(Refusal::Repeated(item.key.clone()));
        }
    }
    Ok(accepted)
}

impl From<Refusal> for AdminError {
    fn from(refusal: Refusal) -> Self {
        match refusal {
            Refusal::Unknown(key) => AdminError::refused_invalid(
                CODE_UNKNOWN,
                format!("{key} is not an entitlement this system understands"),
                json!({ "key": key }),
            ),
            Refusal::Repeated(key) => AdminError::invalid(format!("{key} is given twice")),
            Refusal::BadValue(key, why) => AdminError::invalid(format!("{key} {why}")),
        }
    }
}

/// `GET /entitlements`
pub async fn list(_admin: AdminPrincipal) -> Json<JsonValue> {
    let items: Vec<JsonValue> = KNOWN
        .iter()
        .map(|known| {
            json!({
                "key": known.key,
                "label": known.label,
                "description": known.description,
                "kind": if known.kind == Kind::Flag { "flag" } else { "limit" },
                "enforced": known.enforced,
            })
        })
        .collect();
    Json(json!({ "items": items }))
}

async fn plan_view<C: ConnectionTrait>(conn: &C, plan: Uuid) -> Result<JsonValue, AdminError> {
    let rows = conn
        .query_all(sql::stmt(
            "SELECT entitlement, value FROM global_catalog.plan_entitlements \
             WHERE plan_id = $1::uuid ORDER BY entitlement",
            vec![Value::from(plan.to_string())],
        ))
        .await?;
    let mut items = Vec::with_capacity(rows.len());
    for row in &rows {
        let key: String = sql::get(row, "entitlement")?;
        let value: String = sql::get(row, "value")?;
        items.push(json!({ "key": key, "value": shown(&key, &value) }));
    }
    Ok(json!({ "plan_id": plan.to_string(), "items": items }))
}

async fn require_plan<C: ConnectionTrait>(conn: &C, plan: Uuid) -> Result<(), AdminError> {
    // Locked so two replacements of one plan's set take turns.
    conn.query_one(sql::stmt(
        "SELECT id::text AS id FROM global_catalog.plans WHERE id = $1::uuid FOR UPDATE",
        vec![Value::from(plan.to_string())],
    ))
    .await?
    .map(|_| ())
    .ok_or_else(|| AdminError::not_found("plan not found"))
}

/// `GET /plans/{id}/entitlements`
pub async fn plan(
    State(state): State<AppState>,
    _admin: AdminPrincipal,
    Path(id): Path<String>,
) -> Result<Json<JsonValue>, AdminError> {
    let registry = registry(&state)?;
    let plan = sql::parse_uuid(&id, "plan id")?;
    require_plan(&registry.catalog, plan).await?;
    Ok(Json(plan_view(&registry.catalog, plan).await?))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PutBody {
    items: Vec<Item>,
    reason: String,
}

/// `PUT /plans/{id}/entitlements`: replace the plan's whole set.
pub async fn put_plan(
    State(state): State<AppState>,
    admin: AdminPrincipal,
    Path(id): Path<String>,
    AdminJson(body): AdminJson<PutBody>,
) -> Result<Json<JsonValue>, AdminError> {
    let registry = registry(&state)?;
    let plan = sql::parse_uuid(&id, "plan id")?;
    let accepted = accept(&body.items)?;
    let reason = validate::require_reason(&body.reason)?;
    let tx = registry.catalog.begin().await?;
    require_plan(&tx, plan).await?;
    let before = plan_view(&tx, plan).await?;
    tx.execute(sql::stmt(
        "DELETE FROM global_catalog.plan_entitlements WHERE plan_id = $1::uuid",
        vec![Value::from(plan.to_string())],
    ))
    .await?;
    for (key, value) in &accepted {
        tx.execute(sql::stmt(
            "INSERT INTO global_catalog.plan_entitlements (plan_id, entitlement, value) \
             VALUES ($1::uuid, $2, $3)",
            vec![
                Value::from(plan.to_string()),
                Value::from(key.to_string()),
                Value::from(value.clone()),
            ],
        ))
        .await?;
    }
    let after = plan_view(&tx, plan).await?;
    audit::record(
        &tx,
        &admin,
        "plan.entitlements",
        "plan",
        &plan.to_string(),
        json!({ "items": after["items"], "previous": before["items"], "reason": reason }),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(after))
}

/// What account `$1` has now, one row per source. A plan counts through each
/// workspace the account owns; it ends with the period once it is set to be
/// cancelled then.
const HELD: &str = "SELECT ae.entitlement AS key, 'true' AS value, \
       CASE WHEN bp.subject IS NOT NULL THEN 'billing' ELSE 'grant' END AS source, \
       ae.expires_at AS expires_at, NULL::text AS plan_code, NULL::text AS tenant_id \
     FROM global_catalog.account_entitlements ae \
     LEFT JOIN global_catalog.billing_principals bp ON bp.subject = ae.granted_by \
     WHERE ae.account_id = $1::uuid AND (ae.expires_at IS NULL OR ae.expires_at > NOW()) \
     UNION ALL \
     SELECT pe.entitlement, pe.value, 'plan', \
       CASE WHEN s.cancel_at_period_end THEN s.current_period_end END, \
       p.code::text, s.tenant_id::text \
     FROM global_catalog.tenant_assignments ta \
     JOIN global_catalog.tenant_subscriptions s \
       ON s.tenant_id = ta.tenant_id AND s.status <> 'CANCELED' \
      AND NOT (s.cancel_at_period_end AND s.current_period_end <= NOW()) \
     JOIN global_catalog.plans p ON p.id = s.plan_id \
     JOIN global_catalog.plan_entitlements pe ON pe.plan_id = p.id \
     WHERE ta.user_id = $1::uuid AND ta.assigned_role::text = 'COMPANY_OWNER'";

/// `GET /accounts/{id}/entitlements`
pub async fn account(
    State(state): State<AppState>,
    _admin: AdminPrincipal,
    Path(id): Path<String>,
) -> Result<Json<JsonValue>, AdminError> {
    let registry = registry(&state)?;
    let account = sql::parse_uuid(&id, "account id")?;
    users::require_user(&registry.catalog, account).await?;
    let rows = registry
        .catalog
        .query_all(sql::stmt(
            format!("SELECT * FROM ({HELD}) held ORDER BY key, source, tenant_id"),
            vec![Value::from(account.to_string())],
        ))
        .await?;
    let mut items = Vec::with_capacity(rows.len());
    for row in &rows {
        let key: String = sql::get(row, "key")?;
        let value: String = sql::get(row, "value")?;
        items.push(json!({
            "key": key,
            "value": shown(&key, &value),
            "source": sql::get::<String>(row, "source")?,
            "expires_at": sql::opt_ts(row, "expires_at")?,
            "plan_code": sql::get::<Option<String>>(row, "plan_code")?,
            "tenant_id": sql::get::<Option<String>>(row, "tenant_id")?,
        }));
    }
    Ok(Json(json!({ "items": items })))
}

/// Does the account have `name` right now, from any source?
pub async fn account_has(registry: &DbRegistry, account: Uuid, name: &str) -> Result<bool, DbErr> {
    let row = registry
        .catalog
        .query_one(sql::stmt(
            format!("SELECT 1 AS one FROM ({HELD}) held WHERE key = $2 LIMIT 1"),
            vec![
                Value::from(account.to_string()),
                Value::from(name.to_string()),
            ],
        ))
        .await?;
    Ok(row.is_some())
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn value() -> impl Strategy<Value = JsonValue> {
        prop_oneof![
            any::<bool>().prop_map(|flag| json!(flag)),
            (0_u32..1_200_000).prop_map(|n| json!(n.to_string())),
            (0_u32..1_200_000).prop_map(|n| json!(n)),
            (0_i64..9_000_000).prop_map(|n| json!(rust_decimal::Decimal::new(n, 3).to_string())),
            "[ -~]{0,6}".prop_map(|text| json!(text)),
            Just(JsonValue::Null),
        ]
    }

    /// The rule stated apart from the code: is `value` right for `key`?
    fn fits(key: &str, value: &JsonValue) -> bool {
        let text = value.as_str();
        match key {
            "cloud_workspace" => value == &json!(true),
            "seats" | "client_workspaces" => text.is_some_and(|t| {
                t.parse::<u32>()
                    .is_ok_and(|n| (1..=1_000_000).contains(&n) && n.to_string() == t)
            }),
            _ => text.is_some_and(|t| {
                metering::parse_credit_amount("v", t).is_ok_and(|n| n > rust_decimal::Decimal::ZERO)
            }),
        }
    }

    proptest! {
        #![proptest_config(ProptestConfig { cases: 512, ..ProptestConfig::default() })]

        /// Property 15: a plan's entitlements are accepted exactly when every
        /// key is known, appears once and has a value of its kind; what is
        /// accepted reads back the same.
        /// Validates: Requirements 13.2, 13.3
        #[test]
        fn property_15_a_plan_carries_only_what_is_understood(
            picks in prop::collection::vec(
                (prop::sample::select(vec![
                    "cloud_workspace", "included_monthly_credits", "seats",
                    "client_workspaces", "free_lunch",
                ]), value()),
                0..5,
            ),
        ) {
            let items: Vec<Item> = picks
                .iter()
                .map(|(key, value)| Item { key: key.to_string(), value: value.clone() })
                .collect();
            let mut keys: Vec<&str> = picks.iter().map(|(key, _)| *key).collect();
            keys.sort_unstable();
            keys.dedup();
            let right = keys.len() == picks.len()
                && picks.iter().all(|(key, value)| *key != "free_lunch" && fits(key, value));
            let accepted = accept(&items);
            prop_assert_eq!(accepted.is_ok(), right, "{:?}", items);
            if let Ok(accepted) = accepted {
                prop_assert_eq!(accepted.len(), items.len());
                let again: Vec<Item> = accepted
                    .iter()
                    .map(|(key, text)| Item { key: key.to_string(), value: shown(key, text) })
                    .collect();
                prop_assert_eq!(accept(&again), Ok(accepted));
            }
        }
    }

    #[test]
    fn a_refusal_names_the_key() {
        let item = |key: &str, value: JsonValue| Item {
            key: key.into(),
            value,
        };
        assert_eq!(
            accept(&[item("nope", json!(true))]),
            Err(Refusal::Unknown("nope".into()))
        );
        assert_eq!(
            accept(&[item("seats", json!("5")), item("seats", json!("6"))]),
            Err(Refusal::Repeated("seats".into()))
        );
        assert!(matches!(
            accept(&[item("seats", json!(5))]),
            Err(Refusal::BadValue(key, _)) if key == "seats"
        ));
    }
}
