//! C04 real-Postgres proofs for the payables lane (handoff §11,
//! §25): bill intake against a vendor party + vendor-supplied
//! reference, the P10 approval lifecycle gating `post` (approve →
//! issue → open payable item in one commit; reject never posts; an
//! unapproved bill cannot post), duplicate vendor+reference detection
//! via required conflict WorkItems (never a silent merge), the
//! beneficiary detail revision pinned at request time and re-verified
//! at post, allocation-events-are-truth balances that never drive an
//! open item negative, concurrent submits/posts linearizing under the
//! row locks, holds, write-offs, and the void-absorb close — all
//! through the real `uow::execute` with receipts.
//!
//! `#[path]`-include of the module's own `mod.rs` — identical bytes to
//! the post-wiring build (`super::` inside resolves under `payables`,
//! `crate::` through the shims). The tenant DDL the tests apply is the
//! same byte-identical `payables::ddl::TENANT_DDL` proposed for the
//! tenant_template migration.

#[path = "common/bank_details.rs"]
mod bank_details;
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
    pub mod payment_runs {
        pub use core_lib::finance::payment_runs::*;
    }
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
    pub mod settlements {
        pub use core_lib::finance::settlements::*;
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
}

#[allow(dead_code)]
#[path = "../../src/finance/payables/mod.rs"]
pub mod payables;

use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, Statement};
use uuid::Uuid;

use core_lib::finance::commands::uow::Execution;
use core_lib::finance::commercial::documents::service as docs;
use core_lib::finance::commercial::documents::types as dty;
use core_lib::finance::commercial::master_data::service as md;
use core_lib::finance::commercial::master_data::types as mdty;
use core_lib::finance::{authorization, context, identity};
use core_lib::workspaces::OWNER_SCOPES;
use finance_harness::barriers::RaceGate;
use finance_harness::fixtures::{FinanceHarness, TenantFixture};

use payables::error::PayableError;
use payables::service;
use payables::types::*;

fn skip() -> bool {
    common::docker_tests_disabled()
}

const POST_DATE: &str = "2026-06-15";
const BILL_DATE: &str = "2026-06-01";

// ---------------------------------------------------------------------------
// fixture — same kernel stack as the C02/C03 proofs plus the payables
// DDL, a VENDOR party, a second vendor, and a distinct approver
// principal (SoD `requester_neq_approver` needs two principals).
// ---------------------------------------------------------------------------

struct Fx {
    harness: FinanceHarness,
    tenant: TenantFixture,
    book_id: Uuid,
    party_id: Uuid,
    terms_id: Uuid,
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
    // The C04 bytes-under-test — same file as the proposed migration.
    ht.exec(payables::ddl::TENANT_DDL)
        .await
        .expect("payables ddl");
    ht.exec(&bank_details::setup(
        mapped.entity_id,
        &[
            ("vault:bank/orig-v1", "3000"),
            ("vault:bank/rotated-v2", "4444"),
            ("vault:bank/pay-v1", "3000"),
            ("vault:bank/pay-v2", "4444"),
        ],
    ))
    .await
    .expect("sealed accounts");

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
    context::create_fiscal_period(
        &ht.tx,
        &context::NewFiscalPeriod {
            fiscal_year_id: year.id,
            book_id: book.id,
            seq: 7,
            name: "2026-07".into(),
            start_date: context::AccountingDate::parse("2026-07-01").unwrap(),
            end_date: context::AccountingDate::parse("2026-08-01").unwrap(),
        },
    )
    .await
    .expect("fiscal period july");

    ht.exec(
        "INSERT INTO chart_of_accounts \
         (account_number, account_name, account_type, current_balance, is_active) \
         VALUES \
         ('1200','Accounts receivable','ASSET',0,true), \
         ('2100','Accounts payable','LIABILITY',0,true), \
         ('4000','Revenue','REVENUE',0,true), \
         ('5000','Expense','EXPENSE',0,true), \
         ('2300','Tax payable','LIABILITY',0,true), \
         ('1400','Tax receivable','ASSET',0,true)",
    )
    .await
    .expect("chart seed");

    ht.exec(
        "INSERT INTO tax_codes (code, name, jurisdiction, inclusive, components, is_active) \
         VALUES \
         ('GST18','GST 18','IN',false,'[{\"name\":\"CGST\",\"rate\":\"9\",\"account_number\":\"2300\"},{\"name\":\"SGST\",\"rate\":\"9\",\"account_number\":\"2300\"}]',true), \
         ('VAT20','VAT 20','GB',false,'[{\"name\":\"VAT\",\"rate\":\"20\",\"account_number\":\"2300\"}]',true)",
    )
    .await
    .expect("tax codes seed");

    let cmd = Uuid::new_v4();
    let party_id = Uuid::new_v4();
    let party2_id = Uuid::new_v4();
    for (pid, name) in [
        (party_id, "Vendor Corp"),
        (party2_id, "Second Supplier LLC"),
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
             VALUES ('{}', '{}', '{pid}', 'VENDOR', '{cmd}')",
            Uuid::new_v4(),
            mapped.entity_id
        ))
        .await
        .expect("party role seed");
    }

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
        ("AR_CONTROL", "1200"),
        ("AP_CONTROL", "2100"),
        ("REVENUE_DEFAULT", "4000"),
        ("EXPENSE_DEFAULT", "5000"),
        ("TAX_PAYABLE", "2300"),
        ("TAX_RECEIVABLE", "1400"),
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

    let owner_ctx = authorization::resolve_rest(
        &harness.registry,
        &tenant.ctx(&owner.to_string()),
        &authorization::RequestSelection {
            entity_id: Some(mapped.entity_id),
            book_id: Some(book.id),
            correlation_id: Some("corr-c04".into()),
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
            correlation_id: Some("corr-c04-approver".into()),
            causation_id: None,
        },
    )
    .await
    .expect("approver ctx");

    Some(Fx {
        harness,
        tenant,
        book_id: book.id,
        party_id,
        terms_id,
        owner_ctx,
        approver_ctx,
    })
}

