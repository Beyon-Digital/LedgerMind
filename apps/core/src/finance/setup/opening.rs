//! Opening balances (spec `suite-payments-onboarding-workbench`,
//! requirement 5): the books a workspace starts with, posted as one batch and
//! reversible as one batch.
//!
//! A batch is a trial balance as of a date plus the open customer invoices and
//! supplier bills behind its receivable and payable balances. Before anything
//! is written it must hold that
//!
//! * debits equal credits, and
//! * the open invoices add up to the receivables control account's balance in
//!   the trial balance, and the open bills to the payables control account's.
//!
//! How it is posted, all in one command and through the paths every other
//! posting takes:
//!
//! * each open item is drafted and issued as a real invoice or bill through
//!   the document kernel, with one line and no tax, against the opening
//!   balance account. Issuing posts control against that account and makes the
//!   receivable or payable open item, so ageing, statements and payments work
//!   on it like on any other;
//! * the trial balance is posted as one journal through the posting bridge,
//!   with the two control balances booked to the opening balance account
//!   instead of the control accounts, because the documents have already put
//!   them there.
//!
//! So every account carries the balance that was entered, the control accounts
//! equal their open items, and the opening balance account nets to zero.
//!
//! Reversing posts the mirror of the journal and voids every document, on the
//! batch's own date by default, so every balance on every date is what it was
//! before. It is refused while any opening item has been paid, allocated or
//! otherwise moved: those are undone first. Nothing is deleted.
//!
//! Amounts are in the books' functional currency only. A foreign-currency
//! open item needs a rate the trial balance cannot be checked against exactly,
//! so it is refused rather than approximated.

use std::collections::{BTreeMap, HashSet};

use chrono::NaiveDate;
use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DatabaseTransaction};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::db::routing::with_tenant_connection;
use crate::db::DbRegistry;
use crate::finance::authorization::{
    capability as cap, open_routing_target, ResolvedExecutionContext,
};
use crate::finance::commands::envelope::{CommandTarget, PostingScope};
use crate::finance::commands::error::CommandError;
use crate::finance::commands::types::{NewEffect, OutcomeKind};
use crate::finance::commands::uow::{self, Execution, Invocation};
use crate::finance::commercial::documents::types::{
    DocumentKind, DraftLineSpec, DraftSpec, HeaderTaxIntent, IssueSpec, LineTaxIntent,
    TaxChoiceSpec, VoidSpec,
};
use crate::finance::commercial::documents::{
    corrections, drafts, issue, posting, rows as doc_rows,
};
use crate::finance::commercial::master_data::account_roles;
use crate::finance::commercial::master_data::types::AccountRole;
use crate::finance::context::{self, AccountingDate};
use crate::finance::{payables, receivables};
use crate::render::format_money;

use super::{business_id, derived_id, envelope, require, stmt};

/// `setup.opening.post`.
pub const OP_POST: &str = "setup.opening.post";
/// `setup.opening.reverse`.
pub const OP_REVERSE: &str = "setup.opening.reverse";

/// The most trial-balance lines, and the most open items a side, one batch
/// takes. The whole batch also has to fit a command's payload (64 KiB,
/// `commands::envelope::MAX_PAYLOAD_BYTES`): about 300 lines with 250 open
/// items.
pub const MAX_LINES: usize = 600;
pub const MAX_ITEMS: usize = 300;

/// How much one batch may hold. [`Limits::PAYLOAD`] is what fits a command; an
/// import read from stored files (`finance::client_import`) takes more.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    pub lines: usize,
    pub items: usize,
}

impl Limits {
    pub const PAYLOAD: Limits = Limits {
        lines: MAX_LINES,
        items: MAX_ITEMS,
    };
}

const MAX_REFERENCE: usize = 80;
const MAX_REASON: usize = 500;

/// The account open items are booked against.
pub const CLEARING_NUMBER: &str = "3900";
pub const CLEARING_NAME: &str = "Opening balance equity";

const NO_TAX_REASON: &str = "Opening balance: its tax was accounted for before these books began";

/// One line of the trial balance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BalanceLine {
    pub account_number: String,
    pub debit: Decimal,
    pub credit: Decimal,
}

/// One invoice or bill still open on the opening date.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenItem {
    pub party_id: Uuid,
    /// The number it had where it came from.
    pub reference: String,
    pub document_date: NaiveDate,
    pub due_date: NaiveDate,
    pub amount: Decimal,
}

/// What a person enters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpeningInput {
    pub as_of_date: NaiveDate,
    pub lines: Vec<BalanceLine>,
    pub receivables: Vec<OpenItem>,
    pub payables: Vec<OpenItem>,
}

impl OpeningInput {
    /// The request as the receipt binds it.
    pub fn to_payload(&self) -> Value {
        let item = |i: &OpenItem| {
            json!({
                "party_id": i.party_id.to_string(),
                "reference": i.reference,
                "document_date": i.document_date.to_string(),
                "due_date": i.due_date.to_string(),
                "amount": format_money(&i.amount),
            })
        };
        json!({
            "as_of_date": self.as_of_date.to_string(),
            "lines": self.lines.iter().map(|l| json!({
                "account_number": l.account_number,
                "debit": format_money(&l.debit),
                "credit": format_money(&l.credit),
            })).collect::<Vec<_>>(),
            "receivables": self.receivables.iter().map(item).collect::<Vec<_>>(),
            "payables": self.payables.iter().map(item).collect::<Vec<_>>(),
        })
    }
}

/// An account of the chart, as the checks need it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChartAccount {
    pub id: Uuid,
    pub number: String,
    pub name: String,
    pub active: bool,
}

/// What the books say that the checks depend on.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Books {
    pub accounts: Vec<ChartAccount>,
    /// The account number behind the receivables control role, when mapped.
    pub receivable_control: Option<String>,
    pub payable_control: Option<String>,
    /// The opening balance account's number: an existing one, or the number it
    /// will be created with.
    pub clearing: String,
    /// Parties of this workspace among those the input names.
    pub known_parties: HashSet<Uuid>,
    /// `Some(false)`: the opening date is in a period that is not open.
    /// `None`: no period covers it.
    pub period_open: Option<bool>,
}

/// The sums a person checks before posting.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Totals {
    pub debit: Decimal,
    pub credit: Decimal,
    pub receivables: Decimal,
    pub payables: Decimal,
    /// The control accounts' balances in the trial balance: receivables as a
    /// debit balance, payables as a credit balance.
    pub receivable_control: Decimal,
    pub payable_control: Decimal,
}

impl Totals {
    pub fn to_json(&self) -> Value {
        json!({
            "debit": format_money(&self.debit),
            "credit": format_money(&self.credit),
            "difference": format_money(&(self.debit - self.credit)),
            "receivables": format_money(&self.receivables),
            "payables": format_money(&self.payables),
            "receivable_control": format_money(&self.receivable_control),
            "payable_control": format_money(&self.payable_control),
        })
    }
}

