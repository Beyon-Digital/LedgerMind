//! `sme.statement` — per-party statement for `(from, to]`: opening
//! balance, chronological document/payment/correction lines, closing
//! balance, all folded from the `ar_`/`ap_` event spine — never from
//! mutable header state (§25/C08).
//!
//! The position algebra is the statement's contract: for party P in
//! currency C at time t, `position(P, C, t) = Σ item_residual(t) −
//! Σ settlement_held(t)`. Lines are exactly the position deltas —
//! `opening + Σ lines = closing` holds by construction, not by fiat:
//!
//! * item materializes at `posted_date` — `+original`
//! * settlement source materializes at `accounting_date` — `−declared`
//! * allocation apply/reversal — position-neutral narrative (`0`)
//! * refund/chargeback consumes residual — `+consumed`
//! * settlement terminalizes `REVERSED` — `+held_at_release`
//!
//! Paging is keyset-equivalent: the party's bounded fact set is fetched
//! under one snapshot token, lines sort on `(accounting_date, class,
//! ref)`, and the cursor carries `last_key` + the snapshot.

use std::collections::{BTreeMap, HashMap};

use rust_decimal::Decimal;
use sea_orm::DatabaseTransaction;
use serde_json::json;
use uuid::Uuid;

use super::error::SmeReportError;
use super::fold::{self, EvAlloc, EvConsume, EvItem, EvSettlement, SettlementRelease};
use super::rows;
use super::service;
use super::snapshot as snap;
use super::types::{
    cursor, CursorToken, PartyStatement, PositionComponents, ReportSide, SnapshotToken,
    StatementLine, StatementLineKind, StatementReport, StatementSpec,
};

fn report_name(side: ReportSide) -> &'static str {
    match side {
        ReportSide::Receivable => "sme.statement:customer",
        ReportSide::Payable => "sme.statement:vendor",
    }
}

/// Intermediate line record — `(date, rank, group, sort_ref)` is the
/// global keyset key; `sort_ref` is the fact's identity uuid rendered
/// as text and `group` the `(book|currency)` statement it belongs to —
/// merged across groups the key stays unique, so one shared cursor
/// walks every statement's stream without skipping.
struct Pending {
    line: StatementLine,
    rank: u8,
    sort_ref: String,
    group: String,
}

impl Pending {
    fn key(&self) -> String {
        format!(
            "{}|{}|{}|{}",
            self.line.accounting_date, self.rank, self.group, self.sort_ref
        )
    }
}

/// `as_of − 1 day` for strict `< from` opening folds.
fn pred(day: &str) -> Result<String, SmeReportError> {
    let d = chrono::NaiveDate::parse_from_str(day, "%Y-%m-%d")
        .map_err(|_| SmeReportError::forbidden("date_malformed"))?;
    Ok((d - chrono::Duration::days(1))
        .format("%Y-%m-%d")
        .to_string())
}

