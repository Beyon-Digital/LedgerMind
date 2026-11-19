//! HC05 — the supervised finance worker host (HANDOFF §6 HC05).
//!
//! One `WorkerHost` is the canonical driver for a worker fleet member:
//! it enumerates the tenants the service principal can act for, then per
//! tenant and per pass runs — in bounded, fenced transactions — the
//! registered job handlers, the outbox drains, the inbox dispatch, the
//! effect reconciliation claim set, the due-schedule sweeps, and the
//! lane drivers — then writes a durable `worker_heartbeats` row on the
//! tenant's own data plane. Everything is derived from the same claim /
//! lease / fencing machinery the queues already implement (P08); the
//! host only owns *scheduling, authority, and lifecycle*.
//!
//! Properties the type system enforces here:
//!
//! - **fresh authority per row** — `run_jobs_dispatch_once` /
//!   `process_inbox_dispatch_once` re-resolve `resolve_worker` per
//!   claimed row, so every job executes under its own freshly-checked
//!   principal/entity/membership (never an ambient ctx).
//! - **allowlisted claims** — `claim_for_handlers` /
//!   `claim_for_connectors` mean the host never steals rows owned by
//!   self-driving lanes or unregistered providers; what it cannot
//!   execute it never claims.
//! - **per-tenant bounds** — each queue's `ClaimSpec::max_inflight` caps
//!   live leases; tenants are visited round-robin so one noisy tenant
//!   cannot starve the rest.
//! - **graceful shutdown** — `ShutdownToken` is checked between tenants
//!   and between rows; an in-flight row finishes, the rest of the batch
//!   keeps its committed leases for the successor (the lease IS the
//!   durable checkpoint).
//! - **readiness** — `probe`/`readiness` require a recent RUNNING
//!   heartbeat at the expected [`WORKER_SCHEMA_EPOCH`] written through
//!   the tenant route itself; HTTP health alone is not finance
//!   readiness.

use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use sea_orm::{ConnectionTrait, DatabaseTransaction};
use tokio::sync::{Mutex, Notify, RwLock};
use uuid::Uuid;

use super::error::JobsError;
use super::rowutil::{opt_str, req_str, stmt};
use super::types::{ClaimSpec, RunReport};
use super::worker::{
    drain_outbox_once, drive_effects_scoped_once, process_inbox_dispatch_once,
    run_jobs_dispatch_once, DispatchScope, EffectDispatcher, InboxBook, JobBook, OutboxAdapter,
};
use crate::db::routing;
use crate::db::DbRegistry;
use crate::finance::authorization::{
    open_routing_target, resolve_worker, RequestSelection, ResolvedExecutionContext,
};
use crate::finance::identity;

/// Bump when the jobs substrate's claimed contract changes
/// (queue/outbox/inbox/effects row shape, `worker_heartbeats` columns, or
/// the finalize/fencing protocol). Readiness reports `epoch_mismatch`
/// when a fleet member's stamped epoch differs — a fleet at mixed epochs
/// is not ready.
pub const WORKER_SCHEMA_EPOCH: i32 = 1;

const BEAT_RUNNING: &str = "RUNNING";
const BEAT_DRAINING: &str = "DRAINING";
const BEAT_STOPPED: &str = "STOPPED";

// ---------------------------------------------------------------------------
// Configuration
// ---------------------------------------------------------------------------

/// Host tunables — see `config::WorkerSettings` for the env surface.
#[derive(Debug, Clone)]
pub struct HostConfig {
    /// Lease owner string (e.g. `core-worker-<pid>`). Diagnostic only —
    /// fencing, not owner equality, protects a claim.
    pub worker_id: String,
    /// The service principal every row executes under.
    pub principal: Uuid,
    /// Idle sleep between passes when a pass found no work.
    pub poll_ms: u64,
    /// Claim bounds applied to every queue pass.
    pub claim: ClaimSpec,
    /// Minimum heartbeat cadence per tenant (also written on state
    /// transitions regardless of cadence).
    pub heartbeat_ms: u64,
    /// How often to re-enumerate the principal's tenants.
    pub tenant_refresh_ms: u64,
    /// Optional tenant allowlist (`FINANCE_WORKER_TENANTS`).
    pub tenant_allowlist: Option<Vec<Uuid>>,
    /// The schema epoch this worker stamps + requires.
    pub schema_epoch: i32,
}

impl HostConfig {
    /// Bounds validation — same limits the queues enforce (`check_claim`
    /// is module-private, so the checks are restated at config time).
    pub fn validate(&self) -> Result<(), JobsError> {
        if self.worker_id.is_empty() || self.worker_id.chars().count() > super::types::MAX_OWNER_LEN
        {
            return Err(JobsError::forbidden("worker_id_bound"));
        }
        let c = &self.claim;
        if c.limit < 1
            || c.limit > super::types::MAX_CLAIM_BATCH
            || c.max_inflight < 1
            || c.max_inflight > super::types::MAX_CLAIM_BATCH * 8
            || c.lease_ms > super::types::MAX_LEASE_MS
        {
            return Err(JobsError::forbidden("claim_spec_bound"));
        }
        if self.poll_ms == 0 || self.heartbeat_ms == 0 {
            return Err(JobsError::forbidden("timing_bound"));
        }
        Ok(())
    }

