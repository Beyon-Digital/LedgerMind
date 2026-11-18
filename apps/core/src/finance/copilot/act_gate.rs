//! The governed AI write gate (ADR-0011; formerly the HC06 Act gate).
//!
//! Every AI-originated ledger write on an activated tenant — an approved run
//! proposal, `POST /api/v1/copilot/tools/invoke`, MCP `tools/call`, a
//! `command_gate` caller, or a triggered run — dispatches through this one
//! chain:
//!
//!   lane probe (entity + ACTIVE PRIMARY book)
//!     → `resolve_mcp` (the true copilot channel — MCP-class claims)
//!     → `refuse_excluded` (operations an AI may never perform, ADR-0011 §5)
//!     → `grounding::journal_intent_for` (payload validated by
//!       `plan::decode` before anything is staged)
//!     → `workflow::evaluate_agent_write` (the workspace's active policy set
//!       over the declared facts; the decision is recorded)
//!     → `apply_floor` (payment release and marking a return filed always
//!       need a person, whatever any policy set says)
//!     → verdict:
//!         DENY              → refused, nothing staged
//!         REQUIRE_APPROVAL  → a bound approval + review-queue work item; a
//!                             person's decision is the only thing that
//!                             releases it. A person's click on a chat proposal
//!                             counts as that decision when they are eligible
//!         ALLOW             → a bound approval decided BY THE POLICY DECISION
//!                             (never by the requesting principal), then
//!                             executed
//!     → `grounding::execute` (`journal.post` envelope: mint claim +
//!       verify/consume the bound approval inside the handler tx — authority
//!       is re-resolved and re-checked at the execution fence, never trusted
//!       from staging time)
//!
//! The result maps onto the perimeter's verdict vocabulary so
//! `copilot::tools::ToolInvocation::outcome` reads `Committed`/`Denied`/
//! `Failed`/`Ambiguous` the same way it always has. A write held for review
//! surfaces as *pending* (`Held`, carried as `Ambiguous` to older callers),
//! never as a failure, and carries the approval to decide.
//!
//! Denials (policy DENY, authorization refused anywhere in the chain,
//! recorded DENIED receipts) and failures (domain/infrastructure errors after
//! dispatch began) are distinct: `denied` is the refuse-without-write case.

use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DbBackend, Statement};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::accounting::canonical::{self, LaneScope};
use crate::auth::TenantContext;
use crate::db::{self, DbRegistry};
use crate::errors::PersistenceError;
use crate::finance::authorization::{self, RequestSelection, ResolvedExecutionContext};
use crate::finance::commands::types::ReceiptState;
use crate::finance::commands::uow::Execution;
use crate::finance::context::error as vocab;
use crate::finance::copilot::grounding::{
    self, BridgedIntent, BridgedOutcome, ProposalHandle, ProposalRequest,
};
use crate::finance::workflow::service as workflow_service;
use crate::finance::workflow::types::{
    ApprovalStepDecision, PolicyDecisionRow, PolicyEffect, PolicyInput, PolicyVerdict,
};
use crate::ledger;

/// Where an AI-originated write came from. The origin decides whether a
/// person has already made a decision on it, and is the `agent_channel` fact
/// policy rules can test.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    /// A person approved a chat proposal, or clicked accept on a suggestion.
    /// Their click is the human decision for a REQUIRE_APPROVAL verdict.
    Human,
    /// `POST /api/v1/copilot/tools/invoke` — no person decided.
    Rest,
    /// MCP `tools/call` — no person decided.
    Mcp,
    /// A triggered or scheduled run — no person decided.
    Trigger,
}

impl Origin {
    /// The `agent_channel` policy fact.
    pub fn channel_fact(self) -> &'static str {
        match self {
            Origin::Human => "CHAT",
            Origin::Rest => "REST",
            Origin::Mcp => "MCP",
            Origin::Trigger => "TRIGGER",
        }
    }

    /// A person's decision was already captured for this dispatch.
    pub fn has_human_decision(self) -> bool {
        matches!(self, Origin::Human)
    }
}

