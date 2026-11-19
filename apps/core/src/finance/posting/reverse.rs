//! `journal.reverse` — the exact mirror of one posted journal (roadmap
//! phase 3c, requirement 1.4).
//!
//! The command is forward-only correction: the original journal and its lines
//! are never touched. A new journal is posted through the same bridge as
//! `journal.post` ([`super::bridge`]), in the same unit of work, whose lines
//! keep each line's account, currency and `dimension_set_id` and swap debit
//! and credit, so transaction and functional amounts swap together and are
//! exactly equal. The new header carries `reversal_of` = the original, and the
//! partial unique index `book_journals_reversal_once` makes that link
//! one-to-one in the stored rows.
//!
//! What it refuses, each with nothing written:
//!
//! - a journal that is itself a reversal (`journal_is_reversal`);
//! - a journal already reversed (`journal_already_reversed`), whether the
//!   command's own read sees the reversal or two reversals race and one loses
//!   at the index;
//! - a journal with any tax snapshot on any line (`journal_carries_tax`):
//!   reversing tax needs netting in the tax report, which this phase does not
//!   add, so the answer is "undo it with Correct";
//! - a journal posted together with journals in other books
//!   (`journal_has_secondary_legs`): the bridge writes the primary book only,
//!   so a primary-only reversal would leave the secondary books standing;
//! - a journal that no `journal.post` command posted
//!   (`journal_not_directly_posted`): documents, expenses, stock, assets,
//!   revenue, FX and books batches post their journals through the same bridge
//!   under a synthetic command, and own their void and correction paths, which
//!   write their own mirror without a `reversal_of` link. The reversal-once
//!   index cannot see such a mirror, so reversing the journal here would leave
//!   the document open and let a later void reverse it a second time;
//! - a journal whose lines are not in the functional currency with equal
//!   functional amounts (`journal_not_mirrorable`): the bridge derives
//!   functional amounts from the line, so it cannot reproduce a converted one;
//! - a target date in a period that is not open, naming the period.
//!
//! The date is the request's `accounting_date` when given, else the original's
//! accounting date when its period is open, else today (UTC). The handler
//! resolves it in the transaction and takes the covering period's `FOR SHARE`
//! guard as its first lock, ahead of every business lock, which is the order
//! the UoW itself uses for `journal.post`.
//!
//! Idempotency uses the caller's key unchanged. The payload bound to the
//! receipt is the request as sent (journal, requested date or null, requested
//! description or null), never a derived value, so replaying the same key and
//! request returns the first receipt whatever "today" has become.

use std::collections::HashMap;

use rust_decimal::Decimal;
use serde_json::Value;
use uuid::Uuid;

use crate::db::DbRegistry;
use crate::finance::authorization::{
    mint_claim, ClaimBinding, Principal, ResolvedExecutionContext,
};
use crate::finance::commands::envelope::CommandEnvelope;
use crate::finance::commands::error::CommandError;
use crate::finance::commands::uow::{self, Execution};
use crate::finance::commands::SourceRef;
use crate::finance::context::{self, AccountingDate, CurrencyCode, FiscalPeriod, Money};

use super::bridge;
use super::error::PostingError;
use super::plan::{PlanLine, PostingPlan, MAX_DESCRIPTION_LEN};
use super::rows::{self, BookJournal, BookJournalLine};
use super::service::JOURNAL_REVERSE;

/// The caller-facing input for [`reverse_journal`].
#[derive(Debug, Clone)]
pub struct ReverseJournal {
    /// The command's idempotency key, used unchanged: the same retry sends the
    /// same key, a retry after a refused date sends a new one.
    pub idempotency_key: String,
    /// The posted journal to reverse.
    pub journal_id: Uuid,
    /// A date in an open period; `None` takes the default described in the
    /// module docs.
    pub accounting_date: Option<AccountingDate>,
    /// The reversal's description; `None` names the original.
    pub description: Option<String>,
    pub correlation_id: Option<String>,
    pub causation_id: Option<String>,
}

impl ReverseJournal {
    /// The canonical payload the receipt's digest binds: always the same three
    /// keys, with `null` for what the caller left to the default.
    pub fn to_payload(&self) -> Value {
        serde_json::json!({
            "journal_id": self.journal_id.to_string(),
            "accounting_date": self.accounting_date.map(AccountingDate::to_db_string),
            "description": self.description,
        })
    }