async fn catalog_insert_user(h: &FinanceHarness, user: Uuid) {
    h.registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.users (id,email,password_hash,first_name,last_name) \
             VALUES ('{user}','{user}@payables.test','!external-auth','','') \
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

fn committed(exec: &Result<Execution, PayableError>) -> serde_json::Value {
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
    let exec = exec.as_ref().expect("execution");
    let receipt = match exec {
        Execution::Committed { receipt, .. } | Execution::Replay { receipt, .. } => receipt,
    };
    assert_eq!(receipt.state.as_str(), "SUCCEEDED", "{receipt:?}");
    receipt.result.clone().expect("result json")
}

fn committed_md(
    exec: Result<Execution, core_lib::finance::commercial::master_data::MasterDataError>,
) -> serde_json::Value {
    let exec = exec.as_ref().expect("execution");
    let receipt = match exec {
        Execution::Committed { receipt, .. } | Execution::Replay { receipt, .. } => receipt,
    };
    assert_eq!(receipt.state.as_str(), "SUCCEEDED", "{receipt:?}");
    receipt.result.clone().expect("result json")
}

fn denied(exec: &Result<Execution, PayableError>, code: &str) -> String {
    match exec {
        Ok(Execution::Committed { receipt, .. }) => {
            assert_eq!(receipt.state.as_str(), "DENIED", "{receipt:?}");
            assert_eq!(receipt.error_code.as_deref(), Some(code), "{receipt:?}");
            receipt.error_reason.clone().unwrap_or_default()
        }
        Ok(Execution::Replay { receipt, .. }) => {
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

fn series(kind: dty::DocumentKind, code: &str) -> dty::SeriesUpsertSpec {
    dty::SeriesUpsertSpec {
        kind,
        code: code.into(),
        label: format!("{code} series"),
        prefix: format!("{code}-2026-"),
        fiscal_profile: dty::FiscalProfile::Strict,
        numbering_scope: dty::NumberingScope::Continuous,
        next_number_start: 1,
        requires_approval: false,
        is_active: true,
    }
}

fn line(desc: &str, qty: &str, price: &str, tax: Option<&str>) -> dty::DraftLineSpec {
    dty::DraftLineSpec {
        tax: Default::default(),
        catalog_item_id: None,
        description: desc.into(),
        quantity: qty.into(),
        unit_price: price.into(),
        uom_code: None,
        discount_percent: None,
        tax_code: tax.map(str::to_string),
        tax_mode: None,
        account_id: None,
        dimension_set_id: None,
        source_line_ref: None,
    }
}

/// The standard bill: 3060.0000 gross (2600 net / 460 tax).
fn bill_spec(fx: &Fx, party: Uuid) -> dty::DraftSpec {
    dty::DraftSpec {
        tax: Default::default(),
        kind: dty::DocumentKind::Bill,
        party_id: party,
        book_id: fx.book_id,
        series_id: None,
        currency: "USD".into(),
        payment_terms_id: Some(fx.terms_id),
        due_date: None,
        original_header_id: None,
        independent_credit_reason: None,
        doc_discount_percent: None,
        doc_discount_amount: None,
        memo: "vendor bill".into(),
        source_channel: "API".into(),
        lines: vec![
            line("Materials", "2.00000000", "1000.00000000", Some("GST18")),
            line("Freight", "1.00000000", "500.00000000", Some("VAT20")),
            line("Misc", "1.00000000", "100.00000000", None),
        ],
    }
}

fn small_bill_spec(fx: &Fx, party: Uuid) -> dty::DraftSpec {
    dty::DraftSpec {
        tax: Default::default(),
        lines: vec![line("Materials", "1.00000000", "1000.00000000", None)],
        ..bill_spec(fx, party)
    }
}

fn post_date() -> context::AccountingDate {
    context::AccountingDate::parse(POST_DATE).unwrap()
}

async fn draft(fx: &Fx, key: &str, spec: dty::DraftSpec) -> (Uuid, i64) {
    let exec = docs::draft_document(&fx.harness.registry, &fx.owner_ctx, key, spec)
        .await
        .expect("draft command");
    let r = committed_doc(Ok(exec));
    (
        r["header_id"].as_str().unwrap().parse().unwrap(),
        r["row_version"].as_i64().unwrap(),
    )
}

async fn draft_bill(fx: &Fx, tag: &str) -> (Uuid, i64) {
    draft(fx, &format!("d-{tag}"), bill_spec(fx, fx.party_id)).await
}

async fn register(fx: &Fx, key: &str, header_id: Uuid, vendor_ref: &str) -> serde_json::Value {
    let exec = service::register_bill(
        &fx.harness.registry,
        &fx.owner_ctx,
        key,
        RegisterSpec {
            header_id,
            vendor_reference: vendor_ref.into(),
            vendor_invoice_date: context::AccountingDate::parse(BILL_DATE).unwrap(),
            evidence_id: None,
            beneficiary_id: None,
            allow_ref_collision: false,
        },
    )
    .await;
    committed(&exec)
}

/// register → submit: returns (bill_id, approval_id). The header
/// version bound into the approval is the draft's row_version.
async fn submitted_bill(fx: &Fx, tag: &str) -> (Uuid, i64, Uuid) {
    let (hid, hv) = draft_bill(fx, tag).await;
    let r = register(fx, &format!("r-{tag}"), hid, &format!("VND-{tag}")).await;
    let bill_id: Uuid = r["bill"]["bill_id"].as_str().unwrap().parse().unwrap();
    let exec = service::submit_bill(
        &fx.harness.registry,
        &fx.owner_ctx,
        &format!("s-{tag}"),
        SubmitSpec {
            bill_id,
            accounting_date: post_date(),
        },
    )
    .await;
    let r = committed(&exec);
    (
        bill_id,
        hv,
        r["approval_id"].as_str().unwrap().parse().unwrap(),
    )
}

/// register → submit → approve: returns (bill_id, header_version).
async fn approved_bill(fx: &Fx, tag: &str) -> (Uuid, i64, Uuid) {
    let (bill_id, hv, approval_id) = submitted_bill(fx, tag).await;
    let exec = service::decide_bill(
        &fx.harness.registry,
        &fx.approver_ctx,
        &format!("a-{tag}"),
        DecideSpec {
            bill_id,
            decision: "APPROVE".into(),
            reason: None,
        },
    )
    .await;
    let r = committed(&exec);
    assert_eq!(r["approval_state"].as_str().unwrap(), "APPROVED");
    (bill_id, hv, approval_id)
}

async fn post(fx: &Fx, key: &str, bill_id: Uuid, header_id: Uuid, hv: i64) -> serde_json::Value {
    let exec = service::post_bill(
        &fx.harness.registry,
        &fx.owner_ctx,
        key,
        PostSpec {
            bill_id,
            header_id,
            book_id: fx.book_id,
            accounting_date: post_date(),
            expected_version: hv,
        },
    )
    .await;
    committed(&exec)
}

fn payment(ref_: &str, total: &str) -> SettlementSourceSpec {
    SettlementSourceSpec::Payment {
        source_ref: ref_.into(),
        declared_total: Decimal::from_str_exact(total).unwrap(),
        accounting_date: post_date(),
        beneficiary_id: None,
    }
}

fn target(open_item_id: Uuid, amount: &str) -> ApplyTarget {
    ApplyTarget {
        open_item_id,
        amount: Decimal::from_str_exact(amount).unwrap(),
    }
}

// ===========================================================================
// Lifecycle proofs
// ===========================================================================

/// register → submit → approve → post: the issue kernel + the open
/// item land in the post command's commit; the bill carries the
/// write-once POSTED stamps; every step is a typed event.
#[tokio::test]
async fn bill_full_lifecycle_posts_and_materializes() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("c04_happy").await else {
        return;
    };
    docs::upsert_series(
        &fx.harness.registry,
        &fx.owner_ctx,
        "s-bill",
        series(dty::DocumentKind::Bill, "BILL"),
    )
    .await
    .unwrap();

    let (hid, hv) = draft_bill(&fx, "happy").await;
    let r = register(&fx, "r-happy", hid, "VND-1001").await;
    let bill = &r["bill"];
    let bill_id: Uuid = bill["bill_id"].as_str().unwrap().parse().unwrap();
    assert_eq!(bill["lifecycle"].as_str().unwrap(), "RECEIVED");
    assert_eq!(bill["vendor_reference"].as_str().unwrap(), "VND-1001");
    assert!(r["created"].as_bool().unwrap());
    assert!(!r["duplicate_conflict"].as_bool().unwrap());

    // No posting without the approval lifecycle.
    let exec = service::post_bill(
        &fx.harness.registry,
        &fx.owner_ctx,
        "p-early",
        PostSpec {
            bill_id,
            header_id: hid,
            book_id: fx.book_id,
            accounting_date: post_date(),
            expected_version: hv,
        },
    )
    .await;
    denied(&exec, "APPROVAL_REQUIRED");

    let exec = service::submit_bill(
        &fx.harness.registry,
        &fx.owner_ctx,
        "s-happy",
        SubmitSpec {
            bill_id,
            accounting_date: post_date(),
        },
    )
    .await;
    let r = committed(&exec);
    let approval_id: Uuid = r["approval_id"].as_str().unwrap().parse().unwrap();
    assert!(!r["deduplicated"].as_bool().unwrap());
    assert_eq!(
        count_where(&fx, "work_items", "WHERE item_type = 'approval.required'").await,
        1
    );

    // The approver WorkItem carries the approve action + the bound amount.
    let wi = query_value(
        &fx,
        &format!(
            "SELECT available_actions::text AS v FROM {} \
             WHERE item_type = 'approval.required'",
            fx.tenant.table("work_items")
        ),
    )
    .await
    .unwrap();
    assert!(wi.contains("workflow.approval.decide"), "{wi}");
    assert!(wi.contains("bill:approve"), "{wi}");

    // The issue-side approval binding is verifiable in isolation.
    let bound = query_value(
        &fx,
        &format!(
            "SELECT bound_digest::text AS v FROM {} WHERE approval_id = '{approval_id}'",
            fx.tenant.table("approvals")
        ),
    )
    .await
    .unwrap();
    assert_eq!(bound.len(), 64, "sha256 hex");

    let exec = service::decide_bill(
        &fx.harness.registry,
        &fx.approver_ctx,
        "a-happy",
        DecideSpec {
            bill_id,
            decision: "APPROVE".into(),
            reason: Some("looks right".into()),
        },
    )
    .await;
    let r = committed(&exec);
    assert_eq!(r["approval_state"].as_str().unwrap(), "APPROVED");

    // post — issues the BILL document AND materializes the open item.
    let r = post(&fx, "p-happy", bill_id, hid, hv).await;
    let open_item_id: Uuid = r["open_item_id"].as_str().unwrap().parse().unwrap();
    let document_number = r["document_number"].as_str().unwrap().to_string();
    assert!(
        document_number.starts_with("BILL-2026-"),
        "{document_number}"
    );
    assert!(r["journal_id"].as_str().is_some());

    let item = query_value(
        &fx,
        &format!(
            "SELECT original_amount::text || '|' || open_amount::text || '|' || \
             allocated_total::text || '|' || currency || '|' || due_date::text || '|' || \
             lifecycle AS v \
             FROM {} WHERE open_item_id = '{open_item_id}'",
            fx.tenant.table("ap_open_items")
        ),
    )
    .await
    .unwrap();
    // 2026-06-01 + Net-30 = 2026-07-01.
    assert_eq!(item, "3060.0000|3060.0000|0.0000|USD|2026-07-01|OPEN");

    // The bill row carries the write-once post stamps.
    let b = query_value(
        &fx,
        &format!(
            "SELECT lifecycle || '|' || document_number || '|' || open_item_id::text AS v \
             FROM {} WHERE bill_id = '{bill_id}'",
            fx.tenant.table("ap_bills")
        ),
    )
    .await
    .unwrap();
    assert_eq!(b, format!("POSTED|{document_number}|{open_item_id}"));

    // The bill's event spine tells the whole story.
    assert_eq!(
        query_value(
            &fx,
            &format!(
                "SELECT string_agg(kind, '>' ORDER BY seq) AS v FROM {} \
                 WHERE bill_id = '{bill_id}'",
                fx.tenant.table("ap_bill_events")
            ),
        )
        .await
        .unwrap(),
        "REGISTERED>SUBMITTED>APPROVED>POSTED"
    );

    // The issue journal posts DR expense / CR AP control through P07.
    let journal_id = r["journal_id"].as_str().unwrap();
    let journal = query_value(
        &fx,
        &format!(
            "SELECT string_agg(account_number || ':' || debit_amount::text || ':' || credit_amount::text, ',' ORDER BY ordinal) AS v \
             FROM {} WHERE journal_id = '{journal_id}'",
            fx.tenant.table("book_journal_lines"),
        ),
    )
    .await
    .unwrap();
    assert_eq!(
        journal,
        "2100:0.0000:3060.0000,5000:2600.0000:0.0000,\
         2300:180.0000:0.0000,2300:180.0000:0.0000,2300:100.0000:0.0000"
    );

    teardown(&fx).await;
}

/// A rejected bill is terminal for posting; a fresh submit after
/// rejection re-requests the approval (nonce bump) and the second
/// approve posts normally.
#[tokio::test]
async fn rejected_bill_never_posts_then_resubmit_posts() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("c04_reject").await else {
        return;
    };
    docs::upsert_series(
        &fx.harness.registry,
        &fx.owner_ctx,
        "s-bill",
        series(dty::DocumentKind::Bill, "BILL"),
    )
    .await
    .unwrap();

    let (bill_id, hv, approval1) = submitted_bill(&fx, "rej").await;
    let exec = service::decide_bill(
        &fx.harness.registry,
        &fx.approver_ctx,
        "a-rej",
        DecideSpec {
            bill_id,
            decision: "REJECT".into(),
            reason: Some("wrong vendor".into()),
        },
    )
    .await;
    let r = committed(&exec);
    assert_eq!(r["approval_state"].as_str().unwrap(), "REJECTED");

    let hid: Uuid = query_value(
        &fx,
        &format!(
            "SELECT header_id::text AS v FROM {} WHERE bill_id = '{bill_id}'",
            fx.tenant.table("ap_bills")
        ),
    )
    .await
    .unwrap()
    .parse()
    .unwrap();
    let exec = service::post_bill(
        &fx.harness.registry,
        &fx.owner_ctx,
        "p-rej",
        PostSpec {
            bill_id,
            header_id: hid,
            book_id: fx.book_id,
            accounting_date: post_date(),
            expected_version: hv,
        },
    )
    .await;
    denied(&exec, "APPROVAL_REQUIRED");

    // Re-submit re-requests with a bumped nonce — a NEW approval row,
    // never a replay of the rejected one.
    let exec = service::submit_bill(
        &fx.harness.registry,
        &fx.owner_ctx,
        "s-rej2",
        SubmitSpec {
            bill_id,
            accounting_date: post_date(),
        },
    )
    .await;
    let r = committed(&exec);
    let approval2: Uuid = r["approval_id"].as_str().unwrap().parse().unwrap();
    assert_ne!(approval2, approval1);
    assert!(!r["deduplicated"].as_bool().unwrap());

    let exec = service::decide_bill(
        &fx.harness.registry,
        &fx.approver_ctx,
        "a-rej2",
        DecideSpec {
            bill_id,
            decision: "APPROVE".into(),
            reason: None,
        },
    )
    .await;
    committed(&exec);
    let r = post(&fx, "p-rej2", bill_id, hid, hv).await;
    assert!(r["open_item_id"].as_str().is_some());

    teardown(&fx).await;
}

/// SoD: the requester cannot decide their own approval.
#[tokio::test]
async fn sod_blocks_requester_self_approval() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("c04_sod").await else {
        return;
    };

    let (bill_id, _hv, _approval) = submitted_bill(&fx, "sod").await;
    let exec = service::decide_bill(
        &fx.harness.registry,
        &fx.owner_ctx,
        "a-self",
        DecideSpec {
            bill_id,
            decision: "APPROVE".into(),
            reason: None,
        },
    )
    .await;
    let reason = denied(&exec, "FORBIDDEN");
    assert!(reason.contains("self_approval"), "{reason}");

    // A different principal decides normally.
    let exec = service::decide_bill(
        &fx.harness.registry,
        &fx.approver_ctx,
        "a-sod",
        DecideSpec {
            bill_id,
            decision: "APPROVE".into(),
            reason: None,
        },
    )
    .await;
    committed(&exec);

    teardown(&fx).await;
}

/// Sole-approver waiver: when the requester is the ONLY ACTIVE eligible
/// approver in the workspace, `requester_neq_approver` would deadlock the
/// action, so the decision is allowed and carries an audit marker on both
/// the immutable approval step and the command audit event. A second ACTIVE
/// approver (sod_blocks_requester_self_approval above) restores the denial.
#[tokio::test]
async fn sole_approver_self_approval_is_waived_and_audited() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("c04_sod_solo").await else {
        return;
    };

    let (bill_id, _hv, approval_id) = submitted_bill(&fx, "solo").await;
    // Make the owner the only ACTIVE eligible approver.
    let approver = fx.approver_ctx.principal().id();
    fx.harness
        .catalog_exec(&format!(
            "UPDATE global_catalog.entity_memberships SET status = 'SUSPENDED' \
             WHERE user_id = '{approver}'"
        ))
        .await;

    let exec = service::decide_bill(
        &fx.harness.registry,
        &fx.owner_ctx,
        "a-solo",
        DecideSpec {
            bill_id,
            decision: "APPROVE".into(),
            reason: None,
        },
    )
    .await;
    let r = committed(&exec);
    assert_eq!(r["approval_state"].as_str().unwrap(), "APPROVED");

    // The waiver marker is on the append-only approval step ...
    let marker = query_value(
        &fx,
        &format!(
            "SELECT (actor -> 'sod_waiver')::text AS v FROM {} WHERE approval_id = '{approval_id}'",
            fx.tenant.table("approval_steps")
        ),
    )
    .await
    .expect("step has sod_waiver");
    let marker: serde_json::Value = serde_json::from_str(&marker).unwrap();
    assert_eq!(
        marker,
        serde_json::json!({
            "rule": "requester_neq_approver",
            "reason": "sole_eligible_approver",
            "eligible_count": 1
        })
    );
    // ... and on the command audit event for the deciding command.
    let audited = query_value(
        &fx,
        &format!(
            "SELECT COUNT(*)::text AS v FROM {} \
             WHERE operation LIKE '%decide%' AND detail -> 'sod_waiver' ->> 'reason' = 'sole_eligible_approver'",
            fx.tenant.table("command_audit_events")
        ),
    )
    .await
    .unwrap();
    assert_eq!(audited, "1");

    teardown(&fx).await;
}

