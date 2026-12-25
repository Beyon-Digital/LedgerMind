//! The `Copilot_Engine` — capability orchestrator (advisory-only + one gate).
//!
//! Port of `finops_api.copilot.engine`. For each capability it builds the
//! acting tenant's grounding, invokes the dsir module, writes the append-only
//! audit record BEFORE any advisory output is persisted or returned
//! (Requirement 11.1), persists the advisory record in the tenant's scope, and
//! — only on explicit accept/action — routes a named command through the
//! single gate ([`command_gate::submit`]).
//!
//! Advisory-only invariant: producing suggestions/proposals/chat NEVER writes
//! `events`, `chart_of_accounts`, or `projected_ledger_entries` and never
//! submits a command as a side effect (Requirements 11.1/11.2).

use std::sync::Arc;
use uuid::Uuid;

use crate::ai_records;
use crate::auth::TenantContext;
use crate::copilot::command_gate::{self, GateResult, ACTION_SCOPES};
use crate::copilot::errors::{AuditUnavailableError, CopilotStoreError};
use crate::copilot::grounding::{build_grounding, GroundingOptions};
use crate::copilot::metering;
use crate::copilot::models::*;
use crate::copilot::modules::{self, ChatModule, ReconciliationModule, SuggestionModule};
use crate::copilot::store;
use crate::copilot::suggestions;
use crate::db::DbRegistry;
use crate::finance::copilot::act_gate::{self, Origin, PostRecord};

/// The advisory suggestion kinds the engine can produce.
pub const SUGGESTION_TYPE_CATEGORIZATION: &str = "CATEGORIZATION";
pub const SUGGESTION_TYPE_JOURNAL_ENTRY: &str = "JOURNAL_ENTRY";

/// The canonical commands acceptance routes through the gate.
pub const BOOK_MANUAL_JOURNAL_ENTRY: &str = "bookManualJournalEntry";
pub const OVERRIDE_AI_RECONCILIATION: &str = "overrideAiReconciliation";

/// Sentinel a chat proposal uses when it proposes no actionable command.
const CHAT_NO_ACTION: &str = "NONE";

/// The user's suggestion request; `transaction_text` is UNTRUSTED data bound
/// only to a declared module input field.
#[derive(Debug, Clone)]
pub struct SuggestionRequest {
    pub transaction_text: String,
    pub suggestion_type: String,
    pub proposed_amount: Option<String>,
    pub payload: serde_json::Value,
    pub aggregate_id: Option<String>,
    pub expected_version: i32,
}

impl Default for SuggestionRequest {
    fn default() -> Self {
        Self {
            transaction_text: String::new(),
            suggestion_type: SUGGESTION_TYPE_CATEGORIZATION.to_string(),
            proposed_amount: None,
            payload: serde_json::Value::Null,
            aggregate_id: None,
            expected_version: 0,
        }
    }
}

/// The reconciliation proposal request; candidates pair system-entity ids
/// with descriptions the module scores.
#[derive(Debug, Clone)]
pub struct ProposeReconciliationRequest {
    pub bank_transaction_id: Uuid,
    pub bank_transaction: String,
    pub candidates: Vec<(Uuid, String)>,
    pub proposed_amount: Option<String>,
}

/// Orchestrates the copilot's advisory capabilities and command routing.
///
/// Module construction is injectable per capability so tests can supply
/// scripted-LM doubles; defaults construct real modules that reach the LM
/// only through the dsir abstraction.
pub struct CopilotEngine {
    registry: Arc<DbRegistry>,
    suggestion_factory: Box<dyn Fn() -> SuggestionModule + Send + Sync>,
    reconciliation_factory: Box<dyn Fn() -> ReconciliationModule + Send + Sync>,
    chat_factory: Box<dyn Fn() -> ChatModule + Send + Sync>,
}

