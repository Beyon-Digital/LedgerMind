//! C03 real-Postgres proofs for the receivables lane (handoff §11,
//! §25): open-item materialization at ISSUE (never draft/quote), the
//! allocation-events-are-truth balance derivation, typed lifecycle
//! transitions (partial receipts, credit-note application, write-off,
//! dispute/promise, void-absorb close), concurrent same-item
//! allocations linearizing under the row locks, and the bounded
//! quote→invoice conversion — all through the real `uow::execute`
//! with receipts.
//!
//! `#[path]`-include of the module's own `mod.rs` — identical bytes to
//! the post-wiring build (`super::` inside resolves under `receivables`,
//! `crate::` through the shims). The tenant DDL the tests apply is the
//! same byte-identical `receivables::ddl::TENANT_DDL` proposed for the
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
#[path = "../../src/finance/receivables/mod.rs"]
pub mod receivables;

use sea_orm::{ConnectionTrait, Statement};
use uuid::Uuid;

use core_lib::finance::commands::uow::Execution;
use core_lib::finance::commercial::documents::service as docs;
use core_lib::finance::commercial::documents::types as dty;
use core_lib::finance::{authorization, context, identity};
use core_lib::workspaces::OWNER_SCOPES;
use finance_harness::barriers::RaceGate;
use finance_harness::fixtures::{FinanceHarness, TenantFixture};

use receivables::error::ReceivableError;
use receivables::service;
use receivables::types::*;

fn skip() -> bool {
    common::docker_tests_disabled()
}

const POST_DATE: &str = "2026-06-15";

// ---------------------------------------------------------------------------
// fixture — same kernel stack as the C02 proofs plus the receivables DDL
// and a second party (cross-party allocation rejection).
// ---------------------------------------------------------------------------

struct Fx {
    harness: FinanceHarness,
    tenant: TenantFixture,
    book_id: Uuid,
    party_id: Uuid,
    party2_id: Uuid,
    terms_id: Uuid,
    owner_ctx: authorization::ResolvedExecutionContext,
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
    catalog_insert_user(&harness, owner).await;
    catalog_assign(
        &harness,
        owner,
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
    // The C03 bytes-under-test — same file as the proposed migration.
    ht.exec(receivables::ddl::TENANT_DDL)
        .await
        .expect("receivables ddl");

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
    .expect("fiscal period");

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
    for (pid, name) in [(party_id, "Acme Corp"), (party2_id, "Beta LLC")] {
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
             VALUES ('{}', '{}', '{pid}', 'CUSTOMER', '{cmd}')",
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
            correlation_id: Some("corr-c03".into()),
            causation_id: None,
        },
    )
    .await
    .expect("owner ctx");

    Some(Fx {
        harness,
        tenant,
        book_id: book.id,
        party_id,
        party2_id,
        terms_id,
        owner_ctx,
    })
}

