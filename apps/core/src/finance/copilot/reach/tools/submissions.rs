//! `payables.submit_bill`, `expenses.submit_claim` and `ar.record_promise`: the
//! next step after intake, through `payables.bill.submit`,
//! `expenses.claim.submit` and `receivables.open_item.promise`. None of them
//! posts a journal or moves money. Submitting a bill or a claim only asks for an
//! approval that a different person with approval rights decides; recording a
//! promise only leaves a collections note on an open invoice. All three are
//! `Review::Always`, so a person's click is needed whatever the workspace policy
//! says, and each is bound to the record's version: if the bill, claim or
//! invoice moves between what the person saw and the click, the approval is
//! stale.
//!
//! The model names the record (an id it looked up first) and the one thing the
//! step needs: the accounting date the post would use (bill, claim) or the date
//! and optional note of the promise. The amounts, the vendor, the employee and
//! the lines are the record's own and are read, never typed here. The expense
//! policy set is pinned to the workspace default server-side, so a model cannot
//! pick a laxer one. Staging mirrors each service's preconditions, so nothing
//! fails after a click.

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
use crate::finance::context::AccountingDate;
use crate::finance::copilot::act_gate::ObserveFn;
use crate::finance::copilot::grounding::resolver::read_tx;
use crate::finance::copilot::readable::{undo_sentence, Accounts, Change, ReadableChange, Tax};
use crate::finance::expenses::service::{self as expenses, OP_SUBMIT as OP_CLAIM_SUBMIT};
use crate::finance::expenses::types::SubmitSpec as ClaimSubmitSpec;
use crate::finance::payables::service::{self as payables, OP_SUBMIT as OP_BILL_SUBMIT};
use crate::finance::payables::types::SubmitSpec as BillSubmitSpec;
use crate::finance::receivables::service::{self as receivables, OP_PROMISE};
use crate::finance::receivables::types::PromiseSpec;
use crate::finance::workflow::policy::DEFAULT_SET_NAME;
use crate::finance::workflow::types::ObservedFacts;
use crate::render::format_money;

/// The column is VARCHAR(255).
const MAX_NOTE: usize = 255;
const BILL_KEYS: &[&str] = &["bill_id", "accounting_date"];
const CLAIM_KEYS: &[&str] = &["claim_id", "accounting_date"];
const PROMISE_KEYS: &[&str] = &["open_item_id", "promised_date", "note"];
const BILL_SOURCE_KIND: &str = "AP_BILL";
const CLAIM_SOURCE_KIND: &str = "EXPENSE_CLAIM";
const ITEM_SOURCE_KIND: &str = "AR_OPEN_ITEM";

pub(super) fn invalid(msg: impl Into<String>) -> ReachError {
    ReachError::Invalid(msg.into())
}

pub(super) fn unavailable() -> ReachError {
    ReachError::Dependency("temporarily unavailable".into())
}

/// A strict `YYYY-MM-DD` date, re-emitted in that form, in a sane range.
pub(super) fn date(o: &Map<String, Value>, key: &str) -> Result<String, ReachError> {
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

pub(super) fn display_str<'a>(facts: &'a ToolFacts, key: &str) -> Option<&'a str> {
    facts
        .display
        .get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
}

fn title_case(token: &str) -> String {
    let mut chars = token.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + &chars.as_str().to_lowercase(),
        None => String::new(),
    }
}

pub(super) fn payload_id(payload: &Value, key: &str) -> Result<Uuid, ReachError> {
    payload
        .get(key)
        .and_then(Value::as_str)
        .and_then(|s| Uuid::parse_str(s).ok())
        .ok_or_else(|| invalid(format!("{key} must be an id")))
}

/// An exact money string from a NUMERIC rendered as text.
pub(super) fn money_of(text: &str) -> Result<String, ReachError> {
    Decimal::from_str_exact(text)
        .map(|d| format_money(&d))
        .map_err(|_| unavailable())
}

/// Locks the record in the write's own transaction and reads its event counter,
/// so the version the approval binds is the one the handler acts on.
fn observe_event_seq(table: &'static str, id_column: &'static str, id: String) -> ObserveFn {
    let sql = format!("SELECT event_seq FROM {table} WHERE {id_column} = $1::uuid FOR UPDATE");
    std::sync::Arc::new(move |tx| {
        let id = id.clone();
        let sql = sql.clone();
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
                source_version: row.and_then(|r| r.try_get::<i64>("", "event_seq").ok()),
                ..ObservedFacts::default()
            })
        })
    })
}

/// Why a bill or claim cannot be submitted (a plain sentence for the model), or
/// `None` when its lifecycle allows it. A rejected record may be corrected and
/// asked again; a record already waiting on a live approval is not asked twice.
fn submit_lifecycle_refusal(
    what: &str,
    lifecycle: &str,
    start: &str,
    live_approval: bool,
) -> Option<String> {
    if lifecycle == start || lifecycle == "REJECTED" {
        return None;
    }
    if lifecycle == "SUBMITTED" {
        return if live_approval {
            Some(format!("that {what} is already waiting for approval"))
        } else {
            None
        };
    }
    Some(format!(
        "that {what} is {} and cannot be submitted for approval",
        lifecycle.to_lowercase()
    ))
}

// ---------------------------------------------------------------------------
// payables.submit_bill
// ---------------------------------------------------------------------------

pub struct SubmitBillTool;

pub static PAYABLES_SUBMIT_BILL: SubmitBillTool = SubmitBillTool;

/// What staging read about the bill a submission is for.
struct BillRow {
    lifecycle: String,
    duplicate_state: String,
    header_status: Option<String>,
    has_book: bool,
    live_approval: bool,
    vendor_name: String,
    vendor_reference: String,
    currency: String,
    total: String,
    event_seq: i64,
}

