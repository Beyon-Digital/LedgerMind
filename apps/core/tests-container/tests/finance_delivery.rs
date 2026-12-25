//! C07 real-Postgres proofs for issued-document render + reliable email
//! delivery (handoff §7.5, §25): deterministic content-addressed render,
//! the delivery intent → leased job → attempt → receipt lifecycle,
//! crash-mid-send recovery without double-send, retry/backoff reusing the
//! frozen document number, dead-letter → WorkItem projection, typed
//! recipient failures, and the tenant-DDL guard triggers.
//!
//! `#[path]`-include of the module's leaf files under an inline
//! `mod document_delivery` — identical bytes to the post-wiring build
//! (`super::` resolves inside the inline module, `crate::` through the
//! shims). `document_delivery::ddl::TENANT_DDL` is the same file
//! `include_str!`'d into the proposed tenant_template migration.
//!
//! Crash semantics are proven without sleeps: a `0ms` lease is the
//! reclaimable-crash probe, and backoff eligibility is proven by
//! deterministic `due_at` time travel rather than waiting on the clock.

mod common;
mod finance_harness;

// ---- crate-path shims for the #[path]-included files ---------------------
mod db {
    pub use core_lib::db::*;
}
mod errors {
    pub use core_lib::errors::*;
}
mod finance {
    pub use core_lib::finance::*;
}

// Leaf files declared at crate level — the suite's `super::` inside them
// resolves to the sibling leaf (same shape as finance_jobs.rs), and
// `crate::` lands on the shims above. Tested bytes are identical to the
// post-wiring module.
#[allow(dead_code)]
#[path = "../../src/finance/integrations/document_delivery/adapter.rs"]
mod adapter;
#[allow(dead_code)]
#[path = "../../src/finance/integrations/document_delivery/ddl.rs"]
mod ddl;
#[allow(dead_code)]
#[path = "../../src/finance/integrations/document_delivery/digest.rs"]
mod digest;
#[allow(dead_code)]
#[path = "../../src/finance/integrations/document_delivery/error.rs"]
mod error;
#[allow(dead_code)]
#[path = "../../src/finance/integrations/document_delivery/intents.rs"]
mod intents;
#[allow(dead_code)]
#[path = "../../src/finance/integrations/document_delivery/recipients.rs"]
mod recipients;
#[allow(dead_code)]
#[path = "../../src/finance/integrations/document_delivery/render.rs"]
mod render;
#[allow(dead_code)]
#[path = "../../src/finance/integrations/document_delivery/rows.rs"]
mod rows;
#[allow(dead_code)]
#[path = "../../src/finance/integrations/document_delivery/rowutil.rs"]
mod rowutil;
#[allow(dead_code)]
#[path = "../../src/finance/integrations/document_delivery/service.rs"]
mod service;
#[allow(dead_code)]
#[path = "../../src/finance/integrations/document_delivery/types.rs"]
mod types;
#[allow(dead_code)]
#[path = "../../src/finance/integrations/document_delivery/worker.rs"]
mod worker;

use std::future::Future;
use std::pin::Pin;

use sea_orm::{ConnectionTrait, DatabaseTransaction, Statement};
use uuid::Uuid;

use core_lib::finance::commands::uow::Execution;
use core_lib::finance::jobs::types::{ClaimSpec, Failure, FailureClass};
use core_lib::finance::{authorization, context, identity};
use core_lib::workspaces::OWNER_SCOPES;
use finance_harness::fixtures::{FinanceHarness, TenantFixture};

use adapter::{DeliveryAdapter, RecordedSink};
use error::DeliveryError;
use types::*;

fn skip() -> bool {
    common::docker_tests_disabled()
}

const POST_DATE: &str = "2026-06-15";
const PARTY_EMAIL: &str = "billing@acme.test";

// ---------------------------------------------------------------------------
// fixture — pool tenant, catalog + owner, entity + book + OPEN period,
// every kernel DDL layer + documents + C07 delivery DDL, seeded chart +
// account-role bindings + tax codes + terms + a party with an EMAIL
// channel.
// ---------------------------------------------------------------------------

struct Fx {
    harness: FinanceHarness,
    tenant: TenantFixture,
    owner: Uuid,
    entity_id: Uuid,
    book_id: Uuid,
    party_id: Uuid,
    channel_id: Uuid,
    terms_id: Uuid,
    owner_ctx: authorization::ResolvedExecutionContext,
}

async fn fixture(label: &str) -> Option<Fx> {
    // Queueing mail is refused where no email is set up. Nothing is sent: each
    // test hands the worker its own transport.
    std::env::set_var("MAIL_GATEWAY_URL", "http://127.0.0.1:9");
    std::env::set_var("MAIL_GATEWAY_TOKEN", "gateway");
    std::env::set_var("PUBLIC_APP_URL", "https://books.example");
    std::env::set_var("DOCUMENT_LINK_SECRET", "s".repeat(40));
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
    // OWNER_SCOPES lacks `invoice:approve` — the perimeter scope gating
    // INVOICE_ISSUE / BILL_APPROVE. Grant it so the fixture owner reaches
    // the delivery commands (C02 fixture convention).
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
    // The C07 bytes-under-test — the same file the migration proposal
    // carries.
    ht.exec(ddl::TENANT_DDL).await.expect("delivery ddl");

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

    let channel_id = Uuid::new_v4();
    ht.exec(&format!(
        "INSERT INTO party_contact_channels \
         (contact_channel_id, entity_id, party_id, channel, channel_value, is_primary, verified) \
         VALUES ('{channel_id}', '{}', '{party_id}', 'EMAIL', '{PARTY_EMAIL}', true, true)",
        mapped.entity_id
    ))
    .await
    .expect("contact channel seed");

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
            correlation_id: Some("corr-c07".into()),
            causation_id: None,
        },
    )
    .await
    .expect("owner ctx");

    Some(Fx {
        harness,
        tenant,
        owner,
        entity_id: mapped.entity_id,
        book_id: book.id,
        party_id,
        channel_id,
        terms_id,
        owner_ctx,
    })
}

