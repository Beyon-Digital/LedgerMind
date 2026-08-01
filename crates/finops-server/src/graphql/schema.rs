//! The assembled schema, and the `POST /graphql` executor.
//!
//! # `MergedObject` is the port of Python's inheritance
//!
//! The Legacy service assembled its root types by *inheritance*:
//!
//! ```python
//! @strawberry.type
//! class RootQuery(Query, CopilotQuery): ...
//! ```
//!
//! Rust has no inheritance, and async-graphql's answer is
//! `#[derive(MergedObject)]`, which concatenates the members' field sets into one
//! object type. The important property is the one the SDL depends on: the merged
//! type is named after the *struct* — `RootQuery`, `RootMutation` — so
//! `schema { query: RootQuery mutation: RootMutation }` is preserved exactly, and
//! the member objects ([`Query`], [`CopilotQuery`], …) are never named in the
//! contract. Their names are therefore free, and they are chosen to match the
//! Legacy classes only so the port reads against the original.
//!
//! # The frozen operation names live here as data
//!
//! [`QUERY_OPERATIONS`] and [`MUTATION_OPERATIONS`] transcribe Requirements 2.1
//! and 2.2. They are not derived from the schema — that would be a tautology —
//! so a renamed resolver is caught by [`tests`] below rather than shipped.
//!
//! # Why the executor takes its own route state
//!
//! The schema is built **once**, in [`crate::app::build_router`], and handed to
//! the route as its state (Requirement 1.15). It cannot live in
//! [`AppState`] because it *holds* an `AppState` in its `Data` — the resolvers of
//! tasks 4.7/4.9/4.11 reach the registry, the ledger, and the vault through it —
//! and a state that contained its own consumer would be circular. Axum's
//! per-route state is the seam that avoids the cycle without a second router and
//! without an `Option` that would have to be unwrapped per request.
//!
//! The per-request datum is separate and is the tenant context: [`execute`]
//! moves the `Option<TenantContext>` the authentication layer resolved into the
//! request's `Data`, which is exactly where
//! [`guards`](super::guards)`::tenant_context` looks for it. Note the type is
//! `Option<TenantContext>` and not `TenantContext`: an unauthenticated request
//! still carries the datum, present and empty, so a guard can never confuse
//! "the transport forgot to insert it" with "this caller is anonymous".

use async_graphql::{EmptySubscription, MergedObject, Request, Response, Schema, SchemaBuilder};
use axum::{
    Json,
    extract::{Extension, State},
};
use finops_core::TenantContext;

use super::{
    mutation::{CopilotMutation, Mutation},
    query::{CopilotQuery, Query},
};
use crate::app::AppState;

/// The frozen `Query` field names, in SDL order (Requirement 2.1).
pub const QUERY_OPERATIONS: &[&str] = &[
    "getAccountBalances",
    "getTransactionLedger",
    "getPrivateDocumentUrl",
    "copilotSuggestions",
    "copilotChatSession",
    "copilotAutomations",
];

/// The frozen `Mutation` field names, in SDL order (Requirement 2.2).
pub const MUTATION_OPERATIONS: &[&str] = &[
    "bookManualJournalEntry",
    "overrideAiReconciliation",
    "copilotSuggest",
    "copilotAcceptSuggestion",
    "copilotProposeReconciliation",
    "copilotAcceptReconciliation",
    "copilotRejectReconciliation",
    "copilotChat",
    "copilotCreateAutomation",
];

/// The frozen root operation type names.
pub const ROOT_QUERY_TYPE: &str = "RootQuery";
/// The frozen root mutation type name.
pub const ROOT_MUTATION_TYPE: &str = "RootMutation";

// The assembled root `Query`: perimeter reads plus copilot reads.
#[derive(Debug, Clone, Copy, Default, MergedObject)]
pub struct RootQuery(Query, CopilotQuery);

// The assembled root `Mutation`: perimeter commands plus copilot operations.
#[derive(Debug, Clone, Copy, Default, MergedObject)]
pub struct RootMutation(Mutation, CopilotMutation);

/// The one schema type the process serves.
pub type FinopsSchema = Schema<RootQuery, RootMutation, EmptySubscription>;

/// Starts a schema build with the frozen root types and no data.
///
/// Private, and the single place the root types are named: [`build_schema`] and
/// [`sdl`] both go through it, so the SDL a test exports cannot drift from the
/// schema the process serves.
fn builder() -> SchemaBuilder<RootQuery, RootMutation, EmptySubscription> {
    Schema::build(
        RootQuery::default(),
        RootMutation::default(),
        EmptySubscription,
    )
}

/// Builds the schema the process serves, carrying `state` as schema data.
#[must_use]
pub fn build_schema(state: AppState) -> FinopsSchema {
    builder().data(state).finish()
}

/// Exports the SDL of the frozen surface.
///
/// Needs no state, which is the point: the contract is a property of the type
/// declarations alone, so it can be compared against
/// `apps/api/corpus/schema.graphql` without a database, a vault, or a ledger.
#[must_use]
pub fn sdl() -> String {
    builder().finish().sdl()
}

