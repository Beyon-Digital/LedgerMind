//! Platform settings kept in `global_catalog.platform_settings` so they change
//! without a redeploy. No row means the process environment applies.
//!
//! Secrets are write-only: sealed with [`super::crypto`] (bound to their key),
//! answered only as `has_secret` and a last-four hint, and never audited. A row
//! that names an address supplies its own secret or none: the environment's
//! secret is never sent to an address that came from the database.

use std::collections::HashMap;
use std::sync::{Arc, OnceLock, RwLock};

use axum::{
    extract::{Path, State},
    Json,
};
use chrono::{DateTime, Utc};
use sea_orm::{ConnectionTrait, TransactionTrait, Value};
use serde::Deserialize;
use serde_json::{json, Map, Value as JsonValue};

use super::{
    audit,
    auth::AdminPrincipal,
    crypto::{self, SecretBox, SecretString},
    error::AdminError,
    providers, registry, sql, validate, AdminJson,
};
use crate::{db::DbRegistry, AppState};

pub const RELAY: &str = "relay";
pub const BILLING_SERVICE: &str = "billing_service";
pub const WEB_SEARCH: &str = "web_search";
pub const MAIL_GATEWAY: &str = "mail_gateway";

/// Every setting there is, and whether it takes a secret.
const KNOWN: [(&str, bool); 4] = [
    (RELAY, false),
    (BILLING_SERVICE, true),
    (WEB_SEARCH, true),
    (MAIL_GATEWAY, true),
];

/// A stored setting, its secret opened.
pub struct Setting {
    pub value: JsonValue,
    pub secret: Option<SecretString>,
    /// A secret is stored but no configured key opens it: do not fall back.
    pub unreadable: bool,
}

fn aad(key: &str) -> Vec<u8> {
    format!("setting:{key}").into_bytes()
}

fn takes_secret(key: &str) -> Result<bool, AdminError> {
    KNOWN
        .iter()
        .find(|(known, _)| *known == key)
        .map(|(_, secret)| *secret)
        .ok_or_else(|| AdminError::not_found("no such setting"))
}

fn whole(field: &str, value: &JsonValue, max: u64) -> Result<(), AdminError> {
    match value.as_u64() {
        Some(n) if (1..=max).contains(&n) => Ok(()),
        _ => Err(AdminError::invalid(format!(
            "{field} must be a whole number from 1 to {max}"
        ))),
    }
}

fn check(key: &str, value: &Map<String, JsonValue>) -> Result<(), AdminError> {
    for (field, content) in value {
        match (key, field.as_str()) {
            (RELAY, "max_tokens") => whole(field, content, 200_000)?,
            (RELAY, "rate_per_min") => whole(field, content, 10_000)?,
            (RELAY, "concurrency") => whole(field, content, 100)?,
            (RELAY, "provider_code") => {
                validate::require_code(content.as_str().unwrap_or_default())?;
            }
            (RELAY, "model_allowlist") => {
                let names = content.as_array().filter(|names| {
                    (1..=20).contains(&names.len())
                        && names.iter().all(|name| {
                            name.as_str()
                                .is_some_and(|n| !n.trim().is_empty() && n.len() <= 120)
                        })
                });
                if names.is_none() {
                    return Err(AdminError::invalid(
                        "model_allowlist must be 1 to 20 model names",
                    ));
                }
            }
            (BILLING_SERVICE | MAIL_GATEWAY, "url") => {
                providers::validate_endpoint(content.as_str().unwrap_or_default())?;
            }
            (WEB_SEARCH, "provider") => {
                if !matches!(content.as_str(), Some("brave" | "duckduckgo")) {
                    return Err(AdminError::invalid("provider must be brave or duckduckgo"));
                }
            }
            _ => return Err(AdminError::invalid(format!("unknown field {field}"))),
        }
    }
    if matches!(key, BILLING_SERVICE | MAIL_GATEWAY) && !value.contains_key("url") {
        return Err(AdminError::invalid("url is required"));
    }
    Ok(())
}

