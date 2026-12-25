//! C08 real-Postgres proofs for the `sme-reporting` lane (handoff §11.2,
//! §17.4, §20, §25): cutoff-aware aging, per-party statements, and the
//! subledger/GL control tie-out — all folded from the append-only
//! `ar_`/`ap_` event spine under one recorded snapshot.
//!
//! What this suite proves on a live database:
//!
//! * aging folds pre-cutoff partial payments and credit-note
//!   allocations while post-cutoff events never retroactively change the
//!   as-of picture (an allocation dated after `as_of` leaves the row's
//!   as-of residual untouched);
//! * statements reconcile `opening + Σ lines = closing` across receipts,
//!   credit notes, and refunds by construction (lines ARE the position
//!   deltas);
//! * the control tie-out reads `book_journal_lines` on the stamped/
//!   mapped control accounts only — zero difference on a clean book, a
//!   non-zero difference on a planted imbalance, and a typed gap when a
//!   role is unmapped;
//! * a report pinned under its recorded snapshot cannot be poisoned by
//!   a posting that commits mid-report (RaceGate barrier, no sleeps);
//! * currencies never mix — every row/total carries its own currency;
//! * cursor replay is deterministic and a cursor minted under a
//!   different filter is a typed FORBIDDEN;
//! * the money snapshot projects cash/AR/AP/advances with source
//!   metadata and typed gaps;
//! * reads gate on `party:read` — missing capability is FORBIDDEN.
//!
//! `#[path]`-include of the module tree — identical bytes to the
//! post-wiring build (`crate::finance::reporting::sme` resolves through
//! the shim below exactly as it will after the controller's one-line
//! `pub mod` wiring).

mod common;
mod finance_harness;

use std::str::FromStr;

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
    pub mod settlements {
        pub use crate::settlements_base::*;
    }
    /// The C08 lane — its `crate::finance::reporting::sme::*` self-paths
    /// resolve here exactly as the post-wiring crate will.
    pub mod reporting {
        pub mod sme {
            pub use crate::sme_base::*;
        }
    }
}

/// The settlements subtree — byte-identical include so the fixture can
/// drive payments/corrections through the same code under test.
#[allow(dead_code)]
#[path = "../../src/finance/settlements/mod.rs"]
pub mod settlements_base;

/// The C08 lane under test — byte-identical include.
#[path = "../../src/finance/reporting/sme/mod.rs"]
pub mod sme_base;

use finance::reporting::sme;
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

use settlements::corrections::service as corr;
use settlements::corrections::types::{
    CreditApplySpec, CreditSource, PaymentCorrectSpec, PaymentReverseSpec, RefundApplySpec,
};
use settlements::service as base_service;
use settlements::types as base_types;

fn skip() -> bool {
    common::docker_tests_disabled()
}

const POST_DATE: &str = "2026-06-15";
const AR_CONTROL: &str = "1200";
const AP_CONTROL: &str = "2100";
const REVENUE: &str = "4000";
const EXPENSE: &str = "5000";
const TAX_PAYABLE: &str = "2300";
const TAX_RECEIVABLE: &str = "1400";
const CUSTOMER_ADVANCE: &str = "2200";
const VENDOR_ADVANCE: &str = "1500";

// ---------------------------------------------------------------------------
// fixture — the same kernel stack the C05/C06 suites boot (documents +
// receivables + payables + settlements + corrections DDL).
// ---------------------------------------------------------------------------

struct Fx {
    harness: FinanceHarness,
    tenant: TenantFixture,
    book_id: Uuid,
    entity_id: Uuid,
    customer_id: Uuid,
    vendor_id: Uuid,
    terms_id: Uuid,
    bank_account_id: Uuid,
    owner_ctx: authorization::ResolvedExecutionContext,
    approver_ctx: authorization::ResolvedExecutionContext,
    reader_ctx: authorization::ResolvedExecutionContext,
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
    let reader = Uuid::new_v4();
    catalog_insert_user(&harness, owner).await;
    catalog_insert_user(&harness, approver).await;
    catalog_insert_user(&harness, reader).await;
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
    // reader: the report capability only — proves reports need exactly
    // `party:read` and nothing more.
    catalog_assign(
        &harness,
        reader,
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
        settlements::ddl::TENANT_DDL,
        settlements::corrections::ddl::TENANT_DDL,
    ] {
        ht.exec(ddl).await.expect("tenant ddl");
    }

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
         ('TEST_PROFILE','Test profile 20','US',false,'[{\"name\":\"TP\",\"rate\":\"20\",\"account_number\":\"2300\"}]',true)",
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

    let owner_ctx = resolve(&harness, &tenant, &owner, mapped.entity_id, book.id).await;
    let approver_ctx = resolve(&harness, &tenant, &approver, mapped.entity_id, book.id).await;
    let reader_ctx = resolve(&harness, &tenant, &reader, mapped.entity_id, book.id).await;

    // Active series for every document kind the suite issues.
    for (kind, code) in [
        (dty::DocumentKind::Invoice, "INV"),
        (dty::DocumentKind::CreditNote, "CN"),
        (dty::DocumentKind::Bill, "BILL"),
        (dty::DocumentKind::DebitNote, "DN"),
    ] {
        docs::upsert_series(
            &harness.registry,
            &owner_ctx,
            &format!("seed-{code}"),
            series(kind, code),
        )
        .await
        .expect("seed series");
    }

    Some(Fx {
        harness,
        tenant,
        book_id: book.id,
        entity_id: mapped.entity_id,
        customer_id,
        vendor_id,
        terms_id,
        bank_account_id,
        owner_ctx,
        approver_ctx,
        reader_ctx,
    })
}

async fn resolve(
    harness: &FinanceHarness,
    tenant: &TenantFixture,
    user: &Uuid,
    entity_id: Uuid,
    book_id: Uuid,
) -> authorization::ResolvedExecutionContext {
    authorization::resolve_rest(
        &harness.registry,
        &tenant.ctx(&user.to_string()),
        &authorization::RequestSelection {
            entity_id: Some(entity_id),
            book_id: Some(book_id),
            correlation_id: Some("corr-c08".into()),
            causation_id: None,
        },
    )
    .await
    .expect("resolve ctx")
}

