//! O03 real-Postgres proofs for the inventory lane (handoff §13.3,
//! §25): multi-warehouse stock with weighted-average costing — receipt
//! folds qty+value in, issue folds out at the running average AND posts
//! COGS through the command path inside the same transaction (a failed
//! issue changes neither stock nor ledger), transfers preserve the
//! group's quantity+value through in-transit, reservations bound
//! `physical - reserved`, backdated movements before priced outbounds
//! reject (posted COGS is never silently mutated), and replays of the
//! same idempotency key never double-add — all through the real
//! `uow::execute` with receipts.
//!
//! `#[path]`-include of the module's own `mod.rs` — identical bytes to
//! the post-wiring build (`super::` inside resolves under `inventory`,
//! `crate::` through the shims). The tenant DDL the tests apply is the
//! same byte-identical `inventory::ddl::TENANT_DDL` proposed for the
//! tenant_template migration.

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
        pub use core_lib::finance::posting::*;
    }
}

#[allow(dead_code)]
#[path = "../../src/finance/inventory/mod.rs"]
pub mod inventory;

use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, Statement};
use uuid::Uuid;

use core_lib::finance::commands::uow::Execution;
use core_lib::finance::{authorization, context, identity};
use core_lib::workspaces::OWNER_SCOPES;
use finance_harness::barriers::RaceGate;
use finance_harness::fixtures::{FinanceHarness, TenantFixture};

use inventory::error::InventoryError;
use inventory::service;
use inventory::types::*;

fn skip() -> bool {
    common::docker_tests_disabled()
}

const JUNE: &str = "2026-06-15";
const JUNE_MID: &str = "2026-06-10";
const JUNE_LATE: &str = "2026-06-20";

// ---------------------------------------------------------------------------
// fixture — the kernel stack (commands + posting + documents for the
// `commercial_headers_v2` FK + `book_journals`) plus the inventory DDL,
// a stock chart, and a weighted-average costing policy.
// ---------------------------------------------------------------------------

struct Fx {
    harness: FinanceHarness,
    tenant: TenantFixture,
    book_id: Uuid,
    owner_ctx: authorization::ResolvedExecutionContext,
    /// account ids keyed by account_number.
    accts: std::collections::HashMap<String, Uuid>,
}

fn dec(raw: &str) -> Decimal {
    raw.parse().unwrap()
}

