//! The Ask/Analyze read tools — each surfaces an accepted domain
//! service's output, never a recomputation (handoff §16.2):
//!
//!   * `sme.cash_movement` — C08 `money_snapshot` at one or two cutoffs;
//!     deltas are explicit deterministic calculations cited to both
//!     snapshots, plus the in-window unmatched bank-line groups (K03
//!     `bank_statement_lines.recon_status='QUEUED'`).
//!   * `sme.ar_aging` / `sme.ap_aging` — C08 aging reports verbatim.
//!   * `sme.customer_statement` / `sme.vendor_statement` — C08
//!     statements verbatim (opening/closing + cited lines).
//!   * `sme.unmatched_bank_items` — bounded row read over K03 bank
//!     lines in `QUEUED` state.
//!   * `sme.open_items` — the settlements lanes' own list reads.
//!   * `sme.document_status` / `sme.bill_status` / `sme.payment_status`
//!     — row reads through the domain rows inside ONE binding-verified
//!     tx (the A01 `read_tx` fence).

use std::future::Future;
use std::pin::Pin;

use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DatabaseTransaction, Statement};
use serde_json::json;
use uuid::Uuid;

use crate::db::{routing, DbRegistry};
use crate::finance::authorization::{
    open_routing_target, verify_execution_binding, ResolvedExecutionContext,
};
use crate::finance::commercial::documents::{self, types::DocumentStatus};
use crate::finance::context::AccountingDate;
use crate::finance::payables;
use crate::finance::receivables;
use crate::finance::reporting::sme::{service, types as rtypes};
use crate::finance::settlements;
use crate::render::{format_money, format_utc_isoformat};

use super::error::SmeToolError;
use super::types::{SmeAnswer, SmeFact, UnavailableEntry};

// ---------------------------------------------------------------------------
// The read fence — routing + binding verification inside one tx
// ---------------------------------------------------------------------------

/// Route the caller's resolved context to its tenant storage, scope the
/// tx, re-verify the execution binding, then run the bounded query —
/// the same fence A01's `resolver::read_tx` draws.
pub(crate) async fn read_tx<T, F>(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    f: F,
) -> Result<(T, chrono::DateTime<chrono::Utc>), SmeToolError>
where
    T: 'static,
    F: Send
        + 'static
        + for<'c> FnOnce(
            &'c DatabaseTransaction,
        )
            -> Pin<Box<dyn Future<Output = Result<T, SmeToolError>> + Send + 'c>>,
{
    let target = open_routing_target(registry, ctx.route()).await?;
    let owned = ctx.clone();
    routing::with_tenant_connection(registry, target, move |tx| {
        Box::pin(async move {
            verify_execution_binding(tx, &owned).await?;
            let out = f(tx).await?;
            Ok((out, chrono::Utc::now()))
        })
    })
    .await
}

// ---------------------------------------------------------------------------
// Arg decoding — declared names only; everything else is rejected by the
// contract check before dispatch (`args_unknown:*`).
// ---------------------------------------------------------------------------

pub(crate) fn req_str<'a>(args: &'a serde_json::Value, name: &str) -> Result<&'a str, SmeToolError> {
    args.get(name)
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| SmeToolError::forbidden(format!("args_missing:{name}")))
}

pub(crate) fn opt_str(args: &serde_json::Value, name: &str) -> Result<Option<String>, SmeToolError> {
    match args.get(name) {
        None | Some(serde_json::Value::Null) => Ok(None),
        Some(v) => v
            .as_str()
            .map(|s| Some(s.to_string()))
            .ok_or_else(|| SmeToolError::forbidden(format!("args_invalid:{name}"))),
    }
}

pub(crate) fn req_uuid(args: &serde_json::Value, name: &str) -> Result<Uuid, SmeToolError> {
    let raw = req_str(args, name)?;
    Uuid::parse_str(raw)
        .map_err(|_| SmeToolError::forbidden(format!("args_invalid:{name}:{raw}")))
}

pub(crate) fn opt_uuid(args: &serde_json::Value, name: &str) -> Result<Option<Uuid>, SmeToolError> {
    match opt_str(args, name)? {
        None => Ok(None),
        Some(raw) => Uuid::parse_str(&raw)
            .map(Some)
            .map_err(|_| SmeToolError::forbidden(format!("args_invalid:{name}:{raw}"))),
    }
}

pub(crate) fn req_date(args: &serde_json::Value, name: &str) -> Result<AccountingDate, SmeToolError> {
    let raw = req_str(args, name)?;
    AccountingDate::parse(raw)
        .map_err(|_| SmeToolError::forbidden(format!("args_invalid:{name}:{raw}")))
}

pub(crate) fn opt_date(
    args: &serde_json::Value,
    name: &str,
) -> Result<Option<AccountingDate>, SmeToolError> {
    match opt_str(args, name)? {
        None => Ok(None),
        Some(raw) => AccountingDate::parse(&raw)
            .map(Some)
            .map_err(|_| SmeToolError::forbidden(format!("args_invalid:{name}:{raw}"))),
    }
}

fn i64_list(
    args: &serde_json::Value,
    name: &str,
) -> Result<Option<Vec<i64>>, SmeToolError> {
    match args.get(name) {
        None | Some(serde_json::Value::Null) => Ok(None),
        Some(serde_json::Value::Array(items)) => items
            .iter()
            .map(|v| {
                v.as_i64()
                    .ok_or_else(|| SmeToolError::forbidden(format!("args_invalid:{name}")))
            })
            .collect::<Result<Vec<_>, _>>()
            .map(Some),
        _ => Err(SmeToolError::forbidden(format!("args_invalid:{name}"))),
    }
}

