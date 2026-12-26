//! Local, read-only Gmail discovery. OAuth credentials stay in owner-only files.
//! No message modification, external URL fetch, or automatic finance write.
use super::{http::require_local_auth, LocalContext};
use crate::{finance::commands::digest, AppState};
use axum::{
    extract::{Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};
const SCOPE: &str = "https://www.googleapis.com/auth/gmail.readonly";
struct Pending {
    verifier: String,
    created: Instant,
    redirect: String,
    data_dir: std::path::PathBuf,
}
static PENDING: OnceLock<Mutex<HashMap<String, Pending>>> = OnceLock::new();
static SESSION_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
#[derive(Serialize, Deserialize)]
struct Session {
    refresh_token: String,
}
fn fail(status: StatusCode, message: &str) -> Response {
    (status, Json(json!({"error":{"message":message}}))).into_response()
}
fn failure(status: StatusCode, message: &str) -> Box<Response> {
    Box::new(fail(status, message))
}
fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .expect("valid Gmail HTTP configuration")
}
fn auth<'a>(state: &'a AppState, headers: &HeaderMap) -> Result<&'a LocalContext, Box<Response>> {
    let local = state.local.as_deref().ok_or_else(|| {
        failure(
            StatusCode::NOT_FOUND,
            "Local Gmail import is unavailable on this server",
        )
    })?;
    if let Some(r) = require_local_auth(local, headers) {
        return Err(Box::new(r));
    }
    Ok(local)
}
fn config() -> Result<(String, String), Box<Response>> {
    let id = std::env::var("LEDGERMIND_GMAIL_CLIENT_ID").unwrap_or_default();
    if id.is_empty() {
        return Err(failure(
            StatusCode::SERVICE_UNAVAILABLE,
            "Gmail is not configured. Set the Google desktop OAuth client ID on the local runtime.",
        ));
    }
    Ok((
        id,
        std::env::var("LEDGERMIND_GMAIL_CLIENT_SECRET").unwrap_or_default(),
    ))
}
async fn status(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let local = match auth(&state, &headers) {
        Ok(v) => v,
        Err(r) => return *r,
    };
    Json(json!({"configured":config().is_ok(),"connected":matches!(super::tokens::read(&local.data_dir, super::tokens::GMAIL), super::tokens::Saved::Open(_)),"scope":"gmail.readonly"})).into_response()
}
async fn connect(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let local = match auth(&state, &headers) {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let (id, _) = match config() {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let verifier = format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    );
    let state_id = uuid::Uuid::new_v4().to_string();
    let redirect = format!(
        "http://127.0.0.1:{}/api/v1/local/gmail/callback",
        local.port
    );
    let challenge = URL_SAFE_NO_PAD.encode(digest::sha256(verifier.as_bytes()));
    let mut url = reqwest::Url::parse("https://accounts.google.com/o/oauth2/v2/auth")
        .expect("static OAuth URL");
    url.query_pairs_mut().extend_pairs([
        ("client_id", id.as_str()),
        ("redirect_uri", redirect.as_str()),
        ("response_type", "code"),
        ("scope", SCOPE),
        ("state", state_id.as_str()),
        ("code_challenge", challenge.as_str()),
        ("code_challenge_method", "S256"),
        ("access_type", "offline"),
        ("prompt", "consent"),
    ]);
    let mut pending = PENDING
        .get_or_init(Default::default)
        .lock()
        .expect("OAuth state lock");
    pending.retain(|_, p| p.created.elapsed() < Duration::from_secs(600));
    if pending.len() > 16 {
        return fail(
            StatusCode::TOO_MANY_REQUESTS,
            "Finish an existing Gmail connection first",
        );
    }
    pending.insert(
        state_id,
        Pending {
            verifier,
            redirect,
            created: Instant::now(),
            data_dir: local.data_dir.clone(),
        },
    );
    // Open only this server-built Google authorization URL in the system browser.
    // No shell, caller-supplied URL, or embedded OAuth user agent is involved.
    let mut opener = if cfg!(target_os = "macos") {
        std::process::Command::new("open")
    } else if cfg!(target_os = "windows") {
        let mut command = std::process::Command::new("rundll32");
        command.arg("url.dll,FileProtocolHandler");
        command
    } else {
        std::process::Command::new("xdg-open")
    };
    let opened = opener
        .arg(url.as_str())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .is_ok();
    Json(json!({"authorization_url":url.to_string(),"browser_opened":opened})).into_response()
}
#[derive(Deserialize)]
struct Callback {
    state: String,
    code: Option<String>,
}
async fn callback(State(state): State<AppState>, Query(query): Query<Callback>) -> Response {
    let _lock = SESSION_LOCK.lock().await;
    let p = PENDING
        .get_or_init(Default::default)
        .lock()
        .expect("OAuth state lock")
        .remove(&query.state);
    let Some(p) = p.filter(|p| {
        p.created.elapsed() < Duration::from_secs(600)
            && state
                .local
                .as_ref()
                .is_some_and(|l| l.data_dir == p.data_dir)
    }) else {
        return fail(
            StatusCode::BAD_REQUEST,
            "Gmail connection expired. Start again from the app.",
        );
    };
    let Some(code) = query.code else {
        return fail(
            StatusCode::BAD_REQUEST,
            "Gmail access was not granted. You can close this window.",
        );
    };
    let (id, secret) = match config() {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let result = client()
        .post("https://oauth2.googleapis.com/token")
        .form(&[
            ("client_id", id),
            ("client_secret", secret),
            ("code", code),
            ("code_verifier", p.verifier),
            ("redirect_uri", p.redirect),
            ("grant_type", "authorization_code".into()),
        ])
        .send()
        .await;
    let Ok(response) = result else {
        return fail(
            StatusCode::BAD_GATEWAY,
            "Google could not be reached. Try connecting again.",
        );
    };
    if !response.status().is_success() {
        return fail(
            StatusCode::BAD_GATEWAY,
            "Google did not accept the Gmail connection. Try again.",
        );
    }
    let value: Value = match response.json().await {
        Ok(v) => v,
        Err(_) => {
            return fail(
                StatusCode::BAD_GATEWAY,
                "Google returned an unreadable response",
            )
        }
    };
    let Some(refresh) = value["refresh_token"].as_str() else {
        return fail(
            StatusCode::BAD_GATEWAY,
            "Google did not grant offline access. Reconnect and approve read-only access.",
        );
    };
    let session = serde_json::to_string(&Session {
        refresh_token: refresh.into(),
    })
    .expect("session serialization");
    if super::tokens::write(&p.data_dir, super::tokens::GMAIL, &session).is_err() {
        return fail(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Could not save the Gmail connection",
        );
    }
    (
        [(
            axum::http::header::CONTENT_TYPE,
            "text/plain; charset=utf-8",
        )],
        "Gmail connected with read-only access. Close this window and return to LedgerMind.",
    )
        .into_response()
}
async fn token(local: &LocalContext) -> Result<String, Box<Response>> {
    let (id, secret) = config()?;
    let session = match super::tokens::read(&local.data_dir, super::tokens::GMAIL) {
        super::tokens::Saved::Open(saved) => serde_json::from_str::<Session>(&saved).ok(),
        super::tokens::Saved::Nothing | super::tokens::Saved::Locked => None,
    }
    .ok_or_else(|| failure(StatusCode::CONFLICT, "Connect Gmail first"))?;
    let response = client()
        .post("https://oauth2.googleapis.com/token")
        .form(&[
            ("client_id", id),
            ("client_secret", secret),
            ("refresh_token", session.refresh_token),
            ("grant_type", "refresh_token".into()),
        ])
        .send()
        .await
        .map_err(|_| failure(StatusCode::BAD_GATEWAY, "Google could not be reached"))?;
    if !response.status().is_success() {
        return Err(failure(
            StatusCode::CONFLICT,
            "Gmail access expired or was revoked. Reconnect Gmail.",
        ));
    }
    let value: Value = response
        .json()
        .await
        .map_err(|_| failure(StatusCode::BAD_GATEWAY, "Unreadable Google response"))?;
    value["access_token"]
        .as_str()
        .map(String::from)
        .ok_or_else(|| failure(StatusCode::BAD_GATEWAY, "Google returned no access token"))
}
#[derive(Deserialize)]
struct Search {
    period: String,
    page_token: Option<String>,
}
async fn search(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Search>,
) -> Response {
    let local = match auth(&state, &headers) {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let start = match crate::tax::gst::period_start(&query.period) {
        Ok(v) => v,
        Err(_) => return fail(StatusCode::BAD_REQUEST, "Choose a valid return month"),
    };
    let end = match start.checked_add_months(chrono::Months::new(2)) {
        Some(v) => v,
        None => return fail(StatusCode::BAD_REQUEST, "Invalid return month"),
    };
    if query.page_token.as_ref().is_some_and(|s| s.len() > 2048) {
        return fail(StatusCode::BAD_REQUEST, "Invalid page token");
    }
    let token = match token(local).await {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let q=format!("after:{} before:{} (invoice OR receipt OR statement OR GSTIN OR GSTR) -category:promotions",start.format("%Y/%m/%d"),end.format("%Y/%m/%d"));
    let mut params = vec![("q", q), ("maxResults", "25".into())];
    if let Some(p) = query.page_token {
        params.push(("pageToken", p));
    }
    match client()
        .get("https://gmail.googleapis.com/gmail/v1/users/me/messages")
        .bearer_auth(token)
        .query(&params)
        .send()
        .await
    {
        Ok(r) if r.status().is_success() => match r.json::<Value>().await {
            Ok(v) => Json(v).into_response(),
            Err(_) => fail(StatusCode::BAD_GATEWAY, "Unreadable Gmail search response"),
        },
        _ => fail(
            StatusCode::BAD_GATEWAY,
            "Gmail search failed. Try again or reconnect.",
        ),
    }
}
/// An address below the person's own messages. Each part is escaped on its own,
/// so whatever a part holds, the request stays on Google's server and path.
fn message_address(parts: &[&str]) -> reqwest::Url {
    let mut address =
        reqwest::Url::parse("https://gmail.googleapis.com/gmail/v1/users/me/messages")
            .expect("a fixed address");
    address
        .path_segments_mut()
        .expect("an https address has a path")
        .extend(parts);
    address
}
#[derive(Deserialize)]
struct Message {
    id: String,
}
async fn message(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Message>,
) -> Response {
    let local = match auth(&state, &headers) {
        Ok(v) => v,
        Err(r) => return *r,
    };
    if query.id.is_empty()
        || query.id.len() > 64
        || !query.id.bytes().all(|c| c.is_ascii_hexdigit())
    {
        return fail(StatusCode::BAD_REQUEST, "Invalid Gmail message ID");
    }
    let token = match token(local).await {
        Ok(v) => v,
        Err(r) => return *r,
    };
    match client()
        .get(message_address(&[&query.id]))
        .bearer_auth(token)
        .query(&[("format", "full")])
        .send()
        .await
    {
        Ok(r) if r.status().is_success() => match r.json::<Value>().await {
            Ok(v) => Json(v).into_response(),
            Err(_) => fail(StatusCode::BAD_GATEWAY, "Unreadable Gmail message"),
        },
        _ => fail(
            StatusCode::BAD_GATEWAY,
            "Could not read the selected Gmail message",
        ),
    }
}
#[derive(Deserialize)]
struct Attachment {
    id: String,
    attachment_id: String,
}
async fn attachment(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Attachment>,
) -> Response {
    let local = match auth(&state, &headers) {
        Ok(v) => v,
        Err(r) => return *r,
    };
    if query.id.is_empty()
        || query.id.len() > 64
        || !query.id.bytes().all(|c| c.is_ascii_hexdigit())
        || query.attachment_id.is_empty()
        || query.attachment_id.len() > 2048
        || !query
            .attachment_id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
    {
        return fail(StatusCode::BAD_REQUEST, "Invalid Gmail attachment ID");
    }
    let token = match token(local).await {
        Ok(v) => v,
        Err(r) => return *r,
    };
    match client()
        .get(message_address(&[
            &query.id,
            "attachments",
            &query.attachment_id,
        ]))
        .bearer_auth(token)
        .send()
        .await
    {
        Ok(r) if r.status().is_success() => match r.json::<Value>().await {
            Ok(v) if v["size"].as_u64().is_some_and(|n| n <= 25 * 1024 * 1024) => {
                Json(v).into_response()
            }
            _ => fail(
                StatusCode::PAYLOAD_TOO_LARGE,
                "Choose an attachment under 25 MB",
            ),
        },
        _ => fail(
            StatusCode::BAD_GATEWAY,
            "Could not read the Gmail attachment",
        ),
    }
}
async fn disconnect(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let local = match auth(&state, &headers) {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let _lock = SESSION_LOCK.lock().await;
    PENDING
        .get_or_init(Default::default)
        .lock()
        .expect("OAuth state lock")
        .retain(|_, p| p.data_dir != local.data_dir);
    match std::fs::remove_file(local.data_dir.join("gmail-session.json")) {
        Ok(()) => (),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
        Err(_) => {
            return fail(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Could not remove Gmail credentials",
            )
        }
    };
    Json(json!({"connected":false,"note":"Local credentials removed. You can also revoke access in your Google account."})).into_response()
}
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/local/gmail/status", get(status))
        .route("/api/v1/local/gmail/connect", post(connect))
        .route("/api/v1/local/gmail/callback", get(callback))
        .route("/api/v1/local/gmail/search", get(search))
        .route("/api/v1/local/gmail/message", get(message))
        .route("/api/v1/local/gmail/attachment", get(attachment))
        .route("/api/v1/local/gmail/disconnect", post(disconnect))
}

#[cfg(test)]
mod tests {
    use super::message_address;

    #[test]
    fn no_part_of_an_address_leads_elsewhere() {
        const BASE: &str = "https://gmail.googleapis.com/gmail/v1/users/me/messages";
        assert_eq!(message_address(&["18f0"]).as_str(), format!("{BASE}/18f0"));
        assert_eq!(
            message_address(&["18f0", "attachments", "A-b_9"]).as_str(),
            format!("{BASE}/18f0/attachments/A-b_9")
        );
        for part in [
            "../../../x",
            "//evil.test/x",
            "?q=1",
            "#x",
            "@evil.test",
            "..",
        ] {
            let address = message_address(&[part]);
            assert_eq!(address.host_str(), Some("gmail.googleapis.com"));
            assert!(address.as_str().starts_with(BASE), "{part}");
            assert_eq!((address.query(), address.fragment()), (None, None));
        }
    }
}
