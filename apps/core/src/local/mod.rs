//! Local/desktop runtime — everything the ledger needs to run on the user's
//! own machine, offline, with one loopback HTTP perimeter.
//!
//! The desktop app (Tauri), the headless `ledgermind-local` binary, and the
//! `ledgermind-mcp` stdio server all share this module:
//!
//! * [`LocalContext`] — the resolved local identity (fixed user uuid, the
//!   bootstrap seed tenant, the full local scope set) plus filesystem layout.
//! * Data root: `LEDGERMIND_DATA_DIR` or the platform data dir
//!   (`~/.local/share/ledger-mind`, `%LOCALAPPDATA%\LedgerMind`,
//!   `~/Library/Application Support/ledger-mind`).
//! * The JWT signing secret lives at `<data>/local-signing-secret` (0600) —
//!   generated once so session tokens survive restarts without leaking.
//! * Cloud inference credentials live at `<data>/cloud-session.json`; they
//!   rebind the copilot LM at boot and via `/api/v1/local/cloud/connect`.
//!
//! The embedded-Postgres engine itself is behind `feature = "local"`
//! (`postgresql_embedded`); the context and HTTP surface compile everywhere
//! so `AppState` can carry the context unconditionally.

pub mod http;

#[cfg(feature = "local")]
pub mod embedded;

#[cfg(feature = "local")]
pub use embedded::{boot, run_server, LocalError, LocalOptions, LocalRuntime};

use std::path::{Path, PathBuf};

use serde_json::json;
use uuid::Uuid;

/// Fixed identity for the machine's owner. Single-user local mode: every
/// request acts as this subject inside the seeded tenant.
pub const LOCAL_USER_ID: &str = "11111111-1111-1111-1111-111111111111";
/// Issuer label recorded for locally provisioned workspaces.
pub const LOCAL_ISSUER: &str = "local";

/// Data-root override — highest precedence, used by tests and portable runs.
pub const DATA_DIR_ENV: &str = "LEDGERMIND_DATA_DIR";
/// Loopback HTTP port override (default [`DEFAULT_PORT`]).
pub const PORT_ENV: &str = "LEDGERMIND_LOCAL_PORT";
/// Prebuilt SPA bundle location override (`vite build` output).
pub const WEB_DIR_ENV: &str = "LEDGERMIND_WEB_DIR";
/// Marker other modules (and the web runtime config) can check.
pub const LOCAL_MODE_ENV: &str = "LEDGERMIND_LOCAL";

/// Default loopback port for the local server.
pub const DEFAULT_PORT: u16 = 8480;

/// Cloud-LM env overrides — the hosted provider reads these first, then the
/// persisted `cloud-session.json` (see [`crate::copilot::lm`]).
pub const CLOUD_BASE_URL_ENV: &str = "LEDGERMIND_CLOUD_LM_BASE_URL";
pub const CLOUD_MODEL_ENV: &str = "LEDGERMIND_CLOUD_MODEL";
pub const CLOUD_TOKEN_ENV: &str = "LEDGERMIND_CLOUD_TOKEN";

/// Auth-issuer values surfaced to the SPA so its "Connect cloud account"
/// PKCE flow knows where to send the user (the issuer is never contacted by
/// core in local mode — only the browser, for the login).
pub const LOCAL_AUTH_ISSUER_ENV: &str = "LEDGERMIND_AUTH_ISSUER_URL";
pub const LOCAL_AUTH_CLIENT_ID_ENV: &str = "LEDGERMIND_AUTH_CLIENT_ID";
pub const LOCAL_AUTH_AUDIENCE_ENV: &str = "LEDGERMIND_AUTH_AUDIENCE";

