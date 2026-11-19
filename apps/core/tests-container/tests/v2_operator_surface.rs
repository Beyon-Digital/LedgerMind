//! HC10-D — public-surface gap closure proofs on real PostgreSQL.
//!
//! The HC10-C coverage lane proved three reachability gaps; this file
//! closes them at the mounted router:
//!
//!   * `member_gate_denies_mutating_ops_but_status_and_list_read` —
//!     every newly mounted `migration.*` command is operator-gated
//!     (`migration:operate`); a FINANCE_MANAGER member is FORBIDDEN on
//!     each one, while `migration.status` and the `list_operations` read
//!     stay member-inspectable (service intent — no operator gate).
//!   * `operator_cutover_chain_through_public_routes` — the nine ops
//!     driven to real outcomes through `POST /commands/{op}` /
//!     `GET /reads/...`: open → backup → rehearse_restore → preflight →
//!     quiesce → expand → external_scan → (drained backfill) → verify →
//!     approve → activate → postcheck, with status/list read back.
//!   * `core_accounts_upsert_*` — the canonical chart-of-accounts write
//!     (RM-02 replacement): insert, conflict-update preserving omitted
//!     `is_active`, capability denial, ported validation denials, and
//!     byte-stable idempotency replay.

mod common;
mod finance_harness;

use std::sync::Arc;

use axum::http::Request;
use finance_harness::fixtures::{FinanceHarness, TenantFixture};
use http_body_util::BodyExt;
use sea_orm::{ConnectionTrait, Statement};
use serde_json::{json, Value};
use tower::ServiceExt;
use uuid::Uuid;

use core_lib::finance::commands::uow::Execution;
use core_lib::finance::migration::{self, digest, operation, types::OperationState};
use core_lib::finance::workflow::types::{ApprovalStepDecision, NewApproval};
use core_lib::finance::{authorization, context, identity, jobs, workflow};
use core_lib::workspaces::OWNER_SCOPES;

const SECRET: &str = "v2-operator-surface-secret";

fn mint(user: Uuid, tenant: &TenantFixture, scopes: &[&str]) -> String {
    jsonwebtoken::encode(
        &jsonwebtoken::Header::new(jsonwebtoken::Algorithm::HS256),
        &json!({
            "sub": user.to_string(),
            "exp": chrono::Utc::now().timestamp() + 86_400,
            "active_tenant_context": tenant.tenant_id.to_string(),
            "tenant_mappings": [{
                "tenant_id": tenant.tenant_id.to_string(),
                "schema_name": tenant.schema,
                "scopes": scopes,
            }],
        }),
        &jsonwebtoken::EncodingKey::from_secret(SECRET.as_bytes()),
    )
    .unwrap()
}

/// The migration operator's granted scopes — OWNER scopes plus the
/// operator-plane `migration:operate` (never part of OWNER_SCOPES).
fn operator_scopes() -> Vec<&'static str> {
    let mut s: Vec<&'static str> = OWNER_SCOPES.to_vec();
    s.push(migration::service::MIGRATION_OPERATOR_SCOPE);
    s
}

/// A member with the full posting capability set but no operator scope.
const MEMBER_SCOPES: &[&str] = &[
    "ledger:read",
    "ledger:write",
    "workspace:read",
    "invoice:approve",
];

/// A read-only member — resolves entity scope but holds no `journal:post`
/// capability (the capability `core.accounts.upsert` requires).
const READER_SCOPES: &[&str] = &["ledger:read", "workspace:read"];

struct Fx {
    harness: FinanceHarness,
    tenant: TenantFixture,
    router: axum::Router,
    /// OWNER_SCOPES + migration:operate.
    operator_token: String,
    operator: Uuid,
    /// MEMBER_SCOPES — posting-capable member, not an operator.
    member_token: String,
    member: Uuid,
    /// READER_SCOPES — member without `journal:post`.
    reader_token: String,
    entity_id: Uuid,
}

async fn request(
    router: &axum::Router,
    method: &str,
    uri: &str,
    token: Option<&str>,
    entity: Option<Uuid>,
    book: Option<Uuid>,
    body: Option<Value>,
) -> (axum::http::StatusCode, Value) {
    let mut b = Request::builder().method(method).uri(uri);
    if let Some(t) = token {
        b = b.header("authorization", format!("Bearer {t}"));
    }
    if let Some(e) = entity {
        b = b.header("x-entity-id", e.to_string());
    }
    if let Some(bk) = book {
        b = b.header("x-book-id", bk.to_string());
    }
    let req = b
        .header("content-type", "application/json")
        .body(axum::body::Body::from(
            body.map(|v| v.to_string()).unwrap_or_default(),
        ))
        .unwrap();
    let response = router.clone().oneshot(req).await.expect("responds");
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(json!({"raw": "non-json"})),
    )
}

