//! `core-worker` — the supervised finance worker process (HC05).
//!
//! One process, env-only config (same `GLOBAL_CATALOG_*`/`TENANT_POOL_*`
//! as `core`), driven by `FINANCE_WORKER_*` settings
//! (`config::WorkerSettings`). It composes every accepted handler/lane
//! into one [`jobs::WorkerHost`], then runs the supervised loop until
//! SIGTERM/SIGINT — at which point it stops claiming, finishes the
//! in-flight row, stamps STOPPED heartbeats, and exits. Rows already
//! leased carry their committed leases for the successor to reclaim.
//!
//! Modes:
//!   `core-worker`                   — the supervised loop
//!   `core-worker --once`            — one pass over all served tenants
//!   `core-worker --check-readiness` — per-tenant probe → JSON, exit 0
//!     only when every served tenant has a recent RUNNING beat at the
//!     expected schema epoch.
//!
//! Fleet topology (deployment contract — `hc05-worker-host.md`):
//! one or more `core-worker` replicas share one fleet
//! `service_principals` row; claims are `FOR UPDATE SKIP LOCKED` +
//! fencing, so replicas may race claims safely — a reclaimed row
//! rejects the dead owner's finalize (`lease_lost`).

use std::sync::Arc;

use core_lib::config::{Settings, WorkerSettings};
use core_lib::db::{self, DbRegistry};
use core_lib::finance::jobs::{self, host};

// ---------------------------------------------------------------------------
// Composition — every supported handler type, channel, connector, lane
// lives in `jobs::compose::standard_host` (shared with the embedded
// local/desktop runtime). This binary only maps env config → HostConfig.
// ---------------------------------------------------------------------------

fn compose(registry: Arc<DbRegistry>, ws: &WorkerSettings) -> host::WorkerHost {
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
    jobs::standard_host(registry, cfg, &ws.disabled_connectors)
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

fn main() {
    if let Some(code) = core_lib::document_process::maybe_run_worker() {
        std::process::exit(code);
    }
    run();
}

#[tokio::main]
async fn run() {
    // Optional AI field suggestions use the same configured dsir provider.
    let _ = core_lib::copilot::lm::bind_from_env_lenient().await;

    let args: Vec<String> = std::env::args().collect();
    let once = args.iter().any(|a| a == "--once");
    let readiness = args.iter().any(|a| a == "--check-readiness");

    let settings = Settings::from_env().unwrap_or_else(|e| {
        eprintln!("core-worker config: {e}");
        std::process::exit(2);
    });
    let worker_settings = WorkerSettings::from_env().unwrap_or_else(|e| {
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
    let registry = Arc::new(registry);

    if readiness {
        std::process::exit(check_readiness(&registry, &worker_settings).await);
    }

    let host = compose(registry.clone(), &worker_settings);
    if let Err(e) = host.validate() {
        eprintln!("core-worker config: {e}");
        std::process::exit(2);
    }

    if once {
        match host.run_pass().await {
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
    match handle.join().await {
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