impl CopilotEngine {
    /// Engine over the shared registry using globally-configured modules.
    pub fn new(registry: Arc<DbRegistry>) -> Self {
        Self {
            registry,
            suggestion_factory: Box::new(SuggestionModule::new),
            reconciliation_factory: Box::new(ReconciliationModule::new),
            chat_factory: Box::new(ChatModule::new),
        }
    }

    /// Test seam: pin explicit module instances (scripted LMs).
    pub fn with_factories(
        registry: Arc<DbRegistry>,
        suggestion_factory: Box<dyn Fn() -> SuggestionModule + Send + Sync>,
        reconciliation_factory: Box<dyn Fn() -> ReconciliationModule + Send + Sync>,
        chat_factory: Box<dyn Fn() -> ChatModule + Send + Sync>,
    ) -> Self {
        Self {
            registry,
            suggestion_factory,
            reconciliation_factory,
            chat_factory,
        }
    }

    // -- Credits ------------------------------------------------------------

    /// Refuse a model call when the caller is out of AI credits (fail-open when
    /// billing cannot answer; an unpriced provider is never refused).
    async fn require_credits(&self, ctx: &TenantContext) -> Result<(), CopilotFailure> {
        metering::preflight_global(&self.registry, &metering::Who::from_ctx(ctx))
            .await
            .map_err(|_| CopilotFailure::InsufficientCredits)
    }

    /// Bill one finished model call (it has no run): once, under a fresh key,
    /// never failing the work.
    async fn meter(&self, ctx: &TenantContext, purpose: &'static str, usage: &dsir::LmUsage) {
        metering::meter_call(
            &self.registry,
            &metering::Who::from_ctx(ctx),
            purpose,
            Uuid::new_v4(),
            usage,
        )
        .await;
    }

    /// Run one model call for `ctx`, recorded for the person who asked. A call
    /// that was refused says why.
    async fn ask<T>(
        &self,
        ctx: &TenantContext,
        purpose: &'static str,
        call: impl std::future::Future<Output = Result<T, dsir::PredictError>>,
    ) -> Result<T, CopilotFailure> {
        let caller = ai_records::Caller::from_ctx(ctx, purpose);
        ai_records::attributed_opt(caller.clone(), call)
            .await
            .map_err(
                |error| match caller.as_ref().and_then(|caller| caller.refused()) {
                    Some(refusal) => CopilotFailure::Refused(refusal),
                    None => CopilotFailure::ModelOutput(error.to_string()),
                },
            )
    }

    // -- Suggestions --------------------------------------------------------

    /// Produce and persist an advisory SUGGESTION for `ctx`.
    ///
    /// Audit (PRODUCED) is written BEFORE the advisory output is persisted or
    /// returned; an unavailable audit store blocks with NO advisory output
    /// (fail closed). No ledger table is written and no command is submitted.
    pub async fn suggest(
        &self,
        ctx: &TenantContext,
        request: &SuggestionRequest,
        options: Option<GroundingOptions>,
    ) -> Result<Suggestion, CopilotFailure> {
        // 1. Grounding through the resolver for the acting tenant only.
        let grounding = build_grounding(&self.registry, ctx, options)
            .await
            .map_err(CopilotFailure::GroundingUnavailable)?;

        // 2. Module invocation — inputs solely from grounding + request.
        if !crate::copilot::lm::lm_bound() {
            return Err(CopilotFailure::ModelOutput(
                "no language model is bound to this runtime".to_string(),
            ));
        }
        self.require_credits(ctx).await?;
        let module = (self.suggestion_factory)();
        let rendered = grounding.render();
        let call = modules::retry_transient(
            |e: &dsir::PredictError| e.is_retryable(),
            || module.forward_with_usage(&rendered, &request.transaction_text),
        );
        let (prediction, usage) = self.ask(ctx, metering::PURPOSE_SUGGEST, call).await?;
        self.meter(ctx, metering::PURPOSE_SUGGEST, &usage).await;

        // 3. Advisory record (PENDING). Money NEVER comes from the model.
        let mut payload = serde_json::json!({
            "suggested_account": prediction.suggested_account,
            "rationale": prediction.rationale,
        });
        if let serde_json::Value::Object(extra) = &request.payload {
            if let serde_json::Value::Object(map) = &mut payload {
                for (key, value) in extra {
                    map.entry(key.clone()).or_insert(value.clone());
                }
            }
        }

        let suggestion = Suggestion::pending(
            request.suggestion_type.clone(),
            payload,
            request.proposed_amount.clone(),
        );

        // 4. Audit PRODUCED BEFORE persisting/returning any advisory output.
        audit_blocking(&self.registry, ctx, CAPABILITY_SUGGESTION).await?;

        // 5. Persist in the acting tenant's scope (an AI table ONLY).
        Ok(store::save_suggestion(&self.registry, ctx, suggestion).await?)
    }

