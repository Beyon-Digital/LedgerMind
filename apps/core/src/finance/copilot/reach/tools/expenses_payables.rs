//! `expenses.register_claim` and `payables.register_bill`: the intake steps of
//! the expense and supplier-bill lifecycles, through `expenses.claim.register`
//! and `payables.bill.register`. Neither submits, approves, posts or pays
//! anything: a claim is saved as a draft report, a bill is recorded as received
//! for review. Both are `Review::Always`, so a person's click is needed whatever
//! the workspace policy says.
//!
//! Claim. The model chooses who is claiming (an employee, looked up first), the
//! claim's own reference, the report date, the currency, an optional memo and up
//! to 20 lines of description, date, category (the five the screen offers) and
//! amount. A line may also say what its receipt does: what was bought (a catalog
//! item, or an HSN or SAC code), the tax code charged and the supplier's own
//! invoice. Whether the tax is claimed is the books' to decide from those, and
//! what they decide is shown before the click; an answer on credit is a person's
//! and is refused here. Everything else is pinned: every line is paid personally
//! (a card-paid line needs a card party), no receipts, no rate-computed line, no
//! account on a line, no reimbursement bank detail, and the source channel is
//! `API`. Staging checks the claimant is an active employee (a PAYEE party) and
//! that the reference is not already taken, so nothing fails after a click.
//!
//! Bill. The domain registers an existing DRAFT supplier bill (the one
//! `ap.draft_bill` or a person saved), so the model names that draft and the
//! vendor's own invoice number and invoice date; the lines and amounts are the
//! draft's and are read, never typed here. It cannot attach evidence, pin a
//! payee or bank detail, or register past a reference collision. Staging checks
//! the draft is a bill still in draft with a vendor, that every line has its tax
//! decided, and that the vendor has no bill with that number; the approver reads
//! the vendor, the number and the draft's gross total.

use std::collections::BTreeMap;

use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DbBackend, Statement};
use serde_json::{json, Map, Value};
use uuid::Uuid;

use super::super::tool::{BoxFut, ReachError, ReachTool, Review, ToolFacts, Undo};
use super::common;
use super::draft::read_items;
use super::everyday::{broken, look};
use crate::db::DbRegistry;
use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::error::CommandError;
use crate::finance::commands::uow::Execution;
use crate::finance::commercial::documents::types::{DocumentKind, DocumentStatus, SupplierInvoice};
use crate::finance::commercial::documents::{drafts, input_credit, issue_tax, rows as doc_rows};
use crate::finance::context::{error as vocab, AccountingDate};
use crate::finance::copilot::grounding::resolver::read_tx;
use crate::finance::copilot::grounding::GroundingError;
use crate::finance::copilot::readable::{
    undo_sentence, Accounts, Change, ReadableChange, ReadableLine, Tax, TaxByCode,
};
use crate::finance::expenses::service::{self as expenses, OP_REGISTER as OP_CLAIM_REGISTER};
use crate::finance::expenses::types::{
    ClaimLineSpec, LinePreviewSpec, PaidBy, RegisterSpec as ClaimSpec,
};
use crate::finance::payables::service::{self as payables, OP_REGISTER as OP_BILL_REGISTER};
use crate::finance::payables::types::RegisterSpec as BillSpec;
use crate::finance::quick_entry::PurchaseFacts;
use crate::render::format_money;

const MAX_LINES: usize = 20;
const MAX_REFERENCE_BYTES: usize = 127;
const MAX_DESCRIPTION: usize = 200;
const MAX_MEMO: usize = 500;
/// The spend categories the "New expense" screen offers.
const CATEGORIES: &[&str] = &["TRAVEL", "MEALS", "SUPPLIES", "SOFTWARE", "OTHER"];
const CLAIM_KEYS: &[&str] = &[
    "employee_party_id",
    "claim_reference",
    "report_date",
    "currency",
    "memo",
    "lines",
];
const CLAIM_LINE_KEYS: &[&str] = &[
    "description",
    "expense_date",
    "category",
    "amount",
    "catalog_item_id",
    "hsn_sac",
    "tax_code",
    "supplier_invoice",
];
const BILL_KEYS: &[&str] = &["header_id", "vendor_reference", "vendor_invoice_date"];

fn invalid(msg: impl Into<String>) -> ReachError {
    ReachError::Invalid(msg.into())
}

fn unavailable() -> ReachError {
    ReachError::Dependency("temporarily unavailable".into())
}

/// The largest amount the NUMERIC(28,4) columns hold with room for 20 lines to
/// add up, so an oversized value is refused at staging, not by storage.
fn max_amount() -> Decimal {
    Decimal::from_str_exact("999999999999999.9999").expect("constant")
}

/// A strict `YYYY-MM-DD` date, re-emitted in that form, in a sane range.
fn date(o: &Map<String, Value>, key: &str) -> Result<String, ReachError> {
    let raw = common::text(o, key, 10, true)?.unwrap_or_default();
    let parsed = chrono::NaiveDate::parse_from_str(&raw, "%Y-%m-%d")
        .map_err(|_| invalid(format!("{key} must be a date as YYYY-MM-DD")))?;
    let canonical = parsed.format("%Y-%m-%d").to_string();
    if canonical != raw {
        return Err(invalid(format!("{key} must be a date as YYYY-MM-DD")));
    }
    let year = chrono::Datelike::year(&parsed);
    if !(2000..=2100).contains(&year) {
        return Err(invalid(format!("{key} is out of range")));
    }
    Ok(canonical)
}

/// A vendor or claim reference: required, at most 127 bytes as written and once
/// upper-cased (the domain stores and compares the upper-cased form).
fn reference(o: &Map<String, Value>, key: &str) -> Result<String, ReachError> {
    let text = common::text(o, key, MAX_REFERENCE_BYTES, true)?.unwrap_or_default();
    if text.len() > MAX_REFERENCE_BYTES || text.to_uppercase().len() > MAX_REFERENCE_BYTES {
        return Err(invalid(format!(
            "{key} is longer than {MAX_REFERENCE_BYTES} characters"
        )));
    }
    Ok(text)
}

fn dec(v: &Value, key: &str) -> Option<Decimal> {
    v.get(key)
        .and_then(Value::as_str)
        .and_then(|s| Decimal::from_str_exact(s).ok())
}

fn lines_of(payload: &Value) -> &[Value] {
    payload
        .get("lines")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[])
}

/// The exact sum of the claim's line amounts; `None` if a line is unreadable or
/// the sum overflows.
fn total_of(payload: &Value) -> Option<Decimal> {
    lines_of(payload)
        .iter()
        .try_fold(Decimal::ZERO, |acc, l| acc.checked_add(dec(l, "amount")?))
}

fn display_str<'a>(facts: &'a ToolFacts, key: &str) -> Option<&'a str> {
    facts.display.get(key).and_then(Value::as_str)
}

fn title_case(token: &str) -> String {
    let mut chars = token.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + &chars.as_str().to_lowercase(),
        None => String::new(),
    }
}

// ---------------------------------------------------------------------------
// expenses.register_claim
// ---------------------------------------------------------------------------

pub struct ExpensesRegisterClaimTool;

pub static EXPENSES_REGISTER_CLAIM: ExpensesRegisterClaimTool = ExpensesRegisterClaimTool;

