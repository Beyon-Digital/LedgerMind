//! `procurement.submit_order`, `procurement.submit_requisition` and
//! `sales.invoice_order`: the next step for a record one of the create tools
//! made.
//!
//! The two submit tools send an existing DRAFT purchase order
//! (`procurement.po.submit`) or purchase requisition
//! (`procurement.requisition.submit`) for approval. They only raise the approval
//! request: nothing is committed or reserved against a budget until a different
//! person decides it (the service binds `bill:approve` with the requester
//! barred from approving). A REJECTED record may be sent again, exactly as the
//! service allows.
//!
//! `sales.invoice_order` drafts one invoice for what a sales order has delivered
//! and not yet invoiced (`sales.order.invoice`). It is a draft only: no ledger
//! entry, no number, and a person issues it later. The model chooses nothing
//! about quantities (the service bills delivered less returned less what live
//! invoices already carry), accounts, tax, series or payment terms; it may only
//! state an optional due date and an optional memo. The amount a policy may cap
//! is the invoice's total before tax, computed with the domain's own line
//! arithmetic from the order lines and what is already invoiced.
//!
//! All three act on an existing record by id and bind its row version
//! (`Source` + `observe`), so an approval goes stale if the record moves between
//! what the person saw and the click. All three are `Review::Always` and
//! creation-only: a person's click is needed whatever the workspace policy says.

use chrono::NaiveDate;
use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DbBackend, Statement};
use serde_json::{json, Map, Value};
use uuid::Uuid;

use super::super::tool::{BoxFut, ReachError, ReachTool, Review, Source, ToolFacts, Undo};
use super::common;
use crate::db::DbRegistry;
use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::error::CommandError;
use crate::finance::commands::uow::Execution;
use crate::finance::context::{AccountingDate, CurrencyCode};
use crate::finance::copilot::act_gate::ObserveFn;
use crate::finance::copilot::grounding::resolver::read_tx;
use crate::finance::copilot::readable::{
    undo_sentence, Accounts, Change, ReadableChange, ReadableLine, Tax,
};
use crate::finance::procurement::service as procurement;
use crate::finance::procurement::types::{PoSubmitSpec, RequisitionSubmitSpec};
use crate::finance::sales::orders::line_amounts;
use crate::finance::sales::service as sales;
use crate::finance::sales::types::InvoiceFromOrderSpec;
use crate::finance::workflow::types::ObservedFacts;
use crate::render::format_money;

const MAX_MEMO: usize = 500;
/// Lines shown to the approver; the rest are counted, not listed.
const MAX_SHOWN_LINES: usize = 20;
const MIN_YEAR: i32 = 2000;
const MAX_YEAR: i32 = 2100;
const SOURCE_PO: &str = "PROC_PO";
const SOURCE_REQUISITION: &str = "PROC_REQUISITION";
const SOURCE_SALES_ORDER: &str = "SALES_ORDER";

fn invalid(msg: impl Into<String>) -> ReachError {
    ReachError::Invalid(msg.into())
}

fn unavailable() -> ReachError {
    ReachError::Dependency("temporarily unavailable".into())
}

/// The id a normalised payload carries under `key`.
fn id_of(payload: &Value, key: &str) -> String {
    payload
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

/// A decimal as the shortest exact text ("3.00000000" reads "3").
fn plain(raw: &str) -> String {
    Decimal::from_str_exact(raw.trim())
        .map(|d| d.normalize().to_string())
        .unwrap_or_else(|_| raw.to_string())
}

fn exact_money(raw: &str) -> Result<String, ReachError> {
    Decimal::from_str_exact(raw.trim())
        .map(|d| format_money(&d))
        .map_err(|_| unavailable())
}

fn change(subject: &str, field: &str, before: Option<&str>, after: impl Into<String>) -> Change {
    Change {
        subject: subject.to_string(),
        field: field.to_string(),
        before: before.map(str::to_string),
        after: Some(after.into()),
    }
}

/// Reads the bound record's version under a row lock in the write's own
/// transaction, so the version the approval binds is the one the service acts
/// on. `sql` selects one `row_version` column `FOR UPDATE`.
fn observe_row(sql: &'static str, id: String) -> Option<ObserveFn> {
    Some(std::sync::Arc::new(move |tx| {
        let id = id.clone();
        Box::pin(async move {
            let row = tx
                .query_one(Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    sql,
                    vec![id.into()],
                ))
                .await
                .map_err(CommandError::from)?;
            Ok(ObservedFacts {
                source_version: row.and_then(|r| r.try_get::<i64>("", "row_version").ok()),
                ..ObservedFacts::default()
            })
        })
    }))
}

// ---------------------------------------------------------------------------
// Shared: a draft purchase order or requisition
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Draft {
    Order,
    Requisition,
}

impl Draft {
    fn what(self) -> &'static str {
        match self {
            Draft::Order => "the purchase order",
            Draft::Requisition => "the requisition",
        }
    }

    fn source_kind(self) -> &'static str {
        match self {
            Draft::Order => SOURCE_PO,
            Draft::Requisition => SOURCE_REQUISITION,
        }
    }

    fn header_sql(self) -> &'static str {
        match self {
            Draft::Order => {
                "SELECT p.po_ref AS reference, NULL::text AS needed_by, NULL::text AS justification, \
                        v.display_name AS party, p.currency AS currency, \
                        p.committed_total::text AS total, p.lifecycle AS lifecycle, \
                        p.row_version AS version, \
                        to_char(p.created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD') AS created_on, \
                        (SELECT count(*) FROM proc_po_lines l WHERE l.po_id = p.po_id) AS line_count \
                 FROM proc_purchase_orders p \
                 LEFT JOIN parties v ON v.party_id = p.party_id AND v.entity_id = p.entity_id \
                 WHERE p.po_id = $1::uuid AND p.entity_id = $2::uuid"
            }
            Draft::Requisition => {
                "SELECT NULL::text AS reference, to_char(p.needed_by, 'YYYY-MM-DD') AS needed_by, \
                        left(p.justification, 500) AS justification, \
                        v.display_name AS party, p.currency AS currency, \
                        p.estimated_total::text AS total, p.lifecycle AS lifecycle, \
                        p.row_version AS version, \
                        to_char(p.created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD') AS created_on, \
                        (SELECT count(*) FROM proc_requisition_lines l \
                          WHERE l.requisition_id = p.requisition_id) AS line_count \
                 FROM proc_requisitions p \
                 LEFT JOIN parties v ON v.party_id = p.party_id AND v.entity_id = p.entity_id \
                 WHERE p.requisition_id = $1::uuid AND p.entity_id = $2::uuid"
            }
        }
    }

    fn lines_sql(self) -> &'static str {
        match self {
            Draft::Order => {
                "SELECT left(description, 120) AS description, ordered_qty::text AS quantity, \
                        unit_price::text AS unit_price \
                 FROM proc_po_lines WHERE po_id = $1::uuid AND entity_id = $2::uuid \
                 ORDER BY seq LIMIT 20"
            }
            Draft::Requisition => {
                "SELECT left(description, 120) AS description, quantity::text AS quantity, \
                        estimated_unit_price::text AS unit_price \
                 FROM proc_requisition_lines WHERE requisition_id = $1::uuid AND entity_id = $2::uuid \
                 ORDER BY seq LIMIT 20"
            }
        }
    }

    fn lock_sql(self) -> &'static str {
        match self {
            Draft::Order => {
                "SELECT row_version FROM proc_purchase_orders WHERE po_id = $1::uuid FOR UPDATE"
            }
            Draft::Requisition => {
                "SELECT row_version FROM proc_requisitions WHERE requisition_id = $1::uuid FOR UPDATE"
            }
        }
    }
}

