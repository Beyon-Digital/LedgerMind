//! Shared proofs for inventory and order turnaround (roadmap Phase 6,
//! `.kiro/specs/inventory-orders/`), slice S1: stock setup. Included by BOTH
//! `tests/inventory_orders_db.rs` (any Postgres, no Docker; proptest drives
//! the generated scenarios) and `tests-container/tests/inventory_orders.rs`
//! (Docker suite, which enumerates the same scenario space exhaustively
//! because that crate has no proptest). Each case takes the registry plus one
//! freshly provisioned owner tenant and asserts through the public `core_lib`
//! API and the v2 read queries only.

#![allow(dead_code)]

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};

use core_lib::auth::TenantContext;
use core_lib::db::DbRegistry;
use core_lib::finance::authorization::ResolvedExecutionContext;
use core_lib::finance::commands::uow::Execution;
use core_lib::finance::commercial::master_data::service as md;
use core_lib::finance::commercial::master_data::types::{AccountRole, AccountRoleSpec};
use core_lib::finance::context::{self, AccountingDate};
use core_lib::finance::inventory::error::InventoryError;
use core_lib::finance::inventory::service;
use core_lib::finance::inventory::types::{
    CostingPolicySetSpec, ItemCreateSpec, LocationCreateSpec, ReceiptSpec, TransferCancelSpec,
    TransferDispatchSpec, TransferReceiveSpec, WarehouseCreateSpec, WarehouseDeactivateSpec,
};
use rust_decimal::Decimal;
use sea_orm::{
    ConnectionTrait, DatabaseBackend, DatabaseConnection, Statement, TransactionTrait, Value,
};
use serde_json::Value as Json;
use uuid::Uuid;

/// The migration under test, byte for byte.
const M1_SQL: &str = include_str!(
    "../../migrations/tenant_template/src/m20261120_000400_inventory_account_roles.sql"
);

/// A provisioned pool tenant: its schema, a `TenantContext` and a resolved
/// owner execution context (entity, primary book, owner scopes).
pub struct Tenant {
    pub schema: String,
    pub tctx: TenantContext,
    pub ctx: ResolvedExecutionContext,
}

const DAY: &str = "2026-06-15";
const UNIT_COST: i64 = 10;

fn day() -> AccountingDate {
    AccountingDate::parse(DAY).unwrap()
}

// ---------------------------------------------------------------------------
// plumbing
// ---------------------------------------------------------------------------

pub fn text(v: &str) -> Value {
    Value::String(Some(Box::new(v.to_string())))
}

fn none() -> Value {
    Value::String(None)
}

/// One connection pool per tenant schema, opened on first use. The scenarios
/// below run thousands of small reads; a fresh connection each time exhausts
/// the machine's ephemeral ports on a TCP database.
fn pools() -> &'static Mutex<HashMap<String, DatabaseConnection>> {
    static POOLS: OnceLock<Mutex<HashMap<String, DatabaseConnection>>> = OnceLock::new();
    POOLS.get_or_init(|| Mutex::new(HashMap::new()))
}

async fn connection(reg: &DbRegistry, t: &Tenant) -> DatabaseConnection {
    let cached = pools().lock().unwrap().get(&t.schema).cloned();
    if let Some(conn) = cached {
        return conn;
    }
    let conn = reg.dedicated_tenant_pool_connection().await.expect("conn");
    pools()
        .lock()
        .unwrap()
        .insert(t.schema.clone(), conn.clone());
    conn
}

async fn begin(reg: &DbRegistry, t: &Tenant) -> sea_orm::DatabaseTransaction {
    let conn = connection(reg, t).await;
    let tx = conn.begin().await.expect("begin");
    tx.execute_unprepared(&format!(
        "SET LOCAL search_path TO \"{}\", public",
        t.schema
    ))
    .await
    .expect("search_path");
    tx
}

pub async fn exec(reg: &DbRegistry, t: &Tenant, sql: &str) {
    let tx = begin(reg, t).await;
    tx.execute_unprepared(sql)
        .await
        .unwrap_or_else(|e| panic!("{sql}: {e}"));
    tx.commit().await.expect("commit");
}

/// Run `sql` and report whether the database refused it.
pub async fn exec_fails(reg: &DbRegistry, t: &Tenant, sql: &str) -> bool {
    let tx = begin(reg, t).await;
    let failed = tx.execute_unprepared(sql).await.is_err();
    tx.rollback().await.ok();
    failed
}

pub async fn scalar(reg: &DbRegistry, t: &Tenant, query: &str) -> String {
    let tx = begin(reg, t).await;
    let v = tx
        .query_one(Statement::from_string(
            DatabaseBackend::Postgres,
            format!("SELECT ({query})::text AS v"),
        ))
        .await
        .unwrap_or_else(|e| panic!("{query}: {e}"))
        .expect("row")
        .try_get::<Option<String>>("", "v")
        .expect("v")
        .unwrap_or_default();
    tx.rollback().await.ok();
    v
}

/// Run one of the v2 suite read queries inside the tenant's schema.
pub async fn read(reg: &DbRegistry, t: &Tenant, name: &str, params: Vec<Value>) -> Vec<Json> {
    let (_, sql, order) = core_lib::api::v2::suite::reads::all_queries()
        .into_iter()
        .find(|(n, _, _)| n == name)
        .unwrap_or_else(|| panic!("no query named {name}"));
    let tx = begin(reg, t).await;
    let wrapped = format!("SELECT to_jsonb(t)::text AS j FROM ({sql}) t ORDER BY {order}");
    let rows = tx
        .query_all(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            &wrapped,
            params,
        ))
        .await
        .unwrap_or_else(|e| panic!("{name}: {e}"));
    let out = rows
        .iter()
        .map(|r| serde_json::from_str(&r.try_get::<String>("", "j").unwrap()).unwrap())
        .collect();
    tx.rollback().await.ok();
    out
}

