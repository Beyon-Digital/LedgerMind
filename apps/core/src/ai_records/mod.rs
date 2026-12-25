//! Records of every AI call: what was asked, what came back, who asked.
//!
//! A workspace's calls are kept in its own schema (`ai_call_records`); calls
//! made through the hosted relay name no workspace and are kept under the
//! account that made them (`global_catalog.relay_call_records`). Text is sealed
//! with a key of its own per workspace or account ([`keys`]).
//!
//! * [`observer`] sits inside the model client and sees every completion this
//!   process asks for, exactly as sent. Who asked travels beside the call: wrap
//!   the call in [`attributed`]. A call nobody attributed is refused while
//!   recording is required, so a new call site cannot be silently unrecorded.
//! * [`relay_begin`] does the same for the relay, which has no model client.
//! * A call whose request cannot be recorded is not sent; an answer that cannot
//!   be recorded is withheld ([`policy`] says when recording is required).
//! * [`moderation`] checks content; [`purge`] removes old records; [`http`] is
//!   the workspace's own log.

use std::future::Future;
use std::sync::{Arc, OnceLock};

use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::admin::crypto::{SecretBox, SecretsError};
use crate::admin::settings;
use crate::db::DbRegistry;

pub mod http;
pub mod keys;
pub mod moderation;
pub mod observer;
pub mod purge;
pub mod store;

pub use store::{Place, Side};

/// Why a model call was refused, or its answer withheld.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// The call could not be recorded and recording is required.
    NotRecorded,
    /// An operator stopped this person from using AI.
    PersonBlocked,
    /// A content check stopped the request or the answer.
    ContentBlocked,
    /// Content must be checked and could not be.
    NotChecked,
}

impl Refusal {
    pub fn code(self) -> &'static str {
        match self {
            Refusal::NotRecorded => "ai_record_unavailable",
            Refusal::PersonBlocked => "ai_blocked",
            Refusal::ContentBlocked => "ai_content_blocked",
            Refusal::NotChecked => "ai_check_unavailable",
        }
    }

    pub fn message(self) -> &'static str {
        match self {
            Refusal::NotRecorded => {
                "AI is not available: this call could not be recorded, and every call must be."
            }
            Refusal::PersonBlocked => "AI has been turned off for your account.",
            Refusal::ContentBlocked => "This was stopped by a content check.",
            Refusal::NotChecked => "AI is not available: content cannot be checked right now.",
        }
    }
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.message())
    }
}

impl std::error::Error for Refusal {}

/// Who a model call is made for. Cloned freely; every clone shares the same
/// refusal slot, so the call site can read why its call was refused after the
/// model client has turned the refusal into an error of its own.
#[derive(Clone, Debug)]
pub struct Caller {
    /// The workspace; `None` only for [`Caller::probe`].
    pub tenant_id: Option<Uuid>,
    /// The person; `None` when nobody was present (a live eval).
    pub user_id: Option<Uuid>,
    pub purpose: &'static str,
    pub run_id: Option<Uuid>,
    pub conversation_id: Option<Uuid>,
    refusal: Arc<OnceLock<Refusal>>,
}

impl Caller {
    pub fn new(tenant_id: Uuid, user_id: Option<Uuid>, purpose: &'static str) -> Self {
        Caller {
            tenant_id: Some(tenant_id),
            user_id,
            purpose,
            run_id: None,
            conversation_id: None,
            refusal: Arc::default(),
        }
    }

    /// The signed-in person and workspace of a request. A context whose ids are
    /// not UUIDs cannot be recorded and reads as unattributed.
    pub fn from_ctx(ctx: &crate::auth::TenantContext, purpose: &'static str) -> Option<Self> {
        let tenant_id = Uuid::parse_str(&ctx.tenant_id).ok()?;
        Some(Self::new(
            tenant_id,
            Uuid::parse_str(&ctx.user_id).ok(),
            purpose,
        ))
    }

    /// An operator's connection test: fixed words of our own, nobody's content.
    pub fn probe() -> Self {
        Caller {
            tenant_id: None,
            user_id: None,
            purpose: "probe",
            run_id: None,
            conversation_id: None,
            refusal: Arc::default(),
        }
    }

    pub fn of_run(mut self, run_id: Uuid, conversation_id: Uuid) -> Self {
        self.run_id = Some(run_id);
        self.conversation_id = Some(conversation_id);
        self
    }

