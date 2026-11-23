//! SME-reporting types — read-side report shapes (handoff §11.2, §17,
//! §20, §25/C08). Every report carries its scope metadata (entity, book,
//! currencies, accounting cutoff, recorded cutoff) and reports never
//! cross currencies: totals live in per-currency groups.
//!
//! Serde-free by convention: reports render through `serde_json::json!`
//! in the service layer; specs are plain Rust structs.

use std::collections::BTreeMap;

use rust_decimal::Decimal;
use uuid::Uuid;

use crate::finance::context::AccountingDate;

/// Contract version stamped on every report the lane emits.
pub const REPORT_VERSION: &str = "sme-reporting/v1";

/// Which subledger a report reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ReportSide {
    /// Receivables (`ar_*` tables + AR control journal legs).
    Receivable,
    /// Payables (`ap_*` tables + AP control journal legs).
    Payable,
}

impl ReportSide {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Receivable => "AR",
            Self::Payable => "AP",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "AR" => Some(Self::Receivable),
            "AP" => Some(Self::Payable),
            _ => None,
        }
    }
}

// ---------------------------------------------------------------------------
// read cutoff + snapshot token (§11.2 consistent snapshot, §17.4 cursors)
// ---------------------------------------------------------------------------

/// The database snapshot the report was computed against — the recorded
/// cutoff a caller can pin down for multi-page reads (§17.4: a snapshot
/// token/cutoff vector used consistently across pages).
///
/// `xmin:xmax:xip_list` mirrors `pg_current_snapshot()`: a row is part of
/// the snapshot iff its `xmin` committed before `xmax` and is not in
/// `xip` (still in-flight at capture), and its `xmax` delete/update mark
/// is absent or committed after the snapshot. Reports bind these bounds
/// into every table read so a backdated posting can never create
/// contradictory figures between pages (§781).
#[derive(Debug, Clone, PartialEq)]
pub struct SnapshotToken {
    /// `pg_snapshot_xmin` — lower horizon (older transactions all
    /// committed; not needed for the visibility bound, kept for audit).
    pub xmin: i64,
    /// `pg_snapshot_xmax` — one-past-last-assigned xid at capture: rows
    /// written by later transactions are excluded.
    pub xmax: i64,
    /// `pg_snapshot_xip` — transactions in flight at capture; their rows
    /// are excluded even though `xmin < xmax`.
    pub xips: Vec<i64>,
}

impl SnapshotToken {
    /// Parse `pg_current_snapshot()` text (`"xmin:xmax:xip1,xip2"`).
    pub fn parse(text: &str) -> Option<Self> {
        let mut parts = text.splitn(3, ':');
        let xmin: i64 = parts.next()?.trim().parse().ok()?;
        let xmax: i64 = parts.next()?.trim().parse().ok()?;
        let xips: Vec<i64> = parts
            .next()
            .unwrap_or("")
            .split(',')
            .filter(|s| !s.trim().is_empty())
            .map(|s| s.trim().parse::<i64>().ok())
            .collect::<Option<Vec<_>>>()?;
        Some(Self { xmin, xmax, xips })
    }

    /// Canonical text form — what `pg_current_snapshot()::text` emits.
    pub fn render(&self) -> String {
        format!(
            "{}:{}:{}",
            self.xmin,
            self.xmax,
            self.xips
                .iter()
                .map(|x| x.to_string())
                .collect::<Vec<_>>()
                .join(",")
        )
    }
}

/// The recorded read cutoff attached to every report/page — accounting
/// cutoff (`as_of` for as-of reports; `to` for ranged reports), the wall
/// clock at capture, and the snapshot token the page replayed under.
#[derive(Debug, Clone)]
pub struct ReadCutoff {
    /// Report-kind + version of the emitting contract.
    pub spec_version: &'static str,
    /// The report's accounting cutoff (`as_of` date, or `to` of the
    /// statement range), `YYYY-MM-DD`.
    pub accounting_cutoff: String,
    /// Wall-clock capture time (ISO 8601, `+00:00` per render contract).
    pub read_at: String,
    /// The xmin:xmax:xip vector the page was computed under.
    pub snapshot: String,
}

