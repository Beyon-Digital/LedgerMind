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
use crate::finance::clock;
use crate::finance::commands::types::ReceiptState;
use crate::finance::commands::uow;
use crate::finance::commands::uow::Execution;
use crate::finance::context::error as vocab;
use crate::finance::copilot::grounding::{
    self, BridgedIntent, BridgedOutcome, ProposalHandle, ProposalRequest,
};
use crate::finance::copilot::reach::gate as reach_gate;
use crate::finance::copilot::reach::stage::{
    bound_digest as staged_digest, check_amount, facts_hash,
};
use crate::finance::copilot::reach::{ReachBinding, Review, StagedWrite, ToolFacts};
use crate::finance::copilot::readable;
use crate::finance::workflow::service as workflow_service;
use crate::finance::workflow::types::{
    ApprovalStepDecision, NewApproval, PolicyDecisionRow, PolicyEffect, PolicyInput, PolicyVerdict,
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
    /// A triggered or scheduled run at stage time: the write is being
    /// evaluated against policy and no person has decided yet.
    Trigger,
    /// A person approved a write a triggered run staged. Their click is the
    /// human decision, exactly as for chat, recorded on the TRIGGER channel so
    /// policy rules and the audit trail still see where it came from.
    TriggerApproved,
}

impl Origin {
    /// The `agent_channel` policy fact.
    pub fn channel_fact(self) -> &'static str {
        match self {
            Origin::Human => "CHAT",
            Origin::Rest => "REST",
            Origin::Mcp => "MCP",
            Origin::Trigger | Origin::TriggerApproved => "TRIGGER",
        }
    }

    /// A person's decision was already captured for this dispatch.
    pub fn has_human_decision(self) -> bool {
        matches!(self, Origin::Human | Origin::TriggerApproved)
    }
}

/// Which operations a row of [`EXCLUDED_IN_WORDS`] covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Covers {
    /// This one operation.
    Exactly(&'static str),
    /// Every operation whose name starts with this.
    Prefix(&'static str),
}

impl Covers {
    fn includes(self, operation: &str) -> bool {
        match self {
            Covers::Exactly(name) => operation == name,
            Covers::Prefix(prefix) => operation.starts_with(prefix),
        }
    }
}

/// One kind of operation an AI-originated call may never perform.
#[derive(Debug, Clone, Copy)]
pub struct Excluded {
    pub covers: Covers,
    /// Why the gate refuses it (a reason class for the gate's own answer).
    pub reason: &'static str,
    /// What the AI can never do, as the Autonomy screen says it to a person.
    pub in_words: &'static str,
}

/// Everything an AI-originated call may never do, whatever any policy set says
/// (ADR-0011 section 5: no self-escalation). The one list: [`excluded_reason`]
/// reads it, and the autonomy read shows each `in_words` sentence, so what the
/// gate refuses and what a person is told it refuses cannot drift. Order is the
/// order rows are tried.
pub const EXCLUDED_IN_WORDS: &[Excluded] = &[
    Excluded {
        covers: Covers::Prefix("workflow.policy."),
        reason: "policy sets and autonomy settings need a person",
        in_words: "Change these autonomy settings or any other policy",
    },
    Excluded {
        covers: Covers::Exactly("workflow.approval.decide"),
        reason: "an approval can only be decided by a person or by a policy decision",
        in_words: "Approve or reject something that is waiting for a person",
    },
    Excluded {
        covers: Covers::Prefix("agent.automation."),
        reason: "registering or activating an automation needs a person",
        in_words: "Set up, turn on or change an automation",
    },
    Excluded {
        covers: Covers::Exactly("agent.memory.forget"),
        reason: "forgetting memory needs a person",
        in_words: "Forget what has been saved to memory",
    },
    Excluded {
        covers: Covers::Prefix("evidence.inbound."),
        reason: "email-in senders and addresses are set by a person",
        in_words: "Change who may email documents in, or the address they are sent to",
    },
    Excluded {
        covers: Covers::Prefix("agent.activity."),
        reason: "reviewing or undoing AI work needs a person",
        in_words: "Undo its own work, or mark it as reviewed",
    },
    Excluded {
        covers: Covers::Prefix("agent.suggestion."),
        reason: "deciding an AI suggestion needs a person",
        in_words: "Accept or pass on its own suggestions",
    },
    Excluded {
        covers: Covers::Exactly("journal.reverse"),
        reason: "reversing a journal is a person's undo",
        in_words: "Reverse a journal",
    },
    Excluded {
        covers: Covers::Prefix("workflow.inbox."),
        reason: "what a person has seen is that person's own",
        in_words: "Mark your notifications as seen",
    },
    Excluded {
        covers: Covers::Prefix("commercial.sender_profile."),
        reason: "the business details and bank account customers see are set by a person",
        in_words: "Change the business details or bank account printed on your documents",
    },
    Excluded {
        covers: Covers::Prefix("receivables.dunning."),
        reason: "automatic payment reminders are set up and turned on by a person",
        in_words: "Set up, turn on or run automatic payment reminders",
    },
    Excluded {
        covers: Covers::Prefix("commercial.party.email_preference."),
        reason: "whether a customer wants email is recorded by a person or the customer",
        in_words: "Change whether a customer receives email",
    },
    Excluded {
        covers: Covers::Exactly("payments.run.download"),
        reason: "a payment file holds full account numbers; a person downloads it",
        in_words: "Download a payment file",
    },
    Excluded {
        covers: Covers::Exactly("payments.run.mark_returned"),
        reason: "saying that the bank returned a payment needs a person",
        in_words: "Say that the bank did not make a payment",
    },
    Excluded {
        covers: Covers::Exactly("banking.account.store_details"),
        reason: "bank account numbers are entered by a person",
        in_words: "Enter or change your own bank account numbers",
    },
    Excluded {
        covers: Covers::Prefix("payroll."),
        reason: "what people are paid is kept from the assistant",
        in_words: "See or change anything in payroll",
    },
];

/// Operations an AI-originated call may never perform, whatever any policy set
/// says (ADR-0011 §5: no self-escalation). A person is required.
pub fn excluded_reason(operation: &str) -> Option<&'static str> {
    EXCLUDED_IN_WORDS
        .iter()
        .find(|row| row.covers.includes(operation))
        .map(|row| row.reason)
}

