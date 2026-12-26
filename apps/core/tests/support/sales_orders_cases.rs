//! Shared proofs for sales orders (roadmap Phase 6, `.kiro/specs/inventory-orders/`),
//! slice S6. A child module of `inventory_orders_cases.rs`, so it is included by
//! both `tests/inventory_orders_db.rs` (any Postgres, proptest drives the
//! generated scenarios) and `tests-container/tests/inventory_orders.rs` (Docker
//! suite, which walks the same scenario space exhaustively). It reuses that
//! file's tenant, world and plumbing. Slice S7 (deliveries, returns and the
//! invoice from an order) extends it in the child module
//! `sales_deliveries_cases.rs`.

use super::*;

/// Deliveries, returns and the invoice drafted from an order (slice S7).
#[path = "sales_deliveries_cases.rs"]
pub mod deliveries;

use core_lib::finance::sales::digest as sales_digest;
use core_lib::finance::sales::orders as sales_orders;
use core_lib::finance::sales::orders::{CounterDelta, CounterKind};
use core_lib::finance::sales::rows as sales_rows;
use core_lib::finance::sales::service as sales_service;
use core_lib::finance::sales::types as sty;
use core_lib::finance::sales::SalesError;
use rust_decimal::RoundingStrategy;

/// The migration under test, byte for byte.
const M3_SQL: &str =
    include_str!("../../migrations/tenant_template/src/m20261120_000402_sales_orders.sql");

impl LaneError for SalesError {
    fn code_of(&self) -> &str {
        self.code()
    }
    fn reason_of(&self) -> &str {
        self.reason()
    }
}

// ---------------------------------------------------------------------------
// setup: customers, a vendor-only party, catalog items, a second stocked site
// ---------------------------------------------------------------------------

/// What the S6 cases add to the world (built on a world with a costing policy
/// and opening stock): customers (one with a credit limit, one inactive), a
/// vendor that is no customer, catalog items linking the two stock items (the
/// second is bought and sold by the BOX of twelve), one catalog item that is
/// not stock, an inactive one, and an active tax code.
pub struct S6 {
    pub customer: Uuid,
    pub limited: Uuid,
    pub vendor: Uuid,
    pub inactive: Uuid,
    pub cat_stock: Uuid,
    pub cat_box: Uuid,
    pub cat_plain: Uuid,
    pub cat_off: Uuid,
    pub item_b: Uuid,
    pub tax_code: String,
    counter: AtomicU32,
}

impl S6 {
    fn next(&self) -> u32 {
        self.counter.fetch_add(1, Ordering::SeqCst)
    }
}

pub async fn s6_setup(reg: &DbRegistry, t: &Tenant, w: &World) -> S6 {
    let item_b = committed(
        &service::create_item(
            reg,
            &t.ctx,
            "s6-item-b",
            ItemCreateSpec {
                sku: "GAD-6".into(),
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
    committed(
        &receive(reg, t, item_b, w.base, 50, w.book, "s6-item-b-stock").await,
        "gadget stock",
    );
    let id = Uuid::new_v4;
    let (customer, limited, vendor, inactive, cmd) = (id(), id(), id(), id(), id());
    let (cat_stock, cat_box, cat_plain, cat_off) = (id(), id(), id(), id());
    exec(
        reg,
        t,
        &format!(
            "INSERT INTO parties (party_id, entity_id, display_name, party_kind, credit_limit, status, \
               created_command_id, created_by_kind, created_by_id) VALUES \
             ('{customer}', '{e}', 'Northwind Retail', 'ORGANIZATION', NULL, 'ACTIVE', '{cmd}', 'USER', '{cmd}'), \
             ('{limited}', '{e}', 'Limited Trading', 'ORGANIZATION', 1000, 'ACTIVE', '{cmd}', 'USER', '{cmd}'), \
             ('{vendor}', '{e}', 'Supplier Only', 'ORGANIZATION', NULL, 'ACTIVE', '{cmd}', 'USER', '{cmd}'), \
             ('{inactive}', '{e}', 'Dormant Customer', 'ORGANIZATION', NULL, 'INACTIVE', '{cmd}', 'USER', '{cmd}'); \
             INSERT INTO party_roles (party_role_id, entity_id, party_id, role, opened_command_id) VALUES \
             ('{}', '{e}', '{customer}', 'CUSTOMER', '{cmd}'), \
             ('{}', '{e}', '{limited}', 'CUSTOMER', '{cmd}'), \
             ('{}', '{e}', '{vendor}', 'VENDOR', '{cmd}'), \
             ('{}', '{e}', '{inactive}', 'CUSTOMER', '{cmd}'); \
             INSERT INTO catalog_items (catalog_item_id, entity_id, sku, label, status, inv_item_id) VALUES \
             ('{cat_stock}', '{e}', 'WID-6', 'Widget', 'ACTIVE', '{}'), \
             ('{cat_box}', '{e}', 'GAD-6', 'Gadget', 'ACTIVE', '{item_b}'), \
             ('{cat_plain}', '{e}', 'CBL-6', 'Cable', 'ACTIVE', NULL), \
             ('{cat_off}', '{e}', 'OLD-6', 'Retired', 'INACTIVE', NULL); \
             INSERT INTO tax_codes (code, name, jurisdiction, inclusive, components, is_active) VALUES \
             ('S6VAT', 'S6 VAT', 'US', false, '[{{\"name\":\"TP\",\"rate\":\"20\",\"account_number\":\"2300\"}}]', true)",
            id(),
            id(),
            id(),
            id(),
            w.item,
            e = w.entity,
        ),
    )
    .await;
    S6 {
        customer,
        limited,
        vendor,
        inactive,
        cat_stock,
        cat_box,
        cat_plain,
        cat_off,
        item_b,
        tax_code: "S6VAT".into(),
        counter: AtomicU32::new(1),
    }
}

/// A stocked site of its own: widgets and gadgets in the amounts given.
async fn s6_site(
    reg: &DbRegistry,
    t: &Tenant,
    w: &World,
    s6: &S6,
    label: &str,
    widgets: i64,
    gadgets: i64,
) -> Uuid {
    let site = new_warehouse(reg, t, w, label).await;
    let n = s6.next();
    if widgets > 0 {
        committed(
            &receive(
                reg,
                t,
                w.item,
                site,
                widgets,
                w.book,
                &format!("s6-{n}-wid"),
            )
            .await,
            "widget stock",
        );
    }
    if gadgets > 0 {
        committed(
            &receive(
                reg,
                t,
                s6.item_b,
                site,
                gadgets,
                w.book,
                &format!("s6-{n}-gad"),
            )
            .await,
            "gadget stock",
        );
    }
    site
}

// ---------------------------------------------------------------------------
// building orders
// ---------------------------------------------------------------------------

/// What a line sells.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    /// A widget, by the each.
    Stock,
    /// A gadget, by the box of twelve.
    Box,
    /// A cable: no stock behind it.
    Plain,
}

impl Kind {
    pub fn from_index(i: u8) -> Kind {
        match i % 3 {
            0 => Kind::Stock,
            1 => Kind::Box,
            _ => Kind::Plain,
        }
    }

    fn per(self) -> i64 {
        if self == Kind::Box {
            12
        } else {
            1
        }
    }

    fn is_stock(self) -> bool {
        self != Kind::Plain
    }
}

fn d(s: &str) -> Decimal {
    s.parse().unwrap()
}

fn line_spec(s6: &S6, kind: Kind, qty: i64, price: &str, discount: &str) -> sty::SalesLineSpec {
    let (catalog, uom, name) = match kind {
        Kind::Stock => (s6.cat_stock, None, "Widget"),
        Kind::Box => (s6.cat_box, Some("BOX".to_string()), "Gadget"),
        Kind::Plain => (s6.cat_plain, None, "Cable"),
    };
    sty::SalesLineSpec {
        catalog_item_id: Some(catalog),
        description: format!("{name} order line"),
        uom_code: uom,
        ordered_qty: dec(qty),
        unit_price: d(price),
        discount_percent: d(discount),
        tax_code: None,
    }
}

fn create_spec(
    w: &World,
    party: Uuid,
    lines: Vec<sty::SalesLineSpec>,
    warehouse: Option<Uuid>,
    reserve: bool,
    order_ref: Option<&str>,
) -> sty::SalesOrderCreateSpec {
    sty::SalesOrderCreateSpec {
        book_id: Some(w.book),
        party_id: party,
        order_ref: order_ref.map(str::to_string),
        order_date: day(),
        requested_date: None,
        currency: None,
        warehouse_id: warehouse,
        reserve_stock: reserve,
        memo: None,
        lines,
    }
}

fn update_spec(
    order: Uuid,
    version: i64,
    base: &sty::SalesOrderCreateSpec,
    lines: Vec<sty::SalesLineSpec>,
) -> sty::SalesOrderUpdateSpec {
    sty::SalesOrderUpdateSpec {
        sales_order_id: order,
        expected_version: version,
        party_id: base.party_id,
        order_ref: base.order_ref.clone(),
        order_date: base.order_date,
        requested_date: base.requested_date,
        warehouse_id: base.warehouse_id,
        reserve_stock: base.reserve_stock,
        memo: base.memo.clone(),
        lines,
    }
}

fn confirm_spec(order: Uuid, version: Option<i64>) -> sty::SalesOrderConfirmSpec {
    sty::SalesOrderConfirmSpec {
        sales_order_id: order,
        expected_version: version,
    }
}

fn cancel_spec(order: Uuid, version: Option<i64>) -> sty::SalesOrderCancelSpec {
    sty::SalesOrderCancelSpec {
        sales_order_id: order,
        expected_version: version,
        reason: Some("customer changed their mind".into()),
    }
}

fn close_spec(order: Uuid, version: Option<i64>) -> sty::SalesOrderCloseSpec {
    sty::SalesOrderCloseSpec {
        sales_order_id: order,
        expected_version: version,
        reason: None,
    }
}

async fn create(
    reg: &DbRegistry,
    t: &Tenant,
    spec: sty::SalesOrderCreateSpec,
    key: &str,
) -> Result<Execution, SalesError> {
    sales_service::create_order(reg, &t.ctx, key, spec).await
}

fn order_of(result: &Json) -> Uuid {
    json_uuid(&result["order"]["sales_order_id"])
}

/// A draft created and read back.
async fn new_order(
    reg: &DbRegistry,
    t: &Tenant,
    spec: sty::SalesOrderCreateSpec,
    key: &str,
) -> Uuid {
    order_of(&committed(
        &create(reg, t, spec, key).await,
        "create the order",
    ))
}

async fn confirm(
    reg: &DbRegistry,
    t: &Tenant,
    order: Uuid,
    key: &str,
) -> Result<Execution, SalesError> {
    sales_service::confirm_order(reg, &t.ctx, key, confirm_spec(order, None)).await
}

async fn order_and_lines(
    reg: &DbRegistry,
    t: &Tenant,
    order: Uuid,
) -> (sty::SalesOrder, Vec<sty::SalesLine>) {
    let tx = begin(reg, t).await;
    let header = sales_rows::get_order(&tx, &t.ctx.entity_id(), &order)
        .await
        .expect("read order")
        .expect("the order exists");
    let lines = sales_rows::list_lines(&tx, &order).await.expect("lines");
    tx.rollback().await.ok();
    (header, lines)
}

/// What a delivery step does to an order's counters, through the same function
/// the delivery commands call, in a transaction of its own.
async fn apply(
    reg: &DbRegistry,
    t: &Tenant,
    order: Uuid,
    kind: CounterKind,
    deltas: &[CounterDelta],
) -> Result<(), SalesError> {
    let tx = begin(reg, t).await;
    let entity = t.ctx.entity_id();
    let header = sales_rows::get_order_for_update(&tx, &entity, &order)
        .await?
        .ok_or_else(|| SalesError::not_found("sales_orders", order))?;
    match sales_orders::apply_counters(&tx, &entity, &header, kind, deltas, &Uuid::new_v4()).await {
        Ok(_) => {
            tx.commit().await.expect("commit");
            Ok(())
        }
        Err(e) => {
            tx.rollback().await.ok();
            Err(e)
        }
    }
}

fn line_id(order: Uuid, seq: usize) -> Uuid {
    sales_digest::line_identity(&order, i32::try_from(seq).unwrap())
}

fn delta(order: Uuid, seq: usize, qty: i64) -> CounterDelta {
    CounterDelta {
        sales_line_id: line_id(order, seq),
        qty: dec(qty),
    }
}

/// Everything an order changes, as one comparable string: the header, the
/// lines, the events, what is reserved at `site` and how many reservations
/// exist.
async fn snapshot(reg: &DbRegistry, t: &Tenant, order: Uuid, site: Option<Uuid>) -> String {
    let reserved = match site {
        Some(site) => format!(
            "(SELECT COALESCE(sum(qty_reserved), 0) FROM inv_stock_balances WHERE warehouse_id = '{site}')"
        ),
        None => "0".to_string(),
    };
    scalar(
        reg,
        t,
        &format!(
            "SELECT (SELECT row_version || ':' || lifecycle || ':' || event_seq || ':' \
                    || COALESCE(order_number, '-') || ':' || ordered_total FROM sales_orders \
                    WHERE sales_order_id = '{order}') \
             || '|' || COALESCE((SELECT string_agg(seq || ':' || ordered_qty || ':' || delivered_qty \
                    || ':' || returned_qty || ':' || cancelled_qty || ':' \
                    || COALESCE(inv_item_id::text, '-') || ':' || COALESCE(reservation_id::text, '-'), \
                    ',' ORDER BY seq) FROM sales_order_lines WHERE sales_order_id = '{order}'), '') \
             || '|' || (SELECT count(*) FROM sales_order_events WHERE sales_order_id = '{order}') \
             || '|' || {reserved} \
             || '|' || (SELECT count(*) FROM inv_reservations)"
        ),
    )
    .await
}

/// Row counts of every table the order commands write.
async fn counts(reg: &DbRegistry, t: &Tenant) -> String {
    scalar(
        reg,
        t,
        "SELECT (SELECT count(*) FROM sales_orders) || ':' \
         || (SELECT count(*) FROM sales_order_lines) || ':' \
         || (SELECT count(*) FROM sales_order_events) || ':' \
         || (SELECT COALESCE(sum(last_number), 0) FROM sales_order_counters) || ':' \
         || (SELECT count(*) FROM inv_reservations) || ':' \
         || (SELECT COALESCE(sum(qty_reserved), 0) FROM inv_stock_balances)",
    )
    .await
}

async fn reserved_at(reg: &DbRegistry, t: &Tenant, site: Uuid, item: Uuid) -> Decimal {
    d(&scalar(
        reg,
        t,
        &format!(
            "SELECT COALESCE((SELECT qty_reserved FROM inv_stock_balances \
             WHERE warehouse_id = '{site}' AND item_id = '{item}'), 0)"
        ),
    )
    .await)
}

async fn reservation_state(reg: &DbRegistry, t: &Tenant, reservation: Uuid) -> String {
    scalar(
        reg,
        t,
        &format!(
            "SELECT state || ':' || qty_outstanding FROM inv_reservations \
             WHERE reservation_id = '{reservation}'"
        ),
    )
    .await
}

fn reason_starts(r: &(String, String), code: &str, prefix: &str, what: &str) {
    assert_eq!(r.0, code, "{what}: {r:?}");
    assert!(
        r.1.starts_with(prefix),
        "{what}: {r:?} should start {prefix}"
    );
}

// ---------------------------------------------------------------------------
// the pure money rule
// ---------------------------------------------------------------------------

/// The same rule the invoice calculator applies, written out again here:
/// `round4(qty x price)` less `round4(that x pct / 100)`, half to even.
fn expected_net(qty: i64, price: &str, discount: &str) -> Decimal {
    let round4 = |v: Decimal| v.round_dp_with_strategy(4, RoundingStrategy::MidpointNearestEven);
    let extension = round4(dec(qty) * d(price));
    extension - round4(extension * d(discount) / dec(100))
}

// ---------------------------------------------------------------------------
// Property 7: sales-order quantity invariants
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Life {
    Draft,
    Confirmed,
    Partial,
    Delivered,
    Closed,
    Cancelled,
}

impl Life {
    fn name(self) -> &'static str {
        match self {
            Life::Draft => "DRAFT",
            Life::Confirmed => "CONFIRMED",
            Life::Partial => "PARTIALLY_DELIVERED",
            Life::Delivered => "DELIVERED",
            Life::Closed => "CLOSED",
            Life::Cancelled => "CANCELLED",
        }
    }

    fn is_live(self) -> bool {
        matches!(self, Life::Confirmed | Life::Partial | Life::Delivered)
    }
}

/// The model of one order line.
#[derive(Clone)]
struct Ml {
    kind: Kind,
    ordered: i64,
    delivered: i64,
    returned: i64,
    cancelled: i64,
    price: String,
    discount: &'static str,
}

impl Ml {
    fn net(&self) -> i64 {
        self.delivered - self.returned
    }

    fn outstanding(&self) -> i64 {
        self.ordered - self.cancelled - self.net()
    }

    fn extended(&self) -> Decimal {
        expected_net(self.ordered, &self.price, self.discount)
    }
}

/// The lifecycle of an order from its counters, written independently of the
/// lane.
fn derive(life: Life, lines: &[Ml]) -> Life {
    if !life.is_live() {
        return life;
    }
    let held = lines.iter().any(|l| l.net() > 0);
    let outstanding = lines.iter().any(|l| l.outstanding() > 0);
    match (held, outstanding) {
        (false, _) => Life::Confirmed,
        (true, true) => Life::Partial,
        (true, false) => Life::Delivered,
    }
}

/// One generated life of an order: its lines (kind, quantity), whether it
/// reserves stock, and a sequence of steps `(operation, line, quantity)`.
#[derive(Clone, Debug)]
pub struct P7Scenario {
    pub lines: Vec<(u8, u8)>,
    pub reserve: bool,
    pub ops: Vec<(u8, u8, u8)>,
}

const P7_DISCOUNTS: [&str; 3] = ["0", "10", "12.5"];

fn p7_lines(sc: &P7Scenario) -> Vec<Ml> {
    sc.lines
        .iter()
        .enumerate()
        .map(|(i, (kind, qty))| Ml {
            kind: Kind::from_index(*kind),
            ordered: 1 + i64::from(*qty % 6),
            delivered: 0,
            returned: 0,
            cancelled: 0,
            price: format!(
                "{}.{:02}",
                1 + (i * 7 + usize::from(*kind)) % 20,
                (i * 13) % 100
            ),
            discount: P7_DISCOUNTS[i % 3],
        })
        .collect()
}

fn p7_specs(s6: &S6, ml: &[Ml]) -> Vec<sty::SalesLineSpec> {
    ml.iter()
        .map(|l| line_spec(s6, l.kind, l.ordered, &l.price, l.discount))
        .collect()
}

/// Where one line's reservation is in the model.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Rs {
    Active,
    Consumed,
    Released,
}

