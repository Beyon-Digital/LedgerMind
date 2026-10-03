//! `finance::integrations::payments` — the PSP connector boundary
//! (K04, handoff §7.4). One provider-facing side of Finance OS:
//! payment-intent dispatch through a `PaymentConnector` trait,
//! verified webhook mapping, settlement-feed normalization into the
//! K01→K03 pipeline, and the OUTCOME_UNKNOWN recovery contract.
//!
//! Wiring (controller): `pub mod payments;` under
//! `finance::integrations` — see `docs/finance-os/proposals/K04/
//! registration.md`.
//!
//! The connector boundary is a trait (`connector::PaymentConnector`);
//! the lane ships `connector::ScriptedSandboxConnector` — deterministic,
//! scripted, no network/money/credentials. Real PSP adapters
//! (stripe/adyen-style) slot in by implementing the trait against a
//! `provider_connections` row of mode `LIVE` — which only dispatches
//! after a bound `psp.connection.activate` approval is consumed.
//!
//! Modules:
//! - `types` — row mirrors + command specs for the `psp.*` vocabulary;
//! - `connector` — the §7.4 contract trait + descriptor + scripted
//!   sandbox connector + the `sha256-ts-v1` webhook verifier;
//! - `connections` — `psp.connection.{open,request_activation,activate}`;
//! - `dispatch` — `psp.dispatch.submit` (fresh + redrive);
//! - `webhooks` — `psp.webhook.receive` (verify → inbox dedupe → typed
//!   event → fenced transition → settle books via `payments::record`);
//! - `recover` — `psp.dispatch.{reconcile,attest}` (OUTCOME_UNKNOWN
//!   resolution — provider query or operator attestation, never blind
//!   re-submission);
//! - `settlement` — `psp.settlement.{pull,land}` (report staging +
//!   canonical-CSV landing through K01's pipeline);
//! - `rows` / `digest` / `error` — row IO, deterministic identities,
//!   the typed error surface;
//! - `ddl` — the tenant DDL (`include_str!` of `migrations/tenant.sql`).

pub mod connector;
pub mod connections;
pub mod ddl;
pub mod digest;
pub mod dispatch;
pub mod error;
pub mod recover;
pub mod rows;
pub mod service;
pub mod settlement;
pub mod types;
pub mod webhooks;

pub use connector::{
    ConnectorDescriptor, PaymentConnector, ScriptedSandboxConnector, SettlementEntry,
    SettlementEntryKind, EntryDirection, SettlementReport, SettlementQuery, SignedWebhook,
    SubmitOutcome, SubmitRequest, ProviderPaymentStatus, ProviderStatus,
    sandbox_webhook, sign_webhook, verify_webhook,
};
pub use error::ProviderError;
pub use service::{
    activate_connection, attest_dispatch, land_settlement, open_connection,
    pull_settlement, receive_webhook, reconcile_dispatch, request_activation,
    submit_dispatch,
};
pub use types::{
    command, queue, ActivateSpec, AttestSpec, AttestedOutcome, ConnectionMode,
    ConnectionRow, ConnectionStatus, DispatchRow, DispatchReconciliation, DispatchSpec,
    DispatchState, EventApply, LineStatus, OpenConnectionSpec, ProviderEventKind,
    ProviderEventRow, ReconcileSpec, ReportStatus, RequestActivationSpec,
    SettlementLandSpec, SettlementLineKind, SettlementLineRow, SettlementPullSpec,
    SettlementReportRow, WebhookSpec, CONTRACT_V1,
};
