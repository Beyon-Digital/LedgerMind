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
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use sea_orm::DatabaseTransaction;
use uuid::Uuid;

use super::error::JobsError;
use super::types::{
    ClaimSpec, DeliveryRow, ExternalEffectRow, Failure, FailureClass, FinalizeKind, InboxRow,
    JobRow, RunReport,
};
use super::{effects, inbox, outbox, queue};
use crate::db::routing::{self, Target};
use crate::db::DbRegistry;
use crate::finance::authorization::{
    open_routing_target, resolve_worker, AuthorizationError, RequestSelection,
    ResolvedExecutionContext,
};
use crate::finance::context::error as vocab;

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

// ---------------------------------------------------------------------------
// HC05 — supervised-host dispatch: per-row authority + allowlisted claims
// ---------------------------------------------------------------------------

/// A handler *factory* — the supervised host binds one per claimed row
/// with that row's freshly-resolved execution context. [`Registry`] binds
/// one `Arc<dyn JobHandler>` per name+version, which only works for
/// context-free handlers; ctx-bound implementations (`IcInbox`,
/// `BillingExecuteHandler`, `RecurringGenerateHandler`) need the *job's
/// own* entity+book authority — minted per row by `resolve_worker`,
/// never an ambient ctx from claim time.
pub trait JobHandlerFactory: Send + Sync {
    fn for_ctx(&self, ctx: &ResolvedExecutionContext) -> Arc<dyn JobHandler>;
}

/// Context-free handler binding — the same instance regardless of ctx.
pub struct StaticJob(pub Arc<dyn JobHandler>);

impl JobHandlerFactory for StaticJob {
    fn for_ctx(&self, _ctx: &ResolvedExecutionContext) -> Arc<dyn JobHandler> {
        self.0.clone()
    }
}

/// Closure factory — lanes capture `Arc<DbRegistry>`/adapters and call
/// `Handler::new(ctx.clone())` inside.
pub struct CtxJob<F>(pub F);

impl<F> JobHandlerFactory for CtxJob<F>
where
    F: Fn(&ResolvedExecutionContext) -> Arc<dyn JobHandler> + Send + Sync,
{
    fn for_ctx(&self, ctx: &ResolvedExecutionContext) -> Arc<dyn JobHandler> {
        (self.0)(ctx)
    }
}

/// The host's job dispatch table: `(handler, version) → factory`. The
/// *name* list is the claim allowlist — the host only claims rows it can
/// execute (lane-owned names like `banking.import.process` stay with
/// their own drivers); a claimed row whose *version* isn't registered
/// parks truthfully in dead-letters (`FEATURE_UNAVAILABLE`), matching
/// [`Registry`] behavior.
#[derive(Default)]
pub struct JobBook {
    factories: HashMap<(String, i32), Arc<dyn JobHandlerFactory>>,
}

impl JobBook {
    pub fn register(
        &mut self,
        handler: &str,
        version: i32,
        factory: Arc<dyn JobHandlerFactory>,
    ) -> &mut Self {
        self.factories
            .insert((handler.to_string(), version), factory);
        self
    }

    pub fn resolve(&self, handler: &str, version: i32) -> Option<Arc<dyn JobHandlerFactory>> {
        self.factories.get(&(handler.to_string(), version)).cloned()
    }

    /// Sorted, deduped handler names — the claim allowlist.
    pub fn handlers(&self) -> Vec<String> {
        let mut names: Vec<String> = self.factories.keys().map(|(h, _)| h.clone()).collect();
        names.sort();
        names.dedup();
        names
    }
}

/// Same pattern for inbox consumers — bound per claimed message (ctx =
/// the *receiving* entity named by the row, or the tenant's representative
/// entity when the row is entity-less).
pub trait InboxHandlerFactory: Send + Sync {
    fn for_ctx(&self, ctx: &ResolvedExecutionContext) -> Arc<dyn InboxHandler>;
}

/// Context-free inbox binding.
pub struct StaticInbox(pub Arc<dyn InboxHandler>);

impl InboxHandlerFactory for StaticInbox {
    fn for_ctx(&self, _ctx: &ResolvedExecutionContext) -> Arc<dyn InboxHandler> {
        self.0.clone()
    }
}

/// Closure inbox factory (e.g. `IcInbox::new(registry, ctx.clone())`).
pub struct CtxInbox<F>(pub F);

impl<F> InboxHandlerFactory for CtxInbox<F>
where
    F: Fn(&ResolvedExecutionContext) -> Arc<dyn InboxHandler> + Send + Sync,
{
    fn for_ctx(&self, ctx: &ResolvedExecutionContext) -> Arc<dyn InboxHandler> {
        (self.0)(ctx)
    }
}