/// The waiver never applies to a decision by someone else, and a normal
/// two-person decision carries no marker.
#[tokio::test]
async fn two_person_decision_has_no_waiver_marker() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("c04_sod_two").await else {
        return;
    };
    let (_bill_id, _hv, approval_id) = approved_bill(&fx, "two").await;
    let n = query_value(
        &fx,
        &format!(
            "SELECT COUNT(*)::text AS v FROM {} WHERE approval_id = '{approval_id}' \
             AND actor ? 'sod_waiver'",
            fx.tenant.table("approval_steps")
        ),
    )
    .await
    .unwrap();
    assert_eq!(n, "0");
    teardown(&fx).await;
}

/// Cancelling a submitted bill revokes the live approval; the bill is
/// terminal for every later transition.
#[tokio::test]
async fn cancel_revokes_pending_approval() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("c04_cancel").await else {
        return;
    };

    let (bill_id, _hv, approval_id) = submitted_bill(&fx, "cxl").await;
    let exec = service::cancel_bill(
        &fx.harness.registry,
        &fx.owner_ctx,
        "cxl-1",
        CancelSpec {
            bill_id,
            reason: "duplicate order".into(),
        },
    )
    .await;
    committed(&exec);

    assert_eq!(
        query_value(
            &fx,
            &format!(
                "SELECT state::text AS v FROM {} WHERE approval_id = '{approval_id}'",
                fx.tenant.table("approvals")
            ),
        )
        .await
        .unwrap(),
        "REVOKED"
    );
    let exec = service::decide_bill(
        &fx.harness.registry,
        &fx.approver_ctx,
        "a-cxl",
        DecideSpec {
            bill_id,
            decision: "APPROVE".into(),
            reason: None,
        },
    )
    .await;
    denied(&exec, "FORBIDDEN"); // decide_requires_submitted:CANCELLED

    teardown(&fx).await;
}