async fn catalog_insert_user(h: &FinanceHarness, user: Uuid) {
    h.registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.users (id,email,password_hash,first_name,last_name) \
             VALUES ('{user}','{user}@sme.test','!external-auth','','') \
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

fn d(day: &str) -> context::AccountingDate {
    context::AccountingDate::parse(day).unwrap()
}

fn committed(exec: &Execution) -> serde_json::Value {
    let receipt = match exec {
        Execution::Committed { receipt, .. } | Execution::Replay { receipt, .. } => receipt,
    };
    assert_eq!(receipt.state.as_str(), "SUCCEEDED", "{receipt:?}");
    receipt.result.clone().expect("result json")
}

async fn draft(fx: &Fx, key: &str, spec: dty::DraftSpec) -> (Uuid, i64) {
    let exec = docs::draft_document(&fx.harness.registry, &fx.owner_ctx, key, spec)
        .await
        .expect("draft command");
    let r = committed(&exec);
    (
        r["header_id"].as_str().unwrap().parse().unwrap(),
        r["row_version"].as_i64().unwrap(),
    )
}

async fn issue_at(
    fx: &Fx,
    key: &str,
    header_id: Uuid,
    version: i64,
    day: &str,
) -> serde_json::Value {
    let exec = docs::issue_document(
        &fx.harness.registry,
        &fx.owner_ctx,
        key,
        dty::IssueSpec {
            header_id,
            expected_version: version,
            series_id: None,
            book_id: Some(fx.book_id),
            accounting_date: d(day),
            issue_date: None,
            approval_id: None,
            rate_version_id: None,
        },
    )
    .await
    .expect("issue command");
    committed(&exec)
}

/// Invoice with an explicit due date — aging bucketing needs it.
async fn issued_invoice(
    fx: &Fx,
    tag: &str,
    party: Uuid,
    amount: &str,
    currency: &str,
    posted: &str,
    due: &str,
) -> (Uuid, Uuid) {
    let spec = dty::DraftSpec {
        tax: Default::default(),
        kind: dty::DocumentKind::Invoice,
        party_id: party,
        book_id: fx.book_id,
        series_id: None,
        currency: currency.into(),
        payment_terms_id: None,
        due_date: Some(d(due)),
        original_header_id: None,
        independent_credit_reason: None,
        doc_discount_percent: None,
        doc_discount_amount: None,
        memo: "test invoice".into(),
        source_channel: "API".into(),
        lines: vec![line("Consulting", "1.00000000", amount, None)],
    };
    let (hid, v) = draft(fx, &format!("d-{tag}"), spec).await;
    issue_at(fx, &format!("i-{tag}"), hid, v, posted).await;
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

async fn issued_credit_note(fx: &Fx, tag: &str, original_header: Uuid, amount: &str) -> Uuid {
    let spec = dty::DraftSpec {
        tax: Default::default(),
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
    issue_at(fx, &format!("i-cn-{tag}"), hid, v, POST_DATE).await;
    hid
}

async fn posted_bill(
    fx: &Fx,
    tag: &str,
    amount: &str,
    currency: &str,
    posted: &str,
) -> (Uuid, Uuid, Uuid) {
    let spec = dty::DraftSpec {
        tax: Default::default(),
        kind: dty::DocumentKind::Bill,
        party_id: fx.vendor_id,
        book_id: fx.book_id,
        series_id: None,
        currency: currency.into(),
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
            vendor_invoice_date: d(posted),
            evidence_id: None,
            beneficiary_id: None,
            allow_ref_collision: false,
        },
    )
    .await
    .expect("register bill");
    let r = committed(&exec);
    let bill_id: Uuid = r["bill"]["bill_id"].as_str().unwrap().parse().unwrap();
    let exec = core_lib::finance::payables::service::submit_bill(
        &fx.harness.registry,
        &fx.owner_ctx,
        &format!("s-{tag}"),
        core_lib::finance::payables::types::SubmitSpec {
            bill_id,
            accounting_date: d(posted),
        },
    )
    .await
    .expect("submit bill");
    committed(&exec);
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
    .await
    .expect("decide bill");
    committed(&exec);
    let exec = core_lib::finance::payables::service::post_bill(
        &fx.harness.registry,
        &fx.owner_ctx,
        &format!("p-{tag}"),
        core_lib::finance::payables::types::PostSpec {
            bill_id,
            header_id: hid,
            book_id: fx.book_id,
            accounting_date: d(posted),
            expected_version: hv,
        },
    )
    .await
    .expect("post bill");
    let r = committed(&exec);
    let open_item_id: Uuid = r["open_item_id"].as_str().unwrap().parse().unwrap();
    (bill_id, hid, open_item_id)
}

fn target(open_item_id: Uuid, amount: &str) -> base_types::PaymentTarget {
    base_types::PaymentTarget {
        open_item_id,
        amount: Decimal::from_str_exact(amount).unwrap(),
    }
}

fn receipt_spec_at(
    fx: &Fx,
    source_ref: &str,
    amount: &str,
    currency: &str,
    day: &str,
    targets: Vec<base_types::PaymentTarget>,
) -> base_types::RecordSpec {
    base_types::RecordSpec {
        source_ref: source_ref.into(),
        amount: Decimal::from_str_exact(amount).unwrap(),
        currency: currency.into(),
        party_id: fx.customer_id,
        book_id: fx.book_id,
        funding_account_id: fx.bank_account_id,
        accounting_date: d(day),
        channel: base_types::PaymentChannel::Api,
        evidence_id: None,
        provider_source: None,
        beneficiary_id: None,
        targets,
    }
}

fn payment_spec_at(
    fx: &Fx,
    source_ref: &str,
    amount: &str,
    currency: &str,
    day: &str,
    targets: Vec<base_types::PaymentTarget>,
) -> base_types::RecordSpec {
    base_types::RecordSpec {
        source_ref: source_ref.into(),
        amount: Decimal::from_str_exact(amount).unwrap(),
        currency: currency.into(),
        party_id: fx.vendor_id,
        book_id: fx.book_id,
        funding_account_id: fx.bank_account_id,
        accounting_date: d(day),
        channel: base_types::PaymentChannel::Api,
        evidence_id: None,
        provider_source: None,
        beneficiary_id: None,
        targets,
    }
}

async fn record_receipt(fx: &Fx, key: &str, spec: base_types::RecordSpec) -> serde_json::Value {
    let exec = base_service::record_receipt(&fx.harness.registry, &fx.owner_ctx, key, spec)
        .await
        .expect("receipt command");
    committed(&exec)
}

async fn record_payment(fx: &Fx, key: &str, spec: base_types::RecordSpec) -> serde_json::Value {
    let exec = base_service::record_payment(&fx.harness.registry, &fx.owner_ctx, key, spec)
        .await
        .expect("payment command");
    committed(&exec)
}

async fn apply_credit(fx: &Fx, key: &str, spec: CreditApplySpec) -> serde_json::Value {
    let exec = corr::apply_credit(&fx.harness.registry, &fx.owner_ctx, key, spec)
        .await
        .expect("credit apply command");
    committed(&exec)
}

async fn refund_apply(fx: &Fx, key: &str, spec: RefundApplySpec) -> serde_json::Value {
    let exec = corr::apply_refund(&fx.harness.registry, &fx.owner_ctx, key, spec)
        .await
        .expect("refund apply command");
    committed(&exec)
}

fn aging_spec(fx: &Fx, day: &str) -> sme::AgingSpec {
    sme::AgingSpec {
        as_of: d(day),
        party_id: None,
        book_id: Some(fx.book_id),
        currency: None,
        bucket_days: None,
        limit: 100,
        cursor: None,
    }
}

fn json_dec(v: &serde_json::Value, path: &str) -> Decimal {
    let mut cur = v;
    for p in path.split('.') {
        cur = &cur[p];
    }
    Decimal::from_str(cur.as_str().expect(path)).unwrap()
}

/// Plant a non-functional-currency open item — a DRAFT header (drafts
/// carry any currency) backs a planted `ar_open_items` row, and a real
/// `book_journals` row stands in as its issue journal: snapshot
/// replays prove item existence through that journal, so a dangling id
/// would silently vanish under a cursor (exactly what the append-only
/// witness contract guards against).
async fn plant_eur_item(fx: &Fx, tag: &str, amount: &str, posted: &str, due: &str) -> Uuid {
    let (eur_header, _v) = draft(
        fx,
        &format!("d-eur-{tag}"),
        dty::DraftSpec {
            tax: Default::default(),
            kind: dty::DocumentKind::Invoice,
            party_id: fx.customer_id,
            book_id: fx.book_id,
            series_id: None,
            currency: "EUR".into(),
            payment_terms_id: None,
            due_date: Some(d(due)),
            original_header_id: None,
            independent_credit_reason: None,
            doc_discount_percent: None,
            doc_discount_amount: None,
            memo: "eur item".into(),
            source_channel: "API".into(),
            lines: vec![line("SVC", "1.00000000", amount, None)],
        },
    )
    .await;
    let pool = fx.harness.pool_conn().await;
    let period: String = query_value(
        fx,
        &format!(
            "SELECT id::text AS v FROM {} WHERE name = '2026-06'",
            fx.tenant.table("fiscal_periods")
        ),
    )
    .await
    .unwrap();
    let journal = Uuid::new_v4();
    pool.execute_unprepared(&format!(
        "INSERT INTO {} (id, book_id, entity_id, fiscal_period_id, head_seq, accounting_date, \
         description, source_event_id, command_id) \
         SELECT '{}', '{}', '{}', '{}'::uuid, \
                COALESCE(MAX(head_seq),0)+1, '{posted}', 'eur issue', '{}', '{}' \
         FROM {}",
        fx.tenant.table("book_journals"),
        journal,
        fx.book_id,
        fx.entity_id,
        period,
        Uuid::new_v4(),
        Uuid::new_v4(),
        fx.tenant.table("book_journals"),
    ))
    .await
    .expect("plant eur journal");
    let item = Uuid::new_v4();
    pool.execute_unprepared(&format!(
        "INSERT INTO {} (open_item_id, entity_id, origin_header_id, party_id, book_id, \
         document_number, currency, original_amount, posted_date, due_date, \
         control_account_id, control_account_number, issue_journal_id, snapshot_digest, \
         lifecycle, open_amount, created_command_id) \
         SELECT '{item}', '{}', '{}', '{}', '{}', 'EUR-{tag}', 'EUR', {amount}, '{posted}', \
                '{due}', a.id, a.account_number, '{journal}', 'planted-eur', 'OPEN', {amount}, '{}' \
         FROM {} a WHERE a.account_number = '1200'",
        fx.tenant.table("ar_open_items"),
        fx.entity_id,
        eur_header,
        fx.customer_id,
        fx.book_id,
        Uuid::new_v4(),
        fx.tenant.table("chart_of_accounts"),
    ))
    .await
    .expect("plant eur item");
    item
}

// ---------------------------------------------------------------------------
// aging — cutoff-aware folds
// ---------------------------------------------------------------------------

/// Aging at `as_of` folds only allocations dated on/before it: a
/// pre-cutoff partial receipt (06-10) shrinks the residual, a
/// post-cutoff one (06-20) doesn't — and running the same `as_of`
/// after the post-cutoff posting lands is byte-identical.
#[tokio::test]
async fn sme_aging_respects_cutoff_and_partial_allocations() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("smear-aging").await else {
        return;
    };

    // invoice 100 due 2026-06-01; partial receipt 40 on 06-10; another
    // receipt 30 on 06-20 (after the first aging cutoff).
    let (_hid, item) = issued_invoice(
        &fx,
        "cut1",
        fx.customer_id,
        "100.00000000",
        "USD",
        "2026-06-05",
        "2026-06-01",
    )
    .await;
    record_receipt(
        &fx,
        "rcpt-pre",
        receipt_spec_at(
            &fx,
            "RCT-PRE",
            "40.0000",
            "USD",
            "2026-06-10",
            vec![target(item, "40.0000")],
        ),
    )
    .await;

    let mid = sme::ar_aging(
        &fx.harness.registry,
        &fx.reader_ctx,
        aging_spec(&fx, "2026-06-15"),
    )
    .await
    .expect("aging mid");
    let row = &mid["rows"].as_array().unwrap()[0];
    assert_eq!(row["open_item_id"].as_str().unwrap(), item.to_string());
    assert_eq!(row["original_amount"].as_str().unwrap(), "100.0000");
    assert_eq!(row["allocated_as_of"].as_str().unwrap(), "40.0000");
    assert_eq!(row["residual_as_of"].as_str().unwrap(), "60.0000");
    assert_eq!(
        mid["read_cutoff"]["accounting_cutoff"].as_str().unwrap(),
        "2026-06-15"
    );

    // post-cutoff allocation 06-20 — the 06-15 picture must not move.
    record_receipt(
        &fx,
        "rcpt-post",
        receipt_spec_at(
            &fx,
            "RCT-POST",
            "30.0000",
            "USD",
            "2026-06-20",
            vec![target(item, "30.0000")],
        ),
    )
    .await;
    let mid_again = sme::ar_aging(
        &fx.harness.registry,
        &fx.reader_ctx,
        aging_spec(&fx, "2026-06-15"),
    )
    .await
    .expect("aging mid replay");
    assert_eq!(
        mid_again["rows"].as_array().unwrap()[0]["residual_as_of"]
            .as_str()
            .unwrap(),
        "60.0000",
        "post-cutoff allocation must not retroactively change as-of residual"
    );
    let late = sme::ar_aging(
        &fx.harness.registry,
        &fx.reader_ctx,
        aging_spec(&fx, "2026-06-25"),
    )
    .await
    .expect("aging late");
    assert_eq!(
        late["rows"].as_array().unwrap()[0]["residual_as_of"]
            .as_str()
            .unwrap(),
        "30.0000"
    );

    teardown(&fx).await;
}

/// A credit note issued pre-cutoff and applied (its APPLY inherits the
/// note's issue date) shrinks the as-of residual — a note issued
/// post-cutoff leaves the as-of picture alone even though the row has
/// been touched since.
#[tokio::test]
async fn sme_aging_credit_note_allocations_respect_cutoff() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("smear-cn").await else {
        return;
    };

    let (hid, item) = issued_invoice(
        &fx,
        "cn1",
        fx.customer_id,
        "100.00000000",
        "USD",
        "2026-06-10",
        "2026-06-20",
    )
    .await;
    let cn = issued_credit_note(&fx, "cn1", hid, "25.00000000").await;
    // credit apply — events inherit the note's accounting_date (06-15).
    apply_credit(
        &fx,
        "ca-1",
        CreditApplySpec {
            source: CreditSource::ArCreditNote { header_id: cn },
            book_id: fx.book_id,
            targets: vec![target(item, "25.0000")],
        },
    )
    .await;

    // pre-cutoff (06-14): the note is not issued yet → residual intact.
    let before = sme::ar_aging(
        &fx.harness.registry,
        &fx.reader_ctx,
        aging_spec(&fx, "2026-06-14"),
    )
    .await
    .expect("aging before cn");
    assert_eq!(
        before["rows"].as_array().unwrap()[0]["residual_as_of"]
            .as_str()
            .unwrap(),
        "100.0000"
    );
    // post-cutoff (06-16): apply lands → residual 75.
    let after = sme::ar_aging(
        &fx.harness.registry,
        &fx.reader_ctx,
        aging_spec(&fx, "2026-06-16"),
    )
    .await
    .expect("aging after cn");
    assert_eq!(
        after["rows"].as_array().unwrap()[0]["residual_as_of"]
            .as_str()
            .unwrap(),
        "75.0000"
    );

    teardown(&fx).await;
}

