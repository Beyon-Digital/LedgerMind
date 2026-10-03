//! E05 real-Postgres proofs for the intercompany lane (handoff §14.5
//! normative, §25 acceptance; ADR-07: data-plane transactions never span
//! entity databases).
//!
//! The saga is explicit: `PREPARED → SIDE_A_COMMITTED → SIDE_B_COMMITTED →
//! RECONCILED` plus `PENDING_ACCEPTANCE`, `COMPENSATION_REQUIRED`,
//! `COMPENSATED`, `REJECTED`, `FAILED` — driven across TWO real databases
//! (a pool tenant for the origin entity and an ENTERPRISE_SILO tenant on
//! its own database for the counterpart) by the P08 outbox/inbox
//! substrate. No fake distributed atomic transaction: each side commits
//! inside its own tenant transaction, the durable events carry the intent,
//! and inbox dedupe makes every re-drive a no-op.
//!
//! Proven here:
//! - the full saga lands both sides' journals (due-from on the origin,
//!   due-to on the counterpart) and ends `RECONCILED` on both planes;
//! - a one-side commit is *visibly* partial — never mistaken for complete;
//! - replays (command replay, outbox re-delivery, inbox re-processing)
//!   never duplicate due-to/due-from effects;
//! - sender context never commits the receiver side — counterpart
//!   acceptance is a scoped, approved command on the receiving entity;
//! - counterpart rejection and crash-between-sides produce
//!   `COMPENSATION_REQUIRED` resolved by a second authorized actor posting
//!   a NEW accounting effect (mirror journal) — never a deletion;
//! - a non-functional counterpart books through E01's bound rate store
//!   (`RATE_REQUIRED` when no stored rate exists).
//!
//! `#[path]`-include of the module's own `mod.rs` — identical bytes to
//! the post-wiring build. The tenant DDL applied is the byte-identical
//! `intercompany::ddl::TENANT_DDL` proposed for the tenant_template
//! migration.

mod common;
mod finance_harness;

// ---- crate-path shims for the #[path]-included module ---------------------
mod auth {
    pub use core_lib::auth::*;
}
mod db {
    pub use core_lib::db::*;
}
mod errors {
    pub use core_lib::errors::*;
}
mod render {
    pub use core_lib::render::*;
}
#[allow(unused_imports)]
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
    pub mod posting {
        pub use core_lib::finance::posting::*;
    }
    pub mod workflow {
        pub use core_lib::finance::workflow::*;
    }
    pub mod jobs {
        pub use core_lib::finance::jobs::*;
    }
    pub mod evidence {
        pub use core_lib::finance::evidence::*;
    }
    pub mod commercial {
        pub mod master_data {
            pub use core_lib::finance::commercial::master_data::*;
        }
        pub mod documents {
            pub use core_lib::finance::commercial::documents::*;
        }
    }
    pub mod receivables {
        pub use core_lib::finance::receivables::*;
    }
    pub mod payables {
        pub use core_lib::finance::payables::*;
    }
    pub mod settlements {
        pub use core_lib::finance::settlements::*;
    }
    pub mod fx {
        pub use core_lib::finance::fx::*;
    }
    /// The included intercompany tree sees itself through
    /// `crate::finance::intercompany::*` — map that to the `#[path]`-
    /// included module below, like the post-wiring crate.
    pub mod intercompany {
        #[allow(unused_imports)]
        pub use crate::intercompany::*;
    }
}

#[allow(dead_code)]
#[path = "../../src/finance/intercompany/mod.rs"]
pub mod intercompany;

use std::str::FromStr;
use std::sync::Arc;

use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DatabaseConnection, Statement};
use uuid::Uuid;

use core_lib::finance::authorization::{self, ResolvedExecutionContext};
use core_lib::finance::commands::uow::Execution;
use core_lib::finance::context;
use core_lib::finance::context::AccountingDate;
use core_lib::finance::jobs;
use core_lib::finance::jobs::types::ClaimSpec;
use core_lib::finance::jobs::worker::OutboxAdapter;
use core_lib::finance::jobs::{outbox, worker};
use core_lib::finance::workflow::types::ApprovalStepDecision;
use core_lib::finance::workflow::{self};
use core_lib::finance::{fx, identity};
use core_lib::workspaces::OWNER_SCOPES;
use finance_harness::fixtures::{FinanceHarness, TenantFixture};

use intercompany::service;
use intercompany::transport::{IcInbox, IcTransport};
use intercompany::types::*;

fn skip() -> bool {
    std::env::var("SKIP_DOCKER_TESTS").is_ok()
}

const POST_DATE: &str = "2026-06-15";
const BANK: &str = "1000";
const IC_RECV: &str = "1501"; // Intercompany due-from (asset)
const IC_PAY: &str = "2500"; // Intercompany due-to (liability)
const REVENUE: &str = "4000";
const EXPENSE: &str = "5000";
const SUSPENSE: &str = "2999";

fn d(raw: &str) -> Decimal {
    Decimal::from_str(raw).unwrap()
}

fn date(raw: &str) -> AccountingDate {
    AccountingDate::parse(raw).unwrap()
}

// ---------------------------------------------------------------------------
// fixture — one origin entity on the shared pool + one counterpart entity on
// a dedicated silo database, unified under one organization so the
// intra-group invariant holds on the catalog side.
// ---------------------------------------------------------------------------

#[allow(dead_code)]
struct Pair {
    harness: FinanceHarness,
    tenant_a: TenantFixture,
    tenant_b: TenantFixture,
    entity_a: Uuid,
    entity_b: Uuid,
    book_a: Uuid,
    book_b: Uuid,
    org_id: Uuid,
    owner_a: Uuid,
    adjuster_a: Uuid,
    owner_b: Uuid,
    approver_b: Uuid,
    auditor_b: Uuid,
    ctx_a: ResolvedExecutionContext,
    ctx_a_adjuster: ResolvedExecutionContext,
    ctx_b: ResolvedExecutionContext,
    ctx_b_approver: ResolvedExecutionContext,
    ctx_b_auditor: ResolvedExecutionContext,
}

