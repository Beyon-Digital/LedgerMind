//! Paired devices (ADR-0016 §1): the computers a person's runs may act on.
//!
//! A device proves itself with a random token the server shows once and keeps
//! only as a SHA-256. A run is bound to a device only when the request that
//! starts it carries that proof, from the person who owns the device.

pub mod calls;
pub mod schedules;

use chrono::{DateTime, Utc};
use sea_orm::{ConnectionTrait, DatabaseBackend, QueryResult, Statement, Value as DbValue};
use serde::Serialize;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::auth::TenantContext;
use crate::db::{self, DbRegistry};
use crate::finance::commands::digest::sha256_hex;

/// `<device id>.<token>`.
pub const DEVICE_HEADER: &str = "x-ledgermind-device";

const MAX_NAME_CHARS: usize = 80;
const MAX_FOLDERS: usize = 32;
const MAX_SITES: usize = 100;
const MAX_PATH_CHARS: usize = 1_024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeviceError {
    /// The request is malformed (HTTP 400).
    Invalid(String),
    /// No valid device proof (HTTP 403).
    Unauthorized,
    /// Nothing of that id is visible to this person and device (HTTP 404).
    NotFound,
    /// The record is not in a state that allows this (HTTP 409).
    Conflict(String),
    Store(String),
}

impl std::fmt::Display for DeviceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DeviceError::Invalid(m) | DeviceError::Conflict(m) | DeviceError::Store(m) => {
                f.write_str(m)
            }
            DeviceError::Unauthorized => f.write_str("this computer is not paired"),
            DeviceError::NotFound => f.write_str("not found"),
        }
    }
}

