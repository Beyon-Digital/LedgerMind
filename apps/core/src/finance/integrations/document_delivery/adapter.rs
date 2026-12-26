//! The send-side boundary (handoff §7.5 "fake SMTP/provider adapters",
//! §25 "no real customer email in CI"): [`DeliveryAdapter`] is the seam
//! a real sender implements later; [`RecordedSink`] is the deterministic
//! in-process fake the suite and CI use.
//!
//! Two rules make the boundary exactly-once-safe:
//!
//! - it runs OUTSIDE any database transaction — the lease commits before
//!   the send, the outcome commits in a fresh fenced tx
//!   (contracts/v1/lock-order-and-transactions);
//! - every send is keyed by `msg.provider_message_key`: a second send
//!   under the same key MUST return the recorded receipt with
//!   `deduplicated: true` and MUST NOT send again. That provider-side
//!   dedupe is what makes a crashed attempt safe to retry — the durable
//!   "sent or not" record lives at the boundary, not in process memory.

use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::pin::Pin;
use std::sync::Mutex;

use super::types::{OutboundMessage, SendReceipt};
use crate::finance::jobs::types::Failure;

/// The delivery adapter contract — production drivers implement this per
/// provider (SMTP relay, transactional-email API); the lane performs no
/// network I/O itself.
pub trait DeliveryAdapter: Send + Sync {
    /// Send the pinned message. `Ok` returns the provider receipt; `Err`
    /// carries a classified [`Failure`] (retryable → backoff, permanent
    /// → dead-letter). Implementations MUST dedupe on
    /// `msg.provider_message_key`.
    fn send<'a>(
        &'a self,
        msg: &'a OutboundMessage,
    ) -> Pin<Box<dyn Future<Output = Result<SendReceipt, Failure>> + Send + 'a>>;

    /// Whether what is sent reaches a real person. Such an adapter only ever
    /// gets a message pinned for a customer; an intent without one is parked
    /// (`content_not_pinned`), never sent as the internal artifact.
    fn customer_facing(&self) -> bool {
        false
    }
}

/// One accepted send recorded by [`RecordedSink`] — the fake's mail
/// spool, inspectable by tests.
#[derive(Debug, Clone)]
pub struct RecordedSend {
    pub provider_message_key: String,
    pub intent_id: String,
    pub document_number: String,
    pub recipient_address: String,
    pub subject: String,
    pub content_hash: String,
    pub provider_ref: String,
    pub attempt_no: i32,
}

#[derive(Default)]
struct SinkState {
    /// Accepted sends keyed by provider message key — the provider-side
    /// dedupe record.
    by_key: HashMap<String, RecordedSend>,
    /// Accepted sends in send order.
    order: Vec<String>,
    /// Scripted failures keyed by provider message key — each send pops
    /// the next scripted failure; an empty queue falls through to accept.
    scripted: HashMap<String, VecDeque<Failure>>,
    /// Keys that fail forever — the permanent-poison probe.
    always_fail: HashMap<String, Failure>,
}

/// The deterministic in-process sink — the "recorded delivery adapter"
/// the handoff requires instead of real SMTP. Dedupes on
/// `provider_message_key` exactly like a real provider's idempotency
/// key: a resend under a recorded key answers the original receipt with
/// `deduplicated: true` and records nothing new.
#[derive(Default)]
pub struct RecordedSink {
    state: Mutex<SinkState>,
}

impl RecordedSink {
    pub fn new() -> Self {
        Self::default()
    }

    /// Fail the next `n` sends for `provider_key` with this classified
    /// failure (popped in order), then accept.
    pub fn fail_next(&self, provider_key: &str, failure: Failure, n: usize) {
        let mut st = self.state.lock().expect("sink lock");
        let q = st.scripted.entry(provider_key.to_string()).or_default();
        for _ in 0..n {
            q.push_back(failure.clone());
        }
    }

    /// Fail every send for `provider_key` — the permanent-poison probe.
    pub fn fail_always(&self, provider_key: &str, failure: Failure) {
        let mut st = self.state.lock().expect("sink lock");
        st.always_fail.insert(provider_key.to_string(), failure);
    }

    /// Every accepted send, in order.
    pub fn sends(&self) -> Vec<RecordedSend> {
        let st = self.state.lock().expect("sink lock");
        st.order.iter().map(|k| st.by_key[k].clone()).collect()
    }

    /// Count of accepted sends — the double-send probe.
    pub fn send_count(&self) -> usize {
        self.state.lock().expect("sink lock").order.len()
    }
}

impl DeliveryAdapter for RecordedSink {
    fn send<'a>(
        &'a self,
        msg: &'a OutboundMessage,
    ) -> Pin<Box<dyn Future<Output = Result<SendReceipt, Failure>> + Send + 'a>> {
        Box::pin(async move {
            let mut st = self.state.lock().expect("sink lock");
            if let Some(f) = st.always_fail.get(&msg.provider_message_key) {
                return Err(f.clone());
            }
            if let Some(q) = st.scripted.get_mut(&msg.provider_message_key) {
                if let Some(f) = q.pop_front() {
                    return Err(f);
                }
            }
            if let Some(existing) = st.by_key.get(&msg.provider_message_key) {
                // Provider-side dedupe: the key already produced a send —
                // answer its receipt, record nothing new.
                return Ok(SendReceipt {
                    provider_ref: Some(existing.provider_ref.clone()),
                    deduplicated: true,
                    detail: None,
                });
            }
            let provider_ref = format!("sink-ref-{:04}", st.order.len() + 1);
            st.by_key.insert(
                msg.provider_message_key.clone(),
                RecordedSend {
                    provider_message_key: msg.provider_message_key.clone(),
                    intent_id: msg.intent_id.to_string(),
                    document_number: msg.document_number.clone(),
                    recipient_address: msg.recipient_address.clone(),
                    subject: msg.subject.clone(),
                    content_hash: msg.content_hash.clone(),
                    provider_ref: provider_ref.clone(),
                    attempt_no: msg.attempt_no,
                },
            );
            st.order.push(msg.provider_message_key.clone());
            Ok(SendReceipt {
                provider_ref: Some(provider_ref),
                deduplicated: false,
                detail: None,
            })
        })
    }
}