    fn spec(&self) -> ClaimSpec {
        ClaimSpec {
            worker: self.worker_id.clone(),
            ..self.claim.clone()
        }
    }
}

// ---------------------------------------------------------------------------
// Tenant discovery — the principal's ACTIVE memberships are the fleet map
// ---------------------------------------------------------------------------

/// One entity the worker principal may act for (ACTIVE membership + ACTIVE
/// entity, re-checked by `resolve_worker` per use).
#[derive(Debug, Clone, Copy)]
pub struct EntityScope {
    pub tenant_id: Uuid,
    pub entity_id: Uuid,
}

/// One tenant with all the entities the principal serves there.
#[derive(Debug, Clone)]
pub struct TenantScope {
    pub tenant_id: Uuid,
    /// First entity — mints the representative ctx used for tenant-level
    /// queues (route is tenant-wide, so any served entity's ctx reaches
    /// the same plane).
    pub entities: Vec<Uuid>,
}

/// Enumerate `(tenant, entity)` pairs the principal may serve —
/// `identity::entities_for_principal` already filters to ACTIVE
/// membership + ACTIVE entity; grouped and sorted for deterministic
/// round-robin scheduling.
pub async fn discover_scopes(
    registry: &DbRegistry,
    principal: Uuid,
) -> Result<Vec<EntityScope>, JobsError> {
    let entities = identity::entities_for_principal(registry, principal)
        .await
        .map_err(|e| JobsError::dependency(format!("scope_discovery:{e}")))?;
    let mut scopes: Vec<EntityScope> = entities
        .iter()
        .map(|e| EntityScope {
            tenant_id: e.tenant_id,
            entity_id: e.entity_id,
        })
        .collect();
    scopes.sort_by_key(|s| (s.tenant_id, s.entity_id));
    Ok(scopes)
}

/// Group entity scopes into tenants, honoring the optional allowlist —
/// sorted for deterministic scheduling.
pub fn tenant_scopes(scopes: &[EntityScope], allowlist: &Option<Vec<Uuid>>) -> Vec<TenantScope> {
    let mut by_tenant: BTreeMap<Uuid, Vec<Uuid>> = BTreeMap::new();
    for s in scopes {
        if let Some(allow) = allowlist {
            if !allow.contains(&s.tenant_id) {
                continue;
            }
        }
        by_tenant.entry(s.tenant_id).or_default().push(s.entity_id);
    }
    by_tenant
        .into_iter()
        .map(|(tenant_id, entities)| TenantScope {
            tenant_id,
            entities,
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Per-entity lanes — sweeps and self-driving drains that need an entity ctx
// ---------------------------------------------------------------------------

/// What one lane's pass produced (aggregated — the lane maps its own
/// domain results).
#[derive(Debug, Clone, Default)]
pub struct LaneReport {
    /// Rows/units the lane touched this pass.
    pub processed: usize,
    /// Rows that finished terminally (completed/delivered).
    pub completed: usize,
    /// Rows parked into dead-letters.
    pub dead_lettered: usize,
    /// Rows that failed without a durable park.
    pub failed: usize,
    /// Optional diagnostic (e.g. `swept:3`).
    pub detail: Option<String>,
}

/// A lane that runs once per *entity* per pass under the entity's own
/// freshly-resolved ctx: due-schedule sweeps (`agent_automations`
/// dispatch), self-claiming drains (`banking.import.process`,
/// `migration.backfill.batch`), and command-level scans
/// (`revenue.schedule.scan`, `projects.recurring.scan`). Implementations
/// live beside the binary/test that registers them — `jobs` stays
/// lane-agnostic.
pub trait PerEntityLane: Send + Sync {
    /// Stable name for reports (`banking.import`, `automations.due`…).
    fn name(&self) -> &'static str;
    /// One pass over this lane for `ctx.entity_id`. `stop` is the host's
    /// shutdown flag — lanes that loop internally must check it between
    /// rows the same way the host does.
    fn drive<'a>(
        &'a self,
        registry: &'a DbRegistry,
        ctx: &'a ResolvedExecutionContext,
        spec: &'a ClaimSpec,
        stop: &'a AtomicBool,
    ) -> Pin<Box<dyn Future<Output = Result<LaneReport, JobsError>> + Send + 'a>>;

    /// Let work this lane started in the background finish before the process
    /// exits, for at most `grace`; work still unfinished then must be ended
    /// visibly, and its job finalised, before this returns. Most lanes finish
    /// what they claim inside `drive` and have nothing to drain.
    fn drain<'a>(&'a self, _grace: Duration) -> Pin<Box<dyn Future<Output = ()> + Send + 'a>> {
        Box::pin(async {})
    }
}

// ---------------------------------------------------------------------------
// Pass sources — external intake that runs once per pass, before the tenants
// ---------------------------------------------------------------------------

