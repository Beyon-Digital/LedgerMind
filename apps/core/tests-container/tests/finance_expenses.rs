//! O01 real-Postgres proofs for the expenses lane (handoff §13.1,
//! §25): claim intake with employee/payee party refs and media-linked
//! receipts, the P10 policy evaluation + bound approval linearizing
//! every post (approved → exactly one employee payable; rejected → zero
//! ledger rows and never resurrected on replay), duplicate receipt
//! detection producing required review WorkItems (never a silent merge),
//! the personal-vs-corporate-card split (card lines clear through a
//! separate payable + clearing row, never an employee reimbursement),
//! versioned mileage/per-diem rate profiles with effective dates, and
//! concurrent posts collapsing to a single payable — all through the
//! real `uow::execute` with committed receipts.
//!
//! `#[path]`-include of the module's own `mod.rs` — identical bytes to
//! the post-wiring build (`super::` inside resolves under `expenses`,
//! `crate::` through the shims). The tenant DDL the tests apply is the
//! same byte-identical `expenses::ddl::TENANT_DDL` proposed for the
//! tenant_template migration.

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
        pub use core_lib::finance::posting::*;
    }
    pub mod workflow {
        pub use core_lib::finance::workflow::*;
    }
    pub mod commercial {
        pub mod master_data {
            pub use core_lib::finance::commercial::master_data::*;
        }
        pub mod documents {
            pub use core_lib::finance::commercial::documents::*;
        }
    }
    pub mod payables {
        pub use core_lib::finance::payables::*;
    }
    pub mod settlements {
        pub use core_lib::finance::settlements::*;
    }
}

#[allow(dead_code)]
#[path = "../../src/finance/expenses/mod.rs"]
pub mod expenses;

use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, Statement};
use std::str::FromStr;
use uuid::Uuid;

use core_lib::finance::commands::uow::Execution;
use core_lib::finance::commercial::documents::service as docs;
use core_lib::finance::commercial::documents::types as dty;
use core_lib::finance::settlements::service as settlements;
use core_lib::finance::settlements::types as sty;
use core_lib::finance::workflow::service as wfs;
use core_lib::finance::workflow::types as wty;
use core_lib::finance::{authorization, context, identity};
use core_lib::workspaces::OWNER_SCOPES;
use finance_harness::barriers::RaceGate;
use finance_harness::fixtures::{FinanceHarness, TenantFixture};

use expenses::error::ExpenseError;
use expenses::service;
use expenses::types::*;

fn skip() -> bool {
    common::docker_tests_disabled()
}

const POST_DATE: &str = "2026-06-15";
const REPORT_DATE: &str = "2026-06-01";
const EXPENSE_SET: &str = "expenses";

// ---------------------------------------------------------------------------
// fixture — same kernel stack as the C04 proofs plus the expenses DDL,
// an employee PERSON party (VENDOR+PAYEE — the reimbursement payment
// target), a corporate-card ORGANIZATION party (VENDOR), a bank chart
// account for funding, and the active "expenses" P10 policy set.
// ---------------------------------------------------------------------------

