//! `ar.draft_invoice` and `ap.draft_bill`: create a DRAFT document through
//! `commercial.document.draft`. Nothing posts; a person issues or discards the
//! draft. The model sees a narrow schema: party, currency, memo and up to 20
//! lines of description, quantity, unit price, optional line discount, an
//! optional catalog item, an optional tax code and the reason for it. Account,
//! dimension, series, terms, tax mode, discounts at document level and source
//! references are never model-controlled.
//!
//! Tax follows the books' own determination (roadmap Phase 5c, requirement
//! 3.8): staging settles every line exactly as the draft command will, so the
//! `amount` fact and the readable preview come from the settled codes, never
//! from what the model asked for. A code the model supplies that is not the
//! determined one (an override, or a choice where nothing could be decided)
//! needs a written reason and raises the policy fact `tax_override`; an item
//! the model picks raises `tax_item_chosen`. Determination itself is never an
//! AI decision, and issuing stays a person's act.
//!
//! A bill may also name the income tax section a person should withhold under
//! (`withholding_section`, `india-tax-depth` requirement 8.7). Only the name: the
//! rate, the amount, a catch-up or a certificate are never the model's.

use std::collections::HashMap;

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
use crate::finance::commercial::documents::calc::{
    calculate, CalcInput, CalcLineInput, CalculatedDocument,
};
use crate::finance::commercial::documents::determine::REASON_MAX_CHARS;
use crate::finance::commercial::documents::draft_tax::{
    self, HeaderTax, LineInput, StoredWithholding, TaxDoc,
};
use crate::finance::commercial::documents::error::DocumentError;
use crate::finance::commercial::documents::service as docs;
use crate::finance::commercial::documents::tax::{
    direction_of, load_tax_code, load_tax_code_settled,
};
use crate::finance::commercial::documents::types::{
    DocumentKind, DraftLineSpec, DraftSpec, HeaderTaxIntent, LineTaxIntent, TaxInputsSpec,
    TaxSource, WithholdingSpec,
};
use crate::finance::commercial::documents::withholding;
use crate::finance::copilot::grounding::resolver::read_tx;
use crate::finance::copilot::grounding::GroundingError;
use crate::finance::copilot::readable::{
    undo_sentence, Accounts, Change, ReadableChange, ReadableLine, Tax, TaxByCode,
};
use crate::render::format_money;
use crate::tax::types::TaxCode;

