//! P09 real-Postgres proofs for the evidence kernel (handoff §9):
//! deterministic content-derived evidence ids with per-scope dedupe,
//! write-once payloads enforced by triggers, append-only typed provenance
//! edges with explicit supersession, scope-checked context references that
//! fail closed without leaking existence, extraction-run preservation with
//! a single review transition, provenance chains, and keyset pagination.
//!
//! Same `#[path]`-include technique as `finance_commands.rs`: the kernel's
//! files resolve `crate::` references through the shims below so the bytes
//! under test are identical to the post-wiring build. The tenant DDL
//! executed here is `include_str!`'d by `evidence/ddl.rs` — byte-identical
//! to the proposed tenant_template migration.
//!
//! No sleeps: races use `RaceGate`; writes commit through the real UoW.

mod common;
mod finance_harness;

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

// ---- crate-path shims for the #[path]-included kernel files --------------
mod db {
    pub use core_lib::db::*;
}
mod errors {
    pub use core_lib::errors::*;
}
mod ocr {
    pub use core_lib::ocr::*;
}
mod document {
    pub use core_lib::finance::evidence::document::*;
}
mod finance {
    pub mod jobs {
        pub use core_lib::finance::jobs::*;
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
}

#[allow(dead_code)]
#[path = "../../src/finance/evidence/ddl.rs"]
mod ddl;
#[allow(dead_code)]
#[path = "../../src/finance/evidence/digest.rs"]
mod digest;
#[allow(dead_code)]
#[path = "../../src/finance/evidence/error.rs"]
mod error;
#[allow(dead_code)]
#[path = "../../src/finance/evidence/extraction.rs"]
mod extraction;
#[allow(dead_code)]
#[path = "../../src/finance/evidence/lifecycle.rs"]
mod lifecycle;
#[allow(dead_code)]
#[path = "../../src/finance/evidence/links.rs"]
mod links;
#[allow(dead_code)]
#[path = "../../src/finance/evidence/objects.rs"]
mod objects;
#[allow(dead_code)]
#[path = "../../src/finance/evidence/provenance.rs"]
mod provenance;
#[allow(dead_code)]
#[path = "../../src/finance/evidence/refs.rs"]
mod refs;
#[allow(dead_code)]
#[path = "../../src/finance/evidence/resolver.rs"]
mod resolver;
#[allow(dead_code)]
#[path = "../../src/finance/evidence/service.rs"]
mod service;
#[allow(dead_code)]
#[path = "../../src/finance/evidence/types.rs"]
mod types;
#[allow(dead_code)]
#[path = "../../src/finance/evidence/versions.rs"]
mod versions;

use error::EvidenceError;
use resolver::ContextRef;
use sea_orm::{ConnectionTrait, DatabaseTransaction, Statement, TransactionTrait};
use types::{
    AppendVersionInput, EncryptionStatus, ExtractionStatus, LinkInput, LinkKind, OriginChannel,
    RecordDocumentInput, RecordExtractionInput, RedactInput, RetentionClass, ReviewDecision,
    ReviewExtractionInput, SetHoldInput, TargetKind,
};
use uuid::Uuid;

use core_lib::finance::commands::error::CommandError;
use core_lib::finance::commands::types::{BusinessId, HandlerOutcome, NewEffect, OutcomeKind};
use core_lib::finance::commands::uow::{self, Execution, Invocation};
use core_lib::finance::{authorization, context, identity};
use core_lib::workspaces::OWNER_SCOPES;
use finance_harness::barriers::RaceGate;
use finance_harness::fixtures::{FinanceHarness, TenantFixture};

fn skip() -> bool {
    common::docker_tests_disabled()
}

type HandlerFut<'c> =
    Pin<Box<dyn Future<Output = Result<HandlerOutcome, CommandError>> + Send + 'c>>;
type Handler = dyn for<'c> FnOnce(&'c DatabaseTransaction, Invocation) -> HandlerFut<'c> + Send;

// ---------------------------------------------------------------------------
// fixture
// ---------------------------------------------------------------------------

struct Fx {
    harness: FinanceHarness,
    tenant: TenantFixture,
    owner: Uuid,
    entity_id: Uuid,
    book_id: Uuid,
    /// Bound to the primary book.
    owner_ctx: authorization::ResolvedExecutionContext,
    /// Same principal, no book binding — entity-wide scope.
    entity_ctx: authorization::ResolvedExecutionContext,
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
        &scopes_sql(OWNER_SCOPES),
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
        .expect("P06 kernel ddl");
    ht.exec(ddl::TENANT_DDL)
        .await
        .expect("evidence ddl applies");
    ht.commit().await.expect("book+ddl commit");

    let owner_ctx = authorization::resolve_rest(
        &harness.registry,
        &tenant.ctx(&owner.to_string()),
        &authorization::RequestSelection {
            entity_id: Some(mapped.entity_id),
            book_id: Some(book.id),
            correlation_id: Some("corr-evidence".into()),
            causation_id: None,
        },
    )
    .await
    .expect("owner ctx resolves");

    let entity_ctx = authorization::resolve_rest(
        &harness.registry,
        &tenant.ctx(&owner.to_string()),
        &authorization::RequestSelection {
            entity_id: Some(mapped.entity_id),
            book_id: None,
            correlation_id: None,
            causation_id: None,
        },
    )
    .await
    .expect("entity ctx resolves");

    Some(Fx {
        harness,
        tenant,
        owner,
        entity_id: mapped.entity_id,
        book_id: book.id,
        owner_ctx,
        entity_ctx,
    })
}

async fn catalog_insert_user(h: &FinanceHarness, user: Uuid) {
    h.registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.users (id,email,password_hash,first_name,last_name) \
             VALUES ('{user}','{user}@evidence.test','!external-auth','','') \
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

/// Deterministic 64-char lowercase hex "content hash" — the value only has
/// to be a valid sha256 token and distinct per seed.
fn checksum(seed: u64) -> String {
    format!(
        "{:016x}{:016x}{:016x}{:016x}",
        seed,
        seed.wrapping_mul(31),
        seed.wrapping_mul(131),
        seed.wrapping_mul(31337)
    )
}

fn record_input(seed: u64) -> RecordDocumentInput {
    RecordDocumentInput {
        document_type: "VENDOR_INVOICE".into(),
        origin_channel: OriginChannel::Api,
        received_at: None,
        retention_class: RetentionClass::Accounting,
        book_id: None,
        source_media_object_id: None,
        source_bucket: "vault".into(),
        source_object_key: format!("invoices/{seed}.pdf"),
        checksum_sha256: checksum(seed),
        encryption_status: EncryptionStatus::Encrypted,
        detail: serde_json::json!({}),
        size_bytes: Some(4096),
        version_media_object_id: None,
    }
}

/// Seed one media_objects row in the tenant schema; returns
/// (id, bucket, key, checksum).
async fn seed_media(fx: &Fx, seed: u64) -> (Uuid, String, String, String) {
    let id = Uuid::new_v4();
    let (bucket, key, sum) = (
        "vault".to_string(),
        format!("uploads/{seed}.bin"),
        checksum(seed),
    );
    let pool = fx.harness.pool_conn().await;
    pool.execute_unprepared(&format!(
        "INSERT INTO {} (id, bucket, object_key, content_type, size_bytes, \
         checksum_sha256, original_filename) \
         VALUES ('{id}', '{bucket}', '{key}', 'application/pdf', 4096, '{sum}', 'doc.pdf')",
        fx.tenant.table("media_objects")
    ))
    .await
    .expect("media seed");
    (id, bucket, key, sum)
}

/// Create a SECONDARY book on this entity; returns its id.
async fn seed_book(fx: &Fx, code: &str) -> Uuid {
    let id = Uuid::new_v4();
    let ht = fx.harness.begin_tx(&fx.tenant).await;
    ht.exec(&format!(
        "INSERT INTO books (id, entity_id, code, name, kind, lifecycle) \
         VALUES ('{id}', '{}', '{code}', '{code} book', 'SECONDARY', 'ACTIVE')",
        fx.entity_id
    ))
    .await
    .expect("secondary book");
    ht.commit().await.unwrap();
    id
}

/// Run `f` inside a schema-scoped tx on the pool tenant: commit on Ok,
/// rollback on Err. The closure owns its captures (pass clones).
async fn in_tx<T>(
    fx: &Fx,
    f: impl for<'c> FnOnce(
        &'c DatabaseTransaction,
    ) -> Pin<Box<dyn Future<Output = Result<T, EvidenceError>> + Send + 'c>>,
) -> Result<T, EvidenceError> {
    let ht = fx.harness.begin_tx(&fx.tenant).await;
    let out = f(&ht.tx).await;
    match out {
        Ok(v) => {
            ht.commit().await.expect("tx commit");
            Ok(v)
        }
        Err(e) => {
            let _ = ht.rollback().await;
            Err(e)
        }
    }
}

