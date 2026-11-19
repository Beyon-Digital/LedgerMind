//! HC05 real-Postgres proofs for the supervised finance worker host:
//! `worker_process_execution` (one pass finalizes jobs + inbox + outbox +
//! effects and stamps heartbeats), `worker_fencing_recovery` (a dead
//! worker's lease is reclaimed; the stale owner cannot finalize; the row
//! runs exactly once), `local_worker_lifecycle` (spawn → shutdown → join
//! → STOPPED beats), a graceful-drain proof (stop between rows — the
//! in-flight row commits, the rest keep their leases for the successor),
//! tenant-fair scheduling (two tenants both served per pass), truthful
//! parking (unknown versions dead-letter, unregistered channels/connectors
//! are never claimed, disabled providers park), and heartbeat-epoch
//! readiness.
//!
//! `finance::jobs` is controller-wired on the integration branch, so this
//! suite drives the compiled crate surface directly (no `#[path]` shim).
//! No sleeps: crash-reclaim is proven by expiring leases with SQL; the
//! drain proof blocks a handler on `Notify` gates; lifecycle waits poll
//! the heartbeat row itself.

mod common;
mod finance_harness;

use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use sea_orm::{ConnectionTrait, DatabaseTransaction, Statement};
use tokio::sync::Semaphore;
use uuid::Uuid;

use core_lib::finance::jobs::{
    self, effects, host, inbox, outbox, queue, ClaimSpec, DeliveryRow, EffectOutcome,
    ExternalEffectRow, Failure, InboxRow, JobRow, JobsError,
};
use core_lib::finance::{authorization, context, identity};
use core_lib::workspaces::OWNER_SCOPES;
use finance_harness::fixtures::{FinanceHarness, TenantFixture};

fn skip() -> bool {
    common::docker_tests_disabled()
}

const WORKER_CAPS: &[&str] = &["ledger:read", "ledger:write"];

// ---------------------------------------------------------------------------
// Fixture — same shape as finance_jobs.rs, plus a service principal the
// host's rows resolve under.
// ---------------------------------------------------------------------------

struct Fx {
    harness: FinanceHarness,
    tenant: TenantFixture,
    entity_id: Uuid,
    book_id: Uuid,
    owner_ctx: authorization::ResolvedExecutionContext,
    principal: Uuid,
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

    let ht = harness.begin_tx(&tenant).await;
    let book = context::provision_primary_book(&ht.tx, mapped.entity_id, "GL", "General ledger")
        .await
        .expect("primary book");
    ht.exec(core_lib::finance::commands::ddl::TENANT_DDL)
        .await
        .expect("kernel ddl");
    ht.exec(core_lib::finance::jobs::ddl::JOBS_TENANT_DDL)
        .await
        .expect("jobs ddl");
    ht.commit().await.expect("fixture ddl commit");

    let owner_ctx = authorization::resolve_rest(
        &harness.registry,
        &tenant.ctx(&owner.to_string()),
        &authorization::RequestSelection {
            entity_id: Some(mapped.entity_id),
            book_id: Some(book.id),
            correlation_id: Some("corr-hc05".into()),
            causation_id: None,
        },
    )
    .await
    .expect("owner ctx");

    let sp = identity::register_service_principal(
        &harness.registry,
        owner,
        mapped.entity_id,
        &format!("hc05-worker-{label}"),
        &WORKER_CAPS
            .iter()
            .map(|s| s.to_string())
            .collect::<Vec<_>>(),
        "vault://hc05/worker",
        None,
    )
    .await
    .expect("register worker sp");

    Some(Fx {
        harness,
        tenant,
        entity_id: mapped.entity_id,
        book_id: book.id,
        owner_ctx,
        principal: sp.id,
    })
}