const MAX_LINES: usize = 20;
const MAX_MEMO: usize = 500;
const MAX_DESCRIPTION: usize = 200;
const SECTION: &str = "withholding_section";
const MAX_SECTION: usize = 31;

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
        match self.kind {
            DocumentKind::Bill => &[
                "party_known",
                "tax_override",
                "tax_item_chosen",
                "withholding_chosen",
            ],
            _ => &["party_known", "tax_override", "tax_item_chosen"],
        }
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
        let mut schema = json!({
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
                            "catalog_item_id": {"type": "string", "description": "Optional id of an active catalog item (look it up first; never invent one). The item's tax category helps the books decide the tax."},
                            "tax_code": {"type": "string", "description": "Optional tax code from the workspace's tax codes. Leave it out and the books decide the tax from the item and place of supply; a code that differs from that needs tax_reason."},
                            "tax_reason": {"type": "string", "maxLength": REASON_MAX_CHARS, "description": "Why tax_code differs from what the books decide; required with such a code."}
                        },
                        "required": ["description", "quantity", "unit_price"],
                        "additionalProperties": false
                    }
                }
            },
            "required": ["party_id", "currency", "lines"],
            "additionalProperties": false
        });
        if self.kind == DocumentKind::Bill {
            schema["properties"][SECTION] = json!({
                "type": "string", "maxLength": MAX_SECTION,
                "description": "Optional income tax (TDS) section this bill should be withheld under. The books work out the rate and amount; leave it out when unsure."
            });
        }
        schema
    }

    fn normalise(&self, raw: &Value) -> Result<Value, ReachError> {
        let o = common::object(raw, "the arguments")?;
        let mut allowed = vec!["kind", "party_id", "currency", "memo", "lines"];
        if self.kind == DocumentKind::Bill {
            allowed.push(SECTION);
        }
        common::only_keys(o, &allowed, "the arguments")?;
        let section = common::text(o, SECTION, MAX_SECTION, false)?.filter(|s| !s.is_empty());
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
                    "catalog_item_id",
                    "tax_code",
                    "tax_reason",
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
            let catalog_item_id = match l.get("catalog_item_id") {
                None | Some(Value::Null) => None,
                Some(_) => Some(common::uuid(l, "catalog_item_id")?),
            };
            let tax_code = common::tax_code(l, "tax_code")?;
            let tax_reason =
                common::text(l, "tax_reason", REASON_MAX_CHARS, false)?.filter(|r| !r.is_empty());
            let mut out = Map::new();
            out.insert("description".into(), json!(description));
            out.insert("quantity".into(), json!(quantity.to_string()));
            out.insert("unit_price".into(), json!(unit_price.to_string()));
            if let Some(d) = discount {
                out.insert("discount_percent".into(), json!(d.to_string()));
            }
            if let Some(id) = catalog_item_id {
                out.insert("catalog_item_id".into(), json!(id.to_string()));
            }
            if let Some(t) = tax_code {
                out.insert("tax_code".into(), json!(t));
            }
            if let Some(r) = tax_reason {
                out.insert("tax_reason".into(), json!(r));
            }
            lines.push(Value::Object(out));
        }
        let mut out = json!({
            "kind": self.kind_token,
            "party_id": party_id.to_string(),
            "currency": currency,
            "memo": memo,
            "lines": lines,
        });
        if let Some(section) = section {
            out[SECTION] = json!(section);
        }
        Ok(out)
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
            let kind = self.kind;
            let lines: Vec<Value> = lines_of(payload).to_vec();
            let section = section_of(payload);
            let named_section = section.is_some();
            let owned_ctx = ctx.clone();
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
                    // An unusable counterparty is refused by the caller before
                    // anything else is read.
                    let Some(party_uuid) = Uuid::parse_str(&party_id)
                        .ok()
                        .filter(|_| matches!(party, Some((_, true, true))))
                    else {
                        return Ok(Ok(StagedRead { party, tax: None }));
                    };
                    let items = match read_items(tx, entity, &lines).await? {
                        Ok(items) => items,
                        Err(msg) => return Ok(Err(msg)),
                    };
                    for line in &lines {
                        if let Some(code) = line.get("tax_code").and_then(Value::as_str) {
                            if load_tax_code(tx, code)
                                .await
                                .map_err(|e| {
                                    GroundingError::forbidden(format!("tax:{}", e.reason()))
                                })?
                                .is_none()
                            {
                                return Ok(Err(format!("unknown tax code {code}")));
                            }
                        }
                    }
                    // The same settlement the draft command makes, read-only:
                    // the model's code and reason are choices, and what the books
                    // determine decides everything else.
                    let intents: Vec<LineTaxIntent> = lines
                        .iter()
                        .map(|l| LineTaxIntent {
                            choice: None,
                            reason: l
                                .get("tax_reason")
                                .and_then(Value::as_str)
                                .map(str::to_string),
                            carry: None,
                            itc_override: None,
                            hsn_sac: None,
                            supplier_invoice: None,
                        })
                        .collect();
                    let inputs: Vec<LineInput<'_>> = lines
                        .iter()
                        .zip(&intents)
                        .enumerate()
                        .map(|(i, (line, intent))| LineInput {
                            ordinal: i as i32 + 1,
                            catalog_item_id: item_of(line),
                            tax_code: line.get("tax_code").and_then(Value::as_str),
                            source_line_ref: None,
                            intent,
                        })
                        .collect();
                    let header_tax = HeaderTax::default();
                    if let Some(name) = &section {
                        // The check the draft command makes for the same name.
                        let named = HeaderTax {
                            withholding: Some(StoredWithholding::Section {
                                section: name.clone(),
                                catch_up_base: "0.0000".into(),
                                set_by: String::new(),
                            }),
                            ..HeaderTax::default()
                        };
                        if let Err(e) = withholding::check_draft(tx, &entity, kind, &named).await {
                            return match section_refusal(name, &e) {
                                Some(sentence) => Ok(Err(sentence)),
                                None => {
                                    Err(GroundingError::forbidden(format!("tax:{}", e.reason())))
                                }
                            };
                        }
                    }
                    let doc = TaxDoc {
                        header_id: Uuid::nil(),
                        kind,
                        party_id: Some(party_uuid),
                        original_header_id: None,
                        series_id: None,
                        tax: &header_tax,
                    };
                    let settlements = match draft_tax::for_draft(tx, &owned_ctx, &doc, &inputs)
                        .await
                    {
                        Ok(settlements) => settlements,
                        Err(e) => {
                            return match refusal_sentence(&e) {
                                Some(sentence) => Ok(Err(sentence)),
                                None => {
                                    Err(GroundingError::forbidden(format!("tax:{}", e.reason())))
                                }
                            }
                        }
                    };
                    let direction = direction_of(kind);
                    let mut calc_inputs = Vec::with_capacity(lines.len());
                    let mut tax_lines = Vec::with_capacity(lines.len());
                    let mut overridden = false;
                    for (i, (line, settlement)) in lines.iter().zip(&settlements).enumerate() {
                        let ordinal = i + 1;
                        let settled = &settlement.settled;
                        // A code the model chose against, or where nothing could
                        // be decided, is the model's tax decision: it must say why.
                        let chosen_by_model =
                            matches!(settled.source, TaxSource::Override | TaxSource::Manual);
                        if chosen_by_model && settled.reason.is_none() {
                            return Ok(Err(reason_required_sentence(ordinal, &settled.determined)));
                        }
                        overridden |= chosen_by_model;
                        let tax_code = match &settled.code {
                            Some(code) => Some(
                                match load_tax_code_settled(
                                    tx,
                                    code,
                                    Some(settled.source),
                                    direction,
                                    None,
                                )
                                .await
                                .map_err(|e| {
                                    GroundingError::forbidden(format!("tax:{}", e.reason()))
                                })? {
                                    Some(tc) => tc,
                                    None => return Ok(Err(format!("unknown tax code {code}"))),
                                },
                            ),
                            None => None,
                        };
                        let determined_words = match settled.determined_code.as_deref() {
                            Some(d) if settled.code.as_deref() != Some(d) => load_tax_code(tx, d)
                                .await
                                .map_err(|e| {
                                    GroundingError::forbidden(format!("tax:{}", e.reason()))
                                })?
                                .map(|tc| code_words(&tc)),
                            _ => None,
                        };
                        tax_lines.push(json!({
                            "ordinal": ordinal,
                            "source": settled.source.as_str(),
                            "code": settled.code,
                            "code_words": tax_code.as_ref().map(code_words),
                            "determined": settled.determined,
                            "determined_words": determined_words,
                            "note": settled.note,
                            "reason": settled.reason,
                            "item": item_of(line).and_then(|id| items.get(&id)).map(|i| json!({
                                "label": i.label,
                                "category": i.category,
                            })),
                        }));
                        calc_inputs.push(CalcLineInput {
                            line_key: i.to_string(),
                            quantity: dec(line, "quantity").unwrap_or_default(),
                            unit_price: dec(line, "unit_price").unwrap_or_default(),
                            discount_percent: dec(line, "discount_percent").unwrap_or_default(),
                            tax_code,
                            tax_mode: None,
                        });
                    }
                    let calculated = match calculate(&CalcInput {
                        lines: calc_inputs,
                        doc_discount: None,
                    }) {
                        Ok(c) => c,
                        Err(e) => {
                            return Ok(Err(format!("the lines are not valid: {}", e.reason())))
                        }
                    };
                    let item_chosen = lines.iter().any(|l| item_of(l).is_some());
                    Ok(Ok(StagedRead {
                        party,
                        tax: Some(TaxRead {
                            calculated,
                            tax_lines,
                            overridden,
                            item_chosen,
                        }),
                    }))
                })
            })
            .await;
            let StagedRead { party, tax } = match read {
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
            let Some(TaxRead {
                calculated,
                tax_lines,
                overridden,
                item_chosen,
            }) = tax
            else {
                return Err(ReachError::Dependency("temporarily unavailable".into()));
            };
            let party_known = true;
            let mut extra = Map::new();
            extra.insert("party_known".into(), json!(party_known));
            extra.insert("tax_override".into(), json!(overridden));
            extra.insert("tax_item_chosen".into(), json!(item_chosen));
            if self.kind == DocumentKind::Bill {
                extra.insert("withholding_chosen".into(), json!(named_section));
            }
            let mut display = Map::new();
            display.insert("party_name".into(), json!(party_name));
            display.insert("net".into(), json!(format_money(&calculated.net_total)));
            display.insert("tax".into(), json!(format_money(&calculated.tax_total)));
            display.insert("line_count".into(), json!(calculated.lines.len()));
            display.insert("tax_by_code".into(), tax_by_code(&calculated));
            display.insert("tax_lines".into(), Value::Array(tax_lines));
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
                    catalog_item_id: item_of(l),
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
                    tax: LineTaxIntent {
                        choice: None,
                        reason: l
                            .get("tax_reason")
                            .and_then(Value::as_str)
                            .map(str::to_string),
                        carry: None,
                        itc_override: None,
                        hsn_sac: None,
                        supplier_invoice: None,
                    },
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
                tax: HeaderTaxIntent {
                    inputs: TaxInputsSpec {
                        withholding: section_of(payload).map(|section| {
                            Some(WithholdingSpec::Section {
                                section,
                                catch_up_base: None,
                            })
                        }),
                        ..TaxInputsSpec::default()
                    },
                    ..HeaderTaxIntent::default()
                },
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
        let tax_lines = tax_lines_of(facts);
        let lines: Vec<ReadableLine> = lines_of(payload)
            .iter()
            .enumerate()
            .map(|(i, l)| ReadableLine {
                description: l["description"].as_str().unwrap_or_default().to_string(),
                quantity: l["quantity"].as_str().unwrap_or_default().to_string(),
                unit_price: l["unit_price"].as_str().unwrap_or_default().to_string(),
                discount_percent: l
                    .get("discount_percent")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                // What the books settled, not what the model asked for.
                tax_code: match tax_lines.get(i) {
                    Some(t) => t.get("code").and_then(Value::as_str).map(str::to_string),
                    None => l
                        .get("tax_code")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                },
            })
            .collect();
        let subject = format!("Draft {} for {party}", self.noun);
        let mut readable = ReadableChange::new(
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
        .with_lines(lines);
        if let Some(section) = section_of(payload) {
            readable = readable.with_change(Change {
                subject: format!("Bill from {party}"),
                field: "Income tax to withhold, chosen by the assistant".to_string(),
                before: None,
                after: Some(format!(
                    "Section {section}. The amount is worked out when a person issues the bill"
                )),
            });
        }
        for tax_line in tax_lines {
            let ordinal = tax_line["ordinal"].as_u64().unwrap_or_default();
            let (changes, reason) = tax_line_words(tax_line);
            for c in changes {
                readable = readable.with_change(Change {
                    subject: format!("Line {ordinal}"),
                    field: c.field,
                    before: c.before,
                    after: Some(c.after),
                });
            }
            if let Some(reason) = reason {
                readable = readable
                    .with_model_text(&format!("Reason for the tax on line {ordinal}"), &reason);
            }
        }
        readable.with_model_text("Memo", payload["memo"].as_str().unwrap_or_default())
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
                reason: match tax_lines_of(facts)
                    .iter()
                    .filter(|t| t["source"] == json!(TaxSource::Unresolved.as_str()))
                    .count()
                {
                    0 => "No line carries a tax code, so no tax is added.".to_string(),
                    n => format!(
                        "Tax is not decided for {n} line{}: a person chooses it when reviewing the draft, so no tax is added yet.",
                        if n == 1 { "" } else { "s" }
                    ),
                },
            },
        }
    }
}

