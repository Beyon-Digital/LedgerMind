//! Resumable multi-company provisioning (P03, §5.5).
//!
//! The provisioning protocol is recorded steps — catalog record → schema
//! expand → local context seed → mapping verify → membership → activate —
//! each retrying with the same derived IDs. Proves: happy path activation,
//! stable-ID replay, same-key concurrency, cross-org authorization, and the
//! inactive/repairable partial-failure contract (ADR-0007). The legacy
//! one-owner path stays restricted — only the new command removes it.

mod common;

use chrono::{Datelike, Months, NaiveDate};
use common::{create_database, settings_for, start_postgres};
use sea_orm::ConnectionTrait;
use std::sync::Arc;
use uuid::Uuid;

use core_lib::db::DbRegistry;
use core_lib::finance::identity;
use core_lib::finance::identity::step;
use core_lib::workspaces::{self, CreateWorkspace, Preferences};

const ISSUER: &str = "test-issuer";

fn preferences() -> Preferences {
    Preferences {
        base_currency: "USD".to_string(),
        country: "US".to_string(),
        fiscal_year_start_month: 1,
        business_type: "service".to_string(),
    }
}

fn request(name: &str) -> identity::ProvisionCompanyRequest {
    identity::ProvisionCompanyRequest {
        organization: identity::OrganizationTarget::New {
            name: format!("{name} Holdings"),
        },
        entity_display_name: name.to_string(),
        preferences: preferences(),
        accounting_timezone: "UTC".to_string(),
        country_pack_version: None,
    }
}

struct Fixture {
    _container: testcontainers::ContainerAsync<testcontainers_modules::postgres::Postgres>,
    registry: Arc<DbRegistry>,
}

async fn fixture(tag: &str) -> Fixture {
    let (container, base_url, host, port_raw) = start_postgres().await;
    let port: u16 = port_raw.parse().unwrap();
    let catalog_db = format!("fp_{tag}_catalog");
    let pool_db = format!("fp_{tag}_pool");
    create_database(&base_url, &catalog_db).await;
    create_database(&base_url, &pool_db).await;
    let settings = settings_for(&host, port, &catalog_db, &pool_db);
    let registry = Arc::new(
        DbRegistry::from_settings(&settings)
            .await
            .expect("registry"),
    );
    let bootstrap = core_lib::db::bootstrap(&registry).await.expect("bootstrap");
    assert!(bootstrap.success);
    ConnectionTrait::execute_unprepared(&registry.catalog, identity::ddl::CATALOG_DDL)
        .await
        .expect("identity catalog ddl");
    Fixture {
        _container: container,
        registry,
    }
}

async fn tenant_status(registry: &DbRegistry, tenant: Uuid) -> String {
    registry
        .catalog
        .query_one(sea_orm::Statement::from_string(
            sea_orm::DatabaseBackend::Postgres,
            format!(
                "SELECT status::text AS status FROM global_catalog.tenants WHERE id='{tenant}'"
            ),
        ))
        .await
        .unwrap()
        .map(|row| row.try_get("", "status").unwrap())
        .unwrap()
}

/// Capture canonical identities and versions without timestamps that a guard
/// lock may legitimately refresh. No book/calendar fixture writes: these rows
/// must all have come from the actual provisioning protocol.
async fn canonical_seed_snapshot(registry: &DbRegistry, tenant_id: Uuid) -> serde_json::Value {
    let pool = registry.dedicated_tenant_pool_connection().await.unwrap();
    let schema = workspaces::schema_name(tenant_id);
    pool.query_one(sea_orm::Statement::from_string(
        sea_orm::DatabaseBackend::Postgres,
        format!(
            "SELECT jsonb_build_object(\
              'profile', (SELECT to_jsonb(p) - 'created_at' - 'updated_at' \
                          FROM {schema}.legal_entity_profile p LIMIT 1),\
              'books', (SELECT COALESCE(jsonb_agg(to_jsonb(b) - 'created_at' - 'updated_at' ORDER BY b.code,b.id),'[]'::jsonb) \
                        FROM {schema}.books b),\
              'years', (SELECT COALESCE(jsonb_agg(to_jsonb(y) - 'created_at' - 'updated_at' ORDER BY y.start_date,y.id),'[]'::jsonb) \
                        FROM {schema}.fiscal_years y),\
              'periods', (SELECT COALESCE(jsonb_agg(to_jsonb(p) - 'created_at' - 'updated_at' ORDER BY p.start_date,p.id),'[]'::jsonb) \
                          FROM {schema}.fiscal_periods p)\
             ) AS seed"
        ),
    ))
    .await
    .unwrap()
    .expect("canonical seed snapshot")
    .try_get("", "seed")
    .unwrap()
}