/// One line of the opening journal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JournalLine {
    pub account_number: String,
    pub debit: Decimal,
    pub credit: Decimal,
}

/// The result of checking a batch: what is wrong, in words, and its totals.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Checked {
    pub problems: Vec<String>,
    pub totals: Totals,
}

fn exact(amount: &Decimal) -> bool {
    amount.scale() <= 4 || amount.normalize().scale() <= 4
}

fn check_items(
    items: &[OpenItem],
    what: &str,
    who: &str,
    as_of: NaiveDate,
    books: &Books,
    most: usize,
    problems: &mut Vec<String>,
) -> Decimal {
    let mut total = Decimal::ZERO;
    let mut seen: HashSet<(Uuid, String)> = HashSet::new();
    if items.len() > most {
        problems.push(format!(
            "There are {} open {what}s; the most one batch takes is {most}.",
            items.len()
        ));
    }
    for (index, item) in items.iter().enumerate() {
        let reference = item.reference.trim();
        let label = if reference.is_empty() {
            format!("Open {what} {}", index + 1)
        } else {
            format!("Open {what} {} ({reference})", index + 1)
        };
        if reference.is_empty() {
            problems.push(format!("{label}: its number is missing."));
        } else if reference.chars().count() > MAX_REFERENCE {
            problems.push(format!(
                "{label}: its number is longer than {MAX_REFERENCE} characters."
            ));
        } else if !seen.insert((item.party_id, reference.to_lowercase())) {
            problems.push(format!(
                "{label}: the same number is entered twice for this {who}."
            ));
        }
        if item.amount <= Decimal::ZERO {
            problems.push(format!("{label}: enter an amount above zero."));
        } else if !exact(&item.amount) {
            problems.push(format!(
                "{label}: the amount has more than four decimal places."
            ));
        } else {
            total += item.amount;
        }
        if item.document_date > as_of {
            problems.push(format!("{label}: it is dated after the opening date."));
        }
        if item.due_date < item.document_date {
            problems.push(format!("{label}: it is due before its own date."));
        }
        if !books.known_parties.contains(&item.party_id) {
            problems.push(format!("{label}: the {who} is not in your contacts."));
        }
    }
    total
}

/// Check a batch against the books. Pure: the same input and books always give
/// the same problems, in the same order.
pub fn check(input: &OpeningInput, books: &Books) -> Checked {
    check_within(input, books, Limits::PAYLOAD)
}

/// [`check`] with other limits.
pub fn check_within(input: &OpeningInput, books: &Books, limits: Limits) -> Checked {
    let mut problems = Vec::new();
    let mut totals = Totals::default();
    if input.lines.is_empty() && input.receivables.is_empty() && input.payables.is_empty() {
        problems.push("There is nothing to post: enter the trial balance.".to_string());
    }
    if input.lines.len() > limits.lines {
        problems.push(format!(
            "The trial balance has {} lines; the most one batch takes is {}.",
            input.lines.len(),
            limits.lines
        ));
    }
    match books.period_open {
        Some(true) => {}
        Some(false) => problems.push(format!(
            "{} is in a period that is closed. Choose a date in an open period.",
            input.as_of_date
        )),
        None => problems.push(format!(
            "{} is not in any financial year of these books.",
            input.as_of_date
        )),
    }

    let mut first_line: BTreeMap<&str, usize> = BTreeMap::new();
    for (index, line) in input.lines.iter().enumerate() {
        let number = line.account_number.trim();
        let label = format!("Line {}", index + 1);
        let account = books.accounts.iter().find(|a| a.number == number);
        match account {
            None if number.is_empty() => problems.push(format!("{label}: choose an account.")),
            None => problems.push(format!("{label}: account {number} is not in your chart.")),
            Some(account) if !account.active => problems.push(format!(
                "{label}: account {number} ({}) is not active.",
                account.name
            )),
            Some(_) => {}
        }
        if let Some(first) = first_line.get(number) {
            problems.push(format!(
                "{label}: account {number} is already on line {}.",
                first + 1
            ));
        } else if !number.is_empty() {
            first_line.insert(number, index);
        }
        if line.debit < Decimal::ZERO || line.credit < Decimal::ZERO {
            problems.push(format!("{label}: amounts cannot be negative."));
        } else if line.debit > Decimal::ZERO && line.credit > Decimal::ZERO {
            problems.push(format!("{label}: enter a debit or a credit, not both."));
        } else if line.debit.is_zero() && line.credit.is_zero() {
            problems.push(format!("{label}: enter an amount."));
        } else if !exact(&line.debit) || !exact(&line.credit) {
            problems.push(format!(
                "{label}: the amount has more than four decimal places."
            ));
        } else {
            totals.debit += line.debit;
            totals.credit += line.credit;
            if Some(number) == books.receivable_control.as_deref() {
                totals.receivable_control += line.debit - line.credit;
            }
            if Some(number) == books.payable_control.as_deref() {
                totals.payable_control += line.credit - line.debit;
            }
        }
    }
    if totals.debit != totals.credit {
        let gap = (totals.debit - totals.credit).abs();
        problems.push(format!(
            "The trial balance is out by {}: debits are {} and credits are {}.",
            format_money(&gap),
            format_money(&totals.debit),
            format_money(&totals.credit)
        ));
    }

    totals.receivables = check_items(
        &input.receivables,
        "invoice",
        "customer",
        input.as_of_date,
        books,
        limits.items,
        &mut problems,
    );
    totals.payables = check_items(
        &input.payables,
        "bill",
        "supplier",
        input.as_of_date,
        books,
        limits.items,
        &mut problems,
    );

    let account_label = |number: &str| -> String {
        books
            .accounts
            .iter()
            .find(|a| a.number == number)
            .map(|a| format!("{} ({number})", a.name))
            .unwrap_or_else(|| number.to_string())
    };
    for (items, control, balance, what, role) in [
        (
            totals.receivables,
            &books.receivable_control,
            totals.receivable_control,
            "invoices",
            "receivables",
        ),
        (
            totals.payables,
            &books.payable_control,
            totals.payable_control,
            "bills",
            "payables",
        ),
    ] {
        match control {
            None if items > Decimal::ZERO => problems.push(format!(
                "No account is set for {role}, so open {what} cannot be posted."
            )),
            None => {}
            Some(number) if items != balance => problems.push(format!(
                "Open {what} add up to {}, but {} is {} in the trial balance.",
                format_money(&items),
                account_label(number),
                format_money(&balance)
            )),
            Some(_) => {}
        }
    }
    if let (Some(receivable), Some(payable)) = (&books.receivable_control, &books.payable_control) {
        if receivable == payable {
            problems.push(
                "Receivables and payables use the same account, so they cannot be told apart."
                    .to_string(),
            );
        }
    }
    for control in [&books.receivable_control, &books.payable_control]
        .into_iter()
        .flatten()
    {
        if *control == books.clearing {
            problems.push(format!(
                "Account {control} is both a control account and the opening balance account."
            ));
        }
    }
    Checked { problems, totals }
}