/// The §16.1 bound — an absent limit takes the contract's max; a zero
/// or over-ceiling request is refused (`limit_out_of_bounds`).
fn page_limit(args: &serde_json::Value, max: usize) -> Result<i64, SmeToolError> {
    match args.get("limit") {
        None | Some(serde_json::Value::Null) => Ok(max as i64),
        Some(v) => {
            let n = v
                .as_i64()
                .ok_or_else(|| SmeToolError::forbidden("args_invalid:limit"))?;
            if n <= 0 || n as usize > max {
                return Err(SmeToolError::forbidden(format!(
                    "limit_out_of_bounds:{n}>{max}"
                )));
            }
            Ok(n)
        }
    }
}

fn cursor_arg(args: &serde_json::Value) -> Result<Option<String>, SmeToolError> {
    opt_str(args, "cursor")
}

fn cite(prefix: &str, id: Uuid) -> String {
    format!("{prefix}:{id:.8}")
}

fn answer(
    tool: &'static str,
    snapshot_at: chrono::DateTime<chrono::Utc>,
    read_cutoff: Option<serde_json::Value>,
    facts: Vec<SmeFact>,
    unavailable: Vec<UnavailableEntry>,
    next_cursor: Option<String>,
    has_more: bool,
) -> SmeAnswer {
    SmeAnswer {
        tool,
        snapshot_at: format_utc_isoformat(snapshot_at),
        read_cutoff,
        facts,
        unavailable,
        next_cursor,
        has_more,
    }
}

// ---------------------------------------------------------------------------
// C08 projection helpers — report JSON → cited facts
// ---------------------------------------------------------------------------

fn push_gaps(unavailable: &mut Vec<UnavailableEntry>, report: &serde_json::Value) {
    if let Some(gaps) = report.get("gaps").and_then(|g| g.as_array()) {
        for g in gaps {
            let scope = g
                .get("scope")
                .and_then(|v| v.as_str())
                .unwrap_or("report");
            let reason = g
                .get("reason")
                .and_then(|v| v.as_str())
                .unwrap_or("typed_gap");
            unavailable.push(UnavailableEntry {
                reference: format!("gap:{scope}"),
                reason: format!("typed_gap:{reason}"),
            });
        }
    }
}

/// `sme.ar_aging` / `sme.ap_aging` — the C08 aging report verbatim,
/// rows + totals projected to cited facts.
pub async fn aging(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    tool: &'static str,
    receivable: bool,
    args: &serde_json::Value,
    max_items: usize,
) -> Result<SmeAnswer, SmeToolError> {
    let spec = rtypes::AgingSpec {
        as_of: req_date(args, "as_of")?,
        party_id: opt_uuid(args, "party_id")?,
        book_id: opt_uuid(args, "book_id")?,
        currency: opt_str(args, "currency")?,
        bucket_days: i64_list(args, "bucket_days")?,
        limit: page_limit(args, max_items)?,
        cursor: cursor_arg(args)?,
    };
    let report = if receivable {
        service::ar_aging(registry, ctx, spec).await?
    } else {
        service::ap_aging(registry, ctx, spec).await?
    };
    let mut facts = Vec::new();
    if let Some(rows) = report.get("rows").and_then(|r| r.as_array()) {
        for row in rows {
            let item_id = row
                .get("open_item_id")
                .and_then(|v| v.as_str())
                .and_then(|s| Uuid::parse_str(s).ok());
            facts.push(SmeFact {
                kind: "aging_row",
                citation: item_id
                    .map(|i| cite("age", i))
                    .unwrap_or_else(|| "age:row".into()),
                source: json!({
                    "service": report["report"].clone(),
                    "spec": {"as_of": report["as_of"].clone()},
                }),
                date: row
                    .get("due_date")
                    .and_then(|v| v.as_str())
                    .map(str::to_string),
                currency: row
                    .get("currency")
                    .and_then(|v| v.as_str())
                    .map(str::to_string),
                detail: row.clone(),
            });
        }
    }
    if let Some(totals) = report.get("totals").and_then(|r| r.as_array()) {
        for t in totals {
            facts.push(SmeFact {
                kind: "aging_total",
                citation: format!(
                    "age-total:{}:{}",
                    if receivable { "AR" } else { "AP" },
                    t.get("currency").and_then(|v| v.as_str()).unwrap_or("?")
                ),
                source: json!({"service": report["report"].clone()}),
                date: report
                    .get("as_of")
                    .and_then(|v| v.as_str())
                    .map(str::to_string),
                currency: t
                    .get("currency")
                    .and_then(|v| v.as_str())
                    .map(str::to_string),
                detail: t.clone(),
            });
        }
    }
    let mut unavailable = Vec::new();
    push_gaps(&mut unavailable, &report);
    let page = report.get("page").cloned().unwrap_or_else(|| json!({}));
    Ok(SmeAnswer {
        tool,
        snapshot_at: report
            .get("read_cutoff")
            .and_then(|c| c.get("read_at"))
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string(),
        read_cutoff: report.get("read_cutoff").cloned(),
        facts,
        unavailable,
        next_cursor: page
            .get("next_cursor")
            .and_then(|v| v.as_str())
            .map(str::to_string),
        has_more: page
            .get("has_more")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
    })
}

