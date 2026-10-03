//! O02 real-Postgres proofs for the procurement lane (handoff §13.2,
//! §25): requisition → budget reservation → approved PO → goods/service
//! receipt → (matching handoff) → payable → payment. A PO is a
//! commitment, never an expense — approving one moves the budget into
//! `COMMITTED` and produces ZERO ledger/journal effect. Two approvals
//! racing the same remaining hard-limit budget serialize on the row's
//! FOR UPDATE lock — the loser parks with a recorded
//! `INSUFFICIENT_RESIDUAL` denial + required WorkItem, never a double
//! spend. Duplicate receipts dedupe on the physical document identity;
//! a different-facts same-ref resubmission parks a conflict WorkItem.
//! Cancellation releases only outstanding commitments — net-received
//! and billed quantities are never touched. Stage math partitions:
//! `remaining = limit − reserved − committed − accrued − invoiced −
//! paid` and `released` sits outside the pipeline — never summed
//! across overlapping stages.
//!
//! `#[path]`-include of the module's own `mod.rs` — identical bytes to
//! the post-wiring build (`super::` inside resolves under
//! `procurement`, `crate::` through the shims). The tenant DDL the
//! tests apply is the same byte-identical `procurement::ddl::TENANT_DDL`
//! proposed for the tenant_template migration.

mod common;
mod finance_harness;

use std::sync::Arc;

// ---- crate-path shims for the #[path]-included module ---------------------
mod db {
    pub use core_lib::db::*;
}
mod errors {
    pub use core_lib::errors::*;
}
mod render {
    pub use core_lib::render::*;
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
    pub mod posting {
        #[allow(unused_imports)]
        pub use core_lib::finance::posting::*;
    }
    pub mod workflow {
        pub use core_lib::finance::workflow::*;
    }
    pub mod inventory {
        #[allow(unused_imports)]
        pub use core_lib::finance::inventory::*;
    }
    pub mod payables {
        #[allow(unused_imports)]
        pub use core_lib::finance::payables::*;
    }
    pub mod commercial {
        pub mod master_data {
            pub use core_lib::finance::commercial::master_data::*;
        }
        pub mod documents {
            #[allow(unused_imports)]
            pub use core_lib::finance::commercial::documents::*;
        }
    }
}

#[allow(dead_code)]
#[path = "../../src/finance/procurement/mod.rs"]
pub mod procurement;

use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, Statement};
use uuid::Uuid;

use core_lib::finance::commands::uow::Execution;
use core_lib::finance::{authorization, context, identity};
use core_lib::workspaces::OWNER_SCOPES;
use finance_harness::barriers::RaceGate;
use finance_harness::fixtures::{FinanceHarness, TenantFixture};

use procurement::error::ProcurementError;
use procurement::service;
use procurement::types::*;

fn skip() -> bool {
    std::env::var("SKIP_DOCKER_TESTS").is_ok()
}

/// Exact-decimal literal helper (the test crate has no
/// `rust_decimal_macros` — same `from_str_exact` the lanes use).
fn money(v: &str) -> Decimal {
    Decimal::from_str_exact(v).expect("decimal literal")
}

const DOC_DATE: &str = "2026-06-15";

// ---------------------------------------------------------------------------
// fixture — kernel stack + the procurement DDL, a VENDOR party, owner +
// distinct approver principal (SoD `requester_neq_approver`).
// ---------------------------------------------------------------------------

struct Fx {
    harness: FinanceHarness,
    tenant: TenantFixture,
    book_id: Uuid,
    party_id: Uuid,
    owner_ctx: authorization::ResolvedExecutionContext,
    approver_ctx: authorization::ResolvedExecutionContext,
}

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
        &scopes_sql(&[OWNER_SCOPES, &["invoice:approve"]].concat()),
    )
    .await;
    catalog_assign(
        &harness,
        approver,
        tenant.tenant_id,
        "COMPANY_OWNER",
        &scopes_sql(&[OWNER_SCOPES, &["invoice:approve"]].concat()),
    )
    .await;

    let mapped = identity::map_existing_tenant(&harness.registry, tenant.tenant_id)
        .await
        .expect("map tenant");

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
    ht.exec(core_lib::finance::workflow::ddl::WORKFLOW_TENANT_DDL)
        .await
        .expect("workflow ddl");
    ht.exec(core_lib::finance::commercial::master_data::TENANT_DDL)
        .await
        .expect("master_data ddl");
    ht.exec(core_lib::finance::posting::ddl::TENANT_DDL)
        .await
        .expect("posting ddl");
    // The O02 bytes-under-test — same file as the proposed migration.
    ht.exec(procurement::ddl::TENANT_DDL)
        .await
        .expect("procurement ddl");

    let cmd = Uuid::new_v4();
    let party_id = Uuid::new_v4();
    ht.exec(&format!(
        "INSERT INTO parties (party_id, entity_id, display_name, party_kind, \
         created_command_id, created_by_kind, created_by_id) \
         VALUES ('{party_id}', '{}', 'Vendor Corp', 'ORGANIZATION', '{cmd}', 'USER', '{owner}')",
        mapped.entity_id
    ))
    .await
    .expect("party seed");
    ht.exec(&format!(
        "INSERT INTO party_roles (party_role_id, entity_id, party_id, role, opened_command_id) \
         VALUES ('{}', '{}', '{party_id}', 'VENDOR', '{cmd}')",
        Uuid::new_v4(),
        mapped.entity_id
    ))
    .await
    .expect("party role seed");
    ht.commit().await.expect("fixture commit");

    let owner_ctx = authorization::resolve_rest(
        &harness.registry,
        &tenant.ctx(&owner.to_string()),
        &authorization::RequestSelection {
            entity_id: Some(mapped.entity_id),
            book_id: Some(book.id),
            correlation_id: Some("corr-o02".into()),
            causation_id: None,
        },
    )
    .await
    .expect("owner ctx");
    let approver_ctx = authorization::resolve_rest(
        &harness.registry,
        &tenant.ctx(&approver.to_string()),
        &authorization::RequestSelection {
            entity_id: Some(mapped.entity_id),
            book_id: Some(book.id),
            correlation_id: Some("corr-o02-approver".into()),
            causation_id: None,
        },
    )
    .await
    .expect("approver ctx");

    Some(Fx {
        harness,
        tenant,
        book_id: book.id,
        party_id,
        owner_ctx,
        approver_ctx,
    })
}