impl ReachTool for ExpensesRegisterClaimTool {
    fn name(&self) -> &'static str {
        "expenses.register_claim"
    }
    fn op(&self) -> &'static str {
        OP_CLAIM_REGISTER
    }
    fn caps_all(&self) -> &'static [&'static str] {
        &["bill:draft"]
    }
    fn review(&self) -> Review {
        Review::Always
    }
    fn undo(&self) -> Undo {
        // A claim is only ever saved as a draft; a person cancels it on its screen.
        Undo::CreationOnly
    }
    fn compensator(&self) -> Option<&'static str> {
        None
    }
    fn groups(&self) -> &'static [&'static str] {
        &["expenses"]
    }
    fn description(&self) -> &'static str {
        "Save an expense claim for an employee: reference, report date, currency and lines of description, date, category and amount. Not submitted; nothing is posted or paid."
    }
    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "employee_party_id": {"type": "string", "description": "The employee's id (look it up first; never invent one)."},
                "claim_reference": {"type": "string", "maxLength": MAX_REFERENCE_BYTES, "description": "The employee's own reference for the claim; it must not already be used for that employee."},
                "report_date": {"type": "string", "description": "YYYY-MM-DD."},
                "currency": {"type": "string", "description": "3-letter code, e.g. INR."},
                "memo": {"type": "string", "maxLength": MAX_MEMO},
                "lines": {
                    "type": "array",
                    "minItems": 1,
                    "maxItems": MAX_LINES,
                    "items": {
                        "type": "object",
                        "properties": {
                            "description": {"type": "string", "maxLength": MAX_DESCRIPTION},
                            "expense_date": {"type": "string", "description": "YYYY-MM-DD."},
                            "category": {"type": "string", "enum": CATEGORIES},
                            "amount": {"type": "string", "description": "Decimal string, at most 4 places, greater than 0: the amount on the receipt, tax included."},
                            "catalog_item_id": {"type": "string", "description": "Optional id of the active catalog item bought (look it up first; never invent one). Not with hsn_sac."},
                            "hsn_sac": {"type": "string", "description": "Optional HSN or SAC code of what was bought, 4, 6 or 8 digits. Not with catalog_item_id."},
                            "tax_code": {"type": "string", "description": "Optional tax code from the workspace's tax codes for the tax shown on the receipt. The books decide whether that tax is claimed."},
                            "supplier_invoice": {
                                "type": "object",
                                "description": "The supplier's own invoice exactly as the receipt shows it. Without it the tax is added to the cost.",
                                "properties": {
                                    "gstin": {"type": "string"},
                                    "number": {"type": "string", "maxLength": 100},
                                    "date": {"type": "string", "description": "YYYY-MM-DD."}
                                },
                                "required": ["gstin", "number", "date"],
                                "additionalProperties": false
                            }
                        },
                        "required": ["description", "expense_date", "category", "amount"],
                        "additionalProperties": false
                    }
                }
            },
            "required": ["employee_party_id", "claim_reference", "report_date", "currency", "lines"],
            "additionalProperties": false
        })
    }

    fn normalise(&self, raw: &Value) -> Result<Value, ReachError> {
        let o = common::object(raw, "the arguments")?;
        common::only_keys(o, CLAIM_KEYS, "the arguments")?;
        let employee = common::uuid(o, "employee_party_id")?;
        let claim_reference = reference(o, "claim_reference")?;
        let report_date = date(o, "report_date")?;
        let currency = common::currency(o, "currency")?;
        let memo = common::text(o, "memo", MAX_MEMO, false)?.filter(|m| !m.is_empty());
        let raw_lines = o
            .get("lines")
            .and_then(Value::as_array)
            .ok_or_else(|| invalid("lines is required"))?;
        if raw_lines.is_empty() || raw_lines.len() > MAX_LINES {
            return Err(invalid(format!("lines must have 1 to {MAX_LINES} entries")));
        }
        let mut lines = Vec::with_capacity(raw_lines.len());
        for line in raw_lines {
            let l = common::object(line, "a line")?;
            common::only_keys(l, CLAIM_LINE_KEYS, "a line")?;
            let description =
                common::text(l, "description", MAX_DESCRIPTION, true)?.unwrap_or_default();
            let expense_date = date(l, "expense_date")?;
            let category = category(l)?;
            let amount = common::decimal(l, "amount", 4, Decimal::ZERO, true, Some(max_amount()))?
                .ok_or_else(|| invalid("amount is required"))?;
            let mut out = json!({
                "description": description,
                "expense_date": expense_date,
                "category": category,
                "amount": amount.to_string(),
            });
            receipt_tax(l, &report_date, &mut out)?;
            lines.push(out);
        }
        let mut out = Map::new();
        out.insert("employee_party_id".into(), json!(employee.to_string()));
        out.insert("claim_reference".into(), json!(claim_reference));
        out.insert("report_date".into(), json!(report_date));
        out.insert("currency".into(), json!(currency));
        if let Some(memo) = memo {
            out.insert("memo".into(), json!(memo));
        }
        out.insert("lines".into(), Value::Array(lines));
        Ok(Value::Object(out))
    }

    fn facts<'a>(
        &'a self,
        registry: &'a DbRegistry,
        ctx: &'a ResolvedExecutionContext,
        payload: &'a Value,
    ) -> BoxFut<'a, Result<ToolFacts, ReachError>> {
        Box::pin(async move {
            let total =
                total_of(payload).ok_or_else(|| invalid("the line amounts are not valid"))?;
            if ctx.book_id().is_none() {
                return Err(invalid("the workspace has no book to claim against"));
            }
            let entity = ctx.entity_id();
            let employee = payload["employee_party_id"]
                .as_str()
                .unwrap_or_default()
                .to_string();
            let ref_norm = payload["claim_reference"]
                .as_str()
                .unwrap_or_default()
                .trim()
                .to_uppercase();
            let read = read_tx(registry, ctx, move |tx| {
                Box::pin(async move {
                    let row = tx
                        .query_one(Statement::from_sql_and_values(
                            DbBackend::Postgres,
                            "SELECT p.display_name, p.status, \
                               EXISTS (SELECT 1 FROM party_roles r WHERE r.party_id = p.party_id \
                                       AND r.role = 'PAYEE' AND r.closed_at IS NULL) AS is_payee, \
                               EXISTS (SELECT 1 FROM expense_claims c WHERE c.entity_id = p.entity_id \
                                       AND c.employee_party_id = p.party_id AND c.claim_ref_norm = $3 \
                                       AND c.lifecycle NOT IN ('CANCELLED', 'DUPLICATE')) AS ref_taken \
                             FROM parties p WHERE p.party_id = $1::uuid AND p.entity_id = $2::uuid",
                            vec![
                                employee.into(),
                                entity.to_string().into(),
                                ref_norm.into(),
                            ],
                        ))
                        .await?;
                    Ok(row.map(|r| {
                        (
                            r.try_get::<String>("", "display_name").unwrap_or_default(),
                            r.try_get::<String>("", "status").unwrap_or_default() == "ACTIVE",
                            r.try_get::<bool>("", "is_payee").unwrap_or(false),
                            r.try_get::<bool>("", "ref_taken").unwrap_or(false),
                        )
                    }))
                })
            })
            .await;
            let row = match read {
                Ok((row, _)) => row,
                Err(e) => {
                    tracing::warn!(error = %e, "expense claim tool facts read failed");
                    return Err(unavailable());
                }
            };
            let Some((name, active, is_payee, ref_taken)) = row else {
                return Err(invalid("the employee does not exist"));
            };
            if !active {
                return Err(invalid("the employee is not active"));
            }
            if !is_payee {
                return Err(invalid(
                    "the party is not an employee who can be reimbursed",
                ));
            }
            if ref_taken {
                return Err(invalid(
                    "this employee already has a claim with that reference; use a different claim_reference",
                ));
            }
            let mut display = tax_facts(registry, ctx, payload).await?;
            display.insert("employee_name".into(), json!(name));
            display.insert("claim_reference".into(), payload["claim_reference"].clone());
            display.insert("total".into(), json!(format_money(&total)));
            display.insert("line_count".into(), json!(lines_of(payload).len()));
            Ok(ToolFacts {
                amount: Some(format_money(&total)),
                currency: payload["currency"].as_str().map(str::to_string),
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
            let book_id = ctx
                .book_id()
                .ok_or_else(|| CommandError::forbidden("book_unresolved"))?;
            let spec = claim_spec_from(payload, book_id)
                .ok_or_else(|| CommandError::forbidden("claim_payload_invalid"))?;
            expenses::register_claim(registry, ctx, idempotency_key, spec)
                .await
                .map_err(CommandError::from)
        })
    }

    fn readable(&self, payload: &Value, facts: &ToolFacts) -> ReadableChange {
        let employee = display_str(facts, "employee_name").unwrap_or("an employee");
        let claim_ref = payload["claim_reference"].as_str().unwrap_or("a claim");
        let subject = format!("Expense claim {claim_ref}");
        let lines = lines_of(payload);
        let mut readable = ReadableChange::new(
            format!("Register expense claim {claim_ref} for {employee}"),
            Accounts::None {
                reason: "No ledger entry is written; nothing posts until the claim is submitted, approved and posted."
                    .to_string(),
            },
            claim_tax(facts),
            undo_sentence(self.undo()),
        )
        .with_amount(facts.amount.clone(), facts.currency.clone())
        .with_change(Change {
            subject: subject.clone(),
            field: "Status".to_string(),
            before: None,
            after: Some("Draft, not submitted; nothing is paid".to_string()),
        })
        .with_change(Change {
            subject: subject.clone(),
            field: "Claimant".to_string(),
            before: None,
            after: Some(employee.to_string()),
        });
        if let Some(date) = payload["report_date"].as_str() {
            readable = readable.with_change(Change {
                subject: subject.clone(),
                field: "Report date".to_string(),
                before: None,
                after: Some(date.to_string()),
            });
        }
        let mut shown = Vec::with_capacity(lines.len());
        for (i, l) in lines.iter().enumerate() {
            let category = title_case(l["category"].as_str().unwrap_or("other"));
            let amount = dec(l, "amount")
                .map(|d| format_money(&d))
                .unwrap_or_else(|| l["amount"].as_str().unwrap_or_default().to_string());
            shown.push(ReadableLine {
                description: l["description"].as_str().unwrap_or_default().to_string(),
                quantity: "1".to_string(),
                unit_price: amount,
                discount_percent: None,
                tax_code: l["tax_code"].as_str().map(str::to_string),
            });
            for (field, after) in receipt_words(l, facts, i) {
                readable = readable.with_change(Change {
                    subject: format!("Line {}", i + 1),
                    field: field.to_string(),
                    before: None,
                    after: Some(after),
                });
            }
            readable = readable.with_change(Change {
                subject: format!("Line {}", i + 1),
                field: "Category and date".to_string(),
                before: None,
                after: Some(format!(
                    "{category}, {}",
                    l["expense_date"].as_str().unwrap_or_default()
                )),
            });
        }
        readable
            .with_lines(shown)
            .with_model_text("Memo", payload["memo"].as_str().unwrap_or_default())
    }
}