// ===========================================================================
// Duplicate detection
// ===========================================================================

/// Same vendor + same vendor reference: identical facts dedupe onto
/// the existing bill; different facts park a REQUIRED conflict
/// WorkItem and create nothing; an explicit override writes the next
/// ref_serial flagged OVERRIDDEN; confirming a suspect terminalizes
/// it as DUPLICATE.
#[tokio::test]
async fn duplicate_reference_conflicts_dedupe_and_override() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("c04_dupes").await else {
        return;
    };

    // Bill A — the reference row.
    let (ha, _va) = draft_bill(&fx, "a").await;
    let ra = register(&fx, "r-a", ha, "INV-42").await;
    let bill_a: Uuid = ra["bill"]["bill_id"].as_str().unwrap().parse().unwrap();
    assert!(ra["created"].as_bool().unwrap());

    // Bill B — same vendor + ref, DIFFERENT declared total: ambiguous.
    let (hb, _vb) = draft(&fx, "d-b", small_bill_spec(&fx, fx.party_id)).await;
    let exec = service::register_bill(
        &fx.harness.registry,
        &fx.owner_ctx,
        "r-b",
        RegisterSpec {
            header_id: hb,
            vendor_reference: "INV-42".into(),
            vendor_invoice_date: context::AccountingDate::parse(BILL_DATE).unwrap(),
            evidence_id: None,
            beneficiary_id: None,
            allow_ref_collision: false,
        },
    )
    .await;
    let rb = committed(&exec);
    assert!(!rb["created"].as_bool().unwrap());
    assert!(rb["duplicate_conflict"].as_bool().unwrap());
    assert!(rb["work_item_id"].as_str().is_some());
    assert_eq!(
        rb["duplicate_of_bill_id"].as_str().unwrap(),
        bill_a.to_string()
    );
    // No second bill exists for the collision.
    assert_eq!(
        count_where(&fx, "ap_bills", "WHERE vendor_ref_norm = 'INV-42'").await,
        1
    );
    assert_eq!(
        count_where(
            &fx,
            "work_items",
            "WHERE item_type = 'payables.duplicate_conflict' AND required"
        )
        .await,
        1
    );

    // Bill C — same vendor + ref + identical declared facts: a true
    // resubmission dedupes onto A (no WorkItem either).
    let (hc, _vc) = draft_bill(&fx, "c").await;
    let exec = service::register_bill(
        &fx.harness.registry,
        &fx.owner_ctx,
        "r-c",
        RegisterSpec {
            header_id: hc,
            vendor_reference: "inv-42 ".into(), // norm trims + uppercases
            vendor_invoice_date: context::AccountingDate::parse(BILL_DATE).unwrap(),
            evidence_id: None,
            beneficiary_id: None,
            allow_ref_collision: false,
        },
    )
    .await;
    let rc = committed(&exec);
    assert!(!rc["created"].as_bool().unwrap());
    assert_eq!(rc["bill"]["bill_id"].as_str().unwrap(), bill_a.to_string());
    assert!(!rc["duplicate_conflict"].as_bool().unwrap());
    assert_eq!(count_where(&fx, "ap_bills", "WHERE 1=1").await, 1);

    // Bill D — reviewer-driven override creates the next serial slot.
    let exec = service::register_bill(
        &fx.harness.registry,
        &fx.owner_ctx,
        "r-d",
        RegisterSpec {
            header_id: hb,
            vendor_reference: "INV-42".into(),
            vendor_invoice_date: context::AccountingDate::parse(BILL_DATE).unwrap(),
            evidence_id: None,
            beneficiary_id: None,
            allow_ref_collision: true,
        },
    )
    .await;
    let rd = committed(&exec);
    let bill_d: Uuid = rd["bill"]["bill_id"].as_str().unwrap().parse().unwrap();
    assert!(rd["created"].as_bool().unwrap());
    assert_eq!(
        query_value(
            &fx,
            &format!(
                "SELECT ref_serial::text || '|' || duplicate_state AS v FROM {} \
                 WHERE bill_id = '{bill_d}'",
                fx.tenant.table("ap_bills")
            ),
        )
        .await
        .unwrap(),
        "1|OVERRIDDEN"
    );

    // A reviewer can still CONFIRM the override was wrong — the bill
    // terminalizes DUPLICATE and every transition is denied.
    let exec = service::resolve_duplicate_bill(
        &fx.harness.registry,
        &fx.owner_ctx,
        "rd-1",
        ResolveDuplicateSpec {
            bill_id: bill_d,
            decision: "CONFIRM".into(),
            reason: Some("same invoice resent".into()),
        },
    )
    .await;
    committed(&exec);
    assert_eq!(
        query_value(
            &fx,
            &format!(
                "SELECT lifecycle || '|' || duplicate_state AS v FROM {} \
                 WHERE bill_id = '{bill_d}'",
                fx.tenant.table("ap_bills")
            ),
        )
        .await
        .unwrap(),
        "DUPLICATE|CONFIRMED"
    );
    let exec = service::submit_bill(
        &fx.harness.registry,
        &fx.owner_ctx,
        "s-d",
        SubmitSpec {
            bill_id: bill_d,
            accounting_date: post_date(),
        },
    )
    .await;
    denied(&exec, "FORBIDDEN");

    teardown(&fx).await;
}

/// Fuzzy signals (same vendor, same declared total + currency, a close
/// invoice date, different reference) flag SUSPECT and raise the
/// review WorkItem without blocking the bill; LEGITIMATE clears it.
#[tokio::test]
async fn fuzzy_duplicate_flags_review_and_legitimate_clears() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("c04_fuzzy").await else {
        return;
    };

    let (ha, _va) = draft_bill(&fx, "fa").await;
    register(&fx, "r-fa", ha, "VND-A1").await;

    // Same vendor, same gross, invoice date +4d — suspect.
    let (he, _ve) = draft_bill(&fx, "fe").await;
    let exec = service::register_bill(
        &fx.harness.registry,
        &fx.owner_ctx,
        "r-fe",
        RegisterSpec {
            header_id: he,
            vendor_reference: "VND-A2".into(),
            vendor_invoice_date: context::AccountingDate::parse("2026-06-05").unwrap(),
            evidence_id: None,
            beneficiary_id: None,
            allow_ref_collision: false,
        },
    )
    .await;
    let re = committed(&exec);
    let bill_e: Uuid = re["bill"]["bill_id"].as_str().unwrap().parse().unwrap();
    assert!(re["created"].as_bool().unwrap());
    assert!(re["suspect_of_bill_id"].as_str().is_some());
    assert_eq!(
        query_value(
            &fx,
            &format!(
                "SELECT duplicate_state::text AS v FROM {} WHERE bill_id = '{bill_e}'",
                fx.tenant.table("ap_bills")
            ),
        )
        .await
        .unwrap(),
        "SUSPECT"
    );
    assert_eq!(
        count_where(
            &fx,
            "work_items",
            "WHERE item_type = 'payables.duplicate_review'"
        )
        .await,
        1
    );

    // LEGITIMATE clears the flag + resolves the review item.
    let exec = service::resolve_duplicate_bill(
        &fx.harness.registry,
        &fx.owner_ctx,
        "rd-e",
        ResolveDuplicateSpec {
            bill_id: bill_e,
            decision: "LEGITIMATE".into(),
            reason: Some("different PO".into()),
        },
    )
    .await;
    committed(&exec);
    assert_eq!(
        query_value(
            &fx,
            &format!(
                "SELECT duplicate_state::text AS v FROM {} WHERE bill_id = '{bill_e}'",
                fx.tenant.table("ap_bills")
            ),
        )
        .await
        .unwrap(),
        "OVERRIDDEN"
    );
    assert_eq!(
        count_where(
            &fx,
            "work_items",
            "WHERE item_type = 'payables.duplicate_review' AND status = 'RESOLVED'"
        )
        .await,
        1
    );

    teardown(&fx).await;
}