struct Fx {
    harness: FinanceHarness,
    tenant: TenantFixture,
    book_id: Uuid,
    employee_id: Uuid,
    card_party_id: Uuid,
    bank_account_id: Uuid,
    owner_ctx: authorization::ResolvedExecutionContext,
    approver_ctx: authorization::ResolvedExecutionContext,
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
    catalog_assign(
        &harness,
        owner,
        tenant.tenant_id,
        "COMPANY_OWNER",
        &scopes_sql(&[OWNER_SCOPES, &["invoice:approve"]].concat()),
    )
    .await;
    catalog_assign(
        &harness,
        approver,
        tenant.tenant_id,
        "COMPANY_OWNER",
        &scopes_sql(&[OWNER_SCOPES, &["invoice:approve"]].concat()),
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
    ht.exec(core_lib::finance::posting::ddl::TENANT_DDL)
        .await
        .expect("posting ddl");
    ht.exec(core_lib::finance::commercial::documents::ddl::TENANT_DDL)
        .await
        .expect("documents ddl");
    ht.exec(core_lib::finance::payables::ddl::TENANT_DDL)
        .await
        .expect("payables ddl");
    ht.exec(core_lib::finance::settlements::ddl::TENANT_DDL)
        .await
        .expect("settlements ddl");
    // The O01 bytes-under-test — same file as the proposed migration.
    ht.exec(expenses::ddl::TENANT_DDL)
        .await
        .expect("expenses ddl");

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
            seq: 6,
            name: "2026-06".into(),
            start_date: context::AccountingDate::parse("2026-06-01").unwrap(),
            end_date: context::AccountingDate::parse("2026-07-01").unwrap(),
        },
    )
    .await
    .expect("fiscal period june");

    ht.exec(
        "INSERT INTO chart_of_accounts \
         (account_number, account_name, account_type, current_balance, is_active) \
         VALUES \
         ('1100','Operating bank','ASSET',0,true), \
         ('1500','Employee advances','ASSET',0,true), \
         ('2100','Accounts payable','LIABILITY',0,true), \
         ('5000','Expense','EXPENSE',0,true)",
    )
    .await
    .expect("chart seed");

    let cmd = Uuid::new_v4();
    let employee_id = Uuid::new_v4();
    let card_party_id = Uuid::new_v4();
    // Employee — PERSON party; VENDOR role (the reimbursement payment
    // targets the payable side), PAYEE for the claim semantics.
    ht.exec(&format!(
        "INSERT INTO parties (party_id, entity_id, display_name, party_kind, \
         created_command_id, created_by_kind, created_by_id) \
         VALUES ('{employee_id}', '{}', 'Alex Employee', 'PERSON', '{cmd}', 'USER', '{owner}')",
        mapped.entity_id
    ))
    .await
    .expect("employee party seed");
    for role in ["VENDOR", "PAYEE"] {
        ht.exec(&format!(
            "INSERT INTO party_roles (party_role_id, entity_id, party_id, role, opened_command_id) \
             VALUES ('{}', '{}', '{employee_id}', '{role}', '{cmd}')",
            Uuid::new_v4(),
            mapped.entity_id
        ))
        .await
        .expect("employee role seed");
    }
    // Corporate-card program party — VENDOR (its payable settles by the
    // card statement payment, not the employee).
    ht.exec(&format!(
        "INSERT INTO parties (party_id, entity_id, display_name, party_kind, \
         created_command_id, created_by_kind, created_by_id) \
         VALUES ('{card_party_id}', '{}', 'Corporate Card Program', 'ORGANIZATION', '{cmd}', 'USER', '{owner}')",
        mapped.entity_id
    ))
    .await
    .expect("card party seed");
    ht.exec(&format!(
        "INSERT INTO party_roles (party_role_id, entity_id, party_id, role, opened_command_id) \
         VALUES ('{}', '{}', '{card_party_id}', 'VENDOR', '{cmd}')",
        Uuid::new_v4(),
        mapped.entity_id
    ))
    .await
    .expect("card role seed");

    let terms_id = Uuid::new_v4();
    ht.exec(&format!(
        "INSERT INTO payment_terms (payment_terms_id, entity_id, code, label, due_days, \
         discount_percent, discount_days) \
         VALUES ('{terms_id}', '{}', 'N30', 'Net 30', 30, '2.500000', 10)",
        mapped.entity_id
    ))
    .await
    .expect("payment terms seed");
    ht.commit().await.expect("fixture commit");

    let pool2 = harness.pool_conn().await;
    for (role, account_number) in [
        ("AP_CONTROL", "2100"),
        ("EXPENSE_DEFAULT", "5000"),
        ("VENDOR_ADVANCE", "1500"),
    ] {
        pool2
            .execute_unprepared(&format!(
                "INSERT INTO {} (account_role_mapping_id, entity_id, book_id, account_role, \
                 account_id) \
                 SELECT '{}', '{}', '{}', '{role}', id FROM {} \
                 WHERE account_number = '{account_number}'",
                tenant.table("account_role_mappings"),
                Uuid::new_v4(),
                mapped.entity_id,
                book.id,
                tenant.table("chart_of_accounts"),
            ))
            .await
            .expect("role mapping");
    }
    let bank_account_id: Uuid = pool2
        .query_one(Statement::from_string(
            sea_orm::DbBackend::Postgres,
            format!(
                "SELECT id::text AS v FROM {} WHERE account_number = '1100'",
                tenant.table("chart_of_accounts")
            ),
        ))
        .await
        .expect("bank account")
        .and_then(|r| r.try_get::<Option<String>>("", "v").ok().flatten())
        .map(|s| s.parse().unwrap())
        .expect("bank account row");

    let owner_ctx = authorization::resolve_rest(
        &harness.registry,
        &tenant.ctx(&owner.to_string()),
        &authorization::RequestSelection {
            entity_id: Some(mapped.entity_id),
            book_id: Some(book.id),
            correlation_id: Some("corr-o01".into()),
            causation_id: None,
        },
    )
    .await
    .expect("owner ctx");
    let approver_ctx = authorization::resolve_rest(
        &harness.registry,
        &tenant.ctx(&approver.to_string()),
        &authorization::RequestSelection {
            entity_id: Some(mapped.entity_id),
            book_id: Some(book.id),
            correlation_id: Some("corr-o01-approver".into()),
            causation_id: None,
        },
    )
    .await
    .expect("approver ctx");

    // The "expenses" P10 set: deny ≥50k, review ≥5k (bill:approve, SoD),
    // allow otherwise — so submissions always end at a bound approval
    // except the recorded policy denials.
    let upsert = wfs::upsert_policy_set(
        &harness.registry,
        &owner_ctx,
        &format!("{label}-policy"),
        wty::NewPolicySet {
            name: EXPENSE_SET.into(),
            description: Some("expense claim gate".into()),
            default_effect: wty::PolicyEffect::Deny,
            activate: true,
            rules: vec![
                wty::NewPolicyRule {
                    rule_key: "deny-huge".into(),
                    name: "deny claims >= 50k USD".into(),
                    ordinal: 1,
                    effect: wty::PolicyEffect::Deny,
                    condition: serde_json::json!([
                        {"op": "command_in", "values": ["expenses.claim.post"]},
                        {"op": "amount_gte", "value": "50000.0000", "currency": "USD"},
                    ]),
                    approval_spec: None,
                },
                wty::NewPolicyRule {
                    rule_key: "review-5k".into(),
                    name: "review claims >= 5k USD".into(),
                    ordinal: 2,
                    effect: wty::PolicyEffect::RequireApproval,
                    condition: serde_json::json!([
                        {"op": "command_in", "values": ["expenses.claim.post"]},
                        {"op": "amount_gte", "value": "5000.0000", "currency": "USD"},
                    ]),
                    approval_spec: Some(serde_json::json!({
                        "kind": "capability",
                        "capability": "bill:approve",
                        "quorum": 1,
                        "sod": "requester_neq_approver",
                    })),
                },
                wty::NewPolicyRule {
                    rule_key: "allow".into(),
                    name: "claims allowed".into(),
                    ordinal: 3,
                    effect: wty::PolicyEffect::Allow,
                    condition: serde_json::json!([
                        {"op": "command_in", "values": ["expenses.claim.post"]},
                    ]),
                    approval_spec: None,
                },
            ],
        },
    )
    .await;
    let set = committed_wf(&upsert);
    assert_eq!(set["status"].as_str().unwrap(), "ACTIVE");

    Some(Fx {
        harness,
        tenant,
        book_id: book.id,
        employee_id,
        card_party_id,
        bank_account_id,
        owner_ctx,
        approver_ctx,
    })
}