async fn catalog_insert_user(h: &FinanceHarness, user: Uuid) {
    h.registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.users (id,email,password_hash,first_name,last_name) \
             VALUES ('{user}','{user}@receivables.test','!external-auth','','') \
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

fn committed(exec: &Result<Execution, ReceivableError>) -> serde_json::Value {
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

fn denied(exec: &Result<Execution, ReceivableError>, code: &str) {
    match exec {
        Ok(Execution::Committed { receipt, .. }) => {
            assert_eq!(receipt.state.as_str(), "DENIED", "{receipt:?}");
            assert_eq!(receipt.error_code.as_deref(), Some(code), "{receipt:?}");
        }
        Err(e) => assert_eq!(e.code(), code, "{e:?}"),
        other => panic!("expected denied, got {other:?}"),
    }
}

fn denied_doc(
    exec: Result<Execution, core_lib::finance::commercial::documents::error::DocumentError>,
    code: &str,
) {
    match exec {
        Ok(Execution::Committed { receipt, .. }) => {
            assert_eq!(receipt.state.as_str(), "DENIED", "{receipt:?}");
            assert_eq!(receipt.error_code.as_deref(), Some(code), "{receipt:?}");
        }
        Err(e) => assert_eq!(e.code(), code, "{e:?}"),
        other => panic!("expected denied, got {other:?}"),
    }
}

/// Provision a bare book (fiscal year + one June-2026 period + the role
/// mappings posting needs) straight through SQL — `create_book` rejects
/// SECONDARY until E02, but the schema accepts it and the book-kind and
/// cross-book guards must hold whenever one exists.
async fn provision_book(fx: &Fx, book: Uuid, kind: &str) {
    let entity = fx.tenant.table("books");
    let entity_id = fx.owner_ctx.entity_id();
    fx.harness
        .pool_conn()
        .await
        .execute_unprepared(&format!(
            "INSERT INTO {entity} (id, entity_id, code, name, kind, lifecycle, version) \
             VALUES ('{book}','{entity_id}','GL-{kind}','{kind} ledger','{kind}','ACTIVE',1)"
        ))
        .await
        .expect("book seed");
    let ht = fx.harness.begin_tx(&fx.tenant).await;
    let year = context::create_fiscal_year(
        &ht.tx,
        &context::NewFiscalYear {
            book_id: book,
            code: format!("FY26-{kind}"),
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
            book_id: book,
            seq: 6,
            name: "2026-06".into(),
            start_date: context::AccountingDate::parse("2026-06-01").unwrap(),
            end_date: context::AccountingDate::parse("2026-07-01").unwrap(),
        },
    )
    .await
    .expect("fiscal period");
    ht.commit().await.expect("book commit");
    let pool = fx.harness.pool_conn().await;
    for (role, account_number) in [
        ("AR_CONTROL", "1200"),
        ("AP_CONTROL", "2100"),
        ("REVENUE_DEFAULT", "4000"),
        ("EXPENSE_DEFAULT", "5000"),
        ("TAX_PAYABLE", "2300"),
        ("TAX_RECEIVABLE", "1400"),
    ] {
        pool.execute_unprepared(&format!(
            "INSERT INTO {} (account_role_mapping_id, entity_id, book_id, account_role, \
             account_id) \
             SELECT '{}', '{}', '{}', '{role}', id FROM {} \
             WHERE account_number = '{account_number}'",
            fx.tenant.table("account_role_mappings"),
            Uuid::new_v4(),
            entity_id,
            book,
            fx.tenant.table("chart_of_accounts"),
        ))
        .await
        .expect("role mapping");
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
        lines: vec![
            line("Consulting", "2.00000000", "1000.00000000", Some("GST18")),
            line("Hosting", "1.00000000", "500.00000000", Some("VAT20")),
            line("Credit entry", "1.00000000", "100.00000000", None),
        ],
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

/// Issue the standard 3060.0000 invoice and materialize its open item;
/// returns (header_id, open_item_id).
async fn issued_item(fx: &Fx, tag: &str) -> (Uuid, Uuid) {
    issued_item_for(fx, tag, fx.party_id).await
}

async fn issued_item_for(fx: &Fx, tag: &str, party: Uuid) -> (Uuid, Uuid) {
    let (hid, v) = draft(fx, &format!("d-{tag}"), invoice_spec(fx, party)).await;
    issue(fx, &format!("i-{tag}"), hid, v).await;
    let exec = service::materialize_open_item(
        &fx.harness.registry,
        &fx.owner_ctx,
        &format!("m-{tag}"),
        MaterializeSpec { header_id: hid },
    )
    .await;
    let out = committed(&exec);
    (hid, out["open_item_id"].as_str().unwrap().parse().unwrap())
}

fn receipt(source_ref: &str, total: &str) -> SettlementSourceSpec {
    SettlementSourceSpec::Receipt {
        source_ref: source_ref.to_string(),
        declared_total: total.parse().unwrap(),
        accounting_date: post_date(),
    }
}

fn target(open_item_id: Uuid, amount: &str) -> ApplyTarget {
    ApplyTarget {
        open_item_id,
        amount: amount.parse().unwrap(),
    }
}

async fn apply(
    fx: &Fx,
    key: &str,
    source: SettlementSourceSpec,
    targets: Vec<ApplyTarget>,
) -> Result<Execution, ReceivableError> {
    service::apply_allocation(
        &fx.harness.registry,
        &fx.owner_ctx,
        key,
        ApplySpec { source, targets },
    )
    .await
}

// ---------------------------------------------------------------------------
// 1. Materialization: an issued invoice derives the open item with frozen
//    origin facts; replays converge; drafts/quotes never materialize.
// ---------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn materialize_at_issue_frozen_and_idempotent() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("c03-mat").await else {
        panic!("docker required");
    };
    for (kind, code) in [
        (dty::DocumentKind::Invoice, "INV"),
        (dty::DocumentKind::Quote, "Q"),
    ] {
        docs::upsert_series(
            &fx.harness.registry,
            &fx.owner_ctx,
            &format!("s-{code}"),
            series(kind, code),
        )
        .await
        .unwrap();
    }

    // Draft must NOT materialize.
    let (did, _dv) = draft(&fx, "d-draft", invoice_spec(&fx, fx.party_id)).await;
    let exec = service::materialize_open_item(
        &fx.harness.registry,
        &fx.owner_ctx,
        "m-draft",
        MaterializeSpec { header_id: did },
    )
    .await;
    denied(&exec, "FORBIDDEN");

    // Issued quote (non-posting kind) must NOT materialize either.
    let mut qspec = invoice_spec(&fx, fx.party_id);
    qspec.kind = dty::DocumentKind::Quote;
    qspec.payment_terms_id = None;
    let (qid, qv) = draft(&fx, "d-q", qspec).await;
    issue(&fx, "i-q", qid, qv).await;
    let exec = service::materialize_open_item(
        &fx.harness.registry,
        &fx.owner_ctx,
        "m-q",
        MaterializeSpec { header_id: qid },
    )
    .await;
    denied(&exec, "FORBIDDEN");
    assert_eq!(count_where(&fx, "ar_open_items", "").await, 0);

    // Issue the real invoice → the wired hook materializes the open item
    // in the same transaction; the standalone command converges it
    // idempotently (`created: false` — the row already exists).
    let (hid, v) = draft(&fx, "d-1", invoice_spec(&fx, fx.party_id)).await;
    let iout = issue(&fx, "i-1", hid, v).await;
    assert_eq!(count_where(&fx, "ar_open_items", "").await, 1);
    let exec = service::materialize_open_item(
        &fx.harness.registry,
        &fx.owner_ctx,
        "m-1",
        MaterializeSpec { header_id: hid },
    )
    .await;
    let out = committed(&exec);
    let item_id: Uuid = out["open_item_id"].as_str().unwrap().parse().unwrap();
    assert!(!out["created"].as_bool().unwrap());

    // Frozen origin facts: gross 3060, Net-30 due 2026-07-15, 2.5% early
    // discount by 2026-06-25, AR control account, the issue journal.
    let row = query_value(
        &fx,
        &format!(
            "SELECT original_amount::text || '|' || open_amount::text || '|' || \
             due_date::text || '|' || early_discount_percent::text || '|' || \
             early_discount_before::text || '|' || control_account_number || '|' || \
             currency || '|' || document_number || '|' || lifecycle || '|' || \
             dispute_state AS v FROM {} WHERE open_item_id = '{item_id}'",
            fx.tenant.table("ar_open_items")
        ),
    )
    .await
    .unwrap();
    assert_eq!(
        row,
        "3060.0000|3060.0000|2026-07-15|2.500000|2026-06-25|1200|USD|INV-2026-1|OPEN|NONE"
    );
    let jrnl = query_value(
        &fx,
        &format!(
            "SELECT issue_journal_id::text AS v FROM {} WHERE open_item_id = '{item_id}'",
            fx.tenant.table("ar_open_items")
        ),
    )
    .await
    .unwrap();
    assert_eq!(jrnl, iout["journal_id"].as_str().unwrap());
    assert_eq!(
        count_where(
            &fx,
            "ar_open_item_events",
            &format!("WHERE open_item_id = '{item_id}' AND kind = 'MATERIALIZED'")
        )
        .await,
        1
    );

    // Replay materialize under a different key: converges, no new rows.
    let exec = service::materialize_open_item(
        &fx.harness.registry,
        &fx.owner_ctx,
        "m-1-again",
        MaterializeSpec { header_id: hid },
    )
    .await;
    let out = committed(&exec);
    assert_eq!(out["open_item_id"].as_str().unwrap(), item_id.to_string());
    assert!(!out["created"].as_bool().unwrap());
    assert_eq!(count_where(&fx, "ar_open_items", "").await, 1);
    assert_eq!(count_where(&fx, "ar_open_item_events", "").await, 1);

    // Same command key replays the recorded receipt verbatim.
    let exec = service::materialize_open_item(
        &fx.harness.registry,
        &fx.owner_ctx,
        "m-1",
        MaterializeSpec { header_id: hid },
    )
    .await;
    match exec.expect("replay") {
        Execution::Replay { receipt, .. } => assert_eq!(receipt.state.as_str(), "SUCCEEDED"),
        other => panic!("expected replay, got {other:?}"),
    }

    teardown(&fx).await;
}

// ---------------------------------------------------------------------------
// 2. Partial receipts: two allocations settle the item; settlement and
//    payment rows reflect the money; cross-party receipts are refused.
// ---------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn partial_receipts_settle_open_item() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("c03-partial").await else {
        panic!("docker required");
    };
    docs::upsert_series(
        &fx.harness.registry,
        &fx.owner_ctx,
        "s1",
        series(dty::DocumentKind::Invoice, "INV"),
    )
    .await
    .unwrap();
    let (_hid, item) = issued_item(&fx, "p1").await;

    // Receipt r-1 declared 3060; first apply takes 1000.
    let exec = apply(
        &fx,
        "a-1",
        receipt("r-1", "3060.0000"),
        vec![target(item, "1000.0000")],
    )
    .await;
    let out = committed(&exec);
    assert_eq!(
        out["allocations"][0]["open_amount"].as_str().unwrap(),
        "2060.0000"
    );
    assert_eq!(out["allocations"][0]["lifecycle"].as_str().unwrap(), "OPEN");
    assert!(!out["settlement_exhausted"].as_bool().unwrap());
    assert_eq!(out["settlement_residual"].as_str().unwrap(), "2060.0000");

    // Second apply of the same receipt settles the item fully.
    let exec = apply(
        &fx,
        "a-2",
        receipt("r-1", "3060.0000"),
        vec![target(item, "2060.0000")],
    )
    .await;
    let out = committed(&exec);
    assert_eq!(
        out["allocations"][0]["lifecycle"].as_str().unwrap(),
        "SETTLED"
    );
    assert_eq!(
        out["allocations"][0]["open_amount"].as_str().unwrap(),
        "0.0000"
    );
    assert!(out["settlement_exhausted"].as_bool().unwrap());

    let st = query_value(
        &fx,
        &format!(
            "SELECT lifecycle || '|' || allocated_total::text || '|' || residual::text AS v \
             FROM {} WHERE kind = 'RECEIPT' AND source_ref = 'r-1'",
            fx.tenant.table("ar_settlement_sources")
        ),
    )
    .await
    .unwrap();
    assert_eq!(st, "EXHAUSTED|3060.0000|0.0000");

    // Two RECORDED document-payment rows — one per allocation.
    assert_eq!(
        count_where(
            &fx,
            "commercial_document_payments",
            "WHERE settlement_ref LIKE 'r-1#%' AND state = 'RECORDED'"
        )
        .await,
        2
    );

    // Applying more than residual refuses cleanly (INSUFFICIENT_RESIDUAL).
    let exec = apply(
        &fx,
        "a-3",
        receipt("r-2", "100.0000"),
        vec![target(item, "1.0000")],
    )
    .await;
    denied(&exec, "FORBIDDEN"); // item settled → not_open

    // A second party's item rejects the other party's receipt.
    let (_hid2, item2) = issued_item_for(&fx, "p2", fx.party2_id).await;
    let exec = apply(
        &fx,
        "a-4",
        receipt("r-3", "500.0000"),
        vec![target(item2, "100.0000")],
    )
    .await;
    committed(&exec); // binds party2
    let (_hid3, item3) = issued_item(&fx, "p3").await;
    let exec = apply(
        &fx,
        "a-5",
        receipt("r-3", "500.0000"),
        vec![target(item3, "100.0000")],
    )
    .await;
    denied(&exec, "FORBIDDEN"); // party_mismatch

    teardown(&fx).await;
}

// ---------------------------------------------------------------------------
// 3. Concurrency: 4 parallel applies of 800 against a 3060 item
//    linearize — exactly three commit, the fourth is a recorded
//    INSUFFICIENT_RESIDUAL denial; the derived balance equals 3060-2400.
// ---------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn concurrent_allocations_linearize_without_drift() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("c03-race").await else {
        panic!("docker required");
    };
    docs::upsert_series(
        &fx.harness.registry,
        &fx.owner_ctx,
        "s1",
        series(dty::DocumentKind::Invoice, "INV"),
    )
    .await
    .unwrap();
    let (_hid, item) = issued_item(&fx, "race").await;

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
                &format!("race-{i}"),
                ApplySpec {
                    source: receipt("r-race", "3060.0000"),
                    targets: vec![target(item, "800.0000")],
                },
            )
            .await
        }));
    }
    let mut ok = 0usize;
    let mut residual_denials = 0usize;
    for h in handles {
        match h.await.unwrap() {
            Ok(Execution::Committed { receipt, .. }) => match receipt.state.as_str() {
                "SUCCEEDED" => ok += 1,
                "DENIED" => {
                    assert_eq!(receipt.error_code.as_deref(), Some("INSUFFICIENT_RESIDUAL"));
                    residual_denials += 1;
                }
                s => panic!("unexpected receipt state {s}"),
            },
            Ok(Execution::Replay { receipt, .. }) => {
                assert_eq!(receipt.state.as_str(), "SUCCEEDED");
                ok += 1;
            }
            Err(e) => {
                // A lock-wait loser may surface as retryable — it must
                // never have partially applied.
                assert!(
                    matches!(e.code(), "INSUFFICIENT_RESIDUAL" | "RETRYABLE_CONFLICT"),
                    "unexpected error {e:?}"
                );
                residual_denials += 1;
            }
        }
    }
    assert_eq!(ok, 3, "exactly 2400 of 3060 fits");
    assert_eq!(residual_denials, 1);

    let bal = query_value(
        &fx,
        &format!(
            "SELECT allocated_total::text || '|' || open_amount::text || '|' || lifecycle AS v \
             FROM {} WHERE open_item_id = '{item}'",
            fx.tenant.table("ar_open_items")
        ),
    )
    .await
    .unwrap();
    assert_eq!(bal, "2400.0000|660.0000|OPEN");
    // Three APPLY events; no double-pay.
    assert_eq!(
        count_where(
            &fx,
            "ar_allocation_events",
            &format!("WHERE open_item_id = '{item}' AND kind = 'APPLY'")
        )
        .await,
        3
    );

    teardown(&fx).await;
}

