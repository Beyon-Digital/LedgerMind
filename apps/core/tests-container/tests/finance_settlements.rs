//! C05 real-Postgres proofs for the settlements lane (handoff §11.3–§11.5,
//! §25): the money side of settlement — `payments.receipt.record` /
//! `payments.payment.record` book an evidenced money event, post the
//! bank/clearing ↔ control/advance journal, and drive the C03/C04 typed
//! allocation commands in the same `uow::execute` transaction. Unapplied
//! cash / vendor advance is a first-class balance (`payments.unapplied.apply`
//! allocates it later through the same locked path). Provider source identity
//! dedupes domain-wide under a fresh request key; genuinely manual receipts
//! raise a duplicate-review WorkItem instead of silent amount/date dedupe.
//! Refunds/chargebacks are separate money events linked to the original
//! settlement — never edits, never negative allocations.
//! `payments.prepare`/`approve`/`release` carry the intent contract: the
//! approval binds the exact intent digest; live release parks at
//! `RELEASE_DISABLED` truthfully and never calls a provider; the sandbox
//! connector executes the deterministic fake end-to-end (claim → submit →
//! confirm → payment record + allocation + journal).
//!
//! `#[path]`-include of the module's own `mod.rs` — identical bytes to the
//! post-wiring build (`super::` inside resolves under `settlements`,
//! `crate::` through the shims). The tenant DDL the tests apply is the same
//! byte-identical `settlements::ddl::TENANT_DDL` proposed for the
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
mod tax {
    pub use core_lib::tax::*;
}
mod finance {
    pub mod vault {
        pub use core_lib::finance::vault::*;
    }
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
    /// The included settlements tree (now carrying `corrections`) sees its
    /// own siblings through `crate::finance::settlements::*` — map that to
    /// the `#[path]`-included module below, like the post-wiring crate.
    pub mod settlements {
        pub use crate::settlements::*;
    }
}

#[allow(dead_code)]
#[path = "../../src/finance/settlements/mod.rs"]
pub mod settlements;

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

use settlements::error::SettlementError;
use settlements::service;
use settlements::types::*;

fn skip() -> bool {
    common::docker_tests_disabled()
}

const POST_DATE: &str = "2026-06-15";
const BILL_DATE: &str = "2026-06-01";
const BANK_ACCOUNT: &str = "1000";
const AR_CONTROL: &str = "1200";
const AP_CONTROL: &str = "2100";
const REVENUE: &str = "4000";
const EXPENSE: &str = "5000";
const TAX_PAYABLE: &str = "2300";
const TAX_RECEIVABLE: &str = "1400";
const CUSTOMER_ADVANCE: &str = "2200";
const VENDOR_ADVANCE: &str = "1500";

// ---------------------------------------------------------------------------
// fixture — the C04 kernel stack + receivables + payables + the settlements
// DDL under test; a CUSTOMER party, a VENDOR party, and a distinct approver
// principal (SoD `requester_neq_approver` needs two principals).
// ---------------------------------------------------------------------------

struct Fx {
    harness: FinanceHarness,
    tenant: TenantFixture,
    book_id: Uuid,
    customer_id: Uuid,
    vendor_id: Uuid,
    terms_id: Uuid,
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
    ht.exec(core_lib::finance::receivables::ddl::TENANT_DDL)
        .await
        .expect("receivables ddl");
    ht.exec(core_lib::finance::payables::ddl::TENANT_DDL)
        .await
        .expect("payables ddl");
    // The C05 bytes-under-test — same file as the proposed migration.
    ht.exec(settlements::ddl::TENANT_DDL)
        .await
        .expect("settlements ddl");
    ht.exec(&bank_details::setup(
        mapped.entity_id,
        &[
            ("vault:bank/sbx-v1", "3000"),
            ("vault:bank/live-v1", "3000"),
            ("vault:bank/m-v1", "3000"),
            ("vault:bank/rotated-v2", "4444"),
            ("vault:bank/e-v1", "3000"),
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
                start_date: context::AccountingDate::parse(start).unwrap(),
                end_date: context::AccountingDate::parse(end).unwrap(),
            },
        )
        .await
        .expect("fiscal period");
    }

    ht.exec(
        "INSERT INTO chart_of_accounts \
         (account_number, account_name, account_type, current_balance, is_active) \
         VALUES \
         ('1000','Operating bank','ASSET',0,true), \
         ('1200','Accounts receivable','ASSET',0,true), \
         ('1500','Vendor advances','ASSET',0,true), \
         ('2100','Accounts payable','LIABILITY',0,true), \
         ('2200','Customer deposits','LIABILITY',0,true), \
         ('2300','Tax payable','LIABILITY',0,true), \
         ('1400','Tax receivable','ASSET',0,true), \
         ('4000','Revenue','REVENUE',0,true), \
         ('5000','Expense','EXPENSE',0,true)",
    )
    .await
    .expect("chart seed");

    // §11.5: a configured TEST_PROFILE tax — deliberately synthetic, never a
    // statutory rate.
    ht.exec(
        "INSERT INTO tax_codes (code, name, jurisdiction, inclusive, components, is_active) \
         VALUES \
         ('TEST_PROFILE','Test profile 20','US',false,'[{\"name\":\"TP\",\"rate\":\"20\",\"account_number\":\"2300\"}]',true), \
         ('GST18','GST 18','IN',false,'[{\"name\":\"CGST\",\"rate\":\"9\",\"account_number\":\"2300\"},{\"name\":\"SGST\",\"rate\":\"9\",\"account_number\":\"2300\"}]',true)",
    )
    .await
    .expect("tax codes seed");

    let cmd = Uuid::new_v4();
    let customer_id = Uuid::new_v4();
    let vendor_id = Uuid::new_v4();
    for (pid, name, role) in [
        (customer_id, "Customer Corp", "CUSTOMER"),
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

    let terms_id = Uuid::new_v4();
    ht.exec(&format!(
        "INSERT INTO payment_terms (payment_terms_id, entity_id, code, label, due_days, \
         discount_percent, discount_days) \
         VALUES ('{terms_id}', '{}', 'N30', 'Net 30', 30, '2.500000', 10)",
        mapped.entity_id
    ))
    .await
    .expect("payment terms seed");

    let bank_account_id: Uuid = ht
        .tx
        .query_one(Statement::from_string(
            sea_orm::DbBackend::Postgres,
            "SELECT id::text AS v FROM chart_of_accounts WHERE account_number = '1000'".to_string(),
        ))
        .await
        .expect("bank account lookup")
        .and_then(|r| r.try_get::<Option<String>>("", "v").ok().flatten())
        .and_then(|s| Uuid::parse_str(&s).ok())
        .expect("bank account row");
    ht.commit().await.expect("fixture commit");

    let pool2 = harness.pool_conn().await;
    for (role, account_number) in [
        ("AR_CONTROL", AR_CONTROL),
        ("AP_CONTROL", AP_CONTROL),
        ("REVENUE_DEFAULT", REVENUE),
        ("EXPENSE_DEFAULT", EXPENSE),
        ("TAX_PAYABLE", TAX_PAYABLE),
        ("TAX_RECEIVABLE", TAX_RECEIVABLE),
        ("CUSTOMER_ADVANCE", CUSTOMER_ADVANCE),
        ("VENDOR_ADVANCE", VENDOR_ADVANCE),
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
            correlation_id: Some("corr-c05".into()),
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
            correlation_id: Some("corr-c05-approver".into()),
            causation_id: None,
        },
    )
    .await
    .expect("approver ctx");

