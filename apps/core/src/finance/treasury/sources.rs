//! Source collection under one recorded snapshot — every forecast and
//! position read binds to the same xmin:xmax:xip vector captured first,
//! so dependent reads never mix snapshots (handoff §11.2, §781).
//!
//! Capture path: `txid_current_snapshot()` is read inside the current
//! transaction; every subsequent source statement replays that vector
//! through [`snap::visibility_bound`] (append-only tables bound by their
//! own xmin — exact replay; mutable headers like open items read the
//! current version + an append-only witness at the snapshot, the C08
//! semantics). Payment intents derive "scheduled" from the append-only
//! `payment_intent_events` stream — lifecycle is event truth, never the
//! mutable header.

use chrono::{DateTime, NaiveDate, Utc};
use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DatabaseTransaction};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::finance::reporting::sme::snapshot as snap;
use crate::finance::reporting::sme::types::SnapshotToken;
use crate::render::format_money;

use super::error::TreasuryError;
use super::rowutil as ru;
use super::types::*;

/// The recorded read cutoff — accounting boundary + wall-clock + the
/// snapshot vector every bound statement replays.
#[derive(Debug, Clone)]
pub struct Cutoff {
    pub as_of: NaiveDate,
    pub read_at: String,
    pub snapshot: SnapshotToken,
    pub snapshot_text: String,
}

/// One declared cash account's confirmed position.
#[derive(Debug, Clone)]
pub struct CashPosition {
    pub cash_account_id: Uuid,
    pub cash_key: String,
    pub account_id: Uuid,
    pub bank_account_id: Option<Uuid>,
    pub role: String,
    pub currency: String,
    pub status: String,
    /// Book balance in account currency (Σ debit − Σ credit ≤ as_of).
    pub book_balance: Decimal,
    /// Book balance in functional currency (Σ functional_debit −
    /// functional_credit — the ledger carries the functional fold).
    pub book_balance_functional: Decimal,
    /// Bank-reported balance (Σ committed statement CREDIT − DEBIT) —
    /// `None` when the account has no linked bank connector row.
    pub bank_reported: Option<Decimal>,
    /// Declared restricted portion (account currency).
    pub restricted: Decimal,
    /// available = book_balance − restricted. Expected/scheduled flows
    /// never enter this number.
    pub available: Decimal,
    /// `restricted` folded to functional (None when no rate exists).
    pub restricted_functional: Option<Decimal>,
}

/// One source's manifest row — what was read, when it was last written,
/// whether it is stale at the recorded cutoff.
#[derive(Debug, Clone)]
pub struct SourceStatus {
    pub kind: String,
    pub watermark: Option<DateTime<Utc>>,
    /// `READY` (contributed rows), `EMPTY` (no rows — valid, not stale).
    pub state: String,
    pub stale: bool,
    pub item_count: i64,
}

/// A flow that could not fold to functional — disclosed, never dropped
/// silently.
#[derive(Debug, Clone)]
pub struct Unconverted {
    pub state: String,
    pub source_kind: String,
    pub source_id: String,
    pub currency: String,
    pub amount: Decimal,
}

/// Everything a forecast fold needs.
#[derive(Debug)]
pub struct Collected {
    pub cutoff: Cutoff,
    pub functional_currency: String,
    pub accounts: Vec<CashPosition>,
    pub flows: Vec<Flow>,
    pub sources: Vec<SourceStatus>,
    pub unconverted: Vec<Unconverted>,
    /// Canonical input rows for the replayable manifest.
    pub input_items: Vec<Value>,
    /// fx provenance entries (deduped per bound version).
    pub fx_provenance: Vec<Value>,
    /// Registered assumptions (all statuses) for the manifest.
    pub assumptions_manifest: Vec<Value>,
    /// Flows outside the horizon: (count, functional amount) — disclosed.
    pub beyond_horizon_count: i64,
    pub beyond_horizon_amount: Decimal,
}

/// Capture the cutoff: wall-clock + the transaction-snapshot vector.
/// `as_of = None` binds reads to the database's CURRENT_DATE inside the
/// same statement — the "now" positions/cover answer, never the app's
/// clock.
pub async fn capture_cutoff(
    tx: &DatabaseTransaction,
    as_of: Option<NaiveDate>,
) -> Result<Cutoff, TreasuryError> {
    let row = tx
        .query_one(ru::stmt(
            "SELECT clock_timestamp()::text AS read_at, \
             COALESCE($1::date, CURRENT_DATE)::text AS as_of, \
             txid_current_snapshot()::text AS snap",
            vec![as_of.map(|d| d.to_string()).into()],
        ))
        .await
        .map_err(TreasuryError::storage)?
        .ok_or_else(|| TreasuryError::dependency("cutoff_missing"))?;
    let read_at = ru::req_str(&row, "read_at")?;
    let as_of = NaiveDate::parse_from_str(&ru::req_str(&row, "as_of")?, "%Y-%m-%d")
        .map_err(|_| TreasuryError::dependency("cutoff_asof_decode"))?;
    let snapshot_text = ru::req_str(&row, "snap")?;
    let snapshot = SnapshotToken::parse(&snapshot_text)
        .ok_or_else(|| TreasuryError::dependency("snapshot_decode"))?;
    Ok(Cutoff {
        as_of,
        read_at,
        snapshot,
        snapshot_text,
    })
}

