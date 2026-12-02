//! `sales.create_order`: raise a DRAFT sales order for a customer through
//! `sales.order.create`.
//!
//! Creation only: the order is numbered and committed to the customer when a
//! person confirms it, and nothing posts, reserves stock or drafts an invoice
//! here. The model sees the narrow schema a person would fill in on the screen:
//! the customer, the order date, up to 20 lines of description, quantity, unit
//! price, an optional line discount and an optional catalog item, plus an
//! optional requested delivery date, the customer's own reference and a memo.
//! The warehouse, stock reservation, book, tax code, unit of measure and status
//! are never the model's to set; the currency is the workspace's own (a model
//! may only restate it).
//!
//! The order total is the amount a policy may cap, so staging computes it
//! exactly the way the domain does (`orders::line_amounts`), from the payload and
//! the workspace currency read inside the facts transaction.
//!
//! It is `Review::Always`: a person's click is needed whatever the workspace
//! policy says, because an order is a commitment a customer can rely on.
//!
//! `inventory.create_item` is not offered here: `inventory.item.create` needs
//! `entity:manage` (it binds the three ledger accounts every stock movement
//! posts against), which a reach tool must not hold.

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
use crate::finance::context::{AccountingDate, CurrencyCode};
use crate::finance::copilot::grounding::resolver::read_tx;
use crate::finance::copilot::readable::{
    undo_sentence, Accounts, Change, ReadableChange, ReadableLine, Tax,
};
use crate::finance::sales::orders::{line_amounts, MAX_LINES as DOMAIN_MAX_LINES};
use crate::finance::sales::service::{self as sales, OP_ORDER_CREATE};
use crate::finance::sales::types::{SalesLineSpec, SalesOrderCreateSpec};
use crate::render::format_money;

const MAX_LINES: usize = 20;
const MAX_DESCRIPTION: usize = 200;
const MAX_REF: usize = 127;
const MAX_MEMO: usize = 500;
const KEYS: &[&str] = &[
    "party_id",
    "order_date",
    "requested_date",
    "order_ref",
    "currency",
    "memo",
    "lines",
];
const LINE_KEYS: &[&str] = &[
    "description",
    "quantity",
    "unit_price",
    "discount_percent",
    "catalog_item_id",
];
const MIN_YEAR: i32 = 2000;
const MAX_YEAR: i32 = 2100;

/// The largest quantity or unit price the NUMERIC(28,8) columns can hold, so an
/// oversized value is refused at staging, not by storage after a click.
fn max_numeric_28_8() -> Decimal {
    Decimal::from_str_exact("99999999999999999999.99999999").expect("constant")
}

/// The largest order total the NUMERIC(28,4) column holds.
fn max_total() -> Decimal {
    Decimal::from_str_exact("999999999999999999999999.9999").expect("constant")
}

pub struct SalesCreateOrderTool;

pub static SALES_CREATE_ORDER: SalesCreateOrderTool = SalesCreateOrderTool;