/// The opening journal for a batch that passed [`check`]: the trial balance,
/// with the two control balances booked to the opening balance account (the
/// documents post the control accounts), one line an account, ordered by
/// account number. Empty when nothing is left to post.
pub fn journal_lines(input: &OpeningInput, books: &Books) -> Vec<JournalLine> {
    let mut net: BTreeMap<String, Decimal> = BTreeMap::new();
    for line in &input.lines {
        let number = line.account_number.trim();
        let control = Some(number) == books.receivable_control.as_deref()
            || Some(number) == books.payable_control.as_deref();
        let target = if control {
            books.clearing.as_str()
        } else {
            number
        };
        *net.entry(target.to_string()).or_insert(Decimal::ZERO) += line.debit - line.credit;
    }
    net.into_iter()
        .filter(|(_, amount)| !amount.is_zero())
        .map(|(account_number, amount)| JournalLine {
            account_number,
            debit: amount.max(Decimal::ZERO),
            credit: (-amount).max(Decimal::ZERO),
        })
        .collect()
}

/// Every account's balance (debit less credit) once the batch is posted: the
/// journal plus what issuing each document posts. For tests and the preview.
pub fn resulting_balances(input: &OpeningInput, books: &Books) -> BTreeMap<String, Decimal> {
    let mut balances: BTreeMap<String, Decimal> = BTreeMap::new();
    for line in journal_lines(input, books) {
        *balances.entry(line.account_number).or_insert(Decimal::ZERO) += line.debit - line.credit;
    }
    if let Some(control) = &books.receivable_control {
        for item in &input.receivables {
            *balances.entry(control.clone()).or_insert(Decimal::ZERO) += item.amount;
            *balances
                .entry(books.clearing.clone())
                .or_insert(Decimal::ZERO) -= item.amount;
        }
    }
    if let Some(control) = &books.payable_control {
        for item in &input.payables {
            *balances.entry(control.clone()).or_insert(Decimal::ZERO) -= item.amount;
            *balances
                .entry(books.clearing.clone())
                .or_insert(Decimal::ZERO) += item.amount;
        }
    }
    balances.retain(|_, amount| !amount.is_zero());
    balances
}

// ---------------------------------------------------------------------------
// The books, read
// ---------------------------------------------------------------------------

pub(crate) async fn functional_currency(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
) -> Result<String, CommandError> {
    Ok(context::get_entity_profile(tx, entity_id)
        .await?
        .ok_or_else(|| CommandError::dependency("entity_profile_missing"))?
        .functional_currency
        .as_str()
        .to_string())
}

pub(crate) async fn role_number(
    tx: &DatabaseTransaction,
    book_id: Uuid,
    role: AccountRole,
    currency: &str,
    accounts: &[ChartAccount],
) -> Result<Option<String>, CommandError> {
    let id = account_roles::resolve_account(tx, book_id, role, Some(currency))
        .await
        .map_err(|e| CommandError::dependency(format!("account_role:{}", e.reason())))?;
    Ok(id.and_then(|id| {
        accounts
            .iter()
            .find(|a| a.id == id)
            .map(|a| a.number.clone())
    }))
}

/// The number the opening balance account has, or will be created with: the
/// account already named so, else `3900` when it is free, else the next free
/// number after it.
pub(crate) fn clearing_number(accounts: &[ChartAccount]) -> String {
    if let Some(found) = accounts
        .iter()
        .filter(|a| a.active && a.name.trim().eq_ignore_ascii_case(CLEARING_NAME))
        .min_by_key(|a| (a.number != CLEARING_NUMBER, a.number.clone()))
    {
        return found.number.clone();
    }
    let taken = |n: &str| accounts.iter().any(|a| a.number == n);
    (3900..4000)
        .map(|n: u32| n.to_string())
        .find(|n| !taken(n))
        .unwrap_or_else(|| CLEARING_NUMBER.to_string())
}

async fn load_books(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    book_id: Uuid,
    currency: &str,
    input: &OpeningInput,
) -> Result<Books, CommandError> {
    let mut accounts = Vec::new();
    for row in tx
        .query_all(stmt(
            "SELECT id, account_number, account_name, COALESCE(is_active, TRUE) AS is_active \
             FROM chart_of_accounts ORDER BY account_number",
            vec![],
        ))
        .await?
    {
        accounts.push(ChartAccount {
            id: row.try_get("", "id")?,
            number: row.try_get("", "account_number")?,
            name: row.try_get("", "account_name")?,
            active: row.try_get("", "is_active")?,
        });
    }
    let receivable_control =
        role_number(tx, book_id, AccountRole::ArControl, currency, &accounts).await?;
    let payable_control =
        role_number(tx, book_id, AccountRole::ApControl, currency, &accounts).await?;
    let wanted: Vec<Uuid> = input
        .receivables
        .iter()
        .chain(input.payables.iter())
        .map(|i| i.party_id)
        .collect();
    let mut known_parties = HashSet::new();
    if !wanted.is_empty() {
        for row in tx
            .query_all(stmt(
                "SELECT party_id FROM parties \
                 WHERE entity_id = $1 AND party_id = ANY($2::uuid[]) AND status = 'ACTIVE'",
                vec![entity_id.into(), wanted.into()],
            ))
            .await?
        {
            known_parties.insert(row.try_get::<Uuid>("", "party_id")?);
        }
    }
    let period = tx
        .query_one(stmt(
            "SELECT state FROM fiscal_periods \
             WHERE book_id = $1 AND start_date <= $2::date AND end_date > $2::date LIMIT 1",
            vec![book_id.into(), input.as_of_date.to_string().into()],
        ))
        .await?;
    let period_open = match period {
        Some(row) => Some(row.try_get::<String>("", "state")? == "OPEN"),
        None => None,
    };
    Ok(Books {
        clearing: clearing_number(&accounts),
        accounts,
        receivable_control,
        payable_control,
        known_parties,
        period_open,
    })
}

fn primary_book(ctx: &ResolvedExecutionContext) -> Result<Uuid, CommandError> {
    ctx.book_id()
        .ok_or_else(|| CommandError::forbidden("book_unresolved"))
}