impl Rs {
    fn name(self) -> &'static str {
        match self {
            Rs::Active => "ACTIVE",
            Rs::Consumed => "CONSUMED",
            Rs::Released => "RELEASED",
        }
    }
}

/// One line's reservation: its state and what it still holds, in base units.
#[derive(Clone, Copy, Debug)]
struct Res {
    state: Rs,
    outstanding: i64,
}

/// What a delivery does to the line's reservation, written independently of
/// the lane: a reservation that covers the quantity is drawn on (and consumed
/// when it empties); one that holds less is released and the line draws on
/// unreserved stock; one that is no longer active changes nothing.
fn res_after_delivery(res: &mut Option<Res>, base: i64) {
    if let Some(r) = res {
        if r.state == Rs::Active {
            if r.outstanding >= base {
                r.outstanding -= base;
                if r.outstanding == 0 {
                    r.state = Rs::Consumed;
                }
            } else {
                *r = Res {
                    state: Rs::Released,
                    outstanding: 0,
                };
            }
        }
    }
}

/// Cancel and close release what an order still holds in reservations.
fn res_after_end(res: &mut [Option<Res>]) {
    for r in res.iter_mut().flatten() {
        if r.state == Rs::Active {
            *r = Res {
                state: Rs::Released,
                outstanding: 0,
            };
        }
    }
}

/// One delivery the model has seen: its id and its lines.
#[derive(Clone)]
struct Dl {
    id: Uuid,
    lines: Vec<DlLine>,
}

/// One line of a model delivery: the order line index, the delivery line's id,
/// the quantity and how much of it has come back.
#[derive(Clone)]
struct DlLine {
    idx: usize,
    id: Uuid,
    qty: i64,
    returned: i64,
}

/// What the database must show for the order after every step.
#[allow(clippy::too_many_arguments)]
async fn p7_verify(
    reg: &DbRegistry,
    t: &Tenant,
    order: Uuid,
    site: Uuid,
    ml: &[Ml],
    life: Life,
    version: i64,
    confirmed: bool,
    res: &[Option<Res>],
    what: &str,
) {
    let (header, lines) = order_and_lines(reg, t, order).await;
    assert_eq!(header.lifecycle.as_str(), life.name(), "{what}: lifecycle");
    assert_eq!(header.row_version, version, "{what}: version");
    assert_eq!(lines.len(), ml.len(), "{what}: line count");
    let mut total = Decimal::ZERO;
    for (db, m) in lines.iter().zip(ml) {
        assert_eq!(db.ordered_qty, dec(m.ordered), "{what}: ordered");
        assert_eq!(db.delivered_qty, dec(m.delivered), "{what}: delivered");
        assert_eq!(db.returned_qty, dec(m.returned), "{what}: returned");
        assert_eq!(db.cancelled_qty, dec(m.cancelled), "{what}: cancelled");
        assert_eq!(db.extended_amount, m.extended(), "{what}: line money");
        total += db.extended_amount;
        // The invariants, from the stored counters alone.
        assert!(
            db.returned_qty <= db.delivered_qty,
            "{what}: returned <= delivered"
        );
        assert!(
            db.delivered_qty - db.returned_qty + db.cancelled_qty <= db.ordered_qty,
            "{what}: delivered - returned + cancelled <= ordered"
        );
        // The stock link is frozen at confirm and not before.
        if confirmed && m.kind.is_stock() {
            assert!(db.inv_item_id.is_some(), "{what}: stock link frozen");
            assert_eq!(
                db.base_qty_per_uom,
                Some(dec(m.kind.per())),
                "{what}: unit factor"
            );
        } else {
            assert!(db.inv_item_id.is_none(), "{what}: no stock link");
            assert!(db.base_qty_per_uom.is_none(), "{what}: no unit factor");
        }
    }
    assert_eq!(
        header.ordered_total, total,
        "{what}: the total is the lines' sum"
    );
    // The lifecycle is its derivation from the stored counters.
    let whole = |x: Decimal| -> i64 { x.normalize().to_string().parse().unwrap() };
    let from_db: Vec<Ml> = lines
        .iter()
        .zip(ml)
        .map(|(db, m)| Ml {
            delivered: whole(db.delivered_qty),
            returned: whole(db.returned_qty),
            cancelled: whole(db.cancelled_qty),
            ..m.clone()
        })
        .collect();
    assert_eq!(
        derive(life, &from_db),
        life,
        "{what}: lifecycle equals its derivation"
    );
    // The number is assigned at confirm, once, in the sequence's shape.
    match (&header.order_number, confirmed) {
        (Some(number), true) => {
            assert!(
                number.starts_with("SO-") && number[3..].chars().all(|c| c.is_ascii_digit()),
                "{what}: {number}"
            );
            let same = scalar(
                reg,
                t,
                &format!("SELECT count(*) FROM sales_orders WHERE order_number = '{number}'"),
            )
            .await;
            assert_eq!(same, "1", "{what}: the number is unique");
        }
        (None, false) => {}
        other => panic!("{what}: order number {other:?} against confirmed={confirmed}"),
    }
    assert_eq!(
        header.closed_at.is_some(),
        matches!(life, Life::Closed | Life::Cancelled),
        "{what}: close stamp"
    );
    // The journal is complete and gapless.
    let events = scalar(
        reg,
        t,
        &format!(
            "SELECT count(*) || ':' || COALESCE(max(seq), 0) || ':' || count(DISTINCT seq) \
             FROM sales_order_events WHERE sales_order_id = '{order}'"
        ),
    )
    .await;
    let n = header.event_seq;
    assert_eq!(events, format!("{n}:{n}:{n}"), "{what}: event journal");
    // Reservations: earmarked at confirm, drawn on by deliveries, released by
    // cancel and close, as the model says.
    let expected_reserved: i64 = res
        .iter()
        .flatten()
        .filter(|r| r.state == Rs::Active)
        .map(|r| r.outstanding)
        .sum();
    let held = scalar(
        reg,
        t,
        &format!(
            "SELECT COALESCE(sum(qty_reserved), 0) FROM inv_stock_balances WHERE warehouse_id = '{site}'"
        ),
    )
    .await;
    assert_eq!(
        d(&held),
        dec(expected_reserved),
        "{what}: reserved at the site"
    );
    for (db, expected) in lines.iter().zip(res) {
        match (expected, db.reservation_id) {
            (Some(r), Some(reservation)) => {
                let state = reservation_state(reg, t, reservation).await;
                let (name, outstanding) = state.split_once(':').unwrap();
                assert_eq!(name, r.state.name(), "{what}: reservation state");
                assert_eq!(
                    d(outstanding),
                    dec(r.outstanding),
                    "{what}: reserved qty outstanding"
                );
            }
            (None, None) => {}
            (expected, found) => panic!("{what}: reservation {found:?} but expected {expected:?}"),
        }
    }
}