fn open(key: &str, row: &sea_orm::QueryResult) -> Result<Setting, AdminError> {
    let raw: String = sql::get(row, "value")?;
    let ciphertext: Option<Vec<u8>> = sql::get(row, "secret_ciphertext")?;
    let nonce: Option<Vec<u8>> = sql::get(row, "secret_nonce")?;
    let (secret, unreadable) = match (ciphertext, nonce) {
        (Some(ciphertext), Some(nonce)) => {
            match SecretBox::from_env()
                .and_then(|secrets| secrets.open(&aad(key), &ciphertext, &nonce))
            {
                Ok(secret) => (Some(secret), false),
                Err(_) => {
                    tracing::error!(setting = key, "the stored secret cannot be opened");
                    (None, true)
                }
            }
        }
        _ => (None, false),
    };
    Ok(Setting {
        value: serde_json::from_str(&raw)
            .map_err(|_| AdminError::Internal("a stored setting is not JSON".to_string()))?,
        secret,
        unreadable,
    })
}

/// The stored setting, or `None` when the environment applies.
pub async fn load(registry: &DbRegistry, key: &str) -> Result<Option<Setting>, AdminError> {
    let row = registry
        .catalog
        .query_one(sql::stmt(
            "SELECT value::text AS value, secret_ciphertext, secret_nonce \
             FROM global_catalog.platform_settings WHERE key = $1",
            vec![Value::from(key.to_string())],
        ))
        .await?;
    row.map(|row| open(key, &row)).transpose()
}

fn cache() -> &'static RwLock<HashMap<String, Arc<Setting>>> {
    static CACHE: OnceLock<RwLock<HashMap<String, Arc<Setting>>>> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

/// The last value read by [`refresh_cache`], for code with no database handle.
pub fn cached(key: &str) -> Option<Arc<Setting>> {
    cache().read().ok()?.get(key).cloned()
}

/// Re-read every setting; a failed read keeps what was held.
pub async fn refresh_cache(registry: &DbRegistry) {
    let mut fresh = HashMap::new();
    for (key, _) in KNOWN {
        match load(registry, key).await {
            Ok(Some(setting)) => {
                fresh.insert(key.to_string(), Arc::new(setting));
            }
            Ok(None) => {}
            Err(_) => return,
        }
    }
    if let Ok(mut held) = cache().write() {
        *held = fresh;
    }
}

/// After a master key rotation: move stored secrets onto the current key.
pub async fn reseal_with_current_key(registry: &DbRegistry) -> Result<usize, AdminError> {
    let secrets = SecretBox::from_env()?;
    let rows = registry
        .catalog
        .query_all(sql::stmt(
            "SELECT key, secret_ciphertext, secret_nonce FROM global_catalog.platform_settings \
             WHERE secret_ciphertext IS NOT NULL",
            vec![],
        ))
        .await?;
    let mut resealed = 0;
    for row in &rows {
        let key: String = sql::get(row, "key")?;
        let ciphertext: Vec<u8> = sql::get(row, "secret_ciphertext")?;
        let nonce: Vec<u8> = sql::get(row, "secret_nonce")?;
        if secrets.sealed_with_current(&aad(&key), &ciphertext, &nonce) {
            continue;
        }
        let Ok(plain) = secrets.open(&aad(&key), &ciphertext, &nonce) else {
            tracing::error!(setting = %key, "no configured key opens this secret");
            continue;
        };
        let sealed = secrets.seal(&aad(&key), plain.expose())?;
        let done = registry
            .catalog
            .execute(sql::stmt(
                "UPDATE global_catalog.platform_settings \
                 SET secret_ciphertext = $2, secret_nonce = $3 \
                 WHERE key = $1 AND secret_ciphertext = $4",
                vec![
                    Value::from(key),
                    Value::from(sealed.ciphertext),
                    Value::from(sealed.nonce),
                    Value::from(ciphertext),
                ],
            ))
            .await?;
        resealed += usize::try_from(done.rows_affected()).unwrap_or(0);
    }
    Ok(resealed)
}

async fn view<C: ConnectionTrait>(conn: &C, key: &str) -> Result<JsonValue, AdminError> {
    let row = conn
        .query_one(sql::stmt(
            "SELECT value::text AS value, secret_hint, \
             (secret_ciphertext IS NOT NULL) AS has_secret, updated_at \
             FROM global_catalog.platform_settings WHERE key = $1",
            vec![Value::from(key.to_string())],
        ))
        .await?;
    let takes = takes_secret(key)?;
    let Some(row) = row else {
        return Ok(json!({"key": key, "value": null, "takes_secret": takes,
                         "has_secret": false, "secret_hint": null, "updated_at": null}));
    };
    let raw: String = sql::get(&row, "value")?;
    let updated: DateTime<Utc> = sql::get(&row, "updated_at")?;
    Ok(json!({
        "key": key,
        "value": serde_json::from_str::<JsonValue>(&raw).unwrap_or(JsonValue::Null),
        "takes_secret": takes,
        "has_secret": sql::get::<bool>(&row, "has_secret")?,
        "secret_hint": sql::get::<Option<String>>(&row, "secret_hint")?,
        "updated_at": crate::render::format_utc_isoformat(updated),
    }))
}

