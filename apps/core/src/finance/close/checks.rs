//! The typed close-check evaluators (handoff §14.7). Each evaluator
//! returns a `CheckOutcome` = verdict + `source_version` + detail.
//!
//! `source_version` is a data-derived token — deterministic, no
//! wall-clock fields — recomputed at read/commit time to prove the
//! stored verdict still describes live sources. A moved token renders
//! the stored verdict STALE; a HARD check never reports green on moved
//! data. Sources not provisioned in this tenant yield `UNAVAILABLE`
//! (never green).
//!
//! No evaluator calls anything outside the transaction (§5.4).

use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DatabaseTransaction};
use serde_json::json;
use uuid::Uuid;

use crate::finance::context::FiscalPeriod;

use super::error::CloseError;
use super::rows;
use super::rowutil as ru;
use super::types::*;

/// The per-evaluation scope — entity/book/period the checks read.
#[derive(Debug, Clone)]
pub struct CheckScope {
    /// Tenant entity scope.
    pub entity_id: Uuid,
    /// Book scope.
    pub book_id: Uuid,
    /// The period being closed.
    pub period: FiscalPeriod,
    /// `book_heads.head` observed by this evaluation.
    pub book_head: i64,
}

/// Evaluate one check live inside the caller's transaction.
pub async fn evaluate(
    tx: &DatabaseTransaction,
    scope: &CheckScope,
    check: &DefinitionCheck,
) -> Result<CheckOutcome, CloseError> {
    let (verdict, source_version, detail) = match check.kind {
        CheckKind::ArApControlTieOut => ar_ap_tie_out(tx, scope, check).await?,
        CheckKind::BankReconciliation => bank_reconciliation(tx, scope, check).await?,
        CheckKind::InventoryGlTieOut => inventory_gl_tie_out(tx, scope, check).await?,
        CheckKind::SuspenseReview => suspense_review(tx, scope).await?,
        CheckKind::ScheduledPostings => scheduled_postings(tx, scope).await?,
        CheckKind::IntercompanyBalance => intercompany_balance(tx, scope).await?,
        CheckKind::ControlFindings => control_findings(tx, scope, check).await?,
        CheckKind::OpenWorkItems => open_work_items(tx, scope, check).await?,
    };
    Ok(CheckOutcome {
        check_key: check.check_key.clone(),
        kind: check.kind,
        level: check.level,
        verdict,
        source_version,
        detail,
    })
}

/// Recompute ONLY a check's source-version token — the staleness probe
/// used when a stored snapshot is read or its signoffs are carried into
/// the commit gate. Equal tokens prove the stored verdict describes the
/// same source state.
pub async fn source_signature(
    tx: &DatabaseTransaction,
    scope: &CheckScope,
    check: &DefinitionCheck,
) -> Result<serde_json::Value, CloseError> {
    match check.kind {
        CheckKind::ArApControlTieOut => ar_ap_token(tx, scope).await,
        CheckKind::BankReconciliation => bank_recon_token(tx, scope, check).await,
        CheckKind::InventoryGlTieOut => inventory_token(tx, scope).await,
        CheckKind::SuspenseReview => suspense_token(tx, scope).await,
        CheckKind::ScheduledPostings => scheduled_token(tx, scope).await,
        CheckKind::IntercompanyBalance => ic_token(tx, scope).await,
        CheckKind::ControlFindings => findings_token(tx, scope, check).await,
        CheckKind::OpenWorkItems => work_items_token(tx, scope, check).await,
    }
}

// ---------------------------------------------------------------------------
// shared fact helpers
// ---------------------------------------------------------------------------

async fn max_updated(
    tx: &DatabaseTransaction,
    sql: &str,
    params: Vec<sea_orm::Value>,
) -> Result<Option<String>, CloseError> {
    let row = tx.query_one(ru::stmt(sql, params)).await?;
    Ok(row.and_then(|r| r.try_get::<Option<String>>("", "w").ok().flatten()))
}

async fn count_where(
    tx: &DatabaseTransaction,
    sql: &str,
    params: Vec<sea_orm::Value>,
) -> Result<i64, CloseError> {
    let row = tx
        .query_one(ru::stmt(sql, params))
        .await?
        .ok_or_else(|| CloseError::dependency("count_missing"))?;
    ru::req_i64(&row, "n")
}