/// Apply the full finance DDL chain + seeds on one fixture's tx and commit.
/// `functional` is the entity functional currency (workspace seed for pool
/// tenants happens before map; silo profiles take it explicitly).
async fn provision_side(
    h: &FinanceHarness,
    t: &TenantFixture,
    entity_id: Uuid,
    functional: &str,
) -> Uuid {
    let ht = h.begin_tx(t).await;
    // The identity profile for pool tenants is seeded by map_existing_tenant;
    // on a silo the module DDL lands directly and the profile is created
    // explicitly (map_existing_tenant's profile seed is pool-side only).
    if t.kind == finance_harness::fixtures::TenantKind::Silo {
        ht.exec(core_lib::finance::identity::ddl::TENANT_DDL)
            .await
            .expect("identity ddl on silo");
        context::create_entity_profile(
            &ht.tx,
            &context::NewEntityProfile {
                entity_id,
                display_name: "Counterpart".into(),
                legal_name: "Counterpart".into(),
                functional_currency: Some(context::CurrencyCode::parse(functional).unwrap()),
                accounting_timezone: None,
                profile_kind: None,
                profile_version: None,
                country_pack_version: None,
                migration_state: None,
            },
        )
        .await
        .expect("silo entity profile");
    }
    let book = context::provision_primary_book(&ht.tx, entity_id, "GL", "General ledger")
        .await
        .expect("primary book");
    ht.exec(core_lib::finance::commands::ddl::TENANT_DDL)
        .await
        .expect("commands ddl");
    ht.exec(jobs::ddl::JOBS_TENANT_DDL).await.expect("jobs ddl");
    ht.exec(core_lib::finance::evidence::ddl::TENANT_DDL)
        .await
        .expect("evidence ddl");
    ht.exec(core_lib::finance::workflow::ddl::WORKFLOW_TENANT_DDL)
        .await
        .expect("workflow ddl");
    ht.exec(core_lib::finance::commercial::master_data::TENANT_DDL)
        .await
        .expect("master_data ddl");
    ht.exec(core_lib::finance::posting::ddl::TENANT_DDL)
        .await
        .expect("posting ddl");
    ht.exec(core_lib::finance::commercial::documents::ddl::TENANT_DDL)
        .await
        .expect("documents ddl");
    ht.exec(core_lib::finance::receivables::ddl::TENANT_DDL)
        .await
        .expect("receivables ddl");
    ht.exec(core_lib::finance::payables::ddl::TENANT_DDL)
        .await
        .expect("payables ddl");
    ht.exec(core_lib::finance::settlements::ddl::TENANT_DDL)
        .await
        .expect("settlements ddl");
    ht.exec(fx::ddl::TENANT_DDL).await.expect("fx ddl");
    // The E05 bytes-under-test — same file as the proposed migration.
    ht.exec(intercompany::ddl::TENANT_DDL)
        .await
        .expect("intercompany ddl");

    let year = context::create_fiscal_year(
        &ht.tx,
        &context::NewFiscalYear {
            book_id: book.id,
            code: "FY26".into(),
            start_date: date("2026-01-01"),
            end_date: date("2027-01-01"),
        },
    )
    .await
    .expect("fiscal year");
    for (seq, name, start, end) in [
        (6, "2026-06", "2026-06-01", "2026-07-01"),
        (7, "2026-07", "2026-07-01", "2026-08-01"),
    ] {
        context::create_fiscal_period(
            &ht.tx,
            &context::NewFiscalPeriod {
                fiscal_year_id: year.id,
                book_id: book.id,
                seq,
                name: name.into(),
                start_date: date(start),
                end_date: date(end),
            },
        )
        .await
        .expect("fiscal period");
    }

    ht.exec(&format!(
        "INSERT INTO chart_of_accounts \
         (account_number, account_name, account_type, current_balance, is_active) \
         VALUES \
         ('{BANK}','Operating bank','ASSET',0,true), \
         ('{IC_RECV}','Due from intercompany','ASSET',0,true), \
         ('{IC_PAY}','Due to intercompany','LIABILITY',0,true), \
         ('{REVENUE}','Revenue','REVENUE',0,true), \
         ('{EXPENSE}','Expense','EXPENSE',0,true), \
         ('{SUSPENSE}','Suspense clearing','LIABILITY',0,true)"
    ))
    .await
    .expect("chart seed");
    ht.commit().await.expect("provision commit");

    // Role mappings (separate connection — the widened CHECK must include
    // the two intercompany roles).
    let conn = conn_for(h, t).await;
    for (role, account_number) in [
        ("REVENUE_DEFAULT", REVENUE),
        ("EXPENSE_DEFAULT", EXPENSE),
        ("SUSPENSE", SUSPENSE),
        ("INTERCOMPANY_DUE_FROM", IC_RECV),
        ("INTERCOMPANY_DUE_TO", IC_PAY),
    ] {
        conn.execute_unprepared(&format!(
            "INSERT INTO {} (account_role_mapping_id, entity_id, book_id, account_role, \
             account_id) \
             SELECT '{}', '{}', '{}', '{role}', id FROM {} \
             WHERE account_number = '{account_number}'",
            t.table("account_role_mappings"),
            Uuid::new_v4(),
            entity_id,
            book.id,
            t.table("chart_of_accounts"),
        ))
        .await
        .expect("role mapping");
    }
    book.id
}

async fn conn_for(h: &FinanceHarness, t: &TenantFixture) -> DatabaseConnection {
    match t.kind {
        finance_harness::fixtures::TenantKind::Pool => h.pool_conn().await,
        finance_harness::fixtures::TenantKind::Silo => h
            .registry
            .silo(t.dsn.as_deref().expect("silo dsn"))
            .await
            .expect("silo conn"),
    }
}

async fn catalog_insert_user(h: &FinanceHarness, user: Uuid) {
    h.registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.users (id,email,password_hash,first_name,last_name) \
             VALUES ('{user}','{user}@ic.test','!external-auth','','') \
             ON CONFLICT (id) DO NOTHING"
        ))
        .await
        .expect("catalog user");
}

fn scopes_sql(scopes: &[&str]) -> String {
    scopes
        .iter()
        .map(|s| format!("'{s}'"))
        .collect::<Vec<_>>()
        .join(",")
}

async fn catalog_assign(h: &FinanceHarness, user: Uuid, tenant_id: Uuid, role: &str) {
    h.registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.tenant_assignments \
             (user_id,tenant_id,assigned_role,granted_scopes) \
             VALUES ('{user}','{tenant_id}','{role}',\
             ARRAY[{}]::text[])",
            scopes_sql(OWNER_SCOPES)
        ))
        .await
        .expect("catalog assign");
}

/// Two authorized entities, one organization, two databases.
/// `b_functional` is the counterpart's functional currency.
async fn fixture(label: &str, b_functional: &str) -> Option<Pair> {
    let harness = FinanceHarness::boot(label).await?;
    let tenant_a = harness.pool_tenant("ic-a").await;
    let tenant_b = harness.silo_tenant("ic-b").await;

    harness
        .registry
        .catalog
        .execute_unprepared(authorization::ddl::CATALOG_DDL)
        .await
        .expect("P05 catalog ddl");

    harness
        .pool_conn()
        .await
        .execute_unprepared(&format!(
            "INSERT INTO {} (base_currency,country,fiscal_year_start_month,business_type) \
             VALUES ('USD','US',1,'service')",
            tenant_a.table("workspace_preferences")
        ))
        .await
        .expect("workspace preferences seed");

    let owner_a = Uuid::new_v4();
    let adjuster_a = Uuid::new_v4();
    let owner_b = Uuid::new_v4();
    let approver_b = Uuid::new_v4();
    let auditor_b = Uuid::new_v4();
    for u in [owner_a, adjuster_a, owner_b, approver_b, auditor_b] {
        catalog_insert_user(&harness, u).await;
    }
    catalog_assign(&harness, owner_a, tenant_a.tenant_id, "COMPANY_OWNER").await;
    catalog_assign(&harness, adjuster_a, tenant_a.tenant_id, "FINANCE_MANAGER").await;
    catalog_assign(&harness, owner_b, tenant_b.tenant_id, "COMPANY_OWNER").await;
    catalog_assign(&harness, approver_b, tenant_b.tenant_id, "FINANCE_MANAGER").await;
    // The counterpart's auditor reads but cannot post — the impersonation
    // test's negative control.
    catalog_assign(&harness, auditor_b, tenant_b.tenant_id, "EXTERNAL_AUDITOR").await;

    let mapped_a = identity::map_existing_tenant(&harness.registry, tenant_a.tenant_id)
        .await
        .expect("map tenant a");
    let mapped_b = identity::map_existing_tenant(&harness.registry, tenant_b.tenant_id)
        .await
        .expect("map tenant b");

    // Intra-group: unify both entities under the origin's organization
    // (map_existing_tenant derives a per-tenant org; real org moves are an
    // explicit catalog act — same here).
    let org_id = mapped_a.organization_id;
    harness
        .catalog_exec(&format!(
            "UPDATE global_catalog.legal_entity_directory SET organization_id='{org_id}' \
             WHERE entity_id='{}'",
            mapped_b.entity_id
        ))
        .await;
    // map_existing_tenant maps pool-side only — activate the silo entity's
    // directory row explicitly (its profile is created inside provision_side).
    harness
        .catalog_exec(&format!(
            "UPDATE global_catalog.legal_entity_directory SET status='ACTIVE' \
             WHERE entity_id='{}'",
            mapped_b.entity_id
        ))
        .await;

    let book_a = provision_side(&harness, &tenant_a, mapped_a.entity_id, "USD").await;
    let book_b = provision_side(&harness, &tenant_b, mapped_b.entity_id, b_functional).await;

    let ctx_a = resolve(&harness, &tenant_a, owner_a, mapped_a.entity_id, book_a).await;
    let ctx_a_adjuster = resolve(&harness, &tenant_a, adjuster_a, mapped_a.entity_id, book_a).await;
    let ctx_b = resolve(&harness, &tenant_b, owner_b, mapped_b.entity_id, book_b).await;
    let ctx_b_approver = resolve(&harness, &tenant_b, approver_b, mapped_b.entity_id, book_b).await;
    let ctx_b_auditor = resolve(&harness, &tenant_b, auditor_b, mapped_b.entity_id, book_b).await;

    Some(Pair {
        harness,
        tenant_a,
        tenant_b,
        entity_a: mapped_a.entity_id,
        entity_b: mapped_b.entity_id,
        book_a,
        book_b,
        org_id,
        owner_a,
        adjuster_a,
        owner_b,
        approver_b,
        auditor_b,
        ctx_a,
        ctx_a_adjuster,
        ctx_b,
        ctx_b_approver,
        ctx_b_auditor,
    })
}