fn receipt_of(exec: &Result<Execution, InventoryError>) -> (&str, Option<&str>, Option<&str>) {
    // (state, error_code, error_reason)
    match exec {
        Ok(Execution::Committed { receipt, .. }) | Ok(Execution::Replay { receipt, .. }) => (
            receipt.state.as_str(),
            receipt.error_code.as_deref(),
            receipt.error_reason.as_deref(),
        ),
        Err(e) => ("ERR", Some(e.code()), Some(e.reason())),
    }
}

fn committed(exec: &Result<Execution, InventoryError>, what: &str) -> Json {
    match exec {
        Ok(Execution::Committed { receipt, .. }) | Ok(Execution::Replay { receipt, .. }) => {
            assert_eq!(receipt.state.as_str(), "SUCCEEDED", "{what}: {receipt:?}");
            receipt.result.clone().expect("result")
        }
        Err(e) => panic!("{what}: {e:?}"),
    }
}

/// The (code, reason) a command was refused with. The command kernel records
/// a domain reason behind a `command:` prefix; it is dropped here.
fn refusal(exec: &Result<Execution, InventoryError>, what: &str) -> (String, String) {
    let (state, code, reason) = receipt_of(exec);
    assert_ne!(state, "SUCCEEDED", "{what} should have been refused");
    (
        code.unwrap_or_default().to_string(),
        reason
            .unwrap_or_default()
            .trim_start_matches("command:")
            .to_string(),
    )
}

fn is_replay(exec: &Result<Execution, InventoryError>) -> bool {
    matches!(exec, Ok(Execution::Replay { .. }))
}

// ---------------------------------------------------------------------------
// the world: fiscal calendar, stock chart, costing policy, one item, a
// preloaded BASE warehouse, and another entity's warehouse in the same tenant
// ---------------------------------------------------------------------------

struct WarehouseModel {
    id: Uuid,
    code: String,
    active: bool,
    row_version: i64,
    locations: i64,
    physical: i64,
}

pub struct World {
    pub item: Uuid,
    pub book: Uuid,
    pub entity: Uuid,
    pub accts: HashMap<String, Uuid>,
    pub base: Uuid,
    pub foreign_entity: Uuid,
    pub foreign_warehouse: Uuid,
    counter: AtomicU32,
    models: Mutex<BTreeMap<String, WarehouseModel>>,
}

impl World {
    fn next(&self) -> u32 {
        self.counter.fetch_add(1, Ordering::SeqCst)
    }
}

fn dec(n: i64) -> Decimal {
    Decimal::from(n)
}

