//! C02 real-Postgres proofs for the shared document kernel (handoff
//! §10.2–§10.4, §25): draft→issue atomicity (a failed issue posts
//! nothing — no journal, no number, no snapshot), concurrent number
//! allocation with no duplicates and no gaps, frozen issued facts
//! rejected by the write-once guards, correction commands bound to the
//! original, void = mirrored reversal journal, cancel-replace in one
//! command, and the fulfillment axis — all through the real
//! `uow::execute` with receipts.
//!
//! `#[path]`-include of the module's own `mod.rs` — identical bytes to
//! the post-wiring build (`super::` inside resolves under `documents`,
//! `crate::` through the shims). The tenant DDL the tests apply is the
//! same byte-identical `documents::ddl::TENANT_DDL` proposed for the
//! tenant_template migration.

mod common;
mod finance_harness;

use std::collections::BTreeSet;
use std::sync::Arc;

// C02 is wired into core_lib — the suite exercises the canonical module
// (its issue hook now materializes AR rows via finance::receivables).
mod documents {
    pub use core_lib::finance::commercial::documents::*;
}

use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, Statement};
use uuid::Uuid;

use core_lib::finance::commands::uow::Execution;
use core_lib::finance::{authorization, context, identity};
use core_lib::workspaces::OWNER_SCOPES;
use finance_harness::barriers::RaceGate;
use finance_harness::fixtures::{FinanceHarness, TenantFixture};

use documents::error::DocumentError;
use documents::service;
use documents::types::*;

fn skip() -> bool {
    common::docker_tests_disabled()
}

const POST_DATE: &str = "2026-06-15";

// ---------------------------------------------------------------------------
// fixture — pool tenant, catalog + owner, entity + book + OPEN fiscal
// period, every kernel DDL layer, the documents DDL, a seeded chart +
// account-role bindings + tax codes + payment terms + a party.
// ---------------------------------------------------------------------------

struct Fx {
    harness: FinanceHarness,
    tenant: TenantFixture,
    entity_id: Uuid,
    book_id: Uuid,
    party_id: Uuid,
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
    // OWNER_SCOPES (the REST perimeter set) lacks `invoice:approve`, which
    // gates INVOICE_ISSUE/INVOICE_CORRECT/BILL_APPROVE — grant it so the
    // fixture owner exercises the full document lifecycle.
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
    // The C02 bytes-under-test — same file as the proposed migration.
    ht.exec(documents::ddl::TENANT_DDL)
        .await
        .expect("documents ddl");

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
         ('1400','Tax receivable','ASSET',0,true)",
    )
    .await
    .expect("chart seed");

    // Tax codes the adapter loads in-transaction.
    ht.exec(
        "INSERT INTO tax_codes (code, name, jurisdiction, inclusive, components, is_active) \
         VALUES \
         ('GST18','GST 18','IN',false,'[{\"name\":\"CGST\",\"rate\":\"9\",\"account_number\":\"2300\"},{\"name\":\"SGST\",\"rate\":\"9\",\"account_number\":\"2300\"}]',true), \
         ('VAT20','VAT 20','GB',false,'[{\"name\":\"VAT\",\"rate\":\"20\",\"account_number\":\"2300\"}]',true), \
         ('INCL15','Inclusive 15','US',true,'[{\"name\":\"SALES\",\"rate\":\"15\",\"account_number\":\"2300\"}]',true)",
    )
    .await
    .expect("tax codes seed");

    let party_id = Uuid::new_v4();
    let cmd = Uuid::new_v4();
    ht.exec(&format!(
        "INSERT INTO parties (party_id, entity_id, display_name, party_kind, \
         created_command_id, created_by_kind, created_by_id) \
         VALUES ('{party_id}', '{}', 'Acme Corp', 'ORGANIZATION', '{cmd}', 'USER', '{owner}')",
        mapped.entity_id
    ))
    .await
    .expect("party seed");
    ht.exec(&format!(
        "INSERT INTO party_roles (party_role_id, entity_id, party_id, role, opened_command_id) \
         VALUES ('{}', '{}', '{party_id}', 'CUSTOMER', '{cmd}')",
        Uuid::new_v4(),
        mapped.entity_id
    ))
    .await
    .expect("party role seed");
    ht.exec(&format!(
        "INSERT INTO party_roles (party_role_id, entity_id, party_id, role, opened_command_id) \
         VALUES ('{}', '{}', '{party_id}', 'VENDOR', '{cmd}')",
        Uuid::new_v4(),
        mapped.entity_id
    ))
    .await
    .expect("vendor role seed");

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

    // Account-role bindings (own tx — they need chart ids).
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
            correlation_id: Some("corr-c02".into()),
            causation_id: None,
        },
    )
    .await
    .expect("owner ctx");

    Some(Fx {
        harness,
        tenant,
        entity_id: mapped.entity_id,
        book_id: book.id,
        party_id,
        terms_id,
        owner_ctx,
    })
}

