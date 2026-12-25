//! `core-worker` — the supervised finance worker process (HC05).
//!
//! One process, env-only config (same `GLOBAL_CATALOG_*`/`TENANT_POOL_*`
//! as `core`), driven by `FINANCE_WORKER_*` settings
//! (`config::WorkerSettings`). It composes every accepted handler/lane
//! into one [`jobs::WorkerHost`], then runs the supervised loop until
//! SIGTERM/SIGINT — at which point it stops claiming, finishes the
//! in-flight row, stamps STOPPED heartbeats, and exits. Rows already
//! leased carry their committed leases for the successor to reclaim.
//! Triggered agent runs (`agent.run`) are the exception: they run in the
//! background of a pass, so a stopping process (and `--once`) waits up to
//! `FINANCE_AGENT_RUN_DRAIN_SECS` for them and then fails what is still
//! running as `interrupted`, finalising its jobs, before it exits.
//!
//! Modes:
//!   `core-worker`                   — the supervised loop
//!   `core-worker --once`            — one pass over all served tenants
//!   `core-worker --check-readiness` — per-tenant probe → JSON, exit 0
//!     only when every served tenant has a recent RUNNING beat at the
//!     expected schema epoch.
//!   `core-worker --enrol-existing`  — one-off backfill: gives this worker's
//!     principal a membership on every ACTIVE entity that has no row for it
//!     (narrowed by `FINANCE_WORKER_TENANTS`), prints `{"enrolled":N}`. New
//!     entities are enrolled at provisioning when the API process is given
//!     the same `FINANCE_WORKER_PRINCIPAL_ID`.
//!   `core-worker --register-principal` — DEV ONLY (needs `CORE_DEV_AUTH=1`):
//!     idempotently maps the seed tenant to an entity, ensures a dev owner,
//!     registers the `dev-worker` service principal and prints its UUID for
//!     `FINANCE_WORKER_PRINCIPAL_ID`. Needs none of the `FINANCE_WORKER_*` envs.
//!
//! Email: queued documents go out through the mail gateway on each pass. With
//! `INBOUND_EMAIL_AUTHSERV_ID` set, each pass also first reads waiting mail (at
//! most once per `INBOUND_EMAIL_POLL_SECS`) and registers verified senders'
//! attachments.
//!
//! Fleet topology (deployment contract — `hc05-worker-host.md`):
//! one or more `core-worker` replicas share one fleet
//! `service_principals` row; claims are `FOR UPDATE SKIP LOCKED` +
//! fencing, so replicas may race claims safely — a reclaimed row
//! rejects the dead owner's finalize (`lease_lost`).

use std::sync::Arc;

use core_lib::config::{AgentRunSettings, InboundEmailSettings, Settings, WorkerSettings};
use core_lib::db::{self, DbRegistry};
use core_lib::finance::jobs::{self, host};

// ---------------------------------------------------------------------------
// Composition — every supported handler type, channel, connector, lane
// lives in `jobs::compose::standard_host` (shared with the embedded
// local/desktop runtime). This binary only maps env config → HostConfig.
// ---------------------------------------------------------------------------

fn compose(
    registry: Arc<DbRegistry>,
    ws: &WorkerSettings,
    agent_runs: AgentRunSettings,
) -> host::WorkerHost {
    let cfg = host::HostConfig {
        worker_id: ws.worker_id.clone(),
        principal: ws.principal_id,
        poll_ms: ws.poll_ms,
        claim: jobs::ClaimSpec {
            worker: ws.worker_id.clone(),
            limit: ws.claim_limit,
            lease_ms: ws.lease_ms,
            max_inflight: ws.max_inflight,
        },
        heartbeat_ms: ws.heartbeat_ms,
        tenant_refresh_ms: ws.tenant_refresh_ms,
        tenant_allowlist: ws.tenant_allowlist.clone(),
        schema_epoch: host::WORKER_SCHEMA_EPOCH,
    };
    jobs::standard_host_with_agent_runs(registry, cfg, &ws.disabled_connectors, agent_runs)
}