    Some(Fx {
        harness,
        tenant,
        book_id: book.id,
        customer_id,
        vendor_id,
        terms_id,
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
             VALUES ('{user}','{user}@settlements.test','!external-auth','','') \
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

fn committed(exec: &Result<Execution, SettlementError>) -> serde_json::Value {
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

fn committed_payable(
    exec: &Result<Execution, core_lib::finance::payables::PayableError>,
) -> serde_json::Value {
    let exec = exec.as_ref().expect("execution");
    let receipt = match exec {
        Execution::Committed { receipt, .. } | Execution::Replay { receipt, .. } => receipt,
    };
    assert_eq!(receipt.state.as_str(), "SUCCEEDED", "{receipt:?}");
    receipt.result.clone().expect("result json")
}

fn denied(exec: &Result<Execution, SettlementError>, code: &str) -> String {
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

/// The §11.5 invoice: 100.0000 net + TEST_PROFILE tax 20.0000 → 120.0000.
fn invoice_spec(fx: &Fx, party: Uuid) -> dty::DraftSpec {
    dty::DraftSpec {
        tax: Default::default(),
        kind: dty::DocumentKind::Invoice,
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
        memo: "test invoice".into(),
        source_channel: "API".into(),
        lines: vec![line(
            "Consulting",
            "1.00000000",
            "100.00000000",
            Some("TEST_PROFILE"),
        )],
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

async fn issue(fx: &Fx, key: &str, header_id: Uuid, version: i64) -> serde_json::Value {
    let exec = docs::issue_document(
        &fx.harness.registry,
        &fx.owner_ctx,
        key,
        dty::IssueSpec {
            header_id,
            expected_version: version,
            series_id: None,
            book_id: Some(fx.book_id),
            accounting_date: post_date(),
            issue_date: None,
            approval_id: None,
            rate_version_id: None,
        },
    )
    .await
    .expect("issue command");
    committed_doc(Ok(exec))
}

/// Issue the §11.5 invoice → its open item materializes through the C03 hook.
/// Returns (header_id, open_item_id).
async fn issued_invoice_item(fx: &Fx, tag: &str) -> (Uuid, Uuid) {
    issued_invoice_item_for(fx, tag, fx.customer_id).await
}

async fn issued_invoice_item_for(fx: &Fx, tag: &str, party: Uuid) -> (Uuid, Uuid) {
    let (hid, v) = draft(fx, &format!("d-{tag}"), invoice_spec(fx, party)).await;
    issue(fx, &format!("i-{tag}"), hid, v).await;
    let item_id: Uuid = query_value(
        fx,
        &format!(
            "SELECT open_item_id::text AS v FROM {} WHERE origin_header_id = '{hid}'",
            fx.tenant.table("ar_open_items")
        ),
    )
    .await
    .expect("ar open item materialized")
    .parse()
    .unwrap();
    (hid, item_id)
}

fn target(open_item_id: Uuid, amount: &str) -> PaymentTarget {
    PaymentTarget {
        open_item_id,
        amount: Decimal::from_str_exact(amount).unwrap(),
    }
}

fn receipt_spec(
    fx: &Fx,
    source_ref: &str,
    amount: &str,
    targets: Vec<PaymentTarget>,
) -> RecordSpec {
    RecordSpec {
        source_ref: source_ref.into(),
        amount: Decimal::from_str_exact(amount).unwrap(),
        currency: "USD".into(),
        party_id: fx.customer_id,
        book_id: fx.book_id,
        funding_account_id: fx.bank_account_id,
        accounting_date: post_date(),
        channel: PaymentChannel::Api,
        evidence_id: None,
        provider_source: None,
        beneficiary_id: None,
        targets,
    }
}

fn payment_spec(
    fx: &Fx,
    source_ref: &str,
    amount: &str,
    targets: Vec<PaymentTarget>,
) -> RecordSpec {
    RecordSpec {
        source_ref: source_ref.into(),
        amount: Decimal::from_str_exact(amount).unwrap(),
        currency: "USD".into(),
        party_id: fx.vendor_id,
        book_id: fx.book_id,
        funding_account_id: fx.bank_account_id,
        accounting_date: post_date(),
        channel: PaymentChannel::Api,
        evidence_id: None,
        provider_source: None,
        beneficiary_id: None,
        targets,
    }
}

async fn record_receipt(
    fx: &Fx,
    key: &str,
    spec: RecordSpec,
) -> Result<Execution, SettlementError> {
    service::record_receipt(&fx.harness.registry, &fx.owner_ctx, key, spec).await
}

async fn record_payment(
    fx: &Fx,
    key: &str,
    spec: RecordSpec,
) -> Result<Execution, SettlementError> {
    service::record_payment(&fx.harness.registry, &fx.owner_ctx, key, spec).await
}

async fn unapplied_apply(
    fx: &Fx,
    key: &str,
    payment_id: Uuid,
    targets: Vec<PaymentTarget>,
) -> Result<Execution, SettlementError> {
    service::apply_unapplied(
        &fx.harness.registry,
        &fx.owner_ctx,
        key,
        UnappliedApplySpec {
            payment_id,
            book_id: fx.book_id,
            expected_version: None,
            targets,
            accounting_date: post_date(),
        },
    )
    .await
}

async fn reverse(fx: &Fx, key: &str, allocation_id: Uuid) -> Result<Execution, SettlementError> {
    service::reverse_allocation(
        &fx.harness.registry,
        &fx.owner_ctx,
        key,
        ReverseSpec {
            allocation_id,
            book_id: fx.book_id,
            accounting_date: post_date(),
        },
    )
    .await
}

/// Posted bill → ap open item. Returns (bill_id, header_id, open_item_id).
async fn posted_bill_item(fx: &Fx, tag: &str, amount: &str) -> (Uuid, Uuid, Uuid) {
    let spec = dty::DraftSpec {
        tax: Default::default(),
        kind: dty::DocumentKind::Bill,
        party_id: fx.vendor_id,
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
        lines: vec![line("Materials", "1.00000000", amount, None)],
    };
    let (hid, hv) = draft(fx, &format!("d-{tag}"), spec).await;
    let exec = core_lib::finance::payables::service::register_bill(
        &fx.harness.registry,
        &fx.owner_ctx,
        &format!("r-{tag}"),
        core_lib::finance::payables::types::RegisterSpec {
            header_id: hid,
            vendor_reference: format!("VND-{tag}"),
            vendor_invoice_date: context::AccountingDate::parse(BILL_DATE).unwrap(),
            evidence_id: None,
            beneficiary_id: None,
            allow_ref_collision: false,
        },
    )
    .await;
    let r = committed_payable(&exec);
    let bill_id: Uuid = r["bill"]["bill_id"].as_str().unwrap().parse().unwrap();
    let exec = core_lib::finance::payables::service::submit_bill(
        &fx.harness.registry,
        &fx.owner_ctx,
        &format!("s-{tag}"),
        core_lib::finance::payables::types::SubmitSpec {
            bill_id,
            accounting_date: post_date(),
        },
    )
    .await;
    committed_payable(&exec);
    let exec = core_lib::finance::payables::service::decide_bill(
        &fx.harness.registry,
        &fx.approver_ctx,
        &format!("a-{tag}"),
        core_lib::finance::payables::types::DecideSpec {
            bill_id,
            decision: "APPROVE".into(),
            reason: None,
        },
    )
    .await;
    committed_payable(&exec);
    let exec = core_lib::finance::payables::service::post_bill(
        &fx.harness.registry,
        &fx.owner_ctx,
        &format!("p-{tag}"),
        core_lib::finance::payables::types::PostSpec {
            bill_id,
            header_id: hid,
            book_id: fx.book_id,
            accounting_date: post_date(),
            expected_version: hv,
        },
    )
    .await;
    let r = committed_payable(&exec);
    let open_item_id: Uuid = r["open_item_id"].as_str().unwrap().parse().unwrap();
    (bill_id, hid, open_item_id)
}

/// Sum of money into/out of a chart account from journal lines.
async fn account_movement(fx: &Fx, account_number: &str) -> String {
    query_value(
        fx,
        &format!(
            "SELECT COALESCE(SUM(debit_amount - credit_amount),0)::text AS v \
             FROM {} l JOIN {} a ON a.id = l.account_id \
             WHERE a.account_number = '{account_number}'",
            fx.tenant.table("book_journal_lines"),
            fx.tenant.table("chart_of_accounts"),
        ),
    )
    .await
    .unwrap_or_else(|| "none".into())
}

async fn journal_lines(fx: &Fx, journal_id: &str) -> String {
    query_value(
        fx,
        &format!(
            "SELECT string_agg(a.account_number || ':' || l.debit_amount::text || ':' || l.credit_amount::text, ',' ORDER BY l.ordinal) AS v \
             FROM {} l JOIN {} a ON a.id = l.account_id \
             WHERE l.journal_id = '{journal_id}'",
            fx.tenant.table("book_journal_lines"),
            fx.tenant.table("chart_of_accounts"),
        ),
    )
    .await
    .unwrap_or_else(|| "none".into())
}

async fn payment_field(fx: &Fx, payment_id: Uuid, col: &str) -> String {
    query_value(
        fx,
        &format!(
            "SELECT {col}::text AS v FROM {} WHERE payment_id = '{payment_id}'",
            fx.tenant.table("payment_records")
        ),
    )
    .await
    .expect("payment row")
}

// ===========================================================================
// §11.5 journey — AR side: invoice 100 + TEST_PROFILE 20 → receive 40 → 80 →
// provider re-import → AR 0 / revenue 100 / tax 20 / receipts 120, no dup;
// reverse one receipt → AR reopens exactly.
// ===========================================================================

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn ar_journey_receipts_dedupe_and_reopen() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("c05_jar").await else {
        panic!("docker required");
    };
    docs::upsert_series(
        &fx.harness.registry,
        &fx.owner_ctx,
        "s-inv",
        series(dty::DocumentKind::Invoice, "INV"),
    )
    .await
    .unwrap();

    let (_hid, item) = issued_invoice_item(&fx, "j").await;

    // Receive 40 against the 120 invoice.
    let mut spec = receipt_spec(&fx, "rcpt-1", "40.0000", vec![target(item, "40.0000")]);
    spec.provider_source = Some(ProviderSource {
        provider: "psp-sandbox".into(),
        source_event_id: "evt-1001".into(),
    });
    let r = committed(&record_receipt(&fx, "r-1", spec).await);
    let payment1: Uuid = r["payment_id"].as_str().unwrap().parse().unwrap();
    assert_eq!(r["kind"].as_str().unwrap(), "RECEIPT");
    assert_eq!(r["allocated_total"].as_str().unwrap(), "40.0000");
    assert_eq!(r["unapplied_amount"].as_str().unwrap(), "0.0000");
    // Money journal: DR bank 40 / CR AR control 40.
    let j1 = journal_lines(&fx, r["journal_id"].as_str().unwrap()).await;
    assert_eq!(j1, "1000:40.0000:0.0000,1200:0.0000:40.0000", "{j1}");
    assert_eq!(
        payment_field(&fx, payment1, "unapplied_amount").await,
        "0.0000"
    );

    // Item carries 40 allocated, 80 open.
    assert_eq!(
        query_value(
            &fx,
            &format!(
                "SELECT allocated_total::text || '|' || open_amount::text AS v \
                 FROM {} WHERE open_item_id = '{item}'",
                fx.tenant.table("ar_open_items")
            ),
        )
        .await
        .unwrap(),
        "40.0000|80.0000"
    );

    // Receive 80 — the remaining balance.
    let mut spec2 = receipt_spec(&fx, "rcpt-2", "80.0000", vec![target(item, "80.0000")]);
    spec2.provider_source = Some(ProviderSource {
        provider: "psp-sandbox".into(),
        source_event_id: "evt-1002".into(),
    });
    let r2 = committed(&record_receipt(&fx, "r-2", spec2).await);
    assert_eq!(r2["unapplied_amount"].as_str().unwrap(), "0.0000");

    // Item settled; AR control nets to zero; revenue 100 + tax 20 stand.
    assert_eq!(
        query_value(
            &fx,
            &format!(
                "SELECT open_amount::text || '|' || lifecycle AS v FROM {} \
                 WHERE open_item_id = '{item}'",
                fx.tenant.table("ar_open_items")
            ),
        )
        .await
        .unwrap(),
        "0.0000|SETTLED"
    );
    assert_eq!(account_movement(&fx, AR_CONTROL).await, "0.0000");
    assert_eq!(account_movement(&fx, REVENUE).await, "-100.0000");
    assert_eq!(account_movement(&fx, TAX_PAYABLE).await, "-20.0000");
    assert_eq!(account_movement(&fx, BANK_ACCOUNT).await, "120.0000");

    // Re-import the same provider event under a NEW request key — dedupe
    // replays the recorded payment, never books a second receipt.
    let dup = receipt_spec(&fx, "rcpt-2", "80.0000", vec![target(item, "80.0000")]);
    let mut dup = dup;
    dup.provider_source = Some(ProviderSource {
        provider: "psp-sandbox".into(),
        source_event_id: "evt-1002".into(),
    });
    let r3 = committed(&record_receipt(&fx, "r-2-RETRY", dup).await);
    assert!(r3["deduplicated"].as_bool().unwrap());
    assert_eq!(
        r3["payment_id"].as_str().unwrap(),
        r2["payment_id"].as_str().unwrap()
    );

    // Receipts total 120 — exactly two payment records, two journals.
    assert_eq!(
        query_value(
            &fx,
            &format!(
                "SELECT COALESCE(SUM(amount),0)::text AS v FROM {} WHERE kind = 'RECEIPT'",
                fx.tenant.table("payment_records")
            ),
        )
        .await
        .unwrap(),
        "120.0000"
    );
    assert_eq!(
        count_where(&fx, "payment_records", "WHERE kind = 'RECEIPT'").await,
        2
    );
    // No duplicate receipt or revenue: one issue journal + two money journals.
    assert_eq!(count_where(&fx, "book_journals", "").await, 3);

    // Reverse the second receipt's allocation — AR reopens by exactly 80.
    let alloc2: Uuid = r2["allocations"][0]["allocation_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let rr = committed(&reverse(&fx, "rev-1", alloc2).await);
    assert_eq!(rr["item_open_amount"].as_str().unwrap(), "80.0000");
    let jrev = journal_lines(&fx, rr["journal_id"].as_str().unwrap()).await;
    // Reclass the money back into unapplied cash: DR AR / CR customer advance.
    assert_eq!(jrev, "1200:80.0000:0.0000,2200:0.0000:80.0000", "{jrev}");
    assert_eq!(
        query_value(
            &fx,
            &format!(
                "SELECT open_amount::text || '|' || lifecycle AS v FROM {} \
                 WHERE open_item_id = '{item}'",
                fx.tenant.table("ar_open_items")
            ),
        )
        .await
        .unwrap(),
        "80.0000|OPEN"
    );
    // AR control now reads the reopened 80; the returned cash sits in
    // customer advance until re-applied or refunded.
    assert_eq!(account_movement(&fx, AR_CONTROL).await, "80.0000");
    assert_eq!(account_movement(&fx, CUSTOMER_ADVANCE).await, "-80.0000");
    assert_eq!(
        payment_field(
            &fx,
            r2["payment_id"].as_str().unwrap().parse().unwrap(),
            "unapplied_amount"
        )
        .await,
        "80.0000"
    );
    // REVERSAL event appended — the APPLY fact was never edited.
    assert_eq!(
        count_where(
            &fx,
            "ar_allocation_events",
            &format!("WHERE open_item_id = '{item}' AND kind = 'REVERSAL'")
        )
        .await,
        1
    );
    assert_eq!(
        count_where(
            &fx,
            "ar_allocation_events",
            &format!("WHERE open_item_id = '{item}' AND kind = 'APPLY'")
        )
        .await,
        2
    );

    teardown(&fx).await;
}

// ===========================================================================
// §11.5 journey — AP mirror: bill → payment allocated → AP settles.
// ===========================================================================

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn ap_journey_payment_allocates() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("c05_jap").await else {
        panic!("docker required");
    };
    docs::upsert_series(
        &fx.harness.registry,
        &fx.owner_ctx,
        "s-bill",
        series(dty::DocumentKind::Bill, "BILL"),
    )
    .await
    .unwrap();

    let (_bill, _hid, item) = posted_bill_item(&fx, "jap", "1000.0000").await;

    let r = committed(
        &record_payment(
            &fx,
            "p-1",
            payment_spec(&fx, "pay-1", "1000.0000", vec![target(item, "1000.0000")]),
        )
        .await,
    );
    assert_eq!(r["kind"].as_str().unwrap(), "PAYMENT");
    assert_eq!(r["direction"].as_str().unwrap(), "OUT");
    // Money out: DR AP control / CR bank.
    let j = journal_lines(&fx, r["journal_id"].as_str().unwrap()).await;
    assert_eq!(j, "2100:1000.0000:0.0000,1000:0.0000:1000.0000", "{j}");
    assert_eq!(
        query_value(
            &fx,
            &format!(
                "SELECT open_amount::text || '|' || lifecycle AS v FROM {} \
                 WHERE open_item_id = '{item}'",
                fx.tenant.table("ap_open_items")
            ),
        )
        .await
        .unwrap(),
        "0.0000|SETTLED"
    );
    assert_eq!(account_movement(&fx, AP_CONTROL).await, "0.0000");

    teardown(&fx).await;
}

// ===========================================================================
// Overpayment → unapplied cash; deposit → unapplied.apply later.
// ===========================================================================

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn overpayment_lands_as_unapplied_cash() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("c05_over").await else {
        panic!("docker required");
    };
    docs::upsert_series(
        &fx.harness.registry,
        &fx.owner_ctx,
        "s-inv",
        series(dty::DocumentKind::Invoice, "INV"),
    )
    .await
    .unwrap();
    let (_hid, item) = issued_invoice_item(&fx, "ov").await;

    // 150 against a 120 item — overpayment parks as unapplied cash.
    let r = committed(
        &record_receipt(
            &fx,
            "r-ov",
            receipt_spec(&fx, "rcpt-ov", "150.0000", vec![target(item, "120.0000")]),
        )
        .await,
    );
    let payment_id: Uuid = r["payment_id"].as_str().unwrap().parse().unwrap();
    assert_eq!(r["allocated_total"].as_str().unwrap(), "120.0000");
    assert_eq!(r["unapplied_amount"].as_str().unwrap(), "30.0000");
    let j = journal_lines(&fx, r["journal_id"].as_str().unwrap()).await;
    assert_eq!(
        j, "1000:150.0000:0.0000,1200:0.0000:120.0000,2200:0.0000:30.0000",
        "{j}"
    );
    // The document never goes negative.
    assert_eq!(
        query_value(
            &fx,
            &format!(
                "SELECT open_amount::text AS v FROM {} WHERE open_item_id = '{item}'",
                fx.tenant.table("ar_open_items")
            ),
        )
        .await
        .unwrap(),
        "0.0000"
    );
    // First-class balance: the settlement residual IS the unapplied cash.
    let settlement_id = r["settlement_id"].as_str().unwrap();
    assert_eq!(
        query_value(
            &fx,
            &format!(
                "SELECT residual::text AS v FROM {} WHERE settlement_id = '{settlement_id}'",
                fx.tenant.table("ar_settlement_sources")
            ),
        )
        .await
        .unwrap(),
        "30.0000"
    );

    // A second invoice appears — the parked cash applies through the same
    // locked path.
    let (_hid2, item2) = issued_invoice_item(&fx, "ov2").await;
    let ra =
        committed(&unapplied_apply(&fx, "ua-1", payment_id, vec![target(item2, "30.0000")]).await);
    assert_eq!(ra["settlement_residual"].as_str().unwrap(), "0.0000");
    let ja = journal_lines(&fx, ra["journal_id"].as_str().unwrap()).await;
    // Deposit released into AR: DR customer advance / CR AR control.
    assert_eq!(ja, "2200:30.0000:0.0000,1200:0.0000:30.0000", "{ja}");
    assert_eq!(
        payment_field(&fx, payment_id, "unapplied_amount").await,
        "0.0000"
    );
    assert_eq!(
        query_value(
            &fx,
            &format!(
                "SELECT open_amount::text || '|' || lifecycle AS v FROM {} \
                 WHERE open_item_id = '{item2}'",
                fx.tenant.table("ar_open_items")
            ),
        )
        .await
        .unwrap(),
        "90.0000|OPEN"
    );

    teardown(&fx).await;
}

/// A receipt with no targets is a deposit — all unapplied until applied.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn deposit_receipt_unapplied_then_apply() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("c05_dep").await else {
        panic!("docker required");
    };
    docs::upsert_series(
        &fx.harness.registry,
        &fx.owner_ctx,
        "s-inv",
        series(dty::DocumentKind::Invoice, "INV"),
    )
    .await
    .unwrap();

    let r = committed(
        &record_receipt(&fx, "r-dep", receipt_spec(&fx, "dep-1", "500.0000", vec![])).await,
    );
    let payment_id: Uuid = r["payment_id"].as_str().unwrap().parse().unwrap();
    assert_eq!(r["unapplied_amount"].as_str().unwrap(), "500.0000");
    let j = journal_lines(&fx, r["journal_id"].as_str().unwrap()).await;
    assert_eq!(j, "1000:500.0000:0.0000,2200:0.0000:500.0000", "{j}");
    // The settlement exists eagerly — the deposit is a real open balance.
    let settlement_id = r["settlement_id"].as_str().unwrap().to_string();
    assert_eq!(
        query_value(
            &fx,
            &format!(
                "SELECT residual::text || '|' || lifecycle AS v FROM {} WHERE settlement_id = '{settlement_id}'",
                fx.tenant.table("ar_settlement_sources")
            ),
        )
        .await
        .unwrap(),
        "500.0000|OPEN"
    );

    let (_hid, item) = issued_invoice_item(&fx, "dep-i").await;
    let ra = committed(
        &unapplied_apply(&fx, "ua-dep", payment_id, vec![target(item, "120.0000")]).await,
    );
    assert_eq!(ra["settlement_residual"].as_str().unwrap(), "380.0000");
    assert_eq!(
        payment_field(&fx, payment_id, "unapplied_amount").await,
        "380.0000"
    );

    teardown(&fx).await;
}

// ===========================================================================
// Provider source identity — domain dedupe independent of the request key.
// ===========================================================================

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn provider_event_dedupes_under_new_key() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("c05_dedup").await else {
        panic!("docker required");
    };
    docs::upsert_series(
        &fx.harness.registry,
        &fx.owner_ctx,
        "s-inv",
        series(dty::DocumentKind::Invoice, "INV"),
    )
    .await
    .unwrap();
    let (_hid, item) = issued_invoice_item(&fx, "dd").await;

    let mut spec = receipt_spec(&fx, "rcpt-dd", "40.0000", vec![target(item, "40.0000")]);
    spec.provider_source = Some(ProviderSource {
        provider: "psp-sandbox".into(),
        source_event_id: "evt-9001".into(),
    });
    let r1 = committed(&record_receipt(&fx, "k-1", spec.clone()).await);
    // Same provider event, NEW idempotency key — must not book twice.
    let r2 = committed(&record_receipt(&fx, "k-2-different-key", spec).await);
    assert!(r2["deduplicated"].as_bool().unwrap());
    assert_eq!(r1["payment_id"], r2["payment_id"]);
    assert_eq!(count_where(&fx, "payment_records", "").await, 1);
    assert_eq!(count_where(&fx, "payment_source_events", "").await, 1);
    // One journal for the receipt — the dedupe replay writes nothing.
    assert_eq!(count_where(&fx, "book_journals", "WHERE 1=1").await, 2);

    // Same provider event id with DIFFERENT money — a real conflict, never a
    // silent second booking.
    let mut conflict = receipt_spec(&fx, "rcpt-dd2", "41.0000", vec![target(item, "41.0000")]);
    conflict.provider_source = Some(ProviderSource {
        provider: "psp-sandbox".into(),
        source_event_id: "evt-9001".into(),
    });
    let exec = record_receipt(&fx, "k-3", conflict).await;
    denied(&exec, "IDEMPOTENCY_CONFLICT");

    teardown(&fx).await;
}

/// A manual receipt carries no stable identity — a same-party/same-amount/
/// near-date sibling flags a duplicate-review WorkItem (never silent).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn manual_receipt_flags_duplicate_review() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("c05_dup").await else {
        panic!("docker required");
    };
    docs::upsert_series(
        &fx.harness.registry,
        &fx.owner_ctx,
        "s-inv",
        series(dty::DocumentKind::Invoice, "INV"),
    )
    .await
    .unwrap();
    let (_hid, item) = issued_invoice_item(&fx, "du").await;

