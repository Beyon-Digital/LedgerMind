//! The live model eval adapter (Phase 2e-6, requirement 5.2): the
//! [`ModelAdapter`] that asks the platform's configured model each eval case,
//! with no tools, under the per-case timeout the driver gives it.
//!
//! A case is asked only when every check passes, in this order; the first
//! that fails refuses, and the driver ends the run FAILED with that reason
//! (never a stuck row):
//!
//!   1. `eval_live_not_enabled_for_tenant`: the workspace that queued the run
//!      is not on the worker's allowlist ([`EVAL_LIVE_TENANTS_ENV`]), or the
//!      job predates the input carrying the workspace;
//!   2. `eval_provider_unconfigured`: no platform provider resolves, or it is
//!      of a kind the models endpoint does not advertise;
//!   3. `eval_provider_mismatch`: the run's provider is not the kind `GET
//!      /api/v1/copilot/models` publishes as `provider_id`
//!      (`copilot::lm::provider_kind`), so a provider swapped between slices
//!      stops the run instead of answering for another model;
//!   4. `eval_model_not_in_catalog`: the run's model is not in the provider's
//!      catalog;
//!   5. `eval_case_question_missing`: the case has no question (registration
//!      requires one, so only a corrupted row can hit this);
//!   6. `eval_model_build_failed`: the model cannot be built from the
//!      settings that were checked.
//!
//! Before the model is built, a case whose prompt estimate ([`prompt_estimate`])
//! leaves no token of the run's remaining envelope for an answer is not asked
//! ([`AdapterError::OverBudget`]): the run ends BUDGET_EXHAUSTED.
//!
//! The worker binds this adapter only when [`EVAL_LIVE_ENV`] is on, and
//! refuses every run with `eval_lease_too_short` when the worker's lease
//! (`FINANCE_WORKER_LEASE_MS`) is below [`EVAL_MIN_LIVE_LEASE_MS`], or with
//! `eval_live_tenants_invalid` when the allowlist does not parse (see
//! `finance::jobs::compose::eval_adapter_for`). With the flag off every run
//! ends `eval_model_unbound`.
//!
//! Spend: the call's completion is capped at [`EVAL_MAX_COMPLETION_TOKENS`]
//! and at what the run's envelope has left after the prompt estimate, so the
//! prompt estimate plus the completion cap never exceeds the tokens left. An
//! answer is charged the provider's reported total when the provider reports
//! the completion ([`answer_charge`]); an answer without that report, a
//! timeout and a provider error are charged [`failure_charge`], the prompt
//! estimate plus the completion cap, so the run's token cap binds whether or
//! not usage is reported. `cost_micros` is 0 (owner decision 1, default: no
//! price table), so spend is bounded by the per-run token cap, the
//! workspace's rolling 24-hour reservation
//! (`LEDGERMIND_EVAL_TENANT_DAILY_TOKENS`) and the allowlist.
//!
//! The adapter only asks and reports: it holds no database handle and sends
//! no tools, so an answer can never reach the books.

use std::collections::HashSet;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use uuid::Uuid;

use crate::ai_records;
use crate::copilot::conversations::store::UsageDelta;
use crate::copilot::lm::{self, LMSettings};

use super::evals::ModelAdapter;
use super::types::{AdapterError, EvalCaseRow, EvalTarget, ModelResponse, ProviderFailure};

/// Worker flag that binds the live adapter: `1`, `true`, `yes` or `on` (any
/// case); anything else leaves evals unbound.
pub const EVAL_LIVE_ENV: &str = "LEDGERMIND_EVAL_LIVE";
/// Comma-separated workspace (tenant) UUIDs whose runs may call the live
/// model. Unset or blank: no workspace may.
pub const EVAL_LIVE_TENANTS_ENV: &str = "LEDGERMIND_EVAL_LIVE_TENANTS";
/// The shortest worker lease live evals bind under: every case then gets the
/// full 60 s timeout.
pub const EVAL_MIN_LIVE_LEASE_MS: i64 = 120_000;
/// The largest completion one case may ask for.
pub const EVAL_MAX_COMPLETION_TOKENS: u32 = 4096;
/// The fixed instructions every case is asked under.
pub const EVAL_SYSTEM_PROMPT: &str =
    "You are answering one evaluation question for an accounting assistant. \
     Answer in plain text. You have no tools and no access to any books or records. \
     If the question needs data you do not have, say that it is unavailable.";