fn push_vis(token: &SnapshotToken) -> Vec<sea_orm::Value> {
    let mut params = Vec::new();
    snap::push_visibility_params(&mut params, token);
    params
}

/// The entity's functional currency (from `legal_entity_profile`).
pub async fn functional_currency(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
) -> Result<String, TreasuryError> {
    ru::query_value(
        tx,
        "SELECT functional_currency AS v FROM legal_entity_profile WHERE entity_id = $1",
        vec![entity_id.into()],
    )
    .await?
    .ok_or_else(|| TreasuryError::not_found("legal_entity_profile", entity_id))
}

// ---------------------------------------------------------------------------
// confirmed cash — declared accounts + ledger + bank lines
// ---------------------------------------------------------------------------

/// Confirmed positions for the declared ACTIVE cash accounts.
pub async fn collect_positions(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    book_id: Uuid,
    cutoff: &Cutoff,
) -> Result<
    (
        Vec<CashPosition>,
        Option<DateTime<Utc>>,
        Option<DateTime<Utc>>,
    ),
    TreasuryError,
> {
    // $1 entity, $2 book, $3 xmax, $4 xips, $5 as_of
    // The latest revision decides: an account no longer counted must not fall
    // back to the revision that counted it.
    let cash_vis = snap::visibility_bound(
        "a",
        3,
        4,
        "treasury_cash_accounts",
        "cash_account_id",
        false,
    );
    let sql = format!(
        "SELECT * FROM (SELECT DISTINCT ON (a.cash_key) \
           a.cash_account_id::text AS cash_account_id, a.cash_key, a.revision, \
           a.supersedes::text AS supersedes, a.account_id::text AS account_id, \
           a.bank_account_id::text AS bank_account_id, a.role, a.currency, \
           a.restricted_amount::text AS restricted_amount, a.restricted_reason, \
           a.status, a.created_by, a.created_at::text AS created_at \
         FROM treasury_cash_accounts a \
         WHERE a.entity_id = $1 AND a.book_id = $2 AND {cash_vis} \
         ORDER BY a.cash_key, a.revision DESC) latest \
         WHERE latest.status = 'ACTIVE' ORDER BY latest.cash_key"
    );
    let mut params = vec![entity_id.into(), book_id.into()];
    params.extend(push_vis(&cutoff.snapshot));
    params.push(cutoff.as_of.to_string().into());
    let acct_rows = tx
        .query_all(ru::stmt(&sql, params))
        .await
        .map_err(TreasuryError::storage)?;

    let mut out = Vec::new();
    for r in &acct_rows {
        let account_id = ru::req_uuid(r, "account_id")?;
        // Book balance: Σ over journal lines on this ledger account ≤ as_of.
        let line_vis = snap::visibility_bound("l", 3, 4, "book_journal_lines", "id", false);
        let bal_sql = format!(
            "SELECT \
               COALESCE(SUM(l.debit_amount - l.credit_amount), 0)::text AS native_bal, \
               COALESCE(SUM(l.functional_debit - l.functional_credit), 0)::text AS func_bal \
             FROM book_journal_lines l \
             WHERE l.book_id = $2 AND l.account_id = $1 \
               AND l.accounting_date <= $5::date AND {line_vis}"
        );
        let mut bp = vec![account_id.into(), book_id.into()];
        bp.extend(push_vis(&cutoff.snapshot));
        bp.push(cutoff.as_of.to_string().into());
        let bal_row = tx
            .query_one(ru::stmt(&bal_sql, bp))
            .await
            .map_err(TreasuryError::storage)?
            .ok_or_else(|| TreasuryError::dependency("balance_missing"))?;
        let book_balance = ru::req_decimal(&bal_row, "native_bal")?;
        let book_balance_functional = ru::req_decimal(&bal_row, "func_bal")?;

        // Bank-reported: committed statement lines on the linked account.
        let bank_reported = match ru::opt_uuid(r, "bank_account_id")? {
            Some(bank_id) => {
                let b_vis = snap::visibility_bound(
                    "b",
                    2,
                    3,
                    "bank_statement_lines",
                    "bank_line_id",
                    false,
                );
                let b_sql = format!(
                    "SELECT COALESCE(SUM(CASE WHEN b.direction = 'CREDIT' \
                       THEN b.amount ELSE -b.amount END), 0)::text AS v \
                     FROM bank_statement_lines b \
                     WHERE b.bank_account_id = $1 AND b.booking_date <= $4::date AND {b_vis}"
                );
                let mut bpp = vec![bank_id.into()];
                bpp.extend(push_vis(&cutoff.snapshot));
                bpp.push(cutoff.as_of.to_string().into());
                let v = ru::query_value(tx, &b_sql, bpp).await?;
                Some(
                    v.and_then(|s| s.parse::<Decimal>().ok())
                        .unwrap_or(Decimal::ZERO),
                )
            }
            None => None,
        };
        let restricted = ru::req_decimal(r, "restricted_amount")?;
        out.push(CashPosition {
            cash_account_id: ru::req_uuid(r, "cash_account_id")?,
            cash_key: ru::req_str(r, "cash_key")?,
            account_id,
            bank_account_id: ru::opt_uuid(r, "bank_account_id")?,
            role: ru::req_str(r, "role")?,
            currency: ru::req_str(r, "currency")?,
            status: ru::req_str(r, "status")?,
            book_balance,
            book_balance_functional,
            bank_reported,
            restricted,
            available: book_balance - restricted,
            restricted_functional: None,
        });
    }

    let ledger_wm = watermark_book_id(
        tx,
        "book_journal_lines",
        "id",
        "posted_at",
        book_id,
        &cutoff.snapshot,
    )
    .await?;
    let bank_wm = watermark_bank(tx, entity_id, &cutoff.snapshot).await?;
    Ok((out, ledger_wm, bank_wm))
}