impl ReachTool for SalesCreateOrderTool {
    fn name(&self) -> &'static str {
        "sales.create_order"
    }
    fn op(&self) -> &'static str {
        OP_ORDER_CREATE
    }
    fn caps_all(&self) -> &'static [&'static str] {
        &["invoice:draft"]
    }
    fn review(&self) -> Review {
        Review::Always
    }
    fn amount_bearing(&self) -> bool {
        // The order total is the amount a policy may cap.
        true
    }
    fn undo(&self) -> Undo {
        // An order is only ever added as a draft; a person cancels it on its screen.
        Undo::CreationOnly
    }
    fn compensator(&self) -> Option<&'static str> {
        None
    }
    fn groups(&self) -> &'static [&'static str] {
        &["sales"]
    }
    fn description(&self) -> &'static str {
        "Create a DRAFT sales order for an existing customer: order date, lines (description, quantity, unit price, optional discount and catalog item), optional reference and memo. Nothing is confirmed or posted."
    }
    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "party_id": {"type": "string", "description": "The customer's id (look it up first; never invent one)."},
                "order_date": {"type": "string", "description": "YYYY-MM-DD."},
                "requested_date": {"type": "string", "description": "Optional requested delivery date, YYYY-MM-DD, not before the order date."},
                "order_ref": {"type": "string", "maxLength": MAX_REF, "description": "Optional customer reference, such as their PO number. Unique per customer."},
                "currency": {"type": "string", "description": "Optional 3-letter code; orders are in the workspace currency."},
                "memo": {"type": "string", "maxLength": MAX_MEMO},
                "lines": {
                    "type": "array",
                    "minItems": 1,
                    "maxItems": MAX_LINES,
                    "items": {
                        "type": "object",
                        "properties": {
                            "description": {"type": "string", "maxLength": MAX_DESCRIPTION},
                            "quantity": {"type": "string", "description": "Decimal string, at most 8 places, greater than 0."},
                            "unit_price": {"type": "string", "description": "Decimal string, at most 8 places, 0 or more."},
                            "discount_percent": {"type": "string", "description": "Optional decimal string 0 to 100, at most 6 places."},
                            "catalog_item_id": {"type": "string", "description": "Optional id of an active catalog item (look it up first; never invent one)."}
                        },
                        "required": ["description", "quantity", "unit_price"],
                        "additionalProperties": false
                    }
                }
            },
            "required": ["party_id", "order_date", "lines"],
            "additionalProperties": false
        })
    }

    fn normalise(&self, raw: &Value) -> Result<Value, ReachError> {
        let o = common::object(raw, "the arguments")?;
        common::only_keys(o, KEYS, "the arguments")?;
        let party_id = common::uuid(o, "party_id")?;
        let order_date = date(o, "order_date")?
            .ok_or_else(|| ReachError::Invalid("order_date is required".into()))?;
        let requested_date = date(o, "requested_date")?;
        if let Some(requested) = &requested_date {
            if requested.naive() < order_date.naive() {
                return Err(ReachError::Invalid(
                    "requested_date cannot be before order_date".into(),
                ));
            }
        }
        let raw_lines = o
            .get("lines")
            .and_then(Value::as_array)
            .ok_or_else(|| ReachError::Invalid("lines is required".into()))?;
        if raw_lines.is_empty() || raw_lines.len() > MAX_LINES.min(DOMAIN_MAX_LINES) {
            return Err(ReachError::Invalid(format!(
                "lines must have 1 to {MAX_LINES} entries"
            )));
        }
        let mut lines = Vec::with_capacity(raw_lines.len());
        for line in raw_lines {
            let l = common::object(line, "a line")?;
            common::only_keys(l, LINE_KEYS, "a line")?;
            let description =
                common::text(l, "description", MAX_DESCRIPTION, true)?.unwrap_or_default();
            let quantity = common::decimal(
                l,
                "quantity",
                8,
                Decimal::ZERO,
                true,
                Some(max_numeric_28_8()),
            )?
            .ok_or_else(|| ReachError::Invalid("quantity is required".into()))?;
            let unit_price = common::decimal(
                l,
                "unit_price",
                8,
                Decimal::ZERO,
                false,
                Some(max_numeric_28_8()),
            )?
            .ok_or_else(|| ReachError::Invalid("unit_price is required".into()))?;
            let discount = common::decimal(
                l,
                "discount_percent",
                6,
                Decimal::ZERO,
                false,
                Some(Decimal::from(100u32)),
            )?;
            let mut out = Map::new();
            out.insert("description".into(), json!(description));
            out.insert("quantity".into(), json!(quantity.to_string()));
            out.insert("unit_price".into(), json!(unit_price.to_string()));
            if let Some(d) = discount {
                out.insert("discount_percent".into(), json!(d.to_string()));
            }
            if !matches!(l.get("catalog_item_id"), None | Some(Value::Null)) {
                out.insert(
                    "catalog_item_id".into(),
                    json!(common::uuid(l, "catalog_item_id")?.to_string()),
                );
            }
            lines.push(Value::Object(out));
        }
        let mut out = Map::new();
        out.insert("party_id".into(), json!(party_id.to_string()));
        out.insert("order_date".into(), json!(order_date.to_db_string()));
        if let Some(requested) = requested_date {
            out.insert("requested_date".into(), json!(requested.to_db_string()));
        }
        if let Some(reference) = common::text(o, "order_ref", MAX_REF, false)? {
            if !reference.is_empty() {
                out.insert("order_ref".into(), json!(reference));
            }
        }
        if !matches!(o.get("currency"), None | Some(Value::Null)) {
            out.insert("currency".into(), json!(common::currency(o, "currency")?));
        }
        if let Some(memo) = common::text(o, "memo", MAX_MEMO, false)? {
            if !memo.is_empty() {
                out.insert("memo".into(), json!(memo));
            }
        }
        out.insert("lines".into(), Value::Array(lines));
        let payload = Value::Object(out);
        // Overflow and bad discounts fail here, as the domain would after a click.
        // The currency does not change the arithmetic, only the workspace's own
        // code is needed to read it, so any supported one proves the lines.
        let any = CurrencyCode::parse("USD")
            .map_err(|_| ReachError::Dependency("temporarily unavailable".into()))?;
        order_total(&payload, any)?;
        Ok(payload)
    }

    fn facts<'a>(
        &'a self,
        registry: &'a DbRegistry,
        ctx: &'a ResolvedExecutionContext,
        payload: &'a Value,
    ) -> BoxFut<'a, Result<ToolFacts, ReachError>> {
        Box::pin(async move {
            // The order is raised in the context's book; with none the command
            // refuses after the click.
            if ctx.book_id().is_none() {
                return Err(ReachError::Invalid(
                    "the workspace has no accounting book to raise the order in".into(),
                ));
            }
            let entity = ctx.entity_id();
            let party_id = payload["party_id"].as_str().unwrap_or_default().to_string();
            let item_ids = catalog_ids(payload);
            let ref_norm = payload
                .get("order_ref")
                .and_then(Value::as_str)
                .map(|r| r.trim().to_uppercase())
                .filter(|r| !r.is_empty());
            let read = read_tx(registry, ctx, move |tx| {
                Box::pin(async move {
                    let party = tx
                        .query_one(Statement::from_sql_and_values(
                            DbBackend::Postgres,
                            "SELECT p.display_name, p.status, EXISTS ( \
                               SELECT 1 FROM party_roles r WHERE r.party_id = p.party_id \
                               AND r.role = 'CUSTOMER' AND r.closed_at IS NULL) AS has_role \
                             FROM parties p WHERE p.party_id = $1::uuid AND p.entity_id = $2::uuid",
                            vec![party_id.clone().into(), entity.to_string().into()],
                        ))
                        .await?
                        .map(|r| {
                            (
                                r.try_get::<String>("", "display_name").unwrap_or_default(),
                                r.try_get::<String>("", "status").unwrap_or_default() == "ACTIVE",
                                r.try_get::<bool>("", "has_role").unwrap_or(false),
                            )
                        });
                    let currency = tx
                        .query_one(Statement::from_sql_and_values(
                            DbBackend::Postgres,
                            "SELECT functional_currency::text AS currency \
                             FROM legal_entity_profile WHERE entity_id = $1::uuid",
                            vec![entity.to_string().into()],
                        ))
                        .await?
                        .and_then(|r| r.try_get::<String>("", "currency").ok());
                    let mut items = Vec::with_capacity(item_ids.len());
                    for id in &item_ids {
                        let row = tx
                            .query_one(Statement::from_sql_and_values(
                                DbBackend::Postgres,
                                "SELECT label, status FROM catalog_items \
                                 WHERE catalog_item_id = $1::uuid AND entity_id = $2::uuid",
                                vec![id.clone().into(), entity.to_string().into()],
                            ))
                            .await?
                            .map(|r| {
                                (
                                    r.try_get::<String>("", "label").unwrap_or_default(),
                                    r.try_get::<String>("", "status").unwrap_or_default()
                                        == "ACTIVE",
                                )
                            });
                        items.push((id.clone(), row));
                    }
                    let ref_in_use = match &ref_norm {
                        Some(norm) => tx
                            .query_one(Statement::from_sql_and_values(
                                DbBackend::Postgres,
                                "SELECT 1 AS one FROM sales_orders \
                                 WHERE entity_id = $1::uuid AND party_id = $2::uuid \
                                   AND order_ref_norm = $3",
                                vec![
                                    entity.to_string().into(),
                                    party_id.clone().into(),
                                    norm.clone().into(),
                                ],
                            ))
                            .await?
                            .is_some(),
                        None => false,
                    };
                    Ok(Staged {
                        party,
                        currency,
                        items,
                        ref_in_use,
                    })
                })
            })
            .await;
            let staged = match read {
                Ok((staged, _)) => staged,
                Err(e) => {
                    tracing::warn!(error = %e, "sales order facts read failed");
                    return Err(ReachError::Dependency("temporarily unavailable".into()));
                }
            };
            let Some((customer, active, is_customer)) = staged.party else {
                return Err(ReachError::Invalid("the customer does not exist".into()));
            };
            if !active {
                return Err(ReachError::Invalid("the customer is not active".into()));
            }
            if !is_customer {
                return Err(ReachError::Invalid("the party is not a customer".into()));
            }
            let currency = staged
                .currency
                .map(|c| c.trim().to_string())
                .ok_or_else(|| ReachError::Dependency("temporarily unavailable".into()))?;
            if let Some(asked) = payload.get("currency").and_then(Value::as_str) {
                if asked != currency {
                    return Err(ReachError::Invalid(format!(
                        "orders are raised in the workspace currency {currency}, not {asked}"
                    )));
                }
            }
            let mut labels = Map::new();
            for (id, row) in &staged.items {
                match row {
                    None => {
                        return Err(ReachError::Invalid("a catalog item does not exist".into()))
                    }
                    Some((label, false)) => {
                        return Err(ReachError::Invalid(format!(
                            "the catalog item {label} is not active"
                        )))
                    }
                    Some((label, true)) => {
                        // Shown per line, by position, never by id.
                        for (i, line) in lines_of(payload).iter().enumerate() {
                            if line.get("catalog_item_id").and_then(Value::as_str)
                                == Some(id.as_str())
                            {
                                labels.insert((i + 1).to_string(), json!(label));
                            }
                        }
                    }
                }
            }
            if staged.ref_in_use {
                return Err(ReachError::Invalid(
                    "this customer already has an order with that reference".into(),
                ));
            }
            let code = CurrencyCode::parse(&currency)
                .map_err(|_| ReachError::Dependency("temporarily unavailable".into()))?;
            let total = order_total(payload, code)?;
            let mut display = Map::new();
            display.insert("customer_name".into(), json!(customer));
            display.insert("order_total".into(), json!(format_money(&total)));
            display.insert("line_count".into(), json!(lines_of(payload).len()));
            display.insert("item_labels".into(), Value::Object(labels));
            Ok(ToolFacts {
                amount: Some(format_money(&total)),
                currency: Some(currency),
                display,
                ..ToolFacts::default()
            })
        })
    }

    fn exec<'a>(
        &'a self,
        registry: &'a DbRegistry,
        ctx: &'a ResolvedExecutionContext,
        idempotency_key: &'a str,
        payload: &'a Value,
    ) -> BoxFut<'a, Result<Execution, CommandError>> {
        Box::pin(async move {
            let spec = spec_from(payload)
                .ok_or_else(|| CommandError::forbidden("sales_order_payload_invalid"))?;
            sales::create_order(registry, ctx, idempotency_key, spec)
                .await
                .map_err(CommandError::from)
        })
    }

    fn readable(&self, payload: &Value, facts: &ToolFacts) -> ReadableChange {
        let customer = facts
            .display
            .get("customer_name")
            .and_then(Value::as_str)
            .unwrap_or("the customer");
        let subject = format!("Create sales order for {customer}");
        let labels = facts.display.get("item_labels").and_then(Value::as_object);
        let lines: Vec<ReadableLine> = lines_of(payload)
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
            .collect();
        let mut change = ReadableChange::new(
            subject.clone(),
            Accounts::None {
                reason: "No ledger entry is written; a sales order posts nothing.".to_string(),
            },
            Tax::None {
                reason: "No tax is recorded on the order.".to_string(),
            },
            undo_sentence(self.undo()),
        )
        .with_amount(facts.amount.clone(), facts.currency.clone())
        .with_change(Change {
            subject: subject.clone(),
            field: "Status".to_string(),
            before: None,
            after: Some("Draft, not confirmed; nothing is reserved or posted".to_string()),
        })
        .with_lines(lines);
        for (field, key) in [
            ("Order date", "order_date"),
            ("Requested delivery", "requested_date"),
        ] {
            if let Some(value) = payload.get(key).and_then(Value::as_str) {
                change = change.with_change(Change {
                    subject: subject.clone(),
                    field: field.to_string(),
                    before: None,
                    after: Some(value.to_string()),
                });
            }
        }
        if let Some(labels) = labels {
            for (ordinal, label) in labels {
                if let Some(label) = label.as_str() {
                    change = change.with_change(Change {
                        subject: format!("Line {ordinal}"),
                        field: "Catalog item".to_string(),
                        before: None,
                        after: Some(label.to_string()),
                    });
                }
            }
        }
        change
            .with_model_text(
                "Customer reference",
                payload["order_ref"].as_str().unwrap_or_default(),
            )
            .with_model_text("Memo", payload["memo"].as_str().unwrap_or_default())
    }
}