/// Property 7: sales-order quantity invariants. Drives an order through a
/// generated sequence of confirm, deliveries, returns, cancel, close and draft
/// updates and, after every step, holds the stored order to a model: a step is
/// accepted exactly when the model allows it, a refused step changes nothing,
/// and whatever happened `returned <= delivered`,
/// `delivered - returned + cancelled <= ordered` and the lifecycle equals its
/// derivation from the counters.
///
/// Validates: Requirements 4.1, 4.2, 4.4.
pub async fn p7_case(reg: &DbRegistry, t: &Tenant, w: &World, s6: &S6, sc: &P7Scenario) {
    let n = s6.next();
    let site = s6_site(reg, t, w, s6, "p7", 10_000, 10_000).await;
    let mut ml = p7_lines(sc);
    let spec = create_spec(
        w,
        s6.customer,
        p7_specs(s6, &ml),
        Some(site),
        sc.reserve,
        None,
    );
    let order = new_order(reg, t, spec.clone(), &format!("p7-{n}-create")).await;
    let mut life = Life::Draft;
    let mut version = 1i64;
    let mut confirmed = false;
    // The model of each line's reservation and of every delivery made.
    let mut res: Vec<Option<Res>> = vec![None; ml.len()];
    let mut dels: Vec<Dl> = Vec::new();
    p7_verify(
        reg, t, order, site, &ml, life, version, confirmed, &res, "created",
    )
    .await;

    for (step, (op, li, q)) in sc.ops.iter().copied().enumerate() {
        let tag = format!("p7-{n}-{step}");
        let what = format!("step {step} op {} on {sc:?}", op % 6);
        let before = snapshot(reg, t, order, Some(site)).await;
        let stock_before = stock_state(reg, t, site).await;
        let idx = usize::from(li) % ml.len();
        let qty = i64::from(q % 6) + 1;
        let expected_version = (q % 3 == 0).then_some(version);
        match op % 6 {
            // confirm
            0 => {
                let r = sales_service::confirm_order(
                    reg,
                    &t.ctx,
                    &tag,
                    confirm_spec(order, expected_version),
                )
                .await;
                if life == Life::Draft {
                    committed(&r, &what);
                    life = Life::Confirmed;
                    version += 1;
                    confirmed = true;
                    if sc.reserve {
                        res = ml
                            .iter()
                            .map(|l| {
                                l.kind.is_stock().then(|| Res {
                                    state: Rs::Active,
                                    outstanding: l.ordered * l.kind.per(),
                                })
                            })
                            .collect();
                    }
                } else {
                    let got = refusal(&r, &what);
                    reason_starts(
                        &got,
                        "FORBIDDEN",
                        &format!("confirm_requires_draft:{}", life.name()),
                        &what,
                    );
                    assert_eq!(snapshot(reg, t, order, Some(site)).await, before, "{what}");
                }
            }
            // deliver
            1 => {
                // A real delivery: stock leaves, the reservation is drawn on,
                // the counters advance.
                let r = sales_service::record_delivery(
                    reg,
                    &t.ctx,
                    &tag,
                    p7_delivery_spec(w, order, site, idx + 1, qty),
                )
                .await;
                let allowed = matches!(life, Life::Confirmed | Life::Partial);
                if allowed && qty <= ml[idx].outstanding() {
                    let result = committed(&r, &what);
                    ml[idx].delivered += qty;
                    life = derive(life, &ml);
                    version += 1;
                    let base = qty * ml[idx].kind.per();
                    let reserved_before = reserved_total(&res);
                    res_after_delivery(&mut res[idx], base);
                    let reserved_delta = reserved_total(&res) - reserved_before;
                    dels.push(Dl {
                        id: json_uuid(&result["delivery"]["delivery_id"]),
                        lines: vec![DlLine {
                            idx,
                            id: json_uuid(&result["lines"][0]["delivery_line_id"]),
                            qty,
                            returned: 0,
                        }],
                    });
                    let drop = if ml[idx].kind.is_stock() { base } else { 0 };
                    assert_stock(
                        &format!("{what}: the stock that left, at cost"),
                        &stock_state(reg, t, site).await,
                        &stock_before,
                        -drop,
                        -drop * UNIT_COST,
                        reserved_delta,
                        1,
                    );
                } else {
                    let got = refusal(&r, &what);
                    if allowed {
                        reason_starts(
                            &got,
                            "INSUFFICIENT_RESIDUAL",
                            "delivery_exceeds_outstanding:",
                            &what,
                        );
                    } else {
                        reason_starts(
                            &got,
                            "FORBIDDEN",
                            &format!("order_not_deliverable:{}", life.name()),
                            &what,
                        );
                    }
                    assert_eq!(snapshot(reg, t, order, Some(site)).await, before, "{what}");
                    assert_eq!(stock_state(reg, t, site).await, stock_before, "{what}");
                }
            }
            // return
            2 => {
                // Against the latest delivery of the line; with none, against
                // a delivery that does not exist.
                let target = dels
                    .iter()
                    .rev()
                    .find_map(|dl| dl.lines.iter().find(|l| l.idx == idx).map(|l| (dl, l)));
                let r = match target {
                    Some((dl, line)) => {
                        sales_service::return_delivery(
                            reg,
                            &t.ctx,
                            &tag,
                            p7_return_spec(w, dl.id, line.id, qty),
                        )
                        .await
                    }
                    None => {
                        sales_service::return_delivery(
                            reg,
                            &t.ctx,
                            &tag,
                            p7_return_spec(w, Uuid::new_v4(), Uuid::new_v4(), qty),
                        )
                        .await
                    }
                };
                let allowed = life.is_live() || life == Life::Closed;
                match target {
                    Some((_, line)) if allowed && qty <= line.qty - line.returned => {
                        let target_id = line.id;
                        committed(&r, &what);
                        ml[idx].returned += qty;
                        life = derive(life, &ml);
                        version += 1;
                        for dl in dels.iter_mut() {
                            for l in dl.lines.iter_mut().filter(|l| l.id == target_id) {
                                l.returned += qty;
                            }
                        }
                        let back = if ml[idx].kind.is_stock() {
                            qty * ml[idx].kind.per()
                        } else {
                            0
                        };
                        assert_stock(
                            &format!("{what}: the stock that came back, at the value it left with"),
                            &stock_state(reg, t, site).await,
                            &stock_before,
                            back,
                            back * UNIT_COST,
                            0,
                            1,
                        );
                    }
                    None => {
                        let got = refusal(&r, &what);
                        assert_eq!(got.0, "RESOURCE_NOT_FOUND", "{what}: {got:?}");
                        assert_eq!(snapshot(reg, t, order, Some(site)).await, before, "{what}");
                        assert_eq!(stock_state(reg, t, site).await, stock_before, "{what}");
                    }
                    Some(_) => {
                        let got = refusal(&r, &what);
                        if allowed {
                            reason_starts(
                                &got,
                                "INSUFFICIENT_RESIDUAL",
                                "return_exceeds_delivered:",
                                &what,
                            );
                        } else {
                            reason_starts(
                                &got,
                                "FORBIDDEN",
                                &format!("order_not_returnable:{}", life.name()),
                                &what,
                            );
                        }
                        assert_eq!(snapshot(reg, t, order, Some(site)).await, before, "{what}");
                        assert_eq!(stock_state(reg, t, site).await, stock_before, "{what}");
                    }
                }
            }
            // cancel
            3 => {
                let r = sales_service::cancel_order(
                    reg,
                    &t.ctx,
                    &tag,
                    cancel_spec(order, expected_version),
                )
                .await;
                if matches!(life, Life::Draft | Life::Confirmed) {
                    committed(&r, &what);
                    for l in ml.iter_mut() {
                        l.cancelled += l.outstanding();
                    }
                    life = Life::Cancelled;
                    version += 1;
                    res_after_end(&mut res);
                } else {
                    let got = refusal(&r, &what);
                    reason_starts(
                        &got,
                        "FORBIDDEN",
                        &format!("cancel_not_allowed:{}", life.name()),
                        &what,
                    );
                    assert_eq!(snapshot(reg, t, order, Some(site)).await, before, "{what}");
                }
            }
            // close short
            4 => {
                let r = sales_service::close_order(
                    reg,
                    &t.ctx,
                    &tag,
                    close_spec(order, expected_version),
                )
                .await;
                if matches!(life, Life::Partial | Life::Delivered) {
                    committed(&r, &what);
                    for l in ml.iter_mut() {
                        l.cancelled += l.outstanding();
                    }
                    life = Life::Closed;
                    version += 1;
                    res_after_end(&mut res);
                } else {
                    let got = refusal(&r, &what);
                    reason_starts(
                        &got,
                        "FORBIDDEN",
                        &format!("close_requires_delivery:{}", life.name()),
                        &what,
                    );
                    assert_eq!(snapshot(reg, t, order, Some(site)).await, before, "{what}");
                }
            }
            // update a draft
            _ => {
                let stale = q % 2 == 0;
                let mut next = ml.clone();
                for (i, l) in next.iter_mut().enumerate() {
                    l.ordered = 1 + i64::from((q + u8::try_from(i).unwrap()) % 6);
                }
                let r = sales_service::update_order(
                    reg,
                    &t.ctx,
                    &tag,
                    update_spec(
                        order,
                        if stale { version - 1 } else { version },
                        &spec,
                        p7_specs(s6, &next),
                    ),
                )
                .await;
                if life == Life::Draft && !stale {
                    committed(&r, &what);
                    ml = next;
                    version += 1;
                } else {
                    let got = refusal(&r, &what);
                    if life == Life::Draft {
                        assert_eq!(got.0, "VERSION_CONFLICT", "{what}: {got:?}");
                    } else {
                        reason_starts(
                            &got,
                            "FORBIDDEN",
                            &format!("update_requires_draft:{}", life.name()),
                            &what,
                        );
                    }
                    assert_eq!(snapshot(reg, t, order, Some(site)).await, before, "{what}");
                }
            }
        }
        p7_verify(
            reg, t, order, site, &ml, life, version, confirmed, &res, &what,
        )
        .await;
    }
}

/// A one-line delivery spec of the order's line `seq` from `site`.
fn p7_delivery_spec(
    w: &World,
    order: Uuid,
    site: Uuid,
    seq: usize,
    qty: i64,
) -> sty::DeliveryRecordSpec {
    sty::DeliveryRecordSpec {
        sales_order_id: order,
        book_id: w.book,
        delivery_ref: None,
        delivery_date: day(),
        warehouse_id: site,
        release_reservations: false,
        lines: vec![sty::DeliveryLineSpec {
            sales_line_id: line_id(order, seq),
            qty: dec(qty),
            location_id: None,
        }],
    }
}

/// A one-line return spec of a delivery line.
fn p7_return_spec(
    w: &World,
    delivery: Uuid,
    delivery_line: Uuid,
    qty: i64,
) -> sty::DeliveryReturnSpec {
    sty::DeliveryReturnSpec {
        delivery_id: delivery,
        book_id: w.book,
        delivery_ref: None,
        return_date: day(),
        lines: vec![sty::DeliveryReturnLineSpec {
            delivery_line_id: delivery_line,
            qty: dec(qty),
        }],
    }
}

/// What a site's stock looks like: movements, physical quantity, value and
/// reserved quantity, and the journals of the book, as one comparable string.
async fn stock_state(reg: &DbRegistry, t: &Tenant, site: Uuid) -> String {
    scalar(
        reg,
        t,
        &format!(
            "SELECT (SELECT count(*) FROM inv_stock_movements WHERE warehouse_id = '{site}') \
             || ':' || COALESCE((SELECT sum(qty_physical) FROM inv_stock_balances WHERE warehouse_id = '{site}'), 0) \
             || ':' || COALESCE((SELECT sum(value) FROM inv_stock_balances WHERE warehouse_id = '{site}'), 0) \
             || ':' || COALESCE((SELECT sum(qty_reserved) FROM inv_stock_balances WHERE warehouse_id = '{site}'), 0) \
             || ':' || (SELECT count(*) FROM book_journals)"
        ),
    )
    .await
}

