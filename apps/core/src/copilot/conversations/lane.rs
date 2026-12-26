//! The `agent.run` worker lane (Phase 2c-4, requirement 4.4).
//!
//! A triggered run is a conversation run that the platform starts, and every
//! model turn of it runs here, in the worker, never in an API process. An
//! `agent.run` job is the unit: a first job names the automation that
//! authorised it and what it pinned, and creates the run; a continuation job
//! (`{run_id}`, enqueued in the transaction that resumed the run) carries on a
//! run after a person approved or rejected its parked write, or the approval
//! window expired.
//!
//! One pass of the lane, per entity:
//!
//! 1. stop claiming when the host is stopping;
//! 2. expire the entity's overdue trigger proposals, which enqueues their
//!    continuations;
//! 3. claim as many `agent.run` jobs as the process and the workspace have free
//!    slots for (`FINANCE_AGENT_RUN_CONCURRENCY`, `..._TENANT_CONCURRENCY`), and
//!    spawn each into the lane's task set, holding its slots; the pass returns
//!    without waiting for any model.
//!
//! Each task holds its job's lease with a heartbeat. A lease that is lost, or a
//! heartbeat that cannot be written, drops the execution on the spot: fail
//! closed, because a newer lease owner may already be running the job. The row
//! lease is the ownership record; a finished run completes the job under its
//! fencing token.
//!
//! What a claim means is decided by [`on_claim`], a pure function: a job
//! reclaimed after a crash finds its run still `running` and ends it as
//! `interrupted` (a model turn is never replayed), a trigger that was turned off
//! or whose person changed cancels the run, and only a run that is `queued` or
//! `running` and still authorised executes.
//!
//! A daily-sweep job is the one first job that may end with no run: before any
//! run exists the lane asks the books what is overdue (`sweep::precheck`), and a
//! day with nothing overdue completes the job (`nothing_due`). A day with
//! something overdue starts the run and raises its review work item.
//!
//! The GST return operator's daily job is another: it makes no run at all. It
//! raises the day's reminders and queues one job for each return to prepare
//! (`tax::returns::operator`). Each of those is an ordinary first job whose run
//! makes one gated write of its own before a model sees it (`Inner::prepare`).
//!
//! No transaction is held across a model call: the lane's own reads and the
//! runner's calls are each short, and the long part is a provider request with
//! nothing open.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use serde_json::{json, Map, Value};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::task::JoinSet;
use uuid::Uuid;

use crate::auth::TenantContext;
use crate::config::AgentRunSettings;
use crate::copilot::conversations::dispatch;
use crate::copilot::conversations::runner::{OwnWrite, RunnerEngine};
use crate::copilot::conversations::store;
use crate::copilot::conversations::sweep::{self, Exceptions, SweepError};
use crate::copilot::conversations::types::{
    error_code, ProposalStatus, Run, RunStatus, TriggerKind,
};
use crate::db::routing::{self, Target};
use crate::db::DbRegistry;
use crate::finance::authorization::{open_routing_target, ResolvedExecutionContext, ResolvedRoute};
use crate::finance::context::error as vocab;
use crate::finance::copilot::act_gate;
use crate::finance::copilot::enterprise::{self, DailySubject, Trigger};
use crate::finance::jobs::host::{LaneReport, PerEntityLane};
use crate::finance::jobs::queue::{self, AGENT_RUN_HANDLER};
use crate::finance::jobs::{ClaimSpec, Failure, FailureClass, JobRow, JobsError, Lease};
use crate::tax::returns::calendar::today_ist;
use crate::tax::returns::operator::{self, ReturnSubject};

/// How long a claimed `agent.run` lease lasts without a heartbeat.
pub const LEASE_MS: i64 = 60_000;
/// How often a running task renews its lease.
pub const HEARTBEAT: Duration = Duration::from_secs(15);
/// The reason on the `run.cancelled` event of a run whose trigger was turned
/// off (or changed hands) before the worker got to it.
pub const TRIGGER_DISABLED: &str = "trigger_disabled";

// ---------------------------------------------------------------------------
// Pure decisions
// ---------------------------------------------------------------------------

/// What an `agent.run` job asks for, read from its input.
#[derive(Debug, Clone, PartialEq)]
pub enum JobInput {
    /// A first job: the automation that authorised it, the kind of run, and
    /// the ids the trigger pinned (everything else in the input).
    First {
        automation_id: Uuid,
        kind: TriggerKind,
        subject: Value,
    },
    /// A continuation: exactly `{run_id}`. Everything else is read from the run
    /// row, never from a payload.
    Continuation { run_id: Uuid },
}

/// Read a job's input. The input is a claim, not authority: this only shapes
/// it, and the run and the automation row decide what is allowed.
pub fn parse_input(input: &Value) -> Result<JobInput, &'static str> {
    let obj = input.as_object().ok_or("input_not_object")?;
    if let Some(run_id) = obj.get("run_id") {
        if obj.len() != 1 {
            return Err("continuation_input_not_exact");
        }
        let run_id = run_id
            .as_str()
            .and_then(|s| Uuid::parse_str(s).ok())
            .ok_or("run_id_invalid")?;
        return Ok(JobInput::Continuation { run_id });
    }
    let automation_id = obj
        .get("automation_id")
        .and_then(Value::as_str)
        .and_then(|s| Uuid::parse_str(s).ok())
        .ok_or("automation_id_invalid")?;
    let kind = obj
        .get("kind")
        .and_then(Value::as_str)
        .and_then(TriggerKind::parse)
        .ok_or("kind_invalid")?;
    let subject: Map<String, Value> = obj
        .iter()
        .filter(|(key, _)| !matches!(key.as_str(), "automation_id" | "kind"))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    Ok(JobInput::First {
        automation_id,
        kind,
        subject: Value::Object(subject),
    })
}

/// What a claim of an `agent.run` job leads to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClaimAction {
    /// Run (or start) the run's model turns.
    Execute,
    /// A previous owner died while the run was `running`: end it as
    /// `interrupted`. A model turn is never replayed.
    FailInterrupted,
    /// The trigger is off or its person changed: cancel the run.
    Cancel,
    /// Nothing to do: the run is already finished, or parked and waiting for a
    /// person (its own continuation job will come).
    CompleteNoop,
}

/// The facts [`on_claim`] decides from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClaimFacts {
    /// The job's fencing token after this claim (1 on the first claim).
    pub fencing: i64,
    /// The run's status, `None` for a first job that has not made its run yet.
    pub run: Option<RunStatus>,
    /// The automation row is ACTIVE or EXHAUSTED, has no cancel request, and
    /// still names this kind of trigger.
    pub trigger_runnable: bool,
    /// The person the trigger acts as is the person who owns the run (always
    /// true for a run that does not exist yet).
    pub owner_matches: bool,
}