/// Email-in (`INBOUND_EMAIL_*`): the pass source reading the mail gateway, or
/// `None` when email-in is off. It needs the media backend (attachments are
/// stored there) and a fleet that serves every tenant: one shared mailbox
/// cannot be split by a tenant allowlist, so the two together refuse to start.
fn inbound_email(
    settings: Option<InboundEmailSettings>,
    ws: &WorkerSettings,
) -> Result<Option<Arc<dyn host::PassSource>>, String> {
    use core_lib::finance::evidence::inbound_email::connector;
    use core_lib::finance::integrations::mail_gateway::Gateway;
    let Some(settings) = settings else {
        return Ok(None);
    };
    if ws.tenant_allowlist.is_some() {
        return Err(
            "INBOUND_EMAIL_AUTHSERV_ID cannot be combined with FINANCE_WORKER_TENANTS: \
             one shared mailbox must be read by a fleet that serves every tenant"
                .into(),
        );
    }
    let backend = core_lib::media::MediaBackend::from_env()
        .map_err(|e| format!("email-in needs the media backend: {e}"))?;
    let media_cap = core_lib::media::backend::max_bytes().map_err(|e| e.to_string())?;
    let policy = connector::IntakePolicy::new(
        settings.address,
        settings.authserv_id,
        std::time::Duration::from_secs(settings.poll_secs),
        media_cap,
    );
    Ok(Some(Arc::new(connector::InboundMail::new(
        Arc::new(Gateway::new()),
        Arc::new(backend),
        policy,
    ))))
}

// ---------------------------------------------------------------------------
// Modes
// ---------------------------------------------------------------------------

/// `--check-readiness`: per-tenant probe — the worker must be able to
/// reach every served tenant AND find a fresh RUNNING beat at the
/// expected epoch. Exit 0 only when every served plane is ready; a fleet
/// with no membership reports `no_scopes` and exits 2.
async fn check_readiness(registry: &DbRegistry, ws: &WorkerSettings) -> i32 {
    let scopes = match host::discover_scopes(registry, ws.principal_id).await {
        Ok(s) => s,
        Err(e) => {
            println!("{{\"ready\":false,\"reason\":\"scope_discovery:{e}\"}}");
            return 2;
        }
    };
    let tenants = host::tenant_scopes(&scopes, &ws.tenant_allowlist);
    if tenants.is_empty() {
        println!("{{\"ready\":false,\"reason\":\"no_scopes\"}}");
        return 2;
    }
    let mut all_ready = true;
    let mut out = Vec::new();
    for t in &tenants {
        let ctx = match core_lib::finance::authorization::resolve_worker(
            registry,
            ws.principal_id,
            t.tenant_id,
            &core_lib::finance::authorization::RequestSelection {
                entity_id: Some(t.entities[0]),
                book_id: None,
                correlation_id: Some("readiness-probe".into()),
                causation_id: None,
            },
        )
        .await
        {
            Ok(c) => c,
            Err(e) => {
                all_ready = false;
                out.push(format!(
                    "{{\"tenant_id\":\"{}\",\"ready\":false,\"reason\":\"authority_unresolved:{e}\"}}",
                    t.tenant_id
                ));
                continue;
            }
        };
        let target = match core_lib::finance::authorization::open_routing_target(
            registry,
            ctx.route(),
        )
        .await
        {
            Ok(t) => t,
            Err(e) => {
                all_ready = false;
                out.push(format!(
                    "{{\"tenant_id\":\"{}\",\"ready\":false,\"reason\":\"routing:{e}\"}}",
                    t.tenant_id
                ));
                continue;
            }
        };
        let max_age_ms = ws.ready_max_age_ms;
        let verdict = core_lib::db::routing::with_tenant_connection(registry, target, move |tx| {
            Box::pin(
                async move { host::readiness(tx, host::WORKER_SCHEMA_EPOCH, max_age_ms).await },
            )
        })
        .await;
        match verdict {
            Ok(r) => {
                if !r.ready {
                    all_ready = false;
                }
                out.push(format!(
                    "{{\"tenant_id\":\"{}\",\"ready\":{},\"reason\":\"{}\",\"beats\":{}}}",
                    t.tenant_id,
                    r.ready,
                    r.reason,
                    r.beats.len()
                ));
            }
            Err(e) => {
                all_ready = false;
                out.push(format!(
                    "{{\"tenant_id\":\"{}\",\"ready\":false,\"reason\":\"probe:{e}\"}}",
                    t.tenant_id
                ));
            }
        }
    }
    println!("{{\"ready\":{all_ready},\"tenants\":[{}]}}", out.join(","));
    if all_ready {
        0
    } else {
        2
    }
}

