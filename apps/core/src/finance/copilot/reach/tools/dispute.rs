//! `ar.dispute_item`: flag an open receivable as disputed through
//! `receivables.open_item.dispute`. Nothing posts; it raises a collections
//! review item. The write is bound to the open item's version: if the item moves
//! between what the person saw and the click, the approval is stale.

use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DbBackend, Statement};
use serde_json::{json, Map, Value};
use uuid::Uuid;

use super::super::tool::{BoxFut, ReachError, ReachTool, Source, ToolFacts, Undo};
use super::common;
use crate::db::DbRegistry;
use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::error::CommandError;
use crate::finance::commands::uow::Execution;
use crate::finance::copilot::act_gate::ObserveFn;
use crate::finance::copilot::grounding::resolver::read_tx;
use crate::finance::copilot::readable::{undo_sentence, Accounts, Change, ReadableChange, Tax};
use crate::finance::receivables::service as receivables;
use crate::finance::receivables::types::DisputeSpec;
use crate::finance::workflow::types::ObservedFacts;
use crate::render::format_money;

const MAX_REASON: usize = 255;
const SOURCE_KIND: &str = "AR_OPEN_ITEM";

pub struct DisputeTool;

pub static AR_DISPUTE_ITEM: DisputeTool = DisputeTool;