/// Keyset paging: 3 open items, limit 2 — page 2 continues under the
/// minted cursor with no overlap and `has_more=false`; the snapshot in
/// both pages is the same vector.
#[tokio::test]
async fn sme_aging_paginates_and_replays_under_snapshot() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("smear-page").await else {
        return;
    };

    for (tag, due) in [
        ("p1", "2026-05-01"),
        ("p2", "2026-05-05"),
        ("p3", "2026-05-10"),
    ] {
        issued_invoice(
            &fx,
            tag,
            fx.customer_id,
            "10.00000000",
            "USD",
            "2026-06-01",
            due,
        )
        .await;
    }

    let mut spec = aging_spec(&fx, "2026-06-30");
    spec.limit = 2;
    let p1 = sme::ar_aging(&fx.harness.registry, &fx.reader_ctx, spec.clone())
        .await
        .expect("page 1");
    assert_eq!(p1["rows"].as_array().unwrap().len(), 2);
    assert!(p1["page"]["has_more"].as_bool().unwrap());
    let cursor = p1["page"]["next_cursor"].as_str().unwrap().to_string();
    let snap1 = p1["read_cutoff"]["snapshot"].as_str().unwrap().to_string();

    // Post another invoice AFTER page 1's snapshot — page 2 replayed
    // under the cursor's snapshot must not see it.
    issued_invoice(
        &fx,
        "p4",
        fx.customer_id,
        "99.00000000",
        "USD",
        "2026-06-01",
        "2026-04-01",
    )
    .await;

    let mut spec2 = aging_spec(&fx, "2026-06-30");
    spec2.cursor = Some(cursor);
    spec2.limit = 2;
    let p2 = sme::ar_aging(&fx.harness.registry, &fx.reader_ctx, spec2)
        .await
        .expect("page 2");
    let rows2 = p2["rows"].as_array().unwrap();
    assert_eq!(
        rows2.len(),
        1,
        "newly posted item invisible under the pinned snapshot"
    );
    assert!(!p2["page"]["has_more"].as_bool().unwrap());
    assert_eq!(
        p2["read_cutoff"]["snapshot"].as_str().unwrap(),
        snap1,
        "paged replay must carry the original snapshot vector"
    );

    // Fresh query sees all four.
    let full = sme::ar_aging(
        &fx.harness.registry,
        &fx.reader_ctx,
        aging_spec(&fx, "2026-06-30"),
    )
    .await
    .expect("full aging");
    assert_eq!(full["rows"].as_array().unwrap().len(), 4);

    teardown(&fx).await;
}

/// A note settlement materialized lazily at apply-time must not leak
/// into a snapshot captured between the note's issue journal and its
/// first apply: the issue journal is snapshot-visible, but the
/// settlement did not exist — only its `created_command_id` effects
/// (written in the apply tx) can prove creation. Page 1 pins the
/// snapshot; the apply lands between pages; page 2's replayed closing
/// must carry the pre-apply position (held stays 0), while a fresh
/// statement sees the settled 75. The lazy path is reached via
/// `resolve_settlement` convergence — exercised by deleting the
/// issue-time settlement row, which reproduces a note issued before
/// the materialize hook existed.
#[tokio::test]
async fn sme_late_note_settlement_excluded_from_replay() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("smestm-lazy").await else {
        return;
    };

    let (hid, item) = issued_invoice(
        &fx,
        "ln1",
        fx.customer_id,
        "100.00000000",
        "USD",
        "2026-06-10",
        "2026-07-10",
    )
    .await;
    issued_invoice(
        &fx,
        "ln2",
        fx.customer_id,
        "30.00000000",
        "USD",
        "2026-06-10",
        "2026-07-10",
    )
    .await;
    // Issued BEFORE the snapshot — its issue journal is visible at the
    // captured page-1 token — but no settlement exists yet.
    let cn = issued_credit_note(&fx, "lnc1", hid, "25.00000000").await;
    // Recreate the pre-materialize-hook shape: the settlement row is
    // dropped so the first apply converges it lazily in ITS tx
    // (`created_command_id` = the apply command, not the issue one).
    // The append-only guard must be suspended inside the same pooled
    // statement — `execute_unprepared` is one session per call.
    let pool = fx.harness.pool_conn().await;
    pool.execute_unprepared(&format!(
        "SET session_replication_role = replica; \
         DELETE FROM {} WHERE source_ref = '{}'; \
         SET session_replication_role = DEFAULT;",
        fx.tenant.table("ar_settlement_sources"),
        cn
    ))
    .await
    .expect("drop issue-time settlement");

    let spec = sme::StatementSpec {
        party_id: fx.customer_id,
        from: d("2026-06-01"),
        to: d("2026-06-30"),
        book_id: Some(fx.book_id),
        currency: None,
        limit: 1,
        cursor: None,
    };
    let p1 = sme::customer_statement(&fx.harness.registry, &fx.reader_ctx, spec.clone())
        .await
        .expect("page 1");
    let cursor = p1["page"]["next_cursor"]
        .as_str()
        .expect("page 1 must paginate")
        .to_string();

    // Settlement materializes HERE — after the captured snapshot —
    // stamped with the apply command's id, not the issue journal.
    apply_credit(
        &fx,
        "ca-ln",
        CreditApplySpec {
            source: CreditSource::ArCreditNote { header_id: cn },
            book_id: fx.book_id,
            targets: vec![target(item, "25.0000")],
        },
    )
    .await;

    let mut spec2 = spec.clone();
    spec2.cursor = Some(cursor);
    spec2.limit = 200;
    let p2 = sme::customer_statement(&fx.harness.registry, &fx.reader_ctx, spec2)
        .await
        .expect("page 2 replay");
    let s2 = &p2["statements"].as_array().unwrap()[0];
    assert_eq!(
        json_dec(s2, "closing_balance"),
        Decimal::from_str("130.0000").unwrap(),
        "settlement created post-snapshot must stay invisible: {s2}"
    );

    // A fresh read sees the materialized settlement and its apply.
    let full = sme::customer_statement(&fx.harness.registry, &fx.reader_ctx, spec)
        .await
        .expect("fresh statement");
    let sf = &full["statements"].as_array().unwrap()[0];
    assert_eq!(
        json_dec(sf, "closing_balance"),
        Decimal::from_str("105.0000").unwrap(),
        "post-apply truth: {sf}"
    );

    teardown(&fx).await;
}