// ---------------------------------------------------------------------------
// 4. Credit notes: issued through C02's correction command, then applied
//    through the same typed allocation lifecycle. Partial credit leaves
//    the residual; over-application is refused; a voided credit cannot
//    apply.
// ---------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn credit_note_applies_through_allocation() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("c03-credit").await else {
        panic!("docker required");
    };
    for (kind, code) in [
        (dty::DocumentKind::Invoice, "INV"),
        (dty::DocumentKind::CreditNote, "CN"),
    ] {
        docs::upsert_series(
            &fx.harness.registry,
            &fx.owner_ctx,
            &format!("s-{code}"),
            series(kind, code),
        )
        .await
        .unwrap();
    }
    let (hid, item) = issued_item(&fx, "cr").await;
    let journals_before = count_where(&fx, "book_journals", "").await;

    // Partial credit: consulting line only at reduced price → CN gross
    // 2 × 800 × 1.18 = 1888.0000.
    let exec = docs::correct_document(
        &fx.harness.registry,
        &fx.owner_ctx,
        "c-1",
        dty::CorrectSpec {
            original_header_id: Some(hid),
            expected_original_version: Some(2),
            series_id: None,
            reason: None,
            accounting_date: post_date(),
            issue_date: None,
            lines: Some(vec![line(
                "Consulting",
                "2.00000000",
                "800.00000000",
                Some("GST18"),
            )]),
            party_id: None,
            book_id: None,
            currency: None,
            correction_kind: None,
            memo: None,
            source_channel: None,
            doc_discount_percent: None,
            doc_discount_amount: None,
            approval_id: None,
        },
    )
    .await;
    let cn = committed_doc(exec);
    let cn_id: Uuid = cn["correction_header_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let journals_after_cn = count_where(&fx, "book_journals", "").await;
    assert_eq!(
        journals_after_cn,
        journals_before + 1,
        "CN posts its own journal"
    );
    // The wired issue hook materialized the credit's settlement source
    // in the same transaction as the CN's journal.
    assert_eq!(count_where(&fx, "ar_settlement_sources", "").await, 1);

    // Apply the credit: 1888 against 3060 → residual 1172.
    let exec = apply(
        &fx,
        "a-cn",
        SettlementSourceSpec::CreditNote {
            credit_header_id: cn_id,
        },
        vec![target(item, "1888.0000")],
    )
    .await;
    let out = committed(&exec);
    let settlement_id: Uuid = out["settlement_id"].as_str().unwrap().parse().unwrap();
    assert_eq!(
        out["allocations"][0]["open_amount"].as_str().unwrap(),
        "1172.0000"
    );
    assert!(!out["settlement_created"].as_bool().unwrap());
    assert_eq!(out["settlement_residual"].as_str().unwrap(), "0.0000");

    // No new journal — the credit's CR-AR posting already happened at
    // issue; application is allocation bookkeeping only.
    assert_eq!(
        count_where(&fx, "book_journals", "").await,
        journals_after_cn
    );

    // The credit link row C02 wrote at issue keeps `applied_amount` at
    // the credit's full face — application truth lives in the events.
    let over = apply(
        &fx,
        "a-over",
        SettlementSourceSpec::CreditNote {
            credit_header_id: cn_id,
        },
        vec![target(item, "1.0000")],
    )
    .await;
    denied(&over, "INSUFFICIENT_RESIDUAL"); // settlement residual 0

    // Second credit for the remaining residual → SETTLED.
    let exec = docs::correct_document(
        &fx.harness.registry,
        &fx.owner_ctx,
        "c-2",
        dty::CorrectSpec {
            original_header_id: Some(hid),
            expected_original_version: Some(2),
            series_id: None,
            reason: None,
            accounting_date: post_date(),
            issue_date: None,
            lines: Some(vec![
                line("Hosting", "1.00000000", "500.00000000", Some("VAT20")),
                line("Credit entry", "1.00000000", "100.00000000", None),
                line("Consulting", "2.00000000", "200.00000000", Some("GST18")),
            ]),
            party_id: None,
            book_id: None,
            currency: None,
            correction_kind: None,
            memo: None,
            source_channel: None,
            doc_discount_percent: None,
            doc_discount_amount: None,
            approval_id: None,
        },
    )
    .await;
    let cn2 = committed_doc(exec);
    let cn2_id: Uuid = cn2["correction_header_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    // Remaining after the first credit: 1172. Second CN gross:
    // 500×1.20 + 100 + 2×200×1.18 = 600 + 100 + 472 = 1172.
    let exec = apply(
        &fx,
        "a-cn2",
        SettlementSourceSpec::CreditNote {
            credit_header_id: cn2_id,
        },
        vec![target(item, "1172.0000")],
    )
    .await;
    let out = committed(&exec);
    assert_eq!(
        out["allocations"][0]["lifecycle"].as_str().unwrap(),
        "SETTLED"
    );
    let bal = query_value(
        &fx,
        &format!(
            "SELECT open_amount::text || '|' || lifecycle AS v FROM {} WHERE open_item_id = '{item}'",
            fx.tenant.table("ar_open_items")
        ),
    )
    .await
    .unwrap();
    assert_eq!(bal, "0.0000|SETTLED");
    let _ = settlement_id;

    teardown(&fx).await;
}

// ---------------------------------------------------------------------------
// 5. Write-off: posts DR expense / CR AR control for the residual; the
//    reversal appends a REVERSAL + mirrored journal and reopens the item
//    exactly.
// ---------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn write_off_posts_and_reversal_reopens() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("c03-wo").await else {
        panic!("docker required");
    };
    docs::upsert_series(
        &fx.harness.registry,
        &fx.owner_ctx,
        "s1",
        series(dty::DocumentKind::Invoice, "INV"),
    )
    .await
    .unwrap();
    let (_hid, item) = issued_item(&fx, "wo").await;

    // A partial receipt first: 100 of 3060.
    let exec = apply(
        &fx,
        "a-1",
        receipt("r-1", "100.0000"),
        vec![target(item, "100.0000")],
    )
    .await;
    committed(&exec);

    // Write-off of the 2960 residual.
    let exec = service::write_off(
        &fx.harness.registry,
        &fx.owner_ctx,
        "wo-1",
        WriteOffSpec {
            open_item_id: item,
            book_id: fx.book_id,
            accounting_date: post_date(),
            reason: "customer insolvent".into(),
        },
    )
    .await;
    let out = committed(&exec);
    let wo_alloc: Uuid = out["allocation_id"].as_str().unwrap().parse().unwrap();
    let wo_journal = out["journal_id"].as_str().unwrap();
    assert_eq!(out["written_off_amount"].as_str().unwrap(), "2960.0000");

    // Journal legs: DR 5000 2960 / CR 1200 2960.
    let legs = query_value(
        &fx,
        &format!(
            "SELECT string_agg(account_number || ':' || debit_amount::text || ':' || credit_amount::text, ',' ORDER BY ordinal) AS v \
             FROM {} WHERE journal_id = '{wo_journal}'",
            fx.tenant.table("book_journal_lines")
        ),
    )
    .await
    .unwrap();
    assert_eq!(legs, "5000:2960.0000:0.0000,1200:0.0000:2960.0000");

    let bal = query_value(
        &fx,
        &format!(
            "SELECT lifecycle || '|' || allocated_total::text || '|' || open_amount::text AS v \
             FROM {} WHERE open_item_id = '{item}'",
            fx.tenant.table("ar_open_items")
        ),
    )
    .await
    .unwrap();
    assert_eq!(bal, "WRITTEN_OFF|3060.0000|0.0000");

    // Reverse the write-off allocation → item reopens at 2960 and the
    // mirrored journal posts DR 1200 / CR 5000.
    let exec = service::reverse_allocation(
        &fx.harness.registry,
        &fx.owner_ctx,
        "rv-1",
        ReverseSpec {
            allocation_id: wo_alloc,
            book_id: fx.book_id,
            accounting_date: post_date(),
        },
    )
    .await;
    let out = committed(&exec);
    let rj = out["reversal_journal_id"].as_str().unwrap();
    let legs = query_value(
        &fx,
        &format!(
            "SELECT string_agg(account_number || ':' || debit_amount::text || ':' || credit_amount::text, ',' ORDER BY ordinal) AS v \
             FROM {} WHERE journal_id = '{rj}'",
            fx.tenant.table("book_journal_lines")
        ),
    )
    .await
    .unwrap();
    assert_eq!(legs, "5000:0.0000:2960.0000,1200:2960.0000:0.0000");

    let bal = query_value(
        &fx,
        &format!(
            "SELECT lifecycle || '|' || allocated_total::text || '|' || open_amount::text AS v \
             FROM {} WHERE open_item_id = '{item}'",
            fx.tenant.table("ar_open_items")
        ),
    )
    .await
    .unwrap();
    assert_eq!(bal, "OPEN|100.0000|2960.0000");

    // Double-reversal refused.
    let exec = service::reverse_allocation(
        &fx.harness.registry,
        &fx.owner_ctx,
        "rv-2",
        ReverseSpec {
            allocation_id: wo_alloc,
            book_id: fx.book_id,
            accounting_date: post_date(),
        },
    )
    .await;
    denied(&exec, "FORBIDDEN");

    teardown(&fx).await;
}