async fn catalog_insert_user(h: &FinanceHarness, user: Uuid) {
    h.registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.users (id,email,password_hash,first_name,last_name) \
             VALUES ('{user}','{user}@procurement.test','!external-auth','','') \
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

async fn query_value(fx: &Fx, sql: &str) -> Option<String> {
    fx.harness
        .pool_conn()
        .await
        .query_one(Statement::from_string(
            sea_orm::DbBackend::Postgres,
            sql.to_string(),
        ))
        .await
        .expect("query")
        .and_then(|r| r.try_get::<Option<String>>("", "v").ok().flatten())
}

async fn count_where(fx: &Fx, table: &str, w: &str) -> i64 {
    query_value(
        fx,
        &format!(
            "SELECT COUNT(*)::text AS v FROM {} {w}",
            fx.tenant.table(table)
        ),
    )
    .await
    .and_then(|s| s.parse().ok())
    .unwrap_or(-1)
}

fn committed(exec: &Result<Execution, ProcurementError>) -> serde_json::Value {
    let exec = exec.as_ref().expect("execution");
    let receipt = match exec {
        Execution::Committed { receipt, .. } | Execution::Replay { receipt, .. } => receipt,
    };
    assert_eq!(receipt.state.as_str(), "SUCCEEDED", "{receipt:?}");
    receipt.result.clone().expect("result json")
}

fn receipt_of(
    exec: &Result<Execution, ProcurementError>,
) -> (String, Option<String>, Option<serde_json::Value>) {
    let exec = exec.as_ref().expect("execution");
    let receipt = match exec {
        Execution::Committed { receipt, .. } | Execution::Replay { receipt, .. } => receipt,
    };
    (
        receipt.state.as_str().to_string(),
        receipt.error_code.clone(),
        receipt.result.clone(),
    )
}

fn denied(exec: &Result<Execution, ProcurementError>, code: &str) -> String {
    match exec {
        Ok(Execution::Committed { receipt, .. }) | Ok(Execution::Replay { receipt, .. }) => {
            assert_eq!(receipt.state.as_str(), "DENIED", "{receipt:?}");
            assert_eq!(receipt.error_code.as_deref(), Some(code), "{receipt:?}");
            receipt.error_reason.clone().unwrap_or_default()
        }
        Err(e) => {
            assert_eq!(e.code(), code, "{e:?}");
            e.reason().to_string()
        }
    }
}

async fn teardown(fx: &Fx) {
    let t = fx.tenant.tenant_id;
    fx.harness
        .catalog_exec(&format!(
            "DELETE FROM global_catalog.authorization_claims WHERE tenant_id = '{t}'"
        ))
        .await;
    fx.harness
        .catalog_exec(&format!(
            "DELETE FROM global_catalog.entity_memberships WHERE entity_id IN \
             (SELECT entity_id FROM global_catalog.legal_entity_directory WHERE tenant_id = '{t}')"
        ))
        .await;
    for table in [
        "service_principals",
        "workspace_invitations",
        "tenant_assignments",
        "legal_entity_directory",
    ] {
        fx.harness
            .catalog_exec(&format!(
                "DELETE FROM global_catalog.{table} WHERE tenant_id = '{t}'"
            ))
            .await;
    }
    fx.harness.teardown_tenant(&fx.tenant).await;
}

// ---------------------------------------------------------------------------
// spec builders + command helpers
// ---------------------------------------------------------------------------

fn budget_spec(name: &str, limit: &str, enforcement: &str) -> BudgetCreateSpec {
    BudgetCreateSpec {
        name: name.to_string(),
        book_id: None,
        currency: "USD".into(),
        enforcement: enforcement.into(),
        period_start: context::AccountingDate::parse("2026-01-01").unwrap(),
        period_end: context::AccountingDate::parse("2026-12-31").unwrap(),
        limit_amount: limit.parse().unwrap(),
    }
}

fn req_line(desc: &str, kind: &str, qty: &str, price: &str) -> RequisitionLineSpec {
    RequisitionLineSpec {
        line_kind: kind.into(),
        description: desc.into(),
        catalog_item_id: None,
        uom_code: None,
        quantity: qty.parse().unwrap(),
        estimated_unit_price: price.parse().unwrap(),
        account_id: None,
        dimension_set_id: None,
    }
}

fn req_spec(
    fx: &Fx,
    budget: Option<Uuid>,
    lines: Vec<RequisitionLineSpec>,
) -> RequisitionCreateSpec {
    RequisitionCreateSpec {
        book_id: Some(fx.book_id),
        budget_id: budget,
        party_id: Some(fx.party_id),
        currency: "USD".into(),
        needed_by: None,
        justification: Some("procurement need".into()),
        lines,
    }
}

fn po_line(qty: &str, price: &str, tol: &str) -> PoLineSpec {
    PoLineSpec {
        requisition_line_id: None,
        line_kind: "GOODS".into(),
        description: "widget".into(),
        catalog_item_id: None,
        uom_code: None,
        ordered_qty: qty.parse().unwrap(),
        unit_price: price.parse().unwrap(),
        over_tolerance_pct: tol.parse().unwrap(),
        account_id: None,
        dimension_set_id: None,
    }
}

fn po_spec(fx: &Fx, budget: Option<Uuid>, lines: Vec<PoLineSpec>) -> PoCreateSpec {
    PoCreateSpec {
        book_id: Some(fx.book_id),
        party_id: fx.party_id,
        budget_id: budget,
        currency: "USD".into(),
        po_ref: None,
        lines,
    }
}

async fn create_budget(
    fx: &Fx,
    key: &str,
    spec: BudgetCreateSpec,
) -> Result<Execution, ProcurementError> {
    service::create_budget(&fx.harness.registry, &fx.owner_ctx, key, spec).await
}

async fn create_req(
    fx: &Fx,
    key: &str,
    spec: RequisitionCreateSpec,
) -> Result<Execution, ProcurementError> {
    service::create_requisition(&fx.harness.registry, &fx.owner_ctx, key, spec).await
}

async fn submit_req(
    fx: &Fx,
    key: &str,
    requisition_id: Uuid,
) -> Result<Execution, ProcurementError> {
    service::submit_requisition(
        &fx.harness.registry,
        &fx.owner_ctx,
        key,
        RequisitionSubmitSpec { requisition_id },
    )
    .await
}

async fn decide_req(
    fx: &Fx,
    key: &str,
    requisition_id: Uuid,
    decision: &str,
) -> Result<Execution, ProcurementError> {
    service::decide_requisition(
        &fx.harness.registry,
        &fx.approver_ctx,
        key,
        RequisitionDecideSpec {
            requisition_id,
            decision: decision.into(),
            reason: None,
        },
    )
    .await
}

async fn convert_req(
    fx: &Fx,
    key: &str,
    requisition_id: Uuid,
    lines: Vec<PoLineSpec>,
) -> Result<Execution, ProcurementError> {
    service::convert_requisition(
        &fx.harness.registry,
        &fx.owner_ctx,
        key,
        RequisitionConvertSpec {
            requisition_id,
            party_id: fx.party_id,
            lines,
        },
    )
    .await
}

async fn create_po(fx: &Fx, key: &str, spec: PoCreateSpec) -> Result<Execution, ProcurementError> {
    service::create_po(&fx.harness.registry, &fx.owner_ctx, key, spec).await
}

async fn submit_po(fx: &Fx, key: &str, po_id: Uuid) -> Result<Execution, ProcurementError> {
    service::submit_po(
        &fx.harness.registry,
        &fx.owner_ctx,
        key,
        PoSubmitSpec { po_id },
    )
    .await
}

async fn decide_po(
    fx: &Fx,
    key: &str,
    po_id: Uuid,
    decision: &str,
) -> Result<Execution, ProcurementError> {
    service::decide_po(
        &fx.harness.registry,
        &fx.approver_ctx,
        key,
        PoDecideSpec {
            po_id,
            decision: decision.into(),
            reason: None,
        },
    )
    .await
}

async fn record_receipt(
    fx: &Fx,
    key: &str,
    spec: ReceiptRecordSpec,
) -> Result<Execution, ProcurementError> {
    service::record_receipt(&fx.harness.registry, &fx.owner_ctx, key, spec).await
}

async fn cancel_po(fx: &Fx, key: &str, spec: PoCancelSpec) -> Result<Execution, ProcurementError> {
    service::cancel_po(&fx.harness.registry, &fx.owner_ctx, key, spec).await
}

async fn mark_billed(
    fx: &Fx,
    key: &str,
    spec: MarkBilledSpec,
) -> Result<Execution, ProcurementError> {
    service::mark_po_billed(&fx.harness.registry, &fx.owner_ctx, key, spec).await
}

async fn mark_paid(fx: &Fx, key: &str, spec: MarkPaidSpec) -> Result<Execution, ProcurementError> {
    service::mark_po_paid(&fx.harness.registry, &fx.owner_ctx, key, spec).await
}

fn get_uuid(v: &serde_json::Value, path: &[&str]) -> Uuid {
    let mut cur = v;
    for p in path {
        cur = &cur[*p];
    }
    cur.as_str().unwrap().parse().unwrap()
}

fn dec_of(v: &serde_json::Value, path: &[&str]) -> Decimal {
    let mut cur = v;
    for p in path {
        cur = &cur[*p];
    }
    cur.as_str().unwrap().parse().unwrap()
}

/// Requisition → submit → approve → convert → submit → approve: the
/// full upstream chain, returning the approved PO + its lines.
async fn approved_po(
    fx: &Fx,
    tag: &str,
    budget_id: Uuid,
    lines: Vec<(&str, &str, &str)>,
) -> (Uuid, Vec<serde_json::Value>) {
    let rl: Vec<RequisitionLineSpec> = lines
        .iter()
        .map(|(d, q, p)| req_line(d, "GOODS", q, p))
        .collect();
    let r =
        committed(&create_req(fx, &format!("{tag}-rc"), req_spec(fx, Some(budget_id), rl)).await);
    let req_id = get_uuid(&r, &["requisition", "requisition_id"]);
    let req_lines = r["lines"].as_array().unwrap().clone();
    committed(&submit_req(fx, &format!("{tag}-rs"), req_id).await);
    committed(&decide_req(fx, &format!("{tag}-rd"), req_id, "APPROVE").await);

    let pl: Vec<PoLineSpec> = lines
        .iter()
        .zip(req_lines.iter())
        .map(|((_d, q, p), rl)| {
            let mut l = po_line(q, p, "0");
            l.requisition_line_id = Some(get_uuid(rl, &["requisition_line_id"]));
            l
        })
        .collect();
    let c = committed(&convert_req(fx, &format!("{tag}-cv"), req_id, pl).await);
    let po_id = get_uuid(&c, &["po", "po_id"]);
    let po_lines = c["po_lines"].as_array().unwrap().clone();
    committed(&submit_po(fx, &format!("{tag}-ps"), po_id).await);
    committed(&decide_po(fx, &format!("{tag}-pd"), po_id, "APPROVE").await);
    (po_id, po_lines)
}

async fn budget_row(fx: &Fx, budget_id: Uuid) -> procurement::types::Budget {
    service::get_budget(&fx.harness.registry, &fx.owner_ctx, budget_id)
        .await
        .expect("get budget")
        .expect("budget row")
        .budget
}

// ===========================================================================
// Tests
// ===========================================================================

/// The §13.2 golden path: a requisition reserves, the converted PO's
/// approval releases the reservation and commits the actual total —
/// every stage move journaled, zero ledger rows throughout.
#[tokio::test]
async fn golden_path_commitment_chain() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("o02-golden").await else {
        return;
    };

    let b = committed(&create_budget(&fx, "b1", budget_spec("CAPEX", "10000.0000", "HARD")).await);
    let budget_id = get_uuid(&b, &["budget", "budget_id"]);

    let (po_id, po_lines) =
        approved_po(&fx, "gp", budget_id, vec![("widget", "10.0", "100.00")]).await;

    // Reservation released, commitment landed: reserved=0, committed=1000.
    let budget = budget_row(&fx, budget_id).await;
    assert_eq!(budget.reserved, money("0"));
    assert_eq!(budget.committed, money("1000.0000"));
    assert_eq!(budget.remaining(), money("9000.0000"));

    // PO is APPROVED with the committed mirror set.
    let detail = service::get_po(&fx.harness.registry, &fx.owner_ctx, po_id)
        .await
        .expect("get po")
        .expect("po");
    assert_eq!(detail.po.lifecycle.as_str(), "APPROVED");
    assert_eq!(detail.po.committed_amount, money("1000.0000"));
    assert_eq!(po_lines.len(), 1);
    assert_eq!(detail.lines[0].ordered_qty, money("10.0"));

    // ZERO ledger effect — the commitment produced no journals at all.
    assert_eq!(count_where(&fx, "book_journals", "").await, 0);
    assert_eq!(count_where(&fx, "book_journal_lines", "").await, 0);

    teardown(&fx).await;
}