/// What a line says of its receipt's tax, checked for form and re-emitted. The
/// domain checks the rest when the line is read.
fn receipt_tax(l: &Map<String, Value>, by: &str, out: &mut Value) -> Result<(), ReachError> {
    let stated = |key: &str| l.get(key).is_some_and(|v| !v.is_null());
    let item = match stated("catalog_item_id") {
        true => Some(common::uuid(l, "catalog_item_id")?),
        false => None,
    };
    let code = common::text(l, "hsn_sac", 8, false)?.filter(|c| !c.is_empty());
    input_credit::check_code(item, code.as_deref()).map_err(|why| {
        invalid(match why {
            "item_or_code_not_both" => "give catalog_item_id or hsn_sac, not both",
            _ => "hsn_sac is an HSN or SAC code of 4, 6 or 8 digits",
        })
    })?;
    if let Some(item) = item {
        out["catalog_item_id"] = json!(item.to_string());
    }
    if let Some(code) = code {
        out["hsn_sac"] = json!(code);
    }
    if let Some(code) = common::tax_code(l, "tax_code")? {
        out["tax_code"] = json!(code);
    }
    if stated("supplier_invoice") {
        let i = common::object(&l["supplier_invoice"], "supplier_invoice")?;
        common::only_keys(i, &["gstin", "number", "date"], "supplier_invoice")?;
        let day = |text: &str| {
            chrono::NaiveDate::parse_from_str(text, "%Y-%m-%d")
                .map_err(|_| invalid("a date is YYYY-MM-DD"))
        };
        let invoice = SupplierInvoice {
            gstin: common::text(i, "gstin", 20, true)?.unwrap_or_default(),
            number: common::text(i, "number", 100, true)?.unwrap_or_default(),
            date: day(&date(i, "date")?)?,
        };
        let invoice = invoice.checked(day(by)?).map_err(|why| {
            invalid(match why {
                "supplier_gstin_invalid" => "supplier_invoice.gstin is not a valid GSTIN",
                "supplier_invoice_date_after_claim" => {
                    "supplier_invoice.date is after the report date"
                }
                _ => "supplier_invoice.number is not an invoice number",
            })
        })?;
        out["supplier_invoice"] = json!(invoice);
    }
    Ok(())
}

/// What the books make of the receipts' tax: the names of the items, and for
/// each line with a tax code the preview a person's own screen shows.
async fn tax_facts(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    payload: &Value,
) -> Result<Map<String, Value>, ReachError> {
    let (entity, owned_ctx) = (ctx.entity_id(), ctx.clone());
    let lines = lines_of(payload).to_vec();
    let party_id = common::uuid(
        common::object(payload, "the arguments")?,
        "employee_party_id",
    )?;
    let spec = claim_spec_from(payload, Uuid::nil())
        .ok_or_else(|| invalid("the claim's lines are not valid"))?;
    look(registry, ctx, move |tx| {
        Box::pin(async move {
            let items = match read_items(tx, entity, &lines).await? {
                Ok(items) => items,
                Err(why) => return Ok(Err(why)),
            };
            let (mut known, mut by_code) = (Vec::new(), BTreeMap::<String, Decimal>::new());
            for (i, line) in spec.lines.iter().enumerate() {
                let item = line.purchase.catalog_item_id;
                let mut out = json!({
                    "item": item.and_then(|id| items.get(&id)).map(|item| &item.label),
                });
                if let Some(code) = &line.tax_code {
                    let wanted = LinePreviewSpec {
                        party_id,
                        report_date: spec.report_date,
                        currency: spec.currency.clone(),
                        amount: dec(&lines[i], "amount").unwrap_or_default(),
                        tax_code: line.tax_code.clone(),
                        purchase: line.purchase.clone(),
                        supplier_invoice: line.supplier_invoice.clone(),
                    };
                    let found = match expenses::preview_claim_line(tx, &owned_ctx, &wanted).await {
                        Ok(found) => found,
                        Err(e)
                            if matches!(e.code(), vocab::FORBIDDEN | vocab::RESOURCE_NOT_FOUND) =>
                        {
                            return Ok(Err(format!(
                                "line {} cannot be claimed with tax code {code}: {}",
                                i + 1,
                                e.reason()
                            )))
                        }
                        Err(e) => return Err(broken(e)),
                    };
                    *by_code.entry(code.clone()).or_default() +=
                        dec(&found, "tax").unwrap_or_default();
                    for key in ["tax", "claimed", "to_cost", "why"] {
                        out[key] = found[key].clone();
                    }
                }
                known.push(out);
            }
            let mut display = Map::new();
            if !by_code.is_empty() {
                let by_code: Vec<Value> = by_code
                    .iter()
                    .map(|(code, tax)| json!({"code": code, "tax": format_money(tax)}))
                    .collect();
                display.insert("tax_by_code".into(), json!(by_code));
            }
            if known
                .iter()
                .any(|k| !k["item"].is_null() || !k["tax"].is_null())
            {
                display.insert("receipts".into(), json!(known));
            }
            Ok(Ok(display))
        })
    })
    .await
}

