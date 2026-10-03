//! `finance::integrations::payments::types` — the row mirrors and command
//! payload shapes for the PSP connector boundary (K04, handoff §7.4).
//!
//! The tables are owned by this lane and proposed under
//! `docs/finance-os/proposals/K04/migrations/`:
//!
//! - `provider_connections` — the server-owned tenant↔provider mapping.
//!   External payloads never carry a tenant id; every inbound event
//!   resolves scope through this row.
//! - `provider_dispatches` — the dispatch record for one payment intent,
//!   holding the fenced `psp-submit:{intent}` external effect plus the
//!   provider lifecycle state (distinct ACCEPTED → SUBMITTED → SETTLED,
//!   with FAILED / REFUNDED / CHARGEBACK terminal edges).
//! - `provider_events` — verified provider webhook events; dedupe claim is
//!   `(entity_id, connection_id, provider_event_id)`.
//! - `provider_settlement_reports` / `provider_settlement_lines` — staged
//!   settlement feed rows; `land` renders them into a canonical CSV and
//!   drives K01's stage→parse→commit pipeline so re-delivery dedupes
//!   through the bank-side content-derived identity.

use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use serde_json::Value;
use uuid::Uuid;

use crate::finance::context::AccountingDate;

/// The contract version the K04 commands declare on their envelopes.
pub const CONTRACT_V1: i32 = 1;

/// `psp.*` command vocabulary — the lane's typed operations. They map onto
/// the fixed §8.1 capability set; nothing new is invented.
pub mod command {
    /// Open (register) a provider connection. `payment:release`.
    pub const CONNECTION_OPEN: &str = "psp.connection.open";
    /// Request the live-dispatch activation approval. `payment:release`.
    pub const CONNECTION_REQUEST_ACTIVATION: &str = "psp.connection.request_activation";
    /// The bound decision + stamp on the connection. `payment:release`.
    pub const CONNECTION_ACTIVATE: &str = "psp.connection.activate";
    /// Dispatch an approved payment intent through the connector.
    /// `payment:release`.
    pub const DISPATCH_SUBMIT: &str = "psp.dispatch.submit";
    /// Resolve a parked dispatch by querying the provider.
    /// `payment:reconcile`.
    pub const DISPATCH_RECONCILE: &str = "psp.dispatch.reconcile";
    /// Resolve a parked dispatch by operator attestation.
    /// `payment:reconcile`.
    pub const DISPATCH_ATTEST: &str = "psp.dispatch.attest";
    /// Receive + verify + apply a provider webhook event.
    /// `payment:reconcile`.
    pub const WEBHOOK_RECEIVE: &str = "psp.webhook.receive";
    /// Pull a provider settlement report into staged rows.
    /// `bank:import`.
    pub const SETTLEMENT_PULL: &str = "psp.settlement.pull";
    /// Land a staged report as K01 bank statement lines. `bank:import`.
    pub const SETTLEMENT_LAND: &str = "psp.settlement.land";
}

/// Work-item queues this lane parks into — the fixed queue vocabulary
/// (handoff §8.4): dispatch failures ride the `payables` queue, feed and
/// webhook irregularities ride `banking`.
pub mod queue {
    pub const PAYABLES: &str = "payables";
    pub const BANKING: &str = "banking";
}

/// Bounds shared by the K04 tables — mirror the substrate's token bounds
/// so provider-emitted strings always fit.
pub const MAX_TOKEN_LEN: usize = 64;
pub const MAX_KEY_LEN: usize = 255;
pub const MAX_PROVIDER_LEN: usize = 63;
pub const MAX_EVENT_ID_LEN: usize = 128;
pub const MAX_JSON_BYTES: usize = 16 * 1024;

// ---------------------------------------------------------------------------
// provider_connections
// ---------------------------------------------------------------------------

/// Live vs sandbox — the connection's declared execution mode. Live
/// dispatch is gated on a bound `psp.connection.activate` approval
/// (`activated_approval_id`); sandbox is the only testable path in K04.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectionMode {
    Sandbox,
    Live,
}

impl ConnectionMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Sandbox => "SANDBOX",
            Self::Live => "LIVE",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "SANDBOX" => Some(Self::Sandbox),
            "LIVE" => Some(Self::Live),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectionStatus {
    PendingActivation,
    Active,
    Disabled,
}

