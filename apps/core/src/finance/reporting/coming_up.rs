//! Coming up (AI-first surface, requirements 4.1 to 4.5): the dated things
//! ahead of a workspace, read from the books and never guessed by a model.
//!
//! Seven sources feed it, each a [`DeadlineSource`]:
//!
//! | Source | What it lists |
//! |---|---|
//! | [`ReceivablesDue`] | customer invoices still owed, by `ar_open_items.due_date` |
//! | [`PayablesDue`] | supplier bills still to pay, by `ap_open_items.due_date` |
//! | [`ApprovalsExpiring`] | approvals the caller may see, by `expires_at` |
//! | [`ProposalsExpiring`] | the caller's own chat and automatic-run proposals, by `expires_at` |
//! | [`PeriodEnd`] | the last day of the current open period of the primary book |
//! | [`ExpectedSupplierBill`] | a supplier who billed in each of the last three months and not yet this month |
//! | [`ExpectedBankStatement`] | an active bank account with no committed statement in 35 days |
//!
//! Tax filing deadlines belong to the filing calendar of phase 5e, which adds a
//! source to [`SOURCES`]; no statutory date is written here.
//!
//! Each source is a fetch (SQL, as few statements as the source needs) and a
//! pure function over the fetched rows, so the date logic is tested without a
//! database. Everything is dated in the workspace's own time zone (the entity
//! profile's `accounting_timezone`, UTC when it names no zone Postgres knows).
//! An item is listed when its date is at most `today + days`; one dated before
//! today is `overdue`. Output is ordered `(date, kind, id)` and is a function of
//! the books and the date alone.

use std::collections::BTreeMap;

use chrono::{DateTime, Datelike, Duration, NaiveDate, Utc};
use futures::future::BoxFuture;
use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DatabaseTransaction, DbBackend, Statement, Value as DbValue};
use serde::Serialize;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::db::DbRegistry;
use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::error::CommandError;
use crate::finance::workflow::needs_you::{self, Kind as NeedKind, Open, RecordRef};
use crate::render::format_money;

/// How far ahead Home looks by default (requirement 4.1).
pub const DEFAULT_DAYS: i64 = 14;
/// The furthest a caller may ask to look.
pub const MAX_DAYS: i64 = 90;
/// The most rows one source reads, oldest due first.
pub const SOURCE_CAP: i64 = 500;
/// A bank account with no committed statement for longer than this many days has
/// a statement expected (requirement 4.2(b)).
pub const STALE_STATEMENT_DAYS: i64 = 35;

pub const KIND_RECEIVABLE_DUE: &str = "receivable_due";
pub const KIND_PAYABLE_DUE: &str = "payable_due";
pub const KIND_APPROVAL_EXPIRING: &str = "approval_expiring";
pub const KIND_PROPOSAL_EXPIRING: &str = "proposal_expiring";
pub const KIND_PERIOD_END: &str = "period_end";
pub const KIND_EXPECTED_SUPPLIER_BILL: &str = "expected_supplier_bill";
pub const KIND_EXPECTED_BANK_STATEMENT: &str = "expected_bank_statement";

/// What an expected document offers: handing it to Copilot (requirement 4.2).
pub const OFFER_HAND_COPILOT_DOCUMENT: &str = "hand_copilot_document";

// ---------------------------------------------------------------------------
// The item and the window
// ---------------------------------------------------------------------------

/// One dated thing ahead.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ComingItem {
    /// `{kind}:{id}`, unique across kinds.
    pub key: String,
    pub kind: &'static str,
    /// The id of the underlying record (a party or bank account for an expected
    /// document).
    pub id: String,
    /// The workspace's local date it falls on.
    pub date: NaiveDate,
    /// Dated before today.
    pub overdue: bool,
    /// When, in words: "Overdue by 3 days", "Today", "In 5 days".
    pub when_words: String,
    pub title: String,
    /// Why it is here, in one sentence.
    pub why: String,
    /// A money string, never parsed; with its currency code.
    pub amount: Option<String>,
    pub currency: Option<String>,
    /// Where the record lives (the client maps the kind to a screen).
    pub open: Option<Open>,
    /// The record Copilot can be opened on.
    pub record: Option<RecordRef>,
    /// `hand_copilot_document` for an expected document.
    pub offer: Option<&'static str>,
}

