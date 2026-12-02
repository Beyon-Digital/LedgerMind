//! Composable dsir modules realizing each copilot capability.
//!
//! Port of `finops_api.copilot.modules`: prebuilt dsir predictors composed so
//! every declared output field is produced from the declared inputs:
//!
//! * [`SuggestionModule`] wraps [`dsir::ChainOfThought`] over
//!   `CategorizeTransaction`.
//! * [`ReconciliationModule`] wraps [`dsir::Predict`] over `ScoreMatch`,
//!   scoring each candidate and ranking them (advisory confidence only).
//! * [`ChatModule`] wraps [`dsir::ReAct`] over `AnswerWithGrounding`
//!   (read-only posture: the model may consult only the supplied grounding).
//!
//! Modules reference the LM abstractly: production uses the process-wide
//! configured LM; tests inject per-module LMs via `with_lm` — swapping
//! providers changes no module definition (Requirement 2.4/11 posture).

use rust_decimal::Decimal;
use std::str::FromStr;
use uuid::Uuid;

use crate::copilot::prompts::{AnswerWithGrounding, CategorizeTransaction, RankCandidates};

/// Bounded retries for interactive module calls: hosted/OpenAI-compatible
/// providers (`openrouter`-class routers especially) fan a request out to
/// upstream providers that flake individually — free-tier models also emit
/// slightly-malformed signature markup (`[[ ## thought ]]` without the
/// closing `##`), so Parse failures dominate on cheap tiers. A terminal
/// "LLM call failed" on the first transient error makes the copilot
/// unusable. `dsir`'s own [`dsir::PredictError::is_retryable`] marks Lm
/// (provider/transport) and Parse (bad upstream answer) as retryable;
/// Conversion is a code/schema bug and returns at once.
pub const LM_MAX_ATTEMPTS: u32 = 5;

/// Call `call` until it succeeds, returns a non-retryable error, or exhausts
/// `LM_MAX_ATTEMPTS`, with a short linear backoff between tries.
pub async fn retry_transient<T, E: std::fmt::Debug, Fut>(
    is_retryable: impl Fn(&E) -> bool,
    mut call: impl FnMut() -> Fut,
) -> Result<T, E>
where
    Fut: std::future::Future<Output = Result<T, E>>,
{
    let mut attempt = 0u32;
    loop {
        match call().await {
            Err(e) if is_retryable(&e) && attempt + 1 < LM_MAX_ATTEMPTS => {
                attempt += 1;
                tracing::warn!(
                    target: "copilot::lm",
                    "copilot LM call failed transiently (attempt {attempt}/{LM_MAX_ATTEMPTS}): {e:?}"
                );
                tokio::time::sleep(std::time::Duration::from_millis(400 * u64::from(attempt)))
                    .await;
            }
            out => return out,
        }
    }
}

/// A suggestion module's prediction (every declared output + CoT reasoning).
#[derive(Debug, Clone, PartialEq)]
pub struct SuggestionPrediction {
    pub suggested_account: String,
    pub rationale: String,
    pub reasoning: String,
}

/// The reconciliation ranking outcome.
#[derive(Debug, Clone, PartialEq)]
pub struct ReconciliationPrediction {
    /// Advisory confidence in [0,1] of the ranked candidate — never money.
    pub match_confidence: Decimal,
    pub rationale: String,
    /// The winning candidate_id ONLY when it appears verbatim in the supplied
    /// list — an unknown/malformed id yields None (no positional fallback).
    pub matched_candidate_id: Option<String>,
    /// The matched candidate's description verbatim (None when no match).
    pub matched_candidate: Option<String>,
}

/// A chat turn's prediction.
#[derive(Debug, Clone, PartialEq)]
pub struct ChatPrediction {
    pub answer: String,
    pub proposed_action: String,
}

fn confidence_or_floor(value: &str) -> Decimal {
    // Tolerant coercion (mirrors `_as_confidence`): non-numeric ranks lowest
    // so it never wins a comparison. Clamped to [0, 1].
    let parsed = Decimal::from_str(value.trim()).unwrap_or(Decimal::ZERO);
    if parsed < Decimal::ZERO {
        Decimal::ZERO
    } else if parsed > Decimal::ONE {
        Decimal::ONE
    } else {
        parsed
    }
}

