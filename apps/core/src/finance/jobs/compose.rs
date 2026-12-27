//! HC05 — the standard worker composition.
//!
//! One function, [`standard_host`], binds every supported handler type,
//! outbox channel, effect connector, and per-entity lane into a
//! [`WorkerHost`]. The hosted `core-worker` binary and the embedded
//! local/desktop runtime (`src/local`) both compose through this — two
//! deployments, one dispatch table, so a handler registered for hosted
//! fleets can never drift out of the local runtime's reach.
//!
//! What gets bound (HANDOFF §6 HC05 "cover all supported accepted handler
//! types"):
//!
//! - **Jobs** — enterprise automation/eval handlers lifted from
//!   `enterprise::register_handlers` into ctx-free [`StaticJob`]
//!   factories (one source of truth for the `(name, version)` contract),
//!   plus the ctx-bound handlers (`revenue` billing/recognition execute,
//!   `projects` recurring generate) bound per claimed row under that
//!   row's freshly resolved entity authority.
//! - **Inbox** — `intercompany.v1` connector-assigned handler name →
//!   [`intercompany::IcInbox`].
//! - **Outbox** — `intercompany` channel → [`intercompany::IcTransport`]
//!   behind [`VersionedOutboxAdapter`] (contract_version 1). Deliveries
//!   on unregistered channels stay PENDING — truthful, not claimed then
//!   failed.
//! - **Effects** — nothing is registered by default: unclaimed
//!   connectors stay APPROVED; [`WorkerHost::builder`]'s
//!   `disabled_connector` parks a named provider truthfully.
//! - **Lanes** — `automations.due` (due-dispatch emits
//!   `agent.automation.run` jobs), `revenue.schedule.scan`,
//!   `projects.recurring.scan`, `receivables.dunning`, `banking.import.process`,
//!   `migration.backfill.batch`, `agent.run` (the conversation lane that
//!   runs every model turn of a triggered agent run). Self-claiming lanes
//!   (banking, migration, agent.run) own their job names — those rows are
//!   never in the JobBook's claim allowlist, so the generic dispatcher
//!   cannot steal them.

use std::collections::HashSet;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use crate::config::AgentRunSettings;
use crate::copilot::conversations::fanout::Fanout;
use crate::copilot::conversations::lane::AgentRuns;
use crate::copilot::conversations::runner::RunnerEngine;
use crate::db::DbRegistry;
use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::clock;
use crate::finance::commands::uow::{self, Execution};
use crate::finance::context::values::AccountingDate;
use crate::finance::copilot::enterprise::{
    self, LiveModelAdapter, ModelAdapter, PlatformLmSource, RefusingAdapter,
};
use crate::finance::{banking, documents_out, intercompany, migration, projects, revenue};

use super::beside::Beside;
use super::host;
use super::worker::{
    CtxInbox, CtxJob, InboxBook, InboxHandler, JobBook, JobHandler, Registry, StaticJob,
    VersionedOutboxAdapter,
};
use super::{ClaimSpec, JobsError};

// ---------------------------------------------------------------------------
// The eval adapter binding. Unbound unless the worker opts in with
// `LEDGERMIND_EVAL_LIVE`: then the live adapter asks the platform model for
// the allowlisted workspaces (`LEDGERMIND_EVAL_LIVE_TENANTS`), or every run
// is refused when the worker's lease is too short for a live case or the
// allowlist does not parse. Every refusal ends the run FAILED with its reason
// and completes the job; nothing is left QUEUED or RUNNING. Every book
// registers `agent.eval.run` whatever its binding (so a fleet with evals off
// still ends runs instead of leaving them queued), and the claim does not
// choose by job type, so every worker that can claim a workspace's jobs must
// carry the same eval settings (docs/finance-os/operations/live-evals.md).
// ---------------------------------------------------------------------------

/// How a worker binds evals, decided from configuration alone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EvalBinding {
    /// Evals are off: every run ends FAILED `eval_model_unbound`.
    Unbound,
    /// Live evals were asked for but cannot run here: every run ends FAILED
    /// with this reason.
    Refusing(&'static str),
    /// The live adapter, for these workspaces only (empty: none).
    Live(HashSet<uuid::Uuid>),
}

/// Whether the raw [`enterprise::EVAL_LIVE_ENV`] value turns live evals on.
fn live_flag(raw: Option<&str>) -> bool {
    raw.is_some_and(|v| {
        matches!(
            v.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "yes" | "on"
        )
    })
}

