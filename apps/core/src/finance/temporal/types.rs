//! Temporal-reporting value types (X03 — §15.2/§17.4): the two-clock
//! spec surface, the persisted snapshot manifest row, provenance
//! classification, and the self-contained snapshot cursor.

use std::collections::BTreeMap;

use chrono::{DateTime, NaiveDate, Utc};
use serde_json::Value;
use uuid::Uuid;

use crate::finance::context::AccountingDate;

/// Wire version stamped on every temporal report + manifest.
pub const SPEC_VERSION: &str = "temporal-reporting/v1";

/// `temporal.snapshot.capture` — the only write-side command (writes
/// only `temporal_snapshot_manifests` + its receipt, §15.2 read-only).
pub const OP_CAPTURE: &str = "temporal.snapshot.capture";

/// Effect kinds recorded for manifest captures.
pub const EFFECT_MANIFEST: &str = "TEMPORAL_MANIFEST";

/// Report kinds the manifest can anchor.
pub const REPORT_ACCOUNT_ACTIVITY: &str = "temporal.account_activity";
pub const REPORT_JOURNAL_LINES: &str = "temporal.journal_lines";

/// Page-size bounds shared by the paged reads (§17.4 bounded pages).
pub const DEFAULT_PAGE_LIMIT: i64 = 200;
pub const MAX_PAGE_LIMIT: i64 = 500;
/// Drilldown fan-out bound — a figure resolves at most this many source
/// lines/journals per call (lineage is pageable via the report reads).
pub const MAX_LINEAGE_LINES: i64 = 500;

// ---------------------------------------------------------------------------
// Specs (typed inputs; the wire layer maps JSON onto these)
// ---------------------------------------------------------------------------

/// `temporal.snapshot.capture` input.
#[derive(Debug, Clone)]
pub struct CaptureSpec {
    /// Report kind the snapshot anchors (`temporal.*`).
    pub report_kind: String,
    /// Narrow the manifest's book set; a book-bound context may only ever
    /// capture its own book. None = every ACTIVE book of the entity.
    pub book_id: Option<Uuid>,
    /// Accounting window start (`accounting_date >= window_from` for the
    /// in-window fold; `None` folds from epoch — opening balance = 0).
    pub window_from: Option<AccountingDate>,
    /// Accounting cutoff — `accounting_date <= accounting_cutoff`.
    pub accounting_cutoff: AccountingDate,
}

/// `temporal.account_activity` input — per-account two-clock fold.
#[derive(Debug, Clone)]
pub struct ActivitySpec {
    pub book_id: Option<Uuid>,
    /// Window start; `None` means opening is folded from epoch (opening = 0).
    pub from: Option<AccountingDate>,
    /// Accounting cutoff — the "as accounted for date D" bound.
    pub to: AccountingDate,
    /// Recorded-cutoff pin: replay under a persisted manifest's head
    /// vector instead of the live `book_heads` watermark.
    pub manifest_id: Option<Uuid>,
    /// Narrow to one account.
    pub account_id: Option<Uuid>,
    /// Narrow to one transaction currency.
    pub currency: Option<String>,
    /// Continuation token from a previous page.
    pub cursor: Option<String>,
    pub limit: Option<i64>,
}

/// `temporal.journal_lines` input — paged source-line browse.
#[derive(Debug, Clone)]
pub struct LinesSpec {
    pub book_id: Option<Uuid>,
    /// Optional accounting window — `None`/`None` is the pure recorded
    /// view ("everything committed by the recorded cutoff").
    pub from: Option<AccountingDate>,
    pub to: Option<AccountingDate>,
    pub manifest_id: Option<Uuid>,
    pub account_id: Option<Uuid>,
    pub currency: Option<String>,
    pub cursor: Option<String>,
    pub limit: Option<i64>,
}

/// `temporal.lineage` input — drilldown target (exactly one of the
/// figure selectors).
#[derive(Debug, Clone)]
pub struct LineageSpec {
    /// Drill into one journal (all its lines).
    pub journal_id: Option<Uuid>,
    /// Drill into one journal line.
    pub line_id: Option<Uuid>,
    /// Drill into a manifest-pinned account figure: resolves the lines
    /// that produced an `account_activity` row under that manifest.
    pub manifest_id: Option<Uuid>,
    pub account_id: Option<Uuid>,
    /// Optional recorded bound for the evidence-edge lookup (manifest's
    /// `recorded_at` when pinned; unbounded when absent).
    pub bound_at_manifest: bool,
}

/// `temporal.coverage` input — the retained-history boundary.
#[derive(Debug, Clone)]
pub struct CoverageSpec {
    pub book_id: Option<Uuid>,
}

// ---------------------------------------------------------------------------
// The recorded cutoff — the commit-aware watermark vector (§6.6/§15.2)
// ---------------------------------------------------------------------------