/// The host's inbox dispatch table — keyed by connector-assigned
/// `handler` name (the `intercompany.v1` convention carries its version
/// inside the name).
#[derive(Default)]
pub struct InboxBook {
    factories: HashMap<String, Arc<dyn InboxHandlerFactory>>,
}

impl InboxBook {
    pub fn register(&mut self, handler: &str, factory: Arc<dyn InboxHandlerFactory>) -> &mut Self {
        self.factories.insert(handler.to_string(), factory);
        self
    }

    pub fn resolve(&self, handler: &str) -> Option<Arc<dyn InboxHandlerFactory>> {
        self.factories.get(handler).cloned()
    }
}

/// Connector-keyed effect dispatch with a per-connector maximum contract
/// version — the host only claims connectors it registered
/// (`effects::claim_for_connectors`), but the guard also defends against a
/// mid-upgrade race where a row staged at a newer version lands in an
/// older worker's claim batch.
pub struct EffectDispatcher {
    connectors: HashMap<String, (Arc<dyn EffectAdapter>, i32)>,
}

impl EffectDispatcher {
    pub fn new() -> Self {
        Self {
            connectors: HashMap::new(),
        }
    }

    pub fn register(
        &mut self,
        connector: &str,
        adapter: Arc<dyn EffectAdapter>,
        max_contract_version: i32,
    ) -> &mut Self {
        self.connectors
            .insert(connector.to_string(), (adapter, max_contract_version));
        self
    }

    /// Sorted connector names — the effect claim allowlist.
    pub fn connectors(&self) -> Vec<String> {
        let mut names: Vec<String> = self.connectors.keys().cloned().collect();
        names.sort();
        names
    }

    pub fn is_empty(&self) -> bool {
        self.connectors.is_empty()
    }
}

impl Default for EffectDispatcher {
    fn default() -> Self {
        Self::new()
    }
}

impl EffectAdapter for EffectDispatcher {
    fn dispatch<'a>(
        &'a self,
        effect: &'a ExternalEffectRow,
    ) -> Pin<Box<dyn Future<Output = EffectOutcome> + Send + 'a>> {
        match self.connectors.get(&effect.connector) {
            None => Box::pin(async move {
                EffectOutcome::Failed(Failure {
                    class: FailureClass::Permanent,
                    code: vocab::FEATURE_UNAVAILABLE.to_string(),
                    reason: format!("connector_unregistered:{}", effect.connector),
                })
            }),
            Some((_, max)) if effect.contract_version > *max => Box::pin(async move {
                EffectOutcome::Failed(Failure {
                    class: FailureClass::Permanent,
                    code: vocab::FEATURE_UNAVAILABLE.to_string(),
                    reason: format!(
                        "contract_version_unsupported:{}>{}",
                        effect.contract_version, max
                    ),
                })
            }),
            Some((adapter, _)) => adapter.dispatch(effect),
        }
    }
}

/// A permanently-disabled provider/connector: claims land here via the
/// dispatcher and park truthfully (`Permanent FEATURE_UNAVAILABLE` →
/// DEAD + dead-letter `provider_disabled`) instead of silently skipping
/// or retrying forever.
pub struct DisabledEffectAdapter;

impl EffectAdapter for DisabledEffectAdapter {
    fn dispatch<'a>(
        &'a self,
        effect: &'a ExternalEffectRow,
    ) -> Pin<Box<dyn Future<Output = EffectOutcome> + Send + 'a>> {
        Box::pin(async move {
            EffectOutcome::Failed(Failure {
                class: FailureClass::Permanent,
                code: vocab::FEATURE_UNAVAILABLE.to_string(),
                reason: format!("provider_disabled:{}", effect.connector),
            })
        })
    }
}

/// Contract-version gate over an [`OutboxAdapter`]: deliveries a newer
/// producer staged at `contract_version > max` park truthfully (DEAD +
/// dead-letter `contract_version_unsupported`) rather than being
/// mis-serialized by an older worker.
pub struct VersionedOutboxAdapter {
    pub inner: Arc<dyn OutboxAdapter>,
    pub max_contract_version: i32,
}

