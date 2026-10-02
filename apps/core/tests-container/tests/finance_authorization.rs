//! P05 real-Postgres proofs: trusted execution context + authorization
//! claims (handoff §5.5, §6.1, §8.1, §19.1; contracts/v1/authorization-claims).
//!
//! Module wiring: the controller adds `pub mod authorization;` to
//! `apps/core/src/finance/mod.rs` at integration (registration.md §1). This
//! suite `#[path]`-includes the module's leaf files and provides crate-path
//! shims (`mod db`/`mod auth`/… re-exporting `core_lib`) so `crate::`
//! references inside the included files resolve to the same concrete types
//! the compiled module sees post-wiring — the tested bytes are identical.
//!
//! The P05 catalog DDL is applied directly from the proposal file —
//! byte-identical to the registered migration the controller integrates.

mod common;
mod finance_harness;

use std::sync::Arc;
use std::time::Duration;

// ---- crate-path shims for the #[path]-included kernel files -------------
// `crate::x` inside an included file resolves to this test crate's root;
// these modules re-export the real core_lib items so the resolution lands
// on the same types the post-integration build sees.
mod db {
    pub use core_lib::db::*;
}
mod auth {
    pub use core_lib::auth::*;
}
mod identifiers {
    pub use core_lib::identifiers::*;
}
mod local {
    pub use core_lib::local::*;
}
mod finance {
    pub mod context {
        pub use core_lib::finance::context::*;
    }
    pub mod identity {
        pub use core_lib::finance::identity::*;
    }
}

#[allow(dead_code)]
#[path = "../../src/finance/authorization/adapters.rs"]
mod adapters;
#[allow(dead_code)]
#[path = "../../src/finance/authorization/claims.rs"]
mod claims;
#[allow(dead_code)]
#[path = "../../src/finance/authorization/ddl.rs"]
mod ddl;
#[allow(dead_code)]
#[path = "../../src/finance/authorization/error.rs"]
mod error;
#[allow(dead_code)]
#[path = "../../src/finance/authorization/resolve.rs"]
mod resolve;
#[allow(dead_code)]
#[path = "../../src/finance/authorization/roles.rs"]
mod roles;
#[allow(dead_code)]
#[path = "../../src/finance/authorization/types.rs"]
mod types;

use adapters::RequestSelection;
use claims::ClaimBinding;
use sea_orm::{ConnectionTrait, Database, DatabaseConnection, Statement, TransactionTrait};
use types::{ClaimState, Principal, RequestChannel, ResolvedRoute};
use uuid::Uuid;

use core_lib::finance::{context, identity};
use core_lib::workspaces::OWNER_SCOPES;
use finance_harness::fixtures::{FinanceHarness, TenantFixture};

fn skip() -> bool {
    std::env::var("SKIP_DOCKER_TESTS").is_ok()
}

fn digest(tag: &str) -> String {
    // Caller-supplied canonical-payload digest — the kernel only binds and
    // compares it (sha256 lives in the command-envelope layer, P06).
    let mut s = String::with_capacity(64);
    let mut b = tag.as_bytes().iter().cycle();
    while s.len() < 64 {
        s.push_str(&format!("{:02x}", *b.next().unwrap()));
    }
    s.truncate(64);
    s
}

struct Fx {
    harness: FinanceHarness,
    tenant: TenantFixture,
    owner: Uuid,
    organization_id: Uuid,
    entity_id: Uuid,
    owner_membership_id: Uuid,
    book_id: Uuid,
}

/// Full fixture: pool tenant → P05 catalog DDL → legacy workspace rows
/// (user + assignment for the owner) → `map_existing_tenant` → tenant-local
/// primary book provisioned through the real P04 path.
async fn fixture(label: &str) -> Option<Fx> {
    let harness = FinanceHarness::boot(label).await?;
    let tenant = harness.pool_tenant(label).await;

    harness
        .registry
        .catalog
        .execute_unprepared(ddl::CATALOG_DDL)
        .await
        .expect("P05 catalog ddl");

    // map_existing_tenant reads the tenant-local workspace_preferences row —
    // provisioned schemas get it via seed_tenant; the harness provisions the
    // bare template so seed it here the same way.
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
    let book =
        context::books::provision_primary_book(&ht.tx, mapped.entity_id, "GL", "General ledger")
            .await
            .expect("primary book");
    ht.commit().await.expect("book commit");

    let owner_membership_id = identity::memberships_for_entity(&harness.registry, mapped.entity_id)
        .await
        .unwrap()
        .iter()
        .find(|m| m.subject == identity::MembershipSubject::User(owner))
        .unwrap()
        .id;

    Some(Fx {
        harness,
        tenant,
        owner,
        organization_id: mapped.organization_id,
        entity_id: mapped.entity_id,
        owner_membership_id,
        book_id: book.id,
    })
}