// ---------------------------------------------------------------------------
// cursors (§17.4 — keyset cursors carrying filter/snapshot identity)
// ---------------------------------------------------------------------------

/// Decoded keyset cursor. `report` + `filter_fp` pin the cursor to the
/// report/filter it was minted under — reuse under a different filter is
/// a typed FORBIDDEN, never a silent cross-context page.
#[derive(Debug, Clone)]
pub struct CursorToken {
    /// Report discriminator (e.g. `"ar-aging"`, `"vendor-statement"`).
    pub report: String,
    /// Filter fingerprint — normalized spec fields hashed with the
    /// entity/book scope (see `rows::fingerprint`).
    pub filter_fp: String,
    /// The snapshot token every page replays under.
    pub snapshot: SnapshotToken,
    /// Last emitted key — `(due_date, open_item_id)` for aging, the
    /// `(accounting_date, class ordinal, ref id)` triple for statement
    /// lines.
    pub last_key: String,
    /// Lines/limit emitted so far — guards a misordered cursor reuse.
    pub offset_hint: i64,
}

/// Base64url cursor codec — `serde_json::json!` into raw bytes; no serde
/// derives anywhere in the lane. The codec is hand-rolled (URL-safe,
/// no padding) so the lane adds no dependency.
pub mod cursor {
    use super::{CursorToken, SnapshotToken};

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
            // trailing non-zero partial bits — not produced by encode
            return None;
        }
        Some(out)
    }

    /// Encode a token as URL-safe base64 of its compact JSON form.
    pub fn encode(tok: &CursorToken) -> String {
        let v = serde_json::json!({
            "v": 1,
            "r": tok.report,
            "f": tok.filter_fp,
            "s": tok.snapshot.render(),
            "k": tok.last_key,
            "o": tok.offset_hint,
        });
        b64_encode(v.to_string().as_bytes())
    }

    /// Decode and structural-validate a cursor string.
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
        let snap = v["s"]
            .as_str()
            .and_then(SnapshotToken::parse)
            .ok_or(DecodeErr::Malformed)?;
        // Field-level validation — decoded values reach SQL casts and
        // keyset comparisons, so anything outside the emitted alphabet
        // (`key = date|rank|group|uuid`, `r`/`f` short ascii tokens,
        // `o` a small counter) is a malformed cursor, not a storage
        // error.
        let report = v["r"].as_str().unwrap_or_default();
        let filter_fp = v["f"].as_str().unwrap_or_default();
        let last_key = v["k"].as_str().unwrap_or_default();
        let offset_hint = v["o"].as_i64().unwrap_or(-1);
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
            snapshot: snap,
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

// ---------------------------------------------------------------------------
// aging report
// ---------------------------------------------------------------------------

/// `sme.aging` request. `as_of` is the accounting cutoff: only events
/// with `accounting_date <= as_of` fold into residuals — post-cutoff
/// allocations never retroactively change the as-of picture.
#[derive(Debug, Clone)]
pub struct AgingSpec {
    /// Accounting cutoff the residuals are folded at.
    pub as_of: AccountingDate,
    /// Optional party restriction.
    pub party_id: Option<Uuid>,
    /// Optional book restriction — defaults to the context book.
    pub book_id: Option<Uuid>,
    /// Optional currency restriction (ISO code).
    pub currency: Option<String>,
    /// Ascending overdue-day boundaries; default `[30, 60, 90]` produces
    /// buckets `CURRENT, 1-30, 31-60, 61-90, 91+`.
    pub bucket_days: Option<Vec<i64>>,
    /// Page size (clamped `1..=200`).
    pub limit: i64,
    /// Keyset cursor from a previous page.
    pub cursor: Option<String>,
}

