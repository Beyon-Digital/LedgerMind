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
//! The two perimeter commands are implemented below; the seven copilot bodies are
//! [`pending`] until phase 5. A command placeholder is a GraphQL *error*, not a
//! `TransactionStatus { success: false }`: the latter is the shape a genuinely
//! attempted-and-failed command has, and returning it would claim the ledger was
//! consulted.
//!
//! # The two commands never raise, and what "never" covers
//!
//! Requirement 6.20 obliges a command resolver to report *any* failure as
//! `success: false` with a non-null `errorDetails` rather than as a GraphQL
//! error. [`resolve_book_manual_journal_entry`] and
//! [`resolve_override_ai_reconciliation`] discharge that by being **total
//! functions**: neither returns a `Result`, so there is no error path a caller
//! could surface and none a future edit could add without changing the
//! signature. They can be total because [`LedgerCore::commit`] is total too — it
//! reports a rejection through [`CommitOutcome`] rather than through an error —
//! so the whole path from argument to answer has no fallible link in it.
//!
//! Two things sit *outside* that promise, deliberately. Missing application
//! state and a missing `TenantContext` are reported by the field wrappers as
//! GraphQL errors, for the same reason [`super::pending`] gives: neither is a
//! command failure. The command was never submitted, and answering `success:
//! false` would claim the ledger was consulted and refused. Both are unreachable
//! behind the frozen guard chain and the single schema constructor.
//!
//! # No blocking wait, and therefore no stall
//!
//! Requirement 1.17: the Legacy path called
//! `grpc.channel_ready_future(channel).result(timeout=5)` from a **synchronous**
//! resolver, so a ledger outage blocked the event loop for up to five seconds and
//! stalled every concurrent request. Nothing here waits on a channel, because
//! there is no channel: [`LedgerCore::commit`] is an in-process `async fn`. The
//! deliberate *absence* of the 5-second timeout is the fix, and task 4.15 asserts
//! that concurrent mutations against a failing ledger complete without the stall.
//!
//! # Monetary pass-through is a property of the types on the path
//!
//! Requirements 2.5 and 5.6 require each client-supplied `debitAmount` and
//! `creditAmount` to reach `raw_json_payload` as the client's own bytes. That
//! holds here because **every type on the path is `String`**:
//! `JournalLineInput.debit_amount` is a `String`, [`JournalLinePayload`] carries
//! it as a `String`, and `serde_json` emits a JSON string from it. No `f64`, no
//! `Decimal`, and no `str::parse` appears anywhere between the argument and the
//! payload, so there is no numeric round-trip to lose a digit in — not merely
//! none that is currently taken. Property S2 (task 4.10) checks the byte
//! equality directly.

use async_graphql::{Context, ID, Object, Result};
use chrono::{DateTime, SecondsFormat, Utc};
use finops_core::TenantContext;
use finops_ledger::{CommitCommand, CommitOutcome, LedgerCore};
use serde::Serialize;
use uuid::Uuid;

use super::{
    guards::{TenantCtx, guard_chain, required_scopes},
    pending::pending,
    query::{app_state, require_tenant_context},
    scalars::UuidScalar,
    types::{
        AutomationDefinitionType, ChatTurnType, CopilotCreateAutomationInput,
        CopilotProposeReconciliationInput, CopilotSuggestInput, JournalEntryInput,
        ReconciliationOverrideInput, ReconciliationProposalType, ReconciliationStatus,
        SuggestionType, TransactionStatus,
    },
};

/// Phase delivering the copilot engine the copilot mutations resolve through.
const COPILOT_TASK: &str = "5";

/// The domain command name the ledger core expects for a manual journal entry.
///
/// `BOOK_JOURNAL_ENTRY`, not `BookManualJournalEntry`: the Legacy module states
/// outright that the canonical name corrects its own earlier scaffold stub, and
/// the ledger core matches on this string.
pub const BOOK_JOURNAL_ENTRY_COMMAND: &str = "BOOK_JOURNAL_ENTRY";

