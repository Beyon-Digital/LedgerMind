//! `finance::integrations::payments::connector` — the §7.4 connector
//! contract. A `PaymentConnector` is the ONLY boundary between the kernel
//! and a PSP: every real adapter (stripe/adyen-style) slots in by
//! implementing this trait. The lane ships `ScriptedSandboxConnector` —
//! a deterministic in-process fake: no network, no real money, no real
//! credentials.
//!
//! Contract obligations (handoff §7.4):
//! - `descriptor()` declares: supported operations, sandbox/live modes,
//!   required credentials, auth method, webhook signature verifier,
//!   dedupe strategy, pagination, rate-limit behavior, idempotency
//!   semantics for `submit`, and the replay window.
//! - `submit` returns a TYPED outcome — `Accepted` carries the provider
//!   reference; `Rejected` is a definitive refusal; `Ambiguous` is the
//!   may-or-may-not-have-happened case that must park OUTCOME_UNKNOWN
//!   (never blindly retried).
//! - `status` answers the provider's truth for a submitted payment —
//!   recovery reconciles by querying, never by re-submitting.
//! - `settlement_report` returns the provider's batch settlement report
//!   (payouts, fees, netting) for a window.
//!
//! Webhook signing (`sha256-ts-v1`): `signature = hex(sha256("{secret}.
//! {unix_ts}.{raw_body}"))` verified against the RAW bytes; freshness is
//! `|now − ts| ≤ replay_window_secs`. The scheme is deliberately
//! deterministic — tests sign locally, no secrets or network.

use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::pin::Pin;
use std::sync::Mutex;

use serde_json::Value;

use super::digest;

/// The connector's declared contract card (§7.4). A real adapter fills
/// this with its provider's actual surface; the dispatch path only
/// consults declared fields — nothing is hard-coded per provider.
#[derive(Debug, Clone)]
pub struct ConnectorDescriptor {
    /// Provider identity (e.g. `"sandbox-psp"`, `"stripe"`).
    pub provider_id: String,
    /// Operations the adapter implements
    /// (`payment.submit`, `payment.status`, `settlement.report.pull`,
    /// `webhook`).
    pub supported_operations: Vec<String>,
    /// Declared execution modes (`SANDBOX`, `LIVE`).
    pub modes: Vec<String>,
    /// Credential slots the adapter needs (never the secrets themselves).
    pub required_credentials: Vec<String>,
    /// e.g. `bearer_api_key` / `oauth`.
    pub auth_method: String,
    /// The webhook signature verifier id — `sha256-ts-v1` here.
    pub webhook_verifier: String,
    /// How the provider dedupes (`provider_event_id`,
    /// `provider_idempotency_key`).
    pub dedupe_strategy: String,
    /// Pagination contract for list endpoints (`cursor:next_cursor` etc).
    pub pagination: String,
    /// Rate-limit behavior the dispatch layer must honor.
    pub rate_limit: String,
    /// Whether `submit` is safely repeatable under the same provider
    /// idempotency key. `false` parks an ambiguous submit OUTCOME_UNKNOWN.
    pub idempotent_submit: bool,
    /// Webhook freshness window, seconds.
    pub replay_window_secs: i64,
}

/// What `submit` carries — exactly the intent's approved material plus the
/// stable provider idempotency key.
#[derive(Debug, Clone)]
pub struct SubmitRequest {
    /// `psp-pay:{intent_id}` — sent verbatim on every attempt.
    pub provider_idempotency_key: String,
    /// `psp-submit:{intent_id}` — the effect's execution key.
    pub dispatch_ref: String,
    pub intent_id: String,
    pub amount: String,
    pub currency: String,
    pub beneficiary_id: String,
    pub beneficiary_revision: i64,
    pub value_date: String,
}

/// The connector's typed answer to `submit`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SubmitOutcome {
    /// Provider accepted the submission — `provider_ref` is its reference.
    /// `deduplicated` marks a repeat under the same idempotency key.
    Accepted {
        provider_ref: String,
        deduplicated: bool,
    },
    /// Provider definitively refused — a permanent failure.
    Rejected { code: String, reason: String },
    /// Transport lost the answer — may-or-may-not-have-happened. The
    /// dispatch layer parks this as OUTCOME_UNKNOWN (non-idempotent) or
    /// schedules a redrive (idempotent); it NEVER silently resubmits.
    Ambiguous,
}