/// `payments.correct` closes the ORIGINAL settlement — its reversal +
/// replacement post in one tx, and the corrections row's `settlement_id`
/// names the REPLACEMENT. The release must still find the original's
/// close (via `original_payment_id` → the original payment's
/// settlement) or the statement double-counts: held $100 original +
/// held $80 replacement = a phantom $180 advance.
#[tokio::test]
async fn sme_corrected_payment_releases_original_advance() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("smestm-corr").await else {
        return;
    };

    // Unapplied $100 receipt — held sits in the original settlement.
    let receipt = record_receipt(
        &fx,
        "rec-c1",
        receipt_spec_at(&fx, "r-c1", "100.00000000", "USD", "2026-06-10", vec![]),
    )
    .await;
    let original_payment_id: Uuid = receipt["payment_id"].as_str().unwrap().parse().unwrap();

    // Correct to $80 — original settlement REVERSED, replacement holds
    // the $80; the mirror journal posts (residual 100 > 0) so the close
    // resolves through source (a).
    let exec = corr::correct_payment(
        &fx.harness.registry,
        &fx.owner_ctx,
        "corr-c1",
        PaymentCorrectSpec {
            original_payment_id,
            book_id: fx.book_id,
            accounting_date: d("2026-06-20"),
            reason: "amount was overstated".into(),
            evidence_id: None,
            corrected_source_ref: "r-c1-v2".into(),
            corrected_amount: Decimal::from_str("80.0000").unwrap(),
            corrected_party_id: fx.customer_id,
            corrected_funding_account_id: fx.bank_account_id,
            corrected_channel: base_types::PaymentChannel::Api,
            corrected_targets: vec![],
            corrected_beneficiary_id: None,
        },
    )
    .await
    .expect("correct command");
    committed(&exec);

    let stmt = sme::customer_statement(
        &fx.harness.registry,
        &fx.reader_ctx,
        sme::StatementSpec {
            party_id: fx.customer_id,
            from: d("2026-06-01"),
            to: d("2026-06-30"),
            book_id: Some(fx.book_id),
            currency: None,
            limit: 200,
            cursor: None,
        },
    )
    .await
    .expect("statement");
    let s = &stmt["statements"].as_array().unwrap()[0];
    let released = s["lines"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|l| l["kind"].as_str() == Some("SETTLEMENT_RELEASED"))
        .count();
    assert_eq!(released, 1, "original settlement must release: {s:?}");
    assert_eq!(
        json_dec(s, "closing_balance"),
        Decimal::from_str("-80.0000").unwrap(),
        "only the corrected $80 advance may remain held: {s}"
    );

    teardown(&fx).await;
}

/// A cursor minted under one filter is a typed FORBIDDEN under another
/// (§17.4 — the cursor pins report+filter identity).
#[tokio::test]
async fn sme_aging_cursor_rejects_wrong_filter() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("smear-cur").await else {
        return;
    };
    for (tag, due) in [
        ("c1", "2026-05-01"),
        ("c2", "2026-05-05"),
        ("c3", "2026-05-10"),
    ] {
        issued_invoice(
            &fx,
            tag,
            fx.customer_id,
            "10.00000000",
            "USD",
            "2026-06-01",
            due,
        )
        .await;
    }
    let mut spec = aging_spec(&fx, "2026-06-30");
    spec.limit = 2;
    let p1 = sme::ar_aging(&fx.harness.registry, &fx.reader_ctx, spec)
        .await
        .expect("page 1");
    let cursor = p1["page"]["next_cursor"].as_str().unwrap().to_string();

    // Same spec shape, different as_of → different fingerprint.
    let mut bad = aging_spec(&fx, "2026-07-15");
    bad.cursor = Some(cursor.clone());
    bad.limit = 2;
    let err = sme::ar_aging(&fx.harness.registry, &fx.reader_ctx, bad)
        .await
        .expect_err("cursor under a different filter must fail");
    assert_eq!(err.code(), "FORBIDDEN");
    assert!(err.reason().contains("cursor"), "{err:?}");

    // And a mangled cursor — FORBIDDEN, never a panic.
    let mut bad2 = aging_spec(&fx, "2026-06-30");
    bad2.cursor = Some("not-a-cursor".to_string());
    let err = sme::ar_aging(&fx.harness.registry, &fx.reader_ctx, bad2)
        .await
        .expect_err("malformed cursor must fail");
    assert_eq!(err.code(), "FORBIDDEN");

    teardown(&fx).await;
}

// ---------------------------------------------------------------------------
// statements — opening + Σ lines = closing across receipts/credits/refunds
// ---------------------------------------------------------------------------

/// Customer statement: invoice +120 on 06-15, receipt 40 on 06-16
/// (40 applied, no residual held… actually receipt declares 40 and
/// applies 40 → held 0), credit note 25 issued+applied on 06-17, refund
/// 10 paid out on 06-18 (claw-back on the standing receipt allocation).
///
/// position(t) = items_residual(t) − settlements_held(t):
///   opening (06-01)            = 0
///   +120.0000 document issued 06-15
///   −40.0000 receipt declared  06-16
///      0.0000 apply            06-16 (narrative)
///   −25.0000 credit declared   06-17
///      0.0000 credit apply     06-17
///   +10.0000 refund consumed   06-18
///   closing                    = 65.0000
#[tokio::test]
async fn sme_customer_statement_reconciles() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("smestm-ar").await else {
        return;
    };

    let (hid, item) = issued_invoice(
        &fx,
        "st1",
        fx.customer_id,
        "120.00000000",
        "USD",
        "2026-06-15",
        "2026-07-15",
    )
    .await;
    let receipt = record_receipt(
        &fx,
        "rcpt-st",
        receipt_spec_at(
            &fx,
            "RCT-ST",
            "40.0000",
            "USD",
            "2026-06-16",
            vec![target(item, "40.0000")],
        ),
    )
    .await;
    let cn = issued_credit_note(&fx, "st1", hid, "25.00000000").await;
    apply_credit(
        &fx,
        "ca-st",
        CreditApplySpec {
            source: CreditSource::ArCreditNote { header_id: cn },
            book_id: fx.book_id,
            targets: vec![target(item, "25.0000")],
        },
    )
    .await;
    // refund 10 — claw back part of the standing receipt allocation.
    let alloc_id: Uuid = query_value(
        &fx,
        &format!(
            "SELECT allocation_id::text AS v FROM {} WHERE open_item_id = '{item}' \
             AND kind = 'APPLY' ORDER BY seq LIMIT 1",
            fx.tenant.table("ar_allocation_events")
        ),
    )
    .await
    .unwrap()
    .parse()
    .unwrap();
    let payment_id: Uuid = receipt["payment_id"].as_str().unwrap().parse().unwrap();
    refund_apply(
        &fx,
        "rf-st",
        RefundApplySpec {
            original_payment_id: payment_id,
            book_id: fx.book_id,
            source_ref: "RF-ST".into(),
            amount: Decimal::from_str_exact("10.0000").unwrap(),
            accounting_date: d("2026-06-18"),
            evidence_id: None,
            provider_source: None,
            reason: Some("customer refund".into()),
            chargeback: false,
            clawback_allocations: vec![alloc_id],
        },
    )
    .await;

    let spec = sme::StatementSpec {
        party_id: fx.customer_id,
        from: d("2026-06-01"),
        to: d("2026-06-30"),
        book_id: Some(fx.book_id),
        currency: None,
        limit: 200,
        cursor: None,
    };
    let stmt = sme::customer_statement(&fx.harness.registry, &fx.reader_ctx, spec)
        .await
        .expect("customer statement");
    let s = &stmt["statements"].as_array().unwrap()[0];
    assert_eq!(s["currency"].as_str().unwrap(), "USD");
    assert_eq!(s["opening_balance"].as_str().unwrap(), "0.0000");

    let lines = s["lines"].as_array().unwrap();
    let kinds: Vec<&str> = lines.iter().map(|l| l["kind"].as_str().unwrap()).collect();
    assert_eq!(
        kinds,
        vec![
            "DOCUMENT_ISSUED",
            "SETTLEMENT_DECLARED",
            "ALLOCATION_APPLIED",
            "SETTLEMENT_DECLARED",
            "ALLOCATION_APPLIED",
            "ALLOCATION_REVERSED",
            "SETTLEMENT_CONSUMED",
        ],
        "{lines:?}"
    );
    // The algebraic invariant: opening + Σ line.amount = closing.
    let sum: Decimal = lines
        .iter()
        .map(|l| Decimal::from_str(l["amount"].as_str().unwrap()).unwrap())
        .sum();
    let opening = json_dec(s, "opening_balance");
    let closing = json_dec(s, "closing_balance");
    assert_eq!(opening + sum, closing);
    assert_eq!(closing, Decimal::from_str("65.0000").unwrap());

    teardown(&fx).await;
}