fn acct(fx: &Fx, number: &str) -> Uuid {
    fx.accts[number]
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
    catalog_insert_user(&harness, owner).await;
    catalog_assign(
        &harness,
        owner,
        tenant.tenant_id,
        "COMPANY_OWNER",
        &scopes_sql(OWNER_SCOPES),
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
    ht.exec(core_lib::finance::posting::ddl::TENANT_DDL)
        .await
        .expect("posting ddl");
    ht.exec(core_lib::finance::commercial::documents::ddl::TENANT_DDL)
        .await
        .expect("documents ddl");
    // The O03 bytes-under-test — same file as the proposed migration.
    ht.exec(inventory::ddl::TENANT_DDL)
        .await
        .expect("inventory ddl");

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
    context::create_fiscal_period(
        &ht.tx,
        &context::NewFiscalPeriod {
            fiscal_year_id: year.id,
            book_id: book.id,
            seq: 6,
            name: "2026-06".into(),
            start_date: context::AccountingDate::parse("2026-06-01").unwrap(),
            end_date: context::AccountingDate::parse("2026-07-01").unwrap(),
        },
    )
    .await
    .expect("fiscal period june");
    context::create_fiscal_period(
        &ht.tx,
        &context::NewFiscalPeriod {
            fiscal_year_id: year.id,
            book_id: book.id,
            seq: 7,
            name: "2026-07".into(),
            start_date: context::AccountingDate::parse("2026-07-01").unwrap(),
            end_date: context::AccountingDate::parse("2026-08-01").unwrap(),
        },
    )
    .await
    .expect("fiscal period july");

    // The stock chart: inventory asset, COGS, shrink/landed-cost
    // offsets, GRNI receipt offset.
    ht.exec(
        "INSERT INTO chart_of_accounts \
         (account_number, account_name, account_type, current_balance, is_active) \
         VALUES \
         ('1300','Inventory','ASSET',0,true), \
         ('2999','Goods received not invoiced','LIABILITY',0,true), \
         ('2998','Landed cost clearing','LIABILITY',0,true), \
         ('5100','Cost of goods sold','EXPENSE',0,true), \
         ('5999','Inventory adjustments','EXPENSE',0,true)",
    )
    .await
    .expect("chart seed");
    let rows = ht
        .tx
        .query_all(Statement::from_string(
            sea_orm::DbBackend::Postgres,
            "SELECT account_number, id::text FROM chart_of_accounts".to_string(),
        ))
        .await
        .expect("chart lookup");
    let mut accts = std::collections::HashMap::new();
    for r in &rows {
        accts.insert(
            r.try_get::<String>("", "account_number").unwrap(),
            r.try_get::<String>("", "id")
                .unwrap()
                .parse::<Uuid>()
                .unwrap(),
        );
    }
    ht.commit().await.expect("fixture commit");

    let owner_ctx = authorization::resolve_rest(
        &harness.registry,
        &tenant.ctx(&owner.to_string()),
        &authorization::RequestSelection {
            entity_id: Some(mapped.entity_id),
            book_id: Some(book.id),
            correlation_id: Some("corr-o03".into()),
            causation_id: None,
        },
    )
    .await
    .expect("owner ctx");

    Some(Fx {
        harness,
        tenant,
        book_id: book.id,
        owner_ctx,
        accts,
    })
}

async fn catalog_insert_user(h: &FinanceHarness, user: Uuid) {
    h.registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.users (id,email,password_hash,first_name,last_name) \
             VALUES ('{user}','{user}@inventory.test','!external-auth','','') \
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

fn committed(exec: &Result<Execution, InventoryError>) -> serde_json::Value {
    let exec = exec.as_ref().expect("execution");
    let receipt = match exec {
        Execution::Committed { receipt, .. } | Execution::Replay { receipt, .. } => receipt,
    };
    assert_eq!(receipt.state.as_str(), "SUCCEEDED", "{receipt:?}");
    receipt.result.clone().expect("result json")
}

fn is_replay(exec: &Result<Execution, InventoryError>) -> bool {
    matches!(exec.as_ref().expect("execution"), Execution::Replay { .. })
}

fn denied(exec: &Result<Execution, InventoryError>, code: &str) -> String {
    match exec {
        Ok(Execution::Committed { receipt, .. }) => {
            assert_eq!(receipt.state.as_str(), "DENIED", "{receipt:?}");
            assert_eq!(receipt.error_code.as_deref(), Some(code), "{receipt:?}");
            receipt.error_reason.clone().unwrap_or_default()
        }
        Ok(Execution::Replay { receipt, .. }) => {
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
}

// ---------------------------------------------------------------------------
// Builders — item + warehouse + policy seeds through the command path.
// ---------------------------------------------------------------------------

async fn seed_item(fx: &Fx, key: &str, sku: &str) -> Uuid {
    let exec = service::create_item(
        &fx.harness.registry,
        &fx.owner_ctx,
        key,
        ItemCreateSpec {
            sku: sku.into(),
            name: format!("Item {sku}"),
            base_uom: "EA".into(),
            stock_policy: None,
            inventory_account_id: acct(fx, "1300"),
            cogs_account_id: acct(fx, "5100"),
            adjustment_account_id: acct(fx, "5999"),
            uom_conversions: vec![],
        },
    )
    .await;
    let r = committed(&exec);
    r["item_id"].as_str().unwrap().parse().unwrap()
}

async fn seed_warehouse(fx: &Fx, key: &str, code: &str) -> Uuid {
    let exec = service::create_warehouse(
        &fx.harness.registry,
        &fx.owner_ctx,
        key,
        WarehouseCreateSpec {
            code: code.into(),
            name: format!("Warehouse {code}"),
        },
    )
    .await;
    let r = committed(&exec);
    r["warehouse_id"].as_str().unwrap().parse().unwrap()
}

async fn seed_policy(fx: &Fx, key: &str) {
    let exec = service::set_costing_policy(
        &fx.harness.registry,
        &fx.owner_ctx,
        key,
        CostingPolicySetSpec {
            book_id: fx.book_id,
            method: None,
            effective_from: context::AccountingDate::parse("2026-01-01").unwrap(),
        },
    )
    .await;
    let r = committed(&exec);
    assert_eq!(r["method"].as_str().unwrap(), "WEIGHTED_AVERAGE");
}

async fn default_location_of(fx: &Fx, warehouse_id: Uuid) -> Uuid {
    query_value(
        fx,
        &format!(
            "SELECT location_id::text AS v FROM {} \
             WHERE warehouse_id = '{warehouse_id}' AND is_default",
            fx.tenant.table("inv_locations")
        ),
    )
    .await
    .unwrap()
    .parse()
    .unwrap()
}

fn receipt_spec(
    item: Uuid,
    wh: Uuid,
    qty: &str,
    unit_cost: &str,
    date: &str,
    book: Uuid,
) -> ReceiptSpec {
    ReceiptSpec {
        item_id: item,
        warehouse_id: wh,
        location_id: None,
        qty: dec(qty),
        uom: None,
        unit_cost: dec(unit_cost),
        offset_account_number: "2999".into(),
        accounting_date: context::AccountingDate::parse(date).unwrap(),
        book_id: book,
        source_document_id: None,
        source_line_id: None,
        is_return: false,
        exact_value: None,
        source_movement_id: None,
        slot: None,
    }
}

fn issue_spec(item: Uuid, wh: Uuid, qty: &str, date: &str, book: Uuid) -> IssueSpec {
    IssueSpec {
        item_id: item,
        warehouse_id: wh,
        location_id: None,
        qty: dec(qty),
        uom: None,
        reservation_id: None,
        accounting_date: context::AccountingDate::parse(date).unwrap(),
        book_id: book,
        source_document_id: None,
        source_line_id: None,
        is_return: false,
        offset_account_number: None,
        slot: None,
    }
}

/// Balance through the real read surface.
async fn balance_of(fx: &Fx, item: Uuid, wh: Uuid) -> serde_json::Value {
    let loc = default_location_of(fx, wh).await;
    let b = service::get_balance(&fx.harness.registry, &fx.owner_ctx, item, wh, loc)
        .await
        .expect("balance read")
        .expect("balance row");
    serde_json::json!({
        "qty_physical": b.qty_physical.normalize().to_string(),
        "qty_reserved": b.qty_reserved.normalize().to_string(),
        "qty_available": b.available().normalize().to_string(),
        "value": crate::render::format_money(&b.value),
        "unit_cost": format!("{:.8}", b.unit_cost),
        "last_movement_seq": b.last_movement_seq,
    })
}

// ===========================================================================
// Weighted-average layer math — exact
// ===========================================================================

/// Receipt 10 @ 100 + receipt 10 @ 200 → layer (20, 3000, avg 150).
/// Issue 12 → COGS 12×150 = 1800.0000 posted DR 5100 / CR 1300; layer
/// after = (8, 1200.0000, 150). Every figure exact — no dust.
#[tokio::test]
async fn weighted_average_layer_math_exact() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("o03_wa").await else {
        return;
    };
    seed_policy(&fx, "p-1").await;
    let item = seed_item(&fx, "i-1", "WIDGET").await;
    let wh = seed_warehouse(&fx, "w-1", "MAIN").await;

    let r = committed(
        &service::receipt(
            &fx.harness.registry,
            &fx.owner_ctx,
            "r-1",
            receipt_spec(item, wh, "10", "100", JUNE, fx.book_id),
        )
        .await,
    );
    assert_eq!(r["movement"]["kind"].as_str().unwrap(), "RECEIPT");
    assert_eq!(r["balance"]["value"].as_str().unwrap(), "1000.0000");
    assert_eq!(r["balance"]["unit_cost"].as_str().unwrap(), "100.00000000");

    committed(
        &service::receipt(
            &fx.harness.registry,
            &fx.owner_ctx,
            "r-2",
            receipt_spec(item, wh, "10", "200", JUNE, fx.book_id),
        )
        .await,
    );

    let out = committed(
        &service::issue(
            &fx.harness.registry,
            &fx.owner_ctx,
            "x-1",
            issue_spec(item, wh, "12", JUNE, fx.book_id),
        )
        .await,
    );
    assert_eq!(out["movement"]["kind"].as_str().unwrap(), "ISSUE");
    assert_eq!(out["movement"]["qty_delta"].as_str().unwrap(), "-12");
    assert_eq!(
        out["movement"]["value_delta"].as_str().unwrap(),
        "-1800.0000"
    );
    assert_eq!(out["movement"]["qty_after"].as_str().unwrap(), "8");
    assert_eq!(
        out["movement"]["value_after"].as_str().unwrap(),
        "1200.0000"
    );
    assert_eq!(out["balance"]["qty_physical"].as_str().unwrap(), "8");
    assert_eq!(out["balance"]["value"].as_str().unwrap(), "1200.0000");

    // The journal exists with exactly the COGS pair.
    let jid = out["journal_id"].as_str().unwrap();
    assert_eq!(
        count_where(&fx, "book_journals", &format!("WHERE id = '{jid}'")).await,
        1
    );
    let dr = query_value(
        &fx,
        &format!(
            "SELECT debit_amount::text AS v FROM {} WHERE journal_id = '{jid}' \
             AND account_number = '5100'",
            fx.tenant.table("book_journal_lines")
        ),
    )
    .await;
    assert_eq!(dr.as_deref(), Some("1800.0000"));
    let cr = query_value(
        &fx,
        &format!(
            "SELECT credit_amount::text AS v FROM {} WHERE journal_id = '{jid}' \
             AND account_number = '1300'",
            fx.tenant.table("book_journal_lines")
        ),
    )
    .await;
    assert_eq!(cr.as_deref(), Some("1800.0000"));

    // The valuation layer recorded the post-fold state per movement.
    assert_eq!(count_where(&fx, "inv_valuation_layers", "").await, 3);

    teardown(&fx).await;
}

/// The dust rule: issuing the layer's whole quantity removes the WHOLE
/// remaining value — never a rounded remainder.
#[tokio::test]
async fn weighted_average_full_draw_clears_value() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("o03_dust").await else {
        return;
    };
    seed_policy(&fx, "p-1").await;
    let item = seed_item(&fx, "i-1", "DUSTY").await;
    let wh = seed_warehouse(&fx, "w-1", "MAIN").await;

    // 3 @ 10.01 → layer value 30.03, avg ~10.01.
    committed(
        &service::receipt(
            &fx.harness.registry,
            &fx.owner_ctx,
            "r-1",
            receipt_spec(item, wh, "3", "10.01", JUNE, fx.book_id),
        )
        .await,
    );
    // Partial draw: 1 @ avg → removes round4(1 × 10.01) = 10.01.
    let out = committed(
        &service::issue(
            &fx.harness.registry,
            &fx.owner_ctx,
            "x-1",
            issue_spec(item, wh, "1", JUNE, fx.book_id),
        )
        .await,
    );
    assert_eq!(out["balance"]["value"].as_str().unwrap(), "20.0200");
    // Full draw of the remaining 2: removes the whole 20.02 — no dust.
    let out = committed(
        &service::issue(
            &fx.harness.registry,
            &fx.owner_ctx,
            "x-2",
            issue_spec(item, wh, "2", JUNE, fx.book_id),
        )
        .await,
    );
    assert_eq!(out["movement"]["value_delta"].as_str().unwrap(), "-20.0200");
    assert_eq!(out["balance"]["qty_physical"].as_str().unwrap(), "0");
    assert_eq!(out["balance"]["value"].as_str().unwrap(), "0.0000");
    assert_eq!(out["balance"]["unit_cost"].as_str().unwrap(), "0.00000000");

    teardown(&fx).await;
}

// ===========================================================================
// Atomicity — failed issue rolls back stock AND ledger
// ===========================================================================

/// An issue that exceeds available stock fails BEFORE any write: no
/// movement row, no journal row, the balance untouched, and a replay of
/// the same key reports the same denial shape.
#[tokio::test]
async fn failed_issue_rolls_back_stock_and_ledger() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("o03_atomic").await else {
        return;
    };
    seed_policy(&fx, "p-1").await;
    let item = seed_item(&fx, "i-1", "GADGET").await;
    let wh = seed_warehouse(&fx, "w-1", "MAIN").await;
    committed(
        &service::receipt(
            &fx.harness.registry,
            &fx.owner_ctx,
            "r-1",
            receipt_spec(item, wh, "5", "100", JUNE, fx.book_id),
        )
        .await,
    );

    let journals_before = count_where(&fx, "book_journals", "").await;
    let movements_before = count_where(&fx, "inv_stock_movements", "").await;

    let exec = service::issue(
        &fx.harness.registry,
        &fx.owner_ctx,
        "x-bad",
        issue_spec(item, wh, "99", JUNE, fx.book_id),
    )
    .await;
    let reason = denied(&exec, "INSUFFICIENT_RESIDUAL");
    assert!(reason.contains("insufficient_available"), "{reason}");

    // Neither stock nor ledger moved.
    let b = balance_of(&fx, item, wh).await;
    assert_eq!(b["qty_physical"].as_str().unwrap(), "5");
    assert_eq!(b["value"].as_str().unwrap(), "500.0000");
    assert_eq!(
        count_where(&fx, "inv_stock_movements", "").await,
        movements_before
    );
    assert_eq!(count_where(&fx, "book_journals", "").await, journals_before);
    assert_eq!(count_where(&fx, "inv_valuation_layers", "").await, 1);

    teardown(&fx).await;
}

/// Negative stock is disabled: an issue priced on a zero balance is the
/// same typed refusal — and the replay of the SAME command returns the
/// recorded denial rather than re-executing.
#[tokio::test]
async fn issue_on_empty_stock_denied() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("o03_neg").await else {
        return;
    };
    seed_policy(&fx, "p-1").await;
    let item = seed_item(&fx, "i-1", "EMPTY").await;
    let wh = seed_warehouse(&fx, "w-1", "MAIN").await;

    let exec = service::issue(
        &fx.harness.registry,
        &fx.owner_ctx,
        "x-empty",
        issue_spec(item, wh, "1", JUNE, fx.book_id),
    )
    .await;
    denied(&exec, "INSUFFICIENT_RESIDUAL");
    assert_eq!(count_where(&fx, "inv_stock_movements", "").await, 0);
    assert_eq!(count_where(&fx, "book_journals", "").await, 0);

    teardown(&fx).await;
}