/// Record evidence directly against the kernel inside a committed tx.
async fn record(
    fx: &Fx,
    ctx: &authorization::ResolvedExecutionContext,
    input: RecordDocumentInput,
) -> types::RecordOutcome {
    let ctx = ctx.clone();
    in_tx(fx, move |tx| {
        Box::pin(async move { objects::record(tx, &ctx, &input).await })
    })
    .await
    .expect("record")
}

/// Assert a typed edge inside a committed tx.
async fn append_link(
    fx: &Fx,
    ctx: &authorization::ResolvedExecutionContext,
    input: LinkInput,
) -> Result<types::LinkOutcome, EvidenceError> {
    let ctx = ctx.clone();
    in_tx(fx, move |tx| {
        Box::pin(async move { links::append(tx, &ctx, &input).await })
    })
    .await
}

fn link_input(evidence: Uuid, kind: LinkKind, target_kind: TargetKind, target: Uuid) -> LinkInput {
    LinkInput {
        evidence_id: evidence,
        link_kind: kind,
        target_kind,
        target_id: target,
        effect_index: None,
        detail: serde_json::json!({}),
    }
}

/// Commit one trivial command through the real UoW; returns its command_id
/// for use as a link/resolve target.
async fn journal_receipt(fx: &Fx, key: &str) -> Uuid {
    let mut env = core_lib::finance::commands::CommandEnvelope {
        command_type: "journal.post".into(),
        contract_version: 1,
        idempotency_key: key.into(),
        entity_id: fx.entity_id,
        book_id: Some(fx.book_id),
        target: None,
        payload: serde_json::json!({"marker": key}),
        source_refs: vec![],
        correlation_id: None,
        causation_id: None,
        approval_id: None,
        policy_revision: None,
        claim_id: None,
        posting: None,
    };
    // LM-PAR-02: `journal.post` is claim-required — mint the binding the
    // envelope's payload digest commits to.
    let digest = env.payload_digest();
    let mut binding =
        core_lib::finance::authorization::ClaimBinding::new("journal.post", digest.clone());
    binding.book_id = Some(fx.book_id);
    binding.command_id = Some(env.command_id(&fx.owner_ctx.tenant_id(), &digest));
    env.claim_id = Some(
        core_lib::finance::authorization::mint_claim(&fx.harness.registry, &fx.owner_ctx, &binding)
            .await
            .expect("claim mints")
            .id,
    );
    let out = uow::execute(&fx.harness.registry, &fx.owner_ctx, env, noop_handler())
        .await
        .expect("receipt uow");
    match out {
        Execution::Committed { receipt, .. } => receipt.command_id,
        Execution::Replay { .. } => panic!("first execution must commit"),
    }
}

fn noop_handler() -> Box<Handler> {
    Box::new(|_tx, _inv| {
        Box::pin(async move { Ok(uow::succeeded(serde_json::json!({}), vec![], vec![])) })
    })
}

/// Fabricate a receipt row pinned to an arbitrary entity — proves the
/// no-oracle rule without crossing tenants (command_receipts.entity_id
/// has no FK).
async fn foreign_receipt(fx: &Fx, key: &str, entity: Uuid, book: Option<Uuid>) -> Uuid {
    let id = Uuid::new_v4();
    let ht = fx.harness.begin_tx(&fx.tenant).await;
    ht.exec(&format!(
        "INSERT INTO command_receipts \
         (command_id, operation, contract_version, idempotency_key, payload_digest, \
          principal_kind, principal_id, entity_id, book_id, channel, state, business_ids) \
         VALUES ('{id}', 'test.foreign', 1, '{key}', '{}', 'USER', '{}', '{}', {}, \
         'REST', 'SUCCEEDED', '[]'::jsonb)",
        checksum(1),
        fx.owner,
        entity,
        book.map(|b| format!("'{b}'"))
            .unwrap_or_else(|| "NULL".into())
    ))
    .await
    .expect("foreign receipt seed");
    ht.commit().await.expect("seed commit");
    id
}

fn assert_not_found(e: &EvidenceError) {
    assert_eq!(
        e.code(),
        core_lib::finance::context::error::RESOURCE_NOT_FOUND,
        "expected RESOURCE_NOT_FOUND, got {e:?}"
    );
}

fn assert_forbidden(e: &EvidenceError) {
    assert_eq!(
        e.code(),
        core_lib::finance::context::error::FORBIDDEN,
        "expected FORBIDDEN, got {e:?}"
    );
}

async fn count_where(table: String, where_sql: &str, harness: &FinanceHarness) -> i64 {
    let pool = harness.pool_conn().await;
    let sql = format!("SELECT COUNT(*)::text AS n FROM {table} {where_sql}");
    let row = pool
        .query_one(Statement::from_string(sea_orm::DbBackend::Postgres, sql))
        .await
        .expect("count query")
        .expect("row");
    row.try_get::<String>("", "n").unwrap().parse().unwrap()
}

// ---------------------------------------------------------------------------
// §9.3 — deterministic ids + per-scope dedupe
// ---------------------------------------------------------------------------

#[tokio::test]
async fn record_is_deterministic_and_dedupes_per_scope() {
    if skip() {
        return;
    }
    let fx = fixture("ev-dedupe").await.expect("docker");

    let first = record(&fx, &fx.owner_ctx, record_input(7)).await;
    assert!(!first.deduplicated);
    assert_eq!(first.version.version_no, 1);

    // Byte-identical content in the same scope answers the same identity —
    // no second object, no second version.
    let again = record(&fx, &fx.owner_ctx, record_input(7)).await;
    assert!(again.deduplicated);
    assert_eq!(again.object.evidence_id, first.object.evidence_id);
    assert_eq!(
        count_where(fx.tenant.table("evidence_versions"), "", &fx.harness).await,
        1
    );

    // Different content derives a different id in the same scope.
    let other = record(&fx, &fx.owner_ctx, record_input(8)).await;
    assert_ne!(other.object.evidence_id, first.object.evidence_id);

    // Same bytes under a different book pin derive a different id.
    let book2 = seed_book(&fx, "MGMT").await;
    let mut scoped = record_input(7);
    scoped.book_id = Some(book2);
    let pinned = record(&fx, &fx.entity_ctx, scoped).await;
    assert_ne!(pinned.object.evidence_id, first.object.evidence_id);

    // Same bytes in a different tenant derive a different id (entity scope
    // is part of the identity).
    let fx2 = fixture("ev-dedupe-b").await.expect("docker");
    let there = record(&fx2, &fx2.owner_ctx, record_input(7)).await;
    assert!(!there.deduplicated);
    assert_ne!(there.object.evidence_id, first.object.evidence_id);
}

#[tokio::test]
async fn record_validates_input_and_verifies_vault_source() {
    if skip() {
        return;
    }
    let fx = fixture("ev-vault").await.expect("docker");

    // Malformed checksum fails closed at the boundary.
    let ctx = fx.owner_ctx.clone();
    let mut bad = record_input(9);
    bad.checksum_sha256 = "not-hex".into();
    let e = in_tx(&fx, move |tx| {
        Box::pin(async move { objects::record(tx, &ctx, &bad).await })
    })
    .await
    .expect_err("bad checksum rejected");
    assert_forbidden(&e);

    // A vault pointer to a media row that does not exist fails closed.
    let ctx = fx.owner_ctx.clone();
    let mut ghost = record_input(9);
    ghost.source_media_object_id = Some(Uuid::new_v4());
    let e = in_tx(&fx, move |tx| {
        Box::pin(async move { objects::record(tx, &ctx, &ghost).await })
    })
    .await
    .expect_err("ghost media rejected");
    assert_not_found(&e);

    // A real media row whose declared locator/checksum disagree is rejected.
    let (media_id, _bucket, _key, _sum) = seed_media(&fx, 42).await;
    let ctx = fx.owner_ctx.clone();
    let mut wrong = record_input(9);
    wrong.source_media_object_id = Some(media_id);
    let e = in_tx(&fx, move |tx| {
        Box::pin(async move { objects::record(tx, &ctx, &wrong).await })
    })
    .await
    .expect_err("locator/checksum mismatch rejected");
    assert_forbidden(&e);

    // Declared exactly right — records fine.
    let (media_id, bucket, key, sum) = seed_media(&fx, 43).await;
    let mut ok = record_input(43);
    ok.source_media_object_id = Some(media_id);
    ok.source_bucket = bucket;
    ok.source_object_key = key;
    ok.checksum_sha256 = sum;
    record(&fx, &fx.owner_ctx, ok).await;
}

