//! Report SELECTs — one consistent snapshot (§11.2), entity-scoped,
//! visibility-bound (§17.4 snapshot tokens), keyset-paged where the
//! output is a list. Every reader returns plain decoded rows; the fold
//! math lives in [`crate::finance::reporting::sme::fold`].

use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DatabaseTransaction};
use uuid::Uuid;

use super::error::SmeReportError;
use super::fold::{EvAlloc, EvConsume, EvItem, EvSettlement, SettlementRelease};
use super::rowutil as ru;
use super::snapshot as snap;
use super::types::{ReportSide, SnapshotToken};

/// Table roots per side — the only place `ar_`/`ap_` names appear.
pub fn items_table(side: ReportSide) -> &'static str {
    match side {
        ReportSide::Receivable => "ar_open_items",
        ReportSide::Payable => "ap_open_items",
    }
}

fn settlements_table(side: ReportSide) -> &'static str {
    match side {
        ReportSide::Receivable => "ar_settlement_sources",
        ReportSide::Payable => "ap_settlement_sources",
    }
}

fn allocations_table(side: ReportSide) -> &'static str {
    match side {
        ReportSide::Receivable => "ar_allocation_events",
        ReportSide::Payable => "ap_allocation_events",
    }
}

/// The settlement kinds that stand for a *note* (credit note on AR /
/// debit note on AP) — their GL control leg posts at issue, so their
/// held residual sits inside the control account.
pub fn note_settlement_kind(side: ReportSide) -> &'static str {
    match side {
        ReportSide::Receivable => "CREDIT_NOTE",
        ReportSide::Payable => "DEBIT_NOTE",
    }
}

/// The settlement kinds that stand for parked cash (receipt on AR /
/// payment on AP) — their held residual sits in the advance account.
pub fn cash_settlement_kind(side: ReportSide) -> &'static str {
    match side {
        ReportSide::Receivable => "RECEIPT",
        ReportSide::Payable => "PAYMENT",
    }
}

fn dec(row: &sea_orm::QueryResult, col: &str) -> Result<Decimal, SmeReportError> {
    ru::req_str(row, col)?
        .parse()
        .map_err(|_| SmeReportError::dependency(format!("{col}_decode")))
}

// ---------------------------------------------------------------------------
// open items — keyset page on (due_date, open_item_id)
// ---------------------------------------------------------------------------

/// Items page + the allocation fold at `as_of` in one query — the page
/// fold rides a LATERAL aggregate so the residual math runs per item
/// (two statements per page total: items and a later totals pass).
/// `limit=None` lifts the row cap — used by the whole-filter totals
/// pass, never by a page read.
#[allow(clippy::too_many_arguments)]
pub async fn items_page(
    tx: &DatabaseTransaction,
    side: ReportSide,
    entity_id: &Uuid,
    token: &SnapshotToken,
    book_id: Option<Uuid>,
    party_id: Option<Uuid>,
    currency: Option<&str>,
    as_of: &str,
    last_key: Option<&str>,
    limit: Option<i64>,
) -> Result<Vec<(EvItem, Decimal)>, SmeReportError> {
    let t_items = items_table(side);
    let t_allocs = allocations_table(side);
    // Param order: entity, vis(xmax,xips), as_of, [book], [party],
    // [currency], [last_due, last_id], limit.
    let mut params: Vec<sea_orm::Value> = vec![entity_id.to_string().into()];
    snap::push_visibility_params(&mut params, token);
    params.push(as_of.to_string().into());
    // Open items are never DELETEd but are UPDATEd on every allocation
    // — a snapshot replay cannot resurrect the superseded version, so
    // existence at the capture is proven through append-only witnesses
    // (the issue journal or any allocation event) instead of the row's
    // own xmin. Every column the report reads is insert-immutable, so
    // the currently-visible version yields identical facts.
    let mut where_parts = vec![
        snap::entity_guard("i", 1),
        format!(
            "({journal} OR {event})",
            journal = snap::journal_proof("i.issue_journal_id", "i.entity_id", 2, 3),
            event = snap::event_proof(
                t_allocs,
                "open_item_id",
                "i.open_item_id",
                "i.entity_id",
                2,
                3
            ),
        ),
        "i.posted_date <= $4::date".to_string(),
    ];
    if let Some(b) = book_id {
        params.push(b.to_string().into());
        where_parts.push(format!("i.book_id = ${}::uuid", params.len()));
    }
    if let Some(p) = party_id {
        params.push(p.to_string().into());
        where_parts.push(format!("i.party_id = ${}::uuid", params.len()));
    }
    if let Some(c) = currency {
        params.push(c.to_string().into());
        where_parts.push(format!("i.currency = ${}", params.len()));
    }
    if let Some(k) = last_key {
        let (due, id) = k
            .split_once('|')
            .ok_or_else(|| SmeReportError::forbidden("cursor_malformed"))?;
        // Cursor fields are decoded payloads — reject values the casts
        // below would fail on with the typed cursor error, not storage.
        if chrono::NaiveDate::parse_from_str(due, "%Y-%m-%d").is_err()
            || id.parse::<Uuid>().is_err()
        {
            return Err(SmeReportError::forbidden("cursor_malformed"));
        }
        params.push(due.to_string().into());
        params.push(id.to_string().into());
        where_parts.push(format!(
            "(i.due_date, i.open_item_id) > (${}::date, ${}::uuid)",
            params.len() - 1,
            params.len()
        ));
    }
    // Fetch cap: callers pass page_size + 1 for has_more lookahead, so
    // the hard bound is 201 — the contract page size stays 200.
    let limit_clause = match limit {
        Some(l) => {
            params.push(l.clamp(1, 201).into());
            format!(" LIMIT ${}", params.len())
        }
        None => String::new(),
    };

    // The as-of fold: APPLY legs count inside the cutoff; a REVERSAL
    // counts only when the APPLY it names also does (both events share
    // the snapshot bound). as_of on events is $4 (reused in EXISTS).
    let fold = format!(
        "LEFT JOIN LATERAL ( \
            SELECT SUM(e.amount * CASE WHEN e.kind='APPLY' THEN 1 ELSE -1 END) AS net \
            FROM {t_allocs} e \
            WHERE e.open_item_id = i.open_item_id \
              AND e.accounting_date <= $4::date \
              AND {ev_vis} \
              AND (e.kind='APPLY' OR EXISTS ( \
                    SELECT 1 FROM {t_allocs} a \
                    WHERE a.allocation_id = e.reverses_allocation_id \
                      AND a.kind='APPLY' AND a.accounting_date <= $4::date \
                      AND {a_vis})) \
        ) f ON true",
        t_allocs = t_allocs,
        ev_vis = snap::visibility_bound("e", 2, 3, t_allocs, "allocation_id", false),
        a_vis = snap::visibility_bound("a", 2, 3, t_allocs, "allocation_id", false),
    );

    let sql = format!(
        "SELECT x.open_item_id::text AS open_item_id, x.party_id::text AS party_id, \
         x.book_id::text AS book_id, x.document_number, x.currency, \
         x.original_amount::text AS original_amount, x.posted_date::text AS posted_date, \
         x.due_date::text AS due_date, x.control_account_id::text AS control_account_id, \
         x.control_account_number, x.issue_journal_id::text AS issue_journal_id, \
         x.residual::text AS residual \
         FROM ( \
           SELECT i.*, (i.original_amount - COALESCE(f.net,0)) AS residual \
           FROM {t_items} i {fold} \
           WHERE {where_clause} \
         ) x \
         WHERE x.residual > 0 \
         ORDER BY x.due_date ASC, x.open_item_id ASC{limit_clause}",
        t_items = t_items,
        fold = fold,
        where_clause = where_parts.join(" AND "),
        limit_clause = limit_clause,
    );
    let rows = tx
        .query_all(ru::stmt(&sql, params))
        .await
        .map_err(SmeReportError::storage)?;
    rows.iter()
        .map(|r| {
            Ok((
                EvItem {
                    open_item_id: ru::req_uuid(r, "open_item_id")?,
                    party_id: ru::req_uuid(r, "party_id")?,
                    book_id: ru::req_uuid(r, "book_id")?,
                    document_number: ru::req_str(r, "document_number")?,
                    currency: ru::req_str(r, "currency")?,
                    original_amount: dec(r, "original_amount")?,
                    posted_date: ru::req_str(r, "posted_date")?,
                    due_date: ru::req_str(r, "due_date")?,
                    control_account_id: ru::req_uuid(r, "control_account_id")?,
                    control_account_number: ru::req_str(r, "control_account_number")?,
                    issue_journal_id: ru::req_uuid(r, "issue_journal_id")?,
                },
                dec(r, "residual")?,
            ))
        })
        .collect()
}