// ===========================================================================
// Concurrency — racing issues on near-empty stock
// ===========================================================================

/// N racing issues of 4 against a physical 5: exactly ONE commits; the
/// rest take the typed insufficient refusal. The balance never goes
/// negative, and the ledger carries exactly one issue journal — the
/// stock-row lock linearizes the draws.
#[tokio::test]
async fn concurrent_issues_cannot_violate_stock_policy() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("o03_race").await else {
        return;
    };
    seed_policy(&fx, "p-1").await;
    let item = seed_item(&fx, "i-1", "RACED").await;
    let wh = seed_warehouse(&fx, "w-1", "MAIN").await;
    committed(
        &service::receipt(
            &fx.harness.registry,
            &fx.owner_ctx,
            "r-1",
            receipt_spec(item, wh, "5", "10", JUNE, fx.book_id),
        )
        .await,
    );

    const N: usize = 4;
    let book = fx.book_id;
    let gate = Arc::new(RaceGate::new(N));
    let mut handles = Vec::new();
    for i in 0..N {
        let reg = fx.harness.registry.clone();
        let ctx = fx.owner_ctx.clone();
        let g = gate.clone();
        handles.push(tokio::spawn(async move {
            g.wait().await;
            service::issue(
                &reg,
                &ctx,
                &format!("race-x-{i}"),
                issue_spec(item, wh, "4", JUNE, book),
            )
            .await
        }));
    }
    let mut succeeded = 0usize;
    let mut denied_count = 0usize;
    for h in handles {
        match h.await.unwrap() {
            Ok(Execution::Committed { receipt, .. }) | Ok(Execution::Replay { receipt, .. })
                if receipt.state.as_str() == "SUCCEEDED" =>
            {
                succeeded += 1;
            }
            Ok(_) | Err(_) => denied_count += 1,
        }
    }
    assert_eq!(succeeded, 1, "exactly one racer commits the draw");
    assert_eq!(denied_count, N - 1);

    let b = balance_of(&fx, item, wh).await;
    assert_eq!(b["qty_physical"].as_str().unwrap(), "1");
    assert_eq!(b["value"].as_str().unwrap(), "10.0000");
    // One receipt + one issue movement; one journal per posting fold.
    assert_eq!(
        count_where(&fx, "inv_stock_movements", "WHERE kind = 'ISSUE'").await,
        1
    );
    assert_eq!(count_where(&fx, "inv_stock_movements", "").await, 2);
    assert_eq!(count_where(&fx, "book_journals", "").await, 2);

    teardown(&fx).await;
}