    /// The envelope for this request. It declares no posting scope: the
    /// handler resolves the date inside the transaction and takes the period
    /// guard itself.
    fn envelope(&self, ctx: &ResolvedExecutionContext, book_id: Uuid) -> CommandEnvelope {
        CommandEnvelope {
            command_type: JOURNAL_REVERSE.into(),
            contract_version: 1,
            idempotency_key: self.idempotency_key.clone(),
            entity_id: ctx.entity_id(),
            book_id: Some(book_id),
            target: None,
            payload: self.to_payload(),
            source_refs: vec![SourceRef {
                kind: "journal".into(),
                id: self.journal_id.to_string(),
                version: None,
            }],
            correlation_id: self
                .correlation_id
                .clone()
                .or_else(|| ctx.correlation_id().map(str::to_string)),
            causation_id: self
                .causation_id
                .clone()
                .or_else(|| ctx.causation_id().map(str::to_string)),
            approval_id: None,
            policy_revision: None,
            claim_id: None,
            posting: None,
        }
    }

    /// The claim binding minted before submitting (LM-PAR-02): `journal.reverse`
    /// is claim-required, so the claim binds exactly the digest and command
    /// identity of the envelope [`reverse_journal`] builds.
    pub fn claim_binding(&self, ctx: &ResolvedExecutionContext, book_id: Uuid) -> ClaimBinding {
        let envelope = self.envelope(ctx, book_id);
        let payload_digest = envelope.payload_digest();
        let mut binding = ClaimBinding::new(JOURNAL_REVERSE, payload_digest.clone());
        binding.book_id = Some(book_id);
        binding.command_id = Some(envelope.command_id(&ctx.tenant_id(), &payload_digest));
        binding
    }
}

/// The command is a person's undo: a service principal (a worker or an
/// integration), even one whose role grants `journal:adjust`, is refused here
/// because the AI gate's exclusion only runs inside the gate, not on the route.
fn require_person(ctx: &ResolvedExecutionContext) -> Result<(), CommandError> {
    match ctx.principal() {
        Principal::User(_) => Ok(()),
        Principal::ServicePrincipal(_) => Err(CommandError::forbidden("person_required")),
    }
}

/// Reverse one posted journal in one unit of work, as the person the context
/// resolves (`journal:adjust`, a claim minted here as the `journal.post` route
/// does). Every refusal happens before any write; a retry with the same key
/// and request replays the first receipt.
pub async fn reverse_journal(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    input: ReverseJournal,
) -> Result<Execution, CommandError> {
    require_person(ctx)?;
    let book_id = ctx
        .book_id()
        .ok_or_else(|| CommandError::from(PostingError::forbidden("book_unresolved")))?;
    let binding = input.claim_binding(ctx, book_id);
    let claim = mint_claim(registry, ctx, &binding).await?;
    let mut envelope = input.envelope(ctx, book_id);
    envelope.claim_id = Some(claim.id);
    uow::execute(registry, ctx, envelope, |tx, inv| {
        Box::pin(bridge::run(tx, inv))
    })
    .await
}

/// The refusal for a second reversal of one journal.
pub fn already_reversed() -> PostingError {
    PostingError::new(
        context::error::FORBIDDEN,
        "journal_already_reversed",
        "the journal is already reversed; read its reversal instead of retrying",
    )
}

/// The decoded request the handler works from.
#[derive(Debug, Clone)]
pub(super) struct Request {
    pub journal_id: Uuid,
    pub accounting_date: Option<AccountingDate>,
    pub description: Option<String>,
}