async fn resolve(
    h: &FinanceHarness,
    t: &TenantFixture,
    user: Uuid,
    entity: Uuid,
    book: Uuid,
) -> ResolvedExecutionContext {
    authorization::resolve_rest(
        &h.registry,
        &t.ctx(&user.to_string()),
        &authorization::RequestSelection {
            entity_id: Some(entity),
            book_id: Some(book),
            correlation_id: None,
            causation_id: None,
        },
    )
    .await
    .expect("resolve ctx")
}

// ---------------------------------------------------------------------------
// helpers — the durable transport between the two planes + reads
// ---------------------------------------------------------------------------

fn spec() -> PrepareSpec {
    PrepareSpec {
        correlation_id: "ic-2026-0001".into(),
        counterpart_entity_id: Uuid::nil(), // set by caller
        transaction_currency: "USD".into(),
        transaction_amount: d("100.0000"),
        accounting_date: date(POST_DATE),
        side_a: SideTreatment {
            debit_role: role::DUE_FROM.to_string(),
            credit_role: "REVENUE_DEFAULT".to_string(),
            rate_version_id: None,
        },
        side_b: SideTreatment {
            debit_role: "EXPENSE_DEFAULT".to_string(),
            credit_role: role::DUE_TO.to_string(),
            rate_version_id: None,
        },
    }
}

fn claim(worker_name: &str) -> ClaimSpec {
    ClaimSpec {
        worker: worker_name.to_string(),
        limit: 10,
        lease_ms: 60_000,
        max_inflight: 8,
    }
}

/// Drive one outbox row on `from`'s channel `intercompany` into the
/// counterpart's inbox — the real adapter + real routing.
async fn ship(pair: &Pair, ctx: &ResolvedExecutionContext) {
    let transport = IcTransport::new(pair.harness.registry.clone());
    let report = worker::drain_outbox_once(
        &pair.harness.registry,
        ctx,
        &transport,
        CHANNEL,
        &claim("ic-ship"),
    )
    .await
    .expect("drain outbox");
    assert!(report.claimed > 0, "expected an intercompany delivery");
}

/// Process every pending counterpart message on `side`'s inbox.
async fn receive(
    pair: &Pair,
    side_ctx: &ResolvedExecutionContext,
    handler_ctx: &ResolvedExecutionContext,
) {
    let handler = IcInbox::new(pair.harness.registry.clone(), handler_ctx.clone());
    let handler: Arc<dyn worker::InboxHandler> = Arc::new(handler);
    let report = worker::process_inbox_once(
        &pair.harness.registry,
        side_ctx,
        &handler,
        &claim("ic-recv"),
    )
    .await
    .expect("process inbox");
    assert!(report.claimed > 0, "expected an intercompany message");
}

async fn state_of(pair: &Pair, t: &TenantFixture, correlation: &str) -> Option<(String, String)> {
    let conn = conn_for(&pair.harness, t).await;
    conn.query_one(Statement::from_string(
        sea_orm::DbBackend::Postgres,
        format!(
            "SELECT state, operation_id::text AS op FROM {} \
             WHERE correlation_id = '{correlation}'",
            t.table("ic_operations")
        ),
    ))
    .await
    .expect("ic row")
    .map(|r| {
        (
            r.try_get::<String>("", "state").unwrap(),
            r.try_get::<String>("", "op").unwrap(),
        )
    })
}

async fn count_where(pair: &Pair, t: &TenantFixture, table: &str, clause: &str) -> i64 {
    let conn = conn_for(&pair.harness, t).await;
    conn.query_one(Statement::from_string(
        sea_orm::DbBackend::Postgres,
        format!(
            "SELECT COUNT(*)::bigint AS n FROM {} {clause}",
            t.table(table)
        ),
    ))
    .await
    .expect("count")
    .and_then(|r| r.try_get::<i64>("", "n").ok())
    .unwrap()
}

async fn journal_lines(
    pair: &Pair,
    t: &TenantFixture,
    journal_id: Uuid,
) -> Vec<(String, String, String)> {
    let conn = conn_for(&pair.harness, t).await;
    conn.query_all(Statement::from_string(
        sea_orm::DbBackend::Postgres,
        format!(
            "SELECT account_number, debit_amount::text AS dr, credit_amount::text AS cr \
             FROM {} WHERE journal_id = '{journal_id}'::uuid ORDER BY ordinal",
            t.table("book_journal_lines")
        ),
    ))
    .await
    .expect("journal lines")
    .iter()
    .map(|r| {
        (
            r.try_get::<String>("", "account_number").unwrap(),
            r.try_get::<String>("", "dr").unwrap(),
            r.try_get::<String>("", "cr").unwrap(),
        )
    })
    .collect()
}

async fn operation(
    pair: &Pair,
    ctx: &ResolvedExecutionContext,
    correlation: &str,
) -> OperationView {
    service::get_operation(&pair.harness.registry, ctx, correlation)
        .await
        .expect("operation read")
        .expect("row exists")
}