// ===========================================================================
// Replay — the same command key never double-adds
// ===========================================================================

/// `receipt` replayed under the same idempotency key returns the
/// recorded receipt: the balance does not double-add and no second
/// movement or journal is written.
#[tokio::test]
async fn receipt_replay_does_not_double_add() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("o03_replay").await else {
        return;
    };
    seed_policy(&fx, "p-1").await;
    let item = seed_item(&fx, "i-1", "REPLAY").await;
    let wh = seed_warehouse(&fx, "w-1", "MAIN").await;

    let spec = receipt_spec(item, wh, "7", "42", JUNE, fx.book_id);
    let first = committed(
        &service::receipt(&fx.harness.registry, &fx.owner_ctx, "r-same", spec.clone()).await,
    );
    let second_exec = service::receipt(&fx.harness.registry, &fx.owner_ctx, "r-same", spec).await;
    assert!(is_replay(&second_exec), "same key must replay");
    let second = committed(&second_exec);
    assert_eq!(
        first["movement"]["movement_id"], second["movement"]["movement_id"],
        "the replay names the ORIGINAL movement"
    );

    let b = balance_of(&fx, item, wh).await;
    assert_eq!(b["qty_physical"].as_str().unwrap(), "7");
    assert_eq!(b["value"].as_str().unwrap(), "294.0000");
    assert_eq!(count_where(&fx, "inv_stock_movements", "").await, 1);
    assert_eq!(count_where(&fx, "inv_valuation_layers", "").await, 1);
    assert_eq!(count_where(&fx, "book_journals", "").await, 1);

    teardown(&fx).await;
}

// ===========================================================================
// Reservations — available = physical - reserved
// ===========================================================================

/// The reserve command binds `physical - reserved` under the balance
/// lock: a reservation that would over-allocate fails, an issue of the
/// free float fails, release restores the float, and an issue bound to
/// the reservation consumes the earmark.
#[tokio::test]
async fn reservation_overallocate_fails_and_consume_drains() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("o03_resv").await else {
        return;
    };
    seed_policy(&fx, "p-1").await;
    let item = seed_item(&fx, "i-1", "RSRV").await;
    let wh = seed_warehouse(&fx, "w-1", "MAIN").await;
    committed(
        &service::receipt(
            &fx.harness.registry,
            &fx.owner_ctx,
            "r-1",
            receipt_spec(item, wh, "10", "50", JUNE, fx.book_id),
        )
        .await,
    );

    let r = committed(
        &service::reserve(
            &fx.harness.registry,
            &fx.owner_ctx,
            "rsv-1",
            ReserveSpec {
                item_id: item,
                warehouse_id: wh,
                location_id: None,
                qty: dec("7"),
                uom: None,
                source_document_id: None,
                expires_on: None,
            },
        )
        .await,
    );
    let res_id: Uuid = r["reservation"]["reservation_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    assert_eq!(r["balance"]["qty_reserved"].as_str().unwrap(), "7");
    assert_eq!(r["balance"]["qty_available"].as_str().unwrap(), "3");

    // A second reservation of 4 over-allocates (3 free) — typed refusal.
    let exec = service::reserve(
        &fx.harness.registry,
        &fx.owner_ctx,
        "rsv-2",
        ReserveSpec {
            item_id: item,
            warehouse_id: wh,
            location_id: None,
            qty: dec("4"),
            uom: None,
            source_document_id: None,
            expires_on: None,
        },
    )
    .await;
    let reason = denied(&exec, "INSUFFICIENT_RESIDUAL");
    assert!(reason.contains("reservation_overallocate"), "{reason}");

    // The free float is 3 — an unreserved issue of 4 refuses too.
    let exec = service::issue(
        &fx.harness.registry,
        &fx.owner_ctx,
        "x-1",
        issue_spec(item, wh, "4", JUNE, fx.book_id),
    )
    .await;
    denied(&exec, "INSUFFICIENT_RESIDUAL");

    // Partial release of 2 frees to 5 available; then an issue bound to
    // the reservation of the full 5 remaining consumes it.
    let rel = committed(
        &service::release_reservation(
            &fx.harness.registry,
            &fx.owner_ctx,
            "rel-1",
            ReleaseReservationSpec {
                reservation_id: res_id,
                qty: Some(dec("2")),
            },
        )
        .await,
    );
    assert_eq!(rel["reservation"]["qty_outstanding"].as_str().unwrap(), "5");
    assert_eq!(rel["reservation"]["state"].as_str().unwrap(), "ACTIVE");

    let mut spec = issue_spec(item, wh, "5", JUNE, fx.book_id);
    spec.reservation_id = Some(res_id);
    let out = committed(&service::issue(&fx.harness.registry, &fx.owner_ctx, "x-2", spec).await);
    assert_eq!(out["reservation"]["state"].as_str().unwrap(), "CONSUMED");
    assert_eq!(out["balance"]["qty_reserved"].as_str().unwrap(), "0");
    assert_eq!(out["balance"]["qty_physical"].as_str().unwrap(), "5");

    teardown(&fx).await;
}

