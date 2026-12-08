//! Database-backed tests for the desktop agent (ADR-0016): pairing, who is
//! offered machine tools, parking, approval, results, cancellation, expiry,
//! schedules and the local sign-in perimeter. A scripted model drives the run
//! loop; no network provider is called.
//!
//! These run against ANY reachable Postgres (no Docker needed), as in
//! `usable_core_db.rs`:
//!
//! ```text
//! LEDGERMIND_TEST_PG_HOST=localhost LEDGERMIND_TEST_PG_USER=postgres \
//! CARGO_INCREMENTAL=0 cargo test --test desktop_agent_db
//! ```
//!
//! With the host unset every test prints a notice and passes.

use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use core_lib::auth::TenantContext;
use core_lib::config::{DbTarget, Settings};
use core_lib::copilot::conversations::fanout::Fanout;
use core_lib::copilot::conversations::runner::{DeviceBinding, RunnerEngine, StartRunRequest};
use core_lib::copilot::conversations::store;
use core_lib::copilot::conversations::types::{Run, RunStatus};
use core_lib::copilot::devices::{self, calls, schedules, Device, DeviceError};
use core_lib::copilot::lm;
use core_lib::db::{provision_startup_pool_tenant, DbRegistry};
use core_lib::finance::authorization;
use core_lib::local::{launch::LocalAuth, LocalContext};
use rig::completion::AssistantContent;
use sea_orm::{ConnectionTrait, Database, DatabaseBackend, DatabaseConnection, Statement};
use sea_orm_migration::MigratorTrait;
use serde_json::{json, Value};
use tower::ServiceExt;
use uuid::Uuid;

const SECRET: &str = "desktop-agent-tests-signing-secret-0123456789";

struct World {
    admin: DatabaseConnection,
    name: String,
    registry: Arc<DbRegistry>,
    tenant_id: Uuid,
    schema: String,
}

impl World {
    async fn create() -> Option<World> {
        let Ok(host) = std::env::var("LEDGERMIND_TEST_PG_HOST") else {
            eprintln!("desktop_agent_db: LEDGERMIND_TEST_PG_HOST not set, skipping");
            return None;
        };
        std::env::set_var("JWT_SIGNING_SECRET", SECRET);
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
        let name = format!("lm_da_{}", &Uuid::new_v4().simple().to_string()[..12]);
        admin
            .execute_unprepared(&format!("CREATE DATABASE \"{name}\""))
            .await
            .expect("create the scratch database");
        let registry = DbRegistry::from_settings(&Settings {
            global_catalog: target(&name),
            tenant_pool: target(&name),
        })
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
        let tenant_id = Uuid::new_v4();
        let schema = format!("tenant_{}", &tenant_id.simple().to_string()[..10]);
        registry
            .catalog
            .execute_unprepared(&format!(
                "INSERT INTO global_catalog.tenants \
                 (id,name,tier,db_connection_string,target_schema_name) \
                 VALUES ('{tenant_id}','Desk','STARTUP_POOL',NULL,'{schema}')"
            ))
            .await
            .expect("tenant row");
        let provisioned = provision_startup_pool_tenant(&registry, tenant_id, &schema)
            .await
            .expect("provision");
        assert!(provisioned.success, "{provisioned:?}");
        Some(World {
            admin,
            name,
            registry: Arc::new(registry),
            tenant_id,
            schema,
        })
    }

    fn person(&self) -> TenantContext {
        TenantContext {
            user_id: Uuid::new_v4().to_string(),
            tenant_id: self.tenant_id.to_string(),
            schema_name: self.schema.clone(),
            scopes: vec!["ledger:read".into(), "copilot:write".into()],
        }
    }

    async fn sql(&self, statement: &str) {
        self.registry
            .tenant_pool
            .execute_unprepared(&statement.replace("{s}", &self.schema))
            .await
            .expect("statement");
    }

    async fn texts(&self, query: &str) -> Vec<String> {
        self.registry
            .tenant_pool
            .query_all(Statement::from_string(
                DatabaseBackend::Postgres,
                query.replace("{s}", &self.schema),
            ))
            .await
            .expect("query")
            .iter()
            .map(|row| row.try_get::<String>("", "v").expect("v"))
            .collect()
    }