/// `sme.customer_statement` / `sme.vendor_statement` — the C08
/// statement report verbatim; every line cites its strongest id.
pub async fn statement(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    tool: &'static str,
    receivable: bool,
    args: &serde_json::Value,
    max_items: usize,
) -> Result<SmeAnswer, SmeToolError> {
    let spec = rtypes::StatementSpec {
        party_id: req_uuid(args, "party_id")?,
        from: req_date(args, "from")?,
        to: req_date(args, "to")?,
        book_id: opt_uuid(args, "book_id")?,
        currency: opt_str(args, "currency")?,
        limit: page_limit(args, max_items)?,
        cursor: cursor_arg(args)?,
    };
    let party = spec.party_id;
    let report = if receivable {
        service::customer_statement(registry, ctx, spec).await?
    } else {
        service::vendor_statement(registry, ctx, spec).await?
    };
    let mut facts = Vec::new();
    if let Some(statements) = report.get("statements").and_then(|s| s.as_array()) {
        for s in statements {
            let book = s
                .get("book_id")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string();
            let cur = s
                .get("currency")
                .and_then(|v| v.as_str())
                .map(str::to_string);
            facts.push(SmeFact {
                kind: "statement_summary",
                citation: format!("stmt:{party:.8}:{book:.8}:{}", cur.clone().unwrap_or_default()),
                source: json!({
                    "service": report["report"].clone(),
                    "spec": {"party_id": party.to_string(),
                             "from": report["from"].clone(), "to": report["to"].clone()},
                }),
                date: report
                    .get("to")
                    .and_then(|v| v.as_str())
                    .map(str::to_string),
                currency: cur.clone(),
                detail: json!({
                    "book_id": s["book_id"].clone(),
                    "currency": s["currency"].clone(),
                    "opening_balance": s["opening_balance"].clone(),
                    "closing_balance": s["closing_balance"].clone(),
                    "items_residual": s["items_residual"].clone(),
                    "settlements_held": s["settlements_held"].clone(),
                    "line_count": s["line_count"].clone(),
                }),
            });
            if let Some(lines) = s.get("lines").and_then(|l| l.as_array()) {
                for line in lines {
                    let pick_id = |key: &str| {
                        line.get(key)
                            .and_then(|v| v.as_str())
                            .and_then(|s| Uuid::parse_str(s).ok())
                    };
                    let citation = [
                        ("payment_id", "pay"),
                        ("settlement_id", "stl"),
                        ("allocation_id", "alc"),
                        ("open_item_id", "oit"),
                        ("journal_id", "je"),
                    ]
                    .iter()
                    .find_map(|(k, p)| pick_id(k).map(|id| cite(p, id)))
                    .unwrap_or_else(|| format!("stm:{party:.8}"));
                    facts.push(SmeFact {
                        kind: "statement_line",
                        citation,
                        source: json!({
                            "service": report["report"].clone(),
                            "source_kind": line["source_kind"].clone(),
                        }),
                        date: line
                            .get("accounting_date")
                            .and_then(|v| v.as_str())
                            .map(str::to_string),
                        currency: line
                            .get("currency")
                            .and_then(|v| v.as_str())
                            .map(str::to_string),
                        detail: line.clone(),
                    });
                }
            }
        }
    }
    let mut unavailable = Vec::new();
    push_gaps(&mut unavailable, &report);
    let page = report.get("page").cloned().unwrap_or_else(|| json!({}));
    let empty = facts.is_empty();
    Ok(SmeAnswer {
        tool,
        snapshot_at: report
            .get("read_cutoff")
            .and_then(|c| c.get("read_at"))
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string(),
        read_cutoff: report.get("read_cutoff").cloned(),
        facts,
        unavailable: {
            if empty {
                unavailable.push(UnavailableEntry {
                    reference: format!("party:{party}"),
                    reason: "no_statement_facts_in_range".into(),
                });
            }
            unavailable
        },
        next_cursor: page
            .get("next_cursor")
            .and_then(|v| v.as_str())
            .map(str::to_string),
        has_more: page
            .get("has_more")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
    })
}

// ---------------------------------------------------------------------------
// sme.cash_movement — snapshot positions + deterministic delta + the
// in-window unmatched bank-line groups (K03 facts, cited not recomputed)
// ---------------------------------------------------------------------------

fn figure_amount(fig: &serde_json::Value) -> Option<Decimal> {
    fig.get("amount")
        .and_then(|v| v.as_str())
        .and_then(|s| Decimal::from_str_exact(s).ok())
}

