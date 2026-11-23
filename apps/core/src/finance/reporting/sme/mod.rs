//! `sme-reporting` (C08) — the Finance OS read-side reporting lane:
//! cutoff-aware AR/AP aging, per-party statements, subledger/GL control
//! tie-out, and the home money-snapshot projection.
//!
//! Contract anchors (normative — `docs/finance-os/handoff.md`):
//!
//! * **§11.2 consistent snapshots** — every report runs under one
//!   `REPEATABLE READ, READ ONLY` transaction whose recorded cutoff
//!   (`clock_timestamp` + `txid_current_snapshot()` as `xmin:xmax:xip`)
//!   is emitted on the report and minted into keyset cursors; paged
//!   replays bind that token's MVCC visibility test into every table
//!   read, so backdated postings can never produce contradictory
//!   figures between pages.
//! * **§11 invariants** — control/GL semantics resolve through
//!   `AccountRole` mappings and the accounts stamped on rows at
//!   materialization; never inferred from account names.
//! * **§17.4 bounded reads** — keyset cursors carry report + filter
//!   identity; statement counts stay constant w.r.t. page position;
//!   folds are single grouped queries over the filter set (no
//!   checkpoint/cache table — temporal snapshots are X03's lane).
//! * **§20 performance** — a report is a bounded set of grouped
//!   SELECTs plus pure-Rust folds over decoded rows.
//! * **§25 C08 acceptance** — aging respects pre-cutoff partial
//!   payments and credit allocations; statements satisfy
//!   `opening + Σ lines = closing`; tie-out exposes both totals + the
//!   difference (zero for a clean book); unmapped roles surface as
//!   typed gaps, never silent fallbacks.
//!
//! Everything folds from append-only event tables
//! (`ar_/ap_open_items`, `_allocation_events`, `_settlement_sources`,
//! `payment_records`, `book_journal_lines`) — never from mutable
//! header or derived-column state.

pub mod aging;
pub mod error;
pub mod fold;
pub mod money;
pub mod rows;
pub mod rowutil;
pub mod service;
pub mod snapshot;
pub mod statements;
pub mod tieout;
pub mod types;

pub use error::SmeReportError;
pub use service::{
    ap_aging, ar_aging, control_tie_out, customer_statement, money_snapshot, overdue_summary,
    vendor_statement,
};
pub use types::{
    AgingRow, AgingSpec, AgingTotals, ControlTieOut, MoneyFigure, MoneySnapshot, MoneySnapshotSpec,
    OverdueSummary, PartyStatement, PositionComponents, ReadCutoff, ReportSide, StatementLine,
    StatementLineKind, StatementReport, StatementSpec, TieOutRow, TieOutSpec, TypedGap,
    REPORT_VERSION,
};
