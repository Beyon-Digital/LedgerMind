//! `recon.find_matches`, `close.check_readiness` and `payables.hold_payment`:
//! three review-flow tools over `recon.candidates.generate`,
//! `close.readiness.evaluate` and `payables.open_item.hold`. None posts to the
//! ledger or moves money, and all three are `Review::Always`, so a person's click
//! is needed whatever the workspace policy says.
//!
//! Reconciliation. The model names an OPEN reconciliation session. The engine
//! policy (id, version, tolerance, date window, search bounds, enabled rules) is
//! pinned here, the same conservative default the reconciliation screen uses;
//! the model cannot widen a search or loosen a tolerance. The write saves only
//! PROPOSED matches and attaches in-window lines to the session; confirming and
//! committing a match stay a person's, and commit revalidates under the pinned
//! policy. The approval is bound to the session's version.
//!
//! Close readiness. The model names an OPEN close run (read from the app; this
//! tool never opens one). The operation records an append-only readiness
//! snapshot and changes no period or ledger state. The approval is bound to the
//! run's version; the domain's own `expected_version` is the run's live version,
//! read in `exec` after the approval already proved it unchanged.
//!
//! Payment hold. The model names an open supplier payable and may give a reason.
//! The hold only blocks payment and raises a payables work item. Releasing a hold
//! relaxes a control, so `payables.open_item.release_hold` stays a person's
//! command and is not a compensator here. The approval is bound to the payable's
//! version and reads its exact open amount.

use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DbBackend, Statement};
use serde_json::{json, Map, Value};
use uuid::Uuid;

use super::super::tool::{BoxFut, ReachError, ReachTool, Review, Source, ToolFacts, Undo};
use super::common;
use crate::db::DbRegistry;
use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::close::service as close_service;
use crate::finance::close::types::command as close_command;
use crate::finance::commands::error::CommandError;
use crate::finance::commands::uow::Execution;
use crate::finance::copilot::act_gate::ObserveFn;
use crate::finance::copilot::grounding::resolver::read_tx;
use crate::finance::copilot::readable::{Accounts, Change, ReadableChange, Tax};
use crate::finance::payables::service::{self as payables, OP_HOLD};
use crate::finance::payables::types::HoldSpec;
use crate::finance::reconciliation::engine::{MatchRule, TolerancePolicy};
use crate::finance::reconciliation::service::generate_candidates_command;
use crate::finance::reconciliation::service::types::{command as recon_command, GenerateSpec};
use crate::finance::workflow::types::ObservedFacts;
use crate::render::format_money;

const MAX_REASON: usize = 255;
/// Used when the model gives no reason: the service refuses an empty one, and
/// what a person reads is what is stored.
const DEFAULT_HOLD_REASON: &str = "Held by Copilot for payment review";

const SESSION_KIND: &str = "RECON_SESSION";
const RUN_KIND: &str = "CLOSE_RUN";
const PAYABLE_KIND: &str = "AP_OPEN_ITEM";

fn unavailable() -> ReachError {
    ReachError::Dependency("temporarily unavailable".into())
}

