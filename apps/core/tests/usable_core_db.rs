//! Database-backed regression tests for the usable-core backend (roadmap
//! Phase 1): copy-link invites and member management, the bank-detail vault,
//! the reopen request, fiscal-year opening, the default policy set, and every
//! new list/search read.
//!
//! These run against ANY reachable Postgres (no Docker needed). Each test
//! creates its own database, applies the real migrations, and drops it:
//!
//! ```text
//! LEDGERMIND_TEST_PG_HOST=localhost LEDGERMIND_TEST_PG_USER=postgres \
//! LEDGERMIND_TEST_PG_PASSWORD=postgres CARGO_INCREMENTAL=0 \
//! cargo test --test usable_core_db
//! ```
//!
//! `LEDGERMIND_TEST_PG_HOST` may also be a percent-encoded unix-socket
//! directory. The role needs CREATE DATABASE and CREATE EXTENSION. With the host
//! unset every test prints a notice and passes, so a plain `cargo test` stays
//! green on machines without a database.

use core_lib::auth::TenantContext;
use core_lib::config::{DbTarget, Settings};
use core_lib::db::{provision_startup_pool_tenant, DbRegistry};
use core_lib::finance::close::service as close_service;
use core_lib::finance::commands::uow::Execution;
use core_lib::finance::vault::{self, BankDetailsInput};
use core_lib::finance::workflow::policy;
use core_lib::finance::workflow::types::{ApprovalStepDecision, PolicyEffect, PolicyInput};
use core_lib::finance::{authorization, context, identity, workflow};
use core_lib::workspaces::{accept_invitation, members, WorkspaceError, OWNER_SCOPES};
use sea_orm::{
    ConnectionTrait, Database, DatabaseBackend, DatabaseConnection, Statement, TransactionTrait,
    Value,
};
use sea_orm_migration::MigratorTrait;
use uuid::Uuid;

// ---------------------------------------------------------------------------
// harness
// ---------------------------------------------------------------------------

struct TestDb {
    admin: DatabaseConnection,
    name: String,
    registry: DbRegistry,
}

impl TestDb {
    async fn create() -> Option<TestDb> {
        let Ok(host) = std::env::var("LEDGERMIND_TEST_PG_HOST") else {
            eprintln!("usable_core_db: LEDGERMIND_TEST_PG_HOST not set, skipping");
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
            .expect("connect to the admin database");
        let name = format!("lm_uc_{}", &Uuid::new_v4().simple().to_string()[..12]);
        admin
            .execute_unprepared(&format!("CREATE DATABASE \"{name}\""))
            .await
            .expect("create the scratch database");
        let settings = Settings {
            global_catalog: target(&name),
            tenant_pool: target(&name),
        };
        let registry = DbRegistry::from_settings(&settings)
            .await
            .expect("registry");
        registry
            .catalog
            .execute_unprepared(
                "CREATE EXTENSION IF NOT EXISTS \"uuid-ossp\" WITH SCHEMA public; \
                 CREATE SCHEMA IF NOT EXISTS global_catalog;",
            )
            .await
            .expect("extension and schema");
        global_catalog_migration::Migrator::up(&registry.catalog, None)
            .await
            .expect("global catalog migrates");
        registry
            .catalog
            .execute_unprepared(authorization::ddl::CATALOG_DDL)
            .await
            .expect("catalog authorization ddl");
        Some(TestDb {
            admin,
            name,
            registry,
        })
    }

    async fn finish(self) {
        let TestDb {
            admin,
            name,
            registry,
        } = self;
        drop(registry);
        let _ = admin
            .execute_unprepared(&format!("DROP DATABASE IF EXISTS \"{name}\" WITH (FORCE)"))
            .await;
    }
}

async fn count(conn: &impl ConnectionTrait, query: &str) -> i64 {
    conn.query_one(Statement::from_string(
        DatabaseBackend::Postgres,
        query.to_string(),
    ))
    .await
    .expect("count query")
    .expect("count row")
    .try_get("", "n")
    .expect("n")
}

fn all_scopes() -> Vec<String> {
    OWNER_SCOPES.iter().map(|s| s.to_string()).collect()
}

fn committed(execution: Execution, what: &str) -> serde_json::Value {
    match execution {
        Execution::Committed { receipt, .. } => {
            assert_eq!(receipt.state.as_str(), "SUCCEEDED", "{what}: {receipt:?}");
            receipt.result.clone().expect("result")
        }
        Execution::Replay { .. } => panic!("{what}: unexpected replay"),
    }
}

fn succeeded(result: &Result<Execution, impl std::fmt::Debug>) -> bool {
    matches!(result, Ok(Execution::Committed { receipt, .. }) if receipt.state.as_str() == "SUCCEEDED")
}

/// A provisioned pool tenant with an owner, entity, primary book and one OPEN
/// June 2026 period, plus a resolved owner context.
struct Tenant {
    schema: String,
    entity_id: Uuid,
    book_id: Uuid,
    period_id: Uuid,
    ctx: authorization::ResolvedExecutionContext,
}

async fn setup_tenant(db: &TestDb) -> Tenant {
    let reg = &db.registry;
    let tenant_id = Uuid::new_v4();
    let schema = format!("tenant_{}", &tenant_id.simple().to_string()[..10]);
    reg.catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.tenants (id,name,tier,db_connection_string,target_schema_name) \
             VALUES ('{tenant_id}','Flow','STARTUP_POOL',NULL,'{schema}')"
        ))
        .await
        .unwrap();
    let provisioned = provision_startup_pool_tenant(reg, tenant_id, &schema)
        .await
        .expect("provision");
    assert!(provisioned.success, "{provisioned:?}");
    reg.tenant_pool
        .execute_unprepared(&format!(
            "INSERT INTO {schema}.workspace_preferences \
             (base_currency,country,fiscal_year_start_month,business_type) VALUES ('INR','IN',4,'service')"
        ))
        .await
        .unwrap();
    let owner = Uuid::new_v4();
    reg.catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.users (id,email,password_hash,first_name,last_name) \
             VALUES ('{owner}','{owner}@flow.test','!external-auth','','')"
        ))
        .await
        .unwrap();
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
            "INSERT INTO global_catalog.tenant_assignments (user_id,tenant_id,assigned_role,granted_scopes) \
             VALUES ('{owner}','{tenant_id}','COMPANY_OWNER',{scopes})"
        ))
        .await
        .unwrap();
    let mapped = identity::map_existing_tenant(reg, tenant_id)
        .await
        .expect("map tenant");

    let conn = reg.dedicated_tenant_pool_connection().await.expect("conn");
    let tx = conn.begin().await.unwrap();
    tx.execute_unprepared(&format!("SET LOCAL search_path TO \"{schema}\", public"))
        .await
        .unwrap();
    let book = context::provision_primary_book(&tx, mapped.entity_id, "GL", "General ledger")
        .await
        .expect("book");
    let year = context::create_fiscal_year(
        &tx,
        &context::NewFiscalYear {
            book_id: book.id,
            code: "FY26".into(),
            start_date: context::AccountingDate::parse("2026-01-01").unwrap(),
            end_date: context::AccountingDate::parse("2027-01-01").unwrap(),
        },
    )
    .await
    .expect("year");
    let period = context::create_fiscal_period(
        &tx,
        &context::NewFiscalPeriod {
            fiscal_year_id: year.id,
            book_id: book.id,
            seq: 1,
            name: "2026-06".into(),
            start_date: context::AccountingDate::parse("2026-06-01").unwrap(),
            end_date: context::AccountingDate::parse("2026-07-01").unwrap(),
        },
    )
    .await
    .expect("period");
    tx.commit().await.unwrap();

    let tenant_ctx = TenantContext {
        user_id: owner.to_string(),
        tenant_id: tenant_id.to_string(),
        schema_name: schema.clone(),
        scopes: OWNER_SCOPES.iter().map(|s| s.to_string()).collect(),
    };
    let ctx = authorization::resolve_rest(
        reg,
        &tenant_ctx,
        &authorization::RequestSelection {
            entity_id: Some(mapped.entity_id),
            book_id: Some(book.id),
            correlation_id: Some("usable-core".into()),
            causation_id: None,
        },
    )
    .await
    .expect("owner context");
    Tenant {
        schema,
        entity_id: mapped.entity_id,
        book_id: book.id,
        period_id: period.id,
        ctx,
    }
}