    /// Enact acceptance of a JOURNAL_ENTRY suggestion via the gate — the ONLY
    /// path from a suggestion to the ledger (Requirement 11.3).
    ///
    /// A suggestion is accepted once (AI-first surface, requirement 2.6). The
    /// suggestion's row is locked for the whole call ([`store::SuggestionLock`]),
    /// so a second accept, from any person, waits and then finds it decided, and
    /// a reject waits and then finds it accepted. One that is not `PENDING` is
    /// refused before anything is submitted.
    ///
    /// The gate runs under [`suggestions::execution_id`] for the attempt the row
    /// has reached, so a retry after a crash replays that run rather than
    /// posting again; the suggestion moves `PENDING` to `ACCEPTED` only when the
    /// journal posted. Any other result leaves it `PENDING` and open to the next
    /// person who can accept it. The gate replays a recorded refusal or failure,
    /// and a held write, to the actor who made it and no one else, so an attempt
    /// the gate has closed that way is spent: the count on the row moves on and
    /// the next accept is a new attempt, after a period is reopened or by an
    /// authorised colleague. A committed-but-unconfirmed result is not spent,
    /// since the journal may have landed, and a later accept replays it. A write
    /// held for an approver the caller was not is withdrawn, so no second,
    /// reject-only copy of it waits beside the suggestion.
    pub async fn accept_suggestion(
        &self,
        ctx: &TenantContext,
        suggestion_id: Uuid,
    ) -> Result<GateResult, CopilotFailure> {
        let lock = store::lock_suggestion(&self.registry, ctx, suggestion_id)
            .await
            .map_err(CopilotFailure::Store)?
            .ok_or_else(|| CopilotStoreError::NotFound(suggestion_id.to_string()))
            .map_err(CopilotFailure::Store)?;
        let suggestion = lock.suggestion().clone();

        if suggestion.status != STATUS_PENDING {
            return Err(CopilotFailure::SuggestionNotPending(suggestion.status));
        }
        if suggestion.suggestion_type != SUGGESTION_TYPE_JOURNAL_ENTRY {
            return Err(CopilotFailure::Validation(format!(
                "Only a JOURNAL_ENTRY suggestion can be accepted through the \
                 command path; got suggestion_type={:?}",
                suggestion.suggestion_type
            )));
        }

        let execution = suggestions::execution_id(&ctx.tenant_id, suggestion_id, lock.attempt());
        let action = build_journal_entry_action(&suggestion);
        let result = command_gate::submit(
            &self.registry,
            ctx,
            action,
            CAPABILITY_SUGGESTION,
            None,
            Some(execution),
            Origin::Human,
        )
        .await
        .map_err(CopilotFailure::from_gate_error)?;

        if result.settles_suggestion() {
            lock.accepted().await.map_err(CopilotFailure::Store)?;
            return Ok(result);
        }
        if !result.is_final_refusal() {
            return Ok(result);
        }
        // The record of the post, not the caller's view of the run, decides
        // whether the attempt is spent: a refusal the caller saw can sit on top
        // of a journal that landed under this identity on a run cut short, and
        // spending that attempt would post it twice.
        let record = act_gate::journal_post_record(&self.registry, ctx, execution)
            .await
            .map_err(|e| CopilotFailure::Store(CopilotStoreError::Persistence(e)))?;
        match record {
            PostRecord::Posted => lock.accepted().await.map_err(CopilotFailure::Store)?,
            PostRecord::Unsettled => {}
            PostRecord::NotPosted => {
                if let Some(held) = result.held.as_ref().and_then(|h| h.approval_id) {
                    act_gate::withdraw_held(&self.registry, ctx, execution, held)
                        .await
                        .map_err(|e| CopilotFailure::Store(CopilotStoreError::Persistence(e)))?;
                }
                lock.attempt_spent().await.map_err(CopilotFailure::Store)?;
            }
        }
        Ok(result)
    }

