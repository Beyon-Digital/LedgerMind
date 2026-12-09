use anyhow::Result;
use enum_dispatch::enum_dispatch;
use reqwest;
use futures::StreamExt;
use rig::{
    OneOrMany,
    client::Nothing,
    completion::{
        AssistantContent, CompletionError, CompletionRequest, CompletionResponse, GetTokenUsage,
        Usage,
    },
    message::Message,
    providers::*,
    streaming::StreamedAssistantContent,
};
use std::{
    borrow::Cow,
    collections::VecDeque,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::sync::mpsc::Sender;
use tracing::{debug, trace, warn};

#[enum_dispatch]
#[allow(async_fn_in_trait)]
pub trait CompletionProvider {
    async fn completion(
        &self,
        request: CompletionRequest,
    ) -> Result<CompletionResponse<()>, CompletionError>;

    /// LEDGERMIND PATCH: completion that forwards assistant text to `tx` as it
    /// arrives. The default runs the non-streaming `completion` and forwards
    /// its text as one chunk, so only providers that implement streaming
    /// override it. Returns the same aggregate as `completion`.
    async fn stream_completion(
        &self,
        request: CompletionRequest,
        tx: &Sender<String>,
    ) -> Result<CompletionResponse<()>, CompletionError> {
        let response = self.completion(request).await?;
        let mut sink = ChunkSink::new(tx);
        sink.send(joined_text(&response.choice)).await;
        Ok(response)
    }
}

/// LEDGERMIND PATCH: forwards text chunks with backpressure (`send().await`,
/// never `try_send`). A closed receiver stops forwarding but not the call, so
/// the provider's final aggregate and usage are still returned and billed
/// tokens are still accounted for.
struct ChunkSink<'a> {
    tx: &'a Sender<String>,
    open: bool,
}

impl<'a> ChunkSink<'a> {
    fn new(tx: &'a Sender<String>) -> Self {
        Self { tx, open: true }
    }

    async fn send(&mut self, chunk: String) {
        if self.open && !chunk.is_empty() && self.tx.send(chunk).await.is_err() {
            self.open = false;
        }
    }
}

/// All `Text` items of a response, in order, with no separator. Matches
/// `classify_choice`, so a forwarded stream always concatenates to the final
/// text.
fn joined_text(choice: &OneOrMany<AssistantContent>) -> String {
    choice
        .iter()
        .filter_map(|item| match item {
            AssistantContent::Text(text) => Some(text.text.as_str()),
            _ => None,
        })
        .collect()
}

/// LEDGERMIND PATCH: drive a rig streaming completion, forwarding each text
/// chunk. Tool-call deltas and reasoning are not forwarded: the caller gets
/// them, whole, in the aggregated choice. Usage comes from the provider's
/// final chunk (`include_usage` is set by rig's OpenAI providers). A stream
/// that ends without it is an error, never a truncated success.
async fn stream_rig<M>(
    model: &M,
    request: CompletionRequest,
    tx: &Sender<String>,
) -> Result<CompletionResponse<()>, CompletionError>
where
    M: rig::completion::CompletionModel,
{
    let mut stream = rig::completion::CompletionModel::stream(model, request).await?;
    let mut sink = ChunkSink::new(tx);
    while let Some(item) = stream.next().await {
        if let StreamedAssistantContent::Text(text) = item? {
            sink.send(text.text).await;
        }
    }
    // A stream that finished cleanly always ends with the provider's usage
    // (the final usage chunk on Chat Completions, `response.completed` on the
    // Responses wire). Rig turns a dropped connection and an ignored
    // `response.failed` / `response.incomplete` event into a normal end with
    // zeroed usage, so zero usage means the answer is truncated or empty and
    // must not be returned as a success.
    let usage = stream
        .response
        .as_ref()
        .and_then(|response| response.token_usage())
        .filter(|usage| usage.total_tokens > 0 || usage.input_tokens > 0 || usage.output_tokens > 0)
        .ok_or_else(|| {
            CompletionError::ResponseError(
                "the provider stream ended without reporting completion".to_string(),
            )
        })?;
    Ok(CompletionResponse {
        choice: stream.choice,
        usage,
        raw_response: (),
        message_id: stream.message_id,
    })
}