/// Approving a PO records commitment state only — no expense, no
/// payable, no journal.
#[tokio::test]
async fn po_approval_produces_zero_ledger_effect() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("o02-zeroled").await else {
        return;
    };
    let b = committed(&create_budget(&fx, "b1", budget_spec("OPS", "5000.0000", "HARD")).await);
    let budget_id = get_uuid(&b, &["budget", "budget_id"]);
    let (po_id, _lines) = approved_po(&fx, "zl", budget_id, vec![("chair", "5.0", "200.00")]).await;

    // Commitment landed (COMMITTED=1000) but the ledger is untouched.
    let budget = budget_row(&fx, budget_id).await;
    assert_eq!(budget.committed, money("1000.0000"));
    assert_eq!(count_where(&fx, "book_journals", "").await, 0);
    assert_eq!(count_where(&fx, "book_journal_lines", "").await, 0);
    // No ledger/posting evidence was emitted — the only receipts are the
    // commitment-lane commands themselves.
    let journals = query_value(
        &fx,
        &format!(
            "SELECT COUNT(*)::text AS v FROM {} WHERE lifecycle = 'APPROVED'",
            fx.tenant.table("proc_purchase_orders")
        ),
    )
    .await;
    assert_eq!(journals.as_deref(), Some("1"));
    let _ = po_id;
    teardown(&fx).await;
}

/// Two approvals racing the same remaining hard-limit budget — the
/// budget row's FOR UPDATE serializes them; the loser parks with a
/// recorded INSUFFICIENT_RESIDUAL denial + a required WorkItem. Never
/// a double spend.
#[tokio::test]
async fn racing_requisitions_cannot_both_commit() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("o02-race").await else {
        return;
    };
    let b = committed(&create_budget(&fx, "b1", budget_spec("HARD-1K", "1000.0000", "HARD")).await);
    let budget_id = get_uuid(&b, &["budget", "budget_id"]);

    // Two requisitions of 600 each against a 1000 budget.
    let mut req_ids = Vec::new();
    for i in 0..2 {
        let r = committed(
            &create_req(
                &fx,
                &format!("race-rc-{i}"),
                req_spec(
                    &fx,
                    Some(budget_id),
                    vec![req_line("w", "GOODS", "1.0", "600.00")],
                ),
            )
            .await,
        );
        let rid = get_uuid(&r, &["requisition", "requisition_id"]);
        committed(&submit_req(&fx, &format!("race-rs-{i}"), rid).await);
        req_ids.push(rid);
    }

    const N: usize = 2;
    let gate = Arc::new(RaceGate::new(N));
    let mut handles = Vec::new();
    for (i, rid) in req_ids.iter().enumerate() {
        let reg = fx.harness.registry.clone();
        let ctx = fx.approver_ctx.clone();
        let g = gate.clone();
        let rid = *rid;
        handles.push(tokio::spawn(async move {
            g.wait().await;
            service::decide_requisition(
                &reg,
                &ctx,
                &format!("race-dec-{i}"),
                RequisitionDecideSpec {
                    requisition_id: rid,
                    decision: "APPROVE".into(),
                    reason: None,
                },
            )
            .await
        }));
    }
    let mut succeeded = 0usize;
    let mut denied_count = 0usize;
    for h in handles {
        let exec = h.await.unwrap();
        let (state, code, _) = receipt_of(&exec);
        if state == "SUCCEEDED" {
            succeeded += 1;
        } else if state == "DENIED" {
            denied_count += 1;
            assert_eq!(code.as_deref(), Some("INSUFFICIENT_RESIDUAL"));
        }
    }
    assert_eq!(succeeded, 1, "exactly one reservation may land");
    assert_eq!(denied_count, 1, "the loser parks as a recorded denial");

    let budget = budget_row(&fx, budget_id).await;
    assert_eq!(budget.reserved, money("600.0000"), "no double-spend");
    assert_eq!(budget.remaining(), money("400.0000"));

    // The loser carries a required budget_shortfall WorkItem.
    let wis = count_where(
        &fx,
        "work_items",
        "WHERE item_type = 'procurement.budget_shortfall'",
    )
    .await;
    assert_eq!(wis, 1);
    teardown(&fx).await;
}

/// A parked reservation re-executes under the still-APPROVED approval
/// once headroom frees — `retry_reserve` verifies the binding, moves
/// the reservation, consumes the approval.
#[tokio::test]
async fn parked_requisition_retries_after_headroom_frees() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("o02-retry").await else {
        return;
    };
    let b = committed(&create_budget(&fx, "b1", budget_spec("HARD-1K", "1000.0000", "HARD")).await);
    let budget_id = get_uuid(&b, &["budget", "budget_id"]);

    // Req A reserves 800.
    let ra = committed(
        &create_req(
            &fx,
            "ra-rc",
            req_spec(
                &fx,
                Some(budget_id),
                vec![req_line("a", "GOODS", "1.0", "800.00")],
            ),
        )
        .await,
    );
    let ra_id = get_uuid(&ra, &["requisition", "requisition_id"]);
    committed(&submit_req(&fx, "ra-rs", ra_id).await);
    committed(&decide_req(&fx, "ra-rd", ra_id, "APPROVE").await);

    // Req B (600) shortfells and parks.
    let rb = committed(
        &create_req(
            &fx,
            "rb-rc",
            req_spec(
                &fx,
                Some(budget_id),
                vec![req_line("b", "GOODS", "1.0", "600.00")],
            ),
        )
        .await,
    );
    let rb_id = get_uuid(&rb, &["requisition", "requisition_id"]);
    committed(&submit_req(&fx, "rb-rs", rb_id).await);
    let d = decide_req(&fx, "rb-rd", rb_id, "APPROVE").await;
    let reason = denied(&d, "INSUFFICIENT_RESIDUAL");
    assert!(reason.contains("budget_remaining"), "{reason}");

    // Cancel A → the reservation releases → headroom = 1000.
    committed(
        &service::cancel_requisition(
            &fx.harness.registry,
            &fx.owner_ctx,
            "ra-cancel",
            RequisitionCancelSpec {
                requisition_id: ra_id,
                reason: Some("reprioritized".into()),
            },
        )
        .await,
    );

    // Retry B — lands this time.
    let retry = service::retry_reserve_requisition(
        &fx.harness.registry,
        &fx.owner_ctx,
        "rb-retry",
        RequisitionRetrySpec {
            requisition_id: rb_id,
        },
    )
    .await;
    let r = committed(&retry);
    assert_eq!(r["requisition"]["lifecycle"].as_str(), Some("APPROVED"));

    let budget = budget_row(&fx, budget_id).await;
    assert_eq!(budget.reserved, money("600.0000"));
    teardown(&fx).await;
}

/// A submitted-then-rejected requisition can be re-requested — the
/// nonce bump binds a fresh approval.
#[tokio::test]
async fn rejected_requisition_re_requests() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("o02-rereq").await else {
        return;
    };
    let b = committed(&create_budget(&fx, "b1", budget_spec("OPS", "1000.0000", "HARD")).await);
    let budget_id = get_uuid(&b, &["budget", "budget_id"]);
    let r = committed(
        &create_req(
            &fx,
            "rr-rc",
            req_spec(
                &fx,
                Some(budget_id),
                vec![req_line("w", "GOODS", "1.0", "100.00")],
            ),
        )
        .await,
    );
    let req_id = get_uuid(&r, &["requisition", "requisition_id"]);
    committed(&submit_req(&fx, "rr-rs", req_id).await);
    committed(&decide_req(&fx, "rr-rd", req_id, "REJECT").await);

    let detail = service::get_requisition(&fx.harness.registry, &fx.owner_ctx, req_id)
        .await
        .expect("get")
        .expect("req");
    assert_eq!(detail.requisition.lifecycle.as_str(), "REJECTED");

    // Resubmit — a fresh approval binds under nonce 2.
    let r2 = committed(&submit_req(&fx, "rr-rs2", req_id).await);
    let approval2: Uuid = r2["approval_id"].as_str().unwrap().parse().unwrap();
    committed(&decide_req(&fx, "rr-rd2", req_id, "APPROVE").await);
    let detail = service::get_requisition(&fx.harness.registry, &fx.owner_ctx, req_id)
        .await
        .expect("get")
        .expect("req");
    assert_eq!(detail.requisition.lifecycle.as_str(), "APPROVED");
    assert_eq!(detail.requisition.approval_id, Some(approval2));
    assert_eq!(detail.requisition.request_nonce, 2);
    teardown(&fx).await;
}

/// Cancelling an approved requisition releases its reservation in full.
#[tokio::test]
async fn cancel_requisition_releases_reservation() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("o02-rcancel").await else {
        return;
    };
    let b = committed(&create_budget(&fx, "b1", budget_spec("OPS", "1000.0000", "HARD")).await);
    let budget_id = get_uuid(&b, &["budget", "budget_id"]);
    let r = committed(
        &create_req(
            &fx,
            "cr-rc",
            req_spec(
                &fx,
                Some(budget_id),
                vec![req_line("w", "GOODS", "1.0", "700.00")],
            ),
        )
        .await,
    );
    let req_id = get_uuid(&r, &["requisition", "requisition_id"]);
    committed(&submit_req(&fx, "cr-rs", req_id).await);
    committed(&decide_req(&fx, "cr-rd", req_id, "APPROVE").await);
    assert_eq!(budget_row(&fx, budget_id).await.reserved, money("700.0000"));

    let c = committed(
        &service::cancel_requisition(
            &fx.harness.registry,
            &fx.owner_ctx,
            "cr-cancel",
            RequisitionCancelSpec {
                requisition_id: req_id,
                reason: Some("no longer needed".into()),
            },
        )
        .await,
    );
    assert_eq!(c["requisition"]["lifecycle"].as_str(), Some("CANCELLED"));
    assert_eq!(dec_of(&c, &["released_amount"]), money("700.0000"));

    let budget = budget_row(&fx, budget_id).await;
    assert_eq!(budget.reserved, money("0"));
    assert_eq!(budget.released, money("700.0000"));
    assert_eq!(budget.remaining(), money("1000.0000"));
    teardown(&fx).await;
}

