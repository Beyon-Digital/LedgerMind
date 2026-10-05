//! Command-type dispatch registry (HC03, simplified HC11) — the single
//! table deciding which `command_type`s `commit()` may append.
//!
//! Post-cutover every registered type is append-only inside `commit()`:
//!
//! - `BOOK_JOURNAL_ENTRY` / `SECONDARY_BOOK_JOURNAL_ENTRY` — canonical
//!   lineage: the UoW handler (posting bridge / secondary-book legs) writes
//!   `book_journals`/`book_journal_lines`/`book_heads` in the same
//!   transaction; the event row is history, not the writer.
//! - `RECONCILIATION_OVERRIDE` — recorded-by-design marker carrying no
//!   projection.
//!
//! The legacy projectors and the `ACCOUNT_UPSERT`/`LEDGER_SEED` types were
//! retired with the legacy runtime (RM-02/RM-03/RM-11): unknown types still
//! reject BEFORE the event insert (`unmapped_command_type`) — a caller can
//! never report success for work the projection boundary did not
//! understand.

/// Whether `commit()` may append this command type.
pub fn registered(command_type: &str) -> bool {
    matches!(
        command_type,
        super::projections::BOOK_JOURNAL_ENTRY
            | super::projections::SECONDARY_BOOK_JOURNAL_ENTRY
            | super::projections::RECONCILIATION_OVERRIDE
    )
}