// ---------------------------------------------------------------------------
// 1. The full saga across two real databases.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn full_saga_reaches_reconciled_across_two_databases() {
    if skip() {
        return;
    }
    let Some(pair) = fixture("ic-full", "USD").await else {
        return;
    };

    // PREPARED — the origin records the two-sided authorized intent.
    let mut spec = spec();
    spec.counterpart_entity_id = pair.entity_b;
    let out = service::prepare_operation(&pair.harness.registry, &pair.ctx_a, "k-prep", &spec)
        .await
        .expect("prepare");
    let Execution::Committed { receipt, .. } = out else {
        panic!("prepare commits")
    };
    assert_eq!(receipt.state.as_str(), "SUCCEEDED");
    let (state, op_a) = state_of(&pair, &pair.tenant_a, &spec.correlation_id)
        .await
        .expect("a row");
    assert_eq!(state, "PREPARED");
    assert!(state_of(&pair, &pair.tenant_b, &spec.correlation_id)
        .await
        .is_none());

    // SIDE_A_COMMITTED — the origin posts its own side inside its own
    // database transaction; the counterpart intent rides the outbox row
    // committed in the SAME transaction (never a distributed commit).
    let out = service::commit_side_a(
        &pair.harness.registry,
        &pair.ctx_a,
        "k-commit-a",
        &spec.correlation_id,
    )
    .await
    .expect("commit a");
    let Execution::Committed { .. } = out else {
        panic!("commit a commits")
    };
    let (state, _) = state_of(&pair, &pair.tenant_a, &spec.correlation_id)
        .await
        .unwrap();
    assert_eq!(state, "SIDE_A_COMMITTED");
    // Partial visibility — one committed side never reads as complete.
    let view = operation(&pair, &pair.ctx_a, &spec.correlation_id).await;
    assert!(view.partial, "half-committed group is visibly partial");
    assert!(!view.counterpart_committed);

    // Transport hop 1 — A's outbox delivery writes B's inbox on ANOTHER
    // database (silo DSN routing).
    ship(&pair, &pair.ctx_a).await;
    receive(&pair, &pair.ctx_b, &pair.ctx_b).await;
    let (state, op_b) = state_of(&pair, &pair.tenant_b, &spec.correlation_id)
        .await
        .expect("counterpart row");
    assert_eq!(state, "PENDING_ACCEPTANCE");

    // The scoped counterpart acceptance approval exists on B's plane, with
    // an approver WorkItem — delegation is recorded, never implicit.
    let conn_b = conn_for(&pair.harness, &pair.tenant_b).await;
    let approval_id: Uuid = conn_b
        .query_one(Statement::from_string(
            sea_orm::DbBackend::Postgres,
            format!(
                "SELECT approval_id::text AS v FROM {} WHERE operation_id = '{op_b}'::uuid",
                pair.tenant_b.table("ic_operations")
            ),
        ))
        .await
        .expect("approval read")
        .and_then(|r| r.try_get::<Option<String>>("", "v").ok().flatten())
        .and_then(|s| Uuid::parse_str(&s).ok())
        .expect("approval id on counterpart row");
    assert_eq!(
        count_where(
            &pair,
            &pair.tenant_b,
            "approvals",
            &format!("WHERE approval_id = '{approval_id}'::uuid AND state = 'REQUESTED'"),
        )
        .await,
        1
    );
    assert_eq!(
        count_where(
            &pair,
            &pair.tenant_b,
            "work_items",
            "WHERE source_kind = 'approvals' AND status = 'OPEN'",
        )
        .await,
        1
    );

    // The counterpart's OWN authorized approver decides on B's plane.
    let out = workflow::service::decide_approval(
        &pair.harness.registry,
        &pair.ctx_b_approver,
        "k-decide",
        approval_id,
        ApprovalStepDecision::Approve,
        None,
    )
    .await
    .expect("decide");
    let Execution::Committed { receipt, .. } = out else {
        panic!("decide commits")
    };
    assert_eq!(receipt.state.as_str(), "SUCCEEDED");

    // SIDE_B_COMMITTED — the accepted command posts B's side and consumes
    // the bound approval (single-use).
    let intent_digest = service::intent_digest_of(&pair.entity_a, &spec);
    let out = service::accept_counterpart(
        &pair.harness.registry,
        &pair.ctx_b,
        "k-accept",
        &spec.correlation_id,
        &intent_digest,
        approval_id,
    )
    .await
    .expect("accept");
    let Execution::Committed { .. } = out else {
        panic!("accept commits")
    };
    let (state, _) = state_of(&pair, &pair.tenant_b, &spec.correlation_id)
        .await
        .unwrap();
    assert_eq!(state, "SIDE_B_COMMITTED");

    // Both journals exist — due-from on A, due-to on B.
    let journal_a: Uuid = journal_of(&pair, &pair.tenant_a, &op_a).await;
    let journal_b: Uuid = journal_of(&pair, &pair.tenant_b, &op_b).await;
    let lines_a = journal_lines(&pair, &pair.tenant_a, journal_a).await;
    let lines_b = journal_lines(&pair, &pair.tenant_b, journal_b).await;
    assert_eq!(lines_a.len(), 2);
    assert_eq!(lines_b.len(), 2);
    assert_eq!(
        lines_a[0],
        (IC_RECV.to_string(), "100.0000".into(), "0.0000".into())
    );
    assert_eq!(
        lines_a[1],
        (REVENUE.to_string(), "0.0000".into(), "100.0000".into())
    );
    assert_eq!(
        lines_b[0],
        (EXPENSE.to_string(), "100.0000".into(), "0.0000".into())
    );
    assert_eq!(
        lines_b[1],
        (IC_PAY.to_string(), "0.0000".into(), "100.0000".into())
    );

    // Transport hop 2 — B's commit ack lands in A's inbox; the group on A
    // advances to SIDE_B_COMMITTED and a reconcile WorkItem appears.
    ship(&pair, &pair.ctx_b).await;
    receive(&pair, &pair.ctx_a, &pair.ctx_a).await;
    let (state, _) = state_of(&pair, &pair.tenant_a, &spec.correlation_id)
        .await
        .unwrap();
    assert_eq!(state, "SIDE_B_COMMITTED");
    let view = operation(&pair, &pair.ctx_a, &spec.correlation_id).await;
    assert!(view.counterpart_committed);
    assert!(view.partial, "committed counterpart still awaits reconcile");

    // RECONCILED — the durable, authorized reconcile step confirms both
    // sides and broadcasts the reconciled fact back to B.
    let out = service::reconcile_operation(
        &pair.harness.registry,
        &pair.ctx_a_adjuster,
        "k-reconcile",
        &spec.correlation_id,
    )
    .await
    .expect("reconcile");
    let Execution::Committed { .. } = out else {
        panic!("reconcile commits")
    };
    let view = operation(&pair, &pair.ctx_a, &spec.correlation_id).await;
    assert_eq!(view.row.state, SagaState::Reconciled);
    assert!(!view.partial);

    // Transport hop 3 — B learns the group reconciled.
    ship(&pair, &pair.ctx_a).await;
    receive(&pair, &pair.ctx_b, &pair.ctx_b).await;
    let (state, _) = state_of(&pair, &pair.tenant_b, &spec.correlation_id)
        .await
        .unwrap();
    assert_eq!(state, "RECONCILED");
}

async fn journal_of(pair: &Pair, t: &TenantFixture, operation_id: &str) -> Uuid {
    let conn = conn_for(&pair.harness, t).await;
    conn.query_one(Statement::from_string(
        sea_orm::DbBackend::Postgres,
        format!(
            "SELECT committed_journal_id::text AS v FROM {} \
             WHERE operation_id = '{operation_id}'::uuid",
            t.table("ic_operations")
        ),
    ))
    .await
    .expect("journal ref")
    .and_then(|r| r.try_get::<Option<String>>("", "v").ok().flatten())
    .and_then(|s| Uuid::parse_str(&s).ok())
    .expect("committed journal id")
}

