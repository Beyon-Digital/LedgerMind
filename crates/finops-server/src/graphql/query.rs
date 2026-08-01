//! The `RootQuery` halves: the perimeter reads and the copilot reads.
//!
//! # Two objects, because the guards differ
//!
//! Splitting the root into [`Query`] and [`CopilotQuery`] is not organizational
//! tidiness — it mirrors the Legacy `class RootQuery(Query, CopilotQuery)`
//! inheritance, and the two halves carry *different* authorization:
//!
//! - the three perimeter reads carry `guard_chain(required_scopes(..))`, i.e.
//!   `TenantCtx.and(Scope::new(..))`, because the Legacy fields declared
//!   `permission_classes=[TenantContextRequired, ScopeRequired(...)]`;
//! - the three copilot reads carry [`TenantCtx`] **alone** (Requirement 6.15),
//!   because the Legacy copilot fields declared
//!   `permission_classes=[TenantContextRequired]` and their scope enforcement
//!   happens inside the `CommandGate` when an action reaches the ledger.
//!
//! Keeping them in separate objects makes that asymmetry visible in the file
//! layout rather than something to be spotted by reading fifteen attributes.
//!
//! Every scope-guarded field looks its scopes up in [`required_scopes`] **by its
//! own frozen name** and `expect`s the answer. A field whose name is absent from
//! the frozen table is a mistake in this file, and it must fail loudly at schema
//! construction rather than quietly become an unguarded field.
//!
//! # The bodies are pending, and they say so
//!
//! Requirement 6.17–6.19 (reads) land in task 4.7, and Requirement 10.x (the
//! document URL) in task 4.11; the copilot engine arrives in phase 5. Until
//! then every body returns [`pending`], a GraphQL error naming the operation and
//! the task. Nothing here fabricates a balance, an entry, or a URL — see
//! [`super::pending`] for why that is the only honest placeholder.

use async_graphql::{ID, Object, Result};

use super::{
    guards::{TenantCtx, guard_chain, required_scopes},
    pending::pending,
    scalars::UuidScalar,
    types::{
        AccountBalance, AutomationDefinitionType, ChatSessionType, LedgerResult, SecureUrlResult,
        SuggestionType,
    },
};

/// Task delivering the two read resolvers.
const READS_TASK: &str = "4.7";
/// Task delivering the object-store port and the document lookup.
const DOCUMENT_URL_TASK: &str = "4.11";
/// Phase delivering the copilot engine the copilot fields resolve through.
const COPILOT_TASK: &str = "5";

// The perimeter `Query` fields, ported from the Legacy `Query` type.
#[derive(Debug, Clone, Copy, Default)]
pub struct Query;

// Every argument is declared for the frozen SDL and consumed by the resolvers
// that land in tasks 4.7 and 4.11. Until then the bodies refuse rather than
// answer, so the arguments are read by the guards (which take them off the
// query AST) and by nothing else.
#[Object]
#[allow(unused_variables)]
impl Query {
    // Returns the authorized tenant's chart-of-accounts balances.
    #[graphql(guard = guard_chain(
        required_scopes("getAccountBalances").expect("the frozen table lists getAccountBalances")
    ))]
    async fn get_account_balances(&self, tenant_id: ID) -> Result<Vec<AccountBalance>> {
        pending("getAccountBalances", READS_TASK)
    }

    // Returns one stable, exact-decimal page of the tenant's ledger.
    #[graphql(guard = guard_chain(
        required_scopes("getTransactionLedger").expect("the frozen table lists getTransactionLedger")
    ))]
    async fn get_transaction_ledger(
        &self,
        tenant_id: ID,
        limit: i32,
        offset: i32,
    ) -> Result<LedgerResult> {
        pending("getTransactionLedger", READS_TASK)
    }

    // Returns a short-lived authorized URL for an owned private document.
    #[graphql(guard = guard_chain(
        required_scopes("getPrivateDocumentUrl").expect("the frozen table lists getPrivateDocumentUrl")
    ))]
    async fn get_private_document_url(
        &self,
        tenant_id: ID,
        document_id: ID,
    ) -> Result<SecureUrlResult> {
        pending("getPrivateDocumentUrl", DOCUMENT_URL_TASK)
    }
}

// The copilot `Query` fields, ported from the Legacy `CopilotQuery` type.
#[derive(Debug, Clone, Copy, Default)]
pub struct CopilotQuery;

#[Object]
#[allow(unused_variables)]
impl CopilotQuery {
    // Returns every advisory suggestion resident in the acting tenant's scope.
    #[graphql(guard = TenantCtx)]
    async fn copilot_suggestions(&self, tenant_id: ID) -> Result<Vec<SuggestionType>> {
        pending("copilotSuggestions", COPILOT_TASK)
    }

    // Returns a chat session resident in the acting tenant's scope, or null.
    #[graphql(guard = TenantCtx)]
    async fn copilot_chat_session(
        &self,
        tenant_id: ID,
        session_id: UuidScalar,
    ) -> Result<Option<ChatSessionType>> {
        pending("copilotChatSession", COPILOT_TASK)
    }

    // Returns every automation definition resident in the acting tenant's scope.
    #[graphql(guard = TenantCtx)]
    async fn copilot_automations(&self, tenant_id: ID) -> Result<Vec<AutomationDefinitionType>> {
        pending("copilotAutomations", COPILOT_TASK)
    }
}
