//! The Act-mode preview tools — §16.3 write-proposal entry points.
//!
//! Each preview resolves the bound facts inside one read tx
//! (preflight), builds the *exact* payload echo the eventual domain
//! command will carry, digests it as the intent a bound approval pins,
//! and persists the P10 preview artifact via
//! `workflow::service::create_preview`. Nothing executes — the chain
//! stays `approval bind → domain command → receipt` as if the preview
//! never ran.

use rust_decimal::Decimal;
use serde_json::json;
use uuid::Uuid;

use crate::db::DbRegistry;
use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::digest::PayloadView;
use crate::finance::commands::uow::Execution;
use crate::finance::commercial::documents::{self, types::DocumentStatus};
use crate::finance::payables;
use crate::finance::receivables;
use crate::finance::reconciliation::service::rows as recon_rows;
use crate::finance::reconciliation::service::types::MatchState;
use crate::finance::settlements::types::{command as payment_ops, PaymentChannel, PaymentKind};
use crate::finance::workflow::{service as workflow_service, types as wtypes};
use crate::render::format_money;

use super::error::SmeToolError;
use super::reads::{
    opt_date, opt_str, opt_uuid, read_tx, req_date, req_str, req_uuid,
};
use super::types::{PreviewArtifact, ToolOutcome};

// ---------------------------------------------------------------------------
// Shared helpers
// ---------------------------------------------------------------------------

fn parse_amount(args: &serde_json::Value, name: &str) -> Result<Decimal, SmeToolError> {
    let raw = args
        .get(name)
        .and_then(|v| {
            v.as_str()
                .map(str::to_string)
                .or_else(|| v.as_i64().map(|i| i.to_string()))
                .or_else(|| v.as_f64().map(|f| f.to_string()))
        })
        .ok_or_else(|| SmeToolError::forbidden(format!("args_missing:{name}")))?;
    let d = Decimal::from_str_exact(&raw)
        .map_err(|_| SmeToolError::forbidden(format!("args_invalid:{name}:{raw}")))?;
    if d <= Decimal::ZERO {
        return Err(SmeToolError::forbidden(format!(
            "args_invalid:{name}:nonpositive"
        )));
    }
    Ok(d)
}

fn value_decimal(v: &serde_json::Value, name: &str) -> Result<Decimal, SmeToolError> {
    let raw = v
        .as_str()
        .map(str::to_string)
        .or_else(|| v.as_i64().map(|i| i.to_string()))
        .or_else(|| v.as_f64().map(|f| f.to_string()))
        .ok_or_else(|| SmeToolError::forbidden(format!("args_invalid:{name}")))?;
    Decimal::from_str_exact(&raw)
        .map_err(|_| SmeToolError::forbidden(format!("args_invalid:{name}:{raw}")))
}

fn value_i64(v: &serde_json::Value, name: &str) -> Result<Option<i64>, SmeToolError> {
    match v {
        serde_json::Value::Null => Ok(None),
        other => other
            .as_i64()
            .map(Some)
            .ok_or_else(|| SmeToolError::forbidden(format!("args_invalid:{name}"))),
    }
}

fn parse_channel(s: &str) -> Result<PaymentChannel, SmeToolError> {
    match s.to_uppercase().as_str() {
        "MANUAL" => Ok(PaymentChannel::Manual),
        "API" => Ok(PaymentChannel::Api),
        "BANK_IMPORT" => Ok(PaymentChannel::BankImport),
        "PROVIDER" => Ok(PaymentChannel::Provider),
        "EDI" => Ok(PaymentChannel::Edi),
        "PORTAL" => Ok(PaymentChannel::Portal),
        "SANDBOX" => Ok(PaymentChannel::Sandbox),
        other => Err(SmeToolError::forbidden(format!("args_invalid:channel:{other}"))),
    }
}

/// The digest the eventual domain command's `payload_digest()` will
/// produce — identical `PayloadView` material, `approval_id = None`.
fn bound_intent_digest(
    command_type: &str,
    entity_id: &Uuid,
    ctx_book: Option<&Uuid>,
    envelope_target: Option<&serde_json::Value>,
    payload: &serde_json::Value,
) -> String {
    let empty_refs: serde_json::Value = json!([]);
    crate::finance::workflow::digest::intent_digest(&PayloadView {
        command_type,
        contract_version: 1,
        entity_id,
        book_id: ctx_book,
        target: envelope_target,
        source_refs: &empty_refs,
        approval_id: None,
        policy_revision: None,
        payload,
    })
}

