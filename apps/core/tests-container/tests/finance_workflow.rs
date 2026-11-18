//! P10 real-Postgres proofs for the workflow kernel (handoff §8/§16/§17):
//! deterministic + recorded + explainable policy decisions, the shared
//! bound approval (digest/scope binding, quorum, SoD, lazy expiry,
//! consumption single-use), single-owner leased WorkItem claims, the
//! `substrate.dead_lettered` → WorkItem source path, and the action
//! preview's validity window + fail-closed staleness — all through the
//! real `uow::execute` with receipts.
//!
//! Same `#[path]`-include technique as `finance_evidence.rs` — the kernel
//! files resolve `crate::` references through the shims below, so the
//! bytes under test are identical to the post-wiring build. The tenant
//! DDL is `include_str!`'d by `workflow/ddl.rs`, byte-identical to the
//! proposed tenant_template migration.
//!
//! No sleeps: races use `RaceGate`; expiry moves timestamps in SQL.

mod common;
mod finance_harness;

use std::collections::BTreeSet;
use std::future::Future;
use std::pin::Pin;

// ---- crate-path shims for the #[path]-included kernel files --------------
mod db {
    pub use core_lib::db::*;
}
mod errors {
    pub use core_lib::errors::*;
}
mod config {
    pub use core_lib::config::*;
}
mod finance {
    pub mod context {
        pub use core_lib::finance::context::*;
    }
    pub mod authorization {
        pub use core_lib::finance::authorization::*;
    }
    pub mod commands {
        pub use core_lib::finance::commands::*;
    }
    pub mod jobs {
        pub use core_lib::finance::jobs::*;
    }
    pub mod evidence {
        pub use core_lib::finance::evidence::*;
    }
}

#[allow(dead_code)]
#[path = "../../src/finance/workflow/approval.rs"]
mod approval;
#[allow(dead_code)]
#[path = "../../src/finance/workflow/ddl.rs"]
mod ddl;
#[allow(dead_code)]
#[path = "../../src/finance/workflow/digest.rs"]
mod digest;
#[allow(dead_code)]
#[path = "../../src/finance/workflow/error.rs"]
mod error;
#[allow(dead_code)]
#[path = "../../src/finance/workflow/policy.rs"]
mod policy;
#[allow(dead_code)]
#[path = "../../src/finance/workflow/preview.rs"]
mod preview;
#[allow(dead_code)]
#[path = "../../src/finance/workflow/rowutil.rs"]
mod rowutil;
#[allow(dead_code)]
#[path = "../../src/finance/workflow/service.rs"]
mod service;
#[allow(dead_code)]
#[path = "../../src/finance/workflow/types.rs"]
mod types;
#[allow(dead_code)]
#[path = "../../src/finance/workflow/workitem.rs"]
mod workitem;

use sea_orm::{ConnectionTrait, DatabaseTransaction, Statement};
use uuid::Uuid;

use core_lib::finance::commands::digest as cmd_digest;
use core_lib::finance::commands::error::CommandError;
use core_lib::finance::commands::types::CommandReceipt;
use core_lib::finance::commands::uow::Execution;
use core_lib::finance::{authorization, context, identity};
use core_lib::workspaces::OWNER_SCOPES;
use finance_harness::barriers::RaceGate;
use finance_harness::fixtures::{FinanceHarness, TenantFixture};

use types::{
    ApprovalState, ApprovalStepDecision, ExecuteInput, NewApproval, NewPolicyRule, NewPolicySet,
    NewPreview, NewWorkItem, ObservedFacts, PolicyEffect, PolicyInput, PreviewStatus,
    TransitionSpec, WorkItemStatus,
};

fn skip() -> bool {
    common::docker_tests_disabled()
}

// ---------------------------------------------------------------------------
// fixture — pool tenant, catalog + two members (owner/approver), entity +
// book, and every DDL layer the kernel touches (commands receipts, jobs
// outbox/dead letters, evidence objects, workflow tables).
// ---------------------------------------------------------------------------

struct Fx {
    harness: FinanceHarness,
    tenant: TenantFixture,
    entity_id: Uuid,
    book_id: Uuid,
    owner_id: Uuid,
    owner_ctx: authorization::ResolvedExecutionContext,
    entity_ctx: authorization::ResolvedExecutionContext,
    approver_ctx: authorization::ResolvedExecutionContext,
    approver_membership_id: Uuid,
    owner_membership_id: Uuid,
}

const APPROVER_SCOPES: &[&str] = &[
    "ledger:read",
    "ledger:write",
    "workspace:read",
    "workspace:write",
    "invoice:approve",
    "media:read",
    "media:write",
];

async fn fixture(label: &str) -> Option<Fx> {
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
    let approver = Uuid::new_v4();
    catalog_insert_user(&harness, owner).await;
    catalog_insert_user(&harness, approver).await;
    catalog_assign(
        &harness,
        owner,
        tenant.tenant_id,
        "COMPANY_OWNER",
        &scopes_sql(OWNER_SCOPES),
    )
    .await;
    catalog_assign(
        &harness,
        approver,
        tenant.tenant_id,
        "FINANCE_MANAGER",
        &scopes_sql(APPROVER_SCOPES),
    )
    .await;

    let mapped = identity::map_existing_tenant(&harness.registry, tenant.tenant_id)
        .await
        .expect("map tenant");
    identity::grant_entity_membership(
        &harness.registry,
        owner,
        mapped.entity_id,
        approver,
        "FINANCE_MANAGER",
        &APPROVER_SCOPES
            .iter()
            .map(|s| s.to_string())
            .collect::<Vec<_>>(),
    )
    .await
    .expect("grant approver membership");

    let ht = harness.begin_tx(&tenant).await;
    let book = context::provision_primary_book(&ht.tx, mapped.entity_id, "GL", "General ledger")
        .await
        .expect("primary book");
    ht.exec(core_lib::finance::commands::ddl::TENANT_DDL)
        .await
        .expect("commands ddl");
    ht.exec(core_lib::finance::jobs::ddl::JOBS_TENANT_DDL)
        .await
        .expect("jobs ddl");
    ht.exec(core_lib::finance::evidence::ddl::TENANT_DDL)
        .await
        .expect("evidence ddl");
    ht.exec(ddl::WORKFLOW_TENANT_DDL)
        .await
        .expect("workflow ddl");
    ht.commit().await.expect("fixture ddl commit");

    let owner_ctx = authorization::resolve_rest(
        &harness.registry,
        &tenant.ctx(&owner.to_string()),
        &authorization::RequestSelection {
            entity_id: Some(mapped.entity_id),
            book_id: Some(book.id),
            correlation_id: Some("corr-p10".into()),
            causation_id: None,
        },
    )
    .await
    .expect("owner ctx");
    let entity_ctx = authorization::resolve_rest(
        &harness.registry,
        &tenant.ctx(&owner.to_string()),
        &authorization::RequestSelection {
            entity_id: Some(mapped.entity_id),
            book_id: None,
            correlation_id: None,
            causation_id: None,
        },
    )
    .await
    .expect("entity ctx");
    let approver_ctx = authorization::resolve_rest(
        &harness.registry,
        &tenant.ctx(&approver.to_string()),
        &authorization::RequestSelection {
            entity_id: Some(mapped.entity_id),
            book_id: Some(book.id),
            correlation_id: None,
            causation_id: None,
        },
    )
    .await
    .expect("approver ctx");

    Some(Fx {
        harness,
        tenant,
        entity_id: mapped.entity_id,
        book_id: book.id,
        owner_id: owner,
        approver_membership_id: approver_ctx.membership_id(),
        owner_membership_id: owner_ctx.membership_id(),
        owner_ctx,
        entity_ctx,
        approver_ctx,
    })
}

async fn catalog_insert_user(h: &FinanceHarness, user: Uuid) {
    h.registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.users (id,email,password_hash,first_name,last_name) \
             VALUES ('{user}','{user}@workflow.test','!external-auth','','') \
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

async fn count_rows(fx: &Fx, table: &str, extra_where: &str) -> i64 {
    let pool = fx.harness.pool_conn().await;
    let row = pool
        .query_one(Statement::from_string(
            sea_orm::DbBackend::Postgres,
            format!(
                "SELECT COUNT(*)::text AS n FROM {} {extra_where}",
                fx.tenant.table(table)
            ),
        ))
        .await
        .expect("count")
        .expect("row");
    row.try_get::<String>("", "n").unwrap().parse().unwrap()
}

type TxFut<'c, T> = Pin<Box<dyn Future<Output = Result<T, error::WorkflowError>> + Send + 'c>>;

async fn scoped_tx<T, F>(fx: &Fx, f: F) -> Result<T, error::WorkflowError>
where
    T: 'static,
    F: for<'c> FnOnce(&'c DatabaseTransaction) -> TxFut<'c, T>,
{
    fx.harness.scoped(&fx.tenant, f).await
}

