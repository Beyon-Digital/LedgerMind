//! P08 real-Postgres proofs for the jobs substrate (handoff §7): the
//! transactional outbox, the deduping inbox, the leased job queue, the
//! §7.3 external-effect chain, and the dead-letter sink.
//!
//! Module wiring: the controller adds `pub mod jobs;` to
//! `apps/core/src/finance/mod.rs` at integration (registration.md §1).
//! This suite `#[path]`-includes the module's leaf files under an inline
//! `mod jobs` so `crate::`/`super::` resolution lands on the same concrete
//! items the post-wiring build sees — the tested bytes are identical. The
//! DDL executed here is `include_str!`'d by `jobs/ddl.rs` — byte-identical
//! to the proposed tenant_template migration.
//!
//! No sleeps: races use `RaceGate`, lock visibility uses dedicated
//! connections, and retry eligibility is proven by manipulating `due_at`
//! (deterministic time travel) rather than waiting on the clock. A `0ms`
//! lease is the deterministic crash-reclaim probe.

mod common;
mod finance_harness;

use std::collections::HashSet;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

// ---- crate-path shims for the #[path]-included files ---------------------
mod db {
    pub use core_lib::db::*;
}
mod errors {
    pub use core_lib::errors::*;
}
mod finance {
    pub mod authorization {
        pub use core_lib::finance::authorization::*;
    }
    pub mod commands {
        pub use core_lib::finance::commands::*;
    }
    pub mod context {
        pub use core_lib::finance::context::*;
    }
}

#[allow(dead_code)]
#[path = "../../src/finance/jobs/ddl.rs"]
mod ddl;
#[allow(dead_code)]
#[path = "../../src/finance/jobs/dead.rs"]
mod dead;
#[allow(dead_code)]
#[path = "../../src/finance/jobs/digest.rs"]
mod digest;
#[allow(dead_code)]
#[path = "../../src/finance/jobs/effects.rs"]
mod effects;
#[allow(dead_code)]
#[path = "../../src/finance/jobs/error.rs"]
mod error;
#[allow(dead_code)]
#[path = "../../src/finance/jobs/inbox.rs"]
mod inbox;
#[allow(dead_code)]
#[path = "../../src/finance/jobs/outbox.rs"]
mod outbox;
#[allow(dead_code)]
#[path = "../../src/finance/jobs/queue.rs"]
mod queue;
#[allow(dead_code)]
#[path = "../../src/finance/jobs/rowutil.rs"]
mod rowutil;
#[allow(dead_code)]
#[path = "../../src/finance/jobs/types.rs"]
mod types;
#[allow(dead_code)]
#[path = "../../src/finance/jobs/worker.rs"]
mod worker;

use error::JobsError;
use types::{
    ClaimSpec, DeliveryRow, EffectState, ExternalEffectRow, Failure, FailureClass, FinalizeKind,
    InboxRow, InboxState, JobRow, JobState, RecordOutcome,
};
use worker::{
    drain_outbox_once, drive_effects_once, process_inbox_once, run_jobs_once, EffectOutcome,
    InboxHandler, JobHandler, OutboxAdapter, Registry,
};

use sea_orm::{ConnectionTrait, DatabaseTransaction, Statement};
use uuid::Uuid;

use core_lib::finance::{authorization, context, identity};
use core_lib::workspaces::OWNER_SCOPES;
use finance_harness::barriers::RaceGate;
use finance_harness::failpoints::terminate_backend;
use finance_harness::fixtures::{FinanceHarness, TenantFixture};

fn skip() -> bool {
    common::docker_tests_disabled()
}

// ---------------------------------------------------------------------------
// fixture — pool tenant, P05 catalog + owner, entity + book, P06 kernel DDL
// (needed when a command UoW stages substrate rows), and the P08 DDL.
// ---------------------------------------------------------------------------

struct Fx {
    harness: FinanceHarness,
    tenant: TenantFixture,
    entity_id: Uuid,
    book_id: Uuid,
    owner_ctx: authorization::ResolvedExecutionContext,
}

async fn fixture(label: &str) -> Option<Fx> {
    let harness = FinanceHarness::boot(label).await?;
    let tenant = harness.pool_tenant(label).await;

    harness
        .registry
        .catalog
        .execute_unprepared(authorization::ddl::CATALOG_DDL)
        .await
        .expect("P05 catalog ddl");

    let pool = harness.pool_conn().await;
    pool.execute_unprepared(&format!(
        "INSERT INTO {} (base_currency,country,fiscal_year_start_month,business_type) \
         VALUES ('USD','US',1,'service')",
        tenant.table("workspace_preferences")
    ))
    .await
    .expect("workspace preferences seed");

    let owner = Uuid::new_v4();
    catalog_insert_user(&harness, owner).await;
    catalog_assign(
        &harness,
        owner,
        tenant.tenant_id,
        "COMPANY_OWNER",
        &scopes_sql(OWNER_SCOPES),
    )
    .await;

    let mapped = identity::map_existing_tenant(&harness.registry, tenant.tenant_id)
        .await
        .expect("map tenant");

    // Book + kernel DDL + substrate DDL share one schema-scoped tx.
    let ht = harness.begin_tx(&tenant).await;
    let book = context::provision_primary_book(&ht.tx, mapped.entity_id, "GL", "General ledger")
        .await
        .expect("primary book");
    ht.exec(core_lib::finance::commands::ddl::TENANT_DDL)
        .await
        .expect("kernel ddl");
    ht.exec(ddl::JOBS_TENANT_DDL).await.expect("jobs ddl");
    ht.commit().await.expect("fixture ddl commit");

    let owner_ctx = authorization::resolve_rest(
        &harness.registry,
        &tenant.ctx(&owner.to_string()),
        &authorization::RequestSelection {
            entity_id: Some(mapped.entity_id),
            book_id: Some(book.id),
            correlation_id: Some("corr-p08".into()),
            causation_id: None,
        },
    )
    .await
    .expect("owner ctx");

    Some(Fx {
        harness,
        tenant,
        entity_id: mapped.entity_id,
        book_id: book.id,
        owner_ctx,
    })
}

async fn catalog_insert_user(h: &FinanceHarness, user: Uuid) {
    h.registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.users (id,email,password_hash,first_name,last_name) \
             VALUES ('{user}','{user}@jobs.test','!external-auth','','') \
             ON CONFLICT (id) DO NOTHING"
        ))
        .await
        .unwrap();
}

async fn catalog_assign(h: &FinanceHarness, user: Uuid, tenant: Uuid, role: &str, scopes: &str) {
    h.registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.tenant_assignments \
             (user_id,tenant_id,assigned_role,granted_scopes) \
             VALUES ('{user}','{tenant}','{role}',{scopes})"
        ))
        .await
        .unwrap();
}

fn scopes_sql(scopes: &[&str]) -> String {
    format!(
        "ARRAY[{}]::text[]",
        scopes
            .iter()
            .map(|s| format!("'{s}'"))
            .collect::<Vec<_>>()
            .join(",")
    )
}

async fn count_rows(fx: &Fx, table: &str, extra_where: &str) -> i64 {
    let pool = fx.harness.pool_conn().await;
    let row = pool
        .query_one(Statement::from_string(
            sea_orm::DbBackend::Postgres,
            format!(
                "SELECT COUNT(*)::text AS n FROM {} {extra_where}",
                fx.tenant.table(table)
            ),
        ))
        .await
        .expect("count")
        .expect("row");
    row.try_get::<String>("", "n").unwrap().parse().unwrap()
}

/// Deterministic time-travel: make a row immediately re-eligible by moving
/// its `due_at` into the past — never a sleep.
async fn make_due(fx: &Fx, table: &str, pk: &str, id: Uuid) {
    let pool = fx.harness.pool_conn().await;
    pool.execute_unprepared(&format!(
        "UPDATE {} SET due_at = NOW() - INTERVAL '1s' WHERE {pk} = '{id}'",
        fx.tenant.table(table)
    ))
    .await
    .expect("make due");
}

fn spec(worker: &str, limit: i64) -> ClaimSpec {
    ClaimSpec {
        worker: worker.into(),
        limit,
        lease_ms: 60_000,
        max_inflight: 64,
    }
}

fn expired_spec(worker: &str, limit: i64) -> ClaimSpec {
    ClaimSpec {
        worker: worker.into(),
        limit,
        lease_ms: 0,
        max_inflight: 64,
    }
}

