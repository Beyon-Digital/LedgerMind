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
    providers,
    reason::{self, noted, OptionalReason},
    registry, sql, validate, AdminJson,
};
use crate::{ai_records, copilot::metering, db::DbRegistry, AppState};

pub const RELAY: &str = "relay";
pub const BILLING_SERVICE: &str = "billing_service";
pub const WEB_SEARCH: &str = "web_search";
pub const MAIL_GATEWAY: &str = "mail_gateway";
/// AI credit settings: `signup_grant` and `min_reserve` (decimal strings) and
/// `enforce` (true or false). Each field set here wins over its environment
/// variable (`AI_CREDITS_SIGNUP_GRANT`, `AI_CREDITS_MIN_RESERVE`,
/// `AI_CREDITS_ENFORCE`); a field left out keeps the environment's value.
pub const CREDITS: &str = "credits";

/// Whether AI calls are recorded and for how long: `mode` (`required`,
/// `when_possible` or `off`), `retention_days` and `min_retention_days`, the
/// shortest period a workspace may choose. See [`crate::ai_records`].
pub const AI_RECORDS: &str = "ai_records";
/// Content checks of AI calls. It has routes of its own
/// ([`super::moderation`]) and is not in the list below.
pub const MODERATION: &str = "moderation";

/// Every setting there is, and whether it takes a secret.
const KNOWN: [(&str, bool); 6] = [
    (RELAY, false),
    (BILLING_SERVICE, true),
    (WEB_SEARCH, true),
    (MAIL_GATEWAY, true),
    (CREDITS, false),
    (AI_RECORDS, false),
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
            (RELAY, "model_map") => check_model_map(content)?,
            (CREDITS, "signup_grant" | "min_reserve") => {
                // A decimal string only: a JSON number could carry a float.
                let raw = content.as_str().ok_or_else(|| {
                    AdminError::invalid(format!("{field} must be a decimal string such as \"100\""))
                })?;
                metering::parse_credit_amount(field, raw).map_err(AdminError::invalid)?;
            }
            (AI_RECORDS, "mode") => {
                if content.as_str().and_then(ai_records::Mode::parse).is_none() {
                    return Err(AdminError::invalid(
                        "mode must be required, when_possible or off",
                    ));
                }
            }
            (AI_RECORDS, "retention_days" | "min_retention_days") => {
                whole(
                    field,
                    content,
                    ai_records::MAX_RETENTION_DAYS.unsigned_abs(),
                )?;
            }
            (CREDITS, "enforce") => {
                if !content.is_boolean() {
                    return Err(AdminError::invalid("enforce must be true or false"));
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
    if key == AI_RECORDS {
        let days = |field: &str, default: i64| {
            value
                .get(field)
                .and_then(JsonValue::as_i64)
                .unwrap_or(default)
        };
        let kept = days("retention_days", ai_records::DEFAULT_RETENTION_DAYS);
        let least = days("min_retention_days", ai_records::DEFAULT_MIN_RETENTION_DAYS);
        if kept < least {
            return Err(AdminError::invalid(format!(
                "retention_days ({kept}) must not be below min_retention_days ({least})"
            )));
        }
    }
    if matches!(key, BILLING_SERVICE | MAIL_GATEWAY) && !value.contains_key("url") {
        return Err(AdminError::invalid("url is required"));
    }
    Ok(())
}

/// The relay's `model_map`: allowed name to the upstream model it runs on.
fn check_model_map(content: &JsonValue) -> Result<(), AdminError> {
    let usable = |text: &str| {
        !text.is_empty()
            && text.chars().count() <= 127
            && !text.chars().any(|c| c.is_whitespace() || c.is_control())
    };
    let ok = content.as_object().is_some_and(|map| {
        map.len() <= 20
            && map
                .iter()
                .all(|(name, model)| usable(name) && model.as_str().is_some_and(usable))
    });
    if ok {
        Ok(())
    } else {
        Err(AdminError::invalid(
            "model_map must map at most 20 model names to upstream model ids",
        ))
    }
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
    for key in KNOWN.iter().map(|(key, _)| *key).chain([MODERATION]) {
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
        let mut view = json!({"key": key, "value": null, "takes_secret": takes,
                              "has_secret": false, "secret_hint": null, "updated_at": null,
                              "environment_set": in_environment(key)});
        add_effective(key, &mut view);
        return Ok(view);
    };
    let raw: String = sql::get(&row, "value")?;
    let updated: DateTime<Utc> = sql::get(&row, "updated_at")?;
    let mut view = json!({
        "key": key,
        "value": serde_json::from_str::<JsonValue>(&raw).unwrap_or(JsonValue::Null),
        "takes_secret": takes,
        "has_secret": sql::get::<bool>(&row, "has_secret")?,
        "secret_hint": sql::get::<Option<String>>(&row, "secret_hint")?,
        "updated_at": crate::render::format_utc_isoformat(updated),
        "environment_set": in_environment(key),
    });
    add_effective(key, &mut view);
    Ok(view)
}

/// Whether this process's environment supplies anything for the setting: what
/// applies while nothing is stored. A yes or no, never the value.
fn in_environment(key: &str) -> bool {
    let names: &[&str] = match key {
        RELAY => &[
            "RELAY_PROVIDER_CODE",
            "RELAY_MODEL_ALLOWLIST",
            "RELAY_UPSTREAM_BASE_URL",
            "RELAY_UPSTREAM_API_KEY",
            "RELAY_UPSTREAM_MODEL",
            "RELAY_MAX_TOKENS",
            "RELAY_RATE_PER_MIN",
            "RELAY_CONCURRENCY",
        ],
        BILLING_SERVICE => &["BILLING_SERVICE_URL"],
        WEB_SEARCH => &["WEB_SEARCH_PROVIDER", "BRAVE_SEARCH_API_KEY"],
        MAIL_GATEWAY => &["MAIL_GATEWAY_URL"],
        CREDITS => &[
            metering::SIGNUP_GRANT_ENV,
            metering::ENFORCE_ENV,
            metering::MIN_RESERVE_ENV,
        ],
        _ => &[],
    };
    names
        .iter()
        .any(|name| std::env::var(name).is_ok_and(|value| !value.trim().is_empty()))
}

/// The credit settings as they apply (stored value, else environment, else
/// default), so a console can show what is in force when a field is not set.
fn add_effective(key: &str, view: &mut JsonValue) {
    let stored = view.get("value").filter(|value| value.is_object()).cloned();
    if key == AI_RECORDS {
        let choice = ai_records::choice_from(stored.as_ref());
        let policy = ai_records::policy(choice.mode, ai_records::key_state());
        view["effective"] = json!({
            "recording": policy.as_str(),
            "retention_days": choice.retention_days,
            "min_retention_days": choice.min_retention_days,
        });
        return;
    }
    if key != CREDITS {
        return;
    }
    let effective =
        metering::resolve_credit_settings(stored.as_ref(), &metering::CreditEnv::read());
    view["effective"] = json!({
        "signup_grant": metering::format_credits(&effective.signup_grant),
        "enforce": effective.enforce,
        "min_reserve": metering::format_credits(&effective.min_reserve),
    });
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
    // Without a usable key no secret can be stored or read.
    let secrets_key = json!({
        "set": std::env::var(crypto::SECRETS_KEY_ENV).is_ok_and(|v| !v.trim().is_empty()),
        "usable": SecretBox::from_env().is_ok(),
    });
    Ok(Json(json!({ "items": items, "secrets_key": secrets_key })))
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
    /// Why, for the audit log.
    #[serde(default)]
    reason: Option<String>,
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
    let reason = reason::clean(body.reason.as_deref())?;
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
        noted(
            json!({ "value": value, "credential_changed": replace }),
            &reason,
        ),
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
    OptionalReason(reason): OptionalReason,
) -> Result<Json<JsonValue>, AdminError> {
    let registry = registry(&state)?;
    takes_secret(&key)?;
    let tx = registry.catalog.begin().await?;
    tx.execute(sql::stmt(
        "DELETE FROM global_catalog.platform_settings WHERE key = $1",
        vec![Value::from(key.clone())],
    ))
    .await?;
    audit::record(
        &tx,
        &admin,
        "setting.delete",
        "setting",
        &key,
        noted(json!({}), &reason),
    )
    .await?;
    tx.commit().await?;
    refresh_cache(registry).await;
    Ok(Json(view(&registry.catalog, &key).await?))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn verdict(key: &str, value: JsonValue) -> bool {
        check(key, value.as_object().unwrap()).is_ok()
    }

    #[test]
    fn credit_settings_take_decimal_strings_and_a_real_boolean() {
        assert!(verdict(
            CREDITS,
            json!({"signup_grant": "250.5", "min_reserve": "0", "enforce": false})
        ));
        assert!(verdict(CREDITS, json!({})));
        for bad in [
            json!({"signup_grant": 100}),
            json!({"signup_grant": "-1"}),
            json!({"signup_grant": "1e3"}),
            json!({"min_reserve": "0.0000001"}),
            json!({"min_reserve": "999999999999999"}),
            json!({"enforce": "off"}),
            json!({"unknown": 1}),
        ] {
            assert!(!verdict(CREDITS, bad.clone()), "{bad}");
        }
        assert!(matches!(takes_secret(CREDITS), Ok(false)));
    }

    #[test]
    fn the_relay_model_map_names_models() {
        assert!(verdict(
            RELAY,
            json!({"model_map": {"ledgermind-copilot": "gpt-5"}})
        ));
        for bad in [
            json!({"model_map": ["a"]}),
            json!({"model_map": {"a": 1}}),
            json!({"model_map": {"a": "has space"}}),
            json!({"model_map": {"": "b"}}),
        ] {
            assert!(!verdict(RELAY, bad.clone()), "{bad}");
        }
    }
}