/// External intake the worker pulls once per pass, before any tenant is
/// driven, so work it queues (an extraction job, say) runs in the same pass.
/// A source sees every served tenant at once because what it pulls (one
/// shared mailbox) is only routed to a tenant after it has been read. It acts
/// as the worker principal and must resolve each entity's own authority
/// before it writes there. Email-in (`evidence::inbound_email`) is the one
/// source today.
pub trait PassSource: Send + Sync {
    /// Stable name for reports.
    fn name(&self) -> &'static str;
    /// One pull. `tenants` are the served tenants (allowlist applied);
    /// `stop` is the host's shutdown flag, checked between items.
    fn pull<'a>(
        &'a self,
        registry: &'a DbRegistry,
        principal: Uuid,
        tenants: &'a [TenantScope],
        stop: &'a AtomicBool,
    ) -> Pin<Box<dyn Future<Output = Result<LaneReport, JobsError>> + Send + 'a>>;
}

// ---------------------------------------------------------------------------
// Heartbeats + readiness — durable, tenant-plane liveness
// ---------------------------------------------------------------------------

/// One heartbeat write.
#[derive(Debug, Clone)]
pub struct WorkerBeat {
    pub worker_id: String,
    pub tenant_id: Uuid,
    pub epoch: i32,
    /// `RUNNING` | `DRAINING` | `STOPPED`.
    pub state: &'static str,
    /// Free-form diagnostics (per-queue counters, last error) — bounded.
    pub diag: serde_json::Value,
}

/// A heartbeat row as read back.
#[derive(Debug, Clone)]
pub struct BeatRow {
    pub worker_id: String,
    pub epoch: i32,
    pub state: String,
    pub pass_count: i64,
    /// Milliseconds since the beat was written (server clock).
    pub age_ms: i64,
}

/// `worker_heartbeats` upsert — one row per (worker, tenant), `pass_count`
/// advancing on every write. Runs in its own short tenant tx; a fleet
/// member that can no longer reach the plane simply stops writing — the
/// stale beat IS the failure signal.
pub async fn record_beat(tx: &DatabaseTransaction, beat: &WorkerBeat) -> Result<(), JobsError> {
    let diag = beat.diag.to_string();
    tx.execute(stmt(
        "INSERT INTO worker_heartbeats \
         (worker_id, tenant_id, substrate_epoch, state, started_at, last_beat_at, pass_count, diag) \
         VALUES ($1, $2::uuid, $3, $4, NOW(), NOW(), 0, $5::jsonb) \
         ON CONFLICT (worker_id, tenant_id) DO UPDATE SET \
           substrate_epoch = $3, state = $4, last_beat_at = NOW(), \
           pass_count = worker_heartbeats.pass_count + 1, diag = $5::jsonb",
        vec![
            beat.worker_id.clone().into(),
            beat.tenant_id.to_string().into(),
            beat.epoch.into(),
            beat.state.into(),
            diag.into(),
        ],
    ))
    .await
    .map_err(JobsError::storage)?;
    Ok(())
}

/// Does this tenant's schema carry the substrate tables the worker
/// needs? Readiness is `schema_ok && recent RUNNING beat @ expected epoch`.
#[derive(Debug, Clone)]
pub struct SchemaProbe {
    pub jobs_table: bool,
    pub heartbeats_table: bool,
    pub ok: bool,
}

pub async fn probe_schema(tx: &DatabaseTransaction) -> Result<SchemaProbe, JobsError> {
    let row = tx
        .query_one(stmt(
            "SELECT (to_regclass('jobs') IS NOT NULL)::text AS jobs_ok, \
                    (to_regclass('worker_heartbeats') IS NOT NULL)::text AS beats_ok",
            vec![],
        ))
        .await
        .map_err(JobsError::storage)?
        .ok_or_else(|| JobsError::dependency("schema_probe"))?;
    let jobs = opt_str(&row, "jobs_ok")?.as_deref() == Some("true");
    let beats = opt_str(&row, "beats_ok")?.as_deref() == Some("true");
    Ok(SchemaProbe {
        jobs_table: jobs,
        heartbeats_table: beats,
        ok: jobs && beats,
    })
}

/// The readiness verdict for one tenant plane.
#[derive(Debug, Clone)]
pub struct Readiness {
    pub ready: bool,
    /// `ok` | `no_beats` | `stale_beats` | `not_running` |
    /// `epoch_mismatch` | `schema_incomplete`.
    pub reason: &'static str,
    pub schema: SchemaProbe,
    pub beats: Vec<BeatRow>,
}