/// What staging read for one draft record.
#[derive(Debug, Clone, PartialEq, Eq)]
struct DraftRow {
    reference: Option<String>,
    needed_by: Option<String>,
    justification: Option<String>,
    party: Option<String>,
    currency: String,
    total: String,
    lifecycle: String,
    version: i64,
    created_on: String,
    line_count: i64,
    lines: Vec<DraftLine>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct DraftLine {
    description: String,
    quantity: String,
    unit_price: String,
}

/// Only a DRAFT, or a REJECTED record being asked for again, can be sent for
/// approval (the service's own precondition).
fn check_submittable(what: &str, lifecycle: &str) -> Result<(), ReachError> {
    match lifecycle {
        "DRAFT" | "REJECTED" => Ok(()),
        "SUBMITTED" => Err(invalid(format!("{what} is already waiting for approval"))),
        "CANCELLED" => Err(invalid(format!("{what} was cancelled"))),
        "CONVERTED" => Err(invalid(format!(
            "{what} has already been turned into a purchase order"
        ))),
        other => Err(invalid(format!(
            "{what} is already {}",
            other.to_lowercase().replace('_', " ")
        ))),
    }
}

/// The facts for a draft record read at staging: the exact total a policy may
/// cap, the row version the approval binds, and what the approver reads.
fn draft_facts(kind: Draft, id: &str, row: &DraftRow) -> Result<ToolFacts, ReachError> {
    check_submittable(kind.what(), &row.lifecycle)?;
    let amount = exact_money(&row.total)?;
    let mut display = Map::new();
    if let Some(party) = &row.party {
        display.insert("vendor_name".into(), json!(party));
    }
    if let Some(reference) = &row.reference {
        display.insert("po_ref".into(), json!(reference));
    }
    if let Some(needed_by) = &row.needed_by {
        display.insert("needed_by".into(), json!(needed_by));
    }
    if let Some(justification) = &row.justification {
        if !justification.trim().is_empty() {
            display.insert("justification".into(), json!(justification));
        }
    }
    display.insert("created_on".into(), json!(row.created_on));
    display.insert(
        "status".into(),
        json!(if row.lifecycle == "REJECTED" {
            "Rejected"
        } else {
            "Draft"
        }),
    );
    display.insert("line_count".into(), json!(row.line_count));
    display.insert(
        "lines".into(),
        Value::Array(
            row.lines
                .iter()
                .map(|l| {
                    json!({
                        "description": l.description,
                        "quantity": plain(&l.quantity),
                        "unit_price": plain(&l.unit_price),
                    })
                })
                .collect(),
        ),
    );
    Ok(ToolFacts {
        amount: Some(amount),
        currency: Some(row.currency.trim().to_string()),
        extra: Map::new(),
        source: Some(Source {
            kind: kind.source_kind().to_string(),
            id: id.to_string(),
            version: Some(row.version),
        }),
        display,
    })
}

async fn read_draft(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    kind: Draft,
    id: &str,
) -> Result<DraftRow, ReachError> {
    let entity = ctx.entity_id();
    let id_for_read = id.to_string();
    let read = read_tx(registry, ctx, move |tx| {
        Box::pin(async move {
            let head = tx
                .query_one(Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    kind.header_sql(),
                    vec![id_for_read.clone().into(), entity.to_string().into()],
                ))
                .await?;
            match head {
                None => Ok(None),
                Some(r) => {
                    let lines = tx
                        .query_all(Statement::from_sql_and_values(
                            DbBackend::Postgres,
                            kind.lines_sql(),
                            vec![id_for_read.clone().into(), entity.to_string().into()],
                        ))
                        .await?
                        .iter()
                        .map(|l| DraftLine {
                            description: l.try_get::<String>("", "description").unwrap_or_default(),
                            quantity: l.try_get::<String>("", "quantity").unwrap_or_default(),
                            unit_price: l.try_get::<String>("", "unit_price").unwrap_or_default(),
                        })
                        .collect::<Vec<_>>();
                    Ok(Some(DraftRow {
                        reference: r.try_get::<Option<String>>("", "reference").ok().flatten(),
                        needed_by: r.try_get::<Option<String>>("", "needed_by").ok().flatten(),
                        justification: r
                            .try_get::<Option<String>>("", "justification")
                            .ok()
                            .flatten(),
                        party: r.try_get::<Option<String>>("", "party").ok().flatten(),
                        currency: r.try_get::<String>("", "currency").unwrap_or_default(),
                        total: r.try_get::<String>("", "total").unwrap_or_default(),
                        lifecycle: r.try_get::<String>("", "lifecycle").unwrap_or_default(),
                        version: r.try_get::<i64>("", "version").unwrap_or(-1),
                        created_on: r.try_get::<String>("", "created_on").unwrap_or_default(),
                        line_count: r.try_get::<i64>("", "line_count").unwrap_or(0),
                        lines,
                    }))
                }
            }
        })
    })
    .await;
    match read {
        Ok((Some(row), _)) => Ok(row),
        Ok((None, _)) => Err(invalid(match kind {
            Draft::Order => "the purchase order does not exist",
            Draft::Requisition => "the requisition does not exist",
        })),
        Err(e) => {
            tracing::warn!(error = %e, "orders flow tool facts read failed");
            Err(unavailable())
        }
    }
}

fn readable_lines(facts: &ToolFacts) -> Vec<ReadableLine> {
    facts
        .display
        .get("lines")
        .and_then(Value::as_array)
        .map(|lines| {
            lines
                .iter()
                .map(|l| ReadableLine {
                    description: l["description"].as_str().unwrap_or_default().to_string(),
                    quantity: l["quantity"].as_str().unwrap_or_default().to_string(),
                    unit_price: l["unit_price"].as_str().unwrap_or_default().to_string(),
                    discount_percent: l
                        .get("discount_percent")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    tax_code: None,
                })
                .collect()
        })
        .unwrap_or_default()
}

fn display_str<'a>(facts: &'a ToolFacts, key: &str) -> Option<&'a str> {
    facts.display.get(key).and_then(Value::as_str)
}

/// The change an approver reads for a submit: what is asked, and what is not yet
/// done.
fn submit_readable(
    subject: String,
    undo: String,
    ledger_reason: &str,
    outcome: &str,
    facts: &ToolFacts,
) -> ReadableChange {
    let before = display_str(facts, "status").unwrap_or("Draft");
    let mut readable = ReadableChange::new(
        subject.clone(),
        Accounts::None {
            reason: ledger_reason.to_string(),
        },
        Tax::None {
            reason: "No tax is recorded.".to_string(),
        },
        undo,
    )
    .with_amount(facts.amount.clone(), facts.currency.clone())
    .with_change(change(
        &subject,
        "Status",
        Some(before),
        "Waiting for a person to approve",
    ))
    .with_change(change(&subject, "Budget", None, outcome));
    if let Some(created) = display_str(facts, "created_on").filter(|c| !c.is_empty()) {
        readable = readable.with_change(change(&subject, "Created on", None, created));
    }
    if let Some(needed_by) = display_str(facts, "needed_by") {
        readable = readable.with_change(change(&subject, "Needed by", None, needed_by));
    }
    if let Some(count) = facts.display.get("line_count").and_then(Value::as_i64) {
        if count > MAX_SHOWN_LINES as i64 {
            readable = readable.with_change(change(
                &subject,
                "Lines",
                None,
                format!("{count} lines, the first {MAX_SHOWN_LINES} are shown"),
            ));
        }
    }
    readable = readable.with_lines(readable_lines(facts));
    if let Some(text) = display_str(facts, "justification") {
        readable = readable.with_model_text("Justification", text);
    }
    readable
}

// ---------------------------------------------------------------------------
// procurement.submit_order
// ---------------------------------------------------------------------------

pub struct SubmitOrderTool;

pub static PROCUREMENT_SUBMIT_ORDER: SubmitOrderTool = SubmitOrderTool;

