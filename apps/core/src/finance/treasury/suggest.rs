//! Cash-movement suggestions — the bridge to C05. Treasury NEVER moves
//! money: a suggestion is a PROPOSED plan; `apply` proves cover on
//! CONFIRMED minus restricted minus prior scheduled commitments, then
//! calls `settlements::intents::prepare` in the same transaction — the
//! intent + approval bind through the ordinary C05 path and still need
//! a C05 approver (quorum, SoD) before any money moves.
//!
//! Rule (handoff §15.3): expected receipts never fund a cover check —
//! `insufficient_confirmed_funds` only counts what exists, not what may
//! arrive.

use chrono::NaiveDate;
use rust_decimal::Decimal;
use sea_orm::DatabaseTransaction;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::finance::commands::uow::Invocation;
use crate::finance::settlements::intents as c05_intents;
use crate::finance::settlements::types::PrepareSpec;
use crate::render::format_money;

use super::error::TreasuryError;
use super::rows;
use super::rowutil as ru;
use super::sources as src;
use super::types::*;

/// Validate + normalize a `treasury.suggestions.propose` payload.
pub fn parse_suggestion_spec(payload: &Value) -> Result<SuggestionSpec, TreasuryError> {
    let uuid = |k: &str| -> Result<Uuid, TreasuryError> {
        payload[k]
            .as_str()
            .and_then(|s| Uuid::parse_str(s).ok())
            .ok_or_else(|| TreasuryError::forbidden(format!("malformed:{k}")))
    };
    let kind = payload["kind"].as_str().unwrap_or("").to_string();
    if ![
        "SCHEDULE_PAYMENT",
        "FUND_DEFICIT_PREP",
        "ACCELERATE_RECEIPT",
    ]
    .contains(&kind.as_str())
    {
        return Err(TreasuryError::forbidden("invalid_suggestion_kind"));
    }
    let mut targets = Vec::new();
    for t in payload["targets"].as_array().cloned().unwrap_or_default() {
        let item = t["open_item_id"]
            .as_str()
            .and_then(|s| Uuid::parse_str(s).ok())
            .ok_or_else(|| TreasuryError::forbidden("malformed:targets"))?;
        let amount: Decimal = t["amount"]
            .as_str()
            .ok_or_else(|| TreasuryError::forbidden("malformed:target_amount"))?
            .parse()
            .map_err(|_| TreasuryError::forbidden("malformed:target_amount"))?;
        targets.push(crate::finance::settlements::types::PaymentTarget {
            open_item_id: item,
            amount,
        });
    }
    if targets.is_empty() {
        return Err(TreasuryError::forbidden("empty_targets"));
    }
    let value_date = crate::finance::context::values::AccountingDate::parse(
        payload["value_date"].as_str().unwrap_or(""),
    )
    .map_err(|_| TreasuryError::forbidden("malformed:value_date"))?;
    Ok(SuggestionSpec {
        kind,
        forecast_run_id: payload["forecast_run_id"]
            .as_str()
            .and_then(|s| Uuid::parse_str(s).ok()),
        party_id: uuid("party_id")?,
        beneficiary_id: uuid("beneficiary_id")?,
        funding_account_id: uuid("funding_account_id")?,
        value_date,
        targets,
        note: payload["note"].as_str().map(|s| s.to_string()),
    })
}

/// Validate a `treasury.suggestions.apply` payload.
pub fn parse_apply_spec(payload: &Value) -> Result<ApplySpec, TreasuryError> {
    let suggestion_id = payload["suggestion_id"]
        .as_str()
        .and_then(|s| Uuid::parse_str(s).ok())
        .ok_or_else(|| TreasuryError::forbidden("malformed:suggestion_id"))?;
    let connector = match payload["connector"].as_str().unwrap_or("SANDBOX") {
        "LIVE" => crate::finance::settlements::types::IntentConnector::Live,
        _ => crate::finance::settlements::types::IntentConnector::Sandbox,
    };
    let ttl_secs = payload["ttl_secs"].as_i64();
    Ok(ApplySpec {
        suggestion_id,
        connector,
        ttl_secs,
    })
}