/// What is looked at: the workspace's today and how far ahead.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Window {
    pub today: NaiveDate,
    pub days: i64,
}

impl Window {
    /// The last date inside the window.
    pub fn last(&self) -> NaiveDate {
        self.today + Duration::days(self.days)
    }

    /// Is `date` inside it? Anything overdue is.
    pub fn includes(&self, date: NaiveDate) -> bool {
        date <= self.last()
    }
}

fn plural(n: i64) -> String {
    format!("{n} day{}", if n == 1 { "" } else { "s" })
}

/// When `date` is, in words. `expected` is for a document the books await: it
/// reads "Expected 2 days ago" where a due date reads "Overdue by 2 days".
pub fn when_words(date: NaiveDate, today: NaiveDate, expected: bool) -> String {
    let days = (date - today).num_days();
    match (days, expected) {
        (0, false) => "Today".to_string(),
        (1, false) => "Tomorrow".to_string(),
        (d, false) if d > 1 => format!("In {}", plural(d)),
        (d, false) => format!("Overdue by {}", plural(-d)),
        (0, true) => "Expected today".to_string(),
        (d, true) if d > 0 => format!("Expected in {}", plural(d)),
        (d, true) => format!("Expected {} ago", plural(-d)),
    }
}

fn item(
    kind: &'static str,
    id: String,
    date: NaiveDate,
    window: &Window,
    expected: bool,
    title: String,
    why: String,
) -> ComingItem {
    ComingItem {
        key: format!("{kind}:{id}"),
        kind,
        id,
        date,
        overdue: date < window.today,
        when_words: when_words(date, window.today, expected),
        title,
        why,
        amount: None,
        currency: None,
        open: None,
        record: None,
        offer: None,
    }
}

fn open(href_kind: &str, id: Option<String>) -> Option<Open> {
    Some(Open {
        href_kind: href_kind.to_string(),
        id,
    })
}

fn record(kind: &str, id: String) -> Option<RecordRef> {
    Some(RecordRef {
        kind: kind.to_string(),
        id,
    })
}

/// The merged list: ordered `(date, kind, id)`, so the same books and date give
/// the same list.
pub fn assemble(mut items: Vec<ComingItem>) -> Vec<ComingItem> {
    items.sort_by(|a, b| (a.date, a.kind, &a.id).cmp(&(b.date, b.kind, &b.id)));
    items
}

// ---------------------------------------------------------------------------
// Open items due: receivables and payables (requirement 4.1)
// ---------------------------------------------------------------------------

/// An open customer invoice or supplier bill.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DueRow {
    pub open_item_id: Uuid,
    /// The commercial document (an invoice's id; a bill's own record is
    /// `bill_id`).
    pub header_id: Uuid,
    /// The registering bill, for a payable that one drove.
    pub bill_id: Option<Uuid>,
    pub party: String,
    pub number: String,
    pub currency: String,
    pub open_amount: Decimal,
    pub due_date: NaiveDate,
}

/// Customer invoices falling due or overdue.
pub fn receivables_due(rows: &[DueRow], window: &Window) -> Vec<ComingItem> {
    rows.iter()
        .filter(|r| window.includes(r.due_date))
        .map(|r| {
            let amount = format_money(&r.open_amount);
            let id = r.open_item_id.to_string();
            let mut out = item(
                KIND_RECEIVABLE_DUE,
                id,
                r.due_date,
                window,
                false,
                format!("Invoice {} to {}", r.number, r.party),
                format!(
                    "A customer invoice with {amount} {} still to be paid.",
                    r.currency
                ),
            );
            out.amount = Some(amount);
            out.currency = Some(r.currency.clone());
            out.open = open("invoice", Some(r.header_id.to_string()));
            out.record = record("invoice", r.header_id.to_string());
            out
        })
        .collect()
}