fn new_job(fx: &Fx, dedupe_key: &str) -> queue::NewJob {
    queue::NewJob {
        handler: "test.handler".into(),
        handler_version: 1,
        dedupe_key: dedupe_key.into(),
        input: serde_json::json!({"marker": dedupe_key}),
        entity_id: fx.entity_id,
        book_id: Some(fx.book_id),
        command_id: None,
        effect_id: None,
        due_at: None,
        max_attempts: 3,
        correlation_id: None,
        causation_id: None,
    }
}

fn new_event(fx: &Fx, key: &str) -> outbox::NewOutboxEvent {
    outbox::NewOutboxEvent {
        event_key: key.into(),
        event_type: "test.event".into(),
        contract_version: 1,
        command_id: None,
        effect_id: None,
        entity_id: fx.entity_id,
        aggregate_kind: Some("test".into()),
        aggregate_id: None,
        aggregate_version: None,
        payload: serde_json::json!({"key": key}),
        payload_ref: None,
        available_at: None,
        channels: vec!["default".into()],
        max_attempts: 3,
    }
}

fn new_effect(fx: &Fx, key: &str, idempotent: bool) -> effects::NewExternalEffect {
    effects::NewExternalEffect {
        execution_key: key.into(),
        connector: "payments.stub".into(),
        operation: "submit".into(),
        contract_version: 1,
        entity_id: fx.entity_id,
        command_id: None,
        command_effect_id: None,
        destination: serde_json::json!({"url": "https://provider.stub/pay"}),
        payload: serde_json::json!({"amount": "10.0000"}),
        provider_idempotency_key: format!("prov-{key}"),
        idempotent,
        approved: true,
        approval_ref: Some("bound:test".into()),
        max_attempts: 3,
        correlation_id: None,
    }
}

fn new_inbox(fx: &Fx, connector: &str, ext_id: &str, marker: &str) -> inbox::NewInboxMessage {
    inbox::NewInboxMessage {
        connector_id: connector.into(),
        external_event_id: ext_id.into(),
        payload: serde_json::json!({"marker": marker}),
        payload_ref: None,
        handler: Some("test.consumer".into()),
        entity_id: Some(fx.entity_id),
        correlation_id: None,
        max_attempts: 3,
    }
}

// ---------------------------------------------------------------------------
// stubs — adapters/handlers live at the boundary; the substrate never does
// external I/O itself.
// ---------------------------------------------------------------------------

struct OkAdapter {
    calls: Arc<AtomicUsize>,
}
impl OutboxAdapter for OkAdapter {
    fn deliver<'a>(
        &'a self,
        _delivery: &'a DeliveryRow,
    ) -> Pin<Box<dyn Future<Output = Result<Option<serde_json::Value>, Failure>> + Send + 'a>> {
        Box::pin(async move {
            self.calls.fetch_add(1, Ordering::SeqCst);
            Ok(Some(serde_json::json!({"delivered": true})))
        })
    }
}

struct ConfirmAdapter {
    calls: Arc<AtomicUsize>,
}
impl worker::EffectAdapter for ConfirmAdapter {
    fn dispatch<'a>(
        &'a self,
        _effect: &'a ExternalEffectRow,
    ) -> Pin<Box<dyn Future<Output = EffectOutcome> + Send + 'a>> {
        Box::pin(async move {
            self.calls.fetch_add(1, Ordering::SeqCst);
            EffectOutcome::Confirmed {
                provider_ref: Some("provider:ok".into()),
                evidence: Some(serde_json::json!({"settled": true})),
            }
        })
    }
}

struct CountingJob {
    calls: Arc<AtomicUsize>,
}
impl JobHandler for CountingJob {
    fn handle<'c>(
        &'c self,
        _tx: &'c DatabaseTransaction,
        job: &'c JobRow,
    ) -> Pin<Box<dyn Future<Output = Result<serde_json::Value, Failure>> + Send + 'c>> {
        Box::pin(async move {
            self.calls.fetch_add(1, Ordering::SeqCst);
            Ok(serde_json::json!({"done": job.job_id.to_string()}))
        })
    }
}

struct CountingInbox {
    calls: Arc<AtomicUsize>,
}
impl InboxHandler for CountingInbox {
    fn handle<'c>(
        &'c self,
        _tx: &'c DatabaseTransaction,
        message: &'c InboxRow,
    ) -> Pin<Box<dyn Future<Output = Result<serde_json::Value, Failure>> + Send + 'c>> {
        Box::pin(async move {
            self.calls.fetch_add(1, Ordering::SeqCst);
            Ok(serde_json::json!({"consumed": message.external_event_id}))
        })
    }
}

// ---------------------------------------------------------------------------
// Outbox inside the command UoW (§7.1 — atomic with the command outcome)
// ---------------------------------------------------------------------------

/// A committed UoW writes the outbox event + delivery rows atomically — a
/// crash between commit and publish cannot lose the transport intent
/// because it *is* the commit.
#[tokio::test]
async fn outbox_stages_atomically_inside_command_uow() {
    if skip() {
        return;
    }
    let fx = fixture("p08-uow-outbox").await.expect("fixture");
    let tenant_id = fx.tenant.tenant_id;
    let entity = fx.entity_id;

    let env = command_envelope(&fx, "k-uow-outbox");
    let outcome = core_lib::finance::commands::uow::execute(
        &fx.harness.registry,
        &fx.owner_ctx,
        env,
        staging_handler(tenant_id, entity),
    )
    .await
    .expect("uow");

    use core_lib::finance::commands::uow::Execution;
    let Execution::Committed { receipt, .. } = outcome else {
        panic!("fresh key commits")
    };
    assert_eq!(receipt.state.as_str(), "SUCCEEDED");
    assert_eq!(count_rows(&fx, "outbox_events", "").await, 1);
    assert_eq!(count_rows(&fx, "outbox_deliveries", "").await, 1);
    assert_eq!(count_rows(&fx, "jobs", "").await, 1);
}

/// A mid-UoW failure rolls the outbox/job rows back with the business
/// writes — no partial transport state.
#[tokio::test]
async fn rolled_back_uow_leaves_no_substrate_rows() {
    if skip() {
        return;
    }
    let fx = fixture("p08-uow-rollback").await.expect("fixture");
    let tenant_id = fx.tenant.tenant_id;
    let entity = fx.entity_id;

    let err = core_lib::finance::commands::uow::execute(
        &fx.harness.registry,
        &fx.owner_ctx,
        command_envelope(&fx, "k-uow-rollback"),
        staging_then_failing_handler(tenant_id, entity),
    )
    .await
    .unwrap_err();
    assert_eq!(err.code(), "DEPENDENCY_UNAVAILABLE");
    assert_eq!(count_rows(&fx, "outbox_events", "").await, 0);
    assert_eq!(count_rows(&fx, "outbox_deliveries", "").await, 0);
    assert_eq!(count_rows(&fx, "jobs", "").await, 0);
}

type HandlerFut<'c> = Pin<
    Box<
        dyn Future<
                Output = Result<
                    core_lib::finance::commands::types::HandlerOutcome,
                    core_lib::finance::commands::error::CommandError,
                >,
            > + Send
            + 'c,
    >,
>;
type UowHandler = dyn for<'c> FnOnce(
        &'c DatabaseTransaction,
        core_lib::finance::commands::uow::Invocation,
    ) -> HandlerFut<'c>
    + Send;

/// Handler that stages one outbox event + one job inside the UoW — the
/// substrate writes share the command's commit.
fn staging_handler(tenant_id: Uuid, entity_id: Uuid) -> Box<UowHandler> {
    Box::new(move |tx, inv| {
        Box::pin(async move {
            outbox::stage(
                tx,
                &outbox::NewOutboxEvent {
                    event_key: format!("{}:out", inv.command_id),
                    command_id: Some(inv.command_id),
                    entity_id,
                    ..new_event_unchecked(entity_id, "evt")
                },
            )
            .await
            .map_err(|e| {
                core_lib::finance::commands::error::CommandError::dependency(e.to_string())
            })?;
            queue::enqueue(
                tx,
                &tenant_id,
                &queue::NewJob {
                    dedupe_key: format!("{}:job", inv.command_id),
                    command_id: Some(inv.command_id),
                    entity_id,
                    ..new_job_unchecked(entity_id, "ignored")
                },
            )
            .await
            .map_err(|e| {
                core_lib::finance::commands::error::CommandError::dependency(e.to_string())
            })?;
            Ok(core_lib::finance::commands::uow::succeeded(
                serde_json::json!({"staged": true}),
                vec![],
                vec![],
            ))
        })
    })
}