/// Run the statement inside an already-pinned snapshot transaction.
pub async fn run(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    book_id: Option<Uuid>,
    side: ReportSide,
    spec: StatementSpec,
) -> Result<serde_json::Value, SmeReportError> {
    let from = spec.from.to_db_string();
    let to = spec.to.to_db_string();
    if !fold::date_le(&from, &to) {
        return Err(SmeReportError::forbidden("range_inverted"));
    }
    let open_at = pred(&from)?;
    let filter_fp = rows::fingerprint(&[
        &entity_id.to_string(),
        &spec.party_id.to_string(),
        &book_id.map(|b| b.to_string()).unwrap_or_default(),
        spec.currency.as_deref().unwrap_or(""),
        &from,
        &to,
        side.as_str(),
    ]);

    let (token, last_key, offset_hint, cutoff) = match spec.cursor.as_deref() {
        Some(raw) => {
            let tok = service::use_cursor(raw, report_name(side), &filter_fp)?;
            (
                tok.snapshot.clone(),
                Some(tok.last_key.clone()),
                tok.offset_hint,
                snap::cutoff_for_token(&tok.snapshot, &to),
            )
        }
        None => {
            let c = service::fresh_cutoff(tx, &to).await?;
            let token = SnapshotToken::parse(&c.snapshot)
                .ok_or_else(|| SmeReportError::dependency("snapshot_cutoff_decode"))?;
            (token, None, 0, c)
        }
    };

    // Fact set: items + settlements + allocation spine + residual
    // consumes + release companions — five statements total regardless
    // of page position (§20).
    let items = rows::party_items(
        tx,
        side,
        &entity_id,
        &token,
        &spec.party_id,
        book_id,
        spec.currency.as_deref(),
    )
    .await?;
    let settlements = rows::party_settlements(
        tx,
        side,
        &entity_id,
        &token,
        &spec.party_id,
        book_id,
        spec.currency.as_deref(),
    )
    .await?;
    let item_ids: Vec<Uuid> = items.iter().map(|i| i.open_item_id).collect();
    let settlement_ids: Vec<Uuid> = settlements.iter().map(|s| s.settlement_id).collect();
    let allocs = rows::allocations_for(tx, side, &entity_id, &token, &item_ids, true).await?;
    let consumes = rows::settlement_consumes(tx, side, &entity_id, &token, &settlement_ids).await?;
    let reversed: Vec<EvSettlement> = settlements
        .iter()
        .filter(|s| s.reversed_in_snapshot)
        .cloned()
        .collect();
    let mut releases = rows::settlement_releases(tx, &entity_id, &token, side, &reversed).await?;
    // Fallback: a settlement flagged REVERSED with no companion facts is
    // a data smell — release at its own accounting_date so the position
    // doesn't silently retain dead residual.
    for s in &reversed {
        if !releases.iter().any(|r| r.settlement_id == s.settlement_id) {
            releases.push(SettlementRelease {
                settlement_id: s.settlement_id,
                date: s.accounting_date.clone(),
                journal_id: None,
                correction_id: None,
            });
        }
    }

    let item_book: HashMap<Uuid, Uuid> =
        items.iter().map(|i| (i.open_item_id, i.book_id)).collect();
    // A settlement's book falls back to the book of the first item it
    // touches (receipt settlements may materialize book_id = NULL).
    let mut settlement_book: HashMap<Uuid, Uuid> = HashMap::new();
    for s in &settlements {
        if let Some(b) = s.book_id {
            settlement_book.insert(s.settlement_id, b);
        }
    }
    for e in &allocs {
        if let Some(b) = item_book.get(&e.open_item_id) {
            settlement_book.entry(e.settlement_id).or_insert(*b);
        }
    }

    // Partition by (book, currency) — statements never cross currencies
    // and a party may have facts in several books.
    let mut groups: BTreeMap<(Uuid, String), Group> = BTreeMap::new();
    for i in &items {
        groups
            .entry((i.book_id, i.currency.clone()))
            .or_default()
            .items
            .push(i.clone());
    }
    for s in &settlements {
        if let Some(b) = settlement_book.get(&s.settlement_id) {
            groups
                .entry((*b, s.currency.clone()))
                .or_default()
                .settlements
                .push(s.clone());
        }
    }
    let item_cur: HashMap<Uuid, (Uuid, String)> = items
        .iter()
        .map(|i| (i.open_item_id, (i.book_id, i.currency.clone())))
        .collect();
    for e in &allocs {
        if let Some(key) = item_cur.get(&e.open_item_id) {
            groups
                .entry(key.clone())
                .or_default()
                .allocs
                .push(e.clone());
        }
    }
    let settle_key: HashMap<Uuid, (Uuid, String)> = settlements
        .iter()
        .filter_map(|s| {
            settlement_book
                .get(&s.settlement_id)
                .map(|b| (s.settlement_id, (*b, s.currency.clone())))
        })
        .collect();
    for c in &consumes {
        if let Some(key) = settle_key.get(&c.settlement_id) {
            groups
                .entry(key.clone())
                .or_default()
                .consumes
                .push(c.clone());
        }
    }

    let limit = spec.limit.clamp(1, 200);
    let mut statements = Vec::new();
    let mut merged: Vec<(usize, Pending)> = Vec::new();
    for ((book, currency), g) in groups {
        let (statement, pending) = build_statement(
            book,
            &currency,
            &spec.party_id,
            &open_at,
            &from,
            &to,
            g,
            &releases,
            last_key.as_deref(),
        );
        let idx = statements.len();
        merged.extend(pending.into_iter().map(|p| (idx, p)));
        statements.push(statement);
    }

    // Page/merge invariants: ONE global keyset over the union of every
    // (book, currency) line stream — the composite key's group segment
    // keeps currencies separated inside the order, and the shared limit
    // guarantees every unemitted pending sorts strictly after the last
    // emitted one (a per-statement cursor would strand earlier-sorting
    // lines in the other groups).
    merged.sort_by_key(|a| a.1.key());
    let has_more = merged.len() as i64 > limit;
    let emit_upto = merged.len().min(limit as usize);
    let last_emitted_key = if has_more {
        merged.get(emit_upto - 1).map(|(_, p)| p.key())
    } else {
        None
    };
    let mut emitted_per: Vec<usize> = vec![0; statements.len()];
    for (idx, p) in merged.drain(..emit_upto) {
        statements[idx].lines.push(p.line);
        emitted_per[idx] += 1;
    }
    for (idx, s) in statements.iter_mut().enumerate() {
        s.has_more = s.line_count > emitted_per[idx] as i64;
    }
    let lines_emitted = emitted_per.iter().sum::<usize>() as i64;
    let next_cursor = last_emitted_key.map(|k| {
        cursor::encode(&CursorToken {
            report: report_name(side).to_string(),
            filter_fp: filter_fp.clone(),
            snapshot: token.clone(),
            last_key: k,
            offset_hint: offset_hint + lines_emitted,
        })
    });

    Ok(render(&StatementReport {
        read_cutoff: cutoff,
        side,
        party_id: spec.party_id,
        range: (from, to),
        statements,
        next_cursor_injected: next_cursor,
        has_more,
    }))
}