impl ReachTool for SubmitOrderTool {
    fn name(&self) -> &'static str {
        "procurement.submit_order"
    }
    fn op(&self) -> &'static str {
        procurement::OP_PO_SUBMIT
    }
    fn caps_all(&self) -> &'static [&'static str] {
        &["bill:draft"]
    }
    fn review(&self) -> Review {
        Review::Always
    }
    fn amount_bearing(&self) -> bool {
        // The order total is the amount a policy may cap.
        true
    }
    fn undo(&self) -> Undo {
        // It only asks for approval; nothing is committed until a person decides.
        Undo::CreationOnly
    }
    fn compensator(&self) -> Option<&'static str> {
        None
    }
    fn groups(&self) -> &'static [&'static str] {
        &["procurement"]
    }
    fn description(&self) -> &'static str {
        "Send a DRAFT purchase order for approval. This only asks a person to approve it; the budget is committed only if they do. Give the order's id (look it up first)."
    }
    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "order_id": {"type": "string", "description": "The draft purchase order's id (look it up first; never invent one)."}
            },
            "required": ["order_id"],
            "additionalProperties": false
        })
    }

    fn normalise(&self, raw: &Value) -> Result<Value, ReachError> {
        let o = common::object(raw, "the arguments")?;
        common::only_keys(o, &["order_id"], "the arguments")?;
        let id = common::uuid(o, "order_id")?;
        Ok(json!({"order_id": id.to_string()}))
    }

    fn facts<'a>(
        &'a self,
        registry: &'a DbRegistry,
        ctx: &'a ResolvedExecutionContext,
        payload: &'a Value,
    ) -> BoxFut<'a, Result<ToolFacts, ReachError>> {
        Box::pin(async move {
            let id = id_of(payload, "order_id");
            let row = read_draft(registry, ctx, Draft::Order, &id).await?;
            draft_facts(Draft::Order, &id, &row)
        })
    }

    fn observe(&self, payload: &Value) -> Option<ObserveFn> {
        let id = payload.get("order_id")?.as_str()?.to_string();
        observe_row(Draft::Order.lock_sql(), id)
    }

    fn exec<'a>(
        &'a self,
        registry: &'a DbRegistry,
        ctx: &'a ResolvedExecutionContext,
        idempotency_key: &'a str,
        payload: &'a Value,
    ) -> BoxFut<'a, Result<Execution, CommandError>> {
        Box::pin(async move {
            let spec = order_spec_from(payload)
                .ok_or_else(|| CommandError::forbidden("order_submit_payload_invalid"))?;
            procurement::submit_po(registry, ctx, idempotency_key, spec)
                .await
                .map_err(CommandError::from)
        })
    }

    fn readable(&self, _payload: &Value, facts: &ToolFacts) -> ReadableChange {
        let vendor = display_str(facts, "vendor_name");
        let subject = match (display_str(facts, "po_ref"), vendor) {
            (Some(r), Some(v)) => format!("Send purchase order {r} to {v} for approval"),
            (Some(r), None) => format!("Send purchase order {r} for approval"),
            (None, Some(v)) => format!("Send purchase order to {v} for approval"),
            (None, None) => "Send a purchase order for approval".to_string(),
        };
        submit_readable(
            subject,
            undo_sentence(self.undo()),
            "No ledger entry is written. This only asks a person to approve the order.",
            "Nothing is committed unless a person approves it",
            facts,
        )
    }
}

/// The domain spec for a normalised payload.
fn order_spec_from(payload: &Value) -> Option<PoSubmitSpec> {
    Some(PoSubmitSpec {
        po_id: Uuid::parse_str(payload.get("order_id")?.as_str()?).ok()?,
    })
}

// ---------------------------------------------------------------------------
// procurement.submit_requisition
// ---------------------------------------------------------------------------

pub struct SubmitRequisitionTool;

pub static PROCUREMENT_SUBMIT_REQUISITION: SubmitRequisitionTool = SubmitRequisitionTool;

impl ReachTool for SubmitRequisitionTool {
    fn name(&self) -> &'static str {
        "procurement.submit_requisition"
    }
    fn op(&self) -> &'static str {
        procurement::OP_REQ_SUBMIT
    }
    fn caps_all(&self) -> &'static [&'static str] {
        &["bill:draft"]
    }
    fn review(&self) -> Review {
        Review::Always
    }
    fn amount_bearing(&self) -> bool {
        // The estimated total is the amount a policy may cap.
        true
    }
    fn undo(&self) -> Undo {
        // It only asks for approval; nothing is reserved until a person decides.
        Undo::CreationOnly
    }
    fn compensator(&self) -> Option<&'static str> {
        None
    }
    fn groups(&self) -> &'static [&'static str] {
        &["procurement"]
    }
    fn description(&self) -> &'static str {
        "Send a DRAFT purchase requisition for approval. This only asks a person to approve it; nothing is reserved unless they do. Give the requisition's id (look it up first)."
    }
    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "requisition_id": {"type": "string", "description": "The draft requisition's id (look it up first; never invent one)."}
            },
            "required": ["requisition_id"],
            "additionalProperties": false
        })
    }

    fn normalise(&self, raw: &Value) -> Result<Value, ReachError> {
        let o = common::object(raw, "the arguments")?;
        common::only_keys(o, &["requisition_id"], "the arguments")?;
        let id = common::uuid(o, "requisition_id")?;
        Ok(json!({"requisition_id": id.to_string()}))
    }

    fn facts<'a>(
        &'a self,
        registry: &'a DbRegistry,
        ctx: &'a ResolvedExecutionContext,
        payload: &'a Value,
    ) -> BoxFut<'a, Result<ToolFacts, ReachError>> {
        Box::pin(async move {
            let id = id_of(payload, "requisition_id");
            let row = read_draft(registry, ctx, Draft::Requisition, &id).await?;
            draft_facts(Draft::Requisition, &id, &row)
        })
    }

    fn observe(&self, payload: &Value) -> Option<ObserveFn> {
        let id = payload.get("requisition_id")?.as_str()?.to_string();
        observe_row(Draft::Requisition.lock_sql(), id)
    }

    fn exec<'a>(
        &'a self,
        registry: &'a DbRegistry,
        ctx: &'a ResolvedExecutionContext,
        idempotency_key: &'a str,
        payload: &'a Value,
    ) -> BoxFut<'a, Result<Execution, CommandError>> {
        Box::pin(async move {
            let spec = requisition_spec_from(payload)
                .ok_or_else(|| CommandError::forbidden("requisition_submit_payload_invalid"))?;
            procurement::submit_requisition(registry, ctx, idempotency_key, spec)
                .await
                .map_err(CommandError::from)
        })
    }

    fn readable(&self, _payload: &Value, facts: &ToolFacts) -> ReadableChange {
        let subject = match display_str(facts, "vendor_name") {
            Some(v) => format!("Send purchase requisition for approval (preferred vendor {v})"),
            None => "Send a purchase requisition for approval".to_string(),
        };
        submit_readable(
            subject,
            undo_sentence(self.undo()),
            "No ledger entry is written. A requisition is a request to spend, not an expense.",
            "Nothing is reserved unless a person approves it",
            facts,
        )
    }
}

/// The domain spec for a normalised payload.
fn requisition_spec_from(payload: &Value) -> Option<RequisitionSubmitSpec> {
    Some(RequisitionSubmitSpec {
        requisition_id: Uuid::parse_str(payload.get("requisition_id")?.as_str()?).ok()?,
    })
}

// ---------------------------------------------------------------------------
// sales.invoice_order
// ---------------------------------------------------------------------------

pub struct InvoiceOrderTool;

pub static SALES_INVOICE_ORDER: InvoiceOrderTool = InvoiceOrderTool;

const INVOICE_KEYS: &[&str] = &["order_id", "due_date", "memo"];

/// What staging read for one sales order.
#[derive(Debug, Clone, PartialEq, Eq)]
struct OrderRow {
    number: Option<String>,
    lifecycle: String,
    currency: String,
    version: i64,
    order_date: String,
    customer: Option<String>,
    lines: Vec<OrderLine>,
}

/// One order line with what is delivered, returned and already on live
/// (`DRAFT` or `ISSUED`) invoices. Decimals are kept as the database's text.
#[derive(Debug, Clone, PartialEq, Eq)]
struct OrderLine {
    description: String,
    delivered: String,
    returned: String,
    invoiced: String,
    unit_price: String,
    discount: String,
}

/// A line the invoice will carry.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Bill {
    description: String,
    quantity: Decimal,
    unit_price: Decimal,
    discount: Decimal,
}

