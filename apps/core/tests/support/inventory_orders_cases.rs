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
use core_lib::finance::commercial::documents::service as docs;
use core_lib::finance::commercial::documents::types as dty;
use core_lib::finance::commercial::documents::DocumentError;
use core_lib::finance::commercial::master_data::service as md;
use core_lib::finance::commercial::master_data::types::{AccountRole, AccountRoleSpec};
use core_lib::finance::context::{self, AccountingDate};
use core_lib::finance::inventory::error::InventoryError;
use core_lib::finance::inventory::service;
use core_lib::finance::inventory::types::{
    AdjustmentKind, AdjustmentSpec, CostingPolicySetSpec, ItemCreateSpec, LocationCreateSpec,
    ReceiptSpec, ReserveSpec, TransferCancelSpec, TransferDispatchSpec, TransferReceiveSpec,
    UomConversionSpec, WarehouseCreateSpec, WarehouseDeactivateSpec,
};
use core_lib::finance::payables::service as payables;
use core_lib::finance::payables::types as pty;
use core_lib::finance::payables::PayableError;
use core_lib::finance::procurement::matching::service as match_service;
use core_lib::finance::procurement::matching::types as mty;
use core_lib::finance::procurement::matching::types::{StockReceiveLineSpec, StockReceiveSpec};
use core_lib::finance::procurement::service as po_service;
use core_lib::finance::procurement::{
    ProcurementError, ReceiptLineSpec, ReceiptReceiveSpec, ReceiptRecordSpec,
    ReceiptToleranceDecideSpec,
};
use rust_decimal::Decimal;
use sea_orm::{
    ConnectionTrait, DatabaseBackend, DatabaseConnection, Statement, TransactionTrait, Value,
};
use serde_json::Value as Json;
use uuid::Uuid;

/// Sales orders (slice S6): its cases build on this file's tenant, world and
/// plumbing.
#[path = "sales_orders_cases.rs"]
pub mod sales;

/// Turnaround (slice S10): reorder rules, suggestions, turns, aging and cycles.
#[path = "turnaround_cases.rs"]
pub mod turnaround;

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
    /// A second owner-scoped principal, for the decisions the first may not
    /// take on its own request (approving a bill it submitted).
    pub approver: ResolvedExecutionContext,
    /// A data-entry principal: it may draft invoices and bills and nothing
    /// that posts or moves stock.
    pub clerk: ResolvedExecutionContext,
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

/// What the helpers below need from a lane's error type.
pub trait LaneError: std::fmt::Debug {
    fn code_of(&self) -> &str;
    fn reason_of(&self) -> &str;
}

impl LaneError for InventoryError {
    fn code_of(&self) -> &str {
        self.code()
    }
    fn reason_of(&self) -> &str {
        self.reason()
    }
}

impl LaneError for ProcurementError {
    fn code_of(&self) -> &str {
        self.code()
    }
    fn reason_of(&self) -> &str {
        self.reason()
    }
}

impl LaneError for PayableError {
    fn code_of(&self) -> &str {
        self.code()
    }
    fn reason_of(&self) -> &str {
        self.reason()
    }
}

impl LaneError for DocumentError {
    fn code_of(&self) -> &str {
        self.code()
    }
    fn reason_of(&self) -> &str {
        self.reason()
    }
}

fn receipt_of<E: LaneError>(exec: &Result<Execution, E>) -> (&str, Option<&str>, Option<&str>) {
    // (state, error_code, error_reason)
    match exec {
        Ok(Execution::Committed { receipt, .. }) | Ok(Execution::Replay { receipt, .. }) => (
            receipt.state.as_str(),
            receipt.error_code.as_deref(),
            receipt.error_reason.as_deref(),
        ),
        Err(e) => ("ERR", Some(e.code_of()), Some(e.reason_of())),
    }
}