/// `sme.cash_movement` — cash position + movement between two cutoffs.
/// `to` is required; `from` narrows it to a period movement with a
/// per-(key,currency) delta (an explicit deterministic calculation —
/// never a recomputed figure).
pub async fn cash_movement(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    tool: &'static str,
    args: &serde_json::Value,
) -> Result<SmeAnswer, SmeToolError> {
    let to = req_date(args, "to")?;
    let from = opt_date(args, "from")?;
    let book_id = opt_uuid(args, "book_id")?;
    let currency = opt_str(args, "currency")?;
    let book = ctx.book_id().or(book_id);

    let snap_to = service::money_snapshot(
        registry,
        ctx,
        rtypes::MoneySnapshotSpec {
            as_of: to,
            book_id,
            currency: currency.clone(),
        },
    )
    .await?;
    let snap_from = match from {
        Some(f) => Some(
            service::money_snapshot(
                registry,
                ctx,
                rtypes::MoneySnapshotSpec {
                    as_of: f,
                    book_id,
                    currency: currency.clone(),
                },
            )
            .await?,
        ),
        None => None,
    };

    let mut facts = Vec::new();
    let mut unavailable = Vec::new();
    push_gaps(&mut unavailable, &snap_to);
    if let Some(sf) = &snap_from {
        push_gaps(&mut unavailable, sf);
    }

    let to_figs: Vec<serde_json::Value> = snap_to
        .get("figures")
        .and_then(|f| f.as_array())
        .cloned()
        .unwrap_or_default();
    for fig in &to_figs {
        let key = fig
            .get("key")
            .and_then(|v| v.as_str())
            .unwrap_or("figure")
            .to_string();
        let cur = fig.get("currency").and_then(|v| v.as_str());
        facts.push(SmeFact {
            kind: "money_figure",
            citation: format!("fig:{key}:{}:{}", cur.unwrap_or("?"), to.to_db_string()),
            source: json!({
                "service": "sme.money_snapshot",
                "spec": {"as_of": to.to_db_string(), "book_id": book.map(|b| b.to_string())},
                "figure_source": fig["source"].clone(),
            }),
            date: Some(to.to_db_string()),
            currency: cur.map(str::to_string),
            detail: fig.clone(),
        });
    }

    // The deterministic delta — from/to figures as read, the subtraction
    // spelled out per (key,currency); every number cites both snapshots.
    if let Some(sf) = &snap_from {
        let from_figs: Vec<serde_json::Value> = sf
            .get("figures")
            .and_then(|f| f.as_array())
            .cloned()
            .unwrap_or_default();
        let mut keys: Vec<(String, String)> = Vec::new();
        for f in to_figs.iter().chain(from_figs.iter()) {
            let k = f
                .get("key")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string();
            let c = f
                .get("currency")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string();
            if !keys.contains(&(k.clone(), c.clone())) {
                keys.push((k, c));
            }
        }
        fn find<'v>(
            figs: &'v [serde_json::Value],
            key: &str,
            cur: &str,
        ) -> Option<&'v serde_json::Value> {
            figs.iter().find(|f| {
                f.get("key").and_then(|v| v.as_str()) == Some(key)
                    && f.get("currency").and_then(|v| v.as_str()) == Some(cur)
            })
        }
        let from_s = from.map(|f| f.to_db_string()).unwrap_or_default();
        for (key, cur) in keys {
            let a = find(&from_figs, &key, &cur).and_then(figure_amount);
            let b = find(&to_figs, &key, &cur).and_then(figure_amount);
            if a.is_none() && b.is_none() {
                continue;
            }
            let delta = b.unwrap_or_default() - a.unwrap_or_default();
            facts.push(SmeFact {
                kind: "movement_delta",
                citation: format!("dlt:{key}:{cur}:{from_s}:{}", to.to_db_string()),
                source: json!({
                    "service": "sme.money_snapshot",
                    "calculation": "to_minus_from",
                    "from_cutoff": sf.get("read_cutoff").cloned().unwrap_or(serde_json::Value::Null),
                    "to_cutoff": snap_to.get("read_cutoff").cloned().unwrap_or(serde_json::Value::Null),
                }),
                date: Some(to.to_db_string()),
                currency: Some(cur.clone()),
                detail: json!({
                    "key": key,
                    "from": from_s,
                    "to": to.to_db_string(),
                    "from_amount": a.map(|v| format_money(&v)),
                    "to_amount": b.map(|v| format_money(&v)),
                    "delta": format_money(&delta),
                }),
            });
        }
    }

    // The bank facts in the same window — K03's QUEUED lines, grouped
    // per (currency, direction) so the answer stays bounded.
    if let (Some(f), entity) = (from, ctx.entity_id()) {
        let owned = currency.clone();
        let (groups, _at) = read_tx(registry, ctx, move |tx| {
            let from_db = f.to_db_string();
            let to_db = to.to_db_string();
            let cur = owned.clone();
            Box::pin(async move {
                let mut sql = "SELECT currency::text, direction::text, count(*)::bigint AS n, \
                               coalesce(sum(amount),0)::text AS total \
                               FROM bank_statement_lines \
                               WHERE entity_id = $1::uuid AND recon_status = 'QUEUED' \
                                 AND booking_date BETWEEN $2::date AND $3::date"
                    .to_string();
                let mut params: Vec<sea_orm::Value> = vec![
                    entity.to_string().into(),
                    from_db.into(),
                    to_db.into(),
                ];
                if let Some(c) = cur {
                    params.push(c.into());
                    sql.push_str(&format!(" AND currency = ${}", params.len()));
                }
                sql.push_str(" GROUP BY currency, direction ORDER BY currency, direction");
                let rows = tx
                    .query_all(Statement::from_sql_and_values(
                        sea_orm::DatabaseBackend::Postgres,
                        &sql,
                        params,
                    ))
                    .await?;
                let mut out = Vec::new();
                for r in &rows {
                    out.push((
                        r.try_get::<String>("", "currency")
                            .map_err(SmeToolError::from)?,
                        r.try_get::<String>("", "direction")
                            .map_err(SmeToolError::from)?,
                        r.try_get::<i64>("", "n").map_err(SmeToolError::from)?,
                        r.try_get::<String>("", "total")
                            .map_err(SmeToolError::from)?,
                    ));
                }
                Ok(out)
            })
        })
        .await?;
        let from_s = f.to_db_string();
        let to_s = to.to_db_string();
        for (cur, dir, n, total) in groups {
            facts.push(SmeFact {
                kind: "unmatched_group",
                citation: format!("bank:unmatched:{cur}:{dir}:{from_s}:{to_s}"),
                source: json!({
                    "service": "bank_statement_lines:recon_status=QUEUED",
                    "spec": {"from": from_s, "to": to_s},
                }),
                date: Some(to_s.clone()),
                currency: Some(cur.clone()),
                detail: json!({
                    "currency": cur,
                    "direction": dir,
                    "line_count": n,
                    "total": total,
                }),
            });
        }
    }

    Ok(SmeAnswer {
        tool,
        snapshot_at: snap_to
            .get("read_cutoff")
            .and_then(|c| c.get("read_at"))
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string(),
        read_cutoff: snap_to.get("read_cutoff").cloned(),
        facts,
        unavailable,
        next_cursor: None,
        has_more: false,
    })
}