/// Read the tenant's heartbeat table: ready iff the schema probe passes
/// AND some worker beat is RUNNING, within `max_age_ms`, at
/// `expected_epoch`. Evaluated inside the caller's tenant tx — the probe
/// travels the same route the claims do.
pub async fn readiness(
    tx: &DatabaseTransaction,
    expected_epoch: i32,
    max_age_ms: u64,
) -> Result<Readiness, JobsError> {
    let schema = probe_schema(tx).await?;
    if !schema.ok {
        return Ok(Readiness {
            ready: false,
            reason: "schema_incomplete",
            schema,
            beats: vec![],
        });
    }
    let rows = tx
        .query_all(stmt(
            "SELECT worker_id, substrate_epoch::text AS substrate_epoch, state, \
                    pass_count::text AS pass_count, \
                    (EXTRACT(EPOCH FROM (NOW() - last_beat_at)) * 1000)::bigint::text AS age_ms \
             FROM worker_heartbeats ORDER BY last_beat_at DESC",
            vec![],
        ))
        .await
        .map_err(JobsError::storage)?;
    let mut beats = Vec::with_capacity(rows.len());
    for r in &rows {
        beats.push(BeatRow {
            worker_id: req_str(r, "worker_id")?,
            epoch: req_str(r, "substrate_epoch")?
                .parse()
                .map_err(|_| JobsError::dependency("beat_epoch_decode"))?,
            state: req_str(r, "state")?,
            pass_count: req_str(r, "pass_count")?
                .parse()
                .map_err(|_| JobsError::dependency("beat_pass_decode"))?,
            age_ms: req_str(r, "age_ms")?
                .parse()
                .map_err(|_| JobsError::dependency("beat_age_decode"))?,
        });
    }
    let max_age_ms = max_age_ms as i64;
    let fresh: Vec<&BeatRow> = beats.iter().filter(|b| b.age_ms <= max_age_ms).collect();
    if beats.is_empty() {
        return Ok(Readiness {
            ready: false,
            reason: "no_beats",
            schema,
            beats,
        });
    }
    if fresh.is_empty() {
        return Ok(Readiness {
            ready: false,
            reason: "stale_beats",
            schema,
            beats,
        });
    }
    if !fresh.iter().any(|b| b.state == BEAT_RUNNING) {
        return Ok(Readiness {
            ready: false,
            reason: "not_running",
            schema,
            beats,
        });
    }
    if !fresh
        .iter()
        .any(|b| b.state == BEAT_RUNNING && b.epoch == expected_epoch)
    {
        return Ok(Readiness {
            ready: false,
            reason: "epoch_mismatch",
            schema,
            beats,
        });
    }
    Ok(Readiness {
        ready: true,
        reason: "ok",
        schema,
        beats,
    })
}

// ---------------------------------------------------------------------------
// Reports
// ---------------------------------------------------------------------------

/// What one tenant pass produced — the unit `run_pass` returns per tenant.
#[derive(Debug, Clone, Default)]
pub struct TenantPass {
    pub tenant_id: Uuid,
    /// Served-entity count this pass.
    pub entities: usize,
    /// The entities actually visited (for STOPPED beats on shutdown).
    pub entities_seen: Vec<Uuid>,
    /// Entities whose ctx failed to resolve this pass.
    pub entities_failed: usize,
    pub jobs: RunReport,
    pub inbox: RunReport,
    /// channel → drain report.
    pub outbox: Vec<(String, RunReport)>,
    pub effects: RunReport,
    pub lanes: Vec<(String, LaneReport)>,
    /// Per-entity lane failures: `(entity, lane, error)`.
    pub lane_errors: Vec<String>,
    /// Set when the tenant could not be driven at all this pass
    /// (ctx unroutable) — the reason string is the diagnostic.
    pub skipped: Option<String>,
}

/// One full pass across every served tenant.
#[derive(Debug, Clone, Default)]
pub struct HostPass {
    pub tenants: Vec<TenantPass>,
    /// What each pass source pulled, by source name.
    pub sources: Vec<(String, LaneReport)>,
    /// Pass sources that failed this pass: `source:code:reason`.
    pub source_errors: Vec<String>,
}

impl HostPass {
    /// Anything claimed/done this pass — the loop uses it to skip the
    /// idle sleep after a busy pass.
    pub fn did_work(&self) -> bool {
        self.tenants.iter().any(|t| {
            t.jobs.claimed > 0
                || t.inbox.claimed > 0
                || t.effects.claimed > 0
                || t.outbox.iter().any(|(_, r)| r.claimed > 0)
                || t.lanes.iter().any(|(_, r)| r.processed > 0)
        }) || self.sources.iter().any(|(_, r)| r.processed > 0)
    }
}

/// Live host status snapshot (`WorkerHandle::status`).
#[derive(Debug, Clone, Default)]
pub struct HostStatus {
    /// `running` | `draining` | `stopped`.
    pub state: String,
    pub passes: u64,
    /// Per-tenant totals (indexed by tenant_id string in `tenants`).
    pub tenants: Vec<TenantTotals>,
    /// Last pass-level error, if any.
    pub last_error: Option<String>,
}

#[derive(Debug, Clone)]
pub struct TenantTotals {
    pub tenant_id: Uuid,
    pub pass_count: u64,
    pub entities: usize,
    pub dead_lettered: usize,
    pub lease_lost: usize,
    pub last_error: Option<String>,
    /// `running` | `skipped:<reason>` | `error:<code>`.
    pub state: String,
}

/// Final summary when the loop exits.
#[derive(Debug, Clone)]
pub struct HostSummary {
    pub passes: u64,
    pub tenants_served: usize,
}

// ---------------------------------------------------------------------------
// The host
// ---------------------------------------------------------------------------

