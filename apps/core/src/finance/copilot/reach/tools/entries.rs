//! `purchases.record_expense` and `bank.categorize_line`: money that has already
//! moved through a bank account, written into the books through
//! `purchases.expense.record` and `banking.line.categorize`. No money is sent.
//! Both are `Review::Always`, and neither can be undone.
//!
//! Only the plain two-line journal is offered. The model cannot name a vendor or
//! customer or a tax code (with either, the domain drafts, issues and pays a
//! document, which is the bill approval's separation of duties and a tax claim),
//! attach evidence, match an existing entry, or confirm a second payment of the
//! same money. The other side of the entry must be an expense account for money
//! out and an income account for money in: loans, owner's money, transfers and
//! tax payments stay with a person.

use rust_decimal::Decimal;
use serde_json::{json, Map, Value};
use uuid::Uuid;

use super::super::tool::{BoxFut, ReachError, ReachTool, Review, Source, ToolFacts, Undo};
use super::common;
use super::everyday::{
    base_currency, broken, chart_account, closed_period, look, main_book, observe_version,
    period_open, short, statement, unread, ChartAccount,
};
use super::submissions::{date, display_str, payload_id};
use crate::db::DbRegistry;
use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::error::CommandError;
use crate::finance::commands::uow::Execution;
use crate::finance::context::values::CurrencyCode;
use crate::finance::context::AccountingDate;
use crate::finance::copilot::act_gate::ObserveFn;
use crate::finance::copilot::grounding::GroundingError;
use crate::finance::copilot::readable::{
    undo_sentence, AccountLine, Accounts, Change, ReadableChange, Tax,
};
use crate::finance::quick_entry::{
    self, CategorizeSpec, ExpenseSpec, PurchaseFacts, OP_CATEGORIZE, OP_EXPENSE,
};
use crate::finance::reconciliation::service::{categorized, rows as recon_rows};
use crate::render::format_money;

const EXPENSE_KEYS: &[&str] = &[
    "bank_account_id",
    "account_id",
    "expense_date",
    "amount",
    "memo",
    "reference",
];
const CATEGORIZE_KEYS: &[&str] = &["bank_line_id", "account_id", "memo"];
/// The domain's own bounds (`quick_entry`).
const MAX_MEMO: usize = 255;
const MAX_REFERENCE: usize = 80;
const BANK_VERSION_SQL: &str = "SELECT row_version::bigint AS v FROM bank_accounts \
     WHERE bank_account_id = $1::uuid FOR UPDATE";
/// Not locked here: the domain locks session, then line, then account.
const LINE_VERSION_SQL: &str =
    "SELECT row_version::bigint AS v FROM bank_statement_lines WHERE bank_line_id = $1::uuid";

const EXPENSE_UNDO: Undo = Undo::Manual(
    "This cannot be undone: it records that the money left the bank and posts it to the books. A mistake is corrected with a new entry.",
);
const CATEGORIZE_UNDO: Undo = Undo::Manual(
    "This cannot be undone: it posts a journal for the bank line and marks the line matched. A mistake is corrected with a new entry.",
);

struct BankAccount {
    name: String,
    currency: String,
    status: String,
    row_version: i64,
    funding: Uuid,
}

/// The bank account and the ledger account its money sits on.
async fn bank_account(
    tx: &sea_orm::DatabaseTransaction,
    entity_id: Uuid,
    bank_account_id: Uuid,
) -> Result<Option<BankAccount>, GroundingError> {
    use sea_orm::ConnectionTrait;
    let row = tx
        .query_one(statement(
            "SELECT display_name, currency::text AS currency, status::text AS status, \
                    posting_role::text AS posting_role, ledger_account_id::text AS ledger, \
                    clearing_account_id::text AS clearing, row_version::bigint AS row_version \
             FROM bank_accounts WHERE bank_account_id = $1::uuid AND entity_id = $2::uuid",
            vec![
                bank_account_id.to_string().into(),
                entity_id.to_string().into(),
            ],
        ))
        .await?;
    let Some(row) = row else { return Ok(None) };
    let id = |column: &str| {
        row.try_get::<Option<String>>("", column)
            .ok()
            .flatten()
            .and_then(|s| Uuid::parse_str(&s).ok())
    };
    // The domain's own rule for which account the money sits on.
    let funding = recon_rows::AccountRow {
        bank_account_id,
        entity_id,
        currency: row.try_get("", "currency")?,
        status: row.try_get("", "status")?,
        posting_role: row.try_get("", "posting_role")?,
        ledger_account_id: id("ledger"),
        clearing_account_id: id("clearing"),
        row_version: row.try_get("", "row_version")?,
    };
    Ok(Some(BankAccount {
        name: row.try_get("", "display_name")?,
        funding: funding.funding_account_id().map_err(broken)?,
        currency: funding.currency,
        status: funding.status,
        row_version: funding.row_version,
    }))
}

