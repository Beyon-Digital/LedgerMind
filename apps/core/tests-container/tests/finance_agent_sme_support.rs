//! Shared fixture + drivers for the A02 SME copilot-tool lane tests
//! (`finance_agent_sme.rs` proofs, `finance_agent_sme_evals.rs` matrix).
//!
//! Consumers (`finance_agent_sme.rs`, `finance_agent_sme_evals.rs`)
//! `#[path]`-include both this file (the fixture) and
//! `apps/core/src/finance/copilot/sme/` byte-for-byte at their own
//! crate roots — the crate-path shims live in each consuming file so
//! the included module's `crate::finance::*` resolves exactly as it
//! will once the controller applies `pub mod sme;` under
//! `finance::copilot` (see `docs/finance-os/proposals/A02/registration.md`).
//!
//! The fixture seeds the full lane the tools surface: catalog + tenant
//! DDLs, fiscal year/periods, chart + role mappings + tax, parties +
//! terms + document series, one issued invoice (AR open item), one
//! posted bill (AP open item + bill event journal), one recorded
//! advance receipt, a bank account + statement import, a recon session,
//! and generated PROPOSED matches — all through the real domain
//! services, never planted rows.

#![allow(dead_code)]

mod common;
mod finance_harness;

/// K01's tenant DDL — `banking::ddl` is private in core_lib, so the
/// support crate includes the module file directly (same technique as
/// `finance_bank_import.rs` / `finance_reconciliation.rs`).
#[allow(dead_code)]
#[path = "../../src/finance/banking/ddl.rs"]
pub mod banking_ddl;

use std::collections::BTreeSet;

use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, Statement};
use serde_json::json;
use uuid::Uuid;

use core_lib::finance::banking::service as bank;
use core_lib::finance::banking::types as bty;
use core_lib::finance::commands::uow::Execution;
use core_lib::finance::commercial::documents::service as docs;
use core_lib::finance::commercial::documents::types as dty;
use core_lib::finance::jobs::ClaimSpec;
use core_lib::finance::payables::service as bills;
use core_lib::finance::payables::types as pty;
use core_lib::finance::reconciliation::engine::policy::TolerancePolicy;
use core_lib::finance::reconciliation::engine::types::MatchRule;
use core_lib::finance::reconciliation::service::api as recon;
use core_lib::finance::reconciliation::service::types as rty;
use core_lib::finance::settlements::service as payments;
use core_lib::finance::settlements::types as sty;
use core_lib::finance::{authorization, context, identity};
use core_lib::workspaces::OWNER_SCOPES;
use finance_harness::fixtures::{FinanceHarness, TenantFixture};

pub fn skip() -> bool {
    common::docker_tests_disabled()
}

const POST_DATE: &str = "2026-06-15";
const BILL_DATE: &str = "2026-06-16";
const RECEIPT_DATE: &str = "2026-06-20";
const AR_CONTROL: &str = "1200";
const AP_CONTROL: &str = "2100";
const REVENUE: &str = "4000";
const EXPENSE: &str = "5000";
const TAX_PAYABLE: &str = "2300";
const TAX_RECEIVABLE: &str = "1400";
const CUSTOMER_ADVANCE: &str = "2200";
const VENDOR_ADVANCE: &str = "1500";

/// The copilot principal's perimeter scopes — service-principal memberships
/// resolve as role `DATA_ENTRY` (directory.rs), so these scope tokens are
/// what gates effective capabilities: `ledger:read`+`ledger:write`+`media:write`
/// yield the full DATA_ENTRY set (party:read/write, invoice/bill:draft,
/// payment:record/prepare, bank:import/match, evidence:*, report:export).
/// Correction capabilities (`invoice:correct`/`bill:approve`) are never
/// held by a service principal — previews only PROPOSE; the bound approval
/// names the capability the approver must hold.
pub const COPILOT_CAPS: &[&str] = &["ledger:read", "ledger:write", "media:write"];
/// The reduced principal — read-side scopes only, so write/preview tools
/// fail closed while reads still resolve.
pub const READONLY_CAPS: &[&str] = &["ledger:read"];

