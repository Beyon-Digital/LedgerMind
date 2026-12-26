//! Finance OS jobs substrate — work package P08 (handoff §7).
//!
//! The durable runtime beneath background work: four tenant-local queues
//! sharing one lease discipline, plus a single dead-letter sink.
//!
//! - [`outbox`] — transactional outbox. `stage` writes the immutable event
//!   + its delivery rows INSIDE the command UoW (the outbox is the
//!     transport; `command_effects` is the ledger). `claim` leases
//!     deliveries `FOR UPDATE SKIP LOCKED` in a short tx; the lease commits
//!     before any external work.
//! - [`inbox`] — durable dedupe of consumed connector events:
//!   `UNIQUE (connector_id, external_event_id)` linearizes; a replay
//!   returns the stored receipt; a digest mismatch under an existing id is
//!   a security/error case, never an overwrite.
//! - [`queue`] — typed, versioned, allowlisted job rows with
//!   lease/heartbeat/fencing; no `tokio::spawn` as ownership, no arbitrary
//!   code in payloads; recorded terminal states.
//! - [`effects`] — the §7.3 external-effect chain
//!   `PREPARED → APPROVED → CLAIMED → SUBMITTED → CONFIRMED|FAILED|
//!   OUTCOME_UNKNOWN`: deterministic identity from `execution_key`, a
//!   provider idempotency key never regenerated, and `OUTCOME_UNKNOWN`
//!   parked rows that are never blindly retried (non-idempotent ambiguity
//!   reconciles by actor decision only).
//! - [`dead`] — the DLQ: durable, dedupe-stable, actionable records that
//!   P10's WorkItem projection consumes; plus a `substrate.dead_lettered`
//!   outbox event on the `workitems` channel.
//! - [`worker`] — the claim → work → fenced-finalize loops (single-pass
//!   `*_once` compositions) and the `JobHandler`/`InboxHandler`/
//!   `OutboxAdapter`/`EffectAdapter` boundary traits. No real external
//!   calls happen here — adapters are the boundary.
//!
//! Wiring: the controller adds `pub mod jobs;` to
//! `apps/core/src/finance/mod.rs` (see
//! `docs/finance-os/proposals/P08/registration.md`).

pub mod beside;
pub mod compose;
pub mod ddl;
pub mod dead;
pub mod digest;
pub mod effects;
pub mod error;
pub mod host;
pub mod inbox;
pub mod outbox;
pub mod queue;
pub mod types;
pub mod worker;

mod rowutil;

pub use compose::{
    standard_host, standard_host_with_agent_runs, standard_host_with_media,
    standard_host_with_runner, standard_inbox, standard_jobs,
};
pub use dead::{list_open, resolve as resolve_dead_letter, NewDeadLetter};
pub use effects::{NewExternalEffect, ReconcileAction};
pub use error::JobsError;
pub use host::{
    discover_scopes, probe_schema, readiness, record_beat, tenant_scopes, BeatRow, EntityScope,
    HostConfig, HostPass, HostStatus, HostSummary, LaneReport, PassSource, PerEntityLane,
    Readiness, SchemaProbe, ShutdownToken, TenantPass, TenantScope, TenantTotals, WorkerBeat,
    WorkerHandle, WorkerHost, WORKER_SCHEMA_EPOCH,
};
pub use inbox::NewInboxMessage;
pub use outbox::NewOutboxEvent;
pub use queue::NewJob;
pub use types::{
    ClaimSpec, DeadLetterRow, DeadLetterSource, DeliveryRow, DeliveryState, EffectState,
    EnqueueOutcome, ExternalEffectRow, Failure, FailureClass, FinalizeKind, InboxRow, InboxState,
    JobRow, JobState, Lease, RecordOutcome, RunReport,
};
pub use worker::{
    auth_failure, drain_outbox_once, drive_effects_once, drive_effects_scoped_once,
    process_inbox_dispatch_once, process_inbox_once, run_jobs_dispatch_once, run_jobs_once,
    CtxInbox, CtxJob, DisabledEffectAdapter, DispatchScope, EffectAdapter, EffectDispatcher,
    EffectOutcome, InboxBook, InboxHandler, InboxHandlerFactory, JobBook, JobHandler,
    JobHandlerFactory, OutboxAdapter, Registry, StaticInbox, StaticJob, VersionedOutboxAdapter,
};