    /// Why a call of this caller was refused, if one was.
    pub fn refused(&self) -> Option<Refusal> {
        self.refusal.get().copied()
    }

    fn refuse(&self, refusal: Refusal) -> Refusal {
        // The first reason stands.
        let _ = self.refusal.set(refusal);
        refusal
    }
}

tokio::task_local! {
    static CALLER: Caller;
}

/// Run `work` with every model call in it attributed to `caller`. A task that
/// `work` spawns is not covered.
///
/// `work` goes to the heap first: an agent run is a very large future, and
/// each `async fn` it passed through by value kept a copy of its own.
pub fn attributed<F: Future>(caller: Caller, work: F) -> impl Future<Output = F::Output> {
    CALLER.scope(caller, Box::pin(work))
}

/// [`attributed`] where the caller may be unknown; the calls then count as
/// unattributed.
pub fn attributed_opt<F: Future>(
    caller: Option<Caller>,
    work: F,
) -> impl Future<Output = F::Output> {
    let work = Box::pin(work);
    async move {
        match caller {
            Some(caller) => CALLER.scope(caller, work).await,
            None => work.await,
        }
    }
}

// ---------------------------------------------------------------------------
// Whether to record
// ---------------------------------------------------------------------------

/// What an operator chose in the `ai_records` platform setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Every call is recorded or refused.
    Required,
    /// Record when it is possible, and carry on when it is not.
    WhenPossible,
    Off,
}

impl Mode {
    pub fn parse(raw: &str) -> Option<Mode> {
        match raw {
            "required" => Some(Mode::Required),
            "when_possible" => Some(Mode::WhenPossible),
            "off" => Some(Mode::Off),
            _ => None,
        }
    }
}

/// The state of the master key that seals the data keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyState {
    Ready,
    /// None was ever set up.
    Missing,
    /// One is set and cannot be used.
    Broken,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Policy {
    /// Record; refuse the call if that fails.
    Must,
    /// Record; carry on if that fails.
    Try,
    Skip,
    Refuse,
}

impl Policy {
    /// As the operators' settings and health pages show it.
    pub fn as_str(self) -> &'static str {
        match self {
            Policy::Must => "required",
            Policy::Try => "when_possible",
            Policy::Skip => "not_recording",
            Policy::Refuse => "refusing_calls",
        }
    }
}

/// Whether a call is recorded. A key that is set but broken always refuses
/// (unless recording is off): somebody meant calls to be recorded. With no key
/// at all, only an explicit `required` refuses, because the installation was
/// never set up to record.
pub fn policy(chosen: Option<Mode>, key: KeyState) -> Policy {
    match (chosen, key) {
        (Some(Mode::Off), _) => Policy::Skip,
        (Some(Mode::WhenPossible), KeyState::Ready) => Policy::Try,
        (Some(Mode::WhenPossible), KeyState::Missing) => Policy::Skip,
        (None | Some(Mode::Required), KeyState::Ready) => Policy::Must,
        (None, KeyState::Missing) => Policy::Skip,
        (Some(Mode::Required), KeyState::Missing) => Policy::Refuse,
        (_, KeyState::Broken) => Policy::Refuse,
    }
}

/// The `ai_records` platform setting as it applies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Choice {
    pub mode: Option<Mode>,
    pub retention_days: i64,
    pub min_retention_days: i64,
}

/// How long records are kept when nobody chose.
pub const DEFAULT_RETENTION_DAYS: i64 = 365;
/// The shortest period a workspace may choose when an operator set none.
pub const DEFAULT_MIN_RETENTION_DAYS: i64 = 90;
pub const MAX_RETENTION_DAYS: i64 = 36_500;

pub fn choice_from(stored: Option<&Value>) -> Choice {
    let days = |field: &str, default: i64| {
        stored
            .and_then(|value| value.get(field))
            .and_then(Value::as_i64)
            .filter(|days| (1..=MAX_RETENTION_DAYS).contains(days))
            .unwrap_or(default)
    };
    let min = days("min_retention_days", DEFAULT_MIN_RETENTION_DAYS);
    Choice {
        mode: stored
            .and_then(|value| value.get("mode"))
            .and_then(Value::as_str)
            .and_then(Mode::parse),
        min_retention_days: min,
        // A platform period below its own minimum is the minimum.
        retention_days: days("retention_days", DEFAULT_RETENTION_DAYS).max(min),
    }
}

