//! Pinning an email to a delivery, and what the worker checks before it sends
//! (requirements 1.2 and 1.5). The lane itself, its retries and its dedupe are
//! `integrations::document_delivery`'s.

use sea_orm::{ConnectionTrait, DatabaseTransaction, DbErr};
use serde_json::{json, Value};
use uuid::Uuid;

use super::links::{self, Signer, Target, DEFAULT_DAYS};
use super::message::{self, Message};
use super::preferences::{self, Scope};
use super::{id, load, presentation, reminders, row, rows, stmt, table_exists, text};
use crate::finance::commands::error::CommandError;
use crate::finance::commands::uow::Invocation;
use crate::finance::integrations::mail_gateway;
use crate::media::backend::sha256_hex;

const TABLE: &str = "delivery_messages";

/// What an email says.
#[derive(Debug, Clone)]
pub enum Content {
    Document,
    Reminder {
        owed: message::Owed,
        /// The day it is sent for, in the business's own time zone.
        today: String,
    },
}

impl Content {
    /// The opt-out that stops this email.
    pub fn scope(&self) -> Scope {
        match self {
            Content::Document => Scope::All,
            Content::Reminder { .. } => Scope::Reminders,
        }
    }
}

/// Whether this schema pins messages; module-DDL fixtures do not.
pub async fn pins(tx: &DatabaseTransaction) -> Result<bool, DbErr> {
    table_exists(tx, TABLE).await
}

/// Refuse to queue mail that could not be sent, before anything is written.
pub fn ready() -> Result<Signer, CommandError> {
    if mail_gateway::configured().is_none() {
        return Err(CommandError::feature_unavailable("email_not_configured"));
    }
    Signer::required()
}

/// Write the message of an intent queued in this transaction.
pub async fn pin(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    signer: &Signer,
    intent_id: &Uuid,
    header_id: &Uuid,
    content: &Content,
) -> Result<(), CommandError> {
    let entity_id = inv.envelope.entity_id;
    presentation::ensure(tx, &entity_id, header_id, &inv.command_id).await?;
    let view = load::document(tx, &entity_id, header_id).await?;
    let (purpose, made): (&str, Message) = match content {
        Content::Document => ("DOCUMENT", message::document(&view)),
        Content::Reminder { owed, today } => ("REMINDER", message::reminder(&view, owed, today)),
    };
    let target = Target::Document(*header_id);
    let link_id = links::insert(tx, inv, signer, target, DEFAULT_DAYS).await?;
    tx.execute(stmt(
        "INSERT INTO delivery_messages (intent_id, entity_id, link_id, purpose, subject, \
         body_html, body_sha256, created_command_id) \
         VALUES ($1::uuid, $2::uuid, $3::uuid, $4, $5, $6, $7, $8::uuid)",
        vec![
            id(intent_id),
            id(&entity_id),
            id(&link_id),
            purpose.into(),
            made.subject.into(),
            made.html.clone().into(),
            sha256_hex(made.html.as_bytes()).into(),
            id(&inv.command_id),
        ],
    ))
    .await?;
    Ok(())
}

/// A pinned message, ready for the gateway.
pub struct Ready {
    pub subject: String,
    pub html: String,
    pub sha256: String,
}

/// What the worker found for an intent it is about to send.
pub enum Check {
    /// Nothing is pinned.
    Unpinned,
    Send(Ready),
    /// Cannot be sent as it is; a person decides.
    Stop(&'static str),
    /// Must not be sent any more, and there is nothing to decide.
    Withdraw(&'static str),
}

/// The message of an intent, with its link made again for this send.
pub async fn check(
    tx: &DatabaseTransaction,
    tenant_id: &Uuid,
    intent_id: &Uuid,
) -> Result<Check, CommandError> {
    if !pins(tx).await? {
        return Ok(Check::Unpinned);
    }
    let Some(found) = row(
        tx,
        "SELECT m.subject, m.body_html, m.body_sha256, m.link_id, m.purpose, l.party_id, \
                l.revoked_at IS NULL AND l.expires_at > NOW() AS live \
         FROM delivery_messages m JOIN document_links l USING (link_id) \
         WHERE m.intent_id = $1::uuid",
        vec![id(intent_id)],
    )
    .await?
    else {
        return Ok(Check::Unpinned);
    };
    let uuid = |key: &str| {
        text(&found, key)
            .and_then(|v| Uuid::parse_str(v).ok())
            .ok_or_else(|| CommandError::dependency(format!("{key}_decode")))
    };
    let scope = if text(&found, "purpose") == Some("REMINDER") {
        Scope::Reminders
    } else {
        Scope::All
    };
    if preferences::blocked(tx, &uuid("party_id")?, scope).await? {
        return Ok(Check::Withdraw("recipient_opted_out"));
    }
    if let Some(reason) = reminders::no_longer_due(tx, intent_id).await? {
        return Ok(Check::Withdraw(reason));
    }
    if found["live"] != json!(true) {
        return Ok(Check::Stop("link_not_live"));
    }
    let signer = Signer::from_env().map_err(CommandError::dependency)?;
    let url = signer.url(tenant_id, &uuid("link_id")?);
    let field = |key| text(&found, key).unwrap_or_default().to_string();
    Ok(Check::Send(Ready {
        subject: field("subject"),
        html: message::with_link(&field("body_html"), &url),
        sha256: field("body_sha256"),
    }))
}

/// Every delivery of a document, newest first (requirement 2.9).
pub async fn history(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    header_id: &Uuid,
) -> Result<Vec<Value>, DbErr> {
    rows(
        tx,
        "SELECT i.intent_id, i.status, i.recipient_address, m.purpose, m.subject, i.created_at, \
                i.created_by_kind, i.created_by_id, i.delivered_at, i.attempt_count, \
                CASE WHEN i.status IN ('DEAD', 'CANCELLED') OR i.attempt_count > 0 \
                          AND i.status = 'QUEUED' THEN i.last_error_reason END AS reason, \
                i.status = 'DEAD' AS needs_decision, m.link_id, l.expires_at AS link_expires_at, \
                l.revoked_at AS link_revoked_at, \
                (SELECT COUNT(*) FROM document_link_views v WHERE v.link_id = m.link_id) \
                    AS link_views, \
                (SELECT MAX(v.viewed_at) FROM document_link_views v WHERE v.link_id = m.link_id) \
                    AS last_viewed_at \
         FROM delivery_intents i \
         LEFT JOIN delivery_messages m USING (intent_id) \
         LEFT JOIN document_links l ON l.link_id = m.link_id \
         WHERE i.entity_id = $1::uuid AND i.header_id = $2::uuid \
         ORDER BY i.created_at DESC, i.intent_id LIMIT 200",
        vec![id(entity_id), id(header_id)],
    )
    .await
}
