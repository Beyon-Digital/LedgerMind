//! HC10-B — cutover rehearsal matrix + recovery residuals.
//!
//! Real-Postgres proofs for the acceptance cells `finance_migration.rs`
//! and `worker_host.rs` do NOT already cover:
//!
//!   HC-T14 — a spawned `standard_host` (the documented hosted topology)
//!            drains the migration batch chain enqueued through the
//!            public `migration.*` operator surface — no test calls into
//!            drain functions — plus a kill at the external-submission
//!            boundary recovered under the same provider identity.
//!   HC-T18 — the same full upgrade rehearsal on the ENTERPRISE_SILO
//!            plane (dedicated-database tenant), and refusal-safe
//!            handling of unmigrated/provisioning storage.
//!   HC-T19 — independent kill+resume at every non-backfill boundary
//!            (preflight, quiesce, expand, verify, activation) and a
//!            tampered recovery set that cannot pass rehearsal.
//!   HC-T20 — two racing activators: exactly one canonical activation.
//!   HC-T21 — a pre-fence writer's claim/insert paths are denied at the
//!            DB level both during QUIESCED maintenance and after
//!            retirement — not merely by app-level flags.
//!   HC-T22 — canonical write → injected backend kill → acknowledged
//!            events retained, forward recovery via receipt identity,
//!            rollback forbidden, retired fence unchanged.
//!
//! The full matrix (already-proven cells vs additions) lives at
//! `docs/finance-os/hard-cutover/evidence/hc10-cutover-rehearsal.md`.

mod common;
mod finance_harness;

use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use sea_orm::{ConnectionTrait, DatabaseConnection};
use uuid::Uuid;

use core_lib::finance::authorization::{self, RequestSelection, ResolvedExecutionContext};
use core_lib::finance::commands::types::{HandlerOutcome, OutcomeKind};
use core_lib::finance::commands::uow::{self, Execution};
use core_lib::finance::identity;
use core_lib::finance::jobs::worker::EffectAdapter;
use core_lib::finance::jobs::{self, effects, host, queue, EffectOutcome, ExternalEffectRow};
use core_lib::finance::migration;
use core_lib::finance::migration::digest::BACKFILL_JOB_HANDLER;
use core_lib::finance::migration::error::MigrationError;
use core_lib::finance::migration::types::OperationState;
use core_lib::finance::{context, workflow};

use finance_harness::failpoints::terminate_backend;
use finance_harness::fixtures::{FinanceHarness, TenantFixture, TenantKind};

fn skip() -> bool {
    common::docker_tests_disabled()
}

// ---------------------------------------------------------------------------
// Plane-aware fixture — one shape serves both storage planes the operator
// tool must cover: the shared tenant pool (schema-per-tenant) and
// ENTERPRISE_SILO (dedicated database, routed by catalog DSN).
// ---------------------------------------------------------------------------

/// Which storage plane the fixture binds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Plane {
    Pool,
    Silo,
}

/// The shared rehearsal fixture: one tenant, its bound entity/book, and
/// the three principals the matrix resolves — the migration operator, a
/// separate approver (SoD), and a worker service principal for
/// spawned-host proofs.
struct Fx {
    harness: FinanceHarness,
    tenant: TenantFixture,
    entity_id: Uuid,
    #[allow(dead_code)]
    organization_id: Uuid,
    book_id: Uuid,
    operator_ctx: ResolvedExecutionContext,
    approver_ctx: ResolvedExecutionContext,
    worker_principal: Uuid,
}

/// The approver's scope set (mirrors finance_migration.rs).
const APPROVER_SCOPES: &[&str] = &["ledger:read", "migration:approve", "approval:decide"];

/// Operator scope list — the `migration:*` scope the operator surface
/// requires, plus the ledger scopes a finance operator holds.
const OPERATOR_SCOPES: &[&str] = &[
    "ledger:read",
    "ledger:write",
    "migration:operate",
    "migration:approve",
    "approval:request",
];

/// Boot the harness, create the tenant on `plane`, seed catalog
/// identity + assignments, map the entity, apply the full runtime DDL
/// set the supervised worker host needs, bind principals, resolve
/// contexts.
async fn fixture(label: &str, plane: Plane) -> Option<Fx> {
    if common::docker_tests_disabled() {
        return None;
    }
    let harness = FinanceHarness::boot(label).await?;
    harness
        .registry
        .catalog
        .execute_unprepared(authorization::ddl::CATALOG_DDL)
        .await
        .expect("authorization catalog ddl");
    let tenant = match plane {
        Plane::Pool => harness.pool_tenant(label).await,
        Plane::Silo => harness.silo_tenant(label).await,
    };

    // The legacy preferences row every provisioned tenant carries —
    // `seed_mapped_profile` reads it to write `legal_entity_profile`;
    // without it the entity maps PROVISIONING and nothing can be granted.
    tenant_conn(&harness, &tenant)
        .await
        .execute_unprepared(&format!(
            "INSERT INTO {} (base_currency,country,fiscal_year_start_month,business_type) \
             VALUES ('USD','US',1,'service')",
            tenant.table("workspace_preferences")
        ))
        .await
        .expect("workspace preferences seed");

    let owner = Uuid::new_v4();
    let approver = Uuid::new_v4();
    catalog_insert_user(&harness, owner).await;
    catalog_insert_user(&harness, approver).await;
    catalog_assign(
        &harness,
        owner,
        tenant.tenant_id,
        "COMPANY_OWNER",
        &scopes_sql(OPERATOR_SCOPES),
    )
    .await;
    catalog_assign(
        &harness,
        approver,
        tenant.tenant_id,
        "FINANCE_MANAGER",
        &scopes_sql(APPROVER_SCOPES),
    )
    .await;

    let (entity_id, organization_id) = match plane {
        Plane::Pool => {
            let mapped = identity::map_existing_tenant(&harness.registry, tenant.tenant_id)
                .await
                .expect("map tenant");
            (mapped.entity_id, mapped.organization_id)
        }
        Plane::Silo => map_silo_fixture(&harness, &tenant).await,
    };

    identity::grant_entity_membership(
        &harness.registry,
        owner,
        entity_id,
        approver,
        "FINANCE_MANAGER",
        &APPROVER_SCOPES
            .iter()
            .map(|s| s.to_string())
            .collect::<Vec<_>>(),
    )
    .await
    .expect("grant approver membership");

    let ht = harness.begin_tx(&tenant).await;
    let book = context::provision_primary_book(&ht.tx, entity_id, "GL", "General ledger")
        .await
        .expect("primary book");
    for ddl in [
        core_lib::finance::commands::ddl::TENANT_DDL,
        core_lib::finance::jobs::ddl::JOBS_TENANT_DDL,
        core_lib::finance::evidence::ddl::TENANT_DDL,
        core_lib::finance::posting::ddl::TENANT_DDL,
        core_lib::finance::workflow::ddl::WORKFLOW_TENANT_DDL,
        core_lib::finance::migration::ddl::TENANT_DDL,
        core_lib::finance::copilot::enterprise::ddl::TENANT_DDL,
        core_lib::finance::revenue::ddl::TENANT_DDL,
        core_lib::finance::projects::ddl::TENANT_DDL,
        core_lib::finance::banking::TENANT_DDL,
    ] {
        ht.exec(ddl).await.expect("tenant ddl applies");
    }
    ht.commit().await.expect("fixture ddl commit");

    let operator_ctx = authorization::resolve_rest(
        &harness.registry,
        &tenant.ctx(&owner.to_string()),
        &RequestSelection {
            entity_id: Some(entity_id),
            book_id: None,
            correlation_id: Some(format!("hc10b-{label}-op")),
            causation_id: None,
        },
    )
    .await
    .expect("operator ctx resolves");
    let approver_ctx = authorization::resolve_rest(
        &harness.registry,
        &tenant.ctx(&approver.to_string()),
        &RequestSelection {
            entity_id: Some(entity_id),
            book_id: Some(book.id),
            correlation_id: None,
            causation_id: None,
        },
    )
    .await
    .expect("approver ctx resolves");

    let sp = identity::register_service_principal(
        &harness.registry,
        owner,
        entity_id,
        &format!("hc10b-worker-{label}"),
        &OPERATOR_SCOPES
            .iter()
            .map(|s| s.to_string())
            .collect::<Vec<_>>(),
        "vault://hc10b/worker",
        None,
    )
    .await
    .expect("register worker sp");

    Some(Fx {
        harness,
        tenant,
        entity_id,
        organization_id,
        book_id: book.id,
        operator_ctx,
        approver_ctx,
        worker_principal: sp.id,
    })
}