/// Decode the envelope payload (the shape [`ReverseJournal::to_payload`] wrote).
pub(super) fn decode_request(payload: &Value) -> Result<Request, PostingError> {
    let obj = payload
        .as_object()
        .ok_or_else(|| PostingError::unbalanced("payload_not_object"))?;
    let journal_id = obj
        .get("journal_id")
        .and_then(Value::as_str)
        .and_then(|raw| Uuid::parse_str(raw).ok())
        .ok_or_else(|| PostingError::unbalanced("journal_id_malformed"))?;
    let accounting_date = match obj.get("accounting_date") {
        None | Some(Value::Null) => None,
        Some(Value::String(raw)) => Some(
            AccountingDate::parse(raw)
                .map_err(|_| PostingError::unbalanced("accounting_date_malformed"))?,
        ),
        Some(_) => return Err(PostingError::unbalanced("accounting_date_malformed")),
    };
    let description = match obj.get("description") {
        None | Some(Value::Null) => None,
        Some(Value::String(raw)) => {
            if raw.len() > MAX_DESCRIPTION_LEN {
                return Err(PostingError::unbalanced("description_bound"));
            }
            let trimmed = raw.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_string())
        }
        Some(_) => return Err(PostingError::unbalanced("description_malformed")),
    };
    Ok(Request {
        journal_id,
        accounting_date,
        description,
    })
}

/// What the handler read: the original, its lines, the resolved date and the
/// reversal's description.
#[derive(Debug, Clone)]
pub(super) struct Prepared {
    pub original: BookJournal,
    pub lines: Vec<BookJournalLine>,
    pub date: AccountingDate,
    pub description: String,
}

/// Whether any line carries a tax snapshot. Reversing tax needs tax-report
/// netting that this phase does not add, so such a journal is never reversed.
pub fn journal_has_tax(lines: &[BookJournalLine]) -> bool {
    lines
        .iter()
        .any(|l| l.tax_snapshot.as_ref().is_some_and(|t| !t.is_null()))
}

/// Read the original and apply every refusal that depends only on stored rows,
/// then resolve the target date. Plain reads: the period guard and the unique
/// index, not a row lock, make the result safe against a concurrent reversal.
pub(super) async fn load(
    tx: &sea_orm::DatabaseTransaction,
    book_id: Uuid,
    entity_id: Uuid,
    request: &Request,
) -> Result<Prepared, PostingError> {
    let original = rows::get_journal(tx, request.journal_id)
        .await?
        .filter(|j| j.book_id == book_id && j.entity_id == entity_id)
        .ok_or_else(|| PostingError::not_found("journal", request.journal_id))?;
    if original.reversal_of.is_some() {
        return Err(PostingError::new(
            context::error::FORBIDDEN,
            "journal_is_reversal",
            "a reversal is not itself reversed; post a new journal instead",
        ));
    }
    if rows::reversal_for(tx, book_id, original.id)
        .await?
        .is_some()
    {
        return Err(already_reversed());
    }
    let lines = rows::journal_lines(tx, original.id).await?;
    if lines.is_empty() {
        return Err(PostingError::forbidden("journal_has_no_lines"));
    }
    if journal_has_tax(&lines) {
        return Err(PostingError::new(
            context::error::FORBIDDEN,
            "journal_carries_tax",
            "undo it with Correct; reversing a journal that carries tax is not supported yet",
        ));
    }
    if rows::has_secondary_legs(tx, original.id).await? {
        return Err(PostingError::new(
            context::error::FORBIDDEN,
            "journal_has_secondary_legs",
            "this journal was posted to more than one book; correct each book's journal separately",
        ));
    }
    if !rows::command_receipt_exists(tx, original.command_id, super::service::JOURNAL_POST).await? {
        return Err(PostingError::new(
            context::error::FORBIDDEN,
            "journal_not_directly_posted",
            "this journal belongs to a document or another module; undo it there, not as a plain journal",
        ));
    }
    let date = match request.accounting_date {
        Some(date) => date,
        None => default_date(tx, &original).await?,
    };
    let description = request
        .description
        .clone()
        .unwrap_or_else(|| default_description(&original));
    Ok(Prepared {
        original,
        lines,
        date,
        description,
    })
}

/// The original's accounting date when its period is open, else today (UTC).
async fn default_date(
    tx: &sea_orm::DatabaseTransaction,
    original: &BookJournal,
) -> Result<AccountingDate, PostingError> {
    let state = rows::period_state_on(tx, original.book_id, original.accounting_date).await?;
    Ok(if state.as_deref() == Some("OPEN") {
        original.accounting_date
    } else {
        AccountingDate::from_naive(chrono::Utc::now().date_naive())
    })
}