fn staging_then_failing_handler(tenant_id: Uuid, entity_id: Uuid) -> Box<UowHandler> {
    Box::new(move |tx, inv| {
        Box::pin(async move {
            outbox::stage(
                tx,
                &outbox::NewOutboxEvent {
                    event_key: format!("{}:out", inv.command_id),
                    entity_id,
                    ..new_event_unchecked(entity_id, "evt")
                },
            )
            .await
            .map_err(|e| {
                core_lib::finance::commands::error::CommandError::dependency(e.to_string())
            })?;
            let _ = queue::enqueue(
                tx,
                &tenant_id,
                &queue::NewJob {
                    dedupe_key: format!("{}:job", inv.command_id),
                    entity_id,
                    ..new_job_unchecked(entity_id, "ignored")
                },
            )
            .await;
            Err(
                core_lib::finance::commands::error::CommandError::dependency(
                    "injected_after_staging",
                ),
            )
        })
    })
}

fn new_event_unchecked(entity: Uuid, key: &str) -> outbox::NewOutboxEvent {
    outbox::NewOutboxEvent {
        event_key: key.into(),
        event_type: "test.event".into(),
        contract_version: 1,
        command_id: None,
        effect_id: None,
        entity_id: entity,
        aggregate_kind: None,
        aggregate_id: None,
        aggregate_version: None,
        payload: serde_json::json!({}),
        payload_ref: None,
        available_at: None,
        channels: vec!["default".into()],
        max_attempts: 3,
    }
}

fn new_job_unchecked(entity: Uuid, key: &str) -> queue::NewJob {
    queue::NewJob {
        handler: "test.handler".into(),
        handler_version: 1,
        dedupe_key: key.into(),
        input: serde_json::json!({}),
        entity_id: entity,
        book_id: None,
        command_id: None,
        effect_id: None,
        due_at: None,
        max_attempts: 3,
        correlation_id: None,
        causation_id: None,
    }
}

fn command_envelope(fx: &Fx, key: &str) -> core_lib::finance::commands::envelope::CommandEnvelope {
    core_lib::finance::commands::envelope::CommandEnvelope {
        // Mapped, capability-free probe op — LM-PAR-02 authority rejects
        // unmapped operations at the boundary, so the staging probe uses a
        // real registered type that carries no capability/claim contract.
        command_type: "workflow.preview.create".into(),
        contract_version: 1,
        idempotency_key: key.into(),
        entity_id: fx.entity_id,
        book_id: Some(fx.book_id),
        target: None,
        payload: serde_json::json!({"note": key}),
        source_refs: vec![],
        correlation_id: None,
        causation_id: None,
        approval_id: None,
        policy_revision: None,
        claim_id: None,
        posting: None,
    }
}

// ---------------------------------------------------------------------------
// Leased jobs — claim discipline, dedupe, reclaim, fencing
// ---------------------------------------------------------------------------

/// Two workers racing one queue claim disjoint sets — `FOR UPDATE SKIP
/// LOCKED` guarantees no double-execution.
#[tokio::test]
async fn competing_workers_claim_disjoint_jobs() {
    if skip() {
        return;
    }
    let fx = fixture("p08-race").await.expect("fixture");
    for i in 0..8 {
        enqueue_scoped(&fx, &new_job(&fx, &format!("race-{i}"))).await;
    }

    let gate = RaceGate::new(3);
    let (a, b) = {
        let g1 = gate.clone();
        let g2 = gate.clone();
        let registry = fx.harness.registry.clone();
        let registry_b = registry.clone();
        let tenant_ctx = fx.tenant.ctx("worker-a");
        let tenant_ctx_b = fx.tenant.ctx("worker-b");
        let j1 = tokio::spawn(async move {
            g1.wait().await;
            claim_jobs(&registry, &tenant_ctx, &spec("worker-a", 8)).await
        });
        let j2 = tokio::spawn(async move {
            g2.wait().await;
            claim_jobs(&registry_b, &tenant_ctx_b, &spec("worker-b", 8)).await
        });
        gate.wait().await;
        (j1.await.unwrap(), j2.await.unwrap())
    };
    let ids_a: HashSet<_> = a.iter().map(|j| j.job_id).collect();
    let ids_b: HashSet<_> = b.iter().map(|j| j.job_id).collect();
    assert!(
        ids_a.is_disjoint(&ids_b),
        "SKIP LOCKED keeps claims disjoint"
    );
    assert_eq!(ids_a.len() + ids_b.len(), 8);
}

/// `max_inflight` caps live leases across workers — the per-tenant
/// fairness bound (§7.2).
#[tokio::test]
async fn max_inflight_bounds_live_leases() {
    if skip() {
        return;
    }
    let fx = fixture("p08-fair").await.expect("fixture");
    for i in 0..5 {
        enqueue_scoped(&fx, &new_job(&fx, &format!("fair-{i}"))).await;
    }
    let first = claim_scoped(
        &fx,
        &ClaimSpec {
            worker: "w-1".into(),
            limit: 8,
            lease_ms: 60_000,
            max_inflight: 2,
        },
    )
    .await;
    assert_eq!(first.len(), 2);
    // The same cap binds the next worker — the queue refuses new leases.
    let second = claim_scoped(
        &fx,
        &ClaimSpec {
            worker: "w-2".into(),
            limit: 8,
            lease_ms: 60_000,
            max_inflight: 2,
        },
    )
    .await;
    assert_eq!(second.len(), 0);
}

/// An expired lease is reclaimed: the dead owner's fenced write misses,
/// the live owner's lands (§7.2 — fenced updates carry owner+fencing).
#[tokio::test]
async fn expired_lease_reclaims_and_fencing_blocks_dead_owner() {
    if skip() {
        return;
    }
    let fx = fixture("p08-reclaim").await.expect("fixture");
    enqueue_scoped(&fx, &new_job(&fx, "reclaim")).await;

    // Worker A claims a lease that is already expired — the deterministic
    // crash probe.
    let dead_claim = claim_scoped(&fx, &expired_spec("worker-a", 1)).await;
    assert_eq!(dead_claim.len(), 1);
    let dead_lease = dead_claim[0].lease(0);
    assert_eq!(dead_lease.owner, "worker-a");

    // Worker B reclaims the same row — fencing advanced.
    let live_claim = claim_scoped(&fx, &spec("worker-b", 8)).await;
    assert_eq!(live_claim.len(), 1);
    let live_lease = live_claim[0].lease(60_000);
    assert_eq!(live_lease.owner, "worker-b");
    assert!(live_lease.fencing > dead_lease.fencing);

    // The dead owner cannot overwrite the new owner's result.
    let err = scoped_tx(&fx, move |tx| {
        let lease = dead_lease.clone();
        Box::pin(async move {
            queue::complete(
                tx,
                dead_claim[0].job_id,
                &lease,
                serde_json::json!({"zombie": true}),
            )
            .await
        })
    })
    .await
    .unwrap_err();
    assert_eq!(err.code(), "VERSION_CONFLICT");
    assert!(err.reason().starts_with("lease_lost:jobs:"));

    let live_id = live_claim[0].job_id;
    scoped_tx(&fx, move |tx| {
        let id = live_id;
        let lease = live_lease.clone();
        Box::pin(async move { queue::complete(tx, id, &lease, serde_json::json!({})).await })
    })
    .await
    .expect("live owner finalizes");

    let row = get_job(&fx, live_id).await;
    assert_eq!(row.state, JobState::Succeeded);
}

/// A backend killed mid-finalize leaves the lease committed-and-expired —
/// the next worker reclaims and completes; no work is lost or duplicated
/// (§7.2 crash recovery).
#[tokio::test]
async fn killed_backend_mid_finalize_reclaims_the_job() {
    if skip() {
        return;
    }
    let fx = fixture("p08-kill").await.expect("fixture");
    enqueue_scoped(&fx, &new_job(&fx, "kill")).await;

    // A claims with an already-expired lease (committed), opens a second
    // backend, and dies inside the finalize write before commit.
    let claim = claim_scoped(&fx, &expired_spec("worker-a", 1)).await;
    assert_eq!(claim.len(), 1);
    let job_id = claim[0].job_id;
    let lease = claim[0].lease(0);

    let work = fx.harness.begin_tx(&fx.tenant).await;
    // The fenced write executes but never commits — the backend dies.
    queue::complete(&work.tx, job_id, &lease, serde_json::json!({"x": 1}))
        .await
        .expect("finalize write issues");
    terminate_backend(&fx.harness.pool_conn().await, work.pid)
        .await
        .expect("terminate backend");
    drop(work);

    // B reclaims — the row was never lost.
    let reclaim = claim_scoped(&fx, &spec("worker-b", 8)).await;
    assert_eq!(reclaim.len(), 1);
    let live_lease = reclaim[0].lease(60_000);
    scoped_tx(&fx, move |tx| {
        let lease = live_lease.clone();
        Box::pin(async move { queue::complete(tx, job_id, &lease, serde_json::json!({})).await })
    })
    .await
    .expect("surviving worker finalizes");
    let row = get_job(&fx, job_id).await;
    assert_eq!(row.state, JobState::Succeeded);
    assert_eq!(count_rows(&fx, "jobs", "").await, 1);
}