/// Supplier bills falling due or overdue.
pub fn payables_due(rows: &[DueRow], window: &Window) -> Vec<ComingItem> {
    rows.iter()
        .filter(|r| window.includes(r.due_date))
        .map(|r| {
            let amount = format_money(&r.open_amount);
            let mut out = item(
                KIND_PAYABLE_DUE,
                r.open_item_id.to_string(),
                r.due_date,
                window,
                false,
                format!("Bill {} from {}", r.number, r.party),
                format!(
                    "A supplier bill with {amount} {} still to be paid.",
                    r.currency
                ),
            );
            out.amount = Some(amount);
            out.currency = Some(r.currency.clone());
            if let Some(bill) = r.bill_id {
                out.open = open("bill", Some(bill.to_string()));
                out.record = record("bill", bill.to_string());
            }
            out
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Approvals and proposals about to expire
// ---------------------------------------------------------------------------

/// A row of Needs you that will lapse, dated in the workspace's local time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Expiring {
    pub kind: NeedKind,
    pub id: String,
    pub title: String,
    pub detail: Option<String>,
    pub expires_on: NaiveDate,
    pub amount: Option<String>,
    pub currency: Option<String>,
    pub open: Option<Open>,
    pub record: Option<RecordRef>,
}

fn expiring_items(
    rows: &[Expiring],
    window: &Window,
    keep: impl Fn(NeedKind) -> bool,
    kind: &'static str,
    why: &str,
) -> Vec<ComingItem> {
    rows.iter()
        .filter(|r| keep(r.kind) && window.includes(r.expires_on))
        .map(|r| {
            let mut out = item(
                kind,
                r.id.clone(),
                r.expires_on,
                window,
                false,
                r.detail.clone().unwrap_or_else(|| r.title.clone()),
                why.to_string(),
            );
            out.amount = r.amount.clone();
            out.currency = r.currency.clone();
            out.open = r.open.clone();
            out.record = r.record.clone();
            out
        })
        .collect()
}

/// Approvals that expire in the window unless someone decides them.
pub fn approvals_expiring(rows: &[Expiring], window: &Window) -> Vec<ComingItem> {
    expiring_items(
        rows,
        window,
        |kind| kind == NeedKind::Approval,
        KIND_APPROVAL_EXPIRING,
        "This approval lapses unless someone decides it.",
    )
}

/// The caller's own proposals (a chat's, an automatic run's) that lapse in the
/// window unless they decide them.
pub fn proposals_expiring(rows: &[Expiring], window: &Window) -> Vec<ComingItem> {
    expiring_items(
        rows,
        window,
        |kind| matches!(kind, NeedKind::ChatProposal | NeedKind::TriggerRun),
        KIND_PROPOSAL_EXPIRING,
        "Copilot's proposal lapses unless you decide it.",
    )
}

// ---------------------------------------------------------------------------
// Period end
// ---------------------------------------------------------------------------

/// An open fiscal period of the primary book. Periods are half-open, so
/// `end_date` is the first day after it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeriodRow {
    pub period_id: Uuid,
    pub name: String,
    pub start_date: NaiveDate,
    pub end_date: NaiveDate,
}

/// The last day of the open period that contains today, when it falls in the
/// window.
pub fn period_end(rows: &[PeriodRow], window: &Window) -> Vec<ComingItem> {
    rows.iter()
        .filter(|p| p.start_date <= window.today && window.today < p.end_date)
        .filter_map(|p| {
            let last_day = p.end_date.pred_opt()?;
            window.includes(last_day).then(|| {
                let mut out = item(
                    KIND_PERIOD_END,
                    p.period_id.to_string(),
                    last_day,
                    window,
                    false,
                    format!("{} ends", p.name),
                    format!(
                        "{} is open until its last day; close it once the books are reconciled.",
                        p.name
                    ),
                );
                out.open = open("period_close", None);
                out
            })
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Expected documents (requirement 4.2)
// ---------------------------------------------------------------------------

/// A bill registered with a supplier, as the books record it (any lifecycle).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BillRow {
    pub party_id: Uuid,
    pub party: String,
    pub vendor_invoice_date: NaiveDate,
    pub lifecycle: String,
}

/// The lifecycles of a bill that never counts as received: it was withdrawn or
/// was a duplicate of another.
const NOT_RECEIVED: [&str; 2] = ["CANCELLED", "DUPLICATE"];

fn month_index(date: NaiveDate) -> i32 {
    date.year() * 12 + date.month0() as i32
}

fn days_in_month(year: i32, month: u32) -> u32 {
    let (next_year, next_month) = if month == 12 {
        (year + 1, 1)
    } else {
        (year, month + 1)
    };
    NaiveDate::from_ymd_opt(next_year, next_month, 1)
        .and_then(|first| first.pred_opt())
        .map_or(28, |last| last.day())
}

/// The first day of the oldest month the expected-bill rule looks at: three
/// calendar months before today's.
pub fn bill_history_start(today: NaiveDate) -> NaiveDate {
    let index = month_index(today) - 3;
    NaiveDate::from_ymd_opt(index.div_euclid(12), index.rem_euclid(12) as u32 + 1, 1)
        .unwrap_or(today)
}

/// The last day of today's month: a bill dated later in the month already counts
/// as this month's.
pub fn bill_history_end(today: NaiveDate) -> NaiveDate {
    NaiveDate::from_ymd_opt(
        today.year(),
        today.month(),
        days_in_month(today.year(), today.month()),
    )
    .unwrap_or(today)
}

/// A supplier whose bill is expected: it has a registered bill (any lifecycle
/// but cancelled or duplicate) dated in each of the previous three calendar
/// months, none dated in the current month, and today's day of the month is past
/// the median of those three months' latest bill days. The item is dated on that
/// median day of the current month (always a real day: it is before today's), so
/// it reads as expected since then.
pub fn expected_supplier_bills(bills: &[BillRow], window: &Window) -> Vec<ComingItem> {
    let today = window.today;
    let current = month_index(today);
    #[derive(Default)]
    struct Supplier {
        name: String,
        latest_day: [Option<u32>; 3],
        this_month: bool,
    }
    let mut suppliers: BTreeMap<Uuid, Supplier> = BTreeMap::new();
    for bill in bills
        .iter()
        .filter(|b| !NOT_RECEIVED.contains(&b.lifecycle.as_str()))
    {
        let back = current - month_index(bill.vendor_invoice_date);
        let entry = suppliers.entry(bill.party_id).or_default();
        entry.name.clone_from(&bill.party);
        match back {
            0 => entry.this_month = true,
            1..=3 => {
                let slot = &mut entry.latest_day[(back - 1) as usize];
                let day = bill.vendor_invoice_date.day();
                *slot = Some(slot.map_or(day, |d| d.max(day)));
            }
            _ => {}
        }
    }
    suppliers
        .into_iter()
        .filter_map(|(party, s)| {
            if s.this_month {
                return None;
            }
            let mut days = [s.latest_day[0]?, s.latest_day[1]?, s.latest_day[2]?];
            days.sort_unstable();
            let median = days[1];
            if today.day() <= median {
                return None;
            }
            let date = NaiveDate::from_ymd_opt(today.year(), today.month(), median)?;
            let mut out = item(
                KIND_EXPECTED_SUPPLIER_BILL,
                party.to_string(),
                date,
                window,
                true,
                format!("A bill from {}", s.name),
                format!(
                    "{} sent a bill in each of the last three months and none has arrived this \
                     month.",
                    s.name
                ),
            );
            out.open = open("party", Some(party.to_string()));
            out.record = record("party", party.to_string());
            out.offer = Some(OFFER_HAND_COPILOT_DOCUMENT);
            Some(out)
        })
        .collect()
}

/// An active bank account and the workspace-local date of its latest committed
/// statement import, if any.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BankAccountRow {
    pub bank_account_id: Uuid,
    pub name: String,
    pub last_committed_on: Option<NaiveDate>,
}

/// An active bank account with no committed statement import within the last 35
/// days. Dated on the first day it counted as stale (today, for an account that
/// has never had one).
pub fn expected_bank_statements(rows: &[BankAccountRow], window: &Window) -> Vec<ComingItem> {
    let fresh_from = window.today - Duration::days(STALE_STATEMENT_DAYS);
    rows.iter()
        .filter(|a| a.last_committed_on.is_none_or(|on| on < fresh_from))
        .map(|a| {
            let (date, why) = match a.last_committed_on {
                Some(on) => (
                    on + Duration::days(STALE_STATEMENT_DAYS + 1),
                    format!(
                        "No bank statement has been added for {} in the last {STALE_STATEMENT_DAYS} \
                         days.",
                        a.name
                    ),
                ),
                None => (
                    window.today,
                    format!("No bank statement has been added for {} yet.", a.name),
                ),
            };
            let mut out = item(
                KIND_EXPECTED_BANK_STATEMENT,
                a.bank_account_id.to_string(),
                date,
                window,
                true,
                format!("A bank statement for {}", a.name),
                why,
            );
            out.open = open("bank_account", Some(a.bank_account_id.to_string()));
            out.offer = Some(OFFER_HAND_COPILOT_DOCUMENT);
            out
        })
        .collect()
}

// ---------------------------------------------------------------------------
// The sources
// ---------------------------------------------------------------------------

/// The workspace's clock: its time zone and what that makes today.
#[derive(Debug, Clone)]
pub struct Clock {
    pub timezone: String,
    pub today: NaiveDate,
    pub now: DateTime<Utc>,
}

/// What a source reads: the caller's transaction and context, the window, the
/// clock, and the caller's lapsing Needs-you rows (read once for the two expiry
/// sources).
pub struct Read<'a> {
    pub tx: &'a DatabaseTransaction,
    pub ctx: &'a ResolvedExecutionContext,
    pub clock: &'a Clock,
    pub window: Window,
    pub lapsing: &'a [Expiring],
}

/// One source of dated things ahead. Phase 5e's filing calendar is another.
pub trait DeadlineSource: Send + Sync {
    /// The kind of item it produces.
    fn key(&self) -> &'static str;
    fn items<'a>(
        &'a self,
        read: &'a Read<'a>,
    ) -> BoxFuture<'a, Result<Vec<ComingItem>, CommandError>>;
}

