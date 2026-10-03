//! `sme.money_snapshot` — the home money projection (handoff §25/C08,
//! FIN-013): cash position, AR/AP outstanding, overdue splits, and the
//! advance accounts' balances — every figure per currency, every figure
//! carrying source metadata naming the accounts/tables that fed it, and
//! every unmapped role surfacing as a typed gap rather than a guessed
//! account.

use std::collections::{BTreeSet, HashMap};

use rust_decimal::Decimal;
use sea_orm::DatabaseTransaction;
use serde_json::json;
use uuid::Uuid;

use crate::finance::commercial::master_data::account_roles;
use crate::finance::commercial::master_data::types::AccountRole;

use super::error::SmeReportError;
use super::fold;
use super::rows;
use super::service;
use super::snapshot as snap;
use super::types::{
    MoneyFigure, MoneySnapshot, MoneySnapshotSpec, ReportSide, SnapshotToken, TypedGap,
};

/// Resolved advance-account GL legs per `(side, currency)` — `None` is
/// the typed-gap marker (role mapped to no account in this scope).
type AdvGlMap = HashMap<(ReportSide, String), Option<(Uuid, Decimal, Decimal)>>;

/// Run the projection inside an already-pinned snapshot transaction.
pub async fn run(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    book_id: Uuid,
    spec: MoneySnapshotSpec,
) -> Result<serde_json::Value, SmeReportError> {
    let as_of = spec.as_of.to_db_string();
    let cutoff = service::fresh_cutoff(tx, &as_of).await?;
    let token = SnapshotToken::parse(&cutoff.snapshot)
        .ok_or_else(|| SmeReportError::dependency("snapshot_cutoff_decode"))?;

    let mut figures: Vec<MoneyFigure> = Vec::new();
    let mut gaps: Vec<TypedGap> = Vec::new();

    // ---- subledger folds (one grouped pass per side) ----------------
    // SQL-side grouping keeps the projection bounded: residual + overdue
    // split land as (currency × overdue) rows, never one row per item.
    let mut ar_residual: HashMap<String, Decimal> = HashMap::new();
    let mut ar_overdue: HashMap<String, Decimal> = HashMap::new();
    let mut ap_residual: HashMap<String, Decimal> = HashMap::new();
    let mut ap_overdue: HashMap<String, Decimal> = HashMap::new();
    let mut item_counts: HashMap<(ReportSide, String), i64> = HashMap::new();
    for side in [ReportSide::Receivable, ReportSide::Payable] {
        let grouped = rows::items_residual_groups(
            tx,
            side,
            &entity_id,
            &token,
            Some(book_id),
            None,
            spec.currency.as_deref(),
            &as_of,
            None,
            false,
        )
        .await?;
        for (cur, bkt, sum, n) in grouped {
            let (residual_map, overdue_map) = match side {
                ReportSide::Receivable => (&mut ar_residual, &mut ar_overdue),
                ReportSide::Payable => (&mut ap_residual, &mut ap_overdue),
            };
            *residual_map.entry(cur.clone()).or_default() += sum;
            if bkt == 1 {
                *overdue_map.entry(cur.clone()).or_default() += sum;
            }
            *item_counts.entry((side, cur)).or_insert(0) += n;
        }
    }

    // ---- settlement-held totals per (side, currency) ----------------
    // `reversed_in_snapshot` only accelerates the release lookup: a
    // settlement reversed after the captured snapshot finds no visible
    // release facts and keeps its held residual — the snapshot decides,
    // not the flag.

    // Parked cash (receipt/payment kind) backs the advance accounts;
    // note-kind held is a distinct figure — it lives inside control.
    let mut cash_held: HashMap<(ReportSide, String), Decimal> = HashMap::new();
    let mut note_held: HashMap<(ReportSide, String), Decimal> = HashMap::new();
    let mut held_counts: HashMap<(ReportSide, String), i64> = HashMap::new();
    for side in [ReportSide::Receivable, ReportSide::Payable] {
        let settlements = rows::book_settlements(
            tx,
            side,
            &entity_id,
            &token,
            &book_id,
            spec.currency.as_deref(),
            None,
        )
        .await?;
        let ids: Vec<Uuid> = settlements.iter().map(|s| s.settlement_id).collect();
        let allocs = rows::allocations_for(tx, side, &entity_id, &token, &ids, false).await?;
        let net = fold::applies_net_by_settlement(&allocs, &as_of);
        let consumes = rows::settlement_consumes(tx, side, &entity_id, &token, &ids).await?;
        let mut consumed: HashMap<Uuid, Decimal> = HashMap::new();
        for c in &consumes {
            if fold::date_le(&c.accounting_date, &as_of) {
                *consumed.entry(c.settlement_id).or_default() += c.amount;
            }
        }
        let reversed: Vec<fold::EvSettlement> = settlements
            .iter()
            .filter(|s| s.reversed_in_snapshot)
            .cloned()
            .collect();
        let releases = rows::settlement_releases(tx, &entity_id, &token, side, &reversed).await?;
        let rel_by: HashMap<Uuid, fold::SettlementRelease> = releases
            .iter()
            .map(|r| {
                (
                    r.settlement_id,
                    fold::clamped_release(r, &allocs, &consumes),
                )
            })
            .collect();
        for s in &settlements {
            if fold::date_lt(&as_of, &s.accounting_date) {
                continue; // settlement materializes after the cutoff
            }
            let held = fold::held_at(
                s,
                *net.get(&s.settlement_id).unwrap_or(&Decimal::ZERO),
                *consumed.get(&s.settlement_id).unwrap_or(&Decimal::ZERO),
                rel_by.get(&s.settlement_id),
                &as_of,
            );
            let key = (side, s.currency.clone());
            let is_note = s.kind == rows::note_settlement_kind(side);
            if is_note {
                *note_held.entry(key.clone()).or_default() += held;
            } else {
                *cash_held.entry(key.clone()).or_default() += held;
            }
            if held != Decimal::ZERO {
                *held_counts.entry(key.clone()).or_insert(0) += 1;
            }
        }
    }

    // ---- currencies in scope ---------------------------------------
    // spec.currency narrows the projection to a singleton — every source
    // fold (subledger, held, GL) is gated by it, never widened after.
    let want = |c: &str| spec.currency.as_deref().map(|w| w == c).unwrap_or(true);
    let mut currencies: BTreeSet<String> = BTreeSet::new();
    for k in ar_residual.keys().chain(ap_residual.keys()) {
        if want(k) {
            currencies.insert(k.clone());
        }
    }
    for (_, c) in cash_held.keys().chain(note_held.keys()) {
        if want(c) {
            currencies.insert(c.clone());
        }
    }
    if let Some(c) = &spec.currency {
        if currencies.is_empty() {
            currencies.insert(c.clone());
        }
    }

    // ---- GL legs ----------------------------------------------------
    // cash position: the union of funding accounts money events used —
    // the only declared cash source set (no chart-name inference).
    let funding = rows::funding_accounts(tx, &entity_id, &token, &book_id).await?;
    let funding_ids: Vec<Uuid> = funding.iter().map(|(a, _)| *a).collect();
    let funding_names: HashMap<Uuid, String> = funding.into_iter().collect();
    let cash_bal = rows::journal_balances(
        tx,
        &entity_id,
        &token,
        &book_id,
        &funding_ids,
        &as_of,
        false,
    )
    .await?;
    let mut cash_by: HashMap<String, (Decimal, Decimal, Vec<Uuid>)> = HashMap::new();
    for (account, cur, bal, fbal, _n) in cash_bal {
        if !want(&cur) {
            continue;
        }
        let e = cash_by
            .entry(cur)
            .or_insert((Decimal::ZERO, Decimal::ZERO, vec![]));
        e.0 += bal;
        e.1 += fbal;
        e.2.push(account);
    }
    for c in cash_by.keys() {
        currencies.insert(c.clone());
    }

    // advance accounts per currency — resolved via account_role_mappings
    // only; unmapped = typed gap.
    let mut adv_gl: AdvGlMap = HashMap::new();
    for side in [ReportSide::Receivable, ReportSide::Payable] {
        let role = match side {
            ReportSide::Receivable => AccountRole::CustomerAdvance,
            ReportSide::Payable => AccountRole::VendorAdvance,
        };
        for c in &currencies {
            match account_roles::resolve_account(tx, book_id, role, Some(c)).await? {
                Some(account) => {
                    let bal = rows::journal_balances(
                        tx,
                        &entity_id,
                        &token,
                        &book_id,
                        &[account],
                        &as_of,
                        side == ReportSide::Receivable, // advance is credit-normal on AR
                    )
                    .await?;
                    let (b, f) = bal
                        .iter()
                        .find(|(_, cur, _, _, _)| cur == c)
                        .map(|(_, _, b, f, _)| (*b, *f))
                        .unwrap_or((Decimal::ZERO, Decimal::ZERO));
                    adv_gl.insert((side, c.clone()), Some((account, b, f)));
                }
                None => {
                    adv_gl.insert((side, c.clone()), None);
                    if cash_held
                        .get(&(side, c.clone()))
                        .copied()
                        .unwrap_or_default()
                        != Decimal::ZERO
                    {
                        gaps.push(TypedGap {
                            side: Some(side),
                            currency: Some(c.clone()),
                            role: role.as_str().to_string(),
                            scope: "money_snapshot.advance_gl".to_string(),
                            reason: format!("account_role:{}", role.as_str()),
                        });
                    }
                }
            }
        }
    }

    // ---- emit figures ----------------------------------------------
    for c in &currencies {
        if let Some((bal, fbal, accounts)) = cash_by.get(c) {
            figures.push(MoneyFigure {
                key: "cash_position".to_string(),
                currency: c.clone(),
                amount: *bal,
                functional_amount: if fbal != bal { Some(*fbal) } else { None },
                source: json!({
                    "accounts": accounts.iter().map(|a| json!({
                        "account_id": a.to_string(),
                        "account_number": funding_names.get(a).cloned().unwrap_or_default(),
                    })).collect::<Vec<_>>(),
                    "basis": "book_journal_lines:funding_accounts",
                }),
            });
        }
        let ar = ar_residual.get(c).copied().unwrap_or_default();
        figures.push(MoneyFigure {
            key: "ar_outstanding".to_string(),
            currency: c.clone(),
            amount: ar,
            functional_amount: None,
            source: json!({
                "basis": "ar_open_items+ar_allocation_events",
                "item_count": item_counts
                    .get(&(ReportSide::Receivable, c.clone()))
                    .copied()
                    .unwrap_or(0),
            }),
        });
        figures.push(MoneyFigure {
            key: "ar_overdue".to_string(),
            currency: c.clone(),
            amount: ar_overdue.get(c).copied().unwrap_or_default(),
            functional_amount: None,
            source: json!({"basis": "ar_open_items.due_date < as_of"}),
        });
        let ap = ap_residual.get(c).copied().unwrap_or_default();
        figures.push(MoneyFigure {
            key: "ap_outstanding".to_string(),
            currency: c.clone(),
            amount: ap,
            functional_amount: None,
            source: json!({
                "basis": "ap_open_items+ap_allocation_events",
                "item_count": item_counts
                    .get(&(ReportSide::Payable, c.clone()))
                    .copied()
                    .unwrap_or(0),
            }),
        });
        figures.push(MoneyFigure {
            key: "ap_overdue".to_string(),
            currency: c.clone(),
            amount: ap_overdue.get(c).copied().unwrap_or_default(),
            functional_amount: None,
            source: json!({"basis": "ap_open_items.due_date < as_of"}),
        });
        for side in [ReportSide::Receivable, ReportSide::Payable] {
            let key = (side, c.clone());
            let label = match side {
                ReportSide::Receivable => "customer_advance",
                ReportSide::Payable => "vendor_advance",
            };
            figures.push(MoneyFigure {
                key: format!("{label}_held"),
                currency: c.clone(),
                amount: cash_held.get(&key).copied().unwrap_or_default(),
                functional_amount: None,
                source: json!({
                    "basis": format!("{}_settlement_sources held residual",
                                     side.as_str().to_lowercase()),
                    "settlement_count": held_counts.get(&key).copied().unwrap_or(0),
                }),
            });
            if let Some(Some((account, bal, fbal))) = adv_gl.get(&key) {
                figures.push(MoneyFigure {
                    key: format!("{label}_gl"),
                    currency: c.clone(),
                    amount: *bal,
                    functional_amount: if fbal != bal { Some(*fbal) } else { None },
                    source: json!({
                        "account_id": account.to_string(),
                        "basis": "book_journal_lines:account_role",
                    }),
                });
            }
            // note-kind held — sits inside control, reported separately.
            figures.push(MoneyFigure {
                key: format!("{label}_note_held"),
                currency: c.clone(),
                amount: note_held.get(&key).copied().unwrap_or_default(),
                functional_amount: None,
                source: json!({
                    "basis": "note settlements held residual (inside control account)",
                }),
            });
        }
    }

    Ok(render(&MoneySnapshot {
        read_cutoff: cutoff,
        book_id,
        as_of,
        figures,
        gaps,
    }))
}

fn render(r: &MoneySnapshot) -> serde_json::Value {
    json!({
        "report": "sme.money_snapshot",
        "read_cutoff": snap::cutoff_json(&r.read_cutoff),
        "book_id": r.book_id.to_string(),
        "as_of": r.as_of,
        "figures": r.figures.iter().map(|f| json!({
            "key": f.key,
            "currency": f.currency,
            "amount": crate::render::format_money(&f.amount),
            "functional_amount": f.functional_amount
                .map(|v| crate::render::format_money(&v)),
            "source": f.source,
        })).collect::<Vec<_>>(),
        "gaps": r.gaps.iter().map(service::gap_json).collect::<Vec<_>>(),
    })
}