/// The setting in force: the database, else what this process last read.
pub async fn choice(registry: &DbRegistry) -> Choice {
    match settings::load(registry, settings::AI_RECORDS).await {
        Ok(stored) => choice_from(stored.as_ref().map(|setting| &setting.value)),
        Err(_) => {
            let held = settings::cached(settings::AI_RECORDS);
            choice_from(held.as_ref().map(|setting| &setting.value))
        }
    }
}

/// The master key's state now (it is read from where [`keys::master`] says).
pub fn key_state() -> KeyState {
    match keys::master() {
        Ok(_) => KeyState::Ready,
        Err(SecretsError::NotConfigured) => KeyState::Missing,
        Err(_) => KeyState::Broken,
    }
}

// ---------------------------------------------------------------------------
// What is recorded
// ---------------------------------------------------------------------------

/// Replace the contents of every file in a request or an answer by its size and
/// digest. The file itself is kept where the person put it; a copy inside each
/// model turn that mentions it would be many times its size.
///
/// A file is what a message carries in the place of one, and is encoded as one.
/// Anything else, whatever it looks like, is text, and stays as it was sent.
pub fn without_files(value: &mut Value) {
    if let Some(messages) = value.get_mut("messages").and_then(Value::as_array_mut) {
        messages.iter_mut().for_each(files_of_message);
    }
    // A relayed answer in the provider's own shape; ours is a message itself.
    if let Some(choices) = value.get_mut("choices").and_then(Value::as_array_mut) {
        for message in choices.iter_mut().filter_map(|c| c.get_mut("message")) {
            files_of_message(message);
        }
    }
    files_of_message(value);
}

fn files_of_message(message: &mut Value) {
    for place in ["content", "images"] {
        if let Some(parts) = message.get_mut(place).and_then(Value::as_array_mut) {
            parts.iter_mut().for_each(file_of_part);
        }
    }
}

fn file_of_part(part: &mut Value) {
    let kind = part.get("type").and_then(Value::as_str).unwrap_or_default();
    match kind {
        "toolresult" | "tool_result" => files_of_message(part),
        "image_url" => {
            if let Some(url) = part.pointer_mut("/image_url/url") {
                remove_data_url(url);
            }
        }
        "file" => {
            if let Some(data) = part.pointer_mut("/file/file_data") {
                remove_data_url(data);
            }
        }
        "input_audio" => {
            if let Some(data) = part.pointer_mut("/input_audio/data") {
                if data.as_str().is_some_and(is_base64) {
                    *data = json!({ "removed": fingerprint(data) });
                }
            }
        }
        // The model client's own shape. A picture in an answer has no `type`.
        "" | "image" | "audio" | "video" | "document" => {
            let Some(data) = part.get_mut("data").and_then(Value::as_object_mut) else {
                return;
            };
            let is_file = match (data.get("type").and_then(Value::as_str), data.get("value")) {
                (Some("base64"), Some(Value::String(text))) => is_base64(text),
                (Some("raw"), Some(Value::Array(bytes))) => bytes
                    .iter()
                    .all(|byte| byte.as_u64().is_some_and(|byte| byte <= 255)),
                _ => false,
            };
            if is_file {
                if let Some(content) = data.remove("value") {
                    data.insert("removed".into(), fingerprint(&content));
                }
            }
        }
        _ => {}
    }
}

/// An OpenAI-shaped request carries files as data URLs.
fn remove_data_url(value: &mut Value) {
    let kind = value
        .as_str()
        .and_then(|text| text.split_once(";base64,"))
        .filter(|(kind, data)| {
            kind.starts_with("data:")
                && kind.len() <= 200
                && !kind.contains(char::is_whitespace)
                && is_base64(data)
        })
        .map(|(kind, _)| kind.split(';').next().unwrap_or(kind).to_string());
    if let Some(kind) = kind {
        *value = json!({ "type": kind, "removed": fingerprint(value) });
    }
}

fn is_base64(text: &str) -> bool {
    !text.is_empty()
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'-' | b'_' | b'='))
}

fn fingerprint(content: &Value) -> Value {
    let bytes = match content {
        Value::String(text) => text.clone().into_bytes(),
        other => other.to_string().into_bytes(),
    };
    let digest = Sha256::digest(&bytes);
    let hex: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
    json!({ "encoded_bytes": bytes.len(), "sha256_of_encoded": hex })
}