/// Insert the PROPOSED suggestion — the AP targets' currency defines the
/// suggested amount (checked against open items at apply time again by
/// C05 itself).
pub async fn propose(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    suggestion_id: Uuid,
    spec: &SuggestionSpec,
) -> Result<Value, TreasuryError> {
    // Currency must agree across targets — resolve the items' currency
    // (C05 prepare validates this again; we need it now for the row).
    let first = spec
        .targets
        .first()
        .ok_or_else(|| TreasuryError::forbidden("empty_targets"))?;
    let currency = ru::query_value(
        tx,
        "SELECT currency AS v FROM ap_open_items WHERE open_item_id = $1",
        vec![first.open_item_id.into()],
    )
    .await?
    .ok_or_else(|| TreasuryError::not_found("ap_open_item", first.open_item_id))?;
    let amount: Decimal = spec.targets.iter().map(|t| t.amount).sum();
    let row = SuggestionRow {
        suggestion_id,
        entity_id: inv.context.entity_id(),
        book_id: inv
            .context
            .book_id()
            .ok_or_else(|| TreasuryError::forbidden("book_required"))?,
        kind: spec.kind.clone(),
        status: "PROPOSED".into(),
        forecast_run_id: spec.forecast_run_id,
        party_id: spec.party_id,
        beneficiary_id: spec.beneficiary_id,
        funding_account_id: spec.funding_account_id,
        value_date: spec.value_date.to_db_string(),
        currency,
        targets: json!(spec
            .targets
            .iter()
            .map(|t| json!({
                "open_item_id": t.open_item_id.to_string(),
                "amount": format_money(&t.amount),
            }))
            .collect::<Vec<_>>()),
        amount,
        rationale: json!({
            "kind": spec.kind,
            "note": spec.note,
            "no_treasury_backdoor": true,
        }),
        cover_check: None,
        intent_id: None,
        approval_id: None,
        denial: None,
        note: spec.note.clone(),
        row_version: 0,
    };
    rows::insert_suggestion(
        tx,
        &row,
        inv.command_id,
        &inv.context.principal().id().to_string(),
    )
    .await?;
    rows::append_suggestion_event(
        tx,
        inv.context.entity_id(),
        suggestion_id,
        1,
        "PROPOSED",
        &json!({"targets": spec.targets.len()}),
        inv.command_id,
    )
    .await?;
    Ok(json!({
        "suggestion_id": suggestion_id.to_string(),
        "status": "PROPOSED",
        "amount": format_money(&amount),
        "currency": row.currency,
    }))
}