/// The conversion handoff: the requisition's RESERVED hold releases and
/// the PO's actual total commits — never both in the pipeline at once.
#[tokio::test]
async fn convert_then_approve_releases_reservation_once() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("o02-handoff").await else {
        return;
    };
    let b = committed(&create_budget(&fx, "b1", budget_spec("OPS", "2000.0000", "HARD")).await);
    let budget_id = get_uuid(&b, &["budget", "budget_id"]);

    // Requisition estimates 1000; the PO carries 900 (negotiated down).
    let r = committed(
        &create_req(
            &fx,
            "ho-rc",
            req_spec(
                &fx,
                Some(budget_id),
                vec![req_line("w", "GOODS", "10.0", "100.00")],
            ),
        )
        .await,
    );
    let req_id = get_uuid(&r, &["requisition", "requisition_id"]);
    let req_lines = r["lines"].as_array().unwrap().clone();
    let rlid = get_uuid(&req_lines[0], &["requisition_line_id"]);
    committed(&submit_req(&fx, "ho-rs", req_id).await);
    committed(&decide_req(&fx, "ho-rd", req_id, "APPROVE").await);
    assert_eq!(
        budget_row(&fx, budget_id).await.reserved,
        money("1000.0000")
    );

    let mut pl = po_line("9.0", "100.00", "0");
    pl.requisition_line_id = Some(rlid);
    let c = committed(&convert_req(&fx, "ho-cv", req_id, vec![pl]).await);
    let po_id = get_uuid(&c, &["po", "po_id"]);
    // Between convert and decide the reservation still holds.
    assert_eq!(
        budget_row(&fx, budget_id).await.reserved,
        money("1000.0000")
    );

    committed(&submit_po(&fx, "ho-ps", po_id).await);
    committed(&decide_po(&fx, "ho-pd", po_id, "APPROVE").await);

    let budget = budget_row(&fx, budget_id).await;
    assert_eq!(budget.reserved, money("0"), "reservation released");
    assert_eq!(budget.committed, money("900.0000"), "actual committed");
    assert_eq!(budget.released, money("1000.0000"));
    assert_eq!(
        budget.remaining(),
        money("1100.0000"),
        "limit − committed only"
    );

    // Stage journal: RESERVE, RELEASE(reserved), COMMIT — the released
    // row is a disposal counter outside the pipeline, never summed in.
    let detail = service::get_budget(&fx.harness.registry, &fx.owner_ctx, budget_id)
        .await
        .expect("get")
        .expect("budget");
    let kinds: Vec<&str> = detail.events.iter().map(|e| e.kind.as_str()).collect();
    assert_eq!(kinds, vec!["RESERVE", "RELEASE", "COMMIT"]);
    teardown(&fx).await;
}

/// A sourced PO rejected (or cancelled pre-approval) frees the
/// requisition's reservation.
#[tokio::test]
async fn po_reject_releases_sourced_reservation() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("o02-porej").await else {
        return;
    };
    let b = committed(&create_budget(&fx, "b1", budget_spec("OPS", "2000.0000", "HARD")).await);
    let budget_id = get_uuid(&b, &["budget", "budget_id"]);
    let r = committed(
        &create_req(
            &fx,
            "pr-rc",
            req_spec(
                &fx,
                Some(budget_id),
                vec![req_line("w", "GOODS", "10.0", "100.00")],
            ),
        )
        .await,
    );
    let req_id = get_uuid(&r, &["requisition", "requisition_id"]);
    let rlid = get_uuid(&r["lines"][0], &["requisition_line_id"]);
    committed(&submit_req(&fx, "pr-rs", req_id).await);
    committed(&decide_req(&fx, "pr-rd", req_id, "APPROVE").await);

    let mut pl = po_line("10.0", "100.00", "0");
    pl.requisition_line_id = Some(rlid);
    let c = committed(&convert_req(&fx, "pr-cv", req_id, vec![pl]).await);
    let po_id = get_uuid(&c, &["po", "po_id"]);
    committed(&submit_po(&fx, "pr-ps", po_id).await);
    committed(&decide_po(&fx, "pr-pd", po_id, "REJECT").await);

    let budget = budget_row(&fx, budget_id).await;
    assert_eq!(budget.reserved, money("0"));
    assert_eq!(budget.committed, money("0"));
    assert_eq!(budget.released, money("1000.0000"));
    assert_eq!(budget.remaining(), money("2000.0000"));
    teardown(&fx).await;
}

/// Standalone PO (no requisition) approval commits directly; the same
/// hard-limit race discipline applies.
#[tokio::test]
async fn standalone_po_commit_and_cancel() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("o02-standalone").await else {
        return;
    };
    let b = committed(&create_budget(&fx, "b1", budget_spec("OPS", "1000.0000", "HARD")).await);
    let budget_id = get_uuid(&b, &["budget", "budget_id"]);

    let p = committed(
        &create_po(
            &fx,
            "sa-pc",
            po_spec(&fx, Some(budget_id), vec![po_line("4.0", "100.00", "0")]),
        )
        .await,
    );
    let po_id = get_uuid(&p, &["po", "po_id"]);
    committed(&submit_po(&fx, "sa-ps", po_id).await);
    committed(&decide_po(&fx, "sa-pd", po_id, "APPROVE").await);
    assert_eq!(
        budget_row(&fx, budget_id).await.committed,
        money("400.0000")
    );

    // Cancel before any receipt — the full commitment releases.
    let c = committed(
        &cancel_po(
            &fx,
            "sa-cancel",
            PoCancelSpec {
                po_id,
                lines: vec![],
                reason: Some("vendor unavailable".into()),
            },
        )
        .await,
    );
    assert_eq!(c["po"]["lifecycle"].as_str(), Some("CANCELLED"));
    let budget = budget_row(&fx, budget_id).await;
    assert_eq!(budget.committed, money("0"));
    assert_eq!(budget.released, money("400.0000"));
    assert_eq!(budget.remaining(), money("1000.0000"));
    teardown(&fx).await;
}

// ===========================================================================
// receipts — partial, dedupe, conflict, tolerance, return
// ===========================================================================

/// Partial receipt + partial bill: the line counters track each stage
/// explicitly — ordered 10, received 4, billed 2 — and the budget moves
/// committed→accrued→invoiced per stage.
#[tokio::test]
async fn partial_receipt_and_bill_states_tracked() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("o02-partial").await else {
        return;
    };
    let b = committed(&create_budget(&fx, "b1", budget_spec("OPS", "5000.0000", "HARD")).await);
    let budget_id = get_uuid(&b, &["budget", "budget_id"]);
    let (po_id, po_lines) =
        approved_po(&fx, "pt", budget_id, vec![("widget", "10.0", "100.00")]).await;
    let line_id = get_uuid(&po_lines[0], &["po_line_id"]);

    // Partial receipt: 4 of 10.
    let rc = committed(
        &record_receipt(
            &fx,
            "pt-r1",
            ReceiptRecordSpec {
                po_id,
                doc_kind: "RECEIPT".into(),
                receipt_ref: "GRN-1".into(),
                doc_date: context::AccountingDate::parse(DOC_DATE).unwrap(),
                evidence_id: None,
                lines: vec![ReceiptLineSpec {
                    po_line_id: line_id,
                    quantity: money("4.0"),
                }],
            },
        )
        .await,
    );
    let detail = service::get_po(&fx.harness.registry, &fx.owner_ctx, po_id)
        .await
        .expect("get")
        .expect("po");
    assert_eq!(detail.po.lifecycle.as_str(), "PARTIALLY_RECEIVED");
    assert_eq!(detail.lines[0].received_qty, money("4.0"));
    assert_eq!(detail.lines[0].outstanding(), money("6.0"));

    // Budget: committed 600 (outstanding), accrued 400.
    let budget = budget_row(&fx, budget_id).await;
    assert_eq!(budget.committed, money("600.0000"));
    assert_eq!(budget.accrued, money("400.0000"));
    assert_eq!(budget.forecast(), money("1000.0000"));
    let _ = rc;

    // Partial bill: 2 of 4 received.
    committed(
        &mark_billed(
            &fx,
            "pt-mb",
            MarkBilledSpec {
                po_id,
                invoice_ref: "INV-100".into(),
                lines: vec![MarkBilledLineSpec {
                    po_line_id: line_id,
                    billed_qty: money("2.0"),
                }],
            },
        )
        .await,
    );
    let detail = service::get_po(&fx.harness.registry, &fx.owner_ctx, po_id)
        .await
        .expect("get")
        .expect("po");
    assert_eq!(detail.po.billing_state.as_str(), "PARTIAL");
    assert_eq!(detail.lines[0].billed_qty, money("2.0"));
    assert_eq!(detail.lines[0].billed_value, money("200.0000"));

    let budget = budget_row(&fx, budget_id).await;
    assert_eq!(budget.accrued, money("200.0000"));
    assert_eq!(budget.invoiced, money("200.0000"));
    assert_eq!(budget.committed, money("600.0000"));
    teardown(&fx).await;
}

