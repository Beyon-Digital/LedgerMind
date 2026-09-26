//! Secure Document Vault — per-tenant ownership and short-lived SAS issuance.
//!
//! Port of `finops_api.vault.document_vault`. Two responsibilities, nothing
//! below them:
//!
//! 1. **Ownership** — [`lookup_document`] reads the tenant-scoped
//!    `tenant_documents` registry; a row is visible iff the requesting tenant
//!    owns it, so cross-tenant denial needs no separate filter to forget
//!    (Requirement 9.1).
//! 2. **Least-privilege SAS** — [`mint_read_sas`] (property seam) and
//!    [`mint_read_sas_with_default_signer`] (production) grant read-only
//!    access to exactly one blob, expiring exactly 15 minutes after issue
//!    (Requirements 9.2/9.3). The signer is injectable so property tests pin
//!    TTL/permissions without touching Azure; the production path signs via
//!    azure_storage_blobs' account-key credential from env (the
//!    user-delegation-key upgrade sits behind the same request shape).
//!
//! Endpoint/account configuration comes from the environment at issue time,
//! never hardcoded (Requirement 9.4).

use chrono::{DateTime, Duration, Utc};
use std::sync::Arc;
use uuid::Uuid;

/// SAS validity window: exactly fifteen minutes (Requirements 9.2/9.3).
pub const SAS_TTL_MINUTES: i64 = 15;

/// Environment variables configuring the private blob account.
pub const AZURE_STORAGE_ACCOUNT_NAME_ENV: &str = "AZURE_STORAGE_ACCOUNT_NAME";
pub const AZURE_STORAGE_ACCOUNT_URL_ENV: &str = "AZURE_STORAGE_ACCOUNT_URL";
pub const AZURE_STORAGE_ACCOUNT_KEY_ENV: &str = "AZURE_STORAGE_ACCOUNT_KEY";

/// One owned document's location in private blob storage.
///
/// Presence of the row on the tenant-scoped connection IS the ownership proof.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentRecord {
    pub document_id: Uuid,
    pub blob_container: String,
    pub blob_path: String,
}

/// Immutable Azure account configuration for SAS issuance.
///
/// The account key never appears in Debug/Display (Requirement 2.5 posture).
#[derive(Clone)]
pub struct VaultSettings {
    pub account_name: String,
    /// Blob endpoint base, e.g. `https://<account>.blob.core.windows.net`.
    pub account_url: String,
    account_key: String,
}

impl std::fmt::Debug for VaultSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VaultSettings")
            .field("account_name", &self.account_name)
            .field("account_url", &self.account_url)
            .field("account_key", &"<redacted>")
            .finish()
    }
}

impl VaultSettings {
    /// The account key for SDK credential construction (never rendered).
    pub fn account_key(&self) -> &str {
        &self.account_key
    }
}

/// Failure to load vault configuration — a server misconfiguration class.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VaultConfigurationError(pub String);

impl std::fmt::Display for VaultConfigurationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "vault misconfiguration: {}", self.0)
    }
}

impl std::error::Error for VaultConfigurationError {}

/// Load settings from the environment at issue time (Requirement 9.4).
///
/// Mirrors the reference loader exactly: values are trimmed, and an absent or
/// blank variable is a named misconfiguration (never a hardcoded fallback).
pub fn load_vault_settings() -> Result<VaultSettings, VaultConfigurationError> {
    let missing = |name: &str| VaultConfigurationError(format!("{name} is not configured"));
    let required = |name: &str| -> Result<String, VaultConfigurationError> {
        let value = std::env::var(name).unwrap_or_default();
        let trimmed = value.trim().to_string();
        if trimmed.is_empty() {
            return Err(missing(name));
        }
        Ok(trimmed)
    };
    let account_name = required(AZURE_STORAGE_ACCOUNT_NAME_ENV)?;
    let account_url = required(AZURE_STORAGE_ACCOUNT_URL_ENV)?;
    let account_key = required(AZURE_STORAGE_ACCOUNT_KEY_ENV)?;
    Ok(VaultSettings {
        account_name,
        account_url,
        account_key,
    })
}

