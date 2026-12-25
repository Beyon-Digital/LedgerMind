//! Local/desktop runtime — everything the ledger needs to run on the user's
//! own machine, offline, with one loopback HTTP perimeter.
//!
//! The desktop app (Tauri), the headless `ledgermind-local` binary, and the
//! `ledgermind-mcp` stdio server all share this module:
//!
//! * [`LocalContext`] — the resolved local identity (fixed user uuid, the
//!   bootstrap seed tenant, the full local scope set) plus filesystem layout.
//! * Data root: `LEDGERMIND_DATA_DIR` or the platform data dir — the same
//!   `app_local_data_dir()` the Tauri identifier resolves to
//!   (`~/.local/share/app.ledgermind.desktop`,
//!   `%LOCALAPPDATA%\app.ledgermind.desktop`,
//!   `~/Library/Application Support/app.ledgermind.desktop`).
//! * Session tokens need the per-launch secret ([`launch`]); the signing key
//!   is made at each boot and kept in memory (ADR-0016 §6).
//! * Cloud inference credentials live at `<data>/cloud-session.json`, sealed
//!   when the desktop shell hands over its keychain key ([`tokens`]); they
//!   rebind the copilot LM at boot and via `/api/v1/local/cloud/connect`.
//!
//! The embedded-Postgres engine itself is behind `feature = "local"`
//! (`postgresql_embedded`); the context and HTTP surface compile everywhere
//! so `AppState` can carry the context unconditionally.

pub mod books;
pub mod gmail;
pub mod http;
pub mod launch;
pub mod refresh;
pub mod tokens;
pub mod workspaces;

#[cfg(feature = "local")]
pub mod embedded;

#[cfg(feature = "local")]
mod postgres_paths;

#[cfg(feature = "local")]
pub use embedded::{boot, run_server, LocalError, LocalOptions, LocalRuntime};

use std::path::{Path, PathBuf};