// ===========================================================================
// Concurrency — approvals + posts linearize
// ===========================================================================

/// N concurrent submits on one bill converge on ONE approval row —
/// losers dedupe onto it, never double-request.
#[tokio::test]
async fn concurrent_submits_converge_on_one_approval() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("c04_race_s").await else {
        return;
    };

    let (hid, _hv) = draft_bill(&fx, "rs").await;
    let r = register(&fx, "r-rs", hid, "VND-RACE").await;
    let bill_id: Uuid = r["bill"]["bill_id"].as_str().unwrap().parse().unwrap();

    const N: usize = 4;
    let gate = Arc::new(RaceGate::new(N));
    let mut handles = Vec::new();
    for i in 0..N {
        let reg = fx.harness.registry.clone();
        let ctx = fx.owner_ctx.clone();
        let g = gate.clone();
        handles.push(tokio::spawn(async move {
            g.wait().await;
            service::submit_bill(
                &reg,
                &ctx,
                &format!("race-s-{i}"),
                SubmitSpec {
                    bill_id,
                    accounting_date: post_date(),
                },
            )
            .await
        }));
    }
    let mut approval_ids = std::collections::HashSet::new();
    let mut deduped = 0usize;
    for h in handles {
        let exec = h.await.unwrap().expect("submit exec");
        let receipt = match &exec {
            Execution::Committed { receipt, .. } | Execution::Replay { receipt, .. } => receipt,
        };
        assert_eq!(receipt.state.as_str(), "SUCCEEDED", "{receipt:?}");
        let result = receipt.result.clone().unwrap();
        approval_ids.insert(result["approval_id"].as_str().unwrap().to_string());
        if result["deduplicated"].as_bool().unwrap() {
            deduped += 1;
        }
    }
    assert_eq!(approval_ids.len(), 1, "one approval row serves all submits");
    assert!(deduped >= 1, "losers dedupe onto the first request");
    assert_eq!(
        count_where(&fx, "approvals", "WHERE operation = 'payables.bill.post'").await,
        1
    );

    teardown(&fx).await;
}

/// N concurrent posts on one approved bill: exactly one commits the
/// issue + materialization; every other is denied — never two open
/// items, never two journals.
#[tokio::test]
async fn concurrent_posts_one_commits() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("c04_race_p").await else {
        return;
    };
    docs::upsert_series(
        &fx.harness.registry,
        &fx.owner_ctx,
        "s-bill",
        series(dty::DocumentKind::Bill, "BILL"),
    )
    .await
    .unwrap();

    let (bill_id, hv, _appr) = approved_bill(&fx, "rp").await;
    let hid: Uuid = query_value(
        &fx,
        &format!(
            "SELECT header_id::text AS v FROM {} WHERE bill_id = '{bill_id}'",
            fx.tenant.table("ap_bills")
        ),
    )
    .await
    .unwrap()
    .parse()
    .unwrap();

    const N: usize = 3;
    let gate = Arc::new(RaceGate::new(N));
    let mut handles = Vec::new();
    for i in 0..N {
        let reg = fx.harness.registry.clone();
        let ctx = fx.owner_ctx.clone();
        let g = gate.clone();
        handles.push(tokio::spawn(async move {
            g.wait().await;
            service::post_bill(
                &reg,
                &ctx,
                &format!("race-p-{i}"),
                PostSpec {
                    bill_id,
                    header_id: hid,
                    book_id: fx.book_id,
                    accounting_date: post_date(),
                    expected_version: hv,
                },
            )
            .await
        }));
    }
    let mut ok = 0usize;
    for h in handles {
        match h.await.unwrap() {
            Ok(Execution::Committed { receipt, .. }) | Ok(Execution::Replay { receipt, .. }) => {
                match receipt.state.as_str() {
                    "SUCCEEDED" => ok += 1,
                    "DENIED" => assert!(
                        matches!(
                            receipt.error_code.as_deref(),
                            Some("APPROVAL_REQUIRED" | "APPROVAL_STALE" | "RETRYABLE_CONFLICT")
                        ),
                        "{receipt:?}"
                    ),
                    s => panic!("unexpected receipt state {s}"),
                }
            }
            Err(e) => assert!(
                matches!(
                    e.code(),
                    "APPROVAL_REQUIRED" | "APPROVAL_STALE" | "RETRYABLE_CONFLICT"
                ),
                "unexpected error {e:?}"
            ),
        }
    }
    assert_eq!(ok, 1, "exactly one post lands");
    assert_eq!(count_where(&fx, "ap_open_items", "WHERE 1=1").await, 1);
    assert_eq!(
        query_value(
            &fx,
            &format!(
                "SELECT lifecycle::text AS v FROM {} WHERE bill_id = '{bill_id}'",
                fx.tenant.table("ap_bills")
            ),
        )
        .await
        .unwrap(),
        "POSTED"
    );

    teardown(&fx).await;
}

// ===========================================================================
// Beneficiary gating
// ===========================================================================

/// The pinned beneficiary revision is observed at submit and
/// re-verified at post: a bank-detail revision in between invalidates
/// the approval (`APPROVAL_STALE`/`beneficiary_moved`) — bill approval
/// alone never releases money.
#[tokio::test]
async fn beneficiary_revision_move_invalidates_pending_post() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("c04_ben").await else {
        return;
    };
    docs::upsert_series(
        &fx.harness.registry,
        &fx.owner_ctx,
        "s-bill",
        series(dty::DocumentKind::Bill, "BILL"),
    )
    .await
    .unwrap();

    // Beneficiary detail rev 1 on the vendor.
    let exec = md::register_beneficiary(
        &fx.harness.registry,
        &fx.owner_ctx,
        "ben-1",
        mdty::BeneficiarySpec {
            party_id: fx.party_id,
            label: "main".into(),
            currency: "USD".into(),
            account_display: "****3000".into(),
            secret_ref: bank_details::reference("vault:bank/orig-v1"),
            evidence_id: None,
        },
    )
    .await;
    let rb = committed_md(exec);
    let beneficiary_id: Uuid = rb["beneficiary_id"].as_str().unwrap().parse().unwrap();

    let (hid, hv) = draft_bill(&fx, "bn").await;
    let exec = service::register_bill(
        &fx.harness.registry,
        &fx.owner_ctx,
        "r-bn",
        RegisterSpec {
            header_id: hid,
            vendor_reference: "VND-BEN".into(),
            vendor_invoice_date: context::AccountingDate::parse(BILL_DATE).unwrap(),
            evidence_id: None,
            beneficiary_id: Some(beneficiary_id),
            allow_ref_collision: false,
        },
    )
    .await;
    let bill_id: Uuid = committed(&exec)["bill"]["bill_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let exec = service::submit_bill(
        &fx.harness.registry,
        &fx.owner_ctx,
        "s-bn",
        SubmitSpec {
            bill_id,
            accounting_date: post_date(),
        },
    )
    .await;
    committed(&exec);
    let exec = service::decide_bill(
        &fx.harness.registry,
        &fx.approver_ctx,
        "a-bn",
        DecideSpec {
            bill_id,
            decision: "APPROVE".into(),
            reason: None,
        },
    )
    .await;
    committed(&exec);

    // The vendor's bank detail moves -> revision 2.
    let exec = md::revise_beneficiary(
        &fx.harness.registry,
        &fx.owner_ctx,
        "ben-2",
        mdty::BeneficiaryRevisionSpec {
            beneficiary_id,
            expected_revision: 1,
            label: None,
            currency: None,
            account_display: Some("****4444".into()),
            secret_ref: Some(bank_details::reference("vault:bank/rotated-v2")),
            status: None,
            reason: Some("bank change".into()),
            evidence_id: None,
        },
    )
    .await;
    exec.expect("the vendor's bank detail moves");

    let exec = service::post_bill(
        &fx.harness.registry,
        &fx.owner_ctx,
        "p-bn",
        PostSpec {
            bill_id,
            header_id: hid,
            book_id: fx.book_id,
            accounting_date: post_date(),
            expected_version: hv,
        },
    )
    .await;
    let reason = denied(&exec, "APPROVAL_STALE");
    assert!(reason.contains("beneficiary_moved"), "{reason}");

    teardown(&fx).await;
}