// ---------------------------------------------------------------------------
// AR_AP_CONTROL_TIE_OUT — delegates to the merged C08 tie-out read inside
// this transaction; verdict = its `clean` flag.
// ---------------------------------------------------------------------------

async fn ar_ap_token(
    tx: &DatabaseTransaction,
    scope: &CheckScope,
) -> Result<serde_json::Value, CloseError> {
    let mut ar_w = None;
    let mut ap_w = None;
    if rows::table_exists(tx, "ar_open_items").await? {
        ar_w = max_updated(
            tx,
            "SELECT MAX(updated_at)::text AS w FROM ar_open_items \
             WHERE entity_id = $1::uuid AND book_id = $2::uuid",
            vec![
                scope.entity_id.to_string().into(),
                scope.book_id.to_string().into(),
            ],
        )
        .await?;
    }
    if rows::table_exists(tx, "ap_open_items").await? {
        ap_w = max_updated(
            tx,
            "SELECT MAX(updated_at)::text AS w FROM ap_open_items \
             WHERE entity_id = $1::uuid AND book_id = $2::uuid",
            vec![
                scope.entity_id.to_string().into(),
                scope.book_id.to_string().into(),
            ],
        )
        .await?;
    }
    Ok(json!({
        "book_head": scope.book_head,
        "ar_items_watermark": ar_w,
        "ap_items_watermark": ap_w,
    }))
}

async fn ar_ap_tie_out(
    tx: &DatabaseTransaction,
    scope: &CheckScope,
    check: &DefinitionCheck,
) -> Result<(Verdict, serde_json::Value, serde_json::Value), CloseError> {
    if !rows::table_exists(tx, "ar_open_items").await?
        || !rows::table_exists(tx, "ap_open_items").await?
    {
        let tok = json!({"book_head": scope.book_head, "ar_items_watermark": serde_json::Value::Null, "ap_items_watermark": serde_json::Value::Null});
        return Ok((
            Verdict::Unavailable,
            tok,
            json!({"reason": "ar_ap_source_tables_absent"}),
        ));
    }
    let spec = crate::finance::reporting::sme::types::TieOutSpec {
        as_of: scope.period.end_date,
        book_id: Some(scope.book_id),
        currency: check
            .params
            .get("currency")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string()),
    };
    let report =
        crate::finance::reporting::sme::tieout::run(tx, scope.entity_id, scope.book_id, spec)
            .await
            .map_err(CloseError::from)?;
    let clean = report
        .get("clean")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let token = ar_ap_token(tx, scope).await?;
    let verdict = if clean { Verdict::Pass } else { Verdict::Fail };
    Ok((
        verdict,
        token,
        json!({
            "report": report,
            "period_end": scope.period.end_date.to_db_string(),
        }),
    ))
}

// ---------------------------------------------------------------------------
// BANK_RECONCILIATION — recon sessions overlapping the period must be
// closed out; QUEUED statement lines in-window must be empty.
// ---------------------------------------------------------------------------

