//! `ar.draft_invoice` and `ap.draft_bill`: create a DRAFT document through
//! `commercial.document.draft`. Nothing posts; a person issues or discards the
//! draft. The model sees a narrow schema: party, currency, memo and up to 20
//! lines of description, quantity, unit price, optional line discount and
//! optional tax code. Account, dimension, series, terms, tax mode, discounts at
//! document level and source references are never model-controlled.

use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DbBackend, Statement};
use serde_json::{json, Map, Value};
use uuid::Uuid;

use super::super::tool::{BoxFut, ReachError, ReachTool, ToolFacts, Undo};
use super::common;
use crate::db::DbRegistry;
use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::error::CommandError;
use crate::finance::commands::uow::Execution;
use crate::finance::commercial::documents::calc::{calculate, CalcInput, CalcLineInput};
use crate::finance::commercial::documents::service as docs;
use crate::finance::commercial::documents::types::{DocumentKind, DraftLineSpec, DraftSpec};
use crate::finance::copilot::grounding::resolver::read_tx;
use crate::finance::copilot::grounding::GroundingError;
use crate::finance::copilot::readable::{
    undo_sentence, Accounts, Change, ReadableChange, ReadableLine, Tax, TaxByCode,
};
use crate::render::format_money;

const MAX_LINES: usize = 20;
const MAX_MEMO: usize = 500;
const MAX_DESCRIPTION: usize = 200;

/// The largest quantity or unit price the NUMERIC(28,8) columns can hold, so an
/// oversized value is refused at staging, not by storage after a click.
fn max_numeric_28_8() -> Decimal {
    Decimal::from_str_exact("99999999999999999999.99999999").expect("constant")
}

/// One draft tool: the side (invoice or bill) is fixed by the tool, never by
/// the model.
///
/// Facts are re-read at the click in a separate read transaction; the party and
/// tax codes are not observed inside the write. A draft's stored amounts are
/// provisional and are recalculated when a person issues it, so this window can
/// only affect a draft, never a posting.
pub struct DraftTool {
    name: &'static str,
    kind: DocumentKind,
    /// The pinned `kind` token in the normalised payload.
    kind_token: &'static str,
    /// The party role the counterparty must hold for `party_known`.
    role: &'static str,
    groups: &'static [&'static str],
    capabilities: &'static [&'static str],
    description: &'static str,
    noun: &'static str,
}

pub static AR_DRAFT_INVOICE: DraftTool = DraftTool {
    name: "ar.draft_invoice",
    kind: DocumentKind::Invoice,
    kind_token: "INVOICE",
    role: "CUSTOMER",
    groups: &["receivables"],
    capabilities: &["invoice:draft"],
    description: "Create a DRAFT sales invoice for an existing customer. Nothing is posted: a person reviews it, then issues or discards it.",
    noun: "invoice",
};

pub static AP_DRAFT_BILL: DraftTool = DraftTool {
    name: "ap.draft_bill",
    kind: DocumentKind::Bill,
    kind_token: "BILL",
    role: "VENDOR",
    groups: &["payables"],
    capabilities: &["bill:draft"],
    description: "Record a DRAFT supplier bill for an existing vendor. Nothing is posted: a person reviews it, then submits or discards it.",
    noun: "bill",
};

fn lines_of(payload: &Value) -> &[Value] {
    payload
        .get("lines")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[])
}

fn dec(v: &Value, key: &str) -> Option<Decimal> {
    v.get(key)
        .and_then(Value::as_str)
        .and_then(|s| Decimal::from_str_exact(s).ok())
}