/// Retryable failures reschedule with backoff (attempts recorded, state
/// back to QUEUED, `due_at` pushed out) until `max_attempts` exhausts —
/// then the job dead-letters durably, emits `substrate.dead_lettered` on
/// `workitems`, and is never claimable again.
#[tokio::test]
async fn retry_then_dead_letter_and_workitem_event() {
    if skip() {
        return;
    }
    let fx = fixture("p08-poison").await.expect("fixture");
    let mut j = new_job(&fx, "poison");
    j.max_attempts = 2;
    enqueue_scoped(&fx, &j).await;

    let claim = claim_scoped(&fx, &spec("w-poison", 1)).await;
    let job = claim[0].clone();
    let lease = job.lease(60_000);

    // Attempt 1 — retryable: back to QUEUED behind backoff.
    let kind = scoped_tx(&fx, move |tx| {
        let lease = lease.clone();
        Box::pin(async move {
            queue::fail(
                tx,
                job.job_id,
                &lease,
                &Failure {
                    class: FailureClass::Retryable,
                    code: "DEPENDENCY_UNAVAILABLE".into(),
                    reason: "provider_timeout".into(),
                },
            )
            .await
        })
    })
    .await
    .expect("fail 1");
    assert_eq!(kind, FinalizeKind::RetryScheduled);
    let row = get_job(&fx, job.job_id).await;
    assert_eq!(row.state, JobState::Queued);
    assert_eq!(row.attempts, 1);
    assert!(row.due_at.unwrap() > chrono::Utc::now());
    // Backed off — not claimable until due.
    assert!(claim_scoped(&fx, &spec("w-poison", 8)).await.is_empty());

    // Deterministic time travel — the backoff has elapsed.
    make_due(&fx, "jobs", "job_id", job.job_id).await;
    let second = claim_scoped(&fx, &spec("w-poison", 1)).await;
    assert_eq!(second.len(), 1);
    let lease2 = second[0].lease(60_000);
    let kind = scoped_tx(&fx, move |tx| {
        let lease = lease2.clone();
        Box::pin(async move {
            queue::fail(
                tx,
                job.job_id,
                &lease,
                &Failure {
                    class: FailureClass::Retryable,
                    code: "DEPENDENCY_UNAVAILABLE".into(),
                    reason: "provider_timeout".into(),
                },
            )
            .await
        })
    })
    .await
    .expect("fail 2");
    assert_eq!(kind, FinalizeKind::DeadLettered);

    let row = get_job(&fx, job.job_id).await;
    assert_eq!(row.state, JobState::Dead);
    assert_eq!(row.attempts, 2);
    // Durable dead-letter + the workitems outbox event (P10 seam).
    assert_eq!(
        count_rows(&fx, "dead_letters", "WHERE source_kind='JOB'").await,
        1
    );
    assert_eq!(
        count_rows(
            &fx,
            "outbox_events",
            "WHERE event_type='substrate.dead_lettered'"
        )
        .await,
        1
    );
    assert_eq!(
        count_rows(&fx, "outbox_deliveries", "WHERE channel='workitems'").await,
        1
    );
    // Terminal — never claimable again.
    assert!(claim_scoped(&fx, &spec("w-poison", 8)).await.is_empty());
}

/// A permanent failure dead-letters on the first attempt — poison does not
/// loop.
#[tokio::test]
async fn poison_dead_letters_immediately() {
    if skip() {
        return;
    }
    let fx = fixture("p08-perm").await.expect("fixture");
    enqueue_scoped(&fx, &new_job(&fx, "perm")).await;
    let claim = claim_scoped(&fx, &spec("w-perm", 1)).await;
    let claim_id = claim[0].job_id;
    let lease = claim[0].lease(60_000);
    let kind = scoped_tx(&fx, move |tx| {
        let id = claim_id;
        let lease = lease.clone();
        Box::pin(async move {
            queue::fail(
                tx,
                id,
                &lease,
                &Failure {
                    class: FailureClass::Permanent,
                    code: "VALIDATION_FAILED".into(),
                    reason: "payload_shape".into(),
                },
            )
            .await
        })
    })
    .await
    .expect("fail");
    assert_eq!(kind, FinalizeKind::DeadLettered);
    assert_eq!(get_job(&fx, claim_id).await.state, JobState::Dead);
    assert_eq!(
        count_rows(&fx, "dead_letters", "WHERE reason_code='permanent_failure'").await,
        1
    );
}

/// `run_jobs_once` with an empty registry dead-letters an unregistered
/// handler rather than wedging it or running arbitrary code (§7.2).
#[tokio::test]
async fn unregistered_handler_dead_letters() {
    if skip() {
        return;
    }
    let fx = fixture("p08-unreg").await.expect("fixture");
    enqueue_scoped(&fx, &new_job(&fx, "unreg")).await;

    let registry = Registry::new();
    let report = run_jobs_once(
        &fx.harness.registry,
        &fx.owner_ctx,
        &registry,
        &spec("w-unreg", 8),
    )
    .await
    .expect("run");
    assert_eq!(report.claimed, 1);
    assert_eq!(report.dead_lettered, 1);
    assert_eq!(report.completed, 0);
    let row = count_rows(&fx, "dead_letters", "").await;
    assert_eq!(row, 1);
}

/// `run_jobs_once` end-to-end: claim → handler → SUCCEEDED with a recorded
/// result; no double-execution on a second pass.
#[tokio::test]
async fn run_jobs_once_executes_exactly_once() {
    if skip() {
        return;
    }
    let fx = fixture("p08-run").await.expect("fixture");
    enqueue_scoped(&fx, &new_job(&fx, "once")).await;

    let mut registry = Registry::new();
    let calls = Arc::new(AtomicUsize::new(0));
    registry.register(
        "test.handler",
        1,
        Arc::new(CountingJob {
            calls: calls.clone(),
        }),
    );

    let report = run_jobs_once(
        &fx.harness.registry,
        &fx.owner_ctx,
        &registry,
        &spec("w-1", 8),
    )
    .await
    .expect("pass 1");
    assert_eq!((report.claimed, report.completed), (1, 1));
    let second = run_jobs_once(
        &fx.harness.registry,
        &fx.owner_ctx,
        &registry,
        &spec("w-1", 8),
    )
    .await
    .expect("pass 2");
    assert_eq!(second.claimed, 0);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    let job = get_job(&fx, count_by_dedupe(&fx, "once").await).await;
    assert_eq!(job.state, JobState::Succeeded);
    assert!(job.result.is_some());
    assert!(job.completed_at.is_some());
}

/// The dedupe key is the durable at-least-once knob: re-enqueue dedupes;
/// different bytes under the same key conflict.
#[tokio::test]
async fn enqueue_dedupe_and_digest_conflict() {
    if skip() {
        return;
    }
    let fx = fixture("p08-dedupe").await.expect("fixture");
    let outcome = enqueue_scoped(&fx, &new_job(&fx, "dup")).await;
    assert!(!outcome.deduplicated);
    let again = enqueue_scoped(&fx, &new_job(&fx, "dup")).await;
    assert!(again.deduplicated);
    assert_eq!(again.job_id, outcome.job_id);
    assert_eq!(count_rows(&fx, "jobs", "").await, 1);

    let mut drifted = new_job(&fx, "dup");
    drifted.input = serde_json::json!({"marker": "different"});
    let tenant = fx.tenant.tenant_id;
    let err = scoped_tx(&fx, move |tx| {
        Box::pin(async move { queue::enqueue(tx, &tenant, &drifted).await })
    })
    .await
    .unwrap_err();
    assert_eq!(err.code(), "IDEMPOTENCY_CONFLICT");
    assert_eq!(err.reason(), "job_input_digest_mismatch");
}

