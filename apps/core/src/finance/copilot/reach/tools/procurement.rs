//! `procurement.create_requisition` and `procurement.create_order`: draft a
//! purchase requisition through `procurement.requisition.create` and a purchase
//! order through `procurement.po.create`.
//!
//! Both only create a DRAFT. Nothing is submitted for approval, no budget is
//! drawn on, no commitment is recorded and no journal is written (procurement
//! declares no posting scope); a person submits the draft from its screen. The
//! model chooses what a person would type: the vendor (required on an order,
//! optional preferred vendor on a requisition), a currency, lines of description,
//! quantity and unit price (goods or service), and on a requisition a need-by
//! date and a justification. It cannot choose a budget, a ledger account, a
//! dimension, a catalogue item, a unit of measure, a book, an over-receipt
//! tolerance, a PO reference or the requester (the requester is the calling
//! principal): staging refuses those keys, and the service is called with them
//! fixed. Without a budget the draft is tracked but reserves nothing.
//!
//! The total is the domain's own: each line is quantity times unit price rounded
//! once to four places, summed, computed with the same value types the service
//! uses, so the amount an approval policy sees is the amount the draft stores.
//!
//! Both are `Review::Always`: a person's click is needed whatever the workspace
//! policy says.

use chrono::{Datelike, NaiveDate};
use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DbBackend, Statement};
use serde_json::{json, Map, Value};
use uuid::Uuid;

use super::super::tool::{BoxFut, ReachError, ReachTool, Review, ToolFacts, Undo};
use super::common;
use crate::db::DbRegistry;
use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::error::CommandError;
use crate::finance::commands::uow::Execution;
use crate::finance::context::values::{AccountingDate, CurrencyCode, Money, Quantity, UnitPrice};
use crate::finance::copilot::grounding::resolver::read_tx;
use crate::finance::copilot::readable::{
    undo_sentence, Accounts, Change, ReadableChange, ReadableLine, Tax,
};
use crate::finance::procurement::service;
use crate::finance::procurement::types::{
    PoCreateSpec, PoLineSpec, RequisitionCreateSpec, RequisitionLineSpec,
};
use crate::render::format_money;

const MAX_LINES: usize = 20;
const MAX_DESCRIPTION: usize = 200;
/// The service refuses a description longer than this many BYTES.
const MAX_DESCRIPTION_BYTES: usize = 512;
const MAX_JUSTIFICATION: usize = 500;
const QUANTITY_SCALE: u32 = 8;
const UNIT_PRICE_SCALE: u32 = 8;
const KINDS: &[&str] = &["GOODS", "SERVICE"];
const LINE_KEYS: &[&str] = &["description", "quantity", "unit_price", "kind"];
const ORDER_KEYS: &[&str] = &["vendor_id", "currency", "lines"];
const REQUISITION_KEYS: &[&str] = &[
    "vendor_id",
    "currency",
    "needed_by",
    "justification",
    "lines",
];

fn invalid(msg: impl Into<String>) -> ReachError {
    ReachError::Invalid(msg.into())
}

/// The largest quantity and unit price a model may ask for: far inside the
/// column ranges, so twenty lines can never overflow a total.
fn max_quantity() -> Decimal {
    Decimal::from(1_000_000_000u64)
}

fn max_unit_price() -> Decimal {
    Decimal::from(1_000_000_000_000u64)
}

fn line_schema(price_words: &str) -> Value {
    json!({
        "type": "object",
        "properties": {
            "description": {"type": "string", "maxLength": MAX_DESCRIPTION},
            "quantity": {"type": "string", "description": "A decimal string, greater than zero, e.g. \"10\"."},
            "unit_price": {"type": "string", "description": price_words},
            "kind": {"type": "string", "enum": KINDS, "description": "GOODS (default) or SERVICE."}
        },
        "required": ["description", "quantity", "unit_price"],
        "additionalProperties": false
    })
}

// ---------------------------------------------------------------------------
// Shared normalisation
// ---------------------------------------------------------------------------

fn line_error(index: usize, e: ReachError) -> ReachError {
    match e {
        ReachError::Invalid(m) => ReachError::Invalid(format!("Line {}: {m}", index + 1)),
        other => other,
    }
}

fn kind(o: &Map<String, Value>) -> Result<&'static str, ReachError> {
    match o.get("kind") {
        None | Some(Value::Null) => Ok("GOODS"),
        Some(Value::String(s)) => {
            let upper = s.trim().to_ascii_uppercase();
            KINDS
                .iter()
                .find(|k| **k == upper)
                .copied()
                .ok_or_else(|| invalid("kind must be GOODS or SERVICE"))
        }
        Some(_) => Err(invalid("kind must be text")),
    }
}

fn normalise_line(raw: &Value) -> Result<Value, ReachError> {
    let o = common::object(raw, "a line")?;
    common::only_keys(o, LINE_KEYS, "a line")?;
    let description = common::text(o, "description", MAX_DESCRIPTION, true)?.unwrap_or_default();
    if description.len() > MAX_DESCRIPTION_BYTES {
        return Err(invalid("description is too long"));
    }
    let quantity = common::decimal(
        o,
        "quantity",
        QUANTITY_SCALE,
        Decimal::ZERO,
        true,
        Some(max_quantity()),
    )?
    .ok_or_else(|| invalid("quantity is required"))?;
    let unit_price = common::decimal(
        o,
        "unit_price",
        UNIT_PRICE_SCALE,
        Decimal::ZERO,
        false,
        Some(max_unit_price()),
    )?
    .ok_or_else(|| invalid("unit_price is required"))?;
    Ok(json!({
        "description": description,
        "quantity": quantity.to_string(),
        "unit_price": unit_price.to_string(),
        "kind": kind(o)?,
    }))
}

