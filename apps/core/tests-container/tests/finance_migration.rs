//! P11 real-Postgres proofs for the migration operator (handoff §18,
//! §25 acceptance): the expand → backfill → verify → activate state
//! machine over retained legacy rows — resumable batches as leased jobs,
//! zero duplicated postings after a kill/resume, deterministic mapped
//! identities, per-tenant parity evidence, approval-bound activation,
//! replay-context side-effect isolation, and §18.4 additive-only
//! rollback.
//!
//! Same `#[path]`-include technique as `finance_workflow.rs` — the module
//! files resolve `crate::` references through the shims below, so the
//! bytes under test are identical to the post-wiring build. The tenant
//! DDL is `include_str!`'d by `migration/ddl.rs`, byte-identical to the
//! proposed tenant_template migration.
//!
//! No sleeps: batch-chain claims are read-your-writes after each commit;
//! resume gaps come from `mark_failed` checkpoints, not timing.

mod common;
mod finance_harness;

// ---- crate-path shims for the #[path]-included module files -------------
mod db {
    pub use core_lib::db::*;
}
mod errors {
    pub use core_lib::errors::*;
}
mod finance {
    pub mod context {
        pub use core_lib::finance::context::*;
    }
    pub mod authorization {
        pub use core_lib::finance::authorization::*;
    }
    pub mod commands {
        pub use core_lib::finance::commands::*;
    }
    pub mod jobs {
        pub use core_lib::finance::jobs::*;
    }
    pub mod evidence {
        pub use core_lib::finance::evidence::*;
    }
    pub mod posting {
        pub use core_lib::finance::posting::*;
    }
    pub mod workflow {
        pub use core_lib::finance::workflow::*;
    }
}

#[allow(dead_code)]
#[path = "../../src/finance/migration/activate.rs"]
mod activate;
#[allow(dead_code)]
#[path = "../../src/finance/migration/approve.rs"]
mod approve;
#[allow(dead_code)]
#[path = "../../src/finance/migration/backfill.rs"]
mod backfill;
#[allow(dead_code)]
#[path = "../../src/finance/migration/ddl.rs"]
mod ddl;
#[allow(dead_code)]
#[path = "../../src/finance/migration/digest.rs"]
mod digest;
#[allow(dead_code)]
#[path = "../../src/finance/migration/error.rs"]
mod error;
#[allow(dead_code)]
#[path = "../../src/finance/migration/expand.rs"]
mod expand;
#[allow(dead_code)]
#[path = "../../src/finance/migration/external.rs"]
mod external;
#[allow(dead_code)]
#[path = "../../src/finance/migration/fence.rs"]
mod fence;
#[allow(dead_code)]
#[path = "../../src/finance/migration/operation.rs"]
mod operation;
#[allow(dead_code)]
#[path = "../../src/finance/migration/postcheck.rs"]
mod postcheck;
#[allow(dead_code)]
#[path = "../../src/finance/migration/preflight.rs"]
mod preflight;
#[allow(dead_code)]
#[path = "../../src/finance/migration/recovery.rs"]
mod recovery;
#[allow(dead_code)]
#[path = "../../src/finance/migration/replay.rs"]
mod replay;
#[allow(dead_code)]
#[path = "../../src/finance/migration/rowutil.rs"]
mod rowutil;
#[allow(dead_code)]
#[path = "../../src/finance/migration/service.rs"]
mod service;
#[allow(dead_code)]
#[path = "../../src/finance/migration/status.rs"]
mod status;
#[allow(dead_code)]
#[path = "../../src/finance/migration/transition.rs"]
mod transition;
#[allow(dead_code)]
#[path = "../../src/finance/migration/types.rs"]
mod types;
#[allow(dead_code)]
#[path = "../../src/finance/migration/verify.rs"]
mod verify;

// `super::ACTIVATE_OPERATION` / `super::BACKFILL_OPERATION` inside the
// included files resolve against the test-crate root.
use service::{ACTIVATE_OPERATION, APPROVE_OPERATION, BACKFILL_OPERATION};

use sea_orm::{ConnectionTrait, Statement};
use uuid::Uuid;

use core_lib::finance::commands::uow::Execution;
use core_lib::finance::jobs;
use core_lib::finance::{authorization, context, identity, workflow};
use core_lib::workspaces::OWNER_SCOPES;
use finance_harness::fixtures::{FinanceHarness, TenantFixture};
use types::{MigrationOperation, NewMigrationOperation, OperationState};
use workflow::types::{ApprovalStepDecision, NewApproval};

fn skip() -> bool {
    common::docker_tests_disabled()
}

// ---------------------------------------------------------------------------
// fixture — pool tenant, owner + approver members, entity, every DDL layer
// the operator touches, and the migration tables on top.
// ---------------------------------------------------------------------------

struct Fx {
    harness: FinanceHarness,
    tenant: TenantFixture,
    entity_id: Uuid,
    /// Entity-wide operator ctx (book scope None — matches activation's
    /// entity-level approval scope).
    operator_ctx: authorization::ResolvedExecutionContext,
    approver_ctx: authorization::ResolvedExecutionContext,
}

const APPROVER_SCOPES: &[&str] = &[
    "ledger:read",
    "ledger:write",
    "workspace:read",
    "invoice:approve",
];