// ---------------------------------------------------------------------------
// 6. Voided origin document: close absorbs the residual through a
//    VOID_ABSORB settlement — terminal, irreversible.
// ---------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn voided_document_closes_open_item() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("c03-void").await else {
        panic!("docker required");
    };
    docs::upsert_series(
        &fx.harness.registry,
        &fx.owner_ctx,
        "s1",
        series(dty::DocumentKind::Invoice, "INV"),
    )
    .await
    .unwrap();
    let (hid, item) = issued_item(&fx, "v").await;

    // Live doc with residual → close denied.
    let exec = service::close(
        &fx.harness.registry,
        &fx.owner_ctx,
        "cl-0",
        CloseSpec {
            open_item_id: item,
            reason: "premature".into(),
        },
    )
    .await;
    denied(&exec, "FORBIDDEN");

    // Partial receipt then void the document. The wired void hook
    // reverses the standing allocation (the 100 receipt frees back to
    // residual) and absorbs the restored full residual through
    // VOID_ABSORB — all inside the void transaction.
    let exec = apply(
        &fx,
        "a-1",
        receipt("r-1", "100.0000"),
        vec![target(item, "100.0000")],
    )
    .await;
    committed(&exec);
    let exec = docs::void_document(
        &fx.harness.registry,
        &fx.owner_ctx,
        "v-1",
        dty::VoidSpec {
            header_id: hid,
            expected_version: 2,
            reason: "issued in error".into(),
            accounting_date: post_date(),
            book_id: Some(fx.book_id),
            approval_id: None,
        },
    )
    .await;
    committed_doc(exec);

    // The item terminalized inside the void — an explicit close has
    // nothing left to do.
    let bal = query_value(
        &fx,
        &format!(
            "SELECT lifecycle || '|' || close_kind || '|' || allocated_total::text || '|' || open_amount::text AS v \
             FROM {} WHERE open_item_id = '{item}'",
            fx.tenant.table("ar_open_items")
        ),
    )
    .await
    .unwrap();
    assert_eq!(bal, "CLOSED|VOIDED|3060.0000|0.0000");
    assert_eq!(
        count_where(
            &fx,
            "ar_settlement_sources",
            "WHERE kind = 'VOID_ABSORB' AND declared_total = 3060.0000"
        )
        .await,
        1
    );
    let exec = service::close(
        &fx.harness.registry,
        &fx.owner_ctx,
        "cl-1",
        CloseSpec {
            open_item_id: item,
            reason: "origin voided".into(),
        },
    )
    .await;
    denied(&exec, "FORBIDDEN");

    // The consumed receipt allocation reversed in the void — the 100
    // is unapplied cash again, and the reversal event sits on the
    // item's spine.
    assert_eq!(
        query_value(
            &fx,
            &format!(
                "SELECT residual::text AS v FROM {} WHERE kind = 'RECEIPT' AND source_ref = 'r-1'",
                fx.tenant.table("ar_settlement_sources")
            ),
        )
        .await
        .unwrap(),
        "100.0000"
    );
    assert_eq!(
        count_where(
            &fx,
            "ar_allocation_events",
            "WHERE kind = 'REVERSAL' AND reverses_allocation_id IS NOT NULL"
        )
        .await,
        1
    );
    // A voided origin can never take new money.
    let exec = apply(
        &fx,
        "a-void",
        receipt("r-2", "50.0000"),
        vec![target(item, "50.0000")],
    )
    .await;
    denied(&exec, "FORBIDDEN");

    // The VOID_ABSORB allocation is irreversible.
    let absorb_alloc: String = query_value(
        &fx,
        &format!(
            "SELECT allocation_id::text AS v FROM {} WHERE open_item_id = '{item}' AND kind = 'APPLY' \
             ORDER BY seq DESC LIMIT 1",
            fx.tenant.table("ar_allocation_events")
        ),
    )
    .await
    .unwrap();
    let exec = service::reverse_allocation(
        &fx.harness.registry,
        &fx.owner_ctx,
        "rv-x",
        ReverseSpec {
            allocation_id: absorb_alloc.parse().unwrap(),
            book_id: fx.book_id,
            accounting_date: post_date(),
        },
    )
    .await;
    denied(&exec, "FORBIDDEN");

    teardown(&fx).await;
}

// ---------------------------------------------------------------------------
// 7. Collections axis: dispute raises the WorkItem and blocks write-off
//    (but not allocation); promise records; resolve clears both the
//    dispute flag and the WorkItem atomically.
// ---------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn dispute_promise_resolve_flow() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("c03-disp").await else {
        panic!("docker required");
    };
    docs::upsert_series(
        &fx.harness.registry,
        &fx.owner_ctx,
        "s1",
        series(dty::DocumentKind::Invoice, "INV"),
    )
    .await
    .unwrap();
    let (_hid, item) = issued_item(&fx, "disp").await;

    // Dispute → WorkItem OPEN in the collections queue.
    let exec = service::dispute(
        &fx.harness.registry,
        &fx.owner_ctx,
        "disp-1",
        DisputeSpec {
            open_item_id: item,
            reason: "customer contests tax".into(),
            due_at: None,
        },
    )
    .await;
    let out = committed(&exec);
    let wi: Uuid = out["work_item_id"].as_str().unwrap().parse().unwrap();
    assert!(out["work_item_created"].as_bool().unwrap());
    let wi_state = query_value(
        &fx,
        &format!(
            "SELECT status || '|' || queue || '|' || item_type AS v FROM {} WHERE work_item_id = '{wi}'",
            fx.tenant.table("work_items")
        ),
    )
    .await
    .unwrap();
    assert_eq!(wi_state, "OPEN|collections|ar.dispute");

    // Write-off is blocked while disputed.
    let exec = service::write_off(
        &fx.harness.registry,
        &fx.owner_ctx,
        "wo-disp",
        WriteOffSpec {
            open_item_id: item,
            book_id: fx.book_id,
            accounting_date: post_date(),
            reason: "can't while disputed".into(),
        },
    )
    .await;
    denied(&exec, "FORBIDDEN");

    // Allocation still works — money may arrive mid-dispute.
    let exec = apply(
        &fx,
        "a-disp",
        receipt("r-disp", "500.0000"),
        vec![target(item, "500.0000")],
    )
    .await;
    committed(&exec);

    // Promise-to-pay records on the axis.
    let exec = service::promise(
        &fx.harness.registry,
        &fx.owner_ctx,
        "prm-1",
        PromiseSpec {
            open_item_id: item,
            promised_date: context::AccountingDate::parse("2026-07-01").unwrap(),
            note: Some("CFO confirmed".into()),
        },
    )
    .await;
    committed(&exec);
    let prm = query_value(
        &fx,
        &format!(
            "SELECT promised_date::text || '|' || promise_note || '|' || dispute_state AS v \
             FROM {} WHERE open_item_id = '{item}'",
            fx.tenant.table("ar_open_items")
        ),
    )
    .await
    .unwrap();
    assert_eq!(prm, "2026-07-01|CFO confirmed|DISPUTED");

    // Resolve → dispute axis clears AND the WorkItem resolves.
    let exec = service::resolve_dispute(
        &fx.harness.registry,
        &fx.owner_ctx,
        "rdisp-1",
        ResolveDisputeSpec {
            open_item_id: item,
            resolution: "tax confirmed correct".into(),
        },
    )
    .await;
    committed(&exec);
    let st = query_value(
        &fx,
        &format!(
            "SELECT i.dispute_state || '|' || w.status || '|' || w.resolution AS v \
             FROM {} i JOIN {} w ON w.work_item_id = i.dispute_work_item_id \
             WHERE i.open_item_id = '{item}'",
            fx.tenant.table("ar_open_items"),
            fx.tenant.table("work_items")
        ),
    )
    .await
    .unwrap();
    assert_eq!(st, "RESOLVED|RESOLVED|tax confirmed correct");

    // Detail read surfaces the whole spine: materialize + allocate +
    // dispute + promise + resolve.
    let detail = service::get_open_item(&fx.harness.registry, &fx.owner_ctx, item)
        .await
        .expect("detail")
        .expect("exists");
    let kinds: Vec<&str> = detail.events.iter().map(|e| e.kind.as_str()).collect();
    assert_eq!(
        kinds,
        [
            "MATERIALIZED",
            "DISPUTED",
            "ALLOCATED",
            "PROMISE_SET",
            "DISPUTE_RESOLVED"
        ]
    );

    teardown(&fx).await;
}