// ---------------------------------------------------------------------------
// copy-link invites and member management
// ---------------------------------------------------------------------------

#[tokio::test]
async fn copy_link_invites_and_member_management() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let reg = &db.registry;
    let (owner, b, c) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
    let (org, tenant, entity) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
    for q in [
        format!("INSERT INTO global_catalog.organizations(id,name) VALUES ('{org}','Org')"),
        format!("INSERT INTO global_catalog.tenants(id,name,target_schema_name) VALUES ('{tenant}','Acme','tenant_x')"),
        format!("INSERT INTO global_catalog.users(id,email,password_hash,first_name,last_name) VALUES ('{owner}','{owner}@external.invalid','!','','')"),
        format!("INSERT INTO global_catalog.legal_entity_directory(entity_id,organization_id,tenant_id,display_name,status) VALUES ('{entity}','{org}','{tenant}','Acme','ACTIVE')"),
        format!("INSERT INTO global_catalog.tenant_assignments(user_id,tenant_id,assigned_role,granted_scopes) VALUES ('{owner}','{tenant}','COMPANY_OWNER',ARRAY['ledger:read'])"),
        format!("INSERT INTO global_catalog.entity_memberships(entity_id,user_id,role,granted_scopes,tenant_assignment_id) SELECT '{entity}','{owner}','COMPANY_OWNER',ARRAY['ledger:read'],id FROM global_catalog.tenant_assignments WHERE user_id='{owner}'"),
    ] {
        reg.catalog.execute_unprepared(&q).await.unwrap_or_else(|e| panic!("{q}: {e}"));
    }
    let issuer = "test-issuer";

    // create: the token is shown once and only a hash is stored
    let link = members::create_link(
        reg,
        tenant,
        owner,
        &all_scopes(),
        "DATA_ENTRY",
        None,
        Some("Ravi, accountant".into()),
        None,
    )
    .await
    .expect("create");
    assert!(link.token.starts_with("lmi_") && link.token.len() > 40);
    let listed = members::list_links(reg, tenant).await.unwrap();
    assert_eq!(listed[0]["status"], "PENDING");
    assert!(!serde_json::to_string(&listed)
        .unwrap()
        .contains(&link.token));
    assert_eq!(
        count(
            &reg.catalog,
            "SELECT count(*) AS n FROM global_catalog.workspace_invite_links WHERE token_hash LIKE 'lmi%'"
        )
        .await,
        0,
        "the raw token must not be stored"
    );

    // accept: joins with the chosen role; finance v2 can resolve the membership
    let ws = accept_invitation(reg, b, issuer, &link.token)
        .await
        .expect("accept");
    assert_eq!(ws.id, tenant);
    let listed_members = members::list_members(reg, tenant, entity, owner)
        .await
        .unwrap();
    assert_eq!(listed_members.len(), 2);
    let bm = listed_members
        .iter()
        .find(|x| x["user_id"] == b.to_string())
        .unwrap();
    assert_eq!(bm["role"], "DATA_ENTRY");
    assert_eq!(bm["label"], "Ravi, accountant");
    assert_eq!(
        count(&reg.catalog, &format!("SELECT count(*) AS n FROM global_catalog.entity_memberships WHERE user_id='{b}' AND status='ACTIVE'")).await,
        1
    );

    // single use
    assert!(matches!(
        accept_invitation(reg, c, issuer, &link.token).await,
        Err(WorkspaceError::Forbidden)
    ));

    // an existing member cannot change role through another link, and it stays unspent
    let link2 = members::create_link(
        reg,
        tenant,
        owner,
        &all_scopes(),
        "FINANCE_MANAGER",
        None,
        Some("second".into()),
        None,
    )
    .await
    .unwrap();
    accept_invitation(reg, b, issuer, &link2.token)
        .await
        .expect("existing member");
    let again = members::list_members(reg, tenant, entity, owner)
        .await
        .unwrap();
    assert_eq!(
        again
            .iter()
            .find(|x| x["user_id"] == b.to_string())
            .unwrap()["role"],
        "DATA_ENTRY"
    );
    assert_eq!(
        members::list_links(reg, tenant)
            .await
            .unwrap()
            .iter()
            .find(|l| l["note"] == "second")
            .unwrap()["status"],
        "PENDING"
    );

    // a grantor cannot exceed their own scopes, grant SYSTEM_ADMIN, or invent scopes
    let limited: Vec<String> = vec![
        "ledger:read".into(),
        "ledger:write".into(),
        "workspace:read".into(),
    ];
    assert!(matches!(
        members::create_link(
            reg,
            tenant,
            owner,
            &limited,
            "FINANCE_MANAGER",
            None,
            None,
            None
        )
        .await,
        Err(WorkspaceError::Forbidden)
    ));
    assert!(matches!(
        members::create_link(
            reg,
            tenant,
            owner,
            &all_scopes(),
            "SYSTEM_ADMIN",
            None,
            None,
            None
        )
        .await,
        Err(WorkspaceError::Invalid(_))
    ));
    assert!(matches!(
        members::create_link(
            reg,
            tenant,
            owner,
            &all_scopes(),
            "DATA_ENTRY",
            Some(vec!["root:all".into()]),
            None,
            None
        )
        .await,
        Err(WorkspaceError::Invalid(_))
    ));

    // role change: version-checked, mirrored to the compat assignment, entity-scoped
    let bid: Uuid = bm["membership_id"].as_str().unwrap().parse().unwrap();
    let ver = bm["version"].as_i64().unwrap() as i32;
    assert!(matches!(
        members::change_role(
            reg,
            tenant,
            entity,
            owner,
            &all_scopes(),
            bid,
            ver + 7,
            "FINANCE_MANAGER",
            None
        )
        .await,
        Err(WorkspaceError::Conflict(_))
    ));
    members::change_role(
        reg,
        tenant,
        entity,
        owner,
        &all_scopes(),
        bid,
        ver,
        "FINANCE_MANAGER",
        None,
    )
    .await
    .expect("change role");
    assert_eq!(
        count(&reg.catalog, &format!("SELECT count(*) AS n FROM global_catalog.tenant_assignments WHERE user_id='{b}' AND assigned_role='FINANCE_MANAGER'")).await,
        1
    );
    assert!(matches!(
        members::change_role(
            reg,
            tenant,
            entity,
            owner,
            &all_scopes(),
            Uuid::new_v4(),
            1,
            "DATA_ENTRY",
            None
        )
        .await,
        Err(WorkspaceError::NotFound)
    ));

    // the last owner is protected
    let now = members::list_members(reg, tenant, entity, owner)
        .await
        .unwrap();
    let om = now
        .iter()
        .find(|x| x["user_id"] == owner.to_string())
        .unwrap();
    let oid: Uuid = om["membership_id"].as_str().unwrap().parse().unwrap();
    let over = om["version"].as_i64().unwrap() as i32;
    assert!(matches!(
        members::change_role(
            reg,
            tenant,
            entity,
            owner,
            &all_scopes(),
            oid,
            over,
            "DATA_ENTRY",
            None
        )
        .await,
        Err(WorkspaceError::Conflict(_))
    ));
    assert!(matches!(
        members::end_member(reg, tenant, entity, owner, oid, over).await,
        Err(WorkspaceError::Conflict(_))
    ));

    // removal, then revival through a new link (same membership row)
    let bver = now.iter().find(|x| x["user_id"] == b.to_string()).unwrap()["version"]
        .as_i64()
        .unwrap() as i32;
    members::end_member(reg, tenant, entity, owner, bid, bver)
        .await
        .expect("end");
    assert_eq!(
        count(
            &reg.catalog,
            &format!(
                "SELECT count(*) AS n FROM global_catalog.tenant_assignments WHERE user_id='{b}'"
            )
        )
        .await,
        0
    );
    accept_invitation(reg, b, issuer, &link2.token)
        .await
        .expect("revive");
    assert_eq!(
        count(
            &reg.catalog,
            &format!(
                "SELECT count(*) AS n FROM global_catalog.entity_memberships WHERE user_id='{b}'"
            )
        )
        .await,
        1,
        "revived in place, not duplicated"
    );

    // expiry, revocation, unknown token
    let exp = members::create_link(
        reg,
        tenant,
        owner,
        &all_scopes(),
        "EXTERNAL_AUDITOR",
        None,
        Some("expiring".into()),
        Some(1),
    )
    .await
    .unwrap();
    reg.catalog
        .execute_unprepared("UPDATE global_catalog.workspace_invite_links SET created_at = NOW() - interval '3 hours', expires_at = NOW() - interval '1 hour' WHERE note = 'expiring'")
        .await
        .unwrap();
    assert!(matches!(
        accept_invitation(reg, c, issuer, &exp.token).await,
        Err(WorkspaceError::Forbidden)
    ));
    let rev = members::create_link(
        reg,
        tenant,
        owner,
        &all_scopes(),
        "EXTERNAL_AUDITOR",
        None,
        Some("to-revoke".into()),
        None,
    )
    .await
    .unwrap();
    let rid: Uuid = members::list_links(reg, tenant)
        .await
        .unwrap()
        .iter()
        .find(|l| l["note"] == "to-revoke")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    members::revoke_link(reg, tenant, owner, rid)
        .await
        .expect("revoke");
    assert!(matches!(
        accept_invitation(reg, c, issuer, &rev.token).await,
        Err(WorkspaceError::Forbidden)
    ));
    assert!(matches!(
        members::revoke_link(reg, tenant, owner, rid).await,
        Err(WorkspaceError::NotFound)
    ));
    assert!(matches!(
        accept_invitation(reg, c, issuer, "lmi_not-a-real-token").await,
        Err(WorkspaceError::NotFound)
    ));

    // every change is audited, append-only
    assert!(
        count(
            &reg.catalog,
            "SELECT count(*) AS n FROM global_catalog.membership_audit"
        )
        .await
            >= 8
    );
    assert!(reg
        .catalog
        .execute_unprepared("UPDATE global_catalog.membership_audit SET action='MEMBER_ENDED'")
        .await
        .is_err());
    db.finish().await;
}