    async fn finish(self) {
        let World {
            admin,
            name,
            registry,
            ..
        } = self;
        drop(registry);
        let _ = admin
            .execute_unprepared(&format!("DROP DATABASE IF EXISTS \"{name}\" WITH (FORCE)"))
            .await;
    }
}

/// A scripted model behind an engine whose provider can read images.
async fn engine(
    world: &World,
    script: Vec<AssistantContent>,
) -> (RunnerEngine, dsir::TestCompletionModel) {
    let model = dsir::TestCompletionModel::new(script);
    let handle = model.clone();
    let scripted = dsir::LM::builder()
        .base_url("http://127.0.0.1:9".to_string())
        .api_key("unused".to_string())
        .build()
        .await
        .expect("base lm")
        .with_client(dsir::LMClient::Test(model))
        .await
        .expect("scripted lm");
    let settings = lm::hosted_settings("http://127.0.0.1:9", "scripted", "unused").with_limits(
        None,
        None,
        lm::ProviderCapabilities {
            vision: Some(true),
            ..Default::default()
        },
    );
    let engine = RunnerEngine::new(Arc::clone(&world.registry), None, Fanout::default())
        .with_lm(scripted)
        .with_lm_settings(Arc::new(move || Some(settings.clone())));
    (engine, handle)
}

fn call(tool: &str, args: Value) -> AssistantContent {
    AssistantContent::tool_call(Uuid::new_v4().to_string(), tool, args)
}

fn request(message: &str) -> StartRunRequest {
    serde_json::from_value(json!({"message": message, "mode": "act"})).expect("request")
}

async fn paired(world: &World, person: &TenantContext) -> (Device, String) {
    devices::pair(&world.registry, person, "Test Mac", "macos")
        .await
        .expect("pair")
}

async fn start(
    world: &World,
    engine: &RunnerEngine,
    person: &TenantContext,
    device: Option<&Device>,
) -> Run {
    let conversation = store::create_conversation(&world.registry, person, None)
        .await
        .expect("conversation");
    let started = match device {
        Some(device) => {
            engine
                .start_device_run(
                    person,
                    conversation.id,
                    request("do the task"),
                    DeviceBinding {
                        device_id: device.id,
                        schedule_id: None,
                    },
                )
                .await
        }
        None => {
            engine
                .start_run(person, conversation.id, request("do the task"))
                .await
        }
    };
    settle(world, person, started.expect("start").id).await
}

