//! Shared proofs for document tax provenance (roadmap Phase 5c, slice 1,
//! `.kiro/specs/india-tax-determination/`). Included by BOTH
//! `tests/tax_determination_db.rs` (any Postgres, no Docker) and
//! `tests-container/tests/tax_determination.rs` (Docker suite), so the same
//! assertions run in CI and on a developer machine. Each case takes the
//! registry plus one freshly provisioned owner tenant and asserts through the
//! public `core_lib` API and plain SQL over the tenant schema.
//!
//! The four properties here are real `proptest` runs: every generated case
//! drafts and issues documents through the real command path against a real
//! Postgres, so the cases run through [`check`], which drives a proptest
//! runner from inside the multi-thread test runtime.

#![allow(dead_code)]

use std::future::Future;

use core_lib::auth::TenantContext;
use core_lib::db::DbRegistry;
use core_lib::finance::authorization::{self, ResolvedExecutionContext};
use core_lib::finance::commands::uow::Execution;
use core_lib::finance::commercial::documents::rows;
use core_lib::finance::commercial::documents::service;
use core_lib::finance::commercial::documents::types::*;
use core_lib::finance::commercial::master_data::service as md;
use core_lib::finance::commercial::master_data::types::{CatalogItemKind, CatalogItemSpec};
use core_lib::finance::context::{self, AccountingDate};
use core_lib::finance::fx::service as fx_service;
use core_lib::finance::fx::types::ManualRateSpec;
use core_lib::finance::identity;
use core_lib::tax::commands as tax_cmd;
use core_lib::tax::pack::builtin_packs;
use core_lib::tax::EnableRequest;
use core_lib::workspaces::OWNER_SCOPES;
use proptest::prelude::*;
use proptest::test_runner::{Config, TestCaseError, TestRunner};
use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DatabaseBackend, Statement, TransactionTrait};
use sea_orm_migration::MigratorTrait;
use serde_json::Value as Json;
use uuid::Uuid;

/// Every document in these cases posts on this date, inside the one open
/// fiscal period the tenant is built with.
pub const POST_DATE: &str = "2026-06-15";

/// The pending migration under test (its name in `seaql_migrations`).
const MIGRATION: &str = "m20261120_000300_document_tax_determination";

/// A provisioned pool tenant: its schema, a `TenantContext`, a resolved
/// owner execution context (entity, primary book, owner scopes) and the
/// party and items every case drafts against.
pub struct Tenant {
    pub schema: String,
    pub tctx: TenantContext,
    pub ctx: ResolvedExecutionContext,
    pub book_id: Uuid,
    /// One party that is both a customer and a vendor.
    pub party_id: Uuid,
    /// An item with HSN `998314` and tax category `gst-18`.
    pub item_a: Uuid,
    /// An item with HSN `8471` and no tax category.
    pub item_b: Uuid,
}

// ---------------------------------------------------------------------------
// plumbing
// ---------------------------------------------------------------------------

pub fn committed(execution: Execution, what: &str) -> Json {
    match execution {
        Execution::Committed { receipt, .. } => {
            assert_eq!(receipt.state.as_str(), "SUCCEEDED", "{what}: {receipt:?}");
            receipt.result.clone().expect("result")
        }
        Execution::Replay { .. } => panic!("{what}: unexpected replay"),
    }
}

fn key(label: &str) -> String {
    format!("{label}-{}", Uuid::new_v4())
}

fn date(s: &str) -> AccountingDate {
    AccountingDate::parse(s).expect("date")
}

/// Run SQL inside the tenant's schema and commit.
pub async fn exec(reg: &DbRegistry, schema: &str, sql: &str) {
    let conn = reg.dedicated_tenant_pool_connection().await.expect("conn");
    let tx = conn.begin().await.expect("begin");
    tx.execute_unprepared(&format!("SET LOCAL search_path TO \"{schema}\", public"))
        .await
        .expect("search_path");
    tx.execute_unprepared(sql)
        .await
        .unwrap_or_else(|e| panic!("{sql}: {e}"));
    tx.commit().await.expect("commit");
}

/// The `v` column of every row the query returns, as text (NULL as `None`).
pub async fn column(reg: &DbRegistry, schema: &str, sql: &str) -> Vec<Option<String>> {
    let conn = reg.dedicated_tenant_pool_connection().await.expect("conn");
    let tx = conn.begin().await.expect("begin");
    tx.execute_unprepared(&format!("SET LOCAL search_path TO \"{schema}\", public"))
        .await
        .expect("search_path");
    let rows = tx
        .query_all(Statement::from_string(DatabaseBackend::Postgres, sql))
        .await
        .unwrap_or_else(|e| panic!("{sql}: {e}"));
    let out = rows
        .iter()
        .map(|r| r.try_get::<Option<String>>("", "v").expect("v column"))
        .collect();
    tx.rollback().await.ok();
    out
}

pub async fn scalar(reg: &DbRegistry, schema: &str, sql: &str) -> String {
    column(reg, schema, sql)
        .await
        .into_iter()
        .next()
        .unwrap_or_else(|| panic!("no row: {sql}"))
        .unwrap_or_default()
}

pub async fn count(reg: &DbRegistry, schema: &str, sql: &str) -> i64 {
    scalar(reg, schema, sql).await.parse().expect("count")
}

/// Drive a proptest runner whose body is async. The test must run on a
/// multi-thread runtime: the body blocks the current worker while the
/// runtime's other workers keep the database connections served.
pub fn check<S, F, Fut>(cases: u32, strategy: S, body: F)
where
    S: Strategy,
    S::Value: std::fmt::Debug,
    F: Fn(S::Value) -> Fut,
    Fut: Future<Output = Result<(), String>>,
{
    let handle = tokio::runtime::Handle::current();
    let mut runner = TestRunner::new(Config {
        cases,
        max_shrink_iters: 8,
        failure_persistence: None,
        ..Config::default()
    });
    let outcome = tokio::task::block_in_place(|| {
        runner.run(&strategy, |value| {
            handle.block_on(body(value)).map_err(TestCaseError::fail)
        })
    });
    if let Err(failure) = outcome {
        panic!("{failure}");
    }
}

// ---------------------------------------------------------------------------
// tenant
// ---------------------------------------------------------------------------