// ---------------------------------------------------------------------------
// §9.3/§9.5 — write-once payloads, append-only versions, no delete API
// ---------------------------------------------------------------------------

#[tokio::test]
async fn payloads_are_write_once_and_never_deleted() {
    if skip() {
        return;
    }
    let fx = fixture("ev-immutable").await.expect("docker");
    let obj = record(&fx, &fx.owner_ctx, record_input(11)).await;
    let id = obj.object.evidence_id;

    // Payload columns are frozen by trigger.
    for (col, val) in [
        ("document_type", "'OTHER'".to_string()),
        ("checksum_sha256", format!("'{}'", checksum(99))),
        ("entity_id", format!("'{}'", Uuid::new_v4())),
        ("detail", "'{}'::jsonb".to_string()),
    ] {
        let e = in_tx(&fx, move |tx| {
            let sql =
                format!("UPDATE evidence_objects SET {col} = {val} WHERE evidence_id = '{id}'");
            Box::pin(async move {
                tx.execute(Statement::from_string(
                    sea_orm::DatabaseBackend::Postgres,
                    sql,
                ))
                .await
                .map(|_| ())
                .map_err(|_| EvidenceError::retryable("trigger"))
            })
        })
        .await;
        assert!(e.is_err(), "update of {col} must be rejected");
    }

    // row_version must advance by exactly one when it changes at all.
    let e = in_tx(&fx, move |tx| {
        Box::pin(async move {
            tx.execute(Statement::from_string(
                sea_orm::DatabaseBackend::Postgres,
                format!(
                    "UPDATE evidence_objects SET row_version = row_version + 2 \
                     WHERE evidence_id = '{id}'"
                ),
            ))
            .await
            .map(|_| ())
            .map_err(|_| EvidenceError::retryable("trigger"))
        })
    })
    .await;
    assert!(e.is_err(), "row_version +2 must be rejected");

    // DELETE is not an operation — audit-trail preservation.
    let e = in_tx(&fx, move |tx| {
        Box::pin(async move {
            tx.execute(Statement::from_string(
                sea_orm::DatabaseBackend::Postgres,
                format!("DELETE FROM evidence_objects WHERE evidence_id = '{id}'"),
            ))
            .await
            .map(|_| ())
            .map_err(|_| EvidenceError::retryable("trigger"))
        })
    })
    .await;
    assert!(e.is_err(), "delete must be rejected");

    // Legal hold + redaction are the only sanctioned lifecycle writes.
    let ctx = fx.owner_ctx.clone();
    in_tx(&fx, move |tx| {
        Box::pin(async move {
            lifecycle::set_legal_hold(
                tx,
                &ctx,
                &SetHoldInput {
                    evidence_id: id,
                    legal_hold: true,
                    expected_version: obj.object.row_version,
                },
            )
            .await
        })
    })
    .await
    .expect("hold");
    let ctx = fx.owner_ctx.clone();
    let e = in_tx(&fx, move |tx| {
        Box::pin(async move {
            lifecycle::redact(
                tx,
                &ctx,
                &RedactInput {
                    evidence_id: id,
                    reason: "gdpr".into(),
                    expected_version: obj.object.row_version + 1,
                },
            )
            .await
        })
    })
    .await
    .expect_err("legal hold blocks redaction");
    assert_forbidden(&e);
}

#[tokio::test]
async fn versions_append_only_and_dedupe_identical_content() {
    if skip() {
        return;
    }
    let fx = fixture("ev-versions").await.expect("docker");
    let obj = record(&fx, &fx.owner_ctx, record_input(12)).await;
    let id = obj.object.evidence_id;

    // Same checksum as the latest version → dedupe, no new row.
    let ctx = fx.owner_ctx.clone();
    let dup = in_tx(&fx, move |tx| {
        Box::pin(async move {
            versions::append(
                tx,
                &ctx,
                &AppendVersionInput {
                    evidence_id: id,
                    content_checksum: checksum(12),
                    size_bytes: None,
                    media_object_id: None,
                    parser_name: None,
                    parser_version: None,
                    detail: serde_json::json!({}),
                },
            )
            .await
        })
    })
    .await
    .expect("append dedupe");
    assert!(dup.deduplicated);

    // New content lands as v2.
    let ctx = fx.owner_ctx.clone();
    let v2 = in_tx(&fx, move |tx| {
        Box::pin(async move {
            versions::append(
                tx,
                &ctx,
                &AppendVersionInput {
                    evidence_id: id,
                    content_checksum: checksum(120),
                    size_bytes: Some(8192),
                    media_object_id: None,
                    parser_name: Some("tesseract".into()),
                    parser_version: Some("5.3".into()),
                    detail: serde_json::json!({}),
                },
            )
            .await
        })
    })
    .await
    .expect("append v2");
    assert!(!v2.deduplicated);
    assert_eq!(v2.version.version_no, 2);

    // Version rows are immutable.
    let vid = v2.version.version_id;
    let e = in_tx(&fx, move |tx| {
        Box::pin(async move {
            tx.execute(Statement::from_string(
                sea_orm::DatabaseBackend::Postgres,
                format!("DELETE FROM evidence_versions WHERE version_id = '{vid}'"),
            ))
            .await
            .map(|_| ())
            .map_err(|_| EvidenceError::retryable("trigger"))
        })
    })
    .await;
    assert!(e.is_err(), "version delete must be rejected");

    // Version list is newest-first.
    let ctx = fx.owner_ctx.clone();
    let page = in_tx(&fx, move |tx| {
        Box::pin(async move { versions::list(tx, &ctx, id, None, 10).await })
    })
    .await
    .expect("version page");
    let nos: Vec<i32> = page.versions.iter().map(|v| v.version_no).collect();
    assert_eq!(nos, vec![2, 1]);
}

// ---------------------------------------------------------------------------
// §9.4 — typed append-only provenance edges
// ---------------------------------------------------------------------------

#[tokio::test]
async fn links_are_typed_append_only_edges() {
    if skip() {
        return;
    }
    let fx = fixture("ev-links").await.expect("docker");
    let obj = record(&fx, &fx.owner_ctx, record_input(13)).await;
    let receipt = journal_receipt(&fx, "link-receipt").await;

    let out = append_link(
        &fx,
        &fx.owner_ctx,
        link_input(
            obj.object.evidence_id,
            LinkKind::Supporting,
            TargetKind::CommandReceipt,
            receipt,
        ),
    )
    .await
    .expect("assert link");
    assert!(!out.deduplicated);
    assert_eq!(out.link.status.as_str(), "ASSERTED");

    // Re-asserting the identical edge dedupes.
    let dup = append_link(
        &fx,
        &fx.owner_ctx,
        link_input(
            obj.object.evidence_id,
            LinkKind::Supporting,
            TargetKind::CommandReceipt,
            receipt,
        ),
    )
    .await
    .expect("dup edge");
    assert!(dup.deduplicated);
    assert_eq!(dup.link.link_id, out.link.link_id);

    // Verify is a one-way ASSERTED→VERIFIED transition.
    let link_id = out.link.link_id;
    let ctx = fx.owner_ctx.clone();
    let verified = in_tx(&fx, move |tx| {
        Box::pin(async move { links::verify(tx, &ctx, link_id).await })
    })
    .await
    .expect("verify");
    assert_eq!(verified.status.as_str(), "VERIFIED");
    assert!(verified.verified_at.is_some());

    let ctx = fx.owner_ctx.clone();
    let e = in_tx(&fx, move |tx| {
        Box::pin(async move { links::verify(tx, &ctx, link_id).await })
    })
    .await
    .expect_err("second verify rejected");
    assert_forbidden(&e);

    // Edge identity columns and status are frozen; delete is forbidden.
    for sql in [
        format!("UPDATE evidence_links SET link_kind = 'SUPERSEDES' WHERE link_id = '{link_id}'"),
        format!("UPDATE evidence_links SET status = 'ASSERTED' WHERE link_id = '{link_id}'"),
        format!("DELETE FROM evidence_links WHERE link_id = '{link_id}'"),
    ] {
        let e = in_tx(&fx, move |tx| {
            let sql = sql.clone();
            Box::pin(async move {
                tx.execute(Statement::from_string(
                    sea_orm::DatabaseBackend::Postgres,
                    sql,
                ))
                .await
                .map(|_| ())
                .map_err(|_| EvidenceError::retryable("trigger"))
            })
        })
        .await;
        assert!(e.is_err(), "edge mutation must be rejected");
    }
}

