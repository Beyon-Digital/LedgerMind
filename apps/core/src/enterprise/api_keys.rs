//! Keys other systems use to work in one workspace.
//!
//! A key is a service principal with a membership, so it goes through
//! `finance::authorization::resolve` like a person and its commands carry its
//! own name in the audit log. Its capabilities are a chosen list
//! (`roles::Source::ApiKey`). Only a hash of the key is stored.
//!
//! What a key may run is [`refused`]: whatever its capabilities, it cannot
//! release money, mark a return filed, decide an approval, or do anything an AI
//! call may never do. A person does those.

use std::collections::{HashMap, VecDeque};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use aes_gcm::aead::{rand_core::RngCore, OsRng};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use chrono::{DateTime, Utc};
use sea_orm::{ConnectionTrait, DatabaseTransaction, TransactionTrait};
use serde_json::{json, Value};
use uuid::Uuid;

use super::roles::Owner;
use super::{choose_capabilities, clean_name};
use crate::db::DbRegistry;
use crate::finance::authorization::roles::{
    scopes_for, ALL_CAPABILITIES, BASE_OF_CHOSEN, NEVER_FOR_KEYS,
};
use crate::finance::commands::authority;
use crate::finance::copilot::act_gate::{excluded_reason, is_floor_operation};
use crate::workspaces::members::{audit, rows_json};
use crate::workspaces::{sql, token_hash, WorkspaceError};

/// Every key starts with this, so one is recognised before any other token.
pub const PREFIX: &str = "lmk_";
const DEFAULT_DAYS: i64 = 90;
pub const MAX_DAYS: i64 = 365;
const MAX_KEYS: i64 = 50;
/// `PREFIX` and enough of the rest to tell two keys apart.
const SHOWN: usize = 10;

/// Requests a key may make in any minute, on one server process.
pub const RATE_ENV: &str = "API_KEY_RATE_PER_MIN";
const DEFAULT_RATE: usize = 120;
const MINUTE: Duration = Duration::from_secs(60);
/// Past this many keys, ones that have been quiet are forgotten.
const REMEMBERED: usize = 10_000;

/// The configured rate: 1 to 6000, else the default.
pub fn rate_from(raw: Option<&str>) -> usize {
    raw.and_then(|raw| raw.trim().parse().ok())
        .filter(|rate| (1..=6000).contains(rate))
        .unwrap_or(DEFAULT_RATE)
}

/// The requests of one key in the last minute.
#[derive(Debug, Default)]
pub struct Window(VecDeque<Instant>);

impl Window {
    /// Count a request at `now`, or say how long until one is allowed. A
    /// refused request is not counted, so asking too early costs nothing.
    pub fn admit(&mut self, now: Instant, rate: usize) -> Result<(), Duration> {
        while self
            .0
            .front()
            .is_some_and(|at| now.duration_since(*at) >= MINUTE)
        {
            self.0.pop_front();
        }
        // Free once enough of the oldest are a minute old.
        match self.0.len().checked_sub(rate).and_then(|n| self.0.get(n)) {
            Some(at) => Err(MINUTE - now.duration_since(*at)),
            None => {
                self.0.push_back(now);
                Ok(())
            }
        }
    }
}

/// [`Window::admit`] for a key now; an error is whole seconds to wait.
pub fn admit(key: Uuid) -> Result<(), u64> {
    static WINDOWS: OnceLock<Mutex<HashMap<Uuid, Window>>> = OnceLock::new();
    static RATE: OnceLock<usize> = OnceLock::new();
    let rate = *RATE.get_or_init(|| rate_from(std::env::var(RATE_ENV).ok().as_deref()));
    let now = Instant::now();
    let mut windows = WINDOWS
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    if windows.len() > REMEMBERED {
        windows.retain(|_, w| {
            w.0.back()
                .is_some_and(|at| now.duration_since(*at) < MINUTE)
        });
    }
    windows
        .entry(key)
        .or_default()
        .admit(now, rate)
        .map_err(|wait| wait.as_secs() + 1)
}

/// Why no API key may run `operation`, whatever it holds; `None` when its
/// capabilities decide.
pub fn refused(operation: &str) -> Option<&'static str> {
    let decides = operation
        .split('.')
        .any(|part| part.starts_with("decide") || part == "approve");
    if is_floor_operation(operation)
        || excluded_reason(operation).is_some()
        || decides
        || authority::PAYEE_OPERATIONS.contains(&operation)
    {
        return Some("person_required");
    }
    match authority::policy_for(operation) {
        // With no capability to check, a key's list would mean nothing.
        Some(policy) if policy.capabilities.is_empty() => Some("not_open_to_api_keys"),
        Some(_) => None,
        None => Some("unmapped_operation"),
    }
}

/// A key as it was made. `key` is shown once and never stored.
pub struct Made {
    pub view: Value,
    pub key: String,
}