fn dec(raw: &str) -> Result<Decimal, ReachError> {
    Decimal::from_str_exact(raw.trim()).map_err(|_| unavailable())
}

/// What can still be invoiced on a line: held by the customer (delivered less
/// returned) less what live invoices already bill. Never negative (the
/// service's own `invoicing::uninvoiced`).
fn to_bill(delivered: Decimal, returned: Decimal, invoiced: Decimal) -> Decimal {
    (delivered - returned - invoiced).max(Decimal::ZERO)
}

/// The invoice lines: one per order line with something to bill, in line order.
fn bill_lines(lines: &[OrderLine]) -> Result<Vec<Bill>, ReachError> {
    let mut out = Vec::new();
    for line in lines {
        let quantity = to_bill(
            dec(&line.delivered)?,
            dec(&line.returned)?,
            dec(&line.invoiced)?,
        );
        if quantity.is_zero() {
            continue;
        }
        out.push(Bill {
            description: line.description.clone(),
            quantity,
            unit_price: dec(&line.unit_price)?,
            discount: dec(&line.discount)?,
        });
    }
    Ok(out)
}

/// The invoice total before tax: each line's net amount by the domain's own
/// arithmetic, summed with checked addition.
fn invoice_total(currency: CurrencyCode, bill: &[Bill]) -> Result<Decimal, ReachError> {
    let cap =
        Decimal::from_str_exact("999999999999999999999999.9999").map_err(|_| unavailable())?;
    let mut total = Decimal::ZERO;
    for line in bill {
        let amounts = line_amounts(line.quantity, line.unit_price, line.discount, currency)
            .map_err(|e| invalid(format!("the order lines cannot be priced: {}", e.reason())))?;
        total = total
            .checked_add(amounts.net)
            .filter(|t| *t <= cap)
            .ok_or_else(|| invalid("the invoice total is too large"))?;
    }
    Ok(total)
}

/// A due date before the order date is never meant.
fn check_due_date(due: Option<&str>, order_date: &str) -> Result<(), ReachError> {
    let (Some(due), Ok(ordered)) = (due, NaiveDate::parse_from_str(order_date, "%Y-%m-%d")) else {
        return Ok(());
    };
    match NaiveDate::parse_from_str(due, "%Y-%m-%d") {
        Ok(d) if d < ordered => Err(invalid("the due date cannot be before the order date")),
        _ => Ok(()),
    }
}

/// The facts for an order read at staging: the invoice total about to be
/// drafted, the order's row version and what the approver reads. Refuses what
/// the service would refuse after the click.
fn invoice_facts(
    id: &str,
    row: &OrderRow,
    due_date: Option<&str>,
) -> Result<ToolFacts, ReachError> {
    if row.lifecycle == "DRAFT" {
        return Err(invalid(
            "the sales order has not been confirmed yet, so nothing has been delivered to invoice",
        ));
    }
    let bill = bill_lines(&row.lines)?;
    if bill.is_empty() {
        return Err(invalid(
            "nothing on this sales order is waiting to be invoiced: everything delivered is already on an invoice",
        ));
    }
    check_due_date(due_date, &row.order_date)?;
    let currency = row.currency.trim().to_string();
    let code = CurrencyCode::parse(&currency).map_err(|_| unavailable())?;
    let total = format_money(&invoice_total(code, &bill)?);
    let mut display = Map::new();
    if let Some(customer) = &row.customer {
        display.insert("customer_name".into(), json!(customer));
    }
    if let Some(number) = &row.number {
        display.insert("order_number".into(), json!(number));
    }
    display.insert("invoice_total".into(), json!(total));
    display.insert("line_count".into(), json!(bill.len()));
    display.insert(
        "lines".into(),
        Value::Array(
            bill.iter()
                .take(MAX_SHOWN_LINES)
                .map(|b| {
                    json!({
                        "description": b.description,
                        "quantity": b.quantity.normalize().to_string(),
                        "unit_price": b.unit_price.normalize().to_string(),
                        "discount_percent": b.discount.normalize().to_string(),
                    })
                })
                .collect(),
        ),
    );
    Ok(ToolFacts {
        amount: Some(total),
        currency: Some(currency),
        extra: Map::new(),
        source: Some(Source {
            kind: SOURCE_SALES_ORDER.to_string(),
            id: id.to_string(),
            version: Some(row.version),
        }),
        display,
    })
}

async fn read_order(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    id: &str,
) -> Result<OrderRow, ReachError> {
    let entity = ctx.entity_id();
    let id_for_read = id.to_string();
    let read = read_tx(registry, ctx, move |tx| {
        Box::pin(async move {
            let head = tx
                .query_one(Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    "SELECT o.order_number AS number, o.lifecycle AS lifecycle, \
                            o.currency AS currency, o.row_version AS version, \
                            o.order_date::text AS order_date, p.display_name AS customer \
                     FROM sales_orders o \
                     LEFT JOIN parties p ON p.party_id = o.party_id AND p.entity_id = o.entity_id \
                     WHERE o.sales_order_id = $1::uuid AND o.entity_id = $2::uuid",
                    vec![id_for_read.clone().into(), entity.to_string().into()],
                ))
                .await?;
            match head {
                None => Ok(None),
                Some(r) => {
                    let lines = tx
                        .query_all(Statement::from_sql_and_values(
                            DbBackend::Postgres,
                            "SELECT left(ol.description, 120) AS description, \
                                    ol.delivered_qty::text AS delivered, \
                                    ol.returned_qty::text AS returned, \
                                    ol.unit_price::text AS unit_price, \
                                    ol.discount_percent::text AS discount, \
                                    COALESCE((SELECT SUM(cl.quantity) \
                                              FROM commercial_lines_v2 cl \
                                              JOIN commercial_headers_v2 h ON h.header_id = cl.header_id \
                                              WHERE cl.entity_id = ol.entity_id \
                                                AND cl.source_line_ref = 'sales-line:' || ol.sales_line_id::text \
                                                AND h.document_kind = 'INVOICE' \
                                                AND h.status IN ('DRAFT', 'ISSUED')), 0)::text AS invoiced \
                             FROM sales_order_lines ol \
                             WHERE ol.sales_order_id = $1::uuid AND ol.entity_id = $2::uuid \
                             ORDER BY ol.seq",
                            vec![id_for_read.clone().into(), entity.to_string().into()],
                        ))
                        .await?
                        .iter()
                        .map(|l| OrderLine {
                            description: l
                                .try_get::<String>("", "description")
                                .unwrap_or_default(),
                            delivered: l.try_get::<String>("", "delivered").unwrap_or_default(),
                            returned: l.try_get::<String>("", "returned").unwrap_or_default(),
                            invoiced: l.try_get::<String>("", "invoiced").unwrap_or_default(),
                            unit_price: l.try_get::<String>("", "unit_price").unwrap_or_default(),
                            discount: l.try_get::<String>("", "discount").unwrap_or_default(),
                        })
                        .collect::<Vec<_>>();
                    Ok(Some(OrderRow {
                        number: r.try_get::<Option<String>>("", "number").ok().flatten(),
                        lifecycle: r.try_get::<String>("", "lifecycle").unwrap_or_default(),
                        currency: r.try_get::<String>("", "currency").unwrap_or_default(),
                        version: r.try_get::<i64>("", "version").unwrap_or(-1),
                        order_date: r.try_get::<String>("", "order_date").unwrap_or_default(),
                        customer: r.try_get::<Option<String>>("", "customer").ok().flatten(),
                        lines,
                    }))
                }
            }
        })
    })
    .await;
    match read {
        Ok((Some(row), _)) => Ok(row),
        Ok((None, _)) => Err(invalid("the sales order does not exist")),
        Err(e) => {
            tracing::warn!(error = %e, "invoice order facts read failed");
            Err(unavailable())
        }
    }
}