/// Decide what a claimed job does. Precedence: a finished run is left alone; a
/// run found `running` on a reclaim was interrupted; a parked run is left to its
/// own continuation; then the trigger and the person must still be authorised.
pub fn on_claim(f: ClaimFacts) -> ClaimAction {
    match f.run {
        Some(status) if status.is_terminal() => return ClaimAction::CompleteNoop,
        Some(RunStatus::Running) if f.fencing > 1 => return ClaimAction::FailInterrupted,
        Some(RunStatus::AwaitingApproval | RunStatus::ClientToolPending | RunStatus::Executing) => {
            return ClaimAction::CompleteNoop
        }
        _ => {}
    }
    if f.trigger_runnable && f.owner_matches {
        ClaimAction::Execute
    } else {
        ClaimAction::Cancel
    }
}

/// The schema a pool-routed workspace lives in; a dedicated-database
/// (enterprise silo) workspace has none the lane can run a model turn against.
fn pool_schema(route: &ResolvedRoute) -> Option<&str> {
    match route {
        ResolvedRoute::PoolSchema(schema) => Some(schema),
        ResolvedRoute::SiloDsn(_) => None,
    }
}

fn trigger_kind_of(trigger: Trigger) -> TriggerKind {
    match trigger {
        Trigger::DocumentRegistered => TriggerKind::DocumentRegistered,
        Trigger::BankImportCommitted => TriggerKind::BankImportCommitted,
        Trigger::DailySweep => TriggerKind::DailySweep,
        Trigger::TaxReturnPrep => TriggerKind::TaxReturnPrep,
    }
}

// ---------------------------------------------------------------------------
// Capacity: the process-wide and the per-workspace limit
// ---------------------------------------------------------------------------

/// One run's place in the lane: a slot of the process limit and one of its
/// workspace's. Released when the task ends.
struct Slot {
    _process: OwnedSemaphorePermit,
    _tenant: OwnedSemaphorePermit,
}

/// The two concurrency limits. A run is a model conversation that can think for
/// minutes, so the lane bounds itself instead of using the queue's tenant-wide
/// lease budget (which `agent.run` is excluded from).
struct Capacity {
    process: Arc<Semaphore>,
    per_tenant: usize,
    tenants: Mutex<HashMap<Uuid, Arc<Semaphore>>>,
}

impl Capacity {
    fn new(settings: &AgentRunSettings) -> Self {
        Self {
            process: Arc::new(Semaphore::new(settings.concurrency)),
            per_tenant: settings.tenant_concurrency,
            tenants: Mutex::new(HashMap::new()),
        }
    }

    fn tenant(&self, tenant_id: Uuid) -> Arc<Semaphore> {
        lock(&self.tenants)
            .entry(tenant_id)
            .or_insert_with(|| Arc::new(Semaphore::new(self.per_tenant)))
            .clone()
    }

    /// Up to `want` slots for `tenant_id`: never more than the process or the
    /// workspace has free right now.
    fn take(&self, tenant_id: Uuid, want: usize) -> Vec<Slot> {
        let tenant = self.tenant(tenant_id);
        let mut slots = Vec::new();
        while slots.len() < want {
            let Ok(process) = self.process.clone().try_acquire_owned() else {
                break;
            };
            let Ok(of_tenant) = tenant.clone().try_acquire_owned() else {
                break;
            };
            slots.push(Slot {
                _process: process,
                _tenant: of_tenant,
            });
        }
        slots
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

// ---------------------------------------------------------------------------
// The lane
// ---------------------------------------------------------------------------

/// What a job's execution decided for its row.
#[derive(Debug)]
pub(crate) enum JobOutcome {
    /// Finish the job with this result (the run's id and status).
    Complete(Value),
    /// The job could not be carried out at all.
    Fail(Failure),
}

/// The workspace and entity a pass is serving, and the contexts it acts with.
struct Scope {
    entity_id: Uuid,
    /// The worker principal, for the automation read.
    worker: ResolvedExecutionContext,
    /// Schema-only context for reads that are not owner-scoped.
    lane: TenantContext,
}

impl Scope {
    /// The context a run executes under: the person the trigger acts as, with
    /// exactly the kind's scopes. Membership is re-checked on every gate call.
    fn owner_ctx(&self, owner: Uuid, kind: TriggerKind) -> TenantContext {
        TenantContext {
            user_id: owner.to_string(),
            tenant_id: self.lane.tenant_id.clone(),
            schema_name: self.lane.schema_name.clone(),
            scopes: dispatch::kind_scopes(kind)
                .iter()
                .map(|s| (*s).to_string())
                .collect(),
        }
    }
}

#[derive(Clone, Copy)]
struct RunRef {
    run_id: Uuid,
    owner: Uuid,
    kind: TriggerKind,
}

/// A job a task is working on, kept where the drain can reach it.
struct Inflight {
    target: Target,
    lease: Lease,
    lane: TenantContext,
    run: Mutex<Option<RunRef>>,
    /// Set once the task has finalised (or deliberately given up) its job.
    finished: AtomicBool,
}

struct InflightGuard {
    inner: Arc<Inner>,
    job_id: Uuid,
}

impl Drop for InflightGuard {
    fn drop(&mut self) {
        lock(&self.inner.inflight).remove(&self.job_id);
    }
}

struct Inner {
    registry: Arc<DbRegistry>,
    runner: Arc<RunnerEngine>,
    capacity: Capacity,
    tasks: Mutex<JoinSet<()>>,
    inflight: Mutex<HashMap<Uuid, Arc<Inflight>>>,
    draining: AtomicBool,
    heartbeat: Duration,
}

/// The `agent.run` lane. Cheap to clone the handle of; one per worker host.
pub struct AgentRuns {
    inner: Arc<Inner>,
}

impl AgentRuns {
    pub fn new(
        registry: Arc<DbRegistry>,
        runner: Arc<RunnerEngine>,
        settings: &AgentRunSettings,
    ) -> Self {
        Self {
            inner: Arc::new(Inner {
                registry,
                runner,
                capacity: Capacity::new(settings),
                tasks: Mutex::new(JoinSet::new()),
                inflight: Mutex::new(HashMap::new()),
                draining: AtomicBool::new(false),
                heartbeat: HEARTBEAT,
            }),
        }
    }

    /// Renew leases this often instead of every [`HEARTBEAT`] (a test seam: the
    /// stolen-lease proof must see a heartbeat within the test, not in 15 s).
    pub fn with_heartbeat(mut self, every: Duration) -> Self {
        Arc::get_mut(&mut self.inner)
            .expect("with_heartbeat is called before the lane is shared")
            .heartbeat = every;
        self
    }

    /// Wait up to `grace` for the runs in flight, then end the rest: each run
    /// still `running` fails as `interrupted` and its job is finalised, and a
    /// job that never made a run goes back to the queue. No job this lane
    /// claimed stays leased. Call it after the host's passes have stopped.
    pub async fn drain(&self, grace: Duration) {
        self.inner.drain(grace).await;
    }
}

impl PerEntityLane for AgentRuns {
    fn name(&self) -> &'static str {
        "agent.run"
    }

    fn drive<'a>(
        &'a self,
        _registry: &'a DbRegistry,
        ctx: &'a ResolvedExecutionContext,
        spec: &'a ClaimSpec,
        stop: &'a AtomicBool,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<LaneReport, JobsError>> + Send + 'a>,
    > {
        Box::pin(async move { self.inner.pass(ctx, spec, stop).await })
    }

    fn drain<'a>(
        &'a self,
        grace: Duration,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + 'a>> {
        Box::pin(async move { self.inner.drain(grace).await })
    }
}