/// One operation of each kind [`is_floor_operation`] names, for the sentences
/// that say what always needs a person.
pub const FLOOR_EXAMPLES: &[&str] = &["payments.release", "tax.return.gst.mark_filed"];

/// Operations whose outcome can never be ALLOW (ADR-0011 floor rules):
/// releasing a payment (one at a time, or by exporting a payment file) and
/// marking a tax return as filed.
pub fn is_floor_operation(operation: &str) -> bool {
    matches!(operation, "payments.release" | "payments.run.export")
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
#[derive(Debug, Clone)]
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
    /// Business ids the committed command produced (`{kind, id}` rows from its
    /// receipt), e.g. the draft's header id.
    pub business_ids: Vec<Value>,
    /// The committed receipt's recorded result, for per-tool summaries.
    pub result_summary: Option<Value>,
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

    /// A copy for callers that fold the result into the perimeter's gate shape.
    pub fn clone_for_gate(&self) -> Self {
        self.clone()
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
            business_ids: Vec::new(),
            result_summary: None,
        }
    }

    /// Attach what a committed (or replayed) receipt recorded.
    fn with_receipt(mut self, receipt: &crate::finance::commands::types::CommandReceipt) -> Self {
        self.business_ids = receipt.business_ids.as_array().cloned().unwrap_or_default();
        self.result_summary = receipt.result.clone();
        self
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
}

/// The error a policy refusal carries. It names no rule: the error reaches the
/// tool result a model reads, and the rule stays with the recorded decision
/// (`policy_decision_id`) for people.
const POLICY_DENIED: &str = "policy_denied";

/// Why the gate revokes an approval whose staged command did not commit. The
/// activity log reads it to tell a failed write from a withdrawn request.
pub const NOT_COMMITTED_REASON: &str = "the write did not commit";

impl GateVerdict {
    fn from_evaluation(decision: &PolicyDecisionRow, verdict: &PolicyVerdict) -> Self {
        Self {
            decision_id: decision.decision_id,
            policy_revision: decision.policy_revision.clone(),
            outcome: verdict.outcome,
            requirements: verdict.approval_requirements.clone(),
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
                     WHERE book_id = $1::uuid AND start_date <= $2::date AND end_date > $2::date \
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

/// Resolve the copilot lane for `ctx`: the activated profile's entity and ACTIVE
/// PRIMARY book, then the true copilot channel (MCP-class claims). The outer
/// error is infrastructure; the inner error is a typed refusal or failure.
pub async fn resolve_lane(
    registry: &DbRegistry,
    ctx: &TenantContext,
) -> Result<Result<ResolvedExecutionContext, ActGateResult>, PersistenceError> {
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
            return Ok(Err(failed(
                "tenant_not_activated:canonical lane absent".to_string(),
                None,
                None,
                None,
            )));
        }
    };
    let Some(book_id) = book_id else {
        return Ok(Err(failed(
            "canonical_book_unresolved:no ACTIVE PRIMARY book".to_string(),
            None,
            None,
            None,
        )));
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
            return Ok(Err(denied(
                format!("{}:{}", e.code(), e.reason()),
                None,
                None,
                None,
            )))
        }
    };
    if fctx.entity_id() != entity_id {
        return Ok(Err(failed("entity_mismatch".to_string(), None, None, None)));
    }
    Ok(Ok(fctx))
}

/// The dispatch anchor: a durable execution when bound, else a fresh id.
fn anchor_for(execution_id: Option<Uuid>) -> String {
    execution_id
        .map(|e| e.to_string())
        .unwrap_or_else(|| Uuid::new_v4().to_string())
}

/// Which request for one approval this is; not a secret. A durable execution
/// gets a number derived from its anchor so a second identical write in a later
/// execution is a fresh approval rather than a collision with a consumed one; an
/// ad-hoc call keeps 1 so repeated identical held requests dedupe onto one
/// review item.
fn request_nonce(anchor: &str, durable: bool) -> i64 {
    if !durable {
        return 1;
    }
    let hex = crate::finance::workflow::digest::content_digest(&json!(anchor));
    let n = u64::from_str_radix(&hex[..15], 16).unwrap_or(1);
    // Kept inside the JavaScript safe-integer range so the value survives JSON.
    ((n % ((1u64 << 53) - 2)) + 1) as i64
}