fn assert_canonical_seed(
    snapshot: &serde_json::Value,
    op: &identity::ProvisioningOperation,
    fiscal_start_month: u32,
) {
    let profile = &snapshot["profile"];
    assert_eq!(
        profile["entity_id"],
        op.result_entity_id.unwrap().to_string()
    );
    assert_eq!(profile["migration_state"], "SEEDED");
    assert!(profile["first_posted_at"].is_null());
    let books = snapshot["books"].as_array().expect("books");
    assert_eq!(books.len(), 1, "one canonical primary book");
    let book = &books[0];
    assert_eq!(book["entity_id"], profile["entity_id"]);
    assert_eq!(book["code"], "GL");
    assert_eq!(book["kind"], "PRIMARY");
    assert_eq!(book["lifecycle"], "ACTIVE");
    assert_eq!(profile["primary_book_id"], book["id"]);

    // These provisioning requests use UTC. Derive the expected interval from
    // the persisted operation date, never the test machine's current date.
    let anchor = op.created_at.date_naive();
    let start_year = anchor.year() - i32::from(anchor.month() < fiscal_start_month);
    let start = NaiveDate::from_ymd_opt(start_year, fiscal_start_month, 1).unwrap();
    let end = start.checked_add_months(Months::new(12)).unwrap();
    let years = snapshot["years"].as_array().expect("years");
    assert_eq!(years.len(), 1, "one initial fiscal year");
    let year = &years[0];
    assert_eq!(year["book_id"], book["id"]);
    assert_eq!(year["start_date"], start.to_string());
    assert_eq!(year["end_date"], end.to_string());
    assert!(start <= anchor && anchor < end);

    let periods = snapshot["periods"].as_array().expect("periods");
    assert_eq!(
        periods.len(),
        12,
        "the full fiscal year has monthly coverage"
    );
    for (offset, period) in periods.iter().enumerate() {
        let expected_start = start
            .checked_add_months(Months::new(offset as u32))
            .unwrap();
        let expected_end = start
            .checked_add_months(Months::new(offset as u32 + 1))
            .unwrap();
        assert_eq!(period["book_id"], book["id"]);
        assert_eq!(period["fiscal_year_id"], year["id"]);
        assert_eq!(period["state"], "OPEN");
        assert_eq!(period["start_date"], expected_start.to_string());
        assert_eq!(period["end_date"], expected_end.to_string());
        assert_eq!(
            period["seq"].as_i64().unwrap(),
            i64::from(expected_start.year()) * 12 + i64::from(expected_start.month()),
        );
        if offset > 0 {
            assert_eq!(
                periods[offset - 1]["end_date"],
                period["start_date"],
                "no gap or overlap"
            );
        }
    }
}