// ---------------------------------------------------------------------------
// sme.unmatched_bank_items — bounded keyset page over K03 QUEUED lines
// ---------------------------------------------------------------------------

/// `sme.unmatched_bank_items` — the lines still awaiting reconciliation
/// (`recon_status='QUEUED'`), keyset-paged on `(booking_date,
/// bank_line_id)`.
pub async fn unmatched_bank_items(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    tool: &'static str,
    args: &serde_json::Value,
    max_items: usize,
) -> Result<SmeAnswer, SmeToolError> {
    let limit = page_limit(args, max_items)?;
    let acct = opt_uuid(args, "bank_account_id")?;
    let from = opt_date(args, "from")?;
    let to = opt_date(args, "to")?;
    let cursor = cursor_arg(args)?
        .map(|c| {
            let (d, i) = c
                .split_once('|')
                .ok_or_else(|| SmeToolError::forbidden("cursor_malformed"))?;
            let id = Uuid::parse_str(i)
                .map_err(|_| SmeToolError::forbidden("cursor_malformed:id"))?;
            AccountingDate::parse(d)
                .map_err(|_| SmeToolError::forbidden("cursor_malformed:date"))
                .map(|d| (d, id))
        })
        .transpose()?;
    let entity = ctx.entity_id();
    let (rows, at) = read_tx(registry, ctx, move |tx| {
        let limit = limit + 1;
        Box::pin(async move {
            let mut sql = "SELECT bank_line_id::text, import_id::text, \
                 bank_account_id::text, booking_date::text, value_date::text, \
                 amount::text, currency::text, direction::text, description, \
                 reference, payee, ambiguous, recon_status::text, row_version \
                 FROM bank_statement_lines \
                 WHERE entity_id = $1::uuid AND recon_status = 'QUEUED'"
                .to_string();
            let mut params: Vec<sea_orm::Value> = vec![entity.to_string().into()];
            if let Some(a) = acct {
                params.push(a.to_string().into());
                sql.push_str(&format!(" AND bank_account_id = ${}::uuid", params.len()));
            }
            if let Some(f) = from {
                params.push(f.to_db_string().into());
                sql.push_str(&format!(" AND booking_date >= ${}::date", params.len()));
            }
            if let Some(t) = to {
                params.push(t.to_db_string().into());
                sql.push_str(&format!(" AND booking_date <= ${}::date", params.len()));
            }
            if let Some((cd, ci)) = cursor {
                params.push(cd.to_db_string().into());
                params.push(ci.to_string().into());
                sql.push_str(&format!(
                    " AND (booking_date, bank_line_id) > (${}::date, ${}::uuid)",
                    params.len() - 1,
                    params.len()
                ));
            }
            params.push(limit.into());
            sql.push_str(&format!(
                " ORDER BY booking_date, bank_line_id LIMIT ${}",
                params.len()
            ));
            let rows = tx
                .query_all(Statement::from_sql_and_values(
                    sea_orm::DatabaseBackend::Postgres,
                    &sql,
                    params,
                ))
                .await?;
            Ok(rows)
        })
    })
    .await?;

    let has_more = rows.len() as i64 > limit;
    let page_rows = &rows[..rows.len().min(limit as usize)];
    let mut facts = Vec::with_capacity(page_rows.len());
    let mut last_key: Option<(String, String)> = None;
    for r in page_rows {
        let s = |k: &str| r.try_get::<String>("", k).ok();
        let id = s("bank_line_id")
            .and_then(|v| Uuid::parse_str(&v).ok())
            .ok_or_else(|| SmeToolError::retryable("bank_line_id_decode"))?;
        let booking = s("booking_date").unwrap_or_default();
        last_key = Some((booking.clone(), id.to_string()));
        facts.push(SmeFact {
            kind: "unmatched_bank_line",
            citation: cite("bank", id),
            source: json!({
                "service": "bank_statement_lines:recon_status=QUEUED",
                "import_id": s("import_id"),
            }),
            date: Some(booking),
            currency: s("currency"),
            detail: json!({
                "bank_line_id": id.to_string(),
                "bank_account_id": s("bank_account_id"),
                "booking_date": s("booking_date"),
                "value_date": s("value_date"),
                "amount": s("amount"),
                "currency": s("currency"),
                "direction": s("direction"),
                "description": s("description"),
                "reference": s("reference"),
                "payee": s("payee"),
                "ambiguous": r.try_get::<bool>("", "ambiguous").unwrap_or(false),
                "recon_status": s("recon_status"),
                "row_version": r.try_get::<i64>("", "row_version").unwrap_or(0),
            }),
        });
    }
    Ok(answer(
        tool,
        at,
        None,
        facts,
        Vec::new(),
        if has_more {
            last_key.map(|(d, i)| format!("{d}|{i}"))
        } else {
            None
        },
        has_more,
    ))
}