/// The provider's reported state for a submitted payment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProviderPaymentStatus {
    /// Registered but not yet processed.
    Pending,
    /// In-flight at the provider.
    Submitted,
    /// Money moved — carries the provider's settlement event id so the
    /// reconcile path books through the same provider-source dedupe the
    /// webhook path uses.
    Settled { settle_event_id: String },
    /// Definitively failed.
    Failed { code: String, reason: String },
    /// The provider has no record of this idempotency key.
    NotFound,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderStatus {
    pub status: ProviderPaymentStatus,
    pub provider_ref: Option<String>,
    pub amount: Option<String>,
    pub currency: Option<String>,
}

/// A settlement-report pull window.
#[derive(Debug, Clone)]
pub struct SettlementQuery {
    pub connection_key: String,
    pub window_from: String,
    pub window_to: String,
}

/// One normalized settlement entry — statement-line-like, content-
/// derived identity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettlementEntry {
    /// Provider-side entry identity (staged as `provider_ref`).
    pub entry_id: String,
    pub kind: SettlementEntryKind,
    pub direction: EntryDirection,
    pub amount: String,
    pub currency: String,
    pub booking_date: String,
    pub value_date: Option<String>,
    pub description: String,
    /// When the entry references a payment we dispatched — the payout's
    /// own provider ref for that leg.
    pub provider_ref: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettlementEntryKind {
    Payout,
    Fee,
    Charge,
    Refund,
    Chargeback,
    Adjustment,
}

impl SettlementEntryKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Payout => "PAYOUT",
            Self::Fee => "FEE",
            Self::Charge => "CHARGE",
            Self::Refund => "REFUND",
            Self::Chargeback => "CHARGEBACK",
            Self::Adjustment => "ADJUSTMENT",
        }
    }
}

/// DEBIT = money leaving the funding account, CREDIT = money arriving.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryDirection {
    Debit,
    Credit,
}

impl EntryDirection {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Debit => "DEBIT",
            Self::Credit => "CREDIT",
        }
    }
}

/// A provider settlement report (batch).
#[derive(Debug, Clone)]
pub struct SettlementReport {
    pub provider_report_id: String,
    pub generated_at: String,
    pub entries: Vec<SettlementEntry>,
}

/// The async connector surface. `Pin<Box<dyn Future>>` so real adapters
/// can do IO while the scripted one answers synchronously.
pub trait PaymentConnector: Send + Sync {
    fn descriptor(&self) -> &ConnectorDescriptor;
    fn submit<'a>(
        &'a self,
        req: &'a SubmitRequest,
    ) -> Pin<Box<dyn Future<Output = SubmitOutcome> + Send + 'a>>;
    fn status<'a>(
        &'a self,
        provider_idempotency_key: &'a str,
    ) -> Pin<Box<dyn Future<Output = ProviderStatus> + Send + 'a>>;
    fn settlement_report<'a>(
        &'a self,
        query: &'a SettlementQuery,
    ) -> Pin<Box<dyn Future<Output = Option<SettlementReport>> + Send + 'a>>;
}

// ---------------------------------------------------------------------------
// ScriptedSandboxConnector — the deterministic fake
// ---------------------------------------------------------------------------

/// What the fake recorded for one `submit` attempt — tests assert on it
/// (e.g. a parked dispatch never blindly re-submits).
#[derive(Debug, Clone)]
pub struct RecordedSubmission {
    pub provider_idempotency_key: String,
    pub provider_ref: String,
    pub payload: SubmitRequest,
}

#[derive(Debug)]
struct Submission {
    provider_ref: String,
}

#[derive(Debug, Default)]
struct SandboxState {
    /// One-shot scripted submit outcomes (FIFO).
    scripted: VecDeque<SubmitOutcome>,
    /// The provider-side ledger — dedupe anchor is the idempotency key,
    /// so a redrive under the same key returns the same reference.
    submissions: HashMap<String, Submission>,
    /// Scripted status answers by idempotency key.
    statuses: HashMap<String, ProviderStatus>,
    /// Settlement reports the fake returns for any matching window query.
    reports: VecDeque<SettlementReport>,
    /// Call counters — tests prove no blind re-submission.
    submit_calls: usize,
    status_calls: usize,
    seq: usize,
}

