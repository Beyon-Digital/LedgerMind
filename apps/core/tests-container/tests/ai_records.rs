//! AI records and moderation against a real Postgres: calls recorded sealed in
//! the workspace, a record written once, who may read, the workspace's own
//! event log, content checks and the queue, stopping a person's AI, retention
//! and the purge, and what happens when a call cannot be recorded.
//!
//! One test function: it sets process environment and installs the process's
//! recorder.

mod common;

use std::sync::{Arc, Mutex};

use axum::http::Request;
use axum::{routing::post, Json, Router};
use chrono::Utc;
use common::{create_database, settings_for, start_postgres};
use core_lib::ai_records::{self, purge, store, Caller, Place, Refusal};
use core_lib::db::DbRegistry;
use http_body_util::BodyExt;
use rig::completion::AssistantContent;
use sea_orm::{ConnectionTrait, DbBackend, Statement};
use serde_json::{json, Value};
use tower::ServiceExt;
use uuid::Uuid;

const SECRET: &str = "ai-records-secret";
const MARKER: &str = "quokka-marker-5512";
const KEY: &str = "AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE=";

/// A `/moderations` endpoint: text with "attack" scores high; it can be told to
/// fail.
async fn checker() -> (String, Arc<Mutex<bool>>) {
    let failing = Arc::new(Mutex::new(false));
    let state = failing.clone();
    let app = Router::new().route(
        "/moderations",
        post(move |Json(body): Json<Value>| {
            let state = state.clone();
            async move {
                if *state.lock().unwrap() {
                    return Json(json!({"error": "down"}));
                }
                let results: Vec<Value> = body["input"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|text| {
                        let bad = text.as_str().unwrap().contains("attack");
                        json!({"category_scores": {"violence": if bad { 0.9 } else { 1.0e-7 }, "other": 0.99}})
                    })
                    .collect();
                Json(json!({"results": results}))
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (format!("http://{addr}"), failing)
}

struct Fx {
    router: Router,
    registry: Arc<DbRegistry>,
    tenant: Uuid,
    schema: String,
}

impl Fx {
    fn token(&self, person: Uuid, scopes: &[&str]) -> String {
        jsonwebtoken::encode(
            &jsonwebtoken::Header::new(jsonwebtoken::Algorithm::HS256),
            &json!({"sub": person.to_string(), "exp": Utc::now().timestamp() + 3_600, "scopes": scopes,
                    "active_tenant_context": self.tenant.to_string(),
                    "tenant_mappings": [{"tenant_id": self.tenant.to_string(),
                                         "schema_name": self.schema, "scopes": scopes}]}),
            &jsonwebtoken::EncodingKey::from_secret(SECRET.as_bytes()),
        )
        .unwrap()
    }

    async fn raw(&self, bearer: &str, method: &str, path: &str, body: Value) -> (u16, String) {
        let payload = if body.is_null() { String::new() } else { body.to_string() };
        let response = self
            .router
            .clone()
            .oneshot(
                Request::builder()
                    .method(method)
                    .uri(path)
                    .header("content-type", "application/json")
                    .header("authorization", format!("Bearer {bearer}"))
                    .body(axum::body::Body::from(payload))
                    .unwrap(),
            )
            .await
            .expect("responds");
        let status = response.status().as_u16();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        (status, String::from_utf8(bytes.to_vec()).unwrap())
    }

    async fn send(&self, bearer: &str, method: &str, path: &str, body: Value) -> (u16, Value) {
        let (status, text) = self.raw(bearer, method, path, body).await;
        (status, serde_json::from_str(&text).unwrap_or(Value::Null))
    }

    async fn ok(&self, bearer: &str, method: &str, path: &str, body: Value) -> Value {
        let (status, answer) = self.send(bearer, method, path, body).await;
        assert!((200..300).contains(&status), "{method} {path}: {status} {answer}");
        answer
    }

    async fn catalog(&self, sql: &str) {
        self.registry.catalog.execute_unprepared(sql).await.unwrap_or_else(|e| panic!("{sql}: {e}"));
    }

    /// Run a statement in the workspace's schema.
    async fn workspace(&self, sql: String) -> Result<(), store::RecordError> {
        store::at(&self.registry, Place::Workspace(self.tenant), move |tx| {
            Box::pin(async move {
                tx.execute_unprepared(&sql).await?;
                Ok(())
            })
        })
        .await
    }

    async fn count(&self, table: &'static str) -> i64 {
        store::at(&self.registry, Place::Workspace(self.tenant), move |tx| {
            Box::pin(async move {
                let row = tx
                    .query_one(Statement::from_string(
                        DbBackend::Postgres,
                        format!("SELECT count(*)::bigint AS n FROM {table}"),
                    ))
                    .await?
                    .expect("a row");
                Ok(row.try_get::<i64>("", "n")?)
            })
        })
        .await
        .unwrap()
    }

    async fn member(&self, role: &str) -> Uuid {
        let id = Uuid::new_v4();
        self.catalog(&format!(
            "INSERT INTO global_catalog.users (id,email,password_hash,first_name,last_name) \
             VALUES ('{id}','{id}@example.test','x','A','B'); \
             INSERT INTO global_catalog.tenant_assignments (user_id, tenant_id, assigned_role, granted_scopes) \
             VALUES ('{id}', '{}', '{role}', ARRAY['ledger:read'])",
            self.tenant
        ))
        .await;
        id
    }

    /// Ask the scripted model something as `person`; what came back, and why it
    /// was refused.
    async fn ask(&self, person: Uuid, words: &str, answer: &str) -> (Option<String>, Option<Refusal>) {
        let model = dsir::TestCompletionModel::new(vec![AssistantContent::text(answer)]);
        let lm = dsir::LM::builder()
            .base_url("http://127.0.0.1:9".to_string())
            .api_key("unused".to_string())
            .build()
            .await
            .expect("base lm")
            .with_client(dsir::LMClient::Test(model))
            .await
            .expect("test client");
        let chat = dsir::Chat::new(vec![
            dsir::Message::system("You are a test."),
            dsir::Message::user(words),
        ]);
        let caller = Caller::new(self.tenant, Some(person), "chat");
        let got = ai_records::attributed(caller.clone(), lm.call(chat, vec![])).await;
        (got.ok().map(|response| response.output.text_content()), caller.refused())
    }
}

#[tokio::test]
async fn every_call_is_recorded_and_answerable_for() {
    if common::docker_tests_disabled() {
        eprintln!("Docker tests disabled via SKIP_DOCKER_TESTS");
        return;
    }
    let (checker_url, checker_fails) = checker().await;
    std::env::set_var("CORE_DEV_AUTH", "1");
    std::env::set_var(core_lib::auth::JWT_SIGNING_SECRET_ENV, SECRET);
    std::env::set_var("ADMIN_SECRETS_KEY", KEY);

    let (_container, base_url, host, port_raw) = start_postgres().await;
    let port: u16 = port_raw.parse().unwrap();
    create_database(&base_url, "air_global_catalog").await;
    create_database(&base_url, "air_tenant_pool").await;
    let settings = settings_for(&host, port, "air_global_catalog", "air_tenant_pool");
    let registry = Arc::new(DbRegistry::from_settings(&settings).await.expect("registry"));
    let boot = core_lib::db::bootstrap(&registry).await.unwrap();
    assert!(boot.success);
    ai_records::observer::install(&registry);
    let fx = Fx {
        router: core_lib::app_router_with(Some(registry.clone())),
        registry: registry.clone(),
        tenant: boot.tenant_id,
        schema: boot.schema_name.clone(),
    };
    let (owner, clerk, auditor) = (
        fx.member("COMPANY_OWNER").await,
        fx.member("DATA_ENTRY").await,
        fx.member("EXTERNAL_AUDITOR").await,
    );
    let operator = fx.member("DATA_ENTRY").await;
    fx.catalog(&format!(
        "INSERT INTO global_catalog.platform_admins (user_id, granted_by) VALUES ('{operator}', 'test')"
    ))
    .await;
    let (owner_t, clerk_t, auditor_t) = (
        fx.token(owner, &["ledger:read"]),
        fx.token(clerk, &["ledger:read"]),
        fx.token(auditor, &["ledger:read"]),
    );
    let admin = fx.token(operator, &["platform:admin"]);

    // --- Recorded, sealed, once ----------------------------------------------
    let (answer, refused) = fx.ask(clerk, &format!("about {MARKER}"), "it is fine").await;
    assert_eq!((answer.as_deref(), refused), (Some("it is fine"), None));
    assert_eq!(fx.count("ai_call_records").await, 1);
    let mine = fx.ok(&clerk_t, "GET", "/api/v2/ai-activity", Value::Null).await;
    let id = mine["items"][0]["id"].as_str().unwrap().to_string();
    assert_eq!(mine["items"][0]["status"], "answered");
    assert!(!mine.to_string().contains(MARKER), "a list holds no text");
    let full = fx.ok(&clerk_t, "GET", &format!("/api/v2/ai-activity/{id}"), Value::Null).await;
    assert!(full["request"].to_string().contains(MARKER));
    assert_eq!(full["request"]["instructions"], "You are a test.");
    assert!(full["answer"].to_string().contains("it is fine"));
    assert_eq!(fx.count("ai_record_events").await, 0, "reading your own is not an event");
    for change in [
        "UPDATE ai_call_records SET purpose = 'other'".to_string(),
        "UPDATE ai_call_records SET request_sealed = ''::bytea".to_string(),
        "DELETE FROM ai_call_records".to_string(),
    ] {
        assert!(fx.workspace(change.clone()).await.is_err(), "{change}");
    }

    // --- Who may read ---------------------------------------------------------
    let (stranger, _) = fx.ask(owner, "the owner asks", "yes").await;
    assert!(stranger.is_some());
    let all = fx.ok(&owner_t, "GET", "/api/v2/ai-activity", Value::Null).await;
    assert_eq!((all["items"].as_array().unwrap().len(), &all["everyone"]), (2, &json!(true)));
    let owners = all["items"][0]["id"].as_str().unwrap().to_string();
    let theirs = format!("/api/v2/ai-activity/{owners}");
    assert_eq!(fx.send(&clerk_t, "GET", &theirs, Value::Null).await.0, 404);
    let peek = format!("/api/v2/ai-activity?user_id={owner}");
    assert_eq!(fx.send(&clerk_t, "GET", &peek, Value::Null).await.0, 403);
    assert_eq!(fx.send(&auditor_t, "GET", &theirs, Value::Null).await.0, 200);
    let (status, lines) = fx.raw(&auditor_t, "GET", "/api/v2/ai-activity/export", Value::Null).await;
    assert_eq!((status, lines.lines().count()), (200, 2));
    assert!(lines.contains(MARKER));
    assert_eq!(fx.send(&clerk_t, "GET", "/api/v2/ai-activity/events", Value::Null).await.0, 403);
    let events = fx.ok(&owner_t, "GET", "/api/v2/ai-activity/events", Value::Null).await;
    let actions: Vec<&str> =
        events["items"].as_array().unwrap().iter().map(|e| e["action"].as_str().unwrap()).collect();
    assert_eq!(actions, ["exported", "viewed"]);

    // --- Content checks -------------------------------------------------------
    let provider = json!({"code": "moderation", "kind": "openai", "label": "Checks", "endpoint": checker_url,
                          "api_key": "sk-check-key", "model_ids": ["checks"]});
    let checks = |prompt: &str, answer: &str| {
        json!({"prompt_mode": prompt, "answer_mode": answer, "thresholds": {"violence": "0.5"}, "reason": "test"})
    };
    let settings_path = "/api/v2/admin/moderation/settings";
    // A check cannot be turned on with nobody to ask; turned off, it can wait.
    assert_eq!(fx.send(&admin, "PUT", settings_path, checks("block", "off")).await.0, 422);
    fx.ok(&admin, "PUT", settings_path, checks("off", "off")).await;
    fx.ok(&admin, "POST", "/api/v2/admin/ai/providers", provider).await;
    fx.ok(&admin, "PUT", settings_path, checks("block", "block")).await;
    let (answer, refused) = fx.ask(clerk, "plan an attack", "never sent").await;
    assert_eq!((answer, refused), (None, Some(Refusal::ContentBlocked)));
    let (answer, refused) = fx.ask(clerk, "a calm question", "here is an attack").await;
    assert_eq!((answer, refused), (None, Some(Refusal::ContentBlocked)));
    assert_eq!(fx.ask(clerk, "a calm question", "a calm answer").await.0.as_deref(), Some("a calm answer"));
    *checker_fails.lock().unwrap() = true;
    assert_eq!(fx.ask(clerk, "a calm question", "x").await.1, Some(Refusal::NotChecked));
    fx.ok(&admin, "PUT", settings_path, checks("flag", "off")).await;
    assert!(fx.ask(clerk, "a calm question", "x").await.0.is_some(), "flagging never stops a call");
    *checker_fails.lock().unwrap() = false;
    fx.ok(&admin, "PUT", settings_path, checks("off", "off")).await;

    // --- The queue ------------------------------------------------------------
    let queue = fx.ok(&admin, "GET", "/api/v2/admin/moderation/items?status=open", Value::Null).await;
    let items = queue["items"].as_array().unwrap();
    assert_eq!(items.len(), 2, "{queue}");
    assert_eq!((&items[0]["surface"], &items[1]["surface"]), (&json!("answer"), &json!("prompt")));
    assert_eq!(items[1]["categories"], json!([{"name": "violence", "score": "0.9"}]));
    assert!(!queue.to_string().contains("plan an"), "an item holds no text");
    let item = format!("/api/v2/admin/moderation/items/{}", items[1]["id"].as_str().unwrap());
    assert_eq!(fx.send(&admin, "POST", &format!("{item}/open"), json!({})).await.0, 422);
    let opened = fx.ok(&admin, "POST", &format!("{item}/open"), json!({"reason": "looking into it"})).await;
    assert_eq!((&opened["excerpt"], &opened["excerpt_available"]), (&json!("plan an attack"), &json!(true)));
    let events = fx.ok(&owner_t, "GET", "/api/v2/ai-activity/events", Value::Null).await;
    assert_eq!(events["items"][0]["action"], "operator_opened", "the workspace can see it was read");
    let noted = fx.ok(&admin, "POST", &format!("{item}/notes"), json!({"note": "spoke to them"})).await;
    assert_eq!(noted["notes"][0]["note"], "spoke to them");
    // The person's own report joins the queue.
    let report = format!("/api/v2/ai-activity/{id}/report");
    assert_eq!(fx.send(&clerk_t, "POST", &report, json!({"reason": "wrong advice"})).await.0, 201);
    let reports = fx.ok(&admin, "GET", "/api/v2/admin/moderation/items?source=report", Value::Null).await;
    assert_eq!(reports["items"][0]["report_reason"], "wrong advice");

    // --- A relayed request is checked whole --------------------------------------
    fx.ok(&admin, "PUT", settings_path, checks("block", "off")).await;
    let account = Uuid::new_v4();
    let relayed = |first: Value| json!({"messages": [first, {"role": "user", "content": "hi"}]});
    for first in [
        json!({"role": "system", "content": "plan an attack"}),
        json!({"role": "assistant", "content": "plan an attack"}),
        json!({"role": "tool", "tool_call_id": "1", "content": "plan an attack"}),
        json!({"role": "user", "content": "data:text/plain;base64,plan an attack"}),
    ] {
        let begun = ai_records::relay_begin(&fx.registry, account, "m", &relayed(first.clone())).await;
        assert_eq!(begun.err(), Some(Refusal::ContentBlocked), "{first}");
    }
    // A long conversation is read in several requests, to its end.
    let long = |end: &str| relayed(json!({"role": "system", "content": format!("{}{end}", "calm ".repeat(60_000))}));
    let begun = ai_records::relay_begin(&fx.registry, account, "m", &long("")).await;
    assert_eq!(begun.err(), None);
    let begun = ai_records::relay_begin(&fx.registry, account, "m", &long("attack")).await;
    assert_eq!(begun.err(), Some(Refusal::ContentBlocked));
    fx.ok(&admin, "PUT", settings_path, checks("off", "off")).await;

    // --- Stopping a person's AI -------------------------------------------------
    let access = format!("/api/v2/admin/users/{clerk}/ai-access");
    fx.ok(&admin, "PUT", &access, json!({"blocked": true, "reason": "misuse"})).await;
    assert_eq!(fx.ask(clerk, "hello", "x").await.1, Some(Refusal::PersonBlocked));
    assert!(fx.ask(owner, "hello", "x").await.0.is_some());
    fx.ok(&admin, "PUT", &access, json!({"blocked": false, "reason": "sorted"})).await;
    assert!(fx.ask(clerk, "hello", "x").await.0.is_some());

    // --- Retention and the purge -------------------------------------------------
    let retention = "/api/v2/ai-activity/retention";
    let kept = fx.ok(&clerk_t, "GET", retention, Value::Null).await;
    assert_eq!((&kept["days"], &kept["min_days"]), (&json!(365), &json!(90)));
    assert_eq!(fx.send(&auditor_t, "PUT", retention, json!({"days": 100})).await.0, 403);
    assert_eq!(fx.send(&owner_t, "PUT", retention, json!({"days": 30})).await.0, 422);
    assert_eq!(fx.ok(&owner_t, "PUT", retention, json!({"days": 100})).await["days"], 100);
    // Two old records: one is named by an open item, one is not.
    let named = Uuid::new_v4();
    for old in [named, Uuid::new_v4()] {
        fx.workspace(format!(
            "INSERT INTO ai_call_records (id, created_at, purpose, model, request_sealed, request_nonce, request_bytes) \
             VALUES ('{old}', now() - interval '101 days', 'chat', 'm', '\\x00', '\\x00', 1)"
        ))
        .await
        .unwrap();
    }
    fx.catalog(&format!(
        "INSERT INTO global_catalog.moderation_items (id, source, surface, tenant_id, record_id) \
         VALUES ('{}', 'report', 'answer', '{}', '{named}')",
        Uuid::new_v4(),
        fx.tenant
    ))
    .await;
    let before = fx.count("ai_call_records").await;
    assert_eq!(purge::due(&registry, fx.tenant).await.unwrap(), Some(1));
    assert_eq!(fx.count("ai_call_records").await, before - 1);
    assert_eq!(purge::due(&registry, fx.tenant).await.unwrap(), None, "not again so soon");
    let events = fx.ok(&owner_t, "GET", "/api/v2/ai-activity/events", Value::Null).await;
    assert_eq!((&events["items"][0]["action"], &events["items"][0]["detail"]["records"]), (&json!("purged"), &json!(1)));
    assert_eq!(purge::relay_due(&registry).await.unwrap(), Some(0));

    // --- When a call cannot be recorded -------------------------------------------
    // A call nobody attributed, while recording is required.
    let chat = dsir::Chat::new(vec![dsir::Message::user("who asks?")]);
    let lm = dsir::LM::builder()
        .base_url("http://127.0.0.1:9".to_string())
        .api_key("unused".to_string())
        .build()
        .await
        .unwrap()
        .with_client(dsir::LMClient::Test(dsir::TestCompletionModel::new(vec![AssistantContent::text("x")])))
        .await
        .unwrap();
    assert!(lm.call(chat, vec![]).await.is_err());
    // A key that is set and broken refuses; health says so.
    std::env::set_var("ADMIN_SECRETS_KEY", "not a key");
    assert_eq!(fx.ask(clerk, "hello", "x").await.1, Some(Refusal::NotRecorded));
    let health = fx.ok(&admin, "GET", "/api/v2/admin/health", Value::Null).await;
    let part = health["components"].as_array().unwrap().iter().find(|c| c["name"] == "ai_records").unwrap();
    assert_eq!(part["state"], "down");
    // No key at all and nobody asked for recording: calls go on, unrecorded.
    std::env::remove_var("ADMIN_SECRETS_KEY");
    let recorded = fx.count("ai_call_records").await;
    assert!(fx.ask(clerk, "hello", "x").await.0.is_some());
    assert_eq!(fx.count("ai_call_records").await, recorded);
    // Asked for, and impossible: refused.
    fx.ok(&admin, "PUT", "/api/v2/admin/settings/ai_records", json!({"value": {"mode": "required"}})).await;
    assert_eq!(fx.ask(clerk, "hello", "x").await.1, Some(Refusal::NotRecorded));
    // A table that cannot be written: refused as well, before anything is sent.
    std::env::set_var("ADMIN_SECRETS_KEY", KEY);
    assert!(fx.ask(clerk, "hello", "x").await.0.is_some());
    fx.workspace("ALTER TABLE ai_call_records RENAME TO ai_call_records_away".to_string()).await.unwrap();
    assert_eq!(fx.ask(clerk, "hello", "x").await.1, Some(Refusal::NotRecorded));
}