// ---------------------------------------------------------------------------
// vault, reopen request, fiscal year, default policy
// ---------------------------------------------------------------------------

#[tokio::test]
async fn vault_reopen_request_fiscal_year_and_default_policy() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let reg = &db.registry;
    let t = setup_tenant(&db).await;
    let (schema, ctx) = (&t.schema, &t.ctx);

    // --- vault ---
    let details = |n: &str| BankDetailsInput {
        account_number: n.into(),
        routing_code: Some("hdfc0001234".into()),
        account_holder: Some("Acme".into()),
    };
    // SAFETY: this is the only test that touches this variable.
    unsafe { std::env::remove_var("FINANCE_SECRETS_KEY") };
    let err = vault::store(reg, ctx, "v-0", details("1234567890"))
        .await
        .unwrap_err();
    assert_eq!(
        err.code(),
        "FEATURE_UNAVAILABLE",
        "fails closed without a key"
    );

    unsafe {
        std::env::set_var(
            "FINANCE_SECRETS_KEY",
            "CQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQk=",
        )
    };
    let stored = committed(
        vault::store(reg, ctx, "v-1", details("1234567890"))
            .await
            .expect("store"),
        "store",
    );
    let secret_ref = stored["secret_ref"].as_str().unwrap().to_string();
    assert!(vault::is_vault_ref(&secret_ref));
    assert_eq!(stored["account_display"], "****7890");
    assert!(!stored.to_string().contains("1234567890"));
    assert_eq!(
        count(&reg.tenant_pool, &format!("SELECT count(*) AS n FROM {schema}.bank_detail_secrets WHERE secret_ref='{secret_ref}' AND position(convert_to('1234567890','UTF8') IN ciphertext) = 0")).await,
        1
    );
    // the number appears in no command receipt / effect / audit column
    let cols = reg
        .tenant_pool
        .query_all(Statement::from_string(
            DatabaseBackend::Postgres,
            format!(
                "SELECT table_name, column_name FROM information_schema.columns \
                 WHERE table_schema='{schema}' AND table_name LIKE 'command%' \
                 AND data_type IN ('text','character varying','jsonb','json','bytea')"
            ),
        ))
        .await
        .unwrap();
    assert!(cols.len() > 5);
    for col in cols {
        let (tn, cn): (String, String) = (
            col.try_get("", "table_name").unwrap(),
            col.try_get("", "column_name").unwrap(),
        );
        let hits = count(&reg.tenant_pool, &format!("SELECT count(*) AS n FROM {schema}.{tn} WHERE {cn}::text LIKE '%1234567890%' OR {cn}::text LIKE '%HDFC0001234%'")).await;
        assert_eq!(hits, 0, "account number leaked into {tn}.{cn}");
    }
    match vault::store(reg, ctx, "v-1", details("1234567890"))
        .await
        .expect("replay")
    {
        Execution::Replay { receipt, .. } => {
            assert_eq!(receipt.result.unwrap()["secret_ref"], secret_ref.as_str())
        }
        _ => panic!("expected a replay"),
    }
    let conflict = vault::store(reg, ctx, "v-1", details("9999999999"))
        .await
        .unwrap_err();
    assert_eq!(conflict.code(), "IDEMPOTENCY_CONFLICT");
    assert!(vault::store(reg, ctx, "v-2", details("12")).await.is_err());

    // --- reopen request, decision and reopen ---
    let reason = "auditor needs a corrected receipt".to_string();
    assert!(
        close_service::period_request_reopen(reg, ctx, "rr-0", t.period_id, reason.clone(), 1)
            .await
            .is_err(),
        "an OPEN period cannot be reopened"
    );
    reg.tenant_pool
        .execute_unprepared(&format!(
            "UPDATE {schema}.fiscal_periods SET state='CLOSED', version=version+1 WHERE id='{}'",
            t.period_id
        ))
        .await
        .unwrap();
    assert!(
        close_service::period_request_reopen(reg, ctx, "rr-e", t.period_id, "  ".into(), 1)
            .await
            .is_err()
    );
    let requested = committed(
        close_service::period_request_reopen(reg, ctx, "rr-1", t.period_id, reason.clone(), 1)
            .await
            .expect("request"),
        "request",
    );
    let approval_id: Uuid = requested["approval_id"].as_str().unwrap().parse().unwrap();
    let version = requested["expected_version"].as_i64().unwrap();
    assert_eq!(requested["approval_state"], "REQUESTED");
    let dup = committed(
        close_service::period_request_reopen(reg, ctx, "rr-2", t.period_id, reason.clone(), 1)
            .await
            .expect("dedupe"),
        "dedupe",
    );
    assert_eq!(dup["approval_id"], requested["approval_id"]);
    assert_eq!(dup["deduplicated"], true);
    assert!(
        !succeeded(
            &close_service::period_reopen(
                reg,
                ctx,
                "ro-0",
                t.period_id,
                reason.clone(),
                version,
                approval_id
            )
            .await
        ),
        "reopen must wait for the decision"
    );
    let decided = committed(
        workflow::service::decide_approval(
            reg,
            ctx,
            "dec-1",
            approval_id,
            ApprovalStepDecision::Approve,
            Some("ok".into()),
        )
        .await
        .expect("decide"),
        "decide",
    );
    assert_eq!(decided["state"], "APPROVED");
    assert!(
        !succeeded(
            &close_service::period_reopen(
                reg,
                ctx,
                "ro-wrong",
                t.period_id,
                "another reason".into(),
                version,
                approval_id
            )
            .await
        ),
        "a changed reason breaks the digest binding"
    );
    let reopened = committed(
        close_service::period_reopen(
            reg,
            ctx,
            "ro-1",
            t.period_id,
            reason.clone(),
            version,
            approval_id,
        )
        .await
        .expect("reopen"),
        "reopen",
    );
    assert_eq!(reopened["state"], "OPEN");
    assert!(
        !succeeded(
            &close_service::period_reopen(
                reg,
                ctx,
                "ro-2",
                t.period_id,
                reason,
                version + 1,
                approval_id
            )
            .await
        ),
        "the approval is single use"
    );

    // --- default policy set ---
    let input = PolicyInput {
        command_type: "journal.post".into(),
        contract_version: 1,
        book_id: Some(t.book_id),
        target: None,
        payload_digest: "a".repeat(64),
        facts: serde_json::json!({}),
    };
    let sets = |q: &str| format!("SELECT count(*) AS n FROM {schema}.policy_sets WHERE {q}");
    let conn = reg.dedicated_tenant_pool_connection().await.unwrap();
    let run = |strict: bool| {
        let (conn, input, ctx, schema) = (&conn, &input, ctx, schema.clone());
        async move {
            let tx = conn.begin().await.unwrap();
            tx.execute_unprepared(&format!("SET LOCAL search_path TO \"{schema}\", public"))
                .await
                .unwrap();
            let verdict = if strict {
                policy::evaluate_and_record(&tx, ctx, "default", input, None).await
            } else {
                policy::evaluate_and_record_defaulting(&tx, ctx, "default", input, None).await
            }
            .expect("evaluate")
            .1;
            tx.commit().await.unwrap();
            verdict.outcome
        }
    };
    assert_eq!(run(true).await, PolicyEffect::Deny);
    assert_eq!(
        count(&reg.tenant_pool, &sets("name='default'")).await,
        0,
        "strict never creates"
    );
    assert_eq!(run(false).await, PolicyEffect::RequireApproval);
    assert_eq!(
        count(&reg.tenant_pool, &sets("name='default' AND status='ACTIVE' AND default_effect='REQUIRE_APPROVAL' AND revision=1")).await,
        1
    );
    run(false).await;
    assert_eq!(
        count(&reg.tenant_pool, &sets("name='default'")).await,
        1,
        "not duplicated"
    );
    reg.tenant_pool
        .execute_unprepared(&format!("UPDATE {schema}.policy_sets SET status='RETIRED', row_version = row_version + 1 WHERE name='default'"))
        .await
        .unwrap();
    assert_eq!(
        run(false).await,
        PolicyEffect::Deny,
        "a retired default is respected"
    );
    assert_eq!(
        count(&reg.tenant_pool, &sets("name='default'")).await,
        1,
        "never recreated"
    );

    // --- fiscal year ---
    let bad = close_service::fiscal_year_open(reg, ctx, "fy-0", "2027-02-01".into())
        .await
        .map(|_| ())
        .unwrap_err();
    assert!(
        format!("{bad:?}").contains("calendar_moved:2027-01-01"),
        "{bad:?}"
    );
    assert!(
        close_service::fiscal_year_open(reg, ctx, "fy-x", "nope".into())
            .await
            .is_err()
    );
    let opened = committed(
        close_service::fiscal_year_open(reg, ctx, "fy-1", "2027-01-01".into())
            .await
            .expect("open"),
        "open year",
    );
    assert_eq!(opened["code"], "FY2027");
    assert_eq!(
        count(&reg.tenant_pool, &format!("SELECT count(*) AS n FROM {schema}.fiscal_periods p JOIN {schema}.fiscal_years y ON y.id=p.fiscal_year_id WHERE y.code='FY2027' AND p.state='OPEN'")).await,
        12
    );
    assert_eq!(
        count(&reg.tenant_pool, &format!("SELECT count(*) AS n FROM {schema}.fiscal_periods WHERE name='2027-01' AND seq=2027*12+1 AND start_date='2027-01-01' AND end_date='2027-02-01'")).await,
        1
    );
    match close_service::fiscal_year_open(reg, ctx, "fy-1", "2027-01-01".into())
        .await
        .expect("replay")
    {
        Execution::Replay { receipt, .. } => {
            assert_eq!(
                receipt.result.unwrap()["fiscal_year_id"],
                opened["fiscal_year_id"]
            )
        }
        _ => panic!("expected a replay"),
    }
    let again = close_service::fiscal_year_open(reg, ctx, "fy-2", "2027-01-01".into())
        .await
        .map(|_| ())
        .unwrap_err();
    assert!(
        format!("{again:?}").contains("calendar_moved:2028-01-01"),
        "{again:?}"
    );
    committed(
        close_service::fiscal_year_open(reg, ctx, "fy-3", "2028-01-01".into())
            .await
            .expect("next year"),
        "next year",
    );
    let far = close_service::fiscal_year_open(reg, ctx, "fy-4", "2029-01-01".into())
        .await
        .map(|_| ())
        .unwrap_err();
    assert!(
        format!("{far:?}").contains("calendar_already_far_ahead"),
        "{far:?}"
    );
    db.finish().await;
}