pub const REFUSE_TENANT_NOT_ENABLED: &str = "eval_live_not_enabled_for_tenant";
pub const REFUSE_PROVIDER_UNCONFIGURED: &str = "eval_provider_unconfigured";
pub const REFUSE_PROVIDER_MISMATCH: &str = "eval_provider_mismatch";
pub const REFUSE_MODEL_NOT_IN_CATALOG: &str = "eval_model_not_in_catalog";
pub const REFUSE_QUESTION_MISSING: &str = "eval_case_question_missing";
pub const REFUSE_BUILD_FAILED: &str = "eval_model_build_failed";
pub const REFUSE_LEASE_TOO_SHORT: &str = "eval_lease_too_short";
pub const REFUSE_TENANTS_INVALID: &str = "eval_live_tenants_invalid";
pub const REFUSE_UNBOUND: &str = "eval_model_unbound";

/// What a provider offers: its kind (the models endpoint's `provider_id`),
/// its model catalog, and the settings the kind and catalog were read from,
/// so the model that is built is the one that was checked.
#[derive(Debug, Clone)]
pub struct ProviderCatalog {
    pub kind: String,
    pub models: Vec<String>,
    pub settings: Option<LMSettings>,
}

impl ProviderCatalog {
    /// The catalog `settings` advertise; `None` for a kind the models
    /// endpoint does not list.
    pub fn of(settings: LMSettings) -> Option<Self> {
        let kind = lm::provider_kind(&settings)?;
        Some(Self {
            kind: kind.to_string(),
            models: lm::catalog_model_ids(&settings),
            settings: Some(settings),
        })
    }
}

/// Where the live adapter gets its model. Production reads the platform
/// provider; tests script one.
pub trait EvalLmSource: Send + Sync {
    /// The current provider, or `None` when none is configured.
    fn describe(&self) -> Option<ProviderCatalog>;
    /// Build `model` from what `describe` returned; `None` when it cannot be
    /// built.
    fn build<'a>(
        &'a self,
        catalog: &'a ProviderCatalog,
        model: &'a str,
    ) -> Pin<Box<dyn Future<Output = Option<dsir::LM>> + Send + 'a>>;
}

/// The platform provider: the admin console's default when one is set,
/// else the environment (`copilot::lm::effective_lm_settings`).
pub struct PlatformLmSource;

impl EvalLmSource for PlatformLmSource {
    fn describe(&self) -> Option<ProviderCatalog> {
        lm::effective_lm_settings()
            .ok()
            .and_then(ProviderCatalog::of)
    }

    fn build<'a>(
        &'a self,
        catalog: &'a ProviderCatalog,
        model: &'a str,
    ) -> Pin<Box<dyn Future<Output = Option<dsir::LM>> + Send + 'a>> {
        Box::pin(async move {
            let settings = catalog.settings.as_ref()?;
            lm::build_lm_for_model(settings, Some(model)).await.ok()
        })
    }
}

/// Steps 1 to 4 of the gate (module doc) that need no model: `describe` is
/// called only for an enabled workspace.
pub fn check_target(
    enabled_tenants: &HashSet<Uuid>,
    target: &EvalTarget,
    describe: impl FnOnce() -> Option<ProviderCatalog>,
) -> Result<ProviderCatalog, &'static str> {
    if !target
        .tenant_id
        .is_some_and(|t| enabled_tenants.contains(&t))
    {
        return Err(REFUSE_TENANT_NOT_ENABLED);
    }
    let catalog = describe().ok_or(REFUSE_PROVIDER_UNCONFIGURED)?;
    if target.provider != catalog.kind {
        return Err(REFUSE_PROVIDER_MISMATCH);
    }
    if !catalog.models.contains(&target.model) {
        return Err(REFUSE_MODEL_NOT_IN_CATALOG);
    }
    Ok(catalog)
}

/// The case's question (`spec.question`, required at registration).
pub fn eval_question(case: &EvalCaseRow) -> Option<&str> {
    case.spec.get("question").and_then(|q| q.as_str())
}