/// A per-(book, currency) fact bundle.
#[derive(Default)]
struct Group {
    items: Vec<EvItem>,
    settlements: Vec<EvSettlement>,
    allocs: Vec<EvAlloc>,
    consumes: Vec<EvConsume>,
}

/// Build one (book, currency) statement: folds, lines, paging.
#[allow(clippy::too_many_arguments)]
fn build_statement(
    book: Uuid,
    currency: &str,
    party_id: &Uuid,
    open_at: &str,
    from: &str,
    to: &str,
    g: Group,
    releases: &[SettlementRelease],
    last_key: Option<&str>,
) -> (PartyStatement, Vec<Pending>) {
    let item_set: HashMap<Uuid, &EvItem> = g.items.iter().map(|i| (i.open_item_id, i)).collect();
    let settle_set: HashMap<Uuid, &EvSettlement> =
        g.settlements.iter().map(|s| (s.settlement_id, s)).collect();

    let net_open = fold::applies_net(&g.allocs, open_at);
    let net_to = fold::applies_net(&g.allocs, to);
    let net_settle_open = fold::applies_net_by_settlement(&g.allocs, open_at);
    let net_settle_to = fold::applies_net_by_settlement(&g.allocs, to);
    // Held outlives every companion fact: a close dated before its own
    // settlement's last apply/reversal/consume must not release early —
    // the effective instant is the latest companion date.
    let rel_by_settle: HashMap<Uuid, SettlementRelease> = releases
        .iter()
        .map(|r| {
            (
                r.settlement_id,
                fold::clamped_release(r, &g.allocs, &g.consumes),
            )
        })
        .collect();

    let consumed_open = consume_sum(&g.consumes, open_at);
    let consumed_to = consume_sum(&g.consumes, to);

    // Opening / closing positions.
    let items_open: Decimal = g
        .items
        .iter()
        .filter(|i| fold::date_le(&i.posted_date, open_at))
        .map(|i| fold::residual_at(i, *net_open.get(&i.open_item_id).unwrap_or(&Decimal::ZERO)))
        .sum();
    let items_to: Decimal = g
        .items
        .iter()
        .filter(|i| fold::date_le(&i.posted_date, to))
        .map(|i| fold::residual_at(i, *net_to.get(&i.open_item_id).unwrap_or(&Decimal::ZERO)))
        .sum();
    let held_open: Decimal = g
        .settlements
        .iter()
        .filter(|s| fold::date_le(&s.accounting_date, open_at))
        .map(|s| {
            fold::held_at(
                s,
                *net_settle_open
                    .get(&s.settlement_id)
                    .unwrap_or(&Decimal::ZERO),
                *consumed_open
                    .get(&s.settlement_id)
                    .unwrap_or(&Decimal::ZERO),
                rel_by_settle.get(&s.settlement_id),
                open_at,
            )
        })
        .sum();
    let held_to: Decimal = g
        .settlements
        .iter()
        .filter(|s| fold::date_le(&s.accounting_date, to))
        .map(|s| {
            fold::held_at(
                s,
                *net_settle_to
                    .get(&s.settlement_id)
                    .unwrap_or(&Decimal::ZERO),
                *consumed_to.get(&s.settlement_id).unwrap_or(&Decimal::ZERO),
                rel_by_settle.get(&s.settlement_id),
                to,
            )
        })
        .sum();
    let opening = items_open - held_open;
    let closing = items_to - held_to;

    // Lines — in-range position deltas + narrative allocation rows.
    // The range is INCLUSIVE of `from`: opening folds `<= open_at`
    // (`from` − 1), so a document posted exactly on `from` must appear
    // as a line or the statement can never reconcile.
    let group = format!("{book}|{currency}");
    let mut pending: Vec<Pending> = Vec::new();
    for i in &g.items {
        if fold::date_lt(&i.posted_date, from) || fold::date_lt(to, &i.posted_date) {
            continue;
        }
        pending.push(Pending {
            line: StatementLine {
                accounting_date: i.posted_date.clone(),
                kind: StatementLineKind::DocumentIssued,
                source_kind: String::new(),
                amount: i.original_amount,
                currency: currency.to_string(),
                reference: i.document_number.clone(),
                open_item_id: Some(i.open_item_id),
                settlement_id: None,
                allocation_id: None,
                payment_id: None,
                journal_id: Some(i.issue_journal_id),
            },
            rank: 0,
            sort_ref: i.open_item_id.to_string(),
            group: group.clone(),
        });
    }
    for s in &g.settlements {
        if fold::date_lt(&s.accounting_date, from) || fold::date_lt(to, &s.accounting_date) {
            continue;
        }
        pending.push(Pending {
            line: StatementLine {
                accounting_date: s.accounting_date.clone(),
                kind: StatementLineKind::SettlementDeclared,
                source_kind: s.kind.clone(),
                amount: -s.declared_total,
                currency: currency.to_string(),
                reference: s.source_ref.clone(),
                open_item_id: None,
                settlement_id: Some(s.settlement_id),
                allocation_id: None,
                payment_id: None,
                journal_id: s.journal_id,
            },
            rank: 1,
            sort_ref: s.settlement_id.to_string(),
            group: group.clone(),
        });
    }
    for e in &g.allocs {
        if fold::date_lt(&e.accounting_date, from) || fold::date_lt(to, &e.accounting_date) {
            continue;
        }
        let item = item_set.get(&e.open_item_id);
        let settle = settle_set.get(&e.settlement_id);
        pending.push(Pending {
            line: StatementLine {
                accounting_date: e.accounting_date.clone(),
                kind: if e.is_apply {
                    StatementLineKind::AllocationApplied
                } else {
                    StatementLineKind::AllocationReversed
                },
                source_kind: e.settlement_kind.clone(),
                amount: Decimal::ZERO,
                currency: currency.to_string(),
                reference: item
                    .map(|i| i.document_number.clone())
                    .or_else(|| settle.map(|s| s.source_ref.clone()))
                    .unwrap_or_default(),
                open_item_id: Some(e.open_item_id),
                settlement_id: Some(e.settlement_id),
                allocation_id: Some(e.allocation_id),
                payment_id: e.payment_id,
                journal_id: e.journal_id,
            },
            rank: if e.is_apply { 2 } else { 3 },
            sort_ref: e.allocation_id.to_string(),
            group: group.clone(),
        });
    }
    for c in &g.consumes {
        if fold::date_lt(&c.accounting_date, from) || fold::date_lt(to, &c.accounting_date) {
            continue;
        }
        pending.push(Pending {
            line: StatementLine {
                accounting_date: c.accounting_date.clone(),
                kind: StatementLineKind::SettlementConsumed,
                source_kind: c.kind.clone(),
                amount: c.amount,
                currency: currency.to_string(),
                reference: c.payment_id.to_string(),
                open_item_id: None,
                settlement_id: Some(c.settlement_id),
                allocation_id: None,
                payment_id: Some(c.payment_id),
                journal_id: c.journal_id,
            },
            rank: 4,
            sort_ref: c.payment_id.to_string(),
            group: group.clone(),
        });
    }
    // Releases only for this group's settlements.
    for s in &g.settlements {
        let Some(rel) = rel_by_settle.get(&s.settlement_id) else {
            continue;
        };
        if fold::date_lt(&rel.date, from) || fold::date_lt(to, &rel.date) {
            continue;
        }
        // Held standing at the release instant — fold to the release
        // date itself (companions share it).
        let held = fold::released_at(
            s,
            *fold::applies_net_by_settlement(&g.allocs, &rel.date)
                .get(&s.settlement_id)
                .unwrap_or(&Decimal::ZERO),
            *consume_sum(&g.consumes, &rel.date)
                .get(&s.settlement_id)
                .unwrap_or(&Decimal::ZERO),
        );
        pending.push(Pending {
            line: StatementLine {
                accounting_date: rel.date.clone(),
                kind: StatementLineKind::SettlementReleased,
                source_kind: s.kind.clone(),
                amount: held,
                currency: currency.to_string(),
                reference: s.source_ref.clone(),
                open_item_id: None,
                settlement_id: Some(s.settlement_id),
                allocation_id: None,
                payment_id: None,
                journal_id: rel.journal_id,
            },
            rank: 5,
            sort_ref: s.settlement_id.to_string(),
            group: group.clone(),
        });
    }

    pending.sort_by_key(|a| a.key());
    let pending: Vec<Pending> = pending
        .into_iter()
        .filter(|p| last_key.map(|k| p.key().as_str() > k).unwrap_or(true))
        .collect();
    let line_count = pending.len() as i64;

    (
        PartyStatement {
            party_id: *party_id,
            book_id: book,
            currency: currency.to_string(),
            opening_balance: opening,
            closing_balance: closing,
            lines: Vec::new(),
            components: PositionComponents {
                items_residual: items_to,
                settlements_held: held_to,
            },
            line_count,
            next_cursor: None,
            has_more: false,
        },
        pending,
    )
}