/// The command name carried when forwarding a reconciliation override.
///
/// The eventual consumer is the copilot engine (phase 5); at the perimeter the
/// override is only recorded and forwarded, and **no AI matching is performed**.
pub const RECONCILIATION_OVERRIDE_COMMAND: &str = "RECONCILIATION_OVERRIDE";

/// The `expected_version` both commands submit.
///
/// Zero, exactly as the Legacy resolvers submitted it. The perimeter does not
/// yet carry a client-supplied concurrency token, and inventing one here would
/// change which commands the ledger accepts.
pub const INITIAL_EXPECTED_VERSION: i32 = 0;

/// The `errorDetails` substituted when a ledger reports failure without a reason.
///
/// Requirement 6.20 requires `errorDetails` to be **non-null** whenever
/// `success` is false. [`CommitOutcome::rejected`] already guarantees a
/// non-empty string, so this is unreachable through the shipped ledger — and it
/// is written anyway, because the obligation is on this resolver and holds for
/// whatever implementation is behind `Arc<dyn LedgerCore>`.
pub const UNREPORTED_FAILURE_DETAILS: &str = "The ledger reported a failure without describing it";

/// The `errorDetails` prefix used if a command payload cannot be serialized.
///
/// Also unreachable: every field of both payload types is a `String` or a
/// `Vec` of them, and `serde_json` cannot fail on those. It is handled rather
/// than unwrapped so that the resolver stays total by construction (Requirement
/// 6.20) instead of by an argument about which values can occur.
pub const PAYLOAD_SERIALIZATION_FAILURE: &str = "The command payload could not be serialized";

// ---------------------------------------------------------------------------
// The ledger payloads.
// ---------------------------------------------------------------------------

/// One journal line as it appears in `raw_json_payload`.
///
/// The field names are the snake_case names the Legacy `json.dumps` emitted, and
/// the two amounts are `String` — see the module note on pass-through.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct JournalLinePayload {
    pub account_number: String,
    pub debit_amount: String,
    pub credit_amount: String,
}

/// A manual journal entry as it appears in `raw_json_payload`.
///
/// Field order matches the Legacy dictionary literal, so the emitted JSON keys
/// appear in the same order the Python payload had them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct JournalEntryPayload {
    pub description: String,
    pub value_date: String,
    pub lines: Vec<JournalLinePayload>,
}

/// A reconciliation override as it appears in `raw_json_payload`.
///
/// Carries the acting `user_id` as a payload field as well as on the command
/// envelope, exactly as the Legacy resolver did: the override is an operator
/// decision, and the audit record downstream reads it from the payload.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ReconciliationOverridePayload {
    pub bank_transaction_id: String,
    pub matched_system_entity_id: String,
    pub override_reason: String,
    pub user_id: String,
}

impl From<JournalEntryInput> for JournalEntryPayload {
    /// Moves the client's strings into the payload, copying no value through a
    /// number. This `From` is the entire amount-handling logic of the command.
    fn from(input: JournalEntryInput) -> Self {
        Self {
            description: input.description,
            value_date: input.value_date,
            lines: input
                .lines
                .into_iter()
                .map(|line| JournalLinePayload {
                    account_number: line.account_number,
                    // Moved, not parsed, not reformatted: the client's bytes.
                    debit_amount: line.debit_amount,
                    credit_amount: line.credit_amount,
                })
                .collect(),
        }
    }
}

// ---------------------------------------------------------------------------
// The command resolvers.
// ---------------------------------------------------------------------------