    /// Every suggestion resident in the acting tenant's scope.
    pub async fn list_suggestions(
        &self,
        ctx: &TenantContext,
    ) -> Result<Vec<Suggestion>, CopilotStoreError> {
        store::read_suggestions(&self.registry, ctx).await
    }

    /// PENDING suggestions only, newest first, bounded by `limit` —
    /// the review-feed shape (never a load-all).
    pub async fn pending_suggestions(
        &self,
        ctx: &TenantContext,
        limit: Option<u32>,
    ) -> Result<Vec<Suggestion>, CopilotStoreError> {
        store::read_pending_suggestions(&self.registry, ctx, limit).await
    }

    // -- Reconciliation -----------------------------------------------------

    /// Produce and persist an advisory RECONCILIATION proposal (PENDING).
    ///
    /// Marks nothing reconciled and writes NO ledger table; audit precedes any
    /// advisory output (Requirement 11.1).
    pub async fn propose_reconciliation(
        &self,
        ctx: &TenantContext,
        request: &ProposeReconciliationRequest,
        options: Option<GroundingOptions>,
    ) -> Result<ReconciliationProposal, CopilotFailure> {
        if request.candidates.is_empty() {
            return Err(CopilotFailure::Validation(
                "propose_reconciliation requires at least one candidate system \
                 entity to pair with the bank transaction"
                    .to_string(),
            ));
        }

        let grounding = build_grounding(&self.registry, ctx, options)
            .await
            .map_err(CopilotFailure::GroundingUnavailable)?;

        if !crate::copilot::lm::lm_bound() {
            return Err(CopilotFailure::ModelOutput(
                "no language model is bound to this runtime".to_string(),
            ));
        }
        self.require_credits(ctx).await?;
        let module = (self.reconciliation_factory)();
        let rendered = grounding.render();
        let call = modules::retry_transient(
            |e: &dsir::PredictError| e.is_retryable(),
            || module.forward_with_usage(&rendered, &request.bank_transaction, &request.candidates),
        );
        let (prediction, usage) = self.ask(ctx, metering::PURPOSE_RECONCILE, call).await?;
        self.meter(ctx, metering::PURPOSE_RECONCILE, &usage).await;

        // The model returns a candidate_id over the deterministic list;
        // an unknown/malformed id means NO match — never a first-candidate
        // fallback. The nil UUID marks "no valid match" in the NOT NULL
        // column.
        let matched_entity_id = resolve_matched_entity(
            &request.candidates,
            prediction.matched_candidate_id.as_deref(),
        )
        .unwrap_or_else(Uuid::nil);

        let proposal = ReconciliationProposal {
            id: None,
            bank_transaction_id: request.bank_transaction_id,
            matched_system_entity_id: matched_entity_id,
            match_confidence: prediction.match_confidence,
            proposed_amount: request.proposed_amount.clone(),
            outcome: STATUS_PENDING.to_string(),
            created_by_user_id: None,
            created_at: None,
        };

        audit_blocking(&self.registry, ctx, CAPABILITY_RECONCILIATION).await?;

        Ok(store::save_proposal(&self.registry, ctx, proposal).await?)
    }