impl ReachTool for SubmitBillTool {
    fn name(&self) -> &'static str {
        "payables.submit_bill"
    }
    fn op(&self) -> &'static str {
        OP_BILL_SUBMIT
    }
    fn caps_all(&self) -> &'static [&'static str] {
        &["bill:draft"]
    }
    fn review(&self) -> Review {
        Review::Always
    }
    fn undo(&self) -> Undo {
        // Submitting only requests an approval; a person can reject or let it
        // lapse, and nothing is posted or paid.
        Undo::CreationOnly
    }
    fn compensator(&self) -> Option<&'static str> {
        None
    }
    fn groups(&self) -> &'static [&'static str] {
        &["bills"]
    }
    fn description(&self) -> &'static str {
        "Submit a registered supplier bill for approval, with the accounting date it would post on. Requests an approval from another person; nothing is posted or paid."
    }
    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "bill_id": {"type": "string", "description": "The registered bill's id (look it up first; never invent one)."},
                "accounting_date": {"type": "string", "description": "The date the bill would be posted on, YYYY-MM-DD."}
            },
            "required": ["bill_id", "accounting_date"],
            "additionalProperties": false
        })
    }

    fn normalise(&self, raw: &Value) -> Result<Value, ReachError> {
        let o = common::object(raw, "the arguments")?;
        common::only_keys(o, BILL_KEYS, "the arguments")?;
        let bill_id = common::uuid(o, "bill_id")?;
        let accounting_date = date(o, "accounting_date")?;
        Ok(json!({
            "bill_id": bill_id.to_string(),
            "accounting_date": accounting_date,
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
            let bill_id = payload_id(payload, "bill_id")?;
            let read = read_tx(registry, ctx, move |tx| {
                Box::pin(async move {
                    let row = tx
                        .query_one(Statement::from_sql_and_values(
                            DbBackend::Postgres,
                            "SELECT b.lifecycle, b.duplicate_state, b.currency, b.vendor_reference, \
                                    b.declared_total::text AS total, b.event_seq, \
                                    (b.book_id IS NOT NULL) AS has_book, \
                                    p.display_name AS vendor_name, h.status AS header_status, \
                                    (b.approval_id IS NOT NULL AND EXISTS ( \
                                        SELECT 1 FROM approvals a \
                                        WHERE a.entity_id = b.entity_id AND a.approval_id = b.approval_id \
                                          AND a.state::text IN ('REQUESTED','APPROVED'))) AS live_approval \
                             FROM ap_bills b \
                             JOIN parties p ON p.party_id = b.party_id AND p.entity_id = b.entity_id \
                             LEFT JOIN commercial_headers_v2 h \
                                    ON h.header_id = b.header_id AND h.entity_id = b.entity_id \
                             WHERE b.bill_id = $1::uuid AND b.entity_id = $2::uuid",
                            vec![bill_id.to_string().into(), entity.to_string().into()],
                        ))
                        .await?;
                    Ok(row.map(|r| BillRow {
                        lifecycle: r.try_get::<String>("", "lifecycle").unwrap_or_default(),
                        duplicate_state: r
                            .try_get::<String>("", "duplicate_state")
                            .unwrap_or_default(),
                        header_status: r.try_get::<Option<String>>("", "header_status").unwrap_or(None),
                        has_book: r.try_get::<bool>("", "has_book").unwrap_or(false),
                        live_approval: r.try_get::<bool>("", "live_approval").unwrap_or(false),
                        vendor_name: r.try_get::<String>("", "vendor_name").unwrap_or_default(),
                        vendor_reference: r
                            .try_get::<String>("", "vendor_reference")
                            .unwrap_or_default(),
                        currency: r.try_get::<String>("", "currency").unwrap_or_default(),
                        total: r.try_get::<String>("", "total").unwrap_or_default(),
                        event_seq: r.try_get::<i64>("", "event_seq").unwrap_or(-1),
                    }))
                })
            })
            .await;
            let bill = match read {
                Ok((Some(bill), _)) => bill,
                Ok((None, _)) => return Err(invalid("the bill does not exist")),
                Err(e) => {
                    tracing::warn!(error = %e, "submit bill tool facts read failed");
                    return Err(unavailable());
                }
            };
            // The same refusals the submission would make later.
            if let Some(why) =
                submit_lifecycle_refusal("bill", &bill.lifecycle, "RECEIVED", bill.live_approval)
            {
                return Err(invalid(why));
            }
            if matches!(bill.duplicate_state.as_str(), "SUSPECT" | "CONFIRMED") {
                return Err(invalid(
                    "that bill is flagged as a possible duplicate; a person reviews that first",
                ));
            }
            if bill.header_status.as_deref() != Some("DRAFT") {
                return Err(invalid("the bill's document is no longer a draft"));
            }
            if !bill.has_book {
                return Err(invalid("the bill has no book"));
            }
            let total = money_of(&bill.total)?;
            let mut display = Map::new();
            display.insert("vendor_name".into(), json!(bill.vendor_name));
            display.insert("vendor_reference".into(), json!(bill.vendor_reference));
            display.insert("total".into(), json!(total));
            display.insert("status".into(), json!(title_case(&bill.lifecycle)));
            Ok(ToolFacts {
                amount: Some(total),
                currency: Some(bill.currency),
                extra: Map::new(),
                source: Some(Source {
                    kind: BILL_SOURCE_KIND.to_string(),
                    id: bill_id.to_string(),
                    version: Some(bill.event_seq),
                }),
                display,
            })
        })
    }

    fn observe(&self, payload: &Value) -> Option<ObserveFn> {
        let id = payload.get("bill_id")?.as_str()?.to_string();
        Some(observe_event_seq("ap_bills", "bill_id", id))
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
            payables::submit_bill(registry, ctx, idempotency_key, spec)
                .await
                .map_err(CommandError::from)
        })
    }

    fn readable(&self, payload: &Value, facts: &ToolFacts) -> ReadableChange {
        let vendor = display_str(facts, "vendor_name").unwrap_or("an unknown vendor");
        let number = display_str(facts, "vendor_reference");
        let headline = match number {
            Some(n) => format!("Submit bill {n} from {vendor} for approval"),
            None => format!("Submit a bill from {vendor} for approval"),
        };
        let subject = match number {
            Some(n) => format!("Bill {n}"),
            None => "Bill".to_string(),
        };
        let mut readable = ReadableChange::new(
            headline,
            Accounts::None {
                reason: "No ledger entry is written; the bill posts only after a person approves it and it is posted."
                    .to_string(),
            },
            Tax::None {
                reason: "Submitting adds no tax; the bill's tax is recorded as it stands."
                    .to_string(),
            },
            undo_sentence(self.undo()),
        )
        .with_amount(facts.amount.clone(), facts.currency.clone())
        .with_change(Change {
            subject: subject.clone(),
            field: "Status".to_string(),
            before: display_str(facts, "status").map(str::to_string),
            after: Some(
                "Waiting for approval by another person; nothing is posted or paid".to_string(),
            ),
        })
        .with_change(Change {
            subject: subject.clone(),
            field: "Vendor".to_string(),
            before: None,
            after: Some(vendor.to_string()),
        });
        if let Some(date) = payload.get("accounting_date").and_then(Value::as_str) {
            readable = readable.with_change(Change {
                subject,
                field: "Planned accounting date".to_string(),
                before: None,
                after: Some(date.to_string()),
            });
        }
        readable
    }
}