/// Assert that `stock_state` moved from `before` to `actual` by exactly the
/// physical quantity, value and reserved quantity given, and by `movements`
/// movements with one journal each (a step that moves no stock writes neither).
fn assert_stock(
    what: &str,
    actual: &str,
    before: &str,
    qty: i64,
    value: i64,
    reserved: i64,
    movements: i64,
) {
    let parse = |s: &str| -> Vec<Decimal> { s.split(':').map(d).collect() };
    let (a, b) = (parse(actual), parse(before));
    let moved = if qty == 0 && value == 0 { 0 } else { movements };
    assert_eq!(a[0] - b[0], dec(moved), "{what}: movements written");
    assert_eq!(a[1] - b[1], dec(qty), "{what}: physical quantity");
    assert_eq!(a[2] - b[2], dec(value), "{what}: stock value");
    assert_eq!(a[3] - b[3], dec(reserved), "{what}: reserved quantity");
    assert_eq!(a[4] - b[4], dec(moved), "{what}: journals written");
}

/// What the model's reservations hold in all, in base units.
fn reserved_total(res: &[Option<Res>]) -> i64 {
    res.iter()
        .flatten()
        .filter(|r| r.state == Rs::Active)
        .map(|r| r.outstanding)
        .sum()
}

impl P7Scenario {
    /// The container suite has no proptest, so it walks this space instead:
    /// every pair of steps from a draft, every order of the five order-moving
    /// steps from a confirmed order, with one, two and three lines, then a
    /// spread of longer lives. Every shape reserves stock in half the cases.
    pub fn all() -> Vec<P7Scenario> {
        let mut out = Vec::new();
        let lines_sets: [&[(u8, u8)]; 4] = [
            &[(0, 3)],
            &[(0, 2), (1, 4)],
            &[(1, 1), (2, 5), (0, 3)],
            &[(2, 2), (2, 4)],
        ];
        for (i, lines) in lines_sets.iter().enumerate() {
            for a in 0..6u8 {
                for b in 0..6u8 {
                    out.push(P7Scenario {
                        lines: lines.to_vec(),
                        reserve: (a + b + u8::try_from(i).unwrap()) % 2 == 0,
                        ops: vec![(a, 0, 1), (b, 1, 2)],
                    });
                }
            }
        }
        // Confirm first, then every sequence of three over deliver, return,
        // cancel and close with quantities that sometimes overshoot.
        for a in 1..5u8 {
            for b in 1..5u8 {
                for c in 1..5u8 {
                    for (qa, qb, qc) in [(2u8, 1u8, 0u8), (5, 4, 3)] {
                        out.push(P7Scenario {
                            lines: vec![(0, 3), (1, 2)],
                            reserve: (a + b + c) % 2 == 1,
                            ops: vec![(0, 0, 3), (a, 0, qa), (b, 1, qb), (c, 0, qc)],
                        });
                    }
                }
            }
        }
        for (reserve, ops) in [
            (
                true,
                vec![
                    (0u8, 0u8, 1u8),
                    (1, 0, 2),
                    (1, 1, 1),
                    (2, 0, 1),
                    (1, 0, 4),
                    (4, 0, 0),
                    (2, 1, 0),
                    (2, 1, 5),
                ],
            ),
            (
                false,
                vec![
                    (5, 0, 1),
                    (5, 1, 2),
                    (0, 0, 0),
                    (5, 0, 3),
                    (1, 1, 5),
                    (1, 0, 5),
                    (4, 0, 1),
                ],
            ),
            (
                true,
                vec![
                    (0, 0, 3),
                    (1, 0, 5),
                    (1, 1, 5),
                    (1, 0, 5),
                    (2, 1, 2),
                    (3, 0, 0),
                    (4, 0, 0),
                ],
            ),
            (
                true,
                vec![
                    (5, 0, 1),
                    (0, 0, 4),
                    (5, 0, 2),
                    (3, 0, 2),
                    (0, 0, 2),
                    (4, 0, 2),
                ],
            ),
        ] {
            out.push(P7Scenario {
                lines: vec![(0, 5), (1, 3), (2, 2)],
                reserve,
                ops,
            });
        }
        out
    }
}

// ---------------------------------------------------------------------------
// Property 25 (order part): writes refuse another entity's ids
// ---------------------------------------------------------------------------

/// The other entity's rows, in the same tenant schema.
pub struct S6Foreign {
    party: Uuid,
    catalog: Uuid,
    order: Uuid,
    line: Uuid,
    book: Uuid,
}

pub async fn s6_foreign_setup(reg: &DbRegistry, t: &Tenant, w: &World) -> S6Foreign {
    let id = Uuid::new_v4;
    let (party, cmd, catalog, order, line, book) = (id(), id(), id(), id(), id(), id());
    let other = w.foreign_entity;
    exec(
        reg,
        t,
        &format!(
            // A tenant schema holds one entity profile, so the other entity's
            // rows are inserted with foreign keys and triggers off: they stand
            // for a second entity whose profile lives elsewhere.
            "SET LOCAL session_replication_role = replica; \
             INSERT INTO books (id, entity_id, code, name, kind, lifecycle) \
             VALUES ('{book}', '{other}', 'OTHER6', 'Their book', 'SECONDARY', 'DRAFT'); \
             INSERT INTO parties (party_id, entity_id, display_name, party_kind, created_command_id, created_by_kind, created_by_id) \
             VALUES ('{party}', '{other}', 'Their Customer', 'ORGANIZATION', '{cmd}', 'USER', '{cmd}'); \
             INSERT INTO party_roles (party_role_id, entity_id, party_id, role, opened_command_id) \
             VALUES ('{}', '{other}', '{party}', 'CUSTOMER', '{cmd}'); \
             INSERT INTO catalog_items (catalog_item_id, entity_id, sku, label) \
             VALUES ('{catalog}', '{other}', 'THEIRS-6', 'Theirs'); \
             INSERT INTO sales_orders (sales_order_id, entity_id, book_id, party_id, order_date, currency, \
               lifecycle, ordered_total, created_command_id, created_by_kind, created_by_id) \
             VALUES ('{order}', '{other}', '{book}', '{party}', '2026-06-15', 'EUR', 'DRAFT', 9, '{cmd}', 'USER', '{cmd}'); \
             INSERT INTO sales_order_lines (sales_line_id, entity_id, sales_order_id, seq, description, \
               ordered_qty, unit_price, extended_amount) \
             VALUES ('{line}', '{other}', '{order}', 1, 'Their line', 9, 1, 9)",
            id(),
        ),
    )
    .await;
    S6Foreign {
        party,
        catalog,
        order,
        line,
        book,
    }
}

/// One way to hand a command an id of another entity.
#[derive(Clone, Copy)]
enum Probe {
    CreateCustomer,
    CreateWarehouse,
    CreateBook,
    CreateCatalogItem,
    UpdateOrder,
    UpdateCustomer,
    UpdateWarehouse,
    UpdateCatalogItem,
    ConfirmOrder,
    CancelOrder,
    CloseOrder,
}

impl Probe {
    const ALL: [Probe; 11] = [
        Probe::CreateCustomer,
        Probe::CreateWarehouse,
        Probe::CreateBook,
        Probe::CreateCatalogItem,
        Probe::UpdateOrder,
        Probe::UpdateCustomer,
        Probe::UpdateWarehouse,
        Probe::UpdateCatalogItem,
        Probe::ConfirmOrder,
        Probe::CancelOrder,
        Probe::CloseOrder,
    ];

    fn name(self) -> &'static str {
        match self {
            Probe::CreateCustomer => "create: customer",
            Probe::CreateWarehouse => "create: warehouse",
            Probe::CreateBook => "create: book",
            Probe::CreateCatalogItem => "create: catalog item",
            Probe::UpdateOrder => "update: order",
            Probe::UpdateCustomer => "update: customer",
            Probe::UpdateWarehouse => "update: warehouse",
            Probe::UpdateCatalogItem => "update: catalog item",
            Probe::ConfirmOrder => "confirm: order",
            Probe::CancelOrder => "cancel: order",
            Probe::CloseOrder => "close: order",
        }
    }

    /// The other entity's id this probe swaps in.
    fn foreign_id(self, w: &World, f: &S6Foreign) -> Uuid {
        match self {
            Probe::CreateCustomer | Probe::UpdateCustomer => f.party,
            Probe::CreateWarehouse | Probe::UpdateWarehouse => w.foreign_warehouse,
            Probe::CreateBook => f.book,
            Probe::CreateCatalogItem | Probe::UpdateCatalogItem => f.catalog,
            Probe::UpdateOrder | Probe::ConfirmOrder | Probe::CancelOrder | Probe::CloseOrder => {
                f.order
            }
        }
    }
}

/// Run `probe` with `id` in the place under test, everything else valid.
async fn run_probe(
    reg: &DbRegistry,
    t: &Tenant,
    base: &sty::SalesOrderCreateSpec,
    draft: Uuid,
    probe: Probe,
    id: Uuid,
    key: &str,
) -> Result<Execution, SalesError> {
    let create_with = |edit: &dyn Fn(&mut sty::SalesOrderCreateSpec)| {
        let mut spec = base.clone();
        edit(&mut spec);
        spec
    };
    let update_with = |edit: &dyn Fn(&mut sty::SalesOrderUpdateSpec)| {
        let mut spec = update_spec(draft, 1, base, base.lines.clone());
        edit(&mut spec);
        spec
    };
    match probe {
        Probe::CreateCustomer => create(reg, t, create_with(&|s| s.party_id = id), key).await,
        Probe::CreateWarehouse => {
            create(reg, t, create_with(&|s| s.warehouse_id = Some(id)), key).await
        }
        Probe::CreateBook => create(reg, t, create_with(&|s| s.book_id = Some(id)), key).await,
        Probe::CreateCatalogItem => {
            create(
                reg,
                t,
                create_with(&|s| s.lines[0].catalog_item_id = Some(id)),
                key,
            )
            .await
        }
        Probe::UpdateOrder => {
            let spec = update_with(&|s| s.sales_order_id = id);
            sales_service::update_order(reg, &t.ctx, key, spec).await
        }
        Probe::UpdateCustomer => {
            let spec = update_with(&|s| s.party_id = id);
            sales_service::update_order(reg, &t.ctx, key, spec).await
        }
        Probe::UpdateWarehouse => {
            let spec = update_with(&|s| s.warehouse_id = Some(id));
            sales_service::update_order(reg, &t.ctx, key, spec).await
        }
        Probe::UpdateCatalogItem => {
            let spec = update_with(&|s| s.lines[1].catalog_item_id = Some(id));
            sales_service::update_order(reg, &t.ctx, key, spec).await
        }
        Probe::ConfirmOrder => {
            sales_service::confirm_order(reg, &t.ctx, key, confirm_spec(id, None)).await
        }
        Probe::CancelOrder => {
            sales_service::cancel_order(reg, &t.ctx, key, cancel_spec(id, None)).await
        }
        Probe::CloseOrder => {
            sales_service::close_order(reg, &t.ctx, key, close_spec(id, None)).await
        }
    }
}

/// Property 25, order part: every `sales.order.*` command, given a customer,
/// warehouse, catalog item, book or order of the other entity, is refused
/// `not_found` exactly as for a random id, and writes nothing.
///
/// Validates: Requirement 10.4.
pub async fn p25_orders_case(
    reg: &DbRegistry,
    t: &Tenant,
    w: &World,
    s6: &S6,
    foreign: &S6Foreign,
    random: Uuid,
) {
    let n = s6.next();
    let site = s6_site(reg, t, w, s6, "p25", 100, 100).await;
    let base = create_spec(
        w,
        s6.customer,
        vec![
            line_spec(s6, Kind::Stock, 2, "5", "0"),
            line_spec(s6, Kind::Plain, 1, "3", "0"),
        ],
        Some(site),
        false,
        None,
    );
    let draft = new_order(reg, t, base.clone(), &format!("p25-{n}-draft")).await;
    for probe in Probe::ALL {
        let what = probe.name();
        let foreign_id = probe.foreign_id(w, foreign);
        let before = counts(reg, t).await;
        let unknown = run_probe(
            reg,
            t,
            &base,
            draft,
            probe,
            random,
            &format!("p25-{n}-{what}-u"),
        )
        .await;
        let other = run_probe(
            reg,
            t,
            &base,
            draft,
            probe,
            foreign_id,
            &format!("p25-{n}-{what}-f"),
        )
        .await;
        assert_eq!(counts(reg, t).await, before, "{what}: nothing written");
        let (uc, ur) = refusal(&unknown, &format!("{what}: an unknown id"));
        let (fc, fr) = refusal(&other, &format!("{what}: another entity's id"));
        assert_eq!(uc, "RESOURCE_NOT_FOUND", "{what}: {ur}");
        assert_eq!(fc, uc, "{what}: the same refusal code");
        assert_eq!(
            fr.replace(&foreign_id.to_string(), "ID"),
            ur.replace(&random.to_string(), "ID"),
            "{what}: the same wording, so no existence oracle across entities"
        );
    }
    // The other entity's order is untouched.
    assert_eq!(
        scalar(
            reg,
            t,
            &format!(
                "SELECT lifecycle || ':' || row_version FROM sales_orders WHERE sales_order_id = '{}'",
                foreign.order
            )
        )
        .await,
        "DRAFT:1"
    );
}