/// Build the owner tenant on a schema that already holds the template:
/// INR workspace, one book with one open fiscal period, a small chart and
/// its role bindings, one number series per document kind, three hand-made
/// tax codes, one party and two catalog items.
pub async fn prepare_tenant(reg: &DbRegistry, tenant_id: Uuid, schema: &str) -> Tenant {
    reg.tenant_pool
        .execute_unprepared(&format!(
            "INSERT INTO {schema}.workspace_preferences \
             (base_currency,country,fiscal_year_start_month,business_type) \
             VALUES ('INR','IN',4,'service')"
        ))
        .await
        .expect("workspace preferences");
    let owner = Uuid::new_v4();
    reg.catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.users (id,email,password_hash,first_name,last_name) \
             VALUES ('{owner}','{owner}@taxdet.test','!external-auth','','')"
        ))
        .await
        .expect("owner user");
    let scopes = format!(
        "ARRAY[{}]::text[]",
        OWNER_SCOPES
            .iter()
            .map(|s| format!("'{s}'"))
            .collect::<Vec<_>>()
            .join(",")
    );
    reg.catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.tenant_assignments \
             (user_id,tenant_id,assigned_role,granted_scopes) \
             VALUES ('{owner}','{tenant_id}','COMPANY_OWNER',{scopes})"
        ))
        .await
        .expect("owner assignment");
    let mapped = identity::map_existing_tenant(reg, tenant_id)
        .await
        .expect("map tenant");

    let conn = reg.dedicated_tenant_pool_connection().await.expect("conn");
    let tx = conn.begin().await.expect("begin");
    tx.execute_unprepared(&format!("SET LOCAL search_path TO \"{schema}\", public"))
        .await
        .expect("search_path");
    let book = context::provision_primary_book(&tx, mapped.entity_id, "GL", "General ledger")
        .await
        .expect("book");
    let year = context::create_fiscal_year(
        &tx,
        &context::NewFiscalYear {
            book_id: book.id,
            code: "FY26".into(),
            start_date: date("2026-01-01"),
            end_date: date("2027-01-01"),
        },
    )
    .await
    .expect("fiscal year");
    context::create_fiscal_period(
        &tx,
        &context::NewFiscalPeriod {
            fiscal_year_id: year.id,
            book_id: book.id,
            seq: 1,
            name: "2026".into(),
            start_date: date("2026-01-01"),
            end_date: date("2027-01-01"),
        },
    )
    .await
    .expect("fiscal period");
    tx.execute_unprepared(
        "INSERT INTO chart_of_accounts \
         (account_number, account_name, account_type, current_balance, is_active) VALUES \
         ('1200','Accounts receivable','ASSET',0,true), \
         ('2100','Accounts payable','LIABILITY',0,true), \
         ('4000','Revenue','REVENUE',0,true), \
         ('5000','Expense','EXPENSE',0,true), \
         ('2300','Tax payable','LIABILITY',0,true), \
         ('1400','Tax receivable','ASSET',0,true)",
    )
    .await
    .expect("chart");
    for (role, number) in [
        ("AR_CONTROL", "1200"),
        ("AP_CONTROL", "2100"),
        ("REVENUE_DEFAULT", "4000"),
        ("EXPENSE_DEFAULT", "5000"),
        ("TAX_PAYABLE", "2300"),
        ("TAX_RECEIVABLE", "1400"),
    ] {
        tx.execute_unprepared(&format!(
            "INSERT INTO account_role_mappings \
             (account_role_mapping_id, entity_id, book_id, account_role, account_id) \
             SELECT '{}', '{}', '{}', '{role}', id FROM chart_of_accounts \
             WHERE account_number = '{number}'",
            Uuid::new_v4(),
            mapped.entity_id,
            book.id
        ))
        .await
        .expect("role mapping");
    }
    // Hand-made codes. Their jurisdictions are at most two characters so the
    // same rows also exist in the shape that predates the widening.
    tx.execute_unprepared(
        "INSERT INTO tax_codes (code, name, jurisdiction, inclusive, components, is_active) VALUES \
         ('HA18','Hand GST 18','IN',false,'[{\"name\":\"CGST\",\"rate\":\"9\",\"account_number\":\"2300\"},{\"name\":\"SGST\",\"rate\":\"9\",\"account_number\":\"2300\"}]',true), \
         ('HA7','Hand VAT 7.5','GB',false,'[{\"name\":\"VAT\",\"rate\":\"7.5\",\"account_number\":\"2300\"}]',true), \
         ('HAINC','Hand inclusive 12.5','US',true,'[{\"name\":\"SALES\",\"rate\":\"12.5\",\"account_number\":\"2300\"}]',true)",
    )
    .await
    .expect("tax codes");
    let command = Uuid::new_v4();
    let party_id = Uuid::new_v4();
    tx.execute_unprepared(&format!(
        "INSERT INTO parties (party_id, entity_id, display_name, party_kind, \
         created_command_id, created_by_kind, created_by_id) \
         VALUES ('{party_id}', '{}', 'Acme Corp', 'ORGANIZATION', '{command}', 'USER', '{owner}'); \
         INSERT INTO party_roles (party_role_id, entity_id, party_id, role, opened_command_id) \
         VALUES ('{}', '{}', '{party_id}', 'CUSTOMER', '{command}'), \
                ('{}', '{}', '{party_id}', 'VENDOR', '{command}')",
        mapped.entity_id,
        Uuid::new_v4(),
        mapped.entity_id,
        Uuid::new_v4(),
        mapped.entity_id,
    ))
    .await
    .expect("party");
    tx.commit().await.expect("commit");

    let tctx = TenantContext {
        user_id: owner.to_string(),
        tenant_id: tenant_id.to_string(),
        schema_name: schema.to_string(),
        scopes: OWNER_SCOPES.iter().map(|s| s.to_string()).collect(),
    };
    let ctx = authorization::resolve_rest(
        reg,
        &tctx,
        &authorization::RequestSelection {
            entity_id: Some(mapped.entity_id),
            book_id: Some(book.id),
            correlation_id: Some("tax-determination".into()),
            causation_id: None,
        },
    )
    .await
    .expect("owner context");

    for (kind, code) in [
        (DocumentKind::Invoice, "INV"),
        (DocumentKind::Bill, "BIL"),
        (DocumentKind::Quote, "QUO"),
        (DocumentKind::CreditNote, "CRN"),
        (DocumentKind::DebitNote, "DBN"),
    ] {
        committed(
            service::upsert_series(
                reg,
                &ctx,
                &key("series"),
                SeriesUpsertSpec {
                    kind,
                    code: code.into(),
                    label: format!("{code} series"),
                    prefix: format!("{code}-"),
                    fiscal_profile: FiscalProfile::Strict,
                    numbering_scope: NumberingScope::Continuous,
                    next_number_start: 1,
                    requires_approval: false,
                    is_active: true,
                },
            )
            .await
            .expect("series"),
            "series",
        );
    }
    let mut items = Vec::new();
    for (sku, hsn, category) in [
        ("ITEM-A", "998314", Some("gst-18")),
        ("ITEM-B", "8471", None),
    ] {
        let out = committed(
            md::upsert_catalog_item(
                reg,
                &ctx,
                &key("item"),
                CatalogItemSpec {
                    sku: sku.into(),
                    label: sku.into(),
                    description: String::new(),
                    item_kind: CatalogItemKind::Service,
                    uom: None,
                    price: None,
                    hsn_sac: Some(hsn.into()),
                    tax_category: category.map(str::to_string),
                },
            )
            .await
            .expect("item"),
            "item",
        );
        items.push(out["catalog_item_id"].as_str().unwrap().parse().unwrap());
    }
    Tenant {
        schema: schema.to_string(),
        tctx,
        ctx,
        book_id: book.id,
        party_id,
        item_a: items[0],
        item_b: items[1],
    }
}