/// The recorded/observed clock: one committed head per book plus the
/// wall-clock instant + MVCC vector it was observed under.
///
/// `heads[book_id]` is `book_heads.head` — the counter the posting lane
/// advances inside the journal's own transaction under a row lock held
/// through commit. `head_seq <= H` therefore selects exactly the journals
/// committed by H (a rolled-back post consumes no number) — the
/// sanctioned alternative to a `MAX(sequence)` watermark.
#[derive(Debug, Clone, PartialEq)]
pub struct RecordedCutoff {
    pub heads: BTreeMap<Uuid, i64>,
    pub recorded_at: DateTime<Utc>,
    /// Informational `txid_current_snapshot()` render — not authoritative
    /// (the head vector is; every table the lane reads is append-only).
    pub pg_snapshot: String,
}

impl RecordedCutoff {
    /// Serialize the head vector as `[{"book_id": ..., "head": N}]`.
    pub fn heads_json(&self) -> Value {
        let rows: Vec<Value> = self
            .heads
            .iter()
            .map(|(book, head)| serde_json::json!({"book_id": book.to_string(), "head": head}))
            .collect();
        Value::Array(rows)
    }

    /// Parse the heads vector back out of a JSONB/JSON payload.
    pub fn heads_from_json(v: &Value) -> Option<BTreeMap<Uuid, i64>> {
        let arr = v.as_array()?;
        let mut map = BTreeMap::new();
        for row in arr {
            let book = row["book_id"]
                .as_str()
                .and_then(|s| Uuid::parse_str(s).ok())?;
            let head = row["head"].as_i64()?;
            map.insert(book, head);
        }
        Some(map)
    }
}

/// One pinned book inside a manifest.
#[derive(Debug, Clone, PartialEq)]
pub struct ManifestBook {
    pub book_id: Uuid,
    pub code: String,
    pub kind: String,
    pub lifecycle: String,
    pub version: i64,
}

/// The `temporal_snapshot_manifests` row — the commit-aware manifest
/// every temporal report can be pinned to.
#[derive(Debug, Clone, PartialEq)]
pub struct SnapshotManifest {
    pub manifest_id: Uuid,
    pub entity_id: Uuid,
    pub report_kind: String,
    pub spec_version: String,
    pub window_from: Option<NaiveDate>,
    pub accounting_cutoff: NaiveDate,
    pub recorded_at: DateTime<Utc>,
    pub heads: BTreeMap<Uuid, i64>,
    pub pg_snapshot: String,
    pub books: Vec<ManifestBook>,
    pub currencies: Vec<String>,
    pub policy_versions: Value,
    pub projection_versions: Value,
    pub coverage: Value,
    pub content_digest: String,
    pub created_by_kind: String,
    pub created_by_id: Uuid,
    pub created_at: Option<DateTime<Utc>>,
}

impl SnapshotManifest {
    /// Serialize the pinned head vector (`[{"book_id":..., "head":N}]`).
    pub fn heads_json(&self) -> Value {
        let rows: Vec<Value> = self
            .heads
            .iter()
            .map(|(book, head)| serde_json::json!({"book_id": book.to_string(), "head": head}))
            .collect();
        Value::Array(rows)
    }
}

/// Provenance classification for a drilled source row — the honest
/// boundary marker (§15.2: never invent unrecorded history).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Provenance {
    /// Live command chain intact: journal + receipt + effects + event.
    Posted,
    /// Projected by the migration lane (`migration_event_map` MAPPED /
    /// ACCOUNTED) — retained legacy history, replayed onto the book.
    Backfilled,
    /// Part of the chain is absent (e.g. no source event retained).
    Partial,
    /// No command lineage at all — a planted/legacy row whose history
    /// is simply not retained. Reported as UNKNOWN, never reconstructed.
    Unknown,
}

impl Provenance {
    pub fn as_str(&self) -> &'static str {
        match self {
            Provenance::Posted => "POSTED",
            Provenance::Backfilled => "BACKFILLED",
            Provenance::Partial => "PARTIAL",
            Provenance::Unknown => "UNKNOWN",
        }
    }
}

// ---------------------------------------------------------------------------
// Cursor — the snapshot token anchoring multi-page reads
// ---------------------------------------------------------------------------

/// The paged-browse token: carries the recorded head vector itself (plus
/// the minting manifest id for provenance), so a later page replays the
/// identical committed picture — a concurrent backdated posting lands
/// strictly `> head` and cannot enter any page.
#[derive(Debug, Clone)]
pub struct CursorToken {
    pub report: String,
    pub filter_fp: String,
    pub entity_id: Uuid,
    pub manifest_id: Option<Uuid>,
    pub heads: BTreeMap<Uuid, i64>,
    /// Composite keyset position; shape is per-report.
    pub last_key: String,
    pub offset_hint: i64,
}

/// URL-safe base64 cursor codec — mirrors the C08 lane's token rules
/// (bounded size, field-level validation before anything reaches SQL).
pub mod cursor {
    use std::collections::BTreeMap;

    use serde_json::Value;
    use uuid::Uuid;

    use super::CursorToken;

    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