impl ConnectionStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::PendingActivation => "PENDING_ACTIVATION",
            Self::Active => "ACTIVE",
            Self::Disabled => "DISABLED",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "PENDING_ACTIVATION" => Some(Self::PendingActivation),
            "ACTIVE" => Some(Self::Active),
            "DISABLED" => Some(Self::Disabled),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ConnectionRow {
    pub connection_id: Uuid,
    pub entity_id: Uuid,
    pub provider: String,
    pub connection_key: String,
    pub connector_impl: String,
    pub mode: ConnectionMode,
    pub status: ConnectionStatus,
    pub webhook_secret: String,
    pub webhook_verifier: String,
    pub replay_window_secs: i64,
    pub bank_account_id: Uuid,
    pub activated_approval_id: Option<Uuid>,
    pub created_command_id: Uuid,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub row_version: i64,
}

// ---------------------------------------------------------------------------
// provider_dispatches
// ---------------------------------------------------------------------------

/// The dispatch lifecycle — FIN-011 / §25: accepted, submitted and settled
/// are DISTINCT states; failed/refunded/chargeback are terminal edges.
/// Never collapse submitted vs settled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DispatchState {
    Accepted,
    Submitted,
    Settled,
    Failed,
    Refunded,
    Chargeback,
}

impl DispatchState {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Accepted => "ACCEPTED",
            Self::Submitted => "SUBMITTED",
            Self::Settled => "SETTLED",
            Self::Failed => "FAILED",
            Self::Refunded => "REFUNDED",
            Self::Chargeback => "CHARGEBACK",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "ACCEPTED" => Some(Self::Accepted),
            "SUBMITTED" => Some(Self::Submitted),
            "SETTLED" => Some(Self::Settled),
            "FAILED" => Some(Self::Failed),
            "REFUNDED" => Some(Self::Refunded),
            "CHARGEBACK" => Some(Self::Chargeback),
            _ => None,
        }
    }
    /// Typed transitions — mirrors the DB guard
    /// (`psp_dispatch_guard`). Forward skips are allowed (a provider may
    /// go straight to SETTLED); retrograde moves never apply.
    pub fn allows(&self, target: DispatchState) -> bool {
        use DispatchState::*;
        match self {
            Accepted => matches!(target, Submitted | Settled | Failed),
            Submitted => matches!(target, Settled | Failed),
            Settled => matches!(target, Refunded | Chargeback),
            Failed | Refunded | Chargeback => false,
        }
    }
    pub fn is_terminal(&self) -> bool {
        matches!(
            self,
            Self::Settled | Self::Failed | Self::Refunded | Self::Chargeback
        )
    }
}

/// Mirrors the effect's `reconciliation` disposition on the dispatch row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DispatchReconciliation {
    Parked,
    Reconciled,
    Redriven,
}

impl DispatchReconciliation {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Parked => "PARKED",
            Self::Reconciled => "RECONCILED",
            Self::Redriven => "REDRIVEN",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "PARKED" => Some(Self::Parked),
            "RECONCILED" => Some(Self::Reconciled),
            "REDRIVEN" => Some(Self::Redriven),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct DispatchRow {
    pub dispatch_id: Uuid,
    pub entity_id: Uuid,
    pub connection_id: Uuid,
    pub intent_id: Uuid,
    /// The K04-owned `psp-submit:{intent}` external effect — the substrate
    /// record this dispatch claims, submits and resolves.
    pub effect_id: Uuid,
    pub provider: String,
    /// Sent verbatim to the provider on every attempt; never regenerated.
    pub provider_idempotency_key: String,
    pub provider_ref: Option<String>,
    /// Frozen material — the intent's approved digest material snapshot.
    pub amount: Decimal,
    pub currency: String,
    pub party_id: Uuid,
    pub beneficiary_id: Uuid,
    pub beneficiary_revision: i64,
    pub funding_account_id: Uuid,
    pub book_id: Uuid,
    pub value_date: AccountingDate,
    /// Serialized `Vec<settlements::PaymentTarget>` — what the settled
    /// payment allocates against.
    pub targets: Value,
    pub state: DispatchState,
    pub reconciliation: Option<DispatchReconciliation>,
    pub payment_id: Option<Uuid>,
    /// The lease this dispatch holds on its effect — fenced
    /// confirm/fail/ambiguous writes.
    pub lease_owner: Option<String>,
    pub fencing: Option<i64>,
    pub lease_ms: Option<i64>,
    pub submission_attempts: i64,
    pub created_command_id: Uuid,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub row_version: i64,
}

impl DispatchRow {
    pub fn lease(&self) -> Option<crate::finance::jobs::Lease> {
        match (&self.lease_owner, self.fencing, self.lease_ms) {
            (Some(owner), Some(fencing), Some(lease_ms)) => {
                Some(crate::finance::jobs::Lease {
                    owner: owner.clone(),
                    fencing,
                    lease_ms,
                })
            }
            _ => None,
        }
    }
}

// ---------------------------------------------------------------------------
// provider_events
// ---------------------------------------------------------------------------

/// Typed provider event kinds — the normalized webhook vocabulary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderEventKind {
    Accepted,
    Submitted,
    Settled,
    Failed,
    Refunded,
    Chargeback,
}