pub struct ReceivablesDue;
pub struct PayablesDue;
pub struct ApprovalsExpiring;
pub struct ProposalsExpiring;
pub struct PeriodEnd;
pub struct ExpectedSupplierBill;
pub struct ExpectedBankStatement;

/// Every source, in the order they are read. The merged list does not depend on
/// this order ([`assemble`] sorts it).
pub static SOURCES: &[&dyn DeadlineSource] = &[
    &ReceivablesDue,
    &PayablesDue,
    &ApprovalsExpiring,
    &ProposalsExpiring,
    &PeriodEnd,
    &ExpectedSupplierBill,
    &ExpectedBankStatement,
];

fn dependency(source: &str, e: impl std::fmt::Display) -> CommandError {
    CommandError::dependency(format!("coming_up:{source}:{e}"))
}

fn query(sql: &str, values: Vec<DbValue>) -> Statement {
    Statement::from_sql_and_values(DbBackend::Postgres, sql, values)
}

fn date_of(row: &sea_orm::QueryResult, column: &str) -> Result<NaiveDate, CommandError> {
    let text: String = row.try_get("", column)?;
    NaiveDate::parse_from_str(&text, "%Y-%m-%d").map_err(|e| dependency(column, e))
}

fn uuid_of(row: &sea_orm::QueryResult, column: &str) -> Result<Uuid, CommandError> {
    let text: String = row.try_get("", column)?;
    Uuid::parse_str(&text).map_err(|e| dependency(column, e))
}

