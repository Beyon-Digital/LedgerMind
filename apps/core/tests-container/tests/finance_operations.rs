//! R01 — self-hosted/local operational + recovery readiness proofs
//! (handoff §18–§20, §25). Real assertions only: a skipped DB suite is
//! BLOCKED, not PASS (§1.1, §22.3).
//!
//! Proven here on real PostgreSQL (testcontainers `postgres:11-alpine`):
//!
//! - **Restore rehearsal.** A seeded catalog + tenant pool dump via
//!   in-container `pg_dump --format=custom`, restore into a SECOND clean
//!   container via `pg_restore --exit-on-error`, then every table compares
//!   row-for-row (count + ordered row-hash) — and the restored tenant stays
//!   usable: the idempotency receipt replays byte-for-byte, a fresh journal
//!   commits, and the restored queued job drains on a new worker. §18.4:
//!   "A backup without a successful restore exercise is not a tested
//!   recovery plan."
//! - **Multi-instance worker fencing.** Two independent `DbRegistry`
//!   instances (separate connection pools = separate worker processes)
//!   race one queue: claims stay disjoint, a live lease is never
//!   double-claimed, a lapsed lease is reclaimed with a fencing bump, and
//!   the stale owner's `complete`/`heartbeat` are rejected `lease_lost`
//!   (§7.2). This — not SSE fanout — is the durable ownership mechanism
//!   (§19.3).
//! - **Bookkeeping without paid AI.** `COPILOT_LM_PROVIDER=mock` resolves
//!   and builds with zero `AZURE_OPENAI_*` variables, and the full
//!   `post_journal` path commits + replays under it; `azure_openai`
//!   without credentials fails closed, naming the missing variable
//!   (§19.4).
//! - **Restart semantics.** `db::bootstrap` re-runs as a success no-op and
//!   `GET /health` answers unauthenticated `{"status":"ok"}` — liveness
//!   only. The missing readiness signal is a documented gap, not a hidden
//!   one (§19.3; recorded as a finding in `docs/finance-os/proposals/R01/`).

mod common;
mod finance_harness;

use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use axum::body::Body;
use axum::http::Request;
use http_body_util::BodyExt;
use sea_orm::{
    ConnectionTrait, Database, DatabaseConnection, DatabaseTransaction, DbBackend, Statement,
};
use testcontainers::core::ExecCommand;
use testcontainers::ContainerAsync;
use testcontainers_modules::postgres::Postgres;
use tower::ServiceExt;
use uuid::Uuid;

use core_lib::db::routing;
use core_lib::db::DbRegistry;
use core_lib::finance::authorization::{self, ResolvedExecutionContext};
use core_lib::finance::commands::uow::Execution;
use core_lib::finance::jobs::error::JobsError;
use core_lib::finance::jobs::types::{ClaimSpec, Failure, FinalizeKind, JobRow, Lease};
use core_lib::finance::jobs::{outbox, queue, worker};
use core_lib::finance::posting::plan::{JournalPosting, PostingLine};
use core_lib::finance::posting::service;
use core_lib::finance::{context, identity};
use core_lib::workspaces::OWNER_SCOPES;

use finance_harness::barriers::RaceGate;
use finance_harness::fixtures::{FinanceHarness, TenantFixture};

fn skip() -> bool {
    common::docker_tests_disabled()
}

const POST_DATE: &str = "2026-06-15";

// ---------------------------------------------------------------------------
// fixture — pool tenant, P05 catalog + owner, entity + primary book, an OPEN
// fiscal period covering POST_DATE, and a seeded chart of accounts. The same
// shape the posting/jobs lanes use, minus their private DDL applies (the
// tenant template at head already carries them; the idempotent applies stay
// so the fixture documents its full dependency surface).
// ---------------------------------------------------------------------------

struct OpsFixture<'a> {
    harness: &'a FinanceHarness,
    tenant: TenantFixture,
    owner: Uuid,
    entity_id: Uuid,
    book_id: Uuid,
    owner_ctx: ResolvedExecutionContext,
}