    let mut first = receipt_spec(&fx, "man-1", "40.0000", vec![target(item, "40.0000")]);
    first.channel = PaymentChannel::Manual;
    committed(&record_receipt(&fx, "m-1", first).await);
    // Both receipts record — no silent merge — and a review task exists.
    let mut second = receipt_spec(&fx, "man-2", "40.0000", vec![target(item, "40.0000")]);
    second.channel = PaymentChannel::Manual;
    let r2 = committed(&record_receipt(&fx, "m-2", second).await);
    assert_eq!(
        count_where(&fx, "payment_records", "WHERE kind = 'RECEIPT'").await,
        2
    );
    assert_eq!(
        count_where(
            &fx,
            "work_items",
            "WHERE item_type = 'payments.duplicate_review'"
        )
        .await,
        1
    );
    let wi: Uuid = r2["duplicate_review_work_item_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let params = query_value(
        &fx,
        &format!(
            "SELECT safe_parameters::text AS v FROM {} WHERE work_item_id = '{wi}'",
            fx.tenant.table("work_items")
        ),
    )
    .await
    .unwrap();
    assert!(params.contains("candidate_payment_id"), "{params}");

    teardown(&fx).await;
}

// ===========================================================================
// Locked allocation: concurrent partial applies can never overspend residual.
// ===========================================================================

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn concurrent_unapplied_applies_linearize() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("c05_race").await else {
        panic!("docker required");
    };
    docs::upsert_series(
        &fx.harness.registry,
        &fx.owner_ctx,
        "s-inv",
        series(dty::DocumentKind::Invoice, "INV"),
    )
    .await
    .unwrap();
    // Invoice 120; a 2400 deposit; four racers each applying 800 of it to
    // a 3060-capacity... — items need capacity: issue one more invoice.
    // Simpler: one invoice of 120 won't fit; use the deposit against a
    // second large item instead.
    let (_h1, _item1) = issued_invoice_item(&fx, "ra").await;
    // Deposit 2400 unapplied.
    let r = committed(
        &record_receipt(
            &fx,
            "r-race",
            receipt_spec(&fx, "dep-race", "2400.0000", vec![]),
        )
        .await,
    );
    let payment_id: Uuid = r["payment_id"].as_str().unwrap().parse().unwrap();
    // Big invoice to absorb 2400.
    let spec = dty::DraftSpec {
        tax: Default::default(),
        lines: vec![
            line("Big", "1.00000000", "2500.00000000", None),
            line("B", "1.00000000", "500.00000000", None),
        ],
        ..invoice_spec(&fx, fx.customer_id)
    };
    let (hid, v) = draft(&fx, "d-big", spec).await;
    issue(&fx, "i-big", hid, v).await;
    let big_item: Uuid = query_value(
        &fx,
        &format!(
            "SELECT open_item_id::text AS v FROM {} WHERE origin_header_id = '{hid}'",
            fx.tenant.table("ar_open_items")
        ),
    )
    .await
    .unwrap()
    .parse()
    .unwrap();

    const N: usize = 4;
    let gate = Arc::new(RaceGate::new(N));
    let mut handles = Vec::new();
    for i in 0..N {
        let reg = fx.harness.registry.clone();
        let ctx = fx.owner_ctx.clone();
        let g = gate.clone();
        handles.push(tokio::spawn(async move {
            g.wait().await;
            service::apply_unapplied(
                &reg,
                &ctx,
                &format!("race-{i}"),
                UnappliedApplySpec {
                    payment_id,
                    book_id: fx.book_id,
                    expected_version: None,
                    targets: vec![target(big_item, "800.0000")],
                    accounting_date: post_date(),
                },
            )
            .await
        }));
    }
    let mut ok = 0usize;
    let mut residual_denials = 0usize;
    for h in handles {
        match h.await.unwrap() {
            Ok(Execution::Committed { receipt, .. }) | Ok(Execution::Replay { receipt, .. }) => {
                match receipt.state.as_str() {
                    "SUCCEEDED" => ok += 1,
                    "DENIED" => {
                        assert_eq!(receipt.error_code.as_deref(), Some("INSUFFICIENT_RESIDUAL"));
                        residual_denials += 1;
                    }
                    s => panic!("unexpected receipt state {s}"),
                }
            }
            Err(e) => {
                assert!(
                    matches!(e.code(), "INSUFFICIENT_RESIDUAL" | "RETRYABLE_CONFLICT"),
                    "unexpected error {e:?}"
                );
                residual_denials += 1;
            }
        }
    }
    // 2400 residual / 800 each → exactly 3 commit, the 4th is denied.
    assert_eq!(ok, 3, "exactly 2400 of the deposit fits");
    assert_eq!(residual_denials, 1);
    assert_eq!(
        query_value(
            &fx,
            &format!(
                "SELECT residual::text AS v FROM {} s JOIN {} p ON p.settlement_id = s.settlement_id \
                 WHERE p.payment_id = '{payment_id}'",
                fx.tenant.table("ar_settlement_sources"),
                fx.tenant.table("payment_records"),
            ),
        )
        .await
        .unwrap(),
        "0.0000"
    );
    assert_eq!(
        payment_field(&fx, payment_id, "unapplied_amount").await,
        "0.0000"
    );
    assert_eq!(
        count_where(
            &fx,
            "ar_allocation_events",
            &format!("WHERE open_item_id = '{big_item}' AND kind = 'APPLY'")
        )
        .await,
        3
    );

    teardown(&fx).await;
}

