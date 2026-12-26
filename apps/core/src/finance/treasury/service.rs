//! Command + read entry points for the treasury lane — same envelope /
//! uow / capability shape as the sibling lanes.
//!
//! Capability gates:
//! - `policy:manage` — cash_accounts.declare, assumptions.register,
//!   assumptions.withdraw (they write lane-owned vocabulary/state).
//! - `report:export` — forecast.run, scenario.evaluate (persisted
//!   artifacts = exportable outputs).
//! - `payment:prepare` — suggestions.propose/apply (apply creates a real
//!   C05 intent; only `payment:approve` can authorize it — no backdoor).
//! - `audit:read` — every read fn (positions, forecasts, scenarios,
//!   suggestions, cash accounts, assumptions).

use chrono::NaiveDate;
use rust_decimal::Decimal;
use sea_orm::DatabaseTransaction;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::db::routing::{self, Target};
use crate::db::DbRegistry;
use crate::finance::authorization::{
    capability, open_routing_target, verify_execution_binding, ResolvedExecutionContext,
};
use crate::finance::commands::envelope::{CommandEnvelope, CommandTarget, PostingScope};
use crate::finance::commands::types::{BusinessId, NewEffect, OutcomeKind};
use crate::finance::commands::uow::{self, Execution};
use crate::finance::context::values::AccountingDate;
use crate::render::format_money;

use super::digest;
use super::error::TreasuryError;
use super::position;
use super::projection;
use super::rows;
use super::rowutil as ru;
use super::scenario;
use super::sources as src;
use super::suggest;
use super::types::*;

fn require(ctx: &ResolvedExecutionContext, cap: &str) -> Result<(), TreasuryError> {
    if ctx.has_capability(cap) {
        Ok(())
    } else {
        Err(TreasuryError::forbidden(format!("capability:{cap}")))
    }
}

fn envelope(
    ctx: &ResolvedExecutionContext,
    operation: &str,
    idempotency_key: &str,
    payload: Value,
    target: Option<CommandTarget>,
    posting: Option<PostingScope>,
) -> CommandEnvelope {
    CommandEnvelope {
        command_type: operation.to_string(),
        contract_version: 1,
        idempotency_key: idempotency_key.to_string(),
        entity_id: ctx.entity_id(),
        book_id: ctx.book_id(),
        target,
        payload,
        source_refs: vec![],
        correlation_id: ctx.correlation_id().map(str::to_string),
        causation_id: ctx.causation_id().map(str::to_string),
        approval_id: None,
        policy_revision: None,
        claim_id: None,
        posting,
    }
}

fn effect(kind: &str, key: String, book: Option<Uuid>, result_ref: Option<String>) -> NewEffect {
    NewEffect {
        effect_kind: kind.to_string(),
        effect_key: key,
        target_book_id: book,
        target: result_ref.clone(),
        request_digest: None,
        outcome: OutcomeKind::Succeeded,
        result_ref,
    }
}

fn bid(kind: &str, id: impl std::fmt::Display) -> BusinessId {
    BusinessId {
        kind: kind.to_string(),
        id: id.to_string(),
    }
}

/// Open the tenant routing target and run `f` on a tx bound to this
/// execution context (the C08 read path — `with_tenant_connection`
/// wraps `verify_execution_binding`).
async fn with_tenant_tx<T, F>(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    f: F,
) -> Result<T, TreasuryError>
where
    T: 'static,
    F: 'static
        + Send
        + for<'c> FnOnce(
            &'c DatabaseTransaction,
        ) -> std::pin::Pin<
            Box<dyn std::future::Future<Output = Result<T, TreasuryError>> + Send + 'c>,
        >,
{
    let target: Target = open_routing_target(registry, ctx.route()).await?;
    let owned = ctx.clone();
    routing::with_tenant_connection(registry, target, move |tx| {
        Box::pin(async move {
            verify_execution_binding(tx, &owned)
                .await
                .map_err(TreasuryError::from)?;
            f(tx).await
        })
    })
    .await
}

// ---------------------------------------------------------------------------
// treasury.cash_accounts.declare  (policy:manage)
// ---------------------------------------------------------------------------

