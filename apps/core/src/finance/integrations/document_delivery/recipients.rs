//! Recipient resolution over C01 `party_contact_channels` (handoff §7.5
//! "addressing"): deterministic pick order, typed failures — a missing
//! or invalid recipient is a FORBIDDEN dispatch, never a silent skip.
//!
//! Resolution happens ONCE, inside the dispatch UoW: the resolved
//! channel row + address pin onto the intent like the document number
//! does. Retries reuse the pinned address — a later channel edit never
//! silently retargets an in-flight delivery.

use sea_orm::{ConnectionTrait, DatabaseTransaction};
use uuid::Uuid;

use super::error::DeliveryError;
use super::rowutil;
use super::types::{DeliveryChannel, MAX_ADDRESS_LEN};

/// A resolved recipient — the C01 channel row + its pinned address.
#[derive(Debug, Clone)]
pub struct ResolvedRecipient {
    pub contact_channel_id: Uuid,
    pub address: String,
    pub is_primary: bool,
    pub verified: bool,
}

/// Resolve `party_id`'s delivery address for `channel`.
///
/// - `explicit` pins one channel row (must belong to the party and carry
///   the channel kind);
/// - otherwise the pick is deterministic: primary first, then verified,
///   then earliest-created, id as final tiebreak.
///
/// Typed failures: `recipient_missing` (no usable channel),
/// `channel_scope` (explicit channel outside the party),
/// `channel_kind_mismatch` (explicit channel of a different kind),
/// `recipient_invalid` (address fails the channel's syntax check).
pub async fn resolve(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    party_id: &Uuid,
    channel: DeliveryChannel,
    explicit: Option<&Uuid>,
) -> Result<ResolvedRecipient, DeliveryError> {
    let row = match explicit {
        Some(id) => {
            let row = tx
                .query_one(rowutil::stmt(
                    "SELECT contact_channel_id::text AS contact_channel_id, \
                            channel, channel_value, is_primary, verified \
                     FROM party_contact_channels \
                     WHERE contact_channel_id = $1::uuid AND entity_id = $2::uuid",
                    vec![id.to_string().into(), entity_id.to_string().into()],
                ))
                .await
                .map_err(DeliveryError::storage)?
                .ok_or_else(|| DeliveryError::not_found("contact_channel", id))?;
            let row_party: String = tx
                .query_one(rowutil::stmt(
                    "SELECT party_id::text AS party_id FROM party_contact_channels \
                     WHERE contact_channel_id = $1::uuid",
                    vec![id.to_string().into()],
                ))
                .await
                .map_err(DeliveryError::storage)?
                .and_then(|r| r.try_get::<String>("", "party_id").ok())
                .ok_or_else(|| DeliveryError::dependency("channel_row_vanished"))?;
            if row_party != party_id.to_string() {
                // Cross-party channels are an authority failure — the
                // no-oracle rule reads it identically to missing.
                return Err(DeliveryError::forbidden("channel_scope"));
            }
            let kind: String = row.try_get("", "channel").map_err(DeliveryError::storage)?;
            if kind != channel.as_str() {
                return Err(DeliveryError::forbidden("channel_kind_mismatch"));
            }
            Some(row)
        }
        None => tx
            .query_one(rowutil::stmt(
                "SELECT contact_channel_id::text AS contact_channel_id, \
                        channel, channel_value, is_primary, verified \
                 FROM party_contact_channels \
                 WHERE entity_id = $1::uuid AND party_id = $2::uuid AND channel = $3 \
                 ORDER BY is_primary DESC, verified DESC, created_at ASC, \
                          contact_channel_id ASC \
                 LIMIT 1",
                vec![
                    entity_id.to_string().into(),
                    party_id.to_string().into(),
                    channel.as_str().into(),
                ],
            ))
            .await
            .map_err(DeliveryError::storage)?,
    };

    let Some(row) = row else {
        return Err(DeliveryError::forbidden("recipient_missing"));
    };
    let resolved = ResolvedRecipient {
        contact_channel_id: rowutil::req_uuid(&row, "contact_channel_id")?,
        address: rowutil::req_str(&row, "channel_value")?,
        is_primary: row.try_get("", "is_primary").unwrap_or(false),
        verified: row.try_get("", "verified").unwrap_or(false),
    };
    validate_address(channel, &resolved.address)?;
    Ok(resolved)
}

/// The channel's deterministic syntax check. EMAIL: one `@`, non-empty
/// local (≤64) and domain (≤253, must contain a `.`); no whitespace or
/// control characters anywhere; total ≤ `MAX_ADDRESS_LEN`. Anything
/// failing is `recipient_invalid` — a permanent, typed failure.
pub fn validate_address(channel: DeliveryChannel, address: &str) -> Result<(), DeliveryError> {
    match channel {
        DeliveryChannel::Email => validate_email(address),
    }
}

fn validate_email(address: &str) -> Result<(), DeliveryError> {
    let invalid = |token: &str| DeliveryError::forbidden(format!("recipient_invalid:{token}"));
    if address.is_empty() || address.len() > MAX_ADDRESS_LEN {
        return Err(invalid("length"));
    }
    if !address.is_ascii() || address.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(invalid("charset"));
    }
    let mut parts = address.split('@');
    let (local, domain, extra) = (parts.next(), parts.next(), parts.next());
    let (Some(local), Some(domain), None) = (local, domain, extra) else {
        return Err(invalid("shape"));
    };
    if local.is_empty() || local.len() > 64 {
        return Err(invalid("local"));
    }
    // Local part: the pragmatic printable set.
    if !local
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '+' | '%' | '!'))
    {
        return Err(invalid("local"));
    }
    // Domain: alnum + '.' + '-', non-empty, must contain a dot that is
    // neither leading nor trailing, no empty labels.
    if domain.is_empty()
        || domain.len() > 253
        || !domain.contains('.')
        || domain.starts_with('.')
        || domain.ends_with('.')
        || domain.contains("..")
    {
        return Err(invalid("domain"));
    }
    if !domain
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-'))
    {
        return Err(invalid("domain"));
    }
    Ok(())
}