impl AgingSpec {
    /// Normalized bucket boundaries (ascending, deduped, non-negative).
    pub fn buckets(&self) -> Vec<i64> {
        let mut b = self.bucket_days.clone().unwrap_or_else(|| vec![30, 60, 90]);
        b.retain(|d| *d > 0);
        b.sort_unstable();
        b.dedup();
        b
    }
}

/// One aged open item — residual folded from append-only allocation
/// events at `as_of`, bucketed by `days_overdue = as_of - due_date`.
#[derive(Debug, Clone)]
pub struct AgingRow {
    pub open_item_id: Uuid,
    pub party_id: Uuid,
    pub document_number: String,
    pub book_id: Uuid,
    pub currency: String,
    pub original_amount: Decimal,
    /// Net allocations standing at `as_of` (applies minus consumed
    /// reversals — both legs must pre-date the cutoff).
    pub allocated_as_of: Decimal,
    /// `original - allocated_as_of` — zero-residual items are excluded.
    pub residual_as_of: Decimal,
    pub due_date: String,
    /// `as_of - due_date` in days (≤ 0 = not yet due → CURRENT bucket).
    pub days_overdue: i64,
    /// Bucket index (`0` = CURRENT/not overdue).
    pub bucket: usize,
    pub bucket_label: String,
}

/// Per-currency bucket totals — never summed across currencies.
#[derive(Debug, Clone)]
pub struct AgingTotals {
    pub currency: String,
    /// One total per emitted bucket (len = `bucket_days.len() + 1`).
    pub bucket_totals: Vec<Decimal>,
    /// Items counted in this currency's aging.
    pub item_count: i64,
}

/// What is overdue on one side at a cutoff: how many open items are past
/// their due date and what is still owed on them, per currency (never summed
/// across currencies). Items due on or after the cutoff are not counted.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct OverdueSummary {
    pub items: i64,
    pub totals: BTreeMap<String, Decimal>,
}

/// The aging report — paged rows plus whole-filter totals.
#[derive(Debug, Clone)]
pub struct AgingReport {
    pub read_cutoff: ReadCutoff,
    pub side: ReportSide,
    pub as_of: String,
    /// Emitted bucket labels (`CURRENT`, `1-30`, …).
    pub bucket_labels: Vec<String>,
    /// Keyset page of items still open at `as_of`, ordered
    /// `(due_date, open_item_id)`.
    pub rows: Vec<AgingRow>,
    /// Whole-filter per-currency totals (computed under the same
    /// snapshot, constant statement count).
    pub totals: Vec<AgingTotals>,
    pub next_cursor: Option<String>,
    pub has_more: bool,
}

// ---------------------------------------------------------------------------
// party statement (customer / vendor)
// ---------------------------------------------------------------------------

/// `sme.statement` request — one party, one date range.
#[derive(Debug, Clone)]
pub struct StatementSpec {
    /// The party whose statement is rendered.
    pub party_id: Uuid,
    /// Inclusive range start — the opening balance folds events strictly
    /// before this date.
    pub from: AccountingDate,
    /// Inclusive range end — the closing balance folds events `<= to`.
    pub to: AccountingDate,
    /// Optional book restriction — defaults to the context book.
    pub book_id: Option<Uuid>,
    /// Optional currency restriction; absent → one statement per
    /// currency the party has facts in.
    pub currency: Option<String>,
    /// Page size for the chronological line stream.
    pub limit: i64,
    /// Keyset cursor from a previous page.
    pub cursor: Option<String>,
}

/// Statement line kinds — position deltas are what make
/// `opening + Σ lines = closing` hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatementLineKind {
    /// An open item materialized (invoice issued / bill posted):
    /// `+original_amount`.
    DocumentIssued,
    /// A settlement source materialized (receipt/payment declared,
    /// credit/debit note issued, write-off or void absorption):
    /// `-declared_total`.
    SettlementDeclared,
    /// An allocation APPLY event — narrative only (delta 0: debt moves
    /// from "open item" to "consumed settlement").
    AllocationApplied,
    /// An allocation REVERSAL event — narrative only (delta 0).
    AllocationReversed,
    /// A linked money event consumed settlement residual without an
    /// allocation (refund paid out / vendor refund received):
    /// `+amount`.
    SettlementConsumed,
    /// The settlement closed `REVERSED` — its held residual released:
    /// `+held_at_release`.
    SettlementReleased,
}