/// The migration operator's granted scopes — OWNER scopes plus the
/// operator-plane `migration:operate` (never part of OWNER_SCOPES).
fn operator_scopes() -> Vec<&'static str> {
    let mut s: Vec<&'static str> = OWNER_SCOPES.to_vec();
    s.push(service::MIGRATION_OPERATOR_SCOPE);
    s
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
    let approver = Uuid::new_v4();
    catalog_insert_user(&harness, owner).await;
    catalog_insert_user(&harness, approver).await;
    let operator_scope_list = operator_scopes();
    catalog_assign(
        &harness,
        owner,
        tenant.tenant_id,
        "COMPANY_OWNER",
        &scopes_sql(&operator_scope_list),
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

    let mapped = identity::map_existing_tenant(&harness.registry, tenant.tenant_id)
        .await
        .expect("map tenant");
    identity::grant_entity_membership(
        &harness.registry,
        owner,
        mapped.entity_id,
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
    let book = context::provision_primary_book(&ht.tx, mapped.entity_id, "GL", "General ledger")
        .await
        .expect("primary book");
    ht.exec(core_lib::finance::commands::ddl::TENANT_DDL)
        .await
        .expect("commands ddl");
    ht.exec(core_lib::finance::jobs::ddl::JOBS_TENANT_DDL)
        .await
        .expect("jobs ddl");
    ht.exec(core_lib::finance::evidence::ddl::TENANT_DDL)
        .await
        .expect("evidence ddl");
    ht.exec(core_lib::finance::posting::ddl::TENANT_DDL)
        .await
        .expect("posting ddl");
    ht.exec(core_lib::finance::workflow::ddl::WORKFLOW_TENANT_DDL)
        .await
        .expect("workflow ddl");
    ht.exec(ddl::TENANT_DDL).await.expect("migration ddl");
    ht.commit().await.expect("fixture ddl commit");

    // Migration authority is an explicit transport grant as well as a
    // catalog grant; it is deliberately absent from ordinary owner tokens.
    let mut operator_perimeter = tenant.ctx(&owner.to_string());
    operator_perimeter.scopes = operator_scope_list.iter().map(|s| s.to_string()).collect();
    let operator_ctx = authorization::resolve_rest(
        &harness.registry,
        &operator_perimeter,
        &authorization::RequestSelection {
            entity_id: Some(mapped.entity_id),
            book_id: None,
            correlation_id: Some("corr-p11".into()),
            causation_id: None,
        },
    )
    .await
    .expect("operator ctx");
    let mut approver_perimeter = tenant.ctx(&approver.to_string());
    approver_perimeter.scopes = APPROVER_SCOPES.iter().map(|s| s.to_string()).collect();
    let approver_ctx = authorization::resolve_rest(
        &harness.registry,
        &approver_perimeter,
        &authorization::RequestSelection {
            entity_id: Some(mapped.entity_id),
            book_id: Some(book.id),
            correlation_id: None,
            causation_id: None,
        },
    )
    .await
    .expect("approver ctx");

    Some(Fx {
        harness,
        tenant,
        entity_id: mapped.entity_id,
        operator_ctx,
        approver_ctx,
    })
}

async fn catalog_insert_user(h: &FinanceHarness, user: Uuid) {
    h.registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.users (id,email,password_hash,first_name,last_name) \
             VALUES ('{user}','{user}@migration.test','!external-auth','','') \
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
// legacy seed — a realistic retained fixture: account upserts, balanced
// journal events (+matching projected rows), a header-only journal
// (needs_review), and one unsupported event type.
// ---------------------------------------------------------------------------

struct SeedIds {
    mapped_events: Vec<Uuid>,
    review_event: Uuid,
    unsupported_event: Uuid,
}

/// Insert `data` as one `events` row (aggregate JOURNAL by default) and
/// return its stable `event_id`.
async fn insert_event(
    fx: &Fx,
    event_id: Uuid,
    aggregate_id: Uuid,
    version: i32,
    event_type: &str,
    data: serde_json::Value,
) {
    let pool = fx.harness.pool_conn().await;
    pool.execute_unprepared(&format!(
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

async fn seed_legacy(fx: &Fx) -> SeedIds {
    let pool = fx.harness.pool_conn().await;
    // Two chart accounts the journals post against.
    let mut accounts = Vec::new();
    for (number, name, kind) in [
        ("1000", "Cash", "ASSET"),
        ("2000", "Revenue", "REVENUE"),
        ("3000", "Suspense", "LIABILITY"),
    ] {
        let id = Uuid::new_v4();
        pool.execute_unprepared(&format!(
            "INSERT INTO {} (id, account_number, account_name, account_type, \
               current_balance, is_active) \
             VALUES ('{id}', '{number}', '{name}', '{kind}', 0.0000, TRUE)",
            fx.tenant.table("chart_of_accounts"),
        ))
        .await
        .expect("chart seed");
        accounts.push((id, number.to_string()));
    }

    // Two legacy account-upsert events — already materialized in the
    // chart, classified ACCOUNTED by the map.
    for (i, (id, number)) in accounts.iter().take(2).enumerate() {
        insert_event(
            fx,
            Uuid::new_v4(),
            *id,
            1,
            "ACCOUNT_UPSERT",
            serde_json::json!({"account_number": number}),
        )
        .await;
        let _ = i;
    }

    // Three balanced journal events, each carrying a `lines` array —
    // plus the projected_ledger_entries rows the legacy projection wrote.
    let mut mapped_events = Vec::new();
    let journal_specs: [(&str, &str, &str); 3] = [
        ("2024-01-20", "100.0000", "inv-1"),
        ("2024-02-05", "250.5000", "inv-2"),
        ("2024-03-10", "75.2500", "inv-3"),
    ];
    for (idx, (value_date, amount, description)) in journal_specs.iter().enumerate() {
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
        mapped_events.push(event_id);
        // The legacy projection wrote one row per line into
        // projected_ledger_entries — parity compares against these.
        let journal_uuid = digest::journal_identity(&event_id);
        for (account_idx, (account_id, _)) in accounts.iter().take(2).enumerate() {
            let (debit, credit) = if account_idx == 0 {
                (*amount, "0.0000")
            } else {
                ("0.0000", *amount)
            };
            pool.execute_unprepared(&format!(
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

    // Header-only journal — no `lines` array. Needs review, never
    // fabricated (§18.2 do-not).
    let review_event = Uuid::new_v4();
    insert_event(
        fx,
        review_event,
        Uuid::new_v4(),
        1,
        "BOOK_JOURNAL_ENTRY",
        serde_json::json!({"value_date": "2024-03-15", "description": "header-only"}),
    )
    .await;

    // One unsupported legacy event type — preserved + classified.
    let unsupported_event = Uuid::new_v4();
    insert_event(
        fx,
        unsupported_event,
        Uuid::new_v4(),
        1,
        "LEGACY_INVOICE_IMPORTED",
        serde_json::json!({"number": "INV-99"}),
    )
    .await;

    SeedIds {
        mapped_events,
        review_event,
        unsupported_event,
    }
}

// ---------------------------------------------------------------------------
// helpers
// ---------------------------------------------------------------------------

async fn read_op(fx: &Fx, operation_id: Uuid) -> MigrationOperation {
    let ht = fx.harness.begin_tx(&fx.tenant).await;
    let op = operation::get(&ht.tx, operation_id)
        .await
        .expect("op read")
        .expect("op exists");
    ht.rollback().await.expect("rollback");
    op
}

async fn map_disposition(fx: &Fx, event_id: Uuid) -> String {
    let pool = fx.harness.pool_conn().await;
    pool.query_one(Statement::from_string(
        sea_orm::DbBackend::Postgres,
        format!(
            "SELECT disposition FROM {} WHERE source_event_id = '{event_id}'",
            fx.tenant.table("migration_event_map"),
        ),
    ))
    .await
    .unwrap()
    .unwrap()
    .try_get::<String>("", "disposition")
    .unwrap()
}

fn committed(exec: &Result<Execution, error::MigrationError>) -> serde_json::Value {
    let receipt = match exec.as_ref().expect("execution") {
        Execution::Committed { receipt, .. } | Execution::Replay { receipt, .. } => receipt,
    };
    assert_eq!(receipt.state.as_str(), "SUCCEEDED", "{receipt:?}");
    receipt.result.clone().expect("result json")
}

fn committed_cmd(
    exec: &Result<Execution, core_lib::finance::commands::error::CommandError>,
) -> serde_json::Value {
    let receipt = match exec.as_ref().expect("execution") {
        Execution::Committed { receipt, .. } | Execution::Replay { receipt, .. } => receipt,
    };
    assert_eq!(receipt.state.as_str(), "SUCCEEDED", "{receipt:?}");
    receipt.result.clone().expect("result json")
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
        .expect("count query")
        .expect("row");
    row.try_get::<String>("", "n").unwrap().parse().unwrap()
}

/// The §7 operator chain up to EXPANDED: open → backup → preflight
/// (review findings accepted — the seeded fixture always carries a
/// header-only journal + one unsupported type) → quiesce → expand.
async fn open_quiesce_expand(fx: &Fx, key: &str, batch_size: i32) -> Uuid {
    let opened = service::open_operation(
        &fx.harness.registry,
        &fx.operator_ctx,
        &NewMigrationOperation {
            migration_key: key.to_string(),
            batch_size,
        },
    )
    .await;
    let result = committed(&opened);
    let operation_id: Uuid = result["operation_id"].as_str().unwrap().parse().unwrap();
    assert_eq!(result["created"], true);
    let backed = service::backup_operation(
        &fx.harness.registry,
        &fx.harness.registry.catalog,
        &fx.operator_ctx,
        &operation_id,
    )
    .await;
    committed(&backed);
    let pref = service::preflight_operation(
        &fx.harness.registry,
        &fx.harness.registry.catalog,
        &fx.operator_ctx,
        &operation_id,
        true,
    )
    .await;
    committed(&pref);
    let quiesced =
        service::quiesce_operation(&fx.harness.registry, &fx.operator_ctx, &operation_id).await;
    committed(&quiesced);
    assert_eq!(
        read_op(fx, operation_id).await.state,
        OperationState::Quiesced
    );
    let expanded = service::expand_operation(
        &fx.harness.registry,
        &fx.harness.registry.catalog,
        &fx.operator_ctx,
        &operation_id,
    )
    .await;
    committed(&expanded);
    let op = read_op(fx, operation_id).await;
    assert_eq!(op.state, OperationState::Expanded);
    assert!(op.book_id.is_some());
    assert!(op.replay_principal_id.is_some());
    operation_id
}

/// Claim and run chained batch jobs until the stream drains.
async fn drain(fx: &Fx, operation_id: Uuid, max_rounds: usize) {
    let spec = jobs::ClaimSpec {
        worker: "p11-driver".to_string(),
        limit: 4,
        lease_ms: 30_000,
        max_inflight: 8,
    };
    for _ in 0..max_rounds {
        let runs = service::run_backfill_once(&fx.harness.registry, &fx.operator_ctx, &spec)
            .await
            .expect("driver run");
        for run in &runs {
            if !run.succeeded {
                // A stale-epoch job may land after the fresh chain already
                // advanced past its seq — it dies loudly on the seq guard,
                // which is the designed outcome.
                let err = run.error.as_ref().expect("failure carries an error");
                assert_eq!(err.code(), "FORBIDDEN", "unexpected batch failure: {err:?}");
                assert!(
                    err.reason().contains("batch_seq_stale"),
                    "unexpected batch failure reason: {err:?}"
                );
            }
        }
        let op = read_op(fx, operation_id).await;
        if op.state == OperationState::Backfilled {
            return;
        }
    }
    panic!("backfill did not drain within {max_rounds} rounds");
}

// ---------------------------------------------------------------------------
// §25 — fresh-tenant upgrade: the whole operator path in one pass.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn fresh_tenant_expand_backfill_verify_activate() {
    if skip() {
        return;
    }
    let fx = fixture("p11-fresh").await.expect("fixture");
    let seed = seed_legacy(&fx).await;

    let operation_id = open_quiesce_expand(&fx, "fresh-upgrade", 4).await;
    drain(&fx, operation_id, 8).await;

    let op = read_op(&fx, operation_id).await;
    assert_eq!(op.state, OperationState::Backfilled);
    assert_eq!(op.mapped_count, 3);
    assert_eq!(op.accounted_count, 2);
    assert_eq!(op.needs_review_count, 1);
    assert_eq!(op.unsupported_count, 1);
    // The chain committed every batch job — no stragglers.
    assert_eq!(
        count_rows(&fx, "jobs", "WHERE state IN ('QUEUED','LEASED')").await,
        0
    );

    let verified =
        service::verify_operation(&fx.harness.registry, &fx.operator_ctx, &operation_id).await;
    committed(&verified);
    let op = read_op(&fx, operation_id).await;
    assert_eq!(op.state, OperationState::Verified);
    assert_eq!(op.latest_parity_state.as_deref(), Some("PASS"));

    // Every retained event is classified exactly once; mapped journals
    // carry the deterministic identity.
    assert_eq!(count_rows(&fx, "migration_event_map", "").await, 7);
    assert_eq!(
        count_rows(&fx, "book_journals", "WHERE source_event_id IS NOT NULL").await,
        3
    );
    for event_id in &seed.mapped_events {
        let pool = fx.harness.pool_conn().await;
        let row = pool
            .query_one(Statement::from_string(
                sea_orm::DbBackend::Postgres,
                format!(
                    "SELECT COUNT(*)::text AS n FROM {} WHERE source_event_id = '{event_id}'",
                    fx.tenant.table("book_journals"),
                ),
            ))
            .await
            .unwrap()
            .unwrap();
        let n: i64 = row.try_get::<String>("", "n").unwrap().parse().unwrap();
        assert_eq!(n, 1, "one journal per mapped event");
    }
    assert_eq!(
        map_disposition(&fx, seed.review_event).await,
        "NEEDS_REVIEW",
        "header-only journal flagged for review, never fabricated"
    );
    assert_eq!(
        map_disposition(&fx, seed.unsupported_event).await,
        "UNSUPPORTED",
        "unsupported event preserved + explicitly classified"
    );

    // §7.6 — governed consent: a workflow approval bound to the
    // approve intent, decided by the approver, consumed at
    // `migration.approve`; activation re-validates the recorded binding.
    let op = read_op(&fx, operation_id).await;
    let bound = digest::approve_intent_digest(&fx.entity_id, &operation_id, None);
    let requested = workflow::service::request_approval(
        &fx.harness.registry,
        &fx.operator_ctx,
        "p11-approve-request",
        NewApproval {
            operation: APPROVE_OPERATION.to_string(),
            contract_version: 1,
            bound_digest: bound.clone(),
            source_kind: Some("migration_operations".into()),
            source_id: Some(operation_id.to_string()),
            source_version: Some(op.version),
            amount: None,
            currency: None,
            beneficiary_id: None,
            beneficiary_revision: None,
            policy_versions: serde_json::json!({}),
            approver_spec: serde_json::json!({"kind": "any_member", "quorum": 1, "sod": "none"}),
            ttl_secs: Some(3600),
            impact_preview: serde_json::json!({}),
            proposal_ref: None,
            request_nonce: 1,
            create_work_item: false,
            book_id: None,
        },
    )
    .await;
    let approval_id: Uuid = committed_cmd(&requested)["approval_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let decided = workflow::service::decide_approval(
        &fx.harness.registry,
        &fx.approver_ctx,
        "p11-approve-decide",
        approval_id,
        ApprovalStepDecision::Approve,
        None,
    )
    .await;
    committed_cmd(&decided);

    let approved = service::approve_operation(
        &fx.harness.registry,
        &fx.operator_ctx,
        &operation_id,
        &approval_id,
    )
    .await;
    committed(&approved);
    let op = read_op(&fx, operation_id).await;
    assert_eq!(op.state, OperationState::ApprovedForCutover);

    // Activation on the §7 path re-validates the recorded binding — no
    // second workflow approval is consumed.
    let activated = service::activate_operation(
        &fx.harness.registry,
        &fx.operator_ctx,
        &operation_id,
        &Uuid::nil(),
    )
    .await;
    committed(&activated);
    let op = read_op(&fx, operation_id).await;
    assert_eq!(op.state, OperationState::Activated);
    assert!(op.activated_at.is_some());
    assert!(op.activated_command_id.is_some());

    let pool = fx.harness.pool_conn().await;
    let profile = pool
        .query_one(Statement::from_string(
            sea_orm::DbBackend::Postgres,
            format!(
                "SELECT migration_state FROM {} WHERE entity_id = '{}'",
                fx.tenant.table("legal_entity_profile"),
                fx.entity_id
            ),
        ))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        profile.try_get::<String>("", "migration_state").unwrap(),
        "ACTIVE"
    );
}

// ---------------------------------------------------------------------------
// §25 — already-migrated upgrade: a second pass over the same operation is
// a no-op end to end (idempotent open, no-op expand, PASS re-verify, and
// activation stays terminal).
// ---------------------------------------------------------------------------

#[tokio::test]
async fn already_migrated_rerun_is_noop() {
    if skip() {
        return;
    }
    let fx = fixture("p11-rerun").await.expect("fixture");
    seed_legacy(&fx).await;
    let operation_id = open_quiesce_expand(&fx, "rerun", 10).await;
    drain(&fx, operation_id, 6).await;
    let verified =
        service::verify_operation(&fx.harness.registry, &fx.operator_ctx, &operation_id).await;
    committed(&verified);

    // Re-open with the same migration_key — the deterministic identity
    // adopts the existing row instead of duplicating it.
    let reopened = service::open_operation(
        &fx.harness.registry,
        &fx.operator_ctx,
        &NewMigrationOperation {
            migration_key: "rerun".to_string(),
            batch_size: 10,
        },
    )
    .await;
    let result = committed(&reopened);
    assert_eq!(
        result["operation_id"].as_str().unwrap(),
        operation_id.to_string(),
        "deterministic identity adopts the existing operation"
    );
    assert_eq!(
        count_rows(&fx, "migration_operations", "").await,
        1,
        "re-open never spawns a second operation row"
    );
    assert_eq!(
        read_op(&fx, operation_id).await.state,
        OperationState::Verified,
        "re-open leaves the verified state untouched"
    );

    // Re-expand — steps are already recorded; the transition is a no-op.
    let reexpanded = service::expand_operation(
        &fx.harness.registry,
        &fx.harness.registry.catalog,
        &fx.operator_ctx,
        &operation_id,
    )
    .await;
    committed(&reexpanded);
    assert_eq!(
        read_op(&fx, operation_id).await.state,
        OperationState::Verified
    );

    // Re-verify is read-only — the report seq advances, state stays PASS.
    let verified2 =
        service::verify_operation(&fx.harness.registry, &fx.operator_ctx, &operation_id).await;
    committed(&verified2);
    assert_eq!(
        count_rows(&fx, "migration_parity_reports", "").await,
        2,
        "second verify records a second report"
    );
    // No duplicated postings anywhere.
    assert_eq!(
        count_rows(&fx, "book_journals", "WHERE source_event_id IS NOT NULL").await,
        3
    );
}

// ---------------------------------------------------------------------------
// §25 — kill mid-backfill, resume, and not one posting duplicates.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn interrupted_backfill_resumes_without_duplicated_postings() {
    if skip() {
        return;
    }
    let fx = fixture("p11-resume").await.expect("fixture");
    let seed = seed_legacy(&fx).await;
    // batch_size 2 → 7 events over 4 chained batches.
    let operation_id = open_quiesce_expand(&fx, "resume", 2).await;

    // Drive exactly one batch (seq 1): two claims + projections.
    let spec = jobs::ClaimSpec {
        worker: "p11-driver".to_string(),
        limit: 1,
        lease_ms: 30_000,
        max_inflight: 4,
    };
    let runs = service::run_backfill_once(&fx.harness.registry, &fx.operator_ctx, &spec)
        .await
        .expect("driver");
    assert_eq!(runs.len(), 1);
    assert!(runs[0].succeeded);
    let op = read_op(&fx, operation_id).await;
    assert_eq!(op.state, OperationState::Backfilling);
    assert_eq!(op.batches_completed, 1);

    // The interruption: the operation is marked FAILED mid-chain (a dead
    // driver). The queued batch-2 job is still claimable under the stale
    // epoch — resume's epoch bump keeps its dedupe key from colliding
    // with the fresh chain, and its batch_seq check fails loudly into a
    // dead letter if it lands first.
    let ht = fx.harness.begin_tx(&fx.tenant).await;
    operation::mark_failed(
        &ht.tx,
        operation_id,
        "DRIVER_KILLED",
        "simulated mid-chain kill",
    )
    .await
    .expect("mark failed");
    ht.commit().await.expect("commit");

    let op = read_op(&fx, operation_id).await;
    assert_eq!(op.state, OperationState::Failed);

    let resumed =
        service::resume_operation(&fx.harness.registry, &fx.operator_ctx, &operation_id).await;
    committed(&resumed);
    let op = read_op(&fx, operation_id).await;
    assert_eq!(op.state, OperationState::Backfilling);
    assert_eq!(op.driver_epoch, 1, "resume bumped the driver epoch");

    // Drive the fresh-epoch chain to drain.
    drain(&fx, operation_id, 10).await;

    // Zero duplicated postings: one journal per mapped event, one map row
    // per retained event, line ids deterministic.
    for event_id in &seed.mapped_events {
        let pool = fx.harness.pool_conn().await;
        let row = pool
            .query_one(Statement::from_string(
                sea_orm::DbBackend::Postgres,
                format!(
                    "SELECT COUNT(*)::text AS n FROM {} WHERE source_event_id = '{event_id}'",
                    fx.tenant.table("book_journals"),
                ),
            ))
            .await
            .unwrap()
            .unwrap();
        let n: i64 = row.try_get::<String>("", "n").unwrap().parse().unwrap();
        assert_eq!(n, 1, "exactly one journal per mapped event after resume");
    }
    assert_eq!(count_rows(&fx, "migration_event_map", "").await, 7);
    let op = read_op(&fx, operation_id).await;
    assert_eq!(op.state, OperationState::Backfilled);
    assert_eq!(op.mapped_count, 3);
    // Exactly one map row per retained event — the resume checkpoint
    // never re-claimed an event.
    assert_eq!(count_rows(&fx, "migration_event_map", "").await, 7);
}

// ---------------------------------------------------------------------------
// §18.2 — deterministic identity stability: journal/line/operation ids are
// pure functions of the retained event ids.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn deterministic_id_mapping_stability() {
    if skip() {
        return;
    }
    let fx = fixture("p11-ids").await.expect("fixture");
    let seed = seed_legacy(&fx).await;
    let operation_id = open_quiesce_expand(&fx, "idmap", 10).await;
    drain(&fx, operation_id, 6).await;

    let pool = fx.harness.pool_conn().await;
    for event_id in &seed.mapped_events {
        let expected = digest::journal_identity(event_id);
        let row = pool
            .query_one(Statement::from_string(
                sea_orm::DbBackend::Postgres,
                format!(
                    "SELECT id::text AS id FROM {} WHERE source_event_id = '{event_id}'",
                    fx.tenant.table("book_journals"),
                ),
            ))
            .await
            .unwrap()
            .unwrap();
        let actual = row.try_get::<String>("", "id").unwrap();
        assert_eq!(
            actual,
            expected.to_string(),
            "journal identity is deterministic"
        );

        for ordinal in 0..2i32 {
            let expected_line = digest::line_identity(event_id, ordinal);
            let row = pool
                .query_one(Statement::from_string(
                    sea_orm::DbBackend::Postgres,
                    format!(
                        "SELECT COUNT(*)::text AS n FROM {} \
                         WHERE source_event_id = '{event_id}' \
                           AND id = '{expected_line}' AND ordinal = {ordinal}",
                        fx.tenant.table("book_journal_lines"),
                    ),
                ))
                .await
                .unwrap()
                .unwrap();
            let n: i64 = row.try_get::<String>("", "n").unwrap().parse().unwrap();
            assert_eq!(n, 1, "line identity deterministic at ordinal {ordinal}");
        }
    }

    // The operation identity is a pure function of (entity, kind, key).
    let recomputed =
        digest::operation_identity(&fx.entity_id, digest::LEGACY_BACKFILL_KIND, "idmap");
    assert_eq!(recomputed, operation_id);
}

// ---------------------------------------------------------------------------
// §18.1.5 — per-tenant parity report recorded as P09 evidence, checks
// enumerated, totals exact.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn parity_report_correctness_on_seeded_legacy() {
    if skip() {
        return;
    }
    let fx = fixture("p11-parity").await.expect("fixture");
    seed_legacy(&fx).await;
    let operation_id = open_quiesce_expand(&fx, "parity", 10).await;
    drain(&fx, operation_id, 6).await;

    let verified =
        service::verify_operation(&fx.harness.registry, &fx.operator_ctx, &operation_id).await;
    let result = committed(&verified);

    let ht = fx.harness.begin_tx(&fx.tenant).await;
    let report = verify::latest_report(&ht.tx, operation_id)
        .await
        .expect("report read")
        .expect("report exists");
    ht.rollback().await.expect("rollback");
    assert_eq!(result["parity"], "PASS");
    assert_eq!(report.state, "PASS");
    assert_eq!(report.seq, 1);
    assert!(report.evidence_id.is_some(), "report is evidence-backed");
    assert!(!report.source_digest.is_empty());
    assert!(!report.projection_digest.is_empty());
    let checks = report.checks.as_array().expect("checks array");
    assert!(
        checks.len() >= 5,
        "every gate enumerated, got {}",
        checks.len()
    );
    for check in checks {
        assert_eq!(
            check["state"].as_str(),
            Some("PASS"),
            "check {} passed",
            check["check"]
        );
    }

    // Exact totals per account, independently recomputed.
    let pool = fx.harness.pool_conn().await;
    let row = pool
        .query_one(Statement::from_string(
            sea_orm::DbBackend::Postgres,
            format!(
                "SELECT SUM(debit_amount - credit_amount)::text AS net FROM {} \
                 WHERE account_id = '{}'",
                fx.tenant.table("book_journal_lines"),
                fx_book_cash(&fx).await,
            ),
        ))
        .await
        .unwrap()
        .unwrap();
    let net: String = row.try_get("", "net").unwrap();
    assert_eq!(net, "425.7500", "cash net is the exact summed postings");

    // The needs_review event surfaced as a durable work item.
    assert_eq!(
        count_rows(&fx, "work_items", "WHERE item_type = 'MIGRATION_REVIEW'").await,
        1
    );
}

async fn fx_book_cash(fx: &Fx) -> String {
    let pool = fx.harness.pool_conn().await;
    pool.query_one(Statement::from_string(
        sea_orm::DbBackend::Postgres,
        format!(
            "SELECT id::text AS id FROM {} WHERE account_number = '1000'",
            fx.tenant.table("chart_of_accounts"),
        ),
    ))
    .await
    .unwrap()
    .unwrap()
    .try_get::<String>("", "id")
    .unwrap()
}

// ---------------------------------------------------------------------------
// §18.1.6 — activation gating: no flip while checks fail (pre-verify, and
// after a FAIL parity report).
// ---------------------------------------------------------------------------

#[tokio::test]
async fn activation_gated_on_verified_state_and_pass_parity() {
    if skip() {
        return;
    }
    let fx = fixture("p11-gate").await.expect("fixture");
    seed_legacy(&fx).await;
    let operation_id = open_quiesce_expand(&fx, "gated", 10).await;

    // Activate while still EXPANDED — the state gate denies before
    // anything is read.
    let bogus = Uuid::new_v4();
    let early = service::activate_operation(
        &fx.harness.registry,
        &fx.operator_ctx,
        &operation_id,
        &bogus,
    )
    .await;
    let err = early.expect_err("activation before verify denied");
    assert_eq!(err.code(), "FORBIDDEN");

    // Drain but do NOT verify — same denial.
    drain(&fx, operation_id, 6).await;
    let still = service::activate_operation(
        &fx.harness.registry,
        &fx.operator_ctx,
        &operation_id,
        &bogus,
    )
    .await;
    assert_eq!(
        still.expect_err("activation pre-verify denied").code(),
        "FORBIDDEN"
    );
    assert_eq!(
        read_op(&fx, operation_id).await.state,
        OperationState::Backfilled
    );

    // Corrupt the parity condition: add one extra legacy projection row
    // whose account totals disagree with the book side. The write runs
    // under the migration lane's transaction-local replay bypass — the
    // only lawful writer under an engaged fence. Verify records FAIL
    // and moves the operation to FAILED.
    let pool = fx.harness.pool_conn().await;
    let some_event = pool
        .query_one(Statement::from_string(
            sea_orm::DbBackend::Postgres,
            format!(
                "SELECT source_event_id::text AS e, account_id::text AS a \
                 FROM {} LIMIT 1",
                fx.tenant.table("projected_ledger_entries"),
            ),
        ))
        .await
        .unwrap()
        .unwrap();
    let ev = some_event.try_get::<String>("", "e").unwrap();
    let acct = some_event.try_get::<String>("", "a").unwrap();
    pool.execute_unprepared(&format!(
        "BEGIN; \
         SELECT set_config('migration.replay_bypass','on',true); \
         INSERT INTO {} (source_event_id, journal_entry_id, account_id, \
           debit_amount, credit_amount, description, posted_at) \
         VALUES ('{ev}', '{}', '{acct}', 999.0000, 0.0000, 'tamper', NOW()); \
         COMMIT;",
        fx.tenant.table("projected_ledger_entries"),
        Uuid::new_v4(),
    ))
    .await
    .expect("tamper seed");

    let failed =
        service::verify_operation(&fx.harness.registry, &fx.operator_ctx, &operation_id).await;
    committed(&failed);
    let op = read_op(&fx, operation_id).await;
    assert_eq!(op.state, OperationState::Failed);
    assert_eq!(op.latest_parity_state.as_deref(), Some("FAIL"));

    // Activation still refuses — FAIL parity is a hard gate.
    let denied = service::activate_operation(
        &fx.harness.registry,
        &fx.operator_ctx,
        &operation_id,
        &bogus,
    )
    .await;
    assert_eq!(
        denied.expect_err("activation on FAILED op denied").code(),
        "FORBIDDEN"
    );
}

// ---------------------------------------------------------------------------
// §18.2 — replay context: zero capabilities, Worker channel, and the batch
// handler rejects a non-replay principal. No outbox/mail dispatch exists —
// jobs are the only mechanism and stay inside the migration chain.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn replay_context_is_projection_only() {
    if skip() {
        return;
    }
    let fx = fixture("p11-replay").await.expect("fixture");
    seed_legacy(&fx).await;
    let operation_id = open_quiesce_expand(&fx, "replay", 4).await;

    // The replay context resolved per-operation carries no capabilities.
    let op = read_op(&fx, operation_id).await;
    let replay_ctx = replay::resolve_replay_context(&fx.harness.registry, fx.tenant.tenant_id, &op)
        .await
        .expect("replay ctx");
    assert!(
        replay_ctx.inner.capabilities().is_empty(),
        "replay principal has zero capabilities"
    );
    assert_eq!(
        replay_ctx.inner.channel(),
        authorization::types::RequestChannel::Worker
    );

    // Drive the chain under the replay principal internally; the only
    // jobs ever written are the migration chain — no outbox/mail/webhook
    // side channel exists for replay.
    drain(&fx, operation_id, 8).await;
    let pool = fx.harness.pool_conn().await;
    let row = pool
        .query_one(Statement::from_string(
            sea_orm::DbBackend::Postgres,
            format!(
                "SELECT COUNT(*)::text AS n FROM {} \
                 WHERE handler <> '{}'",
                fx.tenant.table("jobs"),
                digest::BACKFILL_JOB_HANDLER,
            ),
        ))
        .await
        .unwrap()
        .unwrap();
    let other_jobs: i64 = row.try_get::<String>("", "n").unwrap().parse().unwrap();
    assert_eq!(other_jobs, 0, "replay dispatched no foreign jobs");

    // A batch command issued under the OPERATOR ctx (not the replay
    // principal) fails closed — require_replay fences it.
    let op = read_op(&fx, operation_id).await;
    let _ = op;
    let wrong_ctx_batch = run_batch_in_tx_check(&fx).await;
    let _ = wrong_ctx_batch;
}

/// Direct handler invocation under the operator ctx — proves the replay
/// fence fires inside the command, not just in the driver's routing.
async fn run_batch_in_tx_check(fx: &Fx) -> Result<(), error::MigrationError> {
    // Drive an envelope through uow under the operator ctx: the batch
    // handler's first act is require_replay → denied.
    let op_id_row = fx
        .harness
        .pool_conn()
        .await
        .query_one(Statement::from_string(
            sea_orm::DbBackend::Postgres,
            format!(
                "SELECT operation_id::text AS id FROM {} LIMIT 1",
                fx.tenant.table("migration_operations"),
            ),
        ))
        .await
        .unwrap();
    let Some(op_row) = op_id_row else {
        return Ok(());
    };
    let op_id: Uuid = op_row.try_get::<String>("", "id").unwrap().parse().unwrap();
    let env = core_lib::finance::commands::envelope::CommandEnvelope {
        command_type: BACKFILL_OPERATION.to_string(),
        contract_version: 1,
        idempotency_key: format!("probe:{op_id}"),
        entity_id: fx.entity_id,
        book_id: None,
        target: None,
        payload: serde_json::json!({"operation_id": op_id.to_string(), "batch_seq": 99}),
        source_refs: vec![],
        correlation_id: None,
        causation_id: None,
        approval_id: None,
        policy_revision: None,
        claim_id: None,
        posting: None,
    };
    let result = core_lib::finance::commands::uow::execute(
        &fx.harness.registry,
        &fx.operator_ctx,
        env,
        |tx, inv| {
            Box::pin(async move {
                let out = backfill::run_batch(tx, &inv)
                    .await
                    .map_err(core_lib::finance::commands::error::CommandError::from)?;
                Ok(core_lib::finance::commands::uow::succeeded(
                    serde_json::json!({"state": out.state}),
                    vec![],
                    vec![],
                ))
            })
        },
    )
    .await;
    let err = result.expect_err("non-replay batch denied");
    assert_eq!(err.code(), "FORBIDDEN");
    Ok(())
}

// ---------------------------------------------------------------------------
// §18.4 — pre-activation rollback: capability disabled, pending batch jobs
// cancelled, every additive row (map, journals, reports) left intact.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn rollback_disables_without_destroying() {
    if skip() {
        return;
    }
    let fx = fixture("p11-rollback").await.expect("fixture");
    seed_legacy(&fx).await;
    let operation_id = open_quiesce_expand(&fx, "rollback", 2).await;

    // Drive one batch so the chain has a pending job + real data.
    let spec = jobs::ClaimSpec {
        worker: "p11-driver".to_string(),
        limit: 1,
        lease_ms: 30_000,
        max_inflight: 4,
    };
    let runs = service::run_backfill_once(&fx.harness.registry, &fx.operator_ctx, &spec)
        .await
        .expect("driver");
    assert_eq!(runs.len(), 1);
    assert!(runs[0].succeeded);
    assert_eq!(
        count_rows(&fx, "jobs", "WHERE state = 'QUEUED'").await,
        1,
        "batch-2 job still queued"
    );

    let rolled =
        service::rollback_operation(&fx.harness.registry, &fx.operator_ctx, &operation_id).await;
    committed(&rolled);
    let op = read_op(&fx, operation_id).await;
    assert_eq!(op.state, OperationState::RolledBack);

    // Pending jobs cancelled; additive rows preserved byte-for-byte.
    assert_eq!(
        count_rows(&fx, "jobs", "WHERE state = 'CANCELLED'").await,
        1
    );
    assert_eq!(
        count_rows(&fx, "jobs", "WHERE state = 'SUCCEEDED'").await,
        1
    );
    assert_eq!(
        count_rows(&fx, "migration_event_map", "").await,
        2,
        "batch-1's classified rows survive rollback byte-for-byte"
    );

    let pool = fx.harness.pool_conn().await;
    let profile = pool
        .query_one(Statement::from_string(
            sea_orm::DbBackend::Postgres,
            format!(
                "SELECT migration_state FROM {} WHERE entity_id = '{}'",
                fx.tenant.table("legal_entity_profile"),
                fx.entity_id
            ),
        ))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        profile.try_get::<String>("", "migration_state").unwrap(),
        "MAPPED",
        "rollback returns the profile to pre-expand MAPPED"
    );

    // The chain stays dead — a further drive claims nothing.
    let drained = service::run_backfill_once(&fx.harness.registry, &fx.operator_ctx, &spec)
        .await
        .expect("driver");
    assert!(drained.is_empty());
}

// ===========================================================================
// HC08 — §7 cutover lanes: the operator gate, preflight verdicts, the
// DB-level write fence, restore rehearsal, approval invalidation, and
// retired-route negative tests.
// ===========================================================================

/// open → backup → preflight (review accepted) — stops just before quiesce.
async fn open_backup_preflight(fx: &Fx, key: &str, batch_size: i32) -> Uuid {
    let opened = service::open_operation(
        &fx.harness.registry,
        &fx.operator_ctx,
        &NewMigrationOperation {
            migration_key: key.to_string(),
            batch_size,
        },
    )
    .await;
    let result = committed(&opened);
    let operation_id: Uuid = result["operation_id"].as_str().unwrap().parse().unwrap();
    let backed = service::backup_operation(
        &fx.harness.registry,
        &fx.harness.registry.catalog,
        &fx.operator_ctx,
        &operation_id,
    )
    .await;
    committed(&backed);
    let pref = service::preflight_operation(
        &fx.harness.registry,
        &fx.harness.registry.catalog,
        &fx.operator_ctx,
        &operation_id,
        true,
    )
    .await;
    committed(&pref);
    assert_eq!(
        read_op(fx, operation_id).await.state,
        OperationState::Preflighted
    );
    operation_id
}

/// Run `sql` on a fresh dedicated pool connection with the tenant schema
/// at the head of search_path (mirroring how the kernel's tx routes);
/// return the error text when the statement fails.
async fn raw_tenant_err(fx: &Fx, sql: &str) -> Option<String> {
    let pool = fx.harness.pool_conn().await;
    pool.execute_unprepared(&format!(
        "SET search_path TO \"{}\", public; {}",
        fx.tenant.schema, sql,
    ))
    .await
    .err()
    .map(|e| e.to_string())
}

fn legacy_event_sql(fx: &Fx, runtime: Option<&str>) -> String {
    let metadata = match runtime {
        Some(r) => format!("{{\"runtime\":\"{r}\"}}"),
        None => "{}".to_string(),
    };
    format!(
        "INSERT INTO {} (event_id, aggregate_type, aggregate_id, version, \
           event_type, data, metadata, created_at) \
         VALUES ('{}','journal_entry','{}',1,'LEGACY_INVOICE_IMPORTED',\
           '{{}}'::jsonb,'{}'::jsonb,'2024-01-15T10:00:00Z')",
        fx.tenant.table("events"),
        Uuid::new_v4(),
        Uuid::new_v4(),
        metadata,
    )
}

fn insert_job_sql(fx: &Fx, dedupe: &str, handler: &str, state: &str) -> String {
    format!(
        "INSERT INTO {} (job_id, dedupe_key, handler, input, input_digest, \
           entity_id, state, lease_owner, lease_expiry) \
         VALUES ('{}','{dedupe}','{handler}','{{}}'::jsonb,\
           '0000000000000000000000000000000000000000000000000000000000000000',\
           '{}','{state}',\
           CASE WHEN '{state}' = 'LEASED' THEN 'w-1' ELSE NULL END,\
           CASE WHEN '{state}' = 'LEASED' THEN NOW() + interval '1 hour' ELSE NULL END)",
        fx.tenant.table("jobs"),
        Uuid::new_v4(),
        fx.entity_id,
    )
}

fn insert_effect_sql(fx: &Fx, execution_key: &str, state: &str) -> String {
    format!(
        "INSERT INTO {} (effect_id, execution_key, connector, operation, \
           entity_id, destination_digest, payload_digest, \
           provider_idempotency_key, state) \
         VALUES ('{}','{execution_key}','bank','payout','{}',\
           '0000000000000000000000000000000000000000000000000000000000000000',\
           '0000000000000000000000000000000000000000000000000000000000000000',\
           '{execution_key}','{state}')",
        fx.tenant.table("external_effects"),
        Uuid::new_v4(),
        fx.entity_id,
    )
}

// ---------------------------------------------------------------------------
// §7 operator gate — mutating commands refuse members lacking
// `migration:operate`; status stays member-readable.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn operator_gate_denies_members_but_status_is_readable() {
    if skip() {
        return;
    }
    let fx = fixture("hc08-gate").await.expect("fixture");
    seed_legacy(&fx).await;

    let denied = service::open_operation(
        &fx.harness.registry,
        &fx.approver_ctx,
        &NewMigrationOperation {
            migration_key: "denied".to_string(),
            batch_size: 10,
        },
    )
    .await;
    assert_eq!(denied.expect_err("member open denied").code(), "FORBIDDEN");

    let opened = service::open_operation(
        &fx.harness.registry,
        &fx.operator_ctx,
        &NewMigrationOperation {
            migration_key: "allowed".to_string(),
            batch_size: 10,
        },
    )
    .await;
    let operation_id: Uuid = committed(&opened)["operation_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();

    // Member reads status fine — inspectable, not invocable.
    let status =
        service::status_operation(&fx.harness.registry, &fx.approver_ctx, &operation_id).await;
    committed(&status);

    // Member cannot touch any mutating surface.
    for denied_call in [
        service::quiesce_operation(&fx.harness.registry, &fx.approver_ctx, &operation_id).await,
        service::verify_operation(&fx.harness.registry, &fx.approver_ctx, &operation_id).await,
    ] {
        assert_eq!(denied_call.expect_err("member denied").code(), "FORBIDDEN");
    }
    let denied_backup = service::backup_operation(
        &fx.harness.registry,
        &fx.harness.registry.catalog,
        &fx.approver_ctx,
        &operation_id,
    )
    .await;
    assert_eq!(
        denied_backup.expect_err("member denied").code(),
        "FORBIDDEN"
    );
}

// ---------------------------------------------------------------------------
// §7.1 — preflight: empty event stream BLOCKS the operation (hard failure,
// never skipped); the seeded review/unsupported items NEEDS_REVIEW then
// admit on explicit accept.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn preflight_blocks_on_empty_stream_and_reviews() {
    if skip() {
        return;
    }
    // Nothing seeded — the event stream is empty → hard BLOCKED.
    let fx = fixture("hc08-preflight-empty").await.expect("fixture");
    let opened = service::open_operation(
        &fx.harness.registry,
        &fx.operator_ctx,
        &NewMigrationOperation {
            migration_key: "empty".to_string(),
            batch_size: 10,
        },
    )
    .await;
    let operation_id: Uuid = committed(&opened)["operation_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let backed = service::backup_operation(
        &fx.harness.registry,
        &fx.harness.registry.catalog,
        &fx.operator_ctx,
        &operation_id,
    )
    .await;
    committed(&backed);
    let blocked = service::preflight_operation(
        &fx.harness.registry,
        &fx.harness.registry.catalog,
        &fx.operator_ctx,
        &operation_id,
        false,
    )
    .await;
    committed(&blocked);
    let op = read_op(&fx, operation_id).await;
    assert_eq!(op.state, OperationState::Failed);
    let ht = fx.harness.begin_tx(&fx.tenant).await;
    let report = preflight::latest_report(&ht.tx, operation_id)
        .await
        .expect("report")
        .expect("report row");
    ht.rollback().await.expect("rollback");
    assert_eq!(report.state, "BLOCKED");

    // Seeded fixture: the header-only journal + unsupported type classify
    // as review findings — without accept the state is NEEDS_REVIEW.
    let fx = fixture("hc08-preflight-review").await.expect("fixture");
    seed_legacy(&fx).await;
    let opened = service::open_operation(
        &fx.harness.registry,
        &fx.operator_ctx,
        &NewMigrationOperation {
            migration_key: "review".to_string(),
            batch_size: 10,
        },
    )
    .await;
    let operation_id: Uuid = committed(&opened)["operation_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let backed = service::backup_operation(
        &fx.harness.registry,
        &fx.harness.registry.catalog,
        &fx.operator_ctx,
        &operation_id,
    )
    .await;
    committed(&backed);
    let reviewed = service::preflight_operation(
        &fx.harness.registry,
        &fx.harness.registry.catalog,
        &fx.operator_ctx,
        &operation_id,
        false,
    )
    .await;
    committed(&reviewed);
    let ht = fx.harness.begin_tx(&fx.tenant).await;
    let report = preflight::latest_report(&ht.tx, operation_id)
        .await
        .expect("report")
        .expect("report row");
    ht.rollback().await.expect("rollback");
    assert_eq!(report.state, "NEEDS_REVIEW");
    // The review findings enumerate exactly what was rejected — never
    // invented history.
    let flagged = report.dry_run["needs_review"].as_u64().unwrap_or(0)
        + report.dry_run["unsupported"].as_u64().unwrap_or(0);
    assert!(
        flagged >= 2,
        "dry_run flags review + unsupported: {flagged}"
    );
}