fn permanent(code: &str, reason: impl Into<String>) -> Failure {
    Failure {
        class: FailureClass::Permanent,
        code: code.to_string(),
        reason: reason.into(),
    }
}

fn retryable(reason: impl Into<String>) -> Failure {
    Failure {
        class: FailureClass::Retryable,
        code: vocab::DEPENDENCY_UNAVAILABLE.to_string(),
        reason: reason.into(),
    }
}

fn result_of(run_id: Uuid, status: &str) -> Value {
    json!({"run_id": run_id, "status": status})
}

/// How a job ends once its run segment has stopped: finished under its fencing
/// token, never retried, whatever stopped the run. A failed run's error code
/// becomes the result's `reason`. A run that found no usable provider is
/// already failed `model_not_configured` with words naming where to set one
/// (`RunnerEngine::execute`), so its job ends here once: one document or import
/// event never turns into retries against the same missing provider, and the
/// trigger stays on for the next event.
pub(crate) fn segment_outcome(run_id: Uuid, status: &str, reason: Option<&str>) -> JobOutcome {
    let mut result = result_of(run_id, status);
    if let Some(reason) = reason.filter(|_| status == RunStatus::Failed.as_str()) {
        result["reason"] = json!(reason);
    }
    JobOutcome::Complete(result)
}

impl Inner {
    /// One pass for one entity (see the module docs).
    async fn pass(
        self: &Arc<Self>,
        ctx: &ResolvedExecutionContext,
        spec: &ClaimSpec,
        stop: &AtomicBool,
    ) -> Result<LaneReport, JobsError> {
        self.reap();
        if stop.load(Ordering::Relaxed) || self.draining.load(Ordering::Relaxed) {
            return Ok(LaneReport {
                detail: Some("stopping".into()),
                ..Default::default()
            });
        }
        let tenant_id = ctx.tenant_id();
        let entity_id = ctx.entity_id();
        let target = open_routing_target(&self.registry, ctx.route()).await?;
        let Some(schema) = pool_schema(ctx.route()) else {
            return self.refuse_silo(&target, spec, entity_id).await;
        };
        let lane = TenantContext {
            user_id: Uuid::nil().to_string(),
            tenant_id: tenant_id.to_string(),
            schema_name: schema.to_string(),
            scopes: vec![],
        };

        let mut detail = Vec::new();
        match self
            .runner
            .sweep_expired_trigger_runs(&lane, entity_id)
            .await
        {
            Ok(0) => {}
            Ok(n) => detail.push(format!("expired:{n}")),
            Err(e) => {
                tracing::warn!(%entity_id, "agent.run expiry sweep failed: {e}");
                detail.push("sweep_failed".to_string());
            }
        }

        let slots = self
            .capacity
            .take(tenant_id, usize::try_from(spec.limit).unwrap_or(0));
        if slots.is_empty() {
            detail.push("no_capacity".to_string());
            return Ok(LaneReport {
                detail: Some(detail.join(",")),
                ..Default::default()
            });
        }
        let claim = ClaimSpec {
            limit: slots.len() as i64,
            lease_ms: LEASE_MS,
            max_inflight: 1,
            ..spec.clone()
        };
        let jobs = routing::with_tenant_connection::<_, JobsError, _>(
            &self.registry,
            target.clone(),
            move |tx| {
                Box::pin(async move {
                    queue::claim_for_entity_handler(tx, &claim, AGENT_RUN_HANDLER, entity_id).await
                })
            },
        )
        .await?;

        let claimed = jobs.len();
        let scope = Arc::new(Scope {
            entity_id,
            worker: ctx.clone(),
            lane,
        });
        for (job, slot) in jobs.into_iter().zip(slots) {
            let inner = self.clone();
            let scope = scope.clone();
            let target = target.clone();
            lock(&self.tasks).spawn(async move {
                inner.run_job(scope, target, job, slot).await;
            });
        }
        detail.push(format!("claimed:{claimed}"));
        Ok(LaneReport {
            processed: claimed,
            detail: Some(detail.join(",")),
            ..Default::default()
        })
    }

    /// A dedicated-database workspace has no schema the lane can run a model
    /// turn against: its jobs fail permanently and visibly.
    async fn refuse_silo(
        &self,
        target: &Target,
        spec: &ClaimSpec,
        entity_id: Uuid,
    ) -> Result<LaneReport, JobsError> {
        let claim = ClaimSpec {
            lease_ms: LEASE_MS,
            max_inflight: 1,
            ..spec.clone()
        };
        let refused = routing::with_tenant_connection::<_, JobsError, _>(
            &self.registry,
            target.clone(),
            move |tx| {
                Box::pin(async move {
                    let jobs =
                        queue::claim_for_entity_handler(tx, &claim, AGENT_RUN_HANDLER, entity_id)
                            .await?;
                    for job in &jobs {
                        queue::fail(
                            tx,
                            job.job_id,
                            &job.lease(LEASE_MS),
                            &permanent(
                                vocab::FEATURE_UNAVAILABLE,
                                error_code::TRIGGER_TENANT_UNSUPPORTED,
                            ),
                        )
                        .await?;
                    }
                    Ok(jobs.len())
                })
            },
        )
        .await?;
        Ok(LaneReport {
            processed: refused,
            dead_lettered: refused,
            ..Default::default()
        })
    }

    /// Drop the tasks that already ended so the set does not grow for the life
    /// of the process; a panicked task is logged (its lease expires and the
    /// reclaim ends its run).
    fn reap(&self) {
        let mut tasks = lock(&self.tasks);
        while let Some(done) = tasks.try_join_next() {
            if let Err(e) = done {
                if e.is_panic() {
                    tracing::error!("an agent.run task panicked: {e}");
                }
            }
        }
    }

    /// One job's task: hold its lease while it executes, then finalise.
    async fn run_job(self: Arc<Self>, scope: Arc<Scope>, target: Target, job: JobRow, _slot: Slot) {
        let job_id = job.job_id;
        let lease = job.lease(LEASE_MS);
        let entry = Arc::new(Inflight {
            target: target.clone(),
            lease: lease.clone(),
            lane: scope.lane.clone(),
            run: Mutex::new(None),
            finished: AtomicBool::new(false),
        });
        lock(&self.inflight).insert(job_id, entry.clone());
        let _guard = InflightGuard {
            inner: self.clone(),
            job_id,
        };

        let held = self.hold_lease(&target, job_id, &lease);
        let work = self.execute_job(&scope, &job, &entry);
        tokio::select! {
            lost = held => {
                tracing::warn!(%job_id, "agent.run lease not held ({lost}); dropping the execution");
            }
            outcome = work => {
                self.finalize(&target, job_id, &lease, outcome).await;
                entry.finished.store(true, Ordering::SeqCst);
            }
        }
    }

