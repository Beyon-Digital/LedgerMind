//! Worker-side composition (handoff §7.2): the claim → work → finalize
//! loop over each queue, in real routing transactions.
//!
//! Discipline baked in:
//! - claims run in their own short transaction — the lease commits BEFORE
//!   any handler/adapter work, so a crash mid-work leaves a reclaimable
//!   lease row rather than losing the intent;
//! - every finalize carries the lease's `(owner, fencing)` — a reclaimed
//!   row rejects the old owner's write (`lease_lost`);
//! - an expired `CLAIMED`/`SUBMITTED` external effect is never blindly
//!   re-driven: idempotent ops re-queue under the same provider key,
//!   non-idempotent ones park for reconciliation (see `effects::claim`);
//! - `tokio::spawn` is never the ownership record — the row's lease is
//!   (durable, reclaimable, fenced).

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use sea_orm::DatabaseTransaction;

use super::error::JobsError;
use super::types::{
    ClaimSpec, DeliveryRow, ExternalEffectRow, Failure, FailureClass, FinalizeKind, InboxRow,
    JobRow, RunReport,
};
use super::{effects, inbox, outbox, queue};
use crate::db::routing::{self, Target};
use crate::db::DbRegistry;
use crate::finance::authorization::{open_routing_target, ResolvedExecutionContext};

// ---------------------------------------------------------------------------
// Handlers + adapters (typed, allowlisted — §7.2)
// ---------------------------------------------------------------------------

/// A registered job handler — typed code over `jobs.input`, executed inside
/// a tenant transaction whose commit also carries the job's final state.
/// `Err(Failure)` classifies retry-vs-dead-letter and rolls the work tx
/// back (partial handler writes never survive a failed attempt).
pub trait JobHandler: Send + Sync {
    fn handle<'c>(
        &'c self,
        tx: &'c DatabaseTransaction,
        job: &'c JobRow,
    ) -> Pin<Box<dyn Future<Output = Result<serde_json::Value, Failure>> + Send + 'c>>;
}

/// A consumer for deduped inbox messages — same tx discipline as
/// [`JobHandler`]: the receipt commits atomically with the handler's work.
pub trait InboxHandler: Send + Sync {
    fn handle<'c>(
        &'c self,
        tx: &'c DatabaseTransaction,
        message: &'c InboxRow,
    ) -> Pin<Box<dyn Future<Output = Result<serde_json::Value, Failure>> + Send + 'c>>;
}

/// The delivery-side boundary for the outbox — an adapter hands the event
/// to its destination and returns an optional safe proof. Runs *outside*
/// any transaction: the lease was already committed, and no external call
/// ever happens inside one (contracts/v1/lock-order-and-transactions).
pub trait OutboxAdapter: Send + Sync {
    fn deliver<'a>(
        &'a self,
        delivery: &'a DeliveryRow,
    ) -> Pin<Box<dyn Future<Output = Result<Option<serde_json::Value>, Failure>> + Send + 'a>>;
}

/// The dispatch-side boundary for external effects — production drivers
/// implement this per connector; the substrate never performs I/O itself.
pub trait EffectAdapter: Send + Sync {
    fn dispatch<'a>(
        &'a self,
        effect: &'a ExternalEffectRow,
    ) -> Pin<Box<dyn Future<Output = EffectOutcome> + Send + 'a>>;
}

/// What the adapter established about the dispatch.
pub enum EffectOutcome {
    /// Provider accepted + confirmed — records `provider_ref`/evidence.
    Confirmed {
        provider_ref: Option<String>,
        evidence: Option<serde_json::Value>,
    },
    /// Provider accepted the dispatch but the outcome is still in flight —
    /// moves to SUBMITTED awaiting confirmation.
    Submitted { provider_ref: String },
    /// The provider refused definitively — `class` selects retry vs
    /// dead-letter.
    Failed(Failure),
    /// Timeout/uncertainty — the substrate decides: idempotent → re-drive
    /// under the same provider key; non-idempotent → park.
    Ambiguous { evidence: Option<serde_json::Value> },
}