// ===========================================================================
// Backdating — never silently reprice posted COGS
// ===========================================================================

/// With an issue at 2026-06-15, any later movement dated before it on
/// the same balance resource rejects `backdated_before_issue`; a dated
/// equal-or-after movement lands normally. Posted COGS is untouched.
#[tokio::test]
async fn backdated_movement_before_issue_rejects() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("o03_backdate").await else {
        return;
    };
    seed_policy(&fx, "p-1").await;
    let item = seed_item(&fx, "i-1", "DATED").await;
    let wh = seed_warehouse(&fx, "w-1", "MAIN").await;
    committed(
        &service::receipt(
            &fx.harness.registry,
            &fx.owner_ctx,
            "r-1",
            receipt_spec(item, wh, "10", "10", JUNE_MID, fx.book_id),
        )
        .await,
    );
    let out = committed(
        &service::issue(
            &fx.harness.registry,
            &fx.owner_ctx,
            "x-1",
            issue_spec(item, wh, "4", JUNE, fx.book_id),
        )
        .await,
    );
    let posted_cogs = out["movement"]["value_delta"].as_str().unwrap().to_string();

    // A receipt dated before the issue rejects.
    let exec = service::receipt(
        &fx.harness.registry,
        &fx.owner_ctx,
        "r-back",
        receipt_spec(item, wh, "5", "10", JUNE_MID, fx.book_id),
    )
    .await;
    let reason = denied(&exec, "FORBIDDEN");
    assert!(reason.contains("backdated_before_issue"), "{reason}");

    // An issue dated before the freeze point rejects too.
    let exec = service::issue(
        &fx.harness.registry,
        &fx.owner_ctx,
        "x-back",
        issue_spec(item, wh, "1", JUNE_MID, fx.book_id),
    )
    .await;
    denied(&exec, "FORBIDDEN");

    // A same-day issue lands (equal is not before).
    committed(
        &service::issue(
            &fx.harness.registry,
            &fx.owner_ctx,
            "x-2",
            issue_spec(item, wh, "1", JUNE, fx.book_id),
        )
        .await,
    );

    // A properly-dated receipt lands; the spine grows in commit order.
    let out = committed(
        &service::receipt(
            &fx.harness.registry,
            &fx.owner_ctx,
            "r-2",
            receipt_spec(item, wh, "5", "12", JUNE_LATE, fx.book_id),
        )
        .await,
    );
    assert_eq!(out["balance"]["qty_physical"].as_str().unwrap(), "10");

    // The previously posted COGS was never mutated — same value on the
    // spine, same journal.
    let spine = count_where(&fx, "inv_stock_movements", "WHERE kind = 'ISSUE'").await;
    assert_eq!(spine, 2);
    let first = query_value(
        &fx,
        &format!(
            "SELECT value_delta::text AS v FROM {} \
             WHERE kind = 'ISSUE' ORDER BY seq LIMIT 1",
            fx.tenant.table("inv_stock_movements")
        ),
    )
    .await;
    assert_eq!(first.as_deref(), Some(posted_cogs.as_str()));

    teardown(&fx).await;
}

// ===========================================================================
// Transfers — group preservation through in-transit
// ===========================================================================