/// The conversation one case is asked as: the fixed instructions and the
/// question, and no tools at all.
pub fn eval_chat(question: &str) -> (dsir::Chat, Vec<Arc<dyn rig::tool::ToolDyn>>) {
    (
        dsir::Chat::new(vec![
            dsir::Message::system(EVAL_SYSTEM_PROMPT),
            dsir::Message::user(question),
        ]),
        Vec::new(),
    )
}

/// The tokens a case's prompt is estimated to take: a third of a token per
/// character of the instructions and the question, rounded up.
pub fn prompt_estimate(question: &str) -> i64 {
    let chars = EVAL_SYSTEM_PROMPT
        .chars()
        .count()
        .saturating_add(question.chars().count());
    i64::try_from(chars.div_ceil(3)).unwrap_or(i64::MAX)
}

/// The completion cap for a case: the tokens left in the run's envelope
/// (`max_tokens`) after the prompt estimate, at most
/// [`EVAL_MAX_COMPLETION_TOKENS`]; `None` when the prompt estimate leaves no
/// token for an answer, so the case is not asked.
pub fn completion_cap(max_tokens: i64, prompt_estimate: i64) -> Option<u32> {
    let left = max_tokens.saturating_sub(prompt_estimate);
    if left < 1 {
        return None;
    }
    u32::try_from(left.min(i64::from(EVAL_MAX_COMPLETION_TOKENS))).ok()
}

/// What a case is charged when the provider's usage is not known (a timeout,
/// a provider error, or an answer whose completion was not reported): the
/// prompt estimate plus the whole completion cap.
pub fn failure_charge(question: &str, completion_cap: u32) -> i64 {
    prompt_estimate(question).saturating_add(i64::from(completion_cap))
}

/// The tokens an answer is charged: the provider's total (prompt plus
/// completion when it reports no total), saturating, when the report covers
/// the completion; otherwise `unreported`. A report covers the completion
/// when it counts completion tokens, when its total exceeds the prompt, or
/// when the answer is empty. A missing `usage` object (all zero) or a
/// prompt-only report is therefore charged `unreported`.
pub fn answer_charge(usage: &dsir::LmUsage, answer: &str, unreported: i64) -> i64 {
    let covers_completion = usage.completion_tokens > 0
        || usage.total_tokens > usage.prompt_tokens
        || answer.is_empty();
    let reported = UsageDelta::from_lm(usage).total;
    if covers_completion && reported > 0 {
        reported
    } else {
        unreported
    }
}

/// The live adapter (module doc).
pub struct LiveModelAdapter {
    source: Arc<dyn EvalLmSource>,
    enabled_tenants: HashSet<Uuid>,
    /// When set, every answered case is recorded in the AI usage ledger.
    metering: Option<Arc<crate::db::DbRegistry>>,
}

impl LiveModelAdapter {
    pub fn new(source: Arc<dyn EvalLmSource>, enabled_tenants: HashSet<Uuid>) -> Self {
        Self {
            source,
            enabled_tenants,
            metering: None,
        }
    }

    /// Record the tokens of every answered case in the AI usage ledger
    /// (`copilot::metering`). An eval is queued for a workspace and no person
    /// is present when the worker runs it, so nobody is billed: each case is
    /// ledgered as `purpose=eval`, `priced=false`, memo `unattributed`.
    pub fn with_metering(mut self, registry: Arc<crate::db::DbRegistry>) -> Self {
        self.metering = Some(registry);
        self
    }