/// The domain spec for a normalised bill submission.
fn bill_spec_from(payload: &Value) -> Option<BillSubmitSpec> {
    Some(BillSubmitSpec {
        bill_id: Uuid::parse_str(payload.get("bill_id")?.as_str()?).ok()?,
        accounting_date: AccountingDate::parse(payload.get("accounting_date")?.as_str()?).ok()?,
    })
}

// ---------------------------------------------------------------------------
// expenses.submit_claim
// ---------------------------------------------------------------------------

pub struct SubmitClaimTool;

pub static EXPENSES_SUBMIT_CLAIM: SubmitClaimTool = SubmitClaimTool;

/// What staging read about the claim a submission is for.
struct ClaimRow {
    lifecycle: String,
    duplicate_state: String,
    live_approval: bool,
    employee_name: String,
    claim_reference: String,
    currency: String,
    total: String,
    line_count: i32,
    event_seq: i64,
}

impl ReachTool for SubmitClaimTool {
    fn name(&self) -> &'static str {
        "expenses.submit_claim"
    }
    fn op(&self) -> &'static str {
        OP_CLAIM_SUBMIT
    }
    fn caps_all(&self) -> &'static [&'static str] {
        &["bill:draft"]
    }
    fn review(&self) -> Review {
        Review::Always
    }
    fn undo(&self) -> Undo {
        // Submitting only creates the draft documents and an approval request;
        // a person can reject it, and no journal is written.
        Undo::CreationOnly
    }
    fn compensator(&self) -> Option<&'static str> {
        None
    }
    fn groups(&self) -> &'static [&'static str] {
        &["expenses"]
    }
    fn description(&self) -> &'static str {
        "Submit a registered expense claim for approval, with the accounting date it would post on. Checked against the workspace's default policy; nothing is posted or paid."
    }
    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "claim_id": {"type": "string", "description": "The registered claim's id (look it up first; never invent one)."},
                "accounting_date": {"type": "string", "description": "The date the claim would be posted on, YYYY-MM-DD."}
            },
            "required": ["claim_id", "accounting_date"],
            "additionalProperties": false
        })
    }

    fn normalise(&self, raw: &Value) -> Result<Value, ReachError> {
        let o = common::object(raw, "the arguments")?;
        // The policy set is pinned in `exec`; a model-supplied one is an unknown
        // field and refused here.
        common::only_keys(o, CLAIM_KEYS, "the arguments")?;
        let claim_id = common::uuid(o, "claim_id")?;
        let accounting_date = date(o, "accounting_date")?;
        Ok(json!({
            "claim_id": claim_id.to_string(),
            "accounting_date": accounting_date,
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
            let claim_id = payload_id(payload, "claim_id")?;
            let read = read_tx(registry, ctx, move |tx| {
                Box::pin(async move {
                    let row = tx
                        .query_one(Statement::from_sql_and_values(
                            DbBackend::Postgres,
                            "SELECT c.lifecycle, c.duplicate_state, c.currency, c.claim_reference, \
                                    (c.personal_total + c.card_total)::text AS total, \
                                    c.line_count, c.event_seq, p.display_name AS employee_name, \
                                    (c.approval_id IS NOT NULL AND EXISTS ( \
                                        SELECT 1 FROM approvals a \
                                        WHERE a.entity_id = c.entity_id AND a.approval_id = c.approval_id \
                                          AND a.state::text IN ('REQUESTED','APPROVED'))) AS live_approval \
                             FROM expense_claims c \
                             JOIN parties p ON p.party_id = c.employee_party_id AND p.entity_id = c.entity_id \
                             WHERE c.claim_id = $1::uuid AND c.entity_id = $2::uuid",
                            vec![claim_id.to_string().into(), entity.to_string().into()],
                        ))
                        .await?;
                    Ok(row.map(|r| ClaimRow {
                        lifecycle: r.try_get::<String>("", "lifecycle").unwrap_or_default(),
                        duplicate_state: r
                            .try_get::<String>("", "duplicate_state")
                            .unwrap_or_default(),
                        live_approval: r.try_get::<bool>("", "live_approval").unwrap_or(false),
                        employee_name: r
                            .try_get::<String>("", "employee_name")
                            .unwrap_or_default(),
                        claim_reference: r
                            .try_get::<String>("", "claim_reference")
                            .unwrap_or_default(),
                        currency: r.try_get::<String>("", "currency").unwrap_or_default(),
                        total: r.try_get::<String>("", "total").unwrap_or_default(),
                        line_count: r.try_get::<i32>("", "line_count").unwrap_or(0),
                        event_seq: r.try_get::<i64>("", "event_seq").unwrap_or(-1),
                    }))
                })
            })
            .await;
            let claim = match read {
                Ok((Some(claim), _)) => claim,
                Ok((None, _)) => return Err(invalid("the expense claim does not exist")),
                Err(e) => {
                    tracing::warn!(error = %e, "submit claim tool facts read failed");
                    return Err(unavailable());
                }
            };
            // The same refusals the submission would make later.
            if let Some(why) = submit_lifecycle_refusal(
                "expense claim",
                &claim.lifecycle,
                "DRAFT",
                claim.live_approval,
            ) {
                return Err(invalid(why));
            }
            if matches!(claim.duplicate_state.as_str(), "SUSPECT" | "CONFIRMED") {
                return Err(invalid(
                    "that claim is flagged as a possible duplicate; a person reviews that first",
                ));
            }
            if claim.line_count <= 0 {
                return Err(invalid("the expense claim has no lines"));
            }
            let total = money_of(&claim.total)?;
            let mut display = Map::new();
            display.insert("employee_name".into(), json!(claim.employee_name));
            display.insert("claim_reference".into(), json!(claim.claim_reference));
            display.insert("total".into(), json!(total));
            display.insert("line_count".into(), json!(claim.line_count));
            display.insert("status".into(), json!(title_case(&claim.lifecycle)));
            Ok(ToolFacts {
                amount: Some(total),
                currency: Some(claim.currency),
                extra: Map::new(),
                source: Some(Source {
                    kind: CLAIM_SOURCE_KIND.to_string(),
                    id: claim_id.to_string(),
                    version: Some(claim.event_seq),
                }),
                display,
            })
        })
    }

    fn observe(&self, payload: &Value) -> Option<ObserveFn> {
        let id = payload.get("claim_id")?.as_str()?.to_string();
        Some(observe_event_seq("expense_claims", "claim_id", id))
    }

    fn exec<'a>(
        &'a self,
        registry: &'a DbRegistry,
        ctx: &'a ResolvedExecutionContext,
        idempotency_key: &'a str,
        payload: &'a Value,
    ) -> BoxFut<'a, Result<Execution, CommandError>> {
        Box::pin(async move {
            let spec = claim_spec_from(payload)
                .ok_or_else(|| CommandError::forbidden("claim_payload_invalid"))?;
            expenses::submit_claim(registry, ctx, idempotency_key, spec)
                .await
                .map_err(CommandError::from)
        })
    }

    fn readable(&self, payload: &Value, facts: &ToolFacts) -> ReadableChange {
        let employee = display_str(facts, "employee_name").unwrap_or("an employee");
        let number = display_str(facts, "claim_reference");
        let headline = match number {
            Some(n) => format!("Submit expense claim {n} from {employee} for approval"),
            None => format!("Submit an expense claim from {employee} for approval"),
        };
        let subject = match number {
            Some(n) => format!("Claim {n}"),
            None => "Claim".to_string(),
        };
        let mut readable = ReadableChange::new(
            headline,
            Accounts::None {
                reason: "No ledger entry is written; the claim posts only after a person approves it and it is posted."
                    .to_string(),
            },
            Tax::None {
                reason: "Submitting adds no tax; the claim's lines are recorded as they stand."
                    .to_string(),
            },
            undo_sentence(self.undo()),
        )
        .with_amount(facts.amount.clone(), facts.currency.clone())
        .with_change(Change {
            subject: subject.clone(),
            field: "Status".to_string(),
            before: display_str(facts, "status").map(str::to_string),
            after: Some(
                "Waiting for approval by another person; nothing is posted or paid".to_string(),
            ),
        })
        .with_change(Change {
            subject: subject.clone(),
            field: "Claimant".to_string(),
            before: None,
            after: Some(employee.to_string()),
        })
        .with_change(Change {
            subject: subject.clone(),
            field: "Policy".to_string(),
            before: None,
            after: Some("Checked against the workspace's default policy".to_string()),
        });
        if let Some(n) = facts.display.get("line_count").and_then(Value::as_u64) {
            readable = readable.with_change(Change {
                subject: subject.clone(),
                field: "Lines".to_string(),
                before: None,
                after: Some(format!("{n} line{}", if n == 1 { "" } else { "s" })),
            });
        }
        if let Some(date) = payload.get("accounting_date").and_then(Value::as_str) {
            readable = readable.with_change(Change {
                subject,
                field: "Planned accounting date".to_string(),
                before: None,
                after: Some(date.to_string()),
            });
        }
        readable
    }
}