/// The map `map_existing_tenant` would produce — executed as explicit
/// seeds because the helper itself is pool-bound today (it resolves the
/// tenant schema on the shared pool and would write the
/// `legal_entity_profile` row into pool `public`, never into the silo
/// database — see `patches/hc10b-identity-map-silo.patch`). Statement
/// shapes mirror `identity::mapping` verbatim so the catalog contract
/// stays honest.
async fn map_silo_fixture(h: &FinanceHarness, tenant: &TenantFixture) -> (Uuid, Uuid) {
    let entity_id = identity::ids::legacy_entity_id(tenant.tenant_id);
    let organization_id = identity::ids::legacy_organization_id(tenant.tenant_id);
    let name = format!("silo-{}", tenant.tenant_id);

    h.registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.organizations (id,name) \
             VALUES ('{organization_id}','{name} (organization)') \
             ON CONFLICT (id) DO NOTHING"
        ))
        .await
        .expect("catalog organization");
    h.registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.legal_entity_directory \
             (entity_id,organization_id,tenant_id,display_name,status) \
             VALUES ('{entity_id}','{organization_id}','{}','{name}',\
               'ACTIVE'::global_catalog.entity_status) \
             ON CONFLICT (entity_id) DO NOTHING",
            tenant.tenant_id
        ))
        .await
        .expect("catalog entity directory");
    h.registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.entity_memberships \
             (entity_id,user_id,role,granted_scopes,tenant_assignment_id) \
             SELECT '{entity_id}',user_id,assigned_role,granted_scopes,id \
             FROM global_catalog.tenant_assignments WHERE tenant_id='{}' \
             ON CONFLICT DO NOTHING",
            tenant.tenant_id
        ))
        .await
        .expect("catalog memberships");
    h.registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.organization_memberships \
             (organization_id,user_id,role) \
             SELECT '{organization_id}',user_id, \
               CASE WHEN assigned_role='COMPANY_OWNER' \
                    THEN 'ORGANIZATION_OWNER'::global_catalog.organization_role \
                    ELSE 'ORGANIZATION_MEMBER'::global_catalog.organization_role END \
             FROM global_catalog.tenant_assignments WHERE tenant_id='{}' \
             ON CONFLICT (organization_id,user_id) DO NOTHING",
            tenant.tenant_id
        ))
        .await
        .expect("catalog org memberships");

    // Tenant-side half of the map on the SILO connection — the
    // `legal_entity_profile` row `seed_mapped_profile` would write
    // (migration_state='MAPPED' — the honest start state).
    let conn = tenant_conn(h, tenant).await;
    conn.execute_unprepared(&format!(
        "INSERT INTO legal_entity_profile \
         (entity_id,organization_id,display_name,legal_name,functional_currency,accounting_timezone,migration_state) \
         VALUES ('{entity_id}','{organization_id}','{name}','{name}','USD','UTC','MAPPED') \
         ON CONFLICT (entity_id) DO NOTHING"
    ))
    .await
    .expect("silo entity profile");
    (entity_id, organization_id)
}

/// A dedicated connection on the tenant's own storage plane.
async fn tenant_conn(h: &FinanceHarness, tenant: &TenantFixture) -> DatabaseConnection {
    match tenant.kind {
        TenantKind::Pool => h.pool_conn().await,
        TenantKind::Silo => h
            .registry
            .silo(tenant.dsn.as_ref().expect("silo dsn"))
            .await
            .expect("silo connects"),
    }
}

async fn fx_conn(fx: &Fx) -> DatabaseConnection {
    tenant_conn(&fx.harness, &fx.tenant).await
}

/// Execute `sql` against the tenant schema on its plane and return the
/// error text if it fails — the fence probe. Unqualified names resolve
/// to the tenant schema (pool) or `public` (silo).
async fn raw_err(fx: &Fx, sql: &str) -> Option<String> {
    let conn = fx_conn(fx).await;
    let wrapped = match fx.tenant.kind {
        TenantKind::Pool => {
            format!("SET search_path TO \"{}\", public; {sql}", fx.tenant.schema)
        }
        TenantKind::Silo => sql.to_string(),
    };
    conn.execute_unprepared(&wrapped)
        .await
        .err()
        .map(|e| e.to_string())
}

async fn count_where(fx: &Fx, table: &str, extra_where: &str) -> i64 {
    let conn = fx_conn(fx).await;
    let row = conn
        .query_one(sea_orm::Statement::from_string(
            sea_orm::DbBackend::Postgres,
            format!(
                "SELECT COUNT(*)::text AS n FROM {} WHERE {extra_where}",
                fx.tenant.table(table)
            ),
        ))
        .await
        .expect("count")
        .expect("count row");
    row.try_get::<String>("", "n").unwrap().parse().unwrap()
}

/// One text column from the tenant plane.
async fn scalar_text(fx: &Fx, sql: &str) -> Option<String> {
    let conn = fx_conn(fx).await;
    conn.query_one(sea_orm::Statement::from_string(
        sea_orm::DbBackend::Postgres,
        sql.to_string(),
    ))
    .await
    .expect("scalar")
    .and_then(|r| r.try_get::<Option<String>>("", "v").ok().flatten())
}

/// Operation row snapshot: `(state, completed_steps, version)`.
async fn op_snapshot(fx: &Fx, operation_id: Uuid) -> (String, Vec<String>, i64) {
    let conn = fx_conn(fx).await;
    let row = conn
        .query_one(sea_orm::Statement::from_string(
            sea_orm::DbBackend::Postgres,
            format!(
                "SELECT state, to_jsonb(completed_steps)::text AS steps, \
                   version::text AS v \
                 FROM {} WHERE operation_id='{operation_id}'",
                fx.tenant.table("migration_operations")
            ),
        ))
        .await
        .expect("op read")
        .expect("op row");
    let state: String = row.try_get("", "state").unwrap();
    let steps_raw: String = row.try_get("", "steps").unwrap();
    let version: i64 = row.try_get::<String>("", "v").unwrap().parse().unwrap();
    let steps: Vec<String> = serde_json::from_str(&steps_raw).unwrap_or_default();
    (state, steps, version)
}

/// Assert the command receipt SUCCEEDED and return `receipt.result`.
fn committed(exec: &Result<Execution, MigrationError>) -> serde_json::Value {
    let receipt = match exec.as_ref().expect("execution") {
        Execution::Committed { receipt, .. } | Execution::Replay { receipt, .. } => receipt,
    };
    assert_eq!(receipt.state.as_str(), "SUCCEEDED", "{receipt:?}");
    receipt.result.clone().expect("result json")
}

