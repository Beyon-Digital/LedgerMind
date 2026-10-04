//! Row mirrors, spec types, and bounded constants for the document
//! delivery lane (handoff §7.5/§25 C07). Everything here is plain data —
//! serde-free by convention (payloads/echoes hand-encode via
//! `serde_json::json!`).

use chrono::{DateTime, Utc};
use uuid::Uuid;

/// The leased-job handler name — allowlisted, versioned (§7.2).
pub const DELIVER_HANDLER: &str = "document_delivery.deliver";
/// Handler contract version.
pub const DELIVER_HANDLER_VERSION: i32 = 1;

/// Render template identity — stored on every artifact so a template
/// revision never silently changes pinned output (§7.5).
pub const RENDER_TEMPLATE: &str = "ledger/commercial-document-html";
/// Render template version — bump on any byte-affecting template change.
pub const RENDER_TEMPLATE_VERSION: i32 = 1;
/// Artifact MIME — the PDF-ready representation is canonical HTML.
pub const RENDER_MIME: &str = "text/html";
/// Default locale when the dispatch spec does not pin one.
pub const DEFAULT_LOCALE: &str = "en";
/// Evidence `document_type` for a rendered artifact (UPPER_SNAKE).
pub const ARTIFACT_DOCUMENT_TYPE: &str = "DELIVERY_RENDER";
/// Evidence `document_type` for a delivery receipt.
pub const RECEIPT_DOCUMENT_TYPE: &str = "DELIVERY_RECEIPT";
/// Evidence source bucket the artifact locator resolves under (the
/// `delivery_render_artifacts` table is the durable store — same pattern
/// as `commercial-snapshots`).
pub const ARTIFACT_BUCKET: &str = "delivery-artifacts";

/// Outbox event type for the delivered receipt (§7.5).
pub const RECEIPT_EVENT_TYPE: &str = "document_delivery.delivered";
/// Receipt contract version.
pub const RECEIPT_EVENT_VERSION: i32 = 1;
/// Outbox channel the receipt event seeds — downstream consumers drain
/// `document-delivery` for delivery confirmations.
pub const RECEIPTS_CHANNEL: &str = "document-delivery";

/// The default dispatch purpose — one delivery per (snapshot, channel,
/// purpose); an explicit resend uses a distinct caller purpose.
pub const DEFAULT_PURPOSE: &str = "PRIMARY";

/// Bounds mirroring the substrate's token discipline.
pub const MAX_PURPOSE_LEN: usize = 32;
/// RFC 5321 envelope ceiling.
pub const MAX_ADDRESS_LEN: usize = 320;
/// BCP-47-ish locale tag bound.
pub const MAX_LOCALE_LEN: usize = 35;
/// Subject bound.
pub const MAX_SUBJECT_LEN: usize = 200;
/// Default per-delivery attempt budget before dead-letter.
pub const DEFAULT_MAX_ATTEMPTS: i32 = 3;

/// The only delivery channel in v1 — the boundary is shaped so further
/// party-channel kinds slot in without schema change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeliveryChannel {
    Email,
}

impl DeliveryChannel {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Email => "EMAIL",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "EMAIL" => Some(Self::Email),
            _ => None,
        }
    }
}

/// Intent lifecycle: `QUEUED` until the leased job's fenced finalize
/// records `DELIVERED` (receipt staged) or `DEAD` (dead-letter →
/// WorkItem). `CANCELLED` is reserved for the future cancel command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IntentState {
    Queued,
    Delivered,
    Dead,
    Cancelled,
}

impl IntentState {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Queued => "QUEUED",
            Self::Delivered => "DELIVERED",
            Self::Dead => "DEAD",
            Self::Cancelled => "CANCELLED",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "QUEUED" => Some(Self::Queued),
            "DELIVERED" => Some(Self::Delivered),
            "DEAD" => Some(Self::Dead),
            "CANCELLED" => Some(Self::Cancelled),
            _ => None,
        }
    }
}

/// One recorded attempt's outcome — written in the fenced finalize tx so
/// a crashed attempt leaves no row (the retry re-records under the same
/// `(job_id, attempt_no)`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttemptOutcome {
    Sent,
    FailedRetryable,
    FailedPermanent,
}

impl AttemptOutcome {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Sent => "SENT",
            Self::FailedRetryable => "FAILED_RETRYABLE",
            Self::FailedPermanent => "FAILED_PERMANENT",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "SENT" => Some(Self::Sent),
            "FAILED_RETRYABLE" => Some(Self::FailedRetryable),
            "FAILED_PERMANENT" => Some(Self::FailedPermanent),
            _ => None,
        }
    }
}