fn to_unit_completion_response<T>(response: CompletionResponse<T>) -> CompletionResponse<()> {
    CompletionResponse {
        choice: response.choice,
        usage: response.usage,
        raw_response: (),
        message_id: response.message_id,
    }
}

/// One scripted turn of the test model.
struct ScriptedTurn {
    content: OneOrMany<AssistantContent>,
    usage: Usage,
    /// LEDGERMIND PATCH: chunks a streaming call emits, with `delay` before
    /// each. `None` streams the content's text as a single chunk.
    chunks: Option<(Vec<String>, Duration)>,
    /// LEDGERMIND PATCH: when set, the call fails with this message once its
    /// chunks (if any) have been emitted — a provider that drops mid-answer.
    failure: Option<String>,
}

#[derive(Clone, Default)]
pub struct TestCompletionModel {
    // LEDGERMIND PATCH: one queue so a turn's content, usage and streaming
    // script cannot fall out of step.
    turns: Arc<Mutex<VecDeque<ScriptedTurn>>>,
    last_request: Arc<Mutex<Option<CompletionRequest>>>,
}

impl TestCompletionModel {
    pub fn new(responses: impl IntoIterator<Item = AssistantContent>) -> Self {
        let model = Self::default();
        for response in responses {
            model.push_response(response);
        }
        model
    }

    /// LEDGERMIND PATCH: like [`TestCompletionModel::new`], but each popped
    /// response also reports the usage at the same position. A response with
    /// no usage left reports `Usage::new()` (zero), as `new` does.
    pub fn with_usage(
        responses: impl IntoIterator<Item = AssistantContent>,
        usage: Vec<Usage>,
    ) -> Self {
        let model = Self::default();
        let mut usage = usage.into_iter();
        for response in responses {
            model.push_response_with_usage(response, usage.next().unwrap_or_else(Usage::new));
        }
        model
    }

    /// LEDGERMIND PATCH: queue a response that reports `usage`.
    pub fn push_response_with_usage(&self, response: AssistantContent, usage: Usage) {
        self.turns.lock().unwrap().push_back(ScriptedTurn {
            content: OneOrMany::one(response),
            usage,
            chunks: None,
            failure: None,
        });
    }

    pub fn push_response(&self, response: AssistantContent) {
        self.push_response_with_usage(response, Usage::new());
    }

    /// LEDGERMIND PATCH: queue a text turn that a streaming call emits as
    /// `chunks`, in order, waiting `delay` before each. A non-streaming call
    /// returns the chunks joined as one `Text` item, so both paths agree.
    pub fn push_stream(&self, chunks: Vec<String>, delay: Duration, usage: Usage) {
        let text: String = chunks.concat();
        self.turns.lock().unwrap().push_back(ScriptedTurn {
            content: OneOrMany::one(AssistantContent::text(text)),
            usage,
            chunks: Some((chunks, delay)),
            failure: None,
        });
    }

    /// LEDGERMIND PATCH: queue a turn that streams `chunks` and then fails
    /// with `message`, as a provider does when its stream breaks mid-answer.
    /// A non-streaming call fails with the same message.
    pub fn push_stream_then_error(&self, chunks: Vec<String>, delay: Duration, message: &str) {
        self.turns.lock().unwrap().push_back(ScriptedTurn {
            content: OneOrMany::one(AssistantContent::text(chunks.concat())),
            usage: Usage::new(),
            chunks: Some((chunks, delay)),
            failure: Some(message.to_string()),
        });
    }

