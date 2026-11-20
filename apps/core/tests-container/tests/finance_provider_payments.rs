//! K04 — Sandbox PSP settlement/payment connector contracts: the provider
//! boundary for Finance OS (`finance::integrations::payments`), proven
//! end-to-end against a real tenant database.
//!
//! The K04 module declares the connector contract (§7.4): each connector
//! declares supported operations, sandbox/live modes, credentials, auth
//! method, webhook signature verifier, dedupe strategy, pagination,
//! rate-limit behavior, idempotency semantics, and replay limits. The
//! scripted sandbox connector below is the deterministic fake — no real
//! network, no real money, no credentials — and it drives the whole
//! pipeline:
//!
//!   intent (C05 prepare/approve) → `psp.dispatch.submit` → provider
//!   ACCEPTED → `payment.submitted` webhook → SUBMITTED →
//!   `payment.settled` webhook → SETTLED + the real payment booked through
//!   C05's `payments::record` (provider-source dedupe) → settlement feed
//!   pull → staged provider lines → land as K01 `bank_statement_lines`
//!   (same dedupe discipline) → K02/K03 recon consumes them.
//!
//! Acceptance (handoff §25 / FIN-011):
//!   - replayed / out-of-order webhooks never duplicate accounting;
//!   - unregistered or unverifiable events park as WorkItems and never
//!     book money;
//!   - ACCEPTED → SUBMITTED → SETTLED are distinct states with typed
//!     transitions — plus FAILED / REFUNDED / CHARGEBACK edges;
//!   - an ambiguous dispatch parks OUTCOME_UNKNOWN and reconciles exactly
//!     once by provider query or operator attestation — never blindly
//!     re-submits;
//!   - live dispatch is denied absent an activation approval.
//!
//! The module-under-test is `#[path]`-included as `payments_base`; the
//! `finance::integrations::payments` crate-path used inside its files is
//! satisfied by the shim below (`pub mod integrations { pub mod payments
//! { pub use crate::payments_base::*; } }`).

mod common;
mod finance_harness;

use std::sync::Arc;

// ---- crate-path shims for the #[path]-included module ---------------------
#[allow(unused_imports)]
mod db {
    pub use core_lib::db::*;
}
#[allow(unused_imports)]
mod errors {
    pub use core_lib::errors::*;
}
#[allow(unused_imports)]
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
    pub mod workflow {
        pub use core_lib::finance::workflow::*;
    }
    pub mod evidence {
        pub use core_lib::finance::evidence::*;
    }
    pub mod jobs {
        pub use core_lib::finance::jobs::*;
    }
    pub mod banking {
        pub use core_lib::finance::banking::*;
    }
    pub mod settlements {
        pub use core_lib::finance::settlements::*;
    }
    pub mod commercial {
        pub mod master_data {
            pub use core_lib::finance::commercial::master_data::*;
        }
        pub mod documents {
            pub use core_lib::finance::commercial::documents::*;
        }
    }
    pub mod integrations {
        pub mod payments {
            pub use crate::payments_base::*;
        }
    }
}

#[allow(dead_code)]
#[path = "../../src/finance/integrations/payments/mod.rs"]
pub mod payments_base;

/// K01's tenant DDL — `banking::ddl` is private in core_lib, so the test
/// crate includes the module file directly (same technique as
/// finance_bank_import.rs / finance_reconciliation.rs).
#[allow(dead_code)]
#[path = "../../src/finance/banking/ddl.rs"]
pub mod banking_ddl;

use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, Statement};
use uuid::Uuid;

use core_lib::finance::banking::service as bank;
use core_lib::finance::banking::types as bty;
use core_lib::finance::commands::uow::Execution;
use core_lib::finance::commercial::documents::service as docs;
use core_lib::finance::commercial::documents::types as dty;
use core_lib::finance::commercial::master_data::service as md;
use core_lib::finance::commercial::master_data::types as mdty;
use core_lib::finance::settlements::service as settlements;
use core_lib::finance::settlements::types as sty;
use core_lib::finance::{authorization, context, identity};
use core_lib::workspaces::OWNER_SCOPES;
use finance_harness::fixtures::{FinanceHarness, TenantFixture};

use payments_base::connector::{
    sandbox_webhook, EntryDirection, ProviderPaymentStatus, ProviderStatus,
    ScriptedSandboxConnector, SettlementEntry, SettlementEntryKind, SettlementReport,
    SubmitOutcome,
};
use payments_base::error::ProviderError;
use payments_base::service as psp;
use payments_base::types::*;

fn skip() -> bool {
    common::docker_tests_disabled()
}

const POST_DATE: &str = "2026-06-15";
const BILL_DATE: &str = "2026-06-01";
const AR_CONTROL: &str = "1200";
const AP_CONTROL: &str = "2100";
const REVENUE: &str = "4000";
const EXPENSE: &str = "5000";
const TAX_PAYABLE: &str = "2300";
const TAX_RECEIVABLE: &str = "1400";
const CUSTOMER_ADVANCE: &str = "2200";
const VENDOR_ADVANCE: &str = "1500";
const WIN_START: &str = "2026-06-01";
const WIN_END: &str = "2026-06-30";

const PROVIDER: &str = "sandbox-psp";
const CONN_KEY: &str = "main";
const WEBHOOK_SECRET: &str = "whsec-test-only";

// ---------------------------------------------------------------------------
// fixture — the C05 kernel stack + K01 banking + the K04 DDL under test; a
// CUSTOMER party, a VENDOR party, a distinct approver principal (SoD
// `requester_neq_approver`), and a K01 bank account the settlement feed
// lands on.
// ---------------------------------------------------------------------------

