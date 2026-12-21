//! HC04 — typed `/api/v2/finance/*` surface proofs on real PostgreSQL.
//!
//! Proves the three required checks for this lane on one mounted router:
//!
//!   * `typed_public_contracts` — command envelope (`{idempotency_key,
//!     payload}`), structured error `{code,reason,next_action,field?}`,
//!     stable receipt/effect identities, byte-stable key replay, and
//!     command-outcome recovery by `(operation, key)` and `command_id`.
//!   * `sme_public_journeys` — money-in journey entirely through the public
//!     surface: party → document draft → issue → AR open item → bank account
//!     → manual receipt → allocation → open-item read-back at exact money.
//!   * `accepted_api_inventory` — `/capabilities` reports every accepted
//!     inventory op at a truthful mount state (mounted command/meta/read or
//!     an explicit internal `unavailable_reason`, never a fabricated mount).
//!
//! Cross-scope isolation is proven by a second tenant that can neither read
//! nor write tenant A's books (HC-T11 at this surface).

mod common;
mod finance_harness;

use std::sync::Arc;

use axum::http::Request;
use finance_harness::fixtures::{FinanceHarness, TenantFixture};
use http_body_util::BodyExt;
use sea_orm::ConnectionTrait;
use serde_json::{json, Value};
use tower::ServiceExt;
use uuid::Uuid;

use core_lib::finance::{authorization, context, identity};

const SECRET: &str = "api-v2-surface-secret";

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

/// The scopes a COMPANY_OWNER carries on this surface — the canonical
/// `OWNER_SCOPES` plus `invoice:approve` (the approval capabilities are
/// scope-gated; the owner role maps to the full capability set).
const OWNER_PLUS: &[&str] = &[
    "ledger:read",
    "ledger:write",
    "tax:read",
    "tax:write",
    "media:read",
    "media:write",
    "copilot:write",
    "workspace:read",
    "workspace:write",
    "invoice:approve",
];

struct Fx {
    harness: FinanceHarness,
    #[allow(dead_code)]
    tenant: TenantFixture,
    router: axum::Router,
    token: String,
    #[allow(dead_code)]
    owner: Uuid,
    entity_id: Uuid,
    book_id: Uuid,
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

// business_ids on a receipt is an array of {kind,id} — find one by kind.
fn bid(body: &serde_json::Value, kind: &str) -> Option<String> {
    let receipt = if body["receipt"].is_object() {
        &body["receipt"]
    } else {
        &body["data"]["receipt"]
    };
    receipt["business_ids"]
        .as_array()?
        .iter()
        .find(|b| b["kind"] == kind)
        .and_then(|b| b["id"].as_str())
        .map(str::to_string)
}

/// POST /api/v2/finance/commands/{op} with the caller-owned key.
async fn cmd(fx: &Fx, op: &str, key: &str, payload: Value) -> (axum::http::StatusCode, Value) {
    request(
        &fx.router,
        "POST",
        &format!("/api/v2/finance/commands/{op}"),
        Some(&fx.token),
        Some(fx.entity_id),
        Some(fx.book_id),
        Some(json!({ "idempotency_key": key, "payload": payload })),
    )
    .await
}

async fn get(fx: &Fx, uri: &str) -> (axum::http::StatusCode, Value) {
    request(
        &fx.router,
        "GET",
        uri,
        Some(&fx.token),
        Some(fx.entity_id),
        Some(fx.book_id),
        None,
    )
    .await
}

/// Fixture: pool tenant + P05 catalog DDL + owner membership + mapped entity
/// + primary book + the canonical DDL set the journey touches + FY26 periods
/// + a minimal chart of accounts.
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

    let owner = Uuid::new_v4();
    harness
        .registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.users (id,email,password_hash,first_name,last_name) \
             VALUES ('{owner}','{owner}@v2.test','!external-auth','','') \
             ON CONFLICT (id) DO NOTHING"
        ))
        .await
        .expect("catalog user");
    harness
        .registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.tenant_assignments \
             (user_id,tenant_id,assigned_role,granted_scopes) \
             VALUES ('{owner}','{}','COMPANY_OWNER',\
             ARRAY[{}]::text[])",
            tenant.tenant_id,
            OWNER_PLUS
                .iter()
                .map(|s| format!("'{s}'"))
                .collect::<Vec<_>>()
                .join(",")
        ))
        .await
        .expect("catalog assign");

    let mapped = identity::map_existing_tenant(&harness.registry, tenant.tenant_id)
        .await
        .expect("map tenant");

    let ht = harness.begin_tx(&tenant).await;
    let book = context::provision_primary_book(&ht.tx, mapped.entity_id, "GL", "General ledger")
        .await
        .expect("primary book");
    // Canonical kernel + journey domains — the same DDL constants the
    // lane tests prove byte-identical against the migrations.
    for (name, ddl) in [
        ("commands", core_lib::finance::commands::ddl::TENANT_DDL),
        ("jobs", core_lib::finance::jobs::ddl::JOBS_TENANT_DDL),
        ("evidence", core_lib::finance::evidence::ddl::TENANT_DDL),
        (
            "workflow",
            core_lib::finance::workflow::ddl::WORKFLOW_TENANT_DDL,
        ),
        (
            "master_data",
            core_lib::finance::commercial::master_data::TENANT_DDL,
        ),
        ("posting", core_lib::finance::posting::ddl::TENANT_DDL),
        (
            "documents",
            core_lib::finance::commercial::documents::ddl::TENANT_DDL,
        ),
        (
            "receivables",
            core_lib::finance::receivables::ddl::TENANT_DDL,
        ),
        ("payables", core_lib::finance::payables::ddl::TENANT_DDL),
        (
            "settlements",
            core_lib::finance::settlements::ddl::TENANT_DDL,
        ),
        ("banking", core_lib::finance::banking::TENANT_DDL),
        (
            "reconciliation",
            core_lib::finance::reconciliation::service::ddl::TENANT_DDL,
        ),
    ] {
        ht.exec(ddl)
            .await
            .unwrap_or_else(|e| panic!("{name} ddl applies: {e}"));
    }

    let year = context::create_fiscal_year(
        &ht.tx,
        &context::NewFiscalYear {
            book_id: book.id,
            code: "FY26".into(),
            start_date: context::AccountingDate::parse("2026-01-01").unwrap(),
            end_date: context::AccountingDate::parse("2027-01-01").unwrap(),
        },
    )
    .await
    .expect("fiscal year");
    for (seq, name, start, end) in [
        (6, "2026-06", "2026-06-01", "2026-07-01"),
        (7, "2026-07", "2026-07-01", "2026-08-01"),
    ] {
        context::create_fiscal_period(
            &ht.tx,
            &context::NewFiscalPeriod {
                fiscal_year_id: year.id,
                book_id: book.id,
                seq,
                name: name.into(),
                start_date: context::AccountingDate::parse(start).unwrap(),
                end_date: context::AccountingDate::parse(end).unwrap(),
            },
        )
        .await
        .expect("fiscal period");
    }
    ht.exec(
        "INSERT INTO chart_of_accounts \
         (account_number, account_name, account_type, current_balance, is_active) \
         VALUES \
         ('1000','Operating bank','ASSET',0,true), \
         ('1200','Accounts receivable','ASSET',0,true), \
         ('2000','Accounts payable','LIABILITY',0,true), \
         ('4000','Revenue','REVENUE',0,true), \
         ('5000','Expense','EXPENSE',0,true), \
         ('6000','Opening equity','EQUITY',0,true)",
    )
    .await
    .expect("chart seed");
    ht.commit().await.expect("fixture commit");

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
    let token = mint(owner, &tenant, OWNER_PLUS);

    Some(Fx {
        harness,
        tenant,
        router,
        token,
        owner,
        entity_id: mapped.entity_id,
        book_id: book.id,
    })
}

// ---------------------------------------------------------------------------
// typed_public_contracts
// ---------------------------------------------------------------------------

