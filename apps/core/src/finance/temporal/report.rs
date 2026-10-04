//! The two-clock report reads (§15.2, §17.4).
//!
//! Every query applies **both** clocks:
//!
//! * the accounting bound — `accounting_date <= to` (and `>= from` for
//!   the in-window fold) — "as accounted for date D";
//! * the recorded bound — `head_seq <= heads[book]` per book via a
//!   `jsonb_to_recordset` join against the cutoff vector — "as known at
//!   recorded cutoff T".
//!
//! A backdated posting carries `accounting_date <= to` but
//! `head_seq > H`: it changes the fresh view and can never enter a
//! manifest-pinned page — opening balances stay identical page to page.
//! A post-dated posting (`accounting_date > to`, `head_seq <= H`) is the
//! mirror: visible in the recorded view, absent from the accounting fold.

use std::collections::BTreeMap;

use chrono::{DateTime, NaiveDate, Utc};
use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DatabaseTransaction};
use serde_json::{json, Value};
use uuid::Uuid;

use super::error::TemporalError;
use super::rowutil::{opt_str, opt_uuid, req_str, stmt};
use super::types::{ActivitySpec, CursorToken, LinesSpec, DEFAULT_PAGE_LIMIT, MAX_PAGE_LIMIT};

fn parse_money(s: &str, field: &str) -> Result<Decimal, TemporalError> {
    s.parse::<Decimal>()
        .map_err(|_| TemporalError::dependency(format!("{field}_decode")))
}

fn money(d: Decimal) -> String {
    crate::render::format_money(&d)
}

fn ts(t: DateTime<Utc>) -> String {
    crate::render::format_utc_isoformat(t)
}

/// The heads vector as a `jsonb_to_recordset` join source — binds one
/// `jsonb` param instead of N scalar params and scales to any book set.
fn heads_param(heads: &BTreeMap<Uuid, i64>) -> sea_orm::Value {
    let rows: Vec<Value> = heads
        .iter()
        .map(|(b, h)| json!({"book_id": b.to_string(), "head": h}))
        .collect();
    serde_json::to_string(&Value::Array(rows))
        .unwrap_or_else(|_| "[]".to_string())
        .into()
}

const HEADS_JOIN: &str = "\
JOIN jsonb_to_recordset($1::jsonb) AS hh(book_id uuid, head bigint) \
  ON hh.book_id = l.book_id AND j.head_seq <= hh.head";

fn page_limit(limit: Option<i64>) -> Result<i64, TemporalError> {
    match limit {
        None => Ok(DEFAULT_PAGE_LIMIT),
        Some(n) if !(1..=MAX_PAGE_LIMIT).contains(&n) => {
            Err(TemporalError::forbidden("page_limit_out_of_range"))
        }
        Some(n) => Ok(n),
    }
}

// ---------------------------------------------------------------------------
// temporal.account_activity — per (account, currency) opening/window/closing
// ---------------------------------------------------------------------------

struct LastKey {
    account_number: String,
    currency: String,
}

fn decode_activity_key(key: &str) -> Result<LastKey, TemporalError> {
    let mut parts = key.split('|');
    let (a, c) = (
        parts.next().unwrap_or_default(),
        parts.next().unwrap_or_default(),
    );
    if parts.next().is_some() || a.is_empty() || c.is_empty() {
        return Err(TemporalError::forbidden("cursor_incompatible:key"));
    }
    Ok(LastKey {
        account_number: a.to_string(),
        currency: c.to_string(),
    })
}

