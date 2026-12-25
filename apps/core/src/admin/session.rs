//! `POST /session/revoke`: revoke the presenting access token.
//!
//! Records the token's `jti` (until the token's own `exp`) and its
//! `session_id` (for a 20 minute window: access tokens live 15 minutes and the
//! auth service stops minting new ones for a revoked session) in
//! `global_catalog.revoked_access_tokens`, together with an `admin_audit_log`
//! row, in ONE transaction. Every route that accepts an external bearer then
//! rejects the token with 401 (see `auth::ensure_not_revoked`).
//!
//! Only short SHA-256 fingerprints of the identifiers reach the audit log;
//! the token and the raw identifiers are never logged or echoed.

use axum::{extract::State, http::StatusCode};
use chrono::{DateTime, Duration, Utc};
use sea_orm::{ConnectionTrait, TransactionTrait, Value};
use serde_json::json;
use sha2::{Digest, Sha256};

use super::{audit, auth::AdminPrincipal, error::AdminError, registry, sql};
use crate::{auth::MAX_REVOCATION_ID_LEN, AppState};

/// How long a revoked `session_id` stays on the denylist.
pub const SESSION_DENY_MINUTES: i64 = 20;
/// Upper bound on expired rows pruned per call.
const PRUNE_LIMIT: i64 = 1000;

/// One denylist row to write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub kind: &'static str,
    pub value: String,
    pub expires_at: DateTime<Utc>,
}

/// First 12 hex characters of SHA-256(value): enough to correlate an audit row
/// with a log line, useless for recovering the identifier.
pub fn fingerprint(value: &str) -> String {
    let digest = Sha256::digest(value.as_bytes());
    digest
        .iter()
        .take(6)
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// The `jti` row lives until the token itself expires. An unrepresentable
/// `exp` falls back to the session window so the row is still bounded.
pub fn jti_expiry(exp: i64, now: DateTime<Utc>) -> DateTime<Utc> {
    DateTime::from_timestamp(exp, 0).unwrap_or_else(|| session_expiry(now))
}

pub fn session_expiry(now: DateTime<Utc>) -> DateTime<Utc> {
    now + Duration::minutes(SESSION_DENY_MINUTES)
}

fn checked_id(raw: &Option<String>, what: &str) -> Result<Option<String>, AdminError> {
    match raw.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
        None => Ok(None),
        Some(value) if value.len() > MAX_REVOCATION_ID_LEN => Err(AdminError::invalid(format!(
            "token {what} is too long to revoke"
        ))),
        Some(value) => Ok(Some(value.to_string())),
    }
}

/// Pure planning step: which denylist rows does this token produce? A token
/// with neither identifier cannot be revoked server-side (422).
pub fn plan(admin: &AdminPrincipal, now: DateTime<Utc>) -> Result<Vec<Entry>, AdminError> {
    let jti = checked_id(&admin.jti, "jti")?;
    let session_id = checked_id(&admin.session_id, "session_id")?;
    let mut entries = Vec::with_capacity(2);
    if let Some(value) = jti {
        entries.push(Entry {
            kind: "JTI",
            value,
            expires_at: jti_expiry(admin.token_exp, now),
        });
    }
    if let Some(value) = session_id {
        entries.push(Entry {
            kind: "SESSION",
            value,
            expires_at: session_expiry(now),
        });
    }
    if entries.is_empty() {
        return Err(AdminError::invalid(
            "token carries neither jti nor session_id and cannot be revoked server-side",
        ));
    }
    Ok(entries)
}

/// Audit payload: fingerprints only, `null` for an absent identifier.
pub fn audit_payload(entries: &[Entry]) -> serde_json::Value {
    let find = |kind: &str| {
        entries
            .iter()
            .find(|entry| entry.kind == kind)
            .map(|entry| fingerprint(&entry.value))
    };
    json!({
        "jti_fingerprint": find("JTI"),
        "session_fingerprint": find("SESSION"),
    })
}