struct Fx {
    harness: FinanceHarness,
    tenant: TenantFixture,
    book_id: Uuid,
    vendor_id: Uuid,
    terms_id: Uuid,
    bank_gl_id: Uuid,
    feed_bank_account_id: Uuid,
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
    ht.exec(core_lib::finance::settlements::ddl::TENANT_DDL)
        .await
        .expect("settlements ddl");
    ht.exec(banking_ddl::TENANT_DDL).await.expect("banking ddl");
    // The K03 recon surface the settlement feed must be visible to.
    ht.exec(core_lib::finance::reconciliation::service::ddl::TENANT_DDL)
        .await
        .expect("reconciliation ddl");
    // The K04 bytes-under-test — same file as the proposed migration.
    ht.exec(payments_base::ddl::TENANT_DDL)
        .await
        .expect("payments connector ddl");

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
         ('5000','Expense','EXPENSE',0,true), \
         ('9990','Suspense','ASSET',0,true)",
    )
    .await
    .expect("chart seed");

    ht.exec(
        "INSERT INTO tax_codes (code, name, jurisdiction, inclusive, components, is_active) \
         VALUES \
         ('TEST_PROFILE','Test profile 20','US',false,'[{\"name\":\"TP\",\"rate\":\"20\",\"account_number\":\"2300\"}]',true)",
    )
    .await
    .expect("tax codes seed");

    let cmd = Uuid::new_v4();
    let customer_id = Uuid::new_v4();
    let vendor_id = Uuid::new_v4();
    for (pid, name, role) in [
        (customer_id, "Customer Corp", "CUSTOMER"),
        (vendor_id, "Vendor LLC", "VENDOR"),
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

    let bank_gl_id: Uuid = ht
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
            correlation_id: Some("corr-k04".into()),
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
            correlation_id: Some("corr-k04-approver".into()),
            causation_id: None,
        },
    )
    .await
    .expect("approver ctx");

    // The settlement feed's landing account — a real K01 bank account whose
    // ledger pin is the operating-bank GL. MANUAL connector: lines arrive
    // through the K04 feed path, not the account's declared connector.
    let exec = bank::open_bank_account(
        &harness.registry,
        &owner_ctx,
        "feed-acct",
        bty::BankAccountSpec {
            account_key: "settlement-feed".into(),
            display_name: "PSP settlement feed".into(),
            institution: Some("Sandbox PSP".into()),
            currency: "USD".into(),
            external_ref_masked: "****psp".into(),
            connector: bty::Connector::Manual,
            posting_role: bty::PostingRole::Ledger,
            ledger_account_id: Some(bank_gl_id),
            clearing_account_id: None,
            party_id: None,
        },
    )
    .await;
    let bank_r = committed_bank(&exec);
    let feed_bank_account_id: Uuid = bank_r["bank_account_id"].as_str().unwrap().parse().unwrap();

    docs::upsert_series(
        &harness.registry,
        &owner_ctx,
        "s-bill",
        dty::SeriesUpsertSpec {
            kind: dty::DocumentKind::Bill,
            code: "BILL".into(),
            label: "BILL series".into(),
            prefix: "BILL-2026-".into(),
            fiscal_profile: dty::FiscalProfile::Strict,
            numbering_scope: dty::NumberingScope::Continuous,
            next_number_start: 1,
            requires_approval: false,
            is_active: true,
        },
    )
    .await
    .expect("bill series");

    let _ = customer_id;
    Some(Fx {
        harness,
        tenant,
        book_id: book.id,
        vendor_id,
        terms_id,
        bank_gl_id,
        feed_bank_account_id,
        owner_ctx,
        approver_ctx,
    })
}

async fn catalog_insert_user(h: &FinanceHarness, user: Uuid) {
    h.registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.users (id,email,password_hash,first_name,last_name) \
             VALUES ('{user}','{user}@psp.test','!external-auth','','') \
             ON CONFLICT (id) DO NOTHING"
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

async fn catalog_assign(h: &FinanceHarness, user: Uuid, tenant_id: Uuid, role: &str, scopes: &str) {
    h.registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.tenant_assignments \
             (user_id,tenant_id,assigned_role,granted_scopes) \
             VALUES ('{user}','{tenant_id}','{role}',{scopes})"
        ))
        .await
        .unwrap();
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
// helpers
// ---------------------------------------------------------------------------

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

fn committed_psp(exec: &Result<Execution, ProviderError>) -> serde_json::Value {
    let exec = exec.as_ref().expect("execution");
    let receipt = match exec {
        Execution::Committed { receipt, .. } | Execution::Replay { receipt, .. } => receipt,
    };
    assert_eq!(receipt.state.as_str(), "SUCCEEDED", "{receipt:?}");
    receipt.result.clone().expect("result json")
}

