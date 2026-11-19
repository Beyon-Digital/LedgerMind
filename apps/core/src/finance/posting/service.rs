//! The posting entrypoint — `journal.post` through the command kernel.
//!
//! [`post_journal`] is the single public path: it resolves the target book
//! (explicit input or the context's bound book), builds the
//! [`CommandEnvelope`] with the declared [`PostingScope`], and runs the
//! bridge handler inside `uow::execute` — one tenant transaction for the
//! receipt, the period guards, the ledger event, both projection sets, and
//! the audit row.

use uuid::Uuid;

use crate::db::DbRegistry;
use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::digest;
use crate::finance::commands::envelope::{CommandEnvelope, PostingScope};
use crate::finance::commands::error::CommandError;
use crate::finance::commands::uow::{self, Execution};

use super::bridge;
use super::error::PostingError;
use super::plan::JournalPosting;

/// The operation the receipt binds (`command_type` / uniqueness key).
pub const JOURNAL_POST: &str = "journal.post";
/// The reversal operation (`journal.reverse`): the bridge posts the exact
/// mirror of an existing journal and links it through `reversal_of`.
pub const JOURNAL_REVERSE: &str = "journal.reverse";
/// Effect kind for the appended ledger event row (`events`).
pub const LEDGER_EVENT_KIND: &str = "LEDGER_EVENT";
/// Effect kind for the produced book journal (`book_journals`).
pub const BOOK_JOURNAL_KIND: &str = "BOOK_JOURNAL";
/// Effect key for the ledger event (the `execution_id` on the commit).
pub const LEDGER_EVENT_EFFECT_KEY: &str = "ledger-event:0";
/// Effect key for the journal — `book_journals.id` IS this derivation.
pub const BOOK_JOURNAL_EFFECT_KEY: &str = "journal:0";

/// The deterministic journal identity — the `journal:0` effect derivation
/// of the command identity. Derivable before execution and stable across
/// replay: this is what `BusinessId("journal")` and the `BOOK_JOURNAL`
/// effect's `result_ref` carry, and what `book_journals.id` stores.
pub fn journal_identity(command_id: &Uuid) -> Uuid {
    digest::effect_identity(command_id, BOOK_JOURNAL_EFFECT_KEY)
}

/// Post one validated journal into an open fiscal period of the target
/// book — atomically with the receipt, the ledger event, both projection
/// sets, and the audit row.
///
/// Resolution order for the book: `input.book_id`, then the context's
/// bound book; neither ⇒ `FORBIDDEN:book_unresolved`. Every domain
/// rejection returns `Err` *before* any write — the whole unit of work
/// rolls back, so a retry with the same key re-executes deterministically.
pub async fn post_journal(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    input: JournalPosting,
) -> Result<Execution, CommandError> {
    let book_id = input
        .book_id
        .or_else(|| ctx.book_id())
        .ok_or_else(|| CommandError::from(PostingError::forbidden("book_unresolved")))?;

    let envelope = CommandEnvelope {
        command_type: JOURNAL_POST.into(),
        contract_version: 1,
        idempotency_key: input.idempotency_key.clone(),
        entity_id: ctx.entity_id(),
        book_id: Some(book_id),
        target: None,
        payload: input.to_payload(book_id),
        source_refs: input.source_refs.clone(),
        correlation_id: input
            .correlation_id
            .clone()
            .or_else(|| ctx.correlation_id().map(str::to_string)),
        causation_id: input
            .causation_id
            .clone()
            .or_else(|| ctx.causation_id().map(str::to_string)),
        approval_id: None,
        policy_revision: None,
        claim_id: input.claim_id,
        posting: Some(PostingScope {
            accounting_date: input.accounting_date,
            book_ids: vec![book_id],
        }),
    };

    uow::execute(registry, ctx, envelope, |tx, inv| {
        Box::pin(bridge::run(tx, inv))
    })
    .await
}