/// The `ExecuteInput.intent` material — exactly what the domain
/// command's envelope carries (envelope-shape target, contract 1).
fn intent_json(
    command_type: &str,
    entity_id: &Uuid,
    ctx_book: Option<Uuid>,
    envelope_target: serde_json::Value,
    payload: &serde_json::Value,
) -> serde_json::Value {
    json!({
        "command_type": command_type,
        "contract_version": 1,
        "entity_id": entity_id.to_string(),
        "book_id": ctx_book.map(|b| b.to_string()),
        "target": envelope_target,
        "source_refs": [],
        "payload": payload,
    })
}

/// Persist the P10 preview artifact via `create_preview` and project it
/// to `PreviewArtifact`. Re-invoking with identical material dedupes —
/// same `bound_digest`, same deterministic key, `deduplicated` replay.
#[allow(clippy::too_many_arguments)]
async fn materialize_preview(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    tool: &'static str,
    command_type: &'static str,
    book: Option<Uuid>,
    envelope_target: serde_json::Value,
    p10_target: Option<serde_json::Value>,
    payload: &serde_json::Value,
    intended_effects: serde_json::Value,
    plan_extra: serde_json::Value,
    policy_facts: serde_json::Value,
    idem_arg: Option<String>,
) -> Result<PreviewArtifact, SmeToolError> {
    let entity = ctx.entity_id();
    let bound_digest = bound_intent_digest(
        command_type,
        &entity,
        book.as_ref(),
        if envelope_target.is_null() {
            None
        } else {
            Some(&envelope_target)
        },
        payload,
    );
    let idem_key =
        idem_arg.unwrap_or_else(|| format!("sme-preview-{}", &bound_digest[..24]));
    let exec = workflow_service::create_preview(
        registry,
        ctx,
        &idem_key,
        wtypes::NewPreview {
            command_type: command_type.to_string(),
            contract_version: 1,
            book_id: book,
            bound_digest: bound_digest.clone(),
            target: p10_target,
            intended_effects,
            plan_extra,
            evidence_refs: json!([]),
            policy_set_name: "default".to_string(),
            policy_facts,
            ttl_secs: None,
        },
    )
    .await?;
    let receipt = match exec {
        Execution::Committed { receipt, .. } | Execution::Replay { receipt, .. } => receipt,
    };
    let result = receipt
        .result
        .clone()
        .ok_or_else(|| SmeToolError::dependency("preview_result_absent"))?;
    Ok(PreviewArtifact {
        tool,
        preview_id: result["preview_id"]
            .as_str()
            .and_then(|s| Uuid::parse_str(s).ok())
            .ok_or_else(|| SmeToolError::dependency("preview_id_missing"))?,
        status: result["status"].as_str().unwrap_or("UNKNOWN").to_string(),
        bound_digest,
        deduplicated: result["deduplicated"].as_bool().unwrap_or(false),
        policy_decision_id: result["policy_decision_id"]
            .as_str()
            .and_then(|s| Uuid::parse_str(s).ok()),
        policy_revision: result["policy_revision"].as_str().map(str::to_string),
        policy_outcome: result["policy_outcome"].as_str().map(str::to_string),
        plan: result["plan"].clone(),
        expires_at: result["expires_at"].as_str().map(str::to_string),
        evidence_id: result["evidence_id"]
            .as_str()
            .and_then(|s| Uuid::parse_str(s).ok()),
        intent: intent_json(command_type, &entity, book, envelope_target, payload),
    })
}

// ---------------------------------------------------------------------------
// Preflight result — resolved facts OR a typed Unavailable (§16.1: a
// valid answer, never an error and never invention)
// ---------------------------------------------------------------------------

enum Preflight {
    Ready,
    Unavailable { reference: String, reason: String },
}

fn unavailable(reference: impl Into<String>, reason: impl Into<String>) -> Preflight {
    Preflight::Unavailable {
        reference: reference.into(),
        reason: reason.into(),
    }
}