/// Vendor statement mirrors: bill +80 posted 06-15, payment 30 on
/// 06-16 → position −(AP credit-normal… position = items−held applies
/// the same way: the statement reads the party's net position).
#[tokio::test]
async fn sme_vendor_statement_reconciles() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("smestm-ap").await else {
        return;
    };

    let (_bill_id, _hid, _item) = posted_bill(&fx, "vs1", "80.00000000", "USD", "2026-06-15").await;
    let item: Uuid = query_value(
        &fx,
        &format!(
            "SELECT open_item_id::text AS v FROM {} LIMIT 1",
            fx.tenant.table("ap_open_items")
        ),
    )
    .await
    .unwrap()
    .parse()
    .unwrap();
    record_payment(
        &fx,
        "pay-vs",
        payment_spec_at(
            &fx,
            "PAY-VS",
            "30.0000",
            "USD",
            "2026-06-16",
            vec![target(item, "30.0000")],
        ),
    )
    .await;

    let spec = sme::StatementSpec {
        party_id: fx.vendor_id,
        from: d("2026-06-01"),
        to: d("2026-06-30"),
        book_id: Some(fx.book_id),
        currency: None,
        limit: 200,
        cursor: None,
    };
    let stmt = sme::vendor_statement(&fx.harness.registry, &fx.reader_ctx, spec)
        .await
        .expect("vendor statement");
    let s = &stmt["statements"].as_array().unwrap()[0];
    let lines = s["lines"].as_array().unwrap();
    let sum: Decimal = lines
        .iter()
        .map(|l| Decimal::from_str(l["amount"].as_str().unwrap()).unwrap())
        .sum();
    let opening = json_dec(s, "opening_balance");
    let closing = json_dec(s, "closing_balance");
    assert_eq!(opening + sum, closing);
    assert_eq!(closing, Decimal::from_str("50.0000").unwrap());

    teardown(&fx).await;
}

// ---------------------------------------------------------------------------
// control tie-out — GL vs folded subledger
// ---------------------------------------------------------------------------

/// Clean book: invoice 100 + receipt 40 + credit note 25 applied — the
/// AR control GL reads 35 (100 − 40 − 25), residuals total 35 minus the
/// fully-consumed note's held 0 → difference 0.
#[tokio::test]
async fn sme_control_tie_out_clean_book() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("smetie-clean").await else {
        return;
    };

    let (hid, item) = issued_invoice(
        &fx,
        "tie1",
        fx.customer_id,
        "100.00000000",
        "USD",
        "2026-06-10",
        "2026-07-10",
    )
    .await;
    record_receipt(
        &fx,
        "rcpt-tie",
        receipt_spec_at(
            &fx,
            "RCT-TIE",
            "40.0000",
            "USD",
            "2026-06-11",
            vec![target(item, "40.0000")],
        ),
    )
    .await;
    let cn = issued_credit_note(&fx, "tie1", hid, "25.00000000").await;
    apply_credit(
        &fx,
        "ca-tie",
        CreditApplySpec {
            source: CreditSource::ArCreditNote { header_id: cn },
            book_id: fx.book_id,
            targets: vec![target(item, "25.0000")],
        },
    )
    .await;
    // unapplied receipt 10 → advances, not control.
    record_receipt(
        &fx,
        "rcpt-unapp",
        receipt_spec_at(&fx, "RCT-UNAPP", "10.0000", "USD", "2026-06-12", vec![]),
    )
    .await;

    let out = sme::control_tie_out(
        &fx.harness.registry,
        &fx.reader_ctx,
        sme::TieOutSpec {
            as_of: d("2026-06-30"),
            book_id: Some(fx.book_id),
            currency: None,
        },
    )
    .await
    .expect("tie-out");
    let ar = out["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["side"].as_str().unwrap() == "AR")
        .expect("AR row");
    assert_eq!(ar["gl_balance"].as_str().unwrap(), "35.0000");
    assert_eq!(ar["subledger_residual"].as_str().unwrap(), "35.0000");
    assert_eq!(ar["settlement_held"].as_str().unwrap(), "0.0000");
    assert_eq!(ar["difference"].as_str().unwrap(), "0.0000");
    assert!(out["clean"].as_bool().unwrap(), "{out}");

    teardown(&fx).await;
}

/// A planted journal line on AR control with no subledger backing —
/// the tie-out must surface the difference, not reconcile it away.
#[tokio::test]
async fn sme_control_tie_out_detects_planted_imbalance() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("smetie-dirty").await else {
        return;
    };

    let (_hid, _item) = issued_invoice(
        &fx,
        "tie2",
        fx.customer_id,
        "100.00000000",
        "USD",
        "2026-06-10",
        "2026-07-10",
    )
    .await;

    // Plant an unbacked +15.0000 debit on AR control in a direct
    // journal — like a hand-posted adjustment the subledger never saw.
    let pool = fx.harness.pool_conn().await;
    let period: String = query_value(
        &fx,
        &format!(
            "SELECT id::text AS v FROM {} WHERE name = '2026-06'",
            fx.tenant.table("fiscal_periods")
        ),
    )
    .await
    .unwrap();
    let journal = Uuid::new_v4();
    pool.execute_unprepared(&format!(
        "INSERT INTO {} (id, book_id, entity_id, fiscal_period_id, head_seq, accounting_date, \
         description, source_event_id, command_id) \
         SELECT '{}', '{}', '{}', '{}'::uuid, \
                COALESCE(MAX(head_seq),0)+1, '2026-06-20', 'planted imbalance', '{}', '{}' \
         FROM {}",
        fx.tenant.table("book_journals"),
        journal,
        fx.book_id,
        fx.entity_id,
        period,
        Uuid::new_v4(),
        Uuid::new_v4(),
        fx.tenant.table("book_journals"),
    ))
    .await
    .expect("plant journal");
    pool.execute_unprepared(&format!(
        "INSERT INTO {} (id, journal_id, book_id, ordinal, account_id, account_number, \
         accounting_date, debit_amount, credit_amount, currency, functional_debit, \
         functional_credit, functional_currency, source_event_id) \
         SELECT '{}', '{}', '{}', 1, a.id, a.account_number, '2026-06-20', \
                15.0000, 0, 'USD', 15.0000, 0, 'USD', '{}' \
         FROM {} a WHERE a.account_number = '1200'",
        fx.tenant.table("book_journal_lines"),
        Uuid::new_v4(),
        journal,
        fx.book_id,
        Uuid::new_v4(),
        fx.tenant.table("chart_of_accounts"),
    ))
    .await
    .expect("plant line");

    let out = sme::control_tie_out(
        &fx.harness.registry,
        &fx.reader_ctx,
        sme::TieOutSpec {
            as_of: d("2026-06-30"),
            book_id: Some(fx.book_id),
            currency: None,
        },
    )
    .await
    .expect("tie-out");
    let ar = out["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["side"].as_str().unwrap() == "AR")
        .expect("AR row");
    assert_eq!(ar["gl_balance"].as_str().unwrap(), "115.0000");
    assert_eq!(ar["subledger_residual"].as_str().unwrap(), "100.0000");
    assert_eq!(ar["difference"].as_str().unwrap(), "15.0000");
    assert!(!out["clean"].as_bool().unwrap());

    teardown(&fx).await;
}

/// An unmapped role is a typed gap — never a name-substring substitute.
#[tokio::test]
async fn sme_control_tie_out_unmapped_role_is_typed_gap() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("smetie-gap").await else {
        return;
    };

    issued_invoice(
        &fx,
        "gap1",
        fx.customer_id,
        "20.00000000",
        "USD",
        "2026-06-10",
        "2026-07-10",
    )
    .await;

    // Remove the AR_CONTROL mapping entirely — the item keeps the
    // account stamped at issue, but the role lookup must gap.
    let pool = fx.harness.pool_conn().await;
    pool.execute_unprepared(&format!(
        "DELETE FROM {} WHERE account_role = 'AR_CONTROL'",
        fx.tenant.table("account_role_mappings")
    ))
    .await
    .expect("unmap role");

    let out = sme::control_tie_out(
        &fx.harness.registry,
        &fx.reader_ctx,
        sme::TieOutSpec {
            as_of: d("2026-06-30"),
            book_id: Some(fx.book_id),
            currency: None,
        },
    )
    .await
    .expect("tie-out still returns");
    let gaps = out["gaps"].as_array().unwrap();
    assert!(
        gaps.iter()
            .any(|g| g["role"].as_str().unwrap() == "AR_CONTROL"),
        "unmapped AR_CONTROL must surface as a typed gap: {out}"
    );
    // The stamped account still reconciles — the gap is a disclosed
    // mapping hole, not missing data.
    let ar = out["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["side"].as_str().unwrap() == "AR")
        .expect("AR row still emitted from stamped accounts");
    assert_eq!(ar["difference"].as_str().unwrap(), "0.0000");

    teardown(&fx).await;
}

// ---------------------------------------------------------------------------
// currency separation / money snapshot / snapshot pinning / authorization
// ---------------------------------------------------------------------------

/// USD and EUR rows never merge: totals stay grouped by currency.
#[tokio::test]
async fn sme_reports_never_cross_currencies() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("smefx-ccy").await else {
        return;
    };

    issued_invoice(
        &fx,
        "usd1",
        fx.customer_id,
        "100.00000000",
        "USD",
        "2026-06-10",
        "2026-06-30",
    )
    .await;

    // Issued posting kinds are functional-currency only until E01 FX
    // provenance lands, so the EUR leg is planted via the shared helper
    // (draft header + real issue journal + open item).
    plant_eur_item(&fx, "eur1", "50.00000000", "2026-06-10", "2026-06-30").await;

    let out = sme::ar_aging(
        &fx.harness.registry,
        &fx.reader_ctx,
        aging_spec(&fx, "2026-06-30"),
    )
    .await
    .expect("aging");
    let totals = out["totals"].as_array().unwrap();
    assert_eq!(totals.len(), 2, "{totals:?}");
    let usd = totals
        .iter()
        .find(|t| t["currency"].as_str() == Some("USD"))
        .unwrap();
    let eur = totals
        .iter()
        .find(|t| t["currency"].as_str() == Some("EUR"))
        .unwrap();
    assert_eq!(usd["total"].as_str().unwrap(), "100.0000");
    assert_eq!(eur["total"].as_str().unwrap(), "50.0000");

    teardown(&fx).await;
}