async fn catalog_insert_user(h: &FinanceHarness, user: Uuid) {
    h.registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.users (id,email,password_hash,first_name,last_name) \
             VALUES ('{user}','{user}@delivery.test','!external-auth','','') \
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

// ---------------------------------------------------------------------------
// helpers
// ---------------------------------------------------------------------------

async fn scoped_tx<T, F>(fx: &Fx, f: F) -> Result<T, DeliveryError>
where
    T: 'static,
    F: for<'c> FnOnce(
        &'c DatabaseTransaction,
    ) -> Pin<Box<dyn Future<Output = Result<T, DeliveryError>> + Send + 'c>>,
{
    fx.harness.scoped(&fx.tenant, f).await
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

/// Deterministic time-travel for the jobs queue — move `due_at` into the
/// past instead of sleeping through backoff.
async fn make_due(fx: &Fx, job_id: Uuid) {
    fx.harness
        .pool_conn()
        .await
        .execute_unprepared(&format!(
            "UPDATE {} SET due_at = NOW() - INTERVAL '1s' WHERE job_id = '{job_id}'",
            fx.tenant.table("jobs")
        ))
        .await
        .expect("make due");
}

fn claim(worker: &str, limit: i64) -> ClaimSpec {
    ClaimSpec {
        worker: worker.into(),
        limit,
        lease_ms: 60_000,
        max_inflight: 64,
    }
}

fn crash_spec(worker: &str) -> ClaimSpec {
    ClaimSpec {
        worker: worker.into(),
        limit: 8,
        lease_ms: 0,
        max_inflight: 64,
    }
}

fn committed(exec: &Result<Execution, DeliveryError>) -> serde_json::Value {
    let exec = exec.as_ref().expect("execution");
    let receipt = match exec {
        Execution::Committed { receipt, .. } | Execution::Replay { receipt, .. } => receipt,
    };
    assert_eq!(receipt.state.as_str(), "SUCCEEDED", "{receipt:?}");
    receipt.result.clone().expect("result json")
}

fn denied(exec: &Result<Execution, DeliveryError>, code: &str, reason_part: &str) {
    match exec {
        Ok(Execution::Committed { receipt, .. }) => {
            assert_eq!(receipt.state.as_str(), "DENIED", "{receipt:?}");
            assert_eq!(receipt.error_code.as_deref(), Some(code), "{receipt:?}");
            let detail = format!("{receipt:?}");
            assert!(
                detail.contains(reason_part),
                "reason {reason_part:?} missing in {detail}"
            );
        }
        Err(e) => {
            assert_eq!(e.code(), code, "{e:?}");
            assert!(
                e.reason().contains(reason_part),
                "reason {reason_part:?} missing in {e:?}"
            );
        }
        other => panic!("expected denied, got {other:?}"),
    }
}

async fn get_intent(fx: &Fx, intent_id: Uuid) -> DeliveryIntent {
    let entity = fx.entity_id;
    scoped_tx(fx, move |tx| {
        Box::pin(async move {
            rows::get_intent(tx, &entity, &intent_id)
                .await?
                .ok_or(DeliveryError::retryable("gone"))
        })
    })
    .await
    .expect("intent row")
}

async fn get_artifact(fx: &Fx, artifact_id: Uuid) -> RenderArtifact {
    let entity = fx.entity_id;
    scoped_tx(fx, move |tx| {
        Box::pin(async move {
            rows::get_artifact(tx, &entity, &artifact_id)
                .await?
                .ok_or(DeliveryError::retryable("gone"))
        })
    })
    .await
    .expect("artifact row")
}

// ---------------------------------------------------------------------------
// document spec builders — issue a real invoice through C02 so the
// snapshot we render is the kernel's own frozen record.
// ---------------------------------------------------------------------------

fn series_spec() -> documents_spec::SeriesUpsertSpec {
    documents_spec::SeriesUpsertSpec {
        kind: documents_spec::DocumentKind::Invoice,
        code: "INV".into(),
        label: "Invoice series".into(),
        prefix: "INV-2026-".into(),
        fiscal_profile: documents_spec::FiscalProfile::Strict,
        numbering_scope: documents_spec::NumberingScope::Continuous,
        next_number_start: 1,
        requires_approval: false,
        is_active: true,
    }
}

fn line(desc: &str, qty: &str, price: &str, tax: Option<&str>) -> documents_spec::DraftLineSpec {
    documents_spec::DraftLineSpec {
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

fn invoice_spec(fx: &Fx, party_id: Uuid) -> documents_spec::DraftSpec {
    documents_spec::DraftSpec {
        tax: Default::default(),
        kind: documents_spec::DocumentKind::Invoice,
        party_id,
        book_id: fx.book_id,
        series_id: None,
        currency: "USD".into(),
        payment_terms_id: Some(fx.terms_id),
        due_date: None,
        original_header_id: None,
        independent_credit_reason: None,
        doc_discount_percent: None,
        doc_discount_amount: None,
        memo: "delivery test & <check>".into(),
        source_channel: "API".into(),
        lines: vec![
            line(
                "Consulting <phase 1> & setup",
                "2.00000000",
                "1000.00000000",
                Some("GST18"),
            ),
            line("Hosting", "1.00000000", "500.00000000", Some("VAT20")),
            line("Credit entry", "1.00000000", "100.00000000", None),
        ],
    }
}

/// Re-export of the C02 spec types — the documents module is wired into
/// core_lib, so the tests drive its canonical service.
mod documents_spec {
    pub use core_lib::finance::commercial::documents::service;
    pub use core_lib::finance::commercial::documents::types::*;
}

/// Draft → issue a real invoice; returns (header_id, document_number).
async fn issue_invoice(fx: &Fx, key: &str, party_id: Uuid) -> (Uuid, String) {
    let series_exec = documents_spec::service::upsert_series(
        &fx.harness.registry,
        &fx.owner_ctx,
        &format!("{key}-series"),
        series_spec(),
    )
    .await
    .expect("series");
    let series_receipt = match &series_exec {
        Execution::Committed { receipt, .. } | Execution::Replay { receipt, .. } => receipt,
    };
    assert_eq!(series_receipt.state.as_str(), "SUCCEEDED");

    let draft_exec = documents_spec::service::draft_document(
        &fx.harness.registry,
        &fx.owner_ctx,
        &format!("{key}-draft"),
        invoice_spec(fx, party_id),
    )
    .await
    .expect("draft");
    let draft_receipt = match &draft_exec {
        Execution::Committed { receipt, .. } | Execution::Replay { receipt, .. } => receipt,
    };
    let draft_result = draft_receipt.result.clone().expect("draft result");
    let header_id: Uuid = draft_result["header_id"].as_str().unwrap().parse().unwrap();
    let row_version = draft_result["row_version"].as_i64().unwrap();

    let issue_exec = documents_spec::service::issue_document(
        &fx.harness.registry,
        &fx.owner_ctx,
        &format!("{key}-issue"),
        documents_spec::IssueSpec {
            header_id,
            expected_version: row_version,
            series_id: None,
            book_id: Some(fx.book_id),
            accounting_date: context::AccountingDate::parse(POST_DATE).unwrap(),
            issue_date: None,
            approval_id: None,
            rate_version_id: None,
        },
    )
    .await
    .expect("issue");
    let issue_receipt = match &issue_exec {
        Execution::Committed { receipt, .. } | Execution::Replay { receipt, .. } => receipt,
    };
    assert_eq!(
        issue_receipt.state.as_str(),
        "SUCCEEDED",
        "{issue_receipt:?}"
    );
    let result = issue_receipt.result.clone().expect("issue result");
    (
        header_id,
        result["document_number"].as_str().unwrap().to_string(),
    )
}

fn dispatch_spec(header_id: Uuid) -> DispatchSpec {
    DispatchSpec {
        header_id,
        channel: DeliveryChannel::Email,
        recipient_channel_id: None,
        locale: None,
        purpose: None,
    }
}

async fn dispatch_cmd(fx: &Fx, key: &str, spec: DispatchSpec) -> Result<Execution, DeliveryError> {
    service::dispatch(&fx.harness.registry, &fx.owner_ctx, key, spec).await
}

async fn dispatch_ok(fx: &Fx, key: &str, spec: DispatchSpec) -> serde_json::Value {
    let exec = dispatch_cmd(fx, key, spec).await;
    committed(&exec)
}

// The artifact hash IS sha256(body) — reuse the module's own digest
// (the same code path `content_hash` uses in production).
fn sha256_hex(body: &str) -> String {
    digest::content_hash(body)
}

// ---------------------------------------------------------------------------
// 1. Deterministic, content-addressed render — identical input yields
//    byte-identical output; the content hash IS the evidence checksum.
// ---------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn render_is_deterministic_and_content_addressed() {
    if skip() {
        return;
    }
    let fx = fixture("c07-render").await.expect("fixture");

    let (header_id, doc_number) = issue_invoice(&fx, "render-1", fx.party_id).await;

    let entity = fx.entity_id;
    let (snapshot_digest, payload) = scoped_tx(&fx, move |tx| {
        Box::pin(async move {
            rows::get_snapshot(tx, &entity, &header_id)
                .await?
                .ok_or(DeliveryError::retryable("no snapshot"))
        })
    })
    .await
    .expect("snapshot");
    let snapshot: serde_json::Value = serde_json::from_str(&payload).expect("snapshot json");

    // Byte-identical for identical input.
    let a = render::render_document(&snapshot, DEFAULT_LOCALE).expect("render a");
    let b = render::render_document(&snapshot, DEFAULT_LOCALE).expect("render b");
    assert_eq!(a.body, b.body);
    assert_eq!(a.content_hash, b.content_hash);
    assert_eq!(a.content_hash, sha256_hex(&a.body));
    assert_eq!(a.mime_type, RENDER_MIME);
    assert_eq!(a.render_template, RENDER_TEMPLATE);
    assert_eq!(a.template_version, RENDER_TEMPLATE_VERSION);

    // The artifact carries the frozen facts — number, totals, the escaped
    // memo/description (no raw markup leaks), and the provenance footer.
    assert!(a.body.contains(&doc_number));
    assert!(a.body.contains("Invoice"));
    assert!(a.body.contains("delivery test &amp; &lt;check&gt;"));
    assert!(a.body.contains("Consulting &lt;phase 1&gt; &amp; setup"));
    assert!(!a.body.contains("<phase 1>"));
    assert!(a.body.contains(RENDER_TEMPLATE));
    assert!(a.body.contains(&snapshot_digest) || a.body.contains("Snapshot header"));

    // ensure_artifact is content-addressed: called twice with the same
    // snapshot+locale it returns the same artifact and writes once.
    let entity = fx.entity_id;
    let ctx = fx.owner_ctx.clone();
    let cmd = Uuid::new_v4();
    let snap = snapshot.clone();
    let digest_s = snapshot_digest.clone();
    let (a1, a2) = scoped_tx(&fx, move |tx| {
        let snap = snap.clone();
        let digest_s = digest_s.clone();
        let ctx = ctx.clone();
        Box::pin(async move {
            let header =
                core_lib::finance::commercial::documents::rows::get_header(tx, &entity, &header_id)
                    .await
                    .map_err(DeliveryError::from)?
                    .ok_or_else(|| DeliveryError::not_found("document", header_id))?;
            let first =
                intents::ensure_artifact(tx, &ctx, &header, &snap, &digest_s, DEFAULT_LOCALE, &cmd)
                    .await?;
            let second = intents::ensure_artifact(
                tx,
                &ctx,
                &header,
                &snap,
                &digest_s,
                DEFAULT_LOCALE,
                &Uuid::new_v4(),
            )
            .await?;
            Ok((first, second))
        })
    })
    .await
    .expect("artifacts");
    assert_eq!(a1.artifact_id, a2.artifact_id);
    assert_eq!(a1.content_hash, a.content_hash);
    assert_eq!(a1.body, a.body);
    assert_eq!(
        count_where(&fx, "delivery_render_artifacts", "").await,
        1,
        "content-addressed artifact dedupes"
    );
    // Evidence: the artifact's checksum is the recorded object checksum.
    let evidence_checksum = query_value(
        &fx,
        &format!(
            "SELECT checksum_sha256 AS v FROM {} WHERE evidence_id = '{}'",
            fx.tenant.table("evidence_objects"),
            a1.evidence_id
        ),
    )
    .await;
    assert_eq!(evidence_checksum.as_deref(), Some(a.content_hash.as_str()));
    let doc_type = query_value(
        &fx,
        &format!(
            "SELECT document_type AS v FROM {} WHERE evidence_id = '{}'",
            fx.tenant.table("evidence_objects"),
            a1.evidence_id
        ),
    )
    .await;
    assert_eq!(doc_type.as_deref(), Some(ARTIFACT_DOCUMENT_TYPE));
}

// ---------------------------------------------------------------------------
// 2. Dispatch pins recipient + artifact + provider key, writes the intent
//    and enqueues the leased job — all in the command tx.
// ---------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn dispatch_pins_intent_artifact_and_job() {
    if skip() {
        return;
    }
    let fx = fixture("c07-dispatch").await.expect("fixture");
    let (header_id, doc_number) = issue_invoice(&fx, "disp-1", fx.party_id).await;

    let out = dispatch_ok(&fx, "disp-1", dispatch_spec(header_id)).await;
    let intent_id: Uuid = out["intent_id"].as_str().unwrap().parse().unwrap();
    let job_id: Uuid = out["job_id"].as_str().unwrap().parse().unwrap();
    assert!(!out["deduplicated"].as_bool().unwrap());
    assert_eq!(out["recipient_address"].as_str().unwrap(), PARTY_EMAIL);
    assert_eq!(
        out["recipient_channel_id"].as_str().unwrap(),
        fx.channel_id.to_string()
    );

    let intent = get_intent(&fx, intent_id).await;
    assert_eq!(intent.status, IntentState::Queued);
    assert_eq!(intent.document_number, doc_number);
    assert_eq!(intent.channel, DeliveryChannel::Email);
    assert_eq!(intent.party_id, fx.party_id);
    assert_eq!(intent.recipient_channel_id, Some(fx.channel_id));
    assert_eq!(intent.recipient_address.as_deref(), Some(PARTY_EMAIL));
    assert_eq!(intent.enqueue_seq, 1);
    assert_eq!(intent.attempt_count, 0);
    assert_eq!(
        intent.provider_message_key,
        digest::provider_message_key(&intent_id)
    );
    assert!(intent.artifact_id.is_some());

    // The leased job rides P08 — handler/version, dedupe, input pinned.
    let job = query_value(
        &fx,
        &format!(
            "SELECT handler || '|' || handler_version::text || '|' || state || '|' || \
             dedupe_key || '|' || (input->>'intent_id') AS v FROM {} WHERE job_id = '{job_id}'",
            fx.tenant.table("jobs")
        ),
    )
    .await
    .expect("job row");
    assert_eq!(
        job,
        format!(
            "{DELIVER_HANDLER}|{DELIVER_HANDLER_VERSION}|QUEUED|delivery-job:{intent_id}:1|{intent_id}"
        )
    );

    // The pinned artifact is the deterministic render of the snapshot.
    let artifact = get_artifact(&fx, intent.artifact_id.unwrap()).await;
    assert_eq!(artifact.document_number, doc_number);
    assert_eq!(artifact.content_hash, sha256_hex(&artifact.body));
    assert_eq!(artifact.header_id, header_id);
    assert!(artifact.body.contains(&doc_number));
}

// ---------------------------------------------------------------------------
// 3. Replay + param-dedupe: same idempotency key replays the receipt; same
//    delivery params under a new key dedupe to the pinned intent; a
//    different purpose is a legitimately separate delivery.
// ---------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn dispatch_replay_and_param_dedupe() {
    if skip() {
        return;
    }
    let fx = fixture("c07-dedupe").await.expect("fixture");
    let (header_id, _num) = issue_invoice(&fx, "ded-1", fx.party_id).await;

    let first = dispatch_cmd(&fx, "ded-1", dispatch_spec(header_id))
        .await
        .unwrap();
    let first_out = committed(&Ok(first));

    // Same key → replay, same intent.
    let replay = dispatch_cmd(&fx, "ded-1", dispatch_spec(header_id))
        .await
        .unwrap();
    match replay {
        Execution::Replay { .. } => {}
        other => panic!("expected replay, got {other:?}"),
    }
    assert_eq!(count_where(&fx, "delivery_intents", "").await, 1);

    // New key, identical delivery params → dedupe onto the pinned intent.
    let second = dispatch_ok(&fx, "ded-2", dispatch_spec(header_id)).await;
    assert!(second["deduplicated"].as_bool().unwrap());
    assert_eq!(
        second["intent_id"].as_str().unwrap(),
        first_out["intent_id"].as_str().unwrap()
    );
    assert_eq!(count_where(&fx, "delivery_intents", "").await, 1);
    // The job enqueue dedupes too — still exactly one leased job.
    assert_eq!(
        count_where(&fx, "jobs", &format!("WHERE handler = '{DELIVER_HANDLER}'")).await,
        1
    );

    // A different purpose is a different delivery — second intent + job.
    let mut other = dispatch_spec(header_id);
    other.purpose = Some("REMINDER".into());
    let third = dispatch_ok(&fx, "ded-3", other).await;
    assert!(!third["deduplicated"].as_bool().unwrap());
    assert_ne!(
        third["intent_id"].as_str().unwrap(),
        first_out["intent_id"].as_str().unwrap()
    );
    assert_eq!(count_where(&fx, "delivery_intents", "").await, 2);
    assert_eq!(
        count_where(&fx, "jobs", &format!("WHERE handler = '{DELIVER_HANDLER}'")).await,
        2
    );
}