/// A strict ISO date in a sane year, canonicalised; `None` when absent.
fn due_date(o: &Map<String, Value>) -> Result<Option<String>, ReachError> {
    let raw = match o.get("due_date") {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::String(s)) => s.trim(),
        Some(_) => return Err(invalid("due_date must be a date")),
    };
    let parsed =
        AccountingDate::parse(raw).map_err(|_| invalid("due_date must be a date as YYYY-MM-DD"))?;
    let year = chrono::Datelike::year(&parsed.naive());
    if !(MIN_YEAR..=MAX_YEAR).contains(&year) {
        return Err(invalid("due_date is out of range"));
    }
    Ok(Some(parsed.to_db_string()))
}

impl ReachTool for InvoiceOrderTool {
    fn name(&self) -> &'static str {
        "sales.invoice_order"
    }
    fn op(&self) -> &'static str {
        sales::OP_ORDER_INVOICE
    }
    fn caps_all(&self) -> &'static [&'static str] {
        &["invoice:draft"]
    }
    fn review(&self) -> Review {
        Review::Always
    }
    fn amount_bearing(&self) -> bool {
        // The invoice total about to be drafted is the amount a policy may cap.
        true
    }
    fn undo(&self) -> Undo {
        // Only a draft is created; a person discards it from its screen.
        Undo::CreationOnly
    }
    fn compensator(&self) -> Option<&'static str> {
        None
    }
    fn groups(&self) -> &'static [&'static str] {
        &["sales"]
    }
    fn description(&self) -> &'static str {
        "Draft an invoice for what a confirmed sales order has delivered and not yet invoiced. Only a draft: nothing is posted and a person issues it later. Optional due date and memo."
    }
    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "order_id": {"type": "string", "description": "The sales order's id (look it up first; never invent one)."},
                "due_date": {"type": "string", "description": "Optional due date, YYYY-MM-DD."},
                "memo": {"type": "string", "maxLength": MAX_MEMO}
            },
            "required": ["order_id"],
            "additionalProperties": false
        })
    }

    fn normalise(&self, raw: &Value) -> Result<Value, ReachError> {
        let o = common::object(raw, "the arguments")?;
        common::only_keys(o, INVOICE_KEYS, "the arguments")?;
        let id = common::uuid(o, "order_id")?;
        let mut out = Map::new();
        out.insert("order_id".into(), json!(id.to_string()));
        if let Some(due) = due_date(o)? {
            out.insert("due_date".into(), json!(due));
        }
        if let Some(memo) = common::text(o, "memo", MAX_MEMO, false)? {
            if !memo.is_empty() {
                out.insert("memo".into(), json!(memo));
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
            let id = id_of(payload, "order_id");
            let row = read_order(registry, ctx, &id).await?;
            invoice_facts(&id, &row, payload.get("due_date").and_then(Value::as_str))
        })
    }

    fn observe(&self, payload: &Value) -> Option<ObserveFn> {
        let id = payload.get("order_id")?.as_str()?.to_string();
        observe_row(
            "SELECT row_version FROM sales_orders WHERE sales_order_id = $1::uuid FOR UPDATE",
            id,
        )
    }

    fn exec<'a>(
        &'a self,
        registry: &'a DbRegistry,
        ctx: &'a ResolvedExecutionContext,
        idempotency_key: &'a str,
        payload: &'a Value,
    ) -> BoxFut<'a, Result<Execution, CommandError>> {
        Box::pin(async move {
            let spec = invoice_spec_from(payload)
                .ok_or_else(|| CommandError::forbidden("invoice_order_payload_invalid"))?;
            sales::invoice_order(registry, ctx, idempotency_key, spec)
                .await
                .map_err(CommandError::from)
        })
    }

    fn readable(&self, payload: &Value, facts: &ToolFacts) -> ReadableChange {
        let customer = display_str(facts, "customer_name");
        let subject = match (display_str(facts, "order_number"), customer) {
            (Some(n), Some(c)) => format!("Draft an invoice for sales order {n} for {c}"),
            (Some(n), None) => format!("Draft an invoice for sales order {n}"),
            (None, Some(c)) => format!("Draft an invoice for a sales order for {c}"),
            (None, None) => "Draft an invoice for a sales order".to_string(),
        };
        let mut readable = ReadableChange::new(
            subject.clone(),
            Accounts::None {
                reason: "No ledger entry is written. The invoice is a draft and nothing posts until a person issues it."
                    .to_string(),
            },
            Tax::None {
                reason: "Tax is worked out on the draft from each item and the customer; it is not in the amount shown."
                    .to_string(),
            },
            undo_sentence(self.undo()),
        )
        .with_amount(facts.amount.clone(), facts.currency.clone())
        .with_change(change(
            &subject,
            "Invoice",
            None,
            "Draft, not issued; billed for what was delivered and is not yet invoiced",
        ));
        if let Some(due) = payload.get("due_date").and_then(Value::as_str) {
            readable = readable.with_change(change(&subject, "Due date", None, due));
        }
        if let Some(count) = facts.display.get("line_count").and_then(Value::as_i64) {
            if count > MAX_SHOWN_LINES as i64 {
                readable = readable.with_change(change(
                    &subject,
                    "Lines",
                    None,
                    format!("{count} lines, the first {MAX_SHOWN_LINES} are shown"),
                ));
            }
        }
        readable
            .with_lines(readable_lines(facts))
            .with_model_text("Memo", payload["memo"].as_str().unwrap_or_default())
    }
}