#[tokio::test]
async fn effect_links_address_ordinals() {
    if skip() {
        return;
    }
    let fx = fixture("ev-fxlink").await.expect("docker");
    let obj = record(&fx, &fx.owner_ctx, record_input(14)).await;
    let receipt = journal_receipt(&fx, "fx-receipt").await;

    // The noop handler writes zero command_effects rows — seed one so the
    // ordinal target exists.
    let ht = fx.harness.begin_tx(&fx.tenant).await;
    ht.exec(&format!(
        "INSERT INTO command_effects (effect_id, command_id, ordinal, effect_kind, \
         effect_key, target_book_id, target, request_digest, outcome, result_ref) \
         VALUES ('{}', '{receipt}', 0, 'LEDGER_EVENT', 'le:0', '{}', 'book', \
         REPEAT('a', 64), 'SUCCEEDED', '{}')",
        Uuid::new_v4(),
        fx.book_id,
        Uuid::new_v4()
    ))
    .await
    .expect("effect seed");
    ht.commit().await.unwrap();

    // CommandEffect without an ordinal is refused at the boundary.
    let e = append_link(
        &fx,
        &fx.owner_ctx,
        link_input(
            obj.object.evidence_id,
            LinkKind::Supporting,
            TargetKind::CommandEffect,
            receipt,
        ),
    )
    .await
    .expect_err("ordinal required");
    assert_forbidden(&e);

    // With the ordinal the edge lands and is resolvable.
    let mut li = link_input(
        obj.object.evidence_id,
        LinkKind::Supporting,
        TargetKind::CommandEffect,
        receipt,
    );
    li.effect_index = Some(0);
    let linked = append_link(&fx, &fx.owner_ctx, li)
        .await
        .expect("effect link");
    assert_eq!(linked.link.effect_index, Some(0));

    let resolved = service::resolve_ref(
        &fx.harness.registry,
        &fx.owner_ctx,
        ContextRef {
            kind: TargetKind::CommandEffect,
            id: receipt,
            effect_index: Some(0),
            version_locator: None,
        },
        false,
    )
    .await
    .expect("resolve effect");
    assert!(resolved.citation.starts_with("fx:cmd:"));

    // A different ordinal on the same command is a distinct edge target.
    let e = service::resolve_ref(
        &fx.harness.registry,
        &fx.owner_ctx,
        ContextRef {
            kind: TargetKind::CommandEffect,
            id: receipt,
            effect_index: Some(9),
            version_locator: None,
        },
        false,
    )
    .await
    .expect_err("unknown ordinal fails closed");
    assert_not_found(&e);
}

// ---------------------------------------------------------------------------
// §9.8 — safe context references: fail closed, never leak
// ---------------------------------------------------------------------------

#[tokio::test]
async fn cross_scope_references_fail_closed_without_leak() {
    if skip() {
        return;
    }
    let fx = fixture("ev-oracle").await.expect("docker");
    let obj = record(&fx, &fx.owner_ctx, record_input(15)).await;

    // A receipt owned by a different entity, fabricated in this tenant.
    let foreign = foreign_receipt(&fx, "foreign-1", Uuid::new_v4(), Some(fx.book_id)).await;

    // Linking to it fails closed — identical error to a nonexistent id.
    let e_foreign = append_link(
        &fx,
        &fx.owner_ctx,
        link_input(
            obj.object.evidence_id,
            LinkKind::Supporting,
            TargetKind::CommandReceipt,
            foreign,
        ),
    )
    .await
    .expect_err("foreign receipt rejected");
    let e_missing = append_link(
        &fx,
        &fx.owner_ctx,
        link_input(
            obj.object.evidence_id,
            LinkKind::Supporting,
            TargetKind::CommandReceipt,
            Uuid::new_v4(),
        ),
    )
    .await
    .expect_err("missing receipt rejected");
    assert_not_found(&e_foreign);
    assert_not_found(&e_missing);
    assert_eq!(e_foreign.code(), e_missing.code(), "no oracle");

    // resolve_ref returns the identical vocabulary error either way.
    for target in [foreign, Uuid::new_v4()] {
        let e = service::resolve_ref(
            &fx.harness.registry,
            &fx.owner_ctx,
            ContextRef {
                kind: TargetKind::CommandReceipt,
                id: target,
                effect_index: None,
                version_locator: None,
            },
            false,
        )
        .await
        .expect_err("out-of-scope/missing resolves closed");
        assert_eq!(
            e.code(),
            core_lib::finance::context::error::RESOURCE_NOT_FOUND
        );
    }

    // Batch resolution is per-element — a bad ref doesn't poison the batch.
    let good = journal_receipt(&fx, "good-receipt").await;
    let results = service::resolve_refs(
        &fx.harness.registry,
        &fx.owner_ctx,
        vec![
            ContextRef {
                kind: TargetKind::CommandReceipt,
                id: good,
                effect_index: None,
                version_locator: None,
            },
            ContextRef {
                kind: TargetKind::CommandReceipt,
                id: foreign,
                effect_index: None,
                version_locator: None,
            },
        ],
        false,
    )
    .await
    .expect("batch");
    assert!(results[0].is_ok());
    assert!(results[1].is_err());
}

#[tokio::test]
async fn book_bound_contexts_fail_closed_on_other_books() {
    if skip() {
        return;
    }
    let fx = fixture("ev-book").await.expect("docker");

    // A receipt pinned to a SECONDARY book in the same entity.
    let mgmt = seed_book(&fx, "MGMT").await;
    let other_book_receipt = foreign_receipt(&fx, "other-book", fx.entity_id, Some(mgmt)).await;

    // The GL-bound ctx cannot see it…
    let e = service::resolve_ref(
        &fx.harness.registry,
        &fx.owner_ctx,
        ContextRef {
            kind: TargetKind::CommandReceipt,
            id: other_book_receipt,
            effect_index: None,
            version_locator: None,
        },
        false,
    )
    .await
    .expect_err("other-book receipt fails closed");
    assert_not_found(&e);

    // …while the entity-wide ctx can.
    let resolved = service::resolve_ref(
        &fx.harness.registry,
        &fx.entity_ctx,
        ContextRef {
            kind: TargetKind::CommandReceipt,
            id: other_book_receipt,
            effect_index: None,
            version_locator: None,
        },
        false,
    )
    .await
    .expect("entity ctx sees it");
    assert!(resolved.citation.starts_with("cmd:"));

    // Evidence pinned to MGMT is invisible to the GL-bound ctx, visible to
    // a ctx bound to MGMT and to the entity-wide ctx.
    let mut pinned_input = record_input(17);
    pinned_input.book_id = Some(mgmt);
    let pinned = record(&fx, &fx.entity_ctx, pinned_input).await;

    let e = service::resolve_ref(
        &fx.harness.registry,
        &fx.owner_ctx,
        ContextRef {
            kind: TargetKind::EvidenceObject,
            id: pinned.object.evidence_id,
            effect_index: None,
            version_locator: None,
        },
        false,
    )
    .await
    .expect_err("other-book evidence fails closed");
    assert_not_found(&e);

    let mgmt_ctx = authorization::resolve_rest(
        &fx.harness.registry,
        &fx.tenant.ctx(&fx.owner.to_string()),
        &authorization::RequestSelection {
            entity_id: Some(fx.entity_id),
            book_id: Some(mgmt),
            correlation_id: None,
            causation_id: None,
        },
    )
    .await
    .expect("mgmt ctx");
    let ok = service::resolve_ref(
        &fx.harness.registry,
        &mgmt_ctx,
        ContextRef {
            kind: TargetKind::EvidenceObject,
            id: pinned.object.evidence_id,
            effect_index: None,
            version_locator: None,
        },
        false,
    )
    .await
    .expect("same-book ctx resolves");
    assert!(ok.citation.starts_with("evd:"));
}