/// A posting that commits *after* the report's snapshot capture cannot
/// leak into any page — RaceGate synchronizes the interleave without
/// sleeps.
#[tokio::test]
async fn sme_report_snapshot_is_immune_to_concurrent_posting() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("smefx-snap").await else {
        return;
    };

    issued_invoice(
        &fx,
        "s1",
        fx.customer_id,
        "10.00000000",
        "USD",
        "2026-06-10",
        "2026-06-30",
    )
    .await;

    // Page 1 captures the snapshot; a concurrent writer commits a second
    // invoice between pages; page 2 under the cursor must see exactly
    // the first picture.
    let gate = RaceGate::new(2);

    issued_invoice(
        &fx,
        "s2",
        fx.customer_id,
        "10.00000000",
        "USD",
        "2026-06-10",
        "2026-06-30",
    )
    .await;
    issued_invoice(
        &fx,
        "s3",
        fx.customer_id,
        "10.00000000",
        "USD",
        "2026-06-10",
        "2026-06-30",
    )
    .await;

    let mut spec = aging_spec(&fx, "2026-06-30");
    spec.limit = 2;
    let p1 = sme::ar_aging(&fx.harness.registry, &fx.reader_ctx, spec.clone())
        .await
        .expect("p1");
    let cursor = p1["page"]["next_cursor"].as_str().unwrap().to_string();

    // concurrent commit after the snapshot — the writer task shares the
    // registry Arc (production fan-out shape) and the gate rendezvous
    // makes the ordering deterministic, no sleeps.
    let write_gate = gate.clone();
    let registry = fx.harness.registry.clone();
    let writer_ctx = fx.owner_ctx.clone();
    let writer_tenant = fx.tenant.clone();
    let book_id = fx.book_id;
    let party = fx.customer_id;
    let writer = tokio::spawn(async move {
        write_gate.wait().await;
        let spec = dty::DraftSpec {
            tax: Default::default(),
            kind: dty::DocumentKind::Invoice,
            party_id: party,
            book_id,
            series_id: None,
            currency: "USD".into(),
            payment_terms_id: None,
            due_date: Some(d("2026-06-30")),
            original_header_id: None,
            independent_credit_reason: None,
            doc_discount_percent: None,
            doc_discount_amount: None,
            memo: "writer".into(),
            source_channel: "API".into(),
            lines: vec![line("W", "1.00000000", "77.00000000", None)],
        };
        let exec = docs::draft_document(&registry, &writer_ctx, "d-s4", spec)
            .await
            .expect("draft");
        let r = committed(&exec);
        let hid: Uuid = r["header_id"].as_str().unwrap().parse().unwrap();
        let v = r["row_version"].as_i64().unwrap();
        let exec = docs::issue_document(
            &registry,
            &writer_ctx,
            "i-s4",
            dty::IssueSpec {
                header_id: hid,
                expected_version: v,
                series_id: None,
                book_id: Some(book_id),
                accounting_date: d("2026-06-10"),
                issue_date: None,
                approval_id: None,
                rate_version_id: None,
            },
        )
        .await
        .expect("issue");
        committed(&exec);
        let _ = writer_tenant;
    });
    // Rendezvous: page 1's snapshot is minted; the writer commits after
    // it; page 2 must still read the pinned picture.
    gate.wait().await;
    writer.await.expect("writer");

    let mut spec2 = aging_spec(&fx, "2026-06-30");
    spec2.cursor = Some(cursor);
    spec2.limit = 2;
    let p2 = sme::ar_aging(&fx.harness.registry, &fx.reader_ctx, spec2)
        .await
        .expect("p2");
    let count: usize = p1["rows"].as_array().unwrap().len() + p2["rows"].as_array().unwrap().len();
    assert_eq!(count, 3, "s4 must be invisible across the pinned snapshot");

    teardown(&fx).await;
}

/// The money snapshot projects cash/AR/AP/advances per currency with
/// source lineage; an unmapped advance role gaps the GL figure without
/// suppressing the subledger numbers.
#[tokio::test]
async fn sme_money_snapshot_projects_with_sources() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("smemoney").await else {
        return;
    };

    let (_hid, item) = issued_invoice(
        &fx,
        "m1",
        fx.customer_id,
        "100.00000000",
        "USD",
        "2026-06-10",
        "2026-07-10",
    )
    .await;
    record_receipt(
        &fx,
        "rcpt-m",
        receipt_spec_at(
            &fx,
            "RCT-M",
            "40.0000",
            "USD",
            "2026-06-12",
            vec![target(item, "40.0000")],
        ),
    )
    .await;
    record_receipt(
        &fx,
        "rcpt-m2",
        receipt_spec_at(&fx, "RCT-M2", "15.0000", "USD", "2026-06-13", vec![]),
    )
    .await;
    posted_bill(&fx, "mb1", "60.00000000", "USD", "2026-06-11").await;

    let out = sme::money_snapshot(
        &fx.harness.registry,
        &fx.reader_ctx,
        sme::MoneySnapshotSpec {
            as_of: d("2026-06-30"),
            book_id: Some(fx.book_id),
            currency: None,
        },
    )
    .await
    .expect("money snapshot");
    let figs = out["figures"].as_array().unwrap();
    let fig = |key: &str| {
        figs.iter()
            .find(|f| f["key"].as_str() == Some(key) && f["currency"].as_str() == Some("USD"))
            .unwrap_or_else(|| panic!("figure {key} missing: {figs:?}"))
    };
    // cash: 40 applied + 15 unapplied arrive at funding = 55.
    assert_eq!(fig("cash_position")["amount"].as_str().unwrap(), "55.0000");
    assert_eq!(fig("ar_outstanding")["amount"].as_str().unwrap(), "60.0000");
    assert_eq!(fig("ap_outstanding")["amount"].as_str().unwrap(), "60.0000");
    assert_eq!(
        fig("customer_advance_held")["amount"].as_str().unwrap(),
        "15.0000"
    );
    assert_eq!(
        fig("customer_advance_gl")["amount"].as_str().unwrap(),
        "15.0000"
    );
    // every figure names its basis — FIN-013.
    for f in figs {
        assert!(f["source"]["basis"].is_string(), "{f:?}");
    }
    assert_eq!(out["gaps"].as_array().unwrap().len(), 0, "{out}");

    // Unmapped CUSTOMER_ADVANCE → typed gap; subledger figures stay.
    let pool = fx.harness.pool_conn().await;
    pool.execute_unprepared(&format!(
        "DELETE FROM {} WHERE account_role = 'CUSTOMER_ADVANCE'",
        fx.tenant.table("account_role_mappings")
    ))
    .await
    .expect("unmap advance");
    let out2 = sme::money_snapshot(
        &fx.harness.registry,
        &fx.reader_ctx,
        sme::MoneySnapshotSpec {
            as_of: d("2026-06-30"),
            book_id: Some(fx.book_id),
            currency: None,
        },
    )
    .await
    .expect("money snapshot with gap");
    assert!(
        out2["gaps"]
            .as_array()
            .unwrap()
            .iter()
            .any(|g| g["role"].as_str() == Some("CUSTOMER_ADVANCE")),
        "{out2}"
    );

    teardown(&fx).await;
}

/// Reads require `party:read` — a user with no scopes is FORBIDDEN on
/// every report.
#[tokio::test]
async fn sme_reports_require_capability() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("smedeny").await else {
        return;
    };
    // A user whose membership grants no ledger scopes resolves but
    // carries no capabilities. `entity_memberships` rows mirror
    // tenant_assignments at fixture-map time, so the late member needs
    // a direct mirror insert.
    let noone = Uuid::new_v4();
    catalog_insert_user(&fx.harness, noone).await;
    fx.harness
        .registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.entity_memberships \
             (entity_id,user_id,role,granted_scopes) \
             VALUES ('{}','{}','EXTERNAL_AUDITOR','{{}}'::text[])",
            fx.entity_id, noone
        ))
        .await
        .unwrap();
    let ctx = resolve(&fx.harness, &fx.tenant, &noone, fx.entity_id, fx.book_id).await;

    let err = sme::ar_aging(&fx.harness.registry, &ctx, aging_spec(&fx, "2026-06-30"))
        .await
        .expect_err("no capability → FORBIDDEN");
    assert_eq!(err.code(), "FORBIDDEN");
    assert_eq!(err.reason(), "capability:party:read");

    teardown(&fx).await;
}

// ---------------------------------------------------------------------------
// review-round regression proofs — page-replay, cursor hygiene, scope
// ---------------------------------------------------------------------------

