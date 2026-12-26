//! Task 3 (unified workspaces): the metered AI relay, against real Postgres and
//! a stub upstream model served on a loopback port.
//!
//! The relay is the one place AI inference crosses to our servers for both
//! kinds of workspace. It checks the token, the balance, the model allowlist,
//! the token ceiling and per-account limits, forwards the call, settles the
//! credits, and records the request and the answer sealed under the account.
//! No text reaches the credit ledger.
//!
//! One test function: it sets process environment (dev auth, relay limits).

mod common;

use std::sync::{Arc, Mutex};

use axum::{extract::State, http::{Request, StatusCode}, routing::post, Json, Router};
use chrono::Utc;
use common::{create_database, settings_for, start_postgres};
use core_lib::copilot::metering;
use core_lib::db::DbRegistry;
use http_body_util::BodyExt;
use rust_decimal::Decimal;
use sea_orm::ConnectionTrait;
use serde_json::{json, Value};
use std::str::FromStr;
use tower::ServiceExt;
use uuid::Uuid;

const SECRET: &str = "relay-test-secret";
const MARKER: &str = "zebra-marker-7731";
const URI: &str = "/api/v2/relay/chat/completions";

type Seen = Arc<Mutex<Vec<Value>>>;

/// The stub upstream: records each request body, answers with fixed usage
/// (1000 prompt + 500 completion tokens), and is slow when `user` is "slow".
async fn stub_upstream() -> (String, Seen) {
    async fn complete(State(seen): State<Seen>, Json(body): Json<Value>) -> Json<Value> {
        let slow = body["messages"][0]["content"].as_str() == Some("slow one");
        if slow {
            tokio::time::sleep(std::time::Duration::from_millis(600)).await;
        }
        seen.lock().unwrap().push(body);
        Json(json!({
            "id": "stub-1",
            "choices": [{"index": 0, "message": {"role": "assistant", "content": "hello"}, "finish_reason": "stop"}],
            "usage": {"prompt_tokens": 1000, "completion_tokens": 500, "total_tokens": 1500}
        }))
    }
    let seen: Seen = Arc::default();
    let app = Router::new()
        .route("/chat/completions", post(complete))
        .with_state(seen.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (format!("http://{addr}"), seen)
}

fn token(subject: Uuid) -> String {
    jsonwebtoken::encode(
        &jsonwebtoken::Header::new(jsonwebtoken::Algorithm::HS256),
        &json!({"sub": subject.to_string(), "exp": Utc::now().timestamp() + 3_600}),
        &jsonwebtoken::EncodingKey::from_secret(SECRET.as_bytes()),
    )
    .unwrap()
}

async fn relay(router: &Router, bearer: Option<&str>, body: Value) -> (StatusCode, Value) {
    let mut request = Request::builder()
        .method("POST")
        .uri(URI)
        .header("content-type", "application/json");
    if let Some(bearer) = bearer {
        request = request.header("authorization", format!("Bearer {bearer}"));
    }
    let response = router
        .clone()
        .oneshot(request.body(axum::body::Body::from(body.to_string())).unwrap())
        .await
        .expect("responds");
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

fn chat(model: &str, text: &str) -> Value {
    json!({"model": model, "messages": [{"role": "user", "content": text}]})
}

#[tokio::test]
async fn relay_meters_limits_and_records_sealed() {
    if common::docker_tests_disabled() {
        eprintln!("Docker tests disabled via SKIP_DOCKER_TESTS");
        return;
    }
    let (upstream, seen) = stub_upstream().await;
    std::env::set_var("CORE_DEV_AUTH", "1");
    std::env::set_var(core_lib::auth::JWT_SIGNING_SECRET_ENV, SECRET);
    std::env::set_var("AI_CREDITS_SIGNUP_GRANT", "100");
    std::env::set_var("RELAY_UPSTREAM_BASE_URL", &upstream);
    std::env::set_var("RELAY_UPSTREAM_API_KEY", "stub-key");
    std::env::set_var("RELAY_MODEL_ALLOWLIST", "ledgermind-copilot");
    std::env::set_var("RELAY_MAX_TOKENS", "1000");
    std::env::set_var("RELAY_RATE_PER_MIN", "6");
    std::env::set_var("RELAY_CONCURRENCY", "2");
    std::env::set_var("RELAY_PROVIDER_CODE", "relay-test");
    std::env::set_var("ADMIN_SECRETS_KEY", "AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE=");

    let name = "relay";
    let (_container, base_url, host, port_raw) = start_postgres().await;
    let port: u16 = port_raw.parse().unwrap();
    let catalog_db = format!("{name}_global_catalog");
    let pool_db = format!("{name}_tenant_pool");
    create_database(&base_url, &catalog_db).await;
    create_database(&base_url, &pool_db).await;
    let settings = settings_for(&host, port, &catalog_db, &pool_db);
    let registry = Arc::new(DbRegistry::from_settings(&settings).await.expect("registry"));
    assert!(core_lib::db::bootstrap(&registry).await.unwrap().success);
    // Priced provider: 1 credit per 1k prompt tokens, 2 per 1k completion tokens.
    registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.ai_providers (id, code, kind, label, input_credits_per_1k, \
             output_credits_per_1k) VALUES ('{}', 'relay-test', 'openai', 'Relay', 1, 2)",
            Uuid::new_v4()
        ))
        .await
        .unwrap();
    let router = core_lib::app_router_with(Some(registry.clone()));

    let alice = Uuid::new_v4();
    let alice_token = token(alice);

    // rejects_without_token
    let (status, _) = relay(&router, None, chat("ledgermind-copilot", "hi")).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    // rejects_model_not_in_allowlist (counts as request 1 of 6 for alice)
    let (status, body) = relay(&router, Some(&alice_token), chat("gpt-expensive", "hi")).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert!(seen.lock().unwrap().is_empty(), "nothing reached the upstream");

    // settles_exact_credits_once (request 2): 1000/1k*1 + 500/1k*2 = 2 credits
    let (status, body) = relay(&router, Some(&alice_token), chat("ledgermind-copilot", &format!("tell me about {MARKER}"))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["choices"][0]["message"]["content"], "hello");
    assert_eq!(
        metering::balance(&registry, alice).await.unwrap(),
        Decimal::from_str("98").unwrap()
    );
    let rows = registry
        .catalog
        .query_all(sea_orm::Statement::from_string(
            sea_orm::DbBackend::Postgres,
            format!(
                "SELECT purpose, prompt_tokens, completion_tokens FROM global_catalog.ai_credit_ledger \
                 WHERE user_id = '{alice}' AND entry_kind = 'DEBIT'"
            ),
        ))
        .await
        .unwrap();
    assert_eq!(rows.len(), 1, "exactly one debit");
    assert_eq!(rows[0].try_get::<String>("", "purpose").unwrap(), "relay");
    assert_eq!(rows[0].try_get::<i64>("", "prompt_tokens").unwrap(), 1000);

    // records_the_call_sealed: one finished record, and the text is readable
    // only with the account's key.
    use core_lib::ai_records::{keys, store, Place};
    let place = Place::Account(alice);
    let filter = store::Filter { user_id: Some(alice), ..Default::default() };
    let mut records = store::at(&registry, place, move |tx| {
        Box::pin(async move { store::list_sealed(tx, place, &filter, 10, None).await })
    })
    .await
    .unwrap();
    assert_eq!(records.len(), 1, "a refused model name is not a call");
    let record = records.remove(0);
    assert_eq!((record.entry.status.as_str(), record.entry.prompt_tokens), ("ANSWERED", 1000));
    let key = keys::data_key(&registry, place, false).await.unwrap().unwrap();
    let opened = store::unseal(&key, place, record).unwrap();
    assert!(opened.request.to_string().contains(MARKER));
    assert_eq!(opened.answer.unwrap()["choices"][0]["message"]["content"], "hello");
    let in_the_clear = registry
        .catalog
        .query_one(sea_orm::Statement::from_string(
            sea_orm::DbBackend::Postgres,
            format!(
                "SELECT count(*)::bigint AS n FROM global_catalog.relay_call_records r \
                 WHERE position(convert_to('{MARKER}', 'UTF8') IN r.request_sealed) > 0"
            ),
        ))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(in_the_clear.try_get::<i64>("", "n").unwrap(), 0);

    // no_text_in_the_credit_ledger: the marker is in no ledger row.
    let leaks = registry
        .catalog
        .query_one(sea_orm::Statement::from_string(
            sea_orm::DbBackend::Postgres,
            format!(
                "SELECT count(*)::bigint AS n FROM global_catalog.ai_credit_ledger l \
                 WHERE l::text LIKE '%{MARKER}%' OR l::text LIKE '%hello%'"
            ),
        ))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(leaks.try_get::<i64>("", "n").unwrap(), 0);

    // clamps_max_tokens_to_the_ceiling (request 3) and fills it when absent (request 4)
    let mut over = chat("ledgermind-copilot", "x");
    over["max_tokens"] = json!(99_999);
    let (status, _) = relay(&router, Some(&alice_token), over).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = relay(&router, Some(&alice_token), chat("ledgermind-copilot", "y")).await;
    assert_eq!(status, StatusCode::OK);
    {
        let seen = seen.lock().unwrap();
        assert_eq!(seen[1]["max_tokens"], 1000);
        assert_eq!(seen[2]["max_tokens"], 1000);
    }

    // a body over the size cap is refused before anything is parsed or counted
    let big = json!({"model": "ledgermind-copilot", "messages": [{"role": "user", "content": "x".repeat(1_100_000)}]});
    let (status, body) = relay(&router, Some(&alice_token), big).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert!(body.to_string().contains("too large"), "{body}");

    // streaming is not offered (request 5)
    let mut streaming = chat("ledgermind-copilot", "z");
    streaming["stream"] = json!(true);
    let (status, _) = relay(&router, Some(&alice_token), streaming).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    // rate_limit_returns_429: the 6th request in the minute passes, the 7th is refused.
    let (status, _) = relay(&router, Some(&alice_token), chat("ledgermind-copilot", "six")).await;
    assert_eq!(status, StatusCode::OK);
    let (status, body) = relay(&router, Some(&alice_token), chat("ledgermind-copilot", "seven")).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "{body}");

    // forwards_only_allowlisted_fields_and_one_choice: the upstream never sees
    // `n`, provider extensions or unknown fields (a fresh person: no rate noise).
    let dave = Uuid::new_v4();
    let dave_token = token(dave);
    let mut greedy = chat("ledgermind-copilot", "greedy");
    greedy["n"] = json!(128);
    greedy["data_sources"] = json!([{"type": "azure_search"}]);
    greedy["user"] = json!("someone");
    greedy["temperature"] = json!(0.2);
    let (status, _) = relay(&router, Some(&dave_token), greedy).await;
    assert_eq!(status, StatusCode::OK);
    {
        let seen = seen.lock().unwrap();
        let last = seen.last().unwrap();
        assert_eq!(last["n"], 1);
        assert!(last.get("data_sources").is_none(), "{last}");
        assert!(last.get("user").is_none(), "{last}");
        assert_eq!(last["temperature"], 0.2);
        assert_eq!(last["messages"][0]["content"], "greedy");
    }

    // refuses_when_the_provider_is_not_priced: an unpriced relay would be free.
    std::env::set_var("RELAY_PROVIDER_CODE", "no-such-provider");
    let before = seen.lock().unwrap().len();
    let (status, body) = relay(&router, Some(&dave_token), chat("ledgermind-copilot", "free?")).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{body}");
    assert_eq!(body["error"]["code"], "relay_unconfigured");
    assert_eq!(seen.lock().unwrap().len(), before);
    std::env::set_var("RELAY_PROVIDER_CODE", "relay-test");

    // refuses_below_min_reserve: an out-of-credit account gets 402 and nothing is forwarded.
    let bob = Uuid::new_v4();
    metering::ensure_account(&registry, bob).await.unwrap();
    registry
        .catalog
        .execute_unprepared(&format!(
            "UPDATE global_catalog.ai_credit_accounts SET balance = 0 WHERE user_id = '{bob}'"
        ))
        .await
        .unwrap();
    let before = seen.lock().unwrap().len();
    let (status, body) = relay(&router, Some(&token(bob)), chat("ledgermind-copilot", "hi")).await;
    assert_eq!(status, StatusCode::PAYMENT_REQUIRED, "{body}");
    assert_eq!(seen.lock().unwrap().len(), before);

    // refuses_a_deactivated_account: an operator's deactivation stops the relay
    // at once, with credits in hand and a token that has not expired.
    let erin = Uuid::new_v4();
    registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.users (id, email, password_hash, first_name, last_name, \
             is_active) VALUES ('{erin}', '{erin}@external.invalid', '!external-auth', '', '', FALSE)"
        ))
        .await
        .unwrap();
    metering::ensure_account(&registry, erin).await.unwrap();
    let before = seen.lock().unwrap().len();
    let (status, body) = relay(&router, Some(&token(erin)), chat("ledgermind-copilot", "hi")).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(seen.lock().unwrap().len(), before, "nothing reached the upstream");
    registry
        .catalog
        .execute_unprepared(&format!(
            "UPDATE global_catalog.users SET is_active = TRUE WHERE id = '{erin}'"
        ))
        .await
        .unwrap();
    let (status, body) = relay(&router, Some(&token(erin)), chat("ledgermind-copilot", "hi")).await;
    assert_eq!(status, StatusCode::OK, "{body}");

    // parallel_calls_over_the_concurrency_limit_get_429: 3 slow calls at once, limit 2.
    let carol = Uuid::new_v4();
    let carol_token = token(carol);
    let slow = || chat("ledgermind-copilot", "slow one");
    let (a, b, c) = tokio::join!(
        relay(&router, Some(&carol_token), slow()),
        relay(&router, Some(&carol_token), slow()),
        relay(&router, Some(&carol_token), slow()),
    );
    let mut statuses = [a.0, b.0, c.0];
    statuses.sort();
    assert_eq!(
        statuses,
        [StatusCode::OK, StatusCode::OK, StatusCode::TOO_MANY_REQUESTS]
    );
}