// ---------------------------------------------------------------------------
// §9.4 — supersession is explicit, never mutation; cycles are refused
// ---------------------------------------------------------------------------

#[tokio::test]
async fn supersedes_chains_and_cycle_rejection() {
    if skip() {
        return;
    }
    let fx = fixture("ev-supersede").await.expect("docker");
    let a = record(&fx, &fx.owner_ctx, record_input(20)).await;
    let b = record(&fx, &fx.owner_ctx, record_input(21)).await;

    // B supersedes A — an explicit edge, not a mutation of A.
    let edge = append_link(
        &fx,
        &fx.owner_ctx,
        link_input(
            b.object.evidence_id,
            LinkKind::Supersedes,
            TargetKind::EvidenceObject,
            a.object.evidence_id,
        ),
    )
    .await
    .expect("supersedes edge");
    assert_eq!(edge.link.link_kind.as_str(), "SUPERSEDES");

    // Self-supersession is refused.
    let e = append_link(
        &fx,
        &fx.owner_ctx,
        link_input(
            a.object.evidence_id,
            LinkKind::Supersedes,
            TargetKind::EvidenceObject,
            a.object.evidence_id,
        ),
    )
    .await
    .expect_err("self-supersede refused");
    assert_forbidden(&e);

    // Closing the cycle (A supersedes B after B superseded A) is refused.
    let e = append_link(
        &fx,
        &fx.owner_ctx,
        link_input(
            a.object.evidence_id,
            LinkKind::Supersedes,
            TargetKind::EvidenceObject,
            b.object.evidence_id,
        ),
    )
    .await
    .expect_err("cycle refused");
    assert_forbidden(&e);

    // SUPERSEDES only targets evidence objects — a receipt target is a
    // boundary error, not a scope error.
    let receipt = journal_receipt(&fx, "sup-target").await;
    let e = append_link(
        &fx,
        &fx.owner_ctx,
        link_input(
            a.object.evidence_id,
            LinkKind::Supersedes,
            TargetKind::CommandReceipt,
            receipt,
        ),
    )
    .await
    .expect_err("non-evidence supersede target refused");
    assert_forbidden(&e);

    // A was never mutated — its row is unchanged.
    let ctx = fx.owner_ctx.clone();
    let aid = a.object.evidence_id;
    let row = in_tx(&fx, move |tx| {
        Box::pin(async move { objects::fetch_in_scope(tx, &ctx, aid).await })
    })
    .await
    .expect("fetch A");
    assert_eq!(row.checksum_sha256, checksum(20));
    assert!(row.redacted_at.is_none());
}

// ---------------------------------------------------------------------------
// §9.6 — extraction runs preserve the parser's words; review is a single
// transition into a separate column
// ---------------------------------------------------------------------------

#[tokio::test]
async fn extraction_preserves_original_and_reviews_once() {
    if skip() {
        return;
    }
    let fx = fixture("ev-extract").await.expect("docker");
    let obj = record(&fx, &fx.owner_ctx, record_input(22)).await;
    let version_id = obj.version.version_id;

    let input = RecordExtractionInput {
        evidence_version_id: version_id,
        parser_name: "layout-lm".into(),
        parser_version: "2.1".into(),
        model_name: Some("finparse-v9".into()),
        model_version: Some("9.4".into()),
        status: ExtractionStatus::Completed,
        extracted_fields: serde_json::json!({"total": "100.00", "vendor": "Acme"}),
        field_confidences: serde_json::json!({"total": 0.62, "vendor": 0.99}),
        source_refs: serde_json::json!([{"page": 1}]),
        warnings: serde_json::json!([]),
    };
    let ctx = fx.owner_ctx.clone();
    let rec = input.clone();
    let run = in_tx(&fx, move |tx| {
        let input = rec;
        Box::pin(async move { extraction::record(tx, &ctx, &input).await })
    })
    .await
    .expect("extraction");
    assert!(!run.deduplicated);
    // Low field confidence requires human confirmation (§9.6).
    assert!(run.run.requires_confirmation());

    // Identical parser+output signature dedupes.
    let ctx = fx.owner_ctx.clone();
    let dup = in_tx(&fx, move |tx| {
        let input = input.clone();
        Box::pin(async move { extraction::record(tx, &ctx, &input).await })
    })
    .await
    .expect("dup run");
    assert!(dup.deduplicated);
    assert_eq!(dup.run.run_id, run.run.run_id);

    // A corrected review lands in corrected_fields — extracted_fields is
    // never touched.
    let run_id = run.run.run_id;
    let ctx = fx.owner_ctx.clone();
    in_tx(&fx, move |tx| {
        Box::pin(async move {
            extraction::review(
                tx,
                &ctx,
                &ReviewExtractionInput {
                    run_id,
                    decision: ReviewDecision::Corrected,
                    corrected_fields: Some(serde_json::json!({"total": "101.00"})),
                },
            )
            .await
        })
    })
    .await
    .expect("review");

    let reviewed = service::get_extraction_run(&fx.harness.registry, &fx.owner_ctx, run_id)
        .await
        .expect("fetch run");
    assert_eq!(
        reviewed.extracted_fields["total"],
        serde_json::json!("100.00"),
        "original parser output preserved"
    );
    assert_eq!(
        reviewed.corrected_fields.as_ref().unwrap()["total"],
        serde_json::json!("101.00")
    );
    assert_eq!(reviewed.review_decision.unwrap().as_str(), "CORRECTED");
    assert!(!reviewed.requires_confirmation());

    // Review is a single transition.
    let ctx = fx.owner_ctx.clone();
    let e = in_tx(&fx, move |tx| {
        Box::pin(async move {
            extraction::review(
                tx,
                &ctx,
                &ReviewExtractionInput {
                    run_id,
                    decision: ReviewDecision::Confirmed,
                    corrected_fields: None,
                },
            )
            .await
        })
    })
    .await
    .expect_err("second review rejected");
    assert_forbidden(&e);
}

async fn review_receipt_run(fx: &Fx, seed: u64) -> Uuid {
    let obj = record(fx, &fx.owner_ctx, record_input(seed)).await;
    let ctx = fx.owner_ctx.clone();
    let input = RecordExtractionInput {
        evidence_version_id: obj.version.version_id,
        parser_name: "receipt-regression".into(),
        parser_version: "1".into(),
        model_name: None,
        model_version: None,
        status: ExtractionStatus::Completed,
        extracted_fields: serde_json::json!({"total": "100.0000", "vendor": "Original vendor"}),
        field_confidences: serde_json::json!({"total": 0.6}),
        source_refs: serde_json::json!([{"page": 1, "quote": "Original vendor 100.0000"}]),
        warnings: serde_json::json!([]),
    };
    in_tx(fx, move |tx| {
        Box::pin(async move { extraction::record(tx, &ctx, &input).await })
    })
    .await
    .expect("review fixture extraction")
    .run
    .run_id
}

/// The actual pre-fix envelope omitted corrected_fields. Commit it through
/// the canonical UoW rather than inserting or rewriting a receipt row.
fn legacy_review_envelope(
    fx: &Fx,
    key: &str,
    input: &ReviewExtractionInput,
) -> core_lib::finance::commands::CommandEnvelope {
    core_lib::finance::commands::CommandEnvelope {
        command_type: service::OP_EXTRACTION_REVIEW.into(),
        contract_version: 1,
        idempotency_key: key.into(),
        entity_id: fx.entity_id,
        book_id: fx.owner_ctx.book_id(),
        target: Some(core_lib::finance::commands::CommandTarget {
            resource_kind: "extraction_run".into(),
            resource_id: input.run_id.to_string(),
            expected_version: None,
        }),
        payload: serde_json::json!({
            "run_id": input.run_id.to_string(), "decision": input.decision.as_str(),
        }),
        source_refs: vec![],
        correlation_id: fx.owner_ctx.correlation_id().map(str::to_string),
        causation_id: fx.owner_ctx.causation_id().map(str::to_string),
        approval_id: None,
        policy_revision: None,
        claim_id: None,
        posting: None,
    }
}