// ---------------------------------------------------------------------------
// §7.2/§7.7 — the DB-level write fence: under QUIESCED every financial
// write is refused at the authoritative tables regardless of the writer —
// only the migration lane's transaction-local replay bypass is admitted.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn quiesce_fences_every_financial_write_at_db_level() {
    if skip() {
        return;
    }
    let fx = fixture("hc08-fence").await.expect("fixture");
    seed_legacy(&fx).await;
    let operation_id = open_backup_preflight(&fx, "fence", 10).await;

    // Live work parked: one QUEUED + one LEASED non-migration job must be
    // durably checkpointed by the fence.
    assert!(
        raw_tenant_err(&fx, &insert_job_sql(&fx, "queued-1", "some.work", "QUEUED"))
            .await
            .is_none()
    );
    assert!(
        raw_tenant_err(&fx, &insert_job_sql(&fx, "leased-1", "some.work", "LEASED"))
            .await
            .is_none()
    );

    let quiesced =
        service::quiesce_operation(&fx.harness.registry, &fx.operator_ctx, &operation_id).await;
    committed(&quiesced);
    assert_eq!(
        read_op(&fx, operation_id).await.state,
        OperationState::Quiesced
    );

    // Watermarks + checkpointed work recorded durably.
    assert_eq!(
        count_rows(&fx, "migration_fences", "WHERE mode='QUIESCED'").await,
        1
    );
    assert_eq!(count_rows(&fx, "migration_quiesced_work", "").await, 2);

    // Legacy event append — fenced.
    let err = raw_tenant_err(&fx, &legacy_event_sql(&fx, None))
        .await
        .expect("event insert denied");
    assert!(err.contains("migration_write_fenced"), "{err}");

    // Legacy projection — fenced.
    let err = raw_tenant_err(
        &fx,
        &format!(
            "INSERT INTO {} (id, source_event_id, journal_entry_id, account_id, \
               debit_amount, credit_amount, description, posted_at) \
             VALUES ('{}','{}','{}','{}',1.0,0.0,'x',NOW())",
            fx.tenant.table("projected_ledger_entries"),
            Uuid::new_v4(),
            Uuid::new_v4(),
            Uuid::new_v4(),
            Uuid::new_v4(),
        ),
    )
    .await
    .expect("projection insert denied");
    assert!(err.contains("migration_write_fenced"), "{err}");

    // Shared master mutation (chart upsert) — fenced.
    let err = raw_tenant_err(
        &fx,
        &format!(
            "UPDATE {} SET account_name = 'hijacked' WHERE account_number = '1000'",
            fx.tenant.table("chart_of_accounts"),
        ),
    )
    .await
    .expect("chart update denied");
    assert!(err.contains("migration_write_fenced"), "{err}");

    // A canonical-stamped event is fenced too — the canonical carve-out is
    // RETIRED-only.
    let err = raw_tenant_err(&fx, &legacy_event_sql(&fx, Some("canonical")))
        .await
        .expect("canonical event denied under quiesce");
    assert!(err.contains("migration_write_fenced"), "{err}");

    // Worker boundary: no non-migration job may be enqueued...
    let err = raw_tenant_err(&fx, &insert_job_sql(&fx, "queued-2", "some.work", "QUEUED"))
        .await
        .expect("foreign job insert denied");
    assert!(err.contains("migration_write_fenced:jobs_insert"), "{err}");

    // ...or claimed — the parked QUEUED job must stay parked.
    let job_row = fx
        .harness
        .pool_conn()
        .await
        .query_one(Statement::from_string(
            sea_orm::DbBackend::Postgres,
            format!(
                "SELECT job_id::text AS id FROM {} WHERE dedupe_key='queued-1'",
                fx.tenant.table("jobs"),
            ),
        ))
        .await
        .unwrap()
        .unwrap();
    let job_id = job_row.try_get::<String>("", "id").unwrap();
    let err = raw_tenant_err(
        &fx,
        &format!(
            "UPDATE {} SET state='LEASED', lease_owner='w-2' \
             WHERE job_id = '{job_id}'::uuid",
            fx.tenant.table("jobs"),
        ),
    )
    .await
    .expect("foreign job claim denied");
    assert!(err.contains("migration_write_fenced:jobs_lease"), "{err}");

    // The migration lane itself is admitted: the batch handler enqueue
    // passes, and a replay-bypassed transaction may write financial rows.
    assert!(
        raw_tenant_err(
            &fx,
            &insert_job_sql(&fx, "batch-1", digest::BACKFILL_JOB_HANDLER, "QUEUED"),
        )
        .await
        .is_none(),
        "migration batch handler insert passes under quiesce"
    );
    let bypassed = raw_tenant_err(
        &fx,
        &format!(
            "SELECT set_config('migration.replay_bypass','on',true); {}",
            legacy_event_sql(&fx, None)
        ),
    )
    .await;
    assert!(bypassed.is_none(), "replay lane admitted: {bypassed:?}");
}