impl ReachTool for DraftTool {
    fn name(&self) -> &'static str {
        self.name
    }
    fn op(&self) -> &'static str {
        docs::OP_DRAFT
    }
    fn caps_all(&self) -> &'static [&'static str] {
        self.capabilities
    }
    fn fact_keys(&self) -> &'static [&'static str] {
        &["party_known"]
    }
    fn undo(&self) -> Undo {
        Undo::Person("discard the draft")
    }
    fn compensator(&self) -> Option<&'static str> {
        Some(docs::OP_DISCARD)
    }
    fn groups(&self) -> &'static [&'static str] {
        self.groups
    }
    fn description(&self) -> &'static str {
        self.description
    }
    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "party_id": {"type": "string", "description": "The counterparty's id (look it up first; never invent one)."},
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
                            "quantity": {"type": "string", "description": "Decimal string, at most 8 places, greater than 0."},
                            "unit_price": {"type": "string", "description": "Decimal string, at most 8 places, 0 or more."},
                            "discount_percent": {"type": "string", "description": "Optional decimal string 0 to 100, at most 6 places."},
                            "tax_code": {"type": "string", "description": "Optional tax code from the workspace's tax codes."}
                        },
                        "required": ["description", "quantity", "unit_price"],
                        "additionalProperties": false
                    }
                }
            },
            "required": ["party_id", "currency", "lines"],
            "additionalProperties": false
        })
    }

    fn normalise(&self, raw: &Value) -> Result<Value, ReachError> {
        let o = common::object(raw, "the arguments")?;
        common::only_keys(
            o,
            &["kind", "party_id", "currency", "memo", "lines"],
            "the arguments",
        )?;
        common::pinned(o, "kind", self.kind_token)?;
        let party_id = common::uuid(o, "party_id")?;
        let currency = common::currency(o, "currency")?;
        let memo = common::text(o, "memo", MAX_MEMO, false)?.unwrap_or_default();
        let raw_lines = o
            .get("lines")
            .and_then(Value::as_array)
            .ok_or_else(|| ReachError::Invalid("lines is required".into()))?;
        if raw_lines.is_empty() || raw_lines.len() > MAX_LINES {
            return Err(ReachError::Invalid(format!(
                "lines must have 1 to {MAX_LINES} entries"
            )));
        }
        let mut lines = Vec::with_capacity(raw_lines.len());
        for line in raw_lines {
            let l = common::object(line, "a line")?;
            common::only_keys(
                l,
                &[
                    "description",
                    "quantity",
                    "unit_price",
                    "discount_percent",
                    "tax_code",
                ],
                "a line",
            )?;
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
            let tax_code = common::tax_code(l, "tax_code")?;
            let mut out = Map::new();
            out.insert("description".into(), json!(description));
            out.insert("quantity".into(), json!(quantity.to_string()));
            out.insert("unit_price".into(), json!(unit_price.to_string()));
            if let Some(d) = discount {
                out.insert("discount_percent".into(), json!(d.to_string()));
            }
            if let Some(t) = tax_code {
                out.insert("tax_code".into(), json!(t));
            }
            lines.push(Value::Object(out));
        }
        Ok(json!({
            "kind": self.kind_token,
            "party_id": party_id.to_string(),
            "currency": currency,
            "memo": memo,
            "lines": lines,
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
            let party_id = payload["party_id"].as_str().unwrap_or_default().to_string();
            let role = self.role.to_string();
            let lines: Vec<Value> = lines_of(payload).to_vec();
            let read = read_tx(registry, ctx, move |tx| {
                Box::pin(async move {
                    let party = tx
                        .query_one(Statement::from_sql_and_values(
                            DbBackend::Postgres,
                            "SELECT p.display_name, p.status, EXISTS ( \
                               SELECT 1 FROM party_roles r WHERE r.party_id = p.party_id \
                               AND r.role = $3 AND r.closed_at IS NULL) AS has_role \
                             FROM parties p WHERE p.party_id = $1::uuid AND p.entity_id = $2::uuid",
                            vec![
                                party_id.clone().into(),
                                entity.to_string().into(),
                                role.into(),
                            ],
                        ))
                        .await?;
                    let party = party.map(|r| {
                        (
                            r.try_get::<String>("", "display_name").unwrap_or_default(),
                            r.try_get::<String>("", "status").unwrap_or_default() == "ACTIVE",
                            r.try_get::<bool>("", "has_role").unwrap_or(false),
                        )
                    });
                    let mut inputs = Vec::with_capacity(lines.len());
                    for (i, line) in lines.iter().enumerate() {
                        let tax_code = match line.get("tax_code").and_then(Value::as_str) {
                            Some(code) => {
                                match crate::finance::commercial::documents::tax::load_tax_code(
                                    tx, code,
                                )
                                .await
                                .map_err(|e| {
                                    GroundingError::forbidden(format!("tax:{}", e.reason()))
                                })? {
                                    Some(tc) => Some(tc),
                                    None => return Ok(Err(format!("unknown tax code {code}"))),
                                }
                            }
                            None => None,
                        };
                        inputs.push(CalcLineInput {
                            line_key: i.to_string(),
                            quantity: dec(line, "quantity").unwrap_or_default(),
                            unit_price: dec(line, "unit_price").unwrap_or_default(),
                            discount_percent: dec(line, "discount_percent").unwrap_or_default(),
                            tax_code,
                            tax_mode: None,
                        });
                    }
                    let calculated = match calculate(&CalcInput {
                        lines: inputs,
                        doc_discount: None,
                    }) {
                        Ok(c) => c,
                        Err(e) => {
                            return Ok(Err(format!("the lines are not valid: {}", e.reason())))
                        }
                    };
                    Ok(Ok((party, calculated)))
                })
            })
            .await;
            let (party, calculated) = match read {
                Ok((Ok(v), _)) => v,
                Ok((Err(msg), _)) => return Err(ReachError::Invalid(msg)),
                Err(e) => {
                    tracing::warn!(error = %e, "draft tool facts read failed");
                    return Err(ReachError::Dependency("temporarily unavailable".into()));
                }
            };
            let Some((party_name, active, has_role)) = party else {
                return Err(ReachError::Invalid("the party does not exist".into()));
            };
            // Nothing downstream checks the counterparty's status or role, so the
            // tool does: an inactive party, or one without the side's role (a
            // vendor on an invoice, a customer on a bill), is refused inline and,
            // because facts are re-read at the click, also if it changes after
            // staging.
            if !active {
                return Err(ReachError::Invalid("the party is not active".into()));
            }
            if !has_role {
                return Err(ReachError::Invalid(format!(
                    "the party is not an active {}",
                    self.role.to_ascii_lowercase()
                )));
            }
            let party_known = true;
            let mut extra = Map::new();
            extra.insert("party_known".into(), json!(party_known));
            let mut display = Map::new();
            display.insert("party_name".into(), json!(party_name));
            display.insert("net".into(), json!(format_money(&calculated.net_total)));
            display.insert("tax".into(), json!(format_money(&calculated.tax_total)));
            display.insert("line_count".into(), json!(calculated.lines.len()));
            display.insert("tax_by_code".into(), tax_by_code(&calculated));
            Ok(ToolFacts {
                amount: Some(format_money(&calculated.gross_total)),
                currency: payload["currency"].as_str().map(str::to_string),
                extra,
                source: None,
                display,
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
            let party_id = payload["party_id"]
                .as_str()
                .and_then(|s| Uuid::parse_str(s).ok())
                .ok_or_else(|| CommandError::forbidden("party_id_invalid"))?;
            let lines = lines_of(payload)
                .iter()
                .map(|l| DraftLineSpec {
                    catalog_item_id: None,
                    description: l["description"].as_str().unwrap_or_default().to_string(),
                    quantity: l["quantity"].as_str().unwrap_or_default().to_string(),
                    unit_price: l["unit_price"].as_str().unwrap_or_default().to_string(),
                    uom_code: None,
                    discount_percent: l
                        .get("discount_percent")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    tax_code: l
                        .get("tax_code")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    tax_mode: None,
                    account_id: None,
                    dimension_set_id: None,
                    source_line_ref: None,
                    tax: Default::default(),
                })
                .collect();
            let spec = DraftSpec {
                kind: self.kind,
                party_id,
                book_id,
                series_id: None,
                currency: payload["currency"].as_str().unwrap_or_default().to_string(),
                payment_terms_id: None,
                due_date: None,
                original_header_id: None,
                independent_credit_reason: None,
                doc_discount_percent: None,
                doc_discount_amount: None,
                memo: payload["memo"].as_str().unwrap_or_default().to_string(),
                source_channel: "API".to_string(),
                lines,
                tax: Default::default(),
            };
            docs::draft_document(registry, ctx, idempotency_key, spec)
                .await
                .map_err(CommandError::from)
        })
    }

    fn readable(&self, payload: &Value, facts: &ToolFacts) -> ReadableChange {
        let party = facts
            .display
            .get("party_name")
            .and_then(Value::as_str)
            .unwrap_or("an unknown party");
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
                tax_code: l
                    .get("tax_code")
                    .and_then(Value::as_str)
                    .map(str::to_string),
            })
            .collect();
        let subject = format!("Draft {} for {party}", self.noun);
        ReadableChange::new(
            subject.clone(),
            Accounts::None {
                reason: "No ledger entry until a person issues it.".to_string(),
            },
            self.tax_effect(facts),
            undo_sentence(self.undo()),
        )
        .with_amount(facts.amount.clone(), facts.currency.clone())
        .with_change(Change {
            subject,
            field: "Status".to_string(),
            before: None,
            after: Some("Draft, nothing is posted until a person issues it".to_string()),
        })
        .with_lines(lines)
        .with_model_text("Memo", payload["memo"].as_str().unwrap_or_default())
    }
}