fn committed<E: LaneError>(exec: &Result<Execution, E>, what: &str) -> Json {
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
fn refusal<E: LaneError>(exec: &Result<Execution, E>, what: &str) -> (String, String) {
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

fn is_replay<E: LaneError>(exec: &Result<Execution, E>) -> bool {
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
            exact_value: None,
            source_movement_id: None,
            slot: None,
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
            let came_to = (receipt.state.as_str(), receipt.error_code.as_deref());
            assert_eq!(came_to, ("SUCCEEDED", None));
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
        slot: None,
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

// ===========================================================================
// S4: receive and return goods
// ===========================================================================

/// The ledger and stock tables a receipt, a return or a put-into-stock may
/// write, as one comparable text: receipts, movements, journals, source
/// documents.
async fn s4_counts(reg: &DbRegistry, t: &Tenant) -> String {
    scalar(
        reg,
        t,
        "SELECT (SELECT count(*) FROM proc_receipts) || ':' \
         || (SELECT count(*) FROM inv_stock_movements) || ':' \
         || (SELECT count(*) FROM book_journals) || ':' \
         || (SELECT count(*) FROM inv_source_documents)",
    )
    .await
}

/// `counts` with the four numbers moved by the given deltas.
fn s4_counts_plus(before: &str, deltas: [i64; 4]) -> String {
    before
        .split(':')
        .zip(deltas)
        .map(|(n, d)| (n.parse::<i64>().unwrap() + d).to_string())
        .collect::<Vec<_>>()
        .join(":")
}

/// (debits, credits) posted to an account across the book.
async fn s4_gl(reg: &DbRegistry, t: &Tenant, account: &str) -> (Decimal, Decimal) {
    let v = scalar(
        reg,
        t,
        &format!(
            "SELECT COALESCE(SUM(debit_amount),0) || ':' || COALESCE(SUM(credit_amount),0) \
             FROM book_journal_lines WHERE account_number = '{account}'"
        ),
    )
    .await;
    let (d, c) = v.split_once(':').unwrap();
    (d.parse().unwrap(), c.parse().unwrap())
}

/// The kinds of purchase-order line the receive command tells apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineMix {
    /// Goods whose catalog item links stock item A (unit EA).
    StockA,
    /// Goods whose catalog item links stock item B, bought by the BOX of 12.
    StockB,
    /// Goods that are not a stock item, with an account.
    Plain,
    /// A service, with an account.
    Service,
    /// Goods that are not a stock item and have no account.
    PlainNoAccount,
}

impl LineMix {
    pub fn from_index(i: u8) -> LineMix {
        [
            LineMix::StockA,
            LineMix::StockB,
            LineMix::Plain,
            LineMix::Service,
            LineMix::PlainNoAccount,
        ][usize::from(i) % 5]
    }

    fn is_stock(self) -> bool {
        matches!(self, LineMix::StockA | LineMix::StockB)
    }

    /// Base units per ordered unit.
    fn base_per_unit(self) -> i64 {
        if self == LineMix::StockB {
            12
        } else {
            1
        }
    }
}

/// What the S4 cases add to the world: a second stock item bought by the BOX,
/// catalog items linking the stock items, a vendor and an expense account for
/// accrued lines. Built on a world without opening stock, so GRNI starts at
/// zero and the tie-out can be asserted exactly.
pub struct S4 {
    vendor: Uuid,
    item_b: Uuid,
    cat_a: Uuid,
    cat_b: Uuid,
    cat_plain: Uuid,
    purchases: Uuid,
    counter: AtomicU32,
}

impl S4 {
    fn next(&self) -> u32 {
        self.counter.fetch_add(1, Ordering::SeqCst)
    }
}

pub async fn s4_setup(reg: &DbRegistry, t: &Tenant, w: &World) -> S4 {
    committed(
        &service::set_costing_policy(
            reg,
            &t.ctx,
            "s4-policy",
            CostingPolicySetSpec {
                book_id: w.book,
                method: None,
                effective_from: AccountingDate::parse("2026-01-01").unwrap(),
            },
        )
        .await,
        "costing policy",
    );
    exec(
        reg,
        t,
        "INSERT INTO chart_of_accounts \
         (account_number, account_name, account_type, current_balance, is_active) VALUES \
         ('6100','Purchases','EXPENSE',0,true), \
         ('2100','Accounts payable','LIABILITY',0,true)",
    )
    .await;
    let purchases: Uuid = scalar(
        reg,
        t,
        "SELECT id FROM chart_of_accounts WHERE account_number = '6100'",
    )
    .await
    .parse()
    .unwrap();
    // What bills need to post: the payable control account by role, a bill
    // series, and a tolerance policy for the book (a bill may charge up to
    // twice the order price; quantities must agree).
    let payable: Uuid = scalar(
        reg,
        t,
        "SELECT id FROM chart_of_accounts WHERE account_number = '2100'",
    )
    .await
    .parse()
    .unwrap();
    committed_md(
        &md::map_account_role(
            reg,
            &t.ctx,
            "s4-ap-control",
            AccountRoleSpec {
                book_id: w.book,
                account_role: AccountRole::ApControl,
                account_id: payable,
                currency: None,
                priority: None,
            },
        )
        .await,
    );
    committed(
        &docs::upsert_series(
            reg,
            &t.ctx,
            "s4-bill-series",
            dty::SeriesUpsertSpec {
                kind: dty::DocumentKind::Bill,
                code: "BILL".into(),
                label: "Bill series".into(),
                prefix: "BILL-2026-".into(),
                fiscal_profile: dty::FiscalProfile::Strict,
                numbering_scope: dty::NumberingScope::Continuous,
                next_number_start: 1,
                requires_approval: false,
                is_active: true,
            },
        )
        .await,
        "bill series",
    );
    set_tolerance(reg, t, w, "s4-tolerance", "100.000000").await;
    let item_b = committed(
        &service::create_item(
            reg,
            &t.ctx,
            "s4-item-b",
            ItemCreateSpec {
                sku: "GAD-1".into(),
                name: "Gadget".into(),
                base_uom: "EA".into(),
                stock_policy: None,
                inventory_account_id: w.accts["1300"],
                cogs_account_id: w.accts["5100"],
                adjustment_account_id: w.accts["5999"],
                uom_conversions: vec![UomConversionSpec {
                    uom: "BOX".into(),
                    per_base: dec(12),
                }],
            },
        )
        .await,
        "item b",
    )["item_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let id = Uuid::new_v4;
    let (vendor, cmd, cat_a, cat_b, cat_plain) = (id(), id(), id(), id(), id());
    exec(
        reg,
        t,
        &format!(
            "INSERT INTO parties (party_id, entity_id, display_name, party_kind, created_command_id, created_by_kind, created_by_id) \
             VALUES ('{vendor}', '{}', 'Acme Supplies', 'ORGANIZATION', '{cmd}', 'USER', '{cmd}'); \
             INSERT INTO party_roles (party_role_id, entity_id, party_id, role, opened_command_id) \
             VALUES ('{}', '{}', '{vendor}', 'VENDOR', '{cmd}'); \
             INSERT INTO catalog_items (catalog_item_id, entity_id, sku, label, inv_item_id) VALUES \
             ('{cat_a}', '{}', 'WID-1', 'Widget', '{}'), \
             ('{cat_b}', '{}', 'GAD-1', 'Gadget', '{item_b}'), \
             ('{cat_plain}', '{}', 'CBL-1', 'Cable', NULL)",
            w.entity,
            id(),
            w.entity,
            w.entity,
            w.item,
            w.entity,
            w.entity,
        ),
    )
    .await;
    S4 {
        vendor,
        item_b,
        cat_a,
        cat_b,
        cat_plain,
        purchases,
        counter: AtomicU32::new(1),
    }
}

struct SeededLine {
    id: Uuid,
    mix: LineMix,
    ordered: i64,
    price: i64,
}

struct SeededPo {
    id: Uuid,
    lines: Vec<SeededLine>,
}

/// An APPROVED purchase order of this entity with the given lines
/// `(mix, ordered quantity, unit price)`, inserted directly: the order is not
/// what is under test. The over-receipt ceiling is the ordered quantity.
async fn s4_seed_po(
    reg: &DbRegistry,
    t: &Tenant,
    w: &World,
    s4: &S4,
    lines: &[(LineMix, i64, i64)],
) -> SeededPo {
    s4_seed_po_in(reg, t, w, s4, "EUR", lines).await
}

/// `s4_seed_po` for an order in the given currency (the entity's is EUR).
async fn s4_seed_po_in(
    reg: &DbRegistry,
    t: &Tenant,
    w: &World,
    s4: &S4,
    currency: &str,
    lines: &[(LineMix, i64, i64)],
) -> SeededPo {
    let po = Uuid::new_v4();
    let n = s4.next();
    let cmd = Uuid::new_v4();
    let total: i64 = lines.iter().map(|(_, q, p)| q * p).sum();
    let seeded: Vec<SeededLine> = lines
        .iter()
        .map(|(mix, ordered, price)| SeededLine {
            id: Uuid::new_v4(),
            mix: *mix,
            ordered: *ordered,
            price: *price,
        })
        .collect();
    let values = seeded
        .iter()
        .enumerate()
        .map(|(i, l)| {
            let (kind, catalog, uom, account) = match l.mix {
                LineMix::StockA => ("GOODS", format!("'{}'", s4.cat_a), "'EA'", "NULL".to_string()),
                LineMix::StockB => ("GOODS", format!("'{}'", s4.cat_b), "'BOX'", "NULL".to_string()),
                LineMix::Plain => (
                    "GOODS",
                    format!("'{}'", s4.cat_plain),
                    "'EA'",
                    format!("'{}'", s4.purchases),
                ),
                LineMix::Service => ("SERVICE", "NULL".to_string(), "NULL", format!("'{}'", s4.purchases)),
                LineMix::PlainNoAccount => (
                    "GOODS",
                    format!("'{}'", s4.cat_plain),
                    "'EA'",
                    "NULL".to_string(),
                ),
            };
            format!(
                "('{}', '{}', '{po}', {}, '{kind}', 'Line {}', {catalog}, {uom}, {q}, {p}, {}, {q}, {account})",
                l.id,
                w.entity,
                i + 1,
                i + 1,
                l.ordered * l.price,
                q = l.ordered,
                p = l.price,
            )
        })
        .collect::<Vec<_>>()
        .join(", ");
    exec(
        reg,
        t,
        &format!(
            "INSERT INTO proc_purchase_orders \
               (po_id, entity_id, book_id, party_id, po_ref, po_ref_norm, currency, committed_total, committed_amount, \
                lifecycle, created_command_id) \
             VALUES ('{po}', '{}', '{}', '{}', 'PO-S4-{n}', 'PO-S4-{n}', '{currency}', {total}, {total}, 'APPROVED', '{cmd}'); \
             INSERT INTO proc_po_lines \
               (po_line_id, entity_id, po_id, seq, line_kind, description, catalog_item_id, uom_code, ordered_qty, unit_price, \
                extended_amount, receivable_ceiling, account_id) VALUES {values}",
            w.entity, w.book, s4.vendor
        ),
    )
    .await;
    SeededPo {
        id: po,
        lines: seeded,
    }
}

/// A `procurement.receipt.receive` request over `(line index, quantity)`
/// pairs, paying GRNI to 2999 and differences to 5999.
fn s4_spec(
    w: &World,
    po: &SeededPo,
    warehouse: Option<Uuid>,
    doc_ref: &str,
    doc_kind: &str,
    quantities: &[(usize, i64)],
) -> ReceiptReceiveSpec {
    ReceiptReceiveSpec {
        record: ReceiptRecordSpec {
            po_id: po.id,
            doc_kind: doc_kind.to_string(),
            receipt_ref: doc_ref.to_string(),
            doc_date: day(),
            evidence_id: None,
            lines: quantities
                .iter()
                .map(|(i, q)| ReceiptLineSpec {
                    po_line_id: po.lines[*i].id,
                    quantity: dec(*q),
                })
                .collect(),
        },
        warehouse_id: warehouse,
        location_id: None,
        book_id: w.book,
        grni_account_number: Some("2999".into()),
        stock_adjustment_account_number: Some("5999".into()),
    }
}

async fn s4_receive(
    reg: &DbRegistry,
    t: &Tenant,
    spec: &ReceiptReceiveSpec,
    key: &str,
) -> Result<Execution, ProcurementError> {
    po_service::receive_receipt(reg, &t.ctx, key, spec.clone()).await
}

fn json_uuid(v: &Json) -> Uuid {
    v.as_str().unwrap().parse().unwrap()
}

/// One generated receipt: its lines `(mix, ordered quantity)`, and whether the
/// first line is received over its ceiling (which parks the whole receipt).
pub struct P4Scenario {
    pub lines: Vec<(LineMix, u8)>,
    pub over_tolerance: bool,
}

/// What a posted receipt must have written, whichever way it got there.
/// `before` is the table counts and `gl` the ledger totals taken before the
/// receipt was recorded; `received` is every line's `(mix, quantity, price)`
/// in receipt order.
struct Before {
    counts: String,
    inventory: (Decimal, Decimal),
    grni: (Decimal, Decimal),
    purchases: (Decimal, Decimal),
    adjustments: (Decimal, Decimal),
}

async fn s4_before(reg: &DbRegistry, t: &Tenant) -> Before {
    Before {
        counts: s4_counts(reg, t).await,
        inventory: s4_gl(reg, t, "1300").await,
        grni: s4_gl(reg, t, "2999").await,
        purchases: s4_gl(reg, t, "6100").await,
        adjustments: s4_gl(reg, t, "5999").await,
    }
}

#[allow(clippy::too_many_arguments)]
async fn s4_assert_posted(
    reg: &DbRegistry,
    t: &Tenant,
    w: &World,
    s4: &S4,
    po: &SeededPo,
    receipt_id: Uuid,
    received: &[(LineMix, i64, i64)],
    before: &Before,
) {
    let stock: Vec<&(LineMix, i64, i64)> =
        received.iter().filter(|(m, _, _)| m.is_stock()).collect();
    let value = |(_, q, p): &(LineMix, i64, i64)| dec(q * p);
    let stock_total: Decimal = stock.iter().map(|l| value(l)).sum();
    let accrual_total: Decimal = received
        .iter()
        .filter(|(m, _, _)| !m.is_stock())
        .map(value)
        .sum();
    let journals = i64::try_from(stock.len()).unwrap() + i64::from(!accrual_total.is_zero());
    assert_eq!(
        s4_counts(reg, t).await,
        s4_counts_plus(
            &before.counts,
            [1, i64::try_from(stock.len()).unwrap(), journals, 1]
        ),
        "a posted receipt writes one receipt, one movement per stock line, one journal per \
         stock line and one accrual journal, and one source document"
    );
    // The ledger: inventory takes the stock lines, GRNI is credited for every
    // line, the lines' own account takes the accrual lines.
    let inventory = s4_gl(reg, t, "1300").await;
    let grni = s4_gl(reg, t, "2999").await;
    let purchases = s4_gl(reg, t, "6100").await;
    assert_eq!(inventory.0 - before.inventory.0, stock_total);
    assert_eq!(grni.1 - before.grni.1, stock_total + accrual_total);
    assert_eq!(grni.0 - before.grni.0, Decimal::ZERO);
    assert_eq!(purchases.0 - before.purchases.0, accrual_total);
    // Each stock line has exactly one movement, in line order, whose value is
    // the receipt line's value.
    let rows = scalar(
        reg,
        t,
        &format!(
            "SELECT COALESCE(string_agg(m.item_id || ',' || m.qty_delta || ',' || m.value_delta || ',' || m.kind, ';' \
                    ORDER BY sl.ordinal), '') \
             FROM inv_stock_movements m \
             JOIN inv_source_documents d ON d.source_document_id = m.source_document_id \
             JOIN inv_source_document_lines sl ON sl.source_line_id = m.source_line_id \
             WHERE d.external_ref = 'proc-receipt:{receipt_id}'"
        ),
    )
    .await;
    let expected: Vec<String> = stock
        .iter()
        .map(|(mix, q, p)| {
            let item = if *mix == LineMix::StockA {
                w.item
            } else {
                s4.item_b
            };
            format!(
                "{item},{},{},RECEIPT",
                (dec(*q) * dec(mix.base_per_unit())).normalize(),
                s4_money(q * p)
            )
        })
        .collect();
    let got: Vec<String> = if rows.is_empty() {
        vec![]
    } else {
        rows.split(';')
            .map(|r| {
                let mut parts: Vec<String> = r.split(',').map(str::to_string).collect();
                parts[1] = parts[1].parse::<Decimal>().unwrap().normalize().to_string();
                parts.join(",")
            })
            .collect()
    };
    assert_eq!(got, expected);
    // The order's counters moved with the receipt.
    for (line, (_, q, _)) in po.lines.iter().zip(received) {
        let on_order = scalar(
            reg,
            t,
            &format!(
                "SELECT received_qty FROM proc_po_lines WHERE po_line_id = '{}'",
                line.id
            ),
        )
        .await;
        assert_eq!(on_order.parse::<Decimal>().unwrap(), dec(*q));
    }
}

fn s4_money(units: i64) -> String {
    format!("{units}.0000")
}

fn s4_receipt_id(result: &Json) -> Uuid {
    json_uuid(&result["receipt"]["receipt_id"])
}

fn s4_line_ids(result: &Json) -> Vec<Uuid> {
    result["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| json_uuid(&l["receipt_line_id"]))
        .collect()
}

/// Property 4: receipt and stock-in are atomic and idempotent. A receipt with
/// at least two lines, mixing stock goods, goods that are not stock and
/// services, ends in exactly one of three states: posted with every movement
/// and accrual, waiting for a tolerance decision with nothing written, or
/// refused with nothing written. A replay adds nothing.
pub async fn p4_case(reg: &DbRegistry, t: &Tenant, w: &World, s4: &S4, sc: &P4Scenario) {
    let n = s4.next();
    let lines: Vec<(LineMix, i64, i64)> = sc
        .lines
        .iter()
        .enumerate()
        .map(|(i, (mix, q))| {
            (
                *mix,
                i64::from(*q),
                1 + i64::from((n + u32::try_from(i).unwrap()) % 7),
            )
        })
        .collect();
    let po = s4_seed_po(reg, t, w, s4, &lines).await;
    let missing_account = lines.iter().any(|(m, _, _)| *m == LineMix::PlainNoAccount);
    let mut received = lines.clone();
    if sc.over_tolerance {
        received[0].1 += 1;
    }
    let quantities: Vec<(usize, i64)> = received
        .iter()
        .enumerate()
        .map(|(i, (_, q, _))| (i, *q))
        .collect();
    let spec = s4_spec(
        w,
        &po,
        Some(w.base),
        &format!("GRN-{n}"),
        "RECEIPT",
        &quantities,
    );
    let before = s4_before(reg, t).await;
    let key = format!("p4-{n}");
    let exec_result = s4_receive(reg, t, &spec, &key).await;

    if sc.over_tolerance {
        let r = committed(&exec_result, "an over-tolerance receipt");
        assert_eq!(r["receipt"]["lifecycle"], "PENDING_TOLERANCE");
        assert_eq!(r["processed"], false);
        assert_eq!(r["stocked"], false);
        assert_eq!(
            s4_counts(reg, t).await,
            s4_counts_plus(&before.counts, [1, 0, 0, 0]),
            "a receipt over its tolerance writes the receipt and nothing else"
        );
        assert_eq!(s4_gl(reg, t, "2999").await, before.grni);
        assert!(is_replay(&s4_receive(reg, t, &spec, &key).await));

        // The approver decides; "Put into stock" then folds the approved
        // receipt exactly as the receive command does.
        let receipt_id = s4_receipt_id(&r);
        committed(
            &po_service::decide_receipt_tolerance(
                reg,
                &t.ctx,
                &format!("p4-approve-{n}"),
                ReceiptToleranceDecideSpec {
                    receipt_id,
                    decision: "APPROVE".into(),
                    reason: None,
                },
            )
            .await,
            "approve the tolerance",
        );
        let ids = s4_line_ids(&r);
        let put = StockReceiveSpec {
            receipt_id,
            warehouse_id: Some(w.base),
            book_id: w.book,
            accounting_date: day(),
            offset_account_number: "2999".into(),
            lines: received
                .iter()
                .zip(&ids)
                .filter(|((m, _, _), _)| m.is_stock())
                .map(|((m, _, _), id)| StockReceiveLineSpec {
                    receipt_line_id: *id,
                    item_id: if *m == LineMix::StockA {
                        w.item
                    } else {
                        s4.item_b
                    },
                    location_id: None,
                    uom: (*m == LineMix::StockB).then(|| "BOX".to_string()),
                    unit_cost: None,
                })
                .collect(),
            accrue_only: received
                .iter()
                .zip(&ids)
                .filter(|((m, _, _), _)| !m.is_stock())
                .map(|(_, id)| *id)
                .collect(),
        };
        let approved = s4_counts(reg, t).await;
        let put_key = format!("p4-put-{n}");
        let put_result = match_service::receive_stock(reg, &t.ctx, &put_key, put.clone()).await;
        if missing_account {
            // An order line's account cannot be added afterwards (the terms of
            // an order are write-once), so the refusal is final and leaves the
            // approved receipt as it was.
            let (code, reason) = refusal(&put_result, "putting a line with no account into stock");
            assert_eq!(code, "FORBIDDEN");
            assert!(reason.starts_with("po_line_account_required:"), "{reason}");
            assert_eq!(
                s4_counts(reg, t).await,
                approved,
                "a refused put-into-stock writes nothing"
            );
            assert_eq!(s4_gl(reg, t, "2999").await, before.grni);
            return;
        }
        committed(&put_result, "put into stock");
        s4_assert_posted(reg, t, w, s4, &po, receipt_id, &received, &before).await;
        // Putting it into stock again, under another key, adds nothing.
        let settled = s4_counts(reg, t).await;
        let gl = s4_gl(reg, t, "2999").await;
        committed(
            &match_service::receive_stock(reg, &t.ctx, &format!("{put_key}-third"), put).await,
            "a second put-into-stock",
        );
        assert_eq!(s4_counts(reg, t).await, settled);
        assert_eq!(
            s4_gl(reg, t, "2999").await,
            gl,
            "the accrual is posted once"
        );
        return;
    }

    if missing_account {
        let (code, reason) = refusal(&exec_result, "a receipt line with no account");
        assert_eq!(code, "FORBIDDEN");
        assert!(reason.starts_with("po_line_account_required:"), "{reason}");
        assert_eq!(
            s4_counts(reg, t).await,
            before.counts,
            "a refused receipt leaves no receipt, movement or journal"
        );
        assert_eq!(s4_gl(reg, t, "2999").await, before.grni);
        for line in &po.lines {
            let got = scalar(
                reg,
                t,
                &format!(
                    "SELECT received_qty FROM proc_po_lines WHERE po_line_id = '{}'",
                    line.id
                ),
            )
            .await;
            assert_eq!(got.parse::<Decimal>().unwrap(), Decimal::ZERO);
        }
        // The same refusal comes back on a second attempt: nothing was left
        // behind that could make it a repeat.
        let again = s4_receive(reg, t, &spec, &format!("{key}-again")).await;
        let (code, reason) = refusal(&again, "the same receipt again");
        assert_eq!(code, "FORBIDDEN");
        assert!(reason.starts_with("po_line_account_required:"), "{reason}");
        assert_eq!(s4_counts(reg, t).await, before.counts);
        return;
    }

    let r = committed(&exec_result, "a posted receipt");
    assert_eq!(r["receipt"]["lifecycle"], "POSTED");
    assert_eq!(r["processed"], true);
    assert_eq!(r["deduplicated"], false);
    assert_eq!(r["stocked"], lines.iter().any(|(m, _, _)| m.is_stock()));
    s4_assert_posted(reg, t, w, s4, &po, s4_receipt_id(&r), &received, &before).await;

    // A replay with the same key returns the same receipt and adds nothing.
    let settled = s4_counts(reg, t).await;
    let again = s4_receive(reg, t, &spec, &key).await;
    assert!(is_replay(&again));
    assert_eq!(s4_counts(reg, t).await, settled);
    // The same document under a new key is recognised, not received twice.
    let twice = committed(
        &s4_receive(reg, t, &spec, &format!("{key}-twice")).await,
        "the same receipt again",
    );
    assert_eq!(twice["deduplicated"], true);
    assert_eq!(twice["processed"], false);
    assert_eq!(s4_counts(reg, t).await, settled);
    assert_eq!(s4_gl(reg, t, "2999").await.1 - before.grni.1, {
        let total: i64 = received.iter().map(|(_, q, p)| q * p).sum();
        dec(total)
    });
}

/// The tie-out agrees, and the stock ledger equals the stock subledger.
async fn s4_assert_ties_out(reg: &DbRegistry, t: &Tenant, w: &World) {
    let tie = match_service::match_tie_out(reg, &t.ctx, w.book, "2999")
        .await
        .expect("tie-out");
    assert!(tie.agrees, "GRNI does not tie out: {tie:?}");
    assert_eq!(
        tie.gl_grni_balance,
        tie.accrued_receipt_value - tie.billed_bill_basis
    );
    let (debits, credits) = s4_gl(reg, t, "1300").await;
    let subledger = scalar(
        reg,
        t,
        "SELECT COALESCE(SUM(value), 0) FROM inv_stock_balances",
    )
    .await;
    assert_eq!(debits - credits, subledger.parse::<Decimal>().unwrap());
}

/// One generated life of a purchase order: receipts of all four lines,
/// vendor returns, an over-tolerance receipt that is approved and put into
/// stock, and one that is rejected. After every step GRNI ties out.
/// Operations are `(kind, quantity, which)`.
pub struct P5Scenario {
    pub ops: Vec<(u8, u8, u8)>,
    pub prices: [u8; 4],
}

/// Property 5: GRNI ties out. For any sequence on one book of
/// `procurement.receipt.receive` receipts (mixed lines), vendor returns
/// through the same command and put-into-stock after a tolerance approval,
/// the tie-out agrees and the GL GRNI balance equals what was accrued, exactly.
/// Each vendor-return journal debits GRNI at the return line's value.
///
/// Validates: Requirements 3.3, 3.5.
pub async fn p5_case(reg: &DbRegistry, t: &Tenant, w: &World, s4: &S4, sc: &P5Scenario) {
    const CEILING: i64 = 12;
    let n = s4.next();
    let mixes = [
        LineMix::StockA,
        LineMix::StockB,
        LineMix::Plain,
        LineMix::Service,
    ];
    let price: Vec<i64> = sc.prices.iter().map(|p| 1 + i64::from(*p % 15)).collect();
    let po = s4_seed_po(
        reg,
        t,
        w,
        s4,
        &mixes
            .iter()
            .zip(&price)
            .map(|(m, p)| (*m, CEILING, *p))
            .collect::<Vec<_>>(),
    )
    .await;
    let (mut received, mut returned, mut ceiling) = ([0i64; 4], [0i64; 4], [CEILING; 4]);
    let mut billed = [0i64; 4];
    s4_assert_ties_out(reg, t, w).await;

    for (step, (kind, quantity, which)) in sc.ops.iter().enumerate() {
        let doc = format!("{n}-{step}");
        let q = 1 + i64::from(*quantity % 3);
        match kind % 5 {
            // Receive all four lines.
            0 => {
                if (0..4).any(|i| received[i] + q > ceiling[i]) {
                    continue;
                }
                let before = s4_before(reg, t).await;
                let spec = s4_spec(
                    w,
                    &po,
                    Some(w.base),
                    &format!("GRN-{doc}"),
                    "RECEIPT",
                    &(0..4).map(|i| (i, q)).collect::<Vec<_>>(),
                );
                let r = committed(
                    &s4_receive(reg, t, &spec, &format!("p5-{doc}")).await,
                    "a receipt",
                );
                assert_eq!(r["receipt"]["lifecycle"], "POSTED");
                let total: i64 = (0..4).map(|i| q * price[i]).sum();
                assert_eq!(s4_gl(reg, t, "2999").await.1 - before.grni.1, dec(total));
                assert_eq!(
                    s4_counts(reg, t).await,
                    s4_counts_plus(&before.counts, [1, 2, 3, 1]),
                    "two stock lines, so two movements and their journals, plus the accrual"
                );
                for held in &mut received {
                    *held += q;
                }
            }
            // Return goods: stock A, stock B or plain goods.
            1 => {
                let i = usize::from(*which % 3);
                // Billed goods are corrected on the bill, so only what no bill
                // has taken can go back.
                let qty = q.min(received[i] - returned[i] - billed[i]);
                if qty <= 0 {
                    continue;
                }
                let before = s4_before(reg, t).await;
                let stock_line = mixes[i].is_stock();
                let spec = s4_spec(
                    w,
                    &po,
                    Some(w.base),
                    &format!("RET-{doc}"),
                    "RETURN",
                    &[(i, qty)],
                );
                let key = format!("p5-{doc}");
                let r = committed(&s4_receive(reg, t, &spec, &key).await, "a vendor return");
                assert_eq!(r["receipt"]["lifecycle"], "POSTED");
                assert_eq!(r["stocked"], stock_line);
                let value = qty * price[i];
                assert_eq!(
                    s4_gl(reg, t, "2999").await.0 - before.grni.0,
                    dec(value),
                    "GRNI is debited at the return line's value"
                );
                assert_eq!(s4_gl(reg, t, "2999").await.1, before.grni.1);
                assert_eq!(
                    s4_counts(reg, t).await,
                    s4_counts_plus(&before.counts, [1, i64::from(stock_line), 1, 1]),
                    "one journal for the return, one movement only for a stock line"
                );
                if stock_line {
                    let row = scalar(
                        reg,
                        t,
                        &format!(
                            "SELECT m.kind || ',' || m.qty_delta || ',' || (m.source_movement_id IS NOT NULL) \
                             FROM inv_stock_movements m \
                             JOIN inv_source_documents d ON d.source_document_id = m.source_document_id \
                             WHERE d.external_ref = 'proc-return:{}'",
                            s4_receipt_id(&r)
                        ),
                    )
                    .await;
                    let (kind, rest) = row.split_once(',').unwrap();
                    let (qty_delta, linked) = rest.split_once(',').unwrap();
                    assert_eq!(kind, "VENDOR_RETURN");
                    assert_eq!(
                        qty_delta.parse::<Decimal>().unwrap(),
                        -dec(qty * mixes[i].base_per_unit())
                    );
                    assert_eq!(
                        linked, "true",
                        "a vendor return points at the receipt movement"
                    );
                    // The cost taken out of inventory is credited to it; what
                    // GRNI and inventory differ by went to stock adjustments.
                    let cost = scalar(
                        reg,
                        t,
                        &format!(
                            "SELECT -m.value_delta FROM inv_stock_movements m \
                             JOIN inv_source_documents d ON d.source_document_id = m.source_document_id \
                             WHERE d.external_ref = 'proc-return:{}'",
                            s4_receipt_id(&r)
                        ),
                    )
                    .await
                    .parse::<Decimal>()
                    .unwrap();
                    assert_eq!(s4_gl(reg, t, "1300").await.1 - before.inventory.1, cost);
                    let adjustments = s4_gl(reg, t, "5999").await;
                    assert_eq!(
                        (adjustments.1 - before.adjustments.1)
                            - (adjustments.0 - before.adjustments.0),
                        dec(value) - cost,
                        "the difference between GRNI and cost posts to stock adjustments"
                    );
                } else {
                    assert_eq!(
                        s4_gl(reg, t, "6100").await.1 - before.purchases.1,
                        dec(value),
                        "an accrual returned unwinds against the line's account"
                    );
                }
                // A replay returns the same result and writes nothing.
                let settled = s4_counts(reg, t).await;
                assert!(is_replay(&s4_receive(reg, t, &spec, &key).await));
                assert_eq!(s4_counts(reg, t).await, settled);
                returned[i] += qty;
            }
            // An over-tolerance receipt, approved, then put into stock.
            kind @ (2 | 3) => {
                let over = ceiling[0] - received[0] + 1;
                let before = s4_before(reg, t).await;
                let spec = s4_spec(
                    w,
                    &po,
                    Some(w.base),
                    &format!("GRN-{doc}"),
                    "RECEIPT",
                    &[(0, over), (2, 1)],
                );
                let r = committed(
                    &s4_receive(reg, t, &spec, &format!("p5-{doc}")).await,
                    "an over-tolerance receipt",
                );
                assert_eq!(r["receipt"]["lifecycle"], "PENDING_TOLERANCE");
                assert_eq!(
                    s4_counts(reg, t).await,
                    s4_counts_plus(&before.counts, [1, 0, 0, 0])
                );
                let receipt_id = s4_receipt_id(&r);
                let approve = kind == 2;
                committed(
                    &po_service::decide_receipt_tolerance(
                        reg,
                        &t.ctx,
                        &format!("p5-decide-{doc}"),
                        ReceiptToleranceDecideSpec {
                            receipt_id,
                            decision: if approve { "APPROVE" } else { "REJECT" }.into(),
                            reason: None,
                        },
                    )
                    .await,
                    "the tolerance decision",
                );
                if approve {
                    // Approved but not in stock: a return has nothing to take
                    // back yet and is refused without a trace.
                    let waiting = s4_counts(reg, t).await;
                    let refused = s4_receive(
                        reg,
                        t,
                        &s4_spec(
                            w,
                            &po,
                            Some(w.base),
                            &format!("RET-{doc}-early"),
                            "RETURN",
                            // The approval raised line 0's received quantity, so
                            // the document itself is valid and only the books
                            // have nothing to take back.
                            &[(0, 1)],
                        ),
                        &format!("p5-early-{doc}"),
                    )
                    .await;
                    let (_, reason) = refusal(&refused, "a return before the receipt is in stock");
                    assert_eq!(reason, format!("receipt_not_processed:{receipt_id}"));
                    s4_check_unchanged("a refused return", &s4_counts(reg, t).await, &waiting);
                    let ids = s4_line_ids(&r);
                    committed(
                        &match_service::receive_stock(
                            reg,
                            &t.ctx,
                            &format!("p5-put-{doc}"),
                            StockReceiveSpec {
                                receipt_id,
                                warehouse_id: Some(w.base),
                                book_id: w.book,
                                accounting_date: day(),
                                offset_account_number: "2999".into(),
                                lines: vec![StockReceiveLineSpec {
                                    receipt_line_id: ids[0],
                                    item_id: w.item,
                                    location_id: None,
                                    uom: None,
                                    unit_cost: None,
                                }],
                                accrue_only: vec![ids[1]],
                            },
                        )
                        .await,
                        "put into stock after the approval",
                    );
                    received[0] += over;
                    received[2] += 1;
                    ceiling[0] = ceiling[0].max(received[0]);
                    ceiling[2] = ceiling[2].max(received[2]);
                    assert_eq!(
                        s4_gl(reg, t, "2999").await.1 - before.grni.1,
                        dec(over * price[0] + price[2])
                    );
                    assert_eq!(
                        s4_counts(reg, t).await,
                        s4_counts_plus(&before.counts, [1, 1, 2, 1])
                    );
                } else {
                    assert_eq!(
                        s4_counts(reg, t).await,
                        s4_counts_plus(&before.counts, [1, 0, 0, 0]),
                        "a rejected receipt moves no stock and posts no journal"
                    );
                }
            }
            // A bill for part of what arrived and was not billed yet, matched
            // in tolerance, approved and posted at its own price, which may
            // be higher than the order's.
            4 => {
                let i = usize::from(*which % 4);
                let qty = q.min(received[i] - returned[i] - billed[i]);
                if qty <= 0 {
                    continue;
                }
                let bill_price = price[i] + i64::from(*quantity % 3) * price[i] / 2;
                let before = s4_before(reg, t).await;
                let payable = s4_gl(reg, t, "2100").await;
                let bill = s5_register_bill(
                    reg,
                    t,
                    w,
                    s4,
                    &format!("p5-{doc}"),
                    &[(qty, bill_price, w.accts["2999"])],
                )
                .await;
                let applied = committed(
                    &s5_apply_match(reg, t, &bill, &[(0, po.lines[i].id)], &format!("p5-{doc}"))
                        .await,
                    "an in-tolerance match",
                );
                assert_eq!(applied["match"]["status"], "APPLIED");
                s5_submit_and_approve(reg, t, &bill, &format!("p5-{doc}")).await;
                committed(
                    &s5_post(reg, t, w, &bill, &format!("p5-post-{doc}")).await,
                    "the posted bill",
                );
                assert_eq!(
                    s4_gl(reg, t, "2999").await.0 - before.grni.0,
                    dec(qty * bill_price),
                    "the bill debits GRNI at its own price"
                );
                assert_eq!(
                    s4_gl(reg, t, "2100").await.1 - payable.1,
                    dec(qty * bill_price),
                    "and owes the vendor the same"
                );
                assert_eq!(
                    s5_billed_qty(reg, t, po.lines[i].id).await,
                    dec(billed[i] + qty)
                );
                billed[i] += qty;
            }
            _ => unreachable!(),
        }
        s4_assert_ties_out(reg, t, w).await;
    }
}

fn s4_check_unchanged(what: &str, now: &str, before: &str) {
    assert_eq!(now, before, "{what} wrote something");
}

/// GRNI and the stock-adjustment account come from the caller or from the
/// book's account roles, never from a guess. With neither the receipt is
/// refused and nothing is written; a plain return needs no adjustment account.
///
/// Validates: Requirements 1.3, 3.3, 3.5.
pub async fn s4_accounts_come_from_the_caller_or_the_roles(
    reg: &DbRegistry,
    t: &Tenant,
    w: &World,
    s4: &S4,
) {
    let n = s4.next();
    let po = s4_seed_po(
        reg,
        t,
        w,
        s4,
        &[(LineMix::StockA, 10, 5), (LineMix::Plain, 10, 3)],
    )
    .await;
    let without_grni = |doc_ref: &str, kind: &str, lines: &[(usize, i64)]| {
        let mut spec = s4_spec(w, &po, Some(w.base), doc_ref, kind, lines);
        spec.grni_account_number = None;
        spec.stock_adjustment_account_number = None;
        spec
    };
    let before = s4_counts(reg, t).await;
    let refused = s4_receive(
        reg,
        t,
        &without_grni(&format!("GRN-{n}"), "RECEIPT", &[(0, 4), (1, 4)]),
        &format!("s4-acct-{n}-1"),
    )
    .await;
    let (code, reason) = refusal(&refused, "a receipt with no GRNI account");
    assert_eq!(
        (code.as_str(), reason.as_str()),
        ("FORBIDDEN", "grni_role_unmapped")
    );
    s4_check_unchanged("a refused receipt", &s4_counts(reg, t).await, &before);

    // The GRNI role is mapped: the receipt goes through without naming it.
    committed_md(
        &md::map_account_role(
            reg,
            &t.ctx,
            &format!("s4-acct-{n}-grni"),
            AccountRoleSpec {
                book_id: w.book,
                account_role: AccountRole::Grni,
                account_id: w.accts["2999"],
                currency: None,
                priority: None,
            },
        )
        .await,
    );
    let grni_before = s4_gl(reg, t, "2999").await;
    committed(
        &s4_receive(
            reg,
            t,
            &without_grni(&format!("GRN-{n}"), "RECEIPT", &[(0, 4), (1, 4)]),
            &format!("s4-acct-{n}-2"),
        )
        .await,
        "a receipt that takes GRNI from its role",
    );
    assert_eq!(
        s4_gl(reg, t, "2999").await.1 - grni_before.1,
        dec(4 * 5 + 4 * 3)
    );

    // A plain return needs no adjustment account; a stock return does.
    committed(
        &s4_receive(
            reg,
            t,
            &without_grni(&format!("RET-{n}-plain"), "RETURN", &[(1, 1)]),
            &format!("s4-acct-{n}-3"),
        )
        .await,
        "a plain return with no adjustment account",
    );
    let before = s4_counts(reg, t).await;
    let refused = s4_receive(
        reg,
        t,
        &without_grni(&format!("RET-{n}-stock"), "RETURN", &[(0, 1)]),
        &format!("s4-acct-{n}-4"),
    )
    .await;
    let (code, reason) = refusal(&refused, "a stock return with no adjustment account");
    assert_eq!(
        (code.as_str(), reason.as_str()),
        ("FORBIDDEN", "stock_adjustment_role_unmapped")
    );
    s4_check_unchanged("a refused return", &s4_counts(reg, t).await, &before);
    committed_md(
        &md::map_account_role(
            reg,
            &t.ctx,
            &format!("s4-acct-{n}-adj"),
            AccountRoleSpec {
                book_id: w.book,
                account_role: AccountRole::StockAdjustment,
                account_id: w.accts["5999"],
                currency: None,
                priority: None,
            },
        )
        .await,
    );
    committed(
        &s4_receive(
            reg,
            t,
            &without_grni(&format!("RET-{n}-stock"), "RETURN", &[(0, 1)]),
            &format!("s4-acct-{n}-5"),
        )
        .await,
        "a stock return that takes its adjustment account from the role",
    );
}

/// A receipt with a stock line needs a warehouse; one with only accrual lines
/// does not need one. A conflicting reference parks a review and writes no
/// stock.
///
/// Validates: Requirement 3.3.
pub async fn s4_stock_lines_need_a_warehouse_and_a_repeated_reference_is_a_conflict(
    reg: &DbRegistry,
    t: &Tenant,
    w: &World,
    s4: &S4,
) {
    let n = s4.next();
    let po = s4_seed_po(
        reg,
        t,
        w,
        s4,
        &[(LineMix::StockA, 6, 5), (LineMix::Service, 1, 40)],
    )
    .await;
    let before = s4_counts(reg, t).await;
    let refused = s4_receive(
        reg,
        t,
        &s4_spec(
            w,
            &po,
            None,
            &format!("GRN-{n}"),
            "RECEIPT",
            &[(0, 2), (1, 1)],
        ),
        &format!("s4-wh-{n}-1"),
    )
    .await;
    let (code, reason) = refusal(&refused, "a stock line with no warehouse");
    assert_eq!(
        (code.as_str(), reason.as_str()),
        ("FORBIDDEN", "warehouse_required")
    );
    s4_check_unchanged("a refused receipt", &s4_counts(reg, t).await, &before);

    // The service alone needs no warehouse.
    let only_service = s4_spec(w, &po, None, &format!("GRN-{n}-svc"), "RECEIPT", &[(1, 1)]);
    let r = committed(
        &s4_receive(reg, t, &only_service, &format!("s4-wh-{n}-2")).await,
        "an accrual-only receipt",
    );
    assert_eq!(r["processed"], true);
    assert_eq!(r["stocked"], false);
    assert_eq!(
        s4_counts(reg, t).await,
        s4_counts_plus(&before, [1, 0, 1, 1]),
        "one receipt and its accrual journal, no movement"
    );

    // The same reference with different quantities is a conflict, not a
    // second receipt.
    let ok = s4_spec(
        w,
        &po,
        Some(w.base),
        &format!("GRN-{n}-dup"),
        "RECEIPT",
        &[(0, 2)],
    );
    committed(
        &s4_receive(reg, t, &ok, &format!("s4-wh-{n}-3")).await,
        "the first receipt",
    );
    let settled = s4_counts(reg, t).await;
    let clash = s4_spec(
        w,
        &po,
        Some(w.base),
        &format!("GRN-{n}-dup"),
        "RECEIPT",
        &[(0, 3)],
    );
    let c = committed(
        &s4_receive(reg, t, &clash, &format!("s4-wh-{n}-4")).await,
        "the clash",
    );
    assert_eq!(c["conflict"], true);
    assert_eq!(c["processed"], false);
    let after: Vec<i64> = s4_counts(reg, t)
        .await
        .split(':')
        .map(|v| v.parse().unwrap())
        .collect();
    let settled: Vec<i64> = settled.split(':').map(|v| v.parse().unwrap()).collect();
    assert_eq!(
        after[1..],
        settled[1..],
        "a conflict moves no stock and posts no journal"
    );
    assert_eq!(after[0], settled[0], "and records no second receipt");
}

/// Goods cannot be returned out of stock that is not there to return.
///
/// Validates: Requirement 3.5.
pub async fn s4_a_vendor_return_is_bounded_by_the_stock_on_hand(
    reg: &DbRegistry,
    t: &Tenant,
    w: &World,
    s4: &S4,
) {
    let n = s4.next();
    let po = s4_seed_po(reg, t, w, s4, &[(LineMix::StockA, 10, 4)]).await;
    let wh = new_warehouse(reg, t, w, "ret").await;
    committed(
        &s4_receive(
            reg,
            t,
            &s4_spec(w, &po, Some(wh), &format!("GRN-{n}"), "RECEIPT", &[(0, 5)]),
            &format!("s4-ret-{n}-1"),
        )
        .await,
        "five received",
    );
    // Four are written off, so only one is left to send back.
    committed(
        &service::adjust(
            reg,
            &t.ctx,
            &format!("s4-ret-{n}-adj"),
            AdjustmentSpec {
                reason: Some("Water damage".into()),
                ..count_spec(w, wh, AdjustmentKind::Qty, Some(-4), None, None)
            },
        )
        .await,
        "a write-off",
    );
    let before = s4_counts(reg, t).await;
    let state = balance_state(reg, t, w.item, wh).await;
    let refused = s4_receive(
        reg,
        t,
        &s4_spec(w, &po, Some(wh), &format!("RET-{n}"), "RETURN", &[(0, 3)]),
        &format!("s4-ret-{n}-2"),
    )
    .await;
    let (code, reason) = refusal(&refused, "a return of more than is on hand");
    assert_eq!(code, "INSUFFICIENT_RESIDUAL");
    assert!(
        reason.starts_with("inventory:insufficient_available:"),
        "{reason}"
    );
    s4_check_unchanged("a refused return", &s4_counts(reg, t).await, &before);
    assert_eq!(balance_state(reg, t, w.item, wh).await, state);
    // What is left can go back.
    committed(
        &s4_receive(
            reg,
            t,
            &s4_spec(
                w,
                &po,
                Some(wh),
                &format!("RET-{n}-one"),
                "RETURN",
                &[(0, 1)],
            ),
            &format!("s4-ret-{n}-3"),
        )
        .await,
        "the last unit returned",
    );
    let left = balance_state(reg, t, w.item, wh).await;
    let mut parts = left
        .split(':')
        .take(2)
        .map(|v| v.parse::<Decimal>().unwrap());
    assert_eq!(
        (parts.next().unwrap(), parts.next().unwrap()),
        (Decimal::ZERO, Decimal::ZERO),
        "returning the last unit takes the whole remaining value"
    );
}

/// An over-tolerance receipt that was approved but not put into stock has
/// moved nothing, so a return against the order is refused
/// `receipt_not_processed:<id>` and writes nothing, for a stock line with no
/// account and for a plain line with one. Once the receipt is put into stock
/// the same return goes through and takes the stock back out.
///
/// Validates: Requirements 3.3, 3.5.
pub async fn s4_a_return_waits_until_every_receipt_is_in_stock(
    reg: &DbRegistry,
    t: &Tenant,
    w: &World,
    s4: &S4,
) {
    let n = s4.next();
    let po = s4_seed_po(
        reg,
        t,
        w,
        s4,
        &[(LineMix::StockA, 12, 4), (LineMix::Plain, 12, 3)],
    )
    .await;
    let wh = new_warehouse(reg, t, w, "wait").await;
    let r = committed(
        &s4_receive(
            reg,
            t,
            &s4_spec(
                w,
                &po,
                Some(wh),
                &format!("GRN-{n}"),
                "RECEIPT",
                &[(0, 15), (1, 13)],
            ),
            &format!("s4-wait-{n}-1"),
        )
        .await,
        "an over-tolerance receipt",
    );
    assert_eq!(r["receipt"]["lifecycle"], "PENDING_TOLERANCE");
    let receipt_id = s4_receipt_id(&r);
    let ids = s4_line_ids(&r);
    committed(
        &po_service::decide_receipt_tolerance(
            reg,
            &t.ctx,
            &format!("s4-wait-{n}-2"),
            ReceiptToleranceDecideSpec {
                receipt_id,
                decision: "APPROVE".into(),
                reason: None,
            },
        )
        .await,
        "the tolerance approval",
    );
    let before = s4_counts(reg, t).await;
    let stock_before = balance_state(reg, t, w.item, wh).await;
    for (which, line) in [("stock", 0usize), ("plain", 1)] {
        let refused = s4_receive(
            reg,
            t,
            &s4_spec(
                w,
                &po,
                Some(wh),
                &format!("RET-{n}-{which}"),
                "RETURN",
                &[(line, 3)],
            ),
            &format!("s4-wait-{n}-ret-{which}"),
        )
        .await;
        let (code, reason) = refusal(&refused, "a return before the receipt is in stock");
        assert_eq!(code, "FORBIDDEN", "{which}");
        assert_eq!(reason, format!("receipt_not_processed:{receipt_id}"));
        s4_check_unchanged("a refused return", &s4_counts(reg, t).await, &before);
        assert_eq!(balance_state(reg, t, w.item, wh).await, stock_before);
    }
    committed(
        &match_service::receive_stock(
            reg,
            &t.ctx,
            &format!("s4-wait-{n}-3"),
            StockReceiveSpec {
                receipt_id,
                warehouse_id: Some(wh),
                book_id: w.book,
                accounting_date: day(),
                offset_account_number: "2999".into(),
                lines: vec![StockReceiveLineSpec {
                    receipt_line_id: ids[0],
                    item_id: w.item,
                    location_id: None,
                    uom: None,
                    unit_cost: None,
                }],
                accrue_only: vec![ids[1]],
            },
        )
        .await,
        "the receipt put into stock",
    );
    let held = |state: &str| -> Decimal { state.split(':').next().unwrap().parse().unwrap() };
    assert_eq!(held(&balance_state(reg, t, w.item, wh).await), dec(15));
    let r = committed(
        &s4_receive(
            reg,
            t,
            &s4_spec(
                w,
                &po,
                Some(wh),
                &format!("RET-{n}-after"),
                "RETURN",
                &[(0, 3), (1, 2)],
            ),
            &format!("s4-wait-{n}-ret-after"),
        )
        .await,
        "the same return once the receipt is in stock",
    );
    assert_eq!(r["stocked"], true);
    assert_eq!(held(&balance_state(reg, t, w.item, wh).await), dec(12));
    s4_assert_ties_out(reg, t, w).await;
}

/// A purchase order's goods post to its own book and in the entity's
/// functional currency. A receipt, a return or a put-into-stock sent with
/// another book of the entity, or for an order in another currency, is
/// refused before anything is written.
///
/// Validates: Requirements 3.3, 3.5.
pub async fn s4_goods_post_in_the_orders_book_and_the_functional_currency(
    reg: &DbRegistry,
    t: &Tenant,
    w: &World,
    s4: &S4,
) {
    let n = s4.next();
    let other_book = Uuid::new_v4();
    exec(
        reg,
        t,
        &format!(
            "INSERT INTO books (id, entity_id, code, name, kind, lifecycle) \
             VALUES ('{other_book}', '{}', 'ALT{n}', 'Second book', 'SECONDARY', 'DRAFT')",
            w.entity
        ),
    )
    .await;
    let po = s4_seed_po(
        reg,
        t,
        w,
        s4,
        &[(LineMix::StockA, 12, 4), (LineMix::Plain, 12, 3)],
    )
    .await;
    // Goods in hand in the order's own book, so a return is valid in itself.
    committed(
        &s4_receive(
            reg,
            t,
            &s4_spec(
                w,
                &po,
                Some(w.base),
                &format!("GRN-{n}-own"),
                "RECEIPT",
                &[(0, 4), (1, 4)],
            ),
            &format!("s4-book-{n}-own"),
        )
        .await,
        "goods received in the order's book",
    );
    let before = s4_counts(reg, t).await;

    // A receipt and a return in the wrong book.
    for (kind, quantities) in [
        ("RECEIPT", [(0usize, 2i64), (1, 2)]),
        ("RETURN", [(0, 1), (1, 1)]),
    ] {
        let mut spec = s4_spec(
            w,
            &po,
            Some(w.base),
            &format!("{kind}-{n}-book"),
            kind,
            &quantities,
        );
        spec.book_id = other_book;
        let refused = s4_receive(reg, t, &spec, &format!("s4-book-{n}-{kind}")).await;
        let (code, reason) = refusal(&refused, "a document for another book");
        assert_eq!(
            (code.as_str(), reason.as_str()),
            ("FORBIDDEN", "book_mismatch")
        );
        s4_check_unchanged("a refused document", &s4_counts(reg, t).await, &before);
    }

    // An approved over-tolerance receipt put into stock in the wrong book.
    let r = committed(
        &s4_receive(
            reg,
            t,
            &s4_spec(
                w,
                &po,
                Some(w.base),
                &format!("GRN-{n}-over"),
                "RECEIPT",
                &[(0, 13)],
            ),
            &format!("s4-book-{n}-over"),
        )
        .await,
        "an over-tolerance receipt",
    );
    let receipt_id = s4_receipt_id(&r);
    let ids = s4_line_ids(&r);
    committed(
        &po_service::decide_receipt_tolerance(
            reg,
            &t.ctx,
            &format!("s4-book-{n}-decide"),
            ReceiptToleranceDecideSpec {
                receipt_id,
                decision: "APPROVE".into(),
                reason: None,
            },
        )
        .await,
        "the tolerance approval",
    );
    let before = s4_counts(reg, t).await;
    let refused = match_service::receive_stock(
        reg,
        &t.ctx,
        &format!("s4-book-{n}-put"),
        StockReceiveSpec {
            receipt_id,
            warehouse_id: Some(w.base),
            book_id: other_book,
            accounting_date: day(),
            offset_account_number: "2999".into(),
            lines: vec![StockReceiveLineSpec {
                receipt_line_id: ids[0],
                item_id: w.item,
                location_id: None,
                uom: None,
                unit_cost: None,
            }],
            accrue_only: vec![],
        },
    )
    .await;
    let (code, reason) = refusal(&refused, "a put into stock in another book");
    assert_eq!(
        (code.as_str(), reason.as_str()),
        ("FORBIDDEN", "book_mismatch")
    );
    s4_check_unchanged(
        "a refused put into stock",
        &s4_counts(reg, t).await,
        &before,
    );

    // An order in a currency that is not the entity's.
    let foreign = s4_seed_po_in(reg, t, w, s4, "USD", &[(LineMix::StockA, 12, 4)]).await;
    let functional = scalar(
        reg,
        t,
        "SELECT functional_currency FROM legal_entity_profile LIMIT 1",
    )
    .await;
    assert_eq!(functional, "EUR");
    let before = s4_counts(reg, t).await;
    let refused = s4_receive(
        reg,
        t,
        &s4_spec(
            w,
            &foreign,
            Some(w.base),
            &format!("GRN-{n}-usd"),
            "RECEIPT",
            &[(0, 2)],
        ),
        &format!("s4-book-{n}-usd"),
    )
    .await;
    let (code, reason) = refusal(&refused, "a receipt for an order in another currency");
    assert_eq!(code, "FORBIDDEN");
    assert_eq!(reason, "po_currency_not_functional:USD:EUR");
    s4_check_unchanged("a refused receipt", &s4_counts(reg, t).await, &before);
}

/// A single-line movement keeps the identities it had before lines could be
/// numbered, and a legacy `procurement.match.receive` of one line, or of
/// several, gives each movement its own identity. A second receive command
/// for the same receipt adds no movement and no accrual.
///
/// Validates: Requirement 10.3.
pub async fn s4_single_line_movements_keep_their_identities(
    reg: &DbRegistry,
    t: &Tenant,
    w: &World,
    s4: &S4,
) {
    use core_lib::finance::inventory::digest as inv_digest;
    use core_lib::finance::inventory::types::IssueSpec;
    let n = s4.next();
    let wh = new_warehouse(reg, t, w, "ids").await;
    let ids = |what: &'static str| {
        let q = format!(
            "SELECT string_agg(movement_id || ',' || command_id, ';' ORDER BY seq) FROM inv_stock_movements \
             WHERE warehouse_id = '{wh}'"
        );
        async move {
            let rows = scalar(reg, t, &q).await;
            rows.split(';')
                .map(|r| {
                    let (m, c) = r.split_once(',').unwrap();
                    (m.parse::<Uuid>().unwrap(), c.parse::<Uuid>().unwrap(), what)
                })
                .collect::<Vec<_>>()
        }
    };
    committed(
        &receive(reg, t, w.item, wh, 5, w.book, &format!("s4-id-{n}-r")).await,
        "a receipt",
    );
    committed(
        &service::issue(
            reg,
            &t.ctx,
            &format!("s4-id-{n}-i"),
            IssueSpec {
                item_id: w.item,
                warehouse_id: wh,
                location_id: None,
                qty: dec(1),
                uom: None,
                reservation_id: None,
                accounting_date: day(),
                book_id: w.book,
                source_document_id: None,
                source_line_id: None,
                is_return: false,
                offset_account_number: None,
                slot: None,
            },
        )
        .await,
        "an issue",
    );
    committed(
        &service::adjust(
            reg,
            &t.ctx,
            &format!("s4-id-{n}-a"),
            count_spec(w, wh, AdjustmentKind::Qty, Some(-1), None, None),
        )
        .await,
        "an adjustment",
    );
    let movements = ids("single").await;
    assert_eq!(movements.len(), 3);
    for (movement, command, _) in &movements {
        assert_eq!(
            *movement,
            inv_digest::movement_identity(command, "movement:0"),
            "a single-line command names its movement as it always did"
        );
    }

    // The legacy receive command: one stock line, then two lines at once.
    let po = s4_seed_po(
        reg,
        t,
        w,
        s4,
        &[
            (LineMix::StockA, 4, 5),
            (LineMix::StockA, 4, 6),
            (LineMix::StockB, 2, 7),
        ],
    )
    .await;
    let spec = s4_spec(
        w,
        &po,
        Some(wh),
        &format!("GRN-{n}"),
        "RECEIPT",
        &[(0, 1), (1, 2), (2, 1)],
    );
    let recorded = committed(
        &po_service::record_receipt(reg, &t.ctx, &format!("s4-id-{n}-rec"), spec.record.clone())
            .await,
        "the receipt, recorded without stock",
    );
    let receipt_id = s4_receipt_id(&recorded);
    let line_ids = s4_line_ids(&recorded);
    let put = StockReceiveSpec {
        receipt_id,
        warehouse_id: Some(wh),
        book_id: w.book,
        accounting_date: day(),
        offset_account_number: "2999".into(),
        lines: vec![
            StockReceiveLineSpec {
                receipt_line_id: line_ids[0],
                item_id: w.item,
                location_id: None,
                uom: None,
                unit_cost: None,
            },
            StockReceiveLineSpec {
                receipt_line_id: line_ids[1],
                item_id: w.item,
                location_id: None,
                uom: None,
                unit_cost: None,
            },
            StockReceiveLineSpec {
                receipt_line_id: line_ids[2],
                item_id: s4.item_b,
                location_id: None,
                uom: Some("BOX".into()),
                unit_cost: None,
            },
        ],
        accrue_only: vec![],
    };
    let before = s4_counts(reg, t).await;
    let put_key = format!("s4-id-{n}-put");
    let r = committed(
        &match_service::receive_stock(reg, &t.ctx, &put_key, put.clone()).await,
        "three lines folded by the legacy command",
    );
    assert!(r["accrual_journal"].is_null(), "no accrual was asked for");
    let folded = r["movements"].as_array().unwrap();
    assert_eq!(folded.len(), 3);
    let distinct: std::collections::BTreeSet<&str> =
        folded.iter().map(|m| m.as_str().unwrap()).collect();
    assert_eq!(distinct.len(), 3, "each line has its own movement identity");
    assert_eq!(
        s4_counts(reg, t).await,
        s4_counts_plus(&before, [0, 3, 3, 1]),
        "one movement and one journal per line"
    );
    // The first line's movement is the single-line identity of this command.
    let command = scalar(
        reg,
        t,
        &format!(
            "SELECT command_id FROM inv_stock_movements WHERE movement_id = '{}'",
            folded[0].as_str().unwrap()
        ),
    )
    .await
    .parse::<Uuid>()
    .unwrap();
    assert_eq!(
        folded[0].as_str().unwrap().parse::<Uuid>().unwrap(),
        inv_digest::movement_identity(&command, "movement:0")
    );
    assert_eq!(
        folded[1].as_str().unwrap().parse::<Uuid>().unwrap(),
        inv_digest::movement_identity(&command, "movement:1")
    );
    // Replaying, and driving the receipt again under a new key, change nothing.
    let settled = s4_counts(reg, t).await;
    assert!(is_replay(
        &match_service::receive_stock(reg, &t.ctx, &put_key, put.clone()).await
    ));
    committed(
        &match_service::receive_stock(reg, &t.ctx, &format!("{put_key}-2"), put).await,
        "a second command for the same receipt",
    );
    assert_eq!(s4_counts(reg, t).await, settled);
}

/// The other entity's rows, in the same tenant schema.
pub struct S4Foreign {
    po: Uuid,
    po_line: Uuid,
    location: Uuid,
    book: Uuid,
    own_po: SeededPo,
}

pub async fn s4_foreign_setup(reg: &DbRegistry, t: &Tenant, w: &World, s4: &S4) -> S4Foreign {
    let id = Uuid::new_v4;
    let (vendor, cmd, po, po_line, location, book) = (id(), id(), id(), id(), id(), id());
    let other = w.foreign_entity;
    exec(
        reg,
        t,
        &format!(
            // A tenant schema holds one entity profile (the binding check reads
            // it), so the other entity's rows are inserted with foreign keys
            // off: they stand for a second entity whose profile lives elsewhere.
            "SET LOCAL session_replication_role = replica; \
             INSERT INTO books (id, entity_id, code, name, kind, lifecycle) \
             VALUES ('{book}', '{other}', 'OTHER', 'Their book', 'SECONDARY', 'DRAFT'); \
             INSERT INTO parties (party_id, entity_id, display_name, party_kind, created_command_id, created_by_kind, created_by_id) \
             VALUES ('{vendor}', '{other}', 'Their Vendor', 'ORGANIZATION', '{cmd}', 'USER', '{cmd}'); \
             INSERT INTO proc_purchase_orders (po_id, entity_id, party_id, po_ref, po_ref_norm, currency, committed_total, \
               committed_amount, lifecycle, created_command_id) \
             VALUES ('{po}', '{other}', '{vendor}', 'PO-THEIRS', 'PO-THEIRS', 'EUR', 9, 9, 'APPROVED', '{cmd}'); \
             INSERT INTO proc_po_lines (po_line_id, entity_id, po_id, seq, line_kind, description, ordered_qty, unit_price, \
               extended_amount, receivable_ceiling) \
             VALUES ('{po_line}', '{other}', '{po}', 1, 'GOODS', 'Their line', 9, 1, 9, 9); \
             INSERT INTO inv_locations (location_id, entity_id, warehouse_id, code, is_default, created_command_id) \
             VALUES ('{location}', '{other}', '{}', 'BIN2', false, '{cmd}')",
            w.foreign_warehouse
        ),
    )
    .await;
    // The order has goods in hand, so a return of it reaches the checks that
    // are under test instead of failing for having nothing to return.
    let own_po = s4_seed_po(
        reg,
        t,
        w,
        s4,
        &[(LineMix::StockA, 5, 2), (LineMix::Plain, 5, 3)],
    )
    .await;
    committed(
        &s4_receive(
            reg,
            t,
            &s4_spec(
                w,
                &own_po,
                Some(w.base),
                "P25-STOCKED",
                "RECEIPT",
                &[(0, 5), (1, 5)],
            ),
            "p25-stocked",
        )
        .await,
        "the order's goods",
    );
    S4Foreign {
        po,
        po_line,
        location,
        book,
        own_po,
    }
}

/// Property 25, receive part: `procurement.receipt.receive`, given a purchase
/// order, order line, warehouse, location or book of the other entity, is
/// refused `not_found` exactly as for a random id, and writes nothing.
///
/// Validates: Requirement 10.4.
pub async fn p25_receive_case(
    reg: &DbRegistry,
    t: &Tenant,
    w: &World,
    s4: &S4,
    foreign: &S4Foreign,
    random: Uuid,
    return_kind: bool,
) {
    let n = s4.next();
    let kind = if return_kind { "RETURN" } else { "RECEIPT" };
    // A receipt needs room on its order, or it parks for a tolerance decision
    // before anything is looked up; a return needs goods in hand.
    let fresh;
    let own = if return_kind {
        &foreign.own_po
    } else {
        fresh = s4_seed_po(
            reg,
            t,
            w,
            s4,
            &[(LineMix::StockA, 50, 2), (LineMix::Plain, 50, 3)],
        )
        .await;
        &fresh
    };
    // Each case names an id of the other entity and the same place with a
    // random id; the two refusals must read the same.
    type Edit = Box<dyn Fn(&mut ReceiptReceiveSpec, Uuid)>;
    let cases: Vec<(&str, Uuid, Edit)> = vec![
        ("po", foreign.po, Box::new(|s, id| s.record.po_id = id)),
        (
            "po line",
            foreign.po_line,
            Box::new(|s, id| s.record.lines[0].po_line_id = id),
        ),
        (
            "warehouse",
            w.foreign_warehouse,
            Box::new(|s, id| s.warehouse_id = Some(id)),
        ),
        (
            "location",
            foreign.location,
            Box::new(|s, id| s.location_id = Some(id)),
        ),
        ("book", foreign.book, Box::new(|s, id| s.book_id = id)),
    ];
    for (what, foreign_id, edit) in cases {
        let make = |id: Uuid| {
            let mut spec = s4_spec(
                w,
                own,
                Some(w.base),
                &format!("P25-{n}-{what}"),
                kind,
                &[(0, 1), (1, 1)],
            );
            edit(&mut spec, id);
            spec
        };
        let before = s4_counts(reg, t).await;
        let unknown = s4_receive(reg, t, &make(random), &format!("p25-{n}-{what}-u")).await;
        let other = s4_receive(reg, t, &make(foreign_id), &format!("p25-{n}-{what}-f")).await;
        let (uc, ur) = refusal(&unknown, &format!("an unknown {what} id"));
        let (fc, fr) = refusal(&other, &format!("another entity's {what} id"));
        assert_eq!(uc, "RESOURCE_NOT_FOUND", "{what}: {ur}");
        assert_eq!(fc, uc, "{what}: the same refusal code");
        assert_eq!(
            fr.replace(&foreign_id.to_string(), "ID"),
            ur.replace(&random.to_string(), "ID"),
            "{what}: the same wording, so no existence oracle across entities"
        );
        s4_check_unchanged(what, &s4_counts(reg, t).await, &before);
    }
}

impl P4Scenario {
    /// The container suite has no proptest, so it walks this space instead: every
    /// ordered pair of line kinds with two quantity mixes, parked or not, then
    /// a spread of longer receipts.
    pub fn all() -> Vec<P4Scenario> {
        let mut out = Vec::new();
        for a in 0..5u8 {
            for b in 0..5u8 {
                for (qa, qb) in [(1u8, 1u8), (2, 3)] {
                    for over_tolerance in [false, true] {
                        out.push(P4Scenario {
                            lines: vec![(LineMix::from_index(a), qa), (LineMix::from_index(b), qb)],
                            over_tolerance,
                        });
                    }
                }
            }
        }
        for lines in [
            [0u8, 1, 2, 3],
            [3, 2, 1, 0],
            [0, 0, 1, 1],
            [2, 4, 0, 1],
            [4, 3, 2, 4],
        ] {
            for over_tolerance in [false, true] {
                out.push(P4Scenario {
                    lines: lines
                        .iter()
                        .enumerate()
                        .map(|(i, k)| (LineMix::from_index(*k), 1 + u8::try_from(i).unwrap()))
                        .collect(),
                    over_tolerance,
                });
            }
        }
        out
    }
}

impl P5Scenario {
    /// Every operation sequence of length one to three, with the quantity and
    /// the line varying by position, then a few longer lives with other prices.
    pub fn all() -> Vec<P5Scenario> {
        let mut out = Vec::new();
        let ops = |codes: &[u8]| -> Vec<(u8, u8, u8)> {
            codes
                .iter()
                .enumerate()
                .map(|(i, k)| {
                    (
                        *k,
                        u8::try_from(i).unwrap(),
                        u8::try_from(i * 2 + 1).unwrap(),
                    )
                })
                .collect()
        };
        for a in 0..5u8 {
            out.push(P5Scenario {
                ops: ops(&[a]),
                prices: [3, 5, 7, 9],
            });
            for b in 0..5u8 {
                out.push(P5Scenario {
                    ops: ops(&[a, b]),
                    prices: [14, 1, 8, 2],
                });
                for c in 0..5u8 {
                    out.push(P5Scenario {
                        ops: ops(&[a, b, c]),
                        prices: [6, 11, 4, 13],
                    });
                }
            }
        }
        for (codes, prices) in [
            (&[0u8, 0, 1, 1, 2, 1][..], [9u8, 2, 5, 5]),
            (&[0, 1, 1, 1, 0, 3][..], [1, 14, 3, 7]),
            (&[2, 1, 0, 1, 2, 0][..], [4, 4, 12, 6]),
            (&[0, 2, 0, 1, 1, 1][..], [13, 7, 1, 10]),
            (&[0, 4, 1, 4, 0, 4][..], [8, 3, 6, 2]),
            (&[0, 0, 4, 4, 1, 4, 4][..], [5, 12, 2, 9]),
            (&[0, 2, 4, 1, 4, 4, 0][..], [11, 1, 14, 4]),
        ] {
            out.push(P5Scenario {
                ops: ops(codes),
                prices,
            });
        }
        out
    }
}

// ===========================================================================
// S5: bills from purchase orders and matching (requirements 3.6, 3.7)
// ===========================================================================

/// The book's match tolerance: the same percentage for price, none for
/// quantity.
async fn set_tolerance(reg: &DbRegistry, t: &Tenant, w: &World, key: &str, price_pct: &str) {
    committed(
        &match_service::set_match_policy(
            reg,
            &t.ctx,
            key,
            mty::MatchPolicySpec {
                book_id: Some(w.book),
                price_tolerance_pct: price_pct.parse().unwrap(),
                qty_tolerance_pct: Decimal::ZERO,
            },
        )
        .await,
        "match policy",
    );
}

/// A registered vendor bill: its ids and the bill lines in order.
struct Bill {
    bill_id: Uuid,
    header_id: Uuid,
    header_version: i64,
    lines: Vec<Uuid>,
}

/// Draft and register a bill from the order's vendor in the entity's currency,
/// one line per `(quantity, unit price, account)`.
async fn s5_register_bill(
    reg: &DbRegistry,
    t: &Tenant,
    w: &World,
    s4: &S4,
    tag: &str,
    lines: &[(i64, i64, Uuid)],
) -> Bill {
    let drafted = committed(
        &docs::draft_document(
            reg,
            &t.ctx,
            &format!("s5-draft-{tag}"),
            dty::DraftSpec {
                kind: dty::DocumentKind::Bill,
                party_id: s4.vendor,
                book_id: w.book,
                series_id: None,
                currency: "EUR".into(),
                payment_terms_id: None,
                due_date: None,
                original_header_id: None,
                independent_credit_reason: None,
                doc_discount_percent: None,
                doc_discount_amount: None,
                memo: "vendor bill".into(),
                source_channel: "API".into(),
                lines: lines
                    .iter()
                    .enumerate()
                    .map(|(i, (quantity, price, account))| dty::DraftLineSpec {
                        catalog_item_id: None,
                        description: format!("Billed line {}", i + 1),
                        quantity: format!("{quantity}.00000000"),
                        unit_price: format!("{price}.0000"),
                        uom_code: None,
                        discount_percent: None,
                        tax_code: None,
                        tax_mode: None,
                        account_id: Some(*account),
                        dimension_set_id: None,
                        source_line_ref: None,
                        tax: Default::default(),
                    })
                    .collect(),
                tax: Default::default(),
            },
        )
        .await,
        "the bill draft",
    );
    let header_id = json_uuid(&drafted["header_id"]);
    let header_version = drafted["row_version"].as_i64().unwrap();
    let registered = committed(
        &payables::register_bill(
            reg,
            &t.ctx,
            &format!("s5-register-{tag}"),
            pty::RegisterSpec {
                header_id,
                vendor_reference: format!("VND-{tag}"),
                vendor_invoice_date: AccountingDate::parse("2026-06-01").unwrap(),
                evidence_id: None,
                beneficiary_id: None,
                allow_ref_collision: false,
            },
        )
        .await,
        "the bill registration",
    );
    let bill_id = json_uuid(&registered["bill"]["bill_id"]);
    let ids = scalar(
        reg,
        t,
        &format!(
            "SELECT string_agg(line_id::text, ',' ORDER BY ordinal) \
             FROM commercial_lines_v2 WHERE header_id = '{header_id}'"
        ),
    )
    .await;
    Bill {
        bill_id,
        header_id,
        header_version,
        lines: ids.split(',').map(|id| id.parse().unwrap()).collect(),
    }
}

/// Match the bill's lines two-way to order lines: `(bill line index, order
/// line id)` pairs.
async fn s5_apply_match(
    reg: &DbRegistry,
    t: &Tenant,
    bill: &Bill,
    pairs: &[(usize, Uuid)],
    key: &str,
) -> Result<Execution, ProcurementError> {
    match_service::apply_match(
        reg,
        &t.ctx,
        &format!("s5-match-{key}"),
        mty::MatchApplySpec {
            bill_id: bill.bill_id,
            lines: pairs
                .iter()
                .map(|(line, po_line)| mty::MatchApplyLineSpec {
                    bill_line_id: bill.lines[*line],
                    po_line_id: *po_line,
                    mode: mty::MatchMode::TwoWay,
                    allocations: vec![],
                })
                .collect(),
        },
    )
    .await
}

/// Submit the bill for approval as the owner and approve it as the approver.
async fn s5_submit_and_approve(reg: &DbRegistry, t: &Tenant, bill: &Bill, key: &str) {
    committed(
        &payables::submit_bill(
            reg,
            &t.ctx,
            &format!("s5-submit-{key}"),
            pty::SubmitSpec {
                bill_id: bill.bill_id,
                accounting_date: day(),
            },
        )
        .await,
        "the bill submission",
    );
    committed(
        &payables::decide_bill(
            reg,
            &t.approver,
            &format!("s5-approve-{key}"),
            pty::DecideSpec {
                bill_id: bill.bill_id,
                decision: "APPROVE".into(),
                reason: None,
            },
        )
        .await,
        "the bill approval",
    );
}

async fn s5_post(
    reg: &DbRegistry,
    t: &Tenant,
    w: &World,
    bill: &Bill,
    key: &str,
) -> Result<Execution, PayableError> {
    payables::post_bill(
        reg,
        &t.ctx,
        key,
        pty::PostSpec {
            bill_id: bill.bill_id,
            header_id: bill.header_id,
            book_id: w.book,
            accounting_date: day(),
            expected_version: bill.header_version,
        },
    )
    .await
}

/// The quantity of an order line that matched bills have taken.
async fn s5_billed_qty(reg: &DbRegistry, t: &Tenant, po_line: Uuid) -> Decimal {
    scalar(
        reg,
        t,
        &format!("SELECT billed_qty FROM proc_po_lines WHERE po_line_id = '{po_line}'"),
    )
    .await
    .parse()
    .unwrap()
}

/// What posting a bill writes, as one comparable text: ledger journals, open
/// payable items, and the bill's own lifecycle.
async fn s5_bill_state(reg: &DbRegistry, t: &Tenant, bill: &Bill) -> String {
    scalar(
        reg,
        t,
        &format!(
            "SELECT (SELECT count(*) FROM book_journals) || ':' \
             || (SELECT count(*) FROM ap_open_items) || ':' \
             || (SELECT lifecycle FROM ap_bills WHERE bill_id = '{}')",
            bill.bill_id
        ),
    )
    .await
}

/// One generated bill: how far its price is above the order's, whether and
/// when it is matched, and what the approver decides about a parked match.
pub struct P6Scenario {
    /// Units above the order's price of 10. The policy allows 5 percent, so
    /// 0 is inside it and anything more is outside.
    pub over: u8,
    /// Whether the bill is matched to the order at all.
    pub matched: bool,
    /// Match before the bill is submitted and approved, or after.
    pub match_first: bool,
    /// What happens to a parked match: nothing, approve, reject.
    pub decision: u8,
}

impl P6Scenario {
    /// Every distinct life: matched or not, in or out of tolerance, matched
    /// before or after approval, and each decision.
    pub fn all() -> Vec<P6Scenario> {
        let mut out = vec![];
        for over in [0u8, 1, 4] {
            for matched in [false, true] {
                for match_first in [false, true] {
                    for decision in 0..3u8 {
                        out.push(P6Scenario {
                            over,
                            matched,
                            match_first,
                            decision,
                        });
                    }
                }
            }
        }
        out
    }
}

/// Property 6: a parked match blocks bill posting. A bill matched outside the
/// tolerance waits for an approver, and `payables.bill.post` is refused for it
/// (`match_pending:<match id>`, nothing written) until the match is approved
/// or rejected. A bill with no match, or a match inside the tolerance, posts.
///
/// Validates: Requirement 3.7.
pub async fn p6_case(reg: &DbRegistry, t: &Tenant, w: &World, s4: &S4, sc: &P6Scenario) {
    let n = s4.next();
    let tag = format!("p6-{n}");
    set_tolerance(reg, t, w, &format!("{tag}-policy"), "5.000000").await;
    let po = s4_seed_po(reg, t, w, s4, &[(LineMix::Plain, 5, 10)]).await;
    committed(
        &s4_receive(
            reg,
            t,
            &s4_spec(
                w,
                &po,
                Some(w.base),
                &format!("GRN-{tag}"),
                "RECEIPT",
                &[(0, 5)],
            ),
            &format!("{tag}-receive"),
        )
        .await,
        "the receipt",
    );
    let bill = s5_register_bill(
        reg,
        t,
        w,
        s4,
        &tag,
        &[(5, 10 + i64::from(sc.over), w.accts["2999"])],
    )
    .await;
    let parked = sc.matched && sc.over > 0;

    let mut match_id = None;
    let match_it = || async {
        let out = committed(
            &s5_apply_match(reg, t, &bill, &[(0, po.lines[0].id)], &tag).await,
            "the match",
        );
        assert_eq!(
            out["match"]["status"],
            if parked {
                "PENDING_TOLERANCE"
            } else {
                "APPLIED"
            }
        );
        json_uuid(&out["match"]["match_id"])
    };
    if sc.matched && sc.match_first {
        match_id = Some(match_it().await);
    }
    s5_submit_and_approve(reg, t, &bill, &tag).await;
    if sc.matched && !sc.match_first {
        match_id = Some(match_it().await);
    }

    let before = s5_bill_state(reg, t, &bill).await;
    let first = s5_post(reg, t, w, &bill, &format!("{tag}-post-1")).await;
    if parked {
        let match_id = match_id.expect("a parked match has an id");
        let (code, reason) = refusal(&first, "posting a bill whose match is parked");
        assert_eq!(code, "FORBIDDEN");
        assert_eq!(reason, format!("match_pending:{match_id}"));
        assert_eq!(
            s5_bill_state(reg, t, &bill).await,
            before,
            "a refused post writes no journal and opens no payable"
        );
        assert!(before.ends_with(":APPROVED"), "{before}");
        // The same refusal on every attempt while the match waits.
        let again = s5_post(reg, t, w, &bill, &format!("{tag}-post-2")).await;
        assert_eq!(
            refusal(&again, "a second post").1,
            format!("match_pending:{match_id}")
        );
        assert_eq!(s5_bill_state(reg, t, &bill).await, before);
        if sc.decision == 0 {
            let status = scalar(
                reg,
                t,
                &format!("SELECT status FROM proc_match_links WHERE match_id = '{match_id}'"),
            )
            .await;
            assert_eq!(status, "PENDING_TOLERANCE");
            return;
        }
        committed(
            &match_service::decide_match(
                reg,
                &t.approver,
                &format!("{tag}-decide"),
                mty::MatchDecideSpec {
                    match_id,
                    decision: if sc.decision == 1 {
                        "APPROVE"
                    } else {
                        "REJECT"
                    }
                    .into(),
                    reason: Some("reviewed".into()),
                },
            )
            .await,
            "the tolerance decision",
        );
        committed(
            &s5_post(reg, t, w, &bill, &format!("{tag}-post-3")).await,
            "the post after the decision",
        );
    } else {
        committed(&first, "a bill with no parked match");
    }
    // Posted: one more journal, one more payable item, and the bill says so.
    let counts = |state: &str| -> (i64, i64, String) {
        let mut parts = state.split(':');
        (
            parts.next().unwrap().parse().unwrap(),
            parts.next().unwrap().parse().unwrap(),
            parts.next().unwrap().to_string(),
        )
    };
    let (journals_before, items_before, _) = counts(&before);
    let (journals, items, lifecycle) = counts(&s5_bill_state(reg, t, &bill).await);
    assert_eq!(lifecycle, "POSTED");
    assert_eq!(items, items_before + 1, "the payable item opened");
    assert_eq!(journals, journals_before + 1, "the bill's journal posted");
}

fn opt_text(v: Option<&str>) -> Value {
    v.map_or_else(none, text)
}

/// `list_matches` parameters: entity, bill, order, status, cursor (created_at,
/// match_id), limit.
fn matches_params(
    entity: Uuid,
    bill: Option<&str>,
    po: Option<&str>,
    status: Option<&str>,
) -> Vec<Value> {
    vec![
        text(&entity.to_string()),
        opt_text(bill),
        opt_text(po),
        opt_text(status),
        none(),
        none(),
        limit(50),
    ]
}

/// The reads behind the bill and order screens of S5: a bill's match, the
/// lines of a match with their variances, the receipt lines a three-way match
/// can use, the tolerance policy, and the quantity of an order line that was
/// booked to goods received not invoiced. Every one is scoped to the entity,
/// and money and quantities come back as exact text.
pub async fn s5_match_reads_are_entity_scoped_and_report_state(
    reg: &DbRegistry,
    t: &Tenant,
    w: &World,
    s4: &S4,
) {
    let n = s4.next();
    let tag = format!("s5-reads-{n}");
    set_tolerance(reg, t, w, &format!("{tag}-policy"), "5.000000").await;
    let po = s4_seed_po(
        reg,
        t,
        w,
        s4,
        &[(LineMix::StockA, 10, 10), (LineMix::Plain, 10, 5)],
    )
    .await;
    committed(
        &s4_receive(
            reg,
            t,
            &s4_spec(
                w,
                &po,
                Some(w.base),
                &format!("GRN-{tag}"),
                "RECEIPT",
                &[(0, 6), (1, 6)],
            ),
            &format!("{tag}-receive"),
        )
        .await,
        "the receipt",
    );
    // A return takes from what was booked: 2 of line 2's booked 6 go back.
    committed(
        &s4_receive(
            reg,
            t,
            &s4_spec(
                w,
                &po,
                Some(w.base),
                &format!("RET-{tag}"),
                "RETURN",
                &[(1, 2)],
            ),
            &format!("{tag}-return"),
        )
        .await,
        "the return",
    );
    // A receipt recorded on its own books nothing to goods received not
    // invoiced, so it holds goods but no accrual.
    committed(
        &po_service::record_receipt(
            reg,
            &t.ctx,
            &format!("{tag}-bare"),
            ReceiptRecordSpec {
                po_id: po.id,
                doc_kind: "RECEIPT".into(),
                receipt_ref: format!("BARE-{tag}"),
                doc_date: day(),
                evidence_id: None,
                lines: vec![ReceiptLineSpec {
                    po_line_id: po.lines[0].id,
                    quantity: dec(2),
                }],
            },
        )
        .await,
        "the bare receipt",
    );
    let entity = w.entity;
    let order = po.id.to_string();

    // Order lines: held quantity and the part of it booked to GRNI.
    let order_lines = read(
        reg,
        t,
        "list_po_lines",
        vec![text(&entity.to_string()), text(&order), none(), limit(50)],
    )
    .await;
    let held: Vec<(&str, &str)> = order_lines
        .iter()
        .map(|l| {
            (
                l["net_received"].as_str().unwrap(),
                l["grni_qty"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        held,
        vec![("8", "6"), ("4", "4")],
        "the bare receipt holds goods but booked nothing; the return took 2 off line 2's held and booked quantity"
    );

    // One bill inside the tolerance, one outside it.
    let inside = s5_register_bill(
        reg,
        t,
        w,
        s4,
        &format!("{tag}-in"),
        &[(6, 10, w.accts["2999"])],
    )
    .await;
    let inside_match = committed(
        &s5_apply_match(
            reg,
            t,
            &inside,
            &[(0, po.lines[0].id)],
            &format!("{tag}-in"),
        )
        .await,
        "the match inside the tolerance",
    );
    assert_eq!(inside_match["match"]["status"], "APPLIED");
    let outside = s5_register_bill(
        reg,
        t,
        w,
        s4,
        &format!("{tag}-out"),
        &[(3, 6, w.accts["2999"])],
    )
    .await;
    let outside_match = committed(
        &s5_apply_match(
            reg,
            t,
            &outside,
            &[(0, po.lines[1].id)],
            &format!("{tag}-out"),
        )
        .await,
        "the match outside the tolerance",
    );
    assert_eq!(outside_match["match"]["status"], "PENDING_TOLERANCE");
    let (inside_id, outside_id) = (
        json_uuid(&inside_match["match"]["match_id"]).to_string(),
        json_uuid(&outside_match["match"]["match_id"]).to_string(),
    );

    // list_matches: by bill, by order and by status.
    let by_bill = read(
        reg,
        t,
        "list_matches",
        matches_params(entity, Some(&outside.bill_id.to_string()), None, None),
    )
    .await;
    assert_eq!(ids_of(&by_bill, "match_id"), vec![outside_id.clone()]);
    let row = &by_bill[0];
    assert_eq!(row["status"], "PENDING_TOLERANCE");
    assert_eq!(row["vendor_reference"], format!("VND-{tag}-out"));
    assert_eq!(row["vendor_name"], "Acme Supplies");
    assert_eq!(row["currency"], "EUR");
    assert_eq!(row["declared_total"], "18.0000");
    assert_eq!(row["line_count"], 1);
    assert_eq!(row["breach_count"], 1);
    assert_eq!(row["po_ids"], serde_json::json!([order.clone()]));
    assert!(row["work_item_id"].is_string());
    let by_order = read(
        reg,
        t,
        "list_matches",
        matches_params(entity, None, Some(&order), None),
    )
    .await;
    let mut both = ids_of(&by_order, "match_id");
    both.sort();
    let mut expected = vec![inside_id.clone(), outside_id.clone()];
    expected.sort();
    assert_eq!(both, expected);
    // Newest first.
    assert_eq!(by_order[0]["match_id"], outside_id);
    let applied = read(
        reg,
        t,
        "list_matches",
        matches_params(entity, None, Some(&order), Some("APPLIED")),
    )
    .await;
    assert_eq!(ids_of(&applied, "match_id"), vec![inside_id.clone()]);
    assert_eq!(applied[0]["breach_count"], 0);
    let no_such_order = read(
        reg,
        t,
        "list_matches",
        matches_params(entity, None, Some(&Uuid::new_v4().to_string()), None),
    )
    .await;
    assert!(no_such_order.is_empty());

    // list_match_lines: what the bill claimed, what receipts funded, variances.
    let lines = read(
        reg,
        t,
        "list_match_lines",
        vec![
            text(&entity.to_string()),
            text(&outside_id),
            none(),
            limit(50),
        ],
    )
    .await;
    assert_eq!(lines.len(), 1);
    let line = &lines[0];
    assert_eq!(line["mode"], "TWO_WAY");
    assert_eq!(line["bill_description"], "Billed line 1");
    assert_eq!(line["po_description"], "Line 2");
    assert_eq!(line["po_line_seq"], 2);
    assert_eq!(
        line["po_ref"],
        scalar(
            reg,
            t,
            &format!(
                "SELECT po_ref FROM proc_purchase_orders WHERE po_id = '{}'",
                po.id
            ),
        )
        .await
    );
    for (key, expected) in [
        ("declared_qty", "3"),
        ("billed_qty", "3"),
        ("qty_variance", "0"),
        ("qty_variance_pct", "0"),
        ("po_unit_price", "5"),
        ("bill_unit_price", "6"),
        ("price_variance", "1"),
        ("price_variance_pct", "20"),
        ("po_basis_amount", "15.0000"),
        ("bill_basis_amount", "18.0000"),
        ("tolerance_state", "BREACH"),
    ] {
        assert_eq!(line[key], expected, "{key}");
    }
    let inside_lines = read(
        reg,
        t,
        "list_match_lines",
        vec![
            text(&entity.to_string()),
            text(&inside_id),
            none(),
            limit(50),
        ],
    )
    .await;
    assert_eq!(inside_lines[0]["tolerance_state"], "WITHIN");
    assert_eq!(inside_lines[0]["price_variance"], "0");

    // list_receipt_lines: the receipts that can fund a bill, and what is left.
    let receipt_lines = read(
        reg,
        t,
        "list_receipt_lines",
        vec![
            text(&entity.to_string()),
            text(&order),
            none(),
            none(),
            none(),
            limit(50),
        ],
    )
    .await;
    let mut funds: Vec<(String, String, String, String)> = receipt_lines
        .iter()
        .map(|r| {
            (
                r["receipt_ref"].as_str().unwrap().to_string(),
                r["quantity"].as_str().unwrap().to_string(),
                r["consumed"].as_str().unwrap().to_string(),
                r["free"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    funds.sort();
    assert_eq!(
        funds,
        vec![
            (format!("BARE-{tag}"), "2".into(), "0".into(), "2".into()),
            (format!("GRN-{tag}"), "6".into(), "0".into(), "6".into()),
            (format!("GRN-{tag}"), "6".into(), "6".into(), "0".into()),
        ],
        "the first bill took 6 of line 1's receipts, oldest first; the parked match took nothing"
    );

    // The tolerance policy: the book's, else the entity-wide one, else none.
    let policy = read(
        reg,
        t,
        "match_policy",
        vec![text(&entity.to_string()), text(&w.book.to_string())],
    )
    .await;
    assert_eq!(policy.len(), 1);
    assert_eq!(policy[0]["scope"], "BOOK");
    assert_eq!(policy[0]["price_tolerance_pct"], "5");
    assert_eq!(policy[0]["qty_tolerance_pct"], "0");
    let other_book = Uuid::new_v4().to_string();
    let none_for_other_book = read(
        reg,
        t,
        "match_policy",
        vec![text(&entity.to_string()), text(&other_book)],
    )
    .await;
    assert!(none_for_other_book.is_empty(), "no entity-wide policy yet");
    committed(
        &match_service::set_match_policy(
            reg,
            &t.ctx,
            &format!("{tag}-wide"),
            mty::MatchPolicySpec {
                book_id: None,
                price_tolerance_pct: "2.5".parse().unwrap(),
                qty_tolerance_pct: "1".parse().unwrap(),
            },
        )
        .await,
        "the entity-wide policy",
    );
    let wide = read(
        reg,
        t,
        "match_policy",
        vec![text(&entity.to_string()), text(&other_book)],
    )
    .await;
    assert_eq!(
        (
            wide[0]["scope"].as_str(),
            wide[0]["price_tolerance_pct"].as_str()
        ),
        (Some("ENTITY"), Some("2.5"))
    );
    let own_book_still = read(
        reg,
        t,
        "match_policy",
        vec![text(&entity.to_string()), text(&w.book.to_string())],
    )
    .await;
    assert_eq!(
        own_book_still[0]["scope"], "BOOK",
        "the book's own policy wins"
    );
    let without_book = read(
        reg,
        t,
        "match_policy",
        vec![text(&entity.to_string()), none()],
    )
    .await;
    assert_eq!(without_book[0]["scope"], "ENTITY");

    // Another entity sees none of it, whatever ids it names.
    let foreign = w.foreign_entity;
    assert!(read(
        reg,
        t,
        "list_matches",
        matches_params(foreign, None, Some(&order), None)
    )
    .await
    .is_empty());
    assert!(read(
        reg,
        t,
        "list_matches",
        matches_params(foreign, Some(&outside.bill_id.to_string()), None, None),
    )
    .await
    .is_empty());
    assert!(read(
        reg,
        t,
        "list_match_lines",
        vec![
            text(&foreign.to_string()),
            text(&outside_id),
            none(),
            limit(50)
        ],
    )
    .await
    .is_empty());
    assert!(read(
        reg,
        t,
        "list_receipt_lines",
        vec![
            text(&foreign.to_string()),
            text(&order),
            none(),
            none(),
            none(),
            limit(50),
        ],
    )
    .await
    .is_empty());
    assert!(read(
        reg,
        t,
        "match_policy",
        vec![text(&foreign.to_string()), text(&w.book.to_string())],
    )
    .await
    .is_empty());
}