/// Tax per tax code from a draft's calculation: the code, its rate as text (the
/// sum of its components' rates) and the tax it adds, as exact strings.
pub(super) fn tax_by_code(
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

/// What staging read for one draft: the counterparty, and, when it is usable,
/// the settled tax of every line.
struct StagedRead {
    /// Display name, whether it is active and whether it holds the side's role.
    party: Option<(String, bool, bool)>,
    tax: Option<TaxRead>,
}

/// The draft's tax as the books settle it.
struct TaxRead {
    calculated: CalculatedDocument,
    /// One record per line, in order: how it was settled and in words.
    tax_lines: Vec<Value>,
    /// Some line carries a code the model chose rather than the determined one.
    overridden: bool,
    /// Some line names a catalog item.
    item_chosen: bool,
}

/// A catalog item as the approver reads it.
pub(super) struct ItemRef {
    pub(super) label: String,
    category: Option<String>,
}

/// The section a bill's payload names.
fn section_of(payload: &Value) -> Option<String> {
    payload
        .get(SECTION)
        .and_then(Value::as_str)
        .map(str::to_string)
}

/// Why a section cannot be named, in a sentence the model can act on.
fn section_refusal(section: &str, error: &DocumentError) -> Option<String> {
    match error.reason().split(':').next()? {
        "withholding_not_enabled" => Some(
            "This workspace does not withhold income tax. Leave withholding_section out."
                .to_string(),
        ),
        "withholding_section_not_in_force" => Some(format!(
            "Section {section} is not one this workspace withholds on bills today. Leave withholding_section out and a person chooses."
        )),
        _ => None,
    }
}

fn item_of(line: &Value) -> Option<Uuid> {
    line.get("catalog_item_id")
        .and_then(Value::as_str)
        .and_then(|s| Uuid::parse_str(s).ok())
}

/// The active catalog items of the entity the lines name; an item that does not
/// exist here, or is inactive, is refused with a sentence.
pub(super) async fn read_items(
    tx: &sea_orm::DatabaseTransaction,
    entity: Uuid,
    lines: &[Value],
) -> Result<Result<HashMap<Uuid, ItemRef>, String>, GroundingError> {
    let mut items = HashMap::new();
    for id in lines.iter().filter_map(item_of) {
        if items.contains_key(&id) {
            continue;
        }
        let row = tx
            .query_one(Statement::from_sql_and_values(
                DbBackend::Postgres,
                "SELECT label, tax_category, status FROM catalog_items \
                 WHERE catalog_item_id = $1::uuid AND entity_id = $2::uuid",
                vec![id.to_string().into(), entity.to_string().into()],
            ))
            .await?;
        let Some(row) = row else {
            return Ok(Err(format!("unknown item {id}")));
        };
        let label = row.try_get::<String>("", "label").unwrap_or_default();
        if row.try_get::<String>("", "status").unwrap_or_default() != "ACTIVE" {
            return Ok(Err(format!("the item {label} is not active")));
        }
        items.insert(
            id,
            ItemRef {
                label,
                category: row
                    .try_get::<Option<String>>("", "tax_category")
                    .unwrap_or_default()
                    .filter(|c| !c.trim().is_empty()),
            },
        );
    }
    Ok(Ok(items))
}

/// A tax rate as a short percentage: `9.0000` reads `9`.
fn rate_words(rate: &str) -> String {
    Decimal::from_str_exact(rate.trim())
        .map(|d| d.normalize().to_string())
        .unwrap_or_else(|_| rate.trim().to_string())
}

/// A code with its components in words: `GST18 (9% CGST + 9% SGST)`.
fn code_words(code: &TaxCode) -> String {
    let parts: Vec<String> = code
        .components
        .iter()
        .map(|c| format!("{}% {}", rate_words(&c.rate), c.name))
        .collect();
    if parts.is_empty() {
        code.code.clone()
    } else {
        format!("{} ({})", code.code, parts.join(" + "))
    }
}

/// The sentence for a tax choice that needs a reason and has none. `token` is
/// what the books determined for the line: a code, `not_taxable` or
/// `unresolved`.
fn reason_required_sentence(ordinal: usize, token: &str) -> String {
    let what = match token {
        "not_taxable" => "no document tax applies to this line, so a tax_code".to_string(),
        "unresolved" => {
            "the tax for this line could not be decided from the item and place of supply, so a chosen tax_code"
                .to_string()
        }
        code => format!("the books determine tax code {code} for this line, so a different tax_code"),
    };
    format!(
        "Line {ordinal}: {what} needs a tax_reason of 1 to {REASON_MAX_CHARS} characters saying why. Leave tax_code out and the books decide, or a person chooses."
    )
}

/// The sentence for a refusal of the draft's tax settlement, when it is one a
/// model can act on; `None` for anything else (a storage or resolution fault).
fn refusal_sentence(error: &DocumentError) -> Option<String> {
    let mut parts = error.reason().splitn(4, ':');
    let kind = parts.next()?;
    let ordinal: usize = parts.next()?.parse().ok()?;
    let detail = parts.next()?;
    match kind {
        "tax_override_reason_required" => Some(reason_required_sentence(ordinal, detail)),
        "tax_code_not_applicable" => Some(format!(
            "Line {ordinal}: tax code {detail} is not one this workspace can use for that line. Leave tax_code out and the books decide, or a person chooses."
        )),
        "tax_code_unknown" => Some(format!(
            "Line {ordinal}: there is no tax code {detail} in this workspace."
        )),
        "tax_code_inactive" => Some(format!(
            "Line {ordinal}: tax code {detail} is no longer active."
        )),
        "tax_code_not_in_force" => Some(format!(
            "Line {ordinal}: tax code {detail} is not in force on {}.",
            parts.next().unwrap_or("the tax date")
        )),
        _ => None,
    }
}

/// The per-line tax records staging kept in the facts' display.
fn tax_lines_of(facts: &ToolFacts) -> &[Value] {
    facts
        .display
        .get("tax_lines")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[])
}