/// What a content check reads of a recorded request.
///
/// In a workspace the request is ours but for the person's own words. A relayed
/// one is the caller's from end to end, whatever role each message claims.
pub fn checked_text(place: Place, request: &Value) -> String {
    let messages = request.get("messages").unwrap_or(&Value::Null);
    match place {
        Place::Workspace(_) => last_words(messages),
        Place::Account(_) => every_word(messages),
    }
}

/// Every text in every message, the newest message first. Files were taken out
/// before, and the names of a message's own parts say nothing.
fn every_word(messages: &Value) -> String {
    fn collect<'a>(value: &'a Value, words: &mut Vec<&'a str>) {
        match value {
            Value::String(text) => words.push(text),
            Value::Array(items) => items.iter().for_each(|item| collect(item, words)),
            Value::Object(map) => map
                .iter()
                .filter(|(name, _)| !matches!(name.as_str(), "role" | "type" | "removed"))
                .for_each(|(_, item)| collect(item, words)),
            _ => {}
        }
    }
    let mut words = Vec::new();
    match messages {
        Value::Array(messages) => messages
            .iter()
            .rev()
            .for_each(|message| collect(message, &mut words)),
        other => collect(other, &mut words),
    }
    words.join("\n")
}

/// The last thing the person said in a request. Tool results and our own
/// instructions are not theirs.
pub fn last_words(messages: &Value) -> String {
    let Some(messages) = messages.as_array() else {
        return String::new();
    };
    messages
        .iter()
        .rev()
        .filter(|message| message.get("role").and_then(Value::as_str) == Some("user"))
        .map(|message| texts_of(message.get("content")))
        .find(|text| !text.trim().is_empty())
        .unwrap_or_default()
}

