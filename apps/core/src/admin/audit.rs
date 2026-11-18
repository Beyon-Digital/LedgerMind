//! `global_catalog.admin_audit_log`: writer (same transaction as the mutation)
//! and the paged reader behind `GET /audit`.

use axum::{extract::State, Json};
use chrono::{DateTime, Utc};
use sea_orm::{ConnectionTrait, Value};
use serde_json::Value as JsonValue;
use uuid::Uuid;

use super::{
    auth::AdminPrincipal,
    error::AdminError,
    page::{self, Keyed},
    registry,
    sql::{self, SqlBuilder},
    AdminQuery,
};
use crate::AppState;

const REDACTED: &str = "[redacted]";

/// Keys whose values must never be persisted in an audit payload.
fn is_secret_key(key: &str) -> bool {
    let key = key.to_ascii_lowercase();
    matches!(
        key.as_str(),
        "api_key"
            | "apikey"
            | "secret"
            | "password"
            | "token"
            | "authorization"
            | "ciphertext"
            | "nonce"
            | "credentials"
            | "secret_ciphertext"
            | "secret_nonce"
    ) || key.ends_with("_password")
        || key.ends_with("_token")
        || key.ends_with("_api_key")
}

/// Defence in depth: handlers already build payloads without secrets, this
/// guarantees a credential-looking key can never reach the table.
pub fn redact(value: &mut JsonValue) {
    match value {
        JsonValue::Object(map) => {
            for (key, inner) in map.iter_mut() {
                if is_secret_key(key) {
                    *inner = JsonValue::String(REDACTED.to_string());
                } else {
                    redact(inner);
                }
            }
        }
        JsonValue::Array(items) => items.iter_mut().for_each(redact),
        _ => {}
    }
}

/// Insert one audit row on `conn` (pass the mutation's transaction).
pub async fn record<C: ConnectionTrait>(
    conn: &C,
    actor: &AdminPrincipal,
    action: &str,
    target_type: &str,
    target_id: &str,
    mut payload: JsonValue,
) -> Result<(), AdminError> {
    redact(&mut payload);
    conn.execute(sql::stmt(
        "INSERT INTO global_catalog.admin_audit_log \
         (id, actor_id, action, target_type, target_id, payload) \
         VALUES ($1::uuid, $2, $3, $4, $5, $6::jsonb)",
        vec![
            Value::from(Uuid::new_v4().to_string()),
            Value::from(actor.subject.clone()),
            Value::from(action.to_string()),
            Value::from(target_type.to_string()),
            Value::from(target_id.to_string()),
            Value::from(payload.to_string()),
        ],
    ))
    .await?;
    Ok(())
}

/// `GET /audit?actor=&action=&limit=&cursor=`
pub async fn list(
    State(state): State<AppState>,
    _admin: AdminPrincipal,
    AdminQuery(query): AdminQuery,
) -> Result<Json<JsonValue>, AdminError> {
    let registry = registry(&state)?;
    let page = page::parse_page(query.get("limit"), query.get("cursor"))?;
    let mut builder = SqlBuilder::new(
        "SELECT id::text AS id, actor_id, action, target_type, target_id, \
         payload::text AS payload, created_at \
         FROM global_catalog.admin_audit_log a",
    );
    if let Some(actor) = query.get("actor") {
        let p = builder.bind(actor.to_string());
        builder.cond(format!("a.actor_id = {p}"));
    }
    if let Some(action) = query.get("action") {
        let p = builder.bind(action.to_string());
        builder.cond(format!("a.action = {p}"));
    }
    builder.after("a.created_at", "a.id", page.after.as_ref());
    let statement = builder.finish(&format!(
        "ORDER BY a.created_at DESC, a.id DESC LIMIT {}",
        page.limit + 1
    ));
    let rows = registry.catalog.query_all(statement).await?;
    let mut keyed = Vec::with_capacity(rows.len());
    for row in &rows {
        let at: DateTime<Utc> = sql::get(row, "created_at")?;
        let id = sql::uuid_col(row, "id")?;
        let payload_text: String = sql::get(row, "payload")?;
        let payload: JsonValue =
            serde_json::from_str(&payload_text).unwrap_or_else(|_| serde_json::json!({}));
        keyed.push(Keyed {
            at,
            id,
            json: serde_json::json!({
                "id": id.to_string(),
                "actor_id": sql::get::<String>(row, "actor_id")?,
                "action": sql::get::<String>(row, "action")?,
                "target_type": sql::get::<String>(row, "target_type")?,
                "target_id": sql::get::<String>(row, "target_id")?,
                "payload": payload,
                "created_at": crate::render::format_utc_isoformat(at),
            }),
        });
    }
    let (items, next) = page::finish(keyed, page.limit);
    Ok(Json(page::envelope(items, next)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn redact_masks_credential_keys_at_any_depth() {
        let mut payload = json!({
            "reason": "abuse",
            "api_key": "sk-live-123",
            "nested": {"Password": "p", "client_token": "t", "keep": 1},
            "list": [{"secret": "s", "ok": true}],
            "key_updated": true,
            "secret_hint": "1234",
        });
        redact(&mut payload);
        assert_eq!(payload["api_key"], REDACTED);
        assert_eq!(payload["nested"]["Password"], REDACTED);
        assert_eq!(payload["nested"]["client_token"], REDACTED);
        assert_eq!(payload["list"][0]["secret"], REDACTED);
        assert_eq!(payload["nested"]["keep"], 1);
        assert_eq!(payload["reason"], "abuse");
        assert_eq!(payload["key_updated"], true);
        assert_eq!(payload["secret_hint"], "1234");
        assert!(!payload.to_string().contains("sk-live-123"));
    }
}