async fn catalog_insert_user(h: &FinanceHarness, user: Uuid) {
    h.registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.users (id,email,password_hash,first_name,last_name) \
             VALUES ('{user}','{user}@documents.test','!external-auth','','') \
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

fn committed(exec: &Result<Execution, DocumentError>) -> serde_json::Value {
    let exec = exec.as_ref().expect("execution");
    // Replay carries the recorded receipt byte-for-byte — same assertion.
    let receipt = match exec {
        Execution::Committed { receipt, .. } | Execution::Replay { receipt, .. } => receipt,
    };
    assert_eq!(receipt.state.as_str(), "SUCCEEDED", "{receipt:?}");
    receipt.result.clone().expect("result json")
}

fn denied(exec: &Result<Execution, DocumentError>, code: &str) {
    match exec {
        Ok(Execution::Committed { receipt, .. }) => {
            assert_eq!(receipt.state.as_str(), "DENIED", "{receipt:?}");
            assert_eq!(receipt.error_code.as_deref(), Some(code), "{receipt:?}");
        }
        Err(e) => assert_eq!(e.code(), code, "{e:?}"),
        other => panic!("expected denied, got {other:?}"),
    }
}

/// Teardown must clear the catalog rows referencing `tenants` first —
/// legal_entity_directory/service_principals/entity_memberships hold
/// non-cascade FKs back to the tenant row. `entity_memberships` has no
/// tenant_id column — delete it via the entity directory.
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
// spec builders
// ---------------------------------------------------------------------------

fn series(kind: DocumentKind, code: &str) -> SeriesUpsertSpec {
    SeriesUpsertSpec {
        kind,
        code: code.into(),
        label: format!("{code} series"),
        prefix: format!("{code}-2026-"),
        fiscal_profile: FiscalProfile::Strict,
        numbering_scope: NumberingScope::Continuous,
        next_number_start: 1,
        requires_approval: false,
        is_active: true,
    }
}

fn line(desc: &str, qty: &str, price: &str, tax: Option<&str>) -> DraftLineSpec {
    DraftLineSpec {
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

fn invoice_spec(fx: &Fx) -> DraftSpec {
    DraftSpec {
        tax: Default::default(),
        kind: DocumentKind::Invoice,
        party_id: fx.party_id,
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

async fn draft(fx: &Fx, key: &str, spec: DraftSpec) -> (Uuid, i64) {
    let exec = service::draft_document(&fx.harness.registry, &fx.owner_ctx, key, spec)
        .await
        .expect("draft command");
    let r = committed(&Ok(exec));
    (
        r["header_id"].as_str().unwrap().parse().unwrap(),
        r["row_version"].as_i64().unwrap(),
    )
}

async fn issue(fx: &Fx, key: &str, header_id: Uuid, version: i64) -> serde_json::Value {
    let exec = service::issue_document(
        &fx.harness.registry,
        &fx.owner_ctx,
        key,
        IssueSpec {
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
    committed(&Ok(exec))
}

// ---------------------------------------------------------------------------
// 1. Happy path: draft → issue → journal + snapshot + schedule +
//    fulfillment + evidence, all in one transaction.
// ---------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn draft_issue_posts_atomically() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("c02-happy").await else {
        panic!("docker required");
    };

    let s = service::upsert_series(
        &fx.harness.registry,
        &fx.owner_ctx,
        "series-inv-1",
        series(DocumentKind::Invoice, "INV"),
    )
    .await
    .expect("series upsert");
    committed(&Ok(s));

    let (hid, v) = draft(&fx, "draft-1", invoice_spec(&fx)).await;
    let out = issue(&fx, "issue-1", hid, v).await;

    assert_eq!(out["document_number"].as_str().unwrap(), "INV-2026-1");
    assert_eq!(out["sequence_number"].as_i64().unwrap(), 1);
    // 2 × 1000 × 18% + 500 × 20% + 100 × 0% = 360 + 100 + 0 = 460 tax;
    // gross 2600 + 460 = 3060.
    assert_eq!(out["net_total"].as_str().unwrap(), "2600.0000");
    assert_eq!(out["tax_total"].as_str().unwrap(), "460.0000");
    assert_eq!(out["gross_total"].as_str().unwrap(), "3060.0000");

    // Journal: DR 1200 3060 | CR 4000 2600 (revenue grouped per account) |
    // CR 2300 180 (CGST), CR 2300 180 (SGST), CR 2300 100 (VAT).
    let dr = query_value(
        &fx,
        &format!(
            "SELECT debit_amount::text AS v FROM {} WHERE journal_id = '{}' AND account_number = '1200'",
            fx.tenant.table("book_journal_lines"),
            out["journal_id"].as_str().unwrap()
        ),
    )
    .await
    .unwrap();
    assert_eq!(dr, "3060.0000");
    let cr_count = count_where(
        &fx,
        "book_journal_lines",
        &format!(
            "WHERE journal_id = '{}' AND credit_amount > 0",
            out["journal_id"].as_str().unwrap()
        ),
    )
    .await;
    assert_eq!(cr_count, 4); // 1 grouped revenue net + 3 tax components
                             // HC03: on the canonical lane the tax attribution lives in
                             // `book_journal_lines.tax_snapshot` — the legacy `tax_postings` table
                             // stays empty.
    let tax_postings = count_where(
        &fx,
        "book_journal_lines",
        &format!(
            "WHERE journal_id = '{}' AND tax_snapshot IS NOT NULL",
            out["journal_id"].as_str().unwrap()
        ),
    )
    .await;
    assert_eq!(tax_postings, 3);

    // Header froze the fact set.
    let status = query_value(
        &fx,
        &format!(
            "SELECT status || ':' || coalesce(snapshot_digest IS NOT NULL, false)::text AS v \
             FROM {} WHERE header_id = '{hid}'",
            fx.tenant.table("commercial_headers_v2")
        ),
    )
    .await
    .unwrap();
    assert_eq!(status, "ISSUED:true");

    // Schedule row from payment terms (Net 30 → 2026-07-15; 2.5% by
    // 2026-06-25).
    let due = query_value(
        &fx,
        &format!(
            "SELECT due_date::text || '|' || amount::text || '|' || \
             coalesce(early_discount_percent::text,'-') AS v \
             FROM {} WHERE header_id = '{hid}'",
            fx.tenant.table("commercial_document_schedules")
        ),
    )
    .await
    .unwrap();
    assert_eq!(due, "2026-07-15|3060.0000|2.500000");

    // Evidence snapshot exists + durable snapshot row holds the payload.
    assert_eq!(
        count_where(
            &fx,
            "evidence_objects",
            &format!(
                "WHERE checksum_sha256 = '{}'",
                out["snapshot_digest"].as_str().unwrap()
            )
        )
        .await,
        1
    );
    let snap = query_value(
        &fx,
        &format!(
            "SELECT encode(sha256(convert_to('ledgermind/finance/commercial/document-snapshot/v1', 'UTF8') || decode('00', 'hex') || payload::bytea), 'hex') || '|' || length(payload)::text AS v \
             FROM {} WHERE header_id = '{hid}'",
            fx.tenant.table("commercial_document_snapshots")
        ),
    )
    .await
    .unwrap();
    let snap_digest = snap.split('|').next().unwrap().to_string();
    assert_eq!(snap_digest, out["snapshot_digest"].as_str().unwrap());
    assert_eq!(
        count_where(
            &fx,
            "commercial_document_fulfillments",
            &format!("WHERE header_id = '{hid}' AND state = 'NOT_STARTED'")
        )
        .await,
        1
    );

    teardown(&fx).await;
}

// ---------------------------------------------------------------------------
// 2. Failed issue posts NOTHING — an error after number allocation must
//    roll the counter back too (the number is released, never gapped).
// ---------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn failed_issue_leaves_nothing_posted() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("c02-fail").await else {
        panic!("docker required");
    };
    service::upsert_series(
        &fx.harness.registry,
        &fx.owner_ctx,
        "s1",
        series(DocumentKind::Invoice, "INV"),
    )
    .await
    .unwrap();

    // Delete the AR_CONTROL role mapping between draft and issue: the
    // posting plan then fails (role_unmapped) AFTER the number was
    // allocated — the deepest point a failure can still roll everything
    // back, including the counter.
    let (hid, v) = draft(&fx, "d-bad", invoice_spec(&fx)).await;
    let mapping_id: String = query_value(
        &fx,
        &format!(
            "SELECT account_role_mapping_id::text AS v FROM {} \
             WHERE book_id = '{}' AND account_role = 'AR_CONTROL'",
            fx.tenant.table("account_role_mappings"),
            fx.book_id
        ),
    )
    .await
    .unwrap();
    fx.harness
        .pool_conn()
        .await
        .execute_unprepared(&format!(
            "DELETE FROM {} WHERE account_role_mapping_id = '{mapping_id}'",
            fx.tenant.table("account_role_mappings")
        ))
        .await
        .unwrap();
    let exec = service::issue_document(
        &fx.harness.registry,
        &fx.owner_ctx,
        "i-bad",
        IssueSpec {
            header_id: hid,
            expected_version: v,
            series_id: None,
            book_id: Some(fx.book_id),
            accounting_date: post_date(),
            issue_date: None,
            approval_id: None,
            rate_version_id: None,
        },
    )
    .await;
    denied(&exec, "DEPENDENCY_UNAVAILABLE");

    // Nothing leaked: still DRAFT, no journal, no snapshot, no number,
    // counter still at 1 → the NEXT issue gets INV-2026-1.
    let hid_status = query_value(
        &fx,
        &format!(
            "SELECT status || ':' || coalesce(document_number,'-') AS v FROM {} WHERE header_id = '{hid}'",
            fx.tenant.table("commercial_headers_v2")
        ),
    )
    .await
    .unwrap();
    assert_eq!(hid_status, "DRAFT:-");
    assert_eq!(count_where(&fx, "book_journals", "").await, 0);
    assert_eq!(count_where(&fx, "evidence_objects", "").await, 0);

    // Restore the mapping; the next issue must reuse the released number.
    fx.harness
        .pool_conn()
        .await
        .execute_unprepared(&format!(
            "INSERT INTO {} (account_role_mapping_id, entity_id, book_id, account_role, \
             account_id) \
             SELECT '{}', '{}', '{}', 'AR_CONTROL', id FROM {} \
             WHERE account_number = '1200'",
            fx.tenant.table("account_role_mappings"),
            Uuid::new_v4(),
            fx.entity_id,
            fx.book_id,
            fx.tenant.table("chart_of_accounts"),
        ))
        .await
        .unwrap();
    let (good, gv) = draft(&fx, "d-good", invoice_spec(&fx)).await;
    let out = issue(&fx, "i-good", good, gv).await;
    assert_eq!(out["document_number"].as_str().unwrap(), "INV-2026-1");

    teardown(&fx).await;
}

// ---------------------------------------------------------------------------
// 3. Concurrent numbering: 8 parallel issues on one series allocate 1..8
//    — no duplicates, no gaps, exactly one counter row.
// ---------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn concurrent_numbering_has_no_duplicates_or_gaps() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("c02-race").await else {
        panic!("docker required");
    };
    service::upsert_series(
        &fx.harness.registry,
        &fx.owner_ctx,
        "s1",
        series(DocumentKind::Invoice, "INV"),
    )
    .await
    .unwrap();

    const N: usize = 8;
    let mut ids = Vec::new();
    for i in 0..N {
        let (hid, v) = draft(&fx, &format!("d-race-{i}"), invoice_spec(&fx)).await;
        ids.push((hid, v));
    }

    let gate = Arc::new(RaceGate::new(N));
    let mut handles = Vec::new();
    for (i, (hid, v)) in ids.into_iter().enumerate() {
        let reg = fx.harness.registry.clone();
        let ctx = fx.owner_ctx.clone();
        let book = fx.book_id;
        let g = gate.clone();
        handles.push(tokio::spawn(async move {
            g.wait().await;
            service::issue_document(
                &reg,
                &ctx,
                &format!("i-race-{i}"),
                IssueSpec {
                    header_id: hid,
                    expected_version: v,
                    series_id: None,
                    book_id: Some(book),
                    accounting_date: post_date(),
                    issue_date: None,
                    approval_id: None,
                    rate_version_id: None,
                },
            )
            .await
        }));
    }
    let mut numbers = BTreeSet::new();
    for h in handles {
        let exec = h.await.unwrap();
        let out = committed(&exec);
        numbers.insert(out["sequence_number"].as_i64().unwrap());
    }
    let expected: BTreeSet<i64> = (1..=N as i64).collect();
    assert_eq!(numbers, expected, "exactly 1..N, no dups, no gaps");
    assert_eq!(count_where(&fx, "commercial_series_counters", "").await, 1);
    assert_eq!(count_where(&fx, "book_journals", "").await, N as i64);

    teardown(&fx).await;
}

// ---------------------------------------------------------------------------
// 4. Frozen facts: the write-once guard rejects in-place edits on issued
//    headers + lines; update uses the optimistic version gate on drafts.
// ---------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn frozen_snapshot_rejects_in_place_edits() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("c02-frozen").await else {
        panic!("docker required");
    };
    service::upsert_series(
        &fx.harness.registry,
        &fx.owner_ctx,
        "s1",
        series(DocumentKind::Invoice, "INV"),
    )
    .await
    .unwrap();
    let (hid, v) = draft(&fx, "d1", invoice_spec(&fx)).await;
    issue(&fx, "i1", hid, v).await;

    // Direct UPDATE on the frozen columns must trip the guard trigger.
    let pool = fx.harness.pool_conn().await;
    let err = pool
        .execute_unprepared(&format!(
            "UPDATE {} SET gross_total = 1 WHERE header_id = '{hid}'",
            fx.tenant.table("commercial_headers_v2")
        ))
        .await;
    assert!(err.is_err(), "frozen UPDATE must fail");
    let err = pool
        .execute_unprepared(&format!(
            "UPDATE {} SET net_amount = 1 WHERE header_id = '{hid}'",
            fx.tenant.table("commercial_lines_v2")
        ))
        .await;
    assert!(err.is_err(), "frozen line UPDATE must fail");
    // Voided docs stay frozen for number/history.
    let totals = query_value(
        &fx,
        &format!(
            "SELECT gross_total::text AS v FROM {} WHERE header_id = '{hid}'",
            fx.tenant.table("commercial_headers_v2")
        ),
    )
    .await
    .unwrap();
    assert_eq!(totals, "3060.0000");

    // Stale-version update on a live draft is a VERSION_CONFLICT.
    let (hid2, v2) = draft(&fx, "d2", invoice_spec(&fx)).await;
    let exec = service::update_document(
        &fx.harness.registry,
        &fx.owner_ctx,
        "u2",
        UpdateDraftSpec {
            tax: Default::default(),
            header_id: hid2,
            expected_version: v2 + 7,
            party_id: None,
            series_id: None,
            currency: None,
            payment_terms_id: None,
            due_date: None,
            independent_credit_reason: None,
            doc_discount_percent: None,
            doc_discount_amount: None,
            memo: Some("nope".into()),
            lines: None,
        },
    )
    .await;
    denied(&exec, "VERSION_CONFLICT");

    teardown(&fx).await;
}