// ---------------------------------------------------------------------------
// reads
// ---------------------------------------------------------------------------

/// True when `sql` contains `needle` NOT followed by another digit (so `$1`
/// does not match inside `$10`).
fn has_token(sql: &str, needle: &str) -> bool {
    sql.match_indices(needle).any(|(i, _)| {
        !sql[i + needle.len()..]
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_digit())
    })
}

/// Bind every parameter the way the handlers do: text by default, bigint for a
/// `LIMIT $n` or `::bigint` cast, boolean for `::boolean`.
fn bind(sql: &str, n: usize, first_entity: Option<Uuid>) -> Vec<Value> {
    (1..=n)
        .map(|i| {
            if has_token(sql, &format!("LIMIT ${i}")) {
                Value::BigInt(Some(10))
            } else if has_token(sql, &format!("${i}::bigint")) {
                Value::BigInt(None)
            } else if has_token(sql, &format!("${i}::boolean")) {
                Value::Bool(Some(true))
            } else if i == 1 && has_token(sql, "$1::uuid") {
                Value::String(first_entity.map(|e| Box::new(e.to_string())))
            } else {
                Value::String(None)
            }
        })
        .collect()
}

/// The highest `$n` placeholder in `sql`.
fn param_count(sql: &str) -> usize {
    (1..=30)
        .filter(|i| has_token(sql, &format!("${i}")))
        .max()
        .unwrap_or(0)
}