const COLUMNS: &str = "k.id::text AS id, k.name, k.prefix, k.capabilities, \
     k.created_by::text AS created_by, k.created_at, k.expires_at, k.last_used_at, k.revoked_at, \
     CASE WHEN k.revoked_at IS NOT NULL THEN 'revoked' \
          WHEN k.expires_at <= NOW() THEN 'expired' ELSE 'active' END AS status";

/// The workspace's keys, newest first, and what a key may be given.
pub async fn list(registry: &DbRegistry, tenant_id: Uuid) -> Result<Value, WorkspaceError> {
    let keys = rows_json(
        &registry.catalog,
        &format!(
            "SELECT {COLUMNS} FROM global_catalog.api_keys k \
             WHERE k.tenant_id = $1 ORDER BY k.created_at DESC, k.id DESC LIMIT 200"
        ),
        vec![tenant_id.into()],
    )
    .await?;
    let choices: Vec<&str> = ALL_CAPABILITIES
        .iter()
        .copied()
        .filter(|cap| !NEVER_FOR_KEYS.contains(cap))
        .collect();
    Ok(json!({ "items": keys, "capabilities": choices, "max_days": MAX_DAYS }))
}

pub async fn create(
    registry: &DbRegistry,
    tenant_id: Uuid,
    entity_id: Uuid,
    owner: &Owner<'_>,
    name: &str,
    capabilities: &[String],
    expires_in_days: Option<i64>,
) -> Result<Made, WorkspaceError> {
    let name = clean_name(name, 60)?;
    let capabilities = choose_capabilities(capabilities, owner.capabilities, NEVER_FOR_KEYS)?;
    let days = expires_in_days.unwrap_or(DEFAULT_DAYS);
    if !(1..=MAX_DAYS).contains(&days) {
        return Err(WorkspaceError::Invalid("expires_in_days must be 1 to 365"));
    }
    let mut bytes = [0u8; 32];
    OsRng.fill_bytes(&mut bytes);
    let key = format!("{PREFIX}{}", URL_SAFE_NO_PAD.encode(bytes));
    let id = Uuid::new_v4();
    let expires: DateTime<Utc> = Utc::now() + chrono::Duration::days(days);

    let tx = registry.catalog.begin().await?;
    // One at a time per workspace, so the count holds.
    tx.query_one(sql(
        "SELECT 1 AS one FROM global_catalog.tenants WHERE id = $1 FOR NO KEY UPDATE",
        vec![tenant_id.into()],
    ))
    .await?
    .ok_or(WorkspaceError::NotFound)?;
    let live: i64 = tx
        .query_one(sql(
            "SELECT count(*)::bigint AS n FROM global_catalog.api_keys \
             WHERE tenant_id = $1 AND revoked_at IS NULL AND expires_at > NOW()",
            vec![tenant_id.into()],
        ))
        .await?
        .map(|row| row.try_get("", "n"))
        .transpose()?
        .unwrap_or(0);
    if live >= MAX_KEYS {
        return Err(WorkspaceError::Conflict("a workspace can have 50 keys"));
    }
    tx.execute(sql(
        "INSERT INTO global_catalog.service_principals \
         (id, entity_id, tenant_id, display_name, granted_capabilities, credential_ref, expires_at) \
         VALUES ($1, $2, $3, $4, $5, 'api-key', $6)",
        vec![
            id.into(),
            entity_id.into(),
            tenant_id.into(),
            name.clone().into(),
            capabilities.clone().into(),
            expires.into(),
        ],
    ))
    .await?;
    tx.execute(sql(
        "INSERT INTO global_catalog.entity_memberships \
         (entity_id, service_principal_id, role, granted_scopes) \
         VALUES ($1, $2, $3::global_catalog.user_role, $4)",
        vec![
            entity_id.into(),
            id.into(),
            BASE_OF_CHOSEN.into(),
            scopes_for(&capabilities).into(),
        ],
    ))
    .await?;
    tx.execute(sql(
        "INSERT INTO global_catalog.api_keys \
         (id, tenant_id, name, prefix, key_hash, capabilities, created_by, expires_at) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
        vec![
            id.into(),
            tenant_id.into(),
            name.clone().into(),
            key[..SHOWN].into(),
            token_hash(&key).into(),
            capabilities.clone().into(),
            owner.id.into(),
            expires.into(),
        ],
    ))
    .await?;
    audit(
        &tx,
        tenant_id,
        Some(owner.id),
        None,
        "API_KEY_CREATED",
        json!({
            "key_id": id.to_string(), "name": name, "capabilities": capabilities,
            "expires_at": crate::render::format_utc_isoformat(expires),
        }),
    )
    .await?;
    let view = rows_json(
        &tx,
        &format!("SELECT {COLUMNS} FROM global_catalog.api_keys k WHERE k.id = $1"),
        vec![id.into()],
    )
    .await?
    .into_iter()
    .next()
    .ok_or(WorkspaceError::Storage)?;
    tx.commit().await?;
    Ok(Made { view, key })
}