// ---------------------------------------------------------------------------
// 2. One-side commit is visibly partial — never mistaken for complete.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn side_commit_alone_leaves_visibly_partial_operation() {
    if skip() {
        return;
    }
    let Some(pair) = fixture("ic-partial", "USD").await else {
        return;
    };
    let mut spec = spec();
    spec.counterpart_entity_id = pair.entity_b;
    spec.correlation_id = "ic-partial-1".into();
    service::prepare_operation(&pair.harness.registry, &pair.ctx_a, "k-prep", &spec)
        .await
        .expect("prepare");
    service::commit_side_a(
        &pair.harness.registry,
        &pair.ctx_a,
        "k-commit",
        &spec.correlation_id,
    )
    .await
    .expect("commit");

    let view = operation(&pair, &pair.ctx_a, &spec.correlation_id).await;
    assert_eq!(view.row.state, SagaState::SideACommitted);
    assert!(view.partial);
    assert!(!view.counterpart_committed);
    // The pending counterpart work surfaces on A's queue — a half-committed
    // operation is an open operational fact, not a hidden one.
    assert_eq!(
        count_where(
            &pair,
            &pair.tenant_a,
            "work_items",
            "WHERE item_type = 'IC_COUNTERPART_PENDING' AND status = 'OPEN'",
        )
        .await,
        1
    );
    // Nothing exists on the counterpart plane yet.
    assert!(state_of(&pair, &pair.tenant_b, &spec.correlation_id)
        .await
        .is_none());
    // Reconcile refuses a partial group.
    let err = service::reconcile_operation(
        &pair.harness.registry,
        &pair.ctx_a_adjuster,
        "k-reconcile-early",
        &spec.correlation_id,
    )
    .await
    .expect_err("reconcile on a partial group must fail");
    assert_eq!(err.code(), "FORBIDDEN");
}

// ---------------------------------------------------------------------------
// 3. Replay never duplicates due-to/due-from.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn replay_and_redelivery_never_duplicate_due_to_due_from() {
    if skip() {
        return;
    }
    let Some(pair) = fixture("ic-replay", "USD").await else {
        return;
    };
    let mut spec = spec();
    spec.counterpart_entity_id = pair.entity_b;
    spec.correlation_id = "ic-replay-1".into();
    service::prepare_operation(&pair.harness.registry, &pair.ctx_a, "k-prep", &spec)
        .await
        .expect("prepare");
    service::commit_side_a(
        &pair.harness.registry,
        &pair.ctx_a,
        "k-commit",
        &spec.correlation_id,
    )
    .await
    .expect("commit");

    // Command replay — same key: Replay, no second journal, no second row.
    let replayed = service::commit_side_a(
        &pair.harness.registry,
        &pair.ctx_a,
        "k-commit",
        &spec.correlation_id,
    )
    .await
    .expect("commit replay");
    let Execution::Replay { receipt, .. } = replayed else {
        panic!("same key replays")
    };
    assert_eq!(receipt.state.as_str(), "SUCCEEDED");
    assert_eq!(
        count_where(&pair, &pair.tenant_a, "book_journals", "").await,
        1
    );
    assert_eq!(
        count_where(&pair, &pair.tenant_a, "ic_operations", "").await,
        1
    );

    // Transport re-drive — re-deliver the same delivery row through the
    // adapter: the counterpart inbox dedupes on its external_event_id.
    let transport = IcTransport::new(pair.harness.registry.clone());
    let deliveries = pair
        .harness
        .scoped(&pair.tenant_a, |tx| {
            Box::pin(async move {
                outbox::claim(tx, CHANNEL, &claim("ic-redrive"))
                    .await
                    .map_err(|e| {
                        core_lib::errors::PersistenceError::Storage(e.reason().to_string())
                    })
            })
        })
        .await
        .expect("claim");
    assert_eq!(deliveries.len(), 1);
    let proof1 = transport.deliver(&deliveries[0]).await.expect("deliver 1");
    assert_eq!(
        proof1.expect("proof")["duplicate"],
        serde_json::json!(false)
    );
    let proof2 = transport.deliver(&deliveries[0]).await.expect("deliver 2");
    assert_eq!(proof2.expect("proof")["duplicate"], serde_json::json!(true));
    assert_eq!(
        count_where(&pair, &pair.tenant_b, "inbox_messages", "").await,
        1
    );

    // Process the message twice over — the second pass claims nothing.
    receive(&pair, &pair.ctx_b, &pair.ctx_b).await;
    let handler = IcInbox::new(pair.harness.registry.clone(), pair.ctx_b.clone());
    let again = worker::process_inbox_once(
        &pair.harness.registry,
        &pair.ctx_b,
        &(Arc::new(handler) as Arc<dyn worker::InboxHandler>),
        &claim("ic-recv-2"),
    )
    .await
    .expect("reprocess");
    assert_eq!(again.claimed, 0);
    assert_eq!(
        count_where(&pair, &pair.tenant_b, "ic_operations", "").await,
        1
    );
    assert_eq!(count_where(&pair, &pair.tenant_b, "approvals", "").await, 1);

    // Accept path replay — the bound approval is single-use, so a repeated
    // accept under a fresh key is denied rather than double-posting.
    let approval_id: Uuid = {
        let conn = conn_for(&pair.harness, &pair.tenant_b).await;
        conn.query_one(Statement::from_string(
            sea_orm::DbBackend::Postgres,
            format!(
                "SELECT approval_id::text AS v FROM {}",
                pair.tenant_b.table("ic_operations")
            ),
        ))
        .await
        .expect("approval read")
        .and_then(|r| r.try_get::<Option<String>>("", "v").ok().flatten())
        .and_then(|s| Uuid::parse_str(&s).ok())
        .expect("approval id")
    };
    workflow::service::decide_approval(
        &pair.harness.registry,
        &pair.ctx_b_approver,
        "k-decide",
        approval_id,
        ApprovalStepDecision::Approve,
        None,
    )
    .await
    .expect("decide");
    let intent_digest = service::intent_digest_of(&pair.entity_a, &spec);
    service::accept_counterpart(
        &pair.harness.registry,
        &pair.ctx_b,
        "k-accept",
        &spec.correlation_id,
        &intent_digest,
        approval_id,
    )
    .await
    .expect("accept");
    // Same command key replays at the receipt level.
    let replayed = service::accept_counterpart(
        &pair.harness.registry,
        &pair.ctx_b,
        "k-accept",
        &spec.correlation_id,
        &intent_digest,
        approval_id,
    )
    .await
    .expect("accept replay");
    assert!(matches!(replayed, Execution::Replay { .. }));
    // A fresh key cannot reuse the consumed approval — no second due-to.
    let err = service::accept_counterpart(
        &pair.harness.registry,
        &pair.ctx_b,
        "k-accept-2",
        &spec.correlation_id,
        &intent_digest,
        approval_id,
    )
    .await
    .expect_err("consumed approval cannot bind twice");
    assert_eq!(err.code(), "APPROVAL_STALE");
    assert_eq!(
        count_where(&pair, &pair.tenant_b, "book_journals", "").await,
        1
    );
    assert_eq!(
        count_where(&pair, &pair.tenant_a, "book_journals", "").await,
        1
    );
}

