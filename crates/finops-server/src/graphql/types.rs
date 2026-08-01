//! The frozen GraphQL object and input types, ported from Strawberry.
//!
//! # The SDL is the specification, not the Rust
//!
//! Every declaration here is transcribed from `apps/api/corpus/schema.graphql`,
//! the SDL captured from the Legacy service. Requirement 2.3 freezes the type
//! names, field names, argument names, and nullability against that file, so the
//! Rust is downstream of it: where a shape here looks odd — `ChatTurnType.id`
//! nullable while `ChatSessionType.id` is not, `AutomationDefinitionType.steps`
//! typed `JSON` rather than a list — it is because Strawberry declared it that
//! way and `apps/web` consumes it that way. None of it is normalized.
//!
//! Type names carry their Legacy suffixes for the same reason: `SuggestionType`,
//! not `Suggestion`. The suffix is part of the client-facing contract.
//!
//! # Why nothing here carries a rustdoc comment
//!
//! async-graphql turns a doc comment on a `SimpleObject`/`InputObject` — or on
//! any of its fields — into a GraphQL **description**, which appears in the
//! exported SDL and in every introspection response. The captured Legacy SDL
//! carries no description on any of these types, because Strawberry does not
//! promote Python docstrings to descriptions. Documenting these declarations with
//! `///` would therefore add text to the introspected schema that the Legacy
//! service never emitted, and Requirement 2.3 verifies the Unified backend's
//! *introspected* SDL against the captured one.
//!
//! So the notes below are `//` comments: they document the declaration for
//! anyone reading the port, and they stay out of the contract. The one
//! description in the whole schema is on the `JSON` scalar, because the Legacy
//! SDL has one there — see [`super::scalars`].
//!
//! # Monetary fields are `String`, and that is structural
//!
//! Requirement 2.4 names eight fields that must cross the boundary as GraphQL
//! `String`: `AccountBalance.balance`, `LedgerEntry.debits`,
//! `LedgerEntry.credits`, `JournalLineInput.debitAmount`,
//! `JournalLineInput.creditAmount`, `SuggestionType.proposedAmount`,
//! `ReconciliationProposalType.proposedAmount`, and
//! `ReconciliationProposalType.matchConfidence`. Every one of them is declared
//! `String`/`Option<String>` here, and [`MONETARY_FIELDS`] names them so the
//! claim is checkable rather than a property of eleven separate declarations.
//!
//! `matchConfidence` is in that list without being money at all (Requirement
//! 5.11): it is a `NUMERIC(5,4)` confidence score, excluded from the `Monetary`
//! scale invariant, but it still crosses the boundary as a `String` so that no
//! decimal is ever serialized through a binary float.
//!
//! Choosing `String` over a `Decimal`-backed scalar is what makes the
//! pass-through of Requirement 2.5 possible: an inbound `debitAmount` reaches
//! the ledger payload as the client's own bytes because there is no numeric type
//! anywhere on the path to round-trip it through.

use async_graphql::{ID, InputObject, SimpleObject};

use super::scalars::{JsonScalar, UuidScalar};

/// The `(type, field)` pairs Requirement 2.4 obliges to be GraphQL `String`.
///
/// Written out rather than derived, because a derivation would read the same
/// declarations it is meant to check. Task 4.6 asserts the declared SDL type of
/// each of these is `String` or `String!`.
pub const MONETARY_FIELDS: &[(&str, &str)] = &[
    ("AccountBalance", "balance"),
    ("LedgerEntry", "debits"),
    ("LedgerEntry", "credits"),
    ("JournalLineInput", "debitAmount"),
    ("JournalLineInput", "creditAmount"),
    ("SuggestionType", "proposedAmount"),
    ("ReconciliationProposalType", "proposedAmount"),
    ("ReconciliationProposalType", "matchConfidence"),
];

/// The default `suggestionType` a `copilotSuggest` input carries.
///
/// A `const` because it is an SDL default (`suggestionType: String! =
/// "CATEGORIZATION"`) and therefore part of the frozen contract.
pub const DEFAULT_SUGGESTION_TYPE: &str = "CATEGORIZATION";

// ---------------------------------------------------------------------------
// Perimeter output types.
// ---------------------------------------------------------------------------