/// A document posted exactly on `from` is an in-range line, never part
/// of the opening balance — the range is [from, to] inclusive and the
/// opening folds strictly before `from`.
#[tokio::test]
async fn sme_statement_includes_from_day_lines() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("smestm-fd").await else {
        return;
    };

    issued_invoice(
        &fx,
        "fd1",
        fx.customer_id,
        "80.00000000",
        "USD",
        "2026-06-15",
        "2026-07-15",
    )
    .await;

    let spec = sme::StatementSpec {
        party_id: fx.customer_id,
        from: d("2026-06-15"),
        to: d("2026-06-30"),
        book_id: Some(fx.book_id),
        currency: None,
        limit: 200,
        cursor: None,
    };
    let stmt = sme::customer_statement(&fx.harness.registry, &fx.reader_ctx, spec)
        .await
        .expect("statement");
    let s = &stmt["statements"].as_array().unwrap()[0];
    assert_eq!(s["opening_balance"].as_str().unwrap(), "0.0000");
    let kinds: Vec<&str> = s["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["kind"].as_str().unwrap())
        .collect();
    assert_eq!(
        kinds,
        vec!["DOCUMENT_ISSUED"],
        "from-day document must materialize as a line: {:?}",
        s["lines"]
    );
    assert_eq!(
        json_dec(s, "closing_balance"),
        Decimal::from_str("80.0000").unwrap()
    );

    teardown(&fx).await;
}

/// One merged cursor walks every (book, currency) stream — a page whose
/// last emitted line is a same-day allocation in the USD group must not
/// strand the EUR stream or duplicate the USD tail.
#[tokio::test]
async fn sme_statement_pages_across_groups_and_ranks() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("smestm-mix").await else {
        return;
    };

    let (_hid, item) = issued_invoice(
        &fx,
        "mx1",
        fx.customer_id,
        "10.00000000",
        "USD",
        "2026-06-10",
        "2026-07-10",
    )
    .await;
    record_receipt(
        &fx,
        "rcpt-mx",
        receipt_spec_at(
            &fx,
            "RCT-MX",
            "4.0000",
            "USD",
            "2026-06-10",
            vec![target(item, "4.0000")],
        ),
    )
    .await;
    plant_eur_item(&fx, "mxe", "7.00000000", "2026-06-10", "2026-07-10").await;

    // Page size 1 forces every kind-boundary through the cursor —
    // document (rank 0), settlement declare (1), apply (2), the planted
    // EUR document (0, own group). Expect 4 lines across pages.
    let mut cursor: Option<String> = None;
    let mut seen: Vec<String> = Vec::new();
    let mut statements_seen: Vec<String> = Vec::new();
    for _ in 0..8 {
        let spec = sme::StatementSpec {
            party_id: fx.customer_id,
            from: d("2026-06-01"),
            to: d("2026-06-30"),
            book_id: Some(fx.book_id),
            currency: None,
            limit: 1,
            cursor,
        };
        let stmt = sme::customer_statement(&fx.harness.registry, &fx.reader_ctx, spec)
            .await
            .expect("statement page");
        for s in stmt["statements"].as_array().unwrap() {
            let ccy = s["currency"].as_str().unwrap();
            for l in s["lines"].as_array().unwrap() {
                seen.push(format!("{ccy}:{}", l["kind"].as_str().unwrap()));
            }
            if !statements_seen.contains(&ccy.to_string()) {
                statements_seen.push(ccy.to_string());
            }
        }
        match stmt["page"]["next_cursor"].as_str() {
            Some(c) => cursor = Some(c.to_string()),
            None => break,
        }
    }
    seen.sort();
    assert_eq!(
        seen,
        vec![
            "EUR:DOCUMENT_ISSUED".to_string(),
            "USD:ALLOCATION_APPLIED".to_string(),
            "USD:DOCUMENT_ISSUED".to_string(),
            "USD:SETTLEMENT_DECLARED".to_string(),
        ],
        "merged walk must emit each line exactly once: {seen:?}"
    );
    assert_eq!(
        seen.iter().collect::<std::collections::HashSet<_>>().len(),
        4
    );

    teardown(&fx).await;
}

/// Mutable-table replay: `ar_open_items` rows are UPDATEd by every
/// allocation — a post-snapshot UPDATE supersedes the row version the
/// cursor saw, and page 2+ must still reproduce the snapshot's set
/// (existence is proven through the append-only issue journal, not the
/// row's xmin).
#[tokio::test]
async fn sme_aging_replay_survives_item_updates() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("smear-upd").await else {
        return;
    };

    let mut ids = Vec::new();
    for (tag, due) in [
        ("u1", "2026-05-01"),
        ("u2", "2026-05-05"),
        ("u3", "2026-05-10"),
    ] {
        let (_, item) = issued_invoice(
            &fx,
            tag,
            fx.customer_id,
            "10.00000000",
            "USD",
            "2026-06-01",
            due,
        )
        .await;
        ids.push(item);
    }

    let mut spec = aging_spec(&fx, "2026-06-30");
    spec.limit = 1;
    let p1 = sme::ar_aging(&fx.harness.registry, &fx.reader_ctx, spec.clone())
        .await
        .expect("page 1");
    assert_eq!(p1["rows"].as_array().unwrap().len(), 1);
    let cursor = p1["page"]["next_cursor"].as_str().unwrap().to_string();

    // Supersede every open-item version — a concurrent writer between
    // pages (the guard trigger requires the row_version increment). A
    // naive xmin-bound replay would see these rows vanish.
    let pool = fx.harness.pool_conn().await;
    pool.execute_unprepared(&format!(
        "UPDATE {} SET allocated_total = allocated_total, \
         row_version = row_version + 1, updated_at = now()",
        fx.tenant.table("ar_open_items")
    ))
    .await
    .expect("supersede items");

    let mut spec2 = aging_spec(&fx, "2026-06-30");
    spec2.cursor = Some(cursor);
    spec2.limit = 1;
    let p2 = sme::ar_aging(&fx.harness.registry, &fx.reader_ctx, spec2)
        .await
        .expect("page 2 replays under the snapshot");
    let seen_p2: Vec<String> = p2["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["open_item_id"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(
        seen_p2.len(),
        1,
        "page 2 must emit the next item even after the UPDATE supersede"
    );
    let cursor2 = p2["page"]["next_cursor"].as_str().unwrap().to_string();
    let mut spec3 = aging_spec(&fx, "2026-06-30");
    spec3.cursor = Some(cursor2);
    spec3.limit = 1;
    let p3 = sme::ar_aging(&fx.harness.registry, &fx.reader_ctx, spec3)
        .await
        .expect("page 3");
    let total: usize =
        p1["rows"].as_array().unwrap().len() + seen_p2.len() + p3["rows"].as_array().unwrap().len();
    assert_eq!(
        total, 3,
        "superseded versions still replay deterministically"
    );
    assert!(!p3["page"]["has_more"].as_bool().unwrap());

    teardown(&fx).await;
}

/// Field-tampered cursors fail closed: empty key, negative offset, or a
/// control char in the key are `cursor_malformed`, never a panic or a
/// storage error.
#[tokio::test]
async fn sme_cursor_rejects_tampered_fields() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("smear-tmp").await else {
        return;
    };

    for (tag, due) in [("t1", "2026-05-01"), ("t2", "2026-05-05")] {
        issued_invoice(
            &fx,
            tag,
            fx.customer_id,
            "10.00000000",
            "USD",
            "2026-06-01",
            due,
        )
        .await;
    }
    let mut spec = aging_spec(&fx, "2026-06-30");
    spec.limit = 1;
    let p1 = sme::ar_aging(&fx.harness.registry, &fx.reader_ctx, spec)
        .await
        .expect("page 1");
    let cursor = p1["page"]["next_cursor"].as_str().unwrap().to_string();
    let tok = sme::types::cursor::decode(&cursor).expect("minted cursor decodes");

    for (label, mutate) in [
        (
            "empty key",
            Box::new(|t: &mut sme::types::CursorToken| t.last_key.clear())
                as Box<dyn Fn(&mut sme::types::CursorToken)>,
        ),
        (
            "negative offset",
            Box::new(|t: &mut sme::types::CursorToken| t.offset_hint = -3)
                as Box<dyn Fn(&mut sme::types::CursorToken)>,
        ),
        (
            "control char in key",
            Box::new(|t: &mut sme::types::CursorToken| t.last_key.push('\u{0001}'))
                as Box<dyn Fn(&mut sme::types::CursorToken)>,
        ),
    ] {
        let mut tampered = tok.clone();
        mutate(&mut tampered);
        let mut bad = aging_spec(&fx, "2026-06-30");
        bad.limit = 1;
        bad.cursor = Some(sme::types::cursor::encode(&tampered));
        let err = sme::ar_aging(&fx.harness.registry, &fx.reader_ctx, bad)
            .await
            .expect_err("tampered cursor must fail closed");
        assert_eq!(err.code(), "FORBIDDEN", "{label}");
        assert!(err.reason().contains("cursor"), "{label}: {err:?}");
    }

    teardown(&fx).await;
}

/// A book-bound context cannot widen its scope through the spec: naming
/// a different book is FORBIDDEN, never silently swapped.
#[tokio::test]
async fn sme_reports_book_scope_cannot_be_broadened() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("smescope").await else {
        return;
    };

    let mut spec = aging_spec(&fx, "2026-06-30");
    spec.book_id = Some(Uuid::new_v4());
    let err = sme::ar_aging(&fx.harness.registry, &fx.reader_ctx, spec)
        .await
        .expect_err("spec.book_id ≠ bound book must be FORBIDDEN");
    assert_eq!(err.code(), "FORBIDDEN");
    assert_eq!(err.reason(), "book_scope_mismatch");

    teardown(&fx).await;
}