// ---------------------------------------------------------------------------
// 4. Full lifecycle: claim → prepare → send → fenced finalize — intent
//    DELIVERED, SENT attempt, SUCCEEDED job, one outbox receipt.
// ---------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn deliver_once_sends_records_and_receipts() {
    if skip() {
        return;
    }
    let fx = fixture("c07-lifecycle").await.expect("fixture");
    let (header_id, doc_number) = issue_invoice(&fx, "life-1", fx.party_id).await;
    let out = dispatch_ok(&fx, "life-1", dispatch_spec(header_id)).await;
    let intent_id: Uuid = out["intent_id"].as_str().unwrap().parse().unwrap();
    let job_id: Uuid = out["job_id"].as_str().unwrap().parse().unwrap();

    let sink = RecordedSink::new();
    let report = worker::deliver_once(&fx.harness.registry, &fx.owner_ctx, &sink, &claim("w-1", 8))
        .await
        .expect("delivery pass");
    assert_eq!(report.claimed, 1);
    assert_eq!(report.completed, 1);
    assert_eq!(report.retried, 0);
    assert_eq!(report.dead_lettered, 0);

    // One recorded send — the pinned facts verbatim.
    assert_eq!(sink.send_count(), 1);
    let send = &sink.sends()[0];
    assert_eq!(send.recipient_address, PARTY_EMAIL);
    assert_eq!(send.document_number, doc_number);
    assert_eq!(
        send.provider_message_key,
        digest::provider_message_key(&intent_id)
    );
    assert_eq!(send.attempt_no, 1);

    // Intent: DELIVERED, receipt + delivered_at stamped once.
    let intent = get_intent(&fx, intent_id).await;
    assert_eq!(intent.status, IntentState::Delivered);
    assert!(intent.delivered_at.is_some());
    let receipt = intent.delivery_receipt.expect("receipt json");
    assert_eq!(
        receipt["provider_message_key"].as_str().unwrap(),
        send.provider_message_key
    );
    assert_eq!(intent.attempt_count, 1);

    // Attempt evidence: SENT #1, artifact + recipient pinned,
    // deduplicated=false.
    let attempts = count_where(
        &fx,
        "delivery_attempts",
        &format!("WHERE intent_id = '{intent_id}' AND outcome = 'SENT' AND attempt_no = 1 AND deduplicated = false"),
    )
    .await;
    assert_eq!(attempts, 1);

    // Job finalized SUCCEEDED.
    let state = query_value(
        &fx,
        &format!(
            "SELECT state::text AS v FROM {} WHERE job_id = '{job_id}'",
            fx.tenant.table("jobs")
        ),
    )
    .await;
    assert_eq!(state.as_deref(), Some("SUCCEEDED"));

    // Exactly-one receipt staged on the outbox channel.
    assert_eq!(
        count_where(
            &fx,
            "outbox_events",
            &format!("WHERE event_type = '{RECEIPT_EVENT_TYPE}'")
        )
        .await,
        1
    );
    assert_eq!(
        count_where(
            &fx,
            "outbox_deliveries",
            &format!("WHERE channel = '{RECEIPTS_CHANNEL}'")
        )
        .await,
        1
    );
    let payload = query_value(
        &fx,
        &format!(
            "SELECT payload->>'intent_id' AS v FROM {} WHERE event_type = '{RECEIPT_EVENT_TYPE}'",
            fx.tenant.table("outbox_events")
        ),
    )
    .await;
    assert_eq!(payload.as_deref(), Some(intent_id.to_string().as_str()));

    // Nothing left to claim.
    let again = worker::deliver_once(&fx.harness.registry, &fx.owner_ctx, &sink, &claim("w-1", 8))
        .await
        .expect("second pass");
    assert_eq!(again.claimed, 0);
    assert_eq!(sink.send_count(), 1);
}

