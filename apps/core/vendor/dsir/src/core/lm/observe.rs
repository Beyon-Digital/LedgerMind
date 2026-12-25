//! LEDGERMIND PATCH (vendored dsir): one observer that sees every completion
//! this crate asks a provider for, exactly as it is sent and as it returns.
//!
//! `LM` makes completions in three places (the first request of a call, each
//! round of the tool loop, and the streaming call); all three go through
//! [`observed`]. An observer can refuse a call before it is sent and an answer
//! before it is handed back. With no observer installed nothing changes.

use std::sync::{Arc, OnceLock};

/// For implementors, which need not depend on these crates themselves.
pub use ::anyhow;
pub use ::async_trait::async_trait;

use ::anyhow::Result;
use rig::OneOrMany;
use rig::completion::{AssistantContent, CompletionError, CompletionRequest, CompletionResponse};

use super::LmUsage;

/// Sees every completion of the process.
#[async_trait]
pub trait CallObserver: Send + Sync {
    /// Called before the request is sent. An error refuses the call. `None`
    /// lets it go on unobserved.
    async fn before(
        &self,
        model: &str,
        request: &CompletionRequest,
    ) -> Result<Option<Box<dyn ObservedCall>>>;
}

/// One call an observer is following.
#[async_trait]
pub trait ObservedCall: Send {
    /// Whether the text must not reach anyone before [`ObservedCall::answered`]
    /// returned: a streaming call then hands its text over in one piece.
    fn holds_text(&self) -> bool {
        false
    }

    /// The provider answered. An error withholds the answer from the caller.
    async fn answered(
        self: Box<Self>,
        choice: &OneOrMany<AssistantContent>,
        usage: &LmUsage,
    ) -> Result<()>;

    /// The provider failed.
    async fn failed(self: Box<Self>, error: &str);
}

static OBSERVER: OnceLock<Arc<dyn CallObserver>> = OnceLock::new();

/// Install the process's observer. `false` when one is installed already.
pub fn set_call_observer(observer: Arc<dyn CallObserver>) -> bool {
    OBSERVER.set(observer).is_ok()
}

/// Announce a request to the observer, if there is one.
pub(crate) async fn begin(
    model: &str,
    request: &CompletionRequest,
) -> Result<Option<Box<dyn ObservedCall>>> {
    match OBSERVER.get() {
        Some(observer) => observer.before(model, request).await,
        None => Ok(None),
    }
}

/// Tell the observer how the call ended, and give the answer on only if it
/// does not object.
pub(crate) async fn finish(
    call: Option<Box<dyn ObservedCall>>,
    outcome: std::result::Result<CompletionResponse<()>, CompletionError>,
) -> Result<CompletionResponse<()>> {
    match (call, outcome) {
        (Some(call), Ok(response)) => {
            call.answered(&response.choice, &LmUsage::from(response.usage))
                .await?;
            Ok(response)
        }
        (Some(call), Err(error)) => {
            call.failed(&error.to_string()).await;
            Err(error.into())
        }
        (None, outcome) => Ok(outcome?),
    }
}