/// The deterministic sandbox PSP. `new()` declares an idempotent submit
/// (safe redrive under the same provider key); `non_idempotent()`
/// declares a non-idempotent submit so an ambiguous outcome parks
/// OUTCOME_UNKNOWN instead of retrying.
pub struct ScriptedSandboxConnector {
    descriptor: ConnectorDescriptor,
    state: Mutex<SandboxState>,
}

impl ScriptedSandboxConnector {
    pub fn new() -> Self {
        Self::with_idempotent(true)
    }
    /// A connector whose `submit` is NOT safely repeatable — used to
    /// prove the OUTCOME_UNKNOWN contract.
    pub fn non_idempotent() -> Self {
        Self::with_idempotent(false)
    }
    fn with_idempotent(idempotent_submit: bool) -> Self {
        Self {
            descriptor: ConnectorDescriptor {
                provider_id: "sandbox-psp".to_string(),
                supported_operations: vec![
                    "payment.submit".to_string(),
                    "payment.status".to_string(),
                    "settlement.report.pull".to_string(),
                    "webhook".to_string(),
                ],
                modes: vec!["SANDBOX".to_string(), "LIVE".to_string()],
                required_credentials: vec![
                    "api_key".to_string(),
                    "webhook_secret".to_string(),
                ],
                auth_method: "bearer_api_key".to_string(),
                webhook_verifier: "sha256-ts-v1".to_string(),
                dedupe_strategy: "provider_event_id+provider_idempotency_key".to_string(),
                pagination: "cursor:next_cursor".to_string(),
                rate_limit: "scripted:none".to_string(),
                idempotent_submit,
                replay_window_secs: 300,
            },
            state: Mutex::new(SandboxState::default()),
        }
    }

    /// Queue a one-shot `submit` outcome — the next call consumes it.
    /// Default (unscripted) is a deterministic `Accepted`.
    pub fn push_submit(&self, outcome: SubmitOutcome) {
        self.state.lock().unwrap().scripted.push_back(outcome);
    }
    /// Script the provider's answer to `status` for an idempotency key.
    pub fn set_status(&self, provider_idempotency_key: &str, status: ProviderStatus) {
        self.state
            .lock()
            .unwrap()
            .statuses
            .insert(provider_idempotency_key.to_string(), status);
    }
    /// Register a settlement report `settlement_report` can be queried for.
    pub fn push_report(&self, report: SettlementReport) {
        self.state.lock().unwrap().reports.push_back(report);
    }

    pub fn submit_calls(&self) -> usize {
        self.state.lock().unwrap().submit_calls
    }
    pub fn status_calls(&self) -> usize {
        self.state.lock().unwrap().status_calls
    }
    /// Distinct provider-side submissions — dedupe means a redrive does
    /// not create a second payment at the provider.
    pub fn submission_count(&self) -> usize {
        self.state.lock().unwrap().submissions.len()
    }
    pub fn recorded(&self, provider_idempotency_key: &str) -> Option<String> {
        self.state
            .lock()
            .unwrap()
            .submissions
            .get(provider_idempotency_key)
            .map(|s| s.provider_ref.clone())
    }
}

impl Default for ScriptedSandboxConnector {
    fn default() -> Self {
        Self::new()
    }
}

impl PaymentConnector for ScriptedSandboxConnector {
    fn descriptor(&self) -> &ConnectorDescriptor {
        &self.descriptor
    }

