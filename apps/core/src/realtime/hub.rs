//! Realtime hub — authentication, persistence ordering, and fan-out.
//!
//! Port of `finops_api.realtime.hub`. Security invariants preserved:
//! - the acting identity derives ONLY from the envelope's bearer token through
//!   the shared auth guard — never from client-supplied fields (Req 10.3);
//! - the durable record persists BEFORE any publish/delivery, and rejected
//!   messages persist nothing (Req 10.4);
//! - DM ciphertext is stored verbatim, never decrypted or logged (Req 10.5).

use sea_orm::{ConnectionTrait, DatabaseConnection, DatabaseTransaction, Statement};
use serde_json::Value as JsonValue;
use std::sync::Arc;
use uuid::Uuid;

use crate::auth::TenantContext;
use crate::db::routing::with_tenant_connection;
use crate::errors::{AuthError, HubError};
use crate::realtime::envelope::{self, ChatEnvelope};

/// Environment variable holding the Redis URL for cross-instance fan-out.
pub const REDIS_URL_ENV: &str = "REDIS_URL";
/// Default so local development needs no configuration.
pub const DEFAULT_REDIS_URL: &str = "redis://localhost:6379";

/// Deterministic DM channel key: participants sorted ascending ⇒
/// order-independent AND injective on unordered pairs (Requirement 10.6).
pub fn channel_key(user_a: &str, user_b: &str) -> String {
    let (lo, hi) = if user_a <= user_b {
        (user_a, user_b)
    } else {
        (user_b, user_a)
    };
    format!("chat:dm:{lo}:{hi}")
}

/// Bridge topic convention (Requirement 10.6).
pub fn bridge_topic(tenant_id: &str) -> String {
    format!("chat:bridge:{tenant_id}")
}

/// Authenticate an envelope's bearer token into a tenant context.
///
/// Mirrors the reference `authenticate_envelope`: any guard failure becomes
/// [`HubError::Authentication`] with the verbatim detail; BOLA violations map
/// to [`HubError::Authorization`].
pub fn authenticate_envelope(token: &str) -> Result<TenantContext, HubError> {
    let secret = std::env::var(crate::auth::JWT_SIGNING_SECRET_ENV).unwrap_or_default();
    crate::auth::resolve_tenant_context(token, &secret, None).map_err(|e| match e {
        AuthError::Forbidden(d) => HubError::Authorization(d),
        other => HubError::Authentication(match other {
            AuthError::Unauthorized(d) => d,
            AuthError::ServerMisconfiguration(d) => d,
            AuthError::Forbidden(_) => unreachable!(),
        }),
    })
}

/// Authenticate a WebSocket envelope through the canonical external issuer and
/// the catalog assignment boundary. The envelope's bridge tenant is treated as
/// a requested context, never as proof of membership.
pub async fn authenticate_external_envelope(
    verifier: &crate::auth::ExternalVerifier,
    registry: &crate::db::DbRegistry,
    token: &str,
    requested_tenant: Option<&str>,
) -> Result<TenantContext, HubError> {
    crate::auth::resolve_external_tenant_context(verifier, registry, token, requested_tenant)
        .await
        .map_err(|error| match error {
            AuthError::Forbidden(detail) => HubError::Authorization(detail),
            AuthError::Unauthorized(detail) | AuthError::ServerMisconfiguration(detail) => {
                HubError::Authentication(detail)
            }
        })
}

/// Keep the verifier type available to callers without requiring each realtime
/// module to repeat its path-qualified Arc declaration.
pub type SharedVerifier = Arc<crate::auth::ExternalVerifier>;

/// Validate scope/routing on a typed envelope; returns `(scope, routing_key_value)`.
pub fn validate_scope_routing(env: &ChatEnvelope) -> Result<(String, String), HubError> {
    let raw = serde_json::json!({"scope": env.scope, "routing": env.routing});
    match envelope::route_chat_envelope(&raw) {
        envelope::ReplyFrame::Routed { scope, .. } => {
            let key = if scope == envelope::BRIDGE_SCOPE {
                "tenant_id"
            } else {
                "recipient_user_id"
            };
            let value = env
                .routing
                .get(key)
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string();
            Ok((scope, value))
        }
        envelope::ReplyFrame::Error { detail, .. } => Err(HubError::Validation(detail)),
    }
}