/// Operations an AI-originated call may never perform, whatever any policy set
/// says (ADR-0011 §5: no self-escalation). A person is required.
pub fn excluded_reason(operation: &str) -> Option<&'static str> {
    if operation.starts_with("workflow.policy.") {
        Some("policy sets and autonomy settings need a person")
    } else if operation == "workflow.approval.decide" {
        Some("an approval can only be decided by a person or by a policy decision")
    } else if operation.starts_with("agent.automation.") {
        Some("registering or activating an automation needs a person")
    } else {
        None
    }
}

/// Operations whose outcome can never be ALLOW (ADR-0011 floor rules):
/// releasing a payment and marking a tax return as filed.
pub fn is_floor_operation(operation: &str) -> bool {
    operation == "payments.release"
        || (operation.starts_with("tax.return.")
            && (operation.ends_with(".file")
                || operation.ends_with(".filed")
                || operation.ends_with(".mark_filed")
                || operation.ends_with(".submit")))
}

/// Apply the code-level floor to a policy outcome: an ALLOW on a floor
/// operation becomes REQUIRE_APPROVAL. DENY and REQUIRE_APPROVAL are never
/// relaxed. Returns the effective outcome and whether the floor changed it.
pub fn apply_floor(operation: &str, outcome: PolicyEffect) -> (PolicyEffect, bool) {
    if outcome == PolicyEffect::Allow && is_floor_operation(operation) {
        (PolicyEffect::RequireApproval, true)
    } else {
        (outcome, false)
    }
}

/// Turn a verdict's merged approval requirements into the `approver_spec` an
/// approval stores. No requirement means "any member may decide" (today's
/// behaviour on the default preset).
pub fn approver_spec_from(requirements: Option<&Value>) -> Value {
    let default = json!({"kind": "any_member", "quorum": 1, "sod": "none"});
    let Some(req) = requirements else {
        return default;
    };
    // The unverifiable-input requirement already has the stored shape.
    if req.get("kind").is_some() {
        return req.clone();
    }
    let quorum = req
        .get("quorum")
        .and_then(Value::as_i64)
        .unwrap_or(1)
        .max(1);
    let sod = req.get("sod").and_then(Value::as_str).unwrap_or("none");
    let memberships = req
        .get("membership_ids")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let capabilities: Vec<&str> = req
        .get("capabilities")
        .and_then(Value::as_array)
        .map(|v| v.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    if !memberships.is_empty() {
        json!({"kind": "memberships", "membership_ids": memberships, "quorum": quorum, "sod": sod})
    } else if let Some(cap) = capabilities.first() {
        json!({"kind": "capability", "capability": cap, "quorum": quorum, "sod": sod})
    } else {
        json!({"kind": "any_member", "quorum": quorum, "sod": sod})
    }
}

/// Semantic verdict of one gated Act dispatch — the same vocabulary
/// `copilot::tools::EffectOutcome` publishes, plus `Held`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActVerdict {
    /// `journal.post` committed (or replayed a prior commit).
    Committed,
    /// Refused — policy DENY, failed authority check or a recorded DENIED
    /// receipt. Nothing was written by this dispatch.
    Denied,
    /// Domain failure after dispatch began (plan/decode/closed period).
    Failed,
    /// Reached the command layer with no authoritative verdict —
    /// `CommittedUnverified` ("committed; verification pending") or an
    /// ambiguous receipt state. Surfaces as pending, never as failure.
    Ambiguous,
    /// The policy requires a person; the write waits in the review queue as an
    /// approval. Nothing was written. Surfaces as pending.
    Held,
}