/// What staging read for one order.
struct Staged {
    /// Display name, whether it is active and whether it holds a live CUSTOMER role.
    party: Option<(String, bool, bool)>,
    /// The workspace's functional currency, the only one orders carry.
    currency: Option<String>,
    /// Each catalog item named by a line: its label and whether it is active.
    items: Vec<(String, Option<(String, bool)>)>,
    /// Whether this customer already has an order with the same reference.
    ref_in_use: bool,
}

fn lines_of(payload: &Value) -> &[Value] {
    payload
        .get("lines")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[])
}

/// The distinct catalog items the lines name, in order of first use.
fn catalog_ids(payload: &Value) -> Vec<String> {
    let mut ids: Vec<String> = Vec::new();
    for line in lines_of(payload) {
        if let Some(id) = line.get("catalog_item_id").and_then(Value::as_str) {
            if !ids.iter().any(|seen| seen == id) {
                ids.push(id.to_string());
            }
        }
    }
    ids
}

fn dec(v: &Value, key: &str) -> Option<Decimal> {
    v.get(key)
        .and_then(Value::as_str)
        .and_then(|s| Decimal::from_str_exact(s).ok())
}

/// A strict ISO date in a sane year, canonicalised. `None` when absent.
fn date(o: &Map<String, Value>, key: &str) -> Result<Option<AccountingDate>, ReachError> {
    let raw = match o.get(key) {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::String(s)) => s.trim(),
        Some(_) => return Err(ReachError::Invalid(format!("{key} must be a date"))),
    };
    let parsed = AccountingDate::parse(raw)
        .map_err(|_| ReachError::Invalid(format!("{key} must be a date as YYYY-MM-DD")))?;
    let year = chrono::Datelike::year(&parsed.naive());
    if !(MIN_YEAR..=MAX_YEAR).contains(&year) {
        return Err(ReachError::Invalid(format!("{key} is out of range")));
    }
    Ok(Some(parsed))
}