async fn ops_fixture<'a>(harness: &'a FinanceHarness, label: &str) -> OpsFixture<'a> {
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
    catalog_insert_user(harness, owner).await;
    catalog_assign(
        harness,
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
    ht.exec(core_lib::finance::posting::ddl::TENANT_DDL)
        .await
        .expect("posting ddl");
    ht.exec(core_lib::finance::jobs::ddl::JOBS_TENANT_DDL)
        .await
        .expect("jobs ddl");

    let year = context::create_fiscal_year(
        &ht.tx,
        &context::NewFiscalYear {
            book_id: book.id,
            code: "FY26".into(),
            start_date: context::AccountingDate::parse("2026-01-01").unwrap(),
            end_date: context::AccountingDate::parse("2027-01-01").unwrap(),
        },
    )
    .await
    .expect("fiscal year");
    context::create_fiscal_period(
        &ht.tx,
        &context::NewFiscalPeriod {
            fiscal_year_id: year.id,
            book_id: book.id,
            seq: 1,
            name: "2026-06".into(),
            start_date: context::AccountingDate::parse("2026-06-01").unwrap(),
            end_date: context::AccountingDate::parse("2026-07-01").unwrap(),
        },
    )
    .await
    .expect("fiscal period");

    ht.exec(
        "INSERT INTO chart_of_accounts \
         (account_number, account_name, account_type, current_balance, is_active) \
         VALUES \
         ('1000','Cash','ASSET',0,true), \
         ('2000','Accounts receivable','ASSET',0,true), \
         ('4000','Revenue','REVENUE',0,true), \
         ('9000','Deactivated expense','EXPENSE',0,false)",
    )
    .await
    .expect("chart seed");

    ht.commit().await.expect("fixture commit");

    let owner_ctx = authorization::resolve_rest(
        &harness.registry,
        &tenant.ctx(&owner.to_string()),
        &authorization::RequestSelection {
            entity_id: Some(mapped.entity_id),
            book_id: Some(book.id),
            correlation_id: Some("corr-r01".into()),
            causation_id: None,
        },
    )
    .await
    .expect("owner ctx resolves");

    OpsFixture {
        harness,
        tenant,
        owner,
        entity_id: mapped.entity_id,
        book_id: book.id,
        owner_ctx,
    }
}

async fn catalog_insert_user(h: &FinanceHarness, user: Uuid) {
    h.registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.users (id,email,password_hash,first_name,last_name) \
             VALUES ('{user}','{user}@operations.test','!external-auth','','') \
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
// shared builders + scoped helpers
// ---------------------------------------------------------------------------

fn spec(worker: &str, limit: i64) -> ClaimSpec {
    ClaimSpec {
        worker: worker.into(),
        limit,
        lease_ms: 60_000,
        max_inflight: 64,
    }
}

fn new_job(fx: &OpsFixture<'_>, dedupe_key: &str) -> queue::NewJob {
    queue::NewJob {
        handler: "ops.rehearsal".into(),
        handler_version: 1,
        dedupe_key: dedupe_key.into(),
        input: serde_json::json!({"marker": dedupe_key}),
        entity_id: fx.entity_id,
        book_id: Some(fx.book_id),
        command_id: None,
        effect_id: None,
        due_at: None,
        max_attempts: 3,
        correlation_id: Some(format!("corr-{dedupe_key}")),
        causation_id: None,
    }
}

fn new_event(fx: &OpsFixture<'_>, key: &str) -> outbox::NewOutboxEvent {
    outbox::NewOutboxEvent {
        event_key: key.into(),
        event_type: "ops.rehearsal".into(),
        contract_version: 1,
        command_id: None,
        effect_id: None,
        entity_id: fx.entity_id,
        aggregate_kind: Some("ops".into()),
        aggregate_id: None,
        aggregate_version: None,
        payload: serde_json::json!({"key": key}),
        payload_ref: None,
        available_at: None,
        channels: vec!["default".into()],
        max_attempts: 3,
    }
}

fn posting_input(fx: &OpsFixture<'_>, key: &str) -> JournalPosting {
    JournalPosting {
        idempotency_key: key.into(),
        book_id: Some(fx.book_id),
        accounting_date: context::AccountingDate::parse(POST_DATE).unwrap(),
        description: format!("R01 rehearsal posting {key}"),
        lines: vec![
            PostingLine {
                account_number: "1000".into(),
                debit: "100.0000".into(),
                credit: "0.0000".into(),
                currency: None,
                dimension_set_id: None,
                tax: None,
            },
            PostingLine {
                account_number: "4000".into(),
                debit: "0.0000".into(),
                credit: "100.0000".into(),
                currency: None,
                dimension_set_id: None,
                tax: None,
            },
        ],
        source_refs: vec![],
        correlation_id: Some(format!("corr-{key}")),
        causation_id: None,
        claim_id: None,
    }
}

/// `posting_input` with a minted P05 claim bound to the envelope's
/// payload digest — LM-PAR-02 makes `journal.post` claim-required.
async fn claimed_posting_input(
    fx: &OpsFixture<'_>,
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    key: &str,
) -> JournalPosting {
    let mut input = posting_input(fx, key);
    let binding = input.claim_binding(ctx, input.book_id.unwrap_or(fx.book_id));
    input.claim_id = Some(
        authorization::mint_claim(registry, ctx, &binding)
            .await
            .expect("claim mints")
            .id,
    );
    input
}

async fn enqueue_job(fx: &OpsFixture<'_>, job: &queue::NewJob) -> Uuid {
    let ht = fx.harness.begin_tx(&fx.tenant).await;
    let out = queue::enqueue(&ht.tx, &fx.tenant.tenant_id, job)
        .await
        .expect("enqueue");
    ht.commit().await.expect("enqueue commit");
    out.job_id
}

async fn stage_event(fx: &OpsFixture<'_>, event: &outbox::NewOutboxEvent) -> Uuid {
    let ht = fx.harness.begin_tx(&fx.tenant).await;
    let out = outbox::stage(&ht.tx, event).await.expect("stage event");
    ht.commit().await.expect("stage commit");
    out
}

/// Run `f` in a committed tenant-scoped transaction through `registry` —
/// the same scoping the production worker uses, so per-registry claims are
/// honest separate "processes" (independent connection pools).
async fn scoped<T, F>(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    f: F,
) -> Result<T, JobsError>
where
    T: 'static,
    F: for<'c> FnOnce(
        &'c DatabaseTransaction,
    ) -> Pin<Box<dyn Future<Output = Result<T, JobsError>> + Send + 'c>>,
{
    let target = authorization::open_routing_target(registry, ctx.route())
        .await
        .expect("routing target");
    routing::with_tenant_connection(registry, target, f).await
}