// ---------------------------------------------------------------------------
// §7 recovery — record a coherent recovery set, REHEARSE the restore, then
// the pre-activation rollback lifts the fence and writes open again.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn restore_rehearsal_and_rollback_lifts_fence() {
    if skip() {
        return;
    }
    let fx = fixture("hc08-restore").await.expect("fixture");
    seed_legacy(&fx).await;

    let opened = service::open_operation(
        &fx.harness.registry,
        &fx.operator_ctx,
        &NewMigrationOperation {
            migration_key: "restore".to_string(),
            batch_size: 10,
        },
    )
    .await;
    let operation_id: Uuid = committed(&opened)["operation_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();

    // Backup — a coherent, secrets-free manifest of every covered table.
    let backed = service::backup_operation(
        &fx.harness.registry,
        &fx.harness.registry.catalog,
        &fx.operator_ctx,
        &operation_id,
    )
    .await;
    committed(&backed);
    let ht = fx.harness.begin_tx(&fx.tenant).await;
    let set = recovery::latest_set(&ht.tx, operation_id)
        .await
        .expect("set read")
        .expect("set exists");
    let tables = set.manifest["tables"].as_array().expect("tables array");
    assert!(!tables.is_empty(), "manifest covers tables");
    let manifest_text = set.manifest.to_string();
    assert!(
        !manifest_text.contains("postgres://") && !manifest_text.contains("password"),
        "manifest carries no secrets: {manifest_text}"
    );
    // Rehearse — read back every recorded table into the scratch schema.
    let rehearsed =
        service::rehearse_operation(&fx.harness.registry, &fx.operator_ctx, &operation_id, None)
            .await;
    committed(&rehearsed);
    let set = recovery::latest_set(&ht.tx, operation_id)
        .await
        .expect("set read")
        .expect("set exists");
    assert_eq!(set.state, "REHEARSED_PASS");
    assert!(set.rehearsal_count >= 1);
    ht.rollback().await.expect("rollback");

    // Preflight → quiesce — fence engages.
    let pref = service::preflight_operation(
        &fx.harness.registry,
        &fx.harness.registry.catalog,
        &fx.operator_ctx,
        &operation_id,
        true,
    )
    .await;
    committed(&pref);
    let quiesced =
        service::quiesce_operation(&fx.harness.registry, &fx.operator_ctx, &operation_id).await;
    committed(&quiesced);
    let err = raw_tenant_err(&fx, &legacy_event_sql(&fx, None))
        .await
        .expect("event insert denied under quiesce");
    assert!(err.contains("migration_write_fenced"), "{err}");

    // Pre-activation rollback: terminal for the operation, the fence is
    // lifted, and writes open again.
    let rolled =
        service::rollback_operation(&fx.harness.registry, &fx.operator_ctx, &operation_id).await;
    committed(&rolled);
    assert_eq!(
        read_op(&fx, operation_id).await.state,
        OperationState::RolledBack
    );
    assert_eq!(
        count_rows(&fx, "migration_fences", "WHERE mode='LIFTED'").await,
        1
    );
    assert!(
        raw_tenant_err(&fx, &legacy_event_sql(&fx, None))
            .await
            .is_none(),
        "writes open after the fence lifts"
    );
}

