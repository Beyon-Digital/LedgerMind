//! O05 — projects/budgets/commitments/recurring: container proofs
//! against a real Postgres provisioned by testcontainers.
//!
//! Fixture = the merged kernel stack (context, commands, evidence,
//! workflow, jobs, commercial master_data + documents, posting) plus
//! the projects DDL — the same bytes the O05 tenant_template proposal
//! ships (`include_str!`-verified).
//!
//! Proved invariants (handoff §13.4/§13.5, §25):
//!   1. Hard budgets never overspend — racing commitments serialize on
//!      the budget row; exactly one wins (RaceGate barrier).
//!   2. Soft budgets draw past the limit and report negative headroom.
//!   3. Time carries no money until priced under an APPROVED rate
//!      version; priced columns are write-once.
//!   4. Recurring generation is occurrence-key deduped — a retried
//!      worker/command converges on the same draft, never a twin.
//!   5. Template versions apply prospectively only — generated history
//!      is never repriced.
//!   6. P&L separates posted / committed / forecast buckets.
//!   7. APPROVAL_INTENT occurrences create a bound P10 approval.
//!   8. Missed occurrences stay visible (FAILED/PENDING) + repairable.
//!   9. MANUAL renewal parks the template at term end (work item).
//!  10. WIP evaluations are labeled rows; recognition consumes a bound
//!      approval — billable ≠ revenue.
//!  11. Allocation runs distribute the pool exactly (largest-remainder).
//!  12. Worker-level detail is privacy-gated (audit:read).
//!  13. Commitment release restores budget headroom.

mod common;
mod finance_harness;

use std::sync::Arc;

// ---- crate-path shims for the #[path]-included module ---------------------
mod db {
    pub use core_lib::db::*;
}
mod errors {
    pub use core_lib::errors::*;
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
    pub mod commands {
        pub use core_lib::finance::commands::*;
    }
    pub mod posting {
        #[allow(unused_imports)]
        pub use core_lib::finance::posting::*;
    }
    pub mod workflow {
        pub use core_lib::finance::workflow::*;
    }
    pub mod jobs {
        pub use core_lib::finance::jobs::*;
    }
    pub mod evidence {
        #[allow(unused_imports)]
        pub use core_lib::finance::evidence::*;
    }
    pub mod commercial {
        pub mod master_data {
            #[allow(unused_imports)]
            pub use core_lib::finance::commercial::master_data::*;
        }
        pub mod documents {
            pub use core_lib::finance::commercial::documents::*;
        }
    }
}

#[allow(dead_code)]
#[path = "../../src/finance/projects/mod.rs"]
pub mod projects;

use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, Statement};
use uuid::Uuid;

use core_lib::finance::commands::uow::Execution;
use core_lib::finance::commercial::documents::service as docs;
use core_lib::finance::commercial::documents::types as dty;
use core_lib::finance::workflow::types::ApprovalStepDecision;
use core_lib::finance::{authorization, context, identity};
use core_lib::workspaces::OWNER_SCOPES;
use finance_harness::barriers::RaceGate;
use finance_harness::fixtures::{FinanceHarness, TenantFixture};

use projects::error::ProjectsError;
use projects::service;
use projects::types::*;

fn money(v: &str) -> Decimal {
    Decimal::from_str_exact(v).expect("decimal literal")
}

fn d(s: &str) -> context::AccountingDate {
    context::AccountingDate::parse(s).expect("accounting date")
}

// ---------------------------------------------------------------------------
// fixture — kernel stack + projects DDL; owner, approver, restricted
// (DATA_ENTRY — no audit:read / policy:manage) principals.
// ---------------------------------------------------------------------------

struct Fx {
    harness: FinanceHarness,
    tenant: TenantFixture,
    book_id: Uuid,
    customer_id: Uuid,
    vendor_id: Uuid,
    owner_ctx: authorization::ResolvedExecutionContext,
    approver_ctx: authorization::ResolvedExecutionContext,
    restricted_ctx: authorization::ResolvedExecutionContext,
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
    let restricted = Uuid::new_v4();
    catalog_insert_user(&harness, owner).await;
    catalog_insert_user(&harness, approver).await;
    catalog_insert_user(&harness, restricted).await;
    let owner_scopes = scopes_sql(&[OWNER_SCOPES, &["invoice:approve"]].concat());
    catalog_assign(
        &harness,
        owner,
        tenant.tenant_id,
        "COMPANY_OWNER",
        &owner_scopes,
    )
    .await;
    catalog_assign(
        &harness,
        approver,
        tenant.tenant_id,
        "COMPANY_OWNER",
        &owner_scopes,
    )
    .await;
    catalog_assign(
        &harness,
        restricted,
        tenant.tenant_id,
        "DATA_ENTRY",
        &scopes_sql(&[
            "ledger:read",
            "ledger:write",
            "invoice:draft",
            "invoice:issue",
            "party:read",
        ]),
    )
    .await;

    let mapped = identity::map_existing_tenant(&harness.registry, tenant.tenant_id)
        .await
        .expect("map tenant");

    let ht = harness.begin_tx(&tenant).await;
    let book = context::provision_primary_book(&ht.tx, mapped.entity_id, "GL", "General ledger")
        .await
        .expect("primary book");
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
    for (seq, name, start, end) in [
        (1, "2026-01", "2026-01-01", "2026-02-01"),
        (2, "2026-02", "2026-02-01", "2026-03-01"),
        (3, "2026-03", "2026-03-01", "2026-04-01"),
        (4, "2026-04", "2026-04-01", "2026-05-01"),
    ] {
        context::create_fiscal_period(
            &ht.tx,
            &context::NewFiscalPeriod {
                fiscal_year_id: year.id,
                book_id: book.id,
                seq,
                name: name.into(),
                start_date: context::AccountingDate::parse(start).unwrap(),
                end_date: context::AccountingDate::parse(end).unwrap(),
            },
        )
        .await
        .expect("fiscal period");
    }
    ht.exec(core_lib::finance::commands::ddl::TENANT_DDL)
        .await
        .expect("commands ddl");
    ht.exec(core_lib::finance::jobs::ddl::JOBS_TENANT_DDL)
        .await
        .expect("jobs ddl");
    ht.exec(core_lib::finance::evidence::ddl::TENANT_DDL)
        .await
        .expect("evidence ddl");
    ht.exec(core_lib::finance::workflow::ddl::WORKFLOW_TENANT_DDL)
        .await
        .expect("workflow ddl");
    ht.exec(core_lib::finance::commercial::master_data::TENANT_DDL)
        .await
        .expect("master_data ddl");
    ht.exec(core_lib::finance::commercial::documents::ddl::TENANT_DDL)
        .await
        .expect("documents ddl");
    ht.exec(core_lib::finance::posting::ddl::TENANT_DDL)
        .await
        .expect("posting ddl");
    ht.exec(projects::ddl::TENANT_DDL)
        .await
        .expect("projects ddl");

