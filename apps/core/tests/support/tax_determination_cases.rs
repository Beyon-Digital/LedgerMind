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
use core_lib::finance::expenses::service as expenses;
use core_lib::finance::expenses::types::{
    ClaimLineSpec, DecideSpec as DecideClaim, PaidBy, PostSpec as PostClaim,
    RegisterSpec as RegisterClaim, SubmitSpec as SubmitClaim,
};
use core_lib::finance::extensions::manifest::parse_manifest;
use core_lib::finance::extensions::service as ext;
use core_lib::finance::extensions::types::{
    ActivateSpec, ActivationScope, ConfigRowRef, RegisterSpec, ReviewConfigSpec,
};
use core_lib::finance::fx::service as fx_service;
use core_lib::finance::fx::types::ManualRateSpec;
use core_lib::finance::identity;
use core_lib::finance::quick_entry::PurchaseFacts;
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
    /// A service with SAC `998313` and no tax category.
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

pub fn key(label: &str) -> String {
    format!("{label}-{}", Uuid::new_v4())
}

pub fn date(s: &str) -> AccountingDate {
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
        ("ITEM-B", "998313", None),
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
        tax: Default::default(),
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
        tax: Default::default(),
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

pub async fn header_version(reg: &DbRegistry, t: &Tenant, header_id: Uuid) -> i64 {
    count(
        reg,
        &t.schema,
        &format!("SELECT row_version::text AS v FROM commercial_headers_v2 WHERE header_id = '{header_id}'"),
    )
    .await
}

/// Correct an issued invoice or bill with a full credit or debit note.
pub async fn correct(reg: &DbRegistry, t: &Tenant, original: Uuid) -> Uuid {
    correct_on(reg, t, original, POST_DATE).await
}

/// [`correct`] with the note's accounting date `on` (`YYYY-MM-DD`).
pub async fn correct_on(reg: &DbRegistry, t: &Tenant, original: Uuid, on: &str) -> Uuid {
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

pub async fn void(reg: &DbRegistry, t: &Tenant, header_id: Uuid) {
    void_on(reg, t, header_id, POST_DATE).await
}

/// [`void`] with the void journal's accounting date `on` (`YYYY-MM-DD`).
pub async fn void_on(reg: &DbRegistry, t: &Tenant, header_id: Uuid, on: &str) {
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
    // A tenant with no determining registration settles every new line
    // `NOT_DETERMINED`; a correction line that keeps its original's code
    // mirrors that line (`ORIGINAL`, requirement 2.9).
    for tax in &taxes {
        let allowed = if kind.is_correction() {
            matches!(
                tax.tax_source,
                Some(TaxSource::NotDetermined | TaxSource::Original)
            )
        } else {
            tax.tax_source == Some(TaxSource::NotDetermined)
        };
        if !allowed {
            return Err(format!(
                "{header_id}: a new line is NOT_DETERMINED (or ORIGINAL on a correction), got {:?}",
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
    enable_previous_india(reg, t).await;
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
pub struct JournalLineRow {
    pub account: String,
    pub debit: Decimal,
    pub credit: Decimal,
    pub tax: Option<Json>,
}

/// The lines of one journal, in posting order.
pub async fn journal_lines(reg: &DbRegistry, t: &Tenant, journal_id: &str) -> Vec<JournalLineRow> {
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
pub async fn header_journal(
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
    enable_previous_india(reg, t).await;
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
pub async fn activate_canonical_lane(reg: &DbRegistry, t: &Tenant) {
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
    let r1 = enable_previous_india(reg, t).await;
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
            // An ordinary sale by a regular seller: left unknown, these
            // facts would offer India's zero-rate reverse-charge and
            // bill-of-supply codes as well.
            reverse_charge: Some(false),
            home_scheme: Some("regular".into()),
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
        reverse_charge: Some(false),
        home_scheme: (direction == "OUTPUT").then(|| "regular".to_string()),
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

// ---------------------------------------------------------------------------
// Determination on every draft path (slice 4b)
// ---------------------------------------------------------------------------

/// The Maharashtra GSTIN every determining registration in these cases is
/// enabled with: home state `27`.
pub const HOME_GSTIN: &str = "27AAPFU0939F1ZV";

/// Every determined draft in these cases is worked out for this date, so no
/// case depends on the clock.
pub const TAX_DATE: &str = "2026-06-15";

/// Enable the India registration on the bundled `in-gst 2026.4.0`: from then
/// on the entity has a determining registration (home state `27`).
pub async fn enable_determining_india(reg: &DbRegistry, t: &Tenant) -> String {
    p4_enable(reg, t, "in-gst", "IN", HOME_GSTIN).await
}

/// The revision the bundle replaced, as every existing workspace holds it
/// until a person upgrades: it chooses no rate from the item.
fn previous_india_descriptor() -> core_lib::tax::PackDescriptor {
    parse_pack(include_str!("../fixtures/in-gst-2026.1.0.json")).expect("previous pack")
}

/// Enable the India registration on `in-gst 2026.1.0`, the way a workspace
/// that registered before `2026.2.0` was bundled holds it (see
/// [`enable_on_previous_revision`]).
pub async fn enable_previous_india(reg: &DbRegistry, t: &Tenant) -> String {
    enable_on_previous_revision(reg, t, &previous_india_descriptor(), "IN", HOME_GSTIN).await
}

/// Enable a registration on the revision a bundled pack had before its
/// `2026.2.0`, the way a workspace that registered earlier holds it. The
/// registry gets the old revision first, and the registration is enabled
/// before any tax command or read seeds the bundle into the entity (document
/// drafting never does), so it pins `2026.1.0`; the bundled `2026.2.0` is
/// installed by the next tax command or read, after which the registration
/// only has an upgrade available.
pub async fn enable_on_previous_revision(
    reg: &DbRegistry,
    t: &Tenant,
    previous: &core_lib::tax::PackDescriptor,
    jurisdiction: &str,
    registration_number: &str,
) -> String {
    let manifest = store::export_manifest(
        previous,
        jurisdiction,
        &ExportOptions {
            source_ref: &format!("test:{}-{}", previous.pack_id, previous.version),
            source_label: "Previous revision",
            accessed_on: "2026-11-20",
            reviewed: true,
        },
    )
    .expect("export previous revision");
    let conn = reg.dedicated_tenant_pool_connection().await.expect("conn");
    let tx = conn.begin().await.expect("begin");
    tx.execute_unprepared(&format!(
        "SET LOCAL search_path TO \"{}\", public",
        t.schema
    ))
    .await
    .expect("search_path");
    core_lib::finance::extensions::install::install_reviewed_pack_tx(
        &tx,
        t.ctx.entity_id(),
        &manifest,
        "tax-determination-test",
        chrono::Utc::now().date_naive(),
    )
    .await
    .expect("install previous revision");
    let change = core_lib::tax::registrations::enable_tx(
        &tx,
        &t.tctx.tenant_id,
        Some(t.ctx.entity_id()),
        &EnableRequest {
            pack_id: previous.pack_id.clone(),
            jurisdiction: jurisdiction.into(),
            registration_number: registration_number.into(),
            account_map: Default::default(),
        },
        core_lib::tax::registrations::EnableMode::Explicit,
    )
    .await
    .expect("enable on the previous revision");
    assert_eq!(
        change.registration.pack_version, previous.version,
        "the registration must pin the revision before the bundle"
    );
    tx.commit().await.expect("commit");
    change.registration.id
}

/// A valid GSTIN in `state` (two digits): the check character is found by
/// asking the same validator the party master uses.
pub fn gstin_in(state: &str) -> String {
    use core_lib::finance::commercial::master_data::validate::check_identity;
    "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ"
        .chars()
        .map(|c| format!("{state}AAPFU0939F1Z{c}"))
        .find(|g| check_identity("IN", "GSTIN", g).is_ok())
        .expect("a check character exists")
}

/// One address of a generated party: kind, ISO country, region text.
pub type Address = (&'static str, &'static str, &'static str);

/// A party that is both a customer and a vendor, with the stored tax
/// treatment, GSTIN and primary addresses given.
pub async fn make_party(
    reg: &DbRegistry,
    t: &Tenant,
    name: &str,
    treatment: Option<&str>,
    gstin: Option<&str>,
    addresses: &[Address],
) -> Uuid {
    let id = Uuid::new_v4();
    let entity = t.ctx.entity_id();
    let command = Uuid::new_v4();
    let treatment_sql = treatment
        .map(|v| format!("'{v}'"))
        .unwrap_or_else(|| "NULL".into());
    let mut sql = format!(
        "INSERT INTO parties (party_id, entity_id, display_name, party_kind, tax_treatment, \
         created_command_id, created_by_kind, created_by_id) \
         VALUES ('{id}', '{entity}', '{name}', 'ORGANIZATION', {treatment_sql}, \
                 '{command}', 'USER', '{}'); \
         INSERT INTO party_roles (party_role_id, entity_id, party_id, role, opened_command_id) \
         VALUES ('{}', '{entity}', '{id}', 'CUSTOMER', '{command}'), \
                ('{}', '{entity}', '{id}', 'VENDOR', '{command}');",
        t.tctx.user_id,
        Uuid::new_v4(),
        Uuid::new_v4(),
    );
    sql.push_str(&party_facts_sql(&entity, &id, gstin, addresses));
    exec(reg, &t.schema, &sql).await;
    id
}

/// The statements that give a party its GSTIN and primary addresses.
fn party_facts_sql(
    entity: &Uuid,
    party: &Uuid,
    gstin: Option<&str>,
    addresses: &[Address],
) -> String {
    let mut sql = String::new();
    if let Some(gstin) = gstin {
        sql.push_str(&format!(
            "INSERT INTO party_tax_identities \
             (tax_identity_id, entity_id, party_id, jurisdiction, identity_type, identity_value) \
             VALUES ('{}', '{entity}', '{party}', 'IN', 'GSTIN', '{gstin}');",
            Uuid::new_v4()
        ));
    }
    for (kind, country, region) in addresses {
        sql.push_str(&format!(
            "INSERT INTO party_addresses \
             (address_id, entity_id, party_id, address_kind, line1, region, country_code, is_primary) \
             VALUES ('{}', '{entity}', '{party}', '{kind}', '1 Main Road', '{region}', '{country}', true);",
            Uuid::new_v4()
        ));
    }
    sql
}

/// A catalog item of `kind` with the tax category given.
pub async fn make_item(
    reg: &DbRegistry,
    t: &Tenant,
    sku: &str,
    kind: CatalogItemKind,
    category: Option<&str>,
) -> Uuid {
    let out = committed(
        md::upsert_catalog_item(
            reg,
            &t.ctx,
            &key("item"),
            CatalogItemSpec {
                sku: sku.into(),
                label: sku.into(),
                description: String::new(),
                item_kind: kind,
                uom: None,
                price: None,
                hsn_sac: None,
                tax_category: category.map(str::to_string),
            },
        )
        .await
        .expect("item"),
        "item",
    );
    out["catalog_item_id"].as_str().unwrap().parse().unwrap()
}

/// The typed lines of a document, in order.
pub async fn typed_lines(reg: &DbRegistry, t: &Tenant, header_id: Uuid) -> Vec<DocumentLine> {
    let conn = reg.dedicated_tenant_pool_connection().await.expect("conn");
    let tx = conn.begin().await.expect("begin");
    tx.execute_unprepared(&format!(
        "SET LOCAL search_path TO \"{}\", public",
        t.schema
    ))
    .await
    .expect("search_path");
    let lines = rows::list_lines(&tx, &header_id).await.expect("lines");
    tx.rollback().await.ok();
    lines
}

/// One service or goods line of 1000.00 for `item`, taxed as `code` says.
pub fn tline(item: Option<Uuid>, code: Option<&str>) -> DraftLineSpec {
    DraftLineSpec {
        tax: Default::default(),
        catalog_item_id: item,
        description: "Work".into(),
        quantity: "1.00000000".into(),
        unit_price: "1000.00000000".into(),
        uom_code: None,
        discount_percent: None,
        tax_code: code.map(str::to_string),
        tax_mode: None,
        account_id: None,
        dimension_set_id: None,
        source_line_ref: None,
    }
}

/// `tline` with a written choice: `NO_TAX` and/or a reason.
fn tline_with(
    item: Option<Uuid>,
    code: Option<&str>,
    no_tax: bool,
    reason: Option<&str>,
) -> DraftLineSpec {
    let mut line = tline(item, code);
    line.tax.choice = no_tax.then_some(TaxChoiceSpec::NoTax);
    line.tax.reason = reason.map(str::to_string);
    line
}

/// A draft for `party` whose tax is worked out for [`TAX_DATE`].
pub fn tdraft(t: &Tenant, kind: DocumentKind, party: Uuid, lines: Vec<DraftLineSpec>) -> DraftSpec {
    let mut spec = draft_spec(t, kind, "INR", lines);
    spec.party_id = party;
    spec.tax.tax_date = Some(date(TAX_DATE));
    spec
}

/// The reason a command was refused with: the recorded receipt's, or the
/// error's. Panics when the command succeeded.
pub fn refusal(
    result: Result<Execution, core_lib::finance::commercial::documents::DocumentError>,
) -> String {
    let reason = match result {
        Ok(Execution::Committed { receipt, .. }) => {
            assert_ne!(receipt.state.as_str(), "SUCCEEDED", "expected a refusal");
            receipt.error_reason.clone().unwrap_or_default()
        }
        Ok(other) => panic!("expected a refusal, got {other:?}"),
        Err(e) => e.reason().to_string(),
    };
    reason
        .strip_prefix("command:")
        .unwrap_or(&reason)
        .to_string()
}

pub async fn draft_refusal(reg: &DbRegistry, t: &Tenant, spec: DraftSpec) -> String {
    refusal(service::draft_document(reg, &t.ctx, &key("draft"), spec).await)
}

pub async fn update_draft(reg: &DbRegistry, t: &Tenant, spec: UpdateDraftSpec) {
    committed(
        service::update_document(reg, &t.ctx, &key("update"), spec)
            .await
            .expect("update command"),
        "update",
    );
}

pub fn header_update(header_id: Uuid, version: i64) -> UpdateDraftSpec {
    UpdateDraftSpec {
        tax: Default::default(),
        header_id,
        expected_version: version,
        party_id: None,
        series_id: None,
        currency: None,
        payment_terms_id: None,
        due_date: None,
        independent_credit_reason: None,
        doc_discount_percent: None,
        doc_discount_amount: None,
        memo: None,
        lines: None,
    }
}

pub fn source_of(line: &DocumentLine) -> TaxSource {
    line.tax_source.expect("a new line has a tax source")
}

fn record_text(line: &DocumentLine, path: &[&str]) -> Option<String> {
    let mut node = line.tax_determination.as_ref()?;
    for step in path {
        node = node.get(*step)?;
    }
    node.as_str().map(str::to_string)
}

/// The party and item cast of the determination cases.
pub struct Cast {
    /// Maharashtra GSTIN (the registration's own state).
    pub same_state: Uuid,
    /// Karnataka, by billing address only.
    pub other_state: Uuid,
    /// A customer abroad.
    pub abroad: Uuid,
    /// An SEZ unit in Karnataka.
    pub zone: Uuid,
    /// Unregistered, in Karnataka.
    pub unregistered: Uuid,
    /// An overseas supplier.
    pub overseas: Uuid,
    /// SERVICE item in `gst-18` (the harness's item A).
    pub service_18: Uuid,
    /// SERVICE item with no tax category (the harness's item B).
    pub service_unknown: Uuid,
    /// GOOD item in `gst-5`.
    pub goods_5: Uuid,
}

pub async fn cast(reg: &DbRegistry, t: &Tenant) -> Cast {
    Cast {
        same_state: make_party(reg, t, "Mumbai Traders", None, Some(HOME_GSTIN), &[]).await,
        other_state: make_party(
            reg,
            t,
            "Bengaluru Retail",
            None,
            None,
            &[("BILLING", "IN", "Karnataka")],
        )
        .await,
        abroad: make_party(
            reg,
            t,
            "Overseas Buyer",
            None,
            None,
            &[("BILLING", "US", "California")],
        )
        .await,
        zone: make_party(reg, t, "Zone Unit", Some("SEZ"), Some(&gstin_in("29")), &[]).await,
        unregistered: make_party(
            reg,
            t,
            "Corner Shop",
            Some("UNREGISTERED"),
            None,
            &[("REGISTERED", "IN", "Karnataka")],
        )
        .await,
        overseas: make_party(
            reg,
            t,
            "Foreign Vendor",
            Some("OVERSEAS"),
            None,
            &[("REGISTERED", "DE", "Bavaria")],
        )
        .await,
        service_18: t.item_a,
        service_unknown: t.item_b,
        goods_5: make_item(reg, t, "GOODS-5", CatalogItemKind::Good, Some("gst-5")).await,
    }
}

/// Draft one document and read its lines back.
async fn draft_lines(
    reg: &DbRegistry,
    t: &Tenant,
    kind: DocumentKind,
    party: Uuid,
    lines: Vec<DraftLineSpec>,
) -> (Uuid, Vec<DocumentLine>) {
    let (header_id, _) = draft(reg, t, tdraft(t, kind, party, lines)).await;
    let lines = typed_lines(reg, t, header_id).await;
    (header_id, lines)
}

/// Requirements 1.1 to 1.9, 2.1 to 2.8 and 3.2 on the draft command: every
/// supply the India pack distinguishes settles to the code the pack's rules
/// choose, a purchase outside the document tax is `NOT_TAXABLE`, a line with
/// no usable category is `UNRESOLVED` with its candidates, and the line
/// records the facts it was determined from.
pub async fn drafts_determine_every_supply_case(reg: &DbRegistry, t: &Tenant) {
    enable_determining_india(reg, t).await;
    let c = cast(reg, t).await;
    let sale = |party: Uuid, item: Option<Uuid>| {
        let lines = vec![tline(item, None)];
        draft_lines(reg, t, DocumentKind::Invoice, party, lines)
    };

    // Sales: the place of supply against the registration's home state.
    let cases = [
        (c.same_state, "GST18", "intra_state"),
        (c.other_state, "IGST18", "inter_state"),
        (c.abroad, "EXP0", "export"),
        (c.zone, "EXP0", "export"),
    ];
    for (party, code, supply) in cases {
        let (_, lines) = sale(party, Some(c.service_18)).await;
        let line = &lines[0];
        assert_eq!(source_of(line), TaxSource::Determined, "{code}");
        assert_eq!(line.tax_code.as_deref(), Some(code));
        assert_eq!(line.determined_tax_code.as_deref(), Some(code));
        assert_eq!(record_text(line, &["supply"]).as_deref(), Some(supply));
        assert_eq!(
            record_text(line, &["tax_date"]).as_deref(),
            Some(TAX_DATE),
            "the record names the date it was worked out for"
        );
        assert_eq!(
            record_text(line, &["pack_version"]).as_deref(),
            Some("2026.4.0")
        );
        assert!(record_text(line, &["registration_id"]).is_some());
    }
    // A sale of goods is taxed where they go: no address, so the GSTIN.
    let (_, lines) = sale(c.same_state, Some(c.goods_5)).await;
    assert_eq!(lines[0].tax_code.as_deref(), Some("GST5"));
    assert_eq!(lines[0].tax_amount, Decimal::new(500_000, 4));
    // The computed columns follow the determined code exactly: 9% + 9%.
    let (_, lines) = sale(c.same_state, Some(c.service_18)).await;
    assert_eq!(lines[0].tax_amount, Decimal::new(1_800_000, 4));
    assert_eq!(lines[0].gross_amount, Decimal::new(11_800_000, 4));
    assert_eq!(
        record_text(&lines[0], &["place_of_supply", "source"]).as_deref(),
        Some("gstin")
    );

    // Purchases: the supplier's location against the home state.
    let purchase = |party: Uuid| {
        draft_lines(
            reg,
            t,
            DocumentKind::Bill,
            party,
            vec![tline(Some(c.service_18), None)],
        )
    };
    let (_, lines) = purchase(c.other_state).await;
    assert_eq!(lines[0].tax_code.as_deref(), Some("IGST18"));
    assert_eq!(source_of(&lines[0]), TaxSource::Determined);
    let (_, lines) = purchase(c.same_state).await;
    assert_eq!(lines[0].tax_code.as_deref(), Some("GST18"));
    // A purchase from an unregistered supplier, and one from overseas, carry
    // no document GST: the line is not taxable, never a guess.
    for (party, reason) in [
        (c.unregistered, "supplier_not_charging_gst"),
        (c.overseas, "import_outside_document_tax"),
    ] {
        let (_, lines) = purchase(party).await;
        let line = &lines[0];
        assert_eq!(source_of(line), TaxSource::NotTaxable, "{reason}");
        assert_eq!(line.tax_code, None);
        assert_eq!(line.tax_amount, Decimal::ZERO);
        assert_eq!(record_text(line, &["reason"]).as_deref(), Some(reason));
    }

    // No category, or no item at all: the line is unresolved, still saved,
    // naming what is missing and the codes that fit.
    for item in [Some(c.service_unknown), None] {
        let (_, lines) = sale(c.same_state, item).await;
        let line = &lines[0];
        assert_eq!(source_of(line), TaxSource::Unresolved);
        assert_eq!(line.tax_code, None);
        assert_eq!(line.tax_amount, Decimal::ZERO);
        assert_eq!(
            record_text(line, &["reason"]).as_deref(),
            Some("missing_fact:item_category")
        );
        let candidates: Vec<String> = line.tax_determination.as_ref().unwrap()["candidates"]
            .as_array()
            .expect("candidates")
            .iter()
            .map(|c| c["code"].as_str().unwrap().to_string())
            .collect();
        assert_eq!(candidates, ["GST0", "GST5", "GST18", "GST40"]);
        assert!(line.tax_determination.as_ref().unwrap()["unknown"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f == "item_category"));
    }

    // A quote is determined like an invoice, a debit note like a bill.
    let (_, lines) = draft_lines(
        reg,
        t,
        DocumentKind::Quote,
        c.other_state,
        vec![tline(Some(c.service_18), None)],
    )
    .await;
    assert_eq!(lines[0].tax_code.as_deref(), Some("IGST18"));
}

/// Requirements 3.1 to 3.6: an explicit choice equal to the determined
/// outcome is `DETERMINED`; a different code, or "no tax", is an `OVERRIDE`
/// that needs a written reason; on an unresolved line a code or "no tax" is
/// `MANUAL`; a code must be applicable, active and in force on the tax date;
/// every override and manual choice is audited under the document's own key.
pub async fn choices_overrides_and_refusals(reg: &DbRegistry, t: &Tenant) {
    enable_determining_india(reg, t).await;
    let c = cast(reg, t).await;
    let service = Some(c.service_18);
    let unknown = Some(c.service_unknown);
    let party = c.same_state;
    let invoice = |lines: Vec<DraftLineSpec>| tdraft(t, DocumentKind::Invoice, party, lines);

    // The same code as determination chose needs no reason.
    let (_, lines) = draft_lines(
        reg,
        t,
        DocumentKind::Invoice,
        party,
        vec![tline(service, Some("GST18"))],
    )
    .await;
    assert_eq!(source_of(&lines[0]), TaxSource::Determined);

    // A different code, or no tax, needs a reason (3.3).
    assert_eq!(
        draft_refusal(reg, t, invoice(vec![tline(service, Some("GST5"))])).await,
        "tax_override_reason_required:1:GST18"
    );
    assert_eq!(
        draft_refusal(reg, t, invoice(vec![tline_with(service, None, true, None)])).await,
        "tax_override_reason_required:1:GST18"
    );
    // A blank reason and one over 500 characters are no reason.
    for reason in ["   ".to_string(), "x".repeat(501)] {
        assert_eq!(
            draft_refusal(
                reg,
                t,
                invoice(vec![tline_with(
                    service,
                    Some("GST5"),
                    false,
                    Some(&reason)
                )])
            )
            .await,
            "tax_override_reason_required:1:GST18"
        );
    }
    // The refusal names the line it is about.
    assert_eq!(
        draft_refusal(
            reg,
            t,
            invoice(vec![tline(service, None), tline(service, Some("GST5"))])
        )
        .await,
        "tax_override_reason_required:2:GST18"
    );
    // A code and "no tax" together are contradictory.
    assert_eq!(
        draft_refusal(
            reg,
            t,
            invoice(vec![tline_with(service, Some("GST5"), true, Some("why"))])
        )
        .await,
        "tax_choice_conflict:1"
    );

    // With a reason the line is an override that keeps the determined code.
    let reason = "Customer holds a lower-rate certificate";
    let (override_id, lines) = draft_lines(
        reg,
        t,
        DocumentKind::Invoice,
        party,
        vec![
            tline_with(service, Some("GST5"), false, Some(reason)),
            tline_with(service, None, true, Some("Export under bond, no GST")),
        ],
    )
    .await;
    assert_eq!(source_of(&lines[0]), TaxSource::Override);
    assert_eq!(lines[0].tax_code.as_deref(), Some("GST5"));
    // An override keeps the code determination chose, so the change stays visible.
    assert_eq!(lines[0].determined_tax_code.as_deref(), Some("GST18"));
    assert_eq!(lines[1].determined_tax_code.as_deref(), Some("GST18"));
    assert_eq!(lines[0].tax_reason.as_deref(), Some(reason));
    assert_eq!(lines[0].tax_amount, Decimal::new(500_000, 4));
    assert_eq!(source_of(&lines[1]), TaxSource::Override);
    assert_eq!(lines[1].tax_code, None);
    assert_eq!(lines[1].tax_amount, Decimal::ZERO);

    // The audit note of the command lists both lines under the document's key.
    let note = scalar(
        reg,
        &t.schema,
        &format!(
            "SELECT (detail->'tax_determination:{override_id}')::text AS v \
             FROM command_audit_events WHERE detail ? 'tax_determination:{override_id}'"
        ),
    )
    .await;
    let note: Json = serde_json::from_str(&note).expect("note");
    let entries = note.as_array().expect("entries");
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0]["ordinal"], 1);
    assert_eq!(entries[0]["source"], "OVERRIDE");
    assert_eq!(entries[0]["determined"], "GST18");
    assert_eq!(entries[0]["chosen"], "GST5");
    assert_eq!(entries[0]["reason"], reason);
    assert_eq!(entries[0]["principal_kind"], "USER");
    assert_eq!(entries[1]["chosen"], "no_tax");

    // Unresolved lines: a code or "no tax" is a manual choice, no reason
    // needed (3.4); a code nobody can use is refused.
    let (_, lines) = draft_lines(
        reg,
        t,
        DocumentKind::Invoice,
        party,
        vec![
            tline(unknown, Some("GST18")),
            tline_with(unknown, None, true, None),
            tline(unknown, Some("HA18")),
        ],
    )
    .await;
    assert_eq!(
        lines.iter().map(source_of).collect::<Vec<_>>(),
        [TaxSource::Manual; 3]
    );
    assert_eq!(lines[0].tax_code.as_deref(), Some("GST18"));
    assert_eq!(lines[1].tax_code, None);
    assert_eq!(
        lines[2].tax_code.as_deref(),
        Some("HA18"),
        "a hand-authored code is allowed"
    );
    assert_eq!(
        draft_refusal(reg, t, invoice(vec![tline(unknown, Some("NOPE"))])).await,
        "tax_code_not_applicable:1:NOPE"
    );

    // An inactive code is refused where a choice names it (3.5).
    exec(
        reg,
        &t.schema,
        "INSERT INTO tax_codes (code, name, jurisdiction, inclusive, components, is_active) \
         VALUES ('HAOFF','Retired','IN',false,'[{\"name\":\"GST\",\"rate\":\"1\",\"account_number\":\"2300\"}]',false)",
    )
    .await;
    assert_eq!(
        draft_refusal(
            reg,
            t,
            invoice(vec![tline_with(
                service,
                Some("HAOFF"),
                false,
                Some("old rate")
            )])
        )
        .await,
        "tax_code_inactive:1:HAOFF"
    );
    // A code outside its window is refused for the tax date, and allowed for
    // a date inside it.
    assert_eq!(
        draft_refusal(
            reg,
            t,
            invoice(vec![tline_with(
                service,
                Some("GST12"),
                false,
                Some("old rate")
            )])
        )
        .await,
        format!("tax_code_not_in_force:1:GST12:{TAX_DATE}")
    );
    let mut backdated = invoice(vec![tline_with(
        service,
        Some("GST12"),
        false,
        Some("old rate"),
    )]);
    backdated.tax.tax_date = Some(date("2025-08-14"));
    let (backdated_id, _) = draft(reg, t, backdated).await;
    let lines = typed_lines(reg, t, backdated_id).await;
    assert_eq!(source_of(&lines[0]), TaxSource::Override);
    assert_eq!(lines[0].tax_code.as_deref(), Some("GST12"));
}

fn pos(value: &str, reason: Option<&str>) -> PosOverrideSpec {
    PosOverrideSpec {
        value: value.into(),
        reason: reason.map(str::to_string),
    }
}

pub async fn header_detail(reg: &DbRegistry, t: &Tenant, header_id: Uuid) -> Json {
    let detail = scalar(
        reg,
        &t.schema,
        &format!(
            "SELECT detail::text AS v FROM commercial_headers_v2 WHERE header_id = '{header_id}'"
        ),
    )
    .await;
    serde_json::from_str(&detail).expect("detail")
}

/// Requirements 3.7 and 3.9 and 1.8: a place-of-supply override and a tax date
/// are stored on the draft header (other `detail` keys survive an update);
/// they steer determination on create and on update; a header-only update
/// that changes the party, the place of supply or the tax date re-settles the
/// saved lines in place, keeping the stored choice of an override or manual
/// line; and an override needs a valid value and a reason.
pub async fn place_of_supply_and_tax_date_paths(reg: &DbRegistry, t: &Tenant) {
    enable_determining_india(reg, t).await;
    let c = cast(reg, t).await;
    let old_rate = make_item(reg, t, "OLD-12", CatalogItemKind::Service, Some("gst-12")).await;
    let service = Some(c.service_18);

    // On create: the override sends a Maharashtra sale to Karnataka.
    let mut spec = tdraft(
        t,
        DocumentKind::Invoice,
        c.same_state,
        vec![tline(service, None)],
    );
    spec.tax.place_of_supply = Some(pos("29", Some("Shipped to the Bengaluru branch")));
    let (header_id, version) = draft(reg, t, spec).await;
    let lines = typed_lines(reg, t, header_id).await;
    assert_eq!(lines[0].tax_code.as_deref(), Some("IGST18"));
    assert_eq!(
        record_text(&lines[0], &["place_of_supply", "source"]).as_deref(),
        Some("override")
    );
    let detail = header_detail(reg, t, header_id).await;
    assert_eq!(detail["tax"]["date"], TAX_DATE);
    assert_eq!(detail["tax"]["place_of_supply"]["value"], "29");
    assert_eq!(
        detail["tax"]["place_of_supply"]["reason"],
        "Shipped to the Bengaluru branch"
    );
    assert_eq!(detail["tax"]["place_of_supply"]["set_by"], "USER");

    // A bad value or a missing reason refuses the draft.
    for (value, reason, expected) in [
        ("ZZ", Some("why"), "place_of_supply_invalid"),
        ("29", None, "place_of_supply_reason_required"),
        ("29", Some("  "), "place_of_supply_reason_required"),
    ] {
        let mut bad = tdraft(
            t,
            DocumentKind::Invoice,
            c.same_state,
            vec![tline(service, None)],
        );
        bad.tax.place_of_supply = Some(pos(value, reason));
        assert_eq!(draft_refusal(reg, t, bad).await, expected);
    }

    // Header-only update: back to Maharashtra re-settles the line in place.
    let line_before = lines[0].clone();
    let mut update = header_update(header_id, version);
    update.tax.place_of_supply = Some(pos(
        "27",
        Some("Goods are collected from our Mumbai warehouse"),
    ));
    update_draft(reg, t, update).await;
    let lines = typed_lines(reg, t, header_id).await;
    assert_eq!(lines[0].line_id, line_before.line_id, "re-settled in place");
    assert_eq!(lines[0].tax_code.as_deref(), Some("GST18"));
    assert_eq!(source_of(&lines[0]), TaxSource::Determined);
    assert_eq!(lines[0].tax_amount, line_before.tax_amount);
    let version = header_version(reg, t, header_id).await;
    // "auto" removes the override: the GSTIN decides again.
    let mut update = header_update(header_id, version);
    update.tax.place_of_supply = Some(pos("auto", None));
    update_draft(reg, t, update).await;
    let detail = header_detail(reg, t, header_id).await;
    assert!(detail["tax"].get("place_of_supply").is_none());
    assert_eq!(detail["tax"]["date"], TAX_DATE, "other detail keys survive");
    let lines = typed_lines(reg, t, header_id).await;
    assert_eq!(
        record_text(&lines[0], &["place_of_supply", "source"]).as_deref(),
        Some("gstin")
    );

    // A line the person chose keeps its choice when the header changes; the
    // others are determined again.
    let (header_id, _) = draft(
        reg,
        t,
        tdraft(
            t,
            DocumentKind::Invoice,
            c.same_state,
            vec![
                tline(service, None),
                tline_with(service, Some("GST5"), false, Some("Lower-rate certificate")),
            ],
        ),
    )
    .await;
    let version = header_version(reg, t, header_id).await;
    let mut update = header_update(header_id, version);
    update.party_id = Some(c.other_state);
    update_draft(reg, t, update).await;
    let lines = typed_lines(reg, t, header_id).await;
    assert_eq!(lines[0].tax_code.as_deref(), Some("IGST18"));
    assert_eq!(source_of(&lines[0]), TaxSource::Determined);
    assert_eq!(source_of(&lines[1]), TaxSource::Override);
    assert_eq!(lines[1].tax_code.as_deref(), Some("GST5"));
    assert_eq!(
        lines[1].tax_reason.as_deref(),
        Some("Lower-rate certificate")
    );
    // The audit note of the update lists the kept override.
    let noted = count(
        reg,
        &t.schema,
        &format!(
            "SELECT count(*)::text AS v FROM command_audit_events \
             WHERE detail ? 'tax_determination:{header_id}' AND operation = 'commercial.document.update'"
        ),
    )
    .await;
    assert_eq!(noted, 1);

    // Tax date: an item at the old 12% rate is determined for a date inside
    // that rate's window, and unresolved outside it.
    let (header_id, _) = draft(
        reg,
        t,
        tdraft(
            t,
            DocumentKind::Invoice,
            c.same_state,
            vec![tline(Some(old_rate), None)],
        ),
    )
    .await;
    let lines = typed_lines(reg, t, header_id).await;
    assert_eq!(source_of(&lines[0]), TaxSource::Unresolved);
    assert_eq!(
        record_text(&lines[0], &["reason"]).as_deref(),
        Some("no_candidate")
    );
    for (on, expected) in [
        ("2025-08-14", Some("GST12")),
        ("2025-10-01", None),
        ("2025-09-21", Some("GST12")),
    ] {
        let version = header_version(reg, t, header_id).await;
        let mut update = header_update(header_id, version);
        update.tax.tax_date = Some(date(on));
        update_draft(reg, t, update).await;
        let lines = typed_lines(reg, t, header_id).await;
        assert_eq!(lines[0].tax_code.as_deref(), expected, "{on}");
        assert_eq!(
            source_of(&lines[0]),
            if expected.is_some() {
                TaxSource::Determined
            } else {
                TaxSource::Unresolved
            }
        );
        assert_eq!(record_text(&lines[0], &["tax_date"]).as_deref(), Some(on));
    }
    // Replacing the lines uses the saved header state.
    let version = header_version(reg, t, header_id).await;
    let mut update = header_update(header_id, version);
    update.lines = Some(vec![tline(Some(old_rate), None)]);
    update_draft(reg, t, update).await;
    let lines = typed_lines(reg, t, header_id).await;
    assert_eq!(lines[0].tax_code.as_deref(), Some("GST12"));

    // A header-only update that changes nothing about tax leaves the lines
    // as they are.
    let version = header_version(reg, t, header_id).await;
    let before = typed_lines(reg, t, header_id).await;
    let mut update = header_update(header_id, version);
    update.memo = Some("A note".into());
    update_draft(reg, t, update).await;
    let after = typed_lines(reg, t, header_id).await;
    assert_eq!(before[0].row_version, after[0].row_version);
}

// ---------------------------------------------------------------------------
// Corrections (requirements 2.9, 6.7, 1.8)
// ---------------------------------------------------------------------------

/// One component of an issued document's tax: line ordinal, code, component
/// name, `account@rate`, direction and amount.
type TaxShapeRow = (i32, String, String, String, String, Decimal);

/// What an issued document's tax looks like, per line and component.
async fn tax_shape(reg: &DbRegistry, t: &Tenant, header_id: Uuid) -> Vec<TaxShapeRow> {
    let lines = typed_lines(reg, t, header_id).await;
    let ordinals: std::collections::HashMap<Uuid, i32> =
        lines.iter().map(|l| (l.line_id, l.ordinal)).collect();
    typed_line_taxes(reg, t, header_id)
        .await
        .into_iter()
        .map(|tax| {
            (
                ordinals[&tax.line_id],
                tax.tax_code,
                tax.component_name,
                format!("{}@{}", tax.account_number, tax.rate),
                tax.direction.unwrap_or_default(),
                tax.tax_amount,
            )
        })
        .collect()
}

/// What a code's later re-materialization does: other accounts, an input
/// account, other rates, and a window that has ended.
const REMATERIALIZED_COMPONENTS: &str = "[\
    {\"name\":\"CGST\",\"rate\":\"10\",\"account_number\":\"1400\",\"input_account_number\":\"1400\"},\
    {\"name\":\"SGST\",\"rate\":\"10\",\"account_number\":\"1400\"}]";

/// Property 14: Corrections mirror the original.
/// Validates: Requirements 2.9, 4.5, 6.7.
///
/// For any issued invoice or bill, after its code was re-materialized (new
/// rates, accounts, an input account) and its window ended, a credit or debit
/// note by any route (lines mirrored by default, lines supplied with
/// `source_line_ref`, a drafted note whose lines are replaced by an update,
/// a cancel-and-replace) carries source `ORIGINAL`, is never re-determined,
/// issues, and posts every tax component to the account, at the rate and for
/// the amount of the original's own tax rows; the note's header keeps the
/// date it issues on as its tax date.
pub async fn p14_corrections_mirror_the_original(reg: &DbRegistry, t: &Tenant) {
    let codes: Vec<String> = ["HA18", "HA7", "HAINC"]
        .iter()
        .map(|c| c.to_string())
        .collect();
    let strategy = (any::<bool>(), 0usize..4, lines_strategy(codes.len()));
    check(100, strategy, |(bill, route, lines)| {
        let codes = codes.clone();
        async move {
            // Every case starts from the code as it was first materialized.
            exec(
                reg,
                &t.schema,
                "UPDATE tax_codes SET effective_to = NULL, components = \
                 '[{\"name\":\"CGST\",\"rate\":\"9\",\"account_number\":\"2300\"},\
                   {\"name\":\"SGST\",\"rate\":\"9\",\"account_number\":\"2300\"}]' \
                 WHERE code = 'HA18'",
            )
            .await;
            let kind = if bill {
                DocumentKind::Bill
            } else {
                DocumentKind::Invoice
            };
            let specs: Vec<DraftLineSpec> = lines.iter().map(|g| line_spec(t, &codes, g)).collect();
            let (original, version) = draft(reg, t, draft_spec(t, kind, "INR", specs)).await;
            issue(reg, t, original, version, None).await;
            let before = tax_shape(reg, t, original).await;
            let original_lines = typed_lines(reg, t, original).await;

            // The upgrade and the end of the window.
            exec(
                reg,
                &t.schema,
                &format!(
                    "UPDATE tax_codes SET effective_to = '2020-01-01', components = '{REMATERIALIZED_COMPONENTS}' \
                     WHERE code = 'HA18'"
                ),
            )
            .await;

            let note_date = "2026-06-20";
            let note_kind = if bill {
                DocumentKind::DebitNote
            } else {
                DocumentKind::CreditNote
            };
            let (note, replaced) = match route {
                0 => (correct_on(reg, t, original, note_date).await, None),
                1 => {
                    // Explicit lines naming the original's lines.
                    let explicit: Vec<DraftLineSpec> = original_lines
                        .iter()
                        .map(|l| DraftLineSpec {
                            tax: Default::default(),
                            catalog_item_id: l.catalog_item_id,
                            description: l.description.clone(),
                            quantity: l.quantity.to_string(),
                            unit_price: l.unit_price.to_string(),
                            uom_code: None,
                            discount_percent: None,
                            tax_code: l.tax_code.clone(),
                            tax_mode: l.tax_mode,
                            account_id: None,
                            dimension_set_id: None,
                            source_line_ref: Some(l.line_id.to_string()),
                        })
                        .collect();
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
                                accounting_date: date(note_date),
                                issue_date: None,
                                lines: Some(explicit),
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
                    (
                        out["correction_header_id"]
                            .as_str()
                            .unwrap()
                            .parse()
                            .unwrap(),
                        None,
                    )
                }
                2 => {
                    // A drafted note whose lines are replaced by an update.
                    let mut spec = draft_spec(
                        t,
                        note_kind,
                        "INR",
                        original_lines
                            .iter()
                            .map(|l| DraftLineSpec {
                                tax: Default::default(),
                                catalog_item_id: l.catalog_item_id,
                                description: l.description.clone(),
                                quantity: l.quantity.to_string(),
                                unit_price: l.unit_price.to_string(),
                                uom_code: None,
                                discount_percent: None,
                                tax_code: l.tax_code.clone(),
                                tax_mode: l.tax_mode,
                                account_id: None,
                                dimension_set_id: None,
                                source_line_ref: Some(l.line_id.to_string()),
                            })
                            .collect(),
                    );
                    spec.original_header_id = Some(original);
                    let (note, version) = draft(reg, t, spec).await;
                    let mut update = header_update(note, version);
                    update.lines = Some(
                        original_lines
                            .iter()
                            .map(|l| DraftLineSpec {
                                tax: Default::default(),
                                catalog_item_id: l.catalog_item_id,
                                description: l.description.clone(),
                                quantity: l.quantity.to_string(),
                                unit_price: l.unit_price.to_string(),
                                uom_code: None,
                                discount_percent: None,
                                tax_code: l.tax_code.clone(),
                                tax_mode: l.tax_mode,
                                account_id: None,
                                dimension_set_id: None,
                                source_line_ref: Some(l.line_id.to_string()),
                            })
                            .collect(),
                    );
                    update_draft(reg, t, update).await;
                    let version = header_version(reg, t, note).await;
                    issue_on(reg, t, note, version, None, note_date).await;
                    (note, None)
                }
                _ => {
                    let version = header_version(reg, t, original).await;
                    let out = committed(
                        service::cancel_replace(
                            reg,
                            &t.ctx,
                            &key("replace"),
                            CancelReplaceSpec {
                                original_document_id: original,
                                expected_original_version: version,
                                void_reason: "mirror".into(),
                                accounting_date: date(note_date),
                                book_id: Some(t.book_id),
                                lines: None,
                                memo: None,
                                due_date: None,
                                approval_id: None,
                            },
                        )
                        .await
                        .expect("cancel and replace"),
                        "cancel and replace",
                    );
                    let replacement: Uuid = scalar(
                        reg,
                        &t.schema,
                        &format!(
                            "SELECT corrected_by_header_id::text AS v FROM commercial_headers_v2 \
                             WHERE header_id = '{original}'"
                        ),
                    )
                    .await
                    .parse()
                    .map_err(|_| format!("no replacement in {out}"))?;
                    (replacement, Some(replacement))
                }
            };

            let note_lines = typed_lines(reg, t, note).await;
            for line in &note_lines {
                let taxed = line.tax_code.is_some();
                if line.tax_source != Some(TaxSource::Original) {
                    return Err(format!(
                        "route {route}: a line of {note} is {:?}, not ORIGINAL",
                        line.tax_source
                    ));
                }
                if taxed && line.determined_tax_code != line.tax_code {
                    return Err(format!(
                        "route {route}: the note's code is not the original's"
                    ));
                }
            }
            let after = tax_shape(reg, t, note).await;
            let expected: Vec<_> = before
                .iter()
                .map(|(ordinal, code, name, account_rate, _, amount)| {
                    (
                        *ordinal,
                        code.clone(),
                        name.clone(),
                        account_rate.clone(),
                        note_kind.side().tax_direction().to_string(),
                        *amount,
                    )
                })
                .collect();
            if after != expected {
                return Err(format!(
                    "route {route}: the note's tax {after:?} differs from the original's {expected:?}"
                ));
            }
            let note_tax_date = header_detail(reg, t, note).await["tax"]["date"]
                .as_str()
                .map(str::to_string);
            let carries_date = replaced.is_some() || matches!(route, 0 | 1);
            if carries_date && note_tax_date.as_deref() != Some(note_date) {
                return Err(format!(
                    "route {route}: the note's tax date is {note_tax_date:?}, not {note_date}"
                ));
            }
            Ok(())
        }
    });
}

// ---------------------------------------------------------------------------
// Non-determining tenants (Property 20)
// ---------------------------------------------------------------------------

/// The calculator over `specs` with the codes loaded as the pre-phase draft
/// path loaded them: the expected figures of a tenant with no determination.
async fn oracle(
    reg: &DbRegistry,
    t: &Tenant,
    specs: &[DraftLineSpec],
) -> core_lib::finance::commercial::documents::CalculatedDocument {
    use core_lib::finance::commercial::documents::{
        calculate, tax as doc_tax, CalcInput, CalcLineInput,
    };
    let conn = reg.dedicated_tenant_pool_connection().await.expect("conn");
    let tx = conn.begin().await.expect("begin");
    tx.execute_unprepared(&format!(
        "SET LOCAL search_path TO \"{}\", public",
        t.schema
    ))
    .await
    .expect("search_path");
    let mut inputs = Vec::new();
    for (i, spec) in specs.iter().enumerate() {
        let tax_code = match &spec.tax_code {
            Some(code) => doc_tax::load_tax_code(&tx, code).await.expect("code"),
            None => None,
        };
        inputs.push(CalcLineInput {
            line_key: i.to_string(),
            quantity: spec.quantity.parse().expect("quantity"),
            unit_price: spec.unit_price.parse().expect("price"),
            discount_percent: Decimal::ZERO,
            tax_code,
            tax_mode: spec.tax_mode,
        });
    }
    tx.rollback().await.ok();
    calculate(&CalcInput {
        lines: inputs,
        doc_discount: None,
    })
    .expect("oracle")
}

/// Property 20: Non-determining tenants are unchanged.
/// Validates: Requirements 1.2, 6.4, 6.6.
///
/// For a tenant with no registration, and for the same tenant once it only
/// holds registrations that choose no rate from the item (`in-gst 2026.1.0`,
/// which it has not upgraded, and each of the other bundled `2026.2.0` packs:
/// `eu-vat`, `uk-vat`, `gcc-vat`, `au-nz-gst` and `us-sales-tax`), and any
/// invoice or bill with or without explicit codes, every line is `NOT_DETERMINED` with the caller's own code
/// and the record `no_determining_registration`; its computed columns, the
/// issued tax rows and the header's tax equal what the calculator gives for
/// those codes; the draft header's detail stays empty; "no tax" and a code
/// that is not the one a rule would choose are accepted without a reason;
/// and a correction that keeps its original's code mirrors it (`ORIGINAL`)
/// while one that names another code is taken as written.
pub async fn p20_non_determining_tenants_are_unchanged(reg: &DbRegistry, t: &Tenant) {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let codes: Vec<String> = ["HA18", "HA7", "HAINC"]
        .iter()
        .map(|c| c.to_string())
        .collect();
    let party = make_party(reg, t, "Mumbai Traders", None, Some(HOME_GSTIN), &[]).await;
    let seen = AtomicUsize::new(0);
    let strategy = (any::<bool>(), any::<bool>(), lines_strategy(codes.len()));
    check(100, strategy, |(bill, no_tax, lines)| {
        let codes = codes.clone();
        let seen = &seen;
        async move {
            // From the middle of the run on, the tenant also holds
            // registrations that are not determining.
            if seen.fetch_add(1, Ordering::SeqCst) == 50 {
                enable_previous_india(reg, t).await;
                enable_other_packs(reg, t).await;
            }
            let kind = if bill {
                DocumentKind::Bill
            } else {
                DocumentKind::Invoice
            };
            let mut specs: Vec<DraftLineSpec> =
                lines.iter().map(|g| line_spec(t, &codes, g)).collect();
            if no_tax {
                // "No tax" instead of a code on the first line, no reason.
                specs[0].tax_code = None;
                specs[0].tax.choice = Some(TaxChoiceSpec::NoTax);
            }
            let mut spec = draft_spec(t, kind, "INR", specs.clone());
            spec.party_id = party;
            let expected = oracle(reg, t, &specs).await;
            let (header_id, version) = draft(reg, t, spec).await;

            let saved = typed_lines(reg, t, header_id).await;
            for ((line, spec), calc) in saved.iter().zip(&specs).zip(&expected.lines) {
                if line.tax_source != Some(TaxSource::NotDetermined) {
                    return Err(format!("{:?}, not NOT_DETERMINED", line.tax_source));
                }
                if line.tax_code != spec.tax_code {
                    return Err(format!(
                        "{:?} lost the caller's code {:?}",
                        line.tax_code, spec.tax_code
                    ));
                }
                if line.tax_determination
                    != Some(serde_json::json!({"reason": "no_determining_registration"}))
                {
                    return Err(format!("record {:?}", line.tax_determination));
                }
                if line.determined_tax_code.is_some() || line.tax_reason.is_some() {
                    return Err(
                        "a non-determining line carries a determined code or a reason".into(),
                    );
                }
                if line.tax_amount != calc.tax || line.gross_amount != calc.gross {
                    return Err(format!(
                        "line tax {} / gross {} differ from the calculator's {} / {}",
                        line.tax_amount, line.gross_amount, calc.tax, calc.gross
                    ));
                }
            }
            if header_detail(reg, t, header_id).await != serde_json::json!({}) {
                return Err("a draft with no tax intent stored header detail".into());
            }

            issue(reg, t, header_id, version, None).await;
            let tax_total = scalar(
                reg,
                &t.schema,
                &format!("SELECT tax_total::text AS v FROM commercial_headers_v2 WHERE header_id = '{header_id}'"),
            )
            .await;
            if tax_total.parse::<Decimal>() != Ok(expected.tax_total) {
                return Err(format!(
                    "tax_total {tax_total} differs from {}",
                    expected.tax_total
                ));
            }
            let rows_total = scalar(
                reg,
                &t.schema,
                &format!("SELECT COALESCE(SUM(tax_amount), 0)::text AS v FROM commercial_line_taxes WHERE header_id = '{header_id}'"),
            )
            .await;
            if rows_total.parse::<Decimal>() != Ok(expected.tax_total) {
                return Err(format!(
                    "tax rows {rows_total} differ from {}",
                    expected.tax_total
                ));
            }

            // A correction by the first line's own code mirrors it; one that
            // names another code is taken as written, with no reason.
            let original = &saved[0];
            let other = if original.tax_code.as_deref() == Some("HA7") {
                "HA18"
            } else {
                "HA7"
            };
            let mut keep = line_spec(t, &codes, &lines[0]);
            keep.source_line_ref = Some(original.line_id.to_string());
            keep.tax_code = original.tax_code.clone();
            let mut change = keep.clone();
            change.tax_code = Some(other.to_string());
            for (explicit, mirrored) in [(keep, true), (change, false)] {
                let note = {
                    let version = header_version(reg, t, header_id).await;
                    let out = committed(
                        service::correct_document(
                            reg,
                            &t.ctx,
                            &key("correct"),
                            CorrectSpec {
                                original_header_id: Some(header_id),
                                expected_original_version: Some(version),
                                series_id: None,
                                reason: None,
                                accounting_date: date(POST_DATE),
                                issue_date: None,
                                lines: Some(vec![explicit.clone()]),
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
                        .parse::<Uuid>()
                        .unwrap()
                };
                let note_line = &typed_lines(reg, t, note).await[0];
                let keeps_original = mirrored && original.tax_code.is_some()
                    || mirrored && original.tax_code.is_none();
                let expected_source = if keeps_original {
                    TaxSource::Original
                } else {
                    TaxSource::NotDetermined
                };
                if note_line.tax_source != Some(expected_source) {
                    return Err(format!(
                        "a correction line is {:?}, expected {expected_source:?}",
                        note_line.tax_source
                    ));
                }
                if note_line.tax_code != explicit.tax_code {
                    return Err("the correction's code is not the one it named".into());
                }
            }
            Ok(())
        }
    });
}

// ---------------------------------------------------------------------------
// Tenant isolation (Property 16)
// ---------------------------------------------------------------------------

/// Property 16: Tenant isolation.
/// Validates: Requirements 9.1, 1.2.
///
/// Two tenants hold the same cast (parties, items). Only `a` has a
/// determining registration. For any party, item and document kind the same
/// draft is determined in `a` and `NOT_DETERMINED` in `b`; a party and an item
/// of `a` give `b` no facts, and `a`'s tax is not in `b`'s tax report.
pub async fn p16_tenant_isolation(reg: &DbRegistry, a: &Tenant, b: &Tenant) {
    use core_lib::finance::commercial::documents::draft_tax::load_document_facts;
    enable_determining_india(reg, a).await;
    let ca = cast(reg, a).await;
    let cb = cast(reg, b).await;
    let parties_a = [
        ca.same_state,
        ca.other_state,
        ca.abroad,
        ca.zone,
        ca.unregistered,
        ca.overseas,
    ];
    let parties_b = [
        cb.same_state,
        cb.other_state,
        cb.abroad,
        cb.zone,
        cb.unregistered,
        cb.overseas,
    ];
    let items_a = [
        Some(ca.service_18),
        Some(ca.service_unknown),
        Some(ca.goods_5),
        None,
    ];
    let items_b = [
        Some(cb.service_18),
        Some(cb.service_unknown),
        Some(cb.goods_5),
        None,
    ];
    check(
        100,
        (0usize..6, 0usize..4, any::<bool>()),
        |(p, i, bill)| async move {
            let kind = if bill {
                DocumentKind::Bill
            } else {
                DocumentKind::Invoice
            };
            let (_, in_a) =
                draft_lines(reg, a, kind, parties_a[p], vec![tline(items_a[i], None)]).await;
            let (_, in_b) =
                draft_lines(reg, b, kind, parties_b[p], vec![tline(items_b[i], None)]).await;
            if in_a[0].tax_source == Some(TaxSource::NotDetermined) {
                return Err(format!(
                    "the determining tenant left a line undetermined ({p}, {i})"
                ));
            }
            if in_b[0].tax_source != Some(TaxSource::NotDetermined)
                || in_b[0].tax_code.is_some()
                || in_b[0].tax_determination
                    != Some(serde_json::json!({"reason": "no_determining_registration"}))
            {
                return Err(format!(
                    "the other tenant's line is {:?} {:?}",
                    in_b[0].tax_source, in_b[0].tax_code
                ));
            }
            Ok(())
        },
    );

    // The other tenant's facts are not visible, the tenant's own are.
    let facts_in = |t: &Tenant, party: Uuid, item: Uuid| {
        let schema = t.schema.clone();
        let entity = t.ctx.entity_id();
        async move {
            let conn = reg.dedicated_tenant_pool_connection().await.expect("conn");
            let tx = conn.begin().await.expect("begin");
            tx.execute_unprepared(&format!("SET LOCAL search_path TO \"{schema}\", public"))
                .await
                .expect("search_path");
            let facts = load_document_facts(&tx, &entity, Some(party), &[item])
                .await
                .expect("facts");
            tx.rollback().await.ok();
            facts
        }
    };
    let own = facts_in(a, ca.zone, ca.goods_5).await;
    assert_eq!(own.party.treatment.as_deref(), Some("sez"));
    assert!(own.party.gstin_state.is_some());
    assert_eq!(own.items[&ca.goods_5].category.as_deref(), Some("gst-5"));
    let foreign = facts_in(b, ca.zone, ca.goods_5).await;
    assert_eq!(foreign.party.treatment, None);
    assert_eq!(foreign.party.gstin_state, None);
    assert!(foreign.party.addresses.is_empty());
    assert!(foreign.items.is_empty());

    // Tax issued in `a` is in `a`'s report and not in `b`'s.
    activate_canonical_lane(reg, a).await;
    let (invoice, version) = draft(
        reg,
        a,
        tdraft(
            a,
            DocumentKind::Invoice,
            ca.same_state,
            vec![tline(Some(ca.service_18), None)],
        ),
    )
    .await;
    issue_on(reg, a, invoice, version, None, "2026-07-10").await;
    let report = |tctx: &TenantContext| {
        let tctx = tctx.clone();
        async move {
            core_lib::copilot::tools::invoke(
                reg,
                &tctx,
                "tax_report",
                serde_json::json!({"start": "2026-07-01", "end": "2026-07-31"}),
                None,
                None,
            )
            .await
            .expect("tax_report tool")
            .result
            .expect("report result")["rows"]
                .as_array()
                .cloned()
                .unwrap_or_default()
        }
    };
    let in_a = report(&a.tctx).await;
    assert!(in_a.iter().any(|r| r["tax_code"] == "GST18"), "{in_a:?}");
    assert!(report(&b.tctx).await.is_empty());
}

// ---------------------------------------------------------------------------
// Derived drafts (Property 21)
// ---------------------------------------------------------------------------

/// One generated quote line, by the choice it carries.
#[derive(Debug, Clone, Copy)]
enum QuoteLine {
    /// Automatic on an item in `gst-18`.
    Automatic,
    /// The code determination chooses, named.
    SameCode,
    /// Another code with a reason.
    Override,
    /// No tax with a reason.
    NoTax,
    /// A code on a line whose item has no category.
    ManualCode,
    /// No tax on a line whose item has no category.
    ManualNoTax,
    /// Left for a person.
    Unresolved,
}

fn quote_line_strategy() -> impl Strategy<Value = QuoteLine> {
    prop::sample::select(vec![
        QuoteLine::Automatic,
        QuoteLine::SameCode,
        QuoteLine::Override,
        QuoteLine::NoTax,
        QuoteLine::ManualCode,
        QuoteLine::ManualNoTax,
        QuoteLine::Unresolved,
    ])
}

fn quote_line_spec(c: &Cast, line: QuoteLine) -> DraftLineSpec {
    let (item, code, no_tax, reason) = match line {
        QuoteLine::Automatic => (c.service_18, None, false, None),
        QuoteLine::SameCode => (c.service_18, Some("GST18"), false, None),
        QuoteLine::Override => (
            c.service_18,
            Some("HA18"),
            false,
            Some("Agreed rate for this client"),
        ),
        QuoteLine::NoTax => (c.service_18, None, true, Some("Supplied under a bond")),
        QuoteLine::ManualCode => (c.service_unknown, Some("GST18"), false, None),
        QuoteLine::ManualNoTax => (c.service_unknown, None, true, None),
        QuoteLine::Unresolved => (c.service_unknown, None, false, None),
    };
    tline_with(Some(item), code, no_tax, reason)
}

/// A claim-style line: the code (or none) the source says, never determined.
fn attested_line(code: Option<&str>, label: &str) -> DraftLineSpec {
    let mut line = tline(None, code);
    line.tax.carry = Some(
        core_lib::finance::commercial::documents::determine::TaxCarry::Attested {
            label: label.to_string(),
        },
    );
    line
}

/// Property 21: Derived drafts keep working.
/// Validates: Requirements 1.1, 2.11.
///
/// Under a determining registration, for any quote (generated line choices
/// and reasons) `receivables.quote.convert` succeeds and the invoice's lines
/// carry the quote lines' choices (a manual choice with no reason of its
/// own gets the label naming the quote line); for any recurring template with
/// or without codes on its lines, drafting an occurrence succeeds with the
/// template's codes kept (`MANUAL`, labelled with the template and its
/// version) and the other lines left unresolved for a person; and a
/// source-attested bill (an expense claim's) is `MANUAL` with the claim's
/// code or none and its label, whatever the code's window.
pub async fn p21_derived_drafts_keep_working(reg: &DbRegistry, t: &Tenant) {
    use core_lib::finance::receivables::service as receivables;
    use core_lib::finance::receivables::types::ConvertQuoteSpec;

    enable_determining_india(reg, t).await;
    let c = cast(reg, t).await;
    let strategy = (
        prop::collection::vec(quote_line_strategy(), 1..=4),
        prop::collection::vec(
            prop::sample::select(vec![None, Some("GST18"), Some("HA18")]),
            1..=3,
        ),
        prop::collection::vec(
            prop::sample::select(vec![None, Some("HA18"), Some("GST12")]),
            1..=3,
        ),
    );
    check(
        100,
        strategy,
        |(quote_lines, template_codes, claim_codes)| {
            let c = &c;
            async move {
                // A quote, issued, then converted.
                let specs: Vec<DraftLineSpec> =
                    quote_lines.iter().map(|l| quote_line_spec(c, *l)).collect();
                let (quote, version) =
                    draft(reg, t, tdraft(t, DocumentKind::Quote, c.same_state, specs)).await;
                issue(reg, t, quote, version, None).await;
                let number = scalar(
                reg,
                &t.schema,
                &format!("SELECT document_number AS v FROM commercial_headers_v2 WHERE header_id = '{quote}'"),
            )
            .await;
                let quote_saved = typed_lines(reg, t, quote).await;
                let out = committed(
                    receivables::convert_quote(
                        reg,
                        &t.ctx,
                        &key("convert"),
                        ConvertQuoteSpec {
                            quote_header_id: quote,
                        },
                    )
                    .await
                    .map_err(|e| format!("convert refused: {e:?}"))?,
                    "convert",
                );
                let invoice: Uuid = out["invoice_header_id"].as_str().unwrap().parse().unwrap();
                let invoice_saved = typed_lines(reg, t, invoice).await;
                for (q, i) in quote_saved.iter().zip(&invoice_saved) {
                    let label = format!("Kept from quote {number} line {}", q.ordinal);
                    if q.tax_source != i.tax_source || q.tax_code != i.tax_code {
                        return Err(format!(
                            "quote line {} is {:?} {:?} but its invoice line {:?} {:?}",
                            q.ordinal, q.tax_source, q.tax_code, i.tax_source, i.tax_code
                        ));
                    }
                    let expected_reason = match q.tax_source {
                        Some(TaxSource::Override) => q.tax_reason.clone(),
                        Some(TaxSource::Manual) => q.tax_reason.clone().or(Some(label)),
                        _ => None,
                    };
                    if i.tax_reason != expected_reason {
                        return Err(format!(
                            "line {}: reason {:?}, expected {expected_reason:?}",
                            q.ordinal, i.tax_reason
                        ));
                    }
                }

                // A recurring template, one occurrence.
                let (code, occurrence_draft) =
                    recurring_occurrence(reg, t, c.same_state, &template_codes).await?;
                let drafted = typed_lines(reg, t, occurrence_draft).await;
                if drafted.len() != template_codes.len() {
                    return Err(format!(
                        "{} lines drafted for {} template lines",
                        drafted.len(),
                        template_codes.len()
                    ));
                }
                for (line, tax_code) in drafted.iter().zip(&template_codes) {
                    match tax_code {
                        Some(expected) => {
                            let label = format!("Kept from recurring template {code} version 1");
                            if line.tax_source != Some(TaxSource::Manual)
                                || line.tax_code.as_deref() != Some(*expected)
                                || line.tax_reason.as_deref() != Some(label.as_str())
                            {
                                return Err(format!(
                                    "a template line with {expected} is {:?} {:?} {:?}",
                                    line.tax_source, line.tax_code, line.tax_reason
                                ));
                            }
                        }
                        None => {
                            if line.tax_source != Some(TaxSource::Unresolved)
                                || line.tax_code.is_some()
                            {
                                return Err(format!(
                                    "a template line with no code is {:?} {:?}",
                                    line.tax_source, line.tax_code
                                ));
                            }
                        }
                    }
                }

                // A source-attested bill, as an expense claim drafts it.
                let label = format!("From expense claim EC-{code}");
                let claim = tdraft(
                    t,
                    DocumentKind::Bill,
                    c.other_state,
                    claim_codes
                        .iter()
                        .map(|code| attested_line(*code, &label))
                        .collect(),
                );
                let (claim_bill, _) = draft(reg, t, claim).await;
                for (line, expected) in typed_lines(reg, t, claim_bill)
                    .await
                    .iter()
                    .zip(&claim_codes)
                {
                    if line.tax_source != Some(TaxSource::Manual)
                        || line.tax_code.as_deref() != *expected
                        || line.tax_reason.as_deref() != Some(label.as_str())
                    {
                        return Err(format!(
                            "a claim line with {expected:?} is {:?} {:?} {:?}",
                            line.tax_source, line.tax_code, line.tax_reason
                        ));
                    }
                }
                Ok(())
            }
        },
    );
}

// ---------------------------------------------------------------------------
// Derived drafts and corrections, by registration state
// ---------------------------------------------------------------------------

/// A recurring template whose lines carry `codes` (`None` leaves the
/// `tax_code` key out), one occurrence generated from it: the template's code
/// and the occurrence's draft.
async fn recurring_occurrence(
    reg: &DbRegistry,
    t: &Tenant,
    party: Uuid,
    codes: &[Option<&str>],
) -> Result<(String, Uuid), String> {
    use core_lib::finance::projects::service as projects;
    use core_lib::finance::projects::types::{
        OccurrenceGenerateSpec, RecurringScanSpec, TemplateCreateSpec, TemplateVersionSpec,
    };

    let code = format!("RT{}", &Uuid::new_v4().simple().to_string()[..10]);
    let spec_lines: Vec<Json> = codes
        .iter()
        .map(|tax_code| {
            let mut line = serde_json::json!({
                "description": "Retainer",
                "quantity": "1",
                "unit_price": "100.0000",
            });
            if let Some(tax_code) = tax_code {
                line["tax_code"] = serde_json::json!(tax_code);
            }
            line
        })
        .collect();
    let spec = serde_json::json!({"kind": "FIXED", "amount": "100.0000", "lines": spec_lines});
    let created = committed(
        projects::create_template(
            reg,
            &t.ctx,
            &key("template"),
            TemplateCreateSpec {
                code: code.clone(),
                book_id: t.book_id,
                project_id: None,
                party_id: party,
                document_kind: "INVOICE".into(),
                generation_mode: "DRAFT".into(),
                currency: "INR".into(),
                frequency: "MONTHLY".into(),
                start_date: date("2026-01-01"),
                end_date: None,
                cycles_total: None,
                renewal: "NONE".into(),
                renewal_cycles: None,
                max_renewals: None,
                spec: spec.clone(),
            },
        )
        .await
        .map_err(|e| format!("template refused: {e:?}"))?,
        "template",
    );
    let template_id: Uuid = created["template"]["template_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    committed(
        projects::add_template_version(
            reg,
            &t.ctx,
            &key("template-version"),
            TemplateVersionSpec {
                template_id,
                effective_from: date("2026-01-01"),
                spec,
            },
        )
        .await
        .map_err(|e| format!("version refused: {e:?}"))?,
        "template version",
    );
    committed(
        projects::scan_recurring(
            reg,
            &t.ctx,
            &key("scan"),
            RecurringScanSpec {
                template_id: Some(template_id),
                as_of: date("2026-01-31"),
                enqueue: true,
            },
        )
        .await
        .map_err(|e| format!("scan refused: {e:?}"))?,
        "scan",
    );
    let generated = committed(
        projects::generate_occurrence_cmd(
            reg,
            &t.ctx,
            &key("generate"),
            OccurrenceGenerateSpec {
                template_id,
                occurrence_key: Some("2026-01-01".into()),
            },
        )
        .await
        .map_err(|e| format!("generate refused: {e:?}"))?,
        "generate",
    );
    let occurrence_draft: Uuid = generated["occurrence"]["draft_header_id"]
        .as_str()
        .ok_or("the occurrence drafted nothing")?
        .parse()
        .unwrap();
    Ok((code, occurrence_draft))
}

/// Convert an issued quote and return the invoice it drafted.
async fn convert_quote_to_invoice(
    reg: &DbRegistry,
    t: &Tenant,
    quote: Uuid,
) -> Result<Uuid, String> {
    use core_lib::finance::receivables::service as receivables;
    use core_lib::finance::receivables::types::ConvertQuoteSpec;
    let out = committed(
        receivables::convert_quote(
            reg,
            &t.ctx,
            &key("convert"),
            ConvertQuoteSpec {
                quote_header_id: quote,
            },
        )
        .await
        .map_err(|e| format!("convert refused: {e:?}"))?,
        "convert",
    );
    Ok(out["invoice_header_id"].as_str().unwrap().parse().unwrap())
}

async fn document_number(reg: &DbRegistry, t: &Tenant, header_id: Uuid) -> String {
    scalar(
        reg,
        &t.schema,
        &format!(
            "SELECT document_number AS v FROM commercial_headers_v2 WHERE header_id = '{header_id}'"
        ),
    )
    .await
}

/// Requirements 2.11.1 and 3.3 on `receivables.quote.convert`, under a
/// determining registration: a quote line that determination settled
/// (`DETERMINED`, here also across a slab that has since lapsed) is left
/// automatic, so the invoice is determined again on the facts of the day and
/// never saves a stale code as an override with a reason nobody wrote; an
/// override or "no tax" keeps the reason it was given; a legacy line keeps its
/// code, labelled with the quote line.
pub async fn quote_conversion_determines_again(reg: &DbRegistry, t: &Tenant) {
    enable_determining_india(reg, t).await;
    let c = cast(reg, t).await;
    let goods_12 = make_item(reg, t, "GOODS-12", CatalogItemKind::Good, Some("gst-12")).await;
    let buyer = make_party(reg, t, "Pune Buyer", None, Some(HOME_GSTIN), &[]).await;

    let (quote, version) = draft(
        reg,
        t,
        tdraft(
            t,
            DocumentKind::Quote,
            buyer,
            vec![
                tline(Some(c.service_18), None),
                tline_with(Some(c.service_18), Some("GST5"), false, Some("Agreed rate")),
                tline_with(Some(c.service_18), None, true, Some("Bonded supply")),
                tline(None, Some("HA18")),
            ],
        ),
    )
    .await;
    // The last line stands for one saved before determination existed.
    exec(
        reg,
        &t.schema,
        &format!(
            "UPDATE commercial_lines_v2 SET tax_source = NULL, determined_tax_code = NULL, \
             tax_reason = NULL, tax_determination = NULL \
             WHERE header_id = '{quote}' AND ordinal = 4"
        ),
    )
    .await;
    issue(reg, t, quote, version, None).await;
    let saved = typed_lines(reg, t, quote).await;
    assert_eq!(source_of(&saved[0]), TaxSource::Determined);
    assert_eq!(saved[0].tax_code.as_deref(), Some("GST18"));
    assert_eq!(saved[3].tax_source, None, "a legacy line");

    // A quote drafted in the slab era that ended on 21 September 2025.
    let mut old = tdraft(
        t,
        DocumentKind::Quote,
        buyer,
        vec![tline(Some(goods_12), None)],
    );
    old.tax.tax_date = Some(date("2025-08-14"));
    let (old_quote, old_version) = draft(reg, t, old).await;
    let old_line = typed_lines(reg, t, old_quote).await.remove(0);
    assert_eq!(source_of(&old_line), TaxSource::Determined);
    let lapsed = old_line.tax_code.clone().expect("a slab code");
    assert_eq!(
        scalar(
            reg,
            &t.schema,
            &format!("SELECT effective_to::text AS v FROM tax_codes WHERE code = '{lapsed}'")
        )
        .await,
        "2025-09-21",
        "the quote's code has lapsed"
    );
    issue(reg, t, old_quote, old_version, None).await;

    // The buyer's GSTIN moves to Karnataka before either quote converts.
    exec(
        reg,
        &t.schema,
        &format!(
            "UPDATE party_tax_identities SET identity_value = '{}' \
             WHERE party_id = '{buyer}' AND identity_type = 'GSTIN'",
            gstin_in("29")
        ),
    )
    .await;

    let number = document_number(reg, t, quote).await;
    let invoice = convert_quote_to_invoice(reg, t, quote)
        .await
        .expect("a quote converts");
    let lines = typed_lines(reg, t, invoice).await;
    assert_eq!(lines.len(), 4);
    assert_eq!(
        source_of(&lines[0]),
        TaxSource::Determined,
        "a determined line is determined again"
    );
    assert_eq!(
        lines[0].tax_code.as_deref(),
        Some("IGST18"),
        "the supply is now inter-state, not the quote's intra-state code"
    );
    assert_eq!(lines[0].tax_reason, None, "nobody wrote a reason");
    assert_eq!(source_of(&lines[1]), TaxSource::Override);
    assert_eq!(lines[1].tax_code.as_deref(), Some("GST5"));
    assert_eq!(lines[1].tax_reason.as_deref(), Some("Agreed rate"));
    assert_eq!(lines[1].determined_tax_code.as_deref(), Some("IGST18"));
    assert_eq!(source_of(&lines[2]), TaxSource::Override);
    assert_eq!(lines[2].tax_code, None);
    assert_eq!(lines[2].tax_reason.as_deref(), Some("Bonded supply"));
    assert_eq!(source_of(&lines[3]), TaxSource::Manual);
    assert_eq!(lines[3].tax_code.as_deref(), Some("HA18"));
    assert_eq!(
        lines[3].tax_reason,
        Some(format!("Kept from quote {number} line 4")),
        "a legacy line's code is kept under a label naming the quote line"
    );

    // The lapsed slab does not refuse the conversion: the line is simply
    // determined for today.
    let invoice = convert_quote_to_invoice(reg, t, old_quote)
        .await
        .expect("a quote with a lapsed code converts");
    let line = typed_lines(reg, t, invoice).await.remove(0);
    assert!(
        !matches!(
            source_of(&line),
            TaxSource::Override | TaxSource::Manual | TaxSource::Original
        ),
        "{:?} is a choice nobody made",
        line.tax_source
    );
    assert_ne!(line.tax_code.as_deref(), Some(lapsed.as_str()));
    assert_eq!(line.tax_reason, None);
}

/// Requirement 1.2 and Property 20 on the derived paths: a tenant with no
/// determining registration converts a quote with the quote's codes exactly as
/// before, drafts a recurring occurrence without reading the template's
/// `tax_code` (whatever a stored spec holds, even a code that does not exist),
/// and drafts a source-attested bill with the source's codes. Every line is
/// `NOT_DETERMINED`, with no reason and no refusal.
pub async fn derived_drafts_of_a_non_determining_tenant_are_unchanged(
    reg: &DbRegistry,
    t: &Tenant,
) {
    let not_determined = |line: &DocumentLine| {
        assert_eq!(line.tax_source, Some(TaxSource::NotDetermined));
        assert_eq!(line.tax_reason, None);
        assert_eq!(line.determined_tax_code, None);
        assert_eq!(
            line.tax_determination,
            Some(serde_json::json!({"reason": "no_determining_registration"}))
        );
    };

    // A quote with a code, no code, and "no tax".
    let (quote, version) = draft(
        reg,
        t,
        tdraft(
            t,
            DocumentKind::Quote,
            t.party_id,
            vec![
                tline(None, Some("HA18")),
                tline(None, None),
                tline_with(None, None, true, None),
            ],
        ),
    )
    .await;
    issue(reg, t, quote, version, None).await;
    let invoice = convert_quote_to_invoice(reg, t, quote)
        .await
        .expect("a quote converts");
    let lines = typed_lines(reg, t, invoice).await;
    assert_eq!(
        lines.iter().map(|l| l.tax_code.clone()).collect::<Vec<_>>(),
        [Some("HA18".to_string()), None, None]
    );
    lines.iter().for_each(not_determined);

    // A recurring template whose spec holds codes: they are not read, so the
    // occurrence drafts untaxed, as it did before the codes were looked at.
    let (_, occurrence) = recurring_occurrence(
        reg,
        t,
        t.party_id,
        &[Some("HA18"), Some("NOT-A-CODE"), None],
    )
    .await
    .expect("an occurrence drafts");
    let lines = typed_lines(reg, t, occurrence).await;
    assert_eq!(lines.len(), 3);
    for line in &lines {
        assert_eq!(line.tax_code, None);
        not_determined(line);
    }

    // A source-attested bill keeps the source's codes.
    let label = "From expense claim EC-1";
    let (bill, _) = draft(
        reg,
        t,
        tdraft(
            t,
            DocumentKind::Bill,
            t.party_id,
            vec![
                attested_line(Some("HA18"), label),
                attested_line(None, label),
            ],
        ),
    )
    .await;
    let lines = typed_lines(reg, t, bill).await;
    assert_eq!(lines[0].tax_code.as_deref(), Some("HA18"));
    assert_eq!(lines[1].tax_code, None);
    lines.iter().for_each(not_determined);
}

/// One line of a correction: the original's line named by `source_line_ref`,
/// with the original's own code unless the caller changes it.
pub fn mirror_line(original: &DocumentLine) -> DraftLineSpec {
    DraftLineSpec {
        tax: Default::default(),
        catalog_item_id: original.catalog_item_id,
        description: original.description.clone(),
        quantity: original.quantity.to_string(),
        unit_price: original.unit_price.to_string(),
        uom_code: None,
        discount_percent: None,
        tax_code: original.tax_code.clone(),
        tax_mode: original.tax_mode,
        account_id: None,
        dimension_set_id: None,
        source_line_ref: Some(original.line_id.to_string()),
    }
}

/// The correction command with explicit lines, as it ended.
async fn correct_with(
    reg: &DbRegistry,
    t: &Tenant,
    original: Uuid,
    on: &str,
    lines: Vec<DraftLineSpec>,
) -> Result<Execution, core_lib::finance::commercial::documents::DocumentError> {
    let version = header_version(reg, t, original).await;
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
            lines: Some(lines),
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
}

fn corrected_header(out: Execution) -> Uuid {
    committed(out, "correct")["correction_header_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap()
}

/// Property 14 (the branch under a determining registration; the proptest
/// above runs where none is registered).
/// Validates: Requirements 2.9, 3.3, 3.5, 4.5, 6.7.
///
/// An invoice and a bill issued before the registration determined (one line
/// with a code, one with none) are corrected after it does, and after the
/// code's window ended and its rates changed. A mirrored or explicitly
/// matching line is `ORIGINAL`, never re-determined, and posts the original's
/// own tax rows; an untaxed original line stands for "not taxable" and a code
/// or "no tax" chosen against either needs a reason, a code in force on the
/// note's date and is then an `OVERRIDE` that keeps the original's code.
pub async fn corrections_keep_the_original_under_determination(reg: &DbRegistry, t: &Tenant) {
    // Issued while no registration determines.
    let mut originals = Vec::new();
    for kind in [DocumentKind::Invoice, DocumentKind::Bill] {
        let specs = vec![tline(None, Some("HA18")), tline(None, None)];
        let (id, version) = draft(reg, t, draft_spec(t, kind, "INR", specs)).await;
        issue(reg, t, id, version, None).await;
        originals.push((kind, id));
    }
    enable_determining_india(reg, t).await;

    let note_date = "2026-06-20";
    for (kind, original) in originals {
        let note_kind = if kind == DocumentKind::Bill {
            DocumentKind::DebitNote
        } else {
            DocumentKind::CreditNote
        };
        let before = tax_shape(reg, t, original).await;
        let expected: Vec<_> = before
            .iter()
            .map(|(ordinal, code, name, account_rate, _, amount)| {
                (
                    *ordinal,
                    code.clone(),
                    name.clone(),
                    account_rate.clone(),
                    note_kind.side().tax_direction().to_string(),
                    *amount,
                )
            })
            .collect();
        let original_lines = typed_lines(reg, t, original).await;
        assert!(
            original_lines
                .iter()
                .all(|l| l.tax_source == Some(TaxSource::NotDetermined)),
            "the originals were issued before the registration determined"
        );
        let mirrored = |lines: &[DocumentLine]| {
            lines
                .iter()
                .all(|l| l.tax_source == Some(TaxSource::Original))
                && lines
                    .iter()
                    .zip(&original_lines)
                    .all(|(n, o)| n.tax_code == o.tax_code)
        };

        // By default every line is the original's, untaxed one included.
        let note = correct_on(reg, t, original, note_date).await;
        assert!(
            mirrored(&typed_lines(reg, t, note).await),
            "{kind:?}: a mirrored line is ORIGINAL"
        );
        assert_eq!(tax_shape(reg, t, note).await, expected);

        // The same lines written out are the same.
        let explicit: Vec<DraftLineSpec> = original_lines.iter().map(mirror_line).collect();
        let note = corrected_header(
            correct_with(reg, t, original, note_date, explicit)
                .await
                .expect("correct command"),
        );
        assert!(mirrored(&typed_lines(reg, t, note).await));
        assert_eq!(tax_shape(reg, t, note).await, expected);

        // A different code, or "no tax", against either line needs a reason.
        let changed = |ordinal: usize, code: Option<&str>, no_tax: bool, reason: Option<&str>| {
            let mut lines: Vec<DraftLineSpec> = original_lines.iter().map(mirror_line).collect();
            lines[ordinal].tax_code = code.map(str::to_string);
            lines[ordinal].tax.choice = no_tax.then_some(TaxChoiceSpec::NoTax);
            lines[ordinal].tax.reason = reason.map(str::to_string);
            lines
        };
        for (lines, expected_refusal) in [
            (
                changed(1, Some("HA7"), false, None),
                "tax_override_reason_required:2:not_taxable",
            ),
            (
                changed(0, Some("HA7"), false, None),
                "tax_override_reason_required:1:HA18",
            ),
            (
                changed(0, None, true, None),
                "tax_override_reason_required:1:HA18",
            ),
            (
                changed(0, Some("HA7"), false, Some("   ")),
                "tax_override_reason_required:1:HA18",
            ),
        ] {
            assert_eq!(
                refusal(correct_with(reg, t, original, note_date, lines).await),
                expected_refusal,
                "{kind:?}"
            );
        }

        // A code outside its window is refused for the note's date.
        exec(
            reg,
            &t.schema,
            "UPDATE tax_codes SET effective_to = '2020-01-01' WHERE code = 'HA7'",
        )
        .await;
        assert_eq!(
            refusal(
                correct_with(
                    reg,
                    t,
                    original,
                    note_date,
                    changed(0, Some("HA7"), false, Some("Certificate"))
                )
                .await
            ),
            format!("tax_code_not_in_force:1:HA7:{note_date}"),
            "{kind:?}"
        );
        exec(
            reg,
            &t.schema,
            "UPDATE tax_codes SET effective_to = NULL WHERE code = 'HA7'",
        )
        .await;

        // With a reason the line is an override that keeps the original's
        // code beside it; the other line stays the original's.
        let note = corrected_header(
            correct_with(
                reg,
                t,
                original,
                note_date,
                changed(0, Some("HA7"), false, Some("Customer holds a certificate")),
            )
            .await
            .expect("correct command"),
        );
        let lines = typed_lines(reg, t, note).await;
        assert_eq!(source_of(&lines[0]), TaxSource::Override);
        assert_eq!(lines[0].tax_code.as_deref(), Some("HA7"));
        assert_eq!(lines[0].determined_tax_code.as_deref(), Some("HA18"));
        assert_eq!(
            lines[0].tax_reason.as_deref(),
            Some("Customer holds a certificate")
        );
        assert_eq!(source_of(&lines[1]), TaxSource::Original);

        // Later the code's rates change and its window ends: a mirrored note
        // still posts the original's own tax rows.
        exec(
            reg,
            &t.schema,
            &format!(
                "UPDATE tax_codes SET effective_to = '2020-01-01', components = '{REMATERIALIZED_COMPONENTS}' \
                 WHERE code = 'HA18'"
            ),
        )
        .await;
        let note = correct_on(reg, t, original, note_date).await;
        assert!(mirrored(&typed_lines(reg, t, note).await));
        assert_eq!(tax_shape(reg, t, note).await, expected);
        exec(
            reg,
            &t.schema,
            "UPDATE tax_codes SET effective_to = NULL, components = \
             '[{\"name\":\"CGST\",\"rate\":\"9\",\"account_number\":\"2300\"},\
               {\"name\":\"SGST\",\"rate\":\"9\",\"account_number\":\"2300\"}]' \
             WHERE code = 'HA18'",
        )
        .await;
    }
}

/// The calculator's preview of a draft with what was settled for its tax.
pub async fn preview_of(
    reg: &DbRegistry,
    t: &Tenant,
    header_id: Uuid,
) -> (
    core_lib::finance::commercial::documents::CalculatedDocument,
    core_lib::finance::commercial::documents::draft_tax::TaxView,
) {
    let conn = reg.dedicated_tenant_pool_connection().await.expect("conn");
    let tx = conn.begin().await.expect("begin");
    tx.execute_unprepared(&format!(
        "SET LOCAL search_path TO \"{}\", public",
        t.schema
    ))
    .await
    .expect("search_path");
    let preview =
        core_lib::finance::commercial::documents::drafts::preview_with_tax(&tx, &t.ctx, &header_id)
            .await
            .expect("preview");
    tx.rollback().await.ok();
    preview
}

fn code_list(view: &Json, key: &str) -> Vec<String> {
    view[key]
        .as_array()
        .unwrap_or_else(|| panic!("{key} is a list in {view}"))
        .iter()
        .map(|c| c["code"].as_str().expect("a code").to_string())
        .collect()
}

/// Requirements 1.9 and 3.4: the draft preview reads back the header's tax
/// state (whether a registration determines, the tax date and where it came
/// from, a place-of-supply override with its reason and who set it) and, for
/// each calculated line under the line's own key, what was settled, the
/// candidates, the other codes a person may choose, and whether determining
/// again now would give another outcome.
pub async fn draft_preview_reads_back_what_was_settled(reg: &DbRegistry, t: &Tenant) {
    // No registration determines: nothing to choose from, nothing stale.
    let (plain, _) = draft(
        reg,
        t,
        draft_spec(
            t,
            DocumentKind::Invoice,
            "INR",
            vec![tline(None, Some("HA18"))],
        ),
    )
    .await;
    let (calc, view) = preview_of(reg, t, plain).await;
    assert_eq!(view.header["engaged"], false);
    assert_eq!(view.header["tax_date_source"], "today");
    assert!(view.header["place_of_supply_override"].is_null());
    let line = view
        .lines
        .get(&calc.lines[0].line_key)
        .expect("the line is keyed as the calculator keys it");
    assert_eq!(line["tax_source"], "NOT_DETERMINED");
    assert_eq!(code_list(line, "candidates"), Vec::<String>::new());
    assert_eq!(code_list(line, "other_codes"), Vec::<String>::new());
    assert_eq!(line["stale"], false);

    // A determining registration, a place-of-supply override and three lines:
    // determined, unresolved, and an override.
    enable_determining_india(reg, t).await;
    let c = cast(reg, t).await;
    let mut spec = tdraft(
        t,
        DocumentKind::Invoice,
        c.same_state,
        vec![
            tline(Some(c.service_18), None),
            tline(Some(c.service_unknown), None),
            tline_with(Some(c.service_18), Some("GST5"), false, Some("Agreed rate")),
        ],
    );
    spec.tax.place_of_supply = Some(pos("29", Some("Delivered to the Bengaluru site")));
    let (draft_id, _) = draft(reg, t, spec).await;
    let (calc, view) = preview_of(reg, t, draft_id).await;
    assert_eq!(view.header["engaged"], true);
    assert_eq!(view.header["tax_date"], TAX_DATE);
    assert_eq!(view.header["tax_date_source"], "draft");
    assert_eq!(
        view.header["place_of_supply_override"],
        serde_json::json!({
            "value": "29",
            "reason": "Delivered to the Bengaluru site",
            "set_by": "USER",
        })
    );
    assert_eq!(calc.lines.len(), 3);
    assert_eq!(
        view.lines.len(),
        3,
        "one entry per saved line, keyed as the calculator keys its lines"
    );
    let entry = |n: usize| {
        view.lines
            .get(&calc.lines[n].line_key)
            .unwrap_or_else(|| panic!("line {n} is keyed by its line key"))
            .clone()
    };

    let determined = entry(0);
    assert_eq!(determined["tax_source"], "DETERMINED");
    assert_eq!(determined["determined_tax_code"], "IGST18");
    assert_eq!(determined["outcome"], "determined");
    assert_eq!(determined["supply"], "inter_state");
    assert_eq!(code_list(&determined, "candidates"), ["IGST18"]);
    let others = code_list(&determined, "other_codes");
    assert!(others.contains(&"GST18".to_string()), "{others:?}");
    assert!(
        !others.contains(&"IGST18".to_string()),
        "the line's own candidate is not offered again: {others:?}"
    );
    for lapsed in ["GST12", "GST28", "IGST12", "IGST28"] {
        assert!(
            !others.contains(&lapsed.to_string()),
            "{lapsed} lapsed on 2025-09-21 and is not offered for {TAX_DATE}: {others:?}"
        );
    }
    for current in ["GST5", "GST40", "IGST40"] {
        assert!(
            others.contains(&current.to_string()),
            "{current} is in force on {TAX_DATE} and is offered: {others:?}"
        );
    }
    let mut sorted = others.clone();
    sorted.sort();
    assert_eq!(others, sorted, "other codes read in a stable order");
    assert_eq!(determined["stale"], false);

    let unresolved = entry(1);
    assert_eq!(unresolved["tax_source"], "UNRESOLVED");
    assert_eq!(unresolved["outcome"], "unresolved");
    let candidates = code_list(&unresolved, "candidates");
    assert!(!candidates.is_empty());
    assert!(
        code_list(&unresolved, "other_codes")
            .iter()
            .all(|code| !candidates.contains(code)),
        "candidates and other codes never overlap"
    );
    assert!(unresolved["unknown"]
        .as_array()
        .unwrap()
        .iter()
        .any(|f| f == "item_category"));
    assert_eq!(unresolved["stale"], false);

    let overridden = entry(2);
    assert_eq!(overridden["tax_source"], "OVERRIDE");
    assert_eq!(overridden["determined_tax_code"], "IGST18");
    assert_eq!(overridden["tax_reason"], "Agreed rate");
    assert_eq!(overridden["stale"], false);

    // The unresolved line's item gains a category: determining again now would
    // settle it, so only that line is stale.
    exec(
        reg,
        &t.schema,
        &format!(
            "UPDATE catalog_items SET tax_category = 'gst-18' WHERE catalog_item_id = '{}'",
            c.service_unknown
        ),
    )
    .await;
    let (calc, view) = preview_of(reg, t, draft_id).await;
    let stale: Vec<bool> = calc
        .lines
        .iter()
        .map(|l| view.lines[&l.line_key]["stale"].as_bool().expect("a flag"))
        .collect();
    assert_eq!(stale, [false, true, false]);

    // The other codes follow the tax date: inside the old window the retired
    // slabs are offered and the 40% slab, which starts on 2025-09-22, is not.
    let mut before_the_change = tdraft(
        t,
        DocumentKind::Invoice,
        c.same_state,
        vec![tline(Some(c.service_18), None)],
    );
    before_the_change.tax.tax_date = Some(date("2025-08-14"));
    let (old_id, _) = draft(reg, t, before_the_change).await;
    let (calc, view) = preview_of(reg, t, old_id).await;
    let others = code_list(&view.lines[&calc.lines[0].line_key], "other_codes");
    for offered in ["GST12", "GST28", "IGST12", "IGST28"] {
        assert!(
            others.contains(&offered.to_string()),
            "{offered} is in force on 2025-08-14 and is offered: {others:?}"
        );
    }
    for not_yet in ["GST40", "IGST40"] {
        assert!(
            !others.contains(&not_yet.to_string()),
            "{not_yet} starts on 2025-09-22 and is not offered for 2025-08-14: {others:?}"
        );
    }
}

// ---------------------------------------------------------------------------
// Issue enforcement (slice 5: requirements 4.1 to 4.7, 5.1, 5.4, 3.6)
// ---------------------------------------------------------------------------

/// What a command ended with, as a value: the result of a committed command,
/// or the reason it was refused with (the recorded receipt's, or the error's).
pub fn ended<E>(
    result: Result<Execution, E>,
    reason: impl Fn(&E) -> String,
) -> Result<Json, String> {
    let bare = |reason: String| {
        reason
            .strip_prefix("command:")
            .unwrap_or(&reason)
            .to_string()
    };
    match result {
        Ok(Execution::Committed { receipt, .. }) => {
            if receipt.state.as_str() == "SUCCEEDED" {
                Ok(receipt.result.clone().unwrap_or(Json::Null))
            } else {
                Err(bare(receipt.error_reason.clone().unwrap_or_default()))
            }
        }
        Ok(other) => Err(format!("unexpected {other:?}")),
        Err(e) => Err(bare(reason(&e))),
    }
}

/// Try to issue a draft on [`POST_DATE`], leaving the outcome to the caller.
pub async fn try_issue(
    reg: &DbRegistry,
    t: &Tenant,
    header_id: Uuid,
    version: i64,
) -> Result<Json, String> {
    ended(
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
                rate_version_id: None,
            },
        )
        .await,
        |e| e.reason().to_string(),
    )
}

/// Everything a refused issue must leave alone: the series counters, the
/// snapshots, the journal lines, the line-tax rows, the open items and the
/// issued headers.
async fn issue_fingerprint(reg: &DbRegistry, t: &Tenant) -> String {
    scalar(
        reg,
        &t.schema,
        "SELECT (SELECT COALESCE(SUM(next_number), 0) FROM commercial_series_counters)::text \
          || '/' || (SELECT count(*) FROM commercial_series_counters)::text \
          || '/' || (SELECT count(*) FROM commercial_document_snapshots)::text \
          || '/' || (SELECT count(*) FROM book_journal_lines)::text \
          || '/' || (SELECT count(*) FROM commercial_line_taxes)::text \
          || '/' || (SELECT count(*) FROM ar_open_items)::text \
          || '/' || (SELECT count(*) FROM ap_open_items)::text \
          || '/' || (SELECT count(*) FROM commercial_headers_v2 WHERE status <> 'DRAFT')::text \
          AS v",
    )
    .await
}

/// The outcome determination reached for a saved line, as a token: the
/// determined code, `not_taxable`, `unresolved`, or the source's name.
fn token_of(line: &DocumentLine) -> String {
    match source_of(line) {
        TaxSource::Determined => line.tax_code.clone().expect("a determined line has a code"),
        TaxSource::NotTaxable => "not_taxable".to_string(),
        TaxSource::Unresolved => "unresolved".to_string(),
        TaxSource::NotDetermined => "not_engaged".to_string(),
        other => format!("{other:?}"),
    }
}

fn unresolved_ordinals(lines: &[DocumentLine]) -> Vec<String> {
    lines
        .iter()
        .filter(|l| source_of(l) == TaxSource::Unresolved)
        .map(|l| l.ordinal.to_string())
        .collect()
}

/// What the issue of `saved` must be refused with, given `fresh`, the same
/// lines drafted again for the issue date against today's facts (requirements
/// 4.2 and 4.3): an unresolved line first, then the first line whose outcome
/// is not the one it was saved with. `None` when the issue goes through.
fn expected_refusal(saved: &[DocumentLine], fresh: &[DocumentLine]) -> Option<String> {
    let unresolved = unresolved_ordinals(saved);
    if !unresolved.is_empty() {
        return Some(format!("tax_unresolved:{}", unresolved.join(",")));
    }
    saved
        .iter()
        .zip(fresh)
        .find(|(before, after)| token_of(before) != token_of(after))
        .map(|(before, after)| {
            format!(
                "tax_determination_changed:{}:{}:{}:{POST_DATE}",
                before.ordinal,
                token_of(before),
                token_of(after)
            )
        })
}

/// The kinds of counterparty the issue cases give a party, and change a party
/// into.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shape {
    Home,
    Karnataka,
    Sez,
    Unregistered,
    Overseas,
    Abroad,
}

const SHAPES: [Shape; 6] = [
    Shape::Home,
    Shape::Karnataka,
    Shape::Sez,
    Shape::Unregistered,
    Shape::Overseas,
    Shape::Abroad,
];

impl Shape {
    /// Stored treatment, GSTIN and primary addresses of this kind of party.
    fn facts(self) -> (Option<&'static str>, Option<String>, Vec<Address>) {
        match self {
            Shape::Home => (None, Some(HOME_GSTIN.to_string()), vec![]),
            Shape::Karnataka => (None, None, vec![("BILLING", "IN", "Karnataka")]),
            Shape::Sez => (Some("SEZ"), Some(gstin_in("29")), vec![]),
            Shape::Unregistered => (
                Some("UNREGISTERED"),
                None,
                vec![("REGISTERED", "IN", "Karnataka")],
            ),
            Shape::Overseas => (
                Some("OVERSEAS"),
                None,
                vec![("REGISTERED", "DE", "Bavaria")],
            ),
            Shape::Abroad => (None, None, vec![("BILLING", "US", "California")]),
        }
    }
}

async fn party_of_shape(reg: &DbRegistry, t: &Tenant, name: &str, shape: Shape) -> Uuid {
    let (treatment, gstin, addresses) = shape.facts();
    make_party(reg, t, name, treatment, gstin.as_deref(), &addresses).await
}

/// Give a saved party the facts of another kind of counterparty.
async fn reshape_party(reg: &DbRegistry, t: &Tenant, party: Uuid, shape: Shape) {
    let (treatment, gstin, addresses) = shape.facts();
    let treatment_sql = treatment
        .map(|v| format!("'{v}'"))
        .unwrap_or_else(|| "NULL".into());
    let sql = format!(
        "DELETE FROM party_addresses WHERE party_id = '{party}'; \
         DELETE FROM party_tax_identities WHERE party_id = '{party}'; \
         UPDATE parties SET tax_treatment = {treatment_sql}, row_version = row_version + 1 \
         WHERE party_id = '{party}'; {}",
        party_facts_sql(&t.ctx.entity_id(), &party, gstin.as_deref(), &addresses)
    );
    exec(reg, &t.schema, &sql).await;
}

/// The item tax categories the issue cases draw from: the slabs, `nil-rated`,
/// and none at all (which leaves a line unresolved).
const CATEGORIES: [Option<&str>; 7] = [
    Some("gst-18"),
    Some("gst-12"),
    Some("gst-5"),
    Some("gst-28"),
    Some("gst-40"),
    Some("nil-rated"),
    None,
];

fn shape_strategy() -> impl Strategy<Value = Shape> {
    prop::sample::select(SHAPES.to_vec())
}

/// An index into [`CATEGORIES`], the last (no category) one rarely.
fn category_strategy() -> impl Strategy<Value = usize> {
    prop_oneof![6 => 0..6usize, 1 => Just(6usize)]
}

/// What changes between saving a draft and issuing it.
#[derive(Debug, Clone)]
enum Change {
    Nothing,
    /// The party becomes another kind of counterparty.
    Party(Shape),
    /// One line's item takes another tax category.
    Category(usize, usize),
}

#[derive(Debug, Clone)]
struct P12 {
    bill: bool,
    shape: Shape,
    /// The draft's tax date is before the 22 September 2025 rate change
    /// instead of the issue date.
    back: bool,
    cats: Vec<usize>,
    change: Change,
}

fn p12_strategy() -> impl Strategy<Value = P12> {
    (
        any::<bool>(),
        shape_strategy(),
        any::<bool>(),
        prop::collection::vec(category_strategy(), 1..=3),
        (0u8..3, shape_strategy(), 0usize..3, 0usize..7),
    )
        .prop_map(|(bill, shape, back, cats, (kind, other, line, category))| {
            let change = match kind {
                0 => Change::Nothing,
                1 => Change::Party(other),
                _ => Change::Category(line % cats.len(), category),
            };
            P12 {
                bill,
                shape,
                back,
                cats,
                change,
            }
        })
}

fn item_lines(items: &[Uuid]) -> Vec<DraftLineSpec> {
    items.iter().map(|id| tline(Some(*id), None)).collect()
}

/// One generated case of Property 12.
async fn p12_case(reg: &DbRegistry, t: &Tenant, serial: usize, g: &P12) -> Result<(), String> {
    let kind = if g.bill {
        DocumentKind::Bill
    } else {
        DocumentKind::Invoice
    };
    let party = party_of_shape(reg, t, &format!("P12 party {serial}"), g.shape).await;
    let mut items = Vec::new();
    for (i, category) in g.cats.iter().enumerate() {
        let item_kind = if i % 2 == 0 {
            CatalogItemKind::Service
        } else {
            CatalogItemKind::Good
        };
        items.push(
            make_item(
                reg,
                t,
                &format!("P12-{serial}-{i}"),
                item_kind,
                CATEGORIES[*category],
            )
            .await,
        );
    }
    let mut spec = tdraft(t, kind, party, item_lines(&items));
    spec.tax.tax_date = Some(date(if g.back { "2025-08-14" } else { POST_DATE }));
    let (header_id, version) = draft(reg, t, spec).await;
    let saved = typed_lines(reg, t, header_id).await;

    // The facts move after the draft was saved.
    match &g.change {
        Change::Nothing => {}
        Change::Party(shape) => reshape_party(reg, t, party, *shape).await,
        Change::Category(line, category) => {
            let value = CATEGORIES[*category]
                .map(|c| format!("'{c}'"))
                .unwrap_or_else(|| "NULL".into());
            exec(
                reg,
                &t.schema,
                &format!(
                    "UPDATE catalog_items SET tax_category = {value} \
                     WHERE catalog_item_id = '{}'",
                    items[*line]
                ),
            )
            .await;
        }
    }

    // The oracle: the same lines drafted again for the issue date, against
    // the facts as they are now.
    let mut again = tdraft(t, kind, party, item_lines(&items));
    again.tax.tax_date = Some(date(POST_DATE));
    let (fresh_id, _) = draft(reg, t, again).await;
    let fresh = typed_lines(reg, t, fresh_id).await;
    let expected = expected_refusal(&saved, &fresh);

    let before = issue_fingerprint(reg, t).await;
    let first = try_issue(reg, t, header_id, version).await;
    match (&expected, first) {
        (None, Ok(_)) => {}
        (Some(want), Err(got)) if *want == got => {
            if issue_fingerprint(reg, t).await != before {
                return Err(format!("{want}: a refused issue left a trace"));
            }
            if header_version(reg, t, header_id).await != version {
                return Err(format!("{want}: a refused issue moved the draft"));
            }
        }
        (want, got) => return Err(format!("expected {want:?}, the issue ended {got:?}")),
    }

    if let Some(refusal) = &expected {
        if !refusal.starts_with("tax_determination_changed") {
            return Ok(());
        }
        // "Review tax for <issue date>": stating the issue date as the tax date
        // determines the saved lines again with the facts and date the issue
        // uses, so the next issue is not refused for the same reason.
        let mut review = header_update(header_id, version);
        review.tax.tax_date = Some(date(POST_DATE));
        update_draft(reg, t, review).await;
        let reviewed = typed_lines(reg, t, header_id).await;
        for (line, want) in reviewed.iter().zip(&fresh) {
            if line.tax_code != want.tax_code || line.tax_source != want.tax_source {
                return Err(format!(
                    "line {} reviewed to {:?}/{:?}, drafting again gives {:?}/{:?}",
                    line.ordinal, line.tax_code, line.tax_source, want.tax_code, want.tax_source
                ));
            }
        }
        let version = header_version(reg, t, header_id).await;
        let unresolved = unresolved_ordinals(&fresh);
        let second = try_issue(reg, t, header_id, version).await;
        match (unresolved.is_empty(), second) {
            (true, Ok(_)) => {}
            (false, Err(got)) if got == format!("tax_unresolved:{}", unresolved.join(",")) => {
                return Ok(())
            }
            (_, got) => {
                return Err(format!(
                    "after the review the issue ended {got:?}, unresolved {unresolved:?}"
                ))
            }
        }
    }

    // Issued: every tax row carries the source its line was settled with, and
    // a line determined again froze the record of the issue date.
    let issued = typed_lines(reg, t, header_id).await;
    for row in typed_line_taxes(reg, t, header_id).await {
        let line = issued
            .iter()
            .find(|l| l.line_id == row.line_id)
            .ok_or("a tax row names no line")?;
        if row.tax_source != line.tax_source {
            return Err(format!(
                "line {}: row source {:?}, line source {:?}",
                line.ordinal, row.tax_source, line.tax_source
            ));
        }
        if matches!(line.tax_source, Some(TaxSource::Determined)) && row.supply.is_none() {
            return Err(format!(
                "line {}: a determined row has no supply",
                line.ordinal
            ));
        }
    }
    for line in &issued {
        if matches!(
            line.tax_source,
            Some(TaxSource::Determined | TaxSource::NotTaxable)
        ) && record_text(line, &["tax_date"]).as_deref() != Some(POST_DATE)
        {
            return Err(format!(
                "line {}: the frozen record is for {:?}, not the issue date",
                line.ordinal,
                record_text(line, &["tax_date"])
            ));
        }
    }
    Ok(())
}

/// Property 12: Issue re-check is fail-closed, leaves nothing, and converges.
/// Validates: Requirements 4.1, 4.2, 4.6, 1.8, 3.9.
///
/// For any invoice or bill drafted for some tax date against a counterparty of
/// some kind, any item categories, and any change between saving and issuing
/// (the party becomes another kind of counterparty, one item takes another
/// category, or nothing changes), the issue on [`POST_DATE`] is refused with
/// `tax_determination_changed` exactly when drafting the same lines again for
/// that date, against the facts as they are, gives another outcome (and with
/// `tax_unresolved` first when a line was saved unresolved). A refused issue
/// leaves the series counters, snapshots, journal lines, line-tax rows, open
/// items and issued headers as they were. After the draft's tax date is set to
/// the issue date, the saved lines equal the lines drafted again and the next
/// issue is not refused for that reason. Finally a registration that stops
/// determining after the draft was saved is a changed outcome too, and the
/// review settles the lines as not determined.
pub async fn p12_issue_recheck_is_fail_closed_leaves_nothing_and_converges(
    reg: &DbRegistry,
    t: &Tenant,
) {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let registration = enable_determining_india(reg, t).await;
    let serial = AtomicUsize::new(0);
    check(100, p12_strategy(), |g| {
        let serial = &serial;
        async move {
            let n = serial.fetch_add(1, Ordering::SeqCst);
            p12_case(reg, t, n, &g).await
        }
    });

    // The registration stops determining after the draft was saved.
    let party = party_of_shape(reg, t, "P12 home customer", Shape::Home).await;
    let item = make_item(
        reg,
        t,
        "P12-DISABLE",
        CatalogItemKind::Service,
        Some("gst-18"),
    )
    .await;
    let (header_id, version) = draft(
        reg,
        t,
        tdraft(
            t,
            DocumentKind::Invoice,
            party,
            vec![tline(Some(item), None)],
        ),
    )
    .await;
    assert_eq!(
        source_of(&typed_lines(reg, t, header_id).await[0]),
        TaxSource::Determined
    );
    committed(
        tax_cmd::disable(
            reg,
            &t.ctx,
            &key("disable"),
            core_lib::tax::commands::RegistrationRef {
                registration_id: registration,
            },
        )
        .await
        .expect("disable"),
        "disable",
    );
    let before = issue_fingerprint(reg, t).await;
    assert_eq!(
        try_issue(reg, t, header_id, version).await.unwrap_err(),
        format!("tax_determination_changed:1:GST18:not_engaged:{POST_DATE}")
    );
    assert_eq!(issue_fingerprint(reg, t).await, before);
    let mut review = header_update(header_id, version);
    review.tax.tax_date = Some(date(POST_DATE));
    update_draft(reg, t, review).await;
    let reviewed = typed_lines(reg, t, header_id).await;
    assert_eq!(source_of(&reviewed[0]), TaxSource::NotDetermined);
    assert_eq!(reviewed[0].tax_code, None);
    let version = header_version(reg, t, header_id).await;
    try_issue(reg, t, header_id, version)
        .await
        .expect("a line that is no longer determined issues as written");
}

/// How a person settles a line that was left unresolved.
#[derive(Debug, Clone)]
enum Fix {
    NoTax,
    Code(&'static str),
}

/// One generated line of Property 13.
#[derive(Debug, Clone)]
struct P13Line {
    quantity: u32,
    price: u32,
    /// An item with no tax category, so the line is saved unresolved.
    open: bool,
    fix: Fix,
}

fn p13_strategy() -> impl Strategy<Value = (bool, Vec<P13Line>)> {
    let fix = prop_oneof![
        Just(Fix::NoTax),
        Just(Fix::Code("GST5")),
        Just(Fix::Code("GST18")),
        Just(Fix::Code("HA18")),
    ];
    let line =
        (1u32..20, 1u32..5_000, any::<bool>(), fix).prop_map(|(quantity, price, open, fix)| {
            P13Line {
                quantity,
                price,
                open,
                fix,
            }
        });
    (any::<bool>(), prop::collection::vec(line, 1..=3)).prop_map(|(bill, mut lines)| {
        // At least one line is left open.
        if !lines.iter().any(|l| l.open) {
            lines[0].open = true;
        }
        (bill, lines)
    })
}

/// The draft lines of a Property 13 case: `settled` writes each open line's
/// fix, otherwise every line is left to determination.
fn p13_specs(t: &Tenant, lines: &[P13Line], settled: bool) -> Vec<DraftLineSpec> {
    lines
        .iter()
        .map(|l| {
            let item = if l.open { t.item_b } else { t.item_a };
            let mut spec = tline(Some(item), None);
            spec.quantity = format!("{}.00000000", l.quantity);
            spec.unit_price = format!("{}.00000000", l.price);
            if settled && l.open {
                match l.fix {
                    Fix::NoTax => spec.tax.choice = Some(TaxChoiceSpec::NoTax),
                    Fix::Code(code) => spec.tax_code = Some(code.to_string()),
                }
            }
            spec
        })
        .collect()
}

/// Property 13: Unresolved never posts or registers.
/// Validates: Requirements 4.3, 4.7, 3.4.
///
/// For any invoice or bill with at least one line that determination left
/// unresolved (an item with no tax category), the issue is refused naming the
/// unresolved lines, and so is `payables.bill.register` for a bill, which
/// leaves no bill behind and nothing posted. After each unresolved line is
/// given "no tax" or an allowed code (a candidate or a hand-authored code), the
/// bill registers and the same draft issues, the lines a person settled are
/// `MANUAL`, the ones determination settled stay `DETERMINED`, and the tax
/// posted equals what the calculator gives for the chosen codes.
pub async fn p13_unresolved_never_posts_or_registers(reg: &DbRegistry, t: &Tenant) {
    use std::sync::atomic::{AtomicUsize, Ordering};
    enable_determining_india(reg, t).await;
    let party = party_of_shape(reg, t, "P13 vendor and customer", Shape::Home).await;
    let serial = AtomicUsize::new(0);
    check(100, p13_strategy(), |(bill, lines)| {
        let serial = &serial;
        async move {
            let n = serial.fetch_add(1, Ordering::SeqCst);
            let kind = if bill {
                DocumentKind::Bill
            } else {
                DocumentKind::Invoice
            };
            let (header_id, version) =
                draft(reg, t, tdraft(t, kind, party, p13_specs(t, &lines, false))).await;
            let saved = typed_lines(reg, t, header_id).await;
            let open: Vec<String> = lines
                .iter()
                .enumerate()
                .filter(|(_, l)| l.open)
                .map(|(i, _)| (i + 1).to_string())
                .collect();
            if unresolved_ordinals(&saved) != open {
                return Err(format!(
                    "unresolved lines {:?}, expected {open:?}",
                    unresolved_ordinals(&saved)
                ));
            }
            let refusal = format!("tax_unresolved:{}", open.join(","));

            let before = issue_fingerprint(reg, t).await;
            let bills_before =
                count(reg, &t.schema, "SELECT count(*)::text AS v FROM ap_bills").await;
            match try_issue(reg, t, header_id, version).await {
                Err(got) if got == refusal => {}
                other => return Err(format!("the issue ended {other:?}, expected {refusal}")),
            }
            if bill {
                let registered = register_bill(reg, t, header_id, &format!("P13-{n}")).await;
                match &registered {
                    Err(got) if got.ends_with(&refusal) => {}
                    other => return Err(format!("register ended {other:?}, expected {refusal}")),
                }
            }
            if issue_fingerprint(reg, t).await != before
                || count(reg, &t.schema, "SELECT count(*)::text AS v FROM ap_bills").await
                    != bills_before
            {
                return Err("a refused issue or registration left a trace".to_string());
            }

            // Settle the open lines: the same draft registers and issues.
            let settled = p13_specs(t, &lines, true);
            let mut update = header_update(header_id, version);
            update.lines = Some(settled.clone());
            update_draft(reg, t, update).await;
            let version = header_version(reg, t, header_id).await;
            if bill {
                // A second draft of the same bill registers once it is settled,
                // and its declared total includes the settled tax.
                let (second, second_version) =
                    draft(reg, t, tdraft(t, kind, party, p13_specs(t, &lines, false))).await;
                let mut fix = header_update(second, second_version);
                fix.lines = Some(settled.clone());
                update_draft(reg, t, fix).await;
                match register_bill(reg, t, second, &format!("P13-{n}")).await {
                    Ok(out) if out["created"] == true => {}
                    other => return Err(format!("register ended {other:?}")),
                }
                let gross = scalar(
                    reg,
                    &t.schema,
                    &format!("SELECT COALESCE(SUM(gross_amount), 0)::text AS v FROM commercial_lines_v2 WHERE header_id = '{second}'"),
                )
                .await;
                let declared = scalar(
                    reg,
                    &t.schema,
                    &format!("SELECT declared_total::text AS v FROM ap_bills WHERE header_id = '{second}'"),
                )
                .await;
                if gross.parse::<Decimal>() != declared.parse::<Decimal>() {
                    return Err(format!("declared total {declared}, lines gross {gross}"));
                }
            }
            try_issue(reg, t, header_id, version)
                .await
                .map_err(|e| format!("the settled draft was refused: {e}"))?;

            let issued = typed_lines(reg, t, header_id).await;
            for (line, g) in issued.iter().zip(&lines) {
                let want = if g.open {
                    TaxSource::Manual
                } else {
                    TaxSource::Determined
                };
                if line.tax_source != Some(want) {
                    return Err(format!(
                        "line {} is {:?}, expected {want:?}",
                        line.ordinal, line.tax_source
                    ));
                }
            }
            // The calculator over the codes the lines ended with.
            let mut codes = settled;
            for (spec, line) in codes.iter_mut().zip(&issued) {
                spec.tax_code = line.tax_code.clone();
                spec.tax.choice = None;
            }
            let expected = oracle(reg, t, &codes).await;
            let rows = scalar(
                reg,
                &t.schema,
                &format!("SELECT COALESCE(SUM(tax_amount), 0)::text AS v FROM commercial_line_taxes WHERE header_id = '{header_id}'"),
            )
            .await;
            let header = scalar(
                reg,
                &t.schema,
                &format!("SELECT tax_total::text AS v FROM commercial_headers_v2 WHERE header_id = '{header_id}'"),
            )
            .await;
            if rows.parse::<Decimal>() != Ok(expected.tax_total)
                || header.parse::<Decimal>() != Ok(expected.tax_total)
            {
                return Err(format!(
                    "tax rows {rows} and header {header} differ from the calculator's {}",
                    expected.tax_total
                ));
            }
            Ok(())
        }
    });
}

/// `payables.bill.register` for a draft bill, as it ended: the registered
/// bill's result, or the reason it was refused with.
pub async fn register_bill(
    reg: &DbRegistry,
    t: &Tenant,
    header_id: Uuid,
    vendor_reference: &str,
) -> Result<Json, String> {
    use core_lib::finance::payables::service as payables;
    use core_lib::finance::payables::types::RegisterSpec as BillRegisterSpec;
    ended(
        payables::register_bill(
            reg,
            &t.ctx,
            &key("register"),
            BillRegisterSpec {
                header_id,
                vendor_reference: vendor_reference.to_string(),
                vendor_invoice_date: date(POST_DATE),
                evidence_id: None,
                beneficiary_id: None,
                allow_ref_collision: false,
            },
        )
        .await,
        |e| e.reason().to_string(),
    )
}

/// Prepare a customer's statement of account for a period and return how it
/// is headed: the name of the seller's tax number, and the number.
pub async fn statement_tax_id(
    reg: &DbRegistry,
    t: &Tenant,
    party_id: Uuid,
    (from, to): (&str, &str),
) -> (Option<String>, Option<String>) {
    use core_lib::finance::documents_out::statement::{self, PrepareSpec};
    use core_lib::finance::documents_out::view::StatementView;
    let spec = PrepareSpec {
        party_id,
        from: date(from),
        to: date(to),
    };
    let made = ended(
        statement::prepare(reg, &t.ctx, &key("statement"), spec).await,
        |e| e.reason().to_string(),
    )
    .expect("a statement");
    let stored = scalar(
        reg,
        &t.schema,
        &format!(
            "SELECT payload::text AS v FROM customer_statements WHERE statement_id = '{}'",
            made["statement_id"].as_str().expect("statement id")
        ),
    )
    .await;
    let view = StatementView::build(&serde_json::from_str(&stored).expect("payload"));
    let seller = view.expect("a view").seller;
    (seller.tax_id_label, seller.tax_id)
}

/// The tax lines of a document's journal, in posting order.
pub async fn journal_tax_lines(
    reg: &DbRegistry,
    t: &Tenant,
    header_id: Uuid,
) -> Vec<JournalLineRow> {
    let journal = header_journal(reg, t, header_id, "journal_id").await;
    journal_lines(reg, t, &journal)
        .await
        .into_iter()
        .filter(|l| l.tax.is_some())
        .collect()
}

/// The snapshot an issued document froze, as JSON.
pub async fn issued_snapshot(reg: &DbRegistry, t: &Tenant, header_id: Uuid) -> Json {
    let payload = scalar(
        reg,
        &t.schema,
        &format!(
            "SELECT payload AS v FROM commercial_document_snapshots WHERE header_id = '{header_id}'"
        ),
    )
    .await;
    serde_json::from_str(&payload).expect("snapshot payload")
}

/// The audit note a command recorded under `key`, from the audit row of
/// `operation`.
pub async fn audit_note_of(
    reg: &DbRegistry,
    t: &Tenant,
    operation: &str,
    key: &str,
) -> Option<Json> {
    column(
        reg,
        &t.schema,
        &format!(
            "SELECT (detail->'{key}')::text AS v FROM command_audit_events \
             WHERE operation = '{operation}' AND detail ? '{key}'"
        ),
    )
    .await
    .into_iter()
    .next()
    .flatten()
    .map(|note| serde_json::from_str(&note).expect("audit note"))
}

/// Requirements 4.1, 4.4, 4.5, 3.6, 5.1, 5.3 and 5.4 on the issue path: the
/// tax rows and journal tax lines carry the supply, place of supply and source
/// determination recorded, the snapshot freezes each line's source, determined
/// code, reason, place of supply, tax date and determination record under
/// `commercial-taxdet/1`, the issue's audit note lists the overridden and the
/// hand-chosen lines under the document's own key, a chosen code that is no
/// longer active or in force on the issue date refuses the issue and leaves
/// nothing behind, and a correction line that mirrors an original whose tax
/// rows cannot be read is refused.
pub async fn issue_stamps_freezes_and_checks_choices(reg: &DbRegistry, t: &Tenant) {
    let registration = enable_determining_india(reg, t).await;
    let c = cast(reg, t).await;
    let reason = "Customer holds a lower-rate certificate";
    let lines = vec![
        tline(Some(c.service_18), None),
        tline_with(Some(c.service_18), Some("GST5"), false, Some(reason)),
        tline(Some(c.service_unknown), Some("HA18")),
    ];
    let (header_id, version) = draft(
        reg,
        t,
        tdraft(t, DocumentKind::Invoice, c.same_state, lines),
    )
    .await;
    issue(reg, t, header_id, version, None).await;

    // The audit note lists the override and the manual choice, not the line
    // determination settled.
    let note = audit_note_of(
        reg,
        t,
        "commercial.document.issue",
        &format!("tax_issue:{header_id}"),
    )
    .await
    .expect("the issue recorded a tax note");
    let entries = note.as_array().expect("entries");
    assert_eq!(entries.len(), 2, "{note}");
    assert_eq!(
        (
            entries[0]["ordinal"].as_i64(),
            entries[0]["source"].as_str()
        ),
        (Some(2), Some("OVERRIDE"))
    );
    assert_eq!(entries[0]["determined"], "GST18");
    assert_eq!(entries[0]["chosen"], "GST5");
    assert_eq!(entries[0]["reason"], reason);
    assert_eq!(entries[0]["principal_kind"], "USER");
    assert_eq!(
        (
            entries[1]["ordinal"].as_i64(),
            entries[1]["source"].as_str()
        ),
        (Some(3), Some("MANUAL"))
    );
    assert_eq!(entries[1]["determined"], "unresolved");
    assert_eq!(entries[1]["chosen"], "HA18");

    // The rows and the journal carry what determination recorded.
    let issued = typed_lines(reg, t, header_id).await;
    let rows = typed_line_taxes(reg, t, header_id).await;
    let line_of = |row: &LineTax| {
        issued
            .iter()
            .find(|l| l.line_id == row.line_id)
            .expect("a line")
            .ordinal
    };
    for row in &rows {
        assert_eq!(
            row.supply.as_deref(),
            Some("intra_state"),
            "line {}",
            line_of(row)
        );
        assert_eq!(row.place_of_supply.as_deref(), Some("27"));
        assert_eq!(row.direction.as_deref(), Some("OUTPUT"));
    }
    let sources: Vec<(i32, Option<TaxSource>)> =
        rows.iter().map(|r| (line_of(r), r.tax_source)).collect();
    assert!(sources.contains(&(1, Some(TaxSource::Determined))));
    assert!(sources.contains(&(2, Some(TaxSource::Override))));
    assert!(sources.contains(&(3, Some(TaxSource::Manual))));
    let journal = journal_tax_lines(reg, t, header_id).await;
    assert_eq!(journal.len(), rows.len());
    for line in &journal {
        let tax = line.tax.as_ref().expect("tax meta");
        assert_eq!(tax["supply"], "intra_state");
        assert_eq!(tax["place_of_supply"], "27");
        assert_eq!(tax["reverses"], false);
        assert!(tax["tax_source"].is_string());
    }
    let determined = journal
        .iter()
        .find(|l| l.tax.as_ref().expect("tax")["tax_source"] == "DETERMINED")
        .expect("a determined tax line");
    assert_eq!(
        determined.tax.as_ref().expect("tax")["registration_id"],
        registration
    );

    // The snapshot froze every line's determination.
    let snapshot = issued_snapshot(reg, t, header_id).await;
    assert_eq!(snapshot["determination_version"], "commercial-taxdet/1");
    let frozen = snapshot["lines"].as_array().expect("lines");
    assert_eq!(frozen[0]["tax_source"], "DETERMINED");
    assert_eq!(frozen[0]["tax_code"], "GST18");
    assert_eq!(frozen[0]["determined_tax_code"], "GST18");
    assert_eq!(frozen[0]["place_of_supply"], "27");
    assert_eq!(frozen[0]["supply"], "intra_state");
    assert_eq!(frozen[0]["jurisdiction"], "IN");
    assert_eq!(frozen[0]["registration_id"], registration);
    assert_eq!(
        frozen[0]["tax_date"], POST_DATE,
        "determined again for the issue date"
    );
    assert_eq!(frozen[0]["tax_determination"]["outcome"], "determined");
    assert_eq!(frozen[1]["tax_source"], "OVERRIDE");
    assert_eq!(frozen[1]["tax_reason"], reason);
    assert_eq!(frozen[1]["determined_tax_code"], "GST18");
    assert_eq!(frozen[2]["tax_source"], "MANUAL");
    assert_eq!(frozen[2]["tax_determination"]["outcome"], "unresolved");

    // A quote is not checked: an unresolved line does not stop it issuing, and
    // its invoice determines the line again when it converts.
    let (quote, quote_version) = draft(
        reg,
        t,
        tdraft(
            t,
            DocumentKind::Quote,
            c.same_state,
            vec![tline(Some(c.service_unknown), None)],
        ),
    )
    .await;
    assert_eq!(
        source_of(&typed_lines(reg, t, quote).await[0]),
        TaxSource::Unresolved
    );
    issue(reg, t, quote, quote_version, None).await;

    // 4.4: a hand-chosen code that went inactive, or out of force, refuses the
    // issue and leaves nothing behind; restored, the same draft issues.
    let (header_id, version) = draft(
        reg,
        t,
        tdraft(
            t,
            DocumentKind::Invoice,
            c.same_state,
            vec![
                tline(Some(c.service_18), None),
                tline(Some(c.service_unknown), Some("HA18")),
            ],
        ),
    )
    .await;
    let before = issue_fingerprint(reg, t).await;
    exec(
        reg,
        &t.schema,
        "UPDATE tax_codes SET is_active = false WHERE code = 'HA18'",
    )
    .await;
    assert_eq!(
        try_issue(reg, t, header_id, version).await.unwrap_err(),
        "tax_code_inactive:2:HA18"
    );
    exec(
        reg,
        &t.schema,
        "UPDATE tax_codes SET is_active = true, effective_to = '2020-01-01' WHERE code = 'HA18'",
    )
    .await;
    assert_eq!(
        try_issue(reg, t, header_id, version).await.unwrap_err(),
        format!("tax_code_not_in_force:2:HA18:{POST_DATE}")
    );
    assert_eq!(issue_fingerprint(reg, t).await, before);
    exec(
        reg,
        &t.schema,
        "UPDATE tax_codes SET effective_to = NULL WHERE code = 'HA18'",
    )
    .await;
    try_issue(reg, t, header_id, version)
        .await
        .expect("the restored code issues");

    // 4.5: a correction line that keeps its original's code but whose original
    // tax rows are not those of that code is refused naming the line.
    let original = header_id;
    let original_lines = typed_lines(reg, t, original).await;
    let (note, note_version) = draft(reg, t, {
        let mut spec = draft_spec(
            t,
            DocumentKind::CreditNote,
            "INR",
            original_lines.iter().map(mirror_line).collect(),
        );
        spec.party_id = c.same_state;
        spec.original_header_id = Some(original);
        spec
    })
    .await;
    let note_lines = typed_lines(reg, t, note).await;
    assert!(note_lines
        .iter()
        .all(|l| l.tax_source == Some(TaxSource::Original)));
    exec(
        reg,
        &t.schema,
        &format!(
            "UPDATE commercial_lines_v2 SET tax_code = 'HA7' WHERE line_id = '{}'",
            note_lines[1].line_id
        ),
    )
    .await;
    let before = issue_fingerprint(reg, t).await;
    assert_eq!(
        try_issue(reg, t, note, note_version).await.unwrap_err(),
        "tax_original_unreadable:2:HA7"
    );
    assert_eq!(issue_fingerprint(reg, t).await, before);
    exec(
        reg,
        &t.schema,
        &format!(
            "UPDATE commercial_lines_v2 SET tax_code = 'HA18' WHERE line_id = '{}'",
            note_lines[1].line_id
        ),
    )
    .await;
    try_issue(reg, t, note, note_version)
        .await
        .expect("a mirrored note issues whatever the window of its code");
}

/// Requirements 4.1 to 4.7, 5.1 to 5.4, 6.4 and 6.5 end to end against the
/// bundled `in-gst 2026.4.0`, the acceptance scenario of the slices: a
/// Maharashtra registration pinned to `2026.1.0` is upgraded after a bill was
/// posted under it; sales to a Maharashtra and a Karnataka customer settle to
/// CGST + SGST and IGST with no code chosen, stamped with the registration,
/// pack version, supply and place of supply on rows and journal lines; a USD
/// export is zero-rated and its book amounts are in INR; a bill from a
/// Karnataka supplier posts IGST to the new input account 1430 and one from a
/// Maharashtra supplier posts CGST and SGST to 1410 and 1420; the debit note on
/// the bill posted before the upgrade reverses on the payable accounts that bill
/// used; a credit note mirrors its invoice; a void nets its invoice; and the tax
/// report per registration equals the line-tax book sums to the paisa.
pub async fn acceptance_against_the_bundled_pack(reg: &DbRegistry, t: &Tenant) {
    activate_canonical_lane(reg, t).await;
    let registration = enable_previous_india(reg, t).await;
    let mut entries: Vec<P4Entry> = Vec::new();
    let day = 14u32; // POST_DATE

    // A bill posted while the registration is pinned to 2026.1.0.
    let old_bill = {
        let mut spec = draft_spec(
            t,
            DocumentKind::Bill,
            "INR",
            vec![tline(None, Some("GST18"))],
        );
        spec.party_id = t.party_id;
        let (id, version) = draft(reg, t, spec).await;
        issue(reg, t, id, version, None).await;
        id
    };
    let old_shape = tax_shape(reg, t, old_bill).await;
    assert_eq!(old_shape.len(), 2);
    assert!(
        old_shape.iter().all(|s| s.3.starts_with("21")),
        "the pinned pack posts input tax on payable accounts: {old_shape:?}"
    );
    entries.extend(p4_entries(reg, t, old_bill, 1, day, true, None).await);

    // The upgrade moves the registration to the bundled determining version
    // and creates the three input accounts.
    committed(
        tax_cmd::upgrade(
            reg,
            &t.ctx,
            &key("upgrade"),
            core_lib::tax::commands::RegistrationRef {
                registration_id: registration.clone(),
            },
        )
        .await
        .expect("upgrade"),
        "upgrade",
    );
    assert_eq!(
        count(
            reg,
            &t.schema,
            "SELECT count(*)::text AS v FROM chart_of_accounts \
             WHERE account_number IN ('1410', '1420', '1430')"
        )
        .await,
        3
    );

    let c = cast(reg, t).await;
    let mumbai = c.same_state;
    let bengaluru = c.other_state;
    let sale = |party: Uuid| {
        tdraft(
            t,
            DocumentKind::Invoice,
            party,
            vec![tline(Some(c.service_18), None)],
        )
    };
    let purchase = |party: Uuid| {
        tdraft(
            t,
            DocumentKind::Bill,
            party,
            vec![tline(Some(c.service_18), None)],
        )
    };

    // Sales: no tax code chosen anywhere.
    let mut issued: Vec<(&str, Uuid, DocumentKind)> = Vec::new();
    for (label, party, code, supply, place) in [
        ("Maharashtra", mumbai, "GST18", "intra_state", "27"),
        ("Karnataka", bengaluru, "IGST18", "inter_state", "29"),
    ] {
        let (id, version) = draft(reg, t, sale(party)).await;
        let saved = typed_lines(reg, t, id).await;
        assert_eq!(source_of(&saved[0]), TaxSource::Determined, "{label}");
        assert_eq!(saved[0].tax_code.as_deref(), Some(code), "{label}");
        issue(reg, t, id, version, None).await;
        let rows = typed_line_taxes(reg, t, id).await;
        assert_eq!(
            rows.len(),
            if code == "GST18" { 2 } else { 1 },
            "{label}: CGST and SGST, or IGST"
        );
        for row in &rows {
            assert_eq!(row.tax_code, code, "{label}");
            assert_eq!(row.tax_source, Some(TaxSource::Determined));
            assert_eq!(row.supply.as_deref(), Some(supply));
            assert_eq!(row.place_of_supply.as_deref(), Some(place));
            assert_eq!(row.direction.as_deref(), Some("OUTPUT"));
            assert_eq!(row.jurisdiction.as_deref(), Some("IN"));
            assert_eq!(
                row.registration_id.map(|r| r.to_string()),
                Some(registration.clone())
            );
            assert_eq!(row.pack_version.as_deref(), Some("2026.4.0"));
            assert_eq!(row.hsn_sac.as_deref(), Some("998314"));
            assert_eq!(row.tax_category.as_deref(), Some("gst-18"));
            assert_eq!(
                row.tax_amount,
                Decimal::new(900_000, 4)
                    * if code == "GST18" {
                        Decimal::ONE
                    } else {
                        Decimal::TWO
                    }
            );
        }
        for line in journal_tax_lines(reg, t, id).await {
            let tax = line.tax.expect("tax meta");
            assert_eq!(tax["registration_id"], registration, "{label}");
            assert_eq!(tax["tax_source"], "DETERMINED");
            assert_eq!(tax["supply"], supply);
            assert_eq!(tax["place_of_supply"], place);
            assert_eq!(tax["pack_version"], "2026.4.0");
            assert_eq!(tax["reverses"], false);
        }
        entries.extend(p4_entries(reg, t, id, 1, day, true, None).await);
        issued.push((label, id, DocumentKind::Invoice));
    }

    // A USD export: zero-rated under the export code, book amounts in INR.
    let rate = committed(
        fx_service::publish_manual_rate(
            reg,
            &t.ctx,
            &key("rate"),
            ManualRateSpec {
                version_label: "acceptance-usd".into(),
                base_currency: "USD".into(),
                quote_currency: "INR".into(),
                rate: Decimal::new(835_000, 4),
                effective_date: date("2026-06-01"),
                note: "acceptance".into(),
            },
        )
        .await
        .expect("manual rate"),
        "manual rate",
    );
    let rate_version: Uuid = rate["rate_version_id"].as_str().unwrap().parse().unwrap();
    let mut export = sale(c.abroad);
    export.currency = "USD".into();
    let (export_id, version) = draft(reg, t, export).await;
    assert_eq!(
        typed_lines(reg, t, export_id).await[0].tax_code.as_deref(),
        Some("EXP0")
    );
    issue(reg, t, export_id, version, Some(rate_version)).await;
    for row in typed_line_taxes(reg, t, export_id).await {
        assert_eq!(row.tax_code, "EXP0");
        assert_eq!(row.supply.as_deref(), Some("export"));
        assert_eq!(row.book_currency.as_deref(), Some("INR"));
        assert_eq!(row.book_tax_amount, Some(Decimal::ZERO));
    }
    entries.extend(
        p4_entries(
            reg,
            t,
            export_id,
            1,
            day,
            true,
            Some(Decimal::new(835_000, 4)),
        )
        .await,
    );

    // Bills: IGST from a Karnataka supplier posts to 1430, CGST and SGST from
    // a Maharashtra supplier to 1410 and 1420.
    for (label, party, accounts) in [
        ("Karnataka supplier", bengaluru, vec!["1430"]),
        ("Maharashtra supplier", mumbai, vec!["1410", "1420"]),
    ] {
        let (id, version) = draft(reg, t, purchase(party)).await;
        issue(reg, t, id, version, None).await;
        let rows = typed_line_taxes(reg, t, id).await;
        let posted: Vec<String> = rows.iter().map(|r| r.account_number.clone()).collect();
        assert_eq!(posted, accounts, "{label}");
        for row in &rows {
            assert_eq!(row.direction.as_deref(), Some("INPUT"));
            assert_eq!(row.tax_source, Some(TaxSource::Determined));
            // A purchase is taxed at the home state, not the supplier's.
            assert_eq!(row.place_of_supply.as_deref(), Some("27"), "{label}");
        }
        let journal_lines = journal_tax_lines(reg, t, id).await;
        for line in &journal_lines {
            assert_eq!(
                line.tax.as_ref().expect("tax meta")["place_of_supply"],
                "27",
                "{label}"
            );
        }
        let journal: Vec<String> = journal_lines.into_iter().map(|l| l.account).collect();
        assert_eq!(
            journal, accounts,
            "{label}: the journal posts where the rows say"
        );
        entries.extend(p4_entries(reg, t, id, 1, day, true, None).await);
        issued.push((label, id, DocumentKind::Bill));
    }

    // The debit note on the bill posted before the upgrade reverses on the
    // payable accounts that bill used.
    let debit = correct_on(reg, t, old_bill, POST_DATE).await;
    assert!(typed_lines(reg, t, debit)
        .await
        .iter()
        .all(|l| l.tax_source == Some(TaxSource::Original)));
    assert_eq!(
        tax_shape(reg, t, debit)
            .await
            .iter()
            .map(|s| s.3.clone())
            .collect::<Vec<_>>(),
        old_shape.iter().map(|s| s.3.clone()).collect::<Vec<_>>()
    );
    let reversed: Vec<String> = journal_tax_lines(reg, t, debit)
        .await
        .into_iter()
        .map(|l| l.account)
        .collect();
    assert_eq!(
        reversed,
        old_shape
            .iter()
            .map(|s| s.3.split('@').next().unwrap().to_string())
            .collect::<Vec<_>>()
    );
    entries.extend(p4_entries(reg, t, debit, -1, day, true, None).await);

    // A credit note mirrors its invoice; a void nets another one.
    let (_, maharashtra, _) = issued[0];
    let credit = correct_on(reg, t, maharashtra, POST_DATE).await;
    assert_eq!(
        tax_shape(reg, t, credit)
            .await
            .iter()
            .map(|s| (s.2.clone(), s.3.clone()))
            .collect::<Vec<_>>(),
        tax_shape(reg, t, maharashtra)
            .await
            .iter()
            .map(|s| (s.2.clone(), s.3.clone()))
            .collect::<Vec<_>>()
    );
    entries.extend(p4_entries(reg, t, credit, -1, day, true, None).await);
    let (_, karnataka, _) = issued[1];
    void(reg, t, karnataka).await;
    entries.extend(p4_entries(reg, t, karnataka, -1, day, true, None).await);

    // The report per registration equals the line-tax book sums to the paisa.
    let reader = P4Reader::open(reg, t).await;
    for registration_filter in [None, Some(registration.as_str())] {
        let report = p4_compare(&reader, &entries, (0, 60), registration_filter, None)
            .await
            .expect("the report equals the line-tax book sums");
        let collected: Decimal = report.values().map(|r| r.collected).sum();
        let paid: Decimal = report.values().map(|r| r.paid).sum();
        // Output: Maharashtra 180 and Karnataka 180 less the credit note 180
        // and the void 180; the export is zero. Input: three bills of 180 less
        // the debit note 180.
        assert_eq!(collected, Decimal::ZERO, "{registration_filter:?}");
        assert_eq!(paid, Decimal::new(3_600_000, 4), "{registration_filter:?}");
    }
}

/// Everything a posted document keeps, as one digest: its journal lines, its
/// tax rows and its frozen snapshot, row by row.
pub async fn posted_digest(reg: &DbRegistry, t: &Tenant, header_id: Uuid) -> String {
    let journal = header_journal(reg, t, header_id, "journal_id").await;
    scalar(
        reg,
        &t.schema,
        &format!(
            "SELECT md5(\
               COALESCE((SELECT string_agg(l::text, '|' ORDER BY l::text) \
                           FROM book_journal_lines l WHERE l.journal_id = '{journal}'), '') \
               || COALESCE((SELECT string_agg(x::text, '|' ORDER BY x::text) \
                           FROM commercial_line_taxes x WHERE x.header_id = '{header_id}'), '') \
               || COALESCE((SELECT payload::text FROM commercial_document_snapshots \
                           WHERE header_id = '{header_id}'), '')) AS v"
        ),
    )
    .await
}

/// Requirements 6.4 and 6.5: the bundled `in-gst 2026.4.0` changes nothing
/// until a person upgrades, and the upgrade turns determination on without
/// touching history.
///
/// A registration pinned to `2026.1.0` keeps behaving as before once the
/// bundle is in the registry: the registration is shown with an upgrade
/// available, an item in `gst-18` with no code chosen is `NOT_DETERMINED` and
/// issues untaxed, a bill with an explicit code posts input tax to the payable
/// accounts. The upgrade creates the input accounts 1410, 1420 and 1430 and
/// says so; the posted bill's journal lines, tax rows and snapshot are
/// byte-identical afterwards, a draft saved before the upgrade still issues as
/// saved, and new drafts are determined (an item with no category is
/// unresolved and refused at issue).
pub async fn an_upgrade_turns_determination_on_and_leaves_history(reg: &DbRegistry, t: &Tenant) {
    activate_canonical_lane(reg, t).await;
    let registration = enable_previous_india(reg, t).await;
    let c = cast(reg, t).await;

    // The bundle reaches the registry on the next tax read; the registration
    // stays where it was and only offers the upgrade.
    let listed = core_lib::tax::registrations::list_registrations(reg, &t.tctx, false)
        .await
        .expect("list registrations");
    let mine = listed
        .iter()
        .find(|r| r.id == registration)
        .expect("the registration is listed");
    assert_eq!(mine.pack_version, "2026.1.0");
    assert!(mine.update_available, "the bundled 2026.4.0 is on offer");

    // Not determining: no code chosen is no tax, and nothing is refused.
    let (unchosen, unchosen_version) = draft(
        reg,
        t,
        tdraft(
            t,
            DocumentKind::Invoice,
            c.same_state,
            vec![tline(Some(c.service_18), None)],
        ),
    )
    .await;
    let saved = typed_lines(reg, t, unchosen).await;
    assert_eq!(source_of(&saved[0]), TaxSource::NotDetermined);
    assert_eq!(saved[0].tax_code, None);
    assert_eq!(saved[0].tax_amount, Decimal::ZERO);
    let (sold, sold_version) = draft(
        reg,
        t,
        tdraft(
            t,
            DocumentKind::Invoice,
            c.same_state,
            vec![tline(Some(c.service_18), None)],
        ),
    )
    .await;
    issue(reg, t, sold, sold_version, None).await;
    assert!(typed_line_taxes(reg, t, sold).await.is_empty());

    // An explicit code on a bill posts input tax to the payable accounts.
    let (bill, bill_version) = draft(
        reg,
        t,
        tdraft(
            t,
            DocumentKind::Bill,
            c.same_state,
            vec![tline(Some(c.service_18), Some("GST18"))],
        ),
    )
    .await;
    issue(reg, t, bill, bill_version, None).await;
    let posted = tax_shape(reg, t, bill).await;
    assert_eq!(posted.len(), 2);
    assert!(
        posted.iter().all(|s| s.3.starts_with("21")),
        "the pinned pack posts input tax on payable accounts: {posted:?}"
    );
    let digest = posted_digest(reg, t, bill).await;
    let no_input_chart_rows = "SELECT count(*)::text AS v FROM chart_of_accounts \
                             WHERE account_number IN ('1410', '1420', '1430')";
    assert_eq!(count(reg, &t.schema, no_input_chart_rows).await, 0);

    // The upgrade creates the three input accounts and the three accounts
    // for tax owed on reverse charge, and names them.
    let upgraded = committed(
        tax_cmd::upgrade(
            reg,
            &t.ctx,
            &key("upgrade"),
            core_lib::tax::commands::RegistrationRef {
                registration_id: registration.clone(),
            },
        )
        .await
        .expect("upgrade"),
        "upgrade",
    );
    assert_eq!(upgraded["registration"]["action"], "upgraded");
    assert_eq!(
        upgraded["registration"]["registration"]["pack_version"],
        "2026.4.0"
    );
    assert_eq!(
        upgraded["registration"]["registration"]["upgraded_from_version"],
        "2026.1.0"
    );
    assert_eq!(
        upgraded["registration"]["registration"]["update_available"],
        false
    );
    let mut created: Vec<String> = upgraded["registration"]["accounts_created"]
        .as_array()
        .expect("accounts_created")
        .iter()
        .map(|a| a.as_str().expect("account").to_string())
        .collect();
    created.sort();
    assert_eq!(
        created,
        ["1410", "1420", "1430", "2115", "2125", "2135"],
        "the input accounts and the reverse-charge payables"
    );
    assert_eq!(count(reg, &t.schema, no_input_chart_rows).await, 3);

    // History is untouched, and a draft saved before the upgrade issues as
    // it was saved.
    assert_eq!(posted_digest(reg, t, bill).await, digest);
    assert_eq!(tax_shape(reg, t, bill).await, posted);
    issue(reg, t, unchosen, unchosen_version, None).await;
    assert!(typed_line_taxes(reg, t, unchosen).await.is_empty());

    // From now on drafts are determined from the item and the place of supply.
    let (fresh, fresh_version) = draft(
        reg,
        t,
        tdraft(
            t,
            DocumentKind::Invoice,
            c.same_state,
            vec![tline(Some(c.service_18), None)],
        ),
    )
    .await;
    let determined = typed_lines(reg, t, fresh).await;
    assert_eq!(source_of(&determined[0]), TaxSource::Determined);
    assert_eq!(determined[0].tax_code.as_deref(), Some("GST18"));
    issue(reg, t, fresh, fresh_version, None).await;
    assert_eq!(typed_line_taxes(reg, t, fresh).await.len(), 2);

    let (open, open_version) = draft(
        reg,
        t,
        tdraft(
            t,
            DocumentKind::Invoice,
            c.same_state,
            vec![tline(Some(c.service_unknown), None)],
        ),
    )
    .await;
    assert_eq!(
        source_of(&typed_lines(reg, t, open).await[0]),
        TaxSource::Unresolved
    );
    assert_eq!(
        try_issue(reg, t, open, open_version).await.unwrap_err(),
        "tax_unresolved:1"
    );
}

/// Turning a disabled registration back on keeps it on the pack version it
/// held (requirement 6.4): the move to 2026.4.0 stays a person's decision made
/// through the Update dialog, so neither the enable command nor the tax
/// profile's ensure path switches determination on or creates the input
/// accounts, and the registration still offers the update afterwards.
pub async fn re_enabling_a_registration_keeps_its_pinned_version(reg: &DbRegistry, t: &Tenant) {
    activate_canonical_lane(reg, t).await;
    let registration = enable_previous_india(reg, t).await;
    let c = cast(reg, t).await;
    // The bundle reaches the registry on the next tax read.
    core_lib::tax::registrations::list_registrations(reg, &t.tctx, false)
        .await
        .expect("list registrations");

    let no_input_chart_rows = "SELECT count(*)::text AS v FROM chart_of_accounts \
                             WHERE account_number IN ('1410', '1420', '1430')";
    let turn_off = |label: &'static str| {
        let registration = registration.clone();
        async move {
            committed(
                tax_cmd::disable(
                    reg,
                    &t.ctx,
                    &key(label),
                    core_lib::tax::commands::RegistrationRef {
                        registration_id: registration,
                    },
                )
                .await
                .expect("disable"),
                label,
            );
        }
    };
    let request = EnableRequest {
        pack_id: "in-gst".into(),
        jurisdiction: "IN".into(),
        registration_number: HOME_GSTIN.into(),
        account_map: Default::default(),
    };

    // The enable command.
    turn_off("reenable-off-1").await;
    let enabled = committed(
        tax_cmd::enable(reg, &t.ctx, &key("reenable-on-1"), request.clone())
            .await
            .expect("re-enable"),
        "re-enable",
    );
    assert_eq!(enabled["registration"]["action"], "reactivated");
    assert_eq!(
        enabled["registration"]["registration"]["pack_version"],
        "2026.1.0"
    );
    assert_eq!(
        enabled["registration"]["registration"]["update_available"],
        true
    );
    assert_eq!(count(reg, &t.schema, no_input_chart_rows).await, 0);

    // The tax profile's ensure path.
    turn_off("reenable-off-2").await;
    let conn = reg.dedicated_tenant_pool_connection().await.expect("conn");
    let tx = conn.begin().await.expect("begin");
    tx.execute_unprepared(&format!(
        "SET LOCAL search_path TO \"{}\", public",
        t.schema
    ))
    .await
    .expect("search_path");
    let ensured = core_lib::tax::registrations::enable_tx(
        &tx,
        &t.tctx.tenant_id,
        Some(t.ctx.entity_id()),
        &request,
        core_lib::tax::registrations::EnableMode::Ensure,
    )
    .await
    .expect("ensure");
    tx.commit().await.expect("commit");
    assert_eq!(ensured.action, "reactivated");
    assert_eq!(ensured.registration.pack_version, "2026.1.0");
    assert!(ensured.accounts_created.is_empty());
    assert_eq!(count(reg, &t.schema, no_input_chart_rows).await, 0);

    // Still not determining: a draft with no tax code settles as before.
    let (draft_id, _) = draft(
        reg,
        t,
        tdraft(
            t,
            DocumentKind::Invoice,
            c.same_state,
            vec![tline(Some(c.service_18), None)],
        ),
    )
    .await;
    assert_eq!(
        source_of(&typed_lines(reg, t, draft_id).await[0]),
        TaxSource::NotDetermined
    );

    // A role the older pack does not declare is refused rather than dropped.
    turn_off("reenable-off-3").await;
    let mut asks_for_input_account = request.clone();
    asks_for_input_account
        .account_map
        .insert("CGST_INPUT".into(), "1410".into());
    assert!(
        tax_cmd::enable(reg, &t.ctx, &key("reenable-on-3"), asks_for_input_account)
            .await
            .is_err(),
        "2026.1.0 declares no input-tax role"
    );
}

// ---------------------------------------------------------------------------
// slice 10: the other bundled pack revisions (requirement 6.6)
// ---------------------------------------------------------------------------

/// A bundled pack other than `in-gst`, the registration the cases enable on
/// it, one of its codes, and the account that code's tax posts to on a sale
/// and on a purchase under `2026.2.0`.
struct OtherPack {
    pack: &'static str,
    jurisdiction: &'static str,
    number: &'static str,
    code: &'static str,
    on_sale: &'static str,
    on_purchase: &'static str,
}

/// The VAT and GST packs recover purchase tax on `1400`; `us-sales-tax` names
/// no input role, so a purchase stays on the payable account.
const OTHER_PACKS: [OtherPack; 5] = [
    OtherPack {
        pack: "eu-vat",
        jurisdiction: "DE",
        number: "DE123456789",
        code: "VAT-DE-STD",
        on_sale: "2200",
        on_purchase: "1400",
    },
    OtherPack {
        pack: "uk-vat",
        jurisdiction: "GB",
        number: "GB123456789",
        code: "VAT-GB-STD",
        on_sale: "2200",
        on_purchase: "1400",
    },
    OtherPack {
        pack: "gcc-vat",
        jurisdiction: "AE",
        number: "100000000000003",
        code: "VAT-AE-5",
        on_sale: "2200",
        on_purchase: "1400",
    },
    OtherPack {
        pack: "au-nz-gst",
        jurisdiction: "AU",
        number: "51824753556",
        code: "GST-AU-10",
        on_sale: "2210",
        on_purchase: "1400",
    },
    OtherPack {
        pack: "us-sales-tax",
        jurisdiction: "US-CA",
        number: "CA-123",
        code: "SALES-US-CA",
        on_sale: "2300",
        on_purchase: "2300",
    },
];

/// Enable a registration on each of [`OTHER_PACKS`] (the bundled
/// `2026.2.0` of each).
async fn enable_other_packs(reg: &DbRegistry, t: &Tenant) {
    for p in &OTHER_PACKS {
        p4_enable(reg, t, p.pack, p.jurisdiction, p.number).await;
    }
}

/// `uk-vat 2026.1.0`, the revision the bundle replaced.
fn previous_britain_descriptor() -> core_lib::tax::PackDescriptor {
    parse_pack(include_str!("../fixtures/uk-vat-2026.1.0.json")).expect("previous pack")
}

/// The tax of one issued document, as `(account, direction)` per tax line of
/// the journal and per line-tax row, which must agree.
async fn posted_tax_accounts(
    reg: &DbRegistry,
    t: &Tenant,
    header_id: Uuid,
) -> Vec<(String, String)> {
    let rows: Vec<(String, String)> = tax_shape(reg, t, header_id)
        .await
        .into_iter()
        .map(|s| (s.3.split('@').next().unwrap().to_string(), s.4))
        .collect();
    let journal: Vec<(String, String)> = tax_postings(reg, t, header_id)
        .await
        .into_iter()
        .map(|p| (p.0, p.3))
        .collect();
    assert_eq!(
        rows, journal,
        "the rows and the journal post to one account"
    );
    rows
}

/// Requirement 6.6: the other bundled packs choose no rate, and post by their
/// roles.
///
/// With a registration on each of the five other bundled packs, an item with
/// no code chosen is `NOT_DETERMINED` and untaxed and nothing is refused, and
/// a pack's own code on an invoice or a bill is kept as the caller's
/// (`NOT_DETERMINED`, the record `no_determining_registration`) with the
/// tax the calculator gives for it. A sale posts to the pack's payable
/// account. A purchase posts to `1400` for every VAT and GST pack and to the
/// payable account for `us-sales-tax`, which names no input role; the debit
/// note correcting each purchase reverses on the same account.
pub async fn every_other_bundled_pack_chooses_no_rate_and_posts_by_its_roles(
    reg: &DbRegistry,
    t: &Tenant,
) {
    activate_canonical_lane(reg, t).await;
    let c = cast(reg, t).await;
    enable_other_packs(reg, t).await;

    for kind in [DocumentKind::Invoice, DocumentKind::Bill] {
        let (id, version) = draft(
            reg,
            t,
            tdraft(t, kind, c.same_state, vec![tline(Some(c.service_18), None)]),
        )
        .await;
        let line = &typed_lines(reg, t, id).await[0];
        assert_eq!(source_of(line), TaxSource::NotDetermined);
        assert_eq!(line.tax_code, None);
        assert_eq!(line.tax_amount, Decimal::ZERO);
        issue(reg, t, id, version, None).await;
        assert!(typed_line_taxes(reg, t, id).await.is_empty());
    }

    for p in &OTHER_PACKS {
        for kind in [DocumentKind::Invoice, DocumentKind::Bill] {
            let specs = vec![tline(Some(c.service_18), Some(p.code))];
            let expected = oracle(reg, t, &specs).await;
            let (id, version) = draft(reg, t, tdraft(t, kind, c.same_state, specs)).await;
            let line = &typed_lines(reg, t, id).await[0];
            let who = format!("{} {kind:?}", p.pack);
            assert_eq!(source_of(line), TaxSource::NotDetermined, "{who}");
            assert_eq!(line.tax_code.as_deref(), Some(p.code), "{who}");
            assert_eq!(
                line.tax_determination,
                Some(serde_json::json!({"reason": "no_determining_registration"})),
                "{who}"
            );
            assert_eq!(line.tax_amount, expected.lines[0].tax, "{who}");
            assert!(line.tax_amount > Decimal::ZERO, "{who}");
            issue(reg, t, id, version, None).await;

            let want = match kind {
                DocumentKind::Invoice => (p.on_sale, "OUTPUT"),
                _ => (p.on_purchase, "INPUT"),
            };
            assert_eq!(
                posted_tax_accounts(reg, t, id).await,
                [(want.0.to_string(), want.1.to_string())],
                "{who}"
            );
            let rows = typed_line_taxes(reg, t, id).await;
            assert_eq!(rows.len(), 1, "{who}");
            assert_eq!(rows[0].tax_amount, expected.tax_total, "{who}");

            // The note reverses where the document posted.
            let note = correct(reg, t, id).await;
            assert_eq!(
                posted_tax_accounts(reg, t, note).await,
                [(
                    want.0.to_string(),
                    if want.1 == "INPUT" { "INPUT" } else { "OUTPUT" }.to_string()
                )],
                "{who}: the correction"
            );
        }
    }
}

/// Requirements 6.4 and 6.6: updating a registration to `uk-vat 2026.2.0`
/// moves where new bills post their VAT, and nothing else.
///
/// A registration pinned to `2026.1.0` posts a bill's VAT to the payable
/// account `2200`, and is offered the update. The update creates no account
/// (the chart already has `1400`) and says so; the posted bill's journal
/// lines, tax rows and snapshot are byte-identical afterwards, and so is the
/// chart's `1400`. From then on a bill's explicit code posts its VAT to `1400`
/// (a draft saved before the update included, since it posts when issued), a
/// line with an item and no code is still `NOT_DETERMINED` and untaxed and
/// is not refused, an invoice posts to `2200`, and the debit note on the bill
/// posted before the update reverses on `2200` while the one on a new bill
/// reverses on `1400`.
pub async fn a_uk_vat_update_posts_new_bills_to_the_recoverable_account(
    reg: &DbRegistry,
    t: &Tenant,
) {
    activate_canonical_lane(reg, t).await;
    let registration =
        enable_on_previous_revision(reg, t, &previous_britain_descriptor(), "GB", "GB123456789")
            .await;
    let c = cast(reg, t).await;
    let listed = core_lib::tax::registrations::list_registrations(reg, &t.tctx, false)
        .await
        .expect("list registrations");
    let mine = listed
        .iter()
        .find(|r| r.id == registration)
        .expect("the registration is listed");
    assert_eq!(mine.pack_version, "2026.1.0");
    assert!(mine.update_available, "the bundled 2026.2.0 is on offer");

    let bill = |code: Option<&str>| {
        tdraft(
            t,
            DocumentKind::Bill,
            c.same_state,
            vec![tline(Some(c.service_18), code)],
        )
    };
    let (old_bill, old_version) = draft(reg, t, bill(Some("VAT-GB-STD"))).await;
    issue(reg, t, old_bill, old_version, None).await;
    let old_shape = tax_shape(reg, t, old_bill).await;
    assert_eq!(
        old_shape
            .iter()
            .map(|s| (s.1.as_str(), s.3.as_str(), s.4.as_str()))
            .collect::<Vec<_>>(),
        [("VAT-GB-STD", "2200@20", "INPUT")],
        "the pinned revision posts purchase VAT on the payable account"
    );
    let saved_before = draft(reg, t, bill(Some("VAT-GB-STD"))).await;
    let digest = posted_digest(reg, t, old_bill).await;
    let chart = "SELECT account_number || ':' || account_name || ':' || account_type AS v \
                 FROM chart_of_accounts WHERE account_number = '1400'";
    let account_before = scalar(reg, &t.schema, chart).await;

    let upgraded = committed(
        tax_cmd::upgrade(
            reg,
            &t.ctx,
            &key("upgrade-uk"),
            core_lib::tax::commands::RegistrationRef {
                registration_id: registration.clone(),
            },
        )
        .await
        .expect("upgrade"),
        "upgrade",
    );
    assert_eq!(upgraded["registration"]["action"], "upgraded");
    assert_eq!(
        upgraded["registration"]["registration"]["pack_version"],
        "2026.2.0"
    );
    assert_eq!(
        upgraded["registration"]["registration"]["upgraded_from_version"],
        "2026.1.0"
    );
    assert_eq!(
        upgraded["registration"]["accounts_created"],
        serde_json::json!([]),
        "the chart already had 1400"
    );
    assert_eq!(scalar(reg, &t.schema, chart).await, account_before);
    assert_eq!(posted_digest(reg, t, old_bill).await, digest);
    assert_eq!(tax_shape(reg, t, old_bill).await, old_shape);

    // The draft saved before the update posts when it is issued.
    issue(reg, t, saved_before.0, saved_before.1, None).await;
    assert_eq!(
        posted_tax_accounts(reg, t, saved_before.0).await,
        [("1400".to_string(), "INPUT".to_string())]
    );

    // New bills: the explicit code is honoured and posts to 1400; the same
    // amount, rate and code as before the update.
    let (new_bill, new_version) = draft(reg, t, bill(Some("VAT-GB-STD"))).await;
    let line = &typed_lines(reg, t, new_bill).await[0];
    assert_eq!(source_of(line), TaxSource::NotDetermined);
    assert_eq!(line.tax_code.as_deref(), Some("VAT-GB-STD"));
    issue(reg, t, new_bill, new_version, None).await;
    let new_shape = tax_shape(reg, t, new_bill).await;
    assert_eq!(
        new_shape
            .iter()
            .map(|s| (s.1.as_str(), s.3.as_str(), s.4.as_str(), s.5))
            .collect::<Vec<_>>(),
        [("VAT-GB-STD", "1400@20", "INPUT", old_shape[0].5)]
    );
    assert_eq!(
        posted_tax_accounts(reg, t, new_bill).await,
        [("1400".to_string(), "INPUT".to_string())]
    );

    // An item and no code is no tax, and is never refused.
    let (plain, plain_version) = draft(reg, t, bill(None)).await;
    let line = &typed_lines(reg, t, plain).await[0];
    assert_eq!(source_of(line), TaxSource::NotDetermined);
    assert_eq!(
        (line.tax_code.as_deref(), line.tax_amount),
        (None, Decimal::ZERO)
    );
    issue(reg, t, plain, plain_version, None).await;
    assert!(typed_line_taxes(reg, t, plain).await.is_empty());

    // A sale posts to the payable account.
    let (sale, sale_version) = draft(
        reg,
        t,
        tdraft(
            t,
            DocumentKind::Invoice,
            c.same_state,
            vec![tline(Some(c.service_18), Some("VAT-GB-STD"))],
        ),
    )
    .await;
    issue(reg, t, sale, sale_version, None).await;
    assert_eq!(
        posted_tax_accounts(reg, t, sale).await,
        [("2200".to_string(), "OUTPUT".to_string())]
    );

    // A correction reverses where its original posted.
    let on_old = correct(reg, t, old_bill).await;
    assert!(typed_lines(reg, t, on_old)
        .await
        .iter()
        .all(|l| l.tax_source == Some(TaxSource::Original)));
    assert_eq!(
        posted_tax_accounts(reg, t, on_old).await,
        [("2200".to_string(), "INPUT".to_string())]
    );
    let on_new = correct(reg, t, new_bill).await;
    assert_eq!(
        posted_tax_accounts(reg, t, on_new).await,
        [("1400".to_string(), "INPUT".to_string())]
    );
}

/// Requirement 6.6: `us-sales-tax 2026.2.0` offers its codes on sales only.
///
/// A registration on it resolves its codes for an `OUTPUT` supply and when no
/// direction is given, and none for an `INPUT` one, through the `tax/resolve`
/// read and through the Copilot tool. An explicit code on a bill is still
/// taken as written and posts to the payable account, with the calculator's
/// amount, as it did before the revision; an item with no code on a bill is
/// untaxed and not refused.
pub async fn us_sales_tax_offers_no_purchase_codes_and_an_explicit_code_still_posts(
    reg: &DbRegistry,
    t: &Tenant,
) {
    use core_lib::tax::{resolve_tax, ResolveRequest};
    activate_canonical_lane(reg, t).await;
    let registration = p4_enable(reg, t, "us-sales-tax", "US-CA", "CA-123").await;
    let c = cast(reg, t).await;
    let ask = |direction: Option<&str>| ResolveRequest {
        registration_id: Some(registration.clone()),
        counterparty_country: Some("US".into()),
        direction: direction.map(str::to_string),
        document_date: Some("2026-11-19".into()),
        ..Default::default()
    };
    let codes_for = |rows: Vec<core_lib::tax::ResolveRow>| -> Vec<String> {
        rows.into_iter().map(|r| r.code.code).collect()
    };
    assert_eq!(
        codes_for(
            resolve_tax(reg, &t.tctx, &ask(Some("OUTPUT")))
                .await
                .expect("sale")
        ),
        ["SALES-US-CA"]
    );
    assert_eq!(
        codes_for(
            resolve_tax(reg, &t.tctx, &ask(None))
                .await
                .expect("no direction")
        ),
        ["SALES-US-CA"],
        "an unknown direction removes nothing"
    );
    assert!(
        resolve_tax(reg, &t.tctx, &ask(Some("INPUT")))
            .await
            .expect("purchase")
            .is_empty(),
        "no code is offered for a purchase"
    );
    let tool = core_lib::copilot::tools::invoke(
        reg,
        &t.tctx,
        "resolve_tax",
        serde_json::json!({
            "registration_id": registration,
            "counterparty_country": "US",
            "document_date": "2026-11-19",
            "direction": "INPUT",
        }),
        None,
        None,
    )
    .await
    .expect("resolve_tax tool");
    assert!(tool.invoked, "{tool:?}");
    assert_eq!(
        tool.result.expect("result")["suggestions"],
        serde_json::json!([])
    );

    // The caller's own code on a bill still posts, to the payable account.
    let specs = vec![tline(Some(c.service_18), Some("SALES-US-CA"))];
    let expected = oracle(reg, t, &specs).await;
    let (bill, version) = draft(reg, t, tdraft(t, DocumentKind::Bill, c.same_state, specs)).await;
    let line = &typed_lines(reg, t, bill).await[0];
    assert_eq!(source_of(line), TaxSource::NotDetermined);
    assert_eq!(line.tax_code.as_deref(), Some("SALES-US-CA"));
    assert_eq!(line.tax_amount, expected.lines[0].tax);
    assert_eq!(expected.lines[0].tax, Decimal::new(725_000, 4));
    issue(reg, t, bill, version, None).await;
    assert_eq!(
        tax_shape(reg, t, bill)
            .await
            .iter()
            .map(|s| (s.3.clone(), s.4.clone(), s.5))
            .collect::<Vec<_>>(),
        [(
            "2300@7.25".to_string(),
            "INPUT".to_string(),
            expected.tax_total
        )]
    );
    assert_eq!(
        posted_tax_accounts(reg, t, bill).await,
        [("2300".to_string(), "INPUT".to_string())]
    );

    let (plain, plain_version) = draft(
        reg,
        t,
        tdraft(
            t,
            DocumentKind::Bill,
            c.same_state,
            vec![tline(Some(c.service_18), None)],
        ),
    )
    .await;
    assert_eq!(
        source_of(&typed_lines(reg, t, plain).await[0]),
        TaxSource::NotDetermined
    );
    issue(reg, t, plain, plain_version, None).await;
    assert!(typed_line_taxes(reg, t, plain).await.is_empty());
}

// ---------------------------------------------------------------------------
// slice 6: AI draft tools (requirement 3.8)
// ---------------------------------------------------------------------------

/// The reach tool for a document kind and the profile bound to it.
fn ai_tool(
    bill: bool,
) -> (
    &'static dyn core_lib::finance::copilot::reach::ReachTool,
    core_lib::finance::copilot::reach::ReachBinding,
) {
    let (name, profile) = if bill {
        ("ap.draft_bill", "agent.ap_specialist")
    } else {
        ("ar.draft_invoice", "agent.ar_specialist")
    };
    (
        core_lib::finance::copilot::reach::registry::find(name).expect("registered tool"),
        core_lib::finance::copilot::reach::ReachBinding {
            profile_id: profile,
            mode: core_lib::copilot::conversations::types::RunMode::Act,
        },
    )
}

/// What an AI payload asks of one line.
#[derive(Debug, Clone)]
struct P17Line {
    /// 0 is the `gst-18` item, 1 the item with no category, 2 the `gst-5`
    /// goods item.
    item: Option<usize>,
    code: Option<&'static str>,
    reason: Option<&'static str>,
    quantity: u32,
    price: u32,
}

fn p17_strategy() -> impl Strategy<Value = (bool, Vec<P17Line>)> {
    let code = prop_oneof![
        5 => Just(None),
        1 => Just(Some("GST18")),
        1 => Just(Some("GST5")),
        1 => Just(Some("HA18")),
        1 => Just(Some("NOSUCH")),
    ];
    let reason = prop_oneof![
        Just(None),
        Just(Some("The customer was quoted the lower rate"))
    ];
    let line = (
        prop::option::of(0..3usize),
        code,
        reason,
        1u32..20,
        1u32..5_000,
    )
        .prop_map(|(item, code, reason, quantity, price)| P17Line {
            item,
            code,
            reason,
            quantity,
            price,
        });
    (any::<bool>(), prop::collection::vec(line, 1..=3))
}

/// The raw arguments a model would send for `lines`.
fn p17_args(party: Uuid, items: &[Uuid; 3], lines: &[P17Line], memo: &str) -> Json {
    let lines: Vec<Json> = lines
        .iter()
        .enumerate()
        .map(|(i, l)| {
            let mut line = serde_json::json!({
                "description": format!("Work {}", i + 1),
                "quantity": l.quantity.to_string(),
                "unit_price": l.price.to_string(),
            });
            if let Some(item) = l.item {
                line["catalog_item_id"] = serde_json::json!(items[item].to_string());
            }
            if let Some(code) = l.code {
                line["tax_code"] = serde_json::json!(code);
            }
            if let Some(reason) = l.reason {
                line["tax_reason"] = serde_json::json!(reason);
            }
            line
        })
        .collect();
    serde_json::json!({
        "party_id": party.to_string(),
        "currency": "INR",
        "memo": memo,
        "lines": lines,
    })
}

/// The draft command's own answer for `lines`, the oracle of Property 17: the
/// settled lines and their gross, or `None` when the command refused.
async fn p17_reference(
    reg: &DbRegistry,
    t: &Tenant,
    bill: bool,
    party: Uuid,
    items: &[Uuid; 3],
    lines: &[P17Line],
) -> Option<(Uuid, Vec<DocumentLine>, Decimal)> {
    let specs: Vec<DraftLineSpec> = lines
        .iter()
        .map(|l| {
            let mut spec = tline(l.item.map(|i| items[i]), l.code);
            spec.quantity = l.quantity.to_string();
            spec.unit_price = l.price.to_string();
            spec.tax.reason = l.reason.map(str::to_string);
            spec
        })
        .collect();
    let kind = if bill {
        DocumentKind::Bill
    } else {
        DocumentKind::Invoice
    };
    let mut spec = draft_spec(t, kind, "INR", specs);
    spec.party_id = party;
    let header_id = match service::draft_document(reg, &t.ctx, &key("p17-ref"), spec).await {
        Ok(Execution::Committed { receipt, .. }) if receipt.state.as_str() == "SUCCEEDED" => {
            let out = receipt.result.clone().expect("result");
            out["header_id"].as_str().unwrap().parse::<Uuid>().unwrap()
        }
        _ => return None,
    };
    let saved = typed_lines(reg, t, header_id).await;
    let gross = saved.iter().map(|l| l.gross_amount).sum();
    Some((header_id, saved, gross))
}

/// Property 17: AI tax choices are visible and gated.
/// Validates: Requirements 3.8.
///
/// For any payload an AI draft tool is given (an invoice or a bill, with or
/// without catalog items, tax codes and reasons, unknown codes included):
/// staging is refused exactly when the draft command would refuse the same
/// lines or when the model chose a code of its own (an override, or a code
/// where nothing could be decided) without a reason; otherwise the staged
/// write carries `tax_override: true` exactly when some line settled as
/// `OVERRIDE` or `MANUAL` and `tax_item_chosen: true` exactly when some line
/// names an item, its `amount` fact equals the gross of the settled lines,
/// its readable lines show the settled codes and the item chosen, and running
/// it leaves a DRAFT whose lines settled as the command's own did. No tool
/// path issues the draft: both tools run `commercial.document.draft`, issuing
/// always needs a person, and the number of issued documents never moves.
pub async fn p17_ai_tax_choices_are_visible_and_gated(reg: &DbRegistry, t: &Tenant) {
    use core_lib::finance::copilot::reach::{registry, stage::stage_in, Review};
    use std::sync::atomic::{AtomicUsize, Ordering};
    enable_determining_india(reg, t).await;
    let party = party_of_shape(reg, t, "P17 vendor and customer", Shape::Home).await;
    let goods_5 = make_item(reg, t, "P17-GOODS-5", CatalogItemKind::Good, Some("gst-5")).await;
    let items = [t.item_a, t.item_b, goods_5];
    assert_eq!(
        registry::review_for_op("commercial.document.issue"),
        Review::Always,
        "issuing stays a person's act"
    );
    let serial = AtomicUsize::new(0);
    // How many generated cases reached each outcome, so the run proves it
    // exercised refusals, staged overrides and plain determination alike.
    let (refused_count, override_count, plain_count) = (
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
    );
    check(100, p17_strategy(), |(bill, lines)| {
        let (serial, refused_count, override_count, plain_count) =
            (&serial, &refused_count, &override_count, &plain_count);
        async move {
            let n = serial.fetch_add(1, Ordering::SeqCst);
            let (tool, binding) = ai_tool(bill);
            if tool.op() != "commercial.document.draft" {
                return Err(format!("{} runs {}", tool.name(), tool.op()));
            }
            let issued_before = count(
                reg,
                &t.schema,
                "SELECT count(*)::text AS v FROM commercial_headers_v2 WHERE status = 'ISSUED'",
            )
            .await;
            let args = p17_args(party, &items, &lines, &format!("P17 {n}"));
            let reference = p17_reference(reg, t, bill, party, &items, &lines).await;
            let staged = stage_in(reg, &t.ctx, &binding, tool, &args).await;

            let unknown_code = lines.iter().any(|l| l.code == Some("NOSUCH"));
            let model_chose_without_reason = reference.as_ref().is_some_and(|(_, saved, _)| {
                saved.iter().zip(&lines).any(|(line, g)| {
                    matches!(
                        line.tax_source,
                        Some(TaxSource::Override | TaxSource::Manual)
                    ) && g.reason.is_none()
                })
            });
            let refused_expected = reference.is_none() || model_chose_without_reason;
            let staged =
                match (staged, refused_expected) {
                    (Err(e), true) => {
                        let why = e.to_string();
                        let wanted = if unknown_code { "NOSUCH" } else { "tax_reason" };
                        if !why.contains(wanted) {
                            return Err(format!(
                                "refused with `{why}`, expected it to name {wanted}"
                            ));
                        }
                        refused_count.fetch_add(1, Ordering::SeqCst);
                        return Ok(());
                    }
                    (Ok(_), true) => return Err(
                        "a draft the command refuses, or an unreasoned model choice, was staged"
                            .to_string(),
                    ),
                    (Err(e), false) => return Err(format!("staging was refused: {e}")),
                    (Ok(staged), false) => staged,
                };
            let (_, saved, gross) = reference.expect("a reference when staging is expected");

            let overridden = saved
                .iter()
                .any(|l| matches!(l.tax_source, Some(TaxSource::Override | TaxSource::Manual)));
            let item_chosen = lines.iter().any(|l| l.item.is_some());
            if overridden {
                override_count.fetch_add(1, Ordering::SeqCst);
            } else {
                plain_count.fetch_add(1, Ordering::SeqCst);
            }
            let facts = staged.facts();
            if facts.extra.get("tax_override") != Some(&serde_json::json!(overridden)) {
                return Err(format!(
                    "tax_override {:?}, expected {overridden}",
                    facts.extra.get("tax_override")
                ));
            }
            if facts.extra.get("tax_item_chosen") != Some(&serde_json::json!(item_chosen)) {
                return Err(format!(
                    "tax_item_chosen {:?}, expected {item_chosen}",
                    facts.extra.get("tax_item_chosen")
                ));
            }
            if facts.amount.as_deref() != Some(core_lib::render::format_money(&gross).as_str()) {
                return Err(format!(
                    "amount {:?}, the settled lines' gross is {gross}",
                    facts.amount
                ));
            }
            let readable = staged.readable();
            let shown = readable["lines"].as_array().cloned().unwrap_or_default();
            for (line, shown) in saved.iter().zip(&shown) {
                if shown["tax_code"].as_str() != line.tax_code.as_deref() {
                    return Err(format!(
                        "line {} reads tax code {}, settled {:?}",
                        line.ordinal, shown["tax_code"], line.tax_code
                    ));
                }
            }
            let changes = readable["changes"].as_array().cloned().unwrap_or_default();
            let items_shown = changes
                .iter()
                .filter(|c| c["field"] == "Item chosen by the assistant")
                .count();
            if items_shown != lines.iter().filter(|l| l.item.is_some()).count() {
                return Err(format!("{items_shown} items named in {readable}"));
            }
            if let Some(change) = changes
                .iter()
                .find(|c| c["field"] == "Item chosen by the assistant")
            {
                let after = change["after"].as_str().unwrap_or_default();
                if !after.contains('(') {
                    return Err(format!("the item is named without its category: {after}"));
                }
            }

            // Running the staged write drafts the document the command would.
            let executed = tool
                .exec(reg, &t.ctx, &key("p17-exec"), staged.payload())
                .await
                .map_err(|e| format!("exec failed: {e:?}"))?;
            let header_id: Uuid = match executed {
                Execution::Committed { receipt, .. } if receipt.state.as_str() == "SUCCEEDED" => {
                    receipt.result.clone().expect("result")["header_id"]
                        .as_str()
                        .unwrap()
                        .parse()
                        .unwrap()
                }
                other => return Err(format!("exec ended {other:?}")),
            };
            let status = scalar(
                reg,
                &t.schema,
                &format!(
                    "SELECT status AS v FROM commercial_headers_v2 WHERE header_id = '{header_id}'"
                ),
            )
            .await;
            if status != "DRAFT" {
                return Err(format!("the tool left a {status} document"));
            }
            let drafted = typed_lines(reg, t, header_id).await;
            for (got, want) in drafted.iter().zip(&saved) {
                if (got.tax_source, &got.tax_code) != (want.tax_source, &want.tax_code) {
                    return Err(format!(
                        "line {} settled as {:?} {:?}, the command's own is {:?} {:?}",
                        got.ordinal, got.tax_source, got.tax_code, want.tax_source, want.tax_code
                    ));
                }
            }
            let issued_after = count(
                reg,
                &t.schema,
                "SELECT count(*)::text AS v FROM commercial_headers_v2 WHERE status = 'ISSUED'",
            )
            .await;
            if issued_after != issued_before {
                return Err("an AI draft tool issued a document".to_string());
            }
            Ok(())
        }
    });
    for (what, seen) in [
        ("refused", &refused_count),
        ("overridden", &override_count),
        ("plain", &plain_count),
    ] {
        assert!(
            seen.load(Ordering::SeqCst) > 0,
            "no generated case was {what}"
        );
    }
}

/// Requirement 3.8 in words: what an approver reads for a determined line, an
/// overridden one, an item the assistant chose and a line left undecided, the
/// refusals a model sees for an override with no reason, an unknown item and an
/// inactive item, and that a tenant with no deciding registration is told
/// nothing new (its explicit code stands, `tax_override` stays false).
pub async fn ai_draft_tools_say_what_the_books_settled(reg: &DbRegistry, t: &Tenant) {
    use core_lib::finance::copilot::reach::stage::stage_in;
    let (tool, binding) = ai_tool(false);
    let party = party_of_shape(reg, t, "Words customer", Shape::Home).await;
    let items = [t.item_a, t.item_b, t.item_b];
    let line =
        |item: Option<usize>, code: Option<&'static str>, reason: Option<&'static str>| P17Line {
            item,
            code,
            reason,
            quantity: 1,
            price: 1000,
        };
    let stage = |lines: Vec<P17Line>| {
        let args = p17_args(party, &items, &lines, "words");
        async move { stage_in(reg, &t.ctx, &binding, tool, &args).await }
    };

    // Before any deciding registration: the explicit code stands as it always
    // did and nothing is flagged but the item the model chose.
    let plain = stage(vec![line(Some(0), Some("HA18"), None)])
        .await
        .expect("a non-determining tenant stages the code it was given");
    assert_eq!(plain.facts().extra["tax_override"], false);
    assert_eq!(plain.facts().extra["tax_item_chosen"], true);
    assert_eq!(plain.facts().amount.as_deref(), Some("1180.0000"));
    assert_eq!(plain.readable()["lines"][0]["tax_code"], "HA18");
    let changes = plain.readable()["changes"].as_array().unwrap().clone();
    assert!(
        changes.iter().any(
            |c| c["field"] == "Item chosen by the assistant" && c["after"] == "ITEM-A (gst-18)"
        ),
        "{changes:?}"
    );
    assert!(
        changes
            .iter()
            .all(|c| !c["field"].as_str().unwrap().starts_with("Tax")),
        "a tenant that does not determine tax is told nothing about it: {changes:?}"
    );

    enable_determining_india(reg, t).await;

    // Determined from the item and place of supply: the tax is in words and
    // the amount includes it.
    let determined = stage(vec![line(Some(0), None, None)])
        .await
        .expect("determined");
    assert_eq!(determined.facts().extra["tax_override"], false);
    assert_eq!(determined.facts().amount.as_deref(), Some("1180.0000"));
    assert_eq!(determined.readable()["lines"][0]["tax_code"], "GST18");
    let changes = determined.readable()["changes"].as_array().unwrap().clone();
    assert!(
        changes
            .iter()
            .any(|c| c["field"] == "Tax set from item and place of supply"
                && c["after"] == "GST18 (9% CGST + 9% SGST)"),
        "{changes:?}"
    );

    // The code the books determine, given explicitly, is not an override.
    let same = stage(vec![line(Some(0), Some("GST18"), None)])
        .await
        .expect("same");
    assert_eq!(same.facts().extra["tax_override"], false);

    // A different code needs a reason and says what it changed.
    let reason = "The customer was quoted the lower rate";
    let overridden = stage(vec![line(Some(0), Some("GST5"), Some(reason))])
        .await
        .expect("overridden");
    assert_eq!(overridden.facts().extra["tax_override"], true);
    assert_eq!(overridden.facts().amount.as_deref(), Some("1050.0000"));
    let changes = overridden.readable()["changes"].as_array().unwrap().clone();
    assert!(
        changes
            .iter()
            .any(|c| c["field"] == "Tax changed by the assistant"
                && c["before"] == "GST18 (9% CGST + 9% SGST)"
                && c["after"] == "GST5 (2.5% CGST + 2.5% SGST)"),
        "{changes:?}"
    );
    assert_eq!(
        overridden.readable()["model_text"][0]["label"],
        "Reason for the tax on line 1"
    );
    assert_eq!(overridden.readable()["model_text"][0]["text"], reason);
    let refused = stage(vec![line(Some(0), Some("GST5"), None)])
        .await
        .expect_err("an override with no reason is refused at staging");
    assert!(
        refused
            .to_string()
            .starts_with("Line 1: the books determine tax code GST18")
            && refused.to_string().contains("tax_reason"),
        "{refused}"
    );

    // Where nothing could be decided the line says so, adds no tax, and a code
    // the model picks is its own choice and needs a reason too.
    let undecided = stage(vec![line(Some(1), None, None)])
        .await
        .expect("undecided");
    assert_eq!(undecided.facts().amount.as_deref(), Some("1000.0000"));
    let changes = undecided.readable()["changes"].as_array().unwrap().clone();
    assert!(
        changes.iter().any(|c| c["field"] == "Tax"
            && c["after"]
                .as_str()
                .is_some_and(|a| a.starts_with("Not decided"))),
        "{changes:?}"
    );
    assert!(undecided.readable()["tax"]["reason"]
        .as_str()
        .unwrap()
        .starts_with("Tax is not decided for 1 line"));
    let chosen = stage(vec![line(Some(1), Some("GST18"), Some(reason))])
        .await
        .expect("chosen");
    assert_eq!(chosen.facts().extra["tax_override"], true);
    let changes = chosen.readable()["changes"].as_array().unwrap().clone();
    assert!(
        changes
            .iter()
            .any(|c| c["field"] == "Tax chosen by the assistant"),
        "{changes:?}"
    );
    let unreasoned = stage(vec![line(Some(1), Some("GST18"), None)])
        .await
        .expect_err("a chosen code with no reason is refused");
    assert!(
        unreasoned.to_string().contains("could not be decided"),
        "{unreasoned}"
    );

    // An item that is not the entity's, or is inactive, is refused by name.
    let stranger = Uuid::new_v4();
    let args = p17_args(
        party,
        &[stranger, stranger, stranger],
        &[line(Some(0), None, None)],
        "x",
    );
    let unknown = stage_in(reg, &t.ctx, &binding, tool, &args)
        .await
        .expect_err("unknown item");
    assert!(
        unknown.to_string().starts_with("unknown item "),
        "{unknown}"
    );
    exec(
        reg,
        &t.schema,
        &format!(
            "UPDATE catalog_items SET status = 'INACTIVE' WHERE catalog_item_id = '{}'",
            t.item_b
        ),
    )
    .await;
    let inactive = stage(vec![line(Some(1), None, None)])
        .await
        .expect_err("inactive item");
    assert_eq!(inactive.to_string(), "the item ITEM-B is not active");
}

// ---------------------------------------------------------------------------
// Depth data on the India pack (roadmap Phase 5d, slice 1,
// `.kiro/specs/india-tax-depth/`)
// ---------------------------------------------------------------------------

/// `in-gst 2026.2.0`, the revision the depth version replaced, as it shipped.
pub fn india_before_depth() -> core_lib::tax::PackDescriptor {
    parse_pack(include_str!("../fixtures/in-gst-2026.2.0.json")).expect("previous pack")
}

/// A service item in `gst-18` whose SAC code is `sac`.
pub async fn make_coded_service(reg: &DbRegistry, t: &Tenant, sku: &str, sac: &str) -> Uuid {
    let out = committed(
        md::upsert_catalog_item(
            reg,
            &t.ctx,
            &key("item"),
            CatalogItemSpec {
                sku: sku.into(),
                label: sku.into(),
                description: String::new(),
                item_kind: CatalogItemKind::Service,
                uom: None,
                price: None,
                hsn_sac: Some(sac.into()),
                tax_category: Some("gst-18".into()),
            },
        )
        .await
        .expect("item"),
        "item",
    );
    out["catalog_item_id"].as_str().unwrap().parse().unwrap()
}

/// The code of a one-line draft's only line, with how it was settled.
async fn one_line(
    reg: &DbRegistry,
    t: &Tenant,
    kind: DocumentKind,
    party: Uuid,
    item: Uuid,
) -> (TaxSource, Option<String>, DocumentLine) {
    let (id, _) = draft(
        reg,
        t,
        tdraft(t, kind, party, vec![tline(Some(item), None)]),
    )
    .await;
    let line = typed_lines(reg, t, id).await.remove(0);
    (source_of(&line), line.tax_code.clone(), line)
}

/// Property 3: Pinned registrations survive a new India version. Validates:
/// Requirements 1.5.
///
/// A registration pinned to `in-gst 2026.2.0` is untouched when the depth
/// version reaches the registry: it stays on `2026.2.0` and offers the
/// update, its materialized codes and its own row are byte-identical, the sale
/// and bill issued under it keep their journal lines, tax rows and snapshot,
/// and a new draft is still determined by the pinned version with a record
/// that says nothing of reverse charge or scheme. A notified service is still
/// the supplier's on the pinned version, and a purchase from an unregistered
/// supplier is still outside the tax.
pub async fn p3_pinned_registrations_survive_a_new_india_version(reg: &DbRegistry, t: &Tenant) {
    activate_canonical_lane(reg, t).await;
    let registration =
        enable_on_previous_revision(reg, t, &india_before_depth(), "IN", HOME_GSTIN).await;
    let c = cast(reg, t).await;
    let transport = make_coded_service(reg, t, "GTA", "996511").await;

    let (sale, sale_version) = draft(
        reg,
        t,
        tdraft(
            t,
            DocumentKind::Invoice,
            c.same_state,
            vec![tline(Some(c.service_18), None)],
        ),
    )
    .await;
    issue(reg, t, sale, sale_version, None).await;
    let (bill, bill_version) = draft(
        reg,
        t,
        tdraft(
            t,
            DocumentKind::Bill,
            c.same_state,
            vec![tline(Some(transport), None)],
        ),
    )
    .await;
    issue(reg, t, bill, bill_version, None).await;
    let digests = (
        posted_digest(reg, t, sale).await,
        posted_digest(reg, t, bill).await,
    );
    let codes = "SELECT md5(string_agg(code || '|' || COALESCE(pack_version, '') || '|' \
                 || components::text || '|' || is_active::text, ',' ORDER BY code)) AS v \
                 FROM tax_codes";
    let codes_before = scalar(reg, &t.schema, codes).await;
    let own_row = format!(
        "SELECT md5(r::text) AS v FROM tenant_tax_registrations r WHERE id = '{registration}'"
    );
    let row_before = scalar(reg, &t.schema, &own_row).await;
    assert_eq!(
        count(
            reg,
            &t.schema,
            "SELECT count(*)::text AS v FROM tax_codes WHERE code LIKE 'RCM%' OR code = 'BOS0'"
        )
        .await,
        0
    );

    // The bundle reaches the registry on the next tax read.
    let listed = core_lib::tax::registrations::list_registrations(reg, &t.tctx, false)
        .await
        .expect("list registrations");
    let mine = listed
        .iter()
        .find(|r| r.id == registration)
        .expect("the registration is listed");
    assert_eq!(mine.pack_version, "2026.2.0");
    assert!(mine.update_available, "the depth version is on offer");
    let packs = core_lib::tax::registrations::list_packs(reg, &t.tctx)
        .await
        .expect("list packs");
    let india = packs
        .iter()
        .find(|p| p.pack_id == "in-gst")
        .expect("in-gst");
    assert_eq!(india.version, "2026.4.0");
    assert!(india.approximate, "its rates are bundled defaults");

    // Nothing the registration owns or has issued changed.
    assert_eq!(scalar(reg, &t.schema, codes).await, codes_before);
    assert_eq!(scalar(reg, &t.schema, &own_row).await, row_before);
    assert_eq!(posted_digest(reg, t, sale).await, digests.0);
    assert_eq!(posted_digest(reg, t, bill).await, digests.1);
    assert_eq!(
        count(
            reg,
            &t.schema,
            "SELECT count(*)::text AS v FROM chart_of_accounts \
             WHERE account_number IN ('2115', '2125', '2135')"
        )
        .await,
        0,
        "the reverse-charge accounts wait for the upgrade"
    );

    // New drafts are still worked out by the pinned version.
    let (source, code, line) =
        one_line(reg, t, DocumentKind::Invoice, c.same_state, c.service_18).await;
    assert_eq!(
        (source, code.as_deref()),
        (TaxSource::Determined, Some("GST18"))
    );
    assert_eq!(
        record_text(&line, &["pack_version"]).as_deref(),
        Some("2026.2.0")
    );
    let record = line.tax_determination.as_ref().expect("a record");
    assert!(record.get("reverse_charge").is_none() && record.get("home_scheme").is_none());
    let (source, code, _) = one_line(reg, t, DocumentKind::Bill, c.same_state, transport).await;
    assert_eq!(
        (source, code.as_deref()),
        (TaxSource::Determined, Some("GST18"))
    );
    let (source, code, _) = one_line(reg, t, DocumentKind::Bill, c.unregistered, transport).await;
    assert_eq!((source, code), (TaxSource::NotTaxable, None));
}

/// Requirements 1.1, 1.5 and 4.7 end to end: the upgrade to the depth version
/// creates the three accounts for tax owed on reverse charge and nothing else,
/// materializes the reverse-charge codes with their offset accounts, leaves
/// history untouched, and from then on determines a notified service to a
/// reverse-charge code (inside the tax even from an unregistered supplier)
/// while every other line resolves to the one supplier code it did before.
pub async fn the_depth_upgrade_names_its_accounts_and_chooses_reverse_charge(
    reg: &DbRegistry,
    t: &Tenant,
) {
    activate_canonical_lane(reg, t).await;
    let registration =
        enable_on_previous_revision(reg, t, &india_before_depth(), "IN", HOME_GSTIN).await;
    let c = cast(reg, t).await;
    let transport = make_coded_service(reg, t, "GTA", "996511").await;
    let (bill, bill_version) = draft(
        reg,
        t,
        tdraft(
            t,
            DocumentKind::Bill,
            c.same_state,
            vec![tline(Some(transport), None)],
        ),
    )
    .await;
    issue(reg, t, bill, bill_version, None).await;
    let digest = posted_digest(reg, t, bill).await;
    core_lib::tax::registrations::list_registrations(reg, &t.tctx, false)
        .await
        .expect("the bundle reaches the registry");

    let upgraded = committed(
        tax_cmd::upgrade(
            reg,
            &t.ctx,
            &key("upgrade"),
            core_lib::tax::commands::RegistrationRef {
                registration_id: registration.clone(),
            },
        )
        .await
        .expect("upgrade"),
        "upgrade",
    );
    let change = &upgraded["registration"];
    assert_eq!(change["action"], "upgraded");
    assert_eq!(change["registration"]["pack_version"], "2026.4.0");
    assert_eq!(change["registration"]["upgraded_from_version"], "2026.2.0");
    assert_eq!(change["registration"]["update_available"], false);
    let mut created: Vec<String> = change["accounts_created"]
        .as_array()
        .expect("accounts_created")
        .iter()
        .map(|a| a.as_str().expect("account").to_string())
        .collect();
    created.sort();
    assert_eq!(created, ["2115", "2125", "2135"]);

    // The codes carry the offset account of each component.
    let components = scalar(
        reg,
        &t.schema,
        "SELECT components::text AS v FROM tax_codes WHERE code = 'RCM18'",
    )
    .await;
    let components: Json = serde_json::from_str(&components).expect("components json");
    let shape: Vec<(String, String, String)> = components
        .as_array()
        .expect("components")
        .iter()
        .map(|k| {
            (
                k["name"].as_str().unwrap().to_string(),
                k["account_number"].as_str().unwrap().to_string(),
                k["offset_account_number"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    assert_eq!(
        shape,
        [
            ("CGST".to_string(), "2115".to_string(), "1410".to_string()),
            ("SGST".to_string(), "2125".to_string(), "1420".to_string()),
        ]
    );
    let plain = scalar(
        reg,
        &t.schema,
        "SELECT components::text AS v FROM tax_codes WHERE code = 'GST18'",
    )
    .await;
    assert!(!plain.contains("offset_account_number"), "{plain}");
    assert_eq!(posted_digest(reg, t, bill).await, digest);

    // A notified service is on reverse charge, intra-state or inter-state,
    // and from an unregistered supplier it stays inside the tax.
    let ordinary = c.service_18;
    for (label, kind, party, item, source, code) in [
        (
            "intra",
            DocumentKind::Bill,
            c.same_state,
            transport,
            TaxSource::Determined,
            Some("RCM18"),
        ),
        (
            "inter",
            DocumentKind::Bill,
            c.other_state,
            transport,
            TaxSource::Determined,
            Some("RCM-IGST18"),
        ),
        (
            "unregistered",
            DocumentKind::Bill,
            c.unregistered,
            transport,
            TaxSource::Determined,
            Some("RCM-IGST18"),
        ),
        (
            "ordinary",
            DocumentKind::Bill,
            c.same_state,
            ordinary,
            TaxSource::Determined,
            Some("GST18"),
        ),
        (
            "ordinary inter",
            DocumentKind::Bill,
            c.other_state,
            ordinary,
            TaxSource::Determined,
            Some("IGST18"),
        ),
        (
            "ordinary unregistered",
            DocumentKind::Bill,
            c.unregistered,
            ordinary,
            TaxSource::NotTaxable,
            None,
        ),
        (
            "sale",
            DocumentKind::Invoice,
            c.same_state,
            transport,
            TaxSource::Determined,
            Some("GST18"),
        ),
        (
            "sale inter",
            DocumentKind::Invoice,
            c.other_state,
            transport,
            TaxSource::Determined,
            Some("IGST18"),
        ),
        (
            "sale abroad",
            DocumentKind::Invoice,
            c.abroad,
            transport,
            TaxSource::Determined,
            Some("EXP0"),
        ),
    ] {
        let (got_source, got_code, line) = one_line(reg, t, kind, party, item).await;
        assert_eq!(got_source, source, "{label}");
        assert_eq!(got_code.as_deref(), code, "{label}");
        assert_eq!(
            record_text(&line, &["pack_version"]).as_deref(),
            Some("2026.4.0"),
            "{label}"
        );
    }
}

// ---------------------------------------------------------------------------
// Reverse charge (india-tax-depth slice 4)
// ---------------------------------------------------------------------------

/// Property 8: Reverse-charge posting balances. For any issued reverse-charge
/// bill, the journal balances, the control equals the supplier gross, each
/// self-assessed debit equals its RCM payable credit, and the void mirror nets
/// every account to zero.
///
/// Validates: Requirements 4.2, 4.5.
pub async fn p8_reverse_charge_posting_balances(reg: &DbRegistry, t: &Tenant) {
    activate_canonical_lane(reg, t).await;
    enable_determining_india(reg, t).await;
    let c = cast(reg, t).await;
    let transport = make_coded_service(reg, t, "GTA", "996511").await;
    let (same_state, other_state) = (c.same_state, c.other_state);

    // One to three freight lines, from a supplier in the home state (CGST and
    // SGST self-assessed) or another state (IGST self-assessed).
    let strategy = (
        any::<bool>(),
        proptest::collection::vec((1u32..=20, 1u64..=5_000_000), 1..=3),
    );
    check(
        100,
        strategy,
        |(inter_state, lines): (bool, Vec<(u32, u64)>)| async move {
            let party = if inter_state { other_state } else { same_state };
            let specs: Vec<DraftLineSpec> = lines
                .iter()
                .map(|(quantity, price)| {
                    let mut line = tline(Some(transport), None);
                    line.quantity = format!("{quantity}.00000000");
                    // A price to the paisa-hundredth: 4 decimal places.
                    line.unit_price = format!("{}.{:04}0000", price / 10_000, price % 10_000);
                    line
                })
                .collect();
            let (bill, version) = draft(reg, t, tdraft(t, DocumentKind::Bill, party, specs)).await;
            issue(reg, t, bill, version, None).await;

            let money = |text: String| -> Decimal { text.parse().expect("money") };
            let net_total = money(header_journal(reg, t, bill, "net_total").await);
            let tax_total = money(header_journal(reg, t, bill, "tax_total").await);
            let gross_total = money(header_journal(reg, t, bill, "gross_total").await);
            // The supplier is owed the net: no tax is theirs to collect.
            if tax_total != Decimal::ZERO || gross_total != net_total {
                return Err(format!(
                    "supplier totals: net {net_total} tax {tax_total} gross {gross_total}"
                ));
            }

            // The frozen tax rows say who charged the tax and where it was offset.
            let rows = typed_line_taxes(reg, t, bill).await;
            if rows.is_empty() {
                return Err("a reverse-charge bill froze no tax rows".into());
            }
            let self_assessed: Decimal = rows.iter().map(|r| r.tax_amount).sum();
            let (payables, inputs): (&[&str], &[&str]) = if inter_state {
                (&["2135"], &["1430"])
            } else {
                (&["2115", "2125"], &["1410", "1420"])
            };
            for row in &rows {
                if row.charge_basis != "REVERSE_CHARGE" {
                    return Err(format!("row charge basis {}", row.charge_basis));
                }
                if !payables.contains(&row.account_number.as_str()) {
                    return Err(format!("row payable account {}", row.account_number));
                }
                match row.offset_account_number.as_deref() {
                    Some(offset) if inputs.contains(&offset) => {}
                    other => return Err(format!("row offset account {other:?}")),
                }
            }

            // The issue journal balances, and its control line is the supplier
            // gross: accounts payable never holds the self-assessed tax.
            let journal_id = header_journal(reg, t, bill, "journal_id").await;
            let posted = journal_lines(reg, t, &journal_id).await;
            let debits: Decimal = posted.iter().map(|l| l.debit).sum();
            let credits: Decimal = posted.iter().map(|l| l.credit).sum();
            if debits != credits {
                return Err(format!("journal unbalanced: {debits} != {credits}"));
            }
            let control = &posted[0];
            if control.tax.is_some()
                || control.credit != gross_total
                || control.debit != Decimal::ZERO
            {
                return Err(format!(
                    "control {} dr {} cr {}, supplier gross {gross_total}",
                    control.account, control.debit, control.credit
                ));
            }

            // Each self-assessed component is one debit to the input side and one
            // equal credit to its reverse-charge payable.
            let mut pairs: BTreeMap<(i64, String), (Decimal, Decimal)> = BTreeMap::new();
            for line in posted.iter().filter(|l| l.tax.is_some()) {
                let tax = line.tax.as_ref().expect("tax");
                if tax["charge_basis"] != "REVERSE_CHARGE" || tax["reverses"] != false {
                    return Err(format!("tax line meta {tax}"));
                }
                let key = (
                    tax["line_seq"].as_i64().expect("line_seq"),
                    tax["component"].as_str().expect("component").to_string(),
                );
                let pair = pairs.entry(key).or_insert((Decimal::ZERO, Decimal::ZERO));
                match tax["direction"].as_str() {
                    Some("INPUT") if inputs.contains(&line.account.as_str()) => {
                        if line.credit != Decimal::ZERO {
                            return Err("the input side of a bill is a debit".into());
                        }
                        pair.0 += line.debit;
                    }
                    Some("OUTPUT") if payables.contains(&line.account.as_str()) => {
                        if line.debit != Decimal::ZERO {
                            return Err("the reverse-charge payable of a bill is a credit".into());
                        }
                        pair.1 += line.credit;
                    }
                    other => {
                        return Err(format!("tax line {other:?} on account {}", line.account));
                    }
                }
            }
            if pairs.len() != rows.len() {
                return Err(format!("{} pairs for {} tax rows", pairs.len(), rows.len()));
            }
            for ((seq, component), (debit, credit)) in &pairs {
                if debit != credit {
                    return Err(format!("line {seq} {component}: dr {debit} != cr {credit}"));
                }
            }
            let paired: Decimal = pairs.values().map(|(debit, _)| *debit).sum();
            if paired != self_assessed {
                return Err(format!("posted {paired}, frozen {self_assessed}"));
            }

            // Voiding mirrors every line: each account nets to zero.
            void_on(reg, t, bill, POST_DATE).await;
            let void_journal = header_journal(reg, t, bill, "void_journal_id").await;
            let mut net: BTreeMap<String, Decimal> = BTreeMap::new();
            for line in posted
                .iter()
                .chain(journal_lines(reg, t, &void_journal).await.iter())
            {
                *net.entry(line.account.clone()).or_insert(Decimal::ZERO) +=
                    line.debit - line.credit;
            }
            if let Some((account, left)) = net.iter().find(|(_, left)| **left != Decimal::ZERO) {
                return Err(format!(
                    "account {account} is left with {left} after the void"
                ));
            }
            Ok(())
        },
    );
}

/// Requirements 4.2, 4.4 and 4.8 by example: a freight bill of 1,000 from a
/// registered carrier owes the carrier 1,000 and the tax authority 180; a bill
/// mixing reverse-charge freight with a supplier-charged line is refused at
/// issue; and a debit note against the reverse-charge bill mirrors the
/// self-assessment without touching accounts payable for the tax.
pub async fn a_reverse_charge_bill_owes_the_supplier_the_net_only(reg: &DbRegistry, t: &Tenant) {
    activate_canonical_lane(reg, t).await;
    enable_determining_india(reg, t).await;
    let c = cast(reg, t).await;
    let transport = make_coded_service(reg, t, "GTA", "996511").await;

    let (bill, version) = draft(
        reg,
        t,
        tdraft(
            t,
            DocumentKind::Bill,
            c.same_state,
            vec![tline(Some(transport), None)],
        ),
    )
    .await;
    issue(reg, t, bill, version, None).await;
    assert_eq!(header_journal(reg, t, bill, "net_total").await, "1000.0000");
    assert_eq!(header_journal(reg, t, bill, "tax_total").await, "0.0000");
    assert_eq!(
        header_journal(reg, t, bill, "gross_total").await,
        "1000.0000"
    );
    let journal_id = header_journal(reg, t, bill, "journal_id").await;
    let shape: Vec<(String, String, String)> = journal_lines(reg, t, &journal_id)
        .await
        .iter()
        .filter(|l| l.tax.is_some())
        .map(|l| (l.account.clone(), l.debit.to_string(), l.credit.to_string()))
        .collect();
    assert_eq!(
        shape,
        [
            (
                "1410".to_string(),
                "90.0000".to_string(),
                "0.0000".to_string()
            ),
            (
                "2115".to_string(),
                "0.0000".to_string(),
                "90.0000".to_string()
            ),
            (
                "1420".to_string(),
                "90.0000".to_string(),
                "0.0000".to_string()
            ),
            (
                "2125".to_string(),
                "0.0000".to_string(),
                "90.0000".to_string()
            ),
        ]
    );
    // The open payable is what the carrier is owed.
    let open = scalar(
        reg,
        &t.schema,
        &format!(
            "SELECT COALESCE(SUM(original_amount), 0)::text AS v FROM ap_open_items \
             WHERE origin_header_id = '{bill}'"
        ),
    )
    .await;
    assert_eq!(open, "1000.0000");

    // Freight on reverse charge beside a supplier-charged service: refused.
    let (mixed, mixed_version) = draft(
        reg,
        t,
        tdraft(
            t,
            DocumentKind::Bill,
            c.same_state,
            vec![
                tline(Some(transport), None),
                tline(Some(c.service_18), None),
            ],
        ),
    )
    .await;
    let reason = try_issue(reg, t, mixed, mixed_version)
        .await
        .expect_err("a mixed bill is refused");
    assert!(reason.contains("reverse_charge_mixed"), "{reason}");
}

/// Tasks 4.1, 4.2 and the registration half of requirement 4.4: a person says
/// on the draft that the recipient pays the tax, with a reason; the answer
/// replaces the pack rules' in both directions, stays readable beside the
/// rule's, is frozen with the issued document and noted in the audit trail,
/// and is refused without a reason or on a pack version with no such rules.
pub async fn a_person_overrides_reverse_charge_with_a_reason(reg: &DbRegistry, t: &Tenant) {
    activate_canonical_lane(reg, t).await;
    enable_determining_india(reg, t).await;
    let c = cast(reg, t).await;
    let transport = make_coded_service(reg, t, "GTA", "996511").await;
    let stated = |value: bool, reason: Option<&str>| TaxInputsSpec {
        reverse_charge: Some(Some(ReverseChargeSpec {
            value,
            reason: reason.map(str::to_string),
        })),
        ..TaxInputsSpec::default()
    };
    let bill_with = |inputs: TaxInputsSpec, party: Uuid, item: Uuid| {
        let mut spec = tdraft(t, DocumentKind::Bill, party, vec![tline(Some(item), None)]);
        spec.tax.inputs = inputs;
        spec
    };

    // Without a reason of ten characters nothing is saved.
    for reason in [None, Some("short"), Some("   nine ch   ")] {
        assert_eq!(
            draft_refusal(
                reg,
                t,
                bill_with(stated(true, reason), c.same_state, c.service_18)
            )
            .await,
            "reverse_charge_reason_required"
        );
    }

    // No rule names this service, so the supplier would charge the tax; the
    // person knows the supplier is on reverse charge.
    let why = "The supplier's invoice says reverse charge applies";
    let (bill, version) = draft(
        reg,
        t,
        bill_with(stated(true, Some(why)), c.same_state, c.service_18),
    )
    .await;
    let line = typed_lines(reg, t, bill).await.remove(0);
    assert_eq!(line.tax_code.as_deref(), Some("RCM18"));
    assert_eq!(source_of(&line), TaxSource::Determined);
    let record = line.tax_determination.clone().expect("record");
    assert_eq!(record["reverse_charge"], serde_json::json!(true));
    assert_eq!(record["reverse_charge_source"], serde_json::json!("person"));
    assert_eq!(record["reverse_charge_by_rule"], serde_json::json!(false));
    let (calc, view) = preview_of(reg, t, bill).await;
    assert_eq!(calc.gross_total, Decimal::from(1000));
    assert_eq!(calc.self_assessed_total, Decimal::from(180));
    assert_eq!(
        view.header["reverse_charge_override"],
        serde_json::json!({"value": true, "reason": why, "set_by": "USER"})
    );
    let note = audit_note_of(
        reg,
        t,
        "commercial.document.draft",
        &format!("tax_determination:{bill}"),
    )
    .await
    .expect("the override is audited");
    assert!(
        note.as_array().expect("entries").iter().any(|e| {
            e["header"] == "reverse_charge"
                && e["value"] == serde_json::json!(true)
                && e["reason"] == why
        }),
        "{note}"
    );
    // The issue determines again with the same answer and freezes it.
    issue(reg, t, bill, version, None).await;
    assert_eq!(
        header_journal(reg, t, bill, "gross_total").await,
        "1000.0000"
    );
    let snapshot = issued_snapshot(reg, t, bill).await;
    assert_eq!(
        snapshot["lines"][0]["tax_determination"]["reverse_charge_source"],
        serde_json::json!("person")
    );
    assert_eq!(
        header_detail(reg, t, bill).await["tax"]["reverse_charge"]["reason"],
        serde_json::json!(why)
    );

    // The other way round: a notified service whose supplier charges the tax.
    let (charged, version) = draft(
        reg,
        t,
        bill_with(
            stated(false, Some("The carrier opted to charge GST itself")),
            c.same_state,
            transport,
        ),
    )
    .await;
    assert_eq!(
        typed_lines(reg, t, charged).await[0].tax_code.as_deref(),
        Some("GST18")
    );
    // Removing the answer brings the rule's back on the saved lines.
    let mut update = header_update(charged, version);
    update.tax.inputs = TaxInputsSpec::cleared();
    update_draft(reg, t, update).await;
    assert_eq!(
        typed_lines(reg, t, charged).await[0].tax_code.as_deref(),
        Some("RCM18")
    );
    assert!(preview_of(reg, t, charged).await.1.header["reverse_charge_override"].is_null());

    // A purchase from an unregistered supplier is outside GST until the person
    // says the recipient pays.
    let (outside, _) = draft(
        reg,
        t,
        bill_with(TaxInputsSpec::default(), c.unregistered, c.service_18),
    )
    .await;
    assert_eq!(
        source_of(&typed_lines(reg, t, outside).await[0]),
        TaxSource::NotTaxable
    );
    let (inside, _) = draft(
        reg,
        t,
        bill_with(stated(true, Some(why)), c.unregistered, c.service_18),
    )
    .await;
    assert_eq!(
        typed_lines(reg, t, inside).await[0].tax_code.as_deref(),
        Some("RCM-IGST18")
    );

    // A bill that mixes the two is refused when it is registered, before it
    // could reach the issue.
    let (mixed, _) = draft(
        reg,
        t,
        tdraft(
            t,
            DocumentKind::Bill,
            c.same_state,
            vec![
                tline(Some(transport), None),
                tline(Some(c.service_18), None),
            ],
        ),
    )
    .await;
    let reason = register_bill(reg, t, mixed, "MIXED-1")
        .await
        .expect_err("a mixed bill is not registered");
    assert!(reason.contains("reverse_charge_mixed"), "{reason}");
}

/// The other half of requirement 4.7: a registration pinned to a version with
/// no reverse-charge rules behaves as before, so a person's answer is refused
/// by name instead of being dropped.
pub async fn an_older_pack_refuses_a_reverse_charge_answer(reg: &DbRegistry, t: &Tenant) {
    enable_on_previous_revision(reg, t, &india_before_depth(), "IN", HOME_GSTIN).await;
    let mut spec = tdraft(
        t,
        DocumentKind::Bill,
        t.party_id,
        vec![tline(Some(t.item_a), None)],
    );
    spec.tax.inputs.reverse_charge = Some(Some(ReverseChargeSpec {
        value: true,
        reason: Some("A long enough reason".into()),
    }));
    assert_eq!(
        draft_refusal(reg, t, spec).await,
        "reverse_charge_requires_pack_upgrade"
    );
}

// ---------------------------------------------------------------------------
// Expense claims
// ---------------------------------------------------------------------------

/// An invoice of a supplier in Haryana, dated the day every claim is.
pub fn invoice_of(number: &str) -> SupplierInvoice {
    SupplierInvoice {
        gstin: gstin_in("06"),
        number: number.into(),
        date: date(POST_DATE).naive(),
    }
}

/// One claim line paid by the employee, tax included, on a supplier's invoice.
pub fn claimed(
    amount: Decimal,
    tax_code: Option<&str>,
    purchase: &PurchaseFacts,
    invoice: Option<&SupplierInvoice>,
) -> ClaimLineSpec {
    ClaimLineSpec {
        description: "Taxi and lunch".into(),
        expense_date: date(POST_DATE),
        category: "TRAVEL".into(),
        paid_by: PaidBy::Personal,
        amount: Some(core_lib::render::format_money(&amount)),
        quantity: None,
        rate_kind: None,
        account_id: None,
        tax_code: tax_code.map(str::to_string),
        purchase: purchase.clone(),
        supplier_invoice: invoice.cloned(),
    }
}

/// Make the tenant's party an employee who can be reimbursed.
pub async fn employ(reg: &DbRegistry, t: &Tenant) {
    exec(
        reg,
        &t.schema,
        &format!(
            "INSERT INTO party_roles (party_role_id, entity_id, party_id, role, opened_command_id) \
             VALUES ('{}', '{}', '{}', 'PAYEE', '{}')",
            Uuid::new_v4(),
            t.ctx.entity_id(),
            t.party_id,
            Uuid::new_v4()
        ),
    )
    .await;
}

pub async fn register_claim(
    reg: &DbRegistry,
    t: &Tenant,
    lines: Vec<ClaimLineSpec>,
) -> Result<Uuid, String> {
    let spec = RegisterClaim {
        employee_party_id: t.party_id,
        book_id: t.book_id,
        claim_reference: key("CLAIM"),
        report_date: date(POST_DATE),
        currency: "INR".into(),
        card_party_id: None,
        beneficiary_id: None,
        received_channel: "API".into(),
        memo: None,
        lines,
        receipts: vec![],
    };
    let done = ended(
        expenses::register_claim(reg, &t.ctx, &key("claim"), spec).await,
        |e| e.reason().to_string(),
    )?;
    Ok(id_of_text(&done["claim"]["claim_id"]))
}

fn id_of_text(v: &Json) -> Uuid {
    v.as_str().expect("an id").parse().expect("uuid")
}

/// Submit, approve and post a claim, and return the employee's bill.
pub async fn post_claim(reg: &DbRegistry, t: &Tenant, claim_id: Uuid) -> Result<Uuid, String> {
    let why = |e: &core_lib::finance::expenses::ExpenseError| e.reason().to_string();
    let on = date(POST_DATE);
    let submit = SubmitClaim {
        claim_id,
        policy_set_name: core_lib::finance::workflow::policy::DEFAULT_SET_NAME.into(),
        accounting_date: on,
    };
    let done = expenses::submit_claim(reg, &t.ctx, &key("submit"), submit).await;
    let done = ended(done, why)?;
    let header = id_of_text(&done["claim"]["employee_header_id"]);
    let approve = DecideClaim {
        claim_id,
        decision: "APPROVE".into(),
        reason: None,
    };
    let done = expenses::decide_claim(reg, &t.ctx, &key("approve"), approve).await;
    ended(done, why)?;
    let post = PostClaim {
        claim_id,
        book_id: t.book_id,
        accounting_date: on,
        expected_version: header_version(reg, t, header).await,
    };
    let done = expenses::post_claim(reg, &t.ctx, &key("post"), post).await;
    ended(done, why)?;
    Ok(header)
}