/// Every scope the REST perimeter gates on — the local session token carries
/// the full set because the machine's owner is the tenant admin.
pub fn local_scopes() -> Vec<String> {
    [
        "ledger:read",
        "ledger:write",
        "tax:read",
        "tax:write",
        "media:read",
        "media:write",
        "copilot:write",
        "invoice:approve",
        "workspace:read",
        "workspace:write",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect()
}

/// Resolved local-runtime context carried on [`crate::AppState`].
#[derive(Debug, Clone)]
pub struct LocalContext {
    /// Persistent root (embedded PG data, media store, secrets).
    pub data_dir: PathBuf,
    /// Prebuilt SPA bundle dir (`index.html` + assets) if one was resolved.
    pub web_dir: Option<PathBuf>,
    /// Loopback port the HTTP perimeter is bound to.
    pub port: u16,
    /// Seed tenant the local user acts within.
    pub tenant_id: String,
    /// Tenant schema for search_path routing.
    pub schema_name: String,
    /// Human label shown in tenant pickers.
    pub tenant_label: String,
    /// The fixed local subject ([`LOCAL_USER_ID`]).
    pub user_id: String,
    /// Full local scope set ([`local_scopes`]).
    pub scopes: Vec<String>,
    /// Issuer label for workspace provisioning rows.
    pub issuer: String,
    /// Filesystem media root (`<data>/media`).
    pub media_root: PathBuf,
}

impl LocalContext {
    /// The context every local handler resolves to — equivalent to decoding
    /// a freshly minted session token.
    pub fn tenant_context(&self) -> crate::auth::TenantContext {
        crate::auth::TenantContext {
            user_id: self.user_id.clone(),
            tenant_id: self.tenant_id.clone(),
            schema_name: self.schema_name.clone(),
            scopes: self.scopes.clone(),
        }
    }

    /// `true` when a cloud session (file or env token) is present — status
    /// reporting only; the LM binding is established at boot/connect.
    pub fn cloud_connected(&self) -> bool {
        env_token().is_some() || self.cloud_session_path().exists()
    }

    pub fn cloud_session_path(&self) -> PathBuf {
        self.data_dir.join("cloud-session.json")
    }

    /// Sidecar directory for OCR extractions (`<data>/media/_extracted`).
    pub fn extracted_dir(&self) -> PathBuf {
        self.media_root.join("_extracted")
    }
}

/// Resolve the local data root: `LEDGERMIND_DATA_DIR` first, then the
/// platform convention.
pub fn data_dir() -> PathBuf {
    if let Ok(custom) = std::env::var(DATA_DIR_ENV) {
        let trimmed = custom.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    dirs::data_local_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("ledger-mind")
}

/// Read the persisted signing secret or generate it (0600 on unix).
///
/// A shared HS256 secret keeps locally minted session tokens valid across
/// restarts; it never leaves the machine and is worthless off the loopback
/// perimeter because the token only unlocks the owner's own data dir.
pub fn ensure_signing_secret(data_dir: &Path) -> std::io::Result<String> {
    let path = data_dir.join("local-signing-secret");
    if let Ok(existing) = std::fs::read_to_string(&path) {
        let trimmed = existing.trim();
        if trimmed.len() >= 32 {
            return Ok(trimmed.to_string());
        }
    }
    // 128 bits of entropy, twice → a 64-char hex secret.
    let secret = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
    std::fs::write(&path, &secret)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
    }
    Ok(secret)
}

/// Mint a 12h HS256 session token identical in shape to the compose-mode
/// `/dev/token` issuer (`sub` + `active_tenant_context` + `tenant_mappings`)
/// so the existing auth pipeline verifies it unchanged.
pub fn mint_session_token(
    local: &LocalContext,
    secret: &str,
) -> Result<String, jsonwebtoken::errors::Error> {
    let now = chrono::Utc::now().timestamp();
    let claims = json!({
        "sub": local.user_id,
        "iat": now,
        "exp": now + 12 * 3600,
        "active_tenant_context": local.tenant_id,
        "tenant_mappings": [{
            "tenant_id": local.tenant_id,
            "schema_name": local.schema_name,
            "scopes": local.scopes,
        }],
    });
    jsonwebtoken::encode(
        &jsonwebtoken::Header::new(jsonwebtoken::Algorithm::HS256),
        &claims,
        &jsonwebtoken::EncodingKey::from_secret(secret.as_bytes()),
    )
}

/// A verified local bearer → the fixed local context. Any token that
/// resolves under the data-dir secret describes the same single tenant.
pub fn resolve_local_context(
    token: &str,
    secret: &str,
) -> Result<crate::auth::TenantContext, crate::errors::AuthError> {
    crate::auth::resolve_tenant_context(token, secret)
}

fn env_token() -> Option<String> {
    std::env::var(CLOUD_TOKEN_ENV)
        .ok()
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
        .or_else(|| {
            std::env::var("LEDGERMIND_CLOUD_TOKEN_FILE")
                .ok()
                .and_then(|path| std::fs::read_to_string(path).ok())
                .map(|t| t.trim().to_string())
                .filter(|t| !t.is_empty())
        })
}

/// Persisted cloud session (written by `/api/v1/local/cloud/connect`).
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct CloudSession {
    /// Access token used as the hosted-LM bearer.
    pub token: String,
    #[serde(default)]
    pub base_url: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
}

impl CloudSession {
    pub fn load(data_dir: &Path) -> Option<CloudSession> {
        let raw = std::fs::read_to_string(data_dir.join("cloud-session.json")).ok()?;
        serde_json::from_str(&raw).ok()
    }

    pub fn save(&self, data_dir: &Path) -> std::io::Result<()> {
        let path = data_dir.join("cloud-session.json");
        std::fs::write(&path, serde_json::to_string_pretty(self).unwrap_or_default())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
        }
        Ok(())
    }

    pub fn clear(data_dir: &Path) {
        let _ = std::fs::remove_file(data_dir.join("cloud-session.json"));
    }

    /// Effective base URL — explicit value, env, or the LedgerMind cloud
    /// inference endpoint default.
    pub fn base_url(&self) -> String {
        self.base_url
            .clone()
            .or_else(|| std::env::var(CLOUD_BASE_URL_ENV).ok())
            .map(|v| v.trim().trim_end_matches('/').to_string())
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| "https://api.ledgermind.app/v1".to_string())
    }

    /// Effective model slug — explicit value, env, or the cloud default.
    pub fn model(&self) -> String {
        self.model
            .clone()
            .or_else(|| std::env::var(CLOUD_MODEL_ENV).ok())
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| "ledgermind-copilot".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_scopes_cover_every_gate() {
        let scopes = local_scopes();
        for gate in [
            "ledger:read",
            "ledger:write",
            "tax:read",
            "tax:write",
            "media:read",
            "media:write",
            "copilot:write",
            "workspace:read",
            "workspace:write",
        ] {
            assert!(scopes.iter().any(|s| s == gate), "missing {gate}");
        }
    }

    #[test]
    fn secret_persists_and_is_long() {
        let dir = std::env::temp_dir().join(format!("lm-local-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let first = ensure_signing_secret(&dir).unwrap();
        let second = ensure_signing_secret(&dir).unwrap();
        assert_eq!(first, second);
        assert!(first.len() >= 32);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn cloud_session_roundtrip() {
        let dir = std::env::temp_dir().join(format!("lm-cloud-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let session = CloudSession {
            token: "tok".into(),
            base_url: Some("https://llm.example/v1".into()),
            model: None,
        };
        session.save(&dir).unwrap();
        let loaded = CloudSession::load(&dir).unwrap();
        assert_eq!(loaded.token, "tok");
        assert_eq!(loaded.base_url(), "https://llm.example/v1");
        CloudSession::clear(&dir);
        assert!(CloudSession::load(&dir).is_none());
        std::fs::remove_dir_all(&dir).ok();
    }
}