/// A PAYMENT settlement source pins the beneficiary detail revision at
/// declaration; a bank move after that blocks every apply of the
/// source (`beneficiary_moved`) until re-declared.
#[tokio::test]
async fn beneficiary_move_blocks_declared_payment_apply() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("c04_benp").await else {
        return;
    };
    docs::upsert_series(
        &fx.harness.registry,
        &fx.owner_ctx,
        "s-bill",
        series(dty::DocumentKind::Bill, "BILL"),
    )
    .await
    .unwrap();

    let exec = md::register_beneficiary(
        &fx.harness.registry,
        &fx.owner_ctx,
        "ben-p",
        mdty::BeneficiarySpec {
            party_id: fx.party_id,
            label: "main".into(),
            currency: "USD".into(),
            account_display: "****3000".into(),
            secret_ref: bank_details::reference("vault:bank/pay-v1"),
            evidence_id: None,
        },
    )
    .await;
    let rb = committed_md(exec);
    let beneficiary_id: Uuid = rb["beneficiary_id"].as_str().unwrap().parse().unwrap();

    let (bill_id, hv, _a) = approved_bill(&fx, "bp").await;
    let hid: Uuid = query_value(
        &fx,
        &format!(
            "SELECT header_id::text AS v FROM {} WHERE bill_id = '{bill_id}'",
            fx.tenant.table("ap_bills")
        ),
    )
    .await
    .unwrap()
    .parse()
    .unwrap();
    let r = post(&fx, "p-bp", bill_id, hid, hv).await;
    let item: Uuid = r["open_item_id"].as_str().unwrap().parse().unwrap();

    // Declare a payment source pinned at revision 1.
    let exec = service::apply_allocation(
        &fx.harness.registry,
        &fx.owner_ctx,
        "ap-pin",
        ApplySpec {
            source: SettlementSourceSpec::Payment {
                source_ref: "wire-9001".into(),
                declared_total: Decimal::from_str_exact("3060.0000").unwrap(),
                accounting_date: post_date(),
                beneficiary_id: Some(beneficiary_id),
            },
            targets: vec![target(item, "100.0000")],
        },
    )
    .await;
    committed(&exec);

    // The bank detail moves mid-stream: every later apply of the same
    // declared source is denied beneficiary_moved.
    let exec = md::revise_beneficiary(
        &fx.harness.registry,
        &fx.owner_ctx,
        "ben-p2",
        mdty::BeneficiaryRevisionSpec {
            beneficiary_id,
            expected_revision: 1,
            label: None,
            currency: None,
            account_display: Some("****4444".into()),
            secret_ref: Some(bank_details::reference("vault:bank/pay-v2")),
            status: None,
            reason: Some("bank change".into()),
            evidence_id: None,
        },
    )
    .await;
    exec.expect("the vendor's bank detail moves");

    let exec = service::apply_allocation(
        &fx.harness.registry,
        &fx.owner_ctx,
        "ap-pin2",
        ApplySpec {
            source: SettlementSourceSpec::Payment {
                source_ref: "wire-9001".into(),
                declared_total: Decimal::from_str_exact("3060.0000").unwrap(),
                accounting_date: post_date(),
                beneficiary_id: Some(beneficiary_id),
            },
            targets: vec![target(item, "50.0000")],
        },
    )
    .await;
    let reason = denied(&exec, "FORBIDDEN");
    assert!(reason.contains("beneficiary_moved"), "{reason}");

    teardown(&fx).await;
}

// ===========================================================================
// Open items + allocation lifecycle
// ===========================================================================

/// Payment applies reduce `open_amount` via allocation events only;
/// a full apply SETTLES the item and lands the commercial
/// document-payment mirror; the settlement source's residual is
/// CHECK-enforced against declared_total.
#[tokio::test]
async fn payment_applies_reduce_balance_and_settle() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("c04_apply").await else {
        return;
    };
    docs::upsert_series(
        &fx.harness.registry,
        &fx.owner_ctx,
        "s-bill",
        series(dty::DocumentKind::Bill, "BILL"),
    )
    .await
    .unwrap();

    let (bill_id, hv, _a) = approved_bill(&fx, "ap").await;
    let hid: Uuid = query_value(
        &fx,
        &format!(
            "SELECT header_id::text AS v FROM {} WHERE bill_id = '{bill_id}'",
            fx.tenant.table("ap_bills")
        ),
    )
    .await
    .unwrap()
    .parse()
    .unwrap();
    let r = post(&fx, "p-ap", bill_id, hid, hv).await;
    let item: Uuid = r["open_item_id"].as_str().unwrap().parse().unwrap();

    // Over-apply is denied before any write.
    let exec = service::apply_allocation(
        &fx.harness.registry,
        &fx.owner_ctx,
        "ap-over",
        ApplySpec {
            source: payment("w-1", "4000.0000"),
            targets: vec![target(item, "4000.0000")],
        },
    )
    .await;
    denied(&exec, "INSUFFICIENT_RESIDUAL");

    // Declared-total overrun on the source side is also denied.
    let exec = service::apply_allocation(
        &fx.harness.registry,
        &fx.owner_ctx,
        "ap-over2",
        ApplySpec {
            source: payment("w-1", "100.0000"),
            targets: vec![target(item, "200.0000")],
        },
    )
    .await;
    denied(&exec, "INSUFFICIENT_RESIDUAL");

    // Partial apply: 2000 of 3060.
    let exec = service::apply_allocation(
        &fx.harness.registry,
        &fx.owner_ctx,
        "ap-1",
        ApplySpec {
            source: payment("w-1", "3060.0000"),
            targets: vec![target(item, "2000.0000")],
        },
    )
    .await;
    let r = committed(&exec);
    assert_eq!(r["allocations"][0]["amount"].as_str().unwrap(), "2000.0000");
    assert_eq!(
        query_value(
            &fx,
            &format!(
                "SELECT allocated_total::text || '|' || open_amount::text || '|' || lifecycle \
                 AS v FROM {} WHERE open_item_id = '{item}'",
                fx.tenant.table("ap_open_items")
            ),
        )
        .await
        .unwrap(),
        "2000.0000|1060.0000|OPEN"
    );
    // The money-side mirror exists per allocation.
    assert_eq!(
        count_where(&fx, "commercial_document_payments", "WHERE 1=1").await,
        1
    );

    // A different source ref pays the residual; the item settles.
    let exec = service::apply_allocation(
        &fx.harness.registry,
        &fx.owner_ctx,
        "ap-2",
        ApplySpec {
            source: payment("w-2", "1060.0000"),
            targets: vec![target(item, "1060.0000")],
        },
    )
    .await;
    committed(&exec);
    assert_eq!(
        query_value(
            &fx,
            &format!(
                "SELECT lifecycle || '|' || open_amount::text AS v FROM {} \
                 WHERE open_item_id = '{item}'",
                fx.tenant.table("ap_open_items")
            ),
        )
        .await
        .unwrap(),
        "SETTLED|0.0000"
    );
    assert_eq!(
        query_value(
            &fx,
            &format!(
                "SELECT lifecycle::text AS v FROM {} WHERE source_ref = 'w-2'",
                fx.tenant.table("ap_settlement_sources")
            ),
        )
        .await
        .unwrap(),
        "EXHAUSTED"
    );
    // The item's event spine records both applies + the settle.
    let spine = query_value(
        &fx,
        &format!(
            "SELECT string_agg(kind, '>' ORDER BY seq) AS v FROM {} \
             WHERE open_item_id = '{item}'",
            fx.tenant.table("ap_open_item_events")
        ),
    )
    .await
    .unwrap();
    assert_eq!(spine, "MATERIALIZED>ALLOCATED>ALLOCATED");

    teardown(&fx).await;
}