/// POST /api/v2/finance/commands/{op} as the operator.
async fn cmd(fx: &Fx, op: &str, key: &str, payload: Value) -> (axum::http::StatusCode, Value) {
    request(
        &fx.router,
        "POST",
        &format!("/api/v2/finance/commands/{op}"),
        Some(&fx.operator_token),
        Some(fx.entity_id),
        None,
        Some(json!({ "idempotency_key": key, "payload": payload })),
    )
    .await
}

/// POST /api/v2/finance/commands/{op} as a member (no operator scope).
async fn cmd_member(
    fx: &Fx,
    op: &str,
    key: &str,
    payload: Value,
) -> (axum::http::StatusCode, Value) {
    request(
        &fx.router,
        "POST",
        &format!("/api/v2/finance/commands/{op}"),
        Some(&fx.member_token),
        Some(fx.entity_id),
        None,
        Some(json!({ "idempotency_key": key, "payload": payload })),
    )
    .await
}

/// POST a command as the read-only member (no journal:post).
async fn cmd_reader(
    fx: &Fx,
    op: &str,
    key: &str,
    payload: Value,
) -> (axum::http::StatusCode, Value) {
    request(
        &fx.router,
        "POST",
        &format!("/api/v2/finance/commands/{op}"),
        Some(&fx.reader_token),
        Some(fx.entity_id),
        None,
        Some(json!({ "idempotency_key": key, "payload": payload })),
    )
    .await
}

async fn get(fx: &Fx, uri: &str, token: &str) -> (axum::http::StatusCode, Value) {
    request(
        &fx.router,
        "GET",
        uri,
        Some(token),
        Some(fx.entity_id),
        None,
        None,
    )
    .await
}

fn assert_succeeded<'a>(op: &str, status: axum::http::StatusCode, body: &'a Value) -> &'a Value {
    assert_eq!(status, axum::http::StatusCode::OK, "{op} succeeded: {body}");
    let receipt = &body["receipt"];
    assert_eq!(receipt["operation"], op, "{body}");
    assert_eq!(receipt["state"], "SUCCEEDED", "{body}");
    receipt
}

fn assert_forbidden(op: &str, status: axum::http::StatusCode, body: &Value) {
    assert_eq!(
        status,
        axum::http::StatusCode::FORBIDDEN,
        "{op} denied: {body}"
    );
    assert_eq!(body["error"]["code"], "FORBIDDEN", "{body}");
    assert!(body["error"]["next_action"].is_string(), "{body}");
}

fn scopes_sql(scopes: &[&str]) -> String {
    format!(
        "ARRAY[{}]::text[]",
        scopes
            .iter()
            .map(|s| format!("'{s}'"))
            .collect::<Vec<_>>()
            .join(",")
    )
}

async fn catalog_insert_user(h: &FinanceHarness, user: Uuid) {
    h.registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.users (id,email,password_hash,first_name,last_name) \
             VALUES ('{user}','{user}@v2op.test','!external-auth','','') \
             ON CONFLICT (id) DO NOTHING"
        ))
        .await
        .unwrap();
}

async fn catalog_assign(h: &FinanceHarness, user: Uuid, tenant: Uuid, role: &str, scopes: &str) {
    h.registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.tenant_assignments \
             (user_id,tenant_id,assigned_role,granted_scopes) \
             VALUES ('{user}','{tenant}','{role}',{scopes})"
        ))
        .await
        .unwrap();
}