/// What `apply` produced — a created intent, or a persisted domain
/// denial (a recorded DENIED receipt; the suggestion stays PROPOSED
/// and its DENIED event + cover evidence survive).
pub enum ApplyOutcome {
    /// The C05 intent bound.
    Created(Value),
    /// A domain denial — (error code, reason, detail) for `uow::recorded`.
    Denied(&'static str, String, Value),
}

/// Record a domain denial: DENIED event on the suggestion + the
/// ApplyOutcome the service layer turns into a recorded receipt.
async fn deny(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    suggestion_id: Uuid,
    code: &'static str,
    reason: String,
    detail: Value,
) -> Result<ApplyOutcome, TreasuryError> {
    let seq = rows::suggestion_event_count(tx, suggestion_id).await? + 1;
    rows::append_suggestion_event(
        tx,
        inv.context.entity_id(),
        suggestion_id,
        seq,
        "DENIED",
        &detail,
        inv.command_id,
    )
    .await?;
    Ok(ApplyOutcome::Denied(code, reason, detail))
}

/// The apply handler: cover-check → C05 prepare in the same tx → mark
/// INTENT_CREATED. Any denial persists a DENIED event and the cover
/// evidence on the suggestion; expected receipts never fund.
pub async fn apply(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    spec: &ApplySpec,
) -> Result<ApplyOutcome, TreasuryError> {
    let entity_id = inv.context.entity_id();
    let suggestion = rows::get_suggestion_for_update(tx, entity_id, spec.suggestion_id)
        .await?
        .ok_or_else(|| TreasuryError::not_found("suggestion", spec.suggestion_id))?;
    if suggestion.status != "PROPOSED" {
        return deny(
            tx,
            inv,
            spec.suggestion_id,
            "FORBIDDEN",
            format!("suggestion_consumed:{}", suggestion.status),
            json!({"denied": true, "reason": "suggestion_consumed",
                   "current_status": suggestion.status}),
        )
        .await;
    }
    let value_date = NaiveDate::parse_from_str(&suggestion.value_date, "%Y-%m-%d")
        .map_err(|_| TreasuryError::dependency("suggestion_value_date"))?;
    let cover = src::cover_for_funding(
        tx,
        entity_id,
        suggestion.book_id,
        suggestion.funding_account_id,
        value_date,
    )
    .await;
    let cover = match cover {
        Ok(c) => c,
        Err(e) if e.code() == "FORBIDDEN" => {
            return deny(
                tx,
                inv,
                spec.suggestion_id,
                "FORBIDDEN",
                e.reason().to_string(),
                json!({"denied": true, "reason": e.reason()}),
            )
            .await;
        }
        Err(e) => return Err(e),
    };
    if cover.currency != suggestion.currency {
        return deny(
            tx,
            inv,
            spec.suggestion_id,
            "FORBIDDEN",
            format!(
                "currency_mismatch:{}:{}",
                cover.currency, suggestion.currency
            ),
            json!({"denied": true, "reason": "currency_mismatch",
                   "funding_currency": cover.currency,
                   "suggestion_currency": suggestion.currency,
                   "detail": cover.to_json()}),
        )
        .await;
    }
    if cover.headroom < suggestion.amount {
        let denial = json!({
            "denied": true,
            "reason": "insufficient_confirmed_funds",
            "detail": cover.to_json(),
            "amount_required": format_money(&suggestion.amount),
            "note": "expected receipts never fund a cover check",
        });
        return deny(
            tx,
            inv,
            spec.suggestion_id,
            "FORBIDDEN",
            format!(
                "insufficient_confirmed_funds:{}",
                format_money(&cover.headroom)
            ),
            denial,
        )
        .await;
    }

    // Compose the C05 intent — the same handler C05's own command calls;
    // treasury holds no separate movement path.
    let c05 = c05_intents::prepare(
        tx,
        &inv.context,
        inv,
        &PrepareSpec {
            party_id: suggestion.party_id,
            book_id: suggestion.book_id,
            targets: targets_of(&suggestion)?,
            beneficiary_id: Some(suggestion.beneficiary_id),
            paid_by: None,
            paid_reference: None,
            funding_account_id: suggestion.funding_account_id,
            value_date: crate::finance::context::values::AccountingDate::from_naive(value_date),
            connector: spec.connector,
            ttl_secs: spec.ttl_secs,
        },
    )
    .await?;
    let intent_id = c05.intent_id;
    let approval_id = c05
        .approval_id
        .ok_or_else(|| TreasuryError::dependency("c05_approval_missing"))?;
    rows::mark_intent_created(
        tx,
        entity_id,
        spec.suggestion_id,
        intent_id,
        Some(approval_id),
        &cover.to_json(),
        suggestion.row_version,
    )
    .await?;
    let seq = rows::suggestion_event_count(tx, spec.suggestion_id).await? + 1;
    rows::append_suggestion_event(
        tx,
        entity_id,
        spec.suggestion_id,
        seq,
        "INTENT_CREATED",
        &json!({
            "intent_id": intent_id.to_string(),
            "approval_id": approval_id.to_string(),
            "cover": cover.to_json(),
        }),
        inv.command_id,
    )
    .await?;
    Ok(ApplyOutcome::Created(json!({
        "suggestion_id": spec.suggestion_id.to_string(),
        "status": "INTENT_CREATED",
        "intent_id": intent_id.to_string(),
        "approval_id": approval_id.to_string(),
        "cover_check": cover.to_json(),
    })))
}

/// Decode the stored targets JSON back to `PaymentTarget`s.
fn targets_of(
    s: &SuggestionRow,
) -> Result<Vec<crate::finance::settlements::types::PaymentTarget>, TreasuryError> {
    let mut out = Vec::new();
    for t in s.targets.as_array().cloned().unwrap_or_default() {
        out.push(crate::finance::settlements::types::PaymentTarget {
            open_item_id: t["open_item_id"]
                .as_str()
                .and_then(|x| Uuid::parse_str(x).ok())
                .ok_or_else(|| TreasuryError::dependency("targets_decode"))?,
            amount: t["amount"]
                .as_str()
                .and_then(|x| x.parse().ok())
                .ok_or_else(|| TreasuryError::dependency("targets_decode"))?,
        });
    }
    Ok(out)
}
