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
//!   `projects.recurring.scan`, `banking.import.process`,
//!   `migration.backfill.batch`, `agent.run` (the conversation lane that
//!   runs every model turn of a triggered agent run). Self-claiming lanes
//!   (banking, migration, agent.run) own their job names — those rows are
//!   never in the JobBook's claim allowlist, so the generic dispatcher
//!   cannot steal them.

use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use crate::config::AgentRunSettings;
use crate::copilot::conversations::fanout::Fanout;
use crate::copilot::conversations::lane::AgentRuns;
use crate::copilot::conversations::runner::RunnerEngine;
use crate::db::DbRegistry;
use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::context::values::AccountingDate;
use crate::finance::copilot::enterprise::{self, EvalCaseRow, ModelAdapter, ModelResponse};
use crate::finance::{banking, intercompany, migration, projects, revenue};

use super::host;
use super::worker::{
    CtxInbox, CtxJob, InboxBook, InboxHandler, JobBook, JobHandler, Registry, StaticJob,
    VersionedOutboxAdapter,
};
use super::{ClaimSpec, JobsError};

// ---------------------------------------------------------------------------
// The eval adapter seam — no provider-backed ModelAdapter exists in-tree
// yet, so the composition binds an explicit "unbound" adapter: eval jobs
// park truthfully (permanent FEATURE_UNAVAILABLE `eval_model_unbound`) in
// dead-letters instead of silently skipping or half-executing.
// ---------------------------------------------------------------------------

struct UnboundModelAdapter;

impl ModelAdapter for UnboundModelAdapter {
    fn evaluate<'a>(
        &'a self,
        _case: &'a EvalCaseRow,
        _model: &'a str,
        _max_tokens: i64,
    ) -> std::pin::Pin<
        Box<
            dyn std::future::Future<Output = Result<ModelResponse, enterprise::EnterpriseError>>
                + Send
                + 'a,
        >,
    > {
        Box::pin(async {
            Err(enterprise::EnterpriseError::feature_unavailable(
                "eval_model_unbound",
            ))
        })
    }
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
        let spec = revenue::ScanSpec {
            contract_id: None,
            kind: "ALL".into(),
            as_of: AccountingDate::from_naive(chrono::Utc::now().date_naive()),
            enqueue: true,
        };
        let idem = format!(
            "worker:revenue-scan:{}:{}",
            ctx.entity_id(),
            chrono::Utc::now().format("%Y-%m-%d")
        );
        Box::pin(async move {
            revenue::service::scan_schedule(registry, ctx, &idem, spec)
                .await
                .map_err(|e| JobsError::dependency(format!("revenue_scan:{e:?}")))?;
            Ok(host::LaneReport {
                processed: 1,
                completed: 1,
                detail: Some("scanned".into()),
                ..Default::default()
            })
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
        let spec = projects::RecurringScanSpec {
            template_id: None,
            as_of: AccountingDate::from_naive(chrono::Utc::now().date_naive()),
            enqueue: true,
        };
        let idem = format!(
            "worker:recurring-scan:{}:{}",
            ctx.entity_id(),
            chrono::Utc::now().format("%Y-%m-%d")
        );
        Box::pin(async move {
            projects::service::scan_recurring(registry, ctx, &idem, spec)
                .await
                .map_err(|e| JobsError::dependency(format!("recurring_scan:{e:?}")))?;
            Ok(host::LaneReport {
                processed: 1,
                completed: 1,
                detail: Some("scanned".into()),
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
    // `enterprise::register_handlers` still owns the lane's exact
    // registrations — we lift the two bound handlers into ctx-free
    // factories (`StaticJob`), keeping one source of truth for the
    // (name, version) contract.
    let mut reg = Registry::default();
    enterprise::register_handlers(&mut reg, registry, Arc::new(UnboundModelAdapter));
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
                    .with_parser_host(trusted_parser_host.clone()),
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
/// `core-worker` binary validates them from the environment at boot).
pub fn standard_host_with_agent_runs(
    registry: Arc<DbRegistry>,
    cfg: host::HostConfig,
    disabled_connectors: &[String],
    agent_runs: AgentRunSettings,
) -> host::WorkerHost {
    let media = crate::media::MediaBackend::from_env().ok().map(Arc::new);
    let jobs = standard_jobs_with_media(registry.clone(), media.clone(), None);
    let runner = Arc::new(RunnerEngine::new(
        registry.clone(),
        media,
        Fanout::default(),
    ));
    compose_host(registry, cfg, disabled_connectors, jobs, runner, agent_runs)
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
        Some(media),
        Fanout::default(),
    ));
    compose_host(
        registry,
        cfg,
        disabled_connectors,
        jobs,
        runner,
        AgentRunSettings::DEFAULT,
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
    compose_host(registry, cfg, disabled_connectors, jobs, runner, agent_runs)
}

fn compose_host(
    registry: Arc<DbRegistry>,
    cfg: host::HostConfig,
    disabled_connectors: &[String],
    jobs: JobBook,
    runner: Arc<RunnerEngine>,
    agent_runs: AgentRunSettings,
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
        .lane(Arc::new(BankingImports))
        .lane(Arc::new(MigrationBackfill))
        .lane(Arc::new(AgentRuns::new(registry, runner, &agent_runs)));
    for connector in disabled_connectors {
        builder = builder.disabled_connector(connector);
    }
    builder.build()
}