#[tokio::test]
async fn review_receipt_binds_corrected_fields_and_preserves_original() {
    if skip() {
        return;
    }
    let fx = fixture("ev-review-digest").await.expect("docker");
    let run_id = review_receipt_run(&fx, 220).await;
    let review = ReviewExtractionInput {
        run_id,
        decision: ReviewDecision::Corrected,
        corrected_fields: Some(serde_json::json!({"total": "101.0000", "vendor": ""})),
    };
    let first = service::review_extraction(
        &fx.harness.registry,
        &fx.owner_ctx,
        "corrected-fields",
        review.clone(),
    )
    .await
    .expect("first corrected review");
    let Execution::Committed { receipt, effects } = first else {
        panic!("first review must commit")
    };
    assert_eq!(receipt.state.as_str(), "SUCCEEDED");
    assert_eq!(effects.len(), 1);
    let replay = service::review_extraction(
        &fx.harness.registry,
        &fx.owner_ctx,
        "corrected-fields",
        review.clone(),
    )
    .await
    .expect("identical corrected review replays");
    let Execution::Replay {
        receipt: replay,
        effects: replay_effects,
    } = replay
    else {
        panic!("identical review must replay")
    };
    assert_eq!(replay.command_id, receipt.command_id);
    assert_eq!(replay.payload_digest, receipt.payload_digest);
    assert_eq!(replay.result, receipt.result);
    assert_eq!(replay_effects.len(), effects.len());
    for fields in [
        serde_json::json!({"total": "102.0000", "vendor": ""}),
        serde_json::json!({"total": "101.0000", "vendor": "Changed vendor"}),
    ] {
        let mut changed = review.clone();
        changed.corrected_fields = Some(fields);
        let error = service::review_extraction(
            &fx.harness.registry,
            &fx.owner_ctx,
            "corrected-fields",
            changed,
        )
        .await
        .expect_err("changed correction cannot replay the prior review");
        assert_eq!(error.code(), "IDEMPOTENCY_CONFLICT");
    }
    let stored = service::get_extraction_run(&fx.harness.registry, &fx.owner_ctx, run_id)
        .await
        .expect("stored extraction");
    assert_eq!(
        stored.extracted_fields,
        serde_json::json!({"total": "100.0000", "vendor": "Original vendor"})
    );
    assert_eq!(stored.corrected_fields, review.corrected_fields);
    assert_eq!(
        stored.source_refs,
        serde_json::json!([{"page": 1, "quote": "Original vendor 100.0000"}])
    );
}

#[tokio::test]
async fn legacy_review_receipts_replay_only_the_original_review_and_scope() {
    if skip() {
        return;
    }
    let fx = fixture("ev-review-legacy").await.expect("docker");
    let other = Uuid::new_v4();
    identity::grant_entity_membership(
        &fx.harness.registry,
        fx.owner,
        fx.entity_id,
        other,
        "COMPANY_OWNER",
        &OWNER_SCOPES
            .iter()
            .map(|scope| scope.to_string())
            .collect::<Vec<_>>(),
    )
    .await
    .expect("second authorized reviewer");
    let other_ctx = authorization::resolve_rest(
        &fx.harness.registry,
        &fx.tenant.ctx(&other.to_string()),
        &authorization::RequestSelection {
            entity_id: Some(fx.entity_id),
            book_id: Some(fx.book_id),
            correlation_id: None,
            causation_id: None,
        },
    )
    .await
    .expect("second reviewer context");
    let other_run_id = review_receipt_run(&fx, 239).await;
    for (index, decision, corrected_fields) in [
        (
            0,
            ReviewDecision::Corrected,
            Some(serde_json::json!({"total": "101.0000"})),
        ),
        (1, ReviewDecision::Confirmed, None),
        (2, ReviewDecision::Rejected, None),
    ] {
        let run_id = review_receipt_run(&fx, 230 + index).await;
        let key = format!("legacy-review-{index}");
        let review = ReviewExtractionInput {
            run_id,
            decision,
            corrected_fields,
        };
        let env = legacy_review_envelope(&fx, &key, &review);
        let original_digest = env.payload_digest();
        let input = review.clone();
        let committed = uow::execute(&fx.harness.registry, &fx.owner_ctx, env, move |tx, inv| {
            Box::pin(async move {
                let run = extraction::review(tx, &inv.context, &input).await.map_err(CommandError::from)?;
                Ok(uow::succeeded(
                    serde_json::json!({"run_id": run.run_id.to_string(), "review_decision": run.review_decision.map(|d| d.as_str())}),
                    vec![BusinessId { kind: "extraction_run".into(), id: run.run_id.to_string() }],
                    vec![NewEffect {
                        effect_kind: service::EFFECT_EXTRACTION_RUN.into(),
                        effect_key: format!("extraction_run:{}:review", run.run_id),
                        target_book_id: None,
                        target: Some(run.run_id.to_string()),
                        request_digest: None,
                        outcome: OutcomeKind::Succeeded,
                        result_ref: Some(run.run_id.to_string()),
                    }],
                ))
            })
        }).await.expect("old-format review commits through UoW");
        let Execution::Committed {
            receipt: original,
            effects: original_effects,
        } = committed
        else {
            panic!("old review must commit")
        };
        let replay =
            service::review_extraction(&fx.harness.registry, &fx.owner_ctx, &key, review.clone())
                .await
                .expect("lawful legacy review retry");
        let Execution::Replay {
            receipt: replay,
            effects: replay_effects,
        } = replay
        else {
            panic!("legacy review retry must preserve its receipt")
        };
        assert_eq!(replay.command_id, original.command_id);
        assert_eq!(replay.payload_digest, original_digest);
        assert_eq!(replay.result, original.result);
        assert_eq!(replay.business_ids, original.business_ids);
        assert_eq!(original_effects.len(), 1);
        assert_eq!(replay_effects.len(), original_effects.len());

        let changed = ReviewExtractionInput {
            run_id,
            decision: ReviewDecision::Corrected,
            corrected_fields: Some(serde_json::json!({"total": "999.0000"})),
        };
        let error = service::review_extraction(&fx.harness.registry, &fx.owner_ctx, &key, changed)
            .await
            .expect_err("different human values do not inherit a legacy receipt");
        assert_eq!(error.code(), "IDEMPOTENCY_CONFLICT");
        let mut other_run = review.clone();
        other_run.run_id = other_run_id;
        let error =
            service::review_extraction(&fx.harness.registry, &fx.owner_ctx, &key, other_run)
                .await
                .expect_err("a different source run cannot match the legacy digest");
        assert_eq!(error.code(), "IDEMPOTENCY_CONFLICT");
        let error =
            service::review_extraction(&fx.harness.registry, &other_ctx, &key, review.clone())
                .await
                .expect_err("another principal cannot inherit the receipt");
        // Corrected requests retain the new digest when legacy ownership
        // fails. Null corrections keep the old digest; the UoW then rejects
        // the actor directly. Both paths must withhold the recorded result.
        assert_eq!(
            error.code(),
            if review.corrected_fields.is_some() {
                "IDEMPOTENCY_CONFLICT"
            } else {
                "FORBIDDEN"
            }
        );
        let error =
            service::review_extraction(&fx.harness.registry, &fx.entity_ctx, &key, review.clone())
                .await
                .expect_err("a different book binding cannot inherit the receipt");
        assert_eq!(error.code(), "IDEMPOTENCY_CONFLICT");
        let stored = service::get_extraction_run(&fx.harness.registry, &fx.owner_ctx, run_id)
            .await
            .expect("original extraction remains readable");
        assert_eq!(
            stored.extracted_fields,
            serde_json::json!({"total": "100.0000", "vendor": "Original vendor"})
        );
        assert_eq!(stored.corrected_fields, review.corrected_fields);
        assert_eq!(stored.review_decision, Some(decision));
    }
}