// ---------------------------------------------------------------------------
// intent / digest helpers — the bound material is `payload_digest` over the
// would-be command with `approval_id` normalized to None.
// ---------------------------------------------------------------------------

fn intent_json(
    fx: &Fx,
    command_type: &str,
    target: serde_json::Value,
    payload: serde_json::Value,
) -> serde_json::Value {
    serde_json::json!({
        "command_type": command_type,
        "contract_version": 1,
        "entity_id": fx.entity_id.to_string(),
        "book_id": fx.book_id.to_string(),
        "target": target,
        "source_refs": [],
        "payload": payload,
    })
}

/// Replicates `service::intent_digest` over the intent json — the digest
/// the approval request binds and the executor re-derives.
fn bound_intent_digest(
    intent: &serde_json::Value,
    ctx: &authorization::ResolvedExecutionContext,
) -> String {
    let entity = ctx.entity_id();
    let book = intent
        .get("book_id")
        .and_then(|v| v.as_str())
        .and_then(|s| Uuid::parse_str(s).ok());
    let book_id = if intent.get("book_id").is_some() {
        book
    } else {
        ctx.book_id()
    };
    let command_type = intent.get("command_type").and_then(|v| v.as_str()).unwrap();
    let contract_version = intent
        .get("contract_version")
        .and_then(|v| v.as_u64())
        .unwrap_or(1) as u32;
    let target = intent.get("target");
    let source_refs = intent
        .get("source_refs")
        .cloned()
        .unwrap_or(serde_json::json!([]));
    let policy_revision = intent
        .get("policy_revision")
        .and_then(|v| v.as_str())
        .map(str::to_string);
    let payload = intent
        .get("payload")
        .cloned()
        .unwrap_or(serde_json::Value::Null);
    digest::intent_digest(&cmd_digest::PayloadView {
        command_type,
        contract_version,
        entity_id: &entity,
        book_id: book_id.as_ref(),
        target,
        source_refs: &source_refs,
        approval_id: None,
        policy_revision: policy_revision.as_deref(),
        payload: &payload,
    })
}

fn receipt_of(exec: Execution) -> CommandReceipt {
    let Execution::Committed { receipt, .. } = exec else {
        panic!("expected committed execution");
    };
    receipt
}

fn committed(exec: &Result<Execution, CommandError>) -> serde_json::Value {
    let Execution::Committed { receipt, .. } = exec.as_ref().expect("execution") else {
        panic!("expected committed");
    };
    assert_eq!(receipt.state.as_str(), "SUCCEEDED", "{receipt:?}");
    receipt.result.clone().expect("result json")
}

fn denied(exec: &Result<Execution, CommandError>, code: &str) -> serde_json::Value {
    let Execution::Committed { receipt, .. } = exec.as_ref().expect("execution") else {
        panic!("expected committed");
    };
    assert_eq!(receipt.state.as_str(), "DENIED");
    assert_eq!(receipt.error_code.as_deref(), Some(code));
    receipt.result.clone().expect("denial result")
}

fn new_approval(bound_digest: &str) -> NewApproval {
    NewApproval {
        operation: "bill.approve".into(),
        contract_version: 1,
        bound_digest: bound_digest.to_string(),
        source_kind: Some("bills".into()),
        source_id: Some(Uuid::new_v4().to_string()),
        source_version: Some(1),
        amount: Some("5000.0000".into()),
        currency: Some("USD".into()),
        beneficiary_id: None,
        beneficiary_revision: None,
        policy_versions: serde_json::json!({"policy_revision": "default@1"}),
        approver_spec: serde_json::json!({"kind": "any_member", "quorum": 1, "sod": "none"}),
        ttl_secs: Some(3600),
        impact_preview: serde_json::json!({"gl_delta": "5000.0000"}),
        proposal_ref: None,
        request_nonce: 1,
        create_work_item: true,
        book_id: None,
    }
}

fn membership_spec(members: &[Uuid], quorum: i64, sod: &str) -> serde_json::Value {
    serde_json::json!({
        "kind": "memberships",
        "membership_ids": members.iter().map(|m| m.to_string()).collect::<Vec<_>>(),
        "quorum": quorum,
        "sod": sod,
    })
}

// ---------------------------------------------------------------------------
// §8.1 — policy: deterministic, versioned, explainable
// ---------------------------------------------------------------------------

