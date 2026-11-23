//! The legacy projection bridge — the `journal.post` handler the UoW runs
//! inside the command transaction.
//!
//! Order of operations (the contract lock order the UoW already started —
//! authorization fence → receipt → `FOR SHARE` period guards — is preserved
//! and never inverted):
//!
//! 1. operation + scope guards (unknown command types never reach the
//!    ledger — §6.6 "do not let a new-domain command use the legacy
//!    behavior that records an unknown event without projections");
//! 2. book + covering-period semantic evaluation (`PERIOD_CLOSED` before
//!    any write — the §5 gate);
//! 3. plan decode/validation against the functional currency;
//! 4. account + dimension-set resolution (existing, active, allowed);
//! 5. `record_first_posting` — the currency-immutability gate engages
//!    atomically with the first posting;
//! 6. `ledger::command::commit` — the single native write path; its event
//!    append runs inside THIS transaction (append-only — no runtime
//!    projector survives the legacy-lane deletion);
//! 7. book-aware rows (`book_journals`, `book_journal_lines`) + the
//!    transactional `book_heads` watermark;
//! 8. `HandlerOutcome` carrying effects that name the produced rows.
//!
//! The same handler runs `journal.reverse` (roadmap phase 3c): the operation
//! gate admits it, the plan is the exact mirror of the original journal built
//! by [`super::reverse`] inside the transaction, the covering period's guard
//! is taken here as the first lock (the envelope declares no scope for it),
//! and the header is written with `reversal_of` set to the original.

use std::collections::HashMap;

use sea_orm::{DatabaseTransaction, Statement};
use uuid::Uuid;

use crate::db::observe;
use crate::finance::commands::digest;
use crate::finance::commands::error::CommandError;
use crate::finance::commands::types::{BusinessId, HandlerOutcome, NewEffect, OutcomeKind};
use crate::finance::commands::uow::{self, Invocation};
use crate::finance::context::error as vocab;
use crate::finance::context::{self, AccountingDate, FiscalPeriod, PeriodState};
use crate::ledger;
use crate::render::format_money;

use super::error::PostingError;
use super::plan::{self, PlanLine, PostingPlan};
use super::reverse;
use super::rows::{self, BookJournal, BookJournalLine};
use super::service::{
    BOOK_JOURNAL_EFFECT_KEY, BOOK_JOURNAL_KIND, JOURNAL_POST, JOURNAL_REVERSE,
    LEDGER_EVENT_EFFECT_KEY, LEDGER_EVENT_KIND,
};

