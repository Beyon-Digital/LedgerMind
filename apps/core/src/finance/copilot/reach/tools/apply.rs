//! `payments.apply_to_open_items`: put cash already recorded, and not yet applied, against
//! the same party's open invoices or bills through `payments.unapplied.apply`.
//! No money moves; the books reclass it from the advance account. It is
//! `Review::Always`.
//!
//! The model names the payment, the open items and the amounts, and the
//! accounting date. The party, book, currency and side come from the payment.
//! Staging checks each item belongs to that party and still owes at least what
//! would be applied, and that the payment has that much left.

use rust_decimal::Decimal;
use sea_orm::ConnectionTrait;
use serde_json::{json, Map, Value};
use uuid::Uuid;

use super::super::tool::{BoxFut, ReachError, ReachTool, Review, Source, ToolFacts, Undo};
use super::common;
use super::everyday::{
    base_currency, broken, closed_period, look, main_book, observe_version, party_name,
    period_open, statement, unread,
};
use super::submissions::{date, display_str, payload_id};
use crate::db::DbRegistry;
use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::error::CommandError;
use crate::finance::commands::uow::Execution;
use crate::finance::context::AccountingDate;
use crate::finance::copilot::act_gate::ObserveFn;
use crate::finance::copilot::readable::{undo_sentence, Accounts, Change, ReadableChange, Tax};
use crate::finance::settlements::types::{
    command, PaymentKind, PaymentLifecycle, PaymentTarget, UnappliedApplySpec,
};
use crate::finance::settlements::{rows as payment_rows, service as settlements};
use crate::render::format_money;

const KEYS: &[&str] = &["payment_id", "accounting_date", "allocations"];
const ALLOCATION_KEYS: &[&str] = &["open_item_id", "amount"];
const MAX_ALLOCATIONS: usize = 10;
const PAYMENT_VERSION_SQL: &str = "SELECT row_version::bigint AS v FROM payment_records \
     WHERE payment_id = $1::uuid FOR UPDATE";

const APPLY_UNDO: Undo = Undo::Manual(
    "No money moves. A person can reverse the allocation afterwards, which posts a reversing entry.",
);

pub struct ApplyPaymentTool;

pub static PAYMENTS_APPLY: ApplyPaymentTool = ApplyPaymentTool;

/// The pairs of a normalised payload.
fn allocations(payload: &Value) -> Option<Vec<(Uuid, Decimal)>> {
    payload
        .get("allocations")?
        .as_array()?
        .iter()
        .map(|a| {
            Some((
                Uuid::parse_str(a.get("open_item_id")?.as_str()?).ok()?,
                Decimal::from_str_exact(a.get("amount")?.as_str()?).ok()?,
            ))
        })
        .collect()
}

struct Item {
    number: String,
    owed: Decimal,
    applying: Decimal,
}

struct Read {
    receipt: bool,
    party: String,
    paid_on: String,
    currency: String,
    total: Decimal,
    unapplied: Decimal,
    row_version: i64,
    items: Vec<Item>,
}

