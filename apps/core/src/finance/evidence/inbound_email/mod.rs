//! Email-in: supplier bills arrive as email attachments and become documents
//! (roadmap phase 2c-9, requirement 4.5).
//!
//! Ingress is a worker pull from the mail gateway: the worker reads one shared
//! address, so `GET /health` stays the only
//! unauthenticated route. A workspace's address is the mailbox address with
//! its route token as a sub-address (`bills+<token>@in.example.com`).
//!
//! - **Settings** (this module): the human-only commands
//!   `evidence.inbound.sender.add|remove` and `evidence.inbound.route.rotate`
//!   (evidence:manage plus a person; never an AI surface) and the read the
//!   settings panel shows.
//! - [`message`] reads a raw message into facts, [`auth`] judges the
//!   provider's authentication results, [`decide`] routes and accepts.
//! - [`connector`] is the worker's pass source: pull, dedupe through the
//!   transactional inbox on (`email.imap`, Message-ID digest per entity),
//!   refuse with an audit row, or register each attachment
//!   (`evidence.register`, origin EMAIL) and start a non-assisted extraction (`evidence.extract`,
//!   `assist_with_ai=false`) as the worker principal. The extraction is what
//!   the document trigger (2c-5) listens to; inbound mail never reaches a
//!   model except through that trigger's quoted document block.
//! - `integrations::mail_gateway` is the mail source. The connector id keeps
//!   its first name, `email.imap`, because it keys the dedupe inbox.

pub mod auth;
pub mod connector;
pub mod decide;
pub mod message;

use sea_orm::{ConnectionTrait, DatabaseBackend, DatabaseTransaction, Statement};
use serde_json::{json, Value};
use uuid::Uuid;

use super::error::EvidenceError;
use crate::db::routing;
use crate::db::DbRegistry;
use crate::finance::authorization::{
    open_routing_target, verify_execution_binding, Principal, ResolvedExecutionContext,
};
use crate::finance::commands::envelope::CommandEnvelope;
use crate::finance::commands::error::CommandError;
use crate::finance::commands::types::{BusinessId, NewEffect};
use crate::finance::commands::uow::{self, Execution};
use crate::finance::commands::OutcomeKind;

pub const OP_SENDER_ADD: &str = "evidence.inbound.sender.add";
pub const OP_SENDER_REMOVE: &str = "evidence.inbound.sender.remove";
pub const OP_ROUTE_ROTATE: &str = "evidence.inbound.route.rotate";
/// The audit operation of a refused message or attachment.
pub const OP_RECEIVE: &str = "evidence.inbound.receive";
/// The inbox connector id: dedupe is on (this, Message-ID digest).
pub const CONNECTOR_ID: &str = "email.imap";
/// The channel recorded on email-in audit rows.
pub const AUDIT_CHANNEL: &str = "EMAIL";
/// Every attachment is registered as a supplier bill: the address is a bills
/// inbox, and this is the kind the document trigger drafts from.
pub const DOCUMENT_TYPE: &str = "SUPPLIER_BILL";

pub const EFFECT_SENDER: &str = "INBOUND_EMAIL_SENDER";
pub const EFFECT_ROUTE: &str = "INBOUND_EMAIL_ROUTE";

/// Most senders one entity may hold, and what the settings read returns.
pub const MAX_SENDERS: i64 = 200;

// ---------------------------------------------------------------------------
// Addresses
// ---------------------------------------------------------------------------

/// Normalise an email address: trim, drop surrounding angle brackets,
/// lowercase. `None` unless it is one plain `local@domain` address with a
/// dot-atom local part (at most 64 characters) and a domain of at least two
/// letter-digit-hyphen labels (254 characters in all).
pub fn normalize_address(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let inner = trimmed
        .strip_prefix('<')
        .and_then(|s| s.strip_suffix('>'))
        .unwrap_or(trimmed)
        .trim()
        .to_ascii_lowercase();
    if inner.len() > 254 || !inner.is_ascii() {
        return None;
    }
    let (local, domain) = inner.split_once('@')?;
    if local.is_empty()
        || local.len() > 64
        || local.starts_with('.')
        || local.ends_with('.')
        || local.contains("..")
        || !local
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "!#$%&'*+/=?^_`{|}~.-".contains(c))
    {
        return None;
    }
    let labels: Vec<&str> = domain.split('.').collect();
    if domain.len() > 253
        || labels.len() < 2
        || labels.iter().any(|l| {
            l.is_empty()
                || l.len() > 63
                || l.starts_with('-')
                || l.ends_with('-')
                || !l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        })
    {
        return None;
    }
    Some(inner)
}

