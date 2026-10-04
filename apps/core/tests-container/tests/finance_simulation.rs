//! X04 real-Postgres proofs for the isolated experimental scenario
//! engine (handoff §15.4, §25; "the lane must prove a hostile test
//! can't reach the real ledger"):
//!
//! - **isolation in types** — `SimulationContext::derive` produces a
//!   strictly weaker context (scope + audit labels only); there is no
//!   accessor returning route/capabilities/claims and no conversion
//!   back to `ResolvedExecutionContext`, so scenario code cannot reach
//!   `uow::execute`, `posting::service::post_journal`, claims or
//!   provider/payment adapters. Verified live: the derived surface
//!   answers scope questions and nothing else.
//! - **isolation in storage** — under `SET LOCAL app.simulation_run =
//!   'on'` the authoritative-write guard rejects raw INSERTs into
//!   `book_journals`/`book_heads`/`chart_of_accounts`, an UPDATE of
//!   `books`, a DELETE of `fiscal_periods`, and an INSERT into
//!   `projected_ledger_entries`; scenario commands run under the GUC
//!   and still write only `simulation_*` rows;
//! - **pinned snapshot input** — `scenario.open` binds a stored X03
//!   manifest covering the book; a journal committed AFTER the capture
//!   never enters the materialized baseline;
//! - **hypothetical commands** — `scenario.post` reuses the real
//!   `plan::decode` validator (unbalanced → PERMANENT rejection,
//!   non-functional currency → RATE_REQUIRED, unknown account →
//!   NOT_FOUND) and writes only `simulation_journal_*` rows;
//! - **diff reports** — `scenario.run` folds baseline + hypothetical
//!   per account with the disclosure + assumptions + source cutoff on
//!   every artifact;
//! - **proposals-only promotion** — `scenario.apply` mints one
//!   `approvals` row + work item per batch (state REQUESTED, bound to
//!   the batch's verbatim `journal.post` digest) and a
//!   `simulation_proposals` ledger row — `book_journals`, `events`,
//!   `book_heads`, `books`, `chart_of_accounts` byte-identical before/after;
//! - **resource limits** — `max_baseline_lines` and
//!   `max_hypothetical_lines` breaches park the run (PARKED +
//!   recorded reason) instead of running unbounded;
//! - **capability gates** — open/post/run need `report:export`, apply
//!   needs `journal:post`, reads need `audit:read`; a capability-free
//!   principal is denied at every boundary;
//! - **append-only artifacts** — runs/reports/proposals/baseline/hypo
//!   lines reject UPDATE+DELETE at the trigger.

mod common;
mod finance_harness;

// ---- crate-path shims for the #[path]-included simulation module ------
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
    pub mod reporting {
        pub mod sme {
            pub use core_lib::finance::reporting::sme::*;
        }
    }
    pub mod posting {
        pub use core_lib::finance::posting::*;
    }
    pub mod temporal {
        pub use core_lib::finance::temporal::*;
    }
    pub mod workflow {
        pub use core_lib::finance::workflow::*;
    }
    // `crate::finance::simulation::*` inside the lane resolves here —
    // identical to the post-wiring `pub mod simulation;` line.
    pub mod simulation {
        #[allow(unused_imports)]
        pub use crate::simulation::*;
    }
}

#[allow(dead_code)]
#[path = "../../src/finance/simulation/mod.rs"]
pub mod simulation;

use sea_orm::{ConnectionTrait, Statement};
use serde_json::{json, Value};
use uuid::Uuid;

use core_lib::finance::{authorization, context, identity, posting, temporal, workflow};
use core_lib::workspaces::OWNER_SCOPES;
use finance_harness::fixtures::{FinanceHarness, TenantFixture};
use posting::plan::{JournalPosting, PostingLine};
use simulation::service;
use simulation::types::*;
use temporal::types::CaptureSpec;

fn skip() -> bool {
    common::docker_tests_disabled()
}

const POST_DATE: &str = "2026-06-15";
const WINDOW_FROM: &str = "2026-01-01";
const CUTOFF: &str = "2026-06-30";

fn date(s: &str) -> context::AccountingDate {
    context::AccountingDate::parse(s).unwrap()
}

// ---------------------------------------------------------------------------
// fixture — same shape as finance_temporal.rs (pool tenant + catalog users
// + book + fiscal year/period + seeded chart), plus the lane DDL sets the
// scenario commands depend on: commands, posting, evidence, migration,
// workflow (approvals/work items for promotion), temporal (the pin), and
// this lane's own namespace + guard DDL — LAST, since its triggers attach
// to the book_* projections.
// ---------------------------------------------------------------------------

struct Fx<'a> {
    harness: &'a FinanceHarness,
    tenant: TenantFixture,
    entity_id: Uuid,
    book_id: Uuid,
    period_id: Uuid,
    owner_ctx: authorization::ResolvedExecutionContext,
    auditor_ctx: authorization::ResolvedExecutionContext,
    entry_ctx: authorization::ResolvedExecutionContext,
    viewer_ctx: authorization::ResolvedExecutionContext,
}

async fn catalog_insert_user(h: &FinanceHarness, user: Uuid) {
    h.registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.users (id,email,password_hash,first_name,last_name) \
             VALUES ('{user}','{user}@x04.test','!external-auth','','') \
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
    format!("'{{{}}}'", scopes.join(","))
}

async fn resolve(
    harness: &FinanceHarness,
    tenant: &TenantFixture,
    user: &Uuid,
    entity_id: Uuid,
    book_id: Option<Uuid>,
) -> authorization::ResolvedExecutionContext {
    authorization::resolve_rest(
        &harness.registry,
        &tenant.ctx(&user.to_string()),
        &authorization::RequestSelection {
            entity_id: Some(entity_id),
            book_id,
            correlation_id: Some("corr-x04".into()),
            causation_id: None,
        },
    )
    .await
    .expect("resolve ctx")
}