/// The workspace allowlist from the raw [`enterprise::EVAL_LIVE_TENANTS_ENV`]
/// value, a UUID CSV like `FINANCE_WORKER_TENANTS`: unset or blank is
/// empty; one entry that is not a UUID makes the whole list invalid.
fn live_tenants(raw: Option<&str>) -> Option<HashSet<uuid::Uuid>> {
    match raw.map(str::trim).filter(|v| !v.is_empty()) {
        None => Some(HashSet::new()),
        Some(v) => v.split(',').map(|s| s.trim().parse().ok()).collect(),
    }
}

/// The eval binding for a worker: the live flag, the allowlist and the
/// worker's configured lease (`FINANCE_WORKER_LEASE_MS`). The lease check is
/// static: a live case needs [`enterprise::EVAL_MIN_LIVE_LEASE_MS`] to get
/// its full timeout, whatever a claim batch later leaves.
pub fn eval_adapter_for(live: Option<&str>, tenants: Option<&str>, lease_ms: i64) -> EvalBinding {
    if !live_flag(live) {
        return EvalBinding::Unbound;
    }
    if lease_ms < enterprise::EVAL_MIN_LIVE_LEASE_MS {
        return EvalBinding::Refusing(enterprise::REFUSE_LEASE_TOO_SHORT);
    }
    match live_tenants(tenants) {
        Some(set) => EvalBinding::Live(set),
        None => EvalBinding::Refusing(enterprise::REFUSE_TENANTS_INVALID),
    }
}

/// The adapter a binding stands for, with a startup log line for every live
/// configuration (and a warning naming the setting to fix when it refuses).
fn eval_adapter(
    binding: EvalBinding,
    lease_ms: i64,
    metering: Option<Arc<DbRegistry>>,
) -> Arc<dyn ModelAdapter> {
    match binding {
        EvalBinding::Unbound => Arc::new(RefusingAdapter(enterprise::REFUSE_UNBOUND)),
        EvalBinding::Refusing(reason) => {
            if reason == enterprise::REFUSE_LEASE_TOO_SHORT {
                tracing::warn!(
                    lease_ms,
                    minimum_ms = enterprise::EVAL_MIN_LIVE_LEASE_MS,
                    "{} is on but {} is below the live eval minimum; every eval run will fail {reason}",
                    enterprise::EVAL_LIVE_ENV,
                    crate::config::WORKER_LEASE_MS_ENV,
                );
            } else {
                tracing::warn!(
                    "{} is not a list of workspace UUIDs; every eval run will fail {reason}",
                    enterprise::EVAL_LIVE_TENANTS_ENV,
                );
            }
            Arc::new(RefusingAdapter(reason))
        }
        EvalBinding::Live(tenants) => {
            if tenants.is_empty() {
                tracing::warn!(
                    "{} is on but {} names no workspace; every eval run will fail {}",
                    enterprise::EVAL_LIVE_ENV,
                    enterprise::EVAL_LIVE_TENANTS_ENV,
                    enterprise::REFUSE_TENANT_NOT_ENABLED,
                );
            } else {
                tracing::info!(workspaces = tenants.len(), "live model evals bound");
            }
            let mut adapter = LiveModelAdapter::new(Arc::new(PlatformLmSource), tenants);
            if let Some(registry) = metering {
                adapter = adapter.with_metering(registry);
            }
            Arc::new(adapter)
        }
    }
}

/// The hosted worker's eval adapter, from its environment and lease.
fn eval_adapter_from_env(lease_ms: i64, registry: Arc<DbRegistry>) -> Arc<dyn ModelAdapter> {
    let binding = eval_adapter_for(
        std::env::var(enterprise::EVAL_LIVE_ENV).ok().as_deref(),
        std::env::var(enterprise::EVAL_LIVE_TENANTS_ENV)
            .ok()
            .as_deref(),
        lease_ms,
    );
    eval_adapter(binding, lease_ms, Some(registry))
}

// ---------------------------------------------------------------------------
// Per-entity lanes — the sweeps and self-claiming drains that make up the
// scheduled surface (§6 HC05: "due schedules" + lane drains).
// ---------------------------------------------------------------------------

/// `agent_automations` due dispatch — claims due automations and emits
/// `agent.automation.run` jobs inside one tenant tx.
struct AutomationsDue;

impl host::PerEntityLane for AutomationsDue {
    fn name(&self) -> &'static str {
        "automations.due"
    }
    fn drive<'a>(
        &'a self,
        registry: &'a DbRegistry,
        ctx: &'a ResolvedExecutionContext,
        spec: &'a ClaimSpec,
        _stop: &'a AtomicBool,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<host::LaneReport, JobsError>> + Send + 'a>,
    > {
        let limit = spec.limit;
        Box::pin(async move {
            let dispatches = enterprise::dispatch_due(registry, ctx, limit)
                .await
                .map_err(|e| JobsError::dependency(format!("dispatch_due:{e}")))?;
            Ok(host::LaneReport {
                processed: dispatches.len(),
                completed: dispatches.len(),
                detail: Some(format!("emitted:{}", dispatches.len())),
                ..Default::default()
            })
        })
    }
}

