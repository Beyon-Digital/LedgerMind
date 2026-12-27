//! E07 real-Postgres proofs for the close/reopen orchestration lane
//! (handoff §5.4, §14.7, §22, §25 E07 acceptance; contracts/v1/
//! {command-envelope,lock-order-and-transactions,error-vocabulary}.md):
//!
//!   * close definitions are versioned contracts (create/revise/
//!     activate/retire) with typed hard/soft checks, an accountable
//!     owner, an exception policy, and a signoff quorum;
//!   * readiness is a deterministic SET of per-check results pinned to
//!     data-derived source-version tokens — never a percentage;
//!   * `close.period.commit` re-evaluates every check LIVE under the
//!     period FOR UPDATE + the book calendar guard — a cached snapshot
//!     can never bypass a live blocker;
//!   * a posting racing a close serializes on the period row: the
//!     posting lands in-period or fails PERIOD_CLOSED, never both;
//!   * signoffs carry only when they attest a stored verdict set
//!     byte-identical (verdict + source_version) to the live gate
//!     evaluation — a moved source version forces re-attestation;
//!   * reopen runs through `context::reopen_period` under a bound P10
//!     approval and records an append-only invalidation ledger —
//!     dependent snapshots/reports flagged, historical evidence never
//!     mutated.
//!
//! Same `#[path]`-include technique as `finance_schedules.rs` /
//! `finance_revenue.rs`: the close subtree compiles under identical
//! bytes — its `crate::finance::*` references resolve to the real
//! `core_lib` modules through the `mod finance` shim below, exactly as
//! the post-wiring crate resolves them. No sleeps: the races poll
//! `pg_stat_activity` for lock waiters.

mod common;
mod finance_harness;

use std::time::Duration;

// ---- crate-path shims for the #[path]-included lane -------------------
mod db {
    pub use core_lib::db::*;
}
mod errors {
    pub use core_lib::errors::*;
}
mod ledger {
    #[allow(unused_imports)]
    pub use core_lib::ledger::*;
}
mod render {
    pub use core_lib::render::*;
}
mod finance {
    pub mod context {
        pub use core_lib::finance::context::*;
    }
    pub mod authorization {
        pub use core_lib::finance::authorization::*;
    }
    pub mod clock {
        pub use core_lib::finance::clock::*;
    }
    pub mod commands {
        pub use core_lib::finance::commands::*;
    }
    pub mod evidence {
        pub use core_lib::finance::evidence::*;
    }
    pub mod workflow {
        pub use core_lib::finance::workflow::*;
    }
    pub mod reporting {
        pub use core_lib::finance::reporting::*;
    }
    /// The included close tree sees itself through
    /// `crate::finance::close::*` — map that to the `#[path]`-included
    /// module below, like the post-wiring crate.
    pub mod close {
        #[allow(unused_imports)]
        pub use crate::close::*;
    }
}

// The close lane under test — `#[path]`-compiled at identical bytes.
#[allow(dead_code)]
#[path = "../../src/finance/close/mod.rs"]
pub mod close;

use core_lib::finance::commands::error::CommandError;
use core_lib::finance::commands::uow::Execution;
use sea_orm::{ConnectionTrait, Statement};
use uuid::Uuid;

use close::types::{
    CheckKind, CheckLevel, CheckSpec, DefinitionCreateSpec, DefinitionReviseSpec, DefinitionStatus,
};
use core_lib::finance::{authorization, context, evidence, identity, posting, workflow};
use core_lib::workspaces::OWNER_SCOPES;
use finance_harness::fixtures::{FinanceHarness, TenantFixture};
use posting::plan::{JournalPosting, PostingLine};

fn skip() -> bool {
    common::docker_tests_disabled()
}

const POST_DATE: &str = "2026-06-15";

// ---------------------------------------------------------------------------
// fixture
// ---------------------------------------------------------------------------

struct Fx<'a> {
    harness: &'a FinanceHarness,
    tenant: TenantFixture,
    owner: Uuid,
    entity_id: Uuid,
    book_id: Uuid,
    year_id: Uuid,
    period_id: Uuid,
    owner_ctx: authorization::ResolvedExecutionContext,
}

/// Pool tenant + P05 catalog + owner membership + mapped entity +
/// primary book + kernel DDL + every lane the close surface reads
/// (posting, evidence, jobs, workflow, temporal, master_data) + the
/// close DDL itself + an OPEN fiscal period covering `POST_DATE` + the
/// shared chart.
async fn fixture<'a>(harness: &'a FinanceHarness, label: &str) -> Fx<'a> {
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
    ht.exec(posting::ddl::TENANT_DDL)
        .await
        .expect("posting ddl");
    ht.exec(core_lib::finance::jobs::ddl::JOBS_TENANT_DDL)
        .await
        .expect("jobs ddl");
    ht.exec(core_lib::finance::evidence::ddl::TENANT_DDL)
        .await
        .expect("evidence ddl");
    ht.exec(core_lib::finance::workflow::ddl::WORKFLOW_TENANT_DDL)
        .await
        .expect("workflow ddl");
    ht.exec(core_lib::finance::temporal::ddl::TENANT_DDL)
        .await
        .expect("temporal ddl");
    ht.exec(core_lib::finance::commercial::master_data::TENANT_DDL)
        .await
        .expect("master_data ddl");
    ht.exec(close::ddl::TENANT_DDL).await.expect("close ddl");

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
    let period = context::create_fiscal_period(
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
         ('9000','Suspense clearing','ASSET',0,true)",
    )
    .await
    .expect("chart seed");

    ht.commit().await.expect("book+ddl commit");

    let owner_ctx = authorization::resolve_rest(
        &harness.registry,
        &tenant.ctx(&owner.to_string()),
        &authorization::RequestSelection {
            entity_id: Some(mapped.entity_id),
            book_id: Some(book.id),
            correlation_id: Some("corr-e07".into()),
            causation_id: None,
        },
    )
    .await
    .expect("owner ctx resolves");

    Fx {
        harness,
        tenant,
        owner,
        entity_id: mapped.entity_id,
        book_id: book.id,
        year_id: year.id,
        period_id: period.id,
        owner_ctx,
    }
}

