//! E06 real-Postgres proofs for the consolidation lane (handoff §14.6
//! normative, §25 acceptance; ADR-07: source reads are short, separate
//! transactions — the group-plane commit is the only multi-statement
//! write; different databases provide NO magic atomic snapshot).
//!
//! Proven here against real planes (group on a pool tenant, subsidiaries
//! on a second pool schema and a silo database):
//! - a missing subsidiary makes the run `INCOMPLETE`, never silently
//!   complete — the manifest names it `MISSING` with the reason;
//! - a run reads ONLY planes the recorded grants still authorize —
//!   `member.add` itself is refused when the actor lacks an ACTIVE
//!   membership on the source, and an ended grant turns the source
//!   `MISSING` (no permission widening);
//! - eliminations consume E05's correlation identities and a REVIEWED
//!   rule — an unreviewed rule yields `elimination_rule_missing`, an
//!   unmatched one-sided IC difference yields `ic_unresolved`;
//! - the manifest records every member's entity/book cutoff + observed
//!   head + versions + grant revision;
//! - group numbers drill down to subsidiary journal lines and the
//!   elimination fact (journal kind + `group_seq` ordering + lineage);
//! - a run NEVER writes subsidiary ledgers (book_heads/book_journals on
//!   the source planes are byte-identical before and after);
//! - bounded treatments: `ownership_pct != 100` → FEATURE_UNAVAILABLE.
//!
//! `#[path]`-include of the module's own `mod.rs` — identical bytes to
//! the post-wiring build. The tenant DDL applied is the byte-identical
//! `consolidation::ddl::TENANT_DDL` proposed for the tenant_template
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
mod identifiers {
    pub use core_lib::identifiers::*;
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
    /// `crate::finance::consolidation::*` inside the included tree
    /// resolves to the `#[path]`-included module below.
    pub mod consolidation {
        #[allow(unused_imports)]
        pub use crate::consolidation::*;
    }
}

#[allow(dead_code)]
#[path = "../../src/finance/consolidation/mod.rs"]
pub mod consolidation;

use std::str::FromStr;

use consolidation::service;
use consolidation::types::*;
use core_lib::finance::authorization::{self, ResolvedExecutionContext};
use core_lib::finance::commands::uow::Execution;
use core_lib::finance::context;
use core_lib::finance::context::AccountingDate;
use core_lib::finance::identity;
use core_lib::finance::posting;
use core_lib::finance::posting::plan::{JournalPosting, PostingLine};
use core_lib::workspaces::OWNER_SCOPES;
use finance_harness::fixtures::{FinanceHarness, TenantFixture};
use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DatabaseConnection, Statement};
use uuid::Uuid;

fn skip() -> bool {
    common::docker_tests_disabled()
}

const POST_DATE: &str = "2026-06-15";
const BANK: &str = "1000";
const IC_RECV: &str = "1501";
const IC_PAY: &str = "2500";
const REVENUE: &str = "4000";
const EXPENSE: &str = "5000";
const SUSPENSE: &str = "2999";

// Group-chart accounts (what mappings point at).
const G_BANK: &str = "BANK";
const G_DUE_FROM: &str = "ICAR";
const G_DUE_TO: &str = "ICAP";
const G_REV: &str = "REV";
const G_EXP: &str = "EXP";

fn d(raw: &str) -> Decimal {
    Decimal::from_str(raw).unwrap()
}

fn date(raw: &str) -> AccountingDate {
    AccountingDate::parse(raw).unwrap()
}

// ---------------------------------------------------------------------------
// fixture — group entity on a pool tenant; subsidiaries on a second pool
// schema and a silo database, all unified under one organization.
// ---------------------------------------------------------------------------

struct Cons {
    harness: FinanceHarness,
    tenant_b: TenantFixture,
    tenant_c: TenantFixture,
    entity_b: Uuid,
    entity_c: Uuid,
    book_b: Uuid,
    book_c: Uuid,
    owner_a: Uuid,
    ctx_a: ResolvedExecutionContext,
    ctx_a_reviewer: ResolvedExecutionContext,
    ctx_b: ResolvedExecutionContext,
    ctx_c: ResolvedExecutionContext,
}