fn due_row(row: &sea_orm::QueryResult) -> Result<DueRow, CommandError> {
    let amount: String = row.try_get("", "amount")?;
    let bill: Option<String> = row.try_get("", "bill_id")?;
    Ok(DueRow {
        open_item_id: uuid_of(row, "id")?,
        header_id: uuid_of(row, "header_id")?,
        bill_id: bill
            .map(|b| Uuid::parse_str(&b).map_err(|e| dependency("bill_id", e)))
            .transpose()?,
        party: row.try_get("", "party")?,
        number: row.try_get("", "number")?,
        currency: row.try_get("", "currency")?,
        open_amount: Decimal::from_str_exact(&amount).map_err(|e| dependency("amount", e))?,
        due_date: date_of(row, "due")?,
    })
}

/// Open items of one side (`ar_open_items` or `ap_open_items`) due by the end of
/// the window, oldest due first.
async fn open_items(
    read: &Read<'_>,
    table: &str,
    bill_column: &str,
) -> Result<Vec<DueRow>, CommandError> {
    let rows = read
        .tx
        .query_all(query(
            &format!(
                "SELECT i.open_item_id::text AS id, i.origin_header_id::text AS header_id, \
                        {bill_column} AS bill_id, p.display_name AS party, \
                        i.document_number AS number, i.currency::text AS currency, \
                        i.open_amount::text AS amount, i.due_date::text AS due \
                 FROM {table} i JOIN parties p ON p.party_id = i.party_id \
                 WHERE i.entity_id = $1::uuid AND i.lifecycle = 'OPEN' AND i.open_amount > 0 \
                   AND i.due_date <= $2::date \
                 ORDER BY i.due_date, i.open_item_id LIMIT $3"
            ),
            vec![
                read.ctx.entity_id().to_string().into(),
                read.window.last().to_string().into(),
                SOURCE_CAP.into(),
            ],
        ))
        .await?;
    rows.iter().map(due_row).collect()
}