// ---------------------------------------------------------------------------
// 4. Sender authorization never commits the receiver side.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn sender_context_never_commits_counterpart_side() {
    if skip() {
        return;
    }
    let Some(pair) = fixture("ic-impersonation", "USD").await else {
        return;
    };
    let mut spec = spec();
    spec.counterpart_entity_id = pair.entity_b;
    spec.correlation_id = "ic-imp-1".into();
    service::prepare_operation(&pair.harness.registry, &pair.ctx_a, "k-prep", &spec)
        .await
        .expect("prepare");
    service::commit_side_a(
        &pair.harness.registry,
        &pair.ctx_a,
        "k-commit",
        &spec.correlation_id,
    )
    .await
    .expect("commit");
    ship(&pair, &pair.ctx_a).await;
    receive(&pair, &pair.ctx_b, &pair.ctx_b).await;

    let intent_digest = service::intent_digest_of(&pair.entity_a, &spec);

    // (a) The sender's principal has NO membership on B — context
    // resolution itself fails closed.
    let denied = authorization::resolve_rest(
        &pair.harness.registry,
        &pair.tenant_b.ctx(&pair.owner_a.to_string()),
        &authorization::RequestSelection {
            entity_id: Some(pair.entity_b),
            book_id: Some(pair.book_b),
            correlation_id: None,
            causation_id: None,
        },
    )
    .await;
    assert!(denied.is_err(), "sender principal cannot resolve on B");

    // (b) A's context cannot smuggle a B-scoped command — the envelope's
    // entity binding is verified against the resolved context.
    let err = service::accept_counterpart(
        &pair.harness.registry,
        &pair.ctx_a,
        "k-accept-x",
        &spec.correlation_id,
        &intent_digest,
        Uuid::new_v4(),
    )
    .await
    .expect_err("A-context accept on B must fail");
    assert_eq!(err.code(), "FORBIDDEN");

    // (c) A B-side auditor (no journal:post) cannot accept either.
    let approval_id: Uuid = {
        let conn = conn_for(&pair.harness, &pair.tenant_b).await;
        conn.query_one(Statement::from_string(
            sea_orm::DbBackend::Postgres,
            format!(
                "SELECT approval_id::text AS v FROM {}",
                pair.tenant_b.table("ic_operations")
            ),
        ))
        .await
        .expect("read")
        .and_then(|r| r.try_get::<Option<String>>("", "v").ok().flatten())
        .and_then(|s| Uuid::parse_str(&s).ok())
        .expect("approval id")
    };
    let err = service::accept_counterpart(
        &pair.harness.registry,
        &pair.ctx_b_auditor,
        "k-accept-auditor",
        &spec.correlation_id,
        &intent_digest,
        approval_id,
    )
    .await
    .expect_err("auditor cannot accept");
    assert_eq!(err.code(), "FORBIDDEN");

    // Nothing committed on B.
    let (state, _) = state_of(&pair, &pair.tenant_b, &spec.correlation_id)
        .await
        .unwrap();
    assert_eq!(state, "PENDING_ACCEPTANCE");
    assert_eq!(
        count_where(&pair, &pair.tenant_b, "book_journals", "").await,
        0
    );
}

// ---------------------------------------------------------------------------
// 5. Counterpart rejection → COMPENSATION_REQUIRED → authorized compensation.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn counterpart_rejection_drives_compensation_required() {
    if skip() {
        return;
    }
    let Some(pair) = fixture("ic-reject", "USD").await else {
        return;
    };
    let mut spec = spec();
    spec.counterpart_entity_id = pair.entity_b;
    spec.correlation_id = "ic-reject-1".into();
    service::prepare_operation(&pair.harness.registry, &pair.ctx_a, "k-prep", &spec)
        .await
        .expect("prepare");
    service::commit_side_a(
        &pair.harness.registry,
        &pair.ctx_a,
        "k-commit",
        &spec.correlation_id,
    )
    .await
    .expect("commit");
    ship(&pair, &pair.ctx_a).await;
    receive(&pair, &pair.ctx_b, &pair.ctx_b).await;

    let approval_id: Uuid = {
        let conn = conn_for(&pair.harness, &pair.tenant_b).await;
        conn.query_one(Statement::from_string(
            sea_orm::DbBackend::Postgres,
            format!(
                "SELECT approval_id::text AS v FROM {}",
                pair.tenant_b.table("ic_operations")
            ),
        ))
        .await
        .expect("read")
        .and_then(|r| r.try_get::<Option<String>>("", "v").ok().flatten())
        .and_then(|s| Uuid::parse_str(&s).ok())
        .expect("approval id")
    };
    // The approver rejects on B's plane.
    workflow::service::decide_approval(
        &pair.harness.registry,
        &pair.ctx_b_approver,
        "k-decide",
        approval_id,
        ApprovalStepDecision::Reject,
        Some("counterparty declines the charge".into()),
    )
    .await
    .expect("reject decide");

    // Recording the rejection is itself an authorized command — it emits
    // the durable `ic.rejected` event toward A.
    let intent_digest = service::intent_digest_of(&pair.entity_a, &spec);
    let out = service::reject_counterpart(
        &pair.harness.registry,
        &pair.ctx_b,
        "k-reject",
        &spec.correlation_id,
        &intent_digest,
        approval_id,
    )
    .await
    .expect("reject command");
    let Execution::Committed { .. } = out else {
        panic!("reject commits")
    };
    let (state, _) = state_of(&pair, &pair.tenant_b, &spec.correlation_id)
        .await
        .unwrap();
    assert_eq!(state, "REJECTED");

    ship(&pair, &pair.ctx_b).await;
    receive(&pair, &pair.ctx_a, &pair.ctx_a).await;
    let (state, _) = state_of(&pair, &pair.tenant_a, &spec.correlation_id)
        .await
        .unwrap();
    assert_eq!(state, "COMPENSATION_REQUIRED");
    assert_eq!(
        count_where(
            &pair,
            &pair.tenant_a,
            "work_items",
            "WHERE item_type = 'IC_COMPENSATION_REQUIRED' AND status = 'OPEN'",
        )
        .await,
        1
    );

    // A SECOND authorized actor posts the compensating journal — a new
    // accounting effect; the committed side is never deleted.
    let out = service::compensate_operation(
        &pair.harness.registry,
        &pair.ctx_a_adjuster,
        "k-compensate",
        &spec.correlation_id,
    )
    .await
    .expect("compensate");
    let Execution::Committed { .. } = out else {
        panic!("compensate commits")
    };
    let (state, op_a) = state_of(&pair, &pair.tenant_a, &spec.correlation_id)
        .await
        .unwrap();
    assert_eq!(state, "COMPENSATED");

    // Both journals stand — the mirror is a NEW journal row.
    assert_eq!(
        count_where(&pair, &pair.tenant_a, "book_journals", "").await,
        2
    );
    let conn = conn_for(&pair.harness, &pair.tenant_a).await;
    let comp_id: Uuid = conn
        .query_one(Statement::from_string(
            sea_orm::DbBackend::Postgres,
            format!(
                "SELECT compensation_journal_id::text AS v FROM {} \
                 WHERE operation_id = '{op_a}'::uuid",
                pair.tenant_a.table("ic_operations")
            ),
        ))
        .await
        .expect("read")
        .and_then(|r| r.try_get::<Option<String>>("", "v").ok().flatten())
        .and_then(|s| Uuid::parse_str(&s).ok())
        .expect("compensation journal");
    let mirror = journal_lines(&pair, &pair.tenant_a, comp_id).await;
    assert_eq!(mirror.len(), 2);
    // Mirror: original debit becomes credit and vice-versa.
    assert_eq!(
        mirror[0],
        (IC_RECV.to_string(), "0.0000".into(), "100.0000".into())
    );
    assert_eq!(
        mirror[1],
        (REVENUE.to_string(), "100.0000".into(), "0.0000".into())
    );

    // The compensation event tells B to close its mirror — a REJECTED row
    // stays terminal (no resurrection through late events).
    ship(&pair, &pair.ctx_a).await;
    receive(&pair, &pair.ctx_b, &pair.ctx_b).await;
    let (state, _) = state_of(&pair, &pair.tenant_b, &spec.correlation_id)
        .await
        .unwrap();
    assert_eq!(state, "REJECTED");
}