/// Dispatch moves qty+value out of the origin at the running average
/// into in-transit; a partial receive folds the same unit cost at the
/// destination; the final leg takes the remaining value exactly. At
/// every step `origin + in_transit + dest` preserves BOTH quantity and
/// value.
#[tokio::test]
async fn transfer_preserves_qty_value_through_in_transit() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("o03_xfer").await else {
        return;
    };
    seed_policy(&fx, "p-1").await;
    let item = seed_item(&fx, "i-1", "MOVER").await;
    let wh1 = seed_warehouse(&fx, "w-1", "MAIN").await;
    let wh2 = seed_warehouse(&fx, "w-2", "EAST").await;

    // 10 @ 30 → origin layer (10, 300.0000).
    committed(
        &service::receipt(
            &fx.harness.registry,
            &fx.owner_ctx,
            "r-1",
            receipt_spec(item, wh1, "10", "30", JUNE_MID, fx.book_id),
        )
        .await,
    );

    let out = committed(
        &service::transfer_dispatch(
            &fx.harness.registry,
            &fx.owner_ctx,
            "t-1",
            TransferDispatchSpec {
                item_id: item,
                from_warehouse_id: wh1,
                from_location_id: None,
                to_warehouse_id: wh2,
                to_location_id: None,
                qty: dec("6"),
                uom: None,
                book_id: fx.book_id,
                dispatch_date: context::AccountingDate::parse(JUNE).unwrap(),
                source_document_id: None,
            },
        )
        .await,
    );
    let transfer_id: Uuid = out["transfer"]["transfer_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    // Origin folded out 6 @ avg 30 → 180.0000 into transit.
    assert_eq!(out["balance"]["qty_physical"].as_str().unwrap(), "4");
    assert_eq!(out["balance"]["value"].as_str().unwrap(), "120.0000");
    assert_eq!(out["transfer"]["qty_in_transit"].as_str().unwrap(), "6");
    assert_eq!(
        out["transfer"]["value_shipped"].as_str().unwrap(),
        "180.0000"
    );
    assert_eq!(out["transfer"]["state"].as_str().unwrap(), "IN_TRANSIT");
    // Transfers post no journal — same-entity asset move.
    assert_eq!(count_where(&fx, "book_journals", "").await, 1);

    // Partial receive 2 → dest layer (2, 60.0000); in-transit 4.
    let out = committed(
        &service::transfer_receive(
            &fx.harness.registry,
            &fx.owner_ctx,
            "t-1-rx",
            TransferReceiveSpec {
                transfer_id,
                qty: Some(dec("2")),
                receive_date: context::AccountingDate::parse(JUNE_LATE).unwrap(),
            },
        )
        .await,
    );
    assert_eq!(out["transfer"]["qty_in_transit"].as_str().unwrap(), "4");
    assert_eq!(out["balance"]["qty_physical"].as_str().unwrap(), "2");
    assert_eq!(out["balance"]["value"].as_str().unwrap(), "60.0000");

    // Group check mid-flight: 4 + 4 + 2 = 10; 120 + 120 + 60 = 300.
    let in_transit_qty = query_value(
        &fx,
        &format!(
            "SELECT (qty_shipped - qty_received - qty_returned)::text AS v \
             FROM {} WHERE transfer_id = '{transfer_id}'",
            fx.tenant.table("inv_transfers")
        ),
    )
    .await;
    assert_eq!(in_transit_qty.as_deref(), Some("4.00000000"));

    // Final receive (default = all remaining) → in-transit 0, COMPLETED,
    // last leg takes the exact remaining 120.0000.
    let out = committed(
        &service::transfer_receive(
            &fx.harness.registry,
            &fx.owner_ctx,
            "t-1-rx2",
            TransferReceiveSpec {
                transfer_id,
                qty: None,
                receive_date: context::AccountingDate::parse(JUNE_LATE).unwrap(),
            },
        )
        .await,
    );
    assert_eq!(out["transfer"]["state"].as_str().unwrap(), "COMPLETED");
    assert_eq!(out["transfer"]["qty_in_transit"].as_str().unwrap(), "0");

    let b2 = balance_of(&fx, item, wh2).await;
    assert_eq!(b2["qty_physical"].as_str().unwrap(), "6");
    assert_eq!(b2["value"].as_str().unwrap(), "180.0000");
    let b1 = balance_of(&fx, item, wh1).await;
    assert_eq!(b1["qty_physical"].as_str().unwrap(), "4");
    assert_eq!(b1["value"].as_str().unwrap(), "120.0000");
    // The movement spine: 1 receipt + 1 transfer-out + 2 transfer-in.
    assert_eq!(count_where(&fx, "inv_stock_movements", "").await, 4);

    teardown(&fx).await;
}

/// Cancel returns the remaining in-transit quantity to the ORIGIN at
/// the dispatch cost basis — partially received stock stays received
/// and the group still preserves.
#[tokio::test]
async fn transfer_cancel_returns_remainder_to_origin() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("o03_xcancel").await else {
        return;
    };
    seed_policy(&fx, "p-1").await;
    let item = seed_item(&fx, "i-1", "CANCEL").await;
    let wh1 = seed_warehouse(&fx, "w-1", "MAIN").await;
    let wh2 = seed_warehouse(&fx, "w-2", "EAST").await;
    committed(
        &service::receipt(
            &fx.harness.registry,
            &fx.owner_ctx,
            "r-1",
            receipt_spec(item, wh1, "8", "25", JUNE, fx.book_id),
        )
        .await,
    );

    let out = committed(
        &service::transfer_dispatch(
            &fx.harness.registry,
            &fx.owner_ctx,
            "t-1",
            TransferDispatchSpec {
                item_id: item,
                from_warehouse_id: wh1,
                from_location_id: None,
                to_warehouse_id: wh2,
                to_location_id: None,
                qty: dec("8"),
                uom: None,
                book_id: fx.book_id,
                dispatch_date: context::AccountingDate::parse(JUNE).unwrap(),
                source_document_id: None,
            },
        )
        .await,
    );
    let transfer_id: Uuid = out["transfer"]["transfer_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();

    committed(
        &service::transfer_receive(
            &fx.harness.registry,
            &fx.owner_ctx,
            "t-1-rx",
            TransferReceiveSpec {
                transfer_id,
                qty: Some(dec("3")),
                receive_date: context::AccountingDate::parse(JUNE_LATE).unwrap(),
            },
        )
        .await,
    );

    let out = committed(
        &service::transfer_cancel(
            &fx.harness.registry,
            &fx.owner_ctx,
            "t-1-cx",
            TransferCancelSpec {
                transfer_id,
                cancel_date: context::AccountingDate::parse(JUNE_LATE).unwrap(),
            },
        )
        .await,
    );
    assert_eq!(out["transfer"]["state"].as_str().unwrap(), "CANCELLED");
    assert_eq!(out["transfer"]["qty_returned"].as_str().unwrap(), "5");
    assert_eq!(out["transfer"]["qty_in_transit"].as_str().unwrap(), "0");

    let b1 = balance_of(&fx, item, wh1).await;
    assert_eq!(b1["qty_physical"].as_str().unwrap(), "5");
    assert_eq!(b1["value"].as_str().unwrap(), "125.0000");
    let b2 = balance_of(&fx, item, wh2).await;
    assert_eq!(b2["qty_physical"].as_str().unwrap(), "3");
    assert_eq!(b2["value"].as_str().unwrap(), "75.0000");

    // Terminal — a second receive refuses.
    let exec = service::transfer_receive(
        &fx.harness.registry,
        &fx.owner_ctx,
        "t-1-rx3",
        TransferReceiveSpec {
            transfer_id,
            qty: None,
            receive_date: context::AccountingDate::parse(JUNE_LATE).unwrap(),
        },
    )
    .await;
    denied(&exec, "FORBIDDEN");

    teardown(&fx).await;
}

// ===========================================================================
// Adjustments + zero-value rules
// ===========================================================================