/// End-to-end: every recorded step lands, catalog + tenant state agree, and
/// the requester holds entity membership + compat assignment.
#[tokio::test]
async fn provision_company_reaches_active() {
    if common::docker_tests_disabled() {
        eprintln!("Docker tests disabled via SKIP_DOCKER_TESTS");
        return;
    }
    let fixture = fixture("happy").await;
    let owner = Uuid::new_v4();

    let mut req = request("Acme");
    req.preferences.fiscal_year_start_month = 4;
    let op = identity::provision_company(&fixture.registry, owner, ISSUER, "op-1", &req)
        .await
        .expect("provision");
    assert_eq!(op.state, identity::ProvisioningState::Active);
    for s in step::ALL {
        assert!(op.step_completed(s), "missing step {s}");
    }
    let org_id = op.result_organization_id.unwrap();
    let entity_id = op.result_entity_id.unwrap();
    let tenant_id = op.result_tenant_id.unwrap();

    // Stable IDs derive from (requester, operation, key).
    let op_id = identity::operation_id(owner, identity::OP_PROVISION_COMPANY, "op-1");
    assert_eq!(op.id, op_id);
    assert_eq!(tenant_id, identity::provisioned_tenant_id(op_id));
    assert_eq!(entity_id, identity::provisioned_entity_id(op_id));
    assert_eq!(org_id, identity::provisioned_organization_id(op_id));

    // Catalog + tenant agree.
    let entity = identity::entity(&fixture.registry, entity_id)
        .await
        .unwrap();
    assert_eq!(entity.status, identity::EntityStatus::Active);
    assert_eq!(entity.organization_id, org_id);
    assert_eq!(entity.tenant_id, tenant_id);
    assert_eq!(entity.provisioning_operation_id, Some(op_id));
    assert_eq!(tenant_status(&fixture.registry, tenant_id).await, "ACTIVE");

    let org_members = identity::organization_members(&fixture.registry, org_id)
        .await
        .unwrap();
    assert_eq!(org_members.len(), 1);
    assert_eq!(org_members[0].role, identity::OrganizationRole::Owner);

    let memberships = identity::memberships_for_entity(&fixture.registry, entity_id)
        .await
        .unwrap();
    assert_eq!(memberships.len(), 1);
    let owner_membership = &memberships[0];
    assert_eq!(owner_membership.role, "COMPANY_OWNER");
    assert_eq!(
        owner_membership.granted_scopes,
        workspaces::OWNER_SCOPES
            .iter()
            .map(|s| s.to_string())
            .collect::<Vec<_>>()
    );
    // Explicit compat mirror: the tenant_assignments row exists and is linked.
    assert!(owner_membership.tenant_assignment_id.is_some());
    let linked = fixture
        .registry
        .catalog
        .query_one(sea_orm::Statement::from_string(
            sea_orm::DatabaseBackend::Postgres,
            format!(
                "SELECT assigned_role::text AS role FROM global_catalog.tenant_assignments \
                 WHERE id='{}'",
                owner_membership.tenant_assignment_id.unwrap()
            ),
        ))
        .await
        .unwrap()
        .expect("mirror row");
    assert_eq!(
        linked.try_get::<String>("", "role").unwrap(),
        "COMPANY_OWNER"
    );

    // Tenant side: profile + preferences seeded under the tenant schema.
    let pool = fixture
        .registry
        .dedicated_tenant_pool_connection()
        .await
        .unwrap();
    let schema = workspaces::schema_name(tenant_id);
    let profile = pool
        .query_one(sea_orm::Statement::from_string(
            sea_orm::DatabaseBackend::Postgres,
            format!(
                "SELECT entity_id, organization_id, functional_currency, migration_state \
                 FROM {schema}.legal_entity_profile LIMIT 1"
            ),
        ))
        .await
        .unwrap()
        .expect("profile");
    assert_eq!(profile.try_get::<Uuid>("", "entity_id").unwrap(), entity_id);
    assert_eq!(
        profile.try_get::<Uuid>("", "organization_id").unwrap(),
        org_id
    );
    assert_eq!(
        profile
            .try_get::<String>("", "functional_currency")
            .unwrap(),
        "USD"
    );
    assert_eq!(
        profile.try_get::<String>("", "migration_state").unwrap(),
        "SEEDED"
    );
    let prefs = pool
        .query_one(sea_orm::Statement::from_string(
            sea_orm::DatabaseBackend::Postgres,
            format!(
                "SELECT business_type FROM {schema}.workspace_preferences WHERE singleton=TRUE"
            ),
        ))
        .await
        .unwrap()
        .expect("prefs");
    assert_eq!(
        prefs.try_get::<String>("", "business_type").unwrap(),
        "service"
    );
    let seed = canonical_seed_snapshot(&fixture.registry, tenant_id).await;
    assert_canonical_seed(&seed, &op, 4);
}