/// Receipt-first replay: when this durable dispatch already recorded an
/// outcome, answer from it WITHOUT re-evaluating facts or policy. A retried
/// dispatch must never be judged against a world that has since changed.
///
/// A recorded receipt answers only for the SAME write by the SAME actor: the
/// approval request recorded for this anchor must have bound `expected_digest`
/// (a reused execution id with a different payload is an idempotency conflict,
/// never a success), the receipt must belong to the caller's principal, and a
/// lookup failure fails closed instead of falling through to a fresh chain.
async fn replay_from_receipt(
    registry: &DbRegistry,
    fctx: &ResolvedExecutionContext,
    operation: &str,
    anchor: &str,
    expected_digest: &str,
) -> Option<ActGateResult> {
    let found = match uow::peek_receipt(
        registry,
        fctx,
        operation,
        &format!("copilot-act:{anchor}:post"),
    )
    .await
    {
        Ok(found) => found?,
        Err(_) => {
            return Some(failed(
                "receipt_lookup_unavailable".to_string(),
                None,
                None,
                None,
            ))
        }
    };
    let receipt = found.receipt;
    if receipt.principal_id != fctx.principal().id() {
        return Some(denied(
            format!("{}:cross_actor_receipt", vocab::FORBIDDEN),
            None,
            None,
            Some(receipt.command_id),
        ));
    }
    // Bind the replay to the write that was approved for this anchor.
    let recorded_digest = match uow::peek_receipt(
        registry,
        fctx,
        crate::finance::workflow::service::OP_APPROVAL_REQUEST,
        &format!("copilot-act:{anchor}:request"),
    )
    .await
    {
        Ok(Some(req)) => req
            .receipt
            .result
            .as_ref()
            .and_then(|r| r.get("bound_digest"))
            .and_then(Value::as_str)
            .map(str::to_string),
        _ => None,
    };
    if recorded_digest.as_deref() != Some(expected_digest) {
        return Some(failed(
            format!(
                "{}:execution_reused_with_different_payload",
                vocab::IDEMPOTENCY_CONFLICT
            ),
            None,
            None,
            Some(receipt.command_id),
        ));
    }
    Some(match receipt.state {
        ReceiptState::Succeeded => ActGateResult {
            aggregate_version: committed_version(&receipt),
            deduplicated: true,
            command_id: Some(receipt.command_id),
            ..ActGateResult::bare(ActVerdict::Committed)
        }
        .with_receipt(&receipt),
        ReceiptState::Denied => denied(
            format!(
                "{}:{}",
                receipt.error_code.clone().unwrap_or_default(),
                receipt.error_reason.clone().unwrap_or_default()
            ),
            None,
            None,
            Some(receipt.command_id),
        ),
        ReceiptState::Failed => failed(
            format!(
                "{}:{}",
                receipt.error_code.clone().unwrap_or_default(),
                receipt.error_reason.clone().unwrap_or_default()
            ),
            None,
            None,
            Some(receipt.command_id),
        ),
        _ => ambiguous(
            Some(grounding::types::PENDING_NOTE.to_string()),
            None,
            None,
            Some(receipt.command_id),
        ),
    })
}

/// What a journal dispatch under one execution identity left behind, read from
/// its `journal.post` receipt (the only record that a journal was written).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PostRecord {
    /// A journal was posted under this identity.
    Posted,
    /// The post was recorded but is neither a success nor a refusal (received or
    /// ambiguous): it may have landed, so only a replay under the same identity
    /// can settle it.
    Unsettled,
    /// Nothing was posted and nothing can be: no post was recorded (the write was
    /// held, refused or failed before it), or the recorded post was denied or
    /// failed. The identity's recorded outcome is spent.
    NotPosted,
}

/// What a durable journal dispatch posted, whoever ran it and however its caller
/// saw it end. A caller that retries under a fresh identity after a refusal asks
/// this first, so it never posts again beside a journal that landed on a run it
/// did not see finish.
pub async fn journal_post_record(
    registry: &DbRegistry,
    ctx: &TenantContext,
    execution_id: Uuid,
) -> Result<PostRecord, PersistenceError> {
    let fctx = match resolve_lane(registry, ctx).await? {
        Ok(fctx) => fctx,
        Err(_) => return Ok(PostRecord::NotPosted),
    };
    let found = uow::peek_receipt(
        registry,
        &fctx,
        crate::finance::copilot::grounding::JOURNAL_OPERATION,
        &format!("copilot-act:{}:post", anchor_for(Some(execution_id))),
    )
    .await
    .map_err(|e| PersistenceError::Storage(format!("{}:{}", e.code(), e.reason())))?;
    Ok(match found.map(|f| f.receipt.state) {
        Some(ReceiptState::Succeeded) => PostRecord::Posted,
        Some(ReceiptState::Received | ReceiptState::Ambiguous) => PostRecord::Unsettled,
        Some(ReceiptState::Denied | ReceiptState::Failed) | None => PostRecord::NotPosted,
    })
}

/// Withdraw the approval a journal dispatch left waiting when its caller was not
/// an eligible approver, so a person who is can run the write afresh instead of
/// meeting a second, reject-only copy of it. Done as the person who asked, who
/// may always revoke their own request; best effort, like every other revoke in
/// this gate, because the approval expires on its own if this fails.
pub async fn withdraw_held(
    registry: &DbRegistry,
    ctx: &TenantContext,
    execution_id: Uuid,
    approval_id: Uuid,
) -> Result<(), PersistenceError> {
    let Ok(fctx) = resolve_lane(registry, ctx).await? else {
        return Ok(());
    };
    let _ = workflow_service::revoke_approval(
        registry,
        &fctx,
        &format!("copilot-act:{}:withdraw", anchor_for(Some(execution_id))),
        approval_id,
        Some("the write was not run; another person can accept it".to_string()),
    )
    .await;
    Ok(())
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
    let fctx = match resolve_lane(registry, ctx).await? {
        Ok(fctx) => fctx,
        Err(refused) => return Ok(refused),
    };
    let entity_id = fctx.entity_id();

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
    let anchor = anchor_for(execution_id);

    let bound_digest = intent.bound_digest(entity_id);

    // Receipt-first: a retried durable dispatch of the SAME write answers from
    // what it recorded, never from a re-evaluated world.
    if execution_id.is_some() {
        if let Some(replayed) = replay_from_receipt(
            registry,
            &fctx,
            crate::finance::copilot::grounding::JOURNAL_OPERATION,
            &anchor,
            &bound_digest,
        )
        .await
        {
            return Ok(replayed);
        }
    }

    // Policy: facts → recorded decision → floor.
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
        denied(POLICY_DENIED.to_string(), None, Some(bound_digest), None)
    } else {
        drive(
            registry,
            &fctx,
            &Bound::Journal(&intent),
            &anchor,
            request_nonce(&anchor, execution_id.is_some()),
            origin,
            &verdict,
            outcome,
            floored,
        )
        .await
    };
    result.policy_decision_id = Some(decision_id);
    Ok(result)
}