fn consume_sum(consumes: &[EvConsume], cutoff: &str) -> HashMap<Uuid, Decimal> {
    let mut out: HashMap<Uuid, Decimal> = HashMap::new();
    for c in consumes {
        if fold::date_le(&c.accounting_date, cutoff) {
            *out.entry(c.settlement_id).or_default() += c.amount;
        }
    }
    out
}

fn render(r: &StatementReport) -> serde_json::Value {
    json!({
        "report": format!("sme.statement:{}", r.side.as_str()),
        "read_cutoff": snap::cutoff_json(&r.read_cutoff),
        "party_id": r.party_id.to_string(),
        "from": r.range.0,
        "to": r.range.1,
        "statements": r.statements.iter().map(|s| json!({
            "book_id": s.book_id.to_string(),
            "currency": s.currency,
            "opening_balance": crate::render::format_money(&s.opening_balance),
            "closing_balance": crate::render::format_money(&s.closing_balance),
            "items_residual": crate::render::format_money(&s.components.items_residual),
            "settlements_held": crate::render::format_money(&s.components.settlements_held),
            "line_count": s.line_count,
            "lines": s.lines.iter().map(|l| json!({
                "accounting_date": l.accounting_date,
                "kind": l.kind.as_str(),
                "source_kind": l.source_kind,
                "amount": crate::render::format_money(&l.amount),
                "currency": l.currency,
                "reference": l.reference,
                "open_item_id": l.open_item_id.map(|u| u.to_string()),
                "settlement_id": l.settlement_id.map(|u| u.to_string()),
                "allocation_id": l.allocation_id.map(|u| u.to_string()),
                "payment_id": l.payment_id.map(|u| u.to_string()),
                "journal_id": l.journal_id.map(|u| u.to_string()),
            })).collect::<Vec<_>>(),
            "has_more": s.has_more,
        })).collect::<Vec<_>>(),
        "page": {
            "has_more": r.has_more,
            "next_cursor": r.next_cursor_injected,
        },
    })
}