impl DeadlineSource for ReceivablesDue {
    fn key(&self) -> &'static str {
        KIND_RECEIVABLE_DUE
    }
    fn items<'a>(
        &'a self,
        read: &'a Read<'a>,
    ) -> BoxFuture<'a, Result<Vec<ComingItem>, CommandError>> {
        Box::pin(async move {
            let rows = open_items(read, "ar_open_items", "NULL::text").await?;
            Ok(receivables_due(&rows, &read.window))
        })
    }
}

impl DeadlineSource for PayablesDue {
    fn key(&self) -> &'static str {
        KIND_PAYABLE_DUE
    }
    fn items<'a>(
        &'a self,
        read: &'a Read<'a>,
    ) -> BoxFuture<'a, Result<Vec<ComingItem>, CommandError>> {
        Box::pin(async move {
            let rows = open_items(read, "ap_open_items", "i.bill_id::text").await?;
            Ok(payables_due(&rows, &read.window))
        })
    }
}

impl DeadlineSource for ApprovalsExpiring {
    fn key(&self) -> &'static str {
        KIND_APPROVAL_EXPIRING
    }
    fn items<'a>(
        &'a self,
        read: &'a Read<'a>,
    ) -> BoxFuture<'a, Result<Vec<ComingItem>, CommandError>> {
        Box::pin(async move { Ok(approvals_expiring(read.lapsing, &read.window)) })
    }
}

impl DeadlineSource for ProposalsExpiring {
    fn key(&self) -> &'static str {
        KIND_PROPOSAL_EXPIRING
    }
    fn items<'a>(
        &'a self,
        read: &'a Read<'a>,
    ) -> BoxFuture<'a, Result<Vec<ComingItem>, CommandError>> {
        Box::pin(async move { Ok(proposals_expiring(read.lapsing, &read.window)) })
    }
}

