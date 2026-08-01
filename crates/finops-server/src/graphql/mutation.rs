//! The `RootMutation` halves: the perimeter commands and the copilot operations.
//!
//! The split and the guard asymmetry are the same as in [`super::query`]: the two
//! perimeter commands carry `TenantCtx.and(Scope::new(..))` drawn from the frozen
//! table, and all seven copilot mutations carry [`TenantCtx`] alone (Requirement
//! 6.15) because their scope enforcement belongs to the `CommandGate`.
//!
//! `copilotAcceptSuggestion` is the field that makes that asymmetry worth
//! stating: it *does* write to the ledger, and it is still not scope-guarded
//! here. The `ledger:write` check happens inside the gate, under the accepting
//! context, so that the denial is reported as `success: false` on a
//! `TransactionStatus` — the way the Legacy service reported it — rather than as
//! a perimeter `FORBIDDEN`. Guarding it here would change the shape of that
//! answer for `apps/web`.
//!
//! Every body is [`pending`] until task 4.9 (the two perimeter commands) and
//! phase 5 (the copilot). A command placeholder is a GraphQL *error*, not a
//! `TransactionStatus { success: false }`: the latter is the shape a genuinely
//! attempted-and-failed command has, and returning it would claim the ledger was
//! consulted.

use async_graphql::{ID, Object, Result};

use super::{
    guards::{TenantCtx, guard_chain, required_scopes},
    pending::pending,
    scalars::UuidScalar,
    types::{
        AutomationDefinitionType, ChatTurnType, CopilotCreateAutomationInput,
        CopilotProposeReconciliationInput, CopilotSuggestInput, JournalEntryInput,
        ReconciliationOverrideInput, ReconciliationProposalType, ReconciliationStatus,
        SuggestionType, TransactionStatus,
    },
};

/// Task delivering the two perimeter command resolvers.
const COMMANDS_TASK: &str = "4.9";
/// Phase delivering the copilot engine the copilot mutations resolve through.
const COPILOT_TASK: &str = "5";

// The perimeter `Mutation` fields, ported from the Legacy `Mutation` type.
#[derive(Debug, Clone, Copy, Default)]
pub struct Mutation;

// As in `query.rs`: the arguments are declared for the frozen SDL and consumed by
// the resolvers that land in task 4.9.
#[Object]
#[allow(unused_variables)]
impl Mutation {
    // Books a manual journal entry by forwarding it to the ledger core.
    #[graphql(guard = guard_chain(
        required_scopes("bookManualJournalEntry").expect("the frozen table lists bookManualJournalEntry")
    ))]
    async fn book_manual_journal_entry(
        &self,
        tenant_id: ID,
        input: JournalEntryInput,
    ) -> Result<TransactionStatus> {
        pending("bookManualJournalEntry", COMMANDS_TASK)
    }

    // Records/forwards an AI-reconciliation override, performing no matching.
    #[graphql(guard = guard_chain(
        required_scopes("overrideAiReconciliation").expect("the frozen table lists overrideAiReconciliation")
    ))]
    async fn override_ai_reconciliation(
        &self,
        tenant_id: ID,
        input: ReconciliationOverrideInput,
    ) -> Result<ReconciliationStatus> {
        pending("overrideAiReconciliation", COMMANDS_TASK)
    }
}

// The copilot `Mutation` fields, ported from the Legacy `CopilotMutation` type.
#[derive(Debug, Clone, Copy, Default)]
pub struct CopilotMutation;

#[Object]
#[allow(unused_variables)]
impl CopilotMutation {
    // Produces and persists an advisory suggestion for the acting tenant.
    #[graphql(guard = TenantCtx)]
    async fn copilot_suggest(
        &self,
        tenant_id: ID,
        input: CopilotSuggestInput,
    ) -> Result<SuggestionType> {
        pending("copilotSuggest", COPILOT_TASK)
    }

    // Accepts a journal-entry suggestion through the single mutation gate.
    #[graphql(guard = TenantCtx)]
    async fn copilot_accept_suggestion(
        &self,
        tenant_id: ID,
        suggestion_id: UuidScalar,
    ) -> Result<TransactionStatus> {
        pending("copilotAcceptSuggestion", COPILOT_TASK)
    }

    // Produces and persists an advisory reconciliation proposal.
    #[graphql(guard = TenantCtx)]
    async fn copilot_propose_reconciliation(
        &self,
        tenant_id: ID,
        input: CopilotProposeReconciliationInput,
    ) -> Result<ReconciliationProposalType> {
        pending("copilotProposeReconciliation", COPILOT_TASK)
    }

    // Accepts a reconciliation proposal through the override path.
    #[graphql(guard = TenantCtx)]
    async fn copilot_accept_reconciliation(
        &self,
        tenant_id: ID,
        proposal_id: UuidScalar,
        override_reason: String,
    ) -> Result<ReconciliationStatus> {
        pending("copilotAcceptReconciliation", COPILOT_TASK)
    }

    // Records a human rejection of a proposal, submitting no command.
    #[graphql(guard = TenantCtx)]
    async fn copilot_reject_reconciliation(
        &self,
        tenant_id: ID,
        proposal_id: UuidScalar,
    ) -> Result<ReconciliationProposalType> {
        pending("copilotRejectReconciliation", COPILOT_TASK)
    }

    // Produces, audits, and persists a chat turn for the acting tenant.
    //
    // `sessionId` defaults to `null` in the frozen SDL, which is what
    // `#[graphql(default)]` reproduces — an omitted session starts a new one.
    #[graphql(guard = TenantCtx)]
    async fn copilot_chat(
        &self,
        tenant_id: ID,
        message: String,
        #[graphql(default)] session_id: Option<UuidScalar>,
    ) -> Result<ChatTurnType> {
        pending("copilotChat", COPILOT_TASK)
    }

    // Persists an automation definition in the acting tenant's scope.
    #[graphql(guard = TenantCtx)]
    async fn copilot_create_automation(
        &self,
        tenant_id: ID,
        input: CopilotCreateAutomationInput,
    ) -> Result<AutomationDefinitionType> {
        pending("copilotCreateAutomation", COPILOT_TASK)
    }
}
