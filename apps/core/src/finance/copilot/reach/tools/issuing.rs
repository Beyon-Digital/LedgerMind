//! `ar.issue_invoice` and `payables.post_bill`: the two steps that put a
//! document in the books, through `commercial.document.issue` and
//! `payables.bill.post`. Both are `Review::Always`.
//!
//! Neither weakens a domain check. A numbering series that asks for its own
//! approval cannot be satisfied by the gate's approval, so such an invoice is
//! not offered (a person issues it). A bill posts only when a different person
//! has already approved it through `payables.bill.decide`: the handler verifies
//! and consumes that approval itself, beside the gate's.
//!
//! The model names the record and, for an invoice, the invoice date. Amounts,
//! tax, lines, the party and the accounting date of a bill are the record's own:
//! staging runs the same tax check and calculator the issue runs, so the person
//! reads the figures that will post. Only documents on the main book in the
//! workspace's own currency are offered (a foreign one binds an exchange rate
//! the preview does not show).

use sea_orm::ConnectionTrait;
use serde_json::{json, Map, Value};
use uuid::Uuid;

use super::super::tool::{BoxFut, ReachError, ReachTool, Review, Source, ToolFacts, Undo};
use super::common;
use super::draft::tax_by_code;
use super::everyday::{
    base_currency, broken, closed_period, look, main_book, observe_version, party_name,
    period_open, short, statement, unread, Checked, SHOWN_LINES,
};
use super::submissions::{date, display_str, payload_id};
use crate::db::DbRegistry;
use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::error::CommandError;
use crate::finance::commands::uow::Execution;
use crate::finance::commercial::documents::calc::CalculatedDocument;
use crate::finance::commercial::documents::service::{self as docs, OP_ISSUE};
use crate::finance::commercial::documents::types::{
    DocumentHeader, DocumentKind, DocumentLine, DocumentStatus, IssueSpec,
};
use crate::finance::commercial::documents::{issue, issue_tax, rows as doc_rows, tax_registration};
use crate::finance::context::AccountingDate;
use crate::finance::copilot::act_gate::ObserveFn;
use crate::finance::copilot::readable::{
    undo_sentence, Accounts, Change, ReadableChange, Tax, TaxByCode,
};
use crate::finance::payables::rows as bill_rows;
use crate::finance::payables::service::{self as payables, OP_POST};
use crate::finance::payables::types::{BillLifecycle, PostSpec};
use crate::render::format_money;

const INVOICE_KEYS: &[&str] = &["invoice_id", "issue_date"];
const BILL_KEYS: &[&str] = &["bill_id"];
const HEADER_VERSION_SQL: &str = "SELECT row_version::bigint AS v FROM commercial_headers_v2 \
     WHERE header_id = $1::uuid FOR UPDATE";
const BILL_VERSION_SQL: &str =
    "SELECT event_seq::bigint AS v FROM ap_bills WHERE bill_id = $1::uuid FOR UPDATE";

const ISSUE_UNDO: Undo = Undo::Manual(
    "This cannot be undone: the invoice number is used for good. A person can void the invoice or issue a credit note.",
);
const POST_UNDO: Undo = Undo::Manual(
    "This cannot be undone: the bill goes into the books. A person can void it, which posts a reversing entry.",
);

/// What a person reads about a document's own figures and lines.
fn describe(
    display: &mut Map<String, Value>,
    lines: &[DocumentLine],
    calc: &CalculatedDocument,
) -> String {
    display.insert("net".into(), json!(format_money(&calc.net_total)));
    display.insert("tax".into(), json!(format_money(&calc.tax_total)));
    display.insert("tax_by_code".into(), tax_by_code(calc));
    display.insert("line_count".into(), json!(lines.len()));
    let shown: Vec<Value> = lines
        .iter()
        .zip(&calc.lines)
        .take(SHOWN_LINES)
        .map(|(line, computed)| {
            json!({
                "description": short(&line.description, 80),
                "quantity": line.quantity.normalize().to_string(),
                "total": format_money(&computed.gross),
            })
        })
        .collect();
    display.insert("lines".into(), Value::Array(shown));
    format_money(&calc.gross_total)
}