/// Advisory categorization capability (ChainOfThought over CategorizeTransaction).
pub struct SuggestionModule {
    lm: Option<dsir::LM>,
}

impl Default for SuggestionModule {
    fn default() -> Self {
        Self::new()
    }
}

impl SuggestionModule {
    pub fn new() -> Self {
        Self { lm: None }
    }

    /// Inject an explicit LM (tests); None defers to the configured global.
    pub fn with_lm(lm: dsir::LM) -> Self {
        Self { lm: Some(lm) }
    }

    pub async fn forward(
        &self,
        grounding: &str,
        transaction_text: &str,
    ) -> Result<SuggestionPrediction, dsir::PredictError> {
        Ok(self
            .forward_with_usage(grounding, transaction_text)
            .await?
            .0)
    }

    /// [`Self::forward`] plus the provider's token usage for the call, so the
    /// caller can meter it.
    pub async fn forward_with_usage(
        &self,
        grounding: &str,
        transaction_text: &str,
    ) -> Result<(SuggestionPrediction, dsir::LmUsage), dsir::PredictError> {
        // Untrusted text rides ONLY as the declared data field (Req 10.1).
        let prediction = match &self.lm {
            Some(lm) => {
                dsir::ChainOfThought::<CategorizeTransaction>::builder()
                    .lm(lm.clone())
                    .build()
                    .call(CategorizeTransactionInput {
                        grounding: grounding.to_string(),
                        transaction_text: transaction_text.to_string(),
                    })
                    .await?
            }
            None => {
                dsir::ChainOfThought::<CategorizeTransaction>::new()
                    .call(CategorizeTransactionInput {
                        grounding: grounding.to_string(),
                        transaction_text: transaction_text.to_string(),
                    })
                    .await?
            }
        };
        let usage = prediction.metadata().lm_usage.clone();
        // Clone through the Deref chain (Predicted → WithReasoning → Output);
        // the wrapper types are not destructurable from outside dsir.
        let suggested_account = prediction.suggested_account.clone();
        let rationale = prediction.rationale.clone();
        let reasoning = prediction.reasoning.clone();
        Ok((
            SuggestionPrediction {
                suggested_account,
                rationale,
                reasoning,
            },
            usage,
        ))
    }
}

use crate::copilot::prompts::{
    AnswerWithGroundingInput, CategorizeTransactionInput, RankCandidatesInput,
};
use dsir::PredictError;

/// Hard bound on the candidates sent to one ranking call — the list is
/// generated deterministically upstream, then truncated here so the prompt
/// stays bounded.
pub const MAX_RANKED_CANDIDATES: usize = 50;

/// Bank↔system match capability: ONE bounded ranking call over a
/// deterministic candidate list, addressed by stable candidate ids.
pub struct ReconciliationModule {
    lm: Option<dsir::LM>,
}

impl Default for ReconciliationModule {
    fn default() -> Self {
        Self::new()
    }
}

impl ReconciliationModule {
    pub fn new() -> Self {
        Self { lm: None }
    }

    pub fn with_lm(lm: dsir::LM) -> Self {
        Self { lm: Some(lm) }
    }

    pub async fn forward(
        &self,
        grounding: &str,
        bank_transaction: &str,
        candidates: &[(Uuid, String)],
    ) -> Result<ReconciliationPrediction, PredictError> {
        Ok(self
            .forward_with_usage(grounding, bank_transaction, candidates)
            .await?
            .0)
    }