/// The handler allowlist — `(name, version)` → handler. A job naming an
/// unregistered handler dead-letters (`handler_unregistered`) rather than
/// wedging or running arbitrary code (§7.2).
#[derive(Default)]
pub struct Registry {
    handlers: HashMap<(String, i32), Arc<dyn JobHandler>>,
}

impl Registry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(&mut self, name: &str, version: i32, handler: Arc<dyn JobHandler>) {
        self.handlers.insert((name.to_string(), version), handler);
    }

    pub fn resolve(&self, name: &str, version: i32) -> Option<Arc<dyn JobHandler>> {
        self.handlers.get(&(name.to_string(), version)).cloned()
    }
}

// ---------------------------------------------------------------------------
// Plumbing — each claim/finalize step is its own committed transaction
// ---------------------------------------------------------------------------

enum DriveError {
    Jobs(JobsError),
    /// The handler reported a classified failure — the work tx already
    /// rolled back; the caller writes the fail record in a fresh tx.
    Handler(Failure),
}

impl From<JobsError> for DriveError {
    fn from(e: JobsError) -> Self {
        DriveError::Jobs(e)
    }
}

impl From<crate::errors::PersistenceError> for DriveError {
    fn from(e: crate::errors::PersistenceError) -> Self {
        DriveError::Jobs(e.into())
    }
}

fn is_lease_lost(e: &JobsError) -> bool {
    e.code() == "VERSION_CONFLICT" && e.reason().starts_with("lease_lost")
}

async fn with_tenant<T, F>(registry: &DbRegistry, target: &Target, f: F) -> Result<T, DriveError>
where
    T: 'static,
    F: for<'c> FnOnce(
        &'c DatabaseTransaction,
    ) -> Pin<Box<dyn Future<Output = Result<T, DriveError>> + Send + 'c>>,
{
    routing::with_tenant_connection(registry, target.clone(), f).await
}

fn tally(report: &mut RunReport, kind: FinalizeKind) {
    match kind {
        FinalizeKind::Succeeded => report.completed += 1,
        FinalizeKind::RetryScheduled => report.retried += 1,
        FinalizeKind::DeadLettered => report.dead_lettered += 1,
        FinalizeKind::Cancelled => report.rejected += 1,
        FinalizeKind::Parked => report.parked += 1,
    }
}

/// One pass over the `jobs` queue: claim → dispatch to the allowlisted
/// handler → fenced finalize.
pub async fn run_jobs_once(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    handlers: &Registry,
    spec: &ClaimSpec,
) -> Result<RunReport, JobsError> {
    let target = open_routing_target(registry, ctx.route()).await?;
    let mut report = RunReport::default();

    let jobs = {
        let spec = spec.clone();
        with_tenant(registry, &target, move |tx| {
            Box::pin(async move { queue::claim(tx, &spec).await.map_err(DriveError::Jobs) })
        })
        .await
        .map_err(into_jobs)?
    };
    report.claimed = jobs.len();

    for job in jobs {
        let job_id = job.job_id;
        let lease = job.lease(spec.lease_ms);
        let Some(handler) = handlers.resolve(&job.handler, job.handler_version) else {
            // Unregistered handler = permanent poison — dead-letter, never
            // arbitrary execution.
            match finalize(registry, &target, move |tx| {
                Box::pin(async move {
                    queue::fail(
                        tx,
                        job_id,
                        &lease,
                        &Failure {
                            class: FailureClass::Permanent,
                            code: "FEATURE_UNAVAILABLE".to_string(),
                            reason: "handler_unregistered".to_string(),
                        },
                    )
                    .await
                })
            })
            .await
            {
                Ok(kind) => tally(&mut report, kind),
                Err(e) if is_lease_lost(&e) => report.lease_lost += 1,
                Err(e) => return Err(e),
            }
            continue;
        };

        let t2 = target.clone();
        let lease2 = lease.clone();
        let outcome = routing::with_tenant_connection(registry, t2, move |tx| {
            Box::pin(async move {
                let result = handler
                    .handle(tx, &job)
                    .await
                    .map_err(DriveError::Handler)?;
                queue::complete(tx, job_id, &lease2, result)
                    .await
                    .map_err(DriveError::Jobs)
            })
        })
        .await;

        match outcome {
            Ok(_) => report.completed += 1,
            Err(DriveError::Jobs(e)) => {
                if is_lease_lost(&e) {
                    report.lease_lost += 1;
                } else {
                    return Err(e);
                }
            }
            Err(DriveError::Handler(f)) => {
                // The work tx rolled back; record the failure fenced in a
                // fresh tx.
                match finalize(registry, &target, move |tx| {
                    Box::pin(async move { queue::fail(tx, job_id, &lease, &f).await })
                })
                .await
                {
                    Ok(kind) => tally(&mut report, kind),
                    Err(e) if is_lease_lost(&e) => report.lease_lost += 1,
                    Err(e) => return Err(e),
                }
            }
        }
    }
    Ok(report)
}