async fn catalog_insert_user(h: &FinanceHarness, user: Uuid) {
    h.registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.users (id,email,password_hash,first_name,last_name) \
             VALUES ('{user}','{user}@expenses.test','!external-auth','','') \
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

fn committed(exec: &Result<Execution, ExpenseError>) -> serde_json::Value {
    let exec = exec.as_ref().expect("execution");
    let receipt = match exec {
        Execution::Committed { receipt, .. } | Execution::Replay { receipt, .. } => receipt,
    };
    assert_eq!(receipt.state.as_str(), "SUCCEEDED", "{receipt:?}");
    receipt.result.clone().expect("result json")
}

fn committed_wf(
    exec: &Result<Execution, core_lib::finance::commands::error::CommandError>,
) -> serde_json::Value {
    let exec = exec.as_ref().expect("execution");
    let receipt = match exec {
        Execution::Committed { receipt, .. } | Execution::Replay { receipt, .. } => receipt,
    };
    assert_eq!(receipt.state.as_str(), "SUCCEEDED", "{receipt:?}");
    receipt.result.clone().expect("result json")
}

fn denied(exec: &Result<Execution, ExpenseError>, code: &str) -> String {
    match exec {
        Ok(Execution::Committed { receipt, .. }) | Ok(Execution::Replay { receipt, .. }) => {
            assert_eq!(receipt.state.as_str(), "DENIED", "{receipt:?}");
            assert_eq!(receipt.error_code.as_deref(), Some(code), "{receipt:?}");
            receipt.error_reason.clone().unwrap_or_default()
        }
        Err(e) => {
            assert_eq!(e.code(), code, "{e:?}");
            e.reason().to_string()
        }
    }
}

async fn teardown(fx: &Fx) {
    let t = fx.tenant.tenant_id;
    fx.harness
        .catalog_exec(&format!(
            "DELETE FROM global_catalog.authorization_claims WHERE tenant_id = '{t}'"
        ))
        .await;
    fx.harness
        .catalog_exec(&format!(
            "DELETE FROM global_catalog.entity_memberships WHERE entity_id IN \
             (SELECT entity_id FROM global_catalog.legal_entity_directory WHERE tenant_id = '{t}')"
        ))
        .await;
    for table in [
        "service_principals",
        "workspace_invitations",
        "tenant_assignments",
        "legal_entity_directory",
    ] {
        fx.harness
            .catalog_exec(&format!(
                "DELETE FROM global_catalog.{table} WHERE tenant_id = '{t}'"
            ))
            .await;
    }
    fx.harness.teardown_tenant(&fx.tenant).await;
}

// ---------------------------------------------------------------------------
// spec builders + command helpers
// ---------------------------------------------------------------------------

fn post_date() -> context::AccountingDate {
    context::AccountingDate::parse(POST_DATE).unwrap()
}

fn report_date() -> context::AccountingDate {
    context::AccountingDate::parse(REPORT_DATE).unwrap()
}

fn personal_line(desc: &str, amount: &str) -> ClaimLineSpec {
    ClaimLineSpec {
        description: desc.into(),
        expense_date: report_date(),
        category: "MEALS".into(),
        paid_by: PaidBy::Personal,
        amount: Some(amount.into()),
        quantity: None,
        rate_kind: None,
        account_id: None,
        tax_code: None,
    }
}

fn card_line(desc: &str, amount: &str) -> ClaimLineSpec {
    ClaimLineSpec {
        paid_by: PaidBy::CompanyCard,
        ..personal_line(desc, amount)
    }
}

fn receipt(checksum: &str, number: &str, amount: &str) -> ClaimReceiptSpec {
    ClaimReceiptSpec {
        line_ordinal: Some(1),
        evidence_id: None,
        media_object_id: Some(Uuid::new_v4()),
        checksum_sha256: Some(checksum.into()),
        receipt_number: Some(number.into()),
        issued_date: Some(report_date()),
        amount: Some(amount.into()),
    }
}

/// A simple two-line personal claim: 100 + 50 = 150.0000 gross.
fn claim_spec(fx: &Fx, claim_ref: &str) -> RegisterSpec {
    RegisterSpec {
        employee_party_id: fx.employee_id,
        book_id: fx.book_id,
        claim_reference: claim_ref.into(),
        report_date: report_date(),
        currency: "USD".into(),
        card_party_id: None,
        beneficiary_id: None,
        received_channel: "API".into(),
        memo: Some("trip".into()),
        lines: vec![
            personal_line("Dinner", "100.0000"),
            personal_line("Taxi", "50.0000"),
        ],
        receipts: vec![],
    }
}

/// Mixed personal+card claim: personal 100.0000, card 200.0000.
fn mixed_claim_spec(fx: &Fx, claim_ref: &str) -> RegisterSpec {
    let mut spec = claim_spec(fx, claim_ref);
    spec.card_party_id = Some(fx.card_party_id);
    spec.lines = vec![
        personal_line("Dinner", "100.0000"),
        card_line("Flight", "200.0000"),
    ];
    spec
}

async fn register(fx: &Fx, key: &str, spec: RegisterSpec) -> serde_json::Value {
    let exec = service::register_claim(&fx.harness.registry, &fx.owner_ctx, key, spec).await;
    committed(&exec)
}

async fn submit(fx: &Fx, key: &str, claim_id: Uuid) -> serde_json::Value {
    let exec = service::submit_claim(
        &fx.harness.registry,
        &fx.owner_ctx,
        key,
        SubmitSpec {
            claim_id,
            policy_set_name: EXPENSE_SET.into(),
            accounting_date: post_date(),
        },
    )
    .await;
    committed(&exec)
}

async fn approve(fx: &Fx, key: &str, claim_id: Uuid) -> serde_json::Value {
    let exec = service::decide_claim(
        &fx.harness.registry,
        &fx.approver_ctx,
        key,
        DecideSpec {
            claim_id,
            decision: "APPROVE".into(),
            reason: None,
        },
    )
    .await;
    committed(&exec)
}

async fn post(fx: &Fx, key: &str, claim_id: Uuid) -> serde_json::Value {
    let exec = service::post_claim(
        &fx.harness.registry,
        &fx.owner_ctx,
        key,
        PostSpec {
            claim_id,
            book_id: fx.book_id,
            accounting_date: post_date(),
            expected_version: 1,
        },
    )
    .await;
    committed(&exec)
}

async fn post_raw(fx: &Fx, key: &str, claim_id: Uuid) -> Result<Execution, ExpenseError> {
    service::post_claim(
        &fx.harness.registry,
        &fx.owner_ctx,
        key,
        PostSpec {
            claim_id,
            book_id: fx.book_id,
            accounting_date: post_date(),
            expected_version: 1,
        },
    )
    .await
}

/// register → submit → approve → post, returning the post result.
async fn posted_claim(fx: &Fx, tag: &str, spec: RegisterSpec) -> serde_json::Value {
    let r = register(fx, &format!("r-{tag}"), spec).await;
    let claim_id: Uuid = r["claim"]["claim_id"].as_str().unwrap().parse().unwrap();
    submit(fx, &format!("s-{tag}"), claim_id).await;
    approve(fx, &format!("a-{tag}"), claim_id).await;
    post(fx, &format!("p-{tag}"), claim_id).await
}

async fn record_payment_to(
    fx: &Fx,
    key: &str,
    party_id: Uuid,
    open_item_id: Uuid,
    amount: &str,
) -> serde_json::Value {
    let exec = settlements::record_payment(
        &fx.harness.registry,
        &fx.owner_ctx,
        key,
        sty::RecordSpec {
            source_ref: key.into(),
            amount: Decimal::from_str(amount).unwrap(),
            currency: "USD".into(),
            party_id,
            book_id: fx.book_id,
            funding_account_id: fx.bank_account_id,
            accounting_date: post_date(),
            channel: sty::PaymentChannel::Manual,
            evidence_id: None,
            provider_source: None,
            beneficiary_id: None,
            targets: vec![sty::PaymentTarget {
                open_item_id,
                amount: Decimal::from_str(amount).unwrap(),
            }],
        },
    )
    .await
    .expect("payment exec");
    let receipt = match &exec {
        Execution::Committed { receipt, .. } | Execution::Replay { receipt, .. } => receipt,
    };
    assert_eq!(receipt.state.as_str(), "SUCCEEDED", "{receipt:?}");
    receipt.result.clone().expect("result json")
}

// ===========================================================================
// Lifecycle proofs
// ===========================================================================

/// register → submit → approve → post: one approved claim creates
/// exactly one employee payable (open item + issued BILL + journal) in
/// the post command's commit; replaying the post is a no-op and never
/// produces a second payable.
#[tokio::test]
async fn approved_claim_posts_exactly_one_payable() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("o01_happy").await else {
        return;
    };
    docs::upsert_series(
        &fx.harness.registry,
        &fx.owner_ctx,
        "s-bill",
        dty::SeriesUpsertSpec {
            kind: dty::DocumentKind::Bill,
            code: "BILL".into(),
            label: "Bill".into(),
            prefix: "BILL-2026-".into(),
            fiscal_profile: dty::FiscalProfile::Strict,
            numbering_scope: dty::NumberingScope::Continuous,
            next_number_start: 1,
            requires_approval: false,
            is_active: true,
        },
    )
    .await
    .unwrap();

    // No post before the approval lifecycle.
    let r = register(&fx, "r-happy", claim_spec(&fx, "EXP-1001")).await;
    let claim_id: Uuid = r["claim"]["claim_id"].as_str().unwrap().parse().unwrap();
    assert_eq!(r["claim"]["lifecycle"].as_str().unwrap(), "DRAFT");
    assert!(r["created"].as_bool().unwrap());
    let early = denied(
        &post_raw(&fx, "p-early", claim_id).await,
        "APPROVAL_REQUIRED",
    );
    assert!(early.contains("post_requires_approved"), "{early}");

    let s = submit(&fx, "s-happy", claim_id).await;
    assert_eq!(s["claim"]["lifecycle"].as_str().unwrap(), "SUBMITTED");
    assert_eq!(s["policy_outcome"].as_str().unwrap(), "ALLOW");
    let approval_id: Uuid = s["approval_id"].as_str().unwrap().parse().unwrap();

    // Re-submit before a decision dedupes onto the bound approval.
    let s2 = submit(&fx, "s-happy-2", claim_id).await;
    let approval_id2: Uuid = s2["approval_id"].as_str().unwrap().parse().unwrap();
    assert_eq!(
        approval_id, approval_id2,
        "re-submit reuses the live approval"
    );

    let d = approve(&fx, "a-happy", claim_id).await;
    assert_eq!(d["approval_state"].as_str().unwrap(), "APPROVED");
    assert_eq!(d["claim"]["lifecycle"].as_str().unwrap(), "APPROVED");

    let p = post(&fx, "p-happy", claim_id).await;
    assert_eq!(p["claim"]["lifecycle"].as_str().unwrap(), "POSTED");
    let open_item: Uuid = p["employee_open_item_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    assert!(
        p["card_open_item_id"].is_null(),
        "no card payable without card lines"
    );
    assert!(p["employee_document_number"]
        .as_str()
        .unwrap()
        .starts_with("BILL-2026-"));
    assert!(p["employee_journal_id"].as_str().is_some());

    // The payable: one open item, 150.0000 original, OPEN, employee party.
    assert_eq!(
        count_where(
            &fx,
            "ap_open_items",
            &format!("WHERE open_item_id = '{open_item}'")
        )
        .await,
        1
    );
    let amount = query_value(
        &fx,
        &format!(
            "SELECT original_amount::text AS v FROM {} WHERE open_item_id = '{open_item}'",
            fx.tenant.table("ap_open_items")
        ),
    )
    .await
    .unwrap();
    assert_eq!(amount, "150.0000");
    assert_eq!(
        count_where(&fx, "expense_card_clearings", "WHERE true").await,
        0,
        "no clearing without card lines"
    );

    // Replay — the same post idempotency key replays the committed
    // receipt and never creates a second payable.
    let p2 = post(&fx, "p-happy", claim_id).await;
    let open_item2: Uuid = p2["employee_open_item_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    assert_eq!(open_item, open_item2);
    assert_eq!(
        count_where(
            &fx,
            "ap_open_items",
            &format!("WHERE origin_header_id IN (SELECT employee_header_id FROM {} WHERE claim_id = '{claim_id}')", fx.tenant.table("expense_claims"))
        )
        .await,
        1,
        "still exactly one payable"
    );

    // A second claim reusing the same employee reference but different
    // facts parks a required conflict WorkItem — never a second row.
    let mut dupe = claim_spec(&fx, "EXP-1001");
    dupe.lines = vec![personal_line("Dinner", "999.0000")];
    let r2 = register(&fx, "r-dup", dupe).await;
    assert!(r2["claim"].is_null(), "conflicting ref is not absorbed");
    assert!(r2["ref_conflict"].as_bool().unwrap());
    assert!(r2["work_item_id"].as_str().is_some());
    assert_eq!(
        count_where(
            &fx,
            "work_items",
            "WHERE item_type = 'expenses.claim_ref_conflict' AND required = true"
        )
        .await,
        1
    );

    // An identical re-registration dedupes onto the anchor.
    let r3 = register(&fx, "r-dup2", claim_spec(&fx, "EXP-1001")).await;
    assert!(!r3["created"].as_bool().unwrap());
    let deduped_id: Uuid = r3["claim"]["claim_id"].as_str().unwrap().parse().unwrap();
    assert_eq!(deduped_id, claim_id);
    assert_eq!(
        count_where(&fx, "expense_claims", "WHERE claim_reference = 'EXP-1001'").await,
        1
    );

    teardown(&fx).await;
}

/// A REJECT decision records the typed outcome, leaves zero payable /
/// journal / allocation rows, and a replayed decide never resurrects
/// the claim.
#[tokio::test]
async fn rejected_claim_never_touches_the_ledger() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("o01_reject").await else {
        return;
    };

    let r = register(&fx, "r-rej", claim_spec(&fx, "EXP-2001")).await;
    let claim_id: Uuid = r["claim"]["claim_id"].as_str().unwrap().parse().unwrap();
    submit(&fx, "s-rej", claim_id).await;

    let exec = service::decide_claim(
        &fx.harness.registry,
        &fx.approver_ctx,
        "a-rej",
        DecideSpec {
            claim_id,
            decision: "REJECT".into(),
            reason: Some("out of policy".into()),
        },
    )
    .await;
    let d = committed(&exec);
    assert_eq!(d["approval_state"].as_str().unwrap(), "REJECTED");
    assert_eq!(d["claim"]["lifecycle"].as_str().unwrap(), "REJECTED");

    // Zero ledger effect.
    assert_eq!(
        count_where(
            &fx,
            "ap_open_items",
            &format!("WHERE origin_header_id IN (SELECT COALESCE(employee_header_id, card_header_id) FROM {} WHERE claim_id = '{claim_id}')", fx.tenant.table("expense_claims"))
        )
        .await,
        0,
        "rejected claim has no payable"
    );
    assert_eq!(
        count_where(&fx, "book_journals", "WHERE true").await,
        0,
        "rejected claim has no journal"
    );
    assert_eq!(
        count_where(&fx, "ap_allocation_events", "WHERE true").await,
        0,
        "no allocation events"
    );

    // Post against a rejected claim is denied; a replayed decide replays
    // the recorded receipt without resurrecting.
    let post_rej = denied(&post_raw(&fx, "p-rej", claim_id).await, "APPROVAL_REQUIRED");
    assert!(
        post_rej.contains("post_requires_approved") || post_rej.contains("transition"),
        "{post_rej}"
    );
    let exec2 = service::decide_claim(
        &fx.harness.registry,
        &fx.approver_ctx,
        "a-rej",
        DecideSpec {
            claim_id,
            decision: "REJECT".into(),
            reason: Some("out of policy".into()),
        },
    )
    .await;
    let d2 = committed(&exec2);
    assert_eq!(d2["claim"]["lifecycle"].as_str().unwrap(), "REJECTED");

    // The employee can still fix and re-submit — a fresh approval.
    let s2 = submit(&fx, "s-rej-2", claim_id).await;
    assert_eq!(s2["claim"]["lifecycle"].as_str().unwrap(), "SUBMITTED");

    teardown(&fx).await;
}