/// The rule set evaluated is recorded and the decision is byte-stable for
/// identical input; deny precedence and unknown→require-approval hold.
#[tokio::test]
async fn policy_evaluation_is_deterministic_versioned_explainable() {
    if skip() {
        return;
    }
    let fx = fixture("p10-policy").await.expect("fixture");

    // No active set → the recorded decision is DENY (deny-by-default).
    let missing = service::evaluate_policy(
        &fx.harness.registry,
        &fx.owner_ctx,
        "p10-pol-missing",
        "default",
        PolicyInput {
            command_type: "payment.release".into(),
            contract_version: 1,
            book_id: Some(fx.book_id),
            target: None,
            payload_digest: "d".repeat(64),
            facts: serde_json::json!({}),
        },
    )
    .await;
    let result = committed(&missing);
    assert_eq!(result["outcome"], "DENY");

    // Author + activate a "default" set.
    let upsert = service::upsert_policy_set(
        &fx.harness.registry,
        &fx.owner_ctx,
        "p10-pol-upsert",
        NewPolicySet {
            name: "default".into(),
            description: Some("primary policy".into()),
            default_effect: PolicyEffect::Deny,
            activate: true,
            rules: vec![
                NewPolicyRule {
                    rule_key: "deny-huge-usd".into(),
                    name: "deny payments >= 1M USD".into(),
                    ordinal: 1,
                    effect: PolicyEffect::Deny,
                    condition: serde_json::json!([
                        {"op": "command_in", "values": ["payment.release"]},
                        {"op": "amount_gte", "value": "1000000.0000", "currency": "USD"},
                    ]),
                    approval_spec: None,
                },
                NewPolicyRule {
                    rule_key: "review-usd".into(),
                    name: "review payments >= 1000 USD".into(),
                    ordinal: 2,
                    effect: PolicyEffect::RequireApproval,
                    condition: serde_json::json!([
                        {"op": "command_in", "values": ["payment.release"]},
                        {"op": "amount_gte", "value": "1000.0000", "currency": "USD"},
                    ]),
                    approval_spec: Some(serde_json::json!({
                        "kind": "capability",
                        "capability": "payment:approve",
                        "quorum": 1,
                        "sod": "requester_neq_approver",
                    })),
                },
                NewPolicyRule {
                    rule_key: "allow-payment".into(),
                    name: "payments allowed".into(),
                    ordinal: 3,
                    effect: PolicyEffect::Allow,
                    condition: serde_json::json!([
                        {"op": "command_in", "values": ["payment.release"]},
                    ]),
                    approval_spec: None,
                },
            ],
        },
    )
    .await;
    let set = committed(&upsert);
    let set_id: Uuid = set["policy_set_id"].as_str().unwrap().parse().unwrap();
    assert_eq!(set["status"], "ACTIVE");
    assert_eq!(set["revision"], 1);

    // Deterministic: the same evaluation input yields the same decision
    // row (deterministic id + recorded verdict).
    let input = || PolicyInput {
        command_type: "payment.release".into(),
        contract_version: 1,
        book_id: Some(fx.book_id),
        target: None,
        payload_digest: "e".repeat(64),
        facts: serde_json::json!({"amount": "5000.0000", "currency": "USD"}),
    };
    let a = service::evaluate_policy(
        &fx.harness.registry,
        &fx.owner_ctx,
        "p10-pol-eval-a",
        "default",
        input(),
    )
    .await;
    let b = service::evaluate_policy(
        &fx.harness.registry,
        &fx.owner_ctx,
        "p10-pol-eval-b",
        "default",
        input(),
    )
    .await;
    let (ra, rb) = (committed(&a), committed(&b));
    assert_eq!(ra["decision_id"], rb["decision_id"]);
    assert_eq!(ra["outcome"], "REQUIRE_APPROVAL");
    // The decision cites the evaluated set and the matched rules.
    let decision_id: Uuid = ra["decision_id"].as_str().unwrap().parse().unwrap();
    let row = scoped_tx(&fx, move |tx| {
        Box::pin(async move { policy::get_decision(tx, &decision_id).await })
    })
    .await
    .expect("decision read")
    .expect("decision exists");
    assert_eq!(row.policy_set_id, Some(set_id));
    assert_eq!(row.policy_revision, "default@1");
    let matched = row.matched_rules.as_array().unwrap();
    assert!(matched.iter().any(|m| m["rule_key"] == "review-usd"));
    assert!(matched.iter().any(|m| m["rule_key"] == "allow-payment"));
    assert_eq!(row.outcome, PolicyEffect::RequireApproval);

    // Deny precedence — the huge payment is denied outright.
    let huge = service::evaluate_policy(
        &fx.harness.registry,
        &fx.owner_ctx,
        "p10-pol-eval-huge",
        "default",
        PolicyInput {
            command_type: "payment.release".into(),
            contract_version: 1,
            book_id: Some(fx.book_id),
            target: None,
            payload_digest: "f".repeat(64),
            facts: serde_json::json!({"amount": "2000000.0000", "currency": "USD"}),
        },
    )
    .await;
    assert_eq!(committed(&huge)["outcome"], "DENY");

    // Unknown fact (missing amount) → REQUIRE_APPROVAL with the unknown
    // recorded — unverifiable input escalates, never silently allows.
    let unknown = service::evaluate_policy(
        &fx.harness.registry,
        &fx.owner_ctx,
        "p10-pol-eval-unknown",
        "default",
        PolicyInput {
            command_type: "payment.release".into(),
            contract_version: 1,
            book_id: Some(fx.book_id),
            target: None,
            payload_digest: "0".repeat(64),
            facts: serde_json::json!({"currency": "USD"}),
        },
    )
    .await;
    let ru = committed(&unknown);
    assert_eq!(ru["outcome"], "REQUIRE_APPROVAL");
    let unknowns = ru["unknowns"].as_array().unwrap();
    assert!(unknowns
        .iter()
        .any(|u| u.as_str().unwrap().contains("fact_missing")));

    // Small payment → ALLOW.
    let small = service::evaluate_policy(
        &fx.harness.registry,
        &fx.owner_ctx,
        "p10-pol-eval-small",
        "default",
        PolicyInput {
            command_type: "payment.release".into(),
            contract_version: 1,
            book_id: Some(fx.book_id),
            target: None,
            payload_digest: "a".repeat(64),
            facts: serde_json::json!({"amount": "100.0000", "currency": "USD"}),
        },
    )
    .await;
    assert_eq!(committed(&small)["outcome"], "ALLOW");

    // Unmatched command → default DENY.
    let other = service::evaluate_policy(
        &fx.harness.registry,
        &fx.owner_ctx,
        "p10-pol-eval-other",
        "default",
        PolicyInput {
            command_type: "journal.post".into(),
            contract_version: 1,
            book_id: Some(fx.book_id),
            target: None,
            payload_digest: "b".repeat(64),
            facts: serde_json::json!({}),
        },
    )
    .await;
    assert_eq!(committed(&other)["outcome"], "DENY");

    // Versioning: a second revision bumps revision and moves the active
    // pin atomically.
    let v2 = service::upsert_policy_set(
        &fx.harness.registry,
        &fx.owner_ctx,
        "p10-pol-upsert-2",
        NewPolicySet {
            name: "default".into(),
            description: None,
            default_effect: PolicyEffect::Deny,
            activate: true,
            rules: vec![NewPolicyRule {
                rule_key: "allow-all".into(),
                name: "allow everything".into(),
                ordinal: 1,
                effect: PolicyEffect::Allow,
                condition: serde_json::json!([{"op": "command_in", "values": ["*"]}]),
                approval_spec: None,
            }],
        },
    )
    .await;
    let s2 = committed(&v2);
    assert_eq!(s2["revision"], 2);
    assert_eq!(s2["policy_revision"], "default@2");
    let entity = fx.entity_id;
    let active = scoped_tx(&fx, move |tx| {
        Box::pin(async move { policy::active_set(tx, entity, "default").await })
    })
    .await
    .expect("active set")
    .expect("exists");
    assert_eq!(active.revision, 2);
    let n_active = count_rows(
        &fx,
        "policy_sets",
        "WHERE name='default' AND status='ACTIVE'",
    )
    .await;
    assert_eq!(n_active, 1);
    // RETIRED revision cannot be re-activated.
    let reactivate = service::activate_policy_set(
        &fx.harness.registry,
        &fx.owner_ctx,
        "p10-pol-reactivate",
        "default",
        1,
    )
    .await;
    let err = reactivate.expect_err("retired revision");
    assert_eq!(err.code(), "FORBIDDEN");
    assert_eq!(err.reason(), "policy_revision_retired");
}

// ---------------------------------------------------------------------------
// §16 — the shared bound approval
// ---------------------------------------------------------------------------

/// An approval binds ONE bound digest + scope; a command for a different
/// digest or book never binds (fail closed at the FORBIDDEN boundary),
/// and the bound execution consumes it exactly once.
#[tokio::test]
async fn approval_binds_only_matching_digest_and_scope() {
    if skip() {
        return;
    }
    let fx = fixture("p10-approval-bind").await.expect("fixture");

    // An active allow-all "default" set — this test exercises binding, not
    // policy; without an active set every command denies by default.
    let allow = service::upsert_policy_set(
        &fx.harness.registry,
        &fx.owner_ctx,
        "p10-ab-allow",
        NewPolicySet {
            name: "default".into(),
            description: None,
            default_effect: PolicyEffect::Allow,
            activate: true,
            rules: vec![],
        },
    )
    .await;
    assert!(committed(&allow)["revision"].as_i64().unwrap() >= 1);

    let intent = intent_json(
        &fx,
        "bill.approve",
        serde_json::json!({"resource_kind": "bills", "resource_id": Uuid::new_v4().to_string(), "expected_version": 1}),
        serde_json::json!({"bill_id": Uuid::new_v4().to_string()}),
    );
    let bound = bound_intent_digest(&intent, &fx.owner_ctx);

    let requested = service::request_approval(
        &fx.harness.registry,
        &fx.owner_ctx,
        "p10-appr-request",
        NewApproval {
            bound_digest: bound.clone(),
            book_id: Some(fx.book_id),
            ..new_approval(&bound)
        },
    )
    .await;
    let req = committed(&requested);
    let approval_id: Uuid = req["approval_id"].as_str().unwrap().parse().unwrap();
    assert_eq!(req["state"], "REQUESTED");
    let work_item_id: Uuid = req["work_item_id"].as_str().unwrap().parse().unwrap();
    assert!(req["evidence_id"].as_str().is_some());
    // The approver WorkItem was created in the same UoW.
    let item = service::get_work_item(&fx.harness.registry, &fx.owner_ctx, work_item_id)
        .await
        .expect("work item read")
        .expect("exists");
    assert_eq!(item.source_kind.as_deref(), Some("approvals"));
    assert_eq!(item.dedupe_key, format!("approval:{approval_id}"));
    assert_eq!(item.status, WorkItemStatus::Open);
    assert!(item.required);

    // Re-request under the same nonce dedupes.
    let again = service::request_approval(
        &fx.harness.registry,
        &fx.owner_ctx,
        "p10-appr-request-again",
        NewApproval {
            bound_digest: bound.clone(),
            book_id: Some(fx.book_id),
            ..new_approval(&bound)
        },
    )
    .await;
    let again_r = committed(&again);
    assert_eq!(again_r["deduplicated"], true);
    assert_eq!(
        again_r["approval_id"].as_str().unwrap(),
        approval_id.to_string()
    );

    // A different intent never binds — FORBIDDEN, no committed outcome.
    let other_intent = intent_json(
        &fx,
        "bill.approve",
        serde_json::json!({"resource_kind": "bills", "resource_id": Uuid::new_v4().to_string(), "expected_version": 1}),
        serde_json::json!({"bill_id": Uuid::new_v4().to_string()}),
    );
    let wrong = service::execute_bound(
        &fx.harness.registry,
        &fx.owner_ctx,
        "p10-exec-wrong-digest",
        ExecuteInput {
            intent: other_intent,
            preview_id: None,
            approval_id: Some(approval_id),
            observed: ObservedFacts {
                source_version: Some(1),
                beneficiary_revision: None,
            },
        },
    )
    .await;
    let err = wrong.expect_err("digest mismatch");
    assert_eq!(err.code(), "FORBIDDEN");
    assert_eq!(err.reason(), "approval_digest_mismatch");

    // A different scope (entity-wide ctx) never binds either.
    let scope = service::execute_bound(
        &fx.harness.registry,
        &fx.entity_ctx,
        "p10-exec-wrong-scope",
        ExecuteInput {
            intent: intent.clone(),
            preview_id: None,
            approval_id: Some(approval_id),
            observed: ObservedFacts {
                source_version: Some(1),
                beneficiary_revision: None,
            },
        },
    )
    .await;
    let err = scope.expect_err("scope mismatch");
    assert_eq!(err.code(), "FORBIDDEN");
    // The envelope's own declared book cannot resolve under the entity-wide
    // ctx — the command fails closed before the approval is even read.
    assert_eq!(err.reason(), "intent_book_mismatch");

    // Decide + execute the exact bound intent — atomic consumption.
    let decided = service::decide_approval(
        &fx.harness.registry,
        &fx.approver_ctx,
        "p10-appr-decide",
        approval_id,
        ApprovalStepDecision::Approve,
        Some("reviewed".into()),
    )
    .await;
    assert_eq!(committed(&decided)["state"], "APPROVED");
    // The approver WorkItem resolved in the same UoW.
    let item = service::get_work_item(&fx.harness.registry, &fx.owner_ctx, work_item_id)
        .await
        .expect("work item read")
        .expect("exists");
    assert_eq!(item.status, WorkItemStatus::Resolved);
    assert!(item.resolution_command_id.is_some());

    let executed = service::execute_bound(
        &fx.harness.registry,
        &fx.owner_ctx,
        "p10-exec-ok",
        ExecuteInput {
            intent: intent.clone(),
            preview_id: None,
            approval_id: Some(approval_id),
            observed: ObservedFacts {
                source_version: Some(1),
                beneficiary_revision: None,
            },
        },
    )
    .await;
    let res = committed(&executed);
    assert_eq!(res["executed"], true);
    let row = service::get_approval(&fx.harness.registry, &fx.owner_ctx, approval_id)
        .await
        .expect("approval read")
        .expect("exists");
    assert!(row.consumed_command_id.is_some());
    // Evidence edge — the receipt carries the APPROVED_BY provenance link.
    assert_eq!(
        count_rows(&fx, "evidence_links", "WHERE link_kind='APPROVED_BY'").await,
        1
    );

    // Single-use — a second execution under a different idem key is a
    // stale recorded denial, not a re-bind.
    let replayed = service::execute_bound(
        &fx.harness.registry,
        &fx.owner_ctx,
        "p10-exec-replay",
        ExecuteInput {
            intent,
            preview_id: None,
            approval_id: Some(approval_id),
            observed: ObservedFacts {
                source_version: Some(1),
                beneficiary_revision: None,
            },
        },
    )
    .await;
    denied(&replayed, "APPROVAL_STALE");
    let row = service::get_approval(&fx.harness.registry, &fx.owner_ctx, approval_id)
        .await
        .expect("approval read")
        .expect("exists");
    assert_eq!(row.state, ApprovalState::Approved); // consumed, still APPROVED
}

