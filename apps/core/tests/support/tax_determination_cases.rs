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
use core_lib::finance::extensions::manifest::parse_manifest;
use core_lib::finance::extensions::service as ext;
use core_lib::finance::extensions::types::{
    ActivateSpec, ActivationScope, ConfigRowRef, RegisterSpec, ReviewConfigSpec,
};
use core_lib::finance::fx::service as fx_service;
use core_lib::finance::fx::types::ManualRateSpec;
use core_lib::finance::identity;
use core_lib::tax::commands as tax_cmd;
use core_lib::tax::pack::{builtin_packs, parse_pack};
use core_lib::tax::store::{self, ExportOptions};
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
    issue_on(reg, t, header_id, version, rate_version_id, POST_DATE).await
}

/// Issue a draft with the accounting date `on` (`YYYY-MM-DD`).
pub async fn issue_on(
    reg: &DbRegistry,
    t: &Tenant,
    header_id: Uuid,
    version: i64,
    rate_version_id: Option<Uuid>,
    on: &str,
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
                accounting_date: date(on),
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
    correct_on(reg, t, original, POST_DATE).await
}

/// [`correct`] with the note's accounting date `on` (`YYYY-MM-DD`).
async fn correct_on(reg: &DbRegistry, t: &Tenant, original: Uuid, on: &str) -> Uuid {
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
                accounting_date: date(on),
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
    void_on(reg, t, header_id, POST_DATE).await
}

