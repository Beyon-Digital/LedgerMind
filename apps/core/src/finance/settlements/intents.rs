//! The payment-intent contract — `payments.prepare` pins the exact
//! execution material (targets, payee revision, funding account, value
//! date) into an immutable `payment_intents` row + digest and requests a
//! bound approval; `payments.approve` binds the authorized decision to
//! that digest (a stale/moved intent denies); `payments.release`
//! consumes the approval, claims the staged external effect and — for
//! the sandbox connector — executes in-tx and records the payment
//! truthfully. The live connector never dispatches: release parks at
//! `RELEASE_DISABLED` with a follow-up WorkItem (§11.4).

use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DatabaseTransaction};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::finance::commands::uow::Invocation;
use crate::finance::commercial::master_data::types::{
    BeneficiaryDetail, BeneficiaryStatus, PartyRoleKind,
};
use crate::finance::commercial::master_data::{beneficiaries, parties};
use crate::finance::jobs::types::Lease;
use crate::finance::jobs::{effects, NewExternalEffect};
use crate::finance::payables;
use crate::finance::vault;
use crate::finance::workflow::approval::{self, DecideOutcome};
use crate::finance::workflow::types::NewWorkItem;
use crate::finance::workflow::types::{
    ApprovalState, ApprovalStepDecision, NewApproval, ObservedFacts,
};
use crate::finance::workflow::workitem;
use crate::render::format_money;

use super::digest;
use super::error::SettlementError;
use super::payments;
use super::rows;
use super::types::*;

/// Approval TTL — seven days; bound material that sits longer is stale.
const APPROVAL_TTL_SECS: i64 = 7 * 24 * 60 * 60;
/// The longest reference a person gives for a payment made by hand.
const MAX_REFERENCE_CHARS: usize = 64;
const WORKITEM_SOURCE_KIND: &str = "payment_intents";

/// Result of a prepare/approve/release — the json plus the ids the
/// service layer publishes as effects/business-ids.
pub struct IntentOutcome {
    pub result: Value,
    pub intent_id: Uuid,
    pub approval_id: Option<Uuid>,
    pub effect_id: Option<Uuid>,
    pub payment_id: Option<Uuid>,
    pub work_item_id: Option<Uuid>,
    /// Whether a `RELEASE_DISABLED` WorkItem was recorded (result carries
    /// it under `work_item_id` either way).
    pub parked: bool,
}

// ---------------------------------------------------------------------------
// prepare
// ---------------------------------------------------------------------------

