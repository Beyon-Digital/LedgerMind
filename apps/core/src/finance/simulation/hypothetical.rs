//! Hypothetical journal path — reuses the REAL posting validator
//! (`posting::plan::decode`) so a scenario journal passes exactly the
//! same money/shape/balance/currency checks a committed journal must;
//! its lines land ONLY in `simulation_journal_*` rows — never in the
//! event store or the `book_*` projections (§15.4).
//!
//! Reused from the real bridge (`posting::bridge::run`):
//! - `context::get_book` — book exists, entity-owned, ACTIVE;
//! - `context::get_entity_profile` — functional currency the validator
//!   decodes against;
//! - `posting::plan::decode` — the validated PostingPlan (balanced
//!   totals, Monetary_String bounds, functional-currency rule);
//! - chart resolution — account must exist and be `is_active`;
//! - dimension-set existence inside the entity.
//!
//! Deliberately NOT reused: the fiscal-period gate and the aggregate
//! locks — those protect the real ledger's close lifecycle; scenario
//! state has none, and a scenario must be able to pose forward-dated
//! what-ifs. The write target is the decisive difference: this file
//! only ever names `simulation_journal_batches`/`simulation_journal_lines`.

use std::collections::HashMap;

use sea_orm::{ConnectionTrait, DatabaseTransaction};
use uuid::Uuid;

use crate::finance::context;
use crate::finance::posting::plan::{self, PostingPlan};
use crate::render::format_money;

use super::context::SimulationContext;
use super::digest;
use super::error::SimulationError;
use super::rows::{self, BatchInsert, LineInsert};

/// Account resolution — identical lookup to `posting::bridge`'s
/// `resolve_accounts` (number → existing + active chart row).
async fn resolve_accounts(
    tx: &DatabaseTransaction,
    plan: &PostingPlan,
) -> Result<HashMap<String, Uuid>, SimulationError> {
    let mut accounts = HashMap::with_capacity(plan.lines.len());
    for line in &plan.lines {
        if accounts.contains_key(&line.account_number) {
            continue;
        }
        let row = tx
            .query_one(super::rowutil::stmt(
                "SELECT id::text AS id, is_active \
                 FROM chart_of_accounts WHERE account_number = $1",
                vec![line.account_number.clone().into()],
            ))
            .await?;
        let row = row.ok_or_else(|| {
            SimulationError::not_found("chart_of_accounts", &line.account_number)
        })?;
        let active: bool = row
            .try_get("", "is_active")
            .map_err(|e| SimulationError::retryable(format!("account_decode:{e}")))?;
        if !active {
            return Err(SimulationError::forbidden(format!(
                "account_inactive:{}",
                line.account_number
            )));
        }
        let id = super::rowutil::req_uuid(&row, "id")?;
        accounts.insert(line.account_number.clone(), id);
    }
    Ok(accounts)
}

/// Every referenced dimension set must exist inside the entity — the
/// same check the real bridge runs.
async fn verify_dimension_sets(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    plan: &PostingPlan,
) -> Result<(), SimulationError> {
    for line in &plan.lines {
        if let Some(set_id) = line.dimension_set_id {
            let row = tx
                .query_one(super::rowutil::stmt(
                    "SELECT COUNT(*)::bigint AS n FROM dimension_sets \
                     WHERE id = $1::uuid AND entity_id = $2::uuid",
                    vec![set_id.to_string().into(), entity_id.to_string().into()],
                ))
                .await?
                .ok_or_else(|| SimulationError::dependency("dimension_set_read"))?;
            let n = super::rowutil::req_i64(&row, "n")?;
            if n == 0 {
                return Err(SimulationError::not_found("dimension_sets", set_id));
            }
        }
    }
    Ok(())
}

/// Validate + persist one hypothetical journal into scenario state.
///
/// Returns the persisted batch id. Every semantic check the real
/// posting performs runs first — a plan that fails `plan::decode`
/// rejects before any write.
pub async fn validate_and_persist(
    tx: &DatabaseTransaction,
    sim: &SimulationContext,
    scenario_id: Uuid,
    book_id: Uuid,
    journal_payload: &serde_json::Value,
    command_id: Uuid,
) -> Result<BatchInsert, SimulationError> {
    // 1. Book + entity binding — same guards as the real bridge.
    let book = context::get_book(tx, book_id)
        .await
        .map_err(SimulationError::from)?
        .ok_or_else(|| SimulationError::not_found("books", book_id))?;
    if book.entity_id != sim.entity_id() {
        return Err(SimulationError::forbidden("book_scope_mismatch"));
    }
    if book.lifecycle != context::BookLifecycle::Active {
        return Err(SimulationError::retryable(format!(
            "book_not_active:{}",
            book.lifecycle.as_str()
        )));
    }

    // 2. Functional currency + the REAL posting validator.
    let profile = context::get_entity_profile(tx, sim.entity_id())
        .await
        .map_err(SimulationError::from)?
        .ok_or_else(|| SimulationError::dependency("entity_profile_missing"))?;
    let plan = plan::decode(journal_payload, &profile.functional_currency)
        .map_err(SimulationError::from)?;
    if plan.book_id != book_id {
        return Err(SimulationError::forbidden("plan_book_mismatch"));
    }

    // 3. Chart + dimension resolution — same semantic checks.
    let accounts = resolve_accounts(tx, &plan).await?;
    verify_dimension_sets(tx, sim.entity_id(), &plan).await?;

    // 4. Persist into the simulation namespace only.
    let batch_id = digest::batch_identity(&command_id);
    let ordinal = rows::next_batch_ordinal(tx, scenario_id).await?;
    let insert = BatchInsert {
        batch_id,
        scenario_id,
        entity_id: sim.entity_id(),
        book_id,
        ordinal,
        description: plan.description.clone(),
        accounting_date: plan.accounting_date,
        functional_currency: profile.functional_currency.as_str().to_string(),
        journal_payload: journal_payload.clone(),
        total_debits: plan.total_debits,
        total_credits: plan.total_credits,
        line_count: plan.lines.len() as i32,
        created_command_id: command_id,
        created_by: sim.principal_label().to_string(),
    };
    rows::insert_batch(tx, &insert).await?;
    for (i, line) in plan.lines.iter().enumerate() {
        let ordinal = (i + 1) as i32;
        rows::insert_line(
            tx,
            &LineInsert {
                line_id: digest::batch_line_identity(&batch_id, ordinal),
                batch_id,
                scenario_id,
                book_id,
                ordinal,
                account_id: accounts[&line.account_number],
                account_number: line.account_number.clone(),
                accounting_date: plan.accounting_date,
                debit_amount: format_money(&line.debit.amount()),
                credit_amount: format_money(&line.credit.amount()),
                currency: line.currency.as_str().to_string(),
                // The plan's functional resolution is identity in this
                // era (currency must equal functional) — stored
                // explicitly so the row mirrors book_journal_lines.
                functional_debit: format_money(&line.debit.amount()),
                functional_credit: format_money(&line.credit.amount()),
                functional_currency: profile.functional_currency.as_str().to_string(),
                dimension_set_id: line.dimension_set_id,
                tax_snapshot: line.tax.clone(),
            },
        )
        .await?;
    }
    Ok(insert)
}