/// A lane-agnostic view of an open item for the record preflight.
struct ItemView {
    open_item_id: Uuid,
    party_id: Uuid,
    book_id: Uuid,
    currency: String,
    open_amount: Decimal,
    is_open: bool,
    lifecycle: &'static str,
    row_version: i64,
}

impl From<payables::types::OpenItem> for ItemView {
    fn from(i: payables::types::OpenItem) -> Self {
        ItemView {
            open_item_id: i.open_item_id,
            party_id: i.party_id,
            book_id: i.book_id,
            currency: i.currency,
            open_amount: i.open_amount,
            is_open: i.lifecycle == payables::types::OpenItemLifecycle::Open,
            lifecycle: i.lifecycle.as_str(),
            row_version: i.row_version,
        }
    }
}

impl From<receivables::types::OpenItem> for ItemView {
    fn from(i: receivables::types::OpenItem) -> Self {
        ItemView {
            open_item_id: i.open_item_id,
            party_id: i.party_id,
            book_id: i.book_id,
            currency: i.currency,
            open_amount: i.open_amount,
            is_open: i.lifecycle == receivables::types::OpenItemLifecycle::Open,
            lifecycle: i.lifecycle.as_str(),
            row_version: i.row_version,
        }
    }
}

struct ResolvedTarget {
    open_item_id: Uuid,
    amount: Decimal,
    residual_before: Decimal,
    residual_after: Decimal,
    row_version: i64,
    via: String,
}