async fn catalog_insert_user(h: &FinanceHarness, user: Uuid) {
    h.registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.users (id,email,password_hash,first_name,last_name) \
             VALUES ('{user}','{user}@authz.test','!external-auth','','') ON CONFLICT (id) DO NOTHING"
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

/// One catalog connection per choreography lane (a pooled `registry.catalog`
/// would interleave lanes on shared backends).
async fn catalog_conn(h: &FinanceHarness) -> DatabaseConnection {
    h.registry
        .dedicated_catalog_connection()
        .await
        .expect("dedicated catalog connection")
}

/// Resolve the owner's context on the fixture tenant via the REST adapter.
async fn owner_ctx(fx: &Fx) -> types::ResolvedExecutionContext {
    adapters::resolve_rest(
        &fx.harness.registry,
        &fx.tenant.ctx(&fx.owner.to_string()),
        &RequestSelection {
            entity_id: None,
            book_id: Some(fx.book_id),
            correlation_id: Some("corr-1".into()),
            causation_id: None,
        },
    )
    .await
    .expect("owner resolves")
}

fn journal_claim(action: &str, book_id: Option<Uuid>) -> ClaimBinding {
    let mut b = ClaimBinding::new(action, digest(action));
    b.book_id = book_id;
    b
}

/// Poll `pg_stat_activity` until a backend on THIS catalog database is
/// visibly blocked on a Lock wait against `entity_memberships` — the proof
/// that the spawned lane actually arrived at the contested row (§22.2: the
/// race is a structural property, not a sleep).
async fn await_lock_waiter(catalog: &DatabaseConnection, what: &str) {
    for _ in 0..500 {
        let n: i64 = catalog
            .query_one(Statement::from_string(
                sea_orm::DatabaseBackend::Postgres,
                "SELECT COUNT(*)::bigint AS n FROM pg_stat_activity \
                 WHERE datname = current_database() \
                 AND wait_event_type = 'Lock' AND state = 'active' \
                 AND query LIKE '%entity_memberships%'"
                    .to_string(),
            ))
            .await
            .unwrap()
            .map(|r| r.try_get("", "n").unwrap())
            .unwrap_or(0);
        if n > 0 {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("no lock waiter observed on entity_memberships ({what})");
}

// ---------------------------------------------------------------------------
// 1. Resolution binds to catalog state only (FIN-001/002)
// ---------------------------------------------------------------------------

#[tokio::test]
async fn resolved_context_binds_catalog_truth() {
    if skip() {
        return;
    }
    let fx = fixture("res").await.expect("docker");
    let ctx = owner_ctx(&fx).await;

    assert_eq!(ctx.principal(), Principal::User(fx.owner));
    assert_eq!(ctx.tenant_id(), fx.tenant.tenant_id);
    assert_eq!(ctx.entity_id(), fx.entity_id);
    assert_eq!(ctx.organization_id(), fx.organization_id);
    assert_eq!(ctx.membership_id(), fx.owner_membership_id);
    assert_eq!(ctx.role(), "COMPANY_OWNER");
    assert_eq!(ctx.book_id(), Some(fx.book_id));
    assert_eq!(ctx.channel(), RequestChannel::Rest);
    assert_eq!(ctx.correlation_id(), Some("corr-1"));
    assert!(ctx.authorization_version() >= 1);
    // Route comes from the catalog row — the stored schema, never a header.
    assert_eq!(
        ctx.route(),
        &ResolvedRoute::PoolSchema(fx.tenant.schema.clone())
    );
    // COMPANY_OWNER + full scope grant → full capability surface.
    assert!(ctx.has_capability(roles::capability::JOURNAL_POST));
    assert!(ctx.has_capability(roles::capability::PERIOD_REOPEN));
    assert!(ctx.has_capability(roles::capability::POLICY_MANAGE));
}

#[tokio::test]
async fn wrong_entity_references_cannot_rebind() {
    if skip() {
        return;
    }
    let fx_a = fixture("ea").await.expect("docker");
    let fx_b = fixture("eb").await.expect("docker");

    // Entity bound to a different tenant → RESOURCE_NOT_FOUND (no leak).
    let err = adapters::resolve_rest(
        &fx_a.harness.registry,
        &fx_a.tenant.ctx(&fx_a.owner.to_string()),
        &RequestSelection {
            entity_id: Some(fx_b.entity_id),
            ..Default::default()
        },
    )
    .await
    .unwrap_err();
    assert_eq!(err.code(), "RESOURCE_NOT_FOUND");

    // Fabricated entity id → same denial shape.
    let err = adapters::resolve_rest(
        &fx_a.harness.registry,
        &fx_a.tenant.ctx(&fx_a.owner.to_string()),
        &RequestSelection {
            entity_id: Some(Uuid::new_v4()),
            ..Default::default()
        },
    )
    .await
    .unwrap_err();
    assert_eq!(err.code(), "RESOURCE_NOT_FOUND");

    // A user with no ACTIVE membership → FORBIDDEN, even though the tenant
    // is well-formed.
    let stranger = Uuid::new_v4();
    catalog_insert_user(&fx_a.harness, stranger).await;
    let err = adapters::resolve_rest(
        &fx_a.harness.registry,
        &fx_a.tenant.ctx(&stranger.to_string()),
        &RequestSelection::default(),
    )
    .await
    .unwrap_err();
    assert_eq!(err.code(), "FORBIDDEN");
    assert_eq!(err.reason(), "no_active_membership");

    // A provisioned but never-mapped tenant has no entity binding →
    // FORBIDDEN (fail closed — an unprovisioned tenant is instead
    // RETRYABLE_CONFLICT while provisioning runs).
    let orphan = fx_a.harness.pool_tenant("orphan").await;
    let err = adapters::resolve_rest(
        &fx_a.harness.registry,
        &orphan.ctx(&fx_a.owner.to_string()),
        &RequestSelection::default(),
    )
    .await
    .unwrap_err();
    assert_eq!(err.code(), "FORBIDDEN");
    assert_eq!(err.reason(), "tenant_not_bound_to_entity");

    // Dev-style non-UUID identities cannot become catalog principals.
    let mut forged_ctx = fx_a.tenant.ctx("user-1");
    forged_ctx.tenant_id = "tenant-a".into();
    let err = adapters::resolve_rest(
        &fx_a.harness.registry,
        &forged_ctx,
        &RequestSelection::default(),
    )
    .await
    .unwrap_err();
    assert_eq!(err.code(), "FORBIDDEN");
}

/// Resolution + claims are catalog-only: drop the pool database entirely
/// and resolve/mint/accept still succeed — no tenant connection is opened
/// until `verify_execution_binding`/`open_routing_target` are called.
#[tokio::test]
async fn resolution_never_opens_tenant_connection() {
    if skip() {
        return;
    }
    let fx = fixture("nopool").await.expect("docker");

    // Kill the tenant-pool data plane entirely.
    let admin = Database::connect(&fx.harness.base_url).await.unwrap();
    admin
        .execute_unprepared(&format!(
            "SELECT pg_terminate_backend(pid) FROM pg_stat_activity \
             WHERE datname = '{}' AND pid <> pg_backend_pid()",
            fx.harness.pool_db
        ))
        .await
        .expect("terminate pool conns");
    admin
        .execute_unprepared(&format!("DROP DATABASE \"{}\"", fx.harness.pool_db))
        .await
        .expect("drop pool db");

    // Resolve + mint + accept still work — catalog-only operations.
    let ctx = owner_ctx(&fx).await;
    let binding = journal_claim("journal.post", Some(fx.book_id));
    let claim = claims::mint_claim(&fx.harness.registry, &ctx, &binding)
        .await
        .expect("mint without tenant pool");
    let command_id = Uuid::new_v4();
    let accepted = claims::accept_claim(
        &fx.harness.registry,
        claim.id,
        command_id,
        &binding.action,
        &binding.payload_digest,
    )
    .await
    .expect("accept without tenant pool");
    assert_eq!(accepted.state, ClaimState::Accepted);

    // Sanity: the tenant side really is gone — a fresh pool connection
    // cannot be opened.
    assert!(fx
        .harness
        .registry
        .dedicated_tenant_pool_connection()
        .await
        .is_err());
}

// ---------------------------------------------------------------------------
// 2. Tenant-side binding verification (book scope + entity mirror)
// ---------------------------------------------------------------------------

#[tokio::test]
async fn execution_binding_verified_inside_tenant_tx() {
    if skip() {
        return;
    }
    let fx_a = fixture("ba").await.expect("docker");
    let fx_b = fixture("bb").await.expect("docker");

    let ctx = owner_ctx(&fx_a).await;
    let ht = fx_a.harness.begin_tx(&fx_a.tenant).await;
    resolve::verify_execution_binding(&ht.tx, &ctx)
        .await
        .expect("binding verified");
    ht.rollback().await.unwrap();

    // Fabricated book id → RESOURCE_NOT_FOUND.
    let ctx_forged = adapters::resolve_rest(
        &fx_a.harness.registry,
        &fx_a.tenant.ctx(&fx_a.owner.to_string()),
        &RequestSelection {
            book_id: Some(Uuid::new_v4()),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let ht = fx_a.harness.begin_tx(&fx_a.tenant).await;
    let err = resolve::verify_execution_binding(&ht.tx, &ctx_forged)
        .await
        .unwrap_err();
    assert_eq!(err.code(), "RESOURCE_NOT_FOUND");
    ht.rollback().await.unwrap();

    // A context resolved for entity A driven against tenant B's schema →
    // the profile mirror check refuses.
    let ht_b = fx_b.harness.begin_tx(&fx_b.tenant).await;
    let err = resolve::verify_execution_binding(&ht_b.tx, &ctx)
        .await
        .unwrap_err();
    assert_eq!(err.code(), "FORBIDDEN");
    assert_eq!(err.reason(), "entity_binding_mismatch");
    ht_b.rollback().await.unwrap();

    // A DRAFT book binds but is not executable — claim scope verifies and
    // the lifecycle gate rejects.
    let ht = fx_a.harness.begin_tx(&fx_a.tenant).await;
    let draft = context::books::create_book(
        &ht.tx,
        &context::books::NewBook {
            entity_id: fx_a.entity_id,
            code: "DR".into(),
            name: "draft".into(),
            kind: context::books::BookKind::Primary,
        },
    )
    .await
    .unwrap();
    let ctx_draft = adapters::resolve_rest(
        &fx_a.harness.registry,
        &fx_a.tenant.ctx(&fx_a.owner.to_string()),
        &RequestSelection {
            book_id: Some(draft.id),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let err = resolve::verify_execution_binding(&ht.tx, &ctx_draft)
        .await
        .unwrap_err();
    assert_eq!(err.code(), "RETRYABLE_CONFLICT");
    assert_eq!(err.reason(), "book_not_active");
    ht.rollback().await.unwrap();
}

// ---------------------------------------------------------------------------
// 3. Scoped role mapping (pure mapping, asserted without a DB round-trip)
// ---------------------------------------------------------------------------

#[test]
fn scoped_role_mapping_gates_by_membership_scopes() {
    let w: Vec<String> = [
        "ledger:read",
        "ledger:write",
        "media:write",
        "invoice:approve",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    let ro: Vec<String> = vec!["ledger:read".to_string()];

    // FINANCE_MANAGER with write scopes gets posting + period capabilities.
    let fm = roles::capabilities_for("FINANCE_MANAGER", &w);
    assert!(fm.contains(&roles::capability::JOURNAL_POST.to_string()));
    assert!(fm.contains(&roles::capability::PERIOD_CLOSE.to_string()));
    assert!(fm.contains(&roles::capability::INVOICE_ISSUE.to_string()));
    assert!(!fm.contains(&roles::capability::ORGANIZATION_MANAGE.to_string()));
    assert!(!fm.contains(&roles::capability::POLICY_MANAGE.to_string()));

    // Same role, read-only scopes → write capabilities gated off.
    let fm_ro = roles::capabilities_for("FINANCE_MANAGER", &ro);
    assert!(!fm_ro.contains(&roles::capability::JOURNAL_POST.to_string()));
    assert!(fm_ro.contains(&roles::capability::PARTY_READ.to_string()));
    assert!(fm_ro.contains(&roles::capability::REPORT_EXPORT.to_string()));

    // DATA_ENTRY is draft/read-limited even with full scopes.
    let de = roles::capabilities_for("DATA_ENTRY", &w);
    assert!(!de.contains(&roles::capability::JOURNAL_POST.to_string()));
    assert!(!de.contains(&roles::capability::PERIOD_CLOSE.to_string()));
    assert!(!de.contains(&roles::capability::PAYMENT_RELEASE.to_string()));
    assert!(de.contains(&roles::capability::INVOICE_DRAFT.to_string()));
    assert!(de.contains(&roles::capability::BANK_IMPORT.to_string()));

    // External auditor is read/audit-only; unknown roles get nothing.
    let au = roles::capabilities_for("EXTERNAL_AUDITOR", &w);
    assert!(au.contains(&roles::capability::AUDIT_READ.to_string()));
    assert!(!au.contains(&roles::capability::JOURNAL_POST.to_string()));
    assert!(roles::capabilities_for("MADE_UP_ROLE", &w).is_empty());
}

// ---------------------------------------------------------------------------
// 4. Claims: bind, consume, expire, replay
// ---------------------------------------------------------------------------

#[tokio::test]
async fn claim_binds_and_consumes_exactly_one_operation() {
    if skip() {
        return;
    }
    let fx = fixture("bind").await.expect("docker");
    let ctx = owner_ctx(&fx).await;
    let command_id = Uuid::new_v4();

    let binding = ClaimBinding {
        command_id: Some(command_id),
        correlation_id: Some("corr-claim".into()),
        ..journal_claim("journal.post", Some(fx.book_id))
    };
    let claim = claims::mint_claim(&fx.harness.registry, &ctx, &binding)
        .await
        .expect("mint");

    // The claim records catalog truth — not caller assertions.
    assert_eq!(claim.principal, Principal::User(fx.owner));
    assert_eq!(claim.entity_id, fx.entity_id);
    assert_eq!(claim.tenant_id, fx.tenant.tenant_id);
    assert_eq!(claim.membership_id, fx.owner_membership_id);
    assert_eq!(claim.book_id, Some(fx.book_id));
    assert_eq!(claim.action, "journal.post");
    assert_eq!(claim.payload_digest, digest("journal.post"));
    assert_eq!(claim.state, ClaimState::Issued);
    assert_eq!(claim.channel, RequestChannel::Rest);
    assert_eq!(claim.correlation_id.as_deref(), Some("corr-claim"));
    assert_eq!(claim.bound_command_id, Some(command_id));
    assert!(claim.expires_at > chrono::Utc::now());
    assert!(
        claim.expires_at
            <= chrono::Utc::now() + chrono::Duration::seconds(claims::CLAIM_TTL_SECS + 10)
    );

    // Wrong action/digest binding → kernel denies (forgery check is inside
    // accept, not caller discipline).
    let err = claims::accept_claim(
        &fx.harness.registry,
        claim.id,
        command_id,
        "journal.adjust",
        &binding.payload_digest,
    )
    .await
    .unwrap_err();
    assert_eq!(err.code(), "FORBIDDEN");
    assert_eq!(err.reason(), "claim_binding_mismatch");
    let err = claims::accept_claim(
        &fx.harness.registry,
        claim.id,
        command_id,
        &binding.action,
        &digest("different"),
    )
    .await
    .unwrap_err();
    assert_eq!(err.reason(), "claim_binding_mismatch");

    // Wrong command id vs the immutably bound one → denied.
    let err = claims::accept_claim(
        &fx.harness.registry,
        claim.id,
        Uuid::new_v4(),
        &binding.action,
        &binding.payload_digest,
    )
    .await
    .unwrap_err();
    assert_eq!(err.reason(), "claim_command_mismatch");

    // Bound command accepts; the claim is consumed.
    let accepted = claims::accept_claim(
        &fx.harness.registry,
        claim.id,
        command_id,
        &binding.action,
        &binding.payload_digest,
    )
    .await
    .unwrap();
    assert_eq!(accepted.state, ClaimState::Accepted);
    assert_eq!(accepted.accepted_command_id, Some(command_id));

    // Idempotent retry by the same command — recovery re-check, not re-grant.
    let again = claims::accept_claim(
        &fx.harness.registry,
        claim.id,
        command_id,
        &binding.action,
        &binding.payload_digest,
    )
    .await
    .unwrap();
    assert_eq!(again.state, ClaimState::Accepted);

    // Replay for a different command identity → denied.
    let err = claims::accept_claim(
        &fx.harness.registry,
        claim.id,
        Uuid::new_v4(),
        &binding.action,
        &binding.payload_digest,
    )
    .await
    .unwrap_err();
    assert_eq!(err.reason(), "claim_already_consumed");
}

#[tokio::test]
async fn expired_claims_and_outstanding_bound() {
    if skip() {
        return;
    }
    let fx = fixture("expiry").await.expect("docker");
    let ctx = owner_ctx(&fx).await;

    // Negative TTL → instantly expired claim denies at accept.
    let binding = ClaimBinding {
        ttl_secs: Some(-5),
        ..journal_claim("journal.post", Some(fx.book_id))
    };
    let claim = claims::mint_claim(&fx.harness.registry, &ctx, &binding)
        .await
        .unwrap();
    let err = claims::accept_claim(
        &fx.harness.registry,
        claim.id,
        Uuid::new_v4(),
        &binding.action,
        &binding.payload_digest,
    )
    .await
    .unwrap_err();
    assert_eq!(err.code(), "FORBIDDEN");
    assert_eq!(err.reason(), "claim_expired");

    // Outstanding-claim bound (rate limit): MAX_OUTSTANDING_CLAIMS fresh
    // claims mint, the next is RETRYABLE_CONFLICT.
    for i in 0..claims::MAX_OUTSTANDING_CLAIMS {
        let b = journal_claim(&format!("op.{i}"), Some(fx.book_id));
        claims::mint_claim(&fx.harness.registry, &ctx, &b)
            .await
            .expect("within bound");
    }
    let over = claims::mint_claim(
        &fx.harness.registry,
        &ctx,
        &journal_claim("op.over", Some(fx.book_id)),
    )
    .await
    .unwrap_err();
    assert_eq!(over.code(), "RETRYABLE_CONFLICT");
    assert_eq!(over.reason(), "claim_outstanding_bound");
}

#[tokio::test]
async fn claim_scope_cannot_widen_past_context() {
    if skip() {
        return;
    }
    let fx = fixture("widen").await.expect("docker");
    let ctx = owner_ctx(&fx).await; // book-bound ctx

    // A claim binding a different book than the context resolved → deny.
    let bad = ClaimBinding {
        book_id: Some(Uuid::new_v4()),
        ..journal_claim("journal.post", Some(fx.book_id))
    };
    let err = claims::mint_claim(&fx.harness.registry, &ctx, &bad)
        .await
        .unwrap_err();
    assert_eq!(err.reason(), "claim_scope_mismatch");

    // Malformed bindings refuse to mint.
    let bad_digest = ClaimBinding::new("journal.post", "not-hex");
    let err = claims::mint_claim(&fx.harness.registry, &ctx, &bad_digest)
        .await
        .unwrap_err();
    assert_eq!(err.reason(), "claim_digest_invalid");

    // A fabricated context cannot exist — fields are private and the only
    // constructor is the catalog-backed resolver.
    let _ = ctx;
}

// ---------------------------------------------------------------------------
// 5. Revocation linearization — the catalog-side point, raced deterministically
// ---------------------------------------------------------------------------

/// Revocation committed BEFORE acceptance lands → the in-flight acceptance
/// denies. Deterministic: the revocation tx holds the membership row lock,
/// the accept lane provably queues on it (pg_stat_activity), then revocation
/// commits and acceptance observes the post-revocation row.
#[tokio::test]
async fn revocation_linearizes_before_inflight_acceptance() {
    if skip() {
        return;
    }
    let fx = fixture("race_rev").await.expect("docker");
    let ctx = owner_ctx(&fx).await;
    let binding = journal_claim("journal.post", Some(fx.book_id));
    let claim = claims::mint_claim(&fx.harness.registry, &ctx, &binding)
        .await
        .unwrap();
    let command_id = Uuid::new_v4();
    let mid = fx.owner_membership_id;

    // Lane R: dedicated catalog conn — lock the authority row FOR UPDATE
    // (same lock ordering `end_entity_membership`'s UPDATE acquires).
    let conn_r = catalog_conn(&fx.harness).await;
    let revoke_tx = conn_r.begin().await.unwrap();
    revoke_tx
        .execute_unprepared(&format!(
            "SELECT status FROM global_catalog.entity_memberships \
             WHERE id = '{mid}' FOR UPDATE"
        ))
        .await
        .unwrap();

    // Lane A: spawn the real accept path — it must block on the row lock.
    let registry = Arc::clone(&fx.harness.registry);
    let digest = binding.payload_digest.clone();
    let action = binding.action.clone();
    let claim_id = claim.id;
    let accept = tokio::spawn(async move {
        claims::accept_claim(&registry, claim_id, command_id, &action, &digest).await
    });
    await_lock_waiter(&fx.harness.registry.catalog, "accept waits on membership").await;

    // R commits the revocation write (end-of-membership shape).
    revoke_tx
        .execute_unprepared(&format!(
            "UPDATE global_catalog.entity_memberships \
             SET status='ENDED', authorization_version=authorization_version+1, \
             version=version+1, updated_at=NOW() WHERE id='{mid}'"
        ))
        .await
        .unwrap();
    revoke_tx.commit().await.unwrap();

    // The blocked acceptance unblocks and must now see ENDED → denied.
    let res = accept.await.unwrap();
    let err = res.expect_err("acceptance must deny post-revocation");
    assert_eq!(err.code(), "FORBIDDEN");

    // Claim remains ISSUED — denied, not consumed.
    let after = claims::get_claim(&fx.harness.registry, claim.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(after.state, ClaimState::Issued);

    // And no new authority may be minted for the ended membership.
    let err = claims::mint_claim(
        &fx.harness.registry,
        &ctx,
        &journal_claim("journal.post", Some(fx.book_id)),
    )
    .await
    .unwrap_err();
    assert_eq!(err.code(), "FORBIDDEN");
}

/// Same linearization, different revocation shape: rescoping (role/scope
/// change bumps `authorization_version`, membership stays ACTIVE). The
/// in-flight claim pinned at the old version denies; a fresh mint binds
/// the new version and succeeds — version pinning is what makes rescope a
/// revocation event.
#[tokio::test]
async fn rescope_version_bump_invalidates_inflight_claim() {
    if skip() {
        return;
    }
    let fx = fixture("race_ver").await.expect("docker");
    let ctx = owner_ctx(&fx).await;
    let binding = journal_claim("journal.post", Some(fx.book_id));
    let claim = claims::mint_claim(&fx.harness.registry, &ctx, &binding)
        .await
        .unwrap();
    let command_id = Uuid::new_v4();
    let mid = fx.owner_membership_id;

    let conn_r = catalog_conn(&fx.harness).await;
    let revoke_tx = conn_r.begin().await.unwrap();
    revoke_tx
        .execute_unprepared(&format!(
            "SELECT status FROM global_catalog.entity_memberships \
             WHERE id = '{mid}' FOR UPDATE"
        ))
        .await
        .unwrap();

    let registry = Arc::clone(&fx.harness.registry);
    let (action, digest) = (binding.action.clone(), binding.payload_digest.clone());
    let accept = tokio::spawn(async move {
        claims::accept_claim(&registry, claim.id, command_id, &action, &digest).await
    });
    await_lock_waiter(&fx.harness.registry.catalog, "accept waits").await;

    // Bump the version only — membership remains ACTIVE.
    revoke_tx
        .execute_unprepared(&format!(
            "UPDATE global_catalog.entity_memberships \
             SET authorization_version=authorization_version+1, \
             granted_scopes='{{ledger:read}}'::text[], version=version+1, \
             updated_at=NOW() WHERE id='{mid}'"
        ))
        .await
        .unwrap();
    revoke_tx.commit().await.unwrap();

    let err = accept.await.unwrap().unwrap_err();
    assert_eq!(err.code(), "FORBIDDEN");
    assert_eq!(err.reason(), "authority_version_moved");

    // Fresh mint pins the NEW authorization_version and still works —
    // current authority, not the stale pinned one.
    let fresh_ctx = owner_ctx(&fx).await;
    let new_claim = claims::mint_claim(
        &fx.harness.registry,
        &fresh_ctx,
        &journal_claim("journal.post", Some(fx.book_id)),
    )
    .await
    .unwrap();
    assert_eq!(
        new_claim.authorization_version,
        claim.authorization_version + 1
    );
}

/// Acceptance committed BEFORE revocation lands → the claim stands;
/// revocation stops only unclaimed future work (§19.1). Deterministic:
/// the caller-tx accept holds the membership lock, the revocation lane
/// provably queues, then acceptance commits first.
#[tokio::test]
async fn committed_acceptance_survives_later_revocation() {
    if skip() {
        return;
    }
    let fx = fixture("race_acc").await.expect("docker");
    let ctx = owner_ctx(&fx).await;
    let binding = journal_claim("journal.post", Some(fx.book_id));
    let claim = claims::mint_claim(&fx.harness.registry, &ctx, &binding)
        .await
        .unwrap();
    let command_id = Uuid::new_v4();
    let mid = fx.owner_membership_id;

    // Lane A: caller-tx accept — locks held until the caller commits.
    let conn_a = catalog_conn(&fx.harness).await;
    let accept_tx = conn_a.begin().await.unwrap();
    let accepted = claims::accept_claim_in_tx(
        &accept_tx,
        claim.id,
        command_id,
        &binding.action,
        &binding.payload_digest,
    )
    .await
    .expect("accept under live tx");
    assert_eq!(accepted.state, ClaimState::Accepted);

    // Lane R: revocation UPDATE — must block behind A's FOR UPDATE lock.
    let conn_r = catalog_conn(&fx.harness).await;
    let revoke = tokio::spawn(async move {
        let tx = conn_r.begin().await.unwrap();
        tx.execute_unprepared(&format!(
            "UPDATE global_catalog.entity_memberships \
             SET status='ENDED', authorization_version=authorization_version+1, \
             version=version+1, updated_at=NOW() WHERE id='{mid}'"
        ))
        .await
        .unwrap();
        tx.commit().await.unwrap();
    });
    await_lock_waiter(&fx.harness.registry.catalog, "revoke waits").await;

    // A commits first — the acceptance linearizes before the revocation.
    accept_tx.commit().await.unwrap();
    revoke.await.unwrap();

    // The committed claim stands; the tenant command it authorized may
    // proceed. Idempotent re-accept still returns ACCEPTED for the same
    // command even though the membership is now ENDED — acceptance is
    // final, recovery re-checks without re-granting.
    let after = claims::get_claim(&fx.harness.registry, claim.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(after.state, ClaimState::Accepted);
    assert_eq!(after.accepted_command_id, Some(command_id));
    let again = claims::accept_claim(
        &fx.harness.registry,
        claim.id,
        command_id,
        &binding.action,
        &binding.payload_digest,
    )
    .await
    .unwrap();
    assert_eq!(again.state, ClaimState::Accepted);

    // Future claims are stopped — the authority is gone.
    let err = claims::mint_claim(
        &fx.harness.registry,
        &ctx,
        &journal_claim("journal.post", Some(fx.book_id)),
    )
    .await
    .unwrap_err();
    assert_eq!(err.code(), "FORBIDDEN");
}

// ---------------------------------------------------------------------------
// 6. Adapters: local, worker, recovery
// ---------------------------------------------------------------------------

#[tokio::test]
async fn local_channel_uses_same_catalog_authority() {
    if skip() {
        return;
    }
    let fx = fixture("local").await.expect("docker");

    // The fixed local subject gets a real membership — no special-cased
    // grant path.
    let local_user = Uuid::parse_str(core_lib::local::LOCAL_USER_ID).unwrap();
    catalog_insert_user(&fx.harness, local_user).await;
    identity::grant_entity_membership(
        &fx.harness.registry,
        fx.owner,
        fx.entity_id,
        local_user,
        "FINANCE_MANAGER",
        &[
            "ledger:read".into(),
            "ledger:write".into(),
            "media:write".into(),
        ],
    )
    .await
    .unwrap();

    let ctx = adapters::resolve_local(
        &fx.harness.registry,
        fx.tenant.tenant_id,
        &RequestSelection::default(),
    )
    .await
    .expect("local resolves");
    assert_eq!(ctx.channel(), RequestChannel::Local);
    assert_eq!(ctx.principal(), Principal::User(local_user));
    assert_eq!(ctx.role(), "FINANCE_MANAGER");
    assert!(ctx.has_capability(roles::capability::JOURNAL_POST));
    assert!(!ctx.has_capability(roles::capability::POLICY_MANAGE));

    let binding = journal_claim("journal.post", None);
    let claim = claims::mint_claim(&fx.harness.registry, &ctx, &binding)
        .await
        .unwrap();
    assert_eq!(claim.channel, RequestChannel::Local);
    let accepted = claims::accept_claim(
        &fx.harness.registry,
        claim.id,
        Uuid::new_v4(),
        &binding.action,
        &binding.payload_digest,
    )
    .await
    .unwrap();
    assert_eq!(accepted.state, ClaimState::Accepted);
}

#[tokio::test]
async fn worker_principal_re_resolves_and_revocation_stops_it() {
    if skip() {
        return;
    }
    let fx = fixture("worker").await.expect("docker");

    let principal = identity::register_service_principal(
        &fx.harness.registry,
        fx.owner,
        fx.entity_id,
        "nightly-reconciler",
        &["ledger:read".into(), "ledger:write".into()],
        "vault://kv/test/nightly",
        None,
    )
    .await
    .unwrap();

    let ctx = adapters::resolve_worker(
        &fx.harness.registry,
        principal.id,
        fx.tenant.tenant_id,
        &RequestSelection::default(),
    )
    .await
    .expect("worker resolves");
    assert_eq!(ctx.channel(), RequestChannel::Worker);
    assert_eq!(ctx.principal(), Principal::ServicePrincipal(principal.id));

    let binding = journal_claim("reconcile.run", None);
    let claim = claims::mint_claim(&fx.harness.registry, &ctx, &binding)
        .await
        .unwrap();
    assert_eq!(claim.principal, Principal::ServicePrincipal(principal.id));
    let command_id = Uuid::new_v4();
    let accepted = claims::accept_claim(
        &fx.harness.registry,
        claim.id,
        command_id,
        &binding.action,
        &binding.payload_digest,
    )
    .await
    .unwrap();
    assert_eq!(accepted.state, ClaimState::Accepted);

    // Revoke the principal → its membership ends + version bumps; recovery
    // re-resolution fails closed instead of re-granting authority.
    identity::revoke_service_principal(
        &fx.harness.registry,
        fx.owner,
        principal.id,
        principal.version,
    )
    .await
    .unwrap();
    let err = adapters::resolve_worker(
        &fx.harness.registry,
        principal.id,
        fx.tenant.tenant_id,
        &RequestSelection::default(),
    )
    .await
    .unwrap_err();
    assert_eq!(err.code(), "FORBIDDEN");

    let err = adapters::resolve_recovery(&fx.harness.registry, claim.id)
        .await
        .unwrap_err();
    assert_eq!(err.code(), "FORBIDDEN");
}

#[tokio::test]
async fn recovery_rechecks_narrow_claim_never_regrants() {
    if skip() {
        return;
    }
    let fx = fixture("recover").await.expect("docker");
    let ctx = owner_ctx(&fx).await;
    let binding = journal_claim("journal.post", Some(fx.book_id));
    let claim = claims::mint_claim(&fx.harness.registry, &ctx, &binding)
        .await
        .unwrap();

    // Healthy recovery: re-resolution returns the same narrow binding.
    let (recovered, stored) = adapters::resolve_recovery(&fx.harness.registry, claim.id)
        .await
        .expect("recovery resolves");
    assert_eq!(recovered.entity_id(), claim.entity_id);
    assert_eq!(recovered.principal(), claim.principal);
    assert_eq!(stored.action, "journal.post");
    assert_eq!(stored.payload_digest, digest("journal.post"));

    // End the membership — recovery must now fail, not widen.
    let version: i32 = fx
        .harness
        .registry
        .catalog
        .query_one(Statement::from_string(
            sea_orm::DatabaseBackend::Postgres,
            format!(
                "SELECT version FROM global_catalog.entity_memberships WHERE id='{}'",
                fx.owner_membership_id
            ),
        ))
        .await
        .unwrap()
        .unwrap()
        .try_get("", "version")
        .unwrap();
    identity::end_entity_membership(
        &fx.harness.registry,
        fx.owner,
        fx.owner_membership_id,
        version,
    )
    .await
    .unwrap();

    let err = adapters::resolve_recovery(&fx.harness.registry, claim.id)
        .await
        .unwrap_err();
    assert_eq!(err.code(), "FORBIDDEN");
    let err = claims::accept_claim(
        &fx.harness.registry,
        claim.id,
        Uuid::new_v4(),
        &binding.action,
        &binding.payload_digest,
    )
    .await
    .unwrap_err();
    assert_eq!(err.code(), "FORBIDDEN");
}