// ---------------------------------------------------------------------------
// the order commands, one behaviour at a time
// ---------------------------------------------------------------------------

/// Create and update: what is refused, exact money, the version check.
///
/// Validates: Requirements 4.1, 4.2.
pub async fn s6_create_and_update_validate_and_version(
    reg: &DbRegistry,
    t: &Tenant,
    w: &World,
    s6: &S6,
) {
    let lines = || {
        vec![
            line_spec(s6, Kind::Stock, 3, "19.99", "10"),
            line_spec(s6, Kind::Box, 2, "100", "12.5"),
            line_spec(s6, Kind::Plain, 5, "0.125", "0"),
        ]
    };
    let spec = create_spec(
        w,
        s6.customer,
        lines(),
        Some(w.base),
        false,
        Some(" po-77 "),
    );
    let r = create(reg, t, spec.clone(), "s6-create").await;
    let result = committed(&r, "create");
    let order = order_of(&result);
    assert_eq!(result["order"]["lifecycle"], "DRAFT");
    assert!(
        result["order"]["order_number"].is_null(),
        "no number before confirm"
    );
    assert_eq!(result["order"]["currency"], "EUR");
    assert_eq!(
        result["order"]["order_ref"], "po-77",
        "the reference is trimmed"
    );
    assert_eq!(result["order"]["row_version"], 1);
    assert_eq!(result["deduplicated"], false);
    // 3 x 19.99 = 59.97 less 10% (5.997) = 53.973; 2 x 100 less 12.5% = 175; 5 x 0.125 = 0.625.
    let money: Vec<&str> = result["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["extended_amount"].as_str().unwrap())
        .collect();
    assert_eq!(money, ["53.9730", "175.0000", "0.6250"]);
    assert_eq!(result["order"]["ordered_total"], "229.5980");
    assert_eq!(result["lines"][0]["unit_price"], "19.99");
    assert_eq!(result["lines"][0]["ordered_qty"], "3");
    assert_eq!(result["lines"][0]["discount_percent"], "10");
    assert_eq!(result["lines"][0]["outstanding"], "3");
    // No stock link before confirm.
    assert!(result["lines"][0]["inv_item_id"].is_null());
    // A replay of the same key answers with the original and writes nothing.
    let before = counts(reg, t).await;
    let again = create(reg, t, spec.clone(), "s6-create").await;
    assert!(is_replay(&again));
    assert_eq!(
        committed(&again, "replay")["order"]["sales_order_id"],
        result["order"]["sales_order_id"]
    );
    assert_eq!(counts(reg, t).await, before);

    // Refusals, each leaving nothing behind.
    let refused = |spec: sty::SalesOrderCreateSpec, key: &'static str| async move {
        let before = counts(reg, t).await;
        let r = create(reg, t, spec, key).await;
        let got = refusal(&r, key);
        assert_eq!(counts(reg, t).await, before, "{key}: nothing written");
        got
    };
    let mut s = create_spec(w, s6.customer, vec![], None, false, None);
    reason_starts(
        &refused(s.clone(), "s6-no-lines").await,
        "FORBIDDEN",
        "lines_required",
        "no lines",
    );
    s = create_spec(w, s6.vendor, lines(), None, false, None);
    reason_starts(
        &refused(s, "s6-vendor").await,
        "FORBIDDEN",
        "party_not_customer",
        "a vendor",
    );
    s = create_spec(w, s6.inactive, lines(), None, false, None);
    reason_starts(
        &refused(s, "s6-inactive").await,
        "FORBIDDEN",
        "party_inactive",
        "an inactive customer",
    );
    s = create_spec(w, Uuid::new_v4(), lines(), None, false, None);
    assert_eq!(refused(s, "s6-unknown-party").await.0, "RESOURCE_NOT_FOUND");
    s = create_spec(w, s6.customer, lines(), None, false, None);
    s.currency = Some("USD".into());
    reason_starts(
        &refused(s, "s6-usd").await,
        "FORBIDDEN",
        "order_currency_not_functional:USD:EUR",
        "a foreign currency",
    );
    s = create_spec(w, s6.customer, lines(), None, true, None);
    reason_starts(
        &refused(s, "s6-reserve-no-site").await,
        "FORBIDDEN",
        "warehouse_required_to_reserve",
        "reserve without a warehouse",
    );
    let mut bad = lines();
    bad[0].ordered_qty = Decimal::ZERO;
    s = create_spec(w, s6.customer, bad, None, false, None);
    reason_starts(
        &refused(s, "s6-qty-zero").await,
        "FORBIDDEN",
        "qty_not_positive:1",
        "zero quantity",
    );
    let mut bad = lines();
    bad[1].discount_percent = d("100.5");
    s = create_spec(w, s6.customer, bad, None, false, None);
    reason_starts(
        &refused(s, "s6-discount").await,
        "FORBIDDEN",
        "discount_percent_invalid",
        "a discount over 100",
    );
    let mut bad = lines();
    bad[2].tax_code = Some("NOPE".into());
    s = create_spec(w, s6.customer, bad, None, false, None);
    reason_starts(
        &refused(s, "s6-tax").await,
        "FORBIDDEN",
        "tax_code_unknown:3",
        "an unknown tax code",
    );
    let mut bad = lines();
    bad[0].catalog_item_id = Some(s6.cat_off);
    s = create_spec(w, s6.customer, bad, None, false, None);
    reason_starts(
        &refused(s, "s6-inactive-item").await,
        "FORBIDDEN",
        "catalog_item_inactive:1",
        "an inactive item",
    );
    let mut bad = lines();
    bad[0].description = "   ".into();
    s = create_spec(w, s6.customer, bad, None, false, None);
    reason_starts(
        &refused(s, "s6-description").await,
        "FORBIDDEN",
        "description_invalid:1",
        "a blank description",
    );
    // The customer's own reference is a duplicate for the same customer only.
    s = create_spec(w, s6.customer, lines(), None, false, Some("PO-77"));
    assert_eq!(refused(s, "s6-dup-ref").await.0, "IDEMPOTENCY_CONFLICT");
    committed(
        &create(
            reg,
            t,
            create_spec(w, s6.limited, lines(), None, false, Some("PO-77")),
            "s6-same-ref-other-customer",
        )
        .await,
        "the same reference for another customer",
    );
    // A tax code that exists is accepted.
    let mut taxed = lines();
    taxed[0].tax_code = Some(s6.tax_code.clone());
    committed(
        &create(
            reg,
            t,
            create_spec(w, s6.customer, taxed, None, false, None),
            "s6-taxed",
        )
        .await,
        "a line with a tax code",
    );

    // Update: the version the caller read, lines replaced, totals re-derived.
    let changed = vec![line_spec(s6, Kind::Stock, 4, "2.50", "0")];
    let stale = sales_service::update_order(
        reg,
        &t.ctx,
        "s6-update-stale",
        update_spec(order, 7, &spec, changed.clone()),
    )
    .await;
    assert_eq!(refusal(&stale, "a stale version").0, "VERSION_CONFLICT");
    let ok = committed(
        &sales_service::update_order(
            reg,
            &t.ctx,
            "s6-update",
            update_spec(order, 1, &spec, changed.clone()),
        )
        .await,
        "update",
    );
    assert_eq!(ok["order"]["row_version"], 2);
    assert_eq!(ok["order"]["ordered_total"], "10.0000");
    assert_eq!(ok["lines"].as_array().unwrap().len(), 1);
    let events = scalar(
        reg,
        t,
        &format!("SELECT string_agg(kind, ',' ORDER BY seq) FROM sales_order_events WHERE sales_order_id = '{order}'"),
    )
    .await;
    assert_eq!(events, "CREATED,UPDATED");
    // The same version again is now stale.
    let again = sales_service::update_order(
        reg,
        &t.ctx,
        "s6-update-again",
        update_spec(order, 1, &spec, changed.clone()),
    )
    .await;
    assert_eq!(refusal(&again, "the version moved").0, "VERSION_CONFLICT");
    // A confirmed order is not edited.
    committed(
        &confirm(reg, t, order, "s6-update-confirm").await,
        "confirm",
    );
    let late = sales_service::update_order(
        reg,
        &t.ctx,
        "s6-update-late",
        update_spec(order, 3, &spec, changed),
    )
    .await;
    reason_starts(
        &refusal(&late, "update after confirm"),
        "FORBIDDEN",
        "update_requires_draft:CONFIRMED",
        "update after confirm",
    );
}

