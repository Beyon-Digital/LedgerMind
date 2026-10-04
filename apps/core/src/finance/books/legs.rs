//! Per-book leg engine — the write path every secondary-books command
//! converges on.
//!
//! A *leg* is one book's balanced journal inside a multi-book batch (or the
//! single journal of an adjustment/initialization). Legs run sequentially
//! inside the caller's transaction: a leg that fails rolls back the whole
//! batch — a partial book projection never survives.
//!
//! PRIMARY legs are P07 journals: they run through
//! [`posting::bridge::run`](crate::finance::posting::bridge::run) under a
//! synthetic `journal.post` invocation (the pattern
//! `commercial::documents::posting::commit_journal` uses), so the legacy
//! projection (`chart_of_accounts`, `projected_ledger_entries`,
//! `tax_postings`) applies exactly as a direct `journal.post` does.
//!
//! SECONDARY legs commit their ledger event under
//! `SECONDARY_BOOK_JOURNAL_ENTRY` — the event lands in `events` (the
//! accounting truth, replayable) but is not a type the legacy projector
//! recognizes, so it never touches the legacy read surface. The leg then
//! writes `book_journals` / `book_journal_lines` / `book_heads` rows
//! through the shared P07 row helpers — each book's journal balances
//! independently in its own currency.

use std::collections::BTreeMap;

use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DatabaseTransaction, Statement};
use uuid::Uuid;

use crate::finance::commands::digest;
use crate::finance::commands::envelope::{CommandEnvelope, PostingScope};
use crate::finance::commands::uow::Invocation;
use crate::finance::context::{self, AccountingDate, CurrencyCode, Money};
use crate::finance::posting::rows::{self, BookJournal, BookJournalLine};
use crate::finance::posting::service::{
    BOOK_JOURNAL_EFFECT_KEY, JOURNAL_POST, LEDGER_EVENT_EFFECT_KEY,
};
use crate::ledger;
use crate::render::format_money;

use super::error::BooksError;
use super::types::{SourceLine, Treatment, TreatmentRule, SECONDARY_BOOK_JOURNAL_ENTRY};

/// One line of a [`BookPlan`] — resolved amounts in both representations:
/// the transaction amounts stay in the source currency (or the book's own
/// for adjustments), the `functional_*` pair is always the book's currency.
#[derive(Debug, Clone)]
pub struct BookPlanLine {
    pub ordinal: usize,
    pub account_number: String,
    pub tx_debit: Decimal,
    pub tx_credit: Decimal,
    pub tx_currency: CurrencyCode,
    pub debit: Decimal,
    pub credit: Decimal,
    pub dimension_set_id: Option<Uuid>,
}

/// A fully built leg: validated, currency-exact, balanced in the book's
/// currency (the "each book balances independently" gate).
#[derive(Debug, Clone)]
pub struct BookPlan {
    pub book_id: Uuid,
    pub book_currency: CurrencyCode,
    pub lines: Vec<BookPlanLine>,
    pub total_debits: Decimal,
    pub total_credits: Decimal,
}

// ---------------------------------------------------------------------------
// Plan construction.
// ---------------------------------------------------------------------------

/// Parse one caller line into exact amounts + a validated account number.
/// Exactly one side may be positive.
fn parse_line(
    line: &SourceLine,
    currency: &CurrencyCode,
    tag: &str,
) -> Result<(Decimal, Decimal), BooksError> {
    let account = line.account_number.trim();
    if account.is_empty() || account.len() > 31 {
        return Err(BooksError::unbalanced(format!(
            "{tag}:account_number_bound"
        )));
    }
    let debit = Money::parse(&line.debit, *currency)
        .map_err(|e| BooksError::unbalanced(format!("{tag}:debit:{}", e.reason())))?;
    let credit = Money::parse(&line.credit, *currency)
        .map_err(|e| BooksError::unbalanced(format!("{tag}:credit:{}", e.reason())))?;
    if debit.is_negative() || credit.is_negative() {
        return Err(BooksError::unbalanced(format!("{tag}:negative_amount")));
    }
    if !debit.is_zero() && !credit.is_zero() {
        return Err(BooksError::unbalanced(format!("{tag}:two_sided")));
    }
    if debit.is_zero() && credit.is_zero() {
        return Err(BooksError::unbalanced(format!("{tag}:zero_line")));
    }
    Ok((debit.amount(), credit.amount()))
}