/// The handler — every error aborts the whole unit of work (the receipt's
/// own claim row included); nothing persists partially.
pub async fn run(
    tx: &DatabaseTransaction,
    inv: Invocation,
) -> Result<HandlerOutcome, CommandError> {
    // 1. Operation gate — only `journal.post` and `journal.reverse` post.
    //    Anything else routed here is rejected, never silently recorded
    //    (handoff §6.6).
    let reversing = match inv.envelope.command_type.as_str() {
        JOURNAL_POST => false,
        JOURNAL_REVERSE => true,
        _ => return Err(PostingError::feature_unavailable("unmapped_command_type").into()),
    };
    // A post declares its scope; a reversal resolves its date in the
    // transaction and so declares none.
    let scope =
        if reversing {
            None
        } else {
            Some(inv.envelope.posting.clone().ok_or_else(|| {
                CommandError::from(PostingError::forbidden("posting_scope_required"))
            })?)
        };
    let book_id = inv
        .envelope
        .effective_book(&inv.context)
        .ok_or_else(|| CommandError::from(PostingError::forbidden("book_unresolved")))?;
    // Posting targets exactly one book this era — the scope the UoW guarded
    // must be exactly that book (a wider scope cannot masquerade).
    if let Some(scope) = &scope {
        if scope.book_ids != [book_id] {
            return Err(PostingError::forbidden("posting_scope_book_mismatch").into());
        }
    }

    // 2. Book + period resolution through the P04 context.
    let book = context::get_book(tx, book_id)
        .await?
        .ok_or_else(|| PostingError::not_found("books", book_id))?;
    if book.entity_id != inv.context.entity_id() {
        return Err(PostingError::forbidden("book_scope_mismatch").into());
    }
    // LM-PAR-03 — PRIMARY/SECONDARY plans stay distinct: the generic
    // posting bridge only ever writes primary-book journals. A secondary
    // book here is rejected outright, never contaminated into primary
    // projections; secondary legs enter through `books::legs` instead.
    if book.kind != context::BookKind::Primary {
        return Err(PostingError::forbidden("book_kind_mismatch:secondary_not_postable").into());
    }
    if book.lifecycle != context::BookLifecycle::Active {
        return Err(PostingError::retryable(format!(
            "book_not_active:{}",
            book.lifecycle.as_str()
        ))
        .into());
    }
    // A reversal reads its original now: the target date is the request's or
    // the default the original's period decides.
    let (accounting_date, original) = match &scope {
        Some(scope) => (scope.accounting_date, None),
        None => {
            let request = reverse::decode_request(&inv.envelope.payload)?;
            let prepared = reverse::load(tx, book_id, inv.context.entity_id(), &request).await?;
            (prepared.date, Some(prepared))
        }
    };
    let periods = context::period_guard_for(tx, &[book_id], &accounting_date).await?;
    if reversing {
        reverse::ensure_open(&periods, book_id, &accounting_date)?;
    }
    let period = evaluate_covering(&periods, book_id, &accounting_date)?;

    // 3. Functional currency + plan validation.
    let profile = context::get_entity_profile(tx, inv.context.entity_id())
        .await?
        .ok_or_else(|| PostingError::dependency("entity_profile_missing"))?;
    let plan = match &original {
        Some(prepared) => reverse::mirror(prepared, book_id, &profile.functional_currency)?,
        None => {
            let plan = plan::decode(&inv.envelope.payload, &profile.functional_currency)?;
            if plan.book_id != book_id {
                return Err(PostingError::forbidden("plan_book_mismatch").into());
            }
            if plan.accounting_date != accounting_date {
                return Err(PostingError::forbidden("plan_date_mismatch").into());
            }
            plan
        }
    };

    // 4. Accounts (existing + active + allowed) and dimension sets.
    let accounts = resolve_accounts(tx, &plan).await?;
    if let Some(prepared) = &original {
        reverse::verify_accounts(prepared, &accounts)?;
    }
    verify_dimension_sets(tx, inv.context.entity_id(), &plan).await?;

    // 5. Business-aggregate locks, in the documented sorted order *before*
    //    the journal writes — the `book_journal_lines` inserts below take
    //    FK share-locks on account rows in plan order, so without
    //    pre-locking, two lanes holding different account rows could
    //    deadlock each other (lane A holds acct-X waiting on the head row;
    //    lane B holds the head row waiting on the FK-check share-lock of
    //    acct-X). The entity profile sorts ahead of accounts — and EVERY
    //    lane locks it here: the `book_journals.entity_id` FK check runs
    //    `FOR KEY SHARE` after the head advance, so a lane that skipped
    //    this lock could hold the head while a stamping lane holds the
    //    profile `FOR UPDATE` — each then waits on the other's row.
    if profile.first_posted_at.is_none() {
        context::record_first_posting(tx, inv.context.entity_id()).await?;
    } else {
        context::lock_profile_key_share(tx, inv.context.entity_id()).await?;
    }
    lock_accounts_sorted(tx, &accounts).await?;

    // 6. The bridge — deterministic identities, then the native commit.
    let reversal_of = original.as_ref().map(|p| p.original.id);
    let journal_id = digest::effect_identity(&inv.command_id, BOOK_JOURNAL_EFFECT_KEY);
    let event_effect_id = digest::effect_identity(&inv.command_id, LEDGER_EVENT_EFFECT_KEY);
    let outcome = ledger::command::commit(
        tx,
        ledger::command::CommitCommand {
            user_id: inv.context.principal().id().to_string(),
            command_type: ledger::projections::BOOK_JOURNAL_ENTRY.to_string(),
            aggregate_id: journal_id,
            expected_version: 0,
            raw_json_payload: event_payload(&plan, &accounts, reversal_of).to_string(),
            execution_id: Some(event_effect_id),
        },
    )
    .await?;
    if !outcome.success {
        // A failed semantic result aborts the UoW (handoff §1.1) — the
        // ledger call's own writes roll back with everything else.
        return Err(CommandError::new(
            vocab::VERSION_CONFLICT,
            format!("ledger_commit:{}", outcome.tracking_error),
            "re-read the resource and resubmit with a fresh expected version",
        ));
    }

    let event_id = rows::event_id_for_execution(tx, event_effect_id)
        .await?
        .ok_or_else(|| PostingError::retryable("event_missing_after_commit"))?;

    // 7. Book-aware projections — inside the same transaction.
    let head = rows::advance_book_head(tx, book_id, journal_id).await?;
    rows::insert_journal(
        tx,
        &BookJournal {
            id: journal_id,
            book_id,
            entity_id: inv.context.entity_id(),
            fiscal_period_id: period.id,
            head_seq: head,
            accounting_date,
            description: plan.description.clone(),
            source_event_id: event_id,
            command_id: inv.command_id,
            reversal_of,
        },
    )
    .await?;
    let journal_lines: Vec<BookJournalLine> = plan
        .lines
        .iter()
        .map(|line| {
            journal_line(
                &plan,
                line,
                &inv.command_id,
                journal_id,
                book_id,
                event_id,
                &accounts,
            )
        })
        .collect();
    rows::insert_journal_lines(tx, &journal_lines).await?;

    // 8. Outcome — effects name the produced rows; the receipt stores the
    //    journal identity + commit-ordered number verbatim.
    let mut result = serde_json::json!({
        "journal_id": journal_id.to_string(),
        "journal_number": head,
        "event_id": event_id.to_string(),
        "book_id": book_id.to_string(),
        "fiscal_period_id": period.id.to_string(),
        "accounting_date": accounting_date.to_db_string(),
        "committed_version": outcome.dynamic_version,
        "deduplicated": outcome.deduplicated,
        "lines": plan.lines.len(),
    });
    if let Some(original) = reversal_of {
        result["reversal_of"] = serde_json::json!(original.to_string());
    }
    let effects = vec![
        NewEffect {
            effect_kind: LEDGER_EVENT_KIND.into(),
            effect_key: LEDGER_EVENT_EFFECT_KEY.into(),
            target_book_id: Some(book_id),
            target: Some("events".into()),
            request_digest: None,
            outcome: OutcomeKind::Succeeded,
            result_ref: Some(event_id.to_string()),
        },
        NewEffect {
            effect_kind: BOOK_JOURNAL_KIND.into(),
            effect_key: BOOK_JOURNAL_EFFECT_KEY.into(),
            target_book_id: Some(book_id),
            target: Some("book_journals".into()),
            request_digest: None,
            outcome: OutcomeKind::Succeeded,
            result_ref: Some(journal_id.to_string()),
        },
    ];
    let mut business_ids = vec![
        BusinessId {
            kind: "journal".into(),
            id: journal_id.to_string(),
        },
        BusinessId {
            kind: "journal_number".into(),
            id: head.to_string(),
        },
    ];
    if let Some(original) = reversal_of {
        business_ids.push(BusinessId {
            kind: "reversal_of".into(),
            id: original.to_string(),
        });
    }
    let mut o = uow::succeeded(result, business_ids, effects);
    o.state_before_digest = Some(digest::sha256_hex(&format!(
        "book:{book_id}:head:{}",
        head - 1
    )));
    o.state_after_digest = Some(digest::sha256_hex(&format!("book:{book_id}:head:{head}")));
    let mut audit_detail = serde_json::json!({
        "journal_id": journal_id.to_string(),
        "head_seq": head,
        "event_id": event_id.to_string(),
    });
    if let Some(original) = reversal_of {
        audit_detail["reversal_of"] = serde_json::json!(original.to_string());
    }
    o.audit_detail = Some(audit_detail);
    Ok(o)
}

