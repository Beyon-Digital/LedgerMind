//! Database-backed proofs for accounting firms (spec
//! `.kiro/specs/accounting-firms/`, ADR-0018): a firm's people reach a client's
//! books only through an assignment under the ceiling the client set, ending
//! the attachment removes exactly the firm's access, and nobody outside a firm
//! learns anything about it.
//!
//! Runs against ANY reachable Postgres, like `usable_core_db.rs`:
//!
//! ```text
//! LEDGERMIND_TEST_PG_HOST=localhost LEDGERMIND_TEST_PG_USER=postgres \
//! CARGO_INCREMENTAL=0 cargo test --test accounting_firms_db
//! ```
//!
//! With the host unset every test prints a notice and passes.

use std::collections::BTreeSet;
use std::future::Future;
use std::sync::Arc;

use core_lib::config::{DbTarget, Settings};
use core_lib::db::DbRegistry;
use core_lib::finance::identity::{self, OrganizationTarget, ProvisionCompanyRequest};
use core_lib::firms::{self, LinkKind, CLIENT_ROLES};
use core_lib::workspaces::{Preferences, WorkspaceError};
use proptest::prelude::*;
use proptest::test_runner::{Config, TestCaseError, TestRunner};
use sea_orm::{ConnectionTrait, Database, DatabaseBackend, DatabaseConnection, Statement};
use uuid::Uuid;

const ISSUER: &str = "https://issuer.test";

struct World {
    admin: DatabaseConnection,
    name: String,
    registry: Arc<DbRegistry>,
}

impl World {
    async fn create() -> Option<World> {
        let Ok(host) = std::env::var("LEDGERMIND_TEST_PG_HOST") else {
            eprintln!("accounting_firms_db: LEDGERMIND_TEST_PG_HOST not set, skipping");
            return None;
        };
        let port: u16 = std::env::var("LEDGERMIND_TEST_PG_PORT")
            .ok()
            .and_then(|p| p.parse().ok())
            .unwrap_or(5432);
        let user = std::env::var("LEDGERMIND_TEST_PG_USER").unwrap_or_else(|_| "postgres".into());
        let password = std::env::var("LEDGERMIND_TEST_PG_PASSWORD").unwrap_or_default();
        let target = |db: &str| DbTarget::new(&host, port, db, &user, &password);
        let admin = Database::connect(target("postgres").url())
            .await
            .expect("admin database");
        let name = format!("lm_firm_{}", &Uuid::new_v4().simple().to_string()[..12]);
        admin
            .execute_unprepared(&format!("CREATE DATABASE \"{name}\""))
            .await
            .expect("scratch database");
        let registry = Arc::new(
            DbRegistry::from_settings(&Settings {
                global_catalog: target(&name),
                tenant_pool: target(&name),
            })
            .await
            .expect("registry"),
        );
        registry
            .catalog
            .execute_unprepared(
                "CREATE EXTENSION IF NOT EXISTS \"uuid-ossp\" WITH SCHEMA public; \
                 CREATE SCHEMA IF NOT EXISTS global_catalog;",
            )
            .await
            .expect("extension");
        core_lib::db::bootstrap(&registry).await.expect("bootstrap");
        Some(World {
            admin,
            name,
            registry,
        })
    }

    async fn finish(self) {
        let World {
            admin,
            name,
            registry,
        } = self;
        drop(registry);
        let _ = admin
            .execute_unprepared(&format!("DROP DATABASE IF EXISTS \"{name}\" WITH (FORCE)"))
            .await;
    }

    /// A company owned by `owner`: its tenant id.
    async fn workspace(&self, owner: Uuid, name: &str) -> Uuid {
        identity::provision_company(
            &self.registry,
            owner,
            ISSUER,
            &format!("firm-{}", Uuid::new_v4().simple()),
            &ProvisionCompanyRequest {
                organization: OrganizationTarget::New {
                    name: format!("{name} Group"),
                },
                entity_display_name: name.to_string(),
                preferences: Preferences {
                    base_currency: "INR".into(),
                    country: "IN".into(),
                    fiscal_year_start_month: 4,
                    business_type: "service".into(),
                },
                accounting_timezone: "UTC".into(),
                country_pack_version: None,
            },
        )
        .await
        .expect("provision")
        .result_tenant_id
        .expect("tenant")
    }

    /// A person the catalog knows (membership rows need the account row).
    async fn person(&self) -> Uuid {
        let id = Uuid::new_v4();
        self.registry
            .catalog
            .execute_unprepared(&format!(
                "INSERT INTO global_catalog.users (id,email,password_hash,first_name,last_name) \
                 VALUES ('{id}','{id}@external.invalid','!external-auth','','')"
            ))
            .await
            .expect("person");
        id
    }