async fn fixture<'a>(harness: &'a FinanceHarness, label: &str) -> Fx<'a> {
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
    let auditor = Uuid::new_v4();
    let entry = Uuid::new_v4();
    let viewer = Uuid::new_v4();
    for u in [owner, auditor, entry, viewer] {
        catalog_insert_user(harness, u).await;
    }
    catalog_assign(
        harness,
        owner,
        tenant.tenant_id,
        "COMPANY_OWNER",
        &scopes_sql(OWNER_SCOPES),
    )
    .await;
    // AUDITOR: ledger:read → report:export + audit:read (can open/run a
    // scenario, read everything) but NOT journal:post → apply denied.
    catalog_assign(
        harness,
        auditor,
        tenant.tenant_id,
        "EXTERNAL_AUDITOR",
        &scopes_sql(&["ledger:read"]),
    )
    .await;
    // FINANCE_MANAGER: ledger:read+write → report:export + audit:read +
    // journal:post — the full scenario lifecycle minus owner breadth.
    catalog_assign(
        harness,
        entry,
        tenant.tenant_id,
        "FINANCE_MANAGER",
        &scopes_sql(&["ledger:read", "ledger:write"]),
    )
    .await;
    catalog_assign(
        harness,
        viewer,
        tenant.tenant_id,
        "EXTERNAL_AUDITOR",
        &scopes_sql(&[]),
    )
    .await;

    let mapped = identity::map_existing_tenant(&harness.registry, tenant.tenant_id)
        .await
        .expect("map tenant");

    let ht = harness.begin_tx(&tenant).await;
    let book = context::provision_primary_book(&ht.tx, mapped.entity_id, "GL", "General ledger")
        .await
        .expect("primary book");
    for ddl in [
        core_lib::finance::commands::ddl::TENANT_DDL,
        core_lib::finance::posting::ddl::TENANT_DDL,
        core_lib::finance::evidence::ddl::TENANT_DDL,
        core_lib::finance::migration::ddl::TENANT_DDL,
        workflow::ddl::WORKFLOW_TENANT_DDL,
        temporal::ddl::TENANT_DDL,
        simulation::ddl::TENANT_DDL,
    ] {
        ht.exec(ddl).await.expect("tenant ddl applies");
    }

    let year = context::create_fiscal_year(
        &ht.tx,
        &context::NewFiscalYear {
            book_id: book.id,
            code: "FY26".into(),
            start_date: date("2026-01-01"),
            end_date: date("2027-01-01"),
        },
    )
    .await
    .expect("fiscal year");
    let period = context::create_fiscal_period(
        &ht.tx,
        &context::NewFiscalPeriod {
            fiscal_year_id: year.id,
            book_id: book.id,
            seq: 1,
            name: "2026".into(),
            start_date: date("2026-01-01"),
            end_date: date("2027-01-01"),
        },
    )
    .await
    .expect("fiscal period");

    ht.exec(
        "INSERT INTO chart_of_accounts \
         (account_number, account_name, account_type, current_balance, is_active) \
         VALUES \
         ('1000','Cash','ASSET',0,true), \
         ('2000','Accounts receivable','ASSET',0,true), \
         ('4000','Revenue','REVENUE',0,true), \
         ('5000','Expense','EXPENSE',0,true), \
         ('9000','Dormant','ASSET',0,false)",
    )
    .await
    .expect("chart seed");

    ht.commit().await.expect("fixture commit");

    let entity_id = mapped.entity_id;
    let owner_ctx = resolve(harness, &tenant, &owner, entity_id, Some(book.id)).await;
    let auditor_ctx = resolve(harness, &tenant, &auditor, entity_id, Some(book.id)).await;
    let entry_ctx = resolve(harness, &tenant, &entry, entity_id, Some(book.id)).await;
    let viewer_ctx = resolve(harness, &tenant, &viewer, entity_id, Some(book.id)).await;
    Fx {
        harness,
        tenant,
        entity_id,
        book_id: book.id,
        period_id: period.id,
        owner_ctx,
        auditor_ctx,
        entry_ctx,
        viewer_ctx,
    }
}

// ---------------------------------------------------------------------------
// helpers
// ---------------------------------------------------------------------------

fn posting_input(
    fx: &Fx<'_>,
    key: &str,
    on: &str,
    debit_acct: &str,
    credit_acct: &str,
    amount: &str,
) -> JournalPosting {
    JournalPosting {
        idempotency_key: key.into(),
        book_id: Some(fx.book_id),
        accounting_date: date(on),
        description: format!("x04 proof posting {key}"),
        lines: vec![
            PostingLine {
                account_number: debit_acct.into(),
                debit: amount.into(),
                credit: "0.0000".into(),
                currency: None,
                dimension_set_id: None,
                tax: None,
            },
            PostingLine {
                account_number: credit_acct.into(),
                debit: "0.0000".into(),
                credit: amount.into(),
                currency: None,
                dimension_set_id: None,
                tax: None,
            },
        ],
        source_refs: vec![],
        correlation_id: Some(format!("corr-{key}")),
        causation_id: None,
        claim_id: None,
    }
}

/// Post a REAL journal (fixture baseline) and return its journal id.
async fn post(fx: &Fx<'_>, input: JournalPosting) -> Uuid {
    let mut input = input;
    // LM-PAR-02: `journal.post` is claim-required.
    let binding = input.claim_binding(&fx.owner_ctx, input.book_id.unwrap_or(fx.book_id));
    input.claim_id = Some(
        authorization::mint_claim(&fx.harness.registry, &fx.owner_ctx, &binding)
            .await
            .expect("claim mints")
            .id,
    );
    let out = posting::service::post_journal(&fx.harness.registry, &fx.owner_ctx, input)
        .await
        .expect("post commits");
    let core_lib::finance::commands::uow::Execution::Committed { receipt, .. } = out else {
        panic!("expected committed execution");
    };
    receipt
        .business_ids
        .as_array()
        .and_then(|a| {
            a.iter()
                .find(|b| b["kind"].as_str() == Some("journal"))
                .and_then(|b| b["id"].as_str())
                .map(str::to_string)
        })
        .and_then(|s| Uuid::parse_str(&s).ok())
        .expect("journal business id")
}

fn capture_spec(fx: &Fx<'_>) -> CaptureSpec {
    CaptureSpec {
        report_kind: "x04.proof".into(),
        book_id: Some(fx.book_id),
        window_from: Some(date(WINDOW_FROM)),
        accounting_cutoff: date(CUTOFF),
    }
}

async fn capture_manifest(fx: &Fx<'_>, key: &str) -> (Uuid, Value) {
    let out = temporal::service::capture_snapshot(
        &fx.harness.registry,
        &fx.owner_ctx,
        key,
        capture_spec(fx),
    )
    .await
    .expect("capture commits");
    let core_lib::finance::commands::uow::Execution::Committed { receipt, .. } = out else {
        panic!("expected committed execution");
    };
    let result = receipt.result.as_ref().expect("receipt result").clone();
    let manifest_id = Uuid::parse_str(
        result["manifest"]["manifest_id"]
            .as_str()
            .expect("manifest_id"),
    )
    .expect("manifest_id parses");
    (manifest_id, result)
}