/// Forwards a manual journal entry to the ledger core and maps the outcome.
///
/// The entry is serialized into `raw_json_payload` with each `debitAmount` and
/// `creditAmount` carried as the verbatim client-supplied string (Requirements
/// 2.5, 5.6). The command is submitted with `command_type =
/// "BOOK_JOURNAL_ENTRY"`, the acting tenant and user from `ctx`, a freshly
/// minted `aggregate_id`, and `expected_version = 0`.
///
/// Returns a [`TransactionStatus`] and **never** an error (Requirement 6.20): a
/// rejected command, an out-of-range version, or any other ledger failure
/// arrives as a [`CommitOutcome`] with `success: false`, and is reported as
/// `success: false` with a non-null `errorDetails`.
///
/// `aggregate_id` is a fresh v4 UUID per call, as in the Legacy resolver: the
/// perimeter accepts no aggregate identifier, so every manual entry opens its
/// own stream at version 0. That is why `expected_version` may be a constant.
pub async fn resolve_book_manual_journal_entry(
    ledger: &dyn LedgerCore,
    ctx: &TenantContext,
    input: JournalEntryInput,
) -> TransactionStatus {
    let raw_json_payload = match serialize_payload(&JournalEntryPayload::from(input)) {
        Ok(payload) => payload,
        Err(details) => return failed_transaction(details),
    };

    let outcome = ledger
        .commit(CommitCommand {
            tenant_id: ctx.tenant_id.clone(),
            user_id: ctx.user_id.clone(),
            command_type: BOOK_JOURNAL_ENTRY_COMMAND.to_owned(),
            aggregate_id: Uuid::new_v4().to_string(),
            expected_version: INITIAL_EXPECTED_VERSION,
            raw_json_payload,
        })
        .await;

    transaction_status(outcome)
}

/// Records and forwards an AI-reconciliation override, matching nothing.
///
/// This is the *perimeter contract* only. Authentication, the tenant boundary,
/// and the `invoice:approve` scope have already been enforced by the guards, so
/// the body forwards a `RECONCILIATION_OVERRIDE` command carrying the bank
/// transaction, the matched entity, the operator's reason, and the acting user.
/// **No AI-based matching is performed** — that belongs to phase 5.
///
/// `aggregate_id` is the `bank_transaction_id`, so successive overrides of the
/// same bank line address the same aggregate. That is the Legacy choice, and it
/// is the one field of this command that is not freshly minted.
///
/// The `reconciled_at` timestamp is taken **before** forwarding, exactly as the
/// Legacy resolver took it, so the answer carries the moment the operator's
/// decision was accepted at the perimeter rather than the moment the ledger
/// happened to answer — and so a failure still carries a timestamp.
/// [`ReconciliationStatus`] has no `errorDetails` field, so a failure is
/// reported by `success: false` alone (Requirement 6.20).
pub async fn resolve_override_ai_reconciliation(
    ledger: &dyn LedgerCore,
    ctx: &TenantContext,
    input: ReconciliationOverrideInput,
) -> ReconciliationStatus {
    let reconciled_at = render_timestamp(Utc::now());

    let payload = ReconciliationOverridePayload {
        bank_transaction_id: input.bank_transaction_id.0.to_string(),
        matched_system_entity_id: input.matched_system_entity_id.0.to_string(),
        override_reason: input.override_reason,
        user_id: ctx.user_id.clone(),
    };

    let raw_json_payload = match serialize_payload(&payload) {
        Ok(payload) => payload,
        Err(_) => {
            return ReconciliationStatus {
                success: false,
                reconciled_at,
            };
        }
    };

    let outcome = ledger
        .commit(CommitCommand {
            tenant_id: ctx.tenant_id.clone(),
            user_id: ctx.user_id.clone(),
            command_type: RECONCILIATION_OVERRIDE_COMMAND.to_owned(),
            aggregate_id: input.bank_transaction_id.0.to_string(),
            expected_version: INITIAL_EXPECTED_VERSION,
            raw_json_payload,
        })
        .await;

    ReconciliationStatus {
        success: outcome.success,
        reconciled_at,
    }
}

/// Serializes a command payload, reporting a failure as a message.
///
/// Returns the message rather than the `serde_json::Error` so the caller has
/// nothing to unwrap and no error type to propagate — which is what keeps the
/// two resolvers total.
fn serialize_payload<T: Serialize>(payload: &T) -> Result<String, String> {
    serde_json::to_string(payload)
        .map_err(|error| format!("{PAYLOAD_SERIALIZATION_FAILURE}: {error}"))
}