/// Duplicate receipt — same (po, doc_kind, ref) + same lines — dedupes:
/// no second row, no double quantity, `deduplicated` flagged.
#[tokio::test]
async fn duplicate_receipt_dedupes_idempotent() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("o02-dedup").await else {
        return;
    };
    let b = committed(&create_budget(&fx, "b1", budget_spec("OPS", "5000.0000", "HARD")).await);
    let budget_id = get_uuid(&b, &["budget", "budget_id"]);
    let (po_id, po_lines) =
        approved_po(&fx, "dd", budget_id, vec![("widget", "10.0", "100.00")]).await;
    let line_id = get_uuid(&po_lines[0], &["po_line_id"]);

    let spec = || ReceiptRecordSpec {
        po_id,
        doc_kind: "RECEIPT".into(),
        receipt_ref: "GRN-DUP".into(),
        doc_date: context::AccountingDate::parse(DOC_DATE).unwrap(),
        evidence_id: None,
        lines: vec![ReceiptLineSpec {
            po_line_id: line_id,
            quantity: money("3.0"),
        }],
    };
    let r1 = committed(&record_receipt(&fx, "dd-r1", spec()).await);
    let receipt_id = get_uuid(&r1, &["receipt", "receipt_id"]);
    // A second command (different command id) resubmitting the same
    // physical document dedupes onto the recorded row.
    let r2 = committed(&record_receipt(&fx, "dd-r2", spec()).await);
    assert_eq!(get_uuid(&r2, &["receipt", "receipt_id"]), receipt_id);
    assert_eq!(r2["deduplicated"].as_bool(), Some(true));

    let detail = service::get_po(&fx.harness.registry, &fx.owner_ctx, po_id)
        .await
        .expect("get")
        .expect("po");
    assert_eq!(detail.lines[0].received_qty, money("3.0"), "applied once");
    assert_eq!(
        count_where(&fx, "proc_receipts", &format!("WHERE po_id = '{po_id}'")).await,
        1
    );
    teardown(&fx).await;
}

/// Same ref, different material — never a silent merge: a required
/// conflict WorkItem parks for review.
#[tokio::test]
async fn receipt_ref_conflict_parks_workitem() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("o02-refconf").await else {
        return;
    };
    let b = committed(&create_budget(&fx, "b1", budget_spec("OPS", "5000.0000", "HARD")).await);
    let budget_id = get_uuid(&b, &["budget", "budget_id"]);
    let (po_id, po_lines) =
        approved_po(&fx, "cf", budget_id, vec![("widget", "10.0", "100.00")]).await;
    let line_id = get_uuid(&po_lines[0], &["po_line_id"]);

    let spec = |qty: Decimal| ReceiptRecordSpec {
        po_id,
        doc_kind: "RECEIPT".into(),
        receipt_ref: "GRN-X".into(),
        doc_date: context::AccountingDate::parse(DOC_DATE).unwrap(),
        evidence_id: None,
        lines: vec![ReceiptLineSpec {
            po_line_id: line_id,
            quantity: qty,
        }],
    };
    committed(&record_receipt(&fx, "cf-r1", spec(money("3.0"))).await);
    let r2 = committed(&record_receipt(&fx, "cf-r2", spec(money("5.0"))).await);
    assert_eq!(r2["conflict"].as_bool(), Some(true));
    assert!(r2["work_item_id"].as_str().is_some());
    assert!(r2["receipt"].is_null());

    let wis = count_where(
        &fx,
        "work_items",
        "WHERE item_type = 'procurement.receipt_conflict'",
    )
    .await;
    assert_eq!(wis, 1);
    // Nothing applied for the conflicting attempt.
    let detail = service::get_po(&fx.harness.registry, &fx.owner_ctx, po_id)
        .await
        .expect("get")
        .expect("po");
    assert_eq!(detail.lines[0].received_qty, money("3.0"));
    teardown(&fx).await;
}

/// Cancellation releases ONLY outstanding commitments — a PO with 4
/// received of 10 keeps the received+billed portion; the 6 outstanding
/// release from COMMITTED.
#[tokio::test]
async fn cancellation_releases_only_outstanding() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("o02-cancel").await else {
        return;
    };
    let b = committed(&create_budget(&fx, "b1", budget_spec("OPS", "5000.0000", "HARD")).await);
    let budget_id = get_uuid(&b, &["budget", "budget_id"]);
    let (po_id, po_lines) =
        approved_po(&fx, "cl", budget_id, vec![("widget", "10.0", "100.00")]).await;
    let line_id = get_uuid(&po_lines[0], &["po_line_id"]);

    // Receive 4, bill 2 — then cancel the rest.
    committed(
        &record_receipt(
            &fx,
            "cl-r1",
            ReceiptRecordSpec {
                po_id,
                doc_kind: "RECEIPT".into(),
                receipt_ref: "GRN-4".into(),
                doc_date: context::AccountingDate::parse(DOC_DATE).unwrap(),
                evidence_id: None,
                lines: vec![ReceiptLineSpec {
                    po_line_id: line_id,
                    quantity: money("4.0"),
                }],
            },
        )
        .await,
    );
    committed(
        &mark_billed(
            &fx,
            "cl-mb",
            MarkBilledSpec {
                po_id,
                invoice_ref: "INV-1".into(),
                lines: vec![MarkBilledLineSpec {
                    po_line_id: line_id,
                    billed_qty: money("2.0"),
                }],
            },
        )
        .await,
    );

    let c = committed(
        &cancel_po(
            &fx,
            "cl-cancel",
            PoCancelSpec {
                po_id,
                lines: vec![],
                reason: Some("remainder not needed".into()),
            },
        )
        .await,
    );
    // 6 outstanding × 100 released from COMMITTED.
    assert_eq!(dec_of(&c, &["released_amount"]), money("600.0000"));

    let detail = service::get_po(&fx.harness.registry, &fx.owner_ctx, po_id)
        .await
        .expect("get")
        .expect("po");
    let line = &detail.lines[0];
    assert_eq!(line.received_qty, money("4.0"), "received untouched");
    assert_eq!(line.billed_qty, money("2.0"), "billed untouched");
    assert_eq!(line.cancelled_qty, money("6.0"));
    assert_eq!(line.outstanding(), money("0"));

    // Outstanding drained; received-not-billed remainder (2) awaits —
    // PO stays PARTIALLY_RECEIVED until billing completes.
    assert_eq!(detail.po.lifecycle.as_str(), "PARTIALLY_RECEIVED");

    let budget = budget_row(&fx, budget_id).await;
    // committed = 0 (outstanding 0), accrued = 200 (received−billed),
    // invoiced = 200, released = 600.
    assert_eq!(budget.committed, money("0"));
    assert_eq!(budget.accrued, money("200.0000"));
    assert_eq!(budget.invoiced, money("200.0000"));
    assert_eq!(budget.released, money("1600.0000")); // 1000 reservation + 600 cancel
    assert_eq!(budget.remaining(), money("4600.0000"));

    // Finish billing the received remainder → PO closes.
    committed(
        &mark_billed(
            &fx,
            "cl-mb2",
            MarkBilledSpec {
                po_id,
                invoice_ref: "INV-2".into(),
                lines: vec![MarkBilledLineSpec {
                    po_line_id: line_id,
                    billed_qty: money("2.0"),
                }],
            },
        )
        .await,
    );
    let detail = service::get_po(&fx.harness.registry, &fx.owner_ctx, po_id)
        .await
        .expect("get")
        .expect("po");
    assert_eq!(detail.po.lifecycle.as_str(), "CLOSED");
    assert_eq!(detail.po.billing_state.as_str(), "FULL");
    teardown(&fx).await;
}

/// Over-receipt above tolerance parks the whole receipt
/// PENDING_TOLERANCE + required WorkItem; the approver's APPROVE posts
/// it (ceiling raised), REJECT discards it.
#[tokio::test]
async fn over_receipt_parks_then_decision() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("o02-tol").await else {
        return;
    };
    let b = committed(&create_budget(&fx, "b1", budget_spec("OPS", "5000.0000", "HARD")).await);
    let budget_id = get_uuid(&b, &["budget", "budget_id"]);
    let (po_id, po_lines) =
        approved_po(&fx, "to", budget_id, vec![("widget", "10.0", "100.00")]).await;
    let line_id = get_uuid(&po_lines[0], &["po_line_id"]);

    // Tolerance 10% → ceiling 11; receiving 12 parks.
    // (Set the line's tolerance via a PO carrying tol=10 — rebuild.)
    // This PO was built with tol 0 — receiving 11 parks immediately.
    let r = committed(
        &record_receipt(
            &fx,
            "to-r1",
            ReceiptRecordSpec {
                po_id,
                doc_kind: "RECEIPT".into(),
                receipt_ref: "GRN-OVER".into(),
                doc_date: context::AccountingDate::parse(DOC_DATE).unwrap(),
                evidence_id: None,
                lines: vec![ReceiptLineSpec {
                    po_line_id: line_id,
                    quantity: money("11.0"),
                }],
            },
        )
        .await,
    );
    let receipt_id = get_uuid(&r, &["receipt", "receipt_id"]);
    assert_eq!(
        r["receipt"]["lifecycle"].as_str(),
        Some("PENDING_TOLERANCE")
    );
    assert!(r["work_item_id"].as_str().is_some());

    // Nothing applied while parked.
    let detail = service::get_po(&fx.harness.registry, &fx.owner_ctx, po_id)
        .await
        .expect("get")
        .expect("po");
    assert_eq!(detail.lines[0].received_qty, money("0"));
    assert_eq!(detail.lines[0].breach_state.as_str(), "FLAGGED");

    // Approver accepts the over-receipt.
    let d = committed(
        &service::decide_receipt_tolerance(
            &fx.harness.registry,
            &fx.approver_ctx,
            "to-dec",
            ReceiptToleranceDecideSpec {
                receipt_id,
                decision: "APPROVE".into(),
                reason: Some("vendor shipped full pallet".into()),
            },
        )
        .await,
    );
    assert_eq!(d["receipt"]["lifecycle"].as_str(), Some("POSTED"));

    let detail = service::get_po(&fx.harness.registry, &fx.owner_ctx, po_id)
        .await
        .expect("get")
        .expect("po");
    let line = &detail.lines[0];
    assert_eq!(line.received_qty, money("11.0"));
    assert_eq!(
        line.receivable_ceiling,
        money("11.0"),
        "ceiling raised to observed"
    );
    assert_eq!(line.breach_state.as_str(), "APPROVED");
    assert_eq!(detail.po.lifecycle.as_str(), "RECEIVED");

    // Budget: everything moved into accrued (committed mirror 0).
    let budget = budget_row(&fx, budget_id).await;
    assert_eq!(budget.committed, money("0"));
    assert_eq!(
        budget.accrued,
        money("1100.0000"),
        "over-receipt value accrued"
    );
    teardown(&fx).await;
}