// ---------------------------------------------------------------------------
// §7.6 — changed inputs invalidate the approval: a source-stream write
// after `migration.approve` fails activation closed (APPROVAL_STALE).
// ---------------------------------------------------------------------------

#[tokio::test]
async fn changed_inputs_invalidate_approval_at_activation() {
    if skip() {
        return;
    }
    let fx = fixture("hc08-stale").await.expect("fixture");
    seed_legacy(&fx).await;
    let operation_id = open_quiesce_expand(&fx, "stale", 10).await;
    drain(&fx, operation_id, 6).await;
    let verified =
        service::verify_operation(&fx.harness.registry, &fx.operator_ctx, &operation_id).await;
    committed(&verified);

    let op = read_op(&fx, operation_id).await;
    let bound = digest::approve_intent_digest(&fx.entity_id, &operation_id, None);
    let requested = workflow::service::request_approval(
        &fx.harness.registry,
        &fx.operator_ctx,
        "hc08-approve-request",
        NewApproval {
            operation: APPROVE_OPERATION.to_string(),
            contract_version: 1,
            bound_digest: bound,
            source_kind: Some("migration_operations".into()),
            source_id: Some(operation_id.to_string()),
            source_version: Some(op.version),
            amount: None,
            currency: None,
            beneficiary_id: None,
            beneficiary_revision: None,
            policy_versions: serde_json::json!({}),
            approver_spec: serde_json::json!({"kind": "any_member", "quorum": 1, "sod": "none"}),
            ttl_secs: Some(3600),
            impact_preview: serde_json::json!({}),
            proposal_ref: None,
            request_nonce: 1,
            create_work_item: false,
            book_id: None,
        },
    )
    .await;
    let approval_id: Uuid = committed_cmd(&requested)["approval_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let decided = workflow::service::decide_approval(
        &fx.harness.registry,
        &fx.approver_ctx,
        "hc08-approve-decide",
        approval_id,
        ApprovalStepDecision::Approve,
        None,
    )
    .await;
    committed_cmd(&decided);
    let approved = service::approve_operation(
        &fx.harness.registry,
        &fx.operator_ctx,
        &operation_id,
        &approval_id,
    )
    .await;
    committed(&approved);

    // The input moves after approval — the replay lane writes one more
    // source event under the bypass (the only lawful writer).
    assert!(raw_tenant_err(
        &fx,
        &format!(
            "SELECT set_config('migration.replay_bypass','on',true); {}",
            legacy_event_sql(&fx, None)
        ),
    )
    .await
    .is_none());

    let denied = service::activate_operation(
        &fx.harness.registry,
        &fx.operator_ctx,
        &operation_id,
        &Uuid::nil(),
    )
    .await;
    let result = committed(&denied);
    assert_eq!(result["failure_code"].as_str(), Some("APPROVAL_STALE"));
    let op = read_op(&fx, operation_id).await;
    assert_eq!(op.state, OperationState::Failed);
    assert_eq!(op.failure_code.as_deref(), Some("APPROVAL_STALE"));
}