impl DeadlineSource for PeriodEnd {
    fn key(&self) -> &'static str {
        KIND_PERIOD_END
    }
    fn items<'a>(
        &'a self,
        read: &'a Read<'a>,
    ) -> BoxFuture<'a, Result<Vec<ComingItem>, CommandError>> {
        Box::pin(async move {
            let rows = read
                .tx
                .query_all(query(
                    "SELECT p.id::text AS id, p.name AS name, p.start_date::text AS start_date, \
                            p.end_date::text AS end_date \
                     FROM fiscal_periods p JOIN books b ON b.id = p.book_id \
                     WHERE b.entity_id = $1::uuid AND b.kind = 'PRIMARY' \
                       AND b.lifecycle = 'ACTIVE' AND p.state = 'OPEN' \
                       AND p.start_date <= $2::date AND p.end_date > $2::date \
                     ORDER BY p.end_date, p.id",
                    vec![
                        read.ctx.entity_id().to_string().into(),
                        read.window.today.to_string().into(),
                    ],
                ))
                .await?;
            let periods = rows
                .iter()
                .map(|row| {
                    Ok(PeriodRow {
                        period_id: uuid_of(row, "id")?,
                        name: row.try_get("", "name")?,
                        start_date: date_of(row, "start_date")?,
                        end_date: date_of(row, "end_date")?,
                    })
                })
                .collect::<Result<Vec<_>, CommandError>>()?;
            Ok(period_end(&periods, &read.window))
        })
    }
}

impl DeadlineSource for ExpectedSupplierBill {
    fn key(&self) -> &'static str {
        KIND_EXPECTED_SUPPLIER_BILL
    }
    fn items<'a>(
        &'a self,
        read: &'a Read<'a>,
    ) -> BoxFuture<'a, Result<Vec<ComingItem>, CommandError>> {
        Box::pin(async move {
            let rows = read
                .tx
                .query_all(query(
                    "SELECT DISTINCT b.party_id::text AS party_id, p.display_name AS party, \
                            b.vendor_invoice_date::text AS on_date, b.lifecycle AS lifecycle \
                     FROM ap_bills b JOIN parties p ON p.party_id = b.party_id \
                     WHERE b.entity_id = $1::uuid AND b.vendor_invoice_date >= $2::date \
                       AND b.vendor_invoice_date <= $3::date",
                    vec![
                        read.ctx.entity_id().to_string().into(),
                        bill_history_start(read.window.today).to_string().into(),
                        bill_history_end(read.window.today).to_string().into(),
                    ],
                ))
                .await?;
            let bills = rows
                .iter()
                .map(|row| {
                    Ok(BillRow {
                        party_id: uuid_of(row, "party_id")?,
                        party: row.try_get("", "party")?,
                        vendor_invoice_date: date_of(row, "on_date")?,
                        lifecycle: row.try_get("", "lifecycle")?,
                    })
                })
                .collect::<Result<Vec<_>, CommandError>>()?;
            Ok(expected_supplier_bills(&bills, &read.window))
        })
    }
}

impl DeadlineSource for ExpectedBankStatement {
    fn key(&self) -> &'static str {
        KIND_EXPECTED_BANK_STATEMENT
    }
    fn items<'a>(
        &'a self,
        read: &'a Read<'a>,
    ) -> BoxFuture<'a, Result<Vec<ComingItem>, CommandError>> {
        Box::pin(async move {
            let rows = read
                .tx
                .query_all(query(
                    "SELECT a.bank_account_id::text AS id, a.display_name AS name, \
                            (SELECT (MAX(i.committed_at) AT TIME ZONE $2::text)::date::text \
                             FROM bank_imports i \
                             WHERE i.bank_account_id = a.bank_account_id \
                               AND i.status = 'COMMITTED') AS last_committed \
                     FROM bank_accounts a \
                     WHERE a.entity_id = $1::uuid AND a.status = 'ACTIVE' \
                     ORDER BY a.bank_account_id",
                    vec![
                        read.ctx.entity_id().to_string().into(),
                        read.clock.timezone.clone().into(),
                    ],
                ))
                .await?;
            let accounts = rows
                .iter()
                .map(|row| {
                    let last: Option<String> = row.try_get("", "last_committed")?;
                    Ok(BankAccountRow {
                        bank_account_id: uuid_of(row, "id")?,
                        name: row.try_get("", "name")?,
                        last_committed_on: last
                            .map(|d| {
                                NaiveDate::parse_from_str(&d, "%Y-%m-%d")
                                    .map_err(|e| dependency("last_committed", e))
                            })
                            .transpose()?,
                    })
                })
                .collect::<Result<Vec<_>, CommandError>>()?;
            Ok(expected_bank_statements(&accounts, &read.window))
        })
    }
}