fn into_jobs(e: DriveError) -> JobsError {
    match e {
        DriveError::Jobs(j) => j,
        DriveError::Handler(f) => JobsError::dependency(format!("handler:{}", f.reason)),
    }
}

/// Run `f` in a committed tenant tx where the error type is already
/// `JobsError` (no handler boundary crossing).
async fn finalize<F>(
    registry: &DbRegistry,
    target: &Target,
    f: F,
) -> Result<FinalizeKind, JobsError>
where
    F: for<'c> FnOnce(
        &'c DatabaseTransaction,
    )
        -> Pin<Box<dyn Future<Output = Result<FinalizeKind, JobsError>> + Send + 'c>>,
{
    routing::with_tenant_connection(registry, target.clone(), f).await
}

/// One pass over `outbox_deliveries` on `channel`: claim → `deliver` →
/// fenced finalize. The adapter runs outside transactions.
pub async fn drain_outbox_once(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    adapter: &dyn OutboxAdapter,
    channel: &str,
    spec: &ClaimSpec,
) -> Result<RunReport, JobsError> {
    let target = open_routing_target(registry, ctx.route()).await?;
    let mut report = RunReport::default();

    let deliveries = {
        let channel = channel.to_string();
        let spec = spec.clone();
        with_tenant(registry, &target, move |tx| {
            Box::pin(async move {
                outbox::claim(tx, &channel, &spec)
                    .await
                    .map_err(DriveError::Jobs)
            })
        })
        .await
        .map_err(into_jobs)?
    };
    report.claimed = deliveries.len();

    for delivery in deliveries {
        let lease = delivery.lease(spec.lease_ms);
        match adapter.deliver(&delivery).await {
            Ok(proof) => {
                let res = routing::with_tenant_connection(registry, target.clone(), move |tx| {
                    Box::pin(async move {
                        outbox::mark_delivered(tx, delivery.delivery_id, &lease, proof).await
                    })
                })
                .await;
                match res {
                    Ok(()) => report.completed += 1,
                    Err(e) if is_lease_lost(&e) => report.lease_lost += 1,
                    Err(e) => return Err(e),
                }
            }
            Err(f) => {
                let res = routing::with_tenant_connection(registry, target.clone(), move |tx| {
                    Box::pin(async move {
                        outbox::mark_failed(tx, delivery.delivery_id, &lease, &f).await
                    })
                })
                .await;
                match res {
                    Ok(kind) => tally(&mut report, kind),
                    Err(e) if is_lease_lost(&e) => report.lease_lost += 1,
                    Err(e) => return Err(e),
                }
            }
        }
    }
    Ok(report)
}