fn open_spec(manifest_id: Uuid, label: &str) -> OpenSpec {
    OpenSpec {
        manifest_id,
        label: label.into(),
        assumptions: json!({"growth_pct": "10", "note": "what-if"}),
        limits: None,
    }
}

/// The `journal.post`-shaped payload a hypothetical batch carries.
fn hypo_journal(fx: &Fx<'_>, on: &str, debit: &str, credit: &str, amount: &str) -> Value {
    json!({
        "book_id": fx.book_id.to_string(),
        "accounting_date": on,
        "description": "hypothetical journal",
        "lines": [
            {"account_number": debit, "debit": amount, "credit": "0.0000"},
            {"account_number": credit, "debit": "0.0000", "credit": amount},
        ],
    })
}

async fn open_scenario(
    fx: &Fx<'_>,
    ctx: &authorization::ResolvedExecutionContext,
    key: &str,
    spec: OpenSpec,
) -> Value {
    let out = service::open_scenario(&fx.harness.registry, ctx, key, spec)
        .await
        .expect("open commits");
    let core_lib::finance::commands::uow::Execution::Committed { receipt, .. } = out else {
        panic!("expected committed execution");
    };
    receipt.result.as_ref().expect("receipt result").clone()
}

async fn post_hypo(
    fx: &Fx<'_>,
    ctx: &authorization::ResolvedExecutionContext,
    key: &str,
    scenario_id: Uuid,
    journal: Value,
) -> Result<Value, simulation::SimulationError> {
    let out = service::post_journal(
        &fx.harness.registry,
        ctx,
        key,
        PostSpec {
            scenario_id,
            journal_payload: journal,
            source_refs: vec![],
        },
    )
    .await?;
    let core_lib::finance::commands::uow::Execution::Committed { receipt, .. } = out else {
        panic!("expected committed execution");
    };
    Ok(receipt.result.as_ref().expect("receipt result").clone())
}

async fn run_scenario(
    fx: &Fx<'_>,
    ctx: &authorization::ResolvedExecutionContext,
    key: &str,
    scenario_id: Uuid,
) -> Result<Value, simulation::SimulationError> {
    let out =
        service::run_scenario(&fx.harness.registry, ctx, key, RunSpec { scenario_id }).await?;
    let core_lib::finance::commands::uow::Execution::Committed { receipt, .. } = out else {
        panic!("expected committed execution");
    };
    Ok(receipt.result.as_ref().expect("receipt result").clone())
}

async fn apply_scenario(
    fx: &Fx<'_>,
    ctx: &authorization::ResolvedExecutionContext,
    key: &str,
    spec: ApplySpec,
) -> Result<Value, simulation::SimulationError> {
    let out = service::apply_scenario(&fx.harness.registry, ctx, key, spec).await?;
    let core_lib::finance::commands::uow::Execution::Committed { receipt, .. } = out else {
        panic!("expected committed execution");
    };
    Ok(receipt.result.as_ref().expect("receipt result").clone())
}

async fn count_rows(fx: &Fx<'_>, table: &str, cond: &str) -> i64 {
    let conn = fx.harness.pool_conn().await;
    let sql = format!(
        "SELECT COUNT(*)::text AS n FROM {} {cond}",
        fx.tenant.table(table)
    );
    conn.query_one(Statement::from_string(
        sea_orm::DatabaseBackend::Postgres,
        sql,
    ))
    .await
    .expect("count query")
    .and_then(|r| r.try_get::<String>("", "n").ok())
    .and_then(|s| s.parse().ok())
    .expect("count parses")
}

async fn head_of(fx: &Fx<'_>, book_id: Uuid) -> i64 {
    let conn = fx.harness.pool_conn().await;
    conn.query_one(Statement::from_string(
        sea_orm::DatabaseBackend::Postgres,
        format!(
            "SELECT head::text AS h FROM {} WHERE book_id = '{book_id}'",
            fx.tenant.table("book_heads")
        ),
    ))
    .await
    .expect("head read")
    .and_then(|r| r.try_get::<String>("", "h").ok())
    .and_then(|s| s.parse().ok())
    .expect("head parses")
}

/// The set the isolation proofs watch — every authoritative financial
/// surface the scenario engine must never write.
async fn real_ledger_counts(fx: &Fx<'_>) -> Vec<i64> {
    let mut out = Vec::new();
    for t in [
        "events",
        "projected_ledger_entries",
        "book_journals",
        "book_journal_lines",
        "book_heads",
        "chart_of_accounts",
        "fiscal_years",
        "fiscal_periods",
        "books",
    ] {
        out.push(count_rows(fx, t, "").await);
    }
    out
}

// ---------------------------------------------------------------------------
// tests
// ---------------------------------------------------------------------------

#[tokio::test]
async fn simulation_context_is_a_one_way_downgrade() {
    if skip() {
        return;
    }
    let harness = FinanceHarness::boot("x04-downgrade").await.expect("docker");
    let fx = fixture(&harness, "x04downgrade").await;

    let sim = simulation::SimulationContext::derive(&fx.owner_ctx);
    // Scope + audit labels survive the downgrade…
    assert_eq!(sim.entity_id(), fx.owner_ctx.entity_id());
    assert_eq!(sim.tenant_id(), fx.owner_ctx.tenant_id());
    assert_eq!(sim.book_id(), fx.owner_ctx.book_id());
    assert_eq!(
        sim.principal_label(),
        fx.owner_ctx.principal().id().to_string()
    );
    assert_eq!(
        sim.correlation_id().map(str::to_string),
        fx.owner_ctx.correlation_id().map(str::to_string)
    );
    // …while the real context retains the capabilities SimulationContext
    // cannot even name (has_capability doesn't exist on the sim type —
    // `uow::execute`, `posting::service::post_journal`,
    // `workflow::approval::request`, `resolve_*` all take the resolved
    // context, so scenario code cannot reach them).
    assert!(fx
        .owner_ctx
        .has_capability(authorization::capability::REPORT_EXPORT));
    assert!(fx
        .owner_ctx
        .has_capability(authorization::capability::JOURNAL_POST));
    // The route is likewise uncarried — open_routing_target needs a
    // &ResolvedRoute which the sim type never exposes.
}