/// A second served tenant: pool schema + substrate DDL + an
/// `entity_memberships` row extending the SAME principal into it (the
/// row `register_service_principal` writes, replayed for entity B — the
/// membership, not the SP's registration tenant, is what
/// `resolve_worker` consults).
async fn second_tenant(fx: &Fx, label: &str) -> (TenantFixture, Uuid) {
    let tenant = fx.harness.pool_tenant(label).await;
    fx.harness
        .pool_conn()
        .await
        .execute_unprepared(&format!(
            "INSERT INTO {} (base_currency,country,fiscal_year_start_month,business_type) \
             VALUES ('USD','US',1,'service')",
            tenant.table("workspace_preferences")
        ))
        .await
        .expect("workspace preferences seed b");
    catalog_assign(
        &fx.harness,
        fx.owner_ctx.principal().id(),
        tenant.tenant_id,
        "COMPANY_OWNER",
        &scopes_sql(OWNER_SCOPES),
    )
    .await;
    let mapped = identity::map_existing_tenant(&fx.harness.registry, tenant.tenant_id)
        .await
        .expect("map tenant b");
    let ht = fx.harness.begin_tx(&tenant).await;
    context::provision_primary_book(&ht.tx, mapped.entity_id, "GL", "General ledger")
        .await
        .expect("primary book b");
    ht.exec(core_lib::finance::commands::ddl::TENANT_DDL)
        .await
        .expect("kernel ddl b");
    ht.exec(core_lib::finance::jobs::ddl::JOBS_TENANT_DDL)
        .await
        .expect("jobs ddl b");
    ht.commit().await.expect("fixture b commit");
    fx.harness
        .registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.entity_memberships \
             (entity_id, service_principal_id, role, granted_scopes) \
             VALUES ('{}','{}','DATA_ENTRY'::global_catalog.user_role,'{{ledger:read,ledger:write}}')",
            mapped.entity_id, fx.principal
        ))
        .await
        .expect("extend principal to tenant b");
    (tenant, mapped.entity_id)
}

async fn catalog_insert_user(h: &FinanceHarness, user: Uuid) {
    h.registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.users (id,email,password_hash,first_name,last_name) \
             VALUES ('{user}','{user}@hc05.test','!external-auth','','') \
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

// ---------------------------------------------------------------------------
// Row helpers — pool-level reads; the fixture writes are the control
// plane, the host under test writes through its own SP authority.
// ---------------------------------------------------------------------------

async fn scalar(fx: &Fx, sql: &str) -> Option<String> {
    fx.harness
        .pool_conn()
        .await
        .query_one(Statement::from_string(
            sea_orm::DbBackend::Postgres,
            sql.to_string(),
        ))
        .await
        .ok()
        .flatten()
        .and_then(|r| r.try_get::<Option<String>>("", "v").ok().flatten())
}

async fn row_state(fx: &Fx, table: &str, pk: &str, id: Uuid) -> String {
    scalar(
        fx,
        &format!(
            "SELECT state::text AS v FROM {} WHERE {pk} = '{id}'",
            fx.tenant.table(table)
        ),
    )
    .await
    .unwrap_or_else(|| "missing".into())
}

async fn count_where(fx: &Fx, table: &str, where_clause: &str) -> i64 {
    scalar(
        fx,
        &format!(
            "SELECT count(*)::text AS v FROM {} WHERE {where_clause}",
            fx.tenant.table(table)
        ),
    )
    .await
    .and_then(|s| s.parse().ok())
    .unwrap_or(-1)
}

async fn dead_reasons(fx: &Fx) -> Vec<String> {
    fx.harness
        .pool_conn()
        .await
        .query_all(Statement::from_string(
            sea_orm::DbBackend::Postgres,
            format!(
                "SELECT safe_detail->>'error_reason' AS v FROM {} ORDER BY recorded_at",
                fx.tenant.table("dead_letters")
            ),
        ))
        .await
        .expect("dead_letters read")
        .iter()
        .filter_map(|r| r.try_get::<Option<String>>("", "v").ok().flatten())
        .collect()
}

// ---------------------------------------------------------------------------
// Test handlers — recording adapters at every boundary trait.
// ---------------------------------------------------------------------------

struct OkJob {
    ran: Arc<AtomicUsize>,
}

impl jobs::worker::JobHandler for OkJob {
    fn handle<'c>(
        &'c self,
        _tx: &'c DatabaseTransaction,
        job: &'c JobRow,
    ) -> Pin<Box<dyn Future<Output = Result<serde_json::Value, Failure>> + Send + 'c>> {
        let n = self.ran.fetch_add(1, Ordering::SeqCst) + 1;
        let key = job.dedupe_key.clone();
        Box::pin(async move { Ok(serde_json::json!({"ran": n, "job": key})) })
    }
}

/// Blocks inside its work tx until released — the SIGTERM probe: the host
/// must finish the row it already entered, then stop before the next.
/// Semaphores, not `Notify`: permits are stored, so neither direction can
/// lose the wakeup.
struct GateJob {
    entered: Arc<Semaphore>,
    release: Arc<Semaphore>,
    ran: Arc<AtomicUsize>,
}

impl jobs::worker::JobHandler for GateJob {
    fn handle<'c>(
        &'c self,
        _tx: &'c DatabaseTransaction,
        _job: &'c JobRow,
    ) -> Pin<Box<dyn Future<Output = Result<serde_json::Value, Failure>> + Send + 'c>> {
        let entered = self.entered.clone();
        let release = self.release.clone();
        let ran = self.ran.clone();
        Box::pin(async move {
            ran.fetch_add(1, Ordering::SeqCst);
            entered.add_permits(1);
            let _ = release.acquire().await;
            Ok(serde_json::json!({"gated": true}))
        })
    }
}