// ---------------------------------------------------------------------------
// documents
// ---------------------------------------------------------------------------

/// One generated line: a quantity, a unit price in hundredths, a tax code
/// (an index into the case's code list; the last index means "no code") and
/// an optional item.
#[derive(Debug, Clone)]
pub struct LineGen {
    pub quantity: u32,
    pub price_cents: u32,
    pub code: usize,
    pub item: Option<bool>,
}

fn line_strategy(codes: usize) -> impl Strategy<Value = LineGen> {
    (
        1u32..40,
        1u32..400_000,
        0..=codes,
        proptest::option::of(any::<bool>()),
    )
        .prop_map(|(quantity, price_cents, code, item)| LineGen {
            quantity,
            price_cents,
            code,
            item,
        })
}

fn lines_strategy(codes: usize) -> impl Strategy<Value = Vec<LineGen>> {
    prop::collection::vec(line_strategy(codes), 1..=3)
}

fn line_spec(t: &Tenant, codes: &[String], g: &LineGen) -> DraftLineSpec {
    DraftLineSpec {
        catalog_item_id: g.item.map(|a| if a { t.item_a } else { t.item_b }),
        description: format!("Line {}", g.quantity),
        quantity: format!("{}.00000000", g.quantity),
        unit_price: format!("{}.{:02}000000", g.price_cents / 100, g.price_cents % 100),
        uom_code: None,
        discount_percent: None,
        tax_code: codes.get(g.code).cloned(),
        tax_mode: None,
        account_id: None,
        dimension_set_id: None,
        source_line_ref: None,
    }
}

fn draft_spec(
    t: &Tenant,
    kind: DocumentKind,
    currency: &str,
    lines: Vec<DraftLineSpec>,
) -> DraftSpec {
    DraftSpec {
        kind,
        party_id: t.party_id,
        book_id: t.book_id,
        series_id: None,
        currency: currency.into(),
        payment_terms_id: None,
        due_date: None,
        original_header_id: None,
        independent_credit_reason: None,
        doc_discount_percent: None,
        doc_discount_amount: None,
        memo: "tax provenance".into(),
        source_channel: "API".into(),
        lines,
    }
}

/// Draft a document and return its id and version.
pub async fn draft(reg: &DbRegistry, t: &Tenant, spec: DraftSpec) -> (Uuid, i64) {
    let out = committed(
        service::draft_document(reg, &t.ctx, &key("draft"), spec)
            .await
            .expect("draft command"),
        "draft",
    );
    (
        out["header_id"].as_str().unwrap().parse().unwrap(),
        out["row_version"].as_i64().unwrap(),
    )
}

/// Issue a draft on [`POST_DATE`]; `rate_version_id` pins a stored FX rate.
pub async fn issue(
    reg: &DbRegistry,
    t: &Tenant,
    header_id: Uuid,
    version: i64,
    rate_version_id: Option<Uuid>,
) -> Json {
    committed(
        service::issue_document(
            reg,
            &t.ctx,
            &key("issue"),
            IssueSpec {
                header_id,
                expected_version: version,
                series_id: None,
                book_id: Some(t.book_id),
                accounting_date: date(POST_DATE),
                issue_date: None,
                approval_id: None,
                rate_version_id,
            },
        )
        .await
        .expect("issue command"),
        "issue",
    )
}

async fn header_version(reg: &DbRegistry, t: &Tenant, header_id: Uuid) -> i64 {
    count(
        reg,
        &t.schema,
        &format!("SELECT row_version::text AS v FROM commercial_headers_v2 WHERE header_id = '{header_id}'"),
    )
    .await
}