/// The tax effect from what `describe` recorded.
fn tax_effect(facts: &ToolFacts, none: &str) -> Tax {
    let by_code: Vec<TaxByCode> = facts
        .display
        .get("tax_by_code")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|r| {
            Some(TaxByCode {
                code: r.get("code")?.as_str()?.to_string(),
                rate: r.get("rate").and_then(Value::as_str).map(str::to_string),
                tax: r.get("tax")?.as_str()?.to_string(),
            })
        })
        .collect();
    match (
        display_str(facts, "net"),
        display_str(facts, "tax"),
        facts.amount.clone(),
    ) {
        (Some(net), Some(tax), Some(total)) if !by_code.is_empty() => Tax::Effect {
            net: net.to_string(),
            tax: tax.to_string(),
            total,
            by_code,
        },
        _ => Tax::None {
            reason: none.to_string(),
        },
    }
}

/// The record's own lines, as before-and-after rows (they are not Copilot's
/// words, so they do not go in the lines table that says so).
fn with_record_lines(mut change: ReadableChange, facts: &ToolFacts) -> ReadableChange {
    let lines = facts
        .display
        .get("lines")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    for (i, line) in lines.iter().enumerate() {
        change = change.with_change(Change {
            subject: format!("Line {}", i + 1),
            field: line["description"].as_str().unwrap_or_default().to_string(),
            before: None,
            after: Some(format!(
                "{} unit(s), {}",
                line["quantity"].as_str().unwrap_or_default(),
                line["total"].as_str().unwrap_or_default()
            )),
        });
    }
    let total = facts
        .display
        .get("line_count")
        .and_then(Value::as_u64)
        .unwrap_or(0) as usize;
    if total > lines.len() {
        change = change.with_change(Change {
            subject: "Other lines".to_string(),
            field: "Not listed".to_string(),
            before: None,
            after: Some(format!("{} more", total - lines.len())),
        });
    }
    change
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
// ar.issue_invoice
// ---------------------------------------------------------------------------

pub struct IssueInvoiceTool;

pub static AR_ISSUE_INVOICE: IssueInvoiceTool = IssueInvoiceTool;

struct InvoiceRead {
    header: DocumentHeader,
    customer: String,
    series_code: String,
    lines: Vec<DocumentLine>,
    calc: CalculatedDocument,
}

impl ReachTool for IssueInvoiceTool {
    fn name(&self) -> &'static str {
        "ar.issue_invoice"
    }
    fn op(&self) -> &'static str {
        OP_ISSUE
    }
    fn caps_all(&self) -> &'static [&'static str] {
        &["invoice:issue"]
    }
    fn review(&self) -> Review {
        Review::Always
    }
    fn fact_keys(&self) -> &'static [&'static str] {
        &["period_open"]
    }
    fn undo(&self) -> Undo {
        ISSUE_UNDO
    }
    fn compensator(&self) -> Option<&'static str> {
        None
    }
    fn groups(&self) -> &'static [&'static str] {
        &["everyday"]
    }
    fn description(&self) -> &'static str {
        "Issue a draft sales invoice on a date: it gets its number and posts to the books, and cannot be undone. Look up the draft's id first. Series that need their own approval are issued by a person."
    }
    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "invoice_id": {"type": "string", "description": "The draft invoice's id (header_id from the documents list; never invent one)."},
                "issue_date": {"type": "string", "description": "Invoice and accounting date, YYYY-MM-DD."}
            },
            "required": ["invoice_id", "issue_date"],
            "additionalProperties": false
        })
    }

    fn normalise(&self, raw: &Value) -> Result<Value, ReachError> {
        let o = common::object(raw, "the arguments")?;
        common::only_keys(o, INVOICE_KEYS, "the arguments")?;
        Ok(json!({
            "invoice_id": common::uuid(o, "invoice_id")?.to_string(),
            "issue_date": date(o, "issue_date")?,
        }))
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
            let header_id = payload_id(payload, "invoice_id")?;
            let on = payload["issue_date"]
                .as_str()
                .unwrap_or_default()
                .to_string();
            let date = AccountingDate::parse(&on)
                .map_err(|_| ReachError::Invalid("issue_date is not a date".into()))?;
            let owned = ctx.clone();
            let read: InvoiceRead = look(registry, ctx, move |tx| {
                Box::pin(async move {
                    let Some(header) = doc_rows::get_header(tx, &entity, &header_id)
                        .await
                        .map_err(broken)?
                    else {
                        return Ok(Err("that invoice does not exist".into()));
                    };
                    if header.kind != DocumentKind::Invoice {
                        return Ok(Err("only a sales invoice can be issued here".into()));
                    }
                    if header.status != DocumentStatus::Draft {
                        return Ok(Err(format!(
                            "that invoice is {} and not a draft",
                            header.status.as_str().to_lowercase()
                        )));
                    }
                    if header.book_id != Some(book) {
                        return Ok(Err(
                            "that invoice is not on the main book; a person issues it".into()
                        ));
                    }
                    if header.currency != base_currency(tx, entity).await? {
                        return Ok(Err(
                            "an invoice in another currency needs its exchange rate checked; a person issues it"
                                .into(),
                        ));
                    }
                    let series = match header.series_id {
                        Some(id) => doc_rows::get_series(tx, &entity, &id)
                            .await
                            .map_err(broken)?,
                        None => {
                            let lines = doc_rows::list_lines(tx, &header.header_id)
                                .await
                                .map_err(broken)?;
                            let registration = tax_registration::issuing(tx, &header, &lines)
                                .await
                                .map_err(broken)?;
                            doc_rows::resolve_active_series(tx, &entity, header.kind, registration)
                                .await
                                .ok()
                        }
                    };
                    let Some(series) = series.filter(|s| s.is_active && s.kind == header.kind)
                    else {
                        return Ok(Err(
                            "there is no single numbering series for this invoice; a person chooses one"
                                .into(),
                        ));
                    };
                    if series.requires_approval {
                        return Ok(Err(
                            "this numbering series needs its own approval, so a person issues the invoice from its screen"
                                .into(),
                        ));
                    }
                    let mut lines = doc_rows::list_lines(tx, &header.header_id)
                        .await
                        .map_err(broken)?;
                    if lines.is_empty() {
                        return Ok(Err("the invoice has no lines".into()));
                    }
                    match issue_tax::verify_for_issue(tx, &owned, &header, &lines, &date).await {
                        Ok(check) => check.apply(&mut lines),
                        Err(e) => {
                            return Ok(Err(format!(
                                "the tax on the draft needs a person to look at it first ({})",
                                e.reason()
                            )))
                        }
                    }
                    if !period_open(tx, book, &date.to_db_string()).await? {
                        return Ok(Err(closed_period(&date.to_db_string())));
                    }
                    let (calc, _) = issue::recalculate(tx, &lines, &header)
                        .await
                        .map_err(broken)?;
                    let customer = match header.party_id {
                        Some(id) => party_name(tx, entity, id).await?,
                        None => None,
                    };
                    let Some(customer) = customer else {
                        return Ok(Err("the invoice has no customer".into()));
                    };
                    Ok(Ok(InvoiceRead {
                        header,
                        customer,
                        series_code: series.code,
                        lines,
                        calc,
                    }))
                })
            })
            .await?;

            let mut display = Map::new();
            display.insert("customer".into(), json!(read.customer));
            display.insert("draft_ref".into(), json!(read.header.temporary_ref));
            display.insert("series".into(), json!(read.series_code));
            if let Some(due) = read.header.due_date {
                display.insert("due_date".into(), json!(due.to_db_string()));
            }
            let total = describe(&mut display, &read.lines, &read.calc);
            let mut extra = Map::new();
            extra.insert("period_open".into(), json!(true));
            Ok(ToolFacts {
                amount: Some(total),
                currency: Some(read.header.currency.clone()),
                extra,
                source: Some(Source {
                    kind: "COMMERCIAL_DOCUMENT".to_string(),
                    id: header_id.to_string(),
                    version: Some(read.header.row_version),
                }),
                display,
            })
        })
    }

    fn observe(&self, payload: &Value) -> Option<ObserveFn> {
        let id = payload.get("invoice_id")?.as_str()?.to_string();
        Some(observe_version(HEADER_VERSION_SQL, id))
    }

    fn exec<'a>(
        &'a self,
        registry: &'a DbRegistry,
        ctx: &'a ResolvedExecutionContext,
        idempotency_key: &'a str,
        payload: &'a Value,
    ) -> BoxFut<'a, Result<Execution, CommandError>> {
        Box::pin(async move {
            let invalid = || CommandError::forbidden("invoice_payload_invalid");
            let header_id = payload_id(payload, "invoice_id").map_err(|_| invalid())?;
            let date = AccountingDate::parse(payload["issue_date"].as_str().unwrap_or_default())
                .map_err(|_| invalid())?;
            let book = main_book(ctx).map_err(|_| invalid())?;
            let entity = ctx.entity_id();
            let version: i64 = look(registry, ctx, move |tx| {
                Box::pin(async move {
                    Ok(doc_rows::get_header(tx, &entity, &header_id)
                        .await
                        .map_err(broken)?
                        .map(|h| h.row_version)
                        .ok_or_else(|| "that invoice does not exist".to_string()))
                })
            })
            .await
            .map_err(unread)?;
            docs::issue_document(
                registry,
                ctx,
                idempotency_key,
                IssueSpec {
                    header_id,
                    expected_version: version,
                    series_id: None,
                    book_id: Some(book),
                    accounting_date: date,
                    issue_date: Some(date),
                    // The series needs none (staged and enforced by the
                    // service); the gate's approval is not a domain approval.
                    approval_id: None,
                    rate_version_id: None,
                },
            )
            .await
            .map_err(CommandError::from)
        })
    }

    fn readable(&self, payload: &Value, facts: &ToolFacts) -> ReadableChange {
        let customer = display_str(facts, "customer").unwrap_or("a customer");
        let draft = display_str(facts, "draft_ref").unwrap_or("draft");
        let subject = format!("Invoice {draft}");
        let mut change = ReadableChange::new(
            format!("Issue invoice {draft} to {customer}"),
            Accounts::None {
                reason: "Issuing posts the sale to the books: what the customer owes, the income and any tax."
                    .to_string(),
            },
            tax_effect(facts, "No tax is on this invoice."),
            undo_sentence(self.undo()),
        )
        .with_amount(facts.amount.clone(), facts.currency.clone())
        .with_change(row(
            &subject,
            "Status",
            Some("Draft"),
            "Issued and in the books",
        ));
        let series = display_str(facts, "series").unwrap_or_default();
        change = change.with_change(row(
            &subject,
            "Number",
            Some(draft),
            &format!("The next number of series {series}"),
        ));
        if let Some(date) = payload.get("issue_date").and_then(Value::as_str) {
            change = change.with_change(row(&subject, "Invoice date", None, date));
        }
        if let Some(due) = display_str(facts, "due_date") {
            change = change.with_change(row(&subject, "Due date", None, due));
        }
        with_record_lines(change, facts)
    }
}