struct OkInbox {
    ran: Arc<AtomicUsize>,
}

impl jobs::worker::InboxHandler for OkInbox {
    fn handle<'c>(
        &'c self,
        _tx: &'c DatabaseTransaction,
        _message: &'c InboxRow,
    ) -> Pin<Box<dyn Future<Output = Result<serde_json::Value, Failure>> + Send + 'c>> {
        let ran = self.ran.clone();
        Box::pin(async move {
            let n = ran.fetch_add(1, Ordering::SeqCst) + 1;
            Ok(serde_json::json!({"consumed": n}))
        })
    }
}

struct OkOutbox {
    delivered: Arc<Mutex<Vec<Uuid>>>,
}

impl jobs::worker::OutboxAdapter for OkOutbox {
    fn deliver<'a>(
        &'a self,
        delivery: &'a DeliveryRow,
    ) -> Pin<Box<dyn Future<Output = Result<Option<serde_json::Value>, Failure>> + Send + 'a>> {
        let id = delivery.delivery_id;
        let delivered = self.delivered.clone();
        Box::pin(async move {
            delivered.lock().unwrap().push(id);
            Ok(Some(serde_json::json!({"delivered": id.to_string()})))
        })
    }
}

struct OkEffect {
    ran: Arc<AtomicUsize>,
}

impl jobs::worker::EffectAdapter for OkEffect {
    fn dispatch<'a>(
        &'a self,
        _effect: &'a ExternalEffectRow,
    ) -> Pin<Box<dyn Future<Output = EffectOutcome> + Send + 'a>> {
        let ran = self.ran.clone();
        Box::pin(async move {
            ran.fetch_add(1, Ordering::SeqCst);
            EffectOutcome::Confirmed {
                provider_ref: Some("prov-ref-1".into()),
                evidence: Some(serde_json::json!({"settled": true})),
            }
        })
    }
}

// ---------------------------------------------------------------------------
// Builders
// ---------------------------------------------------------------------------

fn claim(worker: &str) -> ClaimSpec {
    ClaimSpec {
        worker: worker.into(),
        limit: 8,
        lease_ms: 60_000,
        max_inflight: 16,
    }
}

fn host_cfg(fx: &Fx, worker: &str) -> host::HostConfig {
    host::HostConfig {
        worker_id: worker.into(),
        principal: fx.principal,
        poll_ms: 50,
        claim: claim(worker),
        heartbeat_ms: 1,
        tenant_refresh_ms: 1,
        tenant_allowlist: None,
        schema_epoch: host::WORKER_SCHEMA_EPOCH,
    }
}

fn new_job(fx: &Fx, dedupe_key: &str, handler: &str, version: i32) -> queue::NewJob {
    queue::NewJob {
        handler: handler.into(),
        handler_version: version,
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

fn new_event(fx: &Fx, key: &str, channel: &str) -> outbox::NewOutboxEvent {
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
        channels: vec![channel.into()],
        max_attempts: 3,
    }
}

fn new_message(fx: &Fx, connector: &str, ext: &str, handler: &str) -> inbox::NewInboxMessage {
    inbox::NewInboxMessage {
        connector_id: connector.into(),
        external_event_id: ext.into(),
        payload: serde_json::json!({"ext": ext}),
        payload_ref: None,
        handler: Some(handler.into()),
        entity_id: Some(fx.entity_id),
        correlation_id: None,
        max_attempts: 3,
    }
}

fn new_effect(fx: &Fx, key: &str, connector: &str, version: i32) -> effects::NewExternalEffect {
    effects::NewExternalEffect {
        execution_key: key.into(),
        connector: connector.into(),
        operation: "submit".into(),
        contract_version: version,
        entity_id: fx.entity_id,
        command_id: None,
        command_effect_id: None,
        destination: serde_json::json!({"url": "https://provider.stub/pay"}),
        payload: serde_json::json!({"amount": "10.0000"}),
        provider_idempotency_key: format!("prov-{key}"),
        idempotent: true,
        approved: true,
        approval_ref: Some("bound:test".into()),
        max_attempts: 3,
        correlation_id: None,
    }
}

/// One tx planting all substrate rows.
async fn plant<T, F>(fx: &Fx, f: F) -> T
where
    T: 'static,
    F: for<'c> FnOnce(
        &'c DatabaseTransaction,
    ) -> Pin<Box<dyn Future<Output = Result<T, JobsError>> + Send + 'c>>,
{
    fx.harness.scoped(&fx.tenant, f).await.expect("plant tx")
}

async fn plant_job(fx: &Fx, job: queue::NewJob) -> Uuid {
    let tenant_id = fx.tenant.tenant_id;
    plant(fx, move |tx| {
        Box::pin(async move { queue::enqueue(tx, &tenant_id, &job).await })
    })
    .await
    .job_id
}

