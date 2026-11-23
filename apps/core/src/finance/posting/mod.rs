//! Finance OS posting kernel (P07) — book-aware journal posting through the
//! P06 unit of work, with the legacy `ledger::commit` projection bridge.
//!
//! One public entrypoint: [`post_journal`]. It builds a `CommandEnvelope`
//! for the `journal.post` operation whose declared [`PostingScope`] makes
//! the UoW take the covering-period `FOR SHARE` guards (sorted `book_id`)
//! in the contract lock order *before* the handler runs — period guards
//! land after the receipt claim and before every business lock. Inside the
//! same transaction the handler ([`bridge::run`]):
//!
//! 1. evaluates the covering period's state semantically — a missing or
//!    non-`OPEN` period rejects with `PERIOD_CLOSED` before any write;
//! 2. decodes and validates the [`PostingPlan`] (§6.6): existing active
//!    accounts, exactly one non-negative side per line, valid currency,
//!    existing dimension sets, exact decimal balance;
//! 3. stamps `legal_entity_profile.first_posted_at` — the functional-
//!    currency immutability gate engages atomically with the first posting;
//! 4. calls `ledger::command::commit` — the single native write path — with
//!    the deterministic journal identity as the aggregate and the
//!    `LEDGER_EVENT` effect identity as `execution_id` (the ledger's own
//!    dedupe backstop); a `success=false` outcome becomes a
//!    rollback-triggering `CommandError` — the wrapper never sees `Ok`;
//! 5. writes the book-aware projection rows (`book_journals`,
//!    `book_journal_lines`) and advances the transactional `book_heads`
//!    watermark — the commit-ordered per-book journal number, never a
//!    sequence's max (§6.6);
//! 6. returns effects that *name* the produced rows: the `LEDGER_EVENT`
//!    effect's identity is the ledger `execution_id`, the `BOOK_JOURNAL`
//!    effect's identity is `book_journals.id`.
//!
//! Journal and effect identities derive from the command identity
//! (`digest::effect_identity`), so a replay names the identical rows —
//! nothing consults generated randomness.
//!
//! [`reverse_journal`] is the second entrypoint (`journal.reverse`, roadmap
//! phase 3c): the same bridge posts the exact mirror of one existing journal
//! with `reversal_of` set (see `reverse.rs`).
//!
//! Deliberate bounds (recorded in `proposals/P07/contract-impact.md`):
//! posting targets exactly one `ACTIVE` book per command (multi-book
//! journals arrive with SECONDARY books, E02); every line must carry the
//! book's functional currency (FX provenance arrives with E01 — a
//! well-formed foreign currency rejects `RATE_REQUIRED`); unknown command
//! types never reach the ledger — an unmapped operation cannot claim
//! success through the legacy record-only path (handoff §6.6).

pub mod bridge;
pub mod ddl;
pub mod error;
pub mod plan;
pub mod reverse;
pub mod rows;
pub mod service;

pub use error::PostingError;
pub use plan::{JournalPosting, PlanLine, PostingLine, PostingPlan};
pub use reverse::{reverse_journal, ReverseJournal};
pub use rows::{BookHead, BookJournal, BookJournalLine};
pub use service::{
    journal_identity, post_journal, BOOK_JOURNAL_EFFECT_KEY, BOOK_JOURNAL_KIND, JOURNAL_POST,
    JOURNAL_REVERSE, LEDGER_EVENT_EFFECT_KEY, LEDGER_EVENT_KIND,
};
