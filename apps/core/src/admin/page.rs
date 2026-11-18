//! Cursor pagination: `?limit=` (default 50, max 200) and an opaque `?cursor=`.
//!
//! The cursor is the URL-safe base64 of the shared keyset token
//! (`{unix-micros}~{uuid}`, see [`crate::db::cursor`]) so its shape stays an
//! implementation detail for clients. Lists order by `(created_at, id)` DESC.

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use chrono::{DateTime, Utc};
use serde_json::Value;
use uuid::Uuid;

use super::error::AdminError;
use crate::db::cursor::{decode_keyset, encode_keyset};

pub const DEFAULT_LIMIT: i64 = 50;
pub const MAX_LIMIT: i64 = 200;

#[derive(Debug, Clone)]
pub struct Page {
    pub limit: i64,
    pub after: Option<(DateTime<Utc>, Uuid)>,
}

/// One list row with the keyset position that produced its cursor.
pub struct Keyed {
    pub at: DateTime<Utc>,
    pub id: Uuid,
    pub json: Value,
}

pub fn encode_cursor(at: DateTime<Utc>, id: &Uuid) -> String {
    URL_SAFE_NO_PAD.encode(encode_keyset(at, id))
}

pub fn decode_cursor(raw: &str) -> Result<(DateTime<Utc>, Uuid), String> {
    let bytes = URL_SAFE_NO_PAD
        .decode(raw.trim())
        .map_err(|_| "malformed cursor".to_string())?;
    let text = String::from_utf8(bytes).map_err(|_| "malformed cursor".to_string())?;
    decode_keyset(&text)
}

pub fn parse_limit(raw: Option<&str>) -> Result<i64, AdminError> {
    let Some(raw) = raw.map(str::trim).filter(|v| !v.is_empty()) else {
        return Ok(DEFAULT_LIMIT);
    };
    let parsed: i64 = raw
        .parse()
        .map_err(|_| AdminError::invalid("limit must be a positive integer"))?;
    if parsed < 1 {
        return Err(AdminError::invalid("limit must be a positive integer"));
    }
    Ok(parsed.min(MAX_LIMIT))
}

pub fn parse_page(limit: Option<&str>, cursor: Option<&str>) -> Result<Page, AdminError> {
    let limit = parse_limit(limit)?;
    let after = match cursor.map(str::trim).filter(|v| !v.is_empty()) {
        Some(raw) => Some(decode_cursor(raw).map_err(AdminError::Invalid)?),
        None => None,
    };
    Ok(Page { limit, after })
}

/// Trim the `limit + 1` probe row and derive the next cursor.
pub fn finish(mut rows: Vec<Keyed>, limit: i64) -> (Vec<Value>, Option<String>) {
    let limit = usize::try_from(limit).unwrap_or(usize::MAX);
    let next = if rows.len() > limit {
        rows.truncate(limit);
        rows.last().map(|last| encode_cursor(last.at, &last.id))
    } else {
        None
    };
    (rows.into_iter().map(|k| k.json).collect(), next)
}

/// `{ "items": [...], "next_cursor": ... }`
pub fn envelope(items: Vec<Value>, next_cursor: Option<String>) -> Value {
    serde_json::json!({ "items": items, "next_cursor": next_cursor })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursor_round_trips_with_microsecond_precision() {
        let at = DateTime::<Utc>::from_timestamp_micros(1_759_000_000_123_456).unwrap();
        let id = Uuid::new_v4();
        let token = encode_cursor(at, &id);
        assert!(token
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'));
        let (back_at, back_id) = decode_cursor(&token).unwrap();
        assert_eq!(back_at, at);
        assert_eq!(back_id, id);
    }

    #[test]
    fn malformed_cursors_are_rejected_not_rewound() {
        for raw in ["!!!", "bm90LWEtY3Vyc29y", "MX4y", "~"] {
            assert!(decode_cursor(raw).is_err(), "{raw:?}");
        }
        assert!(parse_page(None, Some("garbage!")).is_err());
        assert!(parse_page(None, Some("")).unwrap().after.is_none());
    }

    #[test]
    fn limit_defaults_clamps_and_validates() {
        assert_eq!(parse_limit(None).unwrap(), 50);
        assert_eq!(parse_limit(Some("")).unwrap(), 50);
        assert_eq!(parse_limit(Some("7")).unwrap(), 7);
        assert_eq!(parse_limit(Some("200")).unwrap(), 200);
        assert_eq!(parse_limit(Some("9999")).unwrap(), 200);
        for bad in ["0", "-3", "abc", "1.5"] {
            assert!(parse_limit(Some(bad)).is_err(), "{bad}");
        }
    }

    #[test]
    fn finish_emits_next_cursor_only_when_more_rows_exist() {
        let mk = |n: i64| Keyed {
            at: DateTime::<Utc>::from_timestamp_micros(1_700_000_000_000_000 - n).unwrap(),
            id: Uuid::new_v4(),
            json: serde_json::json!({ "n": n }),
        };
        let (items, next) = finish(vec![mk(1), mk(2), mk(3)], 2);
        assert_eq!(items.len(), 2);
        assert!(next.is_some());
        let (items, next) = finish(vec![mk(1), mk(2)], 2);
        assert_eq!(items.len(), 2);
        assert!(next.is_none());
    }
}