/// The composed worker host. Build via [`WorkerHost::builder`], then
/// [`WorkerHost::run_pass`] for a single supervised sweep or
/// [`WorkerHost::spawn`] for the supervised loop.
pub struct WorkerHost {
    registry: Arc<DbRegistry>,
    cfg: HostConfig,
    jobs: JobBook,
    inbox: InboxBook,
    /// `(channel, adapter)` pairs — only registered channels drain.
    outbox: Vec<(String, Arc<dyn OutboxAdapter>)>,
    effects: EffectDispatcher,
    lanes: Vec<Arc<dyn PerEntityLane>>,
    sources: Vec<Arc<dyn PassSource>>,
    stop: Arc<AtomicBool>,
    notify: Arc<Notify>,
    pass_count: Arc<AtomicU64>,
    status: Arc<RwLock<HostStatus>>,
    /// Scope cache — discovery re-runs only when `tenant_refresh_ms`
    /// has elapsed, so membership revocation isn't polled per pass.
    scopes: Mutex<(std::time::Instant, Vec<EntityScope>)>,
    /// tenant → last beat instant (per `heartbeat_ms` cadence; state
    /// transitions always write).
    beats: Mutex<BTreeMap<Uuid, std::time::Instant>>,
}

impl WorkerHost {
    pub fn builder(registry: Arc<DbRegistry>, cfg: HostConfig) -> HostBuilder {
        HostBuilder {
            registry,
            cfg,
            jobs: JobBook::default(),
            inbox: InboxBook::default(),
            outbox: vec![],
            effects: EffectDispatcher::new(),
            lanes: vec![],
            sources: vec![],
        }
    }

    /// Config bounds check — the binary runs it before spawning so a
    /// misconfiguration fails fast at boot rather than on the first pass.
    pub fn validate(&self) -> Result<(), JobsError> {
        self.cfg.validate()
    }

    /// The cooperative shutdown flag — clone it before spawning if the
    /// caller needs to stop the loop.
    pub fn stop_token(&self) -> ShutdownToken {
        ShutdownToken {
            stop: self.stop.clone(),
            notify: self.notify.clone(),
        }
    }

    /// Add a pass source to a host that is already built (the binary adds
    /// email-in on top of the standard composition when it is configured).
    pub fn with_source(mut self, source: Arc<dyn PassSource>) -> Self {
        self.sources.push(source);
        self
    }

    /// Live status for a readiness/status endpoint.
    pub fn status(&self) -> Arc<RwLock<HostStatus>> {
        self.status.clone()
    }

    /// Wait up to `grace` for the background work the lanes started (a lane
    /// claims a triggered agent run and returns; the run goes on without the
    /// pass) and end whatever is still running visibly. The `--once` mode and a
    /// stopping loop call it before the process exits, so no leased job is left
    /// behind by this process.
    pub async fn drain(&self, grace: Duration) {
        for lane in &self.lanes {
            lane.drain(grace).await;
        }
    }

    /// One supervised pass over every served tenant — the unit the
    /// `--once` mode and the container tests drive directly.
    pub async fn run_pass(&self) -> Result<HostPass, JobsError> {
        let pass_no = self.pass_count.fetch_add(1, Ordering::Relaxed);
        let scopes = self.scopes().await?;
        let mut tenants = tenant_scopes(&scopes, &self.cfg.tenant_allowlist);
        if tenants.is_empty() {
            return Ok(HostPass::default());
        }
        // Round-robin: rotate the tenant list by pass number so a
        // flooded tenant never starves the rest.
        let offset = (pass_no as usize) % tenants.len();
        tenants.rotate_left(offset);

        let mut pass = HostPass::default();
        for source in &self.sources {
            if self.stop.load(Ordering::Relaxed) {
                break;
            }
            match source
                .pull(
                    &self.registry,
                    self.cfg.principal,
                    &tenants,
                    self.stop.as_ref(),
                )
                .await
            {
                Ok(report) => pass.sources.push((source.name().to_string(), report)),
                Err(e) => {
                    let line = format!("{}:{}:{}", source.name(), e.code(), e.reason());
                    tracing::warn!(source = source.name(), error = %line, "pass source failed");
                    self.status.write().await.last_error = Some(line.clone());
                    pass.source_errors.push(line);
                }
            }
        }
        for tenant in &tenants {
            if self.stop.load(Ordering::Relaxed) {
                break;
            }
            let tp = match self.run_tenant(tenant).await {
                Ok(tp) => tp,
                Err(e) => TenantPass {
                    tenant_id: tenant.tenant_id,
                    skipped: Some(format!("{}:{}", e.code(), e.reason())),
                    ..Default::default()
                },
            };
            self.record_status(&tp).await;
            pass.tenants.push(tp);
        }
        Ok(pass)
    }

    /// Cached discovery — refreshed when `tenant_refresh_ms` elapsed
    /// (membership changes take effect on the next refresh).
    async fn scopes(&self) -> Result<Vec<EntityScope>, JobsError> {
        {
            let cache = self.scopes.lock().await;
            if cache.0.elapsed().as_millis() < self.cfg.tenant_refresh_ms as u128
                && !cache.1.is_empty()
            {
                return Ok(cache.1.clone());
            }
        }
        let fresh = discover_scopes(&self.registry, self.cfg.principal).await?;
        let mut cache = self.scopes.lock().await;
        *cache = (std::time::Instant::now(), fresh.clone());
        Ok(fresh)
    }