/// `reads/setup/preview_opening`: what posting the batch would do, and every
/// reason it cannot be posted yet. Writes nothing.
pub async fn preview(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    input: &OpeningInput,
) -> Result<Value, CommandError> {
    let entity_id = ctx.entity_id();
    let book_id = primary_book(ctx)?;
    let currency = functional_currency(tx, entity_id).await?;
    let books = load_books(tx, entity_id, book_id, &currency, input).await?;
    let mut checked = check(input, &books);
    if posted_batch(tx, book_id).await?.is_some() {
        checked.problems.insert(
            0,
            "Opening balances are already posted. Reverse them before posting again.".to_string(),
        );
    }
    let journal = if checked.problems.is_empty() {
        journal_lines(input, &books)
    } else {
        Vec::new()
    };
    Ok(json!({
        "as_of_date": input.as_of_date.to_string(),
        "currency": currency,
        "can_post": checked.problems.is_empty(),
        "problems": checked.problems,
        "totals": checked.totals.to_json(),
        "opening_balance_account": books.clearing,
        "receivable_control": books.receivable_control,
        "payable_control": books.payable_control,
        "journal": journal.iter().map(|l| json!({
            "account_number": l.account_number,
            "debit": format_money(&l.debit),
            "credit": format_money(&l.credit),
        })).collect::<Vec<_>>(),
        "documents": input.receivables.len() + input.payables.len(),
    }))
}

pub(crate) async fn posted_batch(
    tx: &DatabaseTransaction,
    book_id: Uuid,
) -> Result<Option<Uuid>, CommandError> {
    let row = tx
        .query_one(stmt(
            "SELECT batch_id FROM opening_batches WHERE book_id = $1 AND status = 'POSTED'",
            vec![book_id.into()],
        ))
        .await?;
    Ok(row.map(|r| r.try_get("", "batch_id")).transpose()?)
}

/// `reads/setup/opening`: the batches of this book, newest first, each with
/// its lines and open items. `posted` is the one in force, if any.
pub async fn read(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
) -> Result<Value, CommandError> {
    let book_id = primary_book(ctx)?;
    let rows = tx
        .query_all(stmt(
            "SELECT to_jsonb(t)::text AS j FROM ( \
               SELECT b.batch_id::text AS batch_id, b.status, b.as_of_date::text AS as_of_date, \
                      b.currency::text AS currency, b.journal_id::text AS journal_id, \
                      b.total_debit::text AS total_debit, b.total_credit::text AS total_credit, \
                      b.receivables_total::text AS receivables_total, \
                      b.payables_total::text AS payables_total, \
                      c.account_number AS opening_balance_account, \
                      b.posted_at, b.reversed_at, b.reversal_date::text AS reversal_date, \
                      b.reversal_reason, b.reversal_journal_id::text AS reversal_journal_id, \
                      COALESCE((SELECT jsonb_agg(jsonb_build_object( \
                                  'account_number', l.account_number, \
                                  'account_name', a.account_name, \
                                  'debit', l.debit::text, 'credit', l.credit::text) \
                                ORDER BY l.ordinal) \
                         FROM opening_batch_lines l \
                         JOIN chart_of_accounts a ON a.id = l.account_id \
                         WHERE l.batch_id = b.batch_id), '[]'::jsonb) AS lines, \
                      COALESCE((SELECT jsonb_agg(jsonb_build_object( \
                                  'item_id', i.item_id::text, 'side', i.side, \
                                  'party_id', i.party_id::text, 'party_name', p.display_name, \
                                  'reference', i.reference, \
                                  'document_date', i.document_date::text, \
                                  'due_date', i.due_date::text, 'amount', i.amount::text, \
                                  'header_id', i.header_id::text, \
                                  'document_number', h.document_number, \
                                  'open_item_id', i.open_item_id::text) \
                                ORDER BY i.side DESC, i.ordinal) \
                         FROM opening_batch_items i \
                         JOIN parties p ON p.party_id = i.party_id \
                         LEFT JOIN commercial_headers_v2 h ON h.header_id = i.header_id \
                         WHERE i.batch_id = b.batch_id), '[]'::jsonb) AS items \
               FROM opening_batches b \
               JOIN chart_of_accounts c ON c.id = b.clearing_account_id \
               WHERE b.book_id = $1 \
               ORDER BY b.posted_at DESC, b.batch_id \
               LIMIT 20) t \
             ORDER BY t.posted_at DESC, t.batch_id",
            vec![book_id.into()],
        ))
        .await?;
    let mut batches = Vec::with_capacity(rows.len());
    for row in rows {
        let text: String = row.try_get("", "j")?;
        let mut value: Value =
            serde_json::from_str(&text).map_err(|_| CommandError::dependency("opening_decode"))?;
        for key in ["posted_at", "reversed_at"] {
            if let Some(raw) = value.get(key).and_then(Value::as_str) {
                if let Ok(at) = chrono::DateTime::parse_from_rfc3339(raw) {
                    value[key] =
                        crate::render::format_utc_isoformat(at.with_timezone(&chrono::Utc)).into();
                }
            }
        }
        batches.push(value);
    }
    let posted = batches
        .iter()
        .find(|b| b["status"] == "POSTED")
        .cloned()
        .unwrap_or(Value::Null);
    Ok(json!({ "posted": posted, "batches": batches }))
}

// ---------------------------------------------------------------------------
// Post
// ---------------------------------------------------------------------------

fn effect(kind: &str, key: String, book_id: Uuid, id: Uuid) -> NewEffect {
    NewEffect {
        effect_kind: kind.to_string(),
        effect_key: key,
        target_book_id: Some(book_id),
        target: Some(id.to_string()),
        request_digest: None,
        outcome: OutcomeKind::Succeeded,
        result_ref: Some(id.to_string()),
    }
}

/// The invocation one document of a batch runs under: its own idempotency key
/// and command id, so the document, its number, its journal and its open item
/// never share an identity with another document of the same command, and a
/// replay derives the same ones.
fn child(inv: &Invocation, slot: &str) -> Invocation {
    let mut child = inv.clone();
    child.envelope.idempotency_key = format!("opening:{}:{slot}", inv.command_id.simple());
    child.command_id = derived_id("ledgermind/setup/opening/slot/v1", &inv.command_id, slot);
    child
}

struct Issued {
    item_id: Uuid,
    header_id: Uuid,
    open_item_id: Uuid,
    journal_id: Option<Uuid>,
    document_number: String,
}