    /// Renew the lease until it cannot be renewed, then say why. It never
    /// returns while the lease is held.
    async fn hold_lease(&self, target: &Target, job_id: Uuid, lease: &Lease) -> String {
        let mut tick = tokio::time::interval(self.heartbeat);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        tick.tick().await;
        loop {
            tick.tick().await;
            let lease = lease.clone();
            let beat = routing::with_tenant_connection::<_, JobsError, _>(
                &self.registry,
                target.clone(),
                move |tx| Box::pin(async move { queue::heartbeat(tx, job_id, &lease).await }),
            )
            .await;
            if let Err(e) = beat {
                return format!("{}:{}", e.code(), e.reason());
            }
        }
    }

    /// Finish the job under its fencing token. A lost lease means a newer owner
    /// has the row, and its finalisation wins.
    async fn finalize(&self, target: &Target, job_id: Uuid, lease: &Lease, outcome: JobOutcome) {
        let lease = lease.clone();
        let done = routing::with_tenant_connection::<_, JobsError, _>(
            &self.registry,
            target.clone(),
            move |tx| {
                Box::pin(async move {
                    match outcome {
                        JobOutcome::Complete(result) => queue::complete(tx, job_id, &lease, result)
                            .await
                            .map(|_| ()),
                        JobOutcome::Fail(failure) => {
                            queue::fail(tx, job_id, &lease, &failure).await.map(|_| ())
                        }
                    }
                })
            },
        )
        .await;
        if let Err(e) = done {
            tracing::warn!(%job_id, "agent.run job not finalised: {}:{}", e.code(), e.reason());
        }
    }

    // -----------------------------------------------------------------------
    // Executing one job
    // -----------------------------------------------------------------------

    async fn execute_job(&self, scope: &Scope, job: &JobRow, entry: &Inflight) -> JobOutcome {
        let input = match parse_input(&job.input) {
            Ok(input) => input,
            Err(reason) => {
                return JobOutcome::Fail(permanent(vocab::FORBIDDEN, format!("job_input:{reason}")))
            }
        };
        let registry = &*self.registry;
        let existing = match &input {
            JobInput::First { .. } => {
                store::trigger_run_by_key(registry, &scope.lane, &job.dedupe_key).await
            }
            JobInput::Continuation { run_id } => {
                match store::trigger_run(registry, &scope.lane, *run_id, scope.entity_id).await {
                    Ok(Some(run)) => Ok(Some(run)),
                    Ok(None) => {
                        return JobOutcome::Fail(permanent(vocab::FORBIDDEN, "run_not_found"))
                    }
                    Err(e) => Err(e),
                }
            }
        };
        let existing = match existing {
            Ok(run) => run,
            Err(e) => {
                tracing::warn!(job_id = %job.job_id, "agent.run run lookup failed: {e}");
                return JobOutcome::Fail(retryable("run_lookup"));
            }
        };

        // Who and what authorised the job: the automation row, never the input.
        let (automation_id, kind, first) = match (&input, &existing) {
            (
                JobInput::First {
                    automation_id,
                    kind,
                    subject,
                },
                _,
            ) => (*automation_id, *kind, Some(subject.clone())),
            (JobInput::Continuation { .. }, Some(run)) => {
                match (run.automation_id, run.trigger_kind) {
                    (Some(automation_id), Some(kind)) => (automation_id, kind, None),
                    _ => {
                        return JobOutcome::Fail(permanent(vocab::FORBIDDEN, "run_without_trigger"))
                    }
                }
            }
            (JobInput::Continuation { .. }, None) => {
                return JobOutcome::Fail(permanent(vocab::FORBIDDEN, "run_not_found"))
            }
        };
        let standing =
            match enterprise::trigger_standing(registry, &scope.worker, automation_id).await {
                Ok(standing) => standing,
                Err(e) => {
                    tracing::warn!(job_id = %job.job_id, "agent.run trigger read failed: {e}");
                    return self
                        .infrastructure_error(scope, existing.as_ref(), kind)
                        .await;
                }
            };
        let (runnable, run_as) = match &standing {
            Some(s) => (
                s.runnable() && trigger_kind_of(s.trigger) == kind,
                s.run_as_user_id,
            ),
            None => (false, None),
        };
        let owner_matches = match (&existing, run_as) {
            (Some(run), Some(person)) => run.proposed_by_user_id == person,
            (None, Some(_)) => true,
            (_, None) => false,
        };
        let action = on_claim(ClaimFacts {
            fencing: job.fencing,
            run: existing.as_ref().map(|r| r.status),
            trigger_runnable: runnable,
            owner_matches,
        });

        match (action, existing) {
            (ClaimAction::CompleteNoop, Some(run)) => {
                JobOutcome::Complete(result_of(run.id, run.status.as_str()))
            }
            (ClaimAction::FailInterrupted, Some(run)) => {
                self.interrupt_run(scope, &run, kind).await
            }
            (ClaimAction::Cancel, existing) => {
                self.cancel_job(
                    scope,
                    job,
                    existing,
                    first,
                    automation_id,
                    kind,
                    run_as,
                    entry,
                )
                .await
            }
            (ClaimAction::Execute, existing) => {
                // `on_claim` only executes with the person known.
                let Some(person) = run_as else {
                    return JobOutcome::Fail(permanent(vocab::FORBIDDEN, "run_as_unknown"));
                };
                self.execute_run(
                    scope,
                    job,
                    existing,
                    first,
                    automation_id,
                    kind,
                    person,
                    entry,
                )
                .await
            }
            // CompleteNoop and FailInterrupted only arise from a run that exists.
            (ClaimAction::CompleteNoop | ClaimAction::FailInterrupted, None) => {
                JobOutcome::Fail(permanent(vocab::FORBIDDEN, "run_not_found"))
            }
        }
    }

    /// A previous owner died while the run was `running`: end the run.
    async fn interrupt_run(&self, scope: &Scope, run: &Run, kind: TriggerKind) -> JobOutcome {
        let ctx = scope.owner_ctx(run.proposed_by_user_id, kind);
        match self
            .runner
            .fail_run(
                &ctx,
                run.id,
                error_code::INTERRUPTED,
                "the worker that was running this stopped before it finished",
            )
            .await
        {
            Ok(_) => JobOutcome::Complete(json!({
                "run_id": run.id,
                "status": RunStatus::Failed.as_str(),
                "reason": error_code::INTERRUPTED,
            })),
            Err(e) => {
                tracing::warn!(run_id = %run.id, "agent.run could not end an interrupted run: {e}");
                JobOutcome::Fail(retryable("interrupt_run"))
            }
        }
    }