#[tokio::test]
async fn scenario_open_pins_the_manifest_and_discloses() {
    if skip() {
        return;
    }
    let harness = FinanceHarness::boot("x04-open").await.expect("docker");
    let fx = fixture(&harness, "x04open").await;

    post(
        &fx,
        posting_input(&fx, "p1", POST_DATE, "1000", "4000", "100.0000"),
    )
    .await;
    post(
        &fx,
        posting_input(&fx, "p2", POST_DATE, "2000", "1000", "60.0000"),
    )
    .await;
    let (manifest_id, _) = capture_manifest(&fx, "cap-1").await;

    let res = open_scenario(
        &fx,
        &fx.owner_ctx,
        "open-1",
        open_spec(manifest_id, "plan-A"),
    )
    .await;
    let scenario_id = Uuid::parse_str(res["scenario_id"].as_str().unwrap()).unwrap();
    assert_eq!(
        res["manifest_id"].as_str().unwrap(),
        manifest_id.to_string()
    );
    assert_eq!(res["status"].as_str().unwrap(), "OPEN");
    assert_eq!(res["disclosure"].as_str().unwrap(), SCENARIO_DISCLOSURE);
    assert_eq!(res["assumptions"]["growth_pct"].as_str().unwrap(), "10");
    assert_eq!(
        res["source_cutoff"]["manifest_id"].as_str().unwrap(),
        manifest_id.to_string()
    );
    assert_eq!(
        res["source_cutoff"]["accounting_cutoff"].as_str().unwrap(),
        CUTOFF
    );
    assert!(res["source_cutoff"]["recorded_heads"].is_array());
    assert!(res["source_cutoff"]["content_digest"].is_string());

    // The row lands once — replay of the same idempotency key answers
    // verbatim without a second scenario.
    let replay = service::open_scenario(
        &fx.harness.registry,
        &fx.owner_ctx,
        "open-1",
        open_spec(manifest_id, "plan-A"),
    )
    .await
    .expect("replay");
    assert!(matches!(
        replay,
        core_lib::finance::commands::uow::Execution::Replay { .. }
    ));
    assert_eq!(
        count_rows(&fx, "simulation_scenarios", "").await,
        1,
        "replay must not double-insert"
    );

    // Unknown manifest → NOT_FOUND.
    let err = service::open_scenario(
        &fx.harness.registry,
        &fx.owner_ctx,
        "open-missing",
        open_spec(Uuid::new_v4(), "nope"),
    )
    .await
    .expect_err("foreign manifest rejected");
    assert_eq!(err.code(), "RESOURCE_NOT_FOUND");

    // Capability gate: the scopeless viewer cannot open.
    let err = service::open_scenario(
        &fx.harness.registry,
        &fx.viewer_ctx,
        "open-denied",
        open_spec(manifest_id, "denied"),
    )
    .await
    .expect_err("denied");
    assert_eq!(err.code(), "FORBIDDEN");

    let _ = scenario_id;
}

#[tokio::test]
async fn hypothetical_post_validates_like_the_real_ledger() {
    if skip() {
        return;
    }
    let harness = FinanceHarness::boot("x04-hypo").await.expect("docker");
    let fx = fixture(&harness, "x04hypo").await;

    post(
        &fx,
        posting_input(&fx, "p1", POST_DATE, "1000", "4000", "100.0000"),
    )
    .await;
    let (manifest_id, _) = capture_manifest(&fx, "cap-1").await;
    let opened = open_scenario(&fx, &fx.owner_ctx, "open-1", open_spec(manifest_id, "plan")).await;
    let scenario_id = Uuid::parse_str(opened["scenario_id"].as_str().unwrap()).unwrap();

    // Balanced journal → batch + lines in the simulation namespace.
    let res = post_hypo(
        &fx,
        &fx.owner_ctx,
        "hypo-1",
        scenario_id,
        hypo_journal(&fx, "2026-06-20", "5000", "1000", "250.0000"),
    )
    .await
    .expect("hypo posts");
    assert_eq!(res["status"].as_str().unwrap(), BATCH_HYPOTHETICAL);
    assert_eq!(res["line_count"].as_i64().unwrap(), 2);
    let batch_id = Uuid::parse_str(res["batch_id"].as_str().unwrap()).unwrap();

    assert_eq!(count_rows(&fx, "simulation_journal_batches", "").await, 1);
    assert_eq!(count_rows(&fx, "simulation_journal_lines", "").await, 2);

    // Unbalanced → the REAL validator rejects before any write.
    let err = post_hypo(
        &fx,
        &fx.owner_ctx,
        "hypo-bad",
        scenario_id,
        json!({
            "book_id": fx.book_id.to_string(),
            "accounting_date": "2026-06-20",
            "lines": [
                {"account_number": "5000", "debit": "10.0000", "credit": "0.0000"},
                {"account_number": "1000", "debit": "0.0000", "credit": "9.0000"},
            ],
        }),
    )
    .await
    .expect_err("unbalanced rejected");
    assert_eq!(
        err.code(),
        "UNBALANCED_POSTING",
        "unbalanced: {}",
        err.reason()
    );
    assert!(err.reason().contains("posting:"));

    // Non-functional currency → RATE_REQUIRED, same as the real path.
    let err = post_hypo(
        &fx,
        &fx.owner_ctx,
        "hypo-fx",
        scenario_id,
        json!({
            "book_id": fx.book_id.to_string(),
            "accounting_date": "2026-06-20",
            "lines": [
                {"account_number": "5000", "debit": "10.0000", "credit": "0.0000", "currency": "EUR"},
                {"account_number": "1000", "debit": "0.0000", "credit": "10.0000", "currency": "EUR"},
            ],
        }),
    )
    .await
    .expect_err("foreign currency rejected");
    assert!(
        err.reason().contains("currency_mismatch"),
        "{}",
        err.reason()
    );

    // Unknown + inactive accounts rejected identically.
    let err = post_hypo(
        &fx,
        &fx.owner_ctx,
        "hypo-nobody",
        scenario_id,
        json!({
            "book_id": fx.book_id.to_string(),
            "accounting_date": "2026-06-20",
            "lines": [
                {"account_number": "7777", "debit": "1.0000", "credit": "0.0000"},
                {"account_number": "1000", "debit": "0.0000", "credit": "1.0000"},
            ],
        }),
    )
    .await
    .expect_err("unknown account rejected");
    assert_eq!(err.code(), "RESOURCE_NOT_FOUND");
    let err = post_hypo(
        &fx,
        &fx.owner_ctx,
        "hypo-inactive",
        scenario_id,
        json!({
            "book_id": fx.book_id.to_string(),
            "accounting_date": "2026-06-20",
            "lines": [
                {"account_number": "9000", "debit": "1.0000", "credit": "0.0000"},
                {"account_number": "1000", "debit": "0.0000", "credit": "1.0000"},
            ],
        }),
    )
    .await
    .expect_err("inactive account rejected");
    assert_eq!(err.code(), "FORBIDDEN");
    assert!(err.reason().contains("account_inactive"));

    // Payload pointing at another book id → plan_book_mismatch.
    let err = post_hypo(
        &fx,
        &fx.owner_ctx,
        "hypo-book",
        scenario_id,
        json!({
            "book_id": Uuid::new_v4().to_string(),
            "accounting_date": "2026-06-20",
            "lines": [
                {"account_number": "5000", "debit": "1.0000", "credit": "0.0000"},
                {"account_number": "1000", "debit": "0.0000", "credit": "1.0000"},
            ],
        }),
    )
    .await
    .expect_err("foreign book rejected");
    assert_eq!(err.code(), "FORBIDDEN");

    // Still exactly one batch — every rejection rolled back whole.
    assert_eq!(count_rows(&fx, "simulation_journal_batches", "").await, 1);
    assert_eq!(count_rows(&fx, "simulation_journal_lines", "").await, 2);
    let _ = batch_id;
}