async fn readiness_for(fx: &Fx, epoch: i32, max_age_ms: u64) -> host::Readiness {
    plant(fx, move |tx| {
        Box::pin(async move { host::readiness(tx, epoch, max_age_ms).await })
    })
    .await
}

// ---------------------------------------------------------------------------
// worker_process_execution — one pass drains all four substrates and the
// heartbeat/readiness surfaces attest.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn worker_process_execution() {
    if skip() {
        return;
    }
    let fx = fixture("hc05-exec").await.expect("fixture");

    // Plant one row on each substrate.
    let job_id = plant_job(&fx, new_job(&fx, "exec-job", "test.job", 1)).await;
    let event = new_event(&fx, "evt-1", "test-chan");
    let delivery_event = plant(&fx, move |tx| {
        Box::pin(async move { outbox::stage(tx, &event).await })
    })
    .await;
    let message = new_message(&fx, "test.connector", "ext-1", "test.inbox");
    let message_id = plant(&fx, move |tx| {
        Box::pin(async move { inbox::record(tx, &message).await })
    })
    .await;
    let effect = new_effect(&fx, "eff-1", "payments.stub", 1);
    let effect_id = plant(&fx, move |tx| {
        Box::pin(async move { effects::stage(tx, &effect).await })
    })
    .await;

    let job_ran = Arc::new(AtomicUsize::new(0));
    let inbox_ran = Arc::new(AtomicUsize::new(0));
    let delivered = Arc::new(Mutex::new(vec![]));
    let effect_ran = Arc::new(AtomicUsize::new(0));

    let mut jobs_book = jobs::JobBook::default();
    jobs_book.register(
        "test.job",
        1,
        Arc::new(jobs::StaticJob(Arc::new(OkJob {
            ran: job_ran.clone(),
        }))),
    );
    let mut inbox_book = jobs::InboxBook::default();
    inbox_book.register(
        "test.inbox",
        Arc::new(jobs::StaticInbox(Arc::new(OkInbox {
            ran: inbox_ran.clone(),
        }))),
    );
    let host = host::WorkerHost::builder(fx.harness.registry.clone(), host_cfg(&fx, "w-exec"))
        .jobs(jobs_book)
        .inbox(inbox_book)
        .outbox_channel(
            "test-chan",
            Arc::new(jobs::VersionedOutboxAdapter {
                inner: Arc::new(OkOutbox {
                    delivered: delivered.clone(),
                }),
                max_contract_version: 1,
            }),
        )
        .effect_connector(
            "payments.stub",
            Arc::new(OkEffect {
                ran: effect_ran.clone(),
            }),
            1,
        )
        .build();

    let pass = host.run_pass().await.expect("worker pass");
    assert_eq!(pass.tenants.len(), 1, "one served tenant");
    let tp = &pass.tenants[0];
    assert_eq!(tp.jobs.claimed, 1);
    assert_eq!(tp.jobs.completed, 1);
    assert_eq!(tp.inbox.claimed, 1);
    assert_eq!(tp.inbox.completed, 1);
    assert_eq!(tp.outbox.len(), 1);
    assert_eq!(tp.outbox[0].1.completed, 1);
    assert_eq!(tp.effects.claimed, 1);
    assert_eq!(tp.effects.completed, 1);

    // Terminal states on every substrate row.
    assert_eq!(row_state(&fx, "jobs", "job_id", job_id).await, "SUCCEEDED");
    assert_eq!(
        row_state(&fx, "outbox_deliveries", "event_id", delivery_event).await,
        "DELIVERED"
    );
    let msg_id = match message_id {
        jobs::RecordOutcome::Recorded(r) => r.message_id,
        jobs::RecordOutcome::Duplicate(r) => r.message_id,
    };
    assert_eq!(
        row_state(&fx, "inbox_messages", "message_id", msg_id).await,
        "PROCESSED"
    );
    assert_eq!(
        row_state(&fx, "external_effects", "effect_id", effect_id).await,
        "CONFIRMED"
    );
    assert_eq!(job_ran.load(Ordering::SeqCst), 1);
    assert_eq!(inbox_ran.load(Ordering::SeqCst), 1);
    assert_eq!(delivered.lock().unwrap().len(), 1);
    assert_eq!(effect_ran.load(Ordering::SeqCst), 1);
    assert_eq!(dead_reasons(&fx).await, Vec::<String>::new());

    // Heartbeat row exists → readiness is the beat + epoch probe, not HTTP.
    let r = readiness_for(&fx, host::WORKER_SCHEMA_EPOCH, 60_000).await;
    assert!(r.ready, "readiness after pass: {}", r.reason);
    assert_eq!(r.beats.len(), 1);
    assert_eq!(r.beats[0].worker_id, "w-exec");
    assert_eq!(r.beats[0].state, "RUNNING");
    assert_eq!(r.beats[0].epoch, host::WORKER_SCHEMA_EPOCH);
}