/// Same key + same payload replays onto identical IDs; same key + different
/// payload is an idempotency conflict; different keys provision distinct
/// companies for the same owner (the multi-company path).
#[tokio::test]
async fn replay_stable_ids_and_multi_company() {
    if common::docker_tests_disabled() {
        eprintln!("Docker tests disabled via SKIP_DOCKER_TESTS");
        return;
    }
    let fixture = fixture("replay").await;
    let owner = Uuid::new_v4();

    let first =
        identity::provision_company(&fixture.registry, owner, ISSUER, "k-a", &request("One"))
            .await
            .unwrap();
    let first_seed =
        canonical_seed_snapshot(&fixture.registry, first.result_tenant_id.unwrap()).await;
    assert_canonical_seed(&first_seed, &first, 1);
    let replay =
        identity::provision_company(&fixture.registry, owner, ISSUER, "k-a", &request("One"))
            .await
            .unwrap();
    assert_eq!(first.id, replay.id);
    assert_eq!(first.result_tenant_id, replay.result_tenant_id);
    assert_eq!(first.result_entity_id, replay.result_entity_id);
    let replay_seed =
        canonical_seed_snapshot(&fixture.registry, replay.result_tenant_id.unwrap()).await;
    assert_eq!(
        first_seed, replay_seed,
        "replay preserves all seed identities and versions"
    );

    let mut altered = request("One");
    altered.accounting_timezone = "Asia/Kolkata".to_string();
    let conflict =
        identity::provision_company(&fixture.registry, owner, ISSUER, "k-a", &altered).await;
    assert!(conflict.is_err());
    assert_eq!(
        conflict.unwrap_err().code,
        identity::IdentityErrorCode::IdempotencyConflict
    );

    // One owner, two companies — the restriction is gone on the new path.
    let second =
        identity::provision_company(&fixture.registry, owner, ISSUER, "k-b", &request("Two"))
            .await
            .unwrap();
    assert_eq!(second.state, identity::ProvisioningState::Active);
    assert_ne!(first.result_tenant_id, second.result_tenant_id);
    let entities = identity::entities_for_user(&fixture.registry, owner)
        .await
        .unwrap();
    assert_eq!(entities.len(), 2);

    // But the legacy endpoint still refuses a second workspace for this
    // identity — only the new command lifted the restriction (§5.5).
    let legacy = workspaces::provision(
        &fixture.registry,
        owner,
        ISSUER,
        "legacy-key",
        CreateWorkspace {
            name: "Legacy".to_string(),
            preferences: preferences(),
        },
    )
    .await;
    assert!(legacy.is_err());
}

/// Eight concurrent requests with one key converge on a single operation and
/// a single tenant — the advisory lock serializes drivers, stable IDs make
/// the outcome singular.
#[tokio::test]
async fn concurrent_same_key_converges() {
    if common::docker_tests_disabled() {
        eprintln!("Docker tests disabled via SKIP_DOCKER_TESTS");
        return;
    }
    let fixture = fixture("race").await;
    let owner = Uuid::new_v4();

    let mut handles = Vec::new();
    for _ in 0..8 {
        let registry = fixture.registry.clone();
        let request = request("Raced Co");
        handles.push(tokio::spawn(async move {
            identity::provision_company(&registry, owner, ISSUER, "race-key", &request).await
        }));
    }
    let mut results = Vec::new();
    for handle in handles {
        results.push(handle.await.unwrap().expect("provision"));
    }
    let tenant = results[0].result_tenant_id;
    for r in &results {
        assert_eq!(r.id, results[0].id);
        assert_eq!(r.result_tenant_id, tenant);
        assert_eq!(r.state, identity::ProvisioningState::Active);
    }
    let tenants = fixture
        .registry
        .catalog
        .query_one(sea_orm::Statement::from_string(
            sea_orm::DatabaseBackend::Postgres,
            format!(
                "SELECT COUNT(*)::bigint AS n FROM global_catalog.tenants WHERE id='{}'",
                tenant.unwrap()
            ),
        ))
        .await
        .unwrap()
        .map(|row| row.try_get::<i64>("", "n").unwrap())
        .unwrap();
    assert_eq!(tenants, 1);
    let ops = fixture
        .registry
        .catalog
        .query_one(sea_orm::Statement::from_string(
            sea_orm::DatabaseBackend::Postgres,
            format!(
                "SELECT COUNT(*)::bigint AS n FROM global_catalog.provisioning_operations \
                 WHERE requester_identity='{owner}'"
            ),
        ))
        .await
        .unwrap()
        .map(|row| row.try_get::<i64>("", "n").unwrap())
        .unwrap();
    assert_eq!(ops, 1);
    let seed = canonical_seed_snapshot(&fixture.registry, tenant.unwrap()).await;
    assert_canonical_seed(&seed, &results[0], 1);
    let replay = identity::provision_company(
        &fixture.registry,
        owner,
        ISSUER,
        "race-key",
        &request("Raced Co"),
    )
    .await
    .unwrap();
    assert_eq!(replay.result_tenant_id, tenant);
    assert_eq!(
        seed,
        canonical_seed_snapshot(&fixture.registry, tenant.unwrap()).await,
        "concurrent drivers and replay must not duplicate or rewrite the seed",
    );
}

