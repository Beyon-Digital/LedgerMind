//! The operator platform over its real routes and a real Postgres: what each
//! role may do, changing operators, idempotent credit changes, reasons in the
//! audit log, a person's sessions, health, firm credit pools and what a plan
//! carries.
//!
//! One test function: it sets process environment.

mod common;

use std::sync::Arc;

use axum::http::Request;
use axum::Router;
use chrono::Utc;
use common::{create_database, settings_for, start_postgres};
use core_lib::admin::crypto::SECRETS_KEY_ENV;
use core_lib::admin::entitlements::account_has;
use core_lib::copilot::metering::{self, Payer};
use core_lib::db::DbRegistry;
use http_body_util::BodyExt;
use proptest::prelude::*;
use proptest::strategy::ValueTree;
use proptest::test_runner::{Config, TestRunner};
use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DbBackend, Statement};
use serde_json::{json, Value};
use tower::ServiceExt;
use uuid::Uuid;

const SECRET: &str = "admin-operations-secret";
const BASE: &str = "/api/v2/admin";

fn token(subject: Uuid, session: Option<&str>) -> String {
    jsonwebtoken::encode(
        &jsonwebtoken::Header::new(jsonwebtoken::Algorithm::HS256),
        &json!({"sub": subject.to_string(), "exp": Utc::now().timestamp() + 3_600,
                "scopes": ["platform:admin"], "session_id": session, "client_id": "test-client"}),
        &jsonwebtoken::EncodingKey::from_secret(SECRET.as_bytes()),
    )
    .unwrap()
}

struct Fx {
    router: Router,
    registry: Arc<DbRegistry>,
}

impl Fx {
    async fn send(&self, bearer: &str, method: &str, path: &str, body: Value) -> (u16, Value) {
        let payload = if body.is_null() { String::new() } else { body.to_string() };
        let response = self
            .router
            .clone()
            .oneshot(
                Request::builder()
                    .method(method)
                    .uri(format!("{BASE}{path}"))
                    .header("content-type", "application/json")
                    .header("authorization", format!("Bearer {bearer}"))
                    .body(axum::body::Body::from(payload))
                    .unwrap(),
            )
            .await
            .expect("responds");
        let status = response.status().as_u16();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }

    async fn ok(&self, bearer: &str, method: &str, path: &str, body: Value) -> Value {
        let (status, answer) = self.send(bearer, method, path, body).await;
        assert!((200..300).contains(&status), "{method} {path}: {status} {answer}");
        answer
    }

    async fn status(&self, bearer: &str, method: &str, path: &str, body: Value) -> u16 {
        self.send(bearer, method, path, body).await.0
    }

    async fn run(&self, sql: &str) {
        self.registry.catalog.execute_unprepared(sql).await.unwrap_or_else(|e| panic!("{sql}: {e}"));
    }

    async fn text(&self, sql: &str) -> String {
        self.registry
            .catalog
            .query_one(Statement::from_string(DbBackend::Postgres, sql.to_string()))
            .await
            .unwrap()
            .expect("a row")
            .try_get_by_index::<String>(0)
            .unwrap()
    }

    async fn person(&self) -> Uuid {
        let id = Uuid::new_v4();
        self.run(&format!(
            "INSERT INTO global_catalog.users (id,email,password_hash,first_name,last_name) \
             VALUES ('{id}','{id}@example.test','x','A','B')"
        ))
        .await;
        id
    }

    async fn last_reason(&self, action: &str) -> String {
        self.text(&format!(
            "SELECT COALESCE(payload->>'reason', '') FROM global_catalog.admin_audit_log \
             WHERE action = '{action}' ORDER BY created_at DESC LIMIT 1"
        ))
        .await
    }
}

fn usage(user: Uuid, tenant: Uuid, prompt: i64) -> metering::RunUsage {
    metering::RunUsage {
        run_id: Uuid::new_v4(),
        user_id: user,
        tenant_id: Some(tenant),
        conversation_id: None,
        purpose: metering::PURPOSE_CHAT,
        provider: Some("priced".to_string()),
        model: Some("m".to_string()),
        prompt_tokens: prompt,
        completion_tokens: 0,
    }
}