/// [`void`] with the void journal's accounting date `on` (`YYYY-MM-DD`).
async fn void_on(reg: &DbRegistry, t: &Tenant, header_id: Uuid, on: &str) {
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
                accounting_date: date(on),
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

// ---------------------------------------------------------------------------
// Property 4: the tax report reconciles with document tax
// ---------------------------------------------------------------------------

use std::collections::{BTreeMap, HashSet};
use std::sync::Mutex;

/// `YYYY-MM-DD` for the day `offset` days after 2026-06-01. Offsets stay
/// inside 2026, the tenant's one open fiscal period.
fn p4_day(offset: u32) -> String {
    const MONTHS: [(u32, u32); 7] = [
        (6, 30),
        (7, 31),
        (8, 31),
        (9, 30),
        (10, 31),
        (11, 30),
        (12, 31),
    ];
    let mut left = offset;
    for (month, days) in MONTHS {
        if left < days {
            return format!("2026-{month:02}-{:02}", left + 1);
        }
        left -= days;
    }
    panic!("day offset {offset} is past 2026");
}

/// A credit or debit note that corrects a generated document.
#[derive(Debug, Clone)]
struct P4Note {
    /// Days after the document's accounting date.
    after: u32,
    /// Posted with the metadata shape that predates this phase.
    pre_phase: bool,
    /// Voided this many days after the note's date.
    void_after: Option<u32>,
}

/// One generated invoice or bill with what happens to it afterwards.
#[derive(Debug, Clone)]
struct P4Doc {
    bill: bool,
    /// A USD document under the second registration, posted in INR.
    foreign: bool,
    day: u32,
    lines: Vec<LineGen>,
    /// Posted with the metadata shape that predates this phase.
    pre_phase: bool,
    note: Option<P4Note>,
    /// Voided this many days after its accounting date.
    void_after: Option<u32>,
}

fn p4_doc_strategy() -> impl Strategy<Value = P4Doc> {
    (
        any::<bool>(),
        prop::bool::weighted(0.3),
        0u32..=60,
        lines_strategy(4),
        prop::bool::weighted(0.4),
        proptest::option::of((0u32..=20, any::<bool>(), proptest::option::of(0u32..=20))),
        proptest::option::of(0u32..=20),
    )
        .prop_map(
            |(bill, foreign, day, lines, pre_phase, note, void_after)| P4Doc {
                bill,
                foreign,
                day,
                lines,
                pre_phase,
                note: note.map(|(after, pre_phase, void_after)| P4Note {
                    after,
                    pre_phase,
                    void_after,
                }),
                void_after,
            },
        )
}

/// One tax component's contribution to the report, from the document's own
/// line-tax rows: signed, dated by the accounting date of the document (or of
/// its void), attributed the way its journal line is.
#[derive(Debug, Clone)]
struct P4Entry {
    code: String,
    registration: Option<String>,
    jurisdiction: String,
    direction: String,
    day: u32,
    tax: Decimal,
    /// The line's taxable base in the functional currency, on the line's
    /// first component only.
    base: Option<Decimal>,
}

/// The contributions of one issued document (`sign` 1 forward, -1 reversing),
/// read from its line-tax rows: the book amount of every component and, once
/// per taxed line, the line's net amount, which for a foreign document is
/// converted at `rate` the way the issue converts it (half-even to four
/// places). `attributed` is false for a document whose journal has lost its
/// registration (pre-phase shape).
async fn p4_entries(
    reg: &DbRegistry,
    t: &Tenant,
    header_id: Uuid,
    sign: i64,
    day: u32,
    attributed: bool,
    rate: Option<Decimal>,
) -> Vec<P4Entry> {
    let rows = column(
        reg,
        &t.schema,
        &format!(
            "SELECT json_build_object('line', lt.line_id, 'code', lt.tax_code, \
                    'registration', lt.registration_id, 'jurisdiction', lt.jurisdiction, \
                    'direction', lt.direction, 'book', lt.book_tax_amount::text, \
                    'net', l.net_amount::text)::text AS v \
             FROM commercial_line_taxes lt JOIN commercial_lines_v2 l ON l.line_id = lt.line_id \
             WHERE lt.header_id = '{header_id}' ORDER BY l.ordinal, lt.component_ordinal"
        ),
    )
    .await;
    let sign = Decimal::from(sign);
    let mut seen_lines = HashSet::new();
    let mut out = Vec::new();
    for row in rows {
        let row: Json = serde_json::from_str(&row.expect("json row")).expect("json");
        let text = |key: &str| row[key].as_str().map(str::to_string);
        let first_of_line = seen_lines.insert(text("line").expect("line"));
        let net: Decimal = text("net").expect("net").parse().expect("net");
        let book_net = match rate {
            Some(rate) => (net * rate)
                .round_dp_with_strategy(4, rust_decimal::RoundingStrategy::MidpointNearestEven),
            None => net,
        };
        out.push(P4Entry {
            code: text("code").expect("code"),
            registration: if attributed {
                text("registration")
            } else {
                None
            },
            jurisdiction: text("jurisdiction").expect("jurisdiction"),
            direction: text("direction").expect("direction"),
            day,
            tax: sign
                * text("book")
                    .expect("book")
                    .parse::<Decimal>()
                    .expect("book"),
            base: first_of_line.then_some(sign * book_net),
        });
    }
    out
}

/// Put one issued document's tax journal lines back in the shape they had
/// before this phase: no marker, registration, jurisdiction, provenance or
/// determination keys.
async fn p4_strip_to_pre_phase(reg: &DbRegistry, t: &Tenant, header_id: Uuid) {
    let journal = header_journal(reg, t, header_id, "journal_id").await;
    exec(
        reg,
        &t.schema,
        &format!(
            "UPDATE book_journal_lines SET tax_snapshot = tax_snapshot - ARRAY[ \
             'reverses','jurisdiction','registration_id','code_id','pack_id', \
             'pack_version','supply','place_of_supply','tax_source'] \
             WHERE journal_id = '{journal}' AND tax_snapshot IS NOT NULL"
        ),
    )
    .await;
}

/// The report reads the canonical lane only once the tenant's profile is
/// activated; flip it the way the cutover does.
async fn activate_canonical_lane(reg: &DbRegistry, t: &Tenant) {
    exec(
        reg,
        &t.schema,
        "UPDATE legal_entity_profile SET migration_state = 'ACTIVE'",
    )
    .await;
}

/// What the report should show for one code.
#[derive(Debug, Default)]
struct P4Expected {
    jurisdiction: String,
    base: Decimal,
    collected: Decimal,
    paid: Decimal,
}

fn p4_expected(
    entries: &[P4Entry],
    from: u32,
    to: u32,
    registration: Option<&str>,
    jurisdiction: Option<&str>,
) -> BTreeMap<String, P4Expected> {
    let mut rows: BTreeMap<String, P4Expected> = BTreeMap::new();
    for e in entries {
        if e.day < from || e.day > to {
            continue;
        }
        if registration.is_some() && e.registration.as_deref() != registration {
            continue;
        }
        if jurisdiction.is_some() && Some(e.jurisdiction.as_str()) != jurisdiction {
            continue;
        }
        let row = rows.entry(e.code.clone()).or_default();
        row.jurisdiction = e.jurisdiction.clone();
        match e.direction.as_str() {
            "OUTPUT" => row.collected += e.tax,
            _ => row.paid += e.tax,
        }
        row.base += e.base.unwrap_or(Decimal::ZERO);
    }
    rows
}

/// One report row as the read returns it.
#[derive(Debug, Clone, PartialEq)]
struct P4Actual {
    jurisdiction: Option<String>,
    base: Decimal,
    collected: Decimal,
    paid: Decimal,
}

/// One read-only transaction over the tenant's schema, in which every report
/// of a generated case runs, so a case opens one connection instead of one per
/// report.
struct P4Reader {
    _conn: sea_orm::DatabaseConnection,
    tx: sea_orm::DatabaseTransaction,
}

impl P4Reader {
    async fn open(reg: &DbRegistry, t: &Tenant) -> P4Reader {
        let conn = reg.dedicated_tenant_pool_connection().await.expect("conn");
        let tx = conn.begin().await.expect("begin");
        tx.execute_unprepared(&format!(
            "SET LOCAL search_path TO \"{}\", public",
            t.schema
        ))
        .await
        .expect("search_path");
        P4Reader { _conn: conn, tx }
    }

    async fn report(
        &self,
        from: &str,
        to: &str,
        registration: Option<&str>,
        jurisdiction: Option<&str>,
    ) -> Result<BTreeMap<String, P4Actual>, String> {
        let report = core_lib::tax::tax_report_tx(
            &self.tx,
            &core_lib::accounting::ReportRange {
                start: Some(from.to_string()),
                end: Some(to.to_string()),
            },
            &core_lib::tax::TaxReportFilters {
                registration_id: registration,
                jurisdiction,
            },
        )
        .await
        .map_err(|e| e.message())?;
        let money = |label: &str, s: &str| -> Result<Decimal, String> {
            if !is_four_decimals(s) {
                return Err(format!("{label} {s} is not a four-decimal string"));
            }
            s.parse::<Decimal>()
                .map_err(|e| format!("{label} {s}: {e}"))
        };
        let mut rows = BTreeMap::new();
        let (mut collected, mut paid) = (Decimal::ZERO, Decimal::ZERO);
        for r in &report.rows {
            let row = P4Actual {
                jurisdiction: r.jurisdiction.clone(),
                base: money("taxable_base", &r.taxable_base)?,
                collected: money("tax_collected", &r.tax_collected)?,
                paid: money("tax_paid", &r.tax_paid)?,
            };
            if money("net_payable", &r.net_payable)? != row.collected - row.paid {
                return Err(format!(
                    "{}: net payable is not collected - paid",
                    r.tax_code
                ));
            }
            collected += row.collected;
            paid += row.paid;
            if rows.insert(r.tax_code.clone(), row).is_some() {
                return Err(format!("{}: the code has two rows", r.tax_code));
            }
        }
        if money("total_collected", &report.total_collected)? != collected
            || money("total_paid", &report.total_paid)? != paid
            || money("total_net_payable", &report.total_net_payable)? != collected - paid
        {
            return Err("a total differs from the sum of its rows".to_string());
        }
        Ok(rows)
    }
}

/// One report against the entries recorded so far.
async fn p4_compare(
    reader: &P4Reader,
    entries: &[P4Entry],
    (from, to): (u32, u32),
    registration: Option<&str>,
    jurisdiction: Option<&str>,
) -> Result<BTreeMap<String, P4Actual>, String> {
    let label =
        format!("days {from}..{to}, registration {registration:?}, jurisdiction {jurisdiction:?}");
    let actual = reader
        .report(&p4_day(from), &p4_day(to), registration, jurisdiction)
        .await
        .map_err(|e| format!("{label}: {e}"))?;
    let expected = p4_expected(entries, from, to, registration, jurisdiction);
    if !actual.keys().eq(expected.keys()) {
        return Err(format!(
            "{label}: the report has codes {:?}, expected {:?}",
            actual.keys().collect::<Vec<_>>(),
            expected.keys().collect::<Vec<_>>()
        ));
    }
    for (code, want) in &expected {
        let got = &actual[code];
        if got.collected != want.collected || got.paid != want.paid {
            return Err(format!(
                "{label}: {code} collected {} paid {}, expected {} and {}",
                got.collected, got.paid, want.collected, want.paid
            ));
        }
        if got.base != want.base {
            return Err(format!(
                "{label}: {code} taxable base {}, expected {}",
                got.base, want.base
            ));
        }
        if got.jurisdiction.as_deref() != Some(want.jurisdiction.as_str()) {
            return Err(format!(
                "{label}: {code} jurisdiction {:?}, expected {}",
                got.jurisdiction, want.jurisdiction
            ));
        }
    }
    Ok(actual)
}

async fn p4_enable(
    reg: &DbRegistry,
    t: &Tenant,
    pack: &str,
    jurisdiction: &str,
    number: &str,
) -> String {
    let enabled = committed(
        tax_cmd::enable(
            reg,
            &t.ctx,
            &format!("p4-enable-{pack}"),
            EnableRequest {
                pack_id: pack.into(),
                jurisdiction: jurisdiction.into(),
                registration_number: number.into(),
                account_map: Default::default(),
            },
        )
        .await
        .expect("enable registration"),
        "enable registration",
    );
    enabled["registration"]["registration"]["id"]
        .as_str()
        .expect("registration id")
        .to_string()
}

/// Property 4: Report reconciles with document tax.
/// Validates: Requirements 7.2, 7.3, 7.4, 5.5.
///
/// For any generated sequence of invoices, bills, credit notes, debit notes
/// and voids (including invoices and notes whose journal carries the
/// pre-phase metadata shape and that are voided after it), in the functional
/// currency and in a foreign one, under two registrations, and any date
/// range, the report's collected and paid tax per code equal the expected
/// values of requirement 7.4 exactly: each document contributes the sum of its
/// line-tax book amounts on its accounting date, positive for an invoice or a
/// bill and negative for a credit or debit note, and each void contributes the
/// negation on the void's accounting date. The taxable base follows the same
/// signs. The registration filter keeps exactly the tax attributed to that
/// registration, and the jurisdiction filter partitions the unfiltered rows.
pub async fn p4_report_reconciles_with_document_tax(reg: &DbRegistry, t: &Tenant) {
    activate_canonical_lane(reg, t).await;
    let r1 = p4_enable(reg, t, "in-gst", "IN", "27AAPFU0939F1ZV").await;
    let r2 = p4_enable(reg, t, "uk-vat", "GB", "GB123456789").await;
    // Hand-made codes under each registration, so the documents are in force
    // on every generated date.
    exec(
        reg,
        &t.schema,
        &format!(
            "INSERT INTO tax_codes (code, name, jurisdiction, inclusive, components, is_active, registration_id) VALUES \
             ('P4R1A','P4 IN 18','IN',false,'[{{\"name\":\"CGST\",\"rate\":\"9\",\"account_number\":\"2300\"}},{{\"name\":\"SGST\",\"rate\":\"9\",\"account_number\":\"2300\"}}]',true,'{r1}'), \
             ('P4R1B','P4 IN 5 inclusive','IN',true,'[{{\"name\":\"GST\",\"rate\":\"5\",\"account_number\":\"2300\"}}]',true,'{r1}'), \
             ('P4R2A','P4 GB 20','GB',false,'[{{\"name\":\"VAT\",\"rate\":\"20\",\"account_number\":\"2300\"}}]',true,'{r2}'), \
             ('P4R2B','P4 GB 5','GB',false,'[{{\"name\":\"VAT\",\"rate\":\"2.5\",\"account_number\":\"2300\"}},{{\"name\":\"LEVY\",\"rate\":\"2.5\",\"account_number\":\"2300\"}}]',true,'{r2}')"
        ),
    )
    .await;
    let codes: Vec<String> = ["P4R1A", "P4R1B", "P4R2A", "P4R2B"]
        .iter()
        .map(|c| c.to_string())
        .collect();
    let model: Mutex<Vec<P4Entry>> = Mutex::new(Vec::new());
    let strategy = (
        prop::collection::vec(p4_doc_strategy(), 1..=3),
        0u32..=100,
        0u32..=100,
        5_000u32..2_000_000,
    );
    check(
        100,
        strategy,
        |(docs, start, length, rate_ten_thousandths)| {
            let codes = codes.clone();
            let model = &model;
            let (r1, r2) = (r1.clone(), r2.clone());
            async move {
                let rate = Decimal::new(rate_ten_thousandths as i64, 4);
                let rate_version: Option<Uuid> = if docs.iter().any(|d| d.foreign) {
                    let out = committed(
                        fx_service::publish_manual_rate(
                            reg,
                            &t.ctx,
                            &key("rate"),
                            ManualRateSpec {
                                version_label: format!("p4-{}", Uuid::new_v4().simple()),
                                base_currency: "USD".into(),
                                quote_currency: "INR".into(),
                                rate,
                                effective_date: date("2026-06-01"),
                                note: "tax report property".into(),
                            },
                        )
                        .await
                        .expect("manual rate"),
                        "manual rate",
                    );
                    Some(out["rate_version_id"].as_str().unwrap().parse().unwrap())
                } else {
                    None
                };
                for doc in &docs {
                    let kind = if doc.bill {
                        DocumentKind::Bill
                    } else {
                        DocumentKind::Invoice
                    };
                    let specs: Vec<DraftLineSpec> = doc
                        .lines
                        .iter()
                        .map(|g| {
                            let mut g = g.clone();
                            if doc.foreign {
                                // Foreign documents use the second registration's
                                // codes, or none.
                                g.code = 2 + g.code % 3;
                            }
                            line_spec(t, &codes, &g)
                        })
                        .collect();
                    let currency = if doc.foreign { "USD" } else { "INR" };
                    let (header, version) =
                        draft(reg, t, draft_spec(t, kind, currency, specs)).await;
                    issue_on(
                        reg,
                        t,
                        header,
                        version,
                        rate_version.filter(|_| doc.foreign),
                        &p4_day(doc.day),
                    )
                    .await;
                    let doc_rate = doc.foreign.then_some(rate);
                    let forward =
                        p4_entries(reg, t, header, 1, doc.day, !doc.pre_phase, doc_rate).await;
                    let mut recorded = forward.clone();
                    if doc.pre_phase {
                        p4_strip_to_pre_phase(reg, t, header).await;
                    }
                    if let Some(note) = &doc.note {
                        let note_day = doc.day + note.after;
                        let note_header = correct_on(reg, t, header, &p4_day(note_day)).await;
                        let note_entries = p4_entries(
                            reg,
                            t,
                            note_header,
                            -1,
                            note_day,
                            !note.pre_phase,
                            doc_rate,
                        )
                        .await;
                        if note.pre_phase {
                            p4_strip_to_pre_phase(reg, t, note_header).await;
                        }
                        recorded.extend(note_entries.iter().cloned());
                        if let Some(after) = note.void_after {
                            let void_day = note_day + after;
                            void_on(reg, t, note_header, &p4_day(void_day)).await;
                            recorded.extend(note_entries.into_iter().map(|e| P4Entry {
                                day: void_day,
                                tax: -e.tax,
                                base: e.base.map(|b| -b),
                                ..e
                            }));
                        }
                    }
                    if let Some(after) = doc.void_after {
                        let void_day = doc.day + after;
                        void_on(reg, t, header, &p4_day(void_day)).await;
                        recorded.extend(forward.into_iter().map(|e| P4Entry {
                            day: void_day,
                            tax: -e.tax,
                            base: e.base.map(|b| -b),
                            ..e
                        }));
                    }
                    model.lock().expect("model").extend(recorded);
                }

                let entries = model.lock().expect("model").clone();
                let reader = P4Reader::open(reg, t).await;
                let range = (start, start + length);
                let everything = (0, 200);
                let mut unfiltered = None;
                for (days, registration, jurisdiction) in [
                    (range, None, None),
                    (everything, None, None),
                    (range, Some(r1.as_str()), None),
                    (range, Some(r2.as_str()), None),
                    (everything, Some(r1.as_str()), None),
                    (range, None, Some("IN")),
                    (range, None, Some("GB")),
                    (range, Some(r1.as_str()), Some("GB")),
                    (range, None, Some("XX")),
                ] {
                    let rows =
                        p4_compare(&reader, &entries, days, registration, jurisdiction).await?;
                    if days == range && registration.is_none() && jurisdiction.is_none() {
                        unfiltered = Some(rows);
                    }
                }
                // The jurisdiction filter partitions the unfiltered rows: every
                // code is in exactly one of the two, with the same numbers.
                let unfiltered = unfiltered.expect("unfiltered report");
                let in_rows = reader
                    .report(&p4_day(range.0), &p4_day(range.1), None, Some("IN"))
                    .await?;
                let gb_rows = reader
                    .report(&p4_day(range.0), &p4_day(range.1), None, Some("GB"))
                    .await?;
                for (code, row) in &unfiltered {
                    match (in_rows.get(code), gb_rows.get(code)) {
                        (Some(part), None) | (None, Some(part)) if part == row => {}
                        other => {
                            return Err(format!(
                            "{code} is not partitioned by jurisdiction: {row:?} against {other:?}"
                        ))
                        }
                    }
                }
                if in_rows.len() + gb_rows.len() != unfiltered.len() {
                    return Err(
                        "the jurisdiction filter returned a code the report lacks".to_string()
                    );
                }
                Ok(())
            }
        },
    );
}

/// The Copilot `tax_report` tool, over the same read: its output keeps its
/// shape, gains each row's jurisdiction, and a credit note reduces what an
/// invoice collected.
///
/// Validates: Requirements 7.1, 7.3.
pub async fn copilot_tax_report_tool_nets_credit_notes(reg: &DbRegistry, t: &Tenant) {
    activate_canonical_lane(reg, t).await;
    let codes = vec!["HA18".to_string()];
    let line = LineGen {
        quantity: 10,
        price_cents: 10_000,
        code: 0,
        item: None,
    };
    let (invoice, version) = draft(
        reg,
        t,
        draft_spec(
            t,
            DocumentKind::Invoice,
            "INR",
            vec![line_spec(t, &codes, &line)],
        ),
    )
    .await;
    issue_on(reg, t, invoice, version, None, "2026-07-10").await;
    let run = |args: Json| async move {
        core_lib::copilot::tools::invoke(reg, &t.tctx, "tax_report", args, None, None)
            .await
            .expect("tax_report tool")
    };
    let row_of = |result: &Json| {
        result["rows"]
            .as_array()
            .unwrap_or_else(|| panic!("no rows in {result}"))
            .iter()
            .find(|r| r["tax_code"] == "HA18")
            .cloned()
            .unwrap_or_else(|| panic!("no HA18 row in {result}"))
    };
    let args = serde_json::json!({"start": "2026-07-01", "end": "2026-07-31"});
    let before = run(args.clone()).await;
    assert!(before.invoked, "{before:?}");
    let result = before.result.expect("result");
    let row = row_of(&result);
    assert_eq!(row["jurisdiction"], "IN");
    assert_eq!(row["taxable_base"], "1000.0000");
    assert_eq!(row["tax_collected"], "180.0000");
    assert_eq!(row["tax_paid"], "0.0000");
    assert_eq!(row["net_payable"], "180.0000");
    assert_eq!(result["total_collected"], "180.0000");

    let note = correct_on(reg, t, invoice, "2026-07-20").await;
    let after = run(args.clone()).await.result.expect("result");
    let row = row_of(&after);
    assert_eq!(row["taxable_base"], "0.0000", "{after}");
    assert_eq!(row["tax_collected"], "0.0000", "{after}");
    assert_eq!(after["total_net_payable"], "0.0000");

    // The note alone, in a range that holds only its date, is negative.
    let only_note = run(serde_json::json!({"start": "2026-07-15", "end": "2026-07-31"}))
        .await
        .result
        .expect("result");
    let row = row_of(&only_note);
    assert_eq!(row["taxable_base"], "-1000.0000", "{only_note}");
    assert_eq!(row["tax_collected"], "-180.0000", "{only_note}");

    // Voiding the note on a later date puts the tax back from that date.
    void_on(reg, t, note, "2026-07-25").await;
    let voided = run(serde_json::json!({"start": "2026-07-21", "end": "2026-07-31"}))
        .await
        .result
        .expect("result");
    let row = row_of(&voided);
    assert_eq!(row["tax_collected"], "180.0000", "{voided}");

    // A registration that holds no tax gives an empty report, and a bad range
    // is refused.
    let none = run(serde_json::json!({
        "start": "2026-07-01", "end": "2026-07-31",
        "registration_id": Uuid::new_v4().to_string()
    }))
    .await
    .result
    .expect("result");
    assert_eq!(none["rows"], serde_json::json!([]));
    assert_eq!(none["total_collected"], "0.0000");
    assert!(core_lib::copilot::tools::invoke(
        reg,
        &t.tctx,
        "tax_report",
        serde_json::json!({"start": "2026-07-31", "end": "2026-07-01"}),
        None,
        None,
    )
    .await
    .is_err());
}

/// Before activation the report still reads `tax_postings`: every row there is
/// a forward entry, dated by its posting time, and the registration and
/// jurisdiction filters apply to its columns.
///
/// Validates: Requirements 7.1.
pub async fn report_reads_tax_postings_before_activation(reg: &DbRegistry, t: &Tenant) {
    let registration = Uuid::new_v4();
    exec(
        reg,
        &t.schema,
        &format!(
            "INSERT INTO tax_postings (source_event_id, journal_entry_id, tax_code, \
             component_name, direction, taxed_line_seq, base_amount, tax_amount, posted_at, \
             registration_id, jurisdiction) VALUES \
             ('{e1}', '{j1}', 'LEG18', 'GST', 'OUTPUT', 1, 1000, 180, '2026-07-10T10:00:00Z', '{registration}', 'IN'), \
             ('{e2}', '{j2}', 'LEG18', 'GST', 'OUTPUT', 1, 500, 90, '2026-07-31T23:59:59Z', NULL, ''), \
             ('{e3}', '{j3}', 'LEG7', 'VAT', 'INPUT', 1, 200, 15, '2026-08-01T00:00:00Z', NULL, 'GB')",
            e1 = Uuid::new_v4(),
            e2 = Uuid::new_v4(),
            e3 = Uuid::new_v4(),
            j1 = Uuid::new_v4(),
            j2 = Uuid::new_v4(),
            j3 = Uuid::new_v4(),
        ),
    )
    .await;
    let reader = P4Reader::open(reg, t).await;
    let july = reader
        .report("2026-07-01", "2026-07-31", None, None)
        .await
        .expect("july report");
    assert_eq!(july.keys().collect::<Vec<_>>(), vec!["LEG18"]);
    let row = &july["LEG18"];
    assert_eq!(
        (row.base, row.collected, row.paid),
        (Decimal::new(1500, 0), Decimal::new(270, 0), Decimal::ZERO)
    );
    assert_eq!(row.jurisdiction.as_deref(), Some("IN"));
    let august = reader
        .report("2026-08-01", "2026-08-01", None, None)
        .await
        .expect("august report");
    assert_eq!(august["LEG7"].paid, Decimal::new(15, 0));
    let attributed = reader
        .report(
            "2026-07-01",
            "2026-08-31",
            Some(&registration.to_string()),
            None,
        )
        .await
        .expect("registration report");
    assert_eq!(attributed.keys().collect::<Vec<_>>(), vec!["LEG18"]);
    assert_eq!(attributed["LEG18"].collected, Decimal::new(180, 0));
    let gb = reader
        .report("2026-07-01", "2026-08-31", None, Some("GB"))
        .await
        .expect("jurisdiction report");
    assert_eq!(gb.keys().collect::<Vec<_>>(), vec!["LEG7"]);
}

// ---------------------------------------------------------------------------
// Input tax accounts (slice 3, requirements 6.1 to 6.3, 2.10)
// ---------------------------------------------------------------------------

/// A pack that declares an `ASSET` input role on its only component: output
/// tax on `2290`, recoverable input tax on `1490`.
fn input_role_pack() -> core_lib::tax::PackDescriptor {
    parse_pack(
        r#"{"pack_id":"sg-gst","version":"2026.2.0","display_name":"Singapore GST",
        "registration_label":"GST registration no.",
        "account_roles":[
            {"role":"GST_OUTPUT","suggested_number":"2290",
             "suggested_name":"GST payable","account_type":"LIABILITY"},
            {"role":"GST_INPUT","suggested_number":"1490",
             "suggested_name":"GST input credit","account_type":"ASSET"}],
        "jurisdictions":[{"id":"SG","name":"Singapore","codes":[
            {"code":"GST-SG-9","name":"GST 9%","components":[
                {"name":"GST","rate":"9","account_role":"GST_OUTPUT",
                 "input_account_role":"GST_INPUT"}]}]}]}"#,
    )
    .expect("input role pack")
}