fn text_of(display: &Map<String, Value>, key: &str) -> Option<String> {
    display
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// `2026-11-01` as `01 Nov 2026`; the raw text when it does not parse.
fn friendly_date(raw: &str) -> String {
    chrono::NaiveDate::parse_from_str(raw.trim(), "%Y-%m-%d")
        .map(|d| d.format("%d %b %Y").to_string())
        .unwrap_or_else(|_| raw.trim().to_string())
}

// ===========================================================================
// recon.find_matches
// ===========================================================================

pub struct ReconFindMatchesTool;

pub static RECON_FIND_MATCHES: ReconFindMatchesTool = ReconFindMatchesTool;

impl ReachTool for ReconFindMatchesTool {
    fn name(&self) -> &'static str {
        "recon.find_matches"
    }
    fn op(&self) -> &'static str {
        recon_command::CANDIDATES_GENERATE
    }
    fn caps_all(&self) -> &'static [&'static str] {
        &["bank:match"]
    }
    fn review(&self) -> Review {
        Review::Always
    }
    fn amount_bearing(&self) -> bool {
        false
    }
    fn undo(&self) -> Undo {
        Undo::CreationOnly
    }
    fn compensator(&self) -> Option<&'static str> {
        None
    }
    fn groups(&self) -> &'static [&'static str] {
        &["banking"]
    }
    fn description(&self) -> &'static str {
        "Propose matches between the bank lines of an open reconciliation session and open bills, invoices and payments. Only proposals are saved; a person confirms each one. Nothing is posted."
    }
    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "session_id": {"type": "string", "description": "The open reconciliation session's id (read it from the app first)."}
            },
            "required": ["session_id"],
            "additionalProperties": false
        })
    }

    fn normalise(&self, raw: &Value) -> Result<Value, ReachError> {
        let o = common::object(raw, "the arguments")?;
        common::only_keys(o, &["session_id"], "the arguments")?;
        let id = common::uuid(o, "session_id")?;
        Ok(json!({"session_id": id.to_string()}))
    }

    fn facts<'a>(
        &'a self,
        registry: &'a DbRegistry,
        ctx: &'a ResolvedExecutionContext,
        payload: &'a Value,
    ) -> BoxFut<'a, Result<ToolFacts, ReachError>> {
        Box::pin(async move {
            let entity = ctx.entity_id();
            let id = payload["session_id"]
                .as_str()
                .unwrap_or_default()
                .to_string();
            let id_for_read = id.clone();
            let read = read_tx(registry, ctx, move |tx| {
                Box::pin(async move {
                    let row = tx
                        .query_one(Statement::from_sql_and_values(
                            DbBackend::Postgres,
                            "SELECT s.status, s.row_version, \
                                    s.window_start::text AS window_start, \
                                    s.window_end::text AS window_end, \
                                    a.display_name \
                             FROM recon_sessions s \
                             JOIN bank_accounts a ON a.bank_account_id = s.bank_account_id \
                             WHERE s.session_id = $1::uuid AND s.entity_id = $2::uuid",
                            vec![id_for_read.into(), entity.to_string().into()],
                        ))
                        .await?;
                    Ok(row.map(|r| {
                        (
                            r.try_get::<String>("", "status").unwrap_or_default(),
                            r.try_get::<i64>("", "row_version").unwrap_or(-1),
                            r.try_get::<String>("", "window_start").unwrap_or_default(),
                            r.try_get::<String>("", "window_end").unwrap_or_default(),
                            r.try_get::<String>("", "display_name").unwrap_or_default(),
                        )
                    }))
                })
            })
            .await;
            let row = match read {
                Ok((row, _)) => row,
                Err(e) => {
                    tracing::warn!(error = %e, "recon.find_matches facts read failed");
                    return Err(unavailable());
                }
            };
            let Some((status, version, start, end, account)) = row else {
                return Err(ReachError::Invalid(
                    "the reconciliation session does not exist".into(),
                ));
            };
            if status != "OPEN" {
                return Err(ReachError::Invalid(
                    "the reconciliation session is not open".into(),
                ));
            }
            let mut display = Map::new();
            display.insert("account".into(), json!(account));
            display.insert(
                "window".into(),
                json!(format!(
                    "{} to {}",
                    friendly_date(&start),
                    friendly_date(&end)
                )),
            );
            Ok(ToolFacts {
                amount: None,
                currency: None,
                extra: Map::new(),
                source: Some(Source {
                    kind: SESSION_KIND.to_string(),
                    id,
                    version: Some(version),
                }),
                display,
            })
        })
    }

    fn observe(&self, payload: &Value) -> Option<ObserveFn> {
        let id = payload.get("session_id")?.as_str()?.to_string();
        Some(std::sync::Arc::new(move |tx| {
            let id = id.clone();
            Box::pin(async move {
                // Read under a row lock in the write's own transaction, so the
                // version the approval binds is the one the handler acts on.
                let row = tx
                    .query_one(Statement::from_sql_and_values(
                        DbBackend::Postgres,
                        "SELECT row_version FROM recon_sessions \
                         WHERE session_id = $1::uuid FOR UPDATE",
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

    fn exec<'a>(
        &'a self,
        registry: &'a DbRegistry,
        ctx: &'a ResolvedExecutionContext,
        idempotency_key: &'a str,
        payload: &'a Value,
    ) -> BoxFut<'a, Result<Execution, CommandError>> {
        Box::pin(async move {
            let spec = recon_spec_from(payload)
                .ok_or_else(|| CommandError::forbidden("reconciliation_arguments_invalid"))?;
            generate_candidates_command(registry, ctx, idempotency_key, spec)
                .await
                .map_err(CommandError::from)
        })
    }

    fn readable(&self, _payload: &Value, facts: &ToolFacts) -> ReadableChange {
        let account = text_of(&facts.display, "account");
        let window = text_of(&facts.display, "window");
        let headline = match (&account, &window) {
            (Some(a), Some(w)) => format!("Find matches for the {a} reconciliation ({w})"),
            (Some(a), None) => format!("Find matches for the {a} reconciliation"),
            _ => "Find matches for a bank reconciliation".to_string(),
        };
        ReadableChange::new(
            headline,
            Accounts::None {
                reason: "No ledger entry is written; matches are only proposed.".to_string(),
            },
            Tax::None {
                reason: "No tax changes.".to_string(),
            },
            "Only match proposals are added. A person can reject any of them; nothing is posted until a person confirms and commits a match.",
        )
        .with_change(Change {
            subject: account.unwrap_or_else(|| "Bank reconciliation".to_string()),
            field: "Proposed matches".to_string(),
            before: None,
            after: Some("Added for the lines still waiting to be matched".to_string()),
        })
    }
}

/// The engine policy a model may not choose: the reconciliation screen's
/// conservative default (exact amounts, a 7 day window, bounded search).
fn pinned_policy() -> Option<TolerancePolicy> {
    let rules = [
        MatchRule::OneToOne,
        MatchRule::PartialOneToOne,
        MatchRule::OneToMany,
        MatchRule::ManyToOne,
    ]
    .into_iter()
    .collect();
    TolerancePolicy::new(
        "bank.recon",
        "v1",
        Decimal::ZERO,
        7,
        64,
        8,
        8,
        100_000,
        rules,
    )
    .ok()
}

/// The domain spec for a normalised payload. Everything a model may not choose
/// is fixed here.
fn recon_spec_from(payload: &Value) -> Option<GenerateSpec> {
    Some(GenerateSpec {
        session_id: Uuid::parse_str(payload["session_id"].as_str()?).ok()?,
        policy: pinned_policy()?,
    })
}

// ===========================================================================
// close.check_readiness
// ===========================================================================

pub struct CloseCheckReadinessTool;

pub static CLOSE_CHECK_READINESS: CloseCheckReadinessTool = CloseCheckReadinessTool;

impl ReachTool for CloseCheckReadinessTool {
    fn name(&self) -> &'static str {
        "close.check_readiness"
    }
    fn op(&self) -> &'static str {
        close_command::READINESS_EVALUATE
    }
    fn caps_all(&self) -> &'static [&'static str] {
        &["period:close"]
    }
    fn review(&self) -> Review {
        Review::Always
    }
    fn amount_bearing(&self) -> bool {
        false
    }
    fn undo(&self) -> Undo {
        Undo::CreationOnly
    }
    fn compensator(&self) -> Option<&'static str> {
        None
    }
    fn groups(&self) -> &'static [&'static str] {
        &["close"]
    }
    fn description(&self) -> &'static str {
        "Check whether a period is ready to close by running an open close run's readiness checks and recording the result. Nothing is closed or posted. Needs the open close run's id from the app."
    }
    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "run_id": {"type": "string", "description": "The open close run's id (read it from the app first; this tool never opens a run)."}
            },
            "required": ["run_id"],
            "additionalProperties": false
        })
    }

    fn normalise(&self, raw: &Value) -> Result<Value, ReachError> {
        let o = common::object(raw, "the arguments")?;
        common::only_keys(o, &["run_id"], "the arguments")?;
        let id = common::uuid(o, "run_id")?;
        Ok(json!({"run_id": id.to_string()}))
    }

    fn facts<'a>(
        &'a self,
        registry: &'a DbRegistry,
        ctx: &'a ResolvedExecutionContext,
        payload: &'a Value,
    ) -> BoxFut<'a, Result<ToolFacts, ReachError>> {
        Box::pin(async move {
            let entity = ctx.entity_id();
            let id = payload["run_id"].as_str().unwrap_or_default().to_string();
            let id_for_read = id.clone();
            let read = read_tx(registry, ctx, move |tx| {
                Box::pin(async move {
                    let row = tx
                        .query_one(Statement::from_sql_and_values(
                            DbBackend::Postgres,
                            "SELECT r.status, r.row_version, p.name AS period_name, \
                                    d.name AS definition_name, \
                                    (SELECT COUNT(*) FROM close_definition_checks c \
                                      WHERE c.definition_id = r.definition_id \
                                        AND c.definition_version = r.definition_version) AS checks \
                             FROM close_runs r \
                             JOIN fiscal_periods p ON p.id = r.fiscal_period_id \
                             JOIN close_definitions d ON d.definition_id = r.definition_id \
                             WHERE r.run_id = $1::uuid AND r.entity_id = $2::uuid",
                            vec![id_for_read.into(), entity.to_string().into()],
                        ))
                        .await?;
                    Ok(row.map(|r| {
                        (
                            r.try_get::<String>("", "status").unwrap_or_default(),
                            r.try_get::<i64>("", "row_version").unwrap_or(-1),
                            r.try_get::<String>("", "period_name").unwrap_or_default(),
                            r.try_get::<String>("", "definition_name")
                                .unwrap_or_default(),
                            r.try_get::<i64>("", "checks").unwrap_or(0),
                        )
                    }))
                })
            })
            .await;
            let row = match read {
                Ok((row, _)) => row,
                Err(e) => {
                    tracing::warn!(error = %e, "close.check_readiness facts read failed");
                    return Err(unavailable());
                }
            };
            let Some((status, version, period, definition, checks)) = row else {
                return Err(ReachError::Invalid("the close run does not exist".into()));
            };
            if status != "OPEN" {
                return Err(ReachError::Invalid("the close run is not open".into()));
            }
            if checks == 0 {
                return Err(ReachError::Invalid(
                    "the close run's checklist has no checks to run".into(),
                ));
            }
            let mut display = Map::new();
            display.insert("period".into(), json!(period));
            display.insert("checklist".into(), json!(definition));
            Ok(ToolFacts {
                amount: None,
                currency: None,
                extra: Map::new(),
                source: Some(Source {
                    kind: RUN_KIND.to_string(),
                    id,
                    version: Some(version),
                }),
                display,
            })
        })
    }

    fn observe(&self, payload: &Value) -> Option<ObserveFn> {
        let id = payload.get("run_id")?.as_str()?.to_string();
        Some(std::sync::Arc::new(move |tx| {
            let id = id.clone();
            Box::pin(async move {
                let row = tx
                    .query_one(Statement::from_sql_and_values(
                        DbBackend::Postgres,
                        "SELECT row_version FROM close_runs \
                         WHERE run_id = $1::uuid FOR UPDATE",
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

    fn exec<'a>(
        &'a self,
        registry: &'a DbRegistry,
        ctx: &'a ResolvedExecutionContext,
        idempotency_key: &'a str,
        payload: &'a Value,
    ) -> BoxFut<'a, Result<Execution, CommandError>> {
        Box::pin(async move {
            let run_id = run_id_from(payload)
                .ok_or_else(|| CommandError::forbidden("close_run_id_invalid"))?;
            // The domain wants the run's version. The approval already proved the
            // run unchanged since the person looked (`observe`); the service
            // re-checks this value under its own lock, so a move after this read
            // fails closed as a version conflict.
            let entity = ctx.entity_id();
            let read = read_tx(registry, ctx, move |tx| {
                Box::pin(async move {
                    let row = tx
                        .query_one(Statement::from_sql_and_values(
                            DbBackend::Postgres,
                            "SELECT row_version FROM close_runs \
                             WHERE run_id = $1::uuid AND entity_id = $2::uuid",
                            vec![run_id.to_string().into(), entity.to_string().into()],
                        ))
                        .await?;
                    Ok(row.and_then(|r| r.try_get::<i64>("", "row_version").ok()))
                })
            })
            .await;
            let version = match read {
                Ok((Some(v), _)) => v,
                Ok((None, _)) => return Err(CommandError::not_found("close_runs", run_id)),
                Err(e) => {
                    tracing::warn!(error = %e, "close.check_readiness version read failed");
                    return Err(CommandError::dependency("close_run_unavailable"));
                }
            };
            close_service::readiness_evaluate(registry, ctx, idempotency_key, run_id, version)
                .await
                .map_err(CommandError::from)
        })
    }

    fn readable(&self, _payload: &Value, facts: &ToolFacts) -> ReadableChange {
        let period = text_of(&facts.display, "period");
        let headline = match &period {
            Some(p) => format!("Check whether {p} is ready to close"),
            None => "Check whether a period is ready to close".to_string(),
        };
        let after = match text_of(&facts.display, "checklist") {
            Some(list) => format!("A new result is recorded against the {list} checklist"),
            None => "A new result is recorded".to_string(),
        };
        ReadableChange::new(
            headline,
            Accounts::None {
                reason: "No ledger entry is written and the period stays as it is.".to_string(),
            },
            Tax::None {
                reason: "No tax changes.".to_string(),
            },
            "Nothing is closed or changed. The result is only a record; checking again replaces it.",
        )
        .with_change(Change {
            subject: period.unwrap_or_else(|| "Period close".to_string()),
            field: "Readiness result".to_string(),
            before: None,
            after: Some(after),
        })
    }
}

fn run_id_from(payload: &Value) -> Option<Uuid> {
    Uuid::parse_str(payload["run_id"].as_str()?).ok()
}

// ===========================================================================
// payables.hold_payment
// ===========================================================================

pub struct PayablesHoldPaymentTool;

pub static PAYABLES_HOLD_PAYMENT: PayablesHoldPaymentTool = PayablesHoldPaymentTool;

impl ReachTool for PayablesHoldPaymentTool {
    fn name(&self) -> &'static str {
        "payables.hold_payment"
    }
    fn op(&self) -> &'static str {
        OP_HOLD
    }
    fn caps_all(&self) -> &'static [&'static str] {
        &["payment:prepare"]
    }
    fn review(&self) -> Review {
        Review::Always
    }
    fn undo(&self) -> Undo {
        Undo::CreationOnly
    }
    fn compensator(&self) -> Option<&'static str> {
        None
    }
    fn groups(&self) -> &'static [&'static str] {
        &["bills"]
    }
    fn description(&self) -> &'static str {
        "Put a payment hold on an open supplier bill so it cannot be paid yet, with an optional reason. Nothing is posted; it raises a review item. Only a person can release the hold."
    }
    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "open_item_id": {"type": "string", "description": "The open payable's id (look it up first)."},
                "reason": {"type": "string", "maxLength": MAX_REASON}
            },
            "required": ["open_item_id"],
            "additionalProperties": false
        })
    }

    fn normalise(&self, raw: &Value) -> Result<Value, ReachError> {
        let o = common::object(raw, "the arguments")?;
        common::only_keys(o, &["open_item_id", "reason"], "the arguments")?;
        let id = common::uuid(o, "open_item_id")?;
        let reason = common::text(o, "reason", MAX_REASON, false)?
            .filter(|r| !r.is_empty())
            .unwrap_or_else(|| DEFAULT_HOLD_REASON.to_string());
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
                            "SELECT i.document_number, i.currency, i.open_amount::text AS open_amount, \
                                    i.lifecycle, i.hold_state, i.event_seq, p.display_name \
                             FROM ap_open_items i \
                             JOIN parties p ON p.party_id = i.party_id \
                             WHERE i.open_item_id = $1::uuid AND i.entity_id = $2::uuid",
                            vec![id_for_read.into(), entity.to_string().into()],
                        ))
                        .await?;
                    Ok(row.map(|r| {
                        (
                            r.try_get::<String>("", "document_number").unwrap_or_default(),
                            r.try_get::<String>("", "currency").unwrap_or_default(),
                            r.try_get::<String>("", "open_amount").unwrap_or_default(),
                            r.try_get::<String>("", "lifecycle").unwrap_or_default(),
                            r.try_get::<String>("", "hold_state").unwrap_or_default(),
                            r.try_get::<i64>("", "event_seq").unwrap_or(-1),
                            r.try_get::<String>("", "display_name").unwrap_or_default(),
                        )
                    }))
                })
            })
            .await;
            let row = match read {
                Ok((row, _)) => row,
                Err(e) => {
                    tracing::warn!(error = %e, "payables.hold_payment facts read failed");
                    return Err(unavailable());
                }
            };
            let Some((number, currency, open_amount, lifecycle, hold_state, seq, vendor)) = row
            else {
                return Err(ReachError::Invalid("the payable does not exist".into()));
            };
            if lifecycle != "OPEN" {
                return Err(ReachError::Invalid("the payable is not open".into()));
            }
            if hold_state == "ON_HOLD" {
                return Err(ReachError::Invalid("the payable is already on hold".into()));
            }
            let amount = Decimal::from_str_exact(&open_amount)
                .map(|d| format_money(&d))
                .map_err(|_| unavailable())?;
            let mut display = Map::new();
            display.insert("document_number".into(), json!(number));
            display.insert("vendor".into(), json!(vendor));
            Ok(ToolFacts {
                amount: Some(amount),
                currency: Some(currency),
                extra: Map::new(),
                source: Some(Source {
                    kind: PAYABLE_KIND.to_string(),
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
                let row = tx
                    .query_one(Statement::from_sql_and_values(
                        DbBackend::Postgres,
                        "SELECT event_seq FROM ap_open_items \
                         WHERE open_item_id = $1::uuid FOR UPDATE",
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
            let spec = hold_spec_from(payload)
                .ok_or_else(|| CommandError::forbidden("hold_arguments_invalid"))?;
            payables::hold(registry, ctx, idempotency_key, spec)
                .await
                .map_err(CommandError::from)
        })
    }

    fn readable(&self, payload: &Value, facts: &ToolFacts) -> ReadableChange {
        let number = text_of(&facts.display, "document_number");
        let vendor = text_of(&facts.display, "vendor");
        let headline = match (&number, &vendor) {
            (Some(n), Some(v)) => format!("Hold payment on bill {n} from {v}"),
            (Some(n), None) => format!("Hold payment on bill {n}"),
            (None, Some(v)) => format!("Hold payment on a bill from {v}"),
            (None, None) => "Hold payment on a supplier bill".to_string(),
        };
        ReadableChange::new(
            headline,
            Accounts::None {
                reason: "No ledger entry is written; the bill stays as it is.".to_string(),
            },
            Tax::None {
                reason: "No tax changes.".to_string(),
            },
            "Only a person can release the hold, from the bill; until then the bill cannot be paid.",
        )
        .with_amount(facts.amount.clone(), facts.currency.clone())
        .with_change(Change {
            subject: number.unwrap_or_else(|| "Supplier bill".to_string()),
            field: "Payment".to_string(),
            before: Some("Can be paid".to_string()),
            after: Some("On hold".to_string()),
        })
        .with_model_text("Reason", payload["reason"].as_str().unwrap_or_default())
    }
}

/// The domain spec for a normalised payload. The due date is not the model's.
fn hold_spec_from(payload: &Value) -> Option<HoldSpec> {
    let reason = payload["reason"].as_str()?.trim().to_string();
    if reason.is_empty() {
        return None;
    }
    Some(HoldSpec {
        open_item_id: Uuid::parse_str(payload["open_item_id"].as_str()?).ok()?,
        reason,
        due_at: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "6F9619FF-8B86-D011-B42D-00C04FC964FF";
    const ID_LOWER: &str = "6f9619ff-8b86-d011-b42d-00c04fc964ff";

    fn all() -> [&'static dyn ReachTool; 3] {
        [
            &RECON_FIND_MATCHES,
            &CLOSE_CHECK_READINESS,
            &PAYABLES_HOLD_PAYMENT,
        ]
    }

    fn id_key(tool: &dyn ReachTool) -> &'static str {
        match tool.name() {
            "recon.find_matches" => "session_id",
            "close.check_readiness" => "run_id",
            _ => "open_item_id",
        }
    }

    fn args_for(tool: &dyn ReachTool, id: &str) -> Value {
        let mut o = Map::new();
        o.insert(id_key(tool).to_string(), json!(id));
        Value::Object(o)
    }

    #[test]
    fn declarations_are_review_always_creation_only_and_closed() {
        for tool in all() {
            assert_eq!(tool.review(), Review::Always, "{}", tool.name());
            assert_eq!(tool.undo(), Undo::CreationOnly, "{}", tool.name());
            assert!(tool.compensator().is_none(), "{}", tool.name());
            assert!(tool.description().len() <= 240, "{}", tool.name());
            let schema = tool.schema();
            assert_eq!(schema["type"], "object");
            assert_eq!(schema["additionalProperties"], false);
            assert!(
                tool.observe(&tool.normalise(&args_for(tool, ID)).unwrap())
                    .is_some(),
                "{} must observe its bound version",
                tool.name()
            );
            assert!(tool.name().contains('.'), "{}", tool.name());
        }
        assert_eq!(RECON_FIND_MATCHES.groups(), ["banking"]);
        assert_eq!(CLOSE_CHECK_READINESS.groups(), ["close"]);
        assert_eq!(PAYABLES_HOLD_PAYMENT.groups(), ["bills"]);
        assert!(!RECON_FIND_MATCHES.amount_bearing());
        assert!(!CLOSE_CHECK_READINESS.amount_bearing());
        assert!(PAYABLES_HOLD_PAYMENT.amount_bearing());
        assert_eq!(RECON_FIND_MATCHES.op(), "recon.candidates.generate");
        assert_eq!(CLOSE_CHECK_READINESS.op(), "close.readiness.evaluate");
        assert_eq!(PAYABLES_HOLD_PAYMENT.op(), "payables.open_item.hold");
    }

    #[test]
    fn the_schemas_expose_only_what_a_person_would_choose() {
        let keys = |tool: &dyn ReachTool| -> Vec<String> {
            tool.schema()["properties"]
                .as_object()
                .unwrap()
                .keys()
                .cloned()
                .collect()
        };
        assert_eq!(keys(&RECON_FIND_MATCHES), ["session_id"]);
        assert_eq!(keys(&CLOSE_CHECK_READINESS), ["run_id"]);
        let mut hold = keys(&PAYABLES_HOLD_PAYMENT);
        hold.sort();
        assert_eq!(hold, ["open_item_id", "reason"]);
        assert_eq!(
            PAYABLES_HOLD_PAYMENT.schema()["properties"]["reason"]["maxLength"],
            255
        );
    }

    #[test]
    fn ids_are_canonicalised_and_payloads_normalise_to_themselves() {
        for tool in all() {
            let n = tool.normalise(&args_for(tool, &format!(" {ID} "))).unwrap();
            assert_eq!(n[id_key(tool)], ID_LOWER, "{}", tool.name());
            assert_eq!(tool.normalise(&n).unwrap(), n, "{}", tool.name());
        }
        assert_eq!(
            RECON_FIND_MATCHES
                .normalise(&json!({"session_id": ID}))
                .unwrap(),
            json!({"session_id": ID_LOWER})
        );
    }

    #[test]
    fn every_model_supplied_system_key_is_refused() {
        for tool in all() {
            for key in [
                "policy",
                "policy_id",
                "amount_tolerance",
                "date_window_days",
                "window_size",
                "enabled_rules",
                "expected_version",
                "status",
                "due_at",
                "account_id",
                "entity_id",
                "idempotency_key",
                "hold_state",
            ] {
                let mut args = args_for(tool, ID);
                args[key] = json!("x");
                assert!(tool.normalise(&args).is_err(), "{} took {key}", tool.name());
            }
        }
    }

    #[test]
    fn bad_arguments_fail_inline() {
        for tool in all() {
            let key = id_key(tool);
            let with = |v: Value| {
                let mut o = Map::new();
                o.insert(key.to_string(), v);
                Value::Object(o)
            };
            for args in [
                json!("nope"),
                json!([]),
                json!({}),
                with(json!("not-an-id")),
                with(json!(7)),
                with(json!(1.5)),
                with(Value::Null),
            ] {
                assert!(tool.normalise(&args).is_err(), "{} {args}", tool.name());
            }
        }
    }

    #[test]
    fn the_hold_reason_is_bounded_trimmed_and_never_empty() {
        let n = PAYABLES_HOLD_PAYMENT
            .normalise(&json!({"open_item_id": ID, "reason": "  duplicate of INV-9  "}))
            .unwrap();
        assert_eq!(n["reason"], "duplicate of INV-9");
        assert_eq!(PAYABLES_HOLD_PAYMENT.normalise(&n).unwrap(), n);

        for args in [
            json!({"open_item_id": ID}),
            json!({"open_item_id": ID, "reason": "   "}),
            json!({"open_item_id": ID, "reason": null}),
        ] {
            let n = PAYABLES_HOLD_PAYMENT.normalise(&args).unwrap();
            assert_eq!(n["reason"], DEFAULT_HOLD_REASON, "{args}");
            assert_eq!(PAYABLES_HOLD_PAYMENT.normalise(&n).unwrap(), n);
        }
        assert!(DEFAULT_HOLD_REASON.chars().count() <= MAX_REASON);

        let exactly = "x".repeat(255);
        assert!(PAYABLES_HOLD_PAYMENT
            .normalise(&json!({"open_item_id": ID, "reason": exactly}))
            .is_ok());
        for bad in [
            json!({"open_item_id": ID, "reason": "x".repeat(256)}),
            json!({"open_item_id": ID, "reason": "line\nbreak"}),
            json!({"open_item_id": ID, "reason": "a\u{202E}b"}),
            json!({"open_item_id": ID, "reason": 5}),
        ] {
            assert!(PAYABLES_HOLD_PAYMENT.normalise(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_reconciliation_policy_is_pinned_inside_the_engine_bounds() {
        let payload = RECON_FIND_MATCHES
            .normalise(&json!({"session_id": ID}))
            .unwrap();
        let spec = recon_spec_from(&payload).unwrap();
        assert_eq!(spec.session_id, Uuid::parse_str(ID).unwrap());
        let p = &spec.policy;
        assert_eq!(p.policy_id(), "bank.recon");
        assert_eq!(p.policy_version(), "v1");
        assert_eq!(*p.amount_tolerance(), Decimal::ZERO);
        assert_eq!(p.date_window_days(), 7);
        assert_eq!(p.window_size(), 64);
        assert_eq!(p.max_group_size(), 8);
        assert_eq!(p.max_candidates_per_anchor(), 8);
        assert_eq!(p.max_subset_evaluations(), 100_000);
        assert!(p.rule_enabled(MatchRule::OneToOne));
        assert!(p.rule_enabled(MatchRule::PartialOneToOne));
        assert!(p.rule_enabled(MatchRule::OneToMany));
        assert!(p.rule_enabled(MatchRule::ManyToOne));
        assert!(!p.rule_enabled(MatchRule::ManyToMany));
        assert!(recon_spec_from(&json!({"session_id": "x"})).is_none());
    }

    #[test]
    fn the_close_run_id_is_read_back_from_the_payload() {
        let payload = CLOSE_CHECK_READINESS
            .normalise(&json!({"run_id": ID}))
            .unwrap();
        assert_eq!(run_id_from(&payload), Some(Uuid::parse_str(ID).unwrap()));
        assert_eq!(run_id_from(&json!({"run_id": "x"})), None);
    }

    #[test]
    fn the_hold_spec_pins_the_due_date_and_needs_a_reason() {
        let payload = PAYABLES_HOLD_PAYMENT
            .normalise(&json!({"open_item_id": ID, "reason": "disputed"}))
            .unwrap();
        let spec = hold_spec_from(&payload).unwrap();
        assert_eq!(spec.open_item_id, Uuid::parse_str(ID).unwrap());
        assert_eq!(spec.reason, "disputed");
        assert!(spec.due_at.is_none());
        assert!(hold_spec_from(&json!({"open_item_id": ID, "reason": " "})).is_none());
        assert!(hold_spec_from(&json!({"open_item_id": "x", "reason": "r"})).is_none());
        assert!(hold_spec_from(&json!({"open_item_id": ID})).is_none());
    }

    #[test]
    fn the_hold_reads_by_name_and_number_with_the_exact_amount_and_says_who_releases_it() {
        let payload = PAYABLES_HOLD_PAYMENT
            .normalise(&json!({"open_item_id": ID, "reason": "wrong bank details"}))
            .unwrap();
        let mut facts = ToolFacts {
            amount: Some("1180.0000".into()),
            currency: Some("INR".into()),
            ..ToolFacts::default()
        };
        facts
            .display
            .insert("document_number".into(), json!("INV-1042"));
        facts
            .display
            .insert("vendor".into(), json!("Acme Supplies"));
        let change = PAYABLES_HOLD_PAYMENT.readable(&payload, &facts);
        assert_eq!(
            change.headline,
            "Hold payment on bill INV-1042 from Acme Supplies"
        );
        assert_eq!(change.amount.as_deref(), Some("1180.0000"));
        assert_eq!(change.currency.as_deref(), Some("INR"));
        assert!(change.undo.contains("Only a person can release"));
        assert_eq!(change.model_text[0].text, "wrong bank details");
        let text = change.to_value().to_string();
        assert!(!text.contains(ID_LOWER));
        assert!(!text.contains("open_item_id"));
    }

    #[test]
    fn the_readable_changes_survive_missing_display_entries() {
        let empty = ToolFacts::default();
        let hold = PAYABLES_HOLD_PAYMENT.readable(&json!({"open_item_id": ID_LOWER}), &empty);
        assert_eq!(hold.headline, "Hold payment on a supplier bill");
        let recon = RECON_FIND_MATCHES.readable(&json!({"session_id": ID_LOWER}), &empty);
        assert_eq!(recon.headline, "Find matches for a bank reconciliation");
        let close = CLOSE_CHECK_READINESS.readable(&json!({"run_id": ID_LOWER}), &empty);
        assert_eq!(close.headline, "Check whether a period is ready to close");
        for change in [&hold, &recon, &close] {
            assert!(!change.undo.trim().is_empty());
            assert!(!change.to_value().to_string().contains(ID_LOWER));
        }
    }

    #[test]
    fn reconciliation_and_close_read_by_name_and_say_nothing_is_posted() {
        let mut recon_facts = ToolFacts::default();
        recon_facts
            .display
            .insert("account".into(), json!("HDFC Current"));
        recon_facts
            .display
            .insert("window".into(), json!("01 Nov 2026 to 30 Nov 2026"));
        let recon = RECON_FIND_MATCHES.readable(&json!({"session_id": ID_LOWER}), &recon_facts);
        assert_eq!(
            recon.headline,
            "Find matches for the HDFC Current reconciliation (01 Nov 2026 to 30 Nov 2026)"
        );
        assert!(recon.undo.contains("nothing is posted"));
        assert!(recon.amount.is_none());

        let mut close_facts = ToolFacts::default();
        close_facts
            .display
            .insert("period".into(), json!("Nov 2026"));
        close_facts
            .display
            .insert("checklist".into(), json!("Month-end close"));
        let close = CLOSE_CHECK_READINESS.readable(&json!({"run_id": ID_LOWER}), &close_facts);
        assert_eq!(close.headline, "Check whether Nov 2026 is ready to close");
        assert!(close.undo.contains("Nothing is closed"));
        assert!(close.amount.is_none());
    }

    #[test]
    fn dates_read_in_a_friendly_form() {
        assert_eq!(friendly_date("2026-11-01"), "01 Nov 2026");
        assert_eq!(friendly_date(" not a date "), "not a date");
    }
}