    fn b64_encode(data: &[u8]) -> String {
        let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
        for chunk in data.chunks(3) {
            let b0 = chunk[0] as u32;
            let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
            let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
            let n = (b0 << 16) | (b1 << 8) | b2;
            out.push(ALPHABET[(n >> 18) as usize & 63] as char);
            out.push(ALPHABET[(n >> 12) as usize & 63] as char);
            if chunk.len() > 1 {
                out.push(ALPHABET[(n >> 6) as usize & 63] as char);
            }
            if chunk.len() > 2 {
                out.push(ALPHABET[n as usize & 63] as char);
            }
        }
        out
    }

    fn b64_val(c: u8) -> Option<u32> {
        ALPHABET.iter().position(|&a| a == c).map(|i| i as u32)
    }

    fn b64_decode(text: &str) -> Option<Vec<u8>> {
        let bytes = text.as_bytes();
        let mut out = Vec::with_capacity(bytes.len() / 4 * 3);
        let mut acc: u32 = 0;
        let mut nbits = 0u32;
        for &c in bytes {
            let v = b64_val(c)?;
            acc = (acc << 6) | v;
            nbits += 6;
            if nbits >= 8 {
                nbits -= 8;
                out.push((acc >> nbits) as u8);
                acc &= (1 << nbits) - 1;
            }
        }
        if nbits > 0 && acc != 0 {
            return None;
        }
        Some(out)
    }

    /// Encode a token as URL-safe base64 of its compact JSON form.
    pub fn encode(tok: &CursorToken) -> String {
        let heads: serde_json::Map<String, Value> = tok
            .heads
            .iter()
            .map(|(b, h)| (b.to_string(), serde_json::json!(h)))
            .collect();
        let v = serde_json::json!({
            "v": 1,
            "r": tok.report,
            "f": tok.filter_fp,
            "e": tok.entity_id.to_string(),
            "m": tok.manifest_id.map(|m| m.to_string()),
            "h": heads,
            "k": tok.last_key,
            "o": tok.offset_hint,
        });
        b64_encode(v.to_string().as_bytes())
    }

    /// Decode and structural-validate a cursor string. Decoded values
    /// reach SQL casts and keyset comparisons, so anything outside the
    /// emitted alphabet is a malformed cursor, not a storage error.
    pub fn decode(raw: &str) -> Result<CursorToken, DecodeErr> {
        if raw.len() > 4096 {
            return Err(DecodeErr::TooLarge);
        }
        let bytes = b64_decode(raw).ok_or(DecodeErr::Malformed)?;
        let v: serde_json::Value =
            serde_json::from_slice(&bytes).map_err(|_| DecodeErr::Malformed)?;
        if v["v"].as_i64() != Some(1) {
            return Err(DecodeErr::Malformed);
        }
        let report = v["r"].as_str().unwrap_or_default();
        let filter_fp = v["f"].as_str().unwrap_or_default();
        let last_key = v["k"].as_str().unwrap_or_default();
        let offset_hint = v["o"].as_i64().unwrap_or(-1);
        let entity = v["e"]
            .as_str()
            .and_then(|s| Uuid::parse_str(s).ok())
            .ok_or(DecodeErr::Malformed)?;
        let manifest_id = match v["m"].as_str() {
            Some(s) => Some(Uuid::parse_str(s).map_err(|_| DecodeErr::Malformed)?),
            None => None,
        };
        let heads_v = v["h"].as_object().ok_or(DecodeErr::Malformed)?;
        let mut heads = BTreeMap::new();
        for (k, h) in heads_v {
            let book = Uuid::parse_str(k).map_err(|_| DecodeErr::Malformed)?;
            let head = h.as_i64().ok_or(DecodeErr::Malformed)?;
            if !(0..=i64::MAX / 2).contains(&head) || heads.len() >= 64 {
                return Err(DecodeErr::Malformed);
            }
            heads.insert(book, head);
        }
        let key_chars = |s: &str| {
            s.chars()
                .all(|c| c.is_ascii_alphanumeric() || "|._:-".contains(c))
        };
        if report.len() > 128
            || filter_fp.len() > 128
            || !key_chars(report)
            || !key_chars(filter_fp)
            || last_key.is_empty()
            || last_key.len() > 512
            || !key_chars(last_key)
            || !(0..=1_000_000_000).contains(&offset_hint)
        {
            return Err(DecodeErr::Malformed);
        }
        Ok(CursorToken {
            report: report.to_string(),
            filter_fp: filter_fp.to_string(),
            entity_id: entity,
            manifest_id,
            heads,
            last_key: last_key.to_string(),
            offset_hint,
        })
    }

    /// Cursor decode failure — mapped to a typed error by the service.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum DecodeErr {
        /// Bytes are not a well-formed lane cursor.
        Malformed,
        /// Cursor body exceeds the bound (§17.4 bounded size).
        TooLarge,
    }

    impl DecodeErr {
        /// Machine-token reason for the typed error mapping.
        pub fn reason(self) -> &'static str {
            match self {
                Self::Malformed => "cursor_malformed",
                Self::TooLarge => "cursor_too_large",
            }
        }
    }
}