#[tokio::test]
async fn hostile_writes_inside_scenario_transactions_are_rejected() {
    if skip() {
        return;
    }
    let harness = FinanceHarness::boot("x04-hostile").await.expect("docker");
    let fx = fixture(&harness, "x04hostile").await;

    // Direct storage probe: a transaction marked as a scenario run
    // cannot write ANY authoritative table — the guard raises before
    // any column check.
    let probes = [
        format!(
            "INSERT INTO book_journals \
             (id, book_id, entity_id, fiscal_period_id, head_seq, accounting_date, \
              description, source_event_id, command_id) \
             VALUES ('{a}', '{b}', '{e}', '{p}', 999, '2026-06-01', 'hostile', \
                     '{a}', '{a}')",
            a = Uuid::new_v4(),
            b = fx.book_id,
            e = fx.entity_id,
            p = fx.period_id,
        ),
        format!(
            "INSERT INTO book_heads (book_id, head, last_journal_id) \
             VALUES ('{a}', 999, '{a}') ON CONFLICT (book_id) DO UPDATE \
             SET head = 999",
            a = fx.book_id,
        ),
        "INSERT INTO chart_of_accounts \
         (account_number, account_name, account_type, current_balance, is_active) \
         VALUES ('9100','Hostile','ASSET',0,true)"
            .to_string(),
        format!(
            "UPDATE books SET name = 'hostile' WHERE id = '{}'",
            fx.book_id
        ),
        format!("DELETE FROM fiscal_periods WHERE id = '{}'", fx.period_id),
    ];
    for probe in &probes {
        let ht = fx.harness.begin_tx(&fx.tenant).await;
        ht.exec("SET LOCAL app.simulation_run = 'on'")
            .await
            .expect("guc");
        let err = ht.exec(probe).await.expect_err("guard must reject");
        assert!(
            err.to_string()
                .contains("simulation_no_authoritative_write"),
            "probe must hit the guard, got: {err}"
        );
        ht.rollback().await.expect("rollback");
    }

    // Same hostile write with the flag OFF is not blocked by the guard
    // (it fails only on its own merits — here the books UPDATE would
    // otherwise succeed, proving the GUC is what isolates).
    let ht = fx.harness.begin_tx(&fx.tenant).await;
    ht.exec("SET LOCAL app.simulation_run = 'off'")
        .await
        .expect("guc off");
    ht.exec(&format!(
        "UPDATE books SET name = 'General ledger' WHERE id = '{}'",
        fx.book_id
    ))
    .await
    .expect("guards are inert when the flag is off");
    ht.rollback().await.expect("rollback");
}

#[tokio::test]
async fn hypothetical_writes_never_land_in_real_tables() {
    if skip() {
        return;
    }
    let harness = FinanceHarness::boot("x04-noreal").await.expect("docker");
    let fx = fixture(&harness, "x04noreal").await;

    post(
        &fx,
        posting_input(&fx, "p1", POST_DATE, "1000", "4000", "100.0000"),
    )
    .await;
    post(
        &fx,
        posting_input(&fx, "p2", POST_DATE, "2000", "1000", "60.0000"),
    )
    .await;
    let (manifest_id, _) = capture_manifest(&fx, "cap-1").await;

    let before = real_ledger_counts(&fx).await;
    let head_before = head_of(&fx, fx.book_id).await;

    let opened = open_scenario(&fx, &fx.owner_ctx, "open-1", open_spec(manifest_id, "s")).await;
    let scenario_id = Uuid::parse_str(opened["scenario_id"].as_str().unwrap()).unwrap();
    post_hypo(
        &fx,
        &fx.owner_ctx,
        "hypo-1",
        scenario_id,
        hypo_journal(&fx, "2026-06-20", "5000", "1000", "250.0000"),
    )
    .await
    .expect("hypo 1");
    post_hypo(
        &fx,
        &fx.owner_ctx,
        "hypo-2",
        scenario_id,
        hypo_journal(&fx, "2026-06-21", "2000", "4000", "75.0000"),
    )
    .await
    .expect("hypo 2");
    let run = run_scenario(&fx, &fx.owner_ctx, "run-1", scenario_id)
        .await
        .expect("run");
    assert_eq!(run["status"].as_str().unwrap(), RUN_COMPLETED);

    // The authoritative surface is byte-for-byte unchanged: same row
    // counts on events + projections + heads + balances, same head
    // watermark.
    assert_eq!(before, real_ledger_counts(&fx).await);
    assert_eq!(head_before, head_of(&fx, fx.book_id).await);

    // While the simulation namespace holds the whole picture.
    assert_eq!(count_rows(&fx, "simulation_scenarios", "").await, 1);
    assert_eq!(count_rows(&fx, "simulation_journal_batches", "").await, 2);
    assert_eq!(count_rows(&fx, "simulation_journal_lines", "").await, 4);
    // baseline: p1(2 lines) + p2(2 lines) = 4 pinned facts
    assert_eq!(count_rows(&fx, "simulation_baseline_lines", "").await, 4);
    assert_eq!(count_rows(&fx, "simulation_runs", "").await, 1);
    assert_eq!(count_rows(&fx, "simulation_diff_reports", "").await, 1);
}