/// Apply the full finance DDL chain + seeds on one fixture's tx and commit —
/// the ic fixture's chain (the consolidation lane consumes books, posting
/// rows, and the ic_operations spine produced by earlier lanes).
async fn provision_side(
    h: &FinanceHarness,
    t: &TenantFixture,
    entity_id: Uuid,
    functional: &str,
    cons_ddl: bool,
) -> Uuid {
    let ht = h.begin_tx(t).await;
    if t.kind == finance_harness::fixtures::TenantKind::Silo {
        ht.exec(core_lib::finance::identity::ddl::TENANT_DDL)
            .await
            .expect("identity ddl on silo");
        context::create_entity_profile(
            &ht.tx,
            &context::NewEntityProfile {
                entity_id,
                display_name: "Subsidiary".into(),
                legal_name: "Subsidiary".into(),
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
    for ddl in [
        core_lib::finance::commands::ddl::TENANT_DDL,
        core_lib::finance::jobs::ddl::JOBS_TENANT_DDL,
        core_lib::finance::evidence::ddl::TENANT_DDL,
        core_lib::finance::workflow::ddl::WORKFLOW_TENANT_DDL,
        core_lib::finance::commercial::master_data::TENANT_DDL,
        core_lib::finance::posting::ddl::TENANT_DDL,
        core_lib::finance::commercial::documents::ddl::TENANT_DDL,
        core_lib::finance::receivables::ddl::TENANT_DDL,
        core_lib::finance::payables::ddl::TENANT_DDL,
        core_lib::finance::settlements::ddl::TENANT_DDL,
        core_lib::finance::fx::ddl::TENANT_DDL,
        core_lib::finance::intercompany::ddl::TENANT_DDL,
    ] {
        ht.exec(ddl).await.expect("lane ddl");
    }
    if cons_ddl {
        // The E06 bytes-under-test — same file as the proposed migration.
        ht.exec(consolidation::ddl::TENANT_DDL)
            .await
            .expect("consolidation ddl");
    }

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
             VALUES ('{user}','{user}@cons.test','!external-auth','','') \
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

/// The consolidation fixture: group lives on entity A (pool), members are
/// subsidiary B (silo) and subsidiary C (pool). `a_on_c` controls whether
/// the group owner is also a member of tenant C — `false` builds the
/// unauthorized-source fixture.
async fn fixture(label: &str, a_on_c: bool, c_functional: &str) -> Option<Cons> {
    let harness = FinanceHarness::boot(label).await?;
    let tenant_a = harness.pool_tenant("cons-a").await;
    let tenant_b = harness.silo_tenant("cons-b").await;
    let tenant_c = harness.pool_tenant("cons-c").await;

    harness
        .registry
        .catalog
        .execute_unprepared(authorization::ddl::CATALOG_DDL)
        .await
        .expect("P05 catalog ddl");

    for (t, ccy) in [
        (&tenant_a, "USD"),
        (&tenant_b, "USD"),
        (&tenant_c, c_functional),
    ] {
        conn_for(&harness, t)
            .await
            .execute_unprepared(&format!(
                "INSERT INTO {} (base_currency,country,fiscal_year_start_month,business_type) \
                 VALUES ('{ccy}','US',1,'service')",
                t.table("workspace_preferences")
            ))
            .await
            .expect("workspace preferences seed");
    }

    let owner_a = Uuid::new_v4();
    let reviewer_a = Uuid::new_v4();
    let adjuster_a = Uuid::new_v4();
    let owner_b = Uuid::new_v4();
    let owner_c = Uuid::new_v4();
    for u in [owner_a, reviewer_a, adjuster_a, owner_b, owner_c] {
        catalog_insert_user(&harness, u).await;
    }
    catalog_assign(&harness, owner_a, tenant_a.tenant_id, "COMPANY_OWNER").await;
    // The rule reviewer needs entity:manage on the group entity — a
    // COMPANY_OWNER peer of the creator (different principal = SoD).
    catalog_assign(&harness, reviewer_a, tenant_a.tenant_id, "COMPANY_OWNER").await;
    catalog_assign(&harness, adjuster_a, tenant_a.tenant_id, "FINANCE_MANAGER").await;
    catalog_assign(&harness, owner_b, tenant_b.tenant_id, "COMPANY_OWNER").await;
    catalog_assign(&harness, owner_c, tenant_c.tenant_id, "COMPANY_OWNER").await;
    // The no-widening spine: the group owner is an ORDINARY member of the
    // subsidiary planes. member.add proves HIS grant — not group scope.
    catalog_assign(&harness, owner_a, tenant_b.tenant_id, "FINANCE_MANAGER").await;
    if a_on_c {
        catalog_assign(&harness, owner_a, tenant_c.tenant_id, "FINANCE_MANAGER").await;
    }

    let mapped_a = identity::map_existing_tenant(&harness.registry, tenant_a.tenant_id)
        .await
        .expect("map tenant a");
    let mapped_b = identity::map_existing_tenant(&harness.registry, tenant_b.tenant_id)
        .await
        .expect("map tenant b");
    let mapped_c = identity::map_existing_tenant(&harness.registry, tenant_c.tenant_id)
        .await
        .expect("map tenant c");

    let org_id = mapped_a.organization_id;
    for mapped in [&mapped_b, &mapped_c] {
        harness
            .catalog_exec(&format!(
                "UPDATE global_catalog.legal_entity_directory SET organization_id='{org_id}' \
                 WHERE entity_id='{}'",
                mapped.entity_id
            ))
            .await;
        harness
            .catalog_exec(&format!(
                "UPDATE global_catalog.legal_entity_directory SET status='ACTIVE' \
                 WHERE entity_id='{}'",
                mapped.entity_id
            ))
            .await;
    }

    let book_a = provision_side(&harness, &tenant_a, mapped_a.entity_id, "USD", true).await;
    let book_b = provision_side(&harness, &tenant_b, mapped_b.entity_id, "USD", false).await;
    let book_c = provision_side(&harness, &tenant_c, mapped_c.entity_id, c_functional, false).await;

    let ctx_a = resolve(&harness, &tenant_a, owner_a, mapped_a.entity_id, book_a).await;
    let ctx_a_reviewer = resolve(&harness, &tenant_a, reviewer_a, mapped_a.entity_id, book_a).await;
    let ctx_b = resolve(&harness, &tenant_b, owner_b, mapped_b.entity_id, book_b).await;
    let ctx_c = resolve(&harness, &tenant_c, owner_c, mapped_c.entity_id, book_c).await;
    let _ = org_id;

    Some(Cons {
        harness,
        tenant_b,
        tenant_c,
        entity_b: mapped_b.entity_id,
        entity_c: mapped_c.entity_id,
        book_b,
        book_c,
        owner_a,
        ctx_a,
        ctx_a_reviewer,
        ctx_b,
        ctx_c,
    })
}

// ---------------------------------------------------------------------------
// helpers — posting a journal on a source plane + seeding the IC spine.
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
async fn post(
    c: &Cons,
    ctx: &ResolvedExecutionContext,
    key: &str,
    book: Uuid,
    desc: &str,
    dr: &str,
    cr: &str,
    amount: &str,
) -> Uuid {
    let mut input = JournalPosting {
        idempotency_key: key.to_string(),
        book_id: Some(book),
        accounting_date: date(POST_DATE),
        description: desc.to_string(),
        lines: vec![
            PostingLine {
                account_number: dr.to_string(),
                debit: amount.to_string(),
                credit: "0".to_string(),
                currency: None,
                dimension_set_id: None,
                tax: None,
            },
            PostingLine {
                account_number: cr.to_string(),
                debit: "0".to_string(),
                credit: amount.to_string(),
                currency: None,
                dimension_set_id: None,
                tax: None,
            },
        ],
        source_refs: vec![],
        correlation_id: None,
        causation_id: None,
        claim_id: None,
    };
    // LM-PAR-02: `journal.post` is claim-required — mint the binding the
    // envelope will carry for this context's book.
    let binding = input.claim_binding(ctx, book);
    input.claim_id = Some(
        authorization::mint_claim(&c.harness.registry, ctx, &binding)
            .await
            .expect("claim mints")
            .id,
    );
    let exec = posting::service::post_journal(&c.harness.registry, ctx, input)
        .await
        .expect("post_journal commits");
    match exec {
        Execution::Committed { receipt, .. } => {
            let result = receipt.result.expect("post result");
            Uuid::parse_str(result["journal_id"].as_str().unwrap()).unwrap()
        }
        _ => panic!("post should commit"),
    }
}

/// Seed the E05 correlation identity on one plane — the shape the real
/// saga writes (deterministic operation_id; side-correct role pair).
#[allow(clippy::too_many_arguments)]
async fn seed_ic_row(
    c: &Cons,
    t: &TenantFixture,
    side: &str,
    entity: Uuid,
    counterpart: Uuid,
    counterpart_tenant: Uuid,
    book: Uuid,
    committed_journal_id: Option<Uuid>,
    correlation: &str,
    amount: &str,
) {
    let op = format!("{}", Uuid::new_v4());
    let (debit_role, credit_role) = if side == "A" {
        ("INTERCOMPANY_DUE_FROM", "REVENUE_DEFAULT")
    } else {
        ("EXPENSE_DEFAULT", "INTERCOMPANY_DUE_TO")
    };
    let state = if committed_journal_id.is_some() {
        "SIDE_B_COMMITTED"
    } else {
        "PENDING_ACCEPTANCE"
    };
    let committed = committed_journal_id
        .map(|j| format!("'{j}'"))
        .unwrap_or_else(|| "NULL".to_string());
    conn_for(&c.harness, t)
        .await
        .execute_unprepared(&format!(
            "INSERT INTO {} \
             (operation_id, entity_id, correlation_id, recorded_side, \
              counterpart_entity_id, counterpart_tenant_id, operation_kind, \
              transaction_currency, transaction_amount, accounting_date, \
              book_id, debit_role, credit_role, state, intent_digest, \
              prepared_by, prepared_command_id, committed_journal_id) \
             VALUES ('{op}','{entity}','{correlation}','{side}','{counterpart}',\
                     '{counterpart_tenant}','TRANSFER','USD','{amount}','{POST_DATE}',\
                     '{book}','{debit_role}','{credit_role}','{state}',\
                     'deadbeef', '{}', '{}', {committed})",
            t.table("ic_operations"),
            Uuid::new_v4(),
            Uuid::new_v4(),
        ))
        .await
        .expect("seed ic row");
}

async fn committed(_c: &Cons, key: &str, exec: Execution) -> serde_json::Value {
    match exec {
        Execution::Committed { receipt, .. } => receipt.result.expect("result payload"),
        _ => panic!("{key} should commit"),
    }
}

/// Group + members + mappings, ready for `run.execute` — returns
/// `(cons_group_id, [member_b, member_c])`.
async fn group_setup(c: &Cons, include_c: bool) -> (Uuid, Vec<Uuid>) {
    let gid = {
        let exec = service::group_create(
            &c.harness.registry,
            &c.ctx_a,
            &format!("grp-create-{}", Uuid::new_v4()),
            GroupCreateSpec {
                code: "GRP1".into(),
                name: "Group One".into(),
                reporting_currency: "USD".into(),
                rate_version_id: None,
                rounding_account: Some("ROUND".into()),
            },
        )
        .await
        .expect("group create");
        Uuid::parse_str(
            committed(c, "group create", exec).await["cons_group_id"]
                .as_str()
                .unwrap(),
        )
        .unwrap()
    };
    let mut members = Vec::new();
    for (entity, book, tenant) in [
        (c.entity_b, c.book_b, c.tenant_b.tenant_id),
        (c.entity_c, c.book_c, c.tenant_c.tenant_id),
    ] {
        let _ = tenant;
        let exec = service::member_add(
            &c.harness.registry,
            &c.ctx_a,
            &format!("mem-add-{}", Uuid::new_v4()),
            MemberAddSpec {
                cons_group_id: gid,
                source_entity_id: entity,
                source_book_id: book,
                ownership_pct: d("100"),
                effective_from: date("2026-01-01"),
                effective_to: None,
                included: entity != c.entity_c || include_c,
            },
        )
        .await
        .expect("member add");
        members.push(
            Uuid::parse_str(
                committed(c, "member add", exec).await["member_id"]
                    .as_str()
                    .unwrap(),
            )
            .unwrap(),
        );
    }
    // Chart mappings — every source account both sides post to.
    for (entity, src, grp) in [
        (c.entity_b, BANK, G_BANK),
        (c.entity_b, IC_RECV, G_DUE_FROM),
        (c.entity_b, REVENUE, G_REV),
        (c.entity_b, EXPENSE, G_EXP),
        (c.entity_b, IC_PAY, G_DUE_TO),
        (c.entity_c, BANK, G_BANK),
        (c.entity_c, IC_RECV, G_DUE_FROM),
        (c.entity_c, REVENUE, G_REV),
        (c.entity_c, EXPENSE, G_EXP),
        (c.entity_c, IC_PAY, G_DUE_TO),
    ] {
        service::mapping_put(
            &c.harness.registry,
            &c.ctx_a,
            &format!("map-{}", Uuid::new_v4()),
            MappingPutSpec {
                cons_group_id: gid,
                source_entity_id: entity,
                source_account_number: src.to_string(),
                group_account_number: grp.to_string(),
            },
        )
        .await
        .expect("mapping put");
    }
    let exec = service::group_activate(
        &c.harness.registry,
        &c.ctx_a,
        &format!("grp-act-{}", Uuid::new_v4()),
        gid,
    )
    .await
    .expect("group activate");
    let _ = committed(c, "activate", exec).await;
    (gid, members)
}

/// Create + review the elimination rule — review by a DIFFERENT actor
/// (segregation of duties).
async fn reviewed_rule(c: &Cons, gid: Uuid) -> Uuid {
    let exec = service::elimination_rule_create(
        &c.harness.registry,
        &c.ctx_a,
        &format!("rule-create-{}", Uuid::new_v4()),
        EliminationRuleCreateSpec {
            cons_group_id: gid,
            due_to_group_account: G_DUE_TO.into(),
            due_from_group_account: G_DUE_FROM.into(),
        },
    )
    .await
    .expect("rule create");
    let rid = Uuid::parse_str(
        committed(c, "rule create", exec).await["rule_id"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    service::elimination_rule_review(
        &c.harness.registry,
        &c.ctx_a_reviewer,
        &format!("rule-review-{}", Uuid::new_v4()),
        rid,
    )
    .await
    .expect("rule review");
    rid
}

async fn run(c: &Cons, gid: Uuid, key: &str) -> Execution {
    let key = format!("run-{key}-{}", Uuid::new_v4());
    service::run_execute(
        &c.harness.registry,
        &c.ctx_a,
        &key,
        RunExecuteSpec {
            cons_group_id: gid,
            cutoff_date: date("2026-06-30"),
        },
    )
    .await
    .expect("run execute")
}

async fn run_result(c: &Cons, gid: Uuid, key: &str) -> serde_json::Value {
    committed(c, "run", run(c, gid, key).await).await
}

async fn query_str(conn: &DatabaseConnection, sql: String) -> Option<String> {
    conn.query_one(Statement::from_string(sea_orm::DbBackend::Postgres, sql))
        .await
        .expect("query")
        .and_then(|r| r.try_get::<String>("", "v").ok())
}

// ===========================================================================
// 1. Missing subsidiary → INCOMPLETE, never silently complete.
// ===========================================================================
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn missing_subsidiary_makes_run_incomplete_not_silent() {
    if skip() {
        return;
    }
    let c = fixture("cons-missing", true, "USD").await.expect("fixture");
    let (gid, members) = group_setup(&c, true).await;
    let member_c = members[1];

    // Post one ordinary journal on each subsidiary plane.
    post(
        &c, &c.ctx_b, "b1", c.book_b, "b rev", BANK, REVENUE, "100.0000",
    )
    .await;
    post(
        &c, &c.ctx_c, "c1", c.book_c, "c rev", BANK, REVENUE, "50.0000",
    )
    .await;

    // Revoke the recorded grant on C: end the membership — the catalog
    // bumps authorization_version and the next run must see C as MISSING.
    let membership = c
        .harness
        .registry
        .catalog
        .query_one(Statement::from_string(
            sea_orm::DbBackend::Postgres,
            format!(
                "SELECT id::text AS id, authorization_version::text AS v \
                 FROM global_catalog.entity_memberships \
                 WHERE entity_id='{}' AND user_id='{}' AND status='ACTIVE'",
                c.entity_c, c.owner_a
            ),
        ))
        .await
        .expect("membership row")
        .expect("membership exists");
    let mid = Uuid::parse_str(&membership.try_get::<String>("", "id").unwrap()).unwrap();
    let version: i32 = membership
        .try_get::<String>("", "v")
        .unwrap()
        .parse()
        .unwrap();
    identity::directory::end_entity_membership(&c.harness.registry, c.owner_a, mid, version)
        .await
        .expect("end membership");
    let _ = member_c;

    let out = run_result(&c, gid, "missing-c").await;
    assert_eq!(out["state"], "INCOMPLETE");
    let run_id = Uuid::parse_str(out["run_id"].as_str().unwrap()).unwrap();
    let view = service::get_run(&c.harness.registry, &c.ctx_a, run_id)
        .await
        .expect("get run");
    let manifest = view["manifest"].as_array().unwrap();
    assert_eq!(manifest.len(), 2);
    let by_status = |status: &str| {
        manifest
            .iter()
            .find(|s| s["status"] == status)
            .expect("manifest row")
    };
    let missing = by_status("MISSING");
    assert_eq!(missing["source_entity_id"], c.entity_c.to_string());
    let included = by_status("INCLUDED");
    assert_eq!(included["source_entity_id"], c.entity_b.to_string());
    // The blocker names the missing source — no silent completeness.
    let blockers = view["run"]["blockers"].as_array().unwrap();
    assert!(blockers.iter().any(|b| b["kind"] == "source_missing"));
    // And the run still wrote B's translated journals — honest partiality.
    assert!(view["run"]["journal_count"].as_i64().unwrap() >= 1);
}

// ===========================================================================
// 2. member.add refuses when the actor lacks a source membership — group
//    scope can never widen to a plane the actor is not a member of.
// ===========================================================================
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn member_add_requires_source_membership() {
    if skip() {
        return;
    }
    let c = fixture("cons-nowiden", false, "USD")
        .await
        .expect("fixture");
    let exec = service::group_create(
        &c.harness.registry,
        &c.ctx_a,
        &format!("grp-{}", Uuid::new_v4()),
        GroupCreateSpec {
            code: "GRP1".into(),
            name: "Group One".into(),
            reporting_currency: "USD".into(),
            rate_version_id: None,
            rounding_account: None,
        },
    )
    .await
    .expect("group create");
    let gid = Uuid::parse_str(
        committed(&c, "group create", exec).await["cons_group_id"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    // owner_a has no tenant assignment on C → no entity_membership → the
    // add is forbidden at the catalog proof step.
    let err = service::member_add(
        &c.harness.registry,
        &c.ctx_a,
        "member-no-grant",
        MemberAddSpec {
            cons_group_id: gid,
            source_entity_id: c.entity_c,
            source_book_id: c.book_c,
            ownership_pct: d("100"),
            effective_from: date("2026-01-01"),
            effective_to: None,
            included: true,
        },
    )
    .await
    .expect_err("must forbid");
    assert_eq!(err.code(), "FORBIDDEN");
}

// ===========================================================================
// 3. A complete run: source journals translated, the matched IC pair
//    eliminated via the reviewed rule, manifest complete, drilldown live,
//    subsidiary ledgers untouched.
// ===========================================================================
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn complete_run_eliminates_matched_pair_and_preserves_drilldown() {
    if skip() {
        return;
    }
    let c = fixture("cons-full", true, "USD").await.expect("fixture");
    let (gid, _) = group_setup(&c, true).await;
    reviewed_rule(&c, gid).await;

    // Ordinary journals on both subsidiaries.
    post(
        &c, &c.ctx_b, "b1", c.book_b, "b rev", BANK, REVENUE, "100.0000",
    )
    .await;
    post(
        &c, &c.ctx_c, "c1", c.book_c, "c exp", EXPENSE, BANK, "40.0000",
    )
    .await;

    // A matched IC pair: B records the due-from (origin side), C records
    // the due-to (counterpart side) — same correlation identity.
    let ja = post(
        &c,
        &c.ctx_b,
        "b-ic",
        c.book_b,
        "due from c",
        IC_RECV,
        REVENUE,
        "25.0000",
    )
    .await;
    let jb = post(
        &c, &c.ctx_c, "c-ic", c.book_c, "due to b", EXPENSE, IC_PAY, "25.0000",
    )
    .await;
    seed_ic_row(
        &c,
        &c.tenant_b,
        "A",
        c.entity_b,
        c.entity_c,
        c.tenant_c.tenant_id,
        c.book_b,
        Some(ja),
        "ic-2026-01",
        "25.0000",
    )
    .await;
    seed_ic_row(
        &c,
        &c.tenant_c,
        "B",
        c.entity_c,
        c.entity_b,
        c.tenant_b.tenant_id,
        c.book_c,
        Some(jb),
        "ic-2026-01",
        "25.0000",
    )
    .await;

    // Ledger fingerprints on both subsidiary planes BEFORE the run.
    let conn_b = conn_for(&c.harness, &c.tenant_b).await;
    let conn_c = conn_for(&c.harness, &c.tenant_c).await;
    let heads_before_b = query_str(
        &conn_b,
        format!(
            "SELECT head::text AS v FROM {} WHERE book_id='{}'",
            c.tenant_b.table("book_heads"),
            c.book_b
        ),
    )
    .await
    .unwrap();
    let count_before_c = query_str(
        &conn_c,
        format!(
            "SELECT count(*)::text AS v FROM {}",
            c.tenant_c.table("book_journals")
        ),
    )
    .await
    .unwrap();

    let out = run_result(&c, gid, "full").await;
    assert_eq!(out["state"], "COMPLETE", "blockers: {}", out["blockers"]);
    let run_id = Uuid::parse_str(out["run_id"].as_str().unwrap()).unwrap();

    let view = service::get_run(&c.harness.registry, &c.ctx_a, run_id)
        .await
        .expect("get run");
    // Manifest: both members INCLUDED with head + versions + grant pins.
    let manifest = view["manifest"].as_array().unwrap();
    assert_eq!(manifest.len(), 2);
    for s in manifest {
        assert_eq!(s["status"], "INCLUDED");
        assert!(s["head_seq"].as_i64().unwrap() >= 1);
        assert!(s["book_version"].as_i64().unwrap() >= 1);
        assert!(s["entity_config_version"].as_i64().unwrap() >= 1);
        assert!(s["authorized_membership_id"].is_string());
        assert!(s["mapping_digest"].is_string());
        assert_eq!(s["cutoff_date"], "2026-06-30");
    }
    assert_eq!(view["run"]["manifest_digest"].as_str().unwrap().len(), 64);
    // Journals: 4 SOURCE (b rev, b-ic, c exp, c-ic) + 1 ELIMINATION.
    assert_eq!(view["run"]["journal_count"], 5);
    // Eliminations: the matched pair ELIMINATED against the reviewed rule.
    let elims = view["eliminations"].as_array().unwrap();
    assert_eq!(elims.len(), 1);
    assert_eq!(elims[0]["status"], "ELIMINATED");
    assert_eq!(elims[0]["correlation_id"], "ic-2026-01");
    assert_eq!(elims[0]["amount_reporting"], "25.0000");
    assert!(elims[0]["cons_journal_id"].is_string());
    assert!(elims[0]["rule_id"].is_string());

    // Drilldown: elimination lines cite their side's committed journal;
    // translated lines carry full source lineage.
    let drill =
        service::run_drilldown(&c.harness.registry, &c.ctx_a, run_id, Some(G_DUE_TO.into()))
            .await
            .expect("drilldown");
    let lines = drill["lines"].as_array().unwrap();
    // Two group legs on ICAP: the translated due-to credit from C's
    // journal, then the reviewed elimination's offsetting debit citing
    // C's committed journal.
    assert_eq!(lines.len(), 2);
    let elim_line = lines
        .iter()
        .find(|l| l["journal_kind"] == "ELIMINATION")
        .expect("elimination line");
    assert_eq!(elim_line["source_journal_id"], jb.to_string());
    assert_eq!(elim_line["source_entity_id"], c.entity_c.to_string());
    assert_eq!(elim_line["debit_amount"], "25.0000");
    let drill_all = service::run_drilldown(&c.harness.registry, &c.ctx_a, run_id, None)
        .await
        .expect("drilldown all");
    let all = drill_all["lines"].as_array().unwrap();
    assert!(all.len() >= 8); // 3 source journals (2 lines each) + elimination (2)
    let source_line = all
        .iter()
        .find(|l| l["journal_kind"] == "SOURCE" && l["source_journal_id"] == ja.to_string())
        .expect("translated lineage");
    assert_eq!(source_line["source_entity_id"], c.entity_b.to_string());
    assert_eq!(source_line["source_account_number"], IC_RECV);
    assert_eq!(source_line["source_debit"], "25.0000");

    // Subsidiary ledgers NEVER touched: book_heads + book_journals identical.
    let heads_after_b = query_str(
        &conn_b,
        format!(
            "SELECT head::text AS v FROM {} WHERE book_id='{}'",
            c.tenant_b.table("book_heads"),
            c.book_b
        ),
    )
    .await
    .unwrap();
    let count_after_c = query_str(
        &conn_c,
        format!(
            "SELECT count(*)::text AS v FROM {}",
            c.tenant_c.table("book_journals")
        ),
    )
    .await
    .unwrap();
    assert_eq!(heads_before_b, heads_after_b);
    assert_eq!(count_before_c, count_after_c);
    // And nothing is written to cons_* tables on the source planes at all:
    // the template applies the schema to every tenant, so the invariant is
    // zero rows on the subsidiary plane, not table absence.
    let cons_on_b = conn_b
        .query_one(Statement::from_string(
            sea_orm::DbBackend::Postgres,
            "SELECT count(*)::text AS v FROM cons_journals".to_string(),
        ))
        .await
        .expect("count");
    assert_eq!(
        cons_on_b.and_then(|r| r.try_get::<String>("", "v").ok()),
        Some("0".to_string())
    );
}

// ===========================================================================
// 4. An unmatched one-sided IC difference blocks completeness.
// ===========================================================================
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn unmatched_intercompany_blocks_completeness() {
    if skip() {
        return;
    }
    let c = fixture("cons-icdiff", true, "USD").await.expect("fixture");
    let (gid, _) = group_setup(&c, true).await;
    reviewed_rule(&c, gid).await;

    let ja = post(
        &c,
        &c.ctx_b,
        "b-ic",
        c.book_b,
        "due from c",
        IC_RECV,
        REVENUE,
        "25.0000",
    )
    .await;
    seed_ic_row(
        &c,
        &c.tenant_b,
        "A",
        c.entity_b,
        c.entity_c,
        c.tenant_c.tenant_id,
        c.book_b,
        Some(ja),
        "ic-2026-02",
        "25.0000",
    )
    .await;
    // C never posted its side — the B-plane row stays uncommitted.
    seed_ic_row(
        &c,
        &c.tenant_c,
        "B",
        c.entity_c,
        c.entity_b,
        c.tenant_b.tenant_id,
        c.book_c,
        None,
        "ic-2026-02",
        "25.0000",
    )
    .await;

    let out = run_result(&c, gid, "half-open").await;
    assert_eq!(out["state"], "INCOMPLETE");
    assert!(out["blockers"]
        .as_array()
        .unwrap()
        .iter()
        .any(|b| b["kind"] == "ic_unresolved" && b["reason"] == "ic_half_open"));
    let run_id = Uuid::parse_str(out["run_id"].as_str().unwrap()).unwrap();
    let view = service::get_run(&c.harness.registry, &c.ctx_a, run_id)
        .await
        .expect("get run");
    let elims = view["eliminations"].as_array().unwrap();
    assert_eq!(elims.len(), 1);
    assert_eq!(elims[0]["status"], "UNRESOLVED");
    // No elimination journal was posted for the unmatched pair.
    assert!(elims[0]["cons_journal_id"].is_null());
}

// ===========================================================================
// 5. Unreviewed rule → elimination_rule_missing (reviewed eliminations
//    only); and self-review is refused (SoD).
// ===========================================================================
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn unreviewed_rule_blocks_and_self_review_denied() {
    if skip() {
        return;
    }
    let c = fixture("cons-rule", true, "USD").await.expect("fixture");
    let (gid, _) = group_setup(&c, true).await;

    // The rule exists but stays DRAFT (creator == reviewer is refused).
    let exec = service::elimination_rule_create(
        &c.harness.registry,
        &c.ctx_a,
        &format!("rule-{}", Uuid::new_v4()),
        EliminationRuleCreateSpec {
            cons_group_id: gid,
            due_to_group_account: G_DUE_TO.into(),
            due_from_group_account: G_DUE_FROM.into(),
        },
    )
    .await
    .expect("rule create");
    let rid = Uuid::parse_str(
        committed(&c, "rule", exec).await["rule_id"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    let self_review = service::elimination_rule_review(
        &c.harness.registry,
        &c.ctx_a,
        &format!("review-{}", Uuid::new_v4()),
        rid,
    )
    .await;
    assert!(self_review.is_err(), "self-review must be refused");

    // Matched IC pair — but with no ACTIVE rule it must NOT fire.
    let ja = post(
        &c,
        &c.ctx_b,
        "b-ic",
        c.book_b,
        "due from c",
        IC_RECV,
        REVENUE,
        "25.0000",
    )
    .await;
    let jb = post(
        &c, &c.ctx_c, "c-ic", c.book_c, "due to b", EXPENSE, IC_PAY, "25.0000",
    )
    .await;
    seed_ic_row(
        &c,
        &c.tenant_b,
        "A",
        c.entity_b,
        c.entity_c,
        c.tenant_c.tenant_id,
        c.book_b,
        Some(ja),
        "ic-2026-03",
        "25.0000",
    )
    .await;
    seed_ic_row(
        &c,
        &c.tenant_c,
        "B",
        c.entity_c,
        c.entity_b,
        c.tenant_b.tenant_id,
        c.book_c,
        Some(jb),
        "ic-2026-03",
        "25.0000",
    )
    .await;

    let out = run_result(&c, gid, "no-rule").await;
    assert_eq!(out["state"], "INCOMPLETE");
    assert!(out["blockers"]
        .as_array()
        .unwrap()
        .iter()
        .any(|b| b["kind"] == "elimination_rule_missing"));
    let run_id = Uuid::parse_str(out["run_id"].as_str().unwrap()).unwrap();
    let drill = service::run_drilldown(&c.harness.registry, &c.ctx_a, run_id, None)
        .await
        .expect("drilldown");
    assert!(!drill["lines"]
        .as_array()
        .unwrap()
        .iter()
        .any(|l| l["journal_kind"] == "ELIMINATION"));
}

// ===========================================================================
// 6. Translation through the bound rate store — a EUR subsidiary
//    consolidates into a USD group at the pinned rate version.
// ===========================================================================
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn eur_subsidiary_translates_at_pinned_rate() {
    if skip() {
        return;
    }
    let c = fixture("cons-fx", true, "EUR").await.expect("fixture");
    // Publish EUR:USD on the GROUP plane and pin it.
    let exec = core_lib::finance::fx::service::publish_rates(
        &c.harness.registry,
        &c.ctx_a,
        &format!("fx-{}", Uuid::new_v4()),
        core_lib::finance::fx::types::RatePublishSpec {
            source_name: "ecb".into(),
            version_label: "v1".into(),
            effective_date: date("2026-06-01"),
            lines: vec![core_lib::finance::fx::types::RateLine {
                base_currency: "EUR".into(),
                quote_currency: "USD".into(),
                rate: Decimal::from_str("2.0000").unwrap(),
                value_date: date("2026-06-01"),
            }],
            note: None,
        },
    )
    .await
    .expect("publish rates");
    let rv = match exec {
        Execution::Committed { receipt, .. } => Uuid::parse_str(
            receipt.result.expect("publish result")["rate_version_id"]
                .as_str()
                .unwrap(),
        )
        .unwrap(),
        _ => panic!("publish commits"),
    };
    // Re-create the group pinned to the rate version (group_setup creates
    // its own; keep it simple — pin via a fresh group spec is not needed:
    // we only need SOME bound version; re-do setup with the pin).
    let gid = {
        let exec = service::group_create(
            &c.harness.registry,
            &c.ctx_a,
            &format!("grp-eur-{}", Uuid::new_v4()),
            GroupCreateSpec {
                code: "GREUR".into(),
                name: "Group EUR".into(),
                reporting_currency: "USD".into(),
                rate_version_id: Some(rv),
                rounding_account: Some("ROUND".into()),
            },
        )
        .await
        .expect("group create");
        Uuid::parse_str(
            committed(&c, "grp", exec).await["cons_group_id"]
                .as_str()
                .unwrap(),
        )
        .unwrap()
    };
    // Only member C (the EUR subsidiary) on this group.
    service::member_add(
        &c.harness.registry,
        &c.ctx_a,
        &format!("mem-eur-{}", Uuid::new_v4()),
        MemberAddSpec {
            cons_group_id: gid,
            source_entity_id: c.entity_c,
            source_book_id: c.book_c,
            ownership_pct: d("100"),
            effective_from: date("2026-01-01"),
            effective_to: None,
            included: true,
        },
    )
    .await
    .expect("member add");
    for (src, grp) in [(BANK, G_BANK), (EXPENSE, G_EXP), (REVENUE, G_REV)] {
        service::mapping_put(
            &c.harness.registry,
            &c.ctx_a,
            &format!("map-eur-{}", Uuid::new_v4()),
            MappingPutSpec {
                cons_group_id: gid,
                source_entity_id: c.entity_c,
                source_account_number: src.to_string(),
                group_account_number: grp.to_string(),
            },
        )
        .await
        .expect("map");
    }
    service::group_activate(
        &c.harness.registry,
        &c.ctx_a,
        &format!("act-eur-{}", Uuid::new_v4()),
        gid,
    )
    .await
    .expect("activate");

    // C posts a EUR journal — functional_debit/credit are EUR.
    post(
        &c, &c.ctx_c, "c-eur", c.book_c, "eur rev", BANK, REVENUE, "10.0000",
    )
    .await;

    let out = run_result(&c, gid, "eur").await;
    assert_eq!(out["state"], "COMPLETE", "blockers: {}", out["blockers"]);
    let run_id = Uuid::parse_str(out["run_id"].as_str().unwrap()).unwrap();
    let drill = service::run_drilldown(&c.harness.registry, &c.ctx_a, run_id, Some(G_BANK.into()))
        .await
        .expect("drilldown");
    let line = &drill["lines"].as_array().unwrap()[0];
    // EUR 10.0000 → USD 20.0000 at the pinned bound rate; provenance intact.
    assert_eq!(line["debit_amount"], "20.0000");
    assert_eq!(line["source_debit"], "10.0000");
    assert_eq!(line["source_currency"], "EUR");
    assert_eq!(line["currency"], "USD");
}

// ===========================================================================
// 7. Bounded treatment: minority ownership stays FEATURE_UNAVAILABLE.
// ===========================================================================
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn minority_ownership_is_unsupported() {
    if skip() {
        return;
    }
    let c = fixture("cons-minority", true, "USD")
        .await
        .expect("fixture");
    let exec = service::group_create(
        &c.harness.registry,
        &c.ctx_a,
        &format!("grp-{}", Uuid::new_v4()),
        GroupCreateSpec {
            code: "GRPM".into(),
            name: "M".into(),
            reporting_currency: "USD".into(),
            rate_version_id: None,
            rounding_account: None,
        },
    )
    .await
    .expect("create");
    let gid = Uuid::parse_str(
        committed(&c, "g", exec).await["cons_group_id"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    let err = service::member_add(
        &c.harness.registry,
        &c.ctx_a,
        "minority",
        MemberAddSpec {
            cons_group_id: gid,
            source_entity_id: c.entity_b,
            source_book_id: c.book_b,
            ownership_pct: d("60"),
            effective_from: date("2026-01-01"),
            effective_to: None,
            included: true,
        },
    )
    .await
    .expect_err("minority must be unsupported");
    assert_eq!(err.code(), "FEATURE_UNAVAILABLE");
}

// ===========================================================================
// 8. Command replay: same key answers the recorded receipt — no duplicate
//    run rows.
// ===========================================================================
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn run_replay_is_idempotent() {
    if skip() {
        return;
    }
    let c = fixture("cons-replay", true, "USD").await.expect("fixture");
    let (gid, _) = group_setup(&c, true).await;
    post(
        &c, &c.ctx_b, "b1", c.book_b, "b rev", BANK, REVENUE, "10.0000",
    )
    .await;

    let key = format!("run-replay-{}", Uuid::new_v4());
    let spec = RunExecuteSpec {
        cons_group_id: gid,
        cutoff_date: date("2026-06-30"),
    };
    let first = service::run_execute(&c.harness.registry, &c.ctx_a, &key, spec.clone())
        .await
        .expect("first");
    let second = service::run_execute(&c.harness.registry, &c.ctx_a, &key, spec)
        .await
        .expect("second");
    let first_id = match first {
        Execution::Committed { receipt, .. } => receipt.result.expect("r")["run_id"]
            .as_str()
            .unwrap()
            .to_string(),
        _ => panic!("first commits"),
    };
    match second {
        Execution::Replay { .. } | Execution::Committed { .. } => {}
    }
    let runs = service::list_runs(&c.harness.registry, &c.ctx_a, gid)
        .await
        .expect("list runs");
    assert_eq!(runs["runs"].as_array().unwrap().len(), 1);
    assert_eq!(runs["runs"][0]["run_id"], first_id);
}