/// Run the account-activity fold — one grouped SELECT over the pinned
/// line set, keyset-paged on `(account_number, currency)`.
#[allow(clippy::too_many_arguments)]
pub async fn account_activity(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    heads: &BTreeMap<Uuid, i64>,
    manifest_id: Option<Uuid>,
    coverage: &Value,
    spec: &ActivitySpec,
    filter_fp: &str,
    token: Option<&CursorToken>,
) -> Result<Value, TemporalError> {
    let limit = page_limit(spec.limit)?;
    let mut params: Vec<sea_orm::Value> = vec![heads_param(heads)];
    params.push(entity_id.to_string().into()); // $2
    params.push(
        spec.from
            .map(|d| d.naive().format("%Y-%m-%d").to_string())
            .into(),
    ); // $3 = from (nullable)
    params.push(spec.to.naive().format("%Y-%m-%d").to_string().into()); // $4 = to
    let mut idx = 5usize;
    let mut extra = String::new();
    if let Some(acct) = spec.account_id {
        extra.push_str(&format!(" AND l.account_id = ${idx}::uuid"));
        params.push(acct.to_string().into());
        idx += 1;
    }
    if let Some(ccy) = &spec.currency {
        extra.push_str(&format!(" AND l.currency = ${idx}"));
        params.push(ccy.clone().into());
        idx += 1;
    }
    let mut after = LastKey {
        account_number: String::new(),
        currency: String::new(),
    };
    let mut offset = 0i64;
    if let Some(tok) = token {
        after = decode_activity_key(&tok.last_key)?;
        offset = tok.offset_hint;
    }
    // Keyset: (account_number, currency) > (last). NULL-from pages keep
    // the same ordering so the cursor remains meaningful.
    extra.push_str(&format!(
        " AND (l.account_number, l.currency) > (${idx}, ${})",
        idx + 1
    ));
    params.push(after.account_number.into());
    params.push(after.currency.into());
    idx += 2;

    let lim_idx = idx;
    let sql = format!(
        "SELECT l.account_id::text, l.account_number, l.currency, \
          COALESCE(SUM(CASE WHEN $3::date IS NOT NULL AND l.accounting_date < $3::date \
                THEN l.debit_amount - l.credit_amount ELSE 0 END), 0)::text AS opening_net, \
          COALESCE(SUM(CASE WHEN $3::date IS NULL OR l.accounting_date >= $3::date \
                THEN l.debit_amount ELSE 0 END), 0)::text AS window_debit, \
          COALESCE(SUM(CASE WHEN $3::date IS NULL OR l.accounting_date >= $3::date \
                THEN l.credit_amount ELSE 0 END), 0)::text AS window_credit, \
          COUNT(*) FILTER (WHERE $3::date IS NULL OR l.accounting_date >= $3::date)::text \
                AS window_lines, \
          COALESCE(MAX(j.head_seq), 0)::text AS head_max \
         FROM book_journal_lines l \
         JOIN book_journals j ON j.id = l.journal_id \
         {HEADS_JOIN} \
         WHERE j.entity_id = $2::uuid AND l.accounting_date <= $4::date {extra} \
         GROUP BY l.account_id, l.account_number, l.currency \
         ORDER BY l.account_number, l.currency \
         LIMIT ${lim_idx}"
    );
    params.push((limit + 1).into());
    let rows = tx.query_all(stmt(&sql, params)).await?;

    let mut out_rows: Vec<Value> = Vec::new();
    let mut has_more = false;
    for (i, r) in rows.iter().enumerate() {
        if i as i64 == limit {
            has_more = true;
            break;
        }
        let account_id = opt_uuid(r, "account_id")?
            .ok_or_else(|| TemporalError::dependency("account_id_missing"))?;
        let account_number = req_str(r, "account_number")?;
        let currency = req_str(r, "currency")?;
        let opening = parse_money(&req_str(r, "opening_net")?, "opening_net")?;
        let debit = parse_money(&req_str(r, "window_debit")?, "window_debit")?;
        let credit = parse_money(&req_str(r, "window_credit")?, "window_credit")?;
        let head_max: i64 = req_str(r, "head_max")?
            .parse()
            .map_err(|_| TemporalError::dependency("head_decode"))?;
        let window_lines: i64 = req_str(r, "window_lines")?
            .parse()
            .map_err(|_| TemporalError::dependency("count_decode"))?;
        let closing = opening
            .checked_add(debit)
            .and_then(|v| v.checked_sub(credit))
            .ok_or_else(|| TemporalError::dependency("balance_overflow"))?;
        out_rows.push(json!({
            "account_id": account_id.to_string(),
            "account_number": account_number,
            "currency": currency,
            // Monetary_String rendering — exactly 4 fractional digits.
            "opening": money(opening),
            "window_debit": money(debit),
            "window_credit": money(credit),
            "closing": money(closing),
            "window_lines": window_lines,
            // The figure's recorded provenance: deepest committed head
            // it folds — audit-readable without inventing anything.
            "head_max": head_max,
            "drilldown": {
                "kind": "account_figure",
                "manifest_id": manifest_id.map(|m| m.to_string()),
                "account_id": account_id.to_string(),
                "currency": currency,
            },
        }));
    }

    let next_cursor = if has_more {
        let last = out_rows.last().cloned().unwrap_or_else(|| json!({}));
        let key = format!(
            "{}|{}",
            last["account_number"].as_str().unwrap_or_default(),
            last["currency"].as_str().unwrap_or_default()
        );
        Some(crate::finance::temporal::types::cursor::encode(
            &CursorToken {
                report: super::types::REPORT_ACCOUNT_ACTIVITY.to_string(),
                filter_fp: filter_fp.to_string(),
                entity_id,
                manifest_id,
                heads: heads.clone(),
                last_key: key,
                offset_hint: offset + limit,
            },
        ))
    } else {
        None
    };

    Ok(json!({
        "spec_version": super::types::SPEC_VERSION,
        "report": super::types::REPORT_ACCOUNT_ACTIVITY,
        "manifest_id": manifest_id.map(|m| m.to_string()),
        "recorded_heads": super::types::RecordedCutoff {
            heads: heads.clone(),
            recorded_at: Utc::now(),
            pg_snapshot: String::new(),
        }.heads_json(),
        "window": {
            "from": spec.from.map(|d| d.to_db_string()),
            "to": spec.to.to_db_string(),
        },
        "clocks": {
            "accounting": "accounting_date <= window.to",
            "recorded": "head_seq <= recorded_heads[book_id]",
        },
        "coverage": coverage,
        "rows": out_rows,
        "page": {"has_more": has_more, "next_cursor": next_cursor},
        "offset_hint": offset,
    }))
}