/// Same receipt content on two claims: the second registration flags
/// SUSPECT + parks a required review WorkItem — never a silent merge —
/// and the claim cannot post until a reviewer resolves the flag. A
/// CONFIRMED verdict terminates the claim as DUPLICATE.
#[tokio::test]
async fn duplicate_receipt_flags_review_workitem() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("o01_dup").await else {
        return;
    };
    docs::upsert_series(
        &fx.harness.registry,
        &fx.owner_ctx,
        "s-bill",
        dty::SeriesUpsertSpec {
            kind: dty::DocumentKind::Bill,
            code: "BILL".into(),
            label: "Bill".into(),
            prefix: "BILL-2026-".into(),
            fiscal_profile: dty::FiscalProfile::Strict,
            numbering_scope: dty::NumberingScope::Continuous,
            next_number_start: 1,
            requires_approval: false,
            is_active: true,
        },
    )
    .await
    .unwrap();

    let checksum = "f".repeat(64);
    let mut spec_a = claim_spec(&fx, "EXP-3001");
    spec_a.receipts = vec![receipt(&checksum, "RCP-9", "100.0000")];
    let ra = register(&fx, "r-dup-a", spec_a).await;
    let claim_a: Uuid = ra["claim"]["claim_id"].as_str().unwrap().parse().unwrap();
    assert_eq!(ra["claim"]["duplicate_state"].as_str().unwrap(), "NONE");

    let mut spec_b = claim_spec(&fx, "EXP-3002");
    spec_b.receipts = vec![receipt(&checksum, "RCP-9", "100.0000")];
    let rb = register(&fx, "r-dup-b", spec_b).await;
    let claim_b: Uuid = rb["claim"]["claim_id"].as_str().unwrap().parse().unwrap();
    assert_ne!(claim_a, claim_b, "both claims exist — no merge");
    assert_eq!(rb["claim"]["duplicate_state"].as_str().unwrap(), "SUSPECT");
    assert!(
        rb["suspect_of_claim_ids"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v.as_str().unwrap() == claim_a.to_string()),
        "B flags A as the collision source"
    );
    let work_item: Uuid = rb["work_item_id"].as_str().unwrap().parse().unwrap();
    assert_eq!(
        count_where(
            &fx,
            "work_items",
            &format!(
                "WHERE work_item_id = '{work_item}' AND item_type = 'expenses.receipt_duplicate' AND required = true"
            )
        )
        .await,
        1
    );
    // The flagged claim is registered in the event journal.
    assert_eq!(
        count_where(
            &fx,
            "expense_claim_events",
            &format!("WHERE claim_id = '{claim_b}' AND kind = 'DUPLICATE_FLAGGED'")
        )
        .await,
        1
    );

    // B can submit (the flag is recorded on the claim) but cannot post
    // while SUSPECT — the linearization point refuses it.
    submit(&fx, "s-dup-b", claim_b).await;
    approve(&fx, "a-dup-b", claim_b).await;
    let blocked_reason = denied(&post_raw(&fx, "p-dup-b", claim_b).await, "FORBIDDEN");
    assert!(
        blocked_reason.contains("duplicate_review_pending"),
        "{blocked_reason}"
    );

    // Reviewer override clears the flag and resolves the WorkItem.
    let exec = service::resolve_duplicate_claim(
        &fx.harness.registry,
        &fx.owner_ctx,
        "res-dup-b",
        ResolveDuplicateSpec {
            claim_id: claim_b,
            resolution: "OVERRIDDEN".into(),
            reason: Some("distinct purchases, same merchant batch".into()),
        },
    )
    .await;
    let res = committed(&exec);
    assert_eq!(
        res["claim"]["duplicate_state"].as_str().unwrap(),
        "OVERRIDDEN"
    );
    let p = post(&fx, "p-dup-b", claim_b).await;
    assert_eq!(p["claim"]["lifecycle"].as_str().unwrap(), "POSTED");

    // CONFIRMED terminates the claim as DUPLICATE — never posts, never
    // an employee payable.
    let mut spec_c = claim_spec(&fx, "EXP-3003");
    spec_c.receipts = vec![receipt(&checksum, "RCP-9", "100.0000")];
    let rc = register(&fx, "r-dup-c", spec_c).await;
    let claim_c: Uuid = rc["claim"]["claim_id"].as_str().unwrap().parse().unwrap();
    let exec = service::resolve_duplicate_claim(
        &fx.harness.registry,
        &fx.owner_ctx,
        "res-dup-c",
        ResolveDuplicateSpec {
            claim_id: claim_c,
            resolution: "CONFIRMED".into(),
            reason: Some("same receipt re-used".into()),
        },
    )
    .await;
    let res = committed(&exec);
    assert_eq!(res["claim"]["lifecycle"].as_str().unwrap(), "DUPLICATE");
    assert_eq!(
        res["claim"]["duplicate_state"].as_str().unwrap(),
        "CONFIRMED"
    );
    let post_c = denied(
        &post_raw(&fx, "p-dup-c", claim_c).await,
        "APPROVAL_REQUIRED",
    );
    assert!(
        post_c.contains("DUPLICATE") || post_c.contains("transition"),
        "{post_c}"
    );
    assert_eq!(
        count_where(&fx, "ap_open_items", "WHERE lifecycle != 'CLOSED'").await,
        1,
        "only claim B's payable exists"
    );

    teardown(&fx).await;
}

