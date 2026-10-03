//! `sme.control_tie_out` — subledger/GL reconciliation at `as_of`
//! (§25/C08): for each side × currency × control account the report
//! exposes the journal balance, the expected control total folded from
//! the event spine, and the difference (zero for a clean book).
//!
//! * The GL leg sums `book_journal_lines` on the accounts the subledger
//!   actually stamped on items (plus role-mapped accounts), signed
//!   debit-normal for AR / credit-normal for AP — never inferred from
//!   account names.
//! * The subledger leg is `Σ item_residual(as_of) − Σ note_held(as_of)`:
//!   open-item residuals for the stamped control account, minus the
//!   residual still held by note settlements (`CREDIT_NOTE` on AR /
//!   `DEBIT_NOTE` on AP — a note's control leg posts at issue, so its
//!   remaining credit already lives inside the account). Receipts and
//!   payments hold their residual in the advance accounts — deliberately
//!   outside control — so they never distort this row.
//! * Every item stamps the control account resolved at issue; a later
//!   remapping changes which accounts are named by the role lookup but
//!   never moves the past — stamped accounts keep the divergence
//!   honest.

use std::collections::{BTreeMap, HashMap};

use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DatabaseTransaction};
use serde_json::json;
use uuid::Uuid;

use crate::finance::commercial::master_data::account_roles;
use crate::finance::commercial::master_data::types::AccountRole;

use super::error::SmeReportError;
use super::fold;
use super::rows;
use super::service;
use super::snapshot as snap;
use super::types::{ControlTieOut, ReportSide, SnapshotToken, TieOutRow, TieOutSpec, TypedGap};

fn control_role(side: ReportSide) -> AccountRole {
    match side {
        ReportSide::Receivable => AccountRole::ArControl,
        ReportSide::Payable => AccountRole::ApControl,
    }
}