/// The tenant transaction commits before its catalog step marker. Losing
/// that marker must replay the seed with identical book/calendar identities.
#[tokio::test]
async fn committed_context_without_catalog_marker_replays_unchanged() {
    if common::docker_tests_disabled() {
        eprintln!("Docker tests disabled via SKIP_DOCKER_TESTS");
        return;
    }
    let fixture = fixture("lost_marker").await;
    let owner = Uuid::new_v4();
    let op_id = identity::operation_id(owner, identity::OP_PROVISION_COMPANY, "lost-marker");
    let tenant_id = identity::provisioned_tenant_id(op_id);
    fixture.registry.catalog.execute_unprepared(&format!(
        "CREATE FUNCTION global_catalog.reject_context_marker() RETURNS trigger LANGUAGE plpgsql AS $body$ \
         BEGIN \
           IF NEW.id='{op_id}'::uuid \
              AND NEW.completed_steps @> ARRAY['CONTEXT_SEEDED']::text[] \
              AND NOT (OLD.completed_steps @> ARRAY['CONTEXT_SEEDED']::text[]) THEN \
             RAISE EXCEPTION 'synthetic lost context marker'; \
           END IF; \
           RETURN NEW; \
         END; $body$; \
         CREATE TRIGGER reject_context_marker BEFORE UPDATE ON global_catalog.provisioning_operations \
         FOR EACH ROW EXECUTE FUNCTION global_catalog.reject_context_marker()"
    ))
    .await
    .unwrap();
    let mut req = request("Replay Context");
    req.preferences.fiscal_year_start_month = 4;
    assert!(
        identity::provision_company(&fixture.registry, owner, ISSUER, "lost-marker", &req,)
            .await
            .is_err()
    );

    let pending = identity::operation(&fixture.registry, owner, op_id)
        .await
        .unwrap();
    assert_ne!(pending.state, identity::ProvisioningState::Active);
    assert!(!pending.step_completed(step::CONTEXT_SEEDED));
    assert_eq!(
        tenant_status(&fixture.registry, tenant_id).await,
        "PROVISIONING"
    );
    assert!(
        identity::require_writable_entity(&fixture.registry, tenant_id)
            .await
            .is_err()
    );
    let committed_seed = canonical_seed_snapshot(&fixture.registry, tenant_id).await;
    assert_canonical_seed(&committed_seed, &pending, 4);

    fixture
        .registry
        .catalog
        .execute_unprepared(
            "DROP TRIGGER reject_context_marker ON global_catalog.provisioning_operations; \
         DROP FUNCTION global_catalog.reject_context_marker()",
        )
        .await
        .unwrap();
    let resumed = identity::resume_operation(&fixture.registry, owner, op_id)
        .await
        .unwrap();
    assert_eq!(resumed.state, identity::ProvisioningState::Active);
    assert_eq!(resumed.result_tenant_id, Some(tenant_id));
    assert_eq!(
        committed_seed,
        canonical_seed_snapshot(&fixture.registry, tenant_id).await,
        "a committed seed is reused after the catalog marker is lost",
    );
}