/// Declare or revise a cash-account mapping — insert the next revision.
/// Double-declaring one chart account under another ACTIVE key is denied
/// (double-counted confirmed cash would lie about available funds).
pub async fn declare_cash_account(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: CashAccountSpec,
) -> Result<Execution, TreasuryError> {
    require(ctx, capability::POLICY_MANAGE)?;
    let env = envelope(
        ctx,
        command::CASH_ACCOUNTS_DECLARE,
        idempotency_key,
        json!({
            "cash_key": spec.cash_key,
            "account_id": spec.account_id.to_string(),
            "bank_account_id": spec.bank_account_id.map(|u| u.to_string()),
            "role": spec.role,
            "currency": spec.currency.to_string(),
            "restricted_amount": format_money(&spec.restricted_amount),
            "restricted_reason": spec.restricted_reason,
            "status": spec.status,
        }),
        None,
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            if !["OPERATING_CASH", "RESTRICTED_CASH", "CLEARING"].contains(&spec.role.as_str()) {
                return Err(TreasuryError::forbidden("invalid_role").into_command());
            }
            if !["ACTIVE", "SUSPENDED"].contains(&spec.status.as_str()) {
                return Err(TreasuryError::forbidden("invalid_status").into_command());
            }
            if spec.restricted_amount.is_sign_negative() {
                return Err(TreasuryError::forbidden("negative_restricted").into_command());
            }
            let entity_id = inv.context.entity_id();
            let book_id = inv
                .context
                .book_id()
                .ok_or_else(|| TreasuryError::forbidden("book_required").into_command())?;
            let account_exists = ru::query_value(
                tx,
                "SELECT id::text AS v FROM chart_of_accounts WHERE id = $1",
                vec![spec.account_id.into()],
            )
            .await
            .map_err(TreasuryError::into_command)?;
            if account_exists.is_none() {
                return Err(
                    TreasuryError::not_found("chart_of_accounts", spec.account_id).into_command(),
                );
            }
            if let Some(b) = spec.bank_account_id {
                let bank = ru::query_value(
                    tx,
                    "SELECT status AS v FROM bank_accounts WHERE bank_account_id = $1",
                    vec![b.into()],
                )
                .await
                .map_err(TreasuryError::into_command)?;
                if bank.is_none() {
                    return Err(TreasuryError::not_found("bank_accounts", b).into_command());
                }
            }
            if rows::account_claimed_by_other_key(
                tx,
                entity_id,
                book_id,
                spec.account_id,
                &spec.cash_key,
            )
            .await
            .map_err(TreasuryError::into_command)?
            {
                return Err(TreasuryError::forbidden(format!(
                    "account_double_declared:{}",
                    spec.account_id
                ))
                .into_command());
            }
            let (last_revision, last_id) =
                rows::cash_key_revision(tx, entity_id, book_id, &spec.cash_key)
                    .await
                    .map_err(TreasuryError::into_command)?;
            let revision = last_revision + 1;
            let cash_account_id = digest::cash_account_identity(&inv.command_id, &spec.cash_key);
            let row = CashAccountRow {
                cash_account_id,
                entity_id,
                book_id,
                cash_key: spec.cash_key.clone(),
                revision,
                supersedes: last_id,
                account_id: spec.account_id,
                bank_account_id: spec.bank_account_id,
                role: spec.role.clone(),
                currency: spec.currency.to_string(),
                restricted_amount: spec.restricted_amount,
                restricted_reason: spec.restricted_reason.clone(),
                status: spec.status.clone(),
                created_by: inv.context.principal().id().to_string(),
                created_at: chrono::Utc::now(),
            };
            rows::insert_cash_account(tx, &row, inv.command_id)
                .await
                .map_err(TreasuryError::into_command)?;
            Ok(uow::succeeded(
                json!({
                    "cash_account_id": cash_account_id.to_string(),
                    "cash_key": spec.cash_key,
                    "revision": revision,
                    "status": spec.status,
                }),
                vec![bid("TREASURY_CASH_ACCOUNT", cash_account_id)],
                vec![effect(
                    "TREASURY_CASH_ACCOUNT",
                    "cash_account:0".into(),
                    Some(book_id),
                    Some(cash_account_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(TreasuryError::from)
}

// ---------------------------------------------------------------------------
// treasury.assumptions.register / .withdraw  (policy:manage)
// ---------------------------------------------------------------------------

const ASSUMPTION_KINDS: &[&str] = &[
    "EXPECTED_INFLOW",
    "EXPECTED_OUTFLOW",
    "DEBT_SERVICE",
    "TAX_OBLIGATION",
    "INTERCOMPANY_IN",
    "INTERCOMPANY_OUT",
];

/// Register an explicit forecast assumption (typed — debt/interest,
/// tax obligations, intercompany plans, named expected flows).
pub async fn register_assumption(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: AssumptionSpec,
) -> Result<Execution, TreasuryError> {
    require(ctx, capability::POLICY_MANAGE)?;
    let env = envelope(
        ctx,
        command::ASSUMPTIONS_REGISTER,
        idempotency_key,
        json!({
            "kind": spec.kind,
            "amount": format_money(&spec.amount),
            "currency": spec.currency.to_string(),
            "expected_date": spec.expected_date.to_db_string(),
            "source_label": spec.source_label,
            "source_as_of": spec.source_as_of.to_db_string(),
            "party_id": spec.party_id.map(|u| u.to_string()),
            "note": spec.note,
        }),
        None,
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            if !ASSUMPTION_KINDS.contains(&spec.kind.as_str()) {
                return Err(TreasuryError::forbidden("invalid_assumption_kind").into_command());
            }
            if spec.amount <= Decimal::ZERO {
                return Err(TreasuryError::forbidden("nonpositive_amount").into_command());
            }
            if spec.source_label.trim().is_empty() {
                return Err(TreasuryError::forbidden("source_label_required").into_command());
            }
            let book_id = inv
                .context
                .book_id()
                .ok_or_else(|| TreasuryError::forbidden("book_required").into_command())?;
            let assumption_id = digest::assumption_identity(&inv.command_id);
            let row = AssumptionRow {
                assumption_id,
                revision: 1,
                entity_id: inv.context.entity_id(),
                book_id,
                kind: spec.kind.clone(),
                amount: spec.amount,
                currency: spec.currency.to_string(),
                expected_date: spec.expected_date.to_db_string(),
                source_label: spec.source_label.clone(),
                source_as_of: spec.source_as_of.to_db_string(),
                party_id: spec.party_id,
                note: spec.note.clone(),
                status: "ACTIVE".into(),
                created_by: inv.context.principal().id().to_string(),
                created_at: chrono::Utc::now(),
            };
            rows::insert_assumption(tx, &row, inv.command_id)
                .await
                .map_err(TreasuryError::into_command)?;
            Ok(uow::succeeded(
                json!({
                    "assumption_id": assumption_id.to_string(),
                    "revision": 1,
                    "status": "ACTIVE",
                }),
                vec![bid("TREASURY_ASSUMPTION", assumption_id)],
                vec![effect(
                    "TREASURY_ASSUMPTION",
                    "assumption:0".into(),
                    Some(book_id),
                    Some(assumption_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(TreasuryError::from)
}

/// Withdraw a registered assumption — the next revision carries
/// WITHDRAWN; withdrawal is a new append-only row, never an UPDATE.
pub async fn withdraw_assumption(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: WithdrawSpec,
) -> Result<Execution, TreasuryError> {
    require(ctx, capability::POLICY_MANAGE)?;
    let env = envelope(
        ctx,
        command::ASSUMPTIONS_WITHDRAW,
        idempotency_key,
        json!({
            "assumption_id": spec.assumption_id.to_string(),
            "note": spec.note,
        }),
        Some(CommandTarget {
            resource_kind: "treasury_assumptions".to_string(),
            resource_id: spec.assumption_id.to_string(),
            expected_version: None,
        }),
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let current = rows::get_assumption(tx, inv.context.entity_id(), spec.assumption_id)
                .await
                .map_err(TreasuryError::into_command)?
                .ok_or_else(|| {
                    TreasuryError::not_found("treasury_assumption", spec.assumption_id)
                        .into_command()
                })?;
            if current.status == "WITHDRAWN" {
                return Err(TreasuryError::forbidden("already_withdrawn").into_command());
            }
            let mut next = current.clone();
            next.revision = current.revision + 1;
            next.status = "WITHDRAWN".into();
            next.note = spec.note.clone().or(current.note);
            next.created_by = inv.context.principal().id().to_string();
            rows::insert_assumption(tx, &next, inv.command_id)
                .await
                .map_err(TreasuryError::into_command)?;
            Ok(uow::succeeded(
                json!({
                    "assumption_id": spec.assumption_id.to_string(),
                    "revision": next.revision,
                    "status": "WITHDRAWN",
                }),
                vec![bid("TREASURY_ASSUMPTION", spec.assumption_id)],
                vec![effect(
                    "TREASURY_ASSUMPTION",
                    "assumption:0".into(),
                    Some(next.book_id),
                    Some(spec.assumption_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(TreasuryError::from)
}

// ---------------------------------------------------------------------------
// treasury.forecast.run  (report:export)
// ---------------------------------------------------------------------------

/// Run the deterministic projection under one captured snapshot and
/// persist the artifact + manifest. Every source is bound to the same
/// xmin:xmax:xip vector; stale sources are disclosed in the manifest.
pub async fn run_forecast(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: ForecastSpec,
) -> Result<Execution, TreasuryError> {
    require(ctx, capability::REPORT_EXPORT)?;
    let env = envelope(
        ctx,
        command::FORECAST_RUN,
        idempotency_key,
        json!({
            "as_of": spec.as_of.to_db_string(),
            "source_max_age_secs": spec.source_max_age_secs,
            "notes": spec.notes,
        }),
        None,
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let entity_id = inv.context.entity_id();
            let book_id = inv
                .context
                .book_id()
                .ok_or_else(|| TreasuryError::forbidden("book_required").into_command())?;
            let cutoff = src::capture_cutoff(tx, Some(spec.as_of.naive()))
                .await
                .map_err(TreasuryError::into_command)?;
            let functional = src::functional_currency(tx, entity_id)
                .await
                .map_err(TreasuryError::into_command)?;
            let horizon = projection::HORIZON_WEEKS;
            let (mut accounts, _, _) = src::collect_positions(tx, entity_id, book_id, &cutoff)
                .await
                .map_err(TreasuryError::into_command)?;
            fold_restricted_fn(tx, entity_id, &functional, spec.as_of.naive(), &mut accounts)
                .await
                .map_err(TreasuryError::into_command)?;
            let coll = src::collect_flows(
                tx,
                entity_id,
                book_id,
                &cutoff,
                &functional,
                horizon,
                spec.source_max_age_secs,
            )
            .await
            .map_err(TreasuryError::into_command)?;

            let opening: Decimal = accounts
                .iter()
                .map(|a| a.book_balance_functional)
                .sum::<Decimal>()
                - accounts
                    .iter()
                    .filter_map(|a| a.restricted_functional)
                    .sum::<Decimal>();
            let lines = projection::project(
                spec.as_of.naive(),
                horizon,
                &functional,
                opening,
                &coll.flows,
            );
            let lines_value = projection::lines_json(&lines);
            let inputs_digest = digest::inputs_digest(&Value::Array(coll.input_items.clone()));
            let projection_digest = digest::projection_digest(&lines_value);

            let stale: Vec<String> = coll
                .sources
                .iter()
                .filter(|s| s.stale)
                .map(|s| s.kind.clone())
                .collect();
            let manifest = json!({
                "kind": "DETERMINISTIC_13W",
                "horizon_weeks": horizon,
                "functional_currency": functional,
                "cutoff": {
                    "accounting_cutoff": spec.as_of.to_db_string(),
                    "read_at": cutoff.read_at,
                    "snapshot": cutoff.snapshot_text,
                },
                "opening": {"confirmed": format_money(&opening)},
                "inputs": coll.input_items,
                "sources": coll.sources.iter().map(|s| json!({
                    "kind": s.kind,
                    "watermark": s.watermark.map(|w| w.to_rfc3339()),
                    "state": s.state,
                    "stale": s.stale,
                    "item_count": s.item_count,
                })).collect::<Vec<_>>(),
                "assumptions": coll.assumptions_manifest,
                "fx_provenance": coll.fx_provenance,
                "unconverted": coll.unconverted.iter().map(|u| json!({
                    "state": u.state,
                    "source_kind": u.source_kind,
                    "source_id": u.source_id,
                    "currency": u.currency,
                    "amount": format_money(&u.amount),
                })).collect::<Vec<_>>(),
                "beyond_horizon": {
                    "count": coll.beyond_horizon_count,
                    "amount": format_money(&coll.beyond_horizon_amount),
                },
                "confidence": {
                    "basis": "DETERMINISTIC_INPUTS",
                    "deterministic_inputs": true,
                    "guarantee": "NONE",
                    "range_policy": "no_ranges_on_deterministic_projection",
                },
                "stale_sources": !stale.is_empty(),
                "stale_source_kinds": stale.clone(),
                "disclosures": ["expected_cash_is_not_available_funds"],
            });

            let run_id = digest::forecast_run_identity(&inv.command_id);
            rows::insert_forecast_run(
                tx,
                &rows::ForecastRunInsert {
                    forecast_run_id: run_id,
                    entity_id,
                    book_id,
                    as_of: spec.as_of.to_db_string(),
                    horizon_weeks: horizon,
                    functional_currency: functional.clone(),
                    read_at: cutoff.read_at.clone(),
                    snapshot: cutoff.snapshot_text.clone(),
                    source_max_age_secs: spec.source_max_age_secs,
                    inputs_digest: inputs_digest.clone(),
                    projection_digest: projection_digest.clone(),
                    inputs_manifest: Value::Array(
                        manifest["inputs"].as_array().cloned().unwrap_or_default(),
                    ),
                    source_manifest: Value::Array(
                        manifest["sources"].as_array().cloned().unwrap_or_default(),
                    ),
                    assumptions: manifest["assumptions"].clone(),
                    fx_provenance: manifest["fx_provenance"].clone(),
                    unconverted: manifest["unconverted"].clone(),
                    confidence: manifest["confidence"].clone(),
                    opening: manifest["opening"].clone(),
                    stale_sources: !stale.is_empty(),
                    notes: spec.notes.clone(),
                    command_id: inv.command_id,
                },
            )
            .await
            .map_err(TreasuryError::into_command)?;
            for line in &lines {
                // OVERDUE_IN is a display overlay on week-0 EXPECTED_IN —
                // persisted once inside that line's detail, never as its
                // own row (the persisted set is the fold's raw lines).
                if line.measure == "OVERDUE_IN" {
                    continue;
                }
                rows::insert_forecast_line(tx, run_id, entity_id, line)
                    .await
                    .map_err(TreasuryError::into_command)?;
            }

            // The run result = forecast payload + the manifest (the
            // manifest IS part of every forecast answer).
            let mut weeks: Vec<Value> = Vec::new();
            for w in 0..horizon {
                let pick = |m: &str| -> Decimal {
                    lines
                        .iter()
                        .find(|l| l.week_index == w && l.measure == m)
                        .map(|l| l.amount)
                        .unwrap_or(Decimal::ZERO)
                };
                let bucket_start = lines
                    .iter()
                    .find(|l| l.week_index == w)
                    .map(|l| l.week_start)
                    .unwrap_or_else(|| spec.as_of.naive());
                weeks.push(json!({
                    "week_index": w,
                    "week_start": bucket_start.to_string(),
                    "scheduled_in": format_money(&pick("SCHEDULED_IN")),
                    "scheduled_out": format_money(&(-pick("SCHEDULED_OUT"))),
                    "expected_in": format_money(&pick("EXPECTED_IN")),
                    "expected_out": format_money(&(-pick("EXPECTED_OUT"))),
                    "overdue_in": format_money(&if w == 0 { pick("OVERDUE_IN") } else { Decimal::ZERO }),
                    "floor_close": format_money(&pick("FLOOR_CLOSE")),
                    "projected_close": format_money(&pick("PROJECTED_CLOSE")),
                }));
            }
            Ok(uow::succeeded(
                json!({
                    "forecast_run_id": run_id.to_string(),
                    "kind": "DETERMINISTIC_13W",
                    "as_of": spec.as_of.to_db_string(),
                    "horizon_weeks": horizon,
                    "functional_currency": functional,
                    "opening": {"confirmed": format_money(&opening)},
                    "weeks": weeks,
                    "inputs_digest": inputs_digest,
                    "projection_digest": projection_digest,
                    "manifest": manifest,
                }),
                vec![bid("TREASURY_FORECAST_RUN", run_id)],
                vec![effect(
                    "TREASURY_FORECAST_RUN",
                    "forecast_run:0".into(),
                    Some(book_id),
                    Some(run_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(TreasuryError::from)
}

/// `projection::manifest_of` — recompute the projection digest from a
/// persisted manifest; equality is the determinism proof.
pub fn manifest_replay_digest(manifest: &Value) -> Result<String, TreasuryError> {
    projection::replay_projection(manifest)
}

/// Same restricted-fold as positions (forecast needs it on its own path).
async fn fold_restricted_fn(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    functional: &str,
    value_date: NaiveDate,
    accounts: &mut [src::CashPosition],
) -> Result<(), TreasuryError> {
    for a in accounts.iter_mut() {
        if a.restricted == Decimal::ZERO {
            a.restricted_functional = Some(Decimal::ZERO);
        } else if a.currency == functional {
            a.restricted_functional = Some(a.restricted);
        } else {
            let tx_ccy = crate::finance::context::values::CurrencyCode::parse(&a.currency)
                .map_err(|e| TreasuryError::dependency(format!("ccy_parse:{e}")))?;
            let fn_ccy = crate::finance::context::values::CurrencyCode::parse(functional)
                .map_err(|e| TreasuryError::dependency(format!("ccy_parse:{e}")))?;
            let vd = AccountingDate::from_naive(value_date);
            let bound =
                crate::finance::fx::rates::resolve(tx, &entity_id, &tx_ccy, &fn_ccy, None, &vd)
                    .await
                    .map_err(|e| {
                        TreasuryError::dependency(format!("fx:{}:{}", e.code(), e.reason()))
                    })?;
            if let Some(b) = bound {
                use rust_decimal::RoundingStrategy::MidpointNearestEven;
                let conv = a.restricted * b.rate.value();
                a.restricted_functional = Some(conv.round_dp_with_strategy(4, MidpointNearestEven));
            }
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// treasury.scenario.evaluate  (report:export)
// ---------------------------------------------------------------------------

/// Evaluate the declared uncertainty overlay over a base run's recorded
/// inputs — a separate artifact, never blended into the projection.
pub async fn evaluate_scenario(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: ScenarioSpec,
) -> Result<Execution, TreasuryError> {
    require(ctx, capability::REPORT_EXPORT)?;
    let env = envelope(
        ctx,
        command::SCENARIO_EVALUATE,
        idempotency_key,
        json!({
            "base_run_id": spec.base_run_id.to_string(),
            "label": spec.label,
            "model": {
                "receipt_haircut_percent": spec.model.receipt_haircut_percent.to_string(),
                "payment_delay_weeks": spec.model.payment_delay_weeks,
                "extra_outflows": spec.model.extra_outflows.iter().map(|o| json!({
                    "week_index": o.week_index,
                    "amount": format_money(&o.amount),
                    "note": o.note,
                })).collect::<Vec<_>>(),
            },
        }),
        Some(CommandTarget {
            resource_kind: "treasury_forecast_runs".to_string(),
            resource_id: spec.base_run_id.to_string(),
            expected_version: None,
        }),
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let entity_id = inv.context.entity_id();
            let run = rows::get_forecast_run(tx, entity_id, spec.base_run_id)
                .await
                .map_err(TreasuryError::into_command)?
                .ok_or_else(|| {
                    TreasuryError::not_found("forecast_run", spec.base_run_id).into_command()
                })?;
            // Reconstruct the persisted manifest exactly as stored —
            // evaluation replays the base run's own recorded inputs.
            let manifest = manifest_from_run(&run);
            let mut result =
                scenario::evaluate(&manifest, &spec.model).map_err(TreasuryError::into_command)?;
            result["base_run_id"] = json!(spec.base_run_id.to_string());
            let evaluation_id = digest::scenario_evaluation_identity(&inv.command_id);
            let model_params = env_payload_model(&spec);
            rows::insert_scenario_evaluation(
                tx,
                &rows::ScenarioInsert {
                    evaluation_id,
                    entity_id,
                    book_id: inv
                        .context
                        .book_id()
                        .ok_or_else(|| TreasuryError::forbidden("book_required").into_command())?,
                    base_run_id: spec.base_run_id,
                    model_kind: scenario::MODEL_KIND.to_string(),
                    model_params,
                    label: spec.label.clone(),
                    result: result.clone(),
                    command_id: inv.command_id,
                },
            )
            .await
            .map_err(TreasuryError::into_command)?;
            // The evaluation IS the answer — weeks/model/disclosure at
            // the top level, the artifact id alongside.
            let mut out = result;
            out["evaluation_id"] = json!(evaluation_id.to_string());
            out["label"] = json!(spec.label);
            Ok(uow::succeeded(
                out,
                vec![bid("TREASURY_SCENARIO_EVALUATION", evaluation_id)],
                vec![effect(
                    "TREASURY_SCENARIO_EVALUATION",
                    "scenario:0".into(),
                    inv.context.book_id(),
                    Some(evaluation_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(TreasuryError::from)
}

fn env_payload_model(spec: &ScenarioSpec) -> Value {
    json!({
        "receipt_haircut_percent": spec.model.receipt_haircut_percent.to_string(),
        "payment_delay_weeks": spec.model.payment_delay_weeks,
        "extra_outflows": spec.model.extra_outflows.iter().map(|o| json!({
            "week_index": o.week_index,
            "amount": format_money(&o.amount),
            "note": o.note,
        })).collect::<Vec<_>>(),
    })
}

/// Rebuild the manifest value from a stored run row (same shape as at
/// run time — manifest fields are persisted 1:1).
fn manifest_from_run(run: &Value) -> Value {
    json!({
        "kind": run["kind"],
        "horizon_weeks": run["horizon_weeks"],
        "functional_currency": run["functional_currency"],
        "cutoff": {
            "accounting_cutoff": run["as_of"],
            "read_at": run["read_at"],
            "snapshot": run["snapshot"],
        },
        "opening": run["opening"],
        "inputs": run["inputs_manifest"],
        "sources": run["source_manifest"],
        "assumptions": run["assumptions"],
        "fx_provenance": run["fx_provenance"],
        "unconverted": run["unconverted"],
        "confidence": run["confidence"],
        "stale_sources": run["stale_sources"].as_bool().unwrap_or(false),
        "stale_source_kinds": run["source_manifest"].as_array().map(|a| a.iter()
            .filter(|s| s["stale"].as_bool().unwrap_or(false))
            .map(|s| s["kind"].clone()).collect::<Vec<_>>()).unwrap_or_default(),
        "disclosures": ["expected_cash_is_not_available_funds"],
    })
}

// ---------------------------------------------------------------------------
// treasury.suggestions.propose / .apply  (payment:prepare)
// ---------------------------------------------------------------------------

/// Propose a cash movement — never moves money. Creates a PROPOSED
/// suggestion; only `apply` binds it to a real C05 intent.
pub async fn propose_suggestion(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: SuggestionSpec,
) -> Result<Execution, TreasuryError> {
    require(ctx, capability::PAYMENT_PREPARE)?;
    let env = envelope(
        ctx,
        command::SUGGESTIONS_PROPOSE,
        idempotency_key,
        json!({
            "kind": spec.kind,
            "forecast_run_id": spec.forecast_run_id.map(|u| u.to_string()),
            "party_id": spec.party_id.to_string(),
            "beneficiary_id": spec.beneficiary_id.to_string(),
            "funding_account_id": spec.funding_account_id.to_string(),
            "value_date": spec.value_date.to_db_string(),
            "targets": spec.targets.iter().map(|t| json!({
                "open_item_id": t.open_item_id.to_string(),
                "amount": format_money(&t.amount),
            })).collect::<Vec<_>>(),
            "note": spec.note,
        }),
        None,
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            if ![
                "SCHEDULE_PAYMENT",
                "FUND_DEFICIT_PREP",
                "ACCELERATE_RECEIPT",
            ]
            .contains(&spec.kind.as_str())
            {
                return Err(TreasuryError::forbidden("invalid_suggestion_kind").into_command());
            }
            if spec.targets.is_empty() {
                return Err(TreasuryError::forbidden("empty_targets").into_command());
            }
            let suggestion_id = digest::suggestion_identity(&inv.command_id);
            let result = suggest::propose(tx, &inv, suggestion_id, &spec)
                .await
                .map_err(TreasuryError::into_command)?;
            Ok(uow::succeeded(
                result,
                vec![bid("TREASURY_SUGGESTION", suggestion_id)],
                vec![effect(
                    "TREASURY_SUGGESTION",
                    "suggestion:0".into(),
                    inv.context.book_id(),
                    Some(suggestion_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(TreasuryError::from)
}

/// Apply a suggestion — the cover check, then the real C05 intent +
/// approval. Expected receipts NEVER fund; a consumed suggestion is
/// FORBIDDEN (the suggestion is a one-shot plan, not a wallet).
pub async fn apply_suggestion(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: ApplySpec,
) -> Result<Execution, TreasuryError> {
    require(ctx, capability::PAYMENT_PREPARE)?;
    let env = envelope(
        ctx,
        command::SUGGESTIONS_APPLY,
        idempotency_key,
        json!({
            "suggestion_id": spec.suggestion_id.to_string(),
            "connector": match spec.connector {
                crate::finance::settlements::types::IntentConnector::Live => "LIVE",
                crate::finance::settlements::types::IntentConnector::Sandbox => "SANDBOX",
            },
            "ttl_secs": spec.ttl_secs,
        }),
        Some(CommandTarget {
            resource_kind: "treasury_suggestions".to_string(),
            resource_id: spec.suggestion_id.to_string(),
            expected_version: None,
        }),
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let outcome = suggest::apply(tx, &inv, &spec)
                .await
                .map_err(TreasuryError::into_command)?;
            match outcome {
                suggest::ApplyOutcome::Created(result) => {
                    let intent_id = result["intent_id"].as_str().unwrap_or_default().to_string();
                    Ok(uow::succeeded(
                        result,
                        vec![
                            bid("TREASURY_SUGGESTION", spec.suggestion_id),
                            bid("PAYMENT_INTENT", intent_id.clone()),
                        ],
                        vec![
                            effect(
                                "TREASURY_SUGGESTION",
                                "suggestion:0".into(),
                                inv.context.book_id(),
                                Some(spec.suggestion_id.to_string()),
                            ),
                            effect(
                                "PAYMENT_INTENT",
                                "intent:0".into(),
                                inv.context.book_id(),
                                Some(intent_id),
                            ),
                        ],
                    ))
                }
                // Recorded denial — the cover verdict and DENIED event
                // persist; a retry needs a new idempotency key.
                suggest::ApplyOutcome::Denied(code, reason, detail) => {
                    Ok(uow::recorded(OutcomeKind::Denied, code, &reason, detail))
                }
            }
        })
    })
    .await
    .map_err(TreasuryError::from)
}

// ---------------------------------------------------------------------------
// reads (audit:read)
// ---------------------------------------------------------------------------

/// The separated cash-position view at the current cutoff.
pub async fn cash_positions(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    entity_id: Uuid,
    book_id: Uuid,
) -> Result<Value, TreasuryError> {
    require(ctx, capability::AUDIT_READ)?;
    with_tenant_tx(registry, ctx, move |tx| {
        Box::pin(async move { position::cash_positions(tx, entity_id, book_id).await })
    })
    .await
}

/// One forecast artifact + manifest + lines.
pub async fn get_forecast(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    forecast_run_id: Uuid,
) -> Result<Value, TreasuryError> {
    require(ctx, capability::AUDIT_READ)?;
    let entity_id = ctx.entity_id();
    with_tenant_tx(registry, ctx, move |tx| {
        Box::pin(async move {
            let run = rows::get_forecast_run(tx, entity_id, forecast_run_id)
                .await?
                .ok_or_else(|| TreasuryError::not_found("forecast_run", forecast_run_id))?;
            let lines = rows::list_forecast_lines(tx, forecast_run_id).await?;
            let manifest = manifest_from_run(&run);
            let mut detail = run;
            detail["lines"] = Value::Array(lines);
            detail["manifest"] = manifest;
            Ok(detail)
        })
    })
    .await
}

/// Forecast run headers, newest first.
pub async fn list_forecast_runs(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    limit: i64,
) -> Result<Value, TreasuryError> {
    require(ctx, capability::AUDIT_READ)?;
    let entity_id = ctx.entity_id();
    let book_id = ctx
        .book_id()
        .ok_or_else(|| TreasuryError::forbidden("book_required"))?;
    with_tenant_tx(registry, ctx, move |tx| {
        Box::pin(async move {
            Ok(json!({
                "runs": rows::list_forecast_runs(tx, entity_id, book_id, limit).await?,
            }))
        })
    })
    .await
}

/// Scenario evaluations, newest first.
pub async fn list_scenario_evaluations(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    limit: i64,
) -> Result<Value, TreasuryError> {
    require(ctx, capability::AUDIT_READ)?;
    let entity_id = ctx.entity_id();
    let book_id = ctx
        .book_id()
        .ok_or_else(|| TreasuryError::forbidden("book_required"))?;
    with_tenant_tx(registry, ctx, move |tx| {
        Box::pin(async move {
            Ok(json!({
                "evaluations": rows::list_scenario_evaluations(tx, entity_id, book_id, limit).await?,
            }))
        })
    })
    .await
}

/// Suggestions with optional status filter.
pub async fn list_suggestions(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    status: Option<&str>,
    limit: i64,
) -> Result<Value, TreasuryError> {
    require(ctx, capability::AUDIT_READ)?;
    let status = status.map(|s| s.to_string());
    let entity_id = ctx.entity_id();
    let book_id = ctx
        .book_id()
        .ok_or_else(|| TreasuryError::forbidden("book_required"))?;
    with_tenant_tx(registry, ctx, move |tx| {
        Box::pin(async move {
            Ok(json!({
                "suggestions": rows::list_suggestions(tx, entity_id, book_id, status.as_deref(), limit).await?,
            }))
        })
    })
    .await
}

/// Declared cash accounts (latest revisions).
pub async fn list_cash_accounts(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
) -> Result<Value, TreasuryError> {
    require(ctx, capability::AUDIT_READ)?;
    let entity_id = ctx.entity_id();
    let book_id = ctx
        .book_id()
        .ok_or_else(|| TreasuryError::forbidden("book_required"))?;
    with_tenant_tx(registry, ctx, move |tx| {
        Box::pin(async move {
            let accounts = rows::current_cash_accounts(tx, entity_id, book_id, None).await?;
            Ok(json!({
                "cash_accounts": accounts.iter().map(|a| json!({
                    "cash_account_id": a.cash_account_id.to_string(),
                    "cash_key": a.cash_key,
                    "revision": a.revision,
                    "account_id": a.account_id.to_string(),
                    "bank_account_id": a.bank_account_id.map(|u| u.to_string()),
                    "role": a.role,
                    "currency": a.currency,
                    "restricted_amount": format_money(&a.restricted_amount),
                    "restricted_reason": a.restricted_reason,
                    "status": a.status,
                })).collect::<Vec<_>>(),
            }))
        })
    })
    .await
}

/// Registered assumptions (latest revisions).
pub async fn list_assumptions(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
) -> Result<Value, TreasuryError> {
    require(ctx, capability::AUDIT_READ)?;
    let entity_id = ctx.entity_id();
    let book_id = ctx
        .book_id()
        .ok_or_else(|| TreasuryError::forbidden("book_required"))?;
    with_tenant_tx(registry, ctx, move |tx| {
        Box::pin(async move {
            let rows_ = rows::current_assumptions(tx, entity_id, book_id, None).await?;
            Ok(json!({
                "assumptions": rows_.iter().map(|a| json!({
                    "assumption_id": a.assumption_id.to_string(),
                    "revision": a.revision,
                    "kind": a.kind,
                    "amount": format_money(&a.amount),
                    "currency": a.currency,
                    "expected_date": a.expected_date,
                    "source_label": a.source_label,
                    "source_as_of": a.source_as_of,
                    "status": a.status,
                })).collect::<Vec<_>>(),
            }))
        })
    })
    .await
}
