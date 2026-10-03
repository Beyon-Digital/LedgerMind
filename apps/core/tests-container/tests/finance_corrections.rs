//! C06 real-Postgres proofs for the settlement-corrections lane (handoff
//! §6.7 + §11.3–§11.5, §25): corrections are appended facts, never edits.
//!
//! `corrections.credit.apply` drives an issued credit note / debit note's
//! settlement residual onto open items through the SAME locked
//! `allocations::apply` path — allocation events only, no journal (the note
//! already posted at issue). `corrections.refund.apply` composes claw-back:
//! explicit allocation reversals free residual inside the same `uow`
//! transaction, then the linked money event (REFUND — or CHARGEBACK with a
//! review WorkItem — on AR, vendor REFUND money-IN on AP) consumes it.
//! `corrections.payment.reverse` reopens the exact applied balances through
//! per-target `allocations::reverse`, posts the compensating money mirror,
//! and closes the record + settlement (`REVERSED`) — a double reversal is a
//! typed denial, never a duplicated credit. `corrections.payment.correct`
//! composes reversal + re-record under one idempotency identity; every
//! moved amount lands explicit (re-apply or unapplied) so residual can
//! never strand. `corrections.credit.unwind` covers the void-integrated
//! edge: a voided note's consumed allocations reverse and the settlement
//! closes. Provider reversals claim `payment_source_events` before
//! booking, so a re-delivered webhook can never double-apply.
//!
//! `#[path]`-include of the module tree — identical bytes to the
//! post-wiring build (`super::` inside `corrections` resolves through the
//! shim's `pub use` of the C05 base, `crate::` through the shims). The
//! tenant DDL the tests apply is the same byte-identical
//! `corrections::ddl::TENANT_DDL` proposed for the tenant_template
//! migration.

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
    /// The settlements namespace the included sources see through
    /// `crate::finance::settlements::*`: the C05 subtree (included
    /// byte-identical) plus the C06 lane, exactly like the post-wiring
    /// crate after `pub mod corrections;` lands in `settlements/mod.rs`.
    pub mod settlements {
        pub use crate::settlements_base::*;
        pub mod corrections {
            pub use crate::corrections_impl::*;
        }
    }
}

/// The C05 settlements subtree — byte-identical include of the real
/// `settlements/mod.rs`; its `crate::` paths resolve through the shims
/// above (as they did for the lane's own suite).
#[allow(dead_code)]
#[path = "../../src/finance/settlements/mod.rs"]
pub mod settlements_base;

/// The C06 corrections subtree — byte-identical include of
/// `corrections/mod.rs`. All sibling references inside the lane are
/// absolute `crate::finance::settlements::*` paths, so a flat mount
/// works: `crate::finance::settlements` above re-exports this module as
/// `corrections` alongside the C05 base.
#[allow(dead_code)]
#[path = "../../src/finance/settlements/corrections/mod.rs"]
pub mod corrections_impl;

/// Test-code alias: `settlements::x` resolves through the finance shim.
use finance::settlements;

use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, Statement};
use uuid::Uuid;

use core_lib::finance::commands::uow::Execution;
use core_lib::finance::commercial::documents::service as docs;
use core_lib::finance::commercial::documents::types as dty;
use core_lib::finance::{authorization, context, identity};
use core_lib::workspaces::OWNER_SCOPES;
use finance_harness::barriers::RaceGate;
use finance_harness::fixtures::{FinanceHarness, TenantFixture};

use settlements::corrections::service;
use settlements::corrections::types::*;
use settlements::error::SettlementError;
use settlements::service as base_service;
use settlements::types as base_types;