async fn claim_on(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    spec: &ClaimSpec,
) -> Vec<JobRow> {
    let spec = spec.clone();
    scoped(registry, ctx, move |tx| {
        Box::pin(async move { queue::claim(tx, &spec).await })
    })
    .await
    .expect("claim")
}

/// Deterministic time-travel for lease expiry — same `make_due` convention
/// the P08 suite uses (never a sleep).
async fn expire_lease(fx: &OpsFixture<'_>, job_id: Uuid) {
    let pool = fx.harness.pool_conn().await;
    pool.execute_unprepared(&format!(
        "UPDATE {} SET lease_expiry = NOW() - INTERVAL '1 second' WHERE job_id = '{job_id}'",
        fx.tenant.table("jobs")
    ))
    .await
    .expect("expire lease");
}

async fn count_in(conn: &DatabaseConnection, tenant: &TenantFixture, table: &str) -> i64 {
    let row = conn
        .query_one(Statement::from_string(
            DbBackend::Postgres,
            format!("SELECT COUNT(*)::text AS n FROM {}", tenant.table(table)),
        ))
        .await
        .expect("count")
        .expect("row");
    row.try_get::<String>("", "n").unwrap().parse().unwrap()
}

// ---------------------------------------------------------------------------
// dump/restore plumbing — runs the real pg tooling INSIDE the containers so
// the rehearsal needs nothing but Docker (no host client binaries).
// ---------------------------------------------------------------------------

async fn exec_in(
    container: &ContainerAsync<Postgres>,
    argv: Vec<String>,
) -> (Vec<u8>, Vec<u8>, i64) {
    let mut res = container
        .exec(ExecCommand::new(argv))
        .await
        .expect("container exec");
    let stderr = res.stderr_to_vec().await.expect("stderr");
    let stdout = res.stdout_to_vec().await.expect("stdout");
    let code = res
        .exit_code()
        .await
        .expect("exec inspect")
        .expect("exec exited");
    (stdout, stderr, code)
}

/// `pg_dump --format=custom` to stdout inside the container → archive bytes.
async fn pg_dump(container: &ContainerAsync<Postgres>, db: &str) -> Vec<u8> {
    let (dump, stderr, code) = exec_in(
        container,
        vec![
            "pg_dump".into(),
            "-U".into(),
            "postgres".into(),
            "--format=custom".into(),
            "--no-owner".into(),
            "--no-privileges".into(),
            "--dbname".into(),
            db.into(),
        ],
    )
    .await;
    assert_eq!(
        code,
        0,
        "pg_dump {db} failed: {}",
        String::from_utf8_lossy(&stderr)
    );
    assert!(
        dump.starts_with(b"PGDMP"),
        "{db} dump is not a pg custom-format archive"
    );
    dump
}

fn docker_cp(host_path: &std::path::Path, container_id: &str, dest: &str) {
    let status = std::process::Command::new("docker")
        .arg("cp")
        .arg(host_path)
        .arg(format!("{container_id}:{dest}"))
        .status()
        .expect("docker cp runs");
    assert!(status.success(), "docker cp {dest} failed");
}

async fn connect_db(base_url: &str, db: &str) -> DatabaseConnection {
    // Strip only the trailing `/<dbname>` segment — a plain substring
    // replace would hit the `postgres` user name inside `postgres://`.
    let (prefix, _) = base_url.rsplit_once('/').expect("base url has a path");
    Database::connect(&format!("{prefix}/{db}"))
        .await
        .expect("connect db")
}