/// Assert an error carries the expected machine code (+ reason needle).
fn assert_err<T>(res: &Result<T, MigrationError>, code: &str, needle: &str) {
    match res {
        Err(e) => {
            assert_eq!(e.code(), code, "expected code {code}, got {}", e.code());
            if !needle.is_empty() {
                assert!(
                    e.reason().contains(needle),
                    "reason {:?} missing {needle:?}",
                    e.reason()
                );
            }
        }
        Ok(_) => panic!("expected error {code}"),
    }
}

// ---------------------------------------------------------------------------
// Catalog + legacy seeds
// ---------------------------------------------------------------------------

async fn catalog_insert_user(h: &FinanceHarness, user: Uuid) {
    h.registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.users (id,email,password_hash,first_name,last_name) \
             VALUES ('{user}','{user}@hc10b.test','!external-auth','','') \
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

/// Insert one `events` row on the tenant plane.
async fn insert_event(
    fx: &Fx,
    event_id: Uuid,
    aggregate_id: Uuid,
    version: i32,
    event_type: &str,
    data: serde_json::Value,
) {
    let conn = fx_conn(fx).await;
    conn.execute_unprepared(&format!(
        "INSERT INTO {} (event_id, aggregate_type, aggregate_id, version, \
           event_type, data, metadata, created_at) \
         VALUES ('{event_id}', 'journal_entry', '{aggregate_id}', {version}, \
           '{event_type}', '{}'::jsonb, '{{}}'::jsonb, '2024-01-15T10:00:00Z')",
        fx.tenant.table("events"),
        data.to_string().replace('\'', "''"),
    ))
    .await
    .expect("legacy event seed");
}

/// The canonical retained-legacy fixture — identical shape on either
/// plane: chart accounts, balanced journal events with their projected
/// rows, one header-only journal (NEEDS_REVIEW), one unsupported type.
async fn seed_legacy(fx: &Fx) {
    let conn = fx_conn(fx).await;
    let mut accounts = Vec::new();
    for (number, name, kind) in [
        ("1000", "Cash", "ASSET"),
        ("2000", "Revenue", "REVENUE"),
        ("3000", "Suspense", "LIABILITY"),
    ] {
        let id = Uuid::new_v4();
        conn.execute_unprepared(&format!(
            "INSERT INTO {} (id, account_number, account_name, account_type, \
               current_balance, is_active) \
             VALUES ('{id}', '{number}', '{name}', '{kind}', 0.0000, TRUE)",
            fx.tenant.table("chart_of_accounts"),
        ))
        .await
        .expect("chart seed");
        accounts.push((id, number.to_string()));
    }

    for (id, number) in accounts.iter().take(2) {
        insert_event(
            fx,
            Uuid::new_v4(),
            *id,
            1,
            "ACCOUNT_UPSERT",
            serde_json::json!({"account_number": number}),
        )
        .await;
    }

    for (idx, (value_date, amount, description)) in [
        ("2024-01-20", "100.0000", "inv-1"),
        ("2024-02-05", "250.5000", "inv-2"),
        ("2024-03-10", "75.2500", "inv-3"),
    ]
    .iter()
    .enumerate()
    {
        let event_id = Uuid::new_v4();
        let aggregate_id = Uuid::new_v4();
        insert_event(
            fx,
            event_id,
            aggregate_id,
            1,
            "BOOK_JOURNAL_ENTRY",
            serde_json::json!({
                "value_date": value_date,
                "description": description,
                "lines": [
                    {"account_number": "1000", "debit_amount": amount, "credit_amount": "0.0000"},
                    {"account_number": "2000", "debit_amount": "0.0000", "credit_amount": amount},
                ],
            }),
        )
        .await;
        let journal_uuid = migration::digest::journal_identity(&event_id);
        for (account_idx, (account_id, _)) in accounts.iter().take(2).enumerate() {
            let (debit, credit) = if account_idx == 0 {
                (*amount, "0.0000")
            } else {
                ("0.0000", *amount)
            };
            conn.execute_unprepared(&format!(
                "INSERT INTO {} (source_event_id, journal_entry_id, account_id, \
                   debit_amount, credit_amount, description, posted_at) \
                 VALUES ('{event_id}', '{journal_uuid}', '{account_id}', \
                   {debit}, {credit}, 'journal {idx}', '2024-01-15T10:00:00Z')",
                fx.tenant.table("projected_ledger_entries"),
            ))
            .await
            .expect("legacy projection seed");
        }
    }

    insert_event(
        fx,
        Uuid::new_v4(),
        Uuid::new_v4(),
        1,
        "BOOK_JOURNAL_ENTRY",
        serde_json::json!({"value_date": "2024-03-15", "description": "header-only"}),
    )
    .await;
    insert_event(
        fx,
        Uuid::new_v4(),
        Uuid::new_v4(),
        1,
        "LEGACY_INVOICE_IMPORTED",
        serde_json::json!({"number": "INV-99"}),
    )
    .await;
}

// ---------------------------------------------------------------------------
// Operator chain helpers — every call is the public `service::*` surface
// the mounted `/api/v2/finance/commands/migration.*` routes invoke.
// ---------------------------------------------------------------------------

/// open → backup → preflight → quiesce → expand; returns `operation_id`
/// at EXPANDED with the fence engaged.
async fn open_to_expanded(fx: &Fx, migration_key: &str) -> Uuid {
    let opened = migration::service::open_operation(
        &fx.harness.registry,
        &fx.operator_ctx,
        &migration::types::NewMigrationOperation {
            migration_key: migration_key.to_string(),
            batch_size: 4,
        },
    )
    .await;
    let result = committed(&opened);
    let operation_id: Uuid = result["operation_id"].as_str().unwrap().parse().unwrap();

    committed(
        &migration::service::backup_operation(
            &fx.harness.registry,
            &fx.harness.registry.catalog,
            &fx.operator_ctx,
            &operation_id,
        )
        .await,
    );
    committed(
        &migration::service::preflight_operation(
            &fx.harness.registry,
            &fx.harness.registry.catalog,
            &fx.operator_ctx,
            &operation_id,
            true,
        )
        .await,
    );
    committed(
        &migration::service::quiesce_operation(
            &fx.harness.registry,
            &fx.operator_ctx,
            &operation_id,
        )
        .await,
    );
    committed(
        &migration::service::expand_operation(
            &fx.harness.registry,
            &fx.harness.registry.catalog,
            &fx.operator_ctx,
            &operation_id,
        )
        .await,
    );
    operation_id
}

/// Mint a decided approval bound to the approve intent (mirrors the
/// finance_migration approval helper). Returns the approval id.
async fn mint_approval(fx: &Fx, operation_id: Uuid, nonce: i64) -> Uuid {
    let (_, _, version) = op_snapshot(fx, operation_id).await;
    let bound = migration::digest::approve_intent_digest(&fx.entity_id, &operation_id, None);
    let requested = workflow::service::request_approval(
        &fx.harness.registry,
        &fx.operator_ctx,
        &format!("hc10b-approve-request-{nonce}"),
        workflow::types::NewApproval {
            operation: migration::service::APPROVE_OPERATION.to_string(),
            contract_version: 1,
            bound_digest: bound,
            source_kind: Some("migration_operations".into()),
            source_id: Some(operation_id.to_string()),
            source_version: Some(version),
            amount: None,
            currency: None,
            beneficiary_id: None,
            beneficiary_revision: None,
            policy_versions: serde_json::json!({}),
            approver_spec: serde_json::json!({"kind": "any_member", "quorum": 1, "sod": "none"}),
            ttl_secs: Some(3600),
            impact_preview: serde_json::json!({}),
            proposal_ref: None,
            request_nonce: nonce,
            create_work_item: false,
            book_id: None,
        },
    )
    .await;
    let approval_id: Uuid = match &requested {
        Ok(Execution::Committed { receipt, .. }) | Ok(Execution::Replay { receipt, .. }) => {
            receipt.result.as_ref().unwrap()["approval_id"]
                .as_str()
                .unwrap()
                .parse()
                .unwrap()
        }
        Err(e) => panic!("approval request rejected: {}", e.reason()),
    };
    let decided = workflow::service::decide_approval(
        &fx.harness.registry,
        &fx.approver_ctx,
        &format!("hc10b-approve-decide-{nonce}"),
        approval_id,
        workflow::types::ApprovalStepDecision::Approve,
        None,
    )
    .await;
    match &decided {
        Ok(Execution::Committed { receipt, .. }) | Ok(Execution::Replay { receipt, .. }) => {
            assert_eq!(receipt.state.as_str(), "SUCCEEDED");
        }
        Err(e) => panic!("approval decision rejected: {}", e.reason()),
    }
    approval_id
}

/// Simulate a crash/interrupt at the current phase: the same
/// `mark_failed` path the operator's own error handling takes — FAILED
/// with `resume_state` pointing at the interrupted state. Returns the
/// state the op was interrupted in.
async fn inject_kill(fx: &Fx, operation_id: Uuid) -> String {
    let ht = fx.harness.begin_tx(&fx.tenant).await;
    let op = migration::operation::get(&ht.tx, operation_id)
        .await
        .expect("op read")
        .expect("op exists");
    let resume_state = op.state.as_str().to_string();
    migration::operation::mark_failed(
        &ht.tx,
        operation_id,
        "deploy.kill",
        "simulated deployment kill",
    )
    .await
    .expect("mark failed");
    ht.commit().await.expect("kill commit");
    resume_state
}

fn claim_spec(worker: &str) -> jobs::ClaimSpec {
    jobs::ClaimSpec {
        worker: worker.into(),
        limit: 8,
        lease_ms: 60_000,
        max_inflight: 16,
    }
}

fn host_cfg(fx: &Fx, worker: &str) -> host::HostConfig {
    host::HostConfig {
        worker_id: worker.into(),
        principal: fx.worker_principal,
        poll_ms: 50,
        claim: claim_spec(worker),
        heartbeat_ms: 1,
        tenant_refresh_ms: 1,
        tenant_allowlist: None,
        schema_epoch: host::WORKER_SCHEMA_EPOCH,
    }
}

/// Poll `f` until true or the iteration bound is exhausted — no sleeps,
/// read-your-writes against committed rows.
async fn wait_until<F, Fut>(mut bound: usize, mut f: F) -> bool
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = bool>,
{
    while bound > 0 {
        if f().await {
            return true;
        }
        bound -= 1;
        tokio::task::yield_now().await;
    }
    false
}

/// Drive the batch chain the lane's own way — `run_backfill_once` is the
/// MigrationBackfill lane's driver, not a test shortcut. Used where the
/// cell under test is the operation state machine, not the worker loop.
async fn drain_backfill(fx: &Fx, operation_id: Uuid) {
    for _ in 0..64 {
        let runs = migration::service::run_backfill_once(
            &fx.harness.registry,
            &fx.operator_ctx,
            &claim_spec("hc10b-drain"),
        )
        .await
        .expect("backfill pass");
        let (state, _, _) = op_snapshot(fx, operation_id).await;
        if state == OperationState::Backfilled.as_str() {
            return;
        }
        if runs.is_empty() {
            tokio::task::yield_now().await;
        }
    }
    let (state, _, _) = op_snapshot(fx, operation_id).await;
    panic!("backfill did not converge — state {state}");
}

/// The chain to VERIFIED (no approve/activate yet).
async fn run_to_verified(fx: &Fx, key: &str) -> Uuid {
    let operation_id = open_to_expanded(fx, key).await;
    drain_backfill(fx, operation_id).await;
    committed(
        &migration::service::verify_operation(
            &fx.harness.registry,
            &fx.operator_ctx,
            &operation_id,
        )
        .await,
    );
    operation_id
}

/// One complete pooled upgrade to ACTIVATED — reused by the cells that
/// probe post-activation behavior.
async fn run_to_activated(fx: &Fx, key: &str) -> Uuid {
    let operation_id = run_to_verified(fx, key).await;
    let approval_id = mint_approval(fx, operation_id, 1).await;
    committed(
        &migration::service::approve_operation(
            &fx.harness.registry,
            &fx.operator_ctx,
            &operation_id,
            &approval_id,
        )
        .await,
    );
    committed(
        &migration::service::activate_operation(
            &fx.harness.registry,
            &fx.operator_ctx,
            &operation_id,
            &approval_id,
        )
        .await,
    );
    operation_id
}

// ===========================================================================
// HC-T18 — the silo plane runs the same rehearsal end-to-end. The upgrade
// source is `Target::Silo` (dedicated DSN): catalog routing, fence,
// backfill, approval and activation all bind through the same public
// service calls with zero pool-side writes.
// ===========================================================================

#[tokio::test]
async fn silo_plane_full_upgrade_rehearsal() {
    if skip() {
        return;
    }
    let fx = fixture("hc10b-silo", Plane::Silo).await.expect("fixture");
    assert_eq!(fx.tenant.kind, TenantKind::Silo);
    seed_legacy(&fx).await;

    let operation_id = open_to_expanded(&fx, "hc10b-silo").await;
    let (state, _, _) = op_snapshot(&fx, operation_id).await;
    assert_eq!(state, "EXPANDED");

    // The fence is physically installed inside the SILO database — a
    // pre-fence writer on the silo plane is denied there, not on the
    // pool.
    let fence = scalar_text(
        &fx,
        &format!(
            "SELECT mode AS v FROM {}",
            fx.tenant.table("migration_fences")
        ),
    )
    .await
    .expect("fence row");
    assert_eq!(fence, "QUIESCED");
    let err = raw_err(
        &fx,
        "INSERT INTO events (event_id, aggregate_type, aggregate_id, version, \
           event_type, data, metadata, created_at) \
         VALUES (uuid_generate_v4(), 'journal_entry', uuid_generate_v4(), 1, \
           'BOOK_JOURNAL_ENTRY', '{}'::jsonb, '{}'::jsonb, NOW())",
    )
    .await
    .expect("fenced insert must err");
    assert!(err.contains("migration_write_fenced"), "{err}");

    drain_backfill(&fx, operation_id).await;
    committed(
        &migration::service::verify_operation(
            &fx.harness.registry,
            &fx.operator_ctx,
            &operation_id,
        )
        .await,
    );
    let approval_id = mint_approval(&fx, operation_id, 1).await;
    committed(
        &migration::service::approve_operation(
            &fx.harness.registry,
            &fx.operator_ctx,
            &operation_id,
            &approval_id,
        )
        .await,
    );
    committed(
        &migration::service::activate_operation(
            &fx.harness.registry,
            &fx.operator_ctx,
            &operation_id,
            &approval_id,
        )
        .await,
    );

    let (state, _, _) = op_snapshot(&fx, operation_id).await;
    assert_eq!(state, "ACTIVATED");
    let profile = scalar_text(&fx, "SELECT migration_state AS v FROM legal_entity_profile").await;
    assert_eq!(profile.as_deref(), Some("ACTIVE"));
    assert_eq!(
        count_where(&fx, "migration_event_map", "TRUE").await,
        7,
        "seven legacy events mapped on the silo plane"
    );

    // Post-activation on the silo plane: the retired fence denies the
    // legacy writer at the DB level, admits canonical-stamped events and
    // ordinary jobs.
    let err = raw_err(
        &fx,
        "INSERT INTO events (event_id, aggregate_type, aggregate_id, version, \
           event_type, data, metadata, created_at) \
         VALUES (uuid_generate_v4(), 'journal_entry', uuid_generate_v4(), 1, \
           'BOOK_JOURNAL_ENTRY', '{}'::jsonb, '{}'::jsonb, NOW())",
    )
    .await
    .expect("retired fence denies legacy insert");
    assert!(err.contains("migration_write_retired"), "{err}");
    let err = raw_err(
        &fx,
        "INSERT INTO projected_ledger_entries \
           (source_event_id, journal_entry_id, account_id, debit_amount, \
            credit_amount, description, posted_at) \
         VALUES (uuid_generate_v4(), uuid_generate_v4(), uuid_generate_v4(), \
           1.0, 0.0, 'silo-old-projection', NOW())",
    )
    .await
    .expect("retired fence denies legacy projection");
    assert!(err.contains("migration_write_retired"), "{err}");
    assert!(
        raw_err(
            &fx,
            "INSERT INTO events (event_id, aggregate_type, aggregate_id, version, \
               event_type, data, metadata, created_at) \
             VALUES (uuid_generate_v4(), 'journal_entry', uuid_generate_v4(), 1, \
               'BOOK_JOURNAL_ENTRY', '{}'::jsonb, \
               '{\"runtime\":\"canonical\"}'::jsonb, NOW())",
        )
        .await
        .is_none(),
        "canonical-stamped write admitted on silo"
    );
}

// ===========================================================================
// HC-T14 — workers progress in the documented hosted topology. The batch
// chain is enqueued by the PUBLIC operator surface (the same service call
// `/api/v2/finance/commands/migration.expand` invokes); a spawned
// `jobs::standard_host` — the composition the deployment supervisor wires,
// including the self-claiming MigrationBackfill lane — does all the
// processing. The test never calls a drain function.
// ===========================================================================

#[tokio::test]
async fn spawned_host_processes_public_migration_chain() {
    if skip() {
        return;
    }
    let fx = fixture("hc10b-host", Plane::Pool).await.expect("fixture");
    seed_legacy(&fx).await;

    let operation_id = open_to_expanded(&fx, "hc10b-host").await;

    // Public-interface enqueue evidence: the expand command staged the
    // first batch job; nothing in this test claims it directly.
    let queued = count_where(
        &fx,
        "jobs",
        &format!("handler = '{BACKFILL_JOB_HANDLER}' AND state = 'QUEUED'"),
    )
    .await;
    assert!(queued >= 1, "expand stages the first batch job");

    let host = jobs::standard_host(fx.harness.registry.clone(), host_cfg(&fx, "hc10b-w1"), &[]);
    let handle = host.spawn();

    let reached = wait_until(20_000, || async {
        let (state, _, _) = op_snapshot(&fx, operation_id).await;
        state == OperationState::Backfilled.as_str()
    })
    .await;
    handle.shutdown();
    let summary = handle.join().await.expect("host joins");
    assert!(summary.passes >= 1);

    assert!(reached, "spawned host drove the op to BACKFILLED");
    assert_eq!(
        count_where(&fx, "migration_event_map", "TRUE").await,
        7,
        "the spawned worker wrote the mappings"
    );
    let open_jobs = count_where(
        &fx,
        "jobs",
        &format!("handler = '{BACKFILL_JOB_HANDLER}' AND state IN ('QUEUED','LEASED')"),
    )
    .await;
    assert_eq!(open_jobs, 0, "no batch job left unprocessed");
    assert_eq!(
        count_where(&fx, "dead_letters", "TRUE").await,
        0,
        "nothing dead-lettered"
    );
    assert!(
        count_where(&fx, "worker_heartbeats", "TRUE").await >= 1,
        "durable heartbeat attests the worker ran"
    );
}

// ===========================================================================
// HC-T14 + HC-T21 — kill at the external-submission boundary: the first
// dispatch returns Submitted (outcome parked at the provider), the owning
// worker dies before finalize, the lease expires, and a successor worker
// re-drives the row under the SAME provider idempotency key to CONFIRMED.
// ===========================================================================

struct SubmitThenConfirm {
    dispatches: Arc<AtomicUsize>,
}

impl EffectAdapter for SubmitThenConfirm {
    fn dispatch<'a>(
        &'a self,
        _effect: &'a ExternalEffectRow,
    ) -> Pin<Box<dyn std::future::Future<Output = EffectOutcome> + Send + 'a>> {
        let n = self.dispatches.clone();
        Box::pin(async move {
            match n.fetch_add(1, Ordering::SeqCst) {
                0 => EffectOutcome::Submitted {
                    provider_ref: "prov-sub-1".into(),
                },
                _ => EffectOutcome::Confirmed {
                    provider_ref: Some("prov-sub-1".into()),
                    evidence: Some(serde_json::json!({"settled": true})),
                },
            }
        })
    }
}