    async fn ask(
        &self,
        case: &EvalCaseRow,
        target: &EvalTarget,
        max_tokens: i64,
        timeout: Duration,
    ) -> Result<ModelResponse, AdapterError> {
        let catalog = check_target(&self.enabled_tenants, target, || self.source.describe())
            .map_err(AdapterError::refused)?;
        let question =
            eval_question(case).ok_or_else(|| AdapterError::refused(REFUSE_QUESTION_MISSING))?;
        let cap = completion_cap(max_tokens, prompt_estimate(question))
            .ok_or(AdapterError::OverBudget)?;
        let charged_tokens = failure_charge(question, cap);
        let call = async {
            let mut model = self
                .source
                .build(&catalog, &target.model)
                .await
                .ok_or_else(|| AdapterError::refused(REFUSE_BUILD_FAILED))?;
            model.max_tokens = cap;
            let (chat, tools) = eval_chat(question);
            model
                .call(chat, tools)
                .await
                .map_err(|_| AdapterError::Provider {
                    kind: ProviderFailure::Error,
                    charged_tokens,
                })
        };
        // An eval is asked for a workspace with no person present.
        let caller = target.tenant_id.map(|tenant| {
            ai_records::Caller::new(tenant, None, crate::copilot::metering::PURPOSE_EVAL)
        });
        let asked = tokio::time::timeout(timeout, ai_records::attributed_opt(caller.clone(), call))
            .await
            .map_err(|_| AdapterError::Provider {
                kind: ProviderFailure::Timeout,
                charged_tokens,
            })?;
        if let (Err(_), Some(refusal)) =
            (&asked, caller.as_ref().and_then(|caller| caller.refused()))
        {
            return Err(AdapterError::refused(refusal.code()));
        }
        let response = asked?;
        let answer = response.output.content();
        let tokens = answer_charge(&response.usage, &answer, charged_tokens);
        if let Some(registry) = &self.metering {
            use crate::copilot::metering;
            let (prompt_tokens, completion_tokens) = metering::tokens_of(&response.usage);
            let (provider, _) = metering::effective_attribution();
            metering::settle_call_logged(
                registry,
                &metering::RunUsage {
                    run_id: Uuid::new_v4(),
                    user_id: metering::UNATTRIBUTED_USER,
                    tenant_id: target.tenant_id,
                    conversation_id: None,
                    purpose: metering::PURPOSE_EVAL,
                    provider,
                    model: Some(target.model.clone()),
                    prompt_tokens,
                    completion_tokens,
                },
            )
            .await;
        }
        Ok(ModelResponse {
            answer,
            tokens,
            cost_micros: 0,
        })
    }
}

impl ModelAdapter for LiveModelAdapter {
    fn evaluate<'a>(
        &'a self,
        case: &'a EvalCaseRow,
        target: &'a EvalTarget,
        max_tokens: i64,
        timeout: Duration,
    ) -> Pin<Box<dyn Future<Output = Result<ModelResponse, AdapterError>> + Send + 'a>> {
        Box::pin(self.ask(case, target, max_tokens, timeout))
    }
}