// ===========================================================================
// Refunds / chargebacks — separate money events, residual-gated.
// ===========================================================================

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn refund_consumes_unapplied_residual() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("c05_ref").await else {
        panic!("docker required");
    };
    docs::upsert_series(
        &fx.harness.registry,
        &fx.owner_ctx,
        "s-inv",
        series(dty::DocumentKind::Invoice, "INV"),
    )
    .await
    .unwrap();
    let (_hid, item) = issued_invoice_item(&fx, "rf").await;

    let r = committed(
        &record_receipt(
            &fx,
            "r-rf",
            receipt_spec(&fx, "rcpt-rf", "150.0000", vec![target(item, "120.0000")]),
        )
        .await,
    );
    let payment_id: Uuid = r["payment_id"].as_str().unwrap().parse().unwrap();

    // Refund the 30 unapplied — a separate money event linked to the
    // original settlement.
    let rf = committed(
        &service::record_refund(
            &fx.harness.registry,
            &fx.owner_ctx,
            "rf-1",
            RefundSpec {
                original_payment_id: payment_id,
                book_id: fx.book_id,
                source_ref: "rf-1".into(),
                amount: Decimal::from_str_exact("30.0000").unwrap(),
                accounting_date: post_date(),
                evidence_id: None,
                reason: Some("overpaid".into()),
            },
        )
        .await,
    );
    let refund_id: Uuid = rf["payment_id"].as_str().unwrap().parse().unwrap();
    assert_eq!(rf["kind"].as_str().unwrap(), "REFUND");
    let jr = journal_lines(&fx, rf["journal_id"].as_str().unwrap()).await;
    assert_eq!(jr, "2200:30.0000:0.0000,1000:0.0000:30.0000", "{jr}");
    assert_eq!(
        payment_field(&fx, refund_id, "linked_payment_id").await,
        payment_id.to_string()
    );
    // The original settlement's residual consumed — unapplied now zero.
    assert_eq!(
        payment_field(&fx, payment_id, "unapplied_amount").await,
        "0.0000"
    );
    assert_eq!(
        count_where(
            &fx,
            "payment_events",
            &format!("WHERE payment_id = '{payment_id}' AND kind = 'REFUNDED'")
        )
        .await,
        1
    );

    // A further refund exceeds the residual — typed denial, nothing moves.
    let exec = service::record_refund(
        &fx.harness.registry,
        &fx.owner_ctx,
        "rf-2",
        RefundSpec {
            original_payment_id: payment_id,
            book_id: fx.book_id,
            source_ref: "rf-2".into(),
            amount: Decimal::from_str_exact("1.0000").unwrap(),
            accounting_date: post_date(),
            evidence_id: None,
            reason: None,
        },
    )
    .await;
    denied(&exec, "INSUFFICIENT_RESIDUAL");

    teardown(&fx).await;
}