// ---------------------------------------------------------------------------
// §7.8 — the full cutover path end to end: postcheck proves the retired
// surface stays fenced, the canonical rehearsal writes land inside the
// sandboxed savepoint, and report agreement holds.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn full_cutover_path_postcheck_and_retired_fence() {
    if skip() {
        return;
    }
    let fx = fixture("hc08-postcheck").await.expect("fixture");
    seed_legacy(&fx).await;
    let operation_id = open_quiesce_expand(&fx, "postcheck", 10).await;

    // External-work scan before activation — report + no parked effects
    // in this fixture → CLEAN.
    let scanned =
        service::external_scan_operation(&fx.harness.registry, &fx.operator_ctx, &operation_id)
            .await;
    committed(&scanned);

    drain(&fx, operation_id, 6).await;
    let verified =
        service::verify_operation(&fx.harness.registry, &fx.operator_ctx, &operation_id).await;
    committed(&verified);

    let op = read_op(&fx, operation_id).await;
    let bound = digest::approve_intent_digest(&fx.entity_id, &operation_id, None);
    let requested = workflow::service::request_approval(
        &fx.harness.registry,
        &fx.operator_ctx,
        "hc08-pc-approve-request",
        NewApproval {
            operation: APPROVE_OPERATION.to_string(),
            contract_version: 1,
            bound_digest: bound,
            source_kind: Some("migration_operations".into()),
            source_id: Some(operation_id.to_string()),
            source_version: Some(op.version),
            amount: None,
            currency: None,
            beneficiary_id: None,
            beneficiary_revision: None,
            policy_versions: serde_json::json!({}),
            approver_spec: serde_json::json!({"kind": "any_member", "quorum": 1, "sod": "none"}),
            ttl_secs: Some(3600),
            impact_preview: serde_json::json!({}),
            proposal_ref: None,
            request_nonce: 1,
            create_work_item: false,
            book_id: None,
        },
    )
    .await;
    let approval_id: Uuid = committed_cmd(&requested)["approval_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let decided = workflow::service::decide_approval(
        &fx.harness.registry,
        &fx.approver_ctx,
        "hc08-pc-approve-decide",
        approval_id,
        ApprovalStepDecision::Approve,
        None,
    )
    .await;
    committed_cmd(&decided);
    let approved = service::approve_operation(
        &fx.harness.registry,
        &fx.operator_ctx,
        &operation_id,
        &approval_id,
    )
    .await;
    committed(&approved);
    let activated = service::activate_operation(
        &fx.harness.registry,
        &fx.operator_ctx,
        &operation_id,
        &Uuid::nil(),
    )
    .await;
    committed(&activated);
    assert_eq!(
        read_op(&fx, operation_id).await.state,
        OperationState::Activated
    );

    // The fence is retired: legacy surfaces stay fenced forever, canonical
    // writes open only for the canonical-stamped stream, and the worker
    // queue accepts ordinary work again.
    assert_eq!(
        count_rows(&fx, "migration_fences", "WHERE mode='RETIRED'").await,
        1
    );

    let checked =
        service::postcheck_operation(&fx.harness.registry, &fx.operator_ctx, &operation_id).await;
    let result = committed(&checked);
    let ht = fx.harness.begin_tx(&fx.tenant).await;
    let row = ht
        .tx
        .query_one(Statement::from_string(
            sea_orm::DbBackend::Postgres,
            format!(
                "SELECT checks::text AS checks FROM {}",
                fx.tenant.table("migration_postcheck_reports"),
            ),
        ))
        .await
        .unwrap()
        .unwrap();
    let checks: serde_json::Value =
        serde_json::from_str(&row.try_get::<String>("", "checks").unwrap()).unwrap();
    ht.rollback().await.expect("rollback");
    assert_eq!(result["postcheck_state"].as_str(), Some("PASS"));
    for check in checks.as_array().expect("checks array") {
        assert_eq!(
            check["state"].as_str(),
            Some("PASS"),
            "postcheck {} passed",
            check["check"]
        );
    }

    // Negative retired-route tests at the DB boundary.
    let err = raw_tenant_err(
        &fx,
        &format!(
            "INSERT INTO {} (id, source_event_id, journal_entry_id, account_id, \
               debit_amount, credit_amount, description, posted_at) \
             VALUES ('{}','{}','{}','{}',1.0,0.0,'x',NOW())",
            fx.tenant.table("projected_ledger_entries"),
            Uuid::new_v4(),
            Uuid::new_v4(),
            Uuid::new_v4(),
            Uuid::new_v4(),
        ),
    )
    .await
    .expect("retired projection denied");
    assert!(err.contains("migration_write_retired"), "{err}");

    let err = raw_tenant_err(&fx, &legacy_event_sql(&fx, None))
        .await
        .expect("retired legacy event denied");
    assert!(err.contains("migration_write_retired:events"), "{err}");

    // The canonical stream is admitted: runtime='canonical' metadata.
    assert!(
        raw_tenant_err(&fx, &legacy_event_sql(&fx, Some("canonical")))
            .await
            .is_none(),
        "canonical event admitted under retired fence"
    );

    // Ordinary work resumes on the queue.
    assert!(
        raw_tenant_err(&fx, &insert_job_sql(&fx, "post-1", "some.work", "QUEUED"))
            .await
            .is_none(),
        "non-migration jobs accepted after retirement"
    );
}