/// Whether the day's scan already has its finished receipt. Asked before the
/// command, because a replay adds a row to the permanent audit log, and a pass
/// comes every few seconds for as long as the app is open.
async fn already_scanned(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    operation: &str,
    idempotency_key: &str,
) -> Result<bool, JobsError> {
    let recorded = uow::peek_receipt(registry, ctx, operation, idempotency_key)
        .await
        .map_err(|e| JobsError::dependency(format!("scan_receipt:{e:?}")))?;
    Ok(recorded.is_some_and(|found| found.receipt.state.is_terminal()))
}

/// What a daily scan did. A receipt that another worker recorded first is no
/// work: counted as work, it kept the host from ever resting between passes.
fn scan_report(scan: &Execution) -> host::LaneReport {
    match scan {
        Execution::Committed { .. } => host::LaneReport {
            processed: 1,
            completed: 1,
            detail: Some("scanned".into()),
            ..Default::default()
        },
        Execution::Replay { .. } => host::LaneReport::default(),
    }
}

/// The workspace's today: what a daily scan is as of, and the day its key names.
async fn scan_day(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
) -> Result<chrono::NaiveDate, JobsError> {
    clock::today_of(registry, ctx)
        .await
        .map_err(|e| JobsError::dependency(format!("scan_day:{e:?}")))
}

/// `revenue.schedule.scan` — enqueues due billing/recognition events as
/// durable jobs (idempotency-keyed per entity per day).
struct RevenueScheduleScan;

impl host::PerEntityLane for RevenueScheduleScan {
    fn name(&self) -> &'static str {
        "revenue.schedule.scan"
    }
    fn drive<'a>(
        &'a self,
        registry: &'a DbRegistry,
        ctx: &'a ResolvedExecutionContext,
        _spec: &'a ClaimSpec,
        _stop: &'a AtomicBool,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<host::LaneReport, JobsError>> + Send + 'a>,
    > {
        Box::pin(async move {
            let today = scan_day(registry, ctx).await?;
            let spec = revenue::ScanSpec {
                contract_id: None,
                kind: "ALL".into(),
                as_of: AccountingDate::from_naive(today),
                enqueue: true,
            };
            let idem = format!("worker:revenue-scan:{}:{today}", ctx.entity_id());
            let operation = revenue::service::OP_SCHEDULE_SCAN;
            if already_scanned(registry, ctx, operation, &idem).await? {
                return Ok(host::LaneReport::default());
            }
            let scan = revenue::service::scan_schedule(registry, ctx, &idem, spec)
                .await
                .map_err(|e| JobsError::dependency(format!("revenue_scan:{e:?}")))?;
            Ok(scan_report(&scan))
        })
    }
}

/// `projects.recurring.scan` — materializes due occurrences and enqueues
/// generation jobs.
struct RecurringScan;

impl host::PerEntityLane for RecurringScan {
    fn name(&self) -> &'static str {
        "projects.recurring.scan"
    }
    fn drive<'a>(
        &'a self,
        registry: &'a DbRegistry,
        ctx: &'a ResolvedExecutionContext,
        _spec: &'a ClaimSpec,
        _stop: &'a AtomicBool,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<host::LaneReport, JobsError>> + Send + 'a>,
    > {
        Box::pin(async move {
            let today = scan_day(registry, ctx).await?;
            let spec = projects::RecurringScanSpec {
                template_id: None,
                as_of: AccountingDate::from_naive(today),
                enqueue: true,
            };
            let idem = format!("worker:recurring-scan:{}:{today}", ctx.entity_id());
            let operation = projects::service::OP_RECURRING_SCAN;
            if already_scanned(registry, ctx, operation, &idem).await? {
                return Ok(host::LaneReport::default());
            }
            let scan = projects::service::scan_recurring(registry, ctx, &idem, spec)
                .await
                .map_err(|e| JobsError::dependency(format!("recurring_scan:{e:?}")))?;
            Ok(scan_report(&scan))
        })
    }
}

/// `receivables.dunning` — sends the payment reminders that are due today, for
/// a workspace where a person turned them on.
struct ReceivablesDunning;