async fn watermark_book_id(
    tx: &DatabaseTransaction,
    table: &str,
    pk: &str,
    col: &str,
    book_id: Uuid,
    token: &SnapshotToken,
) -> Result<Option<DateTime<Utc>>, TreasuryError> {
    let v = snap::visibility_bound("a", 2, 3, table, pk, false);
    let mut params = vec![book_id.into()];
    params.extend(push_vis(token));
    let sql = format!("SELECT MAX(a.{col})::text AS v FROM {table} a WHERE a.book_id = $1 AND {v}");
    let got = ru::query_value(tx, &sql, params).await?;
    Ok(got.and_then(|s| ru::parse_ts(&s)))
}

async fn watermark_bank(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    token: &SnapshotToken,
) -> Result<Option<DateTime<Utc>>, TreasuryError> {
    let v = snap::visibility_bound("a", 2, 3, "bank_statement_lines", "bank_line_id", false);
    let mut params = vec![entity_id.into()];
    params.extend(push_vis(token));
    let got = ru::query_value(
        tx,
        &format!("SELECT MAX(a.committed_at)::text AS v FROM bank_statement_lines a WHERE a.entity_id = $1 AND {v}"),
        params,
    )
    .await?;
    Ok(got.and_then(|s| ru::parse_ts(&s)))
}

// ---------------------------------------------------------------------------
// scheduled — approved C05 intents via the append-only event stream
// ---------------------------------------------------------------------------

/// Snapshot-faithful scheduled outflows: an intent is scheduled iff an
/// APPROVED event is snapshot-visible and no terminal event is. The
/// mutable `payment_intents` row only supplies its (insert-immutable)
/// material columns.
pub async fn collect_scheduled_intents(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    book_id: Uuid,
    cutoff: &Cutoff,
) -> Result<Vec<(Uuid, Decimal, String, String, Uuid)>, TreasuryError> {
    let vis_e = snap::visibility_bound("e", 3, 4, "payment_intent_events", "event_id", false);
    let vis_e2 = snap::visibility_bound("e2", 3, 4, "payment_intent_events", "event_id", false);
    let sql = format!(
        "SELECT i.intent_id::text AS intent_id, i.total::text AS total, \
         i.currency, i.value_date::text AS value_date, \
         i.funding_account_id::text AS funding_account_id \
         FROM payment_intents i \
         WHERE i.entity_id = $1 AND i.book_id = $2 \
           AND EXISTS (SELECT 1 FROM payment_intent_events e \
              WHERE e.intent_id = i.intent_id AND e.kind = 'APPROVED' AND {vis_e}) \
           AND NOT EXISTS (SELECT 1 FROM payment_intent_events e2 \
              WHERE e2.intent_id = i.intent_id \
                AND e2.kind IN ('REJECTED','CANCELLED','RELEASED_SANDBOX', \
                                'PAID','FILE_RETURNED') AND {vis_e2}) \
         ORDER BY i.value_date, i.intent_id"
    );
    let mut params = vec![entity_id.into(), book_id.into()];
    params.extend(push_vis(&cutoff.snapshot));
    let rows = tx
        .query_all(ru::stmt(&sql, params))
        .await
        .map_err(TreasuryError::storage)?;
    let mut out = Vec::new();
    for r in &rows {
        out.push((
            ru::req_uuid(r, "intent_id")?,
            ru::req_decimal(r, "total")?,
            ru::req_str(r, "currency")?,
            ru::req_str(r, "value_date")?,
            ru::req_uuid(r, "funding_account_id")?,
        ));
    }
    Ok(out)
}