impl ProviderEventKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Accepted => "ACCEPTED",
            Self::Submitted => "SUBMITTED",
            Self::Settled => "SETTLED",
            Self::Failed => "FAILED",
            Self::Refunded => "REFUNDED",
            Self::Chargeback => "CHARGEBACK",
        }
    }
    /// `payment.<verb>` webhook `type` string → typed kind.
    pub fn from_type(t: &str) -> Option<Self> {
        match t {
            "payment.accepted" => Some(Self::Accepted),
            "payment.submitted" => Some(Self::Submitted),
            "payment.settled" => Some(Self::Settled),
            "payment.failed" => Some(Self::Failed),
            "payment.refunded" => Some(Self::Refunded),
            "payment.chargeback" => Some(Self::Chargeback),
            _ => None,
        }
    }
    /// The dispatch state the event asserts.
    pub fn target_state(&self) -> DispatchState {
        match self {
            Self::Accepted => DispatchState::Accepted,
            Self::Submitted => DispatchState::Submitted,
            Self::Settled => DispatchState::Settled,
            Self::Failed => DispatchState::Failed,
            Self::Refunded => DispatchState::Refunded,
            Self::Chargeback => DispatchState::Chargeback,
        }
    }
}

/// How one recorded event was handled — mirrors the §25 dedupe
/// vocabulary so a parked/superseded event is distinguishable from a
/// real transition.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventApply {
    Applied,
    /// Recorded but no state move (retrograde or same-state replay under
    /// a different provider event id).
    Superseded,
    /// Contradicts the recorded state (e.g. settled after failed, or
    /// material mismatch) — parked for operator review.
    Conflict,
    /// Recorded but unprocessable (unknown dispatch, operator-attested
    /// synthetic event) — surfaced via WorkItem.
    Parked,
    /// `(entity, connection, provider_event_id)` claim hit an earlier row.
    Duplicate,
}