fn normalise_lines(o: &Map<String, Value>) -> Result<Vec<Value>, ReachError> {
    let list = o
        .get("lines")
        .and_then(Value::as_array)
        .ok_or_else(|| invalid("lines is required"))?;
    if list.is_empty() {
        return Err(invalid("add at least one line"));
    }
    if list.len() > MAX_LINES {
        return Err(invalid(format!("at most {MAX_LINES} lines")));
    }
    list.iter()
        .enumerate()
        .map(|(i, l)| normalise_line(l).map_err(|e| line_error(i, e)))
        .collect()
}

/// The vendor id, canonicalised; optional unless `required`.
fn vendor_id(o: &Map<String, Value>, required: bool) -> Result<Option<String>, ReachError> {
    match o.get("vendor_id") {
        None | Some(Value::Null) if !required => Ok(None),
        _ => Ok(Some(common::uuid(o, "vendor_id")?.to_string())),
    }
}

/// A need-by date as `YYYY-MM-DD`, re-rendered so "2026-1-5" and "2026-01-05"
/// agree. Years outside 2000 to 2100 are not a date anyone means.
fn date(o: &Map<String, Value>, key: &str) -> Result<Option<String>, ReachError> {
    match o.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => {
            let d = NaiveDate::parse_from_str(s.trim(), "%Y-%m-%d")
                .map_err(|_| invalid(format!("{key} must be a date as YYYY-MM-DD")))?;
            if !(2000..=2100).contains(&d.year()) {
                return Err(invalid(format!("{key} is out of range")));
            }
            Ok(Some(d.format("%Y-%m-%d").to_string()))
        }
        Some(_) => Err(invalid(format!("{key} must be text"))),
    }
}

fn lines_of(payload: &Value) -> &[Value] {
    payload
        .get("lines")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[])
}

fn decimal_in(line: &Value, key: &str) -> Option<Decimal> {
    Decimal::from_str_exact(line.get(key)?.as_str()?).ok()
}

/// The exact total, computed as the service does: each line is quantity times
/// unit price rounded once to four places, then summed. Also the check that the
/// domain's value types accept every figure, so nothing fails after a click.
fn total_of(payload: &Value) -> Result<(Decimal, String), ReachError> {
    let code = payload
        .get("currency")
        .and_then(Value::as_str)
        .ok_or_else(|| invalid("currency is required"))?;
    let currency = CurrencyCode::parse(code)
        .map_err(|_| invalid("currency must be a 3-letter currency code"))?;
    let mut total = Decimal::ZERO;
    for (i, line) in lines_of(payload).iter().enumerate() {
        let quantity = decimal_in(line, "quantity")
            .and_then(|d| Quantity::new(d).ok())
            .ok_or_else(|| invalid(format!("Line {}: quantity is not valid", i + 1)))?;
        let price = decimal_in(line, "unit_price")
            .and_then(|d| UnitPrice::new(d, currency).ok())
            .ok_or_else(|| invalid(format!("Line {}: unit_price is not valid", i + 1)))?;
        let extended = price
            .extended(&quantity)
            .map_err(|_| invalid(format!("Line {}: the amount is too large", i + 1)))?;
        total = total
            .checked_add(extended.amount.amount())
            .ok_or_else(|| invalid("the total is too large"))?;
    }
    Money::new(total, currency).map_err(|_| invalid("the total is too large"))?;
    Ok((total, currency.as_str().to_string()))
}

// ---------------------------------------------------------------------------
// Shared facts
// ---------------------------------------------------------------------------

/// The vendor's name, after checking the party exists, is active and holds the
/// VENDOR role (the service only checks the role).
async fn vendor_name(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    vendor_id: &str,
) -> Result<String, ReachError> {
    let entity = ctx.entity_id();
    let id = vendor_id.to_string();
    let read = read_tx(registry, ctx, move |tx| {
        Box::pin(async move {
            let row = tx
                .query_one(Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    "SELECT p.display_name, p.status, EXISTS ( \
                       SELECT 1 FROM party_roles r WHERE r.party_id = p.party_id \
                       AND r.role = 'VENDOR' AND r.closed_at IS NULL) AS has_role \
                     FROM parties p WHERE p.party_id = $1::uuid AND p.entity_id = $2::uuid",
                    vec![id.into(), entity.to_string().into()],
                ))
                .await?;
            Ok(row.map(|r| {
                (
                    r.try_get::<String>("", "display_name").unwrap_or_default(),
                    r.try_get::<String>("", "status").unwrap_or_default() == "ACTIVE",
                    r.try_get::<bool>("", "has_role").unwrap_or(false),
                )
            }))
        })
    })
    .await;
    let row = match read {
        Ok((row, _)) => row,
        Err(e) => {
            tracing::warn!(error = %e, "procurement tool facts read failed");
            return Err(ReachError::Dependency("temporarily unavailable".into()));
        }
    };
    let Some((name, active, has_role)) = row else {
        return Err(invalid("the vendor does not exist"));
    };
    vendor_usable(active, has_role)?;
    Ok(name)
}