/// The plain text of a message's content: a string, or its text parts.
pub fn texts_of(content: Option<&Value>) -> String {
    match content {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Array(parts)) => parts
            .iter()
            // A tool result nests its own content and is not a person's words.
            .filter(|part| {
                !matches!(
                    part.get("type").and_then(Value::as_str),
                    Some("toolresult" | "tool_result")
                )
            })
            .filter_map(|part| part.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

// ---------------------------------------------------------------------------
// One call
// ---------------------------------------------------------------------------

/// A call that was let through: its open record, when it has one, and what the
/// content checks want.
pub struct Call {
    registry: Arc<DbRegistry>,
    caller: Caller,
    place: Place,
    record: Option<store::Open>,
    must: bool,
    checks: moderation::Checks,
}

/// The tokens a provider reported.
#[derive(Debug, Clone, Copy, Default)]
pub struct Tokens {
    pub prompt: i64,
    pub completion: i64,
}

/// Judge, record and check a request before it is sent.
async fn begin(
    registry: Arc<DbRegistry>,
    caller: Caller,
    place: Place,
    model: &str,
    request: &Value,
) -> Result<Call, Refusal> {
    if let Some(person) = caller.user_id {
        match moderation::is_blocked(&registry, person).await {
            Ok(false) => {}
            Ok(true) => return Err(caller.refuse(Refusal::PersonBlocked)),
            Err(error) => {
                // Not knowing is not permission.
                tracing::error!(%error, "could not read whether a person's AI is stopped");
                return Err(caller.refuse(Refusal::NotRecorded));
            }
        }
    }
    let decided = policy(choice(&registry).await.mode, key_state());
    let must = decided == Policy::Must;
    let record = match decided {
        Policy::Refuse => return Err(caller.refuse(Refusal::NotRecorded)),
        Policy::Skip => None,
        Policy::Must | Policy::Try => {
            match store::open(&registry, place, &caller, model, request).await {
                Ok(open) => Some(open),
                Err(error) => {
                    tracing::error!(%error, purpose = caller.purpose, "an AI call could not be recorded");
                    if must {
                        return Err(caller.refuse(Refusal::NotRecorded));
                    }
                    None
                }
            }
        }
    };
    let call = Call {
        checks: moderation::Checks::load(&registry).await,
        registry,
        caller,
        place,
        record,
        must,
    };
    if let Err(refusal) = call.check_request(&checked_text(place, request)).await {
        if let Some(record) = &call.record {
            let ended = store::finish(
                &call.registry,
                call.place,
                record,
                store::Ending::Blocked,
                None,
                Tokens::default(),
            );
            if let Err(error) = ended.await {
                tracing::error!(%error, "a blocked AI call could not be closed");
            }
        }
        return Err(call.caller.refuse(refusal));
    }
    Ok(call)
}

/// Record and check a call the relay is about to forward.
pub async fn relay_begin(
    registry: &Arc<DbRegistry>,
    account: Uuid,
    model: &str,
    body: &Value,
) -> Result<Call, Refusal> {
    let mut request = body.clone();
    without_files(&mut request);
    let caller = Caller {
        user_id: Some(account),
        purpose: crate::copilot::metering::PURPOSE_RELAY,
        ..Caller::probe()
    };
    begin(
        registry.clone(),
        caller,
        Place::Account(account),
        model,
        &request,
    )
    .await
}

impl Call {
    /// Whether the answer must not be shown before [`Call::answered`] returned.
    pub fn holds_text(&self) -> bool {
        self.checks.answer == moderation::Direction::Block
    }

    async fn check_request(&self, said: &str) -> Result<(), Refusal> {
        self.check(self.checks.prompt, moderation::PROMPT, said)
            .await
    }

    /// Run one direction's check: inline when it can stop the call, otherwise
    /// beside it.
    async fn check(
        &self,
        direction: moderation::Direction,
        surface: &'static str,
        text: &str,
    ) -> Result<(), Refusal> {
        if direction == moderation::Direction::Off || text.trim().is_empty() {
            return Ok(());
        }
        let subject = moderation::Subject {
            surface,
            tenant_id: self.caller.tenant_id,
            user_id: self.caller.user_id,
            record_id: self.record.as_ref().map(|record| record.id),
        };
        if direction == moderation::Direction::Block {
            return match self.checks.run(&self.registry, &subject, text).await {
                Ok(false) => Ok(()),
                Ok(true) => Err(Refusal::ContentBlocked),
                Err(error) => {
                    tracing::error!(%error, surface, "content could not be checked");
                    Err(Refusal::NotChecked)
                }
            };
        }
        let (registry, checks, text) =
            (self.registry.clone(), self.checks.clone(), text.to_string());
        tokio::spawn(async move {
            if let Err(error) = checks.run(&registry, &subject, &text).await {
                tracing::warn!(%error, surface, "content could not be checked");
            }
        });
        Ok(())
    }

    /// The answer arrived: check it, record it, and say whether it may be
    /// handed on. `text` is what a person would read of it.
    pub async fn answered(self, answer: &Value, text: &str, tokens: Tokens) -> Result<(), Refusal> {
        let verdict = self
            .check(self.checks.answer, moderation::ANSWER, text)
            .await;
        if let Some(record) = &self.record {
            let ending = if verdict.is_ok() {
                store::Ending::Answered
            } else {
                store::Ending::Blocked
            };
            let mut stored = answer.clone();
            without_files(&mut stored);
            if let Err(error) =
                store::finish_firmly(&self.registry, self.place, record, ending, &stored, tokens)
                    .await
            {
                tracing::error!(%error, record = %record.id, "an AI answer could not be recorded");
                if self.must {
                    return Err(self.caller.refuse(Refusal::NotRecorded));
                }
            }
        }
        verdict.map_err(|refusal| self.caller.refuse(refusal))
    }

    /// The provider failed. Best effort: the call is over either way.
    pub async fn failed(self, error: &str) {
        let Some(record) = &self.record else {
            return;
        };
        let why: String = error.chars().take(2_000).collect();
        let answer = json!({ "error": why });
        let ended = store::finish(
            &self.registry,
            self.place,
            record,
            store::Ending::Failed,
            Some(&answer),
            Tokens::default(),
        );
        if let Err(error) = ended.await {
            tracing::error!(%error, record = %record.id, "a failed AI call could not be closed");
        }
    }
}

/// How long a workspace keeps its records: its own period when it set one and
/// that is allowed, never below the platform's minimum.
pub fn retention_days(choice: &Choice, own: Option<i64>) -> i64 {
    own.unwrap_or(choice.retention_days)
        .clamp(choice.min_retention_days, MAX_RETENTION_DAYS)
}

/// Seal and open with a data key, bound to the record and its side.
pub(crate) fn aad(place: Place, id: Uuid, side: Side) -> Vec<u8> {
    let (kind, owner) = place.scope();
    format!(
        "ledgermind/ai-record/v1\0{kind}\0{owner}\0{id}\0{}",
        side.as_str()
    )
    .into_bytes()
}

pub(crate) type DataKey = Arc<SecretBox>;

#[cfg(test)]
mod tests;
