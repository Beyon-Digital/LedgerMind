//! Shared proofs for deliveries, delivery returns and the invoice drafted from a
//! sales order (roadmap Phase 6, `.kiro/specs/inventory-orders/`), slice S7. A
//! child module of `sales_orders_cases.rs`, so it is included by both
//! `tests/inventory_orders_db.rs` (any Postgres, proptest drives the generated
//! scenarios) and `tests-container/tests/inventory_orders.rs` (Docker suite,
//! which walks the same scenario space exhaustively). It reuses the order
//! cases' tenant, world, customers and plumbing.

use super::*;

use std::collections::BTreeSet;
use std::future::Future;
use std::pin::Pin;
use std::task::Poll;

use core_lib::finance::commercial::documents::types::IssueSpec;
use core_lib::finance::inventory::lock_trace::{self, LockEvent};

// Slice S8, fulfilment that moves stock, builds on this module's world and helpers.
#[path = "fulfil_cases.rs"]
pub mod fulfil;

fn whole(x: Decimal) -> i64 {
    x.normalize().to_string().parse().unwrap()
}

// ---------------------------------------------------------------------------
// setup: what issuing an invoice needs
// ---------------------------------------------------------------------------

/// What the S7 cases add to the world (built on a world with a costing policy
/// and the S6 customers and items): a receivable and a sales account mapped by
/// role and an invoice series, so a drafted invoice can be issued, and the
/// vendor and purchasing account the receipts of Property 23 need. A catalog
/// item links at most one stock item, so the receipts use the S6 catalog items
/// (`s4` below is built over them) instead of the S4 setup's own.
pub struct S7 {
    pub s4: S4,
    counter: AtomicU32,
}

impl S7 {
    fn next(&self) -> u32 {
        self.counter.fetch_add(1, Ordering::SeqCst)
    }
}