/// The order total: the sum of every line's net amount, computed by the same
/// function the domain uses, with checked arithmetic and no binary float.
fn order_total(payload: &Value, currency: CurrencyCode) -> Result<Decimal, ReachError> {
    let mut total = Decimal::ZERO;
    for line in lines_of(payload) {
        let amounts = line_amounts(
            dec(line, "quantity").unwrap_or_default(),
            dec(line, "unit_price").unwrap_or_default(),
            dec(line, "discount_percent").unwrap_or(Decimal::ZERO),
            currency,
        )
        .map_err(|e| ReachError::Invalid(format!("the lines are not valid: {}", e.reason())))?;
        total = total
            .checked_add(amounts.net)
            .filter(|t| *t <= max_total())
            .ok_or_else(|| ReachError::Invalid("the order total is too large".into()))?;
    }
    Ok(total)
}

/// The domain spec for a normalised payload. Everything a model may not choose
/// (book, warehouse, stock reservation, unit of measure, tax code) is fixed here.
fn spec_from(payload: &Value) -> Option<SalesOrderCreateSpec> {
    let lines = lines_of(payload)
        .iter()
        .map(|l| {
            Some(SalesLineSpec {
                catalog_item_id: match l.get("catalog_item_id").and_then(Value::as_str) {
                    Some(id) => Some(Uuid::parse_str(id).ok()?),
                    None => None,
                },
                description: l["description"].as_str()?.to_string(),
                uom_code: None,
                ordered_qty: dec(l, "quantity")?,
                unit_price: dec(l, "unit_price")?,
                discount_percent: match l.get("discount_percent") {
                    Some(_) => dec(l, "discount_percent")?,
                    None => Decimal::ZERO,
                },
                tax_code: None,
            })
        })
        .collect::<Option<Vec<_>>>()?;
    if lines.is_empty() {
        return None;
    }
    Some(SalesOrderCreateSpec {
        book_id: None,
        party_id: Uuid::parse_str(payload["party_id"].as_str()?).ok()?,
        order_ref: payload
            .get("order_ref")
            .and_then(Value::as_str)
            .map(str::to_string),
        order_date: AccountingDate::parse(payload["order_date"].as_str()?).ok()?,
        requested_date: match payload.get("requested_date").and_then(Value::as_str) {
            Some(d) => Some(AccountingDate::parse(d).ok()?),
            None => None,
        },
        currency: payload
            .get("currency")
            .and_then(Value::as_str)
            .map(str::to_string),
        warehouse_id: None,
        reserve_stock: false,
        memo: payload
            .get("memo")
            .and_then(Value::as_str)
            .map(str::to_string),
        lines,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const CUSTOMER: &str = "6F9619FF-8B86-D011-B42D-00C04FC964FF";
    const ITEM: &str = "7a9619ff-8b86-d011-b42d-00c04fc964aa";

    fn norm(args: Value) -> Result<Value, ReachError> {
        SALES_CREATE_ORDER.normalise(&args)
    }

    fn base() -> Value {
        json!({
            "party_id": CUSTOMER,
            "order_date": " 2026-12-02 ",
            "lines": [
                {"description": "  Widget  ", "quantity": "2.00", "unit_price": "10.50", "discount_percent": "10.0"}
            ]
        })
    }

    fn with(key: &str, value: Value) -> Value {
        let mut args = base();
        args[key] = value;
        args
    }

    fn with_line(key: &str, value: Value) -> Value {
        let mut args = base();
        args["lines"][0][key] = value;
        args
    }

    #[test]
    fn a_request_is_canonicalised_and_normalises_to_itself() {
        let n = norm(base()).unwrap();
        assert_eq!(n["party_id"], CUSTOMER.to_ascii_lowercase());
        assert_eq!(n["order_date"], "2026-12-02");
        assert_eq!(n["lines"][0]["description"], "Widget");
        assert_eq!(n["lines"][0]["quantity"], "2");
        assert_eq!(n["lines"][0]["unit_price"], "10.5");
        assert_eq!(n["lines"][0]["discount_percent"], "10");
        for key in ["requested_date", "order_ref", "currency", "memo"] {
            assert!(n.get(key).is_none(), "{key}");
        }
        assert_eq!(norm(n.clone()).unwrap(), n);
    }

    #[test]
    fn optional_fields_are_canonicalised_and_survive_a_second_pass() {
        let n = norm(json!({
            "party_id": CUSTOMER,
            "order_date": "2026-12-02",
            "requested_date": "2026-12-20",
            "order_ref": "  po-77  ",
            "currency": "inr",
            "memo": "  deliver after 10am  ",
            "lines": [
                {"description": "A", "quantity": "1", "unit_price": "0", "catalog_item_id": ITEM.to_ascii_uppercase()},
                {"description": "B", "quantity": "0.5", "unit_price": "3"}
            ]
        }))
        .unwrap();
        assert_eq!(n["order_date"], "2026-12-02");
        assert_eq!(n["requested_date"], "2026-12-20");
        assert_eq!(n["order_ref"], "po-77");
        assert_eq!(n["currency"], "INR");
        assert_eq!(n["memo"], "deliver after 10am");
        assert_eq!(n["lines"][0]["catalog_item_id"], ITEM);
        assert_eq!(n["lines"][0]["unit_price"], "0");
        assert_eq!(norm(n.clone()).unwrap(), n);
    }

    #[test]
    fn blank_optional_fields_are_left_out() {
        let mut args = base();
        args["order_ref"] = json!("  ");
        args["memo"] = json!("");
        args["requested_date"] = Value::Null;
        args["lines"][0]["catalog_item_id"] = Value::Null;
        let n = norm(args).unwrap();
        for key in ["order_ref", "memo", "requested_date"] {
            assert!(n.get(key).is_none(), "{key}");
        }
        assert!(n["lines"][0].get("catalog_item_id").is_none());
    }

    #[test]
    fn what_a_model_may_not_choose_is_refused() {
        for (key, value) in [
            ("book_id", json!(CUSTOMER)),
            ("warehouse_id", json!(CUSTOMER)),
            ("reserve_stock", json!(true)),
            ("status", json!("CONFIRMED")),
            ("lifecycle", json!("CONFIRMED")),
            ("order_number", json!("SO-000001")),
            ("source_channel", json!("API")),
            ("sales_order_id", json!(CUSTOMER)),
            ("approved", json!(true)),
        ] {
            assert!(norm(with(key, value)).is_err(), "{key} accepted");
        }
        for (key, value) in [
            ("tax_code", json!("GST18")),
            ("uom_code", json!("KG")),
            ("inv_item_id", json!(CUSTOMER)),
            ("delivered_qty", json!("1")),
            ("extended_amount", json!("21")),
        ] {
            assert!(norm(with_line(key, value)).is_err(), "line {key} accepted");
        }
    }

    #[test]
    fn bad_values_fail_inline_before_any_approval() {
        let mut no_lines = base();
        no_lines["lines"] = json!([]);
        let mut many = base();
        many["lines"] = json!((0..21)
            .map(|i| json!({"description": format!("L{i}"), "quantity": "1", "unit_price": "1"}))
            .collect::<Vec<_>>());
        let mut one_each = base();
        one_each["lines"] = json!("nope");
        for args in [
            json!("not an object"),
            json!({"order_date": "2026-12-02", "lines": base()["lines"].clone()}),
            json!({"party_id": CUSTOMER, "lines": base()["lines"].clone()}),
            json!({"party_id": CUSTOMER, "order_date": "2026-12-02"}),
            with("party_id", json!("not-an-id")),
            with("order_date", json!("02/12/2026")),
            with("order_date", json!("2026-02-30")),
            with("order_date", json!("1999-12-31")),
            with("order_date", json!("2101-01-01")),
            with("order_date", json!(20261202)),
            with("requested_date", json!("2026-12-01")),
            with("requested_date", json!("tomorrow")),
            with("order_ref", json!("r".repeat(128))),
            with("order_ref", json!("po\u{0}1")),
            with("currency", json!("rupee")),
            with("memo", json!("m".repeat(501))),
            with("memo", json!("hi\u{202E}there")),
            no_lines,
            many,
            one_each,
            with_line("description", json!("   ")),
            with_line("description", json!("d".repeat(201))),
            with_line("description", json!("a\u{200B}b")),
            with_line("quantity", json!("0")),
            with_line("quantity", json!("-1")),
            with_line("quantity", json!(2)),
            with_line("quantity", json!(1.5)),
            with_line("quantity", json!("1.123456789")),
            with_line("quantity", json!("100000000000000000000")),
            with_line("unit_price", json!("-0.01")),
            with_line("unit_price", json!("1.123456789")),
            with_line("unit_price", json!(10)),
            with_line("unit_price", json!("abc")),
            with_line("discount_percent", json!("100.01")),
            with_line("discount_percent", json!("-1")),
            with_line("discount_percent", json!("1.1234567")),
            with_line("discount_percent", json!(10)),
            with_line("catalog_item_id", json!("not-an-id")),
        ] {
            assert!(norm(args.clone()).is_err(), "{args}");
        }
        // The boundaries themselves are fine.
        assert!(norm(with_line("discount_percent", json!("100"))).is_ok());
        assert!(norm(with_line("quantity", json!("0.00000001"))).is_ok());
        assert!(norm(with_line("unit_price", json!("0"))).is_ok());
        assert!(norm(with("order_date", json!("2000-01-01"))).is_ok());
    }

    #[test]
    fn a_total_that_cannot_be_stored_is_refused_at_staging() {
        let mut args = base();
        args["lines"] = json!([
            {"description": "A", "quantity": "99999999999999999999", "unit_price": "99999999999999999999"}
        ]);
        assert!(norm(args).is_err());
    }

    #[test]
    fn the_order_total_is_exact_and_matches_the_domain_rounding() {
        let inr = CurrencyCode::parse("INR").unwrap();
        let payload = norm(base()).unwrap();
        // 2 x 10.50 = 21.00, less 10% = 18.90.
        let total = order_total(&payload, inr).unwrap();
        assert_eq!(format_money(&total), "18.9000");
        let mut two = base();
        two["lines"] = json!([
            {"description": "A", "quantity": "3", "unit_price": "0.33333333"},
            {"description": "B", "quantity": "1", "unit_price": "5"}
        ]);
        let total = order_total(&norm(two).unwrap(), inr).unwrap();
        assert_eq!(format_money(&total), "6.0000");
    }

    #[test]
    fn the_domain_spec_pins_everything_the_model_cannot_choose() {
        let payload = norm(json!({
            "party_id": CUSTOMER,
            "order_date": "2026-12-02",
            "requested_date": "2026-12-09",
            "order_ref": "PO-1",
            "memo": "hi",
            "lines": [
                {"description": "A", "quantity": "2", "unit_price": "1.5", "catalog_item_id": ITEM},
                {"description": "B", "quantity": "1", "unit_price": "4", "discount_percent": "12.5"}
            ]
        }))
        .unwrap();
        let spec = spec_from(&payload).unwrap();
        assert_eq!(spec.party_id, Uuid::parse_str(CUSTOMER).unwrap());
        assert_eq!(spec.order_date.to_db_string(), "2026-12-02");
        assert_eq!(
            spec.requested_date.map(|d| d.to_db_string()).as_deref(),
            Some("2026-12-09")
        );
        assert_eq!(spec.order_ref.as_deref(), Some("PO-1"));
        assert_eq!(spec.memo.as_deref(), Some("hi"));
        assert!(spec.book_id.is_none() && spec.warehouse_id.is_none());
        assert!(!spec.reserve_stock);
        assert!(spec.currency.is_none());
        assert_eq!(spec.lines.len(), 2);
        assert_eq!(
            spec.lines[0].catalog_item_id,
            Some(Uuid::parse_str(ITEM).unwrap())
        );
        assert_eq!(spec.lines[0].ordered_qty, Decimal::from(2u32));
        assert_eq!(spec.lines[0].discount_percent, Decimal::ZERO);
        assert!(spec.lines[1].catalog_item_id.is_none());
        assert_eq!(
            spec.lines[1].discount_percent,
            Decimal::from_str_exact("12.5").unwrap()
        );
        for line in &spec.lines {
            assert!(line.uom_code.is_none() && line.tax_code.is_none());
        }
        // A payload that is not normalised has no spec.
        assert!(spec_from(&json!({})).is_none());
    }

    #[test]
    fn the_tool_declares_a_creation_only_reviewed_amount_bearing_write() {
        assert_eq!(SALES_CREATE_ORDER.review(), Review::Always);
        assert_eq!(SALES_CREATE_ORDER.undo(), Undo::CreationOnly);
        assert!(SALES_CREATE_ORDER.compensator().is_none());
        assert!(SALES_CREATE_ORDER.amount_bearing());
        assert_eq!(SALES_CREATE_ORDER.op(), "sales.order.create");
        assert_eq!(SALES_CREATE_ORDER.groups(), &["sales"]);
        assert!(SALES_CREATE_ORDER.description().chars().count() <= 240);
        assert_eq!(
            SALES_CREATE_ORDER.schema()["additionalProperties"],
            json!(false)
        );
    }

    #[test]
    fn the_approver_reads_who_it_is_for_what_and_how_much_and_never_an_id() {
        let payload = norm(json!({
            "party_id": CUSTOMER,
            "order_date": "2026-12-02",
            "requested_date": "2026-12-09",
            "order_ref": "PO-1",
            "memo": "deliver after 10am",
            "lines": [
                {"description": "Widget", "quantity": "2", "unit_price": "10.5", "discount_percent": "10", "catalog_item_id": ITEM}
            ]
        }))
        .unwrap();
        let mut facts = ToolFacts {
            amount: Some("18.9000".to_string()),
            currency: Some("INR".to_string()),
            ..ToolFacts::default()
        };
        facts
            .display
            .insert("customer_name".into(), json!("Acme Traders"));
        facts
            .display
            .insert("item_labels".into(), json!({"1": "Widget (blue)"}));
        let readable = SALES_CREATE_ORDER.readable(&payload, &facts);
        let text = serde_json::to_string(&readable).unwrap();
        assert!(text.contains("Create sales order for Acme Traders"));
        assert!(text.contains("18.9000") && text.contains("INR"));
        assert!(text.contains("2026-12-09"));
        assert!(text.contains("PO-1") && text.contains("deliver after 10am"));
        assert!(text.contains("Widget (blue)"));
        assert!(text.contains("not confirmed"));
        assert!(!text
            .to_ascii_lowercase()
            .contains(&CUSTOMER.to_ascii_lowercase()));
        assert!(!text.contains(ITEM));
        assert_eq!(readable.lines.len(), 1);
    }

    #[test]
    fn the_preview_reads_without_facts() {
        let payload = norm(base()).unwrap();
        let readable = SALES_CREATE_ORDER.readable(&payload, &ToolFacts::default());
        assert!(readable.headline.contains("the customer"));
        assert!(readable.amount.is_none());
    }
}
