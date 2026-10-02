//! Identity directory + legacy tenant→entity mapping (P03, §5.1/§5.5).
//!
//! Covers the acceptance surface that does not need the provisioning
//! command itself: deterministic backfill, compat-mirror preservation, and
//! the ADR-0002 rule that organization membership never expands into entity
//! access. The P03 catalog DDL is applied directly here — the registered
//! migration is a controller-owned integration
//! (docs/finance-os/proposals/P03/migrations/).

mod common;

use common::{create_database, settings_for, start_postgres};
use sea_orm::{ConnectionTrait, DatabaseConnection};
use std::sync::Arc;
use uuid::Uuid;

use core_lib::db::DbRegistry;
use core_lib::finance::identity;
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

struct Fixture {
    _container: testcontainers::ContainerAsync<testcontainers_modules::postgres::Postgres>,
    registry: Arc<DbRegistry>,
}

async fn fixture(tag: &str) -> Fixture {
    let (container, base_url, host, port_raw) = start_postgres().await;
    let port: u16 = port_raw.parse().unwrap();
    let catalog_db = format!("fi_{tag}_catalog");
    let pool_db = format!("fi_{tag}_pool");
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
    // Baseline migrator cannot know P03's tables — the proposal file carries
    // the identical text for the controller-registered revision.
    ConnectionTrait::execute_unprepared(&registry.catalog, identity::ddl::CATALOG_DDL)
        .await
        .expect("identity catalog ddl");
    Fixture {
        _container: container,
        registry,
    }
}

fn catalog(registry: &DbRegistry) -> &DatabaseConnection {
    &registry.catalog
}

/// Legacy-provision a workspace for `owner` (the pre-P03 one-owner path).
async fn legacy_workspace(registry: &DbRegistry, owner: Uuid, key: &str, name: &str) -> Uuid {
    let ws = workspaces::provision(
        registry,
        owner,
        ISSUER,
        key,
        CreateWorkspace {
            name: name.to_string(),
            preferences: preferences(),
        },
    )
    .await
    .expect("legacy provision");
    assert_eq!(ws.status, "ACTIVE");
    ws.id
}

async fn assign_member(registry: &DbRegistry, user: Uuid, tenant: Uuid, role: &str, scopes: &str) {
    catalog(registry)
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.users (id,email,password_hash,first_name,last_name) \
             VALUES ('{user}','{user}@test','!external-auth','','') ON CONFLICT (id) DO NOTHING"
        ))
        .await
        .unwrap();
    catalog(registry)
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.tenant_assignments \
             (user_id,tenant_id,assigned_role,granted_scopes) \
             VALUES ('{user}','{tenant}','{role}',ARRAY[{scopes}]::text[])"
        ))
        .await
        .unwrap();
}

async fn assignment_rows(registry: &DbRegistry, tenant: Uuid) -> Vec<(Uuid, String, Vec<String>)> {
    catalog(registry)
        .query_all(sea_orm::Statement::from_string(
            sea_orm::DatabaseBackend::Postgres,
            format!(
                "SELECT user_id, assigned_role::text AS assigned_role, granted_scopes \
                 FROM global_catalog.tenant_assignments WHERE tenant_id='{tenant}' ORDER BY user_id"
            ),
        ))
        .await
        .unwrap()
        .iter()
        .map(|row| {
            (
                row.try_get("", "user_id").unwrap(),
                row.try_get("", "assigned_role").unwrap(),
                row.try_get("", "granted_scopes").unwrap(),
            )
        })
        .collect()
}