/// Decisions linearize under the row lock: competing approvers append
/// serialized steps, the terminal transition happens once, and the loser
/// reads the terminal state deterministically.
#[tokio::test]
async fn concurrent_approver_steps_linearize() {
    if skip() {
        return;
    }
    let fx = fixture("p10-approver-race").await.expect("fixture");

    let intent = intent_json(
        &fx,
        "payment.release",
        serde_json::Value::Null,
        serde_json::json!({"payment_id": Uuid::new_v4().to_string()}),
    );
    let bound = bound_intent_digest(&intent, &fx.owner_ctx);

    let requested = service::request_approval(
        &fx.harness.registry,
        &fx.owner_ctx,
        "p10-race-request",
        NewApproval {
            operation: "payment.release".into(),
            bound_digest: bound,
            book_id: Some(fx.book_id),
            source_kind: Some("payments".into()),
            approver_spec: membership_spec(
                &[fx.approver_membership_id, fx.owner_membership_id],
                1,
                "none",
            ),
            ..new_approval("x".repeat(64).as_str())
        },
    )
    .await;
    let approval_id: Uuid = committed(&requested)["approval_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();

    // Two different members race — one APPROVE, one REJECT. Exactly one
    // lands; the loser reads the terminal state.
    let gate = RaceGate::new(3);
    let (r1, r2) = {
        let g1 = gate.clone();
        let g2 = gate.clone();
        let registry = fx.harness.registry.clone();
        let registry_b = registry.clone();
        let ctx_a = fx.approver_ctx.clone();
        let ctx_b = fx.owner_ctx.clone();
        let f1 = tokio::spawn(async move {
            g1.wait().await;
            service::decide_approval(
                &registry,
                &ctx_a,
                "p10-race-approve",
                approval_id,
                ApprovalStepDecision::Approve,
                None,
            )
            .await
        });
        let f2 = tokio::spawn(async move {
            g2.wait().await;
            service::decide_approval(
                &registry_b,
                &ctx_b,
                "p10-race-reject",
                approval_id,
                ApprovalStepDecision::Reject,
                None,
            )
            .await
        });
        gate.wait().await;
        (f1.await.unwrap(), f2.await.unwrap())
    };
    let results = [r1, r2];
    let wins = results.iter().filter(|r| r.is_ok()).count();
    assert_eq!(wins, 1, "exactly one decision lands");
    let loser = results.iter().find(|r| r.is_err()).expect("loser");
    let err = loser.as_ref().unwrap_err();
    assert_eq!(err.code(), "FORBIDDEN");
    assert!(err.reason().starts_with("approval_terminal:"));

    let row = service::get_approval(&fx.harness.registry, &fx.owner_ctx, approval_id)
        .await
        .expect("approval read")
        .expect("exists");
    assert!(matches!(
        row.state,
        ApprovalState::Approved | ApprovalState::Rejected
    ));
    let steps = scoped_tx(&fx, move |tx| {
        Box::pin(async move { approval::steps_for(tx, &approval_id).await })
    })
    .await
    .expect("steps");
    assert_eq!(steps.len(), 1);
    assert_eq!(steps[0].seq, 1);

    // A quorum-2 approval rejects the same member deciding twice.
    let requested2 = service::request_approval(
        &fx.harness.registry,
        &fx.owner_ctx,
        "p10-race-request-2",
        NewApproval {
            operation: "payment.release".into(),
            bound_digest: cmd_digest::sha256_hex(&serde_json::json!("i2").to_string()),
            book_id: Some(fx.book_id),
            approver_spec: membership_spec(
                &[fx.approver_membership_id, fx.owner_membership_id],
                2,
                "none",
            ),
            ..new_approval("y".repeat(64).as_str())
        },
    )
    .await;
    let approval2: Uuid = committed(&requested2)["approval_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let d1 = service::decide_approval(
        &fx.harness.registry,
        &fx.approver_ctx,
        "p10-q2-first",
        approval2,
        ApprovalStepDecision::Approve,
        None,
    )
    .await;
    assert_eq!(committed(&d1)["state"], "REQUESTED"); // quorum not met yet
    let dup = service::decide_approval(
        &fx.harness.registry,
        &fx.approver_ctx,
        "p10-q2-dup",
        approval2,
        ApprovalStepDecision::Approve,
        None,
    )
    .await;
    let err = dup.expect_err("double-decision denied");
    assert_eq!(err.code(), "FORBIDDEN");
    assert_eq!(err.reason(), "already_decided");
    // The second member's decision completes the quorum.
    let d2 = service::decide_approval(
        &fx.harness.registry,
        &fx.owner_ctx,
        "p10-q2-second",
        approval2,
        ApprovalStepDecision::Approve,
        None,
    )
    .await;
    assert_eq!(committed(&d2)["state"], "APPROVED");
}

/// SoD: the requester cannot approve their own request when the spec
/// requires requester≠approver.
#[tokio::test]
async fn approval_sod_self_approval_denied() {
    if skip() {
        return;
    }
    let fx = fixture("p10-sod").await.expect("fixture");

    let requested = service::request_approval(
        &fx.harness.registry,
        &fx.owner_ctx,
        "p10-sod-request",
        NewApproval {
            approver_spec: membership_spec(
                &[fx.owner_membership_id, fx.approver_membership_id],
                1,
                "requester_neq_approver",
            ),
            book_id: Some(fx.book_id),
            ..new_approval(&"z".repeat(64))
        },
    )
    .await;
    let approval_id: Uuid = committed(&requested)["approval_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();

    let self_approve = service::decide_approval(
        &fx.harness.registry,
        &fx.owner_ctx,
        "p10-sod-self",
        approval_id,
        ApprovalStepDecision::Approve,
        None,
    )
    .await;
    let err = self_approve.expect_err("self approval denied");
    assert_eq!(err.code(), "FORBIDDEN");
    assert_eq!(err.reason(), "self_approval");

    let ok = service::decide_approval(
        &fx.harness.registry,
        &fx.approver_ctx,
        "p10-sod-other",
        approval_id,
        ApprovalStepDecision::Approve,
        None,
    )
    .await;
    assert_eq!(committed(&ok)["state"], "APPROVED");
}

/// Sole-approver waiver (kernel level): when the only eligible approver is
/// the requester, `requester_neq_approver` is waived and the step carries
/// the audit marker; quorum 2 can never be met by one person, so it stays
/// denied.
#[tokio::test]
async fn approval_sod_sole_approver_waived_and_quorum_two_denied() {
    if skip() {
        return;
    }
    let fx = fixture("p10-sod-solo").await.expect("fixture");

    // One listed approver (the requester), quorum 1 -> waived.
    let requested = service::request_approval(
        &fx.harness.registry,
        &fx.owner_ctx,
        "p10-solo-request",
        NewApproval {
            approver_spec: membership_spec(&[fx.owner_membership_id], 1, "requester_neq_approver"),
            book_id: Some(fx.book_id),
            ..new_approval(&"s".repeat(64))
        },
    )
    .await;
    let approval_id: Uuid = committed(&requested)["approval_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let decided = service::decide_approval(
        &fx.harness.registry,
        &fx.owner_ctx,
        "p10-solo-decide",
        approval_id,
        ApprovalStepDecision::Approve,
        None,
    )
    .await;
    assert_eq!(committed(&decided)["state"], "APPROVED");

    // Quorum 2 with a single listed approver: never waived.
    let requested = service::request_approval(
        &fx.harness.registry,
        &fx.owner_ctx,
        "p10-solo-q2-request",
        NewApproval {
            approver_spec: membership_spec(&[fx.owner_membership_id], 2, "requester_neq_approver"),
            book_id: Some(fx.book_id),
            ..new_approval(&"t".repeat(64))
        },
    )
    .await;
    let approval_q2: Uuid = committed(&requested)["approval_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let err = service::decide_approval(
        &fx.harness.registry,
        &fx.owner_ctx,
        "p10-solo-q2-decide",
        approval_q2,
        ApprovalStepDecision::Approve,
        None,
    )
    .await
    .expect_err("quorum 2 solo must stay denied");
    assert_eq!(err.reason(), "self_approval");
}

/// Expiry is lazy-consistent: an overdue REQUESTED approval marks EXPIRED
/// inside the deciding UoW and records a DENIED outcome — the transition
/// and the denial are durable together.
#[tokio::test]
async fn approval_expiry_marks_and_denies() {
    if skip() {
        return;
    }
    let fx = fixture("p10-approval-expiry").await.expect("fixture");

    let requested = service::request_approval(
        &fx.harness.registry,
        &fx.owner_ctx,
        "p10-exp-request",
        NewApproval {
            // An already-elapsed TTL — expires_at lands in the past at
            // INSERT (no UPDATE; expires_at is a frozen binding column).
            ttl_secs: Some(-60),
            book_id: Some(fx.book_id),
            ..new_approval(&"e".repeat(64))
        },
    )
    .await;
    let approval_id: Uuid = committed(&requested)["approval_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();

    let decide = service::decide_approval(
        &fx.harness.registry,
        &fx.approver_ctx,
        "p10-exp-decide",
        approval_id,
        ApprovalStepDecision::Approve,
        None,
    )
    .await;
    let result = denied(&decide, "APPROVAL_STALE");
    assert_eq!(result["state"], "EXPIRED");
    let row = service::get_approval(&fx.harness.registry, &fx.owner_ctx, approval_id)
        .await
        .expect("approval read")
        .expect("exists");
    assert_eq!(row.state, ApprovalState::Expired);
    // Its approver WorkItem resolved in the same UoW.
    let items = service::list_work_items(
        &fx.harness.registry,
        &fx.owner_ctx,
        Some("approvals".to_string()),
        Some(WorkItemStatus::Resolved),
        10,
    )
    .await
    .expect("work items");
    assert_eq!(items.len(), 1);
}

/// Revoke is authorized (requester or policy:manage), terminal, and the
/// revoked approval can no longer decide.
#[tokio::test]
async fn approval_revoke_is_terminal_and_authorized() {
    if skip() {
        return;
    }
    let fx = fixture("p10-approval-revoke").await.expect("fixture");

    let requested = service::request_approval(
        &fx.harness.registry,
        &fx.owner_ctx,
        "p10-revoke-request",
        NewApproval {
            book_id: Some(fx.book_id),
            ..new_approval(&"r".repeat(64))
        },
    )
    .await;
    let approval_id: Uuid = committed(&requested)["approval_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();

    let revoked = service::revoke_approval(
        &fx.harness.registry,
        &fx.owner_ctx,
        "p10-revoke",
        approval_id,
        Some("withdrawn".into()),
    )
    .await;
    assert_eq!(committed(&revoked)["state"], "REVOKED");

    let decide = service::decide_approval(
        &fx.harness.registry,
        &fx.approver_ctx,
        "p10-revoke-decide",
        approval_id,
        ApprovalStepDecision::Approve,
        None,
    )
    .await;
    let err = decide.expect_err("revoked terminal");
    assert_eq!(err.code(), "FORBIDDEN");
    assert_eq!(err.reason(), "approval_terminal:REVOKED");
}

// ---------------------------------------------------------------------------
// §8.3 — WorkItem: durable attention + single-owner claim
// ---------------------------------------------------------------------------

fn new_work_item(queue: &str, dedupe: &str, priority: i32) -> NewWorkItem {
    NewWorkItem {
        item_type: "review".into(),
        book_id: None,
        source_kind: Some("tests".into()),
        source_id: Some(dedupe.to_string()),
        source_version: Some(1),
        title_key: "workitem.review".into(),
        safe_parameters: serde_json::json!({}),
        reason_code: Some("manual".into()),
        priority,
        due_at: None,
        queue: queue.into(),
        available_actions: serde_json::json!([]),
        blocked_reasons: serde_json::json!([]),
        evidence_refs: serde_json::json!([]),
        required: false,
        dedupe_key: dedupe.into(),
    }
}

/// Two workers racing `claim_next` take disjoint items; two workers
/// racing `claim` on one item get exactly one owner (lease_lost for the
/// loser) — never double-assigned.
#[tokio::test]
async fn workitem_single_owner_claim_under_competition() {
    if skip() {
        return;
    }
    let fx = fixture("p10-claim-race").await.expect("fixture");

    for i in 0..4 {
        let created = service::create_work_item(
            &fx.harness.registry,
            &fx.owner_ctx,
            &format!("p10-claim-seed-{i}"),
            new_work_item("review", &format!("wi-{i}"), 50 + i),
        )
        .await;
        committed(&created);
    }

    // Disjoint drain under concurrency.
    let gate = RaceGate::new(3);
    let (r1, r2) = {
        let g1 = gate.clone();
        let g2 = gate.clone();
        let registry = fx.harness.registry.clone();
        let registry_b = registry.clone();
        let ctx = fx.owner_ctx.clone();
        let ctx2 = fx.owner_ctx.clone();
        let f1 = tokio::spawn(async move {
            g1.wait().await;
            service::claim_next_work_item(
                &registry,
                &ctx,
                "p10-claim-a",
                "review",
                "worker-a",
                60_000,
                8,
            )
            .await
        });
        let f2 = tokio::spawn(async move {
            g2.wait().await;
            service::claim_next_work_item(
                &registry_b,
                &ctx2,
                "p10-claim-b",
                "review",
                "worker-b",
                60_000,
                8,
            )
            .await
        });
        gate.wait().await;
        (f1.await.unwrap(), f2.await.unwrap())
    };
    let claimed_a = committed(&r1)["claimed"].as_array().unwrap().clone();
    let claimed_b = committed(&r2)["claimed"].as_array().unwrap().clone();
    let ids_a: BTreeSet<String> = claimed_a
        .iter()
        .map(|i| i["work_item_id"].as_str().unwrap().to_string())
        .collect();
    let ids_b: BTreeSet<String> = claimed_b
        .iter()
        .map(|i| i["work_item_id"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(ids_a.intersection(&ids_b).count(), 0);
    assert_eq!(ids_a.len() + ids_b.len(), 4);

    // Direct claim race on a fresh item — exactly one owner.
    let created = service::create_work_item(
        &fx.harness.registry,
        &fx.owner_ctx,
        "p10-claim-single",
        new_work_item("review", "wi-single", 50),
    )
    .await;
    let item_id: Uuid = committed(&created)["work_item_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let gate = RaceGate::new(3);
    let (c1, c2) = {
        let g1 = gate.clone();
        let g2 = gate.clone();
        let registry = fx.harness.registry.clone();
        let registry_b = registry.clone();
        let ctx = fx.owner_ctx.clone();
        let ctx2 = fx.owner_ctx.clone();
        let f1 = tokio::spawn(async move {
            g1.wait().await;
            service::claim_work_item(&registry, &ctx, "p10-claim-1", item_id, "worker-a", 60_000)
                .await
        });
        let f2 = tokio::spawn(async move {
            g2.wait().await;
            service::claim_work_item(
                &registry_b,
                &ctx2,
                "p10-claim-2",
                item_id,
                "worker-b",
                60_000,
            )
            .await
        });
        gate.wait().await;
        (f1.await.unwrap(), f2.await.unwrap())
    };
    let results = [c1, c2];
    let wins = results.iter().filter(|r| r.is_ok()).count();
    assert_eq!(wins, 1);
    let loser = results.iter().find(|r| r.is_err()).expect("loser");
    let err = loser.as_ref().unwrap_err();
    assert_eq!(err.code(), "VERSION_CONFLICT");
    assert!(err.reason().starts_with("lease_lost:"));

    let item = service::get_work_item(&fx.harness.registry, &fx.owner_ctx, item_id)
        .await
        .expect("item")
        .expect("exists");
    assert_eq!(item.status, WorkItemStatus::InProgress);
    assert!(item.lease_owner.as_deref().unwrap().starts_with("worker-"));
    assert_eq!(item.fencing, 1);
}

/// Terminal transitions are recorded; a `required` item refuses
/// dismissal; resolve needs a reason and stamps the command.
#[tokio::test]
async fn workitem_lifecycle_transitions_and_required_control() {
    if skip() {
        return;
    }
    let fx = fixture("p10-workitem-life").await.expect("fixture");

    let created = service::create_work_item(
        &fx.harness.registry,
        &fx.owner_ctx,
        "p10-life-create",
        NewWorkItem {
            required: true,
            ..new_work_item("review", "wi-life", 50)
        },
    )
    .await;
    let item_id: Uuid = committed(&created)["work_item_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();

    // Required controls cannot be dismissed.
    let dismiss = service::transition_work_item(
        &fx.harness.registry,
        &fx.owner_ctx,
        "p10-life-dismiss",
        item_id,
        TransitionSpec {
            to: WorkItemStatus::Dismissed,
            worker: None,
            fencing: None,
            resolution: None,
            snoozed_until: None,
            blocked_reasons: None,
        },
    )
    .await;
    let err = dismiss.expect_err("required dismiss denied");
    assert_eq!(err.code(), "FORBIDDEN");
    assert_eq!(err.reason(), "required_control");

    // Claim → resolve requires the lease + a resolution.
    let claim = service::claim_work_item(
        &fx.harness.registry,
        &fx.owner_ctx,
        "p10-life-claim",
        item_id,
        "worker-a",
        60_000,
    )
    .await;
    let claimed = committed(&claim);
    let fencing = claimed["fencing"].as_i64().unwrap();

    let no_reason = service::transition_work_item(
        &fx.harness.registry,
        &fx.owner_ctx,
        "p10-life-noresolve",
        item_id,
        TransitionSpec {
            to: WorkItemStatus::Resolved,
            worker: Some("worker-a".into()),
            fencing: Some(fencing),
            resolution: None,
            snoozed_until: None,
            blocked_reasons: None,
        },
    )
    .await;
    let err = no_reason.expect_err("resolution required");
    assert_eq!(err.reason(), "resolution_required");

    // Wrong fencing → lease_lost.
    let wrong_fence = service::transition_work_item(
        &fx.harness.registry,
        &fx.owner_ctx,
        "p10-life-wrongfence",
        item_id,
        TransitionSpec {
            to: WorkItemStatus::Resolved,
            worker: Some("worker-a".into()),
            fencing: Some(fencing + 99),
            resolution: Some("done".into()),
            snoozed_until: None,
            blocked_reasons: None,
        },
    )
    .await;
    let err = wrong_fence.expect_err("stale fence");
    assert_eq!(err.code(), "VERSION_CONFLICT");

    let resolve = service::transition_work_item(
        &fx.harness.registry,
        &fx.owner_ctx,
        "p10-life-resolve",
        item_id,
        TransitionSpec {
            to: WorkItemStatus::Resolved,
            worker: Some("worker-a".into()),
            fencing: Some(fencing),
            resolution: Some("verified".into()),
            snoozed_until: None,
            blocked_reasons: None,
        },
    )
    .await;
    committed(&resolve);
    let item = service::get_work_item(&fx.harness.registry, &fx.owner_ctx, item_id)
        .await
        .expect("item")
        .expect("exists");
    assert_eq!(item.status, WorkItemStatus::Resolved);
    assert_eq!(item.resolution.as_deref(), Some("verified"));
    assert!(item.resolution_command_id.is_some());
    assert!(item.lease_owner.is_none()); // claim released

    // Terminal items reject further transitions.
    let again = service::transition_work_item(
        &fx.harness.registry,
        &fx.owner_ctx,
        "p10-life-again",
        item_id,
        TransitionSpec {
            to: WorkItemStatus::Open,
            worker: None,
            fencing: None,
            resolution: None,
            snoozed_until: None,
            blocked_reasons: None,
        },
    )
    .await;
    let err = again.expect_err("terminal");
    assert!(err.reason().starts_with("work_item_terminal:RESOLVED"));
}

// ---------------------------------------------------------------------------
// Dead letter → WorkItem source path
// ---------------------------------------------------------------------------

/// A job's terminal failure emits `substrate.dead_lettered` on `workitems`;
/// the sync projects it into a required review item once; resolving the
/// dead letter resolves the item from the source side, in one UoW.
#[tokio::test]
async fn dead_letter_projects_workitem_and_resolves_source_driven() {
    if skip() {
        return;
    }
    let fx = fixture("p10-deadletter").await.expect("fixture");

    // Fabricate a dead letter through the real P08 path: enqueue, claim,
    // permanent failure → dead_letters row + workitems-channel delivery.
    let job = core_lib::finance::jobs::NewJob {
        handler: "test.handler".into(),
        handler_version: 1,
        dedupe_key: "p10-poison".into(),
        input: serde_json::json!({"marker": "poison"}),
        entity_id: fx.entity_id,
        book_id: Some(fx.book_id),
        command_id: None,
        effect_id: None,
        due_at: None,
        max_attempts: 1,
        correlation_id: None,
        causation_id: None,
    };
    let tenant_id = fx.tenant.tenant_id;
    let job_c = job.clone();
    scoped_tx(&fx, move |tx| {
        Box::pin(async move {
            core_lib::finance::jobs::queue::enqueue(tx, &tenant_id, &job_c)
                .await
                .map_err(|e| error::WorkflowError::dependency(e.to_string()))
        })
    })
    .await
    .expect("enqueue");

    let spec = core_lib::finance::jobs::ClaimSpec {
        worker: "p10-w".into(),
        limit: 1,
        lease_ms: 60_000,
        max_inflight: 8,
    };
    let claimed = scoped_tx(&fx, move |tx| {
        let spec = spec.clone();
        Box::pin(async move {
            core_lib::finance::jobs::queue::claim(tx, &spec)
                .await
                .map_err(|e| error::WorkflowError::dependency(e.to_string()))
        })
    })
    .await
    .expect("claim");
    let job_row = claimed[0].clone();
    let lease = job_row.lease(60_000);
    let kind = scoped_tx(&fx, move |tx| {
        let lease = lease.clone();
        Box::pin(async move {
            core_lib::finance::jobs::queue::fail(
                tx,
                job_row.job_id,
                &lease,
                &core_lib::finance::jobs::Failure {
                    class: core_lib::finance::jobs::FailureClass::Permanent,
                    code: "PERMANENT".into(),
                    reason: "poison".into(),
                },
            )
            .await
            .map_err(|e| error::WorkflowError::dependency(e.to_string()))
        })
    })
    .await
    .expect("fail");
    assert!(matches!(
        kind,
        core_lib::finance::jobs::FinalizeKind::DeadLettered
    ));
    assert_eq!(
        count_rows(&fx, "dead_letters", "WHERE source_kind='JOB'").await,
        1
    );
    assert_eq!(
        count_rows(&fx, "outbox_deliveries", "WHERE channel='workitems'").await,
        1
    );

    // The projector syncs inside the command UoW — claim → project →
    // mark_delivered are one commit.
    let sync =
        service::sync_dead_letter_work_items(&fx.harness.registry, &fx.owner_ctx, "p10-sync-1", 8)
            .await;
    let projected = committed(&sync)["projected"].as_array().unwrap().clone();
    assert_eq!(projected.len(), 1);
    let wi_id: Uuid = projected[0]["work_item_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let item = service::get_work_item(&fx.harness.registry, &fx.owner_ctx, wi_id)
        .await
        .expect("projected item")
        .expect("exists");
    assert_eq!(item.item_type, "dead-letter.review");
    assert_eq!(item.queue, "dead-letters");
    assert_eq!(item.source_kind.as_deref(), Some("dead_letters"));
    assert_eq!(item.status, WorkItemStatus::Open);
    assert!(item.required);
    let actions = item.available_actions.as_array().unwrap();
    assert_eq!(actions.len(), 2); // retry + resolve

    // Second sync — the delivery is delivered; nothing re-projects.
    let sync2 =
        service::sync_dead_letter_work_items(&fx.harness.registry, &fx.owner_ctx, "p10-sync-2", 8)
            .await;
    assert_eq!(committed(&sync2)["projected"].as_array().unwrap().len(), 0);

    // Source-driven resolution: resolve the dead letter — its WorkItem
    // resolves in the same UoW, stamped with the resolve command id.
    let dlid: Uuid = item.source_id.as_deref().unwrap().parse().unwrap();
    let resolve = service::resolve_dead_letter(
        &fx.harness.registry,
        &fx.owner_ctx,
        "p10-dl-resolve",
        dlid,
        "retried manually",
    )
    .await;
    let rec = receipt_of(resolve.expect("resolve"));
    assert_eq!(rec.state.as_str(), "SUCCEEDED");
    assert_eq!(rec.result.as_ref().unwrap()["work_items_resolved"], 1);
    let item = service::get_work_item(&fx.harness.registry, &fx.owner_ctx, wi_id)
        .await
        .expect("item after resolve")
        .expect("exists");
    assert_eq!(item.status, WorkItemStatus::Resolved);
    assert_eq!(item.resolution.as_deref(), Some("retried manually"));
    assert_eq!(item.resolution_command_id, Some(rec.command_id));
}

// ---------------------------------------------------------------------------
// §17 — action preview: materialize → validity window → stale rejection
// ---------------------------------------------------------------------------

/// A preview persists the resolved plan (policy decision + intended
/// effects + evidence artifact) without executing; executing inside the
/// validity window stamps EXECUTED and materializes the plan's effects.
#[tokio::test]
async fn preview_materialize_then_execute_inside_window() {
    if skip() {
        return;
    }
    let fx = fixture("p10-preview-ok").await.expect("fixture");

    // Allow journal.post via policy so the previewed command may execute.
    let upsert = service::upsert_policy_set(
        &fx.harness.registry,
        &fx.owner_ctx,
        "p10-prev-policy",
        NewPolicySet {
            name: "default".into(),
            description: None,
            default_effect: PolicyEffect::Deny,
            activate: true,
            rules: vec![NewPolicyRule {
                rule_key: "allow-journal".into(),
                name: "journal posts allowed".into(),
                ordinal: 1,
                effect: PolicyEffect::Allow,
                condition: serde_json::json!([
                    {"op": "command_in", "values": ["journal.post"]},
                ]),
                approval_spec: None,
            }],
        },
    )
    .await;
    committed(&upsert);

    let intent = intent_json(
        &fx,
        "journal.post",
        serde_json::json!({"resource_kind": "journal_entries", "resource_id": Uuid::new_v4().to_string(), "expected_version": 4}),
        serde_json::json!({"lines": [{"account": "1000", "debit": "10.0000"}, {"account": "2000", "credit": "10.0000"}]}),
    );
    let bound = bound_intent_digest(&intent, &fx.owner_ctx);
    let target = intent["target"].clone();

    let preview = service::create_preview(
        &fx.harness.registry,
        &fx.owner_ctx,
        "p10-prev-create",
        NewPreview {
            command_type: "journal.post".into(),
            contract_version: 1,
            book_id: Some(fx.book_id),
            bound_digest: bound,
            target: Some(target),
            intended_effects: serde_json::json!([
                {"effect_kind": "JOURNAL_POSTED", "key": "je:1", "target_book_id": fx.book_id.to_string(), "result_ref": "je-1"},
            ]),
            plan_extra: serde_json::json!({"resolved_accounts": 2}),
            evidence_refs: serde_json::json!([]),
            policy_set_name: "default".into(),
            policy_facts: serde_json::json!({}),
            ttl_secs: Some(3600),
        },
    )
    .await;
    let res = committed(&preview);
    let preview_id: Uuid = res["preview_id"].as_str().unwrap().parse().unwrap();
    assert_eq!(res["status"], "VALID");
    assert_eq!(res["policy_outcome"], "ALLOW");
    assert_eq!(res["policy_revision"], "default@1");
    assert!(res["evidence_id"].as_str().is_some());
    assert!(res["policy_decision_id"].as_str().is_some());

    // Dedupe — the same bound intent replays onto the live VALID preview.
    let replayed = service::create_preview(
        &fx.harness.registry,
        &fx.owner_ctx,
        "p10-prev-create-2",
        NewPreview {
            command_type: "journal.post".into(),
            contract_version: 1,
            book_id: Some(fx.book_id),
            bound_digest: bound_intent_digest(&intent, &fx.owner_ctx),
            target: Some(intent["target"].clone()),
            intended_effects: serde_json::json!([]),
            plan_extra: serde_json::json!({}),
            evidence_refs: serde_json::json!([]),
            policy_set_name: "default".into(),
            policy_facts: serde_json::json!({}),
            ttl_secs: None,
        },
    )
    .await;
    let res2 = committed(&replayed);
    assert_eq!(res2["deduplicated"], true);
    assert_eq!(res2["preview_id"].as_str().unwrap(), preview_id.to_string());

    // Execute inside the window — observed source_version matches the
    // pinned expected_version (4).
    let executed = service::execute_bound(
        &fx.harness.registry,
        &fx.owner_ctx,
        "p10-prev-exec",
        ExecuteInput {
            intent: intent.clone(),
            preview_id: Some(preview_id),
            approval_id: None,
            observed: ObservedFacts {
                source_version: Some(4),
                beneficiary_revision: None,
            },
        },
    )
    .await;
    let res = committed(&executed);
    assert_eq!(res["executed"], true);
    assert_eq!(res["effects"], 1);
    let row = service::get_preview(&fx.harness.registry, &fx.owner_ctx, preview_id)
        .await
        .expect("preview")
        .expect("exists");
    assert_eq!(row.status, PreviewStatus::Executed);
    // The recorded effect landed on the command's effect table.
    assert_eq!(
        count_rows(&fx, "command_effects", "WHERE effect_kind='JOURNAL_POSTED'").await,
        1
    );

    // A second execute under a different idem key sees EXECUTED → stale.
    let again = service::execute_bound(
        &fx.harness.registry,
        &fx.owner_ctx,
        "p10-prev-exec-2",
        ExecuteInput {
            intent,
            preview_id: Some(preview_id),
            approval_id: None,
            observed: ObservedFacts {
                source_version: Some(4),
                beneficiary_revision: None,
            },
        },
    )
    .await;
    denied(&again, "APPROVAL_STALE");
}

/// Executing from a preview whose bound world moved marks it STALE in the
/// same UoW and records the denial — authorization version, policy
/// revision, source version, or TTL expiry each close the window.
#[tokio::test]
async fn stale_preview_rejection_marks_and_denies() {
    if skip() {
        return;
    }
    let fx = fixture("p10-preview-stale").await.expect("fixture");

    let upsert = service::upsert_policy_set(
        &fx.harness.registry,
        &fx.owner_ctx,
        "p10-stale-policy",
        NewPolicySet {
            name: "default".into(),
            description: None,
            default_effect: PolicyEffect::Deny,
            activate: true,
            rules: vec![NewPolicyRule {
                rule_key: "allow-journal".into(),
                name: "journal posts allowed".into(),
                ordinal: 1,
                effect: PolicyEffect::Allow,
                condition: serde_json::json!([
                    {"op": "command_in", "values": ["journal.post"]},
                ]),
                approval_spec: None,
            }],
        },
    )
    .await;
    committed(&upsert);

    let mk_intent = |fx: &Fx| {
        intent_json(
            fx,
            "journal.post",
            serde_json::json!({"resource_kind": "journal_entries", "resource_id": Uuid::new_v4().to_string(), "expected_version": 2}),
            serde_json::json!({"lines": []}),
        )
    };

    let make_preview = |fx: &Fx, key: &str, bound: String| NewPreview {
        command_type: "journal.post".into(),
        contract_version: 1,
        book_id: Some(fx.book_id),
        bound_digest: bound,
        target: Some(
            serde_json::json!({"resource_kind": "journal_entries", "resource_id": Uuid::new_v4().to_string(), "expected_version": 2}),
        ),
        intended_effects: serde_json::json!([]),
        plan_extra: serde_json::json!({"k": key}),
        evidence_refs: serde_json::json!([]),
        policy_set_name: "default".into(),
        policy_facts: serde_json::json!({}),
        ttl_secs: Some(3600),
    };

    // (a) authorization_version moved → STALE.
    let intent_a = mk_intent(&fx);
    let pa = service::create_preview(
        &fx.harness.registry,
        &fx.owner_ctx,
        "p10-stale-pa",
        make_preview(&fx, "a", bound_intent_digest(&intent_a, &fx.owner_ctx)),
    )
    .await;
    let pa_id: Uuid = committed(&pa)["preview_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    fx.harness
        .registry
        .catalog
        .execute_unprepared(&format!(
            "UPDATE global_catalog.entity_memberships \
             SET authorization_version=authorization_version+1, version=version+1, \
             updated_at=NOW() WHERE id='{}'",
            fx.owner_membership_id
        ))
        .await
        .unwrap();
    // Fresh ctx pins the bumped version.
    let moved_ctx = authorization::resolve_rest(
        &fx.harness.registry,
        &fx.tenant.ctx(&fx.owner_id.to_string()),
        &authorization::RequestSelection {
            entity_id: Some(fx.entity_id),
            book_id: Some(fx.book_id),
            correlation_id: None,
            causation_id: None,
        },
    )
    .await
    .expect("moved ctx");
    let stale_exec = service::execute_bound(
        &fx.harness.registry,
        &moved_ctx,
        "p10-stale-exec-a",
        ExecuteInput {
            intent: intent_a.clone(),
            preview_id: Some(pa_id),
            approval_id: None,
            observed: ObservedFacts {
                source_version: Some(2),
                beneficiary_revision: None,
            },
        },
    )
    .await;
    denied(&stale_exec, "APPROVAL_STALE");
    let row = service::get_preview(&fx.harness.registry, &moved_ctx, pa_id)
        .await
        .expect("preview")
        .expect("exists");
    assert_eq!(row.status, PreviewStatus::Stale);
    assert_eq!(
        row.staleness_reason.as_deref(),
        Some("authorization_version_moved")
    );

    // (b) policy revision moved → STALE.
    let intent_b = mk_intent(&fx);
    let pb = service::create_preview(
        &fx.harness.registry,
        &moved_ctx,
        "p10-stale-pb",
        make_preview(&fx, "b", bound_intent_digest(&intent_b, &moved_ctx)),
    )
    .await;
    let pb_id: Uuid = committed(&pb)["preview_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let v2 = service::upsert_policy_set(
        &fx.harness.registry,
        &moved_ctx,
        "p10-stale-policy-2",
        NewPolicySet {
            name: "default".into(),
            description: None,
            default_effect: PolicyEffect::Allow,
            activate: true,
            rules: vec![],
        },
    )
    .await;
    committed(&v2);
    let stale_exec_b = service::execute_bound(
        &fx.harness.registry,
        &moved_ctx,
        "p10-stale-exec-b",
        ExecuteInput {
            intent: intent_b.clone(),
            preview_id: Some(pb_id),
            approval_id: None,
            observed: ObservedFacts {
                source_version: Some(2),
                beneficiary_revision: None,
            },
        },
    )
    .await;
    denied(&stale_exec_b, "APPROVAL_STALE");
    let row = service::get_preview(&fx.harness.registry, &moved_ctx, pb_id)
        .await
        .expect("preview")
        .expect("exists");
    assert_eq!(row.status, PreviewStatus::Stale);
    assert_eq!(
        row.staleness_reason.as_deref(),
        Some("policy_revision_moved")
    );

    // (c) source version moved past the pinned expected_version → STALE.
    let intent_c = mk_intent(&fx);
    let pc = service::create_preview(
        &fx.harness.registry,
        &moved_ctx,
        "p10-stale-pc",
        make_preview(&fx, "c", bound_intent_digest(&intent_c, &moved_ctx)),
    )
    .await;
    let pc_id: Uuid = committed(&pc)["preview_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let stale_exec_c = service::execute_bound(
        &fx.harness.registry,
        &moved_ctx,
        "p10-stale-exec-c",
        ExecuteInput {
            intent: intent_c.clone(),
            preview_id: Some(pc_id),
            approval_id: None,
            observed: ObservedFacts {
                source_version: Some(3), // moved past pinned 2
                beneficiary_revision: None,
            },
        },
    )
    .await;
    denied(&stale_exec_c, "APPROVAL_STALE");
    let row = service::get_preview(&fx.harness.registry, &moved_ctx, pc_id)
        .await
        .expect("preview")
        .expect("exists");
    assert_eq!(row.status, PreviewStatus::Stale);
    assert_eq!(
        row.staleness_reason.as_deref(),
        Some("source_version_moved")
    );

    // (d) TTL expiry → EXPIRED mark + denial.
    let intent_d = mk_intent(&fx);
    let pd = service::create_preview(
        &fx.harness.registry,
        &moved_ctx,
        "p10-stale-pd",
        NewPreview {
            ttl_secs: Some(-60),
            ..make_preview(&fx, "d", bound_intent_digest(&intent_d, &moved_ctx))
        },
    )
    .await;
    let pd_id: Uuid = committed(&pd)["preview_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let stale_exec_d = service::execute_bound(
        &fx.harness.registry,
        &moved_ctx,
        "p10-stale-exec-d",
        ExecuteInput {
            intent: intent_d.clone(),
            preview_id: Some(pd_id),
            approval_id: None,
            observed: ObservedFacts {
                source_version: Some(2),
                beneficiary_revision: None,
            },
        },
    )
    .await;
    denied(&stale_exec_d, "APPROVAL_STALE");
    let row = service::get_preview(&fx.harness.registry, &moved_ctx, pd_id)
        .await
        .expect("preview")
        .expect("exists");
    assert_eq!(row.status, PreviewStatus::Expired);
    assert_eq!(row.staleness_reason.as_deref(), Some("preview_expired"));

    // (e) digest mismatch — a different intent never binds, FORBIDDEN.
    let intent_e = intent_json(
        &fx,
        "journal.post",
        serde_json::json!({"resource_kind": "journal_entries", "resource_id": Uuid::new_v4().to_string(), "expected_version": 2}),
        serde_json::json!({"lines": [{"different": true}]}),
    );
    let pe = service::create_preview(
        &fx.harness.registry,
        &moved_ctx,
        "p10-stale-pe",
        make_preview(&fx, "e", bound_intent_digest(&mk_intent(&fx), &moved_ctx)),
    )
    .await;
    let pe_id: Uuid = committed(&pe)["preview_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let wrong = service::execute_bound(
        &fx.harness.registry,
        &moved_ctx,
        "p10-stale-exec-e",
        ExecuteInput {
            intent: intent_e,
            preview_id: Some(pe_id),
            approval_id: None,
            observed: ObservedFacts {
                source_version: Some(2),
                beneficiary_revision: None,
            },
        },
    )
    .await;
    let err = wrong.expect_err("digest mismatch");
    assert_eq!(err.code(), "FORBIDDEN");
    assert_eq!(err.reason(), "preview_digest_mismatch");
}