/// Mixed personal + corporate-card claim: the post materializes TWO
/// payables (employee 100.0000, card program 200.0000) plus a card
/// clearing row — the card half never touches employee reimbursement.
#[tokio::test]
async fn personal_and_card_paid_lines_split() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("o01_split").await else {
        return;
    };
    docs::upsert_series(
        &fx.harness.registry,
        &fx.owner_ctx,
        "s-bill",
        dty::SeriesUpsertSpec {
            kind: dty::DocumentKind::Bill,
            code: "BILL".into(),
            label: "Bill".into(),
            prefix: "BILL-2026-".into(),
            fiscal_profile: dty::FiscalProfile::Strict,
            numbering_scope: dty::NumberingScope::Continuous,
            next_number_start: 1,
            requires_approval: false,
            is_active: true,
        },
    )
    .await
    .unwrap();

    let p = posted_claim(&fx, "split", mixed_claim_spec(&fx, "EXP-4001")).await;
    let claim_id: Uuid = p["claim"]["claim_id"].as_str().unwrap().parse().unwrap();
    let emp_item: Uuid = p["employee_open_item_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let card_item: Uuid = p["card_open_item_id"].as_str().unwrap().parse().unwrap();
    assert_ne!(emp_item, card_item);

    let emp_amt = query_value(
        &fx,
        &format!(
            "SELECT original_amount::text AS v FROM {} WHERE open_item_id = '{emp_item}'",
            fx.tenant.table("ap_open_items")
        ),
    )
    .await
    .unwrap();
    let card_amt = query_value(
        &fx,
        &format!(
            "SELECT original_amount::text AS v FROM {} WHERE open_item_id = '{card_item}'",
            fx.tenant.table("ap_open_items")
        ),
    )
    .await
    .unwrap();
    assert_eq!(emp_amt, "100.0000", "personal half only");
    assert_eq!(card_amt, "200.0000", "card half only");

    // The card item belongs to the card party, the employee item to the
    // employee — a card-paid line producing an employee payable would
    // break this.
    let emp_party = query_value(
        &fx,
        &format!(
            "SELECT party_id::text AS v FROM {} WHERE open_item_id = '{emp_item}'",
            fx.tenant.table("ap_open_items")
        ),
    )
    .await
    .unwrap();
    let card_party = query_value(
        &fx,
        &format!(
            "SELECT party_id::text AS v FROM {} WHERE open_item_id = '{card_item}'",
            fx.tenant.table("ap_open_items")
        ),
    )
    .await
    .unwrap();
    assert_eq!(emp_party, fx.employee_id.to_string());
    assert_eq!(card_party, fx.card_party_id.to_string());

    // Clearing row: OUTSTANDING until the card payable settles.
    let clearing_id: Uuid = query_value(
        &fx,
        &format!(
            "SELECT clearing_id::text AS v FROM {} WHERE claim_id = '{claim_id}'",
            fx.tenant.table("expense_card_clearings")
        ),
    )
    .await
    .unwrap()
    .parse()
    .unwrap();
    let state = query_value(
        &fx,
        &format!(
            "SELECT state AS v FROM {} WHERE clearing_id = '{clearing_id}'",
            fx.tenant.table("expense_card_clearings")
        ),
    )
    .await
    .unwrap();
    assert_eq!(state, "OUTSTANDING");

    // Reimburse the employee half; the claim syncs to PARTIAL (the card
    // half is not the employee's reimbursement).
    record_payment_to(&fx, "pay-emp", fx.employee_id, emp_item, "100.0000").await;
    let exec = service::sync_claim(
        &fx.harness.registry,
        &fx.owner_ctx,
        "sync-1",
        SyncSpec { claim_id },
    )
    .await;
    let synced = committed(&exec);
    assert_eq!(
        synced["claim"]["reimbursed_total"].as_str().unwrap(),
        "100.0000"
    );
    assert_eq!(
        synced["claim"]["reimbursement_state"].as_str().unwrap(),
        "FULL",
        "the employee's reimbursable half is fully settled"
    );

    // Settle the card payable (statement payment) then clear.
    record_payment_to(&fx, "pay-card", fx.card_party_id, card_item, "200.0000").await;
    let exec = service::clear_card(
        &fx.harness.registry,
        &fx.owner_ctx,
        "clear-1",
        CardClearSpec { clearing_id },
    )
    .await;
    let cleared = committed(&exec);
    assert_eq!(cleared["clearing"]["state"].as_str().unwrap(), "CLEARED");
    assert!(cleared["clearing"]["cleared_payment_id"].as_str().is_some());

    teardown(&fx).await;
}

