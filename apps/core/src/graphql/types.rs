//! Perimeter output/input types — exact mirrors of the reference SDL
//! (`tests/golden/sdl.txt`).

use async_graphql::{InputObject, SimpleObject, ID};
use serde::{Deserialize, Serialize};

// ---------------------------------------------------------------------------
// Outputs
// ---------------------------------------------------------------------------

/// A single account's balance. `balance` is a string-encoded decimal.
#[derive(Debug, Clone, SimpleObject)]
pub struct AccountBalance {
    pub account_id: ID,
    pub account_number: String,
    pub account_name: String,
    /// String-encoded decimal — never parsed to float (Requirement 5.4).
    pub balance: String,
}

/// A posted ledger entry. `debits`/`credits` are string-encoded.
#[derive(Debug, Clone, SimpleObject)]
pub struct LedgerEntry {
    pub id: ID,
    pub posted_at: String,
    pub description: String,
    pub debits: String,
    pub credits: String,
}

/// One page of ledger entries with a total count for pagination.
#[derive(Debug, Clone, SimpleObject)]
pub struct LedgerResult {
    pub total_count: i32,
    pub entries: Vec<LedgerEntry>,
}

/// A time-bounded authorized URL for a private document.
#[derive(Debug, Clone, SimpleObject)]
pub struct SecureUrlResult {
    pub document_id: ID,
    pub authorized_url: String,
    pub expires_at: String,
}

/// The outcome of a command forwarded toward the ledger core.
#[derive(Debug, Clone, SimpleObject)]
pub struct TransactionStatus {
    pub success: bool,
    pub aggregate_version: i32,
    pub error_details: Option<String>,
}

/// The outcome of an AI-reconciliation override.
#[derive(Debug, Clone, SimpleObject)]
pub struct ReconciliationStatus {
    pub success: bool,
    pub reconciled_at: String,
}

/// An advisory copilot suggestion (Phase 8).
#[derive(Debug, Clone, SimpleObject)]
pub struct SuggestionType {
    pub id: ID,
    pub suggestion_type: String,
    pub payload: crate::graphql::scalars::JsonScalar,
    pub proposed_amount: Option<String>,
    pub status: String,
}

/// A persisted conversational turn (Phase 8).
#[derive(Debug, Clone, SimpleObject)]
pub struct ChatTurnType {
    pub id: Option<ID>,
    pub turn_index: i32,
    pub user_message: String,
    pub assistant_answer: String,
    pub proposed_action: Option<String>,
    pub action_outcome: Option<String>,
}

/// A conversational thread with its turns (Phase 8).
#[derive(Debug, Clone, SimpleObject)]
pub struct ChatSessionType {
    pub id: ID,
    pub owner_user_id: Option<ID>,
    pub title: Option<String>,
    pub turns: Vec<ChatTurnType>,
}

/// A bank↔system match proposal (Phase 8).
#[derive(Debug, Clone, SimpleObject)]
pub struct ReconciliationProposalType {
    pub id: ID,
    pub bank_transaction_id: ID,
    pub matched_system_entity_id: ID,
    /// Advisory confidence score rendered as a string — never a float.
    pub match_confidence: String,
    pub proposed_amount: Option<String>,
    pub outcome: String,
}

/// An automation definition (Phase 8).
#[derive(Debug, Clone, SimpleObject)]
pub struct AutomationDefinitionType {
    pub id: Option<ID>,
    pub name: String,
    pub trigger: crate::graphql::scalars::JsonScalar,
    pub steps: crate::graphql::scalars::JsonScalar,
    pub action: crate::graphql::scalars::JsonScalar,
    pub required_scope: Option<String>,
}

// ---------------------------------------------------------------------------
// Copilot model → GraphQL mapping (wire shapes pinned by the SDL golden)
// ---------------------------------------------------------------------------

impl SuggestionType {
    pub fn from_model(model: &crate::copilot::models::Suggestion) -> Self {
        Self {
            id: ID(model.id.map(|id| id.to_string()).unwrap_or_default()),
            suggestion_type: model.suggestion_type.clone(),
            payload: crate::graphql::scalars::JsonScalar(model.payload.clone()),
            proposed_amount: model.proposed_amount.clone(),
            status: model.status.clone(),
        }
    }
}

impl ReconciliationProposalType {
    pub fn from_model(model: &crate::copilot::models::ReconciliationProposal) -> Self {
        Self {
            id: ID(model.id.map(|id| id.to_string()).unwrap_or_default()),
            bank_transaction_id: ID(model.bank_transaction_id.to_string()),
            matched_system_entity_id: ID(model.matched_system_entity_id.to_string()),
            // Advisory score (not money); stringified for float-free transport.
            match_confidence: model.match_confidence.to_string(),
            proposed_amount: model.proposed_amount.clone(),
            outcome: model.outcome.clone(),
        }
    }
}