    /// LEDGERMIND PATCH: queue a turn whose text streams as `chunks` and
    /// which then ends in `call`, as a provider does when it narrates before
    /// a tool call. The aggregate holds the joined text, then the call.
    pub fn push_stream_then_tool_call(
        &self,
        chunks: Vec<String>,
        delay: Duration,
        call: AssistantContent,
        usage: Usage,
    ) {
        let text = AssistantContent::text(chunks.concat());
        self.turns.lock().unwrap().push_back(ScriptedTurn {
            content: OneOrMany::many([text, call]).expect("two items"),
            usage,
            chunks: Some((chunks, delay)),
            failure: None,
        });
    }

    pub fn last_request(&self) -> Option<CompletionRequest> {
        self.last_request.lock().unwrap().clone()
    }

    fn next_turn(&self, request: CompletionRequest) -> Result<ScriptedTurn, CompletionError> {
        *self.last_request.lock().unwrap() = Some(request);
        self.turns.lock().unwrap().pop_front().ok_or_else(|| {
            CompletionError::ResponseError("test response queue is empty".to_string())
        })
    }
}

impl CompletionProvider for TestCompletionModel {
    async fn completion(
        &self,
        request: CompletionRequest,
    ) -> Result<CompletionResponse<()>, CompletionError> {
        let turn = self.next_turn(request)?;
        if let Some(message) = turn.failure {
            return Err(CompletionError::ResponseError(message));
        }
        Ok(CompletionResponse {
            choice: turn.content,
            usage: turn.usage,
            raw_response: (),
            message_id: None,
        })
    }

    async fn stream_completion(
        &self,
        request: CompletionRequest,
        tx: &Sender<String>,
    ) -> Result<CompletionResponse<()>, CompletionError> {
        let turn = self.next_turn(request)?;
        let mut sink = ChunkSink::new(tx);
        match turn.chunks {
            Some((chunks, delay)) => {
                for chunk in chunks {
                    if !delay.is_zero() {
                        tokio::time::sleep(delay).await;
                    }
                    sink.send(chunk).await;
                }
            }
            None => sink.send(joined_text(&turn.content)).await,
        }
        if let Some(message) = turn.failure {
            return Err(CompletionError::ResponseError(message));
        }
        Ok(CompletionResponse {
            choice: turn.content,
            usage: turn.usage,
            raw_response: (),
            message_id: None,
        })
    }
}

#[enum_dispatch(CompletionProvider)]
#[derive(Clone)]
pub enum LMClient {
    OpenAI(openai::completion::CompletionModel),
    Gemini(gemini::completion::CompletionModel),
    Anthropic(anthropic::completion::CompletionModel),
    Groq(groq::CompletionModel<reqwest::Client>),
    OpenRouter(openrouter::completion::CompletionModel),
    Ollama(ollama::CompletionModel<reqwest::Client>),
    Azure(azure::CompletionModel<reqwest::Client>),
    XAI(xai::completion::CompletionModel),
    Cohere(cohere::completion::CompletionModel),
    Mistral(mistral::completion::CompletionModel),
    Together(together::completion::CompletionModel),
    Deepseek(deepseek::CompletionModel<reqwest::Client>),
    /// LEDGERMIND PATCH (vendored dsir): OpenAI Responses API model
    /// (`POST {base_url}/responses`). Upstream dsir 0.1.1 only wires the
    /// Chat Completions model; rig-core already ships this one.
    OpenAIResponses(openai::responses_api::ResponsesCompletionModel<reqwest::Client>),
    /// LEDGERMIND PATCH (vendored dsir): Anthropic Messages model behind a
    /// custom base URL, with tool names mapped to the wire-safe form.
    AnthropicMessages(AnthropicMessagesModel),
    Test(TestCompletionModel),
}

// Implement the trait for each concrete provider type using the CompletionModel trait from rig
impl CompletionProvider for openai::completion::CompletionModel {
    async fn completion(
        &self,
        request: CompletionRequest,
    ) -> Result<CompletionResponse<()>, CompletionError> {
        let response = rig::completion::CompletionModel::completion(self, request).await?;
        // Convert the typed response to unit type
        Ok(to_unit_completion_response(response))
    }