/// Pre-claim cancellation prevents dispatch entirely; post-claim the flag
/// records the request — the eventual result stays authoritative (§7.2).
#[tokio::test]
async fn cancellation_pre_and_post_claim() {
    if skip() {
        return;
    }
    let fx = fixture("p08-cancel").await.expect("fixture");
    enqueue_scoped(&fx, &new_job(&fx, "cancel-pre")).await;
    let pre = get_job_by_dedupe(&fx, "cancel-pre").await;
    let state = scoped_tx(&fx, move |tx| {
        Box::pin(async move { queue::request_cancel(tx, pre.job_id).await })
    })
    .await
    .expect("cancel pre");
    assert_eq!(state, JobState::Cancelled);
    assert!(claim_scoped(&fx, &spec("w", 8)).await.is_empty());

    // Post-claim: flag set, recorded result stays authoritative.
    enqueue_scoped(&fx, &new_job(&fx, "cancel-post")).await;
    let claim = claim_scoped(&fx, &spec("w", 1)).await;
    let job = claim[0].clone();
    let state = scoped_tx(&fx, move |tx| {
        Box::pin(async move { queue::request_cancel(tx, job.job_id).await })
    })
    .await
    .expect("cancel post");
    assert_eq!(state, JobState::Leased);
    let lease = job.lease(60_000);
    scoped_tx(&fx, move |tx| {
        let id = job.job_id;
        let lease = lease.clone();
        Box::pin(async move { queue::complete(tx, id, &lease, serde_json::json!({})).await })
    })
    .await
    .expect("lease owner records the outcome");
    let row = get_job(&fx, job.job_id).await;
    assert_eq!(row.state, JobState::Succeeded);
    assert!(row.cancel_requested);
}

// ---------------------------------------------------------------------------
// Inbox — durable dedupe of consumed events
// ---------------------------------------------------------------------------

/// `record` linearizes on (connector, external_event_id): a replay returns
/// the stored row; a digest mismatch under the same id conflicts — never
/// an overwrite (§7.1).
#[tokio::test]
async fn inbox_dedupes_replays_and_rejects_digest_mismatch() {
    if skip() {
        return;
    }
    let fx = fixture("p08-inbox-dedupe").await.expect("fixture");
    let msg = new_inbox(&fx, "connector-a", "evt-1", "v1");
    let outcome = scoped_tx(&fx, move |tx| {
        Box::pin(async move { inbox::record(tx, &msg).await })
    })
    .await
    .expect("record");
    let RecordOutcome::Recorded(first) = outcome else {
        panic!("first record persists")
    };

    // Replay — identical bytes under the same id: the stored row answers.
    let replay_msg = new_inbox(&fx, "connector-a", "evt-1", "v1");
    let replay = scoped_tx(&fx, move |tx| {
        Box::pin(async move { inbox::record(tx, &replay_msg).await })
    })
    .await
    .expect("replay");
    let RecordOutcome::Duplicate(dup) = replay else {
        panic!("replay dedupes")
    };
    assert_eq!(dup.message_id, first.message_id);
    assert_eq!(count_rows(&fx, "inbox_messages", "").await, 1);

    // Digest drift under the same id — a security/error case, never an
    // overwrite.
    let drift_msg = new_inbox(&fx, "connector-a", "evt-1", "v2");
    let err = scoped_tx(&fx, move |tx| {
        Box::pin(async move { inbox::record(tx, &drift_msg).await })
    })
    .await
    .unwrap_err();
    assert_eq!(err.code(), "IDEMPOTENCY_CONFLICT");
    assert_eq!(err.reason(), "inbox_digest_mismatch");
    assert_eq!(count_rows(&fx, "inbox_messages", "").await, 1);
}

/// Claim → process → fenced complete records the receipt; a replayed
/// `record` then returns the PROCESSED row — the event is consumed exactly
/// once.
#[tokio::test]
async fn inbox_process_records_receipt_and_replay_is_deduped() {
    if skip() {
        return;
    }
    let fx = fixture("p08-inbox-once").await.expect("fixture");
    record_scoped(&fx, &new_inbox(&fx, "connector-b", "evt-9", "x")).await;

    let calls = Arc::new(AtomicUsize::new(0));
    let handler: Arc<dyn InboxHandler> = Arc::new(CountingInbox {
        calls: calls.clone(),
    });
    let report = process_inbox_once(
        &fx.harness.registry,
        &fx.owner_ctx,
        &handler,
        &spec("inbox-w", 8),
    )
    .await
    .expect("process");
    assert_eq!((report.claimed, report.completed), (1, 1));
    assert_eq!(calls.load(Ordering::SeqCst), 1);

    let replay_msg = new_inbox(&fx, "connector-b", "evt-9", "x");
    let replay = scoped_tx(&fx, move |tx| {
        Box::pin(async move { inbox::record(tx, &replay_msg).await })
    })
    .await
    .expect("replay");
    let RecordOutcome::Duplicate(row) = replay else {
        panic!("replay dedupes")
    };
    assert_eq!(row.state, InboxState::Processed);
    assert!(row.receipt.is_some());
    assert!(row.processed_at.is_some());

    // Second drain pass — nothing left to process.
    let again = process_inbox_once(
        &fx.harness.registry,
        &fx.owner_ctx,
        &handler,
        &spec("inbox-w", 8),
    )
    .await
    .expect("second pass");
    assert_eq!(again.claimed, 0);
}

/// A poisoned inbound event dead-letters after bounded attempts.
#[tokio::test]
async fn inbox_poison_dead_letters() {
    if skip() {
        return;
    }
    let fx = fixture("p08-inbox-poison").await.expect("fixture");
    record_scoped(&fx, &new_inbox(&fx, "connector-c", "bad", "x")).await;
    let claim = claim_inbox_scoped(&fx, &spec("iw", 1)).await;
    let lease = claim[0].lease(60_000);
    let kind = scoped_tx(&fx, move |tx| {
        let id = claim[0].message_id;
        let lease = lease.clone();
        Box::pin(async move {
            inbox::fail(
                tx,
                id,
                &lease,
                &Failure {
                    class: FailureClass::Permanent,
                    code: "VALIDATION_FAILED".into(),
                    reason: "envelope_shape".into(),
                },
            )
            .await
        })
    })
    .await
    .expect("fail");
    assert_eq!(kind, FinalizeKind::DeadLettered);
    assert_eq!(
        count_rows(&fx, "dead_letters", "WHERE source_kind='INBOX'").await,
        1
    );
}

// ---------------------------------------------------------------------------
// Outbox drain — at-least-once + deduped delivery
// ---------------------------------------------------------------------------

/// Every staged event delivers exactly once end-to-end: claim → adapter →
/// fenced mark_delivered; a second drain pass finds nothing claimable.
#[tokio::test]
async fn outbox_drains_exactly_once() {
    if skip() {
        return;
    }
    let fx = fixture("p08-drain").await.expect("fixture");
    for i in 0..3 {
        stage_scoped(&fx, &new_event(&fx, &format!("evt-{i}"))).await;
    }
    let calls = Arc::new(AtomicUsize::new(0));
    let adapter = OkAdapter {
        calls: calls.clone(),
    };
    let report = drain_outbox_once(
        &fx.harness.registry,
        &fx.owner_ctx,
        &adapter,
        "default",
        &spec("d-1", 8),
    )
    .await
    .expect("drain");
    assert_eq!((report.claimed, report.completed), (3, 3));
    assert_eq!(calls.load(Ordering::SeqCst), 3);
    assert_eq!(
        count_rows(&fx, "outbox_deliveries", "WHERE state='DELIVERED'").await,
        3
    );
    // Second pass — nothing left.
    let again = drain_outbox_once(
        &fx.harness.registry,
        &fx.owner_ctx,
        &adapter,
        "default",
        &spec("d-1", 8),
    )
    .await
    .expect("second drain");
    assert_eq!(again.claimed, 0);
}