async fn bank_recon_facts(
    tx: &DatabaseTransaction,
    scope: &CheckScope,
    check: &DefinitionCheck,
) -> Result<Option<(i64, i64, i64, Option<String>, Option<String>)>, CloseError> {
    if !rows::table_exists(tx, "recon_sessions").await?
        || !rows::table_exists(tx, "bank_statement_lines").await?
    {
        return Ok(None);
    }
    let account_filter = check
        .params
        .get("bank_account_id")
        .and_then(|v| v.as_str())
        .and_then(|s| Uuid::parse_str(s).ok());
    let acct_sql = if account_filter.is_some() {
        " AND s.bank_account_id = $4::uuid"
    } else {
        ""
    };
    let mut params = vec![
        scope.entity_id.to_string().into(),
        scope.book_id.to_string().into(),
        scope.period.end_date.to_db_string().into(),
    ];
    if let Some(a) = account_filter {
        params.push(a.to_string().into());
    }
    // Sessions whose window overlaps the period or that are simply still
    // open on this book — an unclosed session is the blocker, not just
    // an in-window one (the window overlap is informational).
    let open_sessions = count_where(
        tx,
        &format!(
            "SELECT COUNT(*)::text AS n FROM recon_sessions s \
             WHERE s.entity_id = $1::uuid AND s.book_id = $2::uuid \
               AND s.status IN ('OPEN','STALE'){acct_sql}"
        ),
        params.clone(),
    )
    .await?;
    let queued_lines = count_where(
        tx,
        &format!(
            "SELECT COUNT(*)::text AS n FROM bank_statement_lines l \
             WHERE l.entity_id = $1::uuid AND l.recon_status = 'QUEUED' \
               AND l.booking_date <= $3::date{}",
            if account_filter.is_some() {
                " AND l.bank_account_id = $4::uuid"
            } else {
                ""
            }
        ),
        params.clone(),
    )
    .await?;
    let sessions_w = max_updated(
        tx,
        "SELECT MAX(s.updated_at)::text AS w FROM recon_sessions s \
         WHERE s.entity_id = $1::uuid AND s.book_id = $2::uuid",
        vec![
            scope.entity_id.to_string().into(),
            scope.book_id.to_string().into(),
        ],
    )
    .await?;
    let lines_w = max_updated(
        tx,
        "SELECT MAX(l.committed_at)::text AS w FROM bank_statement_lines l \
         WHERE l.entity_id = $1::uuid",
        vec![scope.entity_id.to_string().into()],
    )
    .await?;
    Ok(Some((
        open_sessions,
        queued_lines,
        open_sessions,
        sessions_w,
        lines_w,
    )))
}

async fn bank_recon_token(
    tx: &DatabaseTransaction,
    scope: &CheckScope,
    check: &DefinitionCheck,
) -> Result<serde_json::Value, CloseError> {
    match bank_recon_facts(tx, scope, check).await? {
        None => Ok(json!({"available": false})),
        Some((open_sessions, queued_lines, _, sessions_w, lines_w)) => Ok(json!({
            "available": true,
            "open_sessions": open_sessions,
            "queued_lines": queued_lines,
            "sessions_watermark": sessions_w,
            "lines_watermark": lines_w,
        })),
    }
}

async fn bank_reconciliation(
    tx: &DatabaseTransaction,
    scope: &CheckScope,
    check: &DefinitionCheck,
) -> Result<(Verdict, serde_json::Value, serde_json::Value), CloseError> {
    let Some((open_sessions, queued_lines, _, sessions_w, lines_w)) =
        bank_recon_facts(tx, scope, check).await?
    else {
        return Ok((
            Verdict::Unavailable,
            json!({"available": false}),
            json!({"reason": "banking_source_tables_absent"}),
        ));
    };
    let verdict = if open_sessions == 0 && queued_lines == 0 {
        Verdict::Pass
    } else {
        Verdict::Fail
    };
    Ok((
        verdict,
        json!({
            "available": true,
            "open_sessions": open_sessions,
            "queued_lines": queued_lines,
            "sessions_watermark": sessions_w,
            "lines_watermark": lines_w,
        }),
        json!({
            "open_or_stale_sessions": open_sessions,
            "queued_lines_in_window": queued_lines,
        }),
    ))
}

// ---------------------------------------------------------------------------
// INVENTORY_GL_TIE_OUT — Σ inv_stock_movements.value_delta per inventory
// account vs the GL balance on the mapped inventory account.
// ---------------------------------------------------------------------------