fn denied_psp(exec: &Result<Execution, ProviderError>, code: &str) -> String {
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

fn committed_st(
    exec: &Result<Execution, core_lib::finance::settlements::SettlementError>,
) -> serde_json::Value {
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

fn committed_bank(
    exec: &Result<Execution, core_lib::finance::banking::BankingError>,
) -> serde_json::Value {
    let exec = exec.as_ref().expect("execution");
    let receipt = match exec {
        Execution::Committed { receipt, .. } | Execution::Replay { receipt, .. } => receipt,
    };
    assert_eq!(receipt.state.as_str(), "SUCCEEDED", "{receipt:?}");
    receipt.result.clone().expect("result json")
}

fn post_date() -> context::AccountingDate {
    context::AccountingDate::parse(POST_DATE).unwrap()
}

fn adate(s: &str) -> context::AccountingDate {
    context::AccountingDate::parse(s).unwrap()
}

fn target(open_item_id: Uuid, amount: &str) -> sty::PaymentTarget {
    sty::PaymentTarget {
        open_item_id,
        amount: Decimal::from_str_exact(amount).unwrap(),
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

/// Register the vendor beneficiary and run a SANDBOX intent through
/// prepare+approve. Returns (intent_id, approval_id).
async fn approved_intent(fx: &Fx, tag: &str, amount: &str) -> (Uuid, Uuid) {
    let exec = md::register_beneficiary(
        &fx.harness.registry,
        &fx.owner_ctx,
        &format!("ben-{tag}"),
        mdty::BeneficiarySpec {
            party_id: fx.vendor_id,
            label: "main".into(),
            currency: "USD".into(),
            account_display: "****3000".into(),
            secret_ref: format!("vault:bank/{tag}-v1"),
            evidence_id: None,
        },
    )
    .await;
    let rb = committed_md(exec);
    let beneficiary_id: Uuid = rb["beneficiary_id"].as_str().unwrap().parse().unwrap();
    let (_bill, _hid, item) = posted_bill_item(fx, tag, amount).await;

    let rp = committed_st(
        &settlements::prepare(
            &fx.harness.registry,
            &fx.owner_ctx,
            &format!("prep-{tag}"),
            sty::PrepareSpec {
                party_id: fx.vendor_id,
                book_id: fx.book_id,
                targets: vec![target(item, amount)],
                beneficiary_id,
                funding_account_id: fx.bank_gl_id,
                value_date: post_date(),
                connector: sty::IntentConnector::Sandbox,
                ttl_secs: None,
            },
        )
        .await,
    );
    let intent_id: Uuid = rp["intent_id"].as_str().unwrap().parse().unwrap();
    let approval_id: Uuid = rp["approval_id"].as_str().unwrap().parse().unwrap();
    let ra = committed_st(
        &settlements::approve(
            &fx.harness.registry,
            &fx.approver_ctx,
            &format!("appr-{tag}"),
            sty::ApproveSpec {
                intent_id,
                decision: "APPROVE".into(),
                reason: Some("scheduled".into()),
            },
        )
        .await,
    );
    assert_eq!(ra["lifecycle"].as_str().unwrap(), "APPROVED");
    (intent_id, approval_id)
}

/// Open a SANDBOX provider connection. Returns (connection_id, result json).
async fn open_sandbox_connection(fx: &Fx, key: &str) -> Uuid {
    let r = committed_psp(
        &psp::open_connection(
            &fx.harness.registry,
            &fx.owner_ctx,
            key,
            OpenConnectionSpec {
                provider: PROVIDER.into(),
                connection_key: CONN_KEY.into(),
                mode: ConnectionMode::Sandbox,
                webhook_secret: WEBHOOK_SECRET.into(),
                bank_account_id: fx.feed_bank_account_id,
            },
        )
        .await,
    );
    assert_eq!(r["mode"].as_str().unwrap(), "SANDBOX");
    assert_eq!(r["status"].as_str().unwrap(), "ACTIVE");
    r["connection_id"].as_str().unwrap().parse().unwrap()
}

fn webhook_spec(connection_key: &str, wh: &payments_base::connector::SignedWebhook) -> WebhookSpec {
    WebhookSpec {
        provider: PROVIDER.into(),
        connection_key: connection_key.into(),
        external_event_id: wh.external_event_id.clone(),
        timestamp: wh.timestamp,
        raw: wh.raw.clone(),
        signature: wh.signature.clone(),
    }
}

fn settle_event_data(dispatch_provider_ref: &str, amount: &str) -> serde_json::Value {
    serde_json::json!({
        "provider_ref": dispatch_provider_ref,
        "amount": amount,
        "currency": "USD",
        "value_date": POST_DATE,
    })
}

async fn dispatch_field(fx: &Fx, dispatch_id: Uuid, col: &str) -> String {
    query_value(
        fx,
        &format!(
            "SELECT {col}::text AS v FROM {} WHERE dispatch_id = '{dispatch_id}'",
            fx.tenant.table("provider_dispatches")
        ),
    )
    .await
    .expect("dispatch row")
}

async fn effect_state(fx: &Fx, execution_key: &str) -> String {
    query_value(
        fx,
        &format!(
            "SELECT state::text AS v FROM {} WHERE execution_key = '{execution_key}'",
            fx.tenant.table("external_effects")
        ),
    )
    .await
    .expect("effect row")
}

async fn event_applied(fx: &Fx, provider_event_id: &str) -> Option<String> {
    query_value(
        fx,
        &format!(
            "SELECT applied::text AS v FROM {} WHERE provider_event_id = '{provider_event_id}'",
            fx.tenant.table("provider_events")
        ),
    )
    .await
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

fn now_ts() -> i64 {
    chrono::Utc::now().timestamp()
}

// ===========================================================================
// Sandbox dispatch end-to-end: intent → provider submit → webhooks → settled
// payment booked through C05, plus the settlement feed landing as recon-
// visible bank lines.
// ===========================================================================

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn sandbox_dispatch_settles_end_to_end() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("k04_e2e").await else {
        panic!("docker required");
    };
    let (intent_id, _approval_id) = approved_intent(&fx, "e2e", "1000.0000").await;
    let connection_id = open_sandbox_connection(&fx, "conn-1").await;
    let connector = Arc::new(ScriptedSandboxConnector::new());

    // Dispatch — the scripted PSP accepts the submission.
    let r = committed_psp(
        &psp::submit_dispatch(
            &fx.harness.registry,
            &fx.owner_ctx,
            "disp-1",
            DispatchSpec {
                intent_id,
                connection_key: CONN_KEY.into(),
            },
            connector.clone(),
        )
        .await,
    );
    let dispatch_id: Uuid = r["dispatch_id"].as_str().unwrap().parse().unwrap();
    assert_eq!(r["state"].as_str().unwrap(), "ACCEPTED");
    assert_eq!(r["outcome"].as_str().unwrap(), "submitted");
    let provider_ref = r["provider_ref"].as_str().unwrap().to_string();
    assert!(!provider_ref.is_empty());
    assert_eq!(connector.submit_calls(), 1);

    // ACCEPTED is its own state — the dispatch row records it, the K04
    // effect is SUBMITTED, and the C05 release-surface effect is CANCELLED
    // (superseded by this dispatch — it can never double-submit).
    assert_eq!(dispatch_field(&fx, dispatch_id, "state").await, "ACCEPTED");
    assert_eq!(
        effect_state(&fx, &format!("psp-submit:{intent_id}")).await,
        "SUBMITTED"
    );
    assert_eq!(
        effect_state(&fx, &format!("payment-release:{intent_id}")).await,
        "CANCELLED"
    );

    // payment.submitted → SUBMITTED (a distinct state, never collapsed
    // into settled).
    let wh = sandbox_webhook(
        WEBHOOK_SECRET,
        "evt_sub_1",
        "payment.submitted",
        now_ts(),
        settle_event_data(&provider_ref, "1000.0000"),
    );
    let r = committed_psp(
        &psp::receive_webhook(
            &fx.harness.registry,
            &fx.owner_ctx,
            "wh-sub-1",
            webhook_spec(CONN_KEY, &wh),
        )
        .await,
    );
    assert_eq!(r["outcome"].as_str().unwrap(), "applied");
    assert_eq!(dispatch_field(&fx, dispatch_id, "state").await, "SUBMITTED");
    assert_ne!(
        dispatch_field(&fx, dispatch_id, "state").await,
        "ACCEPTED",
        "submitted must not collapse into accepted"
    );

    // payment.settled → SETTLED + the money books through C05's record
    // path: payment_records row (channel PROVIDER, intent link), provider
    // source claim, CONFIRMED effect, allocated open item.
    let wh = sandbox_webhook(
        WEBHOOK_SECRET,
        "evt_set_1",
        "payment.settled",
        now_ts(),
        settle_event_data(&provider_ref, "1000.0000"),
    );
    let r = committed_psp(
        &psp::receive_webhook(
            &fx.harness.registry,
            &fx.owner_ctx,
            "wh-set-1",
            webhook_spec(CONN_KEY, &wh),
        )
        .await,
    );
    assert_eq!(r["outcome"].as_str().unwrap(), "applied");
    let payment_id: Uuid = r["payment_id"].as_str().unwrap().parse().unwrap();
    assert_eq!(dispatch_field(&fx, dispatch_id, "state").await, "SETTLED");
    assert_eq!(
        dispatch_field(&fx, dispatch_id, "payment_id").await,
        payment_id.to_string()
    );
    assert_eq!(payment_field(&fx, payment_id, "channel").await, "PROVIDER");
    assert_eq!(
        payment_field(&fx, payment_id, "intent_id").await,
        intent_id.to_string()
    );
    assert_eq!(payment_field(&fx, payment_id, "amount").await, "1000.0000");
    assert_eq!(
        effect_state(&fx, &format!("psp-submit:{intent_id}")).await,
        "CONFIRMED"
    );
    assert_eq!(
        count_where(&fx, "payment_source_events", "").await,
        1,
        "the provider event claims exactly one source identity"
    );
    assert_eq!(
        count_where(&fx, "payment_records", "").await,
        1,
        "exactly one payment booked"
    );
    let jp = journal_lines(&fx, &payment_field(&fx, payment_id, "journal_id").await).await;
    assert_eq!(jp, "2100:1000.0000:0.0000,1000:0.0000:1000.0000", "{jp}");
    // Inbox message completed — one processed row per delivered event.
    assert_eq!(
        count_where(
            &fx,
            "inbox_messages",
            "WHERE state = 'PROCESSED' AND handler = 'psp.webhook'"
        )
        .await,
        2
    );
    let _ = connection_id;
    teardown(&fx).await;
}

// ===========================================================================
// Replay / out-of-order redelivery never double-books.
// ===========================================================================

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn webhook_replay_and_out_of_order_never_double_books() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("k04_rpl").await else {
        panic!("docker required");
    };
    let (intent_id, _) = approved_intent(&fx, "rpl", "1000.0000").await;
    open_sandbox_connection(&fx, "conn-1").await;
    let connector = Arc::new(ScriptedSandboxConnector::new());

    let r = committed_psp(
        &psp::submit_dispatch(
            &fx.harness.registry,
            &fx.owner_ctx,
            "disp-1",
            DispatchSpec {
                intent_id,
                connection_key: CONN_KEY.into(),
            },
            connector.clone(),
        )
        .await,
    );
    let dispatch_id: Uuid = r["dispatch_id"].as_str().unwrap().parse().unwrap();
    let provider_ref = r["provider_ref"].as_str().unwrap().to_string();

    let wh_sub = sandbox_webhook(
        WEBHOOK_SECRET,
        "evt_sub_1",
        "payment.submitted",
        now_ts(),
        settle_event_data(&provider_ref, "1000.0000"),
    );
    committed_psp(
        &psp::receive_webhook(
            &fx.harness.registry,
            &fx.owner_ctx,
            "wh-a",
            webhook_spec(CONN_KEY, &wh_sub),
        )
        .await,
    );
    let wh_set = sandbox_webhook(
        WEBHOOK_SECRET,
        "evt_set_1",
        "payment.settled",
        now_ts(),
        settle_event_data(&provider_ref, "1000.0000"),
    );
    committed_psp(
        &psp::receive_webhook(
            &fx.harness.registry,
            &fx.owner_ctx,
            "wh-b",
            webhook_spec(CONN_KEY, &wh_set),
        )
        .await,
    );
    assert_eq!(dispatch_field(&fx, dispatch_id, "state").await, "SETTLED");
    assert_eq!(count_where(&fx, "payment_records", "").await, 1);

    // Exact replay — same event id re-delivered under a NEW command key:
    // the inbox dedupe + provider_events claim both fire; nothing moves.
    let r = committed_psp(
        &psp::receive_webhook(
            &fx.harness.registry,
            &fx.owner_ctx,
            "wh-b2",
            webhook_spec(CONN_KEY, &wh_set),
        )
        .await,
    );
    assert_eq!(r["outcome"].as_str().unwrap(), "deduplicated");
    assert_eq!(count_where(&fx, "payment_records", "").await, 1);
    assert_eq!(count_where(&fx, "payment_source_events", "").await, 1);

    // Same settled fact under a DIFFERENT provider event id (provider
    // re-publication) — recorded SUPERSEDED, still no second booking.
    let wh_set2 = sandbox_webhook(
        WEBHOOK_SECRET,
        "evt_set_2",
        "payment.settled",
        now_ts(),
        settle_event_data(&provider_ref, "1000.0000"),
    );
    let r = committed_psp(
        &psp::receive_webhook(
            &fx.harness.registry,
            &fx.owner_ctx,
            "wh-c",
            webhook_spec(CONN_KEY, &wh_set2),
        )
        .await,
    );
    assert_eq!(r["outcome"].as_str().unwrap(), "superseded");
    assert_eq!(
        event_applied(&fx, "evt_set_2").await.as_deref(),
        Some("SUPERSEDED")
    );
    assert_eq!(count_where(&fx, "payment_records", "").await, 1);

    // Out-of-order retrograde — an `accepted` event arriving after SETTLED.
    let wh_acc = sandbox_webhook(
        WEBHOOK_SECRET,
        "evt_acc_late",
        "payment.accepted",
        now_ts() - 60,
        settle_event_data(&provider_ref, "1000.0000"),
    );
    let r = committed_psp(
        &psp::receive_webhook(
            &fx.harness.registry,
            &fx.owner_ctx,
            "wh-d",
            webhook_spec(CONN_KEY, &wh_acc),
        )
        .await,
    );
    assert_eq!(r["outcome"].as_str().unwrap(), "superseded");
    assert_eq!(dispatch_field(&fx, dispatch_id, "state").await, "SETTLED");
    assert_eq!(count_where(&fx, "payment_records", "").await, 1);

    teardown(&fx).await;
}

// ===========================================================================
// Unregistered or unverifiable webhooks park as WorkItems — never applied,
// never booked.
// ===========================================================================

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn unverified_or_unregistered_webhook_parks_workitem() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("k04_unv").await else {
        panic!("docker required");
    };
    let (intent_id, _) = approved_intent(&fx, "unv", "1000.0000").await;
    open_sandbox_connection(&fx, "conn-1").await;
    let connector = Arc::new(ScriptedSandboxConnector::new());
    let r = committed_psp(
        &psp::submit_dispatch(
            &fx.harness.registry,
            &fx.owner_ctx,
            "disp-1",
            DispatchSpec {
                intent_id,
                connection_key: CONN_KEY.into(),
            },
            connector.clone(),
        )
        .await,
    );
    let dispatch_id: Uuid = r["dispatch_id"].as_str().unwrap().parse().unwrap();
    let provider_ref = r["provider_ref"].as_str().unwrap().to_string();

    // (a) unregistered connection — the provider/connection pair resolves
    // to nothing: parked, never applied.
    let wh = sandbox_webhook(
        WEBHOOK_SECRET,
        "evt_ghost",
        "payment.settled",
        now_ts(),
        settle_event_data(&provider_ref, "1000.0000"),
    );
    let r = committed_psp(
        &psp::receive_webhook(
            &fx.harness.registry,
            &fx.owner_ctx,
            "wh-ghost",
            webhook_spec("ghost-conn", &wh),
        )
        .await,
    );
    assert_eq!(r["outcome"].as_str().unwrap(), "parked_unregistered");
    let wi = r["work_item_id"].as_str().unwrap();
    assert!(!wi.is_empty());
    assert_eq!(
        count_where(
            &fx,
            "work_items",
            "WHERE item_type = 'psp.webhook.unregistered'"
        )
        .await,
        1
    );

    // (b) bad signature — a registered connection but the verification
    // fails before any effect or inbox write.
    let mut bad = sandbox_webhook(
        WEBHOOK_SECRET,
        "evt_bad_sig",
        "payment.settled",
        now_ts(),
        settle_event_data(&provider_ref, "1000.0000"),
    );
    bad.signature = "deadbeef".repeat(8);
    let r = committed_psp(
        &psp::receive_webhook(
            &fx.harness.registry,
            &fx.owner_ctx,
            "wh-bad",
            webhook_spec(CONN_KEY, &bad),
        )
        .await,
    );
    assert_eq!(r["outcome"].as_str().unwrap(), "parked_unverifiable");
    assert_eq!(
        count_where(
            &fx,
            "work_items",
            "WHERE item_type = 'psp.webhook.unverifiable'"
        )
        .await,
        1
    );

    // (c) stale timestamp — outside the declared replay window.
    let wh_stale = sandbox_webhook(
        WEBHOOK_SECRET,
        "evt_stale",
        "payment.settled",
        now_ts() - 7200,
        settle_event_data(&provider_ref, "1000.0000"),
    );
    let r = committed_psp(
        &psp::receive_webhook(
            &fx.harness.registry,
            &fx.owner_ctx,
            "wh-stale",
            webhook_spec(CONN_KEY, &wh_stale),
        )
        .await,
    );
    assert_eq!(r["outcome"].as_str().unwrap(), "parked_unverifiable");

    // Nothing was applied, nothing was booked, the dispatch is untouched.
    assert_eq!(
        count_where(&fx, "provider_events", "").await,
        0,
        "unverified events never reach the provider_events ledger"
    );
    assert_eq!(count_where(&fx, "payment_records", "").await, 0);
    assert_eq!(dispatch_field(&fx, dispatch_id, "state").await, "ACCEPTED");

    teardown(&fx).await;
}

// ===========================================================================
// OUTCOME_UNKNOWN: an ambiguous dispatch parks; recovery reconciles exactly
// once via the provider status query — never blindly re-submits.
// ===========================================================================

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn outcome_unknown_parks_then_reconcile_resolves_once() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("k04_unk").await else {
        panic!("docker required");
    };
    let (intent_id, _) = approved_intent(&fx, "unk", "1000.0000").await;
    open_sandbox_connection(&fx, "conn-1").await;

    // Non-idempotent connector + ambiguous submit → the effect parks
    // OUTCOME_UNKNOWN (a non-idempotent effect may not re-drive itself).
    let connector = Arc::new(ScriptedSandboxConnector::non_idempotent());
    connector.push_submit(SubmitOutcome::Ambiguous);

    let r = committed_psp(
        &psp::submit_dispatch(
            &fx.harness.registry,
            &fx.owner_ctx,
            "disp-1",
            DispatchSpec {
                intent_id,
                connection_key: CONN_KEY.into(),
            },
            connector.clone(),
        )
        .await,
    );
    let dispatch_id: Uuid = r["dispatch_id"].as_str().unwrap().parse().unwrap();
    assert_eq!(r["outcome"].as_str().unwrap(), "outcome_unknown");
    assert_eq!(dispatch_field(&fx, dispatch_id, "state").await, "SUBMITTED");
    assert_eq!(
        dispatch_field(&fx, dispatch_id, "reconciliation").await,
        "PARKED"
    );
    assert_eq!(
        effect_state(&fx, &format!("psp-submit:{intent_id}")).await,
        "OUTCOME_UNKNOWN"
    );
    assert_eq!(
        count_where(&fx, "dead_letters", "WHERE dedupe_key LIKE 'EFFECT:%'").await,
        1
    );
    assert_eq!(
        count_where(
            &fx,
            "work_items",
            "WHERE item_type = 'psp.dispatch.outcome_unknown'"
        )
        .await,
        1
    );
    assert_eq!(count_where(&fx, "payment_records", "").await, 0);

    // Re-dispatch while parked is denied — no blind re-submission.
    let exec = psp::submit_dispatch(
        &fx.harness.registry,
        &fx.owner_ctx,
        "disp-2",
        DispatchSpec {
            intent_id,
            connection_key: CONN_KEY.into(),
        },
        connector.clone(),
    )
    .await;
    denied_psp(&exec, "FORBIDDEN");
    assert_eq!(
        connector.submit_calls(),
        1,
        "a parked dispatch never blindly re-submits"
    );

    // Recovery: the provider status lookup says it settled.
    let idem_key = format!("psp-pay:{intent_id}");
    connector.set_status(
        &idem_key,
        ProviderStatus {
            status: ProviderPaymentStatus::Settled {
                settle_event_id: "evt_recon_1".into(),
            },
            provider_ref: Some("sp_pay_recon_1".into()),
            amount: Some("1000.0000".into()),
            currency: Some("USD".into()),
        },
    );
    let r = committed_psp(
        &psp::reconcile_dispatch(
            &fx.harness.registry,
            &fx.owner_ctx,
            "recon-1",
            ReconcileSpec { dispatch_id },
            connector.clone(),
        )
        .await,
    );
    assert_eq!(r["outcome"].as_str().unwrap(), "confirmed");
    assert_eq!(dispatch_field(&fx, dispatch_id, "state").await, "SETTLED");
    assert_eq!(
        dispatch_field(&fx, dispatch_id, "reconciliation").await,
        "RECONCILED"
    );
    assert_eq!(
        effect_state(&fx, &format!("psp-submit:{intent_id}")).await,
        "CONFIRMED"
    );
    // The money books exactly once — through the same provider-source
    // dedupe identity the webhook path uses.
    let payment_id: Uuid = r["payment_id"].as_str().unwrap().parse().unwrap();
    assert_eq!(payment_field(&fx, payment_id, "channel").await, "PROVIDER");
    assert_eq!(count_where(&fx, "payment_records", "").await, 1);
    assert_eq!(count_where(&fx, "payment_source_events", "").await, 1);
    assert_eq!(
        count_where(&fx, "dead_letters", "WHERE resolved_at IS NOT NULL").await,
        1,
        "the parking dead-letter resolves with the reconcile"
    );

    // A second reconcile is a typed denial — reconciles once.
    let exec = psp::reconcile_dispatch(
        &fx.harness.registry,
        &fx.owner_ctx,
        "recon-2",
        ReconcileSpec { dispatch_id },
        connector.clone(),
    )
    .await;
    denied_psp(&exec, "FORBIDDEN");
    assert_eq!(count_where(&fx, "payment_records", "").await, 1);

    teardown(&fx).await;
}

/// The operator-attestation alternative to a provider query: the attested
/// outcome lands as a provider event of origin OPERATOR and resolves the
/// parked dispatch the same way.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn attest_resolves_parked_dispatch() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("k04_att").await else {
        panic!("docker required");
    };
    let (intent_id, _) = approved_intent(&fx, "att", "500.0000").await;
    open_sandbox_connection(&fx, "conn-1").await;
    let connector = Arc::new(ScriptedSandboxConnector::non_idempotent());
    connector.push_submit(SubmitOutcome::Ambiguous);

    let r = committed_psp(
        &psp::submit_dispatch(
            &fx.harness.registry,
            &fx.owner_ctx,
            "disp-1",
            DispatchSpec {
                intent_id,
                connection_key: CONN_KEY.into(),
            },
            connector.clone(),
        )
        .await,
    );
    let dispatch_id: Uuid = r["dispatch_id"].as_str().unwrap().parse().unwrap();
    assert_eq!(
        dispatch_field(&fx, dispatch_id, "reconciliation").await,
        "PARKED"
    );

    // Operator attests the provider definitively failed the submission.
    let r = committed_psp(
        &psp::attest_dispatch(
            &fx.harness.registry,
            &fx.owner_ctx,
            "att-1",
            AttestSpec {
                dispatch_id,
                outcome: AttestedOutcome::Failed {
                    code: "provider_lost_request".into(),
                    reason: "PSP confirms no such payment exists".into(),
                },
                attestation_ref: "case-481516".into(),
            },
        )
        .await,
    );
    assert_eq!(r["outcome"].as_str().unwrap(), "attested_failed");
    assert_eq!(dispatch_field(&fx, dispatch_id, "state").await, "FAILED");
    assert_eq!(
        dispatch_field(&fx, dispatch_id, "reconciliation").await,
        "RECONCILED"
    );
    assert_eq!(
        effect_state(&fx, &format!("psp-submit:{intent_id}")).await,
        "FAILED"
    );
    assert_eq!(count_where(&fx, "payment_records", "").await, 0);
    // The attestation is itself a recorded provider event.
    assert_eq!(
        count_where(
            &fx,
            "provider_events",
            "WHERE kind = 'FAILED' AND applied = 'APPLIED'"
        )
        .await,
        1
    );

    teardown(&fx).await;
}