// ---------------------------------------------------------------------------
// worker_fencing_recovery — worker A claims then dies; B reclaims under a
// bumped fencing token; A's stale finalize is rejected; the row ran once.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn worker_fencing_recovery() {
    if skip() {
        return;
    }
    let fx = fixture("hc05-fence").await.expect("fixture");
    let job_id = plant_job(&fx, new_job(&fx, "fence-job", "test.job", 1)).await;

    // Worker A claims (committed lease) then "dies" — never finalizes.
    let stale_lease = plant(&fx, move |tx| {
        Box::pin(async move {
            let rows =
                queue::claim_for_handlers(tx, &claim("w-dead"), &["test.job".to_string()]).await?;
            assert_eq!(rows.len(), 1);
            Ok(rows[0].lease(60_000))
        })
    })
    .await;
    assert_eq!(row_state(&fx, "jobs", "job_id", job_id).await, "LEASED");

    // Expire the lease — the deterministic crash window.
    fx.harness
        .pool_conn()
        .await
        .execute_unprepared(&format!(
            "UPDATE {} SET lease_expiry = NOW() - INTERVAL '1s' WHERE job_id = '{job_id}'",
            fx.tenant.table("jobs")
        ))
        .await
        .expect("expire lease");

    // Worker B (the host) reclaims and runs the row exactly once.
    let ran = Arc::new(AtomicUsize::new(0));
    let mut jobs_book = jobs::JobBook::default();
    jobs_book.register(
        "test.job",
        1,
        Arc::new(jobs::StaticJob(Arc::new(OkJob { ran: ran.clone() }))),
    );
    let host = host::WorkerHost::builder(fx.harness.registry.clone(), host_cfg(&fx, "w-successor"))
        .jobs(jobs_book)
        .build();
    let pass = host.run_pass().await.expect("successor pass");
    assert_eq!(pass.tenants[0].jobs.completed, 1);
    assert_eq!(ran.load(Ordering::SeqCst), 1, "exactly-once");
    assert_eq!(row_state(&fx, "jobs", "job_id", job_id).await, "SUCCEEDED");

    // The dead owner's stale lease must not finalize — fencing moved on.
    let lost: Result<jobs::FinalizeKind, JobsError> = fx
        .harness
        .scoped(&fx.tenant, move |tx| {
            Box::pin(async move {
                queue::complete(tx, job_id, &stale_lease, serde_json::json!({"stale": true})).await
            })
        })
        .await;
    let err = lost.expect_err("stale finalize must be rejected");
    assert_eq!(err.code(), "VERSION_CONFLICT");
    assert!(err.reason().starts_with("lease_lost"));
    assert_eq!(dead_reasons(&fx).await, Vec::<String>::new());
}

// ---------------------------------------------------------------------------
// local_worker_lifecycle — the same spawn/token/join API the local runtime
// wires: process runs, heartbeats attest, shutdown stamps STOPPED and
// readiness reports not_running. (This is the embedding contract
// `local::run_server` consumes; see the lane's wiring patch.)
// ---------------------------------------------------------------------------

#[tokio::test]
async fn local_worker_lifecycle() {
    if skip() {
        return;
    }
    let fx = fixture("hc05-life").await.expect("fixture");
    let job_id = plant_job(&fx, new_job(&fx, "life-job", "test.job", 1)).await;

    let ran = Arc::new(AtomicUsize::new(0));
    let mut jobs_book = jobs::JobBook::default();
    jobs_book.register(
        "test.job",
        1,
        Arc::new(jobs::StaticJob(Arc::new(OkJob { ran: ran.clone() }))),
    );
    let host = host::WorkerHost::builder(fx.harness.registry.clone(), host_cfg(&fx, "w-local"))
        .jobs(jobs_book)
        .build();

    let handle = host.spawn();
    // Poll the heartbeat row — it is the process's liveness attestation.
    let mut beats = 0i64;
    for _ in 0..200 {
        beats = count_where(&fx, "worker_heartbeats", "state = 'RUNNING'").await;
        if beats > 0 {
            break;
        }
        tokio::task::yield_now().await;
    }
    assert_eq!(beats, 1, "a RUNNING beat attests the process is alive");
    assert!(
        readiness_for(&fx, host::WORKER_SCHEMA_EPOCH, 60_000)
            .await
            .ready
    );

    handle.shutdown();
    let summary = handle.join().await.expect("clean join");
    assert!(summary.passes >= 1);
    assert_eq!(summary.tenants_served, 1);
    assert_eq!(ran.load(Ordering::SeqCst), 1);
    assert_eq!(row_state(&fx, "jobs", "job_id", job_id).await, "SUCCEEDED");

    // After exit the last word is STOPPED — a dead fleet fails readiness.
    let r = readiness_for(&fx, host::WORKER_SCHEMA_EPOCH, 60_000).await;
    assert!(!r.ready);
    assert_eq!(r.reason, "not_running", "{:?}", r.beats);
}

