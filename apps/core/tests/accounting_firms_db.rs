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

use chrono::{Duration, NaiveDate};
use core_lib::config::{DbTarget, Settings};
use core_lib::db::DbRegistry;
use core_lib::enterprise::{api_keys, roles::Owner};
use core_lib::finance::authorization::{
    self, Principal, RequestChannel, ResolvedExecutionContext, Selection,
};
use core_lib::finance::identity::{self, OrganizationTarget, ProvisionCompanyRequest};
use core_lib::firms::summary::{self, Refresh};
use core_lib::firms::{self, refusal, LinkKind, CLIENT_ROLES};
use core_lib::render::format_money;
use core_lib::workspaces::{
    accept_invitation, members, schema_name, Preferences, WorkspaceError, OWNER_SCOPES,
};
use proptest::prelude::*;
use proptest::test_runner::{Config, TestCaseError, TestRunner};
use rust_decimal::Decimal;
use sea_orm::{
    ConnectionTrait, Database, DatabaseBackend, DatabaseConnection, Statement, TransactionTrait,
};
use serde_json::{json, Value};
use uuid::Uuid;

#[path = "support/accounting_firms_http_cases.rs"]
mod http_cases;
#[path = "support/accounting_firms_inbox_cases.rs"]
mod inbox_cases;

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

    /// The context of a person who may open the workspace, resolved the way a
    /// request resolves it.
    async fn context(&self, person: Uuid, tenant: Uuid) -> ResolvedExecutionContext {
        authorization::resolve_context(
            &self.registry,
            RequestChannel::Rest,
            Principal::User(person),
            tenant,
            &Selection::default(),
        )
        .await
        .expect("context")
    }

    /// Run SQL in the workspace's own schema with triggers and foreign keys
    /// off: the rows the summary counts are written without building the
    /// documents behind them.
    async fn seed(&self, tenant: Uuid, statements: &str) {
        let tx = self.registry.tenant_pool.begin().await.expect("begin");
        tx.execute_unprepared(&format!(
            "SET LOCAL session_replication_role = replica; \
             SET LOCAL search_path TO \"{}\", public",
            schema_name(tenant)
        ))
        .await
        .expect("scope");
        tx.execute_unprepared(statements)
            .await
            .unwrap_or_else(|e| panic!("{statements}: {e}"));
        tx.commit().await.expect("commit");
    }

    /// Rows read from the workspace's own schema.
    async fn in_workspace(&self, tenant: Uuid, query: &str) -> Vec<Value> {
        let tx = self.registry.tenant_pool.begin().await.expect("begin");
        tx.execute_unprepared(&format!(
            "SET LOCAL search_path TO \"{}\", public",
            schema_name(tenant)
        ))
        .await
        .expect("scope");
        let rows = tx
            .query_all(Statement::from_string(
                DatabaseBackend::Postgres,
                format!("SELECT to_jsonb(t)::text AS j FROM ({query}) t"),
            ))
            .await
            .unwrap_or_else(|e| panic!("{query}: {e}"));
        tx.commit().await.expect("commit");
        rows.iter()
            .map(|r| serde_json::from_str(&r.try_get::<String>("", "j").unwrap()).unwrap())
            .collect()
    }

    /// Rows read from the catalog.
    async fn in_catalog(&self, query: &str) -> Vec<Value> {
        self.registry
            .catalog
            .query_all(Statement::from_string(
                DatabaseBackend::Postgres,
                format!("SELECT to_jsonb(t)::text AS j FROM ({query}) t"),
            ))
            .await
            .unwrap_or_else(|e| panic!("{query}: {e}"))
            .iter()
            .map(|r| serde_json::from_str(&r.try_get::<String>("", "j").unwrap()).unwrap())
            .collect()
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

/// Whether a call was refused with this code (`firms::refusal`).
fn refused_as<T>(result: &Result<T, WorkspaceError>, code: &str) -> bool {
    matches!(result, Err(WorkspaceError::Refused { code: given, .. }) if *given == code)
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
    // The link is spent: it is dead to the next person, like one never made.
    assert!(refused_as(
        &firms::join_firm(reg, stranger, ISSUER, &member_link.token).await,
        refusal::LINK_NOT_USABLE
    ));
    assert!(refused_as(
        &firms::join_firm(reg, stranger, ISSUER, "lmf_never_made").await,
        refusal::LINK_NOT_USABLE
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
    // The open links are listed for a partner, without their tokens; staff
    // may not see them and a stranger learns nothing.
    let spare = firms::create_link(
        reg,
        firm,
        partner,
        LinkKind::Member {
            firm_role: "MANAGER",
        },
        None,
        Some(1),
    )
    .await
    .expect("spare member link");
    let open = firms::links(reg, firm, partner).await.expect("links");
    assert_eq!(
        open.iter().map(|l| l["id"].clone()).collect::<Vec<_>>(),
        vec![spare.link["id"].clone(), client_link.link["id"].clone()],
        "newest first; the spent member link is gone"
    );
    assert_eq!(open[0], spare.link);
    for token in [&spare.token, &client_link.token, &member_link.token] {
        assert!(!serde_json::to_string(&open)
            .unwrap()
            .contains(token.as_str()));
    }
    assert!(matches!(
        firms::links(reg, firm, staff).await,
        Err(WorkspaceError::Forbidden)
    ));
    assert!(matches!(
        firms::links(reg, firm, stranger).await,
        Err(WorkspaceError::NotFound)
    ));
    // A link of the other kind is told apart from a dead one, and stays open.
    assert!(refused_as(
        &firms::join_firm(reg, stranger, ISSUER, &client_link.token).await,
        refusal::LINK_WRONG_KIND
    ));
    assert!(refused_as(
        &firms::client_link_firm(reg, &spare.token).await,
        refusal::LINK_WRONG_KIND
    ));
    assert!(refused_as(
        &firms::attach_with_link(reg, owner, tenant, &spare.token, "CA_PARTNER").await,
        refusal::LINK_WRONG_KIND
    ));
    assert_eq!(firms::links(reg, firm, partner).await.unwrap().len(), 2);
    // An expired link and a withdrawn one are dead, whatever their kind.
    reg.catalog
        .execute_unprepared(&format!(
            "UPDATE global_catalog.firm_links \
                SET created_at = NOW() - INTERVAL '2 hours', expires_at = NOW() - INTERVAL '1 hour' \
              WHERE id = '{}'",
            spare.link["id"].as_str().unwrap()
        ))
        .await
        .expect("expire");
    for (route, refused) in [
        (
            "member",
            refused_as(
                &firms::join_firm(reg, stranger, ISSUER, &spare.token).await,
                refusal::LINK_NOT_USABLE,
            ),
        ),
        (
            "client",
            refused_as(
                &firms::client_link_firm(reg, &spare.token).await,
                refusal::LINK_NOT_USABLE,
            ),
        ),
    ] {
        assert!(refused, "an expired link on the {route} route");
    }
    let withdrawn = firms::create_link(reg, firm, partner, LinkKind::Client, None, None)
        .await
        .expect("link to withdraw");
    firms::revoke_link(
        reg,
        firm,
        partner,
        withdrawn.link["id"].as_str().unwrap().parse().unwrap(),
    )
    .await
    .expect("withdraw");
    assert!(refused_as(
        &firms::attach_with_link(reg, owner, tenant, &withdrawn.token, "CA_PARTNER").await,
        refusal::LINK_NOT_USABLE
    ));
    assert_eq!(firms::links(reg, firm, partner).await.unwrap().len(), 1);
    // Only the owner may attach, and never with the owner role. Someone who
    // does not own the workspace is told so, whatever the link.
    assert!(refused_as(
        &firms::attach_with_link(reg, partner, tenant, &client_link.token, "CA_PARTNER").await,
        refusal::NOT_WORKSPACE_OWNER
    ));
    assert!(refused_as(
        &firms::attach_with_link(reg, partner, tenant, &withdrawn.token, "CA_PARTNER").await,
        refusal::NOT_WORKSPACE_OWNER
    ));
    assert!(refused_as(
        &firms::attach_with_link(reg, owner, Uuid::new_v4(), &client_link.token, "CA_PARTNER")
            .await,
        refusal::NOT_WORKSPACE_OWNER
    ));
    assert!(matches!(
        firms::attach_with_link(reg, owner, tenant, &client_link.token, "COMPANY_OWNER").await,
        Err(WorkspaceError::Invalid(_))
    ));
    firms::attach_with_link(reg, owner, tenant, &client_link.token, "CA_PARTNER")
        .await
        .expect("attach");
    // The link that attached is spent.
    assert!(refused_as(
        &firms::attach_with_link(reg, owner, tenant, &client_link.token, "CA_PARTNER").await,
        refusal::LINK_NOT_USABLE
    ));
    // A partner sees the client; nobody from the firm can open it yet. The
    // count on each person's list of firms is the clients they can see.
    assert_eq!(
        client_ids(&firms::clients(reg, firm, partner).await.unwrap()),
        BTreeSet::from([tenant])
    );
    assert!(firms::clients(reg, firm, staff).await.unwrap().is_empty());
    assert_eq!(
        firms::firms_for(reg, partner).await.unwrap()[0]["clients"],
        1
    );
    assert_eq!(firms::firms_for(reg, staff).await.unwrap()[0]["clients"], 0);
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
    assert_eq!(firms::firms_for(reg, staff).await.unwrap()[0]["clients"], 1);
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

/// Open an invitation the way its owner would send it: the person is in.
async fn invited(world: &World, by: Uuid, tenant: Uuid, who: Uuid, role: &str) {
    let link = invitation(world, by, tenant, role).await;
    accept_invitation(&world.registry, who, ISSUER, &link)
        .await
        .expect("accept");
}

async fn invitation(world: &World, by: Uuid, tenant: Uuid, role: &str) -> String {
    let scopes: Vec<String> = OWNER_SCOPES.iter().map(|s| s.to_string()).collect();
    members::create_link(&world.registry, tenant, by, &scopes, role, None, None, None)
        .await
        .expect("invite")
        .token
}

/// Requirement 2.3: when the client accepts ownership of a workspace a partner
/// created, the firm's people hold it through the firm only, so ending the firm
/// ends them all; only somebody the client let in directly remains, and is named.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn ownership_passes_to_the_client_and_the_firm_can_be_let_go() {
    let Some(world) = World::create().await else {
        return;
    };
    let reg = &world.registry;
    let (partner, client) = (Uuid::new_v4(), world.person().await);
    let tenant = world.workspace(partner, "Aster Studio").await;
    let firm = own_firm(&world, partner, tenant).await;
    let colleague = world.firm_member(firm, "MANAGER").await;
    invited(&world, partner, tenant, colleague, "DATA_ENTRY").await;
    let gone = world.firm_member(firm, "STAFF").await;
    invited(&world, partner, tenant, gone, "EXTERNAL_AUDITOR").await;
    firms::remove_member(reg, firm, partner, gone)
        .await
        .expect("remove");
    let spare = invitation(&world, partner, tenant, "COMPANY_OWNER").await;
    // A second owner from the firm changes nothing: it is not the client.
    let co_partner = world.firm_member(firm, "PARTNER").await;
    invited(&world, partner, tenant, co_partner, "COMPANY_OWNER").await;
    let owner = || "COMPANY_OWNER".to_string();
    assert!(world
        .access(tenant)
        .await
        .contains(&(partner, owner(), None)));
    let capabilities: Vec<String> = vec!["party:read".into()];
    let entity: Uuid = world
        .in_catalog(&format!(
            "SELECT entity_id FROM global_catalog.legal_entity_directory \
             WHERE tenant_id = '{tenant}'"
        ))
        .await[0]["entity_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    api_keys::create(
        reg,
        tenant,
        entity,
        &Owner {
            id: partner,
            capabilities: &capabilities,
        },
        "Shop",
        &capabilities,
        None,
    )
    .await
    .expect("key");
    let live_keys = format!(
        "SELECT id FROM global_catalog.api_keys \
         WHERE tenant_id = '{tenant}' AND revoked_at IS NULL"
    );
    assert_eq!(world.in_catalog(&live_keys).await.len(), 1);

    invited(&world, partner, tenant, client, "COMPANY_OWNER").await;
    let manager = || "FINANCE_MANAGER".to_string();
    assert_eq!(
        world.access(tenant).await,
        BTreeSet::from([
            (client, owner(), None),
            (partner, manager(), Some(firm)),
            (co_partner, manager(), Some(firm)),
            (colleague, "DATA_ENTRY".to_string(), Some(firm)),
        ])
    );
    let context = world.context(partner, tenant).await;
    assert!(!context.is_owner() && !context.has_capability("entity:manage"));
    // An owner invitation the firm still held is no use to anybody.
    let stranger = world.person().await;
    assert!(matches!(
        accept_invitation(reg, stranger, ISSUER, &spare).await,
        Err(WorkspaceError::Forbidden)
    ));

    // The client lets one of the firm's people in directly, and sees that.
    let helper = world.firm_member(firm, "STAFF").await;
    invited(&world, client, tenant, helper, "DATA_ENTRY").await;
    let attached = firms::firms_of_workspace(reg, client, tenant)
        .await
        .expect("firms");
    let direct = attached[0]["direct"].as_array().expect("direct");
    assert_eq!(direct.len(), 1, "{attached:?}");
    assert_eq!(direct[0]["user_id"], json!(helper));

    let ended = firms::end_client(reg, client, firm, tenant)
        .await
        .expect("end");
    assert_eq!(ended, 3);
    assert_eq!(
        world.access(tenant).await,
        BTreeSet::from([
            (client, owner(), None),
            (helper, "DATA_ENTRY".to_string(), None)
        ])
    );
    assert!(world.in_catalog(&live_keys).await.is_empty());
    world.finish().await;
}

/// The same when the client is made an owner before the firm is attached; and a
/// workspace its owner attached a firm to is never handed anywhere.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn ownership_passes_whichever_comes_first_and_only_from_the_firm() {
    let Some(world) = World::create().await else {
        return;
    };
    let reg = &world.registry;
    let (partner, client) = (Uuid::new_v4(), world.person().await);
    let tenant = world.workspace(partner, "Aster Studio").await;
    invited(&world, partner, tenant, client, "COMPANY_OWNER").await;
    let firm = own_firm(&world, partner, tenant).await;
    assert_eq!(
        world.access(tenant).await,
        BTreeSet::from([
            (client, "COMPANY_OWNER".to_string(), None),
            (partner, "FINANCE_MANAGER".to_string(), Some(firm)),
        ])
    );

    // The owner of this one is in the firm, and attached it with a link.
    let owner = Uuid::new_v4();
    let own = world.workspace(owner, "Birch Books").await;
    let link = firms::create_link(
        reg,
        firm,
        partner,
        LinkKind::Member { firm_role: "STAFF" },
        None,
        None,
    )
    .await
    .expect("member link");
    firms::join_firm(reg, owner, ISSUER, &link.token)
        .await
        .expect("join");
    let link = firms::create_link(reg, firm, partner, LinkKind::Client, None, None)
        .await
        .expect("client link");
    firms::attach_with_link(reg, owner, own, &link.token, "DATA_ENTRY")
        .await
        .expect("attach");
    invited(&world, owner, own, client, "COMPANY_OWNER").await;
    let all = |who: Uuid| (who, "COMPANY_OWNER".to_string(), None);
    assert_eq!(
        world.access(own).await,
        BTreeSet::from([all(owner), all(client)])
    );
    world.finish().await;
}

/// Putting a person on a client waits for a removal from the firm under way at
/// the same moment, and is then refused: nobody is left on a client by a race.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_person_leaving_the_firm_is_not_put_on_a_client() {
    let Some(world) = World::create().await else {
        return;
    };
    let reg = &world.registry;
    let partner = Uuid::new_v4();
    let tenant = world.workspace(partner, "Aster Studio").await;
    let firm = own_firm(&world, partner, tenant).await;
    let staff = world.firm_member(firm, "STAFF").await;

    let leaving = reg.catalog.begin().await.expect("begin");
    leaving
        .execute_unprepared(&format!(
            "UPDATE global_catalog.firm_members SET status = 'ENDED' \
             WHERE firm_id = '{firm}' AND user_id = '{staff}'"
        ))
        .await
        .expect("leaving");
    let put = firms::assign(reg, partner, firm, tenant, staff, "DATA_ENTRY");
    let left = async {
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        leaving.commit().await.expect("left");
    };
    let (put, ()) = tokio::join!(put, left);
    assert!(put.is_err(), "they had left the firm");
    let access = world.access(tenant).await;
    assert!(!access.iter().any(|(who, _, _)| *who == staff));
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

// ---------------------------------------------------------------------------
// the client summary (task 6)
// ---------------------------------------------------------------------------

/// A firm of `partner`'s attached to a workspace `partner` owns: the firm.
async fn own_firm(world: &World, partner: Uuid, tenant: Uuid) -> Uuid {
    let firm: Uuid = firms::create_firm(&world.registry, partner, ISSUER, "Birch & Co")
        .await
        .expect("firm")["id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    firms::attach_own(&world.registry, partner, firm, tenant)
        .await
        .expect("attach");
    firm
}

/// The summary the firm's client list gives for a workspace.
async fn listed_summary(world: &World, firm: Uuid, viewer: Uuid, tenant: Uuid) -> Value {
    firms::clients(&world.registry, firm, viewer)
        .await
        .expect("clients")
        .into_iter()
        .find(|c| c["tenant_id"] == tenant.to_string())
        .map(|c| c["summary"].clone())
        .unwrap_or(Value::Null)
}

fn money(ten_thousandths: i64) -> String {
    format_money(&Decimal::new(ten_thousandths, 4))
}

/// An open item as a test writes it. Amounts are in ten-thousandths.
#[derive(Debug, Clone)]
struct Item {
    payable: bool,
    currency: &'static str,
    original: i64,
    /// How much of it is allocated, in hundredths of the original.
    allocated: i64,
    /// Days from today to the due date; negative is past due.
    due_in: i64,
    lifecycle: &'static str,
}

impl Item {
    fn allocated_amount(&self) -> i64 {
        if self.lifecycle == "SETTLED" {
            self.original
        } else {
            self.original / 100 * self.allocated
        }
    }
    fn open(&self) -> i64 {
        self.original - self.allocated_amount()
    }
    /// The rule the summary must follow: still open, something left to pay,
    /// due before today.
    fn overdue(&self) -> bool {
        self.lifecycle == "OPEN" && self.open() > 0 && self.due_in < 0
    }
    fn insert(&self, entity: Uuid, book: Uuid, today: NaiveDate, n: usize) -> String {
        let table = if self.payable {
            "ap_open_items"
        } else {
            "ar_open_items"
        };
        format!(
            "INSERT INTO {table} (open_item_id, entity_id, origin_header_id, party_id, book_id, \
             document_number, currency, original_amount, posted_date, due_date, \
             control_account_id, control_account_number, issue_journal_id, snapshot_digest, \
             lifecycle, allocated_total, open_amount, created_command_id) \
             VALUES (uuid_generate_v4(), '{entity}', uuid_generate_v4(), uuid_generate_v4(), \
             '{book}', 'DOC-{n}', '{}', {}, DATE '{today}', DATE '{}', uuid_generate_v4(), \
             '1200', uuid_generate_v4(), 'digest', '{}', {}, {}, uuid_generate_v4());",
            self.currency,
            money(self.original),
            today + Duration::days(self.due_in),
            self.lifecycle,
            money(self.allocated_amount()),
            money(self.open()),
        )
    }
}

fn item() -> impl Strategy<Value = Item> {
    (
        any::<bool>(),
        proptest::sample::select(&["INR", "USD", "EUR"][..]),
        1i64..=9_000_000_000_000,
        0i64..=100,
        -40i64..=40,
        proptest::sample::select(&["OPEN", "OPEN", "OPEN", "SETTLED", "WRITTEN_OFF"][..]),
    )
        .prop_map(
            |(payable, currency, original, allocated, due_in, lifecycle)| Item {
                payable,
                currency,
                original,
                allocated,
                due_in,
                lifecycle,
            },
        )
}

/// What waits in a workspace, as a test writes it.
#[derive(Debug, Clone)]
struct Waiting {
    /// (state, already expired, has its own work item)
    approvals: Vec<(&'static str, bool, bool)>,
    /// (status, snoozed: 0 never, 1 until tomorrow, 2 until yesterday)
    work_items: Vec<(&'static str, u8)>,
    suggestions: Vec<&'static str>,
    bank_lines: Vec<&'static str>,
}

impl Waiting {
    fn needs_you(&self) -> usize {
        self.approvals
            .iter()
            .filter(|(state, expired, _)| *state == "REQUESTED" && !expired)
            .count()
            + self
                .work_items
                .iter()
                .filter(|(status, snoozed)| matches!(*status, "OPEN" | "BLOCKED") && *snoozed != 1)
                .count()
            + self.suggestions.iter().filter(|s| **s == "PENDING").count()
    }
    fn bank_lines_to_review(&self) -> usize {
        self.bank_lines.iter().filter(|s| **s == "QUEUED").count()
    }
    fn insert(&self, entity: Uuid) -> String {
        let mut sql = String::new();
        for (state, expired, with_item) in &self.approvals {
            // An approval's own work item is the same thing waiting: it must
            // not be counted a second time.
            let work_item = if *with_item {
                let id = Uuid::new_v4();
                sql.push_str(&format!(
                    "INSERT INTO work_items (work_item_id, entity_id, item_type, title_key, \
                     dedupe_key, status) VALUES ('{id}', '{entity}', 'approval', 'test', '{id}', 'OPEN');"
                ));
                format!("'{id}'")
            } else {
                "NULL".to_string()
            };
            sql.push_str(&format!(
                "INSERT INTO approvals (approval_id, entity_id, operation, contract_version, \
                 bound_digest, approver_spec, expires_at, requester, state, work_item_id) \
                 VALUES (uuid_generate_v4(), '{entity}', 'test.operation', 1, \
                 md5(random()::text) || md5(random()::text), '{{\"kind\":\"any_member\"}}', \
                 NOW() {} INTERVAL '1 day', '{{\"kind\":\"USER\"}}', '{state}', {work_item});",
                if *expired { "-" } else { "+" },
            ));
        }
        for (status, snoozed) in &self.work_items {
            let id = Uuid::new_v4();
            let until = match snoozed {
                1 => "NOW() + INTERVAL '1 day'",
                2 => "NOW() - INTERVAL '1 day'",
                _ => "NULL",
            };
            sql.push_str(&format!(
                "INSERT INTO work_items (work_item_id, entity_id, item_type, title_key, \
                 dedupe_key, status, snoozed_until) \
                 VALUES ('{id}', '{entity}', 'test', 'test', '{id}', '{status}', {until});"
            ));
        }
        for status in &self.suggestions {
            sql.push_str(&format!(
                "INSERT INTO ai_suggestions (capability, suggestion_type, created_by_user_id, \
                 payload, status) VALUES ('test', 'test', uuid_generate_v4(), '{{}}', '{status}');"
            ));
        }
        for status in &self.bank_lines {
            sql.push_str(&format!(
                "INSERT INTO bank_statement_lines (bank_line_id, import_id, staged_row_id, \
                 entity_id, bank_account_id, source_row_key, line_fingerprint, booking_date, \
                 amount, currency, direction, raw, recon_status, commit_command_id) \
                 VALUES (uuid_generate_v4(), uuid_generate_v4(), uuid_generate_v4(), '{entity}', \
                 uuid_generate_v4(), md5(random()::text) || md5(random()::text), repeat('a', 64), \
                 CURRENT_DATE, 10, 'INR', 'DEBIT', '{{}}', '{status}', uuid_generate_v4());"
            ));
        }
        sql
    }
}

fn waiting() -> impl Strategy<Value = Waiting> {
    (
        proptest::collection::vec(
            (
                proptest::sample::select(&["REQUESTED", "REQUESTED", "APPROVED", "REJECTED"][..]),
                any::<bool>(),
                any::<bool>(),
            ),
            0..4,
        ),
        proptest::collection::vec(
            (
                proptest::sample::select(
                    &["OPEN", "BLOCKED", "IN_PROGRESS", "RESOLVED", "DISMISSED"][..],
                ),
                0u8..3,
            ),
            0..4,
        ),
        proptest::collection::vec(
            proptest::sample::select(&["PENDING", "ACCEPTED", "REJECTED"][..]),
            0..3,
        ),
        proptest::collection::vec(
            proptest::sample::select(&["QUEUED", "QUEUED", "MATCHED", "EXCLUDED", "IGNORED"][..]),
            0..5,
        ),
    )
        .prop_map(|(approvals, work_items, suggestions, bank_lines)| Waiting {
            approvals,
            work_items,
            suggestions,
            bank_lines,
        })
}

const CLEAR: &str = "DELETE FROM ar_open_items; DELETE FROM ap_open_items; \
     DELETE FROM approvals; DELETE FROM work_items; DELETE FROM ai_suggestions; \
     DELETE FROM bank_statement_lines; DELETE FROM fiscal_periods;";

/// Replace the primary book's periods with consecutive 30-day ones starting
/// 2025-04-01, closed as given.
fn periods_sql(book: Uuid, closed: &[bool]) -> String {
    let first = NaiveDate::from_ymd_opt(2025, 4, 1).unwrap();
    closed
        .iter()
        .enumerate()
        .map(|(i, closed)| {
            format!(
                "INSERT INTO fiscal_periods (fiscal_year_id, book_id, seq, name, start_date, \
                 end_date, state) VALUES (uuid_generate_v4(), '{book}', {i}, 'P{i}', \
                 DATE '{}', DATE '{}', '{}');",
                first + Duration::days(30 * i as i64),
                first + Duration::days(30 * (i as i64 + 1)),
                if *closed { "CLOSED" } else { "OPEN" },
            )
        })
        .collect()
}

fn expected_close_state(closed: &[bool]) -> String {
    let leading = closed.iter().take_while(|c| **c).count();
    if leading == 0 {
        return "OPEN".to_string();
    }
    let first = NaiveDate::from_ymd_opt(2025, 4, 1).unwrap();
    format!(
        "CLOSED_TO:{}",
        first + Duration::days(30 * leading as i64 - 1)
    )
}

/// The summary by example: nothing is read until a firm is attached, the
/// worker's lane leaves a young summary alone, a workspace with overdue items
/// in two currencies reports each exactly, and ending the attachment removes
/// the summary.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_client_summary_follows_the_attachment() {
    let Some(world) = World::create().await else {
        return;
    };
    let reg = &world.registry;
    let partner = Uuid::new_v4();
    let tenant = world.workspace(partner, "Aster Studio").await;
    let ctx = world.context(partner, tenant).await;
    let entity = ctx.entity_id();
    let book: Uuid = world
        .in_workspace(
            tenant,
            "SELECT primary_book_id::text AS id FROM legal_entity_profile",
        )
        .await[0]["id"]
        .as_str()
        .expect("primary book")
        .parse()
        .unwrap();
    let today: NaiveDate = world
        .in_workspace(tenant, "SELECT (NOW() AT TIME ZONE 'UTC')::date::text AS d")
        .await[0]["d"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();

    // No firm is attached: the workspace is not read and has no summary.
    assert_eq!(
        summary::refresh(reg, &ctx).await.unwrap(),
        Refresh::NotAttached
    );
    assert!(world
        .in_catalog("SELECT tenant_id FROM global_catalog.firm_client_summary")
        .await
        .is_empty());

    let firm = own_firm(&world, partner, tenant).await;
    assert_eq!(
        listed_summary(&world, firm, partner, tenant).await,
        Value::Null,
        "no summary until the worker has read the workspace"
    );

    let items = [
        // Two overdue invoices in the functional currency, one part paid.
        (false, "INR", 10_000_000, 0, -3, "OPEN"),
        (false, "INR", 5_005_000, 50, -1, "OPEN"),
        // Due today is not overdue; neither is a settled one.
        (false, "INR", 700_000, 0, 0, "OPEN"),
        (false, "INR", 800_000, 0, -9, "SETTLED"),
        // An overdue invoice and an overdue bill in another currency.
        (false, "USD", 999_900, 0, -2, "OPEN"),
        (true, "USD", 100_001, 0, -2, "OPEN"),
    ]
    .map(
        |(payable, currency, original, allocated, due_in, lifecycle)| Item {
            payable,
            currency,
            original,
            allocated,
            due_in,
            lifecycle,
        },
    );
    let mut sql = CLEAR.to_string();
    for (n, item) in items.iter().enumerate() {
        sql.push_str(&item.insert(entity, book, today, n));
    }
    sql.push_str(&periods_sql(book, &[true, true, false, true]));
    sql.push_str(
        &Waiting {
            approvals: vec![("REQUESTED", false, true), ("REQUESTED", true, false)],
            work_items: vec![("OPEN", 0), ("OPEN", 1)],
            suggestions: vec!["PENDING"],
            bank_lines: vec!["QUEUED", "QUEUED", "MATCHED"],
        }
        .insert(entity),
    );
    world.seed(tenant, &sql).await;

    assert_eq!(
        summary::refresh_due(reg, &ctx).await.unwrap(),
        Refresh::Refreshed
    );
    let seen = listed_summary(&world, firm, partner, tenant).await;
    let refreshed_at = seen["refreshed_at"].clone();
    assert!(refreshed_at
        .as_str()
        .is_some_and(|at| at.ends_with("+00:00")));
    let mut shown = seen.clone();
    shown.as_object_mut().unwrap().remove("refreshed_at");
    assert_eq!(
        shown,
        json!({
            // One live approval (with its work item), one open work item, one
            // suggestion; the expired approval and the snoozed item do not wait.
            "needs_you": 3,
            "bank_lines_to_review": 2,
            "receivables_overdue_count": 3,
            "receivables_overdue_total": "1250.2500",
            "payables_overdue_count": 1,
            "payables_overdue_total": "0.0000",
            "currency": "INR",
            "by_currency": [
                { "currency": "INR", "receivables_overdue_count": 2,
                  "receivables_overdue_total": "1250.2500",
                  "payables_overdue_count": 0, "payables_overdue_total": "0.0000" },
                { "currency": "USD", "receivables_overdue_count": 1,
                  "receivables_overdue_total": "99.9900",
                  "payables_overdue_count": 1, "payables_overdue_total": "10.0001" },
            ],
            "close_state": "CLOSED_TO:2025-05-30",
            "next_filing_date": null,
            "last_activity_at": null,
        })
    );

    // The lane leaves a young summary alone; a forced refresh rewrites it.
    world.seed(tenant, "DELETE FROM bank_statement_lines").await;
    assert_eq!(
        summary::refresh_due(reg, &ctx).await.unwrap(),
        Refresh::Fresh
    );
    assert_eq!(
        listed_summary(&world, firm, partner, tenant).await["bank_lines_to_review"],
        2
    );
    assert_eq!(
        summary::refresh(reg, &ctx).await.unwrap(),
        Refresh::Refreshed
    );
    assert_eq!(
        listed_summary(&world, firm, partner, tenant).await["bank_lines_to_review"],
        0
    );

    // Ending the attachment removes the summary and its currency rows, and a
    // later pass writes nothing back.
    firms::end_client(reg, partner, firm, tenant)
        .await
        .expect("end");
    for table in ["firm_client_summary", "firm_client_summary_currencies"] {
        assert!(
            world
                .in_catalog(&format!("SELECT tenant_id FROM global_catalog.{table}"))
                .await
                .is_empty(),
            "{table}"
        );
    }
    assert_eq!(
        summary::refresh(reg, &ctx).await.unwrap(),
        Refresh::NotAttached
    );
    // A summary read just before the attachment ended is not written after it.
    let stale = summary::read(reg, &ctx).await.expect("read");
    assert!(!summary::store(reg, tenant, &stale).await.expect("store"));
    assert!(world
        .in_catalog("SELECT tenant_id FROM global_catalog.firm_client_summary")
        .await
        .is_empty());
    world.finish().await;
}

/// Property 5 (summary is exact): for any open items in any currencies, things
/// waiting, bank lines and period states in a workspace, the stored summary's
/// counts equal the rows that qualify, each currency's total is the exact sum
/// of what is still open on its overdue items, the single-currency totals are
/// the functional currency's own, and the summary carries no other field.
///
/// Validates: Requirements 4.2, 4.3, 4.4.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn p5_the_summary_counts_and_totals_are_exact() {
    let Some(world) = World::create().await else {
        return;
    };
    let partner = Uuid::new_v4();
    let tenant = world.workspace(partner, "Aster Studio").await;
    let firm = own_firm(&world, partner, tenant).await;
    let ctx = world.context(partner, tenant).await;
    let entity = ctx.entity_id();
    let book: Uuid = world
        .in_workspace(
            tenant,
            "SELECT primary_book_id::text AS id FROM legal_entity_profile",
        )
        .await[0]["id"]
        .as_str()
        .expect("primary book")
        .parse()
        .unwrap();
    let scratch = world;
    let (world, ctx) = (&scratch, &ctx);

    let strategy = (
        proptest::collection::vec(item(), 0..12),
        waiting(),
        proptest::collection::vec(any::<bool>(), 0..6),
    );
    check(100, strategy, |(items, waiting, closed)| async move {
        let today: NaiveDate = world
            .in_workspace(tenant, "SELECT (NOW() AT TIME ZONE 'UTC')::date::text AS d")
            .await[0]["d"]
            .as_str()
            .unwrap()
            .parse()
            .unwrap();
        let mut sql = CLEAR.to_string();
        for (n, item) in items.iter().enumerate() {
            sql.push_str(&item.insert(entity, book, today, n));
        }
        sql.push_str(&periods_sql(book, &closed));
        sql.push_str(&waiting.insert(entity));
        world.seed(tenant, &sql).await;

        let done = summary::refresh(&world.registry, ctx)
            .await
            .map_err(|e| e.to_string())?;
        if done != Refresh::Refreshed {
            return Err(format!("refresh: {done:?}"));
        }
        let mut seen = listed_summary(world, firm, partner, tenant).await;

        // The model: exact integer sums per currency, functional first.
        let mut currencies: Vec<&str> = items
            .iter()
            .filter(|i| i.overdue())
            .map(|i| i.currency)
            .collect();
        currencies.sort_by_key(|c| (*c != "INR", *c));
        currencies.dedup();
        let side = |currency: &str, payable: bool| -> (usize, i64) {
            let overdue: Vec<&Item> = items
                .iter()
                .filter(|i| i.overdue() && i.currency == currency && i.payable == payable)
                .collect();
            (overdue.len(), overdue.iter().map(|i| i.open()).sum())
        };
        let by_currency: Vec<Value> = currencies
            .iter()
            .map(|currency| {
                let (receivables, payables) = (side(currency, false), side(currency, true));
                json!({
                    "currency": currency,
                    "receivables_overdue_count": receivables.0,
                    "receivables_overdue_total": money(receivables.1),
                    "payables_overdue_count": payables.0,
                    "payables_overdue_total": money(payables.1),
                })
            })
            .collect();
        let overdue = |payable: bool| {
            items
                .iter()
                .filter(|i| i.overdue() && i.payable == payable)
                .count()
        };
        let expected = json!({
            "needs_you": waiting.needs_you(),
            "bank_lines_to_review": waiting.bank_lines_to_review(),
            "receivables_overdue_count": overdue(false),
            "receivables_overdue_total": money(side("INR", false).1),
            "payables_overdue_count": overdue(true),
            "payables_overdue_total": money(side("INR", true).1),
            "currency": "INR",
            "by_currency": by_currency,
            "close_state": expected_close_state(&closed),
            "next_filing_date": null,
            "last_activity_at": null,
        });
        // `refreshed_at` is the one field the model cannot predict; with it
        // removed the summary must be the model and nothing more.
        if seen
            .as_object_mut()
            .and_then(|o| o.remove("refreshed_at"))
            .is_none()
        {
            return Err("no refreshed_at".into());
        }
        if seen != expected {
            return Err(format!("summary {seen}, expected {expected}"));
        }
        Ok(())
    });
    scratch.finish().await;
}