/// Maps a [`CommitOutcome`] onto the frozen [`TransactionStatus`].
///
/// `success` and `aggregate_version` pass through, matching the Legacy mapping
/// field for field. `error_details` passes through *except* when it is absent on
/// a failure, where a description is substituted: Requirement 6.20 makes a
/// non-null `errorDetails` an obligation of this resolver, not of the ledger
/// behind it.
fn transaction_status(outcome: CommitOutcome) -> TransactionStatus {
    let error_details = match (outcome.success, outcome.error_details) {
        (true, details) => details,
        (false, Some(details)) => Some(details),
        (false, None) => Some(UNREPORTED_FAILURE_DETAILS.to_owned()),
    };

    TransactionStatus {
        success: outcome.success,
        aggregate_version: outcome.aggregate_version,
        error_details,
    }
}

/// The status for a command that failed before the ledger was consulted.
///
/// `aggregate_version` is zero because nothing advanced — the same value the
/// ledger's own rejection path reports.
fn failed_transaction(error_details: String) -> TransactionStatus {
    TransactionStatus {
        success: false,
        aggregate_version: 0,
        error_details: Some(error_details),
    }
}

/// Renders an instant the way Python's `datetime.isoformat()` rendered it.
///
/// Three details, each of which is a byte in a frozen response:
///
/// - the offset carries a colon (`+00:00`), where RFC 3339's `Z` form would not;
/// - the fractional part is **microseconds**, Python's resolution, not chrono's
///   nanoseconds;
/// - a whole-second instant carries **no** fractional part at all, because
///   `isoformat()` omits it when `microsecond == 0`.
///
/// The third case is rare and is still handled: it is exactly the case a corpus
/// entry captured on a whole second would exercise, and a fixed `.000000` would
/// differ from the captured byte string.
#[must_use]
pub fn render_timestamp(at: DateTime<Utc>) -> String {
    let precision = if at.timestamp_subsec_micros() == 0 {
        SecondsFormat::Secs
    } else {
        SecondsFormat::Micros
    };

    at.to_rfc3339_opts(precision, false)
}

// The perimeter `Mutation` fields, ported from the Legacy `Mutation` type.
#[derive(Debug, Clone, Copy, Default)]
pub struct Mutation;

