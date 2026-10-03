//! E01 — FX settlement, stored rates and revaluation.
//!
//! Transactional-currency money events and open items convert to
//! functional ONLY through a bound stored rate (`fx_rate_versions` +
//! `fx_rates` — append-only with full source/version/approver
//! provenance). `fx_conversions` is the conversion spine: every
//! carry-affecting step (issue bind, settlement clear, residual park,
//! reversal restore) lands a leg naming the exact rate row used, so
//! replays re-derive identical figures without refetching.
//!
//! Boundaries:
//! - Multi-currency allocations (item.currency ≠ settlement.currency)
//!   stay DISABLED — the wire resolves per item only within
//!   transaction==payment-currency.
//! - Missing rate → `RATE_REQUIRED` (block or `fx.rates.manual`), never
//!   a silent 1:1, never a today's-rate replay.
//! - Revaluation is a versioned schedule (`fx_revaluation_runs` +
//!   `fx_revaluation_lines`); reversal posts the mirrored journal and
//!   flips status — historical postings never mutate.

pub mod carry;
pub mod ddl;
pub mod digest;
pub mod error;
pub mod issue;
pub mod rates;
pub mod revaluation;
pub mod rows;
pub mod rowutil;
pub mod service;
pub mod settlement;
pub mod types;