/// The truthful outcome of one gated Act dispatch, with the canonical
/// breadcrumbs (approval/digest/command) attached for the envelope.
#[derive(Debug)]
pub struct ActGateResult {
    pub verdict: ActVerdict,
    /// `committed_version` of the journal.post receipt when known.
    pub aggregate_version: i32,
    /// The denial/failure detail (`code:reason` or a bare reason).
    pub error: Option<String>,
    /// The execute command replayed a prior commit for this dispatch.
    pub deduplicated: bool,
    /// The bound approval minted for this dispatch (`None` when staging
    /// failed before `approval.request` returned).
    pub approval_id: Option<Uuid>,
    /// The exact intent digest the approval binds (`execute` verifies it
    /// verbatim — a changed plan cannot execute under this approval).
    pub bound_digest: Option<String>,
    /// The `journal.post` command receipt id when dispatch reached it.
    pub command_id: Option<Uuid>,
    /// `PENDING_NOTE` when the verdict is committed-but-unverified.
    pub pending_note: Option<String>,
    /// The recorded policy decision this dispatch was judged by.
    pub policy_decision_id: Option<Uuid>,
    /// The review-queue item when the write is held for a person.
    pub work_item_id: Option<Uuid>,
}

impl ActGateResult {
    /// Lift onto `copilot::tools::EffectOutcome` — invoked ≠ committed;
    /// pending ≠ failure.
    pub fn effect_outcome(&self) -> crate::copilot::tools::EffectOutcome {
        use crate::copilot::tools::EffectOutcome;
        match self.verdict {
            ActVerdict::Committed => EffectOutcome::Succeeded,
            ActVerdict::Denied => EffectOutcome::Denied,
            ActVerdict::Failed => EffectOutcome::Failed,
            ActVerdict::Ambiguous | ActVerdict::Held => EffectOutcome::Ambiguous,
        }
    }

    /// Map onto the legacy `CommitOutcome` vocabulary `command_gate`
    /// publishes (`GateOutcome::from_commit` consumes it). The denied/
    /// pending distinction is carried on [`Self::verdict`], which the gate
    /// maps onto `authorization_denied`/`status` separately.
    pub fn to_commit_outcome(&self) -> ledger::CommitOutcome {
        ledger::CommitOutcome {
            success: self.verdict == ActVerdict::Committed,
            execution_code: if self.verdict == ActVerdict::Committed {
                0
            } else {
                ledger::EXECUTION_CODE_VALIDATION_ERROR
            },
            dynamic_version: self.aggregate_version,
            tracking_error: self.error.clone().unwrap_or_default(),
            deduplicated: self.deduplicated,
        }
    }

    fn bare(verdict: ActVerdict) -> Self {
        Self {
            verdict,
            aggregate_version: 0,
            error: None,
            deduplicated: false,
            approval_id: None,
            bound_digest: None,
            command_id: None,
            pending_note: None,
            policy_decision_id: None,
            work_item_id: None,
        }
    }
}

fn committed(
    aggregate_version: i32,
    deduplicated: bool,
    handle: &ProposalHandle,
    command_id: Option<Uuid>,
) -> ActGateResult {
    ActGateResult {
        aggregate_version,
        deduplicated,
        approval_id: Some(handle.approval_id),
        bound_digest: Some(handle.bound_digest.clone()),
        command_id,
        ..ActGateResult::bare(ActVerdict::Committed)
    }
}

fn denied(
    error: String,
    approval_id: Option<Uuid>,
    bound_digest: Option<String>,
    command_id: Option<Uuid>,
) -> ActGateResult {
    ActGateResult {
        error: Some(error),
        approval_id,
        bound_digest,
        command_id,
        ..ActGateResult::bare(ActVerdict::Denied)
    }
}

fn failed(
    error: String,
    approval_id: Option<Uuid>,
    bound_digest: Option<String>,
    command_id: Option<Uuid>,
) -> ActGateResult {
    ActGateResult {
        error: Some(error),
        approval_id,
        bound_digest,
        command_id,
        ..ActGateResult::bare(ActVerdict::Failed)
    }
}

fn ambiguous(
    pending_note: Option<String>,
    approval_id: Option<Uuid>,
    bound_digest: Option<String>,
    command_id: Option<Uuid>,
) -> ActGateResult {
    ActGateResult {
        approval_id,
        bound_digest,
        command_id,
        pending_note,
        ..ActGateResult::bare(ActVerdict::Ambiguous)
    }
}

fn held(handle: &ProposalHandle, reason: String) -> ActGateResult {
    ActGateResult {
        error: Some(reason),
        approval_id: Some(handle.approval_id),
        bound_digest: Some(handle.bound_digest.clone()),
        work_item_id: handle.work_item_id,
        ..ActGateResult::bare(ActVerdict::Held)
    }
}