/// Rate profiles are versioned with effective dates: a mileage line
/// computes from the ACTIVE profile's rate for the expense date; a
/// re-pinned profile revision reprices new claims only; the declared
/// amount must equal the computed amount when supplied; an unconfigured
/// (kind, category, date) refuses rather than inventing a rate.
#[tokio::test]
async fn mileage_rates_version_by_effective_date() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("o01_rates").await else {
        return;
    };

    let rate = |from: &str, to: Option<&str>, amt: &str| PolicyRateSpec {
        rate_kind: RateKind::Mileage,
        category: Some("CAR".into()),
        currency: "USD".into(),
        rate: amt.into(),
        unit: "KM".into(),
        effective_from: context::AccountingDate::parse(from).unwrap(),
        effective_to: to.map(|d| context::AccountingDate::parse(d).unwrap()),
    };

    // v1: 0.50/km from 2026-01-01; v2: 0.60/km from 2026-06-01.
    let exec = service::upsert_policy(
        &fx.harness.registry,
        &fx.owner_ctx,
        "pol-v1",
        PolicyUpsertSpec {
            name: "travel".into(),
            description: Some("v1".into()),
            rates: vec![rate("2026-01-01", None, "0.5000")],
            activate: true,
        },
    )
    .await;
    let r1 = committed(&exec);
    assert_eq!(r1["profile"]["status"].as_str().unwrap(), "ACTIVE");
    assert_eq!(r1["profile"]["revision"].as_i64().unwrap(), 1);

    // 100 km on 2026-06-01 → 50.0000 under v1.
    let mileage_line = |date: &str| ClaimLineSpec {
        description: "Mileage".into(),
        expense_date: context::AccountingDate::parse(date).unwrap(),
        category: "CAR".into(),
        paid_by: PaidBy::Personal,
        amount: None,
        quantity: Some("100.0000".into()),
        rate_kind: Some(RateKind::Mileage),
        account_id: None,
        tax_code: None,
    };
    let mut spec1 = claim_spec(&fx, "EXP-5001");
    spec1.lines = vec![mileage_line("2026-06-01")];
    let r = register(&fx, "r-rate-1", spec1).await;
    assert_eq!(r["claim"]["personal_total"].as_str().unwrap(), "50.0000");
    assert_eq!(r["claim"]["mileage_total"].as_str().unwrap(), "50.0000");

    // A declared amount that doesn't match the computed amount fails.
    let mut spec_bad = claim_spec(&fx, "EXP-5002");
    let mut bad = mileage_line("2026-06-01");
    bad.amount = Some("51.0000".into());
    spec_bad.lines = vec![bad];
    let exec =
        service::register_claim(&fx.harness.registry, &fx.owner_ctx, "r-rate-bad", spec_bad).await;
    let err = exec.expect_err("mismatched declared amount");
    assert_eq!(err.code(), "FORBIDDEN");
    assert!(
        err.reason().contains("rated_amount_mismatch"),
        "{}",
        err.reason()
    );

    // v2 activates 0.60/km from 2026-06-01 — the earlier window closes.
    let exec = service::upsert_policy(
        &fx.harness.registry,
        &fx.owner_ctx,
        "pol-v2",
        PolicyUpsertSpec {
            name: "travel".into(),
            description: Some("v2".into()),
            rates: vec![
                rate("2026-01-01", Some("2026-06-01"), "0.5000"),
                rate("2026-06-01", None, "0.6000"),
            ],
            activate: true,
        },
    )
    .await;
    let r2 = committed(&exec);
    assert_eq!(r2["profile"]["revision"].as_i64().unwrap(), 2);
    assert_eq!(
        count_where(&fx, "expense_policy_profiles", "WHERE status = 'ACTIVE'").await,
        1,
        "one ACTIVE profile per entity"
    );

    // Same expense date now prices at 0.60 → 60.0000; a May date still
    // resolves v1's 0.50.
    let mut spec2 = claim_spec(&fx, "EXP-5003");
    spec2.lines = vec![mileage_line("2026-06-01")];
    let r = register(&fx, "r-rate-2", spec2).await;
    assert_eq!(r["claim"]["personal_total"].as_str().unwrap(), "60.0000");
    let mut spec3 = claim_spec(&fx, "EXP-5004");
    spec3.lines = vec![mileage_line("2026-05-15")];
    let r = register(&fx, "r-rate-3", spec3).await;
    assert_eq!(r["claim"]["personal_total"].as_str().unwrap(), "50.0000");

    // An unconfigured rate kind refuses — no model-fabricated rate.
    let mut spec4 = claim_spec(&fx, "EXP-5005");
    spec4.lines = vec![ClaimLineSpec {
        description: "Per diem".into(),
        expense_date: report_date(),
        category: "MEALS".into(),
        paid_by: PaidBy::Personal,
        amount: None,
        quantity: Some("2.0000".into()),
        rate_kind: Some(RateKind::PerDiem),
        account_id: None,
        tax_code: None,
    }];
    let exec =
        service::register_claim(&fx.harness.registry, &fx.owner_ctx, "r-rate-none", spec4).await;
    let err = exec.expect_err("unconfigured rate");
    assert_eq!(err.code(), "FORBIDDEN");
    assert!(
        err.reason().contains("rate_not_configured"),
        "{}",
        err.reason()
    );

    teardown(&fx).await;
}