    /// Put a known person in a firm with a role, as a spent link would.
    async fn firm_member(&self, firm: Uuid, role: &str) -> Uuid {
        let id = self.person().await;
        self.registry
            .catalog
            .execute_unprepared(&format!(
                "INSERT INTO global_catalog.firm_members (firm_id,user_id,firm_role) \
                 VALUES ('{firm}','{id}','{role}')"
            ))
            .await
            .expect("firm member");
        id
    }

    /// A membership that does not come from any firm, as an accepted invite
    /// writes it.
    async fn direct_member(&self, tenant: Uuid, role: &str) -> Uuid {
        let id = self.person().await;
        self.registry
            .catalog
            .execute_unprepared(&format!(
                "INSERT INTO global_catalog.tenant_assignments (user_id,tenant_id,assigned_role,granted_scopes) \
                 VALUES ('{id}','{tenant}','{role}'::global_catalog.user_role,'{{ledger:read}}'); \
                 INSERT INTO global_catalog.entity_memberships \
                   (entity_id,user_id,role,granted_scopes,tenant_assignment_id) \
                 SELECT e.entity_id,'{id}','{role}'::global_catalog.user_role,'{{ledger:read}}',ta.id \
                 FROM global_catalog.legal_entity_directory e, global_catalog.tenant_assignments ta \
                 WHERE e.tenant_id='{tenant}' AND ta.user_id='{id}' AND ta.tenant_id='{tenant}'"
            ))
            .await
            .expect("direct member");
        id
    }

    /// Who can open the workspace now: (person, role, firm it comes from).
    async fn access(&self, tenant: Uuid) -> BTreeSet<(Uuid, String, Option<Uuid>)> {
        let memberships = self
            .registry
            .catalog
            .query_all(Statement::from_string(
                DatabaseBackend::Postgres,
                format!(
                    "SELECT m.user_id, m.role::text AS role, m.firm_id \
                     FROM global_catalog.entity_memberships m \
                     JOIN global_catalog.legal_entity_directory e ON e.entity_id = m.entity_id \
                     WHERE e.tenant_id = '{tenant}' AND m.status = 'ACTIVE' AND m.user_id IS NOT NULL"
                ),
            ))
            .await
            .expect("memberships");
        let set: BTreeSet<(Uuid, String, Option<Uuid>)> = memberships
            .iter()
            .map(|r| {
                (
                    r.try_get("", "user_id").unwrap(),
                    r.try_get("", "role").unwrap(),
                    r.try_get("", "firm_id").unwrap(),
                )
            })
            .collect();
        // The perimeter's own table must agree: it is what sign-in reads.
        let assignments = self
            .registry
            .catalog
            .query_all(Statement::from_string(
                DatabaseBackend::Postgres,
                format!(
                    "SELECT user_id, assigned_role::text AS role, firm_id \
                     FROM global_catalog.tenant_assignments WHERE tenant_id = '{tenant}'"
                ),
            ))
            .await
            .expect("assignments");
        let perimeter: BTreeSet<(Uuid, String, Option<Uuid>)> = assignments
            .iter()
            .map(|r| {
                (
                    r.try_get("", "user_id").unwrap(),
                    r.try_get("", "role").unwrap(),
                    r.try_get("", "firm_id").unwrap(),
                )
            })
            .collect();
        assert_eq!(set, perimeter, "memberships and assignments agree");
        set
    }
}

/// Run `body` for `cases` generated values, without a deadline.
fn check<S, F, Fut>(cases: u32, strategy: S, body: F)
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

fn client_ids(clients: &[serde_json::Value]) -> BTreeSet<Uuid> {
    clients
        .iter()
        .map(|c| c["tenant_id"].as_str().unwrap().parse().unwrap())
        .collect()
}