impl ReachTool for ApplyPaymentTool {
    fn name(&self) -> &'static str {
        "payments.apply_to_open_items"
    }
    fn op(&self) -> &'static str {
        command::UNAPPLIED_APPLY
    }
    fn caps_all(&self) -> &'static [&'static str] {
        &["payment:record"]
    }
    fn review(&self) -> Review {
        Review::Always
    }
    fn fact_keys(&self) -> &'static [&'static str] {
        &["period_open"]
    }
    fn undo(&self) -> Undo {
        APPLY_UNDO
    }
    fn compensator(&self) -> Option<&'static str> {
        None
    }
    fn groups(&self) -> &'static [&'static str] {
        &["everyday"]
    }
    fn description(&self) -> &'static str {
        "Apply a payment already recorded and not yet applied to the same party's open invoices (money received) or bills (money paid). No money moves. Look up the payment and open item ids first."
    }
    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "payment_id": {"type": "string", "description": "The recorded receipt or payment."},
                "accounting_date": {"type": "string", "description": "YYYY-MM-DD."},
                "allocations": {
                    "type": "array",
                    "minItems": 1,
                    "maxItems": MAX_ALLOCATIONS,
                    "items": {
                        "type": "object",
                        "properties": {
                            "open_item_id": {"type": "string"},
                            "amount": {"type": "string", "description": "Decimal string."}
                        },
                        "required": ["open_item_id", "amount"],
                        "additionalProperties": false
                    }
                }
            },
            "required": ["payment_id", "accounting_date", "allocations"],
            "additionalProperties": false
        })
    }

    fn normalise(&self, raw: &Value) -> Result<Value, ReachError> {
        let o = common::object(raw, "the arguments")?;
        common::only_keys(o, KEYS, "the arguments")?;
        let list = o
            .get("allocations")
            .and_then(Value::as_array)
            .filter(|a| !a.is_empty() && a.len() <= MAX_ALLOCATIONS)
            .ok_or_else(|| {
                ReachError::Invalid(format!("allocations needs 1 to {MAX_ALLOCATIONS} entries"))
            })?;
        let mut picked = std::collections::BTreeMap::new();
        for entry in list {
            let entry = common::object(entry, "an allocation")?;
            common::only_keys(entry, ALLOCATION_KEYS, "an allocation")?;
            let item = common::uuid(entry, "open_item_id")?.to_string();
            let amount = common::decimal(entry, "amount", 4, Decimal::ZERO, true, None)?
                .ok_or_else(|| ReachError::Invalid("amount is required".into()))?;
            if picked.insert(item, amount.to_string()).is_some() {
                return Err(ReachError::Invalid("an item is listed twice".into()));
            }
        }
        Ok(json!({
            "payment_id": common::uuid(o, "payment_id")?.to_string(),
            "accounting_date": date(o, "accounting_date")?,
            "allocations": picked
                .into_iter()
                .map(|(item, amount)| json!({"open_item_id": item, "amount": amount}))
                .collect::<Vec<_>>(),
        }))
    }

    fn facts<'a>(
        &'a self,
        registry: &'a DbRegistry,
        ctx: &'a ResolvedExecutionContext,
        payload: &'a Value,
    ) -> BoxFut<'a, Result<ToolFacts, ReachError>> {
        Box::pin(async move {
            let payment_id = payload_id(payload, "payment_id")?;
            let read = read_payment(registry, ctx, payload, payment_id).await?;
            let applied: Decimal = read.items.iter().map(|i| i.applying).sum();
            let mut display = Map::new();
            display.insert("receipt".into(), json!(read.receipt));
            display.insert("party".into(), json!(read.party));
            display.insert("paid_on".into(), json!(read.paid_on));
            display.insert("payment_total".into(), json!(format_money(&read.total)));
            display.insert("unapplied".into(), json!(format_money(&read.unapplied)));
            display.insert(
                "left".into(),
                json!(format_money(&(read.unapplied - applied))),
            );
            display.insert(
                "items".into(),
                Value::Array(
                    read.items
                        .iter()
                        .map(|i| {
                            json!({
                                "number": i.number,
                                "owed": format_money(&i.owed),
                                "applying": format_money(&i.applying),
                                "after": format_money(&(i.owed - i.applying)),
                            })
                        })
                        .collect(),
                ),
            );
            let mut extra = Map::new();
            extra.insert("period_open".into(), json!(true));
            Ok(ToolFacts {
                amount: Some(format_money(&applied)),
                currency: Some(read.currency),
                extra,
                source: Some(Source {
                    kind: "PAYMENT_RECORD".to_string(),
                    id: payment_id.to_string(),
                    version: Some(read.row_version),
                }),
                display,
            })
        })
    }

    fn observe(&self, payload: &Value) -> Option<ObserveFn> {
        let id = payload.get("payment_id")?.as_str()?.to_string();
        Some(observe_version(PAYMENT_VERSION_SQL, id))
    }

    fn exec<'a>(
        &'a self,
        registry: &'a DbRegistry,
        ctx: &'a ResolvedExecutionContext,
        idempotency_key: &'a str,
        payload: &'a Value,
    ) -> BoxFut<'a, Result<Execution, CommandError>> {
        Box::pin(async move {
            let invalid = || CommandError::forbidden("allocation_payload_invalid");
            let payment_id = payload_id(payload, "payment_id").map_err(|_| invalid())?;
            let read = read_payment(registry, ctx, payload, payment_id)
                .await
                .map_err(unread)?;
            let spec = UnappliedApplySpec {
                payment_id,
                book_id: main_book(ctx).map_err(|_| invalid())?,
                expected_version: Some(read.row_version),
                targets: allocations(payload)
                    .ok_or_else(invalid)?
                    .into_iter()
                    .map(|(open_item_id, amount)| PaymentTarget {
                        open_item_id,
                        amount,
                    })
                    .collect(),
                accounting_date: AccountingDate::parse(
                    payload["accounting_date"].as_str().unwrap_or_default(),
                )
                .map_err(|_| invalid())?,
            };
            settlements::apply_unapplied(registry, ctx, idempotency_key, spec)
                .await
                .map_err(CommandError::from)
        })
    }

    fn readable(&self, payload: &Value, facts: &ToolFacts) -> ReadableChange {
        let receipt = facts.display.get("receipt") != Some(&Value::Bool(false));
        let party = display_str(facts, "party").unwrap_or("a party");
        let amount = facts.amount.clone().unwrap_or_default();
        let currency = facts.currency.clone().unwrap_or_default();
        let items = facts
            .display
            .get("items")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let (what, item_word, way) = if receipt {
            ("money received from", "Invoice", "Customer still owes")
        } else {
            ("money paid to", "Bill", "You still owe")
        };
        let numbers: Vec<&str> = items.iter().filter_map(|i| i["number"].as_str()).collect();
        let mut change = ReadableChange::new(
            format!(
                "Apply {amount} {currency} of {what} {party} to {}",
                if numbers.is_empty() {
                    "their open items".to_string()
                } else {
                    numbers.join(", ")
                }
            ),
            Accounts::None {
                reason: if receipt {
                    "The books move this from the customer advance account to receivables."
                } else {
                    "The books move this from the vendor advance account to payables."
                }
                .to_string(),
            },
            Tax::None {
                reason: "No tax is recorded.".to_string(),
            },
            undo_sentence(self.undo()),
        )
        .with_amount(facts.amount.clone(), facts.currency.clone());
        for item in &items {
            change = change.with_change(Change {
                subject: format!(
                    "{item_word} {}",
                    item["number"].as_str().unwrap_or_default()
                ),
                field: way.to_string(),
                before: item["owed"].as_str().map(str::to_string),
                after: item["after"].as_str().map(str::to_string),
            });
        }
        let subject = match display_str(facts, "paid_on") {
            Some(on) => format!("Payment of {on}"),
            None => "Payment".to_string(),
        };
        change = change.with_change(Change {
            subject,
            field: "Not yet applied".to_string(),
            before: display_str(facts, "unapplied").map(str::to_string),
            after: display_str(facts, "left").map(str::to_string),
        });
        if let Some(on) = payload.get("accounting_date").and_then(Value::as_str) {
            change = change.with_change(Change {
                subject: "Allocation".to_string(),
                field: "Accounting date".to_string(),
                before: None,
                after: Some(on.to_string()),
            });
        }
        change
    }
}