impl host::PerEntityLane for ReceivablesDunning {
    fn name(&self) -> &'static str {
        "receivables.dunning"
    }
    fn drive<'a>(
        &'a self,
        registry: &'a DbRegistry,
        ctx: &'a ResolvedExecutionContext,
        _spec: &'a ClaimSpec,
        stop: &'a AtomicBool,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<host::LaneReport, JobsError>> + Send + 'a>,
    > {
        Box::pin(async move {
            let ran = documents_out::dunning::run_due(registry, ctx, stop)
                .await
                .map_err(|e| JobsError::dependency(format!("dunning:{e}")))?;
            Ok(host::LaneReport {
                processed: ran.handled,
                completed: ran.queued,
                ..Default::default()
            })
        })
    }
}

/// `banking.import.process` — the lane self-claims its own job names
/// (`claim_scoped` filters by handler + entity); the host just drives it
/// once per entity per pass. Job rows for this handler are never claimed
/// by the generic dispatcher (not in `JobBook`).
struct BankingImports;

impl host::PerEntityLane for BankingImports {
    fn name(&self) -> &'static str {
        "banking.import.process"
    }
    fn drive<'a>(
        &'a self,
        registry: &'a DbRegistry,
        ctx: &'a ResolvedExecutionContext,
        spec: &'a ClaimSpec,
        _stop: &'a AtomicBool,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<host::LaneReport, JobsError>> + Send + 'a>,
    > {
        let spec = spec.clone();
        Box::pin(async move {
            let runs = banking::service::run_imports_once(registry, ctx, &spec)
                .await
                .map_err(|e| JobsError::dependency(format!("bank_imports:{e:?}")))?;
            let completed = runs.iter().filter(|r| r.succeeded).count();
            Ok(host::LaneReport {
                processed: runs.len(),
                completed,
                failed: runs.len() - completed,
                detail: None,
                ..Default::default()
            })
        })
    }
}

/// `migration.backfill.batch` — replay-context-driven lane drain.
struct MigrationBackfill;

impl host::PerEntityLane for MigrationBackfill {
    fn name(&self) -> &'static str {
        "migration.backfill.batch"
    }
    fn drive<'a>(
        &'a self,
        registry: &'a DbRegistry,
        ctx: &'a ResolvedExecutionContext,
        spec: &'a ClaimSpec,
        _stop: &'a AtomicBool,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<host::LaneReport, JobsError>> + Send + 'a>,
    > {
        let spec = spec.clone();
        Box::pin(async move {
            let runs = migration::service::run_backfill_once(registry, ctx, &spec)
                .await
                .map_err(|e| JobsError::dependency(format!("backfill:{e:?}")))?;
            let completed = runs.iter().filter(|r| r.succeeded).count();
            Ok(host::LaneReport {
                processed: runs.len(),
                completed,
                failed: runs.len() - completed,
                detail: None,
                ..Default::default()
            })
        })
    }
}

/// `firms.client_summary`: for a workspace a firm is attached to, read what
/// the firm may see of it (counts, dates, states and totals) and write its
/// `firm_client_summary` row. A workspace no firm is attached to costs one
/// catalog read and is never opened; a summary younger than
/// `firms::summary::REFRESH_EVERY_SECS` is left alone.
struct FirmClientSummaries;

impl host::PerEntityLane for FirmClientSummaries {
    fn name(&self) -> &'static str {
        "firms.client_summary"
    }
    fn drive<'a>(
        &'a self,
        registry: &'a DbRegistry,
        ctx: &'a ResolvedExecutionContext,
        _spec: &'a ClaimSpec,
        _stop: &'a AtomicBool,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<host::LaneReport, JobsError>> + Send + 'a>,
    > {
        Box::pin(async move {
            let done = crate::firms::summary::refresh_due(registry, ctx)
                .await
                .map_err(|e| JobsError::dependency(format!("firm_client_summary:{e}")))?;
            let refreshed = usize::from(done == crate::firms::summary::Refresh::Refreshed);
            Ok(host::LaneReport {
                processed: refreshed,
                completed: refreshed,
                detail: (refreshed > 0).then(|| "refreshed".to_string()),
                ..Default::default()
            })
        })
    }
}

/// `ai.records_purge`: remove this workspace's AI records that are past their
/// period, and the relay's when their turn has come. Each is due at most every
/// `ai_records::purge::EVERY_HOURS` hours, so most passes cost one read.
struct AiRecordsPurge;