impl StatementLineKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::DocumentIssued => "DOCUMENT_ISSUED",
            Self::SettlementDeclared => "SETTLEMENT_DECLARED",
            Self::AllocationApplied => "ALLOCATION_APPLIED",
            Self::AllocationReversed => "ALLOCATION_REVERSED",
            Self::SettlementConsumed => "SETTLEMENT_CONSUMED",
            Self::SettlementReleased => "SETTLEMENT_RELEASED",
        }
    }
}

/// One chronological statement line.
#[derive(Debug, Clone)]
pub struct StatementLine {
    /// `YYYY-MM-DD` — the accounting date the fact posts at.
    pub accounting_date: String,
    pub kind: StatementLineKind,
    /// Settlement/document kind detail (`RECEIPT`, `CREDIT_NOTE`,
    /// `WRITE_OFF`, `VOID_ABSORB`, `PAYMENT`, `DEBIT_NOTE`, `REFUND`,
    /// `CHARGEBACK`).
    pub source_kind: String,
    /// Signed position delta in the statement currency — `0.0000` for
    /// narrative-only lines.
    pub amount: Decimal,
    pub currency: String,
    /// Human-facing reference — document number, source_ref, etc.
    pub reference: String,
    /// Typed references for drill-down (open_item_id, settlement_id,
    /// allocation_id, payment_id, journal_id).
    pub open_item_id: Option<Uuid>,
    pub settlement_id: Option<Uuid>,
    pub allocation_id: Option<Uuid>,
    pub payment_id: Option<Uuid>,
    pub journal_id: Option<Uuid>,
}

/// The net-position components a statement discloses — the party's
/// position is `items_residual - settlements_held`.
#[derive(Debug, Clone)]
pub struct PositionComponents {
    /// Σ residual over the party's open items at `to`.
    pub items_residual: Decimal,
    /// Σ settlement residual still held at `to` (unapplied
    /// cash/advance + unapplied note credit).
    pub settlements_held: Decimal,
}

/// One currency's statement inside the per-party report.
#[derive(Debug, Clone)]
pub struct PartyStatement {
    pub party_id: Uuid,
    pub book_id: Uuid,
    pub currency: String,
    /// Net position strictly before `from`.
    pub opening_balance: Decimal,
    /// Net position at `to` — equals `opening + Σ line.amount`.
    pub closing_balance: Decimal,
    /// The page of lines for `(from, to]` ordered
    /// `(accounting_date, class, ref)`.
    pub lines: Vec<StatementLine>,
    pub components: PositionComponents,
    /// Total in-range line count (independent of the page).
    pub line_count: i64,
    pub next_cursor: Option<String>,
    pub has_more: bool,
}

/// The statement report — one `PartyStatement` per currency, never
/// summed across currencies.
#[derive(Debug, Clone)]
pub struct StatementReport {
    pub read_cutoff: ReadCutoff,
    pub side: ReportSide,
    pub party_id: Uuid,
    pub range: (String, String),
    pub statements: Vec<PartyStatement>,
    /// Report-level keyset cursor minted from the heaviest statement's
    /// last line — replays every statement's line stream under the same
    /// snapshot.
    pub next_cursor_injected: Option<String>,
    pub has_more: bool,
}

// ---------------------------------------------------------------------------
// subledger/GL control tie-out
// ---------------------------------------------------------------------------

/// `sme.control_tie_out` request — book-scoped; `currency` restricts to
/// one currency group.
#[derive(Debug, Clone)]
pub struct TieOutSpec {
    /// Accounting cutoff — both legs fold events `<= as_of`.
    pub as_of: AccountingDate,
    /// Book to reconcile — defaults to the context book.
    pub book_id: Option<Uuid>,
    /// Optional currency restriction.
    pub currency: Option<String>,
}

