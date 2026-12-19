//! Keeps a signed-in local workspace's cloud access token alive.
//!
//! The sign-in issuer hands out short-lived access tokens. Core stores the
//! refresh token beside the access token (`cloud-session.json`, 0600) and
//! renews before expiry. When the issuer refuses the refresh the session is
//! marked signed out, so the app asks the person to sign in again instead of
//! saying "connected" while every Copilot call fails.

use std::path::Path;

use super::CloudSession;

/// Where and as whom to ask for a new access token.
#[derive(Debug, Clone)]
pub struct RefreshConfig {
    pub token_url: String,
    pub client_id: String,
    pub audience: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefreshOutcome {
    /// Nothing to do: the token is fresh, has no expiry, or is already signed out.
    NotNeeded,
    /// A new access token was stored; rebind the model.
    Refreshed,
    /// The issuer could not be reached; the session is kept for a retry.
    Unavailable,
    /// The issuer refused the refresh token; the person must sign in again.
    SignedOut,
}

impl RefreshConfig {
    /// The issuer the sign-in screen already uses (`LEDGERMIND_AUTH_*`).
    /// `None` when sign-in is not configured, or the issuer is not https
    /// (http only for loopback), so a refresh token never leaves over a
    /// cleartext link.
    pub fn from_env() -> Option<Self> {
        let issuer = std::env::var(super::LOCAL_AUTH_ISSUER_ENV).ok()?;
        let client_id = std::env::var(super::LOCAL_AUTH_CLIENT_ID_ENV).ok()?;
        let token_url = format!("{}/oauth/token", issuer.trim().trim_end_matches('/'));
        if client_id.trim().is_empty() || !super::http::allowed_base_url(&token_url) {
            return None;
        }
        Some(Self {
            token_url,
            client_id: client_id.trim().to_string(),
            audience: std::env::var(super::LOCAL_AUTH_AUDIENCE_ENV)
                .ok()
                .filter(|v| !v.trim().is_empty()),
        })
    }
}

#[derive(serde::Deserialize)]
struct TokenReply {
    access_token: String,
    #[serde(default)]
    refresh_token: Option<String>,
    #[serde(default)]
    expires_in: Option<i64>,
}

/// Lifetime assumed when the issuer omits `expires_in`, and its upper bound.
const DEFAULT_LIFETIME_SECS: i64 = 3600;
const MAX_LIFETIME_SECS: i64 = 24 * 3600;

/// When a freshly issued token stops working. `None` for a key with no
/// stated lifetime and no refresh token (a pasted API key).
pub fn expiry_for(now: i64, expires_in: Option<i64>, has_refresh_token: bool) -> Option<i64> {
    if expires_in.is_none() && !has_refresh_token {
        return None;
    }
    Some(
        now + expires_in
            .unwrap_or(DEFAULT_LIFETIME_SECS)
            .clamp(60, MAX_LIFETIME_SECS),
    )
}

/// Renew the stored session when its token expires within `lead_secs`.
pub async fn refresh_if_due(
    data_dir: &Path,
    config: &RefreshConfig,
    now: i64,
    lead_secs: i64,
) -> RefreshOutcome {
    let Some(mut session) = CloudSession::load(data_dir) else {
        return RefreshOutcome::NotNeeded;
    };
    let (Some(expires_at), Some(refresh_token)) =
        (session.expires_at, session.refresh_token.clone())
    else {
        return RefreshOutcome::NotNeeded;
    };
    if expires_at - now > lead_secs {
        return RefreshOutcome::NotNeeded;
    }

    let mut form = reqwest::Url::parse("http://form.invalid/").expect("static url");
    {
        let mut pairs = form.query_pairs_mut();
        pairs
            .append_pair("grant_type", "refresh_token")
            .append_pair("refresh_token", &refresh_token)
            .append_pair("client_id", &config.client_id);
        if let Some(audience) = &config.audience {
            pairs.append_pair("resource", audience);
        }
    }
    let body = form.query().unwrap_or_default().to_string();

    let client = match reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(10))
        .redirect(reqwest::redirect::Policy::none())
        .build()
    {
        Ok(client) => client,
        Err(_) => return RefreshOutcome::Unavailable,
    };
    let response = match client
        .post(&config.token_url)
        .header("content-type", "application/x-www-form-urlencoded")
        .body(body)
        .send()
        .await
    {
        Ok(response) => response,
        Err(_) => return RefreshOutcome::Unavailable,
    };