/// Stop a key. Its next request is refused.
pub async fn revoke(
    registry: &DbRegistry,
    tenant_id: Uuid,
    owner: &Owner<'_>,
    id: Uuid,
) -> Result<(), WorkspaceError> {
    let tx = registry.catalog.begin().await?;
    end(&tx, tenant_id, owner.id, id).await?;
    tx.commit().await?;
    Ok(())
}

/// Revoke every key somebody made in a workspace, as they leave it: a key keeps
/// working for whoever has it.
pub(crate) async fn end_made_by(
    tx: &DatabaseTransaction,
    tenant_id: Uuid,
    maker: Uuid,
    by: Uuid,
) -> Result<u64, WorkspaceError> {
    let keys = tx
        .query_all(sql(
            "SELECT id FROM global_catalog.api_keys \
             WHERE tenant_id = $1 AND created_by = $2 AND revoked_at IS NULL ORDER BY id",
            vec![tenant_id.into(), maker.into()],
        ))
        .await?;
    for key in &keys {
        end(tx, tenant_id, by, key.try_get("", "id")?).await?;
    }
    Ok(keys.len() as u64)
}

/// Revoke one key in the caller's transaction.
async fn end(
    tx: &DatabaseTransaction,
    tenant_id: Uuid,
    by: Uuid,
    id: Uuid,
) -> Result<(), WorkspaceError> {
    let done = tx
        .execute(sql(
            "UPDATE global_catalog.api_keys SET revoked_at = NOW(), revoked_by = $3 \
             WHERE id = $1 AND tenant_id = $2 AND revoked_at IS NULL",
            vec![id.into(), tenant_id.into(), by.into()],
        ))
        .await?;
    if done.rows_affected() == 0 {
        return Err(WorkspaceError::NotFound);
    }
    tx.execute(sql(
        "UPDATE global_catalog.service_principals \
            SET status = 'REVOKED', revoked_at = NOW(), version = version + 1, updated_at = NOW() \
          WHERE id = $1",
        vec![id.into()],
    ))
    .await?;
    tx.execute(sql(
        "UPDATE global_catalog.entity_memberships \
            SET status = 'ENDED', authorization_version = authorization_version + 1, \
                version = version + 1, updated_at = NOW() \
          WHERE service_principal_id = $1 AND status <> 'ENDED'",
        vec![id.into()],
    ))
    .await?;
    audit(
        tx,
        tenant_id,
        Some(by),
        None,
        "API_KEY_REVOKED",
        json!({ "key_id": id.to_string() }),
    )
    .await
}

/// The key as [`create`] made it: [`PREFIX`] and 32 random bytes. Anything else
/// is no key of ours, and is turned away before it is looked up. It is also why
/// a fast hash is enough: what is hashed is never something a person chose.
fn well_formed(presented: &str) -> Option<String> {
    let random: [u8; 32] = URL_SAFE_NO_PAD
        .decode(presented.strip_prefix(PREFIX)?)
        .ok()?
        .try_into()
        .ok()?;
    Some(format!("{PREFIX}{}", URL_SAFE_NO_PAD.encode(random)))
}

/// The key's id and workspace, when it works. A wrong, revoked or expired key
/// all read as `None`.
pub async fn authenticate(
    registry: &DbRegistry,
    key: &str,
) -> Result<Option<(Uuid, Uuid)>, WorkspaceError> {
    let Some(key) = well_formed(key) else {
        return Ok(None);
    };
    let Some(row) = registry
        .catalog
        .query_one(sql(
            "SELECT id, tenant_id, \
                    (last_used_at IS NULL OR last_used_at < NOW() - INTERVAL '1 minute') AS stale \
             FROM global_catalog.api_keys \
             WHERE key_hash = $1 AND revoked_at IS NULL AND expires_at > NOW()",
            vec![token_hash(&key).into()],
        ))
        .await?
    else {
        return Ok(None);
    };
    let id: Uuid = row.try_get("", "id")?;
    // Once a minute is close enough, and spares a write per request.
    if row.try_get::<bool>("", "stale")? {
        registry
            .catalog
            .execute(sql(
                "UPDATE global_catalog.api_keys SET last_used_at = NOW() WHERE id = $1",
                vec![id.into()],
            ))
            .await?;
    }
    Ok(Some((id, row.try_get("", "tenant_id")?)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_key_of_our_making_is_looked_up() {
        let made = format!("{PREFIX}{}", URL_SAFE_NO_PAD.encode([7u8; 32]));
        assert_eq!(well_formed(&made).as_deref(), Some(made.as_str()));
        let short = format!("{PREFIX}{}", URL_SAFE_NO_PAD.encode([7u8; 31]));
        let long = format!("{PREFIX}{}", URL_SAFE_NO_PAD.encode([7u8; 33]));
        let padded = format!("{made}=");
        for wrong in [
            "",
            PREFIX,
            "lmk_password",
            &made[1..],
            &short,
            &long,
            &padded,
        ] {
            assert_eq!(well_formed(wrong), None);
        }
    }
}