#[allow(clippy::too_many_arguments)]
async fn issue_item(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    kind: DocumentKind,
    slot: &str,
    item: &OpenItem,
    book_id: Uuid,
    currency: &str,
    as_of: AccountingDate,
    clearing_account_id: Uuid,
) -> Result<Issued, CommandError> {
    let ctx = &inv.context;
    let doc_inv = child(inv, slot);
    let reference = item.reference.trim();
    let memo = format!("Opening balance: {reference}");
    let draft = drafts::create_draft(
        tx,
        ctx,
        &doc_inv,
        &DraftSpec {
            kind,
            party_id: item.party_id,
            book_id,
            series_id: None,
            currency: currency.to_string(),
            payment_terms_id: None,
            due_date: Some(AccountingDate::from_naive(item.due_date)),
            original_header_id: None,
            independent_credit_reason: None,
            doc_discount_percent: None,
            doc_discount_amount: None,
            memo: memo.clone(),
            source_channel: "API".to_string(),
            lines: vec![DraftLineSpec {
                catalog_item_id: None,
                description: memo,
                quantity: "1".to_string(),
                unit_price: format_money(&item.amount),
                uom_code: None,
                discount_percent: None,
                tax_code: None,
                tax_mode: None,
                account_id: Some(clearing_account_id),
                dimension_set_id: None,
                source_line_ref: None,
                tax: LineTaxIntent {
                    choice: Some(TaxChoiceSpec::NoTax),
                    reason: Some(NO_TAX_REASON.to_string()),
                    carry: None,
                    itc_override: None,
                    hsn_sac: None,
                    supplier_invoice: None,
                },
            }],
            tax: HeaderTaxIntent {
                tax_date: Some(as_of),
                ..HeaderTaxIntent::default()
            },
        },
    )
    .await?;
    let issued = issue::issue_document(
        tx,
        ctx,
        &doc_inv,
        &IssueSpec {
            header_id: draft.header_id,
            expected_version: draft.row_version,
            series_id: None,
            book_id: Some(book_id),
            accounting_date: as_of,
            issue_date: Some(AccountingDate::from_naive(item.document_date)),
            approval_id: None,
            rate_version_id: None,
        },
    )
    .await?;
    if issued.gross_total != item.amount {
        return Err(CommandError::dependency(format!(
            "opening_document_total_differs:{reference}:{}",
            format_money(&issued.gross_total)
        )));
    }
    let entity_id = ctx.entity_id();
    let open_item_id = match kind {
        DocumentKind::Invoice => {
            receivables::digest::open_item_identity(&entity_id, &draft.header_id)
        }
        _ => payables::digest::open_item_identity(&entity_id, &draft.header_id),
    };
    Ok(Issued {
        item_id: derived_id("ledgermind/setup/opening/item/v1", &inv.command_id, slot),
        header_id: draft.header_id,
        open_item_id,
        journal_id: issued.journal_id,
        document_number: issued.document_number,
    })
}

/// The opening balance account's id, created when the chart has none.
async fn ensure_clearing(
    tx: &DatabaseTransaction,
    tenant_id: &str,
    books: &Books,
) -> Result<Uuid, CommandError> {
    if let Some(found) = books.accounts.iter().find(|a| a.number == books.clearing) {
        return Ok(found.id);
    }
    Ok(crate::accounting::insert_chart_account(
        tx,
        tenant_id,
        &crate::accounting::AccountSpec {
            account_number: books.clearing.clone(),
            account_name: CLEARING_NAME.to_string(),
            account_type: "EQUITY".to_string(),
            is_active: Some(true),
        },
    )
    .await?)
}

pub(crate) async fn write_post(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    input: &OpeningInput,
    book_id: Uuid,
    limits: Limits,
) -> Result<
    (
        Value,
        Vec<crate::finance::commands::types::BusinessId>,
        Vec<NewEffect>,
    ),
    CommandError,