fn skip() -> bool {
    std::env::var("SKIP_DOCKER_TESTS").is_ok()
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
// fixture — identical kernel stack to the C05 suite, plus the C06
// `corrections::ddl::TENANT_DDL` (applied after the C05 bytes it widens).
// ---------------------------------------------------------------------------

struct Fx {
    harness: FinanceHarness,
    tenant: TenantFixture,
    book_id: Uuid,
    customer_id: Uuid,
    customer_b_id: Uuid,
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
    // The C05 bytes — payment_records/payment_events exist before the
    // corrections DDL widens their CHECKs and adds settlement_corrections.
    ht.exec(settlements::ddl::TENANT_DDL)
        .await
        .expect("settlements ddl");
    // The C06 bytes-under-test — same file as the proposed migration.
    ht.exec(settlements::corrections::ddl::TENANT_DDL)
        .await
        .expect("corrections ddl");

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
    let customer_b_id = Uuid::new_v4();
    let vendor_id = Uuid::new_v4();
    for (pid, name, role) in [
        (customer_id, "Customer Corp", "CUSTOMER"),
        (customer_b_id, "Customer B Corp", "CUSTOMER"),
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
            correlation_id: Some("corr-c06".into()),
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
            correlation_id: Some("corr-c06-approver".into()),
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
        customer_b_id,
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
             VALUES ('{user}','{user}@corrections.test','!external-auth','','') \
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

/// Issue a credit note against an original invoice → returns header_id.
/// The credit settlement materializes lazily on `corrections.credit.apply`.
async fn issued_credit_note(fx: &Fx, tag: &str, original_header: Uuid, amount: &str) -> Uuid {
    let spec = dty::DraftSpec {
        kind: dty::DocumentKind::CreditNote,
        party_id: fx.customer_id,
        book_id: fx.book_id,
        series_id: None,
        currency: "USD".into(),
        payment_terms_id: Some(fx.terms_id),
        due_date: None,
        original_header_id: Some(original_header),
        independent_credit_reason: None,
        doc_discount_percent: None,
        doc_discount_amount: None,
        memo: "credit note".into(),
        source_channel: "API".into(),
        lines: vec![line("Credit", "1.00000000", amount, None)],
    };
    let (hid, v) = draft(fx, &format!("d-cn-{tag}"), spec).await;
    issue(fx, &format!("i-cn-{tag}"), hid, v).await;
    hid
}

/// Posted bill → ap open item. Returns (bill_id, header_id, open_item_id).
async fn posted_bill_item(fx: &Fx, tag: &str, amount: &str) -> (Uuid, Uuid, Uuid) {
    let spec = dty::DraftSpec {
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

/// Issue a debit note (vendor credit) against a posted bill → header_id.
async fn issued_debit_note(fx: &Fx, tag: &str, original_header: Uuid, amount: &str) -> Uuid {
    let spec = dty::DraftSpec {
        kind: dty::DocumentKind::DebitNote,
        party_id: fx.vendor_id,
        book_id: fx.book_id,
        series_id: None,
        currency: "USD".into(),
        payment_terms_id: Some(fx.terms_id),
        due_date: None,
        original_header_id: Some(original_header),
        independent_credit_reason: None,
        doc_discount_percent: None,
        doc_discount_amount: None,
        memo: "debit note".into(),
        source_channel: "API".into(),
        lines: vec![line("Vendor credit", "1.00000000", amount, None)],
    };
    let (hid, v) = draft(fx, &format!("d-dn-{tag}"), spec).await;
    issue(fx, &format!("i-dn-{tag}"), hid, v).await;
    hid
}

fn target(open_item_id: Uuid, amount: &str) -> base_types::PaymentTarget {
    base_types::PaymentTarget {
        open_item_id,
        amount: Decimal::from_str_exact(amount).unwrap(),
    }
}

fn receipt_spec(
    fx: &Fx,
    source_ref: &str,
    amount: &str,
    targets: Vec<base_types::PaymentTarget>,
) -> base_types::RecordSpec {
    receipt_spec_for(fx, source_ref, amount, fx.customer_id, targets)
}

fn receipt_spec_for(
    fx: &Fx,
    source_ref: &str,
    amount: &str,
    party: Uuid,
    targets: Vec<base_types::PaymentTarget>,
) -> base_types::RecordSpec {
    base_types::RecordSpec {
        source_ref: source_ref.into(),
        amount: Decimal::from_str_exact(amount).unwrap(),
        currency: "USD".into(),
        party_id: party,
        book_id: fx.book_id,
        funding_account_id: fx.bank_account_id,
        accounting_date: post_date(),
        channel: base_types::PaymentChannel::Api,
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
    targets: Vec<base_types::PaymentTarget>,
) -> base_types::RecordSpec {
    base_types::RecordSpec {
        source_ref: source_ref.into(),
        amount: Decimal::from_str_exact(amount).unwrap(),
        currency: "USD".into(),
        party_id: fx.vendor_id,
        book_id: fx.book_id,
        funding_account_id: fx.bank_account_id,
        accounting_date: post_date(),
        channel: base_types::PaymentChannel::Api,
        evidence_id: None,
        provider_source: None,
        beneficiary_id: None,
        targets,
    }
}

async fn record_receipt(
    fx: &Fx,
    key: &str,
    spec: base_types::RecordSpec,
) -> Result<Execution, SettlementError> {
    base_service::record_receipt(&fx.harness.registry, &fx.owner_ctx, key, spec).await
}

async fn record_payment(
    fx: &Fx,
    key: &str,
    spec: base_types::RecordSpec,
) -> Result<Execution, SettlementError> {
    base_service::record_payment(&fx.harness.registry, &fx.owner_ctx, key, spec).await
}

async fn apply_credit(
    fx: &Fx,
    key: &str,
    spec: CreditApplySpec,
) -> Result<Execution, SettlementError> {
    service::apply_credit(&fx.harness.registry, &fx.owner_ctx, key, spec).await
}

async fn refund_apply(
    fx: &Fx,
    key: &str,
    spec: RefundApplySpec,
) -> Result<Execution, SettlementError> {
    service::apply_refund(&fx.harness.registry, &fx.owner_ctx, key, spec).await
}

async fn reverse_payment(
    fx: &Fx,
    key: &str,
    spec: PaymentReverseSpec,
) -> Result<Execution, SettlementError> {
    service::reverse_payment(&fx.harness.registry, &fx.owner_ctx, key, spec).await
}

async fn correct_payment(
    fx: &Fx,
    key: &str,
    spec: PaymentCorrectSpec,
) -> Result<Execution, SettlementError> {
    service::correct_payment(&fx.harness.registry, &fx.owner_ctx, key, spec).await
}

async fn unwind_credit(
    fx: &Fx,
    key: &str,
    spec: CreditUnwindSpec,
) -> Result<Execution, SettlementError> {
    service::unwind_credit(&fx.harness.registry, &fx.owner_ctx, key, spec).await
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

async fn item_state(fx: &Fx, side: &str, open_item_id: Uuid) -> String {
    query_value(
        fx,
        &format!(
            "SELECT allocated_total::text || '|' || open_amount::text || '|' || lifecycle AS v \
             FROM {} WHERE open_item_id = '{open_item_id}'",
            fx.tenant.table(&format!("{side}_open_items"))
        ),
    )
    .await
    .expect("open item row")
}

async fn settlement_state(fx: &Fx, side: &str, settlement_id: &str) -> String {
    query_value(
        fx,
        &format!(
            "SELECT allocated_total::text || '|' || residual::text || '|' || lifecycle AS v \
             FROM {} WHERE settlement_id = '{settlement_id}'",
            fx.tenant.table(&format!("{side}_settlement_sources"))
        ),
    )
    .await
    .expect("settlement row")
}

// ===========================================================================
// Credit lifecycle — §11.3/§25: partial payment then credit preserves
// residual math; a credit's residual is a first-class balance applied
// through the same locked allocation path (no journal — it posted at issue).
// ===========================================================================

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn credit_apply_preserves_residual_math() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("c06_credit").await else {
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
    docs::upsert_series(
        &fx.harness.registry,
        &fx.owner_ctx,
        "s-cn",
        series(dty::DocumentKind::CreditNote, "CN"),
    )
    .await
    .unwrap();

    let (inv_hid, item) = issued_invoice_item(&fx, "c").await; // 120 open

    // Partial receipt 80 against the 120 invoice.
    let r = committed(
        &record_receipt(
            &fx,
            "r-80",
            receipt_spec(&fx, "rcpt-80", "80.0000", vec![target(item, "80.0000")]),
        )
        .await,
    );
    assert_eq!(r["unapplied_amount"].as_str().unwrap(), "0.0000");
    assert_eq!(item_state(&fx, "ar", item).await, "80.0000|40.0000|OPEN");

    // Credit note 30 issued against the invoice — journals post at issue.
    let cn_hid = issued_credit_note(&fx, "c", inv_hid, "30.0000").await;
    let journals_before = count_where(&fx, "book_journals", "").await;

    // Apply the credit through the corrections command — allocation
    // events only, no journal (the note posted at issue).
    let ca = committed(
        &apply_credit(
            &fx,
            "ca-1",
            CreditApplySpec {
                source: CreditSource::ArCreditNote { header_id: cn_hid },
                book_id: fx.book_id,
                targets: vec![target(item, "30.0000")],
            },
        )
        .await,
    );
    assert_eq!(ca["settlement_residual"].as_str().unwrap(), "0.0000");
    assert_eq!(ca["settlement_kind"].as_str().unwrap(), "CREDIT_NOTE");
    let settlement_id = ca["settlement_id"].as_str().unwrap().to_string();

    // Residual math preserved end to end: 120 - 80 - 30 = 10 open.
    assert_eq!(item_state(&fx, "ar", item).await, "110.0000|10.0000|OPEN");
    assert_eq!(
        settlement_state(&fx, "ar", &settlement_id).await,
        "30.0000|0.0000|EXHAUSTED"
    );
    // The apply itself posted no journal — allocation events are the fact.
    assert_eq!(
        count_where(&fx, "book_journals", "").await,
        journals_before
    );
    assert_eq!(
        count_where(
            &fx,
            "ar_allocation_events",
            &format!("WHERE settlement_id = '{settlement_id}' AND kind = 'APPLY'")
        )
        .await,
        1
    );

    // Applying more than the note's residual denies — a credit never
    // overspends.
    let exec = apply_credit(
        &fx,
        "ca-2",
        CreditApplySpec {
            source: CreditSource::ArCreditNote { header_id: cn_hid },
            book_id: fx.book_id,
            targets: vec![target(item, "1.0000")],
        },
    )
    .await;
    denied(&exec, "INSUFFICIENT_RESIDUAL");

    teardown(&fx).await;
}

/// A second credit note consumes its own residual independently — the
/// balance is first-class per settlement source.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn credit_residual_partial_applies() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("c06_cpart").await else {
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
    docs::upsert_series(
        &fx.harness.registry,
        &fx.owner_ctx,
        "s-cn",
        series(dty::DocumentKind::CreditNote, "CN"),
    )
    .await
    .unwrap();

    let (inv_hid, item) = issued_invoice_item(&fx, "p").await;
    let cn_hid = issued_credit_note(&fx, "p", inv_hid, "50.0000").await;

    // Apply 20 of the 50 credit → residual 30 remains spendable.
    let ca = committed(
        &apply_credit(
            &fx,
            "ca-p1",
            CreditApplySpec {
                source: CreditSource::ArCreditNote { header_id: cn_hid },
                book_id: fx.book_id,
                targets: vec![target(item, "20.0000")],
            },
        )
        .await,
    );
    assert_eq!(ca["settlement_residual"].as_str().unwrap(), "30.0000");
    assert_eq!(item_state(&fx, "ar", item).await, "20.0000|100.0000|OPEN");

    // Second partial apply lands on the same settlement.
    let ca2 = committed(
        &apply_credit(
            &fx,
            "ca-p2",
            CreditApplySpec {
                source: CreditSource::ArCreditNote { header_id: cn_hid },
                book_id: fx.book_id,
                targets: vec![target(item, "30.0000")],
            },
        )
        .await,
    );
    assert_eq!(ca2["settlement_residual"].as_str().unwrap(), "0.0000");
    assert_eq!(item_state(&fx, "ar", item).await, "50.0000|70.0000|OPEN");

    teardown(&fx).await;
}

// ===========================================================================
// AP mirror — debit-note (vendor credit) application.
// ===========================================================================

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn debit_note_apply_consumes_bill() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("c06_debit").await else {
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
    docs::upsert_series(
        &fx.harness.registry,
        &fx.owner_ctx,
        "s-dn",
        series(dty::DocumentKind::DebitNote, "DN"),
    )
    .await
    .unwrap();

    let (_bill, bill_hid, item) = posted_bill_item(&fx, "d", "1000.0000").await;
    let dn_hid = issued_debit_note(&fx, "d", bill_hid, "200.0000").await;

    let ca = committed(
        &apply_credit(
            &fx,
            "ca-d1",
            CreditApplySpec {
                source: CreditSource::ApDebitNote { header_id: dn_hid },
                book_id: fx.book_id,
                targets: vec![target(item, "200.0000")],
            },
        )
        .await,
    );
    assert_eq!(ca["settlement_kind"].as_str().unwrap(), "DEBIT_NOTE");
    assert_eq!(ca["settlement_residual"].as_str().unwrap(), "0.0000");
    // We owe 800 less — wait, the debit note reduces what we owe:
    // the bill item consumed 200 → open 800.
    assert_eq!(item_state(&fx, "ap", item).await, "200.0000|800.0000|OPEN");
    let settlement_id = ca["settlement_id"].as_str().unwrap().to_string();
    assert_eq!(
        settlement_state(&fx, "ap", &settlement_id).await,
        "200.0000|0.0000|EXHAUSTED"
    );

    teardown(&fx).await;
}

// ===========================================================================
// Refund with claw-back — unapplied residual first, explicit allocation
// reversals free the rest inside the same uow; the money event is
// append-only, linked to the original — never an edit, never a negative
// allocation.
// ===========================================================================

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn refund_clawback_frees_and_consumes() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("c06_rclaw").await else {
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
    let (_hid, item) = issued_invoice_item(&fx, "rc").await;

    // Receipt 150: 120 applied + 30 unapplied.
    let r = committed(
        &record_receipt(
            &fx,
            "r-rc",
            receipt_spec(&fx, "rcpt-rc", "150.0000", vec![target(item, "120.0000")]),
        )
        .await,
    );
    let payment_id: Uuid = r["payment_id"].as_str().unwrap().parse().unwrap();
    let alloc_id: Uuid = r["allocations"][0]["allocation_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();

    // Refund 100: unapplied 30 covers part; the 120 allocation claws back
    // to free the rest — all inside one command.
    let rf = committed(
        &refund_apply(
            &fx,
            "rf-1",
            RefundApplySpec {
                original_payment_id: payment_id,
                book_id: fx.book_id,
                source_ref: "rf-1".into(),
                amount: Decimal::from_str_exact("100.0000").unwrap(),
                accounting_date: post_date(),
                evidence_id: None,
                provider_source: None,
                reason: Some("goodwill refund".into()),
                chargeback: false,
                clawback_allocations: vec![alloc_id],
            },
        )
        .await,
    );
    let refund_id: Uuid = rf["payment_id"].as_str().unwrap().parse().unwrap();
    assert_eq!(rf["kind"].as_str().unwrap(), "REFUND");
    assert_eq!(rf["direction"].as_str().unwrap(), "OUT");

    // The claw-back reopened the item and restamped unapplied.
    assert_eq!(item_state(&fx, "ar", item).await, "0.0000|120.0000|OPEN");
    assert_eq!(rf["clawed_back"].as_array().unwrap().len(), 1);
    assert_eq!(
        rf["clawed_back"][0]["allocation_id"].as_str().unwrap(),
        alloc_id.to_string()
    );
    // Money trail: reclass 120 back to advance, refund 100 out of it →
    // the original's unapplied sits at 50 (30 untouched + 20 net).
    assert_eq!(
        payment_field(&fx, payment_id, "unapplied_amount").await,
        "50.0000"
    );
    assert_eq!(
        payment_field(&fx, refund_id, "linked_payment_id").await,
        payment_id.to_string()
    );
    // Journal truth: refund = DR customer advance / CR bank.
    let jr = journal_lines(&fx, rf["journal_id"].as_str().unwrap()).await;
    assert_eq!(jr, "2200:100.0000:0.0000,1000:0.0000:100.0000", "{jr}");
    // Bank netted +50 across the journey (150 in − 100 back out).
    assert_eq!(account_movement(&fx, BANK_ACCOUNT).await, "50.0000");
    // Reversal events are new facts — the APPLY event stands unedited.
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
        1
    );

    teardown(&fx).await;
}

/// A refund that fits inside unapplied needs no claw-back — the list is
/// explicit, never guessed.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn refund_within_unapplied_needs_no_clawback() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("c06_rnoc").await else {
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
    let (_hid, item) = issued_invoice_item(&fx, "rn").await;
    let r = committed(
        &record_receipt(
            &fx,
            "r-rn",
            receipt_spec(&fx, "rcpt-rn", "150.0000", vec![target(item, "120.0000")]),
        )
        .await,
    );
    let payment_id: Uuid = r["payment_id"].as_str().unwrap().parse().unwrap();

    // Refund 20 ≤ 30 unapplied — no clawback listed.
    let rf = committed(
        &refund_apply(
            &fx,
            "rf-n1",
            RefundApplySpec {
                original_payment_id: payment_id,
                book_id: fx.book_id,
                source_ref: "rf-n1".into(),
                amount: Decimal::from_str_exact("20.0000").unwrap(),
                accounting_date: post_date(),
                evidence_id: None,
                provider_source: None,
                reason: None,
                chargeback: false,
                clawback_allocations: vec![],
            },
        )
        .await,
    );
    assert_eq!(rf["clawed_back"].as_array().unwrap().len(), 0);
    assert_eq!(
        payment_field(&fx, payment_id, "unapplied_amount").await,
        "10.0000"
    );
    // The item stays settled — nothing clawed back.
    assert_eq!(item_state(&fx, "ar", item).await, "120.0000|0.0000|SETTLED");

    // Refund beyond residual + clawback cover denies — nothing moves.
    let exec = refund_apply(
        &fx,
        "rf-n2",
        RefundApplySpec {
            original_payment_id: payment_id,
            book_id: fx.book_id,
            source_ref: "rf-n2".into(),
            amount: Decimal::from_str_exact("11.0000").unwrap(),
            accounting_date: post_date(),
            evidence_id: None,
            provider_source: None,
            reason: None,
            chargeback: false,
            clawback_allocations: vec![],
        },
    )
    .await;
    denied(&exec, "INSUFFICIENT_RESIDUAL");
    assert_eq!(
        count_where(&fx, "payment_records", "WHERE kind = 'REFUND'").await,
        1
    );

    teardown(&fx).await;
}

// ===========================================================================
// AP vendor refund — money back IN from the vendor, linked money-IN event.
// ===========================================================================

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn vendor_refund_returns_money_and_reopens_bill() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("c06_vref").await else {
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
    let (_b1, _h1, item_a) = posted_bill_item(&fx, "va", "600.0000").await;
    let (_b2, _h2, item_b) = posted_bill_item(&fx, "vb", "400.0000").await;

    // Payment 1000 covering both bills.
    let r = committed(
        &record_payment(
            &fx,
            "p-v",
            payment_spec(
                &fx,
                "pay-v",
                "1000.0000",
                vec![target(item_a, "600.0000"), target(item_b, "400.0000")],
            ),
        )
        .await,
    );
    let payment_id: Uuid = r["payment_id"].as_str().unwrap().parse().unwrap();
    // The lane reports allocations in open_item order — pick bill A's
    // explicitly.
    let alloc_a: Uuid = r["allocations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["open_item_id"].as_str().unwrap() == item_a.to_string())
        .unwrap()["allocation_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();

    // Vendor returns 600 — claw back bill A's allocation inside the same
    // command; bill B stays settled.
    let rf = committed(
        &refund_apply(
            &fx,
            "rf-v1",
            RefundApplySpec {
                original_payment_id: payment_id,
                book_id: fx.book_id,
                source_ref: "vref-1".into(),
                amount: Decimal::from_str_exact("600.0000").unwrap(),
                accounting_date: post_date(),
                evidence_id: None,
                provider_source: None,
                reason: Some("vendor returned goods".into()),
                chargeback: false,
                clawback_allocations: vec![alloc_a],
            },
        )
        .await,
    );
    let refund_id: Uuid = rf["payment_id"].as_str().unwrap().parse().unwrap();
    assert_eq!(rf["kind"].as_str().unwrap(), "REFUND");
    // Money-IN on the AP side — the mirror of the customer refund.
    assert_eq!(rf["direction"].as_str().unwrap(), "IN");
    // Bill A reopens in full (whole-allocation reversal), B stays settled.
    assert_eq!(item_state(&fx, "ap", item_a).await, "0.0000|600.0000|OPEN");
    assert_eq!(item_state(&fx, "ap", item_b).await, "400.0000|0.0000|SETTLED");
    // Journal truth: DR bank / CR vendor advance — money came back.
    let jr = journal_lines(&fx, rf["journal_id"].as_str().unwrap()).await;
    assert_eq!(jr, "1000:600.0000:0.0000,1500:0.0000:600.0000", "{jr}");
    // Bank nets −400 (paid 1000, got 600 back).
    assert_eq!(account_movement(&fx, BANK_ACCOUNT).await, "-400.0000");
    assert_eq!(
        payment_field(&fx, refund_id, "linked_payment_id").await,
        payment_id.to_string()
    );
    assert_eq!(payment_field(&fx, refund_id, "direction").await, "IN");
    assert_eq!(
        payment_field(&fx, refund_id, "settlement_side").await,
        "AP"
    );

    teardown(&fx).await;
}

// ===========================================================================
// Whole-payment reversal — reopens the exact applied balances, posts the
// compensating money mirror, marks the record + settlement REVERSED.
// A bookkeeping reversal never claims bank cancellation (no provider
// dispatch, no external effect).
// ===========================================================================

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn whole_receipt_reversal_reopens_exact() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("c06_rev").await else {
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
    let (_h1, item1) = issued_invoice_item(&fx, "r1").await; // 120
    let (_h2, item2) = issued_invoice_item(&fx, "r2").await; // 120

    // Receipt 200: 120 to item1, 80 to item2.
    let r = committed(
        &record_receipt(
            &fx,
            "r-200",
            receipt_spec(
                &fx,
                "rcpt-200",
                "200.0000",
                vec![target(item1, "120.0000"), target(item2, "80.0000")],
            ),
        )
        .await,
    );
    let payment_id: Uuid = r["payment_id"].as_str().unwrap().parse().unwrap();
    assert_eq!(item_state(&fx, "ar", item1).await, "120.0000|0.0000|SETTLED");
    assert_eq!(item_state(&fx, "ar", item2).await, "80.0000|40.0000|OPEN");

    // Reverse the whole receipt — every standing allocation reopens.
    let rr = committed(
        &reverse_payment(
            &fx,
            "rev-1",
            PaymentReverseSpec {
                payment_id,
                book_id: fx.book_id,
                accounting_date: post_date(),
                reason: Some("recorded in error".into()),
                evidence_id: None,
            },
        )
        .await,
    );
    assert_eq!(rr["lifecycle"].as_str().unwrap(), "REVERSED");
    let revs = rr["reversed_allocations"].as_array().unwrap();
    assert_eq!(revs.len(), 2);
    // Exact reopen: item1 +120, item2 +80 — nothing more, nothing less.
    assert_eq!(item_state(&fx, "ar", item1).await, "0.0000|120.0000|OPEN");
    assert_eq!(item_state(&fx, "ar", item2).await, "0.0000|120.0000|OPEN");
    // Compensating money mirror: DR customer advance / CR bank for the
    // full residual — bookkeeping only, no provider was cancelled.
    let jm = journal_lines(&fx, rr["mirror_journal_id"].as_str().unwrap()).await;
    assert_eq!(jm, "2200:200.0000:0.0000,1000:0.0000:200.0000", "{jm}");
    // Money nets to zero everywhere the journey touched; AR control
    // carries the two reopened receivables (120 + 120) again.
    assert_eq!(account_movement(&fx, BANK_ACCOUNT).await, "0.0000");
    assert_eq!(account_movement(&fx, AR_CONTROL).await, "240.0000");
    assert_eq!(account_movement(&fx, CUSTOMER_ADVANCE).await, "0.0000");
    // The record is terminal: lifecycle REVERSED, unapplied stamped 0,
    // the settlement frozen with residual intact under REVERSED.
    assert_eq!(
        payment_field(&fx, payment_id, "lifecycle").await,
        "REVERSED"
    );
    assert_eq!(
        payment_field(&fx, payment_id, "unapplied_amount").await,
        "0.0000"
    );
    let settlement_id = r["settlement_id"].as_str().unwrap().to_string();
    assert_eq!(
        settlement_state(&fx, "ar", &settlement_id).await,
        "0.0000|200.0000|REVERSED"
    );
    // A REVERSED event narrates the reversal on the original.
    assert_eq!(
        count_where(
            &fx,
            "payment_events",
            &format!("WHERE payment_id = '{payment_id}' AND kind = 'REVERSED'")
        )
        .await,
        1
    );
    // A corrections registry row links the fact.
    let cid = rr["correction_id"].as_str().unwrap();
    assert_eq!(
        query_value(
            &fx,
            &format!(
                "SELECT kind || '|' || amount_moved::text AS v FROM {} WHERE correction_id = '{cid}'",
                fx.tenant.table("settlement_corrections")
            ),
        )
        .await
        .unwrap(),
        "REVERSAL|200.0000"
    );
    // No provider cancellation was ever claimed — no external effect.
    assert_eq!(count_where(&fx, "external_effects", "").await, 0);

    // Double reversal cannot duplicate credit — typed denial, the items
    // stay exactly as reopened (no second set of REVERSAL events).
    let exec = reverse_payment(
        &fx,
        "rev-2",
        PaymentReverseSpec {
            payment_id,
            book_id: fx.book_id,
            accounting_date: post_date(),
            reason: None,
            evidence_id: None,
        },
    )
    .await;
    denied(&exec, "FORBIDDEN");
    assert_eq!(
        count_where(
            &fx,
            "ar_allocation_events",
            "WHERE kind = 'REVERSAL'"
        )
        .await,
        2
    );
    assert_eq!(
        count_where(&fx, "payment_records", "WHERE kind = 'RECEIPT'").await,
        1
    );

    teardown(&fx).await;
}

/// Reversal over a partially-unapplied receipt: the mirror moves only the
/// residual, applied money returns to advance first.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn reversal_with_unapplied_residual_mirrors_whole() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("c06_ru").await else {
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
    let (_h, item) = issued_invoice_item(&fx, "ru").await;

    // Receipt 150: 120 applied + 30 unapplied.
    let r = committed(
        &record_receipt(
            &fx,
            "r-ru",
            receipt_spec(&fx, "rcpt-ru", "150.0000", vec![target(item, "120.0000")]),
        )
        .await,
    );
    let payment_id: Uuid = r["payment_id"].as_str().unwrap().parse().unwrap();

    let rr = committed(
        &reverse_payment(
            &fx,
            "rev-ru",
            PaymentReverseSpec {
                payment_id,
                book_id: fx.book_id,
                accounting_date: post_date(),
                reason: None,
                evidence_id: None,
            },
        )
        .await,
    );
    // Mirror moves the whole 150 (120 freed + 30 already unapplied).
    assert_eq!(rr["residual_returned"].as_str().unwrap(), "150.0000");
    let jm = journal_lines(&fx, rr["mirror_journal_id"].as_str().unwrap()).await;
    assert_eq!(jm, "2200:150.0000:0.0000,1000:0.0000:150.0000", "{jm}");
    assert_eq!(item_state(&fx, "ar", item).await, "0.0000|120.0000|OPEN");
    assert_eq!(account_movement(&fx, BANK_ACCOUNT).await, "0.0000");

    // After reversal the re-opened item takes a fresh, corrected receipt —
    // new facts only.
    let r2 = committed(
        &record_receipt(
            &fx,
            "r-ru2",
            receipt_spec(&fx, "rcpt-ru2", "120.0000", vec![target(item, "120.0000")]),
        )
        .await,
    );
    assert_eq!(r2["unapplied_amount"].as_str().unwrap(), "0.0000");
    assert_eq!(item_state(&fx, "ar", item).await, "120.0000|0.0000|SETTLED");
    assert_eq!(account_movement(&fx, BANK_ACCOUNT).await, "120.0000");

    teardown(&fx).await;
}

// ===========================================================================
// Settlement correction — reversal + re-record under one idempotency
// identity; every moved amount lands explicit.
// ===========================================================================

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn correction_wrong_amount_no_stranded_residual() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("c06_corr").await else {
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
    let (_h, item) = issued_invoice_item(&fx, "w").await;

    // Receipt recorded for the WRONG amount: 100 instead of 120.
    let r = committed(
        &record_receipt(
            &fx,
            "r-w",
            receipt_spec(&fx, "rcpt-w", "100.0000", vec![target(item, "100.0000")]),
        )
        .await,
    );
    let payment_id: Uuid = r["payment_id"].as_str().unwrap().parse().unwrap();
    assert_eq!(item_state(&fx, "ar", item).await, "100.0000|20.0000|OPEN");

    // Correct it: reverse the 100 event + record 120, applied in full.
    let rc = committed(
        &correct_payment(
            &fx,
            "cor-1",
            PaymentCorrectSpec {
                original_payment_id: payment_id,
                book_id: fx.book_id,
                accounting_date: post_date(),
                reason: "wrong amount keyed".into(),
                evidence_id: None,
                corrected_source_ref: "rcpt-w-fixed".into(),
                corrected_amount: Decimal::from_str_exact("120.0000").unwrap(),
                corrected_party_id: fx.customer_id,
                corrected_funding_account_id: fx.bank_account_id,
                corrected_channel: base_types::PaymentChannel::Api,
                corrected_targets: vec![target(item, "120.0000")],
                corrected_beneficiary_id: None,
            },
        )
        .await,
    );
    // The original is terminal REVERSED + CORRECTED-linked.
    assert_eq!(
        payment_field(&fx, payment_id, "lifecycle").await,
        "REVERSED"
    );
    let corrected_id: Uuid = rc["corrected_payment_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    // Item is settled by the corrected record — no stranded residual.
    assert_eq!(item_state(&fx, "ar", item).await, "120.0000|0.0000|SETTLED");
    assert_eq!(
        payment_field(&fx, corrected_id, "unapplied_amount").await,
        "0.0000"
    );
    // Bank truth: 100 out then 120 in — net reflects the correction.
    assert_eq!(account_movement(&fx, BANK_ACCOUNT).await, "120.0000");
    // The corrections registry carries the link + moved amount.
    let cid = rc["correction_id"].as_str().unwrap();
    assert_eq!(
        query_value(
            &fx,
            &format!(
                "SELECT kind || '|' || corrected_payment_id::text AS v FROM {} WHERE correction_id = '{cid}'",
                fx.tenant.table("settlement_corrections")
            ),
        )
        .await
        .unwrap(),
        format!("CORRECTION|{corrected_id}")
    );
    // Events: REVERSED + CORRECTED narrate the two facts on the original.
    assert_eq!(
        count_where(
            &fx,
            "payment_events",
            &format!("WHERE payment_id = '{payment_id}' AND kind = 'CORRECTED'")
        )
        .await,
        1
    );

    // A second correction under a different key denies — the original is
    // already terminal.
    let exec = correct_payment(
        &fx,
        "cor-2",
        PaymentCorrectSpec {
            original_payment_id: payment_id,
            book_id: fx.book_id,
            accounting_date: post_date(),
            reason: "again".into(),
            evidence_id: None,
            corrected_source_ref: "rcpt-w-fixed2".into(),
            corrected_amount: Decimal::from_str_exact("120.0000").unwrap(),
            corrected_party_id: fx.customer_id,
            corrected_funding_account_id: fx.bank_account_id,
            corrected_channel: base_types::PaymentChannel::Api,
            corrected_targets: vec![target(item, "120.0000")],
            corrected_beneficiary_id: None,
        },
    )
    .await;
    denied(&exec, "FORBIDDEN");
    // Only the one corrected record exists.
    assert_eq!(
        count_where(
            &fx,
            "payment_records",
            "WHERE kind = 'RECEIPT' AND source_ref = 'rcpt-w-fixed'", 
        )
        .await,
        1
    );

    teardown(&fx).await;
}

/// Wrong-party correction moves the money to the right customer —
/// the moved amount lands explicit (re-applied on the new party's item).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn correction_wrong_party_moves_money() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("c06_cpty").await else {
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
    let (_h1, item_a) = issued_invoice_item(&fx, "pa").await;
    let (_h2, item_b) = issued_invoice_item_for(&fx, "pb", fx.customer_b_id).await;

    // Receipt booked against customer A's invoice — the money was
    // actually customer B's.
    let r = committed(
        &record_receipt(
            &fx,
            "r-pty",
            receipt_spec(&fx, "rcpt-pty", "120.0000", vec![target(item_a, "120.0000")]),
        )
        .await,
    );
    let payment_id: Uuid = r["payment_id"].as_str().unwrap().parse().unwrap();
    assert_eq!(item_state(&fx, "ar", item_a).await, "120.0000|0.0000|SETTLED");

    let rc = committed(
        &correct_payment(
            &fx,
            "cor-pty",
            PaymentCorrectSpec {
                original_payment_id: payment_id,
                book_id: fx.book_id,
                accounting_date: post_date(),
                reason: "wrong customer".into(),
                evidence_id: None,
                corrected_source_ref: "rcpt-pty-fixed".into(),
                corrected_amount: Decimal::from_str_exact("120.0000").unwrap(),
                corrected_party_id: fx.customer_b_id,
                corrected_funding_account_id: fx.bank_account_id,
                corrected_channel: base_types::PaymentChannel::Api,
                corrected_targets: vec![target(item_b, "120.0000")],
                corrected_beneficiary_id: None,
            },
        )
        .await,
    );
    assert!(rc["corrected_payment_id"].as_str().is_some());
    // A's item reopens in full; B's settles.
    assert_eq!(item_state(&fx, "ar", item_a).await, "0.0000|120.0000|OPEN");
    assert_eq!(item_state(&fx, "ar", item_b).await, "120.0000|0.0000|SETTLED");

    teardown(&fx).await;
}

/// Replay is byte-stable: the same idempotency key re-reads the recorded
/// outcome verbatim — never re-executes.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn correction_replay_is_byte_stable() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("c06_repl").await else {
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
    let (_h, item) = issued_invoice_item(&fx, "rp").await;
    let r = committed(
        &record_receipt(
            &fx,
            "r-rp",
            receipt_spec(&fx, "rcpt-rp", "120.0000", vec![target(item, "120.0000")]),
        )
        .await,
    );
    let payment_id: Uuid = r["payment_id"].as_str().unwrap().parse().unwrap();

    let spec = |n: u8| PaymentCorrectSpec {
        original_payment_id: payment_id,
        book_id: fx.book_id,
        accounting_date: post_date(),
        reason: "replay".into(),
        evidence_id: None,
        corrected_source_ref: format!("rcpt-rp-fixed-{n}"),
        corrected_amount: Decimal::from_str_exact("120.0000").unwrap(),
        corrected_party_id: fx.customer_id,
        corrected_funding_account_id: fx.bank_account_id,
        corrected_channel: base_types::PaymentChannel::Api,
        corrected_targets: vec![target(item, "120.0000")],
        corrected_beneficiary_id: None,
    };
    let c1 = committed(&correct_payment(&fx, "cor-rp", spec(0)).await);
    let c2 = committed(&correct_payment(&fx, "cor-rp", spec(0)).await);
    assert_eq!(c1, c2, "replay must return the recorded outcome verbatim");
    // Exactly one corrected record + one journal pair — replay wrote nothing.
    assert_eq!(
        count_where(&fx, "payment_records", "WHERE kind = 'RECEIPT'").await,
        2
    );
    assert_eq!(
        count_where(&fx, "settlement_corrections", "").await,
        1
    );

    teardown(&fx).await;
}

// ===========================================================================
// Concurrency — corrections on the same settlement linearize under the
// §11.3 lock contract; exactly one wins.
// ===========================================================================

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn concurrent_corrections_linearize() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("c06_race").await else {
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
    let (_h, item) = issued_invoice_item(&fx, "rx").await;
    let r = committed(
        &record_receipt(
            &fx,
            "r-rx",
            receipt_spec(&fx, "rcpt-rx", "120.0000", vec![target(item, "120.0000")]),
        )
        .await,
    );
    let payment_id: Uuid = r["payment_id"].as_str().unwrap().parse().unwrap();

    const N: usize = 3;
    let gate = Arc::new(RaceGate::new(N));
    let mut handles = Vec::new();
    for i in 0..N {
        let reg = fx.harness.registry.clone();
        let ctx = fx.owner_ctx.clone();
        let g = gate.clone();
        let book_id = fx.book_id;
        let customer = fx.customer_id;
        let bank = fx.bank_account_id;
        handles.push(tokio::spawn(async move {
            g.wait().await;
            service::correct_payment(
                &reg,
                &ctx,
                &format!("race-cor-{i}"),
                PaymentCorrectSpec {
                    original_payment_id: payment_id,
                    book_id,
                    accounting_date: post_date(),
                    reason: format!("race {i}"),
                    evidence_id: None,
                    corrected_source_ref: format!("rcpt-rx-fixed-{i}"),
                    corrected_amount: Decimal::from_str_exact("120.0000").unwrap(),
                    corrected_party_id: customer,
                    corrected_funding_account_id: bank,
                    corrected_channel: base_types::PaymentChannel::Api,
                    corrected_targets: vec![base_types::PaymentTarget {
                        open_item_id: item,
                        amount: Decimal::from_str_exact("120.0000").unwrap(),
                    }],
                    corrected_beneficiary_id: None,
                },
            )
            .await
        }));
    }
    let mut ok = 0usize;
    let mut lost = 0usize;
    for h in handles {
        match h.await.unwrap() {
            Ok(Execution::Committed { receipt, .. }) | Ok(Execution::Replay { receipt, .. }) => {
                match receipt.state.as_str() {
                    "SUCCEEDED" => ok += 1,
                    "DENIED" => {
                        // The loser's original is already REVERSED.
                        assert_eq!(receipt.error_code.as_deref(), Some("FORBIDDEN"));
                        lost += 1;
                    }
                    s => panic!("unexpected receipt state {s}"),
                }
            }
            Err(e) => {
                assert!(
                    matches!(e.code(), "FORBIDDEN" | "RETRYABLE_CONFLICT"),
                    "unexpected error {e:?}"
                );
                lost += 1;
            }
        }
    }
    // Exactly one correction lands — the record can only be reversed once.
    assert_eq!(ok, 1, "one correction wins");
    assert_eq!(lost, N - 1);
    // The item is settled exactly once — no double credit back into AR.
    assert_eq!(item_state(&fx, "ar", item).await, "120.0000|0.0000|SETTLED");
    assert_eq!(
        count_where(
            &fx,
            "ar_allocation_events",
            &format!("WHERE open_item_id = '{item}' AND kind = 'APPLY'")
        )
        .await,
        2 // original apply + winning corrected apply
    );
    assert_eq!(
        count_where(&fx, "payment_records", "WHERE kind = 'RECEIPT'").await,
        2 // original + winning correction
    );
    assert_eq!(
        count_where(&fx, "settlement_corrections", "").await,
        1
    );

    teardown(&fx).await;
}

// ===========================================================================
// Provider reversal — chargeback-style, booked through the dedupe
// identity so a re-delivered webhook can never double-apply.
// ===========================================================================

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn provider_chargeback_dedupes_under_redelivery() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("c06_pcb").await else {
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
    let (_h, item) = issued_invoice_item(&fx, "cb").await;

    let mut spec = receipt_spec(&fx, "rcpt-cb", "120.0000", vec![target(item, "120.0000")]);
    spec.provider_source = Some(base_types::ProviderSource {
        provider: "psp-sandbox".into(),
        source_event_id: "evt-5001".into(),
    });
    let r = committed(&record_receipt(&fx, "r-cb", spec).await);
    let payment_id: Uuid = r["payment_id"].as_str().unwrap().parse().unwrap();
    let alloc_id: Uuid = r["allocations"][0]["allocation_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();

    // The provider's reversal event arrives: claw back the applied
    // allocation + book the chargeback money-out — claimed on the
    // provider event identity BEFORE any write.
    let spec = RefundApplySpec {
        original_payment_id: payment_id,
        book_id: fx.book_id,
        source_ref: "cb-evt-5001".into(),
        amount: Decimal::from_str_exact("120.0000").unwrap(),
        accounting_date: post_date(),
        evidence_id: None,
        provider_source: Some(base_types::ProviderSource {
            provider: "psp-sandbox".into(),
            source_event_id: "evt-5001-reversal".into(),
        }),
        reason: Some("provider chargeback".into()),
        chargeback: true,
        clawback_allocations: vec![alloc_id],
    };
    let cb = committed(&refund_apply(&fx, "cb-1", spec.clone()).await);
    let cb_id: Uuid = cb["payment_id"].as_str().unwrap().parse().unwrap();
    assert_eq!(cb["kind"].as_str().unwrap(), "CHARGEBACK");
    assert!(cb["work_item_id"].as_str().is_some());
    assert_eq!(item_state(&fx, "ar", item).await, "0.0000|120.0000|OPEN");
    assert_eq!(
        payment_field(&fx, payment_id, "unapplied_amount").await,
        "0.0000"
    );
    let _ = cb_id;

    // Webhook redelivery under a NEW request key — dedupe replays the
    // same chargeback, never books a second money event.
    let cb2 = committed(&refund_apply(&fx, "cb-1-RETRY", spec).await);
    assert!(cb2["deduplicated"].as_bool().unwrap());
    assert_eq!(cb2["payment_id"], cb["payment_id"]);
    assert_eq!(
        count_where(
            &fx,
            "payment_records",
            "WHERE kind = 'CHARGEBACK'"
        )
        .await,
        1
    );
    assert_eq!(
        count_where(
            &fx,
            "ar_allocation_events",
            &format!("WHERE open_item_id = '{item}' AND kind = 'REVERSAL'")
        )
        .await,
        1
    );

    // Same reversal event id with DIFFERENT material — a real conflict.
    let conflict = RefundApplySpec {
        original_payment_id: payment_id,
        book_id: fx.book_id,
        source_ref: "cb-evt-5001-alt".into(),
        amount: Decimal::from_str_exact("60.0000").unwrap(),
        accounting_date: post_date(),
        evidence_id: None,
        provider_source: Some(base_types::ProviderSource {
            provider: "psp-sandbox".into(),
            source_event_id: "evt-5001-reversal".into(),
        }),
        reason: None,
        chargeback: true,
        clawback_allocations: vec![],
    };
    let exec = refund_apply(&fx, "cb-3", conflict).await;
    denied(&exec, "IDEMPOTENCY_CONFLICT");

    teardown(&fx).await;
}

// ===========================================================================
// Void-integrated unwind — a voided credit note's consumed allocations
// reverse and the settlement closes REVERSED (the logged C03 gap).
// ===========================================================================

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn credit_note_void_unwind_reopens_items() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("c06_unw").await else {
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
    docs::upsert_series(
        &fx.harness.registry,
        &fx.owner_ctx,
        "s-cn",
        series(dty::DocumentKind::CreditNote, "CN"),
    )
    .await
    .unwrap();
    let (inv_hid, item) = issued_invoice_item(&fx, "u").await;

    // Credit 40 applied — the item drops to 80 open.
    let cn_hid = issued_credit_note(&fx, "u", inv_hid, "40.0000").await;
    committed(
        &apply_credit(
            &fx,
            "ca-u",
            CreditApplySpec {
                source: CreditSource::ArCreditNote { header_id: cn_hid },
                book_id: fx.book_id,
                targets: vec![target(item, "40.0000")],
            },
        )
        .await,
    );
    assert_eq!(item_state(&fx, "ar", item).await, "40.0000|80.0000|OPEN");

    // Unwind while the note is still ISSUED denies — the note must void
    // first (void-integration, not a free-standing cancel).
    let exec = unwind_credit(
        &fx,
        "uw-early",
        CreditUnwindSpec {
            source: CreditSource::ArCreditNote { header_id: cn_hid },
            book_id: fx.book_id,
            accounting_date: post_date(),
            reason: None,
        },
    )
    .await;
    denied(&exec, "FORBIDDEN");

    // Void the credit note → the unwind command reverses its consumed
    // allocations and closes the settlement.
    let hv: i64 = query_value(
        &fx,
        &format!(
            "SELECT row_version::text AS v FROM {} WHERE header_id = '{cn_hid}'",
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
        "v-cn",
        dty::VoidSpec {
            header_id: cn_hid,
            expected_version: hv,
            book_id: Some(fx.book_id),
            accounting_date: post_date(),
            reason: "issued in error".into(),
            approval_id: None,
        },
    )
    .await;
    committed_doc(exec);

    let uw = committed(
        &unwind_credit(
            &fx,
            "uw-1",
            CreditUnwindSpec {
                source: CreditSource::ArCreditNote { header_id: cn_hid },
                book_id: fx.book_id,
                accounting_date: post_date(),
                reason: Some("note voided".into()),
            },
        )
        .await,
    );
    assert!(uw["unwound"].as_bool().unwrap());
    // The item reopens the credited amount — the void journal already
    // carried the accounting mirror; allocation events are the fact.
    assert_eq!(item_state(&fx, "ar", item).await, "0.0000|120.0000|OPEN");
    let settlement_id = uw["settlement_id"].as_str().unwrap().to_string();
    assert_eq!(
        settlement_state(&fx, "ar", &settlement_id).await,
        "0.0000|40.0000|REVERSED"
    );
    // The unwind is append-only: REVERSAL events, never edits.
    assert_eq!(
        count_where(
            &fx,
            "ar_allocation_events",
            "WHERE kind = 'REVERSAL'"
        )
        .await,
        1
    );

    teardown(&fx).await;
}