// ---------------------------------------------------------------------------
// temporal.journal_lines — the paged source-line browse
// ---------------------------------------------------------------------------

struct LineKey {
    date: String,
    head: i64,
    journal_id: String,
    ordinal: i64,
}

fn decode_line_key(key: &str) -> Result<LineKey, TemporalError> {
    let parts: Vec<&str> = key.split('|').collect();
    if parts.len() != 4 {
        return Err(TemporalError::forbidden("cursor_incompatible:key"));
    }
    let head: i64 = parts[1]
        .parse()
        .map_err(|_| TemporalError::forbidden("cursor_incompatible:key"))?;
    let ordinal: i64 = parts[3]
        .parse()
        .map_err(|_| TemporalError::forbidden("cursor_incompatible:key"))?;
    NaiveDate::parse_from_str(parts[0], "%Y-%m-%d")
        .map_err(|_| TemporalError::forbidden("cursor_incompatible:key"))?;
    Uuid::parse_str(parts[2]).map_err(|_| TemporalError::forbidden("cursor_incompatible:key"))?;
    Ok(LineKey {
        date: parts[0].to_string(),
        head,
        journal_id: parts[2].to_string(),
        ordinal,
    })
}

/// The paged journal-line browse — commit-ordered and accounting-dated.
#[allow(clippy::too_many_arguments)]
pub async fn journal_lines(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    heads: &BTreeMap<Uuid, i64>,
    manifest_id: Option<Uuid>,
    coverage: &Value,
    spec: &LinesSpec,
    filter_fp: &str,
    token: Option<&CursorToken>,
) -> Result<Value, TemporalError> {
    let limit = page_limit(spec.limit)?;
    let mut params: Vec<sea_orm::Value> = vec![heads_param(heads)];
    params.push(entity_id.to_string().into()); // $2
    let mut idx = 3usize;
    let mut extra = String::new();
    if let Some(from) = spec.from {
        extra.push_str(&format!(" AND l.accounting_date >= ${idx}::date"));
        params.push(from.naive().format("%Y-%m-%d").to_string().into());
        idx += 1;
    }
    if let Some(to) = spec.to {
        extra.push_str(&format!(" AND l.accounting_date <= ${idx}::date"));
        params.push(to.naive().format("%Y-%m-%d").to_string().into());
        idx += 1;
    }
    if let Some(acct) = spec.account_id {
        extra.push_str(&format!(" AND l.account_id = ${idx}::uuid"));
        params.push(acct.to_string().into());
        idx += 1;
    }
    if let Some(ccy) = &spec.currency {
        extra.push_str(&format!(" AND l.currency = ${idx}"));
        params.push(ccy.clone().into());
        idx += 1;
    }
    let mut offset = 0i64;
    if let Some(tok) = token {
        let k = decode_line_key(&tok.last_key)?;
        extra.push_str(&format!(
            " AND (l.accounting_date, j.head_seq, l.journal_id, l.ordinal) \
             > (${}::date, ${}, ${}::uuid, ${})",
            idx,
            idx + 1,
            idx + 2,
            idx + 3
        ));
        params.push(k.date.into());
        params.push(k.head.into());
        params.push(k.journal_id.into());
        params.push(k.ordinal.into());
        idx += 4;
        offset = tok.offset_hint;
    }

    let lim_idx = idx;
    let sql = format!(
        "SELECT l.id::text, l.journal_id::text, l.ordinal::text, l.account_id::text, \
         l.account_number, l.accounting_date::text, l.debit_amount::text, \
         l.credit_amount::text, l.currency, l.functional_debit::text, \
         l.functional_credit::text, l.functional_currency, \
         l.dimension_set_id::text, l.tax_snapshot::text, l.source_event_id::text, \
         l.posted_at, j.head_seq::text, j.accounting_date::text AS journal_date, \
         j.description, j.command_id::text, j.reversal_of::text, j.created_at \
         FROM book_journal_lines l \
         JOIN book_journals j ON j.id = l.journal_id \
         {HEADS_JOIN} \
         WHERE j.entity_id = $2::uuid {extra} \
         ORDER BY l.accounting_date, j.head_seq, l.journal_id, l.ordinal \
         LIMIT ${lim_idx}"
    );
    params.push((limit + 1).into());
    let rows = tx.query_all(stmt(&sql, params)).await?;

    let mut out_rows: Vec<Value> = Vec::new();
    let mut has_more = false;
    for (i, r) in rows.iter().enumerate() {
        if i as i64 == limit {
            has_more = true;
            break;
        }
        let posted_at: DateTime<Utc> =
            r.try_get("", "posted_at").map_err(TemporalError::storage)?;
        let created_at: DateTime<Utc> = r
            .try_get("", "created_at")
            .map_err(TemporalError::storage)?;
        let head_seq: i64 = req_str(r, "head_seq")?
            .parse()
            .map_err(|_| TemporalError::dependency("head_decode"))?;
        out_rows.push(json!({
            "line_id": opt_str(r, "id")?,
            "journal_id": opt_str(r, "journal_id")?,
            "ordinal": opt_str(r, "ordinal")?
                .and_then(|s| s.parse::<i64>().ok()),
            "account_id": opt_str(r, "account_id")?,
            "account_number": req_str(r, "account_number")?,
            // the two clocks, on every row
            "accounting_date": req_str(r, "accounting_date")?,
            "head_seq": head_seq,
            "debit": money(parse_money(&req_str(r, "debit_amount")?, "debit")?),
            "credit": money(parse_money(&req_str(r, "credit_amount")?, "credit")?),
            "currency": req_str(r, "currency")?,
            "functional_debit": money(parse_money(&req_str(r, "functional_debit")?, "fdebit")?),
            "functional_credit": money(parse_money(&req_str(r, "functional_credit")?, "fcredit")?),
            "functional_currency": req_str(r, "functional_currency")?,
            "journal_date": req_str(r, "journal_date")?,
            "journal_description": req_str(r, "description")?,
            "command_id": opt_str(r, "command_id")?,
            "source_event_id": opt_str(r, "source_event_id")?,
            "reversal_of": opt_str(r, "reversal_of")?,
            "posted_at": ts(posted_at),
            "journal_created_at": ts(created_at),
            "drilldown": {
                "kind": "journal_line",
                "line_id": opt_str(r, "id")?,
            },
        }));
    }

    let next_cursor = if has_more {
        let last = out_rows.last().cloned().unwrap_or_else(|| json!({}));
        let key = format!(
            "{}|{}|{}|{}",
            last["accounting_date"].as_str().unwrap_or_default(),
            last["head_seq"].as_i64().unwrap_or_default(),
            last["journal_id"].as_str().unwrap_or_default(),
            last["ordinal"].as_i64().unwrap_or_default()
        );
        Some(crate::finance::temporal::types::cursor::encode(
            &CursorToken {
                report: super::types::REPORT_JOURNAL_LINES.to_string(),
                filter_fp: filter_fp.to_string(),
                entity_id,
                manifest_id,
                heads: heads.clone(),
                last_key: key,
                offset_hint: offset + limit,
            },
        ))
    } else {
        None
    };

    Ok(json!({
        "spec_version": super::types::SPEC_VERSION,
        "report": super::types::REPORT_JOURNAL_LINES,
        "manifest_id": manifest_id.map(|m| m.to_string()),
        "recorded_heads": super::types::RecordedCutoff {
            heads: heads.clone(),
            recorded_at: Utc::now(),
            pg_snapshot: String::new(),
        }.heads_json(),
        "window": {
            "from": spec.from.map(|d| d.to_db_string()),
            "to": spec.to.map(|d| d.to_db_string()),
        },
        "clocks": {
            "accounting": "accounting_date within window (when bounded)",
            "recorded": "head_seq <= recorded_heads[book_id]",
        },
        "coverage": coverage,
        "rows": out_rows,
        "page": {"has_more": has_more, "next_cursor": next_cursor},
        "offset_hint": offset,
    }))
}