/// Fixture: pool tenant + P05 catalog + three principals (operator,
/// posting-capable member, read-only member) + mapped entity + primary
/// book + the canonical/migration DDL set + the seeded legacy stream the
/// migration ops need to reach PASS verdicts.
async fn fixture(label: &str) -> Option<Fx> {
    if common::docker_tests_disabled() {
        eprintln!("Docker tests disabled via SKIP_DOCKER_TESTS");
        return None;
    }
    let _guard = core_lib::tests_env_lock().await;
    std::env::set_var(core_lib::auth::JWT_SIGNING_SECRET_ENV, SECRET);

    let harness = FinanceHarness::boot(label).await?;
    let tenant = harness.pool_tenant(label).await;

    harness
        .registry
        .catalog
        .execute_unprepared(authorization::ddl::CATALOG_DDL)
        .await
        .expect("P05 catalog ddl");

    let pool = harness.pool_conn().await;
    pool.execute_unprepared(&format!(
        "INSERT INTO {} (base_currency,country,fiscal_year_start_month,business_type) \
         VALUES ('USD','US',1,'service')",
        tenant.table("workspace_preferences")
    ))
    .await
    .expect("workspace preferences seed");

    let operator = Uuid::new_v4();
    let member = Uuid::new_v4();
    let reader = Uuid::new_v4();
    for user in [operator, member, reader] {
        catalog_insert_user(&harness, user).await;
    }
    let operator_scope_list = operator_scopes();
    catalog_assign(
        &harness,
        operator,
        tenant.tenant_id,
        "COMPANY_OWNER",
        &scopes_sql(&operator_scope_list),
    )
    .await;
    catalog_assign(
        &harness,
        member,
        tenant.tenant_id,
        "FINANCE_MANAGER",
        &scopes_sql(MEMBER_SCOPES),
    )
    .await;
    catalog_assign(
        &harness,
        reader,
        tenant.tenant_id,
        "FINANCE_MANAGER",
        &scopes_sql(READER_SCOPES),
    )
    .await;

    let mapped = identity::map_existing_tenant(&harness.registry, tenant.tenant_id)
        .await
        .expect("map tenant");
    for (member_id, scopes) in [(member, MEMBER_SCOPES), (reader, READER_SCOPES)] {
        identity::grant_entity_membership(
            &harness.registry,
            operator,
            mapped.entity_id,
            member_id,
            "FINANCE_MANAGER",
            &scopes.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
        )
        .await
        .expect("grant member entity membership");
    }

    let ht = harness.begin_tx(&tenant).await;
    let _book = context::provision_primary_book(&ht.tx, mapped.entity_id, "GL", "General ledger")
        .await
        .expect("primary book");
    for (name, ddl) in [
        ("commands", core_lib::finance::commands::ddl::TENANT_DDL),
        ("jobs", core_lib::finance::jobs::ddl::JOBS_TENANT_DDL),
        ("evidence", core_lib::finance::evidence::ddl::TENANT_DDL),
        ("posting", core_lib::finance::posting::ddl::TENANT_DDL),
        (
            "workflow",
            core_lib::finance::workflow::ddl::WORKFLOW_TENANT_DDL,
        ),
        ("migration", migration::ddl::TENANT_DDL),
    ] {
        ht.exec(ddl)
            .await
            .unwrap_or_else(|e| panic!("{name} ddl applies: {e}"));
    }
    ht.commit().await.expect("fixture ddl commit");

    let router = axum::Router::new()
        .merge(core_lib::api::v2::v2_router())
        .with_state(core_lib::AppState {
            schema: Arc::new(core_lib::graphql::build_schema()),
            registry: Some(harness.registry.clone()),
            auth_verifier: None,
            media_backend: None,
            runner: None,
            local: None,
        });

    Some(Fx {
        harness,
        router,
        operator_token: mint(operator, &tenant, &operator_scope_list),
        operator,
        member_token: mint(member, &tenant, MEMBER_SCOPES),
        member,
        reader_token: mint(reader, &tenant, READER_SCOPES),
        tenant,
        entity_id: mapped.entity_id,
    })
}

/// Seeded legacy stream — the same fixture finance_migration uses so
/// preflight reaches NEEDS_REVIEW→accepted and verify reaches PASS
/// parity: three chart accounts, three balanced journal events with
/// matching projected rows, one header-only journal, one unsupported
/// event type.
async fn seed_legacy(fx: &Fx) {
    let pool = fx.harness.pool_conn().await;
    let mut accounts = Vec::new();
    for (number, name, kind) in [
        ("1000", "Cash", "ASSET"),
        ("2000", "Revenue", "REVENUE"),
        ("3000", "Suspense", "LIABILITY"),
    ] {
        let id = Uuid::new_v4();
        pool.execute_unprepared(&format!(
            "INSERT INTO {} (id, account_number, account_name, account_type, \
               current_balance, is_active) \
             VALUES ('{id}', '{number}', '{name}', '{kind}', 0.0000, TRUE)",
            fx.tenant.table("chart_of_accounts"),
        ))
        .await
        .expect("chart seed");
        accounts.push((id, number.to_string()));
    }
    for (id, number) in accounts.iter().take(2) {
        insert_event(
            fx,
            Uuid::new_v4(),
            *id,
            1,
            "ACCOUNT_UPSERT",
            json!({"account_number": number}),
        )
        .await;
    }
    for (idx, (value_date, amount, description)) in [
        ("2024-01-20", "100.0000", "inv-1"),
        ("2024-02-05", "250.5000", "inv-2"),
        ("2024-03-10", "75.2500", "inv-3"),
    ]
    .iter()
    .enumerate()
    {
        let event_id = Uuid::new_v4();
        let aggregate_id = Uuid::new_v4();
        insert_event(
            fx,
            event_id,
            aggregate_id,
            1,
            "BOOK_JOURNAL_ENTRY",
            json!({
                "value_date": value_date,
                "description": description,
                "lines": [
                    {"account_number": "1000", "debit_amount": amount, "credit_amount": "0.0000"},
                    {"account_number": "2000", "debit_amount": "0.0000", "credit_amount": amount},
                ],
            }),
        )
        .await;
        let journal_uuid = digest::journal_identity(&event_id);
        for (account_idx, (account_id, _)) in accounts.iter().take(2).enumerate() {
            let (debit, credit) = if account_idx == 0 {
                (*amount, "0.0000")
            } else {
                ("0.0000", *amount)
            };
            pool.execute_unprepared(&format!(
                "INSERT INTO {} (source_event_id, journal_entry_id, account_id, \
                   debit_amount, credit_amount, description, posted_at) \
                 VALUES ('{event_id}', '{journal_uuid}', '{account_id}', \
                   {debit}, {credit}, 'journal {idx}', '2024-01-15T10:00:00Z')",
                fx.tenant.table("projected_ledger_entries"),
            ))
            .await
            .expect("legacy projection seed");
        }
    }
    insert_event(
        fx,
        Uuid::new_v4(),
        Uuid::new_v4(),
        1,
        "BOOK_JOURNAL_ENTRY",
        json!({"value_date": "2024-03-15", "description": "header-only"}),
    )
    .await;
    insert_event(
        fx,
        Uuid::new_v4(),
        Uuid::new_v4(),
        1,
        "LEGACY_INVOICE_IMPORTED",
        json!({"number": "INV-99"}),
    )
    .await;
}