/// Register, review, activate and enable [`input_role_pack`] through the
/// public commands, as a person with `policy:manage` would.
async fn enable_input_role_pack(reg: &DbRegistry, t: &Tenant) {
    let pack = input_role_pack();
    let manifest = store::export_manifest(
        &pack,
        "SG",
        &ExportOptions {
            source_ref: "test:input-role-pack",
            source_label: "Test",
            accessed_on: "2026-11-20",
            reviewed: false,
        },
    )
    .expect("export");
    let parsed = parse_manifest(&manifest).expect("manifest");
    ext::register_pack(reg, &t.ctx, &key("ir-register"), RegisterSpec { manifest })
        .await
        .expect("register");
    ext::review_config(
        reg,
        &t.ctx,
        &key("ir-review"),
        ReviewConfigSpec {
            pack_id: parsed.pack_id.clone(),
            pack_version: parsed.version.clone(),
            rows: parsed
                .config_rows
                .iter()
                .map(|r| ConfigRowRef {
                    row_key: r.row_key.clone(),
                    effective_from: r.effective_from,
                })
                .collect(),
            reviewed_version: parsed.version.clone(),
        },
    )
    .await
    .expect("review");
    committed(
        ext::activate_pack(
            reg,
            &t.ctx,
            &key("ir-activate"),
            ActivateSpec {
                pack_id: parsed.pack_id.clone(),
                pack_version: parsed.version.clone(),
                scope: ActivationScope::Production,
                as_of: chrono::Utc::now().date_naive(),
                reviewed_version: parsed.version.clone(),
                evidence_ref: None,
                provider_review: None,
            },
        )
        .await
        .expect("activate"),
        "activate",
    );
    committed(
        tax_cmd::enable(
            reg,
            &t.ctx,
            &key("ir-enable"),
            EnableRequest {
                pack_id: "sg-gst".into(),
                jurisdiction: "SG".into(),
                registration_number: "M12345678X".into(),
                account_map: Default::default(),
            },
        )
        .await
        .expect("enable sg-gst"),
        "enable sg-gst",
    );
}