    /// Heartbeat throttle — `heartbeat_ms` per tenant between RUNNING
    /// beats; DRAINING/STOPPED always write.
    async fn beat_due(&self, tenant_id: Uuid, state: &'static str) -> bool {
        if state != BEAT_RUNNING {
            return true;
        }
        let beats = self.beats.lock().await;
        match beats.get(&tenant_id) {
            Some(last) => last.elapsed().as_millis() >= self.cfg.heartbeat_ms as u128,
            None => true,
        }
    }

    /// One tenant's pass: representative ctx → tenant-level queues →
    /// per-entity lanes → heartbeat. Failures of *rows* park in
    /// dead-letters; failures of *the tenant plane* propagate so the
    /// pass records the tenant skipped rather than silently idle.
    async fn run_tenant(&self, tenant: &TenantScope) -> Result<TenantPass, JobsError> {
        let registry = &*self.registry;
        let spec = self.cfg.spec();
        let scope = DispatchScope {
            registry,
            tenant_id: tenant.tenant_id,
            principal: self.cfg.principal,
            stop: self.stop.as_ref(),
        };
        let mut tp = TenantPass {
            tenant_id: tenant.tenant_id,
            entities: tenant.entities.len(),
            entities_seen: tenant.entities.clone(),
            ..Default::default()
        };

        // Representative ctx — any served entity resolves the same tenant
        // route; per-row authority inside the passes is re-minted anyway.
        let rep = resolve_worker(
            registry,
            self.cfg.principal,
            tenant.tenant_id,
            &RequestSelection {
                entity_id: Some(tenant.entities[0]),
                book_id: None,
                correlation_id: Some(format!("worker:{}", self.cfg.worker_id)),
                causation_id: None,
            },
        )
        .await
        .map_err(|e| JobsError::forbidden(format!("representative_ctx:{}", e.reason())))?;
        let target = open_routing_target(registry, rep.route()).await?;

        // Tenant-level queues — each internally claims in a short tx.
        tp.jobs = run_jobs_dispatch_once(&scope, &rep, &self.jobs, &spec).await?;
        tp.inbox = process_inbox_dispatch_once(&scope, &rep, &self.inbox, &spec).await?;
        for (channel, adapter) in &self.outbox {
            if self.stop.load(Ordering::Relaxed) {
                break;
            }
            let report = drain_outbox_once(registry, &rep, &**adapter, channel, &spec).await?;
            tp.outbox.push((channel.clone(), report));
        }
        if !self.effects.is_empty() {
            tp.effects = drive_effects_scoped_once(&scope, &rep, &self.effects, &spec).await?;
        }

        // Per-entity lanes under each entity's own fresh authority.
        for entity in &tenant.entities {
            if self.stop.load(Ordering::Relaxed) {
                break;
            }
            let ectx = match resolve_worker(
                registry,
                self.cfg.principal,
                tenant.tenant_id,
                &RequestSelection {
                    entity_id: Some(*entity),
                    book_id: None,
                    correlation_id: Some(format!("worker:{}", self.cfg.worker_id)),
                    causation_id: None,
                },
            )
            .await
            {
                Ok(c) => c,
                Err(e) => {
                    tp.entities_failed += 1;
                    tp.lane_errors
                        .push(format!("{entity}:authority_unresolved:{}", e.reason()));
                    continue;
                }
            };
            for lane in &self.lanes {
                if self.stop.load(Ordering::Relaxed) {
                    break;
                }
                match lane.drive(registry, &ectx, &spec, self.stop.as_ref()).await {
                    Ok(r) => tp.lanes.push((lane.name().to_string(), r)),
                    Err(e) => tp.lane_errors.push(format!(
                        "{entity}:{}:{}:{}",
                        lane.name(),
                        e.code(),
                        e.reason()
                    )),
                }
            }
        }

        // Durable beat on the tenant's own plane — committed, so a live
        // beat is evidence the worker reached *this* tenant's storage.
        // Throttled by `heartbeat_ms` for RUNNING; state transitions
        // always write.
        let state = if self.stop.load(Ordering::Relaxed) {
            BEAT_DRAINING
        } else {
            BEAT_RUNNING
        };
        if self.beat_due(tenant.tenant_id, state).await {
            let diag = serde_json::json!({
                "jobs": { "claimed": tp.jobs.claimed, "dead": tp.jobs.dead_lettered },
                "inbox": { "claimed": tp.inbox.claimed },
                "effects": { "claimed": tp.effects.claimed },
                "entities": tp.entities,
                "entities_failed": tp.entities_failed,
            });
            let beat = WorkerBeat {
                worker_id: self.cfg.worker_id.clone(),
                tenant_id: tenant.tenant_id,
                epoch: self.cfg.schema_epoch,
                state,
                diag,
            };
            routing::with_tenant_connection(registry, target.clone(), move |tx| {
                let beat = beat.clone();
                Box::pin(async move { record_beat(tx, &beat).await })
            })
            .await
            .map_err(|e| JobsError::dependency(format!("heartbeat:{e}")))?;
            self.beats
                .lock()
                .await
                .insert(tenant.tenant_id, std::time::Instant::now());
        }
        Ok(tp)
    }