impl OutboxAdapter for VersionedOutboxAdapter {
    fn deliver<'a>(
        &'a self,
        delivery: &'a DeliveryRow,
    ) -> Pin<Box<dyn Future<Output = Result<Option<serde_json::Value>, Failure>> + Send + 'a>> {
        if delivery.event.contract_version > self.max_contract_version {
            let v = delivery.event.contract_version;
            let max = self.max_contract_version;
            return Box::pin(async move {
                Err(Failure {
                    class: FailureClass::Permanent,
                    code: vocab::FEATURE_UNAVAILABLE.to_string(),
                    reason: format!("contract_version_unsupported:{v}>{max}"),
                })
            });
        }
        self.inner.deliver(delivery)
    }
}

/// The per-tenant dispatch bundle shared by the host drivers: whose
/// tenant plane, which service principal mints per-row authority, and
/// the cooperative `stop` flag a graceful shutdown flips. `stop` is
/// checked between rows — the row already being handled finishes (its
/// tx commits); the rest of the claimed batch keeps its committed
/// leases and is reclaimed by the successor. The lease row IS the
/// durable checkpoint.
pub struct DispatchScope<'a> {
    pub registry: &'a DbRegistry,
    pub tenant_id: Uuid,
    pub principal: Uuid,
    pub stop: &'a AtomicBool,
}

/// A `resolve_worker` rejection classifies like a handler failure:
/// retryable provisioning/conflict codes re-drive on the next pass;
/// everything else (FORBIDDEN, inactive membership/entity, bad
/// principal) parks in dead-letters carrying the authorization
/// diagnostic.
pub fn auth_failure(e: &AuthorizationError) -> Failure {
    let class = match e.code() {
        c if c == vocab::RETRYABLE_CONFLICT
            || c == vocab::DEPENDENCY_UNAVAILABLE
            || c == vocab::VERSION_CONFLICT =>
        {
            FailureClass::Retryable
        }
        _ => FailureClass::Permanent,
    };
    Failure {
        class,
        code: e.code().to_string(),
        reason: format!("authority_unresolved:{}", e.reason()),
    }
}