#[tokio::test]
async fn legacy_unsuccessful_review_receipt_cannot_acknowledge_another_review() {
    if skip() {
        return;
    }
    let fx = fixture("ev-review-failed").await.expect("docker");
    for (index, outcome) in [
        (0, OutcomeKind::Failed),
        (1, OutcomeKind::Denied),
        (2, OutcomeKind::Ambiguous),
    ] {
        let run_id = review_receipt_run(&fx, 240 + index).await;
        let review = ReviewExtractionInput {
            run_id,
            decision: ReviewDecision::Corrected,
            corrected_fields: Some(serde_json::json!({"total": "101.0000"})),
        };
        let key = format!("legacy-unsuccessful-{index}");
        let env = legacy_review_envelope(&fx, &key, &review);
        uow::execute(
            &fx.harness.registry,
            &fx.owner_ctx,
            env,
            move |_tx, _inv| {
                Box::pin(async move {
                    Ok(uow::recorded(
                        outcome,
                        "DEPENDENCY_UNAVAILABLE",
                        "synthetic_review_failure",
                        serde_json::json!({}),
                    ))
                })
            },
        )
        .await
        .expect("terminal old-format receipt");
        service::review_extraction(
            &fx.harness.registry,
            &fx.owner_ctx,
            &format!("actual-review-{index}"),
            review.clone(),
        )
        .await
        .expect("review completed under a different command");
        let error = service::review_extraction(&fx.harness.registry, &fx.owner_ctx, &key, review)
            .await.expect_err("a failed/denied/ambiguous receipt never acknowledges another command's corrections");
        assert_eq!(error.code(), "IDEMPOTENCY_CONFLICT");
    }
}

// ---------------------------------------------------------------------------
// §9.7 — provenance chains + "what justifies this object"
// ---------------------------------------------------------------------------

#[tokio::test]
async fn provenance_walks_ancestors_and_descendants() {
    if skip() {
        return;
    }
    let fx = fixture("ev-prov").await.expect("docker");
    let receipt = journal_receipt(&fx, "prov-receipt").await;

    // e_v2 supersedes e_v1; e_v2 supports the receipt.
    let e_v1 = record(&fx, &fx.owner_ctx, record_input(30)).await;
    let e_v2 = record(&fx, &fx.owner_ctx, record_input(31)).await;
    for (kind, src, tk, tgt) in [
        (
            LinkKind::Supersedes,
            e_v2.object.evidence_id,
            TargetKind::EvidenceObject,
            e_v1.object.evidence_id,
        ),
        (
            LinkKind::Supporting,
            e_v2.object.evidence_id,
            TargetKind::CommandReceipt,
            receipt,
        ),
    ] {
        append_link(&fx, &fx.owner_ctx, link_input(src, kind, tk, tgt))
            .await
            .expect("edge");
    }

    // Upstream of the receipt: e_v2 (depth 1) and e_v1 behind it (depth 2).
    let chain = service::provenance_ancestors(
        &fx.harness.registry,
        &fx.owner_ctx,
        TargetKind::CommandReceipt,
        receipt,
        8,
        50,
    )
    .await
    .expect("ancestors");
    assert!(!chain.truncated);
    let ids: Vec<Uuid> = chain
        .nodes
        .iter()
        .filter_map(|n| n.evidence.as_ref().map(|e| e.evidence_id))
        .collect();
    assert!(ids.contains(&e_v2.object.evidence_id));
    assert!(ids.contains(&e_v1.object.evidence_id));

    // "What justifies this receipt" — the edge + the evidence joined.
    let page = service::links_for_target(
        &fx.harness.registry,
        &fx.owner_ctx,
        TargetKind::CommandReceipt,
        receipt,
        None,
        None,
        10,
    )
    .await
    .expect("links_for_target");
    assert_eq!(page.edges.len(), 1);
    assert_eq!(page.edges[0].evidence.evidence_id, e_v2.object.evidence_id);
    assert_eq!(page.edges[0].link.link_kind.as_str(), "SUPPORTING");

    // Downstream of e_v1: e_v2 supersedes it (depth 1), then the receipt
    // behind e_v2 (depth 2) resolved as a context ref.
    let down = service::provenance_descendants(
        &fx.harness.registry,
        &fx.owner_ctx,
        e_v1.object.evidence_id,
        8,
        50,
    )
    .await
    .expect("descendants");
    let kinds: Vec<String> = down
        .nodes
        .iter()
        .map(|n| n.link.link_kind.as_str().to_string())
        .collect();
    assert!(kinds.contains(&"SUPERSEDES".to_string()));
    assert!(down
        .nodes
        .iter()
        .any(|n| n.target.as_ref().map(|t| t.id) == Some(receipt)));
}

// ---------------------------------------------------------------------------
// §9.7 — keyset pagination
// ---------------------------------------------------------------------------

#[tokio::test]
async fn keyset_pagination_orders_and_exhausts() {
    if skip() {
        return;
    }
    let fx = fixture("ev-page").await.expect("docker");
    let mut ids = Vec::new();
    for seed in 50..55 {
        ids.push(
            record(&fx, &fx.owner_ctx, record_input(seed))
                .await
                .object
                .evidence_id,
        );
    }

    // Page size 2 → three pages, deterministic order, no repeats.
    let mut seen = Vec::new();
    let mut cursor = None;
    for _ in 0..4 {
        let page =
            service::list_objects(&fx.harness.registry, &fx.owner_ctx, None, cursor.clone(), 2)
                .await
                .expect("page");
        for o in &page.objects {
            assert!(!seen.contains(&o.evidence_id), "no dupes across pages");
            seen.push(o.evidence_id);
        }
        match &page.next_cursor {
            Some(c) => cursor = Some(c.clone()),
            None => break,
        }
    }
    assert_eq!(seen.len(), ids.len());

    // created_at ordering is DESC (newest first) — the last recorded object
    // leads page one.
    let first_page = service::list_objects(&fx.harness.registry, &fx.owner_ctx, None, None, 1)
        .await
        .expect("first page");
    assert_eq!(first_page.objects[0].evidence_id, *ids.last().unwrap());

    // Malformed cursors fail closed, not silently restart.
    let e = service::list_objects(
        &fx.harness.registry,
        &fx.owner_ctx,
        None,
        Some("!!!not-a-cursor".into()),
        2,
    )
    .await
    .expect_err("bad cursor rejected");
    assert_eq!(
        e.code(),
        core_lib::finance::context::error::RETRYABLE_CONFLICT
    );

    // Document-type filter composes with pagination.
    let mut typed = record_input(90);
    typed.document_type = "BANK_STATEMENT".into();
    record(&fx, &fx.owner_ctx, typed).await;
    let page = service::list_objects(
        &fx.harness.registry,
        &fx.owner_ctx,
        Some("BANK_STATEMENT".into()),
        None,
        10,
    )
    .await
    .expect("typed page");
    assert_eq!(page.objects.len(), 1);
    assert!(page.next_cursor.is_none());
}

// ---------------------------------------------------------------------------
// §9.5 — legal hold gates redaction; eligibility answers honestly
// ---------------------------------------------------------------------------

#[tokio::test]
async fn lifecycle_hold_redact_and_eligibility() {
    if skip() {
        return;
    }
    let fx = fixture("ev-life").await.expect("docker");

    // Standard evidence stays ineligible (retention) once recorded.
    let obj = record(&fx, &fx.owner_ctx, record_input(60)).await;
    let elig =
        service::deletion_eligibility(&fx.harness.registry, &fx.owner_ctx, obj.object.evidence_id)
            .await
            .expect("eligibility");
    assert!(!elig.eligible);
    assert!(elig.disposition.starts_with("retention_class"));

    // TRANSIENT + unlinked is eligible for minimization.
    let mut t = record_input(61);
    t.retention_class = RetentionClass::Transient;
    let transient = record(&fx, &fx.owner_ctx, t).await;
    let elig = service::deletion_eligibility(
        &fx.harness.registry,
        &fx.owner_ctx,
        transient.object.evidence_id,
    )
    .await
    .expect("transient eligibility");
    assert!(elig.eligible);

    // Hold → not eligible; release → redact → retrieval handle withheld.
    service::set_legal_hold(
        &fx.harness.registry,
        &fx.owner_ctx,
        "hold-1",
        SetHoldInput {
            evidence_id: transient.object.evidence_id,
            legal_hold: true,
            expected_version: transient.object.row_version,
        },
    )
    .await
    .expect("set hold");
    let elig = service::deletion_eligibility(
        &fx.harness.registry,
        &fx.owner_ctx,
        transient.object.evidence_id,
    )
    .await
    .expect("post-hold eligibility");
    assert_eq!(elig.disposition, "legal_hold");

    service::set_legal_hold(
        &fx.harness.registry,
        &fx.owner_ctx,
        "hold-2",
        SetHoldInput {
            evidence_id: transient.object.evidence_id,
            legal_hold: false,
            expected_version: transient.object.row_version + 1,
        },
    )
    .await
    .expect("release hold");
    service::redact(
        &fx.harness.registry,
        &fx.owner_ctx,
        "redact-1",
        RedactInput {
            evidence_id: transient.object.evidence_id,
            reason: "retention-expired".into(),
            expected_version: transient.object.row_version + 2,
        },
    )
    .await
    .expect("redact");

    let resolved = service::resolve_ref(
        &fx.harness.registry,
        &fx.owner_ctx,
        ContextRef {
            kind: TargetKind::EvidenceObject,
            id: transient.object.evidence_id,
            effect_index: None,
            version_locator: None,
        },
        true,
    )
    .await
    .expect("resolve redacted");
    assert_eq!(resolved.facts["redacted"], serde_json::json!(true));
    // Retrieval handles are withheld once redacted.
    assert!(resolved.retrieval_handle.is_none());

    // Optimistic concurrency: a stale row_version conflicts (§5 vocab).
    let e = service::redact(
        &fx.harness.registry,
        &fx.owner_ctx,
        "redact-2",
        RedactInput {
            evidence_id: transient.object.evidence_id,
            reason: "again".into(),
            expected_version: 1,
        },
    )
    .await
    .expect_err("stale version conflicts");
    assert_eq!(
        e.code(),
        core_lib::finance::context::error::VERSION_CONFLICT
    );
}