#[tokio::test]
async fn operators_run_the_platform() {
    if common::docker_tests_disabled() {
        eprintln!("Docker tests disabled via SKIP_DOCKER_TESTS");
        return;
    }
    std::env::set_var("CORE_DEV_AUTH", "1");
    std::env::set_var(core_lib::auth::JWT_SIGNING_SECRET_ENV, SECRET);
    std::env::set_var("AI_CREDITS_SIGNUP_GRANT", "100");
    std::env::remove_var(SECRETS_KEY_ENV);
    std::env::remove_var("BILLING_SERVICE_URL");
    std::env::set_var("MAIL_GATEWAY_URL", "https://mail.example.test/private");

    let (_container, base_url, host, port_raw) = start_postgres().await;
    let port: u16 = port_raw.parse().unwrap();
    create_database(&base_url, "ops_global_catalog").await;
    create_database(&base_url, "ops_tenant_pool").await;
    let settings = settings_for(&host, port, "ops_global_catalog", "ops_tenant_pool");
    let registry = Arc::new(DbRegistry::from_settings(&settings).await.expect("registry"));
    assert!(core_lib::db::bootstrap(&registry).await.unwrap().success);
    let fx = Fx {
        router: core_lib::app_router_with(Some(registry.clone())),
        registry: registry.clone(),
    };

    // --- Roles ---------------------------------------------------------------
    // The documented first owner: a row that names no role.
    let owner_id = fx.person().await;
    fx.run(&format!(
        "INSERT INTO global_catalog.platform_admins (user_id, granted_by) \
         VALUES ('{owner_id}', 'bootstrap')"
    ))
    .await;
    let owner = token(owner_id, None);
    let me = fx.ok(&owner, "GET", "/me", Value::Null).await;
    assert_eq!(me["role"], "owner");
    for name in ["model_prices", "admin_roles", "user_sessions", "system_health", "credit_pools",
                 "plan_entitlements", "mutation_reasons", "credit_grant_idempotency", "moderation"] {
        assert!(me["capabilities"].as_array().unwrap().contains(&json!(name)), "{name}");
    }

    let mut by_role = Vec::new();
    for role in ["viewer", "support", "operator"] {
        let id = fx.person().await;
        let item = fx
            .ok(&owner, "POST", "/admins", json!({"user_id": id, "role": role, "reason": "joined"}))
            .await;
        assert_eq!((&item["role"], &item["note"]), (&json!(role), &json!("joined")));
        by_role.push((id, token(id, None)));
    }
    let [(viewer_id, viewer), (_, support), (operator_id, operator)] = &by_role[..] else {
        unreachable!()
    };
    let someone = fx.person().await;
    let deactivate = format!("/users/{someone}/deactivate");
    let why = json!({"reason": "test"});
    let (status, refusal) = fx.send(viewer, "POST", &deactivate, why.clone()).await;
    assert_eq!(status, 403);
    assert_eq!(refusal["error"]["code"], "FORBIDDEN");
    assert_eq!(refusal["error"]["details"], json!({"role": "viewer", "needed": "support"}));
    assert_eq!(fx.status(viewer, "GET", "/users", Value::Null).await, 200);
    assert_eq!(fx.status(support, "POST", &deactivate, why.clone()).await, 200);
    assert_eq!(fx.status(support, "POST", &format!("/users/{someone}/activate"), why.clone()).await, 200);
    let plan_body = json!({"code": "firm", "name": "Firm", "reason": "new plan"});
    assert_eq!(fx.status(support, "POST", "/plans", plan_body.clone()).await, 403);
    let plan = fx.ok(operator, "POST", "/plans", plan_body).await["id"].as_str().unwrap().to_string();
    assert_eq!(fx.last_reason("plan.create").await, "new plan");
    let setting = json!({"value": {"signup_grant": "100"}, "reason": "set it here"});
    assert_eq!(fx.status(operator, "PUT", "/settings/credits", setting.clone()).await, 403);
    assert_eq!(fx.status(&owner, "PUT", "/settings/credits", setting).await, 200);
    assert_eq!(fx.last_reason("setting.update").await, "set it here");
    // A provider holds a key: owners only. A reason travels in a DELETE's body.
    let provider = json!({"code": "spare", "kind": "mock", "label": "Spare", "reason": "standby"});
    assert_eq!(fx.status(operator, "POST", "/ai/providers", provider.clone()).await, 403);
    let spare = fx.ok(&owner, "POST", "/ai/providers", provider).await["id"].as_str().unwrap().to_string();
    let spare = format!("/ai/providers/{spare}");
    assert_eq!(fx.status(operator, "DELETE", &spare, Value::Null).await, 403);
    assert_eq!(fx.status(&owner, "DELETE", &spare, json!({"reason": "not needed"})).await, 204);
    assert_eq!(fx.last_reason("ai_provider.delete").await, "not needed");
    let grant_self = json!({"user_id": operator_id, "role": "owner", "reason": "please"});
    assert_eq!(fx.status(operator, "POST", "/admins", grant_self).await, 403);

    // --- Changing operators --------------------------------------------------
    let revoke = |id: Uuid| format!("/admins/{id}/revoke");
    assert_eq!(fx.status(&owner, "POST", &revoke(owner_id), why.clone()).await, 409);
    let lower = json!({"user_id": owner_id, "role": "viewer", "reason": "x"});
    assert_eq!(fx.status(&owner, "POST", "/admins", lower).await, 409, "the last owner stays");
    assert_eq!(fx.status(&owner, "POST", &revoke(someone), why.clone()).await, 404);
    let gone = fx.ok(&owner, "POST", &revoke(*viewer_id), why.clone()).await;
    assert!(gone["revoked_at"].is_string());
    assert_eq!(fx.status(viewer, "GET", "/users", Value::Null).await, 403);
    assert_eq!(fx.status(&owner, "POST", &revoke(*viewer_id), why.clone()).await, 409);
    // Two owners revoking each other at the same moment: one of them remains.
    let second_id = fx.person().await;
    let second = token(second_id, None);
    fx.ok(&owner, "POST", "/admins", json!({"user_id": second_id, "role": "owner", "reason": "x"})).await;
    let (first_path, second_path) = (revoke(second_id), revoke(owner_id));
    let (a, b) = tokio::join!(
        fx.status(&owner, "POST", &first_path, why.clone()),
        fx.status(&second, "POST", &second_path, why.clone())
    );
    assert_eq!([a, b].iter().filter(|status| **status == 200).count(), 1, "{a} {b}");
    let owner = if a == 200 { owner } else { second };
    let admins = fx.ok(&owner, "GET", "/admins", Value::Null).await;
    assert_eq!(admins["items"].as_array().unwrap().len(), 5);

    // A deactivated account has no operator access, so only an owner takes an
    // operator's away like that, and never the last owner's.
    let off = |id: Uuid| format!("/users/{id}/deactivate");
    assert_eq!(fx.status(support, "POST", &off(*operator_id), why.clone()).await, 403);
    assert_eq!(fx.status(&owner, "POST", &off(*operator_id), why.clone()).await, 200);
    assert_eq!(fx.status(operator, "GET", "/users", Value::Null).await, 403);
    let on = format!("/users/{operator_id}/activate");
    assert_eq!(fx.status(&owner, "POST", &on, why.clone()).await, 200);
    assert_eq!(fx.status(operator, "GET", "/users", Value::Null).await, 200);

    // --- Settings say what the environment gives, never the value -------------
    let listed = fx.ok(&owner, "GET", "/settings", Value::Null).await;
    assert_eq!(listed["secrets_key"], json!({"set": false, "usable": false}));
    let find = |key: &str| {
        listed["items"].as_array().unwrap().iter().find(|i| i["key"] == key).unwrap()["environment_set"].clone()
    };
    assert_eq!((find("mail_gateway"), find("billing_service")), (json!(true), json!(false)));
    assert!(!listed.to_string().contains("mail.example.test"));

    // --- A credit change with a key happens once -----------------------------
    let credits = format!("/users/{someone}/credits");
    let give = |amount: &str| json!({"amount": amount, "memo": "goodwill", "idempotency_key": "k-1"});
    let first = fx.ok(operator, "POST", &credits, give("5")).await;
    let again = fx.ok(operator, "POST", &credits, give("5.0")).await;
    assert_eq!((&first["balance"], &first["replayed"]), (&json!("105.000000"), &json!(false)));
    assert_eq!((&again["entry"]["id"], &again["replayed"]), (&first["entry"]["id"], &json!(true)));
    assert_eq!(fx.status(operator, "POST", &credits, give("6")).await, 409);
    let balance = metering::balance(&registry, someone).await.unwrap();
    assert_eq!(metering::format_credits(&balance), "105.000000");

    // --- Sessions ------------------------------------------------------------
    // `someone` is an operator for a moment, so a token of theirs is seen.
    fx.ok(&owner, "POST", "/admins", json!({"user_id": someone, "role": "viewer", "reason": "x"})).await;
    let laptop = token(someone, Some("session-laptop"));
    let phone = token(someone, Some("session-phone"));
    for bearer in [&laptop, &phone] {
        assert_eq!(fx.status(bearer, "GET", "/me", Value::Null).await, 200);
    }
    let sessions = format!("/users/{someone}/sessions");
    let mut seen = Value::Null;
    for _ in 0..50 {
        seen = fx.ok(&owner, "GET", &sessions, Value::Null).await;
        if seen["items"].as_array().unwrap().len() == 2 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert_eq!(seen["items"].as_array().unwrap().len(), 2, "{seen}");
    assert_eq!(seen["items"][0]["client"], "test-client");
    let end = format!("{sessions}/revoke");
    let one = json!({"session_id": "session-phone", "reason": "lost phone"});
    assert_eq!(fx.ok(support, "POST", &end, one.clone()).await["revoked"], 1);
    assert_eq!(fx.ok(support, "POST", &end, one).await["revoked"], 0);
    assert_eq!(fx.status(&phone, "GET", "/me", Value::Null).await, 401);
    assert_eq!(fx.status(&laptop, "GET", "/me", Value::Null).await, 200);
    let unknown = json!({"session_id": "nope", "reason": "x"});
    assert_eq!(fx.status(support, "POST", &end, unknown).await, 404);
    let all = json!({"session_id": null, "reason": "all of them"});
    assert_eq!(fx.ok(support, "POST", &end, all).await["revoked"], 1);
    assert_eq!(fx.status(&laptop, "GET", "/me", Value::Null).await, 401);
    let named = fx
        .text("SELECT COUNT(*)::text FROM global_catalog.admin_audit_log WHERE payload::text LIKE '%session-phone%'")
        .await;
    assert_eq!(named, "0", "an audit row holds a fingerprint, not the session id");

    // --- Health --------------------------------------------------------------
    let health = fx.ok(support, "GET", "/health", Value::Null).await;
    let states: Vec<(String, String)> = health["components"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| (c["name"].as_str().unwrap().into(), c["state"].as_str().unwrap().into()))
        .collect();
    for (name, state) in [
        ("catalog_database", "ok"),
        ("workspace_databases", "ok"),
        // There are workspaces and no worker is running.
        ("worker", "down"),
        ("job_queue", "ok"),
        ("secrets_key", "down"),
        ("billing_service", "unknown"),
    ] {
        assert!(states.contains(&(name.into(), state.into())), "{name}: {states:?}");
    }
    assert!(states.iter().any(|(name, _)| name == "ai_provider"));

    // --- Firm pools ----------------------------------------------------------
    let (firm, client, own) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
    let staff = fx.person().await;
    for (id, name) in [(client, "Client Co"), (own, "Own Co")] {
        fx.run(&format!(
            "INSERT INTO global_catalog.tenants (id, name, tier, target_schema_name) \
             VALUES ('{id}', '{name}', 'STARTUP_POOL', 't_{}')",
            id.simple()
        ))
        .await;
    }
    fx.run(&format!(
        "INSERT INTO global_catalog.firms (id, name, created_by) VALUES ('{firm}', 'Ledger LLP', '{staff}'); \
         INSERT INTO global_catalog.firm_clients (id, firm_id, tenant_id, highest_role, attached_by) \
         VALUES ('{}', '{firm}', '{client}', 'FINANCE_MANAGER', '{staff}'); \
         INSERT INTO global_catalog.tenant_assignments (user_id, tenant_id, assigned_role, granted_scopes, firm_id) \
         VALUES ('{staff}', '{client}', 'FINANCE_MANAGER', ARRAY['copilot:write'], '{firm}'), \
                ('{staff}', '{own}', 'COMPANY_OWNER', ARRAY['copilot:write'], NULL); \
         INSERT INTO global_catalog.ai_providers (id, code, kind, label, input_credits_per_1k) \
         VALUES ('{}', 'priced', 'openai', 'Priced', 1)",
        Uuid::new_v4(),
        Uuid::new_v4()
    ))
    .await;
    // No pool yet: the person pays, as before pools existed.
    let payer = |tenant| metering::payer_for(&registry, staff, Some(tenant));
    assert_eq!(payer(client).await.unwrap(), Payer::Person(staff));
    let pool = format!("/firms/{firm}/credit-pool");
    let empty = fx.ok(support, "GET", &pool, Value::Null).await;
    assert_eq!((&empty["balance"], &empty["updated_at"]), (&json!("0.000000"), &Value::Null));
    let fund = json!({"amount": "10", "reason": "first order", "idempotency_key": "pool-1"});
    let funded = fx.ok(operator, "POST", &format!("{pool}/adjust"), fund.clone()).await;
    assert_eq!((&funded["balance"], &funded["entry"]["user_id"]), (&json!("10.000000"), &Value::Null));
    assert_eq!(fx.ok(operator, "POST", &format!("{pool}/adjust"), fund).await["replayed"], true);
    // A key belongs to one account, whichever kind.
    let borrowed = json!({"amount": "5", "reason": "x", "idempotency_key": "k-1"});
    assert_eq!(fx.status(operator, "POST", &format!("{pool}/adjust"), borrowed).await, 409);
    assert_eq!(payer(client).await.unwrap(), Payer::Firm(firm));
    assert_eq!(payer(own).await.unwrap(), Payer::Person(staff));

    let run = usage(staff, client, 4_000);
    let entry = metering::settle_run(&registry, &run).await.unwrap().unwrap();
    assert_eq!((entry.pool_firm_id, entry.user_id, entry.tenant_id), (Some(firm), Some(staff), Some(client)));
    assert_eq!(metering::format_credits(&entry.balance_after), "6.000000");
    assert_eq!(metering::format_credits(&metering::balance(&registry, staff).await.unwrap()), "100.000000");
    let (mine, _) = metering::ledger(&registry, staff, 20, None).await.unwrap();
    assert!(mine.iter().all(|row| row.pool_firm_id.is_none()), "the firm's rows are not the person's");
    let check = |tenant| metering::preflight(&registry, staff, Some(tenant), Some("priced"), Some("m"));
    assert!(check(client).await.is_ok());
    let limits = json!({"monthly_limit": "4", "low_balance_at": "2.5", "reason": "cap"});
    let capped = fx.ok(operator, "PUT", &format!("{pool}/limits"), limits).await;
    assert_eq!((&capped["monthly_limit"], &capped["used_this_month"]), (&json!("4.000000"), &json!("4.000000")));
    assert!(check(client).await.is_err(), "the month's limit is used up");
    assert!(check(own).await.is_ok(), "their own workspace is not the firm's");
    let open = json!({"monthly_limit": null, "low_balance_at": null, "reason": "uncap"});
    fx.ok(operator, "PUT", &format!("{pool}/limits"), open).await;
    assert!(check(client).await.is_ok());
    // The attachment ends: late usage still goes to the pool that paid, new
    // work to the person.
    fx.run(&format!(
        "UPDATE global_catalog.firm_clients SET status = 'ENDED', ended_at = NOW() WHERE firm_id = '{firm}'"
    ))
    .await;
    let late = metering::RunUsage { prompt_tokens: 5_000, ..run.clone() };
    metering::settle_run(&registry, &late).await.unwrap();
    let detail = fx.ok(support, "GET", &pool, Value::Null).await;
    assert_eq!(detail["balance"], "5.000000");
    assert_eq!(detail["recent"][0]["tenant_id"], json!(client.to_string()));
    assert_eq!(payer(client).await.unwrap(), Payer::Person(staff));
    let used = fx.ok(support, "GET", &format!("{pool}/usage"), Value::Null).await;
    assert_eq!(
        used["items"],
        json!([{"tenant_id": client.to_string(), "tenant_name": "Client Co", "used_this_month": "5.000000"}])
    );
    // A second client, then one row a page: the most used first.
    fx.run(&format!(
        "INSERT INTO global_catalog.ai_credit_ledger (entry_id, user_id, tenant_id, entry_kind, \
         amount, balance_after, run_id, pool_firm_id) \
         VALUES ('{}', '{staff}', '{own}', 'DEBIT', 0, 5, '{}', '{firm}')",
        Uuid::new_v4(),
        Uuid::new_v4()
    ))
    .await;
    let page_one = fx.ok(support, "GET", &format!("{pool}/usage?limit=1"), Value::Null).await;
    assert_eq!(page_one["items"][0]["tenant_name"], "Client Co");
    let cursor = page_one["next_cursor"].as_str().expect("a second page");
    let page_two = fx.ok(support, "GET", &format!("{pool}/usage?limit=1&cursor={cursor}"), Value::Null).await;
    assert_eq!((&page_two["items"][0]["tenant_name"], &page_two["next_cursor"]), (&json!("Own Co"), &Value::Null));
    let pools = fx.ok(support, "GET", "/credit-pools?search=ledger", Value::Null).await;
    assert_eq!(pools["items"][0]["firm_name"], "Ledger LLP");
    assert_eq!(fx.status(support, "GET", &format!("/firms/{}/credit-pool", Uuid::new_v4()), Value::Null).await, 404);
    fx.run(&format!(
        "UPDATE global_catalog.firm_clients SET status = 'ACTIVE', ended_at = NULL WHERE firm_id = '{firm}'"
    ))
    .await;
    property_13(&fx, firm, staff, client, own).await;

    // --- What a plan carries --------------------------------------------------
    let entitlements = format!("/plans/{plan}/entitlements");
    let known = fx.ok(support, "GET", "/entitlements", Value::Null).await;
    assert_eq!(known["items"].as_array().unwrap().len(), 4);
    let set = |items: Value| json!({"items": items, "reason": "launch"});
    let (status, unknown) = fx
        .send(operator, "PUT", &entitlements, set(json!([{"key": "free_lunch", "value": true}])))
        .await;
    assert_eq!((status, &unknown["error"]["details"]["key"]), (422, &json!("free_lunch")));
    let carried = fx
        .ok(operator, "PUT", &entitlements, set(json!([
            {"key": "seats", "value": "10"}, {"key": "cloud_workspace", "value": true}])))
        .await;
    assert_eq!(fx.ok(support, "GET", &entitlements, Value::Null).await, carried);
    assert!(!account_has(&registry, staff, "cloud_workspace").await.unwrap());
    let price = fx
        .ok(operator, "POST", &format!("/plans/{plan}/prices"),
            json!({"currency": "INR", "interval": "MONTH", "amount": "499.00", "reason": "x"}))
        .await["id"]
        .clone();
    fx.ok(operator, "PUT", &format!("/tenants/{own}/subscription"),
          json!({"plan_id": plan, "price_id": price, "status": "ACTIVE", "reason": "signed"}))
        .await;
    assert_eq!(fx.last_reason("subscription.set").await, "signed");
    assert!(account_has(&registry, staff, "cloud_workspace").await.unwrap());
    let has = fx.ok(support, "GET", &format!("/accounts/{staff}/entitlements"), Value::Null).await;
    assert_eq!(has["items"][0]["source"], "plan");
    assert_eq!(has["items"][1], json!({"key": "seats", "value": "10", "source": "plan",
        "expires_at": null, "plan_code": "firm", "tenant_id": own.to_string()}));
    fx.ok(operator, "POST", &format!("/tenants/{own}/subscription/cancel"),
          json!({"at_period_end": false, "reason": "left"}))
        .await;
    assert!(!account_has(&registry, staff, "cloud_workspace").await.unwrap());
}

#[derive(Debug, Clone, Copy)]
enum Step {
    ClientWork(i64),
    OwnWork(i64),
    /// More usage of the last run, after it was charged.
    Late(i64),
    /// Thousandths of a credit, signed.
    Adjust(i64),
}

/// Property 13: for any sequence of client work, other work and pool
/// adjustments, each pool's balance equals the sum of its ledger rows, each
/// person's balance equals the sum of theirs, and every charge names its person.
/// Validates: Requirements 12.1, 12.2, 12.5, 12.7
async fn property_13(fx: &Fx, firm: Uuid, staff: Uuid, client: Uuid, own: Uuid) {
    let step = prop_oneof![
        (1_i64..5_000).prop_map(Step::ClientWork),
        (1_i64..5_000).prop_map(Step::OwnWork),
        (1_i64..5_000).prop_map(Step::Late),
        (-9_000_i64..9_000).prop_filter("not zero", |n| *n != 0).prop_map(Step::Adjust),
    ];
    let strategy = prop::collection::vec(step, 1..6);
    let mut runner = TestRunner::new(Config { cases: 100, ..Config::default() });
    let exact = |text: String| text.parse::<Decimal>().unwrap();
    for case in 0..100 {
        let steps = strategy.new_tree(&mut runner).unwrap().current();
        let mut last: Option<metering::RunUsage> = None;
        for step in &steps {
            match *step {
                Step::ClientWork(tokens) | Step::OwnWork(tokens) => {
                    let tenant = if matches!(step, Step::ClientWork(_)) { client } else { own };
                    let run = usage(staff, tenant, tokens);
                    let entry = metering::settle_run(&fx.registry, &run).await.unwrap().unwrap();
                    assert_eq!(entry.user_id, Some(staff));
                    assert_eq!(entry.pool_firm_id, (tenant == client).then_some(firm));
                    last = Some(run);
                }
                Step::Late(more) => {
                    if let Some(run) = last.as_mut() {
                        run.prompt_tokens += more;
                        metering::settle_run(&fx.registry, run).await.unwrap();
                    }
                }
                Step::Adjust(units) => {
                    use sea_orm::TransactionTrait;
                    let tx = fx.registry.catalog.begin().await.unwrap();
                    metering::adjust_pool_in(&tx, firm, Decimal::new(units, 3), "case", "op").await.unwrap();
                    tx.commit().await.unwrap();
                }
            }
        }
        let pool = exact(fx.text(&format!("SELECT balance::text FROM global_catalog.firm_credit_pools WHERE firm_id = '{firm}'")).await);
        let pool_rows = exact(fx.text(&format!("SELECT SUM(amount)::text FROM global_catalog.ai_credit_ledger WHERE pool_firm_id = '{firm}'")).await);
        assert_eq!(pool, pool_rows, "case {case}: {steps:?}");
        let person = metering::balance(&fx.registry, staff).await.unwrap();
        let person_rows = exact(fx.text(&format!("SELECT SUM(amount)::text FROM global_catalog.ai_credit_ledger WHERE user_id = '{staff}' AND pool_firm_id IS NULL")).await);
        assert_eq!(person, person_rows, "case {case}: {steps:?}");
    }
}