    let cmd = Uuid::new_v4();
    let customer_id = Uuid::new_v4();
    let vendor_id = Uuid::new_v4();
    for (pid, name, role) in [
        (customer_id, "Customer Co", "CUSTOMER"),
        (vendor_id, "Vendor Corp", "VENDOR"),
    ] {
        ht.exec(&format!(
            "INSERT INTO parties (party_id, entity_id, display_name, party_kind, \
             created_command_id, created_by_kind, created_by_id) \
             VALUES ('{pid}', '{}', '{name}', 'ORGANIZATION', '{cmd}', 'USER', '{owner}')",
            mapped.entity_id
        ))
        .await
        .expect("party seed");
        ht.exec(&format!(
            "INSERT INTO party_roles (party_role_id, entity_id, party_id, role, opened_command_id) \
             VALUES ('{}', '{}', '{pid}', '{role}', '{cmd}')",
            Uuid::new_v4(),
            mapped.entity_id
        ))
        .await
        .expect("party role seed");
    }
    // Chart + account-role bindings the posting adapter resolves.
    ht.exec(
        "INSERT INTO chart_of_accounts \
         (account_number, account_name, account_type, current_balance, is_active) \
         VALUES \
         ('1200','Accounts receivable','ASSET',0,true), \
         ('2100','Accounts payable','LIABILITY',0,true), \
         ('4000','Revenue','REVENUE',0,true), \
         ('5000','Expense','EXPENSE',0,true), \
         ('2300','Tax payable','LIABILITY',0,true), \
         ('1400','Tax receivable','ASSET',0,true), \
         ('2200','Customer advances','LIABILITY',0,true), \
         ('1500','Vendor advances','ASSET',0,true)",
    )
    .await
    .expect("chart seed");
    // Issue path needs account-role mappings over the seeded chart.
    for (role, account_number) in [
        ("AR_CONTROL", "1200"),
        ("AP_CONTROL", "2100"),
        ("REVENUE_DEFAULT", "4000"),
        ("EXPENSE_DEFAULT", "5000"),
        ("TAX_PAYABLE", "2300"),
        ("TAX_RECEIVABLE", "1400"),
        ("CUSTOMER_ADVANCE", "2200"),
        ("VENDOR_ADVANCE", "1500"),
    ] {
        ht.exec(&format!(
            "INSERT INTO account_role_mappings (account_role_mapping_id, entity_id, book_id, \
             account_role, account_id) \
             SELECT '{}', '{}', '{}', '{role}', id FROM chart_of_accounts \
             WHERE account_number = '{account_number}'",
            Uuid::new_v4(),
            mapped.entity_id,
            book.id,
        ))
        .await
        .expect("role mapping");
    }
    ht.commit().await.expect("fixture commit");

    let selection = |corr: &str| authorization::RequestSelection {
        entity_id: Some(mapped.entity_id),
        book_id: Some(book.id),
        correlation_id: Some(corr.into()),
        causation_id: None,
    };
    let owner_ctx = authorization::resolve_rest(
        &harness.registry,
        &tenant.ctx(&owner.to_string()),
        &selection("corr-o05-owner"),
    )
    .await
    .expect("owner ctx");
    let approver_ctx = authorization::resolve_rest(
        &harness.registry,
        &tenant.ctx(&approver.to_string()),
        &selection("corr-o05-approver"),
    )
    .await
    .expect("approver ctx");
    let restricted_ctx = authorization::resolve_rest(
        &harness.registry,
        &tenant.ctx(&restricted.to_string()),
        &selection("corr-o05-restricted"),
    )
    .await
    .expect("restricted ctx");

    Some(Fx {
        harness,
        tenant,
        book_id: book.id,
        customer_id,
        vendor_id,
        owner_ctx,
        approver_ctx,
        restricted_ctx,
    })
}