// ---------------------------------------------------------------------------
// 8. The balance is derived: after apply + reversal churn the stored
//    open_amount equals the event-sourced recomputation exactly.
// ---------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn balance_matches_event_recomputation() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("c03-drift").await else {
        panic!("docker required");
    };
    docs::upsert_series(
        &fx.harness.registry,
        &fx.owner_ctx,
        "s1",
        series(dty::DocumentKind::Invoice, "INV"),
    )
    .await
    .unwrap();
    let (_hid, item) = issued_item(&fx, "drift").await;

    // Two receipts, then reverse one → residual must equal the event sum.
    let exec = apply(
        &fx,
        "a-1",
        receipt("r-a", "2000.0000"),
        vec![target(item, "2000.0000")],
    )
    .await;
    let out = committed(&exec);
    let alloc_a: Uuid = out["allocations"][0]["allocation_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let exec = apply(
        &fx,
        "a-2",
        receipt("r-b", "500.0000"),
        vec![target(item, "500.0000")],
    )
    .await;
    committed(&exec);
    let exec = service::reverse_allocation(
        &fx.harness.registry,
        &fx.owner_ctx,
        "rv-1",
        ReverseSpec {
            allocation_id: alloc_a,
            book_id: fx.book_id,
            accounting_date: post_date(),
        },
    )
    .await;
    committed(&exec);

    // Recompute from the event journal — the stored figure must match.
    let stored = query_value(
        &fx,
        &format!(
            "SELECT allocated_total::text || '|' || open_amount::text AS v \
             FROM {} WHERE open_item_id = '{item}'",
            fx.tenant.table("ar_open_items")
        ),
    )
    .await
    .unwrap();
    let recomputed = query_value(
        &fx,
        &format!(
            "SELECT (o.original_amount - COALESCE(SUM(CASE WHEN e.kind='APPLY' THEN e.amount ELSE -e.amount END),0))::text || '|' || \
             COALESCE(SUM(CASE WHEN e.kind='APPLY' THEN e.amount ELSE -e.amount END),0)::text AS v \
             FROM {} o LEFT JOIN {} e ON e.open_item_id = o.open_item_id \
             WHERE o.open_item_id = '{item}' GROUP BY o.original_amount",
            fx.tenant.table("ar_open_items"),
            fx.tenant.table("ar_allocation_events"),
        ),
    )
    .await
    .unwrap();
    // stored = allocated|open ; recomputed = open|allocated
    let (sa, so) = stored.split_once('|').unwrap();
    let (ro, ra) = recomputed.split_once('|').unwrap();
    assert_eq!(sa, ra, "allocated_total must equal event sum");
    assert_eq!(so, ro, "open_amount must equal original - events");
    assert_eq!(ro, "2560.0000");
    assert_eq!(ra, "500.0000");

    // The payments row for the reversed receipt flips to REVERSED; the
    // surviving one stays RECORDED (refs carry the allocation id suffix).
    let st = query_value(
        &fx,
        &format!(
            "SELECT string_agg(substring(settlement_ref from '^[^#]+') || ':' || state, ',' \
             ORDER BY settlement_ref) AS v FROM {}",
            fx.tenant.table("commercial_document_payments")
        ),
    )
    .await
    .unwrap();
    assert_eq!(st, "r-a:REVERSED,r-b:RECORDED");

    teardown(&fx).await;
}

// ---------------------------------------------------------------------------
// 9. Bounded conversion: an issued quote drafts exactly one invoice;
//    repeat conversion returns the same invoice; the converted invoice
//    issues through C02 and materializes its own open item.
// ---------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn quote_conversion_is_bounded() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("c03-conv").await else {
        panic!("docker required");
    };
    for (kind, code) in [
        (dty::DocumentKind::Invoice, "INV"),
        (dty::DocumentKind::Quote, "Q"),
    ] {
        docs::upsert_series(
            &fx.harness.registry,
            &fx.owner_ctx,
            &format!("s-{code}"),
            series(kind, code),
        )
        .await
        .unwrap();
    }

    let mut qspec = invoice_spec(&fx, fx.party_id);
    qspec.kind = dty::DocumentKind::Quote;
    let (qid, qv) = draft(&fx, "d-qc", qspec).await;
    issue(&fx, "i-qc", qid, qv).await;

    let exec = service::convert_quote(
        &fx.harness.registry,
        &fx.owner_ctx,
        "conv-1",
        ConvertQuoteSpec {
            quote_header_id: qid,
        },
    )
    .await;
    let out = committed(&exec);
    let invoice_id: Uuid = out["invoice_header_id"].as_str().unwrap().parse().unwrap();
    assert!(out["created"].as_bool().unwrap());

    // The invoice is a DRAFT carrying the quote's lines + provenance memo.
    let inv_state = query_value(
        &fx,
        &format!(
            "SELECT status || '|' || memo || '|' || source_channel AS v FROM {} WHERE header_id = '{invoice_id}'",
            fx.tenant.table("commercial_headers_v2")
        ),
    )
    .await
    .unwrap();
    assert_eq!(inv_state, "DRAFT|Converted from quote Q-2026-1|ASYNC");
    assert_eq!(
        count_where(
            &fx,
            "commercial_lines_v2",
            &format!("WHERE header_id = '{invoice_id}'")
        )
        .await,
        3
    );

    // Re-convert under a different key → same invoice, created=false.
    let exec = service::convert_quote(
        &fx.harness.registry,
        &fx.owner_ctx,
        "conv-2",
        ConvertQuoteSpec {
            quote_header_id: qid,
        },
    )
    .await;
    let out = committed(&exec);
    assert_eq!(
        out["invoice_header_id"].as_str().unwrap(),
        invoice_id.to_string()
    );
    assert!(!out["created"].as_bool().unwrap());
    assert_eq!(count_where(&fx, "ar_document_conversions", "").await, 1);

    // A quote still in DRAFT cannot convert.
    let mut qspec2 = invoice_spec(&fx, fx.party_id);
    qspec2.kind = dty::DocumentKind::Quote;
    let (qid2, _qv2) = draft(&fx, "d-qc2", qspec2).await;
    let exec = service::convert_quote(
        &fx.harness.registry,
        &fx.owner_ctx,
        "conv-3",
        ConvertQuoteSpec {
            quote_header_id: qid2,
        },
    )
    .await;
    denied(&exec, "FORBIDDEN");

    // Full loop: issue the converted invoice → open item materializes.
    let exec = docs::issue_document(
        &fx.harness.registry,
        &fx.owner_ctx,
        "i-conv",
        dty::IssueSpec {
            header_id: invoice_id,
            expected_version: 1,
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
    let exec = service::materialize_open_item(
        &fx.harness.registry,
        &fx.owner_ctx,
        "m-conv",
        MaterializeSpec {
            header_id: invoice_id,
        },
    )
    .await;
    let out = committed(&exec);
    let item_id: Uuid = out["open_item_id"].as_str().unwrap().parse().unwrap();
    let bal = query_value(
        &fx,
        &format!(
            "SELECT original_amount::text || '|' || lifecycle AS v FROM {} WHERE open_item_id = '{item_id}'",
            fx.tenant.table("ar_open_items")
        ),
    )
    .await
    .unwrap();
    assert_eq!(bal, "3060.0000|OPEN");

    // Detail-by-header read resolves the item.
    let detail = service::get_open_item_by_header(&fx.harness.registry, &fx.owner_ctx, invoice_id)
        .await
        .expect("detail")
        .expect("exists");
    assert_eq!(detail.item.open_item_id, item_id);

    // List read returns it under keyset pagination.
    let (items, cursor) = service::list_open_items(
        &fx.harness.registry,
        &fx.owner_ctx,
        receivables::rows::OpenItemFilter {
            party_id: Some(fx.party_id),
            lifecycle: Some(OpenItemLifecycle::Open),
            dispute_state: None,
            cursor: None,
            limit: 50,
        },
    )
    .await
    .expect("list");
    assert!(items.iter().any(|i| i.open_item_id == item_id));
    let _ = cursor;

    teardown(&fx).await;
}

// ---------------------------------------------------------------------------
// Review-driven regression proofs (PR #77)
// ---------------------------------------------------------------------------

/// A voided credit note must never back new allocations — whether its
/// settlement row already exists or not. Applies lock the credit's
/// header `FOR UPDATE` and require `ISSUED`, serializing against
/// `void_document`'s journal reversal.
#[tokio::test]
async fn voided_credit_cannot_apply() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("c03-voidcr").await else {
        panic!("docker required");
    };
    for (kind, code) in [
        (dty::DocumentKind::Invoice, "INV"),
        (dty::DocumentKind::CreditNote, "CN"),
    ] {
        docs::upsert_series(
            &fx.harness.registry,
            &fx.owner_ctx,
            &format!("s-{code}"),
            series(kind, code),
        )
        .await
        .unwrap();
    }
    let (hid, item) = issued_item(&fx, "vc").await;

    // Partial credit → CN gross 1888; consume 500 so the settlement
    // row exists BEFORE the void — the existing-source branch must
    // still re-check the header.
    let exec = docs::correct_document(
        &fx.harness.registry,
        &fx.owner_ctx,
        "c-vc",
        dty::CorrectSpec {
            original_header_id: Some(hid),
            expected_original_version: Some(2),
            series_id: None,
            reason: None,
            accounting_date: post_date(),
            issue_date: None,
            lines: Some(vec![line(
                "Consulting",
                "2.00000000",
                "800.00000000",
                Some("GST18"),
            )]),
            party_id: None,
            book_id: None,
            currency: None,
            correction_kind: None,
            memo: None,
            source_channel: None,
            doc_discount_percent: None,
            doc_discount_amount: None,
            approval_id: None,
        },
    )
    .await;
    let cn = committed_doc(exec);
    let cn_id: Uuid = cn["correction_header_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let exec = apply(
        &fx,
        "a-vc-1",
        SettlementSourceSpec::CreditNote {
            credit_header_id: cn_id,
        },
        vec![target(item, "500.0000")],
    )
    .await;
    committed(&exec);

    let cn_v: i64 = query_value(
        &fx,
        &format!(
            "SELECT row_version::text AS v FROM {} WHERE header_id = '{cn_id}'",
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
            header_id: cn_id,
            expected_version: cn_v,
            reason: "credit issued in error".into(),
            accounting_date: post_date(),
            book_id: Some(fx.book_id),
            approval_id: None,
        },
    )
    .await;
    committed_doc(exec);

    // Voiding the credit cascades: the 500 allocation it consumed
    // reverses (the invoice owes it again) and the settlement
    // terminalizes REVERSED — the residual never existed.
    let settlement_state = query_value(
        &fx,
        &format!(
            "SELECT lifecycle AS v FROM {} WHERE kind = 'CREDIT_NOTE' AND source_ref = '{cn_id}'",
            fx.tenant.table("ar_settlement_sources")
        ),
    )
    .await
    .unwrap();
    assert_eq!(settlement_state, "REVERSED");
    let bal = query_value(
        &fx,
        &format!(
            "SELECT open_amount::text || '|' || lifecycle AS v FROM {} WHERE open_item_id = '{item}'",
            fx.tenant.table("ar_open_items")
        ),
    )
    .await
    .unwrap();
    assert_eq!(bal, "3060.0000|OPEN");

    // The REVERSED settlement can never serve further allocations —
    // the credit's journal was reversed.
    let exec = apply(
        &fx,
        "a-vc-2",
        SettlementSourceSpec::CreditNote {
            credit_header_id: cn_id,
        },
        vec![target(item, "100.0000")],
    )
    .await;
    denied(&exec, "FORBIDDEN");

    // And the item's derived figures did not drift under the refused
    // attempt.
    let bal = query_value(
        &fx,
        &format!(
            "SELECT open_amount::text || '|' || lifecycle AS v FROM {} WHERE open_item_id = '{item}'",
            fx.tenant.table("ar_open_items")
        ),
    )
    .await
    .unwrap();
    assert_eq!(bal, "3060.0000|OPEN");
    teardown(&fx).await;
}