// ---------------------------------------------------------------------------
// sme.open_items — the settlements lanes' own list reads
// ---------------------------------------------------------------------------

/// `sme.open_items` — `ar` | `ap` open obligations via the owning
/// lane's list read (keyset cursor passthrough).
pub async fn open_items(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    tool: &'static str,
    args: &serde_json::Value,
    max_items: usize,
) -> Result<SmeAnswer, SmeToolError> {
    let side = req_str(args, "side")?.to_uppercase();
    let party_id = opt_uuid(args, "party_id")?;
    let lifecycle_raw = opt_str(args, "lifecycle")?.map(|s| s.to_uppercase());
    let cursor = cursor_arg(args)?;
    let limit = page_limit(args, max_items)?;

    match side.as_str() {
        "AR" | "RECEIVABLE" => {
            let lifecycle = lifecycle_raw
                .map(|l| {
                    receivables::types::OpenItemLifecycle::parse(&l)
                        .ok_or_else(|| SmeToolError::forbidden(format!("args_invalid:lifecycle:{l}")))
                })
                .transpose()?;
            let (items, next) = receivables::service::list_open_items(
                registry,
                ctx,
                receivables::rows::OpenItemFilter {
                    party_id,
                    lifecycle,
                    dispute_state: None,
                    cursor,
                    limit,
                },
            )
            .await?;
            let facts = items
                .iter()
                .map(|i| SmeFact {
                    kind: "open_item",
                    citation: cite("oit", i.open_item_id),
                    source: json!({"service": "receivables.list_open_items", "side": "AR"}),
                    date: Some(i.due_date.to_db_string()),
                    currency: Some(i.currency.clone()),
                    detail: json!({
                        "open_item_id": i.open_item_id.to_string(),
                        "side": "AR",
                        "party_id": i.party_id.to_string(),
                        "book_id": i.book_id.to_string(),
                        "document_number": i.document_number,
                        "origin_header_id": i.origin_header_id.to_string(),
                        "original_amount": format_money(&i.original_amount),
                        "open_amount": format_money(&i.open_amount),
                        "allocated_total": format_money(&i.allocated_total),
                        "posted_date": i.posted_date.to_db_string(),
                        "due_date": i.due_date.to_db_string(),
                        "lifecycle": i.lifecycle.as_str(),
                        "dispute_state": i.dispute_state.as_str(),
                        "promised_date": i.promised_date.map(|d| d.to_db_string()),
                        "row_version": i.row_version,
                    }),
                })
                .collect();
            let has_more = next.is_some();
            Ok(answer(
                tool,
                chrono::Utc::now(),
                None,
                facts,
                Vec::new(),
                next,
                has_more,
            ))
        }
        "AP" | "PAYABLE" => {
            let lifecycle = lifecycle_raw
                .map(|l| {
                    payables::types::OpenItemLifecycle::parse(&l)
                        .ok_or_else(|| SmeToolError::forbidden(format!("args_invalid:lifecycle:{l}")))
                })
                .transpose()?;
            let (items, next) = payables::service::list_open_items(
                registry,
                ctx,
                payables::rows::OpenItemFilter {
                    party_id,
                    lifecycle,
                    hold_state: None,
                    cursor,
                    limit,
                },
            )
            .await?;
            let facts = items
                .iter()
                .map(|i| SmeFact {
                    kind: "open_item",
                    citation: cite("oit", i.open_item_id),
                    source: json!({"service": "payables.list_open_items", "side": "AP"}),
                    date: Some(i.due_date.to_db_string()),
                    currency: Some(i.currency.clone()),
                    detail: json!({
                        "open_item_id": i.open_item_id.to_string(),
                        "side": "AP",
                        "party_id": i.party_id.to_string(),
                        "book_id": i.book_id.to_string(),
                        "document_number": i.document_number,
                        "origin_header_id": i.origin_header_id.to_string(),
                        "original_amount": format_money(&i.original_amount),
                        "open_amount": format_money(&i.open_amount),
                        "allocated_total": format_money(&i.allocated_total),
                        "posted_date": i.posted_date.to_db_string(),
                        "due_date": i.due_date.to_db_string(),
                        "lifecycle": i.lifecycle.as_str(),
                        "hold_state": i.hold_state.as_str(),
                        "row_version": i.row_version,
                    }),
                })
                .collect();
            let has_more = next.is_some();
            Ok(answer(
                tool,
                chrono::Utc::now(),
                None,
                facts,
                Vec::new(),
                next,
                has_more,
            ))
        }
        other => Err(SmeToolError::forbidden(format!("args_invalid:side:{other}"))),
    }
}

// ---------------------------------------------------------------------------
// Status lookups — one binding-verified tx; absent = Unavailable
// ---------------------------------------------------------------------------