impl From<crate::errors::PersistenceError> for DeviceError {
    fn from(e: crate::errors::PersistenceError) -> Self {
        DeviceError::Store(e.to_string())
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Device {
    pub id: Uuid,
    pub owner_user_id: Uuid,
    pub name: String,
    pub platform: String,
    pub allowed_folders: Vec<String>,
    pub allowed_sites: Vec<String>,
    pub paired_at: DateTime<Utc>,
    pub last_seen_at: Option<DateTime<Utc>>,
    pub revoked_at: Option<DateTime<Utc>>,
}

const COLS: &str = "id::text AS id, owner_user_id::text AS owner_user_id, name, platform, \
     allowed_folders, allowed_sites, paired_at, last_seen_at, revoked_at";

fn from_row(row: &QueryResult) -> Result<Device, DeviceError> {
    Ok(Device {
        id: uuid_col(row, "id")?,
        owner_user_id: uuid_col(row, "owner_user_id")?,
        name: col(row, "name")?,
        platform: col(row, "platform")?,
        allowed_folders: strings(&col::<Value>(row, "allowed_folders")?),
        allowed_sites: strings(&col::<Value>(row, "allowed_sites")?),
        paired_at: col(row, "paired_at")?,
        last_seen_at: col(row, "last_seen_at")?,
        revoked_at: col(row, "revoked_at")?,
    })
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

pub(crate) fn col<T: sea_orm::TryGetable>(row: &QueryResult, name: &str) -> Result<T, DeviceError> {
    row.try_get::<T>("", name)
        .map_err(|e| DeviceError::Store(format!("{name}: {e}")))
}

pub(crate) fn uuid_col(row: &QueryResult, name: &str) -> Result<Uuid, DeviceError> {
    Uuid::parse_str(&col::<String>(row, name)?).map_err(|e| DeviceError::Store(e.to_string()))
}

pub(crate) fn owner(ctx: &TenantContext) -> Result<Uuid, DeviceError> {
    Uuid::parse_str(&ctx.user_id).map_err(|_| DeviceError::Unauthorized)
}

/// Run one statement in the tenant schema and return its rows.
pub(crate) async fn query(
    registry: &DbRegistry,
    ctx: &TenantContext,
    sql: String,
    values: Vec<DbValue>,
) -> Result<Vec<QueryResult>, DeviceError> {
    let target = db::routing::resolve_target(registry, ctx).await?;
    db::with_tenant_connection::<Vec<QueryResult>, DeviceError, _>(registry, target, |tx| {
        Box::pin(async move {
            tx.query_all(Statement::from_sql_and_values(
                DatabaseBackend::Postgres,
                sql,
                values,
            ))
            .await
            .map_err(|e| DeviceError::Store(e.to_string()))
        })
    })
    .await
}

fn token_hash(token: &str) -> String {
    sha256_hex(token)
}

/// Register a computer for the signed-in person. The token is returned once.
pub async fn pair(
    registry: &DbRegistry,
    ctx: &TenantContext,
    name: &str,
    platform: &str,
) -> Result<(Device, String), DeviceError> {
    let name = name.trim();
    let platform = platform.trim();
    if name.is_empty() || name.chars().count() > MAX_NAME_CHARS {
        return Err(DeviceError::Invalid("name is empty or too long".into()));
    }
    if !matches!(platform, "macos" | "windows" | "linux") {
        return Err(DeviceError::Invalid(
            "platform must be macos, windows or linux".into(),
        ));
    }
    let token = crate::local::launch::random_secret();
    let rows = query(
        registry,
        ctx,
        format!(
            "INSERT INTO ai_devices (id, owner_user_id, name, platform, token_sha256) \
             VALUES ($1::uuid, $2::uuid, $3, $4, $5) RETURNING {COLS}"
        ),
        vec![
            Uuid::new_v4().to_string().into(),
            owner(ctx)?.to_string().into(),
            name.into(),
            platform.into(),
            token_hash(&token).into(),
        ],
    )
    .await?;
    let device = rows
        .first()
        .map(from_row)
        .transpose()?
        .ok_or_else(|| DeviceError::Store("pairing returned no row".into()))?;
    Ok((device, token))
}

pub async fn list(registry: &DbRegistry, ctx: &TenantContext) -> Result<Vec<Device>, DeviceError> {
    query(
        registry,
        ctx,
        format!(
            "SELECT {COLS} FROM ai_devices WHERE owner_user_id = $1::uuid \
             AND revoked_at IS NULL ORDER BY paired_at DESC LIMIT 100"
        ),
        vec![owner(ctx)?.to_string().into()],
    )
    .await?
    .iter()
    .map(from_row)
    .collect()
}

/// The person's own, unrevoked device.
pub async fn get(
    registry: &DbRegistry,
    ctx: &TenantContext,
    id: Uuid,
) -> Result<Option<Device>, DeviceError> {
    query(
        registry,
        ctx,
        format!(
            "SELECT {COLS} FROM ai_devices WHERE id = $1::uuid \
             AND owner_user_id = $2::uuid AND revoked_at IS NULL"
        ),
        vec![id.to_string().into(), owner(ctx)?.to_string().into()],
    )
    .await?
    .first()
    .map(from_row)
    .transpose()
}

pub async fn revoke(
    registry: &DbRegistry,
    ctx: &TenantContext,
    id: Uuid,
) -> Result<(), DeviceError> {
    let rows = query(
        registry,
        ctx,
        "UPDATE ai_devices SET revoked_at = NOW() WHERE id = $1::uuid \
         AND owner_user_id = $2::uuid AND revoked_at IS NULL RETURNING id::text AS id"
            .to_string(),
        vec![id.to_string().into(), owner(ctx)?.to_string().into()],
    )
    .await?;
    if rows.is_empty() {
        return Err(DeviceError::NotFound);
    }
    Ok(())
}

/// Resolve the device proof of a request: the person's own device, not revoked,
/// with a token that hashes to the stored value. Marks it seen.
pub async fn authenticate(
    registry: &DbRegistry,
    ctx: &TenantContext,
    proof: &str,
) -> Result<Device, DeviceError> {
    let (id, token) = proof.split_once('.').ok_or(DeviceError::Unauthorized)?;
    let id = Uuid::parse_str(id).map_err(|_| DeviceError::Unauthorized)?;
    query(
        registry,
        ctx,
        format!(
            "UPDATE ai_devices SET last_seen_at = NOW() WHERE id = $1::uuid \
             AND owner_user_id = $2::uuid AND token_sha256 = $3 AND revoked_at IS NULL \
             RETURNING {COLS}"
        ),
        vec![
            id.to_string().into(),
            owner(ctx)?.to_string().into(),
            token_hash(token).into(),
        ],
    )
    .await?
    .first()
    .map(from_row)
    .transpose()?
    .ok_or(DeviceError::Unauthorized)
}

/// A folder the server will record. The device resolves symlinks and refuses
/// the home folder and protected paths; here the obvious roots are refused.
fn valid_folder(path: &str) -> bool {
    let trimmed = path.trim_end_matches(['/', '\\']);
    let absolute = path.starts_with('/') || path.as_bytes().get(1) == Some(&b':');
    absolute
        && path.chars().count() <= MAX_PATH_CHARS
        && !trimmed.is_empty()
        && !(trimmed.len() == 2 && trimmed.ends_with(':'))
        && !path.split(['/', '\\']).any(|part| part == "..")
}

fn valid_site(site: &str) -> bool {
    crate::copilot::machine::browsable_host(&format!("https://{site}/"))
        .is_ok_and(|host| host == site)
}

pub async fn set_permissions(
    registry: &DbRegistry,
    ctx: &TenantContext,
    id: Uuid,
    folders: &[String],
    sites: &[String],
) -> Result<Device, DeviceError> {
    if folders.len() > MAX_FOLDERS || !folders.iter().all(|f| valid_folder(f)) {
        return Err(DeviceError::Invalid(
            "folders must be absolute folders below the root".into(),
        ));
    }
    let sites: Vec<String> = sites
        .iter()
        .map(|s| s.trim().to_ascii_lowercase())
        .collect();
    if sites.len() > MAX_SITES || !sites.iter().all(|s| valid_site(s)) {
        return Err(DeviceError::Invalid(
            "sites must be public host names such as example.com".into(),
        ));
    }
    query(
        registry,
        ctx,
        format!(
            "UPDATE ai_devices SET allowed_folders = $3::jsonb, allowed_sites = $4::jsonb \
             WHERE id = $1::uuid AND owner_user_id = $2::uuid AND revoked_at IS NULL \
             RETURNING {COLS}"
        ),
        vec![
            id.to_string().into(),
            owner(ctx)?.to_string().into(),
            json!(folders).to_string().into(),
            json!(sites).to_string().into(),
        ],
    )
    .await?
    .first()
    .map(from_row)
    .transpose()?
    .ok_or(DeviceError::NotFound)
}

#[cfg(test)]
mod tests {
    use super::{valid_folder, valid_site};

    #[test]
    fn roots_and_relative_folders_are_refused() {
        for ok in ["/Users/a/Books", "C:\\Users\\a\\Books", "/tmp/x/"] {
            assert!(valid_folder(ok), "{ok}");
        }
        for bad in ["/", "C:\\", "C:", "relative", "/a/../etc", ""] {
            assert!(!valid_folder(bad), "{bad}");
        }
    }

    #[test]
    fn sites_are_bare_public_host_names() {
        assert!(valid_site("example.com"));
        for bad in [
            "com",
            "localhost",
            "https://example.com",
            "example.com/x",
            "10.0.0.1",
        ] {
            assert!(!valid_site(bad), "{bad}");
        }
    }
}