/// `POST /session/revoke`
pub async fn revoke(
    State(state): State<AppState>,
    admin: AdminPrincipal,
) -> Result<StatusCode, AdminError> {
    let registry = registry(&state)?;
    let entries = plan(&admin, Utc::now())?;
    let payload = audit_payload(&entries);
    let target = entries
        .iter()
        .find(|entry| entry.kind == "SESSION")
        .or_else(|| entries.first())
        .map(|entry| fingerprint(&entry.value))
        .unwrap_or_default();

    let tx = registry.catalog.begin().await?;
    for entry in &entries {
        tx.execute(sql::stmt(
            "INSERT INTO global_catalog.revoked_access_tokens \
             (kind, value, expires_at, revoked_by) \
             VALUES ($1, $2, $3::timestamptz, $4) \
             ON CONFLICT (kind, value) DO UPDATE SET \
             expires_at = GREATEST(global_catalog.revoked_access_tokens.expires_at, \
                                   EXCLUDED.expires_at)",
            vec![
                Value::from(entry.kind.to_string()),
                Value::from(entry.value.clone()),
                Value::from(sql::ts_param(entry.expires_at)),
                Value::from(admin.subject.clone()),
            ],
        ))
        .await?;
    }
    // Opportunistic, bounded cleanup of rows that no longer matter.
    tx.execute(sql::stmt(
        "DELETE FROM global_catalog.revoked_access_tokens WHERE (kind, value) IN \
         (SELECT kind, value FROM global_catalog.revoked_access_tokens \
          WHERE expires_at < now() LIMIT $1)",
        vec![Value::from(PRUNE_LIMIT)],
    ))
    .await?;
    audit::record(&tx, &admin, "session.revoke", "session", &target, payload).await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn principal(jti: Option<&str>, session: Option<&str>, exp: i64) -> AdminPrincipal {
        AdminPrincipal {
            role: crate::admin::roles::Role::Owner,
            subject: "3f2b8c1e-5a47-4d0e-9b6a-1c2d3e4f5a6b".to_string(),
            scopes: vec!["platform:admin".to_string()],
            jti: jti.map(str::to_string),
            session_id: session.map(str::to_string),
            token_exp: exp,
        }
    }

    fn at(secs: i64) -> DateTime<Utc> {
        DateTime::from_timestamp(secs, 0).unwrap()
    }

    #[test]
    fn fingerprint_is_short_stable_hex_of_sha256() {
        // sha256("abc") = ba7816bf8f01cfea414140de5dae2223...
        assert_eq!(fingerprint("abc"), "ba7816bf8f01");
        assert_eq!(fingerprint("abc"), fingerprint("abc"));
        assert_ne!(fingerprint("abc"), fingerprint("abd"));
        assert_eq!(fingerprint("anything at all").len(), 12);
    }

    #[test]
    fn jti_row_expires_with_the_token_and_session_row_after_twenty_minutes() {
        let now = at(1_000_000);
        let entries = plan(&principal(Some("j"), Some("s"), 1_000_900), now).unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].kind, "JTI");
        assert_eq!(entries[0].expires_at, at(1_000_900));
        assert_eq!(entries[1].kind, "SESSION");
        assert_eq!(entries[1].expires_at, at(1_000_000 + 20 * 60));
    }

    #[test]
    fn plan_handles_partial_identifiers_and_rejects_none() {
        let now = at(1_000_000);
        let only_jti = plan(&principal(Some("j"), None, 1_000_900), now).unwrap();
        assert_eq!(only_jti.len(), 1);
        assert_eq!(only_jti[0].kind, "JTI");
        let only_session = plan(&principal(None, Some("s"), 1_000_900), now).unwrap();
        assert_eq!(only_session.len(), 1);
        assert_eq!(only_session[0].kind, "SESSION");
        let blank = plan(&principal(Some("  "), Some(""), 1_000_900), now).unwrap_err();
        assert!(matches!(blank, AdminError::Invalid(_)));
        let none = plan(&principal(None, None, 1_000_900), now).unwrap_err();
        assert!(matches!(none, AdminError::Invalid(_)));
    }

    #[test]
    fn oversized_identifiers_are_rejected_not_truncated() {
        let long = "x".repeat(MAX_REVOCATION_ID_LEN + 1);
        let error = plan(&principal(Some(&long), Some("s"), 1_000_900), at(0)).unwrap_err();
        assert!(matches!(error, AdminError::Invalid(_)));
        let exact = "x".repeat(MAX_REVOCATION_ID_LEN);
        assert!(plan(&principal(Some(&exact), None, 1_000_900), at(0)).is_ok());
    }

    #[test]
    fn unrepresentable_exp_falls_back_to_the_session_window() {
        let now = at(1_000_000);
        assert_eq!(jti_expiry(i64::MAX, now), session_expiry(now));
    }

    #[test]
    fn audit_payload_carries_fingerprints_only() {
        let now = at(1_000_000);
        let entries = plan(
            &principal(Some("raw-jti-value"), Some("raw-session-value"), 1_000_900),
            now,
        )
        .unwrap();
        let payload = audit_payload(&entries);
        let text = payload.to_string();
        assert!(!text.contains("raw-jti-value"));
        assert!(!text.contains("raw-session-value"));
        assert_eq!(payload["jti_fingerprint"], fingerprint("raw-jti-value"));
        assert_eq!(
            payload["session_fingerprint"],
            fingerprint("raw-session-value")
        );
        let partial = audit_payload(&plan(&principal(Some("j"), None, 1_000_900), now).unwrap());
        assert!(partial["session_fingerprint"].is_null());
    }
}