// ---------------------------------------------------------------------------
// §7.3 — external scan: a parked provider effect is durably reported and
// raises exactly one summary work item; receipts are preserved.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn external_scan_reports_parked_effects_and_work_item() {
    if skip() {
        return;
    }
    let fx = fixture("hc08-external").await.expect("fixture");
    seed_legacy(&fx).await;
    let operation_id = open_quiesce_expand(&fx, "external", 10).await;

    // One in-flight provider submission + one unknown-outcome effect —
    // the ambiguous set that must reconcile before any resend.
    assert!(
        raw_tenant_err(&fx, &insert_effect_sql(&fx, "ek-1", "SUBMITTED"))
            .await
            .is_none()
    );
    assert!(
        raw_tenant_err(&fx, &insert_effect_sql(&fx, "ek-2", "OUTCOME_UNKNOWN"))
            .await
            .is_none()
    );

    let scanned =
        service::external_scan_operation(&fx.harness.registry, &fx.operator_ctx, &operation_id)
            .await;
    committed(&scanned);

    assert_eq!(count_rows(&fx, "migration_external_reports", "").await, 1);
    let ht = fx.harness.begin_tx(&fx.tenant).await;
    let row = ht
        .tx
        .query_one(Statement::from_string(
            sea_orm::DbBackend::Postgres,
            format!(
                "SELECT state, findings::text AS findings FROM {}",
                fx.tenant.table("migration_external_reports"),
            ),
        ))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.try_get::<String>("", "state").unwrap(), "PARKED");
    let findings: serde_json::Value =
        serde_json::from_str(&row.try_get::<String>("", "findings").unwrap()).unwrap();
    assert_eq!(findings["parked_effects_total"].as_u64().unwrap(), 2);
    // Provider idempotency keys are preserved verbatim — resend, when the
    // operator approves it, reuses the recorded identity.
    let keys: Vec<&str> = findings["parked_effects"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|e| e["provider_idempotency_key"].as_str())
        .collect();
    assert!(keys.contains(&"ek-1") && keys.contains(&"ek-2"));
    ht.rollback().await.expect("rollback");

    // The durable attention item exists — dedupe-keyed per fence epoch.
    assert_eq!(
        count_rows(
            &fx,
            "work_items",
            "WHERE item_type='MIGRATION_EXTERNAL_REVIEW'"
        )
        .await,
        1
    );
    // A repeat scan does not mint a second work item (same dedupe key).
    let rescanned =
        service::external_scan_operation(&fx.harness.registry, &fx.operator_ctx, &operation_id)
            .await;
    committed(&rescanned);
    assert_eq!(
        count_rows(
            &fx,
            "work_items",
            "WHERE item_type='MIGRATION_EXTERNAL_REVIEW'"
        )
        .await,
        1
    );
    assert_eq!(count_rows(&fx, "migration_external_reports", "").await, 2);
}