/// Semantic period evaluation: the covering period must exist and accept
/// posting (`OPEN` only — SOFT_CLOSED/CLOSED/LOCKED reject pre-write).
fn evaluate_covering(
    periods: &[FiscalPeriod],
    book_id: Uuid,
    date: &AccountingDate,
) -> Result<FiscalPeriod, PostingError> {
    let period = periods
        .iter()
        .find(|p| p.book_id == book_id)
        .ok_or_else(|| {
            PostingError::period_closed(format!(
                "no_covering_period:{book_id}:{}",
                date.to_db_string()
            ))
        })?;
    if period.state != PeriodState::Open {
        return Err(
            context::ContextError::period_not_open(period.id, period.state.as_str()).into(),
        );
    }
    Ok(period.clone())
}

/// Every line's account must exist and be active (`is_active`) — the §6.6
/// "existing active allowed account" rule. Returns number → (id, name, type)
/// so the event payload carries the account hints history expects.
async fn resolve_accounts(
    tx: &DatabaseTransaction,
    plan: &PostingPlan,
) -> Result<HashMap<String, (Uuid, String, String)>, PostingError> {
    // One bounded fetch for the plan's distinct account numbers — the
    // semantic walk below still iterates plan order so the first
    // not_found / account_inactive error is byte-identical to the
    // per-line loop it replaces.
    let mut numbers: Vec<String> = Vec::with_capacity(plan.lines.len());
    for line in &plan.lines {
        if !numbers.contains(&line.account_number) {
            numbers.push(line.account_number.clone());
        }
    }
    if numbers.is_empty() {
        return Ok(HashMap::new());
    }
    let rows = observe::query_all(
        tx,
        Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT id::text, account_number, is_active, account_name, account_type \
             FROM chart_of_accounts WHERE account_number = ANY($1::varchar[])",
            [numbers.into()],
        ),
    )
    .await?;
    let mut fetched: HashMap<String, (Uuid, String, String, bool)> =
        HashMap::with_capacity(rows.len());
    for row in &rows {
        let number: String = row
            .try_get("", "account_number")
            .map_err(|e| PostingError::retryable(format!("account_decode:{e}")))?;
        let id = Uuid::parse_str(
            &row.try_get::<String>("", "id")
                .map_err(|e| PostingError::retryable(format!("account_decode:{e}")))?,
        )
        .map_err(|_| PostingError::retryable("account_id_decode"))?;
        let name: String = row
            .try_get("", "account_name")
            .map_err(|e| PostingError::retryable(format!("account_decode:{e}")))?;
        let ty: String = row
            .try_get("", "account_type")
            .map_err(|e| PostingError::retryable(format!("account_decode:{e}")))?;
        let active: bool = row
            .try_get("", "is_active")
            .map_err(|e| PostingError::retryable(format!("account_decode:{e}")))?;
        fetched.insert(number, (id, name, ty, active));
    }
    let mut accounts = HashMap::with_capacity(plan.lines.len());
    for line in &plan.lines {
        if accounts.contains_key(&line.account_number) {
            continue;
        }
        let (id, name, ty, active) = fetched
            .get(&line.account_number)
            .ok_or_else(|| PostingError::not_found("chart_of_accounts", &line.account_number))?;
        if !*active {
            return Err(PostingError::forbidden(format!(
                "account_inactive:{}",
                line.account_number
            )));
        }
        accounts.insert(line.account_number.clone(), (*id, name.clone(), ty.clone()));
    }
    Ok(accounts)
}