    // LEDGERMIND PATCH: Chat Completions streaming.
    async fn stream_completion(
        &self,
        request: CompletionRequest,
        tx: &Sender<String>,
    ) -> Result<CompletionResponse<()>, CompletionError> {
        stream_rig(self, request, tx).await
    }
}

/// Anthropic `tool_use.name` must match `^[a-zA-Z0-9_-]{1,64}$`. Other
/// providers accept dots, so tool names such as `sme.cash_movement` are sent as
/// `sme_cash_movement` and mapped back on the way in.
pub fn anthropic_safe_tool_name(name: &str) -> String {
    name.chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' })
        .take(64)
        .collect()
}

#[derive(Clone)]
pub struct AnthropicMessagesModel {
    inner: anthropic::completion::CompletionModel,
}

impl AnthropicMessagesModel {
    pub fn new(inner: anthropic::completion::CompletionModel) -> Self {
        Self { inner }
    }

    /// An assistant turn as it is replayed: without its thinking blocks, or
    /// nothing when that was all it held. rig cannot keep a streamed block's
    /// signature (it drops the block when the text is empty, and leaves an
    /// unsigned copy of the text), and the API answers 400 to an unsigned one.
    /// Leaving every thinking block out is accepted.
    fn without_thinking(message: Message) -> Option<Message> {
        match message {
            Message::Assistant { id, content } => {
                let kept: Vec<AssistantContent> = content
                    .into_iter()
                    .filter(|part| !matches!(part, AssistantContent::Reasoning(_)))
                    .collect();
                rig::OneOrMany::many(kept)
                    .ok()
                    .map(|content| Message::Assistant { id, content })
            }
            other => Some(other),
        }
    }

    /// Make a request the Messages API accepts. No `temperature` is sent: newer
    /// Claude models answer 400 to it, and older ones take the API default. No
    /// earlier thinking is sent (see `without_thinking`). Each tool name
    /// (definitions, history tool calls) takes its wire-safe form; returns the
    /// wire name to original name map.
    fn sanitize(request: &mut CompletionRequest) -> std::collections::HashMap<String, String> {
        request.temperature = None;
        let replayed: Vec<Message> = request
            .chat_history
            .iter()
            .cloned()
            .filter_map(Self::without_thinking)
            .collect();
        // The history always holds a user message, so something is left.
        if let Ok(history) = rig::OneOrMany::many(replayed) {
            request.chat_history = history;
        }
        let mut back = std::collections::HashMap::new();
        for tool in request.tools.iter_mut() {
            let safe = anthropic_safe_tool_name(&tool.name);
            if safe != tool.name {
                back.insert(safe.clone(), tool.name.clone());
                tool.name = safe;
            }
        }
        for message in request.chat_history.iter_mut() {
            if let Message::Assistant { content, .. } = message {
                for part in content.iter_mut() {
                    if let AssistantContent::ToolCall(call) = part {
                        let safe = anthropic_safe_tool_name(&call.function.name);
                        if safe != call.function.name {
                            back.insert(safe.clone(), call.function.name.clone());
                            call.function.name = safe;
                        }
                    }
                }
            }
        }
        back
    }

    fn restore(
        response: &mut CompletionResponse<()>,
        back: &std::collections::HashMap<String, String>,
    ) {
        for part in response.choice.iter_mut() {
            if let AssistantContent::ToolCall(call) = part {
                if let Some(original) = back.get(&call.function.name) {
                    call.function.name = original.clone();
                }
            }
        }
    }
}

impl CompletionProvider for AnthropicMessagesModel {
    async fn completion(
        &self,
        mut request: CompletionRequest,
    ) -> Result<CompletionResponse<()>, CompletionError> {
        let back = Self::sanitize(&mut request);
        let response = rig::completion::CompletionModel::completion(&self.inner, request).await?;
        let mut unit = to_unit_completion_response(response);
        Self::restore(&mut unit, &back);
        Ok(unit)
    }