// ---------------------------------------------------------------------------
// Graceful drain — stop() while a handler is mid-tx: the entered row
// finishes (commits), the rest of the claimed batch keeps its lease for
// the successor. The committed lease IS the durable checkpoint.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn graceful_shutdown_drains_inflight() {
    if skip() {
        return;
    }
    let fx = fixture("hc05-drain").await.expect("fixture");
    let job_a = plant_job(&fx, new_job(&fx, "drain-a", "gate.job", 1)).await;
    let job_b = plant_job(&fx, new_job(&fx, "drain-b", "gate.job", 1)).await;

    let entered = Arc::new(Semaphore::new(0));
    let release = Arc::new(Semaphore::new(0));
    let gate_ran = Arc::new(AtomicUsize::new(0));
    let mut jobs_book = jobs::JobBook::default();
    jobs_book.register(
        "gate.job",
        1,
        Arc::new(jobs::StaticJob(Arc::new(GateJob {
            entered: entered.clone(),
            release: release.clone(),
            ran: gate_ran.clone(),
        }))),
    );
    let host = host::WorkerHost::builder(fx.harness.registry.clone(), host_cfg(&fx, "w-drain"))
        .jobs(jobs_book)
        .build();
    let token = host.stop_token();

    // Drive the pass on a task so the test can signal mid-row.
    let h = Arc::new(host);
    let h2 = h.clone();
    let pass_task = tokio::spawn(async move { h2.run_pass().await });
    let _ = entered.acquire().await.unwrap(); // handler is inside its tx
    token.shutdown();
    release.add_permits(1);
    let pass = pass_task.await.unwrap().expect("pass completes");

    // Exactly the entered row committed; the other keeps its lease.
    assert_eq!(
        gate_ran.load(Ordering::SeqCst),
        1,
        "only the entered row ran"
    );
    let states = [
        row_state(&fx, "jobs", "job_id", job_a).await,
        row_state(&fx, "jobs", "job_id", job_b).await,
    ];
    assert!(states.contains(&"SUCCEEDED".to_string()), "{states:?}");
    assert!(states.contains(&"LEASED".to_string()), "{states:?}");
    assert_eq!(pass.tenants[0].jobs.completed, 1);

    // Successor reclaims the checkpointed row — it runs once, under fresh
    // authority, and nothing is lost or doubled.
    fx.harness
        .pool_conn()
        .await
        .execute_unprepared(&format!(
            "UPDATE {} SET lease_expiry = NOW() - INTERVAL '1s' WHERE state = 'LEASED'",
            fx.tenant.table("jobs")
        ))
        .await
        .expect("expire successor lease");
    let ok_ran = Arc::new(AtomicUsize::new(0));
    let mut book2 = jobs::JobBook::default();
    book2.register(
        "gate.job",
        1,
        Arc::new(jobs::StaticJob(Arc::new(OkJob {
            ran: ok_ran.clone(),
        }))),
    );
    let host2 = host::WorkerHost::builder(fx.harness.registry.clone(), host_cfg(&fx, "w-drain-b"))
        .jobs(book2)
        .build();
    let pass2 = host2.run_pass().await.expect("successor pass");
    assert_eq!(pass2.tenants[0].jobs.completed, 1);
    assert_eq!(
        gate_ran.load(Ordering::SeqCst),
        1,
        "entered row never re-ran"
    );
    assert_eq!(ok_ran.load(Ordering::SeqCst), 1, "parked row ran once");
    for id in [job_a, job_b] {
        assert_eq!(row_state(&fx, "jobs", "job_id", id).await, "SUCCEEDED");
    }
    assert_eq!(dead_reasons(&fx).await, Vec::<String>::new());
}

// ---------------------------------------------------------------------------
// tenant_fair_scheduling — one pass serves BOTH tenants (round-robin with
// per-queue inflight bounds; no tenant starves).
// ---------------------------------------------------------------------------