async fn run_query(
    conn: &impl ConnectionTrait,
    name: &str,
    params: Vec<Value>,
) -> Vec<serde_json::Value> {
    let (_, sql, order) = core_lib::api::v2::suite::reads::all_queries()
        .into_iter()
        .find(|(n, _, _)| n == name)
        .unwrap_or_else(|| panic!("no query named {name}"));
    let wrapped = format!("SELECT to_jsonb(t)::text AS j FROM ({sql}) t ORDER BY {order}");
    conn.query_all(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        &wrapped,
        params,
    ))
    .await
    .unwrap_or_else(|e| panic!("{name}: {e}"))
    .iter()
    .map(|r| serde_json::from_str(&r.try_get::<String>("", "j").unwrap()).unwrap())
    .collect()
}

fn s(v: &str) -> Value {
    Value::String(Some(Box::new(v.to_string())))
}
fn none() -> Value {
    Value::String(None)
}
fn lim(n: i64) -> Value {
    Value::BigInt(Some(n))
}

#[tokio::test]
async fn read_queries_are_valid_and_correct_against_the_real_schema() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let t = setup_tenant(&db).await;
    // One transaction with a local search_path: a pooled `SET` would not stick.
    let pool = db
        .registry
        .dedicated_tenant_pool_connection()
        .await
        .unwrap();
    let conn = pool.begin().await.unwrap();
    conn.execute_unprepared(&format!(
        "SET LOCAL search_path TO \"{}\", public",
        t.schema
    ))
    .await
    .unwrap();

    // Every query prepares and runs (this catches a bad column or a missing space).
    let queries = core_lib::api::v2::suite::reads::all_queries();
    assert!(queries.len() >= 13);
    for (name, sql, order) in &queries {
        let wrapped = format!("SELECT to_jsonb(t)::text AS j FROM ({sql}) t ORDER BY {order}");
        conn.query_all(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            &wrapped,
            bind(sql, param_count(sql), Some(t.entity_id)),
        ))
        .await
        .unwrap_or_else(|e| panic!("query {name} failed: {e}"));
    }

    // Seed a small, realistic dataset.
    let e = t.entity_id;
    let seed = format!(
        "INSERT INTO parties(party_id, entity_id, display_name, party_kind, external_ref, status, created_command_id, created_by_kind, created_by_id) VALUES
          ('aaaaaaaa-0000-0000-0000-000000000001','{e}','Zenith Traders','ORGANIZATION','ZT-1','ACTIVE','cccccccc-0000-0000-0000-000000000001','USER','dddddddd-0000-0000-0000-000000000001'),
          ('aaaaaaaa-0000-0000-0000-000000000002','{e}','Acme Supplies Pvt Ltd','ORGANIZATION',NULL,'ACTIVE','cccccccc-0000-0000-0000-000000000001','USER','dddddddd-0000-0000-0000-000000000001'),
          ('aaaaaaaa-0000-0000-0000-000000000003','{e}','Asha Rao','PERSON',NULL,'ACTIVE','cccccccc-0000-0000-0000-000000000001','USER','dddddddd-0000-0000-0000-000000000001'),
          ('aaaaaaaa-0000-0000-0000-000000000004','{e}','Old Client','ORGANIZATION',NULL,'INACTIVE','cccccccc-0000-0000-0000-000000000001','USER','dddddddd-0000-0000-0000-000000000001');
         INSERT INTO party_roles(party_role_id, entity_id, party_id, role, opened_command_id) VALUES
          (gen_random_uuid(),'{e}','aaaaaaaa-0000-0000-0000-000000000001','CUSTOMER','cccccccc-0000-0000-0000-000000000001'),
          (gen_random_uuid(),'{e}','aaaaaaaa-0000-0000-0000-000000000002','VENDOR','cccccccc-0000-0000-0000-000000000001'),
          (gen_random_uuid(),'{e}','aaaaaaaa-0000-0000-0000-000000000003','PAYEE','cccccccc-0000-0000-0000-000000000001'),
          (gen_random_uuid(),'{e}','aaaaaaaa-0000-0000-0000-000000000004','CUSTOMER','cccccccc-0000-0000-0000-000000000001');
         INSERT INTO party_tax_identities(tax_identity_id, entity_id, party_id, jurisdiction, identity_type, identity_value) VALUES
          (gen_random_uuid(),'{e}','aaaaaaaa-0000-0000-0000-000000000002','IN','GSTIN','29ABCDE1234F1Z5');
         INSERT INTO party_contact_channels(contact_channel_id, entity_id, party_id, channel, channel_value, is_primary) VALUES
          (gen_random_uuid(),'{e}','aaaaaaaa-0000-0000-0000-000000000002','EMAIL','accounts@acme.example',true);
         INSERT INTO party_addresses(address_id, entity_id, party_id, address_kind, line1, country_code, is_primary) VALUES
          (gen_random_uuid(),'{e}','aaaaaaaa-0000-0000-0000-000000000002','REGISTERED','1 MG Road','IN',true);
         INSERT INTO beneficiary_details(beneficiary_id, entity_id, party_id, label, currency, account_display, secret_ref, detail_hash) VALUES
          ('bbbbbbbb-0000-0000-0000-000000000001','{e}','aaaaaaaa-0000-0000-0000-000000000002','Main account','INR','****7890','bds_0123456789abcdef0123456789abcdef','hash1');
         INSERT INTO payment_terms(payment_terms_id, entity_id, code, label, due_days) VALUES (gen_random_uuid(),'{e}','NET30','Net 30',30);
         INSERT INTO commercial_headers_v2(header_id, entity_id, document_kind, status, party_id, temporary_ref, currency, created_command_id, created_by_kind, created_by_id)
          VALUES ('eeeeeeee-0000-0000-0000-000000000001','{e}','INVOICE','DRAFT','aaaaaaaa-0000-0000-0000-000000000001','DRAFT-0001','INR','cccccccc-0000-0000-0000-000000000002','USER','dddddddd-0000-0000-0000-000000000001');
         INSERT INTO commercial_lines_v2(line_id, header_id, entity_id, ordinal, description, quantity, unit_price, extended, tax_base, net_amount, tax_amount, gross_amount)
          VALUES (gen_random_uuid(),'eeeeeeee-0000-0000-0000-000000000001','{e}',1,'Consulting',1,100,100,100,100,18,118);
         INSERT INTO catalog_items(catalog_item_id, entity_id, sku, label) VALUES
          (gen_random_uuid(),'{e}','SKU-A','Widget A'), (gen_random_uuid(),'{e}','SKU-B','Widget B');
         INSERT INTO chart_of_accounts(account_number, account_name, account_type) VALUES
          ('1200','Inventory','ASSET'),('5000','Cost of goods sold','EXPENSE'),('5100','Stock adjustments','EXPENSE');"
    );
    conn.execute_unprepared(&seed).await.expect("seed");
    let ent = e.to_string();
    let names = |rows: &[serde_json::Value]| -> Vec<String> {
        rows.iter()
            .map(|r| r["display_name"].as_str().unwrap().to_string())
            .collect()
    };

    // search_parties: name, tax id, role, status, cursor, LIKE escaping
    let find =
        |pattern: Option<&str>, role: Option<&str>, after: Option<(&str, &str)>, limit: i64| {
            vec![
                s(&ent),
                s("ACTIVE"),
                role.map_or_else(none, s),
                pattern.map_or_else(none, s),
                after.map_or_else(none, |a| s(a.0)),
                after.map_or_else(none, |a| s(a.1)),
                lim(limit),
            ]
        };
    assert_eq!(
        names(
            &run_query(
                &conn,
                "search_parties",
                find(Some("%acme%"), None, None, 10)
            )
            .await
        ),
        ["Acme Supplies Pvt Ltd"]
    );
    assert_eq!(
        run_query(
            &conn,
            "search_parties",
            find(Some("%29ABC%"), None, None, 10)
        )
        .await
        .len(),
        1,
        "matches a tax id fragment"
    );
    assert_eq!(
        names(&run_query(&conn, "search_parties", find(None, Some("PAYEE"), None, 10)).await),
        ["Asha Rao"],
        "an employee is findable by role"
    );
    assert_eq!(
        names(&run_query(&conn, "search_parties", find(None, None, None, 10)).await),
        ["Acme Supplies Pvt Ltd", "Asha Rao", "Zenith Traders"],
        "inactive excluded, name order"
    );
    assert_eq!(
        names(
            &run_query(
                &conn,
                "search_parties",
                find(
                    None,
                    None,
                    Some((
                        "acme supplies pvt ltd",
                        "aaaaaaaa-0000-0000-0000-000000000002"
                    )),
                    10
                )
            )
            .await
        ),
        ["Asha Rao", "Zenith Traders"],
        "the cursor advances"
    );
    assert_eq!(
        run_query(&conn, "search_parties", find(Some("%\\%%"), None, None, 10))
            .await
            .len(),
        0,
        "a literal % does not match everything"
    );

    // get_party
    let party = run_query(
        &conn,
        "get_party",
        vec![s(&ent), s("aaaaaaaa-0000-0000-0000-000000000002")],
    )
    .await;
    assert_eq!(party.len(), 1);
    assert_eq!(party[0]["roles"], serde_json::json!(["VENDOR"]));
    assert_eq!(party[0]["addresses"].as_array().unwrap().len(), 1);
    assert_eq!(party[0]["channels"].as_array().unwrap().len(), 1);
    assert_eq!(
        party[0]["tax_identities"][0]["identity_value"],
        "29ABCDE1234F1Z5"
    );
    assert!(
        run_query(
            &conn,
            "get_party",
            vec![
                s("99999999-9999-9999-9999-999999999999"),
                s("aaaaaaaa-0000-0000-0000-000000000002")
            ]
        )
        .await
        .is_empty(),
        "another entity sees nothing"
    );

    // beneficiaries never expose the sealed reference
    let ben = run_query(
        &conn,
        "list_beneficiaries",
        vec![s(&ent), s("aaaaaaaa-0000-0000-0000-000000000002"), none()],
    )
    .await;
    assert_eq!(ben.len(), 1);
    assert_eq!(ben[0]["account_display"], "****7890");
    assert!(ben[0].get("secret_ref").is_none() && ben[0].get("detail_hash").is_none());

    // payment terms, documents (money as text), catalogue, accounts
    assert_eq!(
        run_query(&conn, "list_payment_terms", vec![s(&ent)]).await[0]["code"],
        "NET30"
    );
    let drafts = run_query(
        &conn,
        "list_headers",
        vec![
            s(&ent),
            none(),
            s("DRAFT"),
            none(),
            none(),
            none(),
            none(),
            none(),
            none(),
            lim(10),
        ],
    )
    .await;
    assert_eq!(drafts.len(), 1);
    assert_eq!(drafts[0]["lines_gross_total"], "118.0000");
    assert_eq!(drafts[0]["gross_total"], "0.0000");
    assert_eq!(
        run_query(
            &conn,
            "list_headers",
            vec![
                s(&ent),
                none(),
                none(),
                none(),
                none(),
                none(),
                s("%Zenith%"),
                none(),
                none(),
                lim(10)
            ]
        )
        .await
        .len(),
        1,
        "search by party name"
    );
    assert_eq!(
        run_query(
            &conn,
            "list_catalog_items",
            vec![
                s(&ent),
                s("ACTIVE"),
                none(),
                s("%widget b%"),
                none(),
                none(),
                lim(10)
            ]
        )
        .await[0]["sku"],
        "SKU-B"
    );
    assert_eq!(
        run_query(
            &conn,
            "search_accounts",
            vec![
                s("EXPENSE"),
                Value::Bool(Some(true)),
                none(),
                none(),
                none(),
                lim(10)
            ]
        )
        .await
        .len(),
        2
    );

    conn.rollback().await.unwrap();
    db.finish().await;
}