> {
    let ctx = &inv.context;
    let entity_id = ctx.entity_id();
    // One batch a book: later commands wait here, then see this one's batch.
    tx.execute_unprepared("LOCK TABLE opening_batches IN SHARE ROW EXCLUSIVE MODE")
        .await?;
    if let Some(batch_id) = posted_batch(tx, book_id).await? {
        return Err(CommandError::new(
            "FORBIDDEN",
            format!("opening_already_posted:{batch_id}"),
            "reverse the posted opening balances first",
        ));
    }
    let currency = functional_currency(tx, entity_id).await?;
    let books = load_books(tx, entity_id, book_id, &currency, input).await?;
    let checked = check_within(input, &books, limits);
    if let Some(first) = checked.problems.first() {
        return Err(CommandError::new(
            "FORBIDDEN",
            format!("opening_has_problems:{}:{first}", checked.problems.len()),
            "preview the opening balances and fix what it reports",
        ));
    }
    let as_of = AccountingDate::from_naive(input.as_of_date);
    let tenant_id = ctx.tenant_id().to_string();
    let clearing_account_id = ensure_clearing(tx, &tenant_id, &books).await?;
    let batch_id = derived_id(
        "ledgermind/setup/opening/batch/v1",
        &inv.command_id,
        "batch",
    );

    // The documents first: each posts its control account against the opening
    // balance account and makes its open item.
    let mut issued: Vec<(&'static str, usize, &OpenItem, Issued)> = Vec::new();
    for (side, kind, items) in [
        ("RECEIVABLE", DocumentKind::Invoice, &input.receivables),
        ("PAYABLE", DocumentKind::Bill, &input.payables),
    ] {
        for (index, item) in items.iter().enumerate() {
            let slot = format!("{}:{}", side.to_lowercase(), index + 1);
            let done = issue_item(
                tx,
                inv,
                kind,
                &slot,
                item,
                book_id,
                &currency,
                as_of,
                clearing_account_id,
            )
            .await?;
            issued.push((side, index + 1, item, done));
        }
    }

    // Then the trial balance.
    let lines = journal_lines(input, &books);
    let journal_id = if lines.is_empty() {
        None
    } else {
        let zero = format_money(&Decimal::ZERO);
        let plan = lines
            .iter()
            .map(|l| {
                json!({
                    "account_number": l.account_number,
                    "debit": if l.debit.is_zero() { zero.clone() } else { format_money(&l.debit) },
                    "credit": if l.credit.is_zero() { zero.clone() } else { format_money(&l.credit) },
                    "currency": currency,
                })
            })
            .collect();
        let (journal_id, _) = posting::commit_journal(
            tx,
            inv,
            book_id,
            &as_of,
            &format!("Opening balances as of {}", input.as_of_date),
            plan,
            "opening",
        )
        .await?;
        Some(journal_id)
    };

    let principal = ctx.principal();
    tx.execute(stmt(
        "INSERT INTO opening_batches \
         (batch_id, entity_id, book_id, as_of_date, currency, clearing_account_id, journal_id, \
          total_debit, total_credit, receivables_total, payables_total, posted_command_id, \
          posted_by_kind, posted_by_id) \
         VALUES ($1, $2, $3, $4::date, $5, $6, $7, $8::numeric, $9::numeric, $10::numeric, \
                 $11::numeric, $12, $13, $14)",
        vec![
            batch_id.into(),
            entity_id.into(),
            book_id.into(),
            input.as_of_date.to_string().into(),
            currency.clone().into(),
            clearing_account_id.into(),
            journal_id.into(),
            checked.totals.debit.to_string().into(),
            checked.totals.credit.to_string().into(),
            checked.totals.receivables.to_string().into(),
            checked.totals.payables.to_string().into(),
            inv.command_id.into(),
            principal.kind_str().into(),
            principal.id().into(),
        ],
    ))
    .await?;
    for (index, line) in input.lines.iter().enumerate() {
        let number = line.account_number.trim();
        let account = books
            .accounts
            .iter()
            .find(|a| a.number == number)
            .ok_or_else(|| CommandError::dependency("opening_account_missing"))?;
        tx.execute(stmt(
            "INSERT INTO opening_batch_lines \
             (batch_id, ordinal, account_id, account_number, debit, credit) \
             VALUES ($1, $2, $3, $4, $5::numeric, $6::numeric)",
            vec![
                batch_id.into(),
                (index as i32 + 1).into(),
                account.id.into(),
                number.to_string().into(),
                line.debit.to_string().into(),
                line.credit.to_string().into(),
            ],
        ))
        .await?;
    }
    let mut ids = vec![business_id("OPENING_BATCH", batch_id)];
    let mut effects = vec![effect(
        "OPENING_BATCH",
        "opening-batch:0".to_string(),
        book_id,
        batch_id,
    )];
    if let Some(journal_id) = journal_id {
        ids.push(business_id("BOOK_JOURNAL", journal_id));
        effects.push(effect(
            "BOOK_JOURNAL",
            "journal:0".to_string(),
            book_id,
            journal_id,
        ));
    }
    let mut documents = Vec::new();
    for (position, (side, ordinal, item, done)) in issued.iter().enumerate() {
        tx.execute(stmt(
            "INSERT INTO opening_batch_items \
             (item_id, batch_id, side, ordinal, party_id, reference, document_date, due_date, \
              amount, currency, header_id, open_item_id, journal_id) \
             VALUES ($1, $2, $3, $4, $5, $6, $7::date, $8::date, $9::numeric, $10, $11, $12, $13)",
            vec![
                done.item_id.into(),
                batch_id.into(),
                (*side).into(),
                (*ordinal as i32).into(),
                item.party_id.into(),
                item.reference.trim().to_string().into(),
                item.document_date.to_string().into(),
                item.due_date.to_string().into(),
                item.amount.to_string().into(),
                currency.clone().into(),
                done.header_id.into(),
                done.open_item_id.into(),
                done.journal_id.into(),
            ],
        ))
        .await?;
        ids.push(business_id("COMMERCIAL_DOCUMENT", done.header_id));
        effects.push(effect(
            "COMMERCIAL_DOCUMENT",
            format!("document:{position}"),
            book_id,
            done.header_id,
        ));
        documents.push(json!({
            "side": side,
            "reference": item.reference.trim(),
            "header_id": done.header_id.to_string(),
            "document_number": done.document_number,
            "open_item_id": done.open_item_id.to_string(),
            "amount": format_money(&item.amount),
        }));
    }
    Ok((
        json!({
            "batch_id": batch_id.to_string(),
            "status": "POSTED",
            "as_of_date": input.as_of_date.to_string(),
            "currency": currency,
            "journal_id": journal_id.map(|id| id.to_string()),
            "opening_balance_account": books.clearing,
            "totals": checked.totals.to_json(),
            "documents": documents,
        }),
        ids,
        effects,
    ))
}

fn require_for(
    ctx: &ResolvedExecutionContext,
    receivables: bool,
    payables: bool,
    receivable_cap: &str,
    payable_cap: &str,
) -> Result<(), CommandError> {
    require(ctx, cap::JOURNAL_POST)?;
    if receivables {
        require(ctx, receivable_cap)?;
    }
    if payables {
        require(ctx, payable_cap)?;
    }
    Ok(())
}

/// `setup.opening.post`: `journal:post`, plus `invoice:issue` when the batch
/// has open invoices and `bill:post` when it has open bills, the capabilities
/// issuing those documents one by one takes.
pub async fn post(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    input: OpeningInput,
) -> Result<Execution, CommandError> {
    require_for(
        ctx,
        !input.receivables.is_empty(),
        !input.payables.is_empty(),
        cap::INVOICE_ISSUE,
        cap::BILL_POST,
    )?;
    let book_id = primary_book(ctx)?;
    let mut env = envelope(
        ctx,
        OP_POST,
        idempotency_key,
        input.to_payload(),
        Some(CommandTarget {
            resource_kind: "books".to_string(),
            resource_id: book_id.to_string(),
            expected_version: None,
        }),
        Some(PostingScope {
            accounting_date: AccountingDate::from_naive(input.as_of_date),
            book_ids: vec![book_id],
        }),
    );
    env.book_id = Some(book_id);
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let (result, ids, effects) =
                write_post(tx, &inv, &input, book_id, Limits::PAYLOAD).await?;
            Ok(uow::succeeded(result, ids, effects))
        })
    })
    .await
}

// ---------------------------------------------------------------------------
// Reverse
// ---------------------------------------------------------------------------

/// `setup.opening.reverse` input.
#[derive(Debug, Clone)]
pub struct ReverseSpec {
    pub batch_id: Uuid,
    pub reason: String,
    /// The date of the reversal; `None` is the batch's own date, which leaves
    /// every balance on every date as it was before the batch.
    pub accounting_date: Option<AccountingDate>,
}

struct BatchHead {
    as_of_date: NaiveDate,
    has_receivables: bool,
    has_payables: bool,
}

async fn batch_head(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    batch_id: Uuid,
) -> Result<Option<BatchHead>, sea_orm::DbErr> {
    let Some(row) = tx
        .query_one(stmt(
            "SELECT b.as_of_date::text AS as_of_date, \
                    EXISTS (SELECT 1 FROM opening_batch_items i \
                            WHERE i.batch_id = b.batch_id AND i.side = 'RECEIVABLE') AS ar, \
                    EXISTS (SELECT 1 FROM opening_batch_items i \
                            WHERE i.batch_id = b.batch_id AND i.side = 'PAYABLE') AS ap \
             FROM opening_batches b WHERE b.batch_id = $1 AND b.entity_id = $2",
            vec![batch_id.into(), entity_id.into()],
        ))
        .await?
    else {
        return Ok(None);
    };
    let as_of: String = row.try_get("", "as_of_date")?;
    Ok(Some(BatchHead {
        as_of_date: NaiveDate::parse_from_str(&as_of, "%Y-%m-%d")
            .map_err(|e| sea_orm::DbErr::Custom(format!("as_of_date:{e}")))?,
        has_receivables: row.try_get("", "ar")?,
        has_payables: row.try_get("", "ap")?,
    }))
}