/// Look up an owned document through the tenant-scoped transaction.
///
/// Cross-tenant documents are invisible here by construction — the caller
/// translates `None` into a GraphQL FORBIDDEN with no URL issued
/// (Requirement 9.1).
pub async fn lookup_document(
    tx: &sea_orm::DatabaseTransaction,
    document_id: uuid::Uuid,
) -> Result<Option<DocumentRecord>, sea_orm::DbErr> {
    let row = sea_orm::ConnectionTrait::query_one(
        tx,
        sea_orm::Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT document_id::text AS document_id, blob_container, blob_path \
             FROM tenant_documents WHERE document_id = $1::uuid",
            [document_id.to_string().into()],
        ),
    )
    .await?;
    let Some(row) = row else { return Ok(None) };
    Ok(Some(DocumentRecord {
        document_id: uuid::Uuid::parse_str(&row.try_get::<String>("", "document_id")?)
            .map_err(|e| sea_orm::DbErr::Custom(format!("bad document_id: {e}")))?,
        blob_container: row.try_get("", "blob_container")?,
        blob_path: row.try_get("", "blob_path")?,
    }))
}

/// Pluggable SAS signer — pure boundary for least-privilege properties.
///
/// Receives every security-relevant input so tests assert them directly; the
/// production path ([`mint_read_sas_with_default_signer`]) delegates to
/// azure_storage_blobs' account-key signing instead.
pub type SasSigner =
    Arc<dyn Fn(&SasRequest<'_>) -> Result<String, VaultConfigurationError> + Send + Sync>;

/// Everything the signer needs, bundled for testability (Property 13).
#[derive(Debug, Clone)]
pub struct SasRequest<'a> {
    pub account_name: &'a str,
    pub account_url: &'a str,
    pub container: &'a str,
    pub blob_path: &'a str,
    /// Read-only by construction — the ONLY permission ever requested.
    pub read_only: bool,
    pub starts_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
}

impl SasRequest<'_> {
    /// The exact TTL contract (15 minutes, Requirement 9.2).
    pub fn ttl_minutes(&self) -> i64 {
        (self.expires_at - self.starts_at).num_minutes()
    }
}

/// Pure request construction shared by both minting paths.
fn build_sas_request<'a>(
    record: &'a DocumentRecord,
    settings: &'a VaultSettings,
    now: DateTime<Utc>,
) -> SasRequest<'a> {
    SasRequest {
        account_name: &settings.account_name,
        account_url: &settings.account_url,
        container: &record.blob_container,
        blob_path: &record.blob_path,
        read_only: true,
        starts_at: now,
        expires_at: now + Duration::minutes(SAS_TTL_MINUTES),
    }
}

/// Compose the authorized URL byte-identically to the reference
/// (`f"{account_url}/{container}/{blob_path}?{sas_token}"`, base stripped of
/// any trailing slash).
fn compose_authorized_url(
    settings: &VaultSettings,
    record: &DocumentRecord,
    sas_token: &str,
) -> String {
    format!(
        "{}/{}/{}?{}",
        settings.account_url.trim_end_matches('/'),
        record.blob_container,
        record.blob_path,
        sas_token
    )
}

/// Mint a read-only, single-blob SAS expiring exactly 15 minutes from `now`
/// (Requirements 9.2/9.3). Pure given the injected signer + clock.
pub fn mint_read_sas(
    record: &DocumentRecord,
    settings: &VaultSettings,
    now: DateTime<Utc>,
    signer: &SasSigner,
) -> Result<(String, DateTime<Utc>), VaultConfigurationError> {
    let req = build_sas_request(record, settings, now);
    let token = signer(&req)?;
    Ok((
        compose_authorized_url(settings, record, &token),
        req.expires_at,
    ))
}

/// Production minting path: sign through the Azure SDK's account-key SAS
/// (offline HMAC — no network I/O), then compose the reference-shaped URL.
pub async fn mint_read_sas_with_default_signer(
    record: &DocumentRecord,
    settings: &VaultSettings,
    now: DateTime<Utc>,
) -> Result<(String, DateTime<Utc>), VaultConfigurationError> {
    let req = build_sas_request(record, settings, now);
    let token = issue_account_key_sas_token(&req, &settings.account_key).await?;
    Ok((
        compose_authorized_url(settings, record, &token),
        req.expires_at,
    ))
}