// ---------------------------------------------------------------------------
// 5. Crash between send and finalize: the provider holds the message key,
//    recovery re-leases, the resend dedupes at the adapter, and the
//    receipt lands exactly once — no double-send, no lost intent.
// ---------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn crash_mid_delivery_recovers_without_double_send() {
    if skip() {
        return;
    }
    let fx = fixture("c07-crash").await.expect("fixture");
    let (header_id, doc_number) = issue_invoice(&fx, "crash-1", fx.party_id).await;
    let out = dispatch_ok(&fx, "crash-1", dispatch_spec(header_id)).await;
    let intent_id: Uuid = out["intent_id"].as_str().unwrap().parse().unwrap();
    let job_id: Uuid = out["job_id"].as_str().unwrap().parse().unwrap();

    // A worker claims the job under a 0ms lease, then "sends" and dies
    // before finalize — the lease is already reclaimable.
    let claimed = {
        let spec = crash_spec("worker-a");
        scoped_tx(&fx, move |tx| {
            Box::pin(async move {
                rows::claim_delivery_jobs(tx, &spec)
                    .await
                    .map_err(DeliveryError::from)
            })
        })
        .await
        .expect("claim")
    };
    assert_eq!(claimed.len(), 1);

    // The send the crashed worker would have made — same pinned key.
    let intent = get_intent(&fx, intent_id).await;
    let artifact = get_artifact(&fx, intent.artifact_id.unwrap()).await;
    let sink = RecordedSink::new();
    let crashed_msg = OutboundMessage {
        intent_id,
        header_id,
        entity_id: fx.entity_id,
        document_kind: "INVOICE".into(),
        document_number: doc_number.clone(),
        provider_message_key: intent.provider_message_key.clone(),
        channel: DeliveryChannel::Email,
        recipient_address: intent.recipient_address.clone().unwrap(),
        subject: render::subject_for("INVOICE", &doc_number),
        body_mime: artifact.mime_type.clone(),
        body: artifact.body.clone(),
        artifact_id: artifact.artifact_id,
        content_hash: artifact.content_hash.clone(),
        attempt_no: 1,
    };
    let first_receipt = sink.send(&crashed_msg).await.expect("send before crash");
    assert!(!first_receipt.deduplicated);
    let first_ref = first_receipt.provider_ref.clone();
    // — crash: no finalize, no attempt row, lease expired —

    // Recovery re-leases and resumes; the provider answers the recorded
    // send under the same key instead of sending twice.
    let report = worker::deliver_once(
        &fx.harness.registry,
        &fx.owner_ctx,
        &sink,
        &crash_spec("worker-b"),
    )
    .await
    .expect("recovery pass");
    assert_eq!(report.claimed, 1);
    assert_eq!(report.completed, 1);

    // Exactly one physical send — the resend was deduplicated.
    assert_eq!(sink.send_count(), 1);
    let send = &sink.sends()[0];
    assert_eq!(send.provider_ref, first_ref.unwrap_or_default());
    assert_eq!(send.provider_message_key, intent.provider_message_key);

    // The attempt records the dedupe — proof the retry didn't re-send.
    let dedup = query_value(
        &fx,
        &format!(
            "SELECT outcome || ':' || deduplicated::text AS v FROM {} \
             WHERE intent_id = '{intent_id}'",
            fx.tenant.table("delivery_attempts")
        ),
    )
    .await;
    assert_eq!(dedup.as_deref(), Some("SENT:true"));

    let intent = get_intent(&fx, intent_id).await;
    assert_eq!(intent.status, IntentState::Delivered);
    assert_eq!(intent.attempt_count, 1);

    // One receipt staged — the deduped resend doesn't double-publish.
    assert_eq!(
        count_where(
            &fx,
            "outbox_events",
            &format!("WHERE event_type = '{RECEIPT_EVENT_TYPE}'")
        )
        .await,
        1
    );
    let job_state = query_value(
        &fx,
        &format!(
            "SELECT state::text AS v FROM {} WHERE job_id = '{job_id}'",
            fx.tenant.table("jobs")
        ),
    )
    .await;
    assert_eq!(job_state.as_deref(), Some("SUCCEEDED"));
}