/// One (side, currency, control account) reconciliation line — GL
/// balance vs the subledger's expected control total.
#[derive(Debug, Clone)]
pub struct TieOutRow {
    pub side: ReportSide,
    pub currency: String,
    /// The control account actually used (resolved mapping or the
    /// account stamped on items — never name-inferred).
    pub account_id: Uuid,
    pub account_number: String,
    /// GL balance on this account at `as_of` (dr−cr for AR, cr−dr for
    /// AP — the side's natural sign convention).
    pub gl_balance: Decimal,
    /// Journal lines contributing to `gl_balance`.
    pub gl_line_count: i64,
    /// Σ open-item residuals at `as_of` stamped to this account.
    pub subledger_residual: Decimal,
    /// Settlement residual held against this account (unapplied
    /// credit/debit note — its GL leg posted at issue).
    pub settlement_held: Decimal,
    /// `subledger_residual - settlement_held` — what a clean book's GL
    /// should read.
    pub expected: Decimal,
    /// `gl_balance - expected` — zero for a clean book.
    pub difference: Decimal,
    /// Functional-currency equivalent of `gl_balance` — only present
    /// where stored posting conversion (`functional_debit/credit`)
    /// differs from the transaction amount.
    pub functional_gl_balance: Option<Decimal>,
}

/// A typed gap — a required `AccountRole` unmapped in the scope; the
/// report exposes it instead of substituting a guessed account.
#[derive(Debug, Clone)]
pub struct TypedGap {
    pub side: Option<ReportSide>,
    pub currency: Option<String>,
    /// The unmapped role (`AR_CONTROL`, `AP_CONTROL`, `CUSTOMER_ADVANCE`,
    /// `VENDOR_ADVANCE`).
    pub role: String,
    /// What the gap blocks (`"tie_out"`, `"advance_gl_check"`, …).
    pub scope: String,
    pub reason: String,
}

/// The control tie-out report — typed rows + gaps, whole book.
#[derive(Debug, Clone)]
pub struct ControlTieOut {
    pub read_cutoff: ReadCutoff,
    pub book_id: Uuid,
    pub as_of: String,
    pub rows: Vec<TieOutRow>,
    pub gaps: Vec<TypedGap>,
}

// ---------------------------------------------------------------------------
// money snapshot (home projection)
// ---------------------------------------------------------------------------

/// `sme.money_snapshot` request — the dashboard money projection.
#[derive(Debug, Clone)]
pub struct MoneySnapshotSpec {
    /// Accounting cutoff.
    pub as_of: AccountingDate,
    /// Book — defaults to the context book.
    pub book_id: Option<Uuid>,
    /// Optional currency restriction.
    pub currency: Option<String>,
}

/// One projected figure with its source lineage — which tables/accounts
/// fed the number (FIN-013: no figure without disclosed basis).
#[derive(Debug, Clone)]
pub struct MoneyFigure {
    /// Figure key (`cash_position`, `ar_outstanding`, `ap_outstanding`,
    /// `ar_overdue`, `ap_overdue`, `customer_advance_held`,
    /// `vendor_advance_held`, `customer_advance_gl`, `vendor_advance_gl`).
    pub key: String,
    pub currency: String,
    pub amount: Decimal,
    /// Functional equivalent where a stored posting conversion exists
    /// (journal-derived figures only).
    pub functional_amount: Option<Decimal>,
    /// Source lineage — accounts, tables, row counts.
    pub source: serde_json::Value,
}

/// The money snapshot — per-currency figures plus typed gaps.
#[derive(Debug, Clone)]
pub struct MoneySnapshot {
    pub read_cutoff: ReadCutoff,
    pub book_id: Uuid,
    pub as_of: String,
    pub figures: Vec<MoneyFigure>,
    pub gaps: Vec<TypedGap>,
}