impl DraftTool {
    /// The tax the draft's calculation produced, from the facts the staging read
    /// recorded; "no tax" when no line carries a tax code.
    fn tax_effect(&self, facts: &ToolFacts) -> Tax {
        let by_code: Vec<TaxByCode> = facts
            .display
            .get("tax_by_code")
            .and_then(Value::as_array)
            .map(|rows| {
                rows.iter()
                    .filter_map(|r| {
                        Some(TaxByCode {
                            code: r.get("code")?.as_str()?.to_string(),
                            rate: r.get("rate").and_then(Value::as_str).map(str::to_string),
                            tax: r.get("tax")?.as_str()?.to_string(),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        let money = |key: &str| {
            facts
                .display
                .get(key)
                .and_then(Value::as_str)
                .map(str::to_string)
        };
        match (money("net"), money("tax"), facts.amount.clone()) {
            (Some(net), Some(tax), Some(total)) if !by_code.is_empty() => Tax::Effect {
                net,
                tax,
                total,
                by_code,
            },
            _ => Tax::None {
                reason: "No line carries a tax code, so no tax is added.".to_string(),
            },
        }
    }
}

/// Tax per tax code from a draft's calculation: the code, its rate as text (the
/// sum of its components' rates) and the tax it adds, as exact strings.
fn tax_by_code(
    calculated: &crate::finance::commercial::documents::calc::CalculatedDocument,
) -> Value {
    let mut order: Vec<String> = Vec::new();
    let mut totals: std::collections::BTreeMap<String, (Decimal, Option<Decimal>)> =
        std::collections::BTreeMap::new();
    for line in &calculated.lines {
        let Some(code) = &line.tax_code else { continue };
        let rate: Option<Decimal> = line
            .components
            .iter()
            .map(|c| Decimal::from_str_exact(c.rate.trim()).ok())
            .try_fold(Decimal::ZERO, |acc, r| r.and_then(|r| acc.checked_add(r)));
        let entry = totals.entry(code.clone()).or_insert((Decimal::ZERO, rate));
        if !order.contains(code) {
            order.push(code.clone());
        }
        entry.0 += line.tax;
    }
    Value::Array(
        order
            .into_iter()
            .filter_map(|code| {
                let (tax, rate) = totals.get(&code)?;
                Some(json!({
                    "code": code,
                    "rate": rate.map(|r| r.normalize().to_string()),
                    "tax": format_money(tax),
                }))
            })
            .collect(),
    )
}