struct StoredItem {
    side: String,
    ordinal: i32,
    reference: String,
    header_id: Uuid,
    open_item_id: Uuid,
}

async fn write_reverse(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    spec: &ReverseSpec,
    date: AccountingDate,
) -> Result<
    (
        Value,
        Vec<crate::finance::commands::types::BusinessId>,
        Vec<NewEffect>,
    ),
    CommandError,
> {
    let ctx = &inv.context;
    let entity_id = ctx.entity_id();
    let row = tx
        .query_one(stmt(
            "SELECT status, book_id, journal_id, as_of_date::text AS as_of_date \
             FROM opening_batches WHERE batch_id = $1 AND entity_id = $2 FOR UPDATE",
            vec![spec.batch_id.into(), entity_id.into()],
        ))
        .await?
        .ok_or_else(|| CommandError::not_found("opening_batches", spec.batch_id))?;
    let status: String = row.try_get("", "status")?;
    if status != "POSTED" {
        return Err(CommandError::forbidden("opening_already_reversed"));
    }
    let book_id: Uuid = row.try_get("", "book_id")?;
    let journal_id: Option<Uuid> = row.try_get("", "journal_id")?;
    let as_of: String = row.try_get("", "as_of_date")?;

    let mut items = Vec::new();
    for row in tx
        .query_all(stmt(
            "SELECT side, ordinal, reference, header_id, open_item_id \
             FROM opening_batch_items WHERE batch_id = $1 ORDER BY side DESC, ordinal",
            vec![spec.batch_id.into()],
        ))
        .await?
    {
        items.push(StoredItem {
            side: row.try_get("", "side")?,
            ordinal: row.try_get("", "ordinal")?,
            reference: row.try_get("", "reference")?,
            header_id: row.try_get("", "header_id")?,
            open_item_id: row.try_get("", "open_item_id")?,
        });
    }

    // Nothing may have moved on any opening item: a payment, an allocation, a
    // write-off or a hold is undone first, by the command that made it.
    let mut in_use = Vec::new();
    for item in &items {
        let untouched = if item.side == "RECEIVABLE" {
            let open =
                receivables::rows::get_open_item_for_update(tx, &entity_id, &item.open_item_id)
                    .await
                    .map_err(|e| CommandError::dependency(format!("open_item:{}", e.reason())))?
                    .ok_or_else(|| CommandError::dependency("opening_open_item_missing"))?;
            open.lifecycle == receivables::types::OpenItemLifecycle::Open
                && open.open_amount == open.original_amount
                && open.allocated_total.is_zero()
        } else {
            let open = payables::rows::get_open_item_for_update(tx, &entity_id, &item.open_item_id)
                .await
                .map_err(|e| CommandError::dependency(format!("open_item:{}", e.reason())))?
                .ok_or_else(|| CommandError::dependency("opening_open_item_missing"))?;
            open.lifecycle == payables::types::OpenItemLifecycle::Open
                && open.open_amount == open.original_amount
                && open.allocated_total.is_zero()
        };
        if !untouched {
            in_use.push(item.reference.clone());
        }
    }
    if !in_use.is_empty() {
        in_use.truncate(10);
        return Err(CommandError::new(
            "FORBIDDEN",
            format!("opening_items_in_use:{}", in_use.join(",")),
            "undo the payments and allocations against these items first",
        ));
    }

    let mut ids = vec![business_id("OPENING_BATCH", spec.batch_id)];
    let mut effects = vec![effect(
        "OPENING_BATCH",
        "opening-batch:0".to_string(),
        book_id,
        spec.batch_id,
    )];
    for (position, item) in items.iter().enumerate() {
        let slot = format!("void:{}:{}", item.side.to_lowercase(), item.ordinal);
        let void_inv = child(inv, &slot);
        let header = doc_rows::get_header_for_update(tx, &entity_id, &item.header_id)
            .await?
            .ok_or_else(|| CommandError::dependency("opening_document_missing"))?;
        corrections::void_document(
            tx,
            ctx,
            &void_inv,
            &VoidSpec {
                header_id: item.header_id,
                expected_version: header.row_version,
                reason: spec.reason.clone(),
                accounting_date: date,
                book_id: Some(book_id),
                approval_id: None,
            },
            None,
        )
        .await?;
        // A voided invoice closes its own receivable; a voided bill's payable
        // is closed here, as every other caller of void does.
        if item.side == "PAYABLE" {
            payables::lifecycle::close(
                tx,
                ctx,
                &void_inv,
                &payables::types::CloseSpec {
                    open_item_id: item.open_item_id,
                    reason: spec.reason.clone(),
                },
            )
            .await
            .map_err(|e| CommandError::dependency(format!("payable_close:{}", e.reason())))?;
        }
        ids.push(business_id("COMMERCIAL_DOCUMENT", item.header_id));
        effects.push(effect(
            "COMMERCIAL_DOCUMENT",
            format!("document:{position}"),
            book_id,
            item.header_id,
        ));
    }

    let reversal_journal_id = match journal_id {
        Some(journal_id) => {
            let mirror = posting::load_journal_mirror(tx, &journal_id).await?;
            let (id, _) = posting::commit_journal(
                tx,
                inv,
                book_id,
                &date,
                &format!("Reversal of opening balances as of {as_of}"),
                mirror,
                "opening-reversal",
            )
            .await?;
            ids.push(business_id("BOOK_JOURNAL", id));
            effects.push(effect("BOOK_JOURNAL", "journal:0".to_string(), book_id, id));
            Some(id)
        }
        None => None,
    };

    let principal = ctx.principal();
    tx.execute(stmt(
        "UPDATE opening_batches \
         SET status = 'REVERSED', reversal_date = $2::date, reversal_journal_id = $3, \
             reversal_reason = $4, reversed_command_id = $5, reversed_by_kind = $6, \
             reversed_by_id = $7, reversed_at = NOW() \
         WHERE batch_id = $1",
        vec![
            spec.batch_id.into(),
            date.to_db_string().into(),
            reversal_journal_id.into(),
            spec.reason.clone().into(),
            inv.command_id.into(),
            principal.kind_str().into(),
            principal.id().into(),
        ],
    ))
    .await?;
    Ok((
        json!({
            "batch_id": spec.batch_id.to_string(),
            "status": "REVERSED",
            "reversal_date": date.to_db_string(),
            "reversal_journal_id": reversal_journal_id.map(|id| id.to_string()),
            "documents_voided": items.len(),
        }),
        ids,
        effects,
    ))
}