    let status = response.status();
    if status == reqwest::StatusCode::BAD_REQUEST || status == reqwest::StatusCode::UNAUTHORIZED {
        // The issuer will never accept this refresh token again.
        session.refresh_token = None;
        session.expires_at = Some(expires_at.min(now));
        return match session.save(data_dir) {
            Ok(()) => RefreshOutcome::SignedOut,
            Err(_) => RefreshOutcome::Unavailable,
        };
    }
    if !status.is_success() {
        return RefreshOutcome::Unavailable;
    }
    let Ok(reply) = response.json::<TokenReply>().await else {
        return RefreshOutcome::Unavailable;
    };
    if reply.access_token.trim().is_empty() {
        return RefreshOutcome::Unavailable;
    }
    session.token = reply.access_token.trim().to_string();
    // A rotated refresh token replaces the old one; an omitted one stays.
    if let Some(next) = reply.refresh_token.filter(|t| !t.trim().is_empty()) {
        session.refresh_token = Some(next.trim().to_string());
    }
    session.expires_at = expiry_for(now, reply.expires_in, true);
    match session.save(data_dir) {
        Ok(()) => RefreshOutcome::Refreshed,
        Err(_) => RefreshOutcome::Unavailable,
    }
}

/// Renew this far ahead of expiry, so a call never starts on a dying token.
const LEAD_SECS: i64 = 300;
/// How often the background task looks at the stored session.
const CHECK_EVERY: std::time::Duration = std::time::Duration::from_secs(30);

/// One pass: renew if due, then bring the live model binding in line with
/// what is stored. Used at boot and by the background task.
pub async fn renew_and_rebind(data_dir: &Path, config: &RefreshConfig) -> RefreshOutcome {
    let outcome = refresh_if_due(data_dir, config, super::unix_now(), LEAD_SECS).await;
    match outcome {
        RefreshOutcome::Refreshed => {
            if let Some(session) = CloudSession::load(data_dir) {
                crate::copilot::lm::configure_lm(&session.lm_settings()).await;
            }
        }
        RefreshOutcome::SignedOut => {
            // Drop the dead binding; an operator's env provider still wins.
            crate::copilot::lm::unbind_lm();
            let _ = crate::copilot::lm::bind_from_env_lenient().await;
            tracing::warn!("cloud sign-in expired and could not be renewed; sign in again");
        }
        RefreshOutcome::Unavailable => {
            tracing::warn!("cloud sign-in could not be renewed yet; will retry");
        }
        RefreshOutcome::NotNeeded => {}
    }
    outcome
}