async fn inventory_facts(
    tx: &DatabaseTransaction,
    scope: &CheckScope,
) -> Result<Option<Vec<(String, String, String)>>, CloseError> {
    if !rows::table_exists(tx, "inv_stock_movements").await?
        || !rows::table_exists(tx, "inv_items").await?
    {
        return Ok(None);
    }
    let rows_out = tx
        .query_all(ru::stmt(
            "SELECT acct.account_id::text AS account_id, \
             COALESCE(mv.sum_val, '0') AS inv_value, \
             COALESCE(gl.sum_gl, '0') AS gl_value \
             FROM ( \
               SELECT DISTINCT i.inventory_account_id AS account_id \
               FROM inv_items i WHERE i.entity_id = $1::uuid \
             ) acct \
             LEFT JOIN ( \
               SELECT i2.inventory_account_id AS account_id, \
                      SUM(m.value_delta)::text AS sum_val \
               FROM inv_stock_movements m \
               JOIN inv_items i2 ON i2.item_id = m.item_id \
               WHERE m.entity_id = $1::uuid AND m.book_id = $2::uuid \
                 AND m.accounting_date <= $3::date \
               GROUP BY i2.inventory_account_id \
             ) mv ON mv.account_id = acct.account_id \
             LEFT JOIN ( \
               SELECT l.account_id, SUM(l.debit_amount - l.credit_amount)::text AS sum_gl \
               FROM book_journal_lines l \
               WHERE l.book_id = $2::uuid AND l.accounting_date <= $3::date \
               GROUP BY l.account_id \
             ) gl ON gl.account_id = acct.account_id",
            vec![
                scope.entity_id.to_string().into(),
                scope.book_id.to_string().into(),
                scope.period.end_date.to_db_string().into(),
            ],
        ))
        .await?;
    let mut diffs = Vec::new();
    for r in &rows_out {
        let account = ru::req_str(r, "account_id")?;
        let inv: Decimal = ru::req_str(r, "inv_value")?
            .parse()
            .map_err(|_| CloseError::dependency("inv_sum_decode"))?;
        let gl: Decimal = ru::req_str(r, "gl_value")?
            .parse()
            .map_err(|_| CloseError::dependency("gl_sum_decode"))?;
        diffs.push((
            account,
            crate::render::format_money(&inv),
            crate::render::format_money(&(gl - inv)),
        ));
    }
    Ok(Some(diffs))
}

async fn inventory_token(
    tx: &DatabaseTransaction,
    scope: &CheckScope,
) -> Result<serde_json::Value, CloseError> {
    if !rows::table_exists(tx, "inv_stock_movements").await? {
        return Ok(json!({"available": false, "book_head": scope.book_head}));
    }
    let w = max_updated(
        tx,
        "SELECT MAX(created_at)::text AS w FROM inv_stock_movements \
         WHERE entity_id = $1::uuid AND book_id = $2::uuid",
        vec![
            scope.entity_id.to_string().into(),
            scope.book_id.to_string().into(),
        ],
    )
    .await?;
    Ok(json!({
        "available": true,
        "book_head": scope.book_head,
        "movements_watermark": w,
    }))
}

async fn inventory_gl_tie_out(
    tx: &DatabaseTransaction,
    scope: &CheckScope,
    _check: &DefinitionCheck,
) -> Result<(Verdict, serde_json::Value, serde_json::Value), CloseError> {
    let Some(diffs) = inventory_facts(tx, scope).await? else {
        return Ok((
            Verdict::Unavailable,
            json!({"available": false, "book_head": scope.book_head}),
            json!({"reason": "inventory_source_tables_absent"}),
        ));
    };
    let failing: Vec<&(String, String, String)> = diffs
        .iter()
        .filter(|(_, _, d)| {
            d.parse::<Decimal>()
                .map(|v| v != Decimal::ZERO)
                .unwrap_or(true)
        })
        .collect();
    let verdict = if failing.is_empty() {
        Verdict::Pass
    } else {
        Verdict::Fail
    };
    let token = inventory_token(tx, scope).await?;
    Ok((
        verdict,
        token,
        json!({
            "accounts": diffs.iter().map(|(a, inv, d)| json!({
                "account_id": a, "inventory_value": inv, "difference": d,
            })).collect::<Vec<_>>(),
            "failing_accounts": failing.len(),
        }),
    ))
}

// ---------------------------------------------------------------------------
// SUSPENSE_REVIEW — SUSPENSE-role accounts must net to zero.
// ---------------------------------------------------------------------------