// A single account's balance. `balance` is a Monetary_String rendered by
// `Monetary::render` and never parsed back into a number.
#[derive(Clone, Debug, PartialEq, Eq, SimpleObject)]
pub struct AccountBalance {
    pub account_id: ID,
    pub account_number: String,
    pub account_name: String,
    pub balance: String,
}

// A posted ledger entry. `debits`/`credits` are Monetary_Strings.
#[derive(Clone, Debug, PartialEq, Eq, SimpleObject)]
pub struct LedgerEntry {
    pub id: ID,
    pub posted_at: String,
    pub description: String,
    pub debits: String,
    pub credits: String,
}

// A page of ledger entries. `total_count` is the count of *all* matching
// entries, not of this page, and stays accurate past the end (Requirement 2.7).
#[derive(Clone, Debug, PartialEq, Eq, SimpleObject)]
pub struct LedgerResult {
    pub total_count: i32,
    pub entries: Vec<LedgerEntry>,
}

// A time-bounded authorized URL for a private document.
#[derive(Clone, Debug, PartialEq, Eq, SimpleObject)]
pub struct SecureUrlResult {
    pub document_id: ID,
    pub authorized_url: String,
    pub expires_at: String,
}

// The outcome of a command forwarded toward the ledger core.
//
// `error_details` is nullable and `success` is not: a failure is reported *in*
// this type rather than as a GraphQL error, which is what lets the command
// resolvers (task 4.9) promise never to raise.
#[derive(Clone, Debug, PartialEq, Eq, SimpleObject)]
pub struct TransactionStatus {
    pub success: bool,
    pub aggregate_version: i32,
    pub error_details: Option<String>,
}

// The outcome of an AI-reconciliation override.
#[derive(Clone, Debug, PartialEq, Eq, SimpleObject)]
pub struct ReconciliationStatus {
    pub success: bool,
    pub reconciled_at: String,
}

// ---------------------------------------------------------------------------
// Perimeter input types.
// ---------------------------------------------------------------------------

// A single journal line. Both amounts are Monetary_Strings, carried into
// `raw_json_payload` verbatim as the client's own bytes (Requirement 2.5).
#[derive(Clone, Debug, PartialEq, Eq, InputObject)]
pub struct JournalLineInput {
    pub account_number: String,
    pub debit_amount: String,
    pub credit_amount: String,
}

// A manual journal entry composed of balanced lines.
#[derive(Clone, Debug, PartialEq, Eq, InputObject)]
pub struct JournalEntryInput {
    pub description: String,
    pub value_date: String,
    pub lines: Vec<JournalLineInput>,
}

// An operator override pairing a bank transaction with a system entity. Both
// identifiers are `UUID!` rather than `ID!`, as the Legacy input declared them.
#[derive(Clone, Debug, PartialEq, Eq, InputObject)]
pub struct ReconciliationOverrideInput {
    pub bank_transaction_id: UuidScalar,
    pub matched_system_entity_id: UuidScalar,
    pub override_reason: String,
}

// ---------------------------------------------------------------------------
// Copilot output types.
// ---------------------------------------------------------------------------

// An advisory suggestion. `proposed_amount` is a Monetary_String, never a float.
#[derive(Clone, Debug, PartialEq, Eq, SimpleObject)]
pub struct SuggestionType {
    pub id: ID,
    pub suggestion_type: String,
    pub payload: JsonScalar,
    pub proposed_amount: Option<String>,
    pub status: String,
}

// An advisory reconciliation proposal.
//
// `match_confidence` is the `NUMERIC(5,4)` advisory score, not money: it is
// excluded from the `Monetary` scale invariant yet still crosses the boundary as
// a `String`, so no decimal is serialized through a float (Requirement 5.11).
#[derive(Clone, Debug, PartialEq, Eq, SimpleObject)]
pub struct ReconciliationProposalType {
    pub id: ID,
    pub bank_transaction_id: ID,
    pub matched_system_entity_id: ID,
    pub match_confidence: String,
    pub proposed_amount: Option<String>,
    pub outcome: String,
}