/// A vendor a draft may be placed with: active, and holding the VENDOR role.
fn vendor_usable(active: bool, has_role: bool) -> Result<(), ReachError> {
    if !active {
        return Err(invalid("the vendor is not active"));
    }
    if !has_role {
        return Err(invalid("that party is not a vendor"));
    }
    Ok(())
}

async fn procurement_facts(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    payload: &Value,
) -> Result<ToolFacts, ReachError> {
    let (total, currency) = total_of(payload)?;
    let mut display = Map::new();
    if let Some(id) = payload.get("vendor_id").and_then(Value::as_str) {
        display.insert(
            "vendor_name".into(),
            json!(vendor_name(registry, ctx, id).await?),
        );
    }
    display.insert("line_count".into(), json!(lines_of(payload).len()));
    Ok(ToolFacts {
        amount: Some(format_money(&total)),
        currency: Some(currency),
        display,
        ..ToolFacts::default()
    })
}

// ---------------------------------------------------------------------------
// Shared readable
// ---------------------------------------------------------------------------

fn readable_lines(payload: &Value) -> Vec<ReadableLine> {
    lines_of(payload)
        .iter()
        .map(|l| ReadableLine {
            description: l["description"].as_str().unwrap_or_default().to_string(),
            quantity: l["quantity"].as_str().unwrap_or_default().to_string(),
            unit_price: l["unit_price"].as_str().unwrap_or_default().to_string(),
            discount_percent: None,
            tax_code: None,
        })
        .collect()
}

fn vendor_of(facts: &ToolFacts) -> Option<&str> {
    facts.display.get("vendor_name").and_then(Value::as_str)
}

/// The kinds on the draft, in words, only when something other than plain goods
/// is ordered.
fn service_lines(payload: &Value) -> Vec<usize> {
    lines_of(payload)
        .iter()
        .enumerate()
        .filter(|(_, l)| l["kind"].as_str() == Some("SERVICE"))
        .map(|(i, _)| i + 1)
        .collect()
}

fn change(subject: &str, field: &str, after: impl Into<String>) -> Change {
    Change {
        subject: subject.to_string(),
        field: field.to_string(),
        before: None,
        after: Some(after.into()),
    }
}

// ---------------------------------------------------------------------------
// procurement.create_requisition
// ---------------------------------------------------------------------------

pub struct CreateRequisitionTool;

pub static PROCUREMENT_CREATE_REQUISITION: CreateRequisitionTool = CreateRequisitionTool;

impl ReachTool for CreateRequisitionTool {
    fn name(&self) -> &'static str {
        "procurement.create_requisition"
    }
    fn op(&self) -> &'static str {
        service::OP_REQ_CREATE
    }
    fn caps_all(&self) -> &'static [&'static str] {
        &["bill:draft"]
    }
    fn review(&self) -> Review {
        Review::Always
    }
    fn undo(&self) -> Undo {
        // A requisition is only ever added as a draft; a person cancels it.
        Undo::CreationOnly
    }
    fn compensator(&self) -> Option<&'static str> {
        None
    }
    fn groups(&self) -> &'static [&'static str] {
        &["procurement"]
    }
    fn description(&self) -> &'static str {
        "Draft a purchase requisition: lines of description, quantity and estimated unit price, a currency, and optionally a preferred vendor, a need-by date and a justification. Not submitted."
    }
    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "vendor_id": {"type": "string", "description": "Optional preferred vendor's id (look it up first)."},
                "currency": {"type": "string", "description": "3-letter code, e.g. INR."},
                "needed_by": {"type": "string", "description": "Optional need-by date as YYYY-MM-DD."},
                "justification": {"type": "string", "maxLength": MAX_JUSTIFICATION},
                "lines": {
                    "type": "array",
                    "items": line_schema("Estimated price per unit, a decimal string, zero or more, e.g. \"250.00\"."),
                    "minItems": 1,
                    "maxItems": MAX_LINES
                }
            },
            "required": ["currency", "lines"],
            "additionalProperties": false
        })
    }

    fn normalise(&self, raw: &Value) -> Result<Value, ReachError> {
        let o = common::object(raw, "the arguments")?;
        common::only_keys(o, REQUISITION_KEYS, "the arguments")?;
        let mut out = Map::new();
        if let Some(vendor) = vendor_id(o, false)? {
            out.insert("vendor_id".into(), json!(vendor));
        }
        out.insert("currency".into(), json!(common::currency(o, "currency")?));
        if let Some(needed_by) = date(o, "needed_by")? {
            out.insert("needed_by".into(), json!(needed_by));
        }
        if let Some(justification) = common::text(o, "justification", MAX_JUSTIFICATION, false)? {
            if !justification.is_empty() {
                out.insert("justification".into(), json!(justification));
            }
        }
        out.insert("lines".into(), Value::Array(normalise_lines(o)?));
        let out = Value::Object(out);
        total_of(&out)?;
        Ok(out)
    }

    fn facts<'a>(
        &'a self,
        registry: &'a DbRegistry,
        ctx: &'a ResolvedExecutionContext,
        payload: &'a Value,
    ) -> BoxFut<'a, Result<ToolFacts, ReachError>> {
        Box::pin(async move { procurement_facts(registry, ctx, payload).await })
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
                .ok_or_else(|| CommandError::forbidden("requisition_payload_invalid"))?;
            service::create_requisition(registry, ctx, idempotency_key, spec)
                .await
                .map_err(CommandError::from)
        })
    }

    fn readable(&self, payload: &Value, facts: &ToolFacts) -> ReadableChange {
        let subject = match vendor_of(facts) {
            Some(vendor) => format!("Create purchase requisition for {vendor}"),
            None => "Create purchase requisition".to_string(),
        };
        let mut readable = ReadableChange::new(
            subject.clone(),
            Accounts::None {
                reason: "No ledger entry is written. A requisition is a request to spend, not an expense."
                    .to_string(),
            },
            Tax::None {
                reason: "No tax is recorded.".to_string(),
            },
            undo_sentence(self.undo()),
        )
        .with_amount(facts.amount.clone(), facts.currency.clone())
        .with_change(change(
            &subject,
            "Status",
            "Draft. It is not submitted for approval and nothing is reserved.",
        ))
        .with_change(change(&subject, "Budget", "Not linked to a budget"))
        .with_lines(readable_lines(payload));
        if let Some(needed_by) = payload.get("needed_by").and_then(Value::as_str) {
            readable = readable.with_change(change(&subject, "Needed by", needed_by));
        }
        for n in service_lines(payload) {
            readable = readable.with_change(change(&format!("Line {n}"), "Kind", "Service"));
        }
        readable.with_model_text(
            "Justification",
            payload["justification"].as_str().unwrap_or_default(),
        )
    }
}