/// Delivery retries reschedule behind backoff; exhausted attempts
/// dead-letter durably.
#[tokio::test]
async fn delivery_retries_then_dead_letters() {
    if skip() {
        return;
    }
    let fx = fixture("p08-delivery").await.expect("fixture");
    stage_scoped(&fx, &new_event(&fx, "flaky")).await;

    let claims = claim_deliveries_scoped(&fx, "default", &spec("d-flaky", 1)).await;
    let delivery_id = claims[0].delivery_id;
    let lease = claims[0].lease(60_000);
    let kind = scoped_tx(&fx, move |tx| {
        let id = delivery_id;
        let lease = lease.clone();
        Box::pin(async move {
            outbox::mark_failed(
                tx,
                id,
                &lease,
                &Failure {
                    class: FailureClass::Retryable,
                    code: "DEPENDENCY_UNAVAILABLE".into(),
                    reason: "sink_timeout".into(),
                },
            )
            .await
        })
    })
    .await
    .expect("fail");
    assert_eq!(kind, FinalizeKind::RetryScheduled);
    assert_eq!(
        count_rows(
            &fx,
            "outbox_deliveries",
            "WHERE state='PENDING' AND attempts=1"
        )
        .await,
        1
    );
    // Backed off — not claimable yet.
    assert!(claim_deliveries_scoped(&fx, "default", &spec("d", 8))
        .await
        .is_empty());

    make_due(&fx, "outbox_deliveries", "delivery_id", delivery_id).await;
    let again = claim_deliveries_scoped(&fx, "default", &spec("d2", 1)).await;
    assert_eq!(again.len(), 1);
    let lease2 = again[0].lease(60_000);
    let kind = scoped_tx(&fx, move |tx| {
        let id = delivery_id;
        let lease = lease2.clone();
        Box::pin(async move {
            outbox::mark_failed(
                tx,
                id,
                &lease,
                &Failure {
                    class: FailureClass::Permanent,
                    code: "VALIDATION_FAILED".into(),
                    reason: "endpoint_rejected".into(),
                },
            )
            .await
        })
    })
    .await
    .expect("perm fail");
    assert_eq!(kind, FinalizeKind::DeadLettered);
    assert_eq!(
        count_rows(&fx, "outbox_deliveries", "WHERE state='DEAD'").await,
        1
    );
    assert_eq!(
        count_rows(&fx, "dead_letters", "WHERE source_kind='DELIVERY'").await,
        1
    );
}

/// Channels are independent delivery lifecycles: one event seeds one
/// delivery per channel.
#[tokio::test]
async fn multi_channel_deliveries_are_independent() {
    if skip() {
        return;
    }
    let fx = fixture("p08-channels").await.expect("fixture");
    let mut evt = new_event(&fx, "multi");
    evt.channels = vec!["webhook".into(), "metrics".into()];
    stage_scoped(&fx, &evt).await;
    assert_eq!(count_rows(&fx, "outbox_deliveries", "").await, 2);

    let wh = claim_deliveries_scoped(&fx, "webhook", &spec("w", 8)).await;
    assert_eq!(wh.len(), 1);
    assert_eq!(wh[0].channel, "webhook");
    let m = claim_deliveries_scoped(&fx, "metrics", &spec("w", 8)).await;
    assert_eq!(m.len(), 1);
    assert_eq!(m[0].channel, "metrics");
}

/// Re-staging the same event_key dedupes on identical bytes; different
/// bytes under the same key conflict.
#[tokio::test]
async fn restage_dedupes_and_digest_drift_conflicts() {
    if skip() {
        return;
    }
    let fx = fixture("p08-restage").await.expect("fixture");
    let id1 = stage_scoped(&fx, &new_event(&fx, "same")).await;
    let id2 = stage_scoped(&fx, &new_event(&fx, "same")).await;
    assert_eq!(id1, id2);
    assert_eq!(count_rows(&fx, "outbox_events", "").await, 1);

    let mut drift = new_event(&fx, "same");
    drift.payload = serde_json::json!({"key": "different"});
    let err = scoped_tx(&fx, move |tx| {
        Box::pin(async move { outbox::stage(tx, &drift).await })
    })
    .await
    .unwrap_err();
    assert_eq!(err.code(), "IDEMPOTENCY_CONFLICT");
    assert_eq!(err.reason(), "outbox_payload_digest_mismatch");
}

// ---------------------------------------------------------------------------
// External effects — §7.3 chain, ambiguity, reconciliation
// ---------------------------------------------------------------------------

/// PREPARED→APPROVED→CLAIMED→CONFIRMED: a stub adapter dispatch records
/// the provider reference; a second drive claims nothing — a consumed
/// effect never re-emits.
#[tokio::test]
async fn effect_happy_path_confirms_once() {
    if skip() {
        return;
    }
    let fx = fixture("p08-fx").await.expect("fixture");
    let id = stage_effect_scoped(&fx, &new_effect(&fx, "pay-1", true)).await;

    let calls = Arc::new(AtomicUsize::new(0));
    let adapter = ConfirmAdapter {
        calls: calls.clone(),
    };
    let report = drive_effects_once(&fx.harness.registry, &fx.owner_ctx, &adapter, &spec("d", 8))
        .await
        .expect("drive");
    assert_eq!((report.claimed, report.completed), (1, 1));
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    let row = get_effect(&fx, id).await;
    assert_eq!(row.state, EffectState::Confirmed);
    assert_eq!(row.provider_ref.as_deref(), Some("provider:ok"));

    let second = drive_effects_once(&fx.harness.registry, &fx.owner_ctx, &adapter, &spec("d", 8))
        .await
        .expect("drive 2");
    assert_eq!(second.claimed, 0);
}

/// `stage` is keyed by execution_key: re-staging dedupes on identical
/// digests — a replay of a consumed effect never re-emits (§7.3).
#[tokio::test]
async fn restaged_effect_dedupes_on_execution_key() {
    if skip() {
        return;
    }
    let fx = fixture("p08-fxdedupe").await.expect("fixture");
    let id1 = stage_effect_scoped(&fx, &new_effect(&fx, "dup-fx", true)).await;
    let id2 = stage_effect_scoped(&fx, &new_effect(&fx, "dup-fx", true)).await;
    assert_eq!(id1, id2);
    assert_eq!(count_rows(&fx, "external_effects", "").await, 1);

    let mut drift = new_effect(&fx, "dup-fx", true);
    drift.payload = serde_json::json!({"amount": "99.0000"});
    let err = scoped_tx(&fx, move |tx| {
        Box::pin(async move { effects::stage(tx, &drift).await })
    })
    .await
    .unwrap_err();
    assert_eq!(err.code(), "IDEMPOTENCY_CONFLICT");
    assert_eq!(err.reason(), "effect_digest_mismatch");
}

/// An idempotent effect whose lease expires re-queues under the SAME
/// provider idempotency key — recovery never regenerates it (§7.2/§7.3).
#[tokio::test]
async fn idempotent_effect_reclaims_under_same_provider_key() {
    if skip() {
        return;
    }
    let fx = fixture("p08-fxrecover").await.expect("fixture");
    let id = stage_effect_scoped(&fx, &new_effect(&fx, "recover", true)).await;

    // First claim with an already-expired lease — the worker dies holding it.
    let dead = claim_effects_scoped(&fx, &expired_spec("w-dead", 1)).await;
    assert_eq!(dead.len(), 1);
    let dead_lease = dead[0].lease(0);

    // Reclaim — same row, same provider key, fencing advanced.
    let live = claim_effects_scoped(&fx, &spec("w-live", 8)).await;
    assert_eq!(live.len(), 1);
    let live_lease = live[0].lease(60_000);
    assert_eq!(
        live[0].provider_idempotency_key,
        dead[0].provider_idempotency_key
    );
    assert!(live_lease.fencing > dead_lease.fencing);

    // Dead owner's confirm misses; live owner's lands.
    let err = scoped_tx(&fx, move |tx| {
        let lease = dead_lease.clone();
        Box::pin(async move { effects::confirm(tx, id, &lease, None, None).await })
    })
    .await
    .unwrap_err();
    assert_eq!(err.code(), "VERSION_CONFLICT");
    scoped_tx(&fx, move |tx| {
        let lease = live_lease.clone();
        Box::pin(async move { effects::confirm(tx, id, &lease, Some("p:replayed"), None).await })
    })
    .await
    .expect("live owner confirms");
    assert_eq!(get_effect(&fx, id).await.state, EffectState::Confirmed);
}