/// Phase 3c over HTTP: `journal.reverse` is advertised, posts the exact mirror
/// with `reversal_of`, replays on the same key, refuses a second key and a
/// taxed journal with typed errors, and needs `journal:adjust`.
#[tokio::test]
async fn v2_journal_reverse_is_mounted_typed_and_capability_gated() {
    use axum::http::StatusCode;
    let Some(fx) = fixture("v2reverse").await else {
        return;
    };
    let posting = |description: &str, tax: bool| {
        let mut debit = json!({"account_number": "1000", "debit": "1200.0000", "credit": "0.0000"});
        if tax {
            debit["tax"] = json!({"code": "GST18"});
        }
        json!({
            "accounting_date": "2026-06-15",
            "description": description,
            "lines": [
                debit,
                {"account_number": "6000", "debit": "0.0000", "credit": "1200.0000"}
            ]
        })
    };
    let (status, body) = cmd(&fx, "journal.post", "rev-orig", posting("capital", false)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let original = bid(&body, "journal").expect("journal id");
    let (status, body) = cmd(&fx, "journal.post", "rev-taxed", posting("taxed", true)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let taxed = bid(&body, "journal").expect("journal id");

    let (status, caps) = get(&fx, "/api/v2/finance/capabilities").await;
    assert_eq!(status, StatusCode::OK, "{caps}");
    let advertised = caps["operations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["operation"] == "journal.reverse")
        .expect("journal.reverse advertised");
    assert_eq!(advertised["claim_required"], true, "{advertised}");
    assert_eq!(advertised["available"], true, "{advertised}");

    // A malformed request is a typed 400 naming the field.
    let (status, body) = cmd(
        &fx,
        "journal.reverse",
        "rev-bad",
        json!({"journal_id": "x"}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["error"]["code"], "INVALID_REQUEST");
    assert_eq!(body["error"]["field"], "journal_id");

    let request = json!({"journal_id": original});
    let (status, body) = cmd(&fx, "journal.reverse", "rev-1", request.clone()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["receipt"]["operation"], "journal.reverse");
    assert_eq!(body["receipt"]["state"], "SUCCEEDED");
    assert_eq!(body["receipt"]["result"]["reversal_of"], original.as_str());
    let reversal = bid(&body, "journal").expect("reversal journal id");
    assert_eq!(
        bid(&body, "reversal_of").as_deref(),
        Some(original.as_str())
    );

    let (status, read) = get(
        &fx,
        &format!("/api/v2/finance/reads/posting/get_journal?id={reversal}"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{read}");
    let data = if read["data"].is_object() {
        &read["data"]
    } else {
        &read
    };
    assert_eq!(data["reversal_of"], original.as_str(), "{read}");

    let (status, replay) = cmd(&fx, "journal.reverse", "rev-1", request.clone()).await;
    assert_eq!(status, StatusCode::OK, "{replay}");
    assert_eq!(replay["replayed"], true, "{replay}");
    assert_eq!(
        replay["receipt"]["command_id"],
        body["receipt"]["command_id"]
    );

    let (status, body) = cmd(&fx, "journal.reverse", "rev-2", request).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(body["error"]["code"], "FORBIDDEN");
    assert_eq!(body["error"]["reason"], "journal_already_reversed");

    let (status, body) = cmd(
        &fx,
        "journal.reverse",
        "rev-tax",
        json!({"journal_id": taxed}),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(body["error"]["reason"], "journal_carries_tax");

    // A date in a period that does not exist is refused with the period code.
    let (status, body) = cmd(
        &fx,
        "journal.reverse",
        "rev-date",
        json!({"journal_id": taxed, "accounting_date": "2019-01-01"}),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");

    // Without journal:adjust the command is forbidden.
    fx.harness
        .catalog_exec(&format!(
            "UPDATE global_catalog.entity_memberships SET role='DATA_ENTRY', \
             authorization_version=authorization_version+1 \
             WHERE entity_id='{}' AND user_id='{}'",
            fx.entity_id, fx.owner
        ))
        .await;
    let (status, body) = cmd(
        &fx,
        "journal.reverse",
        "rev-denied",
        json!({"journal_id": original}),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert!(
        body["error"]["reason"]
            .as_str()
            .unwrap()
            .contains("capability:journal:adjust"),
        "{body}"
    );
}

/// Phase 3d over HTTP: Done for you, undo and "Looks right" are advertised and
/// typed. An AI journal the workspace policy allowed on its own is listed with
/// its words, reviewed once, undone once (a replay answers from the receipt, a
/// second key says "already"), and a person without `journal:adjust` is refused
/// without a write.
#[tokio::test]
async fn v2_done_for_you_undo_and_acknowledge_are_mounted_typed_and_person_only() {
    use axum::http::StatusCode;
    use core_lib::auth::TenantContext;
    use core_lib::finance::copilot::act_gate::{self, ActVerdict, Origin};
    use core_lib::finance::copilot::presets;

    let Some(fx) = fixture("v2activity").await else {
        return;
    };
    fx.harness
        .pool_conn()
        .await
        .execute_unprepared(&format!(
            "UPDATE {} SET migration_state = 'ACTIVE'",
            fx.tenant.table("legal_entity_profile")
        ))
        .await
        .expect("activate the canonical lane");
    let tctx = TenantContext {
        user_id: fx.owner.to_string(),
        tenant_id: fx.tenant.tenant_id.to_string(),
        schema_name: fx.tenant.schema.clone(),
        scopes: OWNER_PLUS.iter().map(|s| s.to_string()).collect(),
    };
    let owner_ctx = authorization::resolve_rest(
        &fx.harness.registry,
        &tctx,
        &authorization::RequestSelection {
            entity_id: Some(fx.entity_id),
            book_id: Some(fx.book_id),
            correlation_id: None,
            causation_id: None,
        },
    )
    .await
    .expect("owner context");
    core_lib::finance::workflow::service::upsert_policy_set(
        &fx.harness.registry,
        &owner_ctx,
        "policy-routine",
        presets::routine_on_its_own("1000.0000", "USD").unwrap(),
    )
    .await
    .expect("routine preset installs");
    let write = |amount: &'static str| {
        let registry = fx.harness.registry.clone();
        let tctx = tctx.clone();
        async move {
            let out = act_gate::submit_journal(
                &registry,
                &tctx,
                "submit_journal_entry",
                &json!({
                    "description": "copilot gate journal",
                    "value_date": "2026-06-15",
                    "lines": [
                        {"account_number": "1000", "debit": amount, "credit": "0.0000"},
                        {"account_number": "4000", "debit": "0.0000", "credit": amount}
                    ]
                }),
                None,
                Origin::Rest,
            )
            .await
            .expect("the gate runs");
            assert_eq!(out.verdict, ActVerdict::Committed, "{out:?}");
            out.approval_id.expect("approval").to_string()
        }
    };
    let first = write("25.0000").await;

    let (status, caps) = get(&fx, "/api/v2/finance/capabilities").await;
    assert_eq!(status, StatusCode::OK, "{caps}");
    for op in ["agent.activity.undo", "agent.activity.acknowledge"] {
        let advertised = caps["operations"]
            .as_array()
            .unwrap()
            .iter()
            .find(|o| o["operation"] == op)
            .unwrap_or_else(|| panic!("{op} advertised"));
        assert_eq!(advertised["available"], true, "{advertised}");
        assert_eq!(advertised["claim_required"], false, "{advertised}");
    }
    assert!(
        caps["reads"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["route"] == "/api/v2/finance/reads/copilot/done_for_you"),
        "{caps}"
    );

    let (status, page) = get(&fx, "/api/v2/finance/reads/copilot/done_for_you").await;
    assert_eq!(status, StatusCode::OK, "{page}");
    let data = &page["data"];
    assert_eq!(data["window_days"], 30, "{page}");
    assert_eq!(data["unreviewed"], 1, "{page}");
    let item = &data["items"][0];
    assert_eq!(item["approval_id"], first.as_str(), "{page}");
    assert_eq!(item["state"], "done");
    assert_eq!(item["amount"], "25.0000");
    assert_eq!(item["currency"], "USD");
    assert_eq!(item["channel"], "REST");
    assert_eq!(item["rule"]["outcome_words"], "Done on its own");
    assert_eq!(item["readable"]["version"], 2);
    assert_eq!(item["undo"]["available"], true);
    assert_eq!(item["undo"]["compensator"], "journal.reverse");
    assert_eq!(item["record"]["kind"], "journal");

    let (status, body) = get(
        &fx,
        "/api/v2/finance/reads/copilot/done_for_you?cursor=not-a-cursor",
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["error"]["field"], "cursor");

    // "Looks right": once, by state.
    let (status, body) = cmd(
        &fx,
        "agent.activity.acknowledge",
        "ack-1",
        json!({"approval_id": first}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["receipt"]["result"]["already"], false, "{body}");
    assert_eq!(body["receipt"]["result"]["by"], fx.owner.to_string());
    let (status, body) = cmd(
        &fx,
        "agent.activity.acknowledge",
        "ack-2",
        json!({"approval_id": first}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["receipt"]["result"]["already"], true, "{body}");
    let (_, page) = get(&fx, "/api/v2/finance/reads/copilot/done_for_you").await;
    assert_eq!(page["data"]["unreviewed"], 0, "{page}");
    assert_eq!(page["data"]["items"][0]["state"], "reviewed", "{page}");

    // Malformed and unknown requests are typed.
    let (status, body) = cmd(
        &fx,
        "agent.activity.undo",
        "undo-bad",
        json!({"approval_id": "x"}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["error"]["field"], "approval_id");
    let (status, body) = cmd(
        &fx,
        "agent.activity.undo",
        "undo-unknown",
        json!({"approval_id": Uuid::new_v4()}),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert_eq!(body["error"]["code"], "RESOURCE_NOT_FOUND");

    // Undo: once; the same key replays; another key says "already".
    let request = json!({"approval_id": first});
    let (status, body) = cmd(&fx, "agent.activity.undo", "undo-1", request.clone()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["receipt"]["operation"], "agent.activity.undo");
    assert_eq!(body["receipt"]["state"], "SUCCEEDED");
    assert_eq!(body["receipt"]["result"]["already"], false, "{body}");
    assert_eq!(body["receipt"]["result"]["state"], "undone", "{body}");
    let reversal = body["receipt"]["result"]["compensating_record"]["id"]
        .as_str()
        .expect("the reversal's id")
        .to_string();
    let (status, read) = get(
        &fx,
        &format!("/api/v2/finance/reads/posting/get_journal?id={reversal}"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{read}");
    let (status, replay) = cmd(&fx, "agent.activity.undo", "undo-1", request.clone()).await;
    assert_eq!(status, StatusCode::OK, "{replay}");
    assert_eq!(replay["replayed"], true, "{replay}");
    assert_eq!(
        replay["receipt"]["command_id"],
        body["receipt"]["command_id"]
    );
    let (status, again) = cmd(&fx, "agent.activity.undo", "undo-2", request).await;
    assert_eq!(status, StatusCode::OK, "{again}");
    assert_eq!(again["receipt"]["result"]["already"], true, "{again}");
    let (_, page) = get(&fx, "/api/v2/finance/reads/copilot/done_for_you").await;
    assert_eq!(page["data"]["items"][0]["state"], "undone", "{page}");
    assert_eq!(page["data"]["items"][0]["undo"]["available"], false);

    // Without journal:adjust the command is forbidden and writes nothing.
    let second = write("40.0000").await;
    fx.harness
        .catalog_exec(&format!(
            "UPDATE global_catalog.entity_memberships SET role='DATA_ENTRY', \
             authorization_version=authorization_version+1 \
             WHERE entity_id='{}' AND user_id='{}'",
            fx.entity_id, fx.owner
        ))
        .await;
    let (status, body) = cmd(
        &fx,
        "agent.activity.undo",
        "undo-denied",
        json!({"approval_id": second}),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(
        body["error"]["reason"], "capability:journal.reverse",
        "{body}"
    );
    let (_, page) = get(&fx, "/api/v2/finance/reads/copilot/done_for_you").await;
    let held_back = page["data"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["approval_id"] == second.as_str())
        .expect("listed");
    assert_eq!(held_back["state"], "done", "{held_back}");
    assert_eq!(held_back["undo"]["available"], false, "{held_back}");
    assert_eq!(
        held_back["undo"]["words"],
        "Undo needs permission to adjust journals"
    );
}

/// Phase 3f over HTTP: the AI activity log is advertised and typed. A journal the
/// policy let through, one held for a person and one that failed each appear
/// once with their outcome in words; the filters (outcome, channel, day range)
/// return exactly the matching entries; a limit pages by cursor; and malformed
/// filters and cursors are typed 400s on the field.
#[tokio::test]
async fn v2_ai_activity_is_mounted_typed_and_filterable() {
    use axum::http::StatusCode;
    use core_lib::auth::TenantContext;
    use core_lib::finance::copilot::act_gate::{self, ActVerdict, Origin};
    use core_lib::finance::copilot::presets;

    let Some(fx) = fixture("v2aiactivity").await else {
        return;
    };
    fx.harness
        .pool_conn()
        .await
        .execute_unprepared(&format!(
            "UPDATE {} SET migration_state = 'ACTIVE'",
            fx.tenant.table("legal_entity_profile")
        ))
        .await
        .expect("activate the canonical lane");
    let tctx = TenantContext {
        user_id: fx.owner.to_string(),
        tenant_id: fx.tenant.tenant_id.to_string(),
        schema_name: fx.tenant.schema.clone(),
        scopes: OWNER_PLUS.iter().map(|s| s.to_string()).collect(),
    };
    let owner_ctx = authorization::resolve_rest(
        &fx.harness.registry,
        &tctx,
        &authorization::RequestSelection {
            entity_id: Some(fx.entity_id),
            book_id: Some(fx.book_id),
            correlation_id: None,
            causation_id: None,
        },
    )
    .await
    .expect("owner context");
    core_lib::finance::workflow::service::upsert_policy_set(
        &fx.harness.registry,
        &owner_ctx,
        "policy-routine",
        presets::routine_on_its_own("1000.0000", "USD").unwrap(),
    )
    .await
    .expect("routine preset installs");
    let write =
        |amount: &'static str, debit: &'static str, origin: Origin, verdict: Option<ActVerdict>| {
            let registry = fx.harness.registry.clone();
            let tctx = tctx.clone();
            async move {
                let out = act_gate::submit_journal(
                    &registry,
                    &tctx,
                    "submit_journal_entry",
                    &json!({
                        "description": format!("copilot gate journal {amount} {debit}"),
                        "value_date": "2026-06-15",
                        "lines": [
                            {"account_number": debit, "debit": amount, "credit": "0.0000"},
                            {"account_number": "4000", "debit": "0.0000", "credit": amount}
                        ]
                    }),
                    None,
                    origin,
                )
                .await
                .expect("the gate runs");
                match verdict {
                    Some(verdict) => assert_eq!(out.verdict, verdict, "{out:?}"),
                    None => assert_ne!(out.verdict, ActVerdict::Committed, "{out:?}"),
                }
                out
            }
        };
    let done = write("25.0000", "1000", Origin::Rest, Some(ActVerdict::Committed))
        .await
        .approval_id
        .expect("approval")
        .to_string();
    let held = write("5000.0000", "1000", Origin::Mcp, Some(ActVerdict::Held))
        .await
        .approval_id
        .expect("approval")
        .to_string();
    let failed = write("30.0000", "9999", Origin::Rest, None).await;

    let (status, caps) = get(&fx, "/api/v2/finance/capabilities").await;
    assert_eq!(status, StatusCode::OK, "{caps}");
    assert!(
        caps["reads"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["route"] == "/api/v2/finance/reads/copilot/ai_activity"),
        "{caps}"
    );

    let base = "/api/v2/finance/reads/copilot/ai_activity";
    let (status, page) = get(&fx, base).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert!(page["data"]["next_cursor"].is_null(), "{page}");
    let items = page["data"]["items"].as_array().unwrap();
    let by_key = |key: String| {
        items
            .iter()
            .find(|i| i["key"] == key.as_str())
            .unwrap_or_else(|| panic!("{key} is listed: {page}"))
    };
    let entry = by_key(format!("approval:{done}"));
    assert_eq!(entry["outcome"], "done_on_its_own", "{entry}");
    assert_eq!(entry["outcome_words"], "Done on its own");
    assert_eq!(entry["channel"], "REST");
    assert_eq!(entry["amount"], "25.0000");
    assert_eq!(entry["rule"]["outcome_words"], "Done on its own");
    assert_eq!(entry["record"]["kind"], "journal");
    assert_eq!(entry["undo"]["available"], true);
    let entry = by_key(format!("approval:{held}"));
    assert_eq!(entry["outcome"], "held", "{entry}");
    assert_eq!(entry["outcome_words"], "Held and waiting");
    assert_eq!(entry["channel"], "MCP");
    assert_eq!(entry["amount"], "5000.0000");
    assert!(entry["undo"].is_null(), "{entry}");
    assert!(
        items
            .iter()
            .all(|i| i["headline"].as_str().is_some_and(|h| !h.is_empty())),
        "{page}"
    );
    let failed_key = match (failed.approval_id, failed.policy_decision_id) {
        (Some(id), _) => format!("approval:{id}"),
        (None, Some(id)) => format!("decision:{id}"),
        (None, None) => panic!("a failed write leaves a record: {failed:?}"),
    };
    let entry = by_key(failed_key);
    assert!(
        matches!(
            entry["outcome"].as_str(),
            Some("failed" | "stopped_before_review")
        ),
        "{entry}"
    );

    // Filters.
    let (_, only) = get(&fx, &format!("{base}?outcome=held")).await;
    let keys: Vec<&Value> = only["data"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| &i["key"])
        .collect();
    assert_eq!(keys, vec![&json!(format!("approval:{held}"))], "{only}");
    let (_, mcp) = get(&fx, &format!("{base}?channel=MCP")).await;
    assert!(
        mcp["data"]["items"]
            .as_array()
            .unwrap()
            .iter()
            .all(|i| i["channel"] == "MCP"),
        "{mcp}"
    );
    let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
    let (_, in_range) = get(&fx, &format!("{base}?from={today}&to={today}")).await;
    assert_eq!(
        in_range["data"]["items"].as_array().unwrap().len(),
        items.len(),
        "{in_range}"
    );
    let (_, before_today) = get(&fx, &format!("{base}?to=2000-01-01")).await;
    assert!(
        before_today["data"]["items"].as_array().unwrap().is_empty(),
        "{before_today}"
    );

    // Paging by cursor.
    let (_, first) = get(&fx, &format!("{base}?limit=1")).await;
    assert_eq!(
        first["data"]["items"].as_array().unwrap().len(),
        1,
        "{first}"
    );
    let cursor = first["data"]["next_cursor"]
        .as_str()
        .expect("more")
        .to_string();
    let (_, second) = get(&fx, &format!("{base}?limit=1&cursor={cursor}")).await;
    assert_eq!(
        second["data"]["items"].as_array().unwrap().len(),
        1,
        "{second}"
    );
    assert_ne!(
        first["data"]["items"][0]["key"], second["data"]["items"][0]["key"],
        "{first} {second}"
    );

    // Typed refusals on the field.
    for (query, field) in [
        ("outcome=maybe", "outcome"),
        ("channel=SMOKE", "channel"),
        ("from=yesterday", "from"),
        ("to=2026-13-40", "to"),
        ("cursor=not-a-cursor", "cursor"),
        ("from=2026-11-10&to=2026-11-01", "to"),
    ] {
        let (status, body) = get(&fx, &format!("{base}?{query}")).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{query}: {body}");
        assert_eq!(body["error"]["field"], field, "{query}: {body}");
    }
}

/// Phase 3e over HTTP: Needs you is advertised and typed; a held AI approval is
/// listed as Reject only, its APPROVE is refused `ai_write_has_no_executor` and
/// writes nothing while its REJECT works; a pending suggestion is listed, is
/// rejected once through `agent.suggestion.reject` (a replay answers from the
/// receipt, another key says "already"), leaves the list, and an accept after
/// the reject is a 409 `SUGGESTION_NOT_PENDING`.
#[tokio::test]
async fn v2_needs_you_reject_only_held_ai_and_suggestion_reject_are_typed() {
    use axum::http::StatusCode;
    use core_lib::auth::TenantContext;
    use core_lib::copilot::models::Suggestion;
    use core_lib::finance::copilot::act_gate::{self, ActVerdict, Origin};
    use core_lib::finance::copilot::presets;

    let Some(fx) = fixture("v2needsyou").await else {
        return;
    };
    fx.harness
        .pool_conn()
        .await
        .execute_unprepared(&format!(
            "UPDATE {} SET migration_state = 'ACTIVE'",
            fx.tenant.table("legal_entity_profile")
        ))
        .await
        .expect("activate the canonical lane");
    let tctx = TenantContext {
        user_id: fx.owner.to_string(),
        tenant_id: fx.tenant.tenant_id.to_string(),
        schema_name: fx.tenant.schema.clone(),
        scopes: OWNER_PLUS.iter().map(|s| s.to_string()).collect(),
    };
    let owner_ctx = authorization::resolve_rest(
        &fx.harness.registry,
        &tctx,
        &authorization::RequestSelection {
            entity_id: Some(fx.entity_id),
            book_id: Some(fx.book_id),
            correlation_id: None,
            causation_id: None,
        },
    )
    .await
    .expect("owner context");
    core_lib::finance::workflow::service::upsert_policy_set(
        &fx.harness.registry,
        &owner_ctx,
        "policy-routine",
        presets::routine_on_its_own("1000.0000", "USD").unwrap(),
    )
    .await
    .expect("routine preset installs");
    let journal = |amount: &str| {
        json!({
            "description": "needs you journal",
            "value_date": "2026-06-15",
            "lines": [
                {"account_number": "1000", "debit": amount, "credit": "0.0000"},
                {"account_number": "4000", "debit": "0.0000", "credit": amount}
            ]
        })
    };
    let held = act_gate::submit_journal(
        &fx.harness.registry,
        &tctx,
        "submit_journal_entry",
        &journal("2500.0000"),
        None,
        Origin::Rest,
    )
    .await
    .expect("the gate runs");
    assert_eq!(held.verdict, ActVerdict::Held, "{held:?}");
    let approval = held.approval_id.expect("a held write has an approval");
    let suggestion = core_lib::copilot::store::save_suggestion(
        &fx.harness.registry,
        &tctx,
        Suggestion::pending(
            core_lib::copilot::engine::SUGGESTION_TYPE_JOURNAL_ENTRY,
            journal("75.0000"),
            None,
        ),
    )
    .await
    .expect("a pending suggestion")
    .id
    .expect("an id");

    // Advertised and typed.
    let (status, caps) = get(&fx, "/api/v2/finance/capabilities").await;
    assert_eq!(status, StatusCode::OK, "{caps}");
    let advertised = caps["operations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["operation"] == "agent.suggestion.reject")
        .expect("agent.suggestion.reject advertised");
    assert_eq!(advertised["available"], true, "{advertised}");
    assert_eq!(advertised["claim_required"], false, "{advertised}");
    assert!(
        caps["reads"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["route"] == "/api/v2/finance/reads/workflow/needs_you"),
        "{caps}"
    );

    // Needs you lists the held AI approval as Reject only and the suggestion.
    let (status, page) = get(&fx, "/api/v2/finance/reads/workflow/needs_you").await;
    assert_eq!(status, StatusCode::OK, "{page}");
    let items = page["data"]["items"].as_array().expect("items");
    assert_eq!(page["data"]["count"], 2, "{page}");
    let row = |key: &str| {
        items
            .iter()
            .find(|i| i["key"] == key)
            .unwrap_or_else(|| panic!("{key} listed: {page}"))
    };
    let held_row = row(&format!("approval:{approval}"));
    assert_eq!(held_row["kind"], "approval");
    assert_eq!(held_row["amount"], "2500.0000");
    assert_eq!(held_row["currency"], "USD");
    assert_eq!(held_row["decide"]["kind"], "reject_only", "{held_row}");
    assert_eq!(
        held_row["decide"]["why"], "Approving here would not run it",
        "{held_row}"
    );
    assert_eq!(
        held_row["decide"]["ask_copilot"],
        json!({"kind": "ai_action", "id": approval.to_string()})
    );
    assert_eq!(held_row["readable"]["version"], 2, "{held_row}");
    assert_eq!(held_row["waiting_reason"]["code"], "policy_hold");
    let suggestion_row = row(&format!("suggestion:{suggestion}"));
    assert_eq!(
        suggestion_row["decide"]["kind"], "inline",
        "{suggestion_row}"
    );
    assert_eq!(
        suggestion_row["decide"]["reject"]["via"], "agent.suggestion.reject",
        "{suggestion_row}"
    );

    // Paging: one at a time concatenates to the whole, and a bad cursor is typed.
    let (_, first) = get(&fx, "/api/v2/finance/reads/workflow/needs_you?limit=1").await;
    assert_eq!(
        first["data"]["items"].as_array().unwrap().len(),
        1,
        "{first}"
    );
    let cursor = first["data"]["next_cursor"].as_str().expect("a next page");
    let (_, second) = get(
        &fx,
        &format!("/api/v2/finance/reads/workflow/needs_you?limit=1&cursor={cursor}"),
    )
    .await;
    assert_ne!(
        first["data"]["items"][0]["key"], second["data"]["items"][0]["key"],
        "{first} {second}"
    );
    assert!(second["data"]["next_cursor"].is_null(), "{second}");
    let (status, body) = get(
        &fx,
        "/api/v2/finance/reads/workflow/needs_you?cursor=not-a-cursor",
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["error"]["field"], "cursor");

    // APPROVE of the held AI approval is refused and writes nothing.
    let state = |id: Uuid| {
        let reg = fx.harness.registry.clone();
        let schema = fx.tenant.schema.clone();
        async move {
            use sea_orm::{DbBackend, Statement};
            reg.tenant_pool
                .query_one(Statement::from_string(
                    DbBackend::Postgres,
                    format!(
                        "SELECT a.state::text AS state, \
                                (SELECT COUNT(*) FROM \"{schema}\".approval_steps s \
                                 WHERE s.approval_id = a.approval_id) AS steps \
                         FROM \"{schema}\".approvals a WHERE a.approval_id = '{id}'"
                    ),
                ))
                .await
                .expect("reads")
                .map(|r| {
                    (
                        r.try_get::<String>("", "state").unwrap(),
                        r.try_get::<i64>("", "steps").unwrap(),
                    )
                })
                .expect("the approval exists")
        }
    };
    let before = state(approval).await;
    let (status, body) = cmd(
        &fx,
        "workflow.approval.decide",
        "approve-held",
        json!({"approval_id": approval, "decision": "APPROVE"}),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(
        body["error"]["reason"], "ai_write_has_no_executor",
        "{body}"
    );
    assert_eq!(state(approval).await, before);
    // REJECT keeps working, and the row leaves Needs you.
    let (status, body) = cmd(
        &fx,
        "workflow.approval.decide",
        "reject-held",
        json!({"approval_id": approval, "decision": "REJECT", "reason": "not now"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(state(approval).await.0, "REJECTED");

    // Suggestion reject: typed errors, once, replay, "already".
    let (status, body) = cmd(
        &fx,
        "agent.suggestion.reject",
        "reject-bad",
        json!({"suggestion_id": "x"}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["error"]["field"], "suggestion_id");
    let (status, body) = cmd(
        &fx,
        "agent.suggestion.reject",
        "reject-unknown",
        json!({"suggestion_id": Uuid::new_v4()}),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    let payload = json!({"suggestion_id": suggestion});
    let (status, body) = cmd(&fx, "agent.suggestion.reject", "reject-1", payload.clone()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["receipt"]["operation"], "agent.suggestion.reject");
    assert_eq!(body["receipt"]["result"]["status"], "REJECTED", "{body}");
    assert_eq!(body["receipt"]["result"]["already"], false, "{body}");
    let (status, replay) = cmd(&fx, "agent.suggestion.reject", "reject-1", payload.clone()).await;
    assert_eq!(status, StatusCode::OK, "{replay}");
    assert_eq!(replay["replayed"], true, "{replay}");
    let (status, again) = cmd(&fx, "agent.suggestion.reject", "reject-2", payload).await;
    assert_eq!(status, StatusCode::OK, "{again}");
    assert_eq!(again["receipt"]["result"]["already"], true, "{again}");
    let (_, page) = get(&fx, "/api/v2/finance/reads/workflow/needs_you").await;
    assert_eq!(page["data"]["count"], 0, "{page}");

    // An accept after the reject is a 409 and posts nothing.
    let v1 = axum::Router::new()
        .merge(core_lib::api::api_router(1 << 20))
        .with_state(core_lib::AppState {
            schema: Arc::new(core_lib::graphql::build_schema()),
            registry: Some(fx.harness.registry.clone()),
            auth_verifier: None,
            media_backend: None,
            runner: None,
            local: None,
        });
    let (status, body) = request(
        &v1,
        "POST",
        &format!("/api/v1/copilot/suggestions/{suggestion}/accept"),
        Some(&fx.token),
        Some(fx.entity_id),
        Some(fx.book_id),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["error"]["code"], "SUGGESTION_NOT_PENDING", "{body}");
}

/// Phase 3g over HTTP: the autonomy settings and Coming up are advertised and
/// typed. A person with `policy:manage` applies a preset with a canonical cap
/// under the revision they were looking at; a stale or missing revision, a bad
/// cap, a currency that is not the workspace's, a number where the cap is text
/// and a member without `policy:manage` are refused and change nothing; the
/// same key replays. Coming up lists an overdue invoice from the books, takes a
/// bounded `days`, and is refused without `ledger:read`.
#[tokio::test]
async fn v2_autonomy_and_coming_up_are_mounted_typed_and_person_only() {
    use axum::http::StatusCode;

    let Some(fx) = fixture("v2autonomy").await else {
        return;
    };
    let pool = fx.harness.pool_conn().await;
    pool.execute_unprepared(&format!(
        "UPDATE {} SET migration_state = 'ACTIVE'",
        fx.tenant.table("legal_entity_profile")
    ))
    .await
    .expect("activate the canonical lane");
    let clerk = Uuid::new_v4();
    fx.harness
        .registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.users (id,email,password_hash,first_name,last_name) \
             VALUES ('{clerk}','{clerk}@v2.test','!external-auth','','')"
        ))
        .await
        .expect("catalog user");
    fx.harness
        .registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.tenant_assignments \
             (user_id,tenant_id,assigned_role,granted_scopes) \
             VALUES ('{clerk}','{}','DATA_ENTRY',ARRAY[{}]::text[])",
            fx.tenant.tenant_id,
            OWNER_PLUS
                .iter()
                .map(|s| format!("'{s}'"))
                .collect::<Vec<_>>()
                .join(",")
        ))
        .await
        .expect("catalog assign");
    fx.harness
        .registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.entity_memberships \
             (entity_id,user_id,role,granted_scopes,tenant_assignment_id) \
             SELECT '{}','{clerk}','DATA_ENTRY',ARRAY[{}]::text[],ta.id \
             FROM global_catalog.tenant_assignments ta \
             WHERE ta.user_id='{clerk}' AND ta.tenant_id='{}'",
            fx.entity_id,
            OWNER_PLUS
                .iter()
                .map(|s| format!("'{s}'"))
                .collect::<Vec<_>>()
                .join(","),
            fx.tenant.tenant_id
        ))
        .await
        .expect("entity membership");
    let clerk_token = mint(clerk, &fx.tenant, OWNER_PLUS);
    let blind_token = mint(fx.owner, &fx.tenant, &["copilot:write"]);
    let as_token = |token: String, method: &'static str, uri: String, body: Option<Value>| {
        let router = fx.router.clone();
        let (entity, book) = (fx.entity_id, fx.book_id);
        async move {
            request(
                &router,
                method,
                &uri,
                Some(&token),
                Some(entity),
                Some(book),
                body,
            )
            .await
        }
    };

    // Advertised and typed.
    let (status, caps) = get(&fx, "/api/v2/finance/capabilities").await;
    assert_eq!(status, StatusCode::OK, "{caps}");
    let advertised = caps["operations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["operation"] == "workflow.policy.apply_preset")
        .expect("workflow.policy.apply_preset advertised");
    assert_eq!(advertised["available"], true, "{advertised}");
    assert_eq!(advertised["claim_required"], false, "{advertised}");
    let inventory = caps["inventory"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["operation"] == "workflow.policy.apply_preset")
        .expect("in the inventory");
    assert_eq!(inventory["domain"], "workflow", "{inventory}");
    assert_eq!(
        inventory["route"],
        "/api/v2/finance/commands/workflow.policy.apply_preset"
    );
    for route in [
        "/api/v2/finance/reads/workflow/autonomy",
        "/api/v2/finance/reads/reporting/coming_up",
    ] {
        assert!(
            caps["reads"]
                .as_array()
                .unwrap()
                .iter()
                .any(|r| r["route"] == route),
            "{route} advertised"
        );
    }

    // A workspace that never chose is on Review everything, at revision 0.
    let (status, read) = get(&fx, "/api/v2/finance/reads/workflow/autonomy").await;
    assert_eq!(status, StatusCode::OK, "{read}");
    let settings = &read["data"];
    assert_eq!(settings["preset"], "review_everything", "{read}");
    assert_eq!(settings["label"], "Review everything");
    assert_eq!(settings["revision"], 0);
    assert_eq!(settings["can_change"], true);
    assert_eq!(settings["base_currency"], "USD");
    assert_eq!(settings["cap"], Value::Null);
    assert!(settings["rules"].as_array().unwrap().is_empty());
    assert!(settings["always_person"]
        .as_array()
        .unwrap()
        .contains(&json!("Marking a return filed always needs a person")));
    let (_, clerk_read) = as_token(
        clerk_token.clone(),
        "GET",
        "/api/v2/finance/reads/workflow/autonomy".into(),
        None,
    )
    .await;
    assert_eq!(clerk_read["data"]["can_change"], false, "{clerk_read}");
    assert_eq!(
        clerk_read["data"]["who_can_change"],
        "Only the company owner can change this"
    );

    // Apply Routine with a cap as text: the cap is canonical, the revision moves.
    let routine = json!({
        "preset": "routine_on_its_own",
        "cap": "2500",
        "currency": "USD",
        "expected_policy_revision": 0
    });
    let (status, body) = cmd(
        &fx,
        "workflow.policy.apply_preset",
        "preset-1",
        routine.clone(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["receipt"]["operation"], "workflow.policy.apply_preset");
    assert_eq!(body["receipt"]["result"]["cap"], "2500.0000", "{body}");
    assert_eq!(body["receipt"]["result"]["revision"], 1, "{body}");
    assert_eq!(body["receipt"]["result"]["preset"], "routine_on_its_own");
    let (status, replay) = cmd(
        &fx,
        "workflow.policy.apply_preset",
        "preset-1",
        routine.clone(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{replay}");
    assert_eq!(replay["replayed"], true, "{replay}");
    let (_, read) = get(&fx, "/api/v2/finance/reads/workflow/autonomy").await;
    let settings = &read["data"];
    assert_eq!(settings["preset"], "routine_on_its_own", "{read}");
    assert_eq!(settings["cap"], "2500.0000");
    assert_eq!(settings["currency"], "USD");
    assert_eq!(settings["revision"], 1);
    assert!(settings["changed_at"].is_string(), "{read}");
    assert_eq!(
        settings["rules"][1]["words"],
        "Done on its own: Post journals up to 2500.0000 USD in an open period"
    );

    // Refused, and nothing changes: stale and missing revisions, a bad cap, a
    // currency that is not the workspace's, a number for the cap, a member
    // without policy:manage, an AI-excluded preset name.
    let refused = |status: StatusCode, body: &Value, code: &str, reason: &str| {
        assert_eq!(body["error"]["code"], code, "{body}");
        assert_eq!(body["error"]["reason"], reason, "{body}");
        assert!(status.is_client_error(), "{status}");
    };
    let attempt =
        |key: &'static str, payload: Value| cmd(&fx, "workflow.policy.apply_preset", key, payload);
    let (status, body) = attempt(
        "preset-stale",
        json!({"preset": "review_everything", "expected_policy_revision": 0}),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    refused(status, &body, "VERSION_CONFLICT", "stale_policy_revision");
    let (status, body) = attempt("preset-missing", json!({"preset": "review_everything"})).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    refused(
        status,
        &body,
        "VERSION_CONFLICT",
        "policy_revision_required",
    );
    for (key, cap, reason) in [
        ("preset-zero", "0", "cap_not_positive"),
        ("preset-long", "1.23456", "cap_too_precise"),
        ("preset-text", "abc", "cap_invalid"),
    ] {
        let (status, body) = attempt(
            key,
            json!({"preset": "routine_on_its_own", "cap": cap, "currency": "USD", "expected_policy_revision": 1}),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{cap}: {body}");
        refused(status, &body, "FORBIDDEN", reason);
    }
    let (status, body) = attempt(
        "preset-eur",
        json!({"preset": "routine_on_its_own", "cap": "10", "currency": "EUR", "expected_policy_revision": 1}),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    refused(status, &body, "FORBIDDEN", "currency_not_base");
    let (status, body) = attempt(
        "preset-number",
        json!({"preset": "routine_on_its_own", "cap": 5000, "currency": "USD", "expected_policy_revision": 1}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["error"]["field"], "cap", "{body}");
    let (status, body) = attempt(
        "preset-custom",
        json!({"preset": "custom", "expected_policy_revision": 1}),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    refused(status, &body, "FORBIDDEN", "preset_unknown");
    let (status, body) = as_token(
        clerk_token.clone(),
        "POST",
        "/api/v2/finance/commands/workflow.policy.apply_preset".into(),
        Some(json!({
            "idempotency_key": "preset-clerk",
            "payload": {"preset": "review_everything", "expected_policy_revision": 1}
        })),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    let (_, read) = get(&fx, "/api/v2/finance/reads/workflow/autonomy").await;
    assert_eq!(
        read["data"]["preset"], "routine_on_its_own",
        "nothing changed: {read}"
    );
    assert_eq!(read["data"]["revision"], 1);

    // Review everything again, at the current revision.
    let (status, body) = attempt(
        "preset-review",
        json!({"preset": "review_everything", "expected_policy_revision": 1}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["receipt"]["result"]["revision"], 2, "{body}");
    let (_, read) = get(&fx, "/api/v2/finance/reads/workflow/autonomy").await;
    assert_eq!(read["data"]["preset"], "review_everything", "{read}");

    // Coming up: an invoice overdue in the books is listed, typed and exact.
    let party = Uuid::new_v4();
    let command = Uuid::new_v4();
    let (header, item) = (Uuid::new_v4(), Uuid::new_v4());
    pool.execute_unprepared(&format!(
        "BEGIN; SET LOCAL session_replication_role = replica; \
         INSERT INTO {parties} (party_id, entity_id, display_name, party_kind, external_ref, status, \
           created_command_id, created_by_kind, created_by_id) \
         VALUES ('{party}','{entity}','Acme Traders','ORGANIZATION','acme','ACTIVE','{command}','USER','{owner}'); \
         INSERT INTO {ar} (open_item_id, entity_id, origin_header_id, party_id, book_id, document_number, \
           currency, original_amount, posted_date, due_date, control_account_id, control_account_number, \
           issue_journal_id, snapshot_digest, lifecycle, allocated_total, open_amount, created_command_id) \
         VALUES ('{item}','{entity}','{header}','{party}','{book}','INV-77','USD','1250.0000', \
           CURRENT_DATE - 33, CURRENT_DATE - 3, '{command}','1200','{command}','digest','OPEN','0.0000', \
           '1250.0000','{command}'); \
         COMMIT;",
        parties = fx.tenant.table("parties"),
        ar = fx.tenant.table("ar_open_items"),
        entity = fx.entity_id,
        book = fx.book_id,
        owner = fx.owner,
    ))
    .await
    .expect("an overdue invoice");
    let (status, page) = get(&fx, "/api/v2/finance/reads/reporting/coming_up").await;
    assert_eq!(status, StatusCode::OK, "{page}");
    let data = &page["data"];
    assert_eq!(data["days"], 14, "{page}");
    assert!(
        data["timezone"].is_string() && data["today"].is_string(),
        "{page}"
    );
    let items = data["items"].as_array().expect("items");
    assert_eq!(data["count"], items.len(), "{page}");
    let invoice = items
        .iter()
        .find(|i| i["key"] == format!("receivable_due:{item}"))
        .unwrap_or_else(|| panic!("the overdue invoice is listed: {page}"));
    assert_eq!(invoice["kind"], "receivable_due");
    assert_eq!(invoice["overdue"], true, "{invoice}");
    assert!(
        invoice["when_words"]
            .as_str()
            .unwrap()
            .starts_with("Overdue by "),
        "{invoice}"
    );
    assert_eq!(invoice["amount"], "1250.0000");
    assert_eq!(invoice["currency"], "USD");
    assert_eq!(invoice["title"], "Invoice INV-77 to Acme Traders");
    assert_eq!(
        invoice["open"],
        json!({"href_kind": "invoice", "id": header.to_string()})
    );
    assert_eq!(
        invoice["record"],
        json!({"kind": "invoice", "id": header.to_string()})
    );
    let dates: Vec<&str> = items.iter().map(|i| i["date"].as_str().unwrap()).collect();
    let mut sorted = dates.clone();
    sorted.sort_unstable();
    assert_eq!(dates, sorted, "ordered by date");

    // `days` is bounded and typed; a read without `ledger:read` is refused.
    let (status, page) = get(&fx, "/api/v2/finance/reads/reporting/coming_up?days=30").await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert_eq!(page["data"]["days"], 30);
    for bad in ["0", "91", "-3"] {
        let (status, body) = get(
            &fx,
            &format!("/api/v2/finance/reads/reporting/coming_up?days={bad}"),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{bad}: {body}");
        assert_eq!(body["error"]["field"], "days", "{body}");
    }
    let (status, body) = get(&fx, "/api/v2/finance/reads/reporting/coming_up?days=x").await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    let (status, body) = as_token(
        blind_token,
        "GET",
        "/api/v2/finance/reads/reporting/coming_up".into(),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(body["error"]["reason"], "scope:ledger:read", "{body}");
}

/// Phase 3h over HTTP: the notifications read and `workflow.inbox.mark_seen` are
/// advertised and typed. A suggestion that waits for the owner reads as new until
/// the owner marks the newest listed item seen; the cursor is clamped to the
/// server's time (a far-future time cannot hide what arrives next), never moves
/// back, replays under its key, and a bad or non-text time is a typed 400 that
/// writes nothing.
#[tokio::test]
async fn v2_inbox_state_and_mark_seen_are_typed_clamped_and_never_move_back() {
    use axum::http::StatusCode;
    use core_lib::auth::TenantContext;
    use core_lib::copilot::models::Suggestion;

    let Some(fx) = fixture("v2inbox").await else {
        return;
    };
    fx.harness
        .pool_conn()
        .await
        .execute_unprepared(&format!(
            "UPDATE {} SET migration_state = 'ACTIVE'",
            fx.tenant.table("legal_entity_profile")
        ))
        .await
        .expect("activate the canonical lane");
    let tctx = TenantContext {
        user_id: fx.owner.to_string(),
        tenant_id: fx.tenant.tenant_id.to_string(),
        schema_name: fx.tenant.schema.clone(),
        scopes: OWNER_PLUS.iter().map(|s| s.to_string()).collect(),
    };
    let suggest = |amount: &'static str| {
        let (registry, tctx) = (fx.harness.registry.clone(), tctx.clone());
        async move {
            core_lib::copilot::store::save_suggestion(
                &registry,
                &tctx,
                Suggestion::pending(
                    core_lib::copilot::engine::SUGGESTION_TYPE_JOURNAL_ENTRY,
                    json!({
                        "description": "inbox journal",
                        "value_date": "2026-06-15",
                        "lines": [
                            {"account_number": "1000", "debit": amount, "credit": "0.0000"},
                            {"account_number": "4000", "debit": "0.0000", "credit": amount}
                        ]
                    }),
                    None,
                ),
            )
            .await
            .expect("a pending suggestion")
        }
    };
    suggest("75.0000").await;

    // Advertised and typed.
    let (status, caps) = get(&fx, "/api/v2/finance/capabilities").await;
    assert_eq!(status, StatusCode::OK, "{caps}");
    let advertised = caps["operations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["operation"] == "workflow.inbox.mark_seen")
        .expect("workflow.inbox.mark_seen advertised");
    assert_eq!(advertised["available"], true, "{advertised}");
    assert_eq!(advertised["claim_required"], false, "{advertised}");
    let inventory = caps["inventory"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["operation"] == "workflow.inbox.mark_seen")
        .expect("in the inventory");
    assert_eq!(inventory["domain"], "workflow", "{inventory}");
    assert!(
        caps["reads"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["route"] == "/api/v2/finance/reads/workflow/inbox_state"),
        "{caps}"
    );

    // Nothing looked at yet: one item waits and it is new.
    let (status, state) = get(&fx, "/api/v2/finance/reads/workflow/inbox_state").await;
    assert_eq!(status, StatusCode::OK, "{state}");
    let data = &state["data"];
    assert_eq!(data["seen_through"], Value::Null, "{state}");
    assert_eq!(data["unseen_count"], 1, "{state}");
    assert_eq!(data["count"], 1, "{state}");
    let newest = data["newest"].as_array().expect("newest");
    assert_eq!(newest.len(), 1, "{state}");
    assert_eq!(newest[0]["kind"], "suggestion", "{state}");
    let created = newest[0]["created_at"]
        .as_str()
        .expect("created_at")
        .to_string();

    // Mark the newest listed item seen: nothing is new, nothing is hidden.
    let (status, body) = cmd(
        &fx,
        "workflow.inbox.mark_seen",
        "seen-1",
        json!({"seen_through": created}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["receipt"]["operation"], "workflow.inbox.mark_seen");
    assert_eq!(body["receipt"]["result"]["advanced"], true, "{body}");
    assert_eq!(body["receipt"]["result"]["seen_through"], created, "{body}");
    let (status, replay) = cmd(
        &fx,
        "workflow.inbox.mark_seen",
        "seen-1",
        json!({"seen_through": created}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{replay}");
    assert_eq!(replay["replayed"], true, "{replay}");
    let (_, state) = get(&fx, "/api/v2/finance/reads/workflow/inbox_state").await;
    assert_eq!(state["data"]["seen_through"], created, "{state}");
    assert_eq!(state["data"]["unseen_count"], 0, "{state}");
    assert_eq!(state["data"]["count"], 1, "seen hides nothing: {state}");

    // An earlier time moves nothing; a far-future time stops at the server's
    // time, so what arrives next still reads as new.
    let (status, body) = cmd(
        &fx,
        "workflow.inbox.mark_seen",
        "seen-earlier",
        json!({"seen_through": "2020-01-01T00:00:00+00:00"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["receipt"]["result"]["advanced"], false, "{body}");
    assert_eq!(body["receipt"]["result"]["seen_through"], created, "{body}");
    let (status, body) = cmd(
        &fx,
        "workflow.inbox.mark_seen",
        "seen-future",
        json!({"seen_through": "2999-01-01T00:00:00+00:00"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["receipt"]["result"]["advanced"], true, "{body}");
    let stored = chrono::DateTime::parse_from_rfc3339(
        body["receipt"]["result"]["seen_through"].as_str().unwrap(),
    )
    .expect("a timestamp");
    assert!(
        stored <= chrono::Utc::now(),
        "clamped to the server time: {body}"
    );
    suggest("80.0000").await;
    let (_, state) = get(&fx, "/api/v2/finance/reads/workflow/inbox_state").await;
    assert_eq!(state["data"]["unseen_count"], 1, "{state}");
    assert_eq!(state["data"]["count"], 2, "{state}");

    // A time that is not a time, or is a number, is a typed 400 and writes nothing.
    for (key, value) in [
        ("seen-text", json!("yesterday")),
        ("seen-number", json!(1795000000)),
    ] {
        let (status, body) = cmd(
            &fx,
            "workflow.inbox.mark_seen",
            key,
            json!({"seen_through": value}),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{key}: {body}");
        assert_eq!(body["error"]["field"], "seen_through", "{body}");
    }
    let (status, body) = cmd(&fx, "workflow.inbox.mark_seen", "seen-missing", json!({})).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    let (_, after) = get(&fx, "/api/v2/finance/reads/workflow/inbox_state").await;
    assert_eq!(
        after["data"]["seen_through"], state["data"]["seen_through"],
        "refused calls leave the cursor alone"
    );
}

#[tokio::test]
async fn v2_typed_contracts_recovery_and_isolation() {
    let Some(fx) = fixture("v2contracts").await else {
        return;
    };

    // Unauthenticated → 401 UNAUTHENTICATED, never silent passthrough.
    let (status, body) = request(
        &fx.router,
        "POST",
        "/api/v2/finance/commands/journal.post",
        None,
        None,
        None,
        Some(json!({"idempotency_key":"k","payload":{}})),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::UNAUTHORIZED, "{body}");
    assert_eq!(body["error"]["code"], "UNAUTHENTICATED");
    assert!(body["error"]["next_action"].is_string());

    // Missing idempotency_key → 400 INVALID_REQUEST naming the field.
    let (status, body) = request(
        &fx.router,
        "POST",
        "/api/v2/finance/commands/journal.post",
        Some(&fx.token),
        Some(fx.entity_id),
        Some(fx.book_id),
        Some(json!({"payload": {}})),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["error"]["code"], "INVALID_REQUEST");
    assert_eq!(body["error"]["field"], "idempotency_key");

    // Missing required spec field → INVALID_REQUEST naming the field.
    let (status, body) = cmd(
        &fx,
        "journal.post",
        "v2-missing-field",
        json!({
            "idempotency_key": "v2-missing-field",
            "description": "no date",
            "lines": [
                {"account_number": "1000", "debit": "10.0000", "credit": "0.0000"},
                {"account_number": "6000", "debit": "0.0000", "credit": "10.0000"}
            ]
        }),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["error"]["code"], "INVALID_REQUEST");
    assert_eq!(body["error"]["field"], "accounting_date");

    // Money strings still reach the kernel's exact parser — a non-decimal
    // debit comes back as a structured UNBALANCED_POSTING rejection with
    // code/reason/next_action, never a panic or a 500.
    let (status, body) = cmd(
        &fx,
        "journal.post",
        "v2-bad-money",
        json!({
            "idempotency_key": "v2-bad-money",
            "accounting_date": "2026-06-15",
            "description": "bad money",
            "lines": [
                {"account_number": "1000", "debit": "abc", "credit": "0.0000"},
                {"account_number": "6000", "debit": "0.0000", "credit": "10.0000"}
            ]
        }),
    )
    .await;
    assert_eq!(
        status,
        axum::http::StatusCode::UNPROCESSABLE_ENTITY,
        "{body}"
    );
    assert_eq!(body["error"]["code"], "UNBALANCED_POSTING");
    assert!(body["error"]["reason"].is_string() && body["error"]["next_action"].is_string());

    // Happy path — COMMITTED receipt + effects + stable ids.
    let posting = json!({
        "idempotency_key": "v2-journal-1",
        "accounting_date": "2026-06-15",
        "description": "owner capital",
        "lines": [
            {"account_number": "1000", "debit": "1200.0000", "credit": "0.0000"},
            {"account_number": "6000", "debit": "0.0000", "credit": "1200.0000"}
        ]
    });
    let (status, body) = cmd(&fx, "journal.post", "v2-journal-1", posting.clone()).await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    assert_eq!(body["receipt"]["operation"], "journal.post");
    assert_eq!(body["receipt"]["state"], "SUCCEEDED");
    assert_eq!(body["replayed"], false);
    let command_id = body["receipt"]["command_id"].as_str().unwrap().to_string();
    Uuid::parse_str(&command_id).expect("command_id is a uuid");
    assert!(body["receipt"]["payload_digest"].is_string());
    assert!(body["receipt"]["claim_id"].is_string(), "claim minted");
    assert!(body["effects"].is_array());

    // Replay: same key + same payload returns the recorded receipt verbatim —
    // no duplicate economic effect.
    let (status, replay) = cmd(&fx, "journal.post", "v2-journal-1", posting).await;
    assert_eq!(status, axum::http::StatusCode::OK, "{replay}");
    assert_eq!(replay["receipt"]["command_id"], command_id);
    assert_eq!(
        replay["replayed"], true,
        "recorded replay, not a re-commit: {replay}"
    );

    // Same key + changed payload → IDEMPOTENCY_CONFLICT (409).
    let mut changed = json!({
        "idempotency_key": "v2-journal-1",
        "accounting_date": "2026-06-15",
        "description": "different amount",
        "lines": [
            {"account_number": "1000", "debit": "9999.0000", "credit": "0.0000"},
            {"account_number": "6000", "debit": "0.0000", "credit": "9999.0000"}
        ]
    });
    let (status, body) = cmd(&fx, "journal.post", "v2-journal-1", changed.clone()).await;
    assert_eq!(status, axum::http::StatusCode::CONFLICT, "{body}");
    assert_eq!(body["error"]["code"], "IDEMPOTENCY_CONFLICT");
    changed.as_object_mut().unwrap().clear();

    // Command-result recovery — the response the client would have seen had
    // it disconnected: resolved by (operation, key) and by command_id.
    let (status, body) = get(&fx, "/api/v2/finance/outcomes/journal.post/v2-journal-1").await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    assert_eq!(body["receipt"]["command_id"], command_id);
    let (status, body) = get(&fx, &format!("/api/v2/finance/outcomes/by-id/{command_id}")).await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    assert_eq!(body["receipt"]["idempotency_key"], "v2-journal-1");
    // Stable business ids ride the receipt — the journal row the read models
    // expose is the one the command recorded.
    let journal_id = bid(&body, "journal").expect("journal business id");

    // Outcome for a never-seen key → NOT_FOUND (never a fabricated receipt).
    let (_, body) = get(&fx, "/api/v2/finance/outcomes/journal.post/never-seen").await;
    assert_eq!(body["found"], false);

    // Public reads agree with committed state — journal lines at exact money.
    let (status, body) = get(
        &fx,
        &format!("/api/v2/finance/reads/posting/get_journal?id={journal_id}"),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");

    let (status, body) = get(&fx, "/api/v2/finance/reads/core/accounts").await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    let accounts = body["data"]["items"].as_array().expect("items array");
    let bank = accounts
        .iter()
        .find(|a| a["account_number"] == "1000")
        .expect("account 1000");
    assert_eq!(bank["balance"], "1200.0000", "{bank}");

    // Watermark declares read freshness.
    let (status, body) = get(&fx, "/api/v2/finance/reads/core/book_head").await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    assert!(body["data"].is_object(), "{body}");

    // Deterministic capped pagination.
    let (status, body) = get(&fx, "/api/v2/finance/reads/core/journals?limit=10000").await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    let items = body["data"]["items"].as_array().expect("items");
    assert_eq!(items.len(), 1, "{body}");

    // Capability report is truthful: mounted ops, mount states, and an
    // explicit internal reason for ops that are worker/ingress kinds.
    let (status, body) = get(&fx, "/api/v2/finance/capabilities").await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    assert!(
        body["operations"].as_array().unwrap().len() >= 280,
        "{body}"
    );
    assert!(body["reads"].as_array().unwrap().len() >= 200);
    let journal_op = body["operations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["operation"] == "journal.post")
        .expect("journal.post advertised");
    assert_eq!(journal_op["available"], true, "{journal_op}");
    let inventory = body["inventory"].as_array().expect("inventory rows");
    assert!(inventory.len() >= 300);
    for row in inventory {
        let mounted = row["mounted"].as_bool().unwrap();
        let has_reason = row["unavailable_reason"].is_string();
        assert!(
            mounted || has_reason,
            "unmounted row must carry a reason: {row}"
        );
    }

    // HC-T11 — a second tenant resolves its own scope and cannot see or
    // mutate tenant A's books.
    let tenant_b = fx.harness.pool_tenant("v2other").await;
    let user_b = Uuid::new_v4();
    fx.harness
        .registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.users (id,email,password_hash,first_name,last_name) \
             VALUES ('{user_b}','{user_b}@v2.test','!external-auth','','') \
             ON CONFLICT (id) DO NOTHING"
        ))
        .await
        .unwrap();
    fx.harness
        .registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.tenant_assignments \
             (user_id,tenant_id,assigned_role,granted_scopes) \
             VALUES ('{user_b}','{}','COMPANY_OWNER',\
             ARRAY[{}]::text[])",
            tenant_b.tenant_id,
            OWNER_PLUS
                .iter()
                .map(|s| format!("'{s}'"))
                .collect::<Vec<_>>()
                .join(",")
        ))
        .await
        .unwrap();
    let token_b = mint(user_b, &tenant_b, OWNER_PLUS);

    // Tenant B pinned at tenant A's entity → the catalog binding check denies
    // resolution (the entity belongs to a different tenant_id).
    let (status, body) = request(
        &fx.router,
        "POST",
        "/api/v2/finance/commands/journal.post",
        Some(&token_b),
        Some(fx.entity_id),
        Some(fx.book_id),
        Some(json!({"idempotency_key":"x","payload":{}})),
    )
    .await;
    assert!(
        status == axum::http::StatusCode::FORBIDDEN || status == axum::http::StatusCode::NOT_FOUND,
        "cross-tenant entity pin must fail closed: {status} {body}"
    );
    // Tenant B's own scope sees none of tenant A's journals.
    let (status, body) = request(
        &fx.router,
        "GET",
        "/api/v2/finance/reads/core/journals",
        Some(&token_b),
        None,
        None,
        None,
    )
    .await;
    assert!(
        status == axum::http::StatusCode::OK
            || status == axum::http::StatusCode::FORBIDDEN
            || status == axum::http::StatusCode::NOT_FOUND,
        "{status} {body}"
    );
    if status == axum::http::StatusCode::OK {
        assert_eq!(body["data"]["items"].as_array().unwrap().len(), 0, "{body}");
    }
}

// ---------------------------------------------------------------------------
// sme_public_journeys — money-in through the public surface only
// ---------------------------------------------------------------------------

#[tokio::test]
async fn v2_sme_money_in_journey() {
    let Some(fx) = fixture("v2moneyin").await else {
        return;
    };

    // 0. Active INVOICE series — document numbering needs one before issue.
    let (status, body) = cmd(
        &fx,
        "commercial.document_series.upsert",
        "j-series-1",
        json!({
            "kind": "INVOICE",
            "code": "INV-STD",
            "label": "Standard invoices",
            "prefix": "INV-",
            "fiscal_profile": "STRICT",
            "numbering_scope": "CONTINUOUS",
            "next_number_start": 1,
            "requires_approval": false,
            "is_active": true
        }),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");

    // Role map — the issue/materialize journals resolve control accounts by
    // role, never by number heuristics.
    let (accounts_status, accounts) = get(&fx, "/api/v2/finance/reads/core/accounts").await;
    assert_eq!(accounts_status, axum::http::StatusCode::OK, "{accounts}");
    let acct = |num: &str| -> String {
        accounts["data"]["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["account_number"] == num)
            .and_then(|a| a["id"].as_str())
            .expect("chart account")
            .to_string()
    };
    for (role, num) in [
        ("AR_CONTROL", "1200"),
        ("AP_CONTROL", "2000"),
        ("REVENUE_DEFAULT", "4000"),
        ("EXPENSE_DEFAULT", "5000"),
        ("CUSTOMER_ADVANCE", "6000"),
        ("SUSPENSE", "6000"),
    ] {
        let (status, body) = cmd(
            &fx,
            "commercial.account_role.map",
            &format!("j-role-{role}"),
            json!({
                "book_id": fx.book_id.to_string(),
                "account_role": role,
                "account_id": acct(num),
                "currency": "USD",
                "priority": 0
            }),
        )
        .await;
        assert_eq!(status, axum::http::StatusCode::OK, "{role}: {body}");
    }

    // 1. Party — the customer master record.
    let (status, body) = cmd(
        &fx,
        "commercial.party.create",
        "j-party-1",
        json!({
            "display_name": "Acme Retail",
            "party_kind": "ORGANIZATION",
            "notes": "journey customer",
            "roles": ["CUSTOMER"],
            "addresses": [],
            "channels": [],
            "tax_identities": []
        }),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    let party_id = body["receipt"]["result"]["party_id"]
        .as_str()
        .map(str::to_string)
        .or_else(|| bid(&body, "COMMERCIAL_PARTY"))
        .or_else(|| bid(&body, "PARTY"))
        .expect("party id");

    // 2. Draft invoice — one line, exact money strings.
    let (status, body) = cmd(
        &fx,
        "commercial.document.draft",
        "j-draft-1",
        json!({
            "kind": "INVOICE",
            "party_id": party_id,
            "book_id": fx.book_id.to_string(),
            "currency": "USD",
            "memo": "journey invoice",
            "source_channel": "API",
            "lines": [{
                "description": "service",
                "quantity": "2",
                "unit_price": "150.0000"
            }]
        }),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    let header_id = body["receipt"]["result"]["header_id"]
        .as_str()
        .map(str::to_string)
        .or_else(|| bid(&body, "COMMERCIAL_DOCUMENT"))
        .expect("header id");

    // The draft row version is read back — the issue command binds it.
    let (status, header) = get(
        &fx,
        &format!("/api/v2/finance/reads/commercial/get_header?header_id={header_id}"),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{header}");
    let version = header["data"]["row_version"]
        .as_i64()
        .or_else(|| header["data"]["header"]["row_version"].as_i64())
        .or_else(|| header["data"]["version"].as_i64())
        .unwrap_or(1);

    // 3. Issue — posts the revenue journal in the bound period.
    let (status, body) = cmd(
        &fx,
        "commercial.document.issue",
        "j-issue-1",
        json!({
            "header_id": header_id,
            "expected_version": version,
            "book_id": fx.book_id.to_string(),
            "accounting_date": "2026-06-20"
        }),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    assert_eq!(body["receipt"]["state"], "SUCCEEDED");

    // 4. Materialize the issued invoice into an AR open item.
    let (status, body) = cmd(
        &fx,
        "receivables.open_item.materialize",
        "j-materialize-1",
        json!({ "header_id": header_id }),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    let open_item_id = body["receipt"]["result"]["open_item_id"]
        .as_str()
        .map(str::to_string)
        .or_else(|| bid(&body, "AR_OPEN_ITEM"))
        .expect("open item id");

    // 5. Bank account — the receipt's funding account.
    let ledger_account: Value = get(&fx, "/api/v2/finance/reads/core/accounts").await.1;
    let bank_gl = ledger_account["data"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["account_number"] == "1000")
        .and_then(|a| a["id"].as_str())
        .map(|s| s.to_string());
    let (status, body) = cmd(
        &fx,
        "banking.account.open",
        "j-bank-1",
        json!({
            "account_key": "main-checking",
            "display_name": "Main checking",
            "currency": "USD",
            "external_ref_masked": "****1234",
            "connector": "MANUAL",
            "posting_role": "LEDGER",
            "ledger_account_id": bank_gl.clone()
        }),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    let bank_account_id = body["receipt"]["result"]["bank_account_id"]
        .as_str()
        .or_else(|| body["receipt"]["result"]["account_id"].as_str())
        .map(str::to_string)
        .or_else(|| bid(&body, "bank_accounts"))
        .expect("bank account id");
    assert!(Uuid::parse_str(&bank_account_id).is_ok());
    // The receipt's funding account is the GL cash account on the chart,
    // bound to the bank account row via ledger_account_id.
    let funding_account_id = bank_gl.expect("chart id for 1000");

    // 6. Receipt — declared arrival, deliberately unallocated.
    let (status, body) = cmd(
        &fx,
        "payments.receipt.record",
        "j-receipt-1",
        json!({
            "source_ref": "wire-acme-001",
            "amount": "300.0000",
            "currency": "USD",
            "party_id": party_id,
            "book_id": fx.book_id.to_string(),
            "funding_account_id": funding_account_id,
            "accounting_date": "2026-06-21",
            "channel": "MANUAL",
            "targets": []
        }),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");

    // 7. Allocate the receipt's residual onto the open item.
    let (status, body) = cmd(
        &fx,
        "receivables.allocation.apply",
        "j-apply-1",
        json!({
            "source": {
                "kind": "receipt",
                "source_ref": "wire-acme-001",
                "declared_total": "300.0000",
                "accounting_date": "2026-06-21"
            },
            "targets": [{"open_item_id": open_item_id, "amount": "300.0000"}]
        }),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");

    // 8. Read-back — the open item is settled at exact money.
    let (status, body) = get(
        &fx,
        &format!("/api/v2/finance/reads/receivables/get_open_item?open_item_id={open_item_id}"),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    let item = &body["data"]["item"];
    assert_eq!(item["open_amount"], "0.0000", "{body}");
    assert_eq!(item["allocated_total"], "300.0000", "{body}");
    assert_eq!(item["lifecycle"], "SETTLED", "{body}");

    // 9. Every step above carries a recoverable outcome — spot-check the
    // receipt commit against the recovery surface.
    let (status, body) = get(
        &fx,
        "/api/v2/finance/outcomes/payments.receipt.record/j-receipt-1",
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    assert_eq!(body["receipt"]["state"], "SUCCEEDED");

    // 10. Replaying the receipt command verbatim returns the recorded
    // receipt — no second economic effect.
    let (status, replay) = cmd(
        &fx,
        "payments.receipt.record",
        "j-receipt-1",
        json!({
            "source_ref": "wire-acme-001",
            "amount": "300.0000",
            "currency": "USD",
            "party_id": party_id,
            "book_id": fx.book_id.to_string(),
            "funding_account_id": funding_account_id,
            "accounting_date": "2026-06-21",
            "channel": "MANUAL",
            "targets": []
        }),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{replay}");
    assert_eq!(
        replay["receipt"]["command_id"],
        body["receipt"]["command_id"]
    );
    assert_eq!(replay["replayed"], true);
}

// ---------------------------------------------------------------------------
// hc10e — advance↔control reclass on lane-level allocation.apply/reverse
// ---------------------------------------------------------------------------

/// Same as [`cmd`] but lets the caller pick the bearer identity — the
/// bill approval needs a second user (submitter ≠ approver).
async fn cmd_as(
    fx: &Fx,
    token: &str,
    op: &str,
    key: &str,
    payload: Value,
) -> (axum::http::StatusCode, Value) {
    request(
        &fx.router,
        "POST",
        &format!("/api/v2/finance/commands/{op}"),
        Some(token),
        Some(fx.entity_id),
        Some(fx.book_id),
        Some(json!({ "idempotency_key": key, "payload": payload })),
    )
    .await
}

/// Percent-encode a `?spec=` JSON value without pulling a urlencode dep.
fn url_enc(raw: &str) -> String {
    let mut out = String::new();
    for b in raw.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// `GET /api/v2/finance/reads/reporting/control_tie_out` for the whole
/// book at the test cutoff — returns the `data` payload.
async fn control_tie_out(fx: &Fx) -> Value {
    let spec = json!({ "as_of": "2026-06-30", "book_id": fx.book_id.to_string() });
    let (status, body) = get(
        fx,
        &format!(
            "/api/v2/finance/reads/reporting/control_tie_out?spec={}",
            url_enc(&spec.to_string())
        ),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    body["data"].clone()
}

/// The one tie-out row for a side — the exact numbers a clean book shows.
fn tie_out_row(tie: &Value, side: &str) -> Value {
    tie["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["side"].as_str() == Some(side))
        .unwrap_or_else(|| panic!("{side} row missing: {tie}"))
        .clone()
}

/// `commercial.party.create` with the minimal journey payload.
async fn create_party(fx: &Fx, tag: &str, name: &str, roles: Vec<&str>) -> String {
    let (status, body) = cmd(
        fx,
        "commercial.party.create",
        tag,
        json!({
            "display_name": name,
            "party_kind": "ORGANIZATION",
            "notes": name,
            "roles": roles,
            "addresses": [],
            "channels": [],
            "tax_identities": []
        }),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{tag}: {body}");
    body["receipt"]["result"]["party_id"]
        .as_str()
        .map(str::to_string)
        .or_else(|| bid(&body, "COMMERCIAL_PARTY"))
        .or_else(|| bid(&body, "PARTY"))
        .expect("party id")
}

/// `commercial.document.draft` + `commercial.document.issue` — returns
/// the issued header id.
async fn draft_issue(
    fx: &Fx,
    tag: &str,
    kind: &str,
    party_id: &str,
    price: &str,
    date: &str,
) -> String {
    let (status, body) = cmd(
        fx,
        "commercial.document.draft",
        &format!("{tag}-draft"),
        json!({
            "kind": kind,
            "party_id": party_id,
            "book_id": fx.book_id.to_string(),
            "currency": "USD",
            "memo": tag,
            "source_channel": "API",
            "lines": [{
                "description": "service",
                "quantity": "1",
                "unit_price": price
            }]
        }),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{tag} draft: {body}");
    let header_id = body["receipt"]["result"]["header_id"]
        .as_str()
        .map(str::to_string)
        .or_else(|| bid(&body, "COMMERCIAL_DOCUMENT"))
        .expect("header id");
    let (status, header) = get(
        fx,
        &format!("/api/v2/finance/reads/commercial/get_header?header_id={header_id}"),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{tag} header: {header}");
    let version = header["data"]["row_version"]
        .as_i64()
        .or_else(|| header["data"]["header"]["row_version"].as_i64())
        .or_else(|| header["data"]["version"].as_i64())
        .unwrap_or(1);
    let (status, body) = cmd(
        fx,
        "commercial.document.issue",
        &format!("{tag}-issue"),
        json!({
            "header_id": header_id,
            "expected_version": version,
            "book_id": fx.book_id.to_string(),
            "accounting_date": date
        }),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{tag} issue: {body}");
    header_id
}

/// HC10-E — `receivables.allocation.apply` / `payables.allocation.apply`
/// on payment-sourced settlements must post the SAME advance↔control
/// reclass `payments.unapplied.apply` posts (GL was diverging: AR control
/// kept the issued amount after the item settled). The reclass must also
/// unwind through `*.allocation.reverse`. A document-sourced allocation
/// (credit note → invoice) carries no parked cash and must post nothing.
#[tokio::test]
async fn v2_allocation_reclass_tie_out() {
    let Some(fx) = fixture("v2reclass").await else {
        return;
    };
    const OK: axum::http::StatusCode = axum::http::StatusCode::OK;

    // Numbering series for every document kind the journey issues.
    for (kind, code, prefix) in [
        ("INVOICE", "INV-STD", "INV-"),
        ("BILL", "BILL-STD", "BILL-"),
        ("CREDIT_NOTE", "CN-STD", "CN-"),
    ] {
        let (status, body) = cmd(
            &fx,
            "commercial.document_series.upsert",
            &format!("rc-series-{code}"),
            json!({
                "kind": kind,
                "code": code,
                "label": code,
                "prefix": prefix,
                "fiscal_profile": "STRICT",
                "numbering_scope": "CONTINUOUS",
                "next_number_start": 1,
                "requires_approval": false,
                "is_active": true
            }),
        )
        .await;
        assert_eq!(status, axum::http::StatusCode::OK, "{kind}: {body}");
    }

    // Role map — the reclass legs resolve advance/control accounts by
    // role. VENDOR_ADVANCE shares the minimal chart's 6000 catch-all.
    let (accounts_status, accounts) = get(&fx, "/api/v2/finance/reads/core/accounts").await;
    assert_eq!(accounts_status, OK, "{accounts}");
    let acct = |num: &str| -> String {
        accounts["data"]["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["account_number"] == num)
            .and_then(|a| a["id"].as_str())
            .expect("chart account")
            .to_string()
    };
    for (role, num) in [
        ("AR_CONTROL", "1200"),
        ("AP_CONTROL", "2000"),
        ("REVENUE_DEFAULT", "4000"),
        ("EXPENSE_DEFAULT", "5000"),
        ("CUSTOMER_ADVANCE", "6000"),
        ("VENDOR_ADVANCE", "6000"),
        ("SUSPENSE", "6000"),
    ] {
        let (status, body) = cmd(
            &fx,
            "commercial.account_role.map",
            &format!("rc-role-{role}"),
            json!({
                "book_id": fx.book_id.to_string(),
                "account_role": role,
                "account_id": acct(num),
                "currency": "USD",
                "priority": 0
            }),
        )
        .await;
        assert_eq!(status, axum::http::StatusCode::OK, "{role}: {body}");
    }

    // Customer + vendor parties.
    let customer_id = create_party(&fx, "rc-party-c", "Acme Retail", vec!["CUSTOMER"]).await;
    let vendor_id = create_party(&fx, "rc-party-v", "Globex Supply", vec!["VENDOR"]).await;

    // Bank account — the money events' funding account.
    let bank_gl = acct("1000");
    let (status, body) = cmd(
        &fx,
        "banking.account.open",
        "rc-bank-1",
        json!({
            "account_key": "main-checking",
            "display_name": "Main checking",
            "currency": "USD",
            "external_ref_masked": "****1234",
            "connector": "MANUAL",
            "posting_role": "LEDGER",
            "ledger_account_id": bank_gl.clone()
        }),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    let funding_account_id = bank_gl;

    // ============================ AR leg ==============================
    // Invoice 300 → item; receipt 300 parked fully in customer advance.
    let inv1 = draft_issue(
        &fx,
        "rc-inv1",
        "INVOICE",
        &customer_id,
        "300.0000",
        "2026-06-20",
    )
    .await;
    let (status, body) = cmd(
        &fx,
        "receivables.open_item.materialize",
        "rc-mat-1",
        json!({ "header_id": inv1 }),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    let ar_item = body["receipt"]["result"]["open_item_id"]
        .as_str()
        .map(str::to_string)
        .or_else(|| bid(&body, "AR_OPEN_ITEM"))
        .expect("ar open item");

    let (status, body) = cmd(
        &fx,
        "payments.receipt.record",
        "rc-receipt-1",
        json!({
            "source_ref": "wire-acme-001",
            "amount": "300.0000",
            "currency": "USD",
            "party_id": customer_id,
            "book_id": fx.book_id.to_string(),
            "funding_account_id": funding_account_id,
            "accounting_date": "2026-06-21",
            "channel": "MANUAL",
            "targets": []
        }),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");

    // The defect: allocating the parked receipt through the lane-level
    // apply posted no money leg — AR control stayed 300 over expected 0.
    let (status, body) = cmd(
        &fx,
        "receivables.allocation.apply",
        "rc-apply-1",
        json!({
            "source": {
                "kind": "receipt",
                "source_ref": "wire-acme-001",
                "declared_total": "300.0000",
                "accounting_date": "2026-06-21"
            },
            "targets": [{"open_item_id": ar_item, "amount": "300.0000"}]
        }),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    let ar_alloc = body["receipt"]["result"]["allocations"][0]["allocation_id"]
        .as_str()
        .map(str::to_string)
        .or_else(|| bid(&body, "AR_ALLOCATION"))
        .expect("ar allocation id");
    assert!(
        body["receipt"]["result"]["journal_id"].is_string(),
        "reclass journal must post on payment-sourced apply: {body}"
    );
    assert!(
        body["receipt"]["result"]["payment_id"].is_string(),
        "the payment record must be reported: {body}"
    );

    let tie = control_tie_out(&fx).await;
    let ar = tie_out_row(&tie, "AR");
    assert_eq!(ar["gl_balance"].as_str().unwrap(), "0.0000", "{tie}");
    assert_eq!(ar["expected"].as_str().unwrap(), "0.0000", "{tie}");
    assert_eq!(ar["difference"].as_str().unwrap(), "0.0000", "{tie}");
    assert!(tie["clean"].as_bool().unwrap(), "{tie}");

    // Reversal re-parks the cash — control owes again and reconcile holds.
    let (status, body) = cmd(
        &fx,
        "receivables.allocation.reverse",
        "rc-rev-1",
        json!({
            "allocation_id": ar_alloc,
            "book_id": fx.book_id.to_string(),
            "accounting_date": "2026-06-22"
        }),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    assert!(
        body["receipt"]["result"]["journal_id"].is_string(),
        "reclass journal must post on payment-sourced reverse: {body}"
    );
    let tie = control_tie_out(&fx).await;
    let ar = tie_out_row(&tie, "AR");
    assert_eq!(ar["gl_balance"].as_str().unwrap(), "300.0000", "{tie}");
    assert_eq!(ar["expected"].as_str().unwrap(), "300.0000", "{tie}");
    assert_eq!(ar["difference"].as_str().unwrap(), "0.0000", "{tie}");
    let (status, body) = get(
        &fx,
        &format!("/api/v2/finance/reads/receivables/get_open_item?open_item_id={ar_item}"),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    assert_eq!(body["data"]["item"]["open_amount"], "300.0000", "{body}");
    assert_eq!(body["data"]["item"]["lifecycle"], "OPEN", "{body}");

    // ============================ AP leg ==============================
    // Bill 200 → register (needs a DRAFT header) → submit → decide
    // (approver ≠ submitter) → post (posts DR expense / CR AP control +
    // materializes the item); vendor payment 200 parked in vendor
    // advance.
    let (status, body) = cmd(
        &fx,
        "commercial.document.draft",
        "rc-bill1-draft",
        json!({
            "kind": "BILL",
            "party_id": vendor_id,
            "book_id": fx.book_id.to_string(),
            "currency": "USD",
            "memo": "rc-bill1",
            "source_channel": "API",
            "lines": [{
                "description": "service",
                "quantity": "1",
                "unit_price": "200.0000"
            }]
        }),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "bill draft: {body}");
    let bill1 = body["receipt"]["result"]["header_id"]
        .as_str()
        .map(str::to_string)
        .or_else(|| bid(&body, "COMMERCIAL_DOCUMENT"))
        .expect("bill header id");
    let (status, body) = cmd(
        &fx,
        "payables.bill.register",
        "rc-breg-1",
        json!({
            "header_id": bill1,
            "vendor_reference": "VND-1001",
            "vendor_invoice_date": "2026-06-15",
            "allow_ref_collision": false
        }),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    let bill_id = body["receipt"]["result"]["bill"]["bill_id"]
        .as_str()
        .map(str::to_string)
        .or_else(|| bid(&body, "AP_BILL"))
        .expect("bill id");

    let (status, body) = cmd(
        &fx,
        "payables.bill.submit",
        "rc-bsub-1",
        json!({
            "bill_id": bill_id,
            "accounting_date": "2026-06-20"
        }),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");

    // SoD: a second owner identity approves what the submitter filed.
    let approver = Uuid::new_v4();
    fx.harness
        .registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.users (id,email,password_hash,first_name,last_name) \
             VALUES ('{approver}','{approver}@v2.test','!external-auth','','') \
             ON CONFLICT (id) DO NOTHING"
        ))
        .await
        .expect("catalog user");
    let scopes_sql = OWNER_PLUS
        .iter()
        .map(|s| format!("'{s}'"))
        .collect::<Vec<_>>()
        .join(",");
    fx.harness
        .registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.tenant_assignments \
             (user_id,tenant_id,assigned_role,granted_scopes) \
             VALUES ('{approver}','{}','COMPANY_OWNER',\
             ARRAY[{scopes_sql}]::text[])",
            fx.tenant.tenant_id
        ))
        .await
        .expect("catalog assign");
    fx.harness
        .registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.entity_memberships \
             (entity_id,user_id,role,granted_scopes,tenant_assignment_id) \
             SELECT '{}','{approver}','COMPANY_OWNER',\
             ARRAY[{scopes_sql}]::text[],ta.id \
             FROM global_catalog.tenant_assignments ta \
             WHERE ta.user_id='{approver}' AND ta.tenant_id='{}'",
            fx.entity_id, fx.tenant.tenant_id
        ))
        .await
        .expect("entity membership");
    let approver_token = mint(approver, &fx.tenant, OWNER_PLUS);

    let (status, body) = cmd_as(
        &fx,
        &approver_token,
        "payables.bill.decide",
        "rc-bdec-1",
        json!({
            "bill_id": bill_id,
            "decision": "APPROVE",
            "reason": "hc10e journey"
        }),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");

    let (status, body) = cmd(
        &fx,
        "payables.bill.post",
        "rc-bpost-1",
        json!({
            "bill_id": bill_id,
            "header_id": bill1,
            "book_id": fx.book_id.to_string(),
            "accounting_date": "2026-06-20",
            "expected_version": 1
        }),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");

    let (status, body) = get(
        &fx,
        &format!("/api/v2/finance/reads/payables/get_open_item_by_header?origin_header_id={bill1}"),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    let ap_item = body["data"]["item"]["open_item_id"]
        .as_str()
        .or_else(|| body["data"]["open_item_id"].as_str())
        .map(str::to_string)
        .expect("ap open item");

    let (status, body) = cmd(
        &fx,
        "payments.payment.record",
        "rc-payment-1",
        json!({
            "source_ref": "ach-globex-001",
            "amount": "200.0000",
            "currency": "USD",
            "party_id": vendor_id,
            "book_id": fx.book_id.to_string(),
            "funding_account_id": funding_account_id,
            "accounting_date": "2026-06-21",
            "channel": "MANUAL",
            "beneficiary_id": null,
            "targets": []
        }),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");

    let (status, body) = cmd(
        &fx,
        "payables.allocation.apply",
        "rc-papply-1",
        json!({
            "source": {
                "kind": "payment",
                "source_ref": "ach-globex-001",
                "declared_total": "200.0000",
                "accounting_date": "2026-06-21",
                "beneficiary_id": null
            },
            "targets": [{"open_item_id": ap_item, "amount": "200.0000"}]
        }),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    let ap_alloc = body["receipt"]["result"]["allocations"][0]["allocation_id"]
        .as_str()
        .map(str::to_string)
        .or_else(|| bid(&body, "AP_ALLOCATION"))
        .expect("ap allocation id");
    assert!(
        body["receipt"]["result"]["journal_id"].is_string(),
        "reclass journal must post on payment-sourced apply: {body}"
    );

    let tie = control_tie_out(&fx).await;
    let ap = tie_out_row(&tie, "AP");
    assert_eq!(ap["gl_balance"].as_str().unwrap(), "0.0000", "{tie}");
    assert_eq!(ap["expected"].as_str().unwrap(), "0.0000", "{tie}");
    assert_eq!(ap["difference"].as_str().unwrap(), "0.0000", "{tie}");
    assert!(tie["clean"].as_bool().unwrap(), "{tie}");

    let (status, body) = cmd(
        &fx,
        "payables.allocation.reverse",
        "rc-prev-1",
        json!({
            "allocation_id": ap_alloc,
            "book_id": fx.book_id.to_string(),
            "accounting_date": "2026-06-22"
        }),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    assert!(
        body["receipt"]["result"]["journal_id"].is_string(),
        "reclass journal must post on payment-sourced reverse: {body}"
    );
    let tie = control_tie_out(&fx).await;
    let ap = tie_out_row(&tie, "AP");
    assert_eq!(ap["gl_balance"].as_str().unwrap(), "200.0000", "{tie}");
    assert_eq!(ap["expected"].as_str().unwrap(), "200.0000", "{tie}");
    assert_eq!(ap["difference"].as_str().unwrap(), "0.0000", "{tie}");

    // ================== non-payment-sourced: no reclass ==================
    // Invoice 50 + credit note 50 — a document-to-document allocation.
    // The credit's GL leg posted at issue (settlement_held); applying it
    // must add NO journal — nothing was ever parked in advance.
    let inv2 = draft_issue(
        &fx,
        "rc-inv2",
        "INVOICE",
        &customer_id,
        "50.0000",
        "2026-06-20",
    )
    .await;
    let (status, body) = cmd(
        &fx,
        "receivables.open_item.materialize",
        "rc-mat-2",
        json!({ "header_id": inv2 }),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    let ar_item2 = body["receipt"]["result"]["open_item_id"]
        .as_str()
        .map(str::to_string)
        .or_else(|| bid(&body, "AR_OPEN_ITEM"))
        .expect("ar open item 2");
    // The credit note is a correction kind — it references the issued
    // invoice it settles (document-to-document, no cash parked).
    let (status, body) = cmd(
        &fx,
        "commercial.document.draft",
        "rc-cn1-draft",
        json!({
            "kind": "CREDIT_NOTE",
            "party_id": customer_id,
            "book_id": fx.book_id.to_string(),
            "currency": "USD",
            "memo": "rc-cn1",
            "source_channel": "API",
            "original_header_id": inv2,
            "lines": [{
                "description": "service",
                "quantity": "1",
                "unit_price": "50.0000"
            }]
        }),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "cn draft: {body}");
    let cn = body["receipt"]["result"]["header_id"]
        .as_str()
        .map(str::to_string)
        .or_else(|| bid(&body, "COMMERCIAL_DOCUMENT"))
        .expect("credit note header id");
    let (status, header) = get(
        &fx,
        &format!("/api/v2/finance/reads/commercial/get_header?header_id={cn}"),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "cn header: {header}");
    let cn_version = header["data"]["row_version"]
        .as_i64()
        .or_else(|| header["data"]["header"]["row_version"].as_i64())
        .or_else(|| header["data"]["version"].as_i64())
        .unwrap_or(1);
    let (status, body) = cmd(
        &fx,
        "commercial.document.issue",
        "rc-cn1-issue",
        json!({
            "header_id": cn,
            "expected_version": cn_version,
            "book_id": fx.book_id.to_string(),
            "accounting_date": "2026-06-20"
        }),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "cn issue: {body}");

    let (status, body) = cmd(
        &fx,
        "receivables.allocation.apply",
        "rc-cnapply-1",
        json!({
            "source": { "kind": "credit_note", "credit_header_id": cn },
            "targets": [{"open_item_id": ar_item2, "amount": "50.0000"}]
        }),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    assert!(
        body["receipt"]["result"]["journal_id"].is_null(),
        "no reclass may post for a document-sourced allocation: {body}"
    );
    assert!(
        body["receipt"]["result"]["payment_id"].is_null(),
        "no payment record exists for a credit note: {body}"
    );
    let tie = control_tie_out(&fx).await;
    let ar = tie_out_row(&tie, "AR");
    assert_eq!(ar["difference"].as_str().unwrap(), "0.0000", "{tie}");
    assert!(tie["clean"].as_bool().unwrap(), "{tie}");
}

// ---------------------------------------------------------------------------
// HC11-C — the v1-era reporting computations remounted as canonical reads,
// plus the commercial contact list the SPA's customers/vendors pages use.
// ---------------------------------------------------------------------------

/// Seed the legacy `contacts` table (it predates the canonical schema set —
/// the template migration owns it, so the fixture creates it verbatim) plus
/// one canonical party, then prove `reads/commercial/list_contacts` is
/// canonical only (roadmap phase 4): legacy rows do not list until
/// `commercial.contacts.import` claims them as editable parties, and a party
/// merged into another does not list at all.
#[tokio::test]
async fn v2_commercial_list_contacts_is_canonical_only() {
    let Some(fx) = fixture("v2contacts").await else {
        return;
    };

    let pool = fx.harness.pool_conn().await;
    pool.execute_unprepared(&format!(
        r#"CREATE TABLE IF NOT EXISTS {t} (
            id UUID PRIMARY KEY DEFAULT uuid_generate_v4(),
            kind VARCHAR(8) NOT NULL CHECK (kind IN ('CUSTOMER', 'VENDOR')),
            name VARCHAR(255) NOT NULL,
            email VARCHAR(255),
            phone VARCHAR(63),
            notes TEXT NOT NULL DEFAULT '',
            is_active BOOLEAN NOT NULL DEFAULT TRUE,
            created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
            updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
        );
        CREATE INDEX IF NOT EXISTS contacts_kind_name ON {t}(kind, name, id);"#,
        t = fx.tenant.table("contacts")
    ))
    .await
    .expect("contacts DDL");
    pool.execute_unprepared(&format!(
        "INSERT INTO {t} (kind, name, email, notes) VALUES \
         ('CUSTOMER', 'Ada Supplies', 'ada@example.com', 'net 30'), \
         ('VENDOR', 'Bob Foundry', NULL, 'cast parts')",
        t = fx.tenant.table("contacts")
    ))
    .await
    .expect("contacts seed");

    // One canonical party via the command wire — joins the same list.
    let (status, body) = cmd(
        &fx,
        "commercial.party.create",
        "hc11c-party-1",
        json!({
            "display_name": "Canonical Corp",
            "party_kind": "ORGANIZATION",
            "notes": "direct",
            "roles": ["CUSTOMER"],
            "addresses": [],
            "channels": [{"channel_key": "email", "channel": "EMAIL",
                          "channel_value": "hi@canonical.example", "is_primary": true}],
            "tax_identities": []
        }),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    assert_eq!(body["state"], "SUCCEEDED", "{body}");

    // Before import: the legacy CUSTOMER row does not list; only parties do.
    let (status, body) = get(
        &fx,
        "/api/v2/finance/reads/commercial/list_contacts?kind=CUSTOMER",
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    assert_eq!(body["ok"], true);
    let items = body["data"]["items"].as_array().expect("items array");
    assert!(
        items.iter().all(|c| c["name"] != "Ada Supplies"),
        "the legacy table is no longer read by the list: {items:?}"
    );
    let canon = items
        .iter()
        .find(|c| c["name"] == "Canonical Corp")
        .expect("canonical party row");
    assert!(canon["party_id"].is_string());
    assert_eq!(canon["email"], "hi@canonical.example");
    // Kind filter excludes the VENDOR row entirely.
    assert!(
        items.iter().all(|c| c["kind"] == "CUSTOMER"),
        "kind filter: {items:?}"
    );

    // The import sweep claims the legacy rows into parties…
    let (status, body) = cmd(
        &fx,
        "commercial.contacts.import",
        "hc11c-import-1",
        json!({"limit": 100}),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    assert_eq!(body["state"], "SUCCEEDED", "{body}");

    // …and they re-list mapped, editable via party.update.
    let (status, body) = get(
        &fx,
        "/api/v2/finance/reads/commercial/list_contacts?kind=CUSTOMER",
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    let items = body["data"]["items"].as_array().expect("items array");
    let ada = items
        .iter()
        .find(|c| c["name"] == "Ada Supplies")
        .expect("mapped customer row");
    assert!(ada["party_id"].is_string(), "mapped post-import: {ada}");
    assert!(ada["row_version"].is_number());

    // Deactivate flows through party.update — the canonical delete.
    let pid = ada["party_id"].as_str().unwrap();
    let (status, body) = cmd(
        &fx,
        "commercial.party.update",
        "hc11c-deact-1",
        json!({
            "party_id": pid,
            "expected_version": ada["row_version"].as_i64().unwrap(),
            "status": "INACTIVE",
            "open_roles": [], "close_roles": [],
            "addresses": [], "channels": [], "tax_identities": []
        }),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    let (status, body) = get(
        &fx,
        "/api/v2/finance/reads/commercial/list_contacts?kind=CUSTOMER",
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    let items = body["data"]["items"].as_array().expect("items array");
    let ada = items
        .iter()
        .find(|c| c["name"] == "Ada Supplies")
        .expect("still listed");
    assert_eq!(ada["is_active"], false, "deactivated: {ada}");

    // A party merged into another leaves the list; the survivor stays.
    let (status, body) = cmd(
        &fx,
        "commercial.party.create",
        "hc11c-party-2",
        json!({
            "display_name": "Canonical Corp Ltd",
            "party_kind": "ORGANIZATION",
            "notes": "",
            "roles": ["CUSTOMER"],
            "addresses": [], "channels": [], "tax_identities": []
        }),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    assert_eq!(body["state"], "SUCCEEDED", "{body}");
    let (_, body) = get(
        &fx,
        "/api/v2/finance/reads/commercial/list_contacts?kind=CUSTOMER",
    )
    .await;
    let items = body["data"]["items"].as_array().expect("items array");
    let find = |name: &str| {
        items
            .iter()
            .find(|c| c["name"] == name)
            .unwrap_or_else(|| panic!("{name} listed"))
            .clone()
    };
    let (survivor, twin) = (find("Canonical Corp"), find("Canonical Corp Ltd"));
    let (status, body) = cmd(
        &fx,
        "commercial.party.merge",
        "hc11c-merge-1",
        json!({
            "source_party_id": twin["party_id"],
            "target_party_id": survivor["party_id"],
            "expected_source_version": twin["row_version"],
            "expected_target_version": survivor["row_version"],
        }),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    assert_eq!(body["state"], "SUCCEEDED", "{body}");
    let (_, body) = get(
        &fx,
        "/api/v2/finance/reads/commercial/list_contacts?kind=CUSTOMER",
    )
    .await;
    let names: Vec<_> = body["data"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["name"].as_str().unwrap().to_string())
        .collect();
    assert!(names.contains(&"Canonical Corp".to_string()));
    assert!(
        !names.contains(&"Canonical Corp Ltd".to_string()),
        "the merged-away party is not listed: {names:?}"
    );

    // Cursor paging: limit=1 emits a next_cursor that resumes after the
    // first row — no overlap, no drop.
    let (status, page1) = get(
        &fx,
        "/api/v2/finance/reads/commercial/list_contacts?limit=1",
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{page1}");
    assert_eq!(page1["data"]["items"].as_array().unwrap().len(), 1);
    let cursor = page1["data"]["next_cursor"].as_str().expect("cursor");
    let (status, page2) = get(
        &fx,
        &format!("/api/v2/finance/reads/commercial/list_contacts?limit=1&cursor={cursor}"),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{page2}");
    let first_id = page1["data"]["items"][0]["id"].as_str().unwrap();
    let rest = page2["data"]["items"].as_array().unwrap();
    assert!(rest.iter().all(|c| c["id"] != first_id), "no overlap");
}

/// The four statement/KPI reads: a real `journal.post` lands in every one —
/// same wire envelope `{ok,data}`, same shapes the SPA's `types.ts` keeps.
#[tokio::test]
async fn v2_reporting_reads_answer_over_posted_journals() {
    let Some(fx) = fixture("v2reporting").await else {
        return;
    };
    let posting_start = chrono::Utc::now().date_naive();

    // The reporting computations read the canonical lane only once the
    // tenant's migration_state flips ACTIVE — the same cutover switch the
    // rehearsal uses, applied inside this fixture's own schema.
    let pool = fx.harness.pool_conn().await;
    pool.execute_unprepared(&format!(
        "UPDATE {} SET migration_state = 'ACTIVE'",
        fx.tenant.table("legal_entity_profile")
    ))
    .await
    .expect("activate canonical lane");

    for (key, posting) in [
        (
            "hc11c-j1",
            json!({
                "idempotency_key": "hc11c-j1",
                "accounting_date": "2026-06-15",
                "description": "owner capital",
                "lines": [
                    {"account_number": "1000", "debit": "1200.0000", "credit": "0.0000"},
                    {"account_number": "6000", "debit": "0.0000", "credit": "1200.0000"}
                ]
            }),
        ),
        (
            "hc11c-j2",
            json!({
                "idempotency_key": "hc11c-j2",
                "accounting_date": "2026-06-20",
                "description": "first sale",
                "lines": [
                    {"account_number": "1200", "debit": "500.0000", "credit": "0.0000"},
                    {"account_number": "4000", "debit": "0.0000", "credit": "500.0000"}
                ]
            }),
        ),
    ] {
        let (status, body) = cmd(&fx, "journal.post", key, posting).await;
        assert_eq!(status, axum::http::StatusCode::OK, "{body}");
        assert_eq!(body["state"], "SUCCEEDED", "{body}");
    }

    // overview — the KPI shape the SPA renders verbatim.
    let (status, body) = get(&fx, "/api/v2/finance/reads/reporting/overview").await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    assert_eq!(body["ok"], true);
    let data = &body["data"];
    assert_eq!(data["total_assets"], "1700.0000", "{data}");
    assert_eq!(data["receivables"], "500.0000", "{data}");
    assert_eq!(data["net_income"], "500.0000", "{data}");
    assert_eq!(data["money_in"], "1700.0000", "{data}");
    assert_eq!(data["money_out"], "1700.0000", "{data}");
    assert_eq!(data["chart"].as_array().expect("chart").len(), 10);
    assert_eq!(
        data["activity"]
            .as_array()
            .expect("activity")
            .first()
            .unwrap()["description"],
        "first sale"
    );

    // trial_balance — every posted account, debits == credits.
    let (status, body) = get(&fx, "/api/v2/finance/reads/reporting/trial_balance").await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    let data = &body["data"];
    assert_eq!(data["total_debits"], "1700.0000", "{data}");
    assert_eq!(data["total_credits"], "1700.0000", "{data}");
    assert_eq!(data["balanced"], true, "{data}");
    let rows = data["rows"].as_array().expect("rows");
    let cash = rows
        .iter()
        .find(|r| r["account_number"] == "1000")
        .expect("account 1000 row");
    assert_eq!(cash["account_name"], "Operating bank");
    assert_eq!(cash["net_balance"], "1200.0000");

    // income_statement — REVENUE/EXPENSE sections + net income.
    let (status, body) = get(&fx, "/api/v2/finance/reads/reporting/income_statement").await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    let data = &body["data"];
    assert_eq!(data["revenue"]["total"], "500.0000", "{data}");
    assert_eq!(data["expenses"]["total"], "0.0000", "{data}");
    assert_eq!(data["net_income"], "500.0000", "{data}");

    // balance_sheet — typed sections; equity carries the 500.0000 of profit
    // not yet closed to equity as its own row, so the sheet balances without
    // a closing entry (it did not before: 1700 assets against 1200 equity).
    let (status, body) = get(&fx, "/api/v2/finance/reads/reporting/balance_sheet").await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    let data = &body["data"];
    assert_eq!(data["assets"]["total"], "1700.0000", "{data}");
    assert_eq!(data["equity"]["total"], "1700.0000", "{data}");
    assert_eq!(data["liabilities_plus_equity"], "1700.0000", "{data}");
    assert_eq!(data["balanced"], true, "{data}");
    assert!(
        data["equity"]["rows"]
            .as_array()
            .expect("equity rows")
            .iter()
            .any(|r| r["account_name"] == "Earnings not yet closed to equity"
                && r["net_balance"] == "500.0000"),
        "{data}"
    );

    // Date-bound variant answers too — bounds filter `posted_at` (posting
    // instant, same v1 semantics), so use the actual posting dates rather
    // than the calendar month in which this fixture was first written.
    let posting_end = chrono::Utc::now().date_naive();
    let (status, body) = get(
        &fx,
        &format!(
            "/api/v2/finance/reads/reporting/trial_balance?start={posting_start}&end={posting_end}"
        ),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    assert_eq!(body["data"]["total_debits"], "1700.0000", "{body}");
    let (status, body) = get(
        &fx,
        "/api/v2/finance/reads/reporting/trial_balance?start=2026-06-16&end=2026-06-30",
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    assert_eq!(body["data"]["total_debits"], "0.0000", "{body}");
}

/// Public upload → pinned evidence → durable worker → immutable read-back.
/// Reconnects converge, and a second scope cannot observe the job or result.
#[tokio::test]
async fn uploaded_pdf_extracts_through_the_canonical_durable_worker() {
    use core_lib::finance::jobs::{self, worker::DispatchScope, ClaimSpec};
    use std::sync::atomic::AtomicBool;
    let Some(mut fx) = fixture("v2extract").await else {
        return;
    };
    let root = std::env::temp_dir().join(format!("ledgermind-extraction-test-{}", Uuid::new_v4()));
    let backend = Arc::new(core_lib::media::MediaBackend::Local { root: root.clone() });
    fx.router = axum::Router::new()
        .merge(core_lib::api::api_router(25 * 1024 * 1024))
        .merge(core_lib::api::v2::v2_router())
        .with_state(core_lib::AppState {
            schema: Arc::new(core_lib::graphql::build_schema()),
            registry: Some(fx.harness.registry.clone()),
            auth_verifier: None,
            media_backend: Some(backend.clone()),
            runner: None,
            local: None,
        });
    // The configured data plane rejects unauthenticated callers before any
    // document/job lookup. Cold-router unit tests separately prove mounts
    // without requiring PostgreSQL or silently substituting a fake registry.
    for (method, path, body) in [
        ("POST", "/api/v1/media/00000000-0000-0000-0000-000000000001/extract", None),
        ("GET", "/api/v1/media/extraction-capabilities", None),
        ("POST", "/api/v2/finance/commands/evidence.extract", Some(json!({"idempotency_key":"extract-no-auth","payload":{"evidence_id":Uuid::nil()}}))),
        ("GET", "/api/v2/finance/reads/evidence/extraction_status?evidence_id=00000000-0000-0000-0000-000000000001", None),
    ] {
        let (status, response) = request(&fx.router, method, path, None, None, None, body).await;
        assert_eq!(status, axum::http::StatusCode::UNAUTHORIZED, "{method} {path}: {response}");
    }
    let pdf = include_bytes!("../../tests/fixtures/documents/invoice.pdf");
    let upload = fx
        .router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/media")
                .header("authorization", format!("Bearer {}", fx.token))
                .header("content-type", "application/pdf")
                .header("x-filename", "invoice.pdf")
                .body(axum::body::Body::from(pdf.to_vec()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert!(upload.status().is_success());
    let upload: Value =
        serde_json::from_slice(&upload.into_body().collect().await.unwrap().to_bytes()).unwrap();
    let object = &upload["object"];
    let (status, registered) = cmd(&fx,"evidence.register","extract-evidence",json!({
        "document_type":"SUPPLIER_BILL","origin_channel":"WEB","retention_class":"STANDARD",
        "book_id":fx.book_id,"source_media_object_id":object["id"],"source_bucket":object["bucket"],
        "source_object_key":object["object_key"],"checksum_sha256":object["checksum_sha256"],
        "encryption_status":"UNENCRYPTED","size_bytes":object["size_bytes"],"version_media_object_id":object["id"],"detail":{}
    })).await;
    assert!(status.is_success(), "{registered}");
    let evidence_id = bid(&registered, "evidence_object").expect("registered evidence id");
    let payload = json!({"evidence_id":evidence_id,"assist_with_ai":false});
    let (status, started) = cmd(&fx, "evidence.extract", "extract-start", payload.clone()).await;
    assert!(status.is_success(), "{started}");
    let job_id = bid(&started, "extraction_job").expect("job id");
    let (_, replayed) = cmd(&fx, "evidence.extract", "extract-reconnect", payload).await;
    assert_eq!(
        bid(&replayed, "extraction_job").as_deref(),
        Some(job_id.as_str())
    );
    let (_, queued) = get(
        &fx,
        &format!("/api/v2/finance/reads/evidence/extraction_status?evidence_id={evidence_id}"),
    )
    .await;
    assert_eq!(queued["data"]["state"], "QUEUED");

    let scopes: Vec<String> = OWNER_PLUS.iter().map(|s| s.to_string()).collect();
    let principal = identity::register_service_principal(
        &fx.harness.registry,
        fx.owner,
        fx.entity_id,
        "extract-worker",
        &scopes,
        "local://test-worker",
        None,
    )
    .await
    .unwrap();
    let worker_ctx = authorization::resolve_worker(
        &fx.harness.registry,
        principal.id,
        fx.tenant.tenant_id,
        &authorization::RequestSelection {
            entity_id: Some(fx.entity_id),
            book_id: Some(fx.book_id),
            correlation_id: None,
            causation_id: None,
        },
    )
    .await
    .unwrap();
    let stop = AtomicBool::new(false);
    let book = jobs::compose::standard_jobs_with_media_and_host(
        fx.harness.registry.clone(),
        Some(backend),
        None,
        Some(std::path::PathBuf::from(env!(
            "CARGO_BIN_EXE_extraction_test_host"
        ))),
    );
    let report = jobs::run_jobs_dispatch_once(
        &DispatchScope {
            registry: &fx.harness.registry,
            tenant_id: fx.tenant.tenant_id,
            principal: principal.id,
            stop: &stop,
        },
        &worker_ctx,
        &book,
        &ClaimSpec {
            worker: "extract-worker".into(),
            limit: 1,
            lease_ms: 30_000,
            max_inflight: 1,
        },
    )
    .await
    .unwrap();
    assert_eq!(report.completed, 1, "{report:?}");
    let (_, finished) = get(
        &fx,
        &format!("/api/v2/finance/reads/evidence/extraction_status?job_id={job_id}"),
    )
    .await;
    assert_eq!(finished["data"]["state"], "SUCCEEDED", "{finished}");
    let run_id = finished["data"]["run_id"].as_str().expect("run id");
    let (_, run) = get(
        &fx,
        &format!("/api/v2/finance/reads/evidence/get_extraction_run?run_id={run_id}"),
    )
    .await;
    assert!(
        run["data"]["extracted_fields"]["text"]
            .as_str()
            .unwrap()
            .contains("INV-104"),
        "{run}"
    );
    assert_eq!(
        run["data"]["extracted_fields"]["suggestions"]["declared_total"],
        "1250.5000"
    );
    assert_eq!(
        run["data"]["extracted_fields"]["suggestions"]["vendor_name"],
        "Acme Supplies"
    );
    assert_eq!(run["data"]["extracted_fields"]["pages"][0]["page"], 1);
    let (_, list) = get(
        &fx,
        &format!("/api/v2/finance/reads/evidence/list_extraction_runs?evidence_id={evidence_id}"),
    )
    .await;
    assert_eq!(list["data"]["runs"].as_array().unwrap().len(), 1);

    // A completed partial run must be retryable after provider/model recovery;
    // each explicit retry gets a new canonical command key and generation.
    let (_, retry) = cmd(
        &fx,
        "evidence.extract",
        "extract-explicit-retry",
        json!({"evidence_id": evidence_id, "retry": true}),
    )
    .await;
    let retry_job_id = retry["receipt"]["result"]["job_id"]
        .as_str()
        .expect("retry job id");
    assert_ne!(retry_job_id, job_id, "{retry}");
    let (_, concurrent_retry) = cmd(
        &fx,
        "evidence.extract",
        "extract-retry-reconnect",
        json!({"evidence_id": evidence_id, "retry": true}),
    )
    .await;
    assert_eq!(
        concurrent_retry["receipt"]["result"]["job_id"],
        retry_job_id
    );

    let other = fx.harness.pool_tenant("v2extract-other").await;
    fx.harness.pool_conn().await.execute_unprepared(&format!(
        "INSERT INTO {} (base_currency,country,fiscal_year_start_month,business_type) VALUES ('USD','US',1,'service')", other.table("workspace_preferences")
    )).await.unwrap();
    fx.harness.registry.catalog.execute_unprepared(&format!(
        "INSERT INTO global_catalog.tenant_assignments (user_id,tenant_id,assigned_role,granted_scopes) VALUES ('{}','{}','COMPANY_OWNER',ARRAY[{}]::text[])",
        fx.owner,other.tenant_id,OWNER_PLUS.iter().map(|scope|format!("'{scope}'")).collect::<Vec<_>>().join(",")
    )).await.unwrap();
    let other_entity = identity::map_existing_tenant(&fx.harness.registry, other.tenant_id)
        .await
        .unwrap();
    let other_tx = fx.harness.begin_tx(&other).await;
    let other_book =
        context::provision_primary_book(&other_tx.tx, other_entity.entity_id, "GL", "Other ledger")
            .await
            .unwrap();
    other_tx
        .exec(core_lib::finance::jobs::ddl::JOBS_TENANT_DDL)
        .await
        .unwrap();
    other_tx
        .exec(core_lib::finance::evidence::ddl::TENANT_DDL)
        .await
        .unwrap();
    other_tx.commit().await.unwrap();
    let other_token = mint(fx.owner, &other, OWNER_PLUS);
    for uri in [
        format!("/api/v2/finance/reads/evidence/extraction_status?job_id={job_id}"),
        format!("/api/v2/finance/reads/evidence/get_extraction_run?run_id={run_id}"),
    ] {
        let (status, body) = request(
            &fx.router,
            "GET",
            &uri,
            Some(&other_token),
            Some(other_entity.entity_id),
            Some(other_book.id),
            None,
        )
        .await;
        assert_eq!(status, axum::http::StatusCode::NOT_FOUND, "{body}");
    }
    let counts = fx
        .harness
        .pool_conn()
        .await
        .query_one(sea_orm::Statement::from_string(
            sea_orm::DbBackend::Postgres,
            format!(
                "SELECT COUNT(*)::bigint AS n FROM {}",
                fx.tenant.table("book_journal_lines")
            ),
        ))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        counts.try_get::<i64>("", "n").unwrap(),
        0,
        "extraction is advisory only"
    );
    std::fs::remove_dir_all(root).unwrap();
}

/// Real mounted tax journey: exact draft rules, immutable revisions,
/// optimistic concurrency, replay, explicit scope gates and tenant isolation.
#[tokio::test]
async fn v2_tax_profiles_are_exact_versioned_drafts_and_isolated() {
    use axum::http::StatusCode;
    let Some(fx) = fixture("v2-tax-profile").await else {
        return;
    };
    let (status, body) = get(&fx, "/api/v2/finance/reads/tax/profile").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body["data"]["profile"].is_null());
    let (status, catalog) = get(
        &fx,
        "/api/v2/finance/reads/tax/catalog?country=GB&entity_kind=PERSONAL&as_of=2026-06-01",
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{catalog}");
    assert_eq!(catalog["data"]["income_tax_available"], false);
    assert_eq!(catalog["data"]["filing_available"], false);

    let input = json!({
        "country":"GB", "entity_kind":"COMPANY", "period_start":"2026-01-01", "period_end":"2026-12-31",
        "plugin_id":"custom-rules", "plugin_version":"1", "expected_version":0,
        "source_refs":["test-fixture:percentage-only"],
        "custom_codes":[{"code":"EXAMPLE", "name":"Test fixture only", "jurisdiction":"GB", "inclusive":false,
            "components":[{"name":"Example", "rate":"7.125", "account_number":"2000"}]}]
    });
    let (status, saved) = cmd(&fx, "tax.profile.save", "tax-profile-1", input.clone()).await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert_eq!(saved["receipt"]["result"]["profile"]["version"], 1);
    assert_eq!(saved["receipt"]["result"]["profile"]["status"], "DRAFT");
    let (status, replay) = cmd(&fx, "tax.profile.save", "tax-profile-1", input.clone()).await;
    assert_eq!(status, StatusCode::OK, "{replay}");
    assert_eq!(replay["replayed"], true, "{replay}");
    assert_eq!(replay["receipt"], saved["receipt"]);
    let saved_effects = saved["effects"].as_array().expect("saved effects");
    let replayed_effects = replay["effects"].as_array().expect("replayed effects");
    assert_eq!(saved_effects.len(), 1);
    assert_eq!(replayed_effects.len(), 1);
    // Canonical effect insertion returns its derived fields immediately;
    // replay also reads the database-generated timestamp. Compare every
    // effect field after normalizing only that read-back metadata.
    let mut replayed_effect = replayed_effects[0].clone();
    assert!(
        replayed_effect["created_at"].is_string(),
        "{replayed_effect}"
    );
    replayed_effect["created_at"] = saved_effects[0]["created_at"].clone();
    assert_eq!(replayed_effect, saved_effects[0]);
    let (status, conflict) = cmd(
        &fx,
        "tax.profile.save",
        "tax-profile-conflict",
        input.clone(),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{conflict}");
    assert_eq!(conflict["error"]["code"], "VERSION_CONFLICT");

    let preview_uri = "/api/v2/finance/reads/tax/preview?profile_version=1&code=EXAMPLE&amount=100.0000&document_date=2026-06-01";
    let (status, first) = get(&fx, preview_uri).await;
    assert_eq!(status, StatusCode::OK, "{first}");
    assert_eq!(first["data"]["calculation"]["tax_amount"], "7.1250");
    assert_eq!(first["data"]["requires_review"], true);
    let mut next = input.clone();
    next["expected_version"] = json!(1);
    next["custom_codes"][0]["components"][0]["rate"] = json!("9.25");
    let (status, revised) = cmd(&fx, "tax.profile.save", "tax-profile-2", next).await;
    assert_eq!(status, StatusCode::OK, "{revised}");
    assert_eq!(revised["receipt"]["result"]["profile"]["version"], 2);
    let (_, historical) = get(&fx, preview_uri).await;
    assert_eq!(
        historical, first,
        "new rules must not change an old preview"
    );
    let (_, current) = get(
        &fx,
        &preview_uri.replace("profile_version=1", "profile_version=2"),
    )
    .await;
    assert_eq!(current["data"]["calculation"]["tax_amount"], "9.2500");
    let (status, _) = get(&fx, &preview_uri.replace("2026-06-01", "2027-01-01")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // The migration and service preserve revisions and leave active financial
    // configuration untouched. An SQL rewrite of retained history fails.
    let pool = fx.harness.pool_conn().await;
    assert!(pool
        .execute_unprepared(&format!(
            "UPDATE {} SET snapshot_digest=repeat('0',64) WHERE version=1",
            fx.tenant.table("tax_profile_revisions")
        ))
        .await
        .is_err());
    let (_, codes) = get(&fx, "/api/v2/finance/reads/core/book_head").await;
    assert!(codes["data"].is_object());
    let row = pool.query_one(sea_orm::Statement::from_string(sea_orm::DbBackend::Postgres,
        format!("SELECT (SELECT COUNT(*) FROM {})::bigint AS profiles, (SELECT COUNT(*) FROM {})::bigint AS codes, (SELECT COUNT(*) FROM {})::bigint AS postings",
            fx.tenant.table("tax_profile_revisions"),fx.tenant.table("tax_codes"),fx.tenant.table("book_journal_lines")))).await.unwrap().unwrap();
    assert_eq!(row.try_get::<i64>("", "profiles").unwrap(), 2);
    assert_eq!(row.try_get::<i64>("", "codes").unwrap(), 0);
    assert_eq!(row.try_get::<i64>("", "postings").unwrap(), 0);

    // Same person, another authorized tenant: saved tax context is not shared.
    let tenant_b = fx.harness.pool_tenant("tax-profile-other").await;
    pool.execute_unprepared(&format!(
        "INSERT INTO {} (base_currency,country,fiscal_year_start_month,business_type) VALUES ('USD','US',1,'service')",
        tenant_b.table("workspace_preferences"))).await.unwrap();
    fx.harness.catalog_exec(&format!(
        "INSERT INTO global_catalog.tenant_assignments (user_id,tenant_id,assigned_role,granted_scopes) VALUES ('{}','{}','COMPANY_OWNER',ARRAY['workspace:read','workspace:write','ledger:read','tax:read','tax:write']::text[])",
        fx.owner, tenant_b.tenant_id)).await;
    let mapped_b = identity::map_existing_tenant(&fx.harness.registry, tenant_b.tenant_id)
        .await
        .unwrap();
    let token_b = mint(fx.owner, &tenant_b, OWNER_PLUS);
    let (status, other) = request(
        &fx.router,
        "GET",
        "/api/v2/finance/reads/tax/profile",
        Some(&token_b),
        Some(mapped_b.entity_id),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{other}");
    assert!(other["data"]["profile"].is_null());
    let (status, denied) = request(
        &fx.router,
        "GET",
        preview_uri,
        Some(&token_b),
        Some(fx.entity_id),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{denied}");
    assert_eq!(denied["error"]["code"], "RESOURCE_NOT_FOUND");

    // Taxpayer kind never grants owner configuration privileges.
    fx.harness.catalog_exec(&format!(
        "UPDATE global_catalog.entity_memberships SET role='DATA_ENTRY', authorization_version=authorization_version+1 WHERE entity_id='{}' AND user_id='{}'",
        fx.entity_id, fx.owner)).await;
    let mut forbidden = input;
    forbidden["expected_version"] = json!(2);
    forbidden["entity_kind"] = json!("PERSONAL");
    let (status, _) = cmd(&fx, "tax.profile.save", "tax-profile-forbidden", forbidden).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    fx.harness.catalog_exec(&format!(
        "UPDATE global_catalog.entity_memberships SET granted_scopes=ARRAY['ledger:read']::text[], authorization_version=authorization_version+1 WHERE entity_id='{}' AND user_id='{}'",
        fx.entity_id, fx.owner)).await;
    let (status, _) = get(&fx, "/api/v2/finance/reads/tax/profile").await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = get(&fx, preview_uri).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

/// GST working papers enter the canonical receipt/audit path, not a second ledger.
#[tokio::test]
async fn v2_gst_drafts_are_versioned_idempotent_and_review_only() {
    use axum::http::StatusCode;
    let Some(fx) = fixture("v2-gst-draft").await else {
        return;
    };
    let uri = "/api/v2/finance/reads/tax/gst-draft?period=2026-10";
    let (status, empty) = get(&fx, uri).await;
    assert_eq!(status, StatusCode::OK, "{empty}");
    assert!(empty["data"]["draft"].is_null());
    let input = json!({"period":"2026-10","expected_version":0,"business_name":"Fixture only","records":[{"source_ref":"fixture:one","invoice_number":"INV1","document_date":"2026-10-09","counterparty":"Fixture supplier","kind":"PURCHASE","taxable_amount":"100.1250","cgst":"0.0000","sgst":"0.0000","igst":"18.0225","cess":"0.0000","reviewed":true}]});
    let (status, saved) = cmd(&fx, "tax.gst.draft.save", "gst-r1", input.clone()).await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert_eq!(saved["receipt"]["result"]["version"], 1);
    let (status, replay) = cmd(&fx, "tax.gst.draft.save", "gst-r1", input.clone()).await;
    assert_eq!(status, StatusCode::OK, "{replay}");
    assert_eq!(saved["receipt"], replay["receipt"]);
    assert_eq!(saved["effects"], replay["effects"]);
    assert_eq!(replay["replayed"], true);
    let (status, read) = get(&fx, uri).await;
    assert_eq!(status, StatusCode::OK, "{read}");
    let draft = &read["data"]["draft"];
    assert_eq!(draft["summary"]["purchases"]["taxable_amount"], "100.1250");
    assert_eq!(draft["summary"]["purchases"]["igst"], "18.0225");
    assert_eq!(draft["summary"]["ready_to_file"], false);
    assert!(draft["summary"]["credit_eligible"].is_null());
    let (status, _) = cmd(&fx, "tax.gst.draft.save", "gst-stale", input.clone()).await;
    assert_eq!(status, StatusCode::CONFLICT);
    let mut next = input;
    next["expected_version"] = json!(1);
    next["records"][0]["reviewed"] = json!(false);
    let (status, body) = cmd(&fx, "tax.gst.draft.save", "gst-r2", next).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (_, history) = get(&fx, &format!("{uri}&version=1")).await;
    assert_eq!(
        history["data"]["draft"]["summary"]["purchases"]["igst"],
        "18.0225"
    );
    let (_, current) = get(&fx, uri).await;
    assert_eq!(
        current["data"]["draft"]["summary"]["purchases"]["igst"],
        "0.0000"
    );
    let update = format!(
        "UPDATE {} SET version=3 WHERE entity_id='{}'",
        fx.tenant.table("gst_draft_revisions"),
        fx.entity_id
    );
    assert!(fx
        .harness
        .pool_conn()
        .await
        .execute_unprepared(&update)
        .await
        .is_err());
}

/// The exact wire the web panel sends: a trigger is registered with no worker
/// principal, turned on by the person calling (who becomes the person it acts
/// as), read back, paused, and a stale version is a conflict.
#[tokio::test]
async fn v2_triggers_are_turned_on_and_paused_through_the_public_surface() {
    use axum::http::StatusCode;
    let Some(fx) = fixture("v2-triggers").await else {
        return;
    };
    let register = json!({
        "name": "AI trigger: documents you upload",
        "profile_id": "agent.ap_specialist",
        "book_id": null,
        "schedule_kind": "EVENT",
        "schedule": {},
        "action_kind": "AGENT_RUN",
        "action": {"trigger": "DOCUMENT_REGISTERED", "daily_cap": 50},
        "approval_mode": "REQUIRED",
        "max_runs": 10000,
    });
    let (status, body) = cmd(
        &fx,
        "agent.automation.register",
        "trig-reg",
        register.clone(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let automation = &body["receipt"]["result"]["automation"];
    assert_eq!(automation["state"], "NEEDS_REVIEW");
    assert!(automation["worker_principal_id"].is_null());
    let id = automation["automation_id"].as_str().unwrap().to_string();

    // A worker principal on an agent run is refused.
    let mut with_worker = register.clone();
    with_worker["name"] = json!("other");
    with_worker["worker_principal_id"] = json!(Uuid::new_v4());
    let (status, _) = cmd(&fx, "agent.automation.register", "trig-worker", with_worker).await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let stale = json!({"automation_id": id, "expect_version": 99});
    let (status, _) = cmd(&fx, "agent.automation.activate", "trig-stale", stale).await;
    assert_eq!(status, StatusCode::CONFLICT);

    let version = automation["row_version"].as_i64().unwrap();
    let (status, body) = cmd(
        &fx,
        "agent.automation.activate",
        "trig-on",
        json!({"automation_id": id, "expect_version": version}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let on = &body["receipt"]["result"]["automation"];
    assert_eq!(on["state"], "ACTIVE");
    assert_eq!(on["run_as_user_id"], fx.owner.to_string());

    // The list the panel reads carries what it renders.
    let (status, list) = get(&fx, "/api/v2/finance/reads/copilot/list_automations").await;
    assert_eq!(status, StatusCode::OK, "{list}");
    let row = list["data"]["items"]
        .as_array()
        .and_then(|rows| rows.iter().find(|r| r["automation_id"] == json!(id)))
        .expect("the trigger is listed");
    assert_eq!(row["action_kind"], "AGENT_RUN");
    assert_eq!(row["action"]["trigger"], "DOCUMENT_REGISTERED");
    assert_eq!(row["run_as_user_id"], fx.owner.to_string());
    assert_eq!(row["runs_today"], 0);
    assert!(row["runs_day"].is_null());
    assert_eq!(row["max_runs"], 10000);

    let (status, body) = cmd(
        &fx,
        "agent.automation.suspend",
        "trig-off",
        json!({"automation_id": id, "expect_version": on["row_version"]}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["receipt"]["result"]["automation"]["state"],
        "SUSPENDED"
    );
}

/// The tax report read is mounted, gated by `tax:read`, validates its range and
/// filters, and renders money as four-decimal strings. Its numbers (signs,
/// dates, registrations, jurisdictions) are proven against real documents in
/// `tax_determination.rs`.
#[tokio::test]
async fn v2_tax_report_read_is_mounted_gated_and_validated() {
    use axum::http::StatusCode;
    let Some(fx) = fixture("v2-tax-report").await else {
        return;
    };
    let (status, caps) = get(&fx, "/api/v2/finance/capabilities").await;
    assert_eq!(status, StatusCode::OK, "{caps}");
    assert!(
        caps["reads"].as_array().unwrap().iter().any(|r| {
            r["domain"] == "tax"
                && r["name"] == "report"
                && r["route"] == "/api/v2/finance/reads/tax/report"
                && r["mounted"] == true
        }),
        "tax/report is advertised"
    );

    let base = "/api/v2/finance/reads/tax/report";
    let (status, empty) = get(&fx, &format!("{base}?start=2026-04-01&end=2026-04-30")).await;
    assert_eq!(status, StatusCode::OK, "{empty}");
    assert_eq!(empty["data"]["rows"], json!([]));
    assert_eq!(empty["data"]["total_collected"], "0.0000");
    assert_eq!(empty["data"]["total_paid"], "0.0000");
    assert_eq!(empty["data"]["total_net_payable"], "0.0000");
    assert_eq!(empty["data"]["start"], "2026-04-01");

    for uri in [
        format!("{base}?end=2026-04-30"),
        format!("{base}?start=2026-04-01"),
        format!("{base}?start=01-04-2026&end=2026-04-30"),
        format!("{base}?start=2026-04-30&end=2026-04-01"),
        format!("{base}?start=2026-04-01&end=2026-04-30&registration_id=not-a-uuid"),
    ] {
        let (status, body) = get(&fx, &uri).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{uri}: {body}");
    }
    let (status, filtered) = get(
        &fx,
        &format!(
            "{base}?start=2026-04-01&end=2026-04-30&jurisdiction=IN&registration_id={}",
            Uuid::new_v4()
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{filtered}");
    assert_eq!(filtered["data"]["rows"], json!([]));

    // Without the tax read scope the report is refused.
    fx.harness.catalog_exec(&format!(
        "UPDATE global_catalog.entity_memberships SET granted_scopes=ARRAY['ledger:read']::text[], authorization_version=authorization_version+1 WHERE entity_id='{}' AND user_id='{}'",
        fx.entity_id, fx.owner)).await;
    let (status, denied) = get(&fx, &format!("{base}?start=2026-04-01&end=2026-04-30")).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{denied}");
}

/// A draft's tax fields (`tax_choice`, `tax_reason`, `tax_date`,
/// `place_of_supply`) travel over the wire: they are stored, the preview read
/// returns them with what was settled for each line under the calculator's own
/// line key, malformed values are refused naming the field, and the read needs
/// a document-reading capability. Settling against a determining registration
/// is proven in `tax_determination.rs`; this tenant has none.
#[tokio::test]
async fn v2_draft_tax_fields_travel_over_the_wire_and_read_back() {
    use axum::http::StatusCode;
    let Some(fx) = fixture("v2-draft-tax").await else {
        return;
    };
    let party = create_party(&fx, "draft-tax-party", "Tax Buyer", vec!["CUSTOMER"]).await;
    let draft = |extra: Value, line: Value| {
        let mut payload = json!({
            "kind": "INVOICE",
            "party_id": party,
            "book_id": fx.book_id.to_string(),
            "currency": "USD",
            "memo": "draft tax",
            "source_channel": "API",
            "lines": [{
                "description": "service",
                "quantity": "1",
                "unit_price": "100.00",
            }],
        });
        for (k, v) in extra.as_object().unwrap() {
            payload[k] = v.clone();
        }
        for (k, v) in line.as_object().unwrap() {
            payload["lines"][0][k] = v.clone();
        }
        payload
    };

    // Malformed values are refused at the edge and name their field.
    for (tag, extra, line, field, reason) in [
        (
            "lowercase",
            json!({}),
            json!({"tax_choice": "no_tax"}),
            // A line's error is reported against the list that holds it.
            "lines",
            Some("expected_no_tax"),
        ),
        (
            "place-string",
            json!({"place_of_supply": "27"}),
            json!({}),
            "place_of_supply",
            None,
        ),
        (
            "date",
            json!({"tax_date": "15-06-2026"}),
            json!({}),
            "tax_date",
            None,
        ),
    ] {
        let (status, body) = cmd(
            &fx,
            "commercial.document.draft",
            &format!("tax-bad-{tag}"),
            draft(extra, line),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{tag}: {body}");
        assert_eq!(body["error"]["code"], "INVALID_REQUEST", "{tag}");
        assert_eq!(body["error"]["field"], field, "{tag}: {body}");
        if let Some(reason) = reason {
            assert_eq!(body["error"]["reason"], reason, "{tag}");
        }
    }

    // A draft with none of them stores no tax state and previews untouched.
    let (status, plain) = cmd(
        &fx,
        "commercial.document.draft",
        "tax-plain",
        draft(json!({}), json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{plain}");
    let plain_id = plain["receipt"]["result"]["header_id"]
        .as_str()
        .expect("header id")
        .to_string();
    let (status, preview) = get(
        &fx,
        &format!("/api/v2/finance/reads/commercial/preview_totals?header_id={plain_id}"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    let tax = &preview["data"]["tax"];
    assert_eq!(tax["engaged"], false);
    assert_eq!(tax["tax_date_source"], "today");
    assert!(tax["place_of_supply_override"].is_null());

    // A draft stating them stores them, and the preview reads them back.
    let (status, stated) = cmd(
        &fx,
        "commercial.document.draft",
        "tax-stated",
        draft(
            json!({
                "tax_date": "2026-06-15",
                "place_of_supply": {"value": "export", "reason": "Delivered abroad"},
            }),
            json!({"tax_choice": "NO_TAX", "tax_reason": "Bonded supply"}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{stated}");
    let header_id = stated["receipt"]["result"]["header_id"]
        .as_str()
        .expect("header id")
        .to_string();
    let (status, preview) = get(
        &fx,
        &format!("/api/v2/finance/reads/commercial/preview_totals?header_id={header_id}"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    let data = &preview["data"];
    assert_eq!(data["tax"]["engaged"], false);
    assert_eq!(data["tax"]["tax_date"], "2026-06-15");
    assert_eq!(data["tax"]["tax_date_source"], "draft");
    assert_eq!(data["tax"]["place_of_supply_override"]["value"], "export");
    assert_eq!(
        data["tax"]["place_of_supply_override"]["reason"],
        "Delivered abroad"
    );
    assert_eq!(data["tax"]["place_of_supply_override"]["set_by"], "USER");
    let line = &data["lines"][0];
    assert!(line["line_key"].is_string(), "{line}");
    assert_eq!(line["tax_source"], "NOT_DETERMINED");
    assert_eq!(line["stale"], false);
    assert_eq!(line["candidates"], json!([]));
    assert_eq!(line["other_codes"], json!([]));
    assert_eq!(data["tax_total"], "0.0000");

    // Replaying a request that states none of them is the same request.
    let (status, replay) = cmd(
        &fx,
        "commercial.document.draft",
        "tax-plain",
        draft(json!({}), json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{replay}");
    assert_eq!(replay["receipt"]["result"]["header_id"], plain_id);

    // Without a document-reading capability the preview is refused.
    fx.harness.catalog_exec(&format!(
        "UPDATE global_catalog.entity_memberships SET granted_scopes=ARRAY['tax:read']::text[], authorization_version=authorization_version+1 WHERE entity_id='{}' AND user_id='{}'",
        fx.entity_id, fx.owner)).await;
    let (status, denied) = get(
        &fx,
        &format!("/api/v2/finance/reads/commercial/preview_totals?header_id={header_id}"),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{denied}");
}