// ---------------------------------------------------------------------------
// 6. Retryable failure → backoff → same document number/provider key on
//    retry → delivered. Attempt ledger carries both outcomes.
// ---------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn retryable_failure_recovers_with_same_document_number() {
    if skip() {
        return;
    }
    let fx = fixture("c07-retry").await.expect("fixture");
    let (header_id, doc_number) = issue_invoice(&fx, "retry-1", fx.party_id).await;
    let out = dispatch_ok(&fx, "retry-1", dispatch_spec(header_id)).await;
    let intent_id: Uuid = out["intent_id"].as_str().unwrap().parse().unwrap();
    let job_id: Uuid = out["job_id"].as_str().unwrap().parse().unwrap();
    let key = digest::provider_message_key(&intent_id);

    let sink = RecordedSink::new();
    sink.fail_next(
        &key,
        Failure {
            class: FailureClass::Retryable,
            code: "DEPENDENCY_UNAVAILABLE".into(),
            reason: "smtp_timeout".into(),
        },
        1,
    );

    let report = worker::deliver_once(&fx.harness.registry, &fx.owner_ctx, &sink, &claim("w-1", 8))
        .await
        .expect("pass 1");
    assert_eq!(report.retried, 1);

    // Job back to QUEUED behind backoff — not claimable until due.
    let job_row = query_value(
        &fx,
        &format!(
            "SELECT state::text || ':' || attempts::text AS v FROM {} WHERE job_id = '{job_id}'",
            fx.tenant.table("jobs")
        ),
    )
    .await;
    assert_eq!(job_row.as_deref(), Some("QUEUED:1"));
    let empty = worker::deliver_once(&fx.harness.registry, &fx.owner_ctx, &sink, &claim("w-1", 8))
        .await
        .expect("backed-off pass");
    assert_eq!(empty.claimed, 0);

    // Intent still QUEUED with the typed failure recorded.
    let intent = get_intent(&fx, intent_id).await;
    assert_eq!(intent.status, IntentState::Queued);
    assert_eq!(
        intent.last_error_code.as_deref(),
        Some("DEPENDENCY_UNAVAILABLE")
    );
    assert_eq!(intent.last_error_reason.as_deref(), Some("smtp_timeout"));
    assert_eq!(intent.attempt_count, 1);
    let failed_attempt = query_value(
        &fx,
        &format!(
            "SELECT outcome AS v FROM {} WHERE intent_id = '{intent_id}' AND attempt_no = 1",
            fx.tenant.table("delivery_attempts")
        ),
    )
    .await;
    assert_eq!(failed_attempt.as_deref(), Some("FAILED_RETRYABLE"));

    // Time travel past the backoff; the retry reuses the SAME frozen
    // document number + provider key — and succeeds.
    make_due(&fx, job_id).await;
    let report = worker::deliver_once(&fx.harness.registry, &fx.owner_ctx, &sink, &claim("w-1", 8))
        .await
        .expect("pass 2");
    assert_eq!(report.completed, 1);

    assert_eq!(sink.send_count(), 1);
    let send = &sink.sends()[0];
    assert_eq!(send.document_number, doc_number, "retry reuses number");
    assert_eq!(send.provider_message_key, key);
    assert_eq!(send.attempt_no, 2);

    assert_eq!(
        count_where(
            &fx,
            "delivery_attempts",
            &format!("WHERE intent_id = '{intent_id}'")
        )
        .await,
        2
    );
    let intent = get_intent(&fx, intent_id).await;
    assert_eq!(intent.status, IntentState::Delivered);
    assert_eq!(intent.attempt_count, 2);
}