/// `FOR UPDATE` on every account the posting touches, in sorted `id` order —
/// the "sorted business aggregates" tier of the lock contract. Taken before
/// the journal writes so the line inserts' FK share-locks after the head
/// advance find rows already exclusively held by this transaction.
async fn lock_accounts_sorted(
    tx: &DatabaseTransaction,
    accounts: &HashMap<String, (Uuid, String, String)>,
) -> Result<(), PostingError> {
    let mut ids: Vec<Uuid> = accounts.values().map(|(id, _, _)| *id).collect();
    ids.sort_unstable();
    if ids.is_empty() {
        return Ok(());
    }
    observe::execute(
        tx,
        Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT id FROM chart_of_accounts WHERE id = ANY($1::uuid[]) \
             ORDER BY id FOR UPDATE",
            [ids.iter().map(|i| i.to_string()).collect::<Vec<_>>().into()],
        ),
    )
    .await?;
    Ok(())
}

/// Every referenced dimension set must exist inside the entity.
async fn verify_dimension_sets(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    plan: &PostingPlan,
) -> Result<(), PostingError> {
    // One bounded fetch for the plan's distinct dimension sets, then the
    // same plan-order walk the per-line version ran — the first missing
    // set still raises `dimension_sets` not_found on the same line.
    let mut ids: Vec<Uuid> = Vec::new();
    for line in &plan.lines {
        if let Some(set_id) = line.dimension_set_id {
            if !ids.contains(&set_id) {
                ids.push(set_id);
            }
        }
    }
    if ids.is_empty() {
        return Ok(());
    }
    let rows = observe::query_all(
        tx,
        Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT id::text FROM dimension_sets \
             WHERE id = ANY($1::uuid[]) AND entity_id = $2::uuid",
            [
                ids.iter().map(|i| i.to_string()).collect::<Vec<_>>().into(),
                entity_id.to_string().into(),
            ],
        ),
    )
    .await?;
    let mut found = std::collections::HashSet::with_capacity(rows.len());
    for row in &rows {
        let id = Uuid::parse_str(
            &row.try_get::<String>("", "id")
                .map_err(|e| PostingError::retryable(format!("dimension_set_decode:{e}")))?,
        )
        .map_err(|_| PostingError::retryable("dimension_set_id_decode"))?;
        found.insert(id);
    }
    for line in &plan.lines {
        if let Some(set_id) = line.dimension_set_id {
            if !found.contains(&set_id) {
                return Err(PostingError::not_found("dimension_sets", set_id));
            }
        }
    }
    Ok(())
}