    async fn stream_completion(
        &self,
        mut request: CompletionRequest,
        tx: &Sender<String>,
    ) -> Result<CompletionResponse<()>, CompletionError> {
        let back = Self::sanitize(&mut request);
        let mut response = stream_rig(&self.inner, request, tx).await?;
        Self::restore(&mut response, &back);
        Ok(response)
    }
}

impl CompletionProvider for anthropic::completion::CompletionModel {
    async fn completion(
        &self,
        request: CompletionRequest,
    ) -> Result<CompletionResponse<()>, CompletionError> {
        let response = rig::completion::CompletionModel::completion(self, request).await?;
        Ok(to_unit_completion_response(response))
    }
}

impl CompletionProvider for gemini::completion::CompletionModel {
    async fn completion(
        &self,
        request: CompletionRequest,
    ) -> Result<CompletionResponse<()>, CompletionError> {
        let response = rig::completion::CompletionModel::completion(self, request).await?;
        Ok(to_unit_completion_response(response))
    }
}

impl CompletionProvider for groq::CompletionModel<reqwest::Client> {
    async fn completion(
        &self,
        request: CompletionRequest,
    ) -> Result<CompletionResponse<()>, CompletionError> {
        let response = rig::completion::CompletionModel::completion(self, request).await?;
        Ok(to_unit_completion_response(response))
    }
}

impl CompletionProvider for openrouter::completion::CompletionModel {
    async fn completion(
        &self,
        request: CompletionRequest,
    ) -> Result<CompletionResponse<()>, CompletionError> {
        let response = rig::completion::CompletionModel::completion(self, request).await?;
        Ok(to_unit_completion_response(response))
    }
}

impl CompletionProvider for ollama::CompletionModel<reqwest::Client> {
    async fn completion(
        &self,
        request: CompletionRequest,
    ) -> Result<CompletionResponse<()>, CompletionError> {
        let response = rig::completion::CompletionModel::completion(self, request).await?;
        Ok(to_unit_completion_response(response))
    }
}

impl CompletionProvider for azure::CompletionModel<reqwest::Client> {
    async fn completion(
        &self,
        request: CompletionRequest,
    ) -> Result<CompletionResponse<()>, CompletionError> {
        let response = rig::completion::CompletionModel::completion(self, request).await?;
        Ok(to_unit_completion_response(response))
    }
}
impl CompletionProvider for xai::completion::CompletionModel {
    async fn completion(
        &self,
        request: CompletionRequest,
    ) -> Result<CompletionResponse<()>, CompletionError> {
        let response = rig::completion::CompletionModel::completion(self, request).await?;
        Ok(to_unit_completion_response(response))
    }
}

impl CompletionProvider for cohere::completion::CompletionModel {
    async fn completion(
        &self,
        request: CompletionRequest,
    ) -> Result<CompletionResponse<()>, CompletionError> {
        let response = rig::completion::CompletionModel::completion(self, request).await?;
        Ok(to_unit_completion_response(response))
    }
}

impl CompletionProvider for mistral::completion::CompletionModel {
    async fn completion(
        &self,
        request: CompletionRequest,
    ) -> Result<CompletionResponse<()>, CompletionError> {
        let response = rig::completion::CompletionModel::completion(self, request).await?;
        Ok(to_unit_completion_response(response))
    }
}

impl CompletionProvider for together::completion::CompletionModel {
    async fn completion(
        &self,
        request: CompletionRequest,
    ) -> Result<CompletionResponse<()>, CompletionError> {
        let response = rig::completion::CompletionModel::completion(self, request).await?;
        Ok(to_unit_completion_response(response))
    }
}

// LEDGERMIND PATCH (vendored dsir): see `LMClient::OpenAIResponses`.
impl CompletionProvider for openai::responses_api::ResponsesCompletionModel<reqwest::Client> {
    async fn completion(
        &self,
        request: CompletionRequest,
    ) -> Result<CompletionResponse<()>, CompletionError> {
        let response = rig::completion::CompletionModel::completion(self, request).await?;
        Ok(to_unit_completion_response(response))
    }