/// The tax of the claim, or the sentence saying that it has none.
fn claim_tax(facts: &ToolFacts) -> Tax {
    let rows = facts.display.get("tax_by_code").and_then(Value::as_array);
    let by_code: Vec<TaxByCode> = rows
        .into_iter()
        .flatten()
        .filter_map(|r| {
            Some(TaxByCode {
                code: r["code"].as_str()?.to_string(),
                rate: None,
                tax: r["tax"].as_str()?.to_string(),
            })
        })
        .collect();
    let amount = |text: &str| Decimal::from_str_exact(text).ok();
    let total = facts.amount.as_deref().and_then(amount);
    match total {
        Some(total) if !by_code.is_empty() => {
            let tax: Decimal = by_code.iter().filter_map(|t| amount(&t.tax)).sum();
            Tax::Effect {
                net: format_money(&(total - tax)),
                tax: format_money(&tax),
                total: format_money(&total),
                by_code,
            }
        }
        _ => Tax::None {
            reason: "No tax is recorded on the claim.".to_string(),
        },
    }
}

/// What the approver reads of a line's receipt: each thing the assistant said,
/// and what the books make of it.
fn receipt_words(line: &Value, facts: &ToolFacts, at: usize) -> Vec<(&'static str, String)> {
    let known = facts.display.get("receipts").and_then(|r| r.get(at));
    let known = |key: &str| known.and_then(|k| k[key].as_str());
    let mut out = Vec::new();
    let bought = match (known("item"), line["hsn_sac"].as_str()) {
        (Some(item), _) => Some(item.to_string()),
        (None, Some(code)) => Some(format!("HSN or SAC {code}")),
        (None, None) => None,
    };
    if let Some(bought) = bought {
        out.push(("What was bought, chosen by the assistant", bought));
    }
    let invoice = &line["supplier_invoice"];
    if let (Some(gstin), Some(number), Some(date)) = (
        invoice["gstin"].as_str(),
        invoice["number"].as_str(),
        invoice["date"].as_str(),
    ) {
        let words = format!("{number} of {date}, from GSTIN {gstin}");
        out.push(("Supplier's invoice, read by the assistant", words));
    }
    if let (Some(tax), Some(claimed), Some(to_cost)) =
        (known("tax"), known("claimed"), known("to_cost"))
    {
        let why = match known("why") {
            Some("NO_SUPPLIER_INVOICE") => " There is no supplier's invoice to claim it on.",
            Some("UNDECIDED") => " What was bought is not known well enough to claim it.",
            Some("RULE") => " This kind of purchase cannot be claimed.",
            _ => "",
        };
        let words = format!("{tax}: {claimed} claimed, {to_cost} added to the cost.{why}");
        out.push(("Tax on the receipt", words));
    }
    out
}

fn category(o: &Map<String, Value>) -> Result<&'static str, ReachError> {
    let raw = common::text(o, "category", 32, true)?.unwrap_or_default();
    let upper = raw.to_ascii_uppercase();
    CATEGORIES
        .iter()
        .find(|c| **c == upper)
        .copied()
        .ok_or_else(|| invalid("category must be TRAVEL, MEALS, SUPPLIES, SOFTWARE or OTHER"))
}

/// The domain spec for a normalised claim. Everything a model may not choose is
/// fixed here: lines are paid personally, rated by nobody, carry no account and no
/// answer on credit, and the claim has no card party, receipts or reimbursement bank
/// detail and arrives over the API channel.
fn claim_spec_from(payload: &Value, book_id: Uuid) -> Option<ClaimSpec> {
    let lines = lines_of(payload)
        .iter()
        .map(|l| {
            Some(ClaimLineSpec {
                description: l["description"].as_str()?.to_string(),
                expense_date: AccountingDate::parse(l["expense_date"].as_str()?).ok()?,
                category: l["category"].as_str()?.to_string(),
                paid_by: PaidBy::Personal,
                amount: Some(l["amount"].as_str()?.to_string()),
                quantity: None,
                rate_kind: None,
                account_id: None,
                tax_code: l["tax_code"].as_str().map(str::to_string),
                purchase: PurchaseFacts {
                    catalog_item_id: match l["catalog_item_id"].as_str() {
                        Some(id) => Some(Uuid::parse_str(id).ok()?),
                        None => None,
                    },
                    hsn_sac: l["hsn_sac"].as_str().map(str::to_string),
                    itc_override: None,
                },
                supplier_invoice: match l.get("supplier_invoice") {
                    Some(i) => Some(serde_json::from_value(i.clone()).ok()?),
                    None => None,
                },
            })
        })
        .collect::<Option<Vec<_>>>()?;
    if lines.is_empty() {
        return None;
    }
    Some(ClaimSpec {
        employee_party_id: Uuid::parse_str(payload["employee_party_id"].as_str()?).ok()?,
        book_id,
        claim_reference: payload["claim_reference"].as_str()?.to_string(),
        report_date: AccountingDate::parse(payload["report_date"].as_str()?).ok()?,
        currency: payload["currency"].as_str()?.to_string(),
        card_party_id: None,
        beneficiary_id: None,
        received_channel: "API".to_string(),
        memo: payload
            .get("memo")
            .and_then(Value::as_str)
            .map(str::to_string),
        lines,
        receipts: Vec::new(),
    })
}

// ---------------------------------------------------------------------------
// payables.register_bill
// ---------------------------------------------------------------------------

pub struct PayablesRegisterBillTool;

pub static PAYABLES_REGISTER_BILL: PayablesRegisterBillTool = PayablesRegisterBillTool;

/// What staging read about the draft bill a registration is for.
struct BillRead {
    vendor_name: String,
    draft_ref: String,
    currency: String,
    gross: Decimal,
    line_count: usize,
}

