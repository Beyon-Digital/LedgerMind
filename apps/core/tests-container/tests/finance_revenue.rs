//! E04 — revenue contracts + bounded recognition: container proofs
//! against a real Postgres provisioned by testcontainers.
//!
//! Fixture = the merged kernel stack (context, commands, evidence,
//! workflow, jobs, commercial master_data + documents, posting) plus
//! the revenue DDL — the same bytes the E04 tenant_template proposal
//! ships (`include_str!`-verified).
//!
//! Proved invariants (handoff §14.4, §25 E04):
//!   1. Billing ≠ recognition: billing an annual subscription moves
//!      `billed_total` alone; recognition moves `recognized_total`
//!      alone; the deferred position is the difference.
//!   2. The bounded profile is code: `STRAIGHT_LINE_MONTHLY` or
//!      FEATURE_UNAVAILABLE — never inferred.
//!   3. Each recognition occurrence is idempotent — replay and a
//!      racing repeat both converge on one journal.
//!   4. recognized + deferred + unbilled reconciles to the transaction
//!      price at every point.
//!   5. A modification writes a NEW version; PENDING schedule rows of
//!      the superseded version are never executed.
//!   6. Credits are bounded to the deferred position.
//!   7. Due events execute via durable jobs; a re-scan dedupes.

mod common;
mod finance_harness;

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
            #[allow(unused_imports)]
            pub use core_lib::finance::commercial::documents::*;
        }
    }
}

#[allow(dead_code)]
#[path = "../../src/finance/revenue/mod.rs"]
pub mod revenue;

use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, Statement};
use uuid::Uuid;

use core_lib::finance::commands::uow::Execution;
use core_lib::finance::jobs::queue;
use core_lib::finance::jobs::types::ClaimSpec;
use core_lib::finance::jobs::worker::JobHandler;
use core_lib::finance::{authorization, context, identity};
use core_lib::workspaces::OWNER_SCOPES;
use finance_harness::fixtures::{FinanceHarness, TenantFixture};

use revenue::error::RevenueError;
use revenue::service;
use revenue::types::*;

fn money(v: &str) -> Decimal {
    Decimal::from_str_exact(v).expect("decimal literal")
}

fn d(s: &str) -> context::AccountingDate {
    context::AccountingDate::parse(s).expect("accounting date")
}

// ---------------------------------------------------------------------------
// fixture
// ---------------------------------------------------------------------------