/// Sign a read-only single-blob SAS with the SDK. The canonicalized resource
/// `/blob/{account}/{container}/{blob}` is built internally by the client;
/// only read permission is ever requested (Requirement 9.2).
async fn issue_account_key_sas_token(
    req: &SasRequest<'_>,
    account_key: &str,
) -> Result<String, VaultConfigurationError> {
    use azure_storage::prelude::*;
    use azure_storage_blobs::prelude::*;

    let credentials = azure_storage::StorageCredentials::access_key(
        req.account_name.to_string(),
        account_key.to_string(),
    );
    let service = BlobServiceClient::new(req.account_url.to_string(), credentials);
    let blob = service
        .container_client(req.container.to_string())
        .blob_client(req.blob_path.to_string());

    // The SDK expiry type is time::OffsetDateTime (NOT chrono).
    let sig = blob
        .shared_access_signature(
            BlobSasPermissions {
                read: true,
                ..Default::default()
            },
            to_offset_datetime(req.expires_at),
        )
        .await
        .map_err(|e| VaultConfigurationError(format!("sas signing failed: {e}")))?;
    sig.token()
        .map_err(|e| VaultConfigurationError(format!("sas token render failed: {e}")))
}

fn to_offset_datetime(t: DateTime<Utc>) -> time::OffsetDateTime {
    time::OffsetDateTime::from_unix_timestamp(t.timestamp())
        .unwrap_or(time::OffsetDateTime::UNIX_EPOCH)
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use std::sync::Mutex;

    fn config() -> ProptestConfig {
        ProptestConfig::with_cases(256)
    }

    /// Serializes tests that touch the AZURE_STORAGE_* process env (module
    /// namespace — disjoint from config.rs's GLOBAL_CATALOG_/TENANT_POOL_ set).
    static ENV_LOCK: Mutex<()> = Mutex::new(());

    fn env_lock() -> std::sync::MutexGuard<'static, ()> {
        ENV_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn clear_vault_env() {
        std::env::remove_var(AZURE_STORAGE_ACCOUNT_NAME_ENV);
        std::env::remove_var(AZURE_STORAGE_ACCOUNT_URL_ENV);
        std::env::remove_var(AZURE_STORAGE_ACCOUNT_KEY_ENV);
    }

    const AZURE_VARS: [&str; 3] = [
        AZURE_STORAGE_ACCOUNT_NAME_ENV,
        AZURE_STORAGE_ACCOUNT_URL_ENV,
        AZURE_STORAGE_ACCOUNT_KEY_ENV,
    ];

    #[derive(Clone)]
    struct CapturedRequest {
        account_name: String,
        container: String,
        blob_path: String,
        read_only: bool,
        ttl_minutes: i64,
    }

    // Property 13: least-privilege SAS — for arbitrary inputs the issued
    // signature requests READ ONLY on EXACTLY the single owning blob with a
    // TTL of exactly 15 minutes, and the composed URL matches the reference
    // shape `{base}/{container}/{path}?{token}` (trailing slash normalized).
    // Validates: Requirements 9.2, 9.3
    proptest! {
        #![proptest_config(config())]

        #[test]
        fn sas_is_readonly_single_blob_with_exact_ttl(
            account in "[a-z0-9]{3,24}",
            host in "[a-z0-9]{3,20}",
            container in "[a-z0-9-]{3,20}",
            blob_path in "[a-z0-9/._-]{1,60}",
            trailing_slash in proptest::bool::ANY,
            token in "[A-Za-z0-9%&=]{8,64}",
            secs_since_epoch in 1_700_000_000i64..4_102_444_800i64,
            nanos in 0u32..1_000_000_000u32,
        ) {
            let settings = VaultSettings {
                account_name: account.clone(),
                account_url: if trailing_slash {
                    format!("https://{host}.blob.core.windows.net/")
                } else {
                    format!("https://{host}.blob.core.windows.net")
                },
                account_key: "dGVzdC1rZXk=".to_string(),
            };
            let record = DocumentRecord {
                document_id: uuid::Uuid::new_v4(),
                blob_container: container.clone(),
                blob_path: blob_path.clone(),
            };
            let now = DateTime::<Utc>::from_timestamp(secs_since_epoch, nanos).unwrap();

            let captured = Arc::new(Mutex::new(None::<CapturedRequest>));
            let sink = Arc::clone(&captured);
            let scripted_token = token.clone();
            let signer: SasSigner = Arc::new(move |req: &SasRequest<'_>| {
                *sink.lock().unwrap() = Some(CapturedRequest {
                    account_name: req.account_name.to_string(),
                    container: req.container.to_string(),
                    blob_path: req.blob_path.to_string(),
                    read_only: req.read_only,
                    ttl_minutes: req.ttl_minutes(),
                });
                Ok(scripted_token.clone())
            });

            let (url, expires_at) =
                mint_read_sas(&record, &settings, now, &signer).unwrap();

            let cap = captured.lock().unwrap().clone().expect("signer invoked");
            prop_assert!(cap.read_only, "permission must be read-only");
            prop_assert_eq!(cap.ttl_minutes, SAS_TTL_MINUTES, "TTL == 15 min");
            prop_assert_eq!(cap.account_name, account);
            prop_assert_eq!(cap.container, container.clone(), "single-blob resource");
            prop_assert_eq!(cap.blob_path, blob_path.clone(), "single-blob resource");
            prop_assert_eq!(
                url,
                format!(
                    "https://{host}.blob.core.windows.net/{container}/{blob_path}?{token}"
                ),
                "URL composition parity"
            );
            prop_assert_eq!(
                (expires_at - now).num_seconds(),
                SAS_TTL_MINUTES * 60,
                "expires_at == issue time + 15 min"
            );
        }

        #[test]
        fn load_settings_fail_fast_names_first_missing_variable(victim_idx in 0usize..3usize) {
            let _guard = env_lock();
            clear_vault_env();
            std::env::set_var(AZURE_STORAGE_ACCOUNT_NAME_ENV, "vaultacct");
            std::env::set_var(AZURE_STORAGE_ACCOUNT_URL_ENV, "https://vaultacct.blob.core.windows.net");
            std::env::set_var(AZURE_STORAGE_ACCOUNT_KEY_ENV, "dGVzdC1rZXk=");

            let victim = AZURE_VARS[victim_idx];
            std::env::remove_var(victim);
            let err = load_vault_settings().unwrap_err();
            prop_assert_eq!(err.0, format!("{victim} is not configured"));

            // An empty value counts as absent too (fail-fast posture).
            std::env::set_var(victim, "   ");
            let err = load_vault_settings().unwrap_err();
            prop_assert_eq!(err.0, format!("{victim} is not configured"));
        }
    }

    #[test]
    fn settings_debug_redacts_account_key() {
        let _guard = env_lock();
        clear_vault_env();
        let secret = "super-secret-key-material";
        std::env::set_var(AZURE_STORAGE_ACCOUNT_NAME_ENV, "vaultacct");
        std::env::set_var(
            AZURE_STORAGE_ACCOUNT_URL_ENV,
            "https://vaultacct.blob.core.windows.net",
        );
        std::env::set_var(AZURE_STORAGE_ACCOUNT_KEY_ENV, secret);

        let settings = load_vault_settings().unwrap();
        let rendered = format!("{settings:?}");
        assert!(rendered.contains("<redacted>"), "{rendered}");
        assert!(
            !rendered.contains(secret),
            "key leaked via Debug: {rendered}"
        );

        clear_vault_env();
    }

    #[test]
    fn chrono_to_time_expiry_conversion_is_lossless_at_second_granularity() {
        let t = DateTime::<Utc>::from_timestamp(1_760_000_000, 999_999_999).unwrap();
        let converted = to_offset_datetime(t);
        assert_eq!(converted.unix_timestamp(), t.timestamp());
    }
}