/// Keep the session renewed for as long as the runtime is up. Does nothing
/// when sign-in is not configured (there is no issuer to ask).
pub fn spawn_refresh_loop(data_dir: std::path::PathBuf) {
    let Some(config) = RefreshConfig::from_env() else {
        return;
    };
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(CHECK_EVERY).await;
            renew_and_rebind(&data_dir, &config).await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{extract::State, http::StatusCode, routing::post, Json, Router};
    use serde_json::{json, Value};
    use std::sync::{Arc, Mutex};
    use uuid::Uuid;

    const NOW: i64 = 1_800_000_000;

    #[derive(Clone)]
    struct Issuer {
        status: StatusCode,
        reply: Value,
        seen: Arc<Mutex<Vec<String>>>,
    }

    async fn token(State(issuer): State<Issuer>, body: String) -> (StatusCode, Json<Value>) {
        issuer.seen.lock().unwrap().push(body);
        (issuer.status, Json(issuer.reply.clone()))
    }

    /// A loopback stand-in for the sign-in issuer's token endpoint.
    async fn issuer(status: StatusCode, reply: Value) -> (RefreshConfig, Arc<Mutex<Vec<String>>>) {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let app = Router::new()
            .route("/oauth/token", post(token))
            .with_state(Issuer {
                status,
                reply,
                seen: seen.clone(),
            });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let config = RefreshConfig {
            token_url: format!("http://{addr}/oauth/token"),
            client_id: "desktop-client".into(),
            audience: Some("https://api.example/".into()),
        };
        (config, seen)
    }

    fn stored(expires_at: Option<i64>, refresh: Option<&str>) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("lm-refresh-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        CloudSession {
            token: "old-access".into(),
            base_url: None,
            model: None,
            vision: None,
            refresh_token: refresh.map(str::to_string),
            expires_at,
        }
        .save(&dir)
        .unwrap();
        dir
    }

    #[test]
    fn a_sign_in_token_gets_an_expiry_and_a_pasted_key_does_not() {
        // Sign-in tokens report a lifetime; clamp absurd values.
        assert_eq!(expiry_for(NOW, Some(900), false), Some(NOW + 900));
        assert_eq!(expiry_for(NOW, Some(5), false), Some(NOW + 60));
        assert_eq!(expiry_for(NOW, Some(10_000_000), true), Some(NOW + 86_400));
        // A refresh token with no stated lifetime still gets the default.
        assert_eq!(expiry_for(NOW, None, true), Some(NOW + 3600));
        // A pasted API key has neither: it never expires on its own.
        assert_eq!(expiry_for(NOW, None, false), None);
    }

    #[tokio::test]
    async fn an_expiring_token_is_renewed_and_the_rotated_refresh_token_kept() {
        let (config, seen) = issuer(
            StatusCode::OK,
            json!({"access_token": "new-access", "refresh_token": "r2", "expires_in": 3600}),
        )
        .await;
        let dir = stored(Some(NOW + 30), Some("r1"));

        let outcome = refresh_if_due(&dir, &config, NOW, 120).await;

        assert_eq!(outcome, RefreshOutcome::Refreshed);
        let session = CloudSession::load(&dir).unwrap();
        assert_eq!(session.token, "new-access");
        assert_eq!(session.refresh_token.as_deref(), Some("r2"));
        assert_eq!(session.expires_at, Some(NOW + 3600));
        let body = seen.lock().unwrap().join("\n");
        assert!(body.contains("grant_type=refresh_token"), "{body}");
        assert!(body.contains("refresh_token=r1"), "{body}");
        assert!(body.contains("client_id=desktop-client"), "{body}");
        assert!(body.contains("resource="), "{body}");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[tokio::test]
    async fn a_fresh_token_or_one_without_expiry_never_calls_the_issuer() {
        let (config, seen) = issuer(StatusCode::OK, json!({})).await;
        let fresh = stored(Some(NOW + 3600), Some("r1"));
        let keyed = stored(None, None);

        assert_eq!(
            refresh_if_due(&fresh, &config, NOW, 120).await,
            RefreshOutcome::NotNeeded
        );
        assert_eq!(
            refresh_if_due(&keyed, &config, NOW, 120).await,
            RefreshOutcome::NotNeeded
        );
        assert!(seen.lock().unwrap().is_empty());
        std::fs::remove_dir_all(&fresh).ok();
        std::fs::remove_dir_all(&keyed).ok();
    }

    #[tokio::test]
    async fn a_refused_refresh_signs_the_session_out() {
        let (config, _) = issuer(StatusCode::BAD_REQUEST, json!({"error": "invalid_grant"})).await;
        let dir = stored(Some(NOW + 30), Some("r1"));

        let outcome = refresh_if_due(&dir, &config, NOW, 120).await;

        assert_eq!(outcome, RefreshOutcome::SignedOut);
        let session = CloudSession::load(&dir).unwrap();
        assert!(
            session.refresh_token.is_none(),
            "a dead refresh token is dropped"
        );
        assert!(session.expired(NOW + 31), "the app must not say connected");
        // Asking again does not hammer the issuer.
        assert_eq!(
            refresh_if_due(&dir, &config, NOW + 31, 120).await,
            RefreshOutcome::NotNeeded
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[tokio::test]
    async fn an_unreachable_issuer_keeps_the_session_for_a_retry() {
        let (config, _) = issuer(StatusCode::SERVICE_UNAVAILABLE, json!({})).await;
        let dir = stored(Some(NOW + 30), Some("r1"));

        let outcome = refresh_if_due(&dir, &config, NOW, 120).await;

        assert_eq!(outcome, RefreshOutcome::Unavailable);
        let session = CloudSession::load(&dir).unwrap();
        assert_eq!(session.refresh_token.as_deref(), Some("r1"));
        assert_eq!(session.token, "old-access");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[tokio::test]
    async fn an_expiring_token_with_no_refresh_token_is_signed_out_once_it_lapses() {
        let (config, seen) = issuer(StatusCode::OK, json!({})).await;
        let dir = stored(Some(NOW + 30), None);

        assert_eq!(
            refresh_if_due(&dir, &config, NOW, 120).await,
            RefreshOutcome::NotNeeded
        );
        assert!(seen.lock().unwrap().is_empty());
        assert!(CloudSession::load(&dir).unwrap().expired(NOW + 31));
        std::fs::remove_dir_all(&dir).ok();
    }
}