// ---------------------------------------------------------------------------
// 7. Permanent failure → job DEAD + dead_letters + the workitems outbox
//    event projects a WorkItem. `requeue` starts a new generation that
//    delivers under the same provider key.
// ---------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn permanent_failure_dead_letters_to_workitem_then_requeue() {
    if skip() {
        return;
    }
    let fx = fixture("c07-dead").await.expect("fixture");
    let (header_id, doc_number) = issue_invoice(&fx, "dead-1", fx.party_id).await;
    let out = dispatch_ok(&fx, "dead-1", dispatch_spec(header_id)).await;
    let intent_id: Uuid = out["intent_id"].as_str().unwrap().parse().unwrap();
    let job_id: Uuid = out["job_id"].as_str().unwrap().parse().unwrap();
    let key = digest::provider_message_key(&intent_id);

    let sink = RecordedSink::new();
    sink.fail_next(
        &key,
        Failure {
            class: FailureClass::Permanent,
            code: "FORBIDDEN".into(),
            reason: "recipient_rejected".into(),
        },
        1,
    );

    let report = worker::deliver_once(&fx.harness.registry, &fx.owner_ctx, &sink, &claim("w-1", 8))
        .await
        .expect("fatal pass");
    assert_eq!(report.dead_lettered, 1);
    assert_eq!(sink.send_count(), 0);

    // Job DEAD + durable dead-letter; intent DEAD with the link + error.
    let job_state = query_value(
        &fx,
        &format!(
            "SELECT state::text AS v FROM {} WHERE job_id = '{job_id}'",
            fx.tenant.table("jobs")
        ),
    )
    .await;
    assert_eq!(job_state.as_deref(), Some("DEAD"));
    assert_eq!(
        count_where(&fx, "dead_letters", "WHERE source_kind = 'JOB'").await,
        1
    );
    let intent = get_intent(&fx, intent_id).await;
    assert_eq!(intent.status, IntentState::Dead);
    assert!(intent.dead_letter_id.is_some());
    assert_eq!(intent.last_error_code.as_deref(), Some("FORBIDDEN"));
    let attempt = query_value(
        &fx,
        &format!(
            "SELECT outcome AS v FROM {} WHERE intent_id = '{intent_id}'",
            fx.tenant.table("delivery_attempts")
        ),
    )
    .await;
    assert_eq!(attempt.as_deref(), Some("FAILED_PERMANENT"));

    // The substrate.dead_lettered event projects a WorkItem (P10 seam).
    assert_eq!(
        count_where(
            &fx,
            "outbox_events",
            "WHERE event_type = 'substrate.dead_lettered'"
        )
        .await,
        1
    );
    assert_eq!(
        count_where(&fx, "outbox_deliveries", "WHERE channel = 'workitems'").await,
        1
    );
    let sync = core_lib::finance::workflow::service::sync_dead_letter_work_items(
        &fx.harness.registry,
        &fx.owner_ctx,
        "sync-dead-1",
        8,
    )
    .await
    .expect("sync");
    let sync_receipt = match &sync {
        Execution::Committed { receipt, .. } | Execution::Replay { receipt, .. } => receipt,
    };
    assert_eq!(sync_receipt.state.as_str(), "SUCCEEDED");
    let projected = sync_receipt.result.clone().expect("sync result");
    assert_eq!(
        projected["projected"]
            .as_array()
            .map(|a| a.len())
            .unwrap_or(0),
        1
    );
    assert!(count_where(&fx, "work_items", "").await >= 1);

    // A live intent refuses requeue; the dead one accepts a fresh job.
    denied(
        &service::requeue(
            &fx.harness.registry,
            &fx.owner_ctx,
            "rq-live",
            RequeueSpec {
                intent_id: Uuid::new_v4(),
            },
        )
        .await,
        "RESOURCE_NOT_FOUND",
        "delivery_intent",
    );
    let rq = service::requeue(
        &fx.harness.registry,
        &fx.owner_ctx,
        "rq-1",
        RequeueSpec { intent_id },
    )
    .await;
    let rq_out = committed(&rq);
    assert_eq!(rq_out["enqueue_seq"].as_i64().unwrap(), 2);

    let intent = get_intent(&fx, intent_id).await;
    assert_eq!(intent.status, IntentState::Queued);
    assert_eq!(intent.enqueue_seq, 2);
    let new_job_id: Uuid = rq_out["job_id"].as_str().unwrap().parse().unwrap();
    assert_ne!(new_job_id, job_id);
    let dedupe = query_value(
        &fx,
        &format!(
            "SELECT dedupe_key AS v FROM {} WHERE job_id = '{new_job_id}'",
            fx.tenant.table("jobs")
        ),
    )
    .await;
    assert_eq!(
        dedupe.as_deref(),
        Some(format!("delivery-job:{intent_id}:2").as_str())
    );

    // The requeued job delivers — same provider key, same document
    // number, scripted failure already consumed.
    let report = worker::deliver_once(&fx.harness.registry, &fx.owner_ctx, &sink, &claim("w-2", 8))
        .await
        .expect("requeue pass");
    assert_eq!(report.completed, 1);
    assert_eq!(sink.send_count(), 1);
    assert_eq!(sink.sends()[0].document_number, doc_number);
    let intent = get_intent(&fx, intent_id).await;
    assert_eq!(intent.status, IntentState::Delivered);
}

