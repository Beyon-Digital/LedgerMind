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
    AdjustmentKind, AdjustmentSpec, CostingPolicySetSpec, ItemCreateSpec, LocationCreateSpec,
    ReceiptSpec, ReserveSpec, TransferCancelSpec, TransferDispatchSpec, TransferReceiveSpec,
    WarehouseCreateSpec, WarehouseDeactivateSpec,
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

// ---------------------------------------------------------------------------
// Property 3 — a count applies only to the stock it saw (requirement 2.2)
// ---------------------------------------------------------------------------

/// What happens to the balance between the moment a person reads it and the
/// moment their count is submitted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum P3Change {
    /// Nothing: the count was computed from the current balance.
    Nothing,
    /// Another receipt lands.
    Receipt,
    /// Some stock is earmarked for a demand.
    Reserve,
    /// A value-only correction is posted.
    Revalue,
    /// One unit is written off.
    WriteOff,
}

impl P3Change {
    pub const ALL: [P3Change; 5] = [
        P3Change::Nothing,
        P3Change::Receipt,
        P3Change::Reserve,
        P3Change::Revalue,
        P3Change::WriteOff,
    ];

    pub fn from_index(i: u8) -> P3Change {
        Self::ALL[(i as usize) % Self::ALL.len()]
    }
}

/// One generated count: the quantity on hand when it was read, the signed
/// difference the person counted, and what changed before it was submitted.
#[derive(Clone, Debug)]
pub struct P3Scenario {
    pub seen: u8,
    pub delta: i8,
    pub change: P3Change,
}

impl P3Scenario {
    /// Keep only counts that can happen: the counted quantity is never
    /// negative, a count that agrees with the balance posts nothing so it is
    /// not a count, and a change needs stock to act on.
    pub fn normalised(&self) -> P3Scenario {
        let seen = self.seen.min(3);
        let mut delta = self.delta.clamp(-3, 3);
        if i16::from(seen) + i16::from(delta) < 0 {
            delta = -(seen as i8);
        }
        if delta == 0 {
            delta = 1;
        }
        let change = match self.change {
            P3Change::Reserve | P3Change::Revalue | P3Change::WriteOff if seen == 0 => {
                P3Change::Receipt
            }
            other => other,
        };
        P3Scenario {
            seen,
            delta,
            change,
        }
    }