/// The scheduled-commitment watermark.
pub async fn intents_watermark(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    token: &SnapshotToken,
) -> Result<Option<DateTime<Utc>>, TreasuryError> {
    let v = snap::visibility_bound("a", 2, 3, "payment_intent_events", "event_id", false);
    let mut params = vec![entity_id.into()];
    params.extend(push_vis(token));
    let got = ru::query_value(
        tx,
        &format!("SELECT MAX(a.created_at)::text AS v FROM payment_intent_events a WHERE a.entity_id = $1 AND {v}"),
        params,
    )
    .await?;
    Ok(got.and_then(|s| ru::parse_ts(&s)))
}

// ---------------------------------------------------------------------------
// expected — open items, assumptions, intercompany
// ---------------------------------------------------------------------------

/// AR/AP open items (lifecycle OPEN) under the snapshot — the mutable
/// row's `open_amount` is the current fact; the issue journal is the
/// append-only existence witness (C08 mutable-header semantics).
pub async fn collect_open_items(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    book_id: Uuid,
    cutoff: &Cutoff,
    ar: bool,
) -> Result<Vec<(Uuid, Decimal, String, String)>, TreasuryError> {
    let (table, pk) = if ar {
        ("ar_open_items", "open_item_id")
    } else {
        ("ap_open_items", "open_item_id")
    };
    let row_vis = snap::visibility_bound("i", 3, 4, table, pk, false);
    let journal_vis = snap::visibility_bound("jp", 3, 4, "book_journals", "id", false);
    let sql = format!(
        "SELECT i.{pk}::text AS item_id, i.open_amount::text AS open_amount, \
         i.currency, i.due_date::text AS due_date \
         FROM {table} i \
         WHERE i.entity_id = $1 AND i.book_id = $2 AND i.lifecycle = 'OPEN' \
           AND {row_vis} \
           AND EXISTS (SELECT 1 FROM book_journals jp \
              WHERE jp.id = i.issue_journal_id AND jp.entity_id = i.entity_id AND {journal_vis}) \
         ORDER BY i.due_date, i.{pk}"
    );
    let mut params = vec![entity_id.into(), book_id.into()];
    params.extend(push_vis(&cutoff.snapshot));
    let rows = tx
        .query_all(ru::stmt(&sql, params))
        .await
        .map_err(TreasuryError::storage)?;
    let mut out = Vec::new();
    for r in &rows {
        out.push((
            ru::req_uuid(r, "item_id")?,
            ru::req_decimal(r, "open_amount")?,
            ru::req_str(r, "currency")?,
            ru::req_str(r, "due_date")?,
        ));
    }
    Ok(out)
}

/// Watermark for an open-items table.
pub async fn open_items_watermark(
    tx: &DatabaseTransaction,
    table: &str,
    entity_id: Uuid,
    book_id: Uuid,
    token: &SnapshotToken,
) -> Result<Option<DateTime<Utc>>, TreasuryError> {
    let v = snap::visibility_bound("a", 3, 4, table, "open_item_id", false);
    let mut params = vec![entity_id.into(), book_id.into()];
    params.extend(push_vis(token));
    let got = ru::query_value(
        tx,
        &format!("SELECT MAX(a.updated_at)::text AS v FROM {table} a WHERE a.entity_id = $1 AND a.book_id = $2 AND {v}"),
        params,
    )
    .await?;
    Ok(got.and_then(|s| ru::parse_ts(&s)))
}

/// Pending intercompany plans — `recorded_side` A = DUE_FROM (inflow-ish),
/// B = DUE_TO (outflow-ish); pending states only.
pub async fn collect_ic_operations(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    book_id: Uuid,
    cutoff: &Cutoff,
) -> Result<Vec<(Uuid, Decimal, String, String, String)>, TreasuryError> {
    let vis_o = snap::visibility_bound("o", 3, 4, "ic_operations", "operation_id", false);
    let sql = format!(
        "SELECT o.operation_id::text AS operation_id, \
         o.transaction_amount::text AS amount, o.transaction_currency, \
         o.accounting_date::text AS accounting_date, o.recorded_side \
         FROM ic_operations o \
         WHERE o.entity_id = $1 AND o.book_id = $2 \
           AND o.state IN ('PREPARED','PENDING_ACCEPTANCE','SIDE_A_COMMITTED','SIDE_B_COMMITTED') \
           AND {vis_o} \
         ORDER BY o.accounting_date, o.operation_id"
    );
    let mut params = vec![entity_id.into(), book_id.into()];
    params.extend(push_vis(&cutoff.snapshot));
    let rows = tx
        .query_all(ru::stmt(&sql, params))
        .await
        .map_err(TreasuryError::storage)?;
    let mut out = Vec::new();
    for r in &rows {
        out.push((
            ru::req_uuid(r, "operation_id")?,
            ru::req_decimal(r, "amount")?,
            ru::req_str(r, "transaction_currency")?,
            ru::req_str(r, "accounting_date")?,
            ru::req_str(r, "recorded_side")?,
        ));
    }
    Ok(out)
}