/// Validate a set of lines already expressed in the book's currency —
/// used for `ADJUST` legs, adjustments, and opening journals. The plan
/// must balance exactly.
pub fn build_direct_plan(
    book_id: Uuid,
    book_currency: &CurrencyCode,
    lines: &[SourceLine],
    tag: &str,
) -> Result<BookPlan, BooksError> {
    if lines.is_empty() {
        return Err(BooksError::unbalanced(format!("{tag}:lines_empty")));
    }
    if lines.len() > 500 {
        return Err(BooksError::unbalanced(format!("{tag}:lines_bound")));
    }
    let mut plan_lines = Vec::with_capacity(lines.len());
    let mut total_debits = Decimal::ZERO;
    let mut total_credits = Decimal::ZERO;
    for (ordinal, line) in lines.iter().enumerate() {
        let (debit, credit) = parse_line(line, book_currency, &format!("{tag}:{ordinal}"))?;
        total_debits += debit;
        total_credits += credit;
        plan_lines.push(BookPlanLine {
            ordinal,
            account_number: line.account_number.trim().to_string(),
            tx_debit: debit,
            tx_credit: credit,
            tx_currency: *book_currency,
            debit,
            credit,
            dimension_set_id: line.dimension_set_id,
        });
    }
    if total_debits != total_credits {
        return Err(BooksError::unbalanced(format!(
            "{tag}:not_balanced:{total_debits}/{total_credits}"
        )));
    }
    Ok(BookPlan {
        book_id,
        book_currency: *book_currency,
        lines: plan_lines,
        total_debits,
        total_credits,
    })
}

/// Convert one source amount into the book currency at the bound rate —
/// `Money::convert` carries the locked HALF_EVEN rounding.
fn convert_amount(
    amount: Decimal,
    source: &CurrencyCode,
    bound: &crate::finance::fx::types::BoundRate,
) -> Result<Decimal, BooksError> {
    let money = Money::new(amount, *source)
        .map_err(|e| BooksError::unbalanced(format!("convert:{:?}", e)))?;
    money
        .convert(&bound.rate)
        .map(|c| c.functional_amount)
        .map_err(|e| BooksError::unbalanced(format!("convert:{:?}", e)))
}

/// Distribute the conversion residual deterministically: the side's total
/// converts once (`Σ source × rate`), each line converts independently, and
/// the difference lands on the line with the largest converted amount
/// (ties break to the lowest ordinal). Both sides then sum to the same
/// exact total — the book stays balanced by construction.
fn allocate_residual(
    amounts: &mut [Decimal],
    target: Decimal,
    tag: &str,
) -> Result<(), BooksError> {
    let sum: Decimal = amounts.iter().copied().sum();
    let residual = target - sum;
    if residual.is_zero() {
        return Ok(());
    }
    let (idx, _) = amounts
        .iter()
        .enumerate()
        .max_by_key(|(_, a)| *a)
        .ok_or_else(|| BooksError::unbalanced(format!("{tag}:residual_no_lines")))?;
    let adjusted = amounts[idx] + residual;
    if adjusted.is_sign_negative() {
        return Err(BooksError::unbalanced(format!("{tag}:residual_negative")));
    }
    amounts[idx] = adjusted;
    Ok(())
}