/// `sme.document_status` — the commercial header + its downstream
/// linkage (receivable open item, or the payable bill + its open item).
pub async fn document_status(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    tool: &'static str,
    args: &serde_json::Value,
) -> Result<super::types::ToolOutcome, SmeToolError> {
    let header_id = req_uuid(args, "header_id")?;
    let entity = ctx.entity_id();
    let ((facts, unavailable), at) = read_tx(registry, ctx, move |tx| {
        Box::pin(async move {
            let mut facts = Vec::new();
            let unavailable = Vec::new();
            let Some(header) =
                documents::rows::get_header(tx, &entity, &header_id).await?
            else {
                return Ok((facts, unavailable));
            };
            let kind = header.kind;
            facts.push(SmeFact {
                kind: "document",
                citation: cite("doc", header.header_id),
                source: json!({"service": "commercial_headers_v2"}),
                date: header.issue_date.map(|d| d.to_db_string()),
                currency: Some(header.currency.clone()),
                detail: json!({
                    "header_id": header.header_id.to_string(),
                    "kind": header.kind.as_str(),
                    "status": header.status.as_str(),
                    "document_number": header.document_number,
                    "temporary_ref": header.temporary_ref,
                    "party_id": header.party_id.map(|p| p.to_string()),
                    "book_id": header.book_id.map(|b| b.to_string()),
                    "accounting_date": header.accounting_date.map(|d| d.to_db_string()),
                    "issue_date": header.issue_date.map(|d| d.to_db_string()),
                    "due_date": header.due_date.map(|d| d.to_db_string()),
                    "currency": header.currency,
                    "net_total": format_money(&header.net_total),
                    "tax_total": format_money(&header.tax_total),
                    "gross_total": format_money(&header.gross_total),
                    "journal_id": header.journal_id.map(|j| j.to_string()),
                    "original_header_id": header.original_header_id.map(|o| o.to_string()),
                    "corrected_by_header_id": header.corrected_by_header_id.map(|c| c.to_string()),
                    "voided_at": header.voided_at.map(format_utc_isoformat),
                    "void_reason": header.void_reason,
                    "row_version": header.row_version,
                }),
            });
            if header.status == DocumentStatus::Issued {
                match kind {
                    documents::types::DocumentKind::Invoice
                    | documents::types::DocumentKind::CreditNote => {
                        if let Some(item) = receivables::rows::get_open_item_by_header(
                            tx, &entity, &header_id,
                        )
                        .await?
                        {
                            facts.push(open_item_ar(&item));
                        }
                    }
                    documents::types::DocumentKind::Bill
                    | documents::types::DocumentKind::DebitNote => {
                        if let Some(bill) =
                            payables::rows::get_bill_by_header(tx, &entity, &header_id).await?
                        {
                            facts.push(bill_fact(&bill));
                        }
                        if let Some(item) = payables::rows::get_open_item_by_header(
                            tx, &entity, &header_id,
                        )
                        .await?
                        {
                            facts.push(open_item_ap(&item));
                        }
                    }
                    documents::types::DocumentKind::Quote => {}
                }
            }
            Ok((facts, unavailable))
        })
    })
    .await?;
    if facts.is_empty() {
        return Ok(super::types::ToolOutcome::Unavailable {
            reference: format!("commercial_document:{header_id}"),
            reason: "resource_absent".into(),
        });
    }
    Ok(super::types::ToolOutcome::Answer(answer(
        tool,
        at,
        None,
        facts,
        unavailable,
        None,
        false,
    )))
}

fn open_item_ar(i: &receivables::types::OpenItem) -> SmeFact {
    SmeFact {
        kind: "open_item",
        citation: cite("oit", i.open_item_id),
        source: serde_json::json!({"service": "receivables.get_open_item_by_header"}),
        date: Some(i.due_date.to_db_string()),
        currency: Some(i.currency.clone()),
        detail: serde_json::json!({
            "open_item_id": i.open_item_id.to_string(),
            "side": "AR",
            "party_id": i.party_id.to_string(),
            "document_number": i.document_number,
            "original_amount": format_money(&i.original_amount),
            "open_amount": format_money(&i.open_amount),
            "allocated_total": format_money(&i.allocated_total),
            "due_date": i.due_date.to_db_string(),
            "lifecycle": i.lifecycle.as_str(),
            "dispute_state": i.dispute_state.as_str(),
            "row_version": i.row_version,
        }),
    }
}

fn open_item_ap(i: &payables::types::OpenItem) -> SmeFact {
    SmeFact {
        kind: "open_item",
        citation: cite("oit", i.open_item_id),
        source: serde_json::json!({"service": "payables.get_open_item_by_header"}),
        date: Some(i.due_date.to_db_string()),
        currency: Some(i.currency.clone()),
        detail: serde_json::json!({
            "open_item_id": i.open_item_id.to_string(),
            "side": "AP",
            "party_id": i.party_id.to_string(),
            "document_number": i.document_number,
            "original_amount": format_money(&i.original_amount),
            "open_amount": format_money(&i.open_amount),
            "allocated_total": format_money(&i.allocated_total),
            "due_date": i.due_date.to_db_string(),
            "lifecycle": i.lifecycle.as_str(),
            "hold_state": i.hold_state.as_str(),
            "beneficiary_id": i.beneficiary_id.map(|b| b.to_string()),
            "beneficiary_revision": i.beneficiary_revision,
            "row_version": i.row_version,
        }),
    }
}