/// A non-idempotent effect whose lease expires parks: OUTCOME_UNKNOWN is
/// never claimable; a durable dead-letter carries the ambiguity; only an
/// actor reconcile resolves it (§7.3 — never convert uncertainty into a
/// fresh attempt).
#[tokio::test]
async fn non_idempotent_expired_lease_parks_and_reconciles() {
    if skip() {
        return;
    }
    let fx = fixture("p08-park").await.expect("fixture");
    let id = stage_effect_scoped(&fx, &new_effect(&fx, "park", false)).await;

    let dead = claim_effects_scoped(&fx, &expired_spec("w-dead", 1)).await;
    assert_eq!(dead.len(), 1);

    // The next claim sweeps the expired lease: parks it + writes the
    // actionable record — and returns nothing claimable.
    let empty = claim_effects_scoped(&fx, &spec("w-live", 8)).await;
    assert!(empty.is_empty());
    let row = get_effect(&fx, id).await;
    assert_eq!(row.state, EffectState::OutcomeUnknown);
    assert_eq!(row.reconciliation.as_deref(), Some("PARKED"));
    assert_eq!(
        count_rows(
            &fx,
            "dead_letters",
            "WHERE reason_code='outcome_unknown' AND source_kind='EFFECT'"
        )
        .await,
        1
    );

    // An actor established the provider never ran it — redrive.
    let state = scoped_tx(&fx, move |tx| {
        Box::pin(async move {
            effects::reconcile(tx, id, effects::ReconcileAction::Redrive, "ops:rerun-1").await
        })
    })
    .await
    .expect("redrive");
    assert_eq!(state, EffectState::Approved);
    assert_eq!(
        count_rows(&fx, "dead_letters", "WHERE resolved_at IS NOT NULL").await,
        1
    );

    // Redriven — claimable again under the same provider key.
    let again = claim_effects_scoped(&fx, &spec("w", 8)).await;
    assert_eq!(again.len(), 1);
    assert_eq!(again[0].provider_idempotency_key, "prov-park");
}

/// `report_ambiguous` on a submitted non-idempotent effect parks it —
/// the park is the safe recorded state, not a blind retry.
#[tokio::test]
async fn ambiguous_submit_parks_non_idempotent() {
    if skip() {
        return;
    }
    let fx = fixture("p08-amb").await.expect("fixture");
    let id = stage_effect_scoped(&fx, &new_effect(&fx, "amb", false)).await;
    let claim = claim_effects_scoped(&fx, &spec("w", 1)).await;
    let lease = claim[0].lease(60_000);
    let lease_a = lease.clone();
    scoped_tx(&fx, move |tx| {
        let lease = lease_a;
        Box::pin(async move { effects::mark_submitted(tx, id, &lease, "prov-ref-1").await })
    })
    .await
    .expect("submit");

    let kind = scoped_tx(&fx, move |tx| {
        let lease = lease.clone();
        Box::pin(async move { effects::report_ambiguous(tx, id, &lease, None).await })
    })
    .await
    .expect("ambiguous");
    assert_eq!(kind, FinalizeKind::Parked);
    let row = get_effect(&fx, id).await;
    assert_eq!(row.state, EffectState::OutcomeUnknown);
    assert_eq!(row.provider_ref.as_deref(), Some("prov-ref-1"));
    assert!(claim_effects_scoped(&fx, &spec("w2", 8)).await.is_empty());

    // Reconcile as CONFIRMED — the actor's recorded disposition closes it.
    let state = scoped_tx(&fx, move |tx| {
        Box::pin(async move {
            effects::reconcile(
                tx,
                id,
                effects::ReconcileAction::Confirmed,
                "ops:confirmed-1",
            )
            .await
        })
    })
    .await
    .expect("reconcile");
    assert_eq!(state, EffectState::Confirmed);
    // A second reconcile misses — the state moved.
    let err = scoped_tx(&fx, move |tx| {
        Box::pin(async move {
            effects::reconcile(tx, id, effects::ReconcileAction::Failed, "ops:x").await
        })
    })
    .await
    .unwrap_err();
    assert_eq!(err.code(), "VERSION_CONFLICT");
}

/// An idempotent ambiguous dispatch returns to APPROVED (retryable under
/// the same provider key) rather than parking.
#[tokio::test]
async fn ambiguous_idempotent_redrives_safely() {
    if skip() {
        return;
    }
    let fx = fixture("p08-ambidem").await.expect("fixture");
    let id = stage_effect_scoped(&fx, &new_effect(&fx, "idem", true)).await;
    let claim = claim_effects_scoped(&fx, &spec("w", 1)).await;
    let lease = claim[0].lease(60_000);
    let kind = scoped_tx(&fx, move |tx| {
        let lease = lease.clone();
        Box::pin(async move { effects::report_ambiguous(tx, id, &lease, None).await })
    })
    .await
    .expect("ambiguous");
    assert_eq!(kind, FinalizeKind::RetryScheduled);
    assert_eq!(
        count_rows(&fx, "dead_letters", "").await,
        0,
        "idempotent ambiguity is a retry, not a park"
    );
    make_due(&fx, "external_effects", "effect_id", id).await;
    let again = claim_effects_scoped(&fx, &spec("w2", 8)).await;
    assert_eq!(again.len(), 1);
}

/// Effect cancellation: pre-claim cancels outright; post-claim flags it.
#[tokio::test]
async fn effect_cancellation_semantics() {
    if skip() {
        return;
    }
    let fx = fixture("p08-fxcancel").await.expect("fixture");
    let id = stage_effect_scoped(&fx, &new_effect(&fx, "cancel", true)).await;
    let state = scoped_tx(&fx, move |tx| {
        Box::pin(async move { effects::request_cancel(tx, id, "refund:req-1").await })
    })
    .await
    .expect("cancel");
    assert_eq!(state, EffectState::Cancelled);
    assert!(claim_effects_scoped(&fx, &spec("w", 8)).await.is_empty());
}

// ---------------------------------------------------------------------------
// Dead letters + bounds
// ---------------------------------------------------------------------------

/// Open dead letters are durable, safe-detail records that resolve
/// idempotently.
#[tokio::test]
async fn dead_letters_are_durable_and_resolvable() {
    if skip() {
        return;
    }
    let fx = fixture("p08-dlq").await.expect("fixture");
    enqueue_scoped(&fx, &new_job(&fx, "dlq")).await;
    let claim = claim_scoped(&fx, &spec("w", 1)).await;
    let lease = claim[0].lease(60_000);
    scoped_tx(&fx, move |tx| {
        let id = claim[0].job_id;
        let lease = lease.clone();
        Box::pin(async move {
            queue::fail(
                tx,
                id,
                &lease,
                &Failure {
                    class: FailureClass::Permanent,
                    code: "VALIDATION_FAILED".into(),
                    reason: "poison".into(),
                },
            )
            .await
        })
    })
    .await
    .expect("dead letter");

    let open = scoped_tx(&fx, move |tx| {
        Box::pin(async move { dead::list_open(tx, 10).await })
    })
    .await
    .expect("list");
    assert_eq!(open.len(), 1);
    let entry = &open[0];
    assert_eq!(entry.reason_code, "permanent_failure");
    assert!(entry.action_hints.iter().any(|h| h == "retry"));
    assert!(entry.resolved_at.is_none());

    scoped_tx(&fx, move |tx| {
        let id = entry.dead_letter_id;
        Box::pin(async move { dead::resolve(tx, id, "DISMISSED").await })
    })
    .await
    .expect("resolve");
    assert_eq!(
        count_rows(&fx, "dead_letters", "WHERE resolved_at IS NULL").await,
        0
    );
}

/// Bounded inputs are enforced at the API edge.
#[tokio::test]
async fn claim_and_enqueue_bounds_enforced() {
    if skip() {
        return;
    }
    let fx = fixture("p08-bounds").await.expect("fixture");
    let err = scoped_tx(&fx, move |tx| {
        Box::pin(async move {
            queue::claim(
                tx,
                &ClaimSpec {
                    worker: String::new(),
                    limit: 1,
                    lease_ms: 1000,
                    max_inflight: 1,
                },
            )
            .await
        })
    })
    .await
    .unwrap_err();
    assert_eq!(err.code(), "FORBIDDEN");
    assert_eq!(err.reason(), "worker_bounds");

    let err = scoped_tx(&fx, move |tx| {
        Box::pin(async move {
            queue::claim(
                tx,
                &ClaimSpec {
                    worker: "w".into(),
                    limit: 10_000,
                    lease_ms: 1000,
                    max_inflight: 1,
                },
            )
            .await
        })
    })
    .await
    .unwrap_err();
    assert_eq!(err.code(), "FORBIDDEN");
    assert_eq!(err.reason(), "claim_limit_bounds");
}

// ---------------------------------------------------------------------------
// helpers — each call is one committed tenant transaction
// ---------------------------------------------------------------------------