/// "Reversal of journal N" followed by the original's description, cut at a
/// character boundary to stay inside the header's bound.
fn default_description(original: &BookJournal) -> String {
    let mut out = format!("Reversal of journal {}", original.head_seq);
    let detail = original.description.trim();
    if detail.is_empty() {
        return out;
    }
    out.push_str(": ");
    for ch in detail.chars() {
        if out.len() + ch.len_utf8() > MAX_DESCRIPTION_LEN {
            break;
        }
        out.push(ch);
    }
    out
}

/// The covering period must exist and be `OPEN`; otherwise the refusal names
/// the period (its stored name and state) so the person can pick another date.
pub(super) fn ensure_open(
    periods: &[FiscalPeriod],
    book_id: Uuid,
    date: &AccountingDate,
) -> Result<(), PostingError> {
    let period = periods
        .iter()
        .find(|p| p.book_id == book_id)
        .ok_or_else(|| {
            PostingError::new(
                context::error::PERIOD_CLOSED,
                format!("no_covering_period:{book_id}:{}", date.to_db_string()),
                "retry with another date in an open period",
            )
        })?;
    if period.state != context::PeriodState::Open {
        return Err(PostingError::new(
            context::error::PERIOD_CLOSED,
            format!(
                "period:{}:state={}:name={}",
                period.id,
                period.state.as_str(),
                period.name
            ),
            "retry with another date in an open period",
        ));
    }
    Ok(())
}

/// The mirror plan: every line's account, currency and dimension set kept,
/// debit and credit swapped. The plan carries no tax (a taxed journal never
/// reaches here), and the bridge derives the functional amounts from the line,
/// so they are the swapped functional amounts exactly when the original's
/// functional amounts equal its transaction amounts, which is checked here.
pub(super) fn mirror(
    prepared: &Prepared,
    book_id: Uuid,
    functional: &CurrencyCode,
) -> Result<PostingPlan, PostingError> {
    let mut lines = Vec::with_capacity(prepared.lines.len());
    let mut total_debits = Decimal::ZERO;
    let mut total_credits = Decimal::ZERO;
    for (ordinal, line) in prepared.lines.iter().enumerate() {
        let not_mirrorable = || PostingError::feature_unavailable("journal_not_mirrorable");
        let currency = CurrencyCode::parse(&line.currency).map_err(|_| not_mirrorable())?;
        if currency != *functional || line.functional_currency != functional.as_str() {
            return Err(not_mirrorable());
        }
        let money = |raw: &str| Money::parse(raw, currency).map_err(PostingError::from);
        let (debit, credit) = (money(&line.debit_amount)?, money(&line.credit_amount)?);
        if money(&line.functional_debit)?.amount() != debit.amount()
            || money(&line.functional_credit)?.amount() != credit.amount()
        {
            return Err(not_mirrorable());
        }
        total_debits = total_debits
            .checked_add(credit.amount())
            .ok_or_else(|| PostingError::unbalanced("totals_overflow"))?;
        total_credits = total_credits
            .checked_add(debit.amount())
            .ok_or_else(|| PostingError::unbalanced("totals_overflow"))?;
        lines.push(PlanLine {
            ordinal,
            account_number: line.account_number.clone(),
            debit: credit,
            credit: debit,
            currency,
            dimension_set_id: line.dimension_set_id,
            tax: None,
        });
    }
    if total_debits != total_credits {
        return Err(PostingError::unbalanced(format!(
            "posting_unbalanced:{total_debits}:{total_credits}"
        )));
    }
    Ok(PostingPlan {
        book_id,
        accounting_date: prepared.date,
        description: prepared.description.clone(),
        lines,
        total_debits,
        total_credits,
    })
}