/// `GET /settings`
pub async fn list(
    State(state): State<AppState>,
    _admin: AdminPrincipal,
) -> Result<Json<JsonValue>, AdminError> {
    let registry = registry(&state)?;
    let mut items = Vec::new();
    for (key, _) in KNOWN {
        items.push(view(&registry.catalog, key).await?);
    }
    Ok(Json(json!({ "items": items })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Change {
    value: Map<String, JsonValue>,
    /// A new secret; omit to keep the stored one.
    #[serde(default)]
    secret: Option<String>,
    #[serde(default)]
    clear_secret: bool,
}

/// `PUT /settings/{key}`
pub async fn put(
    State(state): State<AppState>,
    admin: AdminPrincipal,
    Path(key): Path<String>,
    AdminJson(body): AdminJson<Change>,
) -> Result<Json<JsonValue>, AdminError> {
    let registry = registry(&state)?;
    let takes = takes_secret(&key)?;
    check(&key, &body.value)?;
    let secret = body.secret.as_deref().map(str::trim);
    if (secret.is_some() || body.clear_secret) && !takes {
        return Err(AdminError::invalid("this setting has no secret"));
    }
    if secret.is_some() && body.clear_secret {
        return Err(AdminError::invalid("give a secret or clear it, not both"));
    }
    let sealed = match secret {
        Some(secret) if (4..=4096).contains(&secret.len()) => Some((
            SecretBox::from_env()?.seal(&aad(&key), secret)?,
            crypto::hint_for(secret),
        )),
        Some(_) => {
            return Err(AdminError::invalid(
                "the secret must be 4 to 4096 characters",
            ))
        }
        None => None,
    };
    let replace = sealed.is_some() || body.clear_secret;
    let (ciphertext, nonce, hint) = match sealed {
        Some((sealed, hint)) => (Some(sealed.ciphertext), Some(sealed.nonce), hint),
        None => (None, None, None),
    };
    let value = JsonValue::Object(body.value);

    let tx = registry.catalog.begin().await?;
    tx.execute(sql::stmt(
        "INSERT INTO global_catalog.platform_settings AS s \
         (key, value, secret_ciphertext, secret_nonce, secret_hint, updated_by) \
         VALUES ($1, $2::jsonb, $3, $4, $5, $6) \
         ON CONFLICT (key) DO UPDATE SET value = EXCLUDED.value, \
           secret_ciphertext = CASE WHEN $7 THEN EXCLUDED.secret_ciphertext ELSE s.secret_ciphertext END, \
           secret_nonce = CASE WHEN $7 THEN EXCLUDED.secret_nonce ELSE s.secret_nonce END, \
           secret_hint = CASE WHEN $7 THEN EXCLUDED.secret_hint ELSE s.secret_hint END, \
           updated_by = EXCLUDED.updated_by, updated_at = NOW()",
        vec![
            Value::from(key.clone()),
            Value::from(value.to_string()),
            Value::from(ciphertext),
            Value::from(nonce),
            Value::from(hint),
            Value::from(admin.subject.clone()),
            Value::from(replace),
        ],
    ))
    .await?;
    audit::record(
        &tx,
        &admin,
        "setting.update",
        "setting",
        &key,
        json!({ "value": value, "credential_changed": replace }),
    )
    .await?;
    tx.commit().await?;
    refresh_cache(registry).await;
    Ok(Json(view(&registry.catalog, &key).await?))
}

/// `DELETE /settings/{key}`: back to the environment.
pub async fn remove(
    State(state): State<AppState>,
    admin: AdminPrincipal,
    Path(key): Path<String>,
) -> Result<Json<JsonValue>, AdminError> {
    let registry = registry(&state)?;
    takes_secret(&key)?;
    let tx = registry.catalog.begin().await?;
    tx.execute(sql::stmt(
        "DELETE FROM global_catalog.platform_settings WHERE key = $1",
        vec![Value::from(key.clone())],
    ))
    .await?;
    audit::record(&tx, &admin, "setting.delete", "setting", &key, json!({})).await?;
    tx.commit().await?;
    refresh_cache(registry).await;
    Ok(Json(view(&registry.catalog, &key).await?))
}