/// The domain spec for a normalised payload. Everything a model may not choose
/// is fixed here.
fn requisition_spec_from(payload: &Value) -> Option<RequisitionCreateSpec> {
    let party_id = match payload.get("vendor_id") {
        None => None,
        Some(v) => Some(Uuid::parse_str(v.as_str()?).ok()?),
    };
    let needed_by = match payload.get("needed_by") {
        None => None,
        Some(v) => Some(AccountingDate::parse(v.as_str()?).ok()?),
    };
    let justification = payload
        .get("justification")
        .and_then(Value::as_str)
        .map(str::to_string);
    let mut lines = Vec::new();
    for l in lines_of(payload) {
        lines.push(RequisitionLineSpec {
            line_kind: l["kind"].as_str()?.to_string(),
            description: l["description"].as_str()?.to_string(),
            catalog_item_id: None,
            uom_code: None,
            quantity: decimal_in(l, "quantity")?,
            estimated_unit_price: decimal_in(l, "unit_price")?,
            account_id: None,
            dimension_set_id: None,
        });
    }
    if lines.is_empty() {
        return None;
    }
    Some(RequisitionCreateSpec {
        book_id: None,
        budget_id: None,
        party_id,
        currency: payload["currency"].as_str()?.to_string(),
        needed_by,
        justification,
        lines,
    })
}

// ---------------------------------------------------------------------------
// procurement.create_order
// ---------------------------------------------------------------------------

pub struct CreateOrderTool;

pub static PROCUREMENT_CREATE_ORDER: CreateOrderTool = CreateOrderTool;

impl ReachTool for CreateOrderTool {
    fn name(&self) -> &'static str {
        "procurement.create_order"
    }
    fn op(&self) -> &'static str {
        service::OP_PO_CREATE
    }
    fn caps_all(&self) -> &'static [&'static str] {
        &["bill:draft"]
    }
    fn review(&self) -> Review {
        Review::Always
    }
    fn undo(&self) -> Undo {
        // An order is only ever added as a draft; a person cancels it.
        Undo::CreationOnly
    }
    fn compensator(&self) -> Option<&'static str> {
        None
    }
    fn groups(&self) -> &'static [&'static str] {
        &["procurement"]
    }
    fn description(&self) -> &'static str {
        "Draft a purchase order for a vendor: lines of description, quantity and unit price, and a currency. It is not submitted or committed, and no budget is drawn on."
    }
    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "vendor_id": {"type": "string", "description": "The vendor's id (look it up first)."},
                "currency": {"type": "string", "description": "3-letter code, e.g. INR."},
                "lines": {
                    "type": "array",
                    "items": line_schema("Price per unit, a decimal string, zero or more, e.g. \"250.00\"."),
                    "minItems": 1,
                    "maxItems": MAX_LINES
                }
            },
            "required": ["vendor_id", "currency", "lines"],
            "additionalProperties": false
        })
    }

    fn normalise(&self, raw: &Value) -> Result<Value, ReachError> {
        let o = common::object(raw, "the arguments")?;
        common::only_keys(o, ORDER_KEYS, "the arguments")?;
        let mut out = Map::new();
        if let Some(vendor) = vendor_id(o, true)? {
            out.insert("vendor_id".into(), json!(vendor));
        }
        out.insert("currency".into(), json!(common::currency(o, "currency")?));
        out.insert("lines".into(), Value::Array(normalise_lines(o)?));
        let out = Value::Object(out);
        total_of(&out)?;
        Ok(out)
    }

    fn facts<'a>(
        &'a self,
        registry: &'a DbRegistry,
        ctx: &'a ResolvedExecutionContext,
        payload: &'a Value,
    ) -> BoxFut<'a, Result<ToolFacts, ReachError>> {
        Box::pin(async move { procurement_facts(registry, ctx, payload).await })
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
                .ok_or_else(|| CommandError::forbidden("order_payload_invalid"))?;
            service::create_po(registry, ctx, idempotency_key, spec)
                .await
                .map_err(CommandError::from)
        })
    }

    fn readable(&self, payload: &Value, facts: &ToolFacts) -> ReadableChange {
        let vendor = vendor_of(facts).unwrap_or("a vendor");
        let subject = format!("Create purchase order for {vendor}");
        let mut readable = ReadableChange::new(
            subject.clone(),
            Accounts::None {
                reason:
                    "No ledger entry is written. A purchase order is a commitment, not an expense."
                        .to_string(),
            },
            Tax::None {
                reason: "No tax is recorded; tax is settled when the vendor's bill is entered."
                    .to_string(),
            },
            undo_sentence(self.undo()),
        )
        .with_amount(facts.amount.clone(), facts.currency.clone())
        .with_change(change(
            &subject,
            "Status",
            "Draft. It is not submitted for approval and nothing is committed.",
        ))
        .with_change(change(&subject, "Budget", "Not linked to a budget"))
        .with_lines(readable_lines(payload));
        for n in service_lines(payload) {
            readable = readable.with_change(change(&format!("Line {n}"), "Kind", "Service"));
        }
        readable
    }
}