/// The other side of the entry: an active account of `kind`, not the bank's own.
fn usable_account(
    account: Option<ChartAccount>,
    account_id: Uuid,
    funding: Uuid,
    kind: &str,
) -> Result<ChartAccount, String> {
    let words = if kind == "EXPENSE" {
        "an expense account"
    } else {
        "an income account"
    };
    let Some(account) = account else {
        return Err("that ledger account does not exist".into());
    };
    if account_id == funding {
        return Err("that is the bank account itself".into());
    }
    if !account.active || !account.kind.eq_ignore_ascii_case(kind) {
        return Err(format!(
            "choose {words} that is active; anything else is a person's entry"
        ));
    }
    Ok(account)
}

fn insert_account(display: &mut Map<String, Value>, prefix: &str, account: &ChartAccount) {
    display.insert(format!("{prefix}_number"), json!(account.number));
    display.insert(format!("{prefix}_name"), json!(account.name));
}

/// The two-line journal as a person reads it: `debit` then `credit`.
fn journal(facts: &ToolFacts, debit: &str, credit: &str) -> Accounts {
    let amount = facts.amount.clone().unwrap_or_default();
    let zero = format_money(&Decimal::ZERO);
    let line = |prefix: &str, debit: &str, credit: &str| AccountLine {
        number: display_str(facts, &format!("{prefix}_number"))
            .unwrap_or_default()
            .to_string(),
        name: display_str(facts, &format!("{prefix}_name"))
            .unwrap_or("Account")
            .to_string(),
        debit: debit.to_string(),
        credit: credit.to_string(),
        tax_role: None,
    };
    Accounts::Touched {
        lines: vec![line(debit, &amount, &zero), line(credit, &zero, &amount)],
        total_debit: amount.clone(),
        total_credit: amount,
        more: None,
    }
}

fn row(subject: &str, field: &str, before: Option<&str>, after: &str) -> Change {
    Change {
        subject: subject.to_string(),
        field: field.to_string(),
        before: before.map(str::to_string),
        after: Some(after.to_string()),
    }
}

// ---------------------------------------------------------------------------
// purchases.record_expense
// ---------------------------------------------------------------------------

pub struct RecordExpenseTool;

pub static PURCHASES_RECORD_EXPENSE: RecordExpenseTool = RecordExpenseTool;