/// A bound settlement can only clear receivables in its own book. The
/// credit note's AR-control leg posted in its book at issue; applying it
/// against a different book's item must be refused — the schema-level
/// book binding is asserted before any allocation write.
#[tokio::test]
async fn cross_book_settlement_rejected() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("c03-xbook").await else {
        panic!("docker required");
    };
    for (kind, code) in [
        (dty::DocumentKind::Invoice, "INV"),
        (dty::DocumentKind::CreditNote, "CN"),
    ] {
        docs::upsert_series(
            &fx.harness.registry,
            &fx.owner_ctx,
            &format!("s-{code}"),
            series(kind, code),
        )
        .await
        .unwrap();
    }
    let (_hid, item) = issued_item(&fx, "xb").await;

    // A SECONDARY book — the only second-book kind `books_one_active_primary`
    // permits. Journals can no longer post onto it through the generic
    // helper (proven by `secondary_book_issue_rejected`), so the foreign
    // settlement is staged directly: the binding under test is the
    // apply-time book guard, which must hold whatever created the source.
    let book_b = Uuid::new_v4();
    provision_book(&fx, book_b, "SECONDARY").await;
    let entity_id = fx.owner_ctx.entity_id();
    let settlement_id = Uuid::new_v4();
    fx.harness
        .pool_conn()
        .await
        .execute_unprepared(&format!(
            "INSERT INTO {} (settlement_id, entity_id, kind, source_ref, \
             party_id, book_id, currency, declared_total, allocated_total, \
             residual, accounting_date, created_command_id) \
             VALUES ('{settlement_id}', '{entity_id}', 'RECEIPT', 'r-xb', \
             '{}', '{book_b}', 'USD', '500.0000', '0', '500.0000', '{POST_DATE}', \
             '{}')",
            fx.tenant.table("ar_settlement_sources"),
            fx.party_id,
            Uuid::new_v4(),
        ))
        .await
        .expect("stage foreign settlement");

    // Same party, same currency — only the book differs → refused.
    let exec = apply(
        &fx,
        "a-xb",
        receipt("r-xb", "500.0000"),
        vec![target(item, "500.0000")],
    )
    .await;
    denied(&exec, "FORBIDDEN");
    let bal = query_value(
        &fx,
        &format!(
            "SELECT open_amount::text AS v FROM {} WHERE open_item_id = '{item}'",
            fx.tenant.table("ar_open_items")
        ),
    )
    .await
    .unwrap();
    assert_eq!(bal, "3060.0000", "denied cross-book apply wrote nothing");
    teardown(&fx).await;
}

/// LM-PAR-03 — a SECONDARY book must never post through the generic
/// PRIMARY helper: issuing the credit note's journal via the primary
/// posting path rejects at the book-kind fence, before any balance on
/// the secondary book exists at all.
#[tokio::test]
async fn secondary_book_issue_rejected() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("c03-secbook").await else {
        panic!("docker required");
    };
    docs::upsert_series(
        &fx.harness.registry,
        &fx.owner_ctx,
        "s-CN",
        series(dty::DocumentKind::CreditNote, "CN"),
    )
    .await
    .unwrap();

    let book_s = Uuid::new_v4();
    provision_book(&fx, book_s, "SECONDARY").await;

    let mut spec = invoice_spec(&fx, fx.party_id);
    spec.kind = dty::DocumentKind::CreditNote;
    spec.book_id = book_s;
    spec.independent_credit_reason = Some("goodwill".into());
    spec.lines = vec![line("Goodwill", "1.00000000", "500.00000000", None)];
    let (cn_id, cn_v) = draft(&fx, "d-cns", spec).await;
    let exec = docs::issue_document(
        &fx.harness.registry,
        &fx.owner_ctx,
        "i-cns",
        dty::IssueSpec {
            header_id: cn_id,
            expected_version: cn_v,
            series_id: None,
            book_id: Some(book_s),
            accounting_date: post_date(),
            issue_date: None,
            approval_id: None,
            rate_version_id: None,
        },
    )
    .await;
    denied_doc(exec, "FORBIDDEN");

    // Nothing was committed — no event and no balance on the secondary
    // book; the helper could not contaminate the primary plan.
    let posted = query_value(
        &fx,
        &format!(
            "SELECT COUNT(*)::text AS v FROM {} WHERE book_id = '{book_s}'",
            fx.tenant.table("book_journal_lines")
        ),
    )
    .await
    .unwrap();
    assert_eq!(posted, "0");
    teardown(&fx).await;
}

/// A zero-gross invoice is legal under the C02 issue kernel — it must
/// materialize as a no-op, not violate the `original_amount > 0` CHECK.
#[tokio::test]
async fn zero_gross_invoice_materializes_as_noop() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("c03-zero").await else {
        panic!("docker required");
    };
    docs::upsert_series(
        &fx.harness.registry,
        &fx.owner_ctx,
        "s1",
        series(dty::DocumentKind::Invoice, "INV"),
    )
    .await
    .unwrap();

    let mut spec = invoice_spec(&fx, fx.party_id);
    spec.lines = vec![line("Courtesy", "1.00000000", "0.00000000", None)];
    let (hid, v) = draft(&fx, "d-z", spec).await;
    issue(&fx, "i-z", hid, v).await;

    let exec = service::materialize_open_item(
        &fx.harness.registry,
        &fx.owner_ctx,
        "m-z",
        MaterializeSpec { header_id: hid },
    )
    .await;
    let out = committed(&exec);
    assert!(
        out["open_item_id"].is_null(),
        "zero gross opens no item: {out}"
    );
    assert_eq!(
        count_where(
            &fx,
            "ar_open_items",
            &format!("WHERE origin_header_id = '{hid}'")
        )
        .await,
        0
    );
    // Replay stays convergent.
    let exec = service::materialize_open_item(
        &fx.harness.registry,
        &fx.owner_ctx,
        "m-z2",
        MaterializeSpec { header_id: hid },
    )
    .await;
    committed(&exec);
    teardown(&fx).await;
}

