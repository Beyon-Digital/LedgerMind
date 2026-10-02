//! Copilot integration (Properties 20/21/22) against a live container:
//! gate routing + audit ordering, advisory-only ledger immutability, and
//! fail-closed parsing — the DB-backed halves of the Phase 8 properties.
//!
//! Scripted `TestCompletionModel`s are injected through the engine's module
//! factories, so no global dsir state is touched and the three tests stay
//! independent.

mod common;

use common::{create_database, settings_for, start_postgres};
use core_lib::auth::TenantContext;
use core_lib::copilot::engine::{CopilotEngine, ProposeReconciliationRequest, SuggestionRequest};
use core_lib::copilot::models::*;
use core_lib::copilot::{self, store};
use rig::completion::AssistantContent;
use sea_orm::{ConnectionTrait, DbBackend, Statement};
use std::sync::{Arc, Mutex};

const SECRET: &str = "copilot-integration-secret";

struct Fixture {
    _container: testcontainers::ContainerAsync<testcontainers_modules::postgres::Postgres>,
    registry: Arc<core_lib::db::DbRegistry>,
    tenant: uuid::Uuid,
    schema: String,
}

async fn setup(name: &'static str) -> Fixture {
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
    let bootstrap = core_lib::db::bootstrap(&registry).await.expect("bootstrap");
    assert!(bootstrap.success);

    let tenant = uuid::Uuid::new_v4();
    ConnectionTrait::execute_unprepared(
        &registry.catalog,
        &format!(
            "INSERT INTO global_catalog.tenants (id, name, tier, target_schema_name) \
             VALUES ('{tenant}', 'Copilot Tenant', 'STARTUP_POOL', '{name}_tenant')"
        ),
    )
    .await
    .unwrap();
    let provisioned =
        core_lib::db::provision_startup_pool_tenant(&registry, tenant, &format!("{name}_tenant"))
            .await
            .unwrap();
    assert!(provisioned.success);

    Fixture {
        _container,
        registry,
        tenant,
        schema: format!("{name}_tenant"),
    }
}

impl Fixture {
    fn ctx(&self, scopes: &[&str]) -> TenantContext {
        TenantContext {
            user_id: "11111111-1111-1111-1111-111111111111".to_string(),
            tenant_id: self.tenant.to_string(),
            schema_name: self.schema.clone(),
            scopes: scopes.iter().map(|s| s.to_string()).collect(),
        }
    }

    async fn count(&self, table: &str) -> i64 {
        let dedicated = self
            .registry
            .dedicated_tenant_pool_connection()
            .await
            .unwrap();
        let row = dedicated
            .query_one(Statement::from_string(
                DbBackend::Postgres,
                format!(
                    "SELECT count(*)::text AS n FROM \"{}\".{table}",
                    self.schema
                ),
            ))
            .await
            .unwrap()
            .expect("count row");
        row.try_get::<String>("", "n").unwrap().parse().unwrap()
    }

    /// Fingerprint of every ledger-mutation table (full content, not counts).
    async fn ledger_fingerprint(&self) -> Vec<String> {
        let dedicated = self
            .registry
            .dedicated_tenant_pool_connection()
            .await
            .unwrap();
        let mut out = Vec::new();
        for table in ["events", "chart_of_accounts", "projected_ledger_entries"] {
            let rows = dedicated
                .query_all(Statement::from_string(
                    DbBackend::Postgres,
                    format!(
                        "SELECT to_jsonb(t)::text AS j FROM \"{s}\".{table} t ORDER BY 1",
                        s = self.schema
                    ),
                ))
                .await
                .unwrap();
            for row in rows {
                out.push(row.try_get::<String>("", "j").unwrap());
            }
        }
        out
    }

    /// Engine whose capability modules consume one queued scripted response
    /// per LM call. LMs are pre-built (async) and handed out one-shot from
    /// slots so factory closures stay sync and single-call-per-operation holds.
    async fn engine_with_scripts(
        registry: &Arc<core_lib::db::DbRegistry>,
        suggestion: &[String],
        reconciliation: &[String],
        chat: Vec<Vec<String>>,
    ) -> CopilotEngine {
        let make_lm = |responses: &[String]| {
            let model = dsir::TestCompletionModel::new([]);
            for r in responses {
                model.push_response(AssistantContent::text(r.clone()));
            }
            let model_clone = model.clone();
            async move {
                // Case-1 dummy build (no env, no I/O), then Test client swap.
                let base = dsir::LM::builder()
                    .base_url("http://127.0.0.1:9".to_string())
                    .api_key("unused".to_string())
                    .build()
                    .await
                    .expect("dummy lm builds");
                base.with_client(dsir::LMClient::Test(model_clone))
                    .await
                    .expect("test client injects")
            }
        };

        // dsir's process-wide binding gates the engine's capability entry
        // points (`lm_bound()`); each module still consumes its own one-shot
        // scripted LM, so a throwaway global is never invoked.
        dsir::configure(make_lm(&[]).await, dsir::ChatAdapter);

        let sug_slot = Mutex::new(Some(make_lm(suggestion).await));
        let rec_slot = Mutex::new(Some(make_lm(reconciliation).await));
        // Chat turns would consume two responses each (action + extract);
        // the DB-backed properties here exercise suggestion/reconciliation.
        let _ = chat;

        CopilotEngine::with_factories(
            Arc::clone(registry),
            Box::new(move || {
                let lm = sug_slot
                    .lock()
                    .unwrap()
                    .take()
                    .expect("one suggestion call");
                core_lib::copilot::modules::SuggestionModule::with_lm(lm)
            }),
            Box::new(move || {
                let lm = rec_slot.lock().unwrap().take().expect("one reconcile call");
                core_lib::copilot::modules::ReconciliationModule::with_lm(lm)
            }),
            Box::new(core_lib::copilot::modules::ChatModule::new),
        )
    }
}