/// The domain spec for a normalised claim submission. The policy set is the
/// workspace default, never the model's to choose.
fn claim_spec_from(payload: &Value) -> Option<ClaimSubmitSpec> {
    Some(ClaimSubmitSpec {
        claim_id: Uuid::parse_str(payload.get("claim_id")?.as_str()?).ok()?,
        policy_set_name: DEFAULT_SET_NAME.to_string(),
        accounting_date: AccountingDate::parse(payload.get("accounting_date")?.as_str()?).ok()?,
    })
}

// ---------------------------------------------------------------------------
// ar.record_promise
// ---------------------------------------------------------------------------

pub struct RecordPromiseTool;

pub static AR_RECORD_PROMISE: RecordPromiseTool = RecordPromiseTool;

/// What staging read about the open invoice a promise is for.
struct ItemRow {
    document_number: String,
    party_name: String,
    currency: String,
    open_amount: String,
    lifecycle: String,
    promised_date: Option<String>,
    promise_note: Option<String>,
    event_seq: i64,
}

impl ReachTool for RecordPromiseTool {
    fn name(&self) -> &'static str {
        "ar.record_promise"
    }
    fn op(&self) -> &'static str {
        OP_PROMISE
    }
    fn caps_all(&self) -> &'static [&'static str] {
        &["payment:record"]
    }
    fn review(&self) -> Review {
        Review::Always
    }
    fn undo(&self) -> Undo {
        // A collections note only; a later promise replaces it and it never
        // blocks or moves money.
        Undo::CreationOnly
    }
    fn compensator(&self) -> Option<&'static str> {
        None
    }
    fn groups(&self) -> &'static [&'static str] {
        &["receivables"]
    }
    fn description(&self) -> &'static str {
        "Record that a customer promised to pay an open invoice by a date, with an optional note. A collections note only; a later promise replaces it and no money moves."
    }
    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "open_item_id": {"type": "string", "description": "The open receivable's id (look it up first)."},
                "promised_date": {"type": "string", "description": "The date the customer promised to pay by, YYYY-MM-DD."},
                "note": {"type": "string", "maxLength": MAX_NOTE, "description": "Optional: who promised and how."}
            },
            "required": ["open_item_id", "promised_date"],
            "additionalProperties": false
        })
    }

    fn normalise(&self, raw: &Value) -> Result<Value, ReachError> {
        let o = common::object(raw, "the arguments")?;
        common::only_keys(o, PROMISE_KEYS, "the arguments")?;
        let id = common::uuid(o, "open_item_id")?;
        let promised_date = date(o, "promised_date")?;
        let note = common::text(o, "note", MAX_NOTE, false)?.filter(|n| !n.is_empty());
        let mut out = json!({
            "open_item_id": id.to_string(),
            "promised_date": promised_date,
        });
        if let Some(note) = note {
            out["note"] = json!(note);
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
            let item_id = payload_id(payload, "open_item_id")?;
            let new_date = payload
                .get("promised_date")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let new_note = payload
                .get("note")
                .and_then(Value::as_str)
                .map(str::to_string);
            let read = read_tx(registry, ctx, move |tx| {
                Box::pin(async move {
                    let row = tx
                        .query_one(Statement::from_sql_and_values(
                            DbBackend::Postgres,
                            "SELECT i.document_number, i.currency, i.open_amount::text AS open_amount, \
                                    i.lifecycle, to_char(i.promised_date, 'YYYY-MM-DD') AS promised_date, \
                                    i.promise_note, i.event_seq, p.display_name AS party_name \
                             FROM ar_open_items i \
                             JOIN parties p ON p.party_id = i.party_id AND p.entity_id = i.entity_id \
                             WHERE i.open_item_id = $1::uuid AND i.entity_id = $2::uuid",
                            vec![item_id.to_string().into(), entity.to_string().into()],
                        ))
                        .await?;
                    Ok(row.map(|r| ItemRow {
                        document_number: r
                            .try_get::<String>("", "document_number")
                            .unwrap_or_default(),
                        party_name: r.try_get::<String>("", "party_name").unwrap_or_default(),
                        currency: r.try_get::<String>("", "currency").unwrap_or_default(),
                        open_amount: r.try_get::<String>("", "open_amount").unwrap_or_default(),
                        lifecycle: r.try_get::<String>("", "lifecycle").unwrap_or_default(),
                        promised_date: r
                            .try_get::<Option<String>>("", "promised_date")
                            .unwrap_or(None),
                        promise_note: r
                            .try_get::<Option<String>>("", "promise_note")
                            .unwrap_or(None),
                        event_seq: r.try_get::<i64>("", "event_seq").unwrap_or(-1),
                    }))
                })
            })
            .await;
            let item = match read {
                Ok((Some(item), _)) => item,
                Ok((None, _)) => return Err(invalid("the open item does not exist")),
                Err(e) => {
                    tracing::warn!(error = %e, "record promise tool facts read failed");
                    return Err(unavailable());
                }
            };
            // The same refusal the service makes later.
            if item.lifecycle != "OPEN" {
                return Err(invalid("the item is not open"));
            }
            if item.promised_date.as_deref() == Some(new_date.as_str())
                && item.promise_note.as_deref().filter(|n| !n.is_empty()) == new_note.as_deref()
            {
                return Err(invalid("that promise is already recorded on this invoice"));
            }
            let amount = money_of(&item.open_amount)?;
            let mut display = Map::new();
            display.insert("document_number".into(), json!(item.document_number));
            display.insert("party_name".into(), json!(item.party_name));
            if let Some(current) = &item.promised_date {
                display.insert("current_promise_date".into(), json!(current));
            }
            Ok(ToolFacts {
                amount: Some(amount),
                currency: Some(item.currency),
                extra: Map::new(),
                source: Some(Source {
                    kind: ITEM_SOURCE_KIND.to_string(),
                    id: item_id.to_string(),
                    version: Some(item.event_seq),
                }),
                display,
            })
        })
    }

    fn observe(&self, payload: &Value) -> Option<ObserveFn> {
        let id = payload.get("open_item_id")?.as_str()?.to_string();
        Some(observe_event_seq("ar_open_items", "open_item_id", id))
    }

    fn exec<'a>(
        &'a self,
        registry: &'a DbRegistry,
        ctx: &'a ResolvedExecutionContext,
        idempotency_key: &'a str,
        payload: &'a Value,
    ) -> BoxFut<'a, Result<Execution, CommandError>> {
        Box::pin(async move {
            let spec = promise_spec_from(payload)
                .ok_or_else(|| CommandError::forbidden("promise_payload_invalid"))?;
            receivables::promise(registry, ctx, idempotency_key, spec)
                .await
                .map_err(CommandError::from)
        })
    }

    fn readable(&self, payload: &Value, facts: &ToolFacts) -> ReadableChange {
        let number = display_str(facts, "document_number");
        let party = display_str(facts, "party_name").unwrap_or("a customer");
        let promised = payload.get("promised_date").and_then(Value::as_str);
        let invoice = number.unwrap_or("an invoice");
        let headline = match promised {
            Some(d) => format!("Record that {party} promised to pay {invoice} by {d}"),
            None => format!("Record that {party} promised to pay {invoice}"),
        };
        let mut readable = ReadableChange::new(
            headline,
            Accounts::None {
                reason: "No ledger entry is written; the invoice and its balance stay as they are."
                    .to_string(),
            },
            Tax::None {
                reason: "No tax changes.".to_string(),
            },
            undo_sentence(self.undo()),
        )
        .with_amount(facts.amount.clone(), facts.currency.clone());
        if let Some(d) = promised {
            readable = readable.with_change(Change {
                subject: invoice.to_string(),
                field: "Promised to pay by".to_string(),
                before: display_str(facts, "current_promise_date").map(str::to_string),
                after: Some(d.to_string()),
            });
        }
        if let Some(note) = payload.get("note").and_then(Value::as_str) {
            readable = readable.with_model_text("Note", note);
        }
        readable
    }
}