/// Serves `POST /graphql`.
///
/// Returns `Json<Response>`, which is always `200 OK` — including for every
/// denial (Requirement 6.8). There is no branch here that produces a status,
/// which is what makes "a GraphQL denial is never an HTTP error" structural
/// rather than a convention.
pub async fn execute(
    State(schema): State<FinopsSchema>,
    Extension(context): Extension<Option<TenantContext>>,
    Json(request): Json<Request>,
) -> Json<Response> {
    Json(schema.execute(request.data(context)).await)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;
    use crate::graphql::{
        guards::{COPILOT_FIELDS, REQUIRED_SCOPES},
        types::MONETARY_FIELDS,
    };

    /// Extracts the body of one SDL type block, or `None` when it is absent.
    fn type_block(sdl: &str, declaration: &str) -> Option<String> {
        let start = sdl.find(&format!("{declaration} {{"))?;
        let rest = &sdl[start..];
        let end = rest.find("\n}")?;
        Some(rest[..end].to_string())
    }

    fn field_names(block: &str) -> Vec<String> {
        block
            .lines()
            .skip(1)
            .filter_map(|line| {
                let line = line.trim();
                let name: String = line
                    .chars()
                    .take_while(|character| character.is_alphanumeric() || *character == '_')
                    .collect();
                let followed_by_signature = line
                    .get(name.len()..)
                    .is_some_and(|rest| rest.starts_with('(') || rest.starts_with(':'));
                (!name.is_empty() && followed_by_signature).then_some(name)
            })
            .collect()
    }

    /// Requirements 2.1 and 2.2: the operation names, in order, under exactly
    /// those spellings — and no extra field smuggled onto either root.
    #[test]
    fn the_roots_declare_exactly_the_frozen_operations_in_order() {
        let sdl = sdl();

        let query = type_block(&sdl, &format!("type {ROOT_QUERY_TYPE}"))
            .unwrap_or_else(|| panic!("the SDL declares {ROOT_QUERY_TYPE}:\n{sdl}"));
        assert_eq!(field_names(&query), QUERY_OPERATIONS, "{query}");

        let mutation = type_block(&sdl, &format!("type {ROOT_MUTATION_TYPE}"))
            .unwrap_or_else(|| panic!("the SDL declares {ROOT_MUTATION_TYPE}:\n{sdl}"));
        assert_eq!(field_names(&mutation), MUTATION_OPERATIONS, "{mutation}");
    }

    /// The schema block itself: the client sends operations against these names.
    #[test]
    fn the_schema_names_the_frozen_root_types() {
        let sdl = sdl();

        assert!(sdl.contains(&format!("query: {ROOT_QUERY_TYPE}")), "{sdl}");
        assert!(
            sdl.contains(&format!("mutation: {ROOT_MUTATION_TYPE}")),
            "{sdl}"
        );
        assert!(
            !sdl.contains("subscription:"),
            "the Legacy schema declared no subscription root: {sdl}"
        );
    }

    /// The member objects must not leak into the contract as types of their own.
    #[test]
    fn the_merged_members_are_not_declared_as_their_own_types() {
        let sdl = sdl();

        for member in ["Query", "CopilotQuery", "Mutation", "CopilotMutation"] {
            assert!(
                type_block(&sdl, &format!("type {member}")).is_none(),
                "{member} leaked into the SDL as a type:\n{sdl}"
            );
        }
    }

    /// Requirement 2.4 and 5.11: every frozen monetary field is declared
    /// `String`, nullability aside. Task 4.6 generalizes this against the
    /// captured SDL; asserted here so a wrong type cannot reach that task.
    #[test]
    fn every_frozen_monetary_field_is_declared_string() {
        let sdl = sdl();

        for (type_name, field) in MONETARY_FIELDS {
            let block = type_block(&sdl, &format!("type {type_name}"))
                .or_else(|| type_block(&sdl, &format!("input {type_name}")))
                .unwrap_or_else(|| panic!("the SDL declares {type_name}:\n{sdl}"));
            let declaration = block
                .lines()
                .map(str::trim)
                .find(|line| line.starts_with(&format!("{field}:")))
                .unwrap_or_else(|| panic!("{type_name}.{field} is declared:\n{block}"));

            let declared = declaration
                .split_once(": ")
                .expect("a field declaration carries a type")
                .1;
            assert!(
                declared == "String" || declared.starts_with("String!"),
                "{type_name}.{field} must be String, got {declared:?}"
            );
        }
    }

    /// The guard tables and the schema must agree on which operations exist: a
    /// scope-guarded name or a copilot name that no field carries would mean the
    /// table guards nothing.
    #[test]
    fn the_guard_tables_name_only_operations_the_schema_declares() {
        let declared: BTreeSet<&str> = QUERY_OPERATIONS
            .iter()
            .chain(MUTATION_OPERATIONS)
            .copied()
            .collect();

        for (operation, _) in REQUIRED_SCOPES {
            assert!(declared.contains(operation), "{operation} is not declared");
        }
        for field in COPILOT_FIELDS {
            assert!(declared.contains(field), "{field} is not declared");
        }

        // Together, the two tables must cover the whole surface: a field in
        // neither would be a field carrying no guard at all.
        let guarded: BTreeSet<&str> = REQUIRED_SCOPES
            .iter()
            .map(|(operation, _)| *operation)
            .chain(COPILOT_FIELDS.iter().copied())
            .collect();
        assert_eq!(
            declared, guarded,
            "every declared operation must be named by exactly one guard table"
        );
    }

    /// The two custom scalars, declared as the captured SDL declares them.
    #[test]
    fn the_custom_scalars_are_declared() {
        let sdl = sdl();

        assert!(sdl.contains("scalar JSON"), "{sdl}");
        assert!(sdl.contains("scalar UUID"), "{sdl}");
    }
}