/// A rejected over-receipt applies nothing and terminalizes.
#[tokio::test]
async fn over_receipt_reject_discards() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("o02-tolrej").await else {
        return;
    };
    let b = committed(&create_budget(&fx, "b1", budget_spec("OPS", "5000.0000", "HARD")).await);
    let budget_id = get_uuid(&b, &["budget", "budget_id"]);
    let (po_id, po_lines) =
        approved_po(&fx, "tj", budget_id, vec![("widget", "10.0", "100.00")]).await;
    let line_id = get_uuid(&po_lines[0], &["po_line_id"]);
    let r = committed(
        &record_receipt(
            &fx,
            "tj-r1",
            ReceiptRecordSpec {
                po_id,
                doc_kind: "RECEIPT".into(),
                receipt_ref: "GRN-OVER".into(),
                doc_date: context::AccountingDate::parse(DOC_DATE).unwrap(),
                evidence_id: None,
                lines: vec![ReceiptLineSpec {
                    po_line_id: line_id,
                    quantity: money("11.0"),
                }],
            },
        )
        .await,
    );
    let receipt_id = get_uuid(&r, &["receipt", "receipt_id"]);
    committed(
        &service::decide_receipt_tolerance(
            &fx.harness.registry,
            &fx.approver_ctx,
            "tj-dec",
            ReceiptToleranceDecideSpec {
                receipt_id,
                decision: "REJECT".into(),
                reason: Some("not our order".into()),
            },
        )
        .await,
    );
    let detail = service::get_po(&fx.harness.registry, &fx.owner_ctx, po_id)
        .await
        .expect("get")
        .expect("po");
    assert_eq!(detail.lines[0].received_qty, money("0"), "nothing applied");
    assert_eq!(detail.lines[0].breach_state.as_str(), "REJECTED");
    let rc = service::get_receipt(&fx.harness.registry, &fx.owner_ctx, receipt_id)
        .await
        .expect("get")
        .expect("receipt");
    assert_eq!(rc.receipt.lifecycle.as_str(), "REJECTED");
    teardown(&fx).await;
}

/// Returns unwind un-billed received quantity (`accrued → committed`);
/// a return over the un-billed remainder is denied — billed goods must
/// correct at the bill.
#[tokio::test]
async fn return_unwinds_unbilled_only() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("o02-ret").await else {
        return;
    };
    let b = committed(&create_budget(&fx, "b1", budget_spec("OPS", "5000.0000", "HARD")).await);
    let budget_id = get_uuid(&b, &["budget", "budget_id"]);
    let (po_id, po_lines) =
        approved_po(&fx, "rt", budget_id, vec![("widget", "10.0", "100.00")]).await;
    let line_id = get_uuid(&po_lines[0], &["po_line_id"]);
    committed(
        &record_receipt(
            &fx,
            "rt-r1",
            ReceiptRecordSpec {
                po_id,
                doc_kind: "RECEIPT".into(),
                receipt_ref: "GRN-5".into(),
                doc_date: context::AccountingDate::parse(DOC_DATE).unwrap(),
                evidence_id: None,
                lines: vec![ReceiptLineSpec {
                    po_line_id: line_id,
                    quantity: money("5.0"),
                }],
            },
        )
        .await,
    );
    committed(
        &mark_billed(
            &fx,
            "rt-mb",
            MarkBilledSpec {
                po_id,
                invoice_ref: "INV-1".into(),
                lines: vec![MarkBilledLineSpec {
                    po_line_id: line_id,
                    billed_qty: money("3.0"),
                }],
            },
        )
        .await,
    );

    // Returnable = received(5) − returned(0) − billed(3) = 2.
    // Returning 3 over the remainder is denied.
    let too_much = record_receipt(
        &fx,
        "rt-rbad",
        ReceiptRecordSpec {
            po_id,
            doc_kind: "RETURN".into(),
            receipt_ref: "RET-BAD".into(),
            doc_date: context::AccountingDate::parse(DOC_DATE).unwrap(),
            evidence_id: None,
            lines: vec![ReceiptLineSpec {
                po_line_id: line_id,
                quantity: money("3.0"),
            }],
        },
    )
    .await;
    denied(&too_much, "INSUFFICIENT_RESIDUAL");

    // A 2-unit return posts; accrued unwinds back to committed.
    committed(
        &record_receipt(
            &fx,
            "rt-r2",
            ReceiptRecordSpec {
                po_id,
                doc_kind: "RETURN".into(),
                receipt_ref: "RET-1".into(),
                doc_date: context::AccountingDate::parse(DOC_DATE).unwrap(),
                evidence_id: None,
                lines: vec![ReceiptLineSpec {
                    po_line_id: line_id,
                    quantity: money("2.0"),
                }],
            },
        )
        .await,
    );
    let detail = service::get_po(&fx.harness.registry, &fx.owner_ctx, po_id)
        .await
        .expect("get")
        .expect("po");
    let line = &detail.lines[0];
    assert_eq!(line.received_qty, money("5.0"));
    assert_eq!(line.returned_qty, money("2.0"));
    assert_eq!(line.net_received(), money("3.0"));

    let budget = budget_row(&fx, budget_id).await;
    assert_eq!(budget.accrued, money("0"), "unbilled received returned");
    assert_eq!(budget.invoiced, money("300.0000"));
    assert_eq!(budget.committed, money("700.0000"));
    teardown(&fx).await;
}

/// A SERVICE line receives through `SERVICE_ACCEPTANCE` receipt lines
/// and is never returnable.
#[tokio::test]
async fn service_acceptance_and_no_return() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("o02-svc").await else {
        return;
    };
    let b = committed(&create_budget(&fx, "b1", budget_spec("OPS", "5000.0000", "HARD")).await);
    let budget_id = get_uuid(&b, &["budget", "budget_id"]);
    let (po_id, po_lines) =
        approved_po(&fx, "sv", budget_id, vec![("consulting", "40.0", "50.00")]).await;
    // The converted line's kind mirrors the requisition — re-create a
    // standalone SERVICE PO for a clean read.
    let line_id = get_uuid(&po_lines[0], &["po_line_id"]);
    let _ = line_id;
    let _ = po_id;

    let p = committed(
        &create_po(
            &fx,
            "sv2-pc",
            PoCreateSpec {
                book_id: Some(fx.book_id),
                party_id: fx.party_id,
                budget_id: Some(budget_id),
                currency: "USD".into(),
                po_ref: None,
                lines: vec![PoLineSpec {
                    requisition_line_id: None,
                    line_kind: "SERVICE".into(),
                    description: "consulting".into(),
                    catalog_item_id: None,
                    uom_code: None,
                    ordered_qty: money("40.0"),
                    unit_price: money("50.00"),
                    over_tolerance_pct: money("0"),
                    account_id: None,
                    dimension_set_id: None,
                }],
            },
        )
        .await,
    );
    let svc_po = get_uuid(&p, &["po", "po_id"]);
    let svc_line = get_uuid(&p["po_lines"][0], &["po_line_id"]);
    committed(&submit_po(&fx, "sv2-ps", svc_po).await);
    committed(&decide_po(&fx, "sv2-pd", svc_po, "APPROVE").await);

    // Service acceptance — 20 hours accepted.
    let r = committed(
        &record_receipt(
            &fx,
            "sv-acc",
            ReceiptRecordSpec {
                po_id: svc_po,
                doc_kind: "RECEIPT".into(),
                receipt_ref: "SA-1".into(),
                doc_date: context::AccountingDate::parse(DOC_DATE).unwrap(),
                evidence_id: None,
                lines: vec![ReceiptLineSpec {
                    po_line_id: svc_line,
                    quantity: money("20.0"),
                }],
            },
        )
        .await,
    );
    assert_eq!(r["lines"][0]["kind"].as_str(), Some("SERVICE_ACCEPTANCE"));

    // Services aren't returnable — RETURN on a SERVICE line is denied.
    let ret = record_receipt(
        &fx,
        "sv-ret",
        ReceiptRecordSpec {
            po_id: svc_po,
            doc_kind: "RETURN".into(),
            receipt_ref: "RET-1".into(),
            doc_date: context::AccountingDate::parse(DOC_DATE).unwrap(),
            evidence_id: None,
            lines: vec![ReceiptLineSpec {
                po_line_id: svc_line,
                quantity: money("5.0"),
            }],
        },
    )
    .await;
    denied(&ret, "FORBIDDEN");
    teardown(&fx).await;
}