/// Whole-filter fold for totals — same shape as `items_page` without
/// the keyset: one grouped pass returning per-item residual the caller
/// buckets in Rust (statement-count constant w.r.t. result size).
#[allow(clippy::too_many_arguments)]
pub async fn items_fold_all(
    tx: &DatabaseTransaction,
    side: ReportSide,
    entity_id: &Uuid,
    token: &SnapshotToken,
    book_id: Option<Uuid>,
    party_id: Option<Uuid>,
    currency: Option<&str>,
    as_of: &str,
) -> Result<Vec<(EvItem, Decimal)>, SmeReportError> {
    // Reuse the page query with no keyset and no LIMIT — the fold is
    // bounded by the filter set, and the report is contractually allowed
    // one whole-filter pass for totals.
    items_page(
        tx, side, entity_id, token, book_id, party_id, currency, as_of, None, None,
    )
    .await
}

/// Database-side grouped residuals — `(currency, group_index, sum, count)`
/// rows where `group_index` is either the aging bucket index under
/// `bounds` (same `CASE` ladder as [`fold::bucket_index`], computed on
/// `as_of − due_date`) or the overdue split (`0` = `due >= as_of`,
/// `1` = `due < as_of`) when `bounds` is `None`. Same WHERE/proof
/// contract as `items_page`; the residual>0 gate applies before
/// grouping so counts and sums mean "open at `as_of`" — unless
/// `include_zero` asks for the closed items too (the tie-out's
/// account/currency universe, where a fully-paid invoice's currency and
/// postings still reconcile). One statement, result bounded by
/// `currencies × buckets` — never by item count.
#[allow(clippy::too_many_arguments)]
pub async fn items_residual_groups(
    tx: &DatabaseTransaction,
    side: ReportSide,
    entity_id: &Uuid,
    token: &SnapshotToken,
    book_id: Option<Uuid>,
    party_id: Option<Uuid>,
    currency: Option<&str>,
    as_of: &str,
    bounds: Option<&[i64]>,
    include_zero: bool,
) -> Result<Vec<(String, usize, Decimal, i64)>, SmeReportError> {
    let t_items = items_table(side);
    let t_allocs = allocations_table(side);
    let mut params: Vec<sea_orm::Value> = vec![entity_id.to_string().into()];
    snap::push_visibility_params(&mut params, token);
    params.push(as_of.to_string().into());
    let mut where_parts = vec![
        snap::entity_guard("i", 1),
        format!(
            "({journal} OR {event})",
            journal = snap::journal_proof("i.issue_journal_id", "i.entity_id", 2, 3),
            event = snap::event_proof(
                t_allocs,
                "open_item_id",
                "i.open_item_id",
                "i.entity_id",
                2,
                3
            ),
        ),
        "i.posted_date <= $4::date".to_string(),
    ];
    if let Some(b) = book_id {
        params.push(b.to_string().into());
        where_parts.push(format!("i.book_id = ${}::uuid", params.len()));
    }
    if let Some(p) = party_id {
        params.push(p.to_string().into());
        where_parts.push(format!("i.party_id = ${}::uuid", params.len()));
    }
    if let Some(c) = currency {
        params.push(c.to_string().into());
        where_parts.push(format!("i.currency = ${}", params.len()));
    }
    // Bucket CASE mirrors fold::bucket_index on `days = as_of - due`:
    // days <= 0 → 0, days <= b_k → k+1, else len(bounds)+1. The
    // overdue-only mode collapses to `days > 0`.
    let group_case = match bounds {
        Some(bs) => {
            let mut arms = String::from("WHEN days <= 0 THEN 0");
            for (i, b) in bs.iter().enumerate() {
                arms.push_str(&format!(" WHEN days <= {b} THEN {}", i + 1));
            }
            format!("{} ELSE {}", arms, bs.len() + 1)
        }
        None => "WHEN days > 0 THEN 1 ELSE 0".to_string(),
    };
    let fold = format!(
        "LEFT JOIN LATERAL ( \
            SELECT SUM(e.amount * CASE WHEN e.kind='APPLY' THEN 1 ELSE -1 END) AS net \
            FROM {t_allocs} e \
            WHERE e.open_item_id = i.open_item_id \
              AND e.accounting_date <= $4::date \
              AND {ev_vis} \
              AND (e.kind='APPLY' OR EXISTS ( \
                    SELECT 1 FROM {t_allocs} a \
                    WHERE a.allocation_id = e.reverses_allocation_id \
                      AND a.kind='APPLY' AND a.accounting_date <= $4::date \
                      AND {a_vis})) \
        ) f ON true",
        t_allocs = t_allocs,
        ev_vis = snap::visibility_bound("e", 2, 3, t_allocs, "allocation_id", false),
        a_vis = snap::visibility_bound("a", 2, 3, t_allocs, "allocation_id", false),
    );
    let residual_gate = if include_zero {
        "1=1"
    } else {
        "x.residual > 0"
    };
    let sql = format!(
        "SELECT x.currency, x.bkt::text AS bkt, SUM(x.residual)::text AS residual_sum, \
         COUNT(*)::text AS n \
         FROM ( \
           SELECT i.currency, (i.original_amount - COALESCE(f.net,0)) AS residual, \
             CASE {group_case} END AS bkt \
           FROM (SELECT *, ($4::date - due_date) AS days FROM {t_items} i \
                 WHERE {where_clause}) i {fold} \
         ) x \
         WHERE {residual_gate} \
         GROUP BY x.currency, x.bkt \
         ORDER BY x.currency, x.bkt",
        group_case = group_case,
        t_items = t_items,
        fold = fold,
        where_clause = where_parts.join(" AND "),
        residual_gate = residual_gate,
    );
    let rows = tx
        .query_all(ru::stmt(&sql, params))
        .await
        .map_err(SmeReportError::storage)?;
    rows.iter()
        .map(|r| {
            Ok((
                ru::req_str(r, "currency")?,
                ru::req_str(r, "bkt")?.parse::<usize>().unwrap_or(0),
                dec(r, "residual_sum")?,
                ru::req_str(r, "n")?.parse::<i64>().unwrap_or(0),
            ))
        })
        .collect()
}

