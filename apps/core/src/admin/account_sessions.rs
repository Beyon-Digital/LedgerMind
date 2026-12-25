//! A person's sign-in sessions, as far as core has seen them, and ending them.
//!
//! Core issues no sessions. When a verified token names one, [`seen`] notes it
//! off the request path, at most every few minutes per session and process; a
//! note that cannot be written is logged and never refuses the request.
//!
//! Ending a session puts its id on the token denylist for good, so the check
//! every bearer route already makes refuses it. The auth service is not told and
//! could still mint tokens for the session, which is why the entry never
//! expires. Signing in again makes a new session.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use axum::{
    extract::{Path, State},
    Json,
};
use sea_orm::{ConnectionTrait, TransactionTrait, Value};
use serde::Deserialize;
use serde_json::{json, Value as JsonValue};
use uuid::Uuid;

use super::{
    audit, auth::AdminPrincipal, error::AdminError, registry, session::fingerprint, sql, users,
    validate, AdminJson,
};
use crate::{auth::MAX_REVOCATION_ID_LEN, db::DbRegistry, AppState};

/// How often one process notes the same session again.
const NOTE_EVERY: Duration = Duration::from_secs(300);
/// Past this many remembered sessions, the stale ones are dropped.
const REMEMBER: usize = 10_000;

fn recently() -> &'static Mutex<HashMap<String, Instant>> {
    static RECENT: OnceLock<Mutex<HashMap<String, Instant>>> = OnceLock::new();
    RECENT.get_or_init(Default::default)
}

/// Whether this session is due a note at `now`, remembering that it got one.
fn due(recent: &mut HashMap<String, Instant>, session: &str, now: Instant) -> bool {
    let fresh = |at: &Instant| now.saturating_duration_since(*at) < NOTE_EVERY;
    if recent.get(session).is_some_and(fresh) {
        return false;
    }
    if recent.len() >= REMEMBER {
        recent.retain(|_, at| fresh(at));
        if recent.len() >= REMEMBER {
            recent.clear();
        }
    }
    recent.insert(session.to_string(), now);
    true
}

/// Note that a verified token of this session was accepted. Returns at once.
pub fn seen(registry: &DbRegistry, person: &str, session_id: Option<&str>, client: Option<&str>) {
    let Some(session) = session_id
        .map(str::trim)
        .filter(|id| !id.is_empty() && id.len() <= MAX_REVOCATION_ID_LEN)
    else {
        return;
    };
    let Ok(user_id) = Uuid::parse_str(person.trim()) else {
        return;
    };
    let wanted = recently()
        .lock()
        .is_ok_and(|mut recent| due(&mut recent, session, Instant::now()));
    if !wanted {
        return;
    }
    let client: Option<String> = client
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(|name| name.chars().take(120).collect());
    let (catalog, session) = (registry.catalog.clone(), session.to_string());
    tokio::spawn(async move {
        let noted = catalog
            .execute(sql::stmt(
                "INSERT INTO global_catalog.account_sessions AS s (session_id, user_id, client) \
                 VALUES ($1, $2::uuid, $3) \
                 ON CONFLICT (session_id) DO UPDATE SET last_seen_at = NOW(), \
                   client = COALESCE(EXCLUDED.client, s.client) \
                 WHERE s.user_id = EXCLUDED.user_id",
                vec![
                    Value::from(session),
                    Value::from(user_id.to_string()),
                    Value::from(client),
                ],
            ))
            .await;
        if let Err(error) = noted {
            tracing::warn!(%error, "a sign-in session could not be noted");
        }
    });
}