/// Project the shared source lines into one book under its treatment rule.
///
/// - `MIRROR`/`REMAP`: the source lines (account numbers remapped for
///   `REMAP`) convert into the book's currency at `bound` — required when
///   the currencies differ.
/// - `ADJUST`: the request's `adjustment_lines` for this book build the
///   journal directly (already in the book's currency — no conversion).
///
/// The result always balances in the book's own currency.
pub fn build_leg_plan(
    rule: &TreatmentRule,
    book_id: Uuid,
    book_currency: &CurrencyCode,
    source_currency: &CurrencyCode,
    source_lines: &[SourceLine],
    adjustment_lines: Option<&[SourceLine]>,
    bound: Option<&crate::finance::fx::types::BoundRate>,
) -> Result<BookPlan, BooksError> {
    if rule.treatment == Treatment::Adjust {
        let lines = adjustment_lines
            .filter(|l| !l.is_empty())
            .ok_or_else(|| BooksError::unbalanced(format!("adjust_lines_missing:{book_id}")))?;
        return build_direct_plan(book_id, book_currency, lines, "adjust");
    }

    if source_lines.is_empty() {
        return Err(BooksError::unbalanced("source_lines_empty"));
    }
    if source_lines.len() > 500 {
        return Err(BooksError::unbalanced("source_lines_bound"));
    }

    let identity = source_currency == book_currency;
    if !identity && bound.is_none() {
        return Err(BooksError::rate_required(format!(
            "{}:{}",
            source_currency.as_str(),
            book_currency.as_str()
        )));
    }

    // Apply the treatment (account remap for REMAP) then parse at the
    // source currency.
    let mut plan_lines = Vec::with_capacity(source_lines.len());
    let mut debits = Vec::with_capacity(source_lines.len());
    let mut credits = Vec::with_capacity(source_lines.len());
    for (ordinal, line) in source_lines.iter().enumerate() {
        let tag = format!("line:{ordinal}");
        let (d, c) = parse_line(line, source_currency, &tag)?;
        let account = match rule.treatment {
            Treatment::Remap => rule
                .account_map
                .get(line.account_number.trim())
                .cloned()
                .unwrap_or_else(|| line.account_number.trim().to_string()),
            _ => line.account_number.trim().to_string(),
        };
        debits.push(d);
        credits.push(c);
        plan_lines.push(BookPlanLine {
            ordinal,
            account_number: account,
            tx_debit: d,
            tx_credit: c,
            tx_currency: *source_currency,
            debit: d,
            credit: c,
            dimension_set_id: line.dimension_set_id,
        });
    }
    let total_src_debits: Decimal = debits.iter().copied().sum();
    let total_src_credits: Decimal = credits.iter().copied().sum();
    if total_src_debits != total_src_credits {
        return Err(BooksError::unbalanced(format!(
            "source_not_balanced:{total_src_debits}/{total_src_credits}"
        )));
    }

    if let Some(bound) = bound {
        // Convert each line independently; each side's total converts once;
        // the residual lands on the largest converted line per side.
        let target_debits = convert_amount(total_src_debits, source_currency, bound)?;
        let target_credits = convert_amount(total_src_credits, source_currency, bound)?;
        let mut conv_debits = Vec::with_capacity(plan_lines.len());
        let mut conv_credits = Vec::with_capacity(plan_lines.len());
        for line in &plan_lines {
            conv_debits.push(convert_amount(line.tx_debit, source_currency, bound)?);
            conv_credits.push(convert_amount(line.tx_credit, source_currency, bound)?);
        }
        allocate_residual(&mut conv_debits, target_debits, "debits")?;
        allocate_residual(&mut conv_credits, target_credits, "credits")?;
        for (i, line) in plan_lines.iter_mut().enumerate() {
            line.debit = conv_debits[i];
            line.credit = conv_credits[i];
        }
        Ok(BookPlan {
            book_id,
            book_currency: *book_currency,
            total_debits: target_debits,
            total_credits: target_credits,
            lines: plan_lines,
        })
    } else {
        Ok(BookPlan {
            book_id,
            book_currency: *book_currency,
            total_debits: total_src_debits,
            total_credits: total_src_credits,
            lines: plan_lines,
        })
    }
}

// ---------------------------------------------------------------------------
// Account + dimension resolution, lock ordering (P07 contract).
// ---------------------------------------------------------------------------