/// The whole flow by example: a firm, a person joining by link, a client
/// attaching by link with a ceiling, an assignment under and over the ceiling,
/// the ceiling lowered, and the attachment ended.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_firm_reaches_a_client_only_as_the_client_allows() {
    let Some(world) = World::create().await else {
        return;
    };
    let reg = &world.registry;
    let owner = Uuid::new_v4();
    let tenant = world.workspace(owner, "Aster Studio").await;
    let partner = world.person().await;
    let staff = world.person().await;
    let stranger = world.person().await;

    // A firm, and a person joining it by a single-use link.
    let firm: Uuid = firms::create_firm(reg, partner, ISSUER, "  Birch & Co  ")
        .await
        .expect("firm")["id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let member_link = firms::create_link(
        reg,
        firm,
        partner,
        LinkKind::Member { firm_role: "STAFF" },
        Some("Asha".into()),
        None,
    )
    .await
    .expect("member link");
    assert!(member_link.token.starts_with("lmf_"));
    let joined = firms::join_firm(reg, staff, ISSUER, &member_link.token)
        .await
        .expect("join");
    assert_eq!(joined["firm_role"], "STAFF");
    assert_eq!(joined["name"], "Birch & Co");
    // The link is spent.
    assert!(matches!(
        firms::join_firm(reg, stranger, ISSUER, &member_link.token).await,
        Err(WorkspaceError::Forbidden)
    ));
    // Staff cannot invite, attach or assign; a stranger learns nothing.
    assert!(matches!(
        firms::create_link(reg, firm, staff, LinkKind::Client, None, None).await,
        Err(WorkspaceError::Forbidden)
    ));
    assert!(matches!(
        firms::clients(reg, firm, stranger).await,
        Err(WorkspaceError::NotFound)
    ));
    assert!(matches!(
        firms::members(reg, firm, stranger).await,
        Err(WorkspaceError::NotFound)
    ));
    assert!(firms::firms_for(reg, stranger).await.unwrap().is_empty());

    // The client's owner attaches the firm and sets the ceiling.
    let client_link = firms::create_link(reg, firm, partner, LinkKind::Client, None, None)
        .await
        .expect("client link");
    assert_eq!(
        firms::client_link_firm(reg, &client_link.token)
            .await
            .expect("link names its firm")["name"],
        "Birch & Co"
    );
    // Only the owner may attach, and never with the owner role.
    assert!(matches!(
        firms::attach_with_link(reg, partner, tenant, &client_link.token, "CA_PARTNER").await,
        Err(WorkspaceError::Forbidden)
    ));
    assert!(matches!(
        firms::attach_with_link(reg, owner, tenant, &client_link.token, "COMPANY_OWNER").await,
        Err(WorkspaceError::Invalid(_))
    ));
    firms::attach_with_link(reg, owner, tenant, &client_link.token, "CA_PARTNER")
        .await
        .expect("attach");
    // A partner sees the client; nobody from the firm can open it yet.
    assert_eq!(
        client_ids(&firms::clients(reg, firm, partner).await.unwrap()),
        BTreeSet::from([tenant])
    );
    assert!(firms::clients(reg, firm, staff).await.unwrap().is_empty());
    assert!(core_lib::auth::workspace_memberships(reg, partner)
        .await
        .unwrap()
        .is_empty());
    let before = world.access(tenant).await;
    assert_eq!(before.len(), 1, "only the owner");

    // Over the ceiling is refused; under it writes an ordinary membership.
    assert!(matches!(
        firms::assign(reg, partner, firm, tenant, staff, "FINANCE_MANAGER").await,
        Err(WorkspaceError::Forbidden)
    ));
    assert_eq!(world.access(tenant).await, before);
    firms::assign(reg, partner, firm, tenant, staff, "CA_PARTNER")
        .await
        .expect("assign");
    let listed = core_lib::auth::workspace_memberships(reg, staff)
        .await
        .unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].tenant_id, tenant.to_string());
    assert_eq!(listed[0].role, "CA_PARTNER");
    assert_eq!(
        listed[0].firm,
        Some((firm.to_string(), "Birch & Co".to_string())),
        "the workspace list says which firm the access comes from"
    );
    assert!(listed[0]
        .granted_scopes
        .contains(&"ledger:write".to_string()));
    assert!(world
        .access(tenant)
        .await
        .contains(&(staff, "CA_PARTNER".to_string(), Some(firm))));
    assert_eq!(
        client_ids(&firms::clients(reg, firm, staff).await.unwrap()),
        BTreeSet::from([tenant])
    );
    // The owner is not the firm's to assign over.
    world.firm_member(firm, "STAFF").await;
    let owner_in_firm = {
        reg.catalog
            .execute_unprepared(&format!(
                "INSERT INTO global_catalog.firm_members (firm_id,user_id,firm_role) \
                 VALUES ('{firm}','{owner}','STAFF')"
            ))
            .await
            .unwrap();
        owner
    };
    assert!(matches!(
        firms::assign(reg, partner, firm, tenant, owner_in_firm, "CA_PARTNER").await,
        Err(WorkspaceError::Conflict(_))
    ));
    assert!(world
        .access(tenant)
        .await
        .contains(&(owner, "COMPANY_OWNER".to_string(), None)));

    // The owner lowers the ceiling: the assignment follows it down.
    let lowered = firms::set_highest_role(reg, owner, firm, tenant, "EXTERNAL_AUDITOR")
        .await
        .expect("lower");
    assert_eq!(lowered, 1);
    assert!(world.access(tenant).await.contains(&(
        staff,
        "EXTERNAL_AUDITOR".to_string(),
        Some(firm)
    )));

    // The owner ends the attachment: the firm's access is gone, theirs is not.
    let ended = firms::end_client(reg, owner, firm, tenant)
        .await
        .expect("end");
    assert_eq!(ended, 1);
    assert_eq!(world.access(tenant).await, before);
    assert!(core_lib::auth::workspace_memberships(reg, staff)
        .await
        .unwrap()
        .is_empty());
    assert!(firms::clients(reg, firm, partner).await.unwrap().is_empty());
    world.finish().await;
}