impl EventApply {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Applied => "APPLIED",
            Self::Superseded => "SUPERSEDED",
            Self::Conflict => "CONFLICT",
            Self::Parked => "PARKED",
            Self::Duplicate => "DUPLICATE",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "APPLIED" => Some(Self::Applied),
            "SUPERSEDED" => Some(Self::Superseded),
            "CONFLICT" => Some(Self::Conflict),
            "PARKED" => Some(Self::Parked),
            "DUPLICATE" => Some(Self::Duplicate),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ProviderEventRow {
    pub provider_event_row_id: Uuid,
    pub entity_id: Uuid,
    pub connection_id: Uuid,
    pub dispatch_id: Option<Uuid>,
    pub provider_event_id: String,
    pub kind: ProviderEventKind,
    pub provider_ref: Option<String>,
    pub amount: Option<Decimal>,
    pub currency: Option<String>,
    /// `PROVIDER` (webhook) or `OPERATOR` (attestation) — where the event
    /// came from.
    pub event_source: String,
    pub occurred_at: DateTime<Utc>,
    pub applied: EventApply,
    pub payment_id: Option<Uuid>,
    pub work_item_id: Option<Uuid>,
    pub raw: Value,
    pub received_command_id: Uuid,
    pub received_at: DateTime<Utc>,
}

// ---------------------------------------------------------------------------
// provider_settlement_reports / provider_settlement_lines
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReportStatus {
    Staged,
    Landed,
    Conflict,
}

impl ReportStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Staged => "STAGED",
            Self::Landed => "LANDED",
            Self::Conflict => "CONFLICT",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "STAGED" => Some(Self::Staged),
            "LANDED" => Some(Self::Landed),
            "CONFLICT" => Some(Self::Conflict),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct SettlementReportRow {
    pub report_row_id: Uuid,
    pub entity_id: Uuid,
    pub connection_id: Uuid,
    pub provider_report_id: String,
    /// sha256 of the normalized report body — same report id under a
    /// different digest is a conflict, never an overwrite.
    pub content_sha256: String,
    pub generated_at: String,
    pub entry_count: i32,
    pub status: ReportStatus,
    /// The K01 import the landed lines came through.
    pub import_id: Option<Uuid>,
    pub staged_command_id: Uuid,
    pub landed_command_id: Option<Uuid>,
    pub staged_at: DateTime<Utc>,
    pub landed_at: Option<DateTime<Utc>>,
    pub row_version: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettlementLineKind {
    Payout,
    Fee,
    Charge,
    Refund,
    Chargeback,
    Adjustment,
}

impl SettlementLineKind {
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineStatus {
    Staged,
    Landed,
    Duplicate,
    Conflict,
}

impl LineStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Staged => "STAGED",
            Self::Landed => "LANDED",
            Self::Duplicate => "DUPLICATE",
            Self::Conflict => "CONFLICT",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "STAGED" => Some(Self::Staged),
            "LANDED" => Some(Self::Landed),
            "DUPLICATE" => Some(Self::Duplicate),
            "CONFLICT" => Some(Self::Conflict),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct SettlementLineRow {
    pub line_row_id: Uuid,
    pub entity_id: Uuid,
    pub report_row_id: Uuid,
    pub connection_id: Uuid,
    pub row_index: i64,
    /// Provider-side reference — the bank-side `provider:{ref}` source
    /// identity the K01 commit dedupes on.
    pub provider_ref: String,
    pub kind: SettlementLineKind,
    pub direction: String,
    pub amount: Decimal,
    pub currency: String,
    pub booking_date: AccountingDate,
    pub value_date: Option<AccountingDate>,
    pub description: String,
    pub dispatch_id: Option<Uuid>,
    pub payment_id: Option<Uuid>,
    /// sha256 over the normalized material — a re-delivered entry under
    /// the same `provider_ref` must carry identical material.
    pub material_digest: String,
    pub staged_row_id: Option<Uuid>,
    pub bank_line_id: Option<Uuid>,
    pub status: LineStatus,
    pub created_at: DateTime<Utc>,
}

// ---------------------------------------------------------------------------
// command specs
// ---------------------------------------------------------------------------

/// `psp.connection.open` — register a server-owned provider connection.
/// The `webhook_secret` here is the sandbox-verifier shared secret — never
/// a real credential in tests.
#[derive(Debug, Clone)]
pub struct OpenConnectionSpec {
    pub provider: String,
    pub connection_key: String,
    pub mode: ConnectionMode,
    pub webhook_secret: String,
    /// The K01 bank account settlement feeds land on.
    pub bank_account_id: Uuid,
}

#[derive(Debug, Clone)]
pub struct RequestActivationSpec {
    pub connection_id: Uuid,
}

#[derive(Debug, Clone)]
pub struct ActivateSpec {
    pub connection_id: Uuid,
    pub approval_id: Uuid,
    /// `"APPROVE"` | `"REJECT"` — decided by the approver principal.
    pub decision: String,
    pub reason: Option<String>,
}

/// `psp.dispatch.submit` — dispatch an APPROVED payment intent through the
/// resolved connection's connector.
#[derive(Debug, Clone)]
pub struct DispatchSpec {
    pub intent_id: Uuid,
    pub connection_key: String,
}

/// `psp.webhook.receive` — the raw transport surface. `entity_id` is never
/// read from the payload: scope resolves through the server-owned
/// connection row.
#[derive(Debug, Clone)]
pub struct WebhookSpec {
    pub provider: String,
    pub connection_key: String,
    /// The provider's event id (transport header / envelope `id`).
    pub external_event_id: String,
    /// Unix seconds — signed input + freshness check.
    pub timestamp: i64,
    /// The raw request body bytes — verification happens on these,
    /// never on reparsed JSON.
    pub raw: String,
    /// Hex signature per the connection's declared verifier
    /// (`sha256(secret.ts.raw)` for `sha256-ts-v1`).
    pub signature: String,
}

/// `psp.dispatch.reconcile` — query the provider for a parked dispatch's
/// true outcome.
#[derive(Debug, Clone)]
pub struct ReconcileSpec {
    pub dispatch_id: Uuid,
}

/// `psp.dispatch.attest` — the operator-attested alternative to the
/// provider query (attestation lands as a recorded provider event of
/// origin `OPERATOR`).
#[derive(Debug, Clone)]
pub struct AttestSpec {
    pub dispatch_id: Uuid,
    pub outcome: AttestedOutcome,
    /// Case/attestation reference recorded on the event + dead-letter.
    pub attestation_ref: String,
}

#[derive(Debug, Clone)]
pub enum AttestedOutcome {
    /// The provider confirms the payment settled.
    Settled {
        provider_ref: String,
        settle_event_id: String,
    },
    /// The provider definitively never ran the dispatch.
    Failed { code: String, reason: String },
}

/// `psp.settlement.pull` — fetch the provider settlement report covering a
/// window and stage its normalized lines.
#[derive(Debug, Clone)]
pub struct SettlementPullSpec {
    pub connection_id: Uuid,
    pub window_from: AccountingDate,
    pub window_to: AccountingDate,
}

/// `psp.settlement.land` — render a staged report's lines into the
/// canonical CSV and run K01 stage → parse → commit so re-delivery
/// dedupes through the bank-side content identity.
#[derive(Debug, Clone)]
pub struct SettlementLandSpec {
    pub report_row_id: Uuid,
}