/// Each original line's account number must still name the same account: the
/// bridge resolves accounts by number, and a reversal must hit the accounts the
/// original did.
pub(super) fn verify_accounts(
    prepared: &Prepared,
    accounts: &HashMap<String, (Uuid, String, String)>,
) -> Result<(), PostingError> {
    for line in &prepared.lines {
        match accounts.get(&line.account_number) {
            Some((id, _, _)) if *id == line.account_id => {}
            _ => {
                return Err(PostingError::forbidden(format!(
                    "account_changed:{}",
                    line.account_number
                )))
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::finance::context::PeriodState;

    fn line(account: &str, debit: &str, credit: &str) -> BookJournalLine {
        BookJournalLine {
            id: Uuid::new_v4(),
            journal_id: Uuid::new_v4(),
            book_id: Uuid::new_v4(),
            ordinal: 0,
            account_id: Uuid::new_v4(),
            account_number: account.into(),
            accounting_date: AccountingDate::parse("2026-06-15").unwrap(),
            debit_amount: debit.into(),
            credit_amount: credit.into(),
            currency: "USD".into(),
            functional_debit: debit.into(),
            functional_credit: credit.into(),
            functional_currency: "USD".into(),
            dimension_set_id: None,
            tax_snapshot: None,
            source_event_id: Uuid::new_v4(),
        }
    }

    fn journal(description: &str) -> BookJournal {
        BookJournal {
            id: Uuid::new_v4(),
            book_id: Uuid::new_v4(),
            entity_id: Uuid::new_v4(),
            fiscal_period_id: Uuid::new_v4(),
            head_seq: 7,
            accounting_date: AccountingDate::parse("2026-06-15").unwrap(),
            description: description.into(),
            source_event_id: Uuid::new_v4(),
            command_id: Uuid::new_v4(),
            reversal_of: None,
        }
    }

    fn prepared(lines: Vec<BookJournalLine>) -> Prepared {
        Prepared {
            original: journal("original"),
            lines,
            date: AccountingDate::parse("2026-07-01").unwrap(),
            description: "Reversal of journal 7: original".into(),
        }
    }

    fn usd() -> CurrencyCode {
        CurrencyCode::parse("USD").unwrap()
    }

    #[test]
    fn the_payload_always_carries_all_three_keys() {
        let input = ReverseJournal {
            idempotency_key: "k".into(),
            journal_id: Uuid::nil(),
            accounting_date: None,
            description: None,
            correlation_id: None,
            causation_id: None,
        };
        let payload = input.to_payload();
        assert_eq!(payload["accounting_date"], Value::Null);
        assert_eq!(payload["description"], Value::Null);
        assert_eq!(payload["journal_id"], Uuid::nil().to_string());
        let decoded = decode_request(&payload).unwrap();
        assert_eq!(decoded.journal_id, Uuid::nil());
        assert!(decoded.accounting_date.is_none() && decoded.description.is_none());
    }

    #[test]
    fn decode_trims_the_description_and_rejects_malformed_fields() {
        let id = Uuid::new_v4().to_string();
        let ok = decode_request(&serde_json::json!({
            "journal_id": id, "accounting_date": "2026-07-01", "description": "  undone  "
        }))
        .unwrap();
        assert_eq!(ok.description.as_deref(), Some("undone"));
        assert_eq!(ok.accounting_date.unwrap().to_db_string(), "2026-07-01");
        let blank =
            decode_request(&serde_json::json!({"journal_id": id, "description": "   "})).unwrap();
        assert!(blank.description.is_none());
        for bad in [
            serde_json::json!({"journal_id": "not-a-uuid"}),
            serde_json::json!({"journal_id": id, "accounting_date": "2026-13-45"}),
            serde_json::json!({"journal_id": id, "accounting_date": 20260701}),
            serde_json::json!({"journal_id": id, "description": 5}),
            serde_json::json!({"journal_id": id, "description": "x".repeat(MAX_DESCRIPTION_LEN + 1)}),
            serde_json::json!("journal"),
        ] {
            assert!(decode_request(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn tax_is_any_non_null_snapshot_on_any_line() {
        let mut lines = vec![
            line("1000", "5.0000", "0.0000"),
            line("4000", "0.0000", "5.0000"),
        ];
        assert!(!journal_has_tax(&lines));
        lines[1].tax_snapshot = Some(Value::Null);
        assert!(!journal_has_tax(&lines));
        lines[1].tax_snapshot = Some(serde_json::json!({"code": "GST18"}));
        assert!(journal_has_tax(&lines));
    }

    #[test]
    fn the_mirror_swaps_sides_and_keeps_account_currency_and_dimension() {
        let set = Uuid::new_v4();
        let mut debit = line("1000", "123456789012.3456", "0.0000");
        debit.dimension_set_id = Some(set);
        let credit = line("4000", "0.0000", "123456789012.3456");
        let p = prepared(vec![debit, credit]);
        let plan = mirror(&p, p.original.book_id, &usd()).unwrap();
        assert_eq!(plan.lines.len(), 2);
        assert_eq!(plan.lines[0].account_number, "1000");
        assert!(plan.lines[0].debit.is_zero());
        assert_eq!(
            plan.lines[0].credit.amount().to_string(),
            "123456789012.3456"
        );
        assert_eq!(plan.lines[0].dimension_set_id, Some(set));
        assert_eq!(plan.lines[1].account_number, "4000");
        assert_eq!(
            plan.lines[1].debit.amount().to_string(),
            "123456789012.3456"
        );
        assert!(plan.lines[1].credit.is_zero() && plan.lines[1].tax.is_none());
        assert_eq!(plan.total_debits, plan.total_credits);
        assert_eq!(plan.accounting_date, p.date);
        assert_eq!(plan.description, p.description);
    }

    #[test]
    fn the_mirror_refuses_what_the_bridge_cannot_reproduce() {
        let mut converted = line("1000", "10.0000", "0.0000");
        converted.functional_debit = "12.0000".into();
        let p = prepared(vec![converted, line("4000", "0.0000", "10.0000")]);
        let err = mirror(&p, p.original.book_id, &usd()).unwrap_err();
        assert_eq!(err.reason(), "journal_not_mirrorable");

        let mut foreign = line("1000", "10.0000", "0.0000");
        foreign.currency = "EUR".into();
        let p = prepared(vec![foreign, line("4000", "0.0000", "10.0000")]);
        assert_eq!(
            mirror(&p, p.original.book_id, &usd()).unwrap_err().reason(),
            "journal_not_mirrorable"
        );

        let p = prepared(vec![
            line("1000", "10.0000", "0.0000"),
            line("4000", "0.0000", "9.0000"),
        ]);
        assert_eq!(
            mirror(&p, p.original.book_id, &usd()).unwrap_err().code(),
            context::error::UNBALANCED_POSTING
        );
    }

    #[test]
    fn the_default_description_names_the_original_and_stays_bounded() {
        assert_eq!(
            default_description(&journal("March rent")),
            "Reversal of journal 7: March rent"
        );
        assert_eq!(default_description(&journal("  ")), "Reversal of journal 7");
        let long = default_description(&journal(&"é".repeat(MAX_DESCRIPTION_LEN)));
        assert!(long.len() <= MAX_DESCRIPTION_LEN);
        assert!(long.starts_with("Reversal of journal 7: é"));
    }

    #[test]
    fn a_closed_period_is_named_in_the_refusal() {
        let book = Uuid::new_v4();
        let day = AccountingDate::parse("2026-03-15").unwrap();
        let period = FiscalPeriod {
            id: Uuid::new_v4(),
            fiscal_year_id: Uuid::new_v4(),
            book_id: book,
            seq: 3,
            name: "2026-03".into(),
            start_date: AccountingDate::parse("2026-03-01").unwrap(),
            end_date: AccountingDate::parse("2026-04-01").unwrap(),
            state: PeriodState::Closed,
            closed_by_operation: None,
            open_operation_id: None,
            reopen_reason: None,
            version: 3,
        };
        let err = ensure_open(std::slice::from_ref(&period), book, &day).unwrap_err();
        assert_eq!(err.code(), context::error::PERIOD_CLOSED);
        assert!(err.reason().contains("state=CLOSED"));
        assert!(err.reason().contains("name=2026-03"));
        let none = ensure_open(&[], book, &day).unwrap_err();
        assert!(none.reason().starts_with("no_covering_period:"));
        let mut open = period;
        open.state = PeriodState::Open;
        assert!(ensure_open(&[open], book, &day).is_ok());
    }

    #[test]
    fn accounts_must_still_be_the_ones_the_original_used() {
        let original = line("1000", "5.0000", "0.0000");
        let p = prepared(vec![original.clone()]);
        let mut accounts = HashMap::new();
        accounts.insert(
            "1000".to_string(),
            (original.account_id, "Cash".to_string(), "ASSET".to_string()),
        );
        assert!(verify_accounts(&p, &accounts).is_ok());
        accounts.insert(
            "1000".to_string(),
            (Uuid::new_v4(), "Other".to_string(), "ASSET".to_string()),
        );
        assert_eq!(
            verify_accounts(&p, &accounts).unwrap_err().reason(),
            "account_changed:1000"
        );
    }
}