/// (schema, table) → (row count, ordered row-hash) for every base table —
/// the row-for-row equality comparator. Each row is hashed individually
/// before concatenation so the digest is collision-free under row splits.
async fn table_digests(conn: &DatabaseConnection) -> BTreeMap<(String, String), (i64, String)> {
    let inventory = conn
        .query_all(Statement::from_string(
            DbBackend::Postgres,
            "SELECT table_schema, table_name FROM information_schema.tables \
             WHERE table_type = 'BASE TABLE' \
               AND table_schema NOT IN ('pg_catalog','information_schema') \
             ORDER BY table_schema, table_name",
        ))
        .await
        .expect("table inventory");

    let mut out = BTreeMap::new();
    for row in inventory {
        let schema = row.try_get::<String>("", "table_schema").unwrap();
        let table = row.try_get::<String>("", "table_name").unwrap();
        let digest_row = conn
            .query_one(Statement::from_string(
                DbBackend::Postgres,
                format!(
                    "SELECT COUNT(*)::text AS n, \
                            COALESCE(md5(string_agg(rh, '' ORDER BY rh)), '') AS h \
                     FROM (SELECT md5(t::text) AS rh FROM \"{schema}\".\"{table}\" t) q"
                ),
            ))
            .await
            .expect("table digest")
            .expect("digest row");
        let n: i64 = digest_row
            .try_get::<String>("", "n")
            .unwrap()
            .parse()
            .unwrap();
        let h = digest_row.try_get::<String>("", "h").unwrap();
        out.insert((schema, table), (n, h));
    }
    out
}

// ---------------------------------------------------------------------------
// workers
// ---------------------------------------------------------------------------

/// Handler recording every job it ran — the exactly-once accounting for
/// multi-instance claims.
#[derive(Default)]
struct CountingJob {
    ran: Mutex<BTreeSet<Uuid>>,
    calls: AtomicUsize,
}

impl worker::JobHandler for CountingJob {
    fn handle<'c>(
        &'c self,
        _tx: &'c DatabaseTransaction,
        job: &'c JobRow,
    ) -> Pin<Box<dyn Future<Output = Result<serde_json::Value, Failure>> + Send + 'c>> {
        Box::pin(async move {
            self.calls.fetch_add(1, Ordering::SeqCst);
            self.ran.lock().unwrap().insert(job.job_id);
            Ok(serde_json::json!({"done": job.job_id.to_string()}))
        })
    }
}

fn worker_registry(handler: &Arc<CountingJob>) -> worker::Registry {
    let mut handlers = worker::Registry::new();
    handlers.register("ops.rehearsal", 1, handler.clone());
    handlers
}

/// A second `DbRegistry` on the same databases — the in-process stand-in for
/// a second worker deployment (its own connection pool, its own claims).
async fn second_registry(h: &FinanceHarness) -> DbRegistry {
    DbRegistry::from_settings(&common::settings_for(
        &h.host,
        h.port,
        &h.catalog_db,
        &h.pool_db,
    ))
    .await
    .expect("second registry")
}

// ---------------------------------------------------------------------------
// Restore rehearsal (§18.4, §19.3, §25 R01)
// ---------------------------------------------------------------------------