async fn scoped_tx<T, F>(fx: &Fx, f: F) -> Result<T, JobsError>
where
    T: 'static,
    F: for<'c> FnOnce(
        &'c DatabaseTransaction,
    ) -> Pin<Box<dyn Future<Output = Result<T, JobsError>> + Send + 'c>>,
{
    fx.harness.scoped(&fx.tenant, f).await
}

async fn enqueue_scoped(fx: &Fx, job: &queue::NewJob) -> types::EnqueueOutcome {
    let tenant = fx.tenant.tenant_id;
    let job = job.clone();
    scoped_tx(fx, move |tx| {
        Box::pin(async move { queue::enqueue(tx, &tenant, &job).await })
    })
    .await
    .expect("enqueue")
}

async fn stage_scoped(fx: &Fx, event: &outbox::NewOutboxEvent) -> Uuid {
    let event = event.clone();
    scoped_tx(fx, move |tx| {
        Box::pin(async move { outbox::stage(tx, &event).await })
    })
    .await
    .expect("stage")
}

async fn stage_effect_scoped(fx: &Fx, e: &effects::NewExternalEffect) -> Uuid {
    let e = e.clone();
    scoped_tx(fx, move |tx| {
        Box::pin(async move { effects::stage(tx, &e).await })
    })
    .await
    .expect("stage effect")
}

async fn record_scoped(fx: &Fx, m: &inbox::NewInboxMessage) {
    let m = m.clone();
    scoped_tx(fx, move |tx| {
        Box::pin(async move { inbox::record(tx, &m).await.map(|_| ()) })
    })
    .await
    .expect("record");
}

async fn claim_scoped(fx: &Fx, spec: &ClaimSpec) -> Vec<JobRow> {
    let spec = spec.clone();
    scoped_tx(fx, move |tx| {
        Box::pin(async move { queue::claim(tx, &spec).await })
    })
    .await
    .expect("claim")
}

async fn claim_deliveries_scoped(fx: &Fx, channel: &str, spec: &ClaimSpec) -> Vec<DeliveryRow> {
    let channel = channel.to_string();
    let spec = spec.clone();
    scoped_tx(fx, move |tx| {
        Box::pin(async move { outbox::claim(tx, &channel, &spec).await })
    })
    .await
    .expect("claim deliveries")
}

async fn claim_effects_scoped(fx: &Fx, spec: &ClaimSpec) -> Vec<ExternalEffectRow> {
    let spec = spec.clone();
    scoped_tx(fx, move |tx| {
        Box::pin(async move { effects::claim(tx, &spec).await })
    })
    .await
    .expect("claim effects")
}

async fn claim_inbox_scoped(fx: &Fx, spec: &ClaimSpec) -> Vec<InboxRow> {
    let spec = spec.clone();
    scoped_tx(fx, move |tx| {
        Box::pin(async move { inbox::claim(tx, &spec).await })
    })
    .await
    .expect("claim inbox")
}

/// A claim on a fresh routing connection — the race participants.
async fn claim_jobs(
    registry: &Arc<core_lib::db::DbRegistry>,
    tenant_ctx: &core_lib::auth::TenantContext,
    spec: &ClaimSpec,
) -> Vec<JobRow> {
    use core_lib::db::routing::{resolve_target, with_tenant_connection};
    let target = resolve_target(registry, tenant_ctx).await.expect("target");
    let spec = spec.clone();
    with_tenant_connection(registry, target, move |tx| {
        Box::pin(async move { queue::claim(tx, &spec).await })
    })
    .await
    .expect("race claim")
}

async fn get_job(fx: &Fx, id: Uuid) -> JobRow {
    scoped_tx(fx, move |tx| {
        Box::pin(async move { queue::get(tx, id).await })
    })
    .await
    .expect("get")
    .expect("row")
}

async fn get_job_by_dedupe(fx: &Fx, key: &str) -> JobRow {
    let key = key.to_string();
    scoped_tx(fx, move |tx| {
        Box::pin(async move {
            let row = tx
                .query_one(rowutil::stmt(
                    "SELECT job_id::text AS job_id FROM jobs WHERE dedupe_key = $1",
                    vec![key.into()],
                ))
                .await
                .map_err(JobsError::storage)?
                .ok_or_else(|| JobsError::dependency("missing_job"))?;
            let id: Uuid = row
                .try_get::<String>("", "job_id")?
                .parse()
                .map_err(|_| JobsError::dependency("id"))?;
            queue::get(tx, id)
                .await?
                .ok_or_else(|| JobsError::dependency("missing"))
        })
    })
    .await
    .expect("by dedupe")
}

async fn count_by_dedupe(fx: &Fx, key: &str) -> Uuid {
    get_job_by_dedupe(fx, key).await.job_id
}

async fn get_effect(fx: &Fx, id: Uuid) -> ExternalEffectRow {
    scoped_tx(fx, move |tx| {
        Box::pin(async move { effects::get(tx, id).await })
    })
    .await
    .expect("get")
    .expect("row")
}

// ---------------------------------------------------------------------------
// silo roundtrip — the substrate is tenant-local either way
// ---------------------------------------------------------------------------

/// Silo tenants run the identical queue mechanics through the DSN route.
#[tokio::test]
async fn silo_tenant_jobs_roundtrip() {
    if skip() {
        return;
    }
    let Some(harness) = FinanceHarness::boot("p08-silo").await else {
        return;
    };
    let tenant = harness.silo_tenant("silo").await;

    harness
        .registry
        .catalog
        .execute_unprepared(authorization::ddl::CATALOG_DDL)
        .await
        .expect("catalog ddl");

    let owner = Uuid::new_v4();
    catalog_insert_user(&harness, owner).await;
    catalog_assign(
        &harness,
        owner,
        tenant.tenant_id,
        "COMPANY_OWNER",
        &scopes_sql(OWNER_SCOPES),
    )
    .await;
    let mapped = identity::map_existing_tenant(&harness.registry, tenant.tenant_id)
        .await
        .expect("map silo");

    use sea_orm::TransactionTrait;
    let conn = harness
        .registry
        .silo(tenant.dsn.as_deref().unwrap())
        .await
        .expect("silo conn");
    let tx = conn.begin().await.unwrap();
    tx.execute_unprepared(identity::ddl::TENANT_DDL)
        .await
        .expect("identity ddl");
    context::create_entity_profile(
        &tx,
        &context::NewEntityProfile {
            entity_id: mapped.entity_id,
            display_name: "Silo tenant".into(),
            legal_name: "Silo tenant".into(),
            functional_currency: None,
            accounting_timezone: None,
            profile_kind: None,
            profile_version: None,
            country_pack_version: None,
            migration_state: None,
        },
    )
    .await
    .expect("entity profile");
    let book = context::provision_primary_book(&tx, mapped.entity_id, "GL", "General ledger")
        .await
        .expect("book");
    tx.execute_unprepared(ddl::JOBS_TENANT_DDL)
        .await
        .expect("jobs ddl on public");
    tx.commit().await.unwrap();
    harness
        .registry
        .catalog
        .execute_unprepared(&format!(
            "UPDATE global_catalog.legal_entity_directory SET status='ACTIVE' \
             WHERE entity_id='{}'",
            mapped.entity_id
        ))
        .await
        .expect("activate");

    let ctx = authorization::resolve_rest(
        &harness.registry,
        &tenant.ctx(&owner.to_string()),
        &authorization::RequestSelection {
            entity_id: Some(mapped.entity_id),
            book_id: Some(book.id),
            correlation_id: None,
            causation_id: None,
        },
    )
    .await
    .expect("ctx");

    // Enqueue + drain through the real routing path.
    let job = queue::NewJob {
        dedupe_key: "silo-job".into(),
        input: serde_json::json!({"silo": true}),
        entity_id: mapped.entity_id,
        ..new_job_unchecked(mapped.entity_id, "x")
    };
    let outcome = harness
        .scoped(&tenant, move |tx| {
            Box::pin(async move { queue::enqueue(tx, &tenant.tenant_id, &job).await })
        })
        .await
        .expect("silo enqueue");
    assert!(!outcome.deduplicated);

    let mut registry = Registry::new();
    registry.register(
        "test.handler",
        1,
        Arc::new(CountingJob {
            calls: Arc::new(AtomicUsize::new(0)),
        }),
    );
    let report = run_jobs_once(&harness.registry, &ctx, &registry, &spec("silo-w", 8))
        .await
        .expect("silo run");
    assert_eq!((report.claimed, report.completed), (1, 1));
}