/// Correct an issued invoice or bill with a full credit or debit note.
async fn correct(reg: &DbRegistry, t: &Tenant, original: Uuid) -> Uuid {
    let version = header_version(reg, t, original).await;
    let out = committed(
        service::correct_document(
            reg,
            &t.ctx,
            &key("correct"),
            CorrectSpec {
                original_header_id: Some(original),
                expected_original_version: Some(version),
                series_id: None,
                reason: None,
                accounting_date: date(POST_DATE),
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
        .await
        .expect("correct command"),
        "correct",
    );
    out["correction_header_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap()
}

async fn void(reg: &DbRegistry, t: &Tenant, header_id: Uuid) {
    let version = header_version(reg, t, header_id).await;
    committed(
        service::void_document(
            reg,
            &t.ctx,
            &key("void"),
            VoidSpec {
                header_id,
                expected_version: version,
                reason: "tax provenance void".into(),
                accounting_date: date(POST_DATE),
                book_id: Some(t.book_id),
                approval_id: None,
            },
        )
        .await
        .expect("void command"),
        "void",
    );
}

async fn typed_line_taxes(reg: &DbRegistry, t: &Tenant, header_id: Uuid) -> Vec<LineTax> {
    let conn = reg.dedicated_tenant_pool_connection().await.expect("conn");
    let tx = conn.begin().await.expect("begin");
    tx.execute_unprepared(&format!(
        "SET LOCAL search_path TO \"{}\", public",
        t.schema
    ))
    .await
    .expect("search_path");
    let taxes = rows::list_line_taxes(&tx, &header_id)
        .await
        .expect("line taxes");
    tx.rollback().await.ok();
    taxes
}

fn direction_of(kind: DocumentKind) -> &'static str {
    kind.side().tax_direction()
}

fn reverses_of(kind: DocumentKind) -> bool {
    kind.is_correction()
}

/// Property 1's checks for one issued document of `kind`: its line-tax rows
/// equal the tax codes, items and lines they came from, and every journal
/// tax line carries the same facts as its row with an explicit `reverses`.
async fn assert_stamped(
    reg: &DbRegistry,
    t: &Tenant,
    header_id: Uuid,
    kind: DocumentKind,
    expect_rows: bool,
) -> Result<(), String> {
    let taxes = typed_line_taxes(reg, t, header_id).await;
    if expect_rows && taxes.is_empty() {
        return Err(format!("{header_id}: a taxed document wrote no tax rows"));
    }
    let direction = direction_of(kind);
    let drift = count(
        reg,
        &t.schema,
        &format!(
            "SELECT count(*)::text AS v FROM commercial_line_taxes lt \
             JOIN commercial_lines_v2 l ON l.line_id = lt.line_id \
             JOIN tax_codes c ON c.code = lt.tax_code \
             LEFT JOIN catalog_items i ON i.catalog_item_id = l.catalog_item_id \
             WHERE lt.header_id = '{header_id}' AND ( \
                lt.jurisdiction IS DISTINCT FROM c.jurisdiction \
                OR lt.registration_id IS DISTINCT FROM c.registration_id \
                OR lt.tax_code_id IS DISTINCT FROM c.id \
                OR lt.pack_id IS DISTINCT FROM c.pack_id \
                OR lt.pack_version IS DISTINCT FROM c.pack_version \
                OR lt.hsn_sac IS DISTINCT FROM i.hsn_sac \
                OR lt.tax_category IS DISTINCT FROM i.tax_category \
                OR lt.tax_source IS DISTINCT FROM l.tax_source \
                OR lt.direction IS DISTINCT FROM '{direction}' \
                OR lt.book_tax_amount IS DISTINCT FROM lt.tax_amount \
                OR lt.book_currency IS DISTINCT FROM 'INR')"
        ),
    )
    .await;
    if drift != 0 {
        return Err(format!(
            "{header_id}: {drift} line-tax rows differ from their code, item or line"
        ));
    }
    for tax in &taxes {
        if tax.tax_source != Some(TaxSource::NotDetermined) {
            return Err(format!(
                "{header_id}: a new line is NOT_DETERMINED, got {:?}",
                tax.tax_source
            ));
        }
    }
    // The journal side (a quote posts none).
    if !kind.posts() {
        return Ok(());
    }
    let reverses = reverses_of(kind);
    let journal_lines = count(
        reg,
        &t.schema,
        &format!(
            "SELECT count(*)::text AS v FROM book_journal_lines jl \
             JOIN commercial_headers_v2 h ON h.journal_id = jl.journal_id \
             WHERE h.header_id = '{header_id}' AND jl.tax_snapshot IS NOT NULL"
        ),
    )
    .await;
    if journal_lines != taxes.len() as i64 {
        return Err(format!(
            "{header_id}: {journal_lines} journal tax lines for {} tax rows",
            taxes.len()
        ));
    }
    let mismatched = count(
        reg,
        &t.schema,
        &format!(
            "SELECT count(*)::text AS v FROM book_journal_lines jl \
             JOIN commercial_headers_v2 h ON h.journal_id = jl.journal_id \
             JOIN commercial_lines_v2 l ON l.header_id = h.header_id \
                  AND l.ordinal = (jl.tax_snapshot->>'line_seq')::int \
             JOIN commercial_line_taxes lt ON lt.line_id = l.line_id \
                  AND lt.component_name = jl.tax_snapshot->>'component' \
             WHERE h.header_id = '{header_id}' AND jl.tax_snapshot IS NOT NULL AND ( \
                jl.tax_snapshot->>'jurisdiction' IS DISTINCT FROM lt.jurisdiction \
                OR jl.tax_snapshot->>'registration_id' IS DISTINCT FROM lt.registration_id::text \
                OR jl.tax_snapshot->>'code_id' IS DISTINCT FROM lt.tax_code_id::text \
                OR jl.tax_snapshot->>'pack_id' IS DISTINCT FROM lt.pack_id \
                OR jl.tax_snapshot->>'pack_version' IS DISTINCT FROM lt.pack_version \
                OR jl.tax_snapshot->>'rate' IS DISTINCT FROM lt.rate \
                OR jl.tax_snapshot->>'tax_source' IS DISTINCT FROM lt.tax_source \
                OR jl.tax_snapshot->>'direction' IS DISTINCT FROM lt.direction \
                OR jsonb_typeof(jl.tax_snapshot->'reverses') IS DISTINCT FROM 'boolean' \
                OR (jl.tax_snapshot->>'reverses') IS DISTINCT FROM '{reverses}')"
        ),
    )
    .await;
    if mismatched != 0 {
        return Err(format!(
            "{header_id}: {mismatched} journal tax lines differ from their rows or lack an explicit reverses"
        ));
    }
    let matched = count(
        reg,
        &t.schema,
        &format!(
            "SELECT count(*)::text AS v FROM book_journal_lines jl \
             JOIN commercial_headers_v2 h ON h.journal_id = jl.journal_id \
             JOIN commercial_lines_v2 l ON l.header_id = h.header_id \
                  AND l.ordinal = (jl.tax_snapshot->>'line_seq')::int \
             JOIN commercial_line_taxes lt ON lt.line_id = l.line_id \
                  AND lt.component_name = jl.tax_snapshot->>'component' \
             WHERE h.header_id = '{header_id}' AND jl.tax_snapshot IS NOT NULL"
        ),
    )
    .await;
    if matched != journal_lines {
        return Err(format!(
            "{header_id}: only {matched} of {journal_lines} journal tax lines match a tax row"
        ));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Property 1 — stamp fidelity
// ---------------------------------------------------------------------------

/// Property 1: Stamp fidelity.
/// Validates: Requirements 5.1, 5.3.
///
/// For any issued document (invoice, bill, quote, and the credit or debit
/// note that corrects one), every tax row's jurisdiction, registration, code
/// id, pack and version equal the `tax_codes` row used at issue (hand-made
/// codes leave the pack and registration empty), its HSN/SAC and category
/// equal the line's item, and every journal tax line carries the same values
/// as its row with an explicit `reverses`.
pub async fn p1_stamp_fidelity(reg: &DbRegistry, t: &Tenant) {
    // A real India registration: its codes carry pack, version and
    // registration, so the check sees both kinds of code.
    committed(
        tax_cmd::enable(
            reg,
            &t.ctx,
            "p1-enable-in-gst",
            EnableRequest {
                pack_id: "in-gst".into(),
                jurisdiction: "IN".into(),
                registration_number: "27AAPFU0939F1ZV".into(),
                account_map: Default::default(),
            },
        )
        .await
        .expect("enable in-gst"),
        "enable in-gst",
    );
    let codes: Vec<String> = ["HA18", "HA7", "HAINC", "GST18", "IGST18", "EXP0"]
        .iter()
        .map(|c| c.to_string())
        .collect();
    let packed = count(
        reg,
        &t.schema,
        "SELECT count(*)::text AS v FROM tax_codes WHERE code IN ('GST18','IGST18','EXP0') \
         AND registration_id IS NOT NULL AND pack_id = 'in-gst'",
    )
    .await;
    assert_eq!(packed, 3, "the registration materialized its codes");

    let strategy = (0usize..3, any::<bool>(), lines_strategy(codes.len()));
    check(100, strategy, |(kind, correct_it, lines)| {
        let codes = codes.clone();
        async move {
            let kind = [
                DocumentKind::Invoice,
                DocumentKind::Bill,
                DocumentKind::Quote,
            ][kind];
            let specs: Vec<DraftLineSpec> = lines.iter().map(|g| line_spec(t, &codes, g)).collect();
            let taxed = specs.iter().any(|s| s.tax_code.is_some());
            let (header_id, version) = draft(reg, t, draft_spec(t, kind, "INR", specs)).await;
            issue(reg, t, header_id, version, None).await;
            assert_stamped(reg, t, header_id, kind, taxed).await?;
            if correct_it && kind.correctable() {
                let note = correct(reg, t, header_id).await;
                let note_kind = kind.correction_kind().expect("correctable");
                assert_stamped(reg, t, note, note_kind, taxed).await?;
            }
            Ok(())
        }
    });
}

// ---------------------------------------------------------------------------
// Property 2 — jurisdiction width
// ---------------------------------------------------------------------------

fn bundled_jurisdictions() -> Vec<String> {
    builtin_packs()
        .iter()
        .flat_map(|p| p.jurisdictions.iter().map(|j| j.id.clone()))
        .collect()
}

/// Property 2: Jurisdiction width.
/// Validates: Requirements 5.2.
///
/// Any registration jurisdiction id of up to 63 characters (including
/// `US-CA` and every bundled jurisdiction) is stored and read back
/// unchanged on a line-tax row and on its journal tax line.
pub async fn p2_jurisdiction_width(reg: &DbRegistry, t: &Tenant) {
    let bundled = bundled_jurisdictions();
    assert!(bundled.iter().any(|j| j == "US-CA"));
    let strategy = prop_oneof![proptest::sample::select(bundled), "[A-Z][A-Z0-9-]{0,62}",];
    check(100, strategy, |jurisdiction: String| async move {
        let code = format!("J{}", &Uuid::new_v4().simple().to_string()[..12]);
        exec(
            reg,
            &t.schema,
            &format!(
                "INSERT INTO tax_codes (code, name, jurisdiction, inclusive, components, is_active) \
                 VALUES ('{code}', 'Width {code}', '{jurisdiction}', false, \
                 '[{{\"name\":\"TAX\",\"rate\":\"10\",\"account_number\":\"2300\"}}]', true)"
            ),
        )
        .await;
        let line = LineGen {
            quantity: 3,
            price_cents: 10_000,
            code: 0,
            item: None,
        };
        let (header_id, version) = draft(
            reg,
            t,
            draft_spec(
                t,
                DocumentKind::Invoice,
                "INR",
                vec![line_spec(t, std::slice::from_ref(&code), &line)],
            ),
        )
        .await;
        issue(reg, t, header_id, version, None).await;
        let taxes = typed_line_taxes(reg, t, header_id).await;
        if taxes.len() != 1 || taxes[0].jurisdiction.as_deref() != Some(jurisdiction.as_str()) {
            return Err(format!(
                "{jurisdiction}: the tax row read back {:?}",
                taxes
                    .iter()
                    .map(|x| x.jurisdiction.clone())
                    .collect::<Vec<_>>()
            ));
        }
        let posted = column(
            reg,
            &t.schema,
            &format!(
                "SELECT jl.tax_snapshot->>'jurisdiction' AS v FROM book_journal_lines jl \
                 JOIN commercial_headers_v2 h ON h.journal_id = jl.journal_id \
                 WHERE h.header_id = '{header_id}' AND jl.tax_snapshot IS NOT NULL"
            ),
        )
        .await;
        if posted != vec![Some(jurisdiction.clone())] {
            return Err(format!(
                "{jurisdiction}: the journal line carried {posted:?}"
            ));
        }
        Ok(())
    });
}

// ---------------------------------------------------------------------------
// Property 15 — exact money end to end
// ---------------------------------------------------------------------------

fn is_four_decimals(s: &str) -> bool {
    let body = s.strip_prefix('-').unwrap_or(s);
    match body.split_once('.') {
        Some((whole, frac)) => {
            !whole.is_empty()
                && whole.bytes().all(|b| b.is_ascii_digit())
                && frac.len() == 4
                && frac.bytes().all(|b| b.is_ascii_digit())
        }
        None => false,
    }
}

/// Property 15: Exact money end to end.
/// Validates: Requirements 5.1, 5.3, 7.1.
///
/// For any issued document in any currency, the sum of its line-tax
/// `tax_amount` equals the header's `tax_total`, the sum of its line-tax
/// `book_tax_amount` equals the sum of its journal tax lines, a foreign
/// currency document's book amounts are in the functional currency, and
/// every journal tax base renders as a four-decimal string.
pub async fn p15_exact_money_end_to_end(reg: &DbRegistry, t: &Tenant) {
    let codes: Vec<String> = ["HA18", "HA7", "HAINC"]
        .iter()
        .map(|c| c.to_string())
        .collect();
    let strategy = (
        any::<bool>(),
        any::<bool>(),
        5_000u32..2_000_000,
        lines_strategy(codes.len()),
    );
    check(
        100,
        strategy,
        |(bill, foreign, rate_ten_thousandths, lines)| {
            let codes = codes.clone();
            async move {
                let kind = if bill {
                    DocumentKind::Bill
                } else {
                    DocumentKind::Invoice
                };
                let (currency, rate_version) = if foreign {
                    let label = format!("p15-{}", Uuid::new_v4().simple());
                    let out = committed(
                        fx_service::publish_manual_rate(
                            reg,
                            &t.ctx,
                            &key("rate"),
                            ManualRateSpec {
                                version_label: label,
                                base_currency: "USD".into(),
                                quote_currency: "INR".into(),
                                rate: Decimal::new(rate_ten_thousandths as i64, 4),
                                effective_date: date("2026-06-01"),
                                note: "exact money property".into(),
                            },
                        )
                        .await
                        .expect("manual rate"),
                        "manual rate",
                    );
                    (
                        "USD",
                        Some(out["rate_version_id"].as_str().unwrap().parse().unwrap()),
                    )
                } else {
                    ("INR", None)
                };
                let specs: Vec<DraftLineSpec> =
                    lines.iter().map(|g| line_spec(t, &codes, g)).collect();
                let (header_id, version) =
                    draft(reg, t, draft_spec(t, kind, currency, specs)).await;
                issue(reg, t, header_id, version, rate_version).await;

                let doc_sum = scalar(
                reg,
                &t.schema,
                &format!("SELECT COALESCE(SUM(tax_amount), 0)::text AS v FROM commercial_line_taxes WHERE header_id = '{header_id}'"),
            )
            .await;
                let header_tax = scalar(
                reg,
                &t.schema,
                &format!("SELECT tax_total::text AS v FROM commercial_headers_v2 WHERE header_id = '{header_id}'"),
            )
            .await;
                if doc_sum.parse::<Decimal>() != header_tax.parse::<Decimal>() {
                    return Err(format!(
                        "document-currency tax {doc_sum} differs from the header's {header_tax}"
                    ));
                }
                let book_sum = scalar(
                reg,
                &t.schema,
                &format!("SELECT COALESCE(SUM(book_tax_amount), 0)::text AS v FROM commercial_line_taxes WHERE header_id = '{header_id}'"),
            )
            .await;
                let journal_sum = scalar(
                reg,
                &t.schema,
                &format!(
                    "SELECT COALESCE(SUM(jl.debit_amount + jl.credit_amount), 0)::text AS v \
                     FROM book_journal_lines jl JOIN commercial_headers_v2 h ON h.journal_id = jl.journal_id \
                     WHERE h.header_id = '{header_id}' AND jl.tax_snapshot IS NOT NULL"
                ),
            )
            .await;
                if book_sum.parse::<Decimal>() != journal_sum.parse::<Decimal>() {
                    return Err(format!(
                        "book tax {book_sum} differs from the journal's {journal_sum}"
                    ));
                }
                if !foreign && book_sum.parse::<Decimal>() != doc_sum.parse::<Decimal>() {
                    return Err(format!(
                        "a functional document's book tax {book_sum} differs from {doc_sum}"
                    ));
                }
                let book_currencies = column(
                reg,
                &t.schema,
                &format!("SELECT DISTINCT book_currency AS v FROM commercial_line_taxes WHERE header_id = '{header_id}'"),
            )
            .await;
                if book_currencies.iter().any(|c| c.as_deref() != Some("INR")) {
                    return Err(format!("book currencies {book_currencies:?}"));
                }
                let bases = column(
                    reg,
                    &t.schema,
                    &format!(
                        "SELECT jl.tax_snapshot->>'base_amount' AS v FROM book_journal_lines jl \
                     JOIN commercial_headers_v2 h ON h.journal_id = jl.journal_id \
                     WHERE h.header_id = '{header_id}' AND jl.tax_snapshot IS NOT NULL"
                    ),
                )
                .await;
                if let Some(bad) = bases.iter().flatten().find(|b| !is_four_decimals(b)) {
                    return Err(format!(
                        "journal tax base {bad} is not a four-decimal string"
                    ));
                }
                Ok(())
            }
        },
    );
}

// ---------------------------------------------------------------------------
// Property 3 — forward-only migration
// ---------------------------------------------------------------------------

const TAX_ROW_COLUMNS: &[&str] = &[
    "tax_code_id",
    "pack_id",
    "pack_version",
    "direction",
    "supply",
    "place_of_supply",
    "hsn_sac",
    "tax_category",
    "tax_source",
    "book_tax_amount",
    "book_currency",
];
const LINE_COLUMNS: &[&str] = &[
    "tax_source",
    "determined_tax_code",
    "tax_reason",
    "tax_determination",
];

/// Put the tenant's document tables back in the shape they had before the
/// migration under test: the columns, constraint and index it adds removed
/// and the jurisdiction column narrowed again, with its `seaql_migrations`
/// row deleted so the migrator sees it as pending. Only the old columns of
/// the rows survive, exactly what a tenant migrated to the step before has.
async fn revert_to_pre_migration(reg: &DbRegistry, schema: &str) {
    let drop_taxes = TAX_ROW_COLUMNS
        .iter()
        .map(|c| format!("DROP COLUMN {c}"))
        .collect::<Vec<_>>()
        .join(", ");
    let drop_lines = LINE_COLUMNS
        .iter()
        .map(|c| format!("DROP COLUMN {c}"))
        .collect::<Vec<_>>()
        .join(", ");
    exec(
        reg,
        schema,
        &format!(
            "DROP INDEX IF EXISTS idx_line_taxes_registration; \
             ALTER TABLE commercial_line_taxes {drop_taxes}, \
                 ALTER COLUMN jurisdiction TYPE VARCHAR(2); \
             ALTER TABLE commercial_lines_v2 {drop_lines}; \
             DELETE FROM seaql_migrations WHERE version = '{MIGRATION}'"
        ),
    )
    .await;
}

async fn apply_pending_migration(reg: &DbRegistry, schema: &str) {
    let conn = reg.dedicated_tenant_pool_connection().await.expect("conn");
    let tx = conn.begin().await.expect("begin");
    tx.execute_unprepared(&format!("SET LOCAL search_path TO \"{schema}\", public"))
        .await
        .expect("search_path");
    tenant_template_migration::Migrator::up(&tx, Some(1))
        .await
        .expect("the pending migration applies");
    tx.commit().await.expect("commit");
}

/// A fingerprint of every row of the four tables, over the columns that
/// exist before the migration: keyed JSON per row, hashed in key order.
async fn fingerprint(reg: &DbRegistry, schema: &str) -> Vec<String> {
    let mut out = Vec::new();
    for (table, key_expr, strip) in [
        ("commercial_headers_v2", "header_id", ""),
        (
            "commercial_lines_v2",
            "line_id",
            " - 'tax_source' - 'determined_tax_code' - 'tax_reason' - 'tax_determination'",
        ),
        (
            "commercial_line_taxes",
            "line_tax_id",
            " - 'tax_code_id' - 'pack_id' - 'pack_version' - 'direction' - 'supply' \
             - 'place_of_supply' - 'hsn_sac' - 'tax_category' - 'tax_source' \
             - 'book_tax_amount' - 'book_currency'",
        ),
        ("book_journal_lines", "id", ""),
    ] {
        out.push(
            scalar(
                reg,
                schema,
                &format!(
                    "SELECT md5(COALESCE(string_agg((to_jsonb(t){strip})::text, '|' \
                     ORDER BY {key_expr}), '')) || ':' || count(*)::text AS v FROM {table} t"
                ),
            )
            .await,
        );
    }
    out
}

/// One generated document that exists before the migration.
#[derive(Debug, Clone)]
struct PreDoc {
    bill: bool,
    issued: bool,
    lines: Vec<LineGen>,
}

struct Created {
    header_id: Uuid,
    version: i64,
    issued: bool,
    bill: bool,
    codes: Vec<Option<String>>,
}

/// Property 3: Forward-only migration.
/// Validates: Requirements 5.6, 2.10.
///
/// A generated set of issued and draft documents is written, the tenant's
/// document tables are put into their pre-migration shape, a fingerprint of
/// every row of `commercial_lines_v2`, `commercial_line_taxes`,
/// `commercial_headers_v2` and `book_journal_lines` is taken, the migration
/// is applied by the migrator, and the fingerprint is identical; the issued
/// documents still void and correct, and the drafts still issue with their
/// stored codes (their lines are legacy lines with no tax source).
pub async fn p3_forward_only_migration(reg: &DbRegistry, t: &Tenant) {
    let codes: Vec<String> = ["HA18", "HA7", "HAINC"]
        .iter()
        .map(|c| c.to_string())
        .collect();
    let created = std::sync::Mutex::new(Vec::<Created>::new());
    let strategy = (any::<bool>(), any::<bool>(), lines_strategy(codes.len())).prop_map(
        |(bill, issued, lines)| PreDoc {
            bill,
            issued,
            lines,
        },
    );
    check(100, strategy, |doc| {
        let codes = codes.clone();
        let created = &created;
        async move {
            let kind = if doc.bill {
                DocumentKind::Bill
            } else {
                DocumentKind::Invoice
            };
            let specs: Vec<DraftLineSpec> =
                doc.lines.iter().map(|g| line_spec(t, &codes, g)).collect();
            let stored: Vec<Option<String>> = specs.iter().map(|s| s.tax_code.clone()).collect();
            let (header_id, mut version) = draft(reg, t, draft_spec(t, kind, "INR", specs)).await;
            if doc.issued {
                issue(reg, t, header_id, version, None).await;
                version = header_version(reg, t, header_id).await;
            }
            created.lock().unwrap().push(Created {
                header_id,
                version,
                issued: doc.issued,
                bill: doc.bill,
                codes: stored,
            });
            Ok(())
        }
    });
    let created = created.into_inner().unwrap();
    assert!(created.len() >= 100);

    revert_to_pre_migration(reg, &t.schema).await;
    assert_eq!(
        count(
            reg,
            &t.schema,
            "SELECT character_maximum_length::text AS v FROM information_schema.columns \
             WHERE table_schema = current_schema() AND table_name = 'commercial_line_taxes' \
             AND column_name = 'jurisdiction'"
        )
        .await,
        2,
        "the pre-migration shape has the narrow column"
    );
    let before = fingerprint(reg, &t.schema).await;
    apply_pending_migration(reg, &t.schema).await;
    let after = fingerprint(reg, &t.schema).await;
    assert_eq!(before, after, "no existing row changed");
    assert_eq!(
        count(
            reg,
            &t.schema,
            "SELECT character_maximum_length::text AS v FROM information_schema.columns \
             WHERE table_schema = current_schema() AND table_name = 'commercial_line_taxes' \
             AND column_name = 'jurisdiction'"
        )
        .await,
        63,
        "the migration widened the jurisdiction column"
    );
    assert_eq!(
        count(
            reg,
            &t.schema,
            "SELECT count(*)::text AS v FROM commercial_lines_v2 WHERE tax_source IS NOT NULL"
        )
        .await,
        0,
        "every existing line is a legacy line"
    );

    // The issued documents still void (even ones) and correct (odd ones).
    let mut voided = 0;
    let mut corrected = 0;
    for (index, doc) in created.iter().filter(|d| d.issued).enumerate() {
        if index % 2 == 0 {
            void(reg, t, doc.header_id).await;
            voided += 1;
        } else {
            correct(reg, t, doc.header_id).await;
            corrected += 1;
        }
    }
    assert!(voided > 0 && corrected > 0, "both paths were exercised");

    // The drafts still issue with the codes they stored.
    for doc in created.iter().filter(|d| !d.issued) {
        issue(reg, t, doc.header_id, doc.version, None).await;
        let issued_codes = column(
            reg,
            &t.schema,
            &format!(
                "SELECT tax_code AS v FROM commercial_lines_v2 WHERE header_id = '{}' ORDER BY ordinal",
                doc.header_id
            ),
        )
        .await;
        assert_eq!(
            issued_codes, doc.codes,
            "a draft issues with its stored codes"
        );
        let sources = column(
            reg,
            &t.schema,
            &format!(
                "SELECT DISTINCT tax_source AS v FROM commercial_lines_v2 WHERE header_id = '{}'",
                doc.header_id
            ),
        )
        .await;
        assert_eq!(sources, vec![None], "a legacy line keeps no tax source");
        let kind = if doc.bill {
            DocumentKind::Bill
        } else {
            DocumentKind::Invoice
        };
        let taxed = doc.codes.iter().any(Option::is_some);
        let rows = typed_line_taxes(reg, t, doc.header_id).await;
        assert_eq!(!rows.is_empty(), taxed);
        for row in rows {
            assert_eq!(row.direction.as_deref(), Some(direction_of(kind)));
            assert_eq!(row.tax_source, None, "a legacy line stamps no source");
            assert!(row.jurisdiction.is_some());
        }
    }
}

// ---------------------------------------------------------------------------
// The void mirror (requirements 5.5 and 7.3)
// ---------------------------------------------------------------------------

/// One journal line as the void-mirror case reads it.
struct JournalLineRow {
    account: String,
    debit: Decimal,
    credit: Decimal,
    tax: Option<Json>,
}

/// The lines of one journal, in posting order.
async fn journal_lines(reg: &DbRegistry, t: &Tenant, journal_id: &str) -> Vec<JournalLineRow> {
    column(
        reg,
        &t.schema,
        &format!(
            "SELECT json_build_object('account', account_number, \
                    'debit', debit_amount::text, 'credit', credit_amount::text, \
                    'tax', tax_snapshot)::text AS v \
             FROM book_journal_lines WHERE journal_id = '{journal_id}' ORDER BY ordinal"
        ),
    )
    .await
    .into_iter()
    .map(|row| {
        let row: Json = serde_json::from_str(&row.expect("json row")).expect("json");
        JournalLineRow {
            account: row["account"].as_str().expect("account").to_string(),
            debit: row["debit"]
                .as_str()
                .expect("debit")
                .parse()
                .expect("debit"),
            credit: row["credit"]
                .as_str()
                .expect("credit")
                .parse()
                .expect("credit"),
            tax: (!row["tax"].is_null()).then(|| row["tax"].clone()),
        }
    })
    .collect()
}

/// Read a header's journal id (`journal_id` or `void_journal_id`).
async fn header_journal(
    reg: &DbRegistry,
    t: &Tenant,
    header_id: Uuid,
    column_name: &str,
) -> String {
    scalar(
        reg,
        &t.schema,
        &format!(
            "SELECT {column_name}::text AS v FROM commercial_headers_v2 \
             WHERE header_id = '{header_id}'"
        ),
    )
    .await
}

/// Void one issued document of `kind` and check its void journal against the
/// journal it reverses. With `strip_marker` the original's tax lines first
/// lose their `reverses` key, as a journal posted before the marker existed
/// would have them, so the mirror has to infer the original's marker from the
/// posting side.
async fn assert_void_mirror(
    reg: &DbRegistry,
    t: &Tenant,
    header_id: Uuid,
    kind: DocumentKind,
    strip_marker: bool,
) -> Result<(), String> {
    let original_journal = header_journal(reg, t, header_id, "journal_id").await;
    if strip_marker {
        exec(
            reg,
            &t.schema,
            &format!(
                "UPDATE book_journal_lines SET tax_snapshot = tax_snapshot - 'reverses' \
                 WHERE journal_id = '{original_journal}' AND tax_snapshot IS NOT NULL"
            ),
        )
        .await;
    }
    let original = journal_lines(reg, t, &original_journal).await;
    void(reg, t, header_id).await;
    let void_journal = header_journal(reg, t, header_id, "void_journal_id").await;
    let mirror = journal_lines(reg, t, &void_journal).await;

    let label = format!("{kind:?} (marker stripped: {strip_marker})");
    if original.len() != mirror.len() {
        return Err(format!(
            "{label}: the void journal has a different line count"
        ));
    }
    let expect_original_reverses = reverses_of(kind);
    let mut tax_lines = 0;
    for (index, (was, now)) in original.iter().zip(mirror.iter()).enumerate() {
        if was.account != now.account || was.debit != now.credit || was.credit != now.debit {
            return Err(format!("{label}: line {index} is not the swapped original"));
        }
        let (Some(was_tax), Some(now_tax)) = (&was.tax, &now.tax) else {
            if was.tax.is_some() != now.tax.is_some() {
                return Err(format!("{label}: line {index} lost or gained tax metadata"));
            }
            continue;
        };
        tax_lines += 1;
        if strip_marker && was_tax.get("reverses").is_some() {
            return Err(format!("{label}: line {index} kept its marker"));
        }
        // The effective marker of the original: the explicit key, else its
        // posting side (output tax reverses when debited, input when credited).
        let direction = was_tax["direction"].as_str().unwrap_or_default();
        let inferred = match direction {
            "OUTPUT" => was.debit > Decimal::ZERO,
            "INPUT" => was.credit > Decimal::ZERO,
            _ => false,
        };
        let effective = was_tax
            .get("reverses")
            .and_then(Json::as_bool)
            .unwrap_or(inferred);
        if effective != expect_original_reverses {
            return Err(format!(
                "{label}: line {index} original marker {effective}, expected {expect_original_reverses}"
            ));
        }
        if now_tax.get("reverses").and_then(Json::as_bool) != Some(!effective) {
            return Err(format!(
                "{label}: line {index} void marker is not the negation of {effective}: {now_tax}"
            ));
        }
        // Every other fact is carried over exactly.
        let strip = |tax: &Json| {
            let mut tax = tax.clone();
            tax.as_object_mut().expect("tax object").remove("reverses");
            tax
        };
        if strip(was_tax) != strip(now_tax) {
            return Err(format!(
                "{label}: line {index} lost provenance: {was_tax} became {now_tax}"
            ));
        }
        // Netted by their markers, the two lines cancel to zero.
        let signed = |line: &JournalLineRow, reverses: bool| {
            let amount = line.debit + line.credit;
            if reverses {
                -amount
            } else {
                amount
            }
        };
        if signed(was, effective) + signed(now, !effective) != Decimal::ZERO {
            return Err(format!("{label}: line {index} does not net to zero"));
        }
    }
    if tax_lines == 0 {
        return Err(format!("{label}: the case posted no tax line"));
    }
    // Per account, the original and its void leave nothing behind.
    for line in &original {
        let net: Decimal = original
            .iter()
            .chain(mirror.iter())
            .filter(|l| l.account == line.account)
            .map(|l| l.debit - l.credit)
            .sum();
        if net != Decimal::ZERO {
            return Err(format!("{label}: account {} nets to {net}", line.account));
        }
    }
    Ok(())
}

/// The void mirror of an invoice, a bill, a credit note and a debit note,
/// each with its explicit marker and with the marker stripped.
///
/// Validates: Requirements 5.5, 7.3.
///
/// A void journal swaps every line, keeps every attribution key of each tax
/// line, and writes `reverses` as the negation of the original's effective
/// marker, so the two journals net to zero per account and per tax line. A
/// journal that never carried the marker is read by posting side. Taxed lines
/// mix a registered code, which carries pack and registration, and a
/// hand-made one, which carries neither.
pub async fn void_mirror_negates_the_marker(reg: &DbRegistry, t: &Tenant) {
    committed(
        tax_cmd::enable(
            reg,
            &t.ctx,
            "void-enable-in-gst",
            EnableRequest {
                pack_id: "in-gst".into(),
                jurisdiction: "IN".into(),
                registration_number: "27AAPFU0939F1ZV".into(),
                account_map: Default::default(),
            },
        )
        .await
        .expect("enable in-gst"),
        "enable in-gst",
    );
    let codes: Vec<String> = ["GST18", "HA18"].iter().map(|c| c.to_string()).collect();
    let lines = || {
        [(0, Some(true)), (1, Some(false)), (0, None)]
            .iter()
            .map(|(code, item)| {
                line_spec(
                    t,
                    &codes,
                    &LineGen {
                        quantity: 3,
                        price_cents: 125_000,
                        code: *code,
                        item: *item,
                    },
                )
            })
            .collect::<Vec<_>>()
    };
    for strip_marker in [false, true] {
        for base in [DocumentKind::Invoice, DocumentKind::Bill] {
            let (header_id, version) = draft(reg, t, draft_spec(t, base, "INR", lines())).await;
            issue(reg, t, header_id, version, None).await;
            let note = correct(reg, t, header_id).await;
            let note_kind = base.correction_kind().expect("correctable");
            for (document, kind) in [(header_id, base), (note, note_kind)] {
                assert_void_mirror(reg, t, document, kind, strip_marker)
                    .await
                    .unwrap_or_else(|e| panic!("{e}"));
            }
        }
    }
}
