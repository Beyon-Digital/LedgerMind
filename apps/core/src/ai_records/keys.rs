//! The data keys of AI records: one per workspace, and one per account for
//! relayed calls, each sealed with the platform's master key.
//!
//! The master key is `ADMIN_SECRETS_KEY` on a server. A local installation
//! makes its own, once, in its data folder ([`use_local_master`]), readable by
//! its owner only: records are then as private as the folder, and a copied
//! database without the folder's key cannot be read.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};

use aes_gcm::{aead::OsRng, Aes256Gcm, KeyInit};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use sea_orm::{ConnectionTrait, Value};
use uuid::Uuid;

use super::{DataKey, Place};
use crate::admin::crypto::{SecretBox, SecretString, SecretsError};
use crate::admin::sql;
use crate::db::DbRegistry;

/// The file a local installation keeps its master key in.
pub const LOCAL_KEY_FILE: &str = "ai-records-key";

static LOCAL_MASTER: OnceLock<String> = OnceLock::new();

/// The master key now: the local installation's own, else `ADMIN_SECRETS_KEY`
/// (with its retired keys, for opening).
pub fn master() -> Result<SecretBox, SecretsError> {
    match LOCAL_MASTER.get() {
        Some(raw) => SecretBox::from_base64(raw),
        None => SecretBox::from_env(),
    }
}

/// A new random 32-byte key, base64.
pub(crate) fn random_key() -> String {
    STANDARD.encode(Aes256Gcm::generate_key(&mut OsRng).as_slice())
}

/// Read the local installation's master key, making it on first use. A key
/// file that cannot be read or is not a key is an error, and from then on the
/// key counts as broken, so AI calls are refused: making a new key would
/// silently lose every earlier record, and carrying on would record nothing.
pub fn use_local_master(data_dir: &Path) -> std::io::Result<()> {
    match local_master(data_dir) {
        Ok(raw) => {
            let _ = LOCAL_MASTER.set(raw);
            Ok(())
        }
        Err(error) => {
            // Not a key on purpose: see above.
            let _ = LOCAL_MASTER.set("unusable".to_string());
            Err(error)
        }
    }
}

fn local_master(data_dir: &Path) -> std::io::Result<String> {
    let path = data_dir.join(LOCAL_KEY_FILE);
    let raw = match std::fs::read_to_string(&path) {
        Ok(raw) => raw.trim().to_string(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            let fresh = random_key();
            write_private(&path, &fresh)?;
            fresh
        }
        Err(error) => return Err(error),
    };
    SecretBox::from_base64(&raw).map_err(|_| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("{LOCAL_KEY_FILE} is not a key"),
        )
    })?;
    Ok(raw)
}

fn write_private(path: &Path, contents: &str) -> std::io::Result<()> {
    use std::io::Write;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    file.write_all(contents.as_bytes())?;
    file.sync_all()
}