// ---------------------------------------------------------------------------
// 6. Crash between sides — second authorized actor resolves with a new
//    authorized accounting effect, never a deletion.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn crash_between_sides_is_compensated_as_new_effect() {
    if skip() {
        return;
    }
    let Some(pair) = fixture("ic-crash", "USD").await else {
        return;
    };
    let mut spec = spec();
    spec.counterpart_entity_id = pair.entity_b;
    spec.correlation_id = "ic-crash-1".into();
    service::prepare_operation(&pair.harness.registry, &pair.ctx_a, "k-prep", &spec)
        .await
        .expect("prepare");
    service::commit_side_a(
        &pair.harness.registry,
        &pair.ctx_a,
        "k-commit",
        &spec.correlation_id,
    )
    .await
    .expect("commit");
    // "Crash": the intent event is never delivered — B's plane stays dark.

    // The preparing actor cannot self-resolve — a second authorized actor
    // must mark the failure, then compensate.
    let err = service::mark_compensation_required(
        &pair.harness.registry,
        &pair.ctx_a,
        "k-mark",
        &spec.correlation_id,
        "counterpart_unreachable",
    )
    .await
    .expect_err("the preparer cannot mark their own operation");
    assert_eq!(err.code(), "FORBIDDEN");
    let out = service::mark_compensation_required(
        &pair.harness.registry,
        &pair.ctx_a_adjuster,
        "k-mark",
        &spec.correlation_id,
        "counterpart_unreachable",
    )
    .await
    .expect("second actor marks");
    let Execution::Committed { .. } = out else {
        panic!("mark commits")
    };
    let (state, _) = state_of(&pair, &pair.tenant_a, &spec.correlation_id)
        .await
        .unwrap();
    assert_eq!(state, "COMPENSATION_REQUIRED");

    // Compensation is again a second-actor act — the preparer is denied.
    let err = service::compensate_operation(
        &pair.harness.registry,
        &pair.ctx_a,
        "k-comp",
        &spec.correlation_id,
    )
    .await
    .expect_err("preparer cannot compensate");
    assert_eq!(err.code(), "FORBIDDEN");

    let out = service::compensate_operation(
        &pair.harness.registry,
        &pair.ctx_a_adjuster,
        "k-comp",
        &spec.correlation_id,
    )
    .await
    .expect("compensate");
    let Execution::Committed { .. } = out else {
        panic!("compensate commits")
    };
    let (state, op_a) = state_of(&pair, &pair.tenant_a, &spec.correlation_id)
        .await
        .unwrap();
    assert_eq!(state, "COMPENSATED");
    assert_eq!(
        count_where(&pair, &pair.tenant_a, "book_journals", "").await,
        2
    );

    // The committed side still stands; the mirror reversed it exactly.
    let conn = conn_for(&pair.harness, &pair.tenant_a).await;
    let original_journal: Uuid = journal_of(&pair, &pair.tenant_a, &op_a).await;
    let comp_journal: Uuid = conn
        .query_one(Statement::from_string(
            sea_orm::DbBackend::Postgres,
            format!(
                "SELECT compensation_journal_id::text AS v FROM {} \
                 WHERE operation_id = '{op_a}'::uuid",
                pair.tenant_a.table("ic_operations")
            ),
        ))
        .await
        .expect("read")
        .and_then(|r| r.try_get::<Option<String>>("", "v").ok().flatten())
        .and_then(|s| Uuid::parse_str(&s).ok())
        .unwrap();
    assert_ne!(original_journal, comp_journal);
    let orig = journal_lines(&pair, &pair.tenant_a, original_journal).await;
    assert_eq!(orig[0].1, "100.0000"); // the original debit is intact

    // The compensated event reaching a plane that never saw the intent is
    // recorded cleanly — no phantom row is manufactured.
    ship(&pair, &pair.ctx_a).await; // delivers BOTH intent + compensated
    receive_all(&pair, &pair.ctx_b, &pair.ctx_b).await;
    let (state, _) = state_of(&pair, &pair.tenant_b, &spec.correlation_id)
        .await
        .expect("counterpart row exists (the intent arrived)");
    assert_eq!(state, "COMPENSATED");
    assert_eq!(
        count_where(&pair, &pair.tenant_b, "book_journals", "").await,
        0
    );
}

/// Process every pending inbox message (looped drain — one pass claims
/// up to `limit`).
async fn receive_all(
    pair: &Pair,
    side_ctx: &ResolvedExecutionContext,
    handler_ctx: &ResolvedExecutionContext,
) {
    for _ in 0..4 {
        let handler = IcInbox::new(pair.harness.registry.clone(), handler_ctx.clone());
        let report = worker::process_inbox_once(
            &pair.harness.registry,
            side_ctx,
            &(Arc::new(handler) as Arc<dyn worker::InboxHandler>),
            &claim("ic-recv-all"),
        )
        .await
        .expect("process inbox");
        if report.claimed == 0 {
            break;
        }
    }
}

// ---------------------------------------------------------------------------
// 7. Counterpart acceptance requires the bound approval — pending is not
//    enough, absent is denied outright.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn accept_requires_bound_approved_counterpart_approval() {
    if skip() {
        return;
    }
    let Some(pair) = fixture("ic-approval", "USD").await else {
        return;
    };
    let mut spec = spec();
    spec.counterpart_entity_id = pair.entity_b;
    spec.correlation_id = "ic-approval-1".into();
    service::prepare_operation(&pair.harness.registry, &pair.ctx_a, "k-prep", &spec)
        .await
        .expect("prepare");
    service::commit_side_a(
        &pair.harness.registry,
        &pair.ctx_a,
        "k-commit",
        &spec.correlation_id,
    )
    .await
    .expect("commit");
    ship(&pair, &pair.ctx_a).await;
    receive(&pair, &pair.ctx_b, &pair.ctx_b).await;

    let intent_digest = service::intent_digest_of(&pair.entity_a, &spec);
    let approval_id: Uuid = {
        let conn = conn_for(&pair.harness, &pair.tenant_b).await;
        conn.query_one(Statement::from_string(
            sea_orm::DbBackend::Postgres,
            format!(
                "SELECT approval_id::text AS v FROM {}",
                pair.tenant_b.table("ic_operations")
            ),
        ))
        .await
        .expect("read")
        .and_then(|r| r.try_get::<Option<String>>("", "v").ok().flatten())
        .and_then(|s| Uuid::parse_str(&s).ok())
        .expect("approval id")
    };

    // Pending approval — the command is denied APPROVAL_REQUIRED.
    let err = service::accept_counterpart(
        &pair.harness.registry,
        &pair.ctx_b,
        "k-accept-pending",
        &spec.correlation_id,
        &intent_digest,
        approval_id,
    )
    .await
    .expect_err("pending approval cannot bind");
    assert_eq!(err.code(), "APPROVAL_REQUIRED");

    // A digest for a different intent never binds this approval.
    let err = service::accept_counterpart(
        &pair.harness.registry,
        &pair.ctx_b,
        "k-accept-wrong",
        &spec.correlation_id,
        "0".repeat(64).as_str(),
        approval_id,
    )
    .await
    .expect_err("wrong digest cannot bind");
    assert_eq!(err.code(), "FORBIDDEN");

    // Approve, then accept.
    workflow::service::decide_approval(
        &pair.harness.registry,
        &pair.ctx_b_approver,
        "k-decide",
        approval_id,
        ApprovalStepDecision::Approve,
        None,
    )
    .await
    .expect("approve");
    let out = service::accept_counterpart(
        &pair.harness.registry,
        &pair.ctx_b,
        "k-accept-ok",
        &spec.correlation_id,
        &intent_digest,
        approval_id,
    )
    .await
    .expect("accept");
    assert!(matches!(out, Execution::Committed { .. }));
    let (state, _) = state_of(&pair, &pair.tenant_b, &spec.correlation_id)
        .await
        .unwrap();
    assert_eq!(state, "SIDE_B_COMMITTED");
}