/// The full cold-start recovery exercise: a live deployment's catalog +
/// pool databases dump to custom-format archives, restore onto a SECOND
/// clean server, every table proves row-for-row equality, and the restored
/// tenant still resolves identity, replays the idempotency receipt
/// byte-for-byte, commits new work, and drains the queue a worker left
/// behind — on a brand-new worker registry.
#[tokio::test]
async fn restore_rehearsal_recovers_every_table_and_the_tenant_stays_usable() {
    if skip() {
        return;
    }
    let Some(h) = FinanceHarness::boot("r01-src").await else {
        return;
    };
    let fx = ops_fixture(&h, "r01-src").await;

    // --- state worth recovering: a committed journal, a queued job, a
    // staged outbox event, plus the catalog identity/membership rows.
    let Execution::Committed { receipt, .. } = service::post_journal(
        &h.registry,
        &fx.owner_ctx,
        claimed_posting_input(&fx, &h.registry, &fx.owner_ctx, "r01-restore-post").await,
    )
    .await
    .expect("post commits") else {
        panic!("fresh key commits")
    };
    let journal_id = service::journal_identity(&receipt.command_id);
    let job_id = enqueue_job(&fx, &new_job(&fx, "r01-restore-job")).await;
    stage_event(&fx, &new_event(&fx, "r01-restore-evt")).await;

    // Source-side digests — captured BEFORE the dump so equality proves the
    // restore, not the dump.
    let src_catalog = connect_db(&h.base_url, &h.catalog_db).await;
    let src_pool = connect_db(&h.base_url, &h.pool_db).await;
    let expected_catalog = table_digests(&src_catalog).await;
    let expected_pool = table_digests(&src_pool).await;
    assert!(
        expected_pool.len() >= 50,
        "the rehearsal covers the whole tenant template, got {} tables",
        expected_pool.len()
    );

    // --- backup: custom-format dumps of both databases.
    let catalog_dump = pg_dump(&h.container, &h.catalog_db).await;
    let pool_dump = pg_dump(&h.container, &h.pool_db).await;

    // --- clean target: a second container, empty databases only.
    let (container_b, base_url_b, host_b, port_b) = common::start_postgres().await;
    common::create_database(&base_url_b, &h.catalog_db).await;
    common::create_database(&base_url_b, &h.pool_db).await;

    let dir = std::env::temp_dir().join(format!("r01-restore-{}", h.run_id));
    std::fs::create_dir_all(&dir).unwrap();
    let catalog_path = dir.join("catalog.dump");
    let pool_path = dir.join("pool.dump");
    std::fs::write(&catalog_path, &catalog_dump).unwrap();
    std::fs::write(&pool_path, &pool_dump).unwrap();
    docker_cp(&catalog_path, container_b.id(), "/tmp/catalog.dump");
    docker_cp(&pool_path, container_b.id(), "/tmp/pool.dump");

    let (_, stderr, code) = exec_in(
        &container_b,
        vec![
            "pg_restore".into(),
            "-U".into(),
            "postgres".into(),
            "--exit-on-error".into(),
            "-d".into(),
            h.catalog_db.clone(),
            "/tmp/catalog.dump".into(),
        ],
    )
    .await;
    assert_eq!(
        code,
        0,
        "catalog pg_restore failed: {}",
        String::from_utf8_lossy(&stderr)
    );
    let (_, stderr, code) = exec_in(
        &container_b,
        vec![
            "pg_restore".into(),
            "-U".into(),
            "postgres".into(),
            "--exit-on-error".into(),
            "-d".into(),
            h.pool_db.clone(),
            "/tmp/pool.dump".into(),
        ],
    )
    .await;
    assert_eq!(
        code,
        0,
        "pool pg_restore failed: {}",
        String::from_utf8_lossy(&stderr)
    );

    // --- verification: row-for-row equality on EVERY table in both DBs.
    let dst_catalog = connect_db(&base_url_b, &h.catalog_db).await;
    let dst_pool = connect_db(&base_url_b, &h.pool_db).await;
    assert_eq!(
        expected_catalog,
        table_digests(&dst_catalog).await,
        "catalog must restore row-for-row"
    );
    assert_eq!(
        expected_pool,
        table_digests(&dst_pool).await,
        "pool must restore row-for-row"
    );

    // --- recovery acceptance: the restored deployment serves the tenant.
    let port_b: u16 = port_b.parse().expect("port parses");
    let registry_b = DbRegistry::from_settings(&common::settings_for(
        &host_b,
        port_b,
        &h.catalog_db,
        &h.pool_db,
    ))
    .await
    .expect("registry on restored dbs");
    let ctx_b = authorization::resolve_rest(
        &registry_b,
        &fx.tenant.ctx(&fx.owner.to_string()),
        &authorization::RequestSelection {
            entity_id: Some(fx.entity_id),
            book_id: Some(fx.book_id),
            correlation_id: Some("corr-r01-restored".into()),
            causation_id: None,
        },
    )
    .await
    .expect("restored tenant resolves");

    // The idempotency receipt survived the restore: the same posting key
    // replays the recorded outcome byte-for-byte — never re-executes.
    let Execution::Replay {
        receipt: replayed, ..
    } = service::post_journal(
        &registry_b,
        &ctx_b,
        claimed_posting_input(&fx, &registry_b, &ctx_b, "r01-restore-post").await,
    )
    .await
    .expect("replay resolves")
    else {
        panic!("a restored idempotency key must replay, not re-execute")
    };
    assert_eq!(replayed.command_id, receipt.command_id);
    assert_eq!(
        replayed.result, receipt.result,
        "replay returns the verbatim recorded outcome"
    );

    // Fresh work commits against restored books.
    let Execution::Committed { .. } = service::post_journal(
        &registry_b,
        &ctx_b,
        claimed_posting_input(&fx, &registry_b, &ctx_b, "r01-restore-accept").await,
    )
    .await
    .expect("fresh post commits on restored tenant") else {
        panic!("new key commits")
    };
    assert_eq!(count_in(&dst_pool, &fx.tenant, "book_journals").await, 2);
    let journal_row = dst_pool
        .query_one(Statement::from_string(
            DbBackend::Postgres,
            format!(
                "SELECT id::text AS j FROM {} WHERE id = '{journal_id}'",
                fx.tenant.table("book_journals")
            ),
        ))
        .await
        .expect("journal row")
        .expect("restored journal");
    assert_eq!(
        journal_row.try_get::<String>("", "j").unwrap(),
        journal_id.to_string()
    );

    // The queued job survived the restore and drains on a worker of the
    // recovered deployment — queued work is part of the backup contract.
    let counter = Arc::new(CountingJob::default());
    let handlers = worker_registry(&counter);
    let report = worker::run_jobs_once(&registry_b, &ctx_b, &handlers, &spec("restored-worker", 8))
        .await
        .expect("worker pass");
    assert_eq!(report.claimed, 1);
    assert_eq!(report.completed, 1);
    assert_eq!(report.lease_lost, 0);
    assert!(counter.ran.lock().unwrap().contains(&job_id));

    // The staged outbox event survived the restore (the posting's ledger
    // event lives in `events`, already covered by the digest check).
    assert_eq!(count_in(&dst_pool, &fx.tenant, "outbox_events").await, 1);

    std::fs::remove_dir_all(&dir).ok();
    eprintln!(
        "R01-RESTORE tables catalog={} pool={} dump_bytes catalog={} pool={}",
        expected_catalog.len(),
        expected_pool.len(),
        catalog_dump.len(),
        pool_dump.len()
    );
}