/// `payments.prepare` — validate + pin the execution material and open
/// the bound approval request. Returns the intent + preview.
pub async fn prepare(
    tx: &DatabaseTransaction,
    ctx: &crate::finance::authorization::ResolvedExecutionContext,
    inv: &Invocation,
    spec: &PrepareSpec,
) -> Result<IntentOutcome, SettlementError> {
    let entity = ctx.entity_id();
    if spec.targets.is_empty() {
        return Err(SettlementError::forbidden("targets_required"));
    }
    for t in &spec.targets {
        if t.amount <= Decimal::ZERO {
            return Err(SettlementError::forbidden("amount_positive_required"));
        }
    }
    // Deterministic target order — the digest is over the sorted list.
    let mut targets = spec.targets.clone();
    targets.sort_by_key(|t| t.open_item_id);

    // Every target must be a live AP open item for this entity/party;
    // currency and book must agree across the selection.
    let mut currency: Option<String> = None;
    let mut preview_targets: Vec<Value> = Vec::new();
    let mut total = Decimal::ZERO;
    for t in &targets {
        let item = payables::rows::get_open_item(tx, &entity, &t.open_item_id)
            .await?
            .ok_or_else(|| SettlementError::not_found("ap_open_items", t.open_item_id))?;
        if item.party_id != spec.party_id {
            return Err(SettlementError::forbidden("party_mismatch"));
        }
        if item.book_id != spec.book_id {
            return Err(SettlementError::forbidden("book_mismatch"));
        }
        if !matches!(item.lifecycle, payables::types::OpenItemLifecycle::Open) {
            return Err(SettlementError::forbidden("item_not_open"));
        }
        if item.open_amount < t.amount {
            return Err(SettlementError::insufficient_residual("item_open_amount"));
        }
        match &currency {
            None => currency = Some(item.currency.clone()),
            Some(c) if *c != item.currency => {
                return Err(SettlementError::forbidden("currency_mismatch"));
            }
            _ => {}
        }
        total += t.amount;
        preview_targets.push(json!({
            "open_item_id": t.open_item_id.to_string(),
            "amount": format_money(&t.amount),
            "open_amount": format_money(&item.open_amount),
            "due_date": item.due_date.to_db_string(),
        }));
    }
    let currency = currency.ok_or_else(|| SettlementError::forbidden("targets_required"))?;

    // Party role + beneficiary pin — the payee's current revision is
    // bound into the digest AND the approval.
    let vendor_name = require_vendor(tx, &entity, &spec.party_id).await?;
    let paid_reference = own_reference(spec.paid_reference.as_deref())?;
    match spec.connector {
        IntentConnector::Live => {
            if spec.beneficiary_id.is_none() {
                return Err(SettlementError::forbidden("beneficiary_required"));
            }
            if spec.paid_by.is_some() || paid_reference.is_some() {
                return Err(SettlementError::forbidden("paid_by_is_for_hand_payments"));
            }
        }
        // With neither a payee nor how it was paid, the approver has nothing to
        // judge it by.
        IntentConnector::Sandbox if spec.beneficiary_id.is_none() && spec.paid_by.is_none() => {
            return Err(SettlementError::forbidden("paid_by_required"));
        }
        IntentConnector::Sandbox => {
            if spec.paid_by == Some(PaidBy::Cheque) && paid_reference.is_none() {
                return Err(SettlementError::forbidden("cheque_number_required"));
            }
        }
    }
    let ben = match spec.beneficiary_id {
        Some(id) => Some(payee(tx, entity, spec.connector, id).await?),
        None => None,
    };
    if let Some(ben) = &ben {
        if ben.party_id != spec.party_id {
            return Err(SettlementError::not_found(
                "beneficiary_details",
                ben.beneficiary_id,
            ));
        }
        if ben.status != BeneficiaryStatus::Active {
            return Err(SettlementError::forbidden("beneficiary_inactive"));
        }
    }
    let revision = ben.as_ref().map(|ben| ben.current_revision);
    // The account a bank file pays and what it will call the payee, for the
    // approver to see. A payment made by hand goes to no account we know of: its
    // approver sees how it was paid.
    let (payee_account, payee_name) = match (&ben, spec.connector) {
        (Some(ben), IntentConnector::Live) => {
            let key = vault::required_key()?;
            let details = vault::opened(tx, &key, entity, &ben.secret_ref).await?;
            if vault::mask(&details.account_number) != ben.account_display {
                return Err(SettlementError::forbidden(vault::ACCOUNT_MISMATCH));
            }
            (
                Some(ben.account_display.clone()),
                Some(vault::name_in_file(&details, &vendor_name)),
            )
        }
        _ => (None, None),
    };

    let targets_json: Vec<Value> = targets
        .iter()
        .map(|t| {
            json!({
                "open_item_id": t.open_item_id.to_string(),
                "amount": format_money(&t.amount),
            })
        })
        .collect();
    let material = digest::intent_material(&digest::IntentMaterial {
        entity_id: &entity,
        book_id: &spec.book_id,
        party_id: &spec.party_id,
        currency: &currency,
        targets: &json!(targets_json),
        beneficiary: spec.beneficiary_id.zip(revision),
        paid_by: spec.paid_by.map(|p| p.as_str()),
        paid_reference: paid_reference.as_deref(),
        funding_account_id: &spec.funding_account_id,
        value_date: &spec.value_date.to_db_string(),
        connector: spec.connector.as_str(),
        total: &format_money(&total),
    });
    let intent_digest = digest::intent_digest(&material);
    let request_nonce = rows::count_intents_by_digest(tx, &entity, &intent_digest).await? + 1;

    // The bound approval — beneficiary_moved + digest axes bind the
    // material; the approver sees the preview as impact material.
    let preview = json!({
        "party_id": spec.party_id.to_string(),
        "book_id": spec.book_id.to_string(),
        "currency": currency,
        "total": format_money(&total),
        "targets": preview_targets,
        "beneficiary_id": spec.beneficiary_id.map(|b| b.to_string()),
        "beneficiary_revision": revision,
        "paid_by": spec.paid_by.map(|p| p.as_str()),
        "paid_reference": paid_reference,
        "payee_account": payee_account,
        "payee_name": payee_name,
        "payee_name_differs": payee_name
            .as_deref()
            .is_some_and(|name| vault::names_differ(name, &vendor_name)),
        "vendor_name": vendor_name,
        "funding_account_id": spec.funding_account_id.to_string(),
        "value_date": spec.value_date.to_db_string(),
        "connector": spec.connector.as_str(),
    });
    let intent_id = digest::intent_identity(&entity, &inv.command_id);
    let approval = approval::request(
        tx,
        ctx,
        &NewApproval {
            operation: command::RELEASE.to_string(),
            contract_version: 1,
            bound_digest: intent_digest.clone(),
            source_kind: Some(WORKITEM_SOURCE_KIND.to_string()),
            source_id: Some(intent_id.to_string()),
            source_version: Some(1),
            amount: Some(format_money(&total)),
            currency: Some(currency.clone()),
            beneficiary_id: spec.beneficiary_id,
            beneficiary_revision: revision,
            policy_versions: json!({}),
            approver_spec: json!({
                "kind": "capability",
                "capability": "payment:approve",
                "quorum": 1,
                "sod": "requester_neq_approver",
            }),
            ttl_secs: Some(spec.ttl_secs.unwrap_or(APPROVAL_TTL_SECS)),
            impact_preview: preview.clone(),
            proposal_ref: None,
            request_nonce,
            create_work_item: true,
            book_id: Some(spec.book_id),
        },
    )
    .await
    .map_err(SettlementError::from)?;
    let approval_id = approval.approval.approval_id;

    let intent = PaymentIntent {
        intent_id,
        entity_id: entity,
        party_id: spec.party_id,
        book_id: spec.book_id,
        currency: currency.clone(),
        total,
        targets: json!(targets_json),
        beneficiary_id: spec.beneficiary_id,
        beneficiary_revision: revision,
        funding_account_id: spec.funding_account_id,
        value_date: spec.value_date,
        connector: spec.connector,
        paid_by: spec.paid_by,
        paid_reference,
        intent_digest,
        lifecycle: IntentLifecycle::Prepared,
        approval_id: Some(approval_id),
        effect_id: None,
        payment_id: None,
        event_seq: 1,
        created_command_id: inv.command_id,
        created_at: chrono::Utc::now(),
        updated_at: chrono::Utc::now(),
        row_version: 1,
    };
    let intent = rows::insert_intent(tx, &intent)
        .await?
        .ok_or_else(|| SettlementError::retryable("intent_claim_race"))?;
    rows::append_intent_event(
        tx,
        &intent,
        IntentEventKind::Prepared,
        &json!({
            "intent_digest": intent.intent_digest,
            "approval_id": approval_id.to_string(),
            "preview": preview,
        }),
        &inv.command_id,
    )
    .await?;

    Ok(IntentOutcome {
        result: json!({
            "intent_id": intent.intent_id.to_string(),
            "lifecycle": IntentLifecycle::Prepared.as_str(),
            "intent_digest": intent.intent_digest,
            "approval_id": approval_id.to_string(),
            "preview": preview,
        }),
        intent_id: intent.intent_id,
        approval_id: Some(approval_id),
        effect_id: None,
        payment_id: None,
        work_item_id: None,
        parked: false,
    })
}