/// `GET /users/{id}/sessions`: the last hundred, most recently seen first.
pub async fn list(
    State(state): State<AppState>,
    _admin: AdminPrincipal,
    Path(id): Path<String>,
) -> Result<Json<JsonValue>, AdminError> {
    let registry = registry(&state)?;
    let user_id = sql::parse_uuid(&id, "user id")?;
    users::require_user(&registry.catalog, user_id).await?;
    let rows = registry
        .catalog
        .query_all(sql::stmt(
            "SELECT session_id, client, first_seen_at, last_seen_at, revoked_at \
             FROM global_catalog.account_sessions WHERE user_id = $1::uuid \
             ORDER BY last_seen_at DESC, session_id LIMIT 100",
            vec![Value::from(user_id.to_string())],
        ))
        .await?;
    let mut items = Vec::with_capacity(rows.len());
    for row in &rows {
        items.push(json!({
            "session_id": sql::get::<String>(row, "session_id")?,
            "client": sql::get::<Option<String>>(row, "client")?,
            "created_at": sql::ts(row, "first_seen_at")?,
            "last_seen_at": sql::ts(row, "last_seen_at")?,
            "revoked_at": sql::opt_ts(row, "revoked_at")?,
        }));
    }
    Ok(Json(json!({ "items": items })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RevokeBody {
    /// `null`: every session of the person that core has seen.
    session_id: Option<String>,
    reason: String,
}

/// `POST /users/{id}/sessions/revoke`
pub async fn revoke(
    State(state): State<AppState>,
    admin: AdminPrincipal,
    Path(id): Path<String>,
    AdminJson(body): AdminJson<RevokeBody>,
) -> Result<Json<JsonValue>, AdminError> {
    let registry = registry(&state)?;
    let user_id = sql::parse_uuid(&id, "user id")?;
    let reason = validate::require_reason(&body.reason)?;
    let only = body.session_id.as_deref().map(str::trim);
    if only == Some("") {
        return Err(AdminError::invalid(
            "session_id must be a session, or null for all of them",
        ));
    }
    let tx = registry.catalog.begin().await?;
    users::require_user(&tx, user_id).await?;
    let rows = tx
        .query_all(sql::stmt(
            "UPDATE global_catalog.account_sessions \
             SET revoked_at = NOW(), revoked_by = $3 \
             WHERE user_id = $1::uuid AND revoked_at IS NULL \
               AND ($2::text IS NULL OR session_id = $2) \
             RETURNING session_id",
            vec![
                Value::from(user_id.to_string()),
                Value::from(only.map(str::to_string)),
                Value::from(admin.subject.clone()),
            ],
        ))
        .await?;
    let mut ended = Vec::with_capacity(rows.len());
    for row in &rows {
        ended.push(sql::get::<String>(row, "session_id")?);
    }
    if ended.is_empty() {
        if let Some(only) = only {
            let known = tx
                .query_one(sql::stmt(
                    "SELECT 1 AS one FROM global_catalog.account_sessions \
                     WHERE user_id = $1::uuid AND session_id = $2",
                    vec![
                        Value::from(user_id.to_string()),
                        Value::from(only.to_string()),
                    ],
                ))
                .await?;
            if known.is_none() {
                return Err(AdminError::not_found("session not found"));
            }
        }
    }
    tx.execute(sql::stmt(
        "INSERT INTO global_catalog.revoked_access_tokens (kind, value, expires_at, revoked_by) \
         SELECT 'SESSION', id, 'infinity'::timestamptz, $2 FROM unnest($1::text[]) AS id \
         ON CONFLICT (kind, value) DO UPDATE SET expires_at = EXCLUDED.expires_at",
        vec![
            Value::from(ended.clone()),
            Value::from(admin.subject.clone()),
        ],
    ))
    .await?;
    audit::record(
        &tx,
        &admin,
        "user.sessions_revoke",
        "user",
        &user_id.to_string(),
        json!({
            "all": only.is_none(),
            "revoked": ended.len(),
            "session_fingerprints": ended.iter().map(|id| fingerprint(id)).collect::<Vec<_>>(),
            "reason": reason,
        }),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(json!({ "revoked": ended.len() })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_is_noted_once_per_window_and_memory_is_bounded() {
        let mut recent = HashMap::new();
        let start = Instant::now();
        assert!(due(&mut recent, "a", start));
        assert!(!due(&mut recent, "a", start + Duration::from_secs(299)));
        assert!(due(&mut recent, "a", start + NOTE_EVERY));
        for n in 0..(REMEMBER * 2) {
            due(&mut recent, &format!("s{n}"), start);
        }
        assert!(recent.len() <= REMEMBER);
    }
}