/// Legacy tenant maps to exactly one entity in one derived organization;
/// roles/scopes survive verbatim through the explicit mirror; an org member
/// gains no entity access they didn't already have (ADR-0002).
#[tokio::test]
async fn legacy_tenant_maps_without_access_expansion() {
    if std::env::var("SKIP_DOCKER_TESTS").is_ok() {
        eprintln!("Docker tests disabled via SKIP_DOCKER_TESTS");
        return;
    }
    let fixture = fixture("map").await;
    let owner = Uuid::new_v4();
    let manager = Uuid::new_v4();
    let tenant = legacy_workspace(&fixture.registry, owner, "k1", "Legacy Co").await;
    assign_member(
        &fixture.registry,
        manager,
        tenant,
        "FINANCE_MANAGER",
        "'ledger:read'",
    )
    .await;

    let before = assignment_rows(&fixture.registry, tenant).await;
    let outcome = identity::map_existing_tenant(&fixture.registry, tenant)
        .await
        .expect("map");
    assert!(outcome.schema_present);
    assert!(outcome.profile_seeded);
    assert_eq!(outcome.tenant_id, tenant);
    assert_eq!(
        outcome.organization_id,
        identity::legacy_organization_id(tenant)
    );
    assert_eq!(outcome.entity_id, identity::legacy_entity_id(tenant));

    // Catalog side: entity is ACTIVE and bound 1:1 to the tenant.
    let entity = identity::entity(&fixture.registry, outcome.entity_id)
        .await
        .unwrap();
    assert_eq!(entity.status, identity::EntityStatus::Active);
    assert_eq!(entity.tenant_id, tenant);

    // tenant_assignments rows untouched — same rows, same role/scopes.
    let after = assignment_rows(&fixture.registry, tenant).await;
    assert_eq!(before, after);

    // Entity memberships mirror each assignment (owner + manager), linked.
    let memberships = identity::memberships_for_entity(&fixture.registry, outcome.entity_id)
        .await
        .unwrap();
    assert_eq!(memberships.len(), 2);
    assert_eq!(outcome.memberships_mapped, 2);
    for m in &memberships {
        assert!(m.tenant_assignment_id.is_some());
        assert_eq!(m.status, identity::MembershipStatus::Active);
    }
    let owner_membership = memberships
        .iter()
        .find(|m| m.subject == identity::MembershipSubject::User(owner))
        .unwrap();
    assert_eq!(owner_membership.role, "COMPANY_OWNER");
    assert_eq!(
        owner_membership.granted_scopes,
        workspaces::OWNER_SCOPES
            .iter()
            .map(|s| s.to_string())
            .collect::<Vec<_>>()
    );
    let manager_membership = memberships
        .iter()
        .find(|m| m.subject == identity::MembershipSubject::User(manager))
        .unwrap();
    assert_eq!(manager_membership.role, "FINANCE_MANAGER");
    assert_eq!(manager_membership.granted_scopes, vec!["ledger:read"]);

    // Organization memberships group, never grant: owner→OWNER,
    // manager→MEMBER; neither widens entity reach.
    let org_members = identity::organization_members(&fixture.registry, outcome.organization_id)
        .await
        .unwrap();
    assert_eq!(org_members.len(), 2);
    let manager_org = org_members.iter().find(|m| m.user_id == manager).unwrap();
    assert_eq!(manager_org.role, identity::OrganizationRole::Member);

    // entities_for_user honors the mirror — no org-wide expansion.
    let owner_entities = identity::entities_for_user(&fixture.registry, owner)
        .await
        .unwrap();
    assert_eq!(owner_entities.len(), 1);
    let outsider = Uuid::new_v4();
    assert!(
        identity::entities_for_user(&fixture.registry, outsider)
            .await
            .unwrap()
            .is_empty()
    );

    // And the tenant-local profile was written for the write path.
    let pool = fixture
        .registry
        .dedicated_tenant_pool_connection()
        .await
        .unwrap();
    let row = pool
        .query_one(sea_orm::Statement::from_string(
            sea_orm::DatabaseBackend::Postgres,
            format!(
                "SELECT entity_id, functional_currency, migration_state FROM \
                 {}.legal_entity_profile WHERE singleton=TRUE",
                workspaces::schema_name(tenant)
            ),
        ))
        .await
        .unwrap()
        .expect("profile row");
    assert_eq!(
        row.try_get::<Uuid>("", "entity_id").unwrap(),
        outcome.entity_id
    );
    assert_eq!(
        row.try_get::<String>("", "functional_currency").unwrap(),
        "USD"
    );
    assert_eq!(
        row.try_get::<String>("", "migration_state").unwrap(),
        "MAPPED"
    );
}