// ---------------------------------------------------------------------------
// payables.post_bill
// ---------------------------------------------------------------------------

pub struct PostBillTool;

pub static PAYABLES_POST_BILL: PostBillTool = PostBillTool;

struct BillRead {
    header_id: Uuid,
    vendor: String,
    vendor_reference: String,
    invoice_date: String,
    planned: String,
    declared: String,
    currency: String,
    event_seq: i64,
    header_version: i64,
    lines: Vec<DocumentLine>,
    calc: CalculatedDocument,
}

impl ReachTool for PostBillTool {
    fn name(&self) -> &'static str {
        "payables.post_bill"
    }
    fn op(&self) -> &'static str {
        OP_POST
    }
    fn caps_all(&self) -> &'static [&'static str] {
        &["bill:post"]
    }
    fn review(&self) -> Review {
        Review::Always
    }
    fn fact_keys(&self) -> &'static [&'static str] {
        &["period_open"]
    }
    fn undo(&self) -> Undo {
        POST_UNDO
    }
    fn compensator(&self) -> Option<&'static str> {
        None
    }
    fn groups(&self) -> &'static [&'static str] {
        &["everyday"]
    }
    fn description(&self) -> &'static str {
        "Post a supplier bill that another person has already approved: it goes into the books as money you owe, and cannot be undone. Look up the bill's id first. Nothing is paid."
    }
    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "bill_id": {"type": "string", "description": "The approved bill's id (look it up first; never invent one)."}
            },
            "required": ["bill_id"],
            "additionalProperties": false
        })
    }

    fn normalise(&self, raw: &Value) -> Result<Value, ReachError> {
        let o = common::object(raw, "the arguments")?;
        common::only_keys(o, BILL_KEYS, "the arguments")?;
        Ok(json!({"bill_id": common::uuid(o, "bill_id")?.to_string()}))
    }

    fn facts<'a>(
        &'a self,
        registry: &'a DbRegistry,
        ctx: &'a ResolvedExecutionContext,
        payload: &'a Value,
    ) -> BoxFut<'a, Result<ToolFacts, ReachError>> {
        Box::pin(async move {
            let book = main_book(ctx)?;
            let bill_id = payload_id(payload, "bill_id")?;
            let read = read_bill(registry, ctx, book, bill_id).await?;
            let mut display = Map::new();
            display.insert("vendor".into(), json!(read.vendor));
            display.insert("vendor_reference".into(), json!(read.vendor_reference));
            display.insert("invoice_date".into(), json!(read.invoice_date));
            display.insert("accounting_date".into(), json!(read.planned));
            display.insert("declared".into(), json!(read.declared));
            let total = describe(&mut display, &read.lines, &read.calc);
            let mut extra = Map::new();
            extra.insert("period_open".into(), json!(true));
            Ok(ToolFacts {
                amount: Some(total),
                currency: Some(read.currency),
                extra,
                source: Some(Source {
                    kind: "AP_BILL".to_string(),
                    id: bill_id.to_string(),
                    version: Some(read.event_seq),
                }),
                display,
            })
        })
    }

    fn observe(&self, payload: &Value) -> Option<ObserveFn> {
        let id = payload.get("bill_id")?.as_str()?.to_string();
        Some(observe_version(BILL_VERSION_SQL, id))
    }

    fn exec<'a>(
        &'a self,
        registry: &'a DbRegistry,
        ctx: &'a ResolvedExecutionContext,
        idempotency_key: &'a str,
        payload: &'a Value,
    ) -> BoxFut<'a, Result<Execution, CommandError>> {
        Box::pin(async move {
            let invalid = || CommandError::forbidden("bill_payload_invalid");
            let bill_id = payload_id(payload, "bill_id").map_err(|_| invalid())?;
            let book = main_book(ctx).map_err(|_| invalid())?;
            let read = read_bill(registry, ctx, book, bill_id)
                .await
                .map_err(unread)?;
            payables::post_bill(
                registry,
                ctx,
                idempotency_key,
                PostSpec {
                    bill_id,
                    header_id: read.header_id,
                    expected_version: read.header_version,
                    accounting_date: AccountingDate::parse(&read.planned).map_err(|_| invalid())?,
                    book_id: book,
                },
            )
            .await
            .map_err(CommandError::from)
        })
    }

    fn readable(&self, _payload: &Value, facts: &ToolFacts) -> ReadableChange {
        let vendor = display_str(facts, "vendor").unwrap_or("a supplier");
        let reference = display_str(facts, "vendor_reference").unwrap_or("(no number)");
        let subject = format!("Bill {reference}");
        let mut change = ReadableChange::new(
            format!("Post bill {reference} from {vendor}"),
            Accounts::None {
                reason: "Posting writes the cost, any tax and what you owe the supplier into the books. Nothing is paid."
                    .to_string(),
            },
            tax_effect(facts, "No tax is on this bill."),
            undo_sentence(self.undo()),
        )
        .with_amount(facts.amount.clone(), facts.currency.clone())
        .with_change(row(
            &subject,
            "Status",
            Some("Approved, not posted"),
            "Posted: you owe the supplier",
        ));
        for (field, key) in [
            ("Supplier invoice date", "invoice_date"),
            ("Accounting date", "accounting_date"),
        ] {
            if let Some(value) = display_str(facts, key) {
                change = change.with_change(row(&subject, field, None, value));
            }
        }
        if let Some(declared) = display_str(facts, "declared") {
            if facts.amount.as_deref() != Some(declared) {
                change = change.with_change(row(
                    &subject,
                    "Total on the supplier's invoice",
                    None,
                    declared,
                ));
            }
        }
        with_record_lines(change, facts)
    }
}