/// A zero-gross credit note is a legal document under the issue
/// kernel — it must issue cleanly and materialize no settlement
/// (nothing to apply), exactly like the zero-gross invoice.
#[tokio::test]
async fn zero_gross_credit_note_issues_clean() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("c03-zerocn").await else {
        panic!("docker required");
    };
    docs::upsert_series(
        &fx.harness.registry,
        &fx.owner_ctx,
        "s1",
        series(dty::DocumentKind::CreditNote, "CN"),
    )
    .await
    .unwrap();

    let mut spec = invoice_spec(&fx, fx.party_id);
    spec.kind = dty::DocumentKind::CreditNote;
    spec.independent_credit_reason = Some("goodwill".into());
    spec.payment_terms_id = None;
    spec.lines = vec![line("Courtesy", "1.00000000", "0.00000000", None)];
    let (hid, v) = draft(&fx, "d-zcn", spec).await;
    issue(&fx, "i-zcn", hid, v).await;

    // No settlement source — nothing to apply; replays converge.
    let exec = service::materialize_open_item(
        &fx.harness.registry,
        &fx.owner_ctx,
        "m-zcn",
        MaterializeSpec { header_id: hid },
    )
    .await;
    let out = committed(&exec);
    assert!(
        out["settlement_id"].is_null(),
        "zero gross opens no settlement: {out}"
    );
    assert_eq!(
        count_where(
            &fx,
            "ar_settlement_sources",
            &format!("WHERE source_ref = '{hid}'")
        )
        .await,
        0
    );
    let exec = service::materialize_open_item(
        &fx.harness.registry,
        &fx.owner_ctx,
        "m-zcn2",
        MaterializeSpec { header_id: hid },
    )
    .await;
    committed(&exec);
    assert_eq!(
        count_where(
            &fx,
            "commercial_document_credits",
            &format!("WHERE credit_header_id = '{hid}'")
        )
        .await,
        0
    );

    // A zero-gross correction of a real invoice also writes no link row
    // and its receipt carries no credit-link effect (the row it would
    // point at doesn't exist).
    docs::upsert_series(
        &fx.harness.registry,
        &fx.owner_ctx,
        "s2",
        series(dty::DocumentKind::Invoice, "INV"),
    )
    .await
    .unwrap();
    let (inv_hid, _item) = issued_item(&fx, "zcn-orig").await;
    let exec = docs::correct_document(
        &fx.harness.registry,
        &fx.owner_ctx,
        "c-zcn",
        dty::CorrectSpec {
            original_header_id: Some(inv_hid),
            expected_original_version: Some(2),
            series_id: None,
            reason: None,
            accounting_date: post_date(),
            issue_date: None,
            lines: Some(vec![line("Courtesy", "1.00000000", "0.00000000", None)]),
            party_id: None,
            book_id: None,
            currency: None,
            correction_kind: None,
            memo: None,
            source_channel: None,
            doc_discount_percent: None,
            doc_discount_amount: None,
            approval_id: None,
        },
    )
    .await;
    let cn = committed_doc(exec);
    let cn_id = cn["correction_header_id"].as_str().unwrap();
    assert_eq!(
        count_where(
            &fx,
            "commercial_document_credits",
            &format!("WHERE credit_header_id = '{cn_id}'")
        )
        .await,
        0
    );
    assert_eq!(
        count_where(
            &fx,
            "command_effects",
            "WHERE effect_kind = 'COMMERCIAL_CREDIT_LINK'"
        )
        .await,
        0
    );
    teardown(&fx).await;
}

/// Voiding a fully-settled invoice cascades: the settle's allocation
/// reverses (the receipt's money returns to unapplied residual), the
/// restored residual absorbs through VOID_ABSORB, and the item
/// terminalizes — all inside the void transaction.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn void_settled_invoice_reverses_then_absorbs() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("c03-vsettle").await else {
        panic!("docker required");
    };
    docs::upsert_series(
        &fx.harness.registry,
        &fx.owner_ctx,
        "s1",
        series(dty::DocumentKind::Invoice, "INV"),
    )
    .await
    .unwrap();
    let (hid, item) = issued_item(&fx, "vs").await;

    let exec = apply(
        &fx,
        "a-vs",
        receipt("r-vs", "3060.0000"),
        vec![target(item, "3060.0000")],
    )
    .await;
    committed(&exec);
    let exec = docs::void_document(
        &fx.harness.registry,
        &fx.owner_ctx,
        "v-vs",
        dty::VoidSpec {
            header_id: hid,
            expected_version: 2,
            reason: "issued in error".into(),
            accounting_date: post_date(),
            book_id: Some(fx.book_id),
            approval_id: None,
        },
    )
    .await;
    committed_doc(exec);

    // Item closed VOIDED; the consumed receipt is unapplied again.
    let bal = query_value(
        &fx,
        &format!(
            "SELECT lifecycle || '|' || close_kind || '|' || allocated_total::text || '|' || open_amount::text AS v \
             FROM {} WHERE open_item_id = '{item}'",
            fx.tenant.table("ar_open_items")
        ),
    )
    .await
    .unwrap();
    assert_eq!(bal, "CLOSED|VOIDED|3060.0000|0.0000");
    let receipt_residual = query_value(
        &fx,
        &format!(
            "SELECT residual::text || '|' || lifecycle AS v FROM {} WHERE kind = 'RECEIPT' AND source_ref = 'r-vs'",
            fx.tenant.table("ar_settlement_sources")
        ),
    )
    .await
    .unwrap();
    assert_eq!(receipt_residual, "3060.0000|OPEN");
    assert_eq!(
        count_where(
            &fx,
            "ar_allocation_events",
            "WHERE kind = 'REVERSAL' AND reverses_allocation_id IS NOT NULL"
        )
        .await,
        1
    );
    assert_eq!(
        count_where(
            &fx,
            "ar_settlement_sources",
            "WHERE kind = 'VOID_ABSORB' AND declared_total = 3060.0000"
        )
        .await,
        1
    );
    teardown(&fx).await;
}

/// Voiding an invoice with TWO standing allocations reverses both under
/// one command identity — each reversal needs its own identity slot or
/// the second insert PK-collides and the whole void rolls back.
#[tokio::test]
async fn void_multi_allocation_reverses_all() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("c03-vmulti").await else {
        panic!("docker required");
    };
    docs::upsert_series(
        &fx.harness.registry,
        &fx.owner_ctx,
        "s1",
        series(dty::DocumentKind::Invoice, "INV"),
    )
    .await
    .unwrap();
    let (hid, item) = issued_item(&fx, "vm").await;

    let exec = apply(
        &fx,
        "a-vm1",
        receipt("r-vm1", "2000.0000"),
        vec![target(item, "2000.0000")],
    )
    .await;
    committed(&exec);
    let exec = apply(
        &fx,
        "a-vm2",
        receipt("r-vm2", "1060.0000"),
        vec![target(item, "1060.0000")],
    )
    .await;
    committed(&exec);

    let exec = docs::void_document(
        &fx.harness.registry,
        &fx.owner_ctx,
        "v-vm",
        dty::VoidSpec {
            header_id: hid,
            expected_version: 2,
            reason: "issued in error".into(),
            accounting_date: post_date(),
            book_id: Some(fx.book_id),
            approval_id: None,
        },
    )
    .await;
    committed_doc(exec);

    // Both consumed receipts returned to unapplied cash; the item closed.
    let bal = query_value(
        &fx,
        &format!(
            "SELECT lifecycle || '|' || close_kind || '|' || open_amount::text AS v \
             FROM {} WHERE open_item_id = '{item}'",
            fx.tenant.table("ar_open_items")
        ),
    )
    .await
    .unwrap();
    assert_eq!(bal, "CLOSED|VOIDED|0.0000");
    let residuals = query_value(
        &fx,
        &format!(
            "SELECT string_agg(source_ref || '=' || residual::text || ':' || lifecycle, ',' ORDER BY source_ref) AS v \
             FROM {} WHERE kind = 'RECEIPT' AND source_ref LIKE 'r-vm%'",
            fx.tenant.table("ar_settlement_sources")
        ),
    )
    .await
    .unwrap();
    assert_eq!(residuals, "r-vm1=2000.0000:OPEN,r-vm2=1060.0000:OPEN");
    assert_eq!(
        count_where(
            &fx,
            "ar_allocation_events",
            "WHERE kind = 'REVERSAL' AND reverses_allocation_id IS NOT NULL"
        )
        .await,
        2
    );
    teardown(&fx).await;
}