/// A note settlement's held residue lands on the account its issue
/// journal actually booked — a remapped control account still reconciles
/// because the tie-out widens its universe from the journal legs.
#[tokio::test]
async fn sme_control_tie_out_follows_note_journal_account() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("smetie-note").await else {
        return;
    };

    // Invoice on the seeded AR control (1200), then remap the role to a
    // second account and issue an unapplied credit note — its journal
    // credits the NEW account, which never stamped an item.
    let (_hid, _item) = issued_invoice(
        &fx,
        "n1",
        fx.customer_id,
        "100.00000000",
        "USD",
        "2026-06-10",
        "2026-07-10",
    )
    .await;
    let pool = fx.harness.pool_conn().await;
    pool.execute_unprepared(&format!(
        "INSERT INTO {} (account_number, account_name, account_type, current_balance, is_active) \
         VALUES ('1299','AR control (remapped)','ASSET',0,true)",
        fx.tenant.table("chart_of_accounts")
    ))
    .await
    .expect("seed remapped account");
    pool.execute_unprepared(&format!(
        "UPDATE {} m SET account_id = (SELECT id FROM {} WHERE account_number = '1299') \
         WHERE m.account_role = 'AR_CONTROL'",
        fx.tenant.table("account_role_mappings"),
        fx.tenant.table("chart_of_accounts"),
    ))
    .await
    .expect("remap ar control");
    let cn = issued_credit_note(&fx, "n1", _hid, "25.00000000").await;
    let _ = cn;

    let out = sme::control_tie_out(
        &fx.harness.registry,
        &fx.reader_ctx,
        sme::TieOutSpec {
            as_of: d("2026-06-30"),
            book_id: Some(fx.book_id),
            currency: None,
        },
    )
    .await
    .expect("tie-out");
    let rows = out["rows"].as_array().unwrap();
    let remapped = rows
        .iter()
        .find(|r| r["account_number"].as_str() == Some("1299"))
        .expect("note-stamped account must appear: {rows:?}");
    assert_eq!(remapped["gl_balance"].as_str().unwrap(), "-25.0000");
    assert_eq!(remapped["settlement_held"].as_str().unwrap(), "25.0000");
    assert_eq!(remapped["difference"].as_str().unwrap(), "0.0000");
    assert!(out["clean"].as_bool().unwrap(), "{out}");

    teardown(&fx).await;
}

/// A credit note whose journal posts after the cutoff must not hold
/// residue in the as-of tie-out — `held_at` is cutoff-guarded by the
/// settlement's own accounting_date.
#[tokio::test]
async fn sme_control_tie_out_excludes_future_dated_notes() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("smetie-fut").await else {
        return;
    };

    let (_hid, _item) = issued_invoice(
        &fx,
        "f1",
        fx.customer_id,
        "100.00000000",
        "USD",
        "2026-06-10",
        "2026-07-10",
    )
    .await;
    // Future-dated note: draft now, issue at 07-15 (post-cutoff).
    let (cn_h, cn_v) = draft(
        &fx,
        "d-cn-fut",
        dty::DraftSpec {
            tax: Default::default(),
            kind: dty::DocumentKind::CreditNote,
            party_id: fx.customer_id,
            book_id: fx.book_id,
            series_id: None,
            currency: "USD".into(),
            payment_terms_id: Some(fx.terms_id),
            due_date: None,
            original_header_id: Some(_hid),
            independent_credit_reason: None,
            doc_discount_percent: None,
            doc_discount_amount: None,
            memo: "future cn".into(),
            source_channel: "API".into(),
            lines: vec![line("Credit", "1.00000000", "30.00000000", None)],
        },
    )
    .await;
    issue_at(&fx, "i-cn-fut", cn_h, cn_v, "2026-07-15").await;

    let out = sme::control_tie_out(
        &fx.harness.registry,
        &fx.reader_ctx,
        sme::TieOutSpec {
            as_of: d("2026-06-30"),
            book_id: Some(fx.book_id),
            currency: None,
        },
    )
    .await
    .expect("tie-out");
    let ar = out["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["side"].as_str().unwrap() == "AR")
        .expect("AR row");
    assert_eq!(ar["gl_balance"].as_str().unwrap(), "100.0000");
    assert_eq!(ar["settlement_held"].as_str().unwrap(), "0.0000");
    assert_eq!(ar["difference"].as_str().unwrap(), "0.0000");
    assert!(out["clean"].as_bool().unwrap(), "{out}");

    teardown(&fx).await;
}

/// Journal-free close: a settlement whose residual is fully drained
/// before `payments.reverse` skips the mirror journal, so the
/// corrections row carries `journal_id NULL` — the release is then
/// dated by the corrections row itself (`created_at`, the only true
/// close instant — never inferred from earlier companion activity),
/// the residual leaves `customer_advance_held`, and the statement
/// still emits the `SETTLEMENT_RELEASED` line + reconciles.
#[tokio::test]
async fn sme_releases_survive_journal_free_close() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("smemoney-rev").await else {
        return;
    };

    let (_hid, item) = issued_invoice(
        &fx,
        "jr1",
        fx.customer_id,
        "100.00000000",
        "USD",
        "2026-06-10",
        "2026-07-10",
    )
    .await;
    let receipt = record_receipt(
        &fx,
        "rcpt-jr",
        receipt_spec_at(
            &fx,
            "RCT-JR",
            "40.0000",
            "USD",
            "2026-06-12",
            vec![target(item, "40.0000")],
        ),
    )
    .await;
    let payment_id: Uuid = receipt["payment_id"].as_str().unwrap().parse().unwrap();
    let alloc_id: Uuid = query_value(
        &fx,
        &format!(
            "SELECT allocation_id::text AS v FROM {} WHERE open_item_id = '{item}' \
             AND kind = 'APPLY'",
            fx.tenant.table("ar_allocation_events")
        ),
    )
    .await
    .unwrap()
    .parse()
    .unwrap();

    // Unapply (frees residual 40), refund the parked cash out (consumes
    // it), then reverse the payment — nothing is left to mirror, so the
    // close is journal-free.
    let exec = base_service::reverse_allocation(
        &fx.harness.registry,
        &fx.owner_ctx,
        "unapp-jr",
        base_types::ReverseSpec {
            allocation_id: alloc_id,
            book_id: fx.book_id,
            accounting_date: d("2026-06-18"),
        },
    )
    .await
    .expect("reverse allocation");
    committed(&exec);
    let exec = base_service::record_refund(
        &fx.harness.registry,
        &fx.owner_ctx,
        "rf-jr",
        base_types::RefundSpec {
            original_payment_id: payment_id,
            book_id: fx.book_id,
            source_ref: "RF-JR".into(),
            amount: Decimal::from_str_exact("40.0000").unwrap(),
            accounting_date: d("2026-06-19"),
            evidence_id: None,
            reason: Some("returned".into()),
        },
    )
    .await
    .expect("refund command");
    committed(&exec);
    let exec = corr::reverse_payment(
        &fx.harness.registry,
        &fx.owner_ctx,
        "rev-jr",
        PaymentReverseSpec {
            payment_id,
            book_id: fx.book_id,
            accounting_date: d("2026-06-25"),
            reason: Some("recorded in error".into()),
            evidence_id: None,
        },
    )
    .await
    .expect("reverse command");
    let rr = committed(&exec);
    assert!(
        rr["mirror_journal_id"].is_null(),
        "drained residual must close journal-free: {rr}"
    );

    // The money snapshot must not retain the released residual.
    let out = sme::money_snapshot(
        &fx.harness.registry,
        &fx.reader_ctx,
        sme::MoneySnapshotSpec {
            as_of: d("2026-06-30"),
            book_id: Some(fx.book_id),
            currency: None,
        },
    )
    .await
    .expect("money snapshot");
    let figs = out["figures"].as_array().unwrap();
    let fig = |key: &str| {
        figs.iter()
            .find(|f| f["key"].as_str() == Some(key) && f["currency"].as_str() == Some("USD"))
            .unwrap_or_else(|| panic!("figure {key} missing: {figs:?}"))
    };
    assert_eq!(
        fig("customer_advance_held")["amount"].as_str().unwrap(),
        "0.0000",
        "released residual must not stay held: {out}"
    );
    assert_eq!(
        fig("ar_outstanding")["amount"].as_str().unwrap(),
        "100.0000"
    );

    // And the statement carries the release — dated by the corrections
    // row's `created_at` (today), never by earlier companions.
    let spec = sme::StatementSpec {
        party_id: fx.customer_id,
        from: d("2026-06-01"),
        to: d("2099-12-31"),
        book_id: Some(fx.book_id),
        currency: None,
        limit: 200,
        cursor: None,
    };
    let stmt = sme::customer_statement(&fx.harness.registry, &fx.reader_ctx, spec)
        .await
        .expect("statement");
    let s = &stmt["statements"].as_array().unwrap()[0];
    let lines = s["lines"].as_array().unwrap();
    assert!(
        lines
            .iter()
            .any(|l| l["kind"].as_str() == Some("SETTLEMENT_RELEASED")),
        "journal-free close must still emit the release line: {lines:?}"
    );
    let sum: Decimal = lines
        .iter()
        .map(|l| Decimal::from_str(l["amount"].as_str().unwrap()).unwrap())
        .sum();
    assert_eq!(
        json_dec(s, "opening_balance") + sum,
        json_dec(s, "closing_balance")
    );

    teardown(&fx).await;
}