    /// Enact acceptance via the overrideAiReconciliation gate path; the
    /// proposal records ACCEPTED only on a successful submission.
    pub async fn accept_reconciliation(
        &self,
        ctx: &TenantContext,
        proposal_id: Uuid,
        override_reason: &str,
    ) -> Result<(GateResult, ReconciliationProposal), CopilotFailure> {
        let proposal = store::read_proposal(&self.registry, ctx, proposal_id)
            .await
            .map_err(CopilotFailure::Store)?;

        if proposal.matched_system_entity_id == Uuid::nil() {
            return Err(CopilotFailure::Validation(
                "proposal has no valid matched entity to accept".to_string(),
            ));
        }

        let action = ScopeGatedAction {
            name: OVERRIDE_AI_RECONCILIATION.to_string(),
            payload: serde_json::json!({
                "bankTransactionId": proposal.bank_transaction_id.to_string(),
                "matchedSystemEntityId": proposal.matched_system_entity_id.to_string(),
                "overrideReason": override_reason,
            }),
            aggregate_id: proposal.bank_transaction_id.to_string(),
            expected_version: 0,
        };

        let result = command_gate::submit(
            &self.registry,
            ctx,
            action,
            CAPABILITY_RECONCILIATION,
            None,
            None,
            Origin::Human,
        )
        .await
        .map_err(CopilotFailure::from_gate_error)?;

        // ACCEPTED only on a submitted result; denied leaves it untouched.
        let updated = if result.submitted {
            store::set_proposal_outcome(&self.registry, ctx, proposal_id, STATUS_ACCEPTED)
                .await
                .map_err(CopilotFailure::Store)?
        } else {
            proposal
        };
        Ok((result, updated))
    }

    /// Record a human rejection with NO command submission.
    pub async fn reject_reconciliation(
        &self,
        ctx: &TenantContext,
        proposal_id: Uuid,
    ) -> Result<ReconciliationProposal, CopilotFailure> {
        store::set_proposal_outcome(&self.registry, ctx, proposal_id, STATUS_REJECTED)
            .await
            .map_err(CopilotFailure::Store)
    }

    // -- Chat ---------------------------------------------------------------

    /// Produce, audit, and persist a chat turn for `ctx`.
    ///
    /// Audit precedes persistence; a REAL state-changing proposal routes
    /// through the gate under `ctx`. An authorization-denied action still
    /// persists the turn with outcome AUTHORIZATION_DENIED; non-actionable
    /// proposals record NONE. No ledger table is ever written directly.
    pub async fn chat(
        &self,
        ctx: &TenantContext,
        session_id: Option<Uuid>,
        message: &str,
        options: Option<GroundingOptions>,
    ) -> Result<ChatTurn, CopilotFailure> {
        let grounding = build_grounding(&self.registry, ctx, options)
            .await
            .map_err(CopilotFailure::GroundingUnavailable)?;

        if !crate::copilot::lm::lm_bound() {
            return Err(CopilotFailure::ModelOutput(
                "no language model is bound to this runtime".to_string(),
            ));
        }
        self.require_credits(ctx).await?;
        let module = (self.chat_factory)();
        let rendered = grounding.render();
        let call = modules::retry_transient(
            |e: &dsir::PredictError| e.is_retryable(),
            || module.forward_with_usage(&rendered, message),
        );
        let (prediction, usage) = self.ask(ctx, metering::PURPOSE_COPILOT_CHAT, call).await?;
        self.meter(ctx, metering::PURPOSE_COPILOT_CHAT, &usage)
            .await;

        let session_id = match session_id {
            Some(id) => id,
            None => Uuid::new_v4(),
        };

        // Audit PRODUCED BEFORE persisting the turn.
        audit_blocking(&self.registry, ctx, CAPABILITY_CHAT).await?;

        // Chat never submits a command: a named action stays an ADVISORY
        // proposal — execution only ever happens through an explicit human
        // approval path (the write-proposal flow), never as a chat
        // side effect. `turn_index` is server-assigned inside the session
        // lock in `save_chat_turn`.
        let proposed_action = parse_proposed_action(&prediction.proposed_action);

        let turn = ChatTurn {
            id: None,
            turn_index: 0, // placeholder — the store assigns under the lock
            user_message: message.to_string(),
            assistant_answer: prediction.answer,
            proposed_action,
            action_outcome: Some(ACTION_OUTCOME_NONE.to_string()),
            created_at: None,
        };
        Ok(store::save_chat_turn(&self.registry, ctx, session_id, turn).await?)
    }