/// Run the control tie-out inside an already-pinned snapshot transaction.
pub async fn run(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    book_id: Uuid,
    spec: TieOutSpec,
) -> Result<serde_json::Value, SmeReportError> {
    let as_of = spec.as_of.to_db_string();
    let cutoff = service::fresh_cutoff(tx, &as_of).await?;
    let token = SnapshotToken::parse(&cutoff.snapshot)
        .ok_or_else(|| SmeReportError::dependency("snapshot_cutoff_decode"))?;

    let mut rows_out: Vec<TieOutRow> = Vec::new();
    let mut gaps: Vec<TypedGap> = Vec::new();

    for side in [ReportSide::Receivable, ReportSide::Payable] {
        let credit_normal = side == ReportSide::Payable;
        let role = control_role(side);

        // 1) account universe = stamped ∪ role-mapped.
        let stamped =
            rows::stamped_control_accounts(tx, side, &entity_id, &token, &book_id).await?;
        let mappings = rows::role_mappings(tx, &entity_id, &token, &book_id).await?;
        let mut account_numbers: HashMap<Uuid, String> = stamped.iter().cloned().collect();
        for (r, _cur, account) in &mappings {
            if r == role.as_str() {
                // number resolved lazily — join chart when rendering.
                account_numbers.entry(*account).or_default();
            }
        }
        let mut universe: Vec<Uuid> = account_numbers.keys().copied().collect();

        // 2) currencies in scope for this side — the union of every
        //    currency the subledger touched, including closed items and
        //    note settlements: a fully-paid invoice's postings still
        //    reconcile, and a note-only currency still deserves its
        //    account-mapping check. `include_zero` lifts the
        //    residual>0 gate for the universe pass.
        let item_groups = rows::items_residual_groups(
            tx,
            side,
            &entity_id,
            &token,
            Some(book_id),
            None,
            spec.currency.as_deref(),
            &as_of,
            None,
            true,
        )
        .await?;
        let mut currencies: std::collections::BTreeSet<String> =
            item_groups.iter().map(|(c, _, _, _)| c.clone()).collect();

        // note-kind settlements — folded before the universe is fixed
        // so note-stamped control accounts and note currencies widen it.
        let note_kind = rows::note_settlement_kind(side);
        // party=None (whole-book fold) → settlements via a dedicated
        // read (items can't reach note-kind sources, so fetch per book).
        let notes = rows::book_settlements(
            tx,
            side,
            &entity_id,
            &token,
            &book_id,
            spec.currency.as_deref(),
            Some(note_kind),
        )
        .await?;
        for s in &notes {
            currencies.insert(s.currency.clone());
        }
        let settlement_ids: Vec<Uuid> = notes.iter().map(|s| s.settlement_id).collect();
        // Control-side legs of each note's issue journal — unbounded by
        // the universe: a note journalled against a remapped or
        // never-item-stamped account widens the universe instead of
        // vanishing. Ambiguous journals (>1 control-side account) emit
        // a typed gap rather than a guessed attribution.
        let note_accounts =
            rows::note_control_accounts(tx, side, &entity_id, &token, &settlement_ids).await?;
        // Ambiguity resolution prefers legs already stamped on items —
        // the subledger's own choice — and never guesses otherwise.
        let stamped: std::collections::HashSet<Uuid> = universe.iter().copied().collect();
        let mut legs_by: HashMap<Uuid, Vec<Uuid>> = HashMap::new();
        for (sid, account) in &note_accounts {
            legs_by.entry(*sid).or_default().push(*account);
            if !universe.contains(account) {
                universe.push(*account);
                account_numbers.entry(*account).or_default();
            }
        }
        let mut note_account: HashMap<Uuid, Uuid> = HashMap::new();
        for (sid, legs) in &legs_by {
            let attributed = match legs.len() {
                1 => Some(legs[0]),
                _ => {
                    let preferred: Vec<Uuid> = legs
                        .iter()
                        .copied()
                        .filter(|a| stamped.contains(a))
                        .collect();
                    match preferred.len() {
                        1 => Some(preferred[0]),
                        _ => {
                            gaps.push(TypedGap {
                                side: Some(side),
                                currency: notes
                                    .iter()
                                    .find(|n| n.settlement_id == *sid)
                                    .map(|n| n.currency.clone()),
                                role: role.as_str().to_string(),
                                scope: "control_tie_out.note_control_leg".to_string(),
                                reason: format!("ambiguous_control_leg:{sid}"),
                            });
                            None
                        }
                    }
                }
            };
            if let Some(a) = attributed {
                note_account.insert(*sid, a);
            }
        }

        // mapped account per currency — unmapped role = typed gap.
        let mut mapped_for: HashMap<String, Uuid> = HashMap::new();
        for c in &currencies {
            match account_roles::resolve_account(tx, book_id, role, Some(c)).await? {
                Some(a) => {
                    mapped_for.insert(c.clone(), a);
                    if !universe.contains(&a) {
                        universe.push(a);
                        account_numbers.entry(a).or_default();
                    }
                }
                None => gaps.push(TypedGap {
                    side: Some(side),
                    currency: Some(c.clone()),
                    role: role.as_str().to_string(),
                    scope: "control_tie_out".to_string(),
                    reason: format!("account_role:{}", role.as_str()),
                }),
            }
        }
        if universe.is_empty() && currencies.is_empty() {
            continue; // no facts on this side — nothing to reconcile.
        }

        // 3) GL balances over the universe.
        let gl = rows::journal_balances(
            tx,
            &entity_id,
            &token,
            &book_id,
            &universe,
            &as_of,
            credit_normal,
        )
        .await?;
        let gl_by: HashMap<(Uuid, String), (Decimal, Decimal, i64)> = gl
            .into_iter()
            .map(|(a, c, b, f, n)| ((a, c), (b, f, n)))
            .collect();

        // 4) subledger residual per (account, currency) — grouped
        //    SQL-side; the report never pulls one row per item.
        let mut residual_by: HashMap<(Uuid, String), Decimal> = HashMap::new();
        for (account, cur, residual) in rows::items_residual_by_account(
            tx,
            side,
            &entity_id,
            &token,
            Some(book_id),
            spec.currency.as_deref(),
            &as_of,
        )
        .await?
        {
            *residual_by.entry((account, cur)).or_default() += residual;
        }

        // 5) note-kind settlements held, attributed to the account their
        //    issue journal's control leg touched.
        let note_allocs =
            rows::allocations_for(tx, side, &entity_id, &token, &settlement_ids, false).await?;
        let net_settle = fold::applies_net_by_settlement(&note_allocs, &as_of);
        let consumed =
            rows::settlement_consumes(tx, side, &entity_id, &token, &settlement_ids).await?;
        let mut consumed_at: HashMap<Uuid, Decimal> = HashMap::new();
        for c in &consumed {
            if fold::date_le(&c.accounting_date, &as_of) {
                *consumed_at.entry(c.settlement_id).or_default() += c.amount;
            }
        }
        let reversed: Vec<super::fold::EvSettlement> = notes
            .iter()
            .filter(|s| s.reversed_in_snapshot)
            .cloned()
            .collect();
        let releases = rows::settlement_releases(tx, &entity_id, &token, side, &reversed).await?;
        let rel_by: HashMap<Uuid, super::fold::SettlementRelease> = releases
            .iter()
            .map(|r| {
                (
                    r.settlement_id,
                    fold::clamped_release(r, &note_allocs, &consumed),
                )
            })
            .collect();
        let mut note_held: HashMap<Uuid, Decimal> = HashMap::new();
        let mut note_currency: HashMap<Uuid, String> = HashMap::new();
        for s in &notes {
            let held = fold::held_at(
                s,
                *net_settle.get(&s.settlement_id).unwrap_or(&Decimal::ZERO),
                *consumed_at.get(&s.settlement_id).unwrap_or(&Decimal::ZERO),
                rel_by.get(&s.settlement_id),
                &as_of,
            );
            note_held.insert(s.settlement_id, held);
            note_currency.insert(s.settlement_id, s.currency.clone());
        }
        let mut held_by: HashMap<(Uuid, String), Decimal> = HashMap::new();
        for (sid, account) in &note_account {
            let cur = note_currency.get(sid).cloned().unwrap_or_default();
            *held_by.entry((*account, cur)).or_default() += note_held[sid];
        }

        // 6) emit rows keyed (account, currency) — union of subledger
        //    and GL presence.
        let mut keys: BTreeMap<(Uuid, String), ()> = BTreeMap::new();
        for k in residual_by.keys().chain(held_by.keys()).chain(gl_by.keys()) {
            if spec.currency.as_deref().map(|c| k.1 == c).unwrap_or(true) {
                keys.insert(k.clone(), ());
            }
        }
        // resolve account numbers for mapped-only accounts.
        fill_account_numbers(tx, &entity_id, &token, &mut account_numbers).await?;
        for ((account, currency), _) in keys {
            let (gl_balance, functional, gl_n) = gl_by
                .get(&(account, currency.clone()))
                .copied()
                .unwrap_or((Decimal::ZERO, Decimal::ZERO, 0));
            let residual = residual_by
                .get(&(account, currency.clone()))
                .copied()
                .unwrap_or_default();
            let held = held_by
                .get(&(account, currency.clone()))
                .copied()
                .unwrap_or_default();
            let expected = residual - held;
            let difference = gl_balance - expected;
            rows_out.push(TieOutRow {
                side,
                currency,
                account_id: account,
                account_number: account_numbers.get(&account).cloned().unwrap_or_default(),
                gl_balance,
                gl_line_count: gl_n,
                subledger_residual: residual,
                settlement_held: held,
                expected,
                difference,
                functional_gl_balance: if functional != gl_balance {
                    Some(functional)
                } else {
                    None
                },
            });
        }
    }

    let report = ControlTieOut {
        read_cutoff: cutoff,
        book_id,
        as_of,
        rows: rows_out,
        gaps,
    };
    Ok(render(&report))
}