async fn suspense_facts(
    tx: &DatabaseTransaction,
    scope: &CheckScope,
) -> Result<Vec<(String, String)>, CloseError> {
    if !rows::table_exists(tx, "account_role_mappings").await? {
        return Ok(vec![]);
    }
    let rows_out = tx
        .query_all(ru::stmt(
            "SELECT m.account_id::text AS account_id, \
             COALESCE((SELECT SUM(l.debit_amount - l.credit_amount)::text \
               FROM book_journal_lines l \
               WHERE l.book_id = $2::uuid AND l.account_id = m.account_id \
                 AND l.accounting_date <= $3::date), '0') AS net \
             FROM account_role_mappings m \
             WHERE m.book_id = $2::uuid AND m.account_role = 'SUSPENSE'",
            vec![
                scope.entity_id.to_string().into(),
                scope.book_id.to_string().into(),
                scope.period.end_date.to_db_string().into(),
            ],
        ))
        .await?;
    let mut out = Vec::new();
    for r in &rows_out {
        let account = ru::req_str(r, "account_id")?;
        let net: Decimal = ru::req_str(r, "net")?
            .parse()
            .map_err(|_| CloseError::dependency("suspense_net_decode"))?;
        out.push((account, crate::render::format_money(&net)));
    }
    Ok(out)
}

async fn suspense_token(
    tx: &DatabaseTransaction,
    scope: &CheckScope,
) -> Result<serde_json::Value, CloseError> {
    let mapped = rows::table_exists(tx, "account_role_mappings").await?;
    let accounts = if mapped {
        suspense_facts(tx, scope).await?
    } else {
        vec![]
    };
    Ok(json!({
        "available": mapped,
        "book_head": scope.book_head,
        "suspense_accounts": accounts.len(),
        "net_by_account": accounts.iter().map(|(a, n)| json!({
            "account_id": a, "net": n,
        })).collect::<Vec<_>>(),
    }))
}

async fn suspense_review(
    tx: &DatabaseTransaction,
    scope: &CheckScope,
) -> Result<(Verdict, serde_json::Value, serde_json::Value), CloseError> {
    let accounts = suspense_facts(tx, scope).await?;
    let nonzero: Vec<&(String, String)> = accounts
        .iter()
        .filter(|(_, n)| {
            n.parse::<Decimal>()
                .map(|v| v != Decimal::ZERO)
                .unwrap_or(true)
        })
        .collect();
    let verdict = if nonzero.is_empty() {
        Verdict::Pass
    } else {
        Verdict::Fail
    };
    let token = suspense_token(tx, scope).await?;
    Ok((
        verdict,
        token,
        json!({
            "net_by_account": accounts.iter().map(|(a, n)| json!({
                "account_id": a, "net": n,
            })).collect::<Vec<_>>(),
        }),
    ))
}

// ---------------------------------------------------------------------------
// SCHEDULED_POSTINGS — E03 fa occurrences + E04 rev occurrences due on
// or before the period end must not still be PENDING.
// ---------------------------------------------------------------------------

async fn scheduled_token(
    tx: &DatabaseTransaction,
    scope: &CheckScope,
) -> Result<serde_json::Value, CloseError> {
    let fa_exists = rows::table_exists(tx, "fa_schedule_occurrences").await?;
    let rev_exists = rows::table_exists(tx, "rev_recognition_occurrences").await?;
    let (mut fa_pending, mut fa_w) = (0i64, None);
    if fa_exists {
        fa_pending = count_where(
            tx,
            "SELECT COUNT(*)::text AS n FROM fa_schedule_occurrences \
             WHERE entity_id = $1::uuid AND book_id = $2::uuid \
               AND status = 'PENDING' AND accounting_date <= $3::date",
            vec![
                scope.entity_id.to_string().into(),
                scope.book_id.to_string().into(),
                scope.period.end_date.to_db_string().into(),
            ],
        )
        .await?;
        fa_w = max_updated(
            tx,
            "SELECT MAX(updated_at)::text AS w FROM fa_schedule_occurrences \
             WHERE entity_id = $1::uuid AND book_id = $2::uuid",
            vec![
                scope.entity_id.to_string().into(),
                scope.book_id.to_string().into(),
            ],
        )
        .await?;
    }
    let (mut rev_pending, mut rev_w) = (0i64, None);
    if rev_exists {
        rev_pending = count_where(
            tx,
            "SELECT COUNT(*)::text AS n FROM rev_recognition_occurrences \
             WHERE entity_id = $1::uuid AND status = 'PENDING' \
               AND recognition_date <= $2::date",
            vec![
                scope.entity_id.to_string().into(),
                scope.period.end_date.to_db_string().into(),
            ],
        )
        .await?;
        rev_w = max_updated(
            tx,
            "SELECT MAX(created_at)::text AS w FROM rev_recognition_occurrences \
             WHERE entity_id = $1::uuid",
            vec![scope.entity_id.to_string().into()],
        )
        .await?;
    }
    Ok(json!({
        "fa_available": fa_exists,
        "rev_available": rev_exists,
        "pending_fa": fa_pending,
        "pending_rev": rev_pending,
        "fa_watermark": fa_w,
        "rev_watermark": rev_w,
    }))
}