/// Persist-then-publish for a validated message (Requirement 10.4).
///
/// * `bridge`: insert into the sending tenant's scoped `bridge_messages`.
/// * `dm`: insert into catalog `internal_dms` keyed by the sorted-pair
///   channel key; ciphertext stored verbatim.
///
/// Returns the derived pub/sub topic AFTER the durable write commits.
pub async fn persist_message(
    registry: &crate::db::DbRegistry,
    ctx: &TenantContext,
    env: &ChatEnvelope,
    sender_id: String,
    routing_value: String,
) -> Result<String, HubError> {
    if env.scope == envelope::BRIDGE_SCOPE {
        let target = crate::db::routing::resolve_target(registry, ctx)
            .await
            .map_err(hub_storage)?;
        let topic = bridge_topic(&ctx.tenant_id);
        let sender = sender_id.clone();
        let body = env
            .payload
            .get("message_body")
            .and_then(JsonValue::as_str)
            .unwrap_or_default()
            .to_string();
        let entity_type = env
            .payload
            .get("associated_entity_type")
            .and_then(JsonValue::as_str)
            .map(str::to_string);
        let entity_id = env
            .payload
            .get("associated_entity_id")
            .and_then(JsonValue::as_str)
            .and_then(|s| Uuid::parse_str(s).ok());
        let ctx = ctx.clone();
        with_tenant_connection(registry, target, |tx| {
            Box::pin(async move {
                insert_bridge(
                    tx,
                    &ctx.tenant_id,
                    &sender,
                    &body,
                    entity_type.as_deref(),
                    entity_id,
                )
                .await
                .map_err(crate::db::routing::db_err)
            })
        })
        .await
        .map_err(|e: crate::errors::PersistenceError| HubError::Storage(e.to_string()))?;
        Ok(topic)
    } else {
        // dm — catalog-side table; recipient comes from validated routing.
        let Some(recipient) = Uuid::parse_str(&routing_value).ok() else {
            return Err(HubError::Validation(
                "recipient_user_id must be a UUID".to_string(),
            ));
        };
        let sender = Uuid::parse_str(&sender_id).unwrap_or_else(|_| Uuid::new_v4());
        let key = channel_key(&sender_id, &routing_value);
        let payload = env
            .payload
            .get("encrypted_payload")
            .and_then(JsonValue::as_str)
            .unwrap_or_default()
            .to_string();
        insert_dm(&registry.catalog, &key, &sender, &recipient, &payload)
            .await
            .map_err(|e| HubError::Storage(e.to_string()))?;
        Ok(key)
    }
}

async fn insert_bridge(
    tx: &DatabaseTransaction,
    originating_firm_id: &str,
    sender_id: &str,
    body: &str,
    entity_type: Option<&str>,
    entity_id: Option<Uuid>,
) -> Result<(), sea_orm::DbErr> {
    ConnectionTrait::execute(
        tx,
        Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "INSERT INTO bridge_messages \
             (originating_firm_id, sender_id, message_body, associated_entity_type, associated_entity_id) \
             VALUES ($1::uuid, $2::uuid, $3, $4, $5::uuid)",
            [
                originating_firm_id.into(),
                sender_id.into(),
                body.into(),
                entity_type.into(),
                entity_id.map(|u| u.to_string()).into(),
            ],
        ),
    )
    .await?;
    Ok(())
}

async fn insert_dm(
    catalog: &DatabaseConnection,
    channel_key: &str,
    sender: &Uuid,
    recipient: &Uuid,
    encrypted_payload: &str,
) -> Result<(), sea_orm::DbErr> {
    ConnectionTrait::execute(
        catalog,
        Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "INSERT INTO global_catalog.internal_dms \
             (channel_key, sender_id, recipient_id, encrypted_payload) \
             VALUES ($1, $2::uuid, $3::uuid, $4)",
            [
                channel_key.into(),
                sender.to_string().into(),
                recipient.to_string().into(),
                encrypted_payload.into(),
            ],
        ),
    )
    .await?;
    Ok(())
}

fn hub_storage(e: crate::errors::PersistenceError) -> HubError {
    HubError::Storage(e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    // Property 17: channel-key injectivity/order-independence.
    // Validates: Requirement 10.6
    #[test]
    fn distinct_pairs_distinct_keys() {
        assert_ne!(channel_key("a", "b"), channel_key("a", "c"));
        assert_ne!(channel_key("a", "b"), channel_key("b", "c"));
        assert_eq!(channel_key("b", "a"), channel_key("a", "b"));
    }

    #[test]
    fn bridge_topic_shape() {
        assert_eq!(bridge_topic("tenant-x"), "chat:bridge:tenant-x");
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(256))]
        #[test]
        fn keys_order_independent(a in "[a-f0-9-]{8,36}", b in "[a-f0-9-]{8,36}") {
            prop_assert_eq!(channel_key(&a, &b), channel_key(&b, &a));
        }
    }
}