impl host::PerEntityLane for AiRecordsPurge {
    fn name(&self) -> &'static str {
        "ai.records_purge"
    }
    fn drive<'a>(
        &'a self,
        registry: &'a DbRegistry,
        ctx: &'a ResolvedExecutionContext,
        _spec: &'a ClaimSpec,
        _stop: &'a AtomicBool,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<host::LaneReport, JobsError>> + Send + 'a>,
    > {
        Box::pin(async move {
            use crate::ai_records::purge;
            let failed = |e| JobsError::dependency(format!("ai_records_purge:{e}"));
            let here = purge::due(registry, ctx.tenant_id())
                .await
                .map_err(failed)?
                .unwrap_or(0);
            let relayed = purge::relay_due(registry)
                .await
                .map_err(failed)?
                .unwrap_or(0);
            let gone = usize::try_from(here + relayed).unwrap_or(usize::MAX);
            Ok(host::LaneReport {
                processed: gone,
                completed: gone,
                detail: (gone > 0).then(|| format!("removed:{gone}")),
                ..Default::default()
            })
        })
    }
}

/// `workspace.exports`: prepare the export an owner asked for, step by step,
/// beside the pass. Without a file store nothing can be prepared, and requests
/// are refused by the API.
struct WorkspaceExports {
    registry: Arc<DbRegistry>,
    media: Option<Arc<crate::media::MediaBackend>>,
    beside: Beside,
}

impl host::PerEntityLane for WorkspaceExports {
    fn name(&self) -> &'static str {
        "workspace.exports"
    }
    fn drive<'a>(
        &'a self,
        registry: &'a DbRegistry,
        ctx: &'a ResolvedExecutionContext,
        _spec: &'a ClaimSpec,
        _stop: &'a AtomicBool,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<host::LaneReport, JobsError>> + Send + 'a>,
    > {
        Box::pin(async move {
            use crate::enterprise::exports;
            let Some(media) = self.media.clone() else {
                return Ok(host::LaneReport::default());
            };
            let work = exports::has_work(registry, ctx)
                .await
                .map_err(|e| JobsError::dependency(format!("workspace_exports:{e}")))?;
            let (registry, ctx) = (self.registry.clone(), ctx.clone());
            let started = work
                && self.beside.start(ctx.tenant_id(), async move {
                    loop {
                        match exports::step(&registry, &ctx, &media).await {
                            Ok(true) => {}
                            Ok(false) => break,
                            Err(error) => {
                                tracing::warn!(%error, "an export step could not be recorded");
                                break;
                            }
                        }
                    }
                });
            Ok(started_report(started))
        })
    }
    fn drain<'a>(
        &'a self,
        grace: std::time::Duration,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + 'a>> {
        Box::pin(self.beside.drain(grace))
    }
}

/// `setup.imports`: read the files of a client's import, and post or undo the
/// import a person approved, beside the pass.
struct ClientImports {
    registry: Arc<DbRegistry>,
    media: Option<Arc<crate::media::MediaBackend>>,
    beside: Beside,
}

impl host::PerEntityLane for ClientImports {
    fn name(&self) -> &'static str {
        "setup.imports"
    }
    fn drive<'a>(
        &'a self,
        registry: &'a DbRegistry,
        ctx: &'a ResolvedExecutionContext,
        _spec: &'a ClaimSpec,
        _stop: &'a AtomicBool,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<host::LaneReport, JobsError>> + Send + 'a>,
    > {
        Box::pin(async move {
            use crate::finance::client_import::work;
            let Some(media) = self.media.clone() else {
                return Ok(host::LaneReport::default());
            };
            let due = work::has_work(registry, ctx)
                .await
                .map_err(|e| JobsError::dependency(format!("client_imports:{e}")))?;
            let (registry, ctx) = (self.registry.clone(), ctx.clone());
            let started = due
                && self.beside.start(ctx.tenant_id(), async move {
                    loop {
                        match work::step(&registry, &ctx, &media, None).await {
                            Ok(true) => {}
                            Ok(false) => break,
                            Err(error) => {
                                tracing::warn!(%error, "an import step could not be recorded");
                                break;
                            }
                        }
                    }
                });
            Ok(started_report(started))
        })
    }
    fn drain<'a>(
        &'a self,
        grace: std::time::Duration,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + 'a>> {
        Box::pin(self.beside.drain(grace))
    }
}

/// What a lane that works beside the pass reports: that it started something.
fn started_report(started: bool) -> host::LaneReport {
    host::LaneReport {
        processed: usize::from(started),
        completed: usize::from(started),
        ..Default::default()
    }
}

/// `webhooks.deliver`: send the events that are due, beside the pass.
struct WebhookDeliveries(crate::enterprise::webhooks::Courier);