// One persisted turn of a tenant-scoped chat session.
//
// `id` is nullable here and non-null on `ChatSessionType`: an unpersisted turn
// has no identifier yet, and the Legacy types declared that difference.
#[derive(Clone, Debug, PartialEq, Eq, SimpleObject)]
pub struct ChatTurnType {
    pub id: Option<ID>,
    pub turn_index: i32,
    pub user_message: String,
    pub assistant_answer: String,
    pub proposed_action: Option<String>,
    pub action_outcome: Option<String>,
}

// A tenant-scoped chat session with its ordered turns.
#[derive(Clone, Debug, PartialEq, Eq, SimpleObject)]
pub struct ChatSessionType {
    pub id: ID,
    pub owner_user_id: Option<ID>,
    pub title: Option<String>,
    pub turns: Vec<ChatTurnType>,
}

// A persisted automation definition.
//
// `steps` is `JSON!`, not `[JSON!]!`: the Legacy type declared the whole step
// list as one JSON value and the client parses it as such.
#[derive(Clone, Debug, PartialEq, Eq, SimpleObject)]
pub struct AutomationDefinitionType {
    pub id: Option<ID>,
    pub name: String,
    pub trigger: JsonScalar,
    pub steps: JsonScalar,
    pub action: JsonScalar,
    pub required_scope: Option<String>,
}

// ---------------------------------------------------------------------------
// Copilot input types.
// ---------------------------------------------------------------------------

// Input for `copilotSuggest`.
//
// `transaction_text` is UNTRUSTED free text carried to the engine strictly as a
// declared data field. Five of the six members carry an SDL default, and every
// one of those defaults is part of the frozen contract rather than a
// convenience — which is why `#[graphql(default)]` appears even where Rust would
// have inferred the same value.
#[derive(Clone, Debug, PartialEq, Eq, InputObject)]
pub struct CopilotSuggestInput {
    pub transaction_text: String,
    #[graphql(default_with = "DEFAULT_SUGGESTION_TYPE.to_owned()")]
    pub suggestion_type: String,
    #[graphql(default)]
    pub proposed_amount: Option<String>,
    #[graphql(default)]
    pub payload: Option<JsonScalar>,
    #[graphql(default)]
    pub aggregate_id: Option<String>,
    #[graphql(default)]
    pub expected_version: i32,
}

// A candidate system entity scored against a bank line.
#[derive(Clone, Debug, PartialEq, Eq, InputObject)]
pub struct ReconciliationCandidateInput {
    pub system_entity_id: UuidScalar,
    pub description: String,
}

// Input for `copilotProposeReconciliation`. `bank_transaction` is UNTRUSTED free
// text carried to the engine strictly as a declared data field.
#[derive(Clone, Debug, PartialEq, Eq, InputObject)]
pub struct CopilotProposeReconciliationInput {
    pub bank_transaction_id: UuidScalar,
    pub bank_transaction: String,
    pub candidates: Vec<ReconciliationCandidateInput>,
    #[graphql(default)]
    pub proposed_amount: Option<String>,
}

// Input for `copilotCreateAutomation`.
#[derive(Clone, Debug, PartialEq, Eq, InputObject)]
pub struct CopilotCreateAutomationInput {
    pub name: String,
    pub trigger: JsonScalar,
    pub steps: JsonScalar,
    pub action: JsonScalar,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Requirement 2.4's list, transcribed independently of the declarations it
    /// governs, so editing one cannot edit the other.
    #[test]
    fn the_monetary_field_list_is_the_eight_frozen_pairs() {
        assert_eq!(MONETARY_FIELDS.len(), 8);
        for pair in [
            ("AccountBalance", "balance"),
            ("LedgerEntry", "debits"),
            ("LedgerEntry", "credits"),
            ("JournalLineInput", "debitAmount"),
            ("JournalLineInput", "creditAmount"),
            ("SuggestionType", "proposedAmount"),
            ("ReconciliationProposalType", "proposedAmount"),
            ("ReconciliationProposalType", "matchConfidence"),
        ] {
            assert!(
                MONETARY_FIELDS.contains(&pair),
                "{pair:?} must be declared String"
            );
        }
    }

    #[test]
    fn the_frozen_suggestion_type_default_is_categorization() {
        assert_eq!(DEFAULT_SUGGESTION_TYPE, "CATEGORIZATION");
    }
}
