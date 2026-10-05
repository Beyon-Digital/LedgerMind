//! Command-type dispatch registry (HC03) — the single table binding every
//! ledger `command_type` to its per-runtime handling inside `commit()`.
//!
//! Pre-HC03, `commit()` ran the two legacy projectors for hard-coded types
//! and silently appended everything else as "recorded-but-unprojected".
//! Unknown types now reject BEFORE the event insert
//! (`unmapped_command_type`): a caller can no longer report success for
//! work the projection boundary did not understand.
//!
//! Per-lane dispositions:
//!
//! - [`Lane::Projector`] — an in-transaction projection write runs on
//!   commit. `ACCOUNT_UPSERT` is a projector on *both* lanes:
//!   `chart_of_accounts` is the still-canonical account master (HC03 §5 —
//!   the legacy name predates Finance OS; the canonical posting bridge
//!   resolves accounts from it), so the account-master write is canonical
//!   infrastructure, not a legacy projection.
//! - [`Lane::External`] — no in-commit projection on the canonical lane:
//!   the UoW handler writes canonical projection rows (`book_journals`,
//!   `book_journal_lines`, `book_heads`) in the same transaction; the
//!   event row is lineage, not the writer.
//! - [`Lane::Marker`] — recorded-by-design command types carrying no
//!   projection on either lane (append-only history, e.g. reconciliation
//!   overrides and seed markers).
//! - [`Lane::Unsupported`] — a registered type on a lane it must never
//!   arrive on (a secondary-book journal submitted through the legacy
//!   writer); rejects like an unmapped type.

/// In-commit projection kinds — one per projector function.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProjectorKind {
    /// `projections::apply_journal_entry` — legacy projection writes
    /// (chart balance cache + `projected_ledger_entries` + `tax_postings`).
    /// Never runs on the canonical lane.
    JournalEntry,
    /// `projections::apply_account_upsert` — the account-master write;
    /// `chart_of_accounts` is canonical infrastructure on both lanes.
    AccountUpsert,
}

/// How one lane of `commit()` treats a command type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lane {
    /// Run the named projector inside the commit transaction.
    Projector(ProjectorKind),
    /// Append only — canonical projection rows are written by the UoW
    /// handler in the same transaction.
    External,
    /// Append only — recorded-by-design marker, no projection anywhere.
    Marker,
    /// Registered type on a lane it must not arrive on — reject.
    Unsupported,
}

/// The two-lane disposition for one command type.
#[derive(Debug, Clone, Copy)]
pub struct CommandDisposition {
    /// `canonical_runtime = false` commits.
    pub legacy: Lane,
    /// `canonical_runtime = true` commits.
    pub canonical: Lane,
}

/// Resolve the dispatch for one command type; `None` = unmapped — the
/// caller rejects before any append.
pub fn disposition(command_type: &str) -> Option<CommandDisposition> {
    use Lane::*;
    use ProjectorKind::*;
    Some(match command_type {
        super::projections::BOOK_JOURNAL_ENTRY => CommandDisposition {
            legacy: Projector(JournalEntry),
            canonical: External,
        },
        super::projections::ACCOUNT_UPSERT => CommandDisposition {
            legacy: Projector(AccountUpsert),
            canonical: Projector(AccountUpsert),
        },
        super::projections::SECONDARY_BOOK_JOURNAL_ENTRY => CommandDisposition {
            legacy: Unsupported,
            canonical: External,
        },
        super::projections::RECONCILIATION_OVERRIDE => CommandDisposition {
            legacy: Marker,
            canonical: Marker,
        },
        super::projections::LEDGER_SEED => CommandDisposition {
            legacy: Marker,
            canonical: Marker,
        },
        _ => return None,
    })
}