#[derive(Debug, thiserror::Error)]
pub enum KeyError {
    #[error("the master key cannot be used")]
    Master(SecretsError),
    #[error("the stored data key does not open with the master key")]
    Sealed,
    #[error("database error: {0}")]
    Db(#[from] sea_orm::DbErr),
}

fn held() -> &'static Mutex<HashMap<(&'static str, Uuid), DataKey>> {
    static HELD: OnceLock<Mutex<HashMap<(&'static str, Uuid), DataKey>>> = OnceLock::new();
    HELD.get_or_init(Default::default)
}

fn aad(kind: &str, owner: Uuid) -> Vec<u8> {
    format!("ledgermind/ai-record-key/v1\0{kind}\0{owner}").into_bytes()
}

/// Seal a new data key for `(kind, owner)` with `master`.
pub(crate) fn seal_new(
    master: &SecretBox,
    kind: &str,
    owner: Uuid,
) -> Result<crate::admin::crypto::Sealed, SecretsError> {
    master.seal(&aad(kind, owner), &random_key())
}

/// Open a sealed data key.
pub(crate) fn open_sealed(
    master: &SecretBox,
    kind: &str,
    owner: Uuid,
    ciphertext: &[u8],
    nonce: &[u8],
) -> Result<SecretBox, SecretsError> {
    let raw: SecretString = master.open(&aad(kind, owner), ciphertext, nonce)?;
    SecretBox::from_base64(raw.expose())
}

async fn read(
    registry: &DbRegistry,
    kind: &'static str,
    owner: Uuid,
) -> Result<Option<(Vec<u8>, Vec<u8>)>, KeyError> {
    let row = registry
        .catalog
        .query_one(sql::stmt(
            "SELECT ciphertext, nonce FROM global_catalog.ai_record_keys \
             WHERE scope_kind = $1 AND scope_id = $2::uuid",
            vec![
                Value::from(kind.to_string()),
                Value::from(owner.to_string()),
            ],
        ))
        .await?;
    Ok(match row {
        Some(row) => Some((
            row.try_get::<Vec<u8>>("", "ciphertext")?,
            row.try_get::<Vec<u8>>("", "nonce")?,
        )),
        None => None,
    })
}

/// The data key of a place. `make` creates it when there is none: only when
/// something is about to be recorded, never to read.
pub async fn data_key(
    registry: &DbRegistry,
    place: Place,
    make: bool,
) -> Result<Option<DataKey>, KeyError> {
    let (kind, owner) = place.scope();
    if let Ok(held) = held().lock() {
        if let Some(key) = held.get(&(kind, owner)) {
            return Ok(Some(key.clone()));
        }
    }
    let master = master().map_err(KeyError::Master)?;
    let mut found = read(registry, kind, owner).await?;
    if found.is_none() {
        if !make {
            return Ok(None);
        }
        let sealed = seal_new(&master, kind, owner).map_err(KeyError::Master)?;
        // Whoever inserts first wins; everybody uses that row.
        registry
            .catalog
            .execute(sql::stmt(
                "INSERT INTO global_catalog.ai_record_keys \
                 (scope_kind, scope_id, ciphertext, nonce) VALUES ($1, $2::uuid, $3, $4) \
                 ON CONFLICT (scope_kind, scope_id) DO NOTHING",
                vec![
                    Value::from(kind.to_string()),
                    Value::from(owner.to_string()),
                    Value::from(sealed.ciphertext),
                    Value::from(sealed.nonce),
                ],
            ))
            .await?;
        found = read(registry, kind, owner).await?;
    }
    let Some((ciphertext, nonce)) = found else {
        return Ok(None);
    };
    let key: DataKey = Arc::new(
        open_sealed(&master, kind, owner, &ciphertext, &nonce).map_err(|_| KeyError::Sealed)?,
    );
    if let Ok(mut held) = held().lock() {
        held.insert((kind, owner), key.clone());
    }
    Ok(Some(key))
}

/// After a master key rotation: move the data keys onto the current key. The
/// records themselves stay as they are.
pub async fn reseal_with_current_key(registry: &DbRegistry) -> Result<usize, KeyError> {
    let master = master().map_err(KeyError::Master)?;
    let rows = registry
        .catalog
        .query_all(sql::stmt(
            "SELECT scope_kind, scope_id::text AS scope_id, ciphertext, nonce \
             FROM global_catalog.ai_record_keys",
            vec![],
        ))
        .await?;
    let mut resealed = 0;
    for row in &rows {
        let kind: String = row.try_get("", "scope_kind")?;
        let owner: String = row.try_get("", "scope_id")?;
        let ciphertext: Vec<u8> = row.try_get("", "ciphertext")?;
        let nonce: Vec<u8> = row.try_get("", "nonce")?;
        let Ok(owner) = Uuid::parse_str(&owner) else {
            continue;
        };
        let bound = aad(&kind, owner);
        if master.sealed_with_current(&bound, &ciphertext, &nonce) {
            continue;
        }
        let Ok(plain) = master.open(&bound, &ciphertext, &nonce) else {
            tracing::error!(%kind, "no configured key opens a data key of AI records");
            continue;
        };
        let sealed = master
            .seal(&bound, plain.expose())
            .map_err(KeyError::Master)?;
        let done = registry
            .catalog
            .execute(sql::stmt(
                "UPDATE global_catalog.ai_record_keys SET ciphertext = $3, nonce = $4 \
                 WHERE scope_kind = $1 AND scope_id = $2::uuid AND ciphertext = $5",
                vec![
                    Value::from(kind),
                    Value::from(owner.to_string()),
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