/// The deployment's email-in mailbox (`INBOUND_EMAIL_ADDRESS`). A route's
/// address is `<local>+<token>@<domain>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InboundAddress {
    local: String,
    domain: String,
}

impl InboundAddress {
    /// `None` unless `raw` is a plain address whose local part has no `+`
    /// and leaves room for a token (at most 31 characters).
    pub fn parse(raw: &str) -> Option<Self> {
        let normalized = normalize_address(raw)?;
        let (local, domain) = normalized.split_once('@')?;
        if local.contains('+') || local.len() > 31 {
            return None;
        }
        Some(Self {
            local: local.to_string(),
            domain: domain.to_string(),
        })
    }

    /// The address mail for `token` is sent to.
    pub fn route_address(&self, token: &str) -> String {
        format!("{}+{token}@{}", self.local, self.domain)
    }

    /// The route token in a normalised recipient address on this mailbox.
    pub fn token_in(&self, recipient: &str) -> Option<String> {
        let (local, domain) = recipient.split_once('@')?;
        if domain != self.domain {
            return None;
        }
        let token = local.strip_prefix(&self.local)?.strip_prefix('+')?;
        valid_token(token).then(|| token.to_string())
    }
}

/// A route token: 32 lowercase hex characters (a v4 UUID's 122 random bits).
pub fn valid_token(token: &str) -> bool {
    token.len() == 32
        && token
            .chars()
            .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c))
}

fn new_token() -> String {
    Uuid::new_v4().simple().to_string()
}

// ---------------------------------------------------------------------------
// Settings commands (human only)
// ---------------------------------------------------------------------------

/// The person a settings command acts as; models, workers and service
/// principals are refused.
fn person(ctx: &ResolvedExecutionContext) -> Result<Uuid, CommandError> {
    match ctx.principal() {
        Principal::User(id) => Ok(id),
        Principal::ServicePrincipal(_) => Err(CommandError::forbidden("person_required")),
    }
}

fn envelope(
    ctx: &ResolvedExecutionContext,
    operation: &str,
    idempotency_key: &str,
    payload: Value,
) -> CommandEnvelope {
    CommandEnvelope {
        command_type: operation.to_string(),
        contract_version: 1,
        idempotency_key: idempotency_key.to_string(),
        entity_id: ctx.entity_id(),
        book_id: ctx.book_id(),
        target: None,
        payload,
        source_refs: vec![],
        correlation_id: ctx.correlation_id().map(str::to_string),
        causation_id: ctx.causation_id().map(str::to_string),
        approval_id: None,
        policy_revision: None,
        claim_id: None,
        posting: None,
    }
}

fn effect(kind: &str, key: String, result_ref: String) -> NewEffect {
    NewEffect {
        effect_kind: kind.to_string(),
        effect_key: key,
        target_book_id: None,
        target: Some(result_ref.clone()),
        request_digest: None,
        outcome: OutcomeKind::Succeeded,
        result_ref: Some(result_ref),
    }
}

fn stmt(sql: &str, values: Vec<sea_orm::Value>) -> Statement {
    Statement::from_sql_and_values(DatabaseBackend::Postgres, sql, values)
}