/// N concurrent posts of one approved claim: the approval-bound digest
/// + the claim row lock linearize them — exactly one commits the
/// payable; every other is denied (never two open items, never two
/// journals).
#[tokio::test]
async fn concurrent_posts_commit_single_payable() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("o01_race").await else {
        return;
    };
    docs::upsert_series(
        &fx.harness.registry,
        &fx.owner_ctx,
        "s-bill",
        dty::SeriesUpsertSpec {
            kind: dty::DocumentKind::Bill,
            code: "BILL".into(),
            label: "Bill".into(),
            prefix: "BILL-2026-".into(),
            fiscal_profile: dty::FiscalProfile::Strict,
            numbering_scope: dty::NumberingScope::Continuous,
            next_number_start: 1,
            requires_approval: false,
            is_active: true,
        },
    )
    .await
    .unwrap();

    let r = register(&fx, "r-race", claim_spec(&fx, "EXP-6001")).await;
    let claim_id: Uuid = r["claim"]["claim_id"].as_str().unwrap().parse().unwrap();
    submit(&fx, "s-race", claim_id).await;
    approve(&fx, "a-race", claim_id).await;

    const N: usize = 3;
    let gate = Arc::new(RaceGate::new(N));
    let mut handles = Vec::new();
    for i in 0..N {
        let reg = fx.harness.registry.clone();
        let ctx = fx.owner_ctx.clone();
        let book_id = fx.book_id;
        let g = gate.clone();
        handles.push(tokio::spawn(async move {
            g.wait().await;
            service::post_claim(
                &reg,
                &ctx,
                &format!("race-p-{i}"),
                PostSpec {
                    claim_id,
                    book_id,
                    accounting_date: context::AccountingDate::parse(POST_DATE).unwrap(),
                    expected_version: 1,
                },
            )
            .await
        }));
    }
    let mut ok = 0usize;
    let mut denied_posts = 0usize;
    for h in handles {
        match h.await.unwrap() {
            Ok(Execution::Committed { receipt, .. }) | Ok(Execution::Replay { receipt, .. }) => {
                match receipt.state.as_str() {
                    "SUCCEEDED" => ok += 1,
                    "DENIED" => {
                        denied_posts += 1;
                        assert!(
                            matches!(
                                receipt.error_code.as_deref(),
                                Some(
                                    "APPROVAL_REQUIRED"
                                        | "FORBIDDEN"
                                        | "VERSION_CONFLICT"
                                        | "RETRYABLE_CONFLICT"
                                        | "IDEMPOTENCY_CONFLICT"
                                )
                            ),
                            "unexpected denial: {receipt:?}"
                        );
                    }
                    other => panic!("unexpected state {other}"),
                }
            }
            Err(e) => {
                denied_posts += 1;
                assert!(
                    matches!(
                        e.code(),
                        "APPROVAL_REQUIRED"
                            | "FORBIDDEN"
                            | "VERSION_CONFLICT"
                            | "RETRYABLE_CONFLICT"
                            | "IDEMPOTENCY_CONFLICT"
                    ),
                    "unexpected error {e:?}"
                );
            }
        }
    }
    assert_eq!(ok, 1, "exactly one post commits");
    assert_eq!(denied_posts, N - 1);
    assert_eq!(
        count_where(&fx, "ap_open_items", "WHERE lifecycle != 'CLOSED'").await,
        1,
        "single payable materialized"
    );
    assert_eq!(
        count_where(&fx, "expense_claims", "WHERE lifecycle = 'POSTED'").await,
        1
    );

    teardown(&fx).await;
}

/// A policy DENY is a recorded denial — the decision row + the claim's
/// policy stamps commit as evidence; the claim stays DRAFT; no approval
/// is bound and no draft postings survive.
#[tokio::test]
async fn policy_deny_is_recorded_and_never_posts() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("o01_deny").await else {
        return;
    };

    // 60000.0000 trip — matches the deny rule.
    let mut spec = claim_spec(&fx, "EXP-7001");
    spec.lines = vec![personal_line("Charter", "60000.0000")];
    let r = register(&fx, "r-deny", spec).await;
    let claim_id: Uuid = r["claim"]["claim_id"].as_str().unwrap().parse().unwrap();

    let exec = service::submit_claim(
        &fx.harness.registry,
        &fx.owner_ctx,
        "s-deny",
        SubmitSpec {
            claim_id,
            policy_set_name: EXPENSE_SET.into(),
            accounting_date: post_date(),
        },
    )
    .await;
    let d = denied(&exec, "policy_denied");
    assert!(d.to_lowercase().contains("denied"), "{d}");

    // Committed evidence: policy stamps on the claim + the decision row
    // + a POLICY_DENIED event; the claim stays DRAFT and never binds an
    // approval.
    let claim = query_value(
        &fx,
        &format!(
            "SELECT lifecycle || '|' || COALESCE(policy_outcome,'-') AS v FROM {} WHERE claim_id = '{claim_id}'",
            fx.tenant.table("expense_claims")
        ),
    )
    .await
    .unwrap();
    assert_eq!(claim, "DRAFT|DENY");
    assert_eq!(
        count_where(
            &fx,
            "policy_decisions",
            "WHERE command_type = 'expenses.claim.post' AND outcome = 'DENY'"
        )
        .await,
        1
    );
    assert_eq!(
        count_where(
            &fx,
            "expense_claim_events",
            &format!("WHERE claim_id = '{claim_id}' AND kind = 'POLICY_DENIED'")
        )
        .await,
        1
    );
    assert_eq!(
        count_where(&fx, "approvals", "WHERE operation = 'expenses.claim.post'").await,
        0,
        "no approval bound on a denied claim"
    );
    denied(
        &post_raw(&fx, "p-deny", claim_id).await,
        "APPROVAL_REQUIRED",
    );

    teardown(&fx).await;
}