/// Property 2 (ending is exact): for any mix of direct and firm memberships in
/// a workspace, after the attachment ends the memberships left are exactly the
/// direct ones and those of other firms.
///
/// Validates: Requirements 1.4, 2.5.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn p2_ending_removes_exactly_the_firms_access() {
    let Some(world) = World::create().await else {
        return;
    };
    let owner = Uuid::new_v4();
    let tenant = world.workspace(owner, "Aster Studio").await;
    let scratch = world;
    let world = &scratch;

    let role = || proptest::sample::select(CLIENT_ROLES);
    let strategy = (
        proptest::collection::vec(role(), 0..4), // this firm's people on the client
        proptest::collection::vec(role(), 0..3), // another firm's people
        proptest::collection::vec(role(), 0..3), // direct members
        any::<bool>(),                           // end the attachment, or remove one person
    );
    check(
        100,
        strategy,
        |(ours, theirs, direct, end_attachment)| async move {
            let reg = &world.registry;
            let boss = world.person().await;
            let mut firms_made = Vec::new();
            for _ in 0..2 {
                let firm: Uuid = firms::create_firm(reg, boss, ISSUER, "Firm")
                    .await
                    .map_err(|e| e.to_string())?["id"]
                    .as_str()
                    .unwrap()
                    .parse()
                    .unwrap();
                firms::attach_own(reg, boss, firm, tenant)
                    .await
                    .expect_err("only the workspace owner's own firm attaches without a link");
                let link = firms::create_link(reg, firm, boss, LinkKind::Client, None, None)
                    .await
                    .map_err(|e| e.to_string())?;
                firms::attach_with_link(reg, owner, tenant, &link.token, "FINANCE_MANAGER")
                    .await
                    .map_err(|e| e.to_string())?;
                firms_made.push(firm);
            }
            let (firm, other) = (firms_made[0], firms_made[1]);
            let mut our_people = Vec::new();
            for role in &ours {
                let person = world.firm_member(firm, "STAFF").await;
                firms::assign(reg, boss, firm, tenant, person, role)
                    .await
                    .map_err(|e| format!("assign ours: {e}"))?;
                our_people.push(person);
            }
            for role in &theirs {
                let person = world.firm_member(other, "STAFF").await;
                firms::assign(reg, boss, other, tenant, person, role)
                    .await
                    .map_err(|e| format!("assign theirs: {e}"))?;
            }
            for role in &direct {
                world.direct_member(tenant, role).await;
            }
            let before = world.access(tenant).await;
            let expected: BTreeSet<_> = if end_attachment || our_people.is_empty() {
                before
                    .iter()
                    .filter(|(_, _, from)| *from != Some(firm))
                    .cloned()
                    .collect()
            } else {
                // Removing one person from the firm ends only their access.
                before
                    .iter()
                    .filter(|(who, _, from)| !(*from == Some(firm) && *who == our_people[0]))
                    .cloned()
                    .collect()
            };

            if end_attachment || our_people.is_empty() {
                let ended = firms::end_client(reg, owner, firm, tenant)
                    .await
                    .map_err(|e| e.to_string())?;
                if ended as usize != ours.len() {
                    return Err(format!("ended {ended} of {}", ours.len()));
                }
            } else {
                firms::remove_member(reg, firm, boss, our_people[0])
                    .await
                    .map_err(|e| e.to_string())?;
            }
            let after = world.access(tenant).await;
            if after != expected {
                return Err(format!("left {after:?}, expected {expected:?}"));
            }

            // Leave the workspace as it began for the next case.
            for firm in [firm, other] {
                let _ = firms::end_client(reg, owner, firm, tenant).await;
            }
            reg.catalog
                .execute_unprepared(&format!(
                    "UPDATE global_catalog.entity_memberships m SET status = 'ENDED' \
                  FROM global_catalog.legal_entity_directory e \
                  WHERE e.entity_id = m.entity_id AND e.tenant_id = '{tenant}' \
                    AND m.status = 'ACTIVE' AND m.user_id <> '{owner}'; \
                 DELETE FROM global_catalog.tenant_assignments \
                  WHERE tenant_id = '{tenant}' AND user_id <> '{owner}'"
                ))
                .await
                .map_err(|e| e.to_string())?;
            Ok(())
        },
    );
    scratch.finish().await;
}