// ---------------------------------------------------------------------------
// 8. Non-functional counterpart books through E01's bound rate store.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn foreign_functional_counterpart_books_through_bound_rate() {
    if skip() {
        return;
    }
    // B is functional EUR; the operation is denominated USD.
    let Some(pair) = fixture("ic-fx", "EUR").await else {
        return;
    };
    let mut spec = spec();
    spec.counterpart_entity_id = pair.entity_b;
    spec.correlation_id = "ic-fx-1".into();
    service::prepare_operation(&pair.harness.registry, &pair.ctx_a, "k-prep", &spec)
        .await
        .expect("prepare");
    service::commit_side_a(
        &pair.harness.registry,
        &pair.ctx_a,
        "k-commit",
        &spec.correlation_id,
    )
    .await
    .expect("commit");
    ship(&pair, &pair.ctx_a).await;
    receive(&pair, &pair.ctx_b, &pair.ctx_b).await;

    // No stored USD→EUR rate on B — acceptance refuses RATE_REQUIRED,
    // never a silent 1:1.
    let intent_digest = service::intent_digest_of(&pair.entity_a, &spec);
    let approval_id: Uuid = approval_id_on_b(&pair).await;
    workflow::service::decide_approval(
        &pair.harness.registry,
        &pair.ctx_b_approver,
        "k-decide",
        approval_id,
        ApprovalStepDecision::Approve,
        None,
    )
    .await
    .expect("approve");
    let err = service::accept_counterpart(
        &pair.harness.registry,
        &pair.ctx_b,
        "k-accept-norate",
        &spec.correlation_id,
        &intent_digest,
        approval_id,
    )
    .await
    .expect_err("missing rate blocks");
    assert_eq!(err.code(), "RATE_REQUIRED");

    // An approved manual rate lands on B (journal:adjust provenance), then
    // the SAME approval binds a retry — the approval covers the intent, not
    // the rate.
    let out = fx::service::publish_manual_rate(
        &pair.harness.registry,
        &pair.ctx_b_approver,
        "k-rate",
        fx::types::ManualRateSpec {
            version_label: "ic-fx-manual".into(),
            base_currency: "USD".into(),
            quote_currency: "EUR".into(),
            rate: d("0.9"),
            effective_date: date("2026-06-01"),
            note: "monthly IC rate".into(),
        },
    )
    .await
    .expect("manual rate");
    assert!(matches!(out, Execution::Committed { .. }));

    // The approval was consumed by the failed attempt? NO — a denied
    // command never consumes authority; retry under a new key binds.
    let out = service::accept_counterpart(
        &pair.harness.registry,
        &pair.ctx_b,
        "k-accept-eur",
        &spec.correlation_id,
        &intent_digest,
        approval_id,
    )
    .await
    .expect("accept with rate");
    assert!(matches!(out, Execution::Committed { .. }));
    let (state, op_b) = state_of(&pair, &pair.tenant_b, &spec.correlation_id)
        .await
        .unwrap();
    assert_eq!(state, "SIDE_B_COMMITTED");

    // 100 USD at 0.9 → 90.0000 EUR functional legs on B.
    let journal_b = journal_of(&pair, &pair.tenant_b, &op_b).await;
    let lines = journal_lines(&pair, &pair.tenant_b, journal_b).await;
    assert_eq!(
        lines[0],
        (EXPENSE.to_string(), "90.0000".into(), "0.0000".into())
    );
    assert_eq!(
        lines[1],
        (IC_PAY.to_string(), "0.0000".into(), "90.0000".into())
    );
    // The bound provenance is recorded on the counterpart row.
    let conn = conn_for(&pair.harness, &pair.tenant_b).await;
    let bound: String = conn
        .query_one(Statement::from_string(
            sea_orm::DbBackend::Postgres,
            format!(
                "SELECT detail->'committed'->'conversion'->>'rate_version_id' AS v FROM {} \
                 WHERE operation_id = '{op_b}'::uuid",
                pair.tenant_b.table("ic_operations")
            ),
        ))
        .await
        .expect("read")
        .and_then(|r| r.try_get::<Option<String>>("", "v").ok().flatten())
        .expect("conversion provenance");
    assert!(!bound.is_empty());
}

async fn approval_id_on_b(pair: &Pair) -> Uuid {
    let conn = conn_for(&pair.harness, &pair.tenant_b).await;
    conn.query_one(Statement::from_string(
        sea_orm::DbBackend::Postgres,
        format!(
            "SELECT approval_id::text AS v FROM {}",
            pair.tenant_b.table("ic_operations")
        ),
    ))
    .await
    .expect("read")
    .and_then(|r| r.try_get::<Option<String>>("", "v").ok().flatten())
    .and_then(|s| Uuid::parse_str(&s).ok())
    .expect("approval id")
}

// ---------------------------------------------------------------------------
// 9. Cross-organization counterparts are not intercompany — denied.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn cross_organization_counterpart_is_forbidden() {
    if skip() {
        return;
    }
    let Some(pair) = fixture("ic-xorg", "USD").await else {
        return;
    };
    // Move B's entity into a different organization entirely.
    let org_b = Uuid::new_v4();
    assert_ne!(org_b, pair.org_id);
    pair.harness
        .catalog_exec(&format!(
            "INSERT INTO global_catalog.organizations (id, name) \
             VALUES ('{org_b}', 'XOrg') ON CONFLICT (id) DO NOTHING"
        ))
        .await;
    pair.harness
        .catalog_exec(&format!(
            "UPDATE global_catalog.legal_entity_directory SET organization_id='{org_b}' \
             WHERE entity_id='{}'",
            pair.entity_b
        ))
        .await;

    let mut spec = spec();
    spec.counterpart_entity_id = pair.entity_b;
    spec.correlation_id = "ic-xorg-1".into();
    let err = service::prepare_operation(&pair.harness.registry, &pair.ctx_a, "k-prep", &spec)
        .await
        .expect_err("cross-org counterpart is not intercompany");
    assert_eq!(err.code(), "FORBIDDEN");
    assert_eq!(
        count_where(&pair, &pair.tenant_a, "ic_operations", "").await,
        0
    );
}