    /// The trigger is off or its person changed. Cancel the run; a first job
    /// that has no run yet gets one made and cancelled, so the event leaves a
    /// visible record of why it was not processed.
    #[allow(clippy::too_many_arguments)]
    async fn cancel_job(
        &self,
        scope: &Scope,
        job: &JobRow,
        existing: Option<Run>,
        first: Option<Value>,
        automation_id: Uuid,
        kind: TriggerKind,
        run_as: Option<Uuid>,
        entry: &Inflight,
    ) -> JobOutcome {
        let (run, owner) = match existing {
            Some(run) => {
                let owner = run.proposed_by_user_id;
                (run, owner)
            }
            None => {
                let (Some(subject), Some(person)) = (first, run_as) else {
                    return JobOutcome::Complete(json!({
                        "status": "skipped",
                        "reason": TRIGGER_DISABLED,
                    }));
                };
                match self
                    .create_run(scope, job, automation_id, kind, subject, person)
                    .await
                {
                    Ok(run) => (run, person),
                    Err(outcome) => return outcome,
                }
            }
        };
        *lock(&entry.run) = Some(RunRef {
            run_id: run.id,
            owner,
            kind,
        });
        let ctx = scope.owner_ctx(owner, kind);
        if let Err(e) = self
            .runner
            .cancel_run_for(&ctx, run.id, TRIGGER_DISABLED)
            .await
        {
            tracing::warn!(run_id = %run.id, "agent.run could not cancel a run: {e}");
            return JobOutcome::Fail(retryable("cancel_run"));
        }
        let status = self.status_of(&ctx, run.id).await;
        JobOutcome::Complete(json!({
            "run_id": run.id,
            "status": status,
            "reason": TRIGGER_DISABLED,
        }))
    }

    /// Make the run a first job asks for (idempotent on the job's dedupe key).
    async fn create_run(
        &self,
        scope: &Scope,
        job: &JobRow,
        automation_id: Uuid,
        kind: TriggerKind,
        subject: Value,
        person: Uuid,
    ) -> Result<Run, JobOutcome> {
        let ctx = scope.owner_ctx(person, kind);
        store::create_trigger_run(
            &self.registry,
            &ctx,
            store::NewTriggerRun {
                automation_id,
                kind,
                entity_id: scope.entity_id,
                subject,
                dedupe_key: job.dedupe_key.clone(),
            },
        )
        .await
        .map(|(run, _created)| run)
        .map_err(|e| {
            tracing::warn!(job_id = %job.job_id, "agent.run could not create the run: {e}");
            JobOutcome::Fail(retryable("create_run"))
        })
    }