async fn insert_event(
    fx: &Fx,
    event_id: Uuid,
    aggregate_id: Uuid,
    version: i32,
    event_type: &str,
    data: Value,
) {
    let pool = fx.harness.pool_conn().await;
    pool.execute_unprepared(&format!(
        "INSERT INTO {} (event_id, aggregate_type, aggregate_id, version, \
           event_type, data, metadata, created_at) \
         VALUES ('{event_id}', 'journal_entry', '{aggregate_id}', {version}, \
           '{event_type}', '{}'::jsonb, '{{}}'::jsonb, '2024-01-15T10:00:00Z')",
        fx.tenant.table("events"),
        data.to_string().replace('\'', "''"),
    ))
    .await
    .expect("legacy event seed");
}

async fn read_op_state(fx: &Fx, operation_id: Uuid) -> OperationState {
    let ht = fx.harness.begin_tx(&fx.tenant).await;
    let op = operation::get(&ht.tx, operation_id)
        .await
        .expect("op read")
        .expect("op exists");
    ht.rollback().await.expect("rollback");
    op.state
}

/// Entity-scoped resolved context for direct fixture calls
/// (workflow approval request/decision, backfill driver) — same shape
/// the command handlers get from the router.
async fn ctx_for(fx: &Fx, user: Uuid) -> authorization::ResolvedExecutionContext {
    let scopes = if user == fx.operator {
        operator_scopes()
    } else {
        assert_eq!(
            user, fx.member,
            "direct context needs an explicit fixture actor"
        );
        MEMBER_SCOPES.to_vec()
    };
    let mut perimeter = fx.tenant.ctx(&user.to_string());
    perimeter.scopes = scopes.iter().map(|scope| scope.to_string()).collect();
    authorization::resolve_rest(
        &fx.harness.registry,
        &perimeter,
        &authorization::RequestSelection {
            entity_id: Some(fx.entity_id),
            book_id: None,
            correlation_id: None,
            causation_id: None,
        },
    )
    .await
    .expect("resolved ctx")
}

/// Claim and run chained `migration.backfill.batch` jobs until the
/// stream drains (the op stays `internal` — the worker dispatches it;
/// the test drives it directly).
async fn drain_backfill(fx: &Fx, operation_id: Uuid, max_rounds: usize) {
    let operator_ctx = ctx_for(fx, fx.operator).await;
    let spec = jobs::ClaimSpec {
        worker: "hc10d-driver".to_string(),
        limit: 4,
        lease_ms: 30_000,
        max_inflight: 8,
    };
    for _ in 0..max_rounds {
        let runs =
            migration::service::run_backfill_once(&fx.harness.registry, &operator_ctx, &spec)
                .await
                .expect("driver run");
        for run in &runs {
            if !run.succeeded {
                let err = run.error.as_ref().expect("failure carries an error");
                assert_eq!(err.code(), "FORBIDDEN", "unexpected batch failure: {err:?}");
                assert!(
                    err.reason().contains("batch_seq_stale"),
                    "unexpected batch failure reason: {err:?}"
                );
            }
        }
        if read_op_state(fx, operation_id).await == OperationState::Backfilled {
            return;
        }
    }
    panic!("backfill did not drain within {max_rounds} rounds");
}