impl ReachTool for RecordExpenseTool {
    fn name(&self) -> &'static str {
        "purchases.record_expense"
    }
    fn op(&self) -> &'static str {
        OP_EXPENSE
    }
    fn caps_all(&self) -> &'static [&'static str] {
        &["payment:record", "journal:post"]
    }
    fn review(&self) -> Review {
        Review::Always
    }
    fn fact_keys(&self) -> &'static [&'static str] {
        &["period_open"]
    }
    fn undo(&self) -> Undo {
        EXPENSE_UNDO
    }
    fn compensator(&self) -> Option<&'static str> {
        None
    }
    fn groups(&self) -> &'static [&'static str] {
        &["everyday"]
    }
    fn description(&self) -> &'static str {
        "Record money already paid from a bank or cash account against an expense account. No vendor or tax; use a bill for those. Cannot be undone. Look up both account ids first."
    }
    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "bank_account_id": {"type": "string", "description": "The bank or cash account the money left."},
                "account_id": {"type": "string", "description": "The expense account's id in the chart."},
                "expense_date": {"type": "string", "description": "When it was paid, YYYY-MM-DD."},
                "amount": {"type": "string", "description": "What left the bank, as a decimal string, in that account's currency."},
                "memo": {"type": "string", "maxLength": MAX_MEMO, "description": "What it was for."},
                "reference": {"type": "string", "maxLength": MAX_REFERENCE}
            },
            "required": ["bank_account_id", "account_id", "expense_date", "amount", "memo"],
            "additionalProperties": false
        })
    }

    fn normalise(&self, raw: &Value) -> Result<Value, ReachError> {
        let o = common::object(raw, "the arguments")?;
        common::only_keys(o, EXPENSE_KEYS, "the arguments")?;
        let amount = common::decimal(
            o,
            "amount",
            4,
            Decimal::ZERO,
            true,
            Some(Decimal::from(1_000_000_000_000u64)),
        )?
        .ok_or_else(|| ReachError::Invalid("amount is required".into()))?;
        let mut out = Map::new();
        out.insert(
            "bank_account_id".into(),
            json!(common::uuid(o, "bank_account_id")?.to_string()),
        );
        out.insert(
            "account_id".into(),
            json!(common::uuid(o, "account_id")?.to_string()),
        );
        out.insert("expense_date".into(), json!(date(o, "expense_date")?));
        out.insert("amount".into(), json!(amount.to_string()));
        out.insert(
            "memo".into(),
            json!(common::text(o, "memo", MAX_MEMO, true)?.unwrap_or_default()),
        );
        if let Some(reference) = common::text(o, "reference", MAX_REFERENCE, false)? {
            if !reference.is_empty() {
                out.insert("reference".into(), json!(reference));
            }
        }
        Ok(Value::Object(out))
    }

    fn facts<'a>(
        &'a self,
        registry: &'a DbRegistry,
        ctx: &'a ResolvedExecutionContext,
        payload: &'a Value,
    ) -> BoxFut<'a, Result<ToolFacts, ReachError>> {
        Box::pin(async move {
            let entity = ctx.entity_id();
            let book = main_book(ctx)?;
            let bank_id = payload_id(payload, "bank_account_id")?;
            let account_id = payload_id(payload, "account_id")?;
            let on = payload["expense_date"]
                .as_str()
                .unwrap_or_default()
                .to_string();
            let amount = Decimal::from_str_exact(payload["amount"].as_str().unwrap_or_default())
                .map_err(|_| ReachError::Invalid("amount is not a decimal".into()))?;
            let (bank, bank_ledger, expense) = look(registry, ctx, move |tx| {
                Box::pin(async move {
                    let Some(bank) = bank_account(tx, entity, bank_id).await? else {
                        return Ok(Err("that bank account does not exist".into()));
                    };
                    if bank.status != "ACTIVE" {
                        return Ok(Err("that bank account is not active".into()));
                    }
                    if bank.currency != base_currency(tx, entity).await? {
                        return Ok(Err(
                            "that account is in another currency; a person records it as a document"
                                .into(),
                        ));
                    }
                    let places = CurrencyCode::parse(&bank.currency)
                        .and_then(|c| c.minor_units())
                        .map_err(broken)?;
                    if amount.scale() > places {
                        return Ok(Err(format!(
                            "{} amounts have at most {places} decimal places",
                            bank.currency
                        )));
                    }
                    let account = chart_account(tx, account_id).await?;
                    let account = match usable_account(account, account_id, bank.funding, "EXPENSE")
                    {
                        Ok(account) => account,
                        Err(why) => return Ok(Err(why)),
                    };
                    let Some(bank_ledger) = chart_account(tx, bank.funding).await? else {
                        return Ok(Err("that bank account has no ledger account".into()));
                    };
                    if !period_open(tx, book, &on).await? {
                        return Ok(Err(closed_period(&on)));
                    }
                    Ok(Ok((bank, bank_ledger, account)))
                })
            })
            .await?;
            let mut display = Map::new();
            display.insert("bank".into(), json!(bank.name));
            insert_account(&mut display, "bank_ledger", &bank_ledger);
            insert_account(&mut display, "expense", &expense);
            let mut extra = Map::new();
            extra.insert("period_open".into(), json!(true));
            Ok(ToolFacts {
                amount: Some(format_money(&amount)),
                currency: Some(bank.currency),
                extra,
                source: Some(Source {
                    kind: "BANK_ACCOUNT".to_string(),
                    id: bank_id.to_string(),
                    version: Some(bank.row_version),
                }),
                display,
            })
        })
    }

    fn observe(&self, payload: &Value) -> Option<ObserveFn> {
        let id = payload.get("bank_account_id")?.as_str()?.to_string();
        Some(observe_version(BANK_VERSION_SQL, id))
    }

    fn exec<'a>(
        &'a self,
        registry: &'a DbRegistry,
        ctx: &'a ResolvedExecutionContext,
        idempotency_key: &'a str,
        payload: &'a Value,
    ) -> BoxFut<'a, Result<Execution, CommandError>> {
        Box::pin(async move {
            let entity = ctx.entity_id();
            let bank_id = payload_id(payload, "bank_account_id")
                .map_err(|_| CommandError::forbidden("expense_payload_invalid"))?;
            let currency: String = look(registry, ctx, move |tx| {
                Box::pin(async move {
                    Ok(bank_account(tx, entity, bank_id)
                        .await?
                        .map(|b| b.currency)
                        .ok_or_else(|| "that bank account does not exist".to_string()))
                })
            })
            .await
            .map_err(unread)?;
            let spec = main_book(ctx)
                .ok()
                .and_then(|book| expense_spec(payload, book, currency))
                .ok_or_else(|| CommandError::forbidden("expense_payload_invalid"))?;
            quick_entry::record_expense(registry, ctx, idempotency_key, spec).await
        })
    }

    fn readable(&self, payload: &Value, facts: &ToolFacts) -> ReadableChange {
        let bank = display_str(facts, "bank").unwrap_or("a bank account");
        let amount = facts.amount.clone().unwrap_or_default();
        let currency = facts.currency.clone().unwrap_or_default();
        let mut change = ReadableChange::new(
            format!("Record an expense of {amount} {currency} paid from {bank}"),
            journal(facts, "expense", "bank_ledger"),
            Tax::None {
                reason: "No tax is recorded. To claim tax on it, a person enters it as a bill."
                    .to_string(),
            },
            undo_sentence(self.undo()),
        )
        .with_amount(facts.amount.clone(), facts.currency.clone());
        if let Some(date) = payload.get("expense_date").and_then(Value::as_str) {
            change = change.with_change(row("Expense", "Date", None, date));
        }
        if let Some(reference) = payload.get("reference").and_then(Value::as_str) {
            change = change.with_change(row("Expense", "Reference", None, reference));
        }
        change.with_model_text("Description", payload["memo"].as_str().unwrap_or_default())
    }
}