/// The `BOOK_JOURNAL_ENTRY` event payload recorded verbatim into
/// `events.raw_json_payload` — the immutable history row. No runtime
/// projector consumes it post-cutover; the migration tool's decoders read
/// this same shape when replaying legacy events.
fn event_payload(
    plan: &PostingPlan,
    accounts: &HashMap<String, (Uuid, String, String)>,
    reversal_of: Option<Uuid>,
) -> serde_json::Value {
    let mut payload = serde_json::json!({
        "description": plan.description,
        "value_date": plan.accounting_date.to_db_string(),
        "lines": plan.lines.iter().map(|l| {
            let (_, name, ty) = accounts.get(&l.account_number).expect("resolved");
            let mut line = serde_json::json!({
                "account_number": l.account_number,
                "account_name": name,
                "account_type": ty,
                "debit_amount": format_money(&l.debit.amount()),
                "credit_amount": format_money(&l.credit.amount()),
            });
            if let Some(t) = &l.tax {
                line["tax"] = t.clone();
            }
            line
        }).collect::<Vec<_>>(),
    });
    // The immutable history row records the link a reversal's header carries.
    if let Some(original) = reversal_of {
        payload["reversal_of"] = serde_json::json!(original.to_string());
    }
    payload
}

/// One `book_journal_lines` row — deterministic line identity, both
/// transaction and functional amounts carried (equal until E01 FX).
#[allow(clippy::too_many_arguments)]
fn journal_line(
    plan: &PostingPlan,
    line: &PlanLine,
    command_id: &Uuid,
    journal_id: Uuid,
    book_id: Uuid,
    event_id: Uuid,
    accounts: &HashMap<String, (Uuid, String, String)>,
) -> BookJournalLine {
    let (account_id, _, _) = accounts.get(&line.account_number).expect("resolved");
    BookJournalLine {
        // The line row's deterministic identity — a derivation of the
        // command identity, so replay names the same row.
        id: digest::effect_identity(command_id, &format!("journal-line:{}", line.ordinal)),
        journal_id,
        book_id,
        ordinal: line.ordinal as i32,
        account_id: *account_id,
        account_number: line.account_number.clone(),
        accounting_date: plan.accounting_date,
        debit_amount: format_money(&line.debit.amount()),
        credit_amount: format_money(&line.credit.amount()),
        currency: line.currency.as_str().to_string(),
        functional_debit: format_money(&line.debit.amount()),
        functional_credit: format_money(&line.credit.amount()),
        functional_currency: line.currency.as_str().to_string(),
        dimension_set_id: line.dimension_set_id,
        tax_snapshot: line.tax.clone(),
        source_event_id: event_id,
    }
}