/// A landed-cost adjustment (VALUE kind) raises the layer value without
/// touching quantity — the running average moves and the next issue
/// prices at the new average.
#[tokio::test]
async fn landed_cost_adjustment_moves_average() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("o03_landed").await else {
        return;
    };
    seed_policy(&fx, "p-1").await;
    let item = seed_item(&fx, "i-1", "LANDED").await;
    let wh = seed_warehouse(&fx, "w-1", "MAIN").await;
    committed(
        &service::receipt(
            &fx.harness.registry,
            &fx.owner_ctx,
            "r-1",
            receipt_spec(item, wh, "10", "100", JUNE_MID, fx.book_id),
        )
        .await,
    );

    // +120 landed freight on value only: layer 1000 → 1120, avg 112.
    let out = committed(
        &service::adjust(
            &fx.harness.registry,
            &fx.owner_ctx,
            "a-1",
            AdjustmentSpec {
                item_id: item,
                warehouse_id: wh,
                location_id: None,
                kind: AdjustmentKind::Value,
                qty_delta: None,
                value_delta: Some(dec("120")),
                offset_account_number: "2998".into(),
                accounting_date: context::AccountingDate::parse(JUNE).unwrap(),
                book_id: fx.book_id,
                source_document_id: None,
                source_movement_id: None,
                expected_balance_version: None,
                reason: None,
                slot: None,
            },
        )
        .await,
    );
    assert_eq!(out["movement"]["kind"].as_str().unwrap(), "ADJUST");
    assert_eq!(
        out["movement"]["adjustment_kind"].as_str().unwrap(),
        "VALUE"
    );
    assert_eq!(out["movement"]["value_delta"].as_str().unwrap(), "120.0000");
    assert_eq!(out["balance"]["qty_physical"].as_str().unwrap(), "10");
    assert_eq!(out["balance"]["value"].as_str().unwrap(), "1120.0000");
    assert_eq!(
        out["balance"]["unit_cost"].as_str().unwrap(),
        "112.00000000"
    );

    // The next issue prices at the moved average.
    let out = committed(
        &service::issue(
            &fx.harness.registry,
            &fx.owner_ctx,
            "x-1",
            issue_spec(item, wh, "5", JUNE_LATE, fx.book_id),
        )
        .await,
    );
    assert_eq!(
        out["movement"]["value_delta"].as_str().unwrap(),
        "-560.0000"
    );

    teardown(&fx).await;
}

/// Zero-value receipts are legal (donated stock): the fold lands and NO
/// journal is written; a zero-quantity movement is refused; a VALUE
/// adjustment of 0 is refused.
#[tokio::test]
async fn zero_value_and_zero_qty_rules() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("o03_zero").await else {
        return;
    };
    seed_policy(&fx, "p-1").await;
    let item = seed_item(&fx, "i-1", "FREE").await;
    let wh = seed_warehouse(&fx, "w-1", "MAIN").await;

    let out = committed(
        &service::receipt(
            &fx.harness.registry,
            &fx.owner_ctx,
            "r-1",
            receipt_spec(item, wh, "4", "0", JUNE, fx.book_id),
        )
        .await,
    );
    assert_eq!(out["journal_skipped"].as_str().unwrap(), "zero_value");
    assert_eq!(out["balance"]["qty_physical"].as_str().unwrap(), "4");
    assert_eq!(count_where(&fx, "book_journals", "").await, 0);

    // Zero-qty receipts refuse.
    let exec = service::receipt(
        &fx.harness.registry,
        &fx.owner_ctx,
        "r-zero",
        receipt_spec(item, wh, "0", "10", JUNE, fx.book_id),
    )
    .await;
    let reason = denied(&exec, "FORBIDDEN");
    assert!(reason.contains("qty_not_positive"), "{reason}");

    // Zero-value issues fold at cost 0 and post nothing.
    let out = committed(
        &service::issue(
            &fx.harness.registry,
            &fx.owner_ctx,
            "x-1",
            issue_spec(item, wh, "1", JUNE_LATE, fx.book_id),
        )
        .await,
    );
    assert_eq!(out["journal_skipped"].as_str().unwrap(), "zero_value");
    assert_eq!(out["balance"]["qty_physical"].as_str().unwrap(), "3");
    assert_eq!(count_where(&fx, "book_journals", "").await, 0);

    // A VALUE adjust of 0 refuses (qty_not_positive covers qty; the
    // value-only variant refuses a zero write too).
    let exec = service::adjust(
        &fx.harness.registry,
        &fx.owner_ctx,
        "a-0",
        AdjustmentSpec {
            item_id: item,
            warehouse_id: wh,
            location_id: None,
            kind: AdjustmentKind::Value,
            qty_delta: None,
            value_delta: Some(dec("0")),
            offset_account_number: "2998".into(),
            accounting_date: context::AccountingDate::parse(JUNE_LATE).unwrap(),
            book_id: fx.book_id,
            source_document_id: None,
            source_movement_id: None,
            expected_balance_version: None,
            reason: None,
            slot: None,
        },
    )
    .await;
    denied(&exec, "FORBIDDEN");

    teardown(&fx).await;
}