// ---------------------------------------------------------------------------
// fixture
// ---------------------------------------------------------------------------

pub struct Fx {
    pub harness: FinanceHarness,
    pub tenant: TenantFixture,
    pub entity_id: Uuid,
    pub book_id: Uuid,
    pub customer_id: Uuid,
    pub vendor_id: Uuid,
    pub terms_id: Uuid,
    /// The chart account the money moves through (`funding_account_id`).
    pub bank_gl_id: Uuid,
    /// The K01 bank account (import/session scope).
    pub bank_account_id: Uuid,
    pub owner_ctx: authorization::ResolvedExecutionContext,
    /// The approving principal for the bill lifecycle.
    pub approver_ctx: authorization::ResolvedExecutionContext,
    /// Full-capability copilot principal, entity+book bound.
    pub copilot_ctx: authorization::ResolvedExecutionContext,
    /// Read-only copilot principal — the injection-wall probe.
    pub readonly_ctx: authorization::ResolvedExecutionContext,
    /// Issued invoice (header, open item) — 120.0000 USD AR.
    pub invoice_header: Uuid,
    pub invoice_item: Uuid,
    /// Posted bill (bill, header, open item) — 200.0000 USD AP.
    pub bill_id: Uuid,
    pub bill_header: Uuid,
    pub bill_item: Uuid,
    /// The recorded advance receipt (25.0000 USD, unapplied).
    pub payment_id: Uuid,
    /// A DRAFT document — the `state_unexpected` probe.
    pub draft_header: Uuid,
    /// The recon session bound to the statement window.
    pub session_id: Uuid,
}

