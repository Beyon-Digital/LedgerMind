//! Finance OS temporal reporting (X03 — §15.2, §17.4): report snapshots
//! with commit-aware manifests and complete figure→source lineage.
//!
//! **Two clocks, everywhere.** Every query applies both bounds:
//! the accounting bound (`accounting_date` — "as accounted for date D")
//! and the recorded bound (`head_seq <= heads[book]` — "as known at
//! recorded cutoff T", read from `book_heads.head`, the transactional
//! per-book commit watermark of §6.6 — never a `MAX(sequence)` guess).
//! A backdated posting (`accounting_date <= D`, `head_seq > H`) changes
//! the accounting view and can never enter a pinned page; a post-dated
//! posting (`accounting_date > D`, `head_seq <= H`) is the mirror.
//!
//! **Snapshot manifests.** `temporal.snapshot.capture` records an
//! immutable `temporal_snapshot_manifests` row carrying the entity/book
//! set, currencies, policy versions, both cutoffs, projection versions,
//! and the retained-history coverage block. The id is content-derived —
//! identical facts dedupe to the same row.
//!
//! **Consistent paged browsing.** Report cursors carry the head vector
//! (plus report/filter fingerprints + entity binding), so every page of
//! a multi-page browse reads the identical committed picture — a
//! concurrent backdated posting cannot produce contradictory opening
//! balances between pages.
//!
//! **Source lineage.** `temporal.lineage` walks the figure → journal
//! lines → journal → command receipt → effects → source event →
//! migration classification → evidence edges → reversal parent chain —
//! typed queries where P09 edges don't exist, `present:false` markers
//! where hops are absent, and a `POSTED`/`BACKFILLED`/`PARTIAL`/`UNKNOWN`
//! provenance verdict per journal. Legacy ranges without retained
//! history surface as `PARTIAL_HISTORY` coverage — never reconstructed.
//!
//! **Read-only.** The only write is the manifest row itself (an
//! immutable read-side artifact) — no path into domain state.
//!
//! Wiring: `pub mod temporal;` belongs at the end of
//! `apps/core/src/finance/mod.rs` (controller-owned file — the exact
//! line is in `docs/finance-os/proposals/X03/registration.md`).

mod coverage;
mod cutoff;
pub mod ddl;
mod digest;
mod error;
mod lineage;
mod manifest;
mod report;
mod rowutil;
pub mod service;
pub mod types;

pub use error::TemporalError;
pub use types::*;