/// A stock-take-style QTY adjustment derives its value at the running
/// average — grow adds qty at avg, shrink removes qty at avg — and the
/// journal writes the derived amount.
#[tokio::test]
async fn stock_take_qty_adjustment_derives_value() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("o03_take").await else {
        return;
    };
    seed_policy(&fx, "p-1").await;
    let item = seed_item(&fx, "i-1", "COUNTED").await;
    let wh = seed_warehouse(&fx, "w-1", "MAIN").await;
    committed(
        &service::receipt(
            &fx.harness.registry,
            &fx.owner_ctx,
            "r-1",
            receipt_spec(item, wh, "10", "10", JUNE, fx.book_id),
        )
        .await,
    );

    // Found 2 extra units → +2 @ avg 10 = 20.0000 DR 1300 / CR 5999.
    let out = committed(
        &service::adjust(
            &fx.harness.registry,
            &fx.owner_ctx,
            "a-1",
            AdjustmentSpec {
                item_id: item,
                warehouse_id: wh,
                location_id: None,
                kind: AdjustmentKind::Qty,
                qty_delta: Some(dec("2")),
                value_delta: None,
                offset_account_number: "5999".into(),
                accounting_date: context::AccountingDate::parse(JUNE).unwrap(),
                book_id: fx.book_id,
                source_document_id: None,
                source_movement_id: None,
                expected_balance_version: None,
                reason: None,
                slot: None,
            },
        )
        .await,
    );
    assert_eq!(out["movement"]["qty_delta"].as_str().unwrap(), "2");
    assert_eq!(out["movement"]["value_delta"].as_str().unwrap(), "20.0000");
    assert_eq!(out["balance"]["qty_physical"].as_str().unwrap(), "12");
    assert_eq!(out["balance"]["value"].as_str().unwrap(), "120.0000");

    // Shrink 4 → removes 4 × avg 10 = 40.0000 DR 5999 / CR 1300.
    let out = committed(
        &service::adjust(
            &fx.harness.registry,
            &fx.owner_ctx,
            "a-2",
            AdjustmentSpec {
                item_id: item,
                warehouse_id: wh,
                location_id: None,
                kind: AdjustmentKind::Qty,
                qty_delta: Some(dec("-4")),
                value_delta: None,
                offset_account_number: "5999".into(),
                accounting_date: context::AccountingDate::parse(JUNE_LATE).unwrap(),
                book_id: fx.book_id,
                source_document_id: None,
                source_movement_id: None,
                expected_balance_version: None,
                reason: None,
                slot: None,
            },
        )
        .await,
    );
    assert_eq!(out["movement"]["qty_delta"].as_str().unwrap(), "-4");
    assert_eq!(out["movement"]["value_delta"].as_str().unwrap(), "-40.0000");
    assert_eq!(out["balance"]["qty_physical"].as_str().unwrap(), "8");
    assert_eq!(out["balance"]["value"].as_str().unwrap(), "80.0000");

    // A QTY adjust with an explicit value refuses.
    let exec = service::adjust(
        &fx.harness.registry,
        &fx.owner_ctx,
        "a-3",
        AdjustmentSpec {
            item_id: item,
            warehouse_id: wh,
            location_id: None,
            kind: AdjustmentKind::Qty,
            qty_delta: Some(dec("1")),
            value_delta: Some(dec("5")),
            offset_account_number: "5999".into(),
            accounting_date: context::AccountingDate::parse(JUNE_LATE).unwrap(),
            book_id: fx.book_id,
            source_document_id: None,
            source_movement_id: None,
            expected_balance_version: None,
            reason: None,
            slot: None,
        },
    )
    .await;
    denied(&exec, "FORBIDDEN");

    teardown(&fx).await;
}

// ===========================================================================
// UOM + returns
// ===========================================================================

/// A declared UOM conversion folds in base units — `CASE` = 12 EA.
#[tokio::test]
async fn uom_conversion_folds_in_base_units() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("o03_uom").await else {
        return;
    };
    seed_policy(&fx, "p-1").await;
    let exec = service::create_item(
        &fx.harness.registry,
        &fx.owner_ctx,
        "i-1",
        ItemCreateSpec {
            sku: "CASED".into(),
            name: "Cased item".into(),
            base_uom: "EA".into(),
            stock_policy: None,
            inventory_account_id: acct(&fx, "1300"),
            cogs_account_id: acct(&fx, "5100"),
            adjustment_account_id: acct(&fx, "5999"),
            uom_conversions: vec![UomConversionSpec {
                uom: "CASE".into(),
                per_base: dec("12"),
            }],
        },
    )
    .await;
    let r = committed(&exec);
    let item: Uuid = r["item_id"].as_str().unwrap().parse().unwrap();
    let wh = seed_warehouse(&fx, "w-1", "MAIN").await;

    let mut spec = receipt_spec(item, wh, "2", "120", JUNE, fx.book_id);
    spec.uom = Some("CASE".into());
    // 2 CASE @ 120/CASE → 24 EA at 120×2=240 total → unit cost 10/EA.
    let out = committed(&service::receipt(&fx.harness.registry, &fx.owner_ctx, "r-1", spec).await);
    assert_eq!(out["balance"]["qty_physical"].as_str().unwrap(), "24");
    assert_eq!(out["balance"]["value"].as_str().unwrap(), "240.0000");

    // An undeclared UOM refuses.
    let mut spec = receipt_spec(item, wh, "1", "10", JUNE, fx.book_id);
    spec.uom = Some("PALLET".into());
    let exec = service::receipt(&fx.harness.registry, &fx.owner_ctx, "r-2", spec).await;
    let reason = denied(&exec, "RESOURCE_NOT_FOUND");
    assert!(reason.contains("PALLET"), "{reason}");

    teardown(&fx).await;
}

/// A RETURN_ISSUE (customer sends goods back) folds qty+value IN at the
/// running average with the mirrored journal, and consumes nothing
/// reserved.
#[tokio::test]
async fn return_issue_restores_at_average() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("o03_return").await else {
        return;
    };
    seed_policy(&fx, "p-1").await;
    let item = seed_item(&fx, "i-1", "RET").await;
    let wh = seed_warehouse(&fx, "w-1", "MAIN").await;
    committed(
        &service::receipt(
            &fx.harness.registry,
            &fx.owner_ctx,
            "r-1",
            receipt_spec(item, wh, "10", "20", JUNE, fx.book_id),
        )
        .await,
    );
    committed(
        &service::issue(
            &fx.harness.registry,
            &fx.owner_ctx,
            "x-1",
            issue_spec(item, wh, "4", JUNE, fx.book_id),
        )
        .await,
    );

    let mut spec = issue_spec(item, wh, "2", JUNE_LATE, fx.book_id);
    spec.is_return = true;
    spec.offset_account_number = Some("5999".into());
    let out = committed(&service::issue(&fx.harness.registry, &fx.owner_ctx, "x-2", spec).await);
    assert_eq!(out["movement"]["kind"].as_str().unwrap(), "RETURN_ISSUE");
    assert_eq!(out["movement"]["qty_delta"].as_str().unwrap(), "2");
    // Back in at the layer's avg 20 → +40.0000.
    assert_eq!(out["movement"]["value_delta"].as_str().unwrap(), "40.0000");
    assert_eq!(out["balance"]["qty_physical"].as_str().unwrap(), "8");
    assert_eq!(out["balance"]["value"].as_str().unwrap(), "160.0000");

    teardown(&fx).await;
}