/// `delivery_intents` row — the durable intent: which frozen snapshot,
/// to whom, through which pinned artifact, and what happened.
#[derive(Debug, Clone)]
pub struct DeliveryIntent {
    pub intent_id: Uuid,
    pub entity_id: Uuid,
    pub header_id: Uuid,
    pub document_kind: String,
    pub document_number: String,
    pub snapshot_digest: String,
    pub channel: DeliveryChannel,
    pub party_id: Uuid,
    pub recipient_channel_id: Option<Uuid>,
    /// Resolved recipient — write-once at dispatch, never re-resolved on
    /// retry (like the document number, the address is pinned).
    pub recipient_address: Option<String>,
    pub artifact_id: Option<Uuid>,
    pub status: IntentState,
    pub dedupe_key: String,
    /// Provider-side idempotency key — deterministic per intent. A
    /// crashed attempt re-sends under the same key; the adapter answers
    /// the recorded receipt instead of double-sending.
    pub provider_message_key: String,
    /// Generation of the delivery job — dispatch enqueues seq 1, each
    /// `requeue` bumps it so the fresh job's dedupe key is distinct.
    pub enqueue_seq: i32,
    pub attempt_count: i64,
    pub last_error_code: Option<String>,
    pub last_error_reason: Option<String>,
    pub delivered_at: Option<DateTime<Utc>>,
    pub delivery_receipt: Option<serde_json::Value>,
    pub dead_letter_id: Option<Uuid>,
    pub created_command_id: Uuid,
    pub created_by_kind: String,
    pub created_by_id: String,
    pub created_at: Option<DateTime<Utc>>,
    pub updated_at: Option<DateTime<Utc>>,
    pub row_version: i64,
}

/// `delivery_render_artifacts` row — the content-addressed render: the
/// body bytes + the template/locale/source-version facts §7.5 requires.
#[derive(Debug, Clone)]
pub struct RenderArtifact {
    pub artifact_id: Uuid,
    pub entity_id: Uuid,
    pub header_id: Uuid,
    pub document_kind: String,
    pub document_number: String,
    pub snapshot_digest: String,
    pub render_template: String,
    pub template_version: i32,
    pub locale: String,
    pub mime_type: String,
    /// SHA-256 of `body` — the artifact's content address and the
    /// evidence checksum.
    pub content_hash: String,
    pub body: String,
    pub evidence_id: Uuid,
    pub created_command_id: Option<Uuid>,
    pub created_at: Option<DateTime<Utc>>,
}

/// `delivery_attempts` row — per-attempt evidence (§7.5).
#[derive(Debug, Clone)]
pub struct DeliveryAttempt {
    pub attempt_id: Uuid,
    pub intent_id: Uuid,
    pub entity_id: Uuid,
    pub job_id: Uuid,
    pub attempt_no: i32,
    pub artifact_id: Option<Uuid>,
    pub recipient_address: Option<String>,
    pub provider_message_key: String,
    pub outcome: AttemptOutcome,
    pub failure_code: Option<String>,
    pub failure_reason: Option<String>,
    pub provider_ref: Option<String>,
    /// `true` when the adapter answered a previously recorded send —
    /// proof the retry did NOT double-send.
    pub deduplicated: bool,
    pub started_at: Option<DateTime<Utc>>,
    pub created_at: Option<DateTime<Utc>>,
}

/// `document_delivery.dispatch` spec.
#[derive(Debug, Clone)]
pub struct DispatchSpec {
    pub header_id: Uuid,
    pub channel: DeliveryChannel,
    /// Explicit `party_contact_channels` row; `None` resolves the
    /// party's primary/first EMAIL channel.
    pub recipient_channel_id: Option<Uuid>,
    /// Render locale pin (defaults to [`DEFAULT_LOCALE`]).
    pub locale: Option<String>,
    /// Delivery purpose — part of the dedupe identity; the same snapshot
    /// under a different purpose is a deliberate separate delivery.
    pub purpose: Option<String>,
}

/// `document_delivery.requeue` spec — a fresh leased job for a
/// dead-lettered intent.
#[derive(Debug, Clone)]
pub struct RequeueSpec {
    pub intent_id: Uuid,
}

/// The pinned message handed to the adapter — everything a real sender
/// needs, already resolved (recipient, artifact bytes, idempotency key).
/// The adapter performs the send OUTSIDE any transaction.
#[derive(Debug, Clone)]
pub struct OutboundMessage {
    pub intent_id: Uuid,
    pub header_id: Uuid,
    pub entity_id: Uuid,
    pub document_kind: String,
    pub document_number: String,
    /// The provider idempotency key — retries under a crashed attempt
    /// reuse it verbatim.
    pub provider_message_key: String,
    pub channel: DeliveryChannel,
    pub recipient_address: String,
    pub subject: String,
    pub body_mime: String,
    pub body: String,
    pub artifact_id: Uuid,
    pub content_hash: String,
    /// `job.attempts + 1` at claim time — carried for evidence only.
    pub attempt_no: i32,
}

/// What the adapter established about the send.
#[derive(Debug, Clone)]
pub struct SendReceipt {
    /// Provider-side reference (message id), when one exists.
    pub provider_ref: Option<String>,
    /// `true` when the provider already held this `provider_message_key`
    /// — the call returned the recorded receipt WITHOUT a second send.
    pub deduplicated: bool,
    /// Optional safe provider detail (never credentials).
    pub detail: Option<serde_json::Value>,
}