fn field_section(field: &str, value: &str) -> String {
    format!("[[ ## {field} ## ]]\n{value}\n\n")
}

fn suggest_script() -> Vec<String> {
    vec![format!(
        "{}{}{}[[ ## completed ## ]]",
        field_section("reasoning", "grounded"),
        field_section("suggested_account", "6000 Office Expenses"),
        field_section("rationale", "matches supplier history"),
    )]
}

fn recon_script(candidate_id: uuid::Uuid) -> Vec<String> {
    vec![format!(
        "{}{}{}[[ ## completed ## ]]",
        field_section("candidate_id", &candidate_id.to_string()),
        field_section("match_confidence", "0.8125"),
        field_section("rationale", "amount and vendor align"),
    )]
}

fn garbage_script() -> Vec<String> {
    vec!["I am a chatty model with no structured fields.".to_string()]
}

// ---------------------------------------------------------------------------
// Property 20 — accept flows ONLY via the gate; wrong scope denied + unaudited.
// Validates: Requirement 11.3
// ---------------------------------------------------------------------------

#[tokio::test]
async fn gate_routes_acceptance_and_denies_wrong_scope() {
    if std::env::var("SKIP_DOCKER_TESTS").is_ok() {
        eprintln!("Docker tests disabled via SKIP_DOCKER_TESTS");
        return;
    }
    let _guard = core_lib::tests_env_lock().await;
    std::env::set_var(core_lib::auth::JWT_SIGNING_SECRET_ENV, SECRET);

    let fx = setup("gate20").await;
    let ctx_full = fx.ctx(&["ledger:read", "ledger:write", "invoice:approve"]);
    let ctx_no_approve = fx.ctx(&["ledger:read", "ledger:write"]);

    // A pending proposal in the acting tenant's scope.
    let proposal = store::save_proposal(
        &fx.registry,
        &ctx_full,
        ReconciliationProposal {
            id: None,
            bank_transaction_id: uuid::Uuid::new_v4(),
            matched_system_entity_id: uuid::Uuid::new_v4(),
            match_confidence: rust_decimal::Decimal::from_str_exact("0.5000").unwrap(),
            proposed_amount: Some("120.0000".to_string()),
            outcome: STATUS_PENDING.to_string(),
            created_by_user_id: None,
            created_at: None,
        },
    )
    .await
    .unwrap();
    let proposal_id = proposal.id.unwrap();

    let engine = copilot::engine_for(Arc::clone(&fx.registry));

    // Wrong scope (invoice:approve absent) ⇒ DENIED: nothing submitted, no
    // COMMAND_SUBMITTED audit, no event, outcome untouched.
    let denied = engine
        .accept_reconciliation(&ctx_no_approve, proposal_id, "nope")
        .await
        .unwrap();
    assert!(denied.0.authorization_denied && !denied.0.submitted);
    assert!(denied.0.audit_id.is_none());
    assert_eq!(denied.1.outcome, STATUS_PENDING);
    assert_eq!(fx.count("ai_action_audit").await, 0);
    assert_eq!(fx.count("events").await, 0);

    // Correct scope ⇒ submitted through the native commit path: audit BEFORE
    // forward, event appended, proposal ACCEPTED.
    let (result, updated) = engine
        .accept_reconciliation(&ctx_full, proposal_id, "verified match")
        .await
        .unwrap();
    assert!(result.submitted);
    assert_eq!(result.status.as_ref().map(|s| s.success), Some(true));
    assert_eq!(updated.outcome, STATUS_ACCEPTED);
    assert_eq!(fx.count("ai_action_audit").await, 1);
    assert_eq!(fx.count("events").await, 1);

    // The audit row is COMMAND_SUBMITTED referencing the operation.
    let dedicated = fx
        .registry
        .dedicated_tenant_pool_connection()
        .await
        .unwrap();
    let audit_rows = dedicated
        .query_all(Statement::from_string(
            DbBackend::Postgres,
            format!(
                "SELECT action_kind, operation_ref FROM \"{}\".ai_action_audit",
                fx.schema
            ),
        ))
        .await
        .unwrap();
    assert_eq!(audit_rows.len(), 1);
    assert_eq!(
        audit_rows[0].try_get::<String>("", "action_kind").unwrap(),
        ACTION_KIND_COMMAND_SUBMITTED
    );
    assert_eq!(
        audit_rows[0]
            .try_get::<String>("", "operation_ref")
            .unwrap(),
        "overrideAiReconciliation"
    );
}