/// The domain spec for a normalised promise.
fn promise_spec_from(payload: &Value) -> Option<PromiseSpec> {
    Some(PromiseSpec {
        open_item_id: Uuid::parse_str(payload.get("open_item_id")?.as_str()?).ok()?,
        promised_date: AccountingDate::parse(payload.get("promised_date")?.as_str()?).ok()?,
        note: payload
            .get("note")
            .and_then(Value::as_str)
            .filter(|n| !n.is_empty())
            .map(str::to_string),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const BILL: &str = "0f8fad5b-d9cb-469f-a165-70867728950e";
    const CLAIM: &str = "6f9619ff-8b86-d011-b42d-00c04fc964ff";
    const ITEM: &str = "3f2504e0-4f89-41d3-9a0c-0305e82c3301";

    fn bill_args() -> Value {
        json!({"bill_id": BILL.to_ascii_uppercase(), "accounting_date": " 2026-11-30 "})
    }
    fn claim_args() -> Value {
        json!({"claim_id": CLAIM.to_ascii_uppercase(), "accounting_date": "2026-11-30"})
    }
    fn promise_args() -> Value {
        json!({
            "open_item_id": ITEM.to_ascii_uppercase(),
            "promised_date": "2026-12-15",
            "note": "  Priya at Acme promised payment after their month end  "
        })
    }

    fn with(mut args: Value, key: &str, value: Value) -> Value {
        args[key] = value;
        args
    }
    fn without(mut args: Value, key: &str) -> Value {
        args.as_object_mut().unwrap().remove(key);
        args
    }

    fn facts_with(display: Value, amount: &str) -> ToolFacts {
        ToolFacts {
            amount: Some(amount.into()),
            currency: Some("INR".into()),
            display: display.as_object().unwrap().clone(),
            ..ToolFacts::default()
        }
    }

    #[test]
    fn the_declarations_hold_the_batch_rules() {
        for tool in [
            &PAYABLES_SUBMIT_BILL as &dyn ReachTool,
            &EXPENSES_SUBMIT_CLAIM,
            &AR_RECORD_PROMISE,
        ] {
            assert_eq!(tool.review(), Review::Always, "{}", tool.name());
            assert_eq!(tool.undo(), Undo::CreationOnly, "{}", tool.name());
            assert!(tool.compensator().is_none(), "{}", tool.name());
            assert!(tool.amount_bearing(), "{}", tool.name());
            assert!(tool.description().len() <= 240, "{}", tool.name());
            assert_eq!(tool.schema()["additionalProperties"], false);
            assert_eq!(tool.schema()["type"], "object");
            assert!(!tool.groups().is_empty());
            assert!(!tool.groups().contains(&"payables"), "{}", tool.name());
            // Every property is a schema key the normaliser accepts, and the
            // required ones are among them.
            let props = tool.schema()["properties"].as_object().unwrap().clone();
            for req in tool.schema()["required"].as_array().unwrap() {
                assert!(props.contains_key(req.as_str().unwrap()));
            }
        }
        assert_eq!(PAYABLES_SUBMIT_BILL.name(), "payables.submit_bill");
        assert_eq!(EXPENSES_SUBMIT_CLAIM.name(), "expenses.submit_claim");
        assert_eq!(AR_RECORD_PROMISE.name(), "ar.record_promise");
        assert_eq!(PAYABLES_SUBMIT_BILL.op(), "payables.bill.submit");
        assert_eq!(EXPENSES_SUBMIT_CLAIM.op(), "expenses.claim.submit");
        assert_eq!(AR_RECORD_PROMISE.op(), "receivables.open_item.promise");
        assert_eq!(PAYABLES_SUBMIT_BILL.groups(), ["bills"]);
        assert_eq!(EXPENSES_SUBMIT_CLAIM.groups(), ["expenses"]);
        assert_eq!(AR_RECORD_PROMISE.groups(), ["receivables"]);
        assert_eq!(PAYABLES_SUBMIT_BILL.caps_all(), ["bill:draft"]);
        assert_eq!(EXPENSES_SUBMIT_CLAIM.caps_all(), ["bill:draft"]);
        assert_eq!(AR_RECORD_PROMISE.caps_all(), ["payment:record"]);
    }

    #[test]
    fn a_bill_is_canonicalised_and_normalises_to_itself() {
        let n = PAYABLES_SUBMIT_BILL.normalise(&bill_args()).unwrap();
        assert_eq!(n, json!({"bill_id": BILL, "accounting_date": "2026-11-30"}));
        assert_eq!(PAYABLES_SUBMIT_BILL.normalise(&n).unwrap(), n);
    }

    #[test]
    fn a_claim_is_canonicalised_and_normalises_to_itself() {
        let n = EXPENSES_SUBMIT_CLAIM.normalise(&claim_args()).unwrap();
        assert_eq!(
            n,
            json!({"claim_id": CLAIM, "accounting_date": "2026-11-30"})
        );
        assert_eq!(EXPENSES_SUBMIT_CLAIM.normalise(&n).unwrap(), n);
    }

    #[test]
    fn a_promise_is_canonicalised_and_normalises_to_itself() {
        let n = AR_RECORD_PROMISE.normalise(&promise_args()).unwrap();
        assert_eq!(n["open_item_id"], ITEM);
        assert_eq!(n["promised_date"], "2026-12-15");
        assert_eq!(
            n["note"],
            "Priya at Acme promised payment after their month end"
        );
        assert_eq!(AR_RECORD_PROMISE.normalise(&n).unwrap(), n);
        // A blank or missing note is left out and still a fixed point.
        for blank in [json!("   "), Value::Null] {
            let n = AR_RECORD_PROMISE
                .normalise(&with(promise_args(), "note", blank))
                .unwrap();
            assert!(n.get("note").is_none());
            assert_eq!(AR_RECORD_PROMISE.normalise(&n).unwrap(), n);
        }
        let n = AR_RECORD_PROMISE
            .normalise(&without(promise_args(), "note"))
            .unwrap();
        assert!(n.get("note").is_none());
        // The longest note is accepted.
        assert!(AR_RECORD_PROMISE
            .normalise(&with(promise_args(), "note", json!("n".repeat(255))))
            .is_ok());
    }

    #[test]
    fn fields_a_model_may_not_choose_are_refused() {
        let bad = [
            ("policy_set_name", json!("default")),
            ("policy_set", json!("lax")),
            ("approver", json!(CLAIM)),
            ("approval_id", json!(CLAIM)),
            ("status", json!("APPROVED")),
            ("amount", json!("10")),
            ("currency", json!("INR")),
            ("source_channel", json!("EMAIL")),
            ("idempotency_key", json!("k")),
            ("request_nonce", json!(2)),
            ("book_id", json!(CLAIM)),
            ("header_id", json!(CLAIM)),
            ("dispute_state", json!("NONE")),
        ];
        for (key, value) in bad {
            assert!(
                PAYABLES_SUBMIT_BILL
                    .normalise(&with(bill_args(), key, value.clone()))
                    .is_err(),
                "bill {key}"
            );
            assert!(
                EXPENSES_SUBMIT_CLAIM
                    .normalise(&with(claim_args(), key, value.clone()))
                    .is_err(),
                "claim {key}"
            );
            assert!(
                AR_RECORD_PROMISE
                    .normalise(&with(promise_args(), key, value))
                    .is_err(),
                "promise {key}"
            );
        }
    }

    #[test]
    fn bad_values_fail_inline_before_any_approval() {
        assert!(PAYABLES_SUBMIT_BILL.normalise(&json!("nope")).is_err());
        assert!(EXPENSES_SUBMIT_CLAIM.normalise(&json!([])).is_err());
        assert!(AR_RECORD_PROMISE.normalise(&Value::Null).is_err());
        // Every required field is required.
        for key in ["bill_id", "accounting_date"] {
            assert!(PAYABLES_SUBMIT_BILL
                .normalise(&without(bill_args(), key))
                .is_err());
        }
        for key in ["claim_id", "accounting_date"] {
            assert!(EXPENSES_SUBMIT_CLAIM
                .normalise(&without(claim_args(), key))
                .is_err());
        }
        for key in ["open_item_id", "promised_date"] {
            assert!(AR_RECORD_PROMISE
                .normalise(&without(promise_args(), key))
                .is_err());
        }
        // Ids.
        assert!(PAYABLES_SUBMIT_BILL
            .normalise(&with(bill_args(), "bill_id", json!("not-an-id")))
            .is_err());
        assert!(PAYABLES_SUBMIT_BILL
            .normalise(&with(bill_args(), "bill_id", json!(7)))
            .is_err());
        assert!(EXPENSES_SUBMIT_CLAIM
            .normalise(&with(claim_args(), "claim_id", json!("")))
            .is_err());
        assert!(AR_RECORD_PROMISE
            .normalise(&with(promise_args(), "open_item_id", json!(null)))
            .is_err());
        // Dates: strict, in range, text only (no floats or numbers).
        for bad in [
            "2026-13-01",
            "2026-02-30",
            "2026-1-5",
            "30/11/2026",
            "1999-12-31",
            "2101-01-01",
            "tomorrow",
            "",
            "2026-11-30T00:00:00Z",
        ] {
            assert!(
                PAYABLES_SUBMIT_BILL
                    .normalise(&with(bill_args(), "accounting_date", json!(bad)))
                    .is_err(),
                "{bad}"
            );
            assert!(
                EXPENSES_SUBMIT_CLAIM
                    .normalise(&with(claim_args(), "accounting_date", json!(bad)))
                    .is_err(),
                "{bad}"
            );
            assert!(
                AR_RECORD_PROMISE
                    .normalise(&with(promise_args(), "promised_date", json!(bad)))
                    .is_err(),
                "{bad}"
            );
        }
        for bad in [json!(20261130), json!(2026.1130), json!(true)] {
            assert!(PAYABLES_SUBMIT_BILL
                .normalise(&with(bill_args(), "accounting_date", bad.clone()))
                .is_err());
            assert!(EXPENSES_SUBMIT_CLAIM
                .normalise(&with(claim_args(), "accounting_date", bad.clone()))
                .is_err());
            assert!(AR_RECORD_PROMISE
                .normalise(&with(promise_args(), "promised_date", bad))
                .is_err());
        }
        // Notes: bounded, no control or invisible characters, text only.
        assert!(AR_RECORD_PROMISE
            .normalise(&with(promise_args(), "note", json!("n".repeat(256))))
            .is_err());
        assert!(AR_RECORD_PROMISE
            .normalise(&with(promise_args(), "note", json!("a\u{0007}b")))
            .is_err());
        assert!(AR_RECORD_PROMISE
            .normalise(&with(promise_args(), "note", json!("a\nb")))
            .is_err());
        assert!(AR_RECORD_PROMISE
            .normalise(&with(promise_args(), "note", json!("a\u{202E}b")))
            .is_err());
        assert!(AR_RECORD_PROMISE
            .normalise(&with(promise_args(), "note", json!(5)))
            .is_err());
    }

    #[test]
    fn the_specs_pin_everything_the_model_cannot_choose() {
        let b = PAYABLES_SUBMIT_BILL.normalise(&bill_args()).unwrap();
        let spec = bill_spec_from(&b).unwrap();
        assert_eq!(spec.bill_id, Uuid::parse_str(BILL).unwrap());
        assert_eq!(spec.accounting_date.to_db_string(), "2026-11-30");
        assert!(bill_spec_from(&json!({})).is_none());
        assert!(bill_spec_from(&json!({"bill_id": BILL})).is_none());

        let c = EXPENSES_SUBMIT_CLAIM.normalise(&claim_args()).unwrap();
        let spec = claim_spec_from(&c).unwrap();
        assert_eq!(spec.claim_id, Uuid::parse_str(CLAIM).unwrap());
        assert_eq!(spec.accounting_date.to_db_string(), "2026-11-30");
        assert_eq!(spec.policy_set_name, "default");
        // A payload that somehow carries a policy set does not change the pin.
        let sneaky = with(c.clone(), "policy_set_name", json!("lax"));
        assert_eq!(claim_spec_from(&sneaky).unwrap().policy_set_name, "default");
        assert!(claim_spec_from(&json!({})).is_none());

        let p = AR_RECORD_PROMISE.normalise(&promise_args()).unwrap();
        let spec = promise_spec_from(&p).unwrap();
        assert_eq!(spec.open_item_id, Uuid::parse_str(ITEM).unwrap());
        assert_eq!(spec.promised_date.to_db_string(), "2026-12-15");
        assert_eq!(
            spec.note.as_deref(),
            Some("Priya at Acme promised payment after their month end")
        );
        let bare = AR_RECORD_PROMISE
            .normalise(&without(promise_args(), "note"))
            .unwrap();
        assert!(promise_spec_from(&bare).unwrap().note.is_none());
        assert!(promise_spec_from(&json!({})).is_none());
    }

    #[test]
    fn a_record_that_cannot_be_submitted_is_refused_in_plain_words() {
        // Fresh and rejected records may be submitted, and a submitted one whose
        // approval ended may be asked again.
        assert!(submit_lifecycle_refusal("bill", "RECEIVED", "RECEIVED", false).is_none());
        assert!(submit_lifecycle_refusal("expense claim", "DRAFT", "DRAFT", false).is_none());
        assert!(submit_lifecycle_refusal("bill", "REJECTED", "RECEIVED", false).is_none());
        assert!(submit_lifecycle_refusal("bill", "SUBMITTED", "RECEIVED", false).is_none());
        // A live approval is not asked twice.
        let waiting = submit_lifecycle_refusal("bill", "SUBMITTED", "RECEIVED", true).unwrap();
        assert!(
            waiting.contains("already waiting for approval"),
            "{waiting}"
        );
        // Everything else is past the point of submitting.
        for state in ["APPROVED", "POSTED", "CANCELLED", "DUPLICATE", "VOIDED"] {
            let why = submit_lifecycle_refusal("expense claim", state, "DRAFT", false).unwrap();
            assert!(why.contains(&state.to_lowercase()), "{why}");
            assert!(!why.contains(state), "{why}");
        }
    }

    #[test]
    fn the_bill_approver_reads_the_vendor_and_number_without_any_id() {
        let n = PAYABLES_SUBMIT_BILL.normalise(&bill_args()).unwrap();
        let facts = facts_with(
            json!({
                "vendor_name": "Acme Traders",
                "vendor_reference": "INV-1042",
                "total": "11800.0000",
                "status": "Received"
            }),
            "11800.0000",
        );
        let readable = PAYABLES_SUBMIT_BILL.readable(&n, &facts);
        assert_eq!(
            readable.headline,
            "Submit bill INV-1042 from Acme Traders for approval"
        );
        assert_eq!(readable.amount.as_deref(), Some("11800.0000"));
        assert_eq!(readable.currency.as_deref(), Some("INR"));
        let text = serde_json::to_string(&readable).unwrap();
        for expected in [
            "Acme Traders",
            "INV-1042",
            "2026-11-30",
            "Received",
            "nothing is posted or paid",
        ] {
            assert!(text.contains(expected), "{expected}: {text}");
        }
        assert!(!text.contains(BILL), "an id leaked: {text}");
        assert!(!text.contains("bill_id"), "a payload key leaked: {text}");
        let bare = PAYABLES_SUBMIT_BILL.readable(&n, &ToolFacts::default());
        assert!(bare.headline.contains("an unknown vendor"));
        let empty = PAYABLES_SUBMIT_BILL.readable(&json!({}), &ToolFacts::default());
        assert!(!empty.headline.trim().is_empty());
    }

    #[test]
    fn the_claim_approver_reads_the_claimant_and_reference_without_any_id() {
        let n = EXPENSES_SUBMIT_CLAIM.normalise(&claim_args()).unwrap();
        let facts = facts_with(
            json!({
                "employee_name": "Priya Nair",
                "claim_reference": "EXP-2026-14",
                "total": "1650.5000",
                "line_count": 2,
                "status": "Draft"
            }),
            "1650.5000",
        );
        let readable = EXPENSES_SUBMIT_CLAIM.readable(&n, &facts);
        assert_eq!(
            readable.headline,
            "Submit expense claim EXP-2026-14 from Priya Nair for approval"
        );
        assert_eq!(readable.amount.as_deref(), Some("1650.5000"));
        let text = serde_json::to_string(&readable).unwrap();
        for expected in [
            "Priya Nair",
            "EXP-2026-14",
            "2 lines",
            "2026-11-30",
            "default policy",
            "nothing is posted or paid",
        ] {
            assert!(text.contains(expected), "{expected}: {text}");
        }
        assert!(!text.contains(CLAIM), "an id leaked: {text}");
        assert!(!text.contains("claim_id"), "a payload key leaked: {text}");
        let bare = EXPENSES_SUBMIT_CLAIM.readable(&n, &ToolFacts::default());
        assert!(bare.headline.contains("an employee"));
        let empty = EXPENSES_SUBMIT_CLAIM.readable(&json!({}), &ToolFacts::default());
        assert!(!empty.headline.trim().is_empty());
    }

    #[test]
    fn the_promise_approver_reads_the_customer_invoice_and_date_without_any_id() {
        let n = AR_RECORD_PROMISE.normalise(&promise_args()).unwrap();
        let facts = facts_with(
            json!({
                "document_number": "INV-2026-0042",
                "party_name": "Acme Traders",
                "current_promise_date": "2026-12-01"
            }),
            "11800.0000",
        );
        let readable = AR_RECORD_PROMISE.readable(&n, &facts);
        assert_eq!(
            readable.headline,
            "Record that Acme Traders promised to pay INV-2026-0042 by 2026-12-15"
        );
        assert_eq!(readable.amount.as_deref(), Some("11800.0000"));
        let text = serde_json::to_string(&readable).unwrap();
        for expected in [
            "Acme Traders",
            "INV-2026-0042",
            "2026-12-01",
            "2026-12-15",
            "Priya at Acme",
        ] {
            assert!(text.contains(expected), "{expected}: {text}");
        }
        assert!(!text.contains(ITEM), "an id leaked: {text}");
        assert!(
            !text.contains("open_item_id"),
            "a payload key leaked: {text}"
        );
        assert!(
            !text.contains("promised_date"),
            "a payload key leaked: {text}"
        );
        // Without a note there is no model text; without facts it still reads.
        let no_note = AR_RECORD_PROMISE
            .normalise(&without(promise_args(), "note"))
            .unwrap();
        assert!(AR_RECORD_PROMISE
            .readable(&no_note, &facts)
            .model_text
            .is_empty());
        let bare = AR_RECORD_PROMISE.readable(&n, &ToolFacts::default());
        assert!(bare.headline.contains("a customer"));
        assert!(bare.headline.contains("an invoice"));
        let empty = AR_RECORD_PROMISE.readable(&json!({}), &ToolFacts::default());
        assert!(!empty.headline.trim().is_empty());
    }

    #[test]
    fn observe_binds_only_a_readable_payload() {
        assert!(PAYABLES_SUBMIT_BILL.observe(&json!({})).is_none());
        assert!(PAYABLES_SUBMIT_BILL
            .observe(&json!({"bill_id": BILL}))
            .is_some());
        assert!(EXPENSES_SUBMIT_CLAIM
            .observe(&json!({"claim_id": CLAIM}))
            .is_some());
        assert!(AR_RECORD_PROMISE
            .observe(&json!({"open_item_id": ITEM}))
            .is_some());
        assert!(AR_RECORD_PROMISE
            .observe(&json!({"open_item_id": 4}))
            .is_none());
    }
}