/// Why determination could not settle a line, in words.
fn unresolved_words(note: &str) -> String {
    match note {
        "missing_fact:item_category" => "the item has no tax category".to_string(),
        "missing_fact:place_of_supply" => "the place of supply is not known".to_string(),
        "missing_fact:home_state" => "the registration's state is not known".to_string(),
        "no_candidate" => "no tax code is in force for it on the tax date".to_string(),
        "ambiguous_registration" => {
            "the workspace has more than one deciding registration".to_string()
        }
        n if n.starts_with("ambiguous:") => "more than one tax code fits it".to_string(),
        _ => "it could not be decided".to_string(),
    }
}

/// Why a line carries no document tax, in words.
fn not_taxable_words(note: &str) -> &'static str {
    match note {
        "supplier_not_charging_gst" => "the supplier does not charge GST",
        "import_outside_document_tax" => {
            "an import or special economic zone purchase carries no GST on the supplier's document"
        }
        _ => "no document tax applies to it",
    }
}

/// One thing a settled line changes, as the approver reads it.
struct LineChange {
    field: String,
    before: Option<String>,
    after: String,
}

fn change(field: &str, before: Option<String>, after: String) -> LineChange {
    LineChange {
        field: field.to_string(),
        before,
        after,
    }
}

/// One settled line in words for the approver: the changes to show and the
/// model-written reason to quote, when there is one.
/// A line left to the caller's own code (no deciding registration) says nothing
/// beyond what the line already shows.
fn tax_line_words(line: &Value) -> (Vec<LineChange>, Option<String>) {
    let text = |key: &str| line.get(key).and_then(Value::as_str).map(str::to_string);
    let code_text = text("code_words").or_else(|| text("code"));
    let mut changes = Vec::new();
    if let Some(item) = line.get("item").filter(|i| i.is_object()) {
        let label = item["label"].as_str().unwrap_or_default();
        let after = match item["category"].as_str() {
            Some(category) => format!("{label} ({category})"),
            None => format!("{label} (no tax category)"),
        };
        changes.push(change("Item chosen by the assistant", None, after));
    }
    let mut reason = None;
    match line["source"].as_str() {
        Some("DETERMINED") => changes.push(change(
            "Tax set from item and place of supply",
            None,
            code_text.unwrap_or_else(|| "no tax".to_string()),
        )),
        Some("OVERRIDE") => {
            let before = text("determined_words")
                .or_else(|| text("determined"))
                .unwrap_or_else(|| "no tax".to_string());
            changes.push(change(
                "Tax changed by the assistant",
                Some(before),
                code_text.unwrap_or_else(|| "no tax".to_string()),
            ));
            reason = text("reason");
        }
        Some("MANUAL") => {
            changes.push(change(
                "Tax chosen by the assistant",
                None,
                code_text.unwrap_or_else(|| "no tax".to_string()),
            ));
            reason = text("reason");
        }
        Some("NOT_TAXABLE") => changes.push(change(
            "Tax",
            None,
            format!(
                "No document tax: {}",
                not_taxable_words(&text("note").unwrap_or_default())
            ),
        )),
        Some("UNRESOLVED") => changes.push(change(
            "Tax",
            None,
            format!(
                "Not decided, {}. A person chooses it before the draft can be issued.",
                unresolved_words(&text("note").unwrap_or_default())
            ),
        )),
        _ => {}
    }
    (changes, reason)
}