/// The person's own reference for a payment made by hand, as it is kept.
fn own_reference(raw: Option<&str>) -> Result<Option<String>, SettlementError> {
    let Some(text) = raw.map(str::trim).filter(|text| !text.is_empty()) else {
        return Ok(None);
    };
    if text.chars().count() > MAX_REFERENCE_CHARS || text.chars().any(char::is_control) {
        return Err(SettlementError::forbidden("paid_reference_invalid"));
    }
    Ok(Some(text.to_string()))
}

/// The payee of a payment, held as it is until the transaction ends. For a
/// payment that goes in a bank file, refused unless the account it shows is the
/// one sealed behind it; one made by hand is not sent to that account.
async fn payee(
    tx: &DatabaseTransaction,
    entity: Uuid,
    connector: IntentConnector,
    beneficiary_id: Uuid,
) -> Result<BeneficiaryDetail, SettlementError> {
    let ben = beneficiaries::get_for_share(tx, beneficiary_id)
        .await?
        .filter(|ben| ben.entity_id == entity)
        .ok_or_else(|| SettlementError::not_found("beneficiary_details", beneficiary_id))?;
    if connector == IntentConnector::Sandbox {
        return Ok(ben);
    }
    match vault::problem_of(tx, entity, &ben.secret_ref, &ben.account_display).await? {
        Some(problem) => Err(SettlementError::forbidden(problem)),
        None => Ok(ben),
    }
}