/// The draft preview's tax total and the account of its first tax component.
async fn preview_tax(reg: &DbRegistry, t: &Tenant, header_id: Uuid) -> (Decimal, String) {
    let conn = reg.dedicated_tenant_pool_connection().await.expect("conn");
    let tx = conn.begin().await.expect("begin");
    tx.execute_unprepared(&format!(
        "SET LOCAL search_path TO \"{}\", public",
        t.schema
    ))
    .await
    .expect("search_path");
    let calc = core_lib::finance::commercial::documents::drafts::preview(&tx, &t.ctx, &header_id)
        .await
        .expect("preview");
    tx.rollback().await.ok();
    let account = calc.lines[0].components[0].account_number.clone();
    (calc.tax_total, account)
}

/// The tax lines of one journal as `(account, debit, credit, direction)`.
async fn tax_postings(
    reg: &DbRegistry,
    t: &Tenant,
    header_id: Uuid,
) -> Vec<(String, Decimal, Decimal, String)> {
    let journal = header_journal(reg, t, header_id, "journal_id").await;
    journal_lines(reg, t, &journal)
        .await
        .into_iter()
        .filter_map(|l| {
            let direction = l.tax.as_ref()?["direction"].as_str()?.to_string();
            Some((l.account, l.debit, l.credit, direction))
        })
        .collect()
}