/// Account-level grouped residuals — `(control_account_id, currency, sum)`
/// for the tie-out's expected side. Same WHERE/proof contract as
/// `items_page`; open items only (residual > 0). Result bounded by
/// `accounts × currencies`.
#[allow(clippy::too_many_arguments)]
pub async fn items_residual_by_account(
    tx: &DatabaseTransaction,
    side: ReportSide,
    entity_id: &Uuid,
    token: &SnapshotToken,
    book_id: Option<Uuid>,
    currency: Option<&str>,
    as_of: &str,
) -> Result<Vec<(Uuid, String, Decimal)>, SmeReportError> {
    let t_items = items_table(side);
    let t_allocs = allocations_table(side);
    let mut params: Vec<sea_orm::Value> = vec![entity_id.to_string().into()];
    snap::push_visibility_params(&mut params, token);
    params.push(as_of.to_string().into());
    let mut where_parts = vec![
        snap::entity_guard("i", 1),
        format!(
            "({journal} OR {event})",
            journal = snap::journal_proof("i.issue_journal_id", "i.entity_id", 2, 3),
            event = snap::event_proof(
                t_allocs,
                "open_item_id",
                "i.open_item_id",
                "i.entity_id",
                2,
                3
            ),
        ),
        "i.posted_date <= $4::date".to_string(),
    ];
    if let Some(b) = book_id {
        params.push(b.to_string().into());
        where_parts.push(format!("i.book_id = ${}::uuid", params.len()));
    }
    if let Some(c) = currency {
        params.push(c.to_string().into());
        where_parts.push(format!("i.currency = ${}", params.len()));
    }
    let fold = format!(
        "LEFT JOIN LATERAL ( \
            SELECT SUM(e.amount * CASE WHEN e.kind='APPLY' THEN 1 ELSE -1 END) AS net \
            FROM {t_allocs} e \
            WHERE e.open_item_id = i.open_item_id \
              AND e.accounting_date <= $4::date \
              AND {ev_vis} \
              AND (e.kind='APPLY' OR EXISTS ( \
                    SELECT 1 FROM {t_allocs} a \
                    WHERE a.allocation_id = e.reverses_allocation_id \
                      AND a.kind='APPLY' AND a.accounting_date <= $4::date \
                      AND {a_vis})) \
        ) f ON true",
        t_allocs = t_allocs,
        ev_vis = snap::visibility_bound("e", 2, 3, t_allocs, "allocation_id", false),
        a_vis = snap::visibility_bound("a", 2, 3, t_allocs, "allocation_id", false),
    );
    let sql = format!(
        "SELECT x.control_account_id::text AS account_id, x.currency, \
         SUM(x.residual)::text AS residual_sum \
         FROM ( \
           SELECT i.control_account_id, i.currency, \
             (i.original_amount - COALESCE(f.net,0)) AS residual \
           FROM {t_items} i {fold} WHERE {where_clause} \
         ) x \
         WHERE x.residual > 0 \
         GROUP BY x.control_account_id, x.currency \
         ORDER BY x.control_account_id, x.currency",
        t_items = t_items,
        fold = fold,
        where_clause = where_parts.join(" AND "),
    );
    let rows = tx
        .query_all(ru::stmt(&sql, params))
        .await
        .map_err(SmeReportError::storage)?;
    rows.iter()
        .map(|r| {
            Ok((
                ru::req_uuid(r, "account_id")?,
                ru::req_str(r, "currency")?,
                dec(r, "residual_sum")?,
            ))
        })
        .collect()
}

// ---------------------------------------------------------------------------
// party statement reads — items + settlements + their event spine
// ---------------------------------------------------------------------------