/// An item whose money already moved (WRITTEN_OFF) refuses the void —
/// the write-off journal is real posting history, so unwinding it is
/// the operator's explicit reversal, never a void side effect.
#[tokio::test]
async fn void_written_off_item_denied() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("c03-vwo").await else {
        panic!("docker required");
    };
    docs::upsert_series(
        &fx.harness.registry,
        &fx.owner_ctx,
        "s1",
        series(dty::DocumentKind::Invoice, "INV"),
    )
    .await
    .unwrap();
    let (hid, item) = issued_item(&fx, "vwo").await;

    let exec = service::write_off(
        &fx.harness.registry,
        &fx.owner_ctx,
        "wo-v",
        WriteOffSpec {
            open_item_id: item,
            book_id: fx.book_id,
            accounting_date: post_date(),
            reason: "customer insolvent".into(),
        },
    )
    .await;
    committed(&exec);

    let exec = docs::void_document(
        &fx.harness.registry,
        &fx.owner_ctx,
        "v-wo",
        dty::VoidSpec {
            header_id: hid,
            expected_version: 2,
            reason: "issued in error".into(),
            accounting_date: post_date(),
            book_id: Some(fx.book_id),
            approval_id: None,
        },
    )
    .await;
    denied_doc(exec, "FORBIDDEN");

    // The whole void rolled back — the document stays ISSUED and the
    // item stays WRITTEN_OFF.
    let state = query_value(
        &fx,
        &format!(
            "SELECT h.status || '|' || i.lifecycle AS v \
             FROM {} h JOIN {} i ON i.origin_header_id = h.header_id \
             WHERE h.header_id = '{hid}'",
            fx.tenant.table("commercial_headers_v2"),
            fx.tenant.table("ar_open_items")
        ),
    )
    .await
    .unwrap();
    assert_eq!(state, "ISSUED|WRITTEN_OFF");
    teardown(&fx).await;
}

/// When a reversal reopens a still-disputed item, its collections
/// WorkItem must come back — the settle that resolved it is gone.
#[tokio::test]
async fn reversal_reopens_dispute_workitem() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("c03-wi").await else {
        panic!("docker required");
    };
    docs::upsert_series(
        &fx.harness.registry,
        &fx.owner_ctx,
        "s1",
        series(dty::DocumentKind::Invoice, "INV"),
    )
    .await
    .unwrap();
    let (_hid, item) = issued_item(&fx, "wi").await;

    let exec = service::dispute(
        &fx.harness.registry,
        &fx.owner_ctx,
        "disp-1",
        DisputeSpec {
            open_item_id: item,
            reason: "contested".into(),
            due_at: None,
        },
    )
    .await;
    committed(&exec);

    // Full receipt settles the item — the dispute WorkItem resolves.
    let exec = apply(
        &fx,
        "a-wi",
        receipt("r-wi", "3060.0000"),
        vec![target(item, "3060.0000")],
    )
    .await;
    let out = committed(&exec);
    let alloc: Uuid = out["allocations"][0]["allocation_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let wi_status = query_value(
        &fx,
        &format!(
            "SELECT string_agg(status::text, ',') AS v FROM {} WHERE dedupe_key LIKE 'ar-dispute:{item}:%' AND status = 'RESOLVED'",
            fx.tenant.table("work_items")
        ),
    )
    .await
    .unwrap();
    assert_eq!(wi_status, "RESOLVED", "settlement resolves the task");

    // Reversal reopens the item; the still-DISPUTED flag must raise a
    // fresh collections task (RESOLVED is terminal — the resolved task
    // stays as audit).
    let exec = service::reverse_allocation(
        &fx.harness.registry,
        &fx.owner_ctx,
        "rv-wi",
        ReverseSpec {
            allocation_id: alloc,
            book_id: fx.book_id,
            accounting_date: post_date(),
        },
    )
    .await;
    committed(&exec);
    let wi_status = query_value(
        &fx,
        &format!(
            "SELECT string_agg(status::text, ',') AS v FROM {} WHERE dedupe_key LIKE 'ar-dispute:{item}:%' AND status = 'OPEN'",
            fx.tenant.table("work_items")
        ),
    )
    .await
    .unwrap();
    assert_eq!(wi_status, "OPEN", "reversal re-raises the collections task");

    // The item's dispute pointer tracks the fresh task (not the
    // resolved one), and the task carries the reopened balance.
    let pointer = query_value(
        &fx,
        &format!(
            "SELECT dispute_work_item_id::text AS v FROM {} WHERE open_item_id = '{item}'",
            fx.tenant.table("ar_open_items")
        ),
    )
    .await
    .unwrap();
    let reopened_wi = query_value(
        &fx,
        &format!(
            "SELECT work_item_id::text || '|' || \
             jsonb_extract_path_text(safe_parameters::jsonb, 'open_amount') AS v \
             FROM {} WHERE dedupe_key LIKE 'ar-dispute:{item}:%' AND status = 'OPEN'",
            fx.tenant.table("work_items")
        ),
    )
    .await
    .unwrap();
    let (wi_id, wi_amount) = reopened_wi.split_once('|').unwrap();
    assert_eq!(pointer, wi_id, "item points at the fresh task");
    assert_eq!(wi_amount, "3060.0000", "task carries the reopened balance");
    teardown(&fx).await;
}

/// `list_open_items` must paginate correctly when the caller's limit
/// exceeds the 200-row clamp — the full clamp page still yields the
/// next keyset cursor.
#[tokio::test]
async fn list_cursor_survives_oversized_limit() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("c03-page").await else {
        panic!("docker required");
    };
    docs::upsert_series(
        &fx.harness.registry,
        &fx.owner_ctx,
        "s1",
        series(dty::DocumentKind::Invoice, "INV"),
    )
    .await
    .unwrap();
    let (hid, item) = issued_item(&fx, "pg").await;

    // 205 extra open items cloned from the live row — origin_header_id
    // is a real FK, so clone the issued header first (new document
    // numbers; sequence/fiscal keys nulled to dodge its unique index).
    let header_cols = query_value(
        &fx,
        &format!(
            "SELECT string_agg(column_name, ',' ORDER BY ordinal_position) AS v \
             FROM information_schema.columns \
             WHERE table_schema = '{}' AND table_name = 'commercial_headers_v2'",
            fx.tenant.schema
        ),
    )
    .await
    .unwrap();
    let header_exprs = header_cols
        .split(',')
        .map(|c| match c {
            "header_id" => "uuid_generate_v4()".to_string(),
            "document_number" => "'PG-' || g".to_string(),
            "sequence_number" | "fiscal_year_key" => "NULL".to_string(),
            _ => c.to_string(),
        })
        .collect::<Vec<_>>()
        .join(",");
    fx.harness
        .pool_conn()
        .await
        .execute_unprepared(&format!(
            "INSERT INTO {} ({header_cols}) SELECT {header_exprs} \
             FROM {} h, generate_series(1,205) g WHERE h.header_id = '{hid}'",
            fx.tenant.table("commercial_headers_v2"),
            fx.tenant.table("commercial_headers_v2"),
        ))
        .await
        .expect("header clone seed");
    fx.harness
        .pool_conn()
        .await
        .execute_unprepared(&format!(
            "INSERT INTO {} \
             (open_item_id, entity_id, origin_header_id, party_id, book_id, \
              document_number, currency, original_amount, posted_date, due_date, \
              early_discount_percent, early_discount_before, \
              control_account_id, control_account_number, issue_journal_id, \
              snapshot_digest, lifecycle, dispute_state, \
              allocated_total, open_amount, event_seq, created_command_id) \
             SELECT uuid_generate_v4(), i.entity_id, h.header_id, i.party_id, i.book_id, \
              h.document_number, i.currency, '100.0000', i.posted_date, i.due_date, \
              i.early_discount_percent, i.early_discount_before, \
              i.control_account_id, i.control_account_number, i.issue_journal_id, \
              i.snapshot_digest, 'OPEN', 'NONE', 0, '100.0000', 1, i.created_command_id \
             FROM {} h JOIN {} i ON i.open_item_id = '{item}' \
             WHERE h.document_number LIKE 'PG-%'",
            fx.tenant.table("ar_open_items"),
            fx.tenant.table("commercial_headers_v2"),
            fx.tenant.table("ar_open_items"),
        ))
        .await
        .expect("clone seed");

    // limit 500 clamps to 200 — the full page still carries a cursor.
    let (page1, cursor) = service::list_open_items(
        &fx.harness.registry,
        &fx.owner_ctx,
        receivables::rows::OpenItemFilter {
            party_id: None,
            lifecycle: None,
            dispute_state: None,
            cursor: None,
            limit: 500,
        },
    )
    .await
    .expect("page 1");
    assert_eq!(page1.len(), 200);
    let cursor = cursor.expect("a full clamp page must carry a cursor");

    let (page2, cursor2) = service::list_open_items(
        &fx.harness.registry,
        &fx.owner_ctx,
        receivables::rows::OpenItemFilter {
            party_id: None,
            lifecycle: None,
            dispute_state: None,
            cursor: Some(cursor),
            limit: 500,
        },
    )
    .await
    .expect("page 2");
    assert_eq!(page2.len(), 6, "206 items minus the 200-row page");
    assert!(cursor2.is_none());
    teardown(&fx).await;
}