// ---------------------------------------------------------------------------
// 5. Corrections: `correct` issues a CREDIT_NOTE bound to the original +
//    posts the mirrored journal; `void` preserves the number and posts
//    the exact reversal; `cancel_replace` does both atomically.
// ---------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn corrections_void_and_cancel_replace() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("c02-correct").await else {
        panic!("docker required");
    };
    for (kind, code) in [
        (DocumentKind::Invoice, "INV"),
        (DocumentKind::CreditNote, "CN"),
    ] {
        service::upsert_series(
            &fx.harness.registry,
            &fx.owner_ctx,
            &format!("s-{code}"),
            series(kind, code),
        )
        .await
        .unwrap();
    }
    let (hid, v) = draft(&fx, "d1", invoice_spec(&fx)).await;
    issue(&fx, "i1", hid, v).await;

    // Correct → CREDIT_NOTE issued, linked, mirrored journal (DR revenue,
    // DR tax, CR AR).
    let exec = service::correct_document(
        &fx.harness.registry,
        &fx.owner_ctx,
        "c1",
        CorrectSpec {
            original_header_id: Some(hid),
            expected_original_version: Some(2),
            series_id: None,
            reason: None,
            accounting_date: post_date(),
            issue_date: None,
            lines: None,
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
    let out = committed(&exec);
    let cn_id: Uuid = out["correction_header_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    assert_eq!(out["document_number"].as_str().unwrap(), "CN-2026-1");
    assert_eq!(
        count_where(
            &fx,
            "commercial_document_credits",
            &format!("WHERE credit_header_id = '{cn_id}' AND target_header_id = '{hid}'")
        )
        .await,
        1
    );
    // Credit journal mirrors: CR 1200 3060.
    let cn_journal = out["journal_id"].as_str().unwrap();
    let cr = query_value(
        &fx,
        &format!(
            "SELECT credit_amount::text AS v FROM {} WHERE journal_id = '{cn_journal}' AND account_number = '1200'",
            fx.tenant.table("book_journal_lines")
        ),
    )
    .await
    .unwrap();
    assert_eq!(cr, "3060.0000");

    // Void the credit note → reversal journal + VOID status; number kept.
    let exec = service::void_document(
        &fx.harness.registry,
        &fx.owner_ctx,
        "v1",
        VoidSpec {
            header_id: cn_id,
            expected_version: 2,
            reason: "issued in error".into(),
            accounting_date: post_date(),
            book_id: Some(fx.book_id),
            approval_id: None,
        },
    )
    .await;
    let vout = committed(&exec);
    assert!(vout["void_journal_id"].as_str().is_some());
    let cn_status = query_value(
        &fx,
        &format!(
            "SELECT status || ':' || document_number AS v FROM {} WHERE header_id = '{cn_id}'",
            fx.tenant.table("commercial_headers_v2")
        ),
    )
    .await
    .unwrap();
    assert_eq!(cn_status, "VOID:CN-2026-1");
    // Void clears the due schedule — nothing left collectible.
    assert_eq!(
        count_where(
            &fx,
            "commercial_document_schedules",
            &format!("WHERE header_id = '{cn_id}' AND state <> 'CANCELLED'")
        )
        .await,
        0
    );

    // Void again → FORBIDDEN (void ≠ re-void; guard + status gate).
    let exec = service::void_document(
        &fx.harness.registry,
        &fx.owner_ctx,
        "v2",
        VoidSpec {
            header_id: cn_id,
            expected_version: 3,
            reason: "again".into(),
            accounting_date: post_date(),
            book_id: Some(fx.book_id),
            approval_id: None,
        },
    )
    .await;
    denied(&exec, "FORBIDDEN");

    // Cancel-replace the original invoice → VOID + corrected_by + new
    // issued doc, in one command.
    let exec = service::cancel_replace(
        &fx.harness.registry,
        &fx.owner_ctx,
        "cr1",
        CancelReplaceSpec {
            original_document_id: hid,
            expected_original_version: 2,
            void_reason: "wrong amount".into(),
            accounting_date: post_date(),
            book_id: Some(fx.book_id),
            lines: Some(vec![line(
                "Consulting",
                "2.00000000",
                "1500.00000000",
                Some("GST18"),
            )]),
            memo: None,
            due_date: None,
            approval_id: None,
        },
    )
    .await;
    let out = committed(&exec);
    assert_eq!(out["voided_header_id"].as_str().unwrap(), hid.to_string());
    assert_eq!(
        out["replacement_document_number"].as_str().unwrap(),
        "INV-2026-2"
    );
    let pointer = query_value(
        &fx,
        &format!(
            "SELECT status || ':' || corrected_by_header_id::text AS v FROM {} WHERE header_id = '{hid}'",
            fx.tenant.table("commercial_headers_v2")
        ),
    )
    .await
    .unwrap();
    assert_eq!(
        pointer,
        format!("VOID:{}", out["replacement_header_id"].as_str().unwrap())
    );

    teardown(&fx).await;
}

// ---------------------------------------------------------------------------
// 6. Quotes: number + snapshot but NO journal (non-posting kind); idem
//    replay of draft returns the same header; fulfillment moves through
//    PARTIAL → FULFILLED and rejects CANCELLED afterwards.
// ---------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn quote_fulfillment_and_idempotent_draft() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("c02-quote").await else {
        panic!("docker required");
    };
    service::upsert_series(
        &fx.harness.registry,
        &fx.owner_ctx,
        "s-q",
        series(DocumentKind::Quote, "Q"),
    )
    .await
    .unwrap();

    let mut qspec = invoice_spec(&fx);
    qspec.kind = DocumentKind::Quote;
    qspec.payment_terms_id = None;
    let (qid, qv) = draft(&fx, "q1", qspec.clone()).await;

    // Same idempotency key → same draft header (replay-safe create).
    let exec = service::draft_document(&fx.harness.registry, &fx.owner_ctx, "q1", qspec)
        .await
        .expect("replay draft");
    let r = committed(&Ok(exec));
    assert_eq!(r["header_id"].as_str().unwrap(), qid.to_string());

    let out = issue(&fx, "i-q1", qid, qv).await;
    assert_eq!(out["document_number"].as_str().unwrap(), "Q-2026-1");
    assert!(out["journal_id"].is_null(), "quote must not post");
    assert_eq!(count_where(&fx, "book_journals", "").await, 0);

    // Fulfillment axis.
    let fid = query_value(
        &fx,
        &format!(
            "SELECT fulfillment_id::text || ':' || row_version::text AS v FROM {} WHERE header_id = '{qid}'",
            fx.tenant.table("commercial_document_fulfillments")
        ),
    )
    .await
    .unwrap();
    let fv: i64 = fid.split(':').nth(1).unwrap().parse().unwrap();
    let exec = service::fulfill_document(
        &fx.harness.registry,
        &fx.owner_ctx,
        "f1",
        FulfillSpec {
            header_id: qid,
            expected_fulfillment_version: fv,
            state: FulfillmentState::Partial,
            quantity_fulfilled: Decimal::new(15, 1),
            lines: Vec::new(),
            warehouse_id: None,
            location_id: None,
            delivery_date: None,
            book_id: None,
        },
    )
    .await;
    let r = committed(&exec);
    assert_eq!(r["state"].as_str().unwrap(), "PARTIAL");
    let fv2 = r["row_version"].as_i64().unwrap();
    let exec = service::fulfill_document(
        &fx.harness.registry,
        &fx.owner_ctx,
        "f2",
        FulfillSpec {
            header_id: qid,
            expected_fulfillment_version: fv2,
            state: FulfillmentState::Fulfilled,
            quantity_fulfilled: Decimal::new(4, 0),
            lines: Vec::new(),
            warehouse_id: None,
            location_id: None,
            delivery_date: None,
            book_id: None,
        },
    )
    .await;
    let r2 = committed(&exec);
    let fv3 = r2["row_version"].as_i64().unwrap();
    // Terminal → any further transition denied even with the live version.
    let exec = service::fulfill_document(
        &fx.harness.registry,
        &fx.owner_ctx,
        "f3",
        FulfillSpec {
            header_id: qid,
            expected_fulfillment_version: fv3,
            state: FulfillmentState::Cancelled,
            quantity_fulfilled: Decimal::ZERO,
            lines: Vec::new(),
            warehouse_id: None,
            location_id: None,
            delivery_date: None,
            book_id: None,
        },
    )
    .await;
    match exec {
        Ok(Execution::Committed { receipt, .. }) => {
            assert_eq!(receipt.state.as_str(), "DENIED")
        }
        Err(e) => assert_eq!(e.code(), "FORBIDDEN"),
        _ => panic!("terminal fulfill must fail"),
    }

    teardown(&fx).await;
}