/// Resolve every distinct `account_number` a set of plans touches to an
/// existing, active `chart_of_accounts` row — `number → id`.
pub async fn resolve_accounts(
    tx: &DatabaseTransaction,
    plans: &[&BookPlan],
) -> Result<BTreeMap<String, Uuid>, BooksError> {
    let mut wanted: BTreeMap<String, ()> = BTreeMap::new();
    for plan in plans {
        for line in &plan.lines {
            wanted.insert(line.account_number.clone(), ());
        }
    }
    let mut out = BTreeMap::new();
    for number in wanted.into_keys() {
        let row = tx
            .query_one(Statement::from_sql_and_values(
                sea_orm::DatabaseBackend::Postgres,
                "SELECT id::text, is_active FROM chart_of_accounts \
                 WHERE account_number = $1",
                [number.clone().into()],
            ))
            .await?;
        let row = row.ok_or_else(|| BooksError::not_found("chart_of_accounts", &number))?;
        let active: bool = row
            .try_get("", "is_active")
            .map_err(|e| BooksError::retryable(format!("account_decode:{e}")))?;
        if !active {
            return Err(BooksError::forbidden(format!("account_inactive:{number}")));
        }
        let id: String = row
            .try_get("", "id")
            .map_err(|e| BooksError::retryable(format!("account_decode:{e}")))?;
        out.insert(
            number,
            Uuid::parse_str(&id).map_err(|_| BooksError::retryable("account_id_decode"))?,
        );
    }
    Ok(out)
}

/// `FOR UPDATE` on every resolved account id — one sorted pass for the
/// whole batch, the P07 "sorted business aggregates" tier (before any leg
/// writes, so no leg ever acquires a lower-ranked row after a higher one).
pub async fn lock_accounts_sorted(
    tx: &DatabaseTransaction,
    accounts: &BTreeMap<String, Uuid>,
) -> Result<(), BooksError> {
    let mut ids: Vec<Uuid> = accounts.values().copied().collect();
    ids.sort_unstable();
    if ids.is_empty() {
        return Ok(());
    }
    tx.execute(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        "SELECT id FROM chart_of_accounts WHERE id = ANY($1::uuid[]) \
         ORDER BY id FOR UPDATE",
        [ids.iter().map(|i| i.to_string()).collect::<Vec<_>>().into()],
    ))
    .await?;
    Ok(())
}