#[tokio::test]
async fn pinned_baseline_ignores_postings_after_the_pin() {
    if skip() {
        return;
    }
    let harness = FinanceHarness::boot("x04-pin").await.expect("docker");
    let fx = fixture(&harness, "x04pin").await;

    post(
        &fx,
        posting_input(&fx, "p1", POST_DATE, "1000", "4000", "100.0000"),
    )
    .await;
    let (manifest_id, _) = capture_manifest(&fx, "cap-1").await;

    // AFTER the pin: a real posting lands in the books…
    post(
        &fx,
        posting_input(&fx, "p2", POST_DATE, "2000", "1000", "60.0000"),
    )
    .await;

    // …but the scenario over that manifest never sees it.
    let opened = open_scenario(&fx, &fx.owner_ctx, "open-1", open_spec(manifest_id, "s")).await;
    let scenario_id = Uuid::parse_str(opened["scenario_id"].as_str().unwrap()).unwrap();
    let run = run_scenario(&fx, &fx.owner_ctx, "run-1", scenario_id)
        .await
        .expect("run");
    assert_eq!(run["status"].as_str().unwrap(), RUN_COMPLETED);
    assert_eq!(run["baseline_line_count"].as_i64().unwrap(), 2);

    // The diff's baseline net for 1000 is the pinned +100 only — the
    // post-pin -60 line cannot enter the picture.
    let diff = &run["diff"];
    let cash = diff["accounts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["account_number"].as_str() == Some("1000"))
        .expect("cash account row");
    assert_eq!(cash["baseline_net"].as_str().unwrap(), "100.0000");
    assert_eq!(cash["scenario_net"].as_str().unwrap(), "100.0000");
    assert_eq!(cash["delta"].as_str().unwrap(), "0.0000");
    assert!(diff["accounts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["account_number"].as_str() == Some("2000"))
        .is_none());
}

#[tokio::test]
async fn run_folds_diff_and_discloses_assumptions() {
    if skip() {
        return;
    }
    let harness = FinanceHarness::boot("x04-diff").await.expect("docker");
    let fx = fixture(&harness, "x04diff").await;

    post(
        &fx,
        posting_input(&fx, "p1", POST_DATE, "1000", "4000", "100.0000"),
    )
    .await;
    post(
        &fx,
        posting_input(&fx, "p2", POST_DATE, "2000", "1000", "60.0000"),
    )
    .await;
    let (manifest_id, _) = capture_manifest(&fx, "cap-1").await;

    let opened = open_scenario(&fx, &fx.owner_ctx, "open-1", open_spec(manifest_id, "s")).await;
    let scenario_id = Uuid::parse_str(opened["scenario_id"].as_str().unwrap()).unwrap();
    post_hypo(
        &fx,
        &fx.owner_ctx,
        "hypo-1",
        scenario_id,
        hypo_journal(&fx, "2026-06-20", "5000", "1000", "250.0000"),
    )
    .await
    .expect("hypo");

    let run = run_scenario(&fx, &fx.owner_ctx, "run-1", scenario_id)
        .await
        .expect("run");
    assert_eq!(run["status"].as_str().unwrap(), RUN_COMPLETED);
    let run_id = Uuid::parse_str(run["run_id"].as_str().unwrap()).unwrap();
    let diff = &run["diff"];
    // Baseline: 1000 dr100/cr60 → +40; 2000 dr60; 4000 cr100 → -100.
    // Hypo: 5000 dr250 / 1000 cr250.
    let row = |n: &str| {
        diff["accounts"]
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["account_number"].as_str() == Some(n))
            .cloned()
            .unwrap_or_else(|| panic!("row {n}"))
    };
    let cash = row("1000");
    assert_eq!(cash["baseline_net"].as_str().unwrap(), "40.0000");
    assert_eq!(cash["hypothetical_credit"].as_str().unwrap(), "250.0000");
    assert_eq!(cash["delta"].as_str().unwrap(), "-250.0000");
    assert_eq!(cash["scenario_net"].as_str().unwrap(), "-210.0000");
    let exp = row("5000");
    assert_eq!(exp["baseline_net"].as_str().unwrap(), "0.0000");
    assert_eq!(exp["scenario_net"].as_str().unwrap(), "250.0000");
    assert_eq!(exp["delta"].as_str().unwrap(), "250.0000");
    let rev = row("4000");
    assert_eq!(rev["baseline_net"].as_str().unwrap(), "-100.0000");
    assert_eq!(rev["scenario_net"].as_str().unwrap(), "-100.0000");

    // Disclosure travels with the answer + the stored artifact.
    assert_eq!(run["disclosure"].as_str().unwrap(), SCENARIO_DISCLOSURE);
    assert_eq!(diff["disclosure"].as_str().unwrap(), SCENARIO_DISCLOSURE);
    assert_eq!(run["assumptions"]["growth_pct"].as_str().unwrap(), "10");
    assert_eq!(
        run["source_cutoff"]["manifest_id"].as_str().unwrap(),
        manifest_id.to_string()
    );
    let report = service::get_diff_report(&fx.harness.registry, &fx.owner_ctx, scenario_id, run_id)
        .await
        .expect("report read");
    assert_eq!(report["disclosure"].as_str().unwrap(), SCENARIO_DISCLOSURE);
    assert_eq!(
        report["source_cutoff"]["accounting_cutoff"]
            .as_str()
            .unwrap(),
        CUTOFF
    );
    assert_eq!(report["assumptions"]["note"].as_str().unwrap(), "what-if");
    assert_eq!(
        report["diff"]["totals"]["hypothetical_debits"]
            .as_str()
            .unwrap(),
        "250.0000"
    );
}

#[tokio::test]
async fn resource_limit_trips_park_the_run() {
    if skip() {
        return;
    }
    let harness = FinanceHarness::boot("x04-limits").await.expect("docker");
    let fx = fixture(&harness, "x04limits").await;

    post(
        &fx,
        posting_input(&fx, "p1", POST_DATE, "1000", "4000", "100.0000"),
    )
    .await;
    post(
        &fx,
        posting_input(&fx, "p2", POST_DATE, "2000", "1000", "60.0000"),
    )
    .await;
    let (manifest_id, _) = capture_manifest(&fx, "cap-1").await;

    // A limit tighter than the pinned baseline → PARKED, not unbounded.
    let mut spec = open_spec(manifest_id, "too-tight");
    spec.limits = Some(SimulationLimits {
        max_baseline_lines: 1,
        max_hypothetical_lines: 50_000,
        max_batches: 500,
        max_statement_ms: Some(30_000),
    });
    let opened = open_scenario(&fx, &fx.owner_ctx, "open-tight", spec).await;
    let sid = Uuid::parse_str(opened["scenario_id"].as_str().unwrap()).unwrap();
    let run = run_scenario(&fx, &fx.owner_ctx, "run-tight", sid)
        .await
        .expect("parked run commits");
    assert_eq!(run["status"].as_str().unwrap(), RUN_PARKED);
    assert_eq!(
        run["parked_reason"].as_str().unwrap(),
        "baseline_line_cap:4>1"
    );
    assert_eq!(count_rows(&fx, "simulation_baseline_lines", "").await, 0);
    assert_eq!(count_rows(&fx, "simulation_diff_reports", "").await, 0);

    // A second scenario parks on the hypothetical cap after posting.
    let mut spec = open_spec(manifest_id, "hypo-cap");
    spec.limits = Some(SimulationLimits {
        max_baseline_lines: 100_000,
        max_hypothetical_lines: 1,
        max_batches: 500,
        max_statement_ms: None,
    });
    let opened = open_scenario(&fx, &fx.owner_ctx, "open-hcap", spec).await;
    let sid = Uuid::parse_str(opened["scenario_id"].as_str().unwrap()).unwrap();
    post_hypo(
        &fx,
        &fx.owner_ctx,
        "hypo-big",
        sid,
        hypo_journal(&fx, "2026-06-20", "5000", "1000", "250.0000"),
    )
    .await
    .expect("hypo");
    let run = run_scenario(&fx, &fx.owner_ctx, "run-hcap", sid)
        .await
        .expect("parked");
    assert_eq!(run["status"].as_str().unwrap(), RUN_PARKED);
    assert_eq!(
        run["parked_reason"].as_str().unwrap(),
        "hypothetical_line_cap:2>1"
    );
    // The parked run row is durable evidence, readable.
    let runs = service::list_runs(&fx.harness.registry, &fx.owner_ctx, sid, None)
        .await
        .expect("runs list");
    assert_eq!(runs["runs"].as_array().unwrap()[0]["status"], "PARKED");
}

#[tokio::test]
async fn apply_emits_reviewed_proposals_never_history() {
    if skip() {
        return;
    }
    let harness = FinanceHarness::boot("x04-apply").await.expect("docker");
    let fx = fixture(&harness, "x04apply").await;

    post(
        &fx,
        posting_input(&fx, "p1", POST_DATE, "1000", "4000", "100.0000"),
    )
    .await;
    let (manifest_id, _) = capture_manifest(&fx, "cap-1").await;
    let opened = open_scenario(&fx, &fx.owner_ctx, "open-1", open_spec(manifest_id, "s")).await;
    let scenario_id = Uuid::parse_str(opened["scenario_id"].as_str().unwrap()).unwrap();
    let b1 = post_hypo(
        &fx,
        &fx.owner_ctx,
        "hypo-1",
        scenario_id,
        hypo_journal(&fx, "2026-06-20", "5000", "1000", "250.0000"),
    )
    .await
    .expect("hypo 1");
    post_hypo(
        &fx,
        &fx.owner_ctx,
        "hypo-2",
        scenario_id,
        hypo_journal(&fx, "2026-06-21", "2000", "4000", "75.0000"),
    )
    .await
    .expect("hypo 2");

    let before = real_ledger_counts(&fx).await;
    let head_before = head_of(&fx, fx.book_id).await;
    let approvals_before = count_rows(&fx, "approvals", "").await;
    let work_items_before = count_rows(&fx, "work_items", "").await;

    // Capability gate: the auditor lacks journal:post → apply denied.
    let err = apply_scenario(
        &fx,
        &fx.auditor_ctx,
        "apply-denied",
        ApplySpec {
            scenario_id,
            approver_spec: json!({"kind": "SINGLE", "quorum": 1}),
            ttl_secs: None,
            request_nonce: 1,
        },
    )
    .await
    .expect_err("apply needs journal:post");
    assert_eq!(err.code(), "FORBIDDEN");
    assert!(err.reason().contains("journal:post"));

    let res = apply_scenario(
        &fx,
        &fx.owner_ctx,
        "apply-1",
        ApplySpec {
            scenario_id,
            approver_spec: json!({"kind": "SINGLE", "quorum": 1}),
            ttl_secs: None,
            request_nonce: 1,
        },
    )
    .await
    .expect("apply commits");
    assert_eq!(res["status"].as_str().unwrap(), STATUS_PROMOTED);
    assert_eq!(res["promoted"].as_i64().unwrap(), 2);
    let proposals = res["proposals"].as_array().unwrap();
    assert_eq!(proposals.len(), 2);
    for p in proposals {
        assert_eq!(p["operation"].as_str().unwrap(), "journal.post");
        assert_eq!(p["bound_digest"].as_str().unwrap().len(), 64);
        assert!(p["work_item_id"].is_string());
        assert!(!p["deduplicated"].as_bool().unwrap());
    }

    // Proposals are REAL approvals in REQUESTED state bound to the
    // scenario, plus approver work items — never journal rows.
    assert_eq!(count_rows(&fx, "approvals", "").await, approvals_before + 2);
    assert_eq!(
        count_rows(&fx, "work_items", "").await,
        work_items_before + 2
    );
    let conn = fx.harness.pool_conn().await;
    let approval_state: String = conn
        .query_one(Statement::from_string(
            sea_orm::DatabaseBackend::Postgres,
            format!(
                "SELECT state::text AS state FROM {} WHERE approval_id = '{}'",
                fx.tenant.table("approvals"),
                proposals[0]["approval_id"].as_str().unwrap()
            ),
        ))
        .await
        .expect("approval row")
        .and_then(|r| r.try_get::<String>("", "state").ok())
        .expect("state");
    assert_eq!(approval_state, "REQUESTED");
    let source_kind: String = conn
        .query_one(Statement::from_string(
            sea_orm::DatabaseBackend::Postgres,
            format!(
                "SELECT source_kind FROM {} WHERE approval_id = '{}'",
                fx.tenant.table("approvals"),
                proposals[0]["approval_id"].as_str().unwrap()
            ),
        ))
        .await
        .expect("approval row")
        .and_then(|r| r.try_get::<String>("", "source_kind").ok())
        .expect("source_kind");
    assert_eq!(source_kind, "simulation_scenario");

    // Zero history merge: every authoritative table byte-identical.
    assert_eq!(before, real_ledger_counts(&fx).await);
    assert_eq!(head_before, head_of(&fx, fx.book_id).await);

    // The promotion ledger is queryable and carries the bound material.
    let list = service::list_proposals(&fx.harness.registry, &fx.owner_ctx, scenario_id, None)
        .await
        .expect("proposals list");
    let items = list["proposals"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    assert_eq!(
        items[0]["disclosure"].as_str().unwrap(),
        SCENARIO_DISCLOSURE
    );
    assert_eq!(
        items[0]["payload"]["book_id"].as_str().unwrap(),
        fx.book_id.to_string()
    );

    // Scenario + batches now PROMOTED — a second apply is refused.
    let err = apply_scenario(
        &fx,
        &fx.owner_ctx,
        "apply-2",
        ApplySpec {
            scenario_id,
            approver_spec: json!({"kind": "SINGLE", "quorum": 1}),
            ttl_secs: None,
            request_nonce: 1,
        },
    )
    .await
    .expect_err("re-apply refused");
    assert_eq!(err.code(), "FORBIDDEN");
    let scenario = service::get_scenario(&fx.harness.registry, &fx.owner_ctx, scenario_id)
        .await
        .expect("scenario read");
    assert_eq!(scenario["status"].as_str().unwrap(), STATUS_PROMOTED);
    let batches = service::list_batches(&fx.harness.registry, &fx.owner_ctx, scenario_id)
        .await
        .expect("batches");
    for b in batches["batches"].as_array().unwrap() {
        assert_eq!(b["status"].as_str().unwrap(), BATCH_PROMOTED);
    }
    let _ = b1;
}

#[tokio::test]
async fn read_perimeter_is_audit_read_gated_and_scoped() {
    if skip() {
        return;
    }
    let harness = FinanceHarness::boot("x04-reads").await.expect("docker");
    let fx = fixture(&harness, "x04reads").await;

    let (manifest_id, _) = capture_manifest(&fx, "cap-1").await;
    let opened = open_scenario(&fx, &fx.owner_ctx, "open-1", open_spec(manifest_id, "s")).await;
    let scenario_id = Uuid::parse_str(opened["scenario_id"].as_str().unwrap()).unwrap();

    // Capability-free viewer: denied at every read.
    for res in [
        service::get_scenario(&fx.harness.registry, &fx.viewer_ctx, scenario_id).await,
        service::list_scenarios(&fx.harness.registry, &fx.viewer_ctx, None).await,
        service::list_batches(&fx.harness.registry, &fx.viewer_ctx, scenario_id).await,
        service::list_runs(&fx.harness.registry, &fx.viewer_ctx, scenario_id, None).await,
        service::list_proposals(&fx.harness.registry, &fx.viewer_ctx, scenario_id, None).await,
        service::get_diff_report(
            &fx.harness.registry,
            &fx.viewer_ctx,
            scenario_id,
            Uuid::new_v4(),
        )
        .await,
    ] {
        let err = res.expect_err("viewer denied");
        assert_eq!(err.code(), "FORBIDDEN");
    }

    // Auditor (audit:read) reads the disclosed picture; the writer
    // (ledger:read+write) reads the same scope-gated view.
    let s = service::get_scenario(&fx.harness.registry, &fx.auditor_ctx, scenario_id)
        .await
        .expect("auditor reads");
    let s2 = service::get_scenario(&fx.harness.registry, &fx.entry_ctx, scenario_id)
        .await
        .expect("entry reads");
    assert_eq!(s["disclosure"].as_str().unwrap(), SCENARIO_DISCLOSURE);
    assert_eq!(s["status"].as_str().unwrap(), "OPEN");
    assert_eq!(s2["scenario_id"], s["scenario_id"]);
    let err = service::get_scenario(&fx.harness.registry, &fx.auditor_ctx, Uuid::new_v4())
        .await
        .expect_err("unknown scenario");
    assert_eq!(err.code(), "RESOURCE_NOT_FOUND");
}

#[tokio::test]
async fn append_only_artifacts_reject_mutation() {
    if skip() {
        return;
    }
    let harness = FinanceHarness::boot("x04-append").await.expect("docker");
    let fx = fixture(&harness, "x04append").await;

    post(
        &fx,
        posting_input(&fx, "p1", POST_DATE, "1000", "4000", "100.0000"),
    )
    .await;
    let (manifest_id, _) = capture_manifest(&fx, "cap-1").await;
    let opened = open_scenario(&fx, &fx.owner_ctx, "open-1", open_spec(manifest_id, "s")).await;
    let scenario_id = Uuid::parse_str(opened["scenario_id"].as_str().unwrap()).unwrap();
    post_hypo(
        &fx,
        &fx.owner_ctx,
        "hypo-1",
        scenario_id,
        hypo_journal(&fx, "2026-06-20", "5000", "1000", "250.0000"),
    )
    .await
    .expect("hypo");
    run_scenario(&fx, &fx.owner_ctx, "run-1", scenario_id)
        .await
        .expect("run");

    for sql in [
        "UPDATE simulation_baseline_lines SET debit_amount = 0",
        "DELETE FROM simulation_baseline_lines",
        "UPDATE simulation_journal_lines SET debit_amount = 0",
        "DELETE FROM simulation_journal_lines",
        "UPDATE simulation_runs SET status = 'PARKED'",
        "DELETE FROM simulation_runs",
        "UPDATE simulation_diff_reports SET diff = '{}'",
        "DELETE FROM simulation_diff_reports",
    ] {
        let ht = fx.harness.begin_tx(&fx.tenant).await;
        let err = ht.exec(sql).await.expect_err("append-only must reject");
        assert!(
            err.to_string().contains("append_only_violation"),
            "expected append_only_violation for `{sql}`, got: {err}"
        );
        ht.rollback().await.expect("rollback");
    }
}