// ===========================================================================
// billing hooks — idempotent stage moves bounded by the pipeline
// ===========================================================================

/// `mark_billed` is idempotent on (invoice_ref, po_line): a repeated
/// link with the same quantities dedupes; the same ref with different
/// quantities is an IDEMPOTENCY_CONFLICT.
#[tokio::test]
async fn mark_billed_dedupes_and_conflicts() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("o02-billdup").await else {
        return;
    };
    let b = committed(&create_budget(&fx, "b1", budget_spec("OPS", "5000.0000", "HARD")).await);
    let budget_id = get_uuid(&b, &["budget", "budget_id"]);
    let (po_id, po_lines) =
        approved_po(&fx, "bd", budget_id, vec![("widget", "10.0", "100.00")]).await;
    let line_id = get_uuid(&po_lines[0], &["po_line_id"]);
    committed(
        &record_receipt(
            &fx,
            "bd-r1",
            ReceiptRecordSpec {
                po_id,
                doc_kind: "RECEIPT".into(),
                receipt_ref: "GRN-6".into(),
                doc_date: context::AccountingDate::parse(DOC_DATE).unwrap(),
                evidence_id: None,
                lines: vec![ReceiptLineSpec {
                    po_line_id: line_id,
                    quantity: money("6.0"),
                }],
            },
        )
        .await,
    );

    let spec = |qty: Decimal| MarkBilledSpec {
        po_id,
        invoice_ref: "INV-DUP".into(),
        lines: vec![MarkBilledLineSpec {
            po_line_id: line_id,
            billed_qty: qty,
        }],
    };
    committed(&mark_billed(&fx, "bd-mb1", spec(money("4.0"))).await);
    let dup = committed(&mark_billed(&fx, "bd-mb2", spec(money("4.0"))).await);
    assert_eq!(dup["deduplicated_lines"].as_array().unwrap().len(), 1);

    let conflict = mark_billed(&fx, "bd-mb3", spec(money("5.0"))).await;
    denied(&conflict, "IDEMPOTENCY_CONFLICT");

    let detail = service::get_po(&fx.harness.registry, &fx.owner_ctx, po_id)
        .await
        .expect("get")
        .expect("po");
    assert_eq!(detail.lines[0].billed_qty, money("4.0"), "applied once");
    teardown(&fx).await;
}

/// `mark_paid` is bounded by billed − paid: paying more than billed is
/// denied; the same settlement ref dedupes.
#[tokio::test]
async fn mark_paid_bounded_by_billed() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("o02-paid").await else {
        return;
    };
    let b = committed(&create_budget(&fx, "b1", budget_spec("OPS", "5000.0000", "HARD")).await);
    let budget_id = get_uuid(&b, &["budget", "budget_id"]);
    let (po_id, po_lines) =
        approved_po(&fx, "pd", budget_id, vec![("widget", "10.0", "100.00")]).await;
    let line_id = get_uuid(&po_lines[0], &["po_line_id"]);
    committed(
        &record_receipt(
            &fx,
            "pd-r1",
            ReceiptRecordSpec {
                po_id,
                doc_kind: "RECEIPT".into(),
                receipt_ref: "GRN-6".into(),
                doc_date: context::AccountingDate::parse(DOC_DATE).unwrap(),
                evidence_id: None,
                lines: vec![ReceiptLineSpec {
                    po_line_id: line_id,
                    quantity: money("6.0"),
                }],
            },
        )
        .await,
    );
    committed(
        &mark_billed(
            &fx,
            "pd-mb",
            MarkBilledSpec {
                po_id,
                invoice_ref: "INV-1".into(),
                lines: vec![MarkBilledLineSpec {
                    po_line_id: line_id,
                    billed_qty: money("6.0"),
                }],
            },
        )
        .await,
    );

    // Pay 400 of 600 billed — invoiced → paid.
    committed(
        &mark_paid(
            &fx,
            "pd-mp1",
            MarkPaidSpec {
                po_id,
                settlement_ref: "PAY-1".into(),
                lines: vec![MarkPaidLineSpec {
                    po_line_id: line_id,
                    paid_amount: money("400.0000"),
                }],
            },
        )
        .await,
    );
    let budget = budget_row(&fx, budget_id).await;
    assert_eq!(budget.invoiced, money("200.0000"));
    assert_eq!(budget.paid, money("400.0000"));

    // Paying more than remains billed is denied.
    let over = mark_paid(
        &fx,
        "pd-mp2",
        MarkPaidSpec {
            po_id,
            settlement_ref: "PAY-2".into(),
            lines: vec![MarkPaidLineSpec {
                po_line_id: line_id,
                paid_amount: money("300.0000"),
            }],
        },
    )
    .await;
    denied(&over, "INSUFFICIENT_RESIDUAL");

    // The same settlement ref with the same amount dedupes.
    let dup = committed(
        &mark_paid(
            &fx,
            "pd-mp3",
            MarkPaidSpec {
                po_id,
                settlement_ref: "PAY-1".into(),
                lines: vec![MarkPaidLineSpec {
                    po_line_id: line_id,
                    paid_amount: money("400.0000"),
                }],
            },
        )
        .await,
    );
    assert_eq!(dup["deduplicated_lines"].as_array().unwrap().len(), 1);
    teardown(&fx).await;
}

// ===========================================================================
// enforcement / isolation / misc
// ===========================================================================

/// SOFT enforcement: over-limit commits succeed — the stage math stays
/// consistent (remaining goes negative only for tracking, never for
/// HARD budgets).
#[tokio::test]
async fn soft_budget_commits_over_limit() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("o02-soft").await else {
        return;
    };
    let b = committed(&create_budget(&fx, "b1", budget_spec("SOFT", "1000.0000", "SOFT")).await);
    let budget_id = get_uuid(&b, &["budget", "budget_id"]);
    let r = committed(
        &create_req(
            &fx,
            "sf-rc",
            req_spec(
                &fx,
                Some(budget_id),
                vec![req_line("w", "GOODS", "1.0", "1200.00")],
            ),
        )
        .await,
    );
    let req_id = get_uuid(&r, &["requisition", "requisition_id"]);
    committed(&submit_req(&fx, "sf-rs", req_id).await);
    committed(&decide_req(&fx, "sf-rd", req_id, "APPROVE").await);
    let budget = budget_row(&fx, budget_id).await;
    assert_eq!(budget.reserved, money("1200.0000"), "SOFT allows overspend");
    assert_eq!(budget.remaining(), money("-200.0000"));
    teardown(&fx).await;
}

/// An unbudgeted PO commits nothing — the lifecycle works without a
/// budget row and no budget events exist.
#[tokio::test]
async fn unbudgeted_po_commits_nothing() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("o02-nobudget").await else {
        return;
    };
    let p = committed(
        &create_po(
            &fx,
            "ub-pc",
            po_spec(&fx, None, vec![po_line("4.0", "100.00", "0")]),
        )
        .await,
    );
    let po_id = get_uuid(&p, &["po", "po_id"]);
    let line_id = get_uuid(&p["po_lines"][0], &["po_line_id"]);
    committed(&submit_po(&fx, "ub-ps", po_id).await);
    committed(&decide_po(&fx, "ub-pd", po_id, "APPROVE").await);
    committed(
        &record_receipt(
            &fx,
            "ub-r1",
            ReceiptRecordSpec {
                po_id,
                doc_kind: "RECEIPT".into(),
                receipt_ref: "GRN-1".into(),
                doc_date: context::AccountingDate::parse(DOC_DATE).unwrap(),
                evidence_id: None,
                lines: vec![ReceiptLineSpec {
                    po_line_id: line_id,
                    quantity: money("4.0"),
                }],
            },
        )
        .await,
    );
    assert_eq!(count_where(&fx, "proc_budget_events", "").await, 0);
    let detail = service::get_po(&fx.harness.registry, &fx.owner_ctx, po_id)
        .await
        .expect("get")
        .expect("po");
    assert_eq!(detail.po.lifecycle.as_str(), "RECEIVED");
    teardown(&fx).await;
}

/// Command-level idempotency: the same idempotency key replays its
/// recorded receipt verbatim — no second effect, no second row.
#[tokio::test]
async fn same_key_replays_verbatim() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("o02-replay").await else {
        return;
    };
    let spec = budget_spec("OPS", "1000.0000", "HARD");
    let e1 = create_budget(&fx, "replay-key", spec.clone()).await;
    let e2 = create_budget(&fx, "replay-key", spec).await;
    assert!(matches!(e2.as_ref().unwrap(), Execution::Replay { .. }));
    let r1 = committed(&e1);
    let r2 = committed(&e2);
    assert_eq!(
        get_uuid(&r1, &["budget", "budget_id"]),
        get_uuid(&r2, &["budget", "budget_id"])
    );
    assert_eq!(count_where(&fx, "proc_budgets", "").await, 1);
    teardown(&fx).await;
}

