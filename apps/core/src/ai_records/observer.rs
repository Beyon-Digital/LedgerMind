//! The recorder inside the model client: every completion this process asks a
//! provider for passes here (see `dsir::CallObserver`).

use std::sync::Arc;

use dsir::observe::{anyhow, async_trait};
use rig::completion::{AssistantContent, CompletionRequest};
use rig::OneOrMany;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use super::{begin, last_words, policy, Call, Place, Policy, Refusal, Tokens, CALLER};
use crate::db::DbRegistry;

struct Recorder {
    registry: Arc<DbRegistry>,
}

/// Record every model call of this process from now on. Called once at start-up
/// by the API, the worker and the local runtime; a second call changes nothing.
pub fn install(registry: &Arc<DbRegistry>) {
    let recorder = Recorder {
        registry: registry.clone(),
    };
    if !dsir::set_call_observer(Arc::new(recorder)) {
        tracing::debug!("AI calls are already being recorded");
    }
}

/// A request as it is recorded: our instructions, the conversation, and the
/// names of the tools offered with one digest of their definitions (they are
/// ours, long, and the same in every turn).
pub fn request_json(model: &str, request: &CompletionRequest) -> Value {
    let definitions = serde_json::to_string(&request.tools).unwrap_or_default();
    let digest: String = Sha256::digest(definitions.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let tools: Vec<&str> = request
        .tools
        .iter()
        .map(|tool| tool.name.as_str())
        .collect();
    let mut value = json!({
        "model": model,
        "instructions": request.preamble,
        "messages": request.chat_history,
        "max_tokens": request.max_tokens,
        "tools": tools,
        "tools_sha256": if tools.is_empty() { Value::Null } else { json!(digest) },
    });
    super::without_files(&mut value);
    value
}

/// What a person reads of an answer.
pub fn answer_text(choice: &OneOrMany<AssistantContent>) -> String {
    choice
        .iter()
        .filter_map(|item| match item {
            AssistantContent::Text(text) => Some(text.text.as_str()),
            _ => None,
        })
        .collect()
}

#[async_trait]
impl dsir::CallObserver for Recorder {
    async fn before(
        &self,
        model: &str,
        request: &CompletionRequest,
    ) -> anyhow::Result<Option<Box<dyn dsir::ObservedCall>>> {
        let Ok(caller) = CALLER.try_with(Clone::clone) else {
            // A call site that says nothing about who asks. Refused while calls
            // must be recorded, so it is found the first time it runs.
            let decided = policy(super::choice(&self.registry).await.mode, super::key_state());
            tracing::error!(model, "an AI call names nobody it is made for");
            return match decided {
                Policy::Must | Policy::Refuse => Err(Refusal::NotRecorded.into()),
                Policy::Try | Policy::Skip => Ok(None),
            };
        };
        let Some(tenant) = caller.tenant_id else {
            return Ok(None); // an operator's connection test
        };
        let recorded = request_json(model, request);
        let said = last_words(recorded.get("messages").unwrap_or(&Value::Null));
        let call = begin(
            self.registry.clone(),
            caller,
            Place::Workspace(tenant),
            model,
            &recorded,
            &said,
        )
        .await?;
        Ok(Some(Box::new(Followed(call))))
    }
}

struct Followed(Call);

#[async_trait]
impl dsir::ObservedCall for Followed {
    fn holds_text(&self) -> bool {
        self.0.holds_text()
    }

    async fn answered(
        self: Box<Self>,
        choice: &OneOrMany<AssistantContent>,
        usage: &dsir::LmUsage,
    ) -> anyhow::Result<()> {
        let answer = json!({ "content": choice });
        let text = answer_text(choice);
        let (prompt, completion) = crate::copilot::metering::tokens_of(usage);
        self.0
            .answered(&answer, &text, Tokens { prompt, completion })
            .await?;
        Ok(())
    }

    async fn failed(self: Box<Self>, error: &str) {
        self.0.failed(error).await;
    }
}