/// N racing partial applies on one open item serialize on the row
/// locks: the sum that lands never exceeds the item's residual — the
/// allocation-event ledger can never drive a balance negative.
#[tokio::test]
async fn concurrent_applies_never_overallocate() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("c04_race_a").await else {
        return;
    };
    docs::upsert_series(
        &fx.harness.registry,
        &fx.owner_ctx,
        "s-bill",
        series(dty::DocumentKind::Bill, "BILL"),
    )
    .await
    .unwrap();

    let (bill_id, hv, _a) = approved_bill(&fx, "ra").await;
    let hid: Uuid = query_value(
        &fx,
        &format!(
            "SELECT header_id::text AS v FROM {} WHERE bill_id = '{bill_id}'",
            fx.tenant.table("ap_bills")
        ),
    )
    .await
    .unwrap()
    .parse()
    .unwrap();
    let r = post(&fx, "p-ra", bill_id, hid, hv).await;
    let item: Uuid = r["open_item_id"].as_str().unwrap().parse().unwrap();

    const N: usize = 4;
    let gate = Arc::new(RaceGate::new(N));
    let mut handles = Vec::new();
    for i in 0..N {
        let reg = fx.harness.registry.clone();
        let ctx = fx.owner_ctx.clone();
        let g = gate.clone();
        handles.push(tokio::spawn(async move {
            g.wait().await;
            service::apply_allocation(
                &reg,
                &ctx,
                &format!("race-a-{i}"),
                ApplySpec {
                    source: payment(&format!("w-race-{i}"), "1000.0000"),
                    targets: vec![target(item, "1000.0000")],
                },
            )
            .await
        }));
    }
    let mut ok = 0usize;
    for h in handles {
        match h.await.unwrap() {
            Ok(Execution::Committed { receipt, .. }) | Ok(Execution::Replay { receipt, .. }) => {
                match receipt.state.as_str() {
                    "SUCCEEDED" => ok += 1,
                    "DENIED" => {
                        assert_eq!(receipt.error_code.as_deref(), Some("INSUFFICIENT_RESIDUAL"))
                    }
                    s => panic!("unexpected receipt state {s}"),
                }
            }
            Err(e) => assert!(
                matches!(e.code(), "INSUFFICIENT_RESIDUAL" | "RETRYABLE_CONFLICT"),
                "unexpected error {e:?}"
            ),
        }
    }
    assert_eq!(ok, 3, "exactly 3000 of 3060 fits");
    let bal = query_value(
        &fx,
        &format!(
            "SELECT allocated_total::text || '|' || open_amount::text AS v FROM {} \
             WHERE open_item_id = '{item}'",
            fx.tenant.table("ap_open_items")
        ),
    )
    .await
    .unwrap();
    assert_eq!(bal, "3000.0000|60.0000");

    teardown(&fx).await;
}

/// An issued DEBIT_NOTE against the posted bill materializes a
/// DEBIT_NOTE settlement source (the hook-free path — the lane calls
/// `materialize` itself), which applies exactly like a payment.
#[tokio::test]
async fn debit_note_settlement_applies_to_bill_item() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("c04_dn").await else {
        return;
    };
    docs::upsert_series(
        &fx.harness.registry,
        &fx.owner_ctx,
        "s-bill",
        series(dty::DocumentKind::Bill, "BILL"),
    )
    .await
    .unwrap();
    docs::upsert_series(
        &fx.harness.registry,
        &fx.owner_ctx,
        "s-dn",
        series(dty::DocumentKind::DebitNote, "DN"),
    )
    .await
    .unwrap();

    let (bill_id, hv, _a) = approved_bill(&fx, "dn").await;
    let hid: Uuid = query_value(
        &fx,
        &format!(
            "SELECT header_id::text AS v FROM {} WHERE bill_id = '{bill_id}'",
            fx.tenant.table("ap_bills")
        ),
    )
    .await
    .unwrap()
    .parse()
    .unwrap();
    let r = post(&fx, "p-dn", bill_id, hid, hv).await;
    let item: Uuid = r["open_item_id"].as_str().unwrap().parse().unwrap();

    // Vendor credit memo: draft + issue a DEBIT_NOTE referencing the
    // posted bill.
    let (dn, dnv) = draft(
        &fx,
        "d-note",
        dty::DraftSpec {
            tax: Default::default(),
            kind: dty::DocumentKind::DebitNote,
            original_header_id: Some(hid),
            ..bill_spec(&fx, fx.party_id)
        },
    )
    .await;
    let exec = docs::issue_document(
        &fx.harness.registry,
        &fx.owner_ctx,
        "i-dn",
        dty::IssueSpec {
            header_id: dn,
            expected_version: dnv,
            series_id: None,
            book_id: Some(fx.book_id),
            accounting_date: post_date(),
            issue_date: None,
            approval_id: None,
            rate_version_id: None,
        },
    )
    .await;
    committed_doc(exec);

    // Materialize the settlement source + apply it.
    let exec = service::apply_allocation(
        &fx.harness.registry,
        &fx.owner_ctx,
        "ap-dn",
        ApplySpec {
            source: SettlementSourceSpec::DebitNote {
                debit_header_id: dn,
            },
            targets: vec![target(item, "1000.0000")],
        },
    )
    .await;
    committed(&exec);
    assert_eq!(
        query_value(
            &fx,
            &format!(
                "SELECT open_amount::text AS v FROM {} WHERE open_item_id = '{item}'",
                fx.tenant.table("ap_open_items")
            ),
        )
        .await
        .unwrap(),
        "2060.0000"
    );
    assert_eq!(
        query_value(
            &fx,
            &format!(
                "SELECT kind::text AS v FROM {} WHERE open_item_id = '{item}' ORDER BY seq DESC LIMIT 1",
                fx.tenant.table("ap_open_item_events")
            ),
        )
        .await
        .unwrap(),
        "ALLOCATED"
    );

    teardown(&fx).await;
}

/// A payment hold blocks apply + write-off; releasing it resolves the
/// review WorkItem and restores normal transitions.
#[tokio::test]
async fn hold_blocks_apply_and_release_restores() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("c04_hold").await else {
        return;
    };
    docs::upsert_series(
        &fx.harness.registry,
        &fx.owner_ctx,
        "s-bill",
        series(dty::DocumentKind::Bill, "BILL"),
    )
    .await
    .unwrap();

    let (bill_id, hv, _a) = approved_bill(&fx, "h").await;
    let hid: Uuid = query_value(
        &fx,
        &format!(
            "SELECT header_id::text AS v FROM {} WHERE bill_id = '{bill_id}'",
            fx.tenant.table("ap_bills")
        ),
    )
    .await
    .unwrap()
    .parse()
    .unwrap();
    let r = post(&fx, "p-h", bill_id, hid, hv).await;
    let item: Uuid = r["open_item_id"].as_str().unwrap().parse().unwrap();

    let exec = service::hold(
        &fx.harness.registry,
        &fx.owner_ctx,
        "h-1",
        HoldSpec {
            open_item_id: item,
            reason: "vendor dispute".into(),
            due_at: None,
        },
    )
    .await;
    let r = committed(&exec);
    assert!(r["work_item_created"].as_bool().unwrap());

    let exec = service::apply_allocation(
        &fx.harness.registry,
        &fx.owner_ctx,
        "ap-h",
        ApplySpec {
            source: payment("w-h", "500.0000"),
            targets: vec![target(item, "500.0000")],
        },
    )
    .await;
    let reason = denied(&exec, "FORBIDDEN");
    assert!(reason.contains("item_on_hold"), "{reason}");

    let exec = service::write_off(
        &fx.harness.registry,
        &fx.owner_ctx,
        "wo-h",
        WriteOffSpec {
            open_item_id: item,
            book_id: fx.book_id,
            accounting_date: post_date(),
            reason: "disputed".into(),
        },
    )
    .await;
    let reason = denied(&exec, "FORBIDDEN");
    assert!(reason.contains("held_item_cannot_write_off"), "{reason}");

    let exec = service::release_hold(
        &fx.harness.registry,
        &fx.owner_ctx,
        "rh-1",
        ReleaseHoldSpec {
            open_item_id: item,
            resolution: "vendor confirmed".into(),
        },
    )
    .await;
    committed(&exec);
    let exec = service::apply_allocation(
        &fx.harness.registry,
        &fx.owner_ctx,
        "ap-h2",
        ApplySpec {
            source: payment("w-h", "500.0000"),
            targets: vec![target(item, "500.0000")],
        },
    )
    .await;
    committed(&exec);

    teardown(&fx).await;
}

