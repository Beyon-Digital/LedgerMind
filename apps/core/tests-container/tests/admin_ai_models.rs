//! The AI model catalogue, per-model prices and the credit settings, over the
//! real admin routes and a real Postgres: what a refresh changes, what
//! publishing serves, the price guards, append-only history, the access check,
//! the audit rows, and the rates a charge records.
//!
//! One test function: it sets process environment and binds the process-wide
//! model settings.

mod common;

use std::sync::{Arc, Mutex};

use axum::http::{Request, StatusCode};
use axum::{extract::State, routing::get, Json, Router};
use chrono::{Duration, Utc};
use common::{create_database, settings_for, start_postgres};
use core_lib::admin::crypto::SECRETS_KEY_ENV;
use core_lib::copilot::metering;
use core_lib::db::DbRegistry;
use http_body_util::BodyExt;
use sea_orm::{ConnectionTrait, DbBackend, Statement};
use serde_json::{json, Value};
use tower::ServiceExt;
use uuid::Uuid;

const SECRET: &str = "admin-ai-models-secret";
const BASE: &str = "/api/v2/admin";

/// The vendor's model list, changed by the test between refreshes.
type Listed = Arc<Mutex<Value>>;

async fn vendor() -> (String, Listed) {
    async fn models(State(listed): State<Listed>) -> Json<Value> {
        Json(listed.lock().unwrap().clone())
    }
    let listed: Listed = Arc::new(Mutex::new(json!({"data": []})));
    let app = Router::new()
        .route("/v1/models", get(models))
        .with_state(listed.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (format!("http://{addr}/v1"), listed)
}

fn list_of(ids: &[&str]) -> Value {
    json!({"object": "list", "data": ids.iter()
        .map(|id| json!({"id": id, "owned_by": "acme", "created": 1_750_000_000}))
        .collect::<Vec<_>>()})
}

fn token(subject: Uuid, scopes: &[&str]) -> String {
    jsonwebtoken::encode(
        &jsonwebtoken::Header::new(jsonwebtoken::Algorithm::HS256),
        &json!({"sub": subject.to_string(), "exp": Utc::now().timestamp() + 3_600, "scopes": scopes}),
        &jsonwebtoken::EncodingKey::from_secret(SECRET.as_bytes()),
    )
    .unwrap()
}

struct Fx {
    router: Router,
    registry: Arc<DbRegistry>,
    bearer: String,
}

impl Fx {
    async fn as_bearer(&self, bearer: &str, method: &str, path: &str, body: Value) -> (StatusCode, Value) {
        let response = self
            .router
            .clone()
            .oneshot(
                Request::builder()
                    .method(method)
                    .uri(format!("{BASE}{path}"))
                    .header("content-type", "application/json")
                    .header("authorization", format!("Bearer {bearer}"))
                    .body(axum::body::Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .expect("responds");
        let status = response.status();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }

    async fn send(&self, method: &str, path: &str, body: Value) -> (StatusCode, Value) {
        self.as_bearer(&self.bearer, method, path, body).await
    }

    async fn ok(&self, method: &str, path: &str, body: Value) -> Value {
        let (status, answer) = self.send(method, path, body).await;
        assert!(status.is_success(), "{method} {path}: {status} {answer}");
        answer
    }

    /// Expect a refusal with this status and code; returns the error object.
    async fn refused(&self, method: &str, path: &str, body: Value, status: u16, code: &str) -> Value {
        let (got, answer) = self.send(method, path, body).await;
        assert_eq!(
            (got.as_u16(), answer["error"]["code"].as_str()),
            (status, Some(code)),
            "{method} {path}: {answer}"
        );
        answer["error"].clone()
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

    async fn audits(&self, action: &str) -> i64 {
        self.text(&format!(
            "SELECT COUNT(*)::text FROM global_catalog.admin_audit_log WHERE action = '{action}'"
        ))
        .await
        .parse()
        .unwrap()
    }

    async fn served(&self, provider: &str) -> String {
        self.text(&format!(
            "SELECT array_to_string(model_ids, ',') FROM global_catalog.ai_providers \
             WHERE id = '{provider}'"
        ))
        .await
    }

    /// The catalogue row of `model` as the list route shows it.
    async fn model(&self, provider: &str, model: &str) -> Value {
        let list = self
            .ok("GET", &format!("/ai/providers/{provider}/models"), json!({}))
            .await;
        list["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["model_id"] == model)
            .unwrap_or_else(|| panic!("{model} is not in {list}"))
            .clone()
    }
}

fn credits(entry: &metering::LedgerEntry) -> String {
    metering::format_credits(&entry.amount)
}

#[tokio::test]
async fn operators_manage_models_prices_and_credit_settings() {
    if common::docker_tests_disabled() {
        eprintln!("Docker tests disabled via SKIP_DOCKER_TESTS");
        return;
    }
    let (endpoint, listed) = vendor().await;
    std::env::set_var("CORE_DEV_AUTH", "1");
    std::env::set_var(core_lib::auth::JWT_SIGNING_SECRET_ENV, SECRET);
    std::env::set_var("AI_CREDITS_SIGNUP_GRANT", "100");
    std::env::set_var(SECRETS_KEY_ENV, "AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE=");

    let (_container, base_url, host, port_raw) = start_postgres().await;
    let port: u16 = port_raw.parse().unwrap();
    create_database(&base_url, "aim_global_catalog").await;
    create_database(&base_url, "aim_tenant_pool").await;
    let settings = settings_for(&host, port, "aim_global_catalog", "aim_tenant_pool");
    let registry = Arc::new(DbRegistry::from_settings(&settings).await.expect("registry"));
    assert!(core_lib::db::bootstrap(&registry).await.unwrap().success);
    let admin = Uuid::new_v4();
    registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.users (id,email,password_hash,first_name,last_name) \
             VALUES ('{admin}','{admin}@example.test','x','A','D'); \
             INSERT INTO global_catalog.platform_admins (user_id, granted_by) \
             VALUES ('{admin}', '{admin}')"
        ))
        .await
        .unwrap();
    let fx = Fx {
        router: core_lib::app_router_with(Some(registry.clone())),
        registry: registry.clone(),
        bearer: token(admin, &["platform:admin"]),
    };

    // --- A provider's listed models are its published catalogue -------------
    let provider = fx
        .ok(
            "POST",
            "/ai/providers",
            json!({"code": "acme", "kind": "openai", "label": "Acme", "endpoint": endpoint,
                   "api_key": "sk-acme-key", "model_ids": ["m-one"],
                   "input_credits_per_1k": "2", "output_credits_per_1k": "6",
                   "credit_multiplier": "1.5"}),
        )
        .await["id"]
        .as_str()
        .unwrap()
        .to_string();
    let models_path = format!("/ai/providers/{provider}/models");
    let one = fx.model(&provider, "m-one").await;
    assert_eq!((&one["published"], &one["is_default"]), (&json!(true), &json!(true)));
    assert_eq!((&one["source"], &one["price"]), (&json!("manual"), &Value::Null));
    let one_id = one["id"].as_str().unwrap().to_string();

    // --- Access: the scope AND the operator row -----------------------------
    let no_scope = token(admin, &["ledger:read"]);
    let not_admin = token(Uuid::new_v4(), &["platform:admin"]);
    for (method, path) in [
        ("GET", models_path.clone()),
        ("POST", models_path.clone()),
        ("POST", format!("{models_path}/refresh")),
        ("PATCH", format!("/ai/models/{one_id}")),
        ("POST", format!("/ai/models/{one_id}/publish")),
        ("POST", format!("/ai/models/{one_id}/hide")),
        ("POST", format!("/ai/models/{one_id}/restore")),
        ("GET", format!("/ai/models/{one_id}/price")),
        ("GET", format!("/ai/models/{one_id}/prices")),
        ("POST", format!("/ai/models/{one_id}/prices")),
        ("PUT", "/settings/credits".to_string()),
    ] {
        for bearer in [&no_scope, &not_admin] {
            let (status, _) = fx.as_bearer(bearer, method, &path, json!({})).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{method} {path}");
        }
        let (status, _) = fx.as_bearer("nonsense", method, &path, json!({})).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{method} {path}");
    }

    // --- Refresh: add, see, retire, hold, restore ---------------------------
    *listed.lock().unwrap() = list_of(&["m-two", "m-three"]);
    let refreshed = fx.ok("POST", &format!("{models_path}/refresh"), json!({})).await;
    assert_eq!(refreshed["added"], json!(["m-three", "m-two"]));
    assert_eq!(refreshed["retired"], json!([]), "a hand-added model is not retired");
    let two = fx.model(&provider, "m-two").await;
    assert_eq!((&two["published"], &two["source"]), (&json!(false), &json!("discovery")));
    assert_eq!(two["owned_by"], "acme");
    let two_id = two["id"].as_str().unwrap().to_string();
    assert_eq!(fx.served(&provider).await, "m-one", "a refresh publishes nothing");

    fx.ok("POST", &format!("/ai/models/{two_id}/publish"), json!({})).await;
    assert_eq!(fx.served(&provider).await, "m-one,m-two");

    // A price on it, to prove the history outlives retirement.
    let two_prices = format!("/ai/models/{two_id}/prices");
    fx.ok(
        "POST",
        &two_prices,
        json!({"input_credits_per_1k": "4", "output_credits_per_1k": "8", "reason": "launch"}),
    )
    .await;

    *listed.lock().unwrap() = json!({"data": []});
    let empty = fx.ok("POST", &format!("{models_path}/refresh"), json!({})).await;
    assert_eq!((&empty["retired"], &empty["retire_skipped"]), (&json!([]), &json!("empty")));

    *listed.lock().unwrap() = list_of(&["m-three"]);
    let gone = fx.ok("POST", &format!("{models_path}/refresh"), json!({})).await;
    assert_eq!(gone["retired"], json!([{"model_id": "m-two", "was_published": true}]));
    assert_eq!(fx.served(&provider).await, "m-one", "a retired model is not served");
    let two = fx.model(&provider, "m-two").await;
    assert!(two["retired_at"].is_string());
    assert_eq!(two["price"]["input_credits_per_1k"], "4");
    fx.refused("POST", &format!("/ai/models/{two_id}/publish"), json!({}), 409, "MODEL_RETIRED")
        .await;
    // Nor through the provider form.
    fx.refused(
        "PATCH",
        &format!("/ai/providers/{provider}"),
        json!({"model_ids": ["m-one", "m-two"]}),
        409,
        "MODEL_RETIRED",
    )
    .await;
    let restored = fx.ok("POST", &format!("/ai/models/{two_id}/restore"), json!({})).await;
    assert_eq!((&restored["retired_at"], &restored["published"]), (&Value::Null, &json!(false)));

    // --- Publish, default, hide, edit ---------------------------------------
    let first = fx
        .ok("POST", &format!("/ai/models/{two_id}/publish"), json!({"make_default": true}))
        .await;
    assert_eq!(first["is_default"], true);
    assert_eq!(fx.served(&provider).await, "m-two,m-one");
    fx.ok("POST", &format!("/ai/models/{two_id}/hide"), json!({})).await;
    fx.refused(
        "POST",
        &format!("/ai/models/{one_id}/hide"),
        json!({}),
        409,
        "LAST_PUBLISHED_MODEL",
    )
    .await;
    let edited = fx
        .ok(
            "PATCH",
            &format!("/ai/models/{one_id}"),
            json!({"label": "Model One", "context_window": 128000, "max_output_tokens": 9000,
                   "capabilities": {"vision": true}}),
        )
        .await;
    assert_eq!((&edited["label"], &edited["context_window"]), (&json!("Model One"), &json!(128000)));
    fx.refused(
        "PATCH",
        &format!("/ai/models/{one_id}"),
        json!({"max_output_tokens": 200000}),
        422,
        "INVALID",
    )
    .await;
    let added = fx
        .ok("POST", &models_path, json!({"model_id": "vendor/hand:1", "publish": true}))
        .await;
    assert_eq!((&added["source"], &added["published"]), (&json!("manual"), &json!(true)));
    fx.refused("POST", &models_path, json!({"model_id": "vendor/hand:1"}), 409, "CONFLICT")
        .await;

    // --- Prices: fallback, guards, history ----------------------------------
    let prices = format!("/ai/models/{one_id}/prices");
    let price = format!("/ai/models/{one_id}/price");
    let current = fx.ok("GET", &price, json!({})).await;
    assert_eq!((&current["source"], &current["price"]), (&json!("provider"), &Value::Null));
    assert_eq!(current["effective"]["credit_multiplier"], "1.5");

    let user = Uuid::new_v4();
    let usage = |prompt: i64, completion: i64| metering::RunUsage {
        run_id: Uuid::new_v4(),
        user_id: user,
        tenant_id: None,
        conversation_id: None,
        purpose: metering::PURPOSE_CHAT,
        provider: Some("acme".to_string()),
        model: Some("m-one".to_string()),
        prompt_tokens: prompt,
        completion_tokens: completion,
    };
    // Before any price: (1.5 * 2 + 0.5 * 6) * 1.5 = 9, and no price row named.
    let before = Utc::now();
    let entry = metering::settle_run(&registry, &usage(1500, 500)).await.unwrap().unwrap();
    assert_eq!((credits(&entry).as_str(), entry.price_id), ("-9.000000", None));

    for (body, code) in [
        (json!({"input_credits_per_1k": "0", "output_credits_per_1k": "6", "reason": "x"}), "PRICE_NOT_POSITIVE"),
        (json!({"input_credits_per_1k": "3", "output_credits_per_1k": "-1", "reason": "x"}), "PRICE_NOT_POSITIVE"),
        (json!({"input_credits_per_1k": "3", "output_credits_per_1k": "9", "reason": "x",
                "effective_at": (Utc::now() - Duration::hours(1)).to_rfc3339()}), "PRICE_IN_PAST"),
        (json!({"input_credits_per_1k": 3, "output_credits_per_1k": "9", "reason": "x"}), "INVALID"),
        (json!({"input_credits_per_1k": "3", "output_credits_per_1k": "9", "reason": " "}), "INVALID"),
    ] {
        fx.refused("POST", &prices, body, 422, code).await;
    }
    // In force: 2 * 1.5 = 3 and 6 * 1.5 = 9. Output 13.5 is exactly +50%,
    // input 5 is more.
    let mut body = json!({"input_credits_per_1k": "5", "output_credits_per_1k": "13.5",
                          "cached_input_credits_per_1k": "3", "reason": "new contract",
                          "cost": {"currency": "USD", "input_per_1k": "0.0025"}});
    let held = fx
        .refused("POST", &prices, body.clone(), 409, "PRICE_CHANGE_NEEDS_CONFIRMATION")
        .await;
    assert_eq!(
        held["details"]["changes"],
        json!([{"rate": "input_credits_per_1k", "old": "3", "new": "5"}])
    );
    assert_eq!(held["details"]["compared_with"], "provider");
    assert_eq!(fx.audits("ai_model.price_set").await, 1, "a refusal is not a price");
    body["confirm_large_change"] = json!(true);
    let set = fx.ok("POST", &prices, body).await;
    assert_eq!((&set["confirmed_large_change"], &set["set_by"]), (&json!(true), &json!(admin.to_string())));
    assert_eq!(set["cost"]["input_per_1k"], "0.0025");

    // A scheduled price is not in force yet.
    let later = (Utc::now() + Duration::days(2)).to_rfc3339();
    fx.ok(
        "POST",
        &prices,
        json!({"input_credits_per_1k": "6", "output_credits_per_1k": "14",
               "cached_input_credits_per_1k": "3", "reason": "next", "effective_at": later}),
    )
    .await;
    let current = fx.ok("GET", &price, json!({})).await;
    assert_eq!((&current["source"], &current["price"]["id"]), (&json!("model"), &set["id"]));
    assert_eq!(current["scheduled"].as_array().unwrap().len(), 1);
    let history = fx.ok("GET", &prices, json!({})).await;
    assert_eq!(history["items"].as_array().unwrap().len(), 2);
    for sql in [
        "UPDATE global_catalog.ai_model_prices SET reason = 'rewritten'",
        "DELETE FROM global_catalog.ai_model_prices",
    ] {
        let error = registry.catalog.execute_unprepared(sql).await.unwrap_err();
        assert!(error.to_string().contains("append-only"), "{error}");
    }

    // --- Charging: the model's price, its cached rate, the snapshot ---------
    // 600 * 5 + 400 * 3 + 500 * 13.5 = 10950 / 1000
    let run = usage(1000, 500);
    let pricing = metering::Pricing {
        cached_prompt_tokens: 400,
        ..metering::Pricing::default()
    };
    let entry = metering::settle_run_priced(&registry, &run, &pricing).await.unwrap().unwrap();
    assert_eq!(credits(&entry), "-10.950000");
    assert_eq!(entry.price_id.map(|id| json!(id.to_string())), Some(set["id"].clone()));
    assert_eq!(entry.cached_prompt_tokens, 400);
    assert_eq!(entry.rate_cached_input, Some("3".parse().unwrap()));
    // A run that started before the price was set pays what was in force then.
    let earlier = metering::Pricing {
        at: Some(before),
        ..metering::Pricing::default()
    };
    let entry = metering::settle_run_priced(&registry, &usage(1500, 500), &earlier)
        .await
        .unwrap()
        .unwrap();
    assert_eq!((credits(&entry).as_str(), entry.price_id), ("-9.000000", None));
    // Late usage pays the rates its debit recorded, not today's.
    let late = metering::RunUsage { prompt_tokens: 2000, ..run.clone() };
    metering::settle_run_priced(&registry, &late, &pricing).await.unwrap();
    let charge = metering::run_charge(&registry, run.run_id).await.unwrap().unwrap();
    assert_eq!(metering::format_credits(&charge), "15.950000");

    // --- What the default provider advertises --------------------------------
    fx.ok("POST", &format!("/ai/providers/{provider}/set-default"), json!({})).await;
    let settings = core_lib::copilot::lm::effective_lm_settings().unwrap();
    let advertised = core_lib::copilot::lm::advertised_models(&settings);
    let ids: Vec<&str> = advertised.iter().map(|m| m["model_id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["m-one", "vendor/hand:1"]);
    assert_eq!((&advertised[0]["label"], &advertised[0]["vision"]), (&json!("Model One"), &json!(true)));
    assert_eq!((&advertised[0]["max_output_tokens"], &advertised[1]["vision"]), (&json!(9000), &json!(false)));
    // Publishing on the default provider is live in this process at once.
    fx.ok("POST", &format!("/ai/models/{two_id}/publish"), json!({})).await;
    let settings = core_lib::copilot::lm::effective_lm_settings().unwrap();
    assert!(core_lib::copilot::lm::model_offered(&settings, Some("m-two")));
    use core_lib::admin::models::{why_not_offered, NotOffered};
    assert_eq!(why_not_offered(&registry, "acme", "m-three").await, NotOffered::Hidden);
    assert_eq!(why_not_offered(&registry, "acme", "never").await, NotOffered::Unknown);

    // --- Credit settings apply without a restart ----------------------------
    let view = fx
        .ok(
            "PUT",
            "/settings/credits",
            json!({"value": {"signup_grant": "7.5", "min_reserve": "8"}}),
        )
        .await;
    assert_eq!(view["effective"]["signup_grant"], "7.500000");
    assert_eq!(view["effective"]["enforce"], true, "left to the environment");
    let fresh = Uuid::new_v4();
    let balance = metering::balance(&registry, fresh).await.unwrap();
    assert_eq!(metering::format_credits(&balance), "7.500000");
    let blocked = metering::preflight(&registry, fresh, None, Some("acme"), Some("m-one")).await;
    assert!(blocked.is_err(), "7.5 is below the reserve of 8");
    fx.ok("PUT", "/settings/credits", json!({"value": {"enforce": false}})).await;
    assert!(metering::preflight(&registry, fresh, None, Some("acme"), Some("m-one")).await.is_ok());
    fx.refused("PUT", "/settings/credits", json!({"value": {"signup_grant": 5}}), 422, "INVALID")
        .await;
    fx.ok("DELETE", "/settings/credits", json!({})).await;
    let grant = metering::credit_settings(&registry).await.signup_grant;
    assert_eq!(metering::format_credits(&grant), "100.000000", "the environment again");

    // --- One audit row per change, none for a refusal, never the key --------
    for (action, count) in [
        ("ai_model.create", 1),
        ("ai_model.refresh", 3),
        ("ai_model.update", 1),
        ("ai_model.publish", 3),
        ("ai_model.hide", 1),
        ("ai_model.restore", 1),
        ("ai_model.price_set", 3),
        ("setting.update", 2),
        ("setting.delete", 1),
    ] {
        assert_eq!(fx.audits(action).await, count, "{action}");
    }
    let leaked = fx
        .text(
            "SELECT COUNT(*)::text FROM global_catalog.admin_audit_log \
             WHERE payload::text LIKE '%sk-acme-key%'",
        )
        .await;
    assert_eq!(leaked, "0");

    // The history outlives the provider itself.
    fx.ok(
        "POST",
        "/ai/providers",
        json!({"code": "standby", "kind": "mock", "label": "Standby"}),
    )
    .await;
    let standby = fx
        .text("SELECT id::text FROM global_catalog.ai_providers WHERE code = 'standby'")
        .await;
    fx.ok("POST", &format!("/ai/providers/{standby}/set-default"), json!({})).await;
    fx.ok("DELETE", &format!("/ai/providers/{provider}"), json!({})).await;
    let kept = fx.text("SELECT COUNT(*)::text FROM global_catalog.ai_model_prices").await;
    assert_eq!(kept, "3");
}