async fn catalog_insert_user(h: &FinanceHarness, user: Uuid) {
    h.registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.users (id,email,password_hash,first_name,last_name) \
             VALUES ('{user}','{user}@projects.test','!external-auth','','') \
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

async fn query_value(fx: &Fx, sql: &str) -> Option<String> {
    fx.harness
        .pool_conn()
        .await
        .query_one(Statement::from_string(
            sea_orm::DbBackend::Postgres,
            sql.to_string(),
        ))
        .await
        .expect("query")
        .and_then(|r| r.try_get::<Option<String>>("", "v").ok().flatten())
}

async fn count_where(fx: &Fx, table: &str, w: &str) -> i64 {
    query_value(
        fx,
        &format!(
            "SELECT COUNT(*)::text AS v FROM {} {w}",
            fx.tenant.table(table)
        ),
    )
    .await
    .and_then(|s| s.parse().ok())
    .unwrap_or(-1)
}

fn committed(exec: &Result<Execution, ProjectsError>) -> serde_json::Value {
    let exec = exec.as_ref().expect("execution");
    let receipt = match exec {
        Execution::Committed { receipt, .. } | Execution::Replay { receipt, .. } => receipt,
    };
    assert_eq!(receipt.state.as_str(), "SUCCEEDED", "{receipt:?}");
    receipt.result.clone().expect("result json")
}

fn committed_doc(
    exec: Result<Execution, core_lib::finance::commercial::documents::error::DocumentError>,
) -> serde_json::Value {
    let exec = exec.expect("doc execution");
    let receipt = match exec {
        Execution::Committed { receipt, .. } | Execution::Replay { receipt, .. } => receipt,
    };
    assert_eq!(receipt.state.as_str(), "SUCCEEDED", "{receipt:?}");
    receipt.result.clone().expect("result json")
}

fn failed(exec: &Result<Execution, ProjectsError>) -> Option<String> {
    match exec {
        Err(e) => Some(e.code().to_string()),
        Ok(Execution::Committed { receipt, .. }) | Ok(Execution::Replay { receipt, .. }) => {
            receipt.error_code.clone()
        }
    }
}

fn uuid_of(result: &serde_json::Value, key: &str) -> Uuid {
    let leaf = result.get(key).cloned().or_else(|| {
        result.as_object().and_then(|o| {
            o.values()
                .filter_map(|v| v.as_object())
                .find_map(|o| o.get(key).cloned())
        })
    });
    leaf.expect("uuid key")
        .as_str()
        .expect("uuid str")
        .parse()
        .expect("uuid")
}

fn ver(v: &serde_json::Value) -> i64 {
    let leaf = v.get("row_version").cloned().or_else(|| {
        v.as_object().and_then(|o| {
            o.values()
                .filter_map(|x| x.as_object())
                .find_map(|o| o.get("row_version").cloned())
        })
    });
    leaf.expect("row_version").as_i64().expect("i64")
}

// ---------------------------------------------------------------------------
// command helpers
// ---------------------------------------------------------------------------

async fn create_project(fx: &Fx, key: &str, code: &str) -> serde_json::Value {
    let exec = service::create_project(
        &fx.harness.registry,
        &fx.owner_ctx,
        key,
        ProjectCreateSpec {
            code: code.into(),
            name: format!("{code} project"),
            book_id: Some(fx.book_id),
            customer_party_id: Some(fx.customer_id),
            cost_center_id: None,
            default_rate_profile_id: None,
            currency: "USD".into(),
            start_date: Some(d("2026-01-01")),
            end_date: None,
            privacy: "STANDARD".into(),
        },
    )
    .await
    .expect("project command");
    let created = committed(&Ok(exec));
    let exec = service::transition_project(
        &fx.harness.registry,
        &fx.owner_ctx,
        &format!("{key}-activate"),
        ProjectTransitionSpec {
            project_id: uuid_of(&created, "project_id"),
            transition: "ACTIVATE".into(),
            expected_version: ver(&created),
        },
    )
    .await
    .expect("activate command");
    committed(&Ok(exec));
    created
}

async fn create_budget(
    fx: &Fx,
    key: &str,
    project_id: Uuid,
    enforcement: &str,
    limit: &str,
) -> serde_json::Value {
    let exec = service::create_budget(
        &fx.harness.registry,
        &fx.owner_ctx,
        key,
        BudgetCreateSpec {
            project_id,
            name: format!("{key} budget"),
            currency: "USD".into(),
            enforcement: enforcement.into(),
            period_start: d("2026-01-01"),
            period_end: d("2026-12-31"),
            limit_amount: money(limit),
        },
    )
    .await
    .expect("budget command");
    committed(&Ok(exec))
}

async fn create_commitment(
    fx: &Fx,
    key: &str,
    project_id: Uuid,
    budget_id: Uuid,
    amount: &str,
) -> serde_json::Value {
    let exec = service::create_commitment(
        &fx.harness.registry,
        &fx.owner_ctx,
        key,
        CommitmentCreateSpec {
            project_id,
            budget_id: Some(budget_id),
            approval_id: None,
            party_id: Some(fx.vendor_id),
            description: format!("{key} commitment"),
            currency: "USD".into(),
            amount: money(amount),
        },
    )
    .await
    .expect("commitment command");
    committed(&Ok(exec))
}

async fn submit(fx: &Fx, key: &str, commitment_id: Uuid, version: i64) {
    committed(
        &service::submit_commitment(
            &fx.harness.registry,
            &fx.owner_ctx,
            key,
            CommitmentTransitionSpec {
                commitment_id,
                expected_version: version,
            },
        )
        .await,
    );
}

async fn commit(
    fx: &Fx,
    key: &str,
    commitment_id: Uuid,
    version: i64,
) -> Result<Execution, ProjectsError> {
    service::commit_commitment(
        &fx.harness.registry,
        &fx.owner_ctx,
        key,
        CommitmentTransitionSpec {
            commitment_id,
            expected_version: version,
        },
    )
    .await
}

async fn create_rate_profile(fx: &Fx, key: &str, name: &str) -> (Uuid, serde_json::Value) {
    let exec = service::create_rate_profile(
        &fx.harness.registry,
        &fx.owner_ctx,
        key,
        RateProfileCreateSpec {
            name: name.into(),
            currency: "USD".into(),
        },
    )
    .await
    .expect("rate profile command");
    let r = committed(&Ok(exec));
    (uuid_of(&r, "rate_profile_id"), r)
}

async fn approved_rate_version(
    fx: &Fx,
    key: &str,
    profile_id: Uuid,
    effective_from: &str,
    rate_key: &str,
    unit_price: &str,
) -> serde_json::Value {
    let exec = service::create_rate_version(
        &fx.harness.registry,
        &fx.owner_ctx,
        &format!("{key}-v"),
        RateVersionCreateSpec {
            rate_profile_id: profile_id,
            effective_from: d(effective_from),
            effective_to: None,
            lines: vec![RateLineSpec {
                rate_key: rate_key.into(),
                unit_price: money(unit_price),
            }],
        },
    )
    .await
    .expect("rate version command");
    let rv = committed(&Ok(exec));
    let vid = uuid_of(&rv, "rate_version_id");
    let rvv = ver(&rv);
    let exec = service::transition_rate_version(
        &fx.harness.registry,
        &fx.owner_ctx,
        &format!("{key}-approve"),
        RateVersionTransitionSpec {
            rate_version_id: vid,
            transition: "APPROVE".into(),
            expected_version: rvv,
        },
    )
    .await
    .expect("approve version command");
    committed(&Ok(exec))
}

async fn create_template(
    fx: &Fx,
    key: &str,
    project_id: Option<Uuid>,
    mode: &str,
    spec: serde_json::Value,
) -> serde_json::Value {
    let exec = service::create_template(
        &fx.harness.registry,
        &fx.owner_ctx,
        key,
        TemplateCreateSpec {
            code: key.into(),
            book_id: fx.book_id,
            project_id,
            party_id: fx.customer_id,
            document_kind: "INVOICE".into(),
            generation_mode: mode.into(),
            currency: "USD".into(),
            frequency: "MONTHLY".into(),
            start_date: d("2026-01-01"),
            end_date: None,
            cycles_total: None,
            renewal: "NONE".into(),
            renewal_cycles: None,
            max_renewals: None,
            spec: spec.clone(),
        },
    )
    .await
    .expect("template command");
    let out = committed(&Ok(exec));
    // Version 1 lands separately, effective at the period it prices.
    let exec = service::add_template_version(
        &fx.harness.registry,
        &fx.owner_ctx,
        &format!("{key}-v1"),
        TemplateVersionSpec {
            template_id: uuid_of(&out, "template_id"),
            effective_from: d("2026-01-01"),
            spec,
        },
    )
    .await
    .expect("version command");
    committed(&Ok(exec));
    out
}

async fn scan(fx: &Fx, key: &str, template_id: Option<Uuid>, as_of: &str) -> serde_json::Value {
    let exec = service::scan_recurring(
        &fx.harness.registry,
        &fx.owner_ctx,
        key,
        RecurringScanSpec {
            template_id,
            as_of: d(as_of),
            enqueue: true,
        },
    )
    .await
    .expect("scan command");
    committed(&Ok(exec))
}

async fn generate(
    fx: &Fx,
    key: &str,
    template_id: Uuid,
    occurrence_key: Option<String>,
) -> serde_json::Value {
    let exec = service::generate_occurrence_cmd(
        &fx.harness.registry,
        &fx.owner_ctx,
        key,
        OccurrenceGenerateSpec {
            template_id,
            occurrence_key,
        },
    )
    .await
    .expect("generate command");
    committed(&Ok(exec))
}

// ===========================================================================
// 1. HARD budget — racing commitments serialize; exactly one wins.
// ===========================================================================

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn racing_commitments_cannot_overspend_hard_budget() {
    let Some(fx) = fixture("proj-race").await else {
        eprintln!("skip: docker unavailable");
        return;
    };
    let fx = Arc::new(fx);

    let project = create_project(&fx, "pr-race", "PR-RACE").await;
    let project_id = uuid_of(&project, "project_id");
    let budget = create_budget(&fx, "b-race", project_id, "HARD", "1000").await;
    let budget_id = uuid_of(&budget, "budget_id");

    let c1 = create_commitment(&fx, "c-race-1", project_id, budget_id, "600").await;
    let c2 = create_commitment(&fx, "c-race-2", project_id, budget_id, "600").await;
    let (c1_id, c1_v) = (uuid_of(&c1, "commitment_id"), ver(&c1));
    let (c2_id, c2_v) = (uuid_of(&c2, "commitment_id"), ver(&c2));
    submit(&fx, "s-race-1", c1_id, c1_v).await;
    submit(&fx, "s-race-2", c2_id, c2_v).await;

    let gate = Arc::new(RaceGate::new(2));
    let fx1 = fx.clone();
    let fx2 = fx.clone();
    let g1 = gate.clone();
    let g2 = gate.clone();
    let t1 = tokio::spawn(async move {
        g1.wait().await;
        commit(&fx1, "commit-race-1", c1_id, c1_v + 1).await
    });
    let t2 = tokio::spawn(async move {
        g2.wait().await;
        commit(&fx2, "commit-race-2", c2_id, c2_v + 1).await
    });
    let r1 = t1.await.expect("racer 1");
    let r2 = t2.await.expect("racer 2");

    let outcomes = [r1, r2];
    let committed_n = outcomes
        .iter()
        .filter(|r| matches!(r, Ok(Execution::Committed { receipt, .. }) if receipt.state.as_str() == "SUCCEEDED"))
        .count();
    assert_eq!(
        committed_n, 1,
        "exactly one racing commit may succeed: {outcomes:?}"
    );

    let headroom = query_value(
        &fx,
        &format!(
            "SELECT (limit_amount - reserved - committed - accrued - invoiced - paid)::text AS v \
             FROM {} WHERE budget_id = '{budget_id}'",
            fx.tenant.table("proj_budgets")
        ),
    )
    .await
    .expect("headroom");
    assert_eq!(headroom, "400.0000", "losing commit must not draw");

    let denied = count_where(
        &fx,
        "proj_commitment_events",
        "WHERE kind = 'BUDGET_DENIED'",
    )
    .await;
    assert_eq!(denied, 1, "the losing commitment records BUDGET_DENIED");
}

// ===========================================================================
// 2. SOFT budget — overspend draws + reports negative headroom.
// ===========================================================================

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn soft_budget_reports_overspend() {
    let Some(fx) = fixture("proj-soft").await else {
        eprintln!("skip: docker unavailable");
        return;
    };
    let project = create_project(&fx, "pr-soft", "PR-SOFT").await;
    let project_id = uuid_of(&project, "project_id");
    let budget = create_budget(&fx, "b-soft", project_id, "SOFT", "100").await;
    let budget_id = uuid_of(&budget, "budget_id");

    for i in 0..2 {
        let c = create_commitment(&fx, &format!("c-soft-{i}"), project_id, budget_id, "80").await;
        let cid = uuid_of(&c, "commitment_id");
        let cv = ver(&c);
        submit(&fx, &format!("s-soft-{i}"), cid, cv).await;
        let exec = commit(&fx, &format!("commit-soft-{i}"), cid, cv + 1).await;
        committed(&exec);
    }
    let headroom = query_value(
        &fx,
        &format!(
            "SELECT (limit_amount - committed)::text AS v FROM {} WHERE budget_id = '{budget_id}'",
            fx.tenant.table("proj_budgets")
        ),
    )
    .await
    .expect("headroom");
    assert_eq!(
        headroom, "-60.0000",
        "SOFT overspend is reported, not rejected"
    );
}

// ===========================================================================
// 3. Time is not money until priced under an APPROVED version; write-once.
// ===========================================================================

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unpriced_time_carries_no_money() {
    let Some(fx) = fixture("proj-time").await else {
        eprintln!("skip: docker unavailable");
        return;
    };
    let project = create_project(&fx, "pr-time", "PR-TIME").await;
    let project_id = uuid_of(&project, "project_id");
    let (profile_id, _) = create_rate_profile(&fx, "rp-time", "Consulting").await;
    approved_rate_version(&fx, "rv-time", profile_id, "2026-01-01", "CONSULT", "150").await;

    // An unpriced DRAFT row — no money columns at all.
    let exec = service::create_time(
        &fx.harness.registry,
        &fx.owner_ctx,
        "t-1",
        TimeEntryCreateSpec {
            project_id,
            cost_center_id: None,
            worker_principal_id: Uuid::new_v4(),
            worker_kind: "USER".into(),
            rate_key: "CONSULT".into(),
            work_date: d("2026-02-10"),
            hours: money("8"),
            classification: "BILLABLE".into(),
            memo: Some("design workshop".into()),
        },
    )
    .await
    .expect("time command");
    let entry = committed(&Ok(exec));
    let entry_id = uuid_of(&entry, "time_entry_id");
    assert_eq!(entry["priced_amount"], serde_json::Value::Null);
    assert_eq!(entry["rate_version_id"], serde_json::Value::Null);

    // Pricing a DRAFT entry is refused (must be APPROVED first).
    let denied = service::price_time(
        &fx.harness.registry,
        &fx.owner_ctx,
        "t-1-price-early",
        TimeEntryPriceSpec {
            time_entry_id: entry_id,
            rate_profile_id: Some(profile_id),
            expected_version: ver(&entry),
        },
    )
    .await;
    assert!(failed(&denied).is_some(), "draft entry must not price");

    committed(
        &service::transition_time(
            &fx.harness.registry,
            &fx.owner_ctx,
            "t-1-approve",
            TimeEntryTransitionSpec {
                time_entry_id: entry_id,
                transition: "APPROVE".into(),
                expected_version: ver(&entry),
            },
        )
        .await,
    );
    let exec = service::price_time(
        &fx.harness.registry,
        &fx.owner_ctx,
        "t-1-price",
        TimeEntryPriceSpec {
            time_entry_id: entry_id,
            rate_profile_id: Some(profile_id),
            expected_version: ver(&entry) + 1,
        },
    )
    .await
    .expect("price command");
    let priced = committed(&Ok(exec));
    assert_eq!(
        priced["time_entry"]["priced_amount"].as_str().unwrap(),
        "1200.0000"
    );
    assert_eq!(
        priced["time_entry"]["unit_price"].as_str().unwrap(),
        "150.0000"
    );
    assert_eq!(priced["time_entry"]["rate_version_no"].as_i64().unwrap(), 1);

    // The priced columns are write-once — a second stamp must fail at
    // the row guard, never silently reprice.
    let reprice = service::price_time(
        &fx.harness.registry,
        &fx.owner_ctx,
        "t-1-reprice",
        TimeEntryPriceSpec {
            time_entry_id: entry_id,
            rate_profile_id: Some(profile_id),
            expected_version: ver(&priced),
        },
    )
    .await;
    assert!(failed(&reprice).is_some(), "priced columns are write-once");
}

// ===========================================================================
// 4. Retried generation converges — occurrence-key dedupe, no twin draft.
// ===========================================================================

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn retried_occurrence_generates_no_duplicate_invoice() {
    let Some(fx) = fixture("proj-recur").await else {
        eprintln!("skip: docker unavailable");
        return;
    };
    let t = create_template(
        &fx,
        "tmpl-dup",
        None,
        "DRAFT",
        serde_json::json!({"kind": "FIXED", "amount": "250.0000"}),
    )
    .await;
    let template_id = uuid_of(&t, "template_id");

    let scan_out = scan(&fx, "scan-dup", Some(template_id), "2026-01-31").await;
    assert_eq!(scan_out["occurrences_materialized"].as_i64().unwrap(), 1);

    let g1 = generate(&fx, "gen-1", template_id, Some("2026-01-01".into())).await;
    let occ = &g1["occurrence"];
    let occ_id = uuid_of(occ, "occurrence_id");
    let header1 = occ["draft_header_id"].as_str().unwrap().to_string();
    assert!(!g1["converged"].as_bool().unwrap());

    // A retried job replays the SAME generation — converges, no twin.
    let g2 = generate(&fx, "gen-2", template_id, Some("2026-01-01".into())).await;
    assert!(g2["converged"].as_bool().unwrap());
    assert_eq!(
        g2["occurrence"]["draft_header_id"].as_str().unwrap(),
        header1
    );

    let headers = count_where(
        &fx,
        "commercial_headers_v2",
        "WHERE entity_id IS NOT NULL AND memo LIKE '%2026-01%'",
    )
    .await;
    assert_eq!(headers, 1, "retry must not mint a second draft");
    let occurrences = count_where(
        &fx,
        "proj_recur_occurrences",
        &format!("WHERE template_id = '{template_id}'"),
    )
    .await;
    assert_eq!(occurrences, 1);
    let _ = occ_id;
}

// ===========================================================================
// 5. Template versions apply prospectively only.
// ===========================================================================

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn template_change_applies_prospectively() {
    let Some(fx) = fixture("proj-version").await else {
        eprintln!("skip: docker unavailable");
        return;
    };
    let t = create_template(
        &fx,
        "tmpl-ver",
        None,
        "DRAFT",
        serde_json::json!({"kind": "FIXED", "amount": "100.0000"}),
    )
    .await;
    let template_id = uuid_of(&t, "template_id");
    let t_ver = ver(&t);

    scan(&fx, "scan-v1", Some(template_id), "2026-01-31").await;
    let g1 = generate(&fx, "gen-v1", template_id, Some("2026-01-01".into())).await;
    assert_eq!(
        g1["occurrence"]["expected_amount"].as_str().unwrap(),
        "100.0000"
    );
    assert_eq!(g1["occurrence"]["template_version_no"].as_i64().unwrap(), 1);

    // v2 effective 2026-02-01 at 200 — must not touch the January draft.
    let exec = service::add_template_version(
        &fx.harness.registry,
        &fx.owner_ctx,
        "ver-2",
        TemplateVersionSpec {
            template_id,
            effective_from: d("2026-02-01"),
            spec: serde_json::json!({"kind": "FIXED", "amount": "200.0000"}),
        },
    )
    .await
    .expect("version command");
    committed(&Ok(exec));

    scan(&fx, "scan-v2", Some(template_id), "2026-02-28").await;
    let g2 = generate(&fx, "gen-v2", template_id, Some("2026-02-01".into())).await;
    assert_eq!(
        g2["occurrence"]["expected_amount"].as_str().unwrap(),
        "200.0000"
    );
    assert_eq!(g2["occurrence"]["template_version_no"].as_i64().unwrap(), 2);

    let jan_amount = query_value(
        &fx,
        &format!(
            "SELECT expected_amount::text AS v FROM {} WHERE occurrence_key = '2026-01-01'",
            fx.tenant.table("proj_recur_occurrences")
        ),
    )
    .await
    .unwrap();
    assert_eq!(jan_amount, "100.0000", "generated history is immutable");
    let _ = t_ver;
}

// ===========================================================================
// 6. P&L separates posted / committed / forecast — never blended.
// ===========================================================================

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pnl_separates_posted_committed_forecast() {
    let Some(fx) = fixture("proj-pnl").await else {
        eprintln!("skip: docker unavailable");
        return;
    };
    let project = create_project(&fx, "pr-pnl", "PR-PNL").await;
    let project_id = uuid_of(&project, "project_id");
    let budget = create_budget(&fx, "b-pnl", project_id, "HARD", "10000").await;
    let budget_id = uuid_of(&budget, "budget_id");

    // Committed bucket: one open commitment of 600.
    let c = create_commitment(&fx, "c-pnl", project_id, budget_id, "600").await;
    let cid = uuid_of(&c, "commitment_id");
    let cv = ver(&c);
    submit(&fx, "s-pnl", cid, cv).await;
    committed(&commit(&fx, "commit-pnl", cid, cv + 1).await);

    // Posted bucket: an ISSUED invoice generated by the recurring lane.
    committed(
        &docs::upsert_series(
            &fx.harness.registry,
            &fx.owner_ctx,
            "series-inv",
            dty::SeriesUpsertSpec {
                kind: dty::DocumentKind::Invoice,
                code: "INV".into(),
                label: "INV series".into(),
                prefix: "INV-2026-".into(),
                fiscal_profile: dty::FiscalProfile::Strict,
                numbering_scope: dty::NumberingScope::Continuous,
                next_number_start: 1,
                requires_approval: false,
                is_active: true,
            },
        )
        .await
        .map_err(|e| ProjectsError::forbidden(format!("series:{e:?}"))),
    );
    let t = create_template(
        &fx,
        "tmpl-pnl",
        Some(project_id),
        "DRAFT",
        serde_json::json!({"kind": "FIXED", "amount": "500.0000"}),
    )
    .await;
    let template_id = uuid_of(&t, "template_id");
    scan(&fx, "scan-pnl", Some(template_id), "2026-01-31").await;
    let g = generate(&fx, "gen-pnl", template_id, Some("2026-01-01".into())).await;
    let header_id: Uuid = g["occurrence"]["draft_header_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    committed_doc(
        docs::issue_document(
            &fx.harness.registry,
            &fx.owner_ctx,
            "issue-pnl",
            dty::IssueSpec {
                header_id,
                expected_version: 1,
                series_id: None,
                book_id: Some(fx.book_id),
                accounting_date: d("2026-01-31"),
                issue_date: None,
                approval_id: None,
                rate_version_id: None,
            },
        )
        .await,
    );

    let exec = service::project_pnl(
        &fx.harness.registry,
        &fx.owner_ctx,
        "pnl-1",
        project_id,
        d("2026-03-31"),
    )
    .await
    .expect("pnl command");
    let pnl = committed(&Ok(exec));

    assert_eq!(
        pnl["pnl"]["posted"]["revenue"].as_str().unwrap(),
        "500.0000"
    );
    assert_eq!(
        pnl["pnl"]["committed"]["open_commitments"]
            .as_str()
            .unwrap(),
        "600.0000"
    );
    let forecast: Decimal = pnl["pnl"]["forecast"]["recurring_expected"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    assert!(
        forecast > Decimal::ZERO,
        "forecast bucket must report future periods"
    );
    // The three buckets are separately labeled — never a blended total.
    assert!(pnl["pnl"].get("total").is_none() || pnl["pnl"]["total"].is_null());
}

// ===========================================================================
// 7. APPROVAL_INTENT mode — a bound P10 approval per occurrence.
// ===========================================================================

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn approval_intent_occurrence_creates_bound_approval() {
    let Some(fx) = fixture("proj-intent").await else {
        eprintln!("skip: docker unavailable");
        return;
    };
    let t = create_template(
        &fx,
        "tmpl-intent",
        None,
        "APPROVAL_INTENT",
        serde_json::json!({"kind": "FIXED", "amount": "900.0000"}),
    )
    .await;
    let template_id = uuid_of(&t, "template_id");
    scan(&fx, "scan-intent", Some(template_id), "2026-01-31").await;
    let g = generate(&fx, "gen-intent", template_id, Some("2026-01-01".into())).await;
    let approval_id = g["occurrence"]["approval_id"]
        .as_str()
        .expect("bound approval");

    let state = query_value(
        &fx,
        &format!(
            "SELECT state::text AS v FROM {} WHERE approval_id = '{approval_id}'",
            fx.tenant.table("approvals")
        ),
    )
    .await
    .unwrap();
    assert_eq!(state, "REQUESTED");
    let operation = query_value(
        &fx,
        &format!(
            "SELECT operation::text AS v FROM {} WHERE approval_id = '{approval_id}'",
            fx.tenant.table("approvals")
        ),
    )
    .await
    .unwrap();
    assert_eq!(operation, "projects.recurring.issue");
    // No draft under APPROVAL_INTENT — the intent IS the deliverable.
    assert!(g["occurrence"]["draft_header_id"].is_null());
}

// ===========================================================================
// 8. Missed occurrences are visible and repairable.
// ===========================================================================

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn missed_occurrences_visible_and_repairable() {
    let Some(fx) = fixture("proj-repair").await else {
        eprintln!("skip: docker unavailable");
        return;
    };
    let t = create_template(
        &fx,
        "tmpl-repair",
        None,
        "DRAFT",
        serde_json::json!({"kind": "FIXED", "amount": "75.0000"}),
    )
    .await;
    let template_id = uuid_of(&t, "template_id");
    scan(&fx, "scan-rep", Some(template_id), "2026-01-31").await;

    let occ_id: Uuid = query_value(
        &fx,
        &format!(
            "SELECT occurrence_id::text AS v FROM {} WHERE template_id = '{template_id}'",
            fx.tenant.table("proj_recur_occurrences")
        ),
    )
    .await
    .unwrap()
    .parse()
    .unwrap();

    // Mark FAILED at the row level — the durable surface a job failure
    // leaves (the job handler writes the same state).
    let pool = fx.harness.pool_conn().await;
    pool.execute_unprepared(&format!(
        "UPDATE {} SET state = 'FAILED', failure_reason = 'synthetic', \
         row_version = row_version + 1 WHERE occurrence_id = '{occ_id}'",
        fx.tenant.table("proj_recur_occurrences")
    ))
    .await
    .unwrap();

    let exec = service::repair_occurrence(
        &fx.harness.registry,
        &fx.owner_ctx,
        "repair-1",
        OccurrenceRepairSpec {
            template_id,
            occurrence_key: "2026-01-01".into(),
        },
    )
    .await
    .expect("repair command");
    let r = committed(&Ok(exec));
    assert_eq!(r["occurrence"]["state"].as_str().unwrap(), "PENDING");

    // Repaired occurrence regenerates normally.
    let g = generate(&fx, "gen-repaired", template_id, Some("2026-01-01".into())).await;
    assert_eq!(g["occurrence"]["state"].as_str().unwrap(), "GENERATED");
}

// ===========================================================================
// 9. MANUAL renewal parks the template at term end (work item, no auto-run).
// ===========================================================================

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn manual_renewal_parks_template_at_term() {
    let Some(fx) = fixture("proj-renew").await else {
        eprintln!("skip: docker unavailable");
        return;
    };
    let exec = service::create_template(
        &fx.harness.registry,
        &fx.owner_ctx,
        "tmpl-manual",
        TemplateCreateSpec {
            code: "tmpl-manual".into(),
            book_id: fx.book_id,
            project_id: None,
            party_id: fx.customer_id,
            document_kind: "INVOICE".into(),
            generation_mode: "DRAFT".into(),
            currency: "USD".into(),
            frequency: "MONTHLY".into(),
            start_date: d("2026-01-01"),
            end_date: None,
            cycles_total: Some(1),
            renewal: "MANUAL".into(),
            renewal_cycles: Some(6),
            max_renewals: Some(1),
            spec: serde_json::json!({"kind": "FIXED", "amount": "50.0000"}),
        },
    )
    .await
    .expect("template command");
    let t = committed(&Ok(exec));
    let template_id = uuid_of(&t, "template_id");

    let scan_out = scan(&fx, "scan-manual", Some(template_id), "2026-03-31").await;
    assert_eq!(scan_out["occurrences_materialized"].as_i64().unwrap(), 1);

    let lifecycle = query_value(
        &fx,
        &format!(
            "SELECT lifecycle::text AS v FROM {} WHERE template_id = '{template_id}'",
            fx.tenant.table("proj_recur_templates")
        ),
    )
    .await
    .unwrap();
    assert_eq!(lifecycle, "SUSPENDED", "MANUAL renewal parks the template");

    let items = count_where(
        &fx,
        "work_items",
        "WHERE item_type = 'projects.renewal_blocked'",
    )
    .await;
    assert_eq!(items, 1, "manual renewal stages a WorkItem");
}

// ===========================================================================
// 10. WIP — evaluation is a labeled row; recognition consumes a bound approval.
// ===========================================================================

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn wip_evaluation_and_gated_recognition() {
    let Some(fx) = fixture("proj-wip").await else {
        eprintln!("skip: docker unavailable");
        return;
    };
    let project = create_project(&fx, "pr-wip", "PR-WIP").await;
    let project_id = uuid_of(&project, "project_id");

    // Approved cost of 400 on the project.
    let ce = service::create_cost(
        &fx.harness.registry,
        &fx.owner_ctx,
        "cost-wip",
        CostEntryCreateSpec {
            project_id,
            cost_center_id: None,
            supplier_party_id: Some(fx.vendor_id),
            entry_date: d("2026-02-10"),
            description: "contractor".into(),
            currency: "USD".into(),
            amount: money("400"),
            classification: "BILLABLE".into(),
            dedupe_key: "cost-wip".into(),
        },
    )
    .await
    .expect("cost command");
    let ce_r = committed(&Ok(ce));
    committed(
        &service::transition_cost(
            &fx.harness.registry,
            &fx.owner_ctx,
            "cost-wip-approve",
            CostEntryTransitionSpec {
                cost_entry_id: uuid_of(&ce_r, "cost_entry_id"),
                transition: "APPROVE".into(),
                expected_version: ver(&ce_r),
            },
        )
        .await,
    );

    let pe = service::create_wip_policy(
        &fx.harness.registry,
        &fx.owner_ctx,
        "wip-pol",
        WipPolicyCreateSpec {
            code: "AT-COST".into(),
            name: "At cost".into(),
            method: "AT_COST".into(),
        },
    )
    .await
    .expect("wip policy command");
    let policy = committed(&Ok(pe));
    let policy_id = uuid_of(&policy, "policy_id");

    let ee = service::evaluate_wip(
        &fx.harness.registry,
        &fx.owner_ctx,
        "wip-eval",
        WipEvaluateSpec {
            project_id,
            policy_id,
            as_of: d("2026-02-28"),
        },
    )
    .await
    .expect("evaluate command");
    let eval = committed(&Ok(ee));
    assert_eq!(eval["evaluation"]["kind"].as_str().unwrap(), "EVALUATION");
    assert_eq!(
        eval["evaluation"]["wip_amount"].as_str().unwrap(),
        "400.0000"
    );
    assert_eq!(
        eval["evaluation"]["cost_total"].as_str().unwrap(),
        "400.0000"
    );

    // Recognition requires a bound approval — bare recognize is denied.
    let no_approval = service::recognize_wip(
        &fx.harness.registry,
        &fx.owner_ctx,
        "wip-rec-bare",
        WipRecognizeSpec {
            project_id,
            policy_id,
            as_of: d("2026-02-28"),
            approval_id: Uuid::new_v4(),
        },
    )
    .await;
    assert!(failed(&no_approval).is_some(), "unbound approval must fail");

    // Bound path: request → decide → recognize.
    let re = service::request_wip_recognition(
        &fx.harness.registry,
        &fx.owner_ctx,
        "wip-rec-req",
        uuid_of(&eval["evaluation"], "evaluation_id"),
    )
    .await
    .expect("recognition request");
    let req = committed(&Ok(re));
    let approval_id = uuid_of(&req, "approval_id");

    core_lib::finance::workflow::service::decide_approval(
        &fx.harness.registry,
        &fx.approver_ctx,
        "wip-rec-decide",
        approval_id,
        ApprovalStepDecision::Approve,
        Some("reviewed".into()),
    )
    .await
    .expect("approve");

    let ok = service::recognize_wip(
        &fx.harness.registry,
        &fx.owner_ctx,
        "wip-rec",
        WipRecognizeSpec {
            project_id,
            policy_id,
            as_of: d("2026-02-28"),
            approval_id,
        },
    )
    .await
    .expect("recognize command");
    let rec = committed(&Ok(ok));
    assert_eq!(rec["recognition"]["kind"].as_str().unwrap(), "RECOGNITION");
    assert_eq!(
        rec["recognition"]["recognizes_evaluation_id"]
            .as_str()
            .unwrap(),
        eval["evaluation"]["evaluation_id"].as_str().unwrap()
    );
    // Billable ≠ revenue: the recognition is a labeled row only — no
    // commercial document was minted by the WIP path.
    assert_eq!(
        count_where(&fx, "commercial_headers_v2", "WHERE entity_id IS NOT NULL").await,
        0
    );
}

// ===========================================================================
// 11. Allocation run distributes the pool exactly — deterministic rounding.
// ===========================================================================

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn allocation_run_distributes_pool_exactly() {
    let Some(fx) = fixture("proj-alloc").await else {
        eprintln!("skip: docker unavailable");
        return;
    };
    let p1 = create_project(&fx, "pr-a1", "PR-A1").await;
    let p2 = create_project(&fx, "pr-a2", "PR-A2").await;
    let exec = service::create_driver(
        &fx.harness.registry,
        &fx.owner_ctx,
        "drv-1",
        DriverCreateSpec {
            code: "SPLIT".into(),
            name: "50/50".into(),
            spec: serde_json::json!({
                "targets": [
                    {"project_id": uuid_of(&p1, "project_id").to_string(), "weight": "0.5"},
                    {"project_id": uuid_of(&p2, "project_id").to_string(), "weight": "0.5"}
                ]
            }),
        },
    )
    .await
    .expect("driver command");
    let driver = committed(&Ok(exec));
    let driver_id = uuid_of(&driver, "driver_id");

    let run = service::run_allocation(
        &fx.harness.registry,
        &fx.owner_ctx,
        "alloc-1",
        AllocationRunSpec {
            driver_id,
            pool_amount: money("101.0001"),
            currency: "USD".into(),
            source_ref: "feb-overhead".into(),
            as_of: d("2026-02-28"),
        },
    )
    .await
    .expect("run command");
    let r = committed(&Ok(run));
    let lines = r["allocation"]["lines"].as_array().expect("lines");
    assert_eq!(lines.len(), 2);
    let sum: Decimal = lines
        .iter()
        .map(|l| l["amount"].as_str().unwrap().parse::<Decimal>().unwrap())
        .sum();
    assert_eq!(sum, money("101.0001"), "lines must sum to the pool exactly");

    // Same source_ref is idempotent — a rerun converges on the row.
    let rerun = service::run_allocation(
        &fx.harness.registry,
        &fx.owner_ctx,
        "alloc-1-retry",
        AllocationRunSpec {
            driver_id,
            pool_amount: money("101.0001"),
            currency: "USD".into(),
            source_ref: "feb-overhead".into(),
            as_of: d("2026-02-28"),
        },
    )
    .await
    .expect("rerun command");
    let r2 = committed(&Ok(rerun));
    assert_eq!(
        r["allocation"]["allocation_id"],
        r2["allocation"]["allocation_id"]
    );
}

// ===========================================================================
// 12. Privacy — worker-level detail requires audit:read.
// ===========================================================================

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn privacy_gates_worker_breakdown() {
    let Some(fx) = fixture("proj-privacy").await else {
        eprintln!("skip: docker unavailable");
        return;
    };
    let project = create_project(&fx, "pr-priv", "PR-PRIV").await;
    let project_id = uuid_of(&project, "project_id");
    service::create_time(
        &fx.harness.registry,
        &fx.owner_ctx,
        "t-priv",
        TimeEntryCreateSpec {
            project_id,
            cost_center_id: None,
            worker_principal_id: Uuid::new_v4(),
            worker_kind: "USER".into(),
            rate_key: "CONSULT".into(),
            work_date: d("2026-02-10"),
            hours: money("4"),
            classification: "NON_BILLABLE".into(),
            memo: None,
        },
    )
    .await
    .expect("time command");

    let denied = service::worker_breakdown(
        &fx.harness.registry,
        &fx.restricted_ctx,
        "wb-denied",
        project_id,
    )
    .await;
    assert!(denied.is_err(), "audit:read must gate worker detail");

    let exec = service::worker_breakdown(&fx.harness.registry, &fx.owner_ctx, "wb-ok", project_id)
        .await
        .expect("breakdown command");
    let r = committed(&Ok(exec));
    assert_eq!(r["workers"].as_array().unwrap().len(), 1);
}

// ===========================================================================
// 13. Commitment release restores budget headroom.
// ===========================================================================

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn commitment_release_restores_headroom() {
    let Some(fx) = fixture("proj-release").await else {
        eprintln!("skip: docker unavailable");
        return;
    };
    let project = create_project(&fx, "pr-rel", "PR-REL").await;
    let project_id = uuid_of(&project, "project_id");
    let budget = create_budget(&fx, "b-rel", project_id, "HARD", "500").await;
    let budget_id = uuid_of(&budget, "budget_id");
    let c = create_commitment(&fx, "c-rel", project_id, budget_id, "200").await;
    let cid = uuid_of(&c, "commitment_id");
    let cv = ver(&c);
    submit(&fx, "s-rel", cid, cv).await;
    committed(&commit(&fx, "commit-rel", cid, cv + 1).await);

    // Release the full amount — headroom returns and the commitment
    // lands RELEASED with a released-counter event.
    let exec = service::release_commitment(
        &fx.harness.registry,
        &fx.owner_ctx,
        "rel-1",
        CommitmentReleaseSpec {
            commitment_id: cid,
            amount: None,
            expected_version: cv + 2,
        },
    )
    .await
    .expect("release command");
    let r = committed(&Ok(exec));
    assert_eq!(r["commitment"]["lifecycle"].as_str().unwrap(), "RELEASED");
    let headroom = query_value(
        &fx,
        &format!(
            "SELECT (limit_amount - committed)::text AS v FROM {} WHERE budget_id = '{budget_id}'",
            fx.tenant.table("proj_budgets")
        ),
    )
    .await
    .unwrap();
    assert_eq!(headroom, "500.0000");
}