/// A chargeback pays the bank-pull back out of the unapplied residual and
/// always leaves a review WorkItem — clawbacks need human follow-up.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn chargeback_records_money_event_and_review() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("c05_cb").await else {
        panic!("docker required");
    };
    docs::upsert_series(
        &fx.harness.registry,
        &fx.owner_ctx,
        "s-inv",
        series(dty::DocumentKind::Invoice, "INV"),
    )
    .await
    .unwrap();
    let r = committed(
        &record_receipt(
            &fx,
            "r-cb",
            receipt_spec(&fx, "rcpt-cb", "120.0000", vec![]),
        )
        .await,
    );
    let payment_id: Uuid = r["payment_id"].as_str().unwrap().parse().unwrap();

    let cb = committed(
        &service::record_chargeback(
            &fx.harness.registry,
            &fx.owner_ctx,
            "cb-1",
            ChargebackSpec {
                original_payment_id: payment_id,
                book_id: fx.book_id,
                source_ref: "cb-1".into(),
                amount: Decimal::from_str_exact("50.0000").unwrap(),
                accounting_date: post_date(),
                evidence_id: None,
                reason: Some("bank clawback".into()),
            },
        )
        .await,
    );
    assert_eq!(cb["kind"].as_str().unwrap(), "CHARGEBACK");
    assert!(cb["work_item_id"].as_str().is_some());
    assert_eq!(
        count_where(
            &fx,
            "work_items",
            "WHERE item_type = 'payments.chargeback_review'"
        )
        .await,
        1
    );
    assert_eq!(
        payment_field(&fx, payment_id, "unapplied_amount").await,
        "70.0000"
    );

    // A chargeback bigger than the residual denies — the caller reverses
    // allocations first (composition, never a forced negative).
    let exec = service::record_chargeback(
        &fx.harness.registry,
        &fx.owner_ctx,
        "cb-2",
        ChargebackSpec {
            original_payment_id: payment_id,
            book_id: fx.book_id,
            source_ref: "cb-2".into(),
            amount: Decimal::from_str_exact("100.0000").unwrap(),
            accounting_date: post_date(),
            evidence_id: None,
            reason: None,
        },
    )
    .await;
    denied(&exec, "INSUFFICIENT_RESIDUAL");

    teardown(&fx).await;
}