/// `evidence.inbound.sender.add`: attest that mail From `address` is this
/// entity's to accept. Adding a removed sender reactivates it; adding an
/// active one changes nothing.
pub async fn add_sender(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    address: &str,
) -> Result<Execution, CommandError> {
    let by = person(ctx)?;
    let address =
        normalize_address(address).ok_or_else(|| CommandError::forbidden("address_invalid"))?;
    let env = envelope(
        ctx,
        OP_SENDER_ADD,
        idempotency_key,
        json!({ "address": address }),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let entity = inv.context.entity_id();
            let existing = sender_row(tx, entity, &address).await?;
            let (sender_id, row_version) = match existing {
                Some((id, version, status)) if status == "ACTIVE" => (id, version),
                existing => {
                    let active = tx
                        .query_one(stmt(
                            "SELECT COUNT(*) AS n FROM inbound_email_senders \
                             WHERE entity_id = $1 AND status = 'ACTIVE'",
                            vec![entity.into()],
                        ))
                        .await
                        .map_err(CommandError::storage)?
                        .map(|r| r.try_get::<i64>("", "n"))
                        .transpose()
                        .map_err(CommandError::storage)?
                        .unwrap_or(0);
                    if active >= MAX_SENDERS {
                        return Err(CommandError::forbidden("sender_limit_reached"));
                    }
                    let row = match existing {
                        Some((id, _, _)) => tx.query_one(stmt(
                            "UPDATE inbound_email_senders SET status = 'ACTIVE', added_by = $2, \
                               removed_by = NULL, removed_at = NULL, updated_at = NOW(), \
                               row_version = row_version + 1 \
                             WHERE sender_id = $1 AND status = 'REMOVED' \
                             RETURNING sender_id, row_version",
                            vec![id.into(), by.into()],
                        )),
                        None => tx.query_one(stmt(
                            "INSERT INTO inbound_email_senders \
                               (sender_id, entity_id, address_normalized, added_by) \
                             VALUES ($1, $2, $3, $4) RETURNING sender_id, row_version",
                            vec![
                                Uuid::new_v4().into(),
                                entity.into(),
                                address.clone().into(),
                                by.into(),
                            ],
                        )),
                    }
                    .await
                    .map_err(|e| {
                        if matches!(
                            e.sql_err(),
                            Some(sea_orm::SqlErr::UniqueConstraintViolation(_))
                        ) {
                            CommandError::retryable("inbound_email_sender_race")
                        } else {
                            CommandError::storage(e)
                        }
                    })?
                    .ok_or_else(|| CommandError::retryable("inbound_email_sender_race"))?;
                    (
                        row.try_get::<Uuid>("", "sender_id")
                            .map_err(CommandError::storage)?,
                        row.try_get::<i32>("", "row_version")
                            .map_err(CommandError::storage)?,
                    )
                }
            };
            Ok(uow::succeeded(
                json!({
                    "sender_id": sender_id.to_string(),
                    "address": address,
                    "status": "ACTIVE",
                    "row_version": row_version,
                }),
                vec![BusinessId {
                    kind: "inbound_email_sender".into(),
                    id: sender_id.to_string(),
                }],
                vec![effect(
                    EFFECT_SENDER,
                    format!("inbound_email_sender:{sender_id}:{row_version}"),
                    sender_id.to_string(),
                )],
            ))
        })
    })
    .await
}

async fn sender_row(
    tx: &DatabaseTransaction,
    entity: Uuid,
    address: &str,
) -> Result<Option<(Uuid, i32, String)>, CommandError> {
    let row = tx
        .query_one(stmt(
            "SELECT sender_id, row_version, status FROM inbound_email_senders \
             WHERE entity_id = $1 AND address_normalized = $2",
            vec![entity.into(), address.to_string().into()],
        ))
        .await
        .map_err(CommandError::storage)?;
    row.map(|r| {
        Ok((
            r.try_get("", "sender_id").map_err(CommandError::storage)?,
            r.try_get("", "row_version")
                .map_err(CommandError::storage)?,
            r.try_get("", "status").map_err(CommandError::storage)?,
        ))
    })
    .transpose()
}