/// A mid-protocol failure leaves catalog+tenant inactive but recorded and
/// repairable — resume retries the remaining steps with the same IDs
/// (ADR-0007: recorded partial state, no cross-database fiction).
#[tokio::test]
async fn partial_failure_is_inactive_and_repairable() {
    if common::docker_tests_disabled() {
        eprintln!("Docker tests disabled via SKIP_DOCKER_TESTS");
        return;
    }
    let fixture = fixture("repair").await;
    let owner = Uuid::new_v4();

    // Sabotage the to-be-created schema: a malformed legal_entity_profile
    // makes CONTEXT_SEEDED fail deterministically.
    let op_id = identity::operation_id(owner, identity::OP_PROVISION_COMPANY, "sab-1");
    let tenant_id = identity::provisioned_tenant_id(op_id);
    let schema = workspaces::schema_name(tenant_id);
    let pool = fixture
        .registry
        .dedicated_tenant_pool_connection()
        .await
        .unwrap();
    pool.execute_unprepared(&format!("CREATE SCHEMA IF NOT EXISTS \"{schema}\""))
        .await
        .unwrap();
    pool.execute_unprepared(&format!(
        "CREATE TABLE {schema}.legal_entity_profile (bogus TEXT)"
    ))
    .await
    .unwrap();

    let failed =
        identity::provision_company(&fixture.registry, owner, ISSUER, "sab-1", &request("Fixme"))
            .await;
    assert!(failed.is_err(), "sabotaged run must fail");

    // Inactive and recorded: catalog keeps the operation + partial state.
    let op = identity::operation(&fixture.registry, owner, op_id)
        .await
        .unwrap();
    assert_eq!(op.state, identity::ProvisioningState::Failed);
    assert!(op.failure_code.is_some());
    // The catalog claim is never re-run; the failed step is unrecorded, and
    // its predecessor is unmarked so a repair drive replays it (recreating
    // tenant-side resources damaged after it was recorded).
    assert!(op.step_completed(step::CATALOG_RECORDED));
    assert!(!op.step_completed(step::SCHEMA_EXPANDED));
    assert!(!op.step_completed(step::CONTEXT_SEEDED));
    assert!(!op.step_completed(step::ACTIVATED));
    assert_eq!(
        tenant_status(&fixture.registry, tenant_id).await,
        "PROVISIONING"
    );
    let entity = identity::entity(&fixture.registry, op.result_entity_id.unwrap())
        .await
        .unwrap();
    assert_eq!(entity.status, identity::EntityStatus::Provisioning);
    // Half-created: unavailable for financial writes.
    let write = identity::require_writable_entity(&fixture.registry, tenant_id).await;
    assert!(write.is_err());
    assert_eq!(
        write.unwrap_err().code,
        identity::IdentityErrorCode::RetryableConflict
    );

    // Repair the schema, resume — same operation, same IDs, completes.
    pool.execute_unprepared(&format!("DROP TABLE {schema}.legal_entity_profile"))
        .await
        .unwrap();
    let resumed = identity::resume_operation(&fixture.registry, owner, op_id)
        .await
        .expect("resume");
    assert_eq!(resumed.state, identity::ProvisioningState::Active);
    assert_eq!(resumed.result_tenant_id, Some(tenant_id));
    for s in step::ALL {
        assert!(resumed.step_completed(s), "missing step {s}");
    }
    assert_eq!(tenant_status(&fixture.registry, tenant_id).await, "ACTIVE");
    assert!(
        identity::require_writable_entity(&fixture.registry, tenant_id)
            .await
            .is_ok()
    );
}