// ---------------------------------------------------------------------------
// Property 21 — producing suggestions/proposals leaves EVERY ledger table
// byte-identical (advisory-only).
// Validates: Requirements 11.1, 11.2
// ---------------------------------------------------------------------------

#[tokio::test]
async fn advisory_output_leaves_ledger_tables_byte_identical() {
    if std::env::var("SKIP_DOCKER_TESTS").is_ok() {
        eprintln!("Docker tests disabled via SKIP_DOCKER_TESTS");
        return;
    }
    let _guard = core_lib::tests_env_lock().await;
    std::env::set_var(core_lib::auth::JWT_SIGNING_SECRET_ENV, SECRET);

    let fx = setup("adv21").await;
    let ctx = fx.ctx(&["ledger:read"]);

    // Seed ledger state so any write would be observable in the fingerprint.
    let dedicated = fx
        .registry
        .dedicated_tenant_pool_connection()
        .await
        .unwrap();
    ConnectionTrait::execute_unprepared(
        &dedicated,
        &format!(
            r#"INSERT INTO "{}".chart_of_accounts
                 (account_number, account_name, account_type, current_balance)
               VALUES ('1000', 'Cash', 'ASSET', 42.0000)"#,
            fx.schema
        ),
    )
    .await
    .unwrap();

    let before = fx.ledger_fingerprint().await;

    let matched_entity = uuid::Uuid::new_v4();
    let engine = Fixture::engine_with_scripts(
        &fx.registry,
        &suggest_script(),
        &recon_script(matched_entity),
        vec![],
    )
    .await;

    let _suggestion = engine
        .suggest(
            &ctx,
            &SuggestionRequest {
                transaction_text: "office supplies run".to_string(),
                ..Default::default()
            },
            None,
        )
        .await
        .expect("scripted suggestion");

    let proposal = engine
        .propose_reconciliation(
            &ctx,
            &ProposeReconciliationRequest {
                bank_transaction_id: uuid::Uuid::new_v4(),
                bank_transaction: "ACME 120.00".to_string(),
                candidates: vec![(matched_entity, "Office supplies invoice".to_string())],
                proposed_amount: Some("120.0000".to_string()),
            },
            None,
        )
        .await
        .expect("scripted proposal");
    // The ranked candidate resolves by id — never positionally.
    assert_eq!(proposal.matched_system_entity_id, matched_entity);

    let after = fx.ledger_fingerprint().await;
    assert_eq!(before, after, "ledger tables must be byte-identical");

    // Advisory records DID land (the capabilities worked at all).
    assert_eq!(fx.count("ai_suggestions").await, 1);
    assert_eq!(fx.count("ai_reconciliation_proposals").await, 1);
    // PRODUCED audits precede outputs (two capabilities ⇒ two records).
    assert_eq!(fx.count("ai_action_audit").await, 2);
}

// ---------------------------------------------------------------------------
// Property 22 (fail-closed half) — malformed model output persists NOTHING.
// Validates: Requirements 11.4, 11.5
// ---------------------------------------------------------------------------

#[tokio::test]
async fn malformed_model_output_persists_nothing() {
    if std::env::var("SKIP_DOCKER_TESTS").is_ok() {
        eprintln!("Docker tests disabled via SKIP_DOCKER_TESTS");
        return;
    }
    let _guard = core_lib::tests_env_lock().await;
    std::env::set_var(core_lib::auth::JWT_SIGNING_SECRET_ENV, SECRET);

    let fx = setup("failclosed22").await;
    let ctx = fx.ctx(&["ledger:read"]);

    let engine = Fixture::engine_with_scripts(&fx.registry, &garbage_script(), &[], vec![]).await;

    let outcome = engine
        .suggest(
            &ctx,
            &SuggestionRequest {
                transaction_text: "anything".to_string(),
                ..Default::default()
            },
            None,
        )
        .await;

    // The parse failure propagates (fail closed)…
    assert!(outcome.is_err(), "malformed output must fail: {outcome:?}");

    // …and NOTHING persisted: no advisory record AND no PRODUCED audit
    // (audit-before-output ordering means a blocked action never audited).
    assert_eq!(fx.count("ai_suggestions").await, 0);
    assert_eq!(fx.count("ai_action_audit").await, 0);
}