/// The vendor's name.
async fn require_vendor(
    tx: &DatabaseTransaction,
    entity: &Uuid,
    party_id: &Uuid,
) -> Result<String, SettlementError> {
    let party = parties::get(tx, *party_id)
        .await
        .map_err(SettlementError::from)?
        .ok_or_else(|| SettlementError::not_found("parties", party_id))?;
    if party.entity_id != *entity {
        return Err(SettlementError::not_found("parties", party_id));
    }
    let roles = parties::live_roles(tx, *party_id)
        .await
        .map_err(SettlementError::from)?;
    if !roles.iter().any(|r| r.role == PartyRoleKind::Vendor) {
        return Err(SettlementError::forbidden("party_role_required:VENDOR"));
    }
    Ok(party.display_name)
}

// ---------------------------------------------------------------------------
// approve
// ---------------------------------------------------------------------------

/// `payments.approve` — bind the authorized decision to the intent's
/// exact digest; on APPROVE the external effect is staged so release can
/// claim it.
pub async fn approve(
    tx: &DatabaseTransaction,
    ctx: &crate::finance::authorization::ResolvedExecutionContext,
    inv: &Invocation,
    spec: &ApproveSpec,
) -> Result<IntentOutcome, SettlementError> {
    let entity = ctx.entity_id();
    let intent = rows::get_intent_for_update(tx, &spec.intent_id)
        .await?
        .ok_or_else(|| SettlementError::not_found("payment_intents", spec.intent_id))?;
    if intent.entity_id != entity {
        return Err(SettlementError::not_found(
            "payment_intents",
            spec.intent_id,
        ));
    }
    if intent.lifecycle != IntentLifecycle::Prepared {
        return Err(SettlementError::forbidden(format!(
            "lifecycle:{}",
            intent.lifecycle.as_str()
        )));
    }
    let approval_id = intent
        .approval_id
        .ok_or_else(|| SettlementError::dependency("intent_approval_missing"))?;

    // The approval must bind THIS intent's digest — a tampered or
    // rebound approval never applies.
    let approval_row = approval::get(tx, &approval_id)
        .await
        .map_err(SettlementError::from)?
        .ok_or_else(|| SettlementError::dependency("approval_missing"))?;
    if approval_row.bound_digest != intent.intent_digest
        || approval_row.operation != command::RELEASE
        || approval_row.source_id.as_deref() != Some(spec.intent_id.to_string().as_str())
    {
        return Err(SettlementError::approval_stale("approval_binding_mismatch"));
    }

    let decision = ApprovalStepDecision::parse(&spec.decision)
        .ok_or_else(|| SettlementError::forbidden("decision_invalid"))?;
    // A rejection always goes through; an approval is of the payee as shown.
    if decision == ApprovalStepDecision::Approve {
        if let Some(id) = intent.beneficiary_id {
            let ben = payee(tx, entity, intent.connector, id).await?;
            if Some(ben.current_revision) != intent.beneficiary_revision {
                return Err(SettlementError::approval_stale("beneficiary_moved"));
            }
        }
        if intent.connector == IntentConnector::Live
            && !approval_row.impact_preview["payee_name"].is_string()
        {
            return Err(SettlementError::forbidden(vault::NAME_NOT_SHOWN));
        }
    }
    let out = approval::decide(tx, ctx, inv, &approval_id, decision, spec.reason.as_deref())
        .await
        .map_err(SettlementError::from)?;
    let approval_row = match out {
        DecideOutcome::Applied(row) => row,
        DecideOutcome::Expired(_) => {
            return Err(SettlementError::approval_stale("approval_expired"));
        }
    };

    match approval_row.state {
        ApprovalState::Approved => {
            // Stage the external effect the release will claim —
            // APPROVED from the start since the deciding command already
            // holds the bound approval.
            let effect_id = effects::stage(
                tx,
                &NewExternalEffect {
                    execution_key: format!("payment-release:{}", intent.intent_id),
                    connector: intent.connector.as_str().to_string(),
                    operation: command::RELEASE.to_string(),
                    contract_version: 1,
                    entity_id: entity,
                    command_id: Some(inv.command_id),
                    command_effect_id: None,
                    destination: json!({
                        "beneficiary_id": intent.beneficiary_id.map(|b| b.to_string()),
                        "beneficiary_revision": intent.beneficiary_revision,
                        "party_id": intent.party_id.to_string(),
                        "funding_account_id": intent.funding_account_id.to_string(),
                    }),
                    payload: json!({
                        "intent_id": intent.intent_id.to_string(),
                        "intent_digest": intent.intent_digest,
                        "total": format_money(&intent.total),
                        "currency": intent.currency,
                        "value_date": intent.value_date.to_db_string(),
                        "targets": intent.targets,
                    }),
                    provider_idempotency_key: format!("payment-release:{}", intent.intent_id),
                    idempotent: true,
                    approved: true,
                    approval_ref: Some(approval_id.to_string()),
                    max_attempts: 1,
                    correlation_id: inv.context.correlation_id().map(str::to_string),
                },
            )
            .await
            .map_err(SettlementError::from)?;
            let intent = rows::update_intent_state(
                tx,
                &intent,
                IntentLifecycle::Approved,
                Some(approval_id),
                Some(effect_id),
                None,
            )
            .await?;
            rows::append_intent_event(
                tx,
                &intent,
                IntentEventKind::Approved,
                &json!({
                    "approval_id": approval_id.to_string(),
                    "effect_id": effect_id.to_string(),
                }),
                &inv.command_id,
            )
            .await?;
            Ok(IntentOutcome {
                result: json!({
                    "intent_id": intent.intent_id.to_string(),
                    "lifecycle": IntentLifecycle::Approved.as_str(),
                    "intent_digest": intent.intent_digest,
                    "approval_id": approval_id.to_string(),
                    "effect_id": effect_id.to_string(),
                }),
                intent_id: intent.intent_id,
                approval_id: Some(approval_id),
                effect_id: Some(effect_id),
                payment_id: None,
                work_item_id: None,
                parked: false,
            })
        }
        ApprovalState::Rejected => {
            let intent =
                rows::update_intent_state(tx, &intent, IntentLifecycle::Rejected, None, None, None)
                    .await?;
            rows::append_intent_event(
                tx,
                &intent,
                IntentEventKind::Rejected,
                &json!({
                    "approval_id": approval_id.to_string(),
                    "reason": spec.reason,
                }),
                &inv.command_id,
            )
            .await?;
            Ok(IntentOutcome {
                result: json!({
                    "intent_id": intent.intent_id.to_string(),
                    "lifecycle": IntentLifecycle::Rejected.as_str(),
                    "intent_digest": intent.intent_digest,
                    "approval_id": approval_id.to_string(),
                }),
                intent_id: intent.intent_id,
                approval_id: Some(approval_id),
                effect_id: None,
                payment_id: None,
                work_item_id: None,
                parked: false,
            })
        }
        // Quorum unmet — the step is recorded; the intent stays
        // PREPARED until the approval resolves.
        ApprovalState::Requested => Ok(IntentOutcome {
            result: json!({
                "intent_id": intent.intent_id.to_string(),
                "lifecycle": IntentLifecycle::Prepared.as_str(),
                "intent_digest": intent.intent_digest,
                "approval_id": approval_id.to_string(),
                "pending": true,
            }),
            intent_id: intent.intent_id,
            approval_id: Some(approval_id),
            effect_id: None,
            payment_id: None,
            work_item_id: None,
            parked: false,
        }),
        other => Err(SettlementError::dependency(format!(
            "decide_state_unexpected:{}",
            other.as_str()
        ))),
    }
}