/// Every referenced dimension set must exist inside the entity.
pub async fn verify_dimension_sets(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    plans: &[&BookPlan],
) -> Result<(), BooksError> {
    for plan in plans {
        for line in &plan.lines {
            if let Some(set_id) = line.dimension_set_id {
                let row = tx
                    .query_one(Statement::from_sql_and_values(
                        sea_orm::DatabaseBackend::Postgres,
                        "SELECT id::text FROM dimension_sets \
                         WHERE id = $1::uuid AND entity_id = $2::uuid",
                        [set_id.to_string().into(), entity_id.to_string().into()],
                    ))
                    .await?;
                if row.is_none() {
                    return Err(BooksError::not_found("dimension_sets", set_id));
                }
            }
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Leg runners.
// ---------------------------------------------------------------------------

/// The outcome of a committed leg.
#[derive(Debug, Clone)]
pub struct LegOutcome {
    /// The leg's deterministic command identity — a `command_identity`
    /// child of the parent command; the journal/event/line ids derive
    /// from it, so a replay names the same rows.
    pub leg_command_id: Uuid,
    pub journal_id: Uuid,
    pub event_id: Uuid,
    pub head_seq: i64,
    pub book_id: Uuid,
    pub fiscal_period_id: Uuid,
}

/// Run a PRIMARY leg through the P07 bridge — a synthetic `journal.post`
/// invocation, so journal + ledger event + legacy projection are
/// byte-identical to a direct posting. Deterministic identities derive
/// from the leg's own command identity (a child of the batch).
pub async fn run_primary_leg(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    leg_key: &str,
    plan: &BookPlan,
    accounting_date: &AccountingDate,
    description: &str,
) -> Result<LegOutcome, BooksError> {
    let payload = serde_json::json!({
        "book_id": plan.book_id.to_string(),
        "accounting_date": accounting_date.to_db_string(),
        "description": description,
        "lines": plan.lines.iter().map(|l| {
            let mut line = serde_json::json!({
                "account_number": l.account_number,
                "debit": format_money(&l.debit),
                "credit": format_money(&l.credit),
            });
            if let Some(d) = &l.dimension_set_id {
                line["dimension_set_id"] = serde_json::json!(d.to_string());
            }
            line
        }).collect::<Vec<_>>(),
    });
    let envelope = CommandEnvelope {
        command_type: JOURNAL_POST.to_string(),
        contract_version: super::types::CONTRACT_V1,
        idempotency_key: format!("{}#{leg_key}", inv.envelope.idempotency_key),
        entity_id: inv.envelope.entity_id,
        book_id: Some(plan.book_id),
        target: None,
        payload,
        source_refs: inv.envelope.source_refs.clone(),
        correlation_id: inv.envelope.correlation_id.clone(),
        causation_id: Some(inv.command_id.to_string()),
        approval_id: None,
        policy_revision: None,
        claim_id: None,
        posting: Some(PostingScope {
            accounting_date: *accounting_date,
            book_ids: vec![plan.book_id],
        }),
    };
    let digest = envelope.payload_digest();
    let leg_command_id = digest::command_identity(
        &inv.context.tenant_id(),
        JOURNAL_POST,
        &envelope.idempotency_key,
        &digest,
    );
    let leg_inv = Invocation {
        context: inv.context.clone(),
        envelope,
        command_id: leg_command_id,
        payload_digest: digest,
        claim: None,
    };
    let outcome = crate::finance::posting::bridge::run(tx, leg_inv)
        .await
        .map_err(|e| BooksError::new(e.code(), e.reason(), e.next_action()))?;
    let journal_id = digest::effect_identity(&leg_command_id, BOOK_JOURNAL_EFFECT_KEY);
    let event_id = rows::event_id_for_execution(
        tx,
        digest::effect_identity(&leg_command_id, LEDGER_EVENT_EFFECT_KEY),
    )
    .await?
    .ok_or_else(|| BooksError::retryable("event_missing_after_commit"))?;
    let head_seq = outcome
        .result
        .get("journal_number")
        .and_then(|v| v.as_i64())
        .ok_or_else(|| BooksError::retryable("journal_number_missing"))?;
    let fiscal_period_id = outcome
        .result
        .get("fiscal_period_id")
        .and_then(|v| v.as_str())
        .and_then(|s| Uuid::parse_str(s).ok())
        .ok_or_else(|| BooksError::retryable("fiscal_period_missing"))?;
    Ok(LegOutcome {
        leg_command_id,
        journal_id,
        event_id,
        head_seq,
        book_id: plan.book_id,
        fiscal_period_id,
    })
}

/// Inputs for [`run_secondary_leg`] — bundled so the leg runner stays
/// under the clippy argument bound.
pub struct SecondaryLeg<'a> {
    /// The deterministic leg key — `<parent-key>#<leg-tag>`.
    pub leg_key: &'a str,
    /// The balanced plan this leg posts.
    pub plan: &'a BookPlan,
    /// The journal's accounting date.
    pub accounting_date: &'a AccountingDate,
    /// The journal description.
    pub description: &'a str,
    /// The covering fiscal period (resolved + FOR SHARE-locked upstream).
    pub fiscal_period_id: Uuid,
    /// The batch-wide resolved account map (already locked).
    pub accounts: &'a BTreeMap<String, Uuid>,
}

/// Run a SECONDARY leg — the ledger event commits under
/// `SECONDARY_BOOK_JOURNAL_ENTRY` (recorded, unprojected by the legacy
/// projector), then the book rows land through the shared P07 helpers.
pub async fn run_secondary_leg(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    leg: &SecondaryLeg<'_>,
) -> Result<LegOutcome, BooksError> {
    let leg_key = leg.leg_key;
    let plan = leg.plan;
    let accounting_date = leg.accounting_date;
    let description = leg.description;
    let fiscal_period_id = leg.fiscal_period_id;
    let accounts = leg.accounts;
    // LM-PAR-03 — a SECONDARY leg can only ever target a secondary book:
    // the mirror invariant of the posting bridge's primary-only fence, so
    // neither direction can contaminate the other plan's projections.
    let book = context::get_book(tx, plan.book_id)
        .await?
        .ok_or_else(|| BooksError::not_found("books", plan.book_id))?;
    if book.kind != context::BookKind::Secondary {
        return Err(BooksError::new(
            context::error::FORBIDDEN,
            "book_kind_mismatch:primary_not_secondary",
            "secondary legs only run on secondary books",
        ));
    }
    // The versioned leg payload — the event-store truth for this book's
    // journal (transaction + functional amounts, so replay can rebuild the
    // book without re-resolving rates).
    let payload = serde_json::json!({
        "schema": "secondary-book-journal/1",
        "book_id": plan.book_id.to_string(),
        "accounting_date": accounting_date.to_db_string(),
        "description": description,
        "functional_currency": plan.book_currency.as_str(),
        "lines": plan.lines.iter().map(|l| {
            let mut line = serde_json::json!({
                "account_number": l.account_number,
                "debit": format_money(&l.tx_debit),
                "credit": format_money(&l.tx_credit),
                "currency": l.tx_currency.as_str(),
                "functional_debit": format_money(&l.debit),
                "functional_credit": format_money(&l.credit),
            });
            if let Some(d) = &l.dimension_set_id {
                line["dimension_set_id"] = serde_json::json!(d.to_string());
            }
            line
        }).collect::<Vec<_>>(),
    });
    // The leg's own command identity — child of the parent command, bound
    // to the leg payload's canonical digest.
    let leg_digest = digest::sha256_hex(&digest::canonical_json(&payload));
    let leg_command_id = digest::command_identity(
        &inv.context.tenant_id(),
        super::types::command::SECONDARY_LEG,
        &format!("{}#{leg_key}", inv.envelope.idempotency_key),
        &leg_digest,
    );
    let journal_id = digest::effect_identity(&leg_command_id, BOOK_JOURNAL_EFFECT_KEY);
    let event_effect_id = digest::effect_identity(&leg_command_id, LEDGER_EVENT_EFFECT_KEY);
    let outcome = ledger::command::commit(
        tx,
        ledger::command::CommitCommand {
            user_id: inv.context.principal().id().to_string(),
            command_type: SECONDARY_BOOK_JOURNAL_ENTRY.to_string(),
            aggregate_id: journal_id,
            expected_version: 0,
            raw_json_payload: payload.to_string(),
            execution_id: Some(event_effect_id),
            canonical_runtime: true,
        },
    )
    .await?;
    if !outcome.success {
        return Err(BooksError::new(
            context::error::VERSION_CONFLICT,
            format!("ledger_commit:{}", outcome.tracking_error),
            "re-read the resource and resubmit with a fresh expected version",
        ));
    }
    let event_id = rows::event_id_for_execution(tx, event_effect_id)
        .await?
        .ok_or_else(|| BooksError::retryable("event_missing_after_commit"))?;

    let head = rows::advance_book_head(tx, plan.book_id, journal_id).await?;
    rows::insert_journal(
        tx,
        &BookJournal {
            id: journal_id,
            book_id: plan.book_id,
            entity_id: inv.context.entity_id(),
            fiscal_period_id,
            head_seq: head,
            accounting_date: *accounting_date,
            description: description.to_string(),
            source_event_id: event_id,
            command_id: leg_command_id,
            reversal_of: None,
        },
    )
    .await?;
    for line in &plan.lines {
        let account_id = accounts
            .get(&line.account_number)
            .copied()
            .ok_or_else(|| BooksError::not_found("chart_of_accounts", &line.account_number))?;
        rows::insert_journal_line(
            tx,
            &BookJournalLine {
                id: digest::effect_identity(
                    &leg_command_id,
                    &format!("journal-line:{}", line.ordinal),
                ),
                journal_id,
                book_id: plan.book_id,
                ordinal: line.ordinal as i32,
                account_id,
                account_number: line.account_number.clone(),
                accounting_date: *accounting_date,
                debit_amount: format_money(&line.tx_debit),
                credit_amount: format_money(&line.tx_credit),
                currency: line.tx_currency.as_str().to_string(),
                functional_debit: format_money(&line.debit),
                functional_credit: format_money(&line.credit),
                functional_currency: plan.book_currency.as_str().to_string(),
                dimension_set_id: line.dimension_set_id,
                tax_snapshot: None,
                source_event_id: event_id,
            },
        )
        .await?;
    }
    Ok(LegOutcome {
        leg_command_id,
        journal_id,
        event_id,
        head_seq: head,
        book_id: plan.book_id,
        fiscal_period_id,
    })
}