/// The domain spec. Everything a model may not choose is fixed here.
fn expense_spec(payload: &Value, book_id: Uuid, currency: String) -> Option<ExpenseSpec> {
    let id = |key: &str| Uuid::parse_str(payload.get(key)?.as_str()?).ok();
    Some(ExpenseSpec {
        book_id,
        bank_account_id: id("bank_account_id")?,
        expense_date: AccountingDate::parse(payload.get("expense_date")?.as_str()?).ok()?,
        currency,
        amount: Decimal::from_str_exact(payload.get("amount")?.as_str()?).ok()?,
        account_id: id("account_id")?,
        vendor_party_id: None,
        tax_code: None,
        purchase: PurchaseFacts::default(),
        reference: payload
            .get("reference")
            .and_then(Value::as_str)
            .map(str::to_string),
        memo: payload.get("memo")?.as_str()?.to_string(),
        evidence_id: None,
    })
}

// ---------------------------------------------------------------------------
// bank.categorize_line
// ---------------------------------------------------------------------------

pub struct CategorizeLineTool;

pub static BANK_CATEGORIZE_LINE: CategorizeLineTool = CategorizeLineTool;

struct LineRead {
    bank: String,
    money_in: bool,
    amount: Decimal,
    currency: String,
    date: String,
    description: String,
    row_version: i64,
    bank_ledger: ChartAccount,
    account: ChartAccount,
}