impl ReachTool for PayablesRegisterBillTool {
    fn name(&self) -> &'static str {
        "payables.register_bill"
    }
    fn op(&self) -> &'static str {
        OP_BILL_REGISTER
    }
    fn caps_all(&self) -> &'static [&'static str] {
        &["bill:draft"]
    }
    fn review(&self) -> Review {
        Review::Always
    }
    fn undo(&self) -> Undo {
        // A registration only records the bill as received; a person cancels it.
        Undo::CreationOnly
    }
    fn compensator(&self) -> Option<&'static str> {
        None
    }
    fn groups(&self) -> &'static [&'static str] {
        &["bills"]
    }
    fn description(&self) -> &'static str {
        "Register an existing DRAFT supplier bill as received for review, with the vendor's invoice number and date. Not submitted, approved, posted or paid."
    }
    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "header_id": {"type": "string", "description": "The draft bill's id (look it up first; never invent one)."},
                "vendor_reference": {"type": "string", "maxLength": MAX_REFERENCE_BYTES, "description": "The vendor's own invoice number; the vendor must not already have a bill with it."},
                "vendor_invoice_date": {"type": "string", "description": "The date on the vendor's invoice, YYYY-MM-DD."}
            },
            "required": ["header_id", "vendor_reference", "vendor_invoice_date"],
            "additionalProperties": false
        })
    }

    fn normalise(&self, raw: &Value) -> Result<Value, ReachError> {
        let o = common::object(raw, "the arguments")?;
        common::only_keys(o, BILL_KEYS, "the arguments")?;
        let header_id = common::uuid(o, "header_id")?;
        let vendor_reference = reference(o, "vendor_reference")?;
        let vendor_invoice_date = date(o, "vendor_invoice_date")?;
        Ok(json!({
            "header_id": header_id.to_string(),
            "vendor_reference": vendor_reference,
            "vendor_invoice_date": vendor_invoice_date,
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
            let header_id = payload["header_id"]
                .as_str()
                .and_then(|s| Uuid::parse_str(s).ok())
                .ok_or_else(|| invalid("header_id must be an id"))?;
            let ref_norm = payload["vendor_reference"]
                .as_str()
                .unwrap_or_default()
                .trim()
                .to_uppercase();
            let owned_ctx = ctx.clone();
            let read = read_tx(registry, ctx, move |tx| {
                Box::pin(async move {
                    let header = doc_rows::get_header(tx, &entity, &header_id)
                        .await
                        .map_err(|e| GroundingError::forbidden(format!("document:{}", e.reason())))?;
                    let Some(header) = header else {
                        return Ok(Err("the draft bill does not exist".to_string()));
                    };
                    if header.kind != DocumentKind::Bill {
                        return Ok(Err("that document is not a supplier bill".to_string()));
                    }
                    if header.status != DocumentStatus::Draft {
                        return Ok(Err("that bill is no longer a draft".to_string()));
                    }
                    let Some(party_id) = header.party_id else {
                        return Ok(Err("the draft bill has no vendor".to_string()));
                    };
                    if header.book_id.is_none() {
                        return Ok(Err("the draft bill has no book".to_string()));
                    }
                    let vendor = tx
                        .query_one(Statement::from_sql_and_values(
                            DbBackend::Postgres,
                            "SELECT p.display_name, \
                               EXISTS (SELECT 1 FROM party_roles r WHERE r.party_id = p.party_id \
                                       AND r.role = 'VENDOR' AND r.closed_at IS NULL) AS is_vendor, \
                               EXISTS (SELECT 1 FROM ap_bills b WHERE b.entity_id = p.entity_id \
                                       AND b.party_id = p.party_id AND b.vendor_ref_norm = $3) AS ref_taken, \
                               EXISTS (SELECT 1 FROM ap_bills b WHERE b.entity_id = p.entity_id \
                                       AND b.header_id = $4::uuid) AS registered \
                             FROM parties p WHERE p.party_id = $1::uuid AND p.entity_id = $2::uuid",
                            vec![
                                party_id.to_string().into(),
                                entity.to_string().into(),
                                ref_norm.into(),
                                header_id.to_string().into(),
                            ],
                        ))
                        .await?;
                    let Some(vendor) = vendor else {
                        return Ok(Err("the vendor does not exist".to_string()));
                    };
                    if !vendor.try_get::<bool>("", "is_vendor").unwrap_or(false) {
                        return Ok(Err("the draft's party is not a vendor".to_string()));
                    }
                    if vendor.try_get::<bool>("", "registered").unwrap_or(false) {
                        return Ok(Err("this draft bill is already registered".to_string()));
                    }
                    if vendor.try_get::<bool>("", "ref_taken").unwrap_or(false) {
                        return Ok(Err(
                            "this vendor already has a bill with that vendor_reference".to_string(),
                        ));
                    }
                    // The same refusal the registration makes for a line nobody
                    // has chosen a tax code for.
                    if let Err(e) = issue_tax::refuse_unresolved(tx, &header_id).await {
                        return if e.code() == crate::finance::context::error::FORBIDDEN {
                            Ok(Err(
                                "a line on the draft has no tax decided yet; a person chooses it on the draft first"
                                    .to_string(),
                            ))
                        } else {
                            Err(GroundingError::forbidden(format!("tax:{}", e.reason())))
                        };
                    }
                    let calculated = drafts::preview(tx, &owned_ctx, &header_id)
                        .await
                        .map_err(|e| GroundingError::forbidden(format!("preview:{}", e.reason())))?;
                    Ok(Ok(BillRead {
                        vendor_name: vendor
                            .try_get::<String>("", "display_name")
                            .unwrap_or_default(),
                        draft_ref: header.temporary_ref.clone(),
                        currency: header.currency.clone(),
                        gross: calculated.gross_total,
                        line_count: calculated.lines.len(),
                    }))
                })
            })
            .await;
            let bill = match read {
                Ok((Ok(bill), _)) => bill,
                Ok((Err(msg), _)) => return Err(invalid(msg)),
                Err(e) => {
                    tracing::warn!(error = %e, "payables bill tool facts read failed");
                    return Err(unavailable());
                }
            };
            let mut display = Map::new();
            display.insert("vendor_name".into(), json!(bill.vendor_name));
            display.insert(
                "vendor_reference".into(),
                payload["vendor_reference"].clone(),
            );
            display.insert("draft_ref".into(), json!(bill.draft_ref));
            display.insert("total".into(), json!(format_money(&bill.gross)));
            display.insert("line_count".into(), json!(bill.line_count));
            Ok(ToolFacts {
                amount: Some(format_money(&bill.gross)),
                currency: Some(bill.currency),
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
            let spec = bill_spec_from(payload)
                .ok_or_else(|| CommandError::forbidden("bill_payload_invalid"))?;
            payables::register_bill(registry, ctx, idempotency_key, spec)
                .await
                .map_err(CommandError::from)
        })
    }

    fn readable(&self, payload: &Value, facts: &ToolFacts) -> ReadableChange {
        let vendor = display_str(facts, "vendor_name").unwrap_or("an unknown vendor");
        let number = payload["vendor_reference"].as_str().unwrap_or("a bill");
        let subject = format!("Bill {number}");
        let mut readable = ReadableChange::new(
            format!("Register bill {number} from {vendor}"),
            Accounts::None {
                reason: "No ledger entry is written; the bill posts only after it is submitted, approved and posted."
                    .to_string(),
            },
            Tax::None {
                reason: "Registering adds no tax; the draft's tax is recorded as it stands."
                    .to_string(),
            },
            undo_sentence(self.undo()),
        )
        .with_amount(facts.amount.clone(), facts.currency.clone())
        .with_change(Change {
            subject: subject.clone(),
            field: "Status".to_string(),
            before: Some("Draft".to_string()),
            after: Some("Received, for review; nothing is approved, posted or paid".to_string()),
        })
        .with_change(Change {
            subject: subject.clone(),
            field: "Vendor".to_string(),
            before: None,
            after: Some(vendor.to_string()),
        });
        if let Some(date) = payload["vendor_invoice_date"].as_str() {
            readable = readable.with_change(Change {
                subject: subject.clone(),
                field: "Invoice date".to_string(),
                before: None,
                after: Some(date.to_string()),
            });
        }
        if let Some(draft) = display_str(facts, "draft_ref") {
            let count = facts
                .display
                .get("line_count")
                .and_then(Value::as_u64)
                .map(|n| format!(" ({n} line{})", if n == 1 { "" } else { "s" }))
                .unwrap_or_default();
            readable = readable.with_change(Change {
                subject,
                field: "Draft bill".to_string(),
                before: None,
                after: Some(format!("{draft}{count}")),
            });
        }
        readable
    }
}

/// The domain spec for a normalised bill registration. Evidence, the payee pin
/// and the reference-collision override are never the model's to set.
fn bill_spec_from(payload: &Value) -> Option<BillSpec> {
    Some(BillSpec {
        header_id: Uuid::parse_str(payload["header_id"].as_str()?).ok()?,
        vendor_reference: payload["vendor_reference"].as_str()?.to_string(),
        vendor_invoice_date: AccountingDate::parse(payload["vendor_invoice_date"].as_str()?)
            .ok()?,
        evidence_id: None,
        beneficiary_id: None,
        allow_ref_collision: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const EMPLOYEE: &str = "6f9619ff-8b86-d011-b42d-00c04fc964ff";
    const DRAFT: &str = "0f8fad5b-d9cb-469f-a165-70867728950e";

    fn claim_args() -> Value {
        json!({
            "employee_party_id": EMPLOYEE.to_ascii_uppercase(),
            "claim_reference": "  EXP-2026-14  ",
            "report_date": "2026-11-28",
            "currency": "inr",
            "memo": "  client visit  ",
            "lines": [
                {"description": "  Taxi to client  ", "expense_date": "2026-11-26", "category": "travel", "amount": "450.00"},
                {"description": "Lunch", "expense_date": "2026-11-27", "category": "MEALS", "amount": "1200.5"}
            ]
        })
    }

    fn norm_claim(args: Value) -> Result<Value, ReachError> {
        EXPENSES_REGISTER_CLAIM.normalise(&args)
    }

    fn bill_args() -> Value {
        json!({
            "header_id": DRAFT.to_ascii_uppercase(),
            "vendor_reference": "  INV-1042 ",
            "vendor_invoice_date": "2026-11-20"
        })
    }

    fn norm_bill(args: Value) -> Result<Value, ReachError> {
        PAYABLES_REGISTER_BILL.normalise(&args)
    }

    fn claim_with(key: &str, value: Value) -> Value {
        let mut args = claim_args();
        args[key] = value;
        args
    }

    fn line_with(key: &str, value: Value) -> Value {
        let mut args = claim_args();
        args["lines"][0][key] = value;
        args
    }

    #[test]
    fn the_declarations_hold_the_batch_rules() {
        for tool in [
            &EXPENSES_REGISTER_CLAIM as &dyn ReachTool,
            &PAYABLES_REGISTER_BILL,
        ] {
            assert_eq!(tool.review(), Review::Always);
            assert_eq!(tool.undo(), Undo::CreationOnly);
            assert!(tool.compensator().is_none());
            assert!(tool.amount_bearing());
            assert_eq!(tool.caps_all(), ["bill:draft"]);
            assert!(tool.description().len() <= 240, "{}", tool.name());
            assert_eq!(tool.schema()["additionalProperties"], false);
            assert!(!tool.groups().is_empty());
        }
        assert_eq!(EXPENSES_REGISTER_CLAIM.groups(), ["expenses"]);
        assert_eq!(PAYABLES_REGISTER_BILL.groups(), ["bills"]);
        assert_eq!(EXPENSES_REGISTER_CLAIM.op(), "expenses.claim.register");
        assert_eq!(PAYABLES_REGISTER_BILL.op(), "payables.bill.register");
    }

    #[test]
    fn a_claim_is_canonicalised_and_normalises_to_itself() {
        let n = norm_claim(claim_args()).unwrap();
        assert_eq!(n["employee_party_id"], EMPLOYEE);
        assert_eq!(n["claim_reference"], "EXP-2026-14");
        assert_eq!(n["report_date"], "2026-11-28");
        assert_eq!(n["currency"], "INR");
        assert_eq!(n["memo"], "client visit");
        assert_eq!(n["lines"][0]["description"], "Taxi to client");
        assert_eq!(n["lines"][0]["category"], "TRAVEL");
        assert_eq!(n["lines"][0]["amount"], "450");
        assert_eq!(n["lines"][1]["amount"], "1200.5");
        assert_eq!(norm_claim(n.clone()).unwrap(), n);
    }

    #[test]
    fn a_blank_memo_is_left_out_and_the_total_is_exact() {
        let n = norm_claim(claim_with("memo", json!("   "))).unwrap();
        assert!(n.get("memo").is_none());
        assert_eq!(norm_claim(n.clone()).unwrap(), n);
        let total = total_of(&n).unwrap();
        assert_eq!(format_money(&total), "1650.5000");
        let tiny = norm_claim(json!({
            "employee_party_id": EMPLOYEE, "claim_reference": "R", "report_date": "2026-01-01",
            "currency": "INR",
            "lines": [
                {"description": "a", "expense_date": "2026-01-01", "category": "OTHER", "amount": "0.1"},
                {"description": "b", "expense_date": "2026-01-01", "category": "OTHER", "amount": "0.2"}
            ]
        }))
        .unwrap();
        assert_eq!(format_money(&total_of(&tiny).unwrap()), "0.3000");
    }

    #[test]
    fn claim_fields_a_model_may_not_choose_are_refused() {
        for (key, value) in [
            ("book_id", json!(DRAFT)),
            ("card_party_id", json!(DRAFT)),
            ("beneficiary_id", json!(DRAFT)),
            ("received_channel", json!("EMAIL")),
            ("receipts", json!([])),
            ("status", json!("APPROVED")),
            ("policy_set_name", json!("default")),
            ("approval_id", json!(DRAFT)),
            ("claim_id", json!(DRAFT)),
            ("employee_name", json!("Priya")),
        ] {
            assert!(norm_claim(claim_with(key, value)).is_err(), "{key}");
        }
        for (key, value) in [
            ("paid_by", json!("COMPANY_CARD")),
            ("account_id", json!(DRAFT)),
            (
                "itc_override",
                json!({"outcome": "ELIGIBLE", "reason": "It is for the business"}),
            ),
            ("claimed", json!("180")),
            ("rate_kind", json!("MILEAGE")),
            ("quantity", json!("10")),
        ] {
            assert!(norm_claim(line_with(key, value)).is_err(), "line {key}");
        }
    }

    /// A receipt's tax: what was bought, the code and the supplier's invoice are
    /// kept in one form and reach the claim; an approver reads each with what the
    /// books make of it.
    #[test]
    fn a_line_says_what_its_receipt_does() {
        let invoice =
            json!({"gstin": " 27aapfu0939f1zv ", "number": " HR/7 ", "date": "2026-11-26"});
        let mut args = line_with("hsn_sac", json!("9964"));
        args["lines"][0]["tax_code"] = json!("GST5");
        args["lines"][0]["supplier_invoice"] = invoice;
        args["lines"][1]["catalog_item_id"] = json!(DRAFT.to_ascii_uppercase());
        let n = norm_claim(args.clone()).unwrap();
        assert_eq!(norm_claim(n.clone()).unwrap(), n);
        assert_eq!(
            n["lines"][0]["supplier_invoice"],
            json!({"gstin": "27AAPFU0939F1ZV", "number": "HR/7", "date": "2026-11-26"})
        );
        let spec = claim_spec_from(&n, Uuid::nil()).unwrap();
        assert_eq!(spec.lines[0].purchase.hsn_sac.as_deref(), Some("9964"));
        assert_eq!(spec.lines[0].tax_code.as_deref(), Some("GST5"));
        let kept = spec.lines[0].supplier_invoice.as_ref().unwrap();
        assert_eq!(kept.gstin, "27AAPFU0939F1ZV");
        let item = Uuid::parse_str(DRAFT).unwrap();
        assert_eq!(spec.lines[1].purchase.catalog_item_id, Some(item));
        assert!(spec.lines[1].supplier_invoice.is_none());

        let mut facts = ToolFacts {
            amount: Some("1650.5000".into()),
            ..ToolFacts::default()
        };
        facts.display.insert(
            "tax_by_code".into(),
            json!([{"code": "GST5", "tax": "21.4286"}]),
        );
        facts.display.insert(
            "receipts".into(),
            json!([
                {"item": null, "tax": "21.4286", "claimed": "0.0000", "to_cost": "21.4286",
                 "why": "RULE"},
                {"item": "Team lunch"}
            ]),
        );
        let shown = EXPENSES_REGISTER_CLAIM.readable(&n, &facts);
        let Tax::Effect { net, tax, .. } = &shown.tax else {
            panic!("{:?}", shown.tax);
        };
        assert_eq!((net.as_str(), tax.as_str()), ("1629.0714", "21.4286"));
        let said: Vec<&str> = shown
            .changes
            .iter()
            .filter_map(|c| c.after.as_deref())
            .collect();
        for words in [
            "HSN or SAC 9964",
            "HR/7 of 2026-11-26, from GSTIN 27AAPFU0939F1ZV",
            "21.4286: 0.0000 claimed, 21.4286 added to the cost. This kind of purchase cannot be \
             claimed.",
            "Team lunch",
        ] {
            assert!(said.contains(&words), "{words} is not in {said:?}");
        }

        for (key, value) in [
            ("hsn_sac", json!("99")),
            ("hsn_sac", json!(9964)),
            ("catalog_item_id", json!(DRAFT)),
            ("tax_code", json!("not a code")),
            ("supplier_invoice", json!("HR/7")),
            ("supplier_invoice", json!({"gstin": "27AAPFU0939F1ZV"})),
            (
                "supplier_invoice",
                json!({"gstin": "27AAPFU0939F1ZX", "number": "1", "date": "2026-11-26"}),
            ),
            (
                "supplier_invoice",
                json!({"gstin": "27AAPFU0939F1ZV", "number": "1", "date": "2026-11-29"}),
            ),
        ] {
            let mut bad = args.clone();
            bad["lines"][0][key] = value;
            assert!(norm_claim(bad).is_err(), "{key}");
        }
    }

    #[test]
    fn bad_claim_values_fail_inline_before_any_approval() {
        assert!(norm_claim(json!("nope")).is_err());
        for key in [
            "employee_party_id",
            "claim_reference",
            "report_date",
            "currency",
            "lines",
        ] {
            let mut args = claim_args();
            args.as_object_mut().unwrap().remove(key);
            assert!(norm_claim(args).is_err(), "missing {key}");
        }
        assert!(norm_claim(claim_with("employee_party_id", json!("x"))).is_err());
        assert!(norm_claim(claim_with("claim_reference", json!("   "))).is_err());
        assert!(norm_claim(claim_with("claim_reference", json!("R".repeat(128)))).is_err());
        // 64 two-byte characters are 128 bytes: the domain counts bytes.
        assert!(norm_claim(claim_with("claim_reference", json!("\u{e9}".repeat(64)))).is_err());
        assert!(norm_claim(claim_with("claim_reference", json!("R\u{0}1"))).is_err());
        assert!(norm_claim(claim_with("claim_reference", json!("R\u{202E}1"))).is_err());
        for bad in [
            "2026-13-01",
            "2026-02-30",
            "2026-1-5",
            "28/11/2026",
            "1999-12-31",
            "2101-01-01",
            "yesterday",
            "",
        ] {
            assert!(
                norm_claim(claim_with("report_date", json!(bad))).is_err(),
                "{bad}"
            );
            assert!(
                norm_claim(line_with("expense_date", json!(bad))).is_err(),
                "{bad}"
            );
        }
        assert!(norm_claim(claim_with("report_date", json!(20261128))).is_err());
        assert!(norm_claim(claim_with("currency", json!("rupee"))).is_err());
        assert!(norm_claim(claim_with("memo", json!("m".repeat(501)))).is_err());
        assert!(norm_claim(claim_with("memo", json!(5))).is_err());
        assert!(norm_claim(claim_with("lines", json!([]))).is_err());
        assert!(norm_claim(claim_with("lines", json!("x"))).is_err());
        assert!(norm_claim(claim_with("lines", json!(["x"]))).is_err());
    }

    #[test]
    fn bad_claim_lines_are_refused() {
        assert!(norm_claim(line_with("description", json!("  "))).is_err());
        assert!(norm_claim(line_with("description", json!("d".repeat(201)))).is_err());
        assert!(norm_claim(line_with("description", json!("a\u{0007}b"))).is_err());
        assert!(norm_claim(line_with("category", json!("YACHT"))).is_err());
        assert!(norm_claim(line_with("category", json!(3))).is_err());
        for amount in [
            json!("0"),
            json!("-5"),
            json!("abc"),
            json!("1.00001"),
            json!(10.5),
            json!(10),
            json!("1000000000000000"),
        ] {
            assert!(
                norm_claim(line_with("amount", amount.clone())).is_err(),
                "{amount}"
            );
        }
        let mut missing = claim_args();
        missing["lines"][0]
            .as_object_mut()
            .unwrap()
            .remove("amount");
        assert!(norm_claim(missing).is_err());
        // 20 lines are fine, 21 are not.
        let line = json!({"description": "x", "expense_date": "2026-11-26", "category": "OTHER", "amount": "1"});
        assert!(norm_claim(claim_with("lines", json!(vec![line.clone(); 20]))).is_ok());
        assert!(norm_claim(claim_with("lines", json!(vec![line; 21]))).is_err());
    }

    #[test]
    fn the_claim_spec_pins_everything_the_model_cannot_choose() {
        let n = norm_claim(claim_args()).unwrap();
        let book = Uuid::parse_str(DRAFT).unwrap();
        let spec = claim_spec_from(&n, book).unwrap();
        assert_eq!(spec.employee_party_id, Uuid::parse_str(EMPLOYEE).unwrap());
        assert_eq!(spec.book_id, book);
        assert_eq!(spec.claim_reference, "EXP-2026-14");
        assert_eq!(spec.report_date.to_db_string(), "2026-11-28");
        assert_eq!(spec.currency, "INR");
        assert_eq!(spec.memo.as_deref(), Some("client visit"));
        assert!(spec.card_party_id.is_none());
        assert!(spec.beneficiary_id.is_none());
        assert_eq!(spec.received_channel, "API");
        assert!(spec.receipts.is_empty());
        assert_eq!(spec.lines.len(), 2);
        for line in &spec.lines {
            assert_eq!(line.paid_by, PaidBy::Personal);
            assert!(line.quantity.is_none() && line.rate_kind.is_none());
            assert!(line.account_id.is_none() && line.tax_code.is_none());
            assert!(line.amount.is_some());
        }
        assert_eq!(spec.lines[0].category, "TRAVEL");
        assert_eq!(spec.lines[0].amount.as_deref(), Some("450"));
        assert_eq!(spec.lines[0].expense_date.to_db_string(), "2026-11-26");
        // An unreadable payload builds nothing.
        assert!(claim_spec_from(&json!({}), book).is_none());
        let mut no_lines = n.clone();
        no_lines["lines"] = json!([]);
        assert!(claim_spec_from(&no_lines, book).is_none());
    }

    #[test]
    fn the_approver_reads_who_claims_and_what_without_any_id() {
        let n = norm_claim(claim_args()).unwrap();
        let mut display = Map::new();
        display.insert("employee_name".into(), json!("Priya Nair"));
        display.insert("claim_reference".into(), json!("EXP-2026-14"));
        display.insert("total".into(), json!("1650.5000"));
        display.insert("line_count".into(), json!(2));
        let facts = ToolFacts {
            amount: Some("1650.5000".into()),
            currency: Some("INR".into()),
            display,
            ..ToolFacts::default()
        };
        let readable = EXPENSES_REGISTER_CLAIM.readable(&n, &facts);
        assert_eq!(
            readable.headline,
            "Register expense claim EXP-2026-14 for Priya Nair"
        );
        assert_eq!(readable.amount.as_deref(), Some("1650.5000"));
        assert_eq!(readable.lines.len(), 2);
        assert_eq!(readable.lines[0].unit_price, "450.0000");
        let text = serde_json::to_string(&readable).unwrap();
        for expected in [
            "Priya Nair",
            "Taxi to client",
            "Travel, 2026-11-26",
            "client visit",
            "not submitted",
        ] {
            assert!(text.contains(expected), "{expected}: {text}");
        }
        assert!(!text.contains(EMPLOYEE), "an id leaked: {text}");
        // Without facts it still reads and never panics.
        let bare = EXPENSES_REGISTER_CLAIM.readable(&n, &ToolFacts::default());
        assert!(bare.headline.contains("an employee"));
        let empty = EXPENSES_REGISTER_CLAIM.readable(&json!({}), &ToolFacts::default());
        assert!(!empty.headline.trim().is_empty());
    }

    #[test]
    fn a_bill_is_canonicalised_and_normalises_to_itself() {
        let n = norm_bill(bill_args()).unwrap();
        assert_eq!(n["header_id"], DRAFT);
        assert_eq!(n["vendor_reference"], "INV-1042");
        assert_eq!(n["vendor_invoice_date"], "2026-11-20");
        assert_eq!(norm_bill(n.clone()).unwrap(), n);
    }

    #[test]
    fn bill_fields_a_model_may_not_choose_are_refused() {
        for (key, value) in [
            ("evidence_id", json!(EMPLOYEE)),
            ("beneficiary_id", json!(EMPLOYEE)),
            ("allow_ref_collision", json!(true)),
            ("party_id", json!(EMPLOYEE)),
            ("bank_account", json!("1234")),
            ("payee", json!("Someone Else")),
            ("lines", json!([])),
            ("amount", json!("10")),
            ("currency", json!("INR")),
            ("status", json!("APPROVED")),
            ("approval_id", json!(EMPLOYEE)),
            ("source_channel", json!("EMAIL")),
        ] {
            let mut args = bill_args();
            args[key] = value;
            assert!(norm_bill(args).is_err(), "{key}");
        }
    }

    #[test]
    fn bad_bill_values_fail_inline_before_any_approval() {
        assert!(norm_bill(json!([])).is_err());
        for key in ["header_id", "vendor_reference", "vendor_invoice_date"] {
            let mut args = bill_args();
            args.as_object_mut().unwrap().remove(key);
            assert!(norm_bill(args).is_err(), "missing {key}");
        }
        let with = |key: &str, value: Value| {
            let mut args = bill_args();
            args[key] = value;
            args
        };
        assert!(norm_bill(with("header_id", json!("not-an-id"))).is_err());
        assert!(norm_bill(with("header_id", json!(7))).is_err());
        assert!(norm_bill(with("vendor_reference", json!(""))).is_err());
        assert!(norm_bill(with("vendor_reference", json!("   "))).is_err());
        assert!(norm_bill(with("vendor_reference", json!("V".repeat(128)))).is_err());
        assert!(norm_bill(with("vendor_reference", json!("\u{e9}".repeat(64)))).is_err());
        assert!(norm_bill(with("vendor_reference", json!("a\nb"))).is_err());
        assert!(norm_bill(with("vendor_reference", json!(12))).is_err());
        assert!(norm_bill(with("vendor_reference", json!("V".repeat(127)))).is_ok());
        for bad in [
            "2026-02-30",
            "20-11-2026",
            "2026-1-5",
            "1999-01-01",
            "2101-01-01",
            "",
            "today",
        ] {
            assert!(
                norm_bill(with("vendor_invoice_date", json!(bad))).is_err(),
                "{bad}"
            );
        }
        assert!(norm_bill(with("vendor_invoice_date", json!(20261120))).is_err());
    }

    #[test]
    fn the_bill_spec_pins_everything_the_model_cannot_choose() {
        let n = norm_bill(bill_args()).unwrap();
        let spec = bill_spec_from(&n).unwrap();
        assert_eq!(spec.header_id, Uuid::parse_str(DRAFT).unwrap());
        assert_eq!(spec.vendor_reference, "INV-1042");
        assert_eq!(spec.vendor_invoice_date.to_db_string(), "2026-11-20");
        assert!(spec.evidence_id.is_none());
        assert!(spec.beneficiary_id.is_none());
        assert!(!spec.allow_ref_collision);
        assert!(bill_spec_from(&json!({})).is_none());
    }

    #[test]
    fn the_approver_reads_the_vendor_the_number_and_the_total_without_any_id() {
        let n = norm_bill(bill_args()).unwrap();
        let mut display = Map::new();
        display.insert("vendor_name".into(), json!("Acme Traders"));
        display.insert("vendor_reference".into(), json!("INV-1042"));
        display.insert("draft_ref".into(), json!("DRAFT-0007"));
        display.insert("total".into(), json!("11800.0000"));
        display.insert("line_count".into(), json!(3));
        let facts = ToolFacts {
            amount: Some("11800.0000".into()),
            currency: Some("INR".into()),
            display,
            ..ToolFacts::default()
        };
        let readable = PAYABLES_REGISTER_BILL.readable(&n, &facts);
        assert_eq!(
            readable.headline,
            "Register bill INV-1042 from Acme Traders"
        );
        assert_eq!(readable.amount.as_deref(), Some("11800.0000"));
        assert_eq!(readable.currency.as_deref(), Some("INR"));
        let text = serde_json::to_string(&readable).unwrap();
        for expected in [
            "Acme Traders",
            "INV-1042",
            "2026-11-20",
            "DRAFT-0007",
            "3 lines",
            "nothing is approved",
        ] {
            assert!(text.contains(expected), "{expected}: {text}");
        }
        assert!(!text.contains(DRAFT), "an id leaked: {text}");
        let bare = PAYABLES_REGISTER_BILL.readable(&n, &ToolFacts::default());
        assert!(bare.headline.contains("an unknown vendor"));
        let empty = PAYABLES_REGISTER_BILL.readable(&json!({}), &ToolFacts::default());
        assert!(!empty.headline.trim().is_empty());
    }
}