/// Wait until the run is parked or finished.
async fn settle(world: &World, person: &TenantContext, run_id: Uuid) -> Run {
    for _ in 0..400 {
        let run = store::get_run(&world.registry, person, run_id)
            .await
            .expect("run");
        if !matches!(run.status, RunStatus::Queued | RunStatus::Running) {
            return run;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    panic!("run did not settle");
}

async fn open_call(world: &World, person: &TenantContext, device: &Device) -> calls::ClientCall {
    let mut open = calls::open_for_device(&world.registry, person, device.id)
        .await
        .expect("open calls");
    assert_eq!(open.len(), 1, "exactly one open call");
    open.remove(0)
}

async fn audit_kinds(world: &World) -> Vec<String> {
    world
        .texts(
            "SELECT action_kind AS v FROM {s}.ai_action_audit \
             WHERE capability = 'MACHINE' ORDER BY created_at, action_kind",
        )
        .await
}

#[tokio::test]
async fn pairing_proves_one_persons_unrevoked_device() {
    let Some(world) = World::create().await else {
        return;
    };
    let person = world.person();
    let other = world.person();
    let (device, token) = paired(&world, &person).await;
    let proof = format!("{}.{token}", device.id);
    let stored = world
        .texts("SELECT token_sha256::text AS v FROM {s}.ai_devices")
        .await;
    assert!(!stored[0].contains(&token), "only a digest is stored");

    assert!(devices::authenticate(&world.registry, &person, &proof)
        .await
        .is_ok());
    for (who, value) in [
        (&other, proof.clone()),
        (&person, format!("{}.{}", device.id, "0".repeat(64))),
        (&person, "nonsense".to_string()),
    ] {
        assert_eq!(
            devices::authenticate(&world.registry, who, &value)
                .await
                .err(),
            Some(DeviceError::Unauthorized)
        );
    }

    let updated = devices::set_permissions(
        &world.registry,
        &person,
        device.id,
        &["/Users/a/Books".to_string()],
        &["Example.com".to_string()],
    )
    .await
    .expect("permissions");
    assert_eq!(updated.allowed_sites, vec!["example.com"]);
    assert!(
        devices::set_permissions(&world.registry, &person, device.id, &["/".to_string()], &[])
            .await
            .is_err()
    );

    devices::revoke(&world.registry, &person, device.id)
        .await
        .expect("revoke");
    assert!(devices::authenticate(&world.registry, &person, &proof)
        .await
        .is_err());
    world.finish().await;
}

#[tokio::test]
async fn a_run_without_a_device_is_never_offered_machine_tools() {
    let Some(world) = World::create().await else {
        return;
    };
    let person = world.person();
    let (engine, model) = engine(
        &world,
        vec![
            call("machine_run_command", json!({"command": "id", "cwd": "/a"})),
            AssistantContent::text("I cannot do that here."),
        ],
    )
    .await;
    let run = start(&world, &engine, &person, None).await;
    assert_eq!(run.status, RunStatus::Completed);
    assert!(world
        .texts("SELECT tool AS v FROM {s}.ai_client_calls")
        .await
        .is_empty());
    assert_eq!(
        world
            .texts("SELECT status AS v FROM {s}.ai_tool_calls")
            .await,
        vec!["denied"]
    );
    let offered: Vec<String> = model
        .last_request()
        .expect("a model request")
        .tools
        .iter()
        .map(|t| t.name.clone())
        .collect();
    assert!(!offered.iter().any(|n| n.starts_with("machine_")));
    world.finish().await;
}

#[tokio::test]
async fn a_free_call_parks_on_the_device_and_resumes_with_its_result() {
    let Some(world) = World::create().await else {
        return;
    };
    let person = world.person();
    let (device, _) = paired(&world, &person).await;
    let (engine, model) = engine(
        &world,
        vec![
            call("machine_list_files", json!({"path": "/Users/a/Books"})),
            AssistantContent::text("Two files."),
        ],
    )
    .await;
    let run = start(&world, &engine, &person, Some(&device)).await;
    assert_eq!(run.status, RunStatus::ClientToolPending);
    assert_eq!(run.device_id, Some(device.id));
    let pending = open_call(&world, &person, &device).await;
    assert_eq!(
        (pending.approval.as_str(), pending.state.as_str()),
        ("free", "pending")
    );
    assert_eq!(audit_kinds(&world).await, vec!["CLIENT_TOOL_REQUESTED"]);

    // Another device cannot answer it.
    let (second, _) = paired(&world, &person).await;
    assert_eq!(
        engine
            .complete_client_call(&person, &second, pending.id, true, json!({}), None)
            .await,
        Err(DeviceError::NotFound)
    );

    engine
        .complete_client_call(
            &person,
            &device,
            pending.id,
            true,
            json!({"entries": ["a.csv", "b.xml"]}),
            None,
        )
        .await
        .expect("result");
    let run = settle(&world, &person, run.id).await;
    assert_eq!(run.status, RunStatus::Completed);
    let seen = format!("{:?}", model.last_request().expect("request").chat_history);
    assert!(seen.contains("a.csv"), "the model saw the result");

    // A second answer to the same call is refused.
    assert!(matches!(
        engine
            .complete_client_call(&person, &device, pending.id, true, json!({}), None)
            .await,
        Err(DeviceError::Conflict(_))
    ));
    world.finish().await;
}

#[tokio::test]
async fn a_changing_call_needs_the_persons_approval_first() {
    let Some(world) = World::create().await else {
        return;
    };
    let person = world.person();
    let (device, _) = paired(&world, &person).await;
    let (engine, _model) = engine(
        &world,
        vec![
            call(
                "machine_run_command",
                json!({"command": "ls", "cwd": "/Users/a/Books"}),
            ),
            AssistantContent::text("Done."),
        ],
    )
    .await;
    let run = start(&world, &engine, &person, Some(&device)).await;
    let pending = open_call(&world, &person, &device).await;
    assert_eq!(pending.approval, "ask");

    let early = engine
        .complete_client_call(
            &person,
            &device,
            pending.id,
            true,
            json!({"out": "x"}),
            None,
        )
        .await;
    assert!(matches!(early, Err(DeviceError::Conflict(_))), "{early:?}");
    assert_eq!(
        store::get_run(&world.registry, &person, run.id)
            .await
            .expect("run")
            .status,
        RunStatus::ClientToolPending
    );

    engine
        .decide_client_call(&person, &device, pending.id, true, json!({"command": "ls"}))
        .await
        .expect("approve");
    // Approval alone does not resume the run.
    assert_eq!(open_call(&world, &person, &device).await.state, "approved");
    assert!(matches!(
        engine
            .decide_client_call(&person, &device, pending.id, true, json!({}))
            .await,
        Err(DeviceError::Conflict(_))
    ));
    engine
        .complete_client_call(
            &person,
            &device,
            pending.id,
            true,
            json!({"out": "a"}),
            None,
        )
        .await
        .expect("result");
    assert_eq!(
        settle(&world, &person, run.id).await.status,
        RunStatus::Completed
    );
    let kinds = audit_kinds(&world).await;
    for expected in [
        "CLIENT_TOOL_REQUESTED",
        "CLIENT_TOOL_APPROVED",
        "CLIENT_TOOL_RESULT",
    ] {
        assert!(kinds.iter().any(|k| k == expected), "{expected}: {kinds:?}");
    }
    world.finish().await;
}

#[tokio::test]
async fn a_refusal_continues_the_run_without_doing_anything() {
    let Some(world) = World::create().await else {
        return;
    };
    let person = world.person();
    let (device, _) = paired(&world, &person).await;
    let (engine, model) = engine(
        &world,
        vec![
            call(
                "machine_write_file",
                json!({"path": "/Users/a/Books/x.txt", "content": "x"}),
            ),
            AssistantContent::text("Understood."),
        ],
    )
    .await;
    let run = start(&world, &engine, &person, Some(&device)).await;
    let pending = open_call(&world, &person, &device).await;
    engine
        .decide_client_call(&person, &device, pending.id, false, json!({}))
        .await
        .expect("deny");
    assert_eq!(
        settle(&world, &person, run.id).await.status,
        RunStatus::Completed
    );
    let seen = format!("{:?}", model.last_request().expect("request").chat_history);
    assert!(seen.contains("denied_by_person"));
    assert!(audit_kinds(&world)
        .await
        .iter()
        .any(|k| k == "CLIENT_TOOL_DENIED"));
    world.finish().await;
}

#[tokio::test]
async fn stopping_a_run_closes_its_call() {
    let Some(world) = World::create().await else {
        return;
    };
    let person = world.person();
    let (device, _) = paired(&world, &person).await;
    let (engine, _model) = engine(
        &world,
        vec![call(
            "machine_run_command",
            json!({"command": "sleep 60", "cwd": "/Users/a/Books"}),
        )],
    )
    .await;
    let run = start(&world, &engine, &person, Some(&device)).await;
    let pending = open_call(&world, &person, &device).await;
    engine.cancel_run(&person, run.id).await.expect("cancel");
    assert_eq!(
        settle(&world, &person, run.id).await.status,
        RunStatus::Cancelled
    );
    let state = calls::get(&world.registry, &person, device.id, pending.id)
        .await
        .expect("get")
        .expect("call");
    assert_eq!(state.state, "cancelled");
    assert!(matches!(
        engine
            .decide_client_call(&person, &device, pending.id, true, json!({}))
            .await,
        Err(DeviceError::Conflict(_))
    ));
    world.finish().await;
}

#[tokio::test]
async fn an_unanswered_call_expires_and_says_what_is_known() {
    let Some(world) = World::create().await else {
        return;
    };
    for (approve, expected) in [(false, "no_response"), (true, "outcome_unknown")] {
        let person = world.person();
        let (device, _) = paired(&world, &person).await;
        let (engine, model) = engine(
            &world,
            vec![
                call(
                    "machine_run_command",
                    json!({"command": "ls", "cwd": "/Users/a/Books"}),
                ),
                AssistantContent::text("Noted."),
            ],
        )
        .await;
        let run = start(&world, &engine, &person, Some(&device)).await;
        let pending = open_call(&world, &person, &device).await;
        if approve {
            engine
                .decide_client_call(&person, &device, pending.id, true, json!({}))
                .await
                .expect("approve");
        }
        world
            .sql(&format!(
                "UPDATE {{s}}.ai_client_calls SET expires_at = NOW() - INTERVAL '1 minute' \
                 WHERE id = '{}'",
                pending.id
            ))
            .await;
        // The first sweep expires it; the resume waits out the settle window.
        engine.sweep_client_calls(&person).await.expect("sweep");
        world
            .sql("UPDATE {s}.ai_client_calls SET updated_at = NOW() - INTERVAL '1 minute'")
            .await;
        engine.sweep_client_calls(&person).await.expect("sweep");
        assert_eq!(
            settle(&world, &person, run.id).await.status,
            RunStatus::Completed
        );
        let seen = format!("{:?}", model.last_request().expect("request").chat_history);
        assert!(seen.contains(expected), "{expected}");
    }
    world.finish().await;
}

#[tokio::test]
async fn a_screenshot_is_approved_once_per_run_and_shown_to_the_model() {
    let Some(world) = World::create().await else {
        return;
    };
    let person = world.person();
    let (device, _) = paired(&world, &person).await;
    let (engine, model) = engine(
        &world,
        vec![
            call("machine_computer", json!({"action": "screenshot"})),
            call("machine_computer", json!({"action": "screenshot"})),
            AssistantContent::text("I see it."),
        ],
    )
    .await;
    let run = start(&world, &engine, &person, Some(&device)).await;
    let first = open_call(&world, &person, &device).await;
    assert_eq!(first.approval, "ask");
    engine
        .decide_client_call(&person, &device, first.id, true, json!({}))
        .await
        .expect("approve");
    let png = calls::Image {
        bytes: vec![0x89, b'P', b'N', b'G'],
        media_type: "image/png".into(),
    };
    engine
        .complete_client_call(
            &person,
            &device,
            first.id,
            true,
            json!({"ok": true}),
            Some(png),
        )
        .await
        .expect("result");
    assert_eq!(
        settle(&world, &person, run.id).await.status,
        RunStatus::ClientToolPending
    );
    let second = open_call(&world, &person, &device).await;
    assert_eq!(
        second.approval, "free",
        "the screen grant lasts for the run"
    );
    let seen = format!("{:?}", model.last_request().expect("request").chat_history);
    assert!(
        seen.contains("Image"),
        "the screenshot was replayed as an image"
    );
    engine
        .complete_client_call(&person, &device, second.id, true, json!({"ok": true}), None)
        .await
        .expect("result");
    assert_eq!(
        settle(&world, &person, run.id).await.status,
        RunStatus::Completed
    );
    world.finish().await;
}

#[tokio::test]
async fn a_late_resume_never_answers_a_later_wait() {
    let Some(world) = World::create().await else {
        return;
    };
    let person = world.person();
    let (device, _) = paired(&world, &person).await;
    let (engine, _model) = engine(
        &world,
        vec![
            call("machine_list_files", json!({"path": "/Users/a/Books"})),
            call("machine_list_files", json!({"path": "/Users/a/Books/sub"})),
        ],
    )
    .await;
    let run = start(&world, &engine, &person, Some(&device)).await;
    let first = open_call(&world, &person, &device).await;
    engine
        .complete_client_call(&person, &device, first.id, true, json!({}), None)
        .await
        .expect("first answer");
    assert_eq!(
        settle(&world, &person, run.id).await.status,
        RunStatus::ClientToolPending
    );
    let stale = store::resume_run_with_client_result(
        &world.registry,
        &person,
        run.id,
        first.id,
        first.conversation_id,
        store::NewMessage {
            run_id: Some(run.id),
            role: "tool",
            content: json!({"type": "tool_result", "result": {}}),
            context_refs: json!([]),
            attachment_ids: json!([]),
            model_id: None,
        },
    )
    .await
    .expect("stale resume");
    assert!(matches!(stale, store::ResumeOutcome::Terminal));
    assert_eq!(
        store::get_run(&world.registry, &person, run.id)
            .await
            .expect("run")
            .status,
        RunStatus::ClientToolPending
    );
    // A picture from a call that is not a screen capture is dropped.
    let second = open_call(&world, &person, &device).await;
    engine
        .complete_client_call(
            &person,
            &device,
            second.id,
            true,
            json!({}),
            Some(calls::Image {
                bytes: vec![1, 2, 3],
                media_type: "image/png".into(),
            }),
        )
        .await
        .expect("second answer");
    assert!(calls::latest_image(&world.registry, &person, run.id)
        .await
        .expect("image")
        .is_none());
    world.finish().await;
}

#[tokio::test]
async fn only_an_approval_creates_a_schedule_and_it_starts_once() {
    let Some(world) = World::create().await else {
        return;
    };
    let person = world.person();
    let (device, _) = paired(&world, &person).await;
    let draft = json!({"name": "Daily export", "instruction": "Check the export folder",
                       "hour_utc": 4, "minute_utc": 30, "weekdays": [1, 2, 3, 4, 5, 6, 7]});
    let (engine, model) = engine(
        &world,
        vec![
            call("machine_draft_schedule", draft.clone()),
            AssistantContent::text("Drafted."),
        ],
    )
    .await;
    let run = start(&world, &engine, &person, Some(&device)).await;
    let pending = open_call(&world, &person, &device).await;
    assert!(schedules::list(&world.registry, &person, device.id)
        .await
        .expect("list")
        .is_empty());

    engine
        .decide_client_call(&person, &device, pending.id, true, json!({}))
        .await
        .expect("activate");
    settle(&world, &person, run.id).await;
    let listed = schedules::list(&world.registry, &person, device.id)
        .await
        .expect("list");
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].state, "ACTIVE");

    world
        .sql("UPDATE {s}.ai_device_schedules SET next_due_at = NOW() - INTERVAL '1 minute'")
        .await;
    // The scheduled run cannot draft a further schedule.
    model.push_response(call("machine_draft_schedule", draft));
    model.push_response(AssistantContent::text("Cannot schedule from here."));
    let started = schedules::dispatch_due(&engine, &world.registry, &person, chrono::Utc::now())
        .await
        .expect("dispatch");
    assert_eq!(started, 1);
    assert_eq!(
        schedules::dispatch_due(&engine, &world.registry, &person, chrono::Utc::now())
            .await
            .expect("dispatch"),
        0,
        "the slot was claimed"
    );
    let run_id = schedules::list(&world.registry, &person, device.id)
        .await
        .expect("list")[0]
        .last_run_id
        .expect("a run");
    let scheduled = settle(&world, &person, run_id).await;
    assert_eq!(scheduled.status, RunStatus::Completed);
    assert_eq!(scheduled.device_schedule_id, Some(listed[0].id));
    assert_eq!(
        schedules::list(&world.registry, &person, device.id)
            .await
            .expect("list")
            .len(),
        1
    );

    let paused = schedules::set_active(&world.registry, &person, device.id, listed[0].id, false)
        .await
        .expect("pause");
    assert_eq!(paused.state, "PAUSED");
    schedules::delete(&world.registry, &person, device.id, listed[0].id)
        .await
        .expect("delete");
    world.finish().await;
}