/// The ic watermark.
pub async fn ic_watermark(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    token: &SnapshotToken,
) -> Result<Option<DateTime<Utc>>, TreasuryError> {
    let v = snap::visibility_bound("a", 2, 3, "ic_operations", "operation_id", false);
    let mut params = vec![entity_id.into()];
    params.extend(push_vis(token));
    let got = ru::query_value(
        tx,
        &format!("SELECT MAX(a.updated_at)::text AS v FROM ic_operations a WHERE a.entity_id = $1 AND {v}"),
        params,
    )
    .await?;
    Ok(got.and_then(|s| ru::parse_ts(&s)))
}

/// The assumptions watermark — `source_as_of` is the source-data date.
pub async fn assumptions_watermark(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    book_id: Uuid,
    token: &SnapshotToken,
) -> Result<Option<DateTime<Utc>>, TreasuryError> {
    let v = snap::visibility_bound("a", 3, 4, "treasury_assumptions", "assumption_id", false);
    let mut params = vec![entity_id.into(), book_id.into()];
    params.extend(push_vis(token));
    let got = ru::query_value(
        tx,
        &format!("SELECT MAX(a.source_as_of)::text AS v FROM treasury_assumptions a WHERE a.entity_id = $1 AND a.book_id = $2 AND {v}"),
        params,
    )
    .await?;
    Ok(got.and_then(|s| {
        NaiveDate::parse_from_str(&s, "%Y-%m-%d")
            .ok()
            .and_then(|d| d.and_hms_opt(0, 0, 0))
            .map(|d| DateTime::<Utc>::from_naive_utc_and_offset(d, Utc))
    }))
}

// ---------------------------------------------------------------------------
// cover math (suggestion apply)
// ---------------------------------------------------------------------------

/// Confirmed cover for a funding account: declared ACTIVE mapping's
/// CURRENT book balance − restricted − scheduled commitments with
/// value_date ≤ the new intent's. Expected flows never participate.
pub async fn cover_for_funding(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    book_id: Uuid,
    funding_account_id: Uuid,
    as_of_value_date: NaiveDate,
) -> Result<CoverCheck, TreasuryError> {
    // Confirmed is a now-fact — the ledger bound is the current date,
    // not the intent's value date.
    let cutoff = capture_cutoff(tx, None).await?;
    // Serialize cover checks per (entity, funding account) — two applies
    // funding from the same account never interleave.
    tx.execute(ru::stmt(
        "SELECT pg_advisory_xact_lock(hashtext($1::text))",
        vec![format!("treasury:cover:{entity_id}:{funding_account_id}").into()],
    ))
    .await
    .map_err(TreasuryError::storage)?;

    let accounts = current_active_accounts(tx, entity_id, book_id, &cutoff).await?;
    let acct = accounts
        .iter()
        .find(|a| a.account_id == funding_account_id && a.status == "ACTIVE")
        .ok_or_else(|| TreasuryError::forbidden("undeclared_funding_account"))?;

    let intents = collect_scheduled_intents(tx, entity_id, book_id, &cutoff).await?;
    let scheduled: Decimal = intents
        .iter()
        .filter(|(_, _, _, vd, acct_id)| {
            NaiveDate::parse_from_str(vd, "%Y-%m-%d")
                .map(|d| d <= as_of_value_date)
                .unwrap_or(false)
                && *acct_id == funding_account_id
        })
        .map(|(_, total, _, _, _)| *total)
        .sum();

    Ok(CoverCheck {
        cutoff_snapshot: cutoff.snapshot_text.clone(),
        account_id: funding_account_id,
        currency: acct.currency.clone(),
        confirmed_balance: acct.book_balance,
        restricted: acct.restricted,
        scheduled_to_date: scheduled,
        headroom: acct.book_balance - acct.restricted - scheduled,
    })
}

/// Current ACTIVE accounts (unbound timestamp — cover is a now-decision;
/// the recorded snapshot still rides the check output).
async fn current_active_accounts(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    book_id: Uuid,
    cutoff: &Cutoff,
) -> Result<Vec<CashPosition>, TreasuryError> {
    let (accounts, _, _) = collect_positions(tx, entity_id, book_id, cutoff).await?;
    Ok(accounts)
}

/// The recorded cover verdict carried on the suggestion + denial detail.
#[derive(Debug, Clone)]
pub struct CoverCheck {
    pub cutoff_snapshot: String,
    pub account_id: Uuid,
    pub currency: String,
    pub confirmed_balance: Decimal,
    pub restricted: Decimal,
    pub scheduled_to_date: Decimal,
    pub headroom: Decimal,
}