pub async fn s7_setup(reg: &DbRegistry, t: &Tenant, w: &World, s6: &S6) -> S7 {
    exec(
        reg,
        t,
        "INSERT INTO chart_of_accounts \
         (account_number, account_name, account_type, current_balance, is_active) VALUES \
         ('1200','Accounts receivable','ASSET',0,true), \
         ('4000','Sales','REVENUE',0,true), \
         ('6100','Purchases','EXPENSE',0,true)",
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
    let (vendor, cmd) = (Uuid::new_v4(), Uuid::new_v4());
    exec(
        reg,
        t,
        &format!(
            "INSERT INTO parties (party_id, entity_id, display_name, party_kind, created_command_id, created_by_kind, created_by_id) \
             VALUES ('{vendor}', '{e}', 'Acme Supplies', 'ORGANIZATION', '{cmd}', 'USER', '{cmd}'); \
             INSERT INTO party_roles (party_role_id, entity_id, party_id, role, opened_command_id) \
             VALUES ('{}', '{e}', '{vendor}', 'VENDOR', '{cmd}')",
            Uuid::new_v4(),
            e = w.entity,
        ),
    )
    .await;
    for (role, number) in [
        (AccountRole::ArControl, "1200"),
        (AccountRole::RevenueDefault, "4000"),
    ] {
        let account: Uuid = scalar(
            reg,
            t,
            &format!("SELECT id FROM chart_of_accounts WHERE account_number = '{number}'"),
        )
        .await
        .parse()
        .unwrap();
        committed_md(
            &md::map_account_role(
                reg,
                &t.ctx,
                &format!("s7-role-{number}"),
                AccountRoleSpec {
                    book_id: w.book,
                    account_role: role,
                    account_id: account,
                    currency: None,
                    priority: None,
                },
            )
            .await,
        );
    }
    committed(
        &docs::upsert_series(
            reg,
            &t.ctx,
            "s7-invoice-series",
            dty::SeriesUpsertSpec {
                kind: dty::DocumentKind::Invoice,
                code: "INV".into(),
                label: "Invoice series".into(),
                prefix: "INV-2026-".into(),
                fiscal_profile: dty::FiscalProfile::Strict,
                numbering_scope: dty::NumberingScope::Continuous,
                next_number_start: 1,
                requires_approval: false,
                is_active: true,
            },
        )
        .await,
        "invoice series",
    );
    S7 {
        s4: S4 {
            vendor,
            item_b: s6.item_b,
            cat_a: s6.cat_stock,
            cat_b: s6.cat_box,
            cat_plain: s6.cat_plain,
            purchases,
            counter: AtomicU32::new(1),
        },
        counter: AtomicU32::new(1),
    }
}

// ---------------------------------------------------------------------------
// building and reading deliveries
// ---------------------------------------------------------------------------

/// The price of order line `i` in the cases below (a stock line sells at its
/// price, not at its cost of 10).
fn price_of(i: usize) -> String {
    format!("{}.25", 5 + i)
}

/// A confirmed order at `site` over `(kind, quantity)` lines.
#[allow(clippy::too_many_arguments)]
async fn confirmed_order(
    reg: &DbRegistry,
    t: &Tenant,
    w: &World,
    s6: &S6,
    site: Uuid,
    reserve: bool,
    lines: &[(Kind, i64)],
    tag: &str,
) -> Uuid {
    let specs = lines
        .iter()
        .enumerate()
        .map(|(i, (kind, qty))| line_spec(s6, *kind, *qty, &price_of(i), "0"))
        .collect();
    let order = new_order(
        reg,
        t,
        create_spec(w, s6.customer, specs, Some(site), reserve, None),
        &format!("{tag}-create"),
    )
    .await;
    committed(
        &confirm(reg, t, order, &format!("{tag}-confirm")).await,
        "confirm",
    );
    order
}

/// A confirmed order of two or more lines whose second line's id sorts below its
/// first's, so a lock taken in line-id order and one taken in `seq` order differ.
async fn order_with_inverted_line_ids(
    reg: &DbRegistry,
    t: &Tenant,
    w: &World,
    s6: &S6,
    site: Uuid,
    lines: &[(Kind, i64)],
    tag: &str,
) -> Uuid {
    for attempt in 0..64 {
        let order = confirmed_order(
            reg,
            t,
            w,
            s6,
            site,
            false,
            lines,
            &format!("{tag}-{attempt}"),
        )
        .await;
        if line_id(order, 2) < line_id(order, 1) {
            return order;
        }
    }
    panic!("no order with inverted line ids in 64 tries");
}

/// Draft the invoice for what `order` has delivered, returning its header.
async fn drafted_invoice(reg: &DbRegistry, t: &Tenant, order: Uuid, key: &str) -> Uuid {
    let r = sales_service::invoice_order(reg, &t.ctx, key, invoice_spec(order)).await;
    json_uuid(&committed(&r, "the invoice draft")["header_id"])
}

/// Issue the draft `header`.
async fn issue_invoice(
    reg: &DbRegistry,
    t: &Tenant,
    w: &World,
    header: Uuid,
    key: &str,
) -> Result<Execution, DocumentError> {
    docs::issue_document(
        reg,
        &t.ctx,
        key,
        IssueSpec {
            header_id: header,
            expected_version: 1,
            series_id: None,
            book_id: Some(w.book),
            accounting_date: day(),
            issue_date: None,
            approval_id: None,
            rate_version_id: None,
        },
    )
    .await
}

/// What an invoice issue's locks must be: the order's header first, then the
/// order's `lines` lines by `seq`, in the documented order.
fn assert_issue_trace(what: &str, events: &[LockEvent], order: Uuid, lines: usize) {
    lock_trace::check_order(events).unwrap_or_else(|e| panic!("{what}: {e}\n{events:#?}"));
    assert_eq!(
        events.first(),
        Some(&LockEvent::Header {
            table: "sales_orders",
            id: order
        }),
        "{what}: the order's header is the first lock\n{events:#?}"
    );
    let seqs: Vec<i32> = events
        .iter()
        .filter_map(|e| match e {
            LockEvent::Line { seq, .. } => Some(*seq),
            _ => None,
        })
        .collect();
    let expected: Vec<i32> = (1..=i32::try_from(lines).unwrap()).collect();
    assert_eq!(seqs, expected, "{what}: the lines, by seq");
}

fn item_of(w: &World, s6: &S6, kind: Kind) -> Option<Uuid> {
    match kind {
        Kind::Stock => Some(w.item),
        Kind::Box => Some(s6.item_b),
        Kind::Plain => None,
    }
}

fn record_spec(
    w: &World,
    order: Uuid,
    site: Uuid,
    lines: &[(usize, i64)],
    release: bool,
) -> sty::DeliveryRecordSpec {
    sty::DeliveryRecordSpec {
        sales_order_id: order,
        book_id: w.book,
        delivery_ref: None,
        delivery_date: day(),
        warehouse_id: site,
        release_reservations: release,
        lines: lines
            .iter()
            .map(|(seq, qty)| sty::DeliveryLineSpec {
                sales_line_id: line_id(order, *seq),
                qty: dec(*qty),
                location_id: None,
            })
            .collect(),
    }
}

async fn deliver(
    reg: &DbRegistry,
    t: &Tenant,
    spec: sty::DeliveryRecordSpec,
    key: &str,
) -> Result<Execution, SalesError> {
    sales_service::record_delivery(reg, &t.ctx, key, spec).await
}

fn return_spec(w: &World, delivery: Uuid, lines: &[(Uuid, i64)]) -> sty::DeliveryReturnSpec {
    sty::DeliveryReturnSpec {
        delivery_id: delivery,
        book_id: w.book,
        delivery_ref: None,
        return_date: day(),
        lines: lines
            .iter()
            .map(|(line, qty)| sty::DeliveryReturnLineSpec {
                delivery_line_id: *line,
                qty: dec(*qty),
            })
            .collect(),
    }
}

async fn give_back(
    reg: &DbRegistry,
    t: &Tenant,
    spec: sty::DeliveryReturnSpec,
    key: &str,
) -> Result<Execution, SalesError> {
    sales_service::return_delivery(reg, &t.ctx, key, spec).await
}

fn delivery_of(result: &Json) -> Uuid {
    json_uuid(&result["delivery"]["delivery_id"])
}

fn delivery_line_ids(result: &Json) -> Vec<Uuid> {
    result["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| json_uuid(&l["delivery_line_id"]))
        .collect()
}

/// Row counts of everything a delivery, a return or an invoice draft writes.
async fn s7_counts(reg: &DbRegistry, t: &Tenant) -> String {
    scalar(
        reg,
        t,
        "SELECT (SELECT count(*) FROM sales_deliveries) || ':' \
         || (SELECT count(*) FROM sales_delivery_lines) || ':' \
         || (SELECT count(*) FROM inv_stock_movements) || ':' \
         || (SELECT count(*) FROM book_journals) || ':' \
         || (SELECT count(*) FROM inv_source_documents) || ':' \
         || (SELECT count(*) FROM sales_order_events) || ':' \
         || (SELECT count(*) FROM inv_reservation_events) || ':' \
         || (SELECT count(*) FROM commercial_headers_v2) || ':' \
         || (SELECT COALESCE(sum(delivered_qty + returned_qty), 0) FROM sales_order_lines)",
    )
    .await
}

async fn physical_at(reg: &DbRegistry, t: &Tenant, site: Uuid, item: Uuid) -> Decimal {
    d(&scalar(
        reg,
        t,
        &format!(
            "SELECT COALESCE((SELECT sum(qty_physical) FROM inv_stock_balances \
             WHERE warehouse_id = '{site}' AND item_id = '{item}'), 0)"
        ),
    )
    .await)
}

async fn reserved_total_at(reg: &DbRegistry, t: &Tenant, site: Uuid) -> Decimal {
    d(&scalar(
        reg,
        t,
        &format!(
            "SELECT COALESCE((SELECT sum(qty_reserved) FROM inv_stock_balances \
             WHERE warehouse_id = '{site}'), 0)"
        ),
    )
    .await)
}

fn uuid_array(ids: &[Uuid]) -> String {
    format!(
        "ARRAY[{}]::uuid[]",
        ids.iter()
            .map(|i| format!("'{i}'"))
            .collect::<Vec<_>>()
            .join(",")
    )
}

/// A stock movement as the database holds it.
#[derive(Debug)]
struct Mv {
    kind: String,
    warehouse: Uuid,
    location: Uuid,
    qty: Decimal,
    value: Decimal,
    source_document: Option<Uuid>,
    source_movement: Option<Uuid>,
    journal: Option<Uuid>,
}

async fn movement(reg: &DbRegistry, t: &Tenant, id: Uuid) -> Mv {
    let row = scalar(
        reg,
        t,
        &format!(
            "SELECT kind || '|' || warehouse_id || '|' || location_id || '|' || qty_delta \
                    || '|' || value_delta || '|' || COALESCE(source_document_id::text, '-') \
                    || '|' || COALESCE(source_movement_id::text, '-') \
                    || '|' || COALESCE(journal_id::text, '-') \
             FROM inv_stock_movements WHERE movement_id = '{id}'"
        ),
    )
    .await;
    let p: Vec<&str> = row.split('|').collect();
    let opt = |s: &str| (s != "-").then(|| s.parse().unwrap());
    Mv {
        kind: p[0].to_string(),
        warehouse: p[1].parse().unwrap(),
        location: p[2].parse().unwrap(),
        qty: d(p[3]),
        value: d(p[4]),
        source_document: opt(p[5]),
        source_movement: opt(p[6]),
        journal: opt(p[7]),
    }
}

/// What a set of journals posted: (debits and credits to cost of goods sold,
/// debits and credits to inventory, all debits, all credits).
async fn journal_totals(
    reg: &DbRegistry,
    t: &Tenant,
    journals: &[Uuid],
) -> (Decimal, Decimal, Decimal, Decimal, Decimal, Decimal) {
    let v = scalar(
        reg,
        t,
        &format!(
            "SELECT COALESCE(SUM(debit_amount) FILTER (WHERE account_number = '5100'), 0) || ':' \
                 || COALESCE(SUM(credit_amount) FILTER (WHERE account_number = '5100'), 0) || ':' \
                 || COALESCE(SUM(debit_amount) FILTER (WHERE account_number = '1300'), 0) || ':' \
                 || COALESCE(SUM(credit_amount) FILTER (WHERE account_number = '1300'), 0) || ':' \
                 || COALESCE(SUM(debit_amount), 0) || ':' || COALESCE(SUM(credit_amount), 0) \
             FROM book_journal_lines WHERE journal_id = ANY({})",
            uuid_array(journals)
        ),
    )
    .await;
    let p: Vec<Decimal> = v.split(':').map(d).collect();
    (p[0], p[1], p[2], p[3], p[4], p[5])
}

/// A digest of the rows a delivery wrote, so a later step can prove it left
/// them exactly as they were.
async fn rows_digest(
    reg: &DbRegistry,
    t: &Tenant,
    deliveries: &[Uuid],
    movements: &[Uuid],
    journals: &[Uuid],
) -> String {
    scalar(
        reg,
        t,
        &format!(
            "COALESCE((SELECT md5(string_agg(to_jsonb(x)::text, '|' ORDER BY x.delivery_id)) \
                       FROM sales_deliveries x WHERE x.delivery_id = ANY({deliveries})), '-') \
             || COALESCE((SELECT md5(string_agg(to_jsonb(x)::text, '|' ORDER BY x.delivery_line_id)) \
                       FROM sales_delivery_lines x WHERE x.delivery_id = ANY({deliveries})), '-') \
             || COALESCE((SELECT md5(string_agg(to_jsonb(x)::text, '|' ORDER BY x.movement_id)) \
                       FROM inv_stock_movements x WHERE x.movement_id = ANY({movements})), '-') \
             || COALESCE((SELECT md5(string_agg(to_jsonb(x)::text, '|' ORDER BY x.id)) \
                       FROM book_journals x WHERE x.id = ANY({journals})), '-') \
             || COALESCE((SELECT md5(string_agg(to_jsonb(x)::text, '|' ORDER BY x.id)) \
                       FROM book_journal_lines x WHERE x.journal_id = ANY({journals})), '-')",
            deliveries = uuid_array(deliveries),
            movements = uuid_array(movements),
            journals = uuid_array(journals),
        ),
    )
    .await
}

async fn default_location_of(reg: &DbRegistry, t: &Tenant, site: Uuid) -> Uuid {
    scalar(
        reg,
        t,
        &format!(
            "SELECT location_id FROM inv_locations WHERE warehouse_id = '{site}' AND is_default"
        ),
    )
    .await
    .parse()
    .unwrap()
}

/// `receive` at a chosen unit cost and place.
#[allow(clippy::too_many_arguments)]
async fn receive_at(
    reg: &DbRegistry,
    t: &Tenant,
    item: Uuid,
    site: Uuid,
    location: Option<Uuid>,
    qty: i64,
    unit_cost: Decimal,
    key: &str,
) {
    committed(
        &service::receipt(
            reg,
            &t.ctx,
            key,
            ReceiptSpec {
                item_id: item,
                warehouse_id: site,
                location_id: location,
                qty: dec(qty),
                uom: None,
                unit_cost,
                offset_account_number: "2999".into(),
                accounting_date: day(),
                book_id: t.ctx.book_id().expect("book"),
                source_document_id: None,
                source_line_id: None,
                is_return: false,
                exact_value: None,
                source_movement_id: None,
                slot: None,
            },
        )
        .await,
        "receive stock",
    );
}

// ---------------------------------------------------------------------------
// Property 8: delivery conservation
// ---------------------------------------------------------------------------

/// One generated delivery: its lines `(kind, quantity)`, whether the order
/// reserves stock, whether the delivery is made from a site other than the
/// reserved one, whether the person chooses to release the reservation, and
/// the part of each line delivered first.
#[derive(Clone, Debug)]
pub struct P8Scenario {
    pub lines: Vec<(u8, u8)>,
    pub reserve: bool,
    pub other_site: bool,
    pub release: bool,
    pub parts: Vec<u8>,
}

/// A reservation a delivery line has before the delivery: the order line, the
/// reservation, what it still holds and what the line takes, in base units.
struct Earmark {
    seq: usize,
    reservation: Uuid,
    outstanding: i64,
    base: i64,
}

/// Property 8: delivery conservation. For a delivery of two or more lines
/// (distinct and repeated items) the stock removed equals the delivered base
/// quantity, each line has its own movement and journal, the journals' value
/// equals the movements' value, and the reservations consumed equal the
/// reserved part. A reservation at another site is refused unless the person
/// releases it, and a refused delivery changes nothing.
///
/// Validates: Requirements 4.3, 4.4, 5.1.
pub async fn p8_case(reg: &DbRegistry, t: &Tenant, w: &World, s6: &S6, s7: &S7, sc: &P8Scenario) {
    let n = s7.next();
    let reserved_site = s6_site(reg, t, w, s6, "p8r", 1000, 1000).await;
    let other = s6_site(reg, t, w, s6, "p8o", 1000, 1000).await;
    let kinds: Vec<(Kind, i64)> = sc
        .lines
        .iter()
        .map(|(k, q)| (Kind::from_index(*k), 1 + i64::from(*q % 6)))
        .collect();
    let order = confirmed_order(
        reg,
        t,
        w,
        s6,
        reserved_site,
        sc.reserve,
        &kinds,
        &format!("p8-{n}"),
    )
    .await;
    let from = if sc.other_site { other } else { reserved_site };
    let first: Vec<(usize, i64)> = kinds
        .iter()
        .enumerate()
        .map(|(i, (_, q))| (i + 1, 1 + i64::from(sc.parts[i % sc.parts.len()]) % q))
        .collect();
    p8_deliver(
        reg,
        t,
        w,
        s6,
        sc,
        order,
        (reserved_site, from),
        &kinds,
        &first,
        &format!("p8-{n}-a"),
    )
    .await;
    let (_, lines) = order_and_lines(reg, t, order).await;
    let rest: Vec<(usize, i64)> = lines
        .iter()
        .filter(|l| l.outstanding() > Decimal::ZERO)
        .map(|l| (usize::try_from(l.seq).unwrap(), whole(l.outstanding())))
        .collect();
    if !rest.is_empty() {
        p8_deliver(
            reg,
            t,
            w,
            s6,
            sc,
            order,
            (reserved_site, from),
            &kinds,
            &rest,
            &format!("p8-{n}-b"),
        )
        .await;
    }
}

#[allow(clippy::too_many_arguments)]
async fn p8_deliver(
    reg: &DbRegistry,
    t: &Tenant,
    w: &World,
    s6: &S6,
    sc: &P8Scenario,
    order: Uuid,
    (reserved_site, from): (Uuid, Uuid),
    kinds: &[(Kind, i64)],
    lines: &[(usize, i64)],
    tag: &str,
) {
    let what = format!("{tag} on {sc:?}");
    let (_, before_lines) = order_and_lines(reg, t, order).await;

    // What each line should do, from the order as it stands.
    let mut want: BTreeMap<Uuid, i64> = BTreeMap::new();
    let mut stock_seqs: Vec<(usize, i64)> = Vec::new();
    let mut earmarks: Vec<Earmark> = Vec::new();
    for (seq, qty) in lines {
        let kind = kinds[*seq - 1].0;
        let base = qty * kind.per();
        if let Some(item) = item_of(w, s6, kind) {
            *want.entry(item).or_default() += base;
            stock_seqs.push((*seq, base));
            if let Some(reservation) = before_lines[*seq - 1].reservation_id {
                let state = reservation_state(reg, t, reservation).await;
                let (name, outstanding) = state.split_once(':').unwrap();
                if name == "ACTIVE" {
                    earmarks.push(Earmark {
                        seq: *seq,
                        reservation,
                        outstanding: whole(d(outstanding)),
                        base,
                    });
                }
            }
        }
    }
    let mut physical_before = BTreeMap::new();
    for item in want.keys() {
        physical_before.insert(*item, physical_at(reg, t, from, *item).await);
    }
    let reserved_before = reserved_total_at(reg, t, reserved_site).await;
    let counts_before = s7_counts(reg, t).await;
    let order_before = snapshot(reg, t, order, Some(reserved_site)).await;
    let stock_before = (
        stock_state(reg, t, reserved_site).await,
        stock_state(reg, t, from).await,
    );

    let mismatch = !earmarks.is_empty() && from != reserved_site && !sc.release;
    let mut release = sc.release;
    if mismatch {
        let refused = deliver(
            reg,
            t,
            record_spec(w, order, from, lines, false),
            &format!("{tag}-refused"),
        )
        .await;
        let got = refusal(&refused, &what);
        reason_starts(
            &got,
            "FORBIDDEN",
            &format!("reservation_location_mismatch:{}", earmarks[0].seq),
            &what,
        );
        assert_eq!(
            s7_counts(reg, t).await,
            counts_before,
            "{what}: nothing written"
        );
        assert_eq!(
            snapshot(reg, t, order, Some(reserved_site)).await,
            order_before,
            "{what}: the order is unchanged"
        );
        assert_eq!(
            (
                stock_state(reg, t, reserved_site).await,
                stock_state(reg, t, from).await
            ),
            stock_before,
            "{what}: no stock moved"
        );
        release = true;
    }

    let spec = record_spec(w, order, from, lines, release);
    let key = format!("{tag}-deliver");
    let r = deliver(reg, t, spec.clone(), &key).await;
    let result = committed(&r, &what);
    let delivery = delivery_of(&result);
    let delivery_lines = result["lines"].as_array().unwrap();
    assert_eq!(
        delivery_lines.len(),
        lines.len(),
        "{what}: one delivery line per line"
    );
    for (i, (seq, qty)) in lines.iter().enumerate() {
        assert_eq!(
            json_uuid(&delivery_lines[i]["sales_line_id"]),
            line_id(order, *seq),
            "{what}: the line"
        );
        assert_eq!(
            delivery_lines[i]["qty"],
            qty.to_string(),
            "{what}: the quantity"
        );
    }

    // The stock removed equals the base quantity delivered, item by item.
    for (item, base) in &want {
        assert_eq!(
            physical_before[item] - physical_at(reg, t, from, *item).await,
            dec(*base),
            "{what}: stock removed"
        );
    }
    // Each stock line has its own movement and journal.
    let source_document = result["delivery"]["source_document_id"]
        .as_str()
        .map(|s| s.parse::<Uuid>().unwrap());
    assert_eq!(
        source_document.is_some(),
        !stock_seqs.is_empty(),
        "{what}: source document"
    );
    let mut movement_ids = BTreeSet::new();
    let mut journal_ids = Vec::new();
    let mut value_total = Decimal::ZERO;
    for (seq, base) in &stock_seqs {
        let dl = &delivery_lines[lines.iter().position(|(s, _)| s == seq).unwrap()];
        let movement_id = json_uuid(&dl["movement_id"]);
        assert!(
            movement_ids.insert(movement_id),
            "{what}: a movement per line"
        );
        let mv = movement(reg, t, movement_id).await;
        assert_eq!(mv.kind, "ISSUE", "{what}");
        assert_eq!(mv.warehouse, from, "{what}");
        assert_eq!(mv.qty, dec(-*base), "{what}: movement quantity");
        assert_eq!(mv.source_document, source_document, "{what}");
        let journal = json_uuid(&dl["journal_id"]);
        assert_eq!(mv.journal, Some(journal), "{what}: the movement's journal");
        assert!(
            !journal_ids.contains(&journal),
            "{what}: a journal per line"
        );
        journal_ids.push(journal);
        let line_value = d(dl["value"].as_str().unwrap());
        assert_eq!(
            line_value, -mv.value,
            "{what}: line value is the movement's"
        );
        // One balanced journal, DR cost of goods sold, CR inventory.
        let (cogs_dr, cogs_cr, inv_dr, inv_cr, dr, cr) = journal_totals(reg, t, &[journal]).await;
        assert_eq!(
            (cogs_dr, cogs_cr, inv_dr, inv_cr, dr, cr),
            (
                line_value,
                Decimal::ZERO,
                Decimal::ZERO,
                line_value,
                line_value,
                line_value
            ),
            "{what}: DR COGS / CR inventory at the movement's value"
        );
        value_total += line_value;
    }
    let (cogs_dr, _, _, inv_cr, dr, cr) = journal_totals(reg, t, &journal_ids).await;
    assert_eq!(
        (cogs_dr, inv_cr, dr, cr),
        (value_total, value_total, value_total, value_total),
        "{what}: the journals' value equals the movements' value"
    );
    let stock_lines = i64::try_from(stock_seqs.len()).unwrap();
    let after = s7_counts(reg, t).await;
    let (b, a): (Vec<i64>, Vec<i64>) = (
        counts_before.split(':').map(|x| whole(d(x))).collect(),
        after.split(':').map(|x| whole(d(x))).collect(),
    );
    assert_eq!(a[0] - b[0], 1, "{what}: one delivery");
    assert_eq!(
        a[1] - b[1],
        i64::try_from(lines.len()).unwrap(),
        "{what}: its lines"
    );
    assert_eq!(
        a[2] - b[2],
        stock_lines,
        "{what}: a movement per stock line"
    );
    assert_eq!(a[3] - b[3], stock_lines, "{what}: a journal per stock line");
    assert_eq!(
        a[4] - b[4],
        i64::from(stock_lines > 0),
        "{what}: one source document"
    );

    // The reservations consumed equal the reserved part.
    let mut freed = 0;
    let mut released_ids = BTreeSet::new();
    for e in &earmarks {
        let state = reservation_state(reg, t, e.reservation).await;
        let (name, outstanding) = state.split_once(':').unwrap();
        let (want_state, want_left, gone) = if from == reserved_site && e.outstanding >= e.base {
            let left = e.outstanding - e.base;
            (if left == 0 { "CONSUMED" } else { "ACTIVE" }, left, e.base)
        } else {
            released_ids.insert(e.reservation.to_string());
            ("RELEASED", 0, e.outstanding)
        };
        assert_eq!(name, want_state, "{what}: reservation of line {}", e.seq);
        assert_eq!(whole(d(outstanding)), want_left, "{what}: reservation left");
        freed += gone;
    }
    assert_eq!(
        reserved_before - reserved_total_at(reg, t, reserved_site).await,
        dec(freed),
        "{what}: the reserved quantity falls by exactly the reserved part"
    );
    let released: BTreeSet<String> = result["released"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_string())
        .collect();
    assert_eq!(
        released, released_ids,
        "{what}: the released reservations are reported"
    );

    // The order's counters moved by the quantities delivered.
    let (_, after_lines) = order_and_lines(reg, t, order).await;
    for (seq, qty) in lines {
        assert_eq!(
            after_lines[*seq - 1].delivered_qty - before_lines[*seq - 1].delivered_qty,
            dec(*qty),
            "{what}: delivered counter"
        );
    }

    // The same key again answers with the original and writes nothing.
    let again = deliver(reg, t, spec, &key).await;
    assert!(is_replay(&again), "{what}: a replay");
    assert_eq!(delivery_of(&committed(&again, &what)), delivery, "{what}");
    assert_eq!(
        s7_counts(reg, t).await,
        after,
        "{what}: a replay writes nothing"
    );
}

impl P8Scenario {
    /// The container suite has no proptest, so it walks this space: every pair
    /// of line kinds (distinct and repeated items) over each combination of
    /// reserving, the other site and releasing, then a spread of longer orders.
    pub fn all() -> Vec<P8Scenario> {
        let mut out = Vec::new();
        for a in 0..3u8 {
            for b in 0..3u8 {
                for flags in 0..8u8 {
                    out.push(P8Scenario {
                        lines: vec![(a, 3), (b, 4)],
                        reserve: flags & 1 != 0,
                        other_site: flags & 2 != 0,
                        release: flags & 4 != 0,
                        parts: vec![a + 1, b + 2],
                    });
                }
            }
        }
        for (lines, parts) in [
            (vec![(0u8, 1u8), (0, 2), (1, 3), (1, 4)], vec![1u8, 3, 5]),
            (vec![(2, 5), (0, 5), (2, 1), (1, 2), (0, 0)], vec![2, 4]),
            (vec![(1, 5), (1, 5), (1, 5)], vec![0, 1, 2, 3]),
        ] {
            for (reserve, other_site, release) in [
                (true, false, false),
                (true, true, true),
                (true, true, false),
            ] {
                out.push(P8Scenario {
                    lines: lines.clone(),
                    reserve,
                    other_site,
                    release,
                    parts: parts.clone(),
                });
            }
        }
        out
    }
}

// ---------------------------------------------------------------------------
// Property 9: returns are forward-only and never over-reverse
// ---------------------------------------------------------------------------

/// One generated delivery line and the returns taken against it: whether the
/// line is sold by the box, the quantity, two receipt costs that make the
/// average cost a repeating decimal, and the return quantities.
#[derive(Clone, Debug)]
pub struct P9Scenario {
    pub box_kind: bool,
    pub qty: u8,
    pub costs: (u8, u8),
    pub returns: Vec<u8>,
}

/// Property 9: returns are forward-only and never over-reverse. For any
/// sequence of partial returns against a delivery line that issued value V, the
/// total value returned never exceeds V and equals V exactly when the line is
/// fully returned. Each return is a `RETURN_RECEIPT` whose source movement is
/// the delivery movement, and every earlier row is byte-identical after it.
///
/// Validates: Requirement 4.5.
pub async fn p9_case(reg: &DbRegistry, t: &Tenant, w: &World, s6: &S6, s7: &S7, sc: &P9Scenario) {
    let n = s7.next();
    let site = new_warehouse(reg, t, w, "p9").await;
    let (kind, item) = if sc.box_kind {
        (Kind::Box, s6.item_b)
    } else {
        (Kind::Stock, w.item)
    };
    let per = kind.per();
    let total = 3 + i64::from(sc.qty % 7);
    // Two receipts at different costs: the average is not a round number.
    let c1 = Decimal::new(1000 + i64::from(sc.costs.0) * 37, 2);
    let c2 = Decimal::new(1291 + i64::from(sc.costs.1) * 19, 2);
    receive_at(
        reg,
        t,
        item,
        site,
        None,
        61 + i64::from(sc.qty % 20),
        c1,
        &format!("p9-{n}-r1"),
    )
    .await;
    receive_at(
        reg,
        t,
        item,
        site,
        None,
        140 + i64::from(sc.costs.1 % 20),
        c2,
        &format!("p9-{n}-r2"),
    )
    .await;

    let order = confirmed_order(
        reg,
        t,
        w,
        s6,
        site,
        false,
        &[(kind, total)],
        &format!("p9-{n}"),
    )
    .await;
    let delivered = committed(
        &deliver(
            reg,
            t,
            record_spec(w, order, site, &[(1, total)], false),
            &format!("p9-{n}-d"),
        )
        .await,
        "the delivery",
    );
    let delivery = delivery_of(&delivered);
    let dline = delivery_line_ids(&delivered)[0];
    let issued = d(delivered["lines"][0]["value"].as_str().unwrap());
    let delivery_movement = json_uuid(&delivered["lines"][0]["movement_id"]);
    let delivery_journal = json_uuid(&delivered["lines"][0]["journal_id"]);
    assert!(issued > Decimal::ZERO, "the line issued value");

    let mut returned_qty = 0i64;
    let mut returned_value = Decimal::ZERO;
    let mut known_deliveries = vec![delivery];
    let mut known_movements = vec![delivery_movement];
    let mut known_journals = vec![delivery_journal];
    let round4 = |v: Decimal| v.round_dp_with_strategy(4, RoundingStrategy::MidpointNearestEven);
    let mut plan: Vec<i64> = sc
        .returns
        .iter()
        .map(|r| 1 + i64::from(*r) % total)
        .collect();
    let mut step = 0;
    loop {
        let remaining = total - returned_qty;
        if remaining == 0 {
            break;
        }
        // Past the generated returns, the rest comes back in one go.
        let r = if step < plan.len() {
            plan[step]
        } else {
            remaining
        };
        let what = format!("return {step} of {r} (left {remaining}) on {sc:?}");
        let key = format!("p9-{n}-ret-{step}");
        step += 1;
        let counts_before = s7_counts(reg, t).await;
        let digest_before =
            rows_digest(reg, t, &known_deliveries, &known_movements, &known_journals).await;
        let stock_before = stock_state(reg, t, site).await;
        let result = give_back(reg, t, return_spec(w, delivery, &[(dline, r)]), &key).await;
        if r > remaining {
            let got = refusal(&result, &what);
            reason_starts(
                &got,
                "INSUFFICIENT_RESIDUAL",
                "return_exceeds_delivered:",
                &what,
            );
            assert_eq!(
                s7_counts(reg, t).await,
                counts_before,
                "{what}: nothing written"
            );
            assert_eq!(stock_state(reg, t, site).await, stock_before, "{what}");
            // The next step takes the whole remainder.
            plan.truncate(step - 1);
            continue;
        }
        let result = committed(&result, &what);
        let value = d(result["lines"][0]["value"].as_str().unwrap());
        let fully = returned_qty + r == total;
        let expected = if fully {
            issued - returned_value
        } else {
            round4(dec(r) * issued / dec(total)).min(issued - returned_value)
        };
        assert_eq!(value, expected, "{what}: the value the return takes");
        returned_qty += r;
        returned_value += value;
        assert!(returned_value <= issued, "{what}: never over-reverses");
        assert_eq!(
            returned_value == issued,
            fully,
            "{what}: equal exactly when fully returned"
        );

        // A RETURN_RECEIPT sourced from the delivery movement, at that value.
        let return_line = &result["lines"][0];
        assert_eq!(
            json_uuid(&return_line["returns_delivery_line_id"]),
            dline,
            "{what}: the line it corrects"
        );
        let mv_id = json_uuid(&return_line["movement_id"]);
        let mv = movement(reg, t, mv_id).await;
        assert_eq!(mv.kind, "RETURN_RECEIPT", "{what}");
        assert_eq!(
            mv.source_movement,
            Some(delivery_movement),
            "{what}: lineage"
        );
        assert_eq!(mv.qty, dec(r * per), "{what}: stock came back");
        assert_eq!(mv.value, value, "{what}: at the value it left with");
        assert_eq!(mv.warehouse, site, "{what}");
        let journal = json_uuid(&return_line["journal_id"]);
        let (cogs_dr, cogs_cr, inv_dr, inv_cr, _, _) = journal_totals(reg, t, &[journal]).await;
        assert_eq!(
            (cogs_dr, cogs_cr, inv_dr, inv_cr),
            (Decimal::ZERO, value, value, Decimal::ZERO),
            "{what}: DR inventory / CR cost of goods sold"
        );
        // Everything written before is byte for byte what it was.
        assert_eq!(
            rows_digest(reg, t, &known_deliveries, &known_movements, &known_journals).await,
            digest_before,
            "{what}: earlier rows are untouched"
        );
        known_deliveries.push(delivery_of(&result));
        known_movements.push(mv_id);
        known_journals.push(journal);
        // Cost of goods sold net of returns, from the journals alone.
        let (cogs_dr, cogs_cr, ..) = journal_totals(reg, t, &known_journals).await;
        assert_eq!(
            cogs_dr - cogs_cr,
            issued - returned_value,
            "{what}: net COGS"
        );
    }
    assert_eq!(
        returned_value, issued,
        "the whole line came back at its whole value"
    );
    let (header, lines) = order_and_lines(reg, t, order).await;
    assert_eq!(lines[0].returned_qty, dec(total), "returned counter");
    assert_eq!(lines[0].delivered_qty, dec(total), "delivered counter");
    assert_eq!(
        header.lifecycle.as_str(),
        "CONFIRMED",
        "nothing is held again"
    );
    // And nothing more can come back.
    let more = give_back(
        reg,
        t,
        return_spec(w, delivery, &[(dline, 1)]),
        &format!("p9-{n}-more"),
    )
    .await;
    let got = refusal(&more, "a return past the line");
    reason_starts(
        &got,
        "INSUFFICIENT_RESIDUAL",
        "return_exceeds_delivered:",
        "past the line",
    );
}

impl P9Scenario {
    /// The container suite has no proptest, so it walks this space.
    pub fn all() -> Vec<P9Scenario> {
        let mut out = Vec::new();
        for box_kind in [false, true] {
            for qty in [0u8, 2, 4, 6] {
                for returns in [
                    vec![],
                    vec![0u8],
                    vec![0, 0, 0],
                    vec![1, 2],
                    vec![6, 6, 1],
                    vec![2, 0, 5, 1, 3],
                ] {
                    out.push(P9Scenario {
                        box_kind,
                        qty,
                        costs: (qty + 1, 7 - qty),
                        returns,
                    });
                }
            }
        }
        out
    }
}

// ---------------------------------------------------------------------------
// Property 10: invoiced quantity is derived and bounded
// ---------------------------------------------------------------------------

/// One generated life of an order's invoicing: its lines `(kind, quantity)` and
/// steps `(operation, line, quantity)` over deliver, return, draft an invoice,
/// discard the newest draft and issue the oldest.
#[derive(Clone, Debug)]
pub struct P10Scenario {
    pub lines: Vec<(u8, u8)>,
    pub ops: Vec<(u8, u8, u8)>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum DocState {
    Draft,
    Issued,
    Discarded,
}

/// The model of one invoice: its header, the version a draft carries, its
/// state, and its lines `(order line index, quantity)`.
struct Doc {
    header: Uuid,
    state: DocState,
    lines: Vec<(usize, i64)>,
}

/// What the invoices of the order bill per order line right now, live meaning
/// a draft or an issued one.
fn live_invoiced(docs: &[Doc], idx: usize) -> i64 {
    docs.iter()
        .filter(|d| d.state != DocState::Discarded)
        .flat_map(|d| d.lines.iter())
        .filter(|(i, _)| *i == idx)
        .map(|(_, q)| q)
        .sum()
}

/// Property 10: invoiced quantity is derived and bounded. The quantity of an
/// order line that invoices carry is read from the live (draft and issued)
/// invoice lines naming it, so a discarded draft makes its quantity invoiceable
/// again; drafting bills exactly delivered less returned less what is already
/// invoiced and refuses `nothing_to_invoice` when that is nothing; and issuing
/// is refused (`invoice_exceeds_delivered:<line>`) when the invoice, with the
/// other issued invoices of the same order line, bills more than the customer
/// holds.
///
/// Validates: Requirements 4.6, 4.7.
pub async fn p10_case(reg: &DbRegistry, t: &Tenant, w: &World, s6: &S6, s7: &S7, sc: &P10Scenario) {
    let n = s7.next();
    let site = s6_site(reg, t, w, s6, "p10", 1000, 1000).await;
    let kinds: Vec<(Kind, i64)> = sc
        .lines
        .iter()
        .map(|(k, q)| (Kind::from_index(*k), 2 + i64::from(*q % 5)))
        .collect();
    let order = confirmed_order(reg, t, w, s6, site, false, &kinds, &format!("p10-{n}")).await;
    // Per order line: (delivered, returned).
    let mut held: Vec<(i64, i64)> = vec![(0, 0); kinds.len()];
    let mut dels: Vec<Dl> = Vec::new();
    let mut docs_model: Vec<Doc> = Vec::new();
    let mut invoiced_events = 0i64;

    for (step, (op, li, q)) in sc.ops.iter().copied().enumerate() {
        let idx = usize::from(li) % kinds.len();
        let qty = 1 + i64::from(q % 5);
        let tag = format!("p10-{n}-{step}");
        let what = format!("step {step} op {} on {sc:?}", op % 5);
        let net = |held: &[(i64, i64)], i: usize| held[i].0 - held[i].1;
        match op % 5 {
            // deliver
            0 => {
                let r = deliver(
                    reg,
                    t,
                    record_spec(w, order, site, &[(idx + 1, qty)], false),
                    &tag,
                )
                .await;
                if qty <= kinds[idx].1 - net(&held, idx) {
                    let result = committed(&r, &what);
                    held[idx].0 += qty;
                    dels.push(Dl {
                        id: delivery_of(&result),
                        lines: vec![DlLine {
                            idx,
                            id: delivery_line_ids(&result)[0],
                            qty,
                            returned: 0,
                        }],
                    });
                } else {
                    refusal(&r, &what);
                }
            }
            // return against the latest delivery of the line
            1 => {
                let target = dels.iter().rev().find_map(|dl| {
                    dl.lines
                        .iter()
                        .find(|l| l.idx == idx && l.qty > l.returned)
                        .map(|l| (dl.id, l.id, l.qty - l.returned))
                });
                if let Some((delivery, line, remaining)) = target {
                    let r = qty.min(remaining);
                    committed(
                        &give_back(reg, t, return_spec(w, delivery, &[(line, r)]), &tag).await,
                        &what,
                    );
                    held[idx].1 += r;
                    for dl in dels.iter_mut() {
                        for l in dl.lines.iter_mut().filter(|l| l.id == line) {
                            l.returned += r;
                        }
                    }
                }
            }
            // draft an invoice for what is delivered and not yet invoiced
            2 => {
                let billable: Vec<(usize, i64)> = (0..kinds.len())
                    .map(|i| (i, (net(&held, i) - live_invoiced(&docs_model, i)).max(0)))
                    .filter(|(_, q)| *q > 0)
                    .collect();
                let before = s7_counts(reg, t).await;
                let r = sales_service::invoice_order(
                    reg,
                    &t.ctx,
                    &tag,
                    sty::InvoiceFromOrderSpec {
                        sales_order_id: order,
                        series_id: None,
                        payment_terms_id: None,
                        due_date: None,
                        memo: None,
                    },
                )
                .await;
                if billable.is_empty() {
                    let got = refusal(&r, &what);
                    assert_eq!(
                        got,
                        ("FORBIDDEN".to_string(), "nothing_to_invoice".to_string()),
                        "{what}"
                    );
                    assert_eq!(s7_counts(reg, t).await, before, "{what}: nothing written");
                } else {
                    let result = committed(&r, &what);
                    let header = json_uuid(&result["header_id"]);
                    invoiced_events += 1;
                    // The draft carries exactly the billable quantities, each
                    // naming its order line, at the order's price.
                    let draft_lines = scalar(
                        reg,
                        t,
                        &format!(
                            "SELECT string_agg(source_line_ref || '|' || quantity || '|' || unit_price, ';' ORDER BY ordinal) \
                             FROM commercial_lines_v2 WHERE header_id = '{header}'"
                        ),
                    )
                    .await;
                    let found: Vec<(String, Decimal, Decimal)> = draft_lines
                        .split(';')
                        .map(|l| {
                            let p: Vec<&str> = l.split('|').collect();
                            (p[0].to_string(), d(p[1]), d(p[2]))
                        })
                        .collect();
                    let expected: Vec<(String, Decimal, Decimal)> = billable
                        .iter()
                        .map(|(i, q)| {
                            (
                                format!("sales-line:{}", line_id(order, i + 1)),
                                dec(*q),
                                d(&price_of(*i)),
                            )
                        })
                        .collect();
                    assert_eq!(found, expected, "{what}: the draft's lines");
                    assert_eq!(
                        scalar(reg, t, &format!("SELECT status FROM commercial_headers_v2 WHERE header_id = '{header}'")).await,
                        "DRAFT",
                        "{what}"
                    );
                    docs_model.push(Doc {
                        header,
                        state: DocState::Draft,
                        lines: billable,
                    });
                }
            }
            // discard the newest draft
            3 => {
                if let Some(doc) = docs_model
                    .iter_mut()
                    .rev()
                    .find(|d| d.state == DocState::Draft)
                {
                    committed(
                        &docs::discard_document(
                            reg,
                            &t.ctx,
                            &tag,
                            dty::DiscardSpec {
                                header_id: doc.header,
                                expected_version: 1,
                            },
                        )
                        .await,
                        &what,
                    );
                    doc.state = DocState::Discarded;
                }
            }
            // issue the oldest draft
            _ => {
                let issued_others: Vec<(usize, i64)> = docs_model
                    .iter()
                    .filter(|d| d.state == DocState::Issued)
                    .flat_map(|d| d.lines.iter().copied())
                    .collect();
                if let Some(pos) = docs_model.iter().position(|d| d.state == DocState::Draft) {
                    // The first line, in order, whose running total with the
                    // other issued invoices passes what the customer holds.
                    let mut running = vec![0i64; kinds.len()];
                    let mut violation = None;
                    for (ordinal, (i, q)) in docs_model[pos].lines.iter().enumerate() {
                        running[*i] += q;
                        let elsewhere: i64 = issued_others
                            .iter()
                            .filter(|(j, _)| j == i)
                            .map(|(_, q)| q)
                            .sum();
                        if running[*i] + elsewhere > net(&held, *i) {
                            violation = Some(ordinal + 1);
                            break;
                        }
                    }
                    let header = docs_model[pos].header;
                    let r = docs::issue_document(
                        reg,
                        &t.ctx,
                        &tag,
                        IssueSpec {
                            header_id: header,
                            expected_version: 1,
                            series_id: None,
                            book_id: Some(w.book),
                            accounting_date: day(),
                            issue_date: None,
                            approval_id: None,
                            rate_version_id: None,
                        },
                    )
                    .await;
                    match violation {
                        Some(ordinal) => {
                            let got = refusal(&r, &what);
                            assert_eq!(
                                got,
                                (
                                    "FORBIDDEN".to_string(),
                                    format!("invoice_exceeds_delivered:{ordinal}")
                                ),
                                "{what}"
                            );
                            assert_eq!(
                                scalar(reg, t, &format!("SELECT status FROM commercial_headers_v2 WHERE header_id = '{header}'")).await,
                                "DRAFT",
                                "{what}: a refused issue leaves the draft"
                            );
                        }
                        None => {
                            committed(&r, &what);
                            docs_model[pos].state = DocState::Issued;
                        }
                    }
                }
            }
        }

        // The invoiced quantity is derived from the live invoice lines, the
        // order's counters match the model and its journal is gapless.
        for i in 0..kinds.len() {
            let derived = scalar(
                reg,
                t,
                &format!(
                    "SELECT COALESCE(SUM(l.quantity), 0) FROM commercial_lines_v2 l \
                     JOIN commercial_headers_v2 h ON h.header_id = l.header_id \
                     WHERE l.source_line_ref = 'sales-line:{}' AND h.status IN ('DRAFT', 'ISSUED')",
                    line_id(order, i + 1)
                ),
            )
            .await;
            assert_eq!(
                d(&derived),
                dec(live_invoiced(&docs_model, i)),
                "{what}: derived invoiced quantity of line {}",
                i + 1
            );
        }
        let (header, lines) = order_and_lines(reg, t, order).await;
        for (i, l) in lines.iter().enumerate() {
            assert_eq!(l.delivered_qty, dec(held[i].0), "{what}: delivered");
            assert_eq!(l.returned_qty, dec(held[i].1), "{what}: returned");
        }
        let events = scalar(
            reg,
            t,
            &format!(
                "SELECT count(*) || ':' || COALESCE(max(seq), 0) || ':' || count(DISTINCT seq) \
                 FROM sales_order_events WHERE sales_order_id = '{order}'"
            ),
        )
        .await;
        let ne = header.event_seq;
        assert_eq!(events, format!("{ne}:{ne}:{ne}"), "{what}: event journal");
        assert_eq!(
            scalar(reg, t, &format!("SELECT count(*) FROM sales_order_events WHERE sales_order_id = '{order}' AND kind = 'INVOICED'")).await,
            invoiced_events.to_string(),
            "{what}: one INVOICED event per draft"
        );
    }
}

impl P10Scenario {
    /// The container suite has no proptest, so it walks this space: short lives
    /// over every pair of the five operations, then longer ones with returns
    /// that leave an issued invoice over what is held.
    pub fn all() -> Vec<P10Scenario> {
        let mut out = Vec::new();
        for a in 0..5u8 {
            for b in 0..5u8 {
                out.push(P10Scenario {
                    lines: vec![(0, 3), (1, 1)],
                    ops: vec![(0, 0, 4), (0, 1, 2), (a, 0, 1), (b, 1, 3)],
                });
            }
        }
        for ops in [
            vec![
                (0u8, 0u8, 4u8),
                (2, 0, 0),
                (4, 0, 0),
                (1, 0, 1),
                (2, 0, 0),
                (4, 0, 0),
            ],
            vec![
                (0, 0, 4),
                (0, 1, 4),
                (2, 0, 0),
                (3, 0, 0),
                (2, 0, 0),
                (4, 0, 0),
                (2, 0, 0),
            ],
            vec![
                (0, 0, 2),
                (2, 0, 0),
                (1, 0, 1),
                (4, 0, 0),
                (0, 0, 2),
                (2, 0, 0),
                (4, 0, 0),
            ],
            vec![
                (0, 0, 1),
                (2, 0, 0),
                (2, 0, 0),
                (0, 1, 1),
                (2, 0, 0),
                (4, 0, 0),
                (4, 0, 0),
            ],
            vec![
                (0, 2, 4),
                (2, 0, 0),
                (1, 2, 4),
                (4, 0, 0),
                (2, 0, 0),
                (3, 0, 0),
                (2, 0, 0),
            ],
        ] {
            out.push(P10Scenario {
                lines: vec![(0, 3), (1, 2), (2, 4)],
                ops,
            });
        }
        out
    }
}

// ---------------------------------------------------------------------------
// Property 23: lock order
// ---------------------------------------------------------------------------

/// One generated set of multi-line commands: the delivery's lines `(kind,
/// quantity)`, whether the order reserves stock and is delivered from another
/// site, whether the lines are named in reverse, and the mix of a purchase
/// order's lines for the receipt and its return.
#[derive(Clone, Debug)]
pub struct P23Scenario {
    pub lines: Vec<(u8, u8)>,
    pub reserve: bool,
    pub other_site: bool,
    pub reversed: bool,
    pub receipt: Vec<u8>,
}

/// The balance keys a trace locked, in the order each was first locked.
fn first_balances(events: &[LockEvent]) -> Vec<(Uuid, Uuid, Uuid)> {
    let mut seen = Vec::new();
    for e in events {
        if let LockEvent::Balance {
            item_id,
            warehouse_id,
            location_id,
        } = e
        {
            let key = (*item_id, *warehouse_id, *location_id);
            if !seen.contains(&key) {
                seen.push(key);
            }
        }
    }
    seen
}

/// The shape every multi-line command's trace has: the document first, the
/// entity profile before any balance, exactly the expected balances sorted,
/// every balance before the first journal, and one journal per `journals`.
fn assert_trace(
    what: &str,
    events: &[LockEvent],
    first_table: &str,
    keys: &BTreeSet<(Uuid, Uuid, Uuid)>,
    journals: usize,
) {
    lock_trace::check_order(events).unwrap_or_else(|e| panic!("{what}: {e}\n{events:#?}"));
    match events.first() {
        Some(LockEvent::Header { table, .. }) => assert_eq!(*table, first_table, "{what}"),
        other => panic!("{what}: the first lock is {other:?}"),
    }
    let balances = first_balances(events);
    let expected: Vec<_> = keys.iter().copied().collect();
    assert_eq!(balances, expected, "{what}: every balance, once, sorted");
    let position = |pred: &dyn Fn(&LockEvent) -> bool| events.iter().position(pred);
    if !keys.is_empty() {
        let profile = position(&|e| matches!(e, LockEvent::Profile { .. }))
            .unwrap_or_else(|| panic!("{what}: the profile is never locked"));
        let first_balance = position(&|e| matches!(e, LockEvent::Balance { .. })).unwrap();
        assert!(
            profile < first_balance,
            "{what}: the profile precedes the balances"
        );
    }
    let journal_events = events
        .iter()
        .filter(|e| matches!(e, LockEvent::Journal))
        .count();
    assert_eq!(journal_events, journals, "{what}: journals entered");
    if let Some(first_journal) = position(&|e| matches!(e, LockEvent::Journal)) {
        // A balance inside a movement may be locked again after a journal; its
        // first acquisition is what must come before the first journal.
        for key in &balances {
            let first = position(&|e| {
                matches!(e, LockEvent::Balance { item_id, warehouse_id, location_id }
                    if (*item_id, *warehouse_id, *location_id) == *key)
            })
            .unwrap();
            assert!(
                first < first_journal,
                "{what}: every balance is locked before the first journal"
            );
        }
    }
}

/// Property 23, trace order: every multi-line command of this slice and of
/// slice S4 (`sales.delivery.record` and `.return`, `procurement.receipt.receive`
/// as a receipt and as a return) takes its locks in the documented order, under
/// any order the lines are named in.
///
/// Validates: Requirements 3.3, 4.4, 10.3.
pub async fn p23_case(reg: &DbRegistry, t: &Tenant, w: &World, s6: &S6, s7: &S7, sc: &P23Scenario) {
    let s4 = &s7.s4;
    let n = s7.next();
    let reserved_site = s6_site(reg, t, w, s6, "p23r", 500, 500).await;
    let other = s6_site(reg, t, w, s6, "p23o", 500, 500).await;
    let kinds: Vec<(Kind, i64)> = sc
        .lines
        .iter()
        .map(|(k, q)| (Kind::from_index(*k), 1 + i64::from(*q % 4)))
        .collect();
    let order = confirmed_order(
        reg,
        t,
        w,
        s6,
        reserved_site,
        sc.reserve,
        &kinds,
        &format!("p23-{n}"),
    )
    .await;
    let from = if sc.other_site { other } else { reserved_site };
    let mut lines: Vec<(usize, i64)> = kinds
        .iter()
        .enumerate()
        .map(|(i, (_, q))| (i + 1, *q))
        .collect();
    if sc.reversed {
        lines.reverse();
    }
    let what = format!("delivery on {sc:?}");
    let stock_items: BTreeSet<Uuid> = kinds
        .iter()
        .filter_map(|(k, _)| item_of(w, s6, *k))
        .collect();
    let location = default_location_of(reg, t, from).await;
    let mut keys: BTreeSet<(Uuid, Uuid, Uuid)> =
        stock_items.iter().map(|i| (*i, from, location)).collect();
    let reserved_location = default_location_of(reg, t, reserved_site).await;
    let stock_lines = kinds.iter().filter(|(k, _)| k.is_stock()).count();

    // A reservation at another site refuses the delivery, having locked what it
    // had by then in order; the person then chooses to release it.
    let mut release = false;
    if sc.reserve && sc.other_site && stock_lines > 0 {
        let (refused, events) = lock_trace::capture(deliver(
            reg,
            t,
            record_spec(w, order, from, &lines, false),
            &format!("p23-{n}-refused"),
        ))
        .await;
        refusal(&refused, &what);
        lock_trace::check_order(&events)
            .unwrap_or_else(|e| panic!("{what}: refused: {e}\n{events:#?}"));
        release = true;
        keys.extend(
            stock_items
                .iter()
                .map(|i| (*i, reserved_site, reserved_location)),
        );
    }
    let (r, events) = lock_trace::capture(deliver(
        reg,
        t,
        record_spec(w, order, from, &lines, release),
        &format!("p23-{n}-deliver"),
    ))
    .await;
    let delivered = committed(&r, &what);
    let keys_here = if stock_lines > 0 {
        keys.clone()
    } else {
        BTreeSet::new()
    };
    assert_trace(&what, &events, "sales_orders", &keys_here, stock_lines);

    // Issuing the invoice for what was delivered takes the order's header, then
    // its lines by seq, like the delivery did.
    let what = format!("invoice issue on {sc:?}");
    let invoice = drafted_invoice(reg, t, order, &format!("p23-{n}-invoice")).await;
    let (r, events) =
        lock_trace::capture(issue_invoice(reg, t, w, invoice, &format!("p23-{n}-issue"))).await;
    committed(&r, &what);
    assert_issue_trace(&what, &events, order, kinds.len());

    // Take every line back.
    let what = format!("return on {sc:?}");
    // (The delivery's lines are numbered in the order's own line order.)
    let back: Vec<(Uuid, i64)> = delivery_line_ids(&delivered)
        .into_iter()
        .zip(&kinds)
        .map(|(id, (_, q))| (id, *q))
        .collect();
    let (r, events) = lock_trace::capture(give_back(
        reg,
        t,
        return_spec(w, delivery_of(&delivered), &back),
        &format!("p23-{n}-return"),
    ))
    .await;
    committed(&r, &what);
    let return_keys: BTreeSet<_> = if stock_lines > 0 {
        stock_items.iter().map(|i| (*i, from, location)).collect()
    } else {
        BTreeSet::new()
    };
    assert_trace(&what, &events, "sales_orders", &return_keys, stock_lines);

    // A purchase order's receipt and its return.
    let mixes: Vec<LineMix> = sc
        .receipt
        .iter()
        .map(|k| {
            [
                LineMix::StockA,
                LineMix::StockB,
                LineMix::Plain,
                LineMix::Service,
            ][usize::from(*k) % 4]
        })
        .collect();
    let po_lines: Vec<(LineMix, i64, i64)> = mixes
        .iter()
        .map(|m| match m {
            LineMix::StockA => (*m, 2, 10),
            LineMix::StockB => (*m, 2, 120),
            _ => (*m, 2, 7),
        })
        .collect();
    let po = s4_seed_po(reg, t, w, s4, &po_lines).await;
    let mut quantities: Vec<(usize, i64)> = (0..po_lines.len()).map(|i| (i, 2)).collect();
    if sc.reversed {
        quantities.reverse();
    }
    let receipt_stock = mixes.iter().filter(|m| m.is_stock()).count();
    let receipt_plain = mixes.len() - receipt_stock;
    let other_location = default_location_of(reg, t, other).await;
    let receipt_keys: BTreeSet<(Uuid, Uuid, Uuid)> = mixes
        .iter()
        .filter(|m| m.is_stock())
        .map(|m| {
            (
                if *m == LineMix::StockA {
                    w.item
                } else {
                    s4.item_b
                },
                other,
                other_location,
            )
        })
        .collect();
    let what = format!("receipt on {sc:?}");
    let spec = s4_spec(
        w,
        &po,
        Some(other),
        &format!("P23-{n}-R"),
        "RECEIPT",
        &quantities,
    );
    let (r, events) =
        lock_trace::capture(s4_receive(reg, t, &spec, &format!("p23-{n}-receive"))).await;
    committed(&r, &what);
    let accruals = usize::from(receipt_plain > 0);
    assert_trace(
        &what,
        &events,
        "proc_purchase_orders",
        &receipt_keys,
        receipt_stock + accruals,
    );
    // Only goods go back: a service acceptance cannot be returned.
    let returnable: Vec<(usize, i64)> = quantities
        .iter()
        .copied()
        .filter(|(i, _)| mixes[*i] != LineMix::Service)
        .collect();
    if !returnable.is_empty() {
        let what = format!("receipt return on {sc:?}");
        let spec = s4_spec(
            w,
            &po,
            Some(other),
            &format!("P23-{n}-X"),
            "RETURN",
            &returnable,
        );
        let (r, events) =
            lock_trace::capture(s4_receive(reg, t, &spec, &format!("p23-{n}-give-back"))).await;
        committed(&r, &what);
        let reversals = usize::from(mixes.contains(&LineMix::Plain));
        assert_trace(
            &what,
            &events,
            "proc_purchase_orders",
            &receipt_keys,
            receipt_stock + reversals,
        );
    }
}

impl P23Scenario {
    /// The container suite has no proptest, so it walks this space: every
    /// ordered pair of line kinds with the reserving and site choices, the
    /// lines named forward and in reverse, and a few longer mixes.
    pub fn all() -> Vec<P23Scenario> {
        let mut out = Vec::new();
        for a in 0..3u8 {
            for b in 0..3u8 {
                for flags in 0..8u8 {
                    out.push(P23Scenario {
                        lines: vec![(a, 1), (b, 2)],
                        reserve: flags & 1 != 0,
                        other_site: flags & 2 != 0,
                        reversed: flags & 4 != 0,
                        receipt: vec![a, b + 1],
                    });
                }
            }
        }
        for (lines, receipt) in [
            (vec![(0u8, 1u8), (1, 2), (0, 3), (1, 0)], vec![0u8, 1, 2, 3]),
            (vec![(1, 3), (0, 1), (2, 2)], vec![3, 2, 1, 0]),
            (vec![(1, 1), (1, 2), (0, 3)], vec![1, 1, 0, 0]),
        ] {
            for (reserve, other_site, reversed) in [
                (true, true, true),
                (true, false, false),
                (false, false, true),
            ] {
                out.push(P23Scenario {
                    lines: lines.clone(),
                    reserve,
                    other_site,
                    reversed,
                    receipt: receipt.clone(),
                });
            }
        }
        out
    }
}

/// Run every future to completion on this task, polling them all each time any
/// of them is woken, so their database calls are in flight together.
async fn join_all<F: Future>(futures: Vec<F>) -> Vec<F::Output> {
    let mut futures: Vec<Pin<Box<F>>> = futures.into_iter().map(Box::pin).collect();
    let mut done: Vec<Option<F::Output>> = (0..futures.len()).map(|_| None).collect();
    std::future::poll_fn(|cx| {
        let mut pending = false;
        for (future, slot) in futures.iter_mut().zip(done.iter_mut()) {
            if slot.is_none() {
                match future.as_mut().poll(cx) {
                    Poll::Ready(value) => *slot = Some(value),
                    Poll::Pending => pending = true,
                }
            }
        }
        if pending {
            Poll::Pending
        } else {
            Poll::Ready(())
        }
    })
    .await;
    done.into_iter()
        .map(|d| d.expect("every future finished"))
        .collect()
}

/// Property 23, concurrency: sixteen deliveries and receipts over overlapping
/// items, whose lines are named in opposite orders, run together with the issue
/// of four invoices racing the rest of their orders' deliveries (orders whose
/// line ids sort against their seq). None is
/// refused for a deadlock (`40P01`), and the final balances equal what the same
/// commands give in any order (every unit is received and delivered at one cost,
/// so quantity and value are order-independent).
///
/// Validates: Requirements 3.3, 4.4, 10.3.
pub async fn p23_concurrent_commands_do_not_deadlock(
    reg: &DbRegistry,
    t: &Tenant,
    w: &World,
    s6: &S6,
    s7: &S7,
) {
    let s4 = &s7.s4;
    let n = s7.next();
    let site = s6_site(reg, t, w, s6, "p23c", 500, 500).await;
    // Eight orders, half naming the widget first and half the gadget first.
    let mut orders = Vec::new();
    for i in 0..8usize {
        let widgets = 2 + i64::try_from(i % 3).unwrap();
        let boxes = 1 + i64::try_from(i % 2).unwrap();
        let lines = if i % 2 == 0 {
            vec![(Kind::Stock, widgets), (Kind::Box, boxes)]
        } else {
            vec![(Kind::Box, boxes), (Kind::Stock, widgets)]
        };
        let order =
            confirmed_order(reg, t, w, s6, site, false, &lines, &format!("p23c-{n}-{i}")).await;
        let seqs: Vec<(usize, i64)> = lines
            .iter()
            .enumerate()
            .map(|(j, (_, q))| (j + 1, *q))
            .collect();
        orders.push((order, seqs, widgets, boxes));
    }
    // Eight purchase orders over the widget and the S4 gadget, in both orders.
    let mut receipts = Vec::new();
    for i in 0..8usize {
        let widgets = 3 + i64::try_from(i % 2).unwrap();
        let boxes = 2 + i64::try_from(i % 3).unwrap();
        let po_lines = if i % 2 == 0 {
            vec![
                (LineMix::StockA, widgets, 10),
                (LineMix::StockB, boxes, 120),
            ]
        } else {
            vec![
                (LineMix::StockB, boxes, 120),
                (LineMix::StockA, widgets, 10),
            ]
        };
        let po = s4_seed_po(reg, t, w, s4, &po_lines).await;
        let quantities: Vec<(usize, i64)> = po_lines
            .iter()
            .enumerate()
            .map(|(j, (_, q, _))| (j, *q))
            .collect();
        receipts.push((po, quantities, widgets, boxes));
    }

    // Four orders whose line ids sort against their seq, each half delivered with
    // its invoice drafted: the rest of each delivery and the issue of its invoice
    // then race on the same order.
    let mut invoiced = Vec::new();
    for i in 0..4usize {
        let order = order_with_inverted_line_ids(
            reg,
            t,
            w,
            s6,
            site,
            &[(Kind::Stock, 2), (Kind::Box, 2)],
            &format!("p23c-{n}-invoiced-{i}"),
        )
        .await;
        committed(
            &deliver(
                reg,
                t,
                record_spec(w, order, site, &[(1, 1), (2, 1)], false),
                &format!("p23c-{n}-first-half-{i}"),
            )
            .await,
            "the first half",
        );
        let header = drafted_invoice(reg, t, order, &format!("p23c-{n}-draft-{i}")).await;
        invoiced.push((order, header));
    }

    let widgets_before = physical_at(reg, t, site, w.item).await;
    let gadgets_before = physical_at(reg, t, site, s6.item_b).await;
    let mut futures: Vec<Pin<Box<dyn Future<Output = String> + '_>>> = Vec::new();
    for (i, (order, header)) in invoiced.iter().enumerate() {
        let spec = record_spec(w, *order, site, &[(1, 1), (2, 1)], false);
        futures.push(Box::pin(async move {
            let r = deliver(reg, t, spec, &format!("p23c-{n}-second-half-{i}")).await;
            outcome_of(&r)
        }));
        futures.push(Box::pin(async move {
            let r = issue_invoice(reg, t, w, *header, &format!("p23c-{n}-issue-{i}")).await;
            outcome_of(&r)
        }));
    }
    for (i, (order, seqs, _, _)) in orders.iter().enumerate() {
        let spec = record_spec(w, *order, site, seqs, false);
        futures.push(Box::pin(async move {
            let r = deliver(reg, t, spec, &format!("p23c-{n}-deliver-{i}")).await;
            outcome_of(&r)
        }));
    }
    for (i, (po, quantities, _, _)) in receipts.iter().enumerate() {
        let spec = s4_spec(
            w,
            po,
            Some(site),
            &format!("P23C-{n}-{i}"),
            "RECEIPT",
            quantities,
        );
        futures.push(Box::pin(async move {
            let r = s4_receive(reg, t, &spec, &format!("p23c-{n}-receive-{i}")).await;
            outcome_of(&r)
        }));
    }
    let outcomes = join_all(futures).await;
    for (i, o) in outcomes.iter().enumerate() {
        assert_eq!(o, "SUCCEEDED", "command {i} of the twenty-four: {o}");
    }
    // Each half-delivered order took one more widget and one more box.
    let second_halves = i64::try_from(invoiced.len()).unwrap();
    let delivered_widgets: i64 =
        orders.iter().map(|(_, _, widgets, _)| widgets).sum::<i64>() + second_halves;
    let delivered_boxes: i64 =
        orders.iter().map(|(_, _, _, boxes)| boxes).sum::<i64>() + second_halves;
    let received_widgets: i64 = receipts.iter().map(|(_, _, widgets, _)| widgets).sum();
    let received_boxes: i64 = receipts.iter().map(|(_, _, _, boxes)| boxes).sum();
    let widgets = physical_at(reg, t, site, w.item).await;
    assert_eq!(
        widgets - widgets_before,
        dec(received_widgets - delivered_widgets),
        "widgets: received less delivered"
    );
    assert_eq!(
        physical_at(reg, t, site, s6.item_b).await - gadgets_before,
        dec((received_boxes - delivered_boxes) * 12),
        "gadgets: received less delivered, by the box"
    );
    // One cost throughout: the value is the quantity at ten, whatever the order.
    let value = d(&scalar(
        reg,
        t,
        &format!(
            "SELECT COALESCE(sum(value), 0) FROM inv_stock_balances WHERE warehouse_id = '{site}'"
        ),
    )
    .await);
    let quantity = d(&scalar(
        reg,
        t,
        &format!("SELECT COALESCE(sum(qty_physical), 0) FROM inv_stock_balances WHERE warehouse_id = '{site}'"),
    )
    .await);
    assert_eq!(
        value,
        quantity * dec(UNIT_COST),
        "value equals quantity at one cost"
    );
    // Every delivery is complete: nothing is left outstanding.
    for (order, _, _, _) in &orders {
        let (header, _) = order_and_lines(reg, t, *order).await;
        assert_eq!(header.lifecycle.as_str(), "DELIVERED");
    }
    for (order, invoice) in &invoiced {
        let (header, _) = order_and_lines(reg, t, *order).await;
        assert_eq!(header.lifecycle.as_str(), "DELIVERED");
        assert_eq!(
            scalar(
                reg,
                t,
                &format!("SELECT status FROM commercial_headers_v2 WHERE header_id = '{invoice}'")
            )
            .await,
            "ISSUED",
            "the invoice issued while the rest was delivered"
        );
    }
}

fn outcome_of<E: LaneError>(r: &Result<Execution, E>) -> String {
    let (state, code, reason) = receipt_of(r);
    match code {
        None => state.to_string(),
        Some(code) => format!("{state}:{code}:{}", reason.unwrap_or_default()),
    }
}

// ---------------------------------------------------------------------------
// Property 25 (delivery part): writes refuse another entity's ids
// ---------------------------------------------------------------------------

/// The other entity's delivery rows, in the same tenant schema.
pub struct S7Foreign {
    delivery: Uuid,
    delivery_line: Uuid,
    location: Uuid,
}

pub async fn s7_foreign_setup(reg: &DbRegistry, t: &Tenant, w: &World, f: &S6Foreign) -> S7Foreign {
    let id = Uuid::new_v4;
    let (delivery, delivery_line, location, cmd) = (id(), id(), id(), id());
    let other = w.foreign_entity;
    exec(
        reg,
        t,
        &format!(
            "SET LOCAL session_replication_role = replica; \
             INSERT INTO inv_locations (location_id, entity_id, warehouse_id, code, is_default, created_command_id) \
             VALUES ('{location}', '{other}', '{}', 'BIN7', false, '{cmd}'); \
             INSERT INTO sales_deliveries (delivery_id, entity_id, source_kind, sales_order_id, doc_kind, \
               delivery_ref, delivery_date, warehouse_id, book_id, created_command_id) \
             VALUES ('{delivery}', '{other}', 'SALES_ORDER', '{}', 'DELIVERY', 'THEIRS-D1', '2026-06-15', '{}', '{}', '{cmd}'); \
             INSERT INTO sales_delivery_lines (delivery_line_id, entity_id, delivery_id, seq, sales_line_id, qty) \
             VALUES ('{delivery_line}', '{other}', '{delivery}', 1, '{}', 1)",
            w.foreign_warehouse, f.order, w.foreign_warehouse, f.book, f.line,
        ),
    )
    .await;
    S7Foreign {
        delivery,
        delivery_line,
        location,
    }
}

/// One way to hand a delivery command an id of another entity.
#[derive(Clone, Copy)]
enum DeliveryProbe {
    RecordOrder,
    RecordWarehouse,
    RecordLocation,
    RecordBook,
    RecordLine,
    ReturnDelivery,
    ReturnLine,
    ReturnBook,
    InvoiceOrder,
}

impl DeliveryProbe {
    const ALL: [DeliveryProbe; 9] = [
        DeliveryProbe::RecordOrder,
        DeliveryProbe::RecordWarehouse,
        DeliveryProbe::RecordLocation,
        DeliveryProbe::RecordBook,
        DeliveryProbe::RecordLine,
        DeliveryProbe::ReturnDelivery,
        DeliveryProbe::ReturnLine,
        DeliveryProbe::ReturnBook,
        DeliveryProbe::InvoiceOrder,
    ];

    fn name(self) -> &'static str {
        match self {
            DeliveryProbe::RecordOrder => "record: order",
            DeliveryProbe::RecordWarehouse => "record: warehouse",
            DeliveryProbe::RecordLocation => "record: location",
            DeliveryProbe::RecordBook => "record: book",
            DeliveryProbe::RecordLine => "record: order line",
            DeliveryProbe::ReturnDelivery => "return: delivery",
            DeliveryProbe::ReturnLine => "return: delivery line",
            DeliveryProbe::ReturnBook => "return: book",
            DeliveryProbe::InvoiceOrder => "invoice: order",
        }
    }

    fn foreign_id(self, w: &World, f: &S6Foreign, g: &S7Foreign) -> Uuid {
        match self {
            DeliveryProbe::RecordOrder | DeliveryProbe::InvoiceOrder => f.order,
            DeliveryProbe::RecordWarehouse => w.foreign_warehouse,
            DeliveryProbe::RecordLocation => g.location,
            DeliveryProbe::RecordBook | DeliveryProbe::ReturnBook => f.book,
            DeliveryProbe::RecordLine => f.line,
            DeliveryProbe::ReturnDelivery => g.delivery,
            DeliveryProbe::ReturnLine => g.delivery_line,
        }
    }
}

/// Property 25, delivery part: `sales.delivery.record`, `.return` and
/// `sales.order.invoice`, given an order, order line, warehouse, location, book,
/// delivery or delivery line of the other entity, are refused `not_found`
/// exactly as for a random id, and write nothing.
///
/// Validates: Requirement 10.4.
#[allow(clippy::too_many_arguments)]
pub async fn p25_deliveries_case(
    reg: &DbRegistry,
    t: &Tenant,
    w: &World,
    s6: &S6,
    s7: &S7,
    foreign: &S6Foreign,
    other: &S7Foreign,
    random: Uuid,
) {
    let n = s7.next();
    let site = s6_site(reg, t, w, s6, "p25d", 100, 100).await;
    let order = confirmed_order(
        reg,
        t,
        w,
        s6,
        site,
        false,
        &[(Kind::Stock, 3), (Kind::Plain, 1)],
        &format!("p25d-{n}"),
    )
    .await;
    let first = committed(
        &deliver(
            reg,
            t,
            record_spec(w, order, site, &[(1, 1)], false),
            &format!("p25d-{n}-first"),
        )
        .await,
        "a first delivery",
    );
    let (delivery, dline) = (delivery_of(&first), delivery_line_ids(&first)[0]);
    for probe in DeliveryProbe::ALL {
        let what = probe.name();
        let foreign_id = probe.foreign_id(w, foreign, other);
        let run = |id: Uuid, key: String| async move {
            match probe {
                DeliveryProbe::RecordOrder => {
                    let mut spec = record_spec(w, order, site, &[(1, 1)], false);
                    spec.sales_order_id = id;
                    deliver(reg, t, spec, &key).await
                }
                DeliveryProbe::RecordWarehouse => {
                    deliver(reg, t, record_spec(w, order, id, &[(1, 1)], false), &key).await
                }
                DeliveryProbe::RecordLocation => {
                    let mut spec = record_spec(w, order, site, &[(1, 1)], false);
                    spec.lines[0].location_id = Some(id);
                    deliver(reg, t, spec, &key).await
                }
                DeliveryProbe::RecordBook => {
                    let mut spec = record_spec(w, order, site, &[(1, 1)], false);
                    spec.book_id = id;
                    deliver(reg, t, spec, &key).await
                }
                DeliveryProbe::RecordLine => {
                    let mut spec = record_spec(w, order, site, &[(1, 1)], false);
                    spec.lines[0].sales_line_id = id;
                    deliver(reg, t, spec, &key).await
                }
                DeliveryProbe::ReturnDelivery => {
                    give_back(reg, t, return_spec(w, id, &[(dline, 1)]), &key).await
                }
                DeliveryProbe::ReturnLine => {
                    give_back(reg, t, return_spec(w, delivery, &[(id, 1)]), &key).await
                }
                DeliveryProbe::ReturnBook => {
                    let mut spec = return_spec(w, delivery, &[(dline, 1)]);
                    spec.book_id = id;
                    give_back(reg, t, spec, &key).await
                }
                DeliveryProbe::InvoiceOrder => {
                    sales_service::invoice_order(
                        reg,
                        &t.ctx,
                        &key,
                        sty::InvoiceFromOrderSpec {
                            sales_order_id: id,
                            series_id: None,
                            payment_terms_id: None,
                            due_date: None,
                            memo: None,
                        },
                    )
                    .await
                }
            }
        };
        let before = s7_counts(reg, t).await;
        let unknown = run(random, format!("p25d-{n}-{what}-u")).await;
        let found = run(foreign_id, format!("p25d-{n}-{what}-f")).await;
        assert_eq!(s7_counts(reg, t).await, before, "{what}: nothing written");
        let (uc, ur) = refusal(&unknown, &format!("{what}: an unknown id"));
        let (fc, fr) = refusal(&found, &format!("{what}: another entity's id"));
        assert_eq!(uc, "RESOURCE_NOT_FOUND", "{what}: {ur}");
        assert_eq!(fc, uc, "{what}: the same refusal code");
        assert_eq!(
            fr.replace(&foreign_id.to_string(), "ID"),
            ur.replace(&random.to_string(), "ID"),
            "{what}: the same wording, so no existence oracle across entities"
        );
    }
    // The other entity's delivery is untouched.
    assert_eq!(
        scalar(
            reg,
            t,
            &format!(
                "SELECT count(*) FROM sales_deliveries WHERE delivery_id = '{}'",
                other.delivery
            )
        )
        .await,
        "1"
    );
}

// ---------------------------------------------------------------------------
// the delivery commands, one behaviour at a time
// ---------------------------------------------------------------------------

/// Refusals leave nothing behind; a delivery of a line that moves no stock
/// writes no movement; references are the person's own or numbered after the
/// order; a stock line leaves from the location named; an order in another book
/// is not delivered in this one; a closed order takes no delivery.
///
/// Validates: Requirements 4.3, 4.4, 10.3.
pub async fn s7_deliveries_validate_reference_and_place(
    reg: &DbRegistry,
    t: &Tenant,
    w: &World,
    s6: &S6,
    s7: &S7,
) {
    let n = s7.next();
    let tag = format!("s7a-{n}");
    let site = s6_site(reg, t, w, s6, "s7a", 1000, 1000).await;
    let location = default_location_of(reg, t, site).await;

    // A draft is not deliverable.
    let draft = new_order(
        reg,
        t,
        create_spec(
            w,
            s6.customer,
            vec![line_spec(s6, Kind::Stock, 2, "5", "0")],
            Some(site),
            false,
            None,
        ),
        &format!("{tag}-draft"),
    )
    .await;
    let r = deliver(
        reg,
        t,
        record_spec(w, draft, site, &[(1, 1)], false),
        &format!("{tag}-draft-deliver"),
    )
    .await;
    reason_starts(
        &refusal(&r, "a draft"),
        "FORBIDDEN",
        "order_not_deliverable:DRAFT",
        "a draft",
    );

    let order = confirmed_order(
        reg,
        t,
        w,
        s6,
        site,
        false,
        &[(Kind::Stock, 5), (Kind::Plain, 4), (Kind::Box, 2)],
        &tag,
    )
    .await;
    let before = s7_counts(reg, t).await;
    let state = stock_state(reg, t, site).await;
    type Edit = Box<dyn Fn(&mut sty::DeliveryRecordSpec)>;
    let refusals: Vec<(&str, Edit, &str, &str)> = vec![
        (
            "no lines",
            Box::new(|s| s.lines.clear()),
            "FORBIDDEN",
            "lines_required",
        ),
        (
            "more than is outstanding",
            Box::new(|s| s.lines[0].qty = dec(6)),
            "INSUFFICIENT_RESIDUAL",
            "delivery_exceeds_outstanding:1:",
        ),
        (
            "a zero quantity",
            Box::new(|s| s.lines[0].qty = Decimal::ZERO),
            "FORBIDDEN",
            "qty_not_positive:1",
        ),
        (
            "a line twice",
            Box::new(|s| {
                let again = s.lines[0].clone();
                s.lines.push(again);
            }),
            "FORBIDDEN",
            "sales_line_duplicated:1",
        ),
        (
            "a location on a line that moves no stock",
            Box::new(move |s| {
                s.lines = vec![sty::DeliveryLineSpec {
                    sales_line_id: line_id(order, 2),
                    qty: dec(1),
                    location_id: Some(location),
                }]
            }),
            "FORBIDDEN",
            "location_not_for_plain_line:2",
        ),
        (
            "a reference that is too long",
            Box::new(|s| s.delivery_ref = Some("x".repeat(128))),
            "FORBIDDEN",
            "delivery_ref_invalid",
        ),
    ];
    for (i, (what, edit, code, prefix)) in refusals.iter().enumerate() {
        let mut spec = record_spec(w, order, site, &[(1, 1)], false);
        edit(&mut spec);
        let r = deliver(reg, t, spec, &format!("{tag}-refusal-{i}")).await;
        reason_starts(&refusal(&r, what), code, prefix, what);
        assert_eq!(s7_counts(reg, t).await, before, "{what}: nothing written");
        assert_eq!(
            stock_state(reg, t, site).await,
            state,
            "{what}: no stock moved"
        );
    }
    // Not enough stock at the site: the whole delivery is refused.
    let tiny = s6_site(reg, t, w, s6, "s7a-tiny", 2, 2).await;
    let before = s7_counts(reg, t).await;
    let state = stock_state(reg, t, site).await;
    let r = deliver(
        reg,
        t,
        record_spec(w, order, tiny, &[(2, 1), (1, 3)], false),
        &format!("{tag}-tiny"),
    )
    .await;
    reason_starts(
        &refusal(&r, "short of stock"),
        "INSUFFICIENT_RESIDUAL",
        "inventory:insufficient_available:",
        "short of stock",
    );
    assert_eq!(
        s7_counts(reg, t).await,
        before,
        "short of stock: nothing written"
    );

    // A line that moves no stock is delivered as quantity only.
    let plain = committed(
        &deliver(
            reg,
            t,
            record_spec(w, order, site, &[(2, 4)], false),
            &format!("{tag}-plain"),
        )
        .await,
        "a plain delivery",
    );
    assert!(plain["lines"][0]["movement_id"].is_null(), "no movement");
    assert!(plain["lines"][0]["journal_id"].is_null(), "no journal");
    assert!(plain["lines"][0]["inv_item_id"].is_null(), "no item");
    assert!(
        plain["delivery"]["source_document_id"].is_null(),
        "no source document"
    );
    let a = s7_counts(reg, t).await;
    let (b, a): (Vec<i64>, Vec<i64>) = (
        before.split(':').map(|x| whole(d(x))).collect(),
        a.split(':').map(|x| whole(d(x))).collect(),
    );
    assert_eq!(
        (
            a[0] - b[0],
            a[1] - b[1],
            a[2] - b[2],
            a[3] - b[3],
            a[4] - b[4]
        ),
        (1, 1, 0, 0, 0),
        "a delivery and a line; no movement, journal or source document"
    );
    assert_eq!(stock_state(reg, t, site).await, state, "no stock moved");
    let (header, lines) = order_and_lines(reg, t, order).await;
    assert_eq!(lines[1].delivered_qty, dec(4));
    assert_eq!(header.lifecycle.as_str(), "PARTIALLY_DELIVERED");
    let number = header.order_number.clone().unwrap();
    assert_eq!(
        plain["delivery"]["delivery_ref"],
        format!("{number}-D1"),
        "numbered after the order"
    );

    // The next default reference follows it; a person's own reference is kept
    // and cannot be used twice on one order, whatever its case.
    let second = committed(
        &deliver(
            reg,
            t,
            record_spec(w, order, site, &[(1, 1)], false),
            &format!("{tag}-second"),
        )
        .await,
        "a second delivery",
    );
    assert_eq!(second["delivery"]["delivery_ref"], format!("{number}-D2"));
    let mut own = record_spec(w, order, site, &[(1, 1)], false);
    own.delivery_ref = Some(" DN-7 ".into());
    let kept = committed(
        &deliver(reg, t, own.clone(), &format!("{tag}-own")).await,
        "an own reference",
    );
    assert_eq!(kept["delivery"]["delivery_ref"], "DN-7");
    own.delivery_ref = Some("dn-7".into());
    let mid = s7_counts(reg, t).await;
    let r = deliver(reg, t, own, &format!("{tag}-own-again")).await;
    assert_eq!(
        refusal(&r, "a reference used twice").0,
        "IDEMPOTENCY_CONFLICT"
    );
    assert_eq!(
        s7_counts(reg, t).await,
        mid,
        "a reference used twice: nothing written"
    );

    // A stock line leaves from the location named, and only from there.
    let bin = committed(
        &service::create_location(
            reg,
            &t.ctx,
            &format!("{tag}-bin"),
            LocationCreateSpec {
                warehouse_id: site,
                code: "BIN-A".into(),
                is_default: None,
            },
        )
        .await,
        "a second location",
    )["location_id"]
        .as_str()
        .unwrap()
        .parse::<Uuid>()
        .unwrap();
    receive_at(
        reg,
        t,
        w.item,
        site,
        Some(bin),
        10,
        dec(UNIT_COST),
        &format!("{tag}-bin-stock"),
    )
    .await;
    let at_default = scalar(
        reg,
        t,
        &format!("SELECT qty_physical FROM inv_stock_balances WHERE item_id = '{}' AND location_id = '{location}'", w.item),
    )
    .await;
    let mut from_bin = record_spec(w, order, site, &[(1, 2)], false);
    from_bin.lines[0].location_id = Some(bin);
    let moved = committed(
        &deliver(reg, t, from_bin, &format!("{tag}-from-bin")).await,
        "from the second location",
    );
    assert_eq!(json_uuid(&moved["lines"][0]["location_id"]), bin);
    let mv = movement(reg, t, json_uuid(&moved["lines"][0]["movement_id"])).await;
    assert_eq!((mv.warehouse, mv.location, mv.qty), (site, bin, dec(-2)));
    assert_eq!(
        scalar(
            reg,
            t,
            &format!("SELECT qty_physical FROM inv_stock_balances WHERE item_id = '{}' AND location_id = '{location}'", w.item)
        )
        .await,
        at_default,
        "the default location is untouched"
    );
    // Taking it back returns it to the location it left.
    let back = committed(
        &give_back(
            reg,
            t,
            return_spec(w, delivery_of(&moved), &[(delivery_line_ids(&moved)[0], 1)]),
            &format!("{tag}-from-bin-back"),
        )
        .await,
        "a return to the second location",
    );
    let mv = movement(reg, t, json_uuid(&back["lines"][0]["movement_id"])).await;
    assert_eq!(
        (mv.kind.as_str(), mv.location, mv.qty),
        ("RETURN_RECEIPT", bin, dec(1))
    );
    assert_eq!(json_uuid(&back["lines"][0]["location_id"]), bin);

    // An order in another book of the entity is not delivered in this one.
    let book_id = Uuid::new_v4();
    exec(
        reg,
        t,
        &format!(
            "INSERT INTO books (id, entity_id, code, name, kind, lifecycle) \
             VALUES ('{book_id}', '{}', 'SEC7', 'Second book', 'SECONDARY', 'DRAFT')",
            w.entity
        ),
    )
    .await;
    let mut other_book = create_spec(
        w,
        s6.customer,
        vec![line_spec(s6, Kind::Plain, 1, "3", "0")],
        Some(site),
        false,
        None,
    );
    other_book.book_id = Some(book_id);
    let elsewhere = new_order(reg, t, other_book, &format!("{tag}-other-book")).await;
    committed(
        &confirm(reg, t, elsewhere, &format!("{tag}-other-book-confirm")).await,
        "confirm",
    );
    let r = deliver(
        reg,
        t,
        record_spec(w, elsewhere, site, &[(1, 1)], false),
        &format!("{tag}-other-book-deliver"),
    )
    .await;
    reason_starts(
        &refusal(&r, "another book"),
        "FORBIDDEN",
        "book_mismatch",
        "another book",
    );

    // A closed order takes no delivery, but its deliveries can still come back.
    committed(
        &sales_service::close_order(
            reg,
            &t.ctx,
            &format!("{tag}-close"),
            close_spec(order, None),
        )
        .await,
        "close short",
    );
    let r = deliver(
        reg,
        t,
        record_spec(w, order, site, &[(3, 1)], false),
        &format!("{tag}-closed"),
    )
    .await;
    reason_starts(
        &refusal(&r, "a closed order"),
        "FORBIDDEN",
        "order_not_deliverable:CLOSED",
        "a closed order",
    );
    committed(
        &give_back(
            reg,
            t,
            return_spec(
                w,
                delivery_of(&second),
                &[(delivery_line_ids(&second)[0], 1)],
            ),
            &format!("{tag}-closed-return"),
        )
        .await,
        "a return to a closed order",
    );
    let (header, _) = order_and_lines(reg, t, order).await;
    assert_eq!(
        header.lifecycle.as_str(),
        "CLOSED",
        "a return leaves it closed"
    );
}

/// Returns: what is refused leaves nothing behind, a line that moved no stock
/// comes back as quantity only, references are numbered after the order,
/// a return is not itself returned, and a repeated key writes nothing.
///
/// Validates: Requirements 4.5, 10.3.
pub async fn s7_returns_validate_reference_and_replay(
    reg: &DbRegistry,
    t: &Tenant,
    w: &World,
    s6: &S6,
    s7: &S7,
) {
    let n = s7.next();
    let tag = format!("s7b-{n}");
    let site = s6_site(reg, t, w, s6, "s7b", 1000, 1000).await;
    let order = confirmed_order(
        reg,
        t,
        w,
        s6,
        site,
        false,
        &[(Kind::Stock, 4), (Kind::Plain, 2)],
        &tag,
    )
    .await;
    let delivered = committed(
        &deliver(
            reg,
            t,
            record_spec(w, order, site, &[(1, 4), (2, 2)], false),
            &format!("{tag}-d"),
        )
        .await,
        "the delivery",
    );
    let delivery = delivery_of(&delivered);
    let lines = delivery_line_ids(&delivered);
    let before = s7_counts(reg, t).await;
    let state = stock_state(reg, t, site).await;
    type Edit = Box<dyn Fn(&mut sty::DeliveryReturnSpec)>;
    let first = lines[0];
    let refusals: Vec<(&str, Edit, &str, &str)> = vec![
        (
            "no lines",
            Box::new(|s| s.lines.clear()),
            "FORBIDDEN",
            "lines_required",
        ),
        (
            "a zero quantity",
            Box::new(|s| s.lines[0].qty = Decimal::ZERO),
            "FORBIDDEN",
            "qty_not_positive:1",
        ),
        (
            "more than was delivered",
            Box::new(|s| s.lines[0].qty = dec(5)),
            "INSUFFICIENT_RESIDUAL",
            "return_exceeds_delivered:1:",
        ),
        (
            "a line twice",
            Box::new(move |s| {
                s.lines.push(sty::DeliveryReturnLineSpec {
                    delivery_line_id: first,
                    qty: dec(1),
                })
            }),
            "FORBIDDEN",
            "delivery_line_duplicated:1",
        ),
        (
            "a reference that is too long",
            Box::new(|s| s.delivery_ref = Some("x".repeat(128))),
            "FORBIDDEN",
            "delivery_ref_invalid",
        ),
    ];
    for (i, (what, edit, code, prefix)) in refusals.iter().enumerate() {
        let mut spec = return_spec(w, delivery, &[(lines[0], 1)]);
        edit(&mut spec);
        let r = give_back(reg, t, spec, &format!("{tag}-refusal-{i}")).await;
        reason_starts(&refusal(&r, what), code, prefix, what);
        assert_eq!(s7_counts(reg, t).await, before, "{what}: nothing written");
        assert_eq!(
            stock_state(reg, t, site).await,
            state,
            "{what}: no stock moved"
        );
    }

    // A plain line comes back as quantity only; the reference is numbered.
    let plain = committed(
        &give_back(
            reg,
            t,
            return_spec(w, delivery, &[(lines[1], 1)]),
            &format!("{tag}-plain"),
        )
        .await,
        "a plain return",
    );
    assert!(
        plain["lines"][0]["movement_id"].is_null() && plain["lines"][0]["journal_id"].is_null()
    );
    assert!(plain["delivery"]["source_document_id"].is_null());
    assert_eq!(stock_state(reg, t, site).await, state, "no stock moved");
    let (header, order_lines) = order_and_lines(reg, t, order).await;
    assert_eq!(order_lines[1].returned_qty, dec(1));
    let number = header.order_number.unwrap();
    assert_eq!(plain["delivery"]["delivery_ref"], format!("{number}-R1"));
    assert_eq!(plain["delivery"]["doc_kind"], "RETURN");
    assert_eq!(
        json_uuid(&plain["delivery"]["returns_delivery_id"]),
        delivery
    );

    // A stock line: the next reference, then a person's own, used once.
    let stock = committed(
        &give_back(
            reg,
            t,
            return_spec(w, delivery, &[(lines[0], 1)]),
            &format!("{tag}-stock"),
        )
        .await,
        "a stock return",
    );
    assert_eq!(stock["delivery"]["delivery_ref"], format!("{number}-R2"));
    assert!(
        stock["delivery"]["source_document_id"].is_string(),
        "its source document"
    );
    let mut own = return_spec(w, delivery, &[(lines[0], 1)]);
    own.delivery_ref = Some("RT-1".into());
    committed(
        &give_back(reg, t, own.clone(), &format!("{tag}-own")).await,
        "an own reference",
    );
    own.delivery_ref = Some("rt-1".into());
    let mid = s7_counts(reg, t).await;
    let r = give_back(reg, t, own, &format!("{tag}-own-again")).await;
    assert_eq!(
        refusal(&r, "a reference used twice").0,
        "IDEMPOTENCY_CONFLICT"
    );
    assert_eq!(s7_counts(reg, t).await, mid);

    // A return is not itself returned.
    let r = give_back(
        reg,
        t,
        return_spec(w, delivery_of(&stock), &[(delivery_line_ids(&stock)[0], 1)]),
        &format!("{tag}-of-a-return"),
    )
    .await;
    reason_starts(
        &refusal(&r, "a return of a return"),
        "FORBIDDEN",
        "delivery_is_a_return",
        "a return of a return",
    );

    // The same key again answers with the original and writes nothing.
    let key = format!("{tag}-replay");
    let spec = return_spec(w, delivery, &[(lines[0], 1)]);
    let one = give_back(reg, t, spec.clone(), &key).await;
    let after = s7_counts(reg, t).await;
    let again = give_back(reg, t, spec, &key).await;
    assert!(is_replay(&again));
    assert_eq!(
        delivery_of(&committed(&again, "replay")),
        delivery_of(&committed(&one, "first"))
    );
    assert_eq!(s7_counts(reg, t).await, after, "a replay writes nothing");
}

fn invoice_spec(order: Uuid) -> sty::InvoiceFromOrderSpec {
    sty::InvoiceFromOrderSpec {
        sales_order_id: order,
        series_id: None,
        payment_terms_id: None,
        due_date: None,
        memo: None,
    }
}

/// The invoice drafted from an order: refused for a draft and when there is
/// nothing to bill, billed at the order's price for exactly what was delivered
/// and not yet invoiced, once per key, and a discarded draft makes its quantity
/// invoiceable again.
///
/// Validates: Requirements 4.6, 4.7.
pub async fn s7_invoice_from_an_order(reg: &DbRegistry, t: &Tenant, w: &World, s6: &S6, s7: &S7) {
    let n = s7.next();
    let tag = format!("s7c-{n}");
    let site = s6_site(reg, t, w, s6, "s7c", 1000, 1000).await;
    let draft = new_order(
        reg,
        t,
        create_spec(
            w,
            s6.customer,
            vec![line_spec(s6, Kind::Stock, 2, "5", "0")],
            None,
            false,
            None,
        ),
        &format!("{tag}-draft"),
    )
    .await;
    let invoice = |order: Uuid, key: String| async move {
        sales_service::invoice_order(reg, &t.ctx, &key, invoice_spec(order)).await
    };
    let r = invoice(draft, format!("{tag}-draft-invoice")).await;
    reason_starts(
        &refusal(&r, "a draft"),
        "FORBIDDEN",
        "order_not_invoiceable:DRAFT",
        "a draft",
    );

    // A discount and a tax code travel to the invoice with the price.
    let mut stock_line = line_spec(s6, Kind::Stock, 5, "19.99", "10");
    stock_line.tax_code = Some(s6.tax_code.clone());
    let order = new_order(
        reg,
        t,
        create_spec(
            w,
            s6.customer,
            vec![
                stock_line,
                line_spec(s6, Kind::Box, 3, "100", "0"),
                line_spec(s6, Kind::Plain, 2, "4", "0"),
            ],
            Some(site),
            false,
            None,
        ),
        &format!("{tag}-order"),
    )
    .await;
    committed(
        &confirm(reg, t, order, &format!("{tag}-confirm")).await,
        "confirm",
    );
    let before = s7_counts(reg, t).await;
    let r = invoice(order, format!("{tag}-nothing")).await;
    assert_eq!(
        refusal(&r, "nothing delivered"),
        ("FORBIDDEN".into(), "nothing_to_invoice".into())
    );
    assert_eq!(
        s7_counts(reg, t).await,
        before,
        "nothing delivered: nothing written"
    );

    committed(
        &deliver(
            reg,
            t,
            record_spec(w, order, site, &[(1, 2), (2, 1)], false),
            &format!("{tag}-d1"),
        )
        .await,
        "the first delivery",
    );
    let first = committed(
        &invoice(order, format!("{tag}-first")).await,
        "the first invoice",
    );
    let header = json_uuid(&first["header_id"]);
    assert_eq!(first["deduplicated"], false);
    let billed: Vec<(String, String)> = first["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| {
            (
                l["sales_line_id"].as_str().unwrap().to_string(),
                l["qty"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    assert_eq!(
        billed,
        vec![
            (line_id(order, 1).to_string(), "2".to_string()),
            (line_id(order, 2).to_string(), "1".to_string()),
        ],
        "only what was delivered, in line order"
    );
    let (number, party, currency, status, kind, memo, book) = {
        let row = scalar(
            reg,
            t,
            &format!(
                "SELECT document_number IS NULL || '|' || party_id || '|' || currency || '|' || status \
                        || '|' || document_kind || '|' || memo || '|' || book_id \
                 FROM commercial_headers_v2 WHERE header_id = '{header}'"
            ),
        )
        .await;
        let p: Vec<String> = row.split('|').map(str::to_string).collect();
        (
            p[0].clone(),
            p[1].clone(),
            p[2].clone(),
            p[3].clone(),
            p[4].clone(),
            p[5].clone(),
            p[6].clone(),
        )
    };
    let order_number = order_and_lines(reg, t, order).await.0.order_number.unwrap();
    assert_eq!(
        (
            number.as_str(),
            party.as_str(),
            currency.as_str(),
            status.as_str(),
            kind.as_str()
        ),
        (
            "true",
            s6.customer.to_string().as_str(),
            "EUR",
            "DRAFT",
            "INVOICE"
        )
    );
    assert_eq!(
        memo,
        format!("Sales order {order_number}"),
        "the default memo names the order"
    );
    assert_eq!(book, w.book.to_string());
    // The lines carry the catalog item, price, discount, tax code and unit.
    let lines = scalar(
        reg,
        t,
        &format!(
            "SELECT string_agg(source_line_ref || '|' || catalog_item_id || '|' || quantity || '|' || unit_price \
                    || '|' || discount_percent || '|' || COALESCE(tax_code, '-') || '|' || COALESCE(uom_code, '-'), \
                    ';' ORDER BY ordinal) FROM commercial_lines_v2 WHERE header_id = '{header}'"
        ),
    )
    .await;
    let parts: Vec<Vec<&str>> = lines.split(';').map(|l| l.split('|').collect()).collect();
    assert_eq!(parts.len(), 2);
    assert_eq!(parts[0][0], format!("sales-line:{}", line_id(order, 1)));
    assert_eq!(parts[0][1], s6.cat_stock.to_string());
    assert_eq!(
        (d(parts[0][2]), d(parts[0][3]), d(parts[0][4])),
        (dec(2), d("19.99"), dec(10))
    );
    assert_eq!((parts[0][5], parts[0][6]), (s6.tax_code.as_str(), "-"));
    assert_eq!(parts[1][1], s6.cat_box.to_string());
    assert_eq!((d(parts[1][2]), d(parts[1][3])), (dec(1), dec(100)));
    assert_eq!((parts[1][5], parts[1][6]), ("-", "BOX"));

    // Everything delivered is invoiced: nothing more, and a repeated key answers
    // with the original.
    let r = invoice(order, format!("{tag}-again")).await;
    assert_eq!(
        refusal(&r, "all invoiced"),
        ("FORBIDDEN".into(), "nothing_to_invoice".into())
    );
    let mid = s7_counts(reg, t).await;
    let replay = invoice(order, format!("{tag}-first")).await;
    assert!(is_replay(&replay));
    assert_eq!(
        json_uuid(&committed(&replay, "replay")["header_id"]),
        header
    );
    assert_eq!(s7_counts(reg, t).await, mid, "a replay writes nothing");

    // The order's lines report what live invoices bill and what is left to bill.
    let billed_lines = read(
        reg,
        t,
        "list_order_lines",
        vec![
            text(&w.entity.to_string()),
            text(&order.to_string()),
            none(),
            limit(500),
        ],
    )
    .await;
    let invoiced = |rows: &[Json]| -> Vec<(String, String)> {
        rows.iter()
            .map(|l| {
                (
                    l["invoiced_qty"].as_str().unwrap().to_string(),
                    l["invoiceable_qty"].as_str().unwrap().to_string(),
                )
            })
            .collect()
    };
    assert_eq!(
        invoiced(&billed_lines),
        vec![
            ("2".to_string(), "0".to_string()),
            ("1".to_string(), "0".to_string()),
            ("0".to_string(), "0".to_string()),
        ],
        "what the draft bills is not billable again, and nothing is left to bill"
    );

    // More delivered, more to invoice: only the new quantity, and the plain line
    // joins.
    committed(
        &deliver(
            reg,
            t,
            record_spec(w, order, site, &[(1, 1), (3, 2)], false),
            &format!("{tag}-d2"),
        )
        .await,
        "the second delivery",
    );
    let second = committed(
        &invoice(order, format!("{tag}-second")).await,
        "the second invoice",
    );
    let billed: Vec<String> = second["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["qty"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(billed, ["1", "2"], "the new stock unit and the plain line");
    // A return lowers what can be invoiced: the unit comes back before billing.
    let delivered_again = committed(
        &deliver(
            reg,
            t,
            record_spec(w, order, site, &[(1, 1)], false),
            &format!("{tag}-d3"),
        )
        .await,
        "the third delivery",
    );
    committed(
        &give_back(
            reg,
            t,
            return_spec(
                w,
                delivery_of(&delivered_again),
                &[(delivery_line_ids(&delivered_again)[0], 1)],
            ),
            &format!("{tag}-r3"),
        )
        .await,
        "taken back",
    );
    let r = invoice(order, format!("{tag}-after-return")).await;
    assert_eq!(
        refusal(&r, "returned before billing").1,
        "nothing_to_invoice"
    );

    // A discarded draft makes its quantity invoiceable again.
    committed(
        &docs::discard_document(
            reg,
            &t.ctx,
            &format!("{tag}-discard"),
            dty::DiscardSpec {
                header_id: header,
                expected_version: 1,
            },
        )
        .await,
        "discard the first draft",
    );
    let after_discard = read(
        reg,
        t,
        "list_order_lines",
        vec![
            text(&w.entity.to_string()),
            text(&order.to_string()),
            none(),
            limit(500),
        ],
    )
    .await;
    assert_eq!(
        after_discard[0]["invoiceable_qty"], "2",
        "a discarded draft bills nothing, so its quantity can be billed again"
    );
    let third = committed(
        &invoice(order, format!("{tag}-third")).await,
        "the invoice after a discard",
    );
    let billed: Vec<(String, String)> = third["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| {
            (
                l["sales_line_id"].as_str().unwrap().to_string(),
                l["qty"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    assert_eq!(
        billed,
        vec![
            (line_id(order, 1).to_string(), "2".to_string()),
            (line_id(order, 2).to_string(), "1".to_string()),
        ],
        "the discarded draft's quantities can be invoiced again"
    );
    assert_eq!(
        scalar(
            reg,
            t,
            &format!("SELECT count(*) FROM sales_order_events WHERE sales_order_id = '{order}' AND kind = 'INVOICED'")
        )
        .await,
        "3",
        "one INVOICED event per draft"
    );
}

/// An invoice line that names no order line of the entity (an unknown id, one
/// of another entity, or no id at all) is refused at issue, and an invoice with
/// no sales-order reference issues as before.
///
/// Validates: Requirements 4.7, 10.4.
pub async fn s7_issue_refuses_lines_without_an_order_line(
    reg: &DbRegistry,
    t: &Tenant,
    w: &World,
    s6: &S6,
    s7: &S7,
    foreign: &S6Foreign,
) {
    let n = s7.next();
    let draft = |reference: Option<String>, key: String| async move {
        committed(
            &docs::draft_document(
                reg,
                &t.ctx,
                &key,
                dty::DraftSpec {
                    kind: dty::DocumentKind::Invoice,
                    party_id: s6.customer,
                    book_id: w.book,
                    series_id: None,
                    currency: "EUR".into(),
                    payment_terms_id: None,
                    due_date: None,
                    original_header_id: None,
                    independent_credit_reason: None,
                    doc_discount_percent: None,
                    doc_discount_amount: None,
                    memo: "no order line".into(),
                    source_channel: "API".into(),
                    lines: vec![dty::DraftLineSpec {
                        catalog_item_id: None,
                        description: "A line".into(),
                        quantity: "1.00000000".into(),
                        unit_price: "5.0000".into(),
                        uom_code: None,
                        discount_percent: None,
                        tax_code: None,
                        tax_mode: None,
                        account_id: None,
                        dimension_set_id: None,
                        source_line_ref: reference,
                        tax: Default::default(),
                    }],
                    tax: Default::default(),
                },
            )
            .await,
            "the draft",
        )["header_id"]
            .as_str()
            .unwrap()
            .parse::<Uuid>()
            .unwrap()
    };
    let issue = |header: Uuid, key: String| async move {
        docs::issue_document(
            reg,
            &t.ctx,
            &key,
            IssueSpec {
                header_id: header,
                expected_version: 1,
                series_id: None,
                book_id: Some(w.book),
                accounting_date: day(),
                issue_date: None,
                approval_id: None,
                rate_version_id: None,
            },
        )
        .await
    };
    for (what, reference) in [
        (
            "an unknown order line",
            format!("sales-line:{}", Uuid::new_v4()),
        ),
        (
            "another entity's order line",
            format!("sales-line:{}", foreign.line),
        ),
        (
            "a reference that is no id",
            "sales-line:not-an-id".to_string(),
        ),
    ] {
        let header = draft(Some(reference), format!("s7d-{n}-{what}-draft")).await;
        let r = issue(header, format!("s7d-{n}-{what}-issue")).await;
        assert_eq!(
            refusal(&r, what),
            ("FORBIDDEN".to_string(), "sales_line_unknown:1".to_string()),
            "{what}"
        );
        assert_eq!(
            scalar(
                reg,
                t,
                &format!("SELECT status FROM commercial_headers_v2 WHERE header_id = '{header}'")
            )
            .await,
            "DRAFT",
            "{what}: the draft stays"
        );
    }
    let plain = draft(None, format!("s7d-{n}-plain-draft")).await;
    committed(
        &issue(plain, format!("s7d-{n}-plain-issue")).await,
        "an invoice with no order line",
    );
    assert_eq!(
        scalar(
            reg,
            t,
            &format!("SELECT status FROM commercial_headers_v2 WHERE header_id = '{plain}'")
        )
        .await,
        "ISSUED"
    );
}

/// Issuing an invoice that names order lines locks, per order in id order, the
/// order's header and then the named lines by `seq`, never by line id: an order
/// whose line ids sort against its `seq` still locks line 1 first, and an
/// invoice naming lines of two orders locks the lower order's rows, then the
/// other's.
///
/// Validates: Requirements 4.7, 10.3.
pub async fn s7_issue_locks_the_order_then_its_lines_by_seq(
    reg: &DbRegistry,
    t: &Tenant,
    w: &World,
    s6: &S6,
    s7: &S7,
) {
    let n = s7.next();
    let tag = format!("s7l-{n}");
    let site = s6_site(reg, t, w, s6, "s7l", 1000, 1000).await;

    let order = order_with_inverted_line_ids(
        reg,
        t,
        w,
        s6,
        site,
        &[(Kind::Stock, 2), (Kind::Plain, 2), (Kind::Box, 1)],
        &format!("{tag}-one"),
    )
    .await;
    committed(
        &deliver(
            reg,
            t,
            record_spec(w, order, site, &[(1, 2), (2, 2), (3, 1)], false),
            &format!("{tag}-one-deliver"),
        )
        .await,
        "the delivery",
    );
    let header = drafted_invoice(reg, t, order, &format!("{tag}-one-draft")).await;
    let (r, events) = lock_trace::capture(issue_invoice(
        reg,
        t,
        w,
        header,
        &format!("{tag}-one-issue"),
    ))
    .await;
    committed(&r, "the issue");
    assert_issue_trace("one order", &events, order, 3);

    // Two orders, named higher-id first.
    let mut both = Vec::new();
    for i in 0..2 {
        let o = confirmed_order(
            reg,
            t,
            w,
            s6,
            site,
            false,
            &[(Kind::Plain, 1)],
            &format!("{tag}-two-{i}"),
        )
        .await;
        committed(
            &deliver(
                reg,
                t,
                record_spec(w, o, site, &[(1, 1)], false),
                &format!("{tag}-two-deliver-{i}"),
            )
            .await,
            "the delivery",
        );
        both.push(o);
    }
    both.sort();
    let (low, high) = (both[0], both[1]);
    let draft = committed(
        &docs::draft_document(
            reg,
            &t.ctx,
            &format!("{tag}-two-draft"),
            dty::DraftSpec {
                kind: dty::DocumentKind::Invoice,
                party_id: s6.customer,
                book_id: w.book,
                series_id: None,
                currency: "EUR".into(),
                payment_terms_id: None,
                due_date: None,
                original_header_id: None,
                independent_credit_reason: None,
                doc_discount_percent: None,
                doc_discount_amount: None,
                memo: "two orders".into(),
                source_channel: "API".into(),
                lines: [high, low]
                    .iter()
                    .map(|o| dty::DraftLineSpec {
                        catalog_item_id: None,
                        description: "An order line".into(),
                        quantity: "1.00000000".into(),
                        unit_price: "5.0000".into(),
                        uom_code: None,
                        discount_percent: None,
                        tax_code: None,
                        tax_mode: None,
                        account_id: None,
                        dimension_set_id: None,
                        source_line_ref: Some(format!("sales-line:{}", line_id(*o, 1))),
                        tax: Default::default(),
                    })
                    .collect(),
                tax: Default::default(),
            },
        )
        .await,
        "the two-order draft",
    );
    let header = json_uuid(&draft["header_id"]);
    let (r, events) = lock_trace::capture(issue_invoice(
        reg,
        t,
        w,
        header,
        &format!("{tag}-two-issue"),
    ))
    .await;
    committed(&r, "the two-order issue");
    lock_trace::check_order(&events).unwrap_or_else(|e| panic!("two orders: {e}\n{events:#?}"));
    let document_locks: Vec<&LockEvent> = events
        .iter()
        .filter(|e| matches!(e, LockEvent::Header { .. } | LockEvent::Line { .. }))
        .collect();
    let expected: Vec<LockEvent> = [low, high]
        .iter()
        .flat_map(|o| {
            [
                LockEvent::Header {
                    table: "sales_orders",
                    id: *o,
                },
                LockEvent::Line {
                    table: "sales_order_lines",
                    id: line_id(*o, 1),
                    seq: 1,
                },
            ]
        })
        .collect();
    assert_eq!(
        document_locks,
        expected.iter().collect::<Vec<_>>(),
        "each order's header and line, the lower order first"
    );
}

/// `deliveries` read parameters: entity, order, kind, delivery, from, to,
/// cursor (created_at, delivery_id), limit.
fn deliveries_params(
    entity: Uuid,
    order: Option<Uuid>,
    kind: Option<&str>,
    delivery: Option<Uuid>,
    range: (Option<&str>, Option<&str>),
) -> Vec<Value> {
    let id = |u: Option<Uuid>| opt_text(u.map(|u| u.to_string()).as_deref());
    vec![
        text(&entity.to_string()),
        id(order),
        opt_text(kind),
        id(delivery),
        opt_text(range.0),
        opt_text(range.1),
        none(),
        none(),
        limit(50),
    ]
}

fn delivery_lines_params(entity: Uuid, delivery: Uuid) -> Vec<Value> {
    vec![
        text(&entity.to_string()),
        text(&delivery.to_string()),
        none(),
        limit(500),
    ]
}

/// The delivery reads are scoped to the entity, exact, filtered and complete:
/// a delivery's header with its order, customer and warehouse by name, its
/// value and the value later returns took back, and its lines with the item and
/// location by name.
///
/// Validates: Requirements 4.4, 4.5, 10.2.
pub async fn s7_delivery_reads_are_entity_scoped_and_report_state(
    reg: &DbRegistry,
    t: &Tenant,
    w: &World,
    s6: &S6,
    s7: &S7,
    other: &S7Foreign,
) {
    let n = s7.next();
    let tag = format!("s7e-{n}");
    let site = s6_site(reg, t, w, s6, "s7e", 1000, 1000).await;
    let order = confirmed_order(
        reg,
        t,
        w,
        s6,
        site,
        false,
        &[(Kind::Stock, 5), (Kind::Plain, 2)],
        &tag,
    )
    .await;
    let d1 = committed(
        &deliver(
            reg,
            t,
            record_spec(w, order, site, &[(1, 3), (2, 2)], false),
            &format!("{tag}-d1"),
        )
        .await,
        "the first delivery",
    );
    let d2 = committed(
        &deliver(
            reg,
            t,
            record_spec(w, order, site, &[(1, 2)], false),
            &format!("{tag}-d2"),
        )
        .await,
        "the second delivery",
    );
    let r1 = committed(
        &give_back(
            reg,
            t,
            return_spec(w, delivery_of(&d1), &[(delivery_line_ids(&d1)[0], 1)]),
            &format!("{tag}-r1"),
        )
        .await,
        "the return",
    );
    let entity = w.entity;
    let all = read(
        reg,
        t,
        "list_deliveries",
        deliveries_params(entity, Some(order), None, None, (None, None)),
    )
    .await;
    let ids: BTreeSet<String> = ids_of(&all, "delivery_id").into_iter().collect();
    assert_eq!(
        ids,
        [delivery_of(&d1), delivery_of(&d2), delivery_of(&r1)]
            .iter()
            .map(Uuid::to_string)
            .collect(),
        "the order's deliveries and its return"
    );
    // The other entity's delivery is never listed, with or without a filter.
    let everything = read(
        reg,
        t,
        "list_deliveries",
        deliveries_params(entity, None, None, None, (None, None)),
    )
    .await;
    assert!(
        !ids_of(&everything, "delivery_id").contains(&other.delivery.to_string()),
        "another entity's delivery is not listed"
    );
    let asked = read(
        reg,
        t,
        "list_deliveries",
        deliveries_params(entity, None, None, Some(other.delivery), (None, None)),
    )
    .await;
    assert!(asked.is_empty(), "asking for it by id finds nothing");
    assert!(
        read(
            reg,
            t,
            "list_delivery_lines",
            delivery_lines_params(entity, other.delivery)
        )
        .await
        .is_empty(),
        "nor its lines"
    );

    // The header of the first delivery.
    let one = read(
        reg,
        t,
        "list_deliveries",
        deliveries_params(entity, None, None, Some(delivery_of(&d1)), (None, None)),
    )
    .await;
    assert_eq!(one.len(), 1);
    let h = &one[0];
    let number = order_and_lines(reg, t, order).await.0.order_number.unwrap();
    assert_eq!(h["doc_kind"], "DELIVERY");
    assert_eq!(h["order_number"], number.as_str());
    assert_eq!(h["customer_name"], "Northwind Retail");
    assert_eq!(h["warehouse_name"], json_name(reg, t, site).await.as_str());
    assert_eq!(h["delivery_ref"], format!("{number}-D1"));
    assert_eq!(h["delivery_date"], DAY);
    assert_eq!(h["line_count"], 2);
    assert_eq!(h["total_value"], "30.0000", "3 widgets at a cost of 10");
    assert!(h["returns_delivery_id"].is_null());

    // Filters: kind and date range.
    let returns = read(
        reg,
        t,
        "list_deliveries",
        deliveries_params(entity, None, Some("RETURN"), None, (None, None)),
    )
    .await;
    assert_eq!(
        ids_of(&returns, "delivery_id"),
        [delivery_of(&r1).to_string()]
    );
    assert_eq!(
        returns[0]["returns_delivery_id"],
        delivery_of(&d1).to_string().as_str()
    );
    assert_eq!(
        returns[0]["total_value"], "10.0000",
        "a third of 30 comes back"
    );
    let late = read(
        reg,
        t,
        "list_deliveries",
        deliveries_params(entity, None, None, None, (Some("2026-07-01"), None)),
    )
    .await;
    assert!(late.is_empty(), "nothing is dated after June");
    let on_the_day = read(
        reg,
        t,
        "list_deliveries",
        deliveries_params(
            entity,
            Some(order),
            Some("DELIVERY"),
            None,
            (Some(DAY), Some(DAY)),
        ),
    )
    .await;
    assert_eq!(on_the_day.len(), 2, "both deliveries are dated that day");

    // The lines: names, exact quantities, value, and what returns took back.
    let lines = read(
        reg,
        t,
        "list_delivery_lines",
        delivery_lines_params(entity, delivery_of(&d1)),
    )
    .await;
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0]["qty"], "3");
    assert_eq!(lines[0]["item_name"], "Widget");
    assert_eq!(lines[0]["location_code"], "MAIN");
    assert_eq!(d(lines[0]["value"].as_str().unwrap()), dec(30));
    assert_eq!(lines[0]["returned_qty"], "1");
    assert_eq!(d(lines[0]["returned_value"].as_str().unwrap()), dec(10));
    assert_eq!(lines[0]["order_line_seq"], 1);
    assert_eq!(lines[1]["qty"], "2");
    assert!(
        lines[1]["value"].is_null() && lines[1]["movement_id"].is_null(),
        "a plain line has no value"
    );
    assert_eq!(lines[1]["returned_qty"], "0");
    let return_lines = read(
        reg,
        t,
        "list_delivery_lines",
        delivery_lines_params(entity, delivery_of(&r1)),
    )
    .await;
    assert_eq!(
        return_lines[0]["returns_delivery_line_id"],
        delivery_line_ids(&d1)[0].to_string().as_str()
    );
}