/// Dev bootstrap for the worker's service principal (see module docs). Mirrors
/// `local::embedded::local_worker_principal`, minus the embedded-only parts.
async fn register_dev_principal(
    registry: &DbRegistry,
    tenant_id: uuid::Uuid,
) -> Result<uuid::Uuid, String> {
    use sea_orm::{ConnectionTrait, DbBackend, Statement, TransactionTrait};
    let st = |sql: &str, v: Vec<sea_orm::Value>| {
        Statement::from_sql_and_values(DbBackend::Postgres, sql, v)
    };
    let e = |what: &str, err: &dyn std::fmt::Display| format!("{what}: {err}");

    let schema: String = registry
        .catalog
        .query_one(st(
            "SELECT target_schema_name FROM global_catalog.tenants WHERE id=$1::uuid",
            vec![tenant_id.to_string().into()],
        ))
        .await
        .map_err(|x| e("tenant lookup", &x))?
        .and_then(|r| r.try_get::<String>("", "target_schema_name").ok())
        .ok_or("seed tenant has no schema")?;
    let safe =
        core_lib::identifiers::assert_safe_schema_name(&schema).map_err(|x| e("schema", &x))?;
    // The seed schema carries no workspace_preferences row; the entity profile
    // seed needs one or the entity maps PROVISIONING and nothing can register.
    let conn = registry
        .dedicated_tenant_pool_connection()
        .await
        .map_err(|x| e("tenant pool", &x))?;
    let tx = conn.begin().await.map_err(|x| e("tx", &x))?;
    tx.execute_unprepared(&format!("SET LOCAL search_path TO \"{safe}\", public"))
        .await
        .map_err(|x| e("search_path", &x))?;
    tx.execute_unprepared(
        "INSERT INTO workspace_preferences (base_currency,country,fiscal_year_start_month,business_type) \
         VALUES ('INR','IN',1,'service') ON CONFLICT (singleton) DO NOTHING",
    )
    .await
    .map_err(|x| e("prefs", &x))?;
    tx.commit().await.map_err(|x| e("prefs commit", &x))?;

    let mapped = core_lib::finance::identity::map_existing_tenant(registry, tenant_id)
        .await
        .map_err(|x| e("entity map", &x))?;
    let owner =
        uuid::Uuid::parse_str(core_lib::local::LOCAL_USER_ID).map_err(|x| e("owner id", &x))?;
    registry
        .catalog
        .execute(st(
            "INSERT INTO global_catalog.users (id,email,password_hash,first_name,last_name) \
             VALUES ($1,'dev-owner@local.invalid','!dev-no-login','Dev','Owner') ON CONFLICT (id) DO NOTHING",
            vec![owner.into()],
        ))
        .await
        .map_err(|x| e("owner user", &x))?;
    registry
        .catalog
        .execute(st(
            "INSERT INTO global_catalog.entity_memberships (entity_id,user_id,role,granted_scopes) \
             SELECT $1,$2,'COMPANY_OWNER'::global_catalog.user_role,$3 \
             WHERE NOT EXISTS (SELECT 1 FROM global_catalog.entity_memberships WHERE entity_id=$1 AND user_id=$2)",
            vec![mapped.entity_id.into(), owner.into(), core_lib::local::local_scopes().into()],
        ))
        .await
        .map_err(|x| e("owner membership", &x))?;

    if let Some(row) = registry
        .catalog
        .query_one(st(
            "SELECT id::text AS id FROM global_catalog.service_principals \
             WHERE entity_id=$1 AND display_name='dev-worker' AND status='ACTIVE' ORDER BY created_at LIMIT 1",
            vec![mapped.entity_id.into()],
        ))
        .await
        .map_err(|x| e("principal lookup", &x))?
    {
        let raw: String = row.try_get("", "id").map_err(|x| e("principal decode", &x))?;
        return uuid::Uuid::parse_str(&raw).map_err(|x| e("principal uuid", &x));
    }
    core_lib::finance::identity::register_service_principal(
        registry,
        owner,
        mapped.entity_id,
        "dev-worker",
        &core_lib::local::local_scopes(),
        "dev://compose-worker",
        None,
    )
    .await
    .map(|p| p.id)
    .map_err(|x| e("principal register", &x))
}