impl host::PerEntityLane for WebhookDeliveries {
    fn name(&self) -> &'static str {
        "webhooks.deliver"
    }
    fn drive<'a>(
        &'a self,
        registry: &'a DbRegistry,
        ctx: &'a ResolvedExecutionContext,
        _spec: &'a ClaimSpec,
        _stop: &'a AtomicBool,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<host::LaneReport, JobsError>> + Send + 'a>,
    > {
        Box::pin(async move {
            let work = crate::enterprise::webhooks::has_work(registry, ctx)
                .await
                .map_err(|e| JobsError::dependency(format!("webhooks:{e}")))?;
            Ok(started_report(work && self.0.dispatch(ctx)))
        })
    }
    fn drain<'a>(
        &'a self,
        grace: std::time::Duration,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + 'a>> {
        Box::pin(self.0.drain(grace))
    }
}

// ---------------------------------------------------------------------------
// Composition
// ---------------------------------------------------------------------------

/// Bind the standard job dispatch table — every accepted `(name,
/// version)` a worker may claim. Split out so tests embedders can extend
/// rather than rewrite.
pub fn standard_jobs(registry: Arc<DbRegistry>) -> JobBook {
    standard_jobs_with_media(
        registry,
        crate::media::MediaBackend::from_env().ok().map(Arc::new),
        None,
    )
}

pub fn standard_jobs_with_media(
    registry: Arc<DbRegistry>,
    media: Option<Arc<crate::media::MediaBackend>>,
    data_dir: Option<std::path::PathBuf>,
) -> JobBook {
    standard_jobs_with_media_and_host(registry, media, data_dir, None)
}

/// Explicit trusted host for embeddings/tests that do not run the service
/// executable. Production always reuses its own extraction-only entrypoint.
pub fn standard_jobs_with_media_and_host(
    registry: Arc<DbRegistry>,
    media: Option<Arc<crate::media::MediaBackend>>,
    data_dir: Option<std::path::PathBuf>,
    trusted_parser_host: Option<std::path::PathBuf>,
) -> JobBook {
    jobs_book(
        registry,
        media,
        data_dir,
        trusted_parser_host,
        Arc::new(RefusingAdapter(enterprise::REFUSE_UNBOUND)),
    )
}

/// The standard dispatch table with evals bound to `eval`.
fn jobs_book(
    registry: Arc<DbRegistry>,
    media: Option<Arc<crate::media::MediaBackend>>,
    data_dir: Option<std::path::PathBuf>,
    trusted_parser_host: Option<std::path::PathBuf>,
    eval: Arc<dyn ModelAdapter>,
) -> JobBook {
    // `enterprise::register_handlers` still owns the lane's exact
    // registrations — we lift the two bound handlers into ctx-free
    // factories (`StaticJob`), keeping one source of truth for the
    // (name, version) contract.
    let mut reg = Registry::default();
    let metering_registry = registry.clone();
    enterprise::register_handlers(&mut reg, registry, eval);
    let mut book = JobBook::default();
    for (name, version) in [
        (
            enterprise::handler::AUTOMATION_RUN,
            enterprise::handler::VERSION_V1,
        ),
        (
            enterprise::handler::EVAL_RUN,
            enterprise::handler::VERSION_V1,
        ),
    ] {
        let handler = reg
            .resolve(name, version)
            .unwrap_or_else(|| panic!("enterprise handler {name}@{version}"));
        book.register(name, version, Arc::new(StaticJob(handler)));
    }
    // ctx-bound handlers: bound per claimed row under that row's own
    // freshly-resolved entity authority.
    book.register(
        revenue::BILLING_EXECUTE_HANDLER,
        revenue::HANDLER_V1,
        Arc::new(CtxJob(|ctx: &ResolvedExecutionContext| {
            Arc::new(revenue::jobs::BillingExecuteHandler::new(ctx.clone())) as Arc<dyn JobHandler>
        })),
    );
    book.register(
        revenue::RECOGNITION_EXECUTE_HANDLER,
        revenue::HANDLER_V1,
        Arc::new(CtxJob(|ctx: &ResolvedExecutionContext| {
            Arc::new(revenue::jobs::RecognitionExecuteHandler::new(ctx.clone()))
                as Arc<dyn JobHandler>
        })),
    );
    book.register(
        projects::recurring::GENERATE_HANDLER,
        projects::recurring::GENERATE_HANDLER_VERSION,
        Arc::new(CtxJob(|ctx: &ResolvedExecutionContext| {
            Arc::new(projects::jobs::RecurringGenerateHandler::new(ctx.clone()))
                as Arc<dyn JobHandler>
        })),
    );
    if let Some(media) = media {
        book.register(
            crate::finance::evidence::document::EXTRACT_HANDLER,
            1,
            Arc::new(CtxJob(move |ctx: &ResolvedExecutionContext| {
                Arc::new(
                    crate::finance::evidence::document::ExtractHandler::new(
                        ctx.clone(),
                        media.clone(),
                        data_dir.clone(),
                    )
                    .with_parser_host(trusted_parser_host.clone())
                    .with_metering(Some(metering_registry.clone())),
                ) as Arc<dyn JobHandler>
            })),
        );
    }
    book
}

