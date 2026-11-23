//! Task 24a (requirement 5.1): every run records the provider and model that
//! actually served it and its prompt/completion tokens, against real Postgres.
//!
//! One test function: the run accounting store calls (`add_usage`,
//! `record_run_effective`) and the 000166 migration share one fixture.

mod common;

use std::sync::Arc;

use common::{create_database, settings_for, start_postgres};
use core_lib::auth::TenantContext;
use core_lib::copilot::conversations::store::{self, NewRun, UsageDelta};
use core_lib::copilot::conversations::types::RunMode;
use core_lib::copilot::errors::CopilotStoreError;
use sea_orm::{ConnectionTrait, DbBackend, Statement};

const MIGRATION_SQL: &str =
    include_str!("../../migrations/tenant_template/src/m20261120_000166_ai_run_accounting.sql");

fn ctx(tenant: uuid::Uuid, schema: &str, user: &str) -> TenantContext {
    TenantContext {
        user_id: user.to_string(),
        tenant_id: tenant.to_string(),
        schema_name: schema.to_string(),
        scopes: vec!["copilot:write".to_string()],
    }
}

fn new_run(model_id: Option<&str>) -> NewRun {
    NewRun {
        mode: RunMode::Ask,
        provider_id: None,
        model_id: model_id.map(str::to_string),
        step_budget: 8,
        tool_call_budget: 8,
        token_budget: None,
        deadline: None,
        idempotency_key: None,
        profile: None,
    }
}

async fn scalar(conn: &impl ConnectionTrait, sql: String) -> String {
    conn.query_one(Statement::from_string(DbBackend::Postgres, sql))
        .await
        .unwrap()
        .expect("one row")
        .try_get::<String>("", "v")
        .unwrap()
}