/// A value of the kind Copilot is told a read input takes.
fn sample_input(name: &str, kind: &str, values: &[&str], t: &Tenant) -> serde_json::Value {
    use serde_json::{json, Value};
    let id = match name {
        "book_id" => t.book_id,
        "entity_id" => t.entity_id,
        _ => Uuid::new_v4(),
    };
    match kind {
        "uuid" => json!(id.to_string()),
        "date" => json!("2026-12-08"),
        "datetime" => json!("2026-12-08T00:00:00+00:00"),
        "int" => json!(1),
        "bool" => json!(true),
        "decimal" => json!("1.0000"),
        "enum" => values.first().map_or(Value::Null, |v| json!(v)),
        "list" => json!([id.to_string()]),
        "json" => json!({}),
        _ if name.contains("currency") => json!("INR"),
        _ if name == "start" || name == "end" => json!("2026-12-08"),
        _ => json!("x"),
    }
}

/// Every read Copilot can list is callable from its published description: no
/// input is refused for a shape it was never told, and no query breaks on the
/// real schema. A refusal for the made-up id or value itself is fine.
#[tokio::test]
async fn every_copilot_read_accepts_the_inputs_it_describes() {
    use core_lib::copilot::read_registry as reads;
    use serde_json::{json, Map, Value};

    let Some(db) = TestDb::create().await else {
        return;
    };
    let t = setup_tenant(&db).await;
    const SHAPE: &[&str] = &[
        "missing_required",
        "expected_",
        "unknown_variant",
        "malformed",
        "invalid_uuid",
        "invalid_date",
        "invalid_datetime",
    ];
    let mut broken = Vec::new();
    let mut refused: std::collections::BTreeMap<String, usize> = Default::default();
    for read in reads::catalog() {
        let mut params = Map::new();
        for p in read.params.iter().filter(|p| p.required) {
            let fields = reads::fields_of(read.name, p.name);
            let value = if p.name == "rows" {
                json!([{"row": 1, "name": "x", "roles": ["CUSTOMER"]}])
            } else if fields.is_empty() {
                sample_input(p.name, p.kind, reads::values_of(read.name, p.name), &t)
            } else {
                // The page size is left out on purpose: it is filled in.
                Value::Object(
                    fields
                        .iter()
                        .filter(|f| f.required && f.name != "limit")
                        .map(|f| {
                            (
                                f.name.to_string(),
                                sample_input(f.name, f.kind, f.values, &t),
                            )
                        })
                        .collect(),
                )
            };
            params.insert(p.name.to_string(), value);
        }
        if let Err(failure) = reads::run(&db.registry, &t.ctx, read.name, params.clone()).await {
            let shape = SHAPE.iter().any(|s| failure.reason.contains(s));
            let server = matches!(
                failure.code.as_str(),
                "INTERNAL" | "DEPENDENCY_UNAVAILABLE" | "unknown_read"
            );
            if shape || server {
                broken.push(format!(
                    "{}: {failure} with {}",
                    read.name,
                    Value::Object(params)
                ));
            } else {
                let who = if failure.code == "RESOURCE_NOT_FOUND" {
                    String::new()
                } else {
                    format!("{} ", read.name)
                };
                *refused
                    .entry(format!("{who}{}: {}", failure.code, failure.reason))
                    .or_default() += 1;
            }
        }
    }
    println!(
        "{} reads run; refusals of made-up values:",
        reads::catalog().len()
    );
    for (reason, count) in &refused {
        println!("  {count} × {reason}");
    }
    assert!(
        broken.is_empty(),
        "{} reads Copilot cannot call as described:\n{}",
        broken.len(),
        broken.join("\n")
    );

    // The calls Copilot really made, which were refused before.
    for (name, params) in [
        (
            "reporting.ar_aging",
            json!({"spec": {"as_of": "2026-12-08"}}),
        ),
        ("reporting.ar_aging", json!({"as_of": "2026-12-08"})),
        ("receivables.list_open_items", json!({"filter": {}})),
        ("receivables.list_open_items", json!({})),
        (
            "payables.list_open_items",
            json!({"filter": {"limit": "20"}}),
        ),
        (
            "commercial.list_with_status",
            json!({"kind": "INVOICE", "status": "OVERDUE"}),
        ),
    ] {
        let Value::Object(params) = params else {
            unreachable!()
        };
        let shown = Value::Object(params.clone());
        reads::run(&db.registry, &t.ctx, name, params)
            .await
            .unwrap_or_else(|e| panic!("{name} {shown}: {e}"));
    }
}