/// A second user may add an entity to an organization only with an org admin
/// role; the entity grants THEM membership — never the reverse.
#[tokio::test]
async fn existing_org_requires_admin_and_scopes_membership() {
    if common::docker_tests_disabled() {
        eprintln!("Docker tests disabled via SKIP_DOCKER_TESTS");
        return;
    }
    let fixture = fixture("orgs").await;
    let owner = Uuid::new_v4();
    let colleague = Uuid::new_v4();

    let first =
        identity::provision_company(&fixture.registry, owner, ISSUER, "o-1", &request("Alpha"))
            .await
            .unwrap();
    let org_id = first.result_organization_id.unwrap();

    // Non-member cannot provision into the org.
    let stranger_req = identity::ProvisionCompanyRequest {
        organization: identity::OrganizationTarget::Existing {
            organization_id: org_id,
        },
        ..request("Beta")
    };
    let denied =
        identity::provision_company(&fixture.registry, colleague, ISSUER, "o-2", &stranger_req)
            .await;
    assert!(denied.is_err());
    assert_eq!(
        denied.unwrap_err().code,
        identity::IdentityErrorCode::Forbidden
    );

    // A plain MEMBER still cannot — only OWNER/ADMIN can extend the org.
    identity::add_organization_member(
        &fixture.registry,
        owner,
        org_id,
        colleague,
        identity::OrganizationRole::Member,
    )
    .await
    .unwrap();
    let denied =
        identity::provision_company(&fixture.registry, colleague, ISSUER, "o-2", &stranger_req)
            .await;
    assert!(denied.is_err());

    let admin_req = identity::ProvisionCompanyRequest {
        organization: identity::OrganizationTarget::Existing {
            organization_id: org_id,
        },
        ..request("Beta")
    };
    let elevated = Uuid::new_v4();
    identity::add_organization_member(
        &fixture.registry,
        owner,
        org_id,
        elevated,
        identity::OrganizationRole::Admin,
    )
    .await
    .unwrap();
    let second =
        identity::provision_company(&fixture.registry, elevated, ISSUER, "o-3", &admin_req).await;
    let second = second.expect("admin provisions into existing org");
    assert_eq!(second.state, identity::ProvisioningState::Active);
    let org_entities = identity::entities_in_organization(&fixture.registry, org_id)
        .await
        .unwrap();
    assert_eq!(org_entities.len(), 2);
    // The admin is a member only of the entity they provisioned.
    let visible = identity::entities_for_user(&fixture.registry, elevated)
        .await
        .unwrap();
    assert_eq!(visible.len(), 1);
    assert_eq!(visible[0].entity_id, second.result_entity_id.unwrap());
}

/// Operations are bound to their requester — another identity can neither
/// read nor resume them.
#[tokio::test]
async fn operations_are_requester_scoped() {
    if common::docker_tests_disabled() {
        eprintln!("Docker tests disabled via SKIP_DOCKER_TESTS");
        return;
    }
    let fixture = fixture("scope").await;
    let owner = Uuid::new_v4();
    let other = Uuid::new_v4();
    let op =
        identity::provision_company(&fixture.registry, owner, ISSUER, "sc-1", &request("Solo"))
            .await
            .unwrap();

    let viewed = identity::operation(&fixture.registry, other, op.id).await;
    assert!(viewed.is_err());
    assert_eq!(
        viewed.unwrap_err().code,
        identity::IdentityErrorCode::Forbidden
    );
    let resumed = identity::resume_operation(&fixture.registry, other, op.id).await;
    assert!(resumed.is_err());
    let missing = Uuid::new_v4();
    let not_found = identity::operation(&fixture.registry, owner, missing).await;
    assert!(not_found.is_err());
    assert_eq!(
        not_found.unwrap_err().code,
        identity::IdentityErrorCode::ResourceNotFound
    );
}

/// Standalone organization creation is itself a recorded, replayable op.
#[tokio::test]
async fn create_organization_replays_idempotently() {
    if common::docker_tests_disabled() {
        eprintln!("Docker tests disabled via SKIP_DOCKER_TESTS");
        return;
    }
    let fixture = fixture("orgcreate").await;
    let owner = Uuid::new_v4();

    let first =
        identity::create_organization(&fixture.registry, owner, ISSUER, "org-1", "Group Co")
            .await
            .unwrap();
    assert_eq!(first.state, identity::ProvisioningState::Active);
    let replay =
        identity::create_organization(&fixture.registry, owner, ISSUER, "org-1", "Group Co")
            .await
            .unwrap();
    assert_eq!(replay.result_organization_id, first.result_organization_id);
    let conflict =
        identity::create_organization(&fixture.registry, owner, ISSUER, "org-1", "Other Co").await;
    assert!(conflict.is_err());
    assert_eq!(
        conflict.unwrap_err().code,
        identity::IdentityErrorCode::IdempotencyConflict
    );

    let members =
        identity::organization_members(&fixture.registry, first.result_organization_id.unwrap())
            .await
            .unwrap();
    assert_eq!(members.len(), 1);
    assert_eq!(members[0].role, identity::OrganizationRole::Owner);
}