// As in `query.rs`, `tenant_id` is declared for the frozen SDL and read by the
// guard, never by a body: the bodies route on the resolved context, so no
// client-supplied value decides which tenant is written to. The pending copilot
// bodies additionally ignore their remaining arguments, hence the impl-wide
// allow.
#[Object]
#[allow(unused_variables)]
impl Mutation {
    // Books a manual journal entry by forwarding it to the ledger core.
    #[graphql(guard = guard_chain(
        required_scopes("bookManualJournalEntry").expect("the frozen table lists bookManualJournalEntry")
    ))]
    async fn book_manual_journal_entry(
        &self,
        ctx: &Context<'_>,
        tenant_id: ID,
        input: JournalEntryInput,
    ) -> Result<TransactionStatus> {
        let state = app_state(ctx)?;
        let tenant = require_tenant_context(ctx)?;

        Ok(resolve_book_manual_journal_entry(state.ledger.as_ref(), tenant, input).await)
    }

    // Records/forwards an AI-reconciliation override, performing no matching.
    #[graphql(guard = guard_chain(
        required_scopes("overrideAiReconciliation").expect("the frozen table lists overrideAiReconciliation")
    ))]
    async fn override_ai_reconciliation(
        &self,
        ctx: &Context<'_>,
        tenant_id: ID,
        input: ReconciliationOverrideInput,
    ) -> Result<ReconciliationStatus> {
        let state = app_state(ctx)?;
        let tenant = require_tenant_context(ctx)?;

        Ok(resolve_override_ai_reconciliation(state.ledger.as_ref(), tenant, input).await)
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

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use async_graphql::{Request, Response, Value};
    use chrono::TimeZone;
    use finops_ledger::{InProcessLedger, RebuildOutcome};
    use serde_json::json;

    use super::*;
    use crate::{
        app::AppState,
        graphql::{schema::build_schema, types::JournalLineInput},
        realtime::RealtimeHub,
        vault::StubStore,
    };

    const TENANT: &str = "2b1a9e4c-0000-4000-8000-000000000001";
    const BANK_TRANSACTION: &str = "3c2b0f5d-0000-4000-8000-000000000009";
    const MATCHED_ENTITY: &str = "4d3c1a6e-0000-4000-8000-00000000000a";

    /// A ledger that records what it was asked to commit and answers with a
    /// fixed outcome.
    ///
    /// Recording the whole [`CommitCommand`] rather than asserting inside the
    /// double is what lets the pass-through tests inspect `raw_json_payload` as
    /// the ledger received it — the byte string, not a re-serialization of it.
    struct RecordingLedger {
        commands: Mutex<Vec<CommitCommand>>,
        outcome: CommitOutcome,
    }

    impl RecordingLedger {
        fn returning(outcome: CommitOutcome) -> Arc<Self> {
            Arc::new(Self {
                commands: Mutex::new(Vec::new()),
                outcome,
            })
        }

        fn accepting() -> Arc<Self> {
            Self::returning(CommitOutcome::accepted(1))
        }

        fn recorded(&self) -> Vec<CommitCommand> {
            self.commands
                .lock()
                .expect("the recording mutex is not poisoned")
                .clone()
        }

        fn only(&self) -> CommitCommand {
            let recorded = self.recorded();
            assert_eq!(recorded.len(), 1, "expected exactly one command");

            recorded
                .into_iter()
                .next()
                .expect("the length was just asserted")
        }
    }

    #[async_trait::async_trait]
    impl LedgerCore for RecordingLedger {
        async fn commit(&self, cmd: CommitCommand) -> CommitOutcome {
            self.commands
                .lock()
                .expect("the recording mutex is not poisoned")
                .push(cmd);

            self.outcome.clone()
        }

        async fn rebuild(&self, _tenant_id: &str, _aggregate_id: &str) -> RebuildOutcome {
            RebuildOutcome::default()
        }
    }

    fn context() -> TenantContext {
        TenantContext {
            user_id: "user-1".to_owned(),
            tenant_id: TENANT.to_owned(),
            schema_name: "tenant_a".to_owned(),
            scopes: ["ledger:write", "invoice:approve"]
                .iter()
                .map(|scope| (*scope).to_owned())
                .collect(),
        }
    }

    fn line(account: &str, debit: &str, credit: &str) -> JournalLineInput {
        JournalLineInput {
            account_number: account.to_owned(),
            debit_amount: debit.to_owned(),
            credit_amount: credit.to_owned(),
        }
    }

    fn journal_entry(lines: Vec<JournalLineInput>) -> JournalEntryInput {
        JournalEntryInput {
            description: "Manual posting".to_owned(),
            value_date: "2026-01-15".to_owned(),
            lines,
        }
    }

    fn override_input() -> ReconciliationOverrideInput {
        ReconciliationOverrideInput {
            bank_transaction_id: UuidScalar(
                Uuid::parse_str(BANK_TRANSACTION).expect("the fixture UUID parses"),
            ),
            matched_system_entity_id: UuidScalar(
                Uuid::parse_str(MATCHED_ENTITY).expect("the fixture UUID parses"),
            ),
            override_reason: "Operator confirmed match".to_owned(),
        }
    }

    fn payload_json(command: &CommitCommand) -> serde_json::Value {
        serde_json::from_str(&command.raw_json_payload).expect("the payload is JSON")
    }

    /// Builds a schema over a state carrying `ledger`, with no registry: these
    /// two commands touch no database, so the degraded state is the honest one
    /// to run them against.
    fn schema_over(ledger: Arc<dyn LedgerCore>) -> crate::graphql::FinopsSchema {
        build_schema(AppState::new(
            ledger,
            Arc::new(RealtimeHub::new()),
            Arc::new(StubStore::new()),
        ))
    }

    async fn run(schema: &crate::graphql::FinopsSchema, query: &str) -> Response {
        schema
            .execute(Request::new(query).data(Some(context())))
            .await
    }

    // -----------------------------------------------------------------------
    // Requirements 2.5 / 5.6: the amounts are the client's bytes.
    // -----------------------------------------------------------------------

    /// The strings a numeric round-trip would quietly alter: preserved leading
    /// zeros, a trailing zero beyond four places, an exponent form, a plus sign,
    /// and a value wider than `f64` can represent exactly.
    #[tokio::test]
    async fn every_amount_reaches_the_payload_byte_for_byte() {
        let amounts = [
            "0000012.50",
            "-0.0001",
            "1E5",
            "+7",
            "12345678901234567890.1234",
            "100.00000000",
            "0",
        ];
        let ledger = RecordingLedger::accepting();
        let lines: Vec<JournalLineInput> = amounts
            .iter()
            .map(|amount| line("1000-Cash", amount, amount))
            .collect();

        let status =
            resolve_book_manual_journal_entry(ledger.as_ref(), &context(), journal_entry(lines))
                .await;

        assert!(status.success);
        let payload = payload_json(&ledger.only());
        let carried = payload["lines"]
            .as_array()
            .expect("lines is a JSON array")
            .iter()
            .map(|entry| {
                let debit = entry["debit_amount"]
                    .as_str()
                    .expect("an amount crosses as a JSON string, never a number");
                let credit = entry["credit_amount"]
                    .as_str()
                    .expect("an amount crosses as a JSON string, never a number");
                assert_eq!(debit, credit, "both amounts carry the same input");

                debit.to_owned()
            })
            .collect::<Vec<_>>();

        assert_eq!(carried, amounts);
    }

    /// The payload keys and their order, as the Legacy `json.dumps` emitted them.
    #[test]
    fn the_payload_shape_matches_the_legacy_dictionary() {
        let payload = JournalEntryPayload::from(journal_entry(vec![line(
            "4000-Revenue",
            "0.0000",
            "100.0000",
        )]));

        assert_eq!(
            serialize_payload(&payload).expect("a payload of strings serializes"),
            r#"{"description":"Manual posting","value_date":"2026-01-15","lines":[{"account_number":"4000-Revenue","debit_amount":"0.0000","credit_amount":"100.0000"}]}"#
        );
    }

    /// An amount containing JSON metacharacters is escaped on the way in and
    /// decodes back to the client's exact bytes: escaping is a transport detail,
    /// not a change to the value.
    #[tokio::test]
    async fn an_amount_carrying_metacharacters_still_decodes_to_itself() {
        let hostile = "\"12.30\\\n\u{1f4b0}";
        let ledger = RecordingLedger::accepting();

        resolve_book_manual_journal_entry(
            ledger.as_ref(),
            &context(),
            journal_entry(vec![line("1000-Cash", hostile, "0")]),
        )
        .await;

        assert_eq!(
            payload_json(&ledger.only())["lines"][0]["debit_amount"],
            json!(hostile)
        );
    }

    #[tokio::test]
    async fn an_entry_with_no_lines_carries_an_empty_list() {
        let ledger = RecordingLedger::accepting();

        resolve_book_manual_journal_entry(ledger.as_ref(), &context(), journal_entry(Vec::new()))
            .await;

        assert_eq!(payload_json(&ledger.only())["lines"], json!([]));
    }

    // -----------------------------------------------------------------------
    // The command envelope.
    // -----------------------------------------------------------------------

    #[tokio::test]
    async fn the_journal_command_carries_the_frozen_name_and_the_acting_identity() {
        let ledger = RecordingLedger::accepting();

        resolve_book_manual_journal_entry(
            ledger.as_ref(),
            &context(),
            journal_entry(vec![line("1000-Cash", "100.0000", "0.0000")]),
        )
        .await;

        let command = ledger.only();
        assert_eq!(command.command_type, "BOOK_JOURNAL_ENTRY");
        assert_eq!(command.tenant_id, TENANT);
        assert_eq!(command.user_id, "user-1");
        assert_eq!(command.expected_version, 0);
        assert!(
            Uuid::parse_str(&command.aggregate_id).is_ok(),
            "the aggregate id is a UUID: {}",
            command.aggregate_id
        );
    }

    /// Each manual entry opens its own stream, which is what makes a constant
    /// `expected_version` of 0 correct.
    #[tokio::test]
    async fn each_entry_addresses_a_freshly_minted_aggregate() {
        let ledger = RecordingLedger::accepting();
        let entry = journal_entry(vec![line("1000-Cash", "1.0000", "0.0000")]);

        resolve_book_manual_journal_entry(ledger.as_ref(), &context(), entry.clone()).await;
        resolve_book_manual_journal_entry(ledger.as_ref(), &context(), entry).await;

        let recorded = ledger.recorded();
        assert_ne!(recorded[0].aggregate_id, recorded[1].aggregate_id);
    }

    #[tokio::test]
    async fn the_override_command_addresses_the_bank_transaction() {
        let ledger = RecordingLedger::accepting();

        let status =
            resolve_override_ai_reconciliation(ledger.as_ref(), &context(), override_input()).await;

        assert!(status.success);
        let command = ledger.only();
        assert_eq!(command.command_type, "RECONCILIATION_OVERRIDE");
        assert_eq!(command.aggregate_id, BANK_TRANSACTION);
        assert_eq!(command.tenant_id, TENANT);
        assert_eq!(command.expected_version, 0);
        assert_eq!(
            payload_json(&command),
            json!({
                "bank_transaction_id": BANK_TRANSACTION,
                "matched_system_entity_id": MATCHED_ENTITY,
                "override_reason": "Operator confirmed match",
                "user_id": "user-1",
            })
        );
    }

    // -----------------------------------------------------------------------
    // Requirement 6.20: every failure is `success: false`, never an error.
    // -----------------------------------------------------------------------

    #[tokio::test]
    async fn an_accepted_commit_reports_the_version_and_no_details() {
        let ledger = RecordingLedger::returning(CommitOutcome::accepted(42));

        let status = resolve_book_manual_journal_entry(
            ledger.as_ref(),
            &context(),
            journal_entry(vec![line("1000-Cash", "1.0000", "0.0000")]),
        )
        .await;

        assert_eq!(
            status,
            TransactionStatus {
                success: true,
                aggregate_version: 42,
                error_details: None,
            }
        );
    }

    /// The three failure shapes the Legacy client produced — a rejection, a
    /// deadline, an unreachable core — all arrive here as one thing: an outcome
    /// carrying details. Each must surface as `success: false` with those
    /// details and never as a raised error.
    #[tokio::test]
    async fn every_reported_failure_surfaces_as_a_non_null_error_details() {
        for details in [
            "expected_version -1 is out of range",
            "Ledger core request exceeded its 5s deadline",
            "Ledger core unreachable at localhost:50051",
        ] {
            let ledger = RecordingLedger::returning(CommitOutcome::rejected(details));

            let status = resolve_book_manual_journal_entry(
                ledger.as_ref(),
                &context(),
                journal_entry(vec![line("1000-Cash", "1.0000", "0.0000")]),
            )
            .await;

            assert!(!status.success);
            assert_eq!(status.aggregate_version, 0);
            assert_eq!(status.error_details.as_deref(), Some(details));
        }
    }

    /// A ledger that fails *without* saying why still yields a non-null
    /// `errorDetails`: the obligation is this resolver's, not the ledger's.
    #[test]
    fn a_silent_failure_is_still_given_details() {
        let status = transaction_status(CommitOutcome {
            success: false,
            aggregate_version: 0,
            error_details: None,
        });

        assert!(!status.success);
        assert_eq!(
            status.error_details.as_deref(),
            Some(UNREPORTED_FAILURE_DETAILS)
        );
        assert!(
            !UNREPORTED_FAILURE_DETAILS.is_empty(),
            "the substituted details must be non-empty as well as non-null"
        );
    }

    #[tokio::test]
    async fn a_failed_override_still_reports_a_timestamp() {
        let ledger = RecordingLedger::returning(CommitOutcome::rejected("ledger unavailable"));

        let status =
            resolve_override_ai_reconciliation(ledger.as_ref(), &context(), override_input()).await;

        assert!(!status.success);
        assert!(
            !status.reconciled_at.is_empty(),
            "reconciled_at is non-null on the failure path too"
        );
    }

    /// The whole promise, observed through the executor: a failing ledger
    /// produces a response with **no** GraphQL errors and `success: false` in the
    /// data. This is the shape `apps/web` reads a rejection from.
    #[tokio::test]
    async fn a_failing_ledger_produces_data_and_not_a_graphql_error() {
        let ledger = RecordingLedger::returning(CommitOutcome::rejected("ledger unavailable"));
        let schema = schema_over(ledger);

        let response = run(
            &schema,
            &format!(
                "mutation {{ bookManualJournalEntry(tenantId: \"{TENANT}\", input: {{ \
                 description: \"d\", valueDate: \"2026-01-15\", \
                 lines: [{{ accountNumber: \"1000\", debitAmount: \"1.0000\", \
                 creditAmount: \"0.0000\" }}] }}) \
                 {{ success aggregateVersion errorDetails }} }}"
            ),
        )
        .await;

        assert!(
            response.errors.is_empty(),
            "a command must never raise: {:?}",
            response.errors
        );
        let expected = Value::from_json(json!({
            "bookManualJournalEntry": {
                "success": false,
                "aggregateVersion": 0,
                "errorDetails": "ledger unavailable",
            }
        }))
        .expect("the expectation is a const value");
        assert_eq!(response.data, expected);
    }

    /// The same observation for the override, and against the *real* in-process
    /// ledger rather than a double: the perimeter accepts the override and
    /// performs no matching.
    #[tokio::test]
    async fn the_override_resolves_through_the_shipped_ledger() {
        let schema = schema_over(Arc::new(InProcessLedger::new()));

        let response = run(
            &schema,
            &format!(
                "mutation {{ overrideAiReconciliation(tenantId: \"{TENANT}\", input: {{ \
                 bankTransactionId: \"{BANK_TRANSACTION}\", \
                 matchedSystemEntityId: \"{MATCHED_ENTITY}\", \
                 overrideReason: \"Operator confirmed match\" }}) \
                 {{ success reconciledAt }} }}"
            ),
        )
        .await;

        assert!(response.errors.is_empty(), "{:?}", response.errors);
        let data = response.data.into_json().expect("the data is JSON");
        assert_eq!(data["overrideAiReconciliation"]["success"], json!(true));
        assert!(
            data["overrideAiReconciliation"]["reconciledAt"]
                .as_str()
                .is_some_and(|at| at.ends_with("+00:00")),
            "reconciledAt is a UTC ISO-8601 instant: {data}"
        );
    }

    // -----------------------------------------------------------------------
    // The timestamp rendering.
    // -----------------------------------------------------------------------

    #[test]
    fn a_timestamp_renders_the_way_python_isoformat_rendered_it() {
        let with_micros = Utc
            .with_ymd_and_hms(2026, 1, 2, 3, 4, 5)
            .single()
            .expect("the fixture instant is unambiguous")
            + chrono::TimeDelta::microseconds(123_456);
        assert_eq!(
            render_timestamp(with_micros),
            "2026-01-02T03:04:05.123456+00:00"
        );

        // Whole second: Python omitted the fractional part entirely.
        let whole_second = Utc
            .with_ymd_and_hms(2026, 1, 2, 3, 4, 5)
            .single()
            .expect("the fixture instant is unambiguous");
        assert_eq!(render_timestamp(whole_second), "2026-01-02T03:04:05+00:00");
    }

    /// chrono keeps nanoseconds; Python never had them. Sub-microsecond digits
    /// are truncated rather than rounded, which is what `isoformat()` would have
    /// shown for the same instant.
    #[test]
    fn sub_microsecond_precision_is_truncated_rather_than_rendered() {
        let with_nanos = Utc
            .with_ymd_and_hms(2026, 1, 2, 3, 4, 5)
            .single()
            .expect("the fixture instant is unambiguous")
            + chrono::TimeDelta::nanoseconds(1_999);

        assert_eq!(
            render_timestamp(with_nanos),
            "2026-01-02T03:04:05.000001+00:00"
        );
    }

    #[test]
    fn the_frozen_command_names_are_the_legacy_names() {
        assert_eq!(BOOK_JOURNAL_ENTRY_COMMAND, "BOOK_JOURNAL_ENTRY");
        assert_eq!(RECONCILIATION_OVERRIDE_COMMAND, "RECONCILIATION_OVERRIDE");
        assert_eq!(INITIAL_EXPECTED_VERSION, 0);
    }
}
