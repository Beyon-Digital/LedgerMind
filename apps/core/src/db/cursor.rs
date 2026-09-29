//! Keyset cursor codec — the shared `(timestamptz, uuid)` token format.
//!
//! A cursor encodes the last row of the previous page as
//! `{unix-micros}~{uuid}` — URL-safe, stable under `ORDER BY ... DESC` with
//! the id as tiebreaker. `decode` is fail-closed: any malformed token is a
//! caller-facing validation error, never a silent rewind to page one.

use chrono::{DateTime, Utc};
use uuid::Uuid;

/// Encode a keyset position as a URL-safe cursor token.
pub fn encode_keyset(position: DateTime<Utc>, id: &Uuid) -> String {
    format!("{}~{id}", position.timestamp_micros())
}

/// Decode a cursor token; `Err("malformed cursor")` on any deviation.
pub fn decode_keyset(raw: &str) -> Result<(DateTime<Utc>, Uuid), String> {
    let malformed = || "malformed cursor".to_string();
    let (micros, id) = raw.trim().split_once('~').ok_or_else(malformed)?;
    let micros: i64 = micros.parse().map_err(|_| malformed())?;
    let id = Uuid::parse_str(id).map_err(|_| malformed())?;
    let position = DateTime::<Utc>::from_timestamp_micros(micros).ok_or_else(malformed)?;
    Ok((position, id))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let at = DateTime::<Utc>::from_timestamp_micros(1_759_000_000_123_456).unwrap();
        let id = Uuid::new_v4();
        let (back_at, back_id) = decode_keyset(&encode_keyset(at, &id)).unwrap();
        assert_eq!(back_at, at);
        assert_eq!(back_id, id);
    }

    #[test]
    fn rejects_garbage() {
        for raw in ["", "x", "1~2", "1700000000000000~nope", "abc~def", "~~"] {
            assert!(decode_keyset(raw).is_err(), "{raw:?} must not decode");
        }
    }
}