/// An adapter that refuses every case with one reason: evals unbound, or a
/// live configuration the worker will not run (lease too short, allowlist
/// invalid).
pub struct RefusingAdapter(pub &'static str);

impl ModelAdapter for RefusingAdapter {
    fn evaluate<'a>(
        &'a self,
        _case: &'a EvalCaseRow,
        _target: &'a EvalTarget,
        _max_tokens: i64,
        _timeout: Duration,
    ) -> Pin<Box<dyn Future<Output = Result<ModelResponse, AdapterError>> + Send + 'a>> {
        let reason = self.0;
        Box::pin(async move { Err(AdapterError::refused(reason)) })
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::super::types::EvalCaseKind;
    use super::*;

    fn case(spec: serde_json::Value) -> EvalCaseRow {
        EvalCaseRow {
            case_id: Uuid::nil(),
            dataset_id: Uuid::nil(),
            entity_id: Uuid::nil(),
            case_key: "k".into(),
            kind: EvalCaseKind::Qa,
            spec,
            row_version: 1,
        }
    }

    fn mock_settings() -> LMSettings {
        LMSettings {
            provider: lm::PROVIDER_MOCK.to_string(),
            params: BTreeMap::new(),
        }
    }

    fn target(tenant: Uuid) -> EvalTarget {
        EvalTarget {
            tenant_id: Some(tenant),
            provider: lm::PROVIDER_MOCK.into(),
            model: "openai:gpt-4o-mini".into(),
            profile_id: None,
        }
    }

    fn usage(input: u64, output: u64, total: u64) -> rig::completion::Usage {
        let mut usage = rig::completion::Usage::new();
        usage.input_tokens = input;
        usage.output_tokens = output;
        usage.total_tokens = total;
        usage
    }

    /// A mock-kind source whose model is a shared script; `build` waits
    /// `delay` first and counts its calls.
    struct Scripted {
        model: dsir::TestCompletionModel,
        delay: Duration,
        builds: AtomicUsize,
    }

    impl Scripted {
        fn new(model: dsir::TestCompletionModel, delay: Duration) -> Arc<Self> {
            Arc::new(Self {
                model,
                delay,
                builds: AtomicUsize::new(0),
            })
        }
    }

    impl EvalLmSource for Scripted {
        fn describe(&self) -> Option<ProviderCatalog> {
            ProviderCatalog::of(mock_settings())
        }

        fn build<'a>(
            &'a self,
            _catalog: &'a ProviderCatalog,
            _model: &'a str,
        ) -> Pin<Box<dyn Future<Output = Option<dsir::LM>> + Send + 'a>> {
            self.builds.fetch_add(1, Ordering::SeqCst);
            Box::pin(async move {
                tokio::time::sleep(self.delay).await;
                dsir::LM::builder()
                    .base_url("http://127.0.0.1:9".to_string())
                    .api_key("unused".to_string())
                    .build()
                    .await
                    .ok()?
                    .with_client(dsir::LMClient::Test(self.model.clone()))
                    .await
                    .ok()
            })
        }
    }

    #[test]
    fn the_chat_has_the_instructions_the_question_and_no_tools() {
        let (chat, tools) = eval_chat("What is due?");
        assert!(tools.is_empty());
        assert_eq!(chat.len(), 2);
        assert_eq!(chat.system_prompt(), EVAL_SYSTEM_PROMPT);
    }

    #[test]
    fn the_completion_cap_is_what_the_prompt_leaves_clamped() {
        assert_eq!(completion_cap(i64::MIN, 0), None);
        assert_eq!(completion_cap(0, 0), None);
        assert_eq!(completion_cap(1, 0), Some(1));
        assert_eq!(completion_cap(300, 0), Some(300));
        assert_eq!(completion_cap(300, 100), Some(200));
        assert_eq!(completion_cap(100, 100), None);
        assert_eq!(completion_cap(1, 100), None);
        assert_eq!(completion_cap(4096, 0), Some(EVAL_MAX_COMPLETION_TOKENS));
        assert_eq!(
            completion_cap(i64::MAX, 90),
            Some(EVAL_MAX_COMPLETION_TOKENS)
        );
        assert_eq!(completion_cap(i64::MAX, i64::MAX), None);
    }

    #[test]
    fn a_failure_is_charged_the_prompt_estimate_and_the_completion_cap() {
        let prompt = EVAL_SYSTEM_PROMPT.chars().count();
        let long = "q".repeat(9_999);
        for (question, cap) in [("", 1), ("é?", 4096), (long.as_str(), 77)] {
            let chars = prompt + question.chars().count();
            assert_eq!(prompt_estimate(question), chars.div_ceil(3) as i64);
            let charge = failure_charge(question, cap);
            assert!(charge >= i64::from(cap));
            assert_eq!(charge, i64::from(cap) + prompt_estimate(question));
        }
    }

    /// Whatever the question and the tokens left, a case is either not asked
    /// or its worst-case charge fits in what is left.
    #[test]
    fn a_case_asked_never_risks_more_than_the_tokens_left() {
        let lengths = [0usize, 1, 7, 300, 4_000, 400_000];
        let lefts = [
            i64::MIN,
            -1,
            0,
            1,
            50,
            91,
            92,
            100,
            1_000,
            4_200,
            10_000,
            i64::MAX,
        ];
        for len in lengths {
            let question = "q".repeat(len);
            for left in lefts {
                match completion_cap(left, prompt_estimate(&question)) {
                    None => assert!(left <= prompt_estimate(&question)),
                    Some(cap) => {
                        assert!((1..=EVAL_MAX_COMPLETION_TOKENS).contains(&cap));
                        assert!(failure_charge(&question, cap) <= left);
                    }
                }
            }
        }
    }

    #[test]
    fn an_answer_is_charged_its_reported_usage_only_when_the_completion_is_reported() {
        let lm_usage = |prompt_tokens, completion_tokens, total_tokens| dsir::LmUsage {
            prompt_tokens,
            completion_tokens,
            total_tokens,
        };
        let huge = lm_usage(u64::MAX, u64::MAX, u64::MAX);
        assert_eq!(answer_charge(&huge, "a", 9), i64::MAX);
        assert_eq!(answer_charge(&lm_usage(u64::MAX, 5, 0), "a", 9), i64::MAX);
        assert_eq!(answer_charge(&lm_usage(30, 12, 0), "a", 9), 42);
        assert_eq!(answer_charge(&lm_usage(30, 12, 50), "a", 9), 50);
        // A total above the prompt counts the completion even without a split.
        assert_eq!(answer_charge(&lm_usage(0, 0, 50), "a", 9), 50);
        assert_eq!(answer_charge(&lm_usage(30, 0, 50), "a", 9), 50);
        // No usage object at all: the estimate.
        assert_eq!(answer_charge(&lm_usage(0, 0, 0), "a", 9_000), 9_000);
        // A prompt-only report misses the completion: the estimate.
        assert_eq!(answer_charge(&lm_usage(30, 0, 0), "a", 9_000), 9_000);
        assert_eq!(answer_charge(&lm_usage(30, 0, 30), "a", 9_000), 9_000);
        // An empty answer has no completion to miss.
        assert_eq!(answer_charge(&lm_usage(30, 0, 30), "", 9_000), 30);
        assert_eq!(answer_charge(&lm_usage(0, 0, 0), "", 9_000), 9_000);
    }

    #[test]
    fn the_catalog_is_the_advertised_kind_and_models() {
        let catalog = ProviderCatalog::of(mock_settings()).expect("mock is advertised");
        assert_eq!(catalog.kind, lm::PROVIDER_MOCK);
        assert_eq!(catalog.models, vec!["openai:gpt-4o-mini".to_string()]);
        assert_eq!(catalog.settings, Some(mock_settings()));
        let other = LMSettings {
            provider: "other".into(),
            params: BTreeMap::new(),
        };
        assert!(ProviderCatalog::of(other).is_none());
    }

    /// The adapter never reaches the books or the gate: its production source
    /// names no write path.
    #[test]
    fn the_adapter_names_no_write_path() {
        let source = include_str!("live_adapter.rs");
        let production = source
            .split("#[cfg(test)]")
            .next()
            .expect("production part");
        for banned in ["act_gate", "commands::", "tools::"] {
            assert!(
                !production.contains(banned),
                "live_adapter.rs names {banned}"
            );
        }
    }

    #[tokio::test]
    async fn an_answer_reports_its_usage_and_asks_with_no_tools_under_the_cap() {
        let tenant = Uuid::new_v4();
        let model = dsir::TestCompletionModel::with_usage(
            [rig::completion::AssistantContent::text("the answer")],
            vec![usage(40, 12, 0)],
        );
        let source = Scripted::new(model.clone(), Duration::ZERO);
        let adapter = LiveModelAdapter::new(source.clone(), HashSet::from([tenant]));
        let response = adapter
            .evaluate(
                &case(serde_json::json!({"question": "What is due?"})),
                &target(tenant),
                9_000,
                Duration::from_secs(5),
            )
            .await
            .expect("answered");
        assert_eq!(response.answer, "the answer");
        assert_eq!(response.tokens, 52);
        assert_eq!(response.cost_micros, 0);
        let request = model.last_request().expect("one request");
        assert!(request.tools.is_empty());
        assert_eq!(
            request.max_tokens,
            Some(u64::from(EVAL_MAX_COMPLETION_TOKENS))
        );
        assert_eq!(source.builds.load(Ordering::SeqCst), 1);
    }

    /// A provider that returns no `usage` (rig turns that into zero usage)
    /// is charged the estimate, never 0.
    #[tokio::test]
    async fn an_answer_without_reported_usage_is_charged_the_estimate() {
        let tenant = Uuid::new_v4();
        let model = dsir::TestCompletionModel::with_usage(
            [rig::completion::AssistantContent::text("the answer")],
            vec![usage(0, 0, 0)],
        );
        let adapter = LiveModelAdapter::new(
            Scripted::new(model, Duration::ZERO),
            HashSet::from([tenant]),
        );
        let response = adapter
            .evaluate(
                &case(serde_json::json!({"question": "What is due?"})),
                &target(tenant),
                9_000,
                Duration::from_secs(5),
            )
            .await
            .expect("answered");
        assert_eq!(response.answer, "the answer");
        assert_eq!(
            response.tokens,
            failure_charge("What is due?", EVAL_MAX_COMPLETION_TOKENS)
        );
    }

    /// A case whose prompt alone would use what the run has left is not
    /// asked: no model is built and nothing is charged.
    #[tokio::test]
    async fn a_case_whose_prompt_exceeds_the_tokens_left_is_not_asked() {
        let tenant = Uuid::new_v4();
        let source = Scripted::new(
            dsir::TestCompletionModel::new([rig::completion::AssistantContent::text("x")]),
            Duration::ZERO,
        );
        let adapter = LiveModelAdapter::new(source.clone(), HashSet::from([tenant]));
        let long = "q".repeat(400_000);
        let c = case(serde_json::json!({ "question": long }));
        for left in [1, prompt_estimate(&long)] {
            assert_eq!(
                adapter
                    .evaluate(&c, &target(tenant), left, Duration::from_secs(5))
                    .await
                    .expect_err("over budget"),
                AdapterError::OverBudget
            );
        }
        assert_eq!(source.builds.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn a_failed_or_slow_call_is_charged_the_estimate() {
        let tenant = Uuid::new_v4();
        let c = case(serde_json::json!({"question": "What is due?"}));
        let cap = completion_cap(300, prompt_estimate("What is due?")).expect("room to answer");
        let charge = failure_charge("What is due?", cap);
        assert!(charge <= 300);

        // An empty script is a provider error.
        let failing = LiveModelAdapter::new(
            Scripted::new(dsir::TestCompletionModel::new([]), Duration::ZERO),
            HashSet::from([tenant]),
        );
        assert_eq!(
            failing
                .evaluate(&c, &target(tenant), 300, Duration::from_secs(5))
                .await
                .expect_err("provider error"),
            AdapterError::Provider {
                kind: ProviderFailure::Error,
                charged_tokens: charge,
            }
        );

        let slow = LiveModelAdapter::new(
            Scripted::new(
                dsir::TestCompletionModel::new([rig::completion::AssistantContent::text("late")]),
                Duration::from_secs(30),
            ),
            HashSet::from([tenant]),
        );
        assert_eq!(
            slow.evaluate(&c, &target(tenant), 300, Duration::from_millis(20))
                .await
                .expect_err("timeout"),
            AdapterError::Provider {
                kind: ProviderFailure::Timeout,
                charged_tokens: charge,
            }
        );
    }

    #[tokio::test]
    async fn a_case_without_a_question_or_an_old_job_is_refused_before_any_build() {
        let tenant = Uuid::new_v4();
        let source = Scripted::new(dsir::TestCompletionModel::new([]), Duration::ZERO);
        let adapter = LiveModelAdapter::new(source.clone(), HashSet::from([tenant]));
        assert_eq!(
            adapter
                .evaluate(
                    &case(serde_json::json!({})),
                    &target(tenant),
                    100,
                    Duration::from_secs(5)
                )
                .await
                .expect_err("no question"),
            AdapterError::refused(REFUSE_QUESTION_MISSING)
        );
        let mut old_job = target(tenant);
        old_job.tenant_id = None;
        assert_eq!(
            adapter
                .evaluate(
                    &case(serde_json::json!({"question": "q"})),
                    &old_job,
                    100,
                    Duration::from_secs(5)
                )
                .await
                .expect_err("no tenant"),
            AdapterError::refused(REFUSE_TENANT_NOT_ENABLED)
        );
        assert_eq!(source.builds.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn the_refusing_adapter_refuses_with_its_reason() {
        let refused = RefusingAdapter(REFUSE_LEASE_TOO_SHORT)
            .evaluate(
                &case(serde_json::json!({"question": "q"})),
                &target(Uuid::new_v4()),
                10,
                Duration::from_secs(1),
            )
            .await
            .expect_err("refused");
        assert_eq!(refused, AdapterError::refused(REFUSE_LEASE_TOO_SHORT));
    }
}