/// `evidence.inbound.sender.remove`: stop accepting mail From `address`.
/// The row stays (REMOVED) with who removed it and when.
pub async fn remove_sender(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    address: &str,
) -> Result<Execution, CommandError> {
    let by = person(ctx)?;
    let address =
        normalize_address(address).ok_or_else(|| CommandError::forbidden("address_invalid"))?;
    let env = envelope(
        ctx,
        OP_SENDER_REMOVE,
        idempotency_key,
        json!({ "address": address }),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let row = tx
                .query_one(stmt(
                    "UPDATE inbound_email_senders SET status = 'REMOVED', removed_by = $3, \
                       removed_at = NOW(), updated_at = NOW(), row_version = row_version + 1 \
                     WHERE entity_id = $1 AND address_normalized = $2 AND status = 'ACTIVE' \
                     RETURNING sender_id, row_version",
                    vec![
                        inv.context.entity_id().into(),
                        address.clone().into(),
                        by.into(),
                    ],
                ))
                .await
                .map_err(CommandError::storage)?
                .ok_or_else(|| CommandError::not_found("inbound_email_sender", &address))?;
            let sender_id: Uuid = row
                .try_get("", "sender_id")
                .map_err(CommandError::storage)?;
            let row_version: i32 = row
                .try_get("", "row_version")
                .map_err(CommandError::storage)?;
            Ok(uow::succeeded(
                json!({
                    "sender_id": sender_id.to_string(),
                    "address": address,
                    "status": "REMOVED",
                    "row_version": row_version,
                }),
                vec![BusinessId {
                    kind: "inbound_email_sender".into(),
                    id: sender_id.to_string(),
                }],
                vec![effect(
                    EFFECT_SENDER,
                    format!("inbound_email_sender:{sender_id}:{row_version}"),
                    sender_id.to_string(),
                )],
            ))
        })
    })
    .await
}

/// `evidence.inbound.route.rotate`: give the entity a new address. The
/// current route (if any) is retired in the same transaction, so mail to the
/// old address is refused from then on. The token is never put in the
/// receipt; the settings read shows the address.
pub async fn rotate_route(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
) -> Result<Execution, CommandError> {
    let by = person(ctx)?;
    let env = envelope(ctx, OP_ROUTE_ROTATE, idempotency_key, json!({}));
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let entity = inv.context.entity_id();
            let retired = tx
                .query_one(stmt(
                    "UPDATE inbound_email_routes SET status = 'RETIRED', retired_by = $2, \
                       retired_at = NOW() \
                     WHERE entity_id = $1 AND status = 'ACTIVE' RETURNING route_id",
                    vec![entity.into(), by.into()],
                ))
                .await
                .map_err(CommandError::storage)?
                .map(|r| r.try_get::<Uuid>("", "route_id"))
                .transpose()
                .map_err(CommandError::storage)?;
            let route_id = Uuid::new_v4();
            tx.execute(stmt(
                "INSERT INTO inbound_email_routes (route_id, entity_id, token, created_by) \
                 VALUES ($1, $2, $3, $4)",
                vec![
                    route_id.into(),
                    entity.into(),
                    new_token().into(),
                    by.into(),
                ],
            ))
            .await
            .map_err(|e| {
                if matches!(
                    e.sql_err(),
                    Some(sea_orm::SqlErr::UniqueConstraintViolation(_))
                ) {
                    CommandError::retryable("inbound_email_route_race")
                } else {
                    CommandError::storage(e)
                }
            })?;
            let mut effects = vec![effect(
                EFFECT_ROUTE,
                format!("inbound_email_route:{route_id}:active"),
                route_id.to_string(),
            )];
            if let Some(old) = retired {
                effects.push(effect(
                    EFFECT_ROUTE,
                    format!("inbound_email_route:{old}:retired"),
                    old.to_string(),
                ));
            }
            Ok(uow::succeeded(
                json!({
                    "route_id": route_id.to_string(),
                    "status": "ACTIVE",
                    "retired_route_id": retired.map(|r| r.to_string()),
                }),
                vec![BusinessId {
                    kind: "inbound_email_route".into(),
                    id: route_id.to_string(),
                }],
                effects,
            ))
        })
    })
    .await
}

// ---------------------------------------------------------------------------
// The settings read
// ---------------------------------------------------------------------------