#[tokio::test]
async fn tenant_fair_scheduling() {
    if skip() {
        return;
    }
    let fx = fixture("hc05-fair-a").await.expect("fixture");
    let (tb, entity_b) = second_tenant(&fx, "hc05-fair-b").await;

    let job_a = plant_job(&fx, new_job(&fx, "fair-a", "test.job", 1)).await;
    let job_b = {
        let tenant_b = tb.tenant_id;
        let job = queue::NewJob {
            entity_id: entity_b,
            book_id: None,
            ..new_job(&fx, "fair-b", "test.job", 1)
        };
        let out = fx
            .harness
            .scoped(&tb, move |tx| {
                Box::pin(async move { queue::enqueue(tx, &tenant_b, &job).await })
            })
            .await
            .expect("plant b");
        out.job_id
    };

    let ran = Arc::new(AtomicUsize::new(0));
    let mut jobs_book = jobs::JobBook::default();
    jobs_book.register(
        "test.job",
        1,
        Arc::new(jobs::StaticJob(Arc::new(OkJob { ran: ran.clone() }))),
    );
    let host = host::WorkerHost::builder(fx.harness.registry.clone(), host_cfg(&fx, "w-fair"))
        .jobs(jobs_book)
        .build();

    let pass = host.run_pass().await.expect("fair pass");
    assert_eq!(pass.tenants.len(), 2, "both tenants served in one pass");
    for t in &pass.tenants {
        assert_eq!(t.jobs.completed, 1, "tenant {} completed", t.tenant_id);
    }
    assert_eq!(ran.load(Ordering::SeqCst), 2);
    assert_eq!(row_state(&fx, "jobs", "job_id", job_a).await, "SUCCEEDED");
    assert_eq!(
        scalar(
            &fx,
            &format!(
                "SELECT state::text AS v FROM {}.jobs WHERE job_id = '{job_b}'",
                tb.schema
            ),
        )
        .await
        .as_deref(),
        Some("SUCCEEDED")
    );

    // Heartbeats attest both planes independently.
    let r = readiness_for(&fx, host::WORKER_SCHEMA_EPOCH, 60_000).await;
    assert!(r.ready, "{}", r.reason);
}

// ---------------------------------------------------------------------------
// truthful_parking — unknown handler versions dead-letter; unregistered
// channels/connectors are never claimed; a disabled provider parks with
// its own reason code.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn truthful_parking() {
    if skip() {
        return;
    }
    let fx = fixture("hc05-park").await.expect("fixture");

    // (1) Unknown handler version — book registers v1, row names v2.
    let bad_job = plant_job(&fx, new_job(&fx, "bad-ver", "test.job", 2)).await;
    // (2) Unregistered outbox channel — host drains only "test-chan".
    let stray = new_event(&fx, "evt-stray", "unregistered-chan");
    let stray_event = plant(&fx, move |tx| {
        Box::pin(async move { outbox::stage(tx, &stray).await })
    })
    .await;
    // (3) Unregistered connector — never claimed.
    let stray_eff = new_effect(&fx, "eff-stray", "payments.unregistered", 1);
    let stray_eff_id = plant(&fx, move |tx| {
        Box::pin(async move { effects::stage(tx, &stray_eff).await })
    })
    .await;
    // (4) Disabled provider — claimed by the dispatcher's parked adapter.
    let off_eff = new_effect(&fx, "eff-off", "payments.off", 1);
    let off_eff_id = plant(&fx, move |tx| {
        Box::pin(async move { effects::stage(tx, &off_eff).await })
    })
    .await;

    let mut jobs_book = jobs::JobBook::default();
    jobs_book.register(
        "test.job",
        1,
        Arc::new(jobs::StaticJob(Arc::new(OkJob {
            ran: Arc::new(AtomicUsize::new(0)),
        }))),
    );
    let host = host::WorkerHost::builder(fx.harness.registry.clone(), host_cfg(&fx, "w-park"))
        .jobs(jobs_book)
        .outbox_channel(
            "test-chan",
            Arc::new(OkOutbox {
                delivered: Arc::new(Mutex::new(vec![])),
            }),
        )
        .disabled_connector("payments.off")
        .build();
    host.run_pass().await.expect("park pass");

    // (1) DEAD + diagnostic dead-letter.
    assert_eq!(row_state(&fx, "jobs", "job_id", bad_job).await, "DEAD");
    // (2) PENDING forever — truthful, not claimed-then-failed.
    assert_eq!(
        row_state(&fx, "outbox_deliveries", "event_id", stray_event).await,
        "PENDING"
    );
    // (3) Still APPROVED — the allowlist claim never touched it.
    assert_eq!(
        row_state(&fx, "external_effects", "effect_id", stray_eff_id).await,
        "APPROVED"
    );
    // (4) FAILED + dead-letter via the parked adapter — effects park as
    // FAILED, not DEAD (jobs-table vocabulary).
    assert_eq!(
        row_state(&fx, "external_effects", "effect_id", off_eff_id).await,
        "FAILED"
    );

    let reasons = dead_reasons(&fx).await;
    assert!(
        reasons
            .iter()
            .any(|r| r == "handler_unregistered:test.job@2"),
        "{reasons:?}"
    );
    assert!(
        reasons
            .iter()
            .any(|r| r == "provider_disabled:payments.off"),
        "{reasons:?}"
    );
    assert_eq!(reasons.len(), 2, "nothing else parked: {reasons:?}");
}