/// `sme.preview_record_payment` / `sme.preview_record_receipt` —
/// preflight resolves the specific items (§16.2: the concrete
/// bill/version/payee, never a pronoun over stale cache), then the P10
/// artifact materializes with the exact `record_payload` echo.
pub async fn preview_record(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    tool: &'static str,
    payable: bool,
    args: &serde_json::Value,
) -> Result<ToolOutcome, SmeToolError> {
    let amount = parse_amount(args, "amount")?;
    let currency = match args.get("currency").and_then(|v| v.as_str()) {
        Some(c) if !c.is_empty() => c.to_uppercase(),
        _ => return Err(SmeToolError::forbidden("args_missing:currency")),
    };
    let funding_account_id = req_uuid(args, "funding_account_id")?;
    let accounting_date = req_date(args, "accounting_date")?;
    let source_ref = req_str(args, "source_ref")?.to_string();
    let channel = match opt_str(args, "channel")? {
        None => PaymentChannel::Manual,
        Some(c) => parse_channel(&c)?,
    };
    let arg_book = opt_uuid(args, "book_id")?;
    // The intent's book equals the bound ctx book (intent_digest pins
    // it); the payload's book is the spec's — arg or ctx-derived.
    let payload_book = match (ctx.book_id(), arg_book) {
        (Some(b), Some(a)) if a != b => {
            return Err(SmeToolError::forbidden(format!("book_mismatch:{a}:ctx={b}")))
        }
        (Some(b), _) => b,
        (None, Some(b)) => b,
        (None, None) => return Err(SmeToolError::forbidden("book_unbound:book_id")),
    };
    let spec_party = opt_uuid(args, "party_id")?;
    let beneficiary_id = if payable {
        opt_uuid(args, "beneficiary_id")?
    } else {
        None
    };
    let evidence_id = opt_uuid(args, "evidence_id")?;
    let idem = opt_str(args, "idempotency_key")?;
    let raw_targets: Vec<serde_json::Value> = args
        .get("targets")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();

    let entity = ctx.entity_id();
    let cur_tx = currency.clone();
    let ((preflight, resolved, party, envelope_target), _at) =
        read_tx(registry, ctx, move |tx| {
        Box::pin(async move {
            let mut resolved: Vec<ResolvedTarget> = Vec::new();
            let mut party_acc = spec_party;
            let mut allocated = Decimal::ZERO;
            let mut envelope_target: Option<serde_json::Value> = None;
            macro_rules! bail_unavailable {
                ($pre:expr) => {
                    return Ok(($pre, resolved, party_acc, envelope_target))
                };
            }
            for t in &raw_targets {
                let amt = value_decimal(&t["amount"], "target.amount")?;
                let expected = value_i64(&t["expected_version"], "target.expected_version")?;
                let (item, via, bound) = if let Some(b) = t
                    .get("bill_id")
                    .and_then(|v| v.as_str())
                    .and_then(|s| Uuid::parse_str(s).ok())
                {
                    let Some(bill) = payables::rows::get_bill(tx, &entity, &b).await? else {
                        bail_unavailable!(unavailable(format!("bill:{b}"), "resource_absent"));
                    };
                    if let Some(exp) = expected {
                        if bill.row_version != exp {
                            bail_unavailable!(unavailable(
                                format!("bill:{b}"),
                                format!(
                                    "stale_version:expected={exp}:actual={}",
                                    bill.row_version
                                ),
                            ));
                        }
                    }
                    let Some(item_id) = bill.open_item_id else {
                        bail_unavailable!(unavailable(
                            format!("bill:{b}"),
                            format!("state_unexpected:{}", bill.lifecycle.as_str()),
                        ));
                    };
                    let Some(item) = payables::rows::get_open_item(tx, &entity, &item_id)
                        .await?
                        .map(ItemView::from)
                    else {
                        bail_unavailable!(unavailable(
                            format!("open_item:{item_id}"),
                            "resource_absent"
                        ));
                    };
                    let bv = bill.row_version;
                    (
                        item,
                        format!("bill:{b}"),
                        json!({"kind": "ap_bills", "id": b.to_string(), "expected_version": bv}),
                    )
                } else if let Some(o) = t
                    .get("open_item_id")
                    .and_then(|v| v.as_str())
                    .and_then(|s| Uuid::parse_str(s).ok())
                {
                    let item = if payable {
                        payables::rows::get_open_item(tx, &entity, &o)
                            .await?
                            .map(ItemView::from)
                    } else {
                        receivables::rows::get_open_item(tx, &entity, &o)
                            .await?
                            .map(ItemView::from)
                    };
                    let Some(item) = item else {
                        bail_unavailable!(unavailable(
                            format!("open_item:{o}"),
                            "resource_absent"
                        ));
                    };
                    if let Some(exp) = expected {
                        if item.row_version != exp {
                            bail_unavailable!(unavailable(
                                format!("open_item:{o}"),
                                format!(
                                    "stale_version:expected={exp}:actual={}",
                                    item.row_version
                                ),
                            ));
                        }
                    }
                    let rv = item.row_version;
                    let kind = if payable { "ap_open_items" } else { "ar_open_items" };
                    (
                        item,
                        format!("open_item:{o}"),
                        json!({"kind": kind, "id": o.to_string(), "expected_version": rv}),
                    )
                } else {
                    return Err(SmeToolError::forbidden(
                        "args_invalid:target:open_item_id|bill_id",
                    ));
                };
                let bound_version = bound["expected_version"]
                    .as_i64()
                    .unwrap_or(item.row_version);
                if !item.is_open {
                    bail_unavailable!(unavailable(
                        via,
                        format!("state_unexpected:{}", item.lifecycle)
                    ));
                }
                if let Some(p) = party_acc {
                    if item.party_id != p {
                        bail_unavailable!(unavailable(
                            format!("open_item:{}", item.open_item_id),
                            "party_mismatch"
                        ));
                    }
                } else {
                    party_acc = Some(item.party_id);
                }
                if item.book_id != payload_book {
                    bail_unavailable!(unavailable(
                        format!("open_item:{}", item.open_item_id),
                        "book_mismatch"
                    ));
                }
                if item.currency != cur_tx {
                    bail_unavailable!(unavailable(
                        format!("open_item:{}", item.open_item_id),
                        format!("currency_mismatch:{}", item.currency),
                    ));
                }
                if amt > item.open_amount {
                    bail_unavailable!(unavailable(
                        format!("open_item:{}", item.open_item_id),
                        format!(
                            "insufficient_residual:{}<{}",
                            format_money(&item.open_amount),
                            format_money(&amt)
                        ),
                    ));
                }
                allocated += amt;
                resolved.push(ResolvedTarget {
                    open_item_id: item.open_item_id,
                    amount: amt,
                    residual_before: item.open_amount,
                    residual_after: item.open_amount - amt,
                    row_version: bound_version,
                    via,
                });
                if envelope_target.is_none() {
                    envelope_target = Some(bound);
                }
            }
            if allocated > amount {
                bail_unavailable!(unavailable(
                    "targets",
                    format!(
                        "targets_exceed_amount:{}>{}",
                        format_money(&allocated),
                        format_money(&amount)
                    ),
                ));
            }
            let Some(p) = party_acc else {
                return Err(SmeToolError::forbidden("args_missing:party_id"));
            };
            Ok((Preflight::Ready, resolved, Some(p), envelope_target))
        })
    })
    .await?;
    let party = match (preflight, party) {
        (Preflight::Unavailable { reference, reason }, _) => {
            return Ok(ToolOutcome::Unavailable { reference, reason })
        }
        (Preflight::Ready, Some(p)) => p,
        (Preflight::Ready, None) => {
            return Err(SmeToolError::forbidden("args_missing:party_id"))
        }
    };

    // The echo `record_payload` produces for the domain command —
    // verbatim keys, optional slots emit `null` exactly as the service
    // does, amounts already in canonical 4-decimal form.
    let payload = json!({
        "kind": if payable { PaymentKind::Payment.as_str() } else { PaymentKind::Receipt.as_str() },
        "source_ref": source_ref,
        "amount": format_money(&amount),
        "currency": currency,
        "party_id": party.to_string(),
        "book_id": payload_book.to_string(),
        "funding_account_id": funding_account_id.to_string(),
        "accounting_date": accounting_date.to_db_string(),
        "channel": channel.as_str(),
        "evidence_id": evidence_id.map(|e| e.to_string()),
        "provider_source": serde_json::Value::Null,
        "beneficiary_id": beneficiary_id.map(|b| b.to_string()),
        "targets": resolved
            .iter()
            .map(|t| json!({
                "open_item_id": t.open_item_id.to_string(),
                "amount": format_money(&t.amount),
            }))
            .collect::<Vec<_>>(),
    });
    // Intended effects mirror `payment_effects` — payment + settlement
    // + one allocation per target + journal + work item.
    let mut intended = vec![
        json!({"effect_kind": "PAYMENT_RECORD", "key": "payment:0", "target_book_id": payload_book.to_string()}),
        json!({"effect_kind": "SETTLEMENT_SOURCE", "key": "settlement:0", "target_book_id": payload_book.to_string()}),
    ];
    for (i, _) in resolved.iter().enumerate() {
        intended.push(json!({
            "effect_kind": "ALLOCATION_EVENT",
            "key": format!("allocation:{i}"),
            "target_book_id": payload_book.to_string(),
        }));
    }
    intended.push(
        json!({"effect_kind": "BOOK_JOURNAL", "key": "journal:0", "target_book_id": payload_book.to_string()}),
    );
    intended.push(
        json!({"effect_kind": "WORK_ITEM", "key": "work-item:0", "target_book_id": payload_book.to_string()}),
    );
    // The typed diff — what the command would change on each item.
    let diff: Vec<serde_json::Value> = resolved
        .iter()
        .map(|t| {
            json!({
                "open_item_id": t.open_item_id.to_string(),
                "via": t.via,
                "residual_before": format_money(&t.residual_before),
                "applied": format_money(&t.amount),
                "residual_after": format_money(&t.residual_after),
                "row_version": t.row_version,
            })
        })
        .collect();
    let artifact = materialize_preview(
        registry,
        ctx,
        tool,
        if payable {
            payment_ops::PAYMENT_RECORD
        } else {
            payment_ops::RECEIPT_RECORD
        },
        ctx.book_id(),
        envelope_target.unwrap_or(serde_json::Value::Null),
        None,
        &payload,
        json!(intended),
        json!({
            "tool": tool,
            "diff": diff,
            "kind": if payable { "payment" } else { "receipt" },
        }),
        json!({
            "amount": format_money(&amount),
            "currency": currency,
            "party_id": party.to_string(),
            "kind": if payable { "PAYMENT" } else { "RECEIPT" },
        }),
        idem,
    )
    .await?;
    Ok(ToolOutcome::Preview(artifact))
}