/// The standard inbox dispatch table — connector-assigned handler names.
pub fn standard_inbox(registry: Arc<DbRegistry>) -> InboxBook {
    let mut book = InboxBook::default();
    book.register(
        "intercompany.v1",
        Arc::new(CtxInbox(move |ctx: &ResolvedExecutionContext| {
            Arc::new(intercompany::IcInbox::new(registry.clone(), ctx.clone()))
                as Arc<dyn InboxHandler>
        })),
    );
    book
}

/// Compose the standard worker host: every supported handler type,
/// channel, connector posture, and lane, under the given host config.
/// `disabled_connectors` is the operator kill-switch — named connectors
/// dispatch to a parked provider truthfully rather than calling out.
pub fn standard_host(
    registry: Arc<DbRegistry>,
    cfg: host::HostConfig,
    disabled_connectors: &[String],
) -> host::WorkerHost {
    standard_host_with_agent_runs(
        registry,
        cfg,
        disabled_connectors,
        AgentRunSettings::DEFAULT,
    )
}

/// [`standard_host`] with the triggered-run lane's limits given (the
/// `core-worker` binary validates them from the environment at boot). This
/// is the hosted composition, so evals bind from the worker's environment
/// and lease ([`eval_adapter_for`]).
pub fn standard_host_with_agent_runs(
    registry: Arc<DbRegistry>,
    cfg: host::HostConfig,
    disabled_connectors: &[String],
    agent_runs: AgentRunSettings,
) -> host::WorkerHost {
    let media = crate::media::MediaBackend::from_env().ok().map(Arc::new);
    let jobs = jobs_book(
        registry.clone(),
        media.clone(),
        None,
        None,
        eval_adapter_from_env(cfg.claim.lease_ms, registry.clone()),
    );
    let runner = Arc::new(RunnerEngine::new(
        registry.clone(),
        media.clone(),
        Fanout::default(),
    ));
    compose_host(
        registry,
        cfg,
        disabled_connectors,
        jobs,
        runner,
        agent_runs,
        media,
    )
}

/// Local runtimes pin their media backend and model data directory; inherited
/// hosted-storage variables must never redirect extraction outside the local vault.
pub fn standard_host_with_media(
    registry: Arc<DbRegistry>,
    cfg: host::HostConfig,
    disabled_connectors: &[String],
    media: Arc<crate::media::MediaBackend>,
    data_dir: Option<std::path::PathBuf>,
) -> host::WorkerHost {
    let jobs = standard_jobs_with_media(registry.clone(), Some(media.clone()), data_dir);
    let runner = Arc::new(RunnerEngine::new(
        registry.clone(),
        Some(media.clone()),
        Fanout::default(),
    ));
    compose_host(
        registry,
        cfg,
        disabled_connectors,
        jobs,
        runner,
        AgentRunSettings::DEFAULT,
        Some(media),
    )
}

/// [`standard_host`] with the run engine given: the test seam for a scripted
/// provider (`RunnerEngine::with_lm`). The triggered-run lane drives exactly
/// this engine.
pub fn standard_host_with_runner(
    registry: Arc<DbRegistry>,
    cfg: host::HostConfig,
    disabled_connectors: &[String],
    runner: Arc<RunnerEngine>,
    agent_runs: AgentRunSettings,
) -> host::WorkerHost {
    let jobs = standard_jobs(registry.clone());
    let media = crate::media::MediaBackend::from_env().ok().map(Arc::new);
    compose_host(
        registry,
        cfg,
        disabled_connectors,
        jobs,
        runner,
        agent_runs,
        media,
    )
}