// ---------------------------------------------------------------------------
// release
// ---------------------------------------------------------------------------

/// Verify that an approved intent's bound approval is still exact (digest,
/// operation, source, payee revision, expiry) under the approval's lock, and
/// spend it. Every way of releasing money goes through here:
/// `payments.release`, and exporting a payment run. The caller holds the
/// intent's row lock. Returns the approval and the staged effect.
pub async fn verify_and_consume(
    tx: &DatabaseTransaction,
    ctx: &crate::finance::authorization::ResolvedExecutionContext,
    inv: &Invocation,
    intent: &PaymentIntent,
) -> Result<(Uuid, Uuid), SettlementError> {
    if intent.lifecycle != IntentLifecycle::Approved {
        return Err(SettlementError::forbidden(format!(
            "lifecycle:{}",
            intent.lifecycle.as_str()
        )));
    }
    let approval_id = intent
        .approval_id
        .ok_or_else(|| SettlementError::dependency("intent_approval_missing"))?;
    let effect_id = intent
        .effect_id
        .ok_or_else(|| SettlementError::dependency("intent_effect_missing"))?;

    // Binding re-verified under the approval row's lock: digest +
    // operation + source pin; the payee as it is now, locked so that it cannot
    // change between this check and the money leaving.
    let beneficiary_revision = match intent.beneficiary_id {
        Some(id) => Some(
            payee(tx, intent.entity_id, intent.connector, id)
                .await?
                .current_revision,
        ),
        None => None,
    };
    let observed = ObservedFacts {
        source_version: None,
        beneficiary_revision,
    };
    let approval_row =
        approval::verify_binding(tx, ctx, inv, &approval_id, &intent.intent_digest, &observed)
            .await
            .map_err(SettlementError::from)?;
    if approval_row.operation != command::RELEASE
        || approval_row.source_id.as_deref() != Some(intent.intent_id.to_string().as_str())
    {
        return Err(SettlementError::approval_stale("approval_binding_mismatch"));
    }
    if approval_row.state != ApprovalState::Approved {
        return Err(SettlementError::approval_stale(format!(
            "approval_state:{}",
            approval_row.state.as_str()
        )));
    }
    if let Some(expires) = approval_row.expires_at {
        if expires <= chrono::Utc::now() {
            return Err(SettlementError::approval_stale("approval_expired"));
        }
    }

    // The decision is spent on this release attempt — single-use.
    approval::consume_binding(tx, ctx, inv, &approval_row)
        .await
        .map_err(SettlementError::from)?;
    Ok((approval_id, effect_id))
}