/// The same for Copilot's own read tools: arguments built from each tool's
/// published JSON Schema are accepted, and none breaks on the real schema.
#[tokio::test]
async fn every_copilot_read_tool_accepts_the_arguments_its_schema_asks_for() {
    use core_lib::copilot::conversations::types::ToolEffect;
    use core_lib::copilot::tools::{self, ToolError};
    use serde_json::{json, Map, Value};

    let Some(db) = TestDb::create().await else {
        return;
    };
    let t = setup_tenant(&db).await;
    let row = db
        .registry
        .catalog
        .query_one(Statement::from_string(
            DatabaseBackend::Postgres,
            format!(
                "SELECT t.id::text AS tenant, a.user_id::text AS owner \
                 FROM global_catalog.tenants t \
                 JOIN global_catalog.tenant_assignments a ON a.tenant_id = t.id \
                 WHERE t.target_schema_name = '{}'",
                t.schema
            ),
        ))
        .await
        .unwrap()
        .expect("the tenant");
    let ctx = core_lib::auth::TenantContext {
        user_id: row.try_get("", "owner").unwrap(),
        tenant_id: row.try_get("", "tenant").unwrap(),
        schema_name: t.schema.clone(),
        scopes: OWNER_SCOPES.iter().map(|s| s.to_string()).collect(),
    };
    // These leave the machine; their own tests cover them.
    const NETWORK: &[&str] = &["web_search", "web_fetch", "exchange_rate"];
    let mut broken = Vec::new();
    let mut ran = 0;
    for spec in tools::tool_specs() {
        if spec.effect != ToolEffect::ReadOnly || NETWORK.contains(&spec.name) {
            continue;
        }
        ran += 1;
        let mut args = Map::new();
        for name in spec.parameters["required"].as_array().into_iter().flatten() {
            let name = name.as_str().unwrap();
            let schema = &spec.parameters["properties"][name];
            let value = match (schema["enum"].get(0), schema["type"].as_str()) {
                (Some(first), _) => first.clone(),
                (None, Some("integer" | "number")) => json!(1),
                (None, Some("boolean")) => json!(true),
                (None, Some("array")) => json!([]),
                (None, Some("object")) => json!({}),
                _ if name.ends_with("_id") || name == "id" => json!(Uuid::new_v4().to_string()),
                _ if ["as_of", "from", "to", "start", "end", "on"].contains(&name)
                    || name.contains("date") =>
                {
                    json!("2026-12-08")
                }
                _ if name.contains("currency") => json!("INR"),
                _ if name == "read" => json!("reporting.trial_balance"),
                _ => json!("x"),
            };
            args.insert(name.to_string(), value);
        }
        let args = Value::Object(args);
        match tools::invoke(&db.registry, &ctx, spec.name, args.clone(), None, None).await {
            Ok(done) if done.invoked => {}
            Ok(done) => broken.push(format!(
                "{}: the owner is refused scope {:?}",
                spec.name, done.denied_scope
            )),
            Err(e) => {
                let text = e.to_string();
                let shape = [
                    "missing field",
                    "unknown field",
                    "invalid type",
                    "is required",
                ]
                .iter()
                .any(|s| text.contains(s));
                let server = matches!(e, ToolError::AuditUnavailable(_))
                    || ["db error", "database", "sql", "syntax error", "column"]
                        .iter()
                        .any(|s| text.to_ascii_lowercase().contains(s));
                if shape || server {
                    broken.push(format!("{}: {text} with {args}", spec.name));
                } else {
                    println!("  {}: {text} with {args}", spec.name);
                }
            }
        }
    }
    println!("{ran} read tools run");
    assert!(broken.is_empty(), "{}", broken.join("\n"));
}