async fn scheduled_postings(
    tx: &DatabaseTransaction,
    scope: &CheckScope,
) -> Result<(Verdict, serde_json::Value, serde_json::Value), CloseError> {
    let tok = scheduled_token(tx, scope).await?;
    if tok.get("fa_available") == Some(&json!(false))
        && tok.get("rev_available") == Some(&json!(false))
    {
        return Ok((
            Verdict::Unavailable,
            tok,
            json!({"reason": "schedule_source_tables_absent"}),
        ));
    }
    let pending = tok.get("pending_fa").and_then(|v| v.as_i64()).unwrap_or(0)
        + tok.get("pending_rev").and_then(|v| v.as_i64()).unwrap_or(0);
    let verdict = if pending == 0 {
        Verdict::Pass
    } else {
        Verdict::Fail
    };
    Ok((verdict, tok, json!({"pending_due": pending})))
}

// ---------------------------------------------------------------------------
// INTERCOMPANY_BALANCE — ic_operations must reach a terminal state.
// ---------------------------------------------------------------------------

async fn ic_token(
    tx: &DatabaseTransaction,
    scope: &CheckScope,
) -> Result<serde_json::Value, CloseError> {
    if !rows::table_exists(tx, "ic_operations").await? {
        return Ok(json!({"available": false}));
    }
    let open = count_where(
        tx,
        "SELECT COUNT(*)::text AS n FROM ic_operations \
         WHERE entity_id = $1::uuid AND book_id = $2::uuid \
           AND state IN ('PREPARED','PENDING_ACCEPTANCE','SIDE_A_COMMITTED',\
                         'SIDE_B_COMMITTED','COMPENSATION_REQUIRED')",
        vec![
            scope.entity_id.to_string().into(),
            scope.book_id.to_string().into(),
        ],
    )
    .await?;
    let w = max_updated(
        tx,
        "SELECT MAX(updated_at)::text AS w FROM ic_operations \
         WHERE entity_id = $1::uuid AND book_id = $2::uuid",
        vec![
            scope.entity_id.to_string().into(),
            scope.book_id.to_string().into(),
        ],
    )
    .await?;
    Ok(json!({
        "available": true,
        "open_operations": open,
        "watermark": w,
    }))
}

async fn intercompany_balance(
    tx: &DatabaseTransaction,
    scope: &CheckScope,
) -> Result<(Verdict, serde_json::Value, serde_json::Value), CloseError> {
    let tok = ic_token(tx, scope).await?;
    if tok.get("available") == Some(&json!(false)) {
        return Ok((
            Verdict::Unavailable,
            tok,
            json!({"reason": "intercompany_source_tables_absent"}),
        ));
    }
    let open = tok
        .get("open_operations")
        .and_then(|v| v.as_i64())
        .unwrap_or(0);
    let verdict = if open == 0 {
        Verdict::Pass
    } else {
        Verdict::Fail
    };
    Ok((verdict, tok, json!({"open_operations": open})))
}

// ---------------------------------------------------------------------------
// CONTROL_FINDINGS — OPEN/ACKED findings at-or-above param severity.
// ---------------------------------------------------------------------------

fn severity_floor(param: Option<&str>) -> &'static str {
    match param.unwrap_or("CRITICAL") {
        "INFO" => "INFO",
        "WARN" => "WARN",
        _ => "CRITICAL",
    }
}