// ---------------------------------------------------------------------------
// Member gate — every newly mounted migration.* command is operator-only;
// status + the list_operations read stay member-inspectable.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn member_gate_denies_mutating_ops_but_status_and_list_read() {
    let Some(fx) = fixture("hc10d-gate").await else {
        return;
    };
    let op_id = Uuid::new_v4();

    // Member cannot open an operation at all.
    let (status, body) = cmd_member(
        &fx,
        "migration.open",
        "m-open-1",
        json!({"migration_key": "denied", "batch_size": 10}),
    )
    .await;
    assert_forbidden("migration.open", status, &body);
    assert_eq!(
        body["error"]["reason"], "operator_capability_required",
        "{body}"
    );

    // Member is FORBIDDEN on every mutating route — the operator gate
    // runs before any row lookup, so a fresh uuid proves the gate.
    // (`approval_id` rides along harmlessly — activate/approve decode it
    // at the wire before the service gate runs.)
    let op_payload = json!({
        "operation_id": op_id.to_string(),
        "approval_id": Uuid::new_v4().to_string(),
    });
    for op in [
        "migration.backup",
        "migration.preflight",
        "migration.quiesce",
        "migration.rehearse_restore",
        "migration.expand",
        "migration.external_scan",
        "migration.verify",
        "migration.postcheck",
        "migration.approve",
        "migration.activate",
        "migration.rollback",
        "migration.resume",
    ] {
        let (status, body) = cmd_member(&fx, op, &format!("m-{op}"), op_payload.clone()).await;
        assert_forbidden(op, status, &body);
    }

    // Operator opens a real operation — members can then inspect it.
    let (status, body) = cmd(
        &fx,
        "migration.open",
        "o-open-1",
        json!({"migration_key": "gate-ok", "batch_size": 10}),
    )
    .await;
    let receipt = assert_succeeded("migration.open", status, &body);
    let operation_id = receipt["result"]["operation_id"]
        .as_str()
        .expect("operation_id");

    // status is member-inspectable — no operator gate, secrets-free.
    let (status, body) = request(
        &fx.router,
        "POST",
        "/api/v2/finance/commands/migration.status",
        Some(&fx.member_token),
        Some(fx.entity_id),
        None,
        Some(json!({
            "idempotency_key": "m-status-1",
            "payload": {"operation_id": operation_id}
        })),
    )
    .await;
    let receipt = assert_succeeded("migration.status", status, &body);
    assert!(receipt["result"].is_object(), "snapshot payload: {receipt}");

    // list_operations — the mounted read surface; member-readable.
    let (status, body) = get(
        &fx,
        "/api/v2/finance/reads/migration/list_operations",
        &fx.member_token,
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    let items = body["data"].as_array().expect("operations list");
    assert!(
        items
            .iter()
            .any(|o| o["operation_id"].as_str() == Some(operation_id)),
        "opened op listed: {body}"
    );

    // Unauthenticated → 401, never a passthrough.
    let (status, body) = request(
        &fx.router,
        "POST",
        "/api/v2/finance/commands/migration.status",
        None,
        Some(fx.entity_id),
        None,
        Some(json!({
            "idempotency_key": "anon-1",
            "payload": {"operation_id": operation_id}
        })),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::UNAUTHORIZED, "{body}");
    assert_eq!(body["error"]["code"], "UNAUTHENTICATED");
}