// ---------------------------------------------------------------------------
// sme.preview_confirm_match — recon.match.confirm on a PROPOSED match
// ---------------------------------------------------------------------------

/// `sme.preview_confirm_match` — binds the observed match row_version;
/// a PROPOSED-only gate, exact `{"match_id"}` echo, `recon_matches`
/// target.
pub async fn preview_confirm_match(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    tool: &'static str,
    args: &serde_json::Value,
) -> Result<ToolOutcome, SmeToolError> {
    let match_id = req_uuid(args, "match_id")?;
    let expected_version = match args.get("expected_version") {
        None | Some(serde_json::Value::Null) => {
            return Err(SmeToolError::forbidden("args_missing:expected_version"))
        }
        Some(v) => v
            .as_i64()
            .ok_or_else(|| SmeToolError::forbidden("args_invalid:expected_version"))?,
    };
    let idem = opt_str(args, "idempotency_key")?;
    let entity = ctx.entity_id();
    let (m_row, _at) = read_tx(registry, ctx, move |tx| {
        Box::pin(async move { recon_rows::fetch_match(tx, match_id).await.map_err(SmeToolError::from) })
    })
    .await?;
    let Some(m) = m_row else {
        return Ok(ToolOutcome::Unavailable {
            reference: format!("match:{match_id}"),
            reason: "resource_absent".into(),
        });
    };
    // Cross-entity is indistinguishable from absent — no existence leak.
    if m.entity_id != entity {
        return Ok(ToolOutcome::Unavailable {
            reference: format!("match:{match_id}"),
            reason: "resource_absent".into(),
        });
    }
    if m.row_version != expected_version {
        return Ok(ToolOutcome::Unavailable {
            reference: format!("match:{match_id}"),
            reason: format!(
                "stale_version:expected={expected_version}:actual={}",
                m.row_version
            ),
        });
    }
    if m.state != MatchState::Proposed {
        return Ok(ToolOutcome::Unavailable {
            reference: format!("match:{match_id}"),
            reason: format!("state_unexpected:{}", m.state.as_str()),
        });
    }

    let payload = json!({"match_id": match_id.to_string()});
    let envelope_target = json!({
        "kind": "recon_matches",
        "id": match_id.to_string(),
        "expected_version": expected_version,
    });
    let p10_target = json!({
        "resource_kind": "recon_matches",
        "resource_id": match_id.to_string(),
        "expected_version": expected_version,
    });
    let intended = json!([{
        "effect_kind": "RECON_MATCH",
        "key": "match:0",
        "target_book_id": ctx.book_id().map(|b| b.to_string()),
    }]);
    let artifact = materialize_preview(
        registry,
        ctx,
        tool,
        "recon.match.confirm",
        ctx.book_id(),
        envelope_target,
        Some(p10_target),
        &payload,
        intended,
        json!({
            "tool": tool,
            "diff": [{
                "match_id": match_id.to_string(),
                "state_before": "PROPOSED",
                "state_after": "CONFIRMED",
                "allocations": m.allocations,
                "difference": format_money(&m.difference),
            }],
        }),
        json!({
            "match_id": match_id.to_string(),
            "session_id": m.session_id.to_string(),
            "candidate_id": m.candidate_id,
            "rule": m.rule,
        }),
        idem,
    )
    .await?;
    Ok(ToolOutcome::Preview(artifact))
}