/// All of a party's open items (any age — the opening fold needs items
/// dated before `from` and the line stream needs items dated in range).
#[allow(clippy::too_many_arguments)]
pub async fn party_items(
    tx: &DatabaseTransaction,
    side: ReportSide,
    entity_id: &Uuid,
    token: &SnapshotToken,
    party_id: &Uuid,
    book_id: Option<Uuid>,
    currency: Option<&str>,
) -> Result<Vec<EvItem>, SmeReportError> {
    let t_items = items_table(side);
    let mut params: Vec<sea_orm::Value> =
        vec![entity_id.to_string().into(), party_id.to_string().into()];
    snap::push_visibility_params(&mut params, token);
    let mut where_parts = vec![
        snap::entity_guard("i", 1),
        "i.party_id = $2::uuid".to_string(),
        // mutable table — current version + append-only witness (see
        // `items_page` for the contract).
        format!(
            "({journal} OR {event})",
            journal = snap::journal_proof("i.issue_journal_id", "i.entity_id", 3, 4),
            event = snap::event_proof(
                allocations_table(side),
                "open_item_id",
                "i.open_item_id",
                "i.entity_id",
                3,
                4
            ),
        ),
    ];
    if let Some(b) = book_id {
        params.push(b.to_string().into());
        where_parts.push(format!("i.book_id = ${}::uuid", params.len()));
    }
    if let Some(c) = currency {
        params.push(c.to_string().into());
        where_parts.push(format!("i.currency = ${}", params.len()));
    }
    let sql = format!(
        "SELECT i.open_item_id::text AS open_item_id, i.party_id::text AS party_id, \
         i.book_id::text AS book_id, i.document_number, i.currency, \
         i.original_amount::text AS original_amount, i.posted_date::text AS posted_date, \
         i.due_date::text AS due_date, i.control_account_id::text AS control_account_id, \
         i.control_account_number, i.issue_journal_id::text AS issue_journal_id \
         FROM {t_items} i WHERE {where_clause} ORDER BY i.posted_date, i.open_item_id",
        t_items = t_items,
        where_clause = where_parts.join(" AND "),
    );
    let rows = tx
        .query_all(ru::stmt(&sql, params))
        .await
        .map_err(SmeReportError::storage)?;
    rows.iter()
        .map(|r| {
            Ok(EvItem {
                open_item_id: ru::req_uuid(r, "open_item_id")?,
                party_id: ru::req_uuid(r, "party_id")?,
                book_id: ru::req_uuid(r, "book_id")?,
                document_number: ru::req_str(r, "document_number")?,
                currency: ru::req_str(r, "currency")?,
                original_amount: dec(r, "original_amount")?,
                posted_date: ru::req_str(r, "posted_date")?,
                due_date: ru::req_str(r, "due_date")?,
                control_account_id: ru::req_uuid(r, "control_account_id")?,
                control_account_number: ru::req_str(r, "control_account_number")?,
                issue_journal_id: ru::req_uuid(r, "issue_journal_id")?,
            })
        })
        .collect()
}

/// A party's settlement sources (immutable facts + snapshot-era
/// lifecycle flag).
#[allow(clippy::too_many_arguments)]
pub async fn party_settlements(
    tx: &DatabaseTransaction,
    side: ReportSide,
    entity_id: &Uuid,
    token: &SnapshotToken,
    party_id: &Uuid,
    book_id: Option<Uuid>,
    currency: Option<&str>,
) -> Result<Vec<EvSettlement>, SmeReportError> {
    let t_settle = settlements_table(side);
    let mut params: Vec<sea_orm::Value> =
        vec![entity_id.to_string().into(), party_id.to_string().into()];
    snap::push_visibility_params(&mut params, token);
    let mut where_parts = vec![
        snap::entity_guard("s", 1),
        "s.party_id = $2::uuid".to_string(),
        // Settlement sources are UPDATEd (allocated totals, lifecycle,
        // COALESCE-fill on journal_id) — never DELETEd, and every fact
        // column the report reads is insert-immutable. The witness must
        // prove the SETTLEMENT existed at capture — `s.journal_id` is
        // NOT a valid proof for note kinds (the settlement materializes
        // lazily on first apply while the journal is the earlier
        // document issue journal), so creation is proven by the
        // `command_effects` row of `created_command_id` (written in the
        // same commit as the settlement), with event/money rows as
        // post-creation witnesses.
        format!(
            "({create} OR {payment} OR {event})",
            create = snap::creation_effect_proof("s.created_command_id", 3, 4),
            payment = snap::settlement_payment_proof("s.settlement_id", "s.entity_id", 3, 4),
            event = snap::event_proof(
                allocations_table(side),
                "settlement_id",
                "s.settlement_id",
                "s.entity_id",
                3,
                4
            ),
        ),
    ];
    if let Some(b) = book_id {
        params.push(b.to_string().into());
        where_parts.push(format!("s.book_id = ${}::uuid", params.len()));
    }
    if let Some(c) = currency {
        params.push(c.to_string().into());
        where_parts.push(format!("s.currency = ${}", params.len()));
    }
    let sql = format!(
        "SELECT s.settlement_id::text AS settlement_id, s.party_id::text AS party_id, \
         s.book_id::text AS book_id, s.kind, s.source_ref, s.currency, \
         s.declared_total::text AS declared_total, s.accounting_date::text AS accounting_date, \
         s.journal_id::text AS journal_id, s.lifecycle \
         FROM {t_settle} s WHERE {where_clause} \
         ORDER BY s.accounting_date, s.settlement_id",
        t_settle = t_settle,
        where_clause = where_parts.join(" AND "),
    );
    let rows = tx
        .query_all(ru::stmt(&sql, params))
        .await
        .map_err(SmeReportError::storage)?;
    rows.iter()
        .map(|r| {
            Ok(EvSettlement {
                settlement_id: ru::req_uuid(r, "settlement_id")?,
                party_id: ru::req_uuid(r, "party_id")?,
                book_id: ru::opt_uuid(r, "book_id")?,
                kind: ru::req_str(r, "kind")?,
                source_ref: ru::req_str(r, "source_ref")?,
                currency: ru::req_str(r, "currency")?,
                declared_total: dec(r, "declared_total")?,
                accounting_date: ru::req_str(r, "accounting_date")?,
                journal_id: ru::opt_uuid(r, "journal_id")?,
                reversed_in_snapshot: ru::req_str(r, "lifecycle")? == "REVERSED",
            })
        })
        .collect()
}