/// Confirm: number sequence, frozen stock links, opt-in reservations at the
/// order's warehouse, and a refusal that rolls everything back.
///
/// Validates: Requirements 4.1, 4.3.
pub async fn s6_confirm_numbers_freezes_stock_and_reserves(
    reg: &DbRegistry,
    t: &Tenant,
    w: &World,
    s6: &S6,
) {
    let site = s6_site(reg, t, w, s6, "conf", 40, 30).await;
    let default_location: Uuid = scalar(
        reg,
        t,
        &format!(
            "SELECT location_id FROM inv_locations WHERE warehouse_id = '{site}' AND is_default"
        ),
    )
    .await
    .parse()
    .unwrap();
    let mixed = || {
        vec![
            line_spec(s6, Kind::Stock, 25, "4", "0"),
            line_spec(s6, Kind::Box, 2, "30", "0"),
            line_spec(s6, Kind::Plain, 1, "9", "0"),
        ]
    };

    // Not reserving: numbered and frozen, nothing earmarked.
    let plain = new_order(
        reg,
        t,
        create_spec(w, s6.customer, mixed(), Some(site), false, None),
        "s6-conf-plain",
    )
    .await;
    let reservations_before = scalar(reg, t, "SELECT count(*) FROM inv_reservations").await;
    let r = committed(&confirm(reg, t, plain, "s6-confirm-plain").await, "confirm");
    assert_eq!(r["order"]["order_number"], "SO-000001");
    assert_eq!(r["order"]["lifecycle"], "CONFIRMED");
    assert_eq!(r["order"]["row_version"], 2);
    assert!(r["credit_warning"].is_null());
    assert_eq!(r["reservations"].as_array().unwrap().len(), 0);
    assert_eq!(
        scalar(reg, t, "SELECT count(*) FROM inv_reservations").await,
        reservations_before
    );
    assert_eq!(r["lines"][0]["inv_item_id"], w.item.to_string());
    assert_eq!(r["lines"][0]["base_qty_per_uom"], "1");
    assert_eq!(r["lines"][1]["inv_item_id"], s6.item_b.to_string());
    assert_eq!(r["lines"][1]["base_qty_per_uom"], "12");
    assert!(
        r["lines"][2]["inv_item_id"].is_null(),
        "a cable is not stock"
    );
    assert!(r["lines"][2]["base_qty_per_uom"].is_null());
    assert!(r["lines"]
        .as_array()
        .unwrap()
        .iter()
        .all(|l| l["reservation_id"].is_null()));

    // The same order again, and the same key again.
    let twice = confirm(reg, t, plain, "s6-confirm-twice").await;
    reason_starts(
        &refusal(&twice, "confirm twice"),
        "FORBIDDEN",
        "confirm_requires_draft:CONFIRMED",
        "confirm twice",
    );
    assert!(is_replay(&confirm(reg, t, plain, "s6-confirm-plain").await));
    assert_eq!(
        scalar(reg, t, "SELECT last_number FROM sales_order_counters").await,
        "1"
    );

    // Reserving: one reservation per stock line at the order's warehouse, in
    // base units, in the default location.
    let reserving = new_order(
        reg,
        t,
        create_spec(w, s6.customer, mixed(), Some(site), true, None),
        "s6-conf-reserving",
    )
    .await;
    let r = committed(
        &confirm(reg, t, reserving, "s6-confirm-reserving").await,
        "confirm",
    );
    assert_eq!(r["order"]["order_number"], "SO-000002");
    let made = r["reservations"].as_array().unwrap();
    assert_eq!(made.len(), 2, "one per stock line");
    assert_ne!(made[0], made[1]);
    assert_eq!(r["lines"][0]["reservation_id"], made[0]);
    assert_eq!(r["lines"][1]["reservation_id"], made[1]);
    assert!(r["lines"][2]["reservation_id"].is_null());
    assert_eq!(reserved_at(reg, t, site, w.item).await, dec(25));
    assert_eq!(
        reserved_at(reg, t, site, s6.item_b).await,
        dec(24),
        "2 boxes of twelve"
    );
    for (reservation, item, qty) in [(&made[0], w.item, 25), (&made[1], s6.item_b, 24)] {
        let id = json_uuid(reservation);
        assert_eq!(
            reservation_state(reg, t, id).await,
            format!("ACTIVE:{qty}.00000000")
        );
        assert_eq!(
            scalar(
                reg,
                t,
                &format!(
                    "SELECT item_id || ':' || warehouse_id || ':' || location_id FROM inv_reservations WHERE reservation_id = '{id}'"
                )
            )
            .await,
            format!("{item}:{site}:{default_location}")
        );
    }

    // A reservation that cannot be made rolls the whole confirm back: the first
    // line's reservation, the number and the stock link go with it.
    let short = new_order(
        reg,
        t,
        create_spec(
            w,
            s6.customer,
            vec![
                line_spec(s6, Kind::Stock, 5, "4", "0"),
                line_spec(s6, Kind::Box, 3, "30", "0"),
            ],
            Some(site),
            true,
            None,
        ),
        "s6-conf-short",
    )
    .await;
    let before = snapshot(reg, t, short, Some(site)).await;
    let counter = scalar(reg, t, "SELECT last_number FROM sales_order_counters").await;
    let refused = confirm(reg, t, short, "s6-confirm-short").await;
    let got = refusal(&refused, "an over-allocating confirm");
    assert_eq!(got.0, "INSUFFICIENT_RESIDUAL", "{got:?}");
    assert!(got.1.contains("reservation_overallocate"), "{got:?}");
    assert_eq!(
        snapshot(reg, t, short, Some(site)).await,
        before,
        "nothing changed"
    );
    assert_eq!(
        scalar(reg, t, "SELECT last_number FROM sales_order_counters").await,
        counter
    );
    // The next confirm takes the next number: the failed one left no gap.
    let next = new_order(
        reg,
        t,
        create_spec(
            w,
            s6.customer,
            vec![line_spec(s6, Kind::Plain, 1, "1", "0")],
            None,
            false,
            None,
        ),
        "s6-conf-next",
    )
    .await;
    let r = committed(&confirm(reg, t, next, "s6-confirm-next").await, "confirm");
    assert_eq!(r["order"]["order_number"], "SO-000003");

    // A unit the item has no conversion for, and an item retired since the draft.
    let mut odd = vec![line_spec(s6, Kind::Stock, 1, "4", "0")];
    odd[0].uom_code = Some("PALLET".into());
    let pallet = new_order(
        reg,
        t,
        create_spec(w, s6.customer, odd, None, false, None),
        "s6-conf-pallet",
    )
    .await;
    reason_starts(
        &refusal(
            &confirm(reg, t, pallet, "s6-confirm-pallet").await,
            "an unconvertible unit",
        ),
        "FORBIDDEN",
        "uom_not_convertible:1",
        "an unconvertible unit",
    );
    let retired = new_order(
        reg,
        t,
        create_spec(
            w,
            s6.customer,
            vec![line_spec(s6, Kind::Plain, 1, "1", "0")],
            None,
            false,
            None,
        ),
        "s6-conf-retired",
    )
    .await;
    exec(
        reg,
        t,
        &format!(
            "UPDATE catalog_items SET status = 'INACTIVE' WHERE catalog_item_id = '{}'",
            s6.cat_plain
        ),
    )
    .await;
    reason_starts(
        &refusal(
            &confirm(reg, t, retired, "s6-confirm-retired").await,
            "a retired item",
        ),
        "FORBIDDEN",
        "catalog_item_inactive:1",
        "a retired item",
    );
    exec(
        reg,
        t,
        &format!(
            "UPDATE catalog_items SET status = 'ACTIVE' WHERE catalog_item_id = '{}'",
            s6.cat_plain
        ),
    )
    .await;
    // A version the caller did not read.
    let versioned = new_order(
        reg,
        t,
        create_spec(
            w,
            s6.customer,
            vec![line_spec(s6, Kind::Plain, 1, "1", "0")],
            None,
            false,
            None,
        ),
        "s6-conf-versioned",
    )
    .await;
    let stale = sales_service::confirm_order(
        reg,
        &t.ctx,
        "s6-confirm-stale",
        confirm_spec(versioned, Some(9)),
    )
    .await;
    assert_eq!(refusal(&stale, "a stale version").0, "VERSION_CONFLICT");
    committed(
        &sales_service::confirm_order(
            reg,
            &t.ctx,
            "s6-confirm-fresh",
            confirm_spec(versioned, Some(1)),
        )
        .await,
        "the version the caller read",
    );
}

/// Credit: confirming warns when open orders and receivables pass the limit,
/// and never refuses.
///
/// Validates: Requirement 4.3.
pub async fn s6_credit_warning_warns_and_never_refuses(
    reg: &DbRegistry,
    t: &Tenant,
    w: &World,
    s6: &S6,
) {
    let order_of_value = |units: i64| {
        create_spec(
            w,
            s6.limited,
            vec![line_spec(s6, Kind::Plain, units, "100", "0")],
            None,
            false,
            None,
        )
    };
    // 600 against a limit of 1000: no warning.
    let a = new_order(reg, t, order_of_value(6), "s6-credit-a").await;
    let r = committed(&confirm(reg, t, a, "s6-credit-a-confirm").await, "confirm");
    assert!(r["credit_warning"].is_null(), "{r}");
    // Another 600: 1200 of open orders passes it, and the order is confirmed anyway.
    let b = new_order(reg, t, order_of_value(6), "s6-credit-b").await;
    let r = committed(&confirm(reg, t, b, "s6-credit-b-confirm").await, "confirm");
    assert_eq!(
        r["order"]["lifecycle"], "CONFIRMED",
        "a warning never refuses"
    );
    assert_eq!(r["credit_warning"]["credit_limit"], "1000.0000");
    assert_eq!(r["credit_warning"]["open_receivables"], "0.0000");
    assert_eq!(r["credit_warning"]["open_orders"], "1200.0000");
    assert_eq!(r["credit_warning"]["exposure"], "1200.0000");
    // An open receivable of 300 counts too (one in another currency does not).
    let (item, header, journal, cmd) = (
        Uuid::new_v4(),
        Uuid::new_v4(),
        Uuid::new_v4(),
        Uuid::new_v4(),
    );
    let control = w.accts["2999"];
    exec(
        reg,
        t,
        &format!(
            "SET LOCAL session_replication_role = replica; \
             INSERT INTO ar_open_items (open_item_id, entity_id, origin_header_id, party_id, book_id, \
               document_number, currency, original_amount, posted_date, due_date, control_account_id, \
               control_account_number, issue_journal_id, snapshot_digest, open_amount, created_command_id) \
             VALUES ('{item}', '{}', '{header}', '{}', '{}', 'INV-1', 'EUR', 300, '2026-06-01', '2026-07-01', \
               '{control}', '2999', '{journal}', 'x', 300, '{cmd}'), \
             ('{}', '{}', '{}', '{}', '{}', 'INV-2', 'USD', 5000, '2026-06-01', '2026-07-01', \
               '{control}', '2999', '{journal}', 'x', 5000, '{cmd}')",
            w.entity,
            s6.limited,
            w.book,
            Uuid::new_v4(),
            w.entity,
            Uuid::new_v4(),
            s6.limited,
            w.book,
        ),
    )
    .await;
    let c = new_order(reg, t, order_of_value(1), "s6-credit-c").await;
    let r = committed(&confirm(reg, t, c, "s6-credit-c-confirm").await, "confirm");
    assert_eq!(r["credit_warning"]["open_receivables"], "300.0000");
    assert_eq!(r["credit_warning"]["open_orders"], "1300.0000");
    assert_eq!(r["credit_warning"]["exposure"], "1600.0000");
    // A customer with no limit is never warned, however large the order.
    let big = new_order(
        reg,
        t,
        create_spec(
            w,
            s6.customer,
            vec![line_spec(s6, Kind::Plain, 1000, "1000", "0")],
            None,
            false,
            None,
        ),
        "s6-credit-big",
    )
    .await;
    let r = committed(
        &confirm(reg, t, big, "s6-credit-big-confirm").await,
        "confirm",
    );
    assert!(r["credit_warning"].is_null());
    // Delivering what was ordered takes it out of what is open: after A's
    // 600 is delivered, only B's 600 and C's 100 remain open orders.
    let c_total = scalar(
        reg,
        t,
        &format!("SELECT ordered_total FROM sales_orders WHERE sales_order_id = '{c}'"),
    )
    .await;
    assert_eq!(d(&c_total), dec(100));
    apply(reg, t, a, CounterKind::Delivery, &[delta(a, 1, 6)])
        .await
        .expect("deliver the whole order");
    let e = new_order(reg, t, order_of_value(1), "s6-credit-e").await;
    let r = committed(&confirm(reg, t, e, "s6-credit-e-confirm").await, "confirm");
    assert_eq!(
        r["credit_warning"]["open_orders"], "800.0000",
        "B 600, C 100, E 100"
    );
}