// ===========================================================================
// ACCEPTED / SUBMITTED / SETTLED are distinct states with typed transitions;
// FAILED is a terminal edge that parks the dispatch truthfully.
// ===========================================================================

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn states_are_distinct_and_failed_is_terminal() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("k04_st").await else {
        panic!("docker required");
    };
    let (intent_id, _) = approved_intent(&fx, "st", "750.0000").await;
    open_sandbox_connection(&fx, "conn-1").await;
    let connector = Arc::new(ScriptedSandboxConnector::new());

    let r = committed_psp(
        &psp::submit_dispatch(
            &fx.harness.registry,
            &fx.owner_ctx,
            "disp-1",
            DispatchSpec {
                intent_id,
                connection_key: CONN_KEY.into(),
            },
            connector.clone(),
        )
        .await,
    );
    let dispatch_id: Uuid = r["dispatch_id"].as_str().unwrap().parse().unwrap();
    let provider_ref = r["provider_ref"].as_str().unwrap().to_string();
    assert_eq!(dispatch_field(&fx, dispatch_id, "state").await, "ACCEPTED");

    // payment.failed is a typed terminal edge — dispatch FAILED, the K04
    // effect FAILED + dead-lettered, no money moves.
    let wh = sandbox_webhook(
        WEBHOOK_SECRET,
        "evt_fail_1",
        "payment.failed",
        now_ts(),
        settle_event_data(&provider_ref, "750.0000"),
    );
    let r = committed_psp(
        &psp::receive_webhook(
            &fx.harness.registry,
            &fx.owner_ctx,
            "wh-f",
            webhook_spec(CONN_KEY, &wh),
        )
        .await,
    );
    assert_eq!(r["outcome"].as_str().unwrap(), "applied");
    assert_eq!(dispatch_field(&fx, dispatch_id, "state").await, "FAILED");
    assert_eq!(
        effect_state(&fx, &format!("psp-submit:{intent_id}")).await,
        "FAILED"
    );
    assert_eq!(
        count_where(&fx, "work_items", "WHERE item_type = 'psp.dispatch.failed'").await,
        1
    );
    assert_eq!(count_where(&fx, "payment_records", "").await, 0);

    // Any later event on the terminal dispatch records CONFLICT — never
    // resurrects it, never books.
    let wh = sandbox_webhook(
        WEBHOOK_SECRET,
        "evt_set_late",
        "payment.settled",
        now_ts(),
        settle_event_data(&provider_ref, "750.0000"),
    );
    let r = committed_psp(
        &psp::receive_webhook(
            &fx.harness.registry,
            &fx.owner_ctx,
            "wh-late",
            webhook_spec(CONN_KEY, &wh),
        )
        .await,
    );
    assert_eq!(r["outcome"].as_str().unwrap(), "conflict");
    assert_eq!(
        event_applied(&fx, "evt_set_late").await.as_deref(),
        Some("CONFLICT")
    );
    assert_eq!(dispatch_field(&fx, dispatch_id, "state").await, "FAILED");
    assert_eq!(count_where(&fx, "payment_records", "").await, 0);

    teardown(&fx).await;
}