    /// One session resident in the acting tenant's scope.
    pub async fn get_session(
        &self,
        ctx: &TenantContext,
        session_id: Uuid,
    ) -> Result<ChatSession, CopilotStoreError> {
        store::read_session(&self.registry, ctx, session_id).await
    }

    // -- Automation definitions ---------------------------------------------

    /// Persist a definition; required_scope derived when the terminal action
    /// maps to a gate command so enforcement is determinable pre-execution.
    pub async fn create_automation(
        &self,
        ctx: &TenantContext,
        name: &str,
        trigger: serde_json::Value,
        steps: serde_json::Value,
        action: serde_json::Value,
    ) -> Result<AutomationDefinition, CopilotStoreError> {
        let record = AutomationDefinition {
            id: None,
            owner_user_id: None,
            name: name.to_string(),
            trigger,
            steps,
            required_scope: required_scope_for_action(&action),
            action,
            created_at: None,
        };
        store::save_automation(&self.registry, ctx, record).await
    }

    /// Every definition resident in the acting tenant's scope.
    pub async fn list_automations(
        &self,
        ctx: &TenantContext,
    ) -> Result<Vec<AutomationDefinition>, CopilotStoreError> {
        store::list_automations(&self.registry, ctx).await
    }

    /// Read back one definition from the tenant scope.
    pub async fn get_automation(
        &self,
        ctx: &TenantContext,
        definition_id: Uuid,
    ) -> Result<AutomationDefinition, CopilotStoreError> {
        store::read_automation(&self.registry, ctx, definition_id).await
    }

    /// Registry access for the automation runner.
    pub fn registry(&self) -> &DbRegistry {
        &self.registry
    }
}

/// Unified engine failure surfaced to the perimeter as INTERNAL-class errors.
#[derive(Debug)]
pub enum CopilotFailure {
    GroundingUnavailable(crate::copilot::errors::GroundingUnavailableError),
    AuditUnavailable(AuditUnavailableError),
    ModelOutput(String),
    Store(CopilotStoreError),
    Validation(String),
    /// The suggestion was already accepted or rejected; carries its status.
    SuggestionNotPending(String),
    /// The caller is out of AI credits and the provider is priced (HTTP 402).
    InsufficientCredits,
    /// The call could not be recorded, or was stopped (HTTP 403 or 503).
    Refused(ai_records::Refusal),
}

impl CopilotFailure {
    fn from_gate_error(e: CopilotStoreError) -> Self {
        match e {
            CopilotStoreError::Persistence(inner) => {
                // Audit failures block the action distinctly (Req 11.2).
                CopilotFailure::AuditUnavailable(AuditUnavailableError::new(format!("{inner}")))
            }
            other => CopilotFailure::Store(other),
        }
    }
}

impl std::fmt::Display for CopilotFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CopilotFailure::GroundingUnavailable(e) => write!(f, "{e}"),
            CopilotFailure::AuditUnavailable(e) => write!(f, "{e}"),
            CopilotFailure::ModelOutput(e) => write!(f, "model output rejected: {e}"),
            CopilotFailure::Store(e) => write!(f, "{e}"),
            CopilotFailure::Validation(msg) => write!(f, "{msg}"),
            CopilotFailure::InsufficientCredits => write!(f, "{}", metering::INSUFFICIENT_MESSAGE),
            CopilotFailure::Refused(refusal) => write!(f, "{refusal}"),
            CopilotFailure::SuggestionNotPending(status) => write!(
                f,
                "SUGGESTION_NOT_PENDING: the suggestion was already decided ({status})"
            ),
        }
    }
}