    // LEDGERMIND PATCH: Responses API streaming.
    async fn stream_completion(
        &self,
        request: CompletionRequest,
        tx: &Sender<String>,
    ) -> Result<CompletionResponse<()>, CompletionError> {
        stream_rig(self, request, tx).await
    }
}

impl CompletionProvider for deepseek::CompletionModel<reqwest::Client> {
    async fn completion(
        &self,
        request: CompletionRequest,
    ) -> Result<CompletionResponse<()>, CompletionError> {
        let response = rig::completion::CompletionModel::completion(self, request).await?;
        Ok(to_unit_completion_response(response))
    }
}

impl LMClient {
    #[tracing::instrument(
        name = "dsrs.lm.client.get_api_key",
        level = "trace",
        skip(provided, env_var),
        fields(env_var, provided = provided.is_some())
    )]
    fn get_api_key<'a>(provided: Option<&'a str>, env_var: &str) -> Result<Cow<'a, str>> {
        match provided {
            Some(k) => Ok(Cow::Borrowed(k)),
            None => Ok(Cow::Owned(std::env::var(env_var).map_err(|_| {
                anyhow::anyhow!("{} environment variable not set", env_var)
            })?)),
        }
    }

    /// Build case 1: OpenAI-compatible API from base_url + api_key
    #[tracing::instrument(
        name = "dsrs.lm.client.from_openai_compatible",
        level = "debug",
        skip(base_url, api_key, model),
        fields(model, base_url_present = true, api_key_present = true)
    )]
    pub fn from_openai_compatible(base_url: &str, api_key: &str, model: &str) -> Result<Self> {
        trace!(base_url, "creating openai-compatible client");
        let client = openai::CompletionsClient::builder()
            .api_key(api_key)
            .base_url(base_url)
            .build()?;
        debug!("openai-compatible client ready");
        Ok(LMClient::OpenAI(openai::completion::CompletionModel::new(
            client, model,
        )))
    }

    /// LEDGERMIND PATCH (vendored dsir): OpenAI-compatible endpoint spoken to
    /// through the Responses API (`POST {base_url}/responses`) instead of
    /// Chat Completions. Same inputs as [`Self::from_openai_compatible`].
    pub fn from_openai_responses(base_url: &str, api_key: &str, model: &str) -> Result<Self> {
        let client = openai::Client::builder()
            .api_key(api_key)
            .base_url(base_url)
            .build()?;
        Ok(LMClient::OpenAIResponses(
            openai::responses_api::ResponsesCompletionModel::new(client, model),
        ))
    }

    /// LEDGERMIND PATCH (vendored dsir): Anthropic Messages API behind a custom
    /// base URL (`POST {base_url}/v1/messages`), for proxies that serve
    /// Anthropic-styled messages. `base_url` must not include the `/v1` suffix.
    pub fn from_anthropic_compatible(base_url: &str, api_key: &str, model: &str) -> Result<Self> {
        let client = anthropic::Client::builder()
            .api_key(api_key)
            .base_url(base_url)
            .build()?;
        Ok(LMClient::AnthropicMessages(AnthropicMessagesModel::new(
            anthropic::completion::CompletionModel::new(client, model),
        )))
    }

    /// Build case 2: Local OpenAI-compatible model from base_url (vLLM, etc.)
    /// Uses a dummy API key since local servers don't require authentication
    #[tracing::instrument(
        name = "dsrs.lm.client.from_local",
        level = "debug",
        skip(base_url, model),
        fields(model, base_url_present = true)
    )]
    pub fn from_local(base_url: &str, model: &str) -> Result<Self> {
        trace!(base_url, "creating local openai-compatible client");
        let client = openai::CompletionsClient::builder()
            .api_key("dummy-key-for-local-server")
            .base_url(base_url)
            .build()?;
        debug!("local openai-compatible client ready");
        Ok(LMClient::OpenAI(openai::completion::CompletionModel::new(
            client, model,
        )))
    }

    /// Build case 3: From provider via model name (provider:model format)
    #[tracing::instrument(
        name = "dsrs.lm.client.from_model_string",
        level = "debug",
        skip(model_str, api_key),
        fields(
            provider = tracing::field::Empty,
            model_id = tracing::field::Empty,
            api_key_present = api_key.is_some()
        )
    )]
    pub fn from_model_string(model_str: &str, api_key: Option<&str>) -> Result<Self> {
        let (provider, model_id) = model_str.split_once(':').ok_or(anyhow::anyhow!(
            "Model string must be in format 'provider:model_name'"
        ))?;
        tracing::Span::current().record("provider", tracing::field::display(provider));
        tracing::Span::current().record("model_id", tracing::field::display(model_id));

        match provider {
            "openai" => {
                debug!("selecting openai provider");
                let key = Self::get_api_key(api_key, "OPENAI_API_KEY")?;
                let client = openai::CompletionsClient::builder()
                    .api_key(key.as_ref())
                    .build()?;
                Ok(LMClient::OpenAI(openai::completion::CompletionModel::new(
                    client, model_id,
                )))
            }
            "anthropic" => {
                debug!("selecting anthropic provider");
                let key = Self::get_api_key(api_key, "ANTHROPIC_API_KEY")?;
                let client = anthropic::Client::builder().api_key(key.as_ref()).build()?;
                Ok(LMClient::Anthropic(
                    anthropic::completion::CompletionModel::new(client, model_id),
                ))
            }
            "gemini" => {
                debug!("selecting gemini provider");
                let key = Self::get_api_key(api_key, "GEMINI_API_KEY")?;
                let client = gemini::Client::<reqwest::Client>::builder()
                    .api_key(key.as_ref())
                    .build()?;
                Ok(LMClient::Gemini(gemini::completion::CompletionModel::new(
                    client, model_id,
                )))
            }
            "ollama" => {
                debug!("selecting ollama provider");
                let client = ollama::Client::builder().api_key(Nothing).build()?;
                Ok(LMClient::Ollama(ollama::CompletionModel::new(
                    client, model_id,
                )))
            }
            "openrouter" => {
                debug!("selecting openrouter provider");
                let key = Self::get_api_key(api_key, "OPENROUTER_API_KEY")?;
                let client = openrouter::Client::builder()
                    .api_key(key.as_ref())
                    .build()?;
                Ok(LMClient::OpenRouter(
                    openrouter::completion::CompletionModel::new(client, model_id),
                ))
            }
            "groq" => {
                debug!("selecting groq provider");
                let key = Self::get_api_key(api_key, "GROQ_API_KEY")?;
                let client = groq::Client::builder().api_key(key.as_ref()).build()?;
                Ok(LMClient::Groq(groq::CompletionModel::new(client, model_id)))
            }
            _ => {
                warn!(provider, "unsupported provider");
                anyhow::bail!(
                    "Unsupported provider: {}. Supported providers are: openai, anthropic, gemini, groq, openrouter, ollama",
                    provider
                );
            }
        }
    }

    /// Convert a concrete completion model to LMClient
    ///
    /// This function accepts concrete types that can be converted to LMClient.
    /// The enum_dispatch macro automatically generates From implementations for
    /// each variant type, so you can use this with any concrete completion model.
    pub fn from_custom<T: Into<LMClient>>(client: T) -> Self {
        client.into()
    }
}

#[cfg(test)]
mod anthropic_tool_name_tests {
    use super::anthropic_safe_tool_name;

    #[test]
    fn dotted_tool_names_become_anthropic_safe() {
        assert_eq!(anthropic_safe_tool_name("sme.cash_movement"), "sme_cash_movement");
        assert_eq!(anthropic_safe_tool_name("list_accounts"), "list_accounts");
        assert_eq!(anthropic_safe_tool_name("a-b_c"), "a-b_c");
        assert!(anthropic_safe_tool_name(&"x".repeat(80)).len() <= 64);
    }
}