// ---------------------------------------------------------------------------
// readiness_epoch — a fleet stamped at a newer epoch is NOT ready even
// with fresh beats (schema compatibility is part of finance readiness).
// ---------------------------------------------------------------------------

#[tokio::test]
async fn readiness_epoch_gate() {
    if skip() {
        return;
    }
    let fx = fixture("hc05-ready").await.expect("fixture");
    let host = host::WorkerHost::builder(
        fx.harness.registry.clone(),
        host::HostConfig {
            schema_epoch: 99,
            ..host_cfg(&fx, "w-future")
        },
    )
    .build();
    host.run_pass().await.expect("epoch pass");

    let r = readiness_for(&fx, host::WORKER_SCHEMA_EPOCH, 60_000).await;
    assert!(!r.ready);
    assert_eq!(r.reason, "epoch_mismatch");
    assert!(r.schema.ok);
    let r_self = readiness_for(&fx, 99, 60_000).await;
    assert!(r_self.ready);
}

// ---------------------------------------------------------------------------
// agent_run_leases_do_not_spend_other_queues_budget — Phase 2c-4. A triggered
// run is leased for as long as its model thinks, and the lane bounds itself
// with its own limits, so those leases must not count against the tenant-wide
// in-flight budget the generic, banking and migration claims share.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn agent_run_leases_do_not_spend_other_queues_budget() {
    if skip() {
        return;
    }
    let fx = fixture("agent-run-budget").await.expect("fixture");

    // Three live agent.run leases, held by the lane's own claim.
    for n in 0..3 {
        plant_job(&fx, new_job(&fx, &format!("run-{n}"), "agent.run", 1)).await;
    }
    let entity_id = fx.entity_id;
    let leased = plant(&fx, move |tx| {
        Box::pin(async move {
            queue::claim_for_entity_handler(tx, &claim("lane"), "agent.run", entity_id).await
        })
    })
    .await;
    assert_eq!(leased.len(), 3);
    assert_eq!(
        count_where(&fx, "jobs", "state = 'LEASED' AND lease_expiry > NOW()").await,
        3
    );

    // A queue whose in-flight cap is two still gets both of its rows claimed.
    let tight = ClaimSpec {
        worker: "generic".into(),
        limit: 8,
        lease_ms: 60_000,
        max_inflight: 2,
    };
    for n in 0..2 {
        plant_job(&fx, new_job(&fx, &format!("generic-{n}"), "test.job", 1)).await;
    }
    let spec = tight.clone();
    let claimed = plant(&fx, move |tx| {
        Box::pin(
            async move { queue::claim_for_handlers(tx, &spec, &["test.job".to_string()]).await },
        )
    })
    .await;
    assert_eq!(claimed.len(), 2, "agent.run leases left the budget whole");

    // Banking and migration lanes: each claims its one row (the rows fail on
    // purpose, their input names nothing; the claim is what is under test).
    // The two generic leases above are live too, so the cap of two is already
    // spent by non-agent leases: free them first.
    fx.harness
        .pool_conn()
        .await
        .execute_unprepared(&format!(
            "UPDATE {} SET state = 'SUCCEEDED', lease_owner = NULL, lease_expiry = NULL \
             WHERE handler = 'test.job'",
            fx.tenant.table("jobs")
        ))
        .await
        .expect("release generic leases");
    plant_job(
        &fx,
        new_job(
            &fx,
            "import-1",
            core_lib::finance::banking::IMPORT_JOB_HANDLER,
            1,
        ),
    )
    .await;
    let runs = core_lib::finance::banking::service::run_imports_once(
        &fx.harness.registry,
        &fx.owner_ctx,
        &tight,
    )
    .await
    .expect("banking lane pass");
    assert_eq!(runs.len(), 1, "banking claimed past the agent.run leases");

    plant_job(
        &fx,
        new_job(
            &fx,
            "backfill-1",
            core_lib::finance::migration::digest::BACKFILL_JOB_HANDLER,
            1,
        ),
    )
    .await;
    let batches = core_lib::finance::migration::service::run_backfill_once(
        &fx.harness.registry,
        &fx.owner_ctx,
        &tight,
    )
    .await
    .expect("migration lane pass");
    assert_eq!(
        batches.len(),
        1,
        "migration claimed past the agent.run leases"
    );
}