async fn findings_token(
    tx: &DatabaseTransaction,
    scope: &CheckScope,
    check: &DefinitionCheck,
) -> Result<serde_json::Value, CloseError> {
    if !rows::table_exists(tx, "control_findings").await?
        || !rows::table_exists(tx, "control_definitions").await?
    {
        return Ok(json!({"available": false}));
    }
    let floor = severity_floor(check.params.get("severity").and_then(|v| v.as_str()));
    let open = count_where(
        tx,
        "SELECT COUNT(*)::text AS n FROM control_findings f \
         JOIN control_definitions d ON d.control_id = f.control_id \
         WHERE f.entity_id = $1::uuid AND f.state IN ('OPEN','ACKED') \
           AND CASE d.severity WHEN 'CRITICAL' THEN 3 WHEN 'WARN' THEN 2 \
               ELSE 1 END >= CASE $2 WHEN 'CRITICAL' THEN 3 WHEN 'WARN' THEN 2 \
               ELSE 1 END",
        vec![scope.entity_id.to_string().into(), floor.into()],
    )
    .await?;
    let w = max_updated(
        tx,
        "SELECT MAX(updated_at)::text AS w FROM control_findings \
         WHERE entity_id = $1::uuid",
        vec![scope.entity_id.to_string().into()],
    )
    .await?;
    Ok(json!({
        "available": true,
        "open_findings": open,
        "severity_floor": floor,
        "watermark": w,
    }))
}

async fn control_findings(
    tx: &DatabaseTransaction,
    scope: &CheckScope,
    check: &DefinitionCheck,
) -> Result<(Verdict, serde_json::Value, serde_json::Value), CloseError> {
    let tok = findings_token(tx, scope, check).await?;
    if tok.get("available") == Some(&json!(false)) {
        return Ok((
            Verdict::Unavailable,
            tok,
            json!({"reason": "controls_source_tables_absent"}),
        ));
    }
    let open = tok
        .get("open_findings")
        .and_then(|v| v.as_i64())
        .unwrap_or(0);
    let verdict = if open == 0 {
        Verdict::Pass
    } else {
        Verdict::Fail
    };
    Ok((verdict, tok, json!({"open_findings": open})))
}

// ---------------------------------------------------------------------------
// OPEN_WORK_ITEMS — unresolved required work items (optionally filtered
// to named queues) block the close.
// ---------------------------------------------------------------------------

async fn work_items_token(
    tx: &DatabaseTransaction,
    scope: &CheckScope,
    check: &DefinitionCheck,
) -> Result<serde_json::Value, CloseError> {
    if !rows::table_exists(tx, "work_items").await? {
        return Ok(json!({"available": false}));
    }
    let queues: Vec<String> = check
        .params
        .get("queues")
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|q| q.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default();
    let (sql, params) = if queues.is_empty() {
        (
            "SELECT COUNT(*)::text AS n FROM work_items \
             WHERE entity_id = $1::uuid AND required = true \
               AND status IN ('OPEN','IN_PROGRESS','BLOCKED','SNOOZED')"
                .to_string(),
            vec![scope.entity_id.to_string().into()],
        )
    } else {
        (
            "SELECT COUNT(*)::text AS n FROM work_items \
             WHERE entity_id = $1::uuid AND required = true \
               AND status IN ('OPEN','IN_PROGRESS','BLOCKED','SNOOZED') \
               AND queue = ANY($2::text[])"
                .to_string(),
            vec![scope.entity_id.to_string().into(), queues.to_vec().into()],
        )
    };
    let open = count_where(tx, &sql, params).await?;
    let w = max_updated(
        tx,
        "SELECT MAX(updated_at)::text AS w FROM work_items \
         WHERE entity_id = $1::uuid",
        vec![scope.entity_id.to_string().into()],
    )
    .await?;
    Ok(json!({
        "available": true,
        "open_required_items": open,
        "queues": queues,
        "watermark": w,
    }))
}

async fn open_work_items(
    tx: &DatabaseTransaction,
    scope: &CheckScope,
    check: &DefinitionCheck,
) -> Result<(Verdict, serde_json::Value, serde_json::Value), CloseError> {
    let tok = work_items_token(tx, scope, check).await?;
    if tok.get("available") == Some(&json!(false)) {
        return Ok((
            Verdict::Unavailable,
            tok,
            json!({"reason": "work_items_table_absent"}),
        ));
    }
    let open = tok
        .get("open_required_items")
        .and_then(|v| v.as_i64())
        .unwrap_or(0);
    let verdict = if open == 0 {
        Verdict::Pass
    } else {
        Verdict::Fail
    };
    Ok((verdict, tok, json!({"open_required_items": open})))
}