// ===========================================================================
// Live dispatch is disabled absent an activation approval — capability +
// approval gate before any real-connector call path.
// ===========================================================================

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn live_dispatch_denied_absent_activation_approval() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("k04_live").await else {
        panic!("docker required");
    };
    let (intent_id, _) = approved_intent(&fx, "live", "1000.0000").await;

    // A LIVE-mode connection — status PENDING_ACTIVATION until the bound
    // activation approval lands.
    let r = committed_psp(
        &psp::open_connection(
            &fx.harness.registry,
            &fx.owner_ctx,
            "conn-live",
            OpenConnectionSpec {
                provider: PROVIDER.into(),
                connection_key: "live".into(),
                mode: ConnectionMode::Live,
                webhook_secret: WEBHOOK_SECRET.into(),
                bank_account_id: fx.feed_bank_account_id,
            },
        )
        .await,
    );
    assert_eq!(r["mode"].as_str().unwrap(), "LIVE");
    assert_eq!(r["status"].as_str().unwrap(), "PENDING_ACTIVATION");
    let connection_id: Uuid = r["connection_id"].as_str().unwrap().parse().unwrap();

    let connector = Arc::new(ScriptedSandboxConnector::new());
    let exec = psp::submit_dispatch(
        &fx.harness.registry,
        &fx.owner_ctx,
        "disp-live",
        DispatchSpec {
            intent_id,
            connection_key: "live".into(),
        },
        connector.clone(),
    )
    .await;
    let reason = denied_psp(&exec, "FORBIDDEN");
    assert!(
        reason.contains("psp.activation_required"),
        "denial must name the activation gate, got {reason}"
    );
    // Nothing was attempted — no submit call, no effect, no dispatch row.
    assert_eq!(connector.submit_calls(), 0);
    assert_eq!(count_where(&fx, "provider_dispatches", "").await, 0);
    assert_eq!(
        count_where(
            &fx,
            "work_items",
            "WHERE item_type = 'psp.connection.activation_required'"
        )
        .await,
        1
    );

    // The activation path exists and is bound: request → approver decides →
    // the connection activates; only then does live dispatch ungate.
    let r = committed_psp(
        &psp::request_activation(
            &fx.harness.registry,
            &fx.owner_ctx,
            "act-req-1",
            RequestActivationSpec { connection_id },
        )
        .await,
    );
    let approval_id: Uuid = r["approval_id"].as_str().unwrap().parse().unwrap();
    let r = committed_psp(
        &psp::activate_connection(
            &fx.harness.registry,
            &fx.approver_ctx,
            "act-1",
            ActivateSpec {
                connection_id,
                approval_id,
                decision: "APPROVE".into(),
                reason: Some("ops reviewed".into()),
            },
        )
        .await,
    );
    assert_eq!(r["status"].as_str().unwrap(), "ACTIVE");
    assert_eq!(
        query_value(
            &fx,
            &format!(
                "SELECT status::text AS v FROM {} WHERE connection_id = '{connection_id}'",
                fx.tenant.table("provider_connections")
            ),
        )
        .await
        .as_deref(),
        Some("ACTIVE")
    );

    teardown(&fx).await;
}