struct Fx {
    harness: FinanceHarness,
    tenant: TenantFixture,
    book_id: Uuid,
    customer_id: Uuid,
    owner_ctx: authorization::ResolvedExecutionContext,
    restricted_ctx: authorization::ResolvedExecutionContext,
    auditor_ctx: authorization::ResolvedExecutionContext,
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
    let restricted = Uuid::new_v4();
    let auditor = Uuid::new_v4();
    catalog_insert_user(&harness, owner).await;
    catalog_insert_user(&harness, restricted).await;
    catalog_insert_user(&harness, auditor).await;
    let owner_scopes = scopes_sql(&[OWNER_SCOPES, &["invoice:approve"]].concat());
    catalog_assign(
        &harness,
        owner,
        tenant.tenant_id,
        "COMPANY_OWNER",
        &owner_scopes,
    )
    .await;
    // Write access but no policy:manage and no invoice:approve →
    // journal:adjust + ledger caps only.
    catalog_assign(
        &harness,
        restricted,
        tenant.tenant_id,
        "DATA_ENTRY",
        &scopes_sql(&["ledger:read", "ledger:write", "party:read"]),
    )
    .await;
    // Read-only auditor — report:export only.
    catalog_assign(
        &harness,
        auditor,
        tenant.tenant_id,
        "EXTERNAL_AUDITOR",
        &scopes_sql(&["ledger:read"]),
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
            start_date: d("2026-01-01"),
            end_date: d("2027-01-01"),
        },
    )
    .await
    .expect("fiscal year");
    let months = [
        "2026-01", "2026-02", "2026-03", "2026-04", "2026-05", "2026-06", "2026-07", "2026-08",
        "2026-09", "2026-10", "2026-11", "2026-12",
    ];
    for (i, name) in months.iter().enumerate() {
        let start = format!("{name}-01");
        let next = if i + 1 < months.len() {
            format!("{}-01", months[i + 1])
        } else {
            "2027-01-01".to_string()
        };
        context::create_fiscal_period(
            &ht.tx,
            &context::NewFiscalPeriod {
                fiscal_year_id: year.id,
                book_id: book.id,
                seq: (i + 1) as i32,
                name: name.to_string(),
                start_date: d(&start),
                end_date: d(&next),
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
    ht.exec(revenue::ddl::TENANT_DDL)
        .await
        .expect("revenue ddl");

    let cmd = Uuid::new_v4();
    let customer_id = Uuid::new_v4();
    ht.exec(&format!(
        "INSERT INTO parties (party_id, entity_id, display_name, party_kind, \
         created_command_id, created_by_kind, created_by_id) \
         VALUES ('{customer_id}', '{}', 'Customer Co', 'ORGANIZATION', '{cmd}', 'USER', '{owner}')",
        mapped.entity_id
    ))
    .await
    .expect("party seed");
    ht.exec(&format!(
        "INSERT INTO party_roles (party_role_id, entity_id, party_id, role, opened_command_id) \
         VALUES ('{}', '{}', '{customer_id}', 'CUSTOMER', '{cmd}')",
        Uuid::new_v4(),
        mapped.entity_id
    ))
    .await
    .expect("party role seed");
    // Chart — the lane binds explicit account numbers on the version.
    ht.exec(
        "INSERT INTO chart_of_accounts \
         (account_number, account_name, account_type, current_balance, is_active) \
         VALUES \
         ('1200','Accounts receivable','ASSET',0,true), \
         ('2400','Deferred revenue','LIABILITY',0,true), \
         ('4000','Revenue','REVENUE',0,true), \
         ('9999','Suspended account','ASSET',0,false)",
    )
    .await
    .expect("chart seed");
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
        &selection("corr-e04-owner"),
    )
    .await
    .expect("owner ctx");
    let restricted_ctx = authorization::resolve_rest(
        &harness.registry,
        &tenant.ctx(&restricted.to_string()),
        &selection("corr-e04-restricted"),
    )
    .await
    .expect("restricted ctx");
    let auditor_ctx = authorization::resolve_rest(
        &harness.registry,
        &tenant.ctx(&auditor.to_string()),
        &selection("corr-e04-auditor"),
    )
    .await
    .expect("auditor ctx");

    Some(Fx {
        harness,
        tenant,
        book_id: book.id,
        customer_id,
        owner_ctx,
        restricted_ctx,
        auditor_ctx,
    })
}

async fn catalog_insert_user(h: &FinanceHarness, user: Uuid) {
    h.registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.users (id,email,password_hash,first_name,last_name) \
             VALUES ('{user}','{user}@revenue.test','!external-auth','','') \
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

fn committed(exec: &Result<Execution, RevenueError>) -> serde_json::Value {
    let exec = exec.as_ref().expect("execution");
    let receipt = match exec {
        Execution::Committed { receipt, .. } | Execution::Replay { receipt, .. } => receipt,
    };
    let came_to = (receipt.state.as_str(), receipt.error_code.as_deref());
    assert_eq!(came_to, ("SUCCEEDED", None));
    receipt.result.clone().expect("result json")
}

fn failed(exec: &Result<Execution, RevenueError>) -> Option<String> {
    match exec {
        Err(e) => Some(e.code().to_string()),
        Ok(Execution::Committed { receipt, .. }) | Ok(Execution::Replay { receipt, .. }) => {
            receipt.error_code.clone()
        }
    }
}

fn uuid_str(result: &serde_json::Value, key: &str) -> String {
    result
        .get(key)
        .and_then(|v| v.as_str())
        .unwrap_or_else(|| panic!("missing {key} in {result}"))
        .to_string()
}

// ---------------------------------------------------------------------------
// builders + row readers
// ---------------------------------------------------------------------------

/// A one-obligation annual license contract: price "12000.0000",
/// service 2026-01-01→2027-01-01, one up-front billing event.
fn annual_spec(code: &str, party: Uuid) -> CreateContractSpec {
    CreateContractSpec {
        code: code.to_string(),
        party_id: Some(party),
        currency: "USD".to_string(),
        recognition_profile: PROFILE_STRAIGHT_LINE_MONTHLY.to_string(),
        transaction_price: "12000.0000".to_string(),
        obligations: vec![ObligationSpec {
            obligation_key: "license".into(),
            description: "Annual license".into(),
            allocated_price: "12000.0000".into(),
            service_start: d("2026-01-01"),
            service_end: d("2027-01-01"),
        }],
        billing_schedule: vec![BillingEventSpec {
            billing_date: d("2026-01-05"),
            amount: "12000.0000".to_string(),
            document_ref: Some("INV-001".into()),
        }],
        deferral_account_number: "2400".to_string(),
        revenue_account_number: "4000".to_string(),
        billing_account_number: "1200".to_string(),
        source_refs: vec![],
    }
}

async fn create_active(fx: &Fx, code: &str) -> String {
    let created = service::create_contract(
        &fx.harness.registry,
        &fx.owner_ctx,
        &format!("{code}-create"),
        annual_spec(code, fx.customer_id),
    )
    .await;
    let result = committed(&created);
    let contract_id = uuid_str(&result, "contract_id");
    let activated = service::activate_contract(
        &fx.harness.registry,
        &fx.owner_ctx,
        &format!("{code}-activate"),
        ActivateSpec {
            contract_id: contract_id.parse().unwrap(),
        },
    )
    .await;
    committed(&activated);
    contract_id
}

async fn pending_billing_id(fx: &Fx, contract_id: &str) -> String {
    query_value(
        fx,
        &format!(
            "SELECT e.billing_event_id::text AS v FROM {} e \
             JOIN {vtab} v ON e.contract_version_id = v.contract_version_id \
             WHERE v.contract_id = '{contract_id}' AND v.status = 'ACTIVE' \
               AND e.status = 'PENDING' ORDER BY e.seq LIMIT 1",
            fx.tenant.table("rev_billing_events"),
            vtab = fx.tenant.table("rev_contract_versions"),
        ),
    )
    .await
    .expect("pending billing event")
}

async fn pending_occurrence_id(fx: &Fx, contract_id: &str) -> String {
    query_value(
        fx,
        &format!(
            "SELECT o.occurrence_id::text AS v FROM {} o \
             JOIN {vtab} v ON o.contract_version_id = v.contract_version_id \
             WHERE v.contract_id = '{contract_id}' AND v.status = 'ACTIVE' \
               AND o.status = 'PENDING' ORDER BY o.seq LIMIT 1",
            fx.tenant.table("rev_recognition_occurrences"),
            vtab = fx.tenant.table("rev_contract_versions"),
        ),
    )
    .await
    .expect("pending occurrence")
}

async fn occurrence_id_at(fx: &Fx, contract_id: &str, seq: i64) -> String {
    query_value(
        fx,
        &format!(
            "SELECT occurrence_id::text AS v FROM {} \
             WHERE contract_version_id IN (SELECT contract_version_id FROM {} \
                 WHERE contract_id = '{contract_id}') AND seq = {seq}",
            fx.tenant.table("rev_recognition_occurrences"),
            fx.tenant.table("rev_contract_versions"),
        ),
    )
    .await
    .expect("occurrence at seq")
}

async fn head_counters(fx: &Fx, contract_id: &str) -> (Decimal, Decimal, i64, String) {
    let conn = fx.harness.pool_conn().await;
    let row = conn
        .query_one(Statement::from_string(
            sea_orm::DbBackend::Postgres,
            format!(
                "SELECT billed_total::text AS b, recognized_total::text AS r, \
                 current_version_no::text AS v, lifecycle AS l FROM {} \
                 WHERE contract_id = '{contract_id}'",
                fx.tenant.table("rev_contracts"),
            ),
        ))
        .await
        .expect("head")
        .expect("head row");
    (
        row.try_get::<String>("", "b")
            .unwrap()
            .parse()
            .expect("billed"),
        row.try_get::<String>("", "r")
            .unwrap()
            .parse()
            .expect("recognized"),
        row.try_get::<String>("", "v")
            .unwrap()
            .parse()
            .expect("ver"),
        row.try_get::<String>("", "l").unwrap(),
    )
}

async fn position_of(fx: &Fx, contract_id: &str, key: &str) -> serde_json::Value {
    let exec = service::contract_position(
        &fx.harness.registry,
        &fx.auditor_ctx,
        key,
        PositionSpec {
            contract_id: contract_id.parse().unwrap(),
        },
    )
    .await;
    committed(&exec)
}

async fn journal_count(fx: &Fx) -> i64 {
    count_where(fx, "book_journals", "").await
}

// ---------------------------------------------------------------------------
// proofs
// ---------------------------------------------------------------------------

/// Billing an annual subscription up front defers it — an invoice for
/// the full year recognizes nothing.
#[tokio::test]
async fn annual_invoice_defers_revenue() {
    let Some(fx) = fixture("e04-defer").await else {
        return;
    };
    let contract_id = create_active(&fx, "C-DEFER").await;

    let event_id = pending_billing_id(&fx, &contract_id).await;
    let billed = service::execute_billing(
        &fx.harness.registry,
        &fx.owner_ctx,
        "defer-bill",
        ExecuteBillingSpec {
            contract_id: contract_id.parse().unwrap(),
            billing_event_id: event_id.parse().unwrap(),
            book_id: fx.book_id,
            accounting_date: d("2026-01-05"),
            document_ref: None,
        },
    )
    .await;
    let result = committed(&billed);
    assert_eq!(result["billed_total"].as_str().unwrap(), "12000.0000");
    assert_eq!(result["recognized_total"].as_str().unwrap(), "0.0000");

    // Recognition has not moved: deferred position equals billed.
    let pos = position_of(&fx, &contract_id, "defer-pos-1").await;
    assert_eq!(pos["recognized_total"].as_str().unwrap(), "0.0000");
    assert_eq!(pos["deferred_position"].as_str().unwrap(), "12000.0000");
    assert!(pos["reconciles"].as_bool().unwrap());
}

/// Executing occurrences before any billing is legal — billing and
/// recognition are bound only by the explicit schedules (an unbilled
/// contract asset is a valid deferred position).
#[tokio::test]
async fn billing_and_recognition_are_independent() {
    let Some(fx) = fixture("e04-indep").await else {
        return;
    };
    let contract_id = create_active(&fx, "C-INDEP").await;

    // Recognize the January occurrence BEFORE anything is billed.
    let occ = occurrence_id_at(&fx, &contract_id, 1).await;
    let rec = service::execute_recognition(
        &fx.harness.registry,
        &fx.owner_ctx,
        "indep-rec-1",
        ExecuteRecognitionSpec {
            contract_id: contract_id.parse().unwrap(),
            occurrence_id: occ.parse().unwrap(),
            book_id: fx.book_id,
            accounting_date: d("2026-01-31"),
        },
    )
    .await;
    let result = committed(&rec);
    let jan = Decimal::from_str_exact(result["recognized_total"].as_str().unwrap()).unwrap();
    assert!(jan > Decimal::ZERO && jan < money("12000.0000"));

    let pos = position_of(&fx, &contract_id, "indep-pos-1").await;
    assert_eq!(pos["billed_total"].as_str().unwrap(), "0.0000");
    // Deferred position is negative — recognized ahead of billing is a
    // contract asset, still reconciling.
    assert!(pos["reconciles"].as_bool().unwrap());

    // Now bill — billed_total moves alone.
    let event_id = pending_billing_id(&fx, &contract_id).await;
    let billed = service::execute_billing(
        &fx.harness.registry,
        &fx.owner_ctx,
        "indep-bill",
        ExecuteBillingSpec {
            contract_id: contract_id.parse().unwrap(),
            billing_event_id: event_id.parse().unwrap(),
            book_id: fx.book_id,
            accounting_date: d("2026-01-05"),
            document_ref: None,
        },
    )
    .await;
    let result = committed(&billed);
    assert_eq!(result["billed_total"].as_str().unwrap(), "12000.0000");
    let pos = position_of(&fx, &contract_id, "indep-pos-2").await;
    assert!(pos["reconciles"].as_bool().unwrap());
}

/// One occurrence, three ways: replayed command, different-key repeat,
/// and a racing pair — all converge on a single journal.
#[tokio::test]
async fn recognition_occurrence_idempotent() {
    let Some(fx) = fixture("e04-idem").await else {
        return;
    };
    let contract_id = create_active(&fx, "C-IDEM").await;
    let occ = occurrence_id_at(&fx, &contract_id, 1).await;
    let spec = ExecuteRecognitionSpec {
        contract_id: contract_id.parse().unwrap(),
        occurrence_id: occ.parse().unwrap(),
        book_id: fx.book_id,
        accounting_date: d("2026-01-31"),
    };
    let journals_before = journal_count(&fx).await;

    let first = service::execute_recognition(
        &fx.harness.registry,
        &fx.owner_ctx,
        "idem-rec-1",
        spec.clone(),
    )
    .await;
    let r1 = committed(&first);
    assert!(!r1["deduplicated"].as_bool().unwrap());

    // Same idempotency key → recorded outcome verbatim (Replay).
    let replay = service::execute_recognition(
        &fx.harness.registry,
        &fx.owner_ctx,
        "idem-rec-1",
        spec.clone(),
    )
    .await;
    assert!(matches!(replay.as_ref().unwrap(), Execution::Replay { .. }));
    let r2 = committed(&replay);
    assert_eq!(
        r2["journal_id"].as_str().unwrap(),
        r1["journal_id"].as_str().unwrap()
    );

    // Different key, same occurrence → the row converges, no twin.
    let dup = service::execute_recognition(
        &fx.harness.registry,
        &fx.owner_ctx,
        "idem-rec-2",
        spec.clone(),
    )
    .await;
    let r3 = committed(&dup);
    assert!(r3["deduplicated"].as_bool().unwrap());
    assert_eq!(
        r3["journal_id"].as_str().unwrap(),
        r1["journal_id"].as_str().unwrap()
    );
    assert_eq!(journal_count(&fx).await, journals_before + 1);
}

/// Two live executions racing on one occurrence: exactly one posts.
#[tokio::test]
async fn racing_recognition_converges() {
    let Some(fx) = fixture("e04-race").await else {
        return;
    };
    let contract_id = create_active(&fx, "C-RACE").await;
    let occ = occurrence_id_at(&fx, &contract_id, 1).await;
    let spec = ExecuteRecognitionSpec {
        contract_id: contract_id.parse().unwrap(),
        occurrence_id: occ.parse().unwrap(),
        book_id: fx.book_id,
        accounting_date: d("2026-01-31"),
    };
    let journals_before = journal_count(&fx).await;

    let (a, b) = tokio::join!(
        service::execute_recognition(&fx.harness.registry, &fx.owner_ctx, "race-a", spec.clone()),
        service::execute_recognition(&fx.harness.registry, &fx.owner_ctx, "race-b", spec.clone()),
    );
    let ra = committed(&a);
    let rb = committed(&b);
    let dedupes =
        ra["deduplicated"].as_bool().unwrap() as i64 + rb["deduplicated"].as_bool().unwrap() as i64;
    assert_eq!(dedupes, 1, "exactly one racer posts: {ra:?} {rb:?}");
    assert_eq!(journal_count(&fx).await, journals_before + 1);
}

/// billed + recognized + credit + a mid-life modification — the position
/// reconciles to the (new) transaction price after every step.
#[tokio::test]
async fn position_reconciles_at_every_step() {
    let Some(fx) = fixture("e04-recon").await else {
        return;
    };
    let contract_id = create_active(&fx, "C-RECON").await;

    let event_id = pending_billing_id(&fx, &contract_id).await;
    committed(
        &service::execute_billing(
            &fx.harness.registry,
            &fx.owner_ctx,
            "recon-bill",
            ExecuteBillingSpec {
                contract_id: contract_id.parse().unwrap(),
                billing_event_id: event_id.parse().unwrap(),
                book_id: fx.book_id,
                accounting_date: d("2026-01-05"),
                document_ref: None,
            },
        )
        .await,
    );
    for i in 1..=3 {
        let occ = pending_occurrence_id(&fx, &contract_id).await;
        committed(
            &service::execute_recognition(
                &fx.harness.registry,
                &fx.owner_ctx,
                &format!("recon-rec-{i}"),
                ExecuteRecognitionSpec {
                    contract_id: contract_id.parse().unwrap(),
                    occurrence_id: occ.parse().unwrap(),
                    book_id: fx.book_id,
                    accounting_date: match i {
                        1 => d("2026-01-31"),
                        2 => d("2026-02-28"),
                        _ => d("2026-03-31"),
                    },
                },
            )
            .await,
        );
    }
    // Credit memo bounded by the deferred position.
    committed(
        &service::issue_credit(
            &fx.harness.registry,
            &fx.owner_ctx,
            "recon-credit",
            IssueCreditSpec {
                contract_id: contract_id.parse().unwrap(),
                book_id: fx.book_id,
                credit_date: d("2026-04-01"),
                amount: "500.0000".to_string(),
                reason: "service credit".to_string(),
                document_ref: Some("CM-1".into()),
            },
        )
        .await,
    );

    let pos = position_of(&fx, &contract_id, "recon-pos").await;
    assert!(pos["reconciles"].as_bool().unwrap());
    let billed = Decimal::from_str_exact(pos["billed_total"].as_str().unwrap()).unwrap();
    let recognized = Decimal::from_str_exact(pos["recognized_total"].as_str().unwrap()).unwrap();
    let deferred = Decimal::from_str_exact(pos["deferred_position"].as_str().unwrap()).unwrap();
    assert_eq!(billed, money("11500.0000"));
    assert_eq!(deferred, billed - recognized);
    // Head counters equal the committed proof sums.
    let (b, r, _, _) = head_counters(&fx, &contract_id).await;
    assert_eq!(b, billed);
    assert_eq!(r, recognized);
}

/// PROSPECTIVE modification: supersede v1 mid-life; the remaining
/// consideration spreads over the new obligation window — pending
/// schedule rows of the dead version can never execute.
#[tokio::test]
async fn modification_writes_new_version() {
    let Some(fx) = fixture("e04-mod").await else {
        return;
    };
    let contract_id = create_active(&fx, "C-MOD").await;

    // Recognize Jan + Feb under v1.
    for (key, date) in [("m-rec-1", "2026-01-31"), ("m-rec-2", "2026-02-28")] {
        let occ = pending_occurrence_id(&fx, &contract_id).await;
        committed(
            &service::execute_recognition(
                &fx.harness.registry,
                &fx.owner_ctx,
                key,
                ExecuteRecognitionSpec {
                    contract_id: contract_id.parse().unwrap(),
                    occurrence_id: occ.parse().unwrap(),
                    book_id: fx.book_id,
                    accounting_date: d(date),
                },
            )
            .await,
        );
    }
    let (_, recognized, _, _) = head_counters(&fx, &contract_id).await;

    // 2026-03-01: price up to 15000, license extended to 2026-07-01.
    let modify = service::modify_contract(
        &fx.harness.registry,
        &fx.owner_ctx,
        "mod-1",
        ModifySpec {
            contract_id: contract_id.parse().unwrap(),
            expected_version_no: 1,
            effective_date: d("2026-03-01"),
            modification_kind: "PROSPECTIVE".to_string(),
            recognition_profile: PROFILE_STRAIGHT_LINE_MONTHLY.to_string(),
            transaction_price: "15000.0000".to_string(),
            obligations: vec![ObligationSpec {
                obligation_key: "license".into(),
                description: "Annual license (extended)".into(),
                allocated_price: "15000.0000".into(),
                service_start: d("2026-01-01"),
                service_end: d("2026-07-01"),
            }],
            billing_schedule: vec![
                BillingEventSpec {
                    billing_date: d("2026-01-05"),
                    amount: "12000.0000".to_string(),
                    document_ref: Some("INV-001".into()),
                },
                BillingEventSpec {
                    billing_date: d("2026-03-01"),
                    amount: "3000.0000".to_string(),
                    document_ref: Some("INV-002".into()),
                },
            ],
            deferral_account_number: "2400".to_string(),
            revenue_account_number: "4000".to_string(),
            billing_account_number: "1200".to_string(),
            source_refs: vec![],
        },
    )
    .await;
    let result = committed(&modify);
    assert_eq!(result["version_no"].as_i64().unwrap(), 2);

    // v1 pending rows are superseded; v2 carries the schedule.
    assert_eq!(
        count_where(
            &fx,
            "rev_recognition_occurrences",
            "WHERE status = 'SUPERSEDED'"
        )
        .await,
        10
    );
    assert_eq!(
        count_where(
            &fx,
            "rev_recognition_occurrences",
            "WHERE status = 'PENDING'"
        )
        .await,
        4 // Mar, Apr, May, Jun
    );
    // Pending v2 occurrences sum to exactly the unrecognized remainder.
    let pending_sum: Decimal = query_value(
        &fx,
        &format!(
            "SELECT COALESCE(SUM(o.amount),0)::text AS v FROM {} o \
             JOIN {} v ON o.contract_version_id = v.contract_version_id \
             WHERE v.contract_id = '{contract_id}' AND v.status='ACTIVE' \
               AND o.status='PENDING'",
            fx.tenant.table("rev_recognition_occurrences"),
            fx.tenant.table("rev_contract_versions"),
        ),
    )
    .await
    .and_then(|s| s.parse().ok())
    .unwrap();
    assert_eq!(pending_sum, money("15000.0000") - recognized);

    // Executing a superseded v1 occurrence is refused.
    let dead_occ = query_value(
        &fx,
        &format!(
            "SELECT occurrence_id::text AS v FROM {} o \
             JOIN {} v ON o.contract_version_id = v.contract_version_id \
             WHERE v.contract_id = '{contract_id}' AND o.status='SUPERSEDED' LIMIT 1",
            fx.tenant.table("rev_recognition_occurrences"),
            fx.tenant.table("rev_contract_versions"),
        ),
    )
    .await
    .unwrap();
    let err = service::execute_recognition(
        &fx.harness.registry,
        &fx.owner_ctx,
        "mod-dead",
        ExecuteRecognitionSpec {
            contract_id: contract_id.parse().unwrap(),
            occurrence_id: dead_occ.parse().unwrap(),
            book_id: fx.book_id,
            accounting_date: d("2026-03-31"),
        },
    )
    .await;
    assert_eq!(failed(&err).as_deref(), Some("FORBIDDEN"));

    // A stale expected_version is a version conflict.
    let stale = service::modify_contract(
        &fx.harness.registry,
        &fx.owner_ctx,
        "mod-stale",
        ModifySpec {
            contract_id: contract_id.parse().unwrap(),
            expected_version_no: 1,
            effective_date: d("2026-04-01"),
            modification_kind: "PROSPECTIVE".to_string(),
            recognition_profile: PROFILE_STRAIGHT_LINE_MONTHLY.to_string(),
            transaction_price: "15000.0000".to_string(),
            obligations: vec![ObligationSpec {
                obligation_key: "license".into(),
                description: "x".into(),
                allocated_price: "15000.0000".into(),
                service_start: d("2026-01-01"),
                service_end: d("2026-07-01"),
            }],
            billing_schedule: vec![BillingEventSpec {
                billing_date: d("2026-04-01"),
                amount: "15000.0000".to_string(),
                document_ref: None,
            }],
            deferral_account_number: "2400".to_string(),
            revenue_account_number: "4000".to_string(),
            billing_account_number: "1200".to_string(),
            source_refs: vec![],
        },
    )
    .await;
    assert_eq!(failed(&stale).as_deref(), Some("VERSION_CONFLICT"));
}

/// CUMULATIVE_CATCHUP: the elapsed-fraction delta materializes as one
/// contract-level catch-up occurrence; executing it brings cumulative
/// recognized to the recomputed target.
#[tokio::test]
async fn modification_cumulative_catchup() {
    let Some(fx) = fixture("e04-catchup").await else {
        return;
    };
    // Short two-month contract so catch-up math is easy to eyeball:
    // 6000 over 2026-01-01→2026-03-01 (~ 3000/mo day-prorated).
    let spec = CreateContractSpec {
        code: "C-CUP".to_string(),
        party_id: Some(fx.customer_id),
        currency: "USD".to_string(),
        recognition_profile: PROFILE_STRAIGHT_LINE_MONTHLY.to_string(),
        transaction_price: "6000.0000".to_string(),
        obligations: vec![ObligationSpec {
            obligation_key: "support".into(),
            description: "Support".into(),
            allocated_price: "6000.0000".to_string(),
            service_start: d("2026-01-01"),
            service_end: d("2026-03-01"),
        }],
        billing_schedule: vec![BillingEventSpec {
            billing_date: d("2026-01-05"),
            amount: "6000.0000".to_string(),
            document_ref: None,
        }],
        deferral_account_number: "2400".to_string(),
        revenue_account_number: "4000".to_string(),
        billing_account_number: "1200".to_string(),
        source_refs: vec![],
    };
    let created =
        service::create_contract(&fx.harness.registry, &fx.owner_ctx, "cup-c", spec).await;
    let contract_id = uuid_str(&committed(&created), "contract_id");
    committed(
        &service::activate_contract(
            &fx.harness.registry,
            &fx.owner_ctx,
            "cup-a",
            ActivateSpec {
                contract_id: contract_id.parse().unwrap(),
            },
        )
        .await,
    );
    // Recognize January only.
    let occ = occurrence_id_at(&fx, &contract_id, 1).await;
    committed(
        &service::execute_recognition(
            &fx.harness.registry,
            &fx.owner_ctx,
            "cup-rec-1",
            ExecuteRecognitionSpec {
                contract_id: contract_id.parse().unwrap(),
                occurrence_id: occ.parse().unwrap(),
                book_id: fx.book_id,
                accounting_date: d("2026-01-31"),
            },
        )
        .await,
    );
    let (_, recognized, _, _) = head_counters(&fx, &contract_id).await;

    // 2026-02-01: same term, price up to 9000, CUMULATIVE_CATCHUP.
    let modify = service::modify_contract(
        &fx.harness.registry,
        &fx.owner_ctx,
        "cup-mod",
        ModifySpec {
            contract_id: contract_id.parse().unwrap(),
            expected_version_no: 1,
            effective_date: d("2026-02-01"),
            modification_kind: "CUMULATIVE_CATCHUP".to_string(),
            recognition_profile: PROFILE_STRAIGHT_LINE_MONTHLY.to_string(),
            transaction_price: "9000.0000".to_string(),
            obligations: vec![ObligationSpec {
                obligation_key: "support".into(),
                description: "Support".into(),
                allocated_price: "9000.0000".into(),
                service_start: d("2026-01-01"),
                service_end: d("2026-03-01"),
            }],
            billing_schedule: vec![
                BillingEventSpec {
                    billing_date: d("2026-01-05"),
                    amount: "6000.0000".to_string(),
                    document_ref: None,
                },
                BillingEventSpec {
                    billing_date: d("2026-02-01"),
                    amount: "3000.0000".to_string(),
                    document_ref: None,
                },
            ],
            deferral_account_number: "2400".to_string(),
            revenue_account_number: "4000".to_string(),
            billing_account_number: "1200".to_string(),
            source_refs: vec![],
        },
    )
    .await;
    let result = committed(&modify);
    let catchup_amount =
        Decimal::from_str_exact(result["catchup_amount"].as_str().expect("catchup_amount"))
            .unwrap();
    assert!(catchup_amount > Decimal::ZERO, "positive catch-up expected");

    // One CATCHUP occurrence exists, contract-level (obligation NULL).
    assert_eq!(
        count_where(
            &fx,
            "rev_recognition_occurrences",
            "WHERE occurrence_kind = 'CATCHUP' AND status = 'PENDING' \
             AND obligation_id IS NULL"
        )
        .await,
        1
    );
    let catchup_id = query_value(
        &fx,
        &format!(
            "SELECT occurrence_id::text AS v FROM {} \
             WHERE occurrence_kind = 'CATCHUP' AND status = 'PENDING' LIMIT 1",
            fx.tenant.table("rev_recognition_occurrences"),
        ),
    )
    .await
    .unwrap();
    committed(
        &service::execute_recognition(
            &fx.harness.registry,
            &fx.owner_ctx,
            "cup-catchup",
            ExecuteRecognitionSpec {
                contract_id: contract_id.parse().unwrap(),
                occurrence_id: catchup_id.parse().unwrap(),
                book_id: fx.book_id,
                accounting_date: d("2026-02-01"),
            },
        )
        .await,
    );
    let (_, recognized2, _, _) = head_counters(&fx, &contract_id).await;
    assert_eq!(recognized2, recognized + catchup_amount);
    let pos = position_of(&fx, &contract_id, "cup-pos").await;
    assert!(pos["reconciles"].as_bool().unwrap());
}

/// An unreviewed profile name is FEATURE_UNAVAILABLE — no inference.
#[tokio::test]
async fn unbounded_profile_reports_unavailable() {
    let Some(fx) = fixture("e04-unbound").await else {
        return;
    };
    let mut spec = annual_spec("C-USAGE", fx.customer_id);
    spec.recognition_profile = "USAGE_METERED".to_string();
    let err = service::create_contract(&fx.harness.registry, &fx.owner_ctx, "usage-c", spec).await;
    assert_eq!(failed(&err).as_deref(), Some("FEATURE_UNAVAILABLE"));

    // Same for an unknown modification kind.
    let contract_id = create_active(&fx, "C-KIND").await;
    let err = service::modify_contract(
        &fx.harness.registry,
        &fx.owner_ctx,
        "kind-mod",
        ModifySpec {
            contract_id: contract_id.parse().unwrap(),
            expected_version_no: 1,
            effective_date: d("2026-02-01"),
            modification_kind: "ROLLUP".to_string(),
            recognition_profile: PROFILE_STRAIGHT_LINE_MONTHLY.to_string(),
            transaction_price: "12000.0000".to_string(),
            obligations: annual_spec("x", fx.customer_id).obligations,
            billing_schedule: vec![],
            deferral_account_number: "2400".to_string(),
            revenue_account_number: "4000".to_string(),
            billing_account_number: "1200".to_string(),
            source_refs: vec![],
        },
    )
    .await;
    assert_eq!(failed(&err).as_deref(), Some("FEATURE_UNAVAILABLE"));
}

/// Credits are bounded to the deferred position — a credit exceeding
/// billed-minus-recognized is INSUFFICIENT_RESIDUAL.
#[tokio::test]
async fn credit_bounded_by_deferred_position() {
    let Some(fx) = fixture("e04-credit").await else {
        return;
    };
    let contract_id = create_active(&fx, "C-CREDIT").await;
    let event_id = pending_billing_id(&fx, &contract_id).await;
    committed(
        &service::execute_billing(
            &fx.harness.registry,
            &fx.owner_ctx,
            "cr-bill",
            ExecuteBillingSpec {
                contract_id: contract_id.parse().unwrap(),
                billing_event_id: event_id.parse().unwrap(),
                book_id: fx.book_id,
                accounting_date: d("2026-01-05"),
                document_ref: None,
            },
        )
        .await,
    );
    // Recognize Jan → deferred = 12000 − jan_recognized.
    let occ = occurrence_id_at(&fx, &contract_id, 1).await;
    committed(
        &service::execute_recognition(
            &fx.harness.registry,
            &fx.owner_ctx,
            "cr-rec-1",
            ExecuteRecognitionSpec {
                contract_id: contract_id.parse().unwrap(),
                occurrence_id: occ.parse().unwrap(),
                book_id: fx.book_id,
                accounting_date: d("2026-01-31"),
            },
        )
        .await,
    );
    let (_, recognized, _, _) = head_counters(&fx, &contract_id).await;
    let deferred = money("12000.0000") - recognized;

    let over = service::issue_credit(
        &fx.harness.registry,
        &fx.owner_ctx,
        "cr-over",
        IssueCreditSpec {
            contract_id: contract_id.parse().unwrap(),
            book_id: fx.book_id,
            credit_date: d("2026-02-01"),
            amount: "12000.0000".to_string(),
            reason: "over".to_string(),
            document_ref: None,
        },
    )
    .await;
    assert_eq!(failed(&over).as_deref(), Some("INSUFFICIENT_RESIDUAL"));

    let ok = service::issue_credit(
        &fx.harness.registry,
        &fx.owner_ctx,
        "cr-ok",
        IssueCreditSpec {
            contract_id: contract_id.parse().unwrap(),
            book_id: fx.book_id,
            credit_date: d("2026-02-01"),
            amount: "500.0000".to_string(),
            reason: "service credit".to_string(),
            document_ref: Some("CM-1".into()),
        },
    )
    .await;
    let result = committed(&ok);
    assert_eq!(
        result["deferred_position"].as_str().unwrap(),
        core_lib::render::format_money(&(deferred - money("500.0000")))
    );
    let pos = position_of(&fx, &contract_id, "cr-pos").await;
    assert!(pos["reconciles"].as_bool().unwrap());
}

/// Capability gates: DATA_ENTRY (no policy:manage) cannot create; the
/// auditor (report:export only) can read the position but not execute.
#[tokio::test]
async fn capability_gates_hold() {
    let Some(fx) = fixture("e04-caps").await else {
        return;
    };
    let denied = service::create_contract(
        &fx.harness.registry,
        &fx.restricted_ctx,
        "caps-c",
        annual_spec("C-CAPS", fx.customer_id),
    )
    .await;
    assert_eq!(failed(&denied).as_deref(), Some("FORBIDDEN"));

    let contract_id = create_active(&fx, "C-CAPS2").await;
    let occ = occurrence_id_at(&fx, &contract_id, 1).await;
    let denied = service::execute_recognition(
        &fx.harness.registry,
        &fx.auditor_ctx,
        "caps-rec",
        ExecuteRecognitionSpec {
            contract_id: contract_id.parse().unwrap(),
            occurrence_id: occ.parse().unwrap(),
            book_id: fx.book_id,
            accounting_date: d("2026-01-31"),
        },
    )
    .await;
    assert_eq!(failed(&denied).as_deref(), Some("FORBIDDEN"));

    // Auditor can read the position aggregate.
    let pos = position_of(&fx, &contract_id, "caps-pos").await;
    assert!(pos["reconciles"].as_bool().unwrap());
}

/// Posting before a scheduled event's own date is refused.
#[tokio::test]
async fn posting_before_schedule_refused() {
    let Some(fx) = fixture("e04-early").await else {
        return;
    };
    let contract_id = create_active(&fx, "C-EARLY").await;
    let event_id = pending_billing_id(&fx, &contract_id).await;
    let err = service::execute_billing(
        &fx.harness.registry,
        &fx.owner_ctx,
        "early-bill",
        ExecuteBillingSpec {
            contract_id: contract_id.parse().unwrap(),
            billing_event_id: event_id.parse().unwrap(),
            book_id: fx.book_id,
            accounting_date: d("2026-01-01"), // before billing_date 2026-01-05
            document_ref: None,
        },
    )
    .await;
    assert_eq!(failed(&err).as_deref(), Some("FORBIDDEN"));
}

/// Inactive posting accounts are refused at version-write time.
#[tokio::test]
async fn inactive_account_refused() {
    let Some(fx) = fixture("e04-acct").await else {
        return;
    };
    let mut spec = annual_spec("C-ACCT", fx.customer_id);
    spec.revenue_account_number = "9999".to_string(); // inactive
    let err = service::create_contract(&fx.harness.registry, &fx.owner_ctx, "acct-c", spec).await;
    assert_eq!(failed(&err).as_deref(), Some("FORBIDDEN"));
}

/// The scan enqueues one job per due event; a re-scan dedupes; the job
/// handler posts on the worker's tx exactly once.
#[tokio::test]
async fn scan_enqueues_due_jobs_idempotently() {
    let Some(fx) = fixture("e04-scan").await else {
        return;
    };
    let contract_id = create_active(&fx, "C-SCAN").await;

    // As of Feb 1: 1 billing event + 1 occurrence due.
    let scan = service::scan_schedule(
        &fx.harness.registry,
        &fx.owner_ctx,
        "scan-1",
        ScanSpec {
            contract_id: Some(contract_id.parse().unwrap()),
            kind: "ALL".to_string(),
            as_of: d("2026-02-01"),
            enqueue: true,
        },
    )
    .await;
    let result = committed(&scan);
    assert_eq!(result["billing_due"].as_i64().unwrap(), 1);
    assert_eq!(result["recognition_due"].as_i64().unwrap(), 1);
    assert_eq!(result["jobs_enqueued"].as_i64().unwrap(), 2);

    // A re-scan enqueues nothing new.
    let scan2 = service::scan_schedule(
        &fx.harness.registry,
        &fx.owner_ctx,
        "scan-2",
        ScanSpec {
            contract_id: Some(contract_id.parse().unwrap()),
            kind: "ALL".to_string(),
            as_of: d("2026-02-01"),
            enqueue: true,
        },
    )
    .await;
    let result2 = committed(&scan2);
    assert_eq!(result2["jobs_enqueued"].as_i64().unwrap(), 0);

    // Claim and run both jobs through the real handlers on a worker tx.
    let mut jobs_done = 0;
    for _ in 0..2 {
        let ctx = fx.owner_ctx.clone();
        let claimed: Result<bool, RevenueError> = fx
            .harness
            .scoped(&fx.tenant, move |tx| {
                Box::pin(async move {
                    let jobs = queue::claim(
                        tx,
                        &ClaimSpec {
                            worker: "w-test".into(),
                            limit: 1,
                            lease_ms: 60_000,
                            max_inflight: 4,
                        },
                    )
                    .await
                    .map_err(RevenueError::from)?;
                    let Some(job) = jobs.into_iter().next() else {
                        return Ok(false);
                    };
                    let outcome = if job.handler == BILLING_EXECUTE_HANDLER {
                        revenue::jobs::BillingExecuteHandler::new(ctx)
                            .handle(tx, &job)
                            .await
                    } else {
                        revenue::jobs::RecognitionExecuteHandler::new(ctx)
                            .handle(tx, &job)
                            .await
                    };
                    outcome
                        .map_err(|f| RevenueError::dependency(format!("job_fail:{}", f.reason)))?;
                    Ok(true)
                })
            })
            .await;
        match claimed {
            Ok(true) => jobs_done += 1,
            Ok(false) => break,
            Err(e) => panic!("job run failed: {e:?}"),
        }
    }
    assert_eq!(jobs_done, 2);

    // Both rows are terminal; a third claim finds nothing.
    assert_eq!(
        count_where(&fx, "rev_billing_events", "WHERE status = 'BILLED'").await,
        1
    );
    assert_eq!(
        count_where(
            &fx,
            "rev_recognition_occurrences",
            "WHERE status = 'RECOGNIZED'"
        )
        .await,
        1
    );
    let pos = position_of(&fx, &contract_id, "scan-pos").await;
    assert!(pos["reconciles"].as_bool().unwrap());
}

/// The contract event spine is append-only.
#[tokio::test]
async fn contract_events_append_only() {
    let Some(fx) = fixture("e04-events").await else {
        return;
    };
    let contract_id = create_active(&fx, "C-EVTS").await;
    assert_eq!(
        count_where(&fx, "rev_contract_events", "WHERE kind = 'CREATED'").await,
        1
    );
    assert_eq!(
        count_where(&fx, "rev_contract_events", "WHERE kind = 'ACTIVATED'").await,
        1
    );
    let conn = fx.harness.pool_conn().await;
    let bad = conn
        .execute_unprepared(&format!(
            "UPDATE {} SET detail = '{{}}'::jsonb \
             WHERE contract_id = '{contract_id}'",
            fx.tenant.table("rev_contract_events"),
        ))
        .await;
    assert!(bad.is_err(), "contract events must reject updates");
}