/// One pass over `external_effects`: claim → `dispatch` → fenced record
/// of the outcome.
pub async fn drive_effects_once(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    adapter: &dyn EffectAdapter,
    spec: &ClaimSpec,
) -> Result<RunReport, JobsError> {
    let target = open_routing_target(registry, ctx.route()).await?;
    let mut report = RunReport::default();

    let effects_list = {
        let spec = spec.clone();
        with_tenant(registry, &target, move |tx| {
            Box::pin(async move { effects::claim(tx, &spec).await.map_err(DriveError::Jobs) })
        })
        .await
        .map_err(into_jobs)?
    };
    report.claimed = effects_list.len();

    for effect in effects_list {
        let lease = effect.lease(spec.lease_ms);
        let outcome = adapter.dispatch(&effect).await;
        let id = effect.effect_id;
        let res = match outcome {
            EffectOutcome::Confirmed {
                provider_ref,
                evidence,
            } => {
                routing::with_tenant_connection(registry, target.clone(), move |tx| {
                    Box::pin(async move {
                        effects::confirm(tx, id, &lease, provider_ref.as_deref(), evidence)
                            .await
                            .map(|_| FinalizeKind::Succeeded)
                    })
                })
                .await
            }
            EffectOutcome::Submitted { provider_ref } => {
                routing::with_tenant_connection(registry, target.clone(), move |tx| {
                    Box::pin(async move {
                        effects::mark_submitted(tx, id, &lease, &provider_ref)
                            .await
                            .map(|_| FinalizeKind::Succeeded)
                    })
                })
                .await
            }
            EffectOutcome::Failed(f) => {
                routing::with_tenant_connection(registry, target.clone(), move |tx| {
                    Box::pin(async move { effects::fail(tx, id, &lease, &f).await })
                })
                .await
            }
            EffectOutcome::Ambiguous { evidence } => {
                routing::with_tenant_connection(registry, target.clone(), move |tx| {
                    Box::pin(
                        async move { effects::report_ambiguous(tx, id, &lease, evidence).await },
                    )
                })
                .await
            }
        };
        match res {
            Ok(kind) => tally(&mut report, kind),
            Err(e) if is_lease_lost(&e) => report.lease_lost += 1,
            Err(e) => return Err(e),
        }
    }
    Ok(report)
}

/// One pass over `inbox_messages`: claim → handler → fenced finalize.
/// Replays are deduped upstream by `inbox::record` — this only ever sees
/// each event once.
pub async fn process_inbox_once(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    handler: &Arc<dyn InboxHandler>,
    spec: &ClaimSpec,
) -> Result<RunReport, JobsError> {
    let target = open_routing_target(registry, ctx.route()).await?;
    let mut report = RunReport::default();

    let messages = {
        let spec = spec.clone();
        with_tenant(registry, &target, move |tx| {
            Box::pin(async move { inbox::claim(tx, &spec).await.map_err(DriveError::Jobs) })
        })
        .await
        .map_err(into_jobs)?
    };
    report.claimed = messages.len();

    for message in messages {
        let message_id = message.message_id;
        let lease = message.lease(spec.lease_ms);
        let t2 = target.clone();
        let lease2 = lease.clone();
        let h = handler.clone();
        let outcome = routing::with_tenant_connection(registry, t2, move |tx| {
            Box::pin(async move {
                let receipt = h.handle(tx, &message).await.map_err(DriveError::Handler)?;
                inbox::complete(tx, message_id, &lease2, receipt)
                    .await
                    .map_err(DriveError::Jobs)
            })
        })
        .await;
        match outcome {
            Ok(_) => report.completed += 1,
            Err(DriveError::Jobs(e)) => {
                if is_lease_lost(&e) {
                    report.lease_lost += 1;
                } else {
                    return Err(e);
                }
            }
            Err(DriveError::Handler(f)) => {
                match finalize(registry, &target, move |tx| {
                    Box::pin(async move { inbox::fail(tx, message_id, &lease, &f).await })
                })
                .await
                {
                    Ok(kind) => tally(&mut report, kind),
                    Err(e) if is_lease_lost(&e) => report.lease_lost += 1,
                    Err(e) => return Err(e),
                }
            }
        }
    }
    Ok(report)
}