/// A book's settlement sources (whole-book scope for tie-out / money
/// snapshot) — `kind` narrows to a single settlement class.
#[allow(clippy::too_many_arguments)]
pub async fn book_settlements(
    tx: &DatabaseTransaction,
    side: ReportSide,
    entity_id: &Uuid,
    token: &SnapshotToken,
    book_id: &Uuid,
    currency: Option<&str>,
    kind: Option<&str>,
) -> Result<Vec<EvSettlement>, SmeReportError> {
    let t_settle = settlements_table(side);
    let mut params: Vec<sea_orm::Value> =
        vec![entity_id.to_string().into(), book_id.to_string().into()];
    snap::push_visibility_params(&mut params, token);
    let mut where_parts = vec![
        snap::entity_guard("s", 1),
        "s.book_id = $2::uuid".to_string(),
        // same mutable-table witness contract as `party_settlements` —
        // `command_effects` on `created_command_id` proves creation for
        // both issue-materialized and lazily-applied note settlements.
        format!(
            "({create} OR {payment} OR {event})",
            create = snap::creation_effect_proof("s.created_command_id", 3, 4),
            payment = snap::settlement_payment_proof("s.settlement_id", "s.entity_id", 3, 4),
            event = snap::event_proof(
                allocations_table(side),
                "settlement_id",
                "s.settlement_id",
                "s.entity_id",
                3,
                4
            ),
        ),
    ];
    if let Some(c) = currency {
        params.push(c.to_string().into());
        where_parts.push(format!("s.currency = ${}", params.len()));
    }
    if let Some(k) = kind {
        params.push(k.to_string().into());
        where_parts.push(format!("s.kind = ${}", params.len()));
    }
    let sql = format!(
        "SELECT s.settlement_id::text AS settlement_id, s.party_id::text AS party_id, \
         s.book_id::text AS book_id, s.kind, s.source_ref, s.currency, \
         s.declared_total::text AS declared_total, s.accounting_date::text AS accounting_date, \
         s.journal_id::text AS journal_id, s.lifecycle \
         FROM {t_settle} s WHERE {where_clause} \
         ORDER BY s.accounting_date, s.settlement_id",
        t_settle = t_settle,
        where_clause = where_parts.join(" AND "),
    );
    let rows = tx
        .query_all(ru::stmt(&sql, params))
        .await
        .map_err(SmeReportError::storage)?;
    rows.iter()
        .map(|r| {
            Ok(EvSettlement {
                settlement_id: ru::req_uuid(r, "settlement_id")?,
                party_id: ru::req_uuid(r, "party_id")?,
                book_id: ru::opt_uuid(r, "book_id")?,
                kind: ru::req_str(r, "kind")?,
                source_ref: ru::req_str(r, "source_ref")?,
                currency: ru::req_str(r, "currency")?,
                declared_total: dec(r, "declared_total")?,
                accounting_date: ru::req_str(r, "accounting_date")?,
                journal_id: ru::opt_uuid(r, "journal_id")?,
                reversed_in_snapshot: ru::req_str(r, "lifecycle")? == "REVERSED",
            })
        })
        .collect()
}

/// Allocation events on the caller-supplied id sets (the party's items
/// or settlements — both sides index the spine). `on_items=true` picks
/// `open_item_id IN (…)`, else `settlement_id IN (…)`.
pub async fn allocations_for(
    tx: &DatabaseTransaction,
    side: ReportSide,
    entity_id: &Uuid,
    token: &SnapshotToken,
    ids: &[Uuid],
    on_items: bool,
) -> Result<Vec<EvAlloc>, SmeReportError> {
    if ids.is_empty() {
        return Ok(vec![]);
    }
    let t_allocs = allocations_table(side);
    let t_settle = settlements_table(side);
    let key = if on_items {
        "open_item_id"
    } else {
        "settlement_id"
    };
    let mut params: Vec<sea_orm::Value> = vec![entity_id.to_string().into()];
    snap::push_visibility_params(&mut params, token);
    let id_list = ids
        .iter()
        .map(|u| format!("'{}'::uuid", u))
        .collect::<Vec<_>>()
        .join(",");
    // ids come from decoded uuid columns — formatting them into the list
    // is safe (uuid::Uuid renders a fixed hex form only).
    let sql = format!(
        "SELECT e.allocation_id::text AS allocation_id, e.open_item_id::text AS open_item_id, \
         e.settlement_id::text AS settlement_id, e.kind, e.amount::text AS amount, \
         e.accounting_date::text AS accounting_date, e.seq, \
         e.reverses_allocation_id::text AS reverses_allocation_id, \
         e.payment_id::text AS payment_id, e.journal_id::text AS journal_id, \
         COALESCE(s.kind, '') AS settlement_kind \
         FROM {t_allocs} e LEFT JOIN {t_settle} s \
           ON s.entity_id = e.entity_id AND s.settlement_id = e.settlement_id \
         WHERE {ent} AND e.{key} IN ({id_list}) AND {vis} \
         ORDER BY e.accounting_date, e.open_item_id, e.seq",
        t_allocs = t_allocs,
        t_settle = t_settle,
        key = key,
        id_list = id_list,
        ent = snap::entity_guard("e", 1),
        vis = snap::visibility_bound("e", 2, 3, t_allocs, "allocation_id", false),
    );
    let rows = tx
        .query_all(ru::stmt(&sql, params))
        .await
        .map_err(SmeReportError::storage)?;
    rows.iter()
        .map(|r| {
            Ok(EvAlloc {
                allocation_id: ru::req_uuid(r, "allocation_id")?,
                open_item_id: ru::req_uuid(r, "open_item_id")?,
                settlement_id: ru::req_uuid(r, "settlement_id")?,
                is_apply: ru::req_str(r, "kind")? == "APPLY",
                amount: dec(r, "amount")?,
                accounting_date: ru::req_str(r, "accounting_date")?,
                seq: r
                    .try_get::<Option<i64>>("", "seq")
                    .ok()
                    .flatten()
                    .unwrap_or(0),
                reverses_allocation_id: ru::opt_uuid(r, "reverses_allocation_id")?,
                payment_id: ru::opt_uuid(r, "payment_id")?,
                journal_id: ru::opt_uuid(r, "journal_id")?,
                settlement_kind: ru::req_str(r, "settlement_kind")?,
            })
        })
        .collect()
}