/// The facts a policy rule sees for a staged command: the tool's declared extra
/// facts first, then the base facts, which always win (a tool can never
/// overwrite `operation`, `agent_channel`, `agent_profile`, `amount` or
/// `currency`).
pub fn command_facts(op: &str, origin: Origin, profile_id: &str, tool_facts: &ToolFacts) -> Value {
    let mut facts = tool_facts.extra.clone();
    facts.insert("operation".into(), json!(op));
    facts.insert("agent_channel".into(), json!(origin.channel_fact()));
    facts.insert("agent_profile".into(), json!(profile_id));
    facts.remove("amount");
    facts.remove("currency");
    if let Some(amount) = &tool_facts.amount {
        if Decimal::from_str_exact(amount).is_ok() {
            facts.insert("amount".into(), json!(amount));
        }
    }
    if let Some(currency) = &tool_facts.currency {
        facts.insert("currency".into(), json!(currency));
    }
    Value::Object(facts)
}

/// Replay a durable dispatch's recorded outcome, if one exists (receipt-first,
/// for callers that must not re-stage against a world the write already
/// changed). `Ok(None)` = nothing recorded for this execution and digest.
pub async fn replay_for(
    registry: &DbRegistry,
    ctx: &TenantContext,
    operation: &str,
    execution_id: Uuid,
    expected_digest: &str,
) -> Result<Option<ActGateResult>, PersistenceError> {
    let fctx = match resolve_lane(registry, ctx).await? {
        Ok(fctx) => fctx,
        Err(_) => return Ok(None),
    };
    Ok(replay_from_receipt(
        registry,
        &fctx,
        operation,
        &anchor_for(Some(execution_id)),
        expected_digest,
    )
    .await)
}

/// What the workspace policy would say to this staged write now, before anyone
/// decides: the recorded evaluation with the floors [`submit_command`] applies.
/// `None` when it cannot be evaluated; the full chain re-judges at execution
/// and fails closed.
pub async fn staged_write_outcome(
    registry: &DbRegistry,
    ctx: &TenantContext,
    staged: &StagedWrite,
    binding: &ReachBinding,
    origin: Origin,
) -> Result<Option<PolicyEffect>, PersistenceError> {
    let fctx = match resolve_lane(registry, ctx).await? {
        Ok(fctx) => fctx,
        Err(_) => return Ok(None),
    };
    let input = PolicyInput {
        command_type: staged.op().to_string(),
        contract_version: staged.contract_version() as i32,
        book_id: fctx.book_id(),
        target: None,
        payload_digest: staged.bound_digest().to_string(),
        facts: command_facts(staged.op(), origin, binding.profile_id, staged.facts()),
    };
    let Ok((_, verdict)) = workflow_service::evaluate_agent_write(registry, &fctx, input).await
    else {
        return Ok(None);
    };
    let (outcome, _) = apply_floor(staged.op(), verdict.outcome);
    Ok(Some(match (staged.tool().review(), outcome) {
        (Review::Always, PolicyEffect::Allow) => PolicyEffect::RequireApproval,
        (_, outcome) => outcome,
    }))
}

/// Would the workspace policy refuse this staged write? An evaluation that
/// cannot be made never blocks staging.
pub async fn staged_write_denied(
    registry: &DbRegistry,
    ctx: &TenantContext,
    staged: &StagedWrite,
    binding: &ReachBinding,
    origin: Origin,
) -> Result<bool, PersistenceError> {
    let outcome = staged_write_outcome(registry, ctx, staged, binding, origin).await?;
    Ok(outcome == Some(PolicyEffect::Deny))
}