/// One supervised pass over `jobs`, restricted to `book`'s handler
/// names: claim → **fresh `resolve_worker` per row** (the job's own
/// entity + book + correlation, re-checking tenant/entity/SP/membership
/// every row) → factory bind → fenced finalize — same tx discipline as
/// [`run_jobs_once`], but each row executes under its own freshly-minted
/// authority instead of an ambient ctx.
pub async fn run_jobs_dispatch_once(
    scope: &DispatchScope<'_>,
    ctx: &ResolvedExecutionContext,
    book: &JobBook,
    spec: &ClaimSpec,
) -> Result<RunReport, JobsError> {
    let registry = scope.registry;
    let target = open_routing_target(registry, ctx.route()).await?;
    let mut report = RunReport::default();

    let names = book.handlers();
    let jobs = {
        let spec = spec.clone();
        with_tenant(registry, &target, move |tx| {
            Box::pin(async move {
                queue::claim_for_handlers(tx, &spec, &names)
                    .await
                    .map_err(DriveError::Jobs)
            })
        })
        .await
        .map_err(into_jobs)?
    };
    report.claimed = jobs.len();

    for job in jobs {
        if scope.stop.load(Ordering::Relaxed) {
            break;
        }
        let job_id = job.job_id;
        let lease = job.lease(spec.lease_ms);
        let bound = match resolve_worker(
            registry,
            scope.principal,
            scope.tenant_id,
            &RequestSelection {
                entity_id: Some(job.entity_id),
                book_id: job.book_id,
                correlation_id: job.correlation_id.clone(),
                causation_id: job.causation_id.clone(),
            },
        )
        .await
        {
            Ok(job_ctx) => match book.resolve(&job.handler, job.handler_version) {
                Some(factory) => Ok(factory.for_ctx(&job_ctx)),
                None => Err(Failure {
                    class: FailureClass::Permanent,
                    code: vocab::FEATURE_UNAVAILABLE.to_string(),
                    reason: format!(
                        "handler_unregistered:{}@{}",
                        job.handler, job.handler_version
                    ),
                }),
            },
            Err(e) => Err(auth_failure(&e)),
        };
        let outcome = match bound {
            Ok(handler) => {
                let t2 = target.clone();
                let l2 = lease.clone();
                routing::with_tenant_connection(registry, t2, move |tx| {
                    Box::pin(async move {
                        let result = handler
                            .handle(tx, &job)
                            .await
                            .map_err(DriveError::Handler)?;
                        queue::complete(tx, job_id, &l2, result)
                            .await
                            .map_err(DriveError::Jobs)
                    })
                })
                .await
            }
            Err(f) => Err(DriveError::Handler(f)),
        };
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

/// One supervised pass over `inbox_messages`: tenant-wide claim →
/// dispatch on the row's connector-assigned `handler` name → per-row ctx
/// (the *receiving* entity the row names; entity-less rows bind under
/// the representative ctx, where entity-scoped consumers reject
/// truthfully) → fenced finalize.
pub async fn process_inbox_dispatch_once(
    scope: &DispatchScope<'_>,
    ctx: &ResolvedExecutionContext,
    book: &InboxBook,
    spec: &ClaimSpec,
) -> Result<RunReport, JobsError> {
    let registry = scope.registry;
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
        if scope.stop.load(Ordering::Relaxed) {
            break;
        }
        let message_id = message.message_id;
        let lease = message.lease(spec.lease_ms);
        let name = message.handler.clone().unwrap_or_default();
        let bound = match book.resolve(&name) {
            None => Err(Failure {
                class: FailureClass::Permanent,
                code: vocab::FEATURE_UNAVAILABLE.to_string(),
                reason: format!("handler_unregistered:{name}"),
            }),
            Some(factory) => match message.entity_id {
                Some(entity_id) => resolve_worker(
                    registry,
                    scope.principal,
                    scope.tenant_id,
                    &RequestSelection {
                        entity_id: Some(entity_id),
                        book_id: None,
                        correlation_id: message.correlation_id.clone(),
                        causation_id: None,
                    },
                )
                .await
                .map(|msg_ctx| factory.for_ctx(&msg_ctx))
                .map_err(|e| auth_failure(&e)),
                None => Ok(factory.for_ctx(ctx)),
            },
        };
        let outcome = match bound {
            Ok(handler) => {
                let t2 = target.clone();
                let l2 = lease.clone();
                routing::with_tenant_connection(registry, t2, move |tx| {
                    Box::pin(async move {
                        let receipt = handler
                            .handle(tx, &message)
                            .await
                            .map_err(DriveError::Handler)?;
                        inbox::complete(tx, message_id, &l2, receipt)
                            .await
                            .map_err(DriveError::Jobs)
                    })
                })
                .await
            }
            Err(f) => Err(DriveError::Handler(f)),
        };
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

/// One supervised pass over `external_effects`, claiming only the
/// dispatcher's registered connectors — lane-internal effect chains
/// (e.g. `psp:*`) are never touched, so a redrive the lane owns can never
/// be stolen by the host.
pub async fn drive_effects_scoped_once(
    scope: &DispatchScope<'_>,
    ctx: &ResolvedExecutionContext,
    dispatcher: &EffectDispatcher,
    spec: &ClaimSpec,
) -> Result<RunReport, JobsError> {
    let registry = scope.registry;
    let target = open_routing_target(registry, ctx.route()).await?;
    let mut report = RunReport::default();

    let connectors = dispatcher.connectors();
    let effects = {
        let spec = spec.clone();
        with_tenant(registry, &target, move |tx| {
            Box::pin(async move {
                effects::claim_for_connectors(tx, &spec, &connectors)
                    .await
                    .map_err(DriveError::Jobs)
            })
        })
        .await
        .map_err(into_jobs)?
    };
    report.claimed = effects.len();

    for effect in effects {
        if scope.stop.load(Ordering::Relaxed) {
            break;
        }
        let effect_id = effect.effect_id;
        let lease = effect.lease(spec.lease_ms);
        let out = dispatcher.dispatch(&effect).await; // connector boundary — outside any tx
        let res = match out {
            EffectOutcome::Confirmed {
                provider_ref,
                evidence,
            } => {
                finalize(registry, &target, move |tx| {
                    Box::pin(async move {
                        effects::confirm(tx, effect_id, &lease, provider_ref.as_deref(), evidence)
                            .await
                            .map(|_| FinalizeKind::Succeeded)
                    })
                })
                .await
            }
            EffectOutcome::Submitted { provider_ref } => {
                finalize(registry, &target, move |tx| {
                    Box::pin(async move {
                        effects::mark_submitted(tx, effect_id, &lease, &provider_ref)
                            .await
                            .map(|_| FinalizeKind::Succeeded)
                    })
                })
                .await
            }
            EffectOutcome::Failed(f) => {
                finalize(registry, &target, move |tx| {
                    Box::pin(async move { effects::fail(tx, effect_id, &lease, &f).await })
                })
                .await
            }
            EffectOutcome::Ambiguous { evidence } => {
                finalize(registry, &target, move |tx| {
                    Box::pin(async move {
                        effects::report_ambiguous(tx, effect_id, &lease, evidence).await
                    })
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