async fn catalog_insert_user(h: &FinanceHarness, user: Uuid) {
    h.registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.users (id,email,password_hash,first_name,last_name) \
             VALUES ('{user}','{user}@close.test','!external-auth','','') \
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
// helpers
// ---------------------------------------------------------------------------

async fn count_rows(fx: &Fx<'_>, table: &str, extra_where: &str) -> i64 {
    let pool = fx.harness.pool_conn().await;
    let sql = format!(
        "SELECT COUNT(*)::text AS n FROM {} {extra_where}",
        fx.tenant.table(table)
    );
    let row = pool
        .query_one(Statement::from_string(sea_orm::DbBackend::Postgres, sql))
        .await
        .expect("count query")
        .expect("row");
    row.try_get::<String>("", "n").unwrap().parse().unwrap()
}

/// `pg_stat_activity` lock-waiter poll — the deterministic "the
/// challenger is visibly queued behind the held lock" check.
async fn wait_for_lock_waiter(fx: &Fx<'_>, needle: &str) -> bool {
    let admin = fx.harness.pool_conn().await;
    for _ in 0..500 {
        let row = admin
            .query_one(Statement::from_string(
                sea_orm::DbBackend::Postgres,
                format!(
                    "SELECT COUNT(*)::bigint AS n FROM pg_stat_activity \
                     WHERE wait_event_type='Lock' AND state='active' \
                     AND datname=current_database() AND query LIKE '%{needle}%'"
                ),
            ))
            .await
            .unwrap()
            .unwrap();
        if row.try_get::<i64>("", "n").unwrap() > 0 {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    false
}

fn committed(exec: Execution, ctx: &str) -> serde_json::Value {
    let Execution::Committed { receipt, .. } = exec else {
        panic!("{ctx}: expected committed execution");
    };
    assert_eq!(receipt.state.as_str(), "SUCCEEDED", "{ctx}: {receipt:?}");
    receipt.result.clone().expect("result json")
}

fn denied(exec: Execution, code: &str) -> serde_json::Value {
    let Execution::Committed { receipt, .. } = exec else {
        panic!("expected committed execution");
    };
    assert_eq!(receipt.state.as_str(), "DENIED");
    assert_eq!(receipt.error_code.as_deref(), Some(code));
    receipt.result.clone().expect("denial result")
}

/// The standard two-line balanced posting (1000 → 4000 revenue).
fn standard_input(fx: &Fx<'_>, key: &str) -> JournalPosting {
    JournalPosting {
        idempotency_key: key.into(),
        book_id: Some(fx.book_id),
        accounting_date: context::AccountingDate::parse(POST_DATE).unwrap(),
        description: "E07 close-race posting".into(),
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

async fn post(fx: &Fx<'_>, input: JournalPosting) -> Result<Execution, CommandError> {
    let mut input = input;
    // LM-PAR-02: `journal.post` is claim-required — mint the binding the
    // envelope will carry, then attach the claim to the input.
    let binding = input.claim_binding(&fx.owner_ctx, input.book_id.unwrap_or(fx.book_id));
    input.claim_id = Some(
        authorization::mint_claim(&fx.harness.registry, &fx.owner_ctx, &binding)
            .await
            .expect("claim mints")
            .id,
    );
    posting::service::post_journal(&fx.harness.registry, &fx.owner_ctx, input).await
}

/// A minimal always-passing definition: one HARD OPEN_WORK_ITEMS check
/// (the fixture has none open until seeded) + one SOFT OPEN_WORK_ITEMS
/// sibling to exercise the level split.
fn definition_spec(code: &str) -> DefinitionCreateSpec {
    DefinitionCreateSpec {
        code: code.into(),
        name: format!("{code} close"),
        owner: "controller".into(),
        required_signoffs: 0,
        exception_policy: serde_json::json!({"waive_soft": true}),
        checks: vec![CheckSpec {
            check_key: "open_work_items".into(),
            kind: CheckKind::OpenWorkItems,
            level: CheckLevel::Hard,
            params: serde_json::json!({}),
            evidence_required: false,
            waivable: false,
        }],
        activate: true,
    }
}

async fn create_definition(
    fx: &Fx<'_>,
    key: &str,
    spec: DefinitionCreateSpec,
) -> serde_json::Value {
    let exec = close::service::definition_create(&fx.harness.registry, &fx.owner_ctx, key, spec)
        .await
        .expect("definition create executes");
    committed(exec, "definition.create")
}

fn def_id(result: &serde_json::Value) -> Uuid {
    Uuid::parse_str(
        result["definition"]["definition_id"]
            .as_str()
            .expect("definition_id"),
    )
    .unwrap()
}

async fn open_run(fx: &Fx<'_>, key: &str, definition_id: Uuid) -> serde_json::Value {
    let exec = close::service::run_open(
        &fx.harness.registry,
        &fx.owner_ctx,
        key,
        definition_id,
        fx.period_id,
    )
    .await
    .expect("run open executes");
    committed(exec, "run.open")
}

fn run_id_of(result: &serde_json::Value) -> Uuid {
    Uuid::parse_str(result["run"]["run_id"].as_str().expect("run_id")).unwrap()
}

async fn evaluate(
    fx: &Fx<'_>,
    key: &str,
    run_id: Uuid,
    expected_version: i64,
) -> serde_json::Value {
    let exec = close::service::readiness_evaluate(
        &fx.harness.registry,
        &fx.owner_ctx,
        key,
        run_id,
        expected_version,
    )
    .await
    .expect("readiness evaluate executes");
    committed(exec, "readiness.evaluate")
}

async fn run_get(fx: &Fx<'_>, run_id: Uuid) -> serde_json::Value {
    close::service::run_get(&fx.harness.registry, &fx.owner_ctx, run_id)
        .await
        .expect("run get")
        .expect("run exists")
}

/// Seed one required OPEN work item — the hard blocker.
async fn seed_required_work_item(fx: &Fx<'_>, title: &str) -> Uuid {
    let id = Uuid::new_v4();
    let pool = fx.harness.pool_conn().await;
    pool.execute_unprepared(&format!(
        "INSERT INTO {} (work_item_id, entity_id, book_id, item_type, title_key, \
         queue, status, required, dedupe_key) \
         VALUES ('{id}','{}','{}','CLOSE_TASK','{title}','close','OPEN',true,'{id}')",
        fx.tenant.table("work_items"),
        fx.entity_id,
        fx.book_id,
    ))
    .await
    .expect("work item seed");
    id
}

/// Seed one OPEN control finding (joined to an INFO-severity control
/// definition) so the CONTROL_FINDINGS check evaluates a real FAIL.
async fn seed_open_finding(fx: &Fx<'_>, label: &str) {
    let control_id = Uuid::new_v4();
    let finding_id = Uuid::new_v4();
    let eval_id = Uuid::new_v4();
    let cmd_id = Uuid::new_v4();
    let pool = fx.harness.pool_conn().await;
    pool.execute_unprepared(&format!(
        "INSERT INTO {} (control_id, entity_id, control_key, name, source_kind, \
         severity, owner, created_command_id, created_by) \
         VALUES ('{control_id}','{}','e07-ctrl-{label}','E07 finding control', \
         'OVERDUE_WORK','INFO','e07-close-test','{cmd_id}','e07-close-test')",
        fx.tenant.table("control_definitions"),
        fx.entity_id,
    ))
    .await
    .expect("control definition seed");
    pool.execute_unprepared(&format!(
        "INSERT INTO {} (finding_id, entity_id, control_id, dedupe_key, \
         subject_kind, subject_id, state, first_evaluation_id, last_evaluation_id) \
         VALUES ('{finding_id}','{}','{control_id}','e07-finding-{label}', \
         'PERIOD','period','OPEN','{eval_id}','{eval_id}')",
        fx.tenant.table("control_findings"),
        fx.entity_id,
    ))
    .await
    .expect("control finding seed");
}

/// Seed one in-scope evidence object through the P9 service.
async fn seed_evidence(fx: &Fx<'_>, key: &str) -> Uuid {
    let input = evidence::types::RecordDocumentInput {
        document_type: "CLOSE_PACK".into(),
        origin_channel: evidence::types::OriginChannel::Api,
        received_at: None,
        retention_class: evidence::types::RetentionClass::Accounting,
        book_id: Some(fx.book_id),
        source_media_object_id: None,
        source_bucket: "local".into(),
        source_object_key: format!("close/{key}.pdf"),
        checksum_sha256: format!("{:064x}", key.len() as u64 + 7),
        encryption_status: evidence::types::EncryptionStatus::Unencrypted,
        detail: serde_json::json!({"purpose": "e07"}),
        size_bytes: Some(128),
        version_media_object_id: None,
    };
    let exec = evidence::service::record_document(
        &fx.harness.registry,
        &fx.owner_ctx,
        &format!("ev-{key}"),
        input,
    )
    .await
    .expect("record document executes");
    let res = committed(exec, "evidence.record_document");
    Uuid::parse_str(res["evidence_id"].as_str().expect("evidence_id")).unwrap()
}

// ---------------------------------------------------------------------------
// definitions
// ---------------------------------------------------------------------------

/// Close definitions are versioned contracts: create seeds version 1
/// with its check set; revise writes a replacement set under
/// `version + 1` behind the row CAS; activate arms the definition;
/// retire is terminal.
#[tokio::test]
async fn close_definition_lifecycle_is_versioned() {
    if skip() {
        return;
    }
    let harness = FinanceHarness::boot("e07-def").await.expect("docker");
    let fx = fixture(&harness, "e07-def").await;

    // Create DRAFT — cannot open runs until activated.
    let mut spec = definition_spec("FY26-JUN");
    spec.activate = false;
    let res = create_definition(&fx, "k-def", spec).await;
    let definition_id = def_id(&res);
    assert_eq!(res["definition"]["status"].as_str(), Some("DRAFT"));
    assert_eq!(res["definition"]["version"].as_i64(), Some(1));
    assert_eq!(res["check_count"].as_i64(), Some(1));

    // A run open against a DRAFT definition is forbidden.
    let err = close::service::run_open(
        &fx.harness.registry,
        &fx.owner_ctx,
        "k-run-draft",
        definition_id,
        fx.period_id,
    )
    .await
    .expect_err("draft cannot open runs");
    assert_eq!(err.code(), "FORBIDDEN");
    assert!(err.reason().contains("definition_not_active"), "{err:?}");

    // Activate via the lifecycle command (CAS on row_version).
    let exec = close::service::definition_transition(
        &fx.harness.registry,
        &fx.owner_ctx,
        "k-act",
        definition_id,
        DefinitionStatus::Active,
        1,
    )
    .await
    .expect("activate executes");
    let res = committed(exec, "definition.activate");
    assert_eq!(res["definition"]["status"].as_str(), Some("ACTIVE"));
    assert_eq!(res["definition"]["row_version"].as_i64(), Some(2));

    // Revise appends the replacement check set under version 2.
    let exec = close::service::definition_revise(
        &fx.harness.registry,
        &fx.owner_ctx,
        "k-rev",
        DefinitionReviseSpec {
            definition_id,
            expected_version: 2,
            checks: vec![
                CheckSpec {
                    check_key: "open_work_items".into(),
                    kind: CheckKind::OpenWorkItems,
                    level: CheckLevel::Hard,
                    params: serde_json::json!({}),
                    evidence_required: false,
                    waivable: false,
                },
                CheckSpec {
                    check_key: "suspense_net".into(),
                    kind: CheckKind::SuspenseReview,
                    level: CheckLevel::Soft,
                    params: serde_json::json!({}),
                    evidence_required: false,
                    waivable: true,
                },
            ],
            name: Some("June close v2".into()),
            owner: None,
            required_signoffs: None,
            exception_policy: None,
        },
    )
    .await
    .expect("revise executes");
    let res = committed(exec, "definition.revise");
    assert_eq!(res["definition"]["version"].as_i64(), Some(2));
    assert_eq!(res["definition"]["name"].as_str(), Some("June close v2"));
    assert_eq!(res["check_count"].as_i64(), Some(2));

    // Stale CAS rejected.
    let err = close::service::definition_revise(
        &fx.harness.registry,
        &fx.owner_ctx,
        "k-rev-stale",
        DefinitionReviseSpec {
            definition_id,
            expected_version: 2,
            checks: vec![CheckSpec {
                check_key: "x".into(),
                kind: CheckKind::OpenWorkItems,
                level: CheckLevel::Soft,
                params: serde_json::json!({}),
                evidence_required: false,
                waivable: false,
            }],
            name: None,
            owner: None,
            required_signoffs: None,
            exception_policy: None,
        },
    )
    .await
    .expect_err("stale CAS");
    assert_eq!(err.code(), "VERSION_CONFLICT");

    // The version-2 check set is what a new run pins.
    let exec = close::service::run_open(
        &fx.harness.registry,
        &fx.owner_ctx,
        "k-run1",
        definition_id,
        fx.period_id,
    )
    .await
    .expect("run open");
    let res = committed(exec, "run.open");
    assert_eq!(res["run"]["definition_version"].as_i64(), Some(2));

    // One OPEN run per (book, period) — a second open conflicts.
    let err = close::service::run_open(
        &fx.harness.registry,
        &fx.owner_ctx,
        "k-run2",
        definition_id,
        fx.period_id,
    )
    .await
    .expect_err("second open run conflicts");
    assert_eq!(err.code(), "IDEMPOTENCY_CONFLICT");

    // Retire is terminal (CAS'd at row_version 3 after revise).
    let exec = close::service::definition_transition(
        &fx.harness.registry,
        &fx.owner_ctx,
        "k-ret",
        definition_id,
        DefinitionStatus::Retired,
        3,
    )
    .await
    .expect("retire executes");
    let res = committed(exec, "definition.retire");
    assert_eq!(res["definition"]["status"].as_str(), Some("RETIRED"));

    // Retired definitions cannot revise.
    let err = close::service::definition_revise(
        &fx.harness.registry,
        &fx.owner_ctx,
        "k-rev-ret",
        DefinitionReviseSpec {
            definition_id,
            expected_version: 4,
            checks: vec![CheckSpec {
                check_key: "y".into(),
                kind: CheckKind::OpenWorkItems,
                level: CheckLevel::Soft,
                params: serde_json::json!({}),
                evidence_required: false,
                waivable: false,
            }],
            name: None,
            owner: None,
            required_signoffs: None,
            exception_policy: None,
        },
    )
    .await
    .expect_err("retired cannot revise");
    assert_eq!(err.code(), "FORBIDDEN");
    assert!(err.reason().contains("definition_retired"), "{err:?}");
}

/// Definition payload validation is total: empty check sets, duplicate
/// check keys, and bad bounds are rejected before any write.
#[tokio::test]
async fn definition_specs_validate_totally() {
    if skip() {
        return;
    }
    let harness = FinanceHarness::boot("e07-spec").await.expect("docker");
    let fx = fixture(&harness, "e07-spec").await;

    let mut spec = definition_spec("EMPTY");
    spec.checks = vec![];
    let err =
        close::service::definition_create(&fx.harness.registry, &fx.owner_ctx, "k-empty", spec)
            .await
            .expect_err("empty check set rejected");
    assert_eq!(err.code(), "FORBIDDEN");
    assert!(err.reason().contains("checks_required"), "{err:?}");

    let mut spec = definition_spec("DUP");
    spec.checks.push(spec.checks[0].clone());
    let err = close::service::definition_create(&fx.harness.registry, &fx.owner_ctx, "k-dup", spec)
        .await
        .expect_err("duplicate check key rejected");
    assert_eq!(err.code(), "FORBIDDEN");
    assert!(err.reason().contains("check_key_duplicate"), "{err:?}");

    let mut spec = definition_spec("BADKEY");
    spec.checks[0].check_key = "not a key".into();
    let err =
        close::service::definition_create(&fx.harness.registry, &fx.owner_ctx, "k-badkey", spec)
            .await
            .expect_err("bad check key rejected");
    assert_eq!(err.code(), "FORBIDDEN");

    assert_eq!(count_rows(&fx, "close_definitions", "").await, 0);
    assert_eq!(count_rows(&fx, "command_receipts", "").await, 0);
}

// ---------------------------------------------------------------------------
// readiness — deterministic, source-versioned, never a percentage
// ---------------------------------------------------------------------------

/// `close.readiness.evaluate` writes a snapshot whose per-check results
/// pin data-derived source-version tokens; once the source moves (here:
/// a posted journal moves `book_heads.head`), the stored verdict's
/// effective verdict is STALE — flagged, never green.
#[tokio::test]
async fn readiness_is_source_versioned_and_stale_flagged() {
    if skip() {
        return;
    }
    let harness = FinanceHarness::boot("e07-stale").await.expect("docker");
    let fx = fixture(&harness, "e07-stale").await;

    // Definition: HARD ar/ap tie-out (source token carries book_head) +
    // SOFT open-work-items.
    let mut spec = definition_spec("STALE-CHECK");
    spec.checks = vec![
        CheckSpec {
            check_key: "ar_ap_tie".into(),
            kind: CheckKind::ArApControlTieOut,
            level: CheckLevel::Hard,
            params: serde_json::json!({}),
            evidence_required: false,
            waivable: false,
        },
        CheckSpec {
            check_key: "open_items".into(),
            kind: CheckKind::OpenWorkItems,
            level: CheckLevel::Soft,
            params: serde_json::json!({}),
            evidence_required: false,
            waivable: true,
        },
    ];
    let def = create_definition(&fx, "k-def", spec).await;
    let run = open_run(&fx, "k-run", def_id(&def)).await;
    let run_id = run_id_of(&run);

    // Evaluate — the ar/ap tie-out runs against the real provisioned
    // AR/AP tables and PASSES (no mapped control accounts → balanced);
    // the verdict pins the source token (book_head + per-side maxima).
    let res = evaluate(&fx, "k-eval", run_id, 1).await;
    let snapshot_id = res["snapshot_id"].as_str().unwrap().to_string();
    let results = res["results"].as_array().expect("results array");
    assert_eq!(results.len(), 2);
    let tie = results
        .iter()
        .find(|r| r["check_key"] == "ar_ap_tie")
        .expect("tie row");
    assert_eq!(tie["verdict"].as_str(), Some("PASS"));
    assert!(
        tie["source_version"].is_object(),
        "source token pinned: {}",
        tie["source_version"]
    );
    let items = results
        .iter()
        .find(|r| r["check_key"] == "open_items")
        .expect("items row");
    assert_eq!(items["verdict"].as_str(), Some("PASS"));

    // Move the book head — a posted journal inside the period.
    let _ = committed(
        post(&fx, standard_input(&fx, "k-move"))
            .await
            .expect("post"),
        "post moves head",
    );

    // The stored snapshot reads back verbatim; the data-derived check's
    // EFFECTIVE verdict is STALE — a green on moved data is flagged,
    // never green.
    let view = run_get(&fx, run_id).await;
    let effective = view["effective_results"].as_array().expect("effective");
    let tie_eff = effective
        .iter()
        .find(|r| r["check_key"] == "ar_ap_tie")
        .expect("tie effective");
    assert_eq!(tie_eff["verdict"].as_str(), Some("PASS"));
    assert_eq!(tie_eff["effective_verdict"].as_str(), Some("STALE"));
    // The watermark-tokened check is untouched by a posting — it stays
    // green; the flag is surgical, not blanket.
    let items_eff = effective
        .iter()
        .find(|r| r["check_key"] == "open_items")
        .expect("items effective");
    assert_eq!(items_eff["verdict"].as_str(), Some("PASS"));
    assert_eq!(items_eff["effective_verdict"].as_str(), Some("PASS"));

    // The deterministic result SET is ordered + carries both tokens —
    // the machine-diffable shape (no percentages anywhere).
    assert!(view.get("readiness_pct").is_none(), "no fake readiness %");
    let _ = snapshot_id;
}

/// A cached green snapshot cannot bypass a blocker that materialized
/// after evaluation — the commit gate re-evaluates live under the
/// period locks.
#[tokio::test]
async fn cached_readiness_cannot_bypass_live_blocker() {
    if skip() {
        return;
    }
    let harness = FinanceHarness::boot("e07-cached").await.expect("docker");
    let fx = fixture(&harness, "e07-cached").await;

    let def = create_definition(&fx, "k-def", definition_spec("BYPASS")).await;
    let run = open_run(&fx, "k-run", def_id(&def)).await;
    let run_id = run_id_of(&run);

    // Green snapshot BEFORE the blocker exists.
    let res = evaluate(&fx, "k-eval", run_id, 1).await;
    let results = res["results"].as_array().unwrap();
    assert_eq!(results[0]["verdict"].as_str(), Some("PASS"));
    assert_eq!(res["hard_blockers"].as_array().unwrap().len(), 0);

    // The blocker lands after the snapshot.
    seed_required_work_item(&fx, "resolve-before-close").await;

    // The commit re-evaluates live: the cached PASS is never consulted.
    let exec = close::service::period_commit(
        &fx.harness.registry,
        &fx.owner_ctx,
        "k-commit",
        run_id,
        "SOFT_CLOSED",
        1,
        None,
    )
    .await
    .expect("commit executes");
    let res = denied(exec, "FORBIDDEN");
    assert_eq!(
        res["deny_reason"].as_str(),
        Some("hard_blocker:open_work_items")
    );
    // The committed snapshot records the live FAIL — evidence of the
    // blocked gate, not a success.
    let results = res["results"].as_array().unwrap();
    let blocker = &results[0];
    assert_eq!(blocker["verdict"].as_str(), Some("FAIL"));
    assert_eq!(blocker["detail"]["open_required_items"].as_i64(), Some(1));

    // Period untouched, run still OPEN, no commit stamp.
    let ht = fx.harness.begin_tx(&fx.tenant).await;
    let period = context::get_fiscal_period(&ht.tx, fx.period_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(period.state, context::PeriodState::Open);
    ht.commit().await.unwrap();
    let view = run_get(&fx, run_id).await;
    assert_eq!(view["run"]["status"].as_str(), Some("OPEN"));
    assert_eq!(
        count_rows(&fx, "close_readiness_snapshots", "WHERE for_commit = true").await,
        1,
        "the denied gate's snapshot is durable evidence"
    );
}

// ---------------------------------------------------------------------------
// the commit gate
// ---------------------------------------------------------------------------

/// A HARD blocker holds even when every SOFT check is green: the commit
/// is denied, the gate's evaluation is persisted as evidence, and the
/// period remains OPEN. Resolving the blocker lets the same gate pass.
#[tokio::test]
async fn hard_blocker_holds_with_soft_checks_green() {
    if skip() {
        return;
    }
    let harness = FinanceHarness::boot("e07-hard").await.expect("docker");
    let fx = fixture(&harness, "e07-hard").await;

    let mut spec = definition_spec("HARD-BLOCK");
    spec.checks = vec![
        CheckSpec {
            check_key: "required_items".into(),
            kind: CheckKind::OpenWorkItems,
            level: CheckLevel::Hard,
            params: serde_json::json!({}),
            evidence_required: false,
            waivable: false,
        },
        CheckSpec {
            check_key: "findings_info".into(),
            kind: CheckKind::ControlFindings,
            level: CheckLevel::Soft,
            params: serde_json::json!({"severity": "INFO"}),
            evidence_required: false,
            waivable: true,
        },
    ];
    let def = create_definition(&fx, "k-def", spec).await;
    let run = open_run(&fx, "k-run", def_id(&def)).await;
    let run_id = run_id_of(&run);

    // One OPEN INFO finding → the SOFT check FAILs; a required work
    // item → the HARD check FAILs and denies first, waiver or not.
    seed_open_finding(&fx, "soft-fail").await;
    seed_required_work_item(&fx, "hard-blocker").await;

    let exec = close::service::period_commit(
        &fx.harness.registry,
        &fx.owner_ctx,
        "k-commit1",
        run_id,
        "SOFT_CLOSED",
        1,
        Some("soft findings waived — controls lane unprovisioned".into()),
    )
    .await
    .expect("commit executes");
    let res = denied(exec, "FORBIDDEN");
    // HARD FAIL reaches the deny before the soft waiver matters.
    assert_eq!(
        res["deny_reason"].as_str(),
        Some("hard_blocker:required_items")
    );

    // Resolve the blocker — status RESOLVED drops it from the check
    // (the work-item guard demands row_version + 1 and a legal
    // transition: OPEN -> RESOLVED).
    let pool = fx.harness.pool_conn().await;
    pool.execute_unprepared(&format!(
        "UPDATE {} SET status = 'RESOLVED', resolved_at = NOW(), \
         row_version = row_version + 1, updated_at = NOW() \
         WHERE status = 'OPEN' AND required = true",
        fx.tenant.table("work_items")
    ))
    .await
    .expect("resolve work item");

    // Re-commit — the SOFT FAIL is the only non-green now; the
    // definition's `waive_soft` policy + note + waivable flag waives it.
    let exec = close::service::period_commit(
        &fx.harness.registry,
        &fx.owner_ctx,
        "k-commit2",
        run_id,
        "SOFT_CLOSED",
        1,
        Some("controls lane not provisioned — waived".into()),
    )
    .await
    .expect("commit executes");
    let res = committed(exec, "commit passes");
    assert_eq!(res["period_state"].as_str(), Some("SOFT_CLOSED"));
    let results = res["results"].as_array().unwrap();
    let soft = results
        .iter()
        .find(|r| r["check_key"] == "findings_info")
        .unwrap();
    assert_eq!(soft["verdict"].as_str(), Some("WAIVED"));
    assert!(res["waived"]
        .as_array()
        .unwrap()
        .contains(&serde_json::json!("findings_info")));

    // Same gate, second stage: SOFT_CLOSED -> CLOSED. Re-evaluate live
    // again — still waived only when the note is supplied.
    let exec = close::service::period_commit(
        &fx.harness.registry,
        &fx.owner_ctx,
        "k-commit3",
        run_id,
        "CLOSED",
        2,
        Some("still unprovisioned".into()),
    )
    .await
    .expect("full close executes");
    let res = committed(exec, "full close");
    assert_eq!(res["period_state"].as_str(), Some("CLOSED"));

    let ht = fx.harness.begin_tx(&fx.tenant).await;
    let period = context::get_fiscal_period(&ht.tx, fx.period_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(period.state, context::PeriodState::Closed);
    ht.commit().await.unwrap();
    let view = run_get(&fx, run_id).await;
    assert_eq!(view["run"]["status"].as_str(), Some("COMMITTED"));

    // CLOSED rejects new postings.
    let err = post(&fx, standard_input(&fx, "k-after"))
        .await
        .expect_err("closed rejects posting");
    assert_eq!(err.code(), "PERIOD_CLOSED");
}

/// A SOFT blocker with no waiver permission holds the gate — evidence
/// of why the note + policy + waivable triplet is the exception path.
#[tokio::test]
async fn soft_blocker_holds_without_policy_or_note() {
    if skip() {
        return;
    }
    let harness = FinanceHarness::boot("e07-soft").await.expect("docker");
    let fx = fixture(&harness, "e07-soft").await;

    let mut spec = definition_spec("SOFT-BLOCK");
    spec.checks = vec![CheckSpec {
        check_key: "soft_items".into(),
        kind: CheckKind::OpenWorkItems,
        level: CheckLevel::Soft,
        params: serde_json::json!({}),
        evidence_required: false,
        waivable: false, // not waivable even if the policy allowed it
    }];
    let def = create_definition(&fx, "k-def", spec).await;
    let run = open_run(&fx, "k-run", def_id(&def)).await;
    let run_id = run_id_of(&run);
    seed_required_work_item(&fx, "soft-blocker").await;

    let exec = close::service::period_commit(
        &fx.harness.registry,
        &fx.owner_ctx,
        "k-commit",
        run_id,
        "SOFT_CLOSED",
        1,
        Some("would waive".into()),
    )
    .await
    .expect("commit executes");
    let res = denied(exec, "FORBIDDEN");
    assert_eq!(res["deny_reason"].as_str(), Some("soft_blocker:soft_items"));

    // Period stays OPEN.
    let ht = fx.harness.begin_tx(&fx.tenant).await;
    let period = context::get_fiscal_period(&ht.tx, fx.period_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(period.state, context::PeriodState::Open);
    ht.commit().await.unwrap();
}

/// Signoff + evidence are gate inputs, not decorations: the commit
/// denies `evidence_missing` until the required evidence binds, then
/// `signoffs_missing` until a signoff attests the matching snapshot.
#[tokio::test]
async fn evidence_and_signoff_gate_commit() {
    if skip() {
        return;
    }
    let harness = FinanceHarness::boot("e07-evid").await.expect("docker");
    let fx = fixture(&harness, "e07-evid").await;

    let mut spec = definition_spec("EVID-SIGN");
    spec.required_signoffs = 1;
    spec.checks = vec![CheckSpec {
        check_key: "ar_ap_tie".into(),
        kind: CheckKind::ArApControlTieOut,
        level: CheckLevel::Hard,
        params: serde_json::json!({}),
        evidence_required: true,
        waivable: false,
    }];
    let def = create_definition(&fx, "k-def", spec).await;
    let run = open_run(&fx, "k-run", def_id(&def)).await;
    let run_id = run_id_of(&run);

    // No evidence bound → evidence_missing (HARD is UNAVAILABLE here,
    // which fires FIRST — so bind evidence before asserting the gate
    // order: deny is evidence only after hard passes).

    // Attach evidence scoped to the check key.
    let evidence_id = seed_evidence(&fx, "pack1").await;
    let exec = close::service::evidence_attach(
        &fx.harness.registry,
        &fx.owner_ctx,
        "k-ev",
        run_id,
        evidence_id,
        Some("ar_ap_tie".into()),
    )
    .await
    .expect("evidence attach executes");
    committed(exec, "evidence.attach");

    // Unknown check_key on attach is a wiring error.
    let evidence_id_2 = seed_evidence(&fx, "pack2").await;
    let err = close::service::evidence_attach(
        &fx.harness.registry,
        &fx.owner_ctx,
        "k-ev-bad",
        run_id,
        evidence_id_2,
        Some("nonexistent_check".into()),
    )
    .await
    .expect_err("phantom check_key rejected");
    assert_eq!(err.code(), "FORBIDDEN");
    assert!(err.reason().contains("check_key_unknown"), "{err:?}");

    // Commit — the hard check passes (real AR/AP tables tie out), the
    // evidence gate passes (evidence bound) — the deny lands on the
    // signoff quorum.
    let exec = close::service::period_commit(
        &fx.harness.registry,
        &fx.owner_ctx,
        "k-commit0",
        run_id,
        "SOFT_CLOSED",
        1,
        None,
    )
    .await
    .expect("commit executes");
    let res = denied(exec, "FORBIDDEN");
    assert_eq!(res["deny_reason"].as_str(), Some("signoffs_missing"));

    // Switch to a check set where evidence + signoff are the binding
    // constraints and the hard check passes.
    let mut spec2 = definition_spec("EVID-SIGN2");
    spec2.required_signoffs = 1;
    spec2.checks = vec![CheckSpec {
        check_key: "items_clear".into(),
        kind: CheckKind::OpenWorkItems,
        level: CheckLevel::Hard,
        params: serde_json::json!({}),
        evidence_required: true,
        waivable: false,
    }];
    let def2 = create_definition(&fx, "k-def2", spec2).await;
    let def2_id = def_id(&def2);
    // A second period of the same book for run-2.
    let ht = fx.harness.begin_tx(&fx.tenant).await;
    let period2 = context::create_fiscal_period(
        &ht.tx,
        &context::NewFiscalPeriod {
            fiscal_year_id: fx.year_id,
            book_id: fx.book_id,
            seq: 2,
            name: "2026-07".into(),
            start_date: context::AccountingDate::parse("2026-07-01").unwrap(),
            end_date: context::AccountingDate::parse("2026-08-01").unwrap(),
        },
    )
    .await
    .expect("second period");
    ht.commit().await.unwrap();

    let exec = close::service::run_open(
        &fx.harness.registry,
        &fx.owner_ctx,
        "k-run2",
        def2_id,
        period2.id,
    )
    .await
    .expect("run2 open");
    let run2 = committed(exec, "run.open");
    let run2_id = run_id_of(&run2);

    // Commit without evidence → evidence_missing.
    let exec = close::service::period_commit(
        &fx.harness.registry,
        &fx.owner_ctx,
        "k-c2",
        run2_id,
        "SOFT_CLOSED",
        1,
        None,
    )
    .await
    .expect("commit executes");
    let res = denied(exec, "FORBIDDEN");
    assert_eq!(
        res["deny_reason"].as_str(),
        Some("evidence_missing:items_clear")
    );

    // Bind evidence → now signoffs_missing (no attested snapshot).
    let exec = close::service::evidence_attach(
        &fx.harness.registry,
        &fx.owner_ctx,
        "k-ev2",
        run2_id,
        evidence_id_2,
        Some("items_clear".into()),
    )
    .await
    .expect("attach");
    committed(exec, "attach 2");

    let exec = close::service::period_commit(
        &fx.harness.registry,
        &fx.owner_ctx,
        "k-c3",
        run2_id,
        "SOFT_CLOSED",
        1,
        None,
    )
    .await
    .expect("commit executes");
    let res = denied(exec, "FORBIDDEN");
    assert_eq!(res["deny_reason"].as_str(), Some("signoffs_missing"));

    // Evaluate + sign off the snapshot → commit passes.
    let res = evaluate(&fx, "k-eval2", run2_id, 1).await;
    let snapshot2 = Uuid::parse_str(res["snapshot_id"].as_str().unwrap()).unwrap();
    let exec = close::service::signoff_record(
        &fx.harness.registry,
        &fx.owner_ctx,
        "k-sign",
        run2_id,
        snapshot2,
        "controller".into(),
        Some("tie-out reviewed".into()),
    )
    .await
    .expect("signoff executes");
    let res = committed(exec, "signoff.record");
    assert!(res["signoff_id"].is_string());

    let exec = close::service::period_commit(
        &fx.harness.registry,
        &fx.owner_ctx,
        "k-c4",
        run2_id,
        "SOFT_CLOSED",
        1,
        None,
    )
    .await
    .expect("commit executes");
    let res = committed(exec, "commit after evidence+signoff");
    assert_eq!(res["period_state"].as_str(), Some("SOFT_CLOSED"));
    assert_eq!(res["signoffs_carried"].as_i64(), Some(1));
}

/// A signoff attests a recorded verdict set — a source move between the
/// attestation and the commit forces re-attestation (`signoffs_stale`),
/// not a green ride-through.
#[tokio::test]
async fn signoffs_stale_when_source_moves() {
    if skip() {
        return;
    }
    let harness = FinanceHarness::boot("e07-signstale").await.expect("docker");
    let fx = fixture(&harness, "e07-signstale").await;

    let mut spec = definition_spec("STALE-SIGN");
    spec.required_signoffs = 1;
    spec.checks = vec![CheckSpec {
        check_key: "ar_ap_tie".into(),
        kind: CheckKind::SuspenseReview, // green + book_head-tokened
        level: CheckLevel::Hard,
        params: serde_json::json!({}),
        evidence_required: false,
        waivable: false,
    }];
    let def = create_definition(&fx, "k-def", spec).await;
    let run = open_run(&fx, "k-run", def_id(&def)).await;
    let run_id = run_id_of(&run);

    // Evaluate + sign off — attests the pre-posting source state.
    let res = evaluate(&fx, "k-eval", run_id, 1).await;
    let snapshot_id = Uuid::parse_str(res["snapshot_id"].as_str().unwrap()).unwrap();
    let exec = close::service::signoff_record(
        &fx.harness.registry,
        &fx.owner_ctx,
        "k-sign",
        run_id,
        snapshot_id,
        "controller".into(),
        None,
    )
    .await
    .expect("signoff executes");
    committed(exec, "signoff");

    // The source moves: a posting lands inside the period (book_head ++,
    // GL balances change) — the attested set no longer matches live.
    let _ = committed(
        post(&fx, standard_input(&fx, "k-move"))
            .await
            .expect("post"),
        "post",
    );

    let exec = close::service::period_commit(
        &fx.harness.registry,
        &fx.owner_ctx,
        "k-c1",
        run_id,
        "SOFT_CLOSED",
        1,
        None,
    )
    .await
    .expect("commit executes");
    let res = denied(exec, "FORBIDDEN");
    assert_eq!(res["deny_reason"].as_str(), Some("signoffs_stale"), "{res}");

    // Re-attest the new live evaluation → the gate passes.
    let res = evaluate(&fx, "k-eval2", run_id, 1).await;
    let snapshot2 = Uuid::parse_str(res["snapshot_id"].as_str().unwrap()).unwrap();
    let exec = close::service::signoff_record(
        &fx.harness.registry,
        &fx.owner_ctx,
        "k-sign2",
        run_id,
        snapshot2,
        "controller".into(),
        None,
    )
    .await
    .expect("signoff 2");
    committed(exec, "signoff2");

    let exec = close::service::period_commit(
        &fx.harness.registry,
        &fx.owner_ctx,
        "k-c2",
        run_id,
        "SOFT_CLOSED",
        1,
        None,
    )
    .await
    .expect("commit executes");
    let res = committed(exec, "commit after re-attestation");
    assert_eq!(res["period_state"].as_str(), Some("SOFT_CLOSED"));
}

// ---------------------------------------------------------------------------
// the posting/close race — barrier-tested serialization
// ---------------------------------------------------------------------------

/// §5.4 + §25-E07: a posting and a close racing the same period
/// serialize on the period row — the poster's `FOR SHARE` and the
/// close's `FOR UPDATE` never interleave into a lost write.
///
/// Case (a): the close queues first behind a held X-lock → it commits
/// first → the posting observes SOFT_CLOSED and fails PERIOD_CLOSED.
/// Case (b): the posting queues first → it lands in-period → the close
/// then proceeds and commits.
#[tokio::test]
async fn posting_racing_close_serializes() {
    if skip() {
        return;
    }
    let harness = FinanceHarness::boot("e07-race").await.expect("docker");
    let fx = fixture(&harness, "e07-race").await;

    let def = create_definition(&fx, "k-def", definition_spec("RACE")).await;
    let run = open_run(&fx, "k-run", def_id(&def)).await;
    let run_id = run_id_of(&run);

    // ------------------------------------------------------------------
    // Case (a): close queued first.
    // ------------------------------------------------------------------
    {
        // Holder takes FOR UPDATE on the period row — the shared
        // predecessor both racers queue behind.
        let holder = fx.harness.begin_tx(&fx.tenant).await;
        let locked: Option<i32> = {
            let row = holder
                .tx
                .query_one(Statement::from_string(
                    sea_orm::DbBackend::Postgres,
                    format!(
                        "SELECT version FROM {} WHERE id = '{}' FOR UPDATE",
                        fx.tenant.table("fiscal_periods"),
                        fx.period_id
                    ),
                ))
                .await
                .expect("holder lock");
            row.map(|r| r.try_get::<i32>("", "version").unwrap())
        };
        assert_eq!(locked, Some(1));

        // Spawn the close — it will wait on the holder's X-lock.
        let (registry, ctx) = (fx.harness.registry.clone(), fx.owner_ctx.clone());
        let close_task = tokio::spawn(async move {
            close::service::period_commit(
                &registry,
                &ctx,
                "k-commit-race-a",
                run_id,
                "SOFT_CLOSED",
                1,
                None,
            )
            .await
        });
        assert!(
            wait_for_lock_waiter(&fx, "FOR UPDATE").await,
            "close visibly waits on the period lock"
        );

        // Spawn the posting — its FOR SHARE queues behind the close's
        // FOR UPDATE.
        let (registry2, ctx2) = (fx.harness.registry.clone(), fx.owner_ctx.clone());
        let book2 = fx.book_id;
        let post_task = tokio::spawn(async move {
            let input = JournalPosting {
                idempotency_key: "k-race-a".into(),
                book_id: Some(book2),
                accounting_date: context::AccountingDate::parse(POST_DATE).unwrap(),
                description: "racing post".into(),
                lines: vec![
                    PostingLine {
                        account_number: "1000".into(),
                        debit: "10.0000".into(),
                        credit: "0.0000".into(),
                        currency: None,
                        dimension_set_id: None,
                        tax: None,
                    },
                    PostingLine {
                        account_number: "4000".into(),
                        debit: "0.0000".into(),
                        credit: "10.0000".into(),
                        currency: None,
                        dimension_set_id: None,
                        tax: None,
                    },
                ],
                source_refs: vec![],
                correlation_id: Some("corr-race-a".into()),
                causation_id: None,
                claim_id: None,
            };
            // LM-PAR-02: claim bound to this posting's exact payload.
            let mut input = input;
            let binding = input.claim_binding(&ctx2, book2);
            input.claim_id = Some(
                authorization::mint_claim(&registry2, &ctx2, &binding)
                    .await
                    .expect("claim mints")
                    .id,
            );
            posting::service::post_journal(&registry2, &ctx2, input).await
        });

        holder.commit().await.expect("release holder");

        let close_res = close_task.await.expect("close joins");
        let post_res = post_task.await.expect("post joins");

        // The close committed; the posting rejected PERIOD_CLOSED —
        // serialization, never both-and-never.
        let res = committed(close_res.expect("close executes"), "race close");
        assert_eq!(res["period_state"].as_str(), Some("SOFT_CLOSED"));
        let err = post_res.expect_err("post after close rejects");
        assert_eq!(err.code(), "PERIOD_CLOSED");
        assert_eq!(count_rows(&fx, "book_journals", "").await, 0);
    }

    // Reopen the period for case (b) — exercise `context` directly for
    // the reset (the lane's reopen path is proven in the reopen test).
    {
        let ht = fx.harness.begin_tx(&fx.tenant).await;
        context::transition_period(
            &ht.tx,
            fx.period_id,
            context::PeriodState::Closed,
            Some(Uuid::new_v4()),
            2,
        )
        .await
        .expect("close to CLOSED");
        context::reopen_period(&ht.tx, fx.period_id, Uuid::new_v4(), "reset for case b", 3)
            .await
            .expect("reopen");
        // Fresh run for the reopened period.
        ht.commit().await.unwrap();
    }

    // The soft-committed run stays OPEN — the same run gates the
    // reopened period at row_version 2.

    // ------------------------------------------------------------------
    // Case (b): the posting queues first — it lands; the close then
    // proceeds.
    // ------------------------------------------------------------------
    {
        let holder = fx.harness.begin_tx(&fx.tenant).await;
        holder
            .tx
            .execute(Statement::from_string(
                sea_orm::DbBackend::Postgres,
                format!(
                    "SELECT version FROM {} WHERE id = '{}' FOR UPDATE",
                    fx.tenant.table("fiscal_periods"),
                    fx.period_id
                ),
            ))
            .await
            .expect("holder lock");

        let (registry2, ctx2) = (fx.harness.registry.clone(), fx.owner_ctx.clone());
        let book2 = fx.book_id;
        let post_task = tokio::spawn(async move {
            let input = JournalPosting {
                idempotency_key: "k-race-b".into(),
                book_id: Some(book2),
                accounting_date: context::AccountingDate::parse(POST_DATE).unwrap(),
                description: "racing post first".into(),
                lines: vec![
                    PostingLine {
                        account_number: "1000".into(),
                        debit: "5.0000".into(),
                        credit: "0.0000".into(),
                        currency: None,
                        dimension_set_id: None,
                        tax: None,
                    },
                    PostingLine {
                        account_number: "4000".into(),
                        debit: "0.0000".into(),
                        credit: "5.0000".into(),
                        currency: None,
                        dimension_set_id: None,
                        tax: None,
                    },
                ],
                source_refs: vec![],
                correlation_id: Some("corr-race-b".into()),
                causation_id: None,
                claim_id: None,
            };
            // LM-PAR-02: claim bound to this posting's exact payload.
            let mut input = input;
            let binding = input.claim_binding(&ctx2, book2);
            input.claim_id = Some(
                authorization::mint_claim(&registry2, &ctx2, &binding)
                    .await
                    .expect("claim mints")
                    .id,
            );
            posting::service::post_journal(&registry2, &ctx2, input).await
        });
        assert!(
            wait_for_lock_waiter(&fx, "FOR SHARE").await,
            "posting visibly waits on the period lock"
        );

        let (registry, ctx) = (fx.harness.registry.clone(), fx.owner_ctx.clone());
        let close_task = tokio::spawn(async move {
            close::service::period_commit(
                &registry,
                &ctx,
                "k-commit-race-b",
                run_id,
                "SOFT_CLOSED",
                2,
                None,
            )
            .await
        });
        assert!(
            wait_for_lock_waiter(&fx, "FOR UPDATE").await,
            "close visibly queues behind the posting"
        );

        holder.commit().await.expect("release holder");

        let post_res = post_task.await.expect("post joins");
        let close_res = close_task.await.expect("close joins");

        // The posting landed in-period; the close then committed.
        let _ = committed(post_res.expect("post executes"), "race post");
        assert_eq!(count_rows(&fx, "book_journals", "").await, 1);
        let res = committed(close_res.expect("close executes"), "race close b");
        assert_eq!(res["period_state"].as_str(), Some("SOFT_CLOSED"));
    }
}

// ---------------------------------------------------------------------------
// reopen — bound approval + invalidation ledger + epoch bump
// ---------------------------------------------------------------------------

/// `close.period.reopen` requires `period:reopen` capability AND a
/// bound APPROVED approval; on commit it flips the period via
/// `context::reopen_period`, records READINESS_SNAPSHOT/REPORT_SNAPSHOT/
/// PERIOD_MARK invalidations, stamps the run REOPENED, bumps the
/// reopen epoch — and the reopened period accepts new postings.
#[tokio::test]
async fn reopen_invalidates_dependent_snapshots_and_accepts_postings() {
    if skip() {
        return;
    }
    let harness = FinanceHarness::boot("e07-reopen").await.expect("docker");
    let fx = fixture(&harness, "e07-reopen").await;

    let def = create_definition(&fx, "k-def", definition_spec("REOPEN")).await;
    let run = open_run(&fx, "k-run", def_id(&def)).await;
    let run_id = run_id_of(&run);

    // Evaluate (creates a non-commit snapshot) then commit through both
    // stages so the period is CLOSED.
    let _ = evaluate(&fx, "k-eval", run_id, 1).await;
    let exec = close::service::period_commit(
        &fx.harness.registry,
        &fx.owner_ctx,
        "k-c1",
        run_id,
        "SOFT_CLOSED",
        1,
        None,
    )
    .await
    .expect("soft commit");
    let res = committed(exec, "soft commit");
    assert_eq!(res["period_state"].as_str(), Some("SOFT_CLOSED"));
    let exec = close::service::period_commit(
        &fx.harness.registry,
        &fx.owner_ctx,
        "k-c2",
        run_id,
        "CLOSED",
        2,
        None,
    )
    .await
    .expect("full commit");
    let res = committed(exec, "full commit");
    assert_eq!(res["period_state"].as_str(), Some("CLOSED"));

    // A dependent source-versioned surface: a temporal manifest whose
    // window intersects the period.
    let ht = fx.harness.begin_tx(&fx.tenant).await;
    let manifest_id = Uuid::new_v4();
    ht.exec(&format!(
        "INSERT INTO temporal_snapshot_manifests \
         (manifest_id, entity_id, report_kind, spec_version, window_from, \
          accounting_cutoff, recorded_at, recorded_heads, pg_snapshot, books, \
          currencies, policy_versions, projection_versions, coverage, \
          content_digest, created_by_kind, created_by_id) \
         VALUES ('{manifest_id}', '{}', 'temporal.trial_balance', 'v1', \
          '2026-06-01', '2026-06-30', NOW(), '[]', '1:2:', \
          '[{{\"book_id\":\"{}\",\"code\":\"GL\"}}]', '[\"USD\"]', '{{}}', \
          '{{}}', '{{}}', 'deadbeef', 'USER', '{}')",
        fx.entity_id, fx.book_id, fx.owner,
    ))
    .await
    .expect("manifest seed");
    ht.commit().await.unwrap();

    // The bound approval: digest of the would-be reopen envelope with
    // approval_id = None (computed via the lane's helper so both sides
    // hash identical bytes). Period version is 3 after the two commits.
    let reason = "audit requires a corrected receipt".to_string();
    let bound = close::service::reopen_bound_digest(&fx.owner_ctx, &fx.period_id, &reason, 3);
    let exec = workflow::service::request_approval(
        &fx.harness.registry,
        &fx.owner_ctx,
        "k-appr",
        workflow::types::NewApproval {
            operation: close::types::command::PERIOD_REOPEN.into(),
            contract_version: 1,
            bound_digest: bound,
            source_kind: Some("fiscal_periods".into()),
            source_id: Some(fx.period_id.to_string()),
            source_version: Some(3),
            amount: None,
            currency: None,
            beneficiary_id: None,
            beneficiary_revision: None,
            policy_versions: serde_json::json!({}),
            approver_spec: serde_json::json!({"kind": "any_member", "sod": "none"}),
            ttl_secs: Some(3600),
            impact_preview: serde_json::json!({}),
            proposal_ref: None,
            request_nonce: 1,
            create_work_item: false,
            book_id: Some(fx.book_id),
        },
    )
    .await
    .expect("approval request executes");
    let res = committed(exec, "approval.request");
    let approval_id = Uuid::parse_str(res["approval_id"].as_str().expect("approval_id")).unwrap();

    // Reopen without approval is a wiring error — verify_binding denies.
    let err = close::service::period_reopen(
        &fx.harness.registry,
        &fx.owner_ctx,
        "k-ro-0",
        fx.period_id,
        reason.clone(),
        3,
        Uuid::new_v4(), // not a real approval
    )
    .await
    .expect_err("unbound approval rejected");
    assert_eq!(err.code(), "FORBIDDEN");

    // Decide APPROVE → then the real reopen.
    let exec = workflow::service::decide_approval(
        &fx.harness.registry,
        &fx.owner_ctx,
        "k-appr-decide",
        approval_id,
        workflow::types::ApprovalStepDecision::Approve,
        None,
    )
    .await
    .expect("approve executes");
    committed(exec, "approval.decide");

    let exec = close::service::period_reopen(
        &fx.harness.registry,
        &fx.owner_ctx,
        "k-ro",
        fx.period_id,
        reason.clone(),
        3,
        approval_id,
    )
    .await
    .expect("reopen executes");
    let res = committed(exec, "period.reopen");
    assert_eq!(res["state"].as_str(), Some("OPEN"));
    assert_eq!(res["reopen_epoch"].as_i64(), Some(1));

    // Invalidation ledger: the readiness snapshots, the manifest, the
    // period mark — all recorded as append-only facts.
    let invalidations = res["invalidations"].as_array().expect("invalidations");
    let kinds: Vec<&str> = invalidations
        .iter()
        .map(|i| i["subject_kind"].as_str().unwrap())
        .collect();
    assert!(
        kinds.contains(&"READINESS_SNAPSHOT"),
        "readiness snapshots invalidated: {kinds:?}"
    );
    assert!(
        kinds.contains(&"REPORT_SNAPSHOT"),
        "temporal manifest invalidated: {kinds:?}"
    );
    assert!(kinds.contains(&"PERIOD_MARK"), "period mark: {kinds:?}");
    let report_subjects: Vec<&str> = invalidations
        .iter()
        .filter(|i| i["subject_kind"] == "REPORT_SNAPSHOT")
        .map(|i| i["subject_id"].as_str().unwrap())
        .collect();
    assert!(report_subjects.contains(&manifest_id.to_string().as_str()));

    // Historical evidence is NEVER mutated — the run row carries the
    // REOPENED stamp while the commit's snapshot rows remain.
    let view = run_get(&fx, run_id).await;
    assert_eq!(view["run"]["status"].as_str(), Some("REOPENED"));
    assert!(view["run"]["commit_snapshot_id"].is_string());
    assert!(
        view["snapshots"].as_array().unwrap().len() >= 3,
        "eval + 2 commit snapshots persist as evidence"
    );

    // Period status: reopened, epoch 1, invalidations listed.
    let status = close::service::period_status(&fx.harness.registry, &fx.owner_ctx, fx.period_id)
        .await
        .expect("period status")
        .expect("exists");
    assert_eq!(status["state"].as_str(), Some("OPEN"));
    assert_eq!(status["close_epoch"].as_i64(), Some(1));
    assert_eq!(status["reopen_epoch"].as_i64(), Some(1));

    // The reopened period accepts a new posting per the lock protocol.
    let _ = committed(
        post(&fx, standard_input(&fx, "k-after-reopen"))
            .await
            .expect("post after reopen"),
        "post after reopen",
    );
    assert_eq!(count_rows(&fx, "book_journals", "").await, 1);

    // The approval is consumed — a second reopen with it is stale.
    let ht = fx.harness.begin_tx(&fx.tenant).await;
    context::transition_period(
        &ht.tx,
        fx.period_id,
        context::PeriodState::SoftClosed,
        None,
        4,
    )
    .await
    .expect("soft close again");
    context::transition_period(
        &ht.tx,
        fx.period_id,
        context::PeriodState::Closed,
        Some(Uuid::new_v4()),
        5,
    )
    .await
    .expect("close again");
    ht.commit().await.unwrap();
    let err = close::service::period_reopen(
        &fx.harness.registry,
        &fx.owner_ctx,
        "k-ro2",
        fx.period_id,
        reason,
        6,
        approval_id,
    )
    .await
    .expect_err("consumed approval cannot reopen twice");
    assert_eq!(err.code(), "FORBIDDEN");
}

/// LOCKED periods never reopen — the kernel's own guard is the final
/// word.
#[tokio::test]
async fn locked_period_never_reopens() {
    if skip() {
        return;
    }
    let harness = FinanceHarness::boot("e07-locked").await.expect("docker");
    let fx = fixture(&harness, "e07-locked").await;

    let ht = fx.harness.begin_tx(&fx.tenant).await;
    context::transition_period(
        &ht.tx,
        fx.period_id,
        context::PeriodState::SoftClosed,
        None,
        1,
    )
    .await
    .unwrap();
    context::transition_period(
        &ht.tx,
        fx.period_id,
        context::PeriodState::Closed,
        Some(Uuid::new_v4()),
        2,
    )
    .await
    .unwrap();
    context::transition_period(
        &ht.tx,
        fx.period_id,
        context::PeriodState::Locked,
        Some(Uuid::new_v4()),
        3,
    )
    .await
    .unwrap();
    ht.commit().await.unwrap();

    let reason = "nope".to_string();
    let bound = close::service::reopen_bound_digest(&fx.owner_ctx, &fx.period_id, &reason, 4);
    let exec = workflow::service::request_approval(
        &fx.harness.registry,
        &fx.owner_ctx,
        "k-appr",
        workflow::types::NewApproval {
            operation: close::types::command::PERIOD_REOPEN.into(),
            contract_version: 1,
            bound_digest: bound,
            source_kind: Some("fiscal_periods".into()),
            source_id: Some(fx.period_id.to_string()),
            source_version: Some(4),
            amount: None,
            currency: None,
            beneficiary_id: None,
            beneficiary_revision: None,
            policy_versions: serde_json::json!({}),
            approver_spec: serde_json::json!({"kind": "any_member", "sod": "none"}),
            ttl_secs: Some(3600),
            impact_preview: serde_json::json!({}),
            proposal_ref: None,
            request_nonce: 1,
            create_work_item: false,
            book_id: Some(fx.book_id),
        },
    )
    .await
    .expect("approval request");
    let res = committed(exec, "approval.request");
    let approval_id = Uuid::parse_str(res["approval_id"].as_str().unwrap()).unwrap();
    let exec = workflow::service::decide_approval(
        &fx.harness.registry,
        &fx.owner_ctx,
        "k-appr-decide",
        approval_id,
        workflow::types::ApprovalStepDecision::Approve,
        None,
    )
    .await
    .expect("decide");
    committed(exec, "approval.decide");

    let err = close::service::period_reopen(
        &fx.harness.registry,
        &fx.owner_ctx,
        "k-ro",
        fx.period_id,
        reason,
        4,
        approval_id,
    )
    .await
    .expect_err("LOCKED never reopens");
    // The kernel codes a locked-period reopen as PERIOD_CLOSED (the
    // ContextError vocab folds LOCKED into the closed-family).
    assert_eq!(err.code(), "PERIOD_CLOSED");
}

// ---------------------------------------------------------------------------
// gate mechanics
// ---------------------------------------------------------------------------

/// The deny path persists the commit-gate snapshot — the failed close
/// leaves durable evidence of what was blocked, in the same UoW as the
/// recorded DENIED receipt.
#[tokio::test]
async fn denied_commit_persists_its_gate_snapshot() {
    if skip() {
        return;
    }
    let harness = FinanceHarness::boot("e07-denysnap").await.expect("docker");
    let fx = fixture(&harness, "e07-denysnap").await;

    let def = create_definition(&fx, "k-def", definition_spec("DENY-SNAP")).await;
    let run = open_run(&fx, "k-run", def_id(&def)).await;
    let run_id = run_id_of(&run);
    seed_required_work_item(&fx, "blocker").await;

    let exec = close::service::period_commit(
        &fx.harness.registry,
        &fx.owner_ctx,
        "k-c",
        run_id,
        "SOFT_CLOSED",
        1,
        None,
    )
    .await
    .expect("commit executes");
    let res = denied(exec, "FORBIDDEN");
    let snap_id = res["snapshot_id"].as_str().expect("denial snapshot");
    let stored = count_rows(
        &fx,
        "close_readiness_snapshots",
        &format!("WHERE snapshot_id = '{snap_id}' AND for_commit = true"),
    )
    .await;
    assert_eq!(stored, 1, "the denied gate's snapshot is durable");
    let results = count_rows(
        &fx,
        "close_readiness_results",
        &format!("WHERE snapshot_id = '{snap_id}'"),
    )
    .await;
    assert_eq!(results, 1, "the live FAIL result is stored");
}

/// The close module's DDL applies idempotently and its append-only
/// guards fire: mutating a stored readiness result raises.
#[tokio::test]
async fn ddl_is_idempotent_and_append_only_guards_fire() {
    if skip() {
        return;
    }
    let harness = FinanceHarness::boot("e07-ddl").await.expect("docker");
    let fx = fixture(&harness, "e07-ddl").await;

    // Idempotent re-application.
    let ht = fx.harness.begin_tx(&fx.tenant).await;
    ht.exec(close::ddl::TENANT_DDL)
        .await
        .expect("close ddl reapplies");
    ht.commit().await.unwrap();

    let def = create_definition(&fx, "k-def", definition_spec("GUARD")).await;
    let run = open_run(&fx, "k-run", def_id(&def)).await;
    let run_id = run_id_of(&run);
    let res = evaluate(&fx, "k-eval", run_id, 1).await;
    let snapshot_id = res["snapshot_id"].as_str().unwrap();

    // UPDATE/DELETE on append-only surfaces raise inside SQL.
    let ht = fx.harness.begin_tx(&fx.tenant).await;
    let err = ht
        .tx
        .execute_unprepared(&format!(
            "UPDATE {} SET verdict = 'PASS' WHERE snapshot_id = '{snapshot_id}'",
            fx.tenant.table("close_readiness_results")
        ))
        .await
        .expect_err("append-only update blocked");
    assert!(
        err.to_string().contains("append-only"),
        "guard message: {err}"
    );
    ht.rollback().await.unwrap();

    let ht = fx.harness.begin_tx(&fx.tenant).await;
    let err = ht
        .tx
        .execute_unprepared(&format!(
            "DELETE FROM {} WHERE snapshot_id = '{snapshot_id}'",
            fx.tenant.table("close_readiness_results")
        ))
        .await
        .expect_err("append-only delete blocked");
    assert!(
        err.to_string().contains("append-only"),
        "guard message: {err}"
    );
    ht.rollback().await.unwrap();
}
