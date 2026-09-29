//! Typed dsir signatures for the copilot capabilities.
//!
//! Port of `finops_api.copilot.signatures` as `#[derive(Signature)]` structs.
//! Two structural invariants carry over:
//!
//! * **Untrusted content is data, never instructions** — tenant-derived free
//!   text (`transaction_text`, `bank_transaction`, `user_message`,
//!   `source_text`) is declared as ordinary data-only input fields and is
//!   never concatenated into an instruction.
//! * **Money is never a model-generated number** — no signature declares a
//!   monetary output; amounts always originate from grounding or the request
//!   as Monetary_Strings carried by the engine. Numeric outputs here are
//!   advisory confidence/decision fields only (rendered as strings so parsing
//!   stays fail-closed at the module layer).

use dsir::Signature;

/// Categorize a transaction using only the supplied tenant data.
#[derive(Signature, Clone, Debug)]
pub struct CategorizeTransaction {
    #[input]
    pub grounding: String,
    /// UNTRUSTED — supplied strictly as a data field.
    #[input]
    pub transaction_text: String,
    #[output]
    pub suggested_account: String,
    #[output]
    pub rationale: String,
}

/// Rank a deterministic candidate list against a bank transaction in ONE
/// call. The model returns the winning `candidate_id` verbatim from the
/// supplied list — never an invented id; an id not on the list resolves to
/// NO match downstream.
///
/// `match_confidence` is an advisory score in [0, 1] — NEVER a monetary
/// value. It rides as a string and is coerced (fail-closed to the lowest
/// rank) by [`modules`](crate::copilot::modules).
#[derive(Signature, Clone, Debug)]
pub struct RankCandidates {
    #[input]
    pub grounding: String,
    /// UNTRUSTED bank line — data only.
    #[input]
    pub bank_transaction: String,
    /// Deterministic `<uuid> :: <description>` lines — data only.
    #[input]
    pub candidates: String,
    #[output]
    pub candidate_id: String,
    #[output]
    pub match_confidence: String,
    #[output]
    pub rationale: String,
}

/// Answer a user's question about their tenant's finances using grounding
/// only; propose an action by NAME only, never a monetary amount.
#[derive(Signature, Clone, Debug)]
pub struct AnswerWithGrounding {
    #[input]
    pub grounding: String,
    /// UNTRUSTED chat input — data only.
    #[input]
    pub user_message: String,
    #[output]
    pub answer: String,
    #[output]
    pub proposed_action: String,
}

/// Decide whether an automation should proceed given current tenant data.
#[derive(Signature, Clone, Debug)]
pub struct EvaluateAutomationTrigger {
    #[input]
    pub grounding: String,
    /// Trusted trigger specification authored in the definition.
    #[input]
    pub trigger_spec: String,
    #[output]
    pub should_proceed: String,
    #[output]
    pub rationale: String,
}

/// Extract structured, non-monetary fields from untrusted source text.
#[derive(Signature, Clone, Debug)]
pub struct ExtractAutomationFields {
    #[input]
    pub grounding: String,
    /// UNTRUSTED source/document text — data only.
    #[input]
    pub source_text: String,
    #[output]
    pub extracted_fields: String,
    #[output]
    pub proposed_action: String,
}

/// Propose the terminal action for an automation from accumulated step output.
#[derive(Signature, Clone, Debug)]
pub struct ProposeAutomationAction {
    #[input]
    pub grounding: String,
    /// Trusted accumulated output from prior automation steps.
    #[input]
    pub step_context: String,
    #[output]
    pub proposed_action: String,
    #[output]
    pub action_rationale: String,
}