/// Re-running the map converges on identical derived IDs — and repairing a
/// missing directory row lands on the same ids instead of minting new ones.
#[tokio::test]
async fn legacy_map_is_idempotent_and_repairable() {
    if std::env::var("SKIP_DOCKER_TESTS").is_ok() {
        eprintln!("Docker tests disabled via SKIP_DOCKER_TESTS");
        return;
    }
    let fixture = fixture("replay").await;
    let owner = Uuid::new_v4();
    let tenant = legacy_workspace(&fixture.registry, owner, "k1", "Replay Co").await;

    let first = identity::map_existing_tenant(&fixture.registry, tenant)
        .await
        .unwrap();
    let second = identity::map_existing_tenant(&fixture.registry, tenant)
        .await
        .unwrap();
    assert_eq!(first.entity_id, second.entity_id);
    assert_eq!(first.organization_id, second.organization_id);

    // Simulate a partial repair: delete the mirror + directory row, re-map.
    catalog(&fixture.registry)
        .execute_unprepared(&format!(
            "DELETE FROM global_catalog.entity_memberships WHERE entity_id='{}'; \
             DELETE FROM global_catalog.legal_entity_directory WHERE entity_id='{}'",
            first.entity_id, first.entity_id
        ))
        .await
        .unwrap();
    let repaired = identity::map_existing_tenant(&fixture.registry, tenant)
        .await
        .unwrap();
    assert_eq!(repaired.entity_id, first.entity_id);
    assert_eq!(repaired.organization_id, first.organization_id);
    assert_eq!(repaired.memberships_mapped, 1);
}

/// Directory reads stay entity-confined: a user assigned to one entity of an
/// organization sees only that entity — even when the org owns another.
#[tokio::test]
async fn directory_reads_are_entity_confined() {
    if std::env::var("SKIP_DOCKER_TESTS").is_ok() {
        eprintln!("Docker tests disabled via SKIP_DOCKER_TESTS");
        return;
    }
    let fixture = fixture("confine").await;
    let owner = Uuid::new_v4();
    let member = Uuid::new_v4();
    let tenant = legacy_workspace(&fixture.registry, owner, "k1", "Entity One").await;
    let outcome = identity::map_existing_tenant(&fixture.registry, tenant)
        .await
        .unwrap();

    // member holds an org membership only — no entity access.
    identity::add_organization_member(
        &fixture.registry,
        owner,
        outcome.organization_id,
        member,
        identity::OrganizationRole::Member,
    )
    .await
    .unwrap();
    assert!(
        identity::entities_for_user(&fixture.registry, member)
            .await
            .unwrap()
            .is_empty()
    );
    // But the org admin can list the org's entities.
    let entities = identity::entities_in_organization(&fixture.registry, outcome.organization_id)
        .await
        .unwrap();
    assert_eq!(entities.len(), 1);

    // Grant the member a real entity membership → visibility opens.
    let granted = identity::grant_entity_membership(
        &fixture.registry,
        owner,
        outcome.entity_id,
        member,
        "DATA_ENTRY",
        &["ledger:read".to_string()],
    )
    .await
    .unwrap();
    let visible = identity::entities_for_user(&fixture.registry, member)
        .await
        .unwrap();
    assert_eq!(visible.len(), 1);
    // Compat mirror: a tenant_assignments row appeared with the same shape.
    let rows = assignment_rows(&fixture.registry, tenant).await;
    let member_row = rows.iter().find(|(u, _, _)| *u == member).unwrap();
    assert_eq!(member_row.1, "DATA_ENTRY");
    assert_eq!(member_row.2, vec!["ledger:read".to_string()]);

    // Non-admins cannot grant; org membership alone doesn't authorize.
    let stranger = Uuid::new_v4();
    let denied = identity::grant_entity_membership(
        &fixture.registry,
        stranger,
        outcome.entity_id,
        stranger,
        "DATA_ENTRY",
        &["ledger:read".to_string()],
    )
    .await;
    assert!(denied.is_err());
    assert_eq!(
        denied.unwrap_err().code,
        identity::IdentityErrorCode::Forbidden
    );

    // End the membership → authz version bumps, compat row is removed,
    // entity disappears from the user's reach.
    let ended = identity::end_entity_membership(
        &fixture.registry,
        owner,
        granted.id,
        granted_row_version(&fixture.registry, granted.id).await,
    )
    .await
    .unwrap();
    assert_eq!(ended.status, identity::MembershipStatus::Ended);
    assert!(ended.authorization_version > 1);
    assert!(
        identity::entities_for_user(&fixture.registry, member)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        assignment_rows(&fixture.registry, tenant)
            .await
            .iter()
            .all(|(u, _, _)| *u != member)
    );
}

async fn granted_row_version(registry: &DbRegistry, membership_id: Uuid) -> i32 {
    catalog(registry)
        .query_one(sea_orm::Statement::from_string(
            sea_orm::DatabaseBackend::Postgres,
            format!(
                "SELECT version FROM global_catalog.entity_memberships WHERE id='{membership_id}'"
            ),
        ))
        .await
        .unwrap()
        .map(|row| row.try_get("", "version").unwrap())
        .unwrap()
}