/// The domain spec for a normalised payload. Everything a model may not choose
/// is fixed here, including a zero over-receipt tolerance.
fn order_spec_from(payload: &Value) -> Option<PoCreateSpec> {
    let party_id = Uuid::parse_str(payload["vendor_id"].as_str()?).ok()?;
    let mut lines = Vec::new();
    for l in lines_of(payload) {
        lines.push(PoLineSpec {
            requisition_line_id: None,
            line_kind: l["kind"].as_str()?.to_string(),
            description: l["description"].as_str()?.to_string(),
            catalog_item_id: None,
            uom_code: None,
            ordered_qty: decimal_in(l, "quantity")?,
            unit_price: decimal_in(l, "unit_price")?,
            over_tolerance_pct: Decimal::ZERO,
            account_id: None,
            dimension_set_id: None,
        });
    }
    if lines.is_empty() {
        return None;
    }
    Some(PoCreateSpec {
        book_id: None,
        party_id,
        budget_id: None,
        currency: payload["currency"].as_str()?.to_string(),
        po_ref: None,
        lines,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const VENDOR: &str = "6F9619FF-8B86-D011-B42D-00C04FC964FF";

    fn dec(s: &str) -> Decimal {
        Decimal::from_str_exact(s).unwrap()
    }

    fn order(args: Value) -> Result<Value, ReachError> {
        PROCUREMENT_CREATE_ORDER.normalise(&args)
    }

    fn requisition(args: Value) -> Result<Value, ReachError> {
        PROCUREMENT_CREATE_REQUISITION.normalise(&args)
    }

    fn order_base() -> Value {
        json!({
            "vendor_id": VENDOR,
            "currency": "inr",
            "lines": [
                {"description": "  Office chair  ", "quantity": "3.0", "unit_price": "2500.50"},
                {"description": "Installation", "quantity": "1", "unit_price": "400", "kind": "service"}
            ]
        })
    }

    fn requisition_base() -> Value {
        json!({
            "currency": "inr",
            "lines": [
                {"description": "  Laptop  ", "quantity": "2", "unit_price": "80000.00"}
            ]
        })
    }

    #[test]
    fn an_order_is_canonicalised_and_normalises_to_itself() {
        let n = order(order_base()).unwrap();
        assert_eq!(n["vendor_id"], VENDOR.to_ascii_lowercase());
        assert_eq!(n["currency"], "INR");
        let lines = n["lines"].as_array().unwrap();
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0]["description"], "Office chair");
        assert_eq!(lines[0]["quantity"], "3");
        assert_eq!(lines[0]["unit_price"], "2500.5");
        assert_eq!(lines[0]["kind"], "GOODS");
        assert_eq!(lines[1]["kind"], "SERVICE");
        assert_eq!(order(n.clone()).unwrap(), n);
    }

    #[test]
    fn a_requisition_is_canonicalised_and_normalises_to_itself() {
        let n = requisition(requisition_base()).unwrap();
        assert_eq!(n["currency"], "INR");
        assert!(n.get("vendor_id").is_none());
        assert!(n.get("needed_by").is_none());
        assert!(n.get("justification").is_none());
        assert_eq!(n["lines"][0]["description"], "Laptop");
        assert_eq!(n["lines"][0]["unit_price"], "80000");
        assert_eq!(requisition(n.clone()).unwrap(), n);

        let mut full = requisition_base();
        full["vendor_id"] = json!(VENDOR);
        full["needed_by"] = json!(" 2027-1-5 ");
        full["justification"] = json!("  New starter  ");
        let n = requisition(full).unwrap();
        assert_eq!(n["vendor_id"], VENDOR.to_ascii_lowercase());
        assert_eq!(n["needed_by"], "2027-01-05");
        assert_eq!(n["justification"], "New starter");
        assert_eq!(requisition(n.clone()).unwrap(), n);

        // Blank optional text and a null vendor are left out, not stored.
        let mut blank = requisition_base();
        blank["justification"] = json!("   ");
        blank["vendor_id"] = Value::Null;
        blank["needed_by"] = Value::Null;
        let n = requisition(blank).unwrap();
        assert!(n.get("justification").is_none());
        assert!(n.get("vendor_id").is_none());
        assert!(n.get("needed_by").is_none());
    }

    #[test]
    fn what_a_model_may_not_choose_is_refused() {
        for (key, value) in [
            ("budget_id", json!(VENDOR)),
            ("book_id", json!(VENDOR)),
            ("account_id", json!(VENDOR)),
            ("dimension_set_id", json!(VENDOR)),
            ("catalog_item_id", json!(VENDOR)),
            ("uom_code", json!("EA")),
            ("requester_id", json!(VENDOR)),
            ("requester_kind", json!("USER")),
            ("po_ref", json!("PO-1")),
            ("over_tolerance_pct", json!("10")),
            ("requisition_id", json!(VENDOR)),
            ("approval_id", json!(VENDOR)),
            ("lifecycle", json!("APPROVED")),
            ("status", json!("APPROVED")),
            ("committed_total", json!("1")),
            ("estimated_total", json!("1")),
            ("party_id", json!(VENDOR)),
        ] {
            let mut o = order_base();
            o[key] = value.clone();
            assert!(order(o).is_err(), "order accepted {key}");
            let mut r = requisition_base();
            r[key] = value;
            assert!(requisition(r).is_err(), "requisition accepted {key}");
        }
        for key in [
            "account_id",
            "dimension_set_id",
            "catalog_item_id",
            "uom_code",
            "over_tolerance_pct",
            "requisition_line_id",
            "estimated_unit_price",
            "ordered_qty",
            "line_kind",
            "extended_amount",
        ] {
            let mut o = order_base();
            o["lines"][0][key] = json!("x");
            assert!(order(o).is_err(), "order line accepted {key}");
            let mut r = requisition_base();
            r["lines"][0][key] = json!("x");
            assert!(requisition(r).is_err(), "requisition line accepted {key}");
        }
        // A needed-by date and a justification belong to a requisition only.
        let mut o = order_base();
        o["needed_by"] = json!("2027-01-05");
        assert!(order(o).is_err());
        let mut o = order_base();
        o["justification"] = json!("because");
        assert!(order(o).is_err());
    }

    #[test]
    fn money_and_quantity_are_exact_decimal_strings() {
        let with = |key: &str, value: Value| {
            let mut args = order_base();
            args["lines"][0][key] = value;
            args
        };
        for args in [
            with("quantity", json!(3)),
            with("quantity", json!(1.5)),
            with("quantity", json!("0")),
            with("quantity", json!("-1")),
            with("quantity", json!("1.123456789")),
            with("quantity", json!("abc")),
            with("quantity", json!("1000000001")),
            with("unit_price", json!(10)),
            with("unit_price", json!(9.99)),
            with("unit_price", json!("-0.01")),
            with("unit_price", json!("1.123456789")),
            with("unit_price", json!("1000000000001")),
            with("unit_price", json!("")),
            with("unit_price", Value::Null),
            with("quantity", Value::Null),
        ] {
            assert!(order(args.clone()).is_err(), "{args}");
        }
        // Zero is a legitimate price; eight places are kept exactly.
        let zero = with("unit_price", json!("0.00"));
        assert_eq!(order(zero).unwrap()["lines"][0]["unit_price"], "0");
        let fine = with("quantity", json!("0.12345678"));
        assert_eq!(order(fine).unwrap()["lines"][0]["quantity"], "0.12345678");
    }

    #[test]
    fn bad_values_fail_inline() {
        let with = |key: &str, value: Value| {
            let mut args = order_base();
            args[key] = value;
            args
        };
        let line = |key: &str, value: Value| {
            let mut args = order_base();
            args["lines"][1][key] = value;
            args
        };
        for args in [
            with("vendor_id", json!("not-an-id")),
            with("vendor_id", Value::Null),
            with("currency", json!("rupee")),
            with("currency", json!("XQZ")),
            with("currency", Value::Null),
            line("description", json!("   ")),
            line("description", json!("x".repeat(201))),
            line("description", json!("bad\u{0}")),
            line("description", json!("bad\u{202E}")),
            line("kind", json!("PRODUCT")),
            line("kind", json!(1)),
            json!({"currency": "INR", "lines": [{"description": "A", "quantity": "1", "unit_price": "1"}]}),
            json!({"vendor_id": VENDOR, "lines": [{"description": "A", "quantity": "1", "unit_price": "1"}]}),
            json!({"vendor_id": VENDOR, "currency": "INR"}),
            json!({"vendor_id": VENDOR, "currency": "INR", "lines": "nope"}),
            json!({"vendor_id": VENDOR, "currency": "INR", "lines": ["nope"]}),
            json!("nope"),
        ] {
            assert!(order(args.clone()).is_err(), "{args}");
        }
        // A multi-byte description that fits the character bound but not the
        // service's byte bound is refused here, not after a click.
        let mut wide = order_base();
        wide["lines"][0]["description"] = json!("\u{20AC}".repeat(180));
        assert!(order(wide).is_err());
        // Errors name the line.
        let err = order(line("quantity", json!("0"))).unwrap_err();
        assert!(err.to_string().starts_with("Line 2:"), "{err}");
    }

    #[test]
    fn lines_are_bounded() {
        let line = json!({"description": "Pen", "quantity": "1", "unit_price": "1"});
        let make = |n: usize| {
            json!({
                "vendor_id": VENDOR,
                "currency": "INR",
                "lines": vec![line.clone(); n]
            })
        };
        assert!(order(make(0)).is_err());
        assert!(order(make(1)).is_ok());
        assert!(order(make(MAX_LINES)).is_ok());
        assert!(order(make(MAX_LINES + 1)).is_err());
        let reqs = |n: usize| json!({"currency": "INR", "lines": vec![line.clone(); n]});
        assert!(requisition(reqs(0)).is_err());
        assert!(requisition(reqs(MAX_LINES)).is_ok());
        assert!(requisition(reqs(MAX_LINES + 1)).is_err());
    }

    #[test]
    fn the_need_by_date_is_a_real_bounded_date() {
        for bad in [
            json!("05/01/2027"),
            json!("2027-02-30"),
            json!("2027-13-01"),
            json!("tomorrow"),
            json!("1999-12-31"),
            json!("2101-01-01"),
            json!(20270105),
            json!(""),
        ] {
            let mut r = requisition_base();
            r["needed_by"] = bad.clone();
            assert!(requisition(r).is_err(), "{bad}");
        }
        let mut r = requisition_base();
        r["needed_by"] = json!("2027-12-31");
        assert_eq!(requisition(r).unwrap()["needed_by"], "2027-12-31");
        let mut long = requisition_base();
        long["justification"] = json!("x".repeat(MAX_JUSTIFICATION + 1));
        assert!(requisition(long).is_err());
    }

    #[test]
    fn the_total_is_the_domains_own_and_exact() {
        let n = order(order_base()).unwrap();
        // 3 x 2500.5 = 7501.5, plus 1 x 400.
        let (total, currency) = total_of(&n).unwrap();
        assert_eq!(total, dec("7901.5"));
        assert_eq!(currency, "INR");
        assert_eq!(format_money(&total), "7901.5000");

        // Each line rounds once to four places (banker's midpoint), then sums.
        let n = order(json!({
            "vendor_id": VENDOR,
            "currency": "INR",
            "lines": [
                {"description": "A", "quantity": "0.00005", "unit_price": "1"},
                {"description": "B", "quantity": "0.00015", "unit_price": "1"}
            ]
        }))
        .unwrap();
        assert_eq!(total_of(&n).unwrap().0, dec("0.0002"));

        // The largest allowed lines cannot overflow a total.
        let big = json!({
            "vendor_id": VENDOR,
            "currency": "INR",
            "lines": vec![
                json!({"description": "A", "quantity": "1000000000", "unit_price": "1000000000000"});
                MAX_LINES
            ]
        });
        assert!(order(big).is_ok());
    }

    #[test]
    fn the_domain_spec_pins_everything_the_model_cannot_choose() {
        let payload = order(order_base()).unwrap();
        let spec = order_spec_from(&payload).unwrap();
        assert_eq!(spec.party_id, Uuid::parse_str(VENDOR).unwrap());
        assert_eq!(spec.currency, "INR");
        assert!(spec.budget_id.is_none() && spec.book_id.is_none() && spec.po_ref.is_none());
        assert_eq!(spec.lines.len(), 2);
        assert_eq!(spec.lines[0].line_kind, "GOODS");
        assert_eq!(spec.lines[1].line_kind, "SERVICE");
        assert_eq!(spec.lines[0].description, "Office chair");
        assert_eq!(spec.lines[0].ordered_qty, dec("3"));
        assert_eq!(spec.lines[0].unit_price, dec("2500.5"));
        for l in &spec.lines {
            assert!(l.requisition_line_id.is_none());
            assert!(l.catalog_item_id.is_none() && l.uom_code.is_none());
            assert!(l.account_id.is_none() && l.dimension_set_id.is_none());
            assert_eq!(l.over_tolerance_pct, Decimal::ZERO);
        }

        let mut full = requisition_base();
        full["vendor_id"] = json!(VENDOR);
        full["needed_by"] = json!("2027-01-05");
        full["justification"] = json!("New starter");
        let spec = requisition_spec_from(&requisition(full).unwrap()).unwrap();
        assert_eq!(spec.party_id, Some(Uuid::parse_str(VENDOR).unwrap()));
        assert_eq!(spec.currency, "INR");
        assert_eq!(spec.needed_by.unwrap().naive().to_string(), "2027-01-05");
        assert_eq!(spec.justification.as_deref(), Some("New starter"));
        assert!(spec.budget_id.is_none() && spec.book_id.is_none());
        assert_eq!(spec.lines.len(), 1);
        assert_eq!(spec.lines[0].line_kind, "GOODS");
        assert_eq!(spec.lines[0].quantity, dec("2"));
        assert_eq!(spec.lines[0].estimated_unit_price, dec("80000"));
        assert!(spec.lines[0].catalog_item_id.is_none() && spec.lines[0].uom_code.is_none());
        assert!(spec.lines[0].account_id.is_none() && spec.lines[0].dimension_set_id.is_none());

        let plain = requisition_spec_from(&requisition(requisition_base()).unwrap()).unwrap();
        assert!(plain.party_id.is_none() && plain.needed_by.is_none());
        assert!(plain.justification.is_none());
    }

    #[test]
    fn a_spec_is_never_built_from_a_payload_that_was_not_normalised() {
        assert!(order_spec_from(&json!({})).is_none());
        assert!(
            order_spec_from(&json!({"vendor_id": VENDOR, "currency": "INR", "lines": []}))
                .is_none()
        );
        assert!(requisition_spec_from(&json!({"currency": "INR", "lines": []})).is_none());
        let mut bad = requisition(requisition_base()).unwrap();
        bad["needed_by"] = json!("soon");
        assert!(requisition_spec_from(&bad).is_none());
    }

    #[test]
    fn only_an_active_vendor_can_be_ordered_from() {
        assert!(vendor_usable(true, true).is_ok());
        assert!(vendor_usable(false, true).is_err());
        assert!(vendor_usable(true, false).is_err());
    }

    #[test]
    fn the_tools_declare_creation_only_always_reviewed_amount_bearing_writes() {
        for tool in [
            &PROCUREMENT_CREATE_ORDER as &dyn ReachTool,
            &PROCUREMENT_CREATE_REQUISITION as &dyn ReachTool,
        ] {
            assert_eq!(tool.review(), Review::Always);
            assert_eq!(tool.undo(), Undo::CreationOnly);
            assert!(tool.compensator().is_none());
            assert!(tool.amount_bearing());
            assert_eq!(tool.groups(), &["procurement"]);
            assert_eq!(tool.caps_all(), &["bill:draft"]);
            assert!(tool.description().chars().count() <= 240);
            assert_eq!(tool.schema()["additionalProperties"], json!(false));
        }
        assert_eq!(PROCUREMENT_CREATE_ORDER.op(), "procurement.po.create");
        assert_eq!(
            PROCUREMENT_CREATE_REQUISITION.op(),
            "procurement.requisition.create"
        );
    }

    fn facts_for(vendor: Option<&str>, payload: &Value) -> ToolFacts {
        let (total, currency) = total_of(payload).unwrap();
        let mut facts = ToolFacts {
            amount: Some(format_money(&total)),
            currency: Some(currency),
            ..ToolFacts::default()
        };
        if let Some(vendor) = vendor {
            facts.display.insert("vendor_name".into(), json!(vendor));
        }
        facts
            .display
            .insert("line_count".into(), json!(lines_of(payload).len()));
        facts
    }

    #[test]
    fn the_approver_reads_the_order_by_vendor_name_and_total_never_an_id() {
        let payload = order(order_base()).unwrap();
        let facts = facts_for(Some("Acme Supplies"), &payload);
        let change = PROCUREMENT_CREATE_ORDER.readable(&payload, &facts);
        let text = serde_json::to_string(&change).unwrap();
        assert!(change
            .headline
            .contains("Create purchase order for Acme Supplies"));
        assert!(text.contains("7901.5000"));
        assert!(text.contains("INR"));
        assert!(text.contains("Office chair"));
        assert!(text.contains("not submitted"));
        assert!(text.contains("Not linked to a budget"));
        assert!(text.contains("Service"));
        assert!(!text.contains(&VENDOR.to_ascii_lowercase()));
        assert_eq!(change.lines.len(), 2);

        // Missing display entries never panic.
        let bare = PROCUREMENT_CREATE_ORDER.readable(&payload, &ToolFacts::default());
        assert!(bare.headline.contains("a vendor"));
        let view = PROCUREMENT_CREATE_ORDER.approval_view(&payload, &facts);
        assert_eq!(view, change);
    }

    #[test]
    fn the_approver_reads_the_requisition_with_its_date_and_justification() {
        let mut args = requisition_base();
        args["vendor_id"] = json!(VENDOR);
        args["needed_by"] = json!("2027-01-05");
        args["justification"] = json!("New starter laptop");
        let payload = requisition(args).unwrap();
        let facts = facts_for(Some("Acme Supplies"), &payload);
        let change = PROCUREMENT_CREATE_REQUISITION.readable(&payload, &facts);
        let text = serde_json::to_string(&change).unwrap();
        assert!(change
            .headline
            .contains("Create purchase requisition for Acme Supplies"));
        assert!(text.contains("160000.0000"));
        assert!(text.contains("2027-01-05"));
        assert!(text.contains("New starter laptop"));
        assert!(text.contains("Laptop"));
        assert!(text.contains("nothing is reserved"));
        assert!(!text.contains(&VENDOR.to_ascii_lowercase()));
        // Model-written text is never part of the headline.
        assert!(!change.headline.contains("New starter"));

        let plain = requisition(requisition_base()).unwrap();
        let bare = PROCUREMENT_CREATE_REQUISITION.readable(&plain, &ToolFacts::default());
        assert_eq!(bare.headline, "Create purchase requisition");
    }
}