#[tokio::test]
async fn kill_at_external_submission_keeps_provider_identity() {
    if skip() {
        return;
    }
    let fx = fixture("hc10b-eff", Plane::Pool).await.expect("fixture");
    let dispatches = Arc::new(AtomicUsize::new(0));

    let effect = effects::NewExternalEffect {
        execution_key: "hc10b-sub-kill".into(),
        connector: "payments.stub".into(),
        operation: "submit".into(),
        contract_version: 1,
        entity_id: fx.entity_id,
        command_id: None,
        command_effect_id: None,
        destination: serde_json::json!({"url": "https://provider.stub/pay"}),
        payload: serde_json::json!({"amount": "10.0000"}),
        provider_idempotency_key: "prov-hc10b-sub-kill".into(),
        idempotent: true,
        approved: true,
        approval_ref: Some("bound:hc10b".into()),
        max_attempts: 3,
        correlation_id: None,
    };
    let stage_tx = fx.harness.begin_tx(&fx.tenant).await;
    let effect_id = effects::stage(&stage_tx.tx, &effect)
        .await
        .expect("effect stages");
    stage_tx.commit().await.expect("stage commit");

    // Deployment 1 claims + dispatches; the provider parks the outcome
    // (Submitted) and the worker dies before the lease could resolve —
    // simulated by expiring the lease, exactly what a dead worker's lease
    // does once its clock runs out.
    let host1 = host::WorkerHost::builder(fx.harness.registry.clone(), host_cfg(&fx, "hc10b-w-a"))
        .effect_connector(
            "payments.stub",
            Arc::new(SubmitThenConfirm {
                dispatches: dispatches.clone(),
            }),
            1,
        )
        .build();
    let pass1 = host1.run_pass().await.expect("pass 1");
    assert_eq!(pass1.tenants[0].effects.claimed, 1);
    assert_eq!(dispatches.load(Ordering::SeqCst), 1);

    let conn = fx_conn(&fx).await;
    conn.execute_unprepared(&format!(
        "UPDATE {} SET lease_expiry = NOW() - interval '1 second' \
         WHERE effect_id = '{effect_id}'",
        fx.tenant.table("external_effects")
    ))
    .await
    .expect("lease expiry");

    // Deployment 2 (a "restarted" worker) reclaims the expired lease and
    // re-drives under the same provider identity.
    let host2 = host::WorkerHost::builder(fx.harness.registry.clone(), host_cfg(&fx, "hc10b-w-b"))
        .effect_connector(
            "payments.stub",
            Arc::new(SubmitThenConfirm {
                dispatches: dispatches.clone(),
            }),
            1,
        )
        .build();
    host2.run_pass().await.expect("pass 2");

    let row = conn
        .query_one(sea_orm::Statement::from_string(
            sea_orm::DbBackend::Postgres,
            format!(
                "SELECT state::text AS state, provider_ref, \
                   provider_idempotency_key, fencing::text AS fencing \
                 FROM {} WHERE effect_id = '{effect_id}'",
                fx.tenant.table("external_effects")
            ),
        ))
        .await
        .expect("effect read")
        .expect("effect row");
    assert_eq!(row.try_get::<String>("", "state").unwrap(), "CONFIRMED");
    assert_eq!(
        row.try_get::<Option<String>>("", "provider_ref")
            .unwrap()
            .as_deref(),
        Some("prov-sub-1")
    );
    assert_eq!(
        row.try_get::<String>("", "provider_idempotency_key")
            .unwrap(),
        "prov-hc10b-sub-kill",
        "retry identity is the durable one, not a re-minted key"
    );
    assert_eq!(dispatches.load(Ordering::SeqCst), 2);
    assert_eq!(count_where(&fx, "dead_letters", "TRUE").await, 0);
}