    /// [`Self::forward`] plus the provider's token usage for the call.
    pub async fn forward_with_usage(
        &self,
        grounding: &str,
        bank_transaction: &str,
        candidates: &[(Uuid, String)],
    ) -> Result<(ReconciliationPrediction, dsir::LmUsage), PredictError> {
        if candidates.is_empty() {
            return Ok((
                ReconciliationPrediction {
                    match_confidence: Decimal::ZERO,
                    rationale: "No candidate entity was available to match.".to_string(),
                    matched_candidate_id: None,
                    matched_candidate: None,
                },
                dsir::LmUsage::default(),
            ));
        }
        let bounded: Vec<&(Uuid, String)> = candidates.iter().take(MAX_RANKED_CANDIDATES).collect();
        // Deterministic rendering: "<uuid> :: <description>", one per line.
        let rendered = bounded
            .iter()
            .map(|(id, description)| format!("{id} :: {}", description.replace('\n', " ").trim()))
            .collect::<Vec<_>>()
            .join("\n");
        let input = RankCandidatesInput {
            grounding: grounding.to_string(),
            bank_transaction: bank_transaction.to_string(),
            candidates: rendered,
        };
        let prediction = match &self.lm {
            Some(lm) => {
                dsir::Predict::<RankCandidates>::builder()
                    .lm(lm.clone())
                    .build()
                    .call(input)
                    .await?
            }
            None => dsir::Predict::<RankCandidates>::new().call(input).await?,
        };
        let usage = prediction.metadata().lm_usage.clone();
        let candidate_id = prediction.candidate_id.trim();
        // Id-based resolution only: the returned id must appear verbatim in
        // the candidate list; anything else is no match (never candidate 0).
        let matched = bounded
            .iter()
            .find(|(id, _)| id.to_string() == candidate_id);
        Ok((
            ReconciliationPrediction {
                match_confidence: confidence_or_floor(&prediction.match_confidence),
                rationale: prediction.rationale.clone(),
                matched_candidate_id: matched.map(|(id, _)| id.to_string()),
                matched_candidate: matched.map(|(_, description)| description.clone()),
            },
            usage,
        ))
    }
}

/// Conversational capability (ReAct over AnswerWithGrounding, read-only).
pub struct ChatModule {
    inner: dsir::ReAct<AnswerWithGrounding>,
}

impl ChatModule {
    pub fn new() -> Self {
        Self {
            inner: dsir::ReAct::<AnswerWithGrounding>::builder()
                .max_steps(6)
                .build(),
        }
    }

    pub fn with_lm(lm: dsir::LM) -> Self {
        Self {
            inner: dsir::ReAct::<AnswerWithGrounding>::builder()
                .max_steps(6)
                .lm(lm)
                .build(),
        }
    }

    pub async fn forward(
        &self,
        grounding: &str,
        user_message: &str,
    ) -> Result<ChatPrediction, PredictError> {
        Ok(self.forward_with_usage(grounding, user_message).await?.0)
    }

    /// [`Self::forward`] plus the provider's token usage for the call.
    pub async fn forward_with_usage(
        &self,
        grounding: &str,
        user_message: &str,
    ) -> Result<(ChatPrediction, dsir::LmUsage), PredictError> {
        let prediction = self
            .inner
            .call(AnswerWithGroundingInput {
                grounding: grounding.to_string(),
                user_message: user_message.to_string(),
            })
            .await?;
        let usage = prediction.metadata().lm_usage.clone();
        Ok((
            ChatPrediction {
                answer: prediction.answer.clone(),
                proposed_action: prediction.proposed_action.clone(),
            },
            usage,
        ))
    }
}

impl Default for ChatModule {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use rig::completion::AssistantContent;
    use std::sync::atomic::{AtomicU32, Ordering};

    #[tokio::test]
    async fn retry_transient_retries_until_success() {
        let calls = AtomicU32::new(0);
        let out: Result<u32, u32> = retry_transient(
            |_| true,
            || {
                calls.fetch_add(1, Ordering::SeqCst);
                async {
                    if calls.load(Ordering::SeqCst) < 3 {
                        Err(9)
                    } else {
                        Ok(7)
                    }
                }
            },
        )
        .await;
        assert_eq!(out, Ok(7));
        assert_eq!(calls.load(Ordering::SeqCst), 3);
    }

    #[tokio::test]
    async fn retry_transient_stops_at_max_attempts() {
        let calls = AtomicU32::new(0);
        let out: Result<u32, u32> = retry_transient(
            |_| true,
            || {
                calls.fetch_add(1, Ordering::SeqCst);
                async { Err(1) }
            },
        )
        .await;
        assert_eq!(out, Err(1));
        assert_eq!(calls.load(Ordering::SeqCst), LM_MAX_ATTEMPTS);
    }