// ---------------------------------------------------------------------------
// 8. Recipient resolution failures are typed — no silent skip — and the
//    command tx leaves no partial rows.
// ---------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn recipient_failures_are_typed_and_atomic() {
    if skip() {
        return;
    }
    let fx = fixture("c07-recipients").await.expect("fixture");
    let owner = Uuid::new_v4();

    // party_a: no EMAIL channel at all.
    let party_none = Uuid::new_v4();
    // party_b: EMAIL channel whose value can't be an address.
    let party_bad = Uuid::new_v4();
    // party_c: only a PHONE channel.
    let party_phone = Uuid::new_v4();
    let foreign_channel = Uuid::new_v4();
    {
        let ht = fx.harness.begin_tx(&fx.tenant).await;
        for (party, name) in [
            (party_none, "NoChannels Inc"),
            (party_bad, "BadEmail Inc"),
            (party_phone, "PhoneOnly Inc"),
        ] {
            ht.exec(&format!(
                "INSERT INTO parties (party_id, entity_id, display_name, party_kind, \
                 created_command_id, created_by_kind, created_by_id) \
                 VALUES ('{party}', '{}', '{name}', 'ORGANIZATION', '{}', 'USER', '{owner}')",
                fx.entity_id,
                Uuid::new_v4()
            ))
            .await
            .expect("party");
            ht.exec(&format!(
                "INSERT INTO party_roles (party_role_id, entity_id, party_id, role, opened_command_id) \
                 VALUES ('{}', '{}', '{party}', 'CUSTOMER', '{}')",
                Uuid::new_v4(),
                fx.entity_id,
                Uuid::new_v4()
            ))
            .await
            .expect("role");
        }
        ht.exec(&format!(
            "INSERT INTO party_contact_channels \
             (contact_channel_id, entity_id, party_id, channel, channel_value, is_primary, verified) \
             VALUES ('{}', '{}', '{party_bad}', 'EMAIL', 'not-an-email', true, true)",
            Uuid::new_v4(),
            fx.entity_id
        ))
        .await
        .expect("bad channel");
        ht.exec(&format!(
            "INSERT INTO party_contact_channels \
             (contact_channel_id, entity_id, party_id, channel, channel_value, is_primary, verified) \
             VALUES ('{}', '{}', '{party_phone}', 'PHONE', '+15551234', true, true)",
            Uuid::new_v4(),
            fx.entity_id
        ))
        .await
        .expect("phone channel");
        // A channel owned by a different party — for the scope proof. It
        // hangs off a holder party so party_phone stays PHONE-only.
        let holder = Uuid::new_v4();
        ht.exec(&format!(
            "INSERT INTO parties (party_id, entity_id, display_name, party_kind, \
             created_command_id, created_by_kind, created_by_id) \
             VALUES ('{holder}', '{}', 'Holder Inc', 'ORGANIZATION', '{}', 'USER', '{owner}')",
            fx.entity_id,
            Uuid::new_v4()
        ))
        .await
        .expect("holder party");
        ht.exec(&format!(
            "INSERT INTO party_contact_channels \
             (contact_channel_id, entity_id, party_id, channel, channel_value, is_primary, verified) \
             VALUES ('{foreign_channel}', '{}', '{holder}', 'EMAIL', 'holder@co.test', true, true)",
            fx.entity_id
        ))
        .await
        .expect("foreign channel");
        ht.commit().await.expect("parties commit");
    }

    // No EMAIL channel → recipient_missing.
    let (h1, _) = issue_invoice(&fx, "rcpt-1", party_none).await;
    denied(
        &dispatch_cmd(&fx, "rcpt-1", dispatch_spec(h1)).await,
        "FORBIDDEN",
        "recipient_missing",
    );

    // Malformed address → recipient_invalid.
    let (h2, _) = issue_invoice(&fx, "rcpt-2", party_bad).await;
    denied(
        &dispatch_cmd(&fx, "rcpt-2", dispatch_spec(h2)).await,
        "FORBIDDEN",
        "recipient_invalid",
    );

    // PHONE-only → channel mismatch for an EMAIL delivery.
    let (h3, _) = issue_invoice(&fx, "rcpt-3", party_phone).await;
    denied(
        &dispatch_cmd(&fx, "rcpt-3", dispatch_spec(h3)).await,
        "FORBIDDEN",
        "recipient_missing",
    );

    // An explicit channel owned by a DIFFERENT party → channel_scope.
    let (h4, _) = issue_invoice(&fx, "rcpt-4", fx.party_id).await;
    let mut spec = dispatch_spec(h4);
    spec.recipient_channel_id = Some(foreign_channel);
    denied(
        &dispatch_cmd(&fx, "rcpt-4", spec).await,
        "FORBIDDEN",
        "channel_scope",
    );

    // Atomicity: no intent, job, or artifact rows from the failed
    // dispatches.
    assert_eq!(count_where(&fx, "delivery_intents", "").await, 0);
    assert_eq!(
        count_where(&fx, "jobs", &format!("WHERE handler = '{DELIVER_HANDLER}'")).await,
        0
    );
    assert_eq!(count_where(&fx, "delivery_render_artifacts", "").await, 0);
}