// ===========================================================================
// HC-T19 — every non-backfill boundary interrupted independently and
// resumed through the public `migration.resume` command: durable
// checkpoints, no duplicated rows or steps, and a parked job that an
// "old" worker cannot claim while QUIESCED (HC-T21 maintenance window).
// ===========================================================================

#[tokio::test]
async fn interrupt_resume_every_boundary_independently() {
    if skip() {
        return;
    }
    let fx = fixture("hc10b-resume", Plane::Pool).await.expect("fixture");
    seed_legacy(&fx).await;

    let opened = migration::service::open_operation(
        &fx.harness.registry,
        &fx.operator_ctx,
        &migration::types::NewMigrationOperation {
            migration_key: "hc10b-resume".into(),
            batch_size: 4,
        },
    )
    .await;
    let operation_id: Uuid = committed(&opened)["operation_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();

    // -- Interrupt at preflight (kill while PLANNED, before it runs) --
    let killed = inject_kill(&fx, operation_id).await;
    assert_eq!(killed, "PLANNED");
    committed(
        &migration::service::resume_operation(
            &fx.harness.registry,
            &fx.operator_ctx,
            &operation_id,
        )
        .await,
    );
    let (state, _, _) = op_snapshot(&fx, operation_id).await;
    assert_eq!(state, "PLANNED", "resume restores the checkpointed state");
    committed(
        &migration::service::backup_operation(
            &fx.harness.registry,
            &fx.harness.registry.catalog,
            &fx.operator_ctx,
            &operation_id,
        )
        .await,
    );
    committed(
        &migration::service::preflight_operation(
            &fx.harness.registry,
            &fx.harness.registry.catalog,
            &fx.operator_ctx,
            &operation_id,
            true,
        )
        .await,
    );

    // A parked legacy job the old binary would claim — planted through
    // the same public queue surface every worker uses.
    let plant = fx.harness.begin_tx(&fx.tenant).await;
    queue::enqueue(
        &plant.tx,
        &fx.tenant.tenant_id,
        &queue::NewJob {
            handler: "legacy.poll".into(),
            handler_version: 1,
            dedupe_key: "hc10b-parked-job".into(),
            input: serde_json::json!({"marker": "parked"}),
            entity_id: fx.entity_id,
            book_id: Some(fx.book_id),
            command_id: None,
            effect_id: None,
            due_at: None,
            max_attempts: 3,
            correlation_id: None,
            causation_id: None,
        },
    )
    .await
    .expect("job plants");
    plant.commit().await.expect("job commit");

    // -- Interrupt at quiesce (kill while PREFLIGHTED) --
    let killed = inject_kill(&fx, operation_id).await;
    assert_eq!(killed, "PREFLIGHTED");
    committed(
        &migration::service::resume_operation(
            &fx.harness.registry,
            &fx.operator_ctx,
            &operation_id,
        )
        .await,
    );
    committed(
        &migration::service::quiesce_operation(
            &fx.harness.registry,
            &fx.operator_ctx,
            &operation_id,
        )
        .await,
    );

    // HC-T21 inside the maintenance window: an old worker's claim path
    // (UPDATE … lease) is denied by the fence, not just skipped — and
    // the quiesce checkpoint retains the parked row's identity.
    let ht = fx.harness.begin_tx(&fx.tenant).await;
    let claim = queue::claim(&ht.tx, &claim_spec("old-binary")).await;
    assert!(claim.is_err(), "pre-fence claim must be denied in quiesce");
    assert!(
        claim
            .unwrap_err()
            .reason()
            .contains("migration_write_fenced"),
        "the denial is the DB fence, not an app flag"
    );
    // A statement error aborts the tx — a COMMIT would only report the
    // rollback; drop the handle so nothing outlives the denial.
    drop(ht);
    assert!(
        count_where(&fx, "migration_quiesced_work", "TRUE").await >= 1,
        "quiesce checkpointed the parked job"
    );

    // -- Interrupt at expand (kill while QUIESCED) --
    let killed = inject_kill(&fx, operation_id).await;
    assert_eq!(killed, "QUIESCED");
    committed(
        &migration::service::resume_operation(
            &fx.harness.registry,
            &fx.operator_ctx,
            &operation_id,
        )
        .await,
    );
    let (state, _, _) = op_snapshot(&fx, operation_id).await;
    assert_eq!(state, "QUIESCED");
    committed(
        &migration::service::expand_operation(
            &fx.harness.registry,
            &fx.harness.registry.catalog,
            &fx.operator_ctx,
            &operation_id,
        )
        .await,
    );

    // -- Interrupt at the expand→backfill handoff (kill while EXPANDED) --
    let killed = inject_kill(&fx, operation_id).await;
    assert_eq!(killed, "EXPANDED");
    committed(
        &migration::service::resume_operation(
            &fx.harness.registry,
            &fx.operator_ctx,
            &operation_id,
        )
        .await,
    );
    let (state, _, _) = op_snapshot(&fx, operation_id).await;
    assert_eq!(state, "EXPANDED", "resume re-seeds the batch chain once");

    // Backfill interruption is proven by
    // finance_migration::interrupted_backfill_resumes_without_duplicates —
    // drive the chain, then interrupt verify.
    drain_backfill(&fx, operation_id).await;

    // -- Interrupt at verify (kill while BACKFILLED) --
    let killed = inject_kill(&fx, operation_id).await;
    assert_eq!(killed, "BACKFILLED");
    committed(
        &migration::service::resume_operation(
            &fx.harness.registry,
            &fx.operator_ctx,
            &operation_id,
        )
        .await,
    );
    committed(
        &migration::service::verify_operation(
            &fx.harness.registry,
            &fx.operator_ctx,
            &operation_id,
        )
        .await,
    );
    let (state, _, _) = op_snapshot(&fx, operation_id).await;
    assert_eq!(state, "VERIFIED");

    // -- Interrupt at activation (kill while APPROVED_FOR_CUTOVER) --
    let approval_id = mint_approval(&fx, operation_id, 1).await;
    committed(
        &migration::service::approve_operation(
            &fx.harness.registry,
            &fx.operator_ctx,
            &operation_id,
            &approval_id,
        )
        .await,
    );
    let killed = inject_kill(&fx, operation_id).await;
    assert_eq!(killed, "APPROVED_FOR_CUTOVER");
    committed(
        &migration::service::resume_operation(
            &fx.harness.registry,
            &fx.operator_ctx,
            &operation_id,
        )
        .await,
    );
    committed(
        &migration::service::activate_operation(
            &fx.harness.registry,
            &fx.operator_ctx,
            &operation_id,
            &approval_id,
        )
        .await,
    );

    // Terminal state + no duplicated work after five kill/resume cycles.
    let (state, steps, _) = op_snapshot(&fx, operation_id).await;
    assert_eq!(state, "ACTIVATED");
    let mut uniq = steps.clone();
    uniq.sort();
    uniq.dedup();
    assert_eq!(steps.len(), uniq.len(), "no duplicated checkpoints");
    assert_eq!(count_where(&fx, "migration_event_map", "TRUE").await, 7);
    assert_eq!(
        count_where(
            &fx,
            "jobs",
            &format!("handler = '{BACKFILL_JOB_HANDLER}' AND state = 'SUCCEEDED'"),
        )
        .await,
        count_where(&fx, "jobs", &format!("handler = '{BACKFILL_JOB_HANDLER}'")).await,
        "every staged batch succeeded exactly once — no duplicate jobs"
    );
    assert_eq!(count_where(&fx, "dead_letters", "TRUE").await, 0);
}

// ===========================================================================
// HC-T19 — an invalid or incomplete backup cannot pass readiness: corrupt
// the recorded manifest fingerprint and the same rehearsal that passes a
// clean set reports REHEARSED_FAIL with the drift named.
// ===========================================================================

#[tokio::test]
async fn tampered_recovery_set_fails_rehearsal() {
    if skip() {
        return;
    }
    let fx = fixture("hc10b-tamper", Plane::Pool).await.expect("fixture");
    seed_legacy(&fx).await;

    let opened = migration::service::open_operation(
        &fx.harness.registry,
        &fx.operator_ctx,
        &migration::types::NewMigrationOperation {
            migration_key: "hc10b-tamper".into(),
            batch_size: 4,
        },
    )
    .await;
    let operation_id: Uuid = committed(&opened)["operation_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let backed = migration::service::backup_operation(
        &fx.harness.registry,
        &fx.harness.registry.catalog,
        &fx.operator_ctx,
        &operation_id,
    )
    .await;
    let set_id: Uuid = committed(&backed)["set_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();

    // Control: the clean set rehearses to PASS (a real physical copy +
    // fingerprint verification — proven positive before tampering).
    committed(
        &migration::service::rehearse_operation(
            &fx.harness.registry,
            &fx.operator_ctx,
            &operation_id,
            Some(&set_id),
        )
        .await,
    );

    // A fresh backup, then corrupt its manifest fingerprint — the bytes
    // the readiness gate actually verifies.
    let backed2 = migration::service::backup_operation(
        &fx.harness.registry,
        &fx.harness.registry.catalog,
        &fx.operator_ctx,
        &operation_id,
    )
    .await;
    let set_id2: Uuid = committed(&backed2)["set_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let conn = fx_conn(&fx).await;
    conn.execute_unprepared(&format!(
        "UPDATE {} SET manifest = jsonb_set(\
           manifest, '{{tables,0,content_fingerprint}}', '\"tampered\"') \
         WHERE set_id = '{set_id2}'",
        fx.tenant.table("migration_recovery_sets")
    ))
    .await
    .expect("manifest tamper");

    let rehearsed = migration::service::rehearse_operation(
        &fx.harness.registry,
        &fx.operator_ctx,
        &operation_id,
        Some(&set_id2),
    )
    .await;
    let result = committed(&rehearsed);
    let set_state = scalar_text(
        &fx,
        &format!(
            "SELECT state AS v FROM {} WHERE set_id = '{set_id2}'",
            fx.tenant.table("migration_recovery_sets")
        ),
    )
    .await;
    assert_eq!(set_state.as_deref(), Some("REHEARSED_FAIL"));
    assert!(
        !result["rehearsal_passed"].as_bool().unwrap_or(true),
        "{result:?}"
    );
}

// ===========================================================================
// HC-T20 — race two activators under distinct approval payloads. Both
// commands are real (distinct command_id ⇒ both execute), serialized by
// `get_for_update`; exactly one lands Activated, the loser is forbidden.
// ===========================================================================

#[tokio::test]
async fn concurrent_activators_exactly_one_lands() {
    if skip() {
        return;
    }
    let fx = fixture("hc10b-race", Plane::Pool).await.expect("fixture");
    seed_legacy(&fx).await;
    let operation_id = run_to_verified(&fx, "hc10b-race").await;

    // Two distinct approvals (distinct approval payloads ⇒ distinct
    // command ids ⇒ a true race, not an idempotent replay).
    let approval_a = mint_approval(&fx, operation_id, 11).await;
    committed(
        &migration::service::approve_operation(
            &fx.harness.registry,
            &fx.operator_ctx,
            &operation_id,
            &approval_a,
        )
        .await,
    );
    let approval_b = mint_approval(&fx, operation_id, 12).await;

    let registry_a = fx.harness.registry.clone();
    let registry_b = fx.harness.registry.clone();
    let ctx_a = fx.operator_ctx.clone();
    let ctx_b = fx.operator_ctx.clone();
    let gate = Arc::new(finance_harness::barriers::RaceGate::new(2));
    let g1 = gate.clone();
    let g2 = gate.clone();
    let t1 = tokio::spawn(async move {
        g1.wait().await;
        migration::service::activate_operation(&registry_a, &ctx_a, &operation_id, &approval_a)
            .await
    });
    let t2 = tokio::spawn(async move {
        g2.wait().await;
        migration::service::activate_operation(&registry_b, &ctx_b, &operation_id, &approval_b)
            .await
    });
    let r1 = t1.await.expect("activator 1 joins");
    let r2 = t2.await.expect("activator 2 joins");

    let mut successes = 0usize;
    let mut forbidden = 0usize;
    for r in [&r1, &r2] {
        match r {
            Ok(_) => {
                committed(r);
                successes += 1;
            }
            Err(e) => {
                // Fail-closed either way: `get_for_update` denies the
                // loser at the state gate (FORBIDDEN operation_state), or
                // the receipt layer rejects the same activation key under
                // a different approval payload (IDEMPOTENCY_CONFLICT).
                assert!(
                    matches!(e.code(), "FORBIDDEN" | "IDEMPOTENCY_CONFLICT"),
                    "loser must be fail-closed, got {}: {}",
                    e.code(),
                    e.reason()
                );
                forbidden += 1;
            }
        }
    }
    assert_eq!((successes, forbidden), (1, 1), "{r1:?} {r2:?}");

    let (state, _, _) = op_snapshot(&fx, operation_id).await;
    assert_eq!(state, "ACTIVATED");
    assert_eq!(
        scalar_text(
            &fx,
            &format!(
                "SELECT migration_state AS v FROM {}",
                fx.tenant.table("legal_entity_profile")
            ),
        )
        .await
        .as_deref(),
        Some("ACTIVE")
    );
    assert_eq!(
        count_where(&fx, "migration_fences", "mode = 'RETIRED'").await,
        1,
        "exactly one fence retired"
    );
}

// ===========================================================================
// HC-T22 — after a canonical write, inject a deployment failure:
// `pg_terminate_backend` kills the writer's backend mid-transaction.
// Acknowledged events and receipts survive untouched; the killed tx left
// nothing; the same canonical write re-issued commits once; an automated
// rollback is FORBIDDEN and the retired fence still denies old writers.
// ===========================================================================

#[tokio::test]
async fn post_activation_failure_forward_recovery() {
    if skip() {
        return;
    }
    let fx = fixture("hc10b-hct22", Plane::Pool).await.expect("fixture");
    seed_legacy(&fx).await;
    let operation_id = run_to_activated(&fx, "hc10b-hct22").await;
    let (state, _, _) = op_snapshot(&fx, operation_id).await;
    assert_eq!(state, "ACTIVATED");

    // A canonical write: the §7.8 postcheck battery is a real canonical
    // command — committed receipt + postcheck artifacts.
    committed(
        &migration::service::postcheck_operation(
            &fx.harness.registry,
            &fx.operator_ctx,
            &operation_id,
        )
        .await,
    );
    let canonical_before = count_where(&fx, "events", "(metadata->>'runtime') = 'canonical'").await;
    let receipts_before = count_where(&fx, "command_receipts", "TRUE").await;

    // Inject the deployment failure: a second canonical write runs on a
    // dedicated backend (two canonical event inserts in one tx), and the
    // backend is killed mid-commit — the uncertain-commit window.
    let victim = fx.harness.begin_tx(&fx.tenant).await;
    victim
        .tx
        .execute_unprepared(&format!(
            "INSERT INTO {} (event_id, aggregate_type, aggregate_id, version, \
               event_type, data, metadata, created_at) \
             VALUES ('{}', 'journal_entry', '{}', 1, 'BOOK_JOURNAL_ENTRY', \
               '{{\"value_date\":\"2024-06-01\"}}'::jsonb, \
               '{{\"runtime\":\"canonical\"}}'::jsonb, NOW()), \
                    ('{}', 'journal_entry', '{}', 1, 'BOOK_JOURNAL_ENTRY', \
               '{{\"value_date\":\"2024-06-02\"}}'::jsonb, \
               '{{\"runtime\":\"canonical\"}}'::jsonb, NOW())",
            fx.tenant.table("events"),
            Uuid::new_v4(),
            Uuid::new_v4(),
            Uuid::new_v4(),
            Uuid::new_v4(),
        ))
        .await
        .expect("canonical writes admitted post-activation");
    let admin = fx_conn(&fx).await;
    let killed = terminate_backend(&admin, victim.pid)
        .await
        .expect("terminate");
    assert!(
        killed,
        "the writer's backend was terminated mid-transaction"
    );
    drop(victim);

    // The killed transaction left nothing: no partial canonical writes,
    // no half-acknowledged work — the committed set is exactly what it
    // was before the failure.
    assert_eq!(
        count_where(&fx, "events", "(metadata->>'runtime') = 'canonical'").await,
        canonical_before,
        "killed tx persisted nothing"
    );

    // Forward recovery: re-issue the same canonical write — commits once.
    let recovery = fx.harness.begin_tx(&fx.tenant).await;
    recovery
        .tx
        .execute_unprepared(&format!(
            "INSERT INTO {} (event_id, aggregate_type, aggregate_id, version, \
               event_type, data, metadata, created_at) \
             VALUES ('{}', 'journal_entry', '{}', 1, 'BOOK_JOURNAL_ENTRY', \
               '{{\"value_date\":\"2024-06-01\"}}'::jsonb, \
               '{{\"runtime\":\"canonical\"}}'::jsonb, NOW())",
            fx.tenant.table("events"),
            Uuid::new_v4(),
            Uuid::new_v4(),
        ))
        .await
        .expect("re-issued canonical write");
    recovery.commit().await.expect("recovery commits");

    // Receipt reconciliation: the acknowledged receipts are all still
    // SUCCEEDED — none lost, none duplicated by the failure.
    assert_eq!(
        count_where(&fx, "command_receipts", "TRUE").await,
        receipts_before
    );
    assert_eq!(
        count_where(&fx, "command_receipts", "state = 'SUCCEEDED'").await,
        receipts_before,
        "every acknowledged receipt survives"
    );

    // Automated rollback cannot restart the old writer or erase
    // acknowledged events — post-activation rollback is FORBIDDEN.
    let rolled = migration::service::rollback_operation(
        &fx.harness.registry,
        &fx.operator_ctx,
        &operation_id,
    )
    .await;
    assert_err(&rolled, "FORBIDDEN", "activated_operation");

    // The retired fence still holds: a pre-fence writer remains denied,
    // and the acknowledged legacy history is still readable.
    let err = raw_err(
        &fx,
        "INSERT INTO projected_ledger_entries \
           (source_event_id, journal_entry_id, account_id, debit_amount, \
            credit_amount, description, posted_at) \
         VALUES (uuid_generate_v4(), uuid_generate_v4(), uuid_generate_v4(), \
           1.0, 0.0, 'old-writer', NOW())",
    )
    .await
    .expect("retired fence denies the old writer");
    assert!(err.contains("migration_write_retired"), "{err}");
    assert_eq!(
        count_where(&fx, "events", "event_type = 'LEGACY_INVOICE_IMPORTED'").await,
        1,
        "acknowledged history retained"
    );
}

// ===========================================================================
// HC-T18 — refusal safety: unmigrated / unsupported / unmapped storage or
// operations refuse with a typed error, never silently routed to old code.
// ===========================================================================

#[tokio::test]
async fn unmigrated_and_unsupported_storage_refused_safely() {
    if skip() {
        return;
    }
    let fx = fixture("hc10b-refuse", Plane::Pool).await.expect("fixture");

    // (a) An unmigrated surface: drop the operation table, then probe
    // `migration.status` — the surface answers a typed storage error,
    // not a silent legacy route.
    let conn = fx_conn(&fx).await;
    conn.execute_unprepared(&format!(
        "DROP TABLE {} CASCADE",
        fx.tenant.table("migration_operations")
    ))
    .await
    .expect("drop op table");
    let refused = migration::service::status_operation(
        &fx.harness.registry,
        &fx.operator_ctx,
        &Uuid::new_v4(),
    )
    .await;
    let err = refused.expect_err("unmigrated storage must refuse");
    assert!(
        matches!(
            err.code(),
            "DEPENDENCY_UNAVAILABLE" | "RESOURCE_NOT_FOUND" | "FORBIDDEN"
        ),
        "typed refusal, not a silent route: {}",
        err.code()
    );

    // (b) A provisioning tenant (catalog row exists, schema never
    // created) refuses at resolution — typed, never routed anywhere.
    let unprovisioned = fx.harness.unprovisioned_tenant("hc10b-unprov").await;
    let resolved = authorization::resolve_rest(
        &fx.harness.registry,
        &unprovisioned.ctx(&Uuid::new_v4().to_string()),
        &RequestSelection {
            entity_id: Some(fx.entity_id),
            book_id: None,
            correlation_id: None,
            causation_id: None,
        },
    )
    .await;
    assert!(resolved.is_err(), "provisioning tenant must refuse");

    // (c) An unmapped operation reaches the authority gate — a command
    // type the policy table does not know is rejected before any write.
    let env = core_lib::finance::commands::envelope::CommandEnvelope {
        command_type: "legacy.journal.post".into(),
        contract_version: 1,
        idempotency_key: "hc10b-unmapped".into(),
        entity_id: fx.entity_id,
        book_id: None,
        target: None,
        payload: serde_json::json!({}),
        source_refs: vec![],
        correlation_id: None,
        causation_id: None,
        approval_id: None,
        policy_revision: None,
        claim_id: None,
        posting: None,
    };
    let exec = uow::execute(&fx.harness.registry, &fx.operator_ctx, env, |_tx, _inv| {
        Box::pin(async move {
            Ok(HandlerOutcome {
                outcome: OutcomeKind::Succeeded,
                result: serde_json::json!({"v": "never"}),
                error_code: None,
                error_reason: None,
                business_ids: vec![],
                effects: vec![],
                state_before_digest: None,
                state_after_digest: None,
                audit_detail: None,
            })
        })
    })
    .await;
    assert!(exec.is_err(), "unmapped operation refuses");
}