fn bill_fact(bill: &payables::types::Bill) -> SmeFact {
    SmeFact {
        kind: "bill",
        citation: cite("bill", bill.bill_id),
        source: serde_json::json!({"service": "payables.get_bill_by_header"}),
        date: Some(bill.vendor_invoice_date.to_db_string()),
        currency: Some(bill.currency.clone()),
        detail: serde_json::json!({
            "bill_id": bill.bill_id.to_string(),
            "party_id": bill.party_id.to_string(),
            "vendor_reference": bill.vendor_reference,
            "vendor_invoice_date": bill.vendor_invoice_date.to_db_string(),
            "declared_total": format_money(&bill.declared_total),
            "currency": bill.currency,
            "lifecycle": bill.lifecycle.as_str(),
            "duplicate_state": bill.duplicate_state.as_str(),
            "document_number": bill.document_number,
            "open_item_id": bill.open_item_id.map(|o| o.to_string()),
            "beneficiary_id": bill.beneficiary_id.map(|b| b.to_string()),
            "beneficiary_revision": bill.beneficiary_revision,
            "planned_accounting_date": bill.planned_accounting_date.map(|d| d.to_db_string()),
            "row_version": bill.row_version,
        }),
    }
}

/// `sme.bill_status` — the registered bill + its event journal.
pub async fn bill_status(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    tool: &'static str,
    args: &serde_json::Value,
) -> Result<super::types::ToolOutcome, SmeToolError> {
    let bill_id = req_uuid(args, "bill_id")?;
    let entity = ctx.entity_id();
    let ((facts, unavailable), at) = read_tx(registry, ctx, move |tx| {
        Box::pin(async move {
            let mut facts = Vec::new();
            let unavailable = Vec::new();
            let Some(bill) = payables::rows::get_bill(tx, &entity, &bill_id).await? else {
                return Ok((facts, unavailable));
            };
            facts.push(bill_fact(&bill));
            if let Some(item_id) = bill.open_item_id {
                if let Some(item) =
                    payables::rows::get_open_item(tx, &entity, &item_id).await?
                {
                    facts.push(open_item_ap(&item));
                }
            }
            let events = payables::rows::list_bill_events(tx, &bill_id).await?;
            for e in &events {
                facts.push(SmeFact {
                    kind: "bill_event",
                    citation: cite("bev", e.event_id),
                    source: serde_json::json!({"service": "ap_bill_events"}),
                    date: None,
                    currency: None,
                    detail: serde_json::json!({
                        "event_id": e.event_id.to_string(),
                        "seq": e.seq,
                        "kind": e.kind.as_str(),
                        "detail": e.detail,
                        "command_id": e.command_id.to_string(),
                    }),
                });
            }
            Ok((facts, unavailable))
        })
    })
    .await?;
    if facts.is_empty() {
        return Ok(super::types::ToolOutcome::Unavailable {
            reference: format!("bill:{bill_id}"),
            reason: "resource_absent".into(),
        });
    }
    Ok(super::types::ToolOutcome::Answer(answer(
        tool,
        at,
        None,
        facts,
        unavailable,
        None,
        false,
    )))
}

/// `sme.payment_status` — the settlements lane's own read.
pub async fn payment_status(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    tool: &'static str,
    args: &serde_json::Value,
) -> Result<super::types::ToolOutcome, SmeToolError> {
    let payment_id = req_uuid(args, "payment_id")?;
    let Some(p) = settlements::service::get_payment(registry, ctx, payment_id).await? else {
        return Ok(super::types::ToolOutcome::Unavailable {
            reference: format!("payment_record:{payment_id}"),
            reason: "resource_absent".into(),
        });
    };
    let facts = vec![SmeFact {
        kind: "payment",
        citation: cite("pay", p.payment_id),
        source: json!({"service": "settlements.get_payment"}),
        date: Some(p.accounting_date.to_db_string()),
        currency: Some(p.currency.clone()),
        detail: json!({
            "payment_id": p.payment_id.to_string(),
            "kind": p.kind.as_str(),
            "direction": p.direction.as_str(),
            "party_id": p.party_id.to_string(),
            "book_id": p.book_id.to_string(),
            "currency": p.currency,
            "amount": format_money(&p.amount),
            "unapplied_amount": format_money(&p.unapplied_amount),
            "accounting_date": p.accounting_date.to_db_string(),
            "funding_account_id": p.funding_account_id.to_string(),
            "source_ref": p.source_ref,
            "channel": p.channel.as_str(),
            "provider": p.provider,
            "provider_event_id": p.provider_event_id,
            "evidence_id": p.evidence_id.map(|e| e.to_string()),
            "settlement_id": p.settlement_id.to_string(),
            "beneficiary_id": p.beneficiary_id.map(|b| b.to_string()),
            "beneficiary_revision": p.beneficiary_revision,
            "intent_id": p.intent_id.map(|i| i.to_string()),
            "journal_id": p.journal_id.map(|j| j.to_string()),
            "lifecycle": p.lifecycle.as_str(),
            "row_version": p.row_version,
        }),
    }];
    Ok(super::types::ToolOutcome::Answer(answer(
        tool,
        chrono::Utc::now(),
        None,
        facts,
        Vec::new(),
        None,
        false,
    )))
}