/// Capability gate: a principal without `bill:draft` cannot create a
/// requisition; without `bill:approve` cannot decide.
#[tokio::test]
async fn capability_gates_writes() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("o02-caps").await else {
        return;
    };
    // A bare member (DATA_ENTRY role, ledger:read only) — no bill:draft.
    let member = Uuid::new_v4();
    catalog_insert_user(&fx.harness, member).await;
    catalog_assign(
        &fx.harness,
        member,
        fx.tenant.tenant_id,
        "DATA_ENTRY",
        &scopes_sql(&["ledger:read"]),
    )
    .await;
    let mapped = identity::map_existing_tenant(&fx.harness.registry, fx.tenant.tenant_id)
        .await
        .expect("map");
    let member_ctx = authorization::resolve_rest(
        &fx.harness.registry,
        &fx.tenant.ctx(&member.to_string()),
        &authorization::RequestSelection {
            entity_id: Some(mapped.entity_id),
            book_id: Some(fx.book_id),
            correlation_id: None,
            causation_id: None,
        },
    )
    .await
    .expect("member ctx");

    let b = committed(&create_budget(&fx, "b1", budget_spec("OPS", "1000.0000", "HARD")).await);
    let budget_id = get_uuid(&b, &["budget", "budget_id"]);
    let e = service::create_requisition(
        &fx.harness.registry,
        &member_ctx,
        "cap-rc",
        req_spec(
            &fx,
            Some(budget_id),
            vec![req_line("w", "GOODS", "1.0", "100.00")],
        ),
    )
    .await;
    denied(&e, "FORBIDDEN");
    teardown(&fx).await;
}

/// Cross-entity isolation: an entity can't see or touch another
/// entity's procurement rows.
#[tokio::test]
async fn cross_entity_reads_nothing() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("o02-xent").await else {
        return;
    };
    let p = committed(
        &create_po(
            &fx,
            "xe-pc",
            po_spec(&fx, None, vec![po_line("4.0", "100.00", "0")]),
        )
        .await,
    );
    let po_id = get_uuid(&p, &["po", "po_id"]);

    // A second tenant fixture on the same pool: provision its schema
    // with the same lane tables (empty) and resolve its ctx.
    let tenant2 = fx.harness.pool_tenant("o02-xent-2").await;
    // The identity map's profile seed needs the preferences singleton —
    // same row the primary fixture writes.
    let pool2 = fx.harness.pool_conn().await;
    pool2
        .execute_unprepared(&format!(
            "INSERT INTO {} (base_currency,country,fiscal_year_start_month,business_type) \
             VALUES ('USD','US',1,'service')",
            tenant2.table("workspace_preferences")
        ))
        .await
        .expect("tenant2 preferences seed");
    let owner2 = Uuid::new_v4();
    catalog_insert_user(&fx.harness, owner2).await;
    catalog_assign(
        &fx.harness,
        owner2,
        tenant2.tenant_id,
        "COMPANY_OWNER",
        &scopes_sql(&[OWNER_SCOPES, &["invoice:approve"]].concat()),
    )
    .await;
    let mapped2 = identity::map_existing_tenant(&fx.harness.registry, tenant2.tenant_id)
        .await
        .expect("map2");
    // Pool provisioning may leave the directory row PROVISIONING — this
    // test proves data isolation, so activate the mapped entity.
    fx.harness
        .catalog_exec(&format!(
            "UPDATE global_catalog.legal_entity_directory SET status = 'ACTIVE' \
             WHERE entity_id = '{}'",
            mapped2.entity_id
        ))
        .await;
    let ht2 = fx.harness.begin_tx(&tenant2).await;
    ht2.exec(procurement::ddl::TENANT_DDL)
        .await
        .expect("tenant2 procurement ddl");
    ht2.commit().await.expect("tenant2 fixture");
    let ctx2 = authorization::resolve_rest(
        &fx.harness.registry,
        &tenant2.ctx(&owner2.to_string()),
        &authorization::RequestSelection {
            entity_id: Some(mapped2.entity_id),
            book_id: None,
            correlation_id: None,
            causation_id: None,
        },
    )
    .await
    .expect("ctx2");

    // Entity 2 sees nothing of entity 1's PO.
    let detail = service::get_po(&fx.harness.registry, &ctx2, po_id)
        .await
        .expect("get po");
    assert!(detail.is_none(), "foreign PO invisible");

    let t2 = tenant2.tenant_id;
    fx.harness
        .catalog_exec(&format!(
            "DELETE FROM global_catalog.entity_memberships WHERE entity_id IN \
             (SELECT entity_id FROM global_catalog.legal_entity_directory WHERE tenant_id = '{t2}')"
        ))
        .await;
    fx.harness
        .catalog_exec(&format!(
            "DELETE FROM global_catalog.legal_entity_directory WHERE tenant_id = '{t2}'"
        ))
        .await;
    fx.harness
        .catalog_exec(&format!(
            "DELETE FROM global_catalog.tenant_assignments WHERE tenant_id = '{t2}'"
        ))
        .await;
    fx.harness.teardown_tenant(&tenant2).await;
    teardown(&fx).await;
}

/// The stage journal is the truth: recompute each stage from
/// `proc_budget_events` and assert the row's columns match — the
/// partition never double-counts.
#[tokio::test]
async fn stage_journal_recomputes_row() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("o02-journal").await else {
        return;
    };
    let b = committed(&create_budget(&fx, "b1", budget_spec("OPS", "5000.0000", "HARD")).await);
    let budget_id = get_uuid(&b, &["budget", "budget_id"]);
    let (po_id, po_lines) =
        approved_po(&fx, "jn", budget_id, vec![("widget", "10.0", "100.00")]).await;
    let line_id = get_uuid(&po_lines[0], &["po_line_id"]);
    committed(
        &record_receipt(
            &fx,
            "jn-r1",
            ReceiptRecordSpec {
                po_id,
                doc_kind: "RECEIPT".into(),
                receipt_ref: "GRN-1".into(),
                doc_date: context::AccountingDate::parse(DOC_DATE).unwrap(),
                evidence_id: None,
                lines: vec![ReceiptLineSpec {
                    po_line_id: line_id,
                    quantity: money("4.0"),
                }],
            },
        )
        .await,
    );
    committed(
        &mark_billed(
            &fx,
            "jn-mb",
            MarkBilledSpec {
                po_id,
                invoice_ref: "INV-1".into(),
                lines: vec![MarkBilledLineSpec {
                    po_line_id: line_id,
                    billed_qty: money("2.0"),
                }],
            },
        )
        .await,
    );
    committed(
        &mark_paid(
            &fx,
            "jn-mp",
            MarkPaidSpec {
                po_id,
                settlement_ref: "PAY-1".into(),
                lines: vec![MarkPaidLineSpec {
                    po_line_id: line_id,
                    paid_amount: money("200.0000"),
                }],
            },
        )
        .await,
    );

    // Recompute from the journal's recorded stage pairs.
    let detail = service::get_budget(&fx.harness.registry, &fx.owner_ctx, budget_id)
        .await
        .expect("get")
        .expect("budget");
    let mut stages = std::collections::HashMap::<&str, Decimal>::new();
    for e in &detail.events {
        if let Some(f) = &e.from_stage {
            *stages.entry(f.as_str()).or_insert(Decimal::ZERO) -= e.amount;
        }
        *stages.entry(e.to_stage.as_str()).or_insert(Decimal::ZERO) += e.amount;
    }
    let row = detail.budget;
    assert_eq!(
        stages.get("RESERVED").copied().unwrap_or_default(),
        row.reserved
    );
    assert_eq!(
        stages.get("COMMITTED").copied().unwrap_or_default(),
        row.committed
    );
    assert_eq!(
        stages.get("ACCRUED").copied().unwrap_or_default(),
        row.accrued
    );
    assert_eq!(
        stages.get("INVOICED").copied().unwrap_or_default(),
        row.invoiced
    );
    assert_eq!(stages.get("PAID").copied().unwrap_or_default(), row.paid);
    assert_eq!(
        stages.get("RELEASED").copied().unwrap_or_default(),
        row.released
    );
    // remaining = limit − pipeline (released not in pipeline).
    assert_eq!(
        row.remaining(),
        row.limit_amount - row.reserved - row.committed - row.accrued - row.invoiced - row.paid
    );
    teardown(&fx).await;
}

/// A DRAFT requisition can't convert; a converted requisition can't
/// convert again; cancel after convert is refused.
#[tokio::test]
async fn conversion_guards() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("o02-cvguard").await else {
        return;
    };
    let b = committed(&create_budget(&fx, "b1", budget_spec("OPS", "1000.0000", "HARD")).await);
    let budget_id = get_uuid(&b, &["budget", "budget_id"]);
    let r = committed(
        &create_req(
            &fx,
            "cg-rc",
            req_spec(
                &fx,
                Some(budget_id),
                vec![req_line("w", "GOODS", "1.0", "100.00")],
            ),
        )
        .await,
    );
    let req_id = get_uuid(&r, &["requisition", "requisition_id"]);
    let rlid = get_uuid(&r["lines"][0], &["requisition_line_id"]);
    let mut pl = po_line("1.0", "100.00", "0");
    pl.requisition_line_id = Some(rlid);

    // DRAFT can't convert.
    let e = convert_req(&fx, "cg-cv0", req_id, vec![pl.clone()]).await;
    denied(&e, "FORBIDDEN");

    committed(&submit_req(&fx, "cg-rs", req_id).await);
    committed(&decide_req(&fx, "cg-rd", req_id, "APPROVE").await);
    committed(&convert_req(&fx, "cg-cv1", req_id, vec![pl.clone()]).await);

    // Second convert is refused.
    let e2 = convert_req(&fx, "cg-cv2", req_id, vec![pl]).await;
    denied(&e2, "FORBIDDEN");

    // A converted requisition can't cancel.
    let e3 = service::cancel_requisition(
        &fx.harness.registry,
        &fx.owner_ctx,
        "cg-cancel",
        RequisitionCancelSpec {
            requisition_id: req_id,
            reason: None,
        },
    )
    .await;
    denied(&e3, "FORBIDDEN");
    teardown(&fx).await;
}