    async fn record_status(&self, tp: &TenantPass) {
        let mut status = self.status.write().await;
        status.passes = self.pass_count.load(Ordering::Relaxed);
        status.state = if self.stop.load(Ordering::Relaxed) {
            "draining".into()
        } else {
            "running".into()
        };
        let dead = tp.jobs.dead_lettered
            + tp.inbox.dead_lettered
            + tp.effects.dead_lettered
            + tp.outbox
                .iter()
                .map(|(_, r)| r.dead_lettered)
                .sum::<usize>();
        let lost = tp.jobs.lease_lost
            + tp.inbox.lease_lost
            + tp.effects.lease_lost
            + tp.outbox.iter().map(|(_, r)| r.lease_lost).sum::<usize>();
        let state = match &tp.skipped {
            Some(s) => format!("skipped:{s}"),
            None if tp.entities_failed > 0 || !tp.lane_errors.is_empty() => "error:lane".into(),
            None => "running".into(),
        };
        let entry = TenantTotals {
            tenant_id: tp.tenant_id,
            pass_count: 1,
            entities: tp.entities,
            dead_lettered: dead,
            lease_lost: lost,
            last_error: tp
                .lane_errors
                .first()
                .cloned()
                .or_else(|| tp.skipped.clone()),
            state,
        };
        if let Some(t) = status
            .tenants
            .iter_mut()
            .find(|t| t.tenant_id == tp.tenant_id)
        {
            t.pass_count += 1;
            t.entities = entry.entities;
            t.dead_lettered += entry.dead_lettered;
            t.lease_lost += entry.lease_lost;
            t.last_error = entry.last_error;
            t.state = entry.state;
        } else {
            status.tenants.push(entry);
        }
    }

    /// The supervised loop: pass → idle sleep (skippable after a busy
    /// pass, interruptible by the stop notify) → repeat until stopped.
    /// On exit every served tenant gets a final `STOPPED` beat —
    /// readiness goes not-ready the moment the fleet empties.
    pub async fn run(self: Arc<Self>) -> Result<HostSummary, JobsError> {
        self.cfg.validate()?;
        let mut served: Vec<(Uuid, Uuid)> = vec![];
        loop {
            match self.run_pass().await {
                Ok(pass) => {
                    for t in &pass.tenants {
                        // Keep one served entity per tenant for the
                        // final STOPPED beats (resolve_worker requires
                        // an entity).
                        if !served.iter().any(|(tid, _)| *tid == t.tenant_id) && t.entities > 0 {
                            let ent = t.entities_seen.first().copied().unwrap_or_default();
                            served.push((t.tenant_id, ent));
                        }
                    }
                    if self.stop.load(Ordering::Relaxed) {
                        break;
                    }
                    if !pass.did_work() {
                        // Idle — sleep until the next poll or an early stop.
                        tokio::select! {
                            _ = tokio::time::sleep(std::time::Duration::from_millis(self.cfg.poll_ms)) => {}
                            _ = self.notify.notified() => {
                                if self.stop.load(Ordering::Relaxed) {
                                    break;
                                }
                            }
                        }
                    }
                }
                Err(e) => {
                    {
                        let mut s = self.status.write().await;
                        s.last_error = Some(format!("{}:{}", e.code(), e.reason()));
                    }
                    if self.stop.load(Ordering::Relaxed) {
                        break;
                    }
                    tokio::select! {
                        _ = tokio::time::sleep(std::time::Duration::from_millis(self.cfg.poll_ms)) => {}
                        _ = self.notify.notified() => {
                            if self.stop.load(Ordering::Relaxed) {
                                break;
                            }
                        }
                    }
                }
            }
        }
        // Final STOPPED beats — best-effort; failures are irrelevant
        // because a missing beat already reads not-ready.
        for &(tenant_id, entity_id) in &served {
            if let Ok(ectx) = resolve_worker(
                &self.registry,
                self.cfg.principal,
                tenant_id,
                &RequestSelection {
                    entity_id: Some(entity_id),
                    book_id: None,
                    correlation_id: Some(format!("worker:{}", self.cfg.worker_id)),
                    causation_id: None,
                },
            )
            .await
            {
                if let Ok(target) = open_routing_target(&self.registry, ectx.route()).await {
                    let beat = WorkerBeat {
                        worker_id: self.cfg.worker_id.clone(),
                        tenant_id,
                        epoch: self.cfg.schema_epoch,
                        state: BEAT_STOPPED,
                        diag: serde_json::json!({"stopped": true}),
                    };
                    let _ = routing::with_tenant_connection(&self.registry, target, move |tx| {
                        let beat = beat.clone();
                        Box::pin(async move { record_beat(tx, &beat).await })
                    })
                    .await;
                }
            }
        }
        {
            let mut s = self.status.write().await;
            s.state = "stopped".into();
        }
        Ok(HostSummary {
            passes: self.pass_count.load(Ordering::Relaxed),
            tenants_served: served.len(),
        })
    }