/// The payment and the items it would clear, or why it cannot be applied here
/// (the same refusals `payments.unapplied.apply` makes).
async fn read_payment(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    payload: &Value,
    payment_id: Uuid,
) -> Result<Read, ReachError> {
    let entity = ctx.entity_id();
    let book = main_book(ctx)?;
    let wanted = allocations(payload)
        .ok_or_else(|| ReachError::Invalid("allocations are not readable".into()))?;
    let on = payload["accounting_date"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    look(registry, ctx, move |tx| {
        Box::pin(async move {
            let Some(payment) = payment_rows::get_payment(tx, &payment_id)
                .await
                .map_err(broken)?
                .filter(|p| p.entity_id == entity)
            else {
                return Ok(Err("that payment does not exist".into()));
            };
            let receipt = match payment.kind {
                PaymentKind::Receipt => true,
                PaymentKind::Payment => false,
                _ => return Ok(Err("a refund or chargeback cannot be applied".into())),
            };
            if payment.lifecycle != PaymentLifecycle::Recorded {
                return Ok(Err("that payment has been reversed".into()));
            }
            if payment.book_id != book || payment.currency != base_currency(tx, entity).await? {
                return Ok(Err(
                    "that payment is on another book or in another currency; a person applies it"
                        .into(),
                ));
            }
            let sql = if receipt {
                "SELECT party_id::text AS party_id, document_number, currency::text AS currency, \
                        book_id::text AS book_id, lifecycle::text AS lifecycle, \
                        open_amount::text AS open_amount, 'NONE' AS hold_state \
                 FROM ar_open_items WHERE open_item_id = $1::uuid AND entity_id = $2::uuid"
            } else {
                "SELECT party_id::text AS party_id, document_number, currency::text AS currency, \
                        book_id::text AS book_id, lifecycle::text AS lifecycle, \
                        open_amount::text AS open_amount, hold_state::text AS hold_state \
                 FROM ap_open_items WHERE open_item_id = $1::uuid AND entity_id = $2::uuid"
            };
            let mut items = Vec::new();
            for (open_item_id, applying) in wanted {
                let row = tx
                    .query_one(statement(
                        sql,
                        vec![open_item_id.to_string().into(), entity.to_string().into()],
                    ))
                    .await?;
                let Some(row) = row else {
                    return Ok(Err(if receipt {
                        "money received applies to invoices only; one item was not found"
                    } else {
                        "money paid applies to bills only; one item was not found"
                    }
                    .into()));
                };
                let text = |column: &str| row.try_get::<String>("", column).unwrap_or_default();
                let number = text("document_number");
                if text("party_id") != payment.party_id.to_string() {
                    return Ok(Err(format!("{number} belongs to someone else")));
                }
                if text("book_id") != book.to_string() || text("currency") != payment.currency {
                    return Ok(Err(format!("{number} is in another book or currency")));
                }
                if text("lifecycle") != "OPEN" || text("hold_state") != "NONE" {
                    return Ok(Err(format!("{number} is not open for payment")));
                }
                let owed = Decimal::from_str_exact(&text("open_amount")).map_err(broken)?;
                if applying > owed {
                    return Ok(Err(format!("{number} owes only {}", format_money(&owed))));
                }
                items.push(Item {
                    number,
                    owed,
                    applying,
                });
            }
            let applied: Decimal = items.iter().map(|i| i.applying).sum();
            if applied > payment.unapplied_amount {
                return Ok(Err(format!(
                    "only {} of that payment is not yet applied",
                    format_money(&payment.unapplied_amount)
                )));
            }
            if !period_open(tx, book, &on).await? {
                return Ok(Err(closed_period(&on)));
            }
            let Some(party) = party_name(tx, entity, payment.party_id).await? else {
                return Ok(Err("that payment has no party".into()));
            };
            Ok(Ok(Read {
                receipt,
                party,
                paid_on: payment.accounting_date.to_db_string(),
                currency: payment.currency.clone(),
                total: payment.amount,
                unapplied: payment.unapplied_amount,
                row_version: payment.row_version,
                items,
            }))
        })
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::finance::copilot::reach::gate::offered_reason;

    const PAYMENT: &str = "6f9619ff-8b86-d011-b42d-00c04fc964ff";
    const A: &str = "1f9619ff-8b86-d011-b42d-00c04fc964ff";
    const B: &str = "2f9619ff-8b86-d011-b42d-00c04fc964ff";

    fn args() -> Value {
        json!({
            "payment_id": PAYMENT, "accounting_date": "2026-12-08",
            "allocations": [{"open_item_id": B, "amount": "50.00"}, {"open_item_id": A, "amount": "0.1"}]
        })
    }

    #[test]
    fn allocations_are_exact_and_in_a_fixed_order() {
        let n = PAYMENTS_APPLY.normalise(&args()).unwrap();
        assert_eq!(
            n["allocations"],
            json!([{"open_item_id": A, "amount": "0.1"}, {"open_item_id": B, "amount": "50"}])
        );
        assert_eq!(PAYMENTS_APPLY.normalise(&n).unwrap(), n);
        let total: Decimal = allocations(&n).unwrap().iter().map(|a| a.1).sum();
        assert_eq!(format_money(&total), "50.1000");
    }

    #[test]
    fn bad_allocations_and_server_fields_are_refused() {
        for key in ["book_id", "expected_version", "party_id", "beneficiary_id"] {
            let mut bad = args();
            bad[key] = json!(A);
            assert!(PAYMENTS_APPLY.normalise(&bad).is_err(), "{key}");
        }
        for list in [
            json!([]),
            json!([{"open_item_id": A, "amount": "1"}, {"open_item_id": A, "amount": "2"}]),
            json!([{"open_item_id": A, "amount": "0"}]),
            json!([{"open_item_id": A, "amount": 1.5}]),
            json!([{"open_item_id": A, "amount": "1", "discount": "1"}]),
            json!(vec![json!({"open_item_id": A, "amount": "1"}); 11]),
        ] {
            let mut bad = args();
            bad["allocations"] = list.clone();
            assert!(PAYMENTS_APPLY.normalise(&bad).is_err(), "{list}");
        }
    }

    #[test]
    fn it_always_needs_a_person_carries_its_amount_and_binds_the_payment() {
        assert_eq!(PAYMENTS_APPLY.review(), Review::Always);
        assert!(PAYMENTS_APPLY.amount_bearing());
        assert!(offered_reason(PAYMENTS_APPLY.op()).is_none());
        assert!(PAYMENTS_APPLY
            .observe(&json!({"payment_id": PAYMENT}))
            .is_some());
    }

    #[test]
    fn the_approver_reads_what_is_owed_before_and_after() {
        let facts = ToolFacts {
            amount: Some("50.0000".into()),
            currency: Some("INR".into()),
            display: [
                ("receipt", json!(true)),
                ("party", json!("Acme Corp")),
                ("paid_on", json!("2026-12-01")),
                ("unapplied", json!("80.0000")),
                ("left", json!("30.0000")),
                (
                    "items",
                    json!([{"number": "INV-1", "owed": "100.0000", "applying": "50.0000", "after": "50.0000"}]),
                ),
            ]
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect(),
            ..ToolFacts::default()
        };
        let payload = PAYMENTS_APPLY.normalise(&args()).unwrap();
        let text = serde_json::to_string(&PAYMENTS_APPLY.readable(&payload, &facts)).unwrap();
        for expected in [
            "Apply 50.0000 INR of money received from Acme Corp to INV-1",
            "\"before\":\"100.0000\",\"after\":\"50.0000\"",
            "\"before\":\"80.0000\",\"after\":\"30.0000\"",
            "No money moves",
        ] {
            assert!(text.contains(expected), "{expected}: {text}");
        }
        assert!(!text.contains(PAYMENT) && !text.contains(A));
    }
}