impl ReachTool for CategorizeLineTool {
    fn name(&self) -> &'static str {
        "bank.categorize_line"
    }
    fn op(&self) -> &'static str {
        OP_CATEGORIZE
    }
    fn caps_all(&self) -> &'static [&'static str] {
        &["bank:match", "journal:post", "journal:adjust"]
    }
    fn review(&self) -> Review {
        Review::Always
    }
    fn fact_keys(&self) -> &'static [&'static str] {
        &["period_open"]
    }
    fn undo(&self) -> Undo {
        CATEGORIZE_UNDO
    }
    fn compensator(&self) -> Option<&'static str> {
        None
    }
    fn groups(&self) -> &'static [&'static str] {
        &["everyday"]
    }
    fn description(&self) -> &'static str {
        "Categorise a waiting bank line: money out to an expense account, money in to an income account. Posts a journal and cannot be undone. Look up the line and account ids first."
    }
    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "bank_line_id": {"type": "string", "description": "The statement line's id from the review queue."},
                "account_id": {"type": "string", "description": "An expense account for money out, an income account for money in."},
                "memo": {"type": "string", "maxLength": MAX_MEMO, "description": "What the money was for."}
            },
            "required": ["bank_line_id", "account_id", "memo"],
            "additionalProperties": false
        })
    }

    fn normalise(&self, raw: &Value) -> Result<Value, ReachError> {
        let o = common::object(raw, "the arguments")?;
        common::only_keys(o, CATEGORIZE_KEYS, "the arguments")?;
        Ok(json!({
            "bank_line_id": common::uuid(o, "bank_line_id")?.to_string(),
            "account_id": common::uuid(o, "account_id")?.to_string(),
            "memo": common::text(o, "memo", MAX_MEMO, true)?.unwrap_or_default(),
        }))
    }

    fn facts<'a>(
        &'a self,
        registry: &'a DbRegistry,
        ctx: &'a ResolvedExecutionContext,
        payload: &'a Value,
    ) -> BoxFut<'a, Result<ToolFacts, ReachError>> {
        Box::pin(async move {
            let book = main_book(ctx)?;
            let line_id = payload_id(payload, "bank_line_id")?;
            let account_id = payload_id(payload, "account_id")?;
            let read = read_line(registry, ctx, book, line_id, account_id).await?;
            let mut display = Map::new();
            display.insert("bank".into(), json!(read.bank));
            display.insert("money_in".into(), json!(read.money_in));
            display.insert("date".into(), json!(read.date));
            display.insert("description".into(), json!(read.description));
            insert_account(&mut display, "bank_ledger", &read.bank_ledger);
            insert_account(&mut display, "category", &read.account);
            let mut extra = Map::new();
            extra.insert("period_open".into(), json!(true));
            Ok(ToolFacts {
                amount: Some(format_money(&read.amount)),
                currency: Some(read.currency),
                extra,
                source: Some(Source {
                    kind: "BANK_STATEMENT_LINE".to_string(),
                    id: line_id.to_string(),
                    version: Some(read.row_version),
                }),
                display,
            })
        })
    }

    fn observe(&self, payload: &Value) -> Option<ObserveFn> {
        let id = payload.get("bank_line_id")?.as_str()?.to_string();
        Some(observe_version(LINE_VERSION_SQL, id))
    }

    fn exec<'a>(
        &'a self,
        registry: &'a DbRegistry,
        ctx: &'a ResolvedExecutionContext,
        idempotency_key: &'a str,
        payload: &'a Value,
    ) -> BoxFut<'a, Result<Execution, CommandError>> {
        Box::pin(async move {
            let spec = main_book(ctx)
                .ok()
                .and_then(|book| categorize_spec(payload, book))
                .ok_or_else(|| CommandError::forbidden("categorize_payload_invalid"))?;
            quick_entry::categorize_line(registry, ctx, idempotency_key, spec).await
        })
    }

    fn readable(&self, payload: &Value, facts: &ToolFacts) -> ReadableChange {
        let bank = display_str(facts, "bank").unwrap_or("a bank account");
        let category = display_str(facts, "category_name").unwrap_or("an account");
        let amount = facts.amount.clone().unwrap_or_default();
        let currency = facts.currency.clone().unwrap_or_default();
        let money_in = facts.display.get("money_in") == Some(&Value::Bool(true));
        let (way, debit, credit) = if money_in {
            ("received into", "bank_ledger", "category")
        } else {
            ("paid from", "category", "bank_ledger")
        };
        let subject = match display_str(facts, "date") {
            Some(date) => format!("Bank line of {date}"),
            None => "Bank line".to_string(),
        };
        let mut change = ReadableChange::new(
            format!("Categorise {amount} {currency} {way} {bank} as {category}"),
            journal(facts, debit, credit),
            Tax::None {
                reason: "No tax is recorded on this entry.".to_string(),
            },
            undo_sentence(self.undo()),
        )
        .with_amount(facts.amount.clone(), facts.currency.clone())
        .with_change(row(
            &subject,
            "Status",
            Some("Waiting to be categorised"),
            "Matched",
        ))
        .with_change(row(&subject, "Category", None, category));
        if let Some(description) = display_str(facts, "description") {
            change = change.with_change(row(&subject, "On the statement", None, description));
        }
        change.with_model_text("Description", payload["memo"].as_str().unwrap_or_default())
    }
}