// ---------------------------------------------------------------------------
// §9.3 writes ride the UoW — receipts, effects, replay
// ---------------------------------------------------------------------------

#[tokio::test]
async fn writes_run_inside_the_uow() {
    if skip() {
        return;
    }
    let fx = fixture("ev-uow").await.expect("docker");

    let exec1 = service::record_document(
        &fx.harness.registry,
        &fx.owner_ctx,
        "reg-1",
        record_input(70),
    )
    .await
    .expect("record_document");
    let Execution::Committed { receipt, effects } = exec1 else {
        panic!("first execution commits")
    };
    assert_eq!(receipt.operation, service::OP_REGISTER);
    assert_eq!(receipt.state.as_str(), "SUCCEEDED");
    assert_eq!(receipt.entity_id, fx.entity_id);
    assert!(
        effects
            .iter()
            .any(|e| e.effect_kind == service::EFFECT_EVIDENCE_OBJECT),
        "EVIDENCE_OBJECT effect recorded"
    );
    assert!(
        effects
            .iter()
            .any(|e| e.effect_kind == service::EFFECT_EVIDENCE_VERSION),
        "EVIDENCE_VERSION effect recorded"
    );

    // Same idempotency key replays the recorded outcome — no second object.
    let exec2 = service::record_document(
        &fx.harness.registry,
        &fx.owner_ctx,
        "reg-1",
        record_input(70),
    )
    .await
    .expect("replay");
    assert!(matches!(exec2, Execution::Replay { .. }));
    assert_eq!(
        count_where(fx.tenant.table("evidence_objects"), "", &fx.harness).await,
        1
    );

    // The receipt itself is a resolvable link target (P06↔P09 seam).
    let resolved = service::resolve_ref(
        &fx.harness.registry,
        &fx.owner_ctx,
        ContextRef {
            kind: TargetKind::CommandReceipt,
            id: receipt.command_id,
            effect_index: None,
            version_locator: None,
        },
        false,
    )
    .await
    .expect("resolve own receipt");
    assert_eq!(
        resolved.facts["operation"],
        serde_json::json!("evidence.register")
    );

    // And evidence-write receipts can themselves be linked to.
    let obj = record(&fx, &fx.owner_ctx, record_input(71)).await;
    append_link(
        &fx,
        &fx.owner_ctx,
        link_input(
            obj.object.evidence_id,
            LinkKind::DerivedFrom,
            TargetKind::CommandReceipt,
            receipt.command_id,
        ),
    )
    .await
    .expect("link to evidence command receipt");
}

// ---------------------------------------------------------------------------
// concurrent same-identity writes race safely (unique + dedupe)
// ---------------------------------------------------------------------------

#[tokio::test]
async fn concurrent_identical_records_resolve_to_one_object() {
    if skip() {
        return;
    }
    let fx = fixture("ev-race").await.expect("docker");
    let gate = RaceGate::new(2);
    let reg_a = Arc::clone(&fx.harness.registry);
    let reg_b = Arc::clone(&fx.harness.registry);

    let ctx_a = fx.owner_ctx.clone();
    let ctx_b = fx.owner_ctx.clone();
    let g1 = gate.clone();
    let g2 = gate.clone();

    let a = tokio::spawn(async move {
        g1.wait().await;
        service::record_document(reg_a.as_ref(), &ctx_a, "race-a", record_input(80)).await
    });
    let b = tokio::spawn(async move {
        g2.wait().await;
        service::record_document(reg_b.as_ref(), &ctx_b, "race-b", record_input(80)).await
    });

    let (ra, rb) = tokio::join!(a, b);
    // Both commands may commit (different idempotency keys), but the kernel
    // dedupes on identity — exactly one object row exists.
    let mut committed = 0;
    for r in [ra.expect("a joins"), rb.expect("b joins")] {
        // a loser may surface RETRYABLE — acceptable
        if r.is_ok() {
            committed += 1;
        }
    }
    assert!(committed >= 1);
    assert_eq!(
        count_where(
            fx.tenant.table("evidence_objects"),
            &format!("WHERE checksum_sha256 = '{}'", checksum(80)),
            &fx.harness
        )
        .await,
        1,
        "concurrent identical writes dedupe to one row"
    );
}

// ---------------------------------------------------------------------------
// silo tenant — the kernel is identical off-pool
// ---------------------------------------------------------------------------

#[tokio::test]
async fn silo_tenant_uses_the_same_kernel() {
    if skip() {
        return;
    }
    let harness = FinanceHarness::boot("ev-silo").await.expect("docker");
    let tenant = harness.silo_tenant("ev-silo").await;

    harness
        .registry
        .catalog
        .execute_unprepared(authorization::ddl::CATALOG_DDL)
        .await
        .expect("catalog ddl");

    let owner = Uuid::new_v4();
    catalog_insert_user(&harness, owner).await;
    catalog_assign(
        &harness,
        owner,
        tenant.tenant_id,
        "COMPANY_OWNER",
        &scopes_sql(OWNER_SCOPES),
    )
    .await;
    let mapped = identity::map_existing_tenant(&harness.registry, tenant.tenant_id)
        .await
        .expect("map silo");

    let conn = harness
        .registry
        .silo(tenant.dsn.as_deref().unwrap())
        .await
        .expect("silo conn");
    let tx = conn.begin().await.unwrap();
    tx.execute_unprepared(identity::ddl::TENANT_DDL)
        .await
        .expect("identity ddl");
    context::create_entity_profile(
        &tx,
        &context::NewEntityProfile {
            entity_id: mapped.entity_id,
            display_name: "Silo tenant".into(),
            legal_name: "Silo tenant".into(),
            functional_currency: None,
            accounting_timezone: None,
            profile_kind: None,
            profile_version: None,
            country_pack_version: None,
            migration_state: None,
        },
    )
    .await
    .expect("silo profile");
    let book = context::provision_primary_book(&tx, mapped.entity_id, "GL", "General ledger")
        .await
        .expect("silo book");
    tx.execute_unprepared(core_lib::finance::commands::ddl::TENANT_DDL)
        .await
        .expect("commands ddl");
    tx.execute_unprepared(ddl::TENANT_DDL)
        .await
        .expect("evidence ddl");
    tx.commit().await.unwrap();

    harness
        .registry
        .catalog
        .execute_unprepared(&format!(
            "UPDATE global_catalog.legal_entity_directory SET status='ACTIVE' \
             WHERE entity_id='{}'",
            mapped.entity_id
        ))
        .await
        .expect("activate");

    let ctx = authorization::resolve_rest(
        &harness.registry,
        &tenant.ctx(&owner.to_string()),
        &authorization::RequestSelection {
            entity_id: Some(mapped.entity_id),
            book_id: Some(book.id),
            correlation_id: None,
            causation_id: None,
        },
    )
    .await
    .expect("silo ctx");

    let exec =
        service::record_document(harness.registry.as_ref(), &ctx, "silo-1", record_input(95))
            .await
            .expect("silo record");
    assert!(matches!(exec, Execution::Committed { .. }));
}