/// The settings panel: the entity's address and verified senders. Needs
/// evidence:manage (the address is a secret ingress). `mailbox` is the
/// deployment's configured mailbox; `None` means email-in is not set up here
/// and no address is shown.
pub async fn settings(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    mailbox: Option<&InboundAddress>,
) -> Result<Value, EvidenceError> {
    if !ctx.has_capability("evidence:manage") {
        return Err(EvidenceError::forbidden("evidence_manage_required"));
    }
    let target = open_routing_target(registry, ctx.route()).await?;
    let owned = ctx.clone();
    let (route, senders) = routing::with_tenant_connection(registry, target, move |tx| {
        Box::pin(async move {
            verify_execution_binding(tx, &owned).await?;
            let route = tx
                .query_one(stmt(
                    "SELECT route_id, token, created_at FROM inbound_email_routes \
                     WHERE entity_id = $1 AND status = 'ACTIVE'",
                    vec![owned.entity_id().into()],
                ))
                .await?
                .map(
                    |r| -> Result<(Uuid, String, chrono::DateTime<chrono::Utc>), EvidenceError> {
                        Ok((
                            r.try_get("", "route_id")?,
                            r.try_get("", "token")?,
                            r.try_get("", "created_at")?,
                        ))
                    },
                )
                .transpose()?;
            let rows = tx
                .query_all(stmt(
                    "SELECT sender_id, address_normalized, added_by, updated_at \
                     FROM inbound_email_senders WHERE entity_id = $1 AND status = 'ACTIVE' \
                     ORDER BY address_normalized LIMIT $2",
                    vec![owned.entity_id().into(), MAX_SENDERS.into()],
                ))
                .await?;
            let mut senders = Vec::with_capacity(rows.len());
            for r in rows {
                let sender_id: Uuid = r.try_get("", "sender_id")?;
                let address: String = r.try_get("", "address_normalized")?;
                let added_by: Uuid = r.try_get("", "added_by")?;
                let at: chrono::DateTime<chrono::Utc> = r.try_get("", "updated_at")?;
                senders.push(json!({
                    "sender_id": sender_id.to_string(),
                    "address": address,
                    "added_by": added_by.to_string(),
                    "added_at": crate::render::format_utc_isoformat(at),
                }));
            }
            Ok::<_, EvidenceError>((route, senders))
        })
    })
    .await?;
    let route = route.map(|(route_id, token, created_at)| {
        json!({
            "route_id": route_id.to_string(),
            "created_at": crate::render::format_utc_isoformat(created_at),
            "address": mailbox.map(|m| m.route_address(&token)),
        })
    });
    Ok(json!({
        "enabled": mailbox.is_some(),
        "route": route,
        "senders": senders,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_normalise_and_bad_ones_are_refused() {
        assert_eq!(
            normalize_address(" <AP@Vendor.COM> ").as_deref(),
            Some("ap@vendor.com")
        );
        for bad in [
            "",
            "ap",
            "ap@vendor",
            "a b@vendor.com",
            "ap@@vendor.com",
            ".ap@vendor.com",
            "a..p@vendor.com",
            "ap@-vendor.com",
            "ap@vendor..com",
            "ap@vendör.com",
            "a\"p@vendor.com",
        ] {
            assert_eq!(normalize_address(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn the_mailbox_maps_tokens_both_ways() {
        let mailbox = InboundAddress::parse("Bills@In.Example.com").expect("mailbox");
        let token = "0123456789abcdef0123456789abcdef";
        let address = mailbox.route_address(token);
        assert_eq!(address, format!("bills+{token}@in.example.com"));
        assert_eq!(mailbox.token_in(&address).as_deref(), Some(token));
        assert_eq!(mailbox.token_in("bills@in.example.com"), None);
        assert_eq!(
            mailbox.token_in(&format!("bills+{token}@other.example.com")),
            None
        );
        assert_eq!(
            mailbox.token_in(&format!("billsx+{token}@in.example.com")),
            None
        );
        assert_eq!(mailbox.token_in("bills+notatoken@in.example.com"), None);
        assert_eq!(InboundAddress::parse("bills+x@in.example.com"), None);
        assert_eq!(
            InboundAddress::parse("a-very-long-mailbox-name-over-31@in.example.com"),
            None
        );
    }

    #[test]
    fn minted_tokens_are_valid_and_distinct() {
        let a = new_token();
        let b = new_token();
        assert!(valid_token(&a) && valid_token(&b));
        assert_ne!(a, b);
    }
}