use serde_json::json;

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
/// Where a signed-in local workspace sends AI calls: the hosted, metered relay
/// (`copilot::relay`). Override with [`CLOUD_BASE_URL_ENV`] for another host.
pub const DEFAULT_CLOUD_BASE_URL: &str = "https://api.ledgerminds.site/api/v2/relay";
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
///
/// Also unions every capability the command-authority registry can gate on
/// (`invoice:issue`, `bill:post`, `party:write`, `payment:*`, `period:*`, …)
/// so the single-user environment can exercise the full command surface; the
/// union is derived from the policy table so it cannot drift.
pub fn local_scopes() -> Vec<String> {
    let mut scopes: Vec<String> = [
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
    .collect();
    scopes.extend(
        crate::finance::commands::authority::all_capabilities()
            .iter()
            .map(|s| s.to_string()),
    );
    scopes.sort();
    scopes.dedup();
    scopes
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
    /// This boot's launch and MCP secrets.
    pub auth: launch::LocalAuth,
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
        env_token().is_some()
            || CloudSession::load(&self.data_dir).is_some_and(|s| !s.expired(unix_now()))
    }

    /// The person signed in once but the token lapsed and could not be
    /// renewed: the app asks them to sign in again.
    pub fn cloud_expired(&self) -> bool {
        if env_token().is_some() {
            return false;
        }
        // A sign-in this runtime cannot open is over, as far as the person is
        // concerned: signing in again replaces it.
        tokens::read(&self.data_dir, tokens::CLOUD) == tokens::Saved::Locked
            || CloudSession::load(&self.data_dir).is_some_and(|s| s.expired(unix_now()))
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
/// platform convention. The fallback matches the Tauri shell's
/// `app_local_data_dir()` (`$XDG_DATA_HOME/app.ledgermind.desktop`,
/// `%APPDATA%\\app.ledgermind.desktop`, `~/Library/Application Support/
/// app.ledgermind.desktop`) so the desktop app, `ledgermind-local`, and
/// `ledgermind-mcp` all share one vault by default.
pub fn data_dir() -> PathBuf {
    if let Ok(custom) = std::env::var(DATA_DIR_ENV) {
        let trimmed = custom.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    dirs::data_local_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("app.ledgermind.desktop")
}

/// Write `contents` to `path` with owner-only mode applied at creation —
/// the window between "file exists" and "chmod 0600" never opens.
fn write_secret(path: &Path, contents: &str) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(path)?
            .write_all(contents.as_bytes())
    }
    #[cfg(not(unix))]
    {
        std::fs::write(path, contents)
    }
}

/// Re-assert 0600 on every secret file that already exists — covers files
/// written by third-party code (zonky's `.pgpass`) and data dirs created
/// before create-time modes were applied.
#[cfg(feature = "local")]
pub(crate) fn tighten_secret_perms(data_dir: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for rel in [
            launch::LAUNCH_FILE,
            launch::MCP_SECRET_FILE,
            "cloud-session.json",
            "gmail-session.json",
            "pg-credentials.json",
            "pg/.pgpass",
        ] {
            let path = data_dir.join(rel);
            if path.is_file() {
                let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = data_dir;
    }
}

/// Mint a 12h HS256 session token identical in shape to the compose-mode
/// `/dev/token` issuer (`sub` + `active_tenant_context` + `tenant_mappings`)
/// so the existing auth pipeline verifies it unchanged.
pub fn mint_session_token(
    local: &LocalContext,
    secret: &str,
) -> Result<String, jsonwebtoken::errors::Error> {
    mint_session_token_for(
        local,
        secret,
        &[workspaces::LocalWorkspace {
            tenant_id: local.tenant_id.clone(),
            schema_name: local.schema_name.clone(),
            label: local.tenant_label.clone(),
            scopes: local.scopes.clone(),
        }],
    )
}

/// A session token that reaches every one of `workspaces`; the boot workspace
/// stays the active one.
pub fn mint_session_token_for(
    local: &LocalContext,
    secret: &str,
    workspaces: &[workspaces::LocalWorkspace],
) -> Result<String, jsonwebtoken::errors::Error> {
    let now = chrono::Utc::now().timestamp();
    let mappings: Vec<_> = workspaces
        .iter()
        .map(|w| {
            json!({
                "tenant_id": w.tenant_id,
                "schema_name": w.schema_name,
                "scopes": w.scopes,
            })
        })
        .collect();
    let claims = json!({
        "sub": local.user_id,
        "iat": now,
        "exp": now + 12 * 3600,
        "active_tenant_context": local.tenant_id,
        "tenant_mappings": mappings,
    });
    jsonwebtoken::encode(
        &jsonwebtoken::Header::new(jsonwebtoken::Algorithm::HS256),
        &claims,
        &jsonwebtoken::EncodingKey::from_secret(secret.as_bytes()),
    )
}

/// Mint a token that opens `/mcp` and nothing else: it carries the same claims
/// as a session token but is signed with this boot's MCP key, which no other
/// route verifies.
pub fn mint_mcp_token(local: &LocalContext) -> Result<String, jsonwebtoken::errors::Error> {
    mint_session_token(local, local.auth.mcp_key())
}

/// A verified local bearer → the fixed local context. Any token that
/// resolves under the data-dir secret describes the same single tenant.
pub fn resolve_local_context(
    token: &str,
    secret: &str,
) -> Result<crate::auth::TenantContext, crate::errors::AuthError> {
    resolve_local_context_for(token, secret, None)
}

/// [`resolve_local_context`] for a chosen workspace (`x-tenant-id`); it must be
/// one of the token's mappings, otherwise the request is refused.
pub fn resolve_local_context_for(
    token: &str,
    secret: &str,
    requested_tenant: Option<&str>,
) -> Result<crate::auth::TenantContext, crate::errors::AuthError> {
    crate::auth::resolve_tenant_context(token, secret, requested_tenant)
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

/// The model settings a durable Copilot run uses in local mode: an operator's
/// (admin console or environment) when there is one, else the connected cloud
/// account.
pub fn run_lm_settings(data_dir: &Path) -> Option<crate::copilot::lm::LMSettings> {
    crate::copilot::lm::effective_lm_settings()
        .ok()
        .or_else(|| {
            CloudSession::load(data_dir)
                .filter(|session| !session.expired(unix_now()))
                .map(|session| session.lm_settings())
        })
}

/// Seconds since the Unix epoch.
pub fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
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
    /// The model reads images. Without it the screen tool is not offered
    /// (ADR-0016); `LEDGERMIND_CLOUD_VISION=1` says the same.
    #[serde(default)]
    pub vision: Option<bool>,
    /// Lets core renew `token` without the person signing in again.
    #[serde(default)]
    pub refresh_token: Option<String>,
    /// When `token` stops working (unix seconds). `None` for a key that does
    /// not expire.
    #[serde(default)]
    pub expires_at: Option<i64>,
}

impl CloudSession {
    /// The access token has run out and nothing renewed it.
    pub fn expired(&self, now: i64) -> bool {
        self.expires_at.is_some_and(|at| at <= now)
    }

    pub fn load(data_dir: &Path) -> Option<CloudSession> {
        match tokens::read(data_dir, tokens::CLOUD) {
            tokens::Saved::Open(raw) => serde_json::from_str(&raw).ok(),
            tokens::Saved::Nothing | tokens::Saved::Locked => None,
        }
    }

    pub fn save(&self, data_dir: &Path) -> std::io::Result<()> {
        tokens::write(
            data_dir,
            tokens::CLOUD,
            &serde_json::to_string_pretty(self).unwrap_or_default(),
        )
    }

    pub fn clear(data_dir: &Path) {
        let _ = std::fs::remove_file(data_dir.join("cloud-session.json"));
    }

    /// The session as provider settings.
    pub fn lm_settings(&self) -> crate::copilot::lm::LMSettings {
        let vision = self.vision.or_else(|| {
            std::env::var("LEDGERMIND_CLOUD_VISION")
                .ok()
                .map(|v| matches!(v.trim(), "1" | "true" | "yes" | "on"))
        });
        use crate::copilot::lm::WireApi;
        // Anthropic is spoken to in its own API, as the hosted service does;
        // every other address is treated as OpenAI-compatible.
        let anthropic = reqwest::Url::parse(&self.base_url())
            .is_ok_and(|url| url.host_str() == Some("api.anthropic.com"));
        let wire = if anthropic {
            WireApi::AnthropicMessages
        } else {
            WireApi::ChatCompletions
        };
        crate::copilot::lm::hosted_settings(self.base_url(), self.model(), self.token.clone())
            .with_wire_api(wire)
            .with_limits(
                None,
                None,
                crate::copilot::lm::ProviderCapabilities {
                    vision,
                    ..Default::default()
                },
            )
    }

    /// Effective base URL — explicit value, env, or the LedgerMind cloud
    /// inference endpoint default.
    pub fn base_url(&self) -> String {
        self.base_url
            .clone()
            .or_else(|| std::env::var(CLOUD_BASE_URL_ENV).ok())
            .map(|v| v.trim().trim_end_matches('/').to_string())
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| DEFAULT_CLOUD_BASE_URL.to_string())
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
    use proptest::prelude::*;
    use uuid::Uuid;

    #[test]
    fn anthropic_is_spoken_to_in_its_own_api() {
        use crate::copilot::lm::WireApi;
        let wire = |base_url: &str| {
            let session = CloudSession {
                token: "t".into(),
                base_url: Some(base_url.into()),
                model: Some("m".into()),
                vision: None,
                refresh_token: None,
                expires_at: None,
            };
            session.lm_settings().wire_api()
        };
        assert_eq!(
            wire("https://api.anthropic.com/v1"),
            WireApi::AnthropicMessages
        );
        for other in [
            "https://api.openai.com/v1",
            "https://openrouter.ai/api/v1",
            "http://127.0.0.1:11434/v1",
            "https://api.anthropic.com.example.net/v1",
        ] {
            assert_eq!(wire(other), WireApi::ChatCompletions, "{other}");
        }
    }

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
    fn cloud_session_roundtrip() {
        let dir = std::env::temp_dir().join(format!("lm-cloud-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let session = CloudSession {
            token: "tok".into(),
            base_url: Some("https://llm.example/v1".into()),
            model: None,
            vision: None,
            refresh_token: None,
            expires_at: None,
        };
        session.save(&dir).unwrap();
        let loaded = CloudSession::load(&dir).unwrap();
        assert_eq!(loaded.token, "tok");
        assert_eq!(loaded.base_url(), "https://llm.example/v1");
        // Durable runs can use the connected account.
        assert!(run_lm_settings(&dir).is_some());
        CloudSession::clear(&dir);
        assert!(CloudSession::load(&dir).is_none());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn default_cloud_endpoint_is_the_hosted_relay_over_https() {
        // The hosted client appends `/chat/completions` to this base.
        assert_eq!(
            DEFAULT_CLOUD_BASE_URL,
            "https://api.ledgerminds.site/api/v2/relay"
        );
    }

    #[test]
    fn a_lapsed_cloud_sign_in_is_not_connected_and_serves_no_model() {
        let dir = std::env::temp_dir().join(format!("lm-lapsed-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut ctx = context("7d444840-9dc0-11d1-b245-5ffdce74fad2");
        ctx.data_dir = dir.clone();
        let save = |expires_at: Option<i64>| {
            CloudSession {
                token: "tok".into(),
                base_url: None,
                model: None,
                vision: None,
                refresh_token: None,
                expires_at,
            }
            .save(&dir)
            .unwrap();
        };

        save(Some(unix_now() + 3600));
        assert!(ctx.cloud_connected() && !ctx.cloud_expired());
        assert!(run_lm_settings(&dir).is_some());

        save(Some(unix_now() - 1));
        assert!(!ctx.cloud_connected(), "must not say connected");
        assert!(ctx.cloud_expired());
        assert!(
            run_lm_settings(&dir).is_none(),
            "an expired token serves no run"
        );

        save(None);
        assert!(ctx.cloud_connected() && !ctx.cloud_expired());
        std::fs::remove_dir_all(&dir).ok();
    }

    fn context(tenant_id: &str) -> LocalContext {
        LocalContext {
            data_dir: PathBuf::from("/tmp"),
            web_dir: None,
            port: 0,
            tenant_id: tenant_id.to_string(),
            schema_name: format!("tenant_{}", tenant_id.replace('-', "_")),
            tenant_label: "t".into(),
            user_id: LOCAL_USER_ID.into(),
            scopes: local_scopes(),
            issuer: LOCAL_ISSUER.into(),
            media_root: PathBuf::from("/tmp"),
            auth: launch::LocalAuth::new(None).unwrap(),
        }
    }

    // Property 1 (local-desktop): a minted session token resolves to the
    // same tenant with the full local scope set under its signing secret,
    // and never resolves under a different secret.
    // Validates: Requirements 2.3, 2.4.
    proptest! {
        #![proptest_config(ProptestConfig::with_cases(128))]

        #[test]
        fn minted_token_roundtrips_and_rejects_wrong_secret(
            secret in "[a-zA-Z0-9]{32,64}",
            wrong_secret in "[a-zA-Z0-9]{32,64}",
            tenant in "[a-f0-9]{8}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{12}",
        ) {
            let ctx = context(&tenant);
            let token = mint_session_token(&ctx, &secret).unwrap();
            let resolved = resolve_local_context(&token, &secret)
                .unwrap_or_else(|e| panic!("resolve failed: {e}"));
            prop_assert_eq!(resolved.tenant_id, tenant.clone());
            for gate in ["ledger:read", "ledger:write", "tax:read", "tax:write",
                         "media:read", "media:write", "copilot:write",
                         "workspace:read", "workspace:write"] {
                prop_assert!(
                    resolved.scopes.iter().any(|s| s == gate),
                    "resolved context missing scope {gate}"
                );
            }
            prop_assume!(secret != wrong_secret);
            prop_assert!(
                resolve_local_context(&token, &wrong_secret).is_err(),
                "token resolved under a foreign secret"
            );
        }
    }
}