/// Cancel and close: what each allows, what is cancelled, what is released.
///
/// Validates: Requirements 4.1, 4.2, 4.4.
pub async fn s6_cancel_and_close_release_what_they_hold(
    reg: &DbRegistry,
    t: &Tenant,
    w: &World,
    s6: &S6,
) {
    let site = s6_site(reg, t, w, s6, "end", 100, 100).await;
    let reserving = |units: i64| {
        create_spec(
            w,
            s6.customer,
            vec![
                line_spec(s6, Kind::Stock, units, "4", "0"),
                line_spec(s6, Kind::Box, 1, "30", "0"),
                line_spec(s6, Kind::Plain, 2, "9", "0"),
            ],
            Some(site),
            true,
            None,
        )
    };

    // A draft is cancelled with every line cancelled in full.
    let draft = new_order(reg, t, reserving(10), "s6-end-draft").await;
    let r = committed(
        &sales_service::cancel_order(reg, &t.ctx, "s6-cancel-draft", cancel_spec(draft, Some(1)))
            .await,
        "cancel a draft",
    );
    assert_eq!(r["order"]["lifecycle"], "CANCELLED");
    assert!(
        r["order"]["order_number"].is_null(),
        "a cancelled draft never got a number"
    );
    assert!(r["order"]["closed_at"].is_string());
    assert_eq!(r["released"].as_array().unwrap().len(), 0);
    assert_eq!(r["cancelled"].as_array().unwrap().len(), 3);
    assert!(r["lines"]
        .as_array()
        .unwrap()
        .iter()
        .all(|l| l["outstanding"] == "0"));
    let again =
        sales_service::cancel_order(reg, &t.ctx, "s6-cancel-draft-2", cancel_spec(draft, None))
            .await;
    reason_starts(
        &refusal(&again, "cancel twice"),
        "FORBIDDEN",
        "cancel_not_allowed:CANCELLED",
        "cancel twice",
    );
    let stale = sales_service::cancel_order(
        reg,
        &t.ctx,
        "s6-cancel-stale",
        cancel_spec(
            new_order(reg, t, reserving(1), "s6-end-stale").await,
            Some(5),
        ),
    )
    .await;
    assert_eq!(refusal(&stale, "a stale version").0, "VERSION_CONFLICT");

    // A confirmed order is cancelled and its reservations are released.
    let held = new_order(reg, t, reserving(10), "s6-end-held").await;
    committed(
        &confirm(reg, t, held, "s6-end-held-confirm").await,
        "confirm",
    );
    assert_eq!(reserved_at(reg, t, site, w.item).await, dec(10));
    assert_eq!(reserved_at(reg, t, site, s6.item_b).await, dec(12));
    let (_, lines) = order_and_lines(reg, t, held).await;
    let reservations: Vec<Uuid> = lines.iter().filter_map(|l| l.reservation_id).collect();
    let r = committed(
        &sales_service::cancel_order(reg, &t.ctx, "s6-cancel-held", cancel_spec(held, None)).await,
        "cancel a confirmed order",
    );
    assert_eq!(r["order"]["lifecycle"], "CANCELLED");
    assert_eq!(
        r["order"]["order_number"], "SO-000001",
        "a confirmed order keeps its number"
    );
    assert_eq!(r["released"].as_array().unwrap().len(), 2);
    assert_eq!(reserved_at(reg, t, site, w.item).await, Decimal::ZERO);
    assert_eq!(reserved_at(reg, t, site, s6.item_b).await, Decimal::ZERO);
    for reservation in &reservations {
        assert_eq!(
            reservation_state(reg, t, *reservation).await,
            "RELEASED:0.00000000"
        );
    }

    // Once the customer holds goods the order cannot be cancelled, only closed
    // short, and closing needs something delivered.
    let part = new_order(reg, t, reserving(10), "s6-end-part").await;
    committed(
        &confirm(reg, t, part, "s6-end-part-confirm").await,
        "confirm",
    );
    let early =
        sales_service::close_order(reg, &t.ctx, "s6-close-early", close_spec(part, None)).await;
    reason_starts(
        &refusal(&early, "close with nothing delivered"),
        "FORBIDDEN",
        "close_requires_delivery:CONFIRMED",
        "close with nothing delivered",
    );
    apply(
        reg,
        t,
        part,
        CounterKind::Delivery,
        &[delta(part, 1, 4), delta(part, 3, 2)],
    )
    .await
    .expect("a part delivery");
    let (header, _) = order_and_lines(reg, t, part).await;
    assert_eq!(header.lifecycle.as_str(), "PARTIALLY_DELIVERED");
    let late =
        sales_service::cancel_order(reg, &t.ctx, "s6-cancel-part", cancel_spec(part, None)).await;
    reason_starts(
        &refusal(&late, "cancel after delivery"),
        "FORBIDDEN",
        "cancel_not_allowed:PARTIALLY_DELIVERED",
        "cancel after delivery",
    );
    let r = committed(
        &sales_service::close_order(
            reg,
            &t.ctx,
            "s6-close-part",
            close_spec(part, Some(header.row_version)),
        )
        .await,
        "close short",
    );
    assert_eq!(r["order"]["lifecycle"], "CLOSED");
    // What was not delivered is cancelled: 6 widgets, 1 box; the cable line is
    // delivered in full.
    let cancelled: Vec<(String, String)> = r["cancelled"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| {
            (
                c["sales_line_id"].as_str().unwrap().to_string(),
                c["qty"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    assert_eq!(
        cancelled,
        vec![
            (line_id(part, 1).to_string(), "6".into()),
            (line_id(part, 2).to_string(), "1".into())
        ]
    );
    assert_eq!(r["lines"][0]["cancelled_qty"], "6");
    assert_eq!(r["lines"][0]["delivered_qty"], "4");
    assert_eq!(r["lines"][0]["outstanding"], "0");
    assert_eq!(r["lines"][2]["cancelled_qty"], "0");
    assert_eq!(r["released"].as_array().unwrap().len(), 2);
    assert_eq!(reserved_at(reg, t, site, w.item).await, Decimal::ZERO);
    assert_eq!(reserved_at(reg, t, site, s6.item_b).await, Decimal::ZERO);
    // Terminal: closed and cancelled orders accept neither again.
    for (key, spec) in [("s6-close-again", 0), ("s6-cancel-closed", 1)] {
        let r = if spec == 0 {
            sales_service::close_order(reg, &t.ctx, key, close_spec(part, None)).await
        } else {
            sales_service::cancel_order(reg, &t.ctx, key, cancel_spec(part, None)).await
        };
        let got = refusal(&r, key);
        assert_eq!(got.0, "FORBIDDEN");
        assert!(got.1.ends_with(":CLOSED"), "{got:?}");
    }
    // A return still reaches a closed order: the goods come back, the state stays.
    apply(reg, t, part, CounterKind::Return, &[delta(part, 1, 1)])
        .await
        .expect("a return after close");
    let (header, lines) = order_and_lines(reg, t, part).await;
    assert_eq!(header.lifecycle.as_str(), "CLOSED");
    assert_eq!(lines[0].returned_qty, dec(1));

    // Delivered in full, then closed: nothing outstanding to cancel.
    let whole = new_order(reg, t, reserving(2), "s6-end-whole").await;
    committed(
        &confirm(reg, t, whole, "s6-end-whole-confirm").await,
        "confirm",
    );
    apply(
        reg,
        t,
        whole,
        CounterKind::Delivery,
        &[delta(whole, 1, 2), delta(whole, 2, 1), delta(whole, 3, 2)],
    )
    .await
    .expect("deliver everything");
    let (header, _) = order_and_lines(reg, t, whole).await;
    assert_eq!(header.lifecycle.as_str(), "DELIVERED");
    let r = committed(
        &sales_service::close_order(reg, &t.ctx, "s6-close-whole", close_spec(whole, None)).await,
        "close a delivered order",
    );
    assert_eq!(r["order"]["lifecycle"], "CLOSED");
    assert_eq!(r["cancelled"].as_array().unwrap().len(), 0);

    // The counters themselves refuse more than is outstanding or held.
    let counters = new_order(reg, t, reserving(3), "s6-end-counters").await;
    committed(
        &confirm(reg, t, counters, "s6-end-counters-confirm").await,
        "confirm",
    );
    let over = apply(
        reg,
        t,
        counters,
        CounterKind::Delivery,
        &[delta(counters, 1, 4)],
    )
    .await
    .expect_err("more than ordered");
    assert_eq!(over.code(), "INSUFFICIENT_RESIDUAL");
    let nothing_held = apply(
        reg,
        t,
        counters,
        CounterKind::Return,
        &[delta(counters, 1, 1)],
    )
    .await
    .expect_err("a return of what was never delivered");
    assert_eq!(nothing_held.code(), "INSUFFICIENT_RESIDUAL");
    let unknown = apply(
        reg,
        t,
        counters,
        CounterKind::Delivery,
        &[delta(counters, 9, 1)],
    )
    .await
    .expect_err("a line that does not exist");
    assert_eq!(unknown.code(), "RESOURCE_NOT_FOUND");
    let none = apply(reg, t, counters, CounterKind::Delivery, &[])
        .await
        .expect_err("no lines");
    assert_eq!(none.reason(), "lines_required");
}

/// The database holds the rules even when something other than the lane writes.
///
/// Validates: Requirements 4.1, 4.2, 10.3.
pub async fn s6_guards_hold_in_the_database(reg: &DbRegistry, t: &Tenant, w: &World, s6: &S6) {
    let spec = create_spec(
        w,
        s6.customer,
        vec![
            line_spec(s6, Kind::Stock, 5, "4", "0"),
            line_spec(s6, Kind::Plain, 2, "9", "0"),
        ],
        Some(w.base),
        false,
        None,
    );
    let draft = new_order(reg, t, spec.clone(), "s6-guard-draft").await;
    let live = new_order(reg, t, spec, "s6-guard-live").await;
    committed(&confirm(reg, t, live, "s6-guard-confirm").await, "confirm");
    apply(reg, t, live, CounterKind::Delivery, &[delta(live, 1, 3)])
        .await
        .expect("a part delivery");
    let fails = |sql: String| async move { exec_fails(reg, t, &sql).await };
    let bump = "row_version = row_version + 1";

    // The header: terms are frozen once confirmed, the version moves by one,
    // the lifecycle follows its edges, the number and stamps are write-once.
    for set in [
        format!("memo = 'changed', {bump}"),
        format!("party_id = '{}', {bump}", s6.limited),
        format!("ordered_total = 1, {bump}"),
        format!("warehouse_id = NULL, {bump}"),
        format!("reserve_stock = true, {bump}"),
        format!("order_date = '2026-01-01', {bump}"),
        "event_seq = event_seq + 1".to_string(),
        "row_version = row_version + 2".to_string(),
        format!("order_number = 'SO-999999', {bump}"),
        format!("lifecycle = 'DRAFT', {bump}"),
        format!("lifecycle = 'CANCELLED', {bump}"),
        format!("confirmed_at = NOW(), {bump}"),
        format!("closed_at = NOW(), {bump}"),
        format!("book_id = '{}', {bump}", Uuid::new_v4()),
        format!("created_by_kind = 'SERVICE_PRINCIPAL', {bump}"),
    ] {
        assert!(
            fails(format!(
                "UPDATE sales_orders SET {set} WHERE sales_order_id = '{live}'"
            ))
            .await,
            "the header refuses: {set}"
        );
    }
    // A confirmed order nothing was delivered of cannot be closed short.
    let idle = new_order(
        reg,
        t,
        create_spec(
            w,
            s6.customer,
            vec![line_spec(s6, Kind::Plain, 1, "9", "0")],
            None,
            false,
            None,
        ),
        "s6-guard-idle",
    )
    .await;
    committed(
        &confirm(reg, t, idle, "s6-guard-idle-confirm").await,
        "confirm",
    );
    assert!(
        fails(format!(
            "UPDATE sales_orders SET lifecycle = 'CLOSED', {bump} WHERE sales_order_id = '{idle}'"
        ))
        .await,
        "a confirmed order with nothing delivered cannot be closed"
    );
    // A draft cannot jump to a delivered state or take a number.
    for set in [
        format!("lifecycle = 'DELIVERED', {bump}"),
        format!("lifecycle = 'CLOSED', {bump}"),
        format!("order_number = 'SO-000042', {bump}"),
        format!("confirmed_at = NOW(), {bump}"),
        format!("closed_at = NOW(), {bump}"),
    ] {
        assert!(
            fails(format!(
                "UPDATE sales_orders SET {set} WHERE sales_order_id = '{draft}'"
            ))
            .await,
            "a draft refuses: {set}"
        );
    }
    // CHECKs: reserving needs a warehouse, a live order a number, a reference its normal form.
    let cmd = Uuid::new_v4();
    let insert = |extra_cols: &str, extra_vals: &str| {
        format!(
            "INSERT INTO sales_orders (sales_order_id, entity_id, book_id, party_id, order_date, currency, \
             ordered_total, created_command_id, created_by_kind, created_by_id{extra_cols}) \
             VALUES ('{}', '{}', '{}', '{}', '2026-06-15', 'EUR', 0, '{cmd}', 'USER', '{cmd}'{extra_vals})",
            Uuid::new_v4(),
            w.entity,
            w.book,
            s6.customer
        )
    };
    assert!(
        fails(insert(", reserve_stock", ", true")).await,
        "reserving needs a warehouse"
    );
    assert!(
        fails(insert(", lifecycle", ", 'CONFIRMED'")).await,
        "a live order has a number"
    );
    assert!(
        fails(insert(", order_ref, order_ref_norm", ", 'a b', 'A B '")).await,
        "the normal form of a reference"
    );
    assert!(!fails(insert("", "")).await, "a plain draft is accepted");

    // The lines: terms write-once, no lines added or removed on a confirmed
    // order, counters only grow, the stock link is frozen.
    let line = line_id(live, 1);
    let cable = line_id(live, 2);
    for set in [
        format!("ordered_qty = ordered_qty + 1, {bump}"),
        format!("unit_price = 1, {bump}"),
        format!("description = 'x', {bump}"),
        format!("extended_amount = 1, {bump}"),
        format!("discount_percent = 5, {bump}"),
        format!("delivered_qty = delivered_qty - 1, {bump}"),
        format!("delivered_qty = 6, {bump}"),
        format!("returned_qty = 4, {bump}"),
        format!("cancelled_qty = 3, {bump}"),
        format!("inv_item_id = NULL, base_qty_per_uom = NULL, {bump}"),
        format!("base_qty_per_uom = 2, {bump}"),
        format!("reservation_id = '{}', {bump}", Uuid::new_v4()),
        "delivered_qty = delivered_qty + 1".to_string(),
    ] {
        assert!(
            fails(format!(
                "UPDATE sales_order_lines SET {set} WHERE sales_line_id = '{line}'"
            ))
            .await,
            "the line refuses: {set}"
        );
    }
    assert!(
        fails(format!(
            "UPDATE sales_order_lines SET inv_item_id = '{}', base_qty_per_uom = 1, {bump} WHERE sales_line_id = '{cable}'",
            w.item
        ))
        .await,
        "a confirmed order's cable line cannot become stock"
    );
    assert!(
        fails(format!(
            "DELETE FROM sales_order_lines WHERE sales_order_id = '{live}'"
        ))
        .await,
        "a confirmed order's lines stay"
    );
    assert!(
        fails(format!(
            "INSERT INTO sales_order_lines (sales_line_id, entity_id, sales_order_id, seq, description, \
             ordered_qty, unit_price, extended_amount) VALUES ('{}', '{}', '{live}', 9, 'late', 1, 1, 1)",
            Uuid::new_v4(),
            w.entity
        ))
        .await,
        "no line is added to a confirmed order"
    );
    assert!(
        !fails(format!("UPDATE sales_order_lines SET delivered_qty = delivered_qty + 1, {bump} WHERE sales_line_id = '{line}'")).await,
        "counters grow"
    );
    // A draft's lines can be replaced.
    assert!(
        !fails(format!(
            "DELETE FROM sales_order_lines WHERE sales_order_id = '{draft}'"
        ))
        .await,
        "a draft's lines can be replaced"
    );

    // The journal and the sequence.
    for (nth, sql) in [
        format!("UPDATE sales_order_events SET kind = 'UPDATED' WHERE sales_order_id = '{live}'"),
        format!("DELETE FROM sales_order_events WHERE sales_order_id = '{live}'"),
        "UPDATE sales_order_counters SET last_number = last_number + 2".to_string(),
        "UPDATE sales_order_counters SET last_number = last_number - 1".to_string(),
        "DELETE FROM sales_order_counters".to_string(),
    ]
    .into_iter()
    .enumerate()
    {
        assert!(fails(sql).await, "change {nth} is refused");
    }

    // Deliveries are append-only and keep their shape.
    let delivery = Uuid::new_v4();
    let delivery_row = |id: Uuid, extra_cols: &str, extra_vals: &str| {
        format!(
            "INSERT INTO sales_deliveries (delivery_id, entity_id, source_kind, doc_kind, delivery_ref, \
             delivery_date, warehouse_id, book_id, created_command_id{extra_cols}) \
             VALUES ('{id}', '{}', 'SALES_ORDER', 'DELIVERY', 'DN-1', '2026-06-15', '{}', '{}', '{cmd}'{extra_vals})",
            w.entity, w.base, w.book
        )
    };
    assert!(
        fails(delivery_row(delivery, "", "")).await,
        "a delivery names its order or its invoice"
    );
    exec(
        reg,
        t,
        &delivery_row(delivery, ", sales_order_id", &format!(", '{live}'")),
    )
    .await;
    assert!(
        fails(format!(
            "UPDATE sales_deliveries SET delivery_ref = 'X' WHERE delivery_id = '{delivery}'"
        ))
        .await
    );
    assert!(
        fails(format!(
            "DELETE FROM sales_deliveries WHERE delivery_id = '{delivery}'"
        ))
        .await
    );
    assert!(
        fails(format!(
            "INSERT INTO sales_deliveries (delivery_id, entity_id, source_kind, doc_kind, delivery_ref, \
             delivery_date, warehouse_id, book_id, created_command_id, sales_order_id) \
             VALUES ('{}', '{}', 'SALES_ORDER', 'RETURN', 'RN-1', '2026-06-15', '{}', '{}', '{cmd}', '{live}')",
            Uuid::new_v4(),
            w.entity,
            w.base,
            w.book
        ))
        .await,
        "a return names the delivery it returns"
    );
    let delivery_line = Uuid::new_v4();
    let line_row = |extra_cols: &str, extra_vals: &str| {
        format!(
            "INSERT INTO sales_delivery_lines (delivery_line_id, entity_id, delivery_id, seq, qty{extra_cols}) \
             VALUES ('{delivery_line}', '{}', '{delivery}', 1, 3{extra_vals})",
            w.entity
        )
    };
    assert!(
        fails(line_row("", "")).await,
        "a delivery line names an order line or an invoice line"
    );
    exec(reg, t, &line_row(", sales_line_id", &format!(", '{line}'"))).await;
    assert!(
        fails(format!(
            "UPDATE sales_delivery_lines SET qty = 4 WHERE delivery_line_id = '{delivery_line}'"
        ))
        .await
    );
    assert!(
        fails(format!(
            "DELETE FROM sales_delivery_lines WHERE delivery_line_id = '{delivery_line}'"
        ))
        .await
    );
}

/// The reads: scoped to the entity, exact quantities, filters and paging.
///
/// Validates: Requirements 4.1, 10.2.
pub async fn s6_reads_are_entity_scoped_and_report_state(
    reg: &DbRegistry,
    t: &Tenant,
    w: &World,
    s6: &S6,
    foreign: &S6Foreign,
) {
    let site = s6_site(reg, t, w, s6, "reads", 100, 100).await;
    let entity = w.entity;
    let spec = |party: Uuid, reserve: bool, refn: &str| {
        create_spec(
            w,
            party,
            vec![
                line_spec(s6, Kind::Stock, 3, "19.99", "10"),
                line_spec(s6, Kind::Box, 2, "100", "12.5"),
                line_spec(s6, Kind::Plain, 5, "0.125", "0"),
            ],
            Some(site),
            reserve,
            Some(refn),
        )
    };
    let first = new_order(reg, t, spec(s6.customer, true, "REF-A"), "s6-reads-1").await;
    let second = new_order(reg, t, spec(s6.limited, false, "REF-B"), "s6-reads-2").await;
    let third = new_order(reg, t, spec(s6.customer, false, "REF-C"), "s6-reads-3").await;
    committed(
        &confirm(reg, t, first, "s6-reads-1-confirm").await,
        "confirm",
    );
    apply(
        reg,
        t,
        first,
        CounterKind::Delivery,
        &[delta(first, 1, 3), delta(first, 3, 5)],
    )
    .await
    .expect("a part delivery");
    // The other entity's order never shows, and its customer's name is not
    // joined onto the caller's rows.
    let all = |filters: [Option<&str>; 4], cursor: Option<(&str, &str)>| {
        let opt = |s: Option<&str>| s.map_or_else(none, text);
        let mut params = vec![text(&entity.to_string())];
        params.extend(filters.iter().map(|f| opt(*f)));
        params.push(cursor.map_or_else(none, |c| text(c.0)));
        params.push(cursor.map_or_else(none, |c| text(c.1)));
        params.push(limit(50));
        params
    };
    let rows = read(reg, t, "list_orders", all([None; 4], None)).await;
    let ids = ids_of(&rows, "sales_order_id");
    assert_eq!(
        ids,
        [third, second, first].map(|u| u.to_string()),
        "newest first, the caller's only"
    );
    assert!(!ids.contains(&foreign.order.to_string()));
    let header = &rows[2];
    assert_eq!(header["customer_name"], "Northwind Retail");
    assert_eq!(header["order_number"], "SO-000001");
    assert_eq!(header["lifecycle"], "PARTIALLY_DELIVERED");
    assert_eq!(header["reserve_stock"], true);
    assert_eq!(header["warehouse_id"], site.to_string());
    assert_eq!(header["warehouse_name"], json_name(reg, t, site).await);
    assert_eq!(header["ordered_total"], "229.5980");
    assert_eq!(header["line_count"], 3);
    assert_eq!(
        header["lines_delivered"], 2,
        "the widget and cable lines are whole, the box line is not"
    );
    assert_eq!(header["order_date"], DAY);
    assert!(header["confirmed_at"].is_string());
    assert!(rows[0]["order_number"].is_null());
    // Filters.
    assert_eq!(
        order_ids(reg, t, all([Some("DRAFT"), None, None, None], None)).await,
        [third, second].map(|u| u.to_string())
    );
    assert_eq!(
        order_ids(
            reg,
            t,
            all([Some("PARTIALLY_DELIVERED"), None, None, None], None)
        )
        .await,
        [first].map(|u| u.to_string())
    );
    assert_eq!(
        order_ids(
            reg,
            t,
            all([None, Some(&s6.limited.to_string()), None, None], None)
        )
        .await,
        [second].map(|u| u.to_string())
    );
    assert_eq!(
        order_ids(
            reg,
            t,
            all([None, None, Some(&first.to_string()), None], None)
        )
        .await,
        [first].map(|u| u.to_string())
    );
    assert_eq!(
        order_ids(reg, t, all([None, None, None, Some("%ref-b%")], None)).await,
        [second].map(|u| u.to_string())
    );
    assert_eq!(
        order_ids(reg, t, all([None, None, None, Some("%SO-000001%")], None)).await,
        [first].map(|u| u.to_string())
    );
    assert_eq!(
        order_ids(
            reg,
            t,
            all([None, None, None, Some("%limited trading%")], None)
        )
        .await,
        [second].map(|u| u.to_string())
    );
    assert!(order_ids(
        reg,
        t,
        all([None, None, Some(&foreign.order.to_string()), None], None)
    )
    .await
    .is_empty());
    assert!(order_ids(
        reg,
        t,
        all([None, Some(&foreign.party.to_string()), None, None], None)
    )
    .await
    .is_empty());
    // Paging reaches every order once, newest first.
    let (seen, first_page) = page_through(
        reg,
        t,
        "list_orders",
        |cursor| all([None; 4], cursor),
        ["created_at", "sales_order_id"],
        2,
    )
    .await;
    assert_eq!(seen, ids);
    assert_eq!(first_page, ids[..2]);

    // The lines: exact quantities and prices, stock facts, what is reserved.
    let lines = read(
        reg,
        t,
        "list_order_lines",
        vec![
            text(&entity.to_string()),
            text(&first.to_string()),
            none(),
            limit(500),
        ],
    )
    .await;
    assert_eq!(lines.len(), 3);
    let l = &lines[0];
    assert_eq!(l["seq"], 1);
    assert_eq!(l["item_sku"], "WID-6");
    assert_eq!(l["stock_linked"], true);
    assert_eq!(l["inv_item_id"], w.item.to_string());
    assert_eq!(l["ordered_qty"], "3");
    assert_eq!(l["unit_price"], "19.99");
    assert_eq!(l["discount_percent"], "10");
    assert_eq!(l["extended_amount"], "53.9730");
    assert_eq!(l["delivered_qty"], "3");
    assert_eq!(l["net_delivered"], "3");
    assert_eq!(l["outstanding"], "0");
    assert_eq!(l["reservation_state"], "ACTIVE");
    assert_eq!(l["reserved_qty"], "3");
    assert_eq!(lines[1]["base_qty_per_uom"], "12");
    assert_eq!(lines[1]["uom_code"], "BOX");
    assert_eq!(lines[1]["reserved_qty"], "24");
    assert_eq!(lines[1]["outstanding"], "2");
    assert_eq!(lines[2]["stock_linked"], false);
    assert!(lines[2]["base_qty_per_uom"].is_null());
    assert!(lines[2]["reservation_state"].is_null());
    assert_eq!(lines[2]["unit_price"], "0.125");
    assert_eq!(lines[2]["delivered_qty"], "5");
    // A draft's stock link is the catalog's until confirm freezes it.
    let draft_lines = read(
        reg,
        t,
        "list_order_lines",
        vec![
            text(&entity.to_string()),
            text(&second.to_string()),
            none(),
            limit(500),
        ],
    )
    .await;
    assert_eq!(draft_lines[0]["stock_linked"], true);
    assert!(draft_lines[0]["inv_item_id"].is_null());
    // Another entity's order has no lines here, the same as an unknown one.
    let foreign_lines = read(
        reg,
        t,
        "list_order_lines",
        vec![
            text(&entity.to_string()),
            text(&foreign.order.to_string()),
            none(),
            limit(500),
        ],
    )
    .await;
    assert!(foreign_lines.is_empty());
    // After the cursor, only later lines.
    let after = read(
        reg,
        t,
        "list_order_lines",
        vec![
            text(&entity.to_string()),
            text(&first.to_string()),
            text("1"),
            limit(500),
        ],
    )
    .await;
    assert_eq!(
        after
            .iter()
            .map(|r| r["seq"].as_i64().unwrap())
            .collect::<Vec<_>>(),
        [2, 3]
    );
}

async fn order_ids(reg: &DbRegistry, t: &Tenant, params: Vec<Value>) -> Vec<String> {
    ids_of(&read(reg, t, "list_orders", params).await, "sales_order_id")
}

async fn json_name(reg: &DbRegistry, t: &Tenant, warehouse: Uuid) -> String {
    scalar(
        reg,
        t,
        &format!("SELECT name FROM inv_warehouses WHERE warehouse_id = '{warehouse}'"),
    )
    .await
}

/// The migration is idempotent: a second run changes nothing and keeps rows.
///
/// Validates: Requirement 10.3.
pub async fn s6_migration_is_idempotent(reg: &DbRegistry, t: &Tenant, w: &World, s6: &S6) {
    let order = new_order(
        reg,
        t,
        create_spec(
            w,
            s6.customer,
            vec![line_spec(s6, Kind::Plain, 1, "1", "0")],
            None,
            false,
            None,
        ),
        "s6-migration",
    )
    .await;
    committed(
        &confirm(reg, t, order, "s6-migration-confirm").await,
        "confirm",
    );
    let before = counts(reg, t).await;
    let snap = snapshot(reg, t, order, None).await;
    exec(reg, t, M3_SQL).await;
    exec(reg, t, M3_SQL).await;
    assert_eq!(counts(reg, t).await, before);
    assert_eq!(snapshot(reg, t, order, None).await, snap);
    // The guard still holds after the second run.
    assert!(
        exec_fails(
            reg,
            t,
            &format!("UPDATE sales_orders SET memo = 'x', row_version = row_version + 1 WHERE sales_order_id = '{order}'")
        )
        .await
    );
}