/// Submit one staged command through the governed chain (spec section 6).
///
/// The staged write is sealed (only `reach::stage` builds one) and everything
/// that matters is re-derived here from the tool and the staged payload, never
/// from the caller: the operation must still be OFFERED in the decision table,
/// the payload must still equal its own normalisation, the digest and the facts
/// must still match what was staged, and the policy decision is recorded
/// against that digest. A mismatch is `preview_stale`: a click authorises
/// exactly what the person saw or nothing.
///
/// Chain: lane -> receipt-first replay -> offered + gate check -> staleness
/// checks -> facts -> recorded policy decision -> floor and review floor ->
/// DENY | held | decided approval -> execute under an `ActGrant`.
pub async fn submit_command(
    registry: &DbRegistry,
    ctx: &TenantContext,
    staged: &StagedWrite,
    binding: &ReachBinding,
    execution_id: Option<Uuid>,
    origin: Origin,
) -> Result<ActGateResult, PersistenceError> {
    let fctx = match resolve_lane(registry, ctx).await? {
        Ok(fctx) => fctx,
        Err(refused) => return Ok(refused),
    };
    let tool = staged.tool();
    let op = staged.op();
    let anchor = anchor_for(execution_id);

    // Receipt-first: a retried durable dispatch answers from what it recorded,
    // not from a world that may have changed since.
    if execution_id.is_some() {
        if let Some(replayed) =
            replay_from_receipt(registry, &fctx, op, &anchor, staged.bound_digest()).await
        {
            return Ok(replayed);
        }
    }

    // Only a decision-table OFFER may run, and the gate's own exclusions apply
    // on top of the table.
    if let Some(why) = reach_gate::offered_reason(op) {
        return Ok(denied(
            format!("AI_FORBIDDEN_OPERATION:{why}"),
            None,
            None,
            None,
        ));
    }
    if let Err(e) = reach_gate::check(binding, tool) {
        return Ok(denied(
            format!("AI_FORBIDDEN_OPERATION:{e}"),
            None,
            None,
            None,
        ));
    }
    for cap in tool.caps_all() {
        if !fctx.has_capability(cap) {
            return Ok(denied(
                format!("{}:capability:{cap}", vocab::FORBIDDEN),
                None,
                None,
                None,
            ));
        }
    }

    // Staleness: the payload is canonical, the digest is the one staged, and the
    // facts the person saw are the facts that hold now.
    match tool.normalise(staged.payload()) {
        Ok(again) if &again == staged.payload() => {}
        _ => {
            return Ok(failed(
                "preview_stale:payload_not_canonical".to_string(),
                None,
                None,
                None,
            ))
        }
    }
    let digest = staged_digest(
        &fctx.entity_id(),
        fctx.book_id().as_ref(),
        op,
        staged.contract_version(),
        staged.payload(),
    );
    if digest != staged.bound_digest() {
        return Ok(failed(
            "preview_stale:digest_changed".to_string(),
            None,
            None,
            None,
        ));
    }
    let fresh = match tool.facts(registry, &fctx, staged.payload()).await {
        Ok(facts) => facts,
        Err(e) => return Ok(failed(format!("facts:{e}"), None, None, None)),
    };
    if facts_hash(&fresh) != staged.facts_hash() {
        return Ok(failed(
            "preview_stale:facts_changed".to_string(),
            None,
            None,
            None,
        ));
    }
    // Never judge an amount-bearing write without its amount: a dropped fact
    // would defeat every amount cap.
    if let Err(e) = check_amount(tool, &fresh) {
        return Ok(failed(format!("facts:{e}"), None, None, None));
    }
    // A write bound to a resource version must be able to observe that version
    // inside its own transaction, or a material change slips through.
    if fresh.source.as_ref().and_then(|s| s.version).is_some()
        && tool.observe(staged.payload()).is_none()
    {
        return Ok(denied(
            "AI_FORBIDDEN_OPERATION:the tool does not observe the bound resource version"
                .to_string(),
            None,
            None,
            None,
        ));
    }

    // Policy: facts -> recorded decision -> floors.
    let input = PolicyInput {
        command_type: op.to_string(),
        contract_version: staged.contract_version() as i32,
        book_id: fctx.book_id(),
        target: None,
        payload_digest: staged.bound_digest().to_string(),
        facts: command_facts(op, origin, binding.profile_id, &fresh),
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
    let (mut outcome, mut floored) = apply_floor(op, verdict.outcome);
    if tool.review() == Review::Always && outcome == PolicyEffect::Allow {
        outcome = PolicyEffect::RequireApproval;
        floored = true;
    }
    let decision_id = verdict.decision_id;

    let mut result = if outcome == PolicyEffect::Deny {
        denied(
            POLICY_DENIED.to_string(),
            None,
            Some(staged.bound_digest().to_string()),
            None,
        )
    } else {
        drive(
            registry,
            &fctx,
            &Bound::Command(staged),
            &anchor,
            request_nonce(&anchor, execution_id.is_some()),
            origin,
            &verdict,
            outcome,
            floored,
        )
        .await
    };
    result.policy_decision_id = Some(decision_id);
    Ok(result)
}

/// What the gate is driving: a journal intent (the original path, through the
/// grounding bridge) or a staged command (through the generic grant).
enum Bound<'a> {
    Journal(&'a BridgedIntent),
    Command(&'a StagedWrite),
}

/// The readable change (v2) a journal approval carries, built from the bridged
/// intent and the books. A failure is infrastructure or an unreadable payload
/// and stops the write: a journal is never proposed without its preview.
/// `dated` is false only for a description of a journal that has no date yet.
async fn journal_preview(
    registry: &DbRegistry,
    fctx: &ResolvedExecutionContext,
    intent: &BridgedIntent,
    dated: bool,
) -> Result<Value, String> {
    let book_id = intent.book_id;
    let date = intent.accounting_date.to_db_string();
    let numbers = readable::touched_accounts(&intent.payload);
    let (mut facts, _) = grounding::resolver::read_tx(registry, fctx, move |tx| {
        Box::pin(async move { readable::journal_facts(tx, book_id, &date, &numbers).await })
    })
    .await
    .map_err(|e| format!("preview_unavailable:{}", e.reason()))?;
    let mut payload = intent.payload.clone();
    if !dated {
        // The stand-in date is never shown: no date and no period.
        facts.period_name = None;
        if let Some(fields) = payload.as_object_mut() {
            fields.remove("accounting_date");
        }
    }
    readable::journal(
        &payload,
        intent.currency.as_deref().unwrap_or_default(),
        &facts,
    )
    .map(|change| change.to_value())
    .map_err(|e| format!("preview_unreadable:{e}"))
}

/// What a person reads about a journal a chat or run has proposed, built before
/// anything is submitted so every client can show it. It only describes: nothing
/// is judged, recorded or staged, and approving still sends the parked
/// arguments through [`submit_journal`], which judges them then. `None` when the
/// caller may not read the books or the journal cannot be read faithfully.
pub async fn proposal_preview(
    registry: &DbRegistry,
    ctx: &TenantContext,
    tool: &str,
    payload: &Value,
) -> Option<Value> {
    if !ctx.scopes.iter().any(|scope| scope == "ledger:read") {
        return None;
    }
    let fctx = resolve_lane(registry, ctx).await.ok()?.ok()?;
    // A journal with no date cannot post, but a person still has to be able to
    // read it: it is checked as of today and described as undated.
    let dated = payload
        .get("value_date")
        .and_then(Value::as_str)
        .is_some_and(|date| !date.trim().is_empty());
    let mut payload = payload.clone();
    if !dated {
        let today = clock::today_of(registry, &fctx).await.ok()?;
        payload["value_date"] = json!(today.to_string());
    }
    let intent = grounding::journal_intent_for(registry, &fctx, tool, &payload)
        .await
        .ok()?;
    journal_preview(registry, &fctx, &intent, dated).await.ok()
}

/// Request the bound approval for a staged command. Mirrors
/// `grounding::propose` for commands: the approval binds the staged digest, the
/// bound resource version and the readable preview, with a short TTL because the
/// approval is created and decided in the same call.
#[allow(clippy::too_many_arguments)]
async fn propose_command(
    registry: &DbRegistry,
    fctx: &ResolvedExecutionContext,
    staged: &StagedWrite,
    approver_spec: Value,
    policy_versions: Value,
    proposal_ref: String,
    request_number: i64,
    create_work_item: bool,
    ttl_secs: Option<i64>,
    idempotency_key: String,
) -> Result<ProposalHandle, crate::finance::commands::error::CommandError> {
    use crate::finance::commands::error::CommandError;
    let facts = staged.facts();
    let execution = workflow_service::request_approval(
        registry,
        fctx,
        &idempotency_key,
        NewApproval {
            operation: staged.op().to_string(),
            contract_version: staged.contract_version() as i32,
            bound_digest: staged.bound_digest().to_string(),
            source_kind: facts.source.as_ref().map(|s| s.kind.clone()),
            source_id: facts.source.as_ref().map(|s| s.id.clone()),
            source_version: facts.source.as_ref().and_then(|s| s.version),
            amount: facts.amount.clone(),
            currency: facts.currency.clone(),
            beneficiary_id: None,
            beneficiary_revision: None,
            policy_versions,
            approver_spec,
            ttl_secs,
            impact_preview: staged.approval_view().clone(),
            proposal_ref: Some(proposal_ref),
            request_nonce: request_number,
            create_work_item,
            book_id: fctx.book_id(),
        },
    )
    .await?;
    let receipt = match execution {
        Execution::Committed { receipt, .. } | Execution::Replay { receipt, .. } => receipt,
    };
    if receipt.state != ReceiptState::Succeeded {
        // An identical approval already in a terminal state is a refusal, not an
        // infrastructure failure.
        if receipt.error_code.as_deref() == Some(vocab::IDEMPOTENCY_CONFLICT) {
            return Err(CommandError::new(
                vocab::APPROVAL_STALE,
                "approval_terminal",
                "request the write again",
            ));
        }
        return Err(CommandError::new(
            vocab::FEATURE_UNAVAILABLE,
            format!(
                "approval_request_not_succeeded:{}:{}",
                receipt.error_code.clone().unwrap_or_default(),
                receipt.error_reason.clone().unwrap_or_default()
            ),
            "inspect the recorded denial on the approval request",
        ));
    }
    let result = receipt.result.clone().unwrap_or_else(|| json!({}));
    let uuid_of = |key: &str| {
        result
            .get(key)
            .and_then(Value::as_str)
            .and_then(|s| Uuid::parse_str(s).ok())
    };
    let approval_id =
        uuid_of("approval_id").ok_or_else(|| CommandError::retryable("approval_result_missing"))?;
    Ok(ProposalHandle {
        approval_id,
        work_item_id: uuid_of("work_item_id"),
        evidence_id: uuid_of("evidence_id"),
        bound_digest: staged.bound_digest().to_string(),
        deduplicated: result
            .get("deduplicated")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        receipt,
    })
}

/// The grant's authority check: verify the bound approval against the staged
/// digest (and the bound resource's current version, read in the same
/// transaction) and consume it. Anything the approval does not cover is a
/// recorded denial.
struct ApprovalGrant {
    approval_id: Uuid,
    bound_digest: String,
    observe: Option<ObserveFn>,
}

/// Reads the bound resource's current version inside the write's transaction.
pub type ObserveFn = std::sync::Arc<
    dyn for<'c> Fn(
            &'c sea_orm::DatabaseTransaction,
        ) -> std::pin::Pin<
            Box<
                dyn std::future::Future<
                        Output = Result<
                            crate::finance::workflow::types::ObservedFacts,
                            crate::finance::commands::error::CommandError,
                        >,
                    > + Send
                    + 'c,
            >,
        > + Send
        + Sync,
>;

impl uow::GrantCheck for ApprovalGrant {
    fn check<'a>(
        &'a self,
        tx: &'a sea_orm::DatabaseTransaction,
        inv: &'a uow::Invocation,
    ) -> std::pin::Pin<
        Box<
            dyn std::future::Future<
                    Output = Result<
                        Option<crate::finance::commands::types::HandlerOutcome>,
                        crate::finance::commands::error::CommandError,
                    >,
                > + Send
                + 'a,
        >,
    > {
        Box::pin(async move {
            use crate::finance::commands::error::CommandError;
            use crate::finance::commands::types::OutcomeKind;
            use crate::finance::workflow::approval;
            let observed = match &self.observe {
                Some(observe) => observe(tx).await?,
                None => Default::default(),
            };
            let row = match approval::verify_binding(
                tx,
                &inv.context,
                inv,
                &self.approval_id,
                &self.bound_digest,
                &observed,
            )
            .await
            {
                Ok(row) => row,
                Err(err) if refusal(err.code()) => {
                    return Ok(Some(uow::recorded(
                        OutcomeKind::Denied,
                        err.code(),
                        err.reason(),
                        json!({
                            "approval_id": self.approval_id.to_string(),
                            "approval_reason": err.reason(),
                        }),
                    )));
                }
                Err(err) => return Err(CommandError::from(err)),
            };
            // A bound resource version that was never observed cannot be checked:
            // fail closed rather than let a material change through.
            if row.source_version.is_some() && observed.source_version.is_none() {
                return Ok(Some(uow::recorded(
                    OutcomeKind::Denied,
                    vocab::APPROVAL_STALE,
                    "source_version_unobserved",
                    json!({"approval_id": self.approval_id.to_string()}),
                )));
            }
            approval::consume_binding(tx, &inv.context, inv, &row)
                .await
                .map_err(CommandError::from)?;
            Ok(None)
        })
    }
}