fn local_context(world: &World, auth: LocalAuth, data_dir: &std::path::Path) -> LocalContext {
    LocalContext {
        data_dir: data_dir.to_path_buf(),
        web_dir: None,
        port: 0,
        tenant_id: world.tenant_id.to_string(),
        schema_name: world.schema.clone(),
        tenant_label: "t".into(),
        user_id: Uuid::new_v4().to_string(),
        scopes: core_lib::local::local_scopes(),
        issuer: "local".into(),
        media_root: data_dir.join("media"),
        auth,
    }
}

async fn send(
    app: &axum::Router,
    method: &str,
    path: &str,
    headers: &[(&str, String)],
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut request = Request::builder().method(method).uri(path);
    for (name, value) in headers {
        request = request.header(*name, value);
    }
    let body = match body {
        Some(value) => {
            request = request.header("content-type", "application/json");
            Body::from(value.to_string())
        }
        None => Body::empty(),
    };
    let response = app
        .clone()
        .oneshot(request.body(body).expect("request"))
        .await
        .expect("response");
    let status = response.status();
    let bytes = http_body_util::BodyExt::collect(response.into_body())
        .await
        .expect("body")
        .to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

#[tokio::test]
async fn the_local_perimeter_needs_the_launch_secret_and_a_device_proof() {
    let Some(world) = World::create().await else {
        return;
    };
    let data_dir = std::env::temp_dir().join(format!("lm-da-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&data_dir).expect("data dir");
    let launch = "a".repeat(64);
    let auth = LocalAuth::new(Some(&launch)).expect("auth");
    let context = local_context(&world, auth.clone(), &data_dir);
    let app = core_lib::app_router_local(Some(Arc::clone(&world.registry)), Arc::new(context));

    let header = |name: &'static str, value: &str| (name, value.to_string());
    let secret_header = header("x-ledgermind-launch", &launch);
    let session = "/api/v1/local/session";
    let (status, _) = send(&app, "POST", session, &[], None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "no secret, no token");
    let wrong = [header("x-ledgermind-launch", &"b".repeat(64))];
    assert_eq!(
        send(&app, "POST", session, &wrong, None).await.0,
        StatusCode::UNAUTHORIZED
    );
    let rebound = [secret_header.clone(), header("host", "evil.example:8480")];
    assert_eq!(
        send(&app, "POST", session, &rebound, None).await.0,
        StatusCode::FORBIDDEN
    );
    let (status, body) = send(
        &app,
        "POST",
        session,
        std::slice::from_ref(&secret_header),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let bearer = header(
        "authorization",
        &format!("Bearer {}", body["token"].as_str().expect("token")),
    );

    // MCP: off until turned on, and its token opens /mcp only.
    let ping = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"});
    let (status, body) = send(
        &app,
        "POST",
        "/api/v1/local/mcp-session",
        std::slice::from_ref(&secret_header),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let mcp = header(
        "authorization",
        &format!("Bearer {}", body["token"].as_str().expect("token")),
    );
    assert_eq!(
        send(
            &app,
            "POST",
            "/mcp",
            std::slice::from_ref(&mcp),
            Some(ping.clone())
        )
        .await
        .0,
        StatusCode::UNAUTHORIZED,
        "MCP access is off"
    );
    let on = send(
        &app,
        "POST",
        "/api/v1/local/mcp-access",
        std::slice::from_ref(&bearer),
        Some(json!({"enabled": true})),
    )
    .await;
    assert_eq!(on.0, StatusCode::OK);
    assert_eq!(
        send(&app, "POST", "/mcp", std::slice::from_ref(&mcp), Some(ping))
            .await
            .0,
        StatusCode::OK
    );
    assert_eq!(
        send(
            &app,
            "GET",
            "/api/v1/copilot/devices",
            std::slice::from_ref(&mcp),
            None
        )
        .await
        .0,
        StatusCode::UNAUTHORIZED,
        "an MCP token is not a session"
    );
    assert_eq!(
        send(
            &app,
            "POST",
            "/api/v1/local/mcp-access",
            &[mcp],
            Some(json!({"enabled": true}))
        )
        .await
        .0,
        StatusCode::UNAUTHORIZED
    );

    // Device routes need the device proof, not just the session.
    let (status, body) = send(
        &app,
        "POST",
        "/api/v1/copilot/devices",
        std::slice::from_ref(&bearer),
        Some(json!({"name": "Mac", "platform": "macos"})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let proof = header(
        "x-ledgermind-device",
        &format!(
            "{}.{}",
            body["device"]["id"].as_str().expect("id"),
            body["token"].as_str().expect("token")
        ),
    );
    let calls_path = "/api/v1/copilot/device/calls";
    assert_eq!(
        send(&app, "GET", calls_path, std::slice::from_ref(&bearer), None)
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        send(&app, "GET", calls_path, &[bearer.clone(), proof], None)
            .await
            .0,
        StatusCode::OK
    );
    // A bad proof on a run start is refused, never silently dropped.
    let (status, body) = send(
        &app,
        "POST",
        "/api/v1/copilot/conversations",
        std::slice::from_ref(&bearer),
        Some(json!({})),
    )
    .await;
    assert!(status.is_success(), "{status} {body}");
    let conversation = body["conversation"]["id"].as_str().expect("conversation");
    let forged = header("x-ledgermind-device", "not-a-device.token");
    let (status, _) = send(
        &app,
        "POST",
        &format!("/api/v1/copilot/conversations/{conversation}/runs"),
        &[bearer, forged],
        Some(json!({"message": "hello", "mode": "act"})),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    std::fs::remove_dir_all(&data_dir).ok();
    world.finish().await;
}
