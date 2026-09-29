//! Deterministic, network-free evaluation harness for copilot capabilities.
//!
//! Port of `finops_api.copilot.eval_harness` onto dsir's Evaluate: runs one
//! capability over a FIXED list of labeled examples under a scripted
//! `TestCompletionModel` and reports produced-vs-expected field comparisons.
//!
//! * **Network-free by construction** — the harness requires the module to be
//!   built against an injected Test client; it never touches a live provider.
//! * **Deterministic** — examples evaluate in input order with exact
//!   equality; re-running over the same script yields an equal report
//!   (Requirement 11.5 posture).

use rust_decimal::Decimal;

use crate::copilot::modules::{ChatModule, ReconciliationModule, SuggestionModule};

/// One labeled evaluation example: module inputs + expected outputs (subset).
#[derive(Debug, Clone)]
pub struct LabeledExample {
    pub name: String,
    pub grounding: String,
    /// The capability-specific free-text/data inputs.
    pub transaction_text: Option<String>,
    pub bank_transaction: Option<String>,
    pub candidates: Vec<String>,
    pub user_message: Option<String>,
    pub expected_suggested_account: Option<String>,
    pub expected_rationale: Option<String>,
    pub expected_confidence: Option<Decimal>,
    pub expected_answer: Option<String>,
    pub expected_proposed_action: Option<String>,
}

impl LabeledExample {
    fn label(&self, index: usize) -> String {
        if self.name.is_empty() {
            // Deterministic fallback label (positional index parity).
            index.to_string()
        } else {
            self.name.clone()
        }
    }
}

/// Per-example comparison of produced vs expected output fields.
#[derive(Debug, Clone, PartialEq)]
pub struct ExampleResult {
    pub name: String,
    pub field_matches: Vec<(String, bool)>,
    pub matched: bool,
}

/// Aggregate report over the evaluated examples.
#[derive(Debug, Clone, PartialEq)]
pub struct EvalReport {
    pub results: Vec<ExampleResult>,
    pub passed: usize,
    pub total: usize,
}

impl EvalReport {
    pub fn all_passed(&self) -> bool {
        self.total > 0 && self.passed == self.total
    }

    /// Deterministic, credential-free summary line.
    pub fn summary(&self) -> String {
        format!("{}/{} examples matched", self.passed, self.total)
    }
}

fn record(results: &mut Vec<ExampleResult>, label: &str, checks: Vec<(String, bool)>) -> bool {
    let matched = checks.iter().all(|(_, ok)| *ok);
    results.push(ExampleResult {
        name: label.to_string(),
        field_matches: checks,
        matched,
    });
    matched
}

fn eq_opt(actual: &Option<String>, expected: &Option<String>) -> bool {
    match (actual, expected) {
        (Some(a), Some(e)) => a == e,
        (None, None) => true,
        _ => false,
    }
}

/// Evaluate the suggestion capability over labeled examples.
pub async fn evaluate_suggestion(
    module: &SuggestionModule,
    examples: &[LabeledExample],
) -> EvalReport {
    let mut results = Vec::with_capacity(examples.len());
    let mut passed = 0usize;
    for (index, example) in examples.iter().enumerate() {
        let produced = module
            .forward(
                &example.grounding,
                example.transaction_text.as_deref().unwrap_or_default(),
            )
            .await;
        let label = example.label(index);
        let matched = match produced {
            Ok(prediction) => record(
                &mut results,
                &label,
                vec![
                    (
                        "suggested_account".to_string(),
                        eq_opt(
                            &Some(prediction.suggested_account),
                            &example.expected_suggested_account,
                        ),
                    ),
                    (
                        "rationale".to_string(),
                        eq_opt(&Some(prediction.rationale), &example.expected_rationale),
                    ),
                ],
            ),
            Err(_) => record(&mut results, &label, vec![("output".to_string(), false)]),
        };
        if matched {
            passed += 1;
        }
    }
    EvalReport {
        results,
        passed,
        total: examples.len(),
    }
}

/// Evaluate the reconciliation capability over labeled examples.
pub async fn evaluate_reconciliation(
    module: &ReconciliationModule,
    examples: &[LabeledExample],
) -> EvalReport {
    let mut results = Vec::with_capacity(examples.len());
    let mut passed = 0usize;
    for (index, example) in examples.iter().enumerate() {
        // Deterministic candidate ids (position-derived) so a scripted model
        // can name a candidate_id reproducibly across runs.
        let candidates: Vec<(uuid::Uuid, String)> = example
            .candidates
            .iter()
            .enumerate()
            .map(|(i, description)| (uuid::Uuid::from_u128(i as u128 + 1), description.clone()))
            .collect();
        let outcome = module
            .forward(
                &example.grounding,
                example.bank_transaction.as_deref().unwrap_or_default(),
                &candidates,
            )
            .await;
        let label = example.label(index);
        let matched = match outcome {
            Ok(prediction) => {
                let confidence_ok = match example.expected_confidence {
                    Some(expected) => prediction.match_confidence == expected,
                    None => true,
                };
                let rationale_ok = eq_opt(&Some(prediction.rationale), &example.expected_rationale);
                let candidate_ok = match &example.expected_proposed_action {
                    Some(expected_candidate) => prediction
                        .matched_candidate
                        .as_deref()
                        .map(|c| c == expected_candidate)
                        .unwrap_or(false),
                    None => true,
                };
                record(
                    &mut results,
                    &label,
                    vec![
                        ("match_confidence".to_string(), confidence_ok),
                        ("rationale".to_string(), rationale_ok),
                        ("matched_candidate".to_string(), candidate_ok),
                    ],
                )
            }
            Err(_) => record(&mut results, &label, vec![("output".to_string(), false)]),
        };
        if matched {
            passed += 1;
        }
    }
    EvalReport {
        results,
        passed,
        total: examples.len(),
    }
}

/// Evaluate the chat capability over labeled examples.
pub async fn evaluate_chat(module: &ChatModule, examples: &[LabeledExample]) -> EvalReport {
    let mut results = Vec::with_capacity(examples.len());
    let mut passed = 0usize;
    for (index, example) in examples.iter().enumerate() {
        let outcome = module
            .forward(
                &example.grounding,
                example.user_message.as_deref().unwrap_or_default(),
            )
            .await;
        let label = example.label(index);
        let matched = match outcome {
            Ok(prediction) => record(
                &mut results,
                &label,
                vec![
                    (
                        "answer".to_string(),
                        eq_opt(&Some(prediction.answer), &example.expected_answer),
                    ),
                    (
                        "proposed_action".to_string(),
                        eq_opt(
                            &Some(prediction.proposed_action),
                            &example.expected_proposed_action,
                        ),
                    ),
                ],
            ),
            Err(_) => record(&mut results, &label, vec![("output".to_string(), false)]),
        };
        if matched {
            passed += 1;
        }
    }
    EvalReport {
        results,
        passed,
        total: examples.len(),
    }
}