impl CoverCheck {
    /// The JSON carried in `rationale`/`cover_check` — always showing the
    /// separation: confirmed minus restricted minus scheduled; expected is
    /// never in the number.
    pub fn to_json(&self) -> Value {
        json!({
            "snapshot": self.cutoff_snapshot,
            "account_id": self.account_id.to_string(),
            "currency": self.currency,
            "confirmed_balance": format_money(&self.confirmed_balance),
            "restricted": format_money(&self.restricted),
            "scheduled_to_date": format_money(&self.scheduled_to_date),
            "headroom": format_money(&self.headroom),
            "basis": "confirmed_minus_restricted_minus_scheduled",
        })
    }
}

// ---------------------------------------------------------------------------
// the shared flow collection — positions and the forecast both fold this
// ---------------------------------------------------------------------------

/// Every expected/scheduled flow under the snapshot, folded to functional
/// via stored rates (identity in functional currency; unconvertible flows
/// disclosed + folded zero — never silently dropped).
pub struct FlowCollection {
    pub flows: Vec<Flow>,
    pub unconverted: Vec<Unconverted>,
    pub fx_provenance: Vec<Value>,
    /// Canonical manifest input rows (ids/dates/amounts/currencies/fx —
    /// no wall-clock) sorted for a stable inputs_digest.
    pub input_items: Vec<Value>,
    /// Registered assumptions incl. WITHDRAWN (manifest completeness).
    pub assumptions_manifest: Vec<Value>,
    /// Per-source status rows for the manifest.
    pub sources: Vec<SourceStatus>,
    /// Flows beyond the horizon — disclosed, not folded.
    pub beyond_horizon_count: i64,
    pub beyond_horizon_amount: Decimal,
}