    fn submit<'a>(
        &'a self,
        req: &'a SubmitRequest,
    ) -> Pin<Box<dyn Future<Output = SubmitOutcome> + Send + 'a>> {
        Box::pin(async move {
            let mut st = self.state.lock().unwrap();
            st.submit_calls += 1;
            // Provider-side idempotency: a repeat under the same key is
            // the same payment — deduplicated, never double-charged.
            if let Some(sub) = st.submissions.get(&req.provider_idempotency_key) {
                return SubmitOutcome::Accepted {
                    provider_ref: sub.provider_ref.clone(),
                    deduplicated: true,
                };
            }
            if let Some(outcome) = st.scripted.pop_front() {
                // A scripted failure/ambiguity must NOT record a
                // provider-side submission — the fake models a real PSP:
                // the answer was lost before it landed (Ambiguous), or
                // the request was refused (Rejected).
                if let SubmitOutcome::Accepted { .. } = outcome {
                    // scripted Accept still registers the submission
                    // (dedupe anchor on the provider side).
                } else {
                    return outcome;
                }
            }
            st.seq += 1;
            let provider_ref = format!("sp_pay_{:06}", st.seq);
            st.submissions.insert(
                req.provider_idempotency_key.clone(),
                Submission {
                    provider_ref: provider_ref.clone(),
                },
            );
            SubmitOutcome::Accepted {
                provider_ref,
                deduplicated: false,
            }
        })
    }

    fn status<'a>(
        &'a self,
        provider_idempotency_key: &'a str,
    ) -> Pin<Box<dyn Future<Output = ProviderStatus> + Send + 'a>> {
        Box::pin(async move {
            let mut st = self.state.lock().unwrap();
            st.status_calls += 1;
            if let Some(s) = st.statuses.get(provider_idempotency_key) {
                return s.clone();
            }
            // Unscripted: answer from the recorded ledger — a submission
            // the provider holds reports SUBMITTED, else NotFound.
            match st.submissions.get(provider_idempotency_key) {
                Some(sub) => ProviderStatus {
                    status: ProviderPaymentStatus::Submitted,
                    provider_ref: Some(sub.provider_ref.clone()),
                    amount: None,
                    currency: None,
                },
                None => ProviderStatus {
                    status: ProviderPaymentStatus::NotFound,
                    provider_ref: None,
                    amount: None,
                    currency: None,
                },
            }
        })
    }

    fn settlement_report<'a>(
        &'a self,
        query: &'a SettlementQuery,
    ) -> Pin<Box<dyn Future<Output = Option<SettlementReport>> + Send + 'a>> {
        Box::pin(async move {
            let _ = query;
            self.state.lock().unwrap().reports.front().cloned()
        })
    }
}

// ---------------------------------------------------------------------------
// Webhook helpers — `sha256-ts-v1`
// ---------------------------------------------------------------------------

/// `hex(sha256("{secret}.{ts}.{raw}"))` — the `sha256-ts-v1` signature.
/// Verification computes over the RAW body bytes (never reparsed JSON)
/// and rejects outside `replay_window_secs`.
pub fn sign_webhook(secret: &str, timestamp: i64, raw: &str) -> String {
    digest::webhook_signature(secret, timestamp, raw)
}

/// Verify a `sha256-ts-v1` signature against raw bytes + freshness.
/// `Ok(())` only when both the signature matches AND the timestamp is
/// inside the declared window.
pub fn verify_webhook(
    secret: &str,
    timestamp: i64,
    raw: &str,
    signature: &str,
    replay_window_secs: i64,
    now: i64,
) -> Result<(), &'static str> {
    let expected = sign_webhook(secret, timestamp, raw);
    if !constant_time_eq(expected.as_bytes(), signature.as_bytes()) {
        return Err("signature_mismatch");
    }
    let skew = (now - timestamp).abs();
    if skew > replay_window_secs {
        return Err("stale_timestamp");
    }
    Ok(())
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// A fully signed webhook transport packet for tests — what a real
/// endpoint would receive: the event id, the unix timestamp header, the
/// raw body, and the `sha256-ts-v1` signature over it.
#[derive(Debug, Clone)]
pub struct SignedWebhook {
    pub external_event_id: String,
    pub timestamp: i64,
    pub raw: String,
    pub signature: String,
}

/// Build a signed sandbox webhook: envelope `{id, type, occurred_at,
/// data}` serialized verbatim (raw), then signed `sha256-ts-v1`.
/// `kind` is the provider `type` string (`payment.submitted` …).
pub fn sandbox_webhook(
    secret: &str,
    event_id: &str,
    kind: &str,
    timestamp: i64,
    data: Value,
) -> SignedWebhook {
    let envelope = serde_json::json!({
        "id": event_id,
        "type": kind,
        "occurred_at": timestamp,
        "data": data,
    });
    // The "wire" bytes — a real provider signs exactly this string.
    let raw = serde_json::to_string(&envelope).unwrap_or_default();
    SignedWebhook {
        external_event_id: event_id.to_string(),
        timestamp,
        signature: sign_webhook(secret, timestamp, &raw),
        raw,
    }
}