pub async fn world(reg: &DbRegistry, t: &Tenant, with_policy: bool) -> World {
    let book = t.ctx.book_id().expect("book");
    let entity = t.ctx.entity_id();
    // Calendar: June 2026 is open.
    let tx = begin(reg, t).await;
    let year = context::create_fiscal_year(
        &tx,
        &context::NewFiscalYear {
            book_id: book,
            code: "FY26".into(),
            start_date: AccountingDate::parse("2026-01-01").unwrap(),
            end_date: AccountingDate::parse("2027-01-01").unwrap(),
        },
    )
    .await
    .expect("fiscal year");
    context::create_fiscal_period(
        &tx,
        &context::NewFiscalPeriod {
            fiscal_year_id: year.id,
            book_id: book,
            seq: 6,
            name: "2026-06".into(),
            start_date: AccountingDate::parse("2026-06-01").unwrap(),
            end_date: AccountingDate::parse("2026-07-01").unwrap(),
        },
    )
    .await
    .expect("fiscal period");
    tx.commit().await.expect("calendar commit");
    // The stock chart. Account NAMES are deliberately the obvious ones: a
    // lookup that guessed by name would find them, a role lookup must not.
    exec(
        reg,
        t,
        "INSERT INTO chart_of_accounts \
         (account_number, account_name, account_type, current_balance, is_active) VALUES \
         ('1300','Inventory','ASSET',0,true), \
         ('2999','Goods received not invoiced','LIABILITY',0,true), \
         ('5100','Cost of goods sold','EXPENSE',0,true), \
         ('5999','Stock adjustments','EXPENSE',0,true)",
    )
    .await;
    let mut accts = HashMap::new();
    for n in ["1300", "2999", "5100", "5999"] {
        let id = scalar(
            reg,
            t,
            &format!("SELECT id FROM chart_of_accounts WHERE account_number = '{n}'"),
        )
        .await;
        accts.insert(n.to_string(), id.parse().unwrap());
    }
    if with_policy {
        let r = service::set_costing_policy(
            reg,
            &t.ctx,
            "w-policy",
            CostingPolicySetSpec {
                book_id: book,
                method: None,
                effective_from: AccountingDate::parse("2026-01-01").unwrap(),
            },
        )
        .await;
        assert_eq!(
            committed(&r, "policy")["method"].as_str(),
            Some("WEIGHTED_AVERAGE")
        );
    }
    let item = committed(
        &service::create_item(
            reg,
            &t.ctx,
            "w-item",
            ItemCreateSpec {
                sku: "WID-1".into(),
                name: "Widget".into(),
                base_uom: "EA".into(),
                stock_policy: None,
                inventory_account_id: accts["1300"],
                cogs_account_id: accts["5100"],
                adjustment_account_id: accts["5999"],
                uom_conversions: vec![],
            },
        )
        .await,
        "item",
    )["item_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let base = committed(
        &service::create_warehouse(
            reg,
            &t.ctx,
            "w-base",
            WarehouseCreateSpec {
                code: "BASE".into(),
                name: "Warehouse BASE".into(),
            },
        )
        .await,
        "base warehouse",
    )["warehouse_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    if with_policy {
        committed(
            &receive(reg, t, item, base, 100_000, book, "w-base-stock").await,
            "opening stock",
        );
    }
    // Another entity's warehouse and location, in the same tenant schema.
    let foreign_entity = Uuid::new_v4();
    let foreign_warehouse = Uuid::new_v4();
    // Ids are minted here, not by the database, so the seed runs on any
    // Postgres the suites use.
    let (warehouse_command, location_id, location_command) =
        (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
    exec(
        reg,
        t,
        &format!(
            "INSERT INTO inv_warehouses (warehouse_id, entity_id, code, name, created_command_id) \
             VALUES ('{foreign_warehouse}', '{foreign_entity}', 'OTHER', 'Other entity warehouse', '{warehouse_command}'); \
             INSERT INTO inv_locations (location_id, entity_id, warehouse_id, code, is_default, created_command_id) \
             VALUES ('{location_id}', '{foreign_entity}', '{foreign_warehouse}', 'MAIN', true, '{location_command}')"
        ),
    )
    .await;
    let mut models = BTreeMap::new();
    models.insert(
        "BASE".to_string(),
        WarehouseModel {
            id: base,
            code: "BASE".into(),
            active: true,
            row_version: 0,
            locations: 1,
            physical: if with_policy { 100_000 } else { 0 },
        },
    );
    World {
        item,
        book,
        entity,
        accts,
        base,
        foreign_entity,
        foreign_warehouse,
        counter: AtomicU32::new(1),
        models: Mutex::new(models),
    }
}

async fn receive(
    reg: &DbRegistry,
    t: &Tenant,
    item: Uuid,
    warehouse: Uuid,
    qty: i64,
    book: Uuid,
    key: &str,
) -> Result<Execution, InventoryError> {
    service::receipt(
        reg,
        &t.ctx,
        key,
        ReceiptSpec {
            item_id: item,
            warehouse_id: warehouse,
            location_id: None,
            qty: dec(qty),
            uom: None,
            unit_cost: dec(UNIT_COST),
            offset_account_number: "2999".into(),
            accounting_date: day(),
            book_id: book,
            source_document_id: None,
            source_line_id: None,
            is_return: false,
        },
    )
    .await
}

async fn dispatch(
    reg: &DbRegistry,
    t: &Tenant,
    w: &World,
    from: Uuid,
    to: Uuid,
    qty: i64,
    key: &str,
) -> Result<Execution, InventoryError> {
    service::transfer_dispatch(
        reg,
        &t.ctx,
        key,
        TransferDispatchSpec {
            item_id: w.item,
            from_warehouse_id: from,
            from_location_id: None,
            to_warehouse_id: to,
            to_location_id: None,
            qty: dec(qty),
            uom: None,
            book_id: w.book,
            dispatch_date: day(),
            source_document_id: None,
        },
    )
    .await
}

fn transfer_id(r: &Json) -> Uuid {
    r["transfer"]["transfer_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap()
}

async fn warehouse_state(reg: &DbRegistry, t: &Tenant, id: Uuid) -> (String, i64) {
    let lifecycle = scalar(
        reg,
        t,
        &format!("SELECT lifecycle FROM inv_warehouses WHERE warehouse_id = '{id}'"),
    )
    .await;
    let version = scalar(
        reg,
        t,
        &format!("SELECT row_version FROM inv_warehouses WHERE warehouse_id = '{id}'"),
    )
    .await
    .parse()
    .unwrap();
    (lifecycle, version)
}

// ---------------------------------------------------------------------------
// the reads
// ---------------------------------------------------------------------------

fn warehouse_params(
    entity: Uuid,
    lifecycle: Option<&str>,
    cursor: Option<(&str, &str)>,
    limit: i64,
) -> Vec<Value> {
    vec![
        text(&entity.to_string()),
        lifecycle.map(text).unwrap_or_else(none),
        cursor.map(|c| text(c.0)).unwrap_or_else(none),
        cursor.map(|c| text(c.1)).unwrap_or_else(none),
        Value::BigInt(Some(limit)),
    ]
}

async fn list_warehouses(reg: &DbRegistry, t: &Tenant, lifecycle: Option<&str>) -> Vec<Json> {
    read(
        reg,
        t,
        "list_warehouses",
        warehouse_params(t.ctx.entity_id(), lifecycle, None, 1000),
    )
    .await
}

/// Walk `list_warehouses` two rows at a time with the keyset cursor.
async fn list_warehouses_paged(reg: &DbRegistry, t: &Tenant) -> Vec<Json> {
    let mut all = Vec::new();
    let mut cursor: Option<(String, String)> = None;
    loop {
        let page = read(
            reg,
            t,
            "list_warehouses",
            warehouse_params(
                t.ctx.entity_id(),
                None,
                cursor.as_ref().map(|c| (c.0.as_str(), c.1.as_str())),
                2,
            ),
        )
        .await;
        if page.is_empty() {
            return all;
        }
        let last = page.last().unwrap();
        cursor = Some((
            last["code"].as_str().unwrap().to_string(),
            last["warehouse_id"].as_str().unwrap().to_string(),
        ));
        all.extend(page);
    }
}

async fn list_locations(reg: &DbRegistry, t: &Tenant, warehouse: Option<Uuid>) -> Vec<Json> {
    read(
        reg,
        t,
        "list_locations",
        vec![
            text(&t.ctx.entity_id().to_string()),
            warehouse.map(|w| text(&w.to_string())).unwrap_or_else(none),
            none(),
            none(),
            none(),
            none(),
            Value::BigInt(Some(1000)),
        ],
    )
    .await
}

fn money4(units: i64) -> String {
    format!("{}.0000", units * UNIT_COST)
}

// ---------------------------------------------------------------------------
// Property 1 — warehouse listing and deactivation (requirements 1.1, 1.2, 10.2)
// ---------------------------------------------------------------------------

/// One generated warehouse life: how much stock it received, what was sent
/// out and brought back, and what is still in transit.
#[derive(Clone, Debug)]
pub struct P1Scenario {
    pub received: u8,
    pub dispatch_out: u8,
    pub cancel_out: bool,
    pub dispatch_in: bool,
    pub receive_in: bool,
    pub extra_location: bool,
}

impl P1Scenario {
    /// Keep only the combinations that can happen (you cannot send more than
    /// you hold, cancel nothing, or receive what was never dispatched).
    pub fn normalised(&self) -> P1Scenario {
        let received = self.received.min(3);
        let dispatch_out = self.dispatch_out.min(received);
        P1Scenario {
            received,
            dispatch_out,
            cancel_out: self.cancel_out && dispatch_out > 0,
            dispatch_in: self.dispatch_in,
            receive_in: self.receive_in && self.dispatch_in,
            extra_location: self.extra_location,
        }
    }

    /// Every distinct normalised scenario, for suites that cannot generate.
    pub fn all() -> Vec<P1Scenario> {
        let mut seen = std::collections::BTreeSet::new();
        let mut out = Vec::new();
        for received in 0..=3u8 {
            for dispatch_out in 0..=3u8 {
                for bits in 0..16u8 {
                    let s = P1Scenario {
                        received,
                        dispatch_out,
                        cancel_out: bits & 1 != 0,
                        dispatch_in: bits & 2 != 0,
                        receive_in: bits & 4 != 0,
                        extra_location: bits & 8 != 0,
                    }
                    .normalised();
                    if seen.insert(format!("{s:?}")) {
                        out.push(s);
                    }
                }
            }
        }
        out
    }
}

/// Property 1: `list_warehouses` returns exactly the entity's warehouses, with
/// their location count and on-hand value; deactivation succeeds iff no balance
/// has quantity and no transfer from or to the warehouse is in transit; an
/// inactive warehouse refuses new movements.
///
/// Validates: Requirements 1.1, 1.2, 10.2.
pub async fn p1_case(reg: &DbRegistry, t: &Tenant, w: &World, sc: &P1Scenario) {
    let sc = sc.normalised();
    let n = w.next();
    let code = format!("W{n}");
    let id: Uuid = committed(
        &service::create_warehouse(
            reg,
            &t.ctx,
            &format!("p1-wh-{n}"),
            WarehouseCreateSpec {
                code: code.clone(),
                name: format!("Warehouse {code}"),
            },
        )
        .await,
        "create warehouse",
    )["warehouse_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let mut locations = 1;
    if sc.extra_location {
        committed(
            &service::create_location(
                reg,
                &t.ctx,
                &format!("p1-loc-{n}"),
                LocationCreateSpec {
                    warehouse_id: id,
                    code: "BIN1".into(),
                    is_default: None,
                },
            )
            .await,
            "create location",
        );
        locations = 2;
    }
    if sc.received > 0 {
        committed(
            &receive(
                reg,
                t,
                w.item,
                id,
                sc.received as i64,
                w.book,
                &format!("p1-rcv-{n}"),
            )
            .await,
            "receive",
        );
    }
    let mut physical = sc.received as i64;
    let mut in_transit = false;
    if sc.dispatch_out > 0 {
        let sent = committed(
            &dispatch(
                reg,
                t,
                w,
                id,
                w.base,
                sc.dispatch_out as i64,
                &format!("p1-out-{n}"),
            )
            .await,
            "dispatch out",
        );
        physical -= sc.dispatch_out as i64;
        if sc.cancel_out {
            committed(
                &service::transfer_cancel(
                    reg,
                    &t.ctx,
                    &format!("p1-cancel-{n}"),
                    TransferCancelSpec {
                        transfer_id: transfer_id(&sent),
                        cancel_date: day(),
                    },
                )
                .await,
                "cancel out",
            );
            physical += sc.dispatch_out as i64;
        } else {
            in_transit = true;
        }
    }
    if sc.dispatch_in {
        let back = committed(
            &dispatch(reg, t, w, w.base, id, 1, &format!("p1-in-{n}")).await,
            "dispatch in",
        );
        {
            let mut models = w.models.lock().unwrap();
            models.get_mut("BASE").unwrap().physical -= 1;
        }
        if sc.receive_in {
            committed(
                &service::transfer_receive(
                    reg,
                    &t.ctx,
                    &format!("p1-recv-{n}"),
                    TransferReceiveSpec {
                        transfer_id: transfer_id(&back),
                        qty: None,
                        receive_date: day(),
                    },
                )
                .await,
                "receive in",
            );
            physical += 1;
        } else {
            in_transit = true;
        }
    }
    w.models.lock().unwrap().insert(
        code.clone(),
        WarehouseModel {
            id,
            code: code.clone(),
            active: true,
            row_version: 0,
            locations,
            physical,
        },
    );
    assert_listing(reg, t, w).await;

    // The decision, from the final state only.
    let attempt = service::deactivate_warehouse(
        reg,
        &t.ctx,
        &format!("p1-deact-{n}"),
        WarehouseDeactivateSpec { warehouse_id: id },
    )
    .await;
    if physical > 0 {
        let (code_, reason) = refusal(&attempt, "deactivate with stock");
        assert_eq!(
            (code_.as_str(), reason.as_str()),
            ("FORBIDDEN", "warehouse_has_stock")
        );
    } else if in_transit {
        let (code_, reason) = refusal(&attempt, "deactivate with transit");
        assert_eq!(
            (code_.as_str(), reason.as_str()),
            ("FORBIDDEN", "warehouse_has_transit")
        );
    } else {
        let r = committed(&attempt, "deactivate");
        assert_eq!(r["lifecycle"], "INACTIVE");
        assert_eq!(r["row_version"], 1);
    }
    let deactivated = physical <= 0 && !in_transit;
    let (lifecycle, version) = warehouse_state(reg, t, id).await;
    if deactivated {
        assert_eq!((lifecycle.as_str(), version), ("INACTIVE", 1));
        w.models.lock().unwrap().get_mut(&code).unwrap().active = false;
        w.models.lock().unwrap().get_mut(&code).unwrap().row_version = 1;
        // An inactive warehouse refuses every new movement and location.
        let rcv = receive(reg, t, w.item, id, 1, w.book, &format!("p1-late-{n}")).await;
        let (c, r) = refusal(&rcv, "receipt into an inactive warehouse");
        assert!(
            c == "FORBIDDEN" && r.starts_with("warehouse_inactive:"),
            "{c} {r}"
        );
        let to_it = dispatch(reg, t, w, w.base, id, 1, &format!("p1-late-in-{n}")).await;
        let (c, r) = refusal(&to_it, "transfer into an inactive warehouse");
        assert!(
            c == "FORBIDDEN" && r.starts_with("warehouse_inactive:"),
            "{c} {r}"
        );
        let bin = service::create_location(
            reg,
            &t.ctx,
            &format!("p1-late-loc-{n}"),
            LocationCreateSpec {
                warehouse_id: id,
                code: "LATE".into(),
                is_default: None,
            },
        )
        .await;
        let (c, r) = refusal(&bin, "location in an inactive warehouse");
        assert!(
            c == "FORBIDDEN" && r.starts_with("warehouse_inactive:"),
            "{c} {r}"
        );
        // Terminal: a second deactivate is refused, and the first key replays.
        let again = service::deactivate_warehouse(
            reg,
            &t.ctx,
            &format!("p1-deact-again-{n}"),
            WarehouseDeactivateSpec { warehouse_id: id },
        )
        .await;
        let (c, r) = refusal(&again, "second deactivate");
        assert!(
            c == "FORBIDDEN" && r.starts_with("warehouse_inactive:"),
            "{c} {r}"
        );
        let replay = service::deactivate_warehouse(
            reg,
            &t.ctx,
            &format!("p1-deact-{n}"),
            WarehouseDeactivateSpec { warehouse_id: id },
        )
        .await;
        assert!(is_replay(&replay), "same key replays");
        assert_eq!(
            warehouse_state(reg, t, id).await,
            ("INACTIVE".to_string(), 1)
        );
    } else {
        assert_eq!(
            (lifecycle.as_str(), version),
            ("ACTIVE", 0),
            "a refusal changes nothing"
        );
    }
    assert_listing(reg, t, w).await;
    // Locations by warehouse: exactly this warehouse's, the default flagged.
    let locs = list_locations(reg, t, Some(id)).await;
    let mut codes: Vec<&str> = locs.iter().map(|l| l["code"].as_str().unwrap()).collect();
    codes.sort_unstable();
    let mut expected = vec!["MAIN"];
    if locations == 2 {
        expected.insert(0, "BIN1");
    }
    assert_eq!(codes, expected);
    assert!(locs
        .iter()
        .all(|l| l["warehouse_code"] == code.as_str() && l["is_default"] == (l["code"] == "MAIN")));
    if n.is_multiple_of(10) {
        let paged = list_warehouses_paged(reg, t).await;
        let full = list_warehouses(reg, t, None).await;
        assert_eq!(
            paged, full,
            "the keyset cursor walks the same rows in the same order"
        );
    }
}

/// Property 1, concurrency: a deactivation and a receipt racing on one empty
/// warehouse never leave stock in an inactive warehouse. Exactly one of them
/// wins: the receipt lands and the deactivation is refused for stock, or the
/// deactivation lands and the receipt is refused for the inactive warehouse.
///
/// Validates: Requirement 1.2.
pub async fn p1_deactivation_never_strands_stock(reg: &DbRegistry, t: &Tenant, w: &World) {
    for round in 0..20 {
        let n = w.next();
        let id: Uuid = committed(
            &service::create_warehouse(
                reg,
                &t.ctx,
                &format!("race-wh-{n}"),
                WarehouseCreateSpec {
                    code: format!("R{n}"),
                    name: format!("Race {round}"),
                },
            )
            .await,
            "create warehouse",
        )["warehouse_id"]
            .as_str()
            .unwrap()
            .parse()
            .unwrap();
        let (rcv_key, deact_key) = (format!("race-rcv-{n}"), format!("race-deact-{n}"));
        let (rcv, deact) = tokio::join!(
            receive(reg, t, w.item, id, 1, w.book, &rcv_key),
            service::deactivate_warehouse(
                reg,
                &t.ctx,
                &deact_key,
                WarehouseDeactivateSpec { warehouse_id: id },
            )
        );
        let received = receipt_of(&rcv).0 == "SUCCEEDED";
        let deactivated = receipt_of(&deact).0 == "SUCCEEDED";
        assert_ne!(
            received, deactivated,
            "round {round}: exactly one of receipt and deactivation wins"
        );
        let (lifecycle, _) = warehouse_state(reg, t, id).await;
        let stock = scalar(
            reg,
            t,
            &format!("SELECT COALESCE(SUM(qty_physical), 0) FROM inv_stock_balances WHERE warehouse_id = '{id}'"),
        )
        .await;
        if deactivated {
            assert_eq!((lifecycle.as_str(), stock.as_str()), ("INACTIVE", "0"));
            let (c, r) = refusal(&rcv, "receipt after deactivation");
            assert!(
                c == "FORBIDDEN" && r.starts_with("warehouse_inactive:"),
                "{c} {r}"
            );
        } else {
            assert_eq!(lifecycle, "ACTIVE");
            assert_eq!(stock.parse::<Decimal>().unwrap(), Decimal::ONE);
            let (c, r) = refusal(&deact, "deactivation after receipt");
            assert_eq!(
                (c.as_str(), r.as_str()),
                ("FORBIDDEN", "warehouse_has_stock")
            );
        }
    }
}

/// Creating a warehouse under the code of a deactivated one is refused, whether
/// or not the name matches, and the deactivated row stays exactly as it was; an
/// active warehouse still dedupes on the same code and name.
///
/// Validates: Requirement 1.2.
pub async fn p1_create_under_a_deactivated_code_is_refused(
    reg: &DbRegistry,
    t: &Tenant,
    w: &World,
) {
    let n = w.next();
    let code = format!("GONE{n}");
    let create = |key: String, name: &str| {
        let spec = WarehouseCreateSpec {
            code: code.to_lowercase(),
            name: name.to_string(),
        };
        async move { service::create_warehouse(reg, &t.ctx, &key, spec).await }
    };
    let made = committed(
        &create(format!("gone-a-{n}"), "Gone").await,
        "create warehouse",
    );
    let id: Uuid = made["warehouse_id"].as_str().unwrap().parse().unwrap();
    let again = committed(
        &create(format!("gone-b-{n}"), "Gone").await,
        "dedupe create",
    );
    assert_eq!(again["created"], false);
    assert_eq!(again["warehouse_id"], made["warehouse_id"]);

    let off = service::deactivate_warehouse(
        reg,
        &t.ctx,
        &format!("gone-off-{n}"),
        WarehouseDeactivateSpec { warehouse_id: id },
    )
    .await;
    assert_eq!(receipt_of(&off).0, "SUCCEEDED");
    let before = warehouse_state(reg, t, id).await;
    assert_eq!(before.0, "INACTIVE");

    for (key, name) in [("gone-c", "Gone"), ("gone-d", "Another name")] {
        let attempt = create(format!("{key}-{n}"), name).await;
        let (c, r) = refusal(&attempt, "create under a deactivated code");
        assert_eq!(
            (c.as_str(), r.as_str()),
            (
                "FORBIDDEN",
                format!("warehouse_code_inactive:{code}").as_str()
            )
        );
    }
    assert_eq!(warehouse_state(reg, t, id).await, before);
}

/// The read returns exactly this entity's warehouses, in code order, with the
/// modelled status, location count and on-hand value; the other entity's
/// warehouse never appears, by list or by location.
async fn assert_listing(reg: &DbRegistry, t: &Tenant, w: &World) {
    let rows = list_warehouses(reg, t, None).await;
    // (code, id, active, row_version, locations, physical): a snapshot, so
    // the lock is not held across the reads below.
    let models: Vec<(String, Uuid, bool, i64, i64, i64)> = w
        .models
        .lock()
        .unwrap()
        .values()
        .map(|m| {
            (
                m.code.clone(),
                m.id,
                m.active,
                m.row_version,
                m.locations,
                m.physical,
            )
        })
        .collect();
    let got: Vec<&str> = rows.iter().map(|r| r["code"].as_str().unwrap()).collect();
    let want: Vec<&str> = models.iter().map(|m| m.0.as_str()).collect();
    assert_eq!(got, want, "exactly the entity's warehouses, by code");
    for (row, (code, id, active, version, locations, physical)) in rows.iter().zip(&models) {
        assert_eq!(row["warehouse_id"], id.to_string());
        assert_eq!(
            row["lifecycle"],
            if *active { "ACTIVE" } else { "INACTIVE" }
        );
        assert_eq!(row["row_version"], *version);
        assert_eq!(row["location_count"], *locations);
        assert_eq!(row["on_hand_value"], money4(*physical), "{code}");
        assert_eq!(row["name"], format!("Warehouse {code}"));
    }
    assert!(
        !rows.iter().any(|r| r["code"] == "OTHER"),
        "another entity's warehouse is not listed"
    );
    let active = list_warehouses(reg, t, Some("ACTIVE")).await.len();
    let inactive = list_warehouses(reg, t, Some("INACTIVE")).await.len();
    assert_eq!(active + inactive, rows.len());
    assert_eq!(inactive, models.iter().filter(|m| !m.2).count());
    let every_location = list_locations(reg, t, None).await;
    assert!(
        !every_location
            .iter()
            .any(|l| l["warehouse_code"] == "OTHER"),
        "another entity's location is not listed"
    );
}

// ---------------------------------------------------------------------------
// Property 2 — role defaults never guess (requirements 1.3, 1.5)
// ---------------------------------------------------------------------------

const STOCK_ROLE_ACCOUNTS: [(AccountRole, &str); 4] = [
    (AccountRole::Inventory, "1300"),
    (AccountRole::Cogs, "5100"),
    (AccountRole::StockAdjustment, "5999"),
    (AccountRole::Grni, "2999"),
];

async fn defaults(reg: &DbRegistry, t: &Tenant, w: &World) -> Json {
    let tx = begin(reg, t).await;
    let v = core_lib::api::v2::suite::reads::stock_defaults_value(&tx, w.entity, w.book)
        .await
        .unwrap_or_else(|_| panic!("the stock_defaults read failed"));
    tx.rollback().await.ok();
    v
}

/// Property 2: for any subset of the four roles mapped, `stock_defaults`
/// returns the mapped accounts and `null` for the rest, and the costing policy
/// only once one is chosen.
///
/// Validates: Requirements 1.3, 1.5.
pub async fn p2_case(reg: &DbRegistry, t: &Tenant, w: &World, mask: u8) {
    let n = w.next();
    exec(
        reg,
        t,
        &format!(
            "DELETE FROM account_role_mappings WHERE book_id = '{}' \
             AND account_role IN ('INVENTORY','COGS','STOCK_ADJUSTMENT','GRNI')",
            w.book
        ),
    )
    .await;
    for (bit, (role, number)) in STOCK_ROLE_ACCOUNTS.iter().enumerate() {
        if mask & (1 << bit) != 0 {
            committed_md(
                &md::map_account_role(
                    reg,
                    &t.ctx,
                    &format!("p2-{n}-{}", role.as_str()),
                    AccountRoleSpec {
                        book_id: w.book,
                        account_role: *role,
                        account_id: w.accts[*number],
                        currency: None,
                        priority: None,
                    },
                )
                .await,
            );
        }
    }
    let out = defaults(reg, t, w).await;
    assert_eq!(out["book_id"], w.book.to_string());
    for (bit, (role, number)) in STOCK_ROLE_ACCOUNTS.iter().enumerate() {
        let got = &out["accounts"][role.as_str().to_lowercase()];
        if mask & (1 << bit) != 0 {
            assert_eq!(got["account_number"], *number, "{}", role.as_str());
            assert_eq!(got["account_id"], w.accts[*number].to_string());
            assert!(got["account_name"].is_string());
        } else {
            assert!(
                got.is_null(),
                "{} is unmapped, so it is null and never guessed from a name: {got}",
                role.as_str()
            );
        }
    }
    assert_eq!(out["accounts"].as_object().unwrap().len(), 4);
}

fn committed_md(
    r: &Result<Execution, core_lib::finance::commercial::master_data::MasterDataError>,
) {
    match r {
        Ok(Execution::Committed { receipt, .. }) | Ok(Execution::Replay { receipt, .. }) => {
            assert_eq!(receipt.state.as_str(), "SUCCEEDED", "{receipt:?}");
        }
        Err(e) => panic!("account role map: {e:?}"),
    }
}

/// With no costing policy chosen, `stock_defaults` reports none; once one is
/// set it reports the method, and the setup never invents one.
pub async fn p2_policy_is_reported_only_once_chosen(reg: &DbRegistry, t: &Tenant) {
    let w = world(reg, t, false).await;
    let before = defaults(reg, t, &w).await;
    assert!(before["costing_policy"].is_null(), "{before}");
    committed(
        &service::set_costing_policy(
            reg,
            &t.ctx,
            "p2-policy",
            CostingPolicySetSpec {
                book_id: w.book,
                method: Some("WEIGHTED_AVERAGE".into()),
                effective_from: AccountingDate::parse("2026-01-01").unwrap(),
            },
        )
        .await,
        "policy",
    );
    let after = defaults(reg, t, &w).await;
    assert_eq!(after["costing_policy"]["method"], "WEIGHTED_AVERAGE");
    assert_eq!(after["costing_policy"]["version"], 1);
    assert_eq!(after["costing_policy"]["effective_from"], "2026-01-01");
    // FIFO is not available yet; the chooser offers only what exists.
    let fifo = service::set_costing_policy(
        reg,
        &t.ctx,
        "p2-fifo",
        CostingPolicySetSpec {
            book_id: w.book,
            method: Some("FIFO".into()),
            effective_from: AccountingDate::parse("2026-01-01").unwrap(),
        },
    )
    .await;
    let (code, _) = refusal(&fifo, "FIFO");
    assert_eq!(code, "FEATURE_UNAVAILABLE");
}

/// Property 2, migration half: after M1 every one of the sixteen earlier roles
/// can still be mapped, the four new roles can be, an unknown role cannot, and
/// the FX and intercompany rows a tenant already holds survive the migration.
///
/// Validates: Requirements 1.5.
pub async fn p2_migration_keeps_every_existing_mapping(reg: &DbRegistry, t: &Tenant) {
    let w = world(reg, t, false).await;
    const PREVIOUS: [&str; 16] = [
        "AR_CONTROL",
        "AP_CONTROL",
        "CUSTOMER_ADVANCE",
        "VENDOR_ADVANCE",
        "REVENUE_DEFAULT",
        "EXPENSE_DEFAULT",
        "TAX_PAYABLE",
        "TAX_RECEIVABLE",
        "BANK_FEES",
        "SUSPENSE",
        "FX_GAIN_REALIZED",
        "FX_LOSS_REALIZED",
        "FX_UNREALIZED_GAIN",
        "FX_UNREALIZED_LOSS",
        "INTERCOMPANY_DUE_FROM",
        "INTERCOMPANY_DUE_TO",
    ];
    let list = PREVIOUS
        .iter()
        .map(|r| format!("'{r}'"))
        .collect::<Vec<_>>()
        .join(",");
    // Put the tenant back in the state before M1: the named check holds the
    // sixteen earlier values and nothing else.
    exec(
        reg,
        t,
        &format!(
            "ALTER TABLE account_role_mappings DROP CONSTRAINT account_role_mappings_role_check; \
             ALTER TABLE account_role_mappings ADD CONSTRAINT account_role_mappings_role_check \
             CHECK (account_role IN ({list}))"
        ),
    )
    .await;
    let insert = |role: &str, account: &str| {
        format!(
            "INSERT INTO account_role_mappings \
             (account_role_mapping_id, entity_id, book_id, account_role, account_id) \
             VALUES ('{}', '{}', '{}', '{role}', '{account}')",
            Uuid::new_v4(),
            w.entity,
            w.book
        )
    };
    for (i, role) in PREVIOUS.iter().enumerate() {
        let account = ["1300", "2999", "5100", "5999"][i % 4];
        exec(reg, t, &insert(role, &w.accts[account].to_string())).await;
    }
    assert!(
        exec_fails(reg, t, &insert("INVENTORY", &w.accts["1300"].to_string())).await,
        "before M1 the new roles are refused by the database"
    );
    let snapshot =
        "SELECT string_agg(account_role || ':' || account_id::text, ',' ORDER BY account_role) \
                    FROM account_role_mappings";
    let before = scalar(reg, t, snapshot).await;
    assert_eq!(before.split(',').count(), 16);

    exec(reg, t, M1_SQL).await;

    assert_eq!(
        scalar(reg, t, snapshot).await,
        before,
        "every existing mapping, FX and intercompany included, survives"
    );
    for (role, number) in STOCK_ROLE_ACCOUNTS {
        exec(reg, t, &insert(role.as_str(), &w.accts[number].to_string())).await;
    }
    assert!(
        exec_fails(reg, t, &insert("NOT_A_ROLE", &w.accts["1300"].to_string())).await,
        "the vocabulary is still closed"
    );
    assert_eq!(
        scalar(reg, t, "SELECT count(*) FROM account_role_mappings").await,
        "20"
    );
    // The constraint is the one named check (not two), and a second run is a no-op.
    exec(reg, t, M1_SQL).await;
    assert_eq!(
        scalar(
            reg,
            t,
            "SELECT count(*) FROM pg_constraint WHERE conrelid = 'account_role_mappings'::regclass \
             AND contype = 'c' AND pg_get_constraintdef(oid) ILIKE '%AR_CONTROL%'"
        )
        .await,
        "1"
    );
    assert_eq!(
        scalar(reg, t, snapshot).await.split(',').count(),
        20,
        "the second run changed nothing"
    );
    // The four new roles round-trip through the role-map command and the enum.
    for (role, _) in STOCK_ROLE_ACCOUNTS {
        assert_eq!(AccountRole::parse(role.as_str()), Some(role));
    }
}

// ---------------------------------------------------------------------------
// Property 25 (deactivate part) — a foreign id is refused like an unknown one
// ---------------------------------------------------------------------------

async fn snapshot_warehouses(reg: &DbRegistry, t: &Tenant) -> String {
    scalar(
        reg,
        t,
        "SELECT string_agg(warehouse_id::text || ':' || lifecycle || ':' || row_version::text, ',' \
         ORDER BY warehouse_id) FROM inv_warehouses",
    )
    .await
}

/// Property 25, deactivate part: `inventory.warehouse.deactivate` given a
/// warehouse id from another entity of the same tenant is refused
/// `RESOURCE_NOT_FOUND` exactly as for a random id, and writes no warehouse
/// row.
///
/// Validates: Requirement 10.4.
pub async fn p25_case(reg: &DbRegistry, t: &Tenant, w: &World, random: Uuid) {
    let n = w.next();
    let before = snapshot_warehouses(reg, t).await;
    let unknown = service::deactivate_warehouse(
        reg,
        &t.ctx,
        &format!("p25-unknown-{n}"),
        WarehouseDeactivateSpec {
            warehouse_id: random,
        },
    )
    .await;
    let foreign = service::deactivate_warehouse(
        reg,
        &t.ctx,
        &format!("p25-foreign-{n}"),
        WarehouseDeactivateSpec {
            warehouse_id: w.foreign_warehouse,
        },
    )
    .await;
    let (uc, ur) = refusal(&unknown, "unknown warehouse");
    let (fc, fr) = refusal(&foreign, "foreign warehouse");
    assert_eq!(uc, "RESOURCE_NOT_FOUND");
    assert_eq!(fc, uc, "the same refusal code");
    assert_eq!(
        fr.replace(&w.foreign_warehouse.to_string(), "ID"),
        ur.replace(&random.to_string(), "ID"),
        "the same refusal wording, so no existence oracle across entities"
    );
    assert_eq!(
        snapshot_warehouses(reg, t).await,
        before,
        "nothing was written"
    );
    assert_eq!(
        warehouse_state(reg, t, w.foreign_warehouse).await,
        ("ACTIVE".to_string(), 0)
    );
}