impl ReachTool for DisputeTool {
    fn name(&self) -> &'static str {
        "ar.dispute_item"
    }
    fn op(&self) -> &'static str {
        receivables::OP_DISPUTE
    }
    fn caps_all(&self) -> &'static [&'static str] {
        &["payment:record"]
    }
    fn undo(&self) -> Undo {
        Undo::Person("resolve the dispute")
    }
    fn compensator(&self) -> Option<&'static str> {
        Some(receivables::OP_RESOLVE_DISPUTE)
    }
    fn groups(&self) -> &'static [&'static str] {
        &["receivables"]
    }
    fn description(&self) -> &'static str {
        "Mark an open customer invoice as disputed, with the reason. Nothing is posted; it raises a collections review item."
    }
    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "open_item_id": {"type": "string", "description": "The open receivable's id (look it up first)."},
                "reason": {"type": "string", "maxLength": MAX_REASON}
            },
            "required": ["open_item_id", "reason"],
            "additionalProperties": false
        })
    }

    fn normalise(&self, raw: &Value) -> Result<Value, ReachError> {
        let o = common::object(raw, "the arguments")?;
        common::only_keys(o, &["open_item_id", "reason"], "the arguments")?;
        let id = common::uuid(o, "open_item_id")?;
        let reason = common::text(o, "reason", MAX_REASON, true)?.unwrap_or_default();
        Ok(json!({"open_item_id": id.to_string(), "reason": reason}))
    }

    fn facts<'a>(
        &'a self,
        registry: &'a DbRegistry,
        ctx: &'a ResolvedExecutionContext,
        payload: &'a Value,
    ) -> BoxFut<'a, Result<ToolFacts, ReachError>> {
        Box::pin(async move {
            let entity = ctx.entity_id();
            let id = payload["open_item_id"]
                .as_str()
                .unwrap_or_default()
                .to_string();
            let id_for_read = id.clone();
            let read = read_tx(registry, ctx, move |tx| {
                Box::pin(async move {
                    let row = tx
                        .query_one(Statement::from_sql_and_values(
                            DbBackend::Postgres,
                            "SELECT document_number, currency, open_amount::text AS open_amount, \
                                    lifecycle, dispute_state, event_seq \
                             FROM ar_open_items WHERE open_item_id = $1::uuid AND entity_id = $2::uuid",
                            vec![id_for_read.into(), entity.to_string().into()],
                        ))
                        .await?;
                    Ok(row.map(|r| {
                        (
                            r.try_get::<String>("", "document_number").unwrap_or_default(),
                            r.try_get::<String>("", "currency").unwrap_or_default(),
                            r.try_get::<String>("", "open_amount").unwrap_or_default(),
                            r.try_get::<String>("", "lifecycle").unwrap_or_default(),
                            r.try_get::<String>("", "dispute_state").unwrap_or_default(),
                            r.try_get::<i64>("", "event_seq").unwrap_or(-1),
                        )
                    }))
                })
            })
            .await;
            let row = match read {
                Ok((row, _)) => row,
                Err(e) => {
                    tracing::warn!(error = %e, "dispute tool facts read failed");
                    return Err(ReachError::Dependency("temporarily unavailable".into()));
                }
            };
            let Some((number, currency, open_amount, lifecycle, dispute_state, seq)) = row else {
                return Err(ReachError::Invalid("the open item does not exist".into()));
            };
            if lifecycle != "OPEN" {
                return Err(ReachError::Invalid("the item is not open".into()));
            }
            if dispute_state == "DISPUTED" {
                return Err(ReachError::Invalid("the item is already disputed".into()));
            }
            let amount = Decimal::from_str_exact(&open_amount)
                .map(|d| format_money(&d))
                .map_err(|_| ReachError::Dependency("temporarily unavailable".into()))?;
            let mut display = Map::new();
            display.insert("document_number".into(), json!(number));
            Ok(ToolFacts {
                amount: Some(amount),
                currency: Some(currency),
                extra: Map::new(),
                source: Some(Source {
                    kind: SOURCE_KIND.to_string(),
                    id,
                    version: Some(seq),
                }),
                display,
            })
        })
    }

    fn observe(&self, payload: &Value) -> Option<ObserveFn> {
        let id = payload.get("open_item_id")?.as_str()?.to_string();
        Some(std::sync::Arc::new(move |tx| {
            let id = id.clone();
            Box::pin(async move {
                // Read under a row lock in the write's own transaction, so the
                // version the approval binds is the one the handler acts on.
                let row = tx
                    .query_one(Statement::from_sql_and_values(
                        DbBackend::Postgres,
                        "SELECT event_seq FROM ar_open_items WHERE open_item_id = $1::uuid FOR UPDATE",
                        vec![id.into()],
                    ))
                    .await
                    .map_err(CommandError::from)?;
                Ok(ObservedFacts {
                    source_version: row.and_then(|r| r.try_get::<i64>("", "event_seq").ok()),
                    ..ObservedFacts::default()
                })
            })
        }))
    }

    fn exec<'a>(
        &'a self,
        registry: &'a DbRegistry,
        ctx: &'a ResolvedExecutionContext,
        idempotency_key: &'a str,
        payload: &'a Value,
    ) -> BoxFut<'a, Result<Execution, CommandError>> {
        Box::pin(async move {
            let open_item_id = payload["open_item_id"]
                .as_str()
                .and_then(|s| Uuid::parse_str(s).ok())
                .ok_or_else(|| CommandError::forbidden("open_item_id_invalid"))?;
            receivables::dispute(
                registry,
                ctx,
                idempotency_key,
                DisputeSpec {
                    open_item_id,
                    reason: payload["reason"].as_str().unwrap_or_default().to_string(),
                    due_at: None,
                },
            )
            .await
            .map_err(CommandError::from)
        })
    }

    fn readable(&self, payload: &Value, facts: &ToolFacts) -> ReadableChange {
        let number = facts
            .display
            .get("document_number")
            .and_then(Value::as_str)
            .unwrap_or("an invoice");
        ReadableChange::new(
            format!("Dispute {number}"),
            Accounts::None {
                reason: "No ledger entry is written; the invoice stays as it is.".to_string(),
            },
            Tax::None {
                reason: "No tax changes.".to_string(),
            },
            undo_sentence(self.undo()),
        )
        .with_amount(facts.amount.clone(), facts.currency.clone())
        .with_change(Change {
            subject: number.to_string(),
            field: "Status".to_string(),
            before: Some("Open".to_string()),
            after: Some("Disputed".to_string()),
        })
        .with_model_text("Reason", payload["reason"].as_str().unwrap_or_default())
    }
}