/// A bill drafted with a pack code that declares an input role posts its tax
/// to the input account, a legacy draft bill (no tax source) still posts to
/// the payable account, an invoice never uses the input account, the
/// amounts are the same on every path, and the debit note correcting the bill
/// reverses the tax on the input account. Requirements 6.3, 2.10.
pub async fn input_tax_posts_to_the_input_account(reg: &DbRegistry, t: &Tenant) {
    enable_input_role_pack(reg, t).await;
    let stored = scalar(
        reg,
        &t.schema,
        "SELECT components::text AS v FROM tax_codes WHERE code = 'GST-SG-9'",
    )
    .await;
    let components: Json = serde_json::from_str(&stored).expect("components json");
    assert_eq!(components[0]["account_number"], "2290");
    assert_eq!(components[0]["input_account_number"], "1490");
    assert_eq!(
        count(
            reg,
            &t.schema,
            "SELECT count(*)::text AS v FROM chart_of_accounts \
             WHERE account_number = '1490' AND account_type = 'ASSET'",
        )
        .await,
        1,
        "enabling the registration created the input account"
    );

    for (quantity, price_cents) in [(3u32, 123_456u32), (1, 1), (17, 99_999)] {
        let line = LineGen {
            quantity,
            price_cents,
            code: 0,
            item: None,
        };
        let codes = vec!["GST-SG-9".to_string()];
        let spec = |kind| draft_spec(t, kind, "INR", vec![line_spec(t, &codes, &line)]);

        // A bill: input tax on the input account, the payable credited gross.
        let (bill, version) = draft(reg, t, spec(DocumentKind::Bill)).await;
        let source = scalar(
            reg,
            &t.schema,
            &format!("SELECT tax_source AS v FROM commercial_lines_v2 WHERE header_id = '{bill}'"),
        )
        .await;
        assert_eq!(source, "NOT_DETERMINED", "a new line carries a source");
        let (preview_total, preview_account) = preview_tax(reg, t, bill).await;
        assert_eq!(
            preview_account, "1490",
            "the preview posts where issue will"
        );
        issue(reg, t, bill, version, None).await;
        let posted = tax_postings(reg, t, bill).await;
        assert_eq!(posted.len(), 1, "{posted:?}");
        let (account, debit, credit, direction) = &posted[0];
        assert_eq!(account, "1490");
        assert_eq!(direction, "INPUT");
        assert!(credit.is_zero() && *debit > Decimal::ZERO, "{posted:?}");
        let row_account = scalar(
            reg,
            &t.schema,
            &format!(
                "SELECT account_number AS v FROM commercial_line_taxes WHERE header_id = '{bill}'"
            ),
        )
        .await;
        assert_eq!(row_account, "1490", "the line-tax row names the account");
        assert_eq!(
            *debit, preview_total,
            "the preview and the journal agree on the tax"
        );

        // The same bill saved before the migration (no source): the code's
        // own account, the same amounts.
        let (legacy, legacy_version) = draft(reg, t, spec(DocumentKind::Bill)).await;
        exec(
            reg,
            &t.schema,
            &format!(
                "UPDATE commercial_lines_v2 SET tax_source = NULL WHERE header_id = '{legacy}'"
            ),
        )
        .await;
        assert_eq!(preview_tax(reg, t, legacy).await.1, "2290");
        issue(reg, t, legacy, legacy_version, None).await;
        let legacy_posted = tax_postings(reg, t, legacy).await;
        assert_eq!(legacy_posted.len(), 1, "{legacy_posted:?}");
        assert_eq!(
            legacy_posted[0].0, "2290",
            "a legacy line keeps its account"
        );
        assert_eq!(legacy_posted[0].1, *debit, "the amount does not change");
        async fn header_totals(reg: &DbRegistry, t: &Tenant, id: Uuid) -> String {
            scalar(
                reg,
                &t.schema,
                &format!(
                    "SELECT (tax_total::text || '/' || gross_total::text) AS v \
                     FROM commercial_headers_v2 WHERE header_id = '{id}'"
                ),
            )
            .await
        }
        assert_eq!(
            header_totals(reg, t, bill).await,
            header_totals(reg, t, legacy).await
        );

        // An invoice never uses the input account.
        let (invoice, invoice_version) = draft(reg, t, spec(DocumentKind::Invoice)).await;
        issue(reg, t, invoice, invoice_version, None).await;
        let out = tax_postings(reg, t, invoice).await;
        assert_eq!(out.len(), 1, "{out:?}");
        assert_eq!(out[0].0, "2290");
        assert_eq!(out[0].2, *debit, "OUTPUT tax is the same amount, credited");
        assert_eq!(out[0].3, "OUTPUT");

        // The debit note reverses the tax on the account the bill used.
        let note = correct(reg, t, bill).await;
        let reversed = tax_postings(reg, t, note).await;
        assert_eq!(reversed.len(), 1, "{reversed:?}");
        assert_eq!(reversed[0].0, "1490");
        assert_eq!(reversed[0].2, *debit);
        assert!(reversed[0].1.is_zero());
    }
}