// ===========================================================================
// Payment intents: prepare → approve → release (sandbox executes end-to-end;
// live parks RELEASE_DISABLED truthfully, never calls a provider).
// ===========================================================================

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn prepare_approve_release_sandbox_executes() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("c05_sbx").await else {
        panic!("docker required");
    };
    docs::upsert_series(
        &fx.harness.registry,
        &fx.owner_ctx,
        "s-bill",
        series(dty::DocumentKind::Bill, "BILL"),
    )
    .await
    .unwrap();
    let (_bill, _hid, item) = posted_bill_item(&fx, "sbx", "1000.0000").await;

    // Beneficiary detail for the vendor — the intent pins its revision.
    let exec = md::register_beneficiary(
        &fx.harness.registry,
        &fx.owner_ctx,
        "ben-sbx",
        mdty::BeneficiarySpec {
            party_id: fx.vendor_id,
            label: "main".into(),
            currency: "USD".into(),
            account_display: "****3000".into(),
            secret_ref: bank_details::reference("vault:bank/sbx-v1"),
            evidence_id: None,
        },
    )
    .await;
    let rb = committed_md(exec);
    let beneficiary_id: Uuid = rb["beneficiary_id"].as_str().unwrap().parse().unwrap();

    // Prepare — intent + preview + bound approval request.
    let rp = committed(
        &service::prepare(
            &fx.harness.registry,
            &fx.owner_ctx,
            "prep-1",
            PrepareSpec {
                party_id: fx.vendor_id,
                book_id: fx.book_id,
                targets: vec![target(item, "1000.0000")],
                beneficiary_id: Some(beneficiary_id),
                paid_by: None,
                paid_reference: None,
                funding_account_id: fx.bank_account_id,
                value_date: post_date(),
                connector: IntentConnector::Sandbox,
                ttl_secs: None,
            },
        )
        .await,
    );
    let intent_id: Uuid = rp["intent_id"].as_str().unwrap().parse().unwrap();
    assert_eq!(rp["lifecycle"].as_str().unwrap(), "PREPARED");
    assert_eq!(rp["preview"]["total"].as_str().unwrap(), "1000.0000");
    assert_eq!(rp["preview"]["currency"].as_str().unwrap(), "USD");
    assert_eq!(rp["intent_digest"].as_str().unwrap().len(), 64);
    let approval_id: Uuid = rp["approval_id"].as_str().unwrap().parse().unwrap();

    // Rejecting then re-approving isn't possible — approve once.
    let ra = committed(
        &service::approve(
            &fx.harness.registry,
            &fx.approver_ctx,
            "appr-1",
            ApproveSpec {
                intent_id,
                decision: "APPROVE".into(),
                reason: Some("scheduled".into()),
            },
        )
        .await,
    );
    assert_eq!(ra["lifecycle"].as_str().unwrap(), "APPROVED");
    // The external effect lands APPROVED — staged, never dispatched.
    assert_eq!(
        query_value(
            &fx,
            &format!(
                "SELECT state::text AS v FROM {} WHERE approval_ref = '{approval_id}'",
                fx.tenant.table("external_effects")
            ),
        )
        .await
        .unwrap(),
        "APPROVED"
    );

    // Release — the sandbox connector runs the deterministic fake inside
    // the command tx: claim → submit → confirm → the money lands as a real
    // recorded payment + allocation + journal.
    let rr = committed(
        &service::release(
            &fx.harness.registry,
            &fx.owner_ctx,
            "rel-1",
            ReleaseSpec {
                intent_id,
                book_id: fx.book_id,
                accounting_date: post_date(),
                paid_reference: None,
            },
        )
        .await,
    );
    assert_eq!(rr["lifecycle"].as_str().unwrap(), "RELEASED_SANDBOX");
    let payment_id: Uuid = rr["payment_id"].as_str().unwrap().parse().unwrap();
    // The sandbox-released payment books exactly like payments.payment.record.
    let jp = journal_lines(&fx, rr["journal_id"].as_str().unwrap()).await;
    assert_eq!(jp, "2100:1000.0000:0.0000,1000:0.0000:1000.0000", "{jp}");
    assert_eq!(
        query_value(
            &fx,
            &format!(
                "SELECT open_amount::text || '|' || lifecycle AS v FROM {} WHERE open_item_id = '{item}'",
                fx.tenant.table("ap_open_items")
            ),
        )
        .await
        .unwrap(),
        "0.0000|SETTLED"
    );
    assert_eq!(
        query_value(
            &fx,
            &format!(
                "SELECT state::text AS v FROM {} WHERE approval_ref = '{approval_id}'",
                fx.tenant.table("external_effects")
            ),
        )
        .await
        .unwrap(),
        "CONFIRMED"
    );
    // Payment links back to the intent + the provider identity dedupes.
    assert_eq!(payment_field(&fx, payment_id, "channel").await, "SANDBOX");
    assert_eq!(
        payment_field(&fx, payment_id, "intent_id").await,
        intent_id.to_string()
    );
    assert_eq!(
        query_value(
            &fx,
            &format!(
                "SELECT lifecycle AS v FROM {} WHERE intent_id = '{intent_id}'",
                fx.tenant.table("payment_intents")
            ),
        )
        .await
        .unwrap(),
        "RELEASED_SANDBOX"
    );

    // A second release is a truthful denial — the intent is terminal.
    let exec = service::release(
        &fx.harness.registry,
        &fx.owner_ctx,
        "rel-2",
        ReleaseSpec {
            intent_id,
            book_id: fx.book_id,
            accounting_date: post_date(),
            paid_reference: None,
        },
    )
    .await;
    denied(&exec, "FORBIDDEN");
    assert_eq!(count_where(&fx, "payment_records", "").await, 1);

    teardown(&fx).await;
}