impl std::error::Error for CopilotFailure {}

impl From<CopilotStoreError> for CopilotFailure {
    fn from(e: CopilotStoreError) -> Self {
        CopilotFailure::Store(e)
    }
}

/// Append an audit record, converting ANY failure into AuditUnavailableError
/// so the caller fails closed (no advisory output, no command).
async fn audit_blocking(
    registry: &DbRegistry,
    ctx: &TenantContext,
    capability: &str,
) -> Result<(), CopilotFailure> {
    store::append_audit(
        registry,
        ctx,
        AIActionAuditRecord {
            id: None,
            tenant_id: None,
            user_id: None,
            capability: capability.to_string(),
            action_kind: ACTION_KIND_PRODUCED.to_string(),
            operation_ref: None,
            lm_invocation_ref: Some(Uuid::new_v4().simple().to_string()),
            created_at: None,
        },
    )
    .await
    .map(|_| ())
    .map_err(|_| CopilotFailure::AuditUnavailable(AuditUnavailableError::new(&ctx.tenant_id)))
}

/// Resolve the model's returned candidate_id back to its entity id. Only an
/// id that appears in the deterministic candidate list resolves — an absent
/// or unrecognized id is NO match (never a positional fallback).
fn resolve_matched_entity(
    candidates: &[(Uuid, String)],
    matched_candidate_id: Option<&str>,
) -> Option<Uuid> {
    matched_candidate_id.and_then(|candidate_id| {
        candidates
            .iter()
            .find(|(entity_id, _)| entity_id.to_string() == candidate_id)
            .map(|(entity_id, _)| *entity_id)
    })
}

/// A chat proposal is recorded iff it names a real gate command (never the
/// NONE sentinel) — advisory bookkeeping only, no submission.
fn parse_proposed_action(proposed: &str) -> Option<String> {
    let name = proposed.trim();
    if name.is_empty() || name == CHAT_NO_ACTION {
        return None;
    }
    ACTION_SCOPES
        .iter()
        .find(|(action, _)| *action == name)
        .map(|(action, _)| (*action).to_string())
}

/// Build the bookManualJournalEntry action for an accepted suggestion;
/// amounts ride verbatim as Monetary_Strings.
fn build_journal_entry_action(suggestion: &Suggestion) -> ScopeGatedAction {
    let mut payload = match &suggestion.payload {
        serde_json::Value::Object(map) => map.clone(),
        _ => Default::default(),
    };
    if let Some(amount) = &suggestion.proposed_amount {
        payload
            .entry("amount".to_string())
            .or_insert_with(|| serde_json::Value::String(amount.clone()));
    }
    let aggregate_id = payload
        .remove("aggregate_id")
        .and_then(|v| v.as_str().map(str::to_string))
        .or_else(|| suggestion.id.map(|id| id.to_string()))
        .unwrap_or_else(|| Uuid::new_v4().to_string());
    let expected_version = payload
        .remove("expected_version")
        .and_then(|v| v.as_i64())
        .unwrap_or(0);
    ScopeGatedAction {
        name: BOOK_MANUAL_JOURNAL_ENTRY.to_string(),
        payload: serde_json::Value::Object(payload),
        aggregate_id,
        expected_version: i32::try_from(expected_version).unwrap_or(0),
    }
}

/// Derive the scope an automation action requires (None ⇒ maps to no command).
fn required_scope_for_action(action: &serde_json::Value) -> Option<String> {
    let name = action.get("name")?.as_str()?;
    command_gate::required_scope(name).map(str::to_string)
}