/// The domain spec for a normalised payload. Everything a model may not choose
/// (series, payment terms) is fixed here: the service takes the book's defaults
/// and the order's own prices, discounts and tax codes.
fn invoice_spec_from(payload: &Value) -> Option<InvoiceFromOrderSpec> {
    Some(InvoiceFromOrderSpec {
        sales_order_id: Uuid::parse_str(payload.get("order_id")?.as_str()?).ok()?,
        series_id: None,
        payment_terms_id: None,
        due_date: match payload.get("due_date") {
            None => None,
            Some(v) => Some(AccountingDate::parse(v.as_str()?).ok()?),
        },
        memo: payload
            .get("memo")
            .and_then(Value::as_str)
            .map(str::to_string),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "6F9619FF-8B86-D011-B42D-00C04FC964FF";

    fn d(s: &str) -> Decimal {
        Decimal::from_str_exact(s).unwrap()
    }

    fn all() -> [&'static dyn ReachTool; 3] {
        [
            &PROCUREMENT_SUBMIT_ORDER,
            &PROCUREMENT_SUBMIT_REQUISITION,
            &SALES_INVOICE_ORDER,
        ]
    }

    // -- declarations ------------------------------------------------------

    #[test]
    fn the_tools_declare_creation_only_always_reviewed_amount_bearing_writes() {
        for tool in all() {
            assert_eq!(tool.review(), Review::Always, "{}", tool.name());
            assert_eq!(tool.undo(), Undo::CreationOnly, "{}", tool.name());
            assert!(tool.compensator().is_none(), "{}", tool.name());
            assert!(tool.amount_bearing(), "{}", tool.name());
            assert!(tool.fact_keys().is_empty(), "{}", tool.name());
            assert!(tool.description().chars().count() <= 240, "{}", tool.name());
            let schema = tool.schema();
            assert_eq!(schema["type"], "object");
            assert_eq!(schema["additionalProperties"], json!(false));
            assert!(!tool.groups().contains(&"payables"));
        }
        assert_eq!(PROCUREMENT_SUBMIT_ORDER.name(), "procurement.submit_order");
        assert_eq!(PROCUREMENT_SUBMIT_ORDER.op(), "procurement.po.submit");
        assert_eq!(PROCUREMENT_SUBMIT_ORDER.groups(), &["procurement"]);
        assert_eq!(PROCUREMENT_SUBMIT_ORDER.caps_all(), &["bill:draft"]);
        assert_eq!(
            PROCUREMENT_SUBMIT_REQUISITION.name(),
            "procurement.submit_requisition"
        );
        assert_eq!(
            PROCUREMENT_SUBMIT_REQUISITION.op(),
            "procurement.requisition.submit"
        );
        assert_eq!(PROCUREMENT_SUBMIT_REQUISITION.groups(), &["procurement"]);
        assert_eq!(PROCUREMENT_SUBMIT_REQUISITION.caps_all(), &["bill:draft"]);
        assert_eq!(SALES_INVOICE_ORDER.name(), "sales.invoice_order");
        assert_eq!(SALES_INVOICE_ORDER.op(), "sales.order.invoice");
        assert_eq!(SALES_INVOICE_ORDER.groups(), &["sales"]);
        assert_eq!(SALES_INVOICE_ORDER.caps_all(), &["invoice:draft"]);
    }

    #[test]
    fn the_schemas_expose_only_what_a_person_would_choose() {
        let order = PROCUREMENT_SUBMIT_ORDER.schema();
        assert_eq!(order["properties"].as_object().unwrap().len(), 1);
        assert_eq!(order["required"], json!(["order_id"]));
        let req = PROCUREMENT_SUBMIT_REQUISITION.schema();
        assert_eq!(req["properties"].as_object().unwrap().len(), 1);
        assert_eq!(req["required"], json!(["requisition_id"]));
        let invoice = SALES_INVOICE_ORDER.schema();
        let mut keys: Vec<_> = invoice["properties"]
            .as_object()
            .unwrap()
            .keys()
            .cloned()
            .collect();
        keys.sort();
        assert_eq!(keys, ["due_date", "memo", "order_id"]);
        assert_eq!(invoice["required"], json!(["order_id"]));
    }

    // -- normalise: canonical and idempotent -------------------------------

    #[test]
    fn the_submit_payloads_are_canonical_and_normalise_to_themselves() {
        let n = PROCUREMENT_SUBMIT_ORDER
            .normalise(&json!({"order_id": format!("  {ID}  ")}))
            .unwrap();
        assert_eq!(n, json!({"order_id": ID.to_ascii_lowercase()}));
        assert_eq!(PROCUREMENT_SUBMIT_ORDER.normalise(&n).unwrap(), n);

        let n = PROCUREMENT_SUBMIT_REQUISITION
            .normalise(&json!({"requisition_id": ID}))
            .unwrap();
        assert_eq!(n, json!({"requisition_id": ID.to_ascii_lowercase()}));
        assert_eq!(PROCUREMENT_SUBMIT_REQUISITION.normalise(&n).unwrap(), n);
    }

    #[test]
    fn the_invoice_payload_is_canonical_and_normalises_to_itself() {
        let plain = SALES_INVOICE_ORDER
            .normalise(&json!({"order_id": ID}))
            .unwrap();
        assert_eq!(plain, json!({"order_id": ID.to_ascii_lowercase()}));
        assert_eq!(SALES_INVOICE_ORDER.normalise(&plain).unwrap(), plain);

        let full = SALES_INVOICE_ORDER
            .normalise(&json!({
                "order_id": ID,
                "due_date": " 2027-1-5 ",
                "memo": "  November delivery  "
            }))
            .unwrap();
        assert_eq!(full["due_date"], "2027-01-05");
        assert_eq!(full["memo"], "November delivery");
        assert_eq!(SALES_INVOICE_ORDER.normalise(&full).unwrap(), full);

        // Null and blank optional values are left out, not stored.
        let blank = SALES_INVOICE_ORDER
            .normalise(&json!({"order_id": ID, "due_date": null, "memo": "   "}))
            .unwrap();
        assert_eq!(blank, plain);
    }

    // -- normalise: refusals -----------------------------------------------

    #[test]
    fn what_a_model_may_not_choose_is_refused() {
        for key in [
            "series_id",
            "payment_terms_id",
            "book_id",
            "account_id",
            "tax_code",
            "tax_mode",
            "status",
            "lifecycle",
            "document_date",
            "issue_date",
            "quantity",
            "lines",
            "party_id",
            "currency",
            "amount",
            "total",
            "committed_total",
            "estimated_total",
            "budget_id",
            "approval_id",
            "approver_id",
            "approver",
            "requester_id",
            "request_nonce",
            "expected_version",
            "po_id",
            "sales_order_id",
            "idempotency_key",
        ] {
            let with = |mut base: Value| {
                base[key] = json!("x");
                base
            };
            assert!(
                PROCUREMENT_SUBMIT_ORDER
                    .normalise(&with(json!({"order_id": ID})))
                    .is_err(),
                "submit_order accepted {key}"
            );
            assert!(
                PROCUREMENT_SUBMIT_REQUISITION
                    .normalise(&with(json!({"requisition_id": ID})))
                    .is_err(),
                "submit_requisition accepted {key}"
            );
            assert!(
                SALES_INVOICE_ORDER
                    .normalise(&with(json!({"order_id": ID})))
                    .is_err(),
                "invoice_order accepted {key}"
            );
        }
        // The other tool's id key is not this tool's.
        assert!(PROCUREMENT_SUBMIT_ORDER
            .normalise(&json!({"requisition_id": ID}))
            .is_err());
        assert!(PROCUREMENT_SUBMIT_REQUISITION
            .normalise(&json!({"order_id": ID}))
            .is_err());
    }

    #[test]
    fn a_missing_or_bad_id_is_refused() {
        for bad in [
            json!({}),
            json!({"order_id": null}),
            json!({"order_id": ""}),
            json!({"order_id": "not-an-id"}),
            json!({"order_id": 7}),
            json!({"order_id": 1.5}),
            json!("nope"),
            json!([]),
            Value::Null,
        ] {
            assert!(PROCUREMENT_SUBMIT_ORDER.normalise(&bad).is_err(), "{bad}");
            assert!(SALES_INVOICE_ORDER.normalise(&bad).is_err(), "{bad}");
        }
        assert!(PROCUREMENT_SUBMIT_REQUISITION
            .normalise(&json!({"requisition_id": "x"}))
            .is_err());
        assert!(PROCUREMENT_SUBMIT_REQUISITION
            .normalise(&json!({}))
            .is_err());
    }

    #[test]
    fn the_invoice_due_date_and_memo_are_checked() {
        let with = |key: &str, value: Value| {
            let mut args = json!({"order_id": ID});
            args[key] = value;
            args
        };
        for bad in [
            with("due_date", json!("05/01/2027")),
            with("due_date", json!("2027-02-30")),
            with("due_date", json!("2027-13-01")),
            with("due_date", json!("soon")),
            with("due_date", json!("1999-12-31")),
            with("due_date", json!("2101-01-01")),
            with("due_date", json!(20270105)),
            with("due_date", json!(1.5)),
            with("due_date", json!("")),
            with("memo", json!(1.5)),
            with("memo", json!(7)),
            with("memo", json!("bad\u{0007}")),
            with("memo", json!("bad\u{202E}text")),
            with("memo", json!("x".repeat(MAX_MEMO + 1))),
        ] {
            assert!(SALES_INVOICE_ORDER.normalise(&bad).is_err(), "{bad}");
        }
        assert!(SALES_INVOICE_ORDER
            .normalise(&with("memo", json!("x".repeat(MAX_MEMO))))
            .is_ok());
        assert_eq!(
            SALES_INVOICE_ORDER
                .normalise(&with("due_date", json!("2027-12-31")))
                .unwrap()["due_date"],
            "2027-12-31"
        );
    }

    // -- the specs pin everything the model cannot choose -------------------

    #[test]
    fn the_domain_specs_pin_everything_the_model_cannot_choose() {
        let order = PROCUREMENT_SUBMIT_ORDER
            .normalise(&json!({"order_id": ID}))
            .unwrap();
        assert_eq!(
            order_spec_from(&order).unwrap().po_id,
            Uuid::parse_str(ID).unwrap()
        );
        let req = PROCUREMENT_SUBMIT_REQUISITION
            .normalise(&json!({"requisition_id": ID}))
            .unwrap();
        assert_eq!(
            requisition_spec_from(&req).unwrap().requisition_id,
            Uuid::parse_str(ID).unwrap()
        );

        let plain = invoice_spec_from(
            &SALES_INVOICE_ORDER
                .normalise(&json!({"order_id": ID}))
                .unwrap(),
        )
        .unwrap();
        assert_eq!(plain.sales_order_id, Uuid::parse_str(ID).unwrap());
        assert!(plain.series_id.is_none() && plain.payment_terms_id.is_none());
        assert!(plain.due_date.is_none() && plain.memo.is_none());

        let full = invoice_spec_from(
            &SALES_INVOICE_ORDER
                .normalise(&json!({"order_id": ID, "due_date": "2027-01-05", "memo": " Nov "}))
                .unwrap(),
        )
        .unwrap();
        assert_eq!(full.due_date.unwrap().naive().to_string(), "2027-01-05");
        assert_eq!(full.memo.as_deref(), Some("Nov"));
        assert!(full.series_id.is_none() && full.payment_terms_id.is_none());
    }

    #[test]
    fn a_spec_is_never_built_from_a_payload_that_was_not_normalised() {
        assert!(order_spec_from(&json!({})).is_none());
        assert!(order_spec_from(&json!({"order_id": "x"})).is_none());
        assert!(requisition_spec_from(&json!({"requisition_id": 3})).is_none());
        assert!(invoice_spec_from(&json!({})).is_none());
        assert!(invoice_spec_from(&json!({"order_id": ID, "due_date": "soon"})).is_none());
        assert!(invoice_spec_from(&json!({"order_id": ID, "due_date": 5})).is_none());
    }

    #[test]
    fn every_tool_binds_the_version_of_the_record_it_acts_on() {
        let order = json!({"order_id": ID.to_ascii_lowercase()});
        assert!(PROCUREMENT_SUBMIT_ORDER.observe(&order).is_some());
        assert!(SALES_INVOICE_ORDER.observe(&order).is_some());
        assert!(PROCUREMENT_SUBMIT_REQUISITION
            .observe(&json!({"requisition_id": ID.to_ascii_lowercase()}))
            .is_some());
        assert!(PROCUREMENT_SUBMIT_ORDER.observe(&json!({})).is_none());
        assert!(PROCUREMENT_SUBMIT_REQUISITION.observe(&json!({})).is_none());
        assert!(SALES_INVOICE_ORDER.observe(&json!({})).is_none());
    }

    // -- lifecycle preconditions --------------------------------------------

    #[test]
    fn only_a_draft_or_rejected_record_can_be_sent_for_approval() {
        assert!(check_submittable("the purchase order", "DRAFT").is_ok());
        assert!(check_submittable("the purchase order", "REJECTED").is_ok());
        for state in [
            "SUBMITTED",
            "APPROVED",
            "CANCELLED",
            "CONVERTED",
            "PARTIALLY_RECEIVED",
            "RECEIVED",
            "CLOSED",
            "",
        ] {
            assert!(
                check_submittable("the purchase order", state).is_err(),
                "{state}"
            );
        }
        assert_eq!(
            check_submittable("the requisition", "SUBMITTED")
                .unwrap_err()
                .to_string(),
            "the requisition is already waiting for approval"
        );
        assert_eq!(
            check_submittable("the purchase order", "PARTIALLY_RECEIVED")
                .unwrap_err()
                .to_string(),
            "the purchase order is already partially received"
        );
    }

    fn po_row() -> DraftRow {
        DraftRow {
            reference: Some("PO-7".to_string()),
            needed_by: None,
            justification: None,
            party: Some("Acme Supplies".to_string()),
            currency: "INR".to_string(),
            total: "7901.5000".to_string(),
            lifecycle: "DRAFT".to_string(),
            version: 3,
            created_on: "2026-11-20".to_string(),
            line_count: 2,
            lines: vec![
                DraftLine {
                    description: "Office chair".to_string(),
                    quantity: "3.00000000".to_string(),
                    unit_price: "2500.50000000".to_string(),
                },
                DraftLine {
                    description: "Installation".to_string(),
                    quantity: "1.00000000".to_string(),
                    unit_price: "400.00000000".to_string(),
                },
            ],
        }
    }

    fn req_row() -> DraftRow {
        DraftRow {
            reference: None,
            needed_by: Some("2027-01-05".to_string()),
            justification: Some("New starter laptop".to_string()),
            party: None,
            currency: "INR".to_string(),
            total: "160000.0000".to_string(),
            lifecycle: "REJECTED".to_string(),
            version: 5,
            created_on: "2026-11-21".to_string(),
            line_count: 1,
            lines: vec![DraftLine {
                description: "Laptop".to_string(),
                quantity: "2.00000000".to_string(),
                unit_price: "80000.00000000".to_string(),
            }],
        }
    }

    #[test]
    fn draft_facts_carry_the_exact_total_the_version_and_what_the_approver_reads() {
        let facts = draft_facts(Draft::Order, ID, &po_row()).unwrap();
        assert_eq!(facts.amount.as_deref(), Some("7901.5000"));
        assert_eq!(facts.currency.as_deref(), Some("INR"));
        let source = facts.source.unwrap();
        assert_eq!(source.kind, "PROC_PO");
        assert_eq!(source.id, ID);
        assert_eq!(source.version, Some(3));
        assert_eq!(facts.display["vendor_name"], "Acme Supplies");
        assert_eq!(facts.display["po_ref"], "PO-7");
        assert_eq!(facts.display["status"], "Draft");
        assert_eq!(facts.display["lines"][0]["quantity"], "3");
        assert_eq!(facts.display["lines"][0]["unit_price"], "2500.5");
        // The row's own ids never reach the display.
        assert!(!serde_json::to_string(&facts.display)
            .unwrap()
            .contains(&ID.to_ascii_lowercase()));

        let facts = draft_facts(Draft::Requisition, ID, &req_row()).unwrap();
        assert_eq!(facts.amount.as_deref(), Some("160000.0000"));
        assert_eq!(facts.source.unwrap().kind, "PROC_REQUISITION");
        assert_eq!(facts.display["status"], "Rejected");
        assert_eq!(facts.display["needed_by"], "2027-01-05");
        assert!(facts.display.get("vendor_name").is_none());
    }

    #[test]
    fn draft_facts_refuse_a_record_in_the_wrong_state_or_with_a_bad_total() {
        for state in ["SUBMITTED", "APPROVED", "CANCELLED", "RECEIVED"] {
            let mut row = po_row();
            row.lifecycle = state.to_string();
            assert!(draft_facts(Draft::Order, ID, &row).is_err(), "{state}");
        }
        let mut row = po_row();
        row.total = "not money".to_string();
        assert!(matches!(
            draft_facts(Draft::Order, ID, &row),
            Err(ReachError::Dependency(_))
        ));
    }

    // -- the invoice ---------------------------------------------------------

    fn line(
        description: &str,
        delivered: &str,
        returned: &str,
        invoiced: &str,
        price: &str,
        discount: &str,
    ) -> OrderLine {
        OrderLine {
            description: description.to_string(),
            delivered: delivered.to_string(),
            returned: returned.to_string(),
            invoiced: invoiced.to_string(),
            unit_price: price.to_string(),
            discount: discount.to_string(),
        }
    }

    fn order_row(lines: Vec<OrderLine>) -> OrderRow {
        OrderRow {
            number: Some("SO-12".to_string()),
            lifecycle: "PARTIALLY_DELIVERED".to_string(),
            currency: "INR".to_string(),
            version: 9,
            order_date: "2026-11-01".to_string(),
            customer: Some("Globex Ltd".to_string()),
            lines,
        }
    }

    #[test]
    fn what_can_be_invoiced_is_delivered_less_returned_less_already_invoiced() {
        assert_eq!(to_bill(d("10"), d("2"), d("3")), d("5"));
        assert_eq!(to_bill(d("10"), d("0"), d("10")), Decimal::ZERO);
        assert_eq!(to_bill(d("10"), d("4"), d("9")), Decimal::ZERO);
        assert_eq!(to_bill(d("0"), d("0"), d("0")), Decimal::ZERO);
        assert_eq!(to_bill(d("2.5"), d("0"), d("1.25")), d("1.25"));
    }

    #[test]
    fn the_invoice_total_is_the_domains_net_arithmetic_and_exact() {
        let facts = invoice_facts(
            ID,
            &order_row(vec![
                // 8 - 1 - 2 = 5 billed at 100.00 less 10%: 450.
                line("Widget", "8", "1", "2", "100.00000000", "10.000000"),
                // Fully invoiced: left off.
                line("Gadget", "4", "0", "4", "50", "0"),
                // 2.5 at 19.99 = 49.975 rounds once to 49.9750 (4 places).
                line("Cable", "2.5", "0", "0", "19.99", "0"),
            ]),
            None,
        )
        .unwrap();
        assert_eq!(facts.amount.as_deref(), Some("499.9750"));
        assert_eq!(facts.currency.as_deref(), Some("INR"));
        assert_eq!(facts.display["invoice_total"], "499.9750");
        assert_eq!(facts.display["line_count"], 2);
        assert_eq!(facts.display["lines"][0]["quantity"], "5");
        assert_eq!(facts.display["lines"][0]["unit_price"], "100");
        assert_eq!(facts.display["lines"][0]["discount_percent"], "10");
        assert_eq!(facts.display["lines"][1]["description"], "Cable");
        let source = facts.source.unwrap();
        assert_eq!(source.kind, "SALES_ORDER");
        assert_eq!(source.id, ID);
        assert_eq!(source.version, Some(9));
        assert_eq!(facts.display["customer_name"], "Globex Ltd");
        assert_eq!(facts.display["order_number"], "SO-12");
    }

    #[test]
    fn the_invoice_is_refused_inline_when_the_service_would_refuse_it() {
        let billable = line("Widget", "1", "0", "0", "10", "0");
        // A draft order has delivered nothing.
        let mut draft = order_row(vec![billable.clone()]);
        draft.lifecycle = "DRAFT".to_string();
        assert!(invoice_facts(ID, &draft, None).is_err());
        // Nothing delivered, or everything already invoiced or returned.
        for lines in [
            vec![],
            vec![line("Widget", "0", "0", "0", "10", "0")],
            vec![line("Widget", "3", "0", "3", "10", "0")],
            vec![line("Widget", "3", "3", "0", "10", "0")],
        ] {
            let err = invoice_facts(ID, &order_row(lines), None).unwrap_err();
            assert!(err.to_string().contains("waiting to be invoiced"), "{err}");
        }
        // A bad figure is an infrastructure fault, never a guess.
        let mut broken = order_row(vec![billable.clone()]);
        broken.lines[0].unit_price = "ten".to_string();
        assert!(matches!(
            invoice_facts(ID, &broken, None),
            Err(ReachError::Dependency(_))
        ));
        let mut bad_currency = order_row(vec![billable.clone()]);
        bad_currency.currency = "??".to_string();
        assert!(invoice_facts(ID, &bad_currency, None).is_err());
        // A due date before the order date is refused; on or after is fine.
        let row = order_row(vec![billable]);
        assert!(invoice_facts(ID, &row, Some("2026-10-31")).is_err());
        assert!(invoice_facts(ID, &row, Some("2026-11-01")).is_ok());
        assert!(invoice_facts(ID, &row, Some("2027-01-05")).is_ok());
    }

    #[test]
    fn the_invoice_total_cannot_overflow() {
        let huge = vec![
            Bill {
                description: "A".to_string(),
                quantity: d("1"),
                unit_price: d("999999999999999999999999"),
                discount: Decimal::ZERO,
            };
            2
        ];
        let code = CurrencyCode::parse("INR").unwrap();
        assert!(invoice_total(code, &huge).is_err());
    }

    // -- what the approver reads ---------------------------------------------

    fn facts_for(row: &DraftRow, kind: Draft) -> ToolFacts {
        draft_facts(kind, ID, row).unwrap()
    }

    #[test]
    fn the_approver_reads_the_order_by_number_vendor_and_total_never_an_id() {
        let payload = PROCUREMENT_SUBMIT_ORDER
            .normalise(&json!({"order_id": ID}))
            .unwrap();
        let facts = facts_for(&po_row(), Draft::Order);
        let change = PROCUREMENT_SUBMIT_ORDER.readable(&payload, &facts);
        let text = serde_json::to_string(&change).unwrap();
        assert_eq!(
            change.headline,
            "Send purchase order PO-7 to Acme Supplies for approval"
        );
        assert!(text.contains("7901.5000"));
        assert!(text.contains("INR"));
        assert!(text.contains("Office chair"));
        assert!(text.contains("Waiting for a person to approve"));
        assert!(text.contains("Nothing is committed unless a person approves it"));
        assert!(text.contains("2026-11-20"));
        assert!(!text.contains(&ID.to_ascii_lowercase()));
        assert_eq!(change.lines.len(), 2);
        assert_eq!(change.amount.as_deref(), Some("7901.5000"));

        // Missing display entries never panic.
        let bare = PROCUREMENT_SUBMIT_ORDER.readable(&payload, &ToolFacts::default());
        assert_eq!(bare.headline, "Send a purchase order for approval");
        let view = PROCUREMENT_SUBMIT_ORDER.approval_view(&payload, &facts);
        assert_eq!(view, change);
    }

    #[test]
    fn the_approver_reads_the_requisition_with_its_date_and_justification() {
        let payload = PROCUREMENT_SUBMIT_REQUISITION
            .normalise(&json!({"requisition_id": ID}))
            .unwrap();
        let facts = facts_for(&req_row(), Draft::Requisition);
        let change = PROCUREMENT_SUBMIT_REQUISITION.readable(&payload, &facts);
        let text = serde_json::to_string(&change).unwrap();
        assert_eq!(change.headline, "Send a purchase requisition for approval");
        assert!(text.contains("160000.0000"));
        assert!(text.contains("2027-01-05"));
        assert!(text.contains("New starter laptop"));
        assert!(text.contains("Laptop"));
        assert!(text.contains("Rejected"));
        assert!(text.contains("Nothing is reserved unless a person approves it"));
        assert!(!text.contains(&ID.to_ascii_lowercase()));
        // Text read from the record is never part of the headline.
        assert!(!change.headline.contains("New starter"));

        let mut with_vendor = req_row();
        with_vendor.party = Some("Acme Supplies".to_string());
        let change = PROCUREMENT_SUBMIT_REQUISITION
            .readable(&payload, &facts_for(&with_vendor, Draft::Requisition));
        assert!(change.headline.contains("Acme Supplies"));

        let bare = PROCUREMENT_SUBMIT_REQUISITION.readable(&payload, &ToolFacts::default());
        assert_eq!(bare.headline, "Send a purchase requisition for approval");
    }

    #[test]
    fn the_approver_reads_the_invoice_by_order_number_customer_and_total() {
        let payload = SALES_INVOICE_ORDER
            .normalise(
                &json!({"order_id": ID, "due_date": "2027-01-05", "memo": "November delivery"}),
            )
            .unwrap();
        let facts = invoice_facts(
            ID,
            &order_row(vec![line("Widget", "5", "0", "0", "100", "10")]),
            Some("2027-01-05"),
        )
        .unwrap();
        let change = SALES_INVOICE_ORDER.readable(&payload, &facts);
        let text = serde_json::to_string(&change).unwrap();
        assert_eq!(
            change.headline,
            "Draft an invoice for sales order SO-12 for Globex Ltd"
        );
        assert!(text.contains("450.0000"));
        assert!(text.contains("INR"));
        assert!(text.contains("Widget"));
        assert!(text.contains("2027-01-05"));
        assert!(text.contains("November delivery"));
        assert!(text.contains("not issued"));
        assert!(!text.contains(&ID.to_ascii_lowercase()));
        assert_eq!(change.lines.len(), 1);
        assert_eq!(change.lines[0].discount_percent.as_deref(), Some("10"));
        // Model-written text is never part of the headline.
        assert!(!change.headline.contains("November"));

        let bare = SALES_INVOICE_ORDER.readable(&json!({"order_id": ID}), &ToolFacts::default());
        assert_eq!(bare.headline, "Draft an invoice for a sales order");
        let view = SALES_INVOICE_ORDER.approval_view(&payload, &facts);
        assert_eq!(view, change);
    }
}