/// The refusal-class command codes — refused authority/approval states map
/// to `Denied`; anything else maps to `Failed`.
fn refusal(code: &str) -> bool {
    matches!(
        code,
        vocab::FORBIDDEN
            | vocab::APPROVAL_REQUIRED
            | vocab::APPROVAL_STALE
            | vocab::RESOURCE_NOT_FOUND
    )
}

/// What the recorded policy decision said.
#[derive(Debug, Clone)]
struct GateVerdict {
    decision_id: Uuid,
    policy_revision: String,
    outcome: PolicyEffect,
    requirements: Option<Value>,
    fired_rule_keys: Vec<String>,
}

/// The keys of the rules that fired, from a verdict's `matched_rules` detail.
fn fired_rule_keys(matched_rules: &Value) -> Vec<String> {
    matched_rules
        .as_array()
        .map(|rules| {
            rules
                .iter()
                .filter(|r| r.get("verdict").and_then(Value::as_str) == Some("fired"))
                .filter_map(|r| r.get("rule_key").and_then(Value::as_str))
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

impl GateVerdict {
    fn from_evaluation(decision: &PolicyDecisionRow, verdict: &PolicyVerdict) -> Self {
        Self {
            decision_id: decision.decision_id,
            policy_revision: decision.policy_revision.clone(),
            outcome: verdict.outcome,
            requirements: verdict.approval_requirements.clone(),
            fired_rule_keys: fired_rule_keys(&verdict.matched_rules),
        }
    }
}

/// Build the facts a policy rule may test (ADR-0011): `operation`, `amount`,
/// `currency`, `agent_channel`, `agent_profile`, `party_known`,
/// `extraction_confidence`, `period_open`. A fact that cannot be established is
/// left OUT so a rule that needs it evaluates UNKNOWN, which never grants.
pub fn base_facts(intent: &BridgedIntent, origin: Origin, agent_profile: &str) -> Value {
    let mut facts = serde_json::Map::new();
    facts.insert("operation".into(), json!(intent.operation));
    facts.insert("agent_channel".into(), json!(origin.channel_fact()));
    facts.insert("agent_profile".into(), json!(agent_profile));
    if let Some(amount) = &intent.amount {
        if Decimal::from_str_exact(amount).is_ok() {
            facts.insert("amount".into(), json!(amount));
        }
    }
    if let Some(currency) = &intent.currency {
        facts.insert("currency".into(), json!(currency));
    }
    Value::Object(facts)
}

/// Add the period fact: is the period holding the value date OPEN?
async fn with_period_fact(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    intent: &BridgedIntent,
    mut facts: Value,
) -> Value {
    let book_id = intent.book_id;
    let date = intent.accounting_date.to_db_string();
    let read = grounding::resolver::read_tx(registry, ctx, move |tx| {
        Box::pin(async move {
            let row = tx
                .query_one(Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    "SELECT state FROM fiscal_periods \
                     WHERE book_id = $1::uuid AND start_date <= $2::date AND end_date >= $2::date \
                     LIMIT 1",
                    vec![book_id.to_string().into(), date.into()],
                ))
                .await?;
            Ok(row.and_then(|r| r.try_get::<String>("", "state").ok()))
        })
    })
    .await;
    if let Ok((Some(state), _)) = read {
        facts["period_open"] = json!(state == "OPEN");
    }
    facts
}

/// Submit one copilot journal tool payload through the governed chain.
///
/// `tool` is the registry name that dispatched (`submit_journal_entry` or
/// `post_taxed_entry`) — the bound-approval authority check runs under the
/// tool's own required scope. `payload` is the wire journal object
/// (`{description, value_date, lines:[...]}` — `accounting::journal_payload`
/// output, `tax` objects passthrough). `origin` says whether a person already
/// decided this dispatch.
///
/// `execution_id` anchors idempotency: every command in the chain derives
/// its key from it, so a retried dispatch of the same durable execution
/// replays the recorded receipts instead of re-staging. Without an
/// execution (manual invoke) each call mints a fresh anchor — an honest
/// new dispatch.
///
/// Returns `Err` only for infrastructure failures; every refused or failed
/// dispatch returns a typed [`ActGateResult`].
pub async fn submit_journal(
    registry: &DbRegistry,
    ctx: &TenantContext,
    tool: &str,
    payload: &Value,
    execution_id: Option<Uuid>,
    origin: Origin,
) -> Result<ActGateResult, PersistenceError> {
    // Lane probe (tenant-scoped): the activated profile's entity + ACTIVE
    // PRIMARY book must be known before the adapter resolves, because the
    // claim layer requires the resolved context's bound book to equal the
    // claim's bound book (LM-PAR-02).
    let target = db::routing::resolve_target(registry, ctx).await?;
    let lane = db::with_tenant_connection(registry, target, |tx| {
        Box::pin(async move { canonical::scope(tx).await.map_err(PersistenceError::from) })
    })
    .await?;
    let (entity_id, book_id) = match lane {
        LaneScope::Canonical { entity_id, book_id } => (entity_id, book_id),
        LaneScope::Legacy => {
            return Ok(failed(
                "tenant_not_activated:canonical lane absent".to_string(),
                None,
                None,
                None,
            ));
        }
    };
    let Some(book_id) = book_id else {
        return Ok(failed(
            "canonical_book_unresolved:no ACTIVE PRIMARY book".to_string(),
            None,
            None,
            None,
        ));
    };

    // The true copilot channel: MCP-class claims. Principal derives solely
    // from ctx — a non-catalog identity fails closed here.
    let selection = RequestSelection {
        entity_id: Some(entity_id),
        book_id: Some(book_id),
        ..RequestSelection::default()
    };
    let fctx = match authorization::resolve_mcp(registry, ctx, &selection).await {
        Ok(fctx) => fctx,
        Err(e) => {
            return Ok(denied(
                format!("{}:{}", e.code(), e.reason()),
                None,
                None,
                None,
            ))
        }
    };
    if fctx.entity_id() != entity_id {
        return Ok(failed("entity_mismatch".to_string(), None, None, None));
    }

    // Intent material — plan::decode validation happens inside, before any
    // approval is staged (identical rejection the posting handler emits).
    let intent = match grounding::journal_intent_for(registry, &fctx, tool, payload).await {
        Ok(intent) => intent,
        Err(e) => return Ok(failed(format!("intent:{e}"), None, None, None)),
    };

    // No AI path may perform an excluded operation, whatever the policy says.
    if let Some(why) = excluded_reason(&intent.operation) {
        return Ok(denied(
            format!("AI_FORBIDDEN_OPERATION:{why}"),
            None,
            None,
            None,
        ));
    }

    // The dispatch anchor: a durable execution when bound, else a fresh id —
    // command idempotency keys derive from it, so replayed dispatches of the
    // same execution replay receipts instead of re-staging.
    let anchor = execution_id
        .map(|e| e.to_string())
        .unwrap_or_else(|| Uuid::new_v4().to_string());

    // Policy: facts → recorded decision → floor.
    let bound_digest = intent.bound_digest(entity_id);
    let facts = with_period_fact(
        registry,
        &fctx,
        &intent,
        base_facts(&intent, origin, "copilot"),
    )
    .await;
    let input = PolicyInput {
        command_type: intent.operation.clone(),
        contract_version: intent.contract_version as i32,
        book_id: Some(intent.book_id),
        target: None,
        payload_digest: bound_digest.clone(),
        facts,
    };
    let verdict = match workflow_service::evaluate_agent_write(registry, &fctx, input).await {
        Ok((decision, verdict)) => GateVerdict::from_evaluation(&decision, &verdict),
        Err(e) if refusal(e.code()) => {
            return Ok(denied(
                format!("{}:{}", e.code(), e.reason()),
                None,
                None,
                None,
            ))
        }
        Err(e) => {
            return Ok(failed(
                format!("{}:{}", e.code(), e.reason()),
                None,
                None,
                None,
            ))
        }
    };
    let (outcome, floored) = apply_floor(&intent.operation, verdict.outcome);
    let decision_id = verdict.decision_id;

    let mut result = if outcome == PolicyEffect::Deny {
        let keys = verdict.fired_rule_keys.join(",");
        denied(
            format!("policy_denied:{keys}"),
            None,
            Some(bound_digest),
            None,
        )
    } else {
        drive(
            registry, &fctx, &intent, &anchor, origin, &verdict, outcome, floored,
        )
        .await
    };
    result.policy_decision_id = Some(decision_id);
    Ok(result)
}

/// Stage, decide and execute a write the policy did not deny.
#[allow(clippy::too_many_arguments)]
async fn drive(
    registry: &DbRegistry,
    fctx: &ResolvedExecutionContext,
    intent: &BridgedIntent,
    anchor: &str,
    origin: Origin,
    verdict: &GateVerdict,
    outcome: PolicyEffect,
    floored: bool,
) -> ActGateResult {
    let by_policy = outcome == PolicyEffect::Allow && !origin.has_human_decision();
    let approver_spec = if by_policy {
        json!({"kind": "any_member", "quorum": 1, "sod": "none", "decider": "policy"})
    } else if floored {
        json!({"kind": "any_member", "quorum": 1, "sod": "none", "reason": "floor_rule"})
    } else {
        approver_spec_from(verdict.requirements.as_ref())
    };
    let handle = match grounding::propose(
        registry,
        fctx,
        ProposalRequest {
            intent: intent.clone(),
            approver_spec,
            policy_versions: json!({
                "policy_decision_id": verdict.decision_id.to_string(),
                "policy_revision": verdict.policy_revision,
                "outcome": outcome.as_str(),
            }),
            impact_preview: json!({}),
            proposal_ref: Some(format!("copilot:{anchor}")),
            request_nonce: 1,
            ttl_secs: None,
            // A held write must be visible in the review queue; a write that
            // is decided immediately has nothing to queue.
            create_work_item: outcome == PolicyEffect::RequireApproval,
            idempotency_key: format!("copilot-act:{anchor}:request"),
        },
    )
    .await
    {
        Ok(handle) => handle,
        Err(e) if refusal(e.code()) => {
            return denied(format!("{}:{}", e.code(), e.reason()), None, None, None);
        }
        Err(e) => {
            return failed(format!("{}:{}", e.code(), e.reason()), None, None, None);
        }
    };

    // A write that needs a person and has no person's decision waits.
    if outcome == PolicyEffect::RequireApproval && !origin.has_human_decision() {
        return held(
            &handle,
            if floored {
                "held_for_review:floor_rule".to_string()
            } else {
                "held_for_review:policy".to_string()
            },
        );
    }

    // Decide the minted approval: the policy decision for ALLOW, the person
    // for everything else. An expired/stale/insufficient approval lands here
    // as a recorded denial, not a rollback.
    let decide = if by_policy {
        workflow_service::decide_approval_by_policy(
            registry,
            fctx,
            &format!("copilot-act:{anchor}:decide"),
            handle.approval_id,
            verdict.decision_id,
        )
        .await
    } else {
        workflow_service::decide_approval(
            registry,
            fctx,
            &format!("copilot-act:{anchor}:decide"),
            handle.approval_id,
            ApprovalStepDecision::Approve,
            Some("approved by a person".to_string()),
        )
        .await
    };
    let decide = match decide {
        Ok(execution) => execution,
        // The person who clicked is not an eligible approver for this
        // verdict (separation of duties, or a capability they lack): the
        // approval stays open for someone who is.
        Err(e)
            if e.code() == vocab::FORBIDDEN
                && matches!(e.reason(), "self_approval" | "not_an_approver") =>
        {
            return held(&handle, format!("held_for_review:{}", e.reason()));
        }
        Err(e) if refusal(e.code()) => {
            return denied(
                format!("{}:{}", e.code(), e.reason()),
                Some(handle.approval_id),
                Some(handle.bound_digest.clone()),
                None,
            );
        }
        Err(e) => {
            return failed(
                format!("{}:{}", e.code(), e.reason()),
                Some(handle.approval_id),
                Some(handle.bound_digest.clone()),
                None,
            );
        }
    };
    let decide_receipt = match decide {
        Execution::Committed { receipt, .. } | Execution::Replay { receipt, .. } => receipt,
    };
    if decide_receipt.state != ReceiptState::Succeeded {
        return denied(
            format!(
                "{}:{}",
                decide_receipt.error_code.as_deref().unwrap_or("denied"),
                decide_receipt.error_reason.as_deref().unwrap_or("")
            ),
            Some(handle.approval_id),
            Some(handle.bound_digest),
            None,
        );
    }
    let approval_state = decide_receipt
        .result
        .as_ref()
        .and_then(|r| r.get("state"))
        .and_then(|s| s.as_str())
        .unwrap_or("");
    if approval_state != "APPROVED" {
        return failed(
            format!("approval_state:{approval_state}"),
            Some(handle.approval_id),
            Some(handle.bound_digest),
            None,
        );
    }

    // Execute `journal.post` under the bound approval — the handler verifies
    // + consumes the binding inside the same tx; authority is re-checked at
    // the fence, never trusted from staging time.
    let post = match grounding::execute(
        registry,
        fctx,
        handle.approval_id,
        &format!("copilot-act:{anchor}:post"),
        intent,
    )
    .await
    {
        Ok(execution) => execution,
        Err(e) if refusal(e.code()) => {
            return denied(
                format!("{}:{}", e.code(), e.reason()),
                Some(handle.approval_id),
                Some(handle.bound_digest),
                None,
            );
        }
        Err(e) => {
            return failed(
                format!("{}:{}", e.code(), e.reason()),
                Some(handle.approval_id),
                Some(handle.bound_digest),
                None,
            );
        }
    };
    match BridgedOutcome::from_execution(post) {
        BridgedOutcome::Committed { receipt, .. } => committed(
            committed_version(&receipt),
            false,
            &handle,
            Some(receipt.command_id),
        ),
        BridgedOutcome::Replay { receipt, .. } => committed(
            committed_version(&receipt),
            true,
            &handle,
            Some(receipt.command_id),
        ),
        BridgedOutcome::Denied {
            command_id,
            code,
            reason,
        } => denied(
            format!("{code}:{reason}"),
            Some(handle.approval_id),
            Some(handle.bound_digest),
            Some(command_id),
        ),
        BridgedOutcome::Failed {
            command_id,
            code,
            reason,
        } => failed(
            format!("{code}:{reason}"),
            Some(handle.approval_id),
            Some(handle.bound_digest),
            Some(command_id),
        ),
        // Committed but not verifiable in this scope — pending, never a
        // retryable failure (§16.3).
        BridgedOutcome::CommittedUnverified { receipt, .. } => ambiguous(
            Some(grounding::types::PENDING_NOTE.to_string()),
            Some(handle.approval_id),
            Some(handle.bound_digest.clone()),
            Some(receipt.command_id),
        ),
        // `from_execution` cannot produce Unknown; keep the verdict honest
        // anyway — no readable receipt is pending, not failure.
        BridgedOutcome::Unknown => ambiguous(
            Some(grounding::types::PENDING_NOTE.to_string()),
            Some(handle.approval_id),
            Some(handle.bound_digest),
            None,
        ),
    }
}

fn committed_version(receipt: &crate::finance::commands::types::CommandReceipt) -> i32 {
    receipt
        .result
        .as_ref()
        .and_then(|r| r.get("committed_version"))
        .and_then(|v| v.as_i64())
        .unwrap_or(0) as i32
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    // Property 1: ALLOW on a floor operation can never survive the floor,
    // and the floor never relaxes DENY or REQUIRE_APPROVAL.
    // Validates: Requirements 1.6
    proptest! {
        #![proptest_config(ProptestConfig::with_cases(256))]

        #[test]
        fn floor_never_allows_release_or_filing(
            suffix in "[a-z_]{1,12}",
            outcome in prop_oneof![
                Just(PolicyEffect::Allow),
                Just(PolicyEffect::Deny),
                Just(PolicyEffect::RequireApproval)
            ],
        ) {
            for op in [
                "payments.release".to_string(),
                format!("tax.return.{suffix}.mark_filed"),
                format!("tax.return.{suffix}.file"),
            ] {
                prop_assert!(is_floor_operation(&op));
                let (effective, _) = apply_floor(&op, outcome);
                prop_assert_ne!(effective, PolicyEffect::Allow);
                if outcome != PolicyEffect::Allow {
                    prop_assert_eq!(effective, outcome);
                }
            }
        }

        // Property 2: a non-floor operation is never changed by the floor.
        // Validates: Requirements 1.6
        #[test]
        fn floor_leaves_other_operations_alone(
            op in "[a-z]{2,8}\\.[a-z]{2,8}\\.[a-z_]{2,10}",
            outcome in prop_oneof![
                Just(PolicyEffect::Allow),
                Just(PolicyEffect::Deny),
                Just(PolicyEffect::RequireApproval)
            ],
        ) {
            prop_assume!(!is_floor_operation(&op));
            prop_assert_eq!(apply_floor(&op, outcome), (outcome, false));
        }

        // Property 3: every policy, approval-decision and automation
        // operation is excluded; ordinary posting never is.
        // Validates: Requirements 1.7
        #[test]
        fn excluded_operations_cover_self_escalation(tail in "[a-z_]{1,14}") {
            let policy_op = format!("workflow.policy.{tail}");
            let automation_op = format!("agent.automation.{tail}");
            prop_assert!(excluded_reason(&policy_op).is_some());
            prop_assert!(excluded_reason(&automation_op).is_some());
        }
    }

    #[test]
    fn decide_and_posting_exclusions() {
        assert!(excluded_reason("workflow.approval.decide").is_some());
        assert!(excluded_reason("journal.post").is_none());
        assert!(excluded_reason("workflow.approval.request").is_none());
    }

    #[test]
    fn approver_spec_defaults_to_any_member_without_requirements() {
        let spec = approver_spec_from(None);
        assert_eq!(spec["kind"], "any_member");
        assert_eq!(spec["quorum"], 1);
        assert_eq!(spec["sod"], "none");
    }

    #[test]
    fn approver_spec_converts_merged_requirements() {
        let merged = json!({
            "quorum": 2,
            "membership_ids": [],
            "capabilities": ["bill:approve"],
            "any_member": false,
            "sod": "requester_neq_approver",
        });
        let spec = approver_spec_from(Some(&merged));
        assert_eq!(spec["kind"], "capability");
        assert_eq!(spec["capability"], "bill:approve");
        assert_eq!(spec["quorum"], 2);
        assert_eq!(spec["sod"], "requester_neq_approver");

        let named =
            json!({"quorum": 1, "membership_ids": ["m1"], "capabilities": [], "sod": "none"});
        assert_eq!(approver_spec_from(Some(&named))["kind"], "memberships");

        let unverifiable = json!({"kind": "any_member", "quorum": 1, "sod": "requester_neq_approver", "reason": "unverifiable_input"});
        assert_eq!(approver_spec_from(Some(&unverifiable)), unverifiable);
    }

    #[test]
    fn fired_rule_keys_lists_only_fired_rules() {
        let matched = json!([
            {"rule_key": "closed-period", "verdict": "fired", "effect": "DENY"},
            {"rule_key": "cap", "verdict": "unmatched", "effect": "ALLOW"},
            {"rule_key": "conf", "verdict": "unknown", "effect": "ALLOW"},
        ]);
        assert_eq!(fired_rule_keys(&matched), vec!["closed-period".to_string()]);
        assert!(fired_rule_keys(&Value::Null).is_empty());
    }

    #[test]
    fn origin_channel_facts_are_stable() {
        assert_eq!(Origin::Human.channel_fact(), "CHAT");
        assert_eq!(Origin::Rest.channel_fact(), "REST");
        assert_eq!(Origin::Mcp.channel_fact(), "MCP");
        assert_eq!(Origin::Trigger.channel_fact(), "TRIGGER");
        assert!(Origin::Human.has_human_decision());
        assert!(!Origin::Rest.has_human_decision());
    }
}
