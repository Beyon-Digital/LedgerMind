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

use crate::auth::TenantContext;
use crate::copilot::command_gate::{self, GateResult, ACTION_SCOPES};
use crate::copilot::errors::{AuditUnavailableError, CopilotStoreError};
use crate::copilot::grounding::{build_grounding, GroundingOptions};
use crate::copilot::models::*;
use crate::copilot::modules::{ChatModule, ReconciliationModule, SuggestionModule};
use crate::copilot::store;
use crate::db::DbRegistry;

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
        let prediction = (self.suggestion_factory)()
            .forward(&grounding.render(), &request.transaction_text)
            .await
            .map_err(|e| CopilotFailure::ModelOutput(e.to_string()))?;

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
    pub async fn accept_suggestion(
        &self,
        ctx: &TenantContext,
        suggestion_id: Uuid,
    ) -> Result<GateResult, CopilotFailure> {
        let suggestions = store::read_suggestions(&self.registry, ctx).await?;
        let suggestion = suggestions
            .into_iter()
            .find(|s| s.id == Some(suggestion_id))
            .ok_or_else(|| CopilotStoreError::NotFound(suggestion_id.to_string()))
            .map_err(CopilotFailure::Store)?;

        if suggestion.suggestion_type != SUGGESTION_TYPE_JOURNAL_ENTRY {
            return Err(CopilotFailure::Validation(format!(
                "Only a JOURNAL_ENTRY suggestion can be accepted through the \
                 command path; got suggestion_type={:?}",
                suggestion.suggestion_type
            )));
        }

        let action = build_journal_entry_action(&suggestion);
        command_gate::submit(&self.registry, ctx, action, CAPABILITY_SUGGESTION, None)
            .await
            .map_err(CopilotFailure::from_gate_error)
    }

    /// Every suggestion resident in the acting tenant's scope.
    pub async fn list_suggestions(
        &self,
        ctx: &TenantContext,
    ) -> Result<Vec<Suggestion>, CopilotStoreError> {
        store::read_suggestions(&self.registry, ctx).await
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

        let descriptions: Vec<String> = request
            .candidates
            .iter()
            .map(|(_, description)| description.clone())
            .collect();
        if !crate::copilot::lm::lm_bound() {
            return Err(CopilotFailure::ModelOutput(
                "no language model is bound to this runtime".to_string(),
            ));
        }
        let prediction = (self.reconciliation_factory)()
            .forward(
                &grounding.render(),
                &request.bank_transaction,
                &descriptions,
            )
            .await
            .map_err(|e| CopilotFailure::ModelOutput(e.to_string()))?;

        let matched_entity_id =
            resolve_matched_entity(&request.candidates, prediction.matched_candidate.as_deref());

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

        let result =
            command_gate::submit(&self.registry, ctx, action, CAPABILITY_RECONCILIATION, None)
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
        let prediction = (self.chat_factory)()
            .forward(&grounding.render(), message)
            .await
            .map_err(|e| CopilotFailure::ModelOutput(e.to_string()))?;

        let session_id = match session_id {
            Some(id) => id,
            None => Uuid::new_v4(),
        };
        let turn_index = match store::read_session(&self.registry, ctx, session_id).await {
            Ok(session) => session.turns.len() as i32,
            Err(_) => 0,
        };

        // Audit PRODUCED BEFORE persisting the turn.
        audit_blocking(&self.registry, ctx, CAPABILITY_CHAT).await?;

        // Route a real state-changing proposal through the single gate.
        let mut proposed_action: Option<String> = None;
        let mut action_outcome: Option<String> = Some(ACTION_OUTCOME_NONE.to_string());
        if let Some(name) = actionable_chat_action(&prediction.proposed_action) {
            proposed_action = Some(name.to_string());
            let action = ScopeGatedAction {
                name: name.to_string(),
                payload: serde_json::json!({}),
                aggregate_id: session_id.to_string(),
                expected_version: 0,
            };
            let result = command_gate::submit(&self.registry, ctx, action, CAPABILITY_CHAT, None)
                .await
                .map_err(CopilotFailure::from_gate_error)?;
            if result.submitted {
                action_outcome = Some(ACTION_OUTCOME_SUBMITTED.to_string());
            } else if result.authorization_denied {
                action_outcome = Some(ACTION_OUTCOME_DENIED.to_string());
            }
        }

        let turn = ChatTurn {
            id: None,
            turn_index,
            user_message: message.to_string(),
            assistant_answer: prediction.answer,
            proposed_action,
            action_outcome,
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

/// Map the module's ranked candidate description back to its entity id;
/// ambiguous descriptions keep the FIRST pair, an unrecognized/absent ranking
/// pairs the first supplied candidate so the proposal stays concrete.
fn resolve_matched_entity(candidates: &[(Uuid, String)], matched_candidate: Option<&str>) -> Uuid {
    if let Some(description) = matched_candidate {
        for (entity_id, candidate_description) in candidates {
            if candidate_description == description {
                return *entity_id;
            }
        }
    }
    candidates
        .first()
        .map(|(entity_id, _)| *entity_id)
        .unwrap_or_else(Uuid::nil)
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

/// A chat proposal is actionable iff it names a real gate command (never the
/// NONE sentinel); payloads stay empty — no fabricated monetary fields.
fn actionable_chat_action(proposed: &str) -> Option<&'static str> {
    let name = proposed.trim();
    if name.is_empty() || name == CHAT_NO_ACTION {
        return None;
    }
    command_gate::required_scope(name)?;
    ACTION_SCOPES
        .iter()
        .find(|(action, _)| *action == name)
        .map(|(action, _)| *action)
}

/// Derive the scope an automation action requires (None ⇒ maps to no command).
fn required_scope_for_action(action: &serde_json::Value) -> Option<String> {
    let name = action.get("name")?.as_str()?;
    command_gate::required_scope(name).map(str::to_string)
}