/// Write-off posts DR AP_CONTROL / CR REVENUE_DEFAULT for the residual
/// and terminalizes the item WRITTEN_OFF; reversing the write-off's
/// allocation posts the mirrored journal and reopens the item.
#[tokio::test]
async fn write_off_posts_relief_and_reversal_reopens() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("c04_wo").await else {
        return;
    };
    docs::upsert_series(
        &fx.harness.registry,
        &fx.owner_ctx,
        "s-bill",
        series(dty::DocumentKind::Bill, "BILL"),
    )
    .await
    .unwrap();

    let (bill_id, hv, _a) = approved_bill(&fx, "w").await;
    let hid: Uuid = query_value(
        &fx,
        &format!(
            "SELECT header_id::text AS v FROM {} WHERE bill_id = '{bill_id}'",
            fx.tenant.table("ap_bills")
        ),
    )
    .await
    .unwrap()
    .parse()
    .unwrap();
    let r = post(&fx, "p-w", bill_id, hid, hv).await;
    let item: Uuid = r["open_item_id"].as_str().unwrap().parse().unwrap();

    // Partial payment first so the write-off covers a residual.
    let exec = service::apply_allocation(
        &fx.harness.registry,
        &fx.owner_ctx,
        "ap-w1",
        ApplySpec {
            source: payment("w-part", "2000.0000"),
            targets: vec![target(item, "2000.0000")],
        },
    )
    .await;
    committed(&exec);

    let exec = service::write_off(
        &fx.harness.registry,
        &fx.owner_ctx,
        "wo-1",
        WriteOffSpec {
            open_item_id: item,
            book_id: fx.book_id,
            accounting_date: post_date(),
            reason: "vendor waived".into(),
        },
    )
    .await;
    let r = committed(&exec);
    assert_eq!(r["written_off_amount"].as_str().unwrap(), "1060.0000");
    let allocation_id: Uuid = r["allocation_id"].as_str().unwrap().parse().unwrap();
    assert_eq!(
        query_value(
            &fx,
            &format!(
                "SELECT lifecycle::text AS v FROM {} WHERE open_item_id = '{item}'",
                fx.tenant.table("ap_open_items")
            ),
        )
        .await
        .unwrap(),
        "WRITTEN_OFF"
    );

    // Reversal: mirror journal + reopened residual.
    let exec = service::reverse_allocation(
        &fx.harness.registry,
        &fx.owner_ctx,
        "rv-1",
        ReverseSpec {
            allocation_id,
            book_id: fx.book_id,
            accounting_date: post_date(),
        },
    )
    .await;
    committed(&exec);
    assert_eq!(
        query_value(
            &fx,
            &format!(
                "SELECT lifecycle || '|' || open_amount::text AS v FROM {} \
                 WHERE open_item_id = '{item}'",
                fx.tenant.table("ap_open_items")
            ),
        )
        .await
        .unwrap(),
        "OPEN|1060.0000"
    );

    teardown(&fx).await;
}

/// Voiding the issued bill voids its residual into a VOID_ABSORB
/// settlement and closes the item — the typed close never leaves a
/// dangling payable for a document that no longer stands.
#[tokio::test]
async fn voided_bill_absorbs_residual_on_close() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("c04_void").await else {
        return;
    };
    docs::upsert_series(
        &fx.harness.registry,
        &fx.owner_ctx,
        "s-bill",
        series(dty::DocumentKind::Bill, "BILL"),
    )
    .await
    .unwrap();

    let (bill_id, hv, _a) = approved_bill(&fx, "v").await;
    let hid: Uuid = query_value(
        &fx,
        &format!(
            "SELECT header_id::text AS v FROM {} WHERE bill_id = '{bill_id}'",
            fx.tenant.table("ap_bills")
        ),
    )
    .await
    .unwrap()
    .parse()
    .unwrap();
    let r = post(&fx, "p-v", bill_id, hid, hv).await;
    let item: Uuid = r["open_item_id"].as_str().unwrap().parse().unwrap();

    // Partially pay, then the vendor reissues — void the document.
    let exec = service::apply_allocation(
        &fx.harness.registry,
        &fx.owner_ctx,
        "ap-v",
        ApplySpec {
            source: payment("w-v", "500.0000"),
            targets: vec![target(item, "500.0000")],
        },
    )
    .await;
    committed(&exec);

    let hv2: i64 = query_value(
        &fx,
        &format!(
            "SELECT row_version::text AS v FROM {} WHERE header_id = '{hid}'",
            fx.tenant.table("commercial_headers_v2")
        ),
    )
    .await
    .unwrap()
    .parse()
    .unwrap();
    let exec = docs::void_document(
        &fx.harness.registry,
        &fx.owner_ctx,
        "v-1",
        dty::VoidSpec {
            header_id: hid,
            expected_version: hv2,
            reason: "vendor reissued corrected invoice".into(),
            accounting_date: post_date(),
            book_id: Some(fx.book_id),
            approval_id: None,
        },
    )
    .await;
    committed_doc(exec);

    let exec = service::close(
        &fx.harness.registry,
        &fx.owner_ctx,
        "c-1",
        CloseSpec {
            open_item_id: item,
            reason: "document voided".into(),
        },
    )
    .await;
    committed(&exec);
    assert_eq!(
        query_value(
            &fx,
            &format!(
                "SELECT lifecycle || '|' || close_kind || '|' || open_amount::text AS v \
                 FROM {} WHERE open_item_id = '{item}'",
                fx.tenant.table("ap_open_items")
            ),
        )
        .await
        .unwrap(),
        "CLOSED|VOIDED|0.0000"
    );
    // The absorb is a real typed settlement + allocation pair.
    assert_eq!(
        count_where(&fx, "ap_settlement_sources", "WHERE kind = 'VOID_ABSORB'").await,
        1
    );

    teardown(&fx).await;
}

/// `vendor_statement` aggregates the vendor's open items + declared
/// settlements — the read-side proof for the §11 vendor-facing query.
#[tokio::test]
async fn vendor_statement_aggregates_open_items() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("c04_stmt").await else {
        return;
    };
    docs::upsert_series(
        &fx.harness.registry,
        &fx.owner_ctx,
        "s-bill",
        series(dty::DocumentKind::Bill, "BILL"),
    )
    .await
    .unwrap();

    let (b1, hv1, _a) = approved_bill(&fx, "st1").await;
    let hid1: Uuid = query_value(
        &fx,
        &format!(
            "SELECT header_id::text AS v FROM {} WHERE bill_id = '{b1}'",
            fx.tenant.table("ap_bills")
        ),
    )
    .await
    .unwrap()
    .parse()
    .unwrap();
    post(&fx, "p-st1", b1, hid1, hv1).await;

    let (h2, _v2) = draft(&fx, "d-st2", small_bill_spec(&fx, fx.party_id)).await;
    let r = register(&fx, "r-st2", h2, "VND-ST2").await;
    let b2: Uuid = r["bill"]["bill_id"].as_str().unwrap().parse().unwrap();
    let exec = service::submit_bill(
        &fx.harness.registry,
        &fx.owner_ctx,
        "s-st2",
        SubmitSpec {
            bill_id: b2,
            accounting_date: post_date(),
        },
    )
    .await;
    committed(&exec);
    let exec = service::decide_bill(
        &fx.harness.registry,
        &fx.approver_ctx,
        "a-st2",
        DecideSpec {
            bill_id: b2,
            decision: "APPROVE".into(),
            reason: None,
        },
    )
    .await;
    committed(&exec);
    post(&fx, "p-st2", b2, h2, _v2).await;

    let stmt = service::vendor_statement(&fx.harness.registry, &fx.owner_ctx, fx.party_id)
        .await
        .expect("vendor statement");
    assert_eq!(stmt.items.len(), 2);
    let open_total: Decimal = stmt.items.iter().map(|i| i.open_amount).sum();
    assert_eq!(open_total, Decimal::from_str_exact("4060.0000").unwrap());

    teardown(&fx).await;
}