/// Live connector intents park at RELEASE_DISABLED — truthful, no provider
/// call, the effect stays APPROVED-but-unclaimed, a WorkItem surfaces it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn live_release_parks_disabled() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("c05_live").await else {
        panic!("docker required");
    };
    docs::upsert_series(
        &fx.harness.registry,
        &fx.owner_ctx,
        "s-bill",
        series(dty::DocumentKind::Bill, "BILL"),
    )
    .await
    .unwrap();
    let (_bill, _hid, item) = posted_bill_item(&fx, "live", "1000.0000").await;
    let exec = md::register_beneficiary(
        &fx.harness.registry,
        &fx.owner_ctx,
        "ben-live",
        mdty::BeneficiarySpec {
            party_id: fx.vendor_id,
            label: "main".into(),
            currency: "USD".into(),
            account_display: "****3000".into(),
            secret_ref: bank_details::reference("vault:bank/live-v1"),
            evidence_id: None,
        },
    )
    .await;
    let rb = committed_md(exec);
    let beneficiary_id: Uuid = rb["beneficiary_id"].as_str().unwrap().parse().unwrap();

    let rp = committed(
        &service::prepare(
            &fx.harness.registry,
            &fx.owner_ctx,
            "prep-l",
            PrepareSpec {
                party_id: fx.vendor_id,
                book_id: fx.book_id,
                targets: vec![target(item, "1000.0000")],
                beneficiary_id: Some(beneficiary_id),
                paid_by: None,
                paid_reference: None,
                funding_account_id: fx.bank_account_id,
                value_date: post_date(),
                connector: IntentConnector::Live,
                ttl_secs: None,
            },
        )
        .await,
    );
    let intent_id: Uuid = rp["intent_id"].as_str().unwrap().parse().unwrap();
    let approval_id: Uuid = rp["approval_id"].as_str().unwrap().parse().unwrap();
    committed(
        &service::approve(
            &fx.harness.registry,
            &fx.approver_ctx,
            "appr-l",
            ApproveSpec {
                intent_id,
                decision: "APPROVE".into(),
                reason: None,
            },
        )
        .await,
    );

    // Release parks — the intent lands RELEASE_DISABLED, the approval is
    // NOT consumed (activation may still dispatch it), no journal, no
    // payment, effect remains APPROVED and unclaimed.
    let rr = committed(
        &service::release(
            &fx.harness.registry,
            &fx.owner_ctx,
            "rel-l",
            ReleaseSpec {
                intent_id,
                book_id: fx.book_id,
                accounting_date: post_date(),
                paid_reference: None,
            },
        )
        .await,
    );
    assert_eq!(rr["lifecycle"].as_str().unwrap(), "RELEASE_DISABLED");
    assert_eq!(
        query_value(
            &fx,
            &format!(
                "SELECT lifecycle AS v FROM {} WHERE intent_id = '{intent_id}'",
                fx.tenant.table("payment_intents")
            ),
        )
        .await
        .unwrap(),
        "RELEASE_DISABLED"
    );
    assert_eq!(
        query_value(
            &fx,
            &format!(
                "SELECT state::text AS v FROM {} WHERE approval_ref = '{approval_id}'",
                fx.tenant.table("external_effects")
            ),
        )
        .await
        .unwrap(),
        "APPROVED"
    );
    assert_eq!(count_where(&fx, "payment_records", "").await, 0);
    // The park surfaces as a reviewable task.
    assert_eq!(
        count_where(
            &fx,
            "work_items",
            "WHERE item_type = 'payments.release_disabled'"
        )
        .await,
        1
    );
    // No money journal beyond the bill's issue journal.
    assert_eq!(count_where(&fx, "book_journals", "").await, 1);

    teardown(&fx).await;
}