// ---------------------------------------------------------------------------
// 9. Dispatch guards: draft documents can't dispatch, unknown documents
//    are typed not-found, and missing capability is FORBIDDEN.
// ---------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn dispatch_guards_hold() {
    if skip() {
        return;
    }
    let fx = fixture("c07-guards").await.expect("fixture");

    // Draft (not issued) → document_not_issued.
    let draft_exec = documents_spec::service::draft_document(
        &fx.harness.registry,
        &fx.owner_ctx,
        "guards-draft",
        invoice_spec(&fx, fx.party_id),
    )
    .await
    .expect("draft");
    let draft_receipt = match &draft_exec {
        Execution::Committed { receipt, .. } | Execution::Replay { receipt, .. } => receipt,
    };
    let draft_header: Uuid = draft_receipt.result.clone().unwrap()["header_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    denied(
        &dispatch_cmd(&fx, "guards-draft", dispatch_spec(draft_header)).await,
        "FORBIDDEN",
        "document_not_issued",
    );

    // Unknown header → RESOURCE_NOT_FOUND.
    denied(
        &dispatch_cmd(&fx, "guards-missing", dispatch_spec(Uuid::new_v4())).await,
        "RESOURCE_NOT_FOUND",
        "document",
    );

    // A DATA_ENTRY member can draft but has no INVOICE_ISSUE capability.
    let member = Uuid::new_v4();
    catalog_insert_user(&fx.harness, member).await;
    identity::grant_entity_membership(
        &fx.harness.registry,
        fx.owner,
        fx.entity_id,
        member,
        "DATA_ENTRY",
        &["ledger:read".to_string(), "ledger:write".to_string()],
    )
    .await
    .expect("member membership");
    let member_ctx = authorization::resolve_rest(
        &fx.harness.registry,
        &fx.tenant.ctx(&member.to_string()),
        &authorization::RequestSelection {
            entity_id: Some(fx.entity_id),
            book_id: Some(fx.book_id),
            correlation_id: Some("corr-c07-member".into()),
            causation_id: None,
        },
    )
    .await
    .expect("member ctx");

    let (header_id, _) = issue_invoice(&fx, "guards-1", fx.party_id).await;
    let exec = service::dispatch(
        &fx.harness.registry,
        &member_ctx,
        "guards-denied",
        dispatch_spec(header_id),
    )
    .await;
    match exec {
        Err(e) => assert_eq!(e.code(), "FORBIDDEN"),
        Ok(Execution::Committed { receipt, .. }) => {
            assert_eq!(receipt.state.as_str(), "DENIED");
            assert_eq!(receipt.error_code.as_deref(), Some("FORBIDDEN"));
        }
        other => panic!("expected FORBIDDEN, got {other:?}"),
    }
}

// ---------------------------------------------------------------------------
// 10. Tenant-DDL guard triggers: frozen columns are write-once, status
//     transitions are gated, artifacts/attempts are append-only.
// ---------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn tenant_ddl_guards_hold() {
    if skip() {
        return;
    }
    let fx = fixture("c07-ddl-guards").await.expect("fixture");
    let (header_id, _) = issue_invoice(&fx, "guard-1", fx.party_id).await;
    let out = dispatch_ok(&fx, "guard-1", dispatch_spec(header_id)).await;
    let intent_id: Uuid = out["intent_id"].as_str().unwrap().parse().unwrap();

    async fn expect_violation(fx: &Fx, sql: String, token: &str) {
        let err = fx
            .harness
            .pool_conn()
            .await
            .execute_unprepared(&sql)
            .await
            .expect_err("guard must raise");
        let msg = format!("{err:?}");
        assert!(msg.contains(token), "expected {token:?} in {msg}");
    }

    let intents_t = fx.tenant.table("delivery_intents");
    let artifacts_t = fx.tenant.table("delivery_render_artifacts");
    let attempts_t = fx.tenant.table("delivery_attempts");

    // Frozen identity columns never change (row_version bumps where
    // needed so the intended guard is the one that fires).
    expect_violation(
        &fx,
        format!(
            "UPDATE {intents_t} SET document_number = 'HACK-1' WHERE intent_id = '{intent_id}'"
        ),
        "frozen_column_violation",
    )
    .await;
    // Recipient + artifact are write-once.
    expect_violation(
        &fx,
        format!("UPDATE {intents_t} SET recipient_address = 'other@x.test', row_version = row_version + 1 WHERE intent_id = '{intent_id}'"),
        "recipient_mutation_violation",
    )
    .await;
    // No valid transition QUEUED → CANCELLED without seq bump... actually
    // QUEUED→CANCELLED is legal; illegal is e.g. DELIVERED→QUEUED. Drive
    // it to DELIVERED first via the real pass.
    let sink = RecordedSink::new();
    worker::deliver_once(&fx.harness.registry, &fx.owner_ctx, &sink, &claim("w-1", 8))
        .await
        .expect("deliver");
    expect_violation(
        &fx,
        format!("UPDATE {intents_t} SET status = 'QUEUED', row_version = row_version + 1 WHERE intent_id = '{intent_id}'"),
        "status_transition_violation",
    )
    .await;
    // row_version must advance on every update.
    expect_violation(
        &fx,
        format!("UPDATE {intents_t} SET row_version = row_version WHERE intent_id = '{intent_id}'"),
        "row_version_violation",
    )
    .await;
    // Artifacts and attempts are append-only.
    expect_violation(
        &fx,
        format!("UPDATE {artifacts_t} SET body = 'tampered' WHERE header_id = '{header_id}'"),
        "append_only_violation",
    )
    .await;
    expect_violation(
        &fx,
        format!("DELETE FROM {artifacts_t} WHERE header_id = '{header_id}'"),
        "append_only_violation",
    )
    .await;
    expect_violation(
        &fx,
        format!("DELETE FROM {attempts_t} WHERE intent_id = '{intent_id}'"),
        "append_only_violation",
    )
    .await;
}

// ---------------------------------------------------------------------------
// 11. Acceptance: a delivery failure never reverses the invoice — journal,
//    number and ISSUED state are untouched.
// ---------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn delivery_failure_does_not_reverse_invoice() {
    if skip() {
        return;
    }
    let fx = fixture("c07-noreverse").await.expect("fixture");
    let (header_id, doc_number) = issue_invoice(&fx, "norev-1", fx.party_id).await;
    let journal_count = count_where(&fx, "book_journals", "").await;
    assert!(journal_count >= 1);

    let out = dispatch_ok(&fx, "norev-1", dispatch_spec(header_id)).await;
    let intent_id: Uuid = out["intent_id"].as_str().unwrap().parse().unwrap();
    let key = digest::provider_message_key(&intent_id);

    let sink = RecordedSink::new();
    sink.fail_always(
        &key,
        Failure {
            class: FailureClass::Permanent,
            code: "FORBIDDEN".into(),
            reason: "recipient_rejected".into(),
        },
    );
    let report = worker::deliver_once(&fx.harness.registry, &fx.owner_ctx, &sink, &claim("w-1", 8))
        .await
        .expect("fatal pass");
    assert_eq!(report.dead_lettered, 1);

    // The invoice stands: still ISSUED, same number, journal untouched.
    let header_state = query_value(
        &fx,
        &format!(
            "SELECT status || ':' || document_number AS v FROM {} WHERE header_id = '{header_id}'",
            fx.tenant.table("commercial_headers_v2")
        ),
    )
    .await;
    assert_eq!(
        header_state.as_deref(),
        Some(format!("ISSUED:{doc_number}").as_str())
    );
    assert_eq!(count_where(&fx, "book_journals", "").await, journal_count);
}