/// Void lifecycle: a fully-unsettled posted claim voids both issued
/// documents through the mirrored reversal journal, closes both payables
/// via VOID_ABSORB, absorbs the clearing, and marks the claim VOIDED. A
/// partially-reimbursed claim refuses to void.
#[tokio::test]
async fn posted_claim_voids_through_correction_lifecycle() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("o01_void").await else {
        return;
    };
    docs::upsert_series(
        &fx.harness.registry,
        &fx.owner_ctx,
        "s-bill",
        dty::SeriesUpsertSpec {
            kind: dty::DocumentKind::Bill,
            code: "BILL".into(),
            label: "Bill".into(),
            prefix: "BILL-2026-".into(),
            fiscal_profile: dty::FiscalProfile::Strict,
            numbering_scope: dty::NumberingScope::Continuous,
            next_number_start: 1,
            requires_approval: false,
            is_active: true,
        },
    )
    .await
    .unwrap();

    // A partially-paid claim refuses to void.
    let p1 = posted_claim(&fx, "v1", claim_spec(&fx, "EXP-8001")).await;
    let claim1: Uuid = p1["claim"]["claim_id"].as_str().unwrap().parse().unwrap();
    let item1: Uuid = p1["employee_open_item_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    record_payment_to(&fx, "pay-v1", fx.employee_id, item1, "50.0000").await;
    let exec = service::void_claim(
        &fx.harness.registry,
        &fx.owner_ctx,
        "v-paid",
        VoidSpec {
            claim_id: claim1,
            book_id: fx.book_id,
            reason: "reissue".into(),
            accounting_date: post_date(),
        },
    )
    .await;
    let denied_void = denied(&exec, "FORBIDDEN");
    assert!(denied_void.contains("allocation"), "{denied_void}");

    // Unsettled claim voids end-to-end.
    let p2 = posted_claim(&fx, "v2", mixed_claim_spec(&fx, "EXP-8002")).await;
    let claim2: Uuid = p2["claim"]["claim_id"].as_str().unwrap().parse().unwrap();
    let exec = service::void_claim(
        &fx.harness.registry,
        &fx.owner_ctx,
        "v-full",
        VoidSpec {
            claim_id: claim2,
            book_id: fx.book_id,
            reason: "submitted in error".into(),
            accounting_date: post_date(),
        },
    )
    .await;
    let v = committed(&exec);
    assert_eq!(v["claim"]["lifecycle"].as_str().unwrap(), "VOIDED");
    assert!(v["employee_void_journal_id"].as_str().is_some());
    assert!(v["card_void_journal_id"].as_str().is_some());
    assert_eq!(
        count_where(
            &fx,
            "ap_open_items",
            &format!("WHERE lifecycle = 'CLOSED' AND open_amount = 0 AND origin_header_id IN (SELECT h FROM (SELECT employee_header_id AS h FROM {} WHERE claim_id = '{claim2}' UNION ALL SELECT card_header_id FROM {} WHERE claim_id = '{claim2}') s)", fx.tenant.table("expense_claims"), fx.tenant.table("expense_claims"))
        )
        .await,
        2,
        "both payables absorbed closed"
    );
    let cstate = query_value(
        &fx,
        &format!(
            "SELECT state AS v FROM {} WHERE claim_id = '{claim2}'",
            fx.tenant.table("expense_card_clearings")
        ),
    )
    .await
    .unwrap();
    assert_eq!(cstate, "ABSORBED");
    assert_eq!(
        count_where(
            &fx,
            "expense_claim_events",
            &format!("WHERE claim_id = '{claim2}' AND kind = 'VOIDED'")
        )
        .await,
        1
    );

    teardown(&fx).await;
}

/// Phase 5c, requirements 1.1 and 2.11.4: under a determining registration a
/// posted claim's bill lines are source-attested. Each keeps the code its
/// claim line names (or no tax) as `MANUAL`, with the reason `From expense
/// claim <reference>`, and the post succeeds: the counterparty is the
/// employee, not the supplier, so nothing is determined against it and
/// nothing is refused.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn claim_bill_lines_are_source_attested_under_a_determining_registration() {
    use sea_orm::TransactionTrait;

    if skip() {
        return;
    }
    let Some(fx) = fixture("o01_taxdet").await else {
        return;
    };
    docs::upsert_series(
        &fx.harness.registry,
        &fx.owner_ctx,
        "s-bill-taxdet",
        dty::SeriesUpsertSpec {
            kind: dty::DocumentKind::Bill,
            code: "BILL".into(),
            label: "Bill".into(),
            prefix: "BILL-2026-".into(),
            fiscal_profile: dty::FiscalProfile::Strict,
            numbering_scope: dty::NumberingScope::Continuous,
            next_number_start: 1,
            requires_approval: false,
            is_active: true,
        },
    )
    .await
    .unwrap();

    // A determining India registration: the candidate `in-gst 2026.2.0`.
    let pack =
        core_lib::tax::pack::parse_pack(include_str!("../../tests/fixtures/in-gst-2026.2.0.json"))
            .expect("fixture pack");
    let manifest = core_lib::tax::store::export_manifest(
        &pack,
        "IN",
        &core_lib::tax::store::ExportOptions {
            source_ref: "test:in-gst-2026.2.0",
            source_label: "Fixture",
            accessed_on: "2026-11-20",
            reviewed: true,
        },
    )
    .expect("manifest");
    let conn = fx.harness.pool_conn().await;
    let tx = conn.begin().await.expect("begin");
    tx.execute_unprepared(&format!(
        "SET LOCAL search_path TO \"{}\", public",
        fx.tenant.schema
    ))
    .await
    .expect("search_path");
    core_lib::finance::extensions::install::install_reviewed_pack_tx(
        &tx,
        fx.owner_ctx.entity_id(),
        &manifest,
        "claims-taxdet-test",
        chrono::Utc::now().date_naive(),
    )
    .await
    .expect("install pack");
    tx.commit().await.expect("commit");
    let enabled = core_lib::tax::commands::enable(
        &fx.harness.registry,
        &fx.owner_ctx,
        "enable-in-gst",
        core_lib::tax::EnableRequest {
            pack_id: "in-gst".into(),
            jurisdiction: "IN".into(),
            registration_number: "27AAPFU0939F1ZV".into(),
            account_map: Default::default(),
        },
    )
    .await
    .expect("enable");
    committed_wf(&Ok(enabled));

    let mut spec = claim_spec(&fx, "EXP-TAX-1");
    spec.lines = vec![
        ClaimLineSpec {
            tax_code: Some("EXP0".into()),
            ..personal_line("Conference fee", "100.0000")
        },
        personal_line("Taxi", "50.0000"),
        ClaimLineSpec {
            tax_code: Some("GST0".into()),
            ..personal_line("Stationery", "25.0000")
        },
    ];
    let posted = posted_claim(&fx, "taxdet", spec).await;
    assert_eq!(posted["claim"]["lifecycle"].as_str().unwrap(), "POSTED");

    let lines = query_value(
        &fx,
        &format!(
            "SELECT json_agg(json_build_object('source', l.tax_source, 'code', l.tax_code, \
                    'reason', l.tax_reason) ORDER BY l.ordinal)::text AS v \
             FROM {} l JOIN {} c ON c.employee_header_id = l.header_id \
             WHERE c.claim_reference = 'EXP-TAX-1'",
            fx.tenant.table("commercial_lines_v2"),
            fx.tenant.table("expense_claims"),
        ),
    )
    .await
    .expect("bill lines");
    let lines: serde_json::Value = serde_json::from_str(&lines).expect("json");
    let lines = lines.as_array().expect("array");
    assert_eq!(lines.len(), 3);
    let expected = [Some("EXP0"), None, Some("GST0")];
    for (line, code) in lines.iter().zip(expected) {
        assert_eq!(line["source"], "MANUAL", "{line}");
        assert_eq!(line["code"].as_str(), code, "{line}");
        assert_eq!(line["reason"], "From expense claim EXP-TAX-1", "{line}");
    }

    teardown(&fx).await;
}
