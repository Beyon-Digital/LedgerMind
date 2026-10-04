//! The scenario fold — per (account, currency) baseline net vs
//! scenario net over the scenario store's two line sets, producing the
//! diff report body. Reads ONLY `simulation_baseline_lines` +
//! `simulation_journal_lines` — never the live postings (the pin's
//! facts were materialized at run start; the fold cannot drift).

use sea_orm::{ConnectionTrait, DatabaseTransaction};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::render::format_money;

use super::error::SimulationError;
use super::rowutil::{req_decimal, req_str, req_uuid, stmt};
use super::types::SCENARIO_DISCLOSURE;

/// One folded account row.
struct FoldRow {
    account_id: Uuid,
    account_number: String,
    currency: String,
    baseline_debit: rust_decimal::Decimal,
    baseline_credit: rust_decimal::Decimal,
    hypothetical_debit: rust_decimal::Decimal,
    hypothetical_credit: rust_decimal::Decimal,
}

/// Fold the scenario store into the diff report body.
///
/// `scenario_net = baseline + hypothetical`; `delta = hypothetical`.
/// Amounts render through `format_money` (NUMERIC(28,4) → Monetary
/// Strings, never float). Rows are emitted in account-number order —
/// the report is deterministic for the same scenario store.
pub async fn fold(tx: &DatabaseTransaction, scenario_id: Uuid) -> Result<Value, SimulationError> {
    let rows = tx
        .query_all(stmt(
            "SELECT account_id::text AS account_id, account_number, currency, \
             SUM(CASE WHEN src = 'baseline' THEN debit ELSE 0 END)::text AS b_debit, \
             SUM(CASE WHEN src = 'baseline' THEN credit ELSE 0 END)::text AS b_credit, \
             SUM(CASE WHEN src = 'hypo' THEN debit ELSE 0 END)::text AS h_debit, \
             SUM(CASE WHEN src = 'hypo' THEN credit ELSE 0 END)::text AS h_credit \
             FROM ( \
               SELECT 'baseline' AS src, account_id, account_number, \
                      functional_currency AS currency, \
                      functional_debit AS debit, functional_credit AS credit \
               FROM simulation_baseline_lines WHERE scenario_id = $1::uuid \
               UNION ALL \
               SELECT 'hypo', account_id, account_number, functional_currency, \
                      functional_debit, functional_credit \
               FROM simulation_journal_lines WHERE scenario_id = $1::uuid \
             ) t \
             GROUP BY account_id, account_number, currency \
             ORDER BY account_number, currency",
            vec![scenario_id.to_string().into()],
        ))
        .await?;
    let mut folded = Vec::with_capacity(rows.len());
    for r in &rows {
        folded.push(FoldRow {
            account_id: req_uuid(r, "account_id")?,
            account_number: req_str(r, "account_number")?,
            currency: req_str(r, "currency")?,
            baseline_debit: req_decimal(r, "b_debit")?,
            baseline_credit: req_decimal(r, "b_credit")?,
            hypothetical_debit: req_decimal(r, "h_debit")?,
            hypothetical_credit: req_decimal(r, "h_credit")?,
        });
    }

    let mut accounts = Vec::with_capacity(folded.len());
    let mut total_baseline_d = rust_decimal::Decimal::ZERO;
    let mut total_baseline_c = rust_decimal::Decimal::ZERO;
    let mut total_hypo_d = rust_decimal::Decimal::ZERO;
    let mut total_hypo_c = rust_decimal::Decimal::ZERO;
    for f in &folded {
        let baseline_net = f.baseline_debit - f.baseline_credit;
        let scenario_net =
            (f.baseline_debit + f.hypothetical_debit) - (f.baseline_credit + f.hypothetical_credit);
        let delta = f.hypothetical_debit - f.hypothetical_credit;
        total_baseline_d += f.baseline_debit;
        total_baseline_c += f.baseline_credit;
        total_hypo_d += f.hypothetical_debit;
        total_hypo_c += f.hypothetical_credit;
        accounts.push(json!({
            "account_id": f.account_id.to_string(),
            "account_number": f.account_number,
            "currency": f.currency,
            "baseline_net": format_money(&baseline_net),
            "baseline_debit": format_money(&f.baseline_debit),
            "baseline_credit": format_money(&f.baseline_credit),
            "scenario_net": format_money(&scenario_net),
            "hypothetical_debit": format_money(&f.hypothetical_debit),
            "hypothetical_credit": format_money(&f.hypothetical_credit),
            "delta": format_money(&delta),
        }));
    }
    Ok(json!({
        "accounts": accounts,
        "totals": {
            "baseline_debits": format_money(&total_baseline_d),
            "baseline_credits": format_money(&total_baseline_c),
            "baseline_net": format_money(&(total_baseline_d - total_baseline_c)),
            "hypothetical_debits": format_money(&total_hypo_d),
            "hypothetical_credits": format_money(&total_hypo_c),
            "delta_net": format_money(&(total_hypo_d - total_hypo_c)),
            "scenario_net": format_money(&(
                (total_baseline_d + total_hypo_d) - (total_baseline_c + total_hypo_c)
            )),
        },
        "disclosure": SCENARIO_DISCLOSURE,
    }))
}