/// Collect + fold every source. `as_of` bounds ledger/open-item reads;
/// `horizon_weeks` buckets dates; `read_at` + `source_max_age_secs` mark
/// stale watermarks.
pub async fn collect_flows(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    book_id: Uuid,
    cutoff: &Cutoff,
    functional: &str,
    horizon_weeks: i32,
    source_max_age_secs: i64,
) -> Result<FlowCollection, TreasuryError> {
    let as_of_dt = cutoff
        .as_of
        .and_hms_opt(0, 0, 0)
        .map(|t| DateTime::<Utc>::from_naive_utc_and_offset(t, Utc))
        .unwrap_or_else(Utc::now);
    let mut sources: Vec<SourceStatus> = Vec::new();
    let mut flows: Vec<Flow> = Vec::new();
    let mut unconverted: Vec<Unconverted> = Vec::new();
    let mut fx_prov: Vec<Value> = Vec::new();
    let mut fx_seen: std::collections::HashSet<Uuid> = std::collections::HashSet::new();
    let mut input_items: Vec<Value> = Vec::new();
    let mut beyond_count = 0i64;
    let mut beyond_amt = Decimal::ZERO;

    let as_of = cutoff.as_of;
    let mut push = |flow: Flow, items: &mut Vec<Value>| {
        items.push(flow_manifest(&flow, as_of));
        flows.push(flow);
    };

    // --- scheduled intents -------------------------------------------------
    let intents = collect_scheduled_intents(tx, entity_id, book_id, cutoff).await?;
    let intent_count = intents.len() as i64;
    for (id, total, ccy, value_date, _acct) in intents {
        let date = NaiveDate::parse_from_str(&value_date, "%Y-%m-%d").unwrap_or(cutoff.as_of);
        let flow = Flow {
            source_kind: "PAYMENT_INTENT".into(),
            source_id: id.to_string(),
            date,
            overdue: date < cutoff.as_of,
            state: FlowState::ScheduledOut,
            amount: total,
            currency: ccy,
            functional: None,
            fx: None,
        };
        let f = fold(
            tx,
            entity_id,
            functional,
            flow,
            &mut unconverted,
            &mut fx_prov,
            &mut fx_seen,
        )
        .await?;
        push(f, &mut input_items);
    }
    let intent_wm = intents_watermark(tx, entity_id, &cutoff.snapshot).await?;
    sources.push(status(
        "payment_intents",
        intent_wm,
        intent_count,
        as_of_dt,
        source_max_age_secs,
    ));

    // --- open items --------------------------------------------------------
    for ar in [true, false] {
        let items = collect_open_items(tx, entity_id, book_id, cutoff, ar).await?;
        let count = items.len() as i64;
        for (item, amt, ccy, due) in items {
            let date = NaiveDate::parse_from_str(&due, "%Y-%m-%d").unwrap_or(cutoff.as_of);
            let flow = Flow {
                source_kind: if ar { "AR_OPEN_ITEM" } else { "AP_OPEN_ITEM" }.into(),
                source_id: item.to_string(),
                date,
                overdue: date < cutoff.as_of,
                state: if ar {
                    FlowState::ExpectedIn
                } else {
                    FlowState::ExpectedOut
                },
                amount: amt,
                currency: ccy,
                functional: None,
                fx: None,
            };
            let f = fold(
                tx,
                entity_id,
                functional,
                flow,
                &mut unconverted,
                &mut fx_prov,
                &mut fx_seen,
            )
            .await?;
            push(f, &mut input_items);
        }
        let wm = open_items_watermark(
            tx,
            if ar { "ar_open_items" } else { "ap_open_items" },
            entity_id,
            book_id,
            &cutoff.snapshot,
        )
        .await?;
        sources.push(status(
            if ar { "ar_open_items" } else { "ap_open_items" },
            wm,
            count,
            as_of_dt,
            source_max_age_secs,
        ));
    }

    // --- registered assumptions ---------------------------------------------
    let assumptions = super::rows::current_assumptions(
        tx,
        entity_id,
        book_id,
        Some((
            bound_for("treasury_assumptions", "assumption_id"),
            push_vis(&cutoff.snapshot),
        )),
    )
    .await?;
    let mut assumptions_manifest = Vec::new();
    let mut active_count = 0i64;
    for a in &assumptions {
        assumptions_manifest.push(json!({
            "assumption_id": a.assumption_id.to_string(),
            "revision": a.revision,
            "kind": a.kind,
            "amount": format_money(&a.amount),
            "currency": a.currency,
            "expected_date": a.expected_date,
            "source_label": a.source_label,
            "source_as_of": a.source_as_of,
            "status": a.status,
        }));
        if a.status != "ACTIVE" {
            continue;
        }
        active_count += 1;
        let date = NaiveDate::parse_from_str(&a.expected_date, "%Y-%m-%d").unwrap_or(cutoff.as_of);
        let state = match a.kind.as_str() {
            "EXPECTED_INFLOW" | "INTERCOMPANY_IN" => FlowState::ExpectedIn,
            _ => FlowState::ExpectedOut,
        };
        let flow = Flow {
            source_kind: "ASSUMPTION".into(),
            source_id: a.assumption_id.to_string(),
            date,
            overdue: date < cutoff.as_of,
            state,
            amount: a.amount,
            currency: a.currency.clone(),
            functional: None,
            fx: None,
        };
        let f = fold(
            tx,
            entity_id,
            functional,
            flow,
            &mut unconverted,
            &mut fx_prov,
            &mut fx_seen,
        )
        .await?;
        push(f, &mut input_items);
    }
    let asm_wm = assumptions_watermark(tx, entity_id, book_id, &cutoff.snapshot).await?;
    sources.push(status(
        "treasury_assumptions",
        asm_wm,
        active_count,
        as_of_dt,
        source_max_age_secs,
    ));

    // --- intercompany plans --------------------------------------------------
    let ic = collect_ic_operations(tx, entity_id, book_id, cutoff).await?;
    let ic_count = ic.len() as i64;
    for (op, amt, ccy, date_s, side) in ic {
        let date = NaiveDate::parse_from_str(&date_s, "%Y-%m-%d").unwrap_or(cutoff.as_of);
        let flow = Flow {
            source_kind: "IC_OPERATION".into(),
            source_id: op.to_string(),
            date,
            overdue: date < cutoff.as_of,
            state: if side == "A" {
                FlowState::ExpectedIn
            } else {
                FlowState::ExpectedOut
            },
            amount: amt,
            currency: ccy,
            functional: None,
            fx: None,
        };
        let f = fold(
            tx,
            entity_id,
            functional,
            flow,
            &mut unconverted,
            &mut fx_prov,
            &mut fx_seen,
        )
        .await?;
        push(f, &mut input_items);
    }
    let ic_wm = ic_watermark(tx, entity_id, &cutoff.snapshot).await?;
    sources.push(status(
        "ic_operations",
        ic_wm,
        ic_count,
        as_of_dt,
        source_max_age_secs,
    ));

    // --- ledger + bank source rows (no flows; they are confirmed) -------------
    let ledger_wm = watermark_book_id(
        tx,
        "book_journal_lines",
        "id",
        "posted_at",
        book_id,
        &cutoff.snapshot,
    )
    .await?;
    let bank_wm = watermark_bank(tx, entity_id, &cutoff.snapshot).await?;
    sources.push(status(
        "ledger_balances",
        ledger_wm,
        0,
        as_of_dt,
        source_max_age_secs,
    ));
    sources.push(status(
        "bank_statements",
        bank_wm,
        0,
        as_of_dt,
        source_max_age_secs,
    ));

    // --- beyond-horizon disclosure --------------------------------------------
    for f in &flows {
        if super::projection::week_index(cutoff.as_of, f.date, horizon_weeks).is_none() {
            beyond_count += 1;
            beyond_amt += f.functional.unwrap_or(Decimal::ZERO);
        }
    }

    input_items.sort_by(|a, b| {
        let ka = format!(
            "{}:{}",
            a["src"].as_str().unwrap_or(""),
            a["id"].as_str().unwrap_or("")
        );
        let kb = format!(
            "{}:{}",
            b["src"].as_str().unwrap_or(""),
            b["id"].as_str().unwrap_or("")
        );
        ka.cmp(&kb)
    });

    Ok(FlowCollection {
        flows,
        unconverted,
        fx_provenance: fx_prov,
        input_items,
        assumptions_manifest,
        sources,
        beyond_horizon_count: beyond_count,
        beyond_horizon_amount: beyond_amt,
    })
}