fn main() {
    if let Some(code) = core_lib::document_process::maybe_run_worker() {
        std::process::exit(code);
    }
    run();
}

#[tokio::main]
async fn run() {
    // Logs go to stderr so the stdout contracts (principal id, readiness JSON,
    // --once summaries) stay machine-readable.
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "core=info,tower=info".into()),
        )
        .init();

    core_lib::ocr::log_boot_status("core-worker");

    // Optional AI field suggestions use the same configured dsir provider.
    let _ = core_lib::copilot::lm::bind_from_env_lenient().await;

    let args: Vec<String> = std::env::args().collect();
    let once = args.iter().any(|a| a == "--once");
    let readiness = args.iter().any(|a| a == "--check-readiness");
    let enrol = args.iter().any(|a| a == "--enrol-existing");

    let register = args.iter().any(|a| a == "--register-principal");
    let settings = Settings::from_env().unwrap_or_else(|e| {
        eprintln!("core-worker config: {e}");
        std::process::exit(2);
    });
    if register {
        if std::env::var("CORE_DEV_AUTH").as_deref() != Ok("1") {
            eprintln!("core-worker: --register-principal is dev-only; set CORE_DEV_AUTH=1");
            std::process::exit(2);
        }
        let registry = DbRegistry::from_settings(&settings)
            .await
            .unwrap_or_else(|e| {
                eprintln!("core-worker registry: {e}");
                std::process::exit(2);
            });
        let boot = db::bootstrap(&registry).await.unwrap_or_else(|e| {
            eprintln!("core-worker bootstrap: {e}");
            std::process::exit(2);
        });
        match register_dev_principal(&registry, boot.tenant_id).await {
            Ok(id) => println!("{id}"),
            Err(e) => {
                eprintln!("core-worker register-principal: {e}");
                std::process::exit(1);
            }
        }
        return;
    }
    let worker_settings = WorkerSettings::from_env().unwrap_or_else(|e| {
        eprintln!("core-worker config: {e}");
        std::process::exit(2);
    });
    let agent_runs = AgentRunSettings::from_env().unwrap_or_else(|e| {
        eprintln!("core-worker config: {e}");
        std::process::exit(2);
    });
    let email_in = InboundEmailSettings::from_env()
        .map_err(|e| e.to_string())
        .and_then(|s| inbound_email(s, &worker_settings))
        .unwrap_or_else(|e| {
            eprintln!("core-worker config: {e}");
            std::process::exit(2);
        });
    let registry = DbRegistry::from_settings(&settings)
        .await
        .unwrap_or_else(|e| {
            eprintln!("core-worker registry: {e}");
            std::process::exit(2);
        });
    db::bootstrap(&registry).await.unwrap_or_else(|e| {
        eprintln!("core-worker bootstrap: {e}");
        std::process::exit(2);
    });
    // Automation turns, document reading and evals are recorded like the rest.
    core_lib::ai_records::observer::install(&registry);
    let registry = Arc::new(registry);

    if readiness {
        std::process::exit(check_readiness(&registry, &worker_settings).await);
    }

    if enrol {
        match core_lib::finance::identity::enrol_service_principal_everywhere(
            &registry,
            worker_settings.principal_id,
            worker_settings.tenant_allowlist.as_deref(),
        )
        .await
        {
            Ok(added) => println!("{{\"enrolled\":{added}}}"),
            Err(e) => {
                eprintln!("core-worker enrol-existing: {e}");
                std::process::exit(1);
            }
        }
        return;
    }

    // Use the admin-managed default AI provider (DB default > environment):
    // one refresh now, then, for the long-running loop only, a poller that
    // adopts later changes. Not reached by --check-readiness/--register-principal.
    let mut lm_stamp = None;
    core_lib::admin::lm_sync::sync_once(&registry, &mut lm_stamp).await;

    let mut host = compose(registry.clone(), &worker_settings, agent_runs);
    if let Some(source) = email_in {
        host = host.with_source(source);
    }
    // Queued documents go out through the mail gateway, when one is configured.
    host = host.with_source(Arc::new(
        core_lib::finance::integrations::mail_gateway::DeliveryPass::new(
            core_lib::finance::jobs::types::ClaimSpec {
                worker: worker_settings.worker_id.clone(),
                limit: worker_settings.claim_limit,
                lease_ms: worker_settings.lease_ms,
                max_inflight: worker_settings.max_inflight,
            },
        ),
    ));
    if let Err(e) = host.validate() {
        eprintln!("core-worker config: {e}");
        std::process::exit(2);
    }

    if once {
        let passed = host.run_pass().await;
        // A pass hands triggered agent runs to the lane and returns; give them
        // the grace period, then end what is left visibly, before exiting.
        host.drain(agent_runs.drain()).await;
        match passed {
            Ok(pass) => {
                for t in &pass.tenants {
                    println!(
                        "tenant={} entities={} jobs.claimed={} inbox.claimed={} effects.claimed={} skipped={}",
                        t.tenant_id,
                        t.entities,
                        t.jobs.claimed,
                        t.inbox.claimed,
                        t.effects.claimed,
                        t.skipped.as_deref().unwrap_or("none"),
                    );
                }
                for (name, report) in &pass.sources {
                    println!(
                        "source={name} fetched={} settled={} deferred={} {}",
                        report.processed,
                        report.completed,
                        report.failed,
                        report.detail.as_deref().unwrap_or("")
                    );
                }
                for line in &pass.source_errors {
                    println!("source.error={line}");
                }
                if pass.tenants.is_empty() {
                    println!(
                        "core-worker: no served tenants (principal has no ACTIVE memberships)"
                    );
                }
            }
            Err(e) => {
                eprintln!("core-worker pass: {e}");
                std::process::exit(1);
            }
        }
        return;
    }

    let _lm_sync =
        core_lib::admin::lm_sync::spawn_platform_lm_sync_from(registry.clone(), lm_stamp);

    // The supervised loop: run until SIGTERM/SIGINT flips the token.
    let handle = host.spawn();
    let token = handle.token();
    tokio::spawn(async move {
        let mut sigterm = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .expect("SIGTERM handler");
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = sigterm.recv() => {}
        }
        token.shutdown();
    });
    match handle.join_and_drain(agent_runs.drain()).await {
        Ok(summary) => {
            println!(
                "core-worker stopped: passes={} tenants_served={}",
                summary.passes, summary.tenants_served
            );
        }
        Err(e) => {
            eprintln!("core-worker: {e}");
            std::process::exit(1);
        }
    }
}