// ---------------------------------------------------------------------------
// Full operator chain — every new op driven to its real outcome through
// the public router.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn operator_cutover_chain_through_public_routes() {
    let Some(fx) = fixture("hc10d-chain").await else {
        return;
    };
    seed_legacy(&fx).await;

    // OPEN
    let (status, body) = cmd(
        &fx,
        "migration.open",
        "c-open",
        json!({"migration_key": "hc10d-cutover", "batch_size": 4}),
    )
    .await;
    let receipt = assert_succeeded("migration.open", status, &body);
    let operation_id: Uuid = receipt["result"]["operation_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    assert_eq!(receipt["result"]["created"], true);

    // BACKUP — a sealed manifest + set_id.
    let (status, body) = cmd(
        &fx,
        "migration.backup",
        "c-backup",
        json!({"operation_id": operation_id.to_string()}),
    )
    .await;
    let receipt = assert_succeeded("migration.backup", status, &body);
    assert!(receipt["result"]["set_id"].is_string(), "{receipt}");
    assert!(receipt["result"]["set_state"].is_string(), "{receipt}");

    // REHEARSE_RESTORE — default latest set, must pass.
    let (status, body) = cmd(
        &fx,
        "migration.rehearse_restore",
        "c-rehearse",
        json!({"operation_id": operation_id.to_string()}),
    )
    .await;
    let receipt = assert_succeeded("migration.rehearse_restore", status, &body);
    assert_eq!(receipt["result"]["rehearsal_passed"], true, "{receipt}");

    // PREFLIGHT — seeded stream carries NEEDS_REVIEW items;
    // accept_review admits them.
    let (status, body) = cmd(
        &fx,
        "migration.preflight",
        "c-preflight",
        json!({"operation_id": operation_id.to_string(), "accept_review": true}),
    )
    .await;
    let receipt = assert_succeeded("migration.preflight", status, &body);
    assert!(receipt["result"]["report_id"].is_string(), "{receipt}");
    assert!(
        receipt["result"]["preflight_state"].is_string(),
        "{receipt}"
    );

    // QUIESCE — fence engages, epoch + watermarks reported.
    let (status, body) = cmd(
        &fx,
        "migration.quiesce",
        "c-quiesce",
        json!({"operation_id": operation_id.to_string()}),
    )
    .await;
    let receipt = assert_succeeded("migration.quiesce", status, &body);
    assert_eq!(receipt["result"]["state"], "QUIESCED", "{receipt}");
    assert!(receipt["result"]["fence_epoch"].is_number(), "{receipt}");

    // EXPAND — catalog + tenant expansion commits atomically. (The
    // receipt payload carries the pre-transition op snapshot; the row
    // state is the durable proof.)
    let (status, body) = cmd(
        &fx,
        "migration.expand",
        "c-expand",
        json!({"operation_id": operation_id.to_string()}),
    )
    .await;
    assert_succeeded("migration.expand", status, &body);
    assert_eq!(
        read_op_state(&fx, operation_id).await,
        OperationState::Expanded
    );

    // EXTERNAL_SCAN — no parked effects in this fixture → CLEAN.
    let (status, body) = cmd(
        &fx,
        "migration.external_scan",
        "c-scan",
        json!({"operation_id": operation_id.to_string()}),
    )
    .await;
    let receipt = assert_succeeded("migration.external_scan", status, &body);
    assert_eq!(receipt["result"]["scan_state"], "CLEAN", "{receipt}");

    // Backfill drain (the internal batch command, dispatched by the
    // worker in production — driven directly here).
    drain_backfill(&fx, operation_id, 8).await;

    // VERIFY — PASS parity on the seeded fixture.
    let (status, body) = cmd(
        &fx,
        "migration.verify",
        "c-verify",
        json!({"operation_id": operation_id.to_string()}),
    )
    .await;
    let receipt = assert_succeeded("migration.verify", status, &body);
    assert_eq!(receipt["result"]["state"], "VERIFIED", "{receipt}");

    // APPROVE — governed consent bound to the live coordinates. The
    // approval lifecycle itself rides the workflow service (already
    // public via its own ops); requested + decided here for the chain.
    let operator_ctx = ctx_for(&fx, fx.operator).await;
    let approver_ctx = ctx_for(&fx, fx.member).await;
    let bound = digest::approve_intent_digest(&fx.entity_id, &operation_id, None);
    let op_row_version = {
        let ht = fx.harness.begin_tx(&fx.tenant).await;
        let op = operation::get(&ht.tx, operation_id)
            .await
            .expect("op read")
            .expect("op exists");
        ht.rollback().await.expect("rollback");
        op.version
    };
    let requested = workflow::service::request_approval(
        &fx.harness.registry,
        &operator_ctx,
        "hc10d-approve-request",
        NewApproval {
            operation: "migration.approve".to_string(),
            contract_version: 1,
            bound_digest: bound,
            source_kind: Some("migration_operations".into()),
            source_id: Some(operation_id.to_string()),
            source_version: Some(op_row_version),
            amount: None,
            currency: None,
            beneficiary_id: None,
            beneficiary_revision: None,
            policy_versions: json!({}),
            approver_spec: json!({"kind": "any_member", "quorum": 1, "sod": "none"}),
            ttl_secs: Some(3600),
            impact_preview: json!({}),
            proposal_ref: None,
            request_nonce: 1,
            create_work_item: false,
            book_id: None,
        },
    )
    .await;
    let approval_id: Uuid = match requested.as_ref().expect("request approval") {
        Execution::Committed { receipt, .. } | Execution::Replay { receipt, .. } => {
            receipt.result.as_ref().unwrap()["approval_id"]
                .as_str()
                .unwrap()
                .parse()
                .unwrap()
        }
    };
    let decided = workflow::service::decide_approval(
        &fx.harness.registry,
        &approver_ctx,
        "hc10d-approve-decide",
        approval_id,
        ApprovalStepDecision::Approve,
        None,
    )
    .await;
    assert!(decided.is_ok(), "approval decided: {decided:?}");

    let (status, body) = cmd(
        &fx,
        "migration.approve",
        "c-approve",
        json!({
            "operation_id": operation_id.to_string(),
            "approval_id": approval_id.to_string(),
        }),
    )
    .await;
    let receipt = assert_succeeded("migration.approve", status, &body);
    assert_eq!(
        receipt["result"]["state"], "APPROVED_FOR_CUTOVER",
        "{receipt}"
    );
    assert!(
        receipt["result"]["approval_row_id"].is_string(),
        "{receipt}"
    );

    // ACTIVATE — the bound approval already landed; nil id re-validates
    // the binding (the service resolves the recorded approval).
    let (status, body) = cmd(
        &fx,
        "migration.activate",
        "c-activate",
        json!({
            "operation_id": operation_id.to_string(),
            "approval_id": Uuid::nil().to_string(),
        }),
    )
    .await;
    let receipt = assert_succeeded("migration.activate", status, &body);
    assert_eq!(receipt["result"]["state"], "ACTIVATED", "{receipt}");
    assert_eq!(
        read_op_state(&fx, operation_id).await,
        OperationState::Activated
    );

    // POSTCHECK — the activated tenant proves canonical-only writes.
    let (status, body) = cmd(
        &fx,
        "migration.postcheck",
        "c-postcheck",
        json!({"operation_id": operation_id.to_string()}),
    )
    .await;
    let receipt = assert_succeeded("migration.postcheck", status, &body);
    assert_eq!(receipt["result"]["postcheck_state"], "PASS", "{receipt}");

    // STATUS — the operator-facing snapshot over the finished op.
    let (status, body) = cmd(
        &fx,
        "migration.status",
        "c-status",
        json!({"operation_id": operation_id.to_string()}),
    )
    .await;
    assert_succeeded("migration.status", status, &body);

    // LIST — the mounted read reports the activated operation.
    let (status, body) = get(
        &fx,
        "/api/v2/finance/reads/migration/list_operations",
        &fx.operator_token,
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    let items = body["data"].as_array().expect("operations list");
    let listed = items
        .iter()
        .find(|o| o["operation_id"].as_str() == Some(&operation_id.to_string()))
        .expect("activated op listed");
    assert_eq!(listed["state"].as_str(), Some("ACTIVATED"), "{listed}");

    // Capabilities surface reports every new mount truthfully.
    let (status, body) = get(&fx, "/api/v2/finance/capabilities", &fx.operator_token).await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    for op in [
        "migration.approve",
        "migration.backup",
        "migration.external_scan",
        "migration.postcheck",
        "migration.preflight",
        "migration.quiesce",
        "migration.rehearse_restore",
        "migration.status",
    ] {
        let row = body["operations"]
            .as_array()
            .unwrap()
            .iter()
            .find(|o| o["operation"] == op)
            .unwrap_or_else(|| panic!("{op} advertised: {body}"));
        assert_eq!(row["available"], true, "{row}");
    }
}

// ---------------------------------------------------------------------------
// core.accounts.upsert — the canonical chart-of-accounts write.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn core_accounts_upsert_insert_update_deny_and_replay() {
    let Some(fx) = fixture("hc10d-accounts").await else {
        return;
    };

    // INSERT — operator holds journal:post (the canonical ledger:write
    // capability the retired v1 route enforced).
    let (status, body) = cmd(
        &fx,
        "core.accounts.upsert",
        "acct-1",
        json!({
            "account_number": "7100",
            "account_name": "Deferred revenue",
            "account_type": "LIABILITY",
        }),
    )
    .await;
    let receipt = assert_succeeded("core.accounts.upsert", status, &body);
    let result = &receipt["result"];
    assert_eq!(result["account_number"], "7100", "{result}");
    assert_eq!(result["account_name"], "Deferred revenue", "{result}");
    assert_eq!(result["account_type"], "LIABILITY", "{result}");
    assert_eq!(result["is_active"], true, "{result}");
    let account_id = result["account_id"].as_str().expect("account_id");
    Uuid::parse_str(account_id).expect("uuid");

    // The row exists in chart_of_accounts with the deterministic id and
    // a DEFAULT-filled zero balance — master data only, never a balance
    // write (HC11-A owns balances).
    let ht = fx.harness.begin_tx(&fx.tenant).await;
    let row = ht
        .tx
        .query_one(Statement::from_string(
            sea_orm::DbBackend::Postgres,
            format!(
                "SELECT account_number, account_name, account_type, \
                   current_balance::text AS bal, is_active \
                 FROM {} WHERE account_number='7100'",
                fx.tenant.table("chart_of_accounts"),
            ),
        ))
        .await
        .unwrap()
        .expect("account row");
    assert_eq!(
        row.try_get::<String>("", "account_type").unwrap(),
        "LIABILITY"
    );
    assert!(row.try_get::<bool>("", "is_active").unwrap());
    let bal: String = row.try_get("", "bal").unwrap();
    assert!(bal.starts_with('0'), "zero balance default: {bal}");
    ht.rollback().await.expect("rollback");

    // UPDATE — same number, changed name/type; is_active omitted keeps
    // TRUE; id stays the deterministic one (insert-or-update, not insert).
    let (status, body) = cmd(
        &fx,
        "core.accounts.upsert",
        "acct-2",
        json!({
            "account_number": "7100",
            "account_name": "Deferred revenue (renamed)",
            "account_type": "LIABILITY",
            "is_active": false,
        }),
    )
    .await;
    let receipt = assert_succeeded("core.accounts.upsert", status, &body);
    let result = &receipt["result"];
    assert_eq!(result["account_id"], account_id, "same row id");
    assert_eq!(result["account_name"], "Deferred revenue (renamed)");
    assert_eq!(result["is_active"], false, "{result}");

    // Omitted is_active preserves the stored FALSE (COALESCE semantics —
    // the legacy projector's exact update rule).
    let (status, body) = cmd(
        &fx,
        "core.accounts.upsert",
        "acct-3",
        json!({
            "account_number": "7100",
            "account_name": "Deferred revenue (final)",
            "account_type": "LIABILITY",
        }),
    )
    .await;
    let receipt = assert_succeeded("core.accounts.upsert", status, &body);
    assert_eq!(receipt["result"]["is_active"], false, "{receipt}");

    // IDEMPOTENT REPLAY — same key + same payload replays the recorded
    // receipt, never a second write.
    let insert_body = json!({
        "account_number": "7200",
        "account_name": "Accrued expenses",
        "account_type": "LIABILITY",
    });
    let (status, first) = cmd(&fx, "core.accounts.upsert", "acct-rp", insert_body.clone()).await;
    assert_eq!(status, axum::http::StatusCode::OK, "{first}");
    let command_id = first["receipt"]["command_id"].clone();
    let (status, replay) = cmd(&fx, "core.accounts.upsert", "acct-rp", insert_body).await;
    assert_eq!(status, axum::http::StatusCode::OK, "{replay}");
    assert_eq!(replay["replayed"], true, "{replay}");
    assert_eq!(replay["receipt"]["command_id"], command_id);

    // Same key + changed payload → IDEMPOTENCY_CONFLICT.
    let (status, body) = cmd(
        &fx,
        "core.accounts.upsert",
        "acct-rp",
        json!({
            "account_number": "7200",
            "account_name": "CHANGED",
            "account_type": "LIABILITY",
        }),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CONFLICT, "{body}");
    assert_eq!(body["error"]["code"], "IDEMPOTENCY_CONFLICT");

    // CAPABILITY — a member without journal:post is denied.
    let (status, body) = cmd_reader(
        &fx,
        "core.accounts.upsert",
        "acct-deny",
        json!({
            "account_number": "7300",
            "account_name": "Denied account",
            "account_type": "ASSET",
        }),
    )
    .await;
    assert_forbidden("core.accounts.upsert", status, &body);
    assert_eq!(body["error"]["reason"], "capability:journal:post", "{body}");

    // VALIDATION — ported v1 denials (no VALIDATION code in the locked
    // vocabulary; FORBIDDEN with field:reason like every sibling lane).
    for (key, payload, reason) in [
        (
            "acct-v1",
            json!({"account_number": "   ", "account_name": "x", "account_type": "ASSET"}),
            "account_number:empty",
        ),
        (
            "acct-v2",
            json!({"account_number": "7400", "account_name": "  ", "account_type": "ASSET"}),
            "account_name:empty",
        ),
        (
            "acct-v3",
            json!({"account_number": "7400", "account_name": "x", "account_type": "BOGUS"}),
            "account_type:unknown:BOGUS",
        ),
    ] {
        let (status, body) = cmd(&fx, "core.accounts.upsert", key, payload).await;
        assert_forbidden("core.accounts.upsert", status, &body);
        assert_eq!(body["error"]["reason"], reason, "{body}");
    }

    // Missing required field → wire-level INVALID_REQUEST naming it.
    let (status, body) = cmd(
        &fx,
        "core.accounts.upsert",
        "acct-v4",
        json!({"account_number": "7500", "account_name": "x"}),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["error"]["code"], "INVALID_REQUEST");
    assert_eq!(body["error"]["field"], "account_type");
}