/// The manifest row for one flow — the replayable input record.
fn flow_manifest(f: &Flow, as_of: NaiveDate) -> Value {
    json!({
        "src": f.source_kind,
        "id": f.source_id,
        "date": f.date.to_string(),
        "as_of": as_of.to_string(),
        "overdue": f.overdue,
        "state": f.state.measure(),
        "amount": format_money(&f.amount),
        "currency": f.currency,
        "functional": f.functional.map(|v| format_money(&v)),
        "fx": f.fx.clone().unwrap_or(Value::Null),
    })
}

/// One source's manifest status — watermark age vs the requested
/// accounting cutoff: a source is stale when its freshest declared data
/// is more than `max_age_secs` behind the as-of date the forecast speaks
/// about. Wall-clock read time never enters the verdict.
fn status(
    kind: &str,
    watermark: Option<DateTime<Utc>>,
    item_count: i64,
    as_of: DateTime<Utc>,
    max_age_secs: i64,
) -> SourceStatus {
    let stale = match watermark {
        None => false, // EMPTY is honest — a source with no rows isn't stale
        Some(w) => max_age_secs > 0 && (as_of - w).num_seconds() > max_age_secs,
    };
    SourceStatus {
        kind: kind.to_string(),
        watermark,
        state: if item_count == 0 { "EMPTY" } else { "READY" }.to_string(),
        stale,
        item_count,
    }
}

/// The visibility-bound SQL fragment for a treasury-owned append-only
/// table (self-contained — `rows` needs the string + params separately).
fn bound_for(table: &str, pk: &str) -> String {
    snap::visibility_bound("a", 3, 4, table, pk, false)
}

/// Convert one flow to functional via `fx::rates::resolve` at the flow's
/// event date; functional-currency flows fold identity.
async fn fold(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    functional: &str,
    mut flow: Flow,
    unconverted: &mut Vec<Unconverted>,
    fx_prov: &mut Vec<Value>,
    fx_seen: &mut std::collections::HashSet<Uuid>,
) -> Result<Flow, TreasuryError> {
    if flow.currency == functional {
        flow.functional = Some(flow.amount);
        flow.fx = Some(json!({"basis": "functional_identity"}));
        return Ok(flow);
    }
    let tx_ccy = crate::finance::context::values::CurrencyCode::parse(&flow.currency)
        .map_err(|e| TreasuryError::dependency(format!("ccy_parse:{e}")))?;
    let fn_ccy = crate::finance::context::values::CurrencyCode::parse(functional)
        .map_err(|e| TreasuryError::dependency(format!("ccy_parse:{e}")))?;
    let value_date = crate::finance::context::values::AccountingDate::from_naive(flow.date);
    let bound =
        crate::finance::fx::rates::resolve(tx, &entity_id, &tx_ccy, &fn_ccy, None, &value_date)
            .await
            .map_err(|e| TreasuryError::dependency(format!("fx:{}:{}", e.code(), e.reason())))?;
    match bound {
        Some(b) => {
            use rust_decimal::RoundingStrategy::MidpointNearestEven;
            let converted = flow.amount * b.rate.value();
            flow.functional = Some(converted.round_dp_with_strategy(4, MidpointNearestEven));
            flow.fx = Some(json!({
                "rate_version_id": b.rate_version_id.to_string(),
                "rate_id": b.rate_id.to_string(),
                "rate": b.rate.value().to_string(),
                "value_date": b.value_date.to_db_string(),
            }));
            if fx_seen.insert(b.rate_version_id) {
                fx_prov.push(json!({
                    "rate_version_id": b.rate_version_id.to_string(),
                    "base_currency": flow.currency,
                    "quote_currency": functional,
                    "rate": b.rate.value().to_string(),
                    "value_date": b.value_date.to_db_string(),
                }));
            }
        }
        None => {
            unconverted.push(Unconverted {
                state: flow.state.measure().to_string(),
                source_kind: flow.source_kind.clone(),
                source_id: flow.source_id.clone(),
                currency: flow.currency.clone(),
                amount: flow.amount,
            });
        }
    }
    Ok(flow)
}