    /// An infrastructure failure before this segment ran anything. A run that
    /// is not yet running can simply be retried; one that is `running` (a
    /// continuation) must not be: a retry would claim it as a reclaim and end it
    /// as interrupted anyway, so it fails now with a reason.
    async fn infrastructure_error(
        &self,
        scope: &Scope,
        run: Option<&Run>,
        kind: TriggerKind,
    ) -> JobOutcome {
        match run {
            Some(run) if run.status == RunStatus::Running => {
                let ctx = scope.owner_ctx(run.proposed_by_user_id, kind);
                match self
                    .runner
                    .fail_run(
                        &ctx,
                        run.id,
                        error_code::INTERNAL,
                        "a dependency was unavailable when the run was continued",
                    )
                    .await
                {
                    Ok(_) => JobOutcome::Complete(json!({
                        "run_id": run.id,
                        "status": RunStatus::Failed.as_str(),
                        "reason": error_code::INTERNAL,
                    })),
                    Err(_) => JobOutcome::Fail(retryable("fail_run")),
                }
            }
            _ => JobOutcome::Fail(retryable("dependency_unavailable")),
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn execute_run(
        &self,
        scope: &Scope,
        job: &JobRow,
        existing: Option<Run>,
        first: Option<Value>,
        automation_id: Uuid,
        kind: TriggerKind,
        person: Uuid,
        entry: &Inflight,
    ) -> JobOutcome {
        let ctx = scope.owner_ctx(person, kind);

        // The person must still be a member who can act on this entity. The
        // run's own gate calls re-check on every write; this stops a run whose
        // person has left before it spends a model call.
        let person_ctx = match act_gate::resolve_lane(&self.registry, &ctx).await {
            Err(e) => {
                tracing::warn!(job_id = %job.job_id, "agent.run authority check failed: {e}");
                return self
                    .infrastructure_error(scope, existing.as_ref(), kind)
                    .await;
            }
            Ok(Err(_)) => {
                return self
                    .unauthorized(
                        scope,
                        job,
                        existing,
                        first,
                        automation_id,
                        kind,
                        person,
                        entry,
                    )
                    .await;
            }
            Ok(Ok(person_ctx)) => person_ctx,
        };

        // The daily sweep asks the books, not a model, whether there is
        // anything to say. Nothing overdue ends the job here with no run.
        let sweep_day = match (kind, first.as_ref()) {
            (TriggerKind::DailySweep, Some(subject)) => match DailySubject::parse(subject) {
                Some(day) => Some(day.date),
                None => {
                    return JobOutcome::Fail(permanent(vocab::FORBIDDEN, "job_input:date_invalid"))
                }
            },
            _ => None,
        };
        let exceptions = match sweep_day {
            Some(date) => match sweep::precheck(&self.registry, &person_ctx, date).await {
                Ok(found) => Some(found),
                Err(SweepError::Forbidden(why)) => {
                    tracing::warn!(job_id = %job.job_id, "agent.run sweep read refused: {why}");
                    return self
                        .unauthorized(
                            scope,
                            job,
                            existing,
                            first,
                            automation_id,
                            kind,
                            person,
                            entry,
                        )
                        .await;
                }
                Err(SweepError::Unavailable(why)) => {
                    tracing::warn!(job_id = %job.job_id, "agent.run sweep precheck failed: {why}");
                    return self
                        .infrastructure_error(scope, existing.as_ref(), kind)
                        .await;
                }
            },
            None => None,
        };
        if let (Some(date), Some(found)) = (sweep_day, exceptions.as_ref()) {
            if found.is_empty() && existing.is_none() {
                return JobOutcome::Complete(sweep::nothing_due_result(date));
            }
        }

        // The return operator's daily job plans the day and makes no run.
        if let (TriggerKind::TaxReturnPrep, None, Some(subject)) = (kind, &existing, &first) {
            if DailySubject::parse(subject).is_some() {
                return match self.plan_returns(scope, &person_ctx, automation_id).await {
                    Ok(result) => JobOutcome::Complete(result),
                    Err(SweepError::Forbidden(why)) => {
                        tracing::warn!(job_id = %job.job_id, "agent.run tax read refused: {why}");
                        self.unauthorized(
                            scope,
                            job,
                            existing,
                            first,
                            automation_id,
                            kind,
                            person,
                            entry,
                        )
                        .await
                    }
                    Err(SweepError::Unavailable(why)) => {
                        tracing::warn!(job_id = %job.job_id, "agent.run tax pass failed: {why}");
                        JobOutcome::Fail(retryable("tax_return_pass"))
                    }
                };
            }
            if ReturnSubject::parse(subject).is_none() {
                return JobOutcome::Fail(permanent(vocab::FORBIDDEN, "job_input:return_invalid"));
            }
        }

        let run = match existing {
            Some(run) => run,
            None => {
                let Some(subject) = first else {
                    return JobOutcome::Fail(permanent(vocab::FORBIDDEN, "run_not_found"));
                };
                match self
                    .create_run(scope, job, automation_id, kind, subject, person)
                    .await
                {
                    Ok(run) => run,
                    Err(outcome) => return outcome,
                }
            }
        };
        *lock(&entry.run) = Some(RunRef {
            run_id: run.id,
            owner: person,
            kind,
        });

        // The day's review item, once the run it links to exists. A retried or
        // reclaimed job finds the item it already made.
        if let (Some(date), Some(found)) = (sweep_day, exceptions.as_ref()) {
            if !found.is_empty() {
                if let Some(outcome) = self
                    .queue_sweep_item(scope, job, &run, kind, automation_id, date, found)
                    .await
                {
                    return outcome;
                }
            }
        }

        // A fresh wall-clock allowance for this segment: the owner's think time
        // and the time the job waited in the queue are not the run's.
        if let Err(e) = store::begin_trigger_segment(&self.registry, &ctx, run.id).await {
            tracing::warn!(run_id = %run.id, "agent.run could not start a segment: {e}");
            return self.infrastructure_error(scope, Some(&run), kind).await;
        }
        // Where this segment's events start: a `run.resumed` after it means a
        // person resumed the run while this segment was still finishing, and
        // the continuation job they queued owns it from then on.
        let segment_start = match store::get_run(&self.registry, &ctx, run.id).await {
            Ok(run) => run.last_sequence,
            Err(e) => {
                tracing::warn!(run_id = %run.id, "agent.run could not read the segment start: {e}");
                return self.infrastructure_error(scope, Some(&run), kind).await;
            }
        };

        // A return is prepared by the operator's code, under the workspace's
        // policy; the model only explains one that was.
        let explain = match kind {
            TriggerKind::TaxReturnPrep => match self
                .prepare(scope, &ctx, &person_ctx, automation_id, &run)
                .await
            {
                Ok(explain) => explain,
                Err(why) => {
                    tracing::warn!(run_id = %run.id, "agent.run could not prepare a return: {why}");
                    false
                }
            },
            _ => true,
        };
        // A missing provider stops the run inside `execute`: its effective
        // provider is recorded (`none`) and it fails `model_not_configured`.
        if explain {
            self.runner.execute(&ctx, run.id).await;
        }

        // A segment ends parked or finished. Anything else would be a run
        // stranded `running` with no job left to resume it: end it visibly,
        // unless a person resumed it meanwhile (the fenced failure leaves that
        // run to its continuation job).
        let mut settled = self.settled(&ctx, run.id).await;
        if settled.0 == RunStatus::Running.as_str() || settled.0 == RunStatus::Queued.as_str() {
            let _ = self
                .runner
                .fail_stranded_run(
                    &ctx,
                    run.id,
                    segment_start,
                    error_code::INTERNAL,
                    "the run stopped without finishing or waiting for approval",
                )
                .await;
            settled = self.settled(&ctx, run.id).await;
        }
        segment_outcome(run.id, &settled.0, settled.1.as_deref())
    }

    /// The return operator's day: raise the reminders, queue a run for each
    /// return to prepare. Doing either again changes nothing, so a retried or
    /// reclaimed job is safe.
    async fn plan_returns(
        &self,
        scope: &Scope,
        person: &ResolvedExecutionContext,
        automation_id: Uuid,
    ) -> Result<Value, SweepError> {
        let today = today_ist();
        let plan = operator::precheck(&self.registry, person, automation_id, today).await?;
        let (reminders, returns) = (plan.reminders.len(), plan.submit.len());
        for item in plan.reminders {
            sweep::queue_for_review(&self.registry, &scope.worker, item).await?;
        }
        operator::submit(&self.registry, &scope.worker, automation_id, plan.submit).await?;
        if reminders == 0 && returns == 0 {
            return Ok(sweep::nothing_due_result(today));
        }
        Ok(json!({
            "date": today.to_string(),
            "reminders": reminders,
            "returns": returns,
        }))
    }

    /// Have the return of a run prepared, and raise its work item. Whether there
    /// is something for a model to explain: a version was made, by this segment
    /// or by a person's approval before it. A run that has none waits for that
    /// person, or is finished here with the reason.
    async fn prepare(
        &self,
        scope: &Scope,
        ctx: &TenantContext,
        person: &ResolvedExecutionContext,
        automation_id: Uuid,
        run: &Run,
    ) -> Result<bool, String> {
        let of = run.trigger_subject.as_ref().and_then(ReturnSubject::parse);
        let of = of.ok_or("the run names no return")?;
        let refused = if run.status == RunStatus::Queued {
            let write_ctx = TenantContext {
                scopes: dispatch::own_write_scopes(TriggerKind::TaxReturnPrep)
                    .iter()
                    .map(|s| (*s).to_string())
                    .collect(),
                ..ctx.clone()
            };
            let version = operator::latest_version(&self.registry, person, &of)
                .await
                .map_err(|e| e.to_string())?;
            let made = self
                .runner
                .own_write(
                    ctx,
                    &write_ctx,
                    run.id,
                    operator::PREPARE_TOOL,
                    of.arguments(automation_id, version),
                )
                .await
                .map_err(|e| e.to_string())?;
            match made {
                OwnWrite::Done => None,
                OwnWrite::Held | OwnWrite::Lost => return Ok(false),
                OwnWrite::Refused(why) => Some(format!("The return was not prepared: {why}.")),
            }
        } else {
            let decided =
                store::list_proposals_for_conversation(&self.registry, ctx, run.conversation_id)
                    .await
                    .map_err(|e| e.to_string())?;
            let executed = ProposalStatus::Executed.as_str();
            let made = decided
                .iter()
                .any(|p| p.run_id == run.id && p.status == executed);
            (!made).then(|| "The return was not prepared.".to_string())
        };
        if let Some(why) = refused {
            self.runner
                .finish_with_text(ctx, run.id, &why)
                .await
                .map_err(|e| e.to_string())?;
            return Ok(false);
        }
        let item = operator::ready_item(
            &self.registry,
            person,
            automation_id,
            &of,
            run.conversation_id,
        )
        .await
        .map_err(|e| e.to_string())?;
        let Some(item) = item else {
            self.runner
                .finish_with_text(ctx, run.id, "The return was prepared again since.")
                .await
                .map_err(|e| e.to_string())?;
            return Ok(false);
        };
        sweep::queue_for_review(&self.registry, &scope.worker, item)
            .await
            .map_err(|e| e.to_string())?;
        Ok(true)
    }

    /// Raise the sweep's review item. `None` means it exists. A failure retries
    /// the job; when the retries are spent the run that has no item to go with
    /// it is ended visibly rather than left `queued` with no job to start it.
    #[allow(clippy::too_many_arguments)]
    async fn queue_sweep_item(
        &self,
        scope: &Scope,
        job: &JobRow,
        run: &Run,
        kind: TriggerKind,
        automation_id: Uuid,
        date: chrono::NaiveDate,
        found: &Exceptions,
    ) -> Option<JobOutcome> {
        let item = sweep::work_item(automation_id, date, found, run.conversation_id);
        let Err(e) = sweep::queue_for_review(&self.registry, &scope.worker, item).await else {
            return None;
        };
        tracing::warn!(run_id = %run.id, "agent.run could not raise the sweep item: {e}");
        if job.attempts + 1 >= job.max_attempts && run.status == RunStatus::Queued {
            let ctx = scope.owner_ctx(run.proposed_by_user_id, kind);
            let _ = self
                .runner
                .fail_run(
                    &ctx,
                    run.id,
                    error_code::INTERNAL,
                    "the daily review item could not be created",
                )
                .await;
        }
        Some(JobOutcome::Fail(retryable("sweep_item")))
    }

    /// The person the trigger acts as is no longer allowed to: end the run with
    /// a reason (making one first when this is the first job), before any model
    /// turn or tool.
    #[allow(clippy::too_many_arguments)]
    async fn unauthorized(
        &self,
        scope: &Scope,
        job: &JobRow,
        existing: Option<Run>,
        first: Option<Value>,
        automation_id: Uuid,
        kind: TriggerKind,
        person: Uuid,
        entry: &Inflight,
    ) -> JobOutcome {
        let run = match existing {
            Some(run) => run,
            None => {
                let Some(subject) = first else {
                    return JobOutcome::Fail(permanent(vocab::FORBIDDEN, "run_not_found"));
                };
                match self
                    .create_run(scope, job, automation_id, kind, subject, person)
                    .await
                {
                    Ok(run) => run,
                    Err(outcome) => return outcome,
                }
            }
        };
        *lock(&entry.run) = Some(RunRef {
            run_id: run.id,
            owner: run.proposed_by_user_id,
            kind,
        });
        let ctx = scope.owner_ctx(run.proposed_by_user_id, kind);
        if let Err(e) = self
            .runner
            .fail_run(
                &ctx,
                run.id,
                error_code::TRIGGER_OWNER_UNAUTHORIZED,
                "the person this trigger acts as can no longer act in this workspace",
            )
            .await
        {
            tracing::warn!(run_id = %run.id, "agent.run could not end an unauthorised run: {e}");
            return JobOutcome::Fail(retryable("fail_run"));
        }
        JobOutcome::Complete(json!({
            "run_id": run.id,
            "status": RunStatus::Failed.as_str(),
            "reason": error_code::TRIGGER_OWNER_UNAUTHORIZED,
        }))
    }

    /// The run's current status as text; `unknown` if it cannot be read (the
    /// run row, not this answer, is the authority).
    async fn status_of(&self, ctx: &TenantContext, run_id: Uuid) -> String {
        match store::get_run(&self.registry, ctx, run_id).await {
            Ok(run) => run.status.as_str().to_string(),
            Err(_) => "unknown".to_string(),
        }
    }

    /// The run's status as text and its error code, if it has one; `unknown`
    /// and no code if it cannot be read.
    async fn settled(&self, ctx: &TenantContext, run_id: Uuid) -> (String, Option<String>) {
        match store::get_run(&self.registry, ctx, run_id).await {
            Ok(run) => {
                let code = run
                    .error
                    .as_ref()
                    .and_then(|e| e["code"].as_str())
                    .map(str::to_string);
                (run.status.as_str().to_string(), code)
            }
            Err(_) => ("unknown".to_string(), None),
        }
    }

    // -----------------------------------------------------------------------
    // Shutdown
    // -----------------------------------------------------------------------

    async fn drain(self: &Arc<Self>, grace: Duration) {
        self.draining.store(true, Ordering::SeqCst);
        let mut tasks = std::mem::take(&mut *lock(&self.tasks));
        let finished_in_time =
            tokio::time::timeout(grace, async { while tasks.join_next().await.is_some() {} })
                .await
                .is_ok();
        if finished_in_time {
            return;
        }
        // Past the grace: what is still unfinished is ended below, holding the
        // leases it still has. Snapshot before aborting, check after: a task
        // that finalised in between must not be touched.
        let pending: Vec<(Uuid, Arc<Inflight>)> = lock(&self.inflight)
            .iter()
            .map(|(job_id, entry)| (*job_id, entry.clone()))
            .collect();
        tasks.abort_all();
        while tasks.join_next().await.is_some() {}
        for (job_id, entry) in pending {
            if !entry.finished.load(Ordering::SeqCst) {
                self.interrupt_task(job_id, &entry).await;
            }
        }
    }

    /// End one aborted task's work: a run still `queued` or `running` fails as
    /// `interrupted` (never replayed), a run already parked or finished is left
    /// as it is, and the job is finalised under its lease; a job that never made
    /// a run goes back to the queue for another worker.
    async fn interrupt_task(&self, job_id: Uuid, entry: &Inflight) {
        let run = *lock(&entry.run);
        let outcome = match run {
            Some(RunRef {
                run_id,
                owner,
                kind,
            }) => {
                let ctx = TenantContext {
                    user_id: owner.to_string(),
                    scopes: dispatch::kind_scopes(kind)
                        .iter()
                        .map(|s| (*s).to_string())
                        .collect(),
                    ..entry.lane.clone()
                };
                let before = self.status_of(&ctx, run_id).await;
                if before == RunStatus::Running.as_str() || before == RunStatus::Queued.as_str() {
                    let _ = self
                        .runner
                        .fail_run(
                            &ctx,
                            run_id,
                            error_code::INTERRUPTED,
                            "the worker stopped before this run finished",
                        )
                        .await;
                }
                let status = self.status_of(&ctx, run_id).await;
                JobOutcome::Complete(json!({
                    "run_id": run_id,
                    "status": status,
                    "reason": error_code::INTERRUPTED,
                }))
            }
            None => JobOutcome::Fail(retryable("worker_shutdown")),
        };
        self.finalize(&entry.target, job_id, &entry.lease, outcome)
            .await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn arb_status() -> impl Strategy<Value = Option<RunStatus>> {
        prop_oneof![
            Just(None),
            Just(Some(RunStatus::Queued)),
            Just(Some(RunStatus::Running)),
            Just(Some(RunStatus::AwaitingApproval)),
            Just(Some(RunStatus::Executing)),
            Just(Some(RunStatus::Completed)),
            Just(Some(RunStatus::Failed)),
            Just(Some(RunStatus::Cancelled)),
        ]
    }

    // Property 4.4d: whatever the run's state, the job's fencing token, the
    // trigger's standing and the person, a claim executes only a run that is
    // not yet started or is running on its first claim, whose trigger is still
    // on and whose person still owns it; it never touches a finished or parked
    // run; and a run found `running` on a reclaim always ends as interrupted.
    // Validates: Requirements 4.4
    proptest! {
        #![proptest_config(ProptestConfig { cases: 512, failure_persistence: None, ..ProptestConfig::default() })]

        #[test]
        fn a_claim_executes_only_an_authorised_live_run_and_never_replays_a_turn(
            fencing in 1i64..6,
            run in arb_status(),
            trigger_runnable in any::<bool>(),
            owner_matches in any::<bool>(),
        ) {
            let action = on_claim(ClaimFacts { fencing, run, trigger_runnable, owner_matches });
            let finished = matches!(run, Some(s) if s.is_terminal());
            let parked = matches!(run, Some(RunStatus::AwaitingApproval | RunStatus::Executing));
            let reclaimed_running = fencing > 1 && run == Some(RunStatus::Running);

            if action == ClaimAction::Execute {
                prop_assert!(!finished && !parked && !reclaimed_running);
                prop_assert!(trigger_runnable);
                prop_assert!(owner_matches);
                prop_assert!(matches!(run, None | Some(RunStatus::Queued | RunStatus::Running)));
            }
            if reclaimed_running {
                prop_assert_eq!(action, ClaimAction::FailInterrupted);
            }
            if action == ClaimAction::FailInterrupted {
                prop_assert!(reclaimed_running);
            }
            if finished || parked {
                prop_assert_eq!(action, ClaimAction::CompleteNoop);
            }
            if action == ClaimAction::Cancel {
                prop_assert!(!trigger_runnable || !owner_matches);
                prop_assert!(matches!(run, None | Some(RunStatus::Queued | RunStatus::Running)));
            }
            // Authorised and live: it executes (the only other exits are the
            // reclaim, a finished run and a parked run, handled above).
            if trigger_runnable && owner_matches && !finished && !parked && !reclaimed_running {
                prop_assert_eq!(action, ClaimAction::Execute);
            }
        }
    }

    #[test]
    fn a_first_job_input_names_its_automation_and_pins_the_rest() {
        let automation = Uuid::new_v4();
        let input = json!({
            "automation_id": automation,
            "kind": "DOCUMENT_REGISTERED",
            "evidence_id": "e1",
            "extraction_run_id": "x1",
        });
        assert_eq!(
            parse_input(&input),
            Ok(JobInput::First {
                automation_id: automation,
                kind: TriggerKind::DocumentRegistered,
                subject: json!({"evidence_id": "e1", "extraction_run_id": "x1"}),
            })
        );
        let daily =
            json!({"automation_id": automation, "kind": "DAILY_SWEEP", "date": "2026-11-19"});
        assert_eq!(
            parse_input(&daily),
            Ok(JobInput::First {
                automation_id: automation,
                kind: TriggerKind::DailySweep,
                subject: json!({"date": "2026-11-19"}),
            })
        );
    }

    #[test]
    fn a_continuation_input_is_exactly_the_run_id() {
        let run_id = Uuid::new_v4();
        assert_eq!(
            parse_input(&dispatch::continuation_input(run_id)),
            Ok(JobInput::Continuation { run_id })
        );
        // Anything beside the run id is refused, so a continuation can never
        // carry a claim about who or what it is for.
        assert_eq!(
            parse_input(&json!({"run_id": run_id, "automation_id": Uuid::new_v4()})),
            Err("continuation_input_not_exact")
        );
        assert_eq!(
            parse_input(&json!({"run_id": "nope"})),
            Err("run_id_invalid")
        );
    }

    #[test]
    fn malformed_inputs_are_refused_by_name() {
        assert_eq!(parse_input(&json!("x")), Err("input_not_object"));
        assert_eq!(parse_input(&json!({})), Err("automation_id_invalid"));
        assert_eq!(
            parse_input(&json!({"automation_id": "x", "kind": "DAILY_SWEEP"})),
            Err("automation_id_invalid")
        );
        assert_eq!(
            parse_input(&json!({"automation_id": Uuid::new_v4(), "kind": "NOPE"})),
            Err("kind_invalid")
        );
        assert_eq!(
            parse_input(&json!({"automation_id": Uuid::new_v4()})),
            Err("kind_invalid")
        );
    }

    fn settings(process: usize, tenant: usize) -> AgentRunSettings {
        AgentRunSettings {
            concurrency: process,
            tenant_concurrency: tenant,
            drain_secs: 0,
        }
    }

    #[test]
    fn one_tenant_cannot_take_more_than_its_share_of_the_process() {
        let capacity = Capacity::new(&settings(2, 1));
        let (a, b) = (Uuid::new_v4(), Uuid::new_v4());
        let first = capacity.take(a, 8);
        assert_eq!(first.len(), 1, "tenant limit one");
        assert!(capacity.take(a, 8).is_empty(), "tenant a is full");
        let second = capacity.take(b, 8);
        assert_eq!(second.len(), 1, "another tenant still has its slot");
        let third = capacity.take(Uuid::new_v4(), 8);
        assert!(third.is_empty(), "the process limit of two is spent");
        drop(first);
        assert_eq!(capacity.take(a, 8).len(), 1, "a finished run frees both");
    }

    #[test]
    fn the_claim_budget_is_the_smaller_of_what_was_asked_and_what_is_free() {
        let capacity = Capacity::new(&settings(4, 3));
        let tenant = Uuid::new_v4();
        let asked = capacity.take(tenant, 2);
        assert_eq!(asked.len(), 2, "asked for two");
        let rest = capacity.take(tenant, 8);
        assert_eq!(rest.len(), 1, "one workspace slot left");
        let other = capacity.take(Uuid::new_v4(), 8);
        assert_eq!(other.len(), 1, "one process slot left");
        assert!(capacity.take(tenant, 0).is_empty());
    }

    #[test]
    fn only_a_pool_routed_workspace_has_a_schema_to_run_against() {
        assert_eq!(
            pool_schema(&ResolvedRoute::PoolSchema("t_abc".into())),
            Some("t_abc")
        );
        assert_eq!(
            pool_schema(&ResolvedRoute::SiloDsn("postgres://x".into())),
            None
        );
    }

    #[test]
    fn a_run_with_no_usable_provider_finishes_its_job_once_with_the_reason() {
        use crate::copilot::conversations::runner::resolve_failure;
        use crate::copilot::lm::ResolveFailure;
        let run_id = Uuid::new_v4();
        for failure in [
            ResolveFailure::NoSettings,
            ResolveFailure::ModelNotOffered,
            ResolveFailure::BuildFailed,
        ] {
            for local in [None, Some("1")] {
                let (code, _detail) =
                    resolve_failure(Some(failure), local).expect("a failure stops the run");
                match segment_outcome(run_id, RunStatus::Failed.as_str(), Some(code)) {
                    JobOutcome::Complete(result) => assert_eq!(
                        result,
                        json!({
                            "run_id": run_id,
                            "status": "failed",
                            "reason": error_code::MODEL_NOT_CONFIGURED,
                        }),
                        "{failure:?} {local:?}"
                    ),
                    JobOutcome::Fail(failure) => {
                        panic!("a no-provider stop must not fail the job: {failure:?}")
                    }
                }
            }
        }
    }

    #[test]
    fn only_a_failed_run_puts_its_code_in_the_job_result() {
        let run_id = Uuid::new_v4();
        for status in [
            RunStatus::Completed,
            RunStatus::AwaitingApproval,
            RunStatus::Cancelled,
        ] {
            let JobOutcome::Complete(result) =
                segment_outcome(run_id, status.as_str(), Some("model_not_configured"))
            else {
                panic!("{status:?} must finish the job");
            };
            assert_eq!(result, result_of(run_id, status.as_str()), "{status:?}");
        }
        let JobOutcome::Complete(result) =
            segment_outcome(run_id, RunStatus::Failed.as_str(), None)
        else {
            panic!("a failed run finishes its job");
        };
        assert_eq!(result, result_of(run_id, "failed"));
    }

    #[test]
    fn every_trigger_has_exactly_one_run_kind() {
        for trigger in Trigger::ALL {
            assert_eq!(trigger_kind_of(trigger).as_str(), trigger.as_str());
        }
    }
}