/// A bank-detail move between approve and release invalidates the bound
/// authorization — §11.2: bill approval never releases money.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn beneficiary_move_denies_release() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("c05_ben").await else {
        panic!("docker required");
    };
    docs::upsert_series(
        &fx.harness.registry,
        &fx.owner_ctx,
        "s-bill",
        series(dty::DocumentKind::Bill, "BILL"),
    )
    .await
    .unwrap();
    let (_bill, _hid, item) = posted_bill_item(&fx, "ben", "1000.0000").await;
    let exec = md::register_beneficiary(
        &fx.harness.registry,
        &fx.owner_ctx,
        "ben-m",
        mdty::BeneficiarySpec {
            party_id: fx.vendor_id,
            label: "main".into(),
            currency: "USD".into(),
            account_display: "****3000".into(),
            secret_ref: bank_details::reference("vault:bank/m-v1"),
            evidence_id: None,
        },
    )
    .await;
    let rb = committed_md(exec);
    let beneficiary_id: Uuid = rb["beneficiary_id"].as_str().unwrap().parse().unwrap();

    let rp = committed(
        &service::prepare(
            &fx.harness.registry,
            &fx.owner_ctx,
            "prep-m",
            PrepareSpec {
                party_id: fx.vendor_id,
                book_id: fx.book_id,
                targets: vec![target(item, "1000.0000")],
                beneficiary_id: Some(beneficiary_id),
                paid_by: None,
                paid_reference: None,
                funding_account_id: fx.bank_account_id,
                value_date: post_date(),
                connector: IntentConnector::Sandbox,
                ttl_secs: None,
            },
        )
        .await,
    );
    let intent_id: Uuid = rp["intent_id"].as_str().unwrap().parse().unwrap();
    committed(
        &service::approve(
            &fx.harness.registry,
            &fx.approver_ctx,
            "appr-m",
            ApproveSpec {
                intent_id,
                decision: "APPROVE".into(),
                reason: None,
            },
        )
        .await,
    );

    // Bank detail rotates — revision 2.
    let exec = md::revise_beneficiary(
        &fx.harness.registry,
        &fx.owner_ctx,
        "ben-m2",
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

    let exec = service::release(
        &fx.harness.registry,
        &fx.owner_ctx,
        "rel-m",
        ReleaseSpec {
            intent_id,
            book_id: fx.book_id,
            accounting_date: post_date(),
            paid_reference: None,
        },
    )
    .await;
    denied(&exec, "APPROVAL_STALE");
    assert_eq!(count_where(&fx, "payment_records", "").await, 0);

    teardown(&fx).await;
}

/// An expired approval denies the release — the authorization itself went
/// stale, never the intent's material.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn expired_approval_denies_release() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("c05_exp").await else {
        panic!("docker required");
    };
    docs::upsert_series(
        &fx.harness.registry,
        &fx.owner_ctx,
        "s-bill",
        series(dty::DocumentKind::Bill, "BILL"),
    )
    .await
    .unwrap();
    let (_bill, _hid, item) = posted_bill_item(&fx, "exp", "1000.0000").await;
    let exec = md::register_beneficiary(
        &fx.harness.registry,
        &fx.owner_ctx,
        "ben-e",
        mdty::BeneficiarySpec {
            party_id: fx.vendor_id,
            label: "main".into(),
            currency: "USD".into(),
            account_display: "****3000".into(),
            secret_ref: bank_details::reference("vault:bank/e-v1"),
            evidence_id: None,
        },
    )
    .await;
    let rb = committed_md(exec);
    let beneficiary_id: Uuid = rb["beneficiary_id"].as_str().unwrap().parse().unwrap();

    let rp = committed(
        &service::prepare(
            &fx.harness.registry,
            &fx.owner_ctx,
            "prep-e",
            PrepareSpec {
                party_id: fx.vendor_id,
                book_id: fx.book_id,
                targets: vec![target(item, "1000.0000")],
                beneficiary_id: Some(beneficiary_id),
                paid_by: None,
                paid_reference: None,
                funding_account_id: fx.bank_account_id,
                value_date: post_date(),
                connector: IntentConnector::Sandbox,
                // Expired at creation — `expires_at` is a frozen column, so
                // a negative ttl is the only way to land one.
                ttl_secs: Some(-60),
            },
        )
        .await,
    );
    let intent_id: Uuid = rp["intent_id"].as_str().unwrap().parse().unwrap();

    // The bind denies the dead approval before any decision lands.
    let exec = service::approve(
        &fx.harness.registry,
        &fx.approver_ctx,
        "appr-e",
        ApproveSpec {
            intent_id,
            decision: "APPROVE".into(),
            reason: None,
        },
    )
    .await;
    denied(&exec, "APPROVAL_STALE");

    teardown(&fx).await;
}