    /// Every distinct normalised scenario, for suites that cannot generate.
    pub fn all() -> Vec<P3Scenario> {
        let mut seen = std::collections::BTreeSet::new();
        let mut out = Vec::new();
        for on_hand in 0..=3u8 {
            for delta in -3..=3i8 {
                for change in P3Change::ALL {
                    let s = P3Scenario {
                        seen: on_hand,
                        delta,
                        change,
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

async fn new_warehouse(reg: &DbRegistry, t: &Tenant, w: &World, label: &str) -> Uuid {
    let n = w.next();
    committed(
        &service::create_warehouse(
            reg,
            &t.ctx,
            &format!("{label}-wh-{n}"),
            WarehouseCreateSpec {
                code: format!("{label}{n}").to_uppercase(),
                name: format!("Warehouse {label}{n}"),
            },
        )
        .await,
        "create warehouse",
    )["warehouse_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap()
}

/// (quantity, value, row_version) of the item's balance in a warehouse, as
/// text; a balance that does not exist yet reads as `0:0:0`, which is the
/// version a count of an empty shelf carries.
async fn balance_state(reg: &DbRegistry, t: &Tenant, item: Uuid, warehouse: Uuid) -> String {
    scalar(
        reg,
        t,
        &format!(
            "SELECT COALESCE((SELECT qty_physical::text || ':' || value::text || ':' || row_version::text \
               FROM inv_stock_balances WHERE item_id = '{item}' AND warehouse_id = '{warehouse}'), '0:0:0')"
        ),
    )
    .await
}

fn version_of(state: &str) -> i64 {
    state.rsplit(':').next().unwrap().parse().unwrap()
}

async fn movement_count(reg: &DbRegistry, t: &Tenant, warehouse: Uuid) -> i64 {
    scalar(
        reg,
        t,
        &format!("SELECT count(*) FROM inv_stock_movements WHERE warehouse_id = '{warehouse}'"),
    )
    .await
    .parse()
    .unwrap()
}

async fn journal_count(reg: &DbRegistry, t: &Tenant) -> i64 {
    scalar(reg, t, "SELECT count(*) FROM book_journals")
        .await
        .parse()
        .unwrap()
}

fn count_spec(
    w: &World,
    warehouse: Uuid,
    kind: AdjustmentKind,
    qty: Option<i64>,
    value: Option<&str>,
    expected: Option<i64>,
) -> AdjustmentSpec {
    AdjustmentSpec {
        item_id: w.item,
        warehouse_id: warehouse,
        location_id: None,
        kind,
        qty_delta: qty.map(dec),
        value_delta: value.map(|v| v.parse().unwrap()),
        offset_account_number: "5999".into(),
        accounting_date: day(),
        book_id: w.book,
        source_document_id: None,
        source_movement_id: None,
        expected_balance_version: expected,
        reason: None,
    }
}

/// Property 3: a count carries the version of the balance it was computed
/// from. It is applied when the balance has not moved, and refused
/// `stale_count` (writing no movement and no journal) when anything changed
/// the balance first, whatever that change was; recounting against the
/// current version then applies.
///
/// Validates: Requirement 2.2.
pub async fn p3_case(reg: &DbRegistry, t: &Tenant, w: &World, sc: &P3Scenario) {
    let sc = sc.normalised();
    let n = w.next();
    let wh = new_warehouse(reg, t, w, "p3").await;
    if sc.seen > 0 {
        committed(
            &receive(
                reg,
                t,
                w.item,
                wh,
                sc.seen as i64,
                w.book,
                &format!("p3-rcv-{n}"),
            )
            .await,
            "opening stock",
        );
    }
    let read = balance_state(reg, t, w.item, wh).await;
    let seen_version = version_of(&read);
    let target = sc.seen as i64 + sc.delta as i64;

    match sc.change {
        P3Change::Nothing => {}
        P3Change::Receipt => {
            committed(
                &receive(reg, t, w.item, wh, 1, w.book, &format!("p3-chg-{n}")).await,
                "another receipt",
            );
        }
        P3Change::Reserve => {
            committed(
                &service::reserve(
                    reg,
                    &t.ctx,
                    &format!("p3-chg-{n}"),
                    ReserveSpec {
                        item_id: w.item,
                        warehouse_id: wh,
                        location_id: None,
                        qty: dec(1),
                        uom: None,
                        source_document_id: None,
                        expires_on: None,
                    },
                )
                .await,
                "a reservation",
            );
        }
        P3Change::Revalue => {
            committed(
                &service::adjust(
                    reg,
                    &t.ctx,
                    &format!("p3-chg-{n}"),
                    count_spec(w, wh, AdjustmentKind::Value, None, Some("5"), None),
                )
                .await,
                "a revaluation",
            );
        }
        P3Change::WriteOff => {
            committed(
                &service::adjust(
                    reg,
                    &t.ctx,
                    &format!("p3-chg-{n}"),
                    count_spec(w, wh, AdjustmentKind::Qty, Some(-1), None, None),
                )
                .await,
                "a write-off",
            );
        }
    }

    let before = balance_state(reg, t, w.item, wh).await;
    let (movements_before, journals_before) = (
        movement_count(reg, t, wh).await,
        journal_count(reg, t).await,
    );
    let key = format!("p3-count-{n}");
    let count = service::adjust(
        reg,
        &t.ctx,
        &key,
        count_spec(
            w,
            wh,
            AdjustmentKind::Qty,
            Some(sc.delta as i64),
            None,
            Some(seen_version),
        ),
    )
    .await;

    if sc.change == P3Change::Nothing {
        let out = committed(&count, "a count of the stock it saw");
        assert_eq!(out["movement"]["kind"].as_str(), Some("ADJUST"));
        assert_eq!(out["movement"]["adjustment_kind"].as_str(), Some("QTY"));
        let after = balance_state(reg, t, w.item, wh).await;
        assert_eq!(
            after.split(':').next().unwrap().parse::<Decimal>().unwrap(),
            dec(target),
            "the shelf now holds what was counted"
        );
        assert_eq!(version_of(&after), seen_version + 1);
        assert_eq!(movement_count(reg, t, wh).await, movements_before + 1);
        // The same submission again is a replay, not a second adjustment.
        let again = service::adjust(
            reg,
            &t.ctx,
            &key,
            count_spec(
                w,
                wh,
                AdjustmentKind::Qty,
                Some(sc.delta as i64),
                None,
                Some(seen_version),
            ),
        )
        .await;
        assert!(is_replay(&again));
        assert_eq!(balance_state(reg, t, w.item, wh).await, after);
        assert_eq!(movement_count(reg, t, wh).await, movements_before + 1);
    } else {
        let (code, reason) = refusal(&count, "a count of stock that moved");
        assert_eq!(code, "VERSION_CONFLICT");
        assert!(
            reason.starts_with("stale_count:"),
            "the reason names the rule: {reason}"
        );
        assert_eq!(
            balance_state(reg, t, w.item, wh).await,
            before,
            "the balance is untouched"
        );
        assert_eq!(movement_count(reg, t, wh).await, movements_before);
        assert_eq!(journal_count(reg, t).await, journals_before);
        // Counting again against what is there now applies.
        let current = balance_state(reg, t, w.item, wh).await;
        let on_hand: Decimal = current.split(':').next().unwrap().parse().unwrap();
        let redo = Decimal::from(target) - on_hand;
        let reserved = if sc.change == P3Change::Reserve { 1 } else { 0 };
        if !redo.is_zero() && target < reserved {
            // Counting away stock that is earmarked is refused in words, and
            // leaves the balance as it was.
            let recount = service::adjust(
                reg,
                &t.ctx,
                &format!("p3-recount-{n}"),
                AdjustmentSpec {
                    qty_delta: Some(redo),
                    ..count_spec(
                        w,
                        wh,
                        AdjustmentKind::Qty,
                        None,
                        None,
                        Some(version_of(&current)),
                    )
                },
            )
            .await;
            let (code, reason) = refusal(&recount, "a count below the reserved quantity");
            assert_eq!(code, "INSUFFICIENT_RESIDUAL");
            assert!(reason.starts_with("insufficient_available:"), "{reason}");
            assert_eq!(balance_state(reg, t, w.item, wh).await, current);
        } else if !redo.is_zero() {
            let recount = service::adjust(
                reg,
                &t.ctx,
                &format!("p3-recount-{n}"),
                AdjustmentSpec {
                    qty_delta: Some(redo),
                    ..count_spec(
                        w,
                        wh,
                        AdjustmentKind::Qty,
                        None,
                        None,
                        Some(version_of(&current)),
                    )
                },
            )
            .await;
            committed(&recount, "a recount of the current stock");
            assert_eq!(
                balance_state(reg, t, w.item, wh)
                    .await
                    .split(':')
                    .next()
                    .unwrap()
                    .parse::<Decimal>()
                    .unwrap(),
                dec(target)
            );
        }
    }
}

/// Property 3, the other side: an adjustment that carries no version (a
/// write-off or a landed-cost correction) is unconditional, and a version the
/// balance has never had is refused like a stale one.
///
/// Validates: Requirement 2.2.
pub async fn p3_a_version_is_only_checked_when_given(reg: &DbRegistry, t: &Tenant, w: &World) {
    let n = w.next();
    let wh = new_warehouse(reg, t, w, "p3u").await;
    committed(
        &receive(reg, t, w.item, wh, 3, w.book, &format!("p3u-rcv-{n}")).await,
        "opening stock",
    );
    committed(
        &receive(reg, t, w.item, wh, 1, w.book, &format!("p3u-rcv2-{n}")).await,
        "a second receipt",
    );
    let current = version_of(&balance_state(reg, t, w.item, wh).await);
    let future = service::adjust(
        reg,
        &t.ctx,
        &format!("p3u-future-{n}"),
        count_spec(
            w,
            wh,
            AdjustmentKind::Qty,
            Some(-1),
            None,
            Some(current + 5),
        ),
    )
    .await;
    let (code, reason) = refusal(&future, "a version the balance never had");
    assert_eq!(code, "VERSION_CONFLICT");
    assert!(reason.starts_with("stale_count:"), "{reason}");
    committed(
        &service::adjust(
            reg,
            &t.ctx,
            &format!("p3u-plain-{n}"),
            count_spec(w, wh, AdjustmentKind::Qty, Some(-1), None, None),
        )
        .await,
        "a write-off with no version",
    );
    let after = balance_state(reg, t, w.item, wh).await;
    assert_eq!(
        after.split(':').next().unwrap().parse::<Decimal>().unwrap(),
        dec(3),
        "the unversioned write-off applied"
    );
}

// ---------------------------------------------------------------------------
// The reason a write-off or revaluation carries (requirement 2.3)
// ---------------------------------------------------------------------------

/// A reason is written into the journal's description, trimmed; an empty,
/// over-long or control-character reason is refused before anything is
/// written.
///
/// Validates: Requirement 2.3.
pub async fn s2_adjustment_reason_is_written_to_the_journal(
    reg: &DbRegistry,
    t: &Tenant,
    w: &World,
) {
    let n = w.next();
    let wh = new_warehouse(reg, t, w, "rsn").await;
    committed(
        &receive(reg, t, w.item, wh, 4, w.book, &format!("rsn-rcv-{n}")).await,
        "opening stock",
    );
    let with_reason = |reason: &str, qty: i64| AdjustmentSpec {
        reason: Some(reason.to_string()),
        ..count_spec(w, wh, AdjustmentKind::Qty, Some(qty), None, None)
    };
    committed(
        &service::adjust(
            reg,
            &t.ctx,
            &format!("rsn-ok-{n}"),
            with_reason("  Water damage in transit  ", -1),
        )
        .await,
        "a write-off with a reason",
    );
    let description = scalar(
        reg,
        t,
        &format!(
            "SELECT j.description FROM book_journals j \
             JOIN inv_stock_movements m ON m.journal_id = j.id \
             WHERE m.warehouse_id = '{wh}' ORDER BY m.seq DESC LIMIT 1"
        ),
    )
    .await;
    assert!(
        description.ends_with(": Water damage in transit"),
        "the reason explains the entry: {description}"
    );
    let before = balance_state(reg, t, w.item, wh).await;
    for (label, reason, expected) in [
        ("empty", "   ".to_string(), "reason_empty"),
        ("too long", "x".repeat(201), "reason_too_long"),
        (
            "control character",
            "bad\nreason".to_string(),
            "reason_invalid",
        ),
    ] {
        let refused = service::adjust(
            reg,
            &t.ctx,
            &format!("rsn-{label}-{n}"),
            with_reason(&reason, -1),
        )
        .await;
        let (_, why) = refusal(&refused, label);
        assert_eq!(why, expected, "{label}");
    }
    assert_eq!(balance_state(reg, t, w.item, wh).await, before);
}

// ---------------------------------------------------------------------------
// S3: purchase order reads (procurement/list_pos, list_po_lines, list_receipts)
// ---------------------------------------------------------------------------

fn limit(n: i64) -> Value {
    Value::BigInt(Some(n))
}

fn ids_of(rows: &[Json], key: &str) -> Vec<String> {
    rows.iter()
        .map(|r| r[key].as_str().unwrap_or_default().to_string())
        .collect()
}

/// `list_pos` parameters: entity, lifecycle, vendor, order, text, cursor
/// (created_at, po_id), limit.
fn pos_params(
    entity: Uuid,
    filters: [Option<&str>; 4],
    cursor: Option<(&str, &str)>,
) -> Vec<Value> {
    let opt = |s: Option<&str>| s.map_or_else(none, text);
    let mut params = vec![text(&entity.to_string())];
    params.extend(filters.iter().map(|f| opt(*f)));
    params.push(cursor.map_or_else(none, |c| text(c.0)));
    params.push(cursor.map_or_else(none, |c| text(c.1)));
    params.push(limit(50));
    params
}

/// `list_receipts` parameters: entity, order, from, to, kind, cursor
/// (doc_date, receipt_id), limit.
fn receipts_params(
    entity: Uuid,
    filters: [Option<&str>; 4],
    cursor: Option<(&str, &str)>,
) -> Vec<Value> {
    pos_params(entity, filters, cursor)
}

/// Seed rows for the purchase order reads. Everything is inserted directly so
/// each state the reads describe (part received, returned, cancelled, stocked)
/// exists without driving the commands that S4 adds.
struct PoSeed {
    vendor: Uuid,
    foreign_vendor: Uuid,
    po_a: Uuid,
    po_b: Uuid,
    po_x: Uuid,
    po_foreign: Uuid,
    receipt_stocked: Uuid,
    receipt_unstocked: Uuid,
    receipt_return: Uuid,
    receipt_foreign: Uuid,
    line_goods_stock: Uuid,
}

async fn seed_purchase_orders(reg: &DbRegistry, t: &Tenant, w: &World) -> PoSeed {
    let id = Uuid::new_v4;
    let (vendor, foreign_vendor, other) = (id(), id(), id());
    let (po_a, po_b, po_x, po_foreign) = (id(), id(), id(), id());
    let (r1, r2, r3, r_foreign) = (id(), id(), id(), id());
    let (cat_stock, cat_plain, cat_foreign) = (id(), id(), id());
    let (l1, l2, l3, l4, l5, lb, lx, lf) = (id(), id(), id(), id(), id(), id(), id(), id());
    let cmd = id();
    let entity = w.entity;
    let freight = w.accts["5999"];
    exec(
        reg,
        t,
        &format!(
            "INSERT INTO legal_entity_profile (entity_id, display_name, legal_name, functional_currency) \
             VALUES ('{other}', 'Other', 'Other Ltd', 'EUR'); \
             INSERT INTO parties (party_id, entity_id, display_name, party_kind, created_command_id, created_by_kind, created_by_id) VALUES \
             ('{vendor}', '{entity}', 'Acme Supplies', 'ORGANIZATION', '{cmd}', 'USER', '{cmd}'), \
             ('{foreign_vendor}', '{other}', 'Their Vendor', 'ORGANIZATION', '{cmd}', 'USER', '{cmd}'); \
             INSERT INTO party_roles (party_role_id, entity_id, party_id, role, opened_command_id) VALUES \
             ('{}', '{entity}', '{vendor}', 'VENDOR', '{cmd}'), \
             ('{}', '{other}', '{foreign_vendor}', 'VENDOR', '{cmd}'); \
             INSERT INTO catalog_items (catalog_item_id, entity_id, sku, label, inv_item_id) VALUES \
             ('{cat_stock}', '{entity}', 'WID-1', 'Widget', '{}'), \
             ('{cat_plain}', '{entity}', 'CBL-1', 'Cable', NULL), \
             ('{cat_foreign}', '{other}', 'FOR-1', 'Their item', NULL)",
            id(),
            id(),
            w.item
        ),
    )
    .await;
    exec(
        reg,
        t,
        &format!(
            "INSERT INTO proc_purchase_orders \
               (po_id, entity_id, party_id, po_ref, po_ref_norm, currency, committed_total, lifecycle, created_command_id, created_at) VALUES \
             ('{po_a}', '{entity}', '{vendor}', 'PO-A', 'PO-A', 'EUR', 239.4568, 'PARTIALLY_RECEIVED', '{cmd}', '2026-06-10T10:00:00Z'), \
             ('{po_b}', '{entity}', '{vendor}', 'PO-B', 'PO-B', 'EUR', 1.0000, 'DRAFT', '{cmd}', '2026-06-12T10:00:00Z'), \
             ('{po_x}', '{entity}', '{foreign_vendor}', NULL, NULL, 'EUR', 5.0000, 'SUBMITTED', '{cmd}', '2026-06-11T10:00:00Z'), \
             ('{po_foreign}', '{other}', '{foreign_vendor}', 'PO-F', 'PO-F', 'EUR', 9.0000, 'APPROVED', '{cmd}', '2026-06-13T10:00:00Z'); \
             INSERT INTO proc_po_lines \
               (po_line_id, entity_id, po_id, seq, line_kind, description, catalog_item_id, uom_code, ordered_qty, unit_price, \
                extended_amount, received_qty, returned_qty, billed_qty, billed_value, cancelled_qty, receivable_ceiling, account_id) VALUES \
             ('{l1}', '{entity}', '{po_a}', 1, 'GOODS', 'Widgets', '{cat_stock}', 'EA', 10, 12.34567891, 123.4568, 10, 0, 0, 0, 0, 10, NULL), \
             ('{l2}', '{entity}', '{po_a}', 2, 'GOODS', 'Cable', '{cat_plain}', 'M', 5.5, 2, 11.0000, 2, 0, 0, 0, 0, 5.5, '{freight}'), \
             ('{l3}', '{entity}', '{po_a}', 3, 'SERVICE', 'Installation', NULL, NULL, 1, 100, 100.0000, 1, 0, 1, 100.0000, 0, 1, '{freight}'), \
             ('{l4}', '{entity}', '{po_a}', 4, 'GOODS', 'Returned goods', NULL, NULL, 3, 1, 3.0000, 3, 3, 0, 0, 0, 3, NULL), \
             ('{l5}', '{entity}', '{po_a}', 5, 'GOODS', 'Cancelled goods', NULL, NULL, 2, 1, 2.0000, 0, 0, 0, 0, 2, 2, NULL), \
             ('{lb}', '{entity}', '{po_b}', 1, 'GOODS', 'Draft line', NULL, NULL, 1, 1, 1.0000, 0, 0, 0, 0, 0, 1, NULL), \
             ('{lx}', '{entity}', '{po_x}', 1, 'GOODS', 'Foreign item line', '{cat_foreign}', NULL, 1, 5, 5.0000, 0, 0, 0, 0, 0, 1, NULL), \
             ('{lf}', '{other}', '{po_foreign}', 1, 'GOODS', 'Their line', '{cat_foreign}', NULL, 9, 1, 9.0000, 0, 0, 0, 0, 0, 9, NULL)"
        ),
    )
    .await;
    exec(
        reg,
        t,
        &format!(
            "INSERT INTO proc_receipts \
               (receipt_id, entity_id, po_id, doc_kind, receipt_ref, ref_norm, doc_date, recorded_by_id, recorded_by_kind, lifecycle, created_command_id) VALUES \
             ('{r1}', '{entity}', '{po_a}', 'RECEIPT', 'GRN-1', 'GRN-1', '2026-06-15', '{cmd}', 'USER', 'POSTED', '{cmd}'), \
             ('{r2}', '{entity}', '{po_a}', 'RECEIPT', 'GRN-2', 'GRN-2', '2026-06-20', '{cmd}', 'USER', 'POSTED', '{cmd}'), \
             ('{r3}', '{entity}', '{po_a}', 'RETURN', 'RET-1', 'RET-1', '2026-06-25', '{cmd}', 'USER', 'POSTED', '{cmd}'), \
             ('{r_foreign}', '{other}', '{po_foreign}', 'RECEIPT', 'GRN-F', 'GRN-F', '2026-06-16', '{cmd}', 'USER', 'POSTED', '{cmd}'); \
             INSERT INTO proc_receipt_lines \
               (receipt_line_id, entity_id, receipt_id, po_line_id, seq, kind, quantity, unit_price, value_amount) VALUES \
             ('{}', '{entity}', '{r1}', '{l1}', 1, 'GOODS_RECEIPT', 10, 12.34567891, 123.4568), \
             ('{}', '{entity}', '{r2}', '{l2}', 1, 'GOODS_RECEIPT', 2, 2, 4.0000), \
             ('{}', '{entity}', '{r2}', '{l3}', 2, 'SERVICE_ACCEPTANCE', 1, 100, 100.0000), \
             ('{}', '{entity}', '{r3}', '{l4}', 1, 'GOODS_RETURN', 3, 1, 3.0000), \
             ('{}', '{other}', '{r_foreign}', '{lf}', 1, 'GOODS_RECEIPT', 9, 1, 9.0000); \
             INSERT INTO inv_source_documents (source_document_id, entity_id, kind, external_ref, created_command_id) VALUES \
             ('{}', '{entity}', 'PURCHASE_RECEIPT', 'proc-receipt:{r1}', '{cmd}'), \
             ('{}', '{other}', 'PURCHASE_RECEIPT', 'proc-receipt:{r2}', '{cmd}')",
            id(),
            id(),
            id(),
            id(),
            id(),
            id(),
            id()
        ),
    )
    .await;
    PoSeed {
        vendor,
        foreign_vendor,
        po_a,
        po_b,
        po_x,
        po_foreign,
        receipt_stocked: r1,
        receipt_unstocked: r2,
        receipt_return: r3,
        receipt_foreign: r_foreign,
        line_goods_stock: l1,
    }
}

/// The three purchase order reads return only the caller's entity, name the
/// vendor and the item, count progress in lines, keep exact quantities, and say
/// whether a receipt has been put into stock.
pub async fn s3_purchase_order_reads_are_entity_scoped_and_report_progress(
    reg: &DbRegistry,
    t: &Tenant,
    w: &World,
) {
    let s = seed_purchase_orders(reg, t, w).await;
    let entity = w.entity;
    let (a, b, x) = (s.po_a.to_string(), s.po_b.to_string(), s.po_x.to_string());

    // list_pos: newest first, only this entity's orders.
    let all = read(reg, t, "list_pos", pos_params(entity, [None; 4], None)).await;
    assert_eq!(ids_of(&all, "po_id"), [b.clone(), x.clone(), a.clone()]);
    assert!(
        !ids_of(&all, "po_id").contains(&s.po_foreign.to_string()),
        "another entity's order is never listed"
    );
    let row = |po: &str| all.iter().find(|r| r["po_id"] == po).unwrap().clone();
    let (ra, rb, rx) = (row(&a), row(&b), row(&x));
    assert_eq!(ra["vendor_name"], "Acme Supplies");
    assert_eq!(ra["committed_total"], "239.4568");
    assert_eq!(ra["lifecycle"], "PARTIALLY_RECEIVED");
    assert_eq!(ra["po_ref"], "PO-A");
    assert_eq!(ra["currency"], "EUR");
    // Progress is in lines: 5 lines, 2 received (a goods line and a service
    // line), 1 billed. The fully returned line and the fully cancelled line
    // count as neither received nor billed.
    assert_eq!(ra["line_count"], 5);
    assert_eq!(ra["lines_received"], 2);
    assert_eq!(ra["lines_billed"], 1);
    assert_eq!(
        (rb["line_count"].as_i64(), rb["lines_received"].as_i64()),
        (Some(1), Some(0))
    );
    assert!(
        rx["vendor_name"].is_null(),
        "a vendor of another entity shows no name"
    );

    // Filters.
    let draft = read(
        reg,
        t,
        "list_pos",
        pos_params(entity, [Some("DRAFT"), None, None, None], None),
    )
    .await;
    assert_eq!(ids_of(&draft, "po_id"), vec![b.clone()]);
    let by_vendor = read(
        reg,
        t,
        "list_pos",
        pos_params(
            entity,
            [None, Some(&s.vendor.to_string()), None, None],
            None,
        ),
    )
    .await;
    assert_eq!(ids_of(&by_vendor, "po_id"), [b.clone(), a.clone()]);
    let one = read(
        reg,
        t,
        "list_pos",
        pos_params(entity, [None, None, Some(&a), None], None),
    )
    .await;
    assert_eq!(ids_of(&one, "po_id"), vec![a.clone()]);
    for needle in ["%po-b%", "%acme%"] {
        let found = read(
            reg,
            t,
            "list_pos",
            pos_params(entity, [None, None, None, Some(needle)], None),
        )
        .await;
        assert!(
            ids_of(&found, "po_id").contains(&b),
            "text search finds the order by reference or vendor: {needle}"
        );
    }
    let foreign_by_id = read(
        reg,
        t,
        "list_pos",
        pos_params(
            entity,
            [None, None, Some(&s.po_foreign.to_string()), None],
            None,
        ),
    )
    .await;
    assert!(
        foreign_by_id.is_empty(),
        "asking for another entity's order by id finds nothing"
    );
    let foreign_vendor = read(
        reg,
        t,
        "list_pos",
        pos_params(
            entity,
            [None, Some(&s.foreign_vendor.to_string()), None, None],
            None,
        ),
    )
    .await;
    assert_eq!(
        ids_of(&foreign_vendor, "po_id"),
        vec![x.clone()],
        "the order's own entity decides, not the vendor's"
    );

    // Keyset: the cursor is the last row's (created_at, po_id).
    let first = &all[0];
    let after_first = read(
        reg,
        t,
        "list_pos",
        pos_params(
            entity,
            [None; 4],
            Some((
                first["created_at"].as_str().unwrap(),
                first["po_id"].as_str().unwrap(),
            )),
        ),
    )
    .await;
    assert_eq!(ids_of(&after_first, "po_id"), [x.clone(), a.clone()]);

    // list_po_lines: exact quantities and prices, names, stock link.
    let lines_of = |po: Uuid| {
        vec![
            text(&entity.to_string()),
            text(&po.to_string()),
            none(),
            limit(200),
        ]
    };
    let lines = read(reg, t, "list_po_lines", lines_of(s.po_a)).await;
    assert_eq!(
        lines
            .iter()
            .map(|l| l["seq"].as_i64().unwrap())
            .collect::<Vec<_>>(),
        [1, 2, 3, 4, 5]
    );
    let l1 = &lines[0];
    assert_eq!(l1["po_line_id"], s.line_goods_stock.to_string());
    assert_eq!(l1["item_name"], "Widget");
    assert_eq!(l1["item_sku"], "WID-1");
    assert_eq!(l1["stock_linked"], true);
    assert_eq!(l1["ordered_qty"], "10");
    assert_eq!(
        l1["unit_price"], "12.34567891",
        "a unit price keeps all eight places"
    );
    assert_eq!(l1["extended_amount"], "123.4568");
    assert_eq!(l1["received_qty"], "10");
    assert_eq!(l1["outstanding"], "0");
    assert!(l1["account_id"].is_null());
    let l2 = &lines[1];
    assert_eq!(l2["stock_linked"], false);
    assert_eq!(l2["ordered_qty"], "5.5");
    assert_eq!(l2["outstanding"], "3.5");
    assert_eq!(l2["account_number"], "5999");
    assert_eq!(l2["account_name"], "Stock adjustments");
    let l3 = &lines[2];
    assert_eq!(l3["line_kind"], "SERVICE");
    assert_eq!(l3["billed_qty"], "1");
    assert_eq!(l3["billed_value"], "100.0000");
    assert!(l3["item_name"].is_null() && l3["stock_linked"] == false);
    let l4 = &lines[3];
    assert_eq!(l4["net_received"], "0");
    assert_eq!(l4["returned_qty"], "3");
    assert_eq!(l4["outstanding"], "3");
    let l5 = &lines[4];
    assert_eq!(l5["cancelled_qty"], "2");
    assert_eq!(l5["outstanding"], "0");
    let item_of_other_entity = read(reg, t, "list_po_lines", lines_of(s.po_x)).await;
    assert!(
        item_of_other_entity[0]["item_name"].is_null(),
        "an item of another entity is not named"
    );
    assert!(
        read(reg, t, "list_po_lines", lines_of(s.po_foreign))
            .await
            .is_empty(),
        "another entity's order has no lines here, like an unknown one"
    );
    assert!(read(reg, t, "list_po_lines", lines_of(Uuid::new_v4()))
        .await
        .is_empty());

    // list_receipts: newest document first, stocked only where a
    // PURCHASE_RECEIPT source document exists in this entity.
    let receipts = read(
        reg,
        t,
        "list_receipts",
        receipts_params(entity, [None; 4], None),
    )
    .await;
    assert_eq!(
        ids_of(&receipts, "receipt_id"),
        [
            s.receipt_return.to_string(),
            s.receipt_unstocked.to_string(),
            s.receipt_stocked.to_string()
        ]
    );
    assert!(
        !ids_of(&receipts, "receipt_id").contains(&s.receipt_foreign.to_string()),
        "another entity's receipt is never listed"
    );
    let rec = |id: Uuid| {
        receipts
            .iter()
            .find(|r| r["receipt_id"] == id.to_string())
            .unwrap()
            .clone()
    };
    let stocked = rec(s.receipt_stocked);
    assert_eq!(stocked["stocked"], true);
    assert_eq!(stocked["total_value"], "123.4568");
    assert_eq!(stocked["line_count"], 1);
    assert_eq!(stocked["receipt_ref"], "GRN-1");
    assert_eq!(stocked["doc_kind"], "RECEIPT");
    assert_eq!(stocked["vendor_name"], "Acme Supplies");
    assert_eq!(stocked["po_ref"], "PO-A");
    let unstocked = rec(s.receipt_unstocked);
    assert_eq!(
        unstocked["stocked"], false,
        "another entity's source document with the same reference does not count"
    );
    assert_eq!(unstocked["total_value"], "104.0000");
    assert_eq!(unstocked["line_count"], 2);
    assert_eq!(
        (
            stocked["goods_line_count"].as_i64(),
            unstocked["goods_line_count"].as_i64()
        ),
        (Some(1), Some(1)),
        "one goods line each; the service acceptance line is not goods"
    );
    assert_eq!(rec(s.receipt_return)["doc_kind"], "RETURN");
    assert_eq!(rec(s.receipt_return)["stocked"], false);
    assert_eq!(
        rec(s.receipt_return)["goods_line_count"],
        0,
        "a return is not a receipt of goods"
    );

    // Filters: one order, a date range, a document kind, and the keyset.
    let by_po = read(
        reg,
        t,
        "list_receipts",
        receipts_params(entity, [Some(&a), None, None, None], None),
    )
    .await;
    assert_eq!(by_po.len(), 3);
    let none_for_b = read(
        reg,
        t,
        "list_receipts",
        receipts_params(entity, [Some(&b), None, None, None], None),
    )
    .await;
    assert!(none_for_b.is_empty());
    let june_20_on = read(
        reg,
        t,
        "list_receipts",
        receipts_params(entity, [None, Some("2026-06-20"), None, None], None),
    )
    .await;
    assert_eq!(june_20_on.len(), 2);
    let up_to_15 = read(
        reg,
        t,
        "list_receipts",
        receipts_params(entity, [None, None, Some("2026-06-15"), None], None),
    )
    .await;
    assert_eq!(
        ids_of(&up_to_15, "receipt_id"),
        [s.receipt_stocked.to_string()]
    );
    let returns = read(
        reg,
        t,
        "list_receipts",
        receipts_params(entity, [None, None, None, Some("RETURN")], None),
    )
    .await;
    assert_eq!(
        ids_of(&returns, "receipt_id"),
        [s.receipt_return.to_string()]
    );
    let after = read(
        reg,
        t,
        "list_receipts",
        receipts_params(
            entity,
            [None; 4],
            Some((
                receipts[0]["doc_date"].as_str().unwrap(),
                receipts[0]["receipt_id"].as_str().unwrap(),
            )),
        ),
    )
    .await;
    assert_eq!(
        ids_of(&after, "receipt_id"),
        [
            s.receipt_unstocked.to_string(),
            s.receipt_stocked.to_string()
        ]
    );

    // Nothing leaks the other way: the foreign entity sees only its own.
    let theirs = read(
        reg,
        t,
        "list_pos",
        pos_params(other_entity_of(reg, t, &s).await, [None; 4], None),
    )
    .await;
    assert_eq!(ids_of(&theirs, "po_id"), [s.po_foreign.to_string()]);
}

async fn other_entity_of(reg: &DbRegistry, t: &Tenant, s: &PoSeed) -> Uuid {
    scalar(
        reg,
        t,
        &format!(
            "SELECT entity_id FROM proc_purchase_orders WHERE po_id = '{}'",
            s.po_foreign
        ),
    )
    .await
    .parse()
    .unwrap()
}

/// Replace the trailing row limit of a read's parameters, so a test can page
/// with a small page size (the handler asks for one row more than the page).
fn with_page_size(mut params: Vec<Value>, page: i64) -> Vec<Value> {
    *params.last_mut().expect("a limit parameter") = limit(page + 1);
    params
}

/// Follow a paged read's keyset cursor with `page` rows a page, returning the
/// ids of every row reached in order and the ids of the first page.
async fn page_through(
    reg: &DbRegistry,
    t: &Tenant,
    query: &str,
    params_at: impl Fn(Option<(&str, &str)>) -> Vec<Value>,
    keys: [&str; 2],
    page: usize,
) -> (Vec<String>, Vec<String>) {
    let mut seen: Vec<String> = Vec::new();
    let mut first_page: Vec<String> = Vec::new();
    let mut cursor: Option<(String, String)> = None;
    loop {
        let params = with_page_size(
            params_at(cursor.as_ref().map(|c| (c.0.as_str(), c.1.as_str()))),
            page as i64,
        );
        let mut rows = read(reg, t, query, params).await;
        let more = rows.len() > page;
        rows.truncate(page);
        let ids = ids_of(&rows, keys[1]);
        if first_page.is_empty() {
            first_page.clone_from(&ids);
        }
        seen.extend(ids);
        let last = rows
            .last()
            .expect("a page is never empty while rows remain");
        cursor = Some((
            last[keys[0]].as_str().unwrap().to_string(),
            last[keys[1]].as_str().unwrap().to_string(),
        ));
        if !more {
            return (seen, first_page);
        }
    }
}

/// A page of the purchase order reads is the newest rows, not whichever rows
/// the table happened to yield first: with more rows than the page holds, the
/// first page is the newest, and following the cursor reaches every row once.
pub async fn s3_paged_purchase_reads_start_at_the_newest_rows(
    reg: &DbRegistry,
    t: &Tenant,
    w: &World,
) {
    let s = seed_purchase_orders(reg, t, w).await;
    let (entity, id) = (w.entity, Uuid::new_v4);
    let cmd = id();

    // Six later orders, inserted oldest first so a scan returns the oldest first.
    let extra: Vec<Uuid> = (0..6).map(|_| id()).collect();
    let values = extra
        .iter()
        .enumerate()
        .map(|(i, po)| {
            format!(
                "('{po}', '{entity}', '{}', 'PO-N{i}', 'PO-N{i}', 'EUR', 1.0000, 'DRAFT', '{cmd}', '2026-07-0{}T10:00:00Z')",
                s.vendor,
                i + 1
            )
        })
        .collect::<Vec<_>>()
        .join(", ");
    exec(
        reg,
        t,
        &format!(
            "INSERT INTO proc_purchase_orders \
               (po_id, entity_id, party_id, po_ref, po_ref_norm, currency, committed_total, lifecycle, created_command_id, created_at) \
             VALUES {values}"
        ),
    )
    .await;
    let newest_orders: Vec<String> = extra
        .iter()
        .rev()
        .chain([&s.po_b, &s.po_x, &s.po_a])
        .map(Uuid::to_string)
        .collect();
    let (seen, first_page) = page_through(
        reg,
        t,
        "list_pos",
        |c| pos_params(entity, [None; 4], c),
        ["created_at", "po_id"],
        4,
    )
    .await;
    assert_eq!(
        first_page,
        newest_orders[..4],
        "the first page of orders is the four newest"
    );
    assert_eq!(
        seen, newest_orders,
        "paging reaches every order once, newest first"
    );

    // Receipts: five later documents on one order, inserted oldest first.
    let receipts: Vec<Uuid> = (0..5).map(|_| id()).collect();
    let values = receipts
        .iter()
        .enumerate()
        .map(|(i, r)| {
            format!(
                "('{r}', '{entity}', '{}', 'RECEIPT', 'GRN-N{i}', 'GRN-N{i}', '2026-07-0{}', '{cmd}', 'USER', 'POSTED', '{cmd}')",
                s.po_b,
                i + 1
            )
        })
        .collect::<Vec<_>>()
        .join(", ");
    exec(
        reg,
        t,
        &format!(
            "INSERT INTO proc_receipts \
               (receipt_id, entity_id, po_id, doc_kind, receipt_ref, ref_norm, doc_date, recorded_by_id, recorded_by_kind, lifecycle, created_command_id) \
             VALUES {values}"
        ),
    )
    .await;
    let newest_receipts: Vec<String> = receipts
        .iter()
        .rev()
        .chain([&s.receipt_return, &s.receipt_unstocked, &s.receipt_stocked])
        .map(Uuid::to_string)
        .collect();
    let (seen, first_page) = page_through(
        reg,
        t,
        "list_receipts",
        |c| receipts_params(entity, [None; 4], c),
        ["doc_date", "receipt_id"],
        3,
    )
    .await;
    assert_eq!(
        first_page,
        newest_receipts[..3],
        "the first page of receipts is the three newest"
    );
    assert_eq!(
        seen, newest_receipts,
        "paging reaches every receipt once, newest first"
    );

    // Lines: inserted last line first, an order's first lines still come first.
    let po = extra[0];
    let values = (1..=6)
        .rev()
        .map(|seq| {
            format!(
                "('{}', '{entity}', '{po}', {seq}, 'GOODS', 'Line {seq}', NULL, NULL, 1, 1, 1.0000, 0, 0, 0, 0, 0, 1, NULL)",
                id()
            )
        })
        .collect::<Vec<_>>()
        .join(", ");
    exec(
        reg,
        t,
        &format!(
            "INSERT INTO proc_po_lines \
               (po_line_id, entity_id, po_id, seq, line_kind, description, catalog_item_id, uom_code, ordered_qty, unit_price, \
                extended_amount, received_qty, returned_qty, billed_qty, billed_value, cancelled_qty, receivable_ceiling, account_id) \
             VALUES {values}"
        ),
    )
    .await;
    let seqs = |lines: &[Json]| {
        lines
            .iter()
            .map(|l| l["seq"].as_i64().unwrap())
            .collect::<Vec<_>>()
    };
    let lines_after = |after: Option<&str>| {
        vec![
            text(&entity.to_string()),
            text(&po.to_string()),
            after.map_or_else(none, text),
            limit(3),
        ]
    };
    let first = read(reg, t, "list_po_lines", lines_after(None)).await;
    assert_eq!(seqs(&first), [1, 2, 3], "a page of lines starts at line 1");
    let rest = read(reg, t, "list_po_lines", lines_after(Some("3"))).await;
    assert_eq!(seqs(&rest), [4, 5, 6]);
}