/// The approved bill, its draft and the figures posting would produce, or why
/// it cannot be posted (the same refusals `payables.bill.post` makes).
async fn read_bill(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    book: Uuid,
    bill_id: Uuid,
) -> Result<BillRead, ReachError> {
    let entity = ctx.entity_id();
    let owned = ctx.clone();
    look(registry, ctx, move |tx| {
        Box::pin(async move {
            let refused = |why: &str| -> Result<Checked<BillRead>, _> { Ok(Err(why.to_string())) };
            let Some(bill) = bill_rows::get_bill(tx, &entity, &bill_id)
                .await
                .map_err(broken)?
            else {
                return refused("that bill does not exist");
            };
            if bill.lifecycle != BillLifecycle::Approved {
                return Ok(Err(format!(
                    "that bill is {}; only a bill another person has approved can be posted",
                    bill.lifecycle.as_str().to_lowercase()
                )));
            }
            if bill.book_id != Some(book) {
                return refused("that bill is not on the main book; a person posts it");
            }
            let (Some(approval_id), Some(planned)) =
                (bill.approval_id, bill.planned_accounting_date)
            else {
                return refused("that bill has no approval on record");
            };
            let live = tx
                .query_one(statement(
                    "SELECT 1 AS live FROM approvals WHERE approval_id = $1::uuid \
                     AND state::text = 'APPROVED' AND consumed_command_id IS NULL \
                     AND (expires_at IS NULL OR expires_at > NOW())",
                    vec![approval_id.to_string().into()],
                ))
                .await?;
            if live.is_none() {
                return refused("the bill's approval has lapsed; it needs to be submitted again");
            }
            if bill_rows::pending_match_for_bill(tx, &entity, &bill.bill_id)
                .await
                .map_err(broken)?
                .is_some()
            {
                return refused("the bill's purchase order match is waiting for a person");
            }
            let Some(header) = doc_rows::get_header(tx, &entity, &bill.header_id)
                .await
                .map_err(broken)?
                .filter(|h| h.status == DocumentStatus::Draft)
            else {
                return refused("the bill's document is no longer a draft");
            };
            if header.currency != base_currency(tx, entity).await? {
                return refused(
                    "a bill in another currency needs its exchange rate checked; a person posts it",
                );
            }
            let mut lines = doc_rows::list_lines(tx, &header.header_id)
                .await
                .map_err(broken)?;
            match issue_tax::verify_for_issue(
                tx,
                &owned,
                &header,
                &lines,
                &bill.vendor_invoice_date,
            )
            .await
            {
                Ok(check) => check.apply(&mut lines),
                Err(e) => {
                    return Ok(Err(format!(
                        "the tax on the bill needs a person to look at it first ({})",
                        e.reason()
                    )))
                }
            }
            if !period_open(tx, book, &planned.to_db_string()).await? {
                return Ok(Err(closed_period(&planned.to_db_string())));
            }
            let (calc, _) = issue::recalculate(tx, &lines, &header)
                .await
                .map_err(broken)?;
            let Some(vendor) = party_name(tx, entity, bill.party_id).await? else {
                return refused("the bill has no supplier");
            };
            Ok(Ok(BillRead {
                header_id: header.header_id,
                vendor,
                vendor_reference: bill.vendor_reference.clone(),
                invoice_date: bill.vendor_invoice_date.to_db_string(),
                planned: planned.to_db_string(),
                declared: format_money(&bill.declared_total),
                currency: header.currency.clone(),
                event_seq: bill.event_seq,
                header_version: header.row_version,
                lines,
                calc,
            }))
        })
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::finance::copilot::reach::gate::offered_reason;

    const ID: &str = "6f9619ff-8b86-d011-b42d-00c04fc964ff";

    fn facts(entries: &[(&str, Value)]) -> ToolFacts {
        ToolFacts {
            amount: Some("118.0000".into()),
            currency: Some("INR".into()),
            display: entries
                .iter()
                .map(|(k, v)| (k.to_string(), v.clone()))
                .collect(),
            ..ToolFacts::default()
        }
    }

    #[test]
    fn issuing_takes_only_the_draft_and_the_date() {
        let ok = AR_ISSUE_INVOICE
            .normalise(&json!({"invoice_id": ID.to_uppercase(), "issue_date": "2026-12-08"}))
            .unwrap();
        assert_eq!(ok, json!({"invoice_id": ID, "issue_date": "2026-12-08"}));
        assert_eq!(AR_ISSUE_INVOICE.normalise(&ok).unwrap(), ok);
        for (key, value) in [
            ("series_id", json!(ID)),
            ("approval_id", json!(ID)),
            ("rate_version_id", json!(ID)),
            ("book_id", json!(ID)),
            ("accounting_date", json!("2026-12-08")),
            ("document_number", json!("INV-1")),
            ("amount", json!("5")),
        ] {
            let mut bad = ok.clone();
            bad[key] = value;
            assert!(AR_ISSUE_INVOICE.normalise(&bad).is_err(), "{key}");
        }
        for date in ["2026-13-01", "08/12/2026", "", "1999-01-01"] {
            assert!(AR_ISSUE_INVOICE
                .normalise(&json!({"invoice_id": ID, "issue_date": date}))
                .is_err());
        }
        assert!(AR_ISSUE_INVOICE
            .normalise(&json!({"invoice_id": "INV-1", "issue_date": "2026-12-08"}))
            .is_err());
    }

    #[test]
    fn posting_a_bill_takes_only_the_bill() {
        let ok = PAYABLES_POST_BILL
            .normalise(&json!({"bill_id": ID}))
            .unwrap();
        assert_eq!(PAYABLES_POST_BILL.normalise(&ok).unwrap(), ok);
        for key in [
            "accounting_date",
            "approval_id",
            "header_id",
            "book_id",
            "expected_version",
            "beneficiary_id",
        ] {
            let mut bad = ok.clone();
            bad[key] = json!(ID);
            assert!(PAYABLES_POST_BILL.normalise(&bad).is_err(), "{key}");
        }
        assert!(PAYABLES_POST_BILL.normalise(&json!({})).is_err());
    }

    #[test]
    fn both_always_need_a_person_and_bind_the_records_version() {
        let tools: [&dyn ReachTool; 2] = [&AR_ISSUE_INVOICE, &PAYABLES_POST_BILL];
        for tool in tools {
            assert_eq!(tool.review(), Review::Always, "{}", tool.name());
            assert!(tool.amount_bearing(), "{}", tool.name());
            assert!(offered_reason(tool.op()).is_none(), "{}", tool.name());
            assert_eq!(tool.schema()["additionalProperties"], false);
        }
        assert!(AR_ISSUE_INVOICE
            .observe(&json!({"invoice_id": ID}))
            .is_some());
        assert!(PAYABLES_POST_BILL
            .observe(&json!({"bill_id": ID}))
            .is_some());
    }

    #[test]
    fn the_approver_reads_who_how_much_and_that_it_cannot_be_undone() {
        let read = AR_ISSUE_INVOICE.readable(
            &json!({"invoice_id": ID, "issue_date": "2026-12-08"}),
            &facts(&[
                ("customer", json!("Acme Corp")),
                ("draft_ref", json!("DRAFT-7")),
                ("series", json!("INV")),
                ("net", json!("100.0000")),
                ("tax", json!("18.0000")),
                (
                    "tax_by_code",
                    json!([{"code": "GST18", "rate": "18", "tax": "18.0000"}]),
                ),
                ("line_count", json!(12)),
                (
                    "lines",
                    json!([{"description": "Consulting", "quantity": "1", "total": "118.0000"}]),
                ),
            ]),
        );
        let text = serde_json::to_string(&read).unwrap();
        for expected in [
            "Issue invoice DRAFT-7 to Acme Corp",
            "118.0000",
            "18.0000",
            "next number of series INV",
            "2026-12-08",
            "Consulting",
            "11 more",
            "cannot be undone",
        ] {
            assert!(text.contains(expected), "{expected}: {text}");
        }
        assert!(!text.contains(ID));

        let read = PAYABLES_POST_BILL.readable(
            &json!({"bill_id": ID}),
            &facts(&[
                ("vendor", json!("Supply Co")),
                ("vendor_reference", json!("S-91")),
                ("declared", json!("120.0000")),
                ("accounting_date", json!("2026-12-01")),
            ]),
        );
        let text = serde_json::to_string(&read).unwrap();
        for expected in [
            "Post bill S-91 from Supply Co",
            "you owe the supplier",
            "120.0000",
            "Nothing is paid",
            "cannot be undone",
        ] {
            assert!(text.contains(expected), "{expected}: {text}");
        }
    }
}