// ---------------------------------------------------------------------------
// Multi-instance worker fencing (§7.2, §19.3, §25 R01)
// ---------------------------------------------------------------------------

/// Two independent registries race the same queue: SKIP LOCKED keeps claims
/// disjoint and the worker loop completes each job exactly once — plus the
/// fencing-token sequence a crashed owner's finalize dies on.
#[tokio::test]
async fn multi_instance_workers_never_share_a_lease_and_stale_fencing_is_rejected() {
    if skip() {
        return;
    }
    let Some(h) = FinanceHarness::boot("r01-mi").await else {
        return;
    };
    let fx = ops_fixture(&h, "r01-mi").await;
    let registry_b = Arc::new(second_registry(&h).await);

    // --- race: 12 jobs, two worker "processes" release simultaneously.
    for i in 0..12 {
        enqueue_job(&fx, &new_job(&fx, &format!("r01-mi-{i}"))).await;
    }
    let counter = Arc::new(CountingJob::default());
    let handlers_a = worker_registry(&counter);
    let handlers_b = worker_registry(&counter);

    let gate = RaceGate::new(3);
    let ctx_a = fx.owner_ctx.clone();
    let ctx_b = fx.owner_ctx.clone();
    let j1 = {
        let gate = gate.clone();
        let registry_a = h.registry.clone();
        tokio::spawn(async move {
            gate.wait().await;
            worker::run_jobs_once(&registry_a, &ctx_a, &handlers_a, &spec("worker-a", 8)).await
        })
    };
    let j2 = {
        let gate = gate.clone();
        let registry_b2 = registry_b.clone();
        tokio::spawn(async move {
            gate.wait().await;
            worker::run_jobs_once(&registry_b2, &ctx_b, &handlers_b, &spec("worker-b", 8)).await
        })
    };
    gate.wait().await;
    let report_a = j1.await.unwrap().expect("worker a");
    let report_b = j2.await.unwrap().expect("worker b");

    assert_eq!(
        report_a.claimed + report_b.claimed,
        12,
        "every job claimed exactly once across both instances"
    );
    assert_eq!(report_a.completed + report_b.completed, 12);
    assert_eq!(report_a.lease_lost + report_b.lease_lost, 0);
    assert_eq!(
        counter.ran.lock().unwrap().len(),
        12,
        "each job's handler ran exactly once system-wide"
    );
    let pool = h.pool_conn().await;
    let succeeded = pool
        .query_one(Statement::from_string(
            DbBackend::Postgres,
            format!(
                "SELECT COUNT(*)::text AS n FROM {} WHERE state = 'SUCCEEDED'",
                fx.tenant.table("jobs")
            ),
        ))
        .await
        .expect("count")
        .expect("row")
        .try_get::<String>("", "n")
        .unwrap();
    assert_eq!(succeeded.parse::<i64>().unwrap(), 12);

    // --- single-lease ownership: a live lease is invisible to a second
    // instance's claim.
    let fenced_id = enqueue_job(&fx, &new_job(&fx, "r01-fenced")).await;
    let claimed_a = claim_on(&h.registry, &fx.owner_ctx, &spec("worker-a", 1)).await;
    assert_eq!(claimed_a.len(), 1);
    assert_eq!(claimed_a[0].lease_owner.as_deref(), Some("worker-a"));
    let claimed_b = claim_on(&registry_b, &fx.owner_ctx, &spec("worker-b", 1)).await;
    assert!(
        claimed_b.is_empty(),
        "a live lease is never claimable by a second instance"
    );

    // --- worker-a dies (its lease lapses); worker-b reclaims under a bumped
    // fencing token.
    expire_lease(&fx, fenced_id).await;
    let claimed_b = claim_on(&registry_b, &fx.owner_ctx, &spec("worker-b", 1)).await;
    assert_eq!(claimed_b.len(), 1);
    assert_eq!(claimed_b[0].lease_owner.as_deref(), Some("worker-b"));
    assert_eq!(
        claimed_b[0].fencing,
        claimed_a[0].fencing + 1,
        "reclaim bumps the fencing token"
    );

    // --- the stale owner's finalize + heartbeat are rejected.
    let stale_lease: Lease = claimed_a[0].lease(60_000);
    let err = scoped(&h.registry, &fx.owner_ctx, move |tx| {
        Box::pin(async move {
            queue::complete(
                tx,
                fenced_id,
                &stale_lease,
                serde_json::json!({"dead": true}),
            )
            .await
        })
    })
    .await
    .expect_err("stale complete must fail");
    assert_eq!(err.code(), "VERSION_CONFLICT");
    assert!(
        err.reason().starts_with("lease_lost:jobs:"),
        "stale finalize reports lease_lost, got {}",
        err.reason()
    );

    let stale_lease = claimed_a[0].lease(60_000);
    let err = scoped(&h.registry, &fx.owner_ctx, move |tx| {
        Box::pin(async move { queue::heartbeat(tx, fenced_id, &stale_lease).await })
    })
    .await
    .expect_err("stale heartbeat must fail");
    assert_eq!(err.code(), "VERSION_CONFLICT");
    assert!(err.reason().starts_with("lease_lost:jobs:"));

    // --- the live owner finalizes.
    let fresh_lease = claimed_b[0].lease(60_000);
    let kind = scoped(&registry_b, &fx.owner_ctx, move |tx| {
        Box::pin(async move {
            queue::complete(tx, fenced_id, &fresh_lease, serde_json::json!({"ok": true})).await
        })
    })
    .await
    .expect("live owner completes");
    assert_eq!(kind, FinalizeKind::Succeeded);
}