fn suggestion_shape(row: &Json) -> Vec<String> {
    let mut keys: Vec<String> = row
        .as_object()
        .unwrap_or_else(|| panic!("a suggestion is an object: {row}"))
        .keys()
        .cloned()
        .collect();
    keys.sort();
    keys
}

/// The resolver split keeps what `tax/resolve` and the Copilot `resolve_tax`
/// tool answer: the same suggestion rows (registration, pack, code, name,
/// jurisdiction, supply, reason, availability), one shared context across
/// registrations, a home region derived from the registration number, and
/// bad input refused. The one change of this slice is visible too: a sale to
/// an SEZ unit now classifies as an export, a purchase from one does not.
///
/// Validates: Requirements 2.1, 2.8, 1.7.
pub async fn resolve_read_and_tool_keep_their_shape(reg: &DbRegistry, t: &Tenant) {
    use core_lib::tax::{resolve_tax, ResolveRequest};

    let india = p4_enable(reg, t, "in-gst", "IN", "27AAPFU0939F1ZV").await;
    let britain = p4_enable(reg, t, "uk-vat", "GB", "GB123456789").await;
    let by_registration = |rows: &[core_lib::tax::ResolveRow], id: &str| -> Vec<String> {
        rows.iter()
            .filter(|r| r.registration_id == id)
            .map(|r| r.code.code.clone())
            .collect()
    };

    // One shared context for every registration: France is abroad for both.
    let both = resolve_tax(
        reg,
        &t.tctx,
        &ResolveRequest {
            counterparty_country: Some("FR".into()),
            direction: Some("OUTPUT".into()),
            document_date: Some("2026-11-19".into()),
            ..Default::default()
        },
    )
    .await
    .expect("resolve across registrations");
    assert_eq!(by_registration(&both, &india), ["EXP0"]);
    assert!(!by_registration(&both, &britain).is_empty());
    assert!(both.iter().all(|r| r.code.available));
    let wire = serde_json::to_value(&both[0]).unwrap();
    assert_eq!(
        suggestion_shape(&wire),
        [
            "available",
            "code",
            "jurisdiction",
            "name",
            "pack_id",
            "reason",
            "registration_id",
            "supply"
        ]
    );

    // The home region comes from the registration number (Maharashtra) in
    // the provider's own representation; the request selects the
    // registration.
    let same_state = ResolveRequest {
        registration_id: Some(india.clone()),
        counterparty_country: Some("IN".into()),
        counterparty_region: Some("MH".into()),
        document_date: Some("2026-11-19".into()),
        ..Default::default()
    };
    let intra = resolve_tax(reg, &t.tctx, &same_state)
        .await
        .expect("resolve");
    assert!(intra.iter().all(|r| r.registration_id == india));
    assert!(intra.iter().all(|r| r.code.supply == "intra_state"));
    assert!(intra.iter().any(|r| r.code.code == "GST18"));
    let other_state = ResolveRequest {
        counterparty_region: Some("GJ".into()),
        ..same_state.clone()
    };
    let inter = resolve_tax(reg, &t.tctx, &other_state)
        .await
        .expect("resolve");
    assert!(inter.iter().all(|r| r.code.supply == "inter_state"));
    assert!(inter.iter().any(|r| r.code.code == "IGST18"));

    // An SEZ sale is zero-rated like an export in any state; the same unit
    // as a supplier is classified by state, as before.
    let zone = |direction: &str| ResolveRequest {
        direction: Some(direction.into()),
        party_treatment: Some("sez".into()),
        ..same_state.clone()
    };
    let sale = resolve_tax(reg, &t.tctx, &zone("OUTPUT"))
        .await
        .expect("resolve");
    assert_eq!(
        sale.iter()
            .map(|r| r.code.code.as_str())
            .collect::<Vec<_>>(),
        ["EXP0"]
    );
    let purchase = resolve_tax(reg, &t.tctx, &zone("INPUT"))
        .await
        .expect("resolve");
    assert!(purchase.iter().all(|r| r.code.supply == "intra_state"));

    // Unknown registrations, directions and dates are refused.
    for bad in [
        ResolveRequest {
            registration_id: Some(Uuid::new_v4().to_string()),
            ..Default::default()
        },
        ResolveRequest {
            direction: Some("SIDEWAYS".into()),
            ..Default::default()
        },
        ResolveRequest {
            document_date: Some("2026-13-40".into()),
            ..Default::default()
        },
    ] {
        assert!(resolve_tax(reg, &t.tctx, &bad).await.is_err(), "{bad:?}");
    }

    // The Copilot tool answers with the same rows under `suggestions`.
    let tool = core_lib::copilot::tools::invoke(
        reg,
        &t.tctx,
        "resolve_tax",
        serde_json::json!({
            "registration_id": india,
            "counterparty_country": "IN",
            "counterparty_region": "GJ",
            "document_date": "2026-11-19",
            "direction": "OUTPUT",
        }),
        None,
        None,
    )
    .await
    .expect("resolve_tax tool");
    assert!(tool.invoked, "{tool:?}");
    let result = tool.result.expect("result");
    let suggestions = result["suggestions"].as_array().expect("suggestions");
    assert!(!suggestions.is_empty());
    assert!(suggestions.iter().all(|s| s["supply"] == "inter_state"
        && s["registration_id"] == india
        && s["available"] == true));
    assert_eq!(suggestion_shape(&suggestions[0]), suggestion_shape(&wire));
}