/// Property 3 (visibility): for any firm, members, attachments and
/// assignments, a caller's client list is every attached client for a PARTNER
/// or MANAGER, the assigned clients for STAFF, and nothing for anyone else.
///
/// Validates: Requirements 4.1, 4.6.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn p3_each_person_sees_only_the_clients_they_should() {
    let Some(world) = World::create().await else {
        return;
    };
    // The partner owns three workspaces created for clients.
    let partner = Uuid::new_v4();
    let mut tenants = Vec::new();
    for name in ["Aster Studio", "Birch Books", "Cedar Clinic"] {
        tenants.push(world.workspace(partner, name).await);
    }
    let scratch = world;
    let (world, tenants) = (&scratch, &tenants);

    let strategy = (
        proptest::collection::vec(any::<bool>(), 3), // which workspaces are attached
        proptest::collection::vec(
            (
                proptest::sample::select(firms::FIRM_ROLES),
                proptest::collection::vec(any::<bool>(), 3), // assigned to which
            ),
            0..4,
        ),
    );
    check(100, strategy, |(attached, people)| async move {
        let reg = &world.registry;
        let firm: Uuid = firms::create_firm(reg, partner, ISSUER, "Firm")
            .await
            .map_err(|e| e.to_string())?["id"]
            .as_str()
            .unwrap()
            .parse()
            .unwrap();
        let mut clients = BTreeSet::new();
        for (tenant, attach) in tenants.iter().zip(&attached) {
            if *attach {
                firms::attach_own(reg, partner, firm, *tenant)
                    .await
                    .map_err(|e| e.to_string())?;
                clients.insert(*tenant);
            }
        }
        let mut expectations = vec![(partner, clients.clone())];
        for (firm_role, wants) in &people {
            let person = world.firm_member(firm, firm_role).await;
            let mut assigned = BTreeSet::new();
            for (tenant, want) in tenants.iter().zip(wants) {
                let result = firms::assign(reg, partner, firm, *tenant, person, "DATA_ENTRY").await;
                if !*want {
                    // Undo what the probe below would otherwise leave.
                    if result.is_ok() {
                        firms::unassign(reg, partner, firm, *tenant, person)
                            .await
                            .map_err(|e| e.to_string())?;
                    }
                    continue;
                }
                match (clients.contains(tenant), result) {
                    (true, Ok(())) => {
                        assigned.insert(*tenant);
                    }
                    // A workspace the firm is not attached to cannot be assigned.
                    (false, Err(WorkspaceError::NotFound)) => {}
                    (attached, other) => {
                        return Err(format!("assign attached={attached}: {other:?}"));
                    }
                }
            }
            let sees = if *firm_role == "STAFF" {
                assigned
            } else {
                clients.clone()
            };
            expectations.push((person, sees));
        }
        for (person, expected) in &expectations {
            let seen = client_ids(
                &firms::clients(reg, firm, *person)
                    .await
                    .map_err(|e| e.to_string())?,
            );
            if &seen != expected {
                return Err(format!("{person} sees {seen:?}, expected {expected:?}"));
            }
        }
        // Someone outside the firm learns nothing, not even that it exists.
        let outsider = world.person().await;
        if !matches!(
            firms::clients(reg, firm, outsider).await,
            Err(WorkspaceError::NotFound)
        ) {
            return Err("an outsider was answered".into());
        }
        if !matches!(
            firms::clients(reg, Uuid::new_v4(), outsider).await,
            Err(WorkspaceError::NotFound)
        ) {
            return Err("an unknown firm was answered differently".into());
        }
        // Detach, so the next case's firm starts clean.
        for tenant in &clients {
            firms::end_client(reg, partner, firm, *tenant)
                .await
                .map_err(|e| e.to_string())?;
        }
        Ok(())
    });
    scratch.finish().await;
}