/// Refund/chargeback rows that consume settlement residual — the linked
/// money events `payment_records` carries on `settlement_id`.
/// `payment_records` is UPDATEd (lifecycle, unapplied_amount) but never
/// deleted — the mutable-table witness contract applies (journal proof
/// or an allocation event carrying the payment id).
pub async fn settlement_consumes(
    tx: &DatabaseTransaction,
    side: ReportSide,
    entity_id: &Uuid,
    token: &SnapshotToken,
    settlement_ids: &[Uuid],
) -> Result<Vec<EvConsume>, SmeReportError> {
    if settlement_ids.is_empty() {
        return Ok(vec![]);
    }
    let mut params: Vec<sea_orm::Value> = vec![entity_id.to_string().into()];
    snap::push_visibility_params(&mut params, token);
    let id_list = settlement_ids
        .iter()
        .map(|u| format!("'{}'::uuid", u))
        .collect::<Vec<_>>()
        .join(",");
    let sql = format!(
        "SELECT p.payment_id::text AS payment_id, p.settlement_id::text AS settlement_id, \
         p.kind, p.amount::text AS amount, p.accounting_date::text AS accounting_date, \
         p.journal_id::text AS journal_id \
         FROM payment_records p \
         WHERE {ent} AND p.kind IN ('REFUND','CHARGEBACK') \
           AND p.settlement_id IN ({id_list}) AND ({journal} OR {event}) \
         ORDER BY p.accounting_date, p.payment_id",
        ent = snap::entity_guard("p", 1),
        id_list = id_list,
        journal = snap::journal_proof("p.journal_id", "p.entity_id", 2, 3),
        event = snap::event_proof(
            allocations_table(side),
            "payment_id",
            "p.payment_id",
            "p.entity_id",
            2,
            3
        ),
    );
    let rows = tx
        .query_all(ru::stmt(&sql, params))
        .await
        .map_err(SmeReportError::storage)?;
    rows.iter()
        .map(|r| {
            Ok(EvConsume {
                payment_id: ru::req_uuid(r, "payment_id")?,
                settlement_id: ru::req_uuid(r, "settlement_id")?,
                kind: ru::req_str(r, "kind")?,
                amount: dec(r, "amount")?,
                accounting_date: ru::req_str(r, "accounting_date")?,
                journal_id: ru::opt_uuid(r, "journal_id")?,
            })
        })
        .collect()
}

/// Settlement `REVERSED` releases — dated by their companion facts:
/// `settlement_corrections` journal dates, the per-allocation REVERSAL
/// events already fetched, and the origin document's void journal for
/// voided notes.
pub async fn settlement_releases(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    token: &SnapshotToken,
    side: ReportSide,
    reversed_settlements: &[EvSettlement],
) -> Result<Vec<SettlementRelease>, SmeReportError> {
    if reversed_settlements.is_empty() {
        return Ok(vec![]);
    }
    let ids: Vec<Uuid> = reversed_settlements
        .iter()
        .map(|s| s.settlement_id)
        .collect();
    let id_list = ids
        .iter()
        .map(|u| format!("'{}'::uuid", u))
        .collect::<Vec<_>>()
        .join(",");
    let mut out: Vec<SettlementRelease> = Vec::new();

    // (a) corrections rows → their journal's accounting_date. Ordered
    // so the LATEST dated release wins the caller's by-settlement map
    // when several corrections touch one settlement. The CLOSED
    // settlement resolves through `original_payment_id` when present:
    // a `CORRECTION` row stamps `settlement_id` with the REPLACEMENT
    // settlement while the original (reversed) payment's settlement is
    // the one being closed — `payment_records.settlement_id` is
    // insert-immutable, so the join is an unbound pointer read (same
    // contract as the header pointer in (b)).
    {
        let mut params: Vec<sea_orm::Value> = vec![entity_id.to_string().into()];
        snap::push_visibility_params(&mut params, token);
        params.push(entity_id.to_string().into());
        snap::push_visibility_params(&mut params, token);
        let sql = format!(
            "SELECT COALESCE(p.settlement_id, c.settlement_id)::text AS settlement_id, \
             c.correction_id::text AS correction_id, \
             j.accounting_date::text AS accounting_date, j.id::text AS journal_id \
             FROM settlement_corrections c \
             JOIN book_journals j ON j.id = c.journal_id \
             LEFT JOIN payment_records p ON p.payment_id = c.original_payment_id \
               AND p.entity_id = c.entity_id \
             WHERE {c_ent} AND {c_vis} \
               AND COALESCE(p.settlement_id, c.settlement_id) IN ({id_list}) \
               AND {j_ent} AND {j_vis} \
             ORDER BY j.accounting_date, c.correction_id",
            c_ent = snap::entity_guard("c", 1),
            c_vis =
                snap::visibility_bound("c", 2, 3, "settlement_corrections", "correction_id", false),
            j_ent = snap::entity_guard("j", 4),
            j_vis = snap::visibility_bound("j", 5, 6, "book_journals", "id", false),
            id_list = id_list,
        );
        let rows = tx
            .query_all(ru::stmt(&sql, params))
            .await
            .map_err(SmeReportError::storage)?;
        for r in &rows {
            out.push(SettlementRelease {
                settlement_id: ru::req_uuid(r, "settlement_id")?,
                date: ru::req_str(r, "accounting_date")?,
                journal_id: ru::opt_uuid(r, "journal_id")?,
                correction_id: ru::opt_uuid(r, "correction_id")?,
            });
        }
    }

    // (b) voided origin documents (notes absorbed/voided through the
    // document lane) → the void journal's accounting_date. The
    // settlement's source_ref carries the header id. The header row is
    // deliberately UNBOUND: it is only a pointer to `void_journal_id`,
    // and the journal's own bound decides — a void stamped after the
    // snapshot points at an invisible journal, a pre-snapshot void on a
    // header updated afterwards still resolves.
    {
        let mut params: Vec<sea_orm::Value> = vec![entity_id.to_string().into()];
        snap::push_visibility_params(&mut params, token);
        params.push(entity_id.to_string().into());
        snap::push_visibility_params(&mut params, token);
        let sql = format!(
            "SELECT s.settlement_id::text AS settlement_id, j.accounting_date::text AS accounting_date, \
             j.id::text AS journal_id \
             FROM {t_settle} s \
             JOIN commercial_headers_v2 h ON h.entity_id = s.entity_id \
               AND h.header_id::text = s.source_ref \
             JOIN book_journals j ON j.id = h.void_journal_id \
             WHERE {s_ent} AND s.settlement_id IN ({id_list}) \
               AND {h_ent} AND {j_ent} AND {j_vis}",
            t_settle = settlements_table(side),
            s_ent = snap::entity_guard("s", 1),
            id_list = id_list,
            h_ent = snap::entity_guard("h", 4),
            j_ent = snap::entity_guard("j", 4),
            j_vis = snap::visibility_bound("j", 5, 6, "book_journals", "id", false),
        );
        let rows = tx
            .query_all(ru::stmt(&sql, params))
            .await
            .map_err(SmeReportError::storage)?;
        for r in &rows {
            out.push(SettlementRelease {
                settlement_id: ru::req_uuid(r, "settlement_id")?,
                date: ru::req_str(r, "accounting_date")?,
                journal_id: ru::opt_uuid(r, "journal_id")?,
                correction_id: None,
            });
        }
    }

    // (c) journal-free closes — `corrections.payment.reverse` and
    // journal-free `CORRECTION`/`UNWIND` rows omit the mirror journal
    // when the residual was already zero, so the close posts NO
    // accounting-dated journal. The corrections row itself is the close
    // fact: append-only, written in the closing transaction, and
    // `created_at` is the deterministic close instant (a journal-free
    // close has no ledger posting date by definition, so the UTC date
    // of the close is the only honest instant). The date is never
    // inferred from companion facts — earlier unapplies or consumes
    // pre-date the close and would manufacture a premature release —
    // and `correction_id` comes from the same bounded rows via
    // ARRAY_AGG so a post-snapshot correction can't leak its identity.
    // Without a snapshot-visible corrections row there is no release
    // at all: a pre-close replay keeps the residual held. The CLOSED
    // settlement resolves via `original_payment_id` like (a) — a
    // CORRECTION row's own `settlement_id` names the replacement.
    let covered: std::collections::HashSet<Uuid> = out.iter().map(|r| r.settlement_id).collect();
    let uncovered: Vec<Uuid> = ids
        .iter()
        .copied()
        .filter(|s| !covered.contains(s))
        .collect();
    if !uncovered.is_empty() {
        let u_list = uncovered
            .iter()
            .map(|u| format!("'{}'::uuid", u))
            .collect::<Vec<_>>()
            .join(",");
        let mut params: Vec<sea_orm::Value> = vec![entity_id.to_string().into()];
        snap::push_visibility_params(&mut params, token);
        let sql = format!(
            "SELECT x.closed::text AS settlement_id, \
             (MAX(x.created_at) AT TIME ZONE 'UTC')::date::text AS accounting_date, \
             (ARRAY_AGG(x.correction_id ORDER BY x.created_at DESC, \
                        x.correction_id DESC))[1]::text AS correction_id \
             FROM ( \
               SELECT COALESCE(p.settlement_id, c.settlement_id) AS closed, \
                      c.created_at, c.correction_id \
               FROM settlement_corrections c \
               LEFT JOIN payment_records p ON p.payment_id = c.original_payment_id \
                 AND p.entity_id = c.entity_id \
               WHERE {c_ent} AND c.journal_id IS NULL AND {c_vis} \
             ) x \
             WHERE x.closed IN ({u_list}) \
             GROUP BY x.closed",
            c_ent = snap::entity_guard("c", 1),
            c_vis =
                snap::visibility_bound("c", 2, 3, "settlement_corrections", "correction_id", false),
            u_list = u_list,
        );
        let rows = tx
            .query_all(ru::stmt(&sql, params))
            .await
            .map_err(SmeReportError::storage)?;
        for r in &rows {
            out.push(SettlementRelease {
                settlement_id: ru::req_uuid(r, "settlement_id")?,
                date: ru::req_str(r, "accounting_date")?,
                journal_id: None,
                correction_id: ru::opt_uuid(r, "correction_id")?,
            });
        }
    }

    Ok(out)
}