impl ChatTurnType {
    pub fn from_model(model: &crate::copilot::models::ChatTurn) -> Self {
        Self {
            id: model.id.map(|id| ID(id.to_string())),
            turn_index: model.turn_index,
            user_message: model.user_message.clone(),
            assistant_answer: model.assistant_answer.clone(),
            proposed_action: model.proposed_action.clone(),
            action_outcome: model.action_outcome.clone(),
        }
    }
}

impl ChatSessionType {
    pub fn from_model(model: &crate::copilot::models::ChatSession) -> Self {
        Self {
            id: ID(model.id.to_string()),
            owner_user_id: model.owner_user_id.map(|id| ID(id.to_string())),
            title: model.title.clone(),
            turns: model.turns.iter().map(ChatTurnType::from_model).collect(),
        }
    }
}

impl AutomationDefinitionType {
    pub fn from_model(model: &crate::copilot::models::AutomationDefinition) -> Self {
        Self {
            id: model.id.map(|id| ID(id.to_string())),
            name: model.name.clone(),
            trigger: crate::graphql::scalars::JsonScalar(model.trigger.clone()),
            steps: crate::graphql::scalars::JsonScalar(model.steps.clone()),
            action: crate::graphql::scalars::JsonScalar(model.action.clone()),
            required_scope: model.required_scope.clone(),
        }
    }
}

// ---------------------------------------------------------------------------
// Inputs
// ---------------------------------------------------------------------------

/// A single journal line. Amounts are string-encoded decimals.
#[derive(Debug, Clone, InputObject)]
pub struct JournalLineInput {
    pub account_number: String,
    /// String-encoded decimal — never parsed to float (Requirement 8.1).
    pub debit_amount: String,
    pub credit_amount: String,
}

/// A manual journal entry composed of balanced lines.
#[derive(Debug, Clone, InputObject)]
pub struct JournalEntryInput {
    pub description: String,
    pub value_date: String,
    pub lines: Vec<JournalLineInput>,
}

/// An operator override pairing a bank transaction with a system entity.
#[derive(Debug, Clone, InputObject)]
pub struct ReconciliationOverrideInput {
    #[graphql(name = "bankTransactionId")]
    pub bank_transaction_id: uuid::Uuid,
    #[graphql(name = "matchedSystemEntityId")]
    pub matched_system_entity_id: uuid::Uuid,
    #[graphql(name = "overrideReason")]
    pub override_reason: String,
}

/// Input for `copilotSuggest` (Phase 8) — defaults pinned by the SDL golden.
#[derive(Debug, Clone, InputObject, Deserialize, Serialize)]
pub struct CopilotSuggestInput {
    #[graphql(name = "transactionText")]
    pub transaction_text: String,
    #[graphql(default = "CATEGORIZATION")]
    #[graphql(name = "suggestionType")]
    pub suggestion_type: String,
    #[graphql(name = "proposedAmount")]
    pub proposed_amount: Option<String>,
    pub payload: Option<crate::graphql::scalars::JsonScalar>,
    #[graphql(name = "aggregateId")]
    pub aggregate_id: Option<String>,
    #[graphql(default = 0)]
    #[graphql(name = "expectedVersion")]
    pub expected_version: i32,
}

/// One candidate pairing inside `copilotProposeReconciliation`.
#[derive(Debug, Clone, InputObject, Deserialize, Serialize)]
pub struct ReconciliationCandidateInput {
    #[graphql(name = "systemEntityId")]
    pub system_entity_id: uuid::Uuid,
    pub description: String,
}

/// Input for `copilotProposeReconciliation` (Phase 8).
#[derive(Debug, Clone, InputObject, Deserialize, Serialize)]
pub struct CopilotProposeReconciliationInput {
    #[graphql(name = "bankTransactionId")]
    pub bank_transaction_id: uuid::Uuid,
    #[graphql(name = "bankTransaction")]
    pub bank_transaction: String,
    pub candidates: Vec<ReconciliationCandidateInput>,
    #[graphql(name = "proposedAmount")]
    pub proposed_amount: Option<String>,
}

/// Input for `copilotCreateAutomation` (Phase 8).
#[derive(Debug, Clone, InputObject, Deserialize, Serialize)]
pub struct CopilotCreateAutomationInput {
    pub name: String,
    pub trigger: crate::graphql::scalars::JsonScalar,
    pub steps: crate::graphql::scalars::JsonScalar,
    pub action: crate::graphql::scalars::JsonScalar,
}