    /// Spawn the supervised loop on the current tokio runtime.
    pub fn spawn(self) -> WorkerHandle {
        let host = Arc::new(self);
        let token = host.stop_token();
        let status = host.status.clone();
        WorkerHandle {
            token,
            status,
            host: host.clone(),
            join: tokio::spawn(host.run()),
        }
    }
}

/// Builder — the composition root (binary, local runtime, tests) wires
/// lanes/books/adapters; the host enforces the invariants.
pub struct HostBuilder {
    registry: Arc<DbRegistry>,
    cfg: HostConfig,
    jobs: JobBook,
    inbox: InboxBook,
    outbox: Vec<(String, Arc<dyn OutboxAdapter>)>,
    effects: EffectDispatcher,
    lanes: Vec<Arc<dyn PerEntityLane>>,
    sources: Vec<Arc<dyn PassSource>>,
}

impl HostBuilder {
    pub fn jobs(mut self, book: JobBook) -> Self {
        self.jobs = book;
        self
    }

    pub fn inbox(mut self, book: InboxBook) -> Self {
        self.inbox = book;
        self
    }

    /// Register an outbox channel drain — unregistered channels stay
    /// PENDING truthfully (the host never claims what it cannot deliver).
    pub fn outbox_channel(mut self, channel: &str, adapter: Arc<dyn OutboxAdapter>) -> Self {
        self.outbox.push((channel.to_string(), adapter));
        self
    }

    /// Register an effect connector — unregistered connectors are never
    /// claimed (lane-owned chains stay lane-owned).
    pub fn effect_connector(
        mut self,
        connector: &str,
        adapter: Arc<dyn super::worker::EffectAdapter>,
        max_contract_version: i32,
    ) -> Self {
        self.effects
            .register(connector, adapter, max_contract_version);
        self
    }

    /// Park a connector truthfully: claims that do land fail permanent
    /// `provider_disabled` → DEAD + dead-letter.
    pub fn disabled_connector(mut self, connector: &str) -> Self {
        self.effects.register(
            connector,
            Arc::new(super::worker::DisabledEffectAdapter),
            i32::MAX,
        );
        self
    }

    pub fn lane(mut self, lane: Arc<dyn PerEntityLane>) -> Self {
        self.lanes.push(lane);
        self
    }

    /// Register a pass source (external intake pulled once per pass).
    pub fn source(mut self, source: Arc<dyn PassSource>) -> Self {
        self.sources.push(source);
        self
    }

    pub fn build(self) -> WorkerHost {
        WorkerHost {
            registry: self.registry,
            cfg: self.cfg,
            jobs: self.jobs,
            inbox: self.inbox,
            outbox: self.outbox,
            effects: self.effects,
            lanes: self.lanes,
            sources: self.sources,
            stop: Arc::new(AtomicBool::new(false)),
            notify: Arc::new(Notify::new()),
            pass_count: Arc::new(AtomicU64::new(0)),
            status: Arc::new(RwLock::new(HostStatus {
                state: "running".into(),
                ..Default::default()
            })),
            scopes: Mutex::new((
                // Force discovery on the first pass.
                std::time::Instant::now() - std::time::Duration::from_secs(3600),
                vec![],
            )),
            beats: Mutex::new(BTreeMap::new()),
        }
    }
}

/// Cooperative shutdown flag — flip it and the loop stops claiming after
/// the current row; already-claimed rows keep their committed leases.
#[derive(Clone)]
pub struct ShutdownToken {
    stop: Arc<AtomicBool>,
    notify: Arc<Notify>,
}

impl ShutdownToken {
    pub fn shutdown(&self) {
        self.stop.store(true, Ordering::Relaxed);
        self.notify.notify_waiters();
    }

    pub fn is_shutdown(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }
}

/// A spawned worker — `shutdown()` is cooperative, `join()` yields the
/// final summary. Dropping the handle does NOT stop the worker.
pub struct WorkerHandle {
    token: ShutdownToken,
    status: Arc<RwLock<HostStatus>>,
    host: Arc<WorkerHost>,
    join: tokio::task::JoinHandle<Result<HostSummary, JobsError>>,
}

impl WorkerHandle {
    /// The loop's shutdown flag (for the bin's signal task).
    pub fn token(&self) -> ShutdownToken {
        self.token.clone()
    }

    pub fn shutdown(&self) {
        self.token.shutdown();
    }

    pub fn status(&self) -> Arc<RwLock<HostStatus>> {
        self.status.clone()
    }

    pub async fn join(self) -> Result<HostSummary, JobsError> {
        self.join
            .await
            .map_err(|e| JobsError::dependency(format!("worker_join:{e}")))?
    }

    /// [`join`](Self::join), then [`WorkerHost::drain`] with `grace`: the
    /// loop has stopped claiming, and background work the lanes started gets
    /// `grace` to finish before it is ended visibly. The summary is the loop's.
    pub async fn join_and_drain(self, grace: Duration) -> Result<HostSummary, JobsError> {
        let host = self.host.clone();
        let summary = self.join().await;
        host.drain(grace).await;
        summary
    }
}