/// `setup.opening.reverse`: `journal:post`, plus `invoice:correct` when the
/// batch has open invoices and `bill:approve` when it has open bills, the
/// capabilities voiding those documents one by one takes.
pub async fn reverse(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: ReverseSpec,
) -> Result<Execution, CommandError> {
    require(ctx, cap::JOURNAL_POST)?;
    let reason = spec.reason.trim().to_string();
    if reason.is_empty() {
        return Err(CommandError::forbidden("reason_required"));
    }
    if reason.chars().count() > MAX_REASON {
        return Err(CommandError::forbidden("reason_too_long"));
    }
    let spec = ReverseSpec { reason, ..spec };
    // The batch's own date decides the posting scope, so it is read first; the
    // command reads the batch again under its lock.
    let entity_id = ctx.entity_id();
    let batch_id = spec.batch_id;
    let target = open_routing_target(registry, ctx.route())
        .await
        .map_err(|_| CommandError::dependency("tenant_routing_unavailable"))?;
    let head =
        with_tenant_connection::<Option<BatchHead>, CommandError, _>(registry, target, move |tx| {
            Box::pin(async move { Ok(batch_head(tx, entity_id, batch_id).await?) })
        })
        .await?
        .ok_or_else(|| CommandError::not_found("opening_batches", batch_id))?;
    require_for(
        ctx,
        head.has_receivables,
        head.has_payables,
        cap::INVOICE_CORRECT,
        cap::BILL_APPROVE,
    )?;
    let book_id = primary_book(ctx)?;
    let date = spec
        .accounting_date
        .unwrap_or_else(|| AccountingDate::from_naive(head.as_of_date));
    let mut env = envelope(
        ctx,
        OP_REVERSE,
        idempotency_key,
        json!({
            "batch_id": spec.batch_id.to_string(),
            "reason": spec.reason,
            "accounting_date": spec.accounting_date.map(AccountingDate::to_db_string),
        }),
        Some(CommandTarget {
            resource_kind: "opening_batches".to_string(),
            resource_id: spec.batch_id.to_string(),
            expected_version: None,
        }),
        Some(PostingScope {
            accounting_date: date,
            book_ids: vec![book_id],
        }),
    );
    env.book_id = Some(book_id);
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let (result, ids, effects) = write_reverse(tx, &inv, &spec, date).await?;
            Ok(uow::succeeded(result, ids, effects))
        })
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn date(raw: &str) -> NaiveDate {
        NaiveDate::parse_from_str(raw, "%Y-%m-%d").unwrap()
    }

    fn d(units: i64) -> Decimal {
        Decimal::from(units)
    }

    fn books(parties: &[Uuid]) -> Books {
        let account = |number: &str, name: &str| ChartAccount {
            id: Uuid::new_v4(),
            number: number.into(),
            name: name.into(),
            active: true,
        };
        Books {
            accounts: vec![
                account("1100", "Accounts receivable"),
                account("1200", "Bank"),
                account("2000", "Accounts payable"),
                account("3000", "Owner equity"),
                account("3900", CLEARING_NAME),
            ],
            receivable_control: Some("1100".into()),
            payable_control: Some("2000".into()),
            clearing: "3900".into(),
            known_parties: parties.iter().copied().collect(),
            period_open: Some(true),
        }
    }

    fn line(number: &str, debit: Decimal, credit: Decimal) -> BalanceLine {
        BalanceLine {
            account_number: number.into(),
            debit,
            credit,
        }
    }

    fn item(party: Uuid, reference: &str, amount: Decimal) -> OpenItem {
        OpenItem {
            party_id: party,
            reference: reference.into(),
            document_date: date("2026-03-01"),
            due_date: date("2026-03-31"),
            amount,
        }
    }

    #[test]
    fn a_balanced_batch_with_reconciled_items_has_no_problems() {
        let (customer, supplier) = (Uuid::new_v4(), Uuid::new_v4());
        let books = books(&[customer, supplier]);
        let input = OpeningInput {
            as_of_date: date("2026-04-01"),
            lines: vec![
                line("1100", d(700), d(0)),
                line("1200", d(500), d(0)),
                line("2000", d(0), d(300)),
                line("3000", d(0), d(900)),
            ],
            receivables: vec![
                item(customer, "INV-7", d(450)),
                item(customer, "INV-9", d(250)),
            ],
            payables: vec![item(supplier, "B-1", d(300))],
        };
        let checked = check(&input, &books);
        assert_eq!(checked.problems, Vec::<String>::new());
        assert_eq!(
            journal_lines(&input, &books),
            vec![
                JournalLine {
                    account_number: "1200".into(),
                    debit: d(500),
                    credit: d(0)
                },
                JournalLine {
                    account_number: "3000".into(),
                    debit: d(0),
                    credit: d(900)
                },
                JournalLine {
                    account_number: "3900".into(),
                    debit: d(400),
                    credit: d(0)
                },
            ]
        );
        let balances = resulting_balances(&input, &books);
        assert_eq!(balances.get("1100"), Some(&d(700)));
        assert_eq!(balances.get("2000"), Some(&d(-300)));
        assert_eq!(
            balances.get("3900"),
            None,
            "the opening account nets to zero"
        );
    }

    #[test]
    fn problems_are_said_in_words() {
        let customer = Uuid::new_v4();
        let books = books(&[customer]);
        let input = OpeningInput {
            as_of_date: date("2026-04-01"),
            lines: vec![
                line("1100", d(700), d(0)),
                line("1200", d(500), d(10)),
                line("9999", d(0), d(600)),
                line("1100", d(1), d(0)),
            ],
            receivables: vec![item(customer, "INV-7", d(450))],
            payables: vec![item(Uuid::new_v4(), "", d(0))],
        };
        let checked = check(&input, &books);
        assert_eq!(
            checked.problems,
            vec![
                "Line 2: enter a debit or a credit, not both.",
                "Line 3: account 9999 is not in your chart.",
                "Line 4: account 1100 is already on line 1.",
                "The trial balance is out by 101.0000: debits are 701.0000 and credits are \
                 600.0000.",
                "Open bill 1: its number is missing.",
                "Open bill 1: enter an amount above zero.",
                "Open bill 1: the supplier is not in your contacts.",
                "Open invoices add up to 450.0000, but Accounts receivable (1100) is 701.0000 in \
                 the trial balance.",
            ]
        );
    }

    #[test]
    fn the_opening_account_is_found_or_numbered() {
        let account = |number: &str, name: &str| ChartAccount {
            id: Uuid::new_v4(),
            number: number.into(),
            name: name.into(),
            active: true,
        };
        assert_eq!(clearing_number(&[]), "3900");
        assert_eq!(
            clearing_number(&[account("3900", "Retained earnings")]),
            "3901"
        );
        assert_eq!(
            clearing_number(&[
                account("3900", "Retained earnings"),
                account("3050", "opening balance equity")
            ]),
            "3050"
        );
    }
}
