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

use crate::copilot::prompts::{AnswerWithGrounding, CategorizeTransaction, ScoreMatch};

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
    /// Advisory confidence in [0,1] of the BEST-ranked candidate — never money.
    pub match_confidence: Decimal,
    pub rationale: String,
    /// The chosen candidate description verbatim (None when no candidates).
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
        // Clone through the Deref chain (Predicted → WithReasoning → Output);
        // the wrapper types are not destructurable from outside dsir.
        let suggested_account = prediction.suggested_account.clone();
        let rationale = prediction.rationale.clone();
        let reasoning = prediction.reasoning.clone();
        Ok(SuggestionPrediction {
            suggested_account,
            rationale,
            reasoning,
        })
    }
}

use crate::copilot::prompts::{
    AnswerWithGroundingInput, CategorizeTransactionInput, ScoreMatchInput,
};
use dsir::PredictError;

/// Bank↔system match capability (Predict over ScoreMatch, ranked per candidate).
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
        candidates: &[String],
    ) -> Result<ReconciliationPrediction, PredictError> {
        // First strict-maximum wins (Python `>` comparison parity): ties keep
        // the earliest candidate.
        let mut best: Option<(usize, Decimal, String)> = None;
        for (index, candidate) in candidates.iter().enumerate() {
            let input = ScoreMatchInput {
                grounding: grounding.to_string(),
                bank_transaction: bank_transaction.to_string(),
                candidate_entity: candidate.to_string(),
            };
            let prediction = match &self.lm {
                Some(lm) => {
                    dsir::Predict::<ScoreMatch>::builder()
                        .lm(lm.clone())
                        .build()
                        .call(input)
                        .await?
                }
                None => dsir::Predict::<ScoreMatch>::new().call(input).await?,
            };
            let confidence = confidence_or_floor(&prediction.match_confidence);
            let rationale = prediction.rationale.clone();
            let better = match &best {
                None => true,
                Some((_, best_confidence, _)) => confidence > *best_confidence,
            };
            if better {
                best = Some((index, confidence, rationale));
            }
        }

        Ok(match best {
            Some((index, confidence, rationale)) => ReconciliationPrediction {
                match_confidence: confidence,
                rationale,
                matched_candidate: Some(candidates[index].clone()),
            },
            None => ReconciliationPrediction {
                match_confidence: Decimal::ZERO,
                rationale: "No candidate entity was available to match.".to_string(),
                matched_candidate: None,
            },
        })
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
        let prediction = self
            .inner
            .call(AnswerWithGroundingInput {
                grounding: grounding.to_string(),
                user_message: user_message.to_string(),
            })
            .await?;
        Ok(ChatPrediction {
            answer: prediction.answer.clone(),
            proposed_action: prediction.proposed_action.clone(),
        })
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
        fn reconciliation_module_ranks_candidates(
            grounding in "[a-z0-9 ,:-]{6,60}",
            bank_line in "[a-z0-9 ,:$-]{6,60}",
            c1 in "[a-z0-9 -]{3,30}",
            c2 in "[a-z0-9 -]{3,30}",
        ) {
            prop_assume!(c1 != c2);
            // First candidate scores 0.2000, second 0.9000 → second wins.
            let candidates = vec![c1.clone(), c2.clone()];
            let lm = futures_block_on(scripted_lm(&[
                &format!(
                    "{}{}[[ ## completed ## ]]",
                    field_section("match_confidence", "0.2"),
                    field_section("rationale", "weak"),
                ),
                &format!(
                    "{}{}[[ ## completed ## ]]",
                    field_section("match_confidence", "0.9"),
                    field_section("rationale", "strong"),
                ),
            ]));
            let out = futures_block_on(
                ReconciliationModule::with_lm(lm)
                    .forward(&grounding, &bank_line, &candidates),
            )
            .expect("parses");
            prop_assert_eq!(out.matched_candidate.as_deref(), Some(c2.as_str()));
            prop_assert_eq!(out.match_confidence, Decimal::from_str("0.9").unwrap());

            // Tie keeps the EARLIEST candidate (Python `>` parity).
            let lm_tie = futures_block_on(scripted_lm(&[
                &format!(
                    "{}{}[[ ## completed ## ]]",
                    field_section("match_confidence", "0.5"),
                    field_section("rationale", "a"),
                ),
                &format!(
                    "{}{}[[ ## completed ## ]]",
                    field_section("match_confidence", "0.5"),
                    field_section("rationale", "b"),
                ),
            ]));
            let out_tie = futures_block_on(
                ReconciliationModule::with_lm(lm_tie)
                    .forward(&grounding, &bank_line, &candidates),
            )
            .expect("parses");
            prop_assert_eq!(out_tie.matched_candidate.as_deref(), Some(c1.as_str()));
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

            let r_resp = format!(
                "{}{}[[ ## completed ## ]]",
                field_section("match_confidence", "0.75"),
                field_section("rationale", "close"),
            );
            let r_lm = scripted_lm(&[r_resp.as_str()]).await;
            let r_candidates = vec!["invoice 42".to_string()];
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