fn compose_host(
    registry: Arc<DbRegistry>,
    cfg: host::HostConfig,
    disabled_connectors: &[String],
    jobs: JobBook,
    runner: Arc<RunnerEngine>,
    agent_runs: AgentRunSettings,
    media: Option<Arc<crate::media::MediaBackend>>,
) -> host::WorkerHost {
    let mut builder = host::WorkerHost::builder(registry.clone(), cfg)
        .jobs(jobs)
        .inbox(standard_inbox(registry.clone()))
        // "intercompany" is the only registered outbox adapter — events
        // on channels with no adapter stay PENDING truthfully rather
        // than being claimed and parked.
        .outbox_channel(
            intercompany::types::CHANNEL,
            Arc::new(VersionedOutboxAdapter {
                inner: Arc::new(intercompany::IcTransport::new(registry.clone())),
                max_contract_version: 1,
            }),
        )
        .lane(Arc::new(AutomationsDue))
        .lane(Arc::new(RevenueScheduleScan))
        .lane(Arc::new(RecurringScan))
        .lane(Arc::new(ReceivablesDunning))
        .lane(Arc::new(BankingImports))
        .lane(Arc::new(MigrationBackfill))
        .lane(Arc::new(FirmClientSummaries))
        .lane(Arc::new(AiRecordsPurge))
        .lane(Arc::new(WorkspaceExports {
            registry: registry.clone(),
            media: media.clone(),
            beside: Beside::new("workspace.exports", 2),
        }))
        .lane(Arc::new(ClientImports {
            registry: registry.clone(),
            media,
            beside: Beside::new("setup.imports", 2),
        }))
        .lane(Arc::new(WebhookDeliveries(
            crate::enterprise::webhooks::Courier::new(
                registry.clone(),
                Arc::new(crate::enterprise::webhooks::PublicHttps),
            ),
        )))
        .lane(Arc::new(AgentRuns::new(registry, runner, &agent_runs)));
    for connector in disabled_connectors {
        builder = builder.disabled_connector(connector);
    }
    builder.build()
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALLOWED: &str = "6f1c1d1e-6f0e-4bb5-9c1c-1e8f3b0b6a01";
    const ALSO: &str = "0b2f8c6a-31d4-4a7e-8f0e-2d9c7a5b4e13";

    #[test]
    fn evals_stay_unbound_unless_the_flag_is_on() {
        for off in [
            None,
            Some(""),
            Some("  "),
            Some("0"),
            Some("false"),
            Some("off"),
            Some("no"),
            Some("enabled"),
        ] {
            assert_eq!(
                eval_adapter_for(off, Some(ALLOWED), 600_000),
                EvalBinding::Unbound,
                "{off:?}"
            );
        }
        for on in ["1", "true", "TRUE", " yes ", "On"] {
            assert!(
                matches!(
                    eval_adapter_for(Some(on), Some(ALLOWED), 600_000),
                    EvalBinding::Live(_)
                ),
                "{on}"
            );
        }
    }

    #[test]
    fn a_live_worker_needs_the_minimum_lease() {
        assert_eq!(
            eval_adapter_for(Some("1"), Some(ALLOWED), 30_000),
            EvalBinding::Refusing(enterprise::REFUSE_LEASE_TOO_SHORT)
        );
        assert_eq!(
            eval_adapter_for(
                Some("1"),
                Some(ALLOWED),
                enterprise::EVAL_MIN_LIVE_LEASE_MS - 1
            ),
            EvalBinding::Refusing(enterprise::REFUSE_LEASE_TOO_SHORT)
        );
        assert!(matches!(
            eval_adapter_for(Some("1"), Some(ALLOWED), enterprise::EVAL_MIN_LIVE_LEASE_MS),
            EvalBinding::Live(_)
        ));
        // The lease check comes first, so a bad allowlist on a short lease
        // still names the lease.
        assert_eq!(
            eval_adapter_for(Some("1"), Some("nope"), 30_000),
            EvalBinding::Refusing(enterprise::REFUSE_LEASE_TOO_SHORT)
        );
    }

    #[test]
    fn the_allowlist_is_a_uuid_csv() {
        let lease = enterprise::EVAL_MIN_LIVE_LEASE_MS;
        for empty in [None, Some(""), Some("   ")] {
            assert_eq!(
                eval_adapter_for(Some("1"), empty, lease),
                EvalBinding::Live(HashSet::new()),
                "{empty:?}"
            );
        }
        let both: HashSet<uuid::Uuid> =
            [ALLOWED, ALSO].iter().map(|s| s.parse().unwrap()).collect();
        assert_eq!(
            eval_adapter_for(Some("1"), Some(&format!(" {ALLOWED} , {ALSO} ")), lease),
            EvalBinding::Live(both)
        );
        for invalid in [
            "not-a-uuid".to_string(),
            format!("{ALLOWED},"),
            format!("{ALLOWED},,{ALSO}"),
            format!("{ALLOWED};{ALSO}"),
        ] {
            assert_eq!(
                eval_adapter_for(Some("1"), Some(&invalid), lease),
                EvalBinding::Refusing(enterprise::REFUSE_TENANTS_INVALID),
                "{invalid}"
            );
        }
    }
}