    #[tokio::test]
    async fn retry_transient_never_retries_non_retryable() {
        let calls = AtomicU32::new(0);
        let out: Result<u32, u32> = retry_transient(
            |e: &u32| *e != 42,
            || {
                calls.fetch_add(1, Ordering::SeqCst);
                async { Err(42) }
            },
        )
        .await;
        assert_eq!(out, Err(42));
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    fn config() -> ProptestConfig {
        ProptestConfig::with_cases(128)
    }

    /// A scripted Test LM serving one text response per call, in order.
    /// Case-1 build against an unreachable local endpoint: no env vars, no I/O;
    /// `LM::with_client` then swaps in the network-free Test model.
    async fn scripted_lm(responses: &[&str]) -> dsir::LM {
        let model = dsir::TestCompletionModel::new([]);
        for r in responses {
            model.push_response(AssistantContent::text(*r));
        }
        let base = dsir::LM::builder()
            .base_url("http://127.0.0.1:9".to_string())
            .api_key("unused".to_string())
            .build()
            .await
            .expect("dummy case-1 lm builds");
        base.with_client(dsir::LMClient::Test(model))
            .await
            .expect("test client injects")
    }

    // Local minimal block_on (tokio dep already present).
    fn futures_block_on<F: std::future::Future>(fut: F) -> F::Output {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("rt")
            .block_on(fut)
    }

    fn field_section(field: &str, value: &str) -> String {
        format!("[[ ## {field} ## ]]\n{value}\n\n")
    }

    // Property 19: signature conformance/composition — every declared output
    // field of each capability module is produced from the declared inputs:
    // CoT returns reasoning+suggested_account+rationale; Predict scores and
    // ranks candidates (strict-max, first tie wins); ReAct composes an action
    // step plus extract step into answer+proposed_action.
    // Validates: Requirement 11.5 (conformance half)
    proptest! {
        #![proptest_config(config())]

        #[test]
        fn suggestion_module_produces_every_declared_output(
            grounding in "[a-z0-9 ,:/=-]{8,80}",
            transaction in "[a-z0-9 ,:'!()-]{8,80}",
            account in "[A-Z0-9]{1,8}([ ][A-Z0-9]{1,8}){0,3}",
            rationale in "[a-z0-9]{1,10}([ ,.-][a-z0-9]{1,10}){0,5}",
        ) {
            let lm = futures_block_on(scripted_lm(&[&format!(
                "{}{}{}[[ ## completed ## ]]",
                field_section("reasoning", "chain"),
                field_section("suggested_account", &account),
                field_section("rationale", &rationale),
            )]));
            let out = futures_block_on(
                SuggestionModule::with_lm(lm).forward(&grounding, &transaction),
            )
            .expect("parses");
            prop_assert_eq!(out.suggested_account, account);
            prop_assert_eq!(out.rationale, rationale);
            prop_assert_eq!(out.reasoning, "chain");
        }

        #[test]
        fn reconciliation_module_ranks_by_candidate_id(
            grounding in "[a-z0-9 ,:-]{6,60}",
            bank_line in "[a-z0-9 ,:$-]{6,60}",
            c1 in "[a-z0-9 -]{3,30}",
            c2 in "[a-z0-9 -]{3,30}",
        ) {
            prop_assume!(c1 != c2);
            let id1 = Uuid::new_v4();
            let id2 = Uuid::new_v4();
            let candidates = vec![(id1, c1.clone()), (id2, c2.clone())];
            // The model names the SECOND candidate's id → it wins.
            let lm = futures_block_on(scripted_lm(&[
                &format!(
                    "{}{}{}[[ ## completed ## ]]",
                    field_section("candidate_id", &id2.to_string()),
                    field_section("match_confidence", "0.9"),
                    field_section("rationale", "strong"),
                ),
            ]));
            let out = futures_block_on(
                ReconciliationModule::with_lm(lm)
                    .forward(&grounding, &bank_line, &candidates),
            )
            .expect("parses");
            let expected_id = id2.to_string();
            prop_assert_eq!(out.matched_candidate_id.as_deref(), Some(expected_id.as_str()));
            prop_assert_eq!(out.matched_candidate.as_deref(), Some(c2.as_str()));
            prop_assert_eq!(out.match_confidence, Decimal::from_str("0.9").unwrap());
        }

        #[test]
        fn reconciliation_module_unknown_id_is_no_match(
            grounding in "[a-z0-9 ,:-]{6,60}",
            bank_line in "[a-z0-9 ,:$-]{6,60}",
            c1 in "[a-z0-9 -]{3,30}",
            bogus in "[a-f0-9-]{3,30}",
        ) {
            let id1 = Uuid::new_v4();
            let candidates = vec![(id1, c1.clone())];
            // An id not on the candidate list (or malformed junk) resolves
            // to NO match — never the first candidate.
            for returned in [bogus.as_str(), "not-a-uuid", ""] {
                let lm = futures_block_on(scripted_lm(&[
                    &format!(
                        "{}{}{}[[ ## completed ## ]]",
                        field_section("candidate_id", returned),
                        field_section("match_confidence", "0.9"),
                        field_section("rationale", "guessing"),
                    ),
                ]));
                let out = futures_block_on(
                    ReconciliationModule::with_lm(lm)
                        .forward(&grounding, &bank_line, &candidates),
                )
                .expect("parses");
                prop_assert!(out.matched_candidate_id.is_none());
                prop_assert!(out.matched_candidate.is_none());
            }
        }

        #[test]
        fn chat_module_composes_action_and_extract_steps(
            grounding in "[a-z0-9 ,-]{6,60}",
            message in "[a-z0-9 ?!'-]{6,60}",
            answer in "[a-z0-9 ,.-]{4,60}",
            proposed in "(NONE|bookManualJournalEntry)",
        ) {
            let lm = futures_block_on(scripted_lm(&[
                // Step 1: ReAct action step — immediate terminal action.
                &format!(
                    "{}{}{}[[ ## completed ## ]]",
                    field_section("thought", "decide"),
                    field_section("action", "finish"),
                    field_section("action_input", "done"),
                ),
                // Step 2: extract step — single nested `output` class field,
                // scripted as its JSON serialization.
                &format!(
                    "{}[[ ## completed ## ]]",
                    field_section(
                        "output",
                        &serde_json::json!({
                            "answer": answer,
                            "proposed_action": proposed,
                        })
                        .to_string()
                    ),
                ),
            ]));
            let out = futures_block_on(ChatModule::with_lm(lm).forward(&grounding, &message))
                .expect("composes");
            prop_assert_eq!(out.answer, answer);
            prop_assert_eq!(out.proposed_action, proposed);
        }
    }

    // Property 22 (determinism half): identical scripts + identical inputs ⇒
    // byte-identical prediction sequences across all three capabilities.
    // Validates: Requirement 11.5 (determinism half)
    #[tokio::test]
    async fn identical_scripts_yield_identical_sequences() {
        async fn run_once() -> (
            SuggestionPrediction,
            ReconciliationPrediction,
            ChatPrediction,
        ) {
            let s_resp = format!(
                "{}{}{}[[ ## completed ## ]]",
                field_section("reasoning", "think"),
                field_section("suggested_account", "6000 Office"),
                field_section("rationale", "supplies"),
            );
            let s_lm = scripted_lm(&[s_resp.as_str()]).await;
            let s_module = SuggestionModule::with_lm(s_lm);
            let s = s_module.forward("g", "t");

            // Fixed id: both runs must produce byte-identical predictions.
            let r_id = Uuid::parse_str("000b770f-c351-ba41-dd96-400ba778e2d9").expect("valid uuid");
            let r_resp = format!(
                "{}{}{}[[ ## completed ## ]]",
                field_section("candidate_id", &r_id.to_string()),
                field_section("match_confidence", "0.75"),
                field_section("rationale", "close"),
            );
            let r_lm = scripted_lm(&[r_resp.as_str()]).await;
            let r_candidates = vec![(r_id, "invoice 42".to_string())];
            let r_module = ReconciliationModule::with_lm(r_lm);
            let r = r_module.forward("g", "b", &r_candidates);

            let c_step1 = format!(
                "{}{}{}[[ ## completed ## ]]",
                field_section("thought", "t"),
                field_section("action", "finish"),
                field_section("action_input", "x"),
            );
            let c_step2 = format!(
                "{}[[ ## completed ## ]]",
                field_section(
                    "output",
                    &serde_json::json!({
                        "answer": "ans",
                        "proposed_action": "NONE",
                    })
                    .to_string()
                ),
            );
            let c_lm = scripted_lm(&[c_step1.as_str(), c_step2.as_str()]).await;
            let c_module = ChatModule::with_lm(c_lm);
            let c = c_module.forward("g", "m");

            (s.await.unwrap(), r.await.unwrap(), c.await.unwrap())
        }

        let first = run_once().await;
        let second = run_once().await;
        assert_eq!(first, second);
    }
}