#[tokio::test]
async fn runs_record_effective_provider_model_and_token_split() {
    if common::docker_tests_disabled() {
        eprintln!("Docker tests disabled via SKIP_DOCKER_TESTS");
        return;
    }
    let name = "ai_accountability";
    let (_container, base_url, host, port_raw) = start_postgres().await;
    let port: u16 = port_raw.parse().unwrap();
    let catalog_db = format!("{name}_global_catalog");
    let pool_db = format!("{name}_tenant_pool");
    create_database(&base_url, &catalog_db).await;
    create_database(&base_url, &pool_db).await;
    let settings = settings_for(&host, port, &catalog_db, &pool_db);
    let registry = Arc::new(
        core_lib::db::DbRegistry::from_settings(&settings)
            .await
            .expect("registry"),
    );
    assert!(core_lib::db::bootstrap(&registry).await.unwrap().success);
    let tenant = uuid::Uuid::new_v4();
    let schema = format!("{name}_tenant");
    registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.tenants (id, name, tier, target_schema_name) \
             VALUES ('{tenant}', 'Accounting Tenant', 'STARTUP_POOL', '{schema}')"
        ))
        .await
        .unwrap();
    assert!(
        core_lib::db::provision_startup_pool_tenant(&registry, tenant, &schema)
            .await
            .unwrap()
            .success
    );
    let owner = ctx(tenant, &schema, "11111111-1111-1111-1111-111111111111");
    let stranger = ctx(tenant, &schema, "22222222-2222-2222-2222-222222222222");

    // A fresh run starts with nothing recorded and zeroed counters.
    let convo = store::create_conversation(&registry, &owner, None)
        .await
        .unwrap();
    let auto = store::create_run(&registry, &owner, convo.id, new_run(None))
        .await
        .unwrap();
    assert_eq!(auto.effective_provider_id, None);
    assert_eq!(auto.effective_model_id, None);
    assert_eq!(
        (auto.tokens_used, auto.prompt_tokens, auto.completion_tokens),
        (0, 0, 0)
    );

    // add_usage accumulates all three counters and returns the new total.
    let total = store::add_usage(
        &registry,
        &owner,
        auto.id,
        UsageDelta {
            prompt: 100,
            completion: 20,
            total: 120,
        },
    )
    .await
    .unwrap();
    assert_eq!(total, 120);
    let total = store::add_usage(
        &registry,
        &owner,
        auto.id,
        UsageDelta::from_lm(&dsir::LmUsage {
            prompt_tokens: 7,
            completion_tokens: 5,
            total_tokens: 0,
        }),
    )
    .await
    .unwrap();
    assert_eq!(total, 132, "a missing total is charged prompt + completion");
    let run = store::get_run(&registry, &owner, auto.id).await.unwrap();
    assert_eq!(
        (run.tokens_used, run.prompt_tokens, run.completion_tokens),
        (132, 107, 25)
    );

    // Another person's run is not found, and nothing changes.
    let foreign_usage = store::add_usage(
        &registry,
        &stranger,
        auto.id,
        UsageDelta {
            prompt: 1,
            completion: 1,
            total: 2,
        },
    )
    .await;
    assert!(
        matches!(foreign_usage, Err(CopilotStoreError::NotFound(_))),
        "{foreign_usage:?}"
    );
    let foreign_record =
        store::record_run_effective(&registry, &stranger, auto.id, "intruder", Some("x")).await;
    assert!(
        matches!(foreign_record, Err(CopilotStoreError::NotFound(_))),
        "{foreign_record:?}"
    );
    let run = store::get_run(&registry, &owner, auto.id).await.unwrap();
    assert_eq!(run.tokens_used, 132);
    assert_eq!(run.effective_provider_id, None);

    // A missing run is not found either.
    let missing =
        store::record_run_effective(&registry, &owner, uuid::Uuid::new_v4(), "mock", None).await;
    assert!(matches!(missing, Err(CopilotStoreError::NotFound(_))));

    // First writer wins, per column: the provider lands before the model is
    // known; the model fills in later; nothing is ever overwritten.
    store::record_run_effective(&registry, &owner, auto.id, "platform-azure", None)
        .await
        .unwrap();
    let run = store::get_run(&registry, &owner, auto.id).await.unwrap();
    assert_eq!(run.effective_provider_id.as_deref(), Some("platform-azure"));
    assert_eq!(run.effective_model_id, None);
    store::record_run_effective(&registry, &owner, auto.id, "other", Some("gpt-4o"))
        .await
        .unwrap();
    store::record_run_effective(&registry, &owner, auto.id, "third", Some("gpt-4.1"))
        .await
        .unwrap();
    let run = store::get_run(&registry, &owner, auto.id).await.unwrap();
    assert_eq!(run.effective_provider_id.as_deref(), Some("platform-azure"));
    assert_eq!(run.effective_model_id.as_deref(), Some("gpt-4o"));

    // The selector is untouched: an auto run keeps model_id NULL, so a resume
    // still follows the current default instead of being pinned.
    assert_eq!(run.model_id, None);
    assert_eq!(run.provider_id, None);

    // A chosen selector is untouched too.
    let chosen = store::create_run(&registry, &owner, convo.id, new_run(Some("gpt-4o-mini")))
        .await
        .unwrap();
    store::record_run_effective(&registry, &owner, chosen.id, "none", None)
        .await
        .unwrap();
    let chosen = store::get_run(&registry, &owner, chosen.id).await.unwrap();
    assert_eq!(chosen.model_id.as_deref(), Some("gpt-4o-mini"));
    assert_eq!(chosen.effective_provider_id.as_deref(), Some("none"));
    assert_eq!(chosen.effective_model_id, None);

    // The migration is idempotent: applying it again changes nothing and
    // keeps the recorded values.
    let conn = registry.dedicated_tenant_pool_connection().await.unwrap();
    conn.execute_unprepared(&format!(
        "BEGIN; SET LOCAL search_path TO \"{schema}\", public; {MIGRATION_SQL} COMMIT;"
    ))
    .await
    .expect("re-applying the migration succeeds");
    let run = store::get_run(&registry, &owner, auto.id).await.unwrap();
    assert_eq!(
        (run.tokens_used, run.prompt_tokens, run.completion_tokens),
        (132, 107, 25)
    );
    assert_eq!(run.effective_model_id.as_deref(), Some("gpt-4o"));

    // Shape: widths match provider_id/model_id, counters are NOT NULL
    // DEFAULT 0, and both window indexes exist exactly once.
    let columns = scalar(
        &conn,
        format!(
            "SELECT string_agg(column_name || ':' || data_type || ':' || \
             COALESCE(character_maximum_length::text, '-') || ':' || is_nullable || ':' || \
             COALESCE(column_default, '-'), ',' ORDER BY column_name) AS v \
             FROM information_schema.columns WHERE table_schema = '{schema}' \
             AND table_name = 'ai_runs' AND column_name IN \
             ('effective_provider_id', 'effective_model_id', 'prompt_tokens', 'completion_tokens')"
        ),
    )
    .await;
    assert_eq!(
        columns,
        "completion_tokens:bigint:-:NO:0,\
         effective_model_id:character varying:127:YES:-,\
         effective_provider_id:character varying:63:YES:-,\
         prompt_tokens:bigint:-:NO:0"
    );
    let indexes = scalar(
        &conn,
        format!(
            "SELECT string_agg(indexname, ',' ORDER BY indexname) AS v FROM pg_indexes \
             WHERE schemaname = '{schema}' AND indexname IN \
             ('ix_ai_runs_started_at', 'ix_agent_eval_runs_created')"
        ),
    )
    .await;
    assert_eq!(indexes, "ix_agent_eval_runs_created,ix_ai_runs_started_at");
}
