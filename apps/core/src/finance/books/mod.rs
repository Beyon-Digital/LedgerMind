//! Finance OS secondary books (E02) — the source→book treatment
//! projection: every business source maps to explicit per-book treatment
//! profiles; each book projects its own balanced journal, in its own
//! currency, inside one atomic multi-book transaction.
//!
//! Layout mirrors the E01/P07 lanes:
//! - [`types`] — command vocabulary, specs, treatment rules/maps, the
//!   `SECONDARY_BOOK_JOURNAL_ENTRY` event type.
//! - [`store`] — SQL over `book_treatment_maps`, `book_treatment_rules`,
//!   `book_effect_sources`, `book_initializations` + the extended `books`
//!   columns.
//! - [`legs`] — the leg engine: currency-exact plan building (locked FX
//!   conversion with deterministic residual allocation), sorted account
//!   locking, the primary (P07 bridge) and secondary (book-journal)
//!   runners.
//! - [`batch`] — `books.batch.post` + `books.adjustment.post` handlers.
//! - [`init`] — `books.initialize` handler: declared opening procedure +
//!   bound approval → opening journal → activation.
//! - [`maps`] — `books.map.create` + `books.map.activate` handlers.
//! - [`service`] — the `books.*` command surface over `uow::execute`.
//! - [`error`] — `BooksError` (contract-code vocabulary).
//!
//! Legacy isolation is structural: secondary legs commit ledger events
//! under a distinct `SECONDARY_BOOK_JOURNAL_ENTRY` command type — recorded
//! in `events` (the accounting truth) but never projected into the legacy
//! `chart_of_accounts`/`projected_ledger_entries` surface (ADR-03 — the
//! projections are keyed by event type, and unknown types are
//! recorded-but-unprojected).
//!
//! Wiring: `pub mod books;` belongs in `apps/core/src/finance/mod.rs`
//! (controller-owned — the exact line is in
//! `docs/finance-os/proposals/E02/registration.md`).

pub mod batch;
pub mod ddl;
pub mod error;
pub mod init;
pub mod legs;
pub mod maps;
pub mod service;
pub mod store;
pub mod types;

pub use error::BooksError;
pub use service::{
    activate_treatment_map, create_secondary_book, create_treatment_map, initialize_book,
    post_adjustment, post_batch,
};
pub use types::*;