/// The settings page's notes list: each person sees only their own private
/// notes, with the version Forget needs; forgetting someone else's note is
/// refused; forgetting your own removes it from the list.
#[tokio::test]
async fn my_memory_notes_list_only_my_own_and_forget_is_mine() {
    let Some(fx) = fixture("my-memory-notes").await else {
        return;
    };
    let list = "/api/v2/finance/reads/copilot/list_my_memory_notes";
    for (who, key, summary) in [
        (fx.operator, "mem-op", "operator note"),
        (fx.member, "mem-mem", "member note"),
    ] {
        let payload = json!({"scope": format!("user:{who}"), "summary": summary, "sources": []});
        let (status, body) = if who == fx.operator {
            cmd(&fx, "agent.memory.record", key, payload).await
        } else {
            cmd_member(&fx, "agent.memory.record", key, payload).await
        };
        assert_succeeded("agent.memory.record", status, &body);
    }

    let (status, mine) = get(&fx, list, &fx.operator_token).await;
    assert_eq!(status, axum::http::StatusCode::OK, "{mine}");
    let items = mine["data"]["items"].as_array().expect("items");
    assert_eq!(items.len(), 1, "{mine}");
    assert_eq!(items[0]["summary"], "operator note");
    assert_eq!(items[0]["origin"], "person");
    let note_id = items[0]["evidence_id"].as_str().unwrap().to_string();
    let version = items[0]["row_version"].as_i64().expect("row_version");

    let (_, theirs) = get(&fx, list, &fx.member_token).await;
    let theirs = theirs["data"]["items"].as_array().expect("items");
    assert_eq!(theirs.len(), 1);
    assert_eq!(theirs[0]["summary"], "member note");

    // The member cannot forget the operator's note.
    let (status, body) = cmd_member(
        &fx,
        "agent.memory.forget",
        "forget-theirs",
        json!({"evidence_id": note_id, "expected_version": version}),
    )
    .await;
    assert!(
        status != axum::http::StatusCode::OK || body["receipt"]["state"] != "SUCCEEDED",
        "a member forgot someone else's note: {body}"
    );
    let (_, still) = get(&fx, list, &fx.operator_token).await;
    assert_eq!(
        still["data"]["items"].as_array().unwrap().len(),
        1,
        "{still}"
    );

    let (status, body) = cmd(
        &fx,
        "agent.memory.forget",
        "forget-mine",
        json!({"evidence_id": note_id, "expected_version": version}),
    )
    .await;
    assert_succeeded("agent.memory.forget", status, &body);
    let (_, gone) = get(&fx, list, &fx.operator_token).await;
    assert_eq!(gone["data"]["items"].as_array().unwrap().len(), 0, "{gone}");
}