/// Service principals get entity-scoped capability memberships, store only a
/// credential reference, and revocation ends their membership + bumps the
/// authorization version.
#[tokio::test]
async fn service_principal_lifecycle() {
    if std::env::var("SKIP_DOCKER_TESTS").is_ok() {
        eprintln!("Docker tests disabled via SKIP_DOCKER_TESTS");
        return;
    }
    let fixture = fixture("principal").await;
    let owner = Uuid::new_v4();
    let tenant = legacy_workspace(&fixture.registry, owner, "k1", "Principal Co").await;
    let outcome = identity::map_existing_tenant(&fixture.registry, tenant)
        .await
        .unwrap();

    let principal = identity::register_service_principal(
        &fixture.registry,
        owner,
        outcome.entity_id,
        "nightly-sync",
        &["ledger:read".to_string(), "media:read".to_string()],
        "vault://kv/prod/nightly-sync",
        None,
    )
    .await
    .unwrap();
    assert_eq!(principal.status, identity::PrincipalStatus::Active);
    assert_eq!(principal.tenant_id, tenant);
    assert_eq!(principal.credential_ref, "vault://kv/prod/nightly-sync");

    // The principal reaches the entity; its membership is its own row.
    let entities = identity::entities_for_principal(&fixture.registry, principal.id)
        .await
        .unwrap();
    assert_eq!(entities.len(), 1);

    // A member-only actor cannot revoke.
    let member = Uuid::new_v4();
    identity::add_organization_member(
        &fixture.registry,
        owner,
        outcome.organization_id,
        member,
        identity::OrganizationRole::Member,
    )
    .await
    .unwrap();
    let denied = identity::revoke_service_principal(
        &fixture.registry,
        member,
        principal.id,
        principal.version,
    )
    .await;
    assert!(denied.is_err());
    assert_eq!(
        denied.unwrap_err().code,
        identity::IdentityErrorCode::Forbidden
    );

    let revoked = identity::revoke_service_principal(
        &fixture.registry,
        owner,
        principal.id,
        principal.version,
    )
    .await
    .unwrap();
    assert_eq!(revoked.status, identity::PrincipalStatus::Revoked);
    assert!(revoked.revoked_at.is_some());
    assert!(
        identity::entities_for_principal(&fixture.registry, principal.id)
            .await
            .unwrap()
            .is_empty()
    );
    let memberships = identity::memberships_for_entity(&fixture.registry, outcome.entity_id)
        .await
        .unwrap();
    let principal_membership = memberships
        .iter()
        .find(|m| m.subject == identity::MembershipSubject::ServicePrincipal(principal.id))
        .unwrap();
    assert_eq!(
        principal_membership.status,
        identity::MembershipStatus::Ended
    );
    assert!(principal_membership.authorization_version > 1);
}

/// Org archive is soft-only and version-checked.
#[tokio::test]
async fn organization_archives_only_with_current_version() {
    if std::env::var("SKIP_DOCKER_TESTS").is_ok() {
        eprintln!("Docker tests disabled via SKIP_DOCKER_TESTS");
        return;
    }
    let fixture = fixture("archive").await;
    let owner = Uuid::new_v4();
    let tenant = legacy_workspace(&fixture.registry, owner, "k1", "Archive Co").await;
    let outcome = identity::map_existing_tenant(&fixture.registry, tenant)
        .await
        .unwrap();

    let stale =
        identity::archive_organization(&fixture.registry, owner, outcome.organization_id, 99).await;
    assert!(stale.is_err());
    assert_eq!(
        stale.unwrap_err().code,
        identity::IdentityErrorCode::VersionConflict
    );

    let org = identity::organization(&fixture.registry, outcome.organization_id)
        .await
        .unwrap();
    let archived = identity::archive_organization(
        &fixture.registry,
        owner,
        outcome.organization_id,
        org.version,
    )
    .await
    .unwrap();
    assert_eq!(
        archived.lifecycle,
        identity::OrganizationLifecycle::Archived
    );
    // Row survives — soft archive only.
    let reread = identity::organization(&fixture.registry, outcome.organization_id)
        .await
        .unwrap();
    assert_eq!(reread.lifecycle, identity::OrganizationLifecycle::Archived);
}
