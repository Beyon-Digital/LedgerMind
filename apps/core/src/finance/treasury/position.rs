//! Cash positions — the separated-states view. Every spending decision
//! reads `available` only: confirmed balance minus declared restricted on
//! declared cash accounts. Scheduled and expected columns sit next to it,
//! separately labeled; expected cash can NEVER be available funds.

use rust_decimal::Decimal;
use sea_orm::DatabaseTransaction;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::finance::clock;
use crate::render::format_money;

use super::error::TreasuryError;
use super::projection;
use super::sources as src;
use super::types::*;

/// `cash_positions(entity, book)` — the separated position read under
/// one captured snapshot. Confirmed is a now-fact: the accounting
/// bound is the workspace's today.
pub async fn cash_positions(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    book_id: Uuid,
) -> Result<Value, TreasuryError> {
    let cutoff = src::capture_cutoff(tx, clock::today(tx, &entity_id).await?).await?;
    let functional = src::functional_currency(tx, entity_id).await?;
    let (mut accounts, _, _) = src::collect_positions(tx, entity_id, book_id, &cutoff).await?;
    fold_restricted(tx, entity_id, &functional, cutoff.as_of, &mut accounts).await?;

    let coll = src::collect_flows(
        tx,
        entity_id,
        book_id,
        &cutoff,
        &functional,
        projection::HORIZON_WEEKS,
        0,
    )
    .await?;

    let mut totals_scheduled_in = Decimal::ZERO;
    let mut totals_scheduled_out = Decimal::ZERO;
    let mut totals_expected_in = Decimal::ZERO;
    let mut totals_expected_out = Decimal::ZERO;
    let mut overdue_in = Decimal::ZERO;
    for f in &coll.flows {
        let v = f.functional.unwrap_or(Decimal::ZERO);
        match f.state {
            FlowState::ScheduledIn => totals_scheduled_in += v,
            FlowState::ScheduledOut => totals_scheduled_out += v,
            FlowState::ExpectedIn => {
                totals_expected_in += v;
                if f.overdue {
                    overdue_in += v;
                }
            }
            FlowState::ExpectedOut => totals_expected_out += v,
        }
    }

    let confirmed: Decimal = accounts
        .iter()
        .filter(|a| a.status == "ACTIVE")
        .map(|a| a.book_balance_functional)
        .sum();
    let restricted: Decimal = accounts
        .iter()
        .filter(|a| a.status == "ACTIVE")
        .filter_map(|a| a.restricted_functional)
        .sum();

    Ok(json!({
        "entity_id": entity_id.to_string(),
        "book_id": book_id.to_string(),
        "as_of": cutoff.as_of.to_string(),
        "functional_currency": functional,
        "read_at": cutoff.read_at,
        "snapshot": cutoff.snapshot_text,
        "accounts": accounts.iter().map(|a| json!({
            "cash_account_id": a.cash_account_id.to_string(),
            "cash_key": a.cash_key,
            "account_id": a.account_id.to_string(),
            "bank_account_id": a.bank_account_id.map(|u| u.to_string()),
            "role": a.role,
            "currency": a.currency,
            "status": a.status,
            "book_balance": format_money(&a.book_balance),
            "book_balance_functional": format_money(&a.book_balance_functional),
            "bank_reported": a.bank_reported.map(|b| format_money(&b)),
            "restricted": format_money(&a.restricted),
            "available": format_money(&a.available),
        })).collect::<Vec<_>>(),
        "totals": {
            "confirmed": {
                "booked": format_money(&confirmed),
                "restricted": format_money(&restricted),
                "available": format_money(&(confirmed - restricted)),
            },
            "scheduled": {
                "inflows": format_money(&totals_scheduled_in),
                "outflows": format_money(&totals_scheduled_out)
            },
            "expected": {
                "inflows": format_money(&totals_expected_in),
                "outflows": format_money(&totals_expected_out),
                "overdue_in": format_money(&overdue_in)
            }
        },
        "disclosures": ["expected_cash_is_not_available_funds"],
        "unconverted": coll.unconverted.iter().map(|u| json!({
            "state": u.state,
            "source_kind": u.source_kind,
            "source_id": u.source_id,
            "currency": u.currency,
            "amount": format_money(&u.amount),
        })).collect::<Vec<_>>(),
        "state_vocabulary": {
            "confirmed": "booked_balances_minus_declared_restricted",
            "scheduled": "approved_commitments",
            "expected": "open_items_assumptions_ic_plans",
            "hypothetical": "scenario_evaluations_only"
        }
    }))
}

/// Fold declared restricted portions to functional where the account
/// currency differs — an unconvertible restricted stays held back in
/// native units and is excluded from the functional restricted total
/// (disclosed via the positions `unconverted` list of flows; the native
/// row still shows it).
async fn fold_restricted(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    functional: &str,
    value_date: chrono::NaiveDate,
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
            let vd = crate::finance::context::values::AccountingDate::from_naive(value_date);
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
