//! Command-type constants for the ledger event stream.
//!
//! The in-transaction projectors that once ran here were retired with the
//! legacy runtime (RM-02/RM-03): `chart_of_accounts` is the canonical
//! account master written by `finance::accounts`, and `book_journals`/
//! `book_journal_lines` are written by the posting bridge / books legs —
//! never by a `commit()` projector. `projected_ledger_entries`,
//! `chart_of_accounts.current_balance`, and `tax_postings` are frozen
//! historical tables: no runtime code writes them (RM-04/05/06). The
//! migration tool (`finance::migration`) decodes the historical rows from
//! `events.data` directly.

/// Command type carrying balanced journal lines (reference contract name).
pub const BOOK_JOURNAL_ENTRY: &str = "BOOK_JOURNAL_ENTRY";

/// Command type naming historical `ACCOUNT_UPSERT` events — kept because
/// migration replay/fixtures still decode and re-append that history; no
/// runtime producer remains (RM-02).
pub const ACCOUNT_UPSERT: &str = "ACCOUNT_UPSERT";

/// Canonical secondary-book journal — appended by `books::legs` inside the
/// canonical runtime; its projection is the explicit book rows the handler
/// writes in the same transaction, never a legacy projector (ADR-03).
pub const SECONDARY_BOOK_JOURNAL_ENTRY: &str = "SECONDARY_BOOK_JOURNAL_ENTRY";

/// AI-reconciliation override record — a marker command: appended to the
/// event store verbatim and intentionally unprojected (Req 8.7).
pub const RECONCILIATION_OVERRIDE: &str = "RECONCILIATION_OVERRIDE";