// ===========================================================================
// Settlement feed: provider reports normalize into staged rows, then land as
// real K01 bank_statement_lines (same dedupe discipline) — reconciliation-
// visible to K02/K03.
// ===========================================================================

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn settlement_feed_lands_deduped_bank_lines_for_recon() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("k04_set").await else {
        panic!("docker required");
    };
    open_sandbox_connection(&fx, "conn-1").await;
    let connection_id: Uuid = query_value(
        &fx,
        &format!(
            "SELECT connection_id::text AS v FROM {} WHERE connection_key = '{CONN_KEY}'",
            fx.tenant.table("provider_connections")
        ),
    )
    .await
    .unwrap()
    .parse()
    .unwrap();

    let connector = Arc::new(ScriptedSandboxConnector::new());
    connector.push_report(SettlementReport {
        provider_report_id: "sr_0001".into(),
        generated_at: "2026-06-15T00:00:00Z".into(),
        entries: vec![
            SettlementEntry {
                entry_id: "se_1".into(),
                kind: SettlementEntryKind::Payout,
                direction: EntryDirection::Debit,
                amount: "990.0000".into(),
                currency: "USD".into(),
                booking_date: "2026-06-15".into(),
                value_date: Some("2026-06-15".into()),
                description: "Payout po_0001".into(),
                provider_ref: Some("po_0001".into()),
            },
            SettlementEntry {
                entry_id: "se_2".into(),
                kind: SettlementEntryKind::Fee,
                direction: EntryDirection::Debit,
                amount: "10.0000".into(),
                currency: "USD".into(),
                booking_date: "2026-06-15".into(),
                value_date: Some("2026-06-15".into()),
                description: "Processing fee".into(),
                provider_ref: Some("fee_0001".into()),
            },
        ],
    });

    // Pull stages the report + its normalized lines — distinct K04 rows,
    // not bank imports yet.
    let r = committed_psp(
        &psp::pull_settlement(
            &fx.harness.registry,
            &fx.owner_ctx,
            "pull-1",
            SettlementPullSpec {
                connection_id,
                window_from: adate(WIN_START),
                window_to: adate(WIN_END),
            },
            connector.clone(),
        )
        .await,
    );
    let report_row_id: Uuid = r["report_row_id"].as_str().unwrap().parse().unwrap();
    assert_eq!(r["outcome"].as_str().unwrap(), "staged");
    assert_eq!(r["staged_lines"].as_i64().unwrap(), 2);
    assert_eq!(count_where(&fx, "provider_settlement_reports", "").await, 1);
    assert_eq!(count_where(&fx, "provider_settlement_lines", "").await, 2);

    // Land drives the REAL K01 pipeline (stage → parse → commit) on the
    // canonical CSV render — the bank lines are dedupeable by content-
    // derived source identity.
    let r = committed_psp(
        &psp::land_settlement(
            &fx.harness.registry,
            &fx.owner_ctx,
            "land-1",
            SettlementLandSpec { report_row_id },
        )
        .await,
    );
    assert_eq!(r["outcome"].as_str().unwrap(), "landed");
    assert_eq!(r["landed_lines"].as_i64().unwrap(), 2);
    assert_eq!(count_where(&fx, "bank_imports", "").await, 1);
    assert_eq!(count_where(&fx, "bank_import_rows", "").await, 2);
    assert_eq!(count_where(&fx, "bank_statement_lines", "").await, 2);
    // Both lines carry provider refs — content-derived cross-file dedupe.
    assert_eq!(
        count_where(
            &fx,
            "bank_statement_lines",
            "WHERE provider_ref IS NOT NULL AND recon_status = 'QUEUED'"
        )
        .await,
        2
    );
    // The settlement lines link back to the landed bank lines.
    assert_eq!(
        count_where(
            &fx,
            "provider_settlement_lines",
            "WHERE bank_line_id IS NOT NULL AND status = 'LANDED'"
        )
        .await,
        2
    );

    // Re-land — the report is already LANDED; the bank-side dedupe claims
    // absorb the replay: same import, same lines, nothing new.
    let r = committed_psp(
        &psp::land_settlement(
            &fx.harness.registry,
            &fx.owner_ctx,
            "land-2",
            SettlementLandSpec { report_row_id },
        )
        .await,
    );
    assert_eq!(r["outcome"].as_str().unwrap(), "deduplicated");
    assert_eq!(count_where(&fx, "bank_imports", "").await, 1);
    assert_eq!(count_where(&fx, "bank_statement_lines", "").await, 2);

    // Re-pull the identical report — the (entity, connection, report id)
    // claim + matching content sha dedupe it.
    let r = committed_psp(
        &psp::pull_settlement(
            &fx.harness.registry,
            &fx.owner_ctx,
            "pull-2",
            SettlementPullSpec {
                connection_id,
                window_from: adate(WIN_START),
                window_to: adate(WIN_END),
            },
            connector.clone(),
        )
        .await,
    );
    assert_eq!(r["outcome"].as_str().unwrap(), "deduplicated");
    assert_eq!(count_where(&fx, "provider_settlement_reports", "").await, 1);
    assert_eq!(count_where(&fx, "provider_settlement_lines", "").await, 2);

    // Recon visibility: a session opened on the feed account attaches the
    // landed lines as its members — the K02/K03 path sees them.
    let open = core_lib::finance::reconciliation::service::api::open_session(
        &fx.harness.registry,
        &fx.owner_ctx,
        "sess-1",
        core_lib::finance::reconciliation::service::types::OpenSessionSpec {
            bank_account_id: fx.feed_bank_account_id,
            window_start: adate(WIN_START),
            window_end: adate(WIN_END),
            opening_balance: Decimal::from_str_exact("0.0000").unwrap(),
            closing_balance: Decimal::from_str_exact("-1000.0000").unwrap(),
            statement_reference: None,
        },
    )
    .await
    .expect("open session");
    let receipt = match &open {
        Execution::Committed { receipt, .. } | Execution::Replay { receipt, .. } => receipt,
    };
    assert_eq!(receipt.state.as_str(), "SUCCEEDED", "{receipt:?}");
    let result = receipt.result.clone().expect("session result");
    let session_id: Uuid = result["session_id"].as_str().unwrap().parse().unwrap();
    assert_eq!(
        count_where(
            &fx,
            "recon_session_lines",
            &format!("WHERE session_id = '{session_id}'")
        )
        .await,
        2,
        "the landed settlement lines attach to the recon session"
    );

    teardown(&fx).await;
}