/// Restart recovery: a worker that committed its lease and then died leaves
/// the job reclaimable — a fresh instance drains it exactly once, and the
/// dead owner's writes stay fenced out.
#[tokio::test]
async fn restarted_worker_reclaims_the_dead_lease_and_runs_it_once() {
    if skip() {
        return;
    }
    let Some(h) = FinanceHarness::boot("r01-restart").await else {
        return;
    };
    let fx = ops_fixture(&h, "r01-restart").await;
    let registry_b = Arc::new(second_registry(&h).await);

    let job_id = enqueue_job(&fx, &new_job(&fx, "r01-crash")).await;

    // Worker "A" claims with an already-lapsed lease (lease_ms=0 → the
    // committed lease is born expired = the deterministic crash remnant;
    // P08's expired-spec convention).
    let claimed_a = claim_on(
        &h.registry,
        &fx.owner_ctx,
        &ClaimSpec {
            worker: "worker-a".into(),
            limit: 1,
            lease_ms: 0,
            max_inflight: 64,
        },
    )
    .await;
    assert_eq!(claimed_a.len(), 1);
    assert_eq!(claimed_a[0].lease_owner.as_deref(), Some("worker-a"));

    // The restarted/next instance drains it — one run, one completion.
    let counter = Arc::new(CountingJob::default());
    let handlers = worker_registry(&counter);
    let report = worker::run_jobs_once(&registry_b, &fx.owner_ctx, &handlers, &spec("worker-b", 8))
        .await
        .expect("restart drain");
    assert_eq!(report.claimed, 1);
    assert_eq!(report.completed, 1);
    assert_eq!(report.lease_lost, 0);
    assert_eq!(counter.calls.load(Ordering::SeqCst), 1);
    assert!(counter.ran.lock().unwrap().contains(&job_id));

    // The dead owner's finalize is still rejected after the reclaim.
    let stale_lease = claimed_a[0].lease(0);
    let err = scoped(&h.registry, &fx.owner_ctx, move |tx| {
        Box::pin(async move { queue::heartbeat(tx, job_id, &stale_lease).await })
    })
    .await
    .expect_err("dead worker's heartbeat is fenced");
    assert_eq!(err.code(), "VERSION_CONFLICT");
    assert!(err.reason().starts_with("lease_lost:jobs:"));
}