/// `payments.release` — verify the bound approval is still exact, consume
/// it, claim the staged effect and execute. The live connector parks at
/// `RELEASE_DISABLED` (never a provider call); the sandbox connector
/// executes in-tx and records the payment truthfully.
pub async fn release(
    tx: &DatabaseTransaction,
    ctx: &crate::finance::authorization::ResolvedExecutionContext,
    inv: &Invocation,
    spec: &ReleaseSpec,
) -> Result<IntentOutcome, SettlementError> {
    let entity = ctx.entity_id();
    let intent = rows::get_intent_for_update(tx, &spec.intent_id)
        .await?
        .ok_or_else(|| SettlementError::not_found("payment_intents", spec.intent_id))?;
    if intent.entity_id != entity {
        return Err(SettlementError::not_found(
            "payment_intents",
            spec.intent_id,
        ));
    }
    // An intent in an open run is released by exporting the run.
    if let Some(run_id) = crate::finance::payment_runs::guard::open_run_of(tx, intent.intent_id)
        .await
        .map_err(SettlementError::storage)?
    {
        return Err(SettlementError::forbidden(format!(
            "in_payment_run:{run_id}"
        )));
    }
    // A reference that came with the payment. What was approved stays as it was.
    let intent = match own_reference(spec.paid_reference.as_deref())? {
        None => intent,
        Some(_) if intent.connector == IntentConnector::Live => {
            return Err(SettlementError::forbidden("paid_by_is_for_hand_payments"));
        }
        Some(given) if intent.paid_reference.is_none() => {
            rows::set_paid_reference(tx, &intent, &given).await?
        }
        Some(given) if intent.paid_reference.as_ref() == Some(&given) => intent,
        Some(_) => return Err(SettlementError::forbidden("paid_reference_already_given")),
    };
    let (approval_id, effect_id) = verify_and_consume(tx, ctx, inv, &intent).await?;

    let effect = effects::get(tx, effect_id)
        .await
        .map_err(SettlementError::from)?
        .ok_or_else(|| SettlementError::dependency("effect_missing"))?;
    if effect.entity_id != entity {
        return Err(SettlementError::dependency("effect_entity_mismatch"));
    }

    match intent.connector {
        IntentConnector::Live => {
            // Truthfully disabled — the effect stays staged, the intent
            // parks terminal, the follow-up WorkItem drives a live
            // settlement path once the connector ships.
            let (wi, _c) = workitem::create(
                tx,
                &inv.context,
                &NewWorkItem {
                    item_type: "payments.release_disabled".to_string(),
                    book_id: Some(intent.book_id),
                    source_kind: Some(WORKITEM_SOURCE_KIND.to_string()),
                    source_id: Some(intent.intent_id.to_string()),
                    source_version: Some(intent.row_version),
                    title_key: "workitem.payments.release_disabled".to_string(),
                    safe_parameters: json!({
                        "intent_id": intent.intent_id.to_string(),
                        "total": format_money(&intent.total),
                        "currency": intent.currency,
                        "connector": intent.connector.as_str(),
                    }),
                    reason_code: Some("live_release_disabled".to_string()),
                    priority: 70,
                    due_at: None,
                    queue: "payables".to_string(),
                    available_actions: json!(["payments.release.retry"]),
                    blocked_reasons: json!([]),
                    evidence_refs: json!([]),
                    required: false,
                    dedupe_key: digest::release_disabled_key(&intent.intent_id),
                },
            )
            .await
            .map_err(SettlementError::from)?;
            let intent = rows::update_intent_state(
                tx,
                &intent,
                IntentLifecycle::ReleaseDisabled,
                None,
                None,
                None,
            )
            .await?;
            rows::append_intent_event(
                tx,
                &intent,
                IntentEventKind::ReleaseDisabled,
                &json!({
                    "approval_id": approval_id.to_string(),
                    "effect_id": effect_id.to_string(),
                    "work_item_id": wi.work_item_id.to_string(),
                }),
                &inv.command_id,
            )
            .await?;
            Ok(IntentOutcome {
                result: json!({
                    "intent_id": intent.intent_id.to_string(),
                    "lifecycle": IntentLifecycle::ReleaseDisabled.as_str(),
                    "intent_digest": intent.intent_digest,
                    "approval_id": approval_id.to_string(),
                    "work_item_id": wi.work_item_id.to_string(),
                }),
                intent_id: intent.intent_id,
                approval_id: Some(approval_id),
                effect_id: Some(effect_id),
                payment_id: None,
                work_item_id: Some(wi.work_item_id),
                parked: true,
            })
        }
        IntentConnector::Sandbox => {
            // Claim the effect in-tx — the fenced UPDATE pins the lease.
            let claimed = tx
                .query_one(super::rowutil::stmt(
                    "UPDATE external_effects SET state = 'CLAIMED', \
                       lease_owner = $2, \
                       lease_expiry = NOW() + INTERVAL '60 seconds', \
                       fencing = fencing + 1, last_attempt_at = NOW(), \
                       last_checked_at = NOW(), updated_at = NOW() \
                     WHERE effect_id = $1::uuid AND state = 'APPROVED' \
                     RETURNING fencing::text AS fencing",
                    vec![
                        effect_id.to_string().into(),
                        format!("settlements-release:{}", inv.command_id).into(),
                    ],
                ))
                .await
                .map_err(SettlementError::storage)?
                .ok_or_else(|| SettlementError::dependency("effect_not_approved"))?;
            let fencing: i64 = super::rowutil::req_str(&claimed, "fencing")?
                .parse()
                .map_err(|_| SettlementError::dependency("fencing_decode"))?;
            let lease = Lease {
                owner: format!("settlements-release:{}", inv.command_id),
                fencing,
                lease_ms: 60_000,
            };
            let provider_ref = format!("sandbox:{}", intent.intent_id);
            effects::mark_submitted(tx, effect_id, &lease, &provider_ref)
                .await
                .map_err(SettlementError::from)?;
            effects::confirm(tx, effect_id, &lease, Some(&provider_ref), None)
                .await
                .map_err(SettlementError::from)?;

            // The money event itself — same record path as a booked
            // payment: ap settlement + targets + journal, channel
            // SANDBOX, source_ref pinned to the intent.
            let targets: Vec<PaymentTarget> = intent
                .targets
                .as_array()
                .cloned()
                .unwrap_or_default()
                .iter()
                .filter_map(|t| {
                    Some(PaymentTarget {
                        open_item_id: Uuid::parse_str(t["open_item_id"].as_str()?).ok()?,
                        amount: Decimal::from_str_exact(t["amount"].as_str()?).ok()?,
                    })
                })
                .collect();
            let outcome = payments::record(
                tx,
                ctx,
                inv,
                PaymentKind::Payment,
                &RecordSpec {
                    source_ref: format!("intent:{}", intent.intent_id),
                    amount: intent.total,
                    currency: intent.currency.clone(),
                    party_id: intent.party_id,
                    book_id: intent.book_id,
                    funding_account_id: intent.funding_account_id,
                    accounting_date: spec.accounting_date,
                    channel: PaymentChannel::Sandbox,
                    evidence_id: None,
                    provider_source: None,
                    beneficiary_id: intent.beneficiary_id,
                    targets,
                },
            )
            .await?;
            // Link the booked payment back to the intent.
            let link = tx
                .execute(super::rowutil::stmt(
                    "UPDATE payment_records SET intent_id = $2::uuid, \
                     row_version = row_version + 1 \
                     WHERE payment_id = $1::uuid",
                    vec![
                        outcome.payment_id.to_string().into(),
                        intent.intent_id.to_string().into(),
                    ],
                ))
                .await
                .map_err(SettlementError::storage)?;
            let _ = link;

            let intent = rows::update_intent_state(
                tx,
                &intent,
                IntentLifecycle::ReleasedSandbox,
                None,
                None,
                Some(outcome.payment_id),
            )
            .await?;
            rows::append_intent_event(
                tx,
                &intent,
                IntentEventKind::ReleasedSandbox,
                &json!({
                    "payment_id": outcome.payment_id.to_string(),
                    "effect_id": effect_id.to_string(),
                    "provider_ref": provider_ref,
                    "paid_by": intent.paid_by.map(|p| p.as_str()),
                    "paid_reference": intent.paid_reference,
                }),
                &inv.command_id,
            )
            .await?;
            let mut result = json!({
                "intent_id": intent.intent_id.to_string(),
                "lifecycle": IntentLifecycle::ReleasedSandbox.as_str(),
                "intent_digest": intent.intent_digest,
                "approval_id": approval_id.to_string(),
                "payment_id": outcome.payment_id.to_string(),
                "settlement_id": outcome
                    .settlement_id
                    .map(|s| s.to_string()),
                "journal_id": outcome
                    .journal_id
                    .map(|j| j.to_string()),
                "deduplicated": outcome.deduplicated,
            });
            if let Some(a) = outcome.result["allocations"].as_array() {
                result["allocations"] = Value::Array(a.clone());
            }
            Ok(IntentOutcome {
                result,
                intent_id: intent.intent_id,
                approval_id: Some(approval_id),
                effect_id: Some(effect_id),
                payment_id: Some(outcome.payment_id),
                work_item_id: None,
                parked: false,
            })
        }
    }
}