/// Fill `account_numbers` for accounts that never stamped an item —
/// reads `chart_of_accounts` under the same snapshot.
async fn fill_account_numbers(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    token: &SnapshotToken,
    numbers: &mut HashMap<Uuid, String>,
) -> Result<(), SmeReportError> {
    let missing: Vec<Uuid> = numbers
        .iter()
        .filter(|(_, v)| v.is_empty())
        .map(|(k, _)| *k)
        .collect();
    if missing.is_empty() {
        return Ok(());
    }
    let id_list = missing
        .iter()
        .map(|u| format!("'{}'::uuid", u))
        .collect::<Vec<_>>()
        .join(",");
    let mut params: Vec<sea_orm::Value> = vec![entity_id.to_string().into()];
    snap::push_visibility_params(&mut params, token);
    let sql = format!(
        "SELECT a.id::text AS id, a.account_number FROM chart_of_accounts a \
         WHERE a.id IN ({id_list}) AND {vis}",
        id_list = id_list,
        vis = snap::visibility_bound("a", 2, 3, "chart_of_accounts", "id", false),
    );
    let rows = tx
        .query_all(super::rowutil::stmt(&sql, params))
        .await
        .map_err(SmeReportError::storage)?;
    for r in &rows {
        let id: Uuid = super::rowutil::req_str(r, "id")?
            .parse()
            .map_err(|_| SmeReportError::dependency("account_id_decode"))?;
        numbers.insert(id, super::rowutil::req_str(r, "account_number")?);
    }
    Ok(())
}

fn render(r: &ControlTieOut) -> serde_json::Value {
    json!({
        "report": "sme.control_tie_out",
        "read_cutoff": snap::cutoff_json(&r.read_cutoff),
        "book_id": r.book_id.to_string(),
        "as_of": r.as_of,
        "rows": r.rows.iter().map(|row| json!({
            "side": row.side.as_str(),
            "currency": row.currency,
            "account_id": row.account_id.to_string(),
            "account_number": row.account_number,
            "gl_balance": crate::render::format_money(&row.gl_balance),
            "gl_line_count": row.gl_line_count,
            "subledger_residual": crate::render::format_money(&row.subledger_residual),
            "settlement_held": crate::render::format_money(&row.settlement_held),
            "expected": crate::render::format_money(&row.expected),
            "difference": crate::render::format_money(&row.difference),
            "functional_gl_balance": row.functional_gl_balance
                .map(|v| crate::render::format_money(&v)),
        })).collect::<Vec<_>>(),
        "gaps": r.gaps.iter().map(service::gap_json).collect::<Vec<_>>(),
        "clean": r.rows.iter().all(|row| row.difference == Decimal::ZERO)
            && r.gaps.is_empty(),
    })
}