// ---------------------------------------------------------------------------
// sme.preview_correct_document — commercial.document.correct bound to
// the observed original's row_version
// ---------------------------------------------------------------------------

/// `sme.preview_correct_document` — resolves the original header, gates
/// on ISSUED + correctable kind, derives the correction kind, and pins
/// `expected_original_version` to the observed `row_version` (§16.2's
/// stale-cache requirement, explicit).
pub async fn preview_correct_document(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    tool: &'static str,
    args: &serde_json::Value,
) -> Result<ToolOutcome, SmeToolError> {
    let original_header_id = req_uuid(args, "original_header_id")?;
    let expected_original_version = match args.get("expected_original_version") {
        None | Some(serde_json::Value::Null) => {
            return Err(SmeToolError::forbidden(
                "args_missing:expected_original_version",
            ))
        }
        Some(v) => v
            .as_i64()
            .ok_or_else(|| SmeToolError::forbidden("args_invalid:expected_original_version"))?,
    };
    let accounting_date = req_date(args, "accounting_date")?;
    let series_id = opt_uuid(args, "series_id")?;
    let reason = opt_str(args, "reason")?;
    let issue_date = opt_date(args, "issue_date")?;
    let idem = opt_str(args, "idempotency_key")?;
    let lines = match args.get("lines") {
        None | Some(serde_json::Value::Null) => None,
        Some(v @ serde_json::Value::Array(_)) => Some(v.clone()),
        _ => return Err(SmeToolError::forbidden("args_invalid:lines")),
    };

    let entity = ctx.entity_id();
    let (header_opt, _at) = read_tx(registry, ctx, move |tx| {
        Box::pin(async move {
            documents::rows::get_header(tx, &entity, &original_header_id)
                .await
                .map_err(SmeToolError::from)
        })
    })
    .await?;
    let Some(header) = header_opt else {
        return Ok(ToolOutcome::Unavailable {
            reference: format!("commercial_document:{original_header_id}"),
            reason: "resource_absent".into(),
        });
    };
    if header.status != DocumentStatus::Issued {
        return Ok(ToolOutcome::Unavailable {
            reference: format!("commercial_document:{original_header_id}"),
            reason: format!("state_unexpected:{}", header.status.as_str()),
        });
    }
    let Some(correction_kind) = header.kind.correction_kind() else {
        return Ok(ToolOutcome::Unavailable {
            reference: format!("commercial_document:{original_header_id}"),
            reason: format!("not_correctable:{}", header.kind.as_str()),
        });
    };
    if header.row_version != expected_original_version {
        return Ok(ToolOutcome::Unavailable {
            reference: format!("commercial_document:{original_header_id}"),
            reason: format!(
                "stale_version:expected={expected_original_version}:actual={}",
                header.row_version
            ),
        });
    }

    // The verbatim echo `correct_document` emits — every key present,
    // nulls for the independent-form slots an original-based correction
    // never carries (party/book/currency/correction_kind derive from
    // the original inside the handler).
    let payload = json!({
        "original_header_id": original_header_id.to_string(),
        "expected_original_version": expected_original_version,
        "series_id": series_id.map(|s| s.to_string()),
        "reason": reason,
        "accounting_date": accounting_date.to_db_string(),
        "issue_date": issue_date.map(|d| d.to_db_string()),
        "party_id": serde_json::Value::Null,
        "book_id": serde_json::Value::Null,
        "currency": serde_json::Value::Null,
        "correction_kind": serde_json::Value::Null,
        "lines": lines,
    });
    let envelope_target = json!({
        "kind": "commercial_headers_v2",
        "id": original_header_id.to_string(),
        "expected_version": expected_original_version,
    });
    let p10_target = json!({
        "resource_kind": "commercial_headers_v2",
        "resource_id": original_header_id.to_string(),
        "expected_version": expected_original_version,
    });
    let doc_book = header.book_id;
    let intended = json!([
        {"effect_kind": "COMMERCIAL_DOCUMENT", "key": "document:0",
         "target_book_id": doc_book.map(|b| b.to_string())},
        {"effect_kind": "BOOK_JOURNAL", "key": "journal:0",
         "target_book_id": doc_book.map(|b| b.to_string())},
        {"effect_kind": "COMMERCIAL_CREDIT_LINK", "key": "credit-link:0",
         "target_book_id": serde_json::Value::Null},
    ]);
    let artifact = materialize_preview(
        registry,
        ctx,
        tool,
        "commercial.document.correct",
        ctx.book_id(),
        envelope_target,
        Some(p10_target),
        &payload,
        intended,
        json!({
            "tool": tool,
            "diff": [{
                "original_header_id": original_header_id.to_string(),
                "original_document_number": header.document_number,
                "original_status": header.status.as_str(),
                "correction_kind": correction_kind.as_str(),
                "correction_status_after": "ISSUED",
                "original_status_after": "ISSUED",
                "row_version": header.row_version,
            }],
        }),
        json!({
            "original_header_id": original_header_id.to_string(),
            "kind": header.kind.as_str(),
            "correction_kind": correction_kind.as_str(),
            "party_id": header.party_id.map(|p| p.to_string()),
        }),
        idem,
    )
    .await?;
    Ok(ToolOutcome::Preview(artifact))
}