/// Run a staged command under its bound approval. The grant wraps the domain
/// handler inside `uow::execute`: the approval is verified against the staged
/// digest and consumed in the same transaction as the write, and any other
/// command the service tries to run under the grant is a recorded denial.
async fn execute_command(
    registry: &DbRegistry,
    fctx: &ResolvedExecutionContext,
    staged: &StagedWrite,
    approval_id: Uuid,
    idempotency_key: &str,
) -> Result<Execution, crate::finance::commands::error::CommandError> {
    let tool = staged.tool();
    let grant = uow::ActGrant::new(
        staged.op(),
        approval_id,
        std::sync::Arc::new(ApprovalGrant {
            approval_id,
            bound_digest: staged.bound_digest().to_string(),
            observe: tool.observe(staged.payload()),
        }),
    );
    let execution = uow::with_grant(
        grant.clone(),
        tool.exec(registry, fctx, idempotency_key, staged.payload()),
    )
    .await?;
    grant.check_postcondition(&execution)?;
    Ok(execution)
}

/// Approvals minted for staged commands are decided in the same call, so a short
/// TTL costs nothing and limits stranded approvals.
const COMMAND_APPROVAL_TTL_SECS: i64 = 900;

/// Stage, decide and execute a write the policy did not deny.
#[allow(clippy::too_many_arguments)]
async fn drive(
    registry: &DbRegistry,
    fctx: &ResolvedExecutionContext,
    bound: &Bound<'_>,
    anchor: &str,
    request_number: i64,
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
    let policy_versions = json!({
        "policy_decision_id": verdict.decision_id.to_string(),
        "policy_revision": verdict.policy_revision,
        "outcome": outcome.as_str(),
    });
    // A held write must be visible in the review queue; a write that is
    // decided immediately has nothing to queue.
    let create_work_item = outcome == PolicyEffect::RequireApproval;
    // A journal's approval freezes what a person reads: accounts, debits and
    // credits, balances before and after, tax accounts. Built in a read
    // transaction before the approval exists, so the row carries it from the
    // start and a later change to the books cannot rewrite it.
    let journal_preview = match bound {
        Bound::Journal(intent) => match journal_preview(registry, fctx, intent, true).await {
            Ok(preview) => Some(preview),
            Err(reason) => return failed(reason, None, None, None),
        },
        Bound::Command(_) => None,
    };
    let proposed = match bound {
        Bound::Journal(intent) => {
            grounding::propose(
                registry,
                fctx,
                ProposalRequest {
                    intent: (*intent).clone(),
                    approver_spec,
                    policy_versions,
                    impact_preview: journal_preview.unwrap_or_else(|| json!({})),
                    proposal_ref: Some(format!("copilot:{anchor}")),
                    request_nonce: request_number,
                    ttl_secs: None,
                    create_work_item,
                    idempotency_key: format!("copilot-act:{anchor}:request"),
                },
            )
            .await
        }
        Bound::Command(staged) => {
            propose_command(
                registry,
                fctx,
                staged,
                approver_spec,
                policy_versions,
                format!("copilot:{anchor}"),
                request_number,
                create_work_item,
                // A short TTL is only right when the approval is decided in this
                // same call; a held approval waits for a reviewer.
                (by_policy || origin.has_human_decision()).then_some(COMMAND_APPROVAL_TTL_SECS),
                format!("copilot-act:{anchor}:request"),
            )
            .await
        }
    };
    let handle = match proposed {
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
    let post_key = format!("copilot-act:{anchor}:post");
    let executed = match bound {
        Bound::Journal(intent) => {
            grounding::execute(registry, fctx, handle.approval_id, &post_key, intent).await
        }
        Bound::Command(staged) => {
            execute_command(registry, fctx, staged, handle.approval_id, &post_key).await
        }
    };
    // A staged command that did not commit leaves its approval live: revoke it
    // (best effort) so a refused or failed write cannot be replayed later.
    if matches!(bound, Bound::Command(_)) {
        let did_not_commit = match &executed {
            Err(_) => true,
            Ok(Execution::Committed { receipt, .. }) => {
                matches!(receipt.state, ReceiptState::Denied | ReceiptState::Failed)
            }
            Ok(Execution::Replay { .. }) => false,
        };
        if did_not_commit {
            let _ = workflow_service::revoke_approval(
                registry,
                fctx,
                &format!("copilot-act:{anchor}:revoke"),
                handle.approval_id,
                Some(NOT_COMMITTED_REASON.to_string()),
            )
            .await;
        }
    }
    let post = match executed {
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
        )
        .with_receipt(&receipt),
        BridgedOutcome::Replay { receipt, .. } => committed(
            committed_version(&receipt),
            true,
            &handle,
            Some(receipt.command_id),
        )
        .with_receipt(&receipt),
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
                "payments.run.export".to_string(),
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

    // Property 4: the approval nonce is deterministic, always a positive i64,
    // 1 for an ad-hoc call, and different durable anchors get different nonces.
    // Validates: Requirements 1.1
    proptest! {
        #![proptest_config(ProptestConfig::with_cases(256))]

        #[test]
        fn nonce_is_positive_and_deterministic(anchor in "[a-f0-9-]{8,40}") {
            let n = request_nonce(&anchor, true);
            prop_assert!((1..(1i64 << 53)).contains(&n));
            prop_assert_eq!(n, request_nonce(&anchor, true));
            prop_assert_eq!(request_nonce(&anchor, false), 1);
        }

        // Property 5: a tool can never override the base facts, whatever extra
        // facts it declares, and an unparseable amount never becomes a fact.
        // Validates: Requirements 1.8
        #[test]
        fn base_facts_always_win(
            key in prop_oneof![
                Just("operation"), Just("agent_channel"), Just("agent_profile"),
                Just("amount"), Just("currency"), Just("party_known")
            ],
            value in "[A-Za-z0-9._-]{1,12}",
            amount in prop_oneof![Just(Some("12.5000".to_string())), Just(Some("abc".to_string())), Just(None)],
        ) {
            let mut tool_facts = ToolFacts { amount: amount.clone(), currency: Some("USD".into()), ..ToolFacts::default() };
            tool_facts.extra.insert(key.to_string(), json!(value));
            let facts = command_facts("commercial.document.draft", Origin::Trigger, "ap.desk", &tool_facts);
            prop_assert_eq!(&facts["operation"], &json!("commercial.document.draft"));
            prop_assert_eq!(&facts["agent_channel"], &json!("TRIGGER"));
            prop_assert_eq!(&facts["agent_profile"], &json!("ap.desk"));
            prop_assert_eq!(&facts["currency"], &json!("USD"));
            match amount.as_deref() {
                Some("12.5000") => prop_assert_eq!(&facts["amount"], &json!("12.5000")),
                _ => prop_assert!(facts.get("amount").is_none()),
            }
            if key == "party_known" {
                prop_assert_eq!(&facts["party_known"], &json!(value));
            }
        }
    }

    fn receipt(
        state: crate::finance::commands::types::ReceiptState,
    ) -> crate::finance::commands::types::CommandReceipt {
        crate::finance::commands::types::CommandReceipt {
            command_id: Uuid::new_v4(),
            operation: "commercial.document.draft".into(),
            contract_version: 1,
            idempotency_key: "k".into(),
            payload_digest: "d".into(),
            principal_kind: "USER".into(),
            principal_id: Uuid::new_v4(),
            membership_id: None,
            entity_id: Uuid::new_v4(),
            book_id: None,
            claim_id: None,
            channel: "MCP".into(),
            state,
            result: None,
            error_code: Some("FORBIDDEN".into()),
            error_reason: Some("grant_already_used".into()),
            business_ids: json!([]),
            correlation_id: None,
            causation_id: None,
            created_at: None,
            completed_at: None,
        }
    }

    // A replayed receipt is judged by its recorded state: a DENIED or FAILED
    // replay is never a success.
    #[test]
    fn replayed_denied_and_failed_receipts_are_not_successes() {
        use crate::finance::commands::types::ReceiptState as R;
        for (state, want) in [
            (R::Denied, "denied"),
            (R::Failed, "failed"),
            (R::Succeeded, "replay"),
        ] {
            let out = BridgedOutcome::from_execution(Execution::Replay {
                receipt: receipt(state),
                effects: vec![],
            });
            let got = match out {
                BridgedOutcome::Denied { .. } => "denied",
                BridgedOutcome::Failed { .. } => "failed",
                BridgedOutcome::Replay { .. } => "replay",
                other => panic!("unexpected {other:?}"),
            };
            assert_eq!(got, want);
        }
    }

    #[test]
    fn decide_and_posting_exclusions() {
        assert!(excluded_reason("workflow.approval.decide").is_some());
        assert!(excluded_reason("agent.memory.forget").is_some());
        assert!(excluded_reason("evidence.inbound.sender.add").is_some());
        assert!(excluded_reason("evidence.inbound.route.rotate").is_some());
        assert!(excluded_reason("agent.memory.record").is_none());
        assert!(excluded_reason("journal.post").is_none());
        assert!(excluded_reason("journal.reverse").is_some());
        assert!(excluded_reason("agent.activity.undo").is_some());
        assert!(excluded_reason("agent.activity.acknowledge").is_some());
        assert!(excluded_reason("agent.activity.anything_later").is_some());
        assert!(excluded_reason("agent.suggestion.reject").is_some());
        assert!(excluded_reason("agent.suggestion.anything_later").is_some());
        assert!(excluded_reason("workflow.approval.request").is_none());
    }

    /// The words a person reads and the refusal the gate gives come from one
    /// list, so every row of it is refused for an AI call, says something, and
    /// names no operation the others do not; the function holds no arm of its own.
    #[test]
    fn what_the_ai_can_never_do_in_words_is_what_the_gate_refuses() {
        let mut sentences = std::collections::BTreeSet::new();
        for row in EXCLUDED_IN_WORDS {
            let probe = match row.covers {
                Covers::Exactly(name) => name.to_string(),
                Covers::Prefix(prefix) => format!("{prefix}anything_later"),
            };
            assert_eq!(excluded_reason(&probe), Some(row.reason), "{probe}");
            assert!(!row.reason.is_empty());
            assert!(
                row.in_words.len() > 8 && !row.in_words.ends_with('.'),
                "{}",
                row.in_words
            );
            assert!(sentences.insert(row.in_words), "{}", row.in_words);
        }
        for op in crate::finance::commands::principal::PERSON_ONLY_OPS {
            assert!(
                EXCLUDED_IN_WORDS.iter().any(|row| row.covers.includes(op)),
                "{op} is person-only but no row says the AI can never do it"
            );
        }
        let source = include_str!("act_gate.rs");
        let start = source.find("pub fn excluded_reason(").unwrap();
        let body = &source[start..source[start..].find("\n}\n").unwrap() + start];
        assert!(
            !body.contains("starts_with(") && !body.contains("== \""),
            "excluded_reason must read EXCLUDED_IN_WORDS and hold no arm of its own"
        );
    }

    #[test]
    fn the_floor_examples_are_floor_operations_with_their_own_sentence() {
        let mut sentences = std::collections::BTreeSet::new();
        for op in FLOOR_EXAMPLES {
            assert!(is_floor_operation(op), "{op}");
            assert!(sentences.insert(readable::floor_words(op).expect("a sentence")));
        }
        assert_eq!(sentences.len(), 2);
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
    fn origin_channel_facts_are_stable() {
        assert_eq!(Origin::Human.channel_fact(), "CHAT");
        assert_eq!(Origin::Rest.channel_fact(), "REST");
        assert_eq!(Origin::Mcp.channel_fact(), "MCP");
        assert_eq!(Origin::Trigger.channel_fact(), "TRIGGER");
        assert_eq!(Origin::TriggerApproved.channel_fact(), "TRIGGER");
        assert!(Origin::Human.has_human_decision());
        assert!(Origin::TriggerApproved.has_human_decision());
        assert!(!Origin::Rest.has_human_decision());
        assert!(!Origin::Mcp.has_human_decision());
        assert!(!Origin::Trigger.has_human_decision());
    }
}