// ---------------------------------------------------------------------------
// Bookkeeping without paid AI (§19.4, §25 R01)
// ---------------------------------------------------------------------------

/// `COPILOT_LM_PROVIDER=mock` needs no credentials, builds a scripted
/// network-free LM, and the full posting path commits + replays under it.
/// `azure_openai` without its four variables fails closed, naming the
/// missing one — provider config never silently half-loads.
#[tokio::test]
async fn bookkeeping_runs_with_mock_provider_and_no_paid_ai_credentials() {
    if skip() {
        return;
    }
    // Env mutation is scoped to this test; the file's other tests never
    // read the COPILOT_* namespace. Saved values restore at the end.
    let saved_provider = std::env::var("COPILOT_LM_PROVIDER").ok();
    let saved_azure: Vec<(&str, Option<String>)> = core_lib::copilot::lm::AZURE_OPENAI_VARS
        .iter()
        .map(|v| (*v, std::env::var(v).ok()))
        .collect();
    std::env::set_var("COPILOT_LM_PROVIDER", "mock");
    for var in core_lib::copilot::lm::AZURE_OPENAI_VARS {
        std::env::remove_var(var);
    }

    let settings = core_lib::copilot::lm::load_lm_settings()
        .expect("mock provider resolves with zero credentials");
    assert_eq!(settings.provider, "mock");
    assert!(settings.params.is_empty(), "mock carries no credentials");
    core_lib::copilot::lm::build_lm(&settings)
        .await
        .expect("mock LM builds without any network call");

    // Negative control: the paid provider fails closed when its keys are
    // absent — and the error names the missing variable.
    std::env::set_var("COPILOT_LM_PROVIDER", "azure_openai");
    let err = core_lib::copilot::lm::load_lm_settings().unwrap_err();
    assert_eq!(err.variable_name, "AZURE_OPENAI_ENDPOINT");
    std::env::set_var("COPILOT_LM_PROVIDER", "mock");

    // The bookkeeping path itself: post → commit → replay, with only the
    // mock provider bound.
    let Some(h) = FinanceHarness::boot("r01-mock").await else {
        return;
    };
    let fx = ops_fixture(&h, "r01-mock").await;
    let Execution::Committed { receipt, .. } = service::post_journal(
        &h.registry,
        &fx.owner_ctx,
        claimed_posting_input(&fx, &h.registry, &fx.owner_ctx, "r01-mock-post").await,
    )
    .await
    .expect("post commits under mock provider") else {
        panic!("fresh key commits")
    };
    assert_eq!(receipt.state.as_str(), "SUCCEEDED");

    let Execution::Replay { .. } = service::post_journal(
        &h.registry,
        &fx.owner_ctx,
        claimed_posting_input(&fx, &h.registry, &fx.owner_ctx, "r01-mock-post").await,
    )
    .await
    .expect("idempotent replay under mock provider") else {
        panic!("same key replays")
    };

    let pool = h.pool_conn().await;
    assert_eq!(count_in(&pool, &fx.tenant, "book_journals").await, 1);

    match saved_provider {
        Some(v) => std::env::set_var("COPILOT_LM_PROVIDER", v),
        None => std::env::remove_var("COPILOT_LM_PROVIDER"),
    }
    for (name, value) in saved_azure {
        match value {
            Some(v) => std::env::set_var(name, v),
            None => std::env::remove_var(name),
        }
    }
}

// ---------------------------------------------------------------------------
// Restart + health semantics (§19.3, §20)
// ---------------------------------------------------------------------------

/// Bootstrap is restart-safe: a second run is a success no-op (idempotent
/// migrations + seed lookup). `GET /health` is unauthenticated liveness —
/// `{"status":"ok"}` — and that is ALL it is: no readiness signal exists,
/// which `drain-restart-health.md` + the R01 proposal record honestly.
#[tokio::test]
async fn bootstrap_rerun_is_a_noop_and_health_reports_liveness_only() {
    if skip() {
        return;
    }
    let Some(h) = FinanceHarness::boot("r01-restart-noop").await else {
        return;
    };
    // boot() already ran bootstrap once; a restart re-runs it.
    let second = core_lib::db::bootstrap::bootstrap(&h.registry)
        .await
        .expect("re-bootstrap succeeds");
    assert!(second.success);
    assert!(
        !second.created,
        "a restart must not re-create the seed tenant"
    );

    let app = core_lib::app_router();
    let response = app
        .oneshot(
            Request::builder()
                .uri("/health")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .expect("health responds");
    assert_eq!(response.status(), axum::http::StatusCode::OK);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json, serde_json::json!({"status": "ok"}));
}