fn categorize_spec(payload: &Value, book_id: Uuid) -> Option<CategorizeSpec> {
    let id = |key: &str| Uuid::parse_str(payload.get(key)?.as_str()?).ok();
    Some(CategorizeSpec {
        bank_line_id: id("bank_line_id")?,
        book_id,
        account_id: Some(id("account_id")?),
        party_id: None,
        tax_code: None,
        purchase: PurchaseFacts::default(),
        memo: payload.get("memo")?.as_str()?.to_string(),
        accounting_date: None,
        match_journal_id: None,
        confirm_separate_entry: false,
        payment_run_line_id: None,
    })
}

/// The waiting line and where it would go, or why it cannot be categorised here
/// (the same refusals `banking.line.categorize` makes).
async fn read_line(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    book: Uuid,
    line_id: Uuid,
    account_id: Uuid,
) -> Result<LineRead, ReachError> {
    let entity = ctx.entity_id();
    look(registry, ctx, move |tx| {
        Box::pin(async move {
            let Some(line) = recon_rows::fetch_bank_line(tx, entity, line_id, false)
                .await
                .map_err(broken)?
            else {
                return Ok(Err("that bank line does not exist".into()));
            };
            if line.recon_status != "QUEUED" {
                return Ok(Err("that bank line has already been dealt with".into()));
            }
            let Some(bank) = bank_account(tx, entity, line.bank_account_id).await? else {
                return Ok(Err("that bank account does not exist".into()));
            };
            if line.currency != base_currency(tx, entity).await? {
                return Ok(Err(
                    "that line is in another currency; a person records it as a document".into(),
                ));
            }
            if let Some(session) =
                recon_rows::open_session_for_account(tx, entity, line.bank_account_id)
                    .await
                    .map_err(broken)?
            {
                if session.book_id != book {
                    return Ok(Err(
                        "an open reconciliation on another book holds this account".into(),
                    ));
                }
            }
            if categorized::recorded_for_line(tx, entity, bank.funding, &line, None)
                .await
                .map_err(broken)?
                .is_some()
            {
                return Ok(Err(
                    "an entry for this money is already in the books; a person matches the line to it"
                        .into(),
                ));
            }
            let money_in = line.direction == "CREDIT";
            let kind = if money_in { "REVENUE" } else { "EXPENSE" };
            let account = chart_account(tx, account_id).await?;
            let account = match usable_account(account, account_id, bank.funding, kind) {
                Ok(account) => account,
                Err(why) => return Ok(Err(why)),
            };
            let Some(bank_ledger) = chart_account(tx, bank.funding).await? else {
                return Ok(Err("that bank account has no ledger account".into()));
            };
            let date = line.value_date.unwrap_or(line.booking_date).to_string();
            if !period_open(tx, book, &date).await? {
                return Ok(Err(closed_period(&date)));
            }
            let description = [&line.payee, &line.description, &line.reference]
                .into_iter()
                .flatten()
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(", ");
            Ok(Ok(LineRead {
                bank: bank.name,
                money_in,
                amount: line.amount,
                currency: line.currency.clone(),
                date,
                description: short(&description, 160),
                row_version: line.row_version,
                bank_ledger,
                account,
            }))
        })
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::finance::copilot::reach::gate::offered_reason;

    const BANK: &str = "6f9619ff-8b86-d011-b42d-00c04fc964ff";
    const ACCOUNT: &str = "7f9619ff-8b86-d011-b42d-00c04fc964ff";

    fn expense() -> Value {
        json!({
            "bank_account_id": BANK, "account_id": ACCOUNT, "expense_date": "2026-12-08",
            "amount": "450.50", "memo": "  Printer paper ", "reference": "UPI 77"
        })
    }

    #[test]
    fn an_expense_is_canonical_and_exact() {
        let n = PURCHASES_RECORD_EXPENSE.normalise(&expense()).unwrap();
        assert_eq!(n["amount"], "450.5");
        assert_eq!(n["memo"], "Printer paper");
        assert_eq!(PURCHASES_RECORD_EXPENSE.normalise(&n).unwrap(), n);
        let spec = expense_spec(&n, Uuid::nil(), "INR".into()).unwrap();
        assert_eq!(format_money(&spec.amount), "450.5000");
        assert!(spec.vendor_party_id.is_none() && spec.tax_code.is_none());
        assert!(spec.evidence_id.is_none());
    }

    #[test]
    fn what_a_model_may_not_choose_on_an_expense_is_refused() {
        for key in [
            "vendor_party_id",
            "tax_code",
            "evidence_id",
            "currency",
            "book_id",
            "party_id",
            "beneficiary_id",
        ] {
            let mut bad = expense();
            bad[key] = json!(BANK);
            assert!(PURCHASES_RECORD_EXPENSE.normalise(&bad).is_err(), "{key}");
        }
        for amount in [
            json!(450.5),
            json!("0"),
            json!("-1"),
            json!("1.00001"),
            json!("x"),
            Value::Null,
        ] {
            let mut bad = expense();
            bad["amount"] = amount.clone();
            assert!(
                PURCHASES_RECORD_EXPENSE.normalise(&bad).is_err(),
                "{amount}"
            );
        }
        let mut blank = expense();
        blank["memo"] = json!("  ");
        assert!(PURCHASES_RECORD_EXPENSE.normalise(&blank).is_err());
    }

    #[test]
    fn a_categorisation_takes_a_line_an_account_and_a_memo() {
        let args = json!({"bank_line_id": BANK, "account_id": ACCOUNT, "memo": "Fees"});
        let n = BANK_CATEGORIZE_LINE.normalise(&args).unwrap();
        assert_eq!(BANK_CATEGORIZE_LINE.normalise(&n).unwrap(), n);
        for key in [
            "party_id",
            "tax_code",
            "match_journal_id",
            "confirm_separate_entry",
            "accounting_date",
            "book_id",
            "amount",
        ] {
            let mut bad = args.clone();
            bad[key] = json!(BANK);
            assert!(BANK_CATEGORIZE_LINE.normalise(&bad).is_err(), "{key}");
        }
        let spec = categorize_spec(&n, Uuid::nil()).unwrap();
        assert!(spec.match_journal_id.is_none() && !spec.confirm_separate_entry);
        assert!(spec.party_id.is_none() && spec.tax_code.is_none());
        assert!(spec.accounting_date.is_none());
    }

    #[test]
    fn only_an_expense_or_income_account_takes_the_other_side() {
        let account = |kind: &str, active: bool| {
            Some(ChartAccount {
                number: "5000".into(),
                name: "Office".into(),
                kind: kind.into(),
                active,
            })
        };
        let (a, b) = (Uuid::from_u128(1), Uuid::from_u128(2));
        assert!(usable_account(account("EXPENSE", true), a, b, "EXPENSE").is_ok());
        assert!(usable_account(account("Expense", true), a, b, "EXPENSE").is_ok());
        for kind in ["ASSET", "LIABILITY", "EQUITY", "REVENUE"] {
            assert!(usable_account(account(kind, true), a, b, "EXPENSE").is_err());
        }
        assert!(usable_account(account("EXPENSE", false), a, b, "EXPENSE").is_err());
        assert!(usable_account(account("EXPENSE", true), a, a, "EXPENSE").is_err());
        assert!(usable_account(None, a, b, "REVENUE").is_err());
    }

    #[test]
    fn both_always_need_a_person_and_bind_a_version() {
        let tools: [&dyn ReachTool; 2] = [&PURCHASES_RECORD_EXPENSE, &BANK_CATEGORIZE_LINE];
        for tool in tools {
            assert_eq!(tool.review(), Review::Always, "{}", tool.name());
            assert!(tool.amount_bearing(), "{}", tool.name());
            assert!(offered_reason(tool.op()).is_none(), "{}", tool.name());
        }
        assert!(PURCHASES_RECORD_EXPENSE
            .observe(&json!({"bank_account_id": BANK}))
            .is_some());
        assert!(BANK_CATEGORIZE_LINE
            .observe(&json!({"bank_line_id": BANK}))
            .is_some());
    }

    #[test]
    fn the_approver_reads_both_accounts_and_that_it_cannot_be_undone() {
        let display = |entries: &[(&str, Value)]| ToolFacts {
            amount: Some("450.5000".into()),
            currency: Some("INR".into()),
            display: entries
                .iter()
                .map(|(k, v)| (k.to_string(), v.clone()))
                .collect(),
            ..ToolFacts::default()
        };
        let facts = display(&[
            ("bank", json!("Main")),
            ("bank_ledger_number", json!("1000")),
            ("bank_ledger_name", json!("Current account")),
            ("expense_number", json!("5000")),
            ("expense_name", json!("Office expense")),
        ]);
        let n = PURCHASES_RECORD_EXPENSE.normalise(&expense()).unwrap();
        let text = serde_json::to_string(&PURCHASES_RECORD_EXPENSE.readable(&n, &facts)).unwrap();
        for expected in [
            "Record an expense of 450.5000 INR paid from Main",
            "Office expense",
            "Current account",
            "Printer paper",
            "cannot be undone",
        ] {
            assert!(text.contains(expected), "{expected}: {text}");
        }
        assert!(!text.contains(BANK) && !text.contains(ACCOUNT));

        let facts = display(&[
            ("bank", json!("Main")),
            ("money_in", json!(true)),
            ("date", json!("2026-12-01")),
            ("description", json!("NEFT Acme")),
            ("bank_ledger_number", json!("1000")),
            ("bank_ledger_name", json!("Current account")),
            ("category_number", json!("4000")),
            ("category_name", json!("Sales")),
        ]);
        let payload = json!({"bank_line_id": BANK, "account_id": ACCOUNT, "memo": "Walk-in"});
        let read = BANK_CATEGORIZE_LINE.readable(&payload, &facts);
        let Accounts::Touched { lines, .. } = &read.accounts else {
            panic!("a categorisation touches accounts");
        };
        // Money in debits the bank and credits the income account.
        assert_eq!(lines[0].number, "1000");
        assert_eq!(lines[0].debit, "450.5000");
        assert_eq!(lines[1].number, "4000");
        assert_eq!(lines[1].credit, "450.5000");
        let text = serde_json::to_string(&read).unwrap();
        assert!(text.contains("received into Main as Sales"));
        assert!(text.contains("NEFT Acme"));
        assert!(text.contains("cannot be undone"));
    }
}