// ---------------------------------------------------------------------------
// GL / control reads
// ---------------------------------------------------------------------------

/// Per-(account, currency) journal balance at `as_of` — the report's
/// `gl_balance` leg. `credit_normal` flips the sign for AP control.
#[allow(clippy::too_many_arguments)]
pub async fn journal_balances(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    token: &SnapshotToken,
    book_id: &Uuid,
    account_ids: &[Uuid],
    as_of: &str,
    credit_normal: bool,
) -> Result<Vec<(Uuid, String, Decimal, Decimal, i64)>, SmeReportError> {
    if account_ids.is_empty() {
        return Ok(vec![]);
    }
    let id_list = account_ids
        .iter()
        .map(|u| format!("'{}'::uuid", u))
        .collect::<Vec<_>>()
        .join(",");
    let mut params: Vec<sea_orm::Value> = vec![
        entity_id.to_string().into(),
        book_id.to_string().into(),
        as_of.to_string().into(),
    ];
    snap::push_visibility_params(&mut params, token);
    let sign = if credit_normal {
        "l.credit_amount - l.debit_amount"
    } else {
        "l.debit_amount - l.credit_amount"
    };
    let f_sign = if credit_normal {
        "l.functional_credit - l.functional_debit"
    } else {
        "l.functional_debit - l.functional_credit"
    };
    let sql = format!(
        "SELECT l.account_id::text AS account_id, l.currency, \
         SUM({sign})::text AS balance, \
         SUM({f_sign})::text AS functional_balance, COUNT(*)::text AS n \
         FROM book_journal_lines l \
         WHERE l.book_id = $2::uuid AND l.accounting_date <= $3::date \
           AND l.account_id IN ({id_list}) AND {vis} \
         GROUP BY l.account_id, l.currency",
        sign = sign,
        f_sign = f_sign,
        id_list = id_list,
        vis = snap::visibility_bound("l", 4, 5, "book_journal_lines", "id", false),
    );
    let rows = tx
        .query_all(ru::stmt(&sql, params))
        .await
        .map_err(SmeReportError::storage)?;
    rows.iter()
        .map(|r| {
            Ok((
                ru::req_uuid(r, "account_id")?,
                ru::req_str(r, "currency")?,
                dec(r, "balance")?,
                dec(r, "functional_balance")?,
                ru::req_str(r, "n")?.parse::<i64>().unwrap_or(0),
            ))
        })
        .collect()
}

/// Distinct control accounts the subledger actually stamped on items —
/// remappings stay visible (items keep the account they materialized
/// under). Mutable-table witness contract as in `items_page`.
#[allow(clippy::too_many_arguments)]
pub async fn stamped_control_accounts(
    tx: &DatabaseTransaction,
    side: ReportSide,
    entity_id: &Uuid,
    token: &SnapshotToken,
    book_id: &Uuid,
) -> Result<Vec<(Uuid, String)>, SmeReportError> {
    let t_items = items_table(side);
    let mut params: Vec<sea_orm::Value> =
        vec![entity_id.to_string().into(), book_id.to_string().into()];
    snap::push_visibility_params(&mut params, token);
    let sql = format!(
        "SELECT DISTINCT i.control_account_id::text AS account_id, i.control_account_number \
         FROM {t_items} i \
         WHERE {ent} AND i.book_id = $2::uuid AND ({journal} OR {event}) \
         ORDER BY i.control_account_number",
        t_items = t_items,
        ent = snap::entity_guard("i", 1),
        journal = snap::journal_proof("i.issue_journal_id", "i.entity_id", 3, 4),
        event = snap::event_proof(
            allocations_table(side),
            "open_item_id",
            "i.open_item_id",
            "i.entity_id",
            3,
            4
        ),
    );
    let rows = tx
        .query_all(ru::stmt(&sql, params))
        .await
        .map_err(SmeReportError::storage)?;
    rows.iter()
        .map(|r| {
            Ok((
                ru::req_uuid(r, "account_id")?,
                ru::req_str(r, "control_account_number")?,
            ))
        })
        .collect()
}