pub async fn fixture(label: &str) -> Option<Fx> {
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
    // The copilot service principals — one full-capability, one
    // read-only (the §16 injection-wall probe).
    let copilot_full = identity::register_service_principal(
        &harness.registry,
        owner,
        mapped.entity_id,
        "copilot-sme-full",
        &COPILOT_CAPS
            .iter()
            .map(|s| s.to_string())
            .collect::<Vec<_>>(),
        "vault://copilot/a02-full",
        None,
    )
    .await
    .expect("register copilot full");
    let copilot_ro = identity::register_service_principal(
        &harness.registry,
        owner,
        mapped.entity_id,
        "copilot-sme-readonly",
        &READONLY_CAPS
            .iter()
            .map(|s| s.to_string())
            .collect::<Vec<_>>(),
        "vault://copilot/a02-ro",
        None,
    )
    .await
    .expect("register copilot readonly");

    let ht = harness.begin_tx(&tenant).await;
    let book = context::provision_primary_book(&ht.tx, mapped.entity_id, "GL", "General ledger")
        .await
        .expect("primary book");
    for ddl in [
        core_lib::finance::commands::ddl::TENANT_DDL,
        // principal_kind widening — 'SERVICE_PRINCIPAL' is 17 chars.
        core_lib::finance::migration::ddl::TENANT_DDL,
        core_lib::finance::jobs::ddl::JOBS_TENANT_DDL,
        core_lib::finance::evidence::ddl::TENANT_DDL,
        core_lib::finance::workflow::ddl::WORKFLOW_TENANT_DDL,
        core_lib::finance::commercial::master_data::TENANT_DDL,
        core_lib::finance::posting::ddl::TENANT_DDL,
        core_lib::finance::commercial::documents::ddl::TENANT_DDL,
        core_lib::finance::receivables::ddl::TENANT_DDL,
        core_lib::finance::payables::ddl::TENANT_DDL,
        core_lib::finance::settlements::ddl::TENANT_DDL,
        banking_ddl::TENANT_DDL,
        core_lib::finance::reconciliation::service::ddl::TENANT_DDL,
    ] {
        ht.exec(ddl).await.expect("tenant ddl");
    }
    // Evidence `*_by_kind` VARCHAR(16) → 24 (SERVICE_PRINCIPAL) — the
    // same widening the A01 lane's proposal carries.
    ht.exec(
        "ALTER TABLE evidence_objects ALTER COLUMN created_by_kind TYPE VARCHAR(24);\n\
         ALTER TABLE evidence_versions ALTER COLUMN created_by_kind TYPE VARCHAR(24);\n\
         ALTER TABLE evidence_links ALTER COLUMN asserted_by_kind TYPE VARCHAR(24);\n\
         ALTER TABLE evidence_links ALTER COLUMN verified_by_kind TYPE VARCHAR(24);\n\
         ALTER TABLE extraction_runs ALTER COLUMN reviewed_by_kind TYPE VARCHAR(24);\n\
         ALTER TABLE extraction_runs ALTER COLUMN created_by_kind TYPE VARCHAR(24);",
    )
    .await
    .expect("evidence principal-kind widening");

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
        pool.execute_unprepared(&format!(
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
            correlation_id: Some("corr-a02".into()),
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
            correlation_id: Some("corr-a02-approver".into()),
            causation_id: None,
        },
    )
    .await
    .expect("approver ctx");
    let copilot_ctx = authorization::resolve_worker(
        &harness.registry,
        copilot_full.id,
        tenant.tenant_id,
        &authorization::RequestSelection {
            entity_id: Some(mapped.entity_id),
            book_id: Some(book.id),
            correlation_id: Some("copilot-a02".into()),
            causation_id: None,
        },
    )
    .await
    .expect("copilot ctx");
    let readonly_ctx = authorization::resolve_worker(
        &harness.registry,
        copilot_ro.id,
        tenant.tenant_id,
        &authorization::RequestSelection {
            entity_id: Some(mapped.entity_id),
            book_id: Some(book.id),
            correlation_id: Some("copilot-a02-ro".into()),
            causation_id: None,
        },
    )
    .await
    .expect("readonly ctx");

    // Active series for every document kind the fixture/issues tests touch.
    for (kind, code) in [
        (dty::DocumentKind::Invoice, "INV"),
        (dty::DocumentKind::CreditNote, "CN"),
        (dty::DocumentKind::Bill, "BILL"),
        (dty::DocumentKind::DebitNote, "DN"),
        (dty::DocumentKind::Quote, "QTE"),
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

    // The bank account + statement import + recon session (K01/K03 real
    // flow — imports go through the worker, never planted rows).
    let bank_account_id = open_bank_account(&harness, &owner_ctx, "acct-a02", bank_gl_id).await;
    stage_and_drive(&harness, &tenant, &owner_ctx, "import-a02", bank_account_id).await;
    let session = open_session(&harness, &owner_ctx, "sess-a02", bank_account_id).await;

    Some(Fx {
        harness,
        tenant,
        entity_id: mapped.entity_id,
        book_id: book.id,
        customer_id,
        vendor_id,
        terms_id,
        bank_gl_id,
        bank_account_id,
        owner_ctx,
        approver_ctx,
        copilot_ctx,
        readonly_ctx,
        invoice_header: Uuid::nil(),
        invoice_item: Uuid::nil(),
        bill_id: Uuid::nil(),
        bill_header: Uuid::nil(),
        bill_item: Uuid::nil(),
        payment_id: Uuid::nil(),
        draft_header: Uuid::nil(),
        session_id: session,
    })
}

/// Seed the domain state every proof reads through the tools:
///   * issued invoice INV-A02 120.0000 USD (AR open item)
///   * posted bill BILL-A02 200.0000 USD (AP open item + event journal)
///   * recorded advance receipt 25.0000 USD (unapplied)
///   * a still-DRAFT invoice (the `state_unexpected` probe)
///   * generated PROPOSED recon matches (invoice ↔ +120.00 bank line)
pub async fn seed_domain(fx: &mut Fx) {
    let (inv_h, inv_i) = issued_invoice(
        fx,
        "inv",
        fx.customer_id,
        "120.0000",
        "USD",
        POST_DATE,
        "2026-07-15",
    )
    .await;
    fx.invoice_header = inv_h;
    fx.invoice_item = inv_i;
    let (bill_id, bill_h, bill_i) = posted_bill(
        fx,
        "bill",
        "200.0000",
        "USD",
        BILL_DATE,
        &fx.approver_ctx.clone(),
    )
    .await;
    fx.bill_id = bill_id;
    fx.bill_header = bill_h;
    fx.bill_item = bill_i;
    fx.payment_id = record_advance_receipt(fx, "adv", "25.0000", RECEIPT_DATE).await;
    fx.draft_header = draft_only_invoice(fx, "draft").await;
    generate_matches(fx, "gen-a02", fx.session_id).await;
}

async fn catalog_insert_user(h: &FinanceHarness, user: Uuid) {
    h.registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.users (id,email,password_hash,first_name,last_name) \
             VALUES ('{user}','{user}@a02.test','!external-auth','','') \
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

// ---------------------------------------------------------------------------
// Domain drivers — real commands, committed receipts asserted
// ---------------------------------------------------------------------------

pub async fn query_value(fx: &Fx, sql: &str) -> Option<String> {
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

pub async fn count_where(fx: &Fx, table: &str, w: &str) -> i64 {
    query_value(
        fx,
        &format!(
            "SELECT COUNT(*)::text AS v FROM {} {w}",
            fx.tenant.table(table)
        ),
    )
    .await
    .expect("count")
    .parse()
    .unwrap()
}

pub fn committed(exec: &Execution) -> serde_json::Value {
    let receipt = match exec {
        Execution::Committed { receipt, .. } | Execution::Replay { receipt, .. } => receipt,
    };
    let came_to = (receipt.state.as_str(), receipt.error_code.as_deref());
    assert_eq!(came_to, ("SUCCEEDED", None));
    receipt.result.clone().expect("result json")
}

fn d(s: &str) -> context::AccountingDate {
    context::AccountingDate::parse(s).unwrap()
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
        tax_code: tax.map(|t| t.into()),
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

/// Issued invoice — returns (header_id, open_item_id).
pub async fn issued_invoice(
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

/// Posted bill — returns (bill_id, header_id, open_item_id).
pub async fn posted_bill(
    fx: &Fx,
    tag: &str,
    amount: &str,
    currency: &str,
    posted: &str,
    approver_ctx: &authorization::ResolvedExecutionContext,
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
    let exec = bills::register_bill(
        &fx.harness.registry,
        &fx.owner_ctx,
        &format!("r-{tag}"),
        pty::RegisterSpec {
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
    let exec = bills::submit_bill(
        &fx.harness.registry,
        &fx.owner_ctx,
        &format!("s-{tag}"),
        pty::SubmitSpec {
            bill_id,
            accounting_date: d(posted),
        },
    )
    .await
    .expect("submit bill");
    committed(&exec);
    let exec = bills::decide_bill(
        &fx.harness.registry,
        approver_ctx,
        &format!("a-{tag}"),
        pty::DecideSpec {
            bill_id,
            decision: "APPROVE".into(),
            reason: None,
        },
    )
    .await
    .expect("decide bill");
    committed(&exec);
    let exec = bills::post_bill(
        &fx.harness.registry,
        &fx.owner_ctx,
        &format!("p-{tag}"),
        pty::PostSpec {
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

/// Recorded receipt (advance — untargeted) — returns payment_id.
pub async fn record_advance_receipt(fx: &Fx, tag: &str, amount: &str, day: &str) -> Uuid {
    let exec = payments::record_receipt(
        &fx.harness.registry,
        &fx.owner_ctx,
        &format!("rc-{tag}"),
        sty::RecordSpec {
            source_ref: format!("SR-{tag}"),
            amount: Decimal::from_str_exact(amount).unwrap(),
            currency: "USD".into(),
            party_id: fx.customer_id,
            book_id: fx.book_id,
            funding_account_id: fx.bank_gl_id,
            accounting_date: d(day),
            channel: sty::PaymentChannel::Api,
            evidence_id: None,
            provider_source: None,
            beneficiary_id: None,
            targets: vec![],
        },
    )
    .await
    .expect("receipt command");
    let r = committed(&exec);
    r["payment_id"].as_str().unwrap().parse().unwrap()
}

/// A DRAFT invoice header — the not-issued probe.
pub async fn draft_only_invoice(fx: &Fx, tag: &str) -> Uuid {
    let spec = dty::DraftSpec {
        tax: Default::default(),
        kind: dty::DocumentKind::Invoice,
        party_id: fx.customer_id,
        book_id: fx.book_id,
        series_id: None,
        currency: "USD".into(),
        payment_terms_id: None,
        due_date: Some(d("2026-07-15")),
        original_header_id: None,
        independent_credit_reason: None,
        doc_discount_percent: None,
        doc_discount_amount: None,
        memo: "draft probe".into(),
        source_channel: "API".into(),
        lines: vec![line("Draft", "1.00000000", "10.0000", None)],
    };
    draft(fx, &format!("d-{tag}"), spec).await.0
}

// ---------------------------------------------------------------------------
// K01/K03 drivers — bank account, import, session, generated PROPOSED match
// ---------------------------------------------------------------------------

async fn open_bank_account(
    harness: &FinanceHarness,
    ctx: &authorization::ResolvedExecutionContext,
    key: &str,
    bank_gl_id: Uuid,
) -> Uuid {
    let exec = bank::open_bank_account(
        &harness.registry,
        ctx,
        key,
        bty::BankAccountSpec {
            account_key: key.to_string(),
            display_name: "Operating".into(),
            institution: Some("Chase".into()),
            currency: "USD".into(),
            external_ref_masked: "****1234".into(),
            connector: bty::Connector::Csv,
            posting_role: bty::PostingRole::Ledger,
            ledger_account_id: Some(bank_gl_id),
            clearing_account_id: None,
            party_id: None,
        },
    )
    .await
    .expect("open bank account");
    committed(&exec)["bank_account_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap()
}

pub fn csv_mapping() -> serde_json::Value {
    json!({
        "encoding": "utf-8",
        "delimiter": ",",
        "has_header": true,
        "date_format": "%Y-%m-%d",
        "decimal_separator": ".",
        "columns": {
            "booking_date": "Date",
            "value_date": "ValueDate",
            "amount": "Amount",
            "currency": "Currency",
            "description": "Description",
            "payee": "Payee",
            "reference": "Reference",
            "provider_ref": "TxnId"
        },
        "amount_mode": "SIGNED",
        "sign_rule": {"negative_is_debit": true},
        "currency_default": "USD",
        "timezone": "UTC"
    })
}

/// The statement window CSV — 4 lines in the 2026-06 window (+120.00
/// client payment matching the invoice), one outside.
fn csv_statement() -> String {
    "Date,ValueDate,Amount,Currency,Description,Payee,Reference,TxnId\n\
     2026-06-15,2026-06-15,120.00,USD,Client payment,Customer Corp,INV-2001,TXN-100\n\
     2026-06-16,2026-06-16,-40.00,USD,Bank service fee,Chase,FEE-06,TXN-200\n\
     2026-06-17,2026-06-17,25.50,USD,Misc deposit,Unknown,MISC-1,TXN-300\n\
     2026-06-18,2026-06-18,-10.00,USD,Audit charge,Chase,AUDIT-1,TXN-400\n\
     2026-07-02,2026-07-02,77.00,USD,Next window,Other,NEXT-1,TXN-500\n"
        .to_string()
}

async fn stage_and_drive(
    harness: &FinanceHarness,
    tenant: &TenantFixture,
    ctx: &authorization::ResolvedExecutionContext,
    key: &str,
    bank_account_id: Uuid,
) {
    let exec = bank::stage_import(
        &harness.registry,
        ctx,
        key,
        bty::ImportStageSpec {
            bank_account_id,
            source_kind: bty::ImportSourceKind::Csv,
            source_name: format!("{key}.csv"),
            content: csv_statement().as_bytes().to_vec(),
            parser_name: "csv".into(),
            parser_version: 1,
            mapping: csv_mapping(),
            review: false,
        },
        None,
        None,
    )
    .await
    .expect("stage import");
    committed(&exec);
    let _ = tenant;
    let runs = bank::run_imports_once(
        &harness.registry,
        ctx,
        &ClaimSpec {
            worker: "a02-import-worker".into(),
            limit: 16,
            lease_ms: 60_000,
            max_inflight: 8,
        },
    )
    .await
    .expect("drive imports");
    assert!(runs.iter().all(|r| r.succeeded), "{runs:?}");
}

async fn open_session(
    harness: &FinanceHarness,
    ctx: &authorization::ResolvedExecutionContext,
    key: &str,
    bank_account_id: Uuid,
) -> Uuid {
    let exec = recon::open_session(
        &harness.registry,
        ctx,
        key,
        rty::OpenSessionSpec {
            bank_account_id,
            window_start: d("2026-06-01"),
            window_end: d("2026-06-30"),
            opening_balance: Decimal::from_str_exact("500.0000").unwrap(),
            closing_balance: Decimal::from_str_exact("595.5000").unwrap(),
            statement_reference: Some("STMT-2026-06".into()),
        },
    )
    .await
    .expect("open recon session");
    committed(&exec)["session_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap()
}

/// Generate PROPOSED matches for the session — call AFTER the invoice is
/// issued so ONE_TO_ONE pairs it with the +120.00 line.
pub async fn generate_matches(fx: &Fx, key: &str, session_id: Uuid) {
    let exec = recon::generate_candidates_command(
        &fx.harness.registry,
        &fx.owner_ctx,
        key,
        rty::GenerateSpec {
            session_id,
            policy: TolerancePolicy::new(
                "std",
                "1",
                Decimal::ZERO,
                30,
                64,
                8,
                16,
                10_000,
                BTreeSet::from([
                    MatchRule::OneToOne,
                    MatchRule::PartialOneToOne,
                    MatchRule::OneToMany,
                    MatchRule::ManyToOne,
                ]),
            )
            .expect("std policy"),
        },
    )
    .await
    .expect("generate candidates");
    committed(&exec);
}

/// The PROPOSED single-line match covering this bank line.
pub async fn match_for_line(fx: &Fx, bank_line_id: Uuid) -> Option<Uuid> {
    query_value(
        fx,
        &format!(
            "SELECT ml.match_id::text AS v FROM {} ml \
             JOIN {} m ON m.match_id = ml.match_id \
             WHERE ml.bank_line_id = '{bank_line_id}' \
               AND m.rule IN ('ONE_TO_ONE','PARTIAL_ONE_TO_ONE') \
               AND m.state = 'PROPOSED' \
             LIMIT 1",
            fx.tenant.table("recon_match_lines"),
            fx.tenant.table("recon_matches"),
        ),
    )
    .await
    .and_then(|s| s.parse().ok())
}

pub async fn bank_line_by_ref(fx: &Fx, reference: &str) -> Uuid {
    query_value(
        fx,
        &format!(
            "SELECT bank_line_id::text AS v FROM {} WHERE reference = '{reference}'",
            fx.tenant.table("bank_statement_lines")
        ),
    )
    .await
    .expect("line")
    .parse()
    .unwrap()
}

pub async fn row_field(
    fx: &Fx,
    table: &str,
    key_col: &str,
    key: Uuid,
    col: &str,
) -> Option<String> {
    query_value(
        fx,
        &format!(
            "SELECT {col}::text AS v FROM {} WHERE {key_col} = '{key}'",
            fx.tenant.table(table)
        ),
    )
    .await
}