// ---------------------------------------------------------------------------
// The read
// ---------------------------------------------------------------------------

/// The workspace's clock from its entity profile: the profile's
/// `accounting_timezone` when Postgres knows it, UTC otherwise, and what today
/// is there.
pub async fn clock(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
) -> Result<Clock, CommandError> {
    let row = tx
        .query_one(query(
            "WITH z AS (SELECT CASE WHEN EXISTS (SELECT 1 FROM pg_timezone_names n \
                                                  WHERE n.name = p.accounting_timezone) \
                                    THEN p.accounting_timezone ELSE 'UTC' END AS tz \
                        FROM legal_entity_profile p WHERE p.entity_id = $1::uuid) \
             SELECT tz, (NOW() AT TIME ZONE tz)::date::text AS today FROM z",
            vec![ctx.entity_id().to_string().into()],
        ))
        .await?;
    let now = Utc::now();
    Ok(match row {
        Some(row) => Clock {
            timezone: row.try_get("", "tz")?,
            today: date_of(&row, "today")?,
            now,
        },
        None => Clock {
            timezone: "UTC".to_string(),
            today: now.date_naive(),
            now,
        },
    })
}

/// The caller's lapsing Needs-you rows with their expiry dated in the clock's
/// time zone, one statement for all of them.
async fn lapsing(
    tx: &DatabaseTransaction,
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    clock: &Clock,
) -> Result<Vec<Expiring>, CommandError> {
    let items = needs_you::expiring_items(tx, registry, ctx, clock.now).await?;
    if items.is_empty() {
        return Ok(Vec::new());
    }
    let instants: Vec<DbValue> = items
        .iter()
        .filter_map(|i| i.expires_at)
        .map(|at| crate::render::format_utc_isoformat(at).into())
        .collect();
    let rows = tx
        .query_all(query(
            "SELECT (u.t AT TIME ZONE $2::text)::date::text AS d \
             FROM unnest($1::timestamptz[]) WITH ORDINALITY AS u(t, n) ORDER BY u.n",
            vec![
                DbValue::Array(
                    sea_orm::sea_query::ArrayType::String,
                    Some(Box::new(instants)),
                ),
                clock.timezone.clone().into(),
            ],
        ))
        .await?;
    let dates = rows
        .iter()
        .map(|row| date_of(row, "d"))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(items
        .into_iter()
        .filter(|i| i.expires_at.is_some())
        .zip(dates)
        .map(|(i, expires_on)| Expiring {
            kind: i.kind,
            id: i.id,
            title: i.title,
            detail: i.detail,
            expires_on,
            amount: i.amount,
            currency: i.currency,
            open: i.open,
            record: i.record,
        })
        .collect())
}

/// `reads/reporting/coming_up`: what is dated ahead, as of the workspace's
/// today. `{today, days, timezone, count, items}`. Needs `ledger:read`.
pub async fn coming_up(
    tx: &DatabaseTransaction,
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    days: i64,
) -> Result<Value, CommandError> {
    let clock = clock(tx, ctx).await?;
    coming_up_on(tx, registry, ctx, &clock, days).await
}

/// [`coming_up`] on a given clock, so a test can fix the date.
pub async fn coming_up_on(
    tx: &DatabaseTransaction,
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    clock: &Clock,
    days: i64,
) -> Result<Value, CommandError> {
    if !ctx.has_scope("ledger:read") {
        return Err(CommandError::forbidden("scope:ledger:read"));
    }
    let window = Window {
        today: clock.today,
        days: days.clamp(0, MAX_DAYS),
    };
    let lapsing = lapsing(tx, registry, ctx, clock).await?;
    let read = Read {
        tx,
        ctx,
        clock,
        window,
        lapsing: &lapsing,
    };
    let mut items = Vec::new();
    for source in SOURCES {
        items.extend(source.items(&read).await?);
    }
    let items = assemble(items);
    Ok(json!({
        "today": window.today.to_string(),
        "days": window.days,
        "timezone": clock.timezone,
        "count": items.len(),
        "items": items,
    }))
}

#[cfg(test)]
mod tests;