/// The account each note settlement's issue journal booked the control
/// leg to — the document issue plan always writes the control line
/// FIRST (`build_issue_plan`), so the control leg is the journal's
/// `ordinal = 0` line; the sign column is kept only as a sanity gate
/// (a CREDIT_NOTE reduces AR control on the credit leg; a DEBIT_NOTE
/// reduces AP control on the debit leg). Not constrained to the
/// caller's account universe: a note journalled against a remapped or
/// never-item-stamped account still surfaces here so the tie-out can
/// widen the universe instead of silently dropping it.
#[allow(clippy::too_many_arguments)]
pub async fn note_control_accounts(
    tx: &DatabaseTransaction,
    side: ReportSide,
    entity_id: &Uuid,
    token: &SnapshotToken,
    settlement_ids: &[Uuid],
) -> Result<Vec<(Uuid, Uuid)>, SmeReportError> {
    if settlement_ids.is_empty() {
        return Ok(vec![]);
    }
    let s_ids = settlement_ids
        .iter()
        .map(|u| format!("'{}'::uuid", u))
        .collect::<Vec<_>>()
        .join(",");
    let mut params: Vec<sea_orm::Value> = vec![entity_id.to_string().into()];
    snap::push_visibility_params(&mut params, token);
    params.push(entity_id.to_string().into());
    snap::push_visibility_params(&mut params, token);
    let side_col = match side {
        ReportSide::Receivable => "l.credit_amount",
        ReportSide::Payable => "l.debit_amount",
    };
    let sql = format!(
        "SELECT s.settlement_id::text AS settlement_id, l.account_id::text AS account_id \
         FROM {t_settle} s \
         JOIN book_journal_lines l ON l.journal_id = s.journal_id \
         WHERE {s_ent} AND s.settlement_id IN ({s_ids}) \
           AND {l_vis} AND l.ordinal = 0 AND {side_col} > 0 \
         GROUP BY s.settlement_id, l.account_id",
        t_settle = settlements_table(side),
        s_ent = snap::entity_guard("s", 1),
        s_ids = s_ids,
        l_vis = snap::visibility_bound("l", 5, 6, "book_journal_lines", "id", false),
        side_col = side_col,
    );
    let rows = tx
        .query_all(ru::stmt(&sql, params))
        .await
        .map_err(SmeReportError::storage)?;
    rows.iter()
        .map(|r| {
            Ok((
                ru::req_uuid(r, "settlement_id")?,
                ru::req_uuid(r, "account_id")?,
            ))
        })
        .collect()
}

/// Funding accounts the payments lane actually used — the cash-position
/// source set (declared, never name-inferred — the chart has no BANK
/// role, so the accounts a report may call "cash" are exactly the ones
/// money events posted through).
pub async fn funding_accounts(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    token: &SnapshotToken,
    book_id: &Uuid,
) -> Result<Vec<(Uuid, String)>, SmeReportError> {
    let mut params: Vec<sea_orm::Value> =
        vec![entity_id.to_string().into(), book_id.to_string().into()];
    snap::push_visibility_params(&mut params, token);
    params.push(entity_id.to_string().into());
    snap::push_visibility_params(&mut params, token);
    // `payment_records` is mutable-table read: journal witness only — a
    // funding account counts exactly when money actually posted through
    // it (the payment's journal is snapshot-visible).
    let sql = format!(
        "SELECT DISTINCT p.funding_account_id::text AS account_id, a.account_number \
         FROM payment_records p \
         JOIN chart_of_accounts a ON a.id = p.funding_account_id \
         WHERE {p_ent} AND p.book_id = $2::uuid AND {journal} \
           AND {a_vis} \
         ORDER BY a.account_number",
        p_ent = snap::entity_guard("p", 1),
        journal = snap::journal_proof("p.journal_id", "p.entity_id", 3, 4),
        a_vis = snap::visibility_bound("a", 6, 7, "chart_of_accounts", "id", false),
    );
    let rows = tx
        .query_all(ru::stmt(&sql, params))
        .await
        .map_err(SmeReportError::storage)?;
    rows.iter()
        .map(|r| {
            Ok((
                ru::req_uuid(r, "account_id")?,
                ru::req_str(r, "account_number")?,
            ))
        })
        .collect()
}

/// `account_role_mappings` rows for a book — the whole mapping set per
/// role so the report exposes the resolved account per currency without
/// ever inferring by name.
pub async fn role_mappings(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    token: &SnapshotToken,
    book_id: &Uuid,
) -> Result<Vec<(String, Option<String>, Uuid)>, SmeReportError> {
    let mut params: Vec<sea_orm::Value> =
        vec![entity_id.to_string().into(), book_id.to_string().into()];
    snap::push_visibility_params(&mut params, token);
    let sql = format!(
        "SELECT m.account_role, m.currency, m.account_id::text AS account_id \
         FROM account_role_mappings m \
         WHERE {ent} AND m.book_id = $2::uuid AND {vis} \
         ORDER BY m.account_role, (m.currency IS NULL), m.priority, m.account_id",
        ent = snap::entity_guard("m", 1),
        vis = snap::visibility_bound(
            "m",
            3,
            4,
            "account_role_mappings",
            "account_role_mapping_id",
            true
        ),
    );
    let rows = tx
        .query_all(ru::stmt(&sql, params))
        .await
        .map_err(SmeReportError::storage)?;
    rows.iter()
        .map(|r| {
            Ok((
                ru::req_str(r, "account_role")?,
                ru::opt_str(r, "currency")?,
                ru::req_uuid(r, "account_id")?,
            ))
        })
        .collect()
}

/// Filter fingerprint for cursor pinning — a short deterministic digest
/// over (entity, book, filter fields) so a cursor can't be replayed
/// under a different filter (§17.4).
pub fn fingerprint(parts: &[&str]) -> String {
    // Deterministic non-cryptographic fingerprint — enough for a
    // cursor's compat check, never a security primitive.
    let mut h: u64 = 0xcbf29ce484222325;
    for p in parts {
        for b in p.as_bytes() {
            h ^= *b as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
        h ^= 0x7c;
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("{h:016x}")
}
